//! A human readable TOML form of a project, for reviewing and diffing settings.
//!
//! Embedded font files are written next to the TOML file instead of inline, so it stays small.

use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::{FontResource, Project, SbfError, SbfVersion};
use crate::project_file::project_stem;

const HEADER_COMMENT: &str = "# snowb-bmf project in readable form, convert it back with `gsmith convert`.\n# Font files are relative to this file.\n\n";

/// Written with a borrowed project and read with an owned one.
#[derive(Serialize, Deserialize)]
struct ReadableDocument<P> {
    version: String,
    font_files: Vec<PathBuf>,
    project: P,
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
    let font_files = new_font_files(project, file_stem);
    let font_paths = font_files
        .iter()
        .map(|file| PathBuf::from(&file.file_name))
        .collect();
    let text = render(project, font_paths, HEADER_COMMENT)?;

    Ok((text, font_files))
}

fn new_font_files<'a>(project: &'a Project, file_stem: &str) -> Vec<FontFile<'a>> {
    project
        .font()
        .map_or(&[][..], |font| font.fonts.as_slice())
        .iter()
        .enumerate()
        .map(|(index, resource)| FontFile {
            file_name: format!(
                "{file_stem}.font-{index}.{}",
                font_extension(&resource.font)
            ),
            content: &resource.font,
        })
        .collect()
}

/// The document text, listing `font_paths` and leaving out every value at its default.
///
/// Glyphs with nothing set end up as empty tables, which are left out like any other default.
fn render(project: &Project, font_paths: Vec<PathBuf>, comment: &str) -> Result<String, SbfError> {
    let document = ReadableDocument {
        version: SbfVersion::CURRENT.to_string(),
        font_files: font_paths,
        project,
    };
    // Going through text keeps 32-bit numbers short, like `1.395`, as the serializer wrote them.
    let mut value: toml::Value = toml::from_str(&toml::to_string(&document)?)?;

    if let Some(project) = value.get_mut("project") {
        remove_defaults(project);
    }

    Ok(format!("{comment}{}", toml::to_string_pretty(&value)?))
}

/// Removes zeros, `false`, empty text and lists, and tables left empty.
///
/// Protobuf stores none of these, so reading fills them back in exactly as they were.
fn remove_defaults(value: &mut toml::Value) -> bool {
    match value {
        toml::Value::Integer(number) => *number == 0,
        toml::Value::Float(number) => *number == 0.0,
        toml::Value::Boolean(flag) => !*flag,
        toml::Value::String(text) => text.is_empty(),
        toml::Value::Array(items) => {
            for item in items.iter_mut() {
                // Items keep their place in the list, so only their insides are trimmed.
                remove_defaults(item);
            }

            items.is_empty()
        }
        toml::Value::Table(table) => {
            table.retain(|_, field| !remove_defaults(field));

            table.is_empty()
        }
        toml::Value::Datetime(_) => false,
    }
}

/// Parses a project, loading each listed font file with `load_font`.
pub fn from_toml(
    text: &str,
    mut load_font: impl FnMut(&Path) -> std::io::Result<Vec<u8>>,
) -> Result<Project, SbfError> {
    let document: ReadableDocument<Project> = toml::from_str(text)?;

    if document.version != SbfVersion::CURRENT.to_string() {
        return Err(SbfError::ReadableVersion(document.version));
    }

    let mut project = document.project;

    if !document.font_files.is_empty() {
        let fonts = document
            .font_files
            .iter()
            .map(|path| load_font(path).map(|font| FontResource { font: font.into() }))
            .collect::<Result<_, _>>()?;
        project.font_mut().fonts = fonts;
    }

    // snowb always stores these, even when everything in them is zero.
    project.global_adjust_metric.get_or_insert_default();
    project.extensions.get_or_insert_default();
    project.fill_glyph_entries();

    Ok(project)
}

/// Writes the readable document and its font files, returning every path written.
///
/// When the file already exists, its leading comment is kept, and fonts it lists that are
/// unchanged stay where they are instead of being copied next to it.
pub fn write(project: &Project, toml_path: &Path) -> Result<Vec<PathBuf>, SbfError> {
    let folder = toml_path.parent().unwrap_or(Path::new(""));
    let previous = fs::read_to_string(toml_path).ok();
    let comment = previous
        .as_deref()
        .map(leading_comment)
        .filter(|comment| !comment.trim().is_empty())
        .unwrap_or_else(|| HEADER_COMMENT.to_owned());
    let listed_fonts = previous
        .as_deref()
        .map(listed_font_paths)
        .unwrap_or_default();
    let mut written = vec![toml_path.to_path_buf()];
    let mut font_paths = Vec::new();

    for font_file in new_font_files(project, &project_stem(toml_path).unwrap_or_default()) {
        let unchanged = listed_fonts
            .iter()
            .find(|path| has_content(&folder.join(path), font_file.content));

        match unchanged {
            Some(path) => font_paths.push(path.clone()),
            None => {
                let path = folder.join(&font_file.file_name);
                fs::write(&path, font_file.content)?;
                written.push(path);
                font_paths.push(PathBuf::from(&font_file.file_name));
            }
        }
    }

    fs::write(toml_path, render(project, font_paths, &comment)?)?;

    Ok(written)
}

/// Whether a file holds exactly `content`, reading it only when the sizes match.
fn has_content(path: &Path, content: &[u8]) -> bool {
    fs::metadata(path).is_ok_and(|metadata| metadata.len() == content.len() as u64)
        && fs::read(path).is_ok_and(|existing| existing == content)
}

/// The comment lines a document starts with, and the blank line after them.
fn leading_comment(text: &str) -> String {
    text.lines()
        .take_while(|line| line.starts_with('#') || line.trim().is_empty())
        .fold(String::new(), |mut comment, line| {
            comment.push_str(line);
            comment.push('\n');

            comment
        })
}

/// The font files a document lists, whether or not it is otherwise readable.
fn listed_font_paths(text: &str) -> Vec<PathBuf> {
    let Ok(mut table) = toml::from_str::<toml::Table>(text) else {
        return Vec::new();
    };

    match table.remove("font_files") {
        Some(toml::Value::Array(paths)) => paths
            .iter()
            .filter_map(|path| path.as_str().map(PathBuf::from))
            .collect(),
        _ => Vec::new(),
    }
}

/// Reads a readable document, resolving font files relative to it.
pub fn read(toml_path: &Path) -> Result<Project, SbfError> {
    let folder = toml_path.parent().unwrap_or(Path::new(""));
    let text = fs::read_to_string(toml_path)?;

    from_toml(&text, |path| fs::read(folder.join(path)))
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

    use crate::character;

    pub fn serialize<S: Serializer>(text: &str, serializer: S) -> Result<S::Ok, S::Error> {
        let mut characters = text.chars();

        match (characters.next(), characters.next()) {
            (Some(letter), None) => serializer.serialize_str(&character::describe(letter)),
            _ => serializer.serialize_str(text),
        }
    }

    /// Reads a code point like `U+F004`, and anything that isn't one as written.
    pub fn deserialize<'de, D: Deserializer<'de>>(deserializer: D) -> Result<String, D::Error> {
        let text = String::deserialize(deserializer)?;

        if !text.starts_with("U+") || text.len() <= 2 {
            return Ok(text);
        }

        character::parse(&text)
            .map(String::from)
            .ok_or_else(|| serde::de::Error::custom(format!("{text} is not a character")))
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

    use super::super::{GlyphSource, Metric, PreviewBackground, PreviewText, ReferenceScreen};
    use super::*;
    use crate::test_support::sample_project;

    fn round_trip(project: &Project) -> (String, Project) {
        let (text, font_files) = to_toml(project, "comic").unwrap();
        let files: HashMap<PathBuf, Vec<u8>> = font_files
            .iter()
            .map(|file| (PathBuf::from(&file.file_name), file.content.to_vec()))
            .collect();
        let parsed = from_toml(&text, |path| Ok(files[path].clone())).unwrap();

        (text, parsed)
    }

    #[test]
    fn round_trips_through_toml_with_fonts_as_separate_files() {
        let mut project = sample_project();
        project.glyph_mut('0').source = Some(GlyphSource {
            font_index: 1,
            letter: "\u{f004}".to_owned(),
            scale: 0.85,
        });
        project.export_screens = vec![ReferenceScreen::of_size(260, 260)];
        project.preview_texts = vec![PreviewText {
            text: "12:34".to_owned(),
            x: 227,
            ..Default::default()
        }];
        project.preview_background = Some(PreviewBackground {
            color: "rgba(0,0,64,1)".to_owned(),
            image_path: "face.png".to_owned(),
        });

        let (text, parsed) = round_trip(&project);

        assert_eq!(parsed, project);
        assert!(text.contains(r#"font_files = ["comic.font-0.ttf"]"#));
        assert!(text.contains(r#"letter = "U+F004""#), "{text}");
        assert!(text.contains("[[project.export_screens]]"), "{text}");
        assert!(text.contains("[[project.preview_texts]]"), "{text}");
        assert!(text.len() < 8_000, "font bytes leaked into the TOML");
    }

    #[test]
    fn leaves_out_glyphs_and_values_at_their_defaults() {
        let mut project = sample_project();
        project.glyph_mut('1').adjust_metric = Some(Metric {
            x_advance: 2,
            ..Default::default()
        });

        let (text, _) = to_toml(&project, "comic").unwrap();

        assert!(text.starts_with(HEADER_COMMENT));
        assert!(text.contains("[project.glyphs.1.adjust_metric]"));
        assert!(!text.contains("[project.glyphs.0"));
        assert!(!text.contains("letter ="));

        for default in ["= 0\n", "= false\n", "= \"\"\n", "= []\n"] {
            assert!(!text.contains(default), "{default:?} in {text}");
        }
    }

    #[test]
    fn reads_handwritten_documents() {
        let text = "version = \"1.3.0\"\nfont_files = []\n\n[project]\ntext = \"0123\"\n\n[project.style.font]\nsize = 40\n\n[project.glyphs.a.source]\nletter = \"U\"\n";

        let project = from_toml(text, |_| unreachable!()).unwrap();

        assert_eq!(project.text, "0123");
        assert_eq!(project.font().unwrap().size, 40);
        assert_eq!(project.glyphs["a"].source.as_ref().unwrap().letter, "U");
        assert!(matches!(
            from_toml(&text.replace("1.3.0", "1.2.0"), |_| unreachable!()),
            Err(SbfError::ReadableVersion(version)) if version == "1.2.0"
        ));
    }

    #[test]
    fn saving_again_keeps_comments_and_font_locations() {
        let folder = tempfile::tempdir().unwrap();
        let project = sample_project();
        fs::create_dir(folder.path().join("fonts")).unwrap();
        fs::write(
            folder.path().join("fonts/Comic.ttf"),
            &project.font().unwrap().fonts[0].font,
        )
        .unwrap();
        let path = folder.path().join("comic.sbf.toml");
        let (text, _) = to_toml(&project, "comic").unwrap();
        let handwritten = text
            .replace(HEADER_COMMENT, "# Digits for the time.\n\n")
            .replace("comic.font-0.ttf", "fonts/Comic.ttf");
        fs::write(&path, handwritten).unwrap();

        let written = write(&read(&path).unwrap(), &path).unwrap();
        let saved = fs::read_to_string(&path).unwrap();

        assert_eq!(written, vec![path.clone()]);
        assert!(
            saved.starts_with("# Digits for the time.\n\nversion"),
            "{saved}"
        );
        assert!(
            saved.contains(r#"font_files = ["fonts/Comic.ttf"]"#),
            "{saved}"
        );
        assert_eq!(read(&path).unwrap(), project);
    }
}
