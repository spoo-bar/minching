//! The icon beside the clock, which keeps Minching at hand while its window is closed.

use super::system;
use crate::shortcut::Shortcut;
use windows::Win32::Foundation::{HWND, POINT};
use windows::Win32::UI::Shell::{
    NIF_ICON, NIF_INFO, NIF_MESSAGE, NIF_SHOWTIP, NIF_TIP, NIIF_INFO, NIIF_NOSOUND, NIM_ADD,
    NIM_DELETE, NIM_MODIFY, NIM_SETVERSION, NOTIFY_ICON_DATA_FLAGS, NOTIFYICON_VERSION_4,
    NOTIFYICONDATAW, Shell_NotifyIconW,
};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{HSTRING, PCWSTR, Result, w};

pub const WM_TRAY: u32 = WM_APP + 4;

pub struct Tray {
    window: HWND,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TrayChoice {
    Open,
    QuickNote,
    Keys(Option<Shortcut>),
    StartWithWindows(bool),
    Quit,
}

impl Tray {
    /// The icon sends `WM_TRAY` to `window`. `None` if Windows shows no icons now.
    pub fn new(window: HWND) -> Option<Self> {
        let tray = Self { window };
        tray.add().then_some(tray)
    }

    /// Shows the icon, again after the taskbar was restarted.
    pub fn add(&self) -> bool {
        let mut data = self.data(NIF_MESSAGE | NIF_ICON | NIF_TIP | NIF_SHOWTIP);
        data.uCallbackMessage = WM_TRAY;
        data.hIcon = system::small_icon();
        copy(&mut data.szTip, "Minching");
        data.Anonymous.uVersion = NOTIFYICON_VERSION_4;
        unsafe {
            Shell_NotifyIconW(NIM_ADD, &data).as_bool()
                && Shell_NotifyIconW(NIM_SETVERSION, &data).as_bool()
        }
    }

    pub fn tell(&self, title: &str, text: &str) {
        let mut data = self.data(NIF_INFO);
        copy(&mut data.szInfoTitle, title);
        copy(&mut data.szInfo, text);
        data.dwInfoFlags = NIIF_INFO | NIIF_NOSOUND;
        let _ = unsafe { Shell_NotifyIconW(NIM_MODIFY, &data) };
    }

    fn data(&self, flags: NOTIFY_ICON_DATA_FLAGS) -> NOTIFYICONDATAW {
        NOTIFYICONDATAW {
            cbSize: size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: self.window,
            uID: 1,
            uFlags: flags,
            ..Default::default()
        }
    }

    /// Shows the menu at the mouse and waits for a choice. `starts_with_windows` is `None` where
    /// Minching cannot change that.
    pub fn ask(
        &self,
        keys: Option<Shortcut>,
        starts_with_windows: Option<bool>,
    ) -> Option<TrayChoice> {
        let mut menu = Menu::new().ok()?;
        menu.add("Open Minching", Some(TrayChoice::Open), false);
        let quick = keys.map_or("Quick note".into(), |keys| {
            format!("Quick note\t{}", keys.label())
        });
        menu.add(&quick, Some(TrayChoice::QuickNote), false);
        menu.separate();
        menu.add("Keys for a quick note", None, false);
        let custom = keys.filter(|keys| !Shortcut::CHOICES.contains(keys));
        for choice in Shortcut::CHOICES.into_iter().chain(custom) {
            let name = format!("    {}", choice.label());
            let choice = Some(choice);
            menu.add(&name, Some(TrayChoice::Keys(choice)), choice == keys);
        }
        menu.add("    None", Some(TrayChoice::Keys(None)), keys.is_none());
        menu.separate();
        if let Some(starts) = starts_with_windows {
            let choice = TrayChoice::StartWithWindows(!starts);
            menu.add("Start with Windows", Some(choice), starts);
        }
        menu.add("Quit", Some(TrayChoice::Quit), false);
        menu.ask(self.window)
    }
}

impl Drop for Tray {
    fn drop(&mut self) {
        let data = self.data(NOTIFY_ICON_DATA_FLAGS(0));
        let _ = unsafe { Shell_NotifyIconW(NIM_DELETE, &data) };
    }
}

struct Menu {
    handle: HMENU,
    /// An item's id is its place here plus 1.
    choices: Vec<TrayChoice>,
}

impl Menu {
    fn new() -> Result<Self> {
        Ok(Self {
            handle: unsafe { CreatePopupMenu() }?,
            choices: Vec::new(),
        })
    }

    /// An item without a choice is a heading.
    fn add(&mut self, text: &str, choice: Option<TrayChoice>, checked: bool) {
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

    fn separate(&self) {
        let _ = unsafe { AppendMenuW(self.handle, MF_SEPARATOR, 0, PCWSTR::null()) };
    }

    fn ask(&self, window: HWND) -> Option<TrayChoice> {
        let mut at = POINT::default();
        let flags = TPM_RETURNCMD | TPM_NONOTIFY | TPM_RIGHTBUTTON;
        let id = unsafe {
            let _ = GetCursorPos(&mut at);
            // Otherwise the menu stays open after a click elsewhere.
            let _ = SetForegroundWindow(window);
            TrackPopupMenu(self.handle, flags, at.x, at.y, None, window, None).0
        };
        self.choices.get((id as usize).checked_sub(1)?).copied()
    }
}

impl Drop for Menu {
    fn drop(&mut self) {
        let _ = unsafe { DestroyMenu(self.handle) };
    }
}

/// Windows sends this to every window when the taskbar starts again without its icons.
pub fn taskbar_message() -> u32 {
    unsafe { RegisterWindowMessageW(w!("TaskbarCreated")) }
}

/// Copies as much as fits, and ends it with a null.
fn copy(target: &mut [u16], text: &str) {
    let room = target.len() - 1;
    for (unit, target) in text.encode_utf16().take(room).zip(target) {
        *target = unit;
    }
}
