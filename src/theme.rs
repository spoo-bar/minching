//! The colours for light and dark mode.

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
    /// Behind selected text.
    pub selection: Rgb,
    /// Behind the selected row of a list, and the button that the mouse is over.
    pub subtle: Rgb,
    /// For the caret, ticked checkboxes and the mark of the selected row.
    pub accent: Rgb,
}

impl Palette {
    /// The neutral colours are those of Fluent, the design language of Windows 11:
    /// SolidBackgroundFillColorBase, TextFillColorPrimary and Secondary, and
    /// SubtleFillColorSecondary. Fluent's are translucent. These are already mixed with the page,
    /// so nothing has to be blended while drawing.
    ///
    /// The accent is the first shade with at least 3:1 contrast with the page, or the text colour
    /// if every shade is too weak.
    pub fn new(mode: Mode, accent: &AccentShades) -> Self {
        let (page, text, hint, subtle, tint) = match mode {
            Mode::Light => (0xF3F3F3, 0x1A1A1A, 0x5C5C5C, 0xEAEAEA, 0.2),
            Mode::Dark => (0x202020, 0xFFFFFF, 0xCCCCCC, 0x2D2D2D, 0.25),
        };
        let page = rgb(page);
        let text = rgb(text);
        let visible = |shade: &&Rgb| contrast(**shade, page) >= 3.0;
        let accent = accent.0.iter().find(visible).copied().unwrap_or(text);
        Self {
            page,
            text,
            hint: rgb(hint),
            selection: mix(page, accent, tint),
            subtle: rgb(subtle),
            accent,
        }
    }
}

pub fn contrast(a: Rgb, b: Rgb) -> f64 {
    let (a, b) = (luminance(a), luminance(b));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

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

/// `share` is how much of `over` there is in the result.
fn mix(under: Rgb, over: Rgb, share: f32) -> Rgb {
    let channel = |under: u8, over: u8| {
        (f32::from(under) * (1.0 - share) + f32::from(over) * share).round() as u8
    };
    Rgb(
        channel(under.0, over.0),
        channel(under.1, over.1),
        channel(under.2, over.2),
    )
}

fn rgb(hex: u32) -> Rgb {
    let [_, red, green, blue] = hex.to_be_bytes();
    Rgb(red, green, blue)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn accent(mode: Mode, shades: &[u32]) -> Rgb {
        let shades = shades.iter().map(|&shade| rgb(shade)).collect();
        Palette::new(mode, &AccentShades(shades)).accent
    }

    #[test]
    fn contrast_matches_the_wcag_examples() {
        assert!((contrast(rgb(0x000000), rgb(0xFFFFFF)) - 21.0).abs() < 0.001);
        assert!((contrast(rgb(0x777777), rgb(0xFFFFFF)) - 4.48).abs() < 0.01);
        assert_eq!(contrast(rgb(0x123456), rgb(0x123456)), 1.0);
    }

    #[test]
    fn the_default_blue_is_used_as_it_is() {
        let light = accent(Mode::Light, &[0x005FB8, 0x003E92, 0x001A68]);
        assert_eq!(light, Rgb(0x00, 0x5F, 0xB8));
        let dark = accent(Mode::Dark, &[0x60CDFF, 0x99EBFF]);
        assert_eq!(dark, Rgb(0x60, 0xCD, 0xFF));
    }

    #[test]
    fn a_weak_shade_gives_way_to_the_next() {
        let light = accent(Mode::Light, &[0xFFB900, 0xE0A000, 0x8A5A00]);
        assert_eq!(light, Rgb(0x8A, 0x5A, 0x00));
        let dark = accent(Mode::Dark, &[0x2A4040, 0x7FB0B0]);
        assert_eq!(dark, Rgb(0x7F, 0xB0, 0xB0));
    }

    #[test]
    fn without_a_visible_shade_the_accent_is_the_text_colour() {
        assert_eq!(accent(Mode::Light, &[0xFFFF00]), Rgb(0x1A, 0x1A, 0x1A));
        assert_eq!(accent(Mode::Dark, &[]), Rgb(0xFF, 0xFF, 0xFF));
    }

    #[test]
    fn text_and_hints_are_readable_in_both_modes() {
        let accents = [
            0x000000, 0xFFFFFF, 0x005FB8, 0x60CDFF, 0xC42B1C, 0x107C10, 0xFFB900,
        ];
        for mode in [Mode::Light, Mode::Dark] {
            for accent in accents {
                let palette = Palette::new(mode, &AccentShades(vec![rgb(accent)]));
                for behind in [palette.page, palette.subtle, palette.selection] {
                    assert!(contrast(palette.text, behind) >= 4.5);
                }
                for behind in [palette.page, palette.subtle] {
                    assert!(contrast(palette.hint, behind) >= 4.5);
                }
                assert!(contrast(palette.hint, palette.selection) >= 3.0);
            }
        }
    }
}
