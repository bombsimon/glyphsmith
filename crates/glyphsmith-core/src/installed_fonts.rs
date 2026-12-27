//! Fonts installed on this system, found the same way on macOS, Windows and Linux.

use std::fs;
use std::io;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError, RwLock};

use fontdb::{Database, Family, Query, Source, Style};
use ttf_parser::{Face, name_id};

use crate::font_file::extract_face;
use crate::sbf::FontResource;

/// One face of an installed font file, such as Helvetica Bold.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InstalledFace {
    pub family: String,
    /// Weight and slant as the font names them, such as `Bold Italic` or `ExtraLight`.
    pub style: String,
    pub post_script_name: String,
    pub path: PathBuf,
    /// The face's position in a font collection, 0 for plain font files.
    pub index: u32,
    weight: u16,
    slanted: bool,
}

/// An installed family, such as Oswald, with its faces from light to heavy.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InstalledFamily {
    pub name: String,
    pub faces: Vec<InstalledFace>,
}

impl InstalledFamily {
    /// The face to start with when the family is picked.
    pub fn regular_face(&self) -> &InstalledFace {
        closest_to_regular(&self.faces).expect("a family has at least one face")
    }
}

/// The upright face nearest to regular weight, falling back to slanted ones.
pub fn closest_to_regular<'a>(
    faces: impl IntoIterator<Item = &'a InstalledFace>,
) -> Option<&'a InstalledFace> {
    faces
        .into_iter()
        .min_by_key(|face| (face.slanted, face.weight.abs_diff(400)))
}

impl InstalledFace {
    pub fn display_name(&self) -> String {
        format!("{} {}", self.family, self.style)
    }

    /// Reads the face as a standalone font file, ready to embed in a project.
    pub fn read(&self) -> io::Result<Vec<u8>> {
        extract_face(fs::read(&self.path)?, self.index)
            .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))
    }
}

/// The system's fonts, scanned once since that takes long enough to notice, until reloaded.
static SYSTEM_FONTS: RwLock<Option<Arc<Database>>> = RwLock::new(None);
/// The stand-in for missing fonts, found again after a reload.
static FALLBACK: Mutex<Option<Option<FontResource>>> = Mutex::new(None);

/// The system's fonts, as they were when first asked for or last reloaded.
pub fn system_fonts() -> Arc<Database> {
    if let Some(database) = SYSTEM_FONTS
        .read()
        .unwrap_or_else(PoisonError::into_inner)
        .as_ref()
    {
        return database.clone();
    }

    SYSTEM_FONTS
        .write()
        .unwrap_or_else(PoisonError::into_inner)
        .get_or_insert_with(|| Arc::new(scan_system_fonts()))
        .clone()
}

/// Scans the system's fonts again, picking up fonts installed or removed since.
pub fn reload_system_fonts() {
    // Scanned before taking the lock, so builds can keep using the old fonts meanwhile.
    let database = Arc::new(scan_system_fonts());
    *SYSTEM_FONTS.write().unwrap_or_else(PoisonError::into_inner) = Some(database);
    *FALLBACK.lock().unwrap_or_else(PoisonError::into_inner) = None;
}

fn scan_system_fonts() -> Database {
    let mut database = Database::new();
    database.load_system_fonts();

    database
}

/// The installed face with this PostScript name, as a standalone font file.
pub fn read_installed(post_script_name: &str) -> Option<Vec<u8>> {
    let database = system_fonts();
    let id = database
        .faces()
        .find(|face| face.post_script_name == post_script_name)?
        .id;

    database
        .with_face_data(id, |data, index| extract_face(data.to_vec(), index).ok())
        .flatten()
}

/// A plain installed sans-serif, standing in for fonts that couldn't be loaded.
pub fn fallback_font() -> Option<FontResource> {
    FALLBACK
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .get_or_insert_with(find_fallback_font)
        .clone()
}

fn find_fallback_font() -> Option<FontResource> {
    let database = system_fonts();
    let id = database
        .query(&Query {
            families: &[Family::SansSerif],
            ..Default::default()
        })
        .or_else(|| database.faces().next().map(|face| face.id))?;
    let name = database.face(id)?.post_script_name.clone();
    let font = database
        .with_face_data(id, |data, index| extract_face(data.to_vec(), index).ok())
        .flatten()?;

    Some(FontResource::installed(font, &name))
}

/// Every installed face, sorted by family and then from light to heavy.
pub fn installed_faces() -> Vec<InstalledFace> {
    let database = system_fonts();
    let faces = database
        .faces()
        .filter_map(|face| {
            let path = match &face.source {
                Source::File(path) => path.clone(),
                _ => return None,
            };
            let family = face.families.first()?.0.clone();
            let style = database
                .with_face_data(face.id, subfamily_name)
                .flatten()
                .unwrap_or_else(|| style_label(face.weight.0, face.style));

            Some(InstalledFace {
                family,
                style,
                post_script_name: face.post_script_name.clone(),
                path,
                index: face.index,
                weight: face.weight.0,
                slanted: face.style != Style::Normal,
            })
        })
        .collect();

    sorted_without_copies(faces)
}

/// The installed face a font is known by in a BMFont file: its family with bold and italic
/// flags, or its full or PostScript name.
pub fn find_face(name: &str, bold: bool, italic: bool) -> Option<InstalledFace> {
    best_face(installed_faces(), name, bold, italic)
}

fn best_face(
    faces: Vec<InstalledFace>,
    name: &str,
    bold: bool,
    italic: bool,
) -> Option<InstalledFace> {
    let wanted_weight = if bold { 700 } else { 400 };

    faces
        .into_iter()
        .filter_map(|face| {
            let exact = face.display_name().eq_ignore_ascii_case(name)
                || face.post_script_name.eq_ignore_ascii_case(name);

            (exact || face.family.eq_ignore_ascii_case(name)).then_some((exact, face))
        })
        .min_by_key(|(exact, face)| {
            (
                !exact,
                face.slanted != italic,
                face.weight.abs_diff(wanted_weight),
            )
        })
        .map(|(_, face)| face)
}

/// Sorts faces by family and weight, dropping copies of a face installed more than once.
fn sorted_without_copies(mut faces: Vec<InstalledFace>) -> Vec<InstalledFace> {
    faces.sort_by_cached_key(|face| (face.family.to_lowercase(), face.weight, face.style.clone()));
    faces.dedup_by(|first, second| first.family == second.family && first.style == second.style);

    faces
}

/// The style the font names itself, such as `ExtraLight`, which weight classes can't tell
/// apart: some families give ExtraLight 250 and Light 300.
///
/// The typographic subfamily comes first, since the plain one only says Regular, Italic, Bold
/// or Bold Italic in families with more weights.
/// See <https://learn.microsoft.com/en-us/typography/opentype/spec/name#name-ids>.
fn subfamily_name(data: &[u8], index: u32) -> Option<String> {
    let face = Face::parse(data, index).ok()?;

    [name_id::TYPOGRAPHIC_SUBFAMILY, name_id::SUBFAMILY]
        .into_iter()
        .find_map(|wanted| english_name(&face, wanted))
}

/// A name from the font's name table, in English when the font has it in several languages.
fn english_name(face: &Face, wanted: u16) -> Option<String> {
    let names: Vec<_> = face
        .names()
        .into_iter()
        .filter(|name| name.name_id == wanted && name.is_unicode())
        .collect();
    let english = names
        .iter()
        .find(|name| name.language() == ttf_parser::Language::English_UnitedStates);

    english
        .into_iter()
        .chain(&names)
        .find_map(|name| name.to_string())
        .filter(|name| !name.trim().is_empty())
}

/// Every installed family, sorted by name, with its faces from light to heavy.
pub fn installed_families() -> Vec<InstalledFamily> {
    group_into_families(installed_faces())
}

/// Groups faces sorted by family into one entry per family.
fn group_into_families(faces: Vec<InstalledFace>) -> Vec<InstalledFamily> {
    let mut families: Vec<InstalledFamily> = Vec::new();

    for face in faces {
        match families.last_mut() {
            Some(family) if family.name == face.family => family.faces.push(face),
            _ => families.push(InstalledFamily {
                name: face.family.clone(),
                faces: vec![face],
            }),
        }
    }

    families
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

    fn face(family: &str, weight: u16, slant: Style) -> InstalledFace {
        InstalledFace {
            family: family.to_owned(),
            style: style_label(weight, slant),
            post_script_name: format!("{family}-{}", style_label(weight, slant)),
            path: PathBuf::new(),
            index: 0,
            weight,
            slanted: slant != Style::Normal,
        }
    }

    #[test]
    fn finds_faces_by_family_with_flags_or_by_their_own_name() {
        let faces = || {
            vec![
                face("Oswald", 300, Style::Normal),
                face("Oswald", 400, Style::Normal),
                face("Oswald", 400, Style::Italic),
                face("Oswald", 700, Style::Normal),
            ]
        };
        let style_of = |name: &str, bold: bool, italic: bool| {
            best_face(faces(), name, bold, italic).map(|face| face.style)
        };

        assert_eq!(style_of("oswald", false, false).as_deref(), Some("Regular"));
        assert_eq!(style_of("Oswald", true, false).as_deref(), Some("Bold"));
        assert_eq!(style_of("Oswald", false, true).as_deref(), Some("Italic"));
        assert_eq!(
            style_of("Oswald-Light", false, false).as_deref(),
            Some("Light")
        );
        assert_eq!(style_of("Roboto", false, false), None);
    }

    #[test]
    fn groups_faces_into_families_that_start_on_the_regular_face() {
        let families = group_into_families(vec![
            face("Oswald", 300, Style::Normal),
            face("Oswald", 400, Style::Italic),
            face("Oswald", 600, Style::Normal),
            face("Oswald", 700, Style::Normal),
            face("Roboto", 700, Style::Italic),
        ]);

        assert_eq!(families.len(), 2);
        assert_eq!(families[0].faces.len(), 4);
        assert_eq!(families[0].regular_face().style, "Light");
        assert_eq!(families[1].regular_face().style, "Bold Italic");
    }

    #[test]
    fn keeps_faces_in_one_weight_band_apart_by_their_own_style_names() {
        let mut extra_light = face("Oswald", 250, Style::Normal);
        extra_light.style = "ExtraLight".to_owned();
        let light = face("Oswald", 300, Style::Normal);
        let copy_of_light = light.clone();

        let faces = sorted_without_copies(vec![light, extra_light, copy_of_light]);
        let styles: Vec<_> = faces.iter().map(|face| face.style.as_str()).collect();

        assert_eq!(styles, ["ExtraLight", "Light"]);
    }

    #[test]
    fn reads_the_style_a_font_names_itself() {
        let font_folder = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../examples/fonts");
        let solid = fs::read(font_folder.join("FontAwesome7Free-Solid-900.otf")).unwrap();
        let regular = fs::read(font_folder.join("ComicRelief-Regular.ttf")).unwrap();

        assert_eq!(subfamily_name(&solid, 0).as_deref(), Some("Solid"));
        assert_eq!(subfamily_name(&regular, 0).as_deref(), Some("Regular"));
    }

    #[test]
    fn names_weights_and_slants() {
        assert_eq!(style_label(400, Style::Normal), "Regular");
        assert_eq!(style_label(400, Style::Italic), "Italic");
        assert_eq!(style_label(700, Style::Italic), "Bold Italic");
        assert_eq!(style_label(300, Style::Oblique), "Light Oblique");
        assert_eq!(style_label(950, Style::Normal), "Black");
    }
}
