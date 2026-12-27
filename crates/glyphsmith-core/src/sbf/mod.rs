//! Reading and writing snowb-bmf `.sbf` project files.
//!
//! A file is the ASCII signature `SnowBambooBMF`, three version bytes and a protobuf `Project`.
//! See <https://github.com/SilenceLeo/snowb-bmf/tree/main/src/file/conversion/fileTypes/sbf>.

mod legacy;
mod wire;

use std::fmt;
use std::path::Path;

use prost::Message;
use thiserror::Error;

include!(concat!(env!("OUT_DIR"), "/_.rs"));

const SIGNATURE: &[u8] = b"SnowBambooBMF";
const HEADER_LENGTH: usize = SIGNATURE.len() + 3;

/// A snowb schema version, ordered so migrations can compare against it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct SbfVersion {
    pub major: u8,
    pub minor: u8,
    pub patch: u8,
}

impl SbfVersion {
    pub const fn new(major: u8, minor: u8, patch: u8) -> Self {
        Self {
            major,
            minor,
            patch,
        }
    }

    /// Every version snowb has released, which are the ones it can read.
    pub const SUPPORTED: [Self; 10] = [
        Self::new(1, 0, 0),
        Self::new(1, 0, 1),
        Self::new(1, 0, 2),
        Self::new(1, 1, 0),
        Self::new(1, 1, 1),
        Self::new(1, 1, 2),
        Self::new(1, 2, 0),
        Self::new(1, 2, 1),
        Self::new(1, 2, 2),
        Self::new(1, 3, 0),
    ];

    /// The version files are written as, the latest snowb release.
    pub const CURRENT: Self = Self::SUPPORTED[Self::SUPPORTED.len() - 1];
}

impl fmt::Display for SbfVersion {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{}.{}.{}", self.major, self.minor, self.patch)
    }
}

#[derive(Debug, Error)]
pub enum SbfError {
    #[error("not a snowb-bmf file, the SnowBambooBMF signature is missing")]
    MissingSignature,
    #[error("unsupported snowb-bmf version {0}")]
    UnsupportedVersion(SbfVersion),
    #[error("invalid project data: {0}")]
    Decode(#[from] prost::DecodeError),
    #[error("invalid project data in a pre-1.1.2 file: {0}")]
    LegacyDecode(#[from] wire::WireError),
    #[error(transparent)]
    Io(#[from] std::io::Error),
}

/// snowb always gives a project a space glyph, whatever its text.
const ALWAYS_PRESENT_GLYPH: char = ' ';

impl FontSource {
    /// The font this names, with a relative file path read from `folder`, or `None` when it
    /// can't be found.
    pub fn load(&self, folder: &Path) -> Option<Vec<u8>> {
        if !self.path.is_empty() {
            let data = std::fs::read(folder.join(&self.path)).ok()?;

            // A collection's first face is the one used, as when the font was added.
            return crate::font_file::extract_face(data, 0).ok();
        }

        crate::installed_fonts::read_installed(&self.installed_name)
    }
}

impl FontResource {
    pub fn from_file(font: Vec<u8>, path: &Path) -> Self {
        Self {
            font: font.into(),
            source: Some(FontSource {
                path: path.to_string_lossy().into_owned(),
                ..Default::default()
            }),
        }
    }

    pub fn installed(font: Vec<u8>, post_script_name: &str) -> Self {
        Self {
            font: font.into(),
            source: Some(FontSource {
                installed_name: post_script_name.to_owned(),
                ..Default::default()
            }),
        }
    }

    /// Whether the font couldn't be loaded, leaving only where it should come from.
    pub fn is_missing(&self) -> bool {
        self.font.is_empty()
    }

    /// The font's own name, or where it should come from when it's missing.
    pub fn name(&self) -> String {
        if !self.is_missing() {
            return crate::render::font_file_name(&self.font);
        }

        let source = self.source.as_ref();

        source
            .map(|source| source.installed_name.as_str())
            .filter(|name| !name.is_empty())
            .map(str::to_owned)
            .or_else(|| {
                source
                    .and_then(|source| Path::new(&source.path).file_name())
                    .map(|name| name.to_string_lossy().into_owned())
            })
            .unwrap_or_else(|| "Unknown font".to_owned())
    }
}

impl Project {
    /// Loads fonts that were missing, like ones installed since, returning whether any were.
    pub fn load_missing_fonts(&mut self) -> bool {
        let Some(font) = self.style.as_mut().and_then(|style| style.font.as_mut()) else {
            return false;
        };

        let mut loaded = false;

        for resource in font
            .fonts
            .iter_mut()
            .filter(|resource| resource.is_missing())
        {
            // Paths are absolute once a project is read, so no folder is needed.
            if let Some(data) = resource
                .source
                .as_ref()
                .and_then(|source| source.load(Path::new("")))
            {
                resource.font = data.into();
                loaded = true;
            }
        }

        loaded
    }

    /// Gives every character a complete glyph entry, as snowb writes them.
    ///
    /// snowb loads the glyph list as stored without deriving it from the text, so a file
    /// missing entries would show missing glyphs there.
    pub fn fill_glyph_entries(&mut self) {
        let mut buffer = [0; 4];

        for letter in std::iter::once(ALWAYS_PRESENT_GLYPH).chain(self.text.chars()) {
            let key: &str = letter.encode_utf8(&mut buffer);

            if !self.glyphs.contains_key(key) {
                self.glyphs.insert(key.to_owned(), GlyphFont::default());
            }
        }

        for (letter, glyph) in &mut self.glyphs {
            glyph.letter.clone_from(letter);
            glyph.adjust_metric.get_or_insert_default();
        }
    }

    pub fn font(&self) -> Option<&Font> {
        self.style.as_ref()?.font.as_ref()
    }

    /// The font settings, created empty when the project has none yet.
    pub fn font_mut(&mut self) -> &mut Font {
        self.style
            .get_or_insert_default()
            .font
            .get_or_insert_default()
    }

    /// The distinct characters the font is made of, in order.
    pub fn characters(&self) -> impl Iterator<Item = char> + '_ {
        crate::character::distinct(&self.text)
    }

    pub fn glyph(&self, letter: char) -> Option<&GlyphFont> {
        self.glyphs.get(letter.encode_utf8(&mut [0; 4]) as &str)
    }

    /// The glyph entry for a character, added as snowb writes them when it is missing.
    pub fn glyph_mut(&mut self, letter: char) -> &mut GlyphFont {
        let mut buffer = [0; 4];
        let key: &str = letter.encode_utf8(&mut buffer);

        if !self.glyphs.contains_key(key) {
            self.glyphs.insert(
                key.to_owned(),
                GlyphFont {
                    letter: key.to_owned(),
                    adjust_metric: Some(Metric::default()),
                    ..Default::default()
                },
            );
        }

        self.glyphs.get_mut(key).expect("the glyph was just added")
    }

    /// The image drawn in place of a character, as snowb picks it: the first one selected.
    pub fn glyph_image(&self, letter: char) -> Option<&GlyphImage> {
        let mut buffer = [0; 4];
        let key: &str = letter.encode_utf8(&mut buffer);

        self.glyph_images
            .iter()
            .find(|image| image.selected && image.letter == key)
    }

    /// Draws a character from a PNG, or from the font again with `None`.
    pub fn set_glyph_image(&mut self, letter: char, png: Option<Vec<u8>>) {
        let key = letter.to_string();
        self.glyph_images.retain(|image| image.letter != key);

        if let Some(buffer) = png {
            let glyph = self.glyph(letter);
            self.glyph_images.push(GlyphImage {
                letter: key,
                adjust_metric: glyph.and_then(|glyph| glyph.adjust_metric),
                kerning: glyph.map(|glyph| glyph.kerning.clone()).unwrap_or_default(),
                buffer,
                file_type: "image/png".to_owned(),
                selected: true,
                ..Default::default()
            });
        }
    }

    fn font_count(&self) -> usize {
        self.font().map_or(0, |font| font.fonts.len())
    }

    /// Removes a font file. Glyphs drawn from it go back to the project's own fonts.
    pub fn remove_font(&mut self, index: usize) {
        if index >= self.font_count() {
            return;
        }

        self.font_mut().fonts.remove(index);
        self.remap_glyph_sources(|font_index| match font_index.cmp(&index) {
            std::cmp::Ordering::Less => Some(font_index),
            std::cmp::Ordering::Equal => None,
            std::cmp::Ordering::Greater => Some(font_index - 1),
        });
    }

    /// Makes a font file the main font, keeping the others in order as fallbacks.
    pub fn move_font_to_front(&mut self, index: usize) {
        if index >= self.font_count() {
            return;
        }

        self.font_mut().fonts[..=index].rotate_right(1);
        self.remap_glyph_sources(|font_index| match font_index.cmp(&index) {
            std::cmp::Ordering::Less => Some(font_index + 1),
            std::cmp::Ordering::Equal => Some(0),
            std::cmp::Ordering::Greater => Some(font_index),
        });
    }

    /// Points glyph sources at new font positions, dropping those mapped to `None`.
    fn remap_glyph_sources(&mut self, remap: impl Fn(usize) -> Option<usize>) {
        for glyph in self.glyphs.values_mut() {
            let new_index = glyph
                .source
                .as_ref()
                .and_then(|source| usize::try_from(source.font_index).ok())
                .map(&remap);

            match (new_index, glyph.source.as_mut()) {
                (Some(Some(new_index)), Some(source)) => source.font_index = new_index as i32,
                (Some(None), _) => glyph.source = None,
                _ => {}
            }
        }
    }
}

/// Returns the version a file was written with, without decoding the project.
pub fn read_version(bytes: &[u8]) -> Result<SbfVersion, SbfError> {
    if bytes.len() < HEADER_LENGTH || !bytes.starts_with(SIGNATURE) {
        return Err(SbfError::MissingSignature);
    }

    let [major, minor, patch] = bytes[SIGNATURE.len()..HEADER_LENGTH] else {
        unreachable!("the header was checked to be long enough");
    };

    Ok(SbfVersion::new(major, minor, patch))
}

/// Decodes a file of any released version into the current schema.
pub fn decode(bytes: &[u8]) -> Result<Project, SbfError> {
    let version = read_version(bytes)?;

    if !SbfVersion::SUPPORTED.contains(&version) {
        return Err(SbfError::UnsupportedVersion(version));
    }

    let payload = legacy::upgrade_wire_format(&bytes[HEADER_LENGTH..], version)?;
    let mut project = Project::decode(payload.as_ref())?;
    legacy::apply_migrations(&mut project, version);

    Ok(project)
}

/// Encodes a project as a file of the current version.
pub fn encode(project: &Project) -> Vec<u8> {
    let version = SbfVersion::CURRENT;
    let mut bytes = Vec::with_capacity(HEADER_LENGTH + project.encoded_len());
    bytes.extend_from_slice(SIGNATURE);
    bytes.extend_from_slice(&[version.major, version.minor, version.patch]);
    project
        .encode(&mut bytes)
        .expect("a Vec grows to fit the encoded project");

    bytes
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::{SAMPLE, sample_font, sample_project};

    #[test]
    fn decodes_sample_project() {
        let project = sample_project();
        let style = project.style.as_ref().unwrap();
        let font = style.font.as_ref().unwrap();
        let stroke = style.stroke.as_ref().unwrap();
        let layout = project.layout.as_ref().unwrap();

        assert_eq!(read_version(SAMPLE).unwrap(), SbfVersion::CURRENT);
        assert_eq!(project.text, "0123456789:");
        assert_eq!(font.size, 110);
        assert!((font.line_height - 1.395).abs() < 0.001);
        assert_eq!(font.fonts.len(), 1);
        assert_eq!(&font.fonts[0].font[..4], &[0, 1, 0, 0]);
        assert!(style.use_stroke);
        assert_eq!(stroke.width, 8);
        assert_eq!(stroke.line_join, "round");
        assert_eq!((layout.padding, layout.spacing), (1, 1));
        assert_eq!(project.glyphs.len(), 12);
        assert!(project.glyphs.contains_key(" "));
    }

    #[test]
    fn round_trips_sample_project_with_a_glyph_source() {
        let mut project = sample_project();
        let mut filled = project.clone();
        filled.fill_glyph_entries();

        // The sample was written by snowb, so filling it in must change nothing.
        assert_eq!(filled, project);

        project.glyph_mut('0').source = Some(GlyphSource {
            font_index: 1,
            letter: "\u{f54b}".to_owned(),
            scale: 0.8,
            flip_horizontal: true,
            ..Default::default()
        });

        assert_eq!(decode(&encode(&project)).unwrap(), project);
    }

    #[test]
    fn fills_glyph_entries_like_snowb() {
        let mut project = Project {
            text: "ab".to_owned(),
            ..Default::default()
        };
        project.glyphs.insert(
            "b".to_owned(),
            GlyphFont {
                source: Some(GlyphSource::default()),
                ..Default::default()
            },
        );

        project.fill_glyph_entries();

        assert_eq!(project.glyphs.keys().collect::<Vec<_>>(), [" ", "a", "b"]);

        for (letter, glyph) in &project.glyphs {
            assert_eq!(&glyph.letter, letter);
            assert_eq!(glyph.adjust_metric, Some(Metric::default()));
        }

        assert!(project.glyphs["b"].source.is_some());
    }

    fn project_with_fonts(font_count: u8, source_font: i32) -> Project {
        let mut project = Project {
            text: "#".to_owned(),
            ..Default::default()
        };
        project.font_mut().fonts = (0..font_count)
            .map(|marker| FontResource {
                font: vec![marker].into(),
                source: None,
            })
            .collect();
        project.glyph_mut('#').source = Some(GlyphSource {
            font_index: source_font,
            ..Default::default()
        });

        project
    }

    fn source_font(project: &Project) -> Option<i32> {
        project
            .glyph('#')
            .and_then(|glyph| glyph.source.as_ref())
            .map(|source| source.font_index)
    }

    fn font_markers(project: &Project) -> Vec<u8> {
        project
            .font()
            .unwrap()
            .fonts
            .iter()
            .map(|resource| resource.font[0])
            .collect()
    }

    #[test]
    fn removing_a_font_keeps_sources_on_their_font() {
        let mut kept_source = project_with_fonts(3, 2);
        let mut dropped_source = project_with_fonts(3, 2);

        kept_source.remove_font(1);
        dropped_source.remove_font(2);

        assert_eq!(font_markers(&kept_source), [0, 2]);
        assert_eq!(source_font(&kept_source), Some(1));
        assert_eq!(source_font(&dropped_source), None);
    }

    #[test]
    fn moving_a_font_to_front_keeps_sources_on_their_font() {
        let mut moved_source = project_with_fonts(3, 2);
        let mut shifted_source = project_with_fonts(3, 0);

        moved_source.move_font_to_front(2);
        shifted_source.move_font_to_front(2);

        assert_eq!(font_markers(&moved_source), [2, 0, 1]);
        assert_eq!(source_font(&moved_source), Some(0));
        assert_eq!(source_font(&shifted_source), Some(1));
    }

    #[test]
    fn loads_fonts_that_turn_up_after_the_project_was_opened() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("Comic.ttf");
        let mut project = sample_project();
        project.font_mut().fonts = vec![FontResource::from_file(Vec::new(), &path)];

        assert!(!project.load_missing_fonts());

        std::fs::write(&path, sample_font()).unwrap();

        assert!(project.load_missing_fonts());
        assert_eq!(project.font().unwrap().fonts[0].font, sample_font());
        assert!(!project.load_missing_fonts());
    }

    #[test]
    fn rejects_files_without_signature_or_of_unreleased_versions() {
        let mut unreleased = SIGNATURE.to_vec();
        unreleased.extend_from_slice(&[1, 9, 0]);

        assert!(matches!(
            decode(b"NotASnowBambooFile"),
            Err(SbfError::MissingSignature)
        ));
        assert!(matches!(
            decode(&unreleased),
            Err(SbfError::UnsupportedVersion(version)) if version == SbfVersion::new(1, 9, 0)
        ));
    }
}
