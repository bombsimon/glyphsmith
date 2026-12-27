//! Picking a glyph and adjusting it, including drawing it from another font.

use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;

use eframe::egui::{self, ComboBox, DragValue, Ui, Vec2, vec2};
use glyphsmith_core::character;
use glyphsmith_core::font_set::{Origin, SetFont};
use glyphsmith_core::glyph_settings::GlyphSettings;
use glyphsmith_core::sbf::{GlyphSource, Metric, Project};
use glyphsmith_core::target::ExportTarget;

use crate::atlas::{BuiltFont, GLYPH_TILE_SIZE};
use crate::document::ProjectEdit;
use crate::theme;

const DEFAULT_SOURCE_SCALE: f32 = 1.0;
/// Quarter turns clockwise, the only ones that keep pixel edges straight.
const ROTATIONS: [(i32, &str); 4] = [(0, "0°"), (90, "90°"), (180, "180°"), (270, "270°")];

pub struct GlyphPanel {
    pub selected: Option<char>,
    /// What is typed as the source character, kept apart so partial input like `U+F0` survives.
    source_text: String,
    source_text_glyph: Option<char>,
    /// Settings copied from a glyph, to paste onto others.
    copied: Option<GlyphSettings>,
    /// The characters to give the selected glyph's settings.
    apply_letters: String,
    /// How the last apply went, cleared when another glyph is selected.
    apply_result: Option<(char, String)>,
    /// The character typed to kern the selected glyph against.
    kerning_next: String,
    /// Why the image last chosen can't draw the glyph, with the glyph it was chosen for.
    image_error: Option<(char, String)>,
}

impl GlyphPanel {
    pub fn new() -> Self {
        Self {
            selected: None,
            source_text: String::new(),
            source_text_glyph: None,
            copied: None,
            apply_letters: String::new(),
            apply_result: None,
            kerning_next: String::new(),
            image_error: None,
        }
    }

    /// Reads the source character again, after the project changed outside the panel.
    pub fn reload(&mut self) {
        self.source_text_glyph = None;
    }

    /// The selected glyph's position and source, returning whether the project changed.
    ///
    /// `font` tells which glyph group of the project file an edit goes into.
    ///
    /// Renaming the glyph group, or changing which characters it sets, goes to `file_edits`,
    /// and an image chosen to draw the glyph to `chosen_images`, for the file to name.
    #[allow(clippy::too_many_arguments)]
    pub fn inspector(
        &mut self,
        ui: &mut Ui,
        project: &mut Project,
        font: &SetFont,
        font_names: &[String],
        built: Option<&BuiltFont>,
        file_edits: &mut Vec<ProjectEdit>,
        chosen_images: &mut Vec<PathBuf>,
    ) -> bool {
        let Some(letter) = self
            .selected
            .filter(|letter| project.text.contains(*letter))
        else {
            theme::placeholder(ui, "Select a glyph in the sidebar or on the page.");

            return false;
        };

        let mut changed = self.copy_and_paste(ui, project, letter, built);
        theme::caption(ui, group_caption(font, letter));

        if let Some((group, _, _)) = font.glyph_group_of(letter) {
            theme::section(ui, "Glyph Group", |ui| {
                group_settings(ui, font, &group, file_edits);
            });
        }

        theme::section(ui, "Image", |ui| {
            changed |= self.image(ui, project, letter, chosen_images);
        });

        let glyph = project.glyph_mut(letter);

        theme::section(ui, "Adjust", |ui| {
            changed |= Self::metrics(ui, glyph.adjust_metric.get_or_insert_default());
        });

        theme::section(ui, "Source", |ui| {
            changed |= self.source(ui, letter, &mut glyph.source, font_names);
        });

        let kerned = ExportTarget::of(project) != ExportTarget::ConnectIq;
        let glyph = project.glyph_mut(letter);
        theme::section(ui, "Kerning", |ui| {
            changed |= self.kerning(ui, &mut glyph.kerning, kerned);
        });

        theme::section(ui, "Use for Other Glyphs", |ui| {
            changed |= self.apply_to_others(ui, project, letter);
        });

        changed
    }

    /// A PNG to draw the glyph from in place of its font, to choose or remove.
    fn image(
        &mut self,
        ui: &mut Ui,
        project: &mut Project,
        letter: char,
        chosen_images: &mut Vec<PathBuf>,
    ) -> bool {
        let mut changed = false;
        let size = project.glyph_image(letter).map(|image| {
            match tiny_skia::Pixmap::decode_png(&image.buffer) {
                Ok(image) => format!("{} × {} px", image.width(), image.height()),
                Err(_) => "Unreadable".to_owned(),
            }
        });

        theme::property_row(ui, "", |ui| {
            if ui
                .button("Choose…")
                .on_hover_text("Draw the glyph from a PNG instead of a font")
                .clicked()
                && let Some(path) = rfd::FileDialog::new()
                    .add_filter("PNG image", &["png"])
                    .pick_file()
            {
                match fs::read(&path) {
                    Ok(bytes) if tiny_skia::Pixmap::decode_png(&bytes).is_ok() => {
                        project.set_glyph_image(letter, Some(bytes));
                        chosen_images.push(path);
                        self.image_error = None;
                        changed = true;
                    }
                    Ok(_) => {
                        self.image_error =
                            Some((letter, format!("{} isn't a PNG image", path.display())));
                    }
                    Err(error) => {
                        self.image_error = Some((
                            letter,
                            format!("Could not read {}: {error}", path.display()),
                        ));
                    }
                }
            }

            if size.is_some() && ui.button("Remove").clicked() {
                project.set_glyph_image(letter, None);
                changed = true;
            }

            if let Some(size) = &size {
                ui.label(size);
            }
        });

        if let Some((_, error)) = self.image_error.as_ref().filter(|(at, _)| *at == letter) {
            theme::caption(ui, error);
        } else if size.is_some() {
            theme::caption(
                ui,
                "Drawn as the image is, its brightness the glyph's. Adjust and Kerning still apply.",
            );
        }

        changed
    }

    /// The glyph's preview, with buttons to copy its settings and paste copied ones onto it.
    fn copy_and_paste(
        &mut self,
        ui: &mut Ui,
        project: &mut Project,
        letter: char,
        built: Option<&BuiltFont>,
    ) -> bool {
        let mut changed = false;
        let patched = project
            .glyph(letter)
            .is_some_and(|glyph| glyph.source.is_some());

        theme::section(
            ui,
            &format!("Glyph {}", character::describe(letter)),
            |ui| {
                if let Some(built) = built {
                    ui.horizontal(|ui| {
                        built.glyph_tile(ui, letter, false, patched);

                        if let Some(glyph) = built.font.glyph(letter) {
                            theme::caption(
                                ui,
                                format!(
                                    "{} × {} px\nAdvance {}, offset {}, {}",
                                    glyph.width,
                                    glyph.height,
                                    built.font.advance_in_pixels(glyph),
                                    glyph.x_offset,
                                    glyph.y_offset
                                ),
                            );
                        }
                    });
                }

                ui.horizontal(|ui| {
                    if ui
                        .button("Copy Settings")
                        .on_hover_text("Copy this glyph's adjustments and source")
                        .clicked()
                    {
                        self.copied = Some(GlyphSettings::of(project, letter));
                    }

                    let copied = self
                        .copied
                        .as_ref()
                        .filter(|copied| copied.letter != letter);
                    let hover = copied.map_or_else(
                        || "Copy another glyph's settings first".to_owned(),
                        |copied| {
                            format!(
                                "Use the settings copied from {}",
                                character::describe(copied.letter)
                            )
                        },
                    );

                    if ui
                        .add_enabled(copied.is_some(), egui::Button::new("Paste Settings"))
                        .on_hover_text(hover)
                        .on_disabled_hover_text("Copy another glyph's settings first")
                        .clicked()
                        && let Some(copied) = copied
                    {
                        changed = copied.apply_to(project, letter);
                        // The character field shows the pasted source.
                        self.source_text_glyph = None;
                    }
                });
            },
        );

        changed
    }

    /// Gives every character typed the selected glyph's settings at once.
    fn apply_to_others(&mut self, ui: &mut Ui, project: &mut Project, letter: char) -> bool {
        let mut changed = false;

        ui.horizontal(|ui| {
            let field = theme::text_field(
                ui,
                egui::TextEdit::singleline(&mut self.apply_letters)
                    .hint_text("Characters, e.g. !@#$%")
                    .desired_width(ui.available_width() - 64.0),
            );
            let entered =
                field.lost_focus() && ui.input(|input| input.key_pressed(egui::Key::Enter));

            if (ui
                .add_enabled(!self.apply_letters.is_empty(), egui::Button::new("Apply"))
                .clicked()
                || entered)
                && !self.apply_letters.is_empty()
            {
                let settings = GlyphSettings::of(project, letter);
                let count = settings.apply_to_all(project, &self.apply_letters);
                let message = match count {
                    0 => "Those glyphs already match, or aren't in the font".to_owned(),
                    1 => "Changed 1 glyph".to_owned(),
                    count => format!("Changed {count} glyphs"),
                };
                self.apply_result = Some((letter, message));
                changed = count > 0;
            }
        });

        match &self.apply_result {
            Some((applied_from, message)) if *applied_from == letter => {
                theme::caption(ui, message.as_str());
            }
            _ => theme::caption(
                ui,
                "Copies the adjustments and source. A glyph drawn from another font as \
                 itself makes each draw itself, an icon is copied as it is.",
            ),
        }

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

    /// Pairs starting with the selected glyph, added to the font's own kerning.
    fn kerning(&mut self, ui: &mut Ui, kerning: &mut BTreeMap<String, i32>, kerned: bool) -> bool {
        let mut changed = false;
        let mut removed = None;

        for (next, amount) in kerning.iter_mut() {
            let label = next.chars().next().map_or_else(String::new, |next| {
                format!("Before {}", character::describe(next))
            });

            theme::property_row(ui, &label, |ui| {
                changed |= theme::pixel_input(
                    ui,
                    amount,
                    -100..=100,
                    "Moves the next character closer, or further when positive",
                );

                if ui
                    .add(theme::icon_button("−"))
                    .on_hover_text("Remove this pair")
                    .clicked()
                {
                    removed = Some(next.clone());
                }
            });
        }

        if let Some(next) = removed {
            kerning.remove(&next);
            changed = true;
        }

        ui.horizontal(|ui| {
            let field = theme::text_field(
                ui,
                egui::TextEdit::singleline(&mut self.kerning_next)
                    .hint_text("Next character, e.g. V or U+F004")
                    .desired_width(ui.available_width() - 64.0),
            );
            let entered =
                field.lost_focus() && ui.input(|input| input.key_pressed(egui::Key::Enter));
            let next = character::parse(&self.kerning_next);

            if (ui
                .add_enabled(next.is_some(), egui::Button::new("Add"))
                .clicked()
                || entered)
                && let Some(next) = next
            {
                kerning.entry(next.to_string()).or_insert(-1);
                self.kerning_next.clear();
                changed = true;
            }
        });

        theme::caption(
            ui,
            if kerned {
                "Added to the font's own kerning."
            } else {
                "Not written for Connect IQ, as watches may not apply kerning."
            },
        );

        changed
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
                .icon(theme::popup_chevrons)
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
            let response = theme::text_field(
                ui,
                egui::TextEdit::singleline(&mut self.source_text).desired_width(96.0),
            )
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

            if theme::number_field(ui, DragValue::new(&mut scale).range(0.05..=4.0).speed(0.01))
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

/// Which glyph group of the project file an edit to `letter` changes.
/// The name of the group a glyph is in, and the characters it sets.
fn group_settings(ui: &mut Ui, font: &SetFont, group: &str, file_edits: &mut Vec<ProjectEdit>) {
    if let Some(new_name) = theme::property_row(ui, "Name", |ui| {
        let width = ui.available_width();
        theme::committed_text(ui, ("glyph group", group), group, "icons", width)
    }) {
        file_edits.push(ProjectEdit::RenameGroup(group.to_owned(), new_name));
    }

    let characters = font
        .value(&["glyphs", group, "characters"])
        .and_then(toml::Value::as_str)
        .map_or_else(|| group.to_owned(), str::to_owned);

    if let Some(typed) = theme::property_row(ui, "Characters", |ui| {
        let width = ui.available_width();
        theme::committed_text(
            ui,
            ("glyph group characters", group),
            &characters,
            "#!@",
            width,
        )
    }) && !typed.is_empty()
    {
        file_edits.push(ProjectEdit::FontValue(
            vec![
                "glyphs".to_owned(),
                group.to_owned(),
                "characters".to_owned(),
            ],
            Some(toml::Value::String(typed)),
        ));
    }
}

fn group_caption(font: &SetFont, letter: char) -> String {
    let Some((group, count, origin)) = font.glyph_group_of(letter) else {
        return "Changes give this character a glyph group of its own.".to_owned();
    };
    let from = match origin {
        Origin::Own => String::new(),
        Origin::Font(name) => format!(", from fonts.{name}"),
        Origin::Defaults => ", from [defaults]".to_owned(),
        Origin::Unlisted => String::new(),
    };

    if count > 1 {
        format!("In the {group} group with {count} characters{from}. Changes apply to all of them.")
    } else {
        format!("In the {group} glyph group{from}.")
    }
}
