//! The open project and reading and writing it to disk.

use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use glyphsmith_core::bmfont::BitmapFont;
use glyphsmith_core::fonts_xml::{self, Change, FontDeclaration};
use glyphsmith_core::project::new_project;
use glyphsmith_core::sbf::{self, Project, readable};
use glyphsmith_core::target::ExportTarget;

const NEW_PROJECT_SIZE: i32 = 48;
const NEW_PROJECT_TEXT: &str = "0123456789:";

pub struct Document {
    pub project: Project,
    /// Where the project was opened from or last saved to.
    pub path: Option<PathBuf>,
    pub has_unsaved_changes: bool,
}

impl Document {
    pub fn new() -> Self {
        let project = new_project("Untitled", Vec::new(), NEW_PROJECT_SIZE, NEW_PROJECT_TEXT)
            .expect("a project without fonts has no font to fail parsing");

        Self {
            project,
            path: None,
            has_unsaved_changes: false,
        }
    }

    /// Opens a `.sbf` file or its readable `.toml` form.
    pub fn open(path: &Path) -> Result<Self> {
        let mut project = if Self::is_readable(path) {
            readable::read(path)?
        } else {
            sbf::decode(&fs::read(path)?)?
        };
        project.fill_glyph_entries();

        Ok(Self {
            project,
            path: Some(path.to_path_buf()),
            has_unsaved_changes: false,
        })
    }

    /// Saves as readable TOML when the path ends in `.toml`, otherwise as `.sbf`.
    pub fn save_as(&mut self, path: &Path) -> Result<()> {
        if Self::is_readable(path) {
            readable::write(&self.project, path)?;
        } else {
            fs::write(path, sbf::encode(&self.project))?;
        }

        self.path = Some(path.to_path_buf());
        self.has_unsaved_changes = false;

        Ok(())
    }

    pub fn title(&self) -> String {
        let name = self
            .path
            .as_ref()
            .and_then(|path| path.file_name())
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| "Untitled".to_owned());

        if self.has_unsaved_changes {
            format!("{name} •")
        } else {
            name
        }
    }

    /// A file name for exports, from the project's file without its extensions.
    pub fn export_stem(&self) -> String {
        let file_name = self
            .path
            .as_ref()
            .and_then(|path| path.file_name())
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| "font".to_owned());

        [".toml", ".sbf"].iter().fold(file_name, |name, extension| {
            name.strip_suffix(extension)
                .map(str::to_owned)
                .unwrap_or(name)
        })
    }

    fn is_readable(path: &Path) -> bool {
        path.extension()
            .is_some_and(|extension| extension == "toml")
    }
}

/// What an export wrote.
pub struct Export {
    /// Every file written, the `.fnt` first.
    pub written: Vec<PathBuf>,
    /// How `fonts.xml` next to the font changed, with the font's id, when there is one.
    pub fonts_xml: Option<(Change, String)>,
}

/// Writes the font's files for its target next to `fnt_path`. For Connect IQ, the font is
/// also declared in a `fonts.xml` already in that folder.
pub fn export_font(font: &BitmapFont, characters: &str, fnt_path: &Path) -> Result<Export> {
    let Some(stem) = fnt_path.file_stem().map(|stem| stem.to_string_lossy()) else {
        bail!("{} needs a file name", fnt_path.display());
    };

    let folder = fnt_path.parent().unwrap_or(Path::new(""));
    let mut written = Vec::new();

    for file in font.files(&stem)? {
        let path = folder.join(&file.name);
        fs::write(&path, &file.contents).with_context(|| format!("writing {}", path.display()))?;
        written.push(path);
    }

    let fonts_xml = if font.target == ExportTarget::ConnectIq {
        let declaration = FontDeclaration::for_built_font(&format!("{stem}.fnt"), characters, font);

        fonts_xml::update_in_folder(folder, &declaration)
            .with_context(|| format!("updating {}", folder.join(fonts_xml::FILE_NAME).display()))?
            .map(|change| (change, declaration.id))
    } else {
        None
    };

    Ok(Export { written, fonts_xml })
}

#[cfg(test)]
mod tests {
    use super::*;
    use glyphsmith_core::bmfont::BitmapFontBuilder;

    const SAMPLE: &[u8] =
        include_bytes!("../../glyphsmith-core/tests/fixtures/comic_relief_110_stroke.sbf");

    fn sample_document(folder: &Path) -> Document {
        let path = folder.join("comic.sbf");
        fs::write(&path, SAMPLE).unwrap();

        Document::open(&path).unwrap()
    }

    #[test]
    fn saves_and_reopens_both_formats() {
        let folder = tempfile::tempdir().unwrap();
        let mut document = sample_document(folder.path());
        document.project.text.push('%');
        document.project.fill_glyph_entries();

        for file_name in ["copy.sbf", "copy.sbf.toml"] {
            let path = folder.path().join(file_name);
            document.save_as(&path).unwrap();

            assert_eq!(Document::open(&path).unwrap().project, document.project);
        }
    }

    #[test]
    fn marks_saved_documents_clean() {
        let folder = tempfile::tempdir().unwrap();
        let mut document = sample_document(folder.path());
        document.has_unsaved_changes = true;

        document.save_as(&folder.path().join("copy.sbf")).unwrap();

        assert!(!document.has_unsaved_changes);
        assert_eq!(document.title(), "copy.sbf");
    }

    #[test]
    fn names_exports_after_the_project() {
        let mut document = Document::new();
        assert_eq!(document.export_stem(), "font");

        document.path = Some(PathBuf::from("fonts/heart_rate.sbf.toml"));

        assert_eq!(document.export_stem(), "heart_rate");
    }

    #[test]
    fn exports_font_and_page() {
        let folder = tempfile::tempdir().unwrap();
        let document = sample_document(folder.path());
        let font = BitmapFontBuilder::new(&document.project).build().unwrap();

        let export = export_font(
            &font,
            &document.project.text,
            &folder.path().join("time.fnt"),
        )
        .unwrap();

        assert!(
            fs::read_to_string(&export.written[0])
                .unwrap()
                .contains("file=\"time.png\"")
        );
        assert!(export.written[1].ends_with("time.png") && export.written[1].is_file());
        assert!(export.fonts_xml.is_none());
    }

    #[test]
    fn exports_playdate_fonts_without_touching_fonts_xml() {
        let folder = tempfile::tempdir().unwrap();
        let mut document = sample_document(folder.path());
        ExportTarget::Playdate.set_on(&mut document.project);
        let font = BitmapFontBuilder::new(&document.project).build().unwrap();
        fs::write(folder.path().join("fonts.xml"), "<fonts>\n</fonts>\n").unwrap();

        let export = export_font(
            &font,
            &document.project.text,
            &folder.path().join("time.fnt"),
        )
        .unwrap();
        let names: Vec<String> = export
            .written
            .iter()
            .map(|path| path.file_name().unwrap().to_string_lossy().into_owned())
            .collect();

        assert_eq!(names[0], "time.fnt");
        assert!(names[1].starts_with("time-table-") && names[1].ends_with(".png"));
        assert!(export.fonts_xml.is_none());
        assert_eq!(
            fs::read_to_string(folder.path().join("fonts.xml")).unwrap(),
            "<fonts>\n</fonts>\n"
        );
    }

    #[test]
    fn declares_exported_font_in_existing_fonts_xml() {
        let folder = tempfile::tempdir().unwrap();
        let document = sample_document(folder.path());
        let font = BitmapFontBuilder::new(&document.project).build().unwrap();
        fs::write(folder.path().join("fonts.xml"), "<fonts>\n</fonts>\n").unwrap();

        let export = export_font(
            &font,
            "0123456789:\u{f004}",
            &folder.path().join("time.fnt"),
        )
        .unwrap();
        let xml = fs::read_to_string(folder.path().join("fonts.xml")).unwrap();

        assert_eq!(export.fonts_xml, Some((Change::Added, "Time".to_owned())));
        assert!(xml.contains(
            r#"<font id="Time" filename="time.fnt" filter="0123456789:" antialias="true" />"#
        ));
    }
}
