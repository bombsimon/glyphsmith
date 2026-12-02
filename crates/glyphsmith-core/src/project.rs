//! Creating projects from scratch, with the defaults a Garmin font needs.

use ttf_parser::Face;

use crate::render::VerticalMetrics;
use crate::sbf::{Fill, Font, FontResource, Layout, Project, Style};

/// White glyphs, so every pixel's brightness is its coverage.
const GLYPH_COLOR: &str = "#ffffff";

/// Creates a project rendering `text` in the first font, with the others as fallbacks.
pub fn new_project(
    name: &str,
    fonts: Vec<Vec<u8>>,
    size: i32,
    text: &str,
) -> Result<Project, ttf_parser::FaceParsingError> {
    let line_height = match fonts.first() {
        Some(main_font) => VerticalMetrics::of(&Face::parse(main_font, 0)?, size as f32)
            .line_height_ratio(size as f32),
        None => 1.0,
    };

    let mut project = Project {
        name: name.to_owned(),
        text: text.to_owned(),
        style: Some(Style {
            font: Some(Font {
                fonts: fonts
                    .into_iter()
                    .map(|font| FontResource { font })
                    .collect(),
                size,
                line_height,
                ..Default::default()
            }),
            fill: Some(Fill {
                color: GLYPH_COLOR.to_owned(),
                ..Default::default()
            }),
            ..Default::default()
        }),
        layout: Some(Layout {
            spacing: 1,
            auto: true,
            page: 1,
            ..Default::default()
        }),
        ..Default::default()
    };
    project.fill_glyph_entries();

    Ok(project)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bmfont::BitmapFontBuilder;
    use crate::sbf;

    const SAMPLE: &[u8] = include_bytes!("../tests/fixtures/comic_relief_110_stroke.sbf");

    #[test]
    fn new_project_builds_and_round_trips() {
        let font = sbf::decode(SAMPLE)
            .unwrap()
            .style
            .unwrap()
            .font
            .unwrap()
            .fonts
            .remove(0)
            .font;

        let project = new_project("time", vec![font], 110, "0123456789:").unwrap();
        let built = BitmapFontBuilder::new(&project).build().unwrap();

        assert!(built.warnings.is_empty(), "{:?}", built.warnings);
        assert!(
            project
                .style
                .as_ref()
                .unwrap()
                .font
                .as_ref()
                .unwrap()
                .line_height
                > 1.0
        );
        assert_eq!(sbf::decode(&sbf::encode(&project)).unwrap(), project);
    }
}
