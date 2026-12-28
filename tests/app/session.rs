use std::cell::RefCell;
use std::ffi::c_void;
use std::fs;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::thread;
use std::time::{Duration, Instant};
use tempfile::TempDir;
use windows::Win32::Foundation::{FILETIME, HANDLE, HWND, LPARAM, POINT, RECT};
use windows::Win32::Graphics::Gdi::ClientToScreen;
use windows::Win32::System::Threading::{AttachThreadInput, GetCurrentThreadId, GetProcessTimes};
use windows::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, GetDpiForWindow, SetProcessDpiAwarenessContext,
};
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::w;

pub const PATIENCE: Duration = Duration::from_secs(10);
const QUIET: Duration = Duration::from_millis(300);

pub struct Folders(TempDir);

impl Folders {
    pub fn new() -> Self {
        Self(tempfile::tempdir().expect("no folder for the test"))
    }
    pub fn with_note(text: &str) -> Self {
        let folders = Self::new();
        fs::create_dir(folders.notes()).unwrap();
        fs::write(folders.note(), text).unwrap();
        folders
    }
    pub fn state(&self) -> PathBuf {
        self.0.path().join("state")
    }
    pub fn notes(&self) -> PathBuf {
        self.0.path().join("notes")
    }
    pub fn note(&self) -> PathBuf {
        self.notes().join("Note.md")
    }

    pub fn expect_note(&self, expected: &str, within: Duration) {
        self.expect_file("Note.md", expected, within);
    }

    pub fn expect_file(&self, name: &str, expected: &str, within: Duration) {
        let path = self.notes().join(name);
        let deadline = Instant::now() + within;
        loop {
            let saved = fs::read(&path);
            if saved
                .as_ref()
                .is_ok_and(|bytes| bytes == expected.as_bytes())
            {
                return;
            }
            if Instant::now() > deadline {
                let saved = saved.map(|bytes| shorten(&String::from_utf8_lossy(&bytes)));
                panic!(
                    "after {within:?} {name} is {saved:?} instead of {:?}",
                    shorten(expected)
                );
            }
            thread::sleep(Duration::from_millis(10));
        }
    }
}

/// Waits until the file is gone.
pub fn expect_gone(path: &Path) {
    let deadline = Instant::now() + PATIENCE;
    while path.exists() {
        assert!(
            Instant::now() < deadline,
            "{} is still there. In front is {}",
            path.display(),
            front_window()
        );
        thread::sleep(Duration::from_millis(10));
    }
}

fn shorten(text: &str) -> String {
    if text.chars().count() <= 400 {
        return text.into();
    }
    let start: String = text.chars().take(200).collect();
    let end: String = text.chars().rev().take(200).collect();
    let end: String = end.chars().rev().collect();
    format!("{start} ... {end} ({} bytes)", text.len())
}

pub fn command(folders: &Folders) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_minching"));
    command.arg("--state-dir").arg(folders.state());
    command.arg("--notes-dir").arg(folders.notes());
    command
}

/// The window in a trace line.
pub fn handle(line: &str) -> HWND {
    HWND(line.parse::<usize>().unwrap() as *mut c_void)
}

pub struct Session {
    app: Child,
    lines: Receiver<String>,
    seen: RefCell<Vec<String>>,
    pub window: HWND,
    pub quick: HWND,
    state: PathBuf,
}

impl Session {
    /// Starts the app and waits until it has the keyboard focus and is ready for everything.
    pub fn launch(folders: &Folders) -> Self {
        Self::start(folders, false, None)
    }

    pub fn launch_with(folders: &Folders, argument: impl AsRef<Path>) -> Self {
        Self::start(folders, false, Some(argument.as_ref()))
    }

    /// Starts the app only for a quick note, as the jump list does.
    pub fn launch_quick_note(folders: &Folders) -> Self {
        let session = Self::start(folders, true, Some(Path::new("--quick")));
        session.expect_visible(session.quick, true);
        session
    }

    /// Starts the app as Windows does, without a window.
    pub fn launch_in_tray(folders: &Folders) -> Self {
        Self::start(folders, true, None)
    }

    fn start(folders: &Folders, in_tray: bool, argument: Option<&Path>) -> Self {
        // Otherwise Windows reports scaled positions to this process.
        let _ =
            unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
        let mut app = command(folders)
            .arg("--trace")
            .args(in_tray.then_some("--tray"))
            .args(argument)
            .stdout(Stdio::piped())
            .spawn()
            .expect("minching.exe did not start");
        let output = BufReader::new(app.stdout.take().unwrap());
        let (sender, lines) = mpsc::channel();
        thread::spawn(move || {
            for line in output.lines().map_while(Result::ok) {
                if sender.send(line).is_err() {
                    return;
                }
            }
        });
        // From here on, dropping the session ends the app.
        let mut session = Self {
            app,
            lines,
            seen: RefCell::default(),
            window: HWND::default(),
            quick: HWND::default(),
            state: folders.state(),
        };
        if !in_tray {
            session.window = handle(&session.expect_line("window "));
            session.expect_line("frame ");
        }
        session.expect_line("ready");
        session.window = handle(&session.latest("window "));
        session.quick = handle(&session.latest("quick "));
        if !in_tray {
            session.bring_to_front();
        }
        session
    }

    /// Opens a file as a double click does while Minching runs, and waits until it is there.
    pub fn open(&self, folders: &Folders, path: &Path) {
        let mut second = command(folders).arg(path).spawn().unwrap();
        assert!(second.wait().unwrap().success());
        self.wait_until_idle();
    }

    /// Waits for a trace line that starts with `prefix`, and returns the rest of it.
    pub fn expect_line(&self, prefix: &str) -> String {
        let deadline = Instant::now() + PATIENCE;
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            match self.next_line(left) {
                Ok(line) => {
                    if let Some(rest) = line.strip_prefix(prefix) {
                        return rest.into();
                    }
                }
                Err(error) => panic!(
                    "waited for the trace line {prefix:?}: {error}. The lines so far: {:#?}",
                    self.seen.borrow()
                ),
            }
        }
    }

    fn next_line(&self, within: Duration) -> Result<String, RecvTimeoutError> {
        let line = self.lines.recv_timeout(within)?;
        self.seen.borrow_mut().push(line.clone());
        Ok(line)
    }

    pub fn latest(&self, prefix: &str) -> String {
        let seen = self.seen.borrow();
        let line = seen.iter().rev().find_map(|line| line.strip_prefix(prefix));
        line.unwrap_or_else(|| panic!("no trace line {prefix:?} in {seen:#?}"))
            .into()
    }

    pub fn wait_until_idle(&self) {
        let deadline = Instant::now() + PATIENCE;
        while Instant::now() < deadline {
            match self.next_line(QUIET) {
                Ok(_) => {}
                Err(RecvTimeoutError::Timeout) => return,
                Err(RecvTimeoutError::Disconnected) => panic!("Minching ended instead of idling"),
            }
        }
        panic!("Minching was still drawing after {PATIENCE:?}, so it is never idle");
    }

    pub fn lines_during(&self, time: Duration) -> Vec<String> {
        thread::sleep(time);
        self.lines.try_iter().collect()
    }

    pub fn cpu_time(&self) -> Duration {
        use std::os::windows::io::AsRawHandle;
        let process = HANDLE(self.app.as_raw_handle());
        let [mut created, mut ended, mut kernel, mut user] = [FILETIME::default(); 4];
        unsafe { GetProcessTimes(process, &mut created, &mut ended, &mut kernel, &mut user) }
            .expect("no processor time for the app");
        // In steps of 100 ns.
        let ticks =
            |time: FILETIME| u64::from(time.dwHighDateTime) << 32 | u64::from(time.dwLowDateTime);
        Duration::from_nanos((ticks(kernel) + ticks(user)) * 100)
    }

    pub fn is_in_front(&self) -> bool {
        unsafe { GetForegroundWindow() == self.window }
    }

    fn bring_to_front(&self) {
        let deadline = Instant::now() + PATIENCE;
        while !self.is_in_front() {
            assert!(
                Instant::now() < deadline,
                "Minching could not be brought to the front of {}",
                front_window()
            );
            unsafe {
                // Windows lets a thread choose the front window only while it shares the input
                // state of the thread that has it now.
                let ours = GetCurrentThreadId();
                let theirs = GetWindowThreadProcessId(GetForegroundWindow(), None);
                let attached = AttachThreadInput(ours, theirs, true);
                let _ = SetForegroundWindow(self.window);
                if attached.as_bool() {
                    let _ = AttachThreadInput(ours, theirs, false);
                }
            }
            thread::sleep(Duration::from_millis(50));
        }
    }

    /// Presses the keys that open a quick note from any app, and waits for its window.
    pub fn open_quick_note(&self) {
        let keys = [VK_CONTROL, VK_MENU, VK_N];
        let down = keys.map(|code| key(code, 0, KEYBD_EVENT_FLAGS(0)));
        let up = keys.map(|code| key(code, 0, KEYEVENTF_KEYUP));
        let inputs = [down, up].concat();
        let sent = unsafe { SendInput(&inputs, size_of::<INPUT>() as i32) };
        assert_eq!(sent as usize, inputs.len(), "Windows refused the input");
        self.expect_visible(self.quick, true);
        let deadline = Instant::now() + PATIENCE;
        while unsafe { GetForegroundWindow() } != self.quick {
            assert!(
                Instant::now() < deadline,
                "the quick note is behind {}",
                front_window()
            );
            thread::sleep(Duration::from_millis(10));
        }
    }

    fn send(&self, inputs: &[INPUT]) {
        let mut process = 0;
        unsafe { GetWindowThreadProcessId(GetForegroundWindow(), Some(&mut process)) };
        assert_eq!(
            process,
            self.app.id(),
            "another window took the focus from Minching: {}",
            front_window()
        );
        let sent = unsafe { SendInput(inputs, size_of::<INPUT>() as i32) };
        assert_eq!(sent as usize, inputs.len(), "Windows refused the input");
    }

    /// Types any text, whatever the keyboard layout. A newline is the Enter key.
    pub fn type_text(&self, text: &str) {
        for char in text.chars() {
            if char == '\n' {
                self.press(&[VK_RETURN]);
                continue;
            }
            let units = char.encode_utf16(&mut [0; 2]).to_vec();
            let inputs = units.iter().flat_map(|&unit| {
                [KEYEVENTF_UNICODE, KEYEVENTF_UNICODE | KEYEVENTF_KEYUP]
                    .map(|flags| key(VIRTUAL_KEY(0), unit, flags))
            });
            self.send(&Vec::from_iter(inputs));
        }
    }

    pub fn press(&self, keys: &[VIRTUAL_KEY]) {
        let input = |&code: &VIRTUAL_KEY, up: KEYBD_EVENT_FLAGS| {
            let scan = unsafe { MapVirtualKeyW(code.0.into(), MAPVK_VK_TO_VSC) } as u16;
            // Without this flag the arrow and editing keys are those of the number pad.
            let extended = [
                VK_LEFT, VK_RIGHT, VK_UP, VK_DOWN, VK_HOME, VK_END, VK_PRIOR, VK_NEXT, VK_DELETE,
                VK_INSERT,
            ];
            let kind = if extended.contains(&code) {
                KEYEVENTF_EXTENDEDKEY
            } else {
                KEYBD_EVENT_FLAGS(0)
            };
            key(code, scan, kind | up)
        };
        let down = keys.iter().map(|key| input(key, KEYBD_EVENT_FLAGS(0)));
        let up = keys.iter().rev().map(|key| input(key, KEYEVENTF_KEYUP));
        self.send(&Vec::from_iter(down.chain(up)));
    }

    /// Moves the mouse to a point in the window, in DIPs from the top left.
    pub fn move_mouse(&self, x: f32, y: f32) {
        let scale = self.scale();
        let mut point = POINT {
            x: (x * scale) as i32,
            y: (y * scale) as i32,
        };
        unsafe {
            let _ = ClientToScreen(self.window, &mut point);
            SetCursorPos(point.x, point.y).expect("the mouse did not move");
        }
    }

    pub fn double_click(&self, x: f32, y: f32) {
        self.clicks(x, y, 2);
    }

    pub fn click(&self, x: f32, y: f32) {
        self.clicks(x, y, 1);
    }

    pub fn control_click(&self, x: f32, y: f32) {
        self.send(&[key(VK_CONTROL, 0, KEYBD_EVENT_FLAGS(0))]);
        self.clicks(x, y, 1);
        self.send(&[key(VK_CONTROL, 0, KEYEVENTF_KEYUP)]);
    }

    fn clicks(&self, x: f32, y: f32, count: usize) {
        self.move_mouse(x, y);
        let button = |flags| INPUT {
            r#type: INPUT_MOUSE,
            Anonymous: INPUT_0 {
                mi: MOUSEINPUT {
                    dwFlags: flags,
                    ..Default::default()
                },
            },
        };
        let click = [button(MOUSEEVENTF_LEFTDOWN), button(MOUSEEVENTF_LEFTUP)];
        self.send(&click.repeat(count));
    }

    /// In DIPs.
    /// Waits until a menu is open.
    pub fn expect_menu(&self) {
        let deadline = Instant::now() + PATIENCE;
        // This is the class of all menus.
        while unsafe { FindWindowW(w!("#32768"), None) }.is_err() {
            assert!(Instant::now() < deadline, "no menu opened");
            thread::sleep(Duration::from_millis(10));
        }
        thread::sleep(QUIET);
    }

    /// What Minching tells Windows about a point, such as `HTMAXBUTTON`.
    pub fn hit_test(&self, x: f32, y: f32) -> u32 {
        let scale = self.scale();
        let mut point = POINT {
            x: (x * scale) as i32,
            y: (y * scale) as i32,
        };
        let _ = unsafe { ClientToScreen(self.window, &mut point) };
        let place = LPARAM(((point.y as u16 as isize) << 16) | point.x as u16 as isize);
        let answer = unsafe { SendMessageW(self.window, WM_NCHITTEST, None, Some(place)) };
        answer.0 as u32
    }

    pub fn client_width(&self) -> f32 {
        let mut rect = RECT::default();
        unsafe { GetClientRect(self.window, &mut rect) }.expect("the window has no size");
        rect.right as f32 / self.scale()
    }

    pub fn scale(&self) -> f32 {
        unsafe { GetDpiForWindow(self.window) as f32 / 96.0 }
    }

    pub fn rect(&self) -> RECT {
        let mut rect = RECT::default();
        unsafe { GetWindowRect(self.window, &mut rect) }.expect("the window has no position");
        rect
    }

    pub fn place(&self, rect: RECT) {
        let (width, height) = (rect.right - rect.left, rect.bottom - rect.top);
        let flags = SWP_NOZORDER | SWP_NOACTIVATE;
        unsafe { SetWindowPos(self.window, None, rect.left, rect.top, width, height, flags) }
            .expect("the window did not move");
    }

    /// Presses Alt+F4, which waits its turn behind the keys pressed before it.
    pub fn ask_to_close(&self) {
        self.press(&[VK_MENU, VK_F4]);
    }

    pub fn expect_dialog(&self) {
        let deadline = Instant::now() + PATIENCE;
        loop {
            let popup = unsafe { GetLastActivePopup(self.window) };
            if popup != self.window && popup == unsafe { GetForegroundWindow() } {
                return;
            }
            assert!(
                Instant::now() < deadline,
                "Minching asked nothing. In front is {}",
                front_window()
            );
            thread::sleep(Duration::from_millis(20));
        }
    }

    /// Closes the window, and then quits, because Minching goes on running in the tray.
    pub fn close(self) {
        self.ask_to_close();
        self.expect_visible(self.window, false);
        self.quit();
    }

    pub fn expect_visible(&self, window: HWND, visible: bool) {
        let deadline = Instant::now() + PATIENCE;
        while unsafe { IsWindowVisible(window) }.as_bool() != visible {
            assert!(
                Instant::now() < deadline,
                "the window should be visible: {visible}. In front is {}",
                front_window()
            );
            thread::sleep(Duration::from_millis(10));
        }
    }

    pub fn quit(mut self) {
        let quit = Command::new(env!("CARGO_BIN_EXE_minching"))
            .arg("--state-dir")
            .arg(&self.state)
            .arg("--quit")
            .status();
        assert!(quit.unwrap().success());
        let deadline = Instant::now() + PATIENCE;
        loop {
            if let Some(status) = self.app.try_wait().unwrap() {
                assert!(status.success(), "Minching ended with {status}");
                return;
            }
            assert!(Instant::now() < deadline, "Minching did not quit");
            thread::sleep(Duration::from_millis(10));
        }
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        let _ = self.app.kill();
        let _ = self.app.wait();
    }
}

fn key(code: VIRTUAL_KEY, scan: u16, flags: KEYBD_EVENT_FLAGS) -> INPUT {
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: code,
                wScan: scan,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: 0,
            },
        },
    }
}

fn front_window() -> String {
    let mut title = [0; 200];
    let len = unsafe { GetWindowTextW(GetForegroundWindow(), &mut title) };
    format!("{:?}", String::from_utf16_lossy(&title[..len as usize]))
}
