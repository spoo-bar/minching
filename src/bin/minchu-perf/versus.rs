//! Compares Minchu with Notepad. Notepad cannot report its frames, so both apps are measured
//! from outside in the same way: by looking at the screen until it shows the text.

use crate::screen::Picture;
use crate::session::{
    Result, Scratch, bring_to_front, memory, milliseconds, now, press, press_keys,
};
use crate::stats::{Comparison, median};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};
use std::{env, fs};
use windows::Win32::Foundation::{CloseHandle, HANDLE, HWND, LPARAM, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    BITMAPINFO, BITMAPINFOHEADER, BitBlt, ClientToScreen, CreateCompatibleBitmap,
    CreateCompatibleDC, DIB_RGB_COLORS, DeleteDC, DeleteObject, GetDC, GetDIBits, HBITMAP, HDC,
    HGDIOBJ, ReleaseDC, SRCCOPY, SelectObject,
};
use windows::Win32::System::Threading::{
    OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_TERMINATE,
    QueryFullProcessImageNameW, TerminateProcess,
};
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::Input::KeyboardAndMouse::{VK_CONTROL, VK_DOWN, VK_S, VK_W};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GA_ROOT, GetAncestor, GetClientRect, GetForegroundWindow,
    GetWindowThreadProcessId, IsWindow, IsWindowVisible, PostMessageW, SWP_NOZORDER, SetWindowPos,
    WM_CLOSE, WindowFromPoint,
};
use windows::core::{BOOL, PWSTR};

const PATIENCE: Duration = Duration::from_secs(20);
/// How long the screen stays the same before an app counts as started.
const STARTED: Duration = Duration::from_millis(400);
/// The same between two keys.
const SETTLED: Duration = Duration::from_millis(60);

const LINE: &str = "The garden shelf has bread and tea for winter.\n";
const LINES: usize = 40;
const TYPED: &str = "quick fox";
/// How many lines down the keys are typed, so that both apps show them inside the watched area.
const TYPED_LINE: usize = 8;

#[derive(Clone, Copy, PartialEq)]
enum Contender {
    Minchu,
    Notepad,
}

struct Run {
    launch: f64,
    /// The median of the keys.
    key: f64,
    memory: f64,
    /// How long one look at the screen takes, which is how exact the times are.
    look: f64,
    program: PathBuf,
}

/// Prints how `app` compares with Notepad.
pub fn compare_with_notepad(app: &Path, runs: usize) -> Result<()> {
    let scratch = Scratch::new();
    let notepad = notepad();
    let contenders = [
        (Contender::Minchu, app),
        (Contender::Notepad, notepad.as_path()),
    ];
    // The first launch of each only warms it up.
    let mut measured = [Vec::new(), Vec::new()];
    for round in 0..=runs {
        let mut order = [0, 1];
        if round % 2 == 1 {
            order.reverse();
        }
        for index in order {
            let (contender, program) = contenders[index];
            let run = measure(contender, program, &scratch)
                .map_err(|error| format!("{}: {error}", program.display()))?;
            if round > 0 {
                measured[index].push(run);
            }
        }
    }
    let [minchu, notepad] = &measured;
    print(minchu, notepad);
    Ok(())
}

/// The Notepad that the Start menu opens: the one from the Store if it is there.
fn notepad() -> PathBuf {
    let store = env::var_os("LOCALAPPDATA")
        .map(|dir| PathBuf::from(dir).join("Microsoft\\WindowsApps\\notepad.exe"));
    store
        // It is a special link that Windows can start but not read.
        .filter(|link| fs::symlink_metadata(link).is_ok())
        .unwrap_or_else(|| {
            let windows = env::var_os("SystemRoot").unwrap_or_else(|| "C:\\Windows".into());
            PathBuf::from(windows).join("System32\\notepad.exe")
        })
}

fn print(minchu: &[Run], notepad: &[Run]) {
    let program = &notepad[0].program;
    let kind = if program.iter().any(|part| part == "WindowsApps") {
        "Notepad of Windows 11"
    } else {
        "classic Notepad, not the one of Windows 11"
    };
    println!(
        "Compared with the {kind}: {}\n\n| {:<28} | {:>8} | {:>8} | {:<14} | {:<16} |",
        program.display(),
        "Median",
        "Minchu",
        "Notepad",
        "Minchu has",
        "95% interval",
    );
    println!("|---|---:|---:|---|---|");
    type Value = fn(&Run) -> f64;
    let rows: [(&str, Value); 3] = [
        ("launch to text on screen, ms", |run| run.launch),
        ("key press to screen, ms", |run| run.key),
        ("memory in RAM, MB", |run| run.memory),
    ];
    for (what, value) in rows {
        let minchu: Vec<_> = minchu.iter().map(value).collect();
        let notepad: Vec<_> = notepad.iter().map(value).collect();
        let comparison = Comparison::new(&minchu, &notepad);
        println!(
            "| {what:<28} | {:>8.1} | {:>8.1} | {:<14} | {:<16} |",
            median(&minchu),
            median(&notepad),
            format!("{:.2} x Notepad", comparison.ratio),
            format!("{:.2} to {:.2}", comparison.low, comparison.high),
        );
    }
    let looks: Vec<_> = minchu.iter().chain(notepad).map(|run| run.look).collect();
    println!(
        "\n{} launches of each, both with the same {LINES} lines of text. Below 1.00, Minchu \
         is faster or smaller. Both are timed by looking at the screen every {:.1} ms, so these \
         times are longer than the ones that Minchu reports itself, and a smaller difference \
         than that means little. A slower Minchu does not fail.",
        minchu.len(),
        median(&looks),
    );
}

fn measure(contender: Contender, program: &Path, scratch: &Scratch) -> Result<Run> {
    scratch.reset()?;
    // Notepad would show the formatting of an .md file, which is more work than plain text.
    let name = match contender {
        Contender::Minchu => "Versus.md",
        Contender::Notepad => "Versus.txt",
    };
    let file = scratch.notes().join(name);
    fs::write(&file, LINE.repeat(LINES))?;
    let mut command = Command::new(program);
    if contender == Contender::Minchu {
        command.arg("--state-dir").arg(scratch.state());
        command.arg("--notes-dir").arg(scratch.notes());
    }
    command.arg(&file).stdin(Stdio::null());

    let exe = program.file_name().unwrap_or_default().to_string_lossy();
    let before = visible_windows();
    if contender == Contender::Notepad && before.iter().any(|&window| is_from(window, &exe)) {
        return Err("Notepad is open. Close it first, so that its text stays safe.".into());
    }
    let launched = now()?;
    let child = command.spawn()?;
    let mut opened = Opened {
        child,
        window: HWND::default(),
        process: None,
    };
    let window = wait_for_window(&before, &exe)?;
    opened.window = window;
    let (launch, look) = wait_for_text(window, launched)?;
    opened.process = Some(Process::of(window)?);
    let process = opened.process.as_ref().ok_or("no process")?;
    let memory = memory(process.0)?.in_ram;
    let program = process.program()?;

    let key = median(&type_keys(window)?);
    press_keys(&[VK_CONTROL, VK_S])?;
    // Proves that the measured keys really were typed into the file.
    let expected = file_len_after_typing();
    wait_until("it did not save the typed keys", || {
        fs::metadata(&file).is_ok_and(|file| file.len() == expected)
    })?;
    if contender == Contender::Notepad {
        opened.close_notepad()?;
    }
    Ok(Run {
        launch,
        key,
        memory,
        look,
        program,
    })
}

/// The first window of `exe` that was not there `before`.
fn wait_for_window(before: &[HWND], exe: &str) -> Result<HWND> {
    let deadline = Instant::now() + PATIENCE;
    loop {
        let new = visible_windows()
            .into_iter()
            .find(|window| !before.contains(window) && is_from(*window, exe));
        if let Some(window) = new {
            return Ok(window);
        }
        if Instant::now() > deadline {
            return Err("it did not open a window".into());
        }
        thread::sleep(Duration::from_millis(1));
    }
}

fn file_len_after_typing() -> u64 {
    (LINE.len() * LINES + TYPED.len()) as u64
}

/// The time from `launched` until the text was on the screen, and how long one look took.
fn wait_for_text(window: HWND, launched: i64) -> Result<(f64, f64)> {
    let mut camera = Camera::new();
    let mut looks = Vec::new();
    let mut last: Option<Picture> = None;
    let mut unchanged_since = Instant::now();
    let started = Instant::now();
    loop {
        let picture = camera.take(window)?;
        let look = picture.look();
        looks.push((now()?, look));
        let width = caret_width(window);
        let is_same = last
            .as_ref()
            .is_some_and(|last| last.changed_width(&picture) <= width);
        if !is_same {
            unchanged_since = Instant::now();
        }
        let has_text = look.has_text(picture.pixels.len());
        last = Some(picture);
        if has_text && unchanged_since.elapsed() > STARTED {
            break;
        }
        if started.elapsed() > PATIENCE {
            return Err("it did not show its text and come to rest".into());
        }
    }
    if !is_uncovered(window) {
        return Err("another window covers it".into());
    }
    let done = looks[looks.len() - 1].1;
    // The text has to stay, so an older picture that only looks similar does not count.
    let first = looks
        .iter()
        .rposition(|(_, look)| !look.is_like(&done))
        .map_or(0, |index| index + 1);
    let gap = milliseconds(looks[looks.len() - 1].0 - looks[0].0)? / (looks.len() - 1) as f64;
    Ok((milliseconds(looks[first].0 - launched)?, gap))
}

/// Types into the middle of the window, and returns how long each key took to show.
fn type_keys(window: HWND) -> Result<Vec<f64>> {
    bring_to_front(window)?;
    let scale = scale(window);
    let size = |dips: f64| (dips * scale) as i32;
    unsafe {
        SetWindowPos(
            window,
            None,
            size(40.0),
            size(40.0),
            size(900.0),
            size(650.0),
            SWP_NOZORDER,
        )
    }?;
    let mut camera = Camera::new();
    settle(&mut camera, window)?;
    for _ in 0..TYPED_LINE {
        press_keys(&[VK_DOWN])?;
    }
    TYPED
        .chars()
        .map(|c| {
            let before = settle(&mut camera, window)?;
            if unsafe { GetForegroundWindow() } != window {
                return Err("it lost the focus while keys were being typed. \
                    Leave the computer alone until the measurement ends."
                    .into());
            }
            let pressed = now()?;
            press(c)?;
            let deadline = Instant::now() + PATIENCE;
            while camera.take(window)?.changed_width(&before) <= caret_width(window) {
                if Instant::now() > deadline {
                    return Err(format!("it did not show the key {c:?}").into());
                }
            }
            milliseconds(now()? - pressed)
        })
        .collect()
}

/// Waits until only the caret still blinks.
fn settle(camera: &mut Camera, window: HWND) -> Result<Picture> {
    let deadline = Instant::now() + PATIENCE;
    let mut first = camera.take(window)?;
    let mut since = Instant::now();
    while since.elapsed() < SETTLED {
        let next = camera.take(window)?;
        if next.changed_width(&first) > caret_width(window) {
            first = next;
            since = Instant::now();
        }
        if Instant::now() > deadline {
            return Err("it never stopped drawing".into());
        }
    }
    Ok(first)
}

fn wait_until(problem: &str, is_done: impl Fn() -> bool) -> Result<()> {
    let deadline = Instant::now() + Duration::from_secs(5);
    while !is_done() {
        if Instant::now() > deadline {
            return Err(problem.into());
        }
        thread::sleep(Duration::from_millis(10));
    }
    Ok(())
}

fn scale(window: HWND) -> f64 {
    f64::from(unsafe { GetDpiForWindow(window) }.max(96)) / 96.0
}

/// More columns than a caret has, and fewer than a letter moves it.
fn caret_width(window: HWND) -> usize {
    (4.0 * scale(window)) as usize
}

/// An app that this program started. Dropping it ends the app.
struct Opened {
    child: Child,
    window: HWND,
    /// The process that has the window. Notepad hands over to another one.
    process: Option<Process>,
}

impl Opened {
    /// Closes the file before the window, because Notepad opens the files again that were open
    /// when its window closed.
    fn close_notepad(&self) -> Result<()> {
        let is_closed = || !unsafe { IsWindow(Some(self.window)) }.as_bool();
        press_keys(&[VK_CONTROL, VK_W])?;
        if wait_until("", is_closed).is_ok() {
            return Ok(());
        }
        unsafe { PostMessageW(Some(self.window), WM_CLOSE, WPARAM(0), LPARAM(0)) }?;
        wait_until("it did not close", is_closed)
    }
}

impl Drop for Opened {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        if let Some(process) = &self.process
            && unsafe { IsWindow(Some(self.window)) }.as_bool()
        {
            let _ = unsafe { TerminateProcess(process.0, 1) };
        }
    }
}

struct Process(HANDLE);

impl Process {
    fn of(window: HWND) -> Result<Self> {
        let mut id = 0;
        unsafe { GetWindowThreadProcessId(window, Some(&mut id)) };
        let access = PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_TERMINATE;
        Ok(Self(unsafe { OpenProcess(access, false, id) }?))
    }

    fn program(&self) -> Result<PathBuf> {
        let mut path = [0u16; 1024];
        let mut len = path.len() as u32;
        let target = PWSTR(path.as_mut_ptr());
        unsafe { QueryFullProcessImageNameW(self.0, PROCESS_NAME_WIN32, target, &mut len) }?;
        Ok(String::from_utf16_lossy(&path[..len as usize]).into())
    }
}

impl Drop for Process {
    fn drop(&mut self) {
        let _ = unsafe { CloseHandle(self.0) };
    }
}

/// Whether `exe` is the program that has the window.
fn is_from(window: HWND, exe: &str) -> bool {
    Process::of(window)
        .and_then(|process| process.program())
        .is_ok_and(|program| {
            let name = program.file_name().unwrap_or_default();
            name.to_string_lossy().eq_ignore_ascii_case(exe)
        })
}

fn visible_windows() -> Vec<HWND> {
    unsafe extern "system" fn add(window: HWND, windows: LPARAM) -> BOOL {
        if unsafe { IsWindowVisible(window) }.as_bool() {
            // SAFETY: EnumWindows passes on the pointer below, and returns before it ends.
            unsafe { &mut *(windows.0 as *mut Vec<HWND>) }.push(window);
        }
        true.into()
    }
    let mut windows = Vec::new();
    let _ = unsafe { EnumWindows(Some(add), LPARAM(&raw mut windows as isize)) };
    windows
}

/// The part of the window with text in both apps: no title, tabs, menus or status bar.
fn watched_area(window: HWND) -> Result<RECT> {
    let mut size = RECT::default();
    let mut origin = POINT::default();
    unsafe {
        GetClientRect(window, &mut size)?;
        let _ = ClientToScreen(window, &mut origin);
    }
    Ok(RECT {
        left: origin.x + size.right * 3 / 100,
        top: origin.y + size.bottom * 18 / 100,
        right: origin.x + size.right * 94 / 100,
        bottom: origin.y + size.bottom * 80 / 100,
    })
}

fn is_uncovered(window: HWND) -> bool {
    let Ok(area) = watched_area(window) else {
        return false;
    };
    let points = [
        (area.left, area.top),
        (area.right, area.top),
        (area.left, area.bottom),
        (area.right, area.bottom),
        ((area.left + area.right) / 2, (area.top + area.bottom) / 2),
    ];
    points
        .into_iter()
        .all(|(x, y)| unsafe { GetAncestor(WindowFromPoint(POINT { x, y }), GA_ROOT) == window })
}

/// Takes pictures of the watched area as fast as Windows allows.
struct Camera {
    screen: HDC,
    memory: HDC,
    bitmap: HBITMAP,
    original: HGDIOBJ,
    size: (i32, i32),
}

impl Camera {
    fn new() -> Self {
        unsafe {
            let screen = GetDC(None);
            Self {
                screen,
                memory: CreateCompatibleDC(Some(screen)),
                bitmap: HBITMAP::default(),
                original: HGDIOBJ::default(),
                size: (0, 0),
            }
        }
    }

    fn resize(&mut self, size: (i32, i32)) {
        self.drop_bitmap();
        unsafe {
            self.bitmap = CreateCompatibleBitmap(self.screen, size.0, size.1);
            self.original = SelectObject(self.memory, self.bitmap.into());
        }
        self.size = size;
    }

    fn drop_bitmap(&mut self) {
        if !self.bitmap.is_invalid() {
            unsafe {
                SelectObject(self.memory, self.original);
                let _ = DeleteObject(self.bitmap.into());
            }
        }
    }

    fn take(&mut self, window: HWND) -> Result<Picture> {
        let area = watched_area(window)?;
        // A window that is still opening can be empty.
        let width = (area.right - area.left).max(1);
        let height = (area.bottom - area.top).max(1);
        if self.size != (width, height) {
            self.resize((width, height));
        }
        let mut bgra = vec![0u8; 4 * width as usize * height as usize];
        let mut info = BITMAPINFO::default();
        info.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
        info.bmiHeader.biWidth = width;
        // A negative height means that the first row is the top one.
        info.bmiHeader.biHeight = -height;
        info.bmiHeader.biPlanes = 1;
        info.bmiHeader.biBitCount = 32;
        let rows = unsafe {
            BitBlt(
                self.memory,
                0,
                0,
                width,
                height,
                Some(self.screen),
                area.left,
                area.top,
                SRCCOPY,
            )?;
            GetDIBits(
                self.memory,
                self.bitmap,
                0,
                height as u32,
                Some(bgra.as_mut_ptr().cast()),
                &mut info,
                DIB_RGB_COLORS,
            )
        };
        if rows != height {
            return Err("Windows gave no picture of the screen".into());
        }
        Ok(Picture::from_bgra(width as usize, &bgra))
    }
}

impl Drop for Camera {
    fn drop(&mut self) {
        self.drop_bitmap();
        unsafe {
            let _ = DeleteDC(self.memory);
            ReleaseDC(None, self.screen);
        }
    }
}
