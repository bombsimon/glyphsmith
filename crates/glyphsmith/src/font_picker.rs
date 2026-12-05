//! A searchable list of the fonts installed on this system.

use std::sync::mpsc::{Receiver, channel};
use std::thread;

use eframe::egui::{self, Popup, PopupCloseBehavior, ScrollArea, Ui};
use glyphsmith_core::installed_fonts::{InstalledFace, installed_faces};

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
}

impl InstalledFontPicker {
    pub fn new() -> Self {
        Self {
            fonts: FontList::NotLoaded,
            search: String::new(),
        }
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
            FontList::NotLoaded => {
                let (sender, receiver) = channel();
                let context = ui.ctx().clone();
                // Scanning every font folder takes long enough to freeze the window.
                thread::spawn(move || {
                    let faces = installed_faces()
                        .into_iter()
                        .map(SearchableFace::new)
                        .collect();
                    let _ = sender.send(faces);
                    context.request_repaint();
                });
                self.fonts = FontList::Loading(receiver);
            }
            FontList::Loading(receiver) => {
                if let Ok(faces) = receiver.try_recv() {
                    self.fonts = FontList::Loaded(faces);
                }
            }
            FontList::Loaded(_) => {}
        }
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
        ui.label(format!("{} of {} fonts", matches.len(), faces.len()));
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
