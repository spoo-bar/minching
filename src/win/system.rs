//! What Minchu asks of Windows, apart from its windows and text input.

mod calendar;
mod clipboard;
mod dialogs;
mod instance;
mod registry;
mod trace;

use crate::theme::{AccentShades, Mode, Rgb};
pub use calendar::{day_title, local_date};
pub use clipboard::{copy_text, normalize_newlines, paste_text};
pub use dialogs::{confirm_close, pick_folder, recycle, show_start_error};
pub use instance::{Request, SingleInstance, mark_running, received_request};
pub use registry::{register_markdown, start_with_windows, wants_spelling};
use std::ffi::OsString;
use std::os::windows::ffi::OsStringExt;
use std::path::PathBuf;
pub use trace::Trace;
use windows::UI::ViewManagement::{UIColorType, UISettings};
use windows::Win32::Foundation::{APPMODEL_ERROR_NO_PACKAGE, HWND, LPARAM, WPARAM};
use windows::Win32::Storage::Packaging::Appx::GetCurrentPackageFullName;
use windows::Win32::System::Com::CoTaskMemFree;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Shell::{KF_FLAG_DONT_VERIFY, SHGetKnownFolderPath};
use windows::Win32::UI::WindowsAndMessaging::{
    GetSystemMetrics, HICON, ICON_BIG, IDI_APPLICATION, IMAGE_ICON, LR_SHARED, LoadIconW,
    LoadImageW, SM_CXSMICON, SM_CYSMICON, SendMessageW, WM_SETICON,
};
use windows::core::{GUID, PCWSTR, PWSTR, Result};

/// The colours Windows is set to: dark when its background colour is dark.
pub fn appearance(settings: &UISettings) -> Result<(Mode, AccentShades)> {
    let color = |kind| {
        settings
            .GetColorValue(kind)
            .map(|color| Rgb(color.R, color.G, color.B))
    };
    let Rgb(r, g, b) = color(UIColorType::Background)?;
    let (mode, shades): (_, &[_]) = if u32::from(r) + u32::from(g) + u32::from(b) < 3 * 128 {
        (
            Mode::Dark,
            &[UIColorType::AccentLight2, UIColorType::AccentLight3],
        )
    } else {
        (
            Mode::Light,
            &[
                UIColorType::AccentDark1,
                UIColorType::AccentDark2,
                UIColorType::AccentDark3,
            ],
        )
    };
    let shades = shades
        .iter()
        .map(|&kind| color(kind))
        .collect::<Result<_>>()?;
    Ok((mode, AccentShades(shades)))
}

/// Gives the window the icon of the exe, for the taskbar and Alt+Tab.
pub fn set_window_icon(window: HWND) {
    unsafe {
        let Ok(module) = GetModuleHandleW(None) else {
            return;
        };
        // 1 is the icon's number in build.rs. The test binaries have no icon.
        if let Ok(icon) = LoadIconW(Some(module.into()), PCWSTR(std::ptr::without_provenance(1))) {
            let big = WPARAM(ICON_BIG as usize);
            SendMessageW(window, WM_SETICON, Some(big), Some(LPARAM(icon.0 as isize)));
        }
    }
}

/// The icon of the exe at the size that the tray uses. The test binaries get a general one.
pub fn small_icon() -> HICON {
    unsafe {
        let own = GetModuleHandleW(None).ok().and_then(|module| {
            let (width, height) = (GetSystemMetrics(SM_CXSMICON), GetSystemMetrics(SM_CYSMICON));
            let name = PCWSTR(std::ptr::without_provenance(1));
            let shared = LR_SHARED;
            LoadImageW(Some(module.into()), name, IMAGE_ICON, width, height, shared).ok()
        });
        own.map_or_else(
            || LoadIconW(None, IDI_APPLICATION).unwrap_or_default(),
            |icon| HICON(icon.0),
        )
    }
}

/// Whether this copy is from the Microsoft Store. Windows keeps its registry entries apart, so
/// it cannot start with Windows in the usual way.
pub fn is_packaged() -> bool {
    let mut length = 0;
    unsafe { GetCurrentPackageFullName(&mut length, None) != APPMODEL_ERROR_NO_PACKAGE }
}

pub fn known_folder(id: &GUID) -> Result<PathBuf> {
    unsafe { SHGetKnownFolderPath(id, KF_FLAG_DONT_VERIFY, None) }.map(take_path)
}

/// Turns a path that the shell allocated into an owned one.
fn take_path(path: PWSTR) -> PathBuf {
    unsafe {
        let owned = OsString::from_wide(path.as_wide()).into();
        CoTaskMemFree(Some(path.0.cast()));
        owned
    }
}
