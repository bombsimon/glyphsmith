//! Conversions between project values and what the user types or picks.

use egui::Color32;
use glyphsmith_core::color::parse_css_color;

/// Reads a snowb CSS colour, falling back to white for colours it can't read.
pub fn color_from_css(text: &str) -> Color32 {
    parse_css_color(text)
        .map(|color| {
            let color = color.to_color_u8();

            Color32::from_rgba_unmultiplied(color.red(), color.green(), color.blue(), color.alpha())
        })
        .unwrap_or(Color32::WHITE)
}

/// Writes a colour the way snowb stores it, such as `rgba(255,255,255,1)`.
pub fn color_to_css(color: Color32) -> String {
    let [red, green, blue, alpha] = color.to_srgba_unmultiplied();
    let opacity = (alpha as f32 / 255.0 * 100.0).round() / 100.0;

    format!("rgba({red},{green},{blue},{opacity})")
}

/// Reads a single character typed as itself or as a code point like `U+F004`.
pub fn parse_character(text: &str) -> Option<char> {
    let text = text.trim();

    if let Some(hex) = text
        .strip_prefix("U+")
        .or_else(|| text.strip_prefix("u+"))
        .filter(|hex| !hex.is_empty())
    {
        return u32::from_str_radix(hex, 16).ok().and_then(char::from_u32);
    }

    let mut characters = text.chars();

    match (characters.next(), characters.next()) {
        (Some(character), None) => Some(character),
        _ => None,
    }
}

/// Shows a character as `U+F004` when it would not be visible on its own.
pub fn describe_character(character: char) -> String {
    let private_use = matches!(character as u32, 0xE000..=0xF8FF | 0xF0000..=0x10FFFF);

    if private_use || character.is_control() || character.is_whitespace() {
        format!("U+{:04X}", character as u32)
    } else {
        character.to_string()
    }
}

/// Whether every word of `search` appears in `text`, ignoring case and accents.
pub fn matches_search(text: &str, search: &str) -> bool {
    let text = fold_for_search(text);

    fold_for_search(search)
        .split_whitespace()
        .all(|word| text.contains(word))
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
        assert!(matches_search("fēnix® 8 43mm", "FENIX 43"));
        assert!(matches_search("fēnix® 8 43mm", "43mm fēnix"));
        assert!(matches_search("anything", ""));
        assert!(!matches_search("fēnix® 8 43mm", "venu"));
    }

    #[test]
    fn round_trips_colors_through_css() {
        let color = Color32::from_rgba_unmultiplied(255, 128, 0, 255);

        assert_eq!(color_to_css(color), "rgba(255,128,0,1)");
        assert_eq!(color_from_css(&color_to_css(color)), color);
    }

    #[test]
    fn falls_back_to_white_for_unknown_colors() {
        assert_eq!(color_from_css("tomato"), Color32::WHITE);
    }

    #[test]
    fn parses_characters_and_code_points() {
        assert_eq!(parse_character("#"), Some('#'));
        assert_eq!(parse_character("U+F004"), Some('\u{f004}'));
        assert_eq!(parse_character(" u+41 "), Some('A'));
        assert_eq!(parse_character("ab"), None);
        assert_eq!(parse_character("U+"), None);
        assert_eq!(parse_character("U+D800"), None);
    }

    #[test]
    fn describes_invisible_characters_by_code_point() {
        assert_eq!(describe_character('7'), "7");
        assert_eq!(describe_character(' '), "U+0020");
        assert_eq!(describe_character('\u{f004}'), "U+F004");
    }
}
