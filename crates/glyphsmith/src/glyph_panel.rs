//! Picking a glyph and adjusting it, including drawing it from another font.

use eframe::egui::{self, ComboBox, DragValue, Ui, Vec2, vec2};
use glyphsmith_core::character;
use glyphsmith_core::sbf::{GlyphSource, Metric, Project};

use crate::atlas::{BuiltFont, GLYPH_TILE_SIZE};
use crate::theme;

const DEFAULT_SOURCE_SCALE: f32 = 1.0;
/// Quarter turns clockwise, the only ones that keep pixel edges straight.
const ROTATIONS: [(i32, &str); 4] = [(0, "0°"), (90, "90°"), (180, "180°"), (270, "270°")];

pub struct GlyphPanel {
    pub selected: Option<char>,
    /// What is typed as the source character, kept apart so partial input like `U+F0` survives.
    source_text: String,
    source_text_glyph: Option<char>,
}

impl GlyphPanel {
    pub fn new() -> Self {
        Self {
            selected: None,
            source_text: String::new(),
            source_text_glyph: None,
        }
    }

    /// The selected glyph's position and source, returning whether the project changed.
    pub fn inspector(
        &mut self,
        ui: &mut Ui,
        project: &mut Project,
        font_names: &[String],
        built: Option<&BuiltFont>,
    ) -> bool {
        let Some(letter) = self
            .selected
            .filter(|letter| project.text.contains(*letter))
        else {
            theme::placeholder(ui, "Select a glyph in the sidebar or on the page.");

            return false;
        };

        let glyph = project.glyph_mut(letter);
        let mut changed = false;

        theme::section(
            ui,
            &format!("Glyph {}", character::describe(letter)),
            |ui| {
                if let Some(built) = built {
                    ui.horizontal(|ui| {
                        built.glyph_tile(ui, letter, false, glyph.source.is_some());

                        if let Some(glyph) = built.font.glyph(letter) {
                            theme::caption(
                                ui,
                                format!(
                                    "{} × {} px\nAdvance {}, offset {}, {}",
                                    glyph.width,
                                    glyph.height,
                                    glyph.x_advance,
                                    glyph.x_offset,
                                    glyph.y_offset
                                ),
                            );
                        }
                    });
                }
            },
        );

        theme::section(ui, "Adjust", |ui| {
            changed |= Self::metrics(ui, glyph.adjust_metric.get_or_insert_default());
        });

        theme::section(ui, "Source", |ui| {
            changed |= self.source(ui, letter, &mut glyph.source, font_names);
        });

        changed
    }

    /// Every glyph of the font as a tile, for picking one.
    pub fn grid(&mut self, ui: &mut Ui, project: &Project, built: Option<&BuiltFont>) {
        if project.characters().next().is_none() {
            theme::caption(ui, "Add characters to see their glyphs.");

            return;
        }

        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(4.0, 4.0);

            for letter in project.characters() {
                let patched = project
                    .glyph(letter)
                    .is_some_and(|glyph| glyph.source.is_some());
                let selected = self.selected == Some(letter);
                let response = match built {
                    Some(built) => built.glyph_tile(ui, letter, selected, patched),
                    None => ui.add(
                        egui::Button::selectable(selected, character::describe(letter))
                            .min_size(Vec2::splat(GLYPH_TILE_SIZE)),
                    ),
                };

                if response.clicked() {
                    self.selected = Some(letter);
                }
            }
        });
    }

    fn metrics(ui: &mut Ui, metric: &mut Metric) -> bool {
        let unlimited = i32::MIN..=i32::MAX;
        let mut changed = false;

        changed |= theme::pixel_field(
            ui,
            "Move right",
            &mut metric.x_offset,
            unlimited.clone(),
            "Moves the glyph right, or left when negative",
        );
        changed |= theme::pixel_field(
            ui,
            "Move down",
            &mut metric.y_offset,
            unlimited.clone(),
            "Moves the glyph down, or up when negative",
        );
        changed |= theme::pixel_field(
            ui,
            "Extra advance",
            &mut metric.x_advance,
            unlimited,
            "Space added after the glyph",
        );

        changed
    }

    fn source(
        &mut self,
        ui: &mut Ui,
        letter: char,
        source: &mut Option<GlyphSource>,
        font_names: &[String],
    ) -> bool {
        let mut changed = false;
        let mut patched = source.is_some();

        if ui
            .checkbox(&mut patched, "Draw from another font")
            .on_hover_text("Replace this glyph with one from any font in the project, like an icon")
            .changed()
        {
            *source = patched.then(|| GlyphSource {
                font_index: font_names.len().saturating_sub(1) as i32,
                letter: letter.to_string(),
                scale: DEFAULT_SOURCE_SCALE,
                ..Default::default()
            });
            self.source_text_glyph = None;
            changed = true;
        }

        let Some(source) = source else {
            return changed;
        };

        if self.source_text_glyph != Some(letter) {
            self.source_text = source
                .letter
                .chars()
                .next()
                .map(character::describe)
                .unwrap_or_default();
            self.source_text_glyph = Some(letter);
        }

        theme::property_row(ui, "Font", |ui| {
            let selected_name = usize::try_from(source.font_index)
                .ok()
                .and_then(|index| font_names.get(index))
                .map_or("Missing font", String::as_str);
            ComboBox::from_id_salt("source-font")
                .selected_text(selected_name)
                .width(ui.available_width())
                .truncate()
                .show_ui(ui, |ui| {
                    for (index, name) in font_names.iter().enumerate() {
                        changed |= ui
                            .selectable_value(&mut source.font_index, index as i32, name)
                            .changed();
                    }
                });
        });

        theme::property_row(ui, "Character", |ui| {
            let response = ui
                .add(egui::TextEdit::singleline(&mut self.source_text).desired_width(96.0))
                .on_hover_text("A character, or a code point like U+F004 for icon fonts");

            if response.changed()
                && let Some(letter) = character::parse(&self.source_text)
            {
                source.letter = letter.to_string();
                changed = true;
            }
        });

        theme::property_row(ui, "Scale", |ui| {
            let mut scale = if source.scale == 0.0 {
                DEFAULT_SOURCE_SCALE
            } else {
                source.scale
            };

            if ui
                .add(DragValue::new(&mut scale).range(0.05..=4.0).speed(0.01))
                .on_hover_text("Relative to the font size")
                .changed()
            {
                source.scale = scale;
                changed = true;
            }
        });

        theme::property_row(ui, "Mirror", |ui| {
            changed |= ui
                .toggle_value(&mut source.flip_horizontal, "Left–Right")
                .on_hover_text("Mirror the glyph left to right")
                .changed();
            changed |= ui
                .toggle_value(&mut source.flip_vertical, "Top–Bottom")
                .on_hover_text("Mirror the glyph top to bottom")
                .changed();
        });

        theme::property_row(ui, "Rotate", |ui| {
            changed |= theme::segmented(ui, &mut source.rotation, &ROTATIONS);
        });

        changed
    }
}
