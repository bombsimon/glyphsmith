//! Picking a screen size from those of the devices, named as the project file writes it.

use eframe::egui::{ComboBox, Ui};
use glyphsmith_core::device::DeviceCatalog;
use glyphsmith_core::font_set::snowb::screen_name;

use crate::theme;

/// Tall enough to show a good part of an SDK's screens without scrolling.
const MENU_HEIGHT: f32 = 320.0;

/// A screen size to pick, and the devices that have it.
pub struct ScreenChoice {
    pub name: String,
    devices: Vec<String>,
}

impl ScreenChoice {
    /// Every screen size among `catalog`'s devices, by shape and then size.
    pub fn all(catalog: &DeviceCatalog) -> Vec<Self> {
        catalog
            .screen_sizes()
            .into_iter()
            .map(|size| Self {
                name: screen_name(&size.screen),
                devices: size.devices,
            })
            .collect()
    }

    pub fn label(&self) -> String {
        match self.devices.len() {
            0 => self.name.clone(),
            1 => format!("{}  ·  1 device", self.name),
            count => format!("{}  ·  {count} devices", self.name),
        }
    }

    pub fn devices_hint(&self) -> String {
        if self.devices.is_empty() {
            "A plain screen of this size".to_owned()
        } else {
            self.devices.join(", ")
        }
    }
}

/// A dropdown of `screens`, returning the screen picked when it changes.
///
/// With `unset`, its first item picks no screen of its own, shown under that name.
pub fn screen_menu(
    ui: &mut Ui,
    id_salt: impl std::hash::Hash + std::fmt::Debug,
    current: Option<&str>,
    screens: &[ScreenChoice],
    unset: Option<&str>,
) -> Option<Option<String>> {
    let mut chosen = current.map(str::to_owned);
    let selected = match (&chosen, unset) {
        (Some(name), _) => name.clone(),
        (None, Some(unset)) => unset.to_owned(),
        (None, None) => String::new(),
    };

    ComboBox::from_id_salt(id_salt)
        .icon(theme::popup_chevrons)
        .selected_text(selected)
        .width(ui.available_width())
        .height(MENU_HEIGHT)
        .show_ui(ui, |ui| {
            if let Some(unset) = unset {
                ui.selectable_value(&mut chosen, None, unset);
                ui.separator();
            }

            // A device id, or a screen this SDK doesn't have, stays pickable.
            if let Some(current) = current
                && !screens.iter().any(|screen| screen.name == current)
            {
                ui.selectable_value(&mut chosen, Some(current.to_owned()), current);
            }

            for screen in screens {
                ui.selectable_value(&mut chosen, Some(screen.name.clone()), screen.label())
                    .on_hover_text(screen.devices_hint());
            }
        });

    (chosen.as_deref() != current).then_some(chosen)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_each_generic_size_once_and_counts_devices() {
        let screens = ScreenChoice::all(&DeviceCatalog::generic());
        let names: Vec<&str> = screens.iter().map(|screen| screen.name.as_str()).collect();

        assert!(names.contains(&"round-454x454"));
        assert_eq!(
            names.len(),
            names
                .iter()
                .collect::<std::collections::BTreeSet<_>>()
                .len()
        );

        let shared = ScreenChoice {
            name: "round-240x240".to_owned(),
            devices: vec!["fēnix 6S".to_owned(), "vívoactive 4S".to_owned()],
        };

        assert_eq!(shared.label(), "round-240x240  ·  2 devices");
        assert_eq!(shared.devices_hint(), "fēnix 6S, vívoactive 4S");
        assert_eq!(screens[0].label(), screens[0].name);
    }
}
