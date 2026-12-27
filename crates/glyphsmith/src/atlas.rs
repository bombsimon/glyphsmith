//! The built font's pages, as the textures the preview draws from and as a panel to pick
//! glyphs.

use eframe::egui::{
    self, Align2, Color32, ColorImage, Rect, Response, Sense, Stroke, StrokeKind, TextureHandle,
    TextureOptions, Ui, Vec2, pos2, vec2,
};
use glyphsmith_core::bmfont::{BitmapFont, BitmapGlyph, Page};
use glyphsmith_core::character;

use crate::theme;

/// Room around the page for the marker of a selected glyph.
const PAGE_INSET: f32 = 3.0;

/// Room for a glyph in the sidebar's grid, about the size of a large icon.
pub const GLYPH_TILE_SIZE: f32 = 44.0;
const GLYPH_TILE_INSET: f32 = 6.0;

/// A built font and its pages uploaded as textures.
pub struct BuiltFont {
    pub font: BitmapFont,
    /// One for each page, white with its brightness as alpha, so text can be tinted any
    /// colour.
    textures: Vec<TextureHandle>,
}

/// Nearest keeps glyph pixels crisp when zoomed, as they are on the watch.
const PAGE_TEXTURE_OPTIONS: TextureOptions = TextureOptions::NEAREST;

impl BuiltFont {
    pub fn new(ui: &Ui, font: BitmapFont) -> Self {
        let mut built = Self {
            font,
            textures: Vec::new(),
        };
        built.upload(ui.ctx());

        built
    }

    /// Swaps in a newly built font, reusing the textures of the old one.
    pub fn replace(&mut self, ui: &Ui, font: BitmapFont) {
        self.font = font;
        self.upload(ui.ctx());
    }

    fn upload(&mut self, context: &egui::Context) {
        self.textures.truncate(self.font.pages.len());

        for (index, page) in self.font.pages.iter().enumerate() {
            match self.textures.get_mut(index) {
                Some(texture) => texture.set(Self::page_image(page), PAGE_TEXTURE_OPTIONS),
                None => self.textures.push(context.load_texture(
                    format!("font-page-{index}"),
                    Self::page_image(page),
                    PAGE_TEXTURE_OPTIONS,
                )),
            }
        }
    }

    fn page_image(page: &Page) -> ColorImage {
        let pixels = page
            .brightness
            .iter()
            .map(|brightness| Color32::from_white_alpha(*brightness))
            .collect();

        ColorImage::new([page.width as usize, page.height as usize], pixels)
    }

    /// Where a glyph is drawn from: its page's texture and its place on it, as a share of the
    /// page.
    pub fn glyph_texture(&self, glyph: &BitmapGlyph) -> (&TextureHandle, Rect) {
        let page = self.font.page_of(glyph);
        let page_size = vec2(page.width as f32, page.height as f32);
        let uv = Rect::from_min_size(
            (vec2(glyph.x as f32, glyph.y as f32) / page_size).to_pos2(),
            vec2(glyph.width as f32, glyph.height as f32) / page_size,
        );

        (&self.textures[glyph.page as usize], uv)
    }

    /// The pages as exported, white on black, with the selected glyph outlined.
    pub fn page_view(&self, ui: &mut Ui, selected: &mut Option<char>) {
        let count = self.font.pages.len();

        for (index, page) in self.font.pages.iter().enumerate() {
            if count > 1 {
                theme::caption(ui, format!("Page {} of {count}", index + 1));
            }

            self.single_page_view(ui, index as u32, page, selected);
        }

        let font = &self.font;
        let first = &font.pages[0];
        theme::caption(
            ui,
            format!(
                "{} × {} px, {} glyphs, line height {}, base {}",
                first.width,
                first.height,
                font.glyphs.len(),
                font.line_height,
                font.base
            ),
        );
    }

    fn single_page_view(&self, ui: &mut Ui, index: u32, page: &Page, selected: &mut Option<char>) {
        let font = &self.font;
        let on_page = |glyph: &&BitmapGlyph| glyph.page == index;
        let page_size = vec2(page.width as f32, page.height as f32);
        let scale = ((ui.available_width() - 2.0 * PAGE_INSET) / page_size.x).clamp(0.25, 4.0);
        let (response, painter) = ui.allocate_painter(
            page_size * scale + Vec2::splat(2.0 * PAGE_INSET),
            Sense::click(),
        );
        // Inset so the marker around a glyph on the page's edge isn't cut off.
        let page_rect = response.rect.shrink(PAGE_INSET);
        let full_uv = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
        painter.rect_filled(page_rect, 0.0, Color32::BLACK);
        painter.image(
            self.textures[index as usize].id(),
            page_rect,
            full_uv,
            Color32::WHITE,
        );
        let glyph_rect = |glyph: &BitmapGlyph| {
            Rect::from_min_size(
                page_rect.min + vec2(glyph.x as f32, glyph.y as f32) * scale,
                vec2(glyph.width as f32, glyph.height as f32) * scale,
            )
        };

        if response.clicked()
            && let Some(pointer) = response.interact_pointer_pos()
        {
            *selected = font
                .glyphs
                .iter()
                .filter(on_page)
                .find(|glyph| glyph_rect(glyph).contains(pointer))
                .map(|glyph| glyph.letter)
                .or(*selected);
        }

        if let Some(glyph) = selected
            .and_then(|letter| font.glyph(letter))
            .filter(|glyph| glyph.page == index)
        {
            painter.rect_stroke(
                glyph_rect(glyph),
                0.0,
                Stroke::new(1.5, theme::accent_color(ui)),
                StrokeKind::Outside,
            );
        }
    }

    /// One glyph drawn from the page and scaled to fit a tile, for picking it from a grid.
    pub fn glyph_tile(&self, ui: &mut Ui, letter: char, selected: bool, patched: bool) -> Response {
        let (rect, response) = ui.allocate_exact_size(Vec2::splat(GLYPH_TILE_SIZE), Sense::click());
        let visuals = ui.visuals();
        let fill = if selected {
            visuals.selection.bg_fill
        } else if response.hovered() {
            visuals.widgets.hovered.weak_bg_fill
        } else {
            visuals.extreme_bg_color
        };
        let painter = ui.painter_at(rect);
        painter.rect_filled(rect, 6.0, fill);
        let text_color = visuals.text_color();

        match self
            .font
            .glyph(letter)
            .filter(|glyph| glyph.width > 0 && glyph.height > 0)
        {
            Some(glyph) => {
                let glyph_size = vec2(glyph.width as f32, glyph.height as f32);
                let room = rect.shrink(GLYPH_TILE_INSET).size();
                // Small glyphs stay pixel sharp at whole multiples, large ones shrink to fit.
                let fit = (room.x / glyph_size.x).min(room.y / glyph_size.y);
                let scale = if fit >= 1.0 { fit.floor() } else { fit };
                let (texture, uv) = self.glyph_texture(glyph);
                painter.image(
                    texture.id(),
                    Rect::from_center_size(rect.center(), glyph_size * scale),
                    uv,
                    text_color,
                );
            }
            None => {
                painter.text(
                    rect.center(),
                    Align2::CENTER_CENTER,
                    character::describe(letter),
                    egui::FontId::proportional(10.0),
                    theme::secondary_text_color(ui),
                );
            }
        }

        if patched {
            painter.circle_filled(
                rect.right_top() + vec2(-6.0, 6.0),
                2.5,
                theme::accent_color(ui),
            );
        }

        // Built only while hovered, as every tile is drawn on every frame.
        response.on_hover_ui(|ui| {
            let description = character::describe(letter);

            ui.label(if patched {
                format!("{description}, drawn from another font")
            } else {
                description
            });
        })
    }
}
