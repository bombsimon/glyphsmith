//! The studio window: font settings, device preview and glyphs side by side.

use std::path::PathBuf;

use egui::{
    Color32, Key, KeyboardShortcut, Modifiers, ScrollArea, Ui, Vec2, ViewportCommand, vec2,
};
use glyphsmith_core::bmfont::BitmapFontBuilder;
use glyphsmith_core::device::DeviceSource;
use glyphsmith_core::fonts_xml::Change;
use glyphsmith_core::sbf::ReferenceScreen;
use glyphsmith_core::screen_scale::{reference_screen, scale_for_screen};
use glyphsmith_core::target::ExportTarget;

use crate::atlas::BuiltFont;
use crate::document::{Document, export_font};
use crate::font_panel::FontPanel;
use crate::glyph_panel::GlyphPanel;
use crate::preview::DevicePreview;

const SAVE_SHORTCUT: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::S);
const OPEN_SHORTCUT: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::O);
const EXPORT_SHORTCUT: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::E);
/// Room kept below the preview for the list of text layers.
const LAYER_LIST_HEIGHT: f32 = 140.0;
const SCROLL_BAR_ALLOWANCE: f32 = 12.0;
/// Enough characters of a project to show off the font when it is opened.
const PREVIEW_TEXT_LENGTH: usize = 8;

enum Status {
    Info(String),
    Error(String),
}

pub struct StudioApp {
    document: Document,
    built: Option<BuiltFont>,
    build_error: Option<String>,
    needs_rebuild: bool,
    /// The screen the current font was built for, so a new device size rebuilds it.
    built_for_screen: Option<ReferenceScreen>,
    preview: DevicePreview,
    font_panel: FontPanel,
    glyph_panel: GlyphPanel,
    status: Option<Status>,
    shown_title: String,
}

impl StudioApp {
    pub fn new(project_path: Option<PathBuf>, device_source: DeviceSource) -> Self {
        let mut app = Self {
            document: Document::new(),
            built: None,
            build_error: None,
            needs_rebuild: true,
            built_for_screen: None,
            preview: DevicePreview::new(device_source),
            font_panel: FontPanel::new(),
            glyph_panel: GlyphPanel::new(),
            status: None,
            shown_title: String::new(),
        };

        match project_path {
            Some(path) => app.open_path(path),
            None => app.reset_preview_text(),
        }

        app
    }

    fn reset_preview_text(&mut self) {
        let text: String = self
            .document
            .project
            .text
            .chars()
            .filter(|letter| !letter.is_control())
            .take(PREVIEW_TEXT_LENGTH)
            .collect();
        self.preview.reset_layers(&text);
    }

    fn open_path(&mut self, path: PathBuf) {
        match Document::open(&path) {
            Ok(document) => {
                self.document = document;
                self.needs_rebuild = true;
                self.glyph_panel = GlyphPanel::new();

                if let Some(reference) = reference_screen(&self.document.project) {
                    self.preview.select_reference_screen(&reference.clone());
                }

                self.reset_preview_text();
                self.status = Some(Status::Info(format!("Opened {}", path.display())));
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
            self.reset_preview_text();
        }
    }

    fn open(&mut self) {
        if self.may_discard_changes()
            && let Some(path) = rfd::FileDialog::new()
                .add_filter("snowb project", &["sbf", "toml"])
                .pick_file()
        {
            self.open_path(path);
        }
    }

    fn save(&mut self) {
        match self.document.path.clone() {
            Some(path) => self.save_to(path),
            None => self.save_as(),
        }
    }

    fn save_as(&mut self) {
        if let Some(path) = rfd::FileDialog::new()
            .add_filter("snowb project", &["sbf"])
            .add_filter("Readable snowb project", &["toml"])
            .set_file_name(format!("{}.sbf", self.document.export_stem()))
            .save_file()
        {
            self.save_to(path);
        }
    }

    fn save_to(&mut self, path: PathBuf) {
        self.status = Some(match self.document.save_as(&path) {
            Ok(()) => Status::Info(format!("Saved {}", path.display())),
            Err(error) => Status::Error(format!("Could not save: {error:#}")),
        });
    }

    fn export(&mut self) {
        let Some(built) = &self.built else {
            self.status = Some(Status::Error("Nothing to export yet".to_owned()));

            return;
        };

        let Some(path) = rfd::FileDialog::new()
            .add_filter("BMFont", &["fnt"])
            .set_file_name(format!("{}.fnt", self.document.export_stem()))
            .save_file()
        else {
            return;
        };

        self.status = Some(
            match export_font(&built.font, &self.document.project.text, &path) {
                Ok(export) => {
                    let fonts_xml = match export.fonts_xml {
                        Some((Change::Added, id)) => format!(", and added {id} to fonts.xml"),
                        Some((Change::Updated, id)) => format!(", and updated {id} in fonts.xml"),
                        Some((Change::Unchanged, _)) | None => String::new(),
                    };

                    let written: Vec<String> = export
                        .written
                        .iter()
                        .map(|path| path.display().to_string())
                        .collect();

                    Status::Info(format!("Exported {}{fonts_xml}", written.join(" and ")))
                }
                Err(error) => Status::Error(format!("Could not export: {error:#}")),
            },
        );
    }

    fn rebuild(&mut self, ui: &Ui) {
        self.needs_rebuild = false;
        self.built_for_screen = self.preview.reference_screen();
        let project = match &self.built_for_screen {
            Some(screen) => scale_for_screen(&self.document.project, screen),
            None => self.document.project.clone(),
        };

        match BitmapFontBuilder::new(&project).build() {
            Ok(font) => {
                self.built = Some(BuiltFont::new(ui, font));
                self.build_error = None;
            }
            Err(error) => {
                self.built = None;
                self.build_error = Some(error.to_string());
            }
        }
    }

    fn handle_shortcuts(&mut self, ui: &Ui) {
        let (save, open, export) = ui.input_mut(|input| {
            (
                input.consume_shortcut(&SAVE_SHORTCUT),
                input.consume_shortcut(&OPEN_SHORTCUT),
                input.consume_shortcut(&EXPORT_SHORTCUT),
            )
        });

        if save {
            self.save();
        }

        if open {
            self.open();
        }

        if export {
            self.export();
        }
    }

    fn update_title(&mut self, ui: &Ui) {
        let title = format!("{} — Glyphsmith", self.document.title());

        if title != self.shown_title {
            ui.ctx()
                .send_viewport_cmd(ViewportCommand::Title(title.clone()));
            self.shown_title = title;
        }
    }

    fn toolbar(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            if ui.button("New").clicked() {
                self.new_document();
            }

            if ui.button("Open…").on_hover_text("⌘O").clicked() {
                self.open();
            }

            if ui.button("Save").on_hover_text("⌘S").clicked() {
                self.save();
            }

            if ui.button("Save as…").clicked() {
                self.save_as();
            }

            ui.separator();

            if ui
                .button("Export .fnt + .png…")
                .on_hover_text("⌘E")
                .clicked()
            {
                self.export();
            }

            ui.separator();
            ui.label(self.document.title());
        });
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

        for error in errors.into_iter().flatten() {
            ui.colored_label(ui.visuals().error_fg_color, error);
        }

        for warning in warnings {
            ui.colored_label(ui.visuals().warn_fg_color, warning);
        }

        match &self.status {
            Some(Status::Info(message)) => {
                ui.label(message);
            }
            Some(Status::Error(message)) => {
                ui.colored_label(ui.visuals().error_fg_color, message);
            }
            None => {
                ui.colored_label(Color32::GRAY, "Ready");
            }
        }
    }
}

/// Where the chosen device source is remembered between launches.
pub const DEVICE_SOURCE_KEY: &str = "device_source";

impl eframe::App for StudioApp {
    fn save(&mut self, storage: &mut dyn eframe::Storage) {
        eframe::set_value(storage, DEVICE_SOURCE_KEY, self.preview.source());
    }

    fn ui(&mut self, ui: &mut Ui, _frame: &mut eframe::Frame) {
        self.handle_shortcuts(ui);

        if self.needs_rebuild || self.preview.reference_screen() != self.built_for_screen {
            self.rebuild(ui);
        }

        self.update_title(ui);

        egui::Panel::top("toolbar").show(ui, |ui| self.toolbar(ui));
        egui::Panel::bottom("status").show(ui, |ui| self.status_bar(ui));

        let mut project_changed = false;

        egui::Panel::left("font")
            .default_size(280.0)
            .show(ui, |ui| {
                ScrollArea::vertical().show(ui, |ui| {
                    project_changed |= self.font_panel.ui(
                        ui,
                        &mut self.document.project,
                        self.preview.reference_screen().as_ref(),
                    );
                });
            });

        egui::Panel::right("glyphs")
            .default_size(300.0)
            .show(ui, |ui| {
                ScrollArea::vertical().show(ui, |ui| {
                    ui.heading("Page");

                    if let Some(built) = &self.built {
                        built.page_view(ui, &mut self.glyph_panel.selected);
                    }

                    ui.separator();
                    project_changed |=
                        self.glyph_panel
                            .ui(ui, &mut self.document.project, self.built.as_ref());
                });
            });

        egui::CentralPanel::default().show(ui, |ui| {
            self.preview.toolbar(ui);
            ui.separator();
            let preview_size = ui.available_size() - vec2(0.0, LAYER_LIST_HEIGHT);
            // Scroll bars would otherwise appear at exactly the fitted size.
            self.preview
                .fit_zoom(ui, preview_size - Vec2::splat(SCROLL_BAR_ALLOWANCE));
            ScrollArea::both()
                .id_salt("preview")
                .max_height(preview_size.y)
                .show(ui, |ui| self.preview.canvas(ui, self.built.as_ref()));
            ui.separator();
            ScrollArea::vertical()
                .id_salt("layers")
                .show(ui, |ui| self.preview.layer_list(ui, self.built.as_ref()));
        });

        if let Some(target) = self.preview.take_picked_target()
            && ExportTarget::of(&self.document.project) != target
        {
            target.set_on(&mut self.document.project);
            project_changed = true;
        }

        if project_changed {
            self.document.has_unsaved_changes = true;
            self.needs_rebuild = true;
            ui.ctx().request_repaint();
        }
    }
}
