//! A human readable TOML form of a project, for reviewing and diffing settings.
//!
//! Embedded font files are written next to the TOML file instead of inline, so it stays small.

use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::{FontResource, Metric, Project, SbfError, SbfVersion};

const HEADER_COMMENT: &str = "# snowb-bmf project in readable form, convert it back with `gsmith convert`.\n# Font files are relative to this file.\n\n";

#[derive(Serialize, Deserialize)]
struct ReadableDocument {
    version: String,
    font_files: Vec<PathBuf>,
    project: Project,
}

/// A font file to be written next to the readable document.
#[derive(Debug, PartialEq)]
pub struct FontFile<'a> {
    pub file_name: String,
    pub content: &'a [u8],
}

/// Serializes a project, naming its font files after `file_stem`.
pub fn to_toml<'a>(
    project: &'a Project,
    file_stem: &str,
) -> Result<(String, Vec<FontFile<'a>>), SbfError> {
    let font_resources = project
        .style
        .as_ref()
        .and_then(|style| style.font.as_ref())
        .map(|font| font.fonts.as_slice())
        .unwrap_or_default();
    let font_files: Vec<FontFile> = font_resources
        .iter()
        .enumerate()
        .map(|(index, resource)| FontFile {
            file_name: format!(
                "{file_stem}.font-{index}.{}",
                font_extension(&resource.font)
            ),
            content: &resource.font,
        })
        .collect();
    let document = ReadableDocument {
        version: SbfVersion::CURRENT.to_string(),
        font_files: font_files
            .iter()
            .map(|file| PathBuf::from(&file.file_name))
            .collect(),
        project: without_default_glyphs(project),
    };
    let text = format!("{HEADER_COMMENT}{}", toml::to_string(&document)?);

    Ok((text, font_files))
}

/// Parses a project, loading each listed font file with `load_font`.
pub fn from_toml(
    text: &str,
    mut load_font: impl FnMut(&Path) -> std::io::Result<Vec<u8>>,
) -> Result<Project, SbfError> {
    let document: ReadableDocument = toml::from_str(text)?;

    if document.version != SbfVersion::CURRENT.to_string() {
        return Err(SbfError::ReadableVersion(document.version));
    }

    let mut project = document.project;

    if !document.font_files.is_empty() {
        let fonts = document
            .font_files
            .iter()
            .map(|path| load_font(path).map(|font| FontResource { font }))
            .collect::<Result<_, _>>()?;
        let style = project.style.get_or_insert_default();
        style.font.get_or_insert_default().fonts = fonts;
    }

    project.fill_glyph_entries();

    Ok(project)
}

/// Leaves out glyphs with nothing set, which are filled back in when reading.
fn without_default_glyphs(project: &Project) -> Project {
    let mut project = project.clone();
    project.glyphs.retain(|_, glyph| {
        if glyph.adjust_metric == Some(Metric::default()) {
            glyph.adjust_metric = None;
        }

        glyph.adjust_metric.is_some()
            || !glyph.kerning.is_empty()
            || glyph.page != 0
            || glyph.source.is_some()
    });

    project
}

/// Writes the readable document and its font files, returning every path written.
pub fn write(project: &Project, toml_path: &Path) -> Result<Vec<PathBuf>, SbfError> {
    let folder = toml_path.parent().unwrap_or(Path::new(""));
    let (text, font_files) = to_toml(project, &readable_stem(toml_path))?;
    fs::write(toml_path, text)?;
    let mut written = vec![toml_path.to_path_buf()];

    for font_file in font_files {
        let path = folder.join(&font_file.file_name);
        fs::write(&path, font_file.content)?;
        written.push(path);
    }

    Ok(written)
}

/// Reads a readable document, resolving font files relative to it.
pub fn read(toml_path: &Path) -> Result<Project, SbfError> {
    let folder = toml_path.parent().unwrap_or(Path::new(""));
    let text = fs::read_to_string(toml_path)?;

    from_toml(&text, |path| fs::read(folder.join(path)))
}

/// Strips `.toml` and `.sbf` so `comic.sbf.toml` names its fonts `comic.font-0.ttf`.
fn readable_stem(toml_path: &Path) -> String {
    let file_name = toml_path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();
    let without_toml = file_name.strip_suffix(".toml").unwrap_or(&file_name);

    without_toml
        .strip_suffix(".sbf")
        .unwrap_or(without_toml)
        .to_owned()
}

/// Picks a file extension from the font's magic number.
fn font_extension(font: &[u8]) -> &'static str {
    match font.get(..4) {
        Some([0, 1, 0, 0]) | Some(b"true") => "ttf",
        Some(b"OTTO") => "otf",
        Some(b"wOFF") => "woff",
        Some(b"wOF2") => "woff2",
        Some(b"ttcf") => "ttc",
        _ => "bin",
    }
}

pub(crate) fn is_zero(value: &i32) -> bool {
    *value == 0
}

/// Writes characters that don't display, such as icon font codes, as `U+F004`.
pub(crate) mod code_point_text {
    use serde::{Deserialize, Deserializer, Serializer};

    const PREFIX: &str = "U+";

    pub fn serialize<S: Serializer>(text: &str, serializer: S) -> Result<S::Ok, S::Error> {
        let mut characters = text.chars();

        match (characters.next(), characters.next()) {
            (Some(character), None) if !is_visible(character) => {
                serializer.serialize_str(&format!("{PREFIX}{:04X}", character as u32))
            }
            _ => serializer.serialize_str(text),
        }
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(deserializer: D) -> Result<String, D::Error> {
        let text = String::deserialize(deserializer)?;

        let Some(hex) = text.strip_prefix(PREFIX).filter(|hex| !hex.is_empty()) else {
            return Ok(text);
        };

        u32::from_str_radix(hex, 16)
            .ok()
            .and_then(char::from_u32)
            .map(String::from)
            .ok_or_else(|| serde::de::Error::custom(format!("{text} is not a character")))
    }

    /// Private use characters only mean something inside their own font.
    fn is_visible(character: char) -> bool {
        let private_use = matches!(character as u32, 0xE000..=0xF8FF | 0xF0000..=0x10FFFF);

        !private_use && !character.is_control() && !character.is_whitespace()
    }
}

/// Serializes byte fields such as pattern textures as base64 strings.
pub(crate) mod base64_bytes {
    use base64::Engine;
    use base64::engine::general_purpose::STANDARD;
    use serde::{Deserialize, Deserializer, Serializer};

    pub fn serialize<S: Serializer>(bytes: &[u8], serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&STANDARD.encode(bytes))
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Vec<u8>, D::Error> {
        let text = String::deserialize(deserializer)?;

        STANDARD.decode(text).map_err(serde::de::Error::custom)
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::super::decode;
    use super::*;

    const SAMPLE: &[u8] = include_bytes!("../../tests/fixtures/comic_relief_110_stroke.sbf");

    #[test]
    fn round_trips_sample_project_through_toml() {
        let project = decode(SAMPLE).unwrap();
        let (text, font_files) = to_toml(&project, "comic").unwrap();
        let files: HashMap<PathBuf, Vec<u8>> = font_files
            .iter()
            .map(|file| (PathBuf::from(&file.file_name), file.content.to_vec()))
            .collect();

        let parsed = from_toml(&text, |path| Ok(files[path].clone())).unwrap();

        assert_eq!(parsed, project);
    }

    #[test]
    fn writes_fonts_as_separate_files() {
        let project = decode(SAMPLE).unwrap();
        let (text, font_files) = to_toml(&project, "comic").unwrap();

        assert_eq!(font_files.len(), 1);
        assert_eq!(font_files[0].file_name, "comic.font-0.ttf");
        assert!(text.contains(r#"font_files = ["comic.font-0.ttf"]"#));
        assert!(text.contains("size = 110"));
        assert!(text.len() < 8_000, "font bytes leaked into the TOML");
    }

    #[test]
    fn lists_only_glyphs_with_settings() {
        let mut project = decode(SAMPLE).unwrap();
        project.glyphs.get_mut("1").unwrap().adjust_metric = Some(Metric {
            x_advance: 2,
            ..Default::default()
        });

        let (text, _) = to_toml(&project, "comic").unwrap();

        assert!(text.contains("[project.glyphs.1.adjust_metric]"));
        assert!(!text.contains("[project.glyphs.0"));
        assert!(!text.contains("letter ="));
    }

    #[test]
    fn writes_icon_characters_as_code_points() {
        let mut project = decode(SAMPLE).unwrap();
        project.glyphs.get_mut("0").unwrap().source = Some(super::super::GlyphSource {
            font_index: 1,
            letter: "\u{f004}".to_owned(),
            scale: 0.85,
        });
        let (text, font_files) = to_toml(&project, "comic").unwrap();
        let font = font_files[0].content.to_vec();

        let parsed = from_toml(&text, |_| Ok(font.clone())).unwrap();

        assert!(text.contains(r#"letter = "U+F004""#), "{text}");
        assert_eq!(
            parsed.glyphs["0"].source.as_ref().unwrap().letter,
            "\u{f004}"
        );
    }

    #[test]
    fn reads_visible_source_letters_as_written() {
        let text =
            "version = \"1.3.0\"\nfont_files = []\n[project.glyphs.a.source]\nletter = \"U\"\n";

        let project = from_toml(text, |_| unreachable!()).unwrap();

        assert_eq!(project.glyphs["a"].source.as_ref().unwrap().letter, "U");
    }

    #[test]
    fn fills_omitted_fields_with_defaults() {
        let text = "version = \"1.3.0\"\nfont_files = []\n\n[project]\ntext = \"0123\"\n\n[project.style.font]\nsize = 40\n";

        let project = from_toml(text, |_| unreachable!()).unwrap();

        assert_eq!(project.text, "0123");
        assert_eq!(project.style.unwrap().font.unwrap().size, 40);
    }

    #[test]
    fn rejects_other_versions() {
        let text = "version = \"1.2.0\"\nfont_files = []\n[project]\n";

        assert!(matches!(
            from_toml(text, |_| unreachable!()),
            Err(SbfError::ReadableVersion(version)) if version == "1.2.0"
        ));
    }

    #[test]
    fn strips_sbf_and_toml_from_stem() {
        assert_eq!(readable_stem(Path::new("fonts/comic.sbf.toml")), "comic");
        assert_eq!(readable_stem(Path::new("comic.toml")), "comic");
    }
}
