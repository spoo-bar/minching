//! What Minchu keeps and reads in the registry of Windows.

use std::os::windows::ffi::OsStrExt;
use windows::Win32::Foundation::ERROR_FILE_NOT_FOUND;
use windows::Win32::System::Registry::{
    HKEY_CURRENT_USER, REG_SZ, RRF_RT_REG_DWORD, RRF_RT_REG_SZ, RegDeleteKeyValueW, RegGetValueW,
    RegSetKeyValueW,
};
use windows::Win32::UI::Shell::{SHCNE_ASSOCCHANGED, SHCNF_IDLIST, SHChangeNotify};
use windows::core::{HSTRING, PCWSTR, Result, w};

/// Lets Windows start Minchu without a window when the user signs in, or stops that.
pub fn start_with_windows(start: bool) -> Result<()> {
    const RUN: PCWSTR = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Run");
    const NAME: PCWSTR = w!("Minchu");
    unsafe {
        if !start {
            let result = RegDeleteKeyValueW(HKEY_CURRENT_USER, RUN, NAME);
            return match result {
                ERROR_FILE_NOT_FOUND => Ok(()),
                result => result.ok(),
            };
        }
        let exe = std::env::current_exe()?;
        let command: Vec<u16> = std::iter::once(u16::from(b'"'))
            .chain(exe.as_os_str().encode_wide())
            .chain("\" --tray\0".encode_utf16())
            .collect();
        let size = size_of_val(&command[..]) as u32;
        let data = Some(command.as_ptr().cast());
        RegSetKeyValueW(HKEY_CURRENT_USER, RUN, NAME, REG_SZ.0, data, size).ok()
    }
}

/// Offers Minchu for Markdown files. Which app a double click opens is for the user to choose.
/// The uninstaller in packaging/installer/minchu.iss removes all of this.
pub fn register_markdown() -> Result<()> {
    let exe = std::env::current_exe()?.display().to_string();
    let command = format!("\"{exe}\" \"%1\"");
    let class = "Software\\Classes\\Minchu.md";
    let open = format!("{class}\\shell\\open\\command");
    // Windows remembers the name of an exe that it has shown before, so the name is here as well.
    let names = format!("{class}\\Application");
    if user_value(&open, "").as_deref() == Some(&*command)
        && user_value(&names, "ApplicationName").is_some()
    {
        return Ok(());
    }
    let app = "Software\\Minchu\\Capabilities";
    let types = format!("{app}\\FileAssociations");
    let icon = format!("{exe},0");
    for (key, name, value) in [
        (class, "", "Markdown note"),
        (&*names, "ApplicationName", "Minchu"),
        (&*format!("{class}\\DefaultIcon"), "", &*icon),
        ("Software\\Classes\\.md\\OpenWithProgids", "Minchu.md", ""),
        (app, "ApplicationName", "Minchu"),
        (
            app,
            "ApplicationDescription",
            "A calm, fast Markdown notes app",
        ),
        (&*types, ".md", "Minchu.md"),
        ("Software\\RegisteredApplications", "Minchu", app),
        // Last, because it says that the rest is there.
        (&*open, "", &*command),
    ] {
        set_user_value(key, name, value)?;
    }
    unsafe { SHChangeNotify(SHCNE_ASSOCCHANGED, SHCNF_IDLIST, None, None) };
    Ok(())
}

fn user_value(key: &str, name: &str) -> Option<String> {
    let mut text = [0u16; 1024];
    let mut size = size_of_val(&text) as u32;
    let (key, name) = (HSTRING::from(key), HSTRING::from(name));
    let data = Some(text.as_mut_ptr().cast());
    let result = unsafe {
        let size = Some(&raw mut size);
        RegGetValueW(
            HKEY_CURRENT_USER,
            &key,
            &name,
            RRF_RT_REG_SZ,
            None,
            data,
            size,
        )
    };
    result.ok().ok()?;
    let end = text.iter().position(|&unit| unit == 0)?;
    Some(String::from_utf16_lossy(&text[..end]))
}

/// Whether the user wants misspelled words to be marked, from the typing settings of Windows.
pub fn wants_spelling() -> bool {
    let mut value = 1u32;
    let mut size = size_of_val(&value) as u32;
    let _ = unsafe {
        let data = Some((&raw mut value).cast());
        let key = w!("Software\\Microsoft\\TabletTip\\1.7");
        let name = w!("EnableSpellchecking");
        let size = Some(&raw mut size);
        RegGetValueW(
            HKEY_CURRENT_USER,
            key,
            name,
            RRF_RT_REG_DWORD,
            None,
            data,
            size,
        )
    };
    value != 0
}

fn set_user_value(key: &str, name: &str, value: &str) -> Result<()> {
    let value: Vec<u16> = value.encode_utf16().chain([0]).collect();
    let size = size_of_val(&value[..]) as u32;
    let (key, name) = (HSTRING::from(key), HSTRING::from(name));
    let data = Some(value.as_ptr().cast());
    unsafe { RegSetKeyValueW(HKEY_CURRENT_USER, &key, &name, REG_SZ.0, data, size) }.ok()
}
