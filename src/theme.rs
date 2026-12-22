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
    pub fn new(_mode: Mode, _accent: &AccentShades) -> Self {
        todo!()
    }
}

/// The WCAG contrast ratio, from 1.0 to 21.0.
pub fn contrast(_a: Rgb, _b: Rgb) -> f64 {
    todo!()
}
