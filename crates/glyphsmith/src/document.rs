//! The open project and reading and writing it to disk.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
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
        let mut project = Self::format(path)?.read(path)?;
        // snowb files may lack entries for some characters, which the editor expects.
        project.fill_glyph_entries();

        Ok(Self {
            project,
            path: Some(path.to_path_buf()),
            has_unsaved_changes: false,
        })
    }

    /// Saves as readable TOML when the path ends in `.toml`, or as `.sbf` when it ends in that.
    pub fn save_as(&mut self, path: &Path) -> Result<()> {
        Self::format(path)?.write(&self.project, path)?;
        self.path = Some(path.to_path_buf());
        self.has_unsaved_changes = false;

        Ok(())
    }

    pub fn title(&self) -> String {
        let name = self.path.as_deref().and_then(Path::file_name).map_or_else(
            || "Untitled".to_owned(),
            |name| name.to_string_lossy().into_owned(),
        );

        if self.has_unsaved_changes {
            format!("{name} •")
        } else {
            name
        }
    }

    /// A file name for saving in `format`, from the project's name.
    pub fn file_name_for(&self, format: ProjectFormat) -> String {
        format!("{}.{}", self.export_stem(), extension(format))
    }

    /// A file name for exports, from the project's file without its extensions.
    pub fn export_stem(&self) -> String {
        self.path
            .as_deref()
            .and_then(project_stem)
            .unwrap_or_else(|| "font".to_owned())
    }

    /// The format a path names, refusing others rather than guessing one.
    fn format(path: &Path) -> Result<ProjectFormat> {
        ProjectFormat::from_path(path).with_context(|| {
            let name = path.file_name().unwrap_or_default().to_string_lossy();

            format!("{name} needs to end in .sbf or .toml")
        })
    }
}

/// `path` ending in the extension of `format`, so the name the dialog returns can't pick another.
///
/// A readable name keeps what came before, like `comic.sbf.toml`, as the readable form is named.
pub fn path_in_format(path: PathBuf, format: ProjectFormat) -> PathBuf {
    if ProjectFormat::from_path(&path) == Some(format) {
        return path;
    }

    match format {
        ProjectFormat::Binary => path.with_extension(extension(format)),
        ProjectFormat::Readable => {
            let mut name = path.into_os_string();
            name.push(".toml");

            PathBuf::from(name)
        }
    }
}

fn extension(format: ProjectFormat) -> &'static str {
    match format {
        ProjectFormat::Binary => "sbf",
        ProjectFormat::Readable => "toml",
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use glyphsmith_core::sbf::FontResource;

    use super::*;
    use crate::test_support::SAMPLE;

    #[test]
    fn saves_and_reopens_both_formats_clean() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("comic.sbf");
        fs::write(&path, SAMPLE).unwrap();
        let mut document = Document::open(&path).unwrap();
        // A font added in the app knows its file, which the readable form refers to.
        let font_path = folder.path().join("Comic.ttf");
        let font = &mut document.project.font_mut().fonts[0];
        fs::write(&font_path, &font.font).unwrap();
        *font = FontResource::from_file(font.font.to_vec(), &font_path);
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

        assert!(document.save_as(&folder.path().join("copy.cfg")).is_err());
        assert_eq!(document.file_name_for(ProjectFormat::Binary), "copy.sbf");
    }

    #[test]
    fn makes_saved_names_end_in_the_chosen_format() {
        let readable = ProjectFormat::Readable;
        let binary = ProjectFormat::Binary;

        assert_eq!(
            path_in_format("comic.sbf".into(), readable),
            Path::new("comic.sbf.toml")
        );
        assert_eq!(
            path_in_format("comic.toml".into(), readable),
            Path::new("comic.toml")
        );
        assert_eq!(
            path_in_format("comic.toml".into(), binary),
            Path::new("comic.sbf")
        );
        assert_eq!(
            path_in_format("comic".into(), binary),
            Path::new("comic.sbf")
        );
    }
}
