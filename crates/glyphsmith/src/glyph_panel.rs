//! Picking a glyph and adjusting it, including drawing it from another font.

use egui::{ComboBox, DragValue, Ui};
use glyphsmith_core::render::font_file_name;
use glyphsmith_core::sbf::{GlyphSource, Metric, Project};

use crate::atlas::BuiltFont;
use crate::text_input::{describe_character, parse_character};

const DEFAULT_SOURCE_SCALE: f32 = 1.0;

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

    /// Shows the glyph picker and editor, returning whether the project changed.
    pub fn ui(&mut self, ui: &mut Ui, project: &mut Project, built: Option<&BuiltFont>) -> bool {
        ui.heading("Glyphs");
        self.picker(ui, project);

        let Some(letter) = self
            .selected
            .filter(|letter| project.text.contains(*letter))
        else {
            ui.label("Select a glyph to adjust it.");

            return false;
        };

        ui.separator();
        ui.strong(format!("Glyph {}", describe_character(letter)));

        if let Some(glyph) = built.and_then(|built| built.font.glyph(letter)) {
            ui.label(format!(
                "{} × {} px, advance {}, offset {}, {}",
                glyph.width, glyph.height, glyph.x_advance, glyph.x_offset, glyph.y_offset
            ));
        }

        let font_names: Vec<String> = project
            .style
            .as_ref()
            .and_then(|style| style.font.as_ref())
            .map(|font| {
                font.fonts
                    .iter()
                    .map(|resource| font_file_name(&resource.font))
                    .collect()
            })
            .unwrap_or_default();
        let glyph = project.glyphs.entry(letter.to_string()).or_default();
        let mut changed = Self::metrics(ui, glyph.adjust_metric.get_or_insert_default());
        changed |= self.source(ui, letter, &mut glyph.source, &font_names);

        changed
    }

    fn picker(&mut self, ui: &mut Ui, project: &Project) {
        let mut letters: Vec<char> = Vec::new();

        for letter in project.text.chars().filter(|letter| !letter.is_control()) {
            if !letters.contains(&letter) {
                letters.push(letter);
            }
        }

        ui.horizontal_wrapped(|ui| {
            for letter in letters {
                let patched = project
                    .glyphs
                    .get(&letter.to_string())
                    .is_some_and(|glyph| glyph.source.is_some());
                let label = if patched {
                    format!("{}*", describe_character(letter))
                } else {
                    describe_character(letter)
                };

                if ui
                    .selectable_label(self.selected == Some(letter), label)
                    .on_hover_text(if patched {
                        "Drawn from another font"
                    } else {
                        ""
                    })
                    .clicked()
                {
                    self.selected = Some(letter);
                }
            }
        });
    }

    fn metrics(ui: &mut Ui, metric: &mut Metric) -> bool {
        let mut changed = false;

        egui::Grid::new("glyph-metrics")
            .num_columns(2)
            .spacing([8.0, 6.0])
            .show(ui, |ui| {
                ui.label("Move right");
                changed |= ui
                    .add(DragValue::new(&mut metric.x_offset).suffix(" px"))
                    .changed();
                ui.end_row();
                ui.label("Move down");
                changed |= ui
                    .add(DragValue::new(&mut metric.y_offset).suffix(" px"))
                    .changed();
                ui.end_row();
                ui.label("Extra advance");
                changed |= ui
                    .add(DragValue::new(&mut metric.x_advance).suffix(" px"))
                    .on_hover_text("Space added after the glyph")
                    .changed();
                ui.end_row();
            });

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
                .map(describe_character)
                .unwrap_or_default();
            self.source_text_glyph = Some(letter);
        }

        egui::Grid::new("glyph-source")
            .num_columns(2)
            .spacing([8.0, 6.0])
            .show(ui, |ui| {
                ui.label("Font");
                let selected_name = font_names
                    .get(source.font_index as usize)
                    .cloned()
                    .unwrap_or_else(|| "Missing font".to_owned());
                ComboBox::from_id_salt("source-font")
                    .selected_text(selected_name)
                    .show_ui(ui, |ui| {
                        for (index, name) in font_names.iter().enumerate() {
                            changed |= ui
                                .selectable_value(
                                    &mut source.font_index,
                                    index as i32,
                                    format!("{index}. {name}"),
                                )
                                .changed();
                        }
                    });
                ui.end_row();

                ui.label("Character");
                let response = ui
                    .add(egui::TextEdit::singleline(&mut self.source_text).desired_width(80.0))
                    .on_hover_text("A character, or a code point like U+F004 for icon fonts");

                if response.changed()
                    && let Some(character) = parse_character(&self.source_text)
                {
                    source.letter = character.to_string();
                    changed = true;
                }

                ui.end_row();

                ui.label("Scale");
                let mut scale = if source.scale == 0.0 {
                    DEFAULT_SOURCE_SCALE
                } else {
                    source.scale
                };

                if ui
                    .add(DragValue::new(&mut scale).range(0.05..=4.0).speed(0.01))
                    .changed()
                {
                    source.scale = scale;
                    changed = true;
                }

                ui.end_row();
            });

        changed
    }
}
