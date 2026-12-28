//! Keys that open a quick note from any app.

use std::fmt;
use std::str::FromStr;

/// Keys that work in any app, such as Ctrl+Alt+N.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Shortcut {
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    pub win: bool,
    /// An upper-case letter or a digit, which is also its virtual key code.
    pub key: char,
}

impl Shortcut {
    /// The shortcuts to choose from. Ctrl+Alt is the same as AltGr and types characters on some
    /// keyboards, so there are others. The first one is the default.
    pub const CHOICES: [Self; 4] = [
        Self {
            ctrl: true,
            alt: true,
            ..Self::N
        },
        Self {
            ctrl: true,
            alt: true,
            shift: true,
            ..Self::N
        },
        Self {
            alt: true,
            win: true,
            ..Self::N
        },
        Self {
            ctrl: true,
            win: true,
            ..Self::N
        },
    ];

    /// The letter alone, with nothing held.
    const N: Self = Self {
        ctrl: false,
        alt: false,
        shift: false,
        win: false,
        key: 'N',
    };

    /// For people, like the other keys in the app: Ctrl Alt N.
    pub fn label(self) -> String {
        self.to_string().replace('+', " ")
    }
}

impl fmt::Display for Shortcut {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        let names = [
            (self.ctrl, "Ctrl+"),
            (self.alt, "Alt+"),
            (self.shift, "Shift+"),
            (self.win, "Win+"),
        ];
        for (_, name) in names.into_iter().filter(|(held, _)| *held) {
            f.write_str(name)?;
        }
        write!(f, "{}", self.key)
    }
}

/// The text is not a shortcut such as Ctrl+Alt+N.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ParseShortcutError;

impl fmt::Display for ParseShortcutError {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str("a shortcut needs Ctrl, Alt or Win and one letter or digit, such as Ctrl+Alt+N")
    }
}

impl std::error::Error for ParseShortcutError {}

impl FromStr for Shortcut {
    type Err = ParseShortcutError;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let (held, key) = text.rsplit_once('+').ok_or(ParseShortcutError)?;
        let mut shortcut = Self::N;
        for name in held.split('+') {
            match name.trim().to_ascii_lowercase().as_str() {
                "ctrl" => shortcut.ctrl = true,
                "alt" => shortcut.alt = true,
                "shift" => shortcut.shift = true,
                "win" => shortcut.win = true,
                _ => return Err(ParseShortcutError),
            }
        }
        let mut key = key.trim().chars();
        match (key.next(), key.next()) {
            (Some(key), None) if key.is_ascii_alphanumeric() => {
                shortcut.key = key.to_ascii_uppercase();
            }
            _ => return Err(ParseShortcutError),
        }
        // Shift with a letter only types it.
        let is_safe = shortcut.ctrl || shortcut.alt || shortcut.win;
        is_safe.then_some(shortcut).ok_or(ParseShortcutError)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_shortcut_reads_back_as_it_was_written() {
        for shortcut in Shortcut::CHOICES {
            assert_eq!(shortcut.to_string().parse(), Ok(shortcut));
        }
        assert_eq!(Shortcut::CHOICES[0].label(), "Ctrl Alt N");
        let custom: Shortcut = "ctrl + win+7".parse().unwrap();
        assert_eq!(custom.to_string(), "Ctrl+Win+7");
    }

    #[test]
    fn a_shortcut_needs_a_key_and_something_held() {
        for text in [
            "", "N", "Shift+N", "Ctrl+", "Ctrl+NN", "Ctrl+ü", "Hyper+N", "+N",
        ] {
            assert_eq!(
                text.parse::<Shortcut>(),
                Err(ParseShortcutError),
                "{text:?}"
            );
        }
    }
}
