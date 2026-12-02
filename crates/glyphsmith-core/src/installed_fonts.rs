//! Fonts installed on this system, found the same way on macOS, Windows and Linux.

use std::fs;
use std::io;
use std::path::PathBuf;

use fontdb::{Database, Source, Style};

use crate::font_file::extract_face;

/// One face of an installed font file, such as Helvetica Bold.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InstalledFace {
    pub family: String,
    /// Weight and slant, such as `Bold Italic`.
    pub style: String,
    pub post_script_name: String,
    pub path: PathBuf,
    /// The face's position in a font collection, 0 for plain font files.
    pub index: u32,
    weight: u16,
}

impl InstalledFace {
    pub fn display_name(&self) -> String {
        format!("{} {}", self.family, self.style)
    }

    /// Reads the face as a standalone font file, ready to embed in a project.
    pub fn read(&self) -> io::Result<Vec<u8>> {
        let data = fs::read(&self.path)?;

        extract_face(&data, self.index)
            .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))
    }
}

/// Every installed face, sorted by family and then from light to heavy.
pub fn installed_faces() -> Vec<InstalledFace> {
    let mut database = Database::new();
    database.load_system_fonts();
    let mut faces: Vec<InstalledFace> = database
        .faces()
        .filter_map(|face| {
            let path = match &face.source {
                Source::File(path) => path.clone(),
                _ => return None,
            };
            let family = face.families.first()?.0.clone();

            Some(InstalledFace {
                family,
                style: style_label(face.weight.0, face.style),
                post_script_name: face.post_script_name.clone(),
                path,
                index: face.index,
                weight: face.weight.0,
            })
        })
        .collect();
    faces.sort_by(|first, second| {
        (first.family.to_lowercase(), first.weight, &first.style).cmp(&(
            second.family.to_lowercase(),
            second.weight,
            &second.style,
        ))
    });
    faces.dedup_by(|first, second| first.family == second.family && first.style == second.style);

    faces
}

/// Names a weight and slant the way font menus do.
/// See <https://learn.microsoft.com/en-us/typography/opentype/spec/os2#usweightclass>.
fn style_label(weight: u16, style: Style) -> String {
    let weight_name = match weight {
        0..=149 => "Thin",
        150..=249 => "ExtraLight",
        250..=349 => "Light",
        350..=449 => "Regular",
        450..=549 => "Medium",
        550..=649 => "SemiBold",
        650..=749 => "Bold",
        750..=849 => "ExtraBold",
        _ => "Black",
    };
    let slant = match style {
        Style::Normal => None,
        Style::Italic => Some("Italic"),
        Style::Oblique => Some("Oblique"),
    };

    match (weight_name, slant) {
        ("Regular", Some(slant)) => slant.to_owned(),
        (weight_name, Some(slant)) => format!("{weight_name} {slant}"),
        (weight_name, None) => weight_name.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_weights_and_slants() {
        assert_eq!(style_label(400, Style::Normal), "Regular");
        assert_eq!(style_label(400, Style::Italic), "Italic");
        assert_eq!(style_label(700, Style::Italic), "Bold Italic");
        assert_eq!(style_label(300, Style::Oblique), "Light Oblique");
        assert_eq!(style_label(950, Style::Normal), "Black");
    }

    #[test]
    fn reads_installed_faces_as_standalone_fonts() {
        let faces = installed_faces();

        // Build machines without fonts have nothing to check.
        let Some(face) = faces.iter().find(|face| face.index > 0).or(faces.first()) else {
            return;
        };

        let font = face.read().unwrap();

        assert!(ttf_parser::Face::parse(&font, 0).is_ok(), "{face:?}");
    }
}
