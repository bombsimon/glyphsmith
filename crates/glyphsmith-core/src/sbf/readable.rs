//! A human readable TOML form of a project, for reviewing and diffing settings.
//!
//! Fonts are listed as the files or installed fonts they come from, never copied, so the TOML
//! file stays small and fonts aren't spread to wherever projects are saved.

use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::{FontResource, FontSource, Project, SbfError, SbfVersion};
use crate::font_file::extract_face;
use crate::installed_fonts;
use crate::render::post_script_name;

const HEADER_COMMENT: &str = "# snowb-bmf project in readable form, convert it back with `gsmith convert`.\n# Font and image files are relative to this file.\n\n";

/// Written with a borrowed project and read with an owned one.
#[derive(Serialize, Deserialize)]
struct ReadableDocument<P> {
    version: String,
    /// Where each font comes from, in the project's order.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    fonts: Vec<FontReference>,
    /// How fonts were listed before they could be installed ones, still read in older files.
    #[serde(default, skip_serializing)]
    font_files: Vec<PathBuf>,
    project: P,
}

/// A font file, like `{ file = "fonts/Time.ttf" }`, or an installed font by PostScript name.
#[derive(Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum FontReference {
    File(PathBuf),
    Installed(String),
}

impl FontReference {
    /// A font without a known source is referred to by its own name, as fonts are never copied.
    fn of(resource: &FontResource) -> Self {
        match resource.source.as_ref() {
            Some(source) if !source.path.is_empty() => Self::File(PathBuf::from(&source.path)),
            Some(source) if !source.installed_name.is_empty() => {
                Self::Installed(source.installed_name.clone())
            }
            _ => {
                Self::Installed(post_script_name(&resource.font).unwrap_or_else(|| resource.name()))
            }
        }
    }

    fn into_source(self) -> FontSource {
        match self {
            Self::File(path) => FontSource {
                path: path.to_string_lossy().into_owned(),
                ..Default::default()
            },
            Self::Installed(installed_name) => FontSource {
                installed_name,
                ..Default::default()
            },
        }
    }
}

/// Serializes a project, listing where its fonts come from.
pub fn to_toml(project: &Project) -> Result<String, SbfError> {
    render(project, HEADER_COMMENT)
}

/// The document text, leaving out every value at its default.
///
/// Glyphs with nothing set end up as empty tables, which are left out like any other default.
fn render(project: &Project, comment: &str) -> Result<String, SbfError> {
    let document = ReadableDocument {
        version: SbfVersion::CURRENT.to_string(),
        fonts: project
            .font()
            .map_or(&[][..], |font| font.fonts.as_slice())
            .iter()
            .map(FontReference::of)
            .collect(),
        font_files: Vec::new(),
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

/// Parses a project, loading each font with `load_font`.
///
/// A font that can't be loaded keeps its source but no data, so the project still opens and
/// saving keeps the reference.
pub fn from_toml(
    text: &str,
    mut load_font: impl FnMut(&FontSource) -> Option<Vec<u8>>,
) -> Result<Project, SbfError> {
    let document: ReadableDocument<Project> = toml::from_str(text)?;

    if document.version != SbfVersion::CURRENT.to_string() {
        return Err(SbfError::ReadableVersion(document.version));
    }

    let mut project = document.project;
    let references = document
        .fonts
        .into_iter()
        .chain(document.font_files.into_iter().map(FontReference::File));
    let fonts: Vec<FontResource> = references
        .map(|reference| {
            let source = reference.into_source();

            FontResource {
                font: load_font(&source).unwrap_or_default().into(),
                source: Some(source),
            }
        })
        .collect();

    if !fonts.is_empty() {
        project.font_mut().fonts = fonts;
    }

    // snowb always stores these, even when everything in them is zero.
    project.global_adjust_metric.get_or_insert_default();
    project.extensions.get_or_insert_default();
    project.fill_glyph_entries();

    Ok(project)
}

/// Writes the readable document, returning the path written.
///
/// When the file already exists, its leading comment is kept.
pub fn write(project: &Project, toml_path: &Path) -> Result<Vec<PathBuf>, SbfError> {
    let comment = fs::read_to_string(toml_path)
        .ok()
        .map(|previous| leading_comment(&previous))
        .filter(|comment| !comment.trim().is_empty())
        .unwrap_or_else(|| HEADER_COMMENT.to_owned());
    fs::write(toml_path, render(project, &comment)?)?;

    Ok(vec![toml_path.to_path_buf()])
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

/// Reads a readable document, resolving font files relative to it and installed fonts by name.
pub fn read(toml_path: &Path) -> Result<Project, SbfError> {
    let folder = toml_path.parent().unwrap_or(Path::new(""));
    let text = fs::read_to_string(toml_path)?;

    from_toml(&text, |source| load_font(source, folder))
}

/// The font a source names, or `None` when it can't be found.
fn load_font(source: &FontSource, folder: &Path) -> Option<Vec<u8>> {
    if !source.path.is_empty() {
        let data = fs::read(folder.join(&source.path)).ok()?;

        // A collection's first face is the one used, as when the font was added.
        return extract_face(data, 0).ok();
    }

    installed_fonts::read_installed(&source.installed_name)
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
    use super::super::{GlyphSource, Metric, PreviewBackground, PreviewText, ReferenceScreen};
    use super::*;
    use crate::test_support::{sample_font, sample_project};

    /// The sample project with its font as an installed one.
    fn installed_sample() -> Project {
        let mut project = sample_project();
        project.font_mut().fonts = vec![FontResource::installed(
            sample_font().to_vec(),
            "ComicRelief",
        )];

        project
    }

    fn load_sample(source: &FontSource) -> Option<Vec<u8>> {
        (source.installed_name == "ComicRelief" || source.path == "fonts/Comic.ttf")
            .then(|| sample_font().to_vec())
    }

    #[test]
    fn round_trips_through_toml_referring_to_fonts() {
        let mut project = installed_sample();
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

        let text = to_toml(&project).unwrap();

        assert_eq!(from_toml(&text, load_sample).unwrap(), project);
        assert!(text.contains("installed = \"ComicRelief\""), "{text}");
        assert!(text.contains(r#"letter = "U+F004""#), "{text}");
        assert!(text.contains("[[project.export_screens]]"), "{text}");
        assert!(text.contains("[[project.preview_texts]]"), "{text}");
        assert!(text.len() < 8_000, "font bytes leaked into the TOML");
    }

    #[test]
    fn refers_to_fonts_without_a_source_by_their_own_name() {
        let text = to_toml(&sample_project()).unwrap();
        let name = post_script_name(&sample_font()).unwrap();

        assert!(text.contains(&format!("installed = \"{name}\"")), "{text}");
    }

    #[test]
    fn opens_projects_whose_fonts_are_missing_and_keeps_referring_to_them() {
        let text = to_toml(&installed_sample()).unwrap();

        let project = from_toml(&text, |_| None).unwrap();
        let font = &project.font().unwrap().fonts[0];

        assert!(font.is_missing());
        assert_eq!(font.name(), "ComicRelief");
        assert_eq!(to_toml(&project).unwrap(), text);
    }

    #[test]
    fn leaves_out_glyphs_and_values_at_their_defaults() {
        let mut project = installed_sample();
        project.glyph_mut('1').adjust_metric = Some(Metric {
            x_advance: 2,
            ..Default::default()
        });

        let text = to_toml(&project).unwrap();

        assert!(text.starts_with(HEADER_COMMENT));
        assert!(text.contains("[project.glyphs.1.adjust_metric]"));
        assert!(!text.contains("[project.glyphs.0"));
        assert!(!text.contains("letter ="));

        for default in ["= 0\n", "= false\n", "= \"\"\n", "= []\n"] {
            assert!(!text.contains(default), "{default:?} in {text}");
        }
    }

    #[test]
    fn reads_handwritten_and_older_documents() {
        let text = "version = \"1.3.0\"\nfont_files = [\"fonts/Comic.ttf\"]\n\n[project]\ntext = \"0123\"\n\n[project.style.font]\nsize = 40\n\n[project.glyphs.a.source]\nletter = \"U\"\n";

        let project = from_toml(text, load_sample).unwrap();

        assert_eq!(project.text, "0123");
        assert_eq!(project.font().unwrap().size, 40);
        assert_eq!(project.font().unwrap().fonts[0].font, sample_font());
        assert_eq!(project.glyphs["a"].source.as_ref().unwrap().letter, "U");
        assert!(matches!(
            from_toml(&text.replace("1.3.0", "1.2.0"), load_sample),
            Err(SbfError::ReadableVersion(version)) if version == "1.2.0"
        ));
    }

    #[test]
    fn saving_again_keeps_comments_and_never_copies_fonts() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("comic.sbf.toml");
        let project = installed_sample();
        let text = to_toml(&project).unwrap();
        fs::write(
            &path,
            text.replace(HEADER_COMMENT, "# Digits for the time.\n\n"),
        )
        .unwrap();

        let written = write(&project, &path).unwrap();

        assert_eq!(written, vec![path.clone()]);
        assert_eq!(fs::read_dir(folder.path()).unwrap().count(), 1);
        assert!(
            fs::read_to_string(&path)
                .unwrap()
                .starts_with("# Digits for the time.\n\nversion")
        );
    }
}
