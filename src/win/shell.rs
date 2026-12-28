//! Window messages change small things at once and queue everything that touches the text as a
//! [`Command`]. The main loop runs the commands when no message, text service or borrow is
//! active. That gives edits, dialogs and notifications a place where nothing can re-enter.

use super::app::{
    Action, App, Choice, Control, Folder, Motion, Postbox, TIMER_CHROME, WM_FILE_EVENT,
    WM_FOLDER_CHANGED, WM_LIBRARY,
};
use super::frame;
use super::jump::JumpList;
use super::menu::Menu;
use super::paint::Painter;
use super::spell::WM_SPELLING;
use super::system::{self, Request, Trace};
use super::tray::{Tray, TrayChoice, WM_TRAY};
use super::tsf::TextInput;
use super::view::{Fonts, LINE_HEIGHT};
use crate::autosave::FileEvent;
use crate::document::EditKind;
use crate::settings::{Placement, QuickNoteKeys, Settings};
use crate::shortcut::Shortcut;
use crate::store::{self, OpenNote};
use crate::theme::{Mode, Palette};
use std::cell::{Cell, OnceCell, RefCell};
use std::collections::VecDeque;
use std::io;
use std::path::{Path, PathBuf};
use std::rc::{Rc, Weak};
use std::thread::{self, JoinHandle};
use std::time::SystemTime;
use windows::Foundation::TypedEventHandler;
use windows::UI::ViewManagement::UISettings;
use windows::Win32::Foundation::{E_FAIL, HWND, LPARAM, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::{
    DWMWA_CLOAK, DWMWA_USE_IMMERSIVE_DARK_MODE, DWMWINDOWATTRIBUTE, DwmSetWindowAttribute,
};
use windows::Win32::Graphics::Gdi::{ClientToScreen, ValidateRect};
use windows::Win32::UI::Controls::WM_MOUSELEAVE;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::Shell::NIN_SELECT;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{BOOL, Error, Result};
use windows_canvas::{GpuDevice, Vector2};

const TIMER_DRAG: usize = 2;
const CLIENT: TRACKMOUSEEVENT_FLAGS = TRACKMOUSEEVENT_FLAGS(0);
const WM_COLORS: u32 = WM_APP + 1;
/// The Enter key or the space bar on the tray icon.
const NIN_KEYSELECT: u32 = NIN_SELECT + 1;

enum TextChoice {
    Correct(String),
    Learn,
    Cut,
    Copy,
    Paste,
    SelectAll,
}

pub enum Command {
    Act(Action),
    Cut,
    Copy,
    Paste,
    ChooseFolder,
    ComeForward,
    TakeFileEvents,
    /// The Enter key without Ctrl.
    Enter,
    /// The Tab key without Ctrl or Shift.
    Tab,
    Search,
    /// The Escape key.
    Back,
    /// Follows a row of the search.
    Choose(usize),
    /// In a search, creates a note from the query. In a note, follows the hashtag at the caret.
    CtrlEnter,
    /// Follows the hashtag at a point of the note, if there is one.
    FollowAt(Vector2),
    /// Goes back to the note that was open before.
    Previous,
    /// Opens today's daily note.
    Today,
    /// From a daily note, opens the next one, or the one before.
    Day {
        later: bool,
    },
    FinishStart,
    /// Opens the quick note, or brings it to the front.
    QuickNote,
    /// Shows a window with what was the quick note, if that has a file.
    TakeOver(Option<PathBuf>),
    /// Opens the quick note in a big window.
    OpenFullSize,
    TrayMenu,
    /// Opens the menu of the text at a point of the client area, or at the caret.
    TextMenu(Option<Vector2>),
    /// Does what another start of Minching was for.
    Serve(Request),
    Close,
    /// Ends the app. Without `ask`, also when a note cannot be saved.
    Quit {
        ask: bool,
    },
}

/// What a window is for, and the note it starts with.
pub enum Opens {
    /// The main window, with the note that was asked for or the last one.
    Main,
    QuickNote,
    /// One more window.
    Note(NewWindow),
}

pub struct NewWindow {
    pub note: OpenNote,
    /// It is there to be read, not to go on writing at its end.
    pub at_top: bool,
}

/// The main window and those beside it, in the order they were opened, without the quick note.
#[derive(Default)]
pub struct Windows {
    shells: RefCell<Vec<Weak<Shell>>>,
    /// Windows that the main loop has still to open.
    wanted: RefCell<VecDeque<NewWindow>>,
}

impl Windows {
    pub fn add(&self, shell: &Rc<Shell>) {
        let mut shells = self.shells.borrow_mut();
        shells.retain(|shell| shell.strong_count() > 0);
        shells.push(Rc::downgrade(shell));
    }

    pub fn take_wanted(&self) -> Option<NewWindow> {
        self.wanted.borrow_mut().pop_front()
    }

    fn all(&self) -> Vec<Rc<Shell>> {
        let shells = self.shells.borrow();
        shells.iter().filter_map(Weak::upgrade).collect()
    }

    /// The window on the screen that shows the note at `path`. Two windows with the same note
    /// would save over each other.
    fn showing(&self, path: &Path) -> Option<Rc<Shell>> {
        let mut shells = self.all().into_iter();
        shells.find(|shell| shell.is_visible() && shell.with(|app| app.is_open(path)) == Some(true))
    }

    /// Where to put one more window: a step away from the newest one.
    fn next_placement(&self) -> Option<Placement> {
        let shells = self.all();
        let newest = shells.iter().rev().find(|shell| shell.is_visible())?;
        frame::placement_beside(newest.hwnd)
    }
}

/// What all windows use.
#[derive(Clone)]
pub struct Shared {
    pub windows: Rc<Windows>,
    pub places: Rc<RefCell<Places>>,
    pub graphics: Rc<Graphics>,
    pub messages: Messages,
    pub trace: Option<Trace>,
    pub jump: Rc<JumpList>,
}

/// Messages with numbers that Windows chooses.
#[derive(Clone, Copy)]
pub struct Messages {
    pub activate: u32,
    pub quit: u32,
    pub taskbar: u32,
}

/// The graphics device, made again after it was lost.
pub struct Graphics {
    /// The first one, which another thread makes while the window is set up.
    first: Cell<Option<JoinHandle<Handover>>>,
    device: RefCell<Option<GpuDevice>>,
}

pub struct Handover(Result<GpuDevice>);
// SAFETY: Direct3D devices are free-threaded, and Direct2D's
// single-threaded objects may change threads as long as only one uses them at a time.
unsafe impl Send for Handover {}

impl Graphics {
    pub fn start() -> Self {
        let first = thread::spawn(|| Handover(GpuDevice::new_or_warp()));
        Self {
            first: Cell::new(Some(first)),
            device: RefCell::default(),
        }
    }

    fn get(&self) -> Result<GpuDevice> {
        let mut device = self.device.borrow_mut();
        if let Some(device) = &*device {
            return Ok(device.clone());
        }
        let new = match self.first.take() {
            Some(first) => first.join().map_or(Err(E_FAIL.into()), |first| first.0)?,
            None => GpuDevice::new_or_warp()?,
        };
        *device = Some(new.clone());
        Ok(new)
    }

    fn forget(&self) {
        self.device.replace(None);
    }
}

pub struct Places {
    pub settings_file: PathBuf,
    pub settings: Settings,
    /// From the command line. Wins over the settings.
    pub notes_dir: Option<PathBuf>,
    pub default_notes_dir: PathBuf,
    /// The settings are not in their usual place, so this copy must not change how Windows starts.
    pub is_portable: bool,
    /// From the command line, to do first.
    pub request: Option<Request>,
}

impl Places {
    fn notes_dir(&self) -> PathBuf {
        self.notes_dir
            .as_ref()
            .or(self.settings.notes_dir.as_ref())
            .unwrap_or(&self.default_notes_dir)
            .clone()
    }

    fn folder(&self) -> Folder {
        let path = self.notes_dir();
        let name = if path == self.default_notes_dir {
            "Documents\\Notes".into()
        } else {
            path.display().to_string()
        };
        Folder { path, name }
    }

    fn open_note(&self) -> io::Result<(OpenNote, Folder)> {
        let last = self.settings.last_note.as_deref();
        let note = store::open_last_note(&self.notes_dir(), last)?;
        Ok((note, self.folder()))
    }

    fn may_change_windows(&self) -> bool {
        !self.is_portable && !system::is_packaged()
    }

    /// Changes the settings and keeps them for the next start.
    fn change_settings(&mut self, change: impl FnOnce(&mut Settings)) {
        let before = self.settings.clone();
        change(&mut self.settings);
        if self.settings != before {
            let _ = self.settings.save(&self.settings_file);
        }
    }
}

#[derive(Clone, Copy)]
struct Click {
    time: i32,
    at: POINT,
    count: u32,
}

/// A window with a note in it: the main one, one beside it, or the small one for a quick note.
/// Only the main one looks after the tray and the settings.
pub struct Shell {
    hwnd: HWND,
    is_main: bool,
    is_quick: bool,
    windows: Rc<Windows>,
    /// The main loop must destroy the window.
    is_closed: Cell<bool>,
    /// The main window's quick note, and the other way round.
    other: RefCell<Weak<Shell>>,
    tray: RefCell<Option<Tray>>,
    jump: Rc<JumpList>,
    /// The window has been on the screen, so it is set up.
    was_shown: Cell<bool>,
    /// The first note was opened as a file, so it is there to be read.
    starts_at_top: Cell<bool>,
    /// Everything that comes after the first frame is running.
    is_ready: Cell<bool>,
    has_background: Cell<bool>,
    /// The app that was in front before the quick note.
    returns_to: Cell<HWND>,
    app: RefCell<App>,
    painter: RefCell<Option<Painter>>,
    places: Rc<RefCell<Places>>,
    graphics: Rc<Graphics>,
    text_input: OnceCell<TextInput>,
    commands: RefCell<VecDeque<Command>>,
    /// The main loop is dispatching a message and will look at the queue afterwards.
    dispatching: Cell<bool>,
    /// The area whose leave message is still to come.
    tracked: Cell<Option<TRACKMOUSEEVENT_FLAGS>>,
    pressed: Cell<Option<Control>>,
    last_click: Cell<Option<Click>>,
    high_surrogate: Cell<Option<u16>>,
    /// The window is being put in its place, with a size that already suits that monitor.
    placing: Cell<bool>,
    colors: UISettings,
    mode: Cell<Mode>,
    messages: Messages,
    trace: Option<Trace>,
}

impl Shell {
    pub fn new(hwnd: HWND, opens: Opens, fonts: Fonts, shared: Shared) -> Result<Self> {
        let Shared {
            windows,
            places,
            graphics,
            messages,
            trace,
            jump,
        } = shared;
        let colors = UISettings::new()?;
        let (mode, accent) = system::appearance(&colors)?;
        let palette = Palette::new(mode, &accent);
        let reduced_motion = !colors.AnimationsEnabled().unwrap_or(true);
        let is_main = matches!(opens, Opens::Main);
        let is_quick = matches!(opens, Opens::QuickNote);
        let mut opened_file = None;
        let (note, folder) = if let Opens::Note(NewWindow { note, at_top }) = opens {
            opened_file = at_top.then_some(Ok(()));
            (note, places.borrow().folder())
        } else if is_quick {
            let places = places.borrow();
            (store::quick_note(&places.notes_dir()), places.folder())
        } else {
            let request = places.borrow_mut().request.take();
            let places = places.borrow();
            let dir = places.notes_dir();
            let is_file = matches!(request, Some(Request::File(_)));
            let opened = match request {
                Some(Request::File(file)) => Some(store::open_path(&store::resolve(&dir, &file))),
                Some(Request::Today) => {
                    let today = system::local_date(SystemTime::now());
                    Some(store::open_day(&dir, today, &system::day_title(today)))
                }
                Some(Request::QuickNote) | None => None,
            };
            match opened {
                Some(Ok(note)) => {
                    opened_file = is_file.then_some(Ok(()));
                    (note, places.folder())
                }
                opened => {
                    opened_file = opened.map(|opened| opened.map(drop));
                    let last = places.open_note();
                    last.map_err(|error| Error::new(E_FAIL, error.to_string()))?
                }
            }
        };
        let mut app = App::new(hwnd, is_quick, fonts, palette, reduced_motion, note, folder);
        if let Some(Err(error)) = &opened_file {
            app.set_notice(format!("Not opened: {error}"));
        }
        let shell = Self {
            hwnd,
            is_main,
            is_quick,
            windows,
            is_closed: Cell::new(false),
            other: RefCell::default(),
            tray: RefCell::default(),
            jump,
            was_shown: Cell::new(false),
            starts_at_top: Cell::new(matches!(opened_file, Some(Ok(())))),
            is_ready: Cell::new(false),
            // The other windows open after that has started.
            has_background: Cell::new(!is_main),
            returns_to: Cell::new(HWND::default()),
            app: RefCell::new(app),
            painter: RefCell::default(),
            places,
            graphics,
            text_input: OnceCell::new(),
            commands: RefCell::default(),
            dispatching: Cell::new(false),
            tracked: Cell::new(None),
            pressed: Cell::new(None),
            last_click: Cell::new(None),
            high_surrogate: Cell::new(None),
            placing: Cell::new(false),
            colors,
            mode: Cell::new(mode),
            messages,
            trace,
        };
        shell.apply_mode();
        if let Some(trace) = &shell.trace {
            if is_quick {
                trace.line(format_args!("quick {}", hwnd.0 as usize));
            } else {
                trace.line(format_args!("window {}", hwnd.0 as usize));
            }
            if is_main {
                trace.colors(mode, palette.accent);
            }
        }
        Ok(shell)
    }

    pub fn hwnd(&self) -> HWND {
        self.hwnd
    }
    pub fn is_closed(&self) -> bool {
        self.is_closed.get()
    }
    fn is_visible(&self) -> bool {
        unsafe { IsWindowVisible(self.hwnd) }.as_bool()
    }
    pub fn text_input(&self) -> Option<&TextInput> {
        self.text_input.get()
    }

    /// `None` only if the app is in use further up the stack. The design rules that out, and
    /// if it happens anyway a lost message is better than a crash.
    pub fn with<R>(&self, f: impl FnOnce(&mut App) -> R) -> Option<R> {
        self.app.try_borrow_mut().ok().map(|mut app| f(&mut app))
    }

    /// Runs `command` from the main loop, after the current message.
    pub fn queue(&self, command: Command) {
        self.commands.borrow_mut().push_back(command);
        self.wake();
    }

    /// Makes the main loop look at the queue and the events, even if this message came in while
    /// it was waiting for one.
    pub fn wake(&self) {
        if !self.dispatching.get() {
            let _ = unsafe { PostMessageW(Some(self.hwnd), WM_NULL, WPARAM(0), LPARAM(0)) };
        }
    }

    pub fn dispatch(self: &Rc<Self>, message: &MSG) {
        self.dispatching.set(true);
        let taken = self
            .text_input()
            .is_some_and(|input| input.takes_key(message));
        if !taken {
            unsafe {
                let _ = TranslateMessage(message);
                DispatchMessageW(message);
            }
        }
        loop {
            let next = self.commands.borrow_mut().pop_front();
            match next {
                Some(command) => self.run(command),
                None => break,
            }
        }
        let events = self.with(|app| {
            app.finish_edit();
            std::mem::take(&mut app.events)
        });
        self.dispatching.set(false);
        if let (Some(input), Some(events)) = (self.text_input(), events) {
            input.notify(&events);
        }
    }

    fn run(self: &Rc<Self>, command: Command) {
        let needs_main_window = matches!(
            command,
            Command::Search
                | Command::CtrlEnter
                | Command::FollowAt(_)
                | Command::Previous
                | Command::Today
                | Command::Day { .. }
        );
        if self.is_quick && needs_main_window {
            return;
        }
        match command {
            Command::Act(action) => self.act(action),
            Command::Copy => {
                self.copy_selection();
            }
            Command::Cut => {
                if self.copy_selection() {
                    self.act(Action::Insert(String::new(), EditKind::Discrete));
                }
            }
            Command::Paste => {
                if let Some(text) = system::paste_text(self.hwnd) {
                    self.act(Action::Insert(text, EditKind::Discrete));
                }
            }
            Command::ChooseFolder => self.choose_folder(),
            Command::ComeForward => self.come_forward(),
            Command::TakeFileEvents => self.take_file_events(),
            Command::Enter => match self.with(|app| (app.searching(), app.choose(None))) {
                Some((true, choice)) => self.follow(choice),
                _ => self.act(Action::Insert("\n".into(), EditKind::Discrete)),
            },
            Command::Tab => {
                self.end_composition();
                let done = self.with(|app| app.searching() || app.accept_suggestion());
                if done == Some(false) {
                    self.act(Action::Insert("\t".into(), EditKind::Typing));
                }
            }
            Command::Search => {
                self.end_composition();
                self.with(App::open_search);
            }
            Command::Back if self.is_quick => self.finish_quick_note(false),
            Command::OpenFullSize if self.is_quick => self.finish_quick_note(true),
            Command::OpenFullSize => {}
            Command::QuickNote => {
                if let Some(quick) = self.other() {
                    quick.show_quick_note();
                }
            }
            Command::TakeOver(Some(path)) => self.open_beside(Choice::TakeOver(path)),
            Command::TakeOver(None) => self.come_forward(),
            Command::TrayMenu => self.ask_tray(),
            Command::TextMenu(at) => self.ask_text(at),
            Command::Serve(Request::QuickNote) => self.queue(Command::QuickNote),
            Command::Serve(Request::Today) => self.open_beside(Choice::Today),
            Command::Serve(Request::File(path)) => {
                let path = store::resolve(&self.places.borrow().notes_dir(), &path);
                self.open_beside(Choice::Open(path));
            }
            Command::Quit { ask } => self.quit(ask),
            Command::Back => {
                self.end_composition();
                self.with(|app| {
                    app.dismiss_suggestions();
                    app.close_search();
                });
            }
            Command::Choose(row) => self.follow(self.with(|app| app.choose(Some(row))).flatten()),
            Command::CtrlEnter => {
                let choice = self.with(|app| {
                    if app.searching() {
                        app.choose_new()
                    } else {
                        app.choose_at(app.selection().head)
                    }
                });
                self.follow(choice.flatten());
            }
            Command::FollowAt(point) => {
                let choice = self.with(|app| {
                    let hit = app.hit(point);
                    hit.inside.then(|| app.choose_at(hit.chars.start)).flatten()
                });
                match choice.flatten() {
                    Some(choice) => self.follow(Some(choice)),
                    None => self.act(Action::Press {
                        at: point,
                        clicks: 1,
                        extend: false,
                    }),
                }
            }
            Command::Today => self.follow(Some(Choice::Today)),
            Command::Day { later } => {
                self.follow(self.with(|app| app.choose_day(later)).flatten());
            }
            Command::Previous => self.follow(Some(Choice::Previous)),
            Command::FinishStart => self.finish_start(),
            Command::Close => self.close(),
        }
    }

    fn end_composition(&self) {
        if let Some(input) = self.text_input() {
            input.end_composition();
        }
    }

    /// Shows a note that was asked for outside this window. While this window is on the screen it
    /// keeps its own note, and the other one gets a new window.
    fn open_beside(&self, choice: Choice) {
        let dir = self.places.borrow().notes_dir();
        let today = system::local_date(SystemTime::now());
        let path = match &choice {
            Choice::Open(path) | Choice::TakeOver(path) => path.clone(),
            _ => dir.join(format!("{}.md", today.file_stem())),
        };
        if let Some(shell) = self.windows.showing(&path) {
            shell.come_forward();
            shell.with(App::close_search);
            return;
        }
        if !self.is_visible() {
            self.come_forward();
            let is_open = self.with(|app| app.is_open(&path)) == Some(true);
            return self.follow(Some(if is_open { Choice::Stay } else { choice }));
        }
        let at_top = matches!(choice, Choice::Open(_));
        let opened = match choice {
            Choice::Today => store::open_day(&dir, today, &system::day_title(today)),
            _ => store::open_path(&path),
        };
        match opened {
            Ok(note) => {
                let mut wanted = self.windows.wanted.borrow_mut();
                wanted.push_back(NewWindow { note, at_top });
            }
            Err(error) => self.report_not_opened(&error.to_string()),
        }
    }

    /// Says in this window why another one did not open.
    pub fn report_not_opened(&self, reason: &str) {
        self.come_forward();
        self.with(|app| app.set_notice(format!("Not opened: {reason}")));
    }

    /// Shows the window of this note instead, if it is not this one. `false` without one.
    fn switch_to(&self, path: &Path) -> bool {
        let shell = self.windows.showing(path);
        let Some(shell) = shell.filter(|shell| shell.hwnd != self.hwnd) else {
            return false;
        };
        self.with(App::close_search);
        shell.come_forward();
        true
    }

    fn follow(&self, choice: Option<Choice>) {
        let Some(choice) = choice else { return };
        self.end_composition();
        let dir = self.places.borrow().notes_dir();
        let today = system::local_date(SystemTime::now());
        let today_path = dir.join(format!("{}.md", today.file_stem()));
        match &choice {
            Choice::Stay => {
                self.with(App::close_search);
                return;
            }
            Choice::Tag(tag) => {
                self.with(|app| app.search_tag(tag));
                return;
            }
            Choice::Today if self.with(|app| app.is_open(&today_path)) == Some(true) => {
                self.with(App::close_search);
                return;
            }
            Choice::Today if self.switch_to(&today_path) => return,
            Choice::Open(path) if self.switch_to(path) => return,
            _ => {}
        }
        // The note stays open if it cannot be saved, and the footer then says why.
        let saved = self.with(|app| app.flush().is_ok());
        self.take_file_events();
        if saved != Some(true) {
            return;
        }
        let mut deleted = None;
        let is_back = matches!(choice, Choice::Previous);
        let left = self.with(|app| app.note_path()).flatten();
        let (opened, stays_at_end) = match choice {
            Choice::Delete => {
                // After the save above, so that the Recycle Bin gets the latest text.
                let Some(Some(path)) = self.with(|app| app.note_path()) else {
                    return;
                };
                if let Err(error) = system::recycle(self.hwnd, &path) {
                    self.with(|app| app.set_notice(format!("Not deleted: {}", error.message())));
                    return;
                }
                if !self.is_main {
                    return self.close();
                }
                deleted = Some(path);
                let last = store::open_last_note(&dir, None).map(|note| {
                    // Another window has that one, so this one gets an empty note.
                    match self.windows.showing(&note.path) {
                        Some(_) => store::quick_note(&dir),
                        None => note,
                    }
                });
                (last, false)
            }
            Choice::Create(title) => (store::create(&dir, &title), true),
            Choice::Open(path) => (store::open_path(&path), false),
            Choice::TakeOver(path) => (store::open_path(&path), true),
            // The caret goes to the end, where the day goes on.
            Choice::Today => {
                let title = system::day_title(today);
                (store::open_day(&dir, today, &title), true)
            }
            Choice::Previous => {
                // Another program may have moved or deleted some of them.
                let mut previous = std::iter::from_fn(|| self.with(App::take_previous).flatten());
                let Some(note) = previous.find_map(|path| store::open_path(&path).ok()) else {
                    return;
                };
                if self.switch_to(&note.path) {
                    return;
                }
                (Ok(note), false)
            }
            Choice::CreateTagged(tag) => (store::create_tagged(&dir, &tag), true),
            Choice::Stay | Choice::Tag(_) => return,
        };
        // Another window may have chosen another folder.
        let folder = self.places.borrow().folder();
        self.with(|app| match opened {
            Ok(note) => {
                let selection = app.open_note(&note, folder);
                if is_back {
                    app.go_back_to(selection.unwrap_or_default());
                } else if !stays_at_end {
                    app.go_to_start();
                }
                match (&deleted, left) {
                    (Some(path), _) => app.forget(path),
                    (None, Some(left)) if !is_back => app.add_previous(left),
                    _ => {}
                }
            }
            Err(error) => app.set_notice(format!("Not opened: {error}")),
        });
        self.remember_note();
    }

    fn act(&self, action: Action) {
        self.end_composition();
        self.with(|app| app.act(action));
    }

    fn take_file_events(&self) {
        while let Some(Some(event)) = self.with(|app| app.next_file_event()) {
            // A new text would pull the old one out from under an unfinished word. Ending the
            // word can count as typing, and then the window keeps its text.
            if let (FileEvent::Changed(_), Some(input)) = (&event, self.text_input()) {
                input.end_composition();
            }
            self.with(|app| app.on_file_event(event));
        }
        self.remember_note();
    }

    /// The next launch opens the same note.
    fn remember_note(&self) {
        if !self.is_main {
            return;
        }
        let (Some(Some(name)), Ok(mut places)) = (
            self.with(|app| app.note_name()),
            self.places.try_borrow_mut(),
        ) else {
            return;
        };
        places.change_settings(|settings| settings.last_note = Some(name));
    }

    fn copy_selection(&self) -> bool {
        let selected = self.with(|app| {
            let range = app.selection().range();
            (!range.is_empty()).then(|| String::from(app.text().slice(range)))
        });
        match selected {
            Some(Some(text)) => system::copy_text(self.hwnd, &text).is_ok(),
            _ => false,
        }
    }

    fn choose_folder(&self) {
        let Some(folder) = system::pick_folder(self.hwnd) else {
            return;
        };
        let Ok(mut places) = self.places.try_borrow_mut() else {
            return;
        };
        let previous = (places.notes_dir.take(), places.settings.clone());
        places.settings.notes_dir = Some(folder);
        places.settings.last_note = None;
        let (note, folder) = match places.open_note() {
            Ok(opened) => opened,
            Err(error) => {
                (places.notes_dir, places.settings) = previous;
                self.with(|app| app.set_notice(format!("Not opened: {error}")));
                return;
            }
        };
        let remembered = places.settings.save(&places.settings_file);
        self.with(|app| {
            app.open_note(&note, folder);
            if let Err(error) = remembered {
                app.set_notice(format!("The folder will not be remembered: {error}"));
            }
        });
    }

    fn finish_start(self: &Rc<Self>) {
        // Without TSF, typing still works through WM_CHAR.
        if let Ok(input) = TextInput::activate(self) {
            let _ = self.text_input.set(input);
        }
        self.with(App::keep_watch);
        if self.has_background.get() {
            self.with(App::read_library);
        }
        let window = Postbox(self.hwnd);
        let _ = self
            .colors
            .ColorValuesChanged(&TypedEventHandler::new(move |_, _| {
                window.post(WM_COLORS);
                Ok(())
            }));
        self.is_ready.set(true);
        self.with(App::check_spelling);
    }

    pub fn is_ready(&self) -> bool {
        self.is_ready.get()
    }

    fn other(&self) -> Option<Rc<Self>> {
        self.other.borrow().upgrade()
    }

    /// Sets up the tray and the keys for a quick note, once the main window needs nothing more.
    pub fn start_background(self: &Rc<Self>, quick: Option<&Rc<Self>>) {
        if let Some(quick) = quick {
            self.other.replace(Rc::downgrade(quick));
            quick.other.replace(Rc::downgrade(self));
            quick.finish_start();
            // Drawing for the first time takes longest, so that is done before the keys are
            // pressed.
            quick.place_quick_note(HWND::default());
            let _ = quick.render();
        }
        self.tray.replace(Tray::new(self.hwnd));
        let Ok(mut places) = self.places.try_borrow_mut() else {
            return;
        };
        if places.may_change_windows() {
            let _ = system::register_markdown();
            places.change_settings(|settings| {
                settings.start_with_windows.get_or_insert(true);
            });
            if places.settings.start_with_windows == Some(true) {
                // Again at every start, because the exe may have moved.
                let _ = system::start_with_windows(true);
            }
        }
        let keys = places.settings.quick_note.0;
        drop(places);
        self.use_keys(keys);
        if let Some(trace) = &self.trace {
            trace.line(format_args!("ready"));
        }
        self.has_background.set(true);
        // In the tray, nothing needs the other notes before the window opens.
        if self.is_ready.get() {
            self.with(App::read_library);
        }
    }

    /// Opens a quick note with these keys from now on.
    fn use_keys(&self, keys: Option<Shortcut>) {
        const ID: i32 = 1;
        let _ = unsafe { UnregisterHotKey(Some(self.hwnd), ID) };
        let Some(keys) = keys else { return };
        let held = [
            (keys.ctrl, MOD_CONTROL),
            (keys.alt, MOD_ALT),
            (keys.shift, MOD_SHIFT),
            (keys.win, MOD_WIN),
        ];
        let held = held
            .into_iter()
            .filter(|(is_held, _)| *is_held)
            .fold(MOD_NOREPEAT, |all, (_, key)| all | key);
        if unsafe { RegisterHotKey(Some(self.hwnd), ID, held, keys.key.into()) }.is_err() {
            let notice = format!(
                "Another app uses {}. Right-click the Minching icon beside the clock to choose \
                 other keys.",
                keys.label()
            );
            self.with(|app| app.set_notice(notice));
        }
    }

    fn ask_text(&self, at: Option<Vector2>) {
        self.end_composition();
        let word = self.with(|app| app.open_menu(at)).flatten();
        let mut suggestions = Vec::new();
        if let Some((_, word)) = &word {
            suggestions = self
                .with(|app| app.suggest_spelling(word))
                .unwrap_or_default();
        }
        let Ok(mut menu) = Menu::new() else { return };
        if word.is_some() {
            if suggestions.is_empty() {
                menu.add("No suggestions", None, false);
            }
            for suggestion in suggestions {
                menu.add(
                    &suggestion,
                    Some(TextChoice::Correct(suggestion.clone())),
                    false,
                );
            }
            menu.separate();
            menu.add("Add to dictionary", Some(TextChoice::Learn), false);
            menu.separate();
        }
        let selected = self.with(|app| !app.selection().range().is_empty()) == Some(true);
        let choice = |choice: TextChoice| selected.then_some(choice);
        menu.add("Cut\tCtrl+X", choice(TextChoice::Cut), false);
        menu.add("Copy\tCtrl+C", choice(TextChoice::Copy), false);
        menu.add("Paste\tCtrl+V", Some(TextChoice::Paste), false);
        menu.separate();
        menu.add("Select all\tCtrl+A", Some(TextChoice::SelectAll), false);

        let at = at.or_else(|| {
            let caret = self.with(App::caret_rect).flatten()?;
            Some(Vector2 {
                x: caret.left,
                y: caret.bottom,
            })
        });
        let at = at.unwrap_or(Vector2 { x: 0.0, y: 0.0 });
        let scale = frame::scale(self.hwnd);
        let mut point = POINT {
            x: (at.x * scale) as i32,
            y: (at.y * scale) as i32,
        };
        let _ = unsafe { ClientToScreen(self.hwnd, &mut point) };
        // The menu runs a message loop of its own, so nothing may be borrowed meanwhile.
        match (menu.ask(self.hwnd, point), word) {
            (Some(TextChoice::Correct(by)), Some((range, word))) => {
                self.with(|app| app.correct(range, &word, &by));
            }
            (Some(TextChoice::Learn), Some((_, word))) => {
                self.with(|app| app.learn_word(&word));
            }
            (Some(TextChoice::Cut), _) => self.queue(Command::Cut),
            (Some(TextChoice::Copy), _) => self.queue(Command::Copy),
            (Some(TextChoice::Paste), _) => self.queue(Command::Paste),
            (Some(TextChoice::SelectAll), _) => self.queue(Command::Act(Action::SelectAll)),
            _ => {}
        }
    }

    fn ask_tray(&self) {
        let (keys, starts) = {
            let places = self.places.borrow();
            let starts = places.settings.start_with_windows == Some(true);
            let starts = places.may_change_windows().then_some(starts);
            (places.settings.quick_note.0, starts)
        };
        // The menu runs a message loop of its own, so nothing may be borrowed meanwhile.
        let Some(tray) = self.tray.take() else { return };
        let choice = tray.ask(keys, starts);
        self.tray.replace(Some(tray));
        match choice {
            Some(TrayChoice::Open) => self.queue(Command::ComeForward),
            Some(TrayChoice::QuickNote) => self.queue(Command::QuickNote),
            Some(TrayChoice::Keys(keys)) => {
                let mut places = self.places.borrow_mut();
                places.change_settings(|settings| settings.quick_note = QuickNoteKeys(keys));
                drop(places);
                self.use_keys(keys);
            }
            Some(TrayChoice::StartWithWindows(start)) => {
                if system::start_with_windows(start).is_ok() {
                    let mut places = self.places.borrow_mut();
                    places.change_settings(|settings| settings.start_with_windows = Some(start));
                }
            }
            Some(TrayChoice::Quit) => self.queue(Command::Quit { ask: true }),
            None => {}
        }
    }

    /// Shows the window, wherever it is.
    pub fn come_forward(&self) {
        if !self.was_shown.get() {
            // Minching started without a window, maybe long ago.
            let opened = self.places.borrow().open_note();
            if let Ok((note, folder)) = opened {
                self.with(|app| app.open_note(&note, folder));
            }
            let _ = self.show();
        } else if !self.is_visible() {
            self.appear();
        }
        unsafe {
            if IsIconic(self.hwnd).as_bool() {
                let _ = ShowWindow(self.hwnd, SW_RESTORE);
            }
            let _ = SetForegroundWindow(self.hwnd);
        }
    }

    /// Shows a hidden window with a frame that is already drawn, in front of all others.
    ///
    /// Windows takes about 13 ms to give a window the focus, so the window is on the screen before
    /// that. Until it is in front, only a topmost window is sure to be above the others.
    fn appear(&self) {
        self.cloak(true);
        self.move_to(HWND_TOPMOST, SWP_SHOWWINDOW);
        // Its first frame has a caret, although the focus is still to come.
        self.with(|app| app.focused = true);
        let drawn = self.render();
        self.cloak(false);
        if drawn.is_ok()
            && let Some(trace) = &self.trace
        {
            trace.frame();
        }
        let _ = unsafe { SetForegroundWindow(self.hwnd) };
        self.move_to(HWND_NOTOPMOST, SET_WINDOW_POS_FLAGS(0));
        // Without the focus after all, there must be no caret.
        let focused = unsafe { GetFocus() } == self.hwnd;
        self.with(|app| {
            if app.focused != focused {
                app.focused = focused;
                app.redraw();
            }
        });
    }

    /// Changes only what is in front of the window, and what `flags` say.
    fn move_to(&self, place: HWND, flags: SET_WINDOW_POS_FLAGS) {
        let flags = flags | SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE;
        let _ = unsafe { SetWindowPos(self.hwnd, Some(place), 0, 0, 0, 0, flags) };
    }

    fn show_quick_note(&self) {
        if self.is_visible() {
            let _ = unsafe { SetForegroundWindow(self.hwnd) };
            return;
        }
        let front = unsafe { GetForegroundWindow() };
        self.returns_to.set(front);
        let dir = self.places.borrow().notes_dir();
        if self.with(|app| app.is_in(&dir)) != Some(true) {
            self.start_quick_note();
        }
        self.place_quick_note(front);
        self.appear();
        self.wake();
    }

    fn place_quick_note(&self, beside: HWND) {
        self.placing.set(true);
        let _ = frame::place_quick(self.hwnd, beside);
        self.placing.set(false);
    }

    /// Starts with an empty note, in the folder that is used now.
    fn start_quick_note(&self) {
        let places = self.places.borrow();
        let (note, folder) = (store::quick_note(&places.notes_dir()), places.folder());
        drop(places);
        self.with(|app| app.open_note(&note, folder));
    }

    /// Saves the quick note and hides its window, or keeps that open if the note cannot be saved.
    fn finish_quick_note(&self, open_full_size: bool) {
        self.end_composition();
        let saved = self.with(|app| app.flush().is_ok());
        self.take_file_events();
        if saved != Some(true) {
            return;
        }
        let path = self.with(|app| app.note_path()).flatten();
        self.start_quick_note();
        if let Some(path) = &path {
            self.with(|app| app.forget(path));
        }
        if open_full_size && let Some(main) = self.other() {
            main.queue(Command::TakeOver(path));
        } else {
            let _ = unsafe { SetForegroundWindow(self.returns_to.get()) };
        }
        let _ = unsafe { ShowWindow(self.hwnd, SW_HIDE) };
    }

    /// Saves everything. `false` if that failed and the user wants to stay.
    fn save_all(&self, ask: bool) -> bool {
        self.end_composition();
        if let Some(Err(error)) = self.with(|app| app.flush())
            && ask
            && !system::confirm_close(self.hwnd, &error.to_string())
        {
            return false;
        }
        self.take_file_events();
        if self.is_main && self.was_shown.get() {
            self.save_placement();
        }
        true
    }

    /// Closes the window. After the main one, Minching goes on running in the tray.
    fn close(&self) {
        if self.is_quick {
            return self.finish_quick_note(false);
        }
        if !self.save_all(true) {
            return;
        }
        if !self.is_main {
            return self.is_closed.set(true);
        }
        if self.tray.borrow().is_none() {
            // Without an icon there would be no way to quit.
            return self.quit(true);
        }
        let _ = unsafe { ShowWindow(self.hwnd, SW_HIDE) };
        // It takes memory, and drawing makes a new one.
        self.painter.replace(None);
        self.tell_about_tray();
    }

    /// Says once that closing the window does not quit.
    fn tell_about_tray(&self) {
        let mut places = self.places.borrow_mut();
        if places.settings.knows_tray || places.is_portable {
            return;
        }
        places.change_settings(|settings| settings.knows_tray = true);
        let text = match places.settings.quick_note.0 {
            Some(keys) => format!(
                "{} opens a quick note from any app. To quit, right-click this icon.",
                keys.label()
            ),
            None => "To quit, right-click this icon.".into(),
        };
        if let Some(tray) = &*self.tray.borrow() {
            tray.tell("Minching is still running", &text);
        }
    }

    fn quit(&self, ask: bool) {
        let windows = self.windows.all().into_iter().chain(self.other());
        let mut others = windows.filter(|shell| shell.hwnd != self.hwnd);
        if others.all(|shell| shell.save_all(ask)) && self.save_all(ask) {
            let _ = unsafe { DestroyWindow(self.hwnd) };
        }
    }

    fn save_placement(&self) {
        let Ok(mut places) = self.places.try_borrow_mut() else {
            return;
        };
        let placement = frame::placement(self.hwnd);
        places.change_settings(|settings| settings.placement = placement);
    }

    fn apply_mode(&self) {
        let dark = self.mode.get() == Mode::Dark;
        self.set_frame_attribute(DWMWA_USE_IMMERSIVE_DARK_MODE, dark);
    }

    fn colors_changed(&self) {
        let Ok((mode, accent)) = system::appearance(&self.colors) else {
            return;
        };
        let palette = Palette::new(mode, &accent);
        let changed = self.with(|app| std::mem::replace(&mut app.palette, palette) != palette);
        if changed != Some(true) {
            return;
        }
        self.mode.set(mode);
        self.apply_mode();
        self.with(|app| app.redraw());
        if let Some(trace) = self.trace.as_ref().filter(|_| self.is_main) {
            trace.colors(mode, palette.accent);
        }
    }

    /// Shows the window for the first time, with its first frame already drawn.
    pub fn show(&self) -> Result<()> {
        self.was_shown.set(true);
        let placement = if self.is_main {
            self.places.borrow().settings.placement
        } else {
            self.windows.next_placement()
        };
        // A cloaked window is shown as far as focus and size go, but not on the screen. That
        // avoids a flash of an empty window.
        self.cloak(true);
        self.placing.set(true);
        frame::show(self.hwnd, placement)?;
        self.placing.set(false);
        self.with(if self.starts_at_top.get() {
            App::go_to_start
        } else {
            App::go_to_end
        });
        self.render()?;
        self.cloak(false);
        if let Some(trace) = &self.trace {
            trace.frame();
        }
        self.queue(Command::FinishStart);
        Ok(())
    }

    fn cloak(&self, hidden: bool) {
        self.set_frame_attribute(DWMWA_CLOAK, hidden);
    }

    fn set_frame_attribute(&self, attribute: DWMWINDOWATTRIBUTE, on: bool) {
        let on = BOOL::from(on);
        let size = size_of::<BOOL>() as u32;
        let _ =
            unsafe { DwmSetWindowAttribute(self.hwnd, attribute, (&raw const on).cast(), size) };
    }

    /// Draws one frame and shows it. Rebuilds the painter once if the graphics device is lost.
    pub fn render(&self) -> Result<()> {
        let _ = unsafe { ValidateRect(Some(self.hwnd), None) };
        let Ok(mut painter) = self.painter.try_borrow_mut() else {
            return Ok(());
        };
        let mut result = Ok(());
        for _ in 0..2 {
            if painter.is_none() {
                match Painter::new(&self.graphics.get()?, self.hwnd) {
                    Ok(new) => *painter = Some(new),
                    Err(error) => {
                        result = Err(error);
                        self.graphics.forget();
                        continue;
                    }
                }
            }
            let drawn = match &mut *painter {
                Some(painter) => self.with(|app| painter.draw(app)),
                None => None,
            };
            match drawn {
                Some(Ok(true)) | None => return Ok(()),
                Some(Ok(false)) => {}
                Some(Err(error)) => result = Err(error),
            }
            *painter = None;
            self.graphics.forget();
        }
        result
    }

    fn paint(&self) {
        if unsafe { IsIconic(self.hwnd) }.as_bool() {
            let _ = unsafe { ValidateRect(Some(self.hwnd), None) };
            return;
        }
        // Whatever comes next, a resize or a key, draws again.
        if self.render().is_ok()
            && let Some(trace) = &self.trace
        {
            trace.frame();
        }
        self.with(|app| {
            app.schedule_chrome();
            // After the frame, which must not wait for this.
            if self.is_ready.get() {
                app.check_spelling();
            }
        });
    }

    fn resized(&self) {
        if unsafe { IsIconic(self.hwnd) }.as_bool() {
            return;
        }
        if let Ok(mut painter) = self.painter.try_borrow_mut() {
            // Without a painter, render() builds one that fits.
            *painter = painter
                .take()
                .and_then(|painter| painter.resized(self.hwnd).ok());
        }
        let (width, height) = frame::client_size(self.hwnd);
        let scale = frame::scale(self.hwnd);
        let size = Vector2 {
            x: width as f32 / scale,
            y: height as f32 / scale,
        };
        self.with(|app| {
            app.resize(size, scale, unsafe { IsZoomed(self.hwnd) }.as_bool());
        });
    }

    /// Asks for one message when the mouse leaves an area: the client area, or with
    /// `TME_NONCLIENT` the frame.
    fn track_leave(&self, area: TRACKMOUSEEVENT_FLAGS) {
        if self.tracked.replace(Some(area)) == Some(area) {
            return;
        }
        let mut track = TRACKMOUSEEVENT {
            cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
            dwFlags: TME_LEAVE | area,
            hwndTrack: self.hwnd,
            dwHoverTime: 0,
        };
        let _ = unsafe { TrackMouseEvent(&mut track) };
    }

    fn on_leave(&self, area: TRACKMOUSEEVENT_FLAGS) {
        // The mouse may already be in the other area, and then that one decides.
        if self.tracked.get() == Some(area) {
            self.tracked.set(None);
            self.with(|app| app.hover(None));
        }
    }

    /// The window procedure. `None` leaves the message to Windows.
    pub fn on_message(&self, message: u32, wparam: WPARAM, lparam: LPARAM) -> Option<isize> {
        let hwnd = self.hwnd;
        match message {
            WM_NCHITTEST => return Some(frame::hit_test(hwnd, !self.is_quick, wparam, lparam)),
            WM_GETMINMAXINFO => frame::limit_size(hwnd, lparam),
            WM_ERASEBKGND => return Some(1),
            WM_PAINT => self.paint(),
            WM_SIZE => self.resized(),
            WM_MOVE => {
                self.with(|app| app.events.layout = true);
                return None;
            }
            WM_DPICHANGED => self.dpi_changed(lparam),
            WM_SETFOCUS | WM_KILLFOCUS => {
                self.high_surrogate.set(None);
                self.with(|app| {
                    app.focused = message == WM_SETFOCUS;
                    if app.focused {
                        // For folders where Windows reports no changes, such as some network
                        // drives.
                        app.look();
                    }
                    app.redraw();
                });
                // This message is sent, not posted, so the main loop does not notice it.
                self.wake();
                return None;
            }

            WM_KEYDOWN => {
                self.queue(key_command(wparam)?);
            }
            WM_CHAR => self.on_char(wparam.0 as u16),
            // Alt with another key. Ctrl with Alt is AltGr, which types characters.
            WM_SYSKEYDOWN if !is_down(VK_CONTROL) => match VIRTUAL_KEY(wparam.0 as u16) {
                VK_LEFT => self.queue(Command::Previous),
                VK_UP => self.queue(Command::Day { later: false }),
                VK_DOWN => self.queue(Command::Day { later: true }),
                _ => return None,
            },
            // Alt on its own opens a menu, which this window does not have. Windows would still
            // wait for a menu key and swallow the next one.
            WM_SYSCOMMAND if wparam.0 as u32 & 0xFFF0 == SC_KEYMENU && lparam.0 == 0 => {}

            WM_SETCURSOR if lparam.0 as u16 == HTCLIENT as u16 => {
                self.with(|app| app.set_pointer());
                return Some(1);
            }
            WM_MOUSEMOVE => self.on_mouse_move(lparam),
            WM_LBUTTONDOWN => self.on_press(lparam),
            WM_LBUTTONUP => self.on_release(lparam),
            WM_CAPTURECHANGED => self.end_drag(),
            WM_MOUSEWHEEL => self.on_wheel(wparam),
            WM_MOUSELEAVE => self.on_leave(CLIENT),
            WM_NCMOUSELEAVE => self.on_leave(TME_NONCLIENT),
            WM_NCMOUSEMOVE => {
                self.track_leave(TME_NONCLIENT);
                let button = frame::button_for(wparam);
                self.with(|app| {
                    if app.mouse_moved(frame::point(lparam)) {
                        app.hover(button);
                    }
                });
                button?;
            }
            // Windows would draw its own old buttons if it saw these.
            WM_NCLBUTTONDOWN | WM_NCLBUTTONDBLCLK => {
                let button = frame::button_for(wparam)?;
                self.pressed.set(Some(button));
            }
            WM_NCLBUTTONUP => {
                let button = frame::button_for(wparam)?;
                if self.pressed.take() == Some(button) {
                    self.press_button(button);
                }
            }

            WM_TIMER => self.on_timer(wparam.0),
            WM_FILE_EVENT => self.queue(Command::TakeFileEvents),
            WM_FOLDER_CHANGED => {
                self.with(|app| app.folder_changed());
            }
            WM_LIBRARY => {
                let count = self.with(App::take_library).flatten();
                if let (Some(count), Some(trace)) = (count, &self.trace) {
                    trace.line(format_args!("library {count}"));
                }
                if self.is_main
                    && let Some(notes) = self.with(|app| app.recent_notes()).flatten()
                {
                    self.jump.show(notes);
                }
            }
            WM_SPELLING => {
                let words = self.with(App::take_spelling).flatten();
                if let (Some(words), Some(trace)) = (words, &self.trace) {
                    trace.line(format_args!("misspelled {}", words.join("|")));
                }
            }
            // By key, the point is -1.
            WM_CONTEXTMENU if lparam.0 == -1 => self.queue(Command::TextMenu(None)),
            WM_CONTEXTMENU => {
                let at = frame::to_client_dips(hwnd, frame::point(lparam));
                if at.y < 0.0 || self.with(|app| app.is_control(at)) == Some(true) {
                    return None;
                }
                self.queue(Command::TextMenu(Some(at)));
            }
            WM_COLORS => self.colors_changed(),
            WM_SETTINGCHANGE => {
                self.colors_changed();
                return None;
            }

            WM_COPYDATA => {
                let request = system::received_request(lparam)?;
                self.queue(Command::Serve(request));
                return Some(1);
            }
            WM_HOTKEY => self.queue(Command::QuickNote),
            WM_TRAY => match lparam.0 as u32 & 0xFFFF {
                WM_CONTEXTMENU => self.queue(Command::TrayMenu),
                // By mouse, or by key.
                NIN_SELECT | NIN_KEYSELECT => self.queue(Command::ComeForward),
                _ => {}
            },
            _ if message == self.messages.taskbar && self.is_main => {
                let added = self.tray.borrow().as_ref().map(Tray::add);
                if added.is_none() && self.is_ready.get() {
                    self.tray.replace(Tray::new(self.hwnd));
                }
            }

            WM_CLOSE => self.queue(Command::Close),
            WM_QUERYENDSESSION => {
                // Windows then shows this app as the one that prevents the shutdown.
                let saved = self.with(|app| app.flush().is_ok());
                return Some(isize::from(saved != Some(false)));
            }
            WM_ENDSESSION if wparam.0 != 0 => {
                self.with(|app| app.flush());
                self.take_file_events();
                if self.is_main {
                    // An installer ends Minching like this to replace its exe.
                    self.queue(Command::Quit { ask: false });
                }
            }
            WM_DESTROY => {
                if let Some(input) = self.text_input() {
                    input.close();
                }
                if let Ok(mut painter) = self.painter.try_borrow_mut() {
                    *painter = None;
                }
                self.tray.replace(None);
                if self.is_main {
                    unsafe { PostQuitMessage(0) };
                }
            }
            _ if message == self.messages.activate && self.is_main => {
                self.queue(Command::ComeForward);
            }
            _ if message == self.messages.quit && self.is_main => {
                self.queue(Command::Quit { ask: true });
            }
            _ => return None,
        }
        Some(0)
    }

    fn dpi_changed(&self, lparam: LPARAM) {
        // While this message is being handled the new size does not arrive as WM_SIZE.
        if !self.placing.get() {
            unsafe {
                let RECT {
                    left,
                    top,
                    right,
                    bottom,
                } = *(lparam.0 as *const RECT);
                let flags = SWP_NOZORDER | SWP_NOACTIVATE;
                let (width, height) = (right - left, bottom - top);
                let _ = SetWindowPos(self.hwnd, None, left, top, width, height, flags);
            }
        }
        self.resized();
    }

    fn on_char(&self, unit: u16) {
        // A character outside the basic plane arrives as two messages.
        let high = self.high_surrogate.take();
        if (0xD800..0xDC00).contains(&unit) {
            self.high_surrogate.set(Some(unit));
            return;
        }
        let units = high.into_iter().chain([unit]);
        let Some(Ok(char)) = char::decode_utf16(units).last() else {
            return;
        };
        let kind = match char {
            '\r' if !is_down(VK_CONTROL) => return self.queue(Command::Enter),
            '\t' if !is_down(VK_CONTROL) && !is_down(VK_SHIFT) => {
                return self.queue(Command::Tab);
            }
            '\t' if !is_down(VK_CONTROL) => EditKind::Typing,
            _ if char.is_control() => return,
            _ => EditKind::Typing,
        };
        let text = system::normalize_newlines(&char.to_string());
        self.queue(Command::Act(Action::Insert(text, kind)));
    }

    fn on_mouse_move(&self, lparam: LPARAM) {
        self.track_leave(CLIENT);
        let mut screen = frame::point(lparam);
        let _ = unsafe { ClientToScreen(self.hwnd, &mut screen) };
        let at = frame::to_client_dips(self.hwnd, screen);
        let dragged = self.with(|app| {
            if !app.mouse_moved(screen) {
                return false;
            }
            app.point_at(at);
            app.dragging()
        });
        if dragged == Some(true) {
            self.queue(Command::Act(Action::DragTo(at)));
        }
    }

    fn on_press(&self, lparam: LPARAM) {
        let mut screen = frame::point(lparam);
        let _ = unsafe { ClientToScreen(self.hwnd, &mut screen) };
        let at = frame::to_client_dips(self.hwnd, screen);
        if self.with(|app| app.on_folder_link(at)) == Some(true) {
            self.pressed.set(Some(Control::FolderLink));
            return;
        }
        if let Some(Some(row)) = self.with(|app| app.row_at(at)) {
            self.pressed.set(Some(Control::Row(row)));
            return;
        }
        if is_down(VK_CONTROL) && self.with(|app| app.searching()) == Some(false) {
            return self.queue(Command::FollowAt(at));
        }
        let clicks = self.count_click(screen);
        unsafe {
            SetCapture(self.hwnd);
            SetTimer(Some(self.hwnd), TIMER_DRAG, 30, None);
        }
        let extend = is_down(VK_SHIFT);
        self.queue(Command::Act(Action::Press { at, clicks, extend }));
    }

    /// 2 for a double click and 3 for a triple click.
    fn count_click(&self, at: POINT) -> u32 {
        unsafe {
            let time = GetMessageTime();
            let count = match self.last_click.get() {
                Some(last)
                    if time.wrapping_sub(last.time) as u32 <= GetDoubleClickTime()
                        && (at.x - last.at.x).abs() <= GetSystemMetrics(SM_CXDOUBLECLK) / 2
                        && (at.y - last.at.y).abs() <= GetSystemMetrics(SM_CYDOUBLECLK) / 2 =>
                {
                    last.count % 3 + 1
                }
                _ => 1,
            };
            self.last_click.set(Some(Click { time, at, count }));
            count
        }
    }

    fn on_release(&self, lparam: LPARAM) {
        let mut screen = frame::point(lparam);
        let _ = unsafe { ClientToScreen(self.hwnd, &mut screen) };
        let at = frame::to_client_dips(self.hwnd, screen);
        let _ = unsafe { ReleaseCapture() };
        self.end_drag();
        let pressed = self.pressed.take();
        let on_link = self.with(|app| app.on_folder_link(at)) == Some(true);
        if pressed == Some(Control::FolderLink) && on_link {
            self.queue(Command::ChooseFolder);
        }
        if let Some(Control::Row(row)) = pressed
            && self.with(|app| app.row_at(at)) == Some(Some(row))
        {
            self.queue(Command::Choose(row));
        }
    }

    fn end_drag(&self) {
        let _ = unsafe { KillTimer(Some(self.hwnd), TIMER_DRAG) };
        self.with(App::end_drag);
    }

    fn on_wheel(&self, wparam: WPARAM) {
        // Precise touchpads send fractions of the 120 units of one notch.
        let notches = f32::from((wparam.0 >> 16) as i16) / 120.0;
        let mut lines = 3u32;
        let _ = unsafe {
            SystemParametersInfoW(
                SPI_GETWHEELSCROLLLINES,
                0,
                Some((&raw mut lines).cast()),
                SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
            )
        };
        self.with(|app| {
            let notch = if lines == u32::MAX {
                app.view().page()
            } else {
                lines as f32 * LINE_HEIGHT
            };
            app.scroll(-notches * notch);
        });
    }

    fn on_timer(&self, timer: usize) {
        if timer == TIMER_CHROME {
            let _ = unsafe { KillTimer(Some(self.hwnd), TIMER_CHROME) };
            self.with(|app| app.redraw());
        } else if timer == TIMER_DRAG
            && let Some(Some(at)) = self.with(App::drag_scroll)
        {
            self.queue(Command::Act(Action::DragTo(at)));
        }
    }

    fn press_button(&self, button: Control) {
        let command = match button {
            Control::Minimize => SC_MINIMIZE,
            Control::Maximize if unsafe { IsZoomed(self.hwnd) }.as_bool() => SC_RESTORE,
            Control::Maximize => SC_MAXIMIZE,
            Control::Close => SC_CLOSE,
            Control::FolderLink | Control::Row(_) => return,
        };
        let command = WPARAM(command as usize);
        let _ = unsafe { PostMessageW(Some(self.hwnd), WM_SYSCOMMAND, command, LPARAM(0)) };
    }
}

fn is_down(key: VIRTUAL_KEY) -> bool {
    unsafe { GetKeyState(key.0.into()) < 0 }
}

fn key_command(key: WPARAM) -> Option<Command> {
    // Ctrl with Alt is AltGr, which types characters.
    if is_down(VK_MENU) {
        return None;
    }
    let (ctrl, shift) = (is_down(VK_CONTROL), is_down(VK_SHIFT));
    let motion = match (VIRTUAL_KEY(key.0 as u16), ctrl) {
        (VK_LEFT, false) => Some(Motion::Left),
        (VK_LEFT, true) => Some(Motion::WordLeft),
        (VK_RIGHT, false) => Some(Motion::Right),
        (VK_RIGHT, true) => Some(Motion::WordRight),
        (VK_HOME, false) => Some(Motion::LineStart),
        (VK_HOME, true) => Some(Motion::Start),
        (VK_END, false) => Some(Motion::LineEnd),
        (VK_END, true) => Some(Motion::End),
        (VK_UP, false) => Some(Motion::Up),
        (VK_DOWN, false) => Some(Motion::Down),
        (VK_PRIOR, false) => Some(Motion::PageUp),
        (VK_NEXT, false) => Some(Motion::PageDown),
        _ => None,
    };
    if let Some(motion) = motion {
        let extend = shift;
        return Some(Command::Act(Action::Move { motion, extend }));
    }
    Some(match (VIRTUAL_KEY(key.0 as u16), ctrl, shift) {
        (VK_BACK, false, _) => Command::Act(Action::Delete(Motion::Left)),
        (VK_BACK, true, false) => Command::Act(Action::Delete(Motion::WordLeft)),
        (VK_DELETE, false, false) => Command::Act(Action::Delete(Motion::Right)),
        (VK_DELETE, true, false) => Command::Act(Action::Delete(Motion::WordRight)),
        (VK_DELETE, false, true) | (VK_X, true, false) => Command::Cut,
        (VK_INSERT, true, false) | (VK_C, true, false) => Command::Copy,
        (VK_INSERT, false, true) | (VK_V, true, false) => Command::Paste,
        (VK_K, true, false) => Command::Search,
        (VK_D, true, false) => Command::Today,
        (VK_ESCAPE, false, false) => Command::Back,
        (VK_O, true, false) => Command::OpenFullSize,
        (VK_RETURN, true, false) => Command::CtrlEnter,
        (VK_A, true, false) => Command::Act(Action::SelectAll),
        (VK_Z, true, false) => Command::Act(Action::Undo),
        (VK_Z, true, true) | (VK_Y, true, false) => Command::Act(Action::Redo),
        _ => return None,
    })
}
