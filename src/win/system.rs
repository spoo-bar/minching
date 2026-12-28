use crate::date::Date;
use crate::theme::{AccentShades, Mode, Rgb};
use std::ffi::OsString;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::io::Write;
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};
use std::sync::Once;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use windows::UI::ViewManagement::{UIColorType, UISettings};
use windows::Win32::Foundation::{
    APPMODEL_ERROR_NO_PACKAGE, E_ABORT, ERROR_ALREADY_EXISTS, ERROR_FILE_NOT_FOUND, FILETIME,
    GetLastError, GlobalFree, HANDLE, HGLOBAL, HWND, LPARAM, SYSTEMTIME, WPARAM,
};
use windows::Win32::Globalization::{
    ENUM_DATE_FORMATS_FLAGS, GetDateFormatEx, GetLocaleInfoEx, GetUserDefaultUILanguage,
    LCIDToLocaleName, LOCALE_SMONTHDAY,
};
use windows::Win32::Graphics::Dwm::DwmFlush;
use windows::Win32::Storage::Packaging::Appx::GetCurrentPackageFullName;
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, CoCreateInstance, CoIncrementMTAUsage, CoTaskMemFree,
};
use windows::Win32::System::DataExchange::{
    COPYDATASTRUCT, CloseClipboard, EmptyClipboard, GetClipboardData, OpenClipboard,
    SetClipboardData,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Memory::{
    GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock,
};
use windows::Win32::System::Ole::CF_UNICODETEXT;
use windows::Win32::System::Performance::QueryPerformanceCounter;
use windows::Win32::System::Registry::{
    HKEY_CURRENT_USER, REG_SZ, RRF_RT_REG_DWORD, RRF_RT_REG_SZ, RegDeleteKeyValueW, RegGetValueW,
    RegSetKeyValueW,
};
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::System::Time::{FileTimeToSystemTime, SystemTimeToTzSpecificLocalTime};
use windows::Win32::UI::Shell::{
    FOF_ALLOWUNDO, FOF_NOCONFIRMATION, FOF_WANTNUKEWARNING, FOFX_RECYCLEONDELETE,
    FOS_FORCEFILESYSTEM, FOS_PICKFOLDERS, FileOpenDialog, FileOperation, IFileOpenDialog,
    IFileOperation, IShellItem, KF_FLAG_DONT_VERIFY, SHCNE_ASSOCCHANGED, SHCNF_IDLIST,
    SHChangeNotify, SHCreateItemFromParsingName, SHGetKnownFolderPath, SIGDN_FILESYSPATH,
    SetCurrentProcessExplicitAppUserModelID,
};
use windows::Win32::UI::WindowsAndMessaging::{
    ASFW_ANY, AllowSetForegroundWindow, EnumWindows, GetPropW, GetSystemMetrics, HICON,
    HWND_BROADCAST, ICON_BIG, IDI_APPLICATION, IDYES, IMAGE_ICON, LR_SHARED, LoadIconW, LoadImageW,
    MB_DEFBUTTON2, MB_ICONERROR, MB_ICONWARNING, MB_OK, MB_YESNO, MessageBoxW, PostMessageW,
    RegisterWindowMessageW, SM_CXSMICON, SM_CYSMICON, SMTO_NORMAL, SendMessageTimeoutW,
    SendMessageW, SetPropW, WM_COPYDATA, WM_SETICON,
};
use windows::core::{BOOL, Error, GUID, HSTRING, PCWSTR, PWSTR, Result, h, w};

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

/// Keeps what background threads load of Windows until the process ends.
///
/// The `windows` crate remembers such components, and uses them again on other threads. Without
/// this, Windows unloads them with the last background thread that uses COM, and the next use
/// crashes.
pub fn keep_components() {
    static KEPT: Once = Once::new();
    KEPT.call_once(|| {
        let _ = unsafe { CoIncrementMTAUsage() };
    });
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

/// What Minchu is started for, by Windows or from the jump list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Request {
    File(PathBuf),
    Today,
    QuickNote,
}

/// These mark a `Request` in `WM_COPYDATA`, which any program can send.
const PATH_DATA: usize = 0x4D69_6E63;
const TODAY_DATA: usize = PATH_DATA + 1;
const QUICK_NOTE_DATA: usize = PATH_DATA + 2;

pub fn received_request(lparam: LPARAM) -> Option<Request> {
    unsafe {
        let data = &*(lparam.0 as *const COPYDATASTRUCT);
        match data.dwData {
            TODAY_DATA => return Some(Request::Today),
            QUICK_NOTE_DATA => return Some(Request::QuickNote),
            PATH_DATA if !data.lpData.is_null() => {}
            _ => return None,
        }
        let units = data.cbData as usize / 2;
        let path = std::slice::from_raw_parts(data.lpData.cast::<u16>(), units);
        Some(Request::File(OsString::from_wide(path).into()))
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

/// Asks for a folder. `None` when the dialog was cancelled.
pub fn pick_folder(owner: HWND) -> Option<PathBuf> {
    unsafe {
        let dialog: IFileOpenDialog =
            CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER).ok()?;
        let options = dialog.GetOptions().ok()?;
        dialog
            .SetOptions(options | FOS_PICKFOLDERS | FOS_FORCEFILESYSTEM)
            .ok()?;
        dialog.Show(Some(owner)).ok()?;
        let folder = dialog.GetResult().ok()?;
        folder.GetDisplayName(SIGDN_FILESYSPATH).ok().map(take_path)
    }
}

/// Moves a file to the Recycle Bin. Where there is none, for example on a network drive, Windows
/// asks before it deletes the file for good.
pub fn recycle(owner: HWND, path: &Path) -> Result<()> {
    unsafe {
        let operation: IFileOperation =
            CoCreateInstance(&FileOperation, None, CLSCTX_INPROC_SERVER)?;
        operation.SetOwnerWindow(owner)?;
        operation.SetOperationFlags(
            FOF_ALLOWUNDO | FOFX_RECYCLEONDELETE | FOF_NOCONFIRMATION | FOF_WANTNUKEWARNING,
        )?;
        let file: IShellItem = SHCreateItemFromParsingName(&HSTRING::from(path), None)?;
        operation.DeleteItem(&file, None)?;
        operation.PerformOperations()?;
        if operation.GetAnyOperationsAborted()?.as_bool() {
            return Err(Error::new(E_ABORT, "it was cancelled"));
        }
    }
    Ok(())
}

pub fn confirm_close(owner: HWND, reason: &str) -> bool {
    let text = HSTRING::from(format!(
        "Minchu could not save your note: {reason}. Close anyway?"
    ));
    let style = MB_YESNO | MB_ICONWARNING | MB_DEFBUTTON2;
    unsafe { MessageBoxW(Some(owner), &text, w!("Minchu"), style) == IDYES }
}

pub fn show_start_error(error: &Error) {
    let text = HSTRING::from(format!("Minchu could not start: {}", error.message()));
    unsafe { MessageBoxW(None, &text, w!("Minchu"), MB_OK | MB_ICONERROR) };
}

/// The day on the user's calendar.
pub fn local_date(time: SystemTime) -> Date {
    // Windows counts in steps of 100 ns from 1601.
    const UNIX_EPOCH_IN_TICKS: u64 = 116_444_736_000_000_000;
    let since = time.duration_since(UNIX_EPOCH).unwrap_or_default();
    let ticks = (since.as_nanos() / 100) as u64 + UNIX_EPOCH_IN_TICKS;
    let ticks = FILETIME {
        dwLowDateTime: ticks as u32,
        dwHighDateTime: (ticks >> 32) as u32,
    };
    let (mut utc, mut local) = (SYSTEMTIME::default(), SYSTEMTIME::default());
    unsafe {
        let _ = FileTimeToSystemTime(&ticks, &mut utc);
        if SystemTimeToTzSpecificLocalTime(None, &utc, &mut local).is_err() {
            local = utc;
        }
    }
    Date {
        year: local.wYear.into(),
        month: local.wMonth as u8,
        day: local.wDay as u8,
    }
}

/// Such as Monday, 21 December, in the language of Windows.
pub fn day_title(day: Date) -> String {
    let day = SYSTEMTIME {
        wYear: day.year as u16,
        wMonth: day.month.into(),
        wDay: day.day.into(),
        ..Default::default()
    };
    // As long as Windows allows a language's name to be.
    let mut language = [0; 85];
    let language = unsafe {
        LCIDToLocaleName(GetUserDefaultUILanguage().into(), Some(&mut language), 0);
        PCWSTR(language.as_ptr())
    };
    // Windows returns lengths that include the null at the end, and 0 for an error.
    let string =
        |text: &[u16], length: i32| String::from_utf16_lossy(&text[..(length.max(1) - 1) as usize]);
    let format = |pattern: &HSTRING| {
        let mut text = [0; 80];
        let none = ENUM_DATE_FORMATS_FLAGS(0);
        let length =
            unsafe { GetDateFormatEx(language, none, Some(&day), pattern, Some(&mut text), None) };
        string(&text, length)
    };
    // Such as d MMMM or MMMM d.
    let mut pattern = [0; 80];
    let length = unsafe { GetLocaleInfoEx(language, LOCALE_SMONTHDAY, Some(&mut pattern)) };
    let pattern = match string(&pattern, length) {
        pattern if pattern.is_empty() => "d MMMM".into(),
        pattern => pattern,
    };
    let (weekday, rest) = (format(h!("dddd")), format(&pattern.into()));
    format!("{weekday}, {rest}")
}

/// Text in memory ends its lines with \n only.
pub fn normalize_newlines(text: &str) -> String {
    text.replace("\r\n", "\n").replace('\r', "\n")
}

struct Clipboard;

impl Clipboard {
    /// Another program may hold the clipboard for a moment, so this tries for about 100 ms.
    fn open(owner: HWND) -> Result<Self> {
        let mut attempt = 0;
        loop {
            match unsafe { OpenClipboard(Some(owner)) } {
                Ok(()) => return Ok(Self),
                Err(error) if attempt == 10 => return Err(error),
                Err(_) => attempt += 1,
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    }
}

impl Drop for Clipboard {
    fn drop(&mut self) {
        let _ = unsafe { CloseClipboard() };
    }
}

pub fn copy_text(owner: HWND, text: &str) -> Result<()> {
    let wide: Vec<u16> = text
        .replace('\n', "\r\n")
        .encode_utf16()
        .chain([0])
        .collect();
    let _clipboard = Clipboard::open(owner)?;
    unsafe {
        EmptyClipboard()?;
        let memory = GlobalAlloc(GMEM_MOVEABLE, size_of_val(&wide[..]))?;
        let target = GlobalLock(memory).cast::<u16>();
        let stored = if target.is_null() {
            Err(Error::from_thread())
        } else {
            target.copy_from_nonoverlapping(wide.as_ptr(), wide.len());
            let _ = GlobalUnlock(memory);
            SetClipboardData(CF_UNICODETEXT.0.into(), Some(HANDLE(memory.0)))
        };
        // The clipboard owns the memory only once it has accepted it.
        stored.map(drop).inspect_err(|_| {
            let _ = GlobalFree(Some(memory));
        })
    }
}

pub fn paste_text(owner: HWND) -> Option<String> {
    let _clipboard = Clipboard::open(owner).ok()?;
    unsafe {
        let memory = HGLOBAL(GetClipboardData(CF_UNICODETEXT.0.into()).ok()?.0);
        let source = GlobalLock(memory).cast::<u16>();
        if source.is_null() {
            return None;
        }
        let units = std::slice::from_raw_parts(source, GlobalSize(memory) / 2);
        let end = units.iter().position(|&unit| unit == 0);
        let text = String::from_utf16_lossy(&units[..end.unwrap_or(units.len())]);
        let _ = GlobalUnlock(memory);
        Some(normalize_newlines(&text))
    }
}

/// Exists while any Minchu runs, so that the uninstaller can wait for it to close.
/// packaging/installer/minchu.iss names it too.
pub fn mark_running() -> HANDLE {
    unsafe { CreateMutexW(None, false, w!("Minchu.Running")) }.unwrap_or_default()
}

pub struct SingleInstance {
    name: HSTRING,
    _mutex: HANDLE,
}

impl SingleInstance {
    fn name(state_dir: &Path) -> String {
        let mut hasher = DefaultHasher::new();
        state_dir.as_os_str().to_ascii_lowercase().hash(&mut hasher);
        format!("Minchu.{:016x}", hasher.finish())
    }

    /// Asks the process that uses this state folder to quit, if there is one.
    pub fn ask_to_quit(state_dir: &Path) {
        broadcast(quit_message(&Self::name(state_dir)));
    }

    /// `None` when another process already uses this state folder. With `come_forward` its window
    /// has then been asked to do so.
    pub fn claim(state_dir: &Path, come_forward: bool) -> Option<Self> {
        let name = HSTRING::from(Self::name(state_dir));
        unsafe {
            let mutex = CreateMutexW(None, false, &name);
            // An elevated Minchu denies access to its mutex, which also means that it runs.
            let taken = GetLastError() == ERROR_ALREADY_EXISTS || mutex.is_err();
            let instance = Self {
                name,
                _mutex: mutex.unwrap_or_default(),
            };
            if taken {
                if come_forward {
                    // This process was started by the user, so it may pass on the right to come
                    // to the foreground.
                    let _ = AllowSetForegroundWindow(ASFW_ANY);
                    broadcast(instance.activate_message());
                }
                return None;
            }
            Some(instance)
        }
    }

    /// Separates the taskbar icon and jump list of this state folder from those of others.
    pub fn use_own_taskbar_icon(&self) {
        let _ = unsafe { SetCurrentProcessExplicitAppUserModelID(&self.name) };
    }

    /// Lets `hand_over` find the window of this process.
    pub fn mark(&self, window: HWND) {
        let _ = unsafe { SetPropW(window, &self.name, Some(HANDLE(window.0))) };
    }

    /// Gives a request to the process that uses this state folder.
    pub fn hand_over(state_dir: &Path, request: &Request) {
        let name = HSTRING::from(Self::name(state_dir));
        let (kind, path) = match request {
            Request::File(path) => (PATH_DATA, path.as_path()),
            Request::Today => (TODAY_DATA, Path::new("")),
            Request::QuickNote => (QUICK_NOTE_DATA, Path::new("")),
        };
        let path: Vec<u16> = path.as_os_str().encode_wide().collect();
        let data = COPYDATASTRUCT {
            dwData: kind,
            cbData: size_of_val(&path[..]) as u32,
            lpData: path.as_ptr().cast_mut().cast(),
        };
        // This process was started by the user, so it may pass on the right to come to the
        // foreground.
        let _ = unsafe { AllowSetForegroundWindow(ASFW_ANY) };
        // That process may still be starting.
        for _ in 0..100 {
            if let Some(window) = marked_window(&name) {
                let data = LPARAM(&raw const data as isize);
                let (none, most) = (WPARAM(0), 5000);
                unsafe {
                    SendMessageTimeoutW(window, WM_COPYDATA, none, data, SMTO_NORMAL, most, None)
                };
                return;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    pub fn activate_message(&self) -> u32 {
        unsafe { RegisterWindowMessageW(&self.name) }
    }

    pub fn quit_message(&self) -> u32 {
        quit_message(&self.name.to_string_lossy())
    }
}

fn marked_window(name: &HSTRING) -> Option<HWND> {
    struct Search<'a> {
        name: &'a HSTRING,
        found: Option<HWND>,
    }
    unsafe extern "system" fn check(window: HWND, search: LPARAM) -> BOOL {
        unsafe {
            let search = &mut *(search.0 as *mut Search);
            if !GetPropW(window, search.name).is_invalid() {
                search.found = Some(window);
            }
            search.found.is_none().into()
        }
    }
    let mut search = Search { name, found: None };
    // It returns an error when the search stops early, which means success here.
    let _ = unsafe { EnumWindows(Some(check), LPARAM(&raw mut search as isize)) };
    search.found
}

fn quit_message(name: &str) -> u32 {
    unsafe { RegisterWindowMessageW(&HSTRING::from(format!("{name}.Quit"))) }
}

/// Posts a message to every window. Only Minchu knows what it means.
fn broadcast(message: u32) {
    let _ = unsafe { PostMessageW(Some(HWND_BROADCAST), message, WPARAM(0), LPARAM(0)) };
}

#[derive(Clone, Copy)]
pub struct Trace;

impl Trace {
    pub fn line(&self, text: std::fmt::Arguments) {
        let mut out = std::io::stdout().lock();
        let _ = writeln!(out, "{text}");
        let _ = out.flush();
    }

    pub fn frame(&self) {
        let presented = ticks();
        let _ = unsafe { DwmFlush() };
        self.line(format_args!("frame {presented} {}", ticks()));
    }

    pub fn colors(&self, mode: Mode, Rgb(r, g, b): Rgb) {
        let mode = match mode {
            Mode::Light => "light",
            Mode::Dark => "dark",
        };
        self.line(format_args!("mode {mode}"));
        self.line(format_args!("caret #{r:02X}{g:02X}{b:02X}"));
    }
}

fn ticks() -> i64 {
    let mut ticks = 0;
    let _ = unsafe { QueryPerformanceCounter(&mut ticks) };
    ticks
}
