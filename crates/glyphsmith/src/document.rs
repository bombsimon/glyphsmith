//! The open project, the font being edited in it, and reading and writing it to disk.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use anyhow::{Context, Result};
use glyphsmith_core::device::DeviceCatalog;
use glyphsmith_core::font_set::{FontSetDocument, FontSetSnapshot, SetFont, import};
use glyphsmith_core::paths::project_stem;
use glyphsmith_core::sbf::{Project, ReferenceScreen};
use glyphsmith_core::target::ExportTarget;

use crate::font_panel::FontEdit;
use crate::history::{History, View};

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

/// A change to the project file with its value spelled out, for what a font's project can't
/// show, like the font it extends or the screen presets.
#[derive(Debug, Clone, PartialEq)]
pub enum ProjectEdit {
    Target(ExportTarget),
    /// A value outside the fonts, like `["output"]`, or `None` to remove it.
    Value(Vec<String>, Option<toml::Value>),
    /// A value in the edited font's own table, like `["extends"]`, or `None` to remove it.
    FontValue(Vec<String>, Option<toml::Value>),
    /// Adds a screen preset designed for the screen named.
    AddPreset(String),
    RenamePreset(String, String),
    RemovePreset(String),
    /// Renames one of the edited font's glyph groups.
    RenameGroup(String, String),
}

/// A path in the file as the keys `toml_edit` takes.
fn keys(path: &[String]) -> Vec<&str> {
    path.iter().map(String::as_str).collect()
}

/// What happened to the project file on disk since it was last opened, saved or looked at.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DiskChange {
    Unchanged,
    /// It changed and was opened again, as nothing here was unsaved.
    Reloaded,
    /// It changed while this has unsaved changes, which saving would write over it.
    Conflict,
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
    /// The screen the project is previewed on, which undoing a change of screen goes back to.
    pub previewed_on: Option<ReferenceScreen>,
    history: History,
    /// The file as last opened or saved, or `None` when it was never on disk.
    saved: Option<FontSetSnapshot>,
    /// Where an unsaved import keeps the font files it wrote, which saving brings along.
    staging: Option<tempfile::TempDir>,
    /// When the file on disk last changed as far as this knows, to notice others editing it.
    disk_modified: Option<SystemTime>,
}

impl Document {
    pub fn new(catalog: &DeviceCatalog) -> Self {
        Self::editing(FontSetDocument::untitled(catalog), None)
    }

    /// Opens a project, whose screens can be named by the devices in `catalog`.
    pub fn open(path: &Path, catalog: &DeviceCatalog) -> Result<Self> {
        let file = FontSetDocument::open(path, catalog)?;
        let mut document = Self::editing(file, Some(path.to_path_buf()));
        document.disk_modified = modified_time(path);

        Ok(document)
    }

    /// Makes an unsaved project with a font for each `.sbf` or `.fnt` file, returning what the
    /// files held that the project couldn't.
    pub fn import(files: &[PathBuf], catalog: &DeviceCatalog) -> Result<(Self, Vec<String>)> {
        let staging = tempfile::tempdir().context("making a folder for the imported fonts")?;
        let imported = import::import(files, staging.path())?;
        let file =
            FontSetDocument::from_text(&imported.text, staging.path().to_path_buf(), catalog)?;
        let mut document = Self::editing(file, None);
        document.has_unsaved_changes = true;
        document.saved = None;
        document.staging = Some(staging);

        Ok((document, imported.dropped))
    }

    fn editing(file: FontSetDocument, path: Option<PathBuf>) -> Self {
        let opened = file.snapshot();

        Self {
            previewed_on: None,
            history: History::new(opened.clone()),
            saved: Some(opened),
            project: file.set().fonts[0].project.clone(),
            path,
            has_unsaved_changes: false,
            file,
            active: 0,
            staging: None,
            disk_modified: None,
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
            FontEdit::Image(path) => self.file.add_image(path),
            FontEdit::Set(key) => {
                let value = self.file.setting_of(edited, key)?;
                self.file.set_setting(self.active, key, value)
            }
            FontEdit::Reset(key) => self.file.reset_setting(self.active, key),
            FontEdit::MakeDefault(key) => {
                let value = self.font().own_value(&[key]).cloned().ok_or_else(|| {
                    glyphsmith_core::font_set::FontSetError::Invalid(format!(
                        "this font doesn't set {key} itself"
                    ))
                })?;
                self.file.make_default(self.active, key, &value)
            }
            FontEdit::RemoveDefault(key) => self.file.set_project_value(&["defaults", key], None),
        });

        self.stored(result.map_err(Into::into))
    }

    /// Writes the settings `edits` name, as `edited` has them, into `[defaults]`, where
    /// resetting one removes it.
    pub fn apply_defaults(&mut self, edits: &[FontEdit], edited: &Project) -> Result<()> {
        let result = edits.iter().try_for_each(|edit| match edit {
            FontEdit::Image(path) => self.file.add_image(path),
            FontEdit::Set(key) => {
                let value = self.file.setting_of(edited, key)?;
                self.file.set_default(key, Some(&value))
            }
            FontEdit::Reset(key) | FontEdit::RemoveDefault(key) => self.file.set_default(key, None),
            // The defaults are already where a value is made the default.
            FontEdit::MakeDefault(_) => Ok(()),
        });

        self.stored(result.map_err(Into::into))
    }

    /// Makes a change to the project file outside the font's settings.
    pub fn apply_project(&mut self, edit: &ProjectEdit) -> Result<()> {
        let file = &mut self.file;
        let result = match edit {
            ProjectEdit::Target(target) => file.set_target(*target),
            ProjectEdit::Value(at, value) => file.set_project_value(&keys(at), value.as_ref()),
            ProjectEdit::FontValue(at, value) => {
                file.set_font_value(self.active, &keys(at), value.clone())
            }
            ProjectEdit::AddPreset(design) => file.add_screen_preset(design).map(drop),
            ProjectEdit::RenamePreset(name, new_name) => {
                file.rename_screen_preset(name, new_name).map(drop)
            }
            ProjectEdit::RemovePreset(name) => file.remove_screen_preset(name),
            ProjectEdit::RenameGroup(name, new_name) => file
                .rename_glyph_group(self.active, name, new_name)
                .map(drop),
        };

        self.stored(result.map_err(Into::into))
    }

    /// Writes every glyph `edited` changed into the font being edited.
    pub fn apply_glyphs(&mut self, edited: &Project, chosen_images: &[PathBuf]) -> Result<()> {
        let image = |project: &Project, letter: char| {
            project
                .glyph_image(letter)
                .map(|image| image.buffer.clone())
        };
        let changed: Vec<char> = edited
            .glyphs
            .iter()
            .filter_map(|(key, glyph)| Some((key.chars().next()?, key, glyph)))
            .filter(|(letter, key, glyph)| {
                self.project.glyphs.get(*key) != Some(glyph)
                    || image(&self.project, *letter) != image(edited, *letter)
            })
            .map(|(letter, _, _)| letter)
            .collect();
        let result = chosen_images
            .iter()
            .try_for_each(|path| self.file.add_image(path))
            .and_then(|()| {
                changed
                    .into_iter()
                    .try_for_each(|letter| self.file.set_glyph(self.active, letter, edited))
            });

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

    /// Follows the project for undo. Changes become one step when `settled`, so a drag or a
    /// typed text is undone as a whole.
    pub fn track_changes(&mut self, settled: bool) {
        let view = View {
            font: self.active,
            screen: self.previewed_on.clone(),
        };

        self.history.track(self.file.snapshot(), view, settled);
    }

    pub fn can_undo(&self) -> bool {
        self.history.can_undo()
    }

    pub fn can_redo(&self) -> bool {
        self.history.can_redo()
    }

    /// Takes back the last change, returning whether there was one.
    pub fn undo(&mut self) -> Result<bool> {
        self.track_changes(true);
        let step = self.history.undo();

        self.show_step(step)
    }

    /// Makes the last change taken back again, returning whether there was one.
    pub fn redo(&mut self) -> Result<bool> {
        self.track_changes(true);
        let step = self.history.redo();

        self.show_step(step)
    }

    fn show_step(&mut self, step: Option<(FontSetSnapshot, View)>) -> Result<bool> {
        let Some((file, view)) = step else {
            return Ok(false);
        };

        self.file.restore(&file)?;
        let restored = self.file.snapshot();
        self.has_unsaved_changes = self.saved.as_ref() != Some(&restored);
        self.history.rewrite_present(restored);
        self.previewed_on = view.screen;
        self.select_font(view.font);

        Ok(true)
    }

    /// Saves the project, with the paths in it changed to start from the new place.
    pub fn save_as(&mut self, path: &Path) -> Result<()> {
        self.track_changes(true);
        let result = self.write_to(path);
        let written = self.file.snapshot();
        // The paths may have moved even when writing the file then failed.
        self.history.rewrite_present(written.clone());
        result?;

        self.saved = Some(written);
        self.path = Some(path.to_path_buf());
        self.has_unsaved_changes = false;
        self.disk_modified = modified_time(path);

        Ok(())
    }

    /// Opens the project again when someone else, like an agent or git, changed its file, so
    /// saving doesn't quietly write over them. Going back to before is a step to undo.
    pub fn follow_disk(&mut self) -> Result<DiskChange> {
        let Some(path) = self.path.clone() else {
            return Ok(DiskChange::Unchanged);
        };
        let modified = modified_time(&path);

        if modified.is_none() || modified == self.disk_modified {
            return Ok(DiskChange::Unchanged);
        }

        self.disk_modified = modified;
        let text =
            fs::read_to_string(&path).with_context(|| format!("reading {}", path.display()))?;

        if self.saved.as_ref().map(FontSetSnapshot::text) == Some(text.as_str()) {
            return Ok(DiskChange::Unchanged);
        }

        if self.has_unsaved_changes {
            return Ok(DiskChange::Conflict);
        }

        self.track_changes(true);
        self.file.restore(&self.file.snapshot_of(text))?;
        self.saved = Some(self.file.snapshot());
        self.track_changes(true);
        self.select_font(
            self.active
                .min(self.file.set().fonts.len().saturating_sub(1)),
        );

        Ok(DiskChange::Reloaded)
    }

    fn write_to(&mut self, path: &Path) -> Result<()> {
        if self.staging.is_some() {
            self.file.save_as_with_files(path)?;
            self.staging = None;
            // Earlier steps can name staged fonts that weren't brought along and are now gone.
            self.history = History::new(self.file.snapshot());
        } else {
            self.file.save_as(path)?;
        }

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
fn modified_time(path: &Path) -> Option<SystemTime> {
    fs::metadata(path)
        .and_then(|metadata| metadata.modified())
        .ok()
}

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
    use std::fs;

    use glyphsmith_core::sbf;

    use super::*;
    use crate::test_support::sample_project;

    const FACE: &str = "output = \"resources/fonts\"\n\n[screens.watch]\ndesign = \"round-454x454\"\n\n\
                        [fonts.time]\nscreens = \"watch\"\ntext = \"0123\"\nsize = 80\n\n\
                        [fonts.date]\nextends = \"time\"\nscreens = \"watch\"\nsize = 24\n";

    fn document() -> Document {
        let file =
            FontSetDocument::from_text(FACE, PathBuf::new(), &DeviceCatalog::default()).unwrap();

        Document::editing(file, None)
    }

    fn string(text: &str) -> toml::Value {
        toml::Value::String(text.to_owned())
    }

    fn path(keys: &[&str]) -> Vec<String> {
        keys.iter().map(|key| (*key).to_owned()).collect()
    }

    #[test]
    fn writes_what_the_project_panel_and_font_structure_change() {
        let mut document = document();
        let mut big = toml::Table::new();
        big.insert("file".to_owned(), string("date_big"));
        big.insert("id".to_owned(), string("Big"));
        let mut screens = toml::Table::new();
        screens.insert("use".to_owned(), string("watch"));
        screens.insert("fallback".to_owned(), toml::Value::Boolean(false));
        document.select_font(1);

        for edit in [
            ProjectEdit::FontValue(
                path(&["outputs"]),
                Some(toml::Value::Array(vec![
                    string("date"),
                    toml::Value::Table(big),
                ])),
            ),
            ProjectEdit::FontValue(path(&["screens"]), Some(toml::Value::Table(screens))),
            ProjectEdit::Value(path(&["output"]), Some(string("fonts"))),
            ProjectEdit::AddPreset("round-260x260".to_owned()),
            ProjectEdit::RenamePreset("watch".to_owned(), "large".to_owned()),
            ProjectEdit::Target(ExportTarget::Bmfont),
        ] {
            document.apply_project(&edit).unwrap();
        }

        assert_eq!(document.project.export_outputs.len(), 2);
        assert!(document.project.design_size_in_screen_folder);
        assert_eq!(document.font().screens_preset(), Some("large"));
        assert_eq!(ExportTarget::of(&document.project), ExportTarget::Bmfont);
        assert!(document.has_unsaved_changes);

        document.select_font(0);
        document
            .apply(&[FontEdit::MakeDefault("size")], &document.project.clone())
            .unwrap();

        assert_eq!(
            document.file.set().defaults["size"],
            toml::Value::Integer(80)
        );
        assert_eq!(document.project.font().unwrap().size, 80);

        // Extending the font that extends it would loop, so the file stays as it was.
        let before = document.file.text();
        let looped = ProjectEdit::FontValue(path(&["extends"]), Some(string("date")));

        assert!(document.apply_project(&looped).is_err());
        assert_eq!(document.file.text(), before);
    }

    #[test]
    fn writes_the_defaults_their_controls_change() {
        let mut document = document();
        let mut defaults = document.file.defaults_font().unwrap().project;
        defaults.layout.get_or_insert_default().spacing = 3;

        document
            .apply_defaults(&[FontEdit::Set("spacing")], &defaults)
            .unwrap();

        assert_eq!(
            document.file.set().defaults["spacing"],
            toml::Value::Integer(3)
        );
        assert_eq!(document.project.layout.unwrap().spacing, 3);

        document
            .apply_defaults(&[FontEdit::Reset("spacing")], &defaults)
            .unwrap();

        assert!(!document.file.set().defaults.contains_key("spacing"));
    }

    #[test]
    fn imports_unsaved_and_brings_the_embedded_fonts_along_when_saved() {
        let source = tempfile::tempdir().unwrap();
        let sbf_path = source.path().join("clock.sbf");
        fs::write(&sbf_path, sbf::encode(&sample_project())).unwrap();

        let (mut document, _) = Document::import(&[sbf_path], &DeviceCatalog::default()).unwrap();

        assert_eq!(document.path, None);
        assert!(document.has_unsaved_changes);
        assert_eq!(
            fs::read_dir(source.path()).unwrap().count(),
            1,
            "nothing is written beside the .sbf"
        );

        let saved_in = tempfile::tempdir().unwrap();
        let path = saved_in.path().join("face.toml");
        document.save_as(&path).unwrap();
        let reopened = Document::open(&path, &DeviceCatalog::default()).unwrap();
        let fonts = &reopened.project.font().unwrap().fonts;

        assert!(saved_in.path().join("fonts").is_dir());
        assert!(!fonts.is_empty() && fonts.iter().all(|font| !font.is_missing()));
        assert!(!fs::read_to_string(&path).unwrap().contains(".tmp"));
    }

    #[test]
    fn swaps_a_gradient_for_a_chosen_pattern_named_from_the_project() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("face.toml");
        let image = folder.path().join("textures/wood.png");
        fs::create_dir(folder.path().join("textures")).unwrap();
        let wood = tiny_skia::Pixmap::new(2, 2).unwrap().encode_png().unwrap();
        fs::write(&image, &wood).unwrap();
        fs::write(
            &path,
            FACE.replace(
                "size = 80\n",
                "size = 80\ngradient = { stops = [{ at = 0, color = \"#ffffff\" }] }\n",
            ),
        )
        .unwrap();
        let mut document = Document::open(&path, &DeviceCatalog::default()).unwrap();
        let mut edited = document.project.clone();
        let fill = edited.style.as_mut().unwrap().fill.as_mut().unwrap();
        fill.r#type = glyphsmith_core::bmfont::PATTERN_FILL;
        fill.pattern_texture = Some(sbf::PatternTexture {
            buffer: wood,
            scale: 1.0,
            repetition: "repeat".to_owned(),
        });

        document
            .apply(
                &[
                    FontEdit::Image(image),
                    FontEdit::Set("gradient"),
                    FontEdit::Set("pattern"),
                ],
                &edited,
            )
            .unwrap();

        let time = &document.file.set().fonts[0];
        assert_eq!(time.value(&["gradient"]), None);
        assert_eq!(
            time.value(&["pattern", "image"])
                .and_then(toml::Value::as_str),
            Some("textures/wood.png")
        );
    }

    #[test]
    fn draws_a_glyph_from_a_chosen_image_and_back_from_the_font() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("face.toml");
        let image = folder.path().join("star.png");
        let star = tiny_skia::Pixmap::new(2, 2).unwrap().encode_png().unwrap();
        fs::write(&image, &star).unwrap();
        fs::write(&path, FACE).unwrap();
        let mut document = Document::open(&path, &DeviceCatalog::default()).unwrap();
        let mut edited = document.project.clone();
        edited.set_glyph_image('1', Some(star.clone()));

        document.apply_glyphs(&edited, &[image]).unwrap();

        let image_of = |document: &Document| {
            document.file.set().fonts[0]
                .value(&["glyphs", "1", "image"])
                .cloned()
        };
        assert_eq!(image_of(&document), Some(string("star.png")));
        assert_eq!(document.project.glyph_image('1').unwrap().buffer, star);

        edited.set_glyph_image('1', None);
        document.apply_glyphs(&edited, &[]).unwrap();

        assert_eq!(image_of(&document), None);
        assert_eq!(document.project.glyph_image('1'), None);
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

        document.apply_glyphs(&edited, &[]).unwrap();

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

    fn resize(document: &mut Document, size: i32) {
        let mut edited = document.project.clone();
        edited.font_mut().size = size;
        document.apply(&[FontEdit::Set("size")], &edited).unwrap();
    }

    fn size(document: &Document) -> i32 {
        document.project.font().unwrap().size
    }

    #[test]
    fn undoes_and_redoes_a_settled_change_as_one_step() {
        let mut document = document();
        let opened = document.file.text();
        document.track_changes(true);

        for dragged in [81, 82, 83] {
            resize(&mut document, dragged);
            document.track_changes(false);
        }

        assert!(
            document.can_undo(),
            "a change still being made can be undone"
        );
        document.track_changes(true);
        resize(&mut document, 90);
        document.track_changes(true);

        assert!(document.undo().unwrap());
        assert_eq!(size(&document), 83);
        assert!(document.undo().unwrap());
        assert_eq!(document.file.text(), opened);
        assert!(!document.has_unsaved_changes);
        assert!(!document.undo().unwrap());

        assert!(document.redo().unwrap());
        assert_eq!(size(&document), 83);
        assert!(document.has_unsaved_changes);

        resize(&mut document, 70);
        document.track_changes(true);
        assert!(
            !document.can_redo(),
            "a new change replaces the undone ones"
        );
    }

    #[test]
    fn shows_the_font_a_step_changed() {
        let mut document = document();
        document.track_changes(true);
        document.select_font(1);
        document.track_changes(true);
        resize(&mut document, 30);
        document.track_changes(true);
        document.select_font(0);
        document.track_changes(true);

        document.undo().unwrap();
        assert_eq!((document.active, size(&document)), (1, 24));
        document.select_font(0);
        document.track_changes(true);
        document.redo().unwrap();
        assert_eq!((document.active, size(&document)), (1, 30));

        document.change_font(FontChange::Remove).unwrap();
        document.undo().unwrap();
        assert_eq!(document.font().name, "date");
    }

    /// Writes `text` as if someone else saved it later, since file times can be too coarse to
    /// tell two quick writes apart.
    fn write_later(path: &Path, text: &str) {
        let before = fs::metadata(path).unwrap().modified().unwrap();
        fs::write(path, text).unwrap();
        fs::File::options()
            .write(true)
            .open(path)
            .unwrap()
            .set_modified(before + std::time::Duration::from_secs(2))
            .unwrap();
    }

    #[test]
    fn follows_changes_on_disk_unless_it_has_unsaved_ones() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("face.toml");
        fs::write(&path, FACE).unwrap();
        let mut document = Document::open(&path, &DeviceCatalog::default()).unwrap();

        assert_eq!(document.follow_disk().unwrap(), DiskChange::Unchanged);

        write_later(&path, FACE);
        assert_eq!(document.follow_disk().unwrap(), DiskChange::Unchanged);

        write_later(&path, &FACE.replace("size = 80", "size = 96"));
        assert_eq!(document.follow_disk().unwrap(), DiskChange::Reloaded);
        assert_eq!(size(&document), 96);
        assert!(!document.has_unsaved_changes);

        assert!(document.undo().unwrap());
        assert_eq!(size(&document), 80);
        assert!(document.has_unsaved_changes);

        write_later(&path, &FACE.replace("size = 80", "size = 120"));
        assert_eq!(document.follow_disk().unwrap(), DiskChange::Conflict);
        assert_eq!(size(&document), 80);
        assert_eq!(document.follow_disk().unwrap(), DiskChange::Unchanged);
    }

    #[test]
    fn undoes_past_a_save_with_paths_from_the_new_folder() {
        let parent = tempfile::tempdir().unwrap();
        let (old, new) = (parent.path().join("old"), parent.path().join("new"));
        fs::create_dir_all(&old).unwrap();
        fs::create_dir_all(&new).unwrap();
        let path = old.join("face.toml");
        fs::write(
            &path,
            "output = \"out\"\n\n[fonts.time]\ntext = \"0\"\nsize = 80\nsources = [{ file = \"a.ttf\" }]\n",
        )
        .unwrap();
        let mut document = Document::open(&path, &DeviceCatalog::default()).unwrap();
        resize(&mut document, 90);
        document.save_as(&new.join("face.toml")).unwrap();

        assert!(document.undo().unwrap());
        assert_eq!(size(&document), 80);
        assert!(document.has_unsaved_changes);
        let text = document.file.text();
        assert!(text.contains("../old/a.ttf"), "{text}");

        assert!(document.redo().unwrap());
        assert!(!document.has_unsaved_changes);
        assert!(!document.redo().unwrap());
    }

    #[test]
    fn names_saved_projects_as_projects() {
        assert_eq!(project_path("face".into()), Path::new("face.toml"));
        assert_eq!(project_path("face.toml".into()), Path::new("face.toml"));
        assert_eq!(document().file_name(), "face.toml");
    }
}
