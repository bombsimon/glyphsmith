//! Font setup: font files, size, characters, colours, stroke and layout.

use std::fs;

use eframe::egui::{self, Align, ComboBox, DragValue, Layout, Slider, Ui};
use glyphsmith_core::bmfont::{SOLID_FILL, fit_line_to_characters};
use glyphsmith_core::font_file::extract_face;
use glyphsmith_core::font_set::{Origin, SetFont};
use glyphsmith_core::installed_fonts::{InstalledFace, InstalledFamily};
use glyphsmith_core::render::FontAxis;
use glyphsmith_core::sbf::{Fill, Font, FontResource, Project, ReferenceScreen};
use glyphsmith_core::screen_scale::reference_screen;

use crate::color_field;
use crate::font_names::FontNames;
use crate::font_picker::InstalledFontPicker;
use crate::text_input::{color_from_css, color_to_css};
use crate::theme;

/// snowb's stroke placements, in the order it numbers them.
const STROKE_MODES: [(i32, &str); 3] = [(0, "Outside"), (1, "Center"), (2, "Inside")];
const LIST_ROW_HEIGHT: f32 = 24.0;
const STYLE_MENU_WIDTH: f32 = 110.0;

/// A change to one of the font's settings, named by its key in the project file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FontEdit {
    /// The setting has the value the edited project shows.
    Set(&'static str),
    /// The font takes the setting from where it inherits it again.
    Reset(&'static str),
}

/// Where a font's settings come from, to show beside them.
struct Origins<'a> {
    font: &'a SetFont,
    edits: Vec<FontEdit>,
}

impl Origins<'_> {
    /// A row for the setting `key`, recording an edit when its controls report a change.
    fn row(
        &mut self,
        ui: &mut Ui,
        label: &str,
        key: &'static str,
        add: impl FnOnce(&mut Ui) -> bool,
    ) {
        let (own, origin) = self.describe(key);
        let (changed, reset) = theme::setting_row(ui, label, own, &origin, add);
        self.record(key, changed, reset);
    }

    /// Records an edit made outside a row, like a whole list.
    fn record(&mut self, key: &'static str, changed: bool, reset: bool) {
        if reset {
            self.edits.push(FontEdit::Reset(key));
        } else if changed {
            self.edits.push(FontEdit::Set(key));
        }
    }

    /// Whether the font sets `key` itself, and a sentence saying where the value comes from.
    fn describe(&self, key: &str) -> (bool, String) {
        match self.font.origin(&[key]) {
            Origin::Own => (
                true,
                "Set in this font. Right-click to reset it.".to_owned(),
            ),
            Origin::Font(name) => (false, format!("From fonts.{name}")),
            Origin::Defaults => (false, "From [defaults]".to_owned()),
            Origin::Unlisted => (false, "Glyphsmith's default".to_owned()),
        }
    }
}

enum FontAction {
    Add(FontResource),
    /// Another face of the same installed family.
    ChangeStyle(usize, InstalledFace),
    MakeMain(usize),
    Remove(usize),
}

pub struct FontPanel {
    pub error: Option<String>,
    picker: InstalledFontPicker,
}

impl FontPanel {
    pub fn new() -> Self {
        Self {
            error: None,
            picker: InstalledFontPicker::new(),
        }
    }

    /// Shows the settings of `font`, edited on `project`, returning which changed.
    ///
    /// `screen` is the previewed screen, which the size is shown for.
    pub fn ui(
        &mut self,
        ui: &mut Ui,
        project: &mut Project,
        font: &SetFont,
        font_names: &FontNames,
        screen: Option<&ReferenceScreen>,
    ) -> Vec<FontEdit> {
        let mut origins = Origins {
            font,
            edits: Vec::new(),
        };

        theme::section(ui, "Fonts", |ui| {
            let changed = self.font_files(ui, project, font_names.names());
            let (own, origin) = origins.describe("sources");
            let reset = own && theme::setting_label(ui, "Sources", own, &origin);
            origins.record("sources", changed, reset);
            Self::variations(ui, project, font_names.axes(), &mut origins);
        });
        theme::section(ui, "Size", |ui| {
            self.size(ui, project, screen, &mut origins)
        });
        theme::section(ui, "Included Characters", |ui| {
            let (own, origin) = origins.describe("text");
            let reset = theme::setting_label(ui, "Characters", own, &origin);
            let changed = Self::characters(ui, project);
            origins.record("text", changed, reset);
        });
        theme::section(ui, "Appearance", |ui| {
            Self::colors(ui, project, &mut origins)
        });
        theme::section(ui, "Page", |ui| Self::layout(ui, project, &mut origins));

        origins.edits
    }

    fn size(
        &mut self,
        ui: &mut Ui,
        project: &mut Project,
        screen: Option<&ReferenceScreen>,
        origins: &mut Origins,
    ) {
        if let Some(reference) = reference_screen(project) {
            let others = project.export_screens.len();
            let designed_for = match others {
                0 => describe_screen(reference),
                1 => format!("{}, and 1 other size", describe_screen(reference)),
                others => format!("{}, and {others} other sizes", describe_screen(reference)),
            };

            theme::property_row(ui, "Designed for", |ui| {
                ui.add(egui::Label::new(designed_for).truncate())
                    .on_hover_text("Pixel values are for this screen, from the font's screens");
            });
        }

        let font = project.font_mut();
        origins.row(ui, "Size", "size", |ui| Self::size_field(ui, font, screen));
        origins.row(ui, "Line height", "line_height", |ui| {
            ui.add(
                DragValue::new(&mut font.line_height)
                    .range(0.5..=4.0)
                    .speed(0.01),
            )
            .on_hover_text("A multiple of the font size")
            .changed()
        });

        if self.fit_line_button(ui, project) {
            origins.record("line_height", true, false);
            origins.record("y_offset", true, false);
        }

        let font = project.font_mut();
        origins.row(ui, "Sharpness", "sharpness", |ui| {
            ui.add(Slider::new(&mut font.sharp, 0..=100))
                .on_hover_text("Snaps outline points towards whole pixels")
                .changed()
        });
    }

    /// Trims the line to the exported characters, so centred text looks centred on the watch.
    fn fit_line_button(&mut self, ui: &mut Ui, project: &mut Project) -> bool {
        let clicked = theme::property_row(ui, "", |ui| {
            ui.button("Fit Line to Characters")
                .on_hover_text(
                    "Remove the space above and below the included characters, so text \
                     centred on the watch looks centred. Press again after adding characters.",
                )
                .clicked()
        });

        if !clicked {
            return false;
        }

        match fit_line_to_characters(project) {
            Ok(changed) => changed,
            Err(error) => {
                self.error = Some(format!("could not fit the line: {error}"));

                false
            }
        }
    }

    fn characters(ui: &mut Ui, project: &mut Project) -> bool {
        let changed = ui
            .add(
                egui::TextEdit::multiline(&mut project.text)
                    .desired_rows(2)
                    .desired_width(f32::INFINITY)
                    .hint_text("Every character the font should have, like 0123456789:"),
            )
            .changed();

        if changed {
            project.fill_glyph_entries();
        }

        let count = project.characters().count();
        theme::caption(
            ui,
            format!("{count} characters are exported, others are left out of the font."),
        );

        changed
    }

    /// The font size in pixels, or as a share of the screen when it scales.
    fn size_field(ui: &mut Ui, font: &mut Font, screen: Option<&ReferenceScreen>) -> bool {
        let reference = font
            .reference_screen
            .as_ref()
            .map_or(0, ReferenceScreen::shorter_side);

        if reference == 0 {
            return ui
                .add(DragValue::new(&mut font.size).range(4..=400).suffix(" px"))
                .changed();
        }

        let mut percent = font.size as f32 * 100.0 / reference as f32;
        let changed = ui
            .add(
                DragValue::new(&mut percent)
                    .range(1.0..=100.0)
                    .speed(0.1)
                    .fixed_decimals(1)
                    .suffix(" %"),
            )
            .changed();

        if changed {
            font.size = (percent * reference as f32 / 100.0).round().max(1.0) as i32;
        }

        if let Some(screen) = screen {
            let pixels =
                (font.size as f32 * screen.shorter_side() as f32 / reference as f32).round();
            ui.label(
                egui::RichText::new(format!("of screen, {pixels} px here"))
                    .color(theme::secondary_text_color(ui)),
            );
        }

        changed
    }

    fn font_files(&mut self, ui: &mut Ui, project: &mut Project, font_names: &[String]) -> bool {
        let mut action = None;

        theme::list_frame(ui).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 2.0;

            if font_names.is_empty() {
                theme::caption(ui, "Add a font to start.");
            }

            let fonts = project.font().map_or(&[][..], |font| font.fonts.as_slice());

            for (index, name) in font_names.iter().enumerate() {
                let installed_name = fonts
                    .get(index)
                    .and_then(|font| font.source.as_ref())
                    .map(|source| source.installed_name.as_str())
                    .filter(|name| !name.is_empty());
                let family =
                    installed_name.and_then(|name| Some((self.picker.family_of(name)?, name)));

                if let Some(chosen) = Self::font_row(ui, index, name, family) {
                    action = Some(chosen);
                }
            }
        });

        ui.horizontal(|ui| {
            if let Some(face) = self.picker.button(ui) {
                match face.read() {
                    Ok(font) => {
                        let resource = FontResource::installed(font, &face.post_script_name);
                        action = Some(FontAction::Add(resource));
                    }
                    Err(error) => {
                        self.error =
                            Some(format!("could not read {}: {error}", face.display_name()));
                    }
                }
            }

            if ui
                .button("Add File…")
                .on_hover_text("Add a .ttf, .otf or .ttc font file")
                .clicked()
                && let Some(path) = rfd::FileDialog::new()
                    .add_filter("Font", &["ttf", "otf", "ttc"])
                    .pick_file()
            {
                match fs::read(&path)
                    .map_err(|error| error.to_string())
                    .and_then(|data| {
                        // The renderer uses a collection's first face, so that's the one kept.
                        extract_face(data, 0).map_err(|error| error.to_string())
                    }) {
                    Ok(font) => {
                        action = Some(FontAction::Add(FontResource::from_file(font, &path)))
                    }
                    Err(error) => {
                        self.error = Some(format!("could not read {}: {error}", path.display()));
                    }
                }
            }
        });

        if font_names.len() > 1 {
            theme::caption(
                ui,
                "The first font is the main font. The others fill in characters it lacks \
                 and can be drawn from in the glyph inspector.",
            );
        }

        if Self::missing_fonts(ui, project, &mut self.picker) && action.is_none() {
            return true;
        }

        match action {
            Some(FontAction::Add(font)) => project.font_mut().fonts.push(font),
            Some(FontAction::ChangeStyle(index, face)) => match face.read() {
                Ok(font) => {
                    project.font_mut().fonts[index] =
                        FontResource::installed(font, &face.post_script_name);
                }
                Err(error) => {
                    self.error = Some(format!("could not read {}: {error}", face.display_name()));

                    return false;
                }
            },
            Some(FontAction::MakeMain(index)) => project.move_font_to_front(index),
            Some(FontAction::Remove(index)) => project.remove_font(index),
            None => return false,
        }

        self.error = None;

        true
    }

    /// Offers to look for missing fonts again, and loads any a reload found, returning whether
    /// one was.
    fn missing_fonts(ui: &mut Ui, project: &mut Project, picker: &mut InstalledFontPicker) -> bool {
        let fonts = project.font().map_or(&[][..], |font| font.fonts.as_slice());

        if fonts.iter().any(FontResource::is_missing) {
            ui.horizontal_wrapped(|ui| {
                theme::caption(ui, "Install or move back the missing fonts, then");

                if picker.is_loading() {
                    ui.spinner();
                } else if ui.small_button("Reload Fonts").clicked() {
                    picker.request_reload();
                }
            });
        }

        // Fonts installed since the project was opened can now be found.
        picker.take_reloaded() && project.load_missing_fonts()
    }

    /// A slider for each axis of the variable fonts, such as weight, set for every font.
    fn variations(ui: &mut Ui, project: &mut Project, axes: &[FontAxis], origins: &mut Origins) {
        let mut changed = false;
        let mut reset = false;

        for axis in axes {
            let settings = &mut project.font_mut().variation_settings;
            let stored = settings.get(&axis.tag).copied();
            let mut value = stored.unwrap_or(axis.default);
            let (own, origin) = origins.describe("variations");

            reset |= theme::setting_row(ui, &axis.name, own, &origin, |ui| {
                let slider = Slider::new(&mut value, axis.min..=axis.max).step_by(1.0);

                if ui.add(slider).double_clicked() {
                    value = axis.default;
                }
            })
            .1;

            // The font's own default needs no setting, which keeps files from listing it.
            let wanted = (value != axis.default).then_some(value);

            if wanted != stored {
                match wanted {
                    Some(value) => settings.insert(axis.tag.clone(), value),
                    None => settings.remove(&axis.tag),
                };
                changed = true;
            }
        }

        if !axes.is_empty() {
            theme::caption(
                ui,
                "Variable font settings. Double-click a slider to reset it.",
            );
        }

        origins.record("variations", changed, reset);
    }

    /// A font in the list: its name, its style when its family has several, its role, and a
    /// menu to reorder or remove it.
    ///
    /// `family` is the installed family the font is from, with the face's PostScript name.
    fn font_row(
        ui: &mut Ui,
        index: usize,
        name: &str,
        family: Option<(&InstalledFamily, &str)>,
    ) -> Option<FontAction> {
        let mut action = None;
        let role = if index == 0 { "Main" } else { "Fallback" };
        let family = family.filter(|(family, _)| family.faces.len() > 1);
        // The style menu shows the rest of the name.
        let name = family.map_or(name, |(family, _)| family.name.as_str());

        ui.horizontal(|ui| {
            ui.set_min_height(LIST_ROW_HEIGHT);
            ui.add_space(4.0);

            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                theme::menu_button(ui, "⋯", |ui| {
                    if index > 0 && ui.button("Make Main Font").clicked() {
                        action = Some(FontAction::MakeMain(index));
                    }

                    if ui.button("Remove").clicked() {
                        action = Some(FontAction::Remove(index));
                    }
                })
                .on_hover_text("Font options");
                // Sized for the longest role, so the style menus line up between rows.
                let role_width = egui::WidgetText::from("Fallback")
                    .into_galley(
                        ui,
                        Some(egui::TextWrapMode::Extend),
                        f32::INFINITY,
                        egui::TextStyle::Body,
                    )
                    .size()
                    .x;
                ui.allocate_ui_with_layout(
                    egui::vec2(role_width, LIST_ROW_HEIGHT),
                    Layout::left_to_right(Align::Center),
                    |ui| {
                        ui.label(egui::RichText::new(role).color(theme::secondary_text_color(ui)));
                    },
                );

                if let Some((family, post_script_name)) = family {
                    let current = family
                        .faces
                        .iter()
                        .find(|face| face.post_script_name == post_script_name);

                    ComboBox::from_id_salt(("font style", index))
                        .selected_text(current.map_or("", |face| face.style.as_str()))
                        .width(STYLE_MENU_WIDTH)
                        .show_ui(ui, |ui| {
                            for face in &family.faces {
                                let selected = face.post_script_name == post_script_name;

                                if ui.selectable_label(selected, &face.style).clicked() && !selected
                                {
                                    action = Some(FontAction::ChangeStyle(index, face.clone()));
                                }
                            }
                        });
                }

                ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                    ui.add(egui::Label::new(name).truncate());
                });
            });
        });

        action
    }

    fn colors(ui: &mut Ui, project: &mut Project, origins: &mut Origins) {
        let style = project.style.get_or_insert_default();
        // Edited on copies, so only settings someone changed are added to the project.
        let mut fill = style.fill.clone().unwrap_or_else(Self::white_fill);
        let mut stroke_settings = style.stroke.clone().unwrap_or_else(Self::default_stroke);
        let stroke = &mut stroke_settings;

        origins.row(ui, "Fill", "color", |ui| {
            let changed = Self::color_button(ui, &mut fill);

            if changed {
                style.fill = Some(fill);
            }

            changed
        });

        let (own, origin) = origins.describe("stroke");
        let mut changed = false;
        let (_, reset) = theme::setting_row(ui, "Stroke", own, &origin, |ui| {
            ui.add_enabled_ui(style.use_stroke, |ui| {
                changed |= Self::color_button(ui, stroke);
                changed |= ui
                    .add(
                        DragValue::new(&mut stroke.width)
                            .range(0..=64)
                            .suffix(" px"),
                    )
                    .changed();
            });

            // The switch sits at the end so colours line up with the fill above.
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                changed |= theme::toggle(ui, &mut style.use_stroke)
                    .on_hover_text("Outline every glyph")
                    .changed();
            });
        });
        theme::property_row(ui, "", |ui| {
            ui.add_enabled_ui(style.use_stroke, |ui| {
                changed |= theme::segmented(ui, &mut stroke.stroke_type, &STROKE_MODES);
            });
        });
        theme::caption(ui, "Colours set brightness. Devices tint the font.");

        if changed && style.stroke.as_ref() != Some(&stroke_settings) {
            style.stroke = Some(stroke_settings);
        }

        origins.record("stroke", changed, reset);
    }

    fn layout(ui: &mut Ui, project: &mut Project, origins: &mut Origins) {
        let layout = project.layout.get_or_insert_default();

        origins.row(ui, "Padding", "padding", |ui| {
            theme::pixel_input(
                ui,
                &mut layout.padding,
                0..=32,
                "Empty border around each glyph, not needed on the watch",
            )
        });
        origins.row(ui, "Spacing", "spacing", |ui| {
            theme::pixel_input(
                ui,
                &mut layout.spacing,
                0..=32,
                "Gap between glyphs on the page",
            )
        });
    }

    /// Edits a solid fill colour. Gradients and patterns become solid once edited.
    fn color_button(ui: &mut Ui, fill: &mut Fill) -> bool {
        let mut color = color_from_css(&fill.color);
        let changed = color_field::color_field(ui, &mut color).changed();

        if changed {
            fill.r#type = SOLID_FILL;
            fill.color = color_to_css(color);
        }

        changed
    }

    fn white_fill() -> Fill {
        Fill {
            color: color_to_css(egui::Color32::WHITE),
            ..Default::default()
        }
    }

    fn default_stroke() -> Fill {
        Fill {
            color: color_to_css(egui::Color32::WHITE),
            width: 2,
            line_cap: "round".to_owned(),
            line_join: "round".to_owned(),
            ..Default::default()
        }
    }
}

/// Names a screen for people, like `fenix843mm, 416×416` or `a 454×454 screen`.
fn describe_screen(screen: &ReferenceScreen) -> String {
    let size = screen.size_label();

    if screen.device.is_empty() {
        format!("a {size} screen")
    } else {
        format!("{}, {size}", screen.device)
    }
}
