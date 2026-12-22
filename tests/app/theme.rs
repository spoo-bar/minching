//! Switches Windows between light and dark, and back when the test ends.

use windows::Win32::Foundation::{ERROR_SUCCESS, LPARAM, WPARAM};
use windows::Win32::System::Registry::{
    HKEY_CURRENT_USER, REG_DWORD, RRF_RT_REG_DWORD, RegDeleteKeyValueW, RegGetValueW,
    RegSetKeyValueW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    HWND_BROADCAST, SMTO_ABORTIFHUNG, SendMessageTimeoutW, WM_SETTINGCHANGE,
};
use windows::core::{PCWSTR, w};

const KEY: PCWSTR = w!(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize");
const VALUE: PCWSTR = w!("AppsUseLightTheme");

/// Holds the user's own choice, `None` if there is none yet, and restores it.
pub struct UserTheme(Option<u32>);

impl UserTheme {
    pub fn remember() -> Self {
        let mut light = 0u32;
        let mut size = size_of::<u32>() as u32;
        let found = unsafe {
            let target = Some((&raw mut light).cast());
            let kind = RRF_RT_REG_DWORD;
            RegGetValueW(
                HKEY_CURRENT_USER,
                KEY,
                VALUE,
                kind,
                None,
                target,
                Some(&mut size),
            )
        };
        Self((found == ERROR_SUCCESS).then_some(light))
    }

    pub fn switch(&self, light: bool) {
        set(Some(light.into()));
    }
}

impl Drop for UserTheme {
    fn drop(&mut self) {
        set(self.0);
    }
}

/// Does what the Settings app does: stores the choice, then tells every window.
fn set(light: Option<u32>) {
    unsafe {
        let result = match light {
            Some(light) => {
                let (data, size) = ((&raw const light).cast(), size_of::<u32>() as u32);
                RegSetKeyValueW(HKEY_CURRENT_USER, KEY, VALUE, REG_DWORD.0, Some(data), size)
            }
            None => RegDeleteKeyValueW(HKEY_CURRENT_USER, KEY, VALUE),
        };
        if result != ERROR_SUCCESS {
            eprintln!("the theme could not be changed: {result:?}");
        }
        let about = w!("ImmersiveColorSet").as_ptr() as isize;
        let (message, flags) = (WM_SETTINGCHANGE, SMTO_ABORTIFHUNG);
        let about = LPARAM(about);
        SendMessageTimeoutW(HWND_BROADCAST, message, WPARAM(0), about, flags, 1000, None);
    }
}
