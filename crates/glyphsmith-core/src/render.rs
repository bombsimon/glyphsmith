//! Rasterises glyph outlines the way snowb draws them on a canvas.
//!
//! Glyphs are composited over black and reduced to brightness, since that is what the Connect IQ
//! compiler reads from a font page.

use thiserror::Error;
use tiny_skia::{
    Color, FillRule, LineCap, LineJoin, Mask, Paint, Path, PathBuilder, Pixmap, Stroke, Transform,
};
use ttf_parser::{Face, OutlineBuilder, name_id};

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
    pub stroke: Option<StrokeStyle>,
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
    pub fn is_empty(&self) -> bool {
        self.width == 0 || self.height == 0
    }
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
}

impl<'a> GlyphRenderer<'a> {
    /// Renders with `faces[0]` as the main font and the rest as fallbacks.
    pub fn new(faces: &'a [Face<'a>], style: GlyphStyle) -> Self {
        let baseline = faces
            .first()
            .map(|face| (VerticalMetrics::of(face, style.size).ascender).ceil())
            .unwrap_or(style.size);

        Self {
            faces,
            style,
            baseline,
        }
    }

    /// Renders `letter`, or the glyph `source` points at when the glyph is patched in.
    pub fn render(
        &self,
        letter: char,
        source: Option<&GlyphSource>,
    ) -> Result<RenderedGlyph, RenderError> {
        let (face, drawn_letter, glyph_scale) = match source {
            Some(source) => self.source_face(letter, source)?,
            None => (self.fallback_face(letter)?, letter, 1.0),
        };
        let glyph_id = face
            .glyph_index(drawn_letter)
            .ok_or(RenderError::MissingGlyph(drawn_letter))?;
        let scale = self.style.size * glyph_scale / face.units_per_em() as f32;
        let advance = face.glyph_hor_advance(glyph_id).unwrap_or(0) as f32 * scale;
        let mut collector = PathCollector::new(scale, self.baseline, self.style.sharpness);
        face.outline_glyph(glyph_id, &mut collector);

        match collector.builder.finish() {
            Some(path) => Ok(self.rasterize(letter, &path, advance)),
            None => Ok(RenderedGlyph {
                letter,
                width: 0,
                height: 0,
                coverage: Vec::new(),
                x_offset: 0,
                y_offset: 0,
                advance,
            }),
        }
    }

    fn fallback_face(&self, letter: char) -> Result<&Face<'a>, RenderError> {
        self.faces
            .iter()
            .find(|face| face.glyph_index(letter).is_some_and(|glyph| glyph.0 != 0))
            .ok_or(RenderError::MissingGlyph(letter))
    }

    fn source_face(
        &self,
        letter: char,
        source: &GlyphSource,
    ) -> Result<(&Face<'a>, char, f32), RenderError> {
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
        let scale = if source.scale == 0.0 {
            1.0
        } else {
            source.scale
        };

        Ok((face, drawn_letter, scale))
    }

    fn rasterize(&self, letter: char, path: &Path, advance: f32) -> RenderedGlyph {
        let bounds = path.bounds();
        let stroke_extent = self
            .style
            .stroke
            .as_ref()
            .map_or(0.0, |stroke| stroke.mode.outside_extent(stroke.width));
        // Room for the stroke plus a pixel of anti-aliasing on each side.
        let margin = stroke_extent.ceil() + 2.0;
        let left = bounds.left().floor();
        let top = bounds.top().floor();
        let width = (bounds.right().ceil() - left + 2.0 * margin) as u32;
        let height = (bounds.bottom().ceil() - top + 2.0 * margin) as u32;
        let translate_x = margin - left;
        let translate_y = margin - top;
        let mut pixmap =
            Pixmap::new(width.max(1), height.max(1)).expect("glyph bitmap dimensions are positive");
        self.draw(
            &mut pixmap,
            path,
            Transform::from_translate(translate_x, translate_y),
        );
        let brightness = Self::brightness(&pixmap);

        let Some((ink_left, ink_top, ink_width, ink_height)) =
            Self::ink_bounds(&brightness, pixmap.width(), pixmap.height())
        else {
            return RenderedGlyph {
                letter,
                width: 0,
                height: 0,
                coverage: Vec::new(),
                x_offset: 0,
                y_offset: 0,
                advance,
            };
        };

        let coverage = (ink_top..ink_top + ink_height)
            .flat_map(|row| {
                let start = (row * pixmap.width() + ink_left) as usize;

                brightness[start..start + ink_width as usize]
                    .iter()
                    .copied()
            })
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

    /// Draws fill and stroke in the same order as snowb's canvas rendering.
    fn draw(&self, pixmap: &mut Pixmap, path: &Path, transform: Transform) {
        let fill_paint = Self::solid_paint(self.style.fill);

        let Some(stroke) = &self.style.stroke else {
            pixmap.fill_path(path, &fill_paint, FillRule::Winding, transform, None);

            return;
        };

        let stroke_paint = Self::solid_paint(stroke.color);

        match stroke.mode {
            StrokeMode::Outer => {
                // A double-width stroke with its inner half erased, then the fill on top.
                let canvas_stroke = stroke.canvas_stroke(stroke.width * 2.0);
                pixmap.stroke_path(path, &stroke_paint, &canvas_stroke, transform, None);
                let erase = Paint {
                    blend_mode: tiny_skia::BlendMode::Clear,
                    anti_alias: true,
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

    fn solid_paint(color: Color) -> Paint<'static> {
        let mut paint = Paint::default();
        paint.set_color(color);
        paint.anti_alias = true;

        paint
    }

    /// Luma of each pixel over black, using the same weights as Pillow's grayscale conversion.
    fn brightness(pixmap: &Pixmap) -> Vec<u8> {
        pixmap
            .pixels()
            .iter()
            .map(|pixel| {
                let weighted = 299 * pixel.red() as u32
                    + 587 * pixel.green() as u32
                    + 114 * pixel.blue() as u32;

                ((weighted + 500) / 1000) as u8
            })
            .collect()
    }

    fn ink_bounds(brightness: &[u8], width: u32, height: u32) -> Option<(u32, u32, u32, u32)> {
        let mut left = width;
        let mut top = height;
        let mut right = 0;
        let mut bottom = 0;

        for (index, value) in brightness.iter().enumerate() {
            if *value == 0 {
                continue;
            }

            let x = index as u32 % width;
            let y = index as u32 / width;
            left = left.min(x);
            top = top.min(y);
            right = right.max(x + 1);
            bottom = bottom.max(y + 1);
        }

        (right > left).then(|| (left, top, right - left, bottom - top))
    }
}

/// Collects a glyph outline in pixels, y down from the top of the line.
struct PathCollector {
    builder: PathBuilder,
    scale: f32,
    baseline: f32,
    snap_strength: f32,
}

impl PathCollector {
    fn new(scale: f32, baseline: f32, sharpness: f32) -> Self {
        Self {
            builder: PathBuilder::new(),
            scale,
            baseline,
            snap_strength: sharpness / 100.0,
        }
    }

    /// Pulls a coordinate towards the nearest whole pixel, as snowb's sharpness does.
    fn snap(&self, value: f32) -> f32 {
        value * (1.0 - self.snap_strength) + self.snap_strength * value.round()
    }

    fn point(&self, x: f32, y: f32) -> (f32, f32) {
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
    use crate::sbf;

    const SAMPLE: &[u8] = include_bytes!("../tests/fixtures/comic_relief_110_stroke.sbf");

    fn font_bytes() -> Vec<u8> {
        let project = sbf::decode(SAMPLE).unwrap();

        project.style.unwrap().font.unwrap().fonts.remove(0).font
    }

    fn plain_style() -> GlyphStyle {
        GlyphStyle {
            size: 110.0,
            sharpness: 0.0,
            fill: Color::WHITE,
            stroke: None,
        }
    }

    fn render(style: GlyphStyle, letter: char) -> RenderedGlyph {
        let bytes = font_bytes();
        let faces = [Face::parse(&bytes, 0).unwrap()];

        GlyphRenderer::new(&faces, style)
            .render(letter, None)
            .unwrap()
    }

    #[test]
    fn renders_glyph_below_line_top() {
        let glyph = render(plain_style(), '0');

        assert!(!glyph.is_empty());
        assert_eq!(glyph.coverage.len(), (glyph.width * glyph.height) as usize);
        assert!(glyph.coverage.contains(&255));
        assert!(glyph.y_offset > 0 && glyph.x_offset >= 0);
        assert!(glyph.advance > glyph.width as f32 * 0.8);
    }

    #[test]
    fn renders_space_as_advance_only() {
        let glyph = render(plain_style(), ' ');

        assert!(glyph.is_empty());
        assert!(glyph.advance > 0.0);
    }

    #[test]
    fn outer_stroke_grows_glyph_by_its_width() {
        let plain = render(plain_style(), '1');
        let stroked = render(
            GlyphStyle {
                stroke: Some(StrokeStyle {
                    mode: StrokeMode::Outer,
                    width: 8.0,
                    color: Color::WHITE,
                    line_join: LineJoin::Round,
                    line_cap: LineCap::Round,
                }),
                ..plain_style()
            },
            '1',
        );

        assert!((stroked.width as i32 - plain.width as i32 - 16).abs() <= 1);
        assert!((stroked.x_offset - (plain.x_offset - 8)).abs() <= 1);
    }

    #[test]
    fn dark_stroke_leaves_only_the_fill() {
        let plain = render(plain_style(), '1');
        let stroked = render(
            GlyphStyle {
                stroke: Some(StrokeStyle {
                    mode: StrokeMode::Outer,
                    width: 8.0,
                    color: Color::BLACK,
                    line_join: LineJoin::Round,
                    line_cap: LineCap::Round,
                }),
                ..plain_style()
            },
            '1',
        );

        assert_eq!((stroked.width, stroked.height), (plain.width, plain.height));
    }

    #[test]
    fn draws_glyph_from_source_font() {
        let bytes = font_bytes();
        let faces = [
            Face::parse(&bytes, 0).unwrap(),
            Face::parse(&bytes, 0).unwrap(),
        ];
        let renderer = GlyphRenderer::new(&faces, plain_style());
        let source = GlyphSource {
            font_index: 1,
            letter: "7".to_owned(),
            scale: 0.0,
        };

        let patched = renderer.render('#', Some(&source)).unwrap();
        let seven = renderer.render('7', None).unwrap();

        assert_eq!(patched.letter, '#');
        assert_eq!(patched.coverage, seven.coverage);
        assert_eq!(patched.advance, seven.advance);
    }

    #[test]
    fn scales_source_glyph() {
        let bytes = font_bytes();
        let faces = [Face::parse(&bytes, 0).unwrap()];
        let renderer = GlyphRenderer::new(&faces, plain_style());
        let half = GlyphSource {
            font_index: 0,
            letter: "8".to_owned(),
            scale: 0.5,
        };

        let full = renderer.render('8', None).unwrap();
        let halved = renderer.render('#', Some(&half)).unwrap();

        assert!((halved.height as f32 - full.height as f32 / 2.0).abs() <= 2.0);
        assert!((halved.advance - full.advance / 2.0).abs() < 0.01);
    }

    #[test]
    fn reports_missing_source_font() {
        let bytes = font_bytes();
        let faces = [Face::parse(&bytes, 0).unwrap()];
        let renderer = GlyphRenderer::new(&faces, plain_style());
        let source = GlyphSource {
            font_index: 3,
            letter: "x".to_owned(),
            scale: 1.0,
        };

        assert_eq!(
            renderer.render('#', Some(&source)),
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
