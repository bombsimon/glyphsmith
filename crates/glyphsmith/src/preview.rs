//! The device screen with text drawn from the built font, the way the watch draws it.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use eframe::egui::{
    self, Color32, ColorImage, ComboBox, PopupCloseBehavior, Pos2, Rect, ScrollArea, Sense, Stroke,
    StrokeKind, TextureHandle, TextureOptions, Ui, Vec2, pos2, vec2,
};
use glyphsmith_core::bmfont::BitmapFont;
use glyphsmith_core::device::{Device, DeviceCatalog, DeviceSource, ScreenShape, ScreenSize};
use glyphsmith_core::font_set::Background;
use glyphsmith_core::font_set::PreviewText as FaceText;
use glyphsmith_core::sbf::ReferenceScreen;

use crate::atlas::BuiltFont;
use crate::color_field;
use crate::device_art;
use crate::snap::{Guide, snap};
use crate::text_input::{SearchKey, color_from_css};
use crate::theme;

/// Space around the screen when a device has no artwork to frame it.
const BARE_SCREEN_MARGIN: f32 = 24.0;
/// How close a dragged text comes to lining up before it snaps, in points on screen.
const SNAP_DISTANCE: f32 = 6.0;
/// How many pixels an arrow key moves a text while holding Shift.
const SHIFT_NUDGE: i32 = 10;
/// Guides stand out against any face, like the pink guides of design apps.
const GUIDE_COLOR: Color32 = Color32::from_rgb(0xFF, 0x2D, 0x8A);
const MIN_ZOOM: f32 = 0.25;
const MAX_ZOOM: f32 = 4.0;
/// Fitting never enlarges past real size, where screen pixels match the watch.
const MAX_FITTED_ZOOM: f32 = 1.0;
const PREFERRED_DEVICE: &str = "fenix843mm";
const PREFERRED_GENERIC_SCREEN: &str = "round-454x454";
/// Enough segments for the round mask's edge to look smooth at any zoom.
const ROUND_MASK_SEGMENTS: usize = 256;
const MAX_CUSTOM_SIDE: u32 = 2000;
/// A screenshot of the Playdate simulator with its screen cleared, by Panic Inc.
const PLAYDATE_ART: &[u8] = include_bytes!("../assets/playdate.png");
/// The screenshot is at twice the Playdate's resolution.
const PLAYDATE_ART_SCALE: f32 = 2.0;
/// Where the 400×240 screen starts in the frame, in screen pixels.
const PLAYDATE_SCREEN_OFFSET: Vec2 = vec2(74.0, 56.0);
/// The light reflective screen and dark ink of a Playdate, as its simulator shows them.
const PLAYDATE_SCREEN_COLOR: Color32 = Color32::from_rgb(0xD6, 0xD3, 0xCB);
const PLAYDATE_INK_COLOR: Color32 = Color32::from_rgb(0x31, 0x2E, 0x28);
const DEVICE_PICKER_WIDTH: f32 = 260.0;
/// Wide enough for long names like "Forerunner® 165 Music  (390×390 amoled)".
const DEVICE_LIST_WIDTH: f32 = 380.0;
const DEVICE_LIST_HEIGHT: f32 = 400.0;
const LIST_ROW_HEIGHT: f32 = 24.0;
const ZOOM_LABEL_WIDTH: f32 = 52.0;
/// Each zoom step, so two steps make roughly half or double.
const ZOOM_STEP: f32 = 1.25;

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

    fn from_saved_name(name: &str) -> Self {
        match name {
            "center" => Self::Center,
            "right" => Self::Right,
            _ => Self::Left,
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
    /// The `fonts.xml` id of the font it's drawn in, for projects holding several.
    pub font: Option<String>,
}

/// The built fonts texts are drawn in.
pub struct LayerFonts<'a> {
    /// The font being edited, for texts that don't name one.
    pub edited: Option<&'a BuiltFont>,
    /// Fonts by `fonts.xml` id, built for the previewed screen.
    pub by_id: &'a HashMap<String, BuiltFont>,
    /// Every id texts can pick, empty when the project holds one font.
    pub ids: &'a [String],
    /// The id the font being edited exports under, which new texts are drawn in.
    pub edited_id: Option<&'a str>,
}

impl<'a> LayerFonts<'a> {
    fn of(&self, layer: &TextLayer) -> Option<&'a BuiltFont> {
        match &layer.font {
            Some(id) => self.by_id.get(id),
            None => self.edited,
        }
    }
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

/// How far the arrow keys pressed this frame move a text, taking the presses so they don't
/// also move focus between controls.
fn nudge(input: &mut egui::InputState) -> (i32, i32) {
    let mut moved = (0, 0);

    // Shift first, as a plain press matches one holding Shift too.
    for (modifiers, step) in [
        (egui::Modifiers::SHIFT, SHIFT_NUDGE),
        (egui::Modifiers::NONE, 1),
    ] {
        for (key, direction) in [
            (egui::Key::ArrowLeft, (-1, 0)),
            (egui::Key::ArrowRight, (1, 0)),
            (egui::Key::ArrowUp, (0, -1)),
            (egui::Key::ArrowDown, (0, 1)),
        ] {
            let presses = input.count_and_consume_key(modifiers, key) as i32;
            moved.0 += direction.0 * step * presses;
            moved.1 += direction.1 * step * presses;
        }
    }

    moved
}

/// How the canvas around the device looks, remembered between launches.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct CanvasSettings {
    /// The colour behind the device as RGB, or `None` to follow the light or dark theme.
    pub color: Option<[u8; 3]>,
    /// Clears the white page most Connect IQ device images are drawn on.
    pub remove_device_white: bool,
}

impl Default for CanvasSettings {
    fn default() -> Self {
        Self {
            color: None,
            remove_device_white: true,
        }
    }
}

/// A device in the picker, with its texts worked out once rather than on every frame.
struct DeviceEntry {
    id: String,
    name: String,
    screen: String,
    search_key: SearchKey,
}

impl DeviceEntry {
    fn new(device: &Device) -> Self {
        let screen = DevicePreview::screen_description(device);
        let search_key = SearchKey::new(&format!("{} {screen} {}", device.display_name, device.id));

        Self {
            id: device.id.clone(),
            name: device.display_name.clone(),
            screen,
            search_key,
        }
    }
}

/// Device artwork loaded so far, `None` when it could not be read.
#[derive(Default)]
struct ArtCache {
    images: HashMap<String, Option<TextureHandle>>,
}

impl ArtCache {
    fn clear(&mut self) {
        self.images.clear();
    }

    /// The device artwork, or a bare screen, and where the screen sits inside it.
    fn layout(&mut self, ui: &Ui, device: &Device, remove_white: bool) -> ArtLayout {
        if device.id == Device::PLAYDATE_ID {
            let texture = self.playdate_art(ui);

            return ArtLayout {
                size: texture.resolution_vec2() / PLAYDATE_ART_SCALE,
                screen_offset: PLAYDATE_SCREEN_OFFSET,
                texture: Some(texture),
            };
        }

        let texture = self.device_image(ui, device, remove_white);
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

    /// The Playdate simulator's frame, which is bundled as the Playdate SDK has no artwork.
    fn playdate_art(&mut self, ui: &Ui) -> TextureHandle {
        if let Some(Some(texture)) = self.images.get(Device::PLAYDATE_ID) {
            return texture.clone();
        }

        let pixmap = tiny_skia::Pixmap::decode_png(PLAYDATE_ART)
            .expect("the bundled Playdate frame is a valid PNG");
        let texture = texture_from_pixmap(ui, &pixmap, Device::PLAYDATE_ID);
        self.images
            .insert(Device::PLAYDATE_ID.to_owned(), Some(texture.clone()));

        texture
    }

    fn device_image(
        &mut self,
        ui: &Ui,
        device: &Device,
        remove_white: bool,
    ) -> Option<TextureHandle> {
        let image = device.image.as_ref()?;

        if let Some(cached) = self.images.get(&device.id) {
            return cached.clone();
        }

        let texture = load_device_texture(ui, &image.path, &device.id, remove_white).ok();
        self.images.insert(device.id.clone(), texture.clone());

        texture
    }
}

/// A picture behind the texts, saved with the project as its path.
struct BackgroundImage {
    path: PathBuf,
    /// Read when first drawn, as a project may be opened before the window can hold textures.
    texture: Option<TextureHandle>,
    /// Set once reading was tried, so a missing file isn't read again on every frame.
    loaded: bool,
}

impl BackgroundImage {
    fn new(path: PathBuf) -> Self {
        Self {
            path,
            texture: None,
            loaded: false,
        }
    }
}

pub struct DevicePreview {
    source: DeviceSource,
    canvas: CanvasSettings,
    catalog: DeviceCatalog,
    /// The catalog's screen sizes and picker entries, which only change with the source.
    screen_sizes: Vec<ScreenSize>,
    device_entries: Vec<DeviceEntry>,
    device_id: String,
    /// The screen used when "Custom size" is picked.
    custom_screen: Device,
    playdate_screen: Device,
    device_art: ArtCache,
    pub background_color: Color32,
    background_image: Option<BackgroundImage>,
    pub layers: Vec<TextLayer>,
    /// The texts of a project holding several fonts as last loaded or taken, to tell edits.
    loaded_face_texts: Vec<FaceText>,
    selected_layer: Option<usize>,
    dragged_layer: Option<usize>,
    /// Where the dragged text was when the drag began, and how far it has been dragged since,
    /// in screen pixels, so snapping never loses track of where the pointer is.
    drag_start: (i32, i32),
    drag_offset: Vec2,
    /// What the dragged text lined up with, shown until the drag ends.
    guides: Vec<Guide>,
    device_search: String,
    /// Set when the device list opens, so it scrolls to the selected device once.
    reveal_selected_device: bool,
    zoom: f32,
    /// Follows the available space instead of a zoom picked by the user.
    fit_to_view: bool,
    /// Where the canvas should be scrolled to next, after zooming around the pointer or panning.
    pending_scroll: Option<Vec2>,
    pub error: Option<String>,
    /// Something that doesn't stop the preview, like a background image that has gone missing.
    pub warning: Option<String>,
}

/// The device artwork, or a bare screen, and where the screen sits inside it.
struct ArtLayout {
    texture: Option<TextureHandle>,
    size: Vec2,
    screen_offset: Vec2,
}

/// The scroll offset that keeps the canvas point at `anchor` there after the device art grows
/// by `factor`, with the art centred in the viewport when it's the smaller one.
fn scroll_keeping_point(art_rect: Rect, viewport: Rect, anchor: Pos2, factor: f32) -> Vec2 {
    let art_size = art_rect.size() * factor;
    let content_size = art_size.max(viewport.size());
    let art_origin = (content_size - art_size) / 2.0;
    let anchor_in_content = art_origin + (anchor - art_rect.min) * factor;

    anchor_in_content - (anchor - viewport.min)
}

/// The largest zoom that shows the whole device in `available`, up to real size.
pub fn fitted_zoom(art_size: Vec2, available: Vec2) -> f32 {
    (available.x / art_size.x)
        .min(available.y / art_size.y)
        .clamp(MIN_ZOOM, MAX_FITTED_ZOOM)
}

impl DevicePreview {
    pub fn new(source: DeviceSource, canvas: CanvasSettings) -> Self {
        let catalog = DeviceCatalog::from_source(&source);
        let device_id = Self::default_device_id(&catalog);

        Self {
            source,
            canvas,
            screen_sizes: catalog.screen_sizes(),
            device_entries: catalog.devices.iter().map(DeviceEntry::new).collect(),
            catalog,
            device_id,
            custom_screen: Device::custom(454, 454, ScreenShape::Round),
            playdate_screen: Device::playdate(),
            device_art: ArtCache::default(),
            background_color: Color32::BLACK,
            background_image: None,
            layers: Vec::new(),
            loaded_face_texts: Vec::new(),
            selected_layer: None,
            dragged_layer: None,
            drag_start: (0, 0),
            drag_offset: Vec2::ZERO,
            guides: Vec::new(),
            device_search: String::new(),
            reveal_selected_device: false,
            zoom: 1.0,
            fit_to_view: true,
            pending_scroll: None,
            error: None,
            warning: None,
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
        selected_device(
            &self.device_id,
            &self.custom_screen,
            &self.playdate_screen,
            &self.catalog,
        )
    }

    /// The selected screen's width and height, or a typical watch's when there is none.
    fn screen_size(&self) -> (u32, u32) {
        self.device()
            .map_or((454, 454), |device| (device.width, device.height))
    }

    /// Screens offered whatever the device source, ahead of its devices.
    fn always_offered(&self) -> [&Device; 2] {
        [&self.custom_screen, &self.playdate_screen]
    }

    fn is_always_offered(id: &str) -> bool {
        id == Device::CUSTOM_ID || id == Device::PLAYDATE_ID
    }

    /// Selects the screen a project was designed for, or one of the same size and shape.
    ///
    /// Returns whether the screen itself was found, rather than a custom one standing in.
    pub fn select_reference_screen(&mut self, reference: &ReferenceScreen) -> bool {
        if self.offers_screen(reference) {
            self.select_device(reference.device.clone());

            return true;
        }

        self.custom_screen = Device::custom(
            reference.width.max(1) as u32,
            reference.height.max(1) as u32,
            ScreenShape::from_sdk(&reference.shape),
        );
        self.select_device(Device::CUSTOM_ID.to_owned());

        // A custom screen is always there, other ids name a device that may not be installed.
        reference.device.is_empty() || reference.device == Device::CUSTOM_ID
    }

    /// The devices screens can be named by.
    pub fn catalog(&self) -> &DeviceCatalog {
        &self.catalog
    }

    /// Whether the screen a project was designed for is in the device list.
    pub fn offers_screen(&self, reference: &ReferenceScreen) -> bool {
        Self::is_always_offered(&reference.device) && reference.device != Device::CUSTOM_ID
            || self.catalog.find(&reference.device).is_some()
    }

    /// Switches to a screen the user chose, which also chooses what the font is exported for.
    fn pick_device(&mut self, id: String) {
        self.select_device(id);
    }

    /// Switches screen, moving colours still at the old screen's defaults to the new one's.
    fn select_device(&mut self, id: String) {
        let (old_background, old_ink) = screen_colors(&self.device_id);
        let (background, ink) = screen_colors(&id);

        if self.background_color == old_background {
            self.background_color = background;
        }

        for layer in &mut self.layers {
            if layer.color == old_ink {
                layer.color = ink;
            }
        }

        self.device_id = id;
    }

    pub fn source(&self) -> &DeviceSource {
        &self.source
    }

    pub fn canvas_settings(&self) -> &CanvasSettings {
        &self.canvas
    }

    /// The colour behind the device: the user's choice, or the theme's.
    pub fn canvas_color(&self, ui: &Ui) -> Color32 {
        self.canvas.color.map_or_else(
            || theme::canvas_color(ui),
            |[red, green, blue]| Color32::from_rgb(red, green, blue),
        )
    }

    /// Switches where devices come from, keeping the selected device when it still exists.
    pub fn set_source(&mut self, source: DeviceSource) {
        self.catalog = DeviceCatalog::from_source(&source);
        self.screen_sizes = self.catalog.screen_sizes();
        self.device_entries = self.catalog.devices.iter().map(DeviceEntry::new).collect();
        self.source = source;
        self.device_art.clear();

        if !Self::is_always_offered(&self.device_id) && self.catalog.find(&self.device_id).is_none()
        {
            self.select_device(Self::default_device_id(&self.catalog));
        }

        self.error = match (&self.source, self.catalog.is_generic()) {
            (DeviceSource::Folder(folder), true) => Some(format!(
                "No Connect IQ devices found in {}",
                folder.display()
            )),
            _ => None,
        };
    }

    /// The selected screen, which fonts that scale with the screen are built for.
    pub fn reference_screen(&self) -> Option<ReferenceScreen> {
        self.device().map(Device::reference_screen)
    }

    /// Shows the texts of a project holding several fonts, placed by their share of the screen.
    pub fn load_face_texts(&mut self, texts: &[FaceText]) {
        let (width, height) = self.screen_size();
        let ink = screen_colors(&self.device_id).1;
        self.layers = texts
            .iter()
            .map(|text| TextLayer {
                text: text.text.clone(),
                x: (text.x * width as f32).round() as i32,
                y: (text.y * height as f32).round() as i32,
                color: text.color.as_deref().map_or(ink, color_from_css),
                justify: text
                    .justify
                    .as_deref()
                    .map_or(Justify::Center, Justify::from_saved_name),
                vertical_center: true,
                font: Some(text.font.clone()),
            })
            .collect();
        self.selected_layer = None;
        self.loaded_face_texts = self.face_texts();
    }

    /// Shows the texts after undoing or redoing, keeping the selection when none came or went.
    pub fn reload_face_texts(&mut self, texts: &[FaceText]) {
        let selected = self
            .selected_layer
            .filter(|_| self.layers.len() == texts.len());
        self.load_face_texts(texts);
        self.selected_layer = selected;
    }

    /// The texts as a project holding several fonts saves them, when they changed since they
    /// were loaded or last taken.
    pub fn take_face_texts(&mut self) -> Option<Vec<FaceText>> {
        let texts = self.face_texts();

        if texts == self.loaded_face_texts {
            return None;
        }

        self.loaded_face_texts = texts.clone();

        Some(texts)
    }

    fn face_texts(&self) -> Vec<FaceText> {
        let (width, height) = self.screen_size();
        let ink = screen_colors(&self.device_id).1;

        self.layers
            .iter()
            .filter_map(|layer| {
                Some(FaceText {
                    font: layer.font.clone()?,
                    text: layer.text.clone(),
                    x: layer.x as f32 / width as f32,
                    y: layer.y as f32 / height as f32,
                    color: (layer.color != ink).then(|| {
                        let [red, green, blue, _] = layer.color.to_array();

                        format!("#{red:02x}{green:02x}{blue:02x}")
                    }),
                    justify: (layer.justify != Justify::Center)
                        .then(|| layer.justify.label().to_lowercase()),
                })
            })
            .collect()
    }

    /// Shows the background saved with a project, or the screen's colour when it has none.
    pub fn load_background(&mut self, saved: &Background) {
        self.background_color = self.saved_background_color(saved.color.as_deref().unwrap_or(""));
        self.set_background_image(saved.image.clone());
    }

    fn set_background_image(&mut self, path: Option<PathBuf>) {
        self.background_image = path.map(BackgroundImage::new);
        self.warning = None;
    }

    /// The background as a project saves it, with the screen's own colour left out.
    pub fn saved_background(&self) -> Background {
        let [red, green, blue, _] = self.background_color.to_array();

        Background {
            color: (self.background_color != screen_colors(&self.device_id).0)
                .then(|| format!("#{red:02x}{green:02x}{blue:02x}")),
            image: self
                .background_image
                .as_ref()
                .map(|image| image.path.clone()),
        }
    }

    /// Whether the background shown is `saved`, comparing colours rather than how they're
    /// written.
    pub fn background_matches(&self, saved: &Background) -> bool {
        let same_image = match &self.background_image {
            Some(image) => saved.image.as_ref() == Some(&image.path),
            None => saved.image.is_none(),
        };
        let saved_color = self.saved_background_color(saved.color.as_deref().unwrap_or(""));

        same_image && self.background_color == saved_color
    }

    /// A saved colour, where empty means the screen's own.
    fn saved_background_color(&self, saved: &str) -> Color32 {
        if saved.is_empty() {
            screen_colors(&self.device_id).0
        } else {
            color_from_css(saved)
        }
    }

    /// The background picture's texture, read the first time it is drawn.
    ///
    /// A missing or broken file only warns, and its path is kept so saving doesn't lose it.
    fn background_texture(&mut self, ui: &Ui) -> Option<TextureHandle> {
        let image = self.background_image.as_mut()?;

        if !image.loaded {
            image.loaded = true;

            match tiny_skia::Pixmap::load_png(&image.path) {
                Ok(pixmap) => {
                    image.texture = Some(texture_from_pixmap(ui, &pixmap, "background"));
                }
                Err(error) => {
                    self.warning = Some(format!(
                        "The background image {} couldn't be shown: {error}",
                        image.path.display()
                    ));
                }
            }
        }

        image.texture.clone()
    }

    /// The screen to preview on, for the window's toolbar.
    pub fn device_picker(&mut self, ui: &mut Ui) {
        let selected_name = self
            .device()
            .map(Self::device_label)
            .unwrap_or_else(|| "No devices".to_owned());
        let picker = ComboBox::from_id_salt("device")
            .icon(theme::popup_chevrons)
            .selected_text(selected_name)
            .width(DEVICE_PICKER_WIDTH)
            // The list scrolls on its own below the search field, which stays in view.
            .height(f32::INFINITY)
            // Clicking the search field must not close the list.
            .close_behavior(PopupCloseBehavior::CloseOnClickOutside)
            .show_ui(ui, |ui| self.device_list(ui))
            .response
            .on_hover_text("The screen to preview on");

        if picker.clicked() {
            self.reveal_selected_device = true;
        }
    }

    /// Zoom out, the zoom level, zoom in and fitting, as in other canvas apps.
    pub fn zoom_controls(&mut self, ui: &mut Ui) {
        #[derive(Clone, Copy)]
        enum Control {
            Out,
            Level,
            In,
            Fit,
        }

        let mut controls = [Control::Out, Control::Level, Control::In, Control::Fit];

        // A toolbar's right side is filled from the right edge inwards.
        if ui.layout().prefer_right_to_left() {
            controls.reverse();
        }

        ui.spacing_mut().item_spacing.x = 2.0;

        for control in controls {
            match control {
                Control::Out => {
                    if ui
                        .add(theme::icon_button("−"))
                        .on_hover_text("Zoom out (⌘−)")
                        .clicked()
                    {
                        self.zoom_out();
                    }
                }
                Control::Level => {
                    let percent = format!("{:.0}%", self.zoom * 100.0);

                    if ui
                        .add(egui::Button::new(percent).min_size(vec2(ZOOM_LABEL_WIDTH, 0.0)))
                        .on_hover_text("Actual size, one screen pixel per point (⌘0)")
                        .clicked()
                    {
                        self.actual_size();
                    }
                }
                Control::In => {
                    if ui
                        .add(theme::icon_button("+"))
                        .on_hover_text("Zoom in (⌘=)")
                        .clicked()
                    {
                        self.zoom_in();
                    }
                }
                Control::Fit => {
                    ui.add_space(4.0);

                    if ui
                        .add(egui::Button::selectable(self.fit_to_view, "Fit"))
                        .on_hover_text("Fit the device to the window, up to actual size (⌘9)")
                        .clicked()
                    {
                        self.fit_to_view = !self.fit_to_view;
                    }

                    ui.add_space(4.0);
                }
            }
        }
    }

    pub fn zoom_in(&mut self) {
        self.set_zoom(self.zoom * ZOOM_STEP);
    }

    pub fn zoom_out(&mut self) {
        self.set_zoom(self.zoom / ZOOM_STEP);
    }

    pub fn actual_size(&mut self) {
        self.set_zoom(1.0);
    }

    pub fn zoom_to_fit(&mut self) {
        self.fit_to_view = true;
    }

    fn set_zoom(&mut self, zoom: f32) {
        self.zoom = zoom.clamp(MIN_ZOOM, MAX_ZOOM);
        self.fit_to_view = false;
    }

    /// Where devices come from, a custom screen's size and the background, for the sidebar.
    pub fn screen_settings(&mut self, ui: &mut Ui) {
        theme::property_row(ui, "Devices", |ui| self.device_source_picker(ui));
        theme::caption(ui, self.source_summary());

        if self.device_id == Device::CUSTOM_ID {
            self.custom_screen_size(ui);
        }

        theme::property_row(ui, "Background", |ui| {
            color_field::color_field(ui, &mut self.background_color);

            if let Some(image) = &self.background_image {
                if ui
                    .button("Remove Image")
                    .on_hover_text(image.path.display().to_string())
                    .clicked()
                {
                    self.set_background_image(None);
                }
            } else if ui
                .button("Image…")
                .on_hover_text("Show a PNG behind the text, like a watch face design")
                .clicked()
                && let Some(path) = rfd::FileDialog::new()
                    .add_filter("PNG image", &["png"])
                    .pick_file()
            {
                self.set_background_image(Some(path));
            }
        });

        self.canvas_settings_rows(ui);
    }

    /// The canvas colour and whether device images lose their white page.
    fn canvas_settings_rows(&mut self, ui: &mut Ui) {
        theme::property_row(ui, "Canvas", |ui| {
            let mut color = self.canvas_color(ui);

            if color_field::color_field(ui, &mut color)
                .on_hover_text("The colour around the device")
                .changed()
            {
                self.canvas.color = Some([color.r(), color.g(), color.b()]);
            }

            if self.canvas.color.is_some()
                && ui
                    .button("Reset")
                    .on_hover_text("Follow the light or dark appearance")
                    .clicked()
            {
                self.canvas.color = None;
            }
        });

        theme::property_row(ui, "Device art", |ui| {
            ui.label("Remove white");
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if theme::toggle(ui, &mut self.canvas.remove_device_white)
                    .on_hover_text(
                        "Clear the white page most Connect IQ device images are drawn on",
                    )
                    .changed()
                {
                    // Images are prepared once when loaded, so they load again.
                    self.device_art.clear();
                }
            });
        });
    }

    /// A search field and the devices matching it. Enter picks the first match.
    fn device_list(&mut self, ui: &mut Ui) {
        ui.set_width(DEVICE_LIST_WIDTH);
        let search = theme::text_field(
            ui,
            egui::TextEdit::singleline(&mut self.device_search)
                .hint_text("Search, e.g. fenix 8")
                .desired_width(f32::INFINITY),
        );

        if ui.memory(|memory| memory.focused().is_none()) {
            search.request_focus();
        }

        // The always offered screens can be resized, so their entries are made fresh.
        let always_offered: Vec<DeviceEntry> = self
            .always_offered()
            .into_iter()
            .map(DeviceEntry::new)
            .collect();
        let search_key = SearchKey::new(&self.device_search);
        let matches: Vec<&DeviceEntry> = always_offered
            .iter()
            .chain(&self.device_entries)
            .filter(|entry| entry.search_key.matches(&search_key))
            .collect();
        let enter_pressed =
            search.lost_focus() && ui.input(|input| input.key_pressed(egui::Key::Enter));
        let mut picked = matches
            .first()
            .filter(|_| enter_pressed)
            .map(|entry| entry.id.clone());

        if picked.is_none() {
            ui.add_space(4.0);
            let mut list = ScrollArea::vertical()
                .max_height(DEVICE_LIST_HEIGHT)
                // A fixed size, since a popup sized from the previous frame's matches stays
                // small when more matches come back.
                .auto_shrink(false);

            // New matches start from the top, not wherever the previous ones were scrolled to.
            if search.changed() {
                list = list.vertical_scroll_offset(0.0);
            }

            list.show(ui, |ui| {
                if matches.is_empty() {
                    ui.label("No matching devices");
                }

                for entry in &matches {
                    let selected = self.device_id == entry.id;
                    let screen =
                        egui::RichText::new(&entry.screen).color(theme::secondary_text_color(ui));
                    let row = ui
                        .add(
                            egui::Button::selectable(selected, entry.name.as_str())
                                .right_text(screen)
                                .truncate()
                                .min_size(vec2(ui.available_width(), 0.0)),
                        )
                        .on_hover_text(&entry.name);

                    if selected && self.reveal_selected_device {
                        row.scroll_to_me(Some(egui::Align::Center));
                        self.reveal_selected_device = false;
                    }

                    if row.clicked() {
                        picked = Some(entry.id.clone());
                    }
                }
            });
        }

        if let Some(id) = picked {
            self.pick_device(id);
            ui.close();
        }
    }

    /// A device's resolution and kind of display, like "454×454 amoled".
    fn screen_description(device: &Device) -> String {
        let size = format!("{}×{}", device.width, device.height);
        // Generic screens have no display type, but a 1-bit screen is worth knowing about.
        let display = match device.display_type.as_str() {
            "" if device.bits_per_pixel == 1 => "1-bit",
            display => display,
        };

        if display.is_empty() {
            size
        } else {
            format!("{size} {display}")
        }
    }

    fn device_label(device: &Device) -> String {
        format!(
            "{}  ({})",
            device.display_name,
            Self::screen_description(device)
        )
    }

    /// Chooses between the installed SDK, an SDK in another folder and generic screens.
    fn device_source_picker(&mut self, ui: &mut Ui) {
        let selected = match self.source {
            DeviceSource::InstalledSdk => "Connect IQ SDK",
            DeviceSource::Folder(_) => "SDK in folder",
            DeviceSource::GenericScreens => "Generic screens",
        };
        let mut chosen = None;

        ComboBox::from_id_salt("device-source")
            .icon(theme::popup_chevrons)
            .selected_text(selected)
            .width(ui.available_width())
            .show_ui(ui, |ui| {
                if ui
                    .selectable_label(self.source == DeviceSource::InstalledSdk, "Connect IQ SDK")
                    .on_hover_text("Devices from the SDK Manager's default location")
                    .clicked()
                {
                    chosen = Some(DeviceSource::InstalledSdk);
                }

                if ui
                    .selectable_label(
                        matches!(self.source, DeviceSource::Folder(_)),
                        "SDK in Another Folder…",
                    )
                    .clicked()
                    && let Some(folder) = rfd::FileDialog::new()
                        .set_title("Choose the ConnectIQ or Devices folder")
                        .pick_folder()
                {
                    chosen = Some(DeviceSource::Folder(folder));
                }

                if ui
                    .selectable_label(
                        self.source == DeviceSource::GenericScreens,
                        "Generic screens",
                    )
                    .on_hover_text("Plain round and square screens, without an SDK")
                    .clicked()
                {
                    chosen = Some(DeviceSource::GenericScreens);
                }
            });

        if let Some(source) = chosen {
            self.set_source(source);
        }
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

        format!("{} devices from {folder}", self.catalog.sdk_device_count())
    }

    fn custom_screen_size(&mut self, ui: &mut Ui) {
        let screen = &mut self.custom_screen;

        theme::property_row(ui, "Size", |ui| {
            theme::number_field(
                ui,
                egui::DragValue::new(&mut screen.width).range(16..=MAX_CUSTOM_SIDE),
            );
            ui.label("×");
            theme::number_field(
                ui,
                egui::DragValue::new(&mut screen.height).range(16..=MAX_CUSTOM_SIDE),
            );
        });
        theme::property_row(ui, "Shape", |ui| {
            theme::segmented(
                ui,
                &mut screen.shape,
                &[
                    (ScreenShape::Round, "Round"),
                    (ScreenShape::Rectangle, "Rectangle"),
                ],
            );
        });
    }

    /// Picks the zoom that fits the device into `available`, unless the user chose one.
    pub fn fit_zoom(&mut self, ui: &Ui, available: Vec2) {
        if !self.fit_to_view {
            return;
        }

        let device = selected_device(
            &self.device_id,
            &self.custom_screen,
            &self.playdate_screen,
            &self.catalog,
        );

        if let Some(device) = device {
            let layout = self
                .device_art
                .layout(ui, device, self.canvas.remove_device_white);
            self.zoom = fitted_zoom(layout.size, available);
        }
    }

    /// Draws the device with every text layer, letting layers be dragged around.
    pub fn canvas(&mut self, ui: &mut Ui, fonts: &LayerFonts) {
        let background_texture = self.background_texture(ui);
        let device = selected_device(
            &self.device_id,
            &self.custom_screen,
            &self.playdate_screen,
            &self.catalog,
        );
        let Some(device) = device else {
            ui.label("No devices found.");

            return;
        };

        let shape = device.shape;
        let screen_size = vec2(device.width as f32, device.height as f32);
        let ArtLayout {
            texture: device_art,
            size: art_size,
            screen_offset,
        } = self
            .device_art
            .layout(ui, device, self.canvas.remove_device_white);
        let art_size = art_size * self.zoom;
        let viewport = ui.clip_rect();
        // The whole canvas takes clicks, so clicking beside the device deselects text.
        let (response, painter) =
            ui.allocate_painter(art_size.max(ui.available_size()), Sense::click_and_drag());
        let art_rect = Rect::from_center_size(response.rect.center(), art_size);
        let mapping = ScreenMapping {
            screen_rect: Rect::from_min_size(
                art_rect.min + screen_offset * self.zoom,
                screen_size * self.zoom,
            ),
            zoom: self.zoom,
        };
        let full_uv = Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0));

        painter.rect_filled(mapping.screen_rect, 0.0, self.background_color);

        if let Some(background) = &background_texture {
            painter.image(
                background.id(),
                mapping.screen_rect,
                full_uv,
                Color32::WHITE,
            );
        }

        for layer in &self.layers {
            if let Some(built) = fonts.of(layer) {
                Self::paint_layer(&painter, &mapping, built, layer);
            }
        }

        Self::paint_round_screen_mask(&painter, &mapping, shape, self.canvas_color(ui));

        if let Some(texture) = &device_art {
            painter.image(texture.id(), art_rect, full_uv, Color32::WHITE);
        }

        self.handle_dragging(&response, &mapping, fonts);
        self.pan(&response, viewport);
        self.zoom_with_scroll(ui, &response, art_rect, viewport);
        self.nudge_selected(ui);
        self.paint_selection(&painter, &mapping, fonts, theme::accent_color(ui));
        Self::paint_guides(&painter, &mapping, &self.guides);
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

    /// Covers the corners of a round screen, which device artwork may leave see-through once
    /// its white surround is cleared.
    fn paint_round_screen_mask(
        painter: &egui::Painter,
        mapping: &ScreenMapping,
        shape: ScreenShape,
        canvas_color: Color32,
    ) {
        if shape != ScreenShape::Round {
            return;
        }

        let color = canvas_color;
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
        fonts: &LayerFonts,
    ) {
        if response.drag_started() || response.clicked() {
            let pointer = response
                .interact_pointer_pos()
                .map(|position| mapping.to_screen(position));
            self.selected_layer = pointer.and_then(|pointer| self.layer_at(pointer, fonts));
            self.dragged_layer = self.selected_layer.filter(|_| response.drag_started());
            self.drag_offset = Vec2::ZERO;

            if let Some(layer) = self.dragged_layer.and_then(|index| self.layers.get(index)) {
                self.drag_start = (layer.x, layer.y);
            }
        }

        if let Some(index) = self.dragged_layer
            && response.dragged()
        {
            self.drag_offset += response.drag_delta() / mapping.zoom;
            // Holding the command key places a text freely, like in design apps.
            let snapping = !response.ctx.input(|input| input.modifiers.command);
            self.guides = self.move_dragged(index, mapping, fonts, snapping);
        }

        if response.drag_stopped() {
            self.dragged_layer = None;
            self.guides.clear();
        }
    }

    /// Scrolls the canvas along with a drag that began beside every text, since scrolling zooms.
    fn pan(&mut self, response: &egui::Response, viewport: Rect) {
        if self.dragged_layer.is_some() || !response.dragged() {
            return;
        }

        let offset = viewport.min - response.rect.min;
        self.pending_scroll = Some(offset - response.drag_delta());
        response.ctx.set_cursor_icon(egui::CursorIcon::Grabbing);
    }

    /// Zooms when scrolling or pinching over the canvas, around the middle of the view rather
    /// than the pointer, so the device never drifts aside and jumps back as it's centred.
    fn zoom_with_scroll(
        &mut self,
        ui: &Ui,
        response: &egui::Response,
        art_rect: Rect,
        viewport: Rect,
    ) {
        if !response.hovered() {
            return;
        }

        // As fast as egui zooms with the command key held, which also lands in the pinch delta.
        let speed = ui
            .ctx()
            .options(|options| options.input_options.scroll_zoom_speed);
        let (scrolled, pinched) = ui.input(|input| (input.smooth_scroll_delta, input.zoom_delta()));
        let factor = pinched * (speed * (scrolled.x + scrolled.y)).exp();
        let old_zoom = self.zoom;
        self.set_zoom(old_zoom * factor);

        if self.zoom == old_zoom {
            return;
        }

        self.pending_scroll = Some(scroll_keeping_point(
            art_rect,
            viewport,
            viewport.center(),
            self.zoom / old_zoom,
        ));
        ui.ctx().request_repaint();
    }

    /// Where the canvas should be scrolled to next, taken once.
    pub fn take_pending_scroll(&mut self) -> Option<Vec2> {
        self.pending_scroll.take()
    }

    /// Moves the selected text a pixel with the arrow keys, or ten holding Shift, unless a
    /// field is being typed in.
    fn nudge_selected(&mut self, ui: &Ui) {
        let Some(layer) = self
            .selected_layer
            .and_then(|index| self.layers.get_mut(index))
        else {
            return;
        };

        if ui.ctx().egui_wants_keyboard_input() {
            return;
        }

        let (dx, dy) = ui.input_mut(nudge);
        layer.x += dx;
        layer.y += dy;
    }

    /// Moves the dragged text to where it's been dragged, snapped to what it lines up with
    /// unless `snapping` is off, returning the guides to show.
    fn move_dragged(
        &mut self,
        index: usize,
        mapping: &ScreenMapping,
        fonts: &LayerFonts,
        snapping: bool,
    ) -> Vec<Guide> {
        let bounds = |layer: &TextLayer| {
            let built = fonts.of(layer)?;
            let (left, top, width, height) = layer.bounds(&built.font);

            Some(Rect::from_min_size(
                pos2(left as f32, top as f32),
                vec2(width as f32, height as f32),
            ))
        };
        let others: Vec<Rect> = self
            .layers
            .iter()
            .enumerate()
            .filter(|(other, _)| *other != index)
            .filter_map(|(_, layer)| bounds(layer))
            .collect();
        let Some(layer) = self.layers.get_mut(index) else {
            return Vec::new();
        };
        layer.x = self.drag_start.0 + self.drag_offset.x.round() as i32;
        layer.y = self.drag_start.1 + self.drag_offset.y.round() as i32;

        let Some(moving) = bounds(layer).filter(|_| snapping) else {
            return Vec::new();
        };
        let screen = mapping.screen_rect.size() / mapping.zoom;
        let (shift, guides) = snap(moving, &others, screen, SNAP_DISTANCE / mapping.zoom);
        layer.x += shift.x as i32;
        layer.y += shift.y as i32;

        guides
    }

    fn paint_guides(painter: &egui::Painter, mapping: &ScreenMapping, guides: &[Guide]) {
        let stroke = Stroke::new(1.0, GUIDE_COLOR);

        for guide in guides {
            let (start, end) = if guide.vertical {
                (
                    mapping.to_canvas(guide.position, guide.from),
                    mapping.to_canvas(guide.position, guide.to),
                )
            } else {
                (
                    mapping.to_canvas(guide.from, guide.position),
                    mapping.to_canvas(guide.to, guide.position),
                )
            };
            painter.line_segment([start, end], stroke);
        }
    }

    /// The topmost layer under a screen position.
    fn layer_at(&self, position: Vec2, fonts: &LayerFonts) -> Option<usize> {
        self.layers.iter().rposition(|layer| {
            let Some(built) = fonts.of(layer) else {
                return false;
            };
            let (left, top, width, height) = layer.bounds(&built.font);
            let bounds = Rect::from_min_size(
                pos2(left as f32, top as f32),
                vec2(width as f32, height as f32),
            );

            bounds.contains(position.to_pos2())
        })
    }

    fn paint_selection(
        &self,
        painter: &egui::Painter,
        mapping: &ScreenMapping,
        fonts: &LayerFonts,
        color: Color32,
    ) {
        let Some(layer) = self.selected_layer.and_then(|index| self.layers.get(index)) else {
            return;
        };
        let Some(built) = fonts.of(layer) else {
            return;
        };

        let (left, top, width, height) = layer.bounds(&built.font);
        let rect = Rect::from_min_size(
            mapping.to_canvas(left as f32, top as f32),
            vec2(width as f32, height as f32) * mapping.zoom,
        );
        painter.rect_stroke(rect, 0.0, Stroke::new(1.5, color), StrokeKind::Outside);
    }

    pub fn selected_layer(&self) -> Option<usize> {
        self.selected_layer
    }

    /// The texts on the screen as a list to pick from, with buttons to add and remove them.
    pub fn text_list(&mut self, ui: &mut Ui, fonts: &LayerFonts) {
        theme::list_frame(ui).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 2.0;

            if self.layers.is_empty() {
                theme::list_placeholder(
                    ui,
                    "No texts. Add one to preview the font.",
                    LIST_ROW_HEIGHT,
                );
            }

            for (index, layer) in self.layers.iter().enumerate() {
                let name = if layer.text.trim().is_empty() {
                    "Empty text".to_owned()
                } else {
                    layer.text.clone()
                };
                let mut row = egui::Button::selectable(self.selected_layer == Some(index), name)
                    .truncate()
                    .min_size(vec2(ui.available_width(), LIST_ROW_HEIGHT));

                // With one font there's nothing to tell apart.
                if !fonts.ids.is_empty()
                    && let Some(id) = layer.font.as_deref().or(fonts.edited_id)
                {
                    row = row.shortcut_text(id);
                }

                if ui.add(row).clicked() {
                    self.selected_layer = Some(index);
                }
            }
        });

        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 2.0;

            if ui
                .add(theme::icon_button("+"))
                .on_hover_text("Add a text")
                .clicked()
            {
                self.add_layer(fonts);
            }

            let selected = self
                .selected_layer
                .filter(|index| *index < self.layers.len());

            if ui
                .add_enabled(selected.is_some(), theme::icon_button("−"))
                .on_hover_text("Remove the selected text")
                .clicked()
                && let Some(index) = selected
            {
                self.layers.remove(index);
                self.selected_layer = None;
            }

            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui
                    .button("Center All")
                    .on_hover_text(
                        "Move every text to the middle of the screen, e.g. after changing device",
                    )
                    .clicked()
                {
                    self.center_layers(fonts, 0..=self.layers.len().saturating_sub(1));
                }
            });
        });
    }

    fn add_layer(&mut self, fonts: &LayerFonts) {
        let template = self.layers.last().cloned();
        let ink = screen_colors(&self.device_id).1;
        let (width, height) = self.screen_size();
        self.layers.push(TextLayer {
            y: height as i32 * 3 / 4,
            x: width as i32 / 2,
            ..template.unwrap_or(TextLayer {
                text: "123".to_owned(),
                x: 0,
                y: 0,
                color: ink,
                justify: Justify::Center,
                vertical_center: true,
                font: fonts.edited_id.map(str::to_owned),
            })
        });
        self.selected_layer = Some(self.layers.len() - 1);
    }

    /// The selected text's content, position, alignment and colour, for the inspector.
    pub fn text_inspector(&mut self, ui: &mut Ui, fonts: &LayerFonts) {
        let Some(index) = self
            .selected_layer
            .filter(|index| *index < self.layers.len())
        else {
            theme::placeholder(ui, "Select a text on the screen or in the sidebar.");

            return;
        };

        let layer = &mut self.layers[index];
        let mut center = false;

        theme::section(ui, "Text", |ui| {
            theme::text_field(
                ui,
                egui::TextEdit::singleline(&mut layer.text).desired_width(f32::INFINITY),
            );

            if !fonts.ids.is_empty() {
                theme::property_row(ui, "Font", |ui| {
                    ComboBox::from_id_salt("text font")
                        .icon(theme::popup_chevrons)
                        .selected_text(layer.font.as_deref().unwrap_or("Edited font"))
                        .width(ui.available_width())
                        .show_ui(ui, |ui| {
                            for id in fonts.ids {
                                ui.selectable_value(&mut layer.font, Some(id.clone()), id);
                            }
                        });
                });
            }

            theme::property_row(ui, "Colour", |ui| {
                color_field::color_field(ui, &mut layer.color);
            });
        });

        theme::section(ui, "Position", |ui| {
            theme::property_row(ui, "Point", |ui| {
                theme::number_field(ui, egui::DragValue::new(&mut layer.x).prefix("x "));
                theme::number_field(ui, egui::DragValue::new(&mut layer.y).prefix("y "));
            });
            theme::property_row(ui, "Alignment", |ui| {
                let options = Justify::ALL.map(|justify| (justify, justify.label()));
                theme::segmented(ui, &mut layer.justify, &options);
            });
            theme::property_row(ui, "", |ui| {
                ui.checkbox(&mut layer.vertical_center, "Center vertically on y")
                    .on_hover_text("Like Graphics.TEXT_JUSTIFY_VCENTER");
            });
            theme::property_row(ui, "", |ui| {
                center = ui
                    .button("Center on Screen")
                    .on_hover_text("Move this text to the middle of the screen")
                    .clicked();
            });
        });

        if center {
            self.center_layers(fonts, index..=index);
        }
    }

    fn center_layers(&mut self, fonts: &LayerFonts, indices: std::ops::RangeInclusive<usize>) {
        let (width, height) = self.screen_size();

        for layer in self.layers.get_mut(indices).into_iter().flatten() {
            if let Some(built) = fonts.of(layer) {
                layer.center_on(&built.font, width, height);
            }
        }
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

/// The device with `id`, from the screens always offered or the catalog.
fn selected_device<'a>(
    id: &str,
    custom_screen: &'a Device,
    playdate_screen: &'a Device,
    catalog: &'a DeviceCatalog,
) -> Option<&'a Device> {
    match id {
        Device::CUSTOM_ID => Some(custom_screen),
        Device::PLAYDATE_ID => Some(playdate_screen),
        id => catalog.find(id),
    }
}

/// The default screen colour and text colour of a screen.
fn screen_colors(device_id: &str) -> (Color32, Color32) {
    if device_id == Device::PLAYDATE_ID {
        (PLAYDATE_SCREEN_COLOR, PLAYDATE_INK_COLOR)
    } else {
        (Color32::BLACK, Color32::WHITE)
    }
}

/// Device artwork, optionally without the white page Garmin draws most devices on.
fn load_device_texture(
    ui: &Ui,
    path: &Path,
    name: &str,
    remove_white: bool,
) -> Result<TextureHandle, String> {
    let mut pixmap = tiny_skia::Pixmap::load_png(path)
        .map_err(|error| format!("could not read {}: {error}", path.display()))?;

    if remove_white {
        let (width, height) = (pixmap.width() as usize, pixmap.height() as usize);
        device_art::clear_white_surround(pixmap.data_mut(), width, height);
    }

    Ok(texture_from_pixmap(ui, &pixmap, name))
}

/// Uploads a picture, smoothed when scaled, as artwork and backgrounds are photos.
fn texture_from_pixmap(ui: &Ui, pixmap: &tiny_skia::Pixmap, name: &str) -> TextureHandle {
    let image = ColorImage::from_rgba_premultiplied(
        [pixmap.width() as usize, pixmap.height() as usize],
        pixmap.data(),
    );

    ui.ctx().load_texture(name, image, TextureOptions::LINEAR)
}

#[cfg(test)]
mod tests {
    use glyphsmith_core::bmfont::BitmapFontBuilder;

    use super::*;
    use crate::test_support::sample_project;

    #[test]
    fn arrow_keys_nudge_a_pixel_or_ten_holding_shift() {
        let press = |key, modifiers| egui::Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers,
        };
        let input = egui::RawInput {
            events: vec![
                press(egui::Key::ArrowRight, egui::Modifiers::NONE),
                press(egui::Key::ArrowRight, egui::Modifiers::NONE),
                press(egui::Key::ArrowUp, egui::Modifiers::SHIFT),
            ],
            ..Default::default()
        };
        let mut moved = (0, 0);
        let mut output =
            egui::Context::default().run_pass(input, |context| moved = context.input_mut(nudge));
        output.textures_delta.clear();

        assert_eq!(moved, (2, -10));
    }

    #[test]
    fn zooming_keeps_the_middle_of_the_view_in_place() {
        let viewport = Rect::from_min_size(pos2(0.0, 0.0), vec2(200.0, 200.0));
        let art = Rect::from_min_size(pos2(50.0, 50.0), vec2(100.0, 100.0));

        // Still smaller than the viewport, it stays centred with nothing to scroll.
        assert_eq!(
            scroll_keeping_point(art, viewport, viewport.center(), 1.5),
            Vec2::ZERO
        );

        // Grown past the viewport, the art's middle lands 200 in and is scrolled back to the
        // view's middle, so growing through the viewport's size never jumps.
        assert_eq!(
            scroll_keeping_point(art, viewport, viewport.center(), 4.0),
            vec2(100.0, 100.0)
        );

        // Panned aside first, the part in the middle of the view stays there.
        let panned = art.translate(vec2(-30.0, 0.0));
        assert_eq!(
            scroll_keeping_point(panned, viewport, viewport.center(), 4.0),
            vec2(220.0, 100.0)
        );
    }

    fn sample_font() -> BitmapFont {
        BitmapFontBuilder::new(&sample_project()).build().unwrap()
    }

    fn layer(justify: Justify, vertical_center: bool) -> TextLayer {
        TextLayer {
            text: "12".to_owned(),
            x: 200,
            y: 100,
            color: Color32::WHITE,
            justify,
            vertical_center,
            font: None,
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

    impl DevicePreview {
        fn screen_side_for_test(&self) -> Option<u32> {
            self.reference_screen().map(|screen| screen.shorter_side())
        }
    }

    fn face_text(text: &str, color: Option<&str>) -> FaceText {
        FaceText {
            font: "Time".to_owned(),
            text: text.to_owned(),
            x: 0.5,
            y: 0.25,
            color: color.map(str::to_owned),
            justify: None,
        }
    }

    #[test]
    fn places_face_texts_by_their_share_of_the_screen_and_tells_when_they_move() {
        let mut preview =
            DevicePreview::new(DeviceSource::GenericScreens, CanvasSettings::default());
        let texts = [face_text("10:42", None), face_text("TUE", Some("#ff8000"))];
        preview.load_face_texts(&texts);
        let (width, height) = preview.screen_size();

        assert_eq!(preview.layers[0].x, (width / 2) as i32);
        assert_eq!(preview.layers[0].y, (height as f32 / 4.0).round() as i32);
        assert_eq!(preview.take_face_texts(), None);

        preview.layers[1].x += 10;
        let moved = preview.take_face_texts().unwrap();

        assert!(moved[1].x > 0.5);
        assert_eq!(moved[1].color.as_deref(), Some("#ff8000"));
        assert_eq!(preview.take_face_texts(), None);
    }

    #[test]
    fn keeps_the_selection_when_undoing_changes_a_text() {
        let mut preview =
            DevicePreview::new(DeviceSource::GenericScreens, CanvasSettings::default());
        let texts = [face_text("10:42", None), face_text("TUE", None)];
        preview.load_face_texts(&texts);
        preview.selected_layer = Some(1);

        preview.reload_face_texts(&texts);
        assert_eq!(preview.selected_layer(), Some(1));

        preview.reload_face_texts(&texts[..1]);
        assert_eq!(preview.selected_layer(), None);
    }

    #[test]
    fn leaves_the_screen_colour_out_so_it_follows_the_screen() {
        let mut preview =
            DevicePreview::new(DeviceSource::GenericScreens, CanvasSettings::default());

        // The same colour written another way is still the background shown.
        assert!(preview.background_matches(&Background {
            color: Some("rgba(0,0,0,1)".to_owned()),
            image: None,
        }));

        preview.select_device(Device::PLAYDATE_ID.to_owned());

        assert_eq!(preview.saved_background(), Background::default());
    }

    #[test]
    fn switches_to_playdate_colours_and_back() {
        let mut preview =
            DevicePreview::new(DeviceSource::GenericScreens, CanvasSettings::default());
        preview.load_face_texts(&[face_text("12:34", None)]);

        preview.select_device(Device::PLAYDATE_ID.to_owned());

        assert_eq!(preview.background_color, PLAYDATE_SCREEN_COLOR);
        assert_eq!(preview.layers[0].color, PLAYDATE_INK_COLOR);

        preview.select_device(Device::CUSTOM_ID.to_owned());

        assert_eq!(preview.background_color, Color32::BLACK);
        assert_eq!(preview.layers[0].color, Color32::WHITE);
    }

    #[test]
    fn opens_generic_watch_screens_as_themselves_not_as_custom() {
        let mut preview =
            DevicePreview::new(DeviceSource::GenericScreens, CanvasSettings::default());
        let round = Device::generic(454, 454, ScreenShape::Round).reference_screen();

        assert!(preview.select_reference_screen(&round));
        assert_eq!(preview.device_id, "round-454x454");
    }

    #[test]
    fn stands_in_for_devices_that_are_not_installed() {
        let mut preview =
            DevicePreview::new(DeviceSource::GenericScreens, CanvasSettings::default());
        let venu = ReferenceScreen {
            device: "venu441mm".to_owned(),
            shape: "round".to_owned(),
            ..ReferenceScreen::of_size(390, 390)
        };
        let custom = ReferenceScreen {
            device: Device::CUSTOM_ID.to_owned(),
            ..venu.clone()
        };

        assert!(!preview.offers_screen(&venu));
        assert!(!preview.select_reference_screen(&venu));
        assert_eq!(preview.device_id, Device::CUSTOM_ID);
        assert_eq!(preview.screen_side_for_test(), Some(390));
        assert!(preview.select_reference_screen(&custom));
    }

    #[test]
    fn opens_a_project_on_its_screen() {
        let mut preview =
            DevicePreview::new(DeviceSource::GenericScreens, CanvasSettings::default());

        preview.select_reference_screen(&Device::playdate().reference_screen());

        assert_eq!(preview.screen_side_for_test(), Some(240));
    }

    #[test]
    fn keeps_colours_the_user_picked_when_switching_screens() {
        let mut preview =
            DevicePreview::new(DeviceSource::GenericScreens, CanvasSettings::default());
        preview.load_face_texts(&[face_text("12:34", None)]);
        preview.background_color = Color32::DARK_BLUE;
        preview.layers[0].color = Color32::RED;

        preview.select_device(Device::PLAYDATE_ID.to_owned());

        assert_eq!(preview.background_color, Color32::DARK_BLUE);
        assert_eq!(preview.layers[0].color, Color32::RED);
    }

    #[test]
    fn bundled_playdate_frame_matches_its_screen_position() {
        let frame = tiny_skia::Pixmap::decode_png(PLAYDATE_ART).unwrap();
        let screen = PLAYDATE_SCREEN_OFFSET * PLAYDATE_ART_SCALE;
        let inside = frame
            .pixel(screen.x as u32 + 10, screen.y as u32 + 10)
            .unwrap();
        let bezel = frame
            .pixel(screen.x as u32 - 2, screen.y as u32 + 10)
            .unwrap();

        assert_eq!(inside.alpha(), 0);
        assert_eq!(bezel.alpha(), 255);
        assert!(frame.width() as f32 / PLAYDATE_ART_SCALE > 400.0 + PLAYDATE_SCREEN_OFFSET.x);
    }

    #[test]
    fn fits_device_to_the_smaller_dimension_within_limits() {
        let art = vec2(600.0, 800.0);

        assert_eq!(fitted_zoom(art, vec2(1200.0, 400.0)), 0.5);
        assert_eq!(fitted_zoom(art, vec2(300.0, 1600.0)), 0.5);
        assert_eq!(fitted_zoom(art, vec2(3000.0, 3000.0)), MAX_FITTED_ZOOM);
        assert_eq!(fitted_zoom(art, vec2(10.0, 10.0)), MIN_ZOOM);
    }

    #[test]
    fn positions_text_by_justification() {
        let font = sample_font();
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
        let font = sample_font();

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
        let font = sample_font();

        assert_eq!(layer(Justify::Left, false).bounds(&font).1, 100);
        assert_eq!(
            layer(Justify::Left, true).bounds(&font).1,
            100 - font.line_height / 2
        );
    }
}
