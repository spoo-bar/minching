//! Colours from the "Build values" frame, and the caret shade that stays visible on them.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rgb(pub u8, pub u8, pub u8);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Light,
    Dark,
}

/// Windows' accent shades that suit one mode, starting with the one to prefer and getting
/// stronger: AccentDark1 to 3 in light mode, AccentLight2 to 3 in dark mode.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AccentShades(pub Vec<Rgb>);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Palette {
    pub page: Rgb,
    pub text: Rgb,
    pub hint: Rgb,
    pub selection: Rgb,
    pub caret: Rgb,
}

impl Palette {
    /// The caret is the first shade with at least 3:1 contrast with the page, or the text colour
    /// if every shade is too weak.
    pub fn new(mode: Mode, accent: &AccentShades) -> Self {
        let (page, text, hint, selection) = match mode {
            Mode::Light => (0xF3F5F4, 0x1C2625, 0x5C6765, 0xE4E9E7),
            Mode::Dark => (0x16201F, 0xD6DEDB, 0x8B9896, 0x22302E),
        };
        let page = rgb(page);
        let text = rgb(text);
        let visible = |shade: &&Rgb| contrast(**shade, page) >= 3.0;
        Self {
            page,
            text,
            hint: rgb(hint),
            selection: rgb(selection),
            caret: accent.0.iter().find(visible).copied().unwrap_or(text),
        }
    }
}

/// The WCAG contrast ratio, from 1.0 to 21.0.
pub fn contrast(a: Rgb, b: Rgb) -> f64 {
    let (a, b) = (luminance(a), luminance(b));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

/// WCAG relative luminance.
fn luminance(Rgb(red, green, blue): Rgb) -> f64 {
    let linear = |channel: u8| {
        let channel = f64::from(channel) / 255.0;
        if channel <= 0.04045 {
            channel / 12.92
        } else {
            ((channel + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * linear(red) + 0.7152 * linear(green) + 0.0722 * linear(blue)
}

fn rgb(hex: u32) -> Rgb {
    let [_, red, green, blue] = hex.to_be_bytes();
    Rgb(red, green, blue)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn caret(mode: Mode, shades: &[u32]) -> Rgb {
        let shades = shades.iter().map(|&shade| rgb(shade)).collect();
        Palette::new(mode, &AccentShades(shades)).caret
    }

    #[test]
    fn contrast_matches_the_wcag_examples() {
        assert!((contrast(rgb(0x000000), rgb(0xFFFFFF)) - 21.0).abs() < 0.001);
        assert!((contrast(rgb(0x777777), rgb(0xFFFFFF)) - 4.48).abs() < 0.01);
        assert_eq!(contrast(rgb(0x123456), rgb(0x123456)), 1.0);
    }

    #[test]
    fn the_default_blue_is_used_as_it_is() {
        let light = caret(Mode::Light, &[0x005FB8, 0x003E92, 0x001A68]);
        assert_eq!(light, Rgb(0x00, 0x5F, 0xB8));
        let dark = caret(Mode::Dark, &[0x60CDFF, 0x99EBFF]);
        assert_eq!(dark, Rgb(0x60, 0xCD, 0xFF));
    }

    #[test]
    fn a_weak_shade_gives_way_to_the_next() {
        let light = caret(Mode::Light, &[0xFFB900, 0xE0A000, 0x8A5A00]);
        assert_eq!(light, Rgb(0x8A, 0x5A, 0x00));
        let dark = caret(Mode::Dark, &[0x2A4040, 0x7FB0B0]);
        assert_eq!(dark, Rgb(0x7F, 0xB0, 0xB0));
    }

    #[test]
    fn without_a_visible_shade_the_caret_is_the_text_colour() {
        assert_eq!(caret(Mode::Light, &[0xFFFF00]), Rgb(0x1C, 0x26, 0x25));
        assert_eq!(caret(Mode::Dark, &[]), Rgb(0xD6, 0xDE, 0xDB));
    }

    #[test]
    fn text_and_hints_are_readable_in_both_modes() {
        for mode in [Mode::Light, Mode::Dark] {
            let palette = Palette::new(mode, &AccentShades(vec![]));
            assert!(contrast(palette.text, palette.page) >= 4.5);
            assert!(contrast(palette.text, palette.selection) >= 4.5);
            assert!(contrast(palette.hint, palette.page) >= 4.5);
        }
    }
}
