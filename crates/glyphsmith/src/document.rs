//! The open project and reading and writing it to disk.

use std::fs;
use std::path::{Path, PathBuf};

use anyhow::Result;
use glyphsmith_core::project::new_project;
use glyphsmith_core::sbf::{self, Project, readable};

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

#[cfg(test)]
mod tests {
    use super::*;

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
}
