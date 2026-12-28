//! Opening notes: what a link, a row of the search or another start of Minchu leads to.

use super::Shell;
use super::open_windows::NewWindow;
use crate::autosave::FileEvent;
use crate::store::{self, OpenNote};
use crate::win::app::{App, Choice};
use crate::win::system;
use std::io;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

/// The note that comes next in a window.
struct Next {
    opened: io::Result<OpenNote>,
    arrival: Arrival,
    /// The note that was open before is in the Recycle Bin.
    deleted: Option<PathBuf>,
}

/// Where the caret goes in the next note.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Arrival {
    Start,
    End,
    /// Where it was when the note was open before.
    Back,
}

impl Shell {
    /// Shows a note that was asked for outside this window. While this window is on the screen it
    /// keeps its own note, and the other one gets a new window.
    pub(super) fn open_beside(&self, choice: Choice) {
        let dir = self.places.borrow().notes_dir();
        let today = system::local_date(SystemTime::now());
        let path = match &choice {
            Choice::Open(path) | Choice::TakeOver(path) => path.clone(),
            _ => self.places.borrow().day_path(today),
        };
        if let Some(shell) = self.windows.showing(&path) {
            shell.come_forward();
            shell.with(App::close_search);
            return;
        }
        if !self.is_visible() {
            self.come_forward();
            let is_open = self.with(|app| app.is_open(&path)) == Some(true);
            return self.follow(Some(if is_open { Choice::Stay } else { choice }));
        }
        let at_top = matches!(choice, Choice::Open(_));
        let opened = match choice {
            Choice::Today => store::open_day(&dir, today, &system::day_title(today)),
            _ => store::open_path(&path),
        };
        match opened {
            Ok(note) => {
                let mut wanted = self.windows.wanted.borrow_mut();
                wanted.push_back(NewWindow { note, at_top });
            }
            Err(error) => self.report_not_opened(&error.to_string()),
        }
    }

    /// Says in this window why another one did not open.
    pub fn report_not_opened(&self, reason: &str) {
        self.come_forward();
        self.with(|app| app.set_notice(format!("Not opened: {reason}")));
    }

    /// Shows the window of this note instead, if it is not this one. `false` without one.
    fn switch_to(&self, path: &Path) -> bool {
        let shell = self.windows.showing(path);
        let Some(shell) = shell.filter(|shell| shell.hwnd != self.hwnd) else {
            return false;
        };
        self.with(App::close_search);
        shell.come_forward();
        true
    }

    pub(super) fn follow(&self, choice: Option<Choice>) {
        let Some(choice) = choice else { return };
        self.end_composition();
        if self.follow_without_opening(&choice) {
            return;
        }
        // The note stays open if it cannot be saved, and the footer then says why.
        let saved = self.with(|app| app.flush().is_ok());
        self.take_file_events();
        if saved != Some(true) {
            return;
        }
        let left = self.with(|app| app.note_path()).flatten();
        if let Some(next) = self.open_choice(choice) {
            self.show_next(next, left);
            self.remember_note();
        }
    }

    /// Follows a choice that needs no other note in this window. `false` if it does need one.
    fn follow_without_opening(&self, choice: &Choice) -> bool {
        match choice {
            Choice::Stay => {
                self.with(App::close_search);
                true
            }
            Choice::Tag(tag) => {
                self.with(|app| app.search_tag(tag));
                true
            }
            Choice::Today => {
                let today = system::local_date(SystemTime::now());
                let path = self.places.borrow().day_path(today);
                if self.with(|app| app.is_open(&path)) == Some(true) {
                    self.with(App::close_search);
                    return true;
                }
                self.switch_to(&path)
            }
            Choice::Open(path) => self.switch_to(path),
            _ => false,
        }
    }

    /// Opens the note that a choice leads to. `None` if this window keeps the note it has.
    fn open_choice(&self, choice: Choice) -> Option<Next> {
        let dir = self.places.borrow().notes_dir();
        let (opened, arrival) = match choice {
            Choice::Delete => return self.delete_note(&dir),
            Choice::Previous => (Ok(self.reopen_previous()?), Arrival::Back),
            Choice::Open(path) => (store::open_path(&path), Arrival::Start),
            Choice::TakeOver(path) => (store::open_path(&path), Arrival::End),
            Choice::Create(title) => (store::create(&dir, &title), Arrival::End),
            Choice::CreateTagged(tag) => (store::create_tagged(&dir, &tag), Arrival::End),
            // The caret goes to the end, where the day goes on.
            Choice::Today => {
                let today = system::local_date(SystemTime::now());
                let title = system::day_title(today);
                (store::open_day(&dir, today, &title), Arrival::End)
            }
            Choice::Stay | Choice::Tag(_) => return None,
        };
        Some(Next {
            opened,
            arrival,
            deleted: None,
        })
    }

    /// Moves the open note to the Recycle Bin, and opens the one that changed last.
    fn delete_note(&self, dir: &Path) -> Option<Next> {
        // After the note was saved, so that the Recycle Bin gets the latest text.
        let path = self.with(|app| app.note_path()).flatten()?;
        if let Err(error) = system::recycle(self.hwnd, &path) {
            self.with(|app| app.set_notice(format!("Not deleted: {}", error.message())));
            return None;
        }
        if !self.is_main {
            self.close();
            return None;
        }
        let opened = store::open_last_note(dir, None).map(|note| {
            // Another window has that one, so this one gets an empty note.
            match self.windows.showing(&note.path) {
                Some(_) => store::quick_note(dir),
                None => note,
            }
        });
        Some(Next {
            opened,
            arrival: Arrival::Start,
            deleted: Some(path),
        })
    }

    /// The last note on the trail that can still be opened. `None` without one, or if another
    /// window shows it.
    fn reopen_previous(&self) -> Option<OpenNote> {
        // Another program may have moved or deleted some of them.
        let mut previous = std::iter::from_fn(|| self.with(App::take_previous).flatten());
        let note = previous.find_map(|path| store::open_path(&path).ok())?;
        (!self.switch_to(&note.path)).then_some(note)
    }

    /// Shows the next note in the place of the one at `left`.
    fn show_next(&self, next: Next, left: Option<PathBuf>) {
        // Another window may have chosen another folder.
        let folder = self.places.borrow().folder();
        self.with(|app| {
            let note = match next.opened {
                Ok(note) => note,
                Err(error) => return app.set_notice(format!("Not opened: {error}")),
            };
            let selection = app.open_note(&note, folder);
            match next.arrival {
                Arrival::Start => app.go_to_start(),
                Arrival::End => {}
                Arrival::Back => app.go_back_to(selection.unwrap_or_default()),
            }
            if let Some(deleted) = &next.deleted {
                app.forget(deleted);
            } else if let Some(left) = left
                && next.arrival != Arrival::Back
            {
                app.add_previous(left);
            }
        });
    }

    pub(super) fn choose_folder(&self) {
        let Some(folder) = system::pick_folder(self.hwnd) else {
            return;
        };
        let Ok(mut places) = self.places.try_borrow_mut() else {
            return;
        };
        let previous = (places.notes_dir.take(), places.settings.clone());
        places.settings.notes_dir = Some(folder);
        places.settings.last_note = None;
        let (note, folder) = match places.open_note() {
            Ok(opened) => opened,
            Err(error) => {
                (places.notes_dir, places.settings) = previous;
                self.with(|app| app.set_notice(format!("Not opened: {error}")));
                return;
            }
        };
        let remembered = places.settings.save(&places.settings_file);
        self.with(|app| {
            app.open_note(&note, folder);
            if let Err(error) = remembered {
                app.set_notice(format!("The folder will not be remembered: {error}"));
            }
        });
    }

    pub(super) fn take_file_events(&self) {
        while let Some(Some(event)) = self.with(|app| app.next_file_event()) {
            // A new text would pull the old one out from under an unfinished word. Ending the
            // word can count as typing, and then the window keeps its text.
            if let (FileEvent::Changed(_), Some(input)) = (&event, self.text_input()) {
                input.end_composition();
            }
            self.with(|app| app.on_file_event(event));
        }
        self.remember_note();
    }

    /// The next launch opens the same note.
    fn remember_note(&self) {
        if !self.is_main {
            return;
        }
        let (Some(Some(name)), Ok(mut places)) = (
            self.with(|app| app.note_name()),
            self.places.try_borrow_mut(),
        ) else {
            return;
        };
        places.change_settings(|settings| settings.last_note = Some(name));
    }
}
