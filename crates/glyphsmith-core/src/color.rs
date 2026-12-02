//! Parses the CSS colour strings snowb stores, such as `#ffffff` and `rgba(255,255,255,1)`.

use tiny_skia::Color;

/// Parses a hex or `rgb()`/`rgba()` colour, returning `None` for anything else.
pub fn parse_css_color(text: &str) -> Option<Color> {
    let text = text.trim();

    if let Some(hex) = text.strip_prefix('#') {
        return parse_hex(hex);
    }

    let arguments = text
        .strip_prefix("rgba(")
        .or_else(|| text.strip_prefix("rgb("))?
        .strip_suffix(')')?;
    let values: Vec<f32> = arguments
        .split(',')
        .map(|value| value.trim().parse().ok())
        .collect::<Option<_>>()?;

    match values.as_slice() {
        [red, green, blue] => Some(Color::from_rgba8(
            channel(*red),
            channel(*green),
            channel(*blue),
            255,
        )),
        [red, green, blue, alpha] => Color::from_rgba(
            red / 255.0,
            green / 255.0,
            blue / 255.0,
            alpha.clamp(0.0, 1.0),
        ),
        _ => None,
    }
}

fn channel(value: f32) -> u8 {
    value.round().clamp(0.0, 255.0) as u8
}

fn parse_hex(hex: &str) -> Option<Color> {
    if !hex.is_ascii() {
        return None;
    }

    let digit = |index: usize| u8::from_str_radix(&hex[index..=index], 16).ok();
    let pair = |index: usize| u8::from_str_radix(&hex[index..index + 2], 16).ok();

    match hex.len() {
        3 => Some(Color::from_rgba8(
            digit(0)? * 17,
            digit(1)? * 17,
            digit(2)? * 17,
            255,
        )),
        6 => Some(Color::from_rgba8(pair(0)?, pair(2)?, pair(4)?, 255)),
        8 => Some(Color::from_rgba8(pair(0)?, pair(2)?, pair(4)?, pair(6)?)),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rgba8(text: &str) -> Option<[u8; 4]> {
        parse_css_color(text).map(|color| {
            let color = color.to_color_u8();

            [color.red(), color.green(), color.blue(), color.alpha()]
        })
    }

    #[test]
    fn parses_hex_colors() {
        assert_eq!(rgba8("#000000"), Some([0, 0, 0, 255]));
        assert_eq!(rgba8("#fff"), Some([255, 255, 255, 255]));
        assert_eq!(rgba8("#ff000080"), Some([255, 0, 0, 128]));
    }

    #[test]
    fn parses_functional_colors() {
        assert_eq!(rgba8("rgba(255,255,255,1)"), Some([255, 255, 255, 255]));
        assert_eq!(rgba8("rgb(10, 20, 30)"), Some([10, 20, 30, 255]));
        assert_eq!(rgba8("rgba(0,0,0,0.5)"), Some([0, 0, 0, 128]));
    }

    #[test]
    fn rejects_unknown_colors() {
        assert_eq!(rgba8("white"), None);
        assert_eq!(rgba8("#12345"), None);
        assert_eq!(rgba8("rgb(1,2)"), None);
    }
}
