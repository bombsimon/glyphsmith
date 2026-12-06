//! Conversions between project values and what the user types or picks.

use eframe::egui::Color32;
use glyphsmith_core::color::parse_css_color;

/// Reads a snowb CSS colour, falling back to white for colours it can't read.
pub fn color_from_css(text: &str) -> Color32 {
    parse_css_color(text).map_or(Color32::WHITE, |color| {
        let color = color.to_color_u8();

        Color32::from_rgba_unmultiplied(color.red(), color.green(), color.blue(), color.alpha())
    })
}

/// Writes a colour as a project file does, `#ff8000`, or with its opacity as
/// `rgba(255,128,0,0.5)` when it's see-through.
pub fn color_to_css(color: Color32) -> String {
    let [red, green, blue, alpha] = color.to_srgba_unmultiplied();

    if alpha == u8::MAX {
        return format!("#{red:02x}{green:02x}{blue:02x}");
    }

    let opacity = (alpha as f32 / 255.0 * 100.0).round() / 100.0;

    format!("rgba({red},{green},{blue},{opacity})")
}

/// Text prepared once for searching, so long lists aren't folded again on every frame.
#[derive(Debug, Clone)]
pub struct SearchKey(String);

impl SearchKey {
    pub fn new(text: &str) -> Self {
        Self(fold_for_search(text))
    }

    /// Whether every word of a folded search appears in this text.
    pub fn matches(&self, search: &SearchKey) -> bool {
        search
            .0
            .split_whitespace()
            .all(|word| self.0.contains(word))
    }
}

/// Lowercases and drops accents from common Latin letters, so `fenix` finds `fēnix`.
fn fold_for_search(text: &str) -> String {
    text.to_lowercase()
        .chars()
        .map(|character| match character {
            'à' | 'á' | 'â' | 'ã' | 'ä' | 'å' | 'ā' => 'a',
            'ç' | 'č' => 'c',
            'è' | 'é' | 'ê' | 'ë' | 'ē' | 'ě' => 'e',
            'ì' | 'í' | 'î' | 'ï' | 'ī' => 'i',
            'ñ' | 'ň' => 'n',
            'ò' | 'ó' | 'ô' | 'õ' | 'ö' | 'ø' | 'ō' => 'o',
            'š' => 's',
            'ù' | 'ú' | 'û' | 'ü' | 'ū' | 'ů' => 'u',
            'ý' | 'ÿ' => 'y',
            'ž' => 'z',
            other => other,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_every_word_ignoring_case_and_accents() {
        let watch = SearchKey::new("fēnix® 8 43mm");

        assert!(watch.matches(&SearchKey::new("FENIX 43")));
        assert!(watch.matches(&SearchKey::new("43mm fēnix")));
        assert!(watch.matches(&SearchKey::new("")));
        assert!(!watch.matches(&SearchKey::new("venu")));
    }

    #[test]
    fn round_trips_colors_through_css() {
        let color = Color32::from_rgba_unmultiplied(255, 128, 0, 255);

        assert_eq!(color_to_css(color), "#ff8000");
        assert_eq!(color_from_css(&color_to_css(color)), color);
        assert_eq!(color_from_css("tomato"), Color32::WHITE);
    }
}
