//! Font setup: font files, size, characters, colours, stroke and layout.

use std::borrow::Cow;
use std::fs;
use std::path::Path;

use eframe::egui::{
    self, Align, ComboBox, DragValue, Layout, PopupCloseBehavior, ScrollArea, Slider, Ui,
};
use glyphsmith_core::bmfont::{SOLID_FILL, fit_line_to_characters};
use glyphsmith_core::device::{ScreenShape, ScreenSize};
use glyphsmith_core::font_file::extract_face;
use glyphsmith_core::installed_fonts::{InstalledFace, InstalledFamily};
use glyphsmith_core::render::FontAxis;
use glyphsmith_core::sbf::{Fill, Font, FontResource, Project, ReferenceScreen};
use glyphsmith_core::screen_scale::{reference_screen, scale_for_screen};
use glyphsmith_core::target::ExportTarget;

use crate::color_field;
use crate::export_outputs;
use crate::font_names::FontNames;
use crate::font_picker::InstalledFontPicker;
use crate::text_input::{color_from_css, color_to_css};
use crate::theme;

/// Room for about a dozen sizes before the list scrolls.
const SIZE_LIST_HEIGHT: f32 = 360.0;

/// snowb's stroke placements, in the order it numbers them.
const STROKE_MODES: [(i32, &str); 3] = [(0, "Outside"), (1, "Center"), (2, "Inside")];
const LIST_ROW_HEIGHT: f32 = 24.0;
const STYLE_MENU_WIDTH: f32 = 110.0;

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

    /// Shows the settings, returning whether anything changed.
    ///
    /// `screen` is the previewed screen, which sizes can follow.
    /// `design_screen_installed` tells whether the screen the project was designed for is in
    /// the device list, and `screen_sizes` are the sizes of every device in it.
    /// `project_path` is where the project is saved, if it is.
    #[allow(clippy::too_many_arguments)]
    pub fn ui(
        &mut self,
        ui: &mut Ui,
        project: &mut Project,
        project_path: Option<&Path>,
        font_names: &FontNames,
        screen: Option<&ReferenceScreen>,
        design_screen_installed: bool,
        screen_sizes: &[ScreenSize],
    ) -> bool {
        let mut changed = false;

        theme::section(ui, "Export", |ui| {
            changed |= Self::target(ui, project);
            // The Playdate has one screen size.
            let has_sizes = ExportTarget::of(project) != ExportTarget::Playdate;

            if has_sizes {
                changed |= Self::export_screens(ui, project, screen_sizes);
            }

            changed |= export_outputs::outputs(ui, project, project_path);

            if has_sizes {
                changed |= export_outputs::design_size_folder(ui, project);
            }
        });
        theme::section(ui, "Fonts", |ui| {
            changed |= self.font_files(ui, project, font_names.names());
            changed |= Self::variations(ui, project, font_names.axes());
        });
        theme::section(ui, "Size", |ui| {
            changed |= self.size(ui, project, screen, design_screen_installed);
        });
        theme::section(ui, "Included Characters", |ui| {
            changed |= Self::characters(ui, project);
        });
        theme::section(ui, "Appearance", |ui| {
            changed |= Self::colors(ui, project);
        });
        theme::section(ui, "Page", |ui| {
            changed |= Self::layout(ui, project);
        });

        changed
    }

    fn size(
        &mut self,
        ui: &mut Ui,
        project: &mut Project,
        screen: Option<&ReferenceScreen>,
        design_screen_installed: bool,
    ) -> bool {
        let mut changed = Self::screen_scaling(ui, project, screen, design_screen_installed);
        let font = project.font_mut();

        theme::property_row(ui, "Size", |ui| {
            changed |= Self::size_field(ui, font, screen);
        });
        theme::property_row(ui, "Line height", |ui| {
            changed |= ui
                .add(
                    DragValue::new(&mut font.line_height)
                        .range(0.5..=4.0)
                        .speed(0.01),
                )
                .on_hover_text("A multiple of the font size")
                .changed();
        });
        changed |= self.fit_line_button(ui, project);
        let font = project.font_mut();
        theme::property_row(ui, "Sharpness", |ui| {
            changed |= ui
                .add(Slider::new(&mut font.sharp, 0..=100))
                .on_hover_text("Snaps outline points towards whole pixels")
                .changed();
        });

        changed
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

    /// What the font is exported for, which sets its page format and colours.
    fn target(ui: &mut Ui, project: &mut Project) -> bool {
        let mut target = ExportTarget::of(project);
        let mut changed = false;

        theme::property_row(ui, "Format", |ui| {
            ComboBox::from_id_salt("export-target")
                .selected_text(target.label())
                .width(ui.available_width())
                .show_ui(ui, |ui| {
                    for option in ExportTarget::ALL {
                        changed |= ui
                            .selectable_value(&mut target, option, option.label())
                            .on_hover_text(Self::target_description(option))
                            .changed();
                    }
                });
        });

        theme::caption(ui, Self::target_description(target));

        if changed {
            target.set_on(project);
        }

        changed
    }

    /// Other screen sizes the font is exported for, each scaled into its own folder.
    fn export_screens(ui: &mut Ui, project: &mut Project, screen_sizes: &[ScreenSize]) -> bool {
        let scales = reference_screen(project).is_some();
        let mut changed = false;
        let mut sizes: Vec<(Cow<ReferenceScreen>, &[String])> = screen_sizes
            .iter()
            .map(|size| (Cow::Borrowed(&size.screen), size.devices.as_slice()))
            .collect();

        // Sizes saved with the project stay listed, so they can be unticked without the device.
        for screen in &project.export_screens {
            if !sizes.iter().any(|(size, _)| same_size(size, screen)) {
                sizes.push((Cow::Owned(screen.clone()), &[]));
            }
        }

        sizes.sort_by_key(|(screen, _)| size_order(screen));
        let selected = match project.export_screens.len() {
            0 => "None".to_owned(),
            1 => "1 size".to_owned(),
            count => format!("{count} sizes"),
        };

        theme::property_row(ui, "Other sizes", |ui| {
            ui.add_enabled_ui(scales, |ui| {
                ComboBox::from_id_salt("export-screens")
                    .selected_text(selected)
                    .width(ui.available_width())
                    .height(f32::INFINITY)
                    // Ticking a size keeps the list open for the next one.
                    .close_behavior(PopupCloseBehavior::CloseOnClickOutside)
                    .show_ui(ui, |ui| {
                        ScrollArea::vertical()
                            .max_height(SIZE_LIST_HEIGHT)
                            .show(ui, |ui| {
                                changed |= Self::size_checklist(ui, project, &sizes)
                            });
                    });
            });
        });

        let caption = if !scales {
            "Other sizes need sizes that follow the screen.".to_owned()
        } else if project.export_screens.is_empty() {
            "Only the previewed size is exported.".to_owned()
        } else {
            let sizes: Vec<String> = project
                .export_screens
                .iter()
                .map(ReferenceScreen::size_label)
                .collect();

            format!(
                "Also scaled to {}, each in its own resources folder.",
                sizes.join(", ")
            )
        };
        theme::caption(ui, caption);

        changed
    }

    /// A checkbox per size under a heading per shape, returning whether any was toggled.
    fn size_checklist(
        ui: &mut Ui,
        project: &mut Project,
        sizes: &[(Cow<ReferenceScreen>, &[String])],
    ) -> bool {
        let mut changed = false;
        let mut shape = None;

        for (size, devices) in sizes {
            let size_shape = ScreenShape::from_sdk(&size.shape);

            if shape != Some(size_shape) {
                shape = Some(size_shape);
                theme::group_heading(ui, size_shape.label());
            }

            let position = project
                .export_screens
                .iter()
                .position(|screen| same_size(screen, size));
            let mut ticked = position.is_some();

            ui.horizontal(|ui| {
                let mut response = ui.checkbox(&mut ticked, size.size_label());

                if !devices.is_empty() {
                    response = response.on_hover_text(devices.join("\n"));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.colored_label(
                            theme::secondary_text_color(ui),
                            device_count(devices.len()),
                        );
                    });
                }

                if response.changed() {
                    match position {
                        Some(index) => {
                            project.export_screens.remove(index);
                        }
                        None => {
                            project.export_screens.push(size.as_ref().clone());
                            project.export_screens.sort_by_key(size_order);
                        }
                    }

                    changed = true;
                }
            });
        }

        changed
    }

    fn target_description(target: ExportTarget) -> &'static str {
        match target {
            ExportTarget::ConnectIq => {
                "White glyphs on black, and an existing fonts.xml is updated."
            }
            ExportTarget::Bmfont => "White glyphs on transparent, for game engines.",
            ExportTarget::Playdate => "A 1-bit font table for the Playdate SDK.",
        }
    }

    /// Switches between fixed pixel sizes and sizes that follow the screen.
    fn screen_scaling(
        ui: &mut Ui,
        project: &mut Project,
        screen: Option<&ReferenceScreen>,
        design_screen_installed: bool,
    ) -> bool {
        let Some(screen) = screen else {
            return false;
        };

        let reference = reference_screen(project).cloned();
        let mut scales = reference.is_some();

        let toggled = theme::property_row(ui, "", |ui| {
            ui.checkbox(&mut scales, "Scale with screen")
                .on_hover_text(
                    "Keep the font the same share of the screen on every device. \
                     Pixel values are for the screen size it was turned on with.",
                )
                .changed()
        });

        if !toggled {
            return reference.is_some_and(|reference| {
                Self::design_screen(ui, project, &reference, screen, design_screen_installed)
            });
        }

        // Turning scaling off keeps what the current screen shows.
        let mut updated = scale_for_screen(project, screen);
        updated.font_mut().reference_screen = scales.then(|| screen.clone());
        *project = updated;

        true
    }

    /// The screen the project is designed for and opens on, and a way to move it to the
    /// previewed one.
    fn design_screen(
        ui: &mut Ui,
        project: &mut Project,
        reference: &ReferenceScreen,
        screen: &ReferenceScreen,
        installed: bool,
    ) -> bool {
        theme::property_row(ui, "Designed for", |ui| {
            ui.add(egui::Label::new(describe_screen(reference)).truncate())
                .on_hover_text("Pixel values are for this screen, and the project opens on it");
        });

        if !installed {
            ui.colored_label(
                ui.visuals().warn_fg_color,
                egui::RichText::new(
                    "⚠ This device isn't in the device list, so a screen of the same size \
                     stands in. Install it with the Connect IQ SDK Manager or choose another \
                     device folder.",
                )
                .small(),
            );
        }

        if reference == screen {
            return false;
        }

        let clicked = theme::property_row(ui, "", |ui| {
            ui.button("Design for This Screen")
                .on_hover_text(
                    "Open the project on the screen you're previewing. Pixel values are \
                     rescaled to it and rounded to whole pixels, then saved.",
                )
                .clicked()
        });

        if clicked {
            *project = scale_for_screen(project, screen);
        }

        clicked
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
    fn variations(ui: &mut Ui, project: &mut Project, axes: &[FontAxis]) -> bool {
        let mut changed = false;

        for axis in axes {
            let settings = &mut project.font_mut().variation_settings;
            let stored = settings.get(&axis.tag).copied();
            let mut value = stored.unwrap_or(axis.default);

            theme::property_row(ui, &axis.name, |ui| {
                let slider = Slider::new(&mut value, axis.min..=axis.max).step_by(1.0);

                if ui.add(slider).double_clicked() {
                    value = axis.default;
                }
            });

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

        changed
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

    fn colors(ui: &mut Ui, project: &mut Project) -> bool {
        let style = project.style.get_or_insert_default();
        let mut changed = false;
        // Edited on copies, so only settings someone changed are added to the project.
        let mut fill = style.fill.clone().unwrap_or_else(Self::white_fill);
        let mut stroke_settings = style.stroke.clone().unwrap_or_else(Self::default_stroke);
        let stroke = &mut stroke_settings;

        theme::property_row(ui, "Fill", |ui| {
            if Self::color_button(ui, &mut fill) {
                style.fill = Some(fill);
                changed = true;
            }
        });

        theme::property_row(ui, "Stroke", |ui| {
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

        changed
    }

    fn layout(ui: &mut Ui, project: &mut Project) -> bool {
        let layout = project.layout.get_or_insert_default();
        let mut changed = false;

        changed |= theme::pixel_field(
            ui,
            "Padding",
            &mut layout.padding,
            0..=32,
            "Empty border around each glyph, not needed on the watch",
        );
        changed |= theme::pixel_field(
            ui,
            "Spacing",
            &mut layout.spacing,
            0..=32,
            "Gap between glyphs on the page",
        );

        changed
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

fn same_size(first: &ReferenceScreen, second: &ReferenceScreen) -> bool {
    (first.width, first.height, &first.shape) == (second.width, second.height, &second.shape)
}

/// Sorts sizes by shape and then by size.
fn size_order(screen: &ReferenceScreen) -> (ScreenShape, i32, i32) {
    (
        ScreenShape::from_sdk(&screen.shape),
        screen.width,
        screen.height,
    )
}

fn device_count(count: usize) -> String {
    if count == 1 {
        "1 device".to_owned()
    } else {
        format!("{count} devices")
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
