//! The studio window: font settings, device preview and glyphs side by side.

use std::borrow::Cow;
use std::cell::RefCell;
use std::fmt::Write;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, channel};
use std::thread;

use eframe::egui::{
    self, Frame, Id, Margin, RichText, ScrollArea, Sense, ThemePreference, Ui, Vec2,
    ViewportCommand,
};
use glyphsmith_core::bmfont::{BitmapFont, BitmapFontBuilder};
use glyphsmith_core::device::DeviceSource;
use glyphsmith_core::export::{OutputExport, export_all, resource_folder};
use glyphsmith_core::project_file::ProjectFormat;
use glyphsmith_core::sbf::{ExportOutput, Project, ReferenceScreen};
use glyphsmith_core::screen_scale::{reference_screen, scale_for_screen};
use glyphsmith_core::target::ExportTarget;

use crate::atlas::BuiltFont;
use crate::color_field;
use crate::command_line_tool;
use crate::document::{Document, path_in_format};
use crate::font_names::FontNames;
use crate::font_panel::FontPanel;
use crate::glyph_panel::GlyphPanel;
use crate::menu::{Command, Menu};
use crate::preview::{CanvasSettings, DevicePreview};
use crate::theme;

/// The height of the macOS title bar, which the toolbar sits under in the same colour.
const TITLE_BAR_HEIGHT: f32 = if cfg!(target_os = "macos") { 28.0 } else { 0.0 };
const TOOLBAR_HEIGHT: f32 = 44.0;
/// Space kept around the device when it is fitted to the window.
const CANVAS_PADDING: f32 = 32.0;
/// Enough characters of a project to show off the font when it is opened.
const PREVIEW_TEXT_LENGTH: usize = 8;

enum Status {
    Info(String),
    Warning(String),
    Error(String),
}

/// What the inspector on the right shows, like the tabs of an inspector in Xcode.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum InspectorTab {
    Font,
    Glyph,
    Text,
}

impl InspectorTab {
    const ALL: [Self; 3] = [Self::Font, Self::Glyph, Self::Text];

    fn label(self) -> &'static str {
        match self {
            Self::Font => "Font",
            Self::Glyph => "Glyph",
            Self::Text => "Text",
        }
    }
}

/// The project as built for a screen, or as it is when it doesn't scale.
fn project_for_screen<'a>(
    project: &'a Project,
    screen: Option<&ReferenceScreen>,
) -> Cow<'a, Project> {
    match screen {
        Some(screen) => Cow::Owned(scale_for_screen(project, screen)),
        None => Cow::Borrowed(project),
    }
}

pub struct StudioApp {
    document: Document,
    built: Option<BuiltFont>,
    build_error: Option<String>,
    needs_rebuild: bool,
    /// A build running in the background, as large fonts take long enough to stutter typing.
    running_build: Option<Receiver<Result<BitmapFont, String>>>,
    /// The screen the current font was built for, so a new device size rebuilds it.
    built_for_screen: Option<ReferenceScreen>,
    font_names: FontNames,
    preview: DevicePreview,
    font_panel: FontPanel,
    glyph_panel: GlyphPanel,
    status: Option<Status>,
    shown_title: String,
    menu: Menu,
    inspector_tab: InspectorTab,
    appearance: ThemePreference,
}

impl StudioApp {
    pub fn new(
        context: &egui::Context,
        project_path: Option<PathBuf>,
        device_source: DeviceSource,
        canvas: CanvasSettings,
        appearance: ThemePreference,
    ) -> Self {
        theme::install(context);
        context.set_theme(appearance);
        let mut app = Self {
            document: Document::new(),
            built: None,
            build_error: None,
            needs_rebuild: true,
            running_build: None,
            built_for_screen: None,
            font_names: FontNames::default(),
            preview: DevicePreview::new(device_source, canvas),
            font_panel: FontPanel::new(),
            glyph_panel: GlyphPanel::new(),
            status: None,
            shown_title: String::new(),
            menu: Menu::install(context),
            inspector_tab: InspectorTab::Font,
            appearance,
        };
        app.menu.show_appearance(appearance);

        match project_path {
            Some(path) => app.open_path(&path),
            None => app.show_project_preview(),
        }

        app
    }

    /// Shows the texts and background saved with the project, starting with a line of its
    /// characters when it has no texts.
    fn show_project_preview(&mut self) {
        let project = &mut self.document.project;

        if project.preview_texts.is_empty() {
            let text: String = project.characters().take(PREVIEW_TEXT_LENGTH).collect();
            self.preview.reset_layers(&text);
        } else {
            self.preview.load_texts(&project.preview_texts);
        }

        self.preview
            .load_background(project.preview_background.as_ref());
        // A starting text isn't an edit, so the project isn't marked as changed.
        self.preview.save_to_project(project);
    }

    fn open_path(&mut self, path: &Path) {
        match Document::open(path) {
            Ok(document) => {
                self.document = document;
                self.needs_rebuild = true;
                self.glyph_panel = GlyphPanel::new();

                let opened = format!("Opened {}", path.display());
                self.status = Some(Status::Info(opened.clone()));

                // The screen it was last previewed on, or else the one it was designed for.
                let project = &self.document.project;
                let screen = project
                    .preview_screen
                    .clone()
                    .or_else(|| reference_screen(project).cloned());

                if let Some(screen) = screen
                    && !self.preview.select_reference_screen(&screen)
                {
                    self.status = Some(Status::Warning(format!(
                        "{opened}. Its screen, {}, isn't in the device list, so a {} screen \
                         stands in. Install it with the Connect IQ SDK Manager or choose \
                         another device folder.",
                        screen.device,
                        screen.size_label()
                    )));
                }

                self.show_project_preview();
            }
            Err(error) => {
                self.status = Some(Status::Error(format!(
                    "Could not open {}: {error:#}",
                    path.display()
                )));
            }
        }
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
            self.document = Document::new();
            self.needs_rebuild = true;
            self.glyph_panel = GlyphPanel::new();
            self.show_project_preview();
        }
    }

    fn open(&mut self) {
        if self.may_discard_changes()
            && let Some(path) = rfd::FileDialog::new()
                .add_filter("snowb project", &["sbf", "toml"])
                .pick_file()
        {
            self.open_path(&path);
        }
    }

    fn save(&mut self) {
        match self.document.path.clone() {
            Some(path) => self.save_to(&path),
            None => self.save_as(ProjectFormat::Readable),
        }
    }

    /// Saves under a new name, as readable TOML unless the `.sbf` command was chosen.
    fn save_as(&mut self, format: ProjectFormat) {
        let dialog = rfd::FileDialog::new().set_file_name(self.document.file_name_for(format));
        // A `toml` filter would make macOS rename the file to its preferred `.cfg`.
        let dialog = match format {
            ProjectFormat::Binary => dialog.add_filter("snowb project", &["sbf"]),
            ProjectFormat::Readable => dialog,
        };

        if let Some(path) = dialog.save_file() {
            self.save_to(&path_in_format(path, format));
        }
    }

    fn save_to(&mut self, path: &Path) {
        self.status = Some(match self.document.save_as(path) {
            Ok(()) => Status::Info(format!("Saved {}", path.display())),
            Err(error) => Status::Error(format!("Could not save: {error:#}")),
        });
    }

    /// Exports to the project's saved outputs, or asks where to when it has none.
    fn export(&mut self) {
        let project = &self.document.project;
        let outputs = if project.export_outputs.is_empty() {
            let Some(path) = rfd::FileDialog::new()
                .add_filter("BMFont", &["fnt"])
                .set_file_name(format!("{}.fnt", self.document.export_stem()))
                .save_file()
            else {
                return;
            };

            vec![ExportOutput {
                path: path.with_extension("").to_string_lossy().into_owned(),
                font_id: String::new(),
            }]
        } else {
            project.export_outputs.clone()
        };

        // Built again here, as the preview's font may still be catching up with an edit.
        let screen = self.preview.reference_screen();
        let exported = BitmapFontBuilder::new(&project_for_screen(project, screen.as_ref()))
            .build()
            .map_err(|error| error.to_string())
            .and_then(|font| {
                export_all(&font, project, &outputs).map_err(|error| error.to_string())
            });

        self.status = Some(match exported {
            Ok(exports) => export_status(&exports),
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
        let project =
            project_for_screen(&self.document.project, self.built_for_screen.as_ref()).into_owned();
        let (sender, receiver) = channel();
        let context = ui.ctx().clone();

        thread::spawn(move || {
            let font = BitmapFontBuilder::new(&project)
                .build()
                .map_err(|error| error.to_string());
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
                    Some(built) => built.replace(font),
                    None => self.built = Some(BuiltFont::new(ui, font)),
                }

                self.build_error = None;
            }
            Err(error) => {
                self.built = None;
                self.build_error = Some(error);
            }
        }
    }

    fn run(&mut self, command: Command, ui: &Ui) {
        match command {
            Command::New => self.new_document(),
            Command::Open => self.open(),
            Command::Save => self.save(),
            Command::SaveAs => self.save_as(ProjectFormat::Readable),
            Command::SaveAsSnowb => self.save_as(ProjectFormat::Binary),
            Command::Export => self.export(),
            Command::ZoomIn => self.preview.zoom_in(),
            Command::ZoomOut => self.preview.zoom_out(),
            Command::ActualSize => self.preview.actual_size(),
            Command::ZoomToFit => self.preview.zoom_to_fit(),
            Command::Appearance(appearance) => self.set_appearance(ui, appearance),
            Command::InstallCommandLineTool => self.install_command_line_tool(),
            Command::Quit => ui.ctx().send_viewport_cmd(ViewportCommand::Close),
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

    /// The device picker on the left, and zoom and export on the right.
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

        let project = &self.document.project;
        let export_hint = format!(
            "Write the font for {} (⌘E)",
            ExportTarget::of(project).label()
        );
        // Saved outputs export straight away, without asking where.
        let export_label = if project.export_outputs.is_empty() {
            "Export…"
        } else {
            "Export"
        };
        // Both sides change the preview, one after the other.
        let preview = RefCell::new(&mut self.preview);
        let appearance = self.appearance;

        ui.add_space((TOOLBAR_HEIGHT - ui.spacing().interact_size.y) / 2.0);
        let (menu_command, export_clicked) = egui::Sides::new().show(
            ui,
            |ui| {
                let command = Menu::toolbar_button(ui, appearance);
                preview.borrow_mut().device_picker(ui);

                command
            },
            |ui| {
                let clicked = ui
                    .add(theme::primary_button(ui, export_label))
                    .on_hover_text(export_hint)
                    .clicked();
                ui.add_space(16.0);
                preview.borrow_mut().zoom_controls(ui);

                clicked
            },
        );

        menu_command.or(export_clicked.then_some(Command::Export))
    }

    fn navigator(&mut self, ui: &mut Ui) {
        theme::section(ui, "Screen", |ui| self.preview.screen_settings(ui));
        theme::section(ui, "Texts", |ui| {
            self.preview.text_list(ui, self.built.as_ref());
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

    /// The tabs and the settings of the chosen one, returning whether the project changed.
    fn inspector(&mut self, ui: &mut Ui) -> bool {
        let tabs = InspectorTab::ALL.map(|tab| (tab, tab.label()));
        theme::segmented(ui, &mut self.inspector_tab, &tabs);
        ui.add_space(4.0);

        self.font_names.refresh(&self.document.project);
        let font_names = &self.font_names;

        ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| match self.inspector_tab {
                InspectorTab::Font => {
                    let design_screen_installed = reference_screen(&self.document.project)
                        .is_none_or(|reference| self.preview.offers_screen(reference));

                    self.font_panel.ui(
                        ui,
                        &mut self.document.project,
                        self.document.path.as_deref(),
                        font_names,
                        self.preview.reference_screen().as_ref(),
                        design_screen_installed,
                        self.preview.screen_sizes(),
                    )
                }
                InspectorTab::Glyph => self.glyph_panel.inspector(
                    ui,
                    &mut self.document.project,
                    font_names.names(),
                    self.built.as_ref(),
                ),
                InspectorTab::Text => {
                    self.preview.text_inspector(ui, self.built.as_ref());

                    false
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
            &self.font_panel.error,
            &self.preview.error,
        ];

        let small = |text: &str| RichText::new(text).small();

        for error in errors.into_iter().flatten() {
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

/// Says what an export wrote, warning when another size lost characters or settings.
fn export_status(exports: &[OutputExport]) -> Status {
    let messages: Vec<String> = exports.iter().map(output_summary).collect();
    let message = format!("Exported {}", messages.join("; "));
    let mut warned: Vec<String> = exports
        .iter()
        .flat_map(|output| &output.screens)
        .filter(|screen| !screen.warnings.is_empty())
        .map(|screen| screen.screen.size_label())
        .collect();
    warned.dedup();

    if warned.is_empty() {
        Status::Info(message)
    } else {
        Status::Warning(format!("{message}, with warnings at {}", warned.join(", ")))
    }
}

/// What one output wrote, like `time.fnt and time.png, and the same for resources-round-260x260`.
fn output_summary(output: &OutputExport) -> String {
    let written: Vec<String> = output
        .export
        .written
        .iter()
        .map(|path| path.display().to_string())
        .collect();
    let mut message = written.join(" and ");

    if let Some(summary) = output.export.fonts_xml_summary() {
        let _ = write!(message, ", {summary}");
    }

    if !output.screens.is_empty() {
        let folders: Vec<String> = output
            .screens
            .iter()
            .map(|screen| resource_folder(&screen.screen))
            .collect();
        let _ = write!(message, ", and the same for {}", folders.join(", "));
    }

    message
}

/// Where the chosen device source is remembered between launches.
pub const DEVICE_SOURCE_KEY: &str = "device_source";
pub const CANVAS_KEY: &str = "canvas";
pub const APPEARANCE_KEY: &str = "appearance";

impl eframe::App for StudioApp {
    fn save(&mut self, storage: &mut dyn eframe::Storage) {
        eframe::set_value(storage, DEVICE_SOURCE_KEY, self.preview.source());
        eframe::set_value(storage, CANVAS_KEY, self.preview.canvas_settings());
        eframe::set_value(storage, APPEARANCE_KEY, &self.appearance);
    }

    fn ui(&mut self, ui: &mut Ui, _frame: &mut eframe::Frame) {
        for command in self.menu.take_commands(ui) {
            self.run(command, ui);
        }

        self.finish_build(ui);

        if self.needs_rebuild || self.preview.reference_screen() != self.built_for_screen {
            self.start_build(ui);
        }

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

        let mut project_changed = egui::Panel::right("inspector")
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
                ScrollArea::both()
                    .id_salt("preview")
                    .auto_shrink([false, false])
                    .show(ui, |ui| self.preview.canvas(ui, self.built.as_ref()));
            });

        // Picking something shows its settings, like selecting a layer in a design app.
        if self.glyph_panel.selected != glyph_before && self.glyph_panel.selected.is_some() {
            self.inspector_tab = InspectorTab::Glyph;
            ui.ctx().request_repaint();
        }

        if self.preview.selected_layer() != layer_before && self.preview.selected_layer().is_some()
        {
            self.inspector_tab = InspectorTab::Text;
            ui.ctx().request_repaint();
        }

        if let Some(target) = self.preview.take_picked_target()
            && ExportTarget::of(&self.document.project) != target
        {
            target.set_on(&mut self.document.project);
            project_changed = true;
        }

        // Texts and the background are saved with the project, but changing them needs no rebuild.
        if !self.preview.matches_project(&self.document.project) {
            self.preview.save_to_project(&mut self.document.project);
            self.document.has_unsaved_changes = true;
        }

        if project_changed {
            self.document.has_unsaved_changes = true;
            self.needs_rebuild = true;
            ui.ctx().request_repaint();
        }

        color_field::update(ui.ctx());
    }
}
