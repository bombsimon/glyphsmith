//! The built font page, as the texture the preview draws from and as a panel to pick glyphs.

use egui::{
    Color32, ColorImage, Rect, Sense, Stroke, StrokeKind, TextureHandle, TextureOptions, Ui, pos2,
    vec2,
};
use glyphsmith_core::bmfont::BitmapFont;

const SELECTION_COLOR: Color32 = Color32::from_rgb(240, 190, 60);

/// A built font and its page uploaded as a texture.
pub struct BuiltFont {
    pub font: BitmapFont,
    /// White with the page brightness as alpha, so text can be tinted any colour.
    pub texture: TextureHandle,
}

impl BuiltFont {
    pub fn new(ui: &Ui, font: BitmapFont) -> Self {
        let rgba: Vec<u8> = font
            .page
            .brightness
            .iter()
            .flat_map(|brightness| [255, 255, 255, *brightness])
            .collect();
        let image = ColorImage::from_rgba_unmultiplied(
            [font.page.width as usize, font.page.height as usize],
            &rgba,
        );
        // Nearest keeps glyph pixels crisp when zoomed, as they are on the watch.
        let texture = ui
            .ctx()
            .load_texture("font-page", image, TextureOptions::NEAREST);

        Self { font, texture }
    }

    /// The page as exported, white on black, with the selected glyph outlined.
    pub fn page_view(&self, ui: &mut Ui, selected: &mut Option<char>) {
        let font = &self.font;
        let page_size = vec2(font.page.width as f32, font.page.height as f32);
        let scale = (ui.available_width() / page_size.x).clamp(0.25, 4.0);
        let (response, painter) = ui.allocate_painter(page_size * scale, Sense::click());
        let full_uv = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
        painter.rect_filled(response.rect, 0.0, Color32::BLACK);
        painter.image(self.texture.id(), response.rect, full_uv, Color32::WHITE);
        let glyph_rect = |x: u32, y: u32, width: u32, height: u32| {
            Rect::from_min_size(
                response.rect.min + vec2(x as f32, y as f32) * scale,
                vec2(width as f32, height as f32) * scale,
            )
        };

        if response.clicked()
            && let Some(pointer) = response.interact_pointer_pos()
        {
            *selected = font
                .glyphs
                .iter()
                .find(|glyph| {
                    glyph_rect(glyph.x, glyph.y, glyph.width, glyph.height).contains(pointer)
                })
                .map(|glyph| glyph.letter)
                .or(*selected);
        }

        if let Some(glyph) = selected.and_then(|letter| font.glyph(letter)) {
            painter.rect_stroke(
                glyph_rect(glyph.x, glyph.y, glyph.width, glyph.height),
                0.0,
                Stroke::new(1.0, SELECTION_COLOR),
                StrokeKind::Outside,
            );
        }

        ui.label(format!(
            "{} × {} px · {} glyphs · line height {} · base {}",
            font.page.width,
            font.page.height,
            font.glyphs.len(),
            font.line_height,
            font.base
        ));
    }
}
