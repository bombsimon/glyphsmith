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

    /// The screen's size for people, like `454×454`.
    pub fn size_label(&self) -> String {
        format!("{}×{}", self.width, self.height)
    }

    /// The side sizes are scaled by, so round, square and wide screens compare fairly.
    pub fn shorter_side(&self) -> u32 {
        self.width.min(self.height).max(0) as u32
    }
}

/// The screen the project's pixel values were chosen for, when it scales with the screen.
pub fn reference_screen(project: &Project) -> Option<&ReferenceScreen> {
    project
        .font()?
        .reference_screen
        .as_ref()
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
    use crate::sbf::GlyphSource;
    use crate::test_support::sample_project;

    fn round_watch(size: u32) -> ReferenceScreen {
        ReferenceScreen {
            device: format!("round-{size}x{size}"),
            shape: "round".to_owned(),
            ..ReferenceScreen::of_size(size, size)
        }
    }

    fn sample_designed_for(screen: ReferenceScreen) -> Project {
        let mut project = sample_project();
        project.font_mut().reference_screen = Some(screen);

        project
    }

    fn font_size(project: &Project) -> i32 {
        project.font().unwrap().size
    }

    fn stroke(project: &mut Project) -> &mut crate::sbf::Fill {
        project.style.as_mut().unwrap().stroke.as_mut().unwrap()
    }

    #[test]
    fn leaves_projects_without_reference_unchanged() {
        let project = sample_project();

        assert_eq!(reference_screen(&project), None);
        assert_eq!(scale_for_screen(&project, &round_watch(260)), project);
    }

    #[test]
    fn scales_size_and_stroke_by_the_shorter_side() {
        let project = sample_designed_for(round_watch(454));

        let mut scaled = scale_for_screen(&project, &round_watch(260));
        let wide = scale_for_screen(&project, &ReferenceScreen::of_size(400, 227));

        assert_eq!(font_size(&scaled), 63);
        assert_eq!(stroke(&mut scaled).width, 5);
        assert_eq!(reference_screen(&scaled), Some(&round_watch(260)));
        assert_eq!(scale_for_screen(&project, &round_watch(454)), project);
        assert_eq!(font_size(&wide), 55);
    }

    #[test]
    fn keeps_thin_strokes_visible() {
        let mut project = sample_designed_for(round_watch(454));
        stroke(&mut project).width = 1;

        let mut scaled = scale_for_screen(&project, &round_watch(218));

        assert_eq!(stroke(&mut scaled).width, 1);
    }

    #[test]
    fn scales_glyph_nudges_but_not_icon_scale() {
        let mut project = sample_designed_for(round_watch(208));
        let glyph = project.glyph_mut('0');
        glyph.adjust_metric = Some(Metric {
            x_advance: 2,
            x_offset: 0,
            y_offset: -3,
        });
        glyph.source = Some(GlyphSource {
            font_index: 0,
            letter: "8".to_owned(),
            scale: 0.85,
            ..Default::default()
        });

        let scaled = scale_for_screen(&project, &round_watch(416));
        let glyph = scaled.glyph('0').unwrap();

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
}
