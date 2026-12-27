//! Rasterises glyph outlines the way snowb draws them on a canvas.
//!
//! Glyphs are composited over black and reduced to brightness, since that is what the Connect IQ
//! compiler reads from a font page.

use std::collections::BTreeMap;

use thiserror::Error;
use tiny_skia::{
    Color, FillRule, FilterQuality, GradientStop, LineCap, LineJoin, LinearGradient, Mask, Paint,
    Path, PathBuilder, Pattern, Pixmap, PixmapPaint, Point, PremultipliedColorU8, RadialGradient,
    Shader, SpreadMode, Stroke, Transform,
};
use ttf_parser::{Face, GlyphId, OutlineBuilder, Tag, name_id};

use crate::sbf::GlyphSource;

/// How a stroke sits relative to the glyph outline, numbered as snowb stores it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StrokeMode {
    Outer,
    Center,
    Inner,
}

impl StrokeMode {
    pub fn from_snowb(stroke_type: i32) -> Self {
        match stroke_type {
            1 => Self::Center,
            2 => Self::Inner,
            _ => Self::Outer,
        }
    }

    /// How far the stroke reaches outside the outline.
    fn outside_extent(self, width: f32) -> f32 {
        match self {
            Self::Outer => width,
            Self::Center => width / 2.0,
            Self::Inner => 0.0,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct StrokeStyle {
    pub mode: StrokeMode,
    pub width: f32,
    pub color: Color,
    /// Drawn in place of the colour when set.
    pub gradient: Option<GradientStyle>,
    /// Drawn in place of the colour when set.
    pub pattern: Option<PatternStyle>,
    pub line_join: LineJoin,
    pub line_cap: LineCap,
}

impl StrokeStyle {
    pub fn parse_line_join(name: &str) -> LineJoin {
        match name {
            "round" => LineJoin::Round,
            "bevel" => LineJoin::Bevel,
            _ => LineJoin::Miter,
        }
    }

    pub fn parse_line_cap(name: &str) -> LineCap {
        match name {
            "round" => LineCap::Round,
            "square" => LineCap::Square,
            _ => LineCap::Butt,
        }
    }

    fn canvas_stroke(&self, width: f32) -> Stroke {
        Stroke {
            width,
            // The canvas 2D default, tiny-skia defaults to 4.
            miter_limit: 10.0,
            line_cap: self.line_cap,
            line_join: self.line_join,
            dash: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct GlyphStyle {
    /// Font size in pixels.
    pub size: f32,
    /// How strongly outline points snap to whole pixels, from 0 to 100.
    pub sharpness: f32,
    pub fill: Color,
    /// Drawn in place of the fill colour when set.
    pub fill_gradient: Option<GradientStyle>,
    /// Drawn in place of the fill colour when set.
    pub fill_pattern: Option<PatternStyle>,
    pub stroke: Option<StrokeStyle>,
    pub shadow: Option<ShadowStyle>,
    /// A shadow cast inside the fill, as if the glyph were cut out of a surface.
    pub inner_shadow: Option<ShadowStyle>,
}

/// A gradient laid across a glyph's box, from the pen and the top of the line, an advance wide
/// and from the ascender to the descender, as snowb lays it.
#[derive(Debug, Clone, PartialEq)]
pub struct GradientStyle {
    pub kind: GradientKind,
    /// Colours by where they fall, from 0 at the start to 1 at the end.
    pub stops: Vec<(f32, Color)>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum GradientKind {
    /// Across the box's circle, towards `angle` degrees clockwise from the right.
    Linear { angle: f32 },
    /// Out from the box's centre to its circle.
    Radial,
}

impl GradientStyle {
    /// The gradient for a box `width` by `height`, in the glyph's own space, which drawing
    /// moves along with the outline.
    fn shader(&self, width: f32, height: f32) -> Option<Shader<'static>> {
        let mut sorted = self.stops.clone();
        sorted.sort_by(|first, second| first.0.total_cmp(&second.0));
        let stops: Vec<GradientStop> = sorted
            .into_iter()
            .map(|(offset, color)| GradientStop::new(offset, color))
            .collect();
        let center = Point::from_xy(width / 2.0, height / 2.0);
        let radius = width.max(height) / 2.0;

        match self.kind {
            GradientKind::Linear { angle } => {
                let point = |degrees: f32| {
                    let radians = degrees.to_radians();

                    Point::from_xy(
                        center.x + radius * radians.cos(),
                        center.y + radius * radians.sin(),
                    )
                };

                LinearGradient::new(
                    point(angle + 180.0),
                    point(angle),
                    stops,
                    SpreadMode::Pad,
                    Transform::identity(),
                )
            }
            GradientKind::Radial => RadialGradient::new(
                center,
                0.0,
                center,
                radius,
                stops,
                SpreadMode::Pad,
                Transform::identity(),
            ),
        }
    }
}

/// An image repeated across a glyph from the pen and the top of the line, like a canvas
/// pattern.
#[derive(Debug, Clone, PartialEq)]
pub struct PatternStyle {
    /// The image, with clear room past it along the ways it doesn't repeat.
    tile: Pixmap,
    scale: f32,
}

impl PatternStyle {
    /// `reach` is the farthest, in pixels, any glyph goes from where the pattern starts.
    pub fn new(image: &Pixmap, scale: f32, repeat_x: bool, repeat_y: bool, reach: f32) -> Self {
        // Wrapping into clear room stands in for not repeating, in both directions.
        let room = (reach * 2.0 / scale).ceil() as u32;
        let width = image.width() + if repeat_x { 0 } else { room };
        let height = image.height() + if repeat_y { 0 } else { room };
        let mut tile = Pixmap::new(width, height).expect("a pattern tile has a size");
        tile.draw_pixmap(
            0,
            0,
            image.as_ref(),
            &PixmapPaint::default(),
            Transform::identity(),
            None,
        );

        Self { tile, scale }
    }

    fn shader(&self) -> Shader<'_> {
        Pattern::new(
            self.tile.as_ref(),
            SpreadMode::Repeat,
            FilterQuality::Bilinear,
            1.0,
            Transform::from_scale(self.scale, self.scale),
        )
    }
}

/// A blurred copy of the glyph drawn beneath it, like a canvas shadow.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ShadowStyle {
    pub color: Color,
    /// Canvas `shadowBlur`, twice the Gaussian's standard deviation.
    pub blur: f32,
    pub offset_x: i32,
    pub offset_y: i32,
}

impl ShadowStyle {
    /// How far past the glyph the shadow can reach, as much as snowb leaves room for.
    pub fn extent(&self) -> i32 {
        (self.blur * 1.5).ceil() as i32 + self.offset_x.abs().max(self.offset_y.abs())
    }

    /// Draws the shadow of everything on `pixmap` beneath it.
    fn apply(&self, pixmap: &mut Pixmap) {
        let blurred = self.blurred_alpha(pixmap);
        let mut shadow = self.layer(pixmap, |x, y| self.offset_sample(&blurred, pixmap, x, y));
        shadow.draw_pixmap(
            0,
            0,
            pixmap.as_ref(),
            &PixmapPaint::default(),
            Transform::identity(),
            None,
        );
        *pixmap = shadow;
    }

    /// Casts the shadow of everything outside the ink onto the ink, as snowb does with an
    /// inverted mask clipped to the glyph.
    fn apply_inside(&self, pixmap: &mut Pixmap) {
        let blurred = self.blurred_alpha(pixmap);
        let width = pixmap.width() as usize;
        let alpha = |x: usize, y: usize| f32::from(pixmap.pixels()[y * width + x].alpha()) / 255.0;
        let shadow = self.layer(pixmap, |x, y| {
            (1.0 - self.offset_sample(&blurred, pixmap, x, y)) * alpha(x, y)
        });
        pixmap.draw_pixmap(
            0,
            0,
            shadow.as_ref(),
            &PixmapPaint::default(),
            Transform::identity(),
            None,
        );
    }

    fn blurred_alpha(&self, pixmap: &Pixmap) -> Vec<f32> {
        let alpha: Vec<f32> = pixmap
            .pixels()
            .iter()
            .map(|pixel| f32::from(pixel.alpha()) / 255.0)
            .collect();

        gaussian_blur(
            &alpha,
            pixmap.width() as usize,
            pixmap.height() as usize,
            self.blur / 2.0,
        )
    }

    /// The value the shadow carries to a pixel from where it was cast, or 0 from outside.
    fn offset_sample(&self, values: &[f32], pixmap: &Pixmap, x: usize, y: usize) -> f32 {
        let source_x = x as i32 - self.offset_x;
        let source_y = y as i32 - self.offset_y;
        let inside = (0..pixmap.width() as i32).contains(&source_x)
            && (0..pixmap.height() as i32).contains(&source_y);

        if inside {
            values[source_y as usize * pixmap.width() as usize + source_x as usize]
        } else {
            0.0
        }
    }

    /// A bitmap the size of `like` in the shadow's colour, as opaque as `coverage` says.
    fn layer(&self, like: &Pixmap, coverage: impl Fn(usize, usize) -> f32) -> Pixmap {
        let width = like.width() as usize;
        let mut layer =
            Pixmap::new(like.width(), like.height()).expect("shadow matches the glyph bitmap");

        for (index, pixel) in layer.pixels_mut().iter_mut().enumerate() {
            let mut color = self.color;
            color.apply_opacity(coverage(index % width, index / width));
            *pixel = color.premultiply().to_color_u8();
        }

        layer
    }
}

/// Blurs one channel with a Gaussian of standard deviation `sigma`, in rows then columns.
fn gaussian_blur(values: &[f32], width: usize, height: usize, sigma: f32) -> Vec<f32> {
    if sigma <= 0.0 {
        return values.to_vec();
    }

    let radius = (sigma * 3.0).ceil() as isize;
    let weights: Vec<f32> = (-radius..=radius)
        .map(|offset| (-(offset * offset) as f32 / (2.0 * sigma * sigma)).exp())
        .collect();
    let total: f32 = weights.iter().sum();
    let weights: Vec<f32> = weights.iter().map(|weight| weight / total).collect();
    let pass = |values: &[f32], step: usize, length: usize, lines: usize, line_step: usize| {
        let mut blurred = vec![0.0; values.len()];

        for line in 0..lines {
            for position in 0..length as isize {
                let sum: f32 = (-radius..=radius)
                    .zip(&weights)
                    .filter_map(|(offset, weight)| {
                        let sample = position + offset;
                        (0..length as isize)
                            .contains(&sample)
                            .then(|| weight * values[line * line_step + sample as usize * step])
                    })
                    .sum();
                blurred[line * line_step + position as usize * step] = sum;
            }
        }

        blurred
    };
    let rows = pass(values, 1, width, height, width);

    pass(&rows, width, height, width, 1)
}

/// A glyph's brightness bitmap and where it sits relative to the pen.
#[derive(Debug, Clone, PartialEq)]
pub struct RenderedGlyph {
    pub letter: char,
    pub width: u32,
    pub height: u32,
    /// One brightness byte per pixel, row by row.
    pub coverage: Vec<u8>,
    /// From the pen position to the left edge of the bitmap.
    pub x_offset: i32,
    /// From the top of the line to the top edge of the bitmap.
    pub y_offset: i32,
    pub advance: f32,
}

impl RenderedGlyph {
    /// A glyph with no ink, like a space, that only moves the pen.
    fn empty(letter: char, advance: f32) -> Self {
        Self {
            letter,
            width: 0,
            height: 0,
            coverage: Vec::new(),
            x_offset: 0,
            y_offset: 0,
            advance,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.width == 0 || self.height == 0
    }

    /// An image drawn as a glyph as it is, from the pen and the top of the line, cut to its
    /// ink unless `trim` is off, as snowb draws glyph images.
    pub fn from_image(letter: char, image: &Pixmap, trim: bool) -> Self {
        let advance = image.width() as f32;
        let bounds = if trim {
            GlyphRenderer::ink_bounds(image)
        } else {
            Some((0, 0, image.width(), image.height()))
        };
        let Some((left, top, width, height)) = bounds else {
            return Self::empty(letter, advance);
        };
        let coverage = image
            .pixels()
            .chunks_exact(image.width() as usize)
            .skip(top as usize)
            .take(height as usize)
            .flat_map(|row| &row[left as usize..(left + width) as usize])
            .map(|pixel| GlyphRenderer::brightness(*pixel))
            .collect();

        Self {
            letter,
            width,
            height,
            coverage,
            x_offset: left as i32,
            y_offset: top as i32,
            advance,
        }
    }

    /// The glyph in a box at least as large as `cell`, from the pen position and the top of
    /// the line, with ink outside it kept, like snowb's No Trim.
    pub fn untrimmed(&self, cell: Cell) -> Self {
        if self.is_empty() {
            return self.clone();
        }

        let left = cell.left.min(self.x_offset);
        let top = cell.top.min(self.y_offset);
        let right = (cell.left + cell.width as i32).max(self.x_offset + self.width as i32);
        let bottom = (cell.top + cell.height as i32).max(self.y_offset + self.height as i32);
        let (width, height) = ((right - left) as u32, (bottom - top) as u32);
        let mut coverage = vec![0; (width * height) as usize];
        let (shift_x, shift_y) = ((self.x_offset - left) as u32, (self.y_offset - top) as u32);

        for row in 0..self.height {
            let source = (row * self.width) as usize;
            let destination = ((row + shift_y) * width + shift_x) as usize;
            coverage[destination..destination + self.width as usize]
                .copy_from_slice(&self.coverage[source..source + self.width as usize]);
        }

        Self {
            letter: self.letter,
            width,
            height,
            coverage,
            x_offset: left,
            y_offset: top,
            advance: self.advance,
        }
    }
}

/// A box from the pen position and the top of the line, in whole pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Cell {
    pub left: i32,
    pub top: i32,
    pub width: u32,
    pub height: u32,
}

#[derive(Debug, Error, PartialEq)]
pub enum RenderError {
    #[error("no font has a glyph for {0:?}")]
    MissingGlyph(char),
    #[error("glyph source for {letter:?} refers to font {font_index}, which does not exist")]
    MissingSourceFont { letter: char, font_index: i32 },
    #[error("glyph source for {0:?} has no character to draw")]
    EmptySource(char),
}

/// The font's full name, such as `Comic Relief Regular`, or its family name.
pub fn face_name(face: &Face) -> String {
    [name_id::FULL_NAME, name_id::FAMILY]
        .into_iter()
        .find_map(|wanted| {
            face.names()
                .into_iter()
                .filter(|name| name.name_id == wanted && name.is_unicode())
                .find_map(|name| name.to_string())
        })
        .unwrap_or_default()
}

/// Names a font file by its contents, for listing the fonts of a project.
pub fn font_file_name(font: &[u8]) -> String {
    Face::parse(font, 0)
        .map(|face| face_name(&face))
        .ok()
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| "Unreadable font".to_owned())
}

/// An axis a variable font can be set along, such as weight from 200 to 700.
#[derive(Debug, Clone, PartialEq)]
pub struct FontAxis {
    /// The four-letter tag the setting is stored under, such as `wght`.
    pub tag: String,
    pub name: String,
    pub min: f32,
    pub default: f32,
    pub max: f32,
}

/// The axes a variable font offers, empty for other fonts.
pub fn variation_axes(font: &[u8]) -> Vec<FontAxis> {
    let Ok(face) = Face::parse(font, 0) else {
        return Vec::new();
    };

    face.variation_axes()
        .into_iter()
        .filter(|axis| !axis.hidden)
        .map(|axis| {
            let tag = axis.tag.to_string();
            let name = face
                .names()
                .into_iter()
                .filter(|name| name.name_id == axis.name_id && name.is_unicode())
                .find_map(|name| name.to_string())
                .unwrap_or_else(|| tag.clone());

            FontAxis {
                tag,
                name,
                min: axis.min_value,
                default: axis.def_value,
                max: axis.max_value,
            }
        })
        .collect()
}

/// Sets a face along the project's axes, like snowb does for every font. Axes the face lacks
/// are skipped.
pub fn apply_variations(face: &mut Face, settings: &BTreeMap<String, f32>) {
    for (tag, value) in settings {
        face.set_variation(Tag::from_bytes_lossy(tag.as_bytes()), *value);
    }
}

/// The font's PostScript name, which names a single face of a family.
pub fn post_script_name(font: &[u8]) -> Option<String> {
    let face = Face::parse(font, 0).ok()?;

    face.names()
        .into_iter()
        .filter(|name| name.name_id == name_id::POST_SCRIPT_NAME && name.is_unicode())
        .find_map(|name| name.to_string())
}

/// A font's line metrics in pixels, read from `hhea` like snowb's font library does.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct VerticalMetrics {
    pub ascender: f32,
    /// Negative, below the baseline.
    pub descender: f32,
    pub line_gap: f32,
}

impl VerticalMetrics {
    pub fn of(face: &Face, size: f32) -> Self {
        let hhea = face.tables().hhea;
        let scale = size / face.units_per_em() as f32;

        Self {
            ascender: hhea.ascender as f32 * scale,
            descender: hhea.descender as f32 * scale,
            line_gap: hhea.line_gap as f32 * scale,
        }
    }

    /// The line height as a multiple of the font size, snowb's default for new projects.
    pub fn line_height_ratio(&self, size: f32) -> f32 {
        ((self.ascender - self.descender + self.line_gap) / size).max(1.0)
    }
}

pub struct GlyphRenderer<'a> {
    faces: &'a [Face<'a>],
    style: GlyphStyle,
    /// Every glyph shares the main font's baseline, measured from the top of the line.
    baseline: f32,
    /// From the main font's ascender to its descender, how tall a gradient's box is.
    font_height: f32,
}

impl<'a> GlyphRenderer<'a> {
    /// Renders with `faces[0]` as the main font and the rest as fallbacks.
    pub fn new(faces: &'a [Face<'a>], style: GlyphStyle) -> Self {
        let metrics = faces
            .first()
            .map(|face| VerticalMetrics::of(face, style.size));
        let baseline = metrics.map_or(style.size, |metrics| metrics.ascender.ceil());
        let font_height =
            metrics.map_or(style.size, |metrics| metrics.ascender - metrics.descender);

        Self {
            faces,
            style,
            baseline,
            font_height,
        }
    }

    /// Renders `letter`, or the glyph `source` points at when the glyph is patched in.
    pub fn render(
        &self,
        letter: char,
        source: Option<&GlyphSource>,
    ) -> Result<RenderedGlyph, RenderError> {
        let (face, glyph_id, glyph_scale) = match source {
            Some(source) => self.source_glyph(letter, source)?,
            None => {
                let (face, glyph_id) = self.fallback_glyph(letter)?;

                (face, glyph_id, 1.0)
            }
        };
        let scale = self.style.size * glyph_scale / face.units_per_em() as f32;
        let mut advance = face.glyph_hor_advance(glyph_id).unwrap_or(0) as f32 * scale;
        let mut collector = PathCollector::new(scale, self.baseline, self.style.sharpness);

        if let Some(source) = source
            && let Some(bounds) = face.glyph_bounding_box(glyph_id)
        {
            let turn = OutlineTurn::new(source, bounds);
            // A glyph on its side is as wide as it was tall, keeping its side bearings.
            advance += turn.extra_width() * scale;
            collector.turn = turn;
        }

        face.outline_glyph(glyph_id, &mut collector);

        match collector.builder.finish() {
            Some(path) => Ok(self.rasterize(letter, &path, advance)),
            None => Ok(RenderedGlyph::empty(letter, advance)),
        }
    }

    /// The font a character is drawn from when no glyph source patches it in, by its place
    /// among the faces, with its glyph there.
    pub fn font_glyph(&self, letter: char) -> Option<(usize, GlyphId)> {
        self.faces.iter().enumerate().find_map(|(index, face)| {
            face.glyph_index(letter)
                .filter(|glyph| glyph.0 != 0)
                .map(|glyph| (index, glyph))
        })
    }

    /// The first font with a real glyph for `letter`, rather than its missing glyph box.
    fn fallback_glyph(&self, letter: char) -> Result<(&Face<'a>, GlyphId), RenderError> {
        self.faces
            .iter()
            .find_map(|face| {
                face.glyph_index(letter)
                    .filter(|glyph| glyph.0 != 0)
                    .map(|glyph| (face, glyph))
            })
            .ok_or(RenderError::MissingGlyph(letter))
    }

    fn source_glyph(
        &self,
        letter: char,
        source: &GlyphSource,
    ) -> Result<(&Face<'a>, GlyphId, f32), RenderError> {
        let face = usize::try_from(source.font_index)
            .ok()
            .and_then(|index| self.faces.get(index))
            .ok_or(RenderError::MissingSourceFont {
                letter,
                font_index: source.font_index,
            })?;
        let drawn_letter = source
            .letter
            .chars()
            .next()
            .ok_or(RenderError::EmptySource(letter))?;
        let glyph_id = face
            .glyph_index(drawn_letter)
            .ok_or(RenderError::MissingGlyph(drawn_letter))?;
        let scale = if source.scale == 0.0 {
            1.0
        } else {
            source.scale
        };

        Ok((face, glyph_id, scale))
    }

    fn rasterize(&self, letter: char, path: &Path, advance: f32) -> RenderedGlyph {
        let bounds = path.bounds();
        let stroke_extent = self
            .style
            .stroke
            .as_ref()
            .map_or(0.0, |stroke| stroke.mode.outside_extent(stroke.width));
        let shadow_extent = self.style.shadow.map_or(0, |shadow| shadow.extent());
        // Room for the stroke and shadow plus a pixel of anti-aliasing on each side.
        let margin = stroke_extent.ceil() + shadow_extent as f32 + 2.0;
        let left = bounds.left().floor();
        let top = bounds.top().floor();
        let width = (bounds.right().ceil() - left + 2.0 * margin) as u32;
        let height = (bounds.bottom().ceil() - top + 2.0 * margin) as u32;
        let translate_x = margin - left;
        let translate_y = margin - top;
        let mut pixmap =
            Pixmap::new(width.max(1), height.max(1)).expect("glyph bitmap dimensions are positive");
        self.draw_with_inner_shadow(
            &mut pixmap,
            path,
            Transform::from_translate(translate_x, translate_y),
            advance,
        );

        if let Some(shadow) = &self.style.shadow {
            shadow.apply(&mut pixmap);
        }

        let Some((ink_left, ink_top, ink_width, ink_height)) = Self::ink_bounds(&pixmap) else {
            return RenderedGlyph::empty(letter, advance);
        };

        let coverage = pixmap
            .pixels()
            .chunks_exact(pixmap.width() as usize)
            .skip(ink_top as usize)
            .take(ink_height as usize)
            .flat_map(|row| &row[ink_left as usize..(ink_left + ink_width) as usize])
            .map(|pixel| Self::brightness(*pixel))
            .collect();

        RenderedGlyph {
            letter,
            width: ink_width,
            height: ink_height,
            coverage,
            x_offset: ink_left as i32 - translate_x as i32,
            y_offset: ink_top as i32 - translate_y as i32,
            advance,
        }
    }

    /// Draws the glyph with its inner shadow on the fill and, like snowb, the stroke on top
    /// with the fill cut out of it.
    fn draw_with_inner_shadow(
        &self,
        pixmap: &mut Pixmap,
        path: &Path,
        transform: Transform,
        advance: f32,
    ) {
        let Some(inner_shadow) = &self.style.inner_shadow else {
            self.draw(pixmap, path, transform, advance);

            return;
        };

        if self.style.stroke.is_none() {
            self.draw(pixmap, path, transform, advance);
            inner_shadow.apply_inside(pixmap);

            return;
        }

        let mut shadowed =
            Pixmap::new(pixmap.width(), pixmap.height()).expect("matches the glyph bitmap");
        let fill_paint = self.paint(
            self.style.fill,
            self.style.fill_gradient.as_ref(),
            self.style.fill_pattern.as_ref(),
            advance,
        );
        shadowed.fill_path(path, &fill_paint, FillRule::Winding, transform, None);
        self.draw(pixmap, path, transform, advance);

        for (pixel, fill) in pixmap.pixels_mut().iter_mut().zip(shadowed.pixels()) {
            let kept = 255 - u32::from(fill.alpha());
            let scale = |channel: u8| ((u32::from(channel) * kept + 127) / 255) as u8;
            *pixel = PremultipliedColorU8::from_rgba(
                scale(pixel.red()),
                scale(pixel.green()),
                scale(pixel.blue()),
                scale(pixel.alpha()),
            )
            .expect("scaling every channel alike keeps colour within alpha");
        }

        inner_shadow.apply_inside(&mut shadowed);
        shadowed.draw_pixmap(
            0,
            0,
            pixmap.as_ref(),
            &PixmapPaint::default(),
            Transform::identity(),
            None,
        );
        *pixmap = shadowed;
    }

    /// Draws fill and stroke in the same order as snowb's canvas rendering.
    fn draw(&self, pixmap: &mut Pixmap, path: &Path, transform: Transform, advance: f32) {
        let fill_paint = self.paint(
            self.style.fill,
            self.style.fill_gradient.as_ref(),
            self.style.fill_pattern.as_ref(),
            advance,
        );

        let Some(stroke) = &self.style.stroke else {
            pixmap.fill_path(path, &fill_paint, FillRule::Winding, transform, None);

            return;
        };

        let stroke_paint = self.paint(
            stroke.color,
            stroke.gradient.as_ref(),
            stroke.pattern.as_ref(),
            advance,
        );

        match stroke.mode {
            StrokeMode::Outer => {
                // A double-width stroke with its inner half erased, then the fill on top.
                let canvas_stroke = stroke.canvas_stroke(stroke.width * 2.0);
                pixmap.stroke_path(path, &stroke_paint, &canvas_stroke, transform, None);
                let erase = Paint {
                    blend_mode: tiny_skia::BlendMode::Clear,
                    ..Paint::default()
                };
                pixmap.fill_path(path, &erase, FillRule::Winding, transform, None);
                pixmap.fill_path(path, &fill_paint, FillRule::Winding, transform, None);
            }
            StrokeMode::Center => {
                pixmap.fill_path(path, &fill_paint, FillRule::Winding, transform, None);
                let canvas_stroke = stroke.canvas_stroke(stroke.width);
                pixmap.stroke_path(path, &stroke_paint, &canvas_stroke, transform, None);
            }
            StrokeMode::Inner => {
                pixmap.fill_path(path, &fill_paint, FillRule::Winding, transform, None);
                let mut inside = Mask::new(pixmap.width(), pixmap.height())
                    .expect("mask matches the glyph bitmap");
                inside.fill_path(path, FillRule::Winding, true, transform);
                let canvas_stroke = stroke.canvas_stroke(stroke.width * 2.0);
                pixmap.stroke_path(
                    path,
                    &stroke_paint,
                    &canvas_stroke,
                    transform,
                    Some(&inside),
                );
            }
        }
    }

    /// The gradient across the glyph's box or the pattern when there is one, or else the
    /// colour.
    fn paint<'style>(
        &self,
        color: Color,
        gradient: Option<&GradientStyle>,
        pattern: Option<&'style PatternStyle>,
        advance: f32,
    ) -> Paint<'style> {
        let mut paint = Self::solid_paint(color);

        if let Some(shader) =
            gradient.and_then(|gradient| gradient.shader(advance, self.font_height))
        {
            paint.shader = shader;
        }

        if let Some(pattern) = pattern {
            paint.shader = pattern.shader();
        }

        paint
    }

    fn solid_paint(color: Color) -> Paint<'static> {
        let mut paint = Paint::default();
        paint.set_color(color);
        paint.anti_alias = true;

        paint
    }

    /// Luma of a pixel over black, using the same weights as Pillow's grayscale conversion.
    fn brightness(pixel: PremultipliedColorU8) -> u8 {
        let weighted = 299 * u32::from(pixel.red())
            + 587 * u32::from(pixel.green())
            + 114 * u32::from(pixel.blue());

        ((weighted + 500) / 1000) as u8
    }

    /// The left, top, width and height of the pixels with any brightness.
    fn ink_bounds(pixmap: &Pixmap) -> Option<(u32, u32, u32, u32)> {
        let mut left = pixmap.width();
        let mut top = pixmap.height();
        let mut right = 0;
        let mut bottom = 0;

        for (y, row) in (0..).zip(pixmap.pixels().chunks_exact(pixmap.width() as usize)) {
            let mut lit = (0..)
                .zip(row)
                .filter(|(_, pixel)| Self::brightness(**pixel) != 0);

            let Some((first, _)) = lit.next() else {
                continue;
            };

            let last = lit.last().map_or(first, |(x, _)| x);
            left = left.min(first);
            right = right.max(last + 1);
            top = top.min(y);
            bottom = y + 1;
        }

        (right > left).then(|| (left, top, right - left, bottom - top))
    }
}

/// Mirroring and turning a glyph around the centre of its outline, in font units with y up.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
struct OutlineTurn {
    center_x: f32,
    center_y: f32,
    width: f32,
    height: f32,
    flip_horizontal: bool,
    flip_vertical: bool,
    /// Clockwise quarter turns, 0 to 3.
    quarter_turns: u8,
}

impl OutlineTurn {
    fn new(source: &GlyphSource, bounds: ttf_parser::Rect) -> Self {
        Self {
            center_x: (bounds.x_min as f32 + bounds.x_max as f32) / 2.0,
            center_y: (bounds.y_min as f32 + bounds.y_max as f32) / 2.0,
            width: bounds.width() as f32,
            height: bounds.height() as f32,
            flip_horizontal: source.flip_horizontal,
            flip_vertical: source.flip_vertical,
            // Rounded to quarter turns, since only those keep pixel edges straight.
            quarter_turns: ((source.rotation as f32 / 90.0).round() as i32).rem_euclid(4) as u8,
        }
    }

    /// How much wider the glyph gets, in font units.
    fn extra_width(&self) -> f32 {
        if self.quarter_turns % 2 == 1 {
            self.height - self.width
        } else {
            0.0
        }
    }

    fn apply(&self, x: f32, y: f32) -> (f32, f32) {
        let mut dx = x - self.center_x;
        let mut dy = y - self.center_y;

        if self.flip_horizontal {
            dx = -dx;
        }

        if self.flip_vertical {
            dy = -dy;
        }

        for _ in 0..self.quarter_turns {
            // Clockwise with y up.
            (dx, dy) = (dy, -dx);
        }

        // Centred in the new width, so the left side bearing stays put.
        let center_x = self.center_x + self.extra_width() / 2.0;

        (center_x + dx, self.center_y + dy)
    }
}

/// Collects a glyph outline in pixels, y down from the top of the line.
struct PathCollector {
    builder: PathBuilder,
    scale: f32,
    baseline: f32,
    snap_strength: f32,
    turn: OutlineTurn,
}

impl PathCollector {
    fn new(scale: f32, baseline: f32, sharpness: f32) -> Self {
        Self {
            builder: PathBuilder::new(),
            scale,
            baseline,
            snap_strength: sharpness / 100.0,
            turn: OutlineTurn::default(),
        }
    }

    /// Pulls a coordinate towards the nearest whole pixel, as snowb's sharpness does.
    fn snap(&self, value: f32) -> f32 {
        value * (1.0 - self.snap_strength) + self.snap_strength * value.round()
    }

    fn point(&self, x: f32, y: f32) -> (f32, f32) {
        let (x, y) = if self.turn == OutlineTurn::default() {
            (x, y)
        } else {
            self.turn.apply(x, y)
        };

        (
            self.snap(x * self.scale),
            self.snap(self.baseline - y * self.scale),
        )
    }
}

impl OutlineBuilder for PathCollector {
    fn move_to(&mut self, x: f32, y: f32) {
        let (x, y) = self.point(x, y);
        self.builder.move_to(x, y);
    }

    fn line_to(&mut self, x: f32, y: f32) {
        let (x, y) = self.point(x, y);
        self.builder.line_to(x, y);
    }

    fn quad_to(&mut self, control_x: f32, control_y: f32, x: f32, y: f32) {
        let (control_x, control_y) = self.point(control_x, control_y);
        let (x, y) = self.point(x, y);
        self.builder.quad_to(control_x, control_y, x, y);
    }

    fn curve_to(
        &mut self,
        first_x: f32,
        first_y: f32,
        second_x: f32,
        second_y: f32,
        x: f32,
        y: f32,
    ) {
        let (first_x, first_y) = self.point(first_x, first_y);
        let (second_x, second_y) = self.point(second_x, second_y);
        let (x, y) = self.point(x, y);
        self.builder
            .cubic_to(first_x, first_y, second_x, second_y, x, y);
    }

    fn close(&mut self) {
        self.builder.close();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::sample_font;

    fn plain_style() -> GlyphStyle {
        GlyphStyle {
            size: 110.0,
            sharpness: 0.0,
            fill: Color::WHITE,
            fill_gradient: None,
            fill_pattern: None,
            stroke: None,
            shadow: None,
            inner_shadow: None,
        }
    }

    fn outer_stroke(color: Color) -> GlyphStyle {
        GlyphStyle {
            stroke: Some(StrokeStyle {
                mode: StrokeMode::Outer,
                width: 8.0,
                color,
                gradient: None,
                pattern: None,
                line_join: LineJoin::Round,
                line_cap: LineCap::Round,
            }),
            ..plain_style()
        }
    }

    /// Renders with the sample font as both the main font and a fallback.
    fn render(style: GlyphStyle, letter: char, source: Option<&GlyphSource>) -> RenderedGlyph {
        let bytes = sample_font();
        let faces = [
            Face::parse(&bytes, 0).unwrap(),
            Face::parse(&bytes, 0).unwrap(),
        ];

        GlyphRenderer::new(&faces, style)
            .render(letter, source)
            .unwrap()
    }

    fn source(font_index: i32, letter: &str, scale: f32) -> GlyphSource {
        GlyphSource {
            font_index,
            letter: letter.to_owned(),
            scale,
            ..Default::default()
        }
    }

    fn shadowed(color: Color, blur: f32) -> GlyphStyle {
        GlyphStyle {
            shadow: Some(ShadowStyle {
                color,
                blur,
                offset_x: 6,
                offset_y: 4,
            }),
            ..plain_style()
        }
    }

    #[test]
    fn draws_a_shadow_beneath_the_glyph_in_its_brightness() {
        let plain = render(plain_style(), '1', None);
        let hard = render(
            shadowed(Color::from_rgba8(128, 128, 128, 255), 0.0),
            '1',
            None,
        );
        let soft = render(
            shadowed(Color::from_rgba8(128, 128, 128, 255), 8.0),
            '1',
            None,
        );
        let pixel = |glyph: &RenderedGlyph, x: i32, y: i32| {
            glyph.coverage
                [((y - glyph.y_offset) as u32 * glyph.width + (x - glyph.x_offset) as u32) as usize]
        };
        let (right, bottom) = (
            plain.x_offset + plain.width as i32 - 1,
            plain.y_offset + plain.height as i32 - 1,
        );

        assert_eq!(hard.width, plain.width + 6);
        assert_eq!(hard.height, plain.height + 4);
        assert_eq!(
            (hard.x_offset, hard.y_offset),
            (plain.x_offset, plain.y_offset)
        );
        assert_eq!(
            pixel(&hard, right + 6, bottom + 4),
            pixel(&plain, right, bottom) / 2
        );
        assert!(soft.width > hard.width && soft.x_offset < hard.x_offset);
        // A black shadow adds no brightness, which is all a font page keeps.
        assert_eq!(render(shadowed(Color::BLACK, 8.0), '1', None), plain);
    }

    #[test]
    fn casts_an_inner_shadow_on_the_fill_beneath_the_stroke() {
        let inner = Some(ShadowStyle {
            color: Color::BLACK,
            blur: 0.0,
            offset_x: 4,
            offset_y: 4,
        });
        let plain = render(plain_style(), '1', None);
        let shadowed = render(
            GlyphStyle {
                inner_shadow: inner,
                ..plain_style()
            },
            '1',
            None,
        );
        let stroked = render(
            outer_stroke(Color::from_rgba8(128, 128, 128, 255)),
            '1',
            None,
        );
        let stroked_shadowed = render(
            GlyphStyle {
                inner_shadow: inner,
                ..outer_stroke(Color::from_rgba8(128, 128, 128, 255))
            },
            '1',
            None,
        );
        let total = |glyph: &RenderedGlyph| {
            glyph
                .coverage
                .iter()
                .map(|&value| u32::from(value))
                .sum::<u32>()
        };
        let top_row = |glyph: &RenderedGlyph| glyph.coverage[..glyph.width as usize].to_vec();

        assert_eq!(
            (
                shadowed.width,
                shadowed.height,
                shadowed.x_offset,
                shadowed.y_offset
            ),
            (plain.width, plain.height, plain.x_offset, plain.y_offset)
        );
        assert!(total(&shadowed) < total(&plain) * 9 / 10);
        assert!(
            shadowed
                .coverage
                .iter()
                .zip(&plain.coverage)
                .all(|(shadowed, plain)| shadowed <= plain)
        );
        assert!(shadowed.coverage.contains(&255));
        // The outer stroke rings the fill and stays as it was over the shadow.
        assert_eq!(top_row(&stroked_shadowed), top_row(&stroked));
        assert!(total(&stroked_shadowed) < total(&stroked));
    }

    #[test]
    fn fills_with_a_gradient_across_the_glyph_box() {
        let gradient = |kind: GradientKind| GlyphStyle {
            fill_gradient: Some(GradientStyle {
                kind,
                stops: vec![(0.0, Color::WHITE), (1.0, Color::BLACK)],
            }),
            ..plain_style()
        };
        let brightest_in_row = |glyph: &RenderedGlyph, row: u32| {
            let start = (row * glyph.width) as usize;

            glyph.coverage[start..start + glyph.width as usize]
                .iter()
                .copied()
                .max()
                .unwrap()
        };
        let downwards = render(gradient(GradientKind::Linear { angle: 90.0 }), '1', None);
        let upwards = render(gradient(GradientKind::Linear { angle: 270.0 }), '1', None);
        let radial = render(gradient(GradientKind::Radial), '1', None);
        // The first and last rows are only partly covered, so they're left out.
        let (first, last) = (1, downwards.height - 2);
        let middle = radial.height / 2;

        assert!(brightest_in_row(&downwards, first) > brightest_in_row(&downwards, last) + 80);
        assert!(brightest_in_row(&upwards, first) + 80 < brightest_in_row(&upwards, last));
        // White at the box's centre, fading out towards its top and bottom.
        assert!(brightest_in_row(&radial, middle) > brightest_in_row(&radial, first) + 40);
        assert!(
            brightest_in_row(&radial, middle) > brightest_in_row(&radial, radial.height - 2) + 40
        );
    }

    #[test]
    fn fills_with_a_pattern_repeated_from_the_pen() {
        // White and black columns, each scaled to 4 pixels wide.
        let mut stripes = Pixmap::new(2, 1).unwrap();
        stripes.pixels_mut()[0] = Color::WHITE.premultiply().to_color_u8();
        stripes.pixels_mut()[1] = Color::BLACK.premultiply().to_color_u8();
        let patterned = |repeat: bool| GlyphStyle {
            fill_pattern: Some(PatternStyle::new(&stripes, 4.0, repeat, repeat, 500.0)),
            ..plain_style()
        };
        let striped = render(patterned(true), '0', None);
        let plain = render(plain_style(), '0', None);
        let width = striped.width as usize;
        // Pairs of fully inked pixels 8 apart, where the stripes come round again.
        let pairs: Vec<(u8, u8)> = (0..striped.coverage.len() - 8)
            .filter(|&index| index % width + 8 < width)
            .filter(|&index| plain.coverage[index] == 255 && plain.coverage[index + 8] == 255)
            .map(|index| (striped.coverage[index], striped.coverage[index + 8]))
            .collect();

        assert_eq!(
            (striped.width, striped.x_offset),
            (plain.width, plain.x_offset)
        );
        assert!(pairs.len() > 100);
        assert!(
            pairs
                .iter()
                .all(|(first, second)| first.abs_diff(*second) <= 2)
        );
        assert!(pairs.iter().any(|(first, _)| *first > 200));
        assert!(pairs.iter().any(|(first, _)| *first < 40));
        // One 8 by 4 pixel corner of stripes, which the glyph's ink doesn't reach.
        assert!(render(patterned(false), '0', None).is_empty());
    }

    #[test]
    fn draws_an_image_as_a_glyph_cut_to_its_ink() {
        let mut image = Pixmap::new(6, 5).unwrap();
        image.pixels_mut()[2 * 6 + 3] = Color::WHITE.premultiply().to_color_u8();
        image.pixels_mut()[3 * 6 + 4] = Color::from_rgba8(255, 255, 255, 128)
            .premultiply()
            .to_color_u8();

        let trimmed = RenderedGlyph::from_image('★', &image, true);
        let whole = RenderedGlyph::from_image('★', &image, false);

        assert_eq!(
            (
                trimmed.width,
                trimmed.height,
                trimmed.x_offset,
                trimmed.y_offset
            ),
            (2, 2, 3, 2)
        );
        assert_eq!(trimmed.coverage, [255, 0, 0, 128]);
        assert_eq!(trimmed.advance, 6.0);
        assert_eq!((whole.width, whole.height, whole.x_offset), (6, 5, 0));
        assert!(RenderedGlyph::from_image(' ', &Pixmap::new(4, 4).unwrap(), true).is_empty());
    }

    #[test]
    fn blurs_without_losing_ink() {
        let mut values = vec![0.0; 21 * 21];
        values[10 * 21 + 10] = 1.0;
        let blurred = gaussian_blur(&values, 21, 21, 2.0);

        assert!((blurred.iter().sum::<f32>() - 1.0).abs() < 1e-4);
        assert!(blurred[10 * 21 + 10] < 0.1 && blurred[10 * 21 + 12] > 0.0);
        assert_eq!(gaussian_blur(&values, 21, 21, 0.0), values);
    }

    #[test]
    fn renders_glyphs_below_line_top_and_spaces_as_advance_only() {
        let glyph = render(plain_style(), '0', None);
        let space = render(plain_style(), ' ', None);

        assert!(!glyph.is_empty());
        assert_eq!(glyph.coverage.len(), (glyph.width * glyph.height) as usize);
        assert!(glyph.coverage.contains(&255));
        assert!(glyph.y_offset > 0 && glyph.x_offset >= 0);
        assert!(glyph.advance > glyph.width as f32 * 0.8);
        assert!(space.is_empty() && space.advance > 0.0);
    }

    #[test]
    fn outer_stroke_grows_glyph_by_its_width_unless_it_is_dark() {
        let plain = render(plain_style(), '1', None);
        let stroked = render(outer_stroke(Color::WHITE), '1', None);
        let dark = render(outer_stroke(Color::BLACK), '1', None);

        assert!((stroked.width as i32 - plain.width as i32 - 16).abs() <= 1);
        assert!((stroked.x_offset - (plain.x_offset - 8)).abs() <= 1);
        assert_eq!((dark.width, dark.height), (plain.width, plain.height));
    }

    #[test]
    fn draws_and_scales_glyphs_from_a_source_font() {
        let seven = render(plain_style(), '7', None);
        let patched = render(plain_style(), '#', Some(&source(1, "7", 0.0)));
        let halved = render(plain_style(), '#', Some(&source(0, "7", 0.5)));

        assert_eq!(patched.letter, '#');
        assert_eq!(patched.coverage, seven.coverage);
        assert_eq!(patched.advance, seven.advance);
        assert!((halved.height as f32 - seven.height as f32 / 2.0).abs() <= 2.0);
        assert!((halved.advance - seven.advance / 2.0).abs() < 0.01);
    }

    #[test]
    fn mirrors_and_turns_source_glyphs() {
        let seven = render(plain_style(), '7', None);
        let flipped = render(
            plain_style(),
            '#',
            Some(&GlyphSource {
                flip_horizontal: true,
                flip_vertical: true,
                ..source(0, "7", 1.0)
            }),
        );
        let half_turn = render(
            plain_style(),
            '#',
            Some(&GlyphSource {
                rotation: 180,
                ..source(0, "7", 1.0)
            }),
        );
        let quarter_turn = render(
            plain_style(),
            '#',
            Some(&GlyphSource {
                rotation: 90,
                ..source(0, "7", 1.0)
            }),
        );
        // A 7's bar is at the top, so after a half turn most ink is at the bottom.
        let top_heavy = |glyph: &RenderedGlyph| {
            let half = (glyph.width * (glyph.height / 2)) as usize;
            let ink = |pixels: &[u8]| pixels.iter().map(|&value| u32::from(value)).sum::<u32>();

            ink(&glyph.coverage[..half]) > ink(&glyph.coverage[glyph.coverage.len() - half..])
        };

        // Mirroring both ways is a half turn.
        assert_eq!(flipped.coverage, half_turn.coverage);
        assert!(top_heavy(&seven) && !top_heavy(&half_turn));
        assert!(half_turn.width.abs_diff(seven.width) <= 1);
        assert!(quarter_turn.width.abs_diff(seven.height) <= 1);
        assert!(quarter_turn.height.abs_diff(seven.width) <= 1);
        assert!(quarter_turn.advance > seven.advance);
    }

    #[test]
    fn reports_missing_source_font() {
        let bytes = sample_font();
        let faces = [Face::parse(&bytes, 0).unwrap()];

        assert_eq!(
            GlyphRenderer::new(&faces, plain_style()).render('#', Some(&source(3, "x", 1.0))),
            Err(RenderError::MissingSourceFont {
                letter: '#',
                font_index: 3
            })
        );
    }

    #[test]
    fn full_sharpness_snaps_points_to_pixels() {
        let collector = PathCollector::new(1.0, 0.0, 100.0);

        assert_eq!(collector.point(3.4, -7.6), (3.0, 8.0));
    }
}
