//! The small window for a quick note.

use super::Shell;
use super::command::Command;
use crate::store;
use crate::win::frame;
use std::rc::Rc;
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::WindowsAndMessaging::*;

impl Shell {
    pub(super) fn other(&self) -> Option<Rc<Self>> {
        self.other.borrow().upgrade()
    }

    pub(super) fn show_quick_note(&self) {
        if self.is_visible() {
            let _ = unsafe { SetForegroundWindow(self.hwnd) };
            return;
        }
        let front = unsafe { GetForegroundWindow() };
        self.returns_to.set(front);
        let dir = self.places.borrow().notes_dir();
        if self.with(|app| app.is_in(&dir)) != Some(true) {
            self.start_quick_note();
        }
        self.place_quick_note(front);
        self.appear();
        self.wake();
    }

    pub(super) fn place_quick_note(&self, beside: HWND) {
        self.placing.set(true);
        let _ = frame::place_quick(self.hwnd, beside);
        self.placing.set(false);
    }

    /// Starts with an empty note, in the folder that is used now.
    fn start_quick_note(&self) {
        let places = self.places.borrow();
        let (note, folder) = (store::quick_note(&places.notes_dir()), places.folder());
        drop(places);
        self.with(|app| app.open_note(&note, folder));
    }

    /// Saves the quick note and hides its window, or keeps that open if the note cannot be saved.
    pub(super) fn finish_quick_note(&self, open_full_size: bool) {
        self.end_composition();
        let saved = self.with(|app| app.flush().is_ok());
        self.take_file_events();
        if saved != Some(true) {
            return;
        }
        let path = self.with(|app| app.note_path()).flatten();
        self.start_quick_note();
        if let Some(path) = &path {
            self.with(|app| app.forget(path));
        }
        if open_full_size && let Some(main) = self.other() {
            main.queue(Command::TakeOver(path));
        } else {
            let _ = unsafe { SetForegroundWindow(self.returns_to.get()) };
        }
        let _ = unsafe { ShowWindow(self.hwnd, SW_HIDE) };
    }
}
