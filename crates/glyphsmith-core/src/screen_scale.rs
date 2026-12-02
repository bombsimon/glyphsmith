//! Scaling a project designed for one screen size to another, so text keeps its proportions.
//!
//! Pixel values are multiplied by the ratio of the screens' shorter sides and rounded, since the
//! watch draws whole pixels. Relative values such as line height and icon scale stay as they are.

use crate::sbf::{Metric, Project, Shadow};

/// The shorter screen side the project's pixel values were chosen for, when it scales.
pub fn reference_screen(project: &Project) -> Option<u32> {
    project
        .style
        .as_ref()
        .and_then(|style| style.font.as_ref())
        .and_then(|font| u32::try_from(font.reference_screen).ok())
        .filter(|screen| *screen > 0)
}

/// The project as it should be built for a screen whose shorter side is `screen` pixels.
///
/// Projects without a reference screen are returned unchanged.
pub fn scale_for_screen(project: &Project, screen: u32) -> Project {
    let mut scaled = project.clone();

    let Some(reference) = reference_screen(project) else {
        return scaled;
    };

    if reference == screen {
        return scaled;
    }

    let ratio = screen as f64 / reference as f64;

    if let Some(style) = scaled.style.as_mut() {
        if let Some(font) = style.font.as_mut() {
            font.size = scale_pixels(font.size, ratio).max(1);
            font.reference_screen = screen as i32;
        }

        if let Some(stroke) = style.stroke.as_mut() {
            stroke.width = scale_line(stroke.width, ratio);
        }

        for shadow in [style.shadow.as_mut(), style.inner_shadow.as_mut()]
            .into_iter()
            .flatten()
        {
            scale_shadow(shadow, ratio);
        }
    }

    for glyph in scaled.glyphs.values_mut() {
        if let Some(metric) = glyph.adjust_metric.as_mut() {
            scale_metric(metric, ratio);
        }

        for amount in glyph.kerning.values_mut() {
            *amount = scale_pixels(*amount, ratio);
        }
    }

    if let Some(metric) = scaled.global_adjust_metric.as_mut() {
        scale_metric(metric, ratio);
    }

    scaled
}

fn scale_pixels(value: i32, ratio: f64) -> i32 {
    (value as f64 * ratio).round() as i32
}

/// Scales a line width, keeping a line that exists at least one pixel wide.
fn scale_line(width: i32, ratio: f64) -> i32 {
    if width <= 0 {
        return width;
    }

    scale_pixels(width, ratio).max(1)
}

fn scale_metric(metric: &mut Metric, ratio: f64) {
    metric.x_advance = scale_pixels(metric.x_advance, ratio);
    metric.x_offset = scale_pixels(metric.x_offset, ratio);
    metric.y_offset = scale_pixels(metric.y_offset, ratio);
}

fn scale_shadow(shadow: &mut Shadow, ratio: f64) {
    shadow.blur = scale_line(shadow.blur, ratio);
    shadow.offset_x = scale_pixels(shadow.offset_x, ratio);
    shadow.offset_y = scale_pixels(shadow.offset_y, ratio);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sbf::{self, GlyphSource};

    const SAMPLE: &[u8] = include_bytes!("../tests/fixtures/comic_relief_110_stroke.sbf");

    fn sample_designed_for(screen: i32) -> Project {
        let mut project = sbf::decode(SAMPLE).unwrap();
        let font = project.style.as_mut().unwrap().font.as_mut().unwrap();
        font.reference_screen = screen;

        project
    }

    fn font_size(project: &Project) -> i32 {
        project.style.as_ref().unwrap().font.as_ref().unwrap().size
    }

    fn stroke_width(project: &Project) -> i32 {
        project
            .style
            .as_ref()
            .unwrap()
            .stroke
            .as_ref()
            .unwrap()
            .width
    }

    #[test]
    fn leaves_projects_without_reference_unchanged() {
        let project = sbf::decode(SAMPLE).unwrap();

        assert_eq!(reference_screen(&project), None);
        assert_eq!(scale_for_screen(&project, 260), project);
    }

    #[test]
    fn scales_size_and_stroke_by_screen_ratio() {
        let project = sample_designed_for(454);

        let scaled = scale_for_screen(&project, 260);

        assert_eq!(font_size(&scaled), 63);
        assert_eq!(stroke_width(&scaled), 5);
        assert_eq!(reference_screen(&scaled), Some(260));
        assert_eq!(scale_for_screen(&project, 454), project);
    }

    #[test]
    fn keeps_thin_strokes_visible() {
        let mut project = sample_designed_for(454);
        project
            .style
            .as_mut()
            .unwrap()
            .stroke
            .as_mut()
            .unwrap()
            .width = 1;

        assert_eq!(stroke_width(&scale_for_screen(&project, 218)), 1);
    }

    #[test]
    fn scales_glyph_nudges_but_not_icon_scale() {
        let mut project = sample_designed_for(208);
        let glyph = project.glyphs.get_mut("0").unwrap();
        glyph.adjust_metric = Some(Metric {
            x_advance: 2,
            x_offset: 0,
            y_offset: -3,
        });
        glyph.source = Some(GlyphSource {
            font_index: 0,
            letter: "8".to_owned(),
            scale: 0.85,
        });

        let scaled = scale_for_screen(&project, 416);
        let glyph = &scaled.glyphs["0"];

        assert_eq!(
            glyph.adjust_metric,
            Some(Metric {
                x_advance: 4,
                x_offset: 0,
                y_offset: -6,
            })
        );
        assert_eq!(glyph.source.as_ref().unwrap().scale, 0.85);
    }

    #[test]
    fn keeps_reference_screen_through_saving() {
        let project = sample_designed_for(416);

        let reopened = sbf::decode(&sbf::encode(&project)).unwrap();

        assert_eq!(reference_screen(&reopened), Some(416));
    }
}
