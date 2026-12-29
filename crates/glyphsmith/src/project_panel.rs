//! The Project Settings window: what the project sets for every font. What they're built
//! for, where they go, the screen presets they pick and the defaults under them.

use std::path::Path;

use eframe::egui::{self, ComboBox, Context, ScrollArea, Ui};
use glyphsmith_core::device::DeviceCatalog;
use glyphsmith_core::font_set::{FontSet, ScreenPreset, SetFont, font_key};
use glyphsmith_core::paths::relative_path;
use glyphsmith_core::sbf::Project;
use glyphsmith_core::target::ExportTarget;

use crate::document::{Document, ProjectEdit};
use crate::font_names::FontNames;
use crate::font_panel::{FontContext, FontEdit, FontPanel};
use crate::screen_menu::{ScreenChoice, screen_menu};
use crate::theme;

const WINDOW_WIDTH: f32 = 560.0;
const TABLE_ROW_HEIGHT: f32 = 28.0;
const SIZES_LIST_HEIGHT: f32 = 220.0;
const SIZES_COLUMN_GAP: f32 = 16.0;
const TABLE_HEADING_HEIGHT: f32 = 20.0;
const TABLE_PADDING: f32 = 8.0;
/// How the preset table shares its width: name, design screen, other sizes and fonts.
const TABLE_COLUMN_SHARES: [f32; 4] = [0.18, 0.27, 0.25, 0.30];
/// The share of the studio's height the window opens at.
const WINDOW_HEIGHT_SHARE: f32 = 0.85;

/// What the settings window changed.
pub enum SettingsChange {
    File(Vec<ProjectEdit>),
    /// Settings of `[defaults]`, as the edited defaults have them.
    Defaults(Vec<FontEdit>, Box<Project>),
}

/// The panes of the settings window.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum SettingsPane {
    #[default]
    General,
    Presets,
    Defaults,
}

impl SettingsPane {
    const ALL: [Self; 3] = [Self::General, Self::Presets, Self::Defaults];

    fn label(self) -> &'static str {
        match self {
            Self::General => "General",
            Self::Presets => "Screen Presets",
            Self::Defaults => "Defaults",
        }
    }

    /// Picks a pane by name, for showing one in a screenshot.
    pub fn named(name: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|pane| pane.label().replace(' ', "").eq_ignore_ascii_case(name))
    }
}

#[derive(Default)]
pub struct ProjectSettings {
    pub open: bool,
    pub pane: SettingsPane,
    /// Every screen size among the devices, which presets pick from.
    screens: Vec<ScreenChoice>,
    selected_preset: Option<String>,
    defaults_panel: FontPanel,
    defaults_names: FontNames,
    /// The defaults as a font, made again when the project's edit count moves on.
    defaults: Option<(u64, Result<SetFont, String>)>,
}

impl ProjectSettings {
    /// Shows the window when it's open, returning what was changed.
    ///
    /// `edits` counts the project's changes, `folder` is where it's saved and `screen` the
    /// previewed screen, which a new preset is designed for.
    pub fn show(
        &mut self,
        context: &Context,
        document: &mut Document,
        edits: u64,
        screen: &str,
        catalog: &DeviceCatalog,
    ) -> Option<SettingsChange> {
        if !self.open {
            return None;
        }

        self.screens = ScreenChoice::all(catalog);

        if self.defaults.as_ref().map(|(made_at, _)| *made_at) != Some(edits) {
            let defaults = document
                .file
                .defaults_font()
                .map_err(|error| error.to_string());
            self.defaults = Some((edits, defaults));
        }

        let mut open = self.open;
        let folder = document.path.as_deref().and_then(Path::parent);
        let target = ExportTarget::of(&document.project);
        let set = document.file.set();
        let mut change = None;

        let height = context.content_rect().height() * WINDOW_HEIGHT_SHARE;

        egui::Window::new("Project Settings")
            .open(&mut open)
            .collapsible(false)
            .resizable(true)
            .default_size([WINDOW_WIDTH, height])
            .show(context, |ui| {
                let panes = SettingsPane::ALL.map(|pane| (pane, pane.label()));
                theme::segmented(ui, &mut self.pane, &panes);
                ui.add_space(8.0);
                ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        change = self.contents(ui, set, folder, target, screen);
                    });
            });

        self.open = open;

        change
    }

    fn contents(
        &mut self,
        ui: &mut Ui,
        set: &FontSet,
        folder: Option<&Path>,
        target: ExportTarget,
        screen: &str,
    ) -> Option<SettingsChange> {
        let mut edits = Vec::new();
        let defaults = match self.pane {
            SettingsPane::General => {
                general(ui, set, folder, target, &mut edits);

                None
            }
            SettingsPane::Presets => {
                self.presets(ui, set, screen, &mut edits);

                None
            }
            SettingsPane::Defaults => self.defaults(ui, set, &mut edits),
        };

        if !edits.is_empty() {
            return Some(SettingsChange::File(edits));
        }

        defaults
    }

    fn presets(&mut self, ui: &mut Ui, set: &FontSet, screen: &str, edits: &mut Vec<ProjectEdit>) {
        theme::caption(
            ui,
            "A preset is the screen a font is designed for, and the other screens it's scaled \
             to. Each font picks one in its Export tab.",
        );

        if self
            .selected_preset
            .as_ref()
            .is_none_or(|name| !set.screen_presets.contains_key(name))
        {
            self.selected_preset = set.screen_presets.keys().next().cloned();
        }

        self.preset_table(ui, set);
        ui.add_space(4.0);

        if ui
            .button("Add Preset")
            .on_hover_text("A preset designed for the previewed screen")
            .clicked()
        {
            edits.push(ProjectEdit::AddPreset(screen.to_owned()));
        }

        let Some(name) = self.selected_preset.clone() else {
            return;
        };
        let Some(preset) = set.screen_presets.get(&name) else {
            return;
        };

        ui.add_space(8.0);
        egui::Frame::group(ui.style()).show(ui, |ui| {
            ui.set_width(ui.available_width());
            self.preset_editor(ui, set, &name, preset, edits);
        });
    }

    /// Every preset as a row across the window, selected by clicking anywhere on it.
    fn preset_table(&mut self, ui: &mut Ui, set: &FontSet) {
        let width = ui.available_width();
        let secondary = theme::secondary_text_color(ui);
        let columns = |ui: &mut Ui, row: egui::Rect, cells: [egui::WidgetText; 4]| {
            let mut left = row.left() + TABLE_PADDING;

            for (cell, share) in cells.into_iter().zip(TABLE_COLUMN_SHARES) {
                let cell_width = (row.width() - 2.0 * TABLE_PADDING) * share;
                let rect = egui::Rect::from_min_size(
                    egui::pos2(left, row.top()),
                    egui::vec2(cell_width - TABLE_PADDING, row.height()),
                );
                ui.scope_builder(
                    egui::UiBuilder::new()
                        .max_rect(rect)
                        .layout(egui::Layout::left_to_right(egui::Align::Center)),
                    |ui| ui.add(egui::Label::new(cell).truncate().selectable(false)),
                );
                left += cell_width;
            }
        };

        let (heading_row, _) = ui.allocate_exact_size(
            egui::vec2(width, TABLE_HEADING_HEIGHT),
            egui::Sense::hover(),
        );
        columns(
            ui,
            heading_row,
            ["Preset", "Designed for", "Scaled to", "Used by"]
                .map(|heading| egui::RichText::new(heading).small().color(secondary).into()),
        );

        for (name, preset) in &set.screen_presets {
            let selected = self.selected_preset.as_ref() == Some(name);
            let (row, response) =
                ui.allocate_exact_size(egui::vec2(width, TABLE_ROW_HEIGHT), egui::Sense::click());
            let visuals = ui.visuals();
            let fill = if selected {
                Some(visuals.selection.bg_fill)
            } else if response.hovered() {
                Some(visuals.widgets.hovered.weak_bg_fill)
            } else {
                None
            };

            if let Some(fill) = fill {
                ui.painter().rect_filled(row, 6.0, fill);
            }

            let users: Vec<&str> = set
                .fonts
                .iter()
                .filter(|font| font.screens_preset() == Some(name))
                .map(|font| font.name.as_str())
                .collect();
            let text = |text: String| -> egui::WidgetText {
                if selected {
                    egui::RichText::new(text)
                        .color(ui.visuals().selection.stroke.color)
                        .into()
                } else {
                    text.into()
                }
            };
            columns(
                ui,
                row,
                [
                    text(name.clone()),
                    text(preset.design.clone().unwrap_or_else(|| "—".to_owned())),
                    text(sizes_summary(preset)),
                    text(if users.is_empty() {
                        "—".to_owned()
                    } else {
                        users.join(", ")
                    }),
                ],
            );

            if response.clicked() {
                self.selected_preset = Some(name.clone());
            }
        }
    }

    fn preset_editor(
        &mut self,
        ui: &mut Ui,
        set: &FontSet,
        name: &str,
        preset: &ScreenPreset,
        edits: &mut Vec<ProjectEdit>,
    ) {
        let width = |ui: &Ui| ui.available_width();

        if let Some(new_name) = theme::property_row(ui, "Name", |ui| {
            theme::committed_text(ui, ("preset name", name), name, "large", width(ui))
        }) {
            self.selected_preset = Some(font_key(&new_name));
            edits.push(ProjectEdit::RenamePreset(name.to_owned(), new_name));
        }

        let mut chosen = preset.design.clone().unwrap_or_default();

        if let Some(Some(picked)) = theme::property_row(ui, "Designed for", |ui| {
            screen_menu(
                ui,
                ("preset design", name),
                preset.design.as_deref(),
                &self.screens,
                None,
            )
        }) {
            edits.push(value(
                &["screens", name, "design"],
                Some(toml::Value::String(picked.clone())),
            ));
            chosen = picked;
        }

        theme::caption(ui, "Pixel sizes in fonts using it are for this screen.");

        theme::property_row(ui, "Other sizes", |ui| {
            ui.label(
                egui::RichText::new(format!("{} picked", preset.sizes.len()))
                    .color(theme::secondary_text_color(ui)),
            );
        });

        // Sizes named another way, like by device id, are kept and listed first.
        let unknown: Vec<&String> = preset
            .sizes
            .iter()
            .filter(|size| !self.screens.iter().any(|screen| &screen.name == *size))
            .collect();
        let mut toggled: Option<(String, bool)> = None;

        egui::Frame::group(ui.style()).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ScrollArea::vertical()
                .id_salt(("preset size list", name))
                .max_height(SIZES_LIST_HEIGHT)
                .auto_shrink([false, true])
                .show(ui, |ui| {
                    // Equal halves, leaving room for the scroll bar along the right edge.
                    let column_width = (ui.available_width() - SIZES_COLUMN_GAP) / 2.0
                        - ui.spacing().scroll.allocated_width();

                    egui::Grid::new(("preset size grid", name))
                        .num_columns(2)
                        .spacing([SIZES_COLUMN_GAP, 2.0])
                        .min_col_width(column_width)
                        .max_col_width(column_width)
                        .show(ui, |ui| {
                            let entries = unknown
                                .iter()
                                .map(|size| ((*size).clone(), (*size).clone(), String::new()))
                                .chain(
                                    self.screens
                                        .iter()
                                        .filter(|screen| screen.name != chosen)
                                        .map(|screen| {
                                            (
                                                screen.name.clone(),
                                                screen.label(),
                                                screen.devices_hint(),
                                            )
                                        }),
                                );

                            for (index, (size, label, hint)) in entries.enumerate() {
                                let mut picked = preset.sizes.contains(&size);
                                let response = ui.checkbox(&mut picked, label);
                                let response = if hint.is_empty() {
                                    response
                                } else {
                                    response.on_hover_text(hint)
                                };

                                if response.changed() {
                                    toggled = Some((size, picked));
                                }

                                if index % 2 == 1 {
                                    ui.end_row();
                                }
                            }
                        });
                });
        });

        if let Some((size, picked)) = toggled {
            let mut sizes: Vec<&str> = preset
                .sizes
                .iter()
                .map(String::as_str)
                .filter(|kept| *kept != size)
                .collect();

            if picked {
                sizes.push(&size);
            }

            // Kept in the order of the list, so the file reads by shape and size.
            let order = |size: &str| {
                self.screens
                    .iter()
                    .position(|screen| screen.name == size)
                    .unwrap_or(0)
            };
            sizes.sort_by_key(|size| order(size));
            edits.push(value(&["screens", name, "sizes"], list(sizes.into_iter())));
        }

        theme::caption(
            ui,
            "The screens fonts using it are scaled to, each into its own resource folder. \
             Hover a screen to see its devices.",
        );

        let others: Vec<&String> = set
            .screen_presets
            .keys()
            .filter(|other| *other != name)
            .collect();

        for (index, other) in others.iter().enumerate() {
            let mut included = preset.include.contains(other);
            let label = if index == 0 { "Also include" } else { "" };
            let toggled = theme::property_row(ui, label, |ui| {
                ui.checkbox(&mut included, other.as_str())
                    .on_hover_text("Scale to its screens as well")
                    .changed()
            });

            if toggled {
                let include = others
                    .iter()
                    .filter(|preset_name| {
                        if *preset_name == other {
                            included
                        } else {
                            preset.include.contains(preset_name)
                        }
                    })
                    .map(|preset_name| preset_name.as_str());
                edits.push(value(&["screens", name, "include"], list(include)));
            }
        }

        let mut fallback = preset.fallback;
        let toggled = theme::property_row(ui, "", |ui| {
            ui.checkbox(&mut fallback, "Design size is the fallback")
                .on_hover_text(
                    "Writes the design size into the output folder, which watches without a \
                     folder of their own load. Otherwise it goes in its screen's own folder.",
                )
                .changed()
        });

        if toggled {
            let fallback = (!fallback).then_some(toml::Value::Boolean(false));
            edits.push(value(&["screens", name, "fallback"], fallback));
        }

        let users: Vec<&str> = set
            .fonts
            .iter()
            .filter(|font| font.screens_preset() == Some(name))
            .map(|font| font.name.as_str())
            .collect();
        theme::caption(
            ui,
            if users.is_empty() {
                "No font uses it yet.".to_owned()
            } else {
                format!("Used by {}.", users.join(", "))
            },
        );

        if ui.button("Remove Preset").clicked() {
            edits.push(ProjectEdit::RemovePreset(name.to_owned()));
        }
    }

    fn defaults(
        &mut self,
        ui: &mut Ui,
        set: &FontSet,
        edits: &mut Vec<ProjectEdit>,
    ) -> Option<SettingsChange> {
        theme::caption(
            ui,
            "Every font takes these unless it sets its own, or a font it extends does. A dot \
             marks what the defaults set. Right-click a setting to remove it.",
        );

        let current = set
            .defaults
            .get("screens")
            .and_then(toml::Value::as_str)
            .map(str::to_owned);
        let mut chosen = current.clone();

        theme::property_row(ui, "Screens", |ui| {
            ComboBox::from_id_salt("default screens")
                .icon(theme::popup_chevrons)
                .selected_text(chosen.as_deref().unwrap_or("None"))
                .width(ui.available_width())
                .show_ui(ui, |ui| {
                    ui.selectable_value(&mut chosen, None, "None");

                    for preset in set.screen_presets.keys() {
                        ui.selectable_value(&mut chosen, Some(preset.clone()), preset);
                    }
                });
        });

        if chosen != current {
            edits.push(value(
                &["defaults", "screens"],
                chosen.map(toml::Value::String),
            ));
        }

        let defaults = match self.defaults.as_ref().map(|(_, defaults)| defaults) {
            Some(Ok(defaults)) => defaults,
            Some(Err(error)) => {
                theme::caption(ui, format!("The defaults can't be shown: {error}"));

                return None;
            }
            None => return None,
        };
        let mut edited = defaults.project.clone();
        self.defaults_names.refresh(&edited);
        let context = FontContext {
            set,
            font: defaults,
            font_names: &self.defaults_names,
            screen: None,
            screens: &self.screens,
            editing_defaults: true,
        };
        let changed = self.defaults_panel.ui(ui, &mut edited, &context);

        (!changed.is_empty()).then(|| SettingsChange::Defaults(changed, Box::new(edited)))
    }
}

fn general(
    ui: &mut Ui,
    set: &FontSet,
    folder: Option<&Path>,
    target: ExportTarget,
    edits: &mut Vec<ProjectEdit>,
) {
    let mut chosen = target;

    theme::property_row(ui, "Format", |ui| {
        ComboBox::from_id_salt("project target")
            .icon(theme::popup_chevrons)
            .selected_text(chosen.label())
            .width(ui.available_width())
            .show_ui(ui, |ui| {
                for target in ExportTarget::ALL {
                    ui.selectable_value(&mut chosen, target, target.label());
                }
            });
    });

    if chosen != target {
        edits.push(ProjectEdit::Target(chosen));
    }

    let typed = theme::property_row(ui, "Output folder", |ui| {
        // The button goes first, as its width depends on the system's font. A row wider than
        // the window would widen the window again on every frame.
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let button = ui
                .add(egui::Button::new("Choose…").min_size(egui::vec2(CHOOSE_BUTTON_WIDTH, 22.0)));
            let picked = button.clicked().then(|| pick_folder(folder)).flatten();
            let width = ui.available_width();
            let typed =
                theme::committed_text(ui, "output folder", &set.output, "resources/fonts", width);

            picked.or(typed)
        })
        .inner
    });

    if let Some(output) = typed.map(|typed| typed.trim().to_owned())
        && !output.is_empty()
    {
        edits.push(value(&["output"], Some(toml::Value::String(output))));
    }

    theme::caption(
        ui,
        "Every font is built for this format, into the output folder, relative to the \
         project file. Other screen sizes go in folders beside it.",
    );
}

const CHOOSE_BUTTON_WIDTH: f32 = 72.0;

/// Asks for a folder, given back relative to the project's when it can be.
fn pick_folder(folder: Option<&Path>) -> Option<String> {
    let mut dialog = rfd::FileDialog::new();

    if let Some(folder) = folder {
        dialog = dialog.set_directory(folder);
    }

    let picked = dialog.pick_folder()?;
    let shown = folder
        .and_then(|folder| relative_path(&picked, folder))
        .unwrap_or(picked);

    Some(shown.to_string_lossy().replace('\\', "/"))
}

/// The other sizes a preset scales to, like `4 sizes`, with the presets it includes.
fn sizes_summary(preset: &ScreenPreset) -> String {
    let sizes = match preset.sizes.len() {
        0 => None,
        1 => Some("1 size".to_owned()),
        count => Some(format!("{count} sizes")),
    };
    let included = (!preset.include.is_empty()).then(|| preset.include.join(", "));

    match (sizes, included) {
        (Some(sizes), Some(included)) => format!("{sizes}, {included}"),
        (Some(only), None) | (None, Some(only)) => only,
        (None, None) => "No other sizes".to_owned(),
    }
}

fn value(path: &[&str], value: Option<toml::Value>) -> ProjectEdit {
    ProjectEdit::Value(path.iter().map(|key| (*key).to_owned()).collect(), value)
}

/// A list of names, or `None` when it's empty, so the key is left out.
fn list<'a>(names: impl Iterator<Item = &'a str>) -> Option<toml::Value> {
    let names: Vec<toml::Value> = names
        .map(|name| toml::Value::String(name.to_owned()))
        .collect();

    (!names.is_empty()).then_some(toml::Value::Array(names))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn summarises_the_sizes_a_preset_scales_to() {
        let preset = ScreenPreset {
            sizes: vec!["round-260x260".to_owned(), "fr965".to_owned()],
            include: vec!["small".to_owned()],
            ..ScreenPreset::default()
        };

        assert_eq!(sizes_summary(&preset), "2 sizes, small");
        assert_eq!(sizes_summary(&ScreenPreset::default()), "No other sizes");

        let including = ScreenPreset {
            include: vec!["large".to_owned(), "small".to_owned()],
            ..ScreenPreset::default()
        };

        assert_eq!(sizes_summary(&including), "large, small");
        assert_eq!(list(std::iter::empty()), None);
        assert_eq!(
            list(["a", "b"].into_iter()),
            Some(toml::Value::Array(vec![
                toml::Value::String("a".to_owned()),
                toml::Value::String("b".to_owned()),
            ]))
        );
    }

    /// The window's size on each of the first frames it shows `pane`.
    fn window_sizes(pane: SettingsPane) -> Vec<egui::Vec2> {
        const FACE: &str = "output = \"fonts\"\n\n[screens.watch]\ndesign = \"round-454x454\"\n\n\
                            [fonts.time]\nscreens = \"watch\"\ntext = \"0123\"\nsize = 80\n";
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("face.toml");
        std::fs::write(&path, FACE).unwrap();
        let catalog = DeviceCatalog::generic();
        let mut document = Document::open(&path, &catalog).unwrap();
        let mut settings = ProjectSettings {
            open: true,
            pane,
            ..ProjectSettings::default()
        };
        let context = Context::default();
        theme::install(&context);

        (0..60)
            .map(|frame| {
                let input = egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(1440.0, 900.0),
                    )),
                    time: Some(f64::from(frame) / 60.0),
                    ..egui::RawInput::default()
                };
                let mut output = context.run_ui(input, |ui| {
                    settings.show(ui.ctx(), &mut document, 0, "round-454x454", &catalog);
                });
                output.textures_delta.clear();

                context
                    .memory(|memory| memory.area_rect(egui::Id::unique(Some("Project Settings"))))
                    .unwrap()
                    .size()
            })
            .collect()
    }

    #[test]
    fn keeps_the_window_its_size_while_open() {
        for pane in SettingsPane::ALL {
            let sizes = window_sizes(pane);

            assert!(
                sizes.iter().all(|size| *size == sizes[0]),
                "{pane:?} resized the window: {sizes:?}"
            );
        }
    }
}
