//! The open project, the font being edited in it, and reading and writing it to disk.

use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use glyphsmith_core::device::DeviceCatalog;
use glyphsmith_core::font_set::{FontSetDocument, SetFont, snowb};
use glyphsmith_core::paths::project_stem;
use glyphsmith_core::sbf::Project;

use crate::font_panel::FontEdit;

/// A change to a whole font of the project, made to the one being edited.
#[derive(Debug, Clone, PartialEq)]
pub enum FontChange {
    Rename(String),
    Duplicate,
    /// Adds a font that takes this one's settings and changes some.
    Extend,
    /// Adds a font with the sources and screens of this one.
    New,
    Remove,
    /// Takes the settings of the font at this place, keeping its own screens and outputs.
    CopySettingsFrom(usize),
}

pub struct Document {
    /// The font being edited, as the file builds it. Panels edit a copy of it.
    pub project: Project,
    /// Where the project was opened from or last saved to.
    pub path: Option<PathBuf>,
    pub has_unsaved_changes: bool,
    pub file: FontSetDocument,
    /// The font being edited, by its place in the file.
    pub active: usize,
}

impl Document {
    pub fn new(catalog: &DeviceCatalog) -> Self {
        Self::editing(FontSetDocument::untitled(catalog), None)
    }

    /// Opens a project, whose screens can be named by the devices in `catalog`.
    pub fn open(path: &Path, catalog: &DeviceCatalog) -> Result<Self> {
        let file = FontSetDocument::open(path, catalog)?;

        Ok(Self::editing(file, Some(path.to_path_buf())))
    }

    /// Makes a project at `path` with a font for each `.sbf` file and opens it, returning what
    /// the files held that the project couldn't.
    pub fn import(
        files: &[PathBuf],
        path: &Path,
        catalog: &DeviceCatalog,
    ) -> Result<(Self, Vec<String>)> {
        let folder = path.parent().unwrap_or(Path::new(""));
        let imported = snowb::import(files, folder)?;
        fs::write(path, &imported.text).with_context(|| format!("writing {}", path.display()))?;

        Ok((Self::open(path, catalog)?, imported.dropped))
    }

    fn editing(file: FontSetDocument, path: Option<PathBuf>) -> Self {
        Self {
            project: file.set().fonts[0].project.clone(),
            path,
            has_unsaved_changes: false,
            file,
            active: 0,
        }
    }

    /// The font being edited, with where its settings come from.
    pub fn font(&self) -> &SetFont {
        &self.file.set().fonts[self.active]
    }

    /// Edits another of the project's fonts.
    pub fn select_font(&mut self, index: usize) {
        if let Some(font) = self.file.set().fonts.get(index) {
            self.active = index;
            self.project = font.project.clone();
        }
    }

    /// Writes the settings `edits` name, as `edited` has them, into the font being edited.
    pub fn apply(&mut self, edits: &[FontEdit], edited: &Project) -> Result<()> {
        let result = edits.iter().try_for_each(|edit| match edit {
            FontEdit::Set(key) => {
                let value = self.file.setting_of(edited, key)?;
                self.file.set_setting(self.active, key, value)
            }
            FontEdit::Reset(key) => self.file.reset_setting(self.active, key),
        });

        self.stored(result.map_err(Into::into))
    }

    /// Writes every glyph `edited` changed into the font being edited.
    pub fn apply_glyphs(&mut self, edited: &Project) -> Result<()> {
        let changed: Vec<char> = edited
            .glyphs
            .iter()
            .filter(|(letter, glyph)| self.project.glyphs.get(*letter) != Some(glyph))
            .filter_map(|(letter, _)| letter.chars().next())
            .collect();
        let result = changed
            .into_iter()
            .try_for_each(|letter| self.file.set_glyph(self.active, letter, edited));

        self.stored(result.map_err(Into::into))
    }

    /// Takes the font back as the file now builds it, which an edit that failed leaves as it
    /// was.
    fn stored(&mut self, result: Result<()>) -> Result<()> {
        self.project = self.font().project.clone();
        self.has_unsaved_changes |= result.is_ok();

        result
    }

    /// Changes the font being edited as a whole, then edits the one it leaves to edit: the new
    /// font, or the one before a removed one.
    pub fn change_font(&mut self, change: FontChange) -> Result<()> {
        let file = &mut self.file;
        let name = file.set().fonts[self.active].name.clone();
        let edited = match change {
            FontChange::Rename(new_name) => file.rename_font(&name, &new_name)?,
            FontChange::Duplicate => file.duplicate_font(&name)?,
            FontChange::Extend => file.extend_font(&name)?,
            FontChange::New => file.new_font(self.active)?,
            FontChange::Remove => {
                file.remove_font(&name)?;
                let before = self.active.saturating_sub(1);

                file.set().fonts[before].name.clone()
            }
            FontChange::CopySettingsFrom(from) => {
                file.copy_settings(from, self.active)?;

                name
            }
        };
        let index = file
            .set()
            .fonts
            .iter()
            .position(|font| font.name == edited)
            .unwrap_or_default();
        self.has_unsaved_changes = true;
        self.select_font(index);

        Ok(())
    }

    /// Saves the project, with the paths in it changed to start from the new place.
    pub fn save_as(&mut self, path: &Path) -> Result<()> {
        self.file.save_as(path)?;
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

    /// A file name for saving, from the project's file or else `face.toml`.
    pub fn file_name(&self) -> String {
        let stem = self
            .path
            .as_deref()
            .and_then(project_stem)
            .unwrap_or_else(|| "face".to_owned());

        format!("{stem}.toml")
    }
}

/// `path` ending in `.toml`, so the name a dialog returns is always a project.
pub fn project_path(path: PathBuf) -> PathBuf {
    if path
        .extension()
        .is_some_and(|extension| extension == "toml")
    {
        path
    } else {
        path.with_extension("toml")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FACE: &str = "output = \"resources/fonts\"\n\n[screens.watch]\ndesign = \"round-454x454\"\n\n\
                        [fonts.time]\nscreens = \"watch\"\ntext = \"0123\"\nsize = 80\n\n\
                        [fonts.date]\nextends = \"time\"\nscreens = \"watch\"\nsize = 24\n";

    fn document() -> Document {
        let file =
            FontSetDocument::from_text(FACE, PathBuf::new(), &DeviceCatalog::default()).unwrap();

        Document::editing(file, None)
    }

    #[test]
    fn writes_only_the_settings_an_edit_names() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("face.toml");
        let mut document = document();
        document.select_font(1);
        let mut edited = document.project.clone();
        edited.font_mut().size = 30;
        edited.font_mut().line_height = 2.0;

        document.apply(&[FontEdit::Set("size")], &edited).unwrap();
        document.save_as(&path).unwrap();

        let saved = fs::read_to_string(&path).unwrap();
        assert!(
            saved.contains("size = 30") && !saved.contains("line_height"),
            "{saved}"
        );
        assert_eq!(document.project.font().unwrap().size, 30);
        assert!(!document.has_unsaved_changes);

        document.apply(&[FontEdit::Reset("size")], &edited).unwrap();
        assert_eq!(document.project.font().unwrap().size, 80);
        assert_eq!(document.title(), "face.toml •");
    }

    #[test]
    fn writes_the_glyphs_an_edit_changed() {
        let mut document = document();
        let mut edited = document.project.clone();
        edited
            .glyph_mut('1')
            .adjust_metric
            .get_or_insert_default()
            .y_offset = 3;

        document.apply_glyphs(&edited).unwrap();

        assert!(
            document.file.text().contains("[fonts.time.glyphs.1]"),
            "{}",
            document.file.text()
        );
        assert_eq!(
            document
                .project
                .glyph('1')
                .unwrap()
                .adjust_metric
                .unwrap()
                .y_offset,
            3
        );
    }

    #[test]
    fn keeps_editing_the_font_a_change_leaves() {
        let mut document = document();
        let edited = |document: &Document| document.font().name.clone();

        document.change_font(FontChange::Extend).unwrap();
        assert_eq!(edited(&document), "time_variant");
        document
            .change_font(FontChange::Rename("Time small".to_owned()))
            .unwrap();
        assert_eq!(edited(&document), "time_small");
        document.change_font(FontChange::Remove).unwrap();
        assert_eq!(edited(&document), "time");
        assert!(document.change_font(FontChange::Remove).is_err());
        assert!(document.has_unsaved_changes);
    }

    #[test]
    fn names_saved_projects_as_projects() {
        assert_eq!(project_path("face".into()), Path::new("face.toml"));
        assert_eq!(project_path("face.toml".into()), Path::new("face.toml"));
        assert_eq!(document().file_name(), "face.toml");
    }
}
