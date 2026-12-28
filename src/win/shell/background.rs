//! What the main window sets up for the time when no window is open: the tray and the keys for a
//! quick note.

use super::Shell;
use super::command::Command;
use crate::settings::QuickNoteKeys;
use crate::shortcut::Shortcut;
use crate::win::app::App;
use crate::win::system;
use crate::win::tray::{Tray, TrayChoice};
use std::rc::Rc;
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::Input::KeyboardAndMouse::*;

impl Shell {
    /// Sets up the tray and the keys for a quick note, once the main window needs nothing more.
    pub fn start_background(self: &Rc<Self>, quick: Option<&Rc<Self>>) {
        if let Some(quick) = quick {
            self.other.replace(Rc::downgrade(quick));
            quick.other.replace(Rc::downgrade(self));
            quick.finish_start();
            // Drawing for the first time takes longest, so that is done before the keys are
            // pressed.
            quick.place_quick_note(HWND::default());
            let _ = quick.render();
        }
        self.tray.replace(Tray::new(self.hwnd));
        let Ok(mut places) = self.places.try_borrow_mut() else {
            return;
        };
        if places.may_change_windows() {
            let _ = system::register_markdown();
            places.change_settings(|settings| {
                settings.start_with_windows.get_or_insert(true);
            });
            if places.settings.start_with_windows == Some(true) {
                // Again at every start, because the exe may have moved.
                let _ = system::start_with_windows(true);
            }
        }
        let keys = places.settings.quick_note.0;
        drop(places);
        self.use_keys(keys);
        if let Some(trace) = &self.trace {
            trace.line(format_args!("ready"));
        }
        self.has_background.set(true);
        // In the tray, nothing needs the other notes before the window opens.
        if self.is_ready.get() {
            self.with(App::read_library);
        }
    }

    /// Opens a quick note with these keys from now on.
    fn use_keys(&self, keys: Option<Shortcut>) {
        const ID: i32 = 1;
        let _ = unsafe { UnregisterHotKey(Some(self.hwnd), ID) };
        let Some(keys) = keys else { return };
        let held = [
            (keys.ctrl, MOD_CONTROL),
            (keys.alt, MOD_ALT),
            (keys.shift, MOD_SHIFT),
            (keys.win, MOD_WIN),
        ];
        let held = held
            .into_iter()
            .filter(|(is_held, _)| *is_held)
            .fold(MOD_NOREPEAT, |all, (_, key)| all | key);
        if unsafe { RegisterHotKey(Some(self.hwnd), ID, held, keys.key.into()) }.is_err() {
            let notice = format!(
                "Another app uses {}. Right-click the Minchu icon beside the clock to choose \
                 other keys.",
                keys.label()
            );
            self.with(|app| app.set_notice(notice));
        }
    }

    pub(super) fn ask_tray(&self) {
        let (keys, starts) = {
            let places = self.places.borrow();
            let starts = places.settings.start_with_windows == Some(true);
            let starts = places.may_change_windows().then_some(starts);
            (places.settings.quick_note.0, starts)
        };
        // The menu runs a message loop of its own, so nothing may be borrowed meanwhile.
        let Some(tray) = self.tray.take() else { return };
        let choice = tray.ask(keys, starts);
        self.tray.replace(Some(tray));
        match choice {
            Some(TrayChoice::Open) => self.queue(Command::ComeForward),
            Some(TrayChoice::QuickNote) => self.queue(Command::QuickNote),
            Some(TrayChoice::Keys(keys)) => {
                let mut places = self.places.borrow_mut();
                places.change_settings(|settings| settings.quick_note = QuickNoteKeys(keys));
                drop(places);
                self.use_keys(keys);
            }
            Some(TrayChoice::StartWithWindows(start)) => {
                if system::start_with_windows(start).is_ok() {
                    let mut places = self.places.borrow_mut();
                    places.change_settings(|settings| settings.start_with_windows = Some(start));
                }
            }
            Some(TrayChoice::Quit) => self.queue(Command::Quit { ask: true }),
            None => {}
        }
    }

    /// Says once that closing the window does not quit.
    pub(super) fn tell_about_tray(&self) {
        let mut places = self.places.borrow_mut();
        if places.settings.knows_tray || places.is_portable {
            return;
        }
        places.change_settings(|settings| settings.knows_tray = true);
        let text = match places.settings.quick_note.0 {
            Some(keys) => format!(
                "{} opens a quick note from any app. To quit, right-click this icon.",
                keys.label()
            ),
            None => "To quit, right-click this icon.".into(),
        };
        if let Some(tray) = &*self.tray.borrow() {
            tray.tell("Minchu is still running", &text);
        }
    }
}
