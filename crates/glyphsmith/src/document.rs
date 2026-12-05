//! The open project and reading and writing it to disk.

use std::borrow::Cow;
use std::path::{Path, PathBuf};

use anyhow::Result;
use glyphsmith_core::project::new_project;
use glyphsmith_core::project_file::{ProjectFormat, project_stem};
use glyphsmith_core::sbf::Project;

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
        let mut project = Self::format(path).read(path)?;
        // snowb files may lack entries for some characters, which the editor expects.
        project.fill_glyph_entries();

        Ok(Self {
            project,
            path: Some(path.to_path_buf()),
            has_unsaved_changes: false,
        })
    }

    /// Saves as readable TOML when the path ends in `.toml`, otherwise as `.sbf`.
    pub fn save_as(&mut self, path: &Path) -> Result<()> {
        Self::format(path).write(&self.project, path)?;
        self.path = Some(path.to_path_buf());
        self.has_unsaved_changes = false;

        Ok(())
    }

    pub fn title(&self) -> String {
        let name = self
            .path
            .as_deref()
            .and_then(Path::file_name)
            .map_or(Cow::Borrowed("Untitled"), |name| name.to_string_lossy());

        if self.has_unsaved_changes {
            format!("{name} •")
        } else {
            name.into_owned()
        }
    }

    /// A file name for exports, from the project's file without its extensions.
    pub fn export_stem(&self) -> String {
        self.path
            .as_deref()
            .and_then(project_stem)
            .unwrap_or_else(|| "font".to_owned())
    }

    fn format(path: &Path) -> ProjectFormat {
        ProjectFormat::from_path(path).unwrap_or(ProjectFormat::Binary)
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;
    use crate::test_support::SAMPLE;

    #[test]
    fn saves_and_reopens_both_formats_clean() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("comic.sbf");
        fs::write(&path, SAMPLE).unwrap();
        let mut document = Document::open(&path).unwrap();
        document.project.text.push('%');
        document.project.fill_glyph_entries();
        document.has_unsaved_changes = true;

        for file_name in ["copy.sbf", "copy.sbf.toml"] {
            let path = folder.path().join(file_name);
            document.save_as(&path).unwrap();

            assert_eq!(Document::open(&path).unwrap().project, document.project);
            assert!(!document.has_unsaved_changes);
            assert_eq!(document.title(), file_name);
            assert_eq!(document.export_stem(), "copy");
        }
    }
}
