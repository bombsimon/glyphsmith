//! Font setup: font files, size, characters, colours, stroke and layout.

use std::fs;
use std::path::PathBuf;

use eframe::egui::{self, Align, ComboBox, DragValue, Layout, Ui};
use glyphsmith_core::bmfont::{
    GRADIENT_FILL, LINEAR_GRADIENT, PATTERN_FILL, RADIAL_GRADIENT, SOLID_FILL,
    fit_line_to_characters,
};
use glyphsmith_core::font_file::extract_face;
use glyphsmith_core::font_set::snowb::screen_name;
use glyphsmith_core::font_set::{FontSet, Origin, ScreenUse, SetFont, font_title};
use glyphsmith_core::fonts_xml::resource_id;
use glyphsmith_core::installed_fonts::{InstalledFace, InstalledFamily};
use glyphsmith_core::render::FontAxis;
use glyphsmith_core::sbf::{self, Fill, Font, FontResource, Project, ReferenceScreen};
use glyphsmith_core::screen_scale::reference_screen;

use crate::color_field;
use crate::document::ProjectEdit;
use crate::font_names::FontNames;
use crate::font_picker::InstalledFontPicker;
use crate::screen_menu::{ScreenChoice, screen_menu};
use crate::text_input::{color_from_css, color_to_css};
use crate::theme::{self, SettingAction, SettingState};

/// snowb's stroke placements, in the order it numbers them.
const STROKE_MODES: [(i32, &str); 3] = [(0, "Outside"), (1, "Center"), (2, "Inside")];
/// How a stroke turns corners, by the names canvas and snowb give them.
const STROKE_JOINS: [(&str, &str); 3] = [("round", "Round"), ("miter", "Sharp"), ("bevel", "Cut")];
/// One colour, a gradient or a pattern, numbered as snowb numbers them.
const PAINT_KINDS: [(i32, &str); 3] = [
    (SOLID_FILL, "Colour"),
    (GRADIENT_FILL, "Gradient"),
    (PATTERN_FILL, "Pattern"),
];
/// Which ways a pattern repeats, by the names canvas gives them.
const PATTERN_REPEATS: [(&str, &str); 4] = [
    ("repeat", "Both"),
    ("repeat-x", "Across"),
    ("repeat-y", "Down"),
    ("no-repeat", "Once"),
];
/// Whether a gradient runs straight across or out from the centre.
const GRADIENT_KINDS: [(bool, &str); 2] = [(true, "Linear"), (false, "Radial")];
/// Whether a page size is the most the page may be or exactly what it is.
const PAGE_SIZE_MODES: [(bool, &str); 2] = [(false, "Up to"), (true, "Exactly")];
/// The page size offered when one is first set, a common texture size for game engines.
const DEFAULT_PAGE_SIZE: i32 = 256;
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ShadowKind {
    /// Beneath the glyph.
    Outer,
    /// Inside the fill.
    Inner,
}

/// The brightest channel below which a shadow is too dark to see on a font page.
const DARK_SHADOW: u8 = 48;
const LIST_ROW_HEIGHT: f32 = 24.0;
const STYLE_MENU_WIDTH: f32 = 110.0;
const REMOVE_BUTTON_WIDTH: f32 = 22.0;

/// A change to one of the font's settings, named by its key in the project file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FontEdit {
    /// An image file chosen for a setting edited next, like a pattern, to be named from the
    /// project.
    Image(PathBuf),
    /// The setting has the value the edited project shows.
    Set(&'static str),
    /// The font takes the setting from where it inherits it again.
    Reset(&'static str),
    /// The font's own value moves into `[defaults]`.
    MakeDefault(&'static str),
    /// `[defaults]` no longer sets it.
    RemoveDefault(&'static str),
}

/// Where a font's settings come from, to show beside them.
struct Origins<'a> {
    font: &'a SetFont,
    editing_defaults: bool,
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
        let (changed, action) = theme::setting_row(ui, label, &self.state(key), add);
        self.act(key, action);
        self.record(key, changed);
    }

    /// The name of the setting `key` on its own, for settings with controls of their own below.
    fn label(&mut self, ui: &mut Ui, label: &str, key: &'static str) {
        let action = theme::setting_label(ui, label, &self.state(key));
        self.act(key, action);
    }

    /// Records an edit made outside a row, like a whole list.
    fn record(&mut self, key: &'static str, changed: bool) {
        if changed {
            self.edits.push(FontEdit::Set(key));
        }
    }

    fn act(&mut self, key: &'static str, action: Option<SettingAction>) {
        let edit = match action {
            Some(SettingAction::Reset) => FontEdit::Reset(key),
            Some(SettingAction::MakeDefault) => FontEdit::MakeDefault(key),
            Some(SettingAction::RemoveDefault) => FontEdit::RemoveDefault(key),
            None => return,
        };

        self.edits.push(edit);
    }

    /// Whether the font sets `key` itself, and a sentence saying where the value comes from.
    fn state(&self, key: &str) -> SettingState {
        let origin = self.font.origin(&[key]);
        let hover = match &origin {
            Origin::Own if self.editing_defaults => {
                "Set in [defaults]. Right-click to remove it.".to_owned()
            }
            Origin::Own => "Set in this font. Right-click to reset it.".to_owned(),
            Origin::Font(name) => format!("From fonts.{name}"),
            Origin::Defaults => "From [defaults]. Right-click to remove it there.".to_owned(),
            Origin::Unlisted => "Glyphsmith's default".to_owned(),
        };

        SettingState {
            own: origin == Origin::Own,
            from_defaults: origin == Origin::Defaults,
            offer_default: !self.editing_defaults,
            hover,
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

/// What the font panel shows a font with: the project it's in and the font itself.
pub struct FontContext<'a> {
    pub set: &'a FontSet,
    pub font: &'a SetFont,
    pub font_names: &'a FontNames,
    /// The previewed screen, which the size is shown for.
    pub screen: Option<&'a ReferenceScreen>,
    /// The screen sizes of the devices, which a font can be designed for.
    pub screens: &'a [ScreenChoice],
    /// The font is `[defaults]`, whose settings every font takes.
    pub editing_defaults: bool,
}

pub struct FontPanel {
    pub error: Option<String>,
    picker: InstalledFontPicker,
}

impl Default for FontPanel {
    fn default() -> Self {
        Self::new()
    }
}

impl FontPanel {
    pub fn new() -> Self {
        Self {
            error: None,
            picker: InstalledFontPicker::new(),
        }
    }

    /// Shows how a font looks, edited on `project`, returning which settings changed.
    pub fn ui(
        &mut self,
        ui: &mut Ui,
        project: &mut Project,
        context: &FontContext,
    ) -> Vec<FontEdit> {
        let FontContext {
            set,
            font,
            font_names,
            screen,
            editing_defaults,
            ..
        } = *context;
        // A font without a preset is the same on every screen, so there's nothing to tell.
        let on_screen = screen.and_then(|screen| {
            reference_screen(&font.project)?;
            let index = set.fonts.iter().position(|other| other.name == font.name)?;

            Some((screen, set.screen_use(index, screen)))
        });
        let mut origins = Origins {
            font,
            editing_defaults,
            edits: Vec::new(),
        };

        theme::section(ui, "Fonts", |ui| {
            origins.label(ui, "Sources", "sources");
            let changed = self.font_files(ui, project, font_names.names());
            origins.record("sources", changed);
            Self::variations(ui, project, font_names.axes(), &mut origins);
        });
        theme::section(ui, "Size", |ui| {
            self.size(ui, project, set, on_screen, &mut origins);
        });
        theme::section(ui, "Included Characters", |ui| {
            origins.label(ui, "Characters", "text");
            let changed = Self::characters(ui, project);
            origins.record("text", changed);
        });
        theme::section(ui, "Appearance", |ui| {
            self.colors(ui, project, &mut origins)
        });
        theme::section(ui, "Page", |ui| Self::layout(ui, project, &mut origins));

        origins.edits
    }

    /// Where a font is built for and written to: the font it takes settings from, its
    /// screens and its files, returning the settings changed and writing the rest to
    /// `file_edits`.
    pub fn export_ui(
        ui: &mut Ui,
        project: &Project,
        context: &FontContext,
        file_edits: &mut Vec<ProjectEdit>,
    ) -> Vec<FontEdit> {
        let FontContext { set, font, .. } = *context;
        let mut origins = Origins {
            font,
            editing_defaults: false,
            edits: Vec::new(),
        };

        theme::section(ui, "Extends", |ui| base_font(ui, set, font, file_edits));
        theme::section(ui, "Screens", |ui| {
            screens(ui, project, context, &mut origins, file_edits);
        });
        theme::section(ui, "Files", |ui| outputs(ui, set, font, file_edits));

        origins.edits
    }

    fn size(
        &mut self,
        ui: &mut Ui,
        project: &mut Project,
        set: &FontSet,
        on_screen: Option<(&ReferenceScreen, ScreenUse)>,
        origins: &mut Origins,
    ) {
        let font = project.font_mut();
        origins.row(ui, "Size", "size", |ui| {
            Self::size_field(ui, font, on_screen)
        });

        if let Some(note) = on_screen.and_then(|(_, screen_use)| screen_note(set, screen_use)) {
            theme::caption(ui, note);
        }

        origins.row(ui, "Line height", "line_height", |ui| {
            theme::number_field(
                ui,
                DragValue::new(&mut font.line_height)
                    .range(0.5..=4.0)
                    .speed(0.01),
            )
            .on_hover_text("A multiple of the font size")
            .changed()
        });

        if self.fit_line_button(ui, project) {
            origins.record("line_height", true);
            origins.record("y_offset", true);
        }

        let font = project.font_mut();
        origins.row(ui, "Sharpness", "sharpness", |ui| {
            theme::slider_field(ui, &mut font.sharp, 0..=100)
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
        let changed = theme::text_field(
            ui,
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
    fn size_field(
        ui: &mut Ui,
        font: &mut Font,
        on_screen: Option<(&ReferenceScreen, ScreenUse)>,
    ) -> bool {
        let reference = font
            .reference_screen
            .as_ref()
            .map_or(0, ReferenceScreen::shorter_side);

        if reference == 0 {
            return theme::number_field(
                ui,
                DragValue::new(&mut font.size).range(4..=400).suffix(" px"),
            )
            .changed();
        }

        let mut percent = font.size as f32 * 100.0 / reference as f32;
        let changed = theme::number_field(
            ui,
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

        if let Some((screen, screen_use)) = on_screen {
            let text = match screen_use {
                ScreenUse::BuiltFor => {
                    let ratio = screen.shorter_side() as f32 / reference as f32;

                    format!("of screen, {} px here", (font.size as f32 * ratio).round())
                }
                ScreenUse::Fallback => format!("of design, {} px here", font.size),
                ScreenUse::Unused { .. } => format!("of design, {} px", font.size),
            };
            ui.label(egui::RichText::new(text).color(theme::secondary_text_color(ui)));
        }

        changed
    }

    fn font_files(&mut self, ui: &mut Ui, project: &mut Project, font_names: &[String]) -> bool {
        let mut action = None;

        theme::list_frame(ui).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 2.0;

            if font_names.is_empty() {
                // A font row is as tall as the menus in it.
                let row_height = LIST_ROW_HEIGHT.max(ui.spacing().interact_size.y);
                theme::list_placeholder(ui, "Add a font to start.", row_height);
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

        for axis in axes {
            let settings = &mut project.font_mut().variation_settings;
            let stored = settings.get(&axis.tag).copied();
            let mut value = stored.unwrap_or(axis.default);

            let (_, action) =
                theme::setting_row(ui, &axis.name, &origins.state("variations"), |ui| {
                    if theme::slider_field(ui, &mut value, axis.min..=axis.max).double_clicked() {
                        value = axis.default;
                    }
                });
            origins.act("variations", action);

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

        origins.record("variations", changed);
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
                        .icon(theme::popup_chevrons)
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

    fn colors(&mut self, ui: &mut Ui, project: &mut Project, origins: &mut Origins) {
        let style = project.style.get_or_insert_default();
        // Edited on copies, so only settings someone changed are added to the project.
        let mut fill = style.fill.clone().unwrap_or_else(Self::white_fill);
        let mut stroke_settings = style.stroke.clone().unwrap_or_else(Self::default_stroke);
        let stroke = &mut stroke_settings;

        origins.row(ui, "Fill", "color", |ui| {
            let changed = Self::color_button(ui, &mut fill);

            if changed {
                style.fill = Some(fill.clone());
            }

            changed
        });
        let was_gradient = fill.r#type == GRADIENT_FILL;
        let paint_changed = self.paint(ui, &mut fill, true, origins);
        // The kind turned off goes first, as a fill can't have a gradient and a pattern.
        let keys = if was_gradient {
            ["gradient", "pattern"]
        } else {
            ["pattern", "gradient"]
        };

        for key in keys {
            origins.record(key, paint_changed);
        }

        if paint_changed {
            style.fill = Some(fill);
        }

        let mut changed = false;
        let (_, action) = theme::setting_row(ui, "Stroke", &origins.state("stroke"), |ui| {
            ui.add_enabled_ui(style.use_stroke, |ui| {
                changed |= Self::color_button(ui, stroke);
                changed |= theme::number_field(
                    ui,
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
        changed |= self.paint(ui, stroke, style.use_stroke, origins);
        theme::property_row(ui, "Corners", |ui| {
            ui.add_enabled_ui(style.use_stroke, |ui| {
                let mut join = STROKE_JOINS
                    .iter()
                    .map(|(name, _)| *name)
                    .find(|name| *name == stroke.line_join)
                    .unwrap_or("round");

                if theme::segmented(ui, &mut join, &STROKE_JOINS) {
                    stroke.line_join = join.to_owned();
                    changed = true;
                }
            });
        });

        if changed && style.stroke.as_ref() != Some(&stroke_settings) {
            style.stroke = Some(stroke_settings);
        }

        origins.act("stroke", action);
        origins.record("stroke", changed);
        Self::shadow(
            ui,
            ShadowKind::Outer,
            &mut style.use_shadow,
            &mut style.shadow,
            origins,
        );
        Self::shadow(
            ui,
            ShadowKind::Inner,
            &mut style.use_inner_shadow,
            &mut style.inner_shadow,
            origins,
        );
        theme::caption(ui, "Colours set brightness. Devices tint the font.");
    }

    /// A blurred shadow beneath or inside each glyph, which only shows as far as its colour
    /// is bright.
    fn shadow(
        ui: &mut Ui,
        kind: ShadowKind,
        enabled: &mut bool,
        stored: &mut Option<sbf::Shadow>,
        origins: &mut Origins,
    ) {
        let (label, key, hint) = match kind {
            ShadowKind::Outer => (
                "Shadow",
                "shadow",
                "Draw a blurred copy beneath every glyph",
            ),
            ShadowKind::Inner => (
                "Inner shadow",
                "inner_shadow",
                "Shade the inside of every glyph, as if cut out of the page",
            ),
        };
        let mut shadow = stored.clone().unwrap_or_else(|| Self::default_shadow(kind));
        let mut changed = false;
        let (_, action) = theme::setting_row(ui, label, &origins.state(key), |ui| {
            ui.add_enabled_ui(*enabled, |ui| {
                let mut color = color_from_css(&shadow.color);

                if color_field::color_field(ui, &mut color).changed() {
                    shadow.color = color_to_css(color);
                    changed = true;
                }

                changed |= theme::number_field(
                    ui,
                    DragValue::new(&mut shadow.blur)
                        .range(0..=64)
                        .suffix(" px blur"),
                )
                .changed();
            });

            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                changed |= theme::toggle(ui, enabled).on_hover_text(hint).changed();
            });
        });
        theme::property_row(ui, "", |ui| {
            ui.add_enabled_ui(*enabled, |ui| {
                changed |= theme::pixel_input(
                    ui,
                    &mut shadow.offset_x,
                    -64..=64,
                    "Moves the shadow right, or left when negative",
                );
                changed |= theme::pixel_input(
                    ui,
                    &mut shadow.offset_y,
                    -64..=64,
                    "Moves the shadow down, or up when negative",
                );
            });
        });

        let color = color_from_css(&shadow.color);

        // Beneath a glyph a dark shadow adds no brightness, but inside one it darkens the fill.
        if kind == ShadowKind::Outer
            && *enabled
            && color.r().max(color.g()).max(color.b()) < DARK_SHADOW
        {
            theme::caption(
                ui,
                "A dark shadow barely shows, as the font keeps only brightness.",
            );
        }

        if changed && stored.as_ref() != Some(&shadow) {
            *stored = Some(shadow);
        }

        origins.act(key, action);
        origins.record(key, changed);
    }

    /// The page packs as small as it goes, unless it's limited to a size or made exactly that.
    fn page_size(ui: &mut Ui, layout: &mut sbf::Layout, origins: &mut Origins) {
        let mut limited = !layout.auto;
        let mut changed = false;

        // Only settings someone changed are written, so filling in a size to show is safe.
        if layout.width < 1 || layout.height < 1 {
            layout.width = DEFAULT_PAGE_SIZE;
            layout.height = DEFAULT_PAGE_SIZE;
        }

        let (_, action) = theme::setting_row(ui, "Size", &origins.state("page_size"), |ui| {
            ui.add_enabled_ui(limited, |ui| {
                for side in [&mut layout.width, &mut layout.height] {
                    changed |=
                        theme::number_field(ui, DragValue::new(side).range(1..=8192).suffix(" px"))
                            .changed();
                }
            });

            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                changed |= theme::toggle(ui, &mut limited)
                    .on_hover_text("Keep the page within a size, as some game engines need")
                    .changed();
            });
        });
        theme::property_row(ui, "", |ui| {
            ui.add_enabled_ui(limited, |ui| {
                changed |= theme::segmented(ui, &mut layout.fixed_size, &PAGE_SIZE_MODES);
            });
        });
        layout.auto = !limited;
        origins.act("page_size", action);
        origins.record("page_size", changed);
    }

    /// Glyphs in order in equal cells, like a sprite sheet, rather than packed tightly.
    fn grid(ui: &mut Ui, layout: &mut sbf::Layout, origins: &mut Origins) {
        let mut on = layout.ordered_grid;
        let mut changed = false;
        layout.columns = layout.columns.max(1);

        let (_, action) = theme::setting_row(ui, "Grid", &origins.state("grid_columns"), |ui| {
            ui.add_enabled_ui(on, |ui| {
                changed |= theme::number_field(
                    ui,
                    DragValue::new(&mut layout.columns)
                        .range(1..=256)
                        .suffix(" columns"),
                )
                .changed();
            });

            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                changed |= theme::toggle(ui, &mut on)
                    .on_hover_text(
                        "Glyphs in order in equal cells, for engines that look them up by cell",
                    )
                    .changed();
            });
        });
        layout.ordered_grid = on;
        origins.act("grid_columns", action);
        origins.record("grid_columns", changed);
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
        Self::page_size(ui, layout, origins);
        Self::grid(ui, layout, origins);
        origins.row(ui, "Pages", "pages", |ui| {
            layout.page = layout.page.max(1);

            theme::number_field(ui, DragValue::new(&mut layout.page).range(1..=64))
                .on_hover_text(
                    "How many pages the glyphs are spread over. Playdate fonts have one.",
                )
                .changed()
        });
        let extensions = project.extensions.get_or_insert_default();
        origins.row(ui, "Fractions", "advance_fraction_bits", |ui| {
            theme::number_field(
                ui,
                DragValue::new(&mut extensions.x_fractional)
                    .range(0..=glyphsmith_core::bmfont::MAX_FRACTION_BITS)
                    .suffix(" bits"),
            )
            .on_hover_text(
                "Bits of each advance and kerning amount that are fractions of a pixel, \
                 written as xFpBits for BMFont engines that read it",
            )
            .changed()
        });
        origins.row(ui, "Trim", "trim", |ui| {
            let mut trim = !layout.no_trim;
            let changed = theme::toggle(ui, &mut trim)
                .on_hover_text(
                    "Cut each glyph to its ink, or keep it in a box an em wide and a line tall",
                )
                .changed();
            layout.no_trim = !trim;

            changed
        });

        let metric = project.global_adjust_metric.get_or_insert_default();
        origins.row(ui, "Offset X", "x_offset", |ui| {
            theme::pixel_input(
                ui,
                &mut metric.x_offset,
                -100..=100,
                "Moves every glyph right, or left when negative",
            )
        });
        origins.row(ui, "Offset Y", "y_offset", |ui| {
            theme::pixel_input(
                ui,
                &mut metric.y_offset,
                -100..=100,
                "Moves every glyph down, or up when negative",
            )
        });
        origins.row(ui, "Advance", "x_advance", |ui| {
            theme::pixel_input(
                ui,
                &mut metric.x_advance,
                -100..=100,
                "Space added after every glyph, or taken away when negative",
            )
        });
    }

    /// Edits a solid fill colour. Gradients and patterns become solid once edited.
    /// A choice between one colour, a gradient and a pattern, and what makes up the one
    /// chosen.
    fn paint(
        &mut self,
        ui: &mut Ui,
        fill: &mut Fill,
        enabled: bool,
        origins: &mut Origins,
    ) -> bool {
        let mut changed = false;

        theme::property_row(ui, "", |ui| {
            ui.add_enabled_ui(enabled, |ui| {
                let mut kind = fill.r#type;

                if theme::segmented(ui, &mut kind, &PAINT_KINDS) {
                    // A pattern needs an image before it's anything.
                    if kind == PATTERN_FILL && fill.pattern_texture.is_none() {
                        changed = self.choose_pattern(fill, origins);
                    } else {
                        fill.r#type = kind;
                        changed = true;
                    }
                }
            });
        });

        match fill.r#type {
            GRADIENT_FILL => changed |= Self::gradient(ui, fill, enabled),
            PATTERN_FILL => changed |= self.pattern(ui, fill, enabled, origins),
            _ => {}
        }

        changed
    }

    /// Asks for a PNG to repeat across the glyphs, returning whether one was chosen.
    fn choose_pattern(&mut self, fill: &mut Fill, origins: &mut Origins) -> bool {
        let Some(path) = rfd::FileDialog::new()
            .add_filter("PNG image", &["png"])
            .pick_file()
        else {
            return false;
        };

        let buffer = match fs::read(&path) {
            Ok(bytes) if tiny_skia::Pixmap::decode_png(&bytes).is_ok() => bytes,
            Ok(_) => {
                self.error = Some(format!("{} isn't a PNG image", path.display()));

                return false;
            }
            Err(error) => {
                self.error = Some(format!("could not read {}: {error}", path.display()));

                return false;
            }
        };
        let texture = fill
            .pattern_texture
            .get_or_insert_with(|| sbf::PatternTexture {
                scale: 1.0,
                repetition: PATTERN_REPEATS[0].0.to_owned(),
                ..Default::default()
            });
        texture.buffer = buffer;
        fill.r#type = PATTERN_FILL;
        origins.edits.push(FontEdit::Image(path));

        true
    }

    /// The pattern's image, how large it's drawn and which ways it repeats.
    fn pattern(
        &mut self,
        ui: &mut Ui,
        fill: &mut Fill,
        enabled: bool,
        origins: &mut Origins,
    ) -> bool {
        let mut changed = false;
        let size = fill
            .pattern_texture
            .as_ref()
            .and_then(|texture| tiny_skia::Pixmap::decode_png(&texture.buffer).ok())
            .map_or_else(String::new, |image| {
                format!("{} × {} px", image.width(), image.height())
            });

        theme::property_row(ui, "Image", |ui| {
            ui.add_enabled_ui(enabled, |ui| {
                if ui.button("Choose…").clicked() {
                    changed |= self.choose_pattern(fill, origins);
                }

                ui.label(size);
            });
        });

        let Some(texture) = fill.pattern_texture.as_mut() else {
            return changed;
        };

        theme::property_row(ui, "Scale", |ui| {
            ui.add_enabled_ui(enabled, |ui| {
                changed |= theme::number_field(
                    ui,
                    DragValue::new(&mut texture.scale)
                        .range(0.05..=16.0)
                        .speed(0.01)
                        .suffix("×"),
                )
                .on_hover_text("How large the image is drawn")
                .changed();
            });
        });
        theme::property_row(ui, "Repeat", |ui| {
            ui.add_enabled_ui(enabled, |ui| {
                let mut repeat = PATTERN_REPEATS
                    .iter()
                    .map(|(name, _)| *name)
                    .find(|name| *name == texture.repetition)
                    .unwrap_or(PATTERN_REPEATS[0].0);

                if theme::segmented(ui, &mut repeat, &PATTERN_REPEATS) {
                    texture.repetition = repeat.to_owned();
                    changed = true;
                }
            });
        });

        changed
    }

    /// A gradient's kind, direction and colours.
    fn gradient(ui: &mut Ui, fill: &mut Fill, enabled: bool) -> bool {
        let mut changed = false;

        let gradient = fill
            .gradient
            .get_or_insert_with(|| Self::default_gradient(&fill.color));

        theme::property_row(ui, "Gradient", |ui| {
            ui.add_enabled_ui(enabled, |ui| {
                let mut linear = gradient.r#type == LINEAR_GRADIENT;

                if theme::segmented(ui, &mut linear, &GRADIENT_KINDS) {
                    gradient.r#type = if linear {
                        LINEAR_GRADIENT
                    } else {
                        RADIAL_GRADIENT
                    };
                    changed = true;
                }
            });
        });

        if gradient.r#type == LINEAR_GRADIENT {
            theme::property_row(ui, "Angle", |ui| {
                ui.add_enabled_ui(enabled, |ui| {
                    changed |= theme::number_field(
                        ui,
                        DragValue::new(&mut gradient.angle)
                            .range(0.0..=360.0)
                            .suffix("°"),
                    )
                    .on_hover_text("Which way it runs, clockwise from pointing right")
                    .changed();
                });
            });
        }

        let count = gradient.palette.len();
        let mut removed = None;

        for (index, stop) in gradient.palette.iter_mut().enumerate() {
            let label = if index == 0 { "Colours" } else { "" };

            theme::property_row(ui, label, |ui| {
                ui.add_enabled_ui(enabled, |ui| {
                    let mut color = color_from_css(&stop.color);

                    if color_field::color_field(ui, &mut color).changed() {
                        stop.color = color_to_css(color);
                        changed = true;
                    }

                    let mut percent = stop.offset * 100.0;

                    if theme::number_field(
                        ui,
                        DragValue::new(&mut percent).range(0.0..=100.0).suffix(" %"),
                    )
                    .on_hover_text("Where the colour falls, from the start to the end")
                    .changed()
                    {
                        stop.offset = percent / 100.0;
                        changed = true;
                    }

                    if count > 1
                        && ui
                            .add(theme::icon_button("−"))
                            .on_hover_text("Remove this colour")
                            .clicked()
                    {
                        removed = Some(index);
                    }
                });
            });
        }

        if let Some(index) = removed {
            gradient.palette.remove(index);
            changed = true;
        }

        theme::property_row(ui, "", |ui| {
            ui.add_enabled_ui(enabled, |ui| {
                if ui.button("Add Colour").clicked() {
                    let last = gradient.palette.last().cloned().unwrap_or_default();
                    let id = gradient.palette.iter().map(|stop| stop.id + 1).max();
                    gradient.palette.push(sbf::GradientColor {
                        id: id.unwrap_or(0),
                        offset: 1.0,
                        color: last.color,
                    });
                    changed = true;
                }
            });
        });

        changed
    }

    /// From the colour the fill had, down to a dim grey, since only brightness is kept.
    fn default_gradient(color: &str) -> sbf::Gradient {
        sbf::Gradient {
            r#type: LINEAR_GRADIENT,
            angle: 90.0,
            palette: vec![
                sbf::GradientColor {
                    id: 0,
                    offset: 0.0,
                    color: color.to_owned(),
                },
                sbf::GradientColor {
                    id: 1,
                    offset: 1.0,
                    color: color_to_css(egui::Color32::from_gray(64)),
                },
            ],
        }
    }

    /// The fill's colour, or its gradient as a swatch, where picking a colour makes it solid.
    fn color_button(ui: &mut Ui, fill: &mut Fill) -> bool {
        if fill.r#type == GRADIENT_FILL
            && let Some(gradient) = &fill.gradient
        {
            gradient_swatch(ui, gradient);

            return false;
        }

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

    /// Grey beneath, since a font page keeps only brightness and black adds none there, and
    /// black inside, where it darkens the fill.
    fn default_shadow(kind: ShadowKind) -> sbf::Shadow {
        let gray = match kind {
            ShadowKind::Outer => 128,
            ShadowKind::Inner => 0,
        };

        sbf::Shadow {
            color: color_to_css(egui::Color32::from_gray(gray)),
            blur: 4,
            offset_x: 2,
            offset_y: 2,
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

/// A gradient painted where a colour button would be, left to right.
fn gradient_swatch(ui: &mut Ui, gradient: &sbf::Gradient) {
    const STRIPS: usize = 32;
    let (rect, _) = ui.allocate_exact_size(ui.spacing().interact_size, egui::Sense::hover());
    let mut stops: Vec<(f32, egui::Color32)> = gradient
        .palette
        .iter()
        .map(|stop| (stop.offset, color_from_css(&stop.color)))
        .collect();
    stops.sort_by(|first, second| first.0.total_cmp(&second.0));
    let color_at = |share: f32| {
        let after = stops.iter().position(|(offset, _)| *offset >= share);

        match after {
            Some(0) | None => stops
                .get(after.unwrap_or(stops.len().saturating_sub(1)))
                .map_or(egui::Color32::BLACK, |(_, color)| *color),
            Some(index) => {
                let ((start, from), (end, to)) = (stops[index - 1], stops[index]);
                let blend = (share - start) / (end - start).max(f32::EPSILON);

                from.lerp_to_gamma(to, blend)
            }
        }
    };
    let strip_width = rect.width() / STRIPS as f32;

    for strip in 0..STRIPS {
        let left = rect.left() + strip as f32 * strip_width;
        let strip_rect = egui::Rect::from_min_max(
            egui::pos2(left, rect.top()),
            egui::pos2(left + strip_width + 0.5, rect.bottom()),
        );
        let share = (strip as f32 + 0.5) / STRIPS as f32;
        ui.painter().rect_filled(strip_rect, 0.0, color_at(share));
    }

    ui.painter().rect_stroke(
        rect,
        ui.visuals().widgets.inactive.corner_radius,
        (2.0, ui.visuals().widgets.inactive.bg_fill),
        egui::StrokeKind::Outside,
    );
}

/// Names a screen for people, like `fenix843mm, 416×416` or `a 454×454 screen`.
/// Why the previewed watch doesn't show the font scaled to its screen, when it doesn't.
fn screen_note(set: &FontSet, screen_use: ScreenUse) -> Option<String> {
    match screen_use {
        ScreenUse::BuiltFor => None,
        ScreenUse::Fallback => Some(
            "Not built for the previewed screen, which loads it unscaled. Add the screen to \
             its preset to scale it."
                .to_owned(),
        ),
        ScreenUse::Unused { instead } => Some(match instead {
            Some(index) => format!(
                "The previewed screen loads {} instead.",
                font_title(&set.fonts[index].name)
            ),
            None => "The previewed screen doesn't load this font.".to_owned(),
        }),
    }
}

fn describe_screen(screen: &ReferenceScreen) -> String {
    // A screen named by its size already says it.
    if screen.device.is_empty() || ReferenceScreen::parse_qualified(&screen.device).is_some() {
        screen_name(screen)
    } else {
        format!("{}, {}", screen.device, screen.size_label())
    }
}

/// The font this one takes the settings it doesn't set from.
fn base_font(ui: &mut Ui, set: &FontSet, font: &SetFont, file_edits: &mut Vec<ProjectEdit>) {
    let current = font
        .own_value(&["extends"])
        .and_then(toml::Value::as_str)
        .map(str::to_owned);
    let mut chosen = current.clone();
    // A font can't take settings from itself, even through others.
    let candidates: Vec<&SetFont> = set
        .fonts
        .iter()
        .filter(|other| other.name != font.name && !extends(set, other, &font.name))
        .collect();

    theme::property_row(ui, "Font", |ui| {
        ComboBox::from_id_salt("extends")
            .icon(theme::popup_chevrons)
            .selected_text(chosen.as_deref().map_or("Nothing".to_owned(), font_title))
            .width(ui.available_width())
            .show_ui(ui, |ui| {
                ui.selectable_value(&mut chosen, None, "Nothing");

                for other in candidates {
                    ui.selectable_value(
                        &mut chosen,
                        Some(other.name.clone()),
                        font_title(&other.name),
                    );
                }
            });
    });
    theme::caption(
        ui,
        "A variant takes every setting it doesn't set itself from this font, then from the \
         project's defaults. Use it for a larger or smaller copy of a font.",
    );

    if chosen != current {
        file_edits.push(ProjectEdit::FontValue(
            vec!["extends".to_owned()],
            chosen.map(toml::Value::String),
        ));
    }
}

/// Whether `font` extends `name`, directly or through others.
fn extends(set: &FontSet, font: &SetFont, name: &str) -> bool {
    let mut current = font;

    // Loops are refused when the file is read, so the chain ends.
    for _ in 0..set.fonts.len() {
        let Some(base) = current
            .own_value(&["extends"])
            .and_then(toml::Value::as_str)
        else {
            return false;
        };

        if base == name {
            return true;
        }

        let Some(next) = set.fonts.iter().find(|other| other.name == base) else {
            return false;
        };
        current = next;
    }

    false
}

/// The screen preset the font is designed and scaled with, and what the font changes of it.
fn screens(
    ui: &mut Ui,
    project: &Project,
    context: &FontContext,
    origins: &mut Origins,
    file_edits: &mut Vec<ProjectEdit>,
) {
    let set = context.set;
    let current = origins.font.screens_preset().map(str::to_owned);
    let overrides = origins
        .font
        .value(&["screens"])
        .and_then(toml::Value::as_table);
    let design_override = overrides
        .and_then(|choice| choice.get("design"))
        .and_then(toml::Value::as_str)
        .map(str::to_owned);
    let fallback_override = overrides
        .and_then(|choice| choice.get("fallback"))
        .and_then(toml::Value::as_bool);
    let mut chosen = current.clone();

    let (_, action) = theme::setting_row(ui, "Preset", &origins.state("screens"), |ui| {
        ComboBox::from_id_salt("screens")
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
    origins.act("screens", action);

    if chosen != current {
        let value = chosen
            .map(|preset| screens_value(&preset, design_override.as_deref(), fallback_override));
        file_edits.push(ProjectEdit::FontValue(vec!["screens".to_owned()], value));

        return;
    }

    let Some(preset_name) = current else {
        theme::caption(
            ui,
            "Built once, at its size, for no screen in particular. Pick a preset to design \
             for one screen and scale to others. Presets are made in Project Settings.",
        );

        return;
    };
    let preset = set
        .screen_presets
        .get(&preset_name)
        .cloned()
        .unwrap_or_default();

    if let Some(reference) = reference_screen(project) {
        let others = project.export_screens.len();
        let sizes = match others {
            0 => String::new(),
            1 => " and scaled to 1 other size".to_owned(),
            others => format!(" and scaled to {others} other sizes"),
        };
        theme::caption(
            ui,
            format!(
                "Designed for {}{sizes}. Sizes in this font are pixels on that screen.",
                describe_screen(reference)
            ),
        );
    }

    let mut picked = None;
    let mut toggled = false;
    let mut fallback = fallback_override.unwrap_or(preset.fallback);

    egui::CollapsingHeader::new("Customize for this font")
        .icon(theme::disclosure_chevron)
        .id_salt("customize screens")
        .default_open(design_override.is_some() || fallback_override.is_some())
        .show(ui, |ui| {
            let unset = format!(
                "As the preset, {}",
                preset.design.as_deref().unwrap_or("none")
            );
            picked = theme::property_row(ui, "Design for", |ui| {
                screen_menu(
                    ui,
                    "screens design",
                    design_override.as_deref(),
                    context.screens,
                    Some(&unset),
                )
            });
            toggled = theme::property_row(ui, "", |ui| {
                ui.checkbox(&mut fallback, "Design size is the fallback")
                    .on_hover_text(
                        "Writes the design size into the output folder, which watches \
                         without a folder of their own load. Otherwise it goes in its \
                         screen's own folder.",
                    )
                    .changed()
            });
            theme::caption(ui, "Changes the preset for this font only.");
        });

    if picked.is_none() && !toggled {
        return;
    }

    let design = match picked {
        Some(picked) => picked.filter(|design| Some(design) != preset.design.as_ref()),
        None => design_override,
    };
    let fallback = (fallback != preset.fallback).then_some(fallback);
    file_edits.push(ProjectEdit::FontValue(
        vec!["screens".to_owned()],
        Some(screens_value(&preset_name, design.as_deref(), fallback)),
    ));
}

/// A preset by name, or with the design or fallback the font changes of it.
fn screens_value(preset: &str, design: Option<&str>, fallback: Option<bool>) -> toml::Value {
    if design.is_none() && fallback.is_none() {
        return toml::Value::String(preset.to_owned());
    }

    let mut choice = toml::Table::new();
    choice.insert("use".to_owned(), toml::Value::String(preset.to_owned()));

    if let Some(design) = design {
        choice.insert("design".to_owned(), toml::Value::String(design.to_owned()));
    }

    if let Some(fallback) = fallback {
        choice.insert("fallback".to_owned(), toml::Value::Boolean(fallback));
    }

    toml::Value::Table(choice)
}

/// The files a font writes and the ids `fonts.xml` declares them under.
fn outputs(ui: &mut Ui, set: &FontSet, font: &SetFont, file_edits: &mut Vec<ProjectEdit>) {
    let listed: Vec<(String, String)> = font
        .own_value(&["outputs"])
        .and_then(toml::Value::as_array)
        .map(|outputs| outputs.iter().filter_map(output_entry).collect())
        .unwrap_or_default();
    // Without a list the font writes one file under its own name, edited like a listed one.
    let mut rows = if listed.is_empty() {
        vec![(font.name.clone(), String::new())]
    } else {
        listed
    };
    let mut changed = false;
    let mut removed = None;
    let can_remove = rows.len() > 1;
    let spacing = ui.spacing().item_spacing.x;
    let remove_width = if can_remove {
        REMOVE_BUTTON_WIDTH + spacing
    } else {
        0.0
    };
    let field_width = ((ui.available_width() - remove_width - spacing) / 2.0).max(40.0);

    ui.horizontal(|ui| {
        for heading in ["File", "Id in fonts.xml"] {
            ui.allocate_ui_with_layout(
                egui::vec2(field_width, 16.0),
                Layout::left_to_right(Align::Center),
                |ui| {
                    ui.set_min_width(field_width);
                    ui.label(egui::RichText::new(heading).small());
                },
            );
        }
    });

    for (index, (file, id)) in rows.iter_mut().enumerate() {
        ui.horizontal(|ui| {
            if let Some(typed) =
                theme::committed_text(ui, ("output file", index), file, "file", field_width)
            {
                let typed = typed.trim().trim_end_matches(".fnt").to_owned();

                if !typed.is_empty() {
                    *file = typed;
                    changed = true;
                }
            }

            if let Some(typed) = theme::committed_text(
                ui,
                ("output id", index),
                id,
                &resource_id(file),
                field_width,
            ) {
                *id = typed.trim().to_owned();
                changed = true;
            }

            if can_remove
                && ui
                    .add_sized([REMOVE_BUTTON_WIDTH, 20.0], egui::Button::new("×"))
                    .on_hover_text("Stop writing this file")
                    .clicked()
            {
                removed = Some(index);
            }
        });
    }

    if let Some(index) = removed {
        rows.remove(index);
        changed = true;
    }

    if ui
        .button("Add File")
        .on_hover_text("Write the font under another name too")
        .clicked()
    {
        let taken = |name: &str| rows.iter().any(|(file, _)| file == name);
        let file = (2..)
            .map(|number| format!("{}_{number}", font.name))
            .find(|name| !taken(name))
            .unwrap_or_default();
        rows.push((file, String::new()));
        changed = true;
    }

    theme::caption(
        ui,
        format!(
            "Each file is written to {}/<file>.fnt, and to the folder of every other screen \
             size. A watch face loads it by its id, the file name in PascalCase unless you \
             give one. Two files let one font stand in for two ids, like a small date for \
             both Date and DateLarge.",
            set.output
        ),
    );

    if !changed {
        return;
    }

    let default_only = rows.len() == 1 && rows[0].0 == font.name && rows[0].1.is_empty();
    let value = (!default_only).then(|| {
        toml::Value::Array(
            rows.iter()
                .map(|(file, id)| {
                    if id.is_empty() {
                        return toml::Value::String(file.clone());
                    }

                    let mut output = toml::Table::new();
                    output.insert("file".to_owned(), toml::Value::String(file.clone()));
                    output.insert("id".to_owned(), toml::Value::String(id.clone()));

                    toml::Value::Table(output)
                })
                .collect(),
        )
    });
    file_edits.push(ProjectEdit::FontValue(vec!["outputs".to_owned()], value));
}

/// A listed output as its file and id, the id empty when it's the file's own.
fn output_entry(output: &toml::Value) -> Option<(String, String)> {
    match output {
        toml::Value::String(file) => Some((file.clone(), String::new())),
        toml::Value::Table(output) => Some((
            output.get("file")?.as_str()?.to_owned(),
            output
                .get("id")
                .and_then(toml::Value::as_str)
                .unwrap_or_default()
                .to_owned(),
        )),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use glyphsmith_core::device::DeviceCatalog;

    use super::*;

    #[test]
    fn writes_a_preset_by_name_unless_the_font_changes_it() {
        assert_eq!(
            screens_value("large", None, None),
            toml::Value::String("large".to_owned())
        );

        let changed = screens_value("large", Some("fr965"), Some(false));
        let changed = changed.as_table().unwrap();

        assert_eq!(changed["use"].as_str(), Some("large"));
        assert_eq!(changed["design"].as_str(), Some("fr965"));
        assert_eq!(changed["fallback"].as_bool(), Some(false));
    }

    #[test]
    fn reads_outputs_written_either_way() {
        let mut with_id = toml::Table::new();
        with_id.insert("file".to_owned(), toml::Value::String("big".to_owned()));
        with_id.insert("id".to_owned(), toml::Value::String("Big".to_owned()));

        assert_eq!(
            output_entry(&toml::Value::String("date".to_owned())),
            Some(("date".to_owned(), String::new()))
        );
        assert_eq!(
            output_entry(&toml::Value::Table(with_id)),
            Some(("big".to_owned(), "Big".to_owned()))
        );
    }

    #[test]
    fn finds_fonts_extending_one_through_others() {
        let text = "output = \"fonts\"\n\n[defaults]\ntext = \"1\"\nsize = 10\n\n\
                    [fonts.a]\n\n[fonts.b]\nextends = \"a\"\n\n[fonts.c]\nextends = \"b\"\n";
        let set = FontSet::parse(text, Path::new(""), &DeviceCatalog::default()).unwrap();

        assert!(extends(&set, &set.fonts[2], "a"));
        assert!(!extends(&set, &set.fonts[0], "c"));
    }
}
