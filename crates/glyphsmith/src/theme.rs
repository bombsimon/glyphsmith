//! The look of the studio: the system's UI font, platform-like colours for light and dark mode,
//! and the building blocks inspectors are laid out with.

use std::sync::Arc;

use eframe::egui;
use eframe::egui::epaint::Shadow;
#[cfg(target_os = "macos")]
use eframe::egui::epaint::text::VariationCoords;
use eframe::egui::style::{ScrollStyle, Selection, WidgetVisuals, Widgets};
use eframe::egui::{
    Align, Color32, Context, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, Layout,
    Margin, RichText, Stroke, TextStyle, Theme, Ui, Vec2, Visuals, vec2,
};
#[cfg(not(target_os = "macos"))]
use glyphsmith_core::fontdb;

/// Width of the label column in inspectors, so every control starts at the same place.
pub const LABEL_WIDTH: f32 = 96.0;
/// Space between a sidebar's edge and its contents.
pub const SIDEBAR_MARGIN: Margin = Margin::symmetric(14, 12);
const CONTROL_HEIGHT: f32 = 26.0;
const CONTROL_RADIUS: u8 = 6;
/// The width of every border, part of the gap between nested corners.
const BORDER_WIDTH: u8 = 1;
/// Space inside a menu's border, around its items.
const MENU_PADDING: u8 = 5;
/// Space inside a list's border, around its rows.
const LIST_PADDING: u8 = 3;
/// Space inside a segmented control's border, around the selected segment.
const SEGMENT_PADDING: u8 = 2;
const SEGMENT_RADIUS: u8 = 4;
/// Width of every number field, so values line up in a column like a native inspector.
pub const NUMBER_FIELD_WIDTH: f32 = 72.0;
const FOCUS_RING_WIDTH: f32 = 2.0;
const SLIDER_TRACK_HEIGHT: f32 = 4.0;
const MENU_ITEM_HEIGHT: f32 = 24.0;
const MENU_ITEM_SPACING: f32 = 1.0;
const SWITCH_WIDTH: f32 = 36.0;
const SWITCH_HEIGHT: f32 = 20.0;
const SECTION_SPACING: f32 = 18.0;
const BODY_SIZE: f32 = 13.0;
const SMALL_SIZE: f32 = 11.0;
const SEMIBOLD_FAMILY: &str = "semibold";
const SYSTEM_FONT: &str = "system-ui";
const SYSTEM_FONT_SEMIBOLD: &str = "system-ui-semibold";
const SEMIBOLD_WEIGHT: f32 = 600.0;

/// The corner radius around something rounded by `inner`, `gap` away, so both corners curve
/// around the same centre and the gap stays even through the bend.
const fn concentric(inner: u8, gap: u8) -> u8 {
    inner + gap
}

/// The colours of one appearance, close to the platform's own controls.
struct Palette {
    dark: bool,
    /// Sidebars and the toolbar.
    window: Color32,
    /// Behind the device, set apart from the sidebars like a document.
    canvas: Color32,
    popup: Color32,
    control: Color32,
    control_hovered: Color32,
    control_pressed: Color32,
    control_border: Color32,
    field: Color32,
    field_border: Color32,
    field_border_hovered: Color32,
    separator: Color32,
    text: Color32,
    secondary_text: Color32,
    accent: Color32,
    warning: Color32,
    error: Color32,
}

impl Palette {
    const DARK: Self = Self {
        dark: true,
        window: Color32::from_rgb(0x26, 0x26, 0x27),
        canvas: Color32::from_rgb(0x1A, 0x1A, 0x1B),
        popup: Color32::from_rgb(0x2E, 0x2E, 0x30),
        control: Color32::from_rgb(0x3A, 0x3A, 0x3C),
        control_hovered: Color32::from_rgb(0x46, 0x46, 0x48),
        control_pressed: Color32::from_rgb(0x52, 0x52, 0x55),
        control_border: Color32::TRANSPARENT,
        field: Color32::from_rgb(0x1E, 0x1E, 0x1F),
        field_border: Color32::from_rgb(0x3E, 0x3E, 0x41),
        field_border_hovered: Color32::from_rgb(0x52, 0x52, 0x56),
        separator: Color32::from_rgb(0x3A, 0x3A, 0x3C),
        text: Color32::from_rgb(0xE8, 0xE8, 0xEA),
        secondary_text: Color32::from_rgb(0x98, 0x98, 0x9D),
        accent: Color32::from_rgb(0x0A, 0x84, 0xFF),
        warning: Color32::from_rgb(0xFF, 0x9F, 0x0A),
        error: Color32::from_rgb(0xFF, 0x45, 0x3A),
    };

    const LIGHT: Self = Self {
        dark: false,
        window: Color32::from_rgb(0xF3, 0xF3, 0xF4),
        canvas: Color32::from_rgb(0xE3, 0xE3, 0xE6),
        popup: Color32::from_rgb(0xFB, 0xFB, 0xFC),
        control: Color32::WHITE,
        control_hovered: Color32::from_rgb(0xF2, 0xF2, 0xF4),
        control_pressed: Color32::from_rgb(0xE2, 0xE2, 0xE6),
        control_border: Color32::from_rgb(0xD0, 0xD0, 0xD4),
        field: Color32::WHITE,
        field_border: Color32::from_rgb(0xD0, 0xD0, 0xD4),
        field_border_hovered: Color32::from_rgb(0xB4, 0xB4, 0xBA),
        separator: Color32::from_rgb(0xDA, 0xDA, 0xDE),
        text: Color32::from_rgb(0x1D, 0x1D, 0x1F),
        secondary_text: Color32::from_rgb(0x6E, 0x6E, 0x73),
        accent: Color32::from_rgb(0x00, 0x7A, 0xFF),
        warning: Color32::from_rgb(0xB2, 0x50, 0x00),
        error: Color32::from_rgb(0xD7, 0x00, 0x15),
    };

    fn widget(&self, fill: Color32, border: Color32) -> WidgetVisuals {
        WidgetVisuals {
            bg_fill: fill,
            weak_bg_fill: fill,
            bg_stroke: Stroke::new(f32::from(BORDER_WIDTH), border),
            corner_radius: CornerRadius::same(CONTROL_RADIUS),
            fg_stroke: Stroke::new(1.0, self.text),
            expansion: 0.0,
        }
    }

    fn visuals(&self) -> Visuals {
        let base = if self.dark {
            Visuals::dark()
        } else {
            Visuals::light()
        };
        let mut noninteractive = self.widget(self.window, self.separator);
        noninteractive.fg_stroke = Stroke::new(1.0, self.text);

        Visuals {
            widgets: Widgets {
                noninteractive,
                inactive: self.widget(self.control, self.control_border),
                hovered: self.widget(self.control_hovered, self.control_border),
                active: self.widget(self.control_pressed, self.control_border),
                open: self.widget(self.control_hovered, self.control_border),
            },
            selection: Selection {
                bg_fill: self
                    .accent
                    .gamma_multiply(if self.dark { 0.45 } else { 0.25 }),
                stroke: Stroke::new(1.0, self.text),
            },
            weak_text_color: Some(self.secondary_text),
            hyperlink_color: self.accent,
            faint_bg_color: self.control.gamma_multiply(0.5),
            extreme_bg_color: self.field,
            text_edit_bg_color: Some(self.field),
            warn_fg_color: self.warning,
            error_fg_color: self.error,
            window_corner_radius: CornerRadius::same(10),
            menu_corner_radius: CornerRadius::same(concentric(
                CONTROL_RADIUS,
                MENU_PADDING + BORDER_WIDTH,
            )),
            window_fill: self.popup,
            window_stroke: Stroke::new(f32::from(BORDER_WIDTH), self.separator),
            window_shadow: Shadow {
                offset: [0, 8],
                blur: 24,
                spread: 0,
                color: Color32::from_black_alpha(if self.dark { 110 } else { 40 }),
            },
            popup_shadow: Shadow {
                offset: [0, 4],
                blur: 14,
                spread: 0,
                color: Color32::from_black_alpha(if self.dark { 90 } else { 30 }),
            },
            panel_fill: self.window,
            slider_trailing_fill: true,
            ..base
        }
    }

    fn style(&self) -> egui::Style {
        let mut style = egui::Style {
            visuals: self.visuals(),
            ..Default::default()
        };
        let spacing = &mut style.spacing;
        spacing.item_spacing = vec2(8.0, 8.0);
        spacing.button_padding = vec2(10.0, 4.0);
        spacing.interact_size = vec2(40.0, CONTROL_HEIGHT);
        spacing.menu_margin = Margin::same(MENU_PADDING as i8);
        spacing.window_margin = Margin::same(12);
        spacing.icon_width = 16.0;
        spacing.icon_width_inner = 9.0;
        spacing.icon_spacing = 6.0;
        spacing.slider_width = 120.0;
        spacing.combo_width = 120.0;
        spacing.scroll = ScrollStyle::floating();

        let proportional = |size| FontId::new(size, FontFamily::Proportional);
        style.text_styles = [
            (TextStyle::Small, proportional(SMALL_SIZE)),
            (TextStyle::Body, proportional(BODY_SIZE)),
            (TextStyle::Button, proportional(BODY_SIZE)),
            (TextStyle::Heading, semibold(BODY_SIZE)),
            (
                TextStyle::Monospace,
                FontId::new(BODY_SIZE - 1.0, FontFamily::Monospace),
            ),
        ]
        .into();

        style
    }
}

/// Applies the system font and both appearances. Which one shows follows the system setting.
pub fn install(context: &Context) {
    install_system_font(context);
    context.set_style_of(Theme::Dark, Palette::DARK.style());
    context.set_style_of(Theme::Light, Palette::LIGHT.style());
}

fn palette(ui: &Ui) -> &'static Palette {
    if ui.visuals().dark_mode {
        &Palette::DARK
    } else {
        &Palette::LIGHT
    }
}

/// A button opening a menu whose items are padded like those of a dropdown.
pub fn menu_button<'a, R>(
    ui: &mut Ui,
    atoms: impl egui::IntoAtoms<'a>,
    add_contents: impl FnOnce(&mut Ui) -> R,
) -> egui::Response {
    let config = egui::containers::menu::MenuConfig::new().style(menu_style);

    egui::containers::menu::MenuButton::new(atoms)
        .config(config)
        .ui(ui, add_contents)
        .0
}

/// A menu opened by right-clicking `response`, looking like the app's other menus.
pub fn context_menu(response: &egui::Response, add_contents: impl FnOnce(&mut Ui)) {
    egui::Popup::context_menu(response)
        .style(menu_style)
        .show(add_contents);
}

/// An item of a menu opening another menu beside it.
pub fn submenu_button<'a, R>(
    ui: &mut Ui,
    atoms: impl egui::IntoAtoms<'a>,
    add_contents: impl FnOnce(&mut Ui) -> R,
) -> egui::Response {
    let config = egui::containers::menu::MenuConfig::new().style(menu_style);

    egui::containers::menu::SubMenuButton::new(atoms)
        .config(config)
        .ui(ui, add_contents)
        .0
}

/// egui's menu look, keeping the app's button padding, which egui shrinks to almost nothing.
///
/// Items sit closer than other controls, or a menu's rows spread apart like a form's.
fn menu_style(style: &mut egui::Style) {
    let button_padding = style.spacing.button_padding;
    egui::containers::menu::menu_style(style);
    style.spacing.button_padding = button_padding;
    style.spacing.item_spacing.y = MENU_ITEM_SPACING;
    style.spacing.interact_size.y = MENU_ITEM_HEIGHT;
}

/// The colour behind the device preview.
pub fn canvas_color(ui: &Ui) -> Color32 {
    palette(ui).canvas
}

pub fn accent_color(ui: &Ui) -> Color32 {
    palette(ui).accent
}

pub fn secondary_text_color(ui: &Ui) -> Color32 {
    palette(ui).secondary_text
}

pub fn semibold(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name(SEMIBOLD_FAMILY.into()))
}

/// The one button that does what the window is for, filled with the accent colour.
pub fn primary_button(ui: &Ui, text: &str) -> egui::Button<'static> {
    egui::Button::new(RichText::new(text).color(Color32::WHITE))
        .fill(accent_color(ui))
        .stroke(Stroke::NONE)
}

/// A square button showing a symbol, like the + and − under a list.
pub fn icon_button(symbol: &str) -> egui::Button<'static> {
    egui::Button::new(RichText::new(symbol).size(BODY_SIZE + 2.0))
        .min_size(Vec2::splat(CONTROL_HEIGHT))
}

/// A symbol painted on a button, since the interface font may lack it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Icon {
    /// A diskette.
    Save,
    /// An arrow turning back to the left.
    Undo,
    /// An arrow turning back to the right.
    Redo,
}

impl Icon {
    fn paint(self, painter: &egui::Painter, center: egui::Pos2, color: Color32) {
        let stroke = Stroke::new(1.4, color);

        match self {
            Self::Save => paint_diskette(painter, center, stroke),
            Self::Undo => paint_turning_arrow(painter, center, 1.0, stroke),
            Self::Redo => paint_turning_arrow(painter, center, -1.0, stroke),
        }
    }
}

/// A square button with a painted symbol, read out as `label`.
pub fn painted_button(ui: &mut Ui, icon: Icon, label: &str) -> egui::Response {
    let response = ui.add(icon_button(""));
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, ui.is_enabled(), label));

    if ui.is_rect_visible(response.rect) {
        let color = ui.style().interact(&response).fg_stroke.color;
        icon.paint(ui.painter(), response.rect.center(), color);
    }

    response
}

/// An outline with a cut corner, the shutter at the top and the label at the bottom.
fn paint_diskette(painter: &egui::Painter, center: egui::Pos2, stroke: Stroke) {
    let line = |points: &[(f32, f32)]| -> Vec<egui::Pos2> {
        points.iter().map(|(x, y)| center + vec2(*x, *y)).collect()
    };

    painter.add(egui::Shape::closed_line(
        line(&[
            (-5.5, -5.5),
            (3.0, -5.5),
            (5.5, -3.0),
            (5.5, 5.5),
            (-5.5, 5.5),
        ]),
        stroke,
    ));
    painter.line(
        line(&[(-2.5, -5.5), (-2.5, -2.0), (2.0, -2.0), (2.0, -5.5)]),
        stroke,
    );
    painter.line(
        line(&[(-3.0, 5.5), (-3.0, 1.0), (3.0, 1.0), (3.0, 5.5)]),
        stroke,
    );
}

/// An arrow pointing left that bends back below itself, mirrored when `direction` is -1.
fn paint_turning_arrow(
    painter: &egui::Painter,
    center: egui::Pos2,
    direction: f32,
    stroke: Stroke,
) {
    let point = |x: f32, y: f32| center + vec2(direction * x, y);
    let radius = 3.0;
    let bend = (0..=12).map(|step| {
        let angle = std::f32::consts::PI * step as f32 / 12.0;

        point(2.0 + radius * angle.sin(), 1.0 - radius * angle.cos())
    });
    let shaft = std::iter::once(point(-5.0, -2.0))
        .chain(bend)
        .chain([point(-2.0, 4.0)])
        .collect();

    painter.line(shaft, stroke);
    painter.line(
        vec![point(-2.0, -5.0), point(-5.0, -2.0), point(-2.0, 1.0)],
        stroke,
    );
}

/// An on and off switch, as macOS uses for turning a group of settings on.
pub fn toggle(ui: &mut Ui, on: &mut bool) -> egui::Response {
    let size = vec2(SWITCH_WIDTH, SWITCH_HEIGHT);
    let (rect, mut response) = ui.allocate_exact_size(size, egui::Sense::click());

    if response.clicked() {
        *on = !*on;
        response.mark_changed();
    }

    response
        .widget_info(|| egui::WidgetInfo::selected(egui::Role::Switch, ui.is_enabled(), *on, ""));

    if ui.is_rect_visible(rect) {
        let how_on = ui.ctx().animate_bool_responsive(response.id, *on);
        let off_fill = ui.visuals().widgets.inactive.bg_fill;
        let off_fill = if response.hovered() {
            ui.visuals().widgets.hovered.bg_fill
        } else {
            off_fill
        };
        let fill = off_fill.lerp_to_gamma(accent_color(ui), how_on);
        let radius = rect.height() / 2.0;
        let painter = ui.painter();
        painter.rect(
            rect,
            radius,
            fill,
            ui.visuals().widgets.inactive.bg_stroke,
            egui::StrokeKind::Inside,
        );

        let knob_x = egui::lerp((rect.left() + radius)..=(rect.right() - radius), how_on);
        let knob_center = egui::pos2(knob_x, rect.center().y);
        painter.circle_filled(
            knob_center + vec2(0.0, 0.5),
            radius - 1.5,
            Color32::from_black_alpha(50),
        );
        painter.circle_filled(knob_center, radius - 2.0, Color32::WHITE);
    }

    response
}

/// Mutually exclusive options in one track, sharing the width left in the row equally,
/// like a macOS segmented control.
pub fn segmented<T: PartialEq + Copy>(ui: &mut Ui, value: &mut T, options: &[(T, &str)]) -> bool {
    const GAP: f32 = 2.0;
    let inset = f32::from(SEGMENT_PADDING + BORDER_WIDTH);
    // As tall as a button, with the selected segment the same distance from every edge.
    let segment_height = CONTROL_HEIGHT - 2.0 * inset;
    let mut changed = false;

    egui::Frame::new()
        .fill(ui.visuals().widgets.inactive.weak_bg_fill)
        .stroke(ui.visuals().widgets.inactive.bg_stroke)
        .corner_radius(concentric(SEGMENT_RADIUS, SEGMENT_PADDING + BORDER_WIDTH))
        .inner_margin(Margin::same(SEGMENT_PADDING as i8))
        .show(ui, |ui| {
            // Measured inside the track, so its border and inset never widen the sidebar.
            let (row, track) = ui.allocate_exact_size(
                egui::vec2(ui.available_width(), segment_height),
                egui::Sense::hover(),
            );
            let count = options.len().max(1) as f32;
            let width = (row.width() - GAP * (count - 1.0)) / count;

            for (index, (option, label)) in options.iter().enumerate() {
                // Edges rounded to whole pixels, so the last segment ends flush with the track.
                let left = (row.left() + index as f32 * (width + GAP)).round();
                let right = if index + 1 == options.len() {
                    row.right()
                } else {
                    (row.left() + index as f32 * (width + GAP) + width).round()
                };
                let rect = egui::Rect::from_x_y_ranges(left..=right, row.y_range());
                // From the track's own id, as controls in the same scope would share the scope's.
                let response = ui.interact(rect, track.id.with(index), egui::Sense::click());
                let selected = *value == *option;
                let visuals = ui.visuals();
                let fill = if selected {
                    Some(visuals.selection.bg_fill)
                } else if response.hovered() {
                    Some(visuals.widgets.hovered.weak_bg_fill)
                } else {
                    None
                };
                let text_color = if selected {
                    visuals.selection.stroke.color
                } else {
                    visuals.widgets.inactive.text_color()
                };

                if let Some(fill) = fill {
                    ui.painter()
                        .rect_filled(rect, CornerRadius::same(SEGMENT_RADIUS), fill);
                }

                // Every label is laid out alike and centred on the segment, so selecting one
                // never shifts it against the others.
                let galley = egui::WidgetText::from(*label).into_galley(
                    ui,
                    Some(egui::TextWrapMode::Truncate),
                    rect.width() - 8.0,
                    TextStyle::Button,
                );
                let position = rect.center() - galley.size() / 2.0;
                ui.painter().galley(position, galley, text_color);

                if response.clicked() && !selected {
                    *value = *option;
                    changed = true;
                }
            }
        });

    changed
}

/// A titled group of settings, set apart from the one above it.
pub fn section<R>(ui: &mut Ui, title: &str, add_contents: impl FnOnce(&mut Ui) -> R) -> R {
    if ui.min_rect().height() > 0.0 && ui.cursor().top() > ui.min_rect().top() {
        ui.add_space(SECTION_SPACING / 2.0);
        ui.separator();
        ui.add_space(SECTION_SPACING / 2.0 - ui.spacing().item_spacing.y);
    }

    ui.label(RichText::new(title).text_style(TextStyle::Heading));

    add_contents(ui)
}

/// Draws what `add_contents` adds as inset fields to type into, set apart from buttons.
///
/// Fields are darker than the window with a thin border, and an accent ring while focused.
pub fn field<R>(ui: &mut Ui, add_contents: impl FnOnce(&mut Ui) -> R) -> R {
    ui.scope(|ui| {
        let palette = palette(ui);
        let visuals = ui.visuals_mut();

        for (state, border) in [
            (&mut visuals.widgets.inactive, palette.field_border),
            (&mut visuals.widgets.hovered, palette.field_border_hovered),
            (&mut visuals.widgets.active, palette.field_border_hovered),
        ] {
            state.bg_fill = palette.field;
            state.weak_bg_fill = palette.field;
            state.bg_stroke = Stroke::new(1.0, border);
        }

        visuals.selection.stroke =
            Stroke::new(FOCUS_RING_WIDTH, palette.accent.gamma_multiply(0.8));

        add_contents(ui)
    })
    .inner
}

/// A number to drag or type, as a field as wide as every other.
pub fn number_field(ui: &mut Ui, value: egui::DragValue<'_>) -> egui::Response {
    field(ui, |ui| {
        ui.add_sized([NUMBER_FIELD_WIDTH, CONTROL_HEIGHT], value)
    })
}

/// A text field drawn inset, like every other field.
pub fn text_field(ui: &mut Ui, edit: egui::TextEdit<'_>) -> egui::Response {
    field(ui, |ui| ui.add(edit))
}

/// A slider with its value typed in a field beside it, like other numbers.
///
/// Drawn like a macOS slider: a thin track filled up to a round light knob.
pub fn slider_field<Num: egui::emath::Numeric>(
    ui: &mut Ui,
    value: &mut Num,
    range: std::ops::RangeInclusive<Num>,
) -> egui::Response {
    let palette = palette(ui);
    let slider = ui.scope(|ui| {
        ui.spacing_mut().slider_rail_height = SLIDER_TRACK_HEIGHT;
        let visuals = ui.visuals_mut();
        visuals.selection.bg_fill = palette.accent;
        visuals.widgets.inactive.bg_fill = palette.control;

        // egui's own handle hides under the knob painted below.
        for state in [
            &mut visuals.widgets.inactive,
            &mut visuals.widgets.hovered,
            &mut visuals.widgets.active,
        ] {
            state.fg_stroke = Stroke::NONE;
        }

        ui.add(egui::Slider::new(value, range.clone()).show_value(false))
    });
    let slider = slider.inner;
    let (start, end) = (range.start().to_f64(), range.end().to_f64());
    let fraction = if end > start {
        ((value.to_f64() - start) / (end - start)).clamp(0.0, 1.0) as f32
    } else {
        0.0
    };
    // Where egui places its handle: inset by the handle's radius at both ends.
    let radius = slider.rect.height() / 2.5;
    let track = slider.rect.x_range().shrink(radius);
    let center = egui::pos2(egui::lerp(track, fraction), slider.rect.center().y);
    let knob = if slider.is_pointer_button_down_on() {
        palette.control_pressed.lerp_to_gamma(Color32::WHITE, 0.7)
    } else {
        Color32::from_gray(0xF2)
    };
    let painter = ui.painter();
    painter.circle_filled(
        center + vec2(0.0, 0.5),
        radius,
        Color32::from_black_alpha(60),
    );
    painter.circle(
        center,
        radius - 0.5,
        knob,
        Stroke::new(0.5, Color32::from_black_alpha(40)),
    );

    let typed = number_field(ui, egui::DragValue::new(value).range(range));

    slider | typed
}

/// The up and down chevrons of a macOS pop-up button, in place of egui's solid triangle.
pub fn popup_chevrons(ui: &Ui, rect: egui::Rect, visuals: &WidgetVisuals, _open: bool) {
    let center = rect.center();
    let half_width = 3.5;
    let height = 2.5;
    let gap = 1.5;
    let stroke = Stroke::new(1.4, visuals.fg_stroke.color);
    let painter = ui.painter();

    painter.line(
        vec![
            egui::pos2(center.x - half_width, center.y - gap),
            egui::pos2(center.x, center.y - gap - height),
            egui::pos2(center.x + half_width, center.y - gap),
        ],
        stroke,
    );
    painter.line(
        vec![
            egui::pos2(center.x - half_width, center.y + gap),
            egui::pos2(center.x, center.y + gap + height),
            egui::pos2(center.x + half_width, center.y + gap),
        ],
        stroke,
    );
}

/// A thin chevron that turns from pointing right to down as a disclosure opens, like the
/// disclosures of a macOS inspector.
pub fn disclosure_chevron(ui: &mut Ui, openness: f32, response: &egui::Response) {
    let visuals = ui.style().interact(response);
    let center = response.rect.center();
    let half = 3.5;
    let angle = openness * std::f32::consts::FRAC_PI_2;
    let rotation = egui::emath::Rot2::from_angle(angle);
    let points = [
        vec2(-half / 2.0, -half),
        vec2(half / 2.0, 0.0),
        vec2(-half / 2.0, half),
    ]
    .map(|offset| center + rotation * offset)
    .to_vec();

    ui.painter()
        .line(points, Stroke::new(1.5, visuals.fg_stroke.color));
}

/// What an empty list says, as tall as the rows it would hold so the box keeps its size.
pub fn list_placeholder(ui: &mut Ui, text: &str, row_height: f32) {
    ui.horizontal(|ui| {
        ui.set_min_height(row_height);
        ui.add_space(ui.spacing().button_padding.x - ui.spacing().item_spacing.x);
        ui.label(RichText::new(text).color(secondary_text_color(ui)));
    });
}

/// The inset box a list of rows sits in, like the fonts or texts in a sidebar.
pub fn list_frame(ui: &Ui) -> egui::Frame {
    egui::Frame::new()
        .fill(ui.visuals().extreme_bg_color)
        .stroke(ui.visuals().widgets.noninteractive.bg_stroke)
        .corner_radius(concentric(CONTROL_RADIUS, LIST_PADDING + BORDER_WIDTH))
        .inner_margin(LIST_PADDING as i8)
}

/// A property row with a whole pixel value, returning whether it changed.
pub fn pixel_field(
    ui: &mut Ui,
    label: &str,
    value: &mut i32,
    range: std::ops::RangeInclusive<i32>,
    hint: &str,
) -> bool {
    property_row(ui, label, |ui| pixel_input(ui, value, range, hint))
}

/// A number of pixels to drag or type, returning whether it changed.
pub fn pixel_input(
    ui: &mut Ui,
    value: &mut i32,
    range: std::ops::RangeInclusive<i32>,
    hint: &str,
) -> bool {
    number_field(ui, egui::DragValue::new(value).range(range).suffix(" px"))
        .on_hover_text(hint)
        .changed()
}

/// A setting with its name in the label column and its controls after it.
pub fn property_row<R>(ui: &mut Ui, label: &str, add_contents: impl FnOnce(&mut Ui) -> R) -> R {
    ui.horizontal(|ui| {
        ui.allocate_ui_with_layout(
            vec2(LABEL_WIDTH, CONTROL_HEIGHT),
            Layout::left_to_right(Align::Center),
            |ui| {
                ui.set_min_width(LABEL_WIDTH);
                ui.label(RichText::new(label).color(secondary_text_color(ui)));
            },
        );

        add_contents(ui)
    })
    .inner
}

/// Where a font's value for a setting comes from, as its row shows it.
pub struct SettingState {
    /// The font sets the value itself.
    pub own: bool,
    /// The value comes from `[defaults]`.
    pub from_defaults: bool,
    /// The menu offers to make the value the default, which the defaults themselves don't.
    pub offer_default: bool,
    /// Says where the value comes from, shown on hover.
    pub hover: String,
}

/// What a setting's right-click menu was asked to do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SettingAction {
    /// Take the value from where the font inherits it again.
    Reset,
    /// Make the font's value the one every font takes unless it sets its own.
    MakeDefault,
    RemoveDefault,
}

/// A property row for a setting a font can take from elsewhere, returning its controls'
/// result and what its menu was asked to do.
///
/// A value of the font's own shows its name in full colour with a dot. Right-clicking the
/// name offers to reset it or make it the default.
pub fn setting_row<R>(
    ui: &mut Ui,
    label: &str,
    state: &SettingState,
    add_contents: impl FnOnce(&mut Ui) -> R,
) -> (R, Option<SettingAction>) {
    let mut action = None;
    let inner = ui
        .horizontal(|ui| {
            ui.allocate_ui_with_layout(
                vec2(LABEL_WIDTH, CONTROL_HEIGHT),
                Layout::left_to_right(Align::Center),
                |ui| {
                    ui.set_min_width(LABEL_WIDTH);
                    action = setting_label(ui, label, state);
                },
            );

            add_contents(ui)
        })
        .inner;

    (inner, action)
}

/// A setting's name, marked when the font sets it itself, returning what its menu was asked
/// to do.
pub fn setting_label(ui: &mut Ui, label: &str, state: &SettingState) -> Option<SettingAction> {
    let text = if state.own {
        RichText::new(format!("{label} •"))
    } else {
        RichText::new(label).color(secondary_text_color(ui))
    };
    let response = ui
        .add(egui::Label::new(text).sense(egui::Sense::click()))
        .on_hover_text(&state.hover);
    let mut action = None;

    if state.own || state.from_defaults {
        context_menu(&response, |ui| {
            if state.own {
                if ui.button("Reset").clicked() {
                    action = Some(SettingAction::Reset);
                }

                if state.offer_default
                    && ui
                        .button("Set as Default for Every Font")
                        .on_hover_text(
                            "Moves the value into [defaults], for fonts without their own",
                        )
                        .clicked()
                {
                    action = Some(SettingAction::MakeDefault);
                }
            }

            if state.from_defaults && ui.button("Remove from Defaults").clicked() {
                action = Some(SettingAction::RemoveDefault);
            }
        });
    }

    action
}

/// A one-line text field `width` wide that hands back what was typed once editing ends, with
/// Return or by leaving the field, rather than on every keystroke.
///
/// Until then it keeps its own text, so a half-typed name never reaches the project.
pub fn committed_text(
    ui: &mut Ui,
    id_salt: impl std::hash::Hash + std::fmt::Debug,
    current: &str,
    hint: &str,
    width: f32,
) -> Option<String> {
    let id = ui.make_persistent_id(id_salt);

    committed_edit(ui, id, current, |ui, text| {
        field(ui, |ui| {
            ui.add(
                egui::TextEdit::singleline(text)
                    .id(id)
                    .hint_text(hint)
                    .desired_width(width),
            )
        })
    })
}

fn committed_edit(
    ui: &mut Ui,
    id: egui::Id,
    current: &str,
    field: impl FnOnce(&mut Ui, &mut String) -> egui::Response,
) -> Option<String> {
    let mut text = ui
        .data(|data| data.get_temp::<String>(id))
        .unwrap_or_else(|| current.to_owned());
    let response = field(ui, &mut text);

    if response.lost_focus() {
        ui.data_mut(|data| data.remove::<String>(id));

        return (text != current).then_some(text);
    }

    if response.has_focus() {
        ui.data_mut(|data| data.insert_temp(id, text));
    } else {
        ui.data_mut(|data| data.remove::<String>(id));
    }

    None
}

/// A short explanation in small secondary text, wrapped to the sidebar.
pub fn caption(ui: &mut Ui, text: impl Into<String>) {
    ui.label(
        RichText::new(text.into())
            .small()
            .color(secondary_text_color(ui)),
    );
}

/// Secondary text centred in the space left, for panels with nothing to show yet.
pub fn placeholder(ui: &mut Ui, text: &str) {
    ui.add_space(24.0);
    ui.vertical_centered(|ui| {
        ui.label(RichText::new(text).color(secondary_text_color(ui)));
    });
}

/// Puts the system's UI font first, with egui's own fonts behind it for symbols it lacks.
fn install_system_font(context: &Context) {
    let Some((regular, semibold)) = system_font() else {
        // egui's bundled font is still better than no text.
        return;
    };

    let mut definitions = FontDefinitions::default();
    let fallbacks = definitions
        .families
        .get(&FontFamily::Proportional)
        .cloned()
        .unwrap_or_default();

    for (name, data) in [(SYSTEM_FONT, regular), (SYSTEM_FONT_SEMIBOLD, semibold)] {
        definitions
            .font_data
            .insert(name.to_owned(), Arc::new(data));
    }

    let family_starting_with = |first: &str| {
        std::iter::once(first.to_owned())
            .chain(fallbacks.iter().cloned())
            .collect::<Vec<_>>()
    };
    definitions
        .families
        .insert(FontFamily::Proportional, family_starting_with(SYSTEM_FONT));
    definitions.families.insert(
        FontFamily::Name(SEMIBOLD_FAMILY.into()),
        family_starting_with(SYSTEM_FONT_SEMIBOLD),
    );
    context.set_fonts(definitions);
}

/// San Francisco, a variable font with every weight in one file.
#[cfg(target_os = "macos")]
fn system_font() -> Option<(FontData, FontData)> {
    const PATH: &str = "/System/Library/Fonts/SFNS.ttf";
    let bytes: Arc<Vec<u8>> = Arc::new(std::fs::read(PATH).ok()?);
    let at_weight = |weight: f32| {
        let mut data = FontData::from_blob(bytes.clone(), 0);
        data.tweak.coords = VariationCoords::new([(b"wght", weight)]);

        data
    };

    Some((at_weight(400.0), at_weight(SEMIBOLD_WEIGHT)))
}

/// Segoe UI on Windows, and the desktop's usual sans-serif on Linux.
#[cfg(not(target_os = "macos"))]
fn system_font() -> Option<(FontData, FontData)> {
    const FAMILIES: [&str; 5] = [
        "Segoe UI",
        "Cantarell",
        "Ubuntu",
        "Noto Sans",
        "DejaVu Sans",
    ];
    let database = glyphsmith_core::installed_fonts::system_fonts();
    let load = |family: &str, weight: u16| {
        let id = database.query(&fontdb::Query {
            families: &[fontdb::Family::Name(family)],
            weight: fontdb::Weight(weight),
            ..Default::default()
        })?;

        database.with_face_data(id, |data, index| {
            FontData::from_blob(Arc::new(data.to_vec()), index)
        })
    };

    FAMILIES.iter().find_map(|family| {
        let regular = load(family, 400)?;
        let semibold = load(family, SEMIBOLD_WEIGHT as u16).unwrap_or_else(|| regular.clone());

        Some((regular, semibold))
    })
}
