//! Where the notes and the settings are.

use super::open_windows::{NewWindow, Opens};
use crate::date::Date;
use crate::settings::Settings;
use crate::store::{self, OpenNote};
use crate::win::app::Folder;
use crate::win::system::{self, Request};
use std::cell::RefCell;
use std::io;
use std::path::PathBuf;
use std::time::SystemTime;
use windows::Win32::Foundation::E_FAIL;
use windows::core::{Error, Result};

pub struct Places {
    pub settings_file: PathBuf,
    pub settings: Settings,
    /// From the command line. Wins over the settings.
    pub notes_dir: Option<PathBuf>,
    pub default_notes_dir: PathBuf,
    /// The settings are not in their usual place, so this copy must not change how Windows starts.
    pub is_portable: bool,
    /// From the command line, to do first.
    pub request: Option<Request>,
}

impl Places {
    pub(super) fn notes_dir(&self) -> PathBuf {
        self.notes_dir
            .as_ref()
            .or(self.settings.notes_dir.as_ref())
            .unwrap_or(&self.default_notes_dir)
            .clone()
    }

    /// Where the daily note of a day is, if it exists.
    pub(super) fn day_path(&self, day: Date) -> PathBuf {
        self.notes_dir().join(format!("{}.md", day.file_stem()))
    }

    pub(super) fn folder(&self) -> Folder {
        let path = self.notes_dir();
        let name = if path == self.default_notes_dir {
            "Documents\\Notes".into()
        } else {
            path.display().to_string()
        };
        Folder { path, name }
    }

    pub(super) fn open_note(&self) -> io::Result<(OpenNote, Folder)> {
        let last = self.settings.last_note.as_deref();
        let note = store::open_last_note(&self.notes_dir(), last)?;
        Ok((note, self.folder()))
    }

    pub(super) fn may_change_windows(&self) -> bool {
        !self.is_portable && !system::is_packaged()
    }

    /// Changes the settings and keeps them for the next start.
    pub(super) fn change_settings(&mut self, change: impl FnOnce(&mut Settings)) {
        let before = self.settings.clone();
        change(&mut self.settings);
        if self.settings != before {
            let _ = self.settings.save(&self.settings_file);
        }
    }
}

/// The note that a new window starts with.
pub(super) struct FirstNote {
    pub(super) note: OpenNote,
    pub(super) folder: Folder,
    /// It was opened as a file, so it is there to be read.
    pub(super) at_top: bool,
    /// Why the note that was asked for is not the one that opened.
    pub(super) problem: Option<io::Error>,
}

impl FirstNote {
    pub(super) fn open(opens: Opens, places: &RefCell<Places>) -> Result<Self> {
        let (note, at_top) = match opens {
            Opens::Main => return Self::of_main_window(places),
            Opens::QuickNote => (store::quick_note(&places.borrow().notes_dir()), false),
            Opens::Note(NewWindow { note, at_top }) => (note, at_top),
        };
        Ok(Self {
            note,
            folder: places.borrow().folder(),
            at_top,
            problem: None,
        })
    }

    /// The note from the command line, or without a readable one the note that was open last.
    fn of_main_window(places: &RefCell<Places>) -> Result<Self> {
        let request = places.borrow_mut().request.take();
        let places = places.borrow();
        let dir = places.notes_dir();
        let at_top = matches!(request, Some(Request::File(_)));
        let requested = match request {
            Some(Request::File(file)) => Some(store::open_path(&store::resolve(&dir, &file))),
            Some(Request::Today) => {
                let today = system::local_date(SystemTime::now());
                Some(store::open_day(&dir, today, &system::day_title(today)))
            }
            Some(Request::QuickNote) | None => None,
        };
        let problem = match requested {
            Some(Ok(note)) => {
                return Ok(Self {
                    note,
                    folder: places.folder(),
                    at_top,
                    problem: None,
                });
            }
            Some(Err(error)) => Some(error),
            None => None,
        };
        let (note, folder) = places
            .open_note()
            .map_err(|error| Error::new(E_FAIL, error.to_string()))?;
        Ok(Self {
            note,
            folder,
            at_top: false,
            problem,
        })
    }
}
