//! Window messages change small things at once and queue everything that touches the text as a
//! [`Command`]. The main loop runs the commands when no message, text service or borrow is
//! active. That gives edits, dialogs and notifications a place where nothing can re-enter.

use super::app::{
    Action, App, Choice, Control, Motion, Postbox, TIMER_CHROME, WM_FILE_EVENT, WM_FOLDER_CHANGED,
    WM_LIBRARY,
};
use super::frame;
use super::paint::Painter;
use super::system::{self, Trace};
use super::tsf::TextInput;
use super::view::{Fonts, LINE_HEIGHT};
use crate::autosave::FileEvent;
use crate::document::EditKind;
use crate::settings::Settings;
use crate::store::{self, OpenNote};
use crate::theme::{Mode, Palette};
use std::cell::{Cell, OnceCell, RefCell};
use std::collections::VecDeque;
use std::io;
use std::path::PathBuf;
use std::rc::Rc;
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
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{BOOL, Error, Result};
use windows_canvas::{GpuDevice, Vector2};

const TIMER_DRAG: usize = 2;
const CLIENT: TRACKMOUSEEVENT_FLAGS = TRACKMOUSEEVENT_FLAGS(0);
const WM_COLORS: u32 = WM_APP + 1;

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
    Close,
}

pub struct Places {
    pub settings_file: PathBuf,
    pub settings: Settings,
    /// From the command line. Wins over the settings.
    pub notes_dir: Option<PathBuf>,
    pub default_notes_dir: PathBuf,
}

impl Places {
    fn notes_dir(&self) -> PathBuf {
        self.notes_dir
            .as_ref()
            .or(self.settings.notes_dir.as_ref())
            .unwrap_or(&self.default_notes_dir)
            .clone()
    }

    fn open_note(&self) -> io::Result<(OpenNote, String)> {
        let folder = self.notes_dir();
        let name = if folder == self.default_notes_dir {
            "Documents\\Notes".into()
        } else {
            folder.display().to_string()
        };
        Ok((
            store::open_last_note(&folder, self.settings.last_note.as_deref())?,
            name,
        ))
    }
}

#[derive(Clone, Copy)]
struct Click {
    time: i32,
    at: POINT,
    count: u32,
}

pub struct Shell {
    hwnd: HWND,
    app: RefCell<App>,
    painter: RefCell<Option<Painter>>,
    places: RefCell<Places>,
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
    activate_message: u32,
    trace: Option<Trace>,
}

impl Shell {
    pub fn new(
        hwnd: HWND,
        fonts: Fonts,
        places: Places,
        activate_message: u32,
        trace: Option<Trace>,
    ) -> Result<Self> {
        let colors = UISettings::new()?;
        let (mode, accent) = system::appearance(&colors)?;
        let palette = Palette::new(mode, &accent);
        let reduced_motion = !colors.AnimationsEnabled().unwrap_or(true);
        let (note, folder) = places
            .open_note()
            .map_err(|error| Error::new(E_FAIL, error.to_string()))?;
        let app = App::new(hwnd, fonts, palette, reduced_motion, note, folder);
        let shell = Self {
            hwnd,
            app: RefCell::new(app),
            painter: RefCell::default(),
            places: RefCell::new(places),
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
            activate_message,
            trace,
        };
        shell.apply_mode();
        if let Some(trace) = &shell.trace {
            trace.line(format_args!("window {}", hwnd.0 as usize));
            trace.colors(mode, palette.caret);
        }
        Ok(shell)
    }

    pub fn hwnd(&self) -> HWND {
        self.hwnd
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
            Command::ComeForward => unsafe {
                if IsIconic(self.hwnd).as_bool() {
                    let _ = ShowWindow(self.hwnd, SW_RESTORE);
                }
                let _ = SetForegroundWindow(self.hwnd);
            },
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

    fn follow(&self, choice: Option<Choice>) {
        let Some(choice) = choice else { return };
        self.end_composition();
        let dir = self.places.borrow().notes_dir();
        let today = system::local_date(SystemTime::now());
        let today_path = dir.join(format!("{}.md", today.file_stem()));
        match choice {
            Choice::Stay => {
                self.with(App::close_search);
                return;
            }
            Choice::Tag(tag) => {
                self.with(|app| app.search_tag(&tag));
                return;
            }
            Choice::Today if self.with(|app| app.is_open(&today_path)) == Some(true) => {
                self.with(App::close_search);
                return;
            }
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
                deleted = Some(path);
                (store::open_last_note(&dir, None), false)
            }
            Choice::Create(title) => (store::create(&dir, &title), true),
            Choice::Open(path) => (store::open_path(&path), false),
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
                (Ok(note), false)
            }
            Choice::CreateTagged(tag) => (store::create_tagged(&dir, &tag), true),
            Choice::Stay | Choice::Tag(_) => return,
        };
        self.with(|app| match opened {
            Ok(note) => {
                let folder = app.folder().to_owned();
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
        let (Some(Some(name)), Ok(mut places)) = (
            self.with(|app| app.note_name()),
            self.places.try_borrow_mut(),
        ) else {
            return;
        };
        if places.settings.last_note.as_ref() != Some(&name) {
            places.settings.last_note = Some(name);
            let _ = places.settings.save(&places.settings_file);
        }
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
        self.with(|app| {
            app.keep_watch();
            app.read_library();
        });
        let window = Postbox(self.hwnd);
        let _ = self
            .colors
            .ColorValuesChanged(&TypedEventHandler::new(move |_, _| {
                window.post(WM_COLORS);
                Ok(())
            }));
        if let Some(trace) = &self.trace {
            trace.line(format_args!("ready"));
        }
    }

    fn close(&self) {
        if let Some(input) = self.text_input() {
            input.end_composition();
        }
        if let Some(Err(error)) = self.with(|app| app.flush())
            && !system::confirm_close(self.hwnd, &error.to_string())
        {
            return;
        }
        self.take_file_events();
        self.save_placement();
        let _ = unsafe { DestroyWindow(self.hwnd) };
    }

    fn save_placement(&self) {
        let Ok(mut places) = self.places.try_borrow_mut() else {
            return;
        };
        let placement = frame::placement(self.hwnd);
        if placement != places.settings.placement {
            places.settings.placement = placement;
            let _ = places.settings.save(&places.settings_file);
        }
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
        if let Some(trace) = &self.trace {
            trace.colors(mode, palette.caret);
        }
    }

    /// Shows the window with its first frame already drawn.
    pub fn show(&self, device: impl FnOnce() -> Result<GpuDevice>) -> Result<()> {
        let placement = self.places.borrow().settings.placement;
        // A cloaked window is shown as far as focus and size go, but not on the screen. That
        // avoids a flash of an empty window.
        self.cloak(true);
        self.placing.set(true);
        frame::show(self.hwnd, placement)?;
        self.placing.set(false);
        self.with(App::go_to_end);
        let painter = Painter::new(&device()?, self.hwnd)?;
        self.painter.replace(Some(painter));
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
                let device = GpuDevice::new_or_warp()?;
                *painter = Some(Painter::new(&device, self.hwnd)?);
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
        self.with(|app| app.schedule_chrome());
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
            WM_NCHITTEST => return Some(frame::hit_test(hwnd, wparam, lparam)),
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
            }
            WM_COLORS => self.colors_changed(),
            WM_SETTINGCHANGE => {
                self.colors_changed();
                return None;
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
                self.save_placement();
            }
            WM_DESTROY => {
                if let Some(input) = self.text_input() {
                    input.close();
                }
                if let Ok(mut painter) = self.painter.try_borrow_mut() {
                    *painter = None;
                }
                unsafe { PostQuitMessage(0) };
            }
            _ if message == self.activate_message => self.queue(Command::ComeForward),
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
        (VK_RETURN, true, false) => Command::CtrlEnter,
        (VK_A, true, false) => Command::Act(Action::SelectAll),
        (VK_Z, true, false) => Command::Act(Action::Undo),
        (VK_Z, true, true) | (VK_Y, true, false) => Command::Act(Action::Redo),
        _ => return None,
    })
}
