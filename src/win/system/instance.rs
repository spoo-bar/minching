//! Only one Minchu runs for each state folder. Another start hands over what it was for.

use std::ffi::OsString;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};
use std::time::Duration;
use windows::Win32::Foundation::{
    ERROR_ALREADY_EXISTS, GetLastError, HANDLE, HWND, LPARAM, WPARAM,
};
use windows::Win32::System::DataExchange::COPYDATASTRUCT;
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::Shell::SetCurrentProcessExplicitAppUserModelID;
use windows::Win32::UI::WindowsAndMessaging::{
    ASFW_ANY, AllowSetForegroundWindow, EnumWindows, GetPropW, HWND_BROADCAST, PostMessageW,
    RegisterWindowMessageW, SMTO_NORMAL, SendMessageTimeoutW, SetPropW, WM_COPYDATA,
};
use windows::core::{BOOL, HSTRING, w};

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
    pub(super) fn name(state_dir: &Path) -> String {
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
