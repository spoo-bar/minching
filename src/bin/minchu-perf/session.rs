use std::error::Error;
use std::ffi::c_void;
use std::fs;
use std::io::{BufRead, BufReader};
use std::os::windows::io::AsRawHandle;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdout, Command, Stdio};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::thread;
use std::time::{Duration, Instant};
use windows::Win32::Foundation::{HANDLE, HWND, LPARAM, WPARAM};
use windows::Win32::System::Performance::{QueryPerformanceCounter, QueryPerformanceFrequency};
use windows::Win32::System::ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS_EX2};
use windows::Win32::System::Threading::{AttachThreadInput, GetCurrentThreadId};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    INPUT, INPUT_0, INPUT_KEYBOARD, KEYBD_EVENT_FLAGS, KEYBDINPUT, KEYEVENTF_KEYUP,
    MAPVK_VK_TO_VSC, MapVirtualKeyW, SendInput, VIRTUAL_KEY, VK_CONTROL, VK_K, VK_MENU, VK_N,
    VK_RETURN,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetForegroundWindow, GetWindowThreadProcessId, IsWindowVisible, PostMessageW,
    SetForegroundWindow, WM_CLOSE,
};

pub type Result<T> = std::result::Result<T, Box<dyn Error>>;

const PATIENCE: Duration = Duration::from_secs(10);
const IDLE: Duration = Duration::from_millis(40);

const NOTE: &str = "Einkauf\n\nMilch, Brot und Käse. Danach die Bücher zur Bibliothek bringen.\n";

/// The time from an event to its frame, in milliseconds.
#[derive(Clone, Copy)]
pub struct Latency {
    /// When the app had handed the frame to Windows.
    pub presented: f64,
    /// When Windows had put the frame on the screen.
    pub composed: f64,
}

pub struct Scratch {
    dir: PathBuf,
    /// How many notes there are besides the open one.
    others: usize,
}

impl Scratch {
    pub fn new() -> Self {
        Self::with_notes(0)
    }

    pub fn with_notes(others: usize) -> Self {
        let name = format!("minchu-perf-{}-{others}", std::process::id());
        let dir = std::env::temp_dir().join(name);
        Self { dir, others }
    }

    pub fn state(&self) -> PathBuf {
        self.dir.join("state")
    }

    pub fn notes(&self) -> PathBuf {
        self.dir.join("notes")
    }

    fn note(&self) -> PathBuf {
        self.notes().join("Note.md")
    }

    pub fn reset(&self) -> Result<()> {
        if self.dir.exists() {
            fs::remove_dir_all(&self.dir)?;
        }
        fs::create_dir_all(self.state())?;
        fs::create_dir_all(self.notes())?;
        for number in 0..self.others {
            let path = self.notes().join(format!("Notiz {number}.md"));
            fs::write(path, other_note(number))?;
        }
        fs::write(self.note(), NOTE)?;
        Ok(())
    }
}

/// About 2 KB of text that differs from note to note.
fn other_note(number: usize) -> String {
    const WORDS: [&str; 16] = [
        "Brot",
        "morgen",
        "Bibliothek",
        "the",
        "garden",
        "Käse",
        "und",
        "shelf",
        "library",
        "Tee",
        "Anna",
        "bike",
        "über",
        "winter",
        "plan",
        "ruhig",
    ];
    let mut state = number as u32 + 1;
    let words = (0..330).map(|_| {
        state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        WORDS[(state >> 28) as usize]
    });
    let text = Vec::from_iter(words).join(" ");
    format!("# Notiz {number}\n\n{text}\n")
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

enum Trace {
    Window(HWND),
    Frame { presented: i64, composed: i64 },
    Ready,
    Library(usize),
}

// An HWND is a number that any thread may hold.
unsafe impl Send for Trace {}

pub struct Session<'a> {
    app: Child,
    trace: Receiver<Trace>,
    window: HWND,
    scratch: &'a Scratch,
    pub first_frame: Latency,
}

impl<'a> Session<'a> {
    /// Starts the app and waits for its first frame.
    pub fn launch(app: &Path, scratch: &'a Scratch) -> Result<Self> {
        scratch.reset()?;
        let mut command = Command::new(app);
        command
            .arg("--trace")
            .arg("--state-dir")
            .arg(scratch.state())
            .arg("--notes-dir")
            .arg(scratch.notes())
            .stdin(Stdio::null())
            .stdout(Stdio::piped());

        let launched = now()?;
        let mut app = command
            .spawn()
            .map_err(|error| format!("could not start {}: {error}", app.display()))?;
        let output = app.stdout.take();
        let (_, trace) = mpsc::channel();
        // From here on, dropping the session ends the app.
        let mut session = Self {
            app,
            trace,
            window: HWND::default(),
            scratch,
            first_frame: Latency {
                presented: 0.0,
                composed: 0.0,
            },
        };
        session.trace = read_trace(output.ok_or("the app has no output to read")?);
        session.window = session.wait("its window", |line| match line {
            Trace::Window(window) => Some(window),
            _ => None,
        })?;
        session.first_frame = session.next_frame(launched, "its first frame")?;
        Ok(session)
    }

    /// Waits until everything that starts after the first frame is running.
    pub fn wait_until_ready(&self) -> Result<()> {
        self.wait("the end of its startup", |line| {
            matches!(line, Trace::Ready).then_some(())
        })?;
        self.wait_until_idle()
    }

    /// Types letters, spaces and newlines, and returns the latency of each key.
    pub fn type_keys(&self, text: &str) -> Result<Vec<Latency>> {
        bring_to_front(self.window)?;
        self.wait_until_idle()?;
        text.chars()
            .map(|c| {
                if unsafe { GetForegroundWindow() } != self.window {
                    return Err(
                        "the Minchu window lost the focus while keys were being typed. \
                        Leave the computer alone until the measurement ends."
                            .into(),
                    );
                }
                let pressed = now()?;
                press(c)?;
                let latency = self.next_frame(pressed, "the frame for a key press")?;
                self.wait_until_idle()?;
                Ok(latency)
            })
            .collect()
    }

    /// Opens the search once all notes are read, types `text`, and returns the latency of each
    /// key.
    pub fn search(&self, text: &str) -> Result<Vec<Latency>> {
        let all = |line| match line {
            Trace::Library(count) if count == self.scratch.others + 1 => Some(()),
            _ => None,
        };
        // Reading thousands of notes for the first time takes a while.
        self.wait_within(Duration::from_secs(60), "that it read all notes", all)?;
        bring_to_front(self.window)?;
        self.wait_until_idle()?;
        press_keys(&[VK_CONTROL, VK_K])?;
        self.wait("that it looked for changed notes", all)?;
        self.type_keys(text)
    }

    /// Closes the window, so that Minchu runs only in the tray.
    pub fn close_to_tray(&self) -> Result<()> {
        unsafe { PostMessageW(Some(self.window), WM_CLOSE, WPARAM(0), LPARAM(0)) }?;
        let deadline = Instant::now() + PATIENCE;
        while unsafe { IsWindowVisible(self.window) }.as_bool() {
            if Instant::now() > deadline {
                return Err("the Minchu window did not close".into());
            }
            thread::sleep(IDLE);
        }
        self.wait_until_idle()
    }

    /// Opens a quick note from the tray by its keys.
    pub fn quick_note(&self) -> Result<Latency> {
        let pressed = now()?;
        press_keys(&[VK_CONTROL, VK_MENU, VK_N])?;
        self.next_frame(pressed, "a quick note. Another app may use Ctrl+Alt+N")
    }

    /// See [`memory`].
    pub fn memory(&self) -> Result<Memory> {
        memory(HANDLE(self.app.as_raw_handle()))
    }

    /// Proves that the measured keys really were typed into the note.
    pub fn check_saved(&self, typed: &str) -> Result<()> {
        let expected = NOTE.len() + typed.len();
        let deadline = Instant::now() + PATIENCE;
        loop {
            let saved = fs::read(self.scratch.note())?.len();
            if saved == expected {
                return Ok(());
            }
            if Instant::now() > deadline {
                return Err(format!(
                    "the note is {saved} bytes long after typing, not the expected {expected}, \
                     so the measured frames were not for the typed keys"
                )
                .into());
            }
            thread::sleep(IDLE);
        }
    }

    fn next_frame(&self, since: i64, awaited: &str) -> Result<Latency> {
        let (presented, composed) = self.wait(awaited, |line| match line {
            // A frame that was already on its way does not show the event.
            Trace::Frame {
                presented,
                composed,
            } if presented > since => Some((presented, composed)),
            _ => None,
        })?;
        Ok(Latency {
            presented: milliseconds(presented - since)?,
            composed: milliseconds(composed - since)?,
        })
    }

    fn wait_until_idle(&self) -> Result<()> {
        let deadline = Instant::now() + PATIENCE;
        while Instant::now() < deadline {
            match self.trace.recv_timeout(IDLE) {
                Ok(_) => {}
                Err(RecvTimeoutError::Timeout) => return Ok(()),
                Err(RecvTimeoutError::Disconnected) => return Err(ended("it was idle")),
            }
        }
        Err(format!("Minchu was still drawing after {PATIENCE:?}, so it is never idle").into())
    }

    fn wait<T>(&self, awaited: &str, wanted: impl FnMut(Trace) -> Option<T>) -> Result<T> {
        self.wait_within(PATIENCE, awaited, wanted)
    }

    fn wait_within<T>(
        &self,
        patience: Duration,
        awaited: &str,
        mut wanted: impl FnMut(Trace) -> Option<T>,
    ) -> Result<T> {
        let deadline = Instant::now() + patience;
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            match self.trace.recv_timeout(left) {
                Ok(line) => {
                    if let Some(found) = wanted(line) {
                        return Ok(found);
                    }
                }
                Err(RecvTimeoutError::Timeout) => {
                    return Err(format!("Minchu did not report {awaited} in {patience:?}").into());
                }
                Err(RecvTimeoutError::Disconnected) => return Err(ended(awaited)),
            }
        }
    }
}

impl Drop for Session<'_> {
    fn drop(&mut self) {
        let _ = self.app.kill();
        let _ = self.app.wait();
    }
}

/// The memory that only one process uses, in MB.
pub struct Memory {
    pub in_ram: f64,
    /// With what Windows moved out of RAM.
    pub all: f64,
}

pub fn memory(process: HANDLE) -> Result<Memory> {
    let mut counters = PROCESS_MEMORY_COUNTERS_EX2::default();
    let size = size_of_val(&counters) as u32;
    unsafe { GetProcessMemoryInfo(process, (&raw mut counters).cast(), size) }?;
    let megabytes = |bytes: usize| bytes as f64 / (1024.0 * 1024.0);
    Ok(Memory {
        in_ram: megabytes(counters.PrivateWorkingSetSize),
        all: megabytes(counters.PrivateUsage),
    })
}

pub fn bring_to_front(window: HWND) -> Result<()> {
    let deadline = Instant::now() + PATIENCE;
    loop {
        let front = unsafe { GetForegroundWindow() };
        if front == window {
            return Ok(());
        }
        if Instant::now() > deadline {
            return Err("the window could not be brought to the front, \
                and without that the keys would go to another program"
                .into());
        }
        unsafe {
            // Windows lets a thread choose the front window only while it shares the input
            // state of the thread that has it now.
            let ours = GetCurrentThreadId();
            let theirs = GetWindowThreadProcessId(front, None);
            let attached = AttachThreadInput(ours, theirs, true);
            let _ = SetForegroundWindow(window);
            if attached.as_bool() {
                let _ = AttachThreadInput(ours, theirs, false);
            }
        }
        thread::sleep(IDLE);
    }
}

fn ended(awaited: &str) -> Box<dyn Error> {
    format!("Minchu ended before it reported {awaited}. If another Minchu is open, close it first.")
        .into()
}

fn read_trace(output: ChildStdout) -> Receiver<Trace> {
    let (sender, trace) = mpsc::channel();
    thread::spawn(move || {
        for line in BufReader::new(output)
            .lines()
            .map_while(std::io::Result::ok)
        {
            if let Some(line) = parse(&line)
                && sender.send(line).is_err()
            {
                return;
            }
        }
    });
    trace
}

fn parse(line: &str) -> Option<Trace> {
    let fields: Vec<_> = line.split(' ').collect();
    match fields[..] {
        ["window", window] => {
            let window: isize = window.parse().ok()?;
            Some(Trace::Window(HWND(window as *mut c_void)))
        }
        ["frame", presented, composed] => Some(Trace::Frame {
            presented: presented.parse().ok()?,
            composed: composed.parse().ok()?,
        }),
        ["ready"] => Some(Trace::Ready),
        ["library", count] => Some(Trace::Library(count.parse().ok()?)),
        _ => None,
    }
}

pub fn press(c: char) -> Result<()> {
    // Letters and the space have the virtual key code of their upper-case ASCII character.
    let key = if c == '\n' {
        VK_RETURN
    } else {
        VIRTUAL_KEY(u16::try_from(c.to_ascii_uppercase())?)
    };
    press_keys(&[key])
}

/// Holds the keys down in this order, then lets go of them.
pub fn press_keys(keys: &[VIRTUAL_KEY]) -> Result<()> {
    let event = |key: &VIRTUAL_KEY, flags| INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: *key,
                wScan: unsafe { MapVirtualKeyW(key.0.into(), MAPVK_VK_TO_VSC) } as u16,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: 0,
            },
        },
    };
    let down = keys.iter().map(|key| event(key, KEYBD_EVENT_FLAGS(0)));
    let up = keys.iter().rev().map(|key| event(key, KEYEVENTF_KEYUP));
    let events: Vec<_> = down.chain(up).collect();
    let sent = unsafe { SendInput(&events, size_of::<INPUT>() as i32) };
    if sent as usize != events.len() {
        return Err("Windows refused the simulated key press".into());
    }
    Ok(())
}

pub fn now() -> Result<i64> {
    let mut ticks = 0;
    unsafe { QueryPerformanceCounter(&mut ticks) }?;
    Ok(ticks)
}

pub fn milliseconds(ticks: i64) -> Result<f64> {
    let mut per_second = 0;
    unsafe { QueryPerformanceFrequency(&mut per_second) }?;
    Ok(ticks as f64 * 1000.0 / per_second as f64)
}
