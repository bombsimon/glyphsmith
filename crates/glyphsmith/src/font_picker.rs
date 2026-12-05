//! A searchable list of the fonts installed on this system.

use std::sync::mpsc::{Receiver, channel};
use std::thread;

use eframe::egui::{self, Popup, PopupCloseBehavior, ScrollArea, Ui};
use glyphsmith_core::installed_fonts::{InstalledFace, installed_faces, reload_system_fonts};

use crate::text_input::SearchKey;

const ROW_HEIGHT: f32 = 22.0;
const POPUP_WIDTH: f32 = 360.0;
const LIST_HEIGHT: f32 = 360.0;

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
    /// The installed fonts, `None` until the first scan finishes.
    faces: Option<Vec<SearchableFace>>,
    /// A scan running in the background, and whether it's a reload that may find new fonts.
    scan: Option<(Receiver<Vec<SearchableFace>>, bool)>,
    search: String,
    /// Asked for by the user, picked up the next time the picker shows.
    reload_requested: bool,
    /// Set when a reload finished, until the panel has looked for missing fonts.
    reloaded: bool,
}

impl InstalledFontPicker {
    pub fn new() -> Self {
        Self {
            faces: None,
            scan: None,
            search: String::new(),
            reload_requested: false,
            reloaded: false,
        }
    }

    /// Scans the installed fonts again, for fonts installed while the app was open.
    pub fn request_reload(&mut self) {
        self.reload_requested = true;
    }

    pub fn is_loading(&self) -> bool {
        self.faces.is_none() || self.scan.is_some() || self.reload_requested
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
        if let Some((receiver, reload)) = &self.scan {
            if let Ok(faces) = receiver.try_recv() {
                self.reloaded = *reload;
                self.faces = Some(faces);
                self.scan = None;
            }

            return;
        }

        if self.faces.is_none() || self.reload_requested {
            self.start_scan(ui, self.faces.is_some());
        }
    }

    /// Scans in the background, showing the fonts found before until it's done.
    fn start_scan(&mut self, ui: &Ui, reload: bool) {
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

        self.scan = Some((receiver, reload));
        self.reload_requested = false;
    }

    /// The search field and matching fonts. Enter picks the first match.
    fn contents(&mut self, ui: &mut Ui) -> Option<InstalledFace> {
        let Some(faces) = &self.faces else {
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
                if self.scan.is_some() {
                    ui.spinner();
                } else if ui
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
            // A fixed size, since a popup sized from a frame with fewer rows stays small.
            .auto_shrink(false)
            .show_rows(ui, ROW_HEIGHT, matches.len(), |ui, rows| {
                for face in &matches[rows] {
                    let row = egui::Button::selectable(false, face.display_name())
                        .truncate()
                        .min_size(egui::vec2(ui.available_width(), 0.0));

                    if ui
                        .add(row)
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
