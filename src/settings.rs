//! The settings file.

use crate::shortcut::Shortcut;
use crate::store::{is_missing, read_patiently, replace_file};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

/// A window rectangle in the workspace coordinates of `GetWindowPlacement`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Placement {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
    pub maximized: bool,
}

impl Placement {
    fn parse(value: &str) -> Option<Self> {
        let fields: Vec<_> = value.split(',').collect();
        let [left, top, right, bottom, maximized] = fields[..] else {
            return None;
        };
        let placement = Self {
            left: left.parse().ok()?,
            top: top.parse().ok()?,
            right: right.parse().ok()?,
            bottom: bottom.parse().ok()?,
            maximized: maximized.parse().ok()?,
        };
        let has_area = placement.left < placement.right && placement.top < placement.bottom;
        has_area.then_some(placement)
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Settings {
    /// `None` means `Documents\Notes`.
    pub notes_dir: Option<PathBuf>,
    pub placement: Option<Placement>,
    /// The file name of the note that was open last.
    pub last_note: Option<String>,
    pub quick_note: QuickNoteKeys,
    /// `None` until Minchu has set it up for the first time.
    pub start_with_windows: Option<bool>,
    /// The user was told that Minchu goes on running in the tray.
    pub knows_tray: bool,
}

/// What opens a quick note from any app. `None` turns it off.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct QuickNoteKeys(pub Option<Shortcut>);

impl Default for QuickNoteKeys {
    fn default() -> Self {
        Self(Some(Shortcut::CHOICES[0]))
    }
}

impl Settings {
    /// A missing or damaged file, or a damaged line, falls back to the default.
    ///
    /// Fails when the file cannot be read now, because the defaults would open the wrong folder
    /// and then overwrite the right one.
    pub fn load(path: &Path) -> io::Result<Self> {
        let contents = match read_patiently(path) {
            Err(error) if !is_missing(&error) => return Err(error),
            contents => String::from_utf8(contents.unwrap_or_default()).unwrap_or_default(),
        };
        let mut settings = Self::default();
        for line in contents.lines() {
            if let Some((name, value)) = line.split_once('=') {
                settings.set(name, value);
            }
        }
        Ok(settings)
    }

    /// Takes over one line of the file. A damaged value changes nothing.
    fn set(&mut self, name: &str, value: &str) {
        match name {
            "notes_dir" if !value.is_empty() => self.notes_dir = Some(value.into()),
            // Only a name, so that the note is in the notes folder.
            "last_note" if Path::new(value).file_name() == Some(value.as_ref()) => {
                self.last_note = Some(value.into());
            }
            "quick_note" if value == "off" => self.quick_note = QuickNoteKeys(None),
            "quick_note" => {
                if let Ok(keys) = value.parse() {
                    self.quick_note = QuickNoteKeys(Some(keys));
                }
            }
            "start_with_windows" => self.start_with_windows = value.parse().ok(),
            "knows_tray" => self.knows_tray = value == "true",
            "placement" => self.placement = Placement::parse(value),
            _ => {}
        }
    }

    pub fn save(&self, path: &Path) -> io::Result<()> {
        replace_file(path, |file| {
            if let Some(dir) = self.notes_dir.as_deref().and_then(Path::to_str) {
                writeln!(file, "notes_dir={dir}")?;
            }
            if let Some(name) = &self.last_note {
                writeln!(file, "last_note={name}")?;
            }
            match self.quick_note {
                keys if keys == QuickNoteKeys::default() => {}
                QuickNoteKeys(Some(keys)) => writeln!(file, "quick_note={keys}")?,
                QuickNoteKeys(None) => writeln!(file, "quick_note=off")?,
            }
            if let Some(start) = self.start_with_windows {
                writeln!(file, "start_with_windows={start}")?;
            }
            if self.knows_tray {
                writeln!(file, "knows_tray=true")?;
            }
            if let Some(placement) = self.placement {
                let Placement {
                    left,
                    top,
                    right,
                    bottom,
                    maximized,
                } = placement;
                writeln!(file, "placement={left},{top},{right},{bottom},{maximized}")?;
            }
            Ok(())
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use tempfile::tempdir;

    const PLACEMENT: Placement = Placement {
        left: -1200,
        top: 40,
        right: 0,
        bottom: 800,
        maximized: true,
    };

    fn load(contents: impl AsRef<[u8]>) -> Settings {
        let dir = tempdir().unwrap();
        let path = dir.path().join("settings.ini");
        fs::write(&path, contents).unwrap();
        Settings::load(&path).unwrap()
    }

    #[test]
    fn settings_survive_a_restart() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("Minchu").join("settings.ini");
        for settings in [
            Settings {
                notes_dir: Some(r"C:\Users\Jörg\a=b ".into()),
                placement: Some(PLACEMENT),
                last_note: Some("Grüße = a.md".into()),
                quick_note: QuickNoteKeys(Some(Shortcut::CHOICES[2])),
                start_with_windows: Some(false),
                knows_tray: true,
            },
            Settings {
                quick_note: QuickNoteKeys(None),
                ..Settings::default()
            },
            Settings::default(),
        ] {
            settings.save(&path).unwrap();
            assert_eq!(Settings::load(&path).unwrap(), settings);
        }
    }

    #[test]
    fn a_missing_or_damaged_file_means_defaults() {
        let dir = tempdir().unwrap();
        assert_eq!(
            Settings::load(&dir.path().join("none.ini")).unwrap(),
            Settings::default()
        );
        assert_eq!(load(b"notes_dir=\xff"), Settings::default());
        assert_eq!(load("notes_dir=\nnonsense"), Settings::default());
        assert_eq!(load("last_note=../a.md"), Settings::default());
        assert_eq!(load("last_note="), Settings::default());
        assert_eq!(load("quick_note=N"), Settings::default());
    }

    #[test]
    fn a_damaged_line_does_not_affect_the_others() {
        for damaged in [
            "1,2,3",
            "a,2,3,4,true",
            "1,2,3,4,5",
            "9,2,3,4,true",
            "1,2,3,4,true,6",
        ] {
            let settings = load(format!("placement={damaged}\r\nnotes_dir=D:\\Notes\r\n"));
            assert_eq!(settings.placement, None, "{damaged}");
            assert_eq!(settings.notes_dir, Some(r"D:\Notes".into()));
        }
    }

    #[test]
    fn a_damaged_value_leaves_an_earlier_one() {
        let settings = load("quick_note=off\nquick_note=N\nlast_note=a.md\nlast_note=b/c.md");
        assert_eq!(settings.quick_note, QuickNoteKeys(None));
        assert_eq!(settings.last_note.as_deref(), Some("a.md"));
        assert_eq!(load("start_with_windows=maybe").start_with_windows, None);
        assert!(!load("knows_tray=1").knows_tray);
    }
}
