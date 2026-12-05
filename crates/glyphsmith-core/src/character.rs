//! Characters as people type and read them, including icon font codes written as `U+F004`.

const CODE_POINT_PREFIX: &str = "U+";

/// Whether a character shows up on its own, outside the font that defines it.
///
/// Private use characters only mean something inside their own font.
pub fn is_visible(character: char) -> bool {
    let private_use = matches!(character as u32, 0xE000..=0xF8FF | 0xF0000..=0x10FFFF);

    !private_use && !character.is_control() && !character.is_whitespace()
}

/// The character's code point, such as `U+F004`.
pub fn code_point(character: char) -> String {
    format!("{CODE_POINT_PREFIX}{:04X}", character as u32)
}

/// Shows a character as itself, or as its code point when it wouldn't be visible.
pub fn describe(character: char) -> String {
    if is_visible(character) {
        character.to_string()
    } else {
        code_point(character)
    }
}

/// Reads a single character typed as itself or as a code point like `U+F004`.
pub fn parse(text: &str) -> Option<char> {
    let text = text.trim();

    if let Some(hex) = text
        .strip_prefix(CODE_POINT_PREFIX)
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

/// The distinct characters of a text in order, without line breaks or other control characters.
pub fn distinct(text: &str) -> impl Iterator<Item = char> + '_ {
    text.char_indices()
        .filter(|(_, character)| !character.is_control())
        .filter(|(index, character)| !text[..*index].contains(*character))
        .map(|(_, character)| character)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_characters_and_code_points() {
        assert_eq!(parse("#"), Some('#'));
        assert_eq!(parse("U+F004"), Some('\u{f004}'));
        assert_eq!(parse(" u+41 "), Some('A'));
        assert_eq!(parse("ab"), None);
        assert_eq!(parse("U+"), None);
        assert_eq!(parse("U+D800"), None);
    }

    #[test]
    fn describes_invisible_characters_by_code_point() {
        assert_eq!(describe('7'), "7");
        assert_eq!(describe(' '), "U+0020");
        assert_eq!(describe('\u{f004}'), "U+F004");
    }

    #[test]
    fn keeps_the_first_of_each_character() {
        assert_eq!(distinct("0110\n2#0").collect::<String>(), "012#");
    }
}
