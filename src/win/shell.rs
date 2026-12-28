//! Window messages change small things at once and queue everything that touches the text as a
//! [`Command`]. The main loop runs the commands when no message, text service or borrow is
//! active. That gives edits, dialogs and notifications a place where nothing can re-enter.

mod background;
mod closing;
mod command;
mod display;
mod follow;
mod graphics;
mod messages;
mod mouse;
mod open_windows;
mod places;
mod quick_note;
mod text_menu;

use super::app::{Action, App, Choice, Control, Postbox};
use super::jump::JumpList;
use super::paint::Painter;
use super::system;
use super::system::{Request, Trace};
use super::tray::Tray;
use super::tsf::TextInput;
use super::view::Fonts;
use crate::document::EditKind;
use crate::store;
use crate::theme::{Mode, Palette};
pub use command::Command;
pub use graphics::Graphics;
use messages::WM_COLORS;
use mouse::Click;
pub use open_windows::{NewWindow, Opens, Windows};
pub use places::Places;
use std::cell::{Cell, OnceCell, RefCell};
use std::collections::VecDeque;
use std::rc::{Rc, Weak};
use std::time::SystemTime;
use windows::Foundation::TypedEventHandler;
use windows::UI::ViewManagement::UISettings;
use windows::Win32::Foundation::{E_FAIL, HWND, LPARAM, WPARAM};
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{Error, Result};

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

    fn act(&self, action: Action) {
        self.end_composition();
        self.with(|app| app.act(action));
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
}
