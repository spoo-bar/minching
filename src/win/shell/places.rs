//! Where the notes and the settings are.

use crate::settings::Settings;
use crate::store;
use crate::store::OpenNote;
use crate::win::app::Folder;
use crate::win::system;
use crate::win::system::Request;
use std::io;
use std::path::PathBuf;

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
