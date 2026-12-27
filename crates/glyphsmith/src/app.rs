//! The studio window: font settings, device preview and glyphs side by side.

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, channel};
use std::thread;
use std::time::{Duration, Instant};

use eframe::egui::{
    self, Frame, Id, Key, Margin, RichText, ScrollArea, Sense, TextEdit, ThemePreference, Ui, Vec2,
    ViewportCommand,
};
use glyphsmith_core::bmfont::{BitmapFont, BitmapFontBuilder, BuildError};
use glyphsmith_core::device::DeviceSource;
use glyphsmith_core::font_set::snowb::screen_name;
use glyphsmith_core::font_set::{SetFontExport, font_title, import, output_id};
use glyphsmith_core::sbf::{Project, ReferenceScreen};
use glyphsmith_core::screen_scale::reference_screen;
use glyphsmith_core::target::ExportTarget;

use crate::atlas::BuiltFont;
use crate::color_field;
use crate::command_line_tool;
use crate::document::{DiskChange, Document, FontChange, ProjectEdit, project_path};
use crate::font_names::FontNames;
use crate::font_panel::{FontContext, FontEdit, FontPanel};
use crate::glyph_panel::GlyphPanel;
use crate::menu::{Command, Menu, UndoState, pass_to_text_field};
use crate::preview::{CanvasSettings, DevicePreview, LayerFonts};
use crate::project_panel::{ProjectSettings, SettingsChange, SettingsPane};
use crate::recent_projects::RecentProjects;
use crate::screen_menu::ScreenChoice;
use crate::screenshot::Screenshot;
use crate::theme;

/// The height of the macOS title bar, which the toolbar sits under in the same colour.
const TITLE_BAR_HEIGHT: f32 = if cfg!(target_os = "macos") { 28.0 } else { 0.0 };
const TOOLBAR_HEIGHT: f32 = 44.0;
/// Space kept around the device when it is fitted to the window.
const CANVAS_PADDING: f32 = 32.0;

enum Status {
    Info(String),
    Warning(String),
    Error(String),
}

/// What the inspector on the right shows, like the tabs of an inspector in Xcode.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum InspectorTab {
    Font,
    Export,
    Glyph,
    Text,
}

impl InspectorTab {
    const ALL: [Self; 4] = [Self::Font, Self::Export, Self::Glyph, Self::Text];

    /// Picks a tab by name, for showing one in a screenshot.
    fn named(name: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|tab| tab.label().eq_ignore_ascii_case(name))
    }

    fn label(self) -> &'static str {
        match self {
            Self::Font => "Font",
            Self::Export => "Export",
            Self::Glyph => "Glyph",
            Self::Text => "Text",
        }
    }
}

/// What an inspector panel changed in the font being edited, on a copy of it.
enum InspectorChange {
    Settings(Vec<FontEdit>, Project),
    /// The glyphs as edited, with any images chosen for them.
    Glyphs(Project, Vec<PathBuf>),
    /// Changes to the file the font's project can't show, like the screen presets.
    File(Vec<ProjectEdit>),
    /// Settings of `[defaults]`, as the edited defaults have them.
    Defaults(Vec<FontEdit>, Project),
}

/// What the font tabs were asked to do.
enum TabAction {
    StartRename,
    CancelRename,
    Change(FontChange),
}

/// The menu of the font tab at `index`, which is the one being edited when it's shown.
fn font_menu(ui: &mut Ui, names: &[String], index: usize) -> Option<TabAction> {
    let mut action = None;

    if ui.button("Rename…").clicked() {
        action = Some(TabAction::StartRename);
    }

    if ui
        .button("Duplicate")
        .on_hover_text("A copy exporting under its own name")
        .clicked()
    {
        action = Some(TabAction::Change(FontChange::Duplicate));
    }

    if ui
        .button("New Variant")
        .on_hover_text("A font that takes this one's settings, to change a few for other screens")
        .clicked()
    {
        action = Some(TabAction::Change(FontChange::Extend));
    }

    theme::submenu_button(ui, "Copy Settings From", |ui| {
        for (other, name) in names
            .iter()
            .enumerate()
            .filter(|(other, _)| *other != index)
        {
            if ui.button(font_title(name)).clicked() {
                action = Some(TabAction::Change(FontChange::CopySettingsFrom(other)));
            }
        }
    });
    ui.separator();

    if ui
        .add_enabled(names.len() > 1, egui::Button::new("Remove"))
        .clicked()
    {
        action = Some(TabAction::Change(FontChange::Remove));
    }

    action
}

/// The fonts a face preview was last built from, so a change in any of it builds them again.
#[derive(Debug, Clone, PartialEq)]
struct FaceBuild {
    screen: Option<ReferenceScreen>,
    edits: u64,
    ids: Vec<String>,
}

type FaceFonts = Vec<(String, Result<BitmapFont, Option<String>>)>;

/// Whether a change is still being made, by dragging, typing or holding an arrow key, which
/// undo takes back as a whole.
fn is_changing(context: &egui::Context) -> bool {
    const ARROWS: [Key; 4] = [
        Key::ArrowLeft,
        Key::ArrowRight,
        Key::ArrowUp,
        Key::ArrowDown,
    ];

    context.text_edit_focused()
        || context.input(|input| {
            input.pointer.any_down() || ARROWS.iter().any(|key| input.key_down(*key))
        })
}

pub struct StudioApp {
    document: Document,
    built: Option<BuiltFont>,
    build_error: Option<String>,
    needs_rebuild: bool,
    /// A build running in the background, as large fonts take long enough to stutter typing.
    running_build: Option<Receiver<Result<BitmapFont, Option<String>>>>,
    /// The screen the current font was built for, so a new device size rebuilds it.
    built_for_screen: Option<ReferenceScreen>,
    font_names: FontNames,
    /// The fonts the texts of a project holding several are drawn in, by `fonts.xml` id.
    face_fonts: HashMap<String, BuiltFont>,
    /// Every id the project's fonts export under.
    face_ids: Vec<String>,
    running_face_build: Option<Receiver<FaceFonts>>,
    face_built_for: Option<FaceBuild>,
    face_error: Option<String>,
    /// The screen the face texts were placed on, so another screen places them again.
    face_screen: Option<ReferenceScreen>,
    /// Counts edits to the project, so fonts built from it know they're out of date.
    edits: u64,
    /// The new name being typed for the font being edited.
    renaming: Option<String>,
    focus_rename: bool,
    preview: DevicePreview,
    font_panel: FontPanel,
    glyph_panel: GlyphPanel,
    status: Option<Status>,
    shown_title: String,
    menu: Menu,
    inspector_tab: InspectorTab,
    project_settings: ProjectSettings,
    /// A picture of the studio to save before quitting, asked for in the environment.
    screenshot: Option<Screenshot>,
    appearance: ThemePreference,
    recent_projects: RecentProjects,
    /// When the project file was last looked at for changes made outside the studio.
    disk_checked: Instant,
}

/// How often the project file is looked at for changes made outside the studio.
const DISK_CHECK_INTERVAL: Duration = Duration::from_secs(1);

impl StudioApp {
    pub fn new(
        context: &egui::Context,
        project_path: Option<PathBuf>,
        device_source: DeviceSource,
        canvas: CanvasSettings,
        appearance: ThemePreference,
        recent_projects: RecentProjects,
    ) -> Self {
        theme::install(context);
        context.set_theme(appearance);
        let preview = DevicePreview::new(device_source, canvas);
        let mut app = Self {
            document: Document::new(preview.catalog()),
            built: None,
            build_error: None,
            needs_rebuild: true,
            running_build: None,
            built_for_screen: None,
            font_names: FontNames::default(),
            face_fonts: HashMap::new(),
            face_ids: Vec::new(),
            running_face_build: None,
            face_built_for: None,
            face_error: None,
            face_screen: None,
            edits: 0,
            renaming: None,
            focus_rename: false,
            preview,
            font_panel: FontPanel::new(),
            glyph_panel: GlyphPanel::new(),
            status: None,
            shown_title: String::new(),
            menu: Menu::install(context),
            inspector_tab: InspectorTab::Font,
            project_settings: ProjectSettings::default(),
            screenshot: None,
            appearance,
            recent_projects,
            disk_checked: Instant::now(),
        };
        app.menu.show_appearance(appearance);
        app.menu.show_recent(&app.recent_projects.labels());

        match project_path {
            Some(path) => app.open_path(&path),
            None => app.show_project_preview(),
        }

        if let Some((screenshot, view)) = Screenshot::from_environment() {
            app.screenshot = Some(screenshot);
            if let Some(pane) = view.strip_prefix("settings") {
                app.project_settings.open = true;
                app.project_settings.pane =
                    SettingsPane::named(pane.trim_start_matches('-')).unwrap_or_default();
            }

            if let Some(tab) = InspectorTab::named(&view) {
                app.inspector_tab = tab;
            }
        }

        app
    }

    /// Edits the font the selected text is drawn in, the one the previewed watch loads under
    /// its id, so the inspector shows the font that was clicked.
    fn edit_font_of_selected_text(&mut self) {
        let Some(id) = self
            .preview
            .selected_layer()
            .and_then(|index| self.preview.layers.get(index))
            .and_then(|layer| layer.font.clone())
        else {
            return;
        };
        let set = self.document.file.set();
        let font = match self.preview.reference_screen() {
            Some(screen) => set.font_for_screen(&id, &screen).map(|(index, _)| index),
            None => set.fonts.iter().position(|font| {
                font.project
                    .export_outputs
                    .iter()
                    .any(|output| output_id(output) == id)
            }),
        };

        if let Some(font) = font
            && font != self.document.active
        {
            self.document.select_font(font);
            self.needs_rebuild = true;
        }
    }

    /// Shows the face's texts and background as the project saves them.
    fn show_project_preview(&mut self) {
        self.edits += 1;
        let set = self.document.file.set();
        self.preview.load_background(&set.background);
        self.preview.load_face_texts(&set.preview);
        self.face_screen = self.preview.reference_screen();
    }

    fn open_path(&mut self, path: &Path) {
        match Document::open(path, self.preview.catalog()) {
            Ok(document) => {
                self.show_document(document, &format!("Opened {}", path.display()));
                self.remember_project(path);
            }
            Err(error) => {
                self.status = Some(Status::Error(format!(
                    "Could not open {}: {error:#}",
                    path.display()
                )));
            }
        }
    }

    fn remember_project(&mut self, path: &Path) {
        self.recent_projects.add(path);
        self.menu.show_recent(&self.recent_projects.labels());
    }

    /// Opens a project from the recent ones, which forget it when its file is gone.
    fn open_recent(&mut self, index: usize) {
        let Some(path) = self.recent_projects.get(index).map(Path::to_path_buf) else {
            return;
        };

        if !path.exists() {
            self.recent_projects.remove(&path);
            self.menu.show_recent(&self.recent_projects.labels());
            self.status = Some(Status::Error(format!(
                "{} has been moved or deleted",
                path.display()
            )));
        } else if self.may_discard_changes() {
            self.open_path(&path);
        }
    }

    fn clear_recent(&mut self) {
        self.recent_projects.clear();
        self.menu.show_recent(&self.recent_projects.labels());
    }

    /// Edits `document`, on the watch it was last previewed on, or else the one its first font
    /// is designed for.
    fn show_document(&mut self, document: Document, opened: &str) {
        self.document = document;
        self.needs_rebuild = true;
        self.glyph_panel = GlyphPanel::new();
        self.status = Some(Status::Info(opened.to_owned()));

        let project = &self.document.project;
        let screen = self
            .document
            .file
            .set()
            .preview_screen
            .clone()
            .or_else(|| reference_screen(project).cloned());

        if let Some(screen) = screen
            && !self.preview.select_reference_screen(&screen)
        {
            self.status = Some(Status::Warning(format!(
                "{opened}. Its screen, {}, isn't in the device list, so a {} screen stands in. \
                 Install it with the Connect IQ SDK Manager or choose another device folder.",
                screen.device,
                screen.size_label()
            )));
        }

        self.show_project_preview();
    }

    /// Asks before discarding unsaved changes.
    fn may_discard_changes(&self) -> bool {
        !self.document.has_unsaved_changes
            || rfd::MessageDialog::new()
                .set_title("Discard changes?")
                .set_description(format!(
                    "{} has unsaved changes that will be lost.",
                    self.document.title()
                ))
                .set_buttons(rfd::MessageButtons::OkCancel)
                .show()
                == rfd::MessageDialogResult::Ok
    }

    fn new_document(&mut self) {
        if self.may_discard_changes() {
            let document = Document::new(self.preview.catalog());
            self.show_document(document, "New project");
        }
    }

    fn open(&mut self) {
        if self.may_discard_changes()
            && let Some(path) = rfd::FileDialog::new()
                .add_filter("Glyphsmith project", &["toml"])
                .pick_file()
        {
            self.open_path(&path);
        }
    }

    fn save(&mut self) {
        match self.document.path.clone() {
            Some(path) => self.save_to(&path),
            None => self.save_as(),
        }
    }

    fn save_as(&mut self) {
        // A `toml` filter would make macOS rename the file to its preferred `.cfg`.
        if let Some(path) = rfd::FileDialog::new()
            .set_file_name(self.document.file_name())
            .save_file()
        {
            self.save_to(&project_path(path));
        }
    }

    fn save_to(&mut self, path: &Path) {
        self.status = Some(match self.document.save_as(path) {
            Ok(()) => {
                self.remember_project(path);

                Status::Info(format!("Saved {}", path.display()))
            }
            Err(error) => Status::Error(format!("Could not save: {error:#}")),
        });
    }

    /// Builds every font of the project, for every screen it lists.
    fn export(&mut self) {
        self.status = Some(match self.document.file.set().export() {
            Ok(fonts) => set_export_status(&fonts),
            Err(error) => Status::Error(format!("Could not export: {error}")),
        });
    }

    /// Makes a project from `.sbf` and `.fnt` files, saved where the person picks, and opens it.
    fn import(&mut self) {
        if !self.may_discard_changes() {
            return;
        }

        let Some(files) = rfd::FileDialog::new()
            .add_filter("snowb project or BMFont", &import::EXTENSIONS)
            .pick_files()
        else {
            return;
        };
        match Document::import(&files, self.preview.catalog()) {
            Ok((document, dropped)) => {
                let opened = match files.len() {
                    1 => "Imported 1 font".to_owned(),
                    count => format!("Imported {count} fonts"),
                };
                self.show_document(document, &opened);

                if !dropped.is_empty() {
                    self.status = Some(Status::Warning(format!(
                        "{opened}, leaving out what projects can't hold: {}",
                        dropped.join("; ")
                    )));
                }
            }
            Err(error) => {
                self.status = Some(Status::Error(format!("Could not import: {error:#}")));
            }
        }
    }

    /// Writes each font as a `.sbf` into a folder the person picks.
    fn export_snowb(&mut self) {
        let Some(folder) = rfd::FileDialog::new().pick_folder() else {
            return;
        };

        self.status = Some(match self.document.file.set().export_snowb(&folder) {
            Ok(written) => Status::Info(format!(
                "Wrote {} snowb projects to {}",
                written.len(),
                folder.display()
            )),
            Err(error) => Status::Error(format!("Could not export: {error}")),
        });
    }

    /// Starts building the font in the background, unless a build is already running.
    fn start_build(&mut self, ui: &Ui) {
        if self.running_build.is_some() {
            return;
        }

        self.needs_rebuild = false;
        self.built_for_screen = self.preview.reference_screen();
        // The same font the watch loads, so the glyphs and page match the texts on the face.
        let project = match &self.built_for_screen {
            Some(screen) => self
                .document
                .file
                .set()
                .project_for_screen(self.document.active, screen),
            None => self.document.project.clone(),
        };
        let (sender, receiver) = channel();
        let context = ui.ctx().clone();

        thread::spawn(move || {
            let font = BitmapFontBuilder::new(&project)
                .build()
                .map_err(reported_error);
            let _ = sender.send(font);
            context.request_repaint();
        });

        self.running_build = Some(receiver);
    }

    /// Shows a finished build, keeping the previous font on screen until then.
    fn finish_build(&mut self, ui: &Ui) {
        let Some(result) = self
            .running_build
            .as_ref()
            .and_then(|receiver| receiver.try_recv().ok())
        else {
            return;
        };

        self.running_build = None;

        match result {
            Ok(font) => {
                match &mut self.built {
                    Some(built) => built.replace(ui, font),
                    None => self.built = Some(BuiltFont::new(ui, font)),
                }

                self.build_error = None;
            }
            Err(error) => {
                self.built = None;
                self.build_error = error;
            }
        }
    }

    /// Builds the fonts the face texts use for the previewed screen, as each watch would load
    /// them, unless they're built already.
    fn start_face_build(&mut self, ui: &Ui) {
        let set = self.document.file.set();

        if self.running_face_build.is_some() {
            return;
        }

        let screen = self.preview.reference_screen();
        let mut ids: Vec<String> = self
            .preview
            .layers
            .iter()
            .filter_map(|layer| layer.font.clone())
            .collect();
        ids.sort();
        ids.dedup();
        let wanted = FaceBuild {
            screen: screen.clone(),
            edits: self.edits,
            ids: ids.clone(),
        };

        if self.face_built_for.as_ref() == Some(&wanted) {
            return;
        }

        self.face_built_for = Some(wanted);
        let projects: Vec<(String, Option<Project>)> = ids
            .into_iter()
            .map(|id| {
                let project = screen
                    .as_ref()
                    .and_then(|screen| set.font_for_screen(&id, screen))
                    .map(|(_, project)| project);

                (id, project)
            })
            .collect();
        let (sender, receiver) = channel();
        let context = ui.ctx().clone();

        thread::spawn(move || {
            let fonts: FaceFonts = projects
                .into_iter()
                .map(|(id, project)| {
                    let font = match project {
                        Some(project) => BitmapFontBuilder::new(&project)
                            .build()
                            .map_err(reported_error),
                        None => Err(Some(format!("no font is exported as {id}"))),
                    };

                    (id, font)
                })
                .collect();
            let _ = sender.send(fonts);
            context.request_repaint();
        });

        self.running_face_build = Some(receiver);
    }

    fn finish_face_build(&mut self, ui: &Ui) {
        let Some(fonts) = self
            .running_face_build
            .as_ref()
            .and_then(|receiver| receiver.try_recv().ok())
        else {
            return;
        };

        self.running_face_build = None;
        let mut errors = Vec::new();
        self.face_fonts
            .retain(|id, _| fonts.iter().any(|(built_id, _)| built_id == id));

        for (id, font) in fonts {
            match font {
                Ok(font) => match self.face_fonts.get_mut(&id) {
                    Some(built) => built.replace(ui, font),
                    None => {
                        self.face_fonts.insert(id, BuiltFont::new(ui, font));
                    }
                },
                Err(error) => {
                    self.face_fonts.remove(&id);

                    // The edited font's own build already says what's wrong with it.
                    if let Some(error) = error
                        && Some(&error) != self.build_error.as_ref()
                    {
                        errors.push(format!("{id}: {error}"));
                    }
                }
            }
        }

        self.face_error = (!errors.is_empty()).then(|| errors.join(", "));
    }

    /// Places the face texts again on another screen, or else stores where they were moved.
    fn sync_face_texts(&mut self) {
        let file = &mut self.document.file;

        if self.preview.reference_screen() != self.face_screen {
            self.face_screen = self.preview.reference_screen();
            self.preview.load_face_texts(&file.set().preview);

            // The device opened on isn't a change worth saving, only one picked afterwards.
            let device = self
                .face_screen
                .as_ref()
                .map(|screen| screen.device.clone());
            let opened_on = file
                .set()
                .preview_screen
                .as_ref()
                .map(|screen| &screen.device);

            // A custom size has no name the file could find it by again.
            if let Some(device) =
                device.filter(|device| device != "custom" && Some(device) != opened_on)
            {
                match file.set_preview_device(&device) {
                    Ok(()) => self.document.has_unsaved_changes = true,
                    Err(error) => {
                        self.status = Some(Status::Error(format!(
                            "Could not store the device: {error:#}"
                        )));
                    }
                }
            }
        } else if !self.preview.background_matches(&file.set().background) {
            match file.set_background(&self.preview.saved_background()) {
                Ok(()) => self.document.has_unsaved_changes = true,
                Err(error) => {
                    self.status = Some(Status::Error(format!(
                        "Could not store the background: {error:#}"
                    )));
                }
            }
        } else if let Some(texts) = self.preview.take_face_texts() {
            match file.set_preview(&texts) {
                Ok(()) => self.document.has_unsaved_changes = true,
                Err(error) => {
                    self.status = Some(Status::Error(format!(
                        "Could not store the texts: {error:#}"
                    )));
                }
            }
        }

        self.face_ids = file.set().font_ids();
    }

    fn run(&mut self, command: Command, ui: &Ui) {
        match command {
            Command::New => self.new_document(),
            Command::Open => self.open(),
            Command::OpenRecent(index) => self.open_recent(index),
            Command::ClearRecent => self.clear_recent(),
            Command::Save => self.save(),
            Command::SaveAs => self.save_as(),
            Command::Import => self.import(),
            Command::Export => self.export(),
            Command::ExportSnowb => self.export_snowb(),
            Command::ProjectSettings => self.project_settings.open = true,
            Command::Undo | Command::Redo => self.step_through_history(command, ui),
            Command::ZoomIn => self.preview.zoom_in(),
            Command::ZoomOut => self.preview.zoom_out(),
            Command::ActualSize => self.preview.actual_size(),
            Command::ZoomToFit => self.preview.zoom_to_fit(),
            Command::Appearance(appearance) => self.set_appearance(ui, appearance),
            Command::InstallCommandLineTool => self.install_command_line_tool(),
            Command::Quit => ui.ctx().send_viewport_cmd(ViewportCommand::Close),
        }
    }

    /// Undoes or redoes a change to the project, or what was typed in the focused text field.
    fn step_through_history(&mut self, command: Command, ui: &Ui) {
        // Going back in the middle of a drag would leave it moving something else.
        if pass_to_text_field(ui.ctx(), command) || ui.input(|input| input.pointer.any_down()) {
            return;
        }

        let screen_before = self.document.file.set().preview_screen.clone();
        let stepped = match command {
            Command::Redo => self.document.redo(),
            _ => self.document.undo(),
        };

        match stepped {
            Ok(true) => self.show_restored_project(screen_before.as_ref()),
            Ok(false) => {}
            Err(error) => {
                self.status = Some(Status::Error(format!(
                    "Could not go back to the change: {error:#}"
                )));
            }
        }
    }

    /// Opens the project again when its file changed outside the studio, or warns that saving
    /// would write over that change.
    fn follow_disk(&mut self, ui: &Ui) {
        ui.ctx().request_repaint_after(DISK_CHECK_INTERVAL);

        // Reloading under a drag or typing would leave it changing something else.
        if self.disk_checked.elapsed() < DISK_CHECK_INTERVAL || is_changing(ui.ctx()) {
            return;
        }

        self.disk_checked = Instant::now();
        let screen_before = self.document.file.set().preview_screen.clone();
        let name = self.document.file_name();

        match self.document.follow_disk() {
            Ok(DiskChange::Unchanged) => {}
            Ok(DiskChange::Reloaded) => {
                self.show_restored_project(screen_before.as_ref());
                self.status = Some(Status::Info(format!(
                    "Reloaded {name}, which changed on disk"
                )));
            }
            Ok(DiskChange::Conflict) => {
                self.status = Some(Status::Warning(format!(
                    "{name} changed on disk. Saving writes over that change."
                )));
            }
            Err(error) => {
                self.status = Some(Status::Error(format!(
                    "{name} changed on disk but could not be reloaded: {error:#}"
                )));
            }
        }
    }

    /// Shows the project after undoing or redoing, on another screen only when the step
    /// changed the one the project names.
    fn show_restored_project(&mut self, screen_before: Option<&ReferenceScreen>) {
        let set = self.document.file.set();

        if set.preview_screen.as_ref() != screen_before
            && let Some(screen) = &self.document.previewed_on
        {
            self.preview.select_reference_screen(screen);
        }

        if !self.preview.background_matches(&set.background) {
            self.preview.load_background(&set.background);
        }

        self.preview.reload_face_texts(&set.preview);
        self.face_screen = self.preview.reference_screen();
        self.glyph_panel.reload();
        self.needs_rebuild = true;
        self.edits += 1;
    }

    /// Makes a finished change a step to undo, and shows in the menu what can be undone.
    fn track_changes(&mut self, ui: &Ui) {
        self.document.previewed_on = self.preview.reference_screen();
        self.document.track_changes(!is_changing(ui.ctx()));

        // A text field has steps of its own.
        let typing = ui.ctx().text_edit_focused();
        let state = self.undo_state();
        self.menu.show_undo_state(UndoState {
            can_undo: state.can_undo || typing,
            can_redo: state.can_redo || typing,
        });
    }

    fn undo_state(&self) -> UndoState {
        UndoState {
            can_undo: self.document.can_undo(),
            can_redo: self.document.can_redo(),
        }
    }

    fn install_command_line_tool(&mut self) {
        self.status = Some(match command_line_tool::install() {
            Ok(installed) if installed.needs_attention() => Status::Warning(installed.to_string()),
            Ok(installed) => Status::Info(installed.to_string()),
            Err(error) => Status::Error(format!(
                "Could not install the command line tool: {error:#}"
            )),
        });
    }

    fn set_appearance(&mut self, ui: &Ui, appearance: ThemePreference) {
        self.appearance = appearance;
        ui.ctx().set_theme(appearance);
        self.menu.show_appearance(appearance);
    }

    fn update_title(&mut self, ui: &Ui) {
        let title = format!("{} — Glyphsmith", self.document.title());

        if title != self.shown_title {
            ui.ctx()
                .send_viewport_cmd(ViewportCommand::Title(title.clone()));
            self.shown_title = title;
        }
    }

    /// Save, undo, redo and the device picker on the left, and zoom and export on the right.
    fn toolbar(&mut self, ui: &mut Ui) -> Option<Command> {
        // Empty parts of the toolbar move the window, like the title bar above it.
        let background = ui.interact(
            ui.max_rect(),
            Id::unique("toolbar-drag"),
            Sense::click_and_drag(),
        );

        if background.drag_started() {
            ui.ctx().send_viewport_cmd(ViewportCommand::StartDrag);
        }

        if background.double_clicked() {
            let maximized = ui.input(|input| input.viewport().maximized.unwrap_or(false));
            ui.ctx()
                .send_viewport_cmd(ViewportCommand::Maximized(!maximized));
        }

        let export_hint = format!(
            "Build every font for {} (⌘E)",
            ExportTarget::of(&self.document.project).label()
        );
        let export_label = "Export";
        let undo_state = self.undo_state();
        let recent = self.recent_projects.labels();
        // A new project can be saved before anything in it changes.
        let can_save = self.document.has_unsaved_changes || self.document.path.is_none();
        // Both sides change the preview, one after the other.
        let preview = RefCell::new(&mut self.preview);
        let appearance = self.appearance;

        ui.add_space((TOOLBAR_HEIGHT - ui.spacing().interact_size.y) / 2.0);
        let (menu_command, export_clicked) = egui::Sides::new().show(
            ui,
            |ui| {
                let command = Menu::toolbar_button(ui, appearance, undo_state, &recent);
                let button = Menu::document_buttons(ui, can_save, undo_state);
                ui.add_space(8.0);
                preview.borrow_mut().device_picker(ui);

                command.or(button)
            },
            |ui| {
                let export = ui
                    .add(theme::primary_button(ui, export_label))
                    .on_hover_text(export_hint)
                    .clicked()
                    .then_some(Command::Export);
                let settings = ui
                    .button("Project Settings")
                    .on_hover_text("The format, output folder, screen presets and defaults")
                    .clicked()
                    .then_some(Command::ProjectSettings);
                ui.add_space(16.0);
                preview.borrow_mut().zoom_controls(ui);

                export.or(settings)
            },
        );

        menu_command.or(export_clicked)
    }

    /// A tab for each font of a project holding several, to pick the one to edit.
    /// A tab per font, each with a menu to rename, copy or remove it, and a button adding one.
    fn font_tabs(&mut self, ui: &mut Ui) {
        let active = self.document.active;
        let names: Vec<String> = self
            .document
            .file
            .set()
            .fonts
            .iter()
            .map(|font| font.name.clone())
            .collect();
        let mut chosen = None;
        let mut action = None;

        ui.horizontal_wrapped(|ui| {
            for (index, name) in names.iter().enumerate() {
                if index == active
                    && let Some(new_name) = &mut self.renaming
                {
                    let response = theme::text_field(
                        ui,
                        TextEdit::singleline(new_name)
                            .desired_width(120.0)
                            .hint_text(font_title(name)),
                    );

                    if std::mem::take(&mut self.focus_rename) {
                        response.request_focus();
                    }

                    if ui.input(|input| input.key_pressed(Key::Escape)) {
                        action = Some(TabAction::CancelRename);
                    } else if response.lost_focus() {
                        action = Some(TabAction::Change(FontChange::Rename(new_name.clone())));
                    }

                    continue;
                }

                let response = ui
                    .selectable_label(index == active, font_title(name))
                    .on_hover_text(format!("fonts.{name}"));

                if response.clicked() || response.secondary_clicked() {
                    chosen = Some(index);
                }

                if response.double_clicked() {
                    action = Some(TabAction::StartRename);
                }

                theme::context_menu(&response, |ui| action = font_menu(ui, &names, index));
            }

            if ui
                .add(theme::icon_button("+").small())
                .on_hover_text("Add a font with the sources and screens of this one")
                .clicked()
            {
                action = Some(TabAction::Change(FontChange::New));
            }
        });

        if let Some(index) = chosen.filter(|index| *index != active) {
            self.document.select_font(index);
            self.needs_rebuild = true;
        }

        match action {
            Some(TabAction::StartRename) => {
                let index = chosen.unwrap_or(active);
                self.renaming = Some(font_title(&names[index]));
                self.focus_rename = true;
            }
            Some(TabAction::CancelRename) => self.renaming = None,
            Some(TabAction::Change(change)) => {
                self.renaming = None;
                let renamed_to_nothing =
                    matches!(&change, FontChange::Rename(name) if name.trim().is_empty());

                if !renamed_to_nothing {
                    self.change_font(change);
                }
            }
            None => {}
        }
    }

    /// The id the font being edited exports under.
    fn edited_font_id(&self) -> Option<String> {
        self.document.project.export_outputs.first().map(output_id)
    }

    fn change_font(&mut self, change: FontChange) {
        match self.document.change_font(change) {
            Ok(()) => {
                self.needs_rebuild = true;
                self.edits += 1;
            }
            Err(error) => self.status = Some(Status::Error(format!("{error:#}"))),
        }
    }

    fn navigator(&mut self, ui: &mut Ui) {
        theme::section(ui, "Screen", |ui| self.preview.screen_settings(ui));
        theme::section(ui, "Texts", |ui| {
            let edited_id = self.edited_font_id();
            let fonts = LayerFonts {
                edited: self.built.as_ref(),
                by_id: &self.face_fonts,
                ids: &self.face_ids,
                edited_id: edited_id.as_deref(),
            };
            self.preview.text_list(ui, &fonts);
        });
        theme::section(ui, "Glyphs", |ui| {
            self.glyph_panel
                .grid(ui, &self.document.project, self.built.as_ref());
        });

        if let Some(built) = &self.built {
            theme::section(ui, "Page", |ui| {
                built.page_view(ui, &mut self.glyph_panel.selected);
            });
        }
    }

    /// The tabs and the settings of the chosen one, returning what changed in the font.
    fn inspector(&mut self, ui: &mut Ui) -> Option<InspectorChange> {
        let tabs = InspectorTab::ALL.map(|tab| (tab, tab.label()));
        theme::segmented(ui, &mut self.inspector_tab, &tabs);
        ui.add_space(4.0);

        self.font_names.refresh(&self.document.project);
        let font_names = &self.font_names;
        let edited_id = self.edited_font_id();
        let screens = ScreenChoice::all(self.preview.catalog());

        // Panels edit a copy, so what changed can be written to the file first.
        let mut edited = self.document.project.clone();

        ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| match self.inspector_tab {
                InspectorTab::Font => {
                    let screen = self.preview.reference_screen();
                    let context = FontContext {
                        set: self.document.file.set(),
                        font: self.document.font(),
                        font_names,
                        screen: screen.as_ref(),
                        screens: &screens,
                        editing_defaults: false,
                    };
                    let edits = self.font_panel.ui(ui, &mut edited, &context);

                    (!edits.is_empty()).then(|| InspectorChange::Settings(edits, edited))
                }
                InspectorTab::Export => {
                    let mut file_edits = Vec::new();
                    let context = FontContext {
                        set: self.document.file.set(),
                        font: self.document.font(),
                        font_names,
                        screen: None,
                        screens: &screens,
                        editing_defaults: false,
                    };
                    let edits = FontPanel::export_ui(ui, &edited, &context, &mut file_edits);

                    if !file_edits.is_empty() {
                        Some(InspectorChange::File(file_edits))
                    } else {
                        (!edits.is_empty()).then(|| InspectorChange::Settings(edits, edited))
                    }
                }
                InspectorTab::Glyph => {
                    let mut file_edits = Vec::new();
                    let mut chosen_images = Vec::new();
                    let changed = self.glyph_panel.inspector(
                        ui,
                        &mut edited,
                        self.document.font(),
                        font_names.names(),
                        self.built.as_ref(),
                        &mut file_edits,
                        &mut chosen_images,
                    );

                    if !file_edits.is_empty() {
                        Some(InspectorChange::File(file_edits))
                    } else {
                        changed.then(|| InspectorChange::Glyphs(edited, chosen_images))
                    }
                }
                InspectorTab::Text => {
                    let fonts = LayerFonts {
                        edited: self.built.as_ref(),
                        by_id: &self.face_fonts,
                        ids: &self.face_ids,
                        edited_id: edited_id.as_deref(),
                    };
                    self.preview.text_inspector(ui, &fonts);

                    None
                }
            })
            .inner
    }

    fn status_bar(&self, ui: &mut Ui) {
        let warnings = self
            .built
            .as_ref()
            .map(|built| built.font.warnings.as_slice())
            .unwrap_or_default();
        let errors = [
            &self.build_error,
            &self.face_error,
            &self.font_panel.error,
            &self.preview.error,
        ];

        let small = |text: &str| RichText::new(text).small();

        let problems = &self.document.file.set().problems;

        for error in errors.into_iter().flatten().chain(problems) {
            ui.colored_label(ui.visuals().error_fg_color, small(error));
        }

        for warning in warnings.iter().chain(&self.preview.warning) {
            ui.colored_label(ui.visuals().warn_fg_color, small(warning));
        }

        match &self.status {
            Some(Status::Info(message)) => {
                ui.colored_label(theme::secondary_text_color(ui), small(message));
            }
            Some(Status::Warning(message)) => {
                ui.colored_label(ui.visuals().warn_fg_color, small(message));
            }
            Some(Status::Error(message)) => {
                ui.colored_label(ui.visuals().error_fg_color, small(message));
            }
            None => {
                ui.colored_label(theme::secondary_text_color(ui), small("Ready"));
            }
        }
    }
}

/// What a failed build tells the user, which is nothing for a font that has no font file
/// yet, like a new project's, since the inspector already offers to add one.
fn reported_error(error: BuildError) -> Option<String> {
    match error {
        BuildError::NoFont => None,
        error => Some(error.to_string()),
    }
}

/// Says how many fonts and files exporting every font of a project wrote.
fn set_export_status(fonts: &[SetFontExport]) -> Status {
    let files: usize = fonts
        .iter()
        .flat_map(|font| &font.outputs)
        .map(|output| {
            output.export.written.len()
                + output
                    .screens
                    .iter()
                    .map(|screen| screen.export.written.len())
                    .sum::<usize>()
        })
        .sum();
    let message = format!("Exported {} fonts, {files} files", fonts.len());
    let warned: Vec<&str> = fonts
        .iter()
        .filter(|font| !font.warnings.is_empty())
        .map(|font| font.name.as_str())
        .collect();

    if warned.is_empty() {
        Status::Info(message)
    } else {
        Status::Warning(format!(
            "{message}, with warnings for {}",
            warned.join(", ")
        ))
    }
}

/// Where the chosen device source is remembered between launches.
pub const DEVICE_SOURCE_KEY: &str = "device_source";
pub const CANVAS_KEY: &str = "canvas";
pub const APPEARANCE_KEY: &str = "appearance";
pub const RECENT_PROJECTS_KEY: &str = "recent_projects";

impl eframe::App for StudioApp {
    fn save(&mut self, storage: &mut dyn eframe::Storage) {
        // A screenshot shows a chosen view, which isn't one to come back to.
        if self.screenshot.is_some() {
            return;
        }

        eframe::set_value(storage, DEVICE_SOURCE_KEY, self.preview.source());
        eframe::set_value(storage, CANVAS_KEY, self.preview.canvas_settings());
        eframe::set_value(storage, APPEARANCE_KEY, &self.appearance);
        eframe::set_value(storage, RECENT_PROJECTS_KEY, &self.recent_projects);
    }

    fn ui(&mut self, ui: &mut Ui, _frame: &mut eframe::Frame) {
        for command in self.menu.take_commands(ui) {
            self.run(command, ui);
        }

        self.finish_build(ui);

        if self.needs_rebuild || self.preview.reference_screen() != self.built_for_screen {
            self.start_build(ui);
        }

        self.finish_face_build(ui);
        self.start_face_build(ui);

        self.follow_disk(ui);
        self.update_title(ui);

        let panel_frame = Frame::side_top_panel(ui.style());
        let toolbar_frame = panel_frame.inner_margin(Margin {
            left: 12,
            right: 12,
            top: TITLE_BAR_HEIGHT as i8,
            bottom: 0,
        });
        let toolbar_command = egui::Panel::top("toolbar")
            .exact_size(TITLE_BAR_HEIGHT + TOOLBAR_HEIGHT)
            .frame(toolbar_frame)
            .show(ui, |ui| self.toolbar(ui))
            .inner;

        if let Some(command) = toolbar_command {
            self.run(command, ui);
        }

        egui::Panel::top("font tabs")
            .frame(panel_frame.inner_margin(Margin::symmetric(12, 6)))
            .show(ui, |ui| self.font_tabs(ui));

        egui::Panel::bottom("status")
            .frame(panel_frame.inner_margin(Margin::symmetric(12, 4)))
            .show(ui, |ui| ui.horizontal_wrapped(|ui| self.status_bar(ui)));

        let glyph_before = self.glyph_panel.selected;
        let layer_before = self.preview.selected_layer();
        let sidebar_frame = panel_frame.inner_margin(theme::SIDEBAR_MARGIN);

        egui::Panel::left("navigator")
            .default_size(280.0)
            .min_size(240.0)
            .max_size(440.0)
            .frame(sidebar_frame)
            .show(ui, |ui| {
                ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .show(ui, |ui| self.navigator(ui));
            });

        let change = egui::Panel::right("inspector")
            .default_size(320.0)
            .min_size(300.0)
            .max_size(480.0)
            .frame(sidebar_frame)
            .show(ui, |ui| self.inspector(ui))
            .inner;

        egui::CentralPanel::default()
            .frame(Frame::NONE.fill(self.preview.canvas_color(ui)))
            .show(ui, |ui| {
                let available = ui.available_size() - Vec2::splat(2.0 * CANVAS_PADDING);
                self.preview.fit_zoom(ui, available);
                // Scrolling zooms instead, and dragging beside the texts pans.
                let mut canvas_area = ScrollArea::both()
                    .id_salt("preview")
                    .auto_shrink([false, false])
                    .scroll_source(egui::scroll_area::ScrollSource::SCROLL_BAR);

                if let Some(offset) = self.preview.take_pending_scroll() {
                    canvas_area = canvas_area.scroll_offset(offset);
                }

                canvas_area.show(ui, |ui| {
                    let edited_id = self.edited_font_id();
                    let fonts = LayerFonts {
                        edited: self.built.as_ref(),
                        by_id: &self.face_fonts,
                        ids: &self.face_ids,
                        edited_id: edited_id.as_deref(),
                    };
                    self.preview.canvas(ui, &fonts);
                });
            });

        // Picking something shows its settings, like selecting a layer in a design app.
        if self.glyph_panel.selected != glyph_before && self.glyph_panel.selected.is_some() {
            self.inspector_tab = InspectorTab::Glyph;
            ui.ctx().request_repaint();
        }

        // A text picks the font it's drawn in, and the tab stays, so clicking through the
        // face's texts compares their fonts side by side.
        if self.preview.selected_layer() != layer_before && self.preview.selected_layer().is_some()
        {
            self.edit_font_of_selected_text();
            ui.ctx().request_repaint();
        }

        let screen = self
            .preview
            .reference_screen()
            .map_or_else(|| "round-454x454".to_owned(), |screen| screen_name(&screen));
        let settings_change = self
            .project_settings
            .show(
                ui.ctx(),
                &mut self.document,
                self.edits,
                &screen,
                self.preview.catalog(),
            )
            .map(|change| match change {
                SettingsChange::File(edits) => InspectorChange::File(edits),
                SettingsChange::Defaults(edits, edited) => {
                    InspectorChange::Defaults(edits, *edited)
                }
            });

        if let Some(change) = change.or(settings_change) {
            let stored = match change {
                InspectorChange::Settings(edits, edited) => self.document.apply(&edits, &edited),
                InspectorChange::Glyphs(edited, images) => {
                    self.document.apply_glyphs(&edited, &images)
                }
                InspectorChange::File(edits) => edits
                    .iter()
                    .try_for_each(|edit| self.document.apply_project(edit)),
                InspectorChange::Defaults(edits, edited) => {
                    self.document.apply_defaults(&edits, &edited)
                }
            };

            if let Err(error) = stored {
                self.status = Some(Status::Error(format!(
                    "Could not apply the change: {error:#}"
                )));
            }

            self.needs_rebuild = true;
            self.edits += 1;
            ui.ctx().request_repaint();
        }

        self.sync_face_texts();
        self.track_changes(ui);

        color_field::update(ui.ctx());

        if let Some(screenshot) = &mut self.screenshot {
            screenshot.update(ui.ctx());
        }
    }
}
