//! Builds a Connect IQ bitmap font, an AngelCode BMFont text file and its PNG pages, from a
//! project.
//!
//! The page holds white glyphs on opaque black because the compiler reads coverage from
//! brightness. See <https://www.angelcode.com/products/bmfont/doc/file_format.html>.

use std::collections::BTreeMap;
use std::fmt::Write as _;

use thiserror::Error;
use tiny_skia::{Color, Pixmap};
use ttf_parser::{Face, GlyphId};

use crate::color::parse_css_color;
use crate::installed_fonts;
use crate::kerning::Kerning;
use crate::pack::{self, PackedAtlas, ShelfPacker};
use crate::playdate;
use crate::render::{
    Cell, GlyphRenderer, GlyphStyle, GradientKind, GradientStyle, PatternStyle, RenderedGlyph,
    ShadowStyle, StrokeMode, StrokeStyle, VerticalMetrics, apply_variations, face_name,
};
use crate::sbf::{Fill, FontResource, Layout, Metric, Project, Shadow, Style};
use crate::target::{ExportTarget, ONE_BIT_THRESHOLD};

/// snowb's fill type for a single colour, the others being gradients and patterns.
pub const SOLID_FILL: i32 = 0;
/// snowb's fill type for a gradient.
pub const GRADIENT_FILL: i32 = 1;
/// snowb's gradient type for a linear one, where anything else is radial.
pub const LINEAR_GRADIENT: i32 = 0;
pub const RADIAL_GRADIENT: i32 = 1;
/// snowb's fill type for an image repeated across the glyphs.
pub const PATTERN_FILL: i32 = 2;
/// Pixels a pattern reaches past four ems, for strokes and shadows wider than a glyph.
const PATTERN_REACH_MARGIN: f32 = 64.0;

#[derive(Debug, Error)]
pub enum BuildError {
    #[error("the project has no font file")]
    NoFont,
    #[error("{0} is missing and no installed font can stand in for it")]
    MissingFont(String),
    #[error("font file {index} could not be read: {source}")]
    InvalidFont {
        index: usize,
        source: ttf_parser::FaceParsingError,
    },
    #[error("the project has no characters to render")]
    NoCharacters,
    #[error("the glyphs don't fit on a {width}×{height} page, make it larger or the font smaller")]
    PageTooSmall { width: u32, height: u32 },
    #[error("could not encode the font page: {0}")]
    Png(#[source] Box<dyn std::error::Error + Send + Sync>),
}

/// Makes the line exactly as tall as the exported characters, returning whether it changed.
///
/// Every glyph moves up to the top of the line and the line ends at the lowest ink, so text
/// centred on the watch looks centred. The font is measured at the project's own size.
pub fn fit_line_to_characters(project: &mut Project) -> Result<bool, BuildError> {
    let font = BitmapFontBuilder::new(project).build()?;

    let Some((top, bottom)) = font.ink_extent() else {
        return Ok(false);
    };

    if top == 0 && bottom == font.line_height {
        return Ok(false);
    }

    project
        .global_adjust_metric
        .get_or_insert_default()
        .y_offset -= top;
    project.font_mut().line_height = (bottom - top) as f32 / font.size as f32;

    Ok(true)
}

/// The most bits of an advance snowb gives to fractions of a pixel.
pub const MAX_FRACTION_BITS: i32 = 7;

/// Encodes a page as PNG, for the targets that write one.
pub(crate) fn encode_png(pixmap: &Pixmap) -> Result<Vec<u8>, BuildError> {
    pixmap
        .encode_png()
        .map_err(|error| BuildError::Png(Box::new(error)))
}

/// A character exactly as it is written to the `.fnt` file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BitmapGlyph {
    pub letter: char,
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
    pub x_offset: i32,
    pub y_offset: i32,
    pub x_advance: i32,
    /// The index of the page it's drawn on.
    pub page: u32,
}

/// How much closer, when negative, or further apart `second` sits after `first`, in pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct KerningPair {
    pub first: char,
    pub second: char,
    pub amount: i32,
}

/// A glyph positioned by text layout, relative to the top left of the text.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PlacedGlyph<'a> {
    pub glyph: &'a BitmapGlyph,
    pub x: i32,
    pub y: i32,
}

/// The page brightness, one byte per pixel, row by row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Page {
    pub width: u32,
    pub height: u32,
    pub brightness: Vec<u8>,
}

/// A built font, as data and ready to be written as files.
#[derive(Debug, Clone)]
pub struct BitmapFont {
    pub face: String,
    pub size: i32,
    pub padding: i32,
    pub spacing: i32,
    pub line_height: i32,
    pub base: i32,
    /// Always at least one. Playdate fonts have only one.
    pub pages: Vec<Page>,
    /// Advances and kerning count `1 / 2^bits` pixels, as snowb's xFractional writes them, for
    /// engines that place glyphs finer than a pixel. 0 for whole pixels.
    pub advance_fraction_bits: u32,
    /// Sorted by letter.
    pub glyphs: Vec<BitmapGlyph>,
    /// The font's own kerning, sorted by pair. Connect IQ fonts have none, since the watch
    /// isn't known to use it.
    pub kerning: Vec<KerningPair>,
    /// Settings that were approximated or characters that were skipped.
    pub warnings: Vec<String>,
    pub target: ExportTarget,
}

/// A file of an exported font, to be written next to the others.
#[derive(Debug)]
pub struct OutputFile {
    pub name: String,
    pub contents: Vec<u8>,
}

impl BitmapFont {
    pub fn glyph(&self, letter: char) -> Option<&BitmapGlyph> {
        self.glyphs
            .binary_search_by_key(&letter, |glyph| glyph.letter)
            .ok()
            .map(|index| &self.glyphs[index])
    }

    /// The kerning between two characters, 0 when the font has none for them.
    pub fn kerning_between(&self, first: char, second: char) -> i32 {
        self.kerning
            .binary_search_by_key(&(first, second), |pair| (pair.first, pair.second))
            .map_or(0, |index| self.kerning[index].amount)
    }

    /// Lays out text as the watch draws it, skipping characters the font lacks.
    pub fn layout_text(&self, text: &str) -> Vec<PlacedGlyph<'_>> {
        let mut placed = Vec::new();

        for (line_index, line) in text.lines().enumerate() {
            let line_top = line_index as i32 * self.line_height;

            for (glyph, pen_x) in self.pen_positions(line) {
                placed.push(PlacedGlyph {
                    glyph,
                    x: pen_x + glyph.x_offset,
                    y: line_top + glyph.y_offset,
                });
            }
        }

        placed
    }

    /// The width of the widest line, summing advances and kerning like the watch measures text.
    pub fn text_width(&self, text: &str) -> i32 {
        text.lines()
            .map(|line| {
                self.fixed_pen_positions(line)
                    .last()
                    .map_or(0, |(glyph, pen_x)| {
                        self.whole_pixels_up(pen_x + glyph.x_advance)
                    })
            })
            .max()
            .unwrap_or(0)
    }

    /// Each glyph of a line the font has, with the whole pixel the pen is on when it's drawn.
    fn pen_positions<'font>(
        &'font self,
        line: &str,
    ) -> impl Iterator<Item = (&'font BitmapGlyph, i32)> {
        self.fixed_pen_positions(line)
            .map(|(glyph, pen_x)| (glyph, pen_x >> self.advance_fraction_bits))
    }

    /// How far the pen moves after a glyph, before kerning, in pixels.
    pub fn advance_in_pixels(&self, glyph: &BitmapGlyph) -> f32 {
        glyph.x_advance as f32 / (1 << self.advance_fraction_bits) as f32
    }

    /// A fixed point length as whole pixels, rounded up so nothing is cut off.
    fn whole_pixels_up(&self, length: i32) -> i32 {
        (length + (1 << self.advance_fraction_bits) - 1) >> self.advance_fraction_bits
    }

    /// Each glyph of a line the font has, with where the pen is in the font's fixed point.
    fn fixed_pen_positions<'font>(
        &'font self,
        line: &str,
    ) -> impl Iterator<Item = (&'font BitmapGlyph, i32)> {
        let mut pen_x = 0;
        let mut previous: Option<&BitmapGlyph> = None;

        line.chars()
            .filter_map(|letter| self.glyph(letter))
            .map(move |glyph| {
                if let Some(previous) = previous {
                    pen_x +=
                        previous.x_advance + self.kerning_between(previous.letter, glyph.letter);
                }

                previous = Some(glyph);

                (glyph, pen_x)
            })
    }

    pub fn text_height(&self, text: &str) -> i32 {
        text.lines().count().max(1) as i32 * self.line_height
    }

    /// How far below the top of the line the highest and lowest inked pixels are.
    pub fn ink_extent(&self) -> Option<(i32, i32)> {
        let inked = self
            .glyphs
            .iter()
            .filter(|glyph| glyph.width > 0 && glyph.height > 0);
        let top = inked
            .clone()
            .map(|glyph| glyph.y_offset + self.padding)
            .min()?;
        let bottom = inked
            .map(|glyph| glyph.y_offset + glyph.height as i32 - self.padding)
            .max()?;

        Some((top, bottom))
    }

    /// The font's files for its target, named after `file_stem`. The `.fnt` comes first.
    pub fn files(&self, file_stem: &str) -> Result<Vec<OutputFile>, BuildError> {
        if self.target == ExportTarget::Playdate {
            return playdate::files(self, file_stem);
        }

        let mut files = vec![OutputFile {
            name: format!("{file_stem}.fnt"),
            contents: self.fnt_text(file_stem).into_bytes(),
        }];

        for (name, page) in self.page_file_names(file_stem).into_iter().zip(&self.pages) {
            files.push(OutputFile {
                name,
                contents: self.png(page)?,
            });
        }

        Ok(files)
    }

    /// The page a glyph is drawn on.
    pub fn page_of(&self, glyph: &BitmapGlyph) -> &Page {
        &self.pages[glyph.page as usize]
    }

    /// One page is named after the font, and several are numbered, as BMFont names them.
    fn page_file_names(&self, file_stem: &str) -> Vec<String> {
        match self.pages.len() {
            1 => vec![format!("{file_stem}.png")],
            count => (0..count)
                .map(|index| format!("{file_stem}_{index}.png"))
                .collect(),
        }
    }

    /// The `.fnt` text, naming its pages after `file_stem`.
    pub fn fnt_text(&self, file_stem: &str) -> String {
        let mut text = String::new();
        let face = self.face.replace('"', "'");
        let (padding, spacing) = (self.padding, self.spacing);
        writeln!(
            text,
            "info face=\"{face}\" size={} bold=0 italic=0 charset=\"\" unicode=1 stretchH=100 \
             smooth=1 aa=1 padding={padding},{padding},{padding},{padding} \
             spacing={spacing},{spacing} outline=0",
            self.size
        )
        .unwrap();
        writeln!(
            text,
            "common lineHeight={} base={} scaleW={} scaleH={} pages={} packed=0 alphaChnl=0 \
             redChnl=4 greenChnl=4 blueChnl=4{}",
            self.line_height,
            self.base,
            self.pages[0].width,
            self.pages[0].height,
            self.pages.len(),
            match self.advance_fraction_bits {
                0 => String::new(),
                bits => format!(" xFpBits={bits}"),
            }
        )
        .unwrap();

        for (index, name) in self.page_file_names(file_stem).iter().enumerate() {
            writeln!(text, "page id={index} file=\"{name}\"").unwrap();
        }

        writeln!(text, "chars count={}", self.glyphs.len()).unwrap();

        for glyph in &self.glyphs {
            writeln!(
                text,
                "char id={} x={} y={} width={} height={} xoffset={} yoffset={} xadvance={} \
                 page={} chnl=15",
                glyph.letter as u32,
                glyph.x,
                glyph.y,
                glyph.width,
                glyph.height,
                glyph.x_offset,
                glyph.y_offset,
                glyph.x_advance,
                glyph.page
            )
            .unwrap();
        }

        if !self.kerning.is_empty() {
            writeln!(text, "kernings count={}", self.kerning.len()).unwrap();

            for pair in &self.kerning {
                writeln!(
                    text,
                    "kerning first={} second={} amount={}",
                    pair.first as u32, pair.second as u32, pair.amount
                )
                .unwrap();
            }
        }

        text
    }

    /// A BMFont page as a PNG: white on opaque black for Connect IQ, otherwise white on
    /// transparent.
    pub fn png(&self, page: &Page) -> Result<Vec<u8>, BuildError> {
        let mut pixmap =
            Pixmap::new(page.width, page.height).expect("page dimensions are at least 1");
        let opaque = self.target == ExportTarget::ConnectIq;

        for (pixel, value) in pixmap
            .data_mut()
            .as_chunks_mut::<4>()
            .0
            .iter_mut()
            .zip(&page.brightness)
        {
            // Pixmaps hold premultiplied colour, so white at a given alpha is that alpha in every
            // channel.
            let alpha = if opaque { 255 } else { *value };
            *pixel = [*value, *value, *value, alpha];
        }

        encode_png(&pixmap)
    }
}

/// A rendered character before it is placed on the page.
struct CharEntry {
    glyph: RenderedGlyph,
    x: u32,
    y: u32,
    page: u32,
    adjust: Metric,
}

pub struct BitmapFontBuilder<'a> {
    project: &'a Project,
}

impl<'a> BitmapFontBuilder<'a> {
    pub fn new(project: &'a Project) -> Self {
        Self { project }
    }

    /// Renders the project's characters and packs them onto one page.
    pub fn build(&self) -> Result<BitmapFont, BuildError> {
        let mut warnings = Vec::new();
        let default_style = Style::default();
        let style = self.project.style.as_ref().unwrap_or(&default_style);
        let font = self.project.font().ok_or(BuildError::NoFont)?;
        let layout = self.project.layout.unwrap_or_default();
        let target = ExportTarget::of(self.project);
        let fraction_bits = self.fraction_bits(target, &mut warnings);
        let fraction_scale = 1 << fraction_bits;

        if font.fonts.is_empty() {
            return Err(BuildError::NoFont);
        }

        let stand_in = font
            .fonts
            .iter()
            .any(FontResource::is_missing)
            .then(installed_fonts::fallback_font)
            .flatten();
        let faces = font
            .fonts
            .iter()
            .enumerate()
            .map(|(index, resource)| {
                let data = Self::font_data(resource, stand_in.as_ref(), &mut warnings)?;
                let mut face = Face::parse(data, 0)
                    .map_err(|source| BuildError::InvalidFont { index, source })?;
                apply_variations(&mut face, &font.variation_settings);

                Ok(face)
            })
            .collect::<Result<Vec<_>, _>>()?;
        let size = font.size as f32;
        let glyph_style = GlyphStyle {
            size,
            sharpness: font.sharp as f32,
            fill: Self::fill_color(style.fill.as_ref(), "fill", &mut warnings),
            fill_gradient: Self::gradient_style(style.fill.as_ref(), "fill", &mut warnings),
            fill_pattern: Self::pattern_style(style.fill.as_ref(), "fill", size, &mut warnings),
            stroke: Self::stroke_style(style, size, &mut warnings),
            shadow: Self::shadow_style(
                style.shadow.as_ref().filter(|_| style.use_shadow),
                "shadow",
                &mut warnings,
            ),
            inner_shadow: Self::shadow_style(
                style
                    .inner_shadow
                    .as_ref()
                    .filter(|_| style.use_inner_shadow),
                "inner shadow",
                &mut warnings,
            ),
        };

        if style.use_shadow || style.use_inner_shadow {
            warnings.push("shadows are not rendered yet".to_owned());
        }

        let untrimmed_cell = layout
            .no_trim
            .then(|| Self::untrimmed_cell(&faces[0], &glyph_style));
        let renderer = GlyphRenderer::new(&faces, glyph_style);
        let padding = layout.padding.max(0) as u32;
        let global_adjust = self.project.global_adjust_metric.unwrap_or_default();
        let mut entries = Vec::new();

        for letter in self.project.characters() {
            let stored = self.project.glyph(letter);
            let rendered = match self.project.glyph_image(letter) {
                // Drawn as the image is, its own size whether trimmed or not, as in snowb.
                Some(image) => Pixmap::decode_png(&image.buffer)
                    .map(|image| {
                        RenderedGlyph::from_image(letter, &image, untrimmed_cell.is_none())
                    })
                    .map_err(|error| format!("its image can't be read: {error}")),
                None => renderer
                    .render(letter, stored.and_then(|glyph| glyph.source.as_ref()))
                    .map(|glyph| match untrimmed_cell {
                        Some(cell) => glyph.untrimmed(cell),
                        None => glyph,
                    })
                    .map_err(|error| error.to_string()),
            };

            match rendered {
                Ok(glyph) => entries.push(CharEntry {
                    glyph,
                    x: 0,
                    y: 0,
                    page: 0,
                    adjust: Self::adjustment(
                        global_adjust,
                        stored.and_then(|glyph| glyph.adjust_metric),
                    ),
                }),
                Err(error) => warnings.push(format!("skipped {letter:?}: {error}")),
            }
        }

        if entries.is_empty() {
            return Err(BuildError::NoCharacters);
        }

        let kerning = if target == ExportTarget::ConnectIq {
            if self
                .project
                .glyphs
                .values()
                .any(|glyph| !glyph.kerning.is_empty())
            {
                warnings.push(
                    "kerning isn't written for Connect IQ, as watches may not apply it".to_owned(),
                );
            }

            Vec::new()
        } else {
            let unpatched = self.project.characters().filter(|letter| {
                self.project
                    .glyph(*letter)
                    .is_none_or(|glyph| glyph.source.is_none())
            });
            let from_fonts = Self::kerning(&faces, &renderer, unpatched, size, fraction_scale);

            Self::with_own_kerning(from_fonts, self.project, fraction_scale)
        };

        let inked: Vec<usize> = (0..entries.len())
            .filter(|index| !entries[*index].glyph.is_empty())
            .collect();
        let sizes: Vec<(u32, u32)> = inked
            .iter()
            .map(|index| {
                let glyph = &entries[*index].glyph;

                (glyph.width + 2 * padding, glyph.height + 2 * padding)
            })
            .collect();
        let page_count = if target == ExportTarget::Playdate {
            if layout.page > 1 {
                warnings.push(
                    "a Playdate font is one image, so it has one page however many are set"
                        .to_owned(),
                );
            }

            1
        } else {
            layout.page.max(1) as usize
        };
        let mut pages = Vec::with_capacity(page_count);

        for (page, on_page) in Self::distribute(&sizes, page_count, layout.ordered_grid)
            .into_iter()
            .enumerate()
        {
            let page_sizes: Vec<(u32, u32)> = on_page.iter().map(|index| sizes[*index]).collect();
            let atlas = Self::pack(&page_sizes, &layout)?;

            for (index, placement) in on_page.iter().zip(&atlas.placements) {
                let entry = &mut entries[inked[*index]];
                entry.x = placement.x;
                entry.y = placement.y;
                entry.page = page as u32;
            }

            pages.push((atlas.width, atlas.height));
        }

        // A `.fnt` gives one size for every page, so each is as large as the largest.
        let page_width = pages.iter().map(|(width, _)| *width).max().unwrap_or(1);
        let page_height = pages.iter().map(|(_, height)| *height).max().unwrap_or(1);
        let metrics = VerticalMetrics::of(&faces[0], size);
        let line_height = (size * font.line_height).round() as i32;
        let mut glyphs: Vec<BitmapGlyph> = entries
            .iter()
            .map(|entry| Self::bitmap_glyph(entry, padding, fraction_scale))
            .collect();
        glyphs.sort_by_key(|glyph| glyph.letter);

        Ok(BitmapFont {
            face: face_name(&faces[0]),
            size: font.size,
            padding: padding as i32,
            spacing: layout.spacing,
            line_height,
            // Moving every glyph moves the baseline with them.
            base: (metrics.ascender.round() as i32 + global_adjust.y_offset)
                .clamp(0, line_height.max(0)),
            pages: (0..page_count as u32)
                .map(|index| Self::page(&entries, index, padding, page_width, page_height, target))
                .collect(),
            advance_fraction_bits: fraction_bits,
            glyphs,
            kerning,
            warnings,
            target,
        })
    }

    /// The font's bytes, or an installed font's when it couldn't be loaded, so the project
    /// still builds.
    /// The kerning the fonts define between characters drawn from the same one, in pixels.
    fn kerning(
        faces: &[Face],
        renderer: &GlyphRenderer,
        letters: impl Iterator<Item = char>,
        size: f32,
        fraction_scale: i32,
    ) -> Vec<KerningPair> {
        let kernings: Vec<Kerning> = faces.iter().map(Kerning::new).collect();
        let glyphs: Vec<(char, usize, GlyphId)> = letters
            .filter_map(|letter| {
                let (face, glyph) = renderer.font_glyph(letter)?;

                Some((letter, face, glyph))
            })
            .collect();
        let mut pairs = Vec::new();

        for (first, face, first_glyph) in &glyphs {
            let scale = size / faces[*face].units_per_em() as f32;

            for (second, _, second_glyph) in glyphs.iter().filter(|glyph| glyph.1 == *face) {
                let units = kernings[*face].amount(*first_glyph, *second_glyph);
                let amount = (units as f32 * scale * fraction_scale as f32).round() as i32;

                if amount != 0 {
                    pairs.push(KerningPair {
                        first: *first,
                        second: *second,
                        amount,
                    });
                }
            }
        }

        pairs.sort();

        pairs
    }

    /// The box every glyph fills when it isn't trimmed, as snowb sizes it: an em wide and from
    /// the ascender to the descender, with room for the stroke and shadow on every side.
    fn untrimmed_cell(face: &Face, style: &GlyphStyle) -> Cell {
        let metrics = VerticalMetrics::of(face, style.size);
        let stroke_room = style
            .stroke
            .as_ref()
            .map_or(0, |stroke| (stroke.width * 2.0).ceil() as i32);
        let (shadow_x, shadow_y) = style.shadow.map_or((0, 0), |shadow| {
            let blur = (shadow.blur * 1.5).ceil() as i32;

            (shadow.offset_x.abs() + blur, shadow.offset_y.abs() + blur)
        });
        let (room_x, room_y) = (stroke_room + shadow_x, stroke_room + shadow_y);
        let baseline = metrics.ascender.ceil();

        Cell {
            left: -room_x,
            top: -room_y,
            width: (style.size.ceil() as i32 + 2 * room_x) as u32,
            height: ((baseline - metrics.descender).ceil() as i32 + 2 * room_y) as u32,
        }
    }

    /// The fonts' kerning with what the project sets for each pair added, as snowb adds them.
    fn with_own_kerning(
        from_fonts: Vec<KerningPair>,
        project: &Project,
        fraction_scale: i32,
    ) -> Vec<KerningPair> {
        let mut amounts: BTreeMap<(char, char), i32> = from_fonts
            .into_iter()
            .map(|pair| ((pair.first, pair.second), pair.amount))
            .collect();
        let characters: Vec<char> = project.characters().collect();

        for &first in &characters {
            let Some(glyph) = project.glyph(first) else {
                continue;
            };

            for (next, amount) in &glyph.kerning {
                let Some(second) = next.chars().next().filter(|next| characters.contains(next))
                else {
                    continue;
                };

                *amounts.entry((first, second)).or_default() += amount * fraction_scale;
            }
        }

        amounts
            .into_iter()
            .filter(|(_, amount)| *amount != 0)
            .map(|((first, second), amount)| KerningPair {
                first,
                second,
                amount,
            })
            .collect()
    }

    /// Splits the glyphs, by their indices, between `count` pages as snowb does: in order for a
    /// grid, otherwise each to the page with the least area so far, the tallest first.
    fn distribute(sizes: &[(u32, u32)], count: usize, in_order: bool) -> Vec<Vec<usize>> {
        if in_order {
            let per_page = sizes.len().div_ceil(count).max(1);
            let mut pages: Vec<Vec<usize>> = (0..sizes.len())
                .collect::<Vec<_>>()
                .chunks(per_page)
                .map(<[usize]>::to_vec)
                .collect();
            pages.resize(count, Vec::new());

            return pages;
        }

        let mut order: Vec<usize> = (0..sizes.len()).collect();
        order.sort_by_key(|index| {
            let (width, height) = sizes[*index];

            std::cmp::Reverse((height, u64::from(width) * u64::from(height)))
        });
        let mut pages = vec![Vec::new(); count];
        let mut areas = vec![0.0; count];
        let mut heights = vec![0u32; count];

        for index in order {
            let (width, height) = sizes[index];
            // Weighing the tallest glyph a little keeps pages of tall glyphs from growing most.
            let score = |page: usize| areas[page] + f64::from(heights[page]) * 0.5;
            let best = (0..count)
                .min_by(|first, second| score(*first).total_cmp(&score(*second)))
                .unwrap_or(0);
            pages[best].push(index);
            areas[best] += f64::from(width) * f64::from(height);
            heights[best] = heights[best].max(height);
        }

        pages
    }

    /// Packs the glyphs onto the smallest page, or in a grid, within the page size the layout
    /// sets and at exactly that size when it's fixed.
    fn pack(sizes: &[(u32, u32)], layout: &Layout) -> Result<PackedAtlas, BuildError> {
        let spacing = layout.spacing.max(0) as u32;
        let packer = ShelfPacker { spacing };
        let atlas = if layout.ordered_grid {
            pack::grid(sizes, layout.columns.max(1) as u32, spacing)
        } else {
            packer.pack(sizes)
        };

        if layout.auto {
            return Ok(atlas);
        }

        let (width, height) = (layout.width.max(1) as u32, layout.height.max(1) as u32);
        let fits = |atlas: &PackedAtlas| atlas.width <= width && atlas.height <= height;
        // A square page is the smallest, and filling rows up to the width fits the most. A
        // grid keeps its columns.
        let mut atlas = if fits(&atlas) || layout.ordered_grid {
            atlas
        } else {
            packer.pack_in_rows(sizes, width)
        };

        if !fits(&atlas) {
            return Err(BuildError::PageTooSmall { width, height });
        }

        if layout.fixed_size {
            atlas.width = width;
            atlas.height = height;
        }

        Ok(atlas)
    }

    fn font_data<'f>(
        resource: &'f FontResource,
        stand_in: Option<&'f FontResource>,
        warnings: &mut Vec<String>,
    ) -> Result<&'f [u8], BuildError> {
        if !resource.is_missing() {
            return Ok(&resource.font);
        }

        let stand_in = stand_in.ok_or_else(|| BuildError::MissingFont(resource.name()))?;
        warnings.push(format!(
            "{} is missing, so {} stands in",
            resource.name(),
            stand_in.name()
        ));

        Ok(&stand_in.font)
    }

    /// How many bits of the advances are fractions of a pixel, which only BMFont fonts have.
    fn fraction_bits(&self, target: ExportTarget, warnings: &mut Vec<String>) -> u32 {
        let bits = self.project.extensions.as_ref().map_or(0, |extensions| {
            extensions.x_fractional.clamp(0, MAX_FRACTION_BITS)
        }) as u32;

        if bits > 0 && target != ExportTarget::Bmfont {
            warnings.push(format!(
                "advances in fractions of a pixel are only written for BMFont, so this {} font \
                 has whole ones",
                target.label()
            ));

            return 0;
        }

        bits
    }

    /// The project-wide nudge plus the glyph's own.
    fn adjustment(global: Metric, glyph: Option<Metric>) -> Metric {
        let glyph = glyph.unwrap_or_default();

        Metric {
            x_advance: global.x_advance + glyph.x_advance,
            x_offset: global.x_offset + glyph.x_offset,
            y_offset: global.y_offset + glyph.y_offset,
        }
    }

    fn bitmap_glyph(entry: &CharEntry, padding: u32, fraction_scale: i32) -> BitmapGlyph {
        let glyph = &entry.glyph;
        // Empty glyphs take no room on the page, so they get no padding either.
        let border = if glyph.is_empty() { 0 } else { padding };
        let (width, height) = if glyph.is_empty() {
            (0, 0)
        } else {
            (glyph.width + 2 * border, glyph.height + 2 * border)
        };
        let border = border as i32;
        let x_advance = glyph.advance + entry.adjust.x_advance as f32;

        BitmapGlyph {
            letter: glyph.letter,
            x: entry.x,
            y: entry.y,
            width,
            height,
            x_offset: entry.adjust.x_offset + glyph.x_offset - border,
            y_offset: entry.adjust.y_offset + glyph.y_offset - border,
            x_advance: (x_advance * fraction_scale as f32).ceil() as i32,
            page: entry.page,
        }
    }

    fn stroke_style(style: &Style, size: f32, warnings: &mut Vec<String>) -> Option<StrokeStyle> {
        let stroke = style
            .stroke
            .as_ref()
            .filter(|stroke| style.use_stroke && stroke.width > 0)?;

        Some(StrokeStyle {
            mode: StrokeMode::from_snowb(stroke.stroke_type),
            width: stroke.width as f32,
            color: Self::fill_color(Some(stroke), "stroke", warnings),
            gradient: Self::gradient_style(Some(stroke), "stroke", warnings),
            pattern: Self::pattern_style(Some(stroke), "stroke", size, warnings),
            line_join: StrokeStyle::parse_line_join(&stroke.line_join),
            line_cap: StrokeStyle::parse_line_cap(&stroke.line_cap),
        })
    }

    fn pattern_style(
        fill: Option<&Fill>,
        name: &str,
        size: f32,
        warnings: &mut Vec<String>,
    ) -> Option<PatternStyle> {
        let texture = fill
            .filter(|fill| fill.r#type == PATTERN_FILL)?
            .pattern_texture
            .as_ref()?;
        let Ok(image) = Pixmap::decode_png(&texture.buffer) else {
            warnings.push(format!(
                "the {name} pattern isn't a PNG image, so it's drawn in its colour"
            ));

            return None;
        };
        let repeat = texture.repetition.as_str();
        let scale = if texture.scale > 0.0 {
            texture.scale as f32
        } else {
            1.0
        };
        // Past the widest glyph with its stroke and shadow, with room to spare.
        let reach = size * 4.0 + PATTERN_REACH_MARGIN;

        Some(PatternStyle::new(
            &image,
            scale,
            matches!(repeat, "repeat" | "repeat-x" | ""),
            matches!(repeat, "repeat" | "repeat-y" | ""),
            reach,
        ))
    }

    fn shadow_style(
        shadow: Option<&Shadow>,
        name: &str,
        warnings: &mut Vec<String>,
    ) -> Option<ShadowStyle> {
        let shadow = shadow?;
        let color = parse_css_color(&shadow.color).unwrap_or_else(|| {
            warnings.push(format!(
                "unknown {name} colour {:?}, using black",
                shadow.color
            ));

            Color::BLACK
        });

        Some(ShadowStyle {
            color,
            blur: shadow.blur.max(0) as f32,
            offset_x: shadow.offset_x,
            offset_y: shadow.offset_y,
        })
    }

    fn gradient_style(
        fill: Option<&Fill>,
        name: &str,
        warnings: &mut Vec<String>,
    ) -> Option<GradientStyle> {
        let gradient = fill
            .filter(|fill| fill.r#type == GRADIENT_FILL)?
            .gradient
            .as_ref()?;
        let stops = gradient
            .palette
            .iter()
            .filter_map(|stop| match parse_css_color(&stop.color) {
                Some(color) => Some((stop.offset.clamp(0.0, 1.0), color)),
                None => {
                    warnings.push(format!(
                        "unknown {name} gradient colour {:?}, left out",
                        stop.color
                    ));

                    None
                }
            })
            .collect();
        let kind = if gradient.r#type == LINEAR_GRADIENT {
            GradientKind::Linear {
                angle: gradient.angle,
            }
        } else {
            GradientKind::Radial
        };

        Some(GradientStyle { kind, stops })
    }

    /// The solid colour of a fill, which a gradient that can't be drawn falls back to.
    fn fill_color(fill: Option<&Fill>, name: &str, warnings: &mut Vec<String>) -> Color {
        let Some(fill) = fill else {
            return Color::WHITE;
        };

        let color_text = match fill.r#type {
            SOLID_FILL => fill.color.as_str(),
            GRADIENT_FILL => fill
                .gradient
                .as_ref()
                .and_then(|gradient| gradient.palette.first())
                .map_or(fill.color.as_str(), |stop| stop.color.as_str()),
            _ => fill.color.as_str(),
        };

        parse_css_color(color_text).unwrap_or_else(|| {
            warnings.push(format!("unknown {name} colour {color_text:?}, using white"));

            Color::WHITE
        })
    }

    fn page(
        entries: &[CharEntry],
        index: u32,
        padding: u32,
        width: u32,
        height: u32,
        target: ExportTarget,
    ) -> Page {
        let mut brightness = vec![0; (width * height) as usize];

        for entry in entries
            .iter()
            .filter(|entry| entry.page == index && !entry.glyph.is_empty())
        {
            let glyph = &entry.glyph;

            for row in 0..glyph.height {
                let source = (row * glyph.width) as usize;
                let destination = ((entry.y + padding + row) * width + entry.x + padding) as usize;
                brightness[destination..destination + glyph.width as usize]
                    .copy_from_slice(&glyph.coverage[source..source + glyph.width as usize]);
            }
        }

        if target.is_one_bit() {
            for value in &mut brightness {
                *value = if *value >= ONE_BIT_THRESHOLD { 255 } else { 0 };
            }
        }

        Page {
            width,
            height,
            brightness,
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::*;
    use crate::sbf::GlyphSource;
    use crate::test_support::sample_project;

    fn field(line: &str, key: &str) -> i64 {
        line.split_whitespace()
            .find_map(|part| part.strip_prefix(&format!("{key}=")))
            .unwrap()
            .parse()
            .unwrap()
    }

    fn char_lines(fnt: &str) -> Vec<&str> {
        fnt.lines()
            .filter(|line| line.starts_with("char "))
            .collect()
    }

    /// The built font with its `.fnt` text and page, as exported for Connect IQ or BMFont.
    fn build(project: &Project) -> (BitmapFont, String, Pixmap) {
        let font = BitmapFontBuilder::new(project).build().unwrap();
        let mut files = font.files("comic").unwrap().into_iter();
        let fnt = String::from_utf8(files.next().unwrap().contents).unwrap();
        let page = Pixmap::decode_png(&files.next().unwrap().contents).unwrap();

        (font, fnt, page)
    }

    #[test]
    fn builds_sample_project() {
        let (font, fnt, page) = build(&sample_project());
        let common = fnt.lines().nth(1).unwrap();

        assert!(font.warnings.is_empty(), "{:?}", font.warnings);
        assert!(fnt.starts_with("info face=\"Comic Relief"));
        assert!(fnt.contains("page id=0 file=\"comic.png\""));
        assert_eq!(field(common, "lineHeight"), 153);
        assert_eq!(field(common, "scaleW"), page.width() as i64);
        assert_eq!(field(common, "scaleH"), page.height() as i64);
        assert_eq!(char_lines(&fnt).len(), 11);
        assert!(page.pixels().iter().all(|pixel| pixel.alpha() == 255));
    }

    #[test]
    fn applies_padding_and_adjustments() {
        let mut project = sample_project();
        let (unpadded, _, _) = build(&project);
        project.layout.as_mut().unwrap().padding = 3;
        project.glyph_mut('1').adjust_metric = Some(Metric {
            x_advance: 5,
            x_offset: 2,
            y_offset: -4,
        });

        let (padded, _, _) = build(&project);
        let (before, after) = (unpadded.glyph('1').unwrap(), padded.glyph('1').unwrap());
        let extra_padding = 3 - 1;

        assert_eq!(after.width, before.width + 2 * extra_padding);
        assert_eq!(after.x_offset, before.x_offset + 2 - extra_padding as i32);
        assert_eq!(after.y_offset, before.y_offset - 4 - extra_padding as i32);
        assert_eq!(after.x_advance, before.x_advance + 5);
    }

    #[test]
    fn draws_a_character_from_its_image_with_the_glyph_s_adjustments() {
        let mut image = Pixmap::new(10, 8).unwrap();
        let mut white = tiny_skia::Paint::default();
        white.set_color(tiny_skia::Color::WHITE);
        image.fill_rect(
            tiny_skia::Rect::from_xywh(2.0, 1.0, 3.0, 3.0).unwrap(),
            &white,
            tiny_skia::Transform::identity(),
            None,
        );
        let mut project = sample_project();
        let padding = project.layout.as_ref().unwrap().padding;
        project.glyph_mut('1').adjust_metric = Some(Metric {
            x_advance: 1,
            ..Default::default()
        });
        project.set_glyph_image('1', Some(image.encode_png().unwrap()));

        let (font, _, _) = build(&project);
        let glyph = font.glyph('1').unwrap();

        assert_eq!(glyph.width as i32, 3 + 2 * padding);
        assert_eq!(glyph.x_offset, 2 - padding);
        assert_eq!(glyph.x_advance, 10 + 1);
    }

    #[test]
    fn exports_patched_glyphs_and_skips_missing_ones() {
        let mut project = sample_project();
        project.text.push_str("#\u{f54b}");
        project.glyph_mut('#').source = Some(GlyphSource {
            font_index: 0,
            letter: "0".to_owned(),
            scale: 0.5,
            ..Default::default()
        });

        let (font, fnt, _) = build(&project);

        assert!(
            char_lines(&fnt)
                .iter()
                .any(|line| line.starts_with("char id=35 "))
        );
        assert_eq!(char_lines(&fnt).len(), 12);
        assert_eq!(font.warnings.len(), 1, "{:?}", font.warnings);
    }

    #[test]
    fn fits_the_line_to_the_tallest_and_lowest_exported_character() {
        let mut project = sample_project();
        project.text = "0123(".to_owned();
        project.fill_glyph_entries();
        let without_bracket = {
            let mut digits = project.clone();
            digits.text = "0123".to_owned();
            fit_line_to_characters(&mut digits).unwrap();

            BitmapFontBuilder::new(&digits).build().unwrap()
        };

        assert!(fit_line_to_characters(&mut project).unwrap());
        assert!(!fit_line_to_characters(&mut project).unwrap());

        let font = BitmapFontBuilder::new(&project).build().unwrap();

        assert_eq!(font.ink_extent(), Some((0, font.line_height)));
        assert_eq!(
            without_bracket.ink_extent(),
            Some((0, without_bracket.line_height))
        );
        assert!(font.line_height > without_bracket.line_height);
        assert!(font.base < font.line_height);
    }

    #[test]
    fn spreads_glyphs_over_the_pages_asked_for() {
        let mut project = sample_project();
        ExportTarget::Bmfont.set_on(&mut project);
        project.layout.get_or_insert_default().page = 3;

        let font = BitmapFontBuilder::new(&project).build().unwrap();
        let files = font.files("comic").unwrap();
        let fnt = String::from_utf8(files[0].contents.clone()).unwrap();
        let names: Vec<&str> = files.iter().map(|file| file.name.as_str()).collect();
        let inked = font.glyphs.iter().filter(|glyph| glyph.width > 0);

        assert_eq!(
            names,
            ["comic.fnt", "comic_0.png", "comic_1.png", "comic_2.png"]
        );
        assert!(fnt.contains("pages=3"));
        assert!(
            font.pages.iter().all(
                |page| (page.width, page.height) == (font.pages[0].width, font.pages[0].height)
            )
        );

        for file in &files[1..] {
            let page = Pixmap::decode_png(&file.contents).unwrap();
            assert_eq!(
                (page.width(), page.height()),
                (font.pages[0].width, font.pages[0].height)
            );
        }

        assert!(fnt.contains("page id=2 file=\"comic_2.png\""));
        assert_eq!(
            inked
                .clone()
                .map(|glyph| glyph.page)
                .collect::<BTreeSet<_>>(),
            BTreeSet::from([0, 1, 2])
        );

        for glyph in inked {
            let page = font.page_of(glyph);
            assert!(glyph.x + glyph.width <= page.width && glyph.y + glyph.height <= page.height);
            assert!(fnt.contains(&format!(
                "char id={} x={} y={}",
                glyph.letter as u32, glyph.x, glyph.y
            )));
        }

        // A grid keeps the glyphs in order, a run of them on each page.
        project.layout.as_mut().unwrap().ordered_grid = true;
        project.layout.as_mut().unwrap().columns = 2;
        let grid = BitmapFontBuilder::new(&project).build().unwrap();
        let pages: Vec<u32> = project
            .characters()
            .filter_map(|letter| grid.glyph(letter))
            .filter(|glyph| glyph.width > 0)
            .map(|glyph| glyph.page)
            .collect();
        assert!(pages.is_sorted(), "{pages:?}");

        // Connect IQ reads several too, while a Playdate font is one image.
        ExportTarget::ConnectIq.set_on(&mut project);
        let watch = BitmapFontBuilder::new(&project).build().unwrap();
        assert_eq!(watch.pages.len(), 3);
        assert!(watch.warnings.is_empty(), "{:?}", watch.warnings);
        ExportTarget::Playdate.set_on(&mut project);
        let playdate = BitmapFontBuilder::new(&project).build().unwrap();
        assert_eq!(playdate.pages.len(), 1);
        assert!(
            playdate
                .warnings
                .iter()
                .any(|warning| warning.contains("one image"))
        );
    }

    #[test]
    fn writes_advances_and_kerning_in_fractions_of_a_pixel_for_bmfont() {
        let mut project = sample_project();
        ExportTarget::Bmfont.set_on(&mut project);
        project.glyph_mut('1').kerning.insert("2".to_owned(), -2);
        let whole = BitmapFontBuilder::new(&project).build().unwrap();
        project.extensions.get_or_insert_default().x_fractional = 3;

        let fine = BitmapFontBuilder::new(&project).build().unwrap();

        assert_eq!(fine.advance_fraction_bits, 3);
        assert!(fine.fnt_text("comic").contains("xFpBits=3"));
        assert!(!whole.fnt_text("comic").contains("xFpBits"));

        for (whole_glyph, fine_glyph) in whole.glyphs.iter().zip(&fine.glyphs) {
            // Whole pixels round the advance up, so the finer one is at most a pixel less.
            assert!(fine_glyph.x_advance <= whole_glyph.x_advance * 8);
            assert!(fine_glyph.x_advance > (whole_glyph.x_advance - 1) * 8);
        }

        assert_eq!(fine.kerning_between('1', '2'), -16);
        assert!((fine.text_width("1012") - whole.text_width("1012")).abs() <= 4);

        ExportTarget::ConnectIq.set_on(&mut project);
        let watch = BitmapFontBuilder::new(&project).build().unwrap();
        assert_eq!(watch.advance_fraction_bits, 0);
        assert!(
            watch
                .warnings
                .iter()
                .any(|warning| warning.contains("fractions"))
        );
    }

    #[test]
    fn writes_transparent_pages_for_game_engines() {
        let mut project = sample_project();
        ExportTarget::Bmfont.set_on(&mut project);

        let (font, _, page) = build(&project);

        assert_eq!(font.target, ExportTarget::Bmfont);
        assert!(page.pixels().iter().any(|pixel| pixel.alpha() == 0));
        assert!(page.pixels().iter().all(|pixel| {
            let color = pixel.demultiply();

            color.alpha() == 0 || (color.red(), color.green(), color.blue()) == (255, 255, 255)
        }));
    }

    #[test]
    fn reduces_playdate_fonts_to_one_bit() {
        let mut project = sample_project();
        ExportTarget::Playdate.set_on(&mut project);

        let font = BitmapFontBuilder::new(&project).build().unwrap();

        assert!(
            font.pages[0]
                .brightness
                .iter()
                .all(|value| matches!(value, 0 | 255))
        );
    }

    #[test]
    fn kerns_text_and_writes_the_pairs_for_its_target() {
        let mut project = sample_project();
        ExportTarget::Bmfont.set_on(&mut project);
        let mut font = BitmapFontBuilder::new(&project).build().unwrap();
        font.kerning = vec![KerningPair {
            first: '1',
            second: '2',
            amount: -3,
        }];
        let (one, two) = (*font.glyph('1').unwrap(), *font.glyph('2').unwrap());

        let placed = font.layout_text("121");

        assert_eq!(placed[1].x, one.x_advance - 3 + two.x_offset);
        assert_eq!(
            placed[2].x,
            one.x_advance - 3 + two.x_advance + one.x_offset
        );
        assert_eq!(font.text_width("12"), one.x_advance - 3 + two.x_advance);
        assert!(
            font.fnt_text("comic")
                .ends_with("kernings count=1\nkerning first=49 second=50 amount=-3\n")
        );

        font.target = ExportTarget::Playdate;
        let files = font.files("comic").unwrap();
        let playdate = String::from_utf8(files[0].contents.clone()).unwrap();

        assert!(playdate.ends_with("\n12\t-3\n"), "{playdate}");
    }

    #[test]
    fn adds_the_project_s_kerning_to_the_font_s() {
        let mut project = sample_project();
        ExportTarget::Bmfont.set_on(&mut project);
        project.glyph_mut('1').kerning.insert("2".to_owned(), -2);
        project.glyph_mut('2').kerning.insert("Z".to_owned(), -4);
        let from_fonts = vec![
            KerningPair {
                first: '1',
                second: '2',
                amount: -1,
            },
            KerningPair {
                first: '2',
                second: '1',
                amount: 3,
            },
        ];

        assert_eq!(
            BitmapFontBuilder::with_own_kerning(from_fonts, &project, 1),
            [
                KerningPair {
                    first: '1',
                    second: '2',
                    amount: -3
                },
                KerningPair {
                    first: '2',
                    second: '1',
                    amount: 3
                },
            ]
        );
        assert_eq!(
            BitmapFontBuilder::new(&project)
                .build()
                .unwrap()
                .kerning_between('1', '2'),
            -2
        );
    }

    #[test]
    fn leaves_kerning_out_of_connect_iq_fonts() {
        let mut project = sample_project();
        project.glyph_mut('1').kerning.insert("2".to_owned(), -2);
        let font = BitmapFontBuilder::new(&project).build().unwrap();

        assert_eq!(font.target, ExportTarget::ConnectIq);
        assert!(font.kerning.is_empty());
        assert!(!font.fnt_text("comic").contains("kerning"));
        assert!(
            font.warnings
                .iter()
                .any(|warning| warning.contains("kerning"))
        );
    }

    #[test]
    fn packs_within_the_page_size_and_fills_a_fixed_one() {
        let auto = BitmapFontBuilder::new(&sample_project()).build().unwrap();
        let sized = |width: i32, height: i32, fixed: bool| {
            let mut project = sample_project();
            let layout = project.layout.get_or_insert_default();
            layout.auto = false;
            layout.width = width;
            layout.height = height;
            layout.fixed_size = fixed;

            BitmapFontBuilder::new(&project).build()
        };
        let roomy = auto.pages[0].width.max(auto.pages[0].height) as i32 * 2;

        let trimmed = sized(roomy, roomy, false).unwrap();
        assert_eq!(
            (trimmed.pages[0].width, trimmed.pages[0].height),
            (auto.pages[0].width, auto.pages[0].height)
        );

        let fixed = sized(roomy, roomy, true).unwrap();
        assert_eq!(
            (fixed.pages[0].width, fixed.pages[0].height),
            (roomy as u32, roomy as u32)
        );
        assert_eq!(fixed.pages[0].brightness.len(), (roomy * roomy) as usize);

        let wide = auto.pages[0].width as i32 * 3 / 2;
        let rows = sized(wide, roomy, false).unwrap();
        assert!(rows.pages[0].width <= wide as u32);
        assert!(rows.glyphs.iter().all(|glyph| {
            glyph.x + glyph.width <= rows.pages[0].width
                && glyph.y + glyph.height <= rows.pages[0].height
        }));

        assert!(matches!(
            sized(8, 8, true),
            Err(BuildError::PageTooSmall {
                width: 8,
                height: 8
            })
        ));
    }

    #[test]
    fn lays_glyphs_out_in_a_grid_in_their_order() {
        let mut project = sample_project();
        let layout = project.layout.get_or_insert_default();
        layout.ordered_grid = true;
        layout.columns = 4;

        let font = BitmapFontBuilder::new(&project).build().unwrap();
        let inked: Vec<&BitmapGlyph> = project
            .characters()
            .filter_map(|letter| font.glyph(letter))
            .filter(|glyph| glyph.width > 0)
            .collect();
        let rows: BTreeSet<u32> = inked.iter().map(|glyph| glyph.y).collect();

        assert_eq!(rows.len(), inked.len().div_ceil(4));
        assert!(inked[0].x < inked[1].x && inked[1].x < inked[2].x);
        assert_eq!(inked[4].x, inked[0].x);
        assert!(inked[4].y > inked[0].y);
    }

    #[test]
    fn keeps_untrimmed_glyphs_in_an_em_wide_line_tall_box() {
        let trimmed = BitmapFontBuilder::new(&sample_project()).build().unwrap();
        let mut project = sample_project();
        project.layout.get_or_insert_default().no_trim = true;

        let font = BitmapFontBuilder::new(&project).build().unwrap();
        let inked: Vec<&BitmapGlyph> = font.glyphs.iter().filter(|glyph| glyph.width > 0).collect();
        let (one, trimmed_one) = (font.glyph('1').unwrap(), trimmed.glyph('1').unwrap());

        assert!(inked.iter().all(|glyph| glyph.height == inked[0].height));
        assert!(one.width > trimmed_one.width && one.height > trimmed_one.height);
        assert!(one.x_offset <= trimmed_one.x_offset && one.y_offset <= trimmed_one.y_offset);
        assert_eq!(font.layout_text("1")[0].x, one.x_offset);
    }

    #[test]
    fn lays_out_text_with_advances_and_offsets() {
        let (font, _, _) = build(&sample_project());
        let (one, two) = (font.glyph('1').unwrap(), font.glyph('2').unwrap());

        let placed = font.layout_text("12?\n2");

        assert_eq!(placed.len(), 3);
        assert_eq!((placed[0].x, placed[0].y), (one.x_offset, one.y_offset));
        assert_eq!(placed[1].x, one.x_advance + two.x_offset);
        assert_eq!(placed[2].y, font.line_height + two.y_offset);
        assert_eq!(font.text_width("12\n2"), one.x_advance + two.x_advance);
        assert_eq!(font.text_height("12\n2"), 2 * font.line_height);
    }
}
