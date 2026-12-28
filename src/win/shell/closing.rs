//! Saving everything before a window closes or Minchu quits.

use super::Shell;
use crate::win::{frame, system};
use windows::Win32::UI::WindowsAndMessaging::*;

impl Shell {
    /// Saves everything. `false` if that failed and the user wants to stay.
    fn save_all(&self, ask: bool) -> bool {
        self.end_composition();
        if let Some(Err(error)) = self.with(|app| app.flush())
            && ask
            && !system::confirm_close(self.hwnd, &error.to_string())
        {
            return false;
        }
        self.take_file_events();
        if self.is_main && self.was_shown.get() {
            self.save_placement();
        }
        true
    }

    /// Closes the window. After the main one, Minchu goes on running in the tray.
    pub(super) fn close(&self) {
        if self.is_quick {
            return self.finish_quick_note(false);
        }
        if !self.save_all(true) {
            return;
        }
        if !self.is_main {
            return self.is_closed.set(true);
        }
        if self.tray.borrow().is_none() {
            // Without an icon there would be no way to quit.
            return self.quit(true);
        }
        let _ = unsafe { ShowWindow(self.hwnd, SW_HIDE) };
        // It takes memory, and drawing makes a new one.
        self.painter.replace(None);
        self.tell_about_tray();
    }

    pub(super) fn quit(&self, ask: bool) {
        let windows = self.windows.all().into_iter().chain(self.other());
        let mut others = windows.filter(|shell| shell.hwnd != self.hwnd);
        if others.all(|shell| shell.save_all(ask)) && self.save_all(ask) {
            let _ = unsafe { DestroyWindow(self.hwnd) };
        }
    }

    fn save_placement(&self) {
        let Ok(mut places) = self.places.try_borrow_mut() else {
            return;
        };
        let placement = frame::placement(self.hwnd);
        places.change_settings(|settings| settings.placement = placement);
    }
}
