//! Scaling a project designed for one screen to another, so text keeps its proportions.
//!
//! Pixel values are multiplied by the ratio of the screens' shorter sides and rounded, since
//! screens draw whole pixels. Relative values such as line height and icon scale stay as they
//! are.

use crate::sbf::{Metric, Project, ReferenceScreen, Shadow};

impl ReferenceScreen {
    /// A screen known only by its size, such as one given on the command line.
    pub fn of_size(width: u32, height: u32) -> Self {
        Self {
            width: width as i32,
            height: height as i32,
            ..Default::default()
        }
    }

    /// The side sizes are scaled by, so round, square and wide screens compare fairly.
    pub fn shorter_side(&self) -> u32 {
        self.width.min(self.height).max(0) as u32
    }
}

/// The screen the project's pixel values were chosen for, when it scales with the screen.
pub fn reference_screen(project: &Project) -> Option<&ReferenceScreen> {
    project
        .style
        .as_ref()
        .and_then(|style| style.font.as_ref())
        .and_then(|font| font.reference_screen.as_ref())
        .filter(|screen| screen.shorter_side() > 0)
}

/// The project as it should be built for `screen`, which becomes its reference screen.
///
/// Projects without a reference screen are returned unchanged.
pub fn scale_for_screen(project: &Project, screen: &ReferenceScreen) -> Project {
    let mut scaled = project.clone();

    let Some(reference) = reference_screen(project) else {
        return scaled;
    };

    let ratio = screen.shorter_side() as f64 / reference.shorter_side() as f64;

    if let Some(style) = scaled.style.as_mut() {
        if let Some(font) = style.font.as_mut() {
            font.size = scale_pixels(font.size, ratio).max(1);
            font.reference_screen = Some(screen.clone());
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

    fn round_watch(size: u32) -> ReferenceScreen {
        ReferenceScreen {
            device: format!("round-{size}x{size}"),
            shape: "round".to_owned(),
            ..ReferenceScreen::of_size(size, size)
        }
    }

    fn sample_designed_for(screen: ReferenceScreen) -> Project {
        let mut project = sbf::decode(SAMPLE).unwrap();
        let font = project.style.as_mut().unwrap().font.as_mut().unwrap();
        font.reference_screen = Some(screen);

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
        assert_eq!(scale_for_screen(&project, &round_watch(260)), project);
    }

    #[test]
    fn scales_size_and_stroke_by_screen_ratio() {
        let project = sample_designed_for(round_watch(454));

        let scaled = scale_for_screen(&project, &round_watch(260));

        assert_eq!(font_size(&scaled), 63);
        assert_eq!(stroke_width(&scaled), 5);
        assert_eq!(reference_screen(&scaled), Some(&round_watch(260)));
        assert_eq!(scale_for_screen(&project, &round_watch(454)), project);
    }

    #[test]
    fn scales_wide_screens_by_their_shorter_side() {
        let project = sample_designed_for(round_watch(454));

        let scaled = scale_for_screen(&project, &ReferenceScreen::of_size(400, 227));

        assert_eq!(font_size(&scaled), 55);
    }

    #[test]
    fn keeps_thin_strokes_visible() {
        let mut project = sample_designed_for(round_watch(454));
        project
            .style
            .as_mut()
            .unwrap()
            .stroke
            .as_mut()
            .unwrap()
            .width = 1;

        assert_eq!(
            stroke_width(&scale_for_screen(&project, &round_watch(218))),
            1
        );
    }

    #[test]
    fn scales_glyph_nudges_but_not_icon_scale() {
        let mut project = sample_designed_for(round_watch(208));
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

        let scaled = scale_for_screen(&project, &round_watch(416));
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
    fn keeps_the_whole_reference_screen_through_saving() {
        let custom = ReferenceScreen {
            device: "custom".to_owned(),
            shape: "round".to_owned(),
            ..ReferenceScreen::of_size(454, 454)
        };
        let project = sample_designed_for(custom.clone());

        let reopened = sbf::decode(&sbf::encode(&project)).unwrap();

        assert_eq!(reference_screen(&reopened), Some(&custom));
        assert_ne!(reference_screen(&reopened), Some(&round_watch(454)));
    }
}
