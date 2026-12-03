//! Font setup: font files, size, characters, colours, stroke and layout.

use std::fs;

use egui::{ComboBox, DragValue, Slider, Ui};
use glyphsmith_core::font_file::extract_face;
use glyphsmith_core::render::font_file_name;
use glyphsmith_core::sbf::{Fill, Font, FontResource, Project, ReferenceScreen};
use glyphsmith_core::screen_scale::{reference_screen, scale_for_screen};
use glyphsmith_core::target::ExportTarget;

use crate::font_picker::InstalledFontPicker;
use crate::text_input::{color_from_css, color_to_css};

/// snowb's stroke placements, in the order it numbers them.
const STROKE_MODES: [(i32, &str); 3] = [(0, "Outside"), (1, "Centered"), (2, "Inside")];

enum FontAction {
    Add(Vec<u8>),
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

    /// Shows the settings, returning whether anything changed.
    ///
    /// `screen` is the shorter side of the previewed screen, which sizes can follow.
    pub fn ui(
        &mut self,
        ui: &mut Ui,
        project: &mut Project,
        screen: Option<&ReferenceScreen>,
    ) -> bool {
        let mut changed = false;

        ui.heading("Font");
        changed |= Self::target(ui, project);
        changed |= self.font_files(ui, project);
        ui.separator();
        changed |= Self::screen_scaling(ui, project, screen);

        let style = project.style.get_or_insert_default();
        let font = style.font.get_or_insert_default();

        egui::Grid::new("font-settings")
            .num_columns(2)
            .spacing([8.0, 6.0])
            .show(ui, |ui| {
                ui.label("Size");
                changed |= Self::size_field(ui, font, screen);
                ui.end_row();

                ui.label("Line height");
                changed |= ui
                    .add(
                        DragValue::new(&mut font.line_height)
                            .range(0.5..=4.0)
                            .speed(0.01),
                    )
                    .on_hover_text("A multiple of the font size")
                    .changed();
                ui.end_row();

                ui.label("Sharpness");
                changed |= ui
                    .add(Slider::new(&mut font.sharp, 0..=100))
                    .on_hover_text("Snaps outline points towards whole pixels")
                    .changed();
                ui.end_row();
            });

        ui.label("Characters");
        let text_changed = ui
            .add(
                egui::TextEdit::multiline(&mut project.text)
                    .desired_rows(2)
                    .desired_width(f32::INFINITY),
            )
            .changed();

        if text_changed {
            project.fill_glyph_entries();
        }

        changed |= text_changed;
        ui.separator();
        changed |= Self::colors(ui, project);
        ui.separator();
        changed |= Self::layout(ui, project);

        changed
    }

    /// What the font is exported for, which sets its page format and colours.
    fn target(ui: &mut Ui, project: &mut Project) -> bool {
        let mut target = ExportTarget::of(project);
        let mut changed = false;

        ui.horizontal(|ui| {
            ui.label("Export for");
            ComboBox::from_id_salt("export-target")
                .selected_text(target.label())
                .show_ui(ui, |ui| {
                    for option in ExportTarget::ALL {
                        changed |= ui
                            .selectable_value(&mut target, option, option.label())
                            .on_hover_text(Self::target_description(option))
                            .changed();
                    }
                });
        });

        if changed {
            target.set_on(project);
        }

        changed
    }

    fn target_description(target: ExportTarget) -> &'static str {
        match target {
            ExportTarget::ConnectIq => {
                "A .fnt and .png of white glyphs on black, and an existing fonts.xml is updated"
            }
            ExportTarget::Bmfont => "A .fnt and .png of white glyphs on transparent",
            ExportTarget::Playdate => "A 1-bit .fnt and -table-W-H.png font for Playdate",
        }
    }

    /// Switches between fixed pixel sizes and sizes that follow the screen.
    fn screen_scaling(
        ui: &mut Ui,
        project: &mut Project,
        screen: Option<&ReferenceScreen>,
    ) -> bool {
        let Some(screen) = screen else {
            return false;
        };

        let reference = reference_screen(project).cloned();
        let mut scales = reference.is_some();

        if !ui
            .checkbox(&mut scales, "Scale with screen")
            .on_hover_text(
                "Keep the font the same share of the screen on every device. \
                 Pixel values are for the screen size it was turned on with.",
            )
            .changed()
        {
            if let Some(reference) = reference.filter(|reference| reference != screen) {
                ui.label(format!(
                    "Pixel values are for {}.",
                    describe_screen(&reference)
                ));
            }

            return false;
        }

        // Turning scaling off keeps what the current screen shows.
        let mut updated = scale_for_screen(project, screen);
        updated
            .style
            .get_or_insert_default()
            .font
            .get_or_insert_default()
            .reference_screen = scales.then(|| screen.clone());
        *project = updated;

        true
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
                    .suffix(" % of screen"),
            )
            .changed();

        if changed {
            font.size = (percent * reference as f32 / 100.0).round().max(1.0) as i32;
        }

        if let Some(screen) = screen {
            let pixels =
                (font.size as f32 * screen.shorter_side() as f32 / reference as f32).round();
            ui.label(format!("{pixels} px here"));
        }

        changed
    }

    fn font_files(&mut self, ui: &mut Ui, project: &mut Project) -> bool {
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
        let mut action = None;

        if font_names.is_empty() {
            ui.label("Add a font to start.");
        }

        for (index, name) in font_names.iter().enumerate() {
            ui.horizontal(|ui| {
                let role = if index == 0 { "main" } else { "fallback" };
                ui.label(format!("{index}. {name}"))
                    .on_hover_text(format!("Font {index}, used as the {role} font"));

                if index > 0
                    && ui
                        .small_button("Make main")
                        .on_hover_text("Use this as the main font, the others become fallbacks")
                        .clicked()
                {
                    action = Some(FontAction::MakeMain(index));
                }

                if ui
                    .small_button("Remove")
                    .on_hover_text("Remove this font")
                    .clicked()
                {
                    action = Some(FontAction::Remove(index));
                }
            });
        }

        ui.horizontal(|ui| {
            if let Some(face) = self.picker.button(ui) {
                match face.read() {
                    Ok(font) => action = Some(FontAction::Add(font)),
                    Err(error) => {
                        self.error =
                            Some(format!("could not read {}: {error}", face.display_name()));
                    }
                }
            }

            if ui.button("Add font file…").clicked()
                && let Some(path) = rfd::FileDialog::new()
                    .add_filter("Font", &["ttf", "otf", "ttc"])
                    .pick_file()
            {
                match fs::read(&path)
                    .map_err(|error| error.to_string())
                    .and_then(|data| {
                        // The renderer uses a collection's first face, so that's the one kept.
                        extract_face(&data, 0).map_err(|error| error.to_string())
                    }) {
                    Ok(font) => action = Some(FontAction::Add(font)),
                    Err(error) => {
                        self.error = Some(format!("could not read {}: {error}", path.display()));
                    }
                }
            }
        });

        match action {
            Some(FontAction::Add(font)) => project
                .style
                .get_or_insert_default()
                .font
                .get_or_insert_default()
                .fonts
                .push(FontResource { font }),
            Some(FontAction::MakeMain(index)) => project.move_font_to_front(index),
            Some(FontAction::Remove(index)) => project.remove_font(index),
            None => return false,
        }

        self.error = None;

        true
    }

    fn colors(ui: &mut Ui, project: &mut Project) -> bool {
        let style = project.style.get_or_insert_default();
        let mut changed = false;

        ui.label("Colours set brightness only, the watch tints the font when drawing.")
            .on_hover_text("The Connect IQ compiler reads glyph coverage from brightness");

        egui::Grid::new("color-settings")
            .num_columns(2)
            .spacing([8.0, 6.0])
            .show(ui, |ui| {
                ui.label("Fill");
                changed |= Self::color_button(ui, style.fill.get_or_insert_with(Self::white_fill));
                ui.end_row();

                changed |= ui.checkbox(&mut style.use_stroke, "Stroke").changed();
                let stroke = style.stroke.get_or_insert_with(Self::default_stroke);

                ui.add_enabled_ui(style.use_stroke, |ui| {
                    ui.horizontal(|ui| {
                        changed |= Self::color_button(ui, stroke);
                        changed |= ui
                            .add(
                                DragValue::new(&mut stroke.width)
                                    .range(0..=64)
                                    .suffix(" px"),
                            )
                            .changed();
                        let mode_name = STROKE_MODES
                            .iter()
                            .find(|(mode, _)| *mode == stroke.stroke_type)
                            .map_or("Outside", |(_, name)| name);
                        ComboBox::from_id_salt("stroke-mode")
                            .selected_text(mode_name)
                            .show_ui(ui, |ui| {
                                for (mode, name) in STROKE_MODES {
                                    changed |= ui
                                        .selectable_value(&mut stroke.stroke_type, mode, name)
                                        .changed();
                                }
                            });
                    });
                });
                ui.end_row();
            });

        changed
    }

    fn layout(ui: &mut Ui, project: &mut Project) -> bool {
        let layout = project.layout.get_or_insert_default();
        let mut changed = false;

        egui::Grid::new("layout-settings")
            .num_columns(2)
            .spacing([8.0, 6.0])
            .show(ui, |ui| {
                ui.label("Padding");
                changed |= ui
                    .add(
                        DragValue::new(&mut layout.padding)
                            .range(0..=32)
                            .suffix(" px"),
                    )
                    .on_hover_text("Empty border around each glyph, not needed on the watch")
                    .changed();
                ui.end_row();

                ui.label("Spacing");
                changed |= ui
                    .add(
                        DragValue::new(&mut layout.spacing)
                            .range(0..=32)
                            .suffix(" px"),
                    )
                    .on_hover_text("Gap between glyphs on the page")
                    .changed();
                ui.end_row();
            });

        changed
    }

    /// Edits a solid fill colour. Gradients and patterns become solid once edited.
    fn color_button(ui: &mut Ui, fill: &mut Fill) -> bool {
        let mut color = color_from_css(&fill.color);
        let changed = egui::color_picker::color_edit_button_srgba(
            ui,
            &mut color,
            egui::color_picker::Alpha::Opaque,
        )
        .changed();

        if changed {
            fill.r#type = 0;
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
    let size = format!("{}×{}", screen.width, screen.height);

    if screen.device.is_empty() {
        format!("a {size} screen")
    } else {
        format!("{}, {size}", screen.device)
    }
}
