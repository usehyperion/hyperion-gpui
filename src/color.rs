use gpui_kit::*;

/// The contrast WCAG asks of body text.
const MIN_CONTRAST: f32 = 4.5;

/// Lightens `color` on a dark background, or darkens it on a light one, until
/// it can be read on `background`.
pub fn readable(color: Hsla, background: Hsla) -> Hsla {
    let lighten = luminance(background) < 0.5;
    let mut color = color;

    for _ in 0..50 {
        if contrast(color, background) >= MIN_CONTRAST {
            break;
        }

        let step = if lighten { 0.1 } else { -0.1 };
        color.l = (color.l + step).clamp(0., 1.);
    }

    color
}

/// Parses a `#rrggbb` color.
pub fn parse_hex(hex: &str) -> Option<Hsla> {
    let digits = hex.strip_prefix('#')?;

    if digits.len() != 6 {
        return None;
    }

    u32::from_str_radix(digits, 16)
        .ok()
        .map(|value| rgb(value).into())
}

fn contrast(a: Hsla, b: Hsla) -> f32 {
    let (a, b) = (luminance(a), luminance(b));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

/// The relative luminance WCAG defines, ignoring alpha.
fn luminance(color: Hsla) -> f32 {
    let Rgba { r, g, b, .. } = color.to_rgb();

    let linear = |channel: f32| {
        if channel <= 0.04045 {
            channel / 12.92
        } else {
            ((channel + 0.055) / 1.055).powf(2.4)
        }
    };

    0.2126 * linear(r) + 0.7152 * linear(g) + 0.0722 * linear(b)
}

#[cfg(test)]
mod tests {
    use gpui_kit::{Hsla, rgb};

    use super::{MIN_CONTRAST, contrast, parse_hex, readable};

    fn black() -> Hsla {
        rgb(0x000000).into()
    }

    fn white() -> Hsla {
        rgb(0xffffff).into()
    }

    #[test]
    fn keeps_colors_that_are_already_readable() {
        let red = parse_hex("#ff0000").unwrap();

        assert_eq!(readable(red, black()), red);
    }

    #[test]
    fn lightens_dark_colors_on_dark_backgrounds() {
        let blue = parse_hex("#0000ff").unwrap();
        let adjusted = readable(blue, black());

        assert!(adjusted.l > blue.l);
        assert!(contrast(adjusted, black()) >= MIN_CONTRAST);
    }

    #[test]
    fn darkens_light_colors_on_light_backgrounds() {
        let yellow = parse_hex("#ffff00").unwrap();
        let adjusted = readable(yellow, white());

        assert!(adjusted.l < yellow.l);
        assert!(contrast(adjusted, white()) >= MIN_CONTRAST);
    }

    #[test]
    fn rejects_malformed_hex_colors() {
        assert_eq!(parse_hex("ff0000"), None);
        assert_eq!(parse_hex("#ff00"), None);
        assert_eq!(parse_hex("#gg0000"), None);
    }
}
