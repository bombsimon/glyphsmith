//! A searchable list of the fonts installed on this system.

use std::sync::mpsc::{Receiver, channel};
use std::thread;

use egui::{Popup, PopupCloseBehavior, ScrollArea, Ui};
use glyphsmith_core::installed_fonts::{InstalledFace, installed_faces};

use crate::text_input::matches_search;

const ROW_HEIGHT: f32 = 22.0;
const POPUP_WIDTH: f32 = 360.0;
const LIST_HEIGHT: f32 = 360.0;

enum FontList {
    NotLoaded,
    Loading(Receiver<Vec<InstalledFace>>),
    Loaded(Vec<InstalledFace>),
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
                    let _ = sender.send(installed_faces());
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

        let matches: Vec<&InstalledFace> = faces
            .iter()
            .filter(|face| Self::matches(face, &self.search))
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

    /// Every word of the search has to appear in the font's name.
    fn matches(face: &InstalledFace, search: &str) -> bool {
        matches_search(
            &format!("{} {}", face.display_name(), face.post_script_name),
            search,
        )
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;

    #[test]
    fn matches_every_search_word_in_any_order() {
        // Build machines without fonts have nothing to check.
        let Some(face) = installed_faces().into_iter().next() else {
            return;
        };

        let family_word = face
            .family
            .split_whitespace()
            .next()
            .unwrap()
            .to_uppercase();
        let style_word = face.style.split_whitespace().next().unwrap().to_owned();

        assert!(InstalledFontPicker::matches(&face, ""));
        assert!(InstalledFontPicker::matches(
            &face,
            &format!("{style_word} {family_word}")
        ));
        assert!(!InstalledFontPicker::matches(&face, "no-such-font-name"));
        assert_ne!(face.path, PathBuf::new());
    }
}
