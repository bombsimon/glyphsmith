//! A searchable list of the fonts installed on this system.

use std::sync::mpsc::{Receiver, channel};
use std::thread;

use eframe::egui::{self, Popup, PopupCloseBehavior, ScrollArea, Ui};
use glyphsmith_core::installed_fonts::{InstalledFace, installed_faces, reload_system_fonts};

use crate::text_input::SearchKey;

const ROW_HEIGHT: f32 = 22.0;
const POPUP_WIDTH: f32 = 360.0;
const LIST_HEIGHT: f32 = 360.0;

enum FontList {
    NotLoaded,
    Loading(Receiver<Vec<SearchableFace>>),
    Loaded(Vec<SearchableFace>),
}

/// An installed face with its names folded once for searching.
struct SearchableFace {
    face: InstalledFace,
    key: SearchKey,
}

impl SearchableFace {
    fn new(face: InstalledFace) -> Self {
        let key = SearchKey::new(&format!(
            "{} {}",
            face.display_name(),
            face.post_script_name
        ));

        Self { face, key }
    }
}

pub struct InstalledFontPicker {
    fonts: FontList,
    search: String,
    /// Asked for by the user, picked up the next time the picker shows.
    reload_requested: bool,
    /// Whether the list being loaded is a reload, which may have new fonts.
    reloading: bool,
    /// Set when a reload finished, until the panel has looked for missing fonts.
    reloaded: bool,
}

impl InstalledFontPicker {
    pub fn new() -> Self {
        Self {
            fonts: FontList::NotLoaded,
            search: String::new(),
            reload_requested: false,
            reloading: false,
            reloaded: false,
        }
    }

    /// Scans the installed fonts again, for fonts installed while the app was open.
    pub fn request_reload(&mut self) {
        self.reload_requested = true;
    }

    pub fn is_loading(&self) -> bool {
        matches!(self.fonts, FontList::NotLoaded | FontList::Loading(_)) || self.reload_requested
    }

    /// Whether a reload finished since this was last asked, so missing fonts may be found.
    pub fn take_reloaded(&mut self) -> bool {
        std::mem::take(&mut self.reloaded)
    }

    /// A button that opens a searchable list of installed fonts, returning the one picked.
    pub fn button(&mut self, ui: &mut Ui) -> Option<InstalledFace> {
        // Loading starts as soon as the button shows, so the list is ready when opened.
        self.poll_loading(ui);
        let response = ui
            .button("Add Installed…")
            .on_hover_text("Pick from the fonts installed on this computer");

        Popup::from_toggle_button_response(&response)
            // Clicking the search field must not close the list.
            .close_behavior(PopupCloseBehavior::CloseOnClickOutside)
            .width(POPUP_WIDTH)
            .show(|ui| self.contents(ui))
            .and_then(|inner| inner.inner)
    }

    fn poll_loading(&mut self, ui: &Ui) {
        match &self.fonts {
            FontList::Loaded(_) if self.reload_requested => self.start_loading(ui, true),
            FontList::NotLoaded => self.start_loading(ui, false),
            FontList::Loading(receiver) => {
                if let Ok(faces) = receiver.try_recv() {
                    self.fonts = FontList::Loaded(faces);
                    self.reloaded = self.reloading;
                }
            }
            FontList::Loaded(_) => {}
        }
    }

    fn start_loading(&mut self, ui: &Ui, reload: bool) {
        let (sender, receiver) = channel();
        let context = ui.ctx().clone();

        // Scanning every font folder takes long enough to freeze the window.
        thread::spawn(move || {
            if reload {
                reload_system_fonts();
            }

            let faces = installed_faces()
                .into_iter()
                .map(SearchableFace::new)
                .collect();
            let _ = sender.send(faces);
            context.request_repaint();
        });

        self.fonts = FontList::Loading(receiver);
        self.reload_requested = false;
        self.reloading = reload;
    }

    /// The search field and matching fonts. Enter picks the first match.
    fn contents(&mut self, ui: &mut Ui) -> Option<InstalledFace> {
        let FontList::Loaded(faces) = &self.fonts else {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label("Finding installed fonts…");
            });

            return None;
        };

        let search = ui.add(
            egui::TextEdit::singleline(&mut self.search)
                .hint_text("Search, e.g. roboto bold")
                .desired_width(f32::INFINITY),
        );

        if ui.memory(|memory| memory.focused().is_none()) {
            search.request_focus();
        }

        let search_key = SearchKey::new(&self.search);
        let matches: Vec<&InstalledFace> = faces
            .iter()
            .filter(|searchable| searchable.key.matches(&search_key))
            .map(|searchable| &searchable.face)
            .collect();
        let enter_pressed =
            search.lost_focus() && ui.input(|input| input.key_pressed(egui::Key::Enter));
        let mut picked = matches
            .first()
            .filter(|_| enter_pressed)
            .map(|face| (*face).clone());
        ui.horizontal(|ui| {
            ui.label(format!("{} of {} fonts", matches.len(), faces.len()));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui
                    .small_button("Reload")
                    .on_hover_text("Look for fonts installed since Glyphsmith started")
                    .clicked()
                {
                    self.reload_requested = true;
                }
            });
        });
        ui.separator();

        ScrollArea::vertical()
            .max_height(LIST_HEIGHT)
            .auto_shrink([false, true])
            .show_rows(ui, ROW_HEIGHT, matches.len(), |ui, rows| {
                for face in &matches[rows] {
                    if ui
                        .selectable_label(false, face.display_name())
                        .on_hover_text(face.path.display().to_string())
                        .clicked()
                    {
                        picked = Some((*face).clone());
                    }
                }
            });

        if picked.is_some() {
            ui.close();
        }

        picked
    }
}
