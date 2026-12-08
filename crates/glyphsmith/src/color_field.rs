//! A colour swatch with a picker that takes hex, and an eyedropper for taking a colour from
//! anywhere in the window, such as the preview's background image.

use std::sync::{Arc, Mutex, PoisonError};

use eframe::egui::{
    self, Align2, Color32, ColorImage, Context, CursorIcon, FontId, Id, LayerId, Order, Popup,
    PopupCloseBehavior, Pos2, Rect, Response, Sense, StrokeKind, Ui, Vec2, pos2, vec2,
};

use crate::theme;

/// As wide as egui's own colour picker.
const PICKER_WIDTH: f32 = 275.0;
/// Screen pixels across the magnifier, odd so one sits in the middle.
const MAGNIFIER_PIXELS: i64 = 11;
const MAGNIFIER_CELL: f32 = 8.0;
const MAGNIFIER_OFFSET: f32 = 20.0;

/// The latest screenshot while picking, filled in by its callback.
type Screenshot = Arc<Mutex<Option<Arc<ColorImage>>>>;

/// What the eyedropper is doing, kept in the context so any colour field can start it.
#[derive(Clone, Default)]
enum State {
    #[default]
    Idle,
    /// Waiting for a click, to give the colour under it to the field `target`. The frame it
    /// started on is kept, so the click that started it doesn't count.
    Picking {
        target: Id,
        started: u64,
        screenshot: Screenshot,
    },
    /// The colour taken, until its field reads it.
    Picked(Id, Color32),
}

fn state_id() -> Id {
    Id::unique("eyedropper")
}

fn state(context: &Context) -> State {
    context.data(|data| data.get_temp(state_id()).unwrap_or_default())
}

fn set_state(context: &Context, state: State) {
    context.data_mut(|data| data.insert_temp(state_id(), state));
}

/// A colour swatch that opens a picker with a hex field and an eyedropper. The response is marked
/// changed when the colour changed.
pub fn color_field(ui: &mut Ui, color: &mut Color32) -> Response {
    let (rect, mut response) = ui.allocate_exact_size(ui.spacing().interact_size, Sense::click());
    let id = response.id;
    let popup_id = id.with("popup");
    let open = Popup::is_id_open(ui.ctx(), popup_id);

    if ui.is_rect_visible(rect) {
        let visuals = if open {
            &ui.visuals().widgets.open
        } else {
            ui.style().interact(&response)
        };
        let rect = rect.expand(visuals.expansion);
        egui::color_picker::show_color_at(ui.painter(), *color, rect);
        ui.painter().rect_stroke(
            rect,
            visuals.corner_radius,
            (2.0, visuals.bg_fill),
            StrokeKind::Outside,
        );
    }

    Popup::menu(&response)
        .id(popup_id)
        // A fixed width, since a popup keeps the size it once had.
        .width(PICKER_WIDTH)
        // Dragging across the colour area must not close the picker.
        .close_behavior(PopupCloseBehavior::CloseOnClickOutside)
        .show(|ui| {
            ui.spacing_mut().slider_width = PICKER_WIDTH;
            ui.set_max_width(PICKER_WIDTH);

            ui.horizontal(|ui| {
                if hex_field(ui, popup_id.with("hex"), color) {
                    response.mark_changed();
                }

                if eyedropper_button(ui)
                    .on_hover_text(
                        "Pick a colour from anywhere in the window, like the background image",
                    )
                    .clicked()
                {
                    set_state(
                        ui.ctx(),
                        State::Picking {
                            target: id,
                            started: ui.ctx().cumulative_frame_nr(),
                            screenshot: Screenshot::default(),
                        },
                    );
                    // The picker would cover what's being picked from.
                    ui.close();
                }
            });

            if egui::color_picker::color_picker_color32(
                ui,
                color,
                egui::color_picker::Alpha::Opaque,
            ) {
                response.mark_changed();
            }
        });

    if let State::Picked(target, picked) = state(ui.ctx())
        && target == id
    {
        set_state(ui.ctx(), State::Idle);

        if *color != picked {
            *color = picked;
            response.mark_changed();
        }
    }

    response
}

/// A `#rrggbb` field, kept as typed while focused so a half-typed colour isn't overwritten.
fn hex_field(ui: &mut Ui, id: Id, color: &mut Color32) -> bool {
    let mut text: String = ui
        .data(|data| data.get_temp(id))
        .filter(|_| ui.memory(|memory| memory.has_focus(id)))
        .unwrap_or_else(|| color_to_hex(*color));
    // The row is as wide as the colour area below it, with the eyedropper at the end.
    let width = PICKER_WIDTH - ui.spacing().interact_size.y - ui.spacing().item_spacing.x;
    let field = theme::text_field(
        ui,
        egui::TextEdit::singleline(&mut text)
            .id(id)
            .font(egui::TextStyle::Monospace)
            .align(Align2::LEFT_CENTER)
            .min_size(vec2(width, ui.spacing().interact_size.y))
            .desired_width(width),
    );
    let mut changed = false;

    if field.changed()
        && let Some(parsed) = parse_hex(&text)
        && parsed != *color
    {
        *color = parsed;
        changed = true;
    }

    ui.data_mut(|data| data.insert_temp(id, text));

    changed
}

/// A pipette icon button.
fn eyedropper_button(ui: &mut Ui) -> Response {
    let size = Vec2::splat(ui.spacing().interact_size.y);
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());

    if ui.is_rect_visible(rect) {
        let visuals = ui.style().interact(&response);

        if response.hovered() {
            ui.painter()
                .rect_filled(rect, visuals.corner_radius, visuals.bg_fill);
        }

        let icon = rect.shrink(rect.width() * 0.18);
        let point = |x: f32, y: f32| icon.min + vec2(x, y) * icon.size();
        let color = visuals.fg_stroke.color;
        let painter = ui.painter();
        let thin = icon.width() * 0.08;

        // Tip, barrel, collar and bulb, pointing down to the left.
        painter.line_segment([point(0.08, 0.92), point(0.42, 0.58)], (thin, color));
        painter.line_segment([point(0.38, 0.62), point(0.66, 0.34)], (thin * 2.6, color));
        painter.line_segment([point(0.52, 0.28), point(0.72, 0.48)], (thin * 1.6, color));
        painter.circle_filled(point(0.76, 0.24), icon.width() * 0.16, color);
    }

    response
}

fn color_to_hex(color: Color32) -> String {
    format!("#{:02x}{:02x}{:02x}", color.r(), color.g(), color.b())
}

/// Reads `#rgb` or `#rrggbb`, with or without the `#`.
fn parse_hex(text: &str) -> Option<Color32> {
    let digits = text.trim().trim_start_matches('#');

    if ![3, 6].contains(&digits.len()) {
        return None;
    }

    Color32::from_hex(&format!("#{digits}")).ok()
}

/// Waits for the click while picking, showing a magnifier at the cursor. Runs once a frame,
/// after the colour fields.
pub fn update(context: &Context) {
    if let State::Picking {
        target,
        started,
        screenshot,
    } = state(context)
        && context.cumulative_frame_nr() > started
    {
        pick(context, target, &screenshot);
    }
}

fn pick(context: &Context, target: Id, screenshot: &Screenshot) {
    if context.input(|input| input.key_pressed(egui::Key::Escape)) {
        set_state(context, State::Idle);

        return;
    }

    // An invisible layer over everything, so the click picks instead of pressing what's below.
    let clicked = egui::Area::new(state_id().with("layer"))
        .order(Order::Foreground)
        .fixed_pos(Pos2::ZERO)
        .show(context, |ui| {
            let response = ui.allocate_response(context.content_rect().size(), Sense::click());

            response.on_hover_cursor(CursorIcon::Crosshair).clicked()
        })
        .inner;
    let latest = screenshot
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clone();
    let pixels_per_point = context.pixels_per_point();

    if let (Some(image), Some(position)) = (&latest, context.pointer_hover_pos()) {
        // The colour comes from the same frame the magnifier showed.
        if clicked {
            set_state(
                context,
                State::Picked(target, pixel_at(image, position, pixels_per_point)),
            );
            context.request_repaint();

            return;
        }

        draw_magnifier(context, image, position);
    }

    // A fresh screenshot each frame keeps the magnifier following the cursor.
    let slot = Arc::clone(screenshot);
    let repaint = context.clone();
    context.request_screenshot(move |image| {
        *slot.lock().unwrap_or_else(PoisonError::into_inner) = Some(image);
        repaint.request_repaint();
    });
}

/// The pixels around the cursor enlarged beside it, with the one a click takes outlined and its
/// hex value below.
fn draw_magnifier(context: &Context, image: &ColorImage, position: Pos2) {
    let pixels_per_point = context.pixels_per_point();
    let size = MAGNIFIER_PIXELS as f32 * MAGNIFIER_CELL;
    let label_height = 20.0;
    let bounds = context.content_rect();
    // Offset from the cursor, so the magnifier never covers the pixels it shows.
    let mut origin = position + Vec2::splat(MAGNIFIER_OFFSET);

    if origin.x + size > bounds.max.x {
        origin.x = position.x - MAGNIFIER_OFFSET - size;
    }

    if origin.y + size + label_height > bounds.max.y {
        origin.y = position.y - MAGNIFIER_OFFSET - size - label_height;
    }

    let painter = context.layer_painter(LayerId::new(Order::Tooltip, state_id().with("magnifier")));
    let grid = Rect::from_min_size(origin, Vec2::splat(size));
    painter.rect_filled(
        grid.expand(2.0).with_max_y(grid.max.y + label_height),
        4.0,
        Color32::from_gray(24),
    );

    let center_x = (position.x * pixels_per_point) as i64;
    let center_y = (position.y * pixels_per_point) as i64;
    let half = MAGNIFIER_PIXELS / 2;

    for row in 0..MAGNIFIER_PIXELS {
        for column in 0..MAGNIFIER_PIXELS {
            let color = physical_pixel(image, center_x + column - half, center_y + row - half)
                .unwrap_or(Color32::from_gray(24));
            let cell = Rect::from_min_size(
                origin + vec2(column as f32, row as f32) * MAGNIFIER_CELL,
                Vec2::splat(MAGNIFIER_CELL),
            );
            painter.rect_filled(cell, 0.0, color);
        }
    }

    let center = Rect::from_min_size(
        origin + Vec2::splat(half as f32 * MAGNIFIER_CELL),
        Vec2::splat(MAGNIFIER_CELL),
    );
    // Black and white together show on any colour.
    painter.rect_stroke(center, 0.0, (1.0, Color32::BLACK), StrokeKind::Outside);
    painter.rect_stroke(
        center.expand(1.0),
        0.0,
        (1.0, Color32::WHITE),
        StrokeKind::Outside,
    );

    if let Some(color) = physical_pixel(image, center_x, center_y) {
        painter.text(
            pos2(grid.center().x, grid.max.y + label_height / 2.0 + 1.0),
            Align2::CENTER_CENTER,
            color_to_hex(color),
            FontId::monospace(12.0),
            Color32::WHITE,
        );
    }
}

/// The pixel at a position in screen pixels, or `None` outside the image.
fn physical_pixel(image: &ColorImage, x: i64, y: i64) -> Option<Color32> {
    let x = usize::try_from(x).ok().filter(|x| *x < image.width())?;
    let y = usize::try_from(y).ok().filter(|y| *y < image.height())?;

    Some(image.pixels()[y * image.width() + x])
}

/// The pixel under a point, clamped to the image.
fn pixel_at(image: &ColorImage, position: Pos2, pixels_per_point: f32) -> Color32 {
    let x = ((position.x * pixels_per_point) as usize).min(image.width().saturating_sub(1));
    let y = ((position.y * pixels_per_point) as usize).min(image.height().saturating_sub(1));

    image.pixels()[y * image.width() + x]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_short_and_long_hex_with_or_without_hash() {
        let color = Color32::from_rgb(0x77, 0x66, 0x3e);

        assert_eq!(parse_hex(&color_to_hex(color)), Some(color));
        assert_eq!(parse_hex(" 77663E "), Some(color));
        assert_eq!(parse_hex("#fff"), Some(Color32::WHITE));
        assert_eq!(parse_hex("#7766"), None);
        assert_eq!(parse_hex("#77663g"), None);
    }

    #[test]
    fn reads_the_pixel_under_a_point_at_any_scale() {
        let mut pixels = vec![Color32::BLACK; 4 * 4];
        pixels[2 * 4 + 3] = Color32::RED;
        let image = ColorImage::new([4, 4], pixels);

        assert_eq!(pixel_at(&image, Pos2::new(1.5, 1.0), 2.0), Color32::RED);
        assert_eq!(pixel_at(&image, Pos2::new(3.0, 2.0), 1.0), Color32::RED);
        assert_eq!(pixel_at(&image, Pos2::new(99.0, 99.0), 1.0), Color32::BLACK);
    }
}
