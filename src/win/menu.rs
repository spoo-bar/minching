//! The menus of Windows, for the tray icon and the text.

use windows::Win32::Foundation::{HWND, POINT};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{HSTRING, PCWSTR, Result};

pub struct Menu<T> {
    handle: HMENU,
    /// An item's id is its place here plus 1.
    choices: Vec<T>,
}

impl<T> Menu<T> {
    pub fn new() -> Result<Self> {
        Ok(Self {
            handle: unsafe { CreatePopupMenu() }?,
            choices: Vec::new(),
        })
    }

    /// An item without a choice is a heading, or cannot be chosen now.
    pub fn add(&mut self, text: &str, choice: Option<T>, checked: bool) {
        let mut flags = MF_STRING;
        if checked {
            flags |= MF_CHECKED;
        }
        let id = match choice {
            Some(choice) => {
                self.choices.push(choice);
                self.choices.len()
            }
            None => {
                flags |= MF_GRAYED;
                0
            }
        };
        let _ = unsafe { AppendMenuW(self.handle, flags, id, &HSTRING::from(text)) };
    }

    pub fn separate(&self) {
        let _ = unsafe { AppendMenuW(self.handle, MF_SEPARATOR, 0, PCWSTR::null()) };
    }

    /// Shows the menu at a point of the screen and waits for a choice.
    pub fn ask(mut self, window: HWND, at: POINT) -> Option<T> {
        let flags = TPM_RETURNCMD | TPM_NONOTIFY | TPM_RIGHTBUTTON;
        let id = unsafe {
            // Otherwise the menu stays open after a click elsewhere.
            let _ = SetForegroundWindow(window);
            TrackPopupMenu(self.handle, flags, at.x, at.y, None, window, None).0
        };
        let choice = (id as usize).checked_sub(1)?;
        (choice < self.choices.len()).then(|| self.choices.swap_remove(choice))
    }
}

impl<T> Drop for Menu<T> {
    fn drop(&mut self) {
        let _ = unsafe { DestroyMenu(self.handle) };
    }
}
