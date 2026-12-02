//! The device screen with text drawn from the built font, the way the watch draws it.

use std::collections::HashMap;
use std::path::Path;

use egui::{
    Color32, ColorImage, ComboBox, Popup, PopupCloseBehavior, Pos2, Rect, Sense, Stroke,
    StrokeKind, TextureHandle, TextureOptions, Ui, Vec2, pos2, vec2,
};
use glyphsmith_core::bmfont::BitmapFont;
use glyphsmith_core::device::{Device, DeviceCatalog, DeviceSource, ScreenShape};

use crate::atlas::BuiltFont;
use crate::text_input::matches_search;

/// Space around the screen when a device has no artwork to frame it.
const BARE_SCREEN_MARGIN: f32 = 24.0;
const MIN_ZOOM: f32 = 0.25;
const MAX_ZOOM: f32 = 4.0;
/// Fitting never enlarges past real size, where screen pixels match the watch.
const MAX_FITTED_ZOOM: f32 = 1.0;
const PREFERRED_DEVICE: &str = "fenix843mm";
const PREFERRED_GENERIC_SCREEN: &str = "round-454x454";
/// Enough segments for the round mask's edge to look smooth at any zoom.
const ROUND_MASK_SEGMENTS: usize = 256;
const MAX_CUSTOM_SIDE: u32 = 2000;
const SELECTION_COLOR: Color32 = Color32::from_rgb(240, 190, 60);

/// Horizontal alignment, matching `Graphics.TEXT_JUSTIFY_*` on the watch.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Justify {
    Left,
    Center,
    Right,
}

impl Justify {
    const ALL: [Self; 3] = [Self::Left, Self::Center, Self::Right];

    fn label(self) -> &'static str {
        match self {
            Self::Left => "Left",
            Self::Center => "Center",
            Self::Right => "Right",
        }
    }
}

/// A piece of text placed on the screen, positioned like a `drawText` call.
#[derive(Debug, Clone, PartialEq)]
pub struct TextLayer {
    pub text: String,
    pub x: i32,
    pub y: i32,
    pub color: Color32,
    pub justify: Justify,
    /// Centres the text on `y`, like `TEXT_JUSTIFY_VCENTER`.
    pub vertical_center: bool,
}

impl TextLayer {
    /// The top left corner and size of the text on the screen, in screen pixels.
    pub fn bounds(&self, font: &BitmapFont) -> (i32, i32, i32, i32) {
        let width = font.text_width(&self.text);
        let height = font.text_height(&self.text);
        let left = match self.justify {
            Justify::Left => self.x,
            Justify::Center => self.x - width / 2,
            Justify::Right => self.x - width,
        };
        let top = if self.vertical_center {
            self.y - height / 2
        } else {
            self.y
        };

        (left, top, width, height)
    }

    /// Moves the text so its bounds sit in the middle of a screen, keeping its alignment.
    pub fn center_on(&mut self, font: &BitmapFont, screen_width: u32, screen_height: u32) {
        let (left, top, width, height) = self.bounds(font);
        self.x += (screen_width as i32 - width) / 2 - left;
        self.y += (screen_height as i32 - height) / 2 - top;
    }
}

/// A screen position on the canvas, which is the screen scaled by the zoom.
struct ScreenMapping {
    screen_rect: Rect,
    zoom: f32,
}

impl ScreenMapping {
    fn to_canvas(&self, x: f32, y: f32) -> Pos2 {
        self.screen_rect.min + vec2(x, y) * self.zoom
    }

    fn to_screen(&self, position: Pos2) -> Vec2 {
        (position - self.screen_rect.min) / self.zoom
    }
}

pub struct DevicePreview {
    source: DeviceSource,
    catalog: DeviceCatalog,
    device_id: String,
    /// The screen used when "Custom size" is picked.
    custom_screen: Device,
    /// Loaded device artwork, `None` when it could not be read.
    device_images: HashMap<String, Option<TextureHandle>>,
    pub background_color: Color32,
    background_image: Option<TextureHandle>,
    pub layers: Vec<TextLayer>,
    selected_layer: Option<usize>,
    dragged_layer: Option<usize>,
    /// The part of a drag that hasn't added up to a whole pixel yet.
    drag_remainder: Vec2,
    device_search: String,
    zoom: f32,
    /// Follows the available space instead of a zoom picked by the user.
    fit_to_view: bool,
    pub error: Option<String>,
}

/// The device artwork, or a bare screen, and where the screen sits inside it.
struct ArtLayout {
    texture: Option<TextureHandle>,
    size: Vec2,
    screen_offset: Vec2,
}

/// The largest zoom that shows the whole device in `available`, up to real size.
pub fn fitted_zoom(art_size: Vec2, available: Vec2) -> f32 {
    (available.x / art_size.x)
        .min(available.y / art_size.y)
        .clamp(MIN_ZOOM, MAX_FITTED_ZOOM)
}

impl DevicePreview {
    pub fn new(source: DeviceSource) -> Self {
        let catalog = DeviceCatalog::from_source(&source);
        let device_id = Self::default_device_id(&catalog);

        Self {
            source,
            catalog,
            device_id,
            custom_screen: Device::custom(454, 454, ScreenShape::Round),
            device_images: HashMap::new(),
            background_color: Color32::BLACK,
            background_image: None,
            layers: Vec::new(),
            selected_layer: None,
            dragged_layer: None,
            drag_remainder: Vec2::ZERO,
            device_search: String::new(),
            zoom: 1.0,
            fit_to_view: true,
            error: None,
        }
    }

    fn default_device_id(catalog: &DeviceCatalog) -> String {
        catalog
            .find(PREFERRED_DEVICE)
            .or(catalog.find(PREFERRED_GENERIC_SCREEN))
            .or(catalog.devices.first())
            .map(|device| device.id.clone())
            .unwrap_or_else(|| Device::CUSTOM_ID.to_owned())
    }

    fn device(&self) -> Option<&Device> {
        if self.device_id == Device::CUSTOM_ID {
            return Some(&self.custom_screen);
        }

        self.catalog.find(&self.device_id)
    }

    pub fn source(&self) -> &DeviceSource {
        &self.source
    }

    /// Switches where devices come from, keeping the selected device when it still exists.
    pub fn set_source(&mut self, source: DeviceSource) {
        self.catalog = DeviceCatalog::from_source(&source);
        self.source = source;
        self.device_images.clear();

        if self.device_id != Device::CUSTOM_ID && self.catalog.find(&self.device_id).is_none() {
            self.device_id = Self::default_device_id(&self.catalog);
        }

        self.error = match (&self.source, self.catalog.is_generic()) {
            (DeviceSource::Folder(folder), true) => Some(format!(
                "No Connect IQ devices found in {}",
                folder.display()
            )),
            _ => None,
        };
    }

    /// The shorter side of the selected device's screen, which scaled fonts are built for.
    pub fn screen_side(&self) -> Option<u32> {
        self.device().map(|device| device.width.min(device.height))
    }

    /// Replaces the layers with one centred line of `text`.
    pub fn reset_layers(&mut self, text: &str) {
        let (width, height) = self
            .device()
            .map_or((454, 454), |device| (device.width, device.height));
        self.layers = vec![TextLayer {
            text: text.to_owned(),
            x: width as i32 / 2,
            y: height as i32 / 2,
            color: Color32::WHITE,
            justify: Justify::Center,
            vertical_center: true,
        }];
        self.selected_layer = Some(0);
    }

    pub fn load_background_image(&mut self, ui: &Ui, path: &Path) {
        match load_png_texture(ui, path, "background", TextureOptions::LINEAR) {
            Ok(texture) => self.background_image = Some(texture),
            Err(error) => self.error = Some(error),
        }
    }

    pub fn toolbar(&mut self, ui: &mut Ui) {
        ui.horizontal_wrapped(|ui| {
            let selected_name = self
                .device()
                .map(Self::device_label)
                .unwrap_or_else(|| "No devices".to_owned());
            ComboBox::from_id_salt("device")
                .selected_text(selected_name)
                .height(400.0)
                // Clicking the search field must not close the list.
                .close_behavior(PopupCloseBehavior::CloseOnClickOutside)
                .show_ui(ui, |ui| self.device_list(ui));
            self.device_source_menu(ui);

            if self.device_id == Device::CUSTOM_ID {
                self.custom_screen_size(ui);
            }

            if ui
                .add(
                    egui::Slider::new(&mut self.zoom, MIN_ZOOM..=MAX_ZOOM)
                        .text("zoom")
                        .logarithmic(true),
                )
                .changed()
            {
                self.fit_to_view = false;
            }

            ui.checkbox(&mut self.fit_to_view, "Fit")
                .on_hover_text("Fit the device to the window, up to real size");
            ui.label("Background");
            egui::color_picker::color_edit_button_srgba(
                ui,
                &mut self.background_color,
                egui::color_picker::Alpha::Opaque,
            );

            if ui.button("Image…").clicked()
                && let Some(path) = rfd::FileDialog::new()
                    .add_filter("PNG image", &["png"])
                    .pick_file()
            {
                self.load_background_image(ui, &path);
            }

            if self.background_image.is_some() && ui.button("Remove image").clicked() {
                self.background_image = None;
            }
        });
    }

    /// A search field and the devices matching it. Enter picks the first match.
    fn device_list(&mut self, ui: &mut Ui) {
        let search = ui.add(
            egui::TextEdit::singleline(&mut self.device_search)
                .hint_text("Search, e.g. fenix 8")
                .desired_width(f32::INFINITY),
        );

        if ui.memory(|memory| memory.focused().is_none()) {
            search.request_focus();
        }

        let matches: Vec<(String, String)> = std::iter::once(&self.custom_screen)
            .chain(&self.catalog.devices)
            .map(|device| (device.id.clone(), Self::device_label(device)))
            .filter(|(id, label)| matches_search(&format!("{label} {id}"), &self.device_search))
            .collect();
        let enter_pressed =
            search.lost_focus() && ui.input(|input| input.key_pressed(egui::Key::Enter));

        if enter_pressed && let Some((id, _)) = matches.first() {
            self.device_id = id.clone();
            ui.close();

            return;
        }

        if matches.is_empty() {
            ui.label("No matching devices");
        }

        for (id, label) in matches {
            if ui.selectable_label(self.device_id == id, label).clicked() {
                self.device_id = id;
                ui.close();
            }
        }
    }

    fn device_label(device: &Device) -> String {
        if device.display_type.is_empty() {
            return device.display_name.clone();
        }

        format!(
            "{}  ({}×{} {})",
            device.display_name, device.width, device.height, device.display_type
        )
    }

    /// Chooses between the installed SDK, an SDK in another folder and generic screens.
    fn device_source_menu(&mut self, ui: &mut Ui) {
        let response = ui
            .button("Devices…")
            .on_hover_text("Where the device list comes from");

        Popup::from_toggle_button_response(&response)
            .close_behavior(PopupCloseBehavior::CloseOnClickOutside)
            .width(320.0)
            .show(|ui| {
                let mut chosen = None;
                let installed = DeviceSource::InstalledSdk;

                if ui
                    .radio(self.source == installed, "Connect IQ SDK, default location")
                    .clicked()
                {
                    chosen = Some(installed);
                }

                let in_folder = matches!(self.source, DeviceSource::Folder(_));

                if ui
                    .radio(in_folder, "Connect IQ SDK in another folder…")
                    .clicked()
                    && let Some(folder) = rfd::FileDialog::new()
                        .set_title("Choose the ConnectIQ or Devices folder")
                        .pick_folder()
                {
                    chosen = Some(DeviceSource::Folder(folder));
                }

                if ui
                    .radio(
                        self.source == DeviceSource::GenericScreens,
                        "No SDK, generic screens only",
                    )
                    .clicked()
                {
                    chosen = Some(DeviceSource::GenericScreens);
                }

                ui.separator();
                ui.label(self.source_summary());

                if let Some(source) = chosen {
                    self.set_source(source);
                }
            });
    }

    fn source_summary(&self) -> String {
        if self.catalog.is_generic() {
            return match self.source.devices_folder() {
                Some(folder) => format!(
                    "No devices in {}, showing generic screens.",
                    folder.display()
                ),
                None => "Showing generic screens.".to_owned(),
            };
        }

        let folder = self
            .source
            .devices_folder()
            .map(|folder| folder.display().to_string())
            .unwrap_or_default();

        format!("{} devices from {folder}", self.catalog.devices.len())
    }

    fn custom_screen_size(&mut self, ui: &mut Ui) {
        let screen = &mut self.custom_screen;
        let mut round = screen.shape == ScreenShape::Round;
        ui.add(egui::DragValue::new(&mut screen.width).range(16..=MAX_CUSTOM_SIDE));
        ui.label("×");
        ui.add(egui::DragValue::new(&mut screen.height).range(16..=MAX_CUSTOM_SIDE));

        if ui.checkbox(&mut round, "Round").changed() {
            screen.shape = if round {
                ScreenShape::Round
            } else {
                ScreenShape::Rectangle
            };
        }
    }

    /// Picks the zoom that fits the device into `available`, unless the user chose one.
    pub fn fit_zoom(&mut self, ui: &Ui, available: Vec2) {
        if !self.fit_to_view {
            return;
        }

        if let Some(device) = self.device().cloned() {
            self.zoom = fitted_zoom(self.art_layout(ui, &device).size, available);
        }
    }

    fn art_layout(&mut self, ui: &Ui, device: &Device) -> ArtLayout {
        let texture = self.device_image(ui, device);
        let screen_size = vec2(device.width as f32, device.height as f32);
        let (size, screen_offset) = match (&texture, &device.image) {
            (Some(texture), Some(image)) => (
                texture.resolution_vec2(),
                vec2(image.screen_x as f32, image.screen_y as f32),
            ),
            _ => (
                screen_size + Vec2::splat(2.0 * BARE_SCREEN_MARGIN),
                Vec2::splat(BARE_SCREEN_MARGIN),
            ),
        };

        ArtLayout {
            texture,
            size,
            screen_offset,
        }
    }

    /// Draws the device with every text layer, letting layers be dragged around.
    pub fn canvas(&mut self, ui: &mut Ui, built: Option<&BuiltFont>) {
        let Some(device) = self.device().cloned() else {
            ui.label("No devices found.");

            return;
        };

        let ArtLayout {
            texture: device_art,
            size: art_size,
            screen_offset,
        } = self.art_layout(ui, &device);
        let screen_size = vec2(device.width as f32, device.height as f32);
        let (response, painter) =
            ui.allocate_painter(art_size * self.zoom, Sense::click_and_drag());
        let mapping = ScreenMapping {
            screen_rect: Rect::from_min_size(
                response.rect.min + screen_offset * self.zoom,
                screen_size * self.zoom,
            ),
            zoom: self.zoom,
        };
        let full_uv = Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0));

        painter.rect_filled(mapping.screen_rect, 0.0, self.background_color);

        if let Some(background) = &self.background_image {
            painter.image(
                background.id(),
                mapping.screen_rect,
                full_uv,
                Color32::WHITE,
            );
        }

        if let Some(built) = built {
            for layer in &self.layers {
                Self::paint_layer(&painter, &mapping, built, layer);
            }
        }

        match &device_art {
            Some(texture) => {
                painter.image(texture.id(), response.rect, full_uv, Color32::WHITE);
            }
            None => Self::paint_bare_screen_mask(&painter, &mapping, device.shape, ui),
        }

        if let Some(built) = built {
            self.handle_dragging(&response, &mapping, &built.font);
            self.paint_selection(&painter, &mapping, &built.font);
        }
    }

    fn paint_layer(
        painter: &egui::Painter,
        mapping: &ScreenMapping,
        built: &BuiltFont,
        layer: &TextLayer,
    ) {
        let font = &built.font;
        let (left, top, _, _) = layer.bounds(font);
        let page_size = vec2(font.page.width as f32, font.page.height as f32);

        for placed in font.layout_text(&layer.text) {
            let glyph = placed.glyph;

            if glyph.width == 0 || glyph.height == 0 {
                continue;
            }

            let position = mapping.to_canvas((left + placed.x) as f32, (top + placed.y) as f32);
            let rect = Rect::from_min_size(
                position,
                vec2(glyph.width as f32, glyph.height as f32) * mapping.zoom,
            );
            let uv = Rect::from_min_size(
                (vec2(glyph.x as f32, glyph.y as f32) / page_size).to_pos2(),
                vec2(glyph.width as f32, glyph.height as f32) / page_size,
            );
            painter.image(built.texture.id(), rect, uv, layer.color);
        }
    }

    /// Covers the corners of a round screen when there is no device artwork to do it.
    fn paint_bare_screen_mask(
        painter: &egui::Painter,
        mapping: &ScreenMapping,
        shape: ScreenShape,
        ui: &Ui,
    ) {
        if shape != ScreenShape::Round {
            return;
        }

        let color = ui.visuals().panel_fill;
        let mut mesh = egui::Mesh::default();

        for (inner, outer) in round_mask_ring(mapping.screen_rect, ROUND_MASK_SEGMENTS) {
            mesh.colored_vertex(inner, color);
            mesh.colored_vertex(outer, color);
        }

        for segment in 0..ROUND_MASK_SEGMENTS as u32 {
            let next = (segment + 1) % ROUND_MASK_SEGMENTS as u32;
            let (inner, outer) = (segment * 2, segment * 2 + 1);
            let (next_inner, next_outer) = (next * 2, next * 2 + 1);
            mesh.add_triangle(inner, outer, next_outer);
            mesh.add_triangle(inner, next_outer, next_inner);
        }

        painter.add(egui::Shape::mesh(mesh));
    }

    fn handle_dragging(
        &mut self,
        response: &egui::Response,
        mapping: &ScreenMapping,
        font: &BitmapFont,
    ) {
        if response.drag_started() || response.clicked() {
            let pointer = response
                .interact_pointer_pos()
                .map(|position| mapping.to_screen(position));
            self.selected_layer = pointer.and_then(|pointer| self.layer_at(pointer, font));
            self.dragged_layer = self.selected_layer.filter(|_| response.drag_started());
            self.drag_remainder = Vec2::ZERO;
        }

        if let Some(index) = self.dragged_layer
            && response.dragged()
            && let Some(layer) = self.layers.get_mut(index)
        {
            self.drag_remainder += response.drag_delta() / mapping.zoom;
            let whole = vec2(self.drag_remainder.x.trunc(), self.drag_remainder.y.trunc());
            layer.x += whole.x as i32;
            layer.y += whole.y as i32;
            self.drag_remainder -= whole;
        }

        if response.drag_stopped() {
            self.dragged_layer = None;
        }
    }

    /// The topmost layer under a screen position.
    fn layer_at(&self, position: Vec2, font: &BitmapFont) -> Option<usize> {
        self.layers.iter().rposition(|layer| {
            let (left, top, width, height) = layer.bounds(font);
            let bounds = Rect::from_min_size(
                pos2(left as f32, top as f32),
                vec2(width as f32, height as f32),
            );

            bounds.contains(position.to_pos2())
        })
    }

    fn paint_selection(&self, painter: &egui::Painter, mapping: &ScreenMapping, font: &BitmapFont) {
        let Some(layer) = self.selected_layer.and_then(|index| self.layers.get(index)) else {
            return;
        };

        let (left, top, width, height) = layer.bounds(font);
        let rect = Rect::from_min_size(
            mapping.to_canvas(left as f32, top as f32),
            vec2(width as f32, height as f32) * mapping.zoom,
        );
        painter.rect_stroke(
            rect,
            0.0,
            Stroke::new(1.0, SELECTION_COLOR),
            StrokeKind::Outside,
        );
    }

    /// The list of text layers with their position, alignment and colour.
    pub fn layer_list(&mut self, ui: &mut Ui, built: Option<&BuiltFont>) {
        let mut removed = None;
        let mut centered = None;

        for (index, layer) in self.layers.iter_mut().enumerate() {
            ui.horizontal(|ui| {
                let selected = self.selected_layer == Some(index);

                if ui
                    .selectable_label(selected, format!("Text {}", index + 1))
                    .clicked()
                {
                    self.selected_layer = Some(index);
                }

                ui.add(egui::TextEdit::singleline(&mut layer.text).desired_width(140.0));
                ui.label("x");
                ui.add(egui::DragValue::new(&mut layer.x));
                ui.label("y");
                ui.add(egui::DragValue::new(&mut layer.y));
                egui::color_picker::color_edit_button_srgba(
                    ui,
                    &mut layer.color,
                    egui::color_picker::Alpha::Opaque,
                );
                ComboBox::from_id_salt(("justify", index))
                    .selected_text(layer.justify.label())
                    .width(70.0)
                    .show_ui(ui, |ui| {
                        for justify in Justify::ALL {
                            ui.selectable_value(&mut layer.justify, justify, justify.label());
                        }
                    });
                ui.checkbox(&mut layer.vertical_center, "V-center");

                if ui
                    .small_button("Center")
                    .on_hover_text("Move this text to the middle of the screen")
                    .clicked()
                {
                    centered = Some(index);
                }

                if ui
                    .small_button("Remove")
                    .on_hover_text("Remove this text")
                    .clicked()
                {
                    removed = Some(index);
                }
            });
        }

        if let Some(index) = removed {
            self.layers.remove(index);
            self.selected_layer = None;
        }

        if let Some(index) = centered {
            self.center_layers(built, index..=index);
        }

        let mut add_clicked = false;

        ui.horizontal(|ui| {
            add_clicked = ui.button("Add text").clicked();

            if ui
                .button("Center all")
                .on_hover_text(
                    "Move every text to the middle of the screen, e.g. after changing device",
                )
                .clicked()
            {
                self.center_layers(built, 0..=self.layers.len().saturating_sub(1));
            }
        });

        if add_clicked {
            let template = self.layers.last().cloned();
            let (width, height) = self
                .device()
                .map_or((454, 454), |device| (device.width, device.height));
            self.layers.push(TextLayer {
                y: height as i32 * 3 / 4,
                x: width as i32 / 2,
                ..template.unwrap_or(TextLayer {
                    text: "123".to_owned(),
                    x: 0,
                    y: 0,
                    color: Color32::WHITE,
                    justify: Justify::Center,
                    vertical_center: true,
                })
            });
            self.selected_layer = Some(self.layers.len() - 1);
        }
    }

    fn center_layers(
        &mut self,
        built: Option<&BuiltFont>,
        indices: std::ops::RangeInclusive<usize>,
    ) {
        let (Some(built), Some((width, height))) = (
            built,
            self.device().map(|device| (device.width, device.height)),
        ) else {
            return;
        };

        for layer in self.layers.get_mut(indices).into_iter().flatten() {
            layer.center_on(&built.font, width, height);
        }
    }

    fn device_image(&mut self, ui: &Ui, device: &Device) -> Option<TextureHandle> {
        let image = device.image.as_ref()?;

        self.device_images
            .entry(device.id.clone())
            .or_insert_with(|| {
                load_png_texture(ui, &image.path, &device.id, TextureOptions::LINEAR).ok()
            })
            .clone()
    }
}

/// Pairs of points on the screen's inscribed ellipse and on its rectangle, along the same rays.
///
/// Joining neighbouring pairs covers exactly the corners outside the round screen.
fn round_mask_ring(screen: Rect, segments: usize) -> Vec<(Pos2, Pos2)> {
    let center = screen.center();
    let radii = screen.size() / 2.0;

    (0..segments)
        .map(|segment| {
            let angle = segment as f32 / segments as f32 * std::f32::consts::TAU;
            let direction = vec2(angle.cos(), angle.sin());
            let on_ellipse = direction * radii;
            // How far the ray continues past the ellipse before it leaves the rectangle.
            let to_edge = (1.0 / direction.x.abs()).min(1.0 / direction.y.abs());

            (center + on_ellipse, center + on_ellipse * to_edge)
        })
        .collect()
}

fn load_png_texture(
    ui: &Ui,
    path: &Path,
    name: &str,
    options: TextureOptions,
) -> Result<TextureHandle, String> {
    let pixmap = tiny_skia::Pixmap::load_png(path)
        .map_err(|error| format!("could not read {}: {error}", path.display()))?;
    let image = ColorImage::from_rgba_premultiplied(
        [pixmap.width() as usize, pixmap.height() as usize],
        pixmap.data(),
    );

    Ok(ui.ctx().load_texture(name, image, options))
}

#[cfg(test)]
mod tests {
    use super::*;
    use glyphsmith_core::bmfont::BitmapFontBuilder;
    use glyphsmith_core::sbf;

    const SAMPLE: &[u8] =
        include_bytes!("../../glyphsmith-core/tests/fixtures/comic_relief_110_stroke.sbf");

    fn layer(justify: Justify, vertical_center: bool) -> TextLayer {
        TextLayer {
            text: "12".to_owned(),
            x: 200,
            y: 100,
            color: Color32::WHITE,
            justify,
            vertical_center,
        }
    }

    #[test]
    fn round_mask_runs_from_the_circle_to_the_square_edge() {
        let screen = Rect::from_min_size(pos2(10.0, 20.0), vec2(200.0, 200.0));
        let center = screen.center();

        for (inner, outer) in round_mask_ring(screen, 64) {
            assert!(((inner - center).length() - 100.0).abs() < 0.01);
            let on_edge = (outer.x - screen.left()).abs() < 0.01
                || (outer.x - screen.right()).abs() < 0.01
                || (outer.y - screen.top()).abs() < 0.01
                || (outer.y - screen.bottom()).abs() < 0.01;
            assert!(on_edge, "{outer:?}");
            assert!(screen.expand(0.01).contains(outer));
        }
    }

    #[test]
    fn fits_device_to_the_smaller_dimension() {
        let art = vec2(600.0, 800.0);

        assert_eq!(fitted_zoom(art, vec2(1200.0, 400.0)), 0.5);
        assert_eq!(fitted_zoom(art, vec2(300.0, 1600.0)), 0.5);
    }

    #[test]
    fn never_fits_past_real_size_or_below_minimum() {
        let art = vec2(600.0, 800.0);

        assert_eq!(fitted_zoom(art, vec2(3000.0, 3000.0)), MAX_FITTED_ZOOM);
        assert_eq!(fitted_zoom(art, vec2(10.0, 10.0)), MIN_ZOOM);
    }

    #[test]
    fn positions_text_by_justification() {
        let project = sbf::decode(SAMPLE).unwrap();
        let font = BitmapFontBuilder::new(&project).build().unwrap();
        let width = font.text_width("12");

        assert_eq!(layer(Justify::Left, false).bounds(&font).0, 200);
        assert_eq!(
            layer(Justify::Center, false).bounds(&font).0,
            200 - width / 2
        );
        assert_eq!(layer(Justify::Right, false).bounds(&font).0, 200 - width);
    }

    #[test]
    fn centers_text_on_screen_whatever_its_alignment() {
        let project = sbf::decode(SAMPLE).unwrap();
        let font = BitmapFontBuilder::new(&project).build().unwrap();

        for justify in Justify::ALL {
            for vertical_center in [false, true] {
                let mut text = layer(justify, vertical_center);

                text.center_on(&font, 416, 416);
                let (left, top, width, height) = text.bounds(&font);

                assert!((left + width / 2 - 208).abs() <= 1, "{justify:?}");
                assert!((top + height / 2 - 208).abs() <= 1, "{justify:?}");
                assert_eq!(text.justify, justify);
            }
        }
    }

    #[test]
    fn centres_text_vertically_on_request() {
        let project = sbf::decode(SAMPLE).unwrap();
        let font = BitmapFontBuilder::new(&project).build().unwrap();

        assert_eq!(layer(Justify::Left, false).bounds(&font).1, 100);
        assert_eq!(
            layer(Justify::Left, true).bounds(&font).1,
            100 - font.line_height / 2
        );
    }
}
