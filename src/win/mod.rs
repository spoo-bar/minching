//! The app on Windows. [`Minchu`] owns the windows, and each of them has a `Shell`, which receives
//! its messages, and in that an `App`, which holds the note.

mod app;
mod frame;
mod jump;
mod menu;
mod paint;
mod paragraph;
mod search;
mod shell;
mod spell;
mod system;
mod tray;
mod tsf;
mod view;
mod watch;

use app::Action;
use jump::JumpList;
use shell::{Command, Graphics, Messages, NewWindow, Opens, Places, Shared, Shell};
use std::cell::{OnceCell, RefCell};
use std::path::PathBuf;
use std::rc::{Rc, Weak};
use std::thread;
use system::{Request, SingleInstance, Trace};
use tsf::TextInput;
use windows::Win32::Foundation::{E_FAIL, HANDLE, HWND, LPARAM, WPARAM};
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};
use windows::Win32::UI::Shell::{FOLDERID_Documents, FOLDERID_LocalAppData};
use windows::Win32::UI::WindowsAndMessaging::{GetMessageW, MSG};
use windows::core::{Error, Result};
use windows_window::Window;

use crate::settings::Settings;

#[derive(Default)]
pub struct Options {
    pub state_dir: Option<PathBuf>,
    pub notes_dir: Option<PathBuf>,
    pub trace: bool,
    /// Starts without a window, which is how Windows starts Minchu.
    pub tray: bool,
    /// Ends the Minchu that is running, and does nothing else.
    pub quit: bool,
    /// What to do, in this Minchu or in the one that is running.
    pub request: Option<Request>,
}

impl Options {
    fn from_args() -> Self {
        let mut options = Self::default();
        let mut args = std::env::args_os().skip(1);
        while let Some(arg) = args.next() {
            match arg.to_str() {
                Some("--state-dir") => options.state_dir = args.next().map(PathBuf::from),
                Some("--notes-dir") => options.notes_dir = args.next().map(PathBuf::from),
                Some("--trace") => options.trace = true,
                Some("--tray") => options.tray = true,
                Some("--quit") => options.quit = true,
                Some("--today") => options.request = Some(Request::Today),
                Some("--quick") => options.request = Some(Request::QuickNote),
                Some(option) if option.starts_with("--") => {}
                _ => options.request = Some(Request::File(PathBuf::from(arg))),
            }
        }
        options
    }
}

pub fn run() {
    match Minchu::start(Options::from_args()) {
        Ok(Some(minchu)) => minchu.run(),
        Ok(None) => {}
        Err(error) => system::show_start_error(&error),
    }
}

/// The running app.
pub struct Minchu {
    // The windows are dropped first, because each shell cleans up while its window is destroyed.
    quick: OnceCell<(Window, Rc<Shell>)>,
    /// The windows beside the main one.
    more: RefCell<Vec<(Window, Rc<Shell>)>>,
    _window: Window,
    shell: Rc<Shell>,
    fonts: view::Fonts,
    shared: Shared,
    _instance: SingleInstance,
    _running: HANDLE,
}

impl Minchu {
    /// Opens the window with the note in it, or only the tray icon. `None` when another process
    /// uses the same settings, or to end that process.
    pub fn start(options: Options) -> Result<Option<Self>> {
        let is_portable = options.state_dir.is_some();
        let state_dir = match options.state_dir {
            // The jump list starts Minchu in another folder.
            Some(dir) => absolute(dir),
            None => system::known_folder(&FOLDERID_LocalAppData)?.join("Minchu"),
        };
        if options.quit {
            SingleInstance::ask_to_quit(&state_dir);
            return Ok(None);
        }
        let wants_quick_note = options.request == Some(Request::QuickNote);
        let is_hidden = wants_quick_note || options.tray && options.request.is_none();
        // A request says itself what comes to the front.
        let comes_forward = !is_hidden && options.request.is_none();
        let Some(instance) = SingleInstance::claim(&state_dir, comes_forward) else {
            if let Some(request) = options.request {
                let request = match request {
                    // The other process may be in a different folder.
                    Request::File(file) => Request::File(absolute(file)),
                    request => request,
                };
                SingleInstance::hand_over(&state_dir, &request);
            }
            return Ok(None);
        };
        let notes_dir = options.notes_dir.map(absolute);
        let mut jump_options = String::new();
        if is_portable {
            jump_options.push_str(&format!("--state-dir {} ", jump::quoted(&state_dir)));
            // Otherwise this copy would change the jump list of the usual one.
            instance.use_own_taskbar_icon();
        }
        if let Some(dir) = &notes_dir {
            jump_options.push_str(&format!("--notes-dir {} ", jump::quoted(dir)));
        }
        // These two take the longest, so they run beside everything else.
        let graphics = Rc::new(Graphics::start());
        let fonts = thread::spawn(view::Fonts::load);
        unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }.ok()?;

        let settings_file = state_dir.join("settings.ini");
        let places = Places {
            settings: Settings::load(&settings_file).map_err(|error| {
                let message = format!("{}: {error}", settings_file.display());
                Error::new(E_FAIL, message)
            })?,
            settings_file,
            notes_dir,
            default_notes_dir: system::known_folder(&FOLDERID_Documents)?.join("Notes"),
            is_portable,
            request: options.request,
        };
        let shared = Shared {
            windows: Rc::default(),
            places: Rc::new(RefCell::new(places)),
            graphics,
            messages: Messages {
                activate: instance.activate_message(),
                quit: instance.quit_message(),
                taskbar: tray::taskbar_message(),
            },
            trace: options.trace.then_some(Trace),
            jump: Rc::new(JumpList::new(jump_options, options.trace.then_some(Trace))),
        };

        let (window, connect) = open_window("Minchu")?;
        let fonts = fonts.join().unwrap_or(Err(E_FAIL.into()))?;
        let hwnd = HWND(window.hwnd());
        let shell = Rc::new(Shell::new(
            hwnd,
            Opens::Main,
            fonts.clone(),
            shared.clone(),
        )?);
        connect(&shell);
        shared.windows.add(&shell);
        // Not before, because a file that arrives without a shell would be lost.
        instance.mark(hwnd);
        if !is_hidden {
            shell.show()?;
        }
        let minchu = Self {
            quick: OnceCell::new(),
            more: RefCell::default(),
            _window: window,
            shell,
            fonts,
            shared,
            _instance: instance,
            _running: system::mark_running(),
        };
        if is_hidden {
            minchu.start_background();
        }
        if wants_quick_note {
            minchu.shell.queue(Command::QuickNote);
        }
        Ok(Some(minchu))
    }

    /// Prepares the quick note, so that it can appear at once, and the tray.
    fn start_background(&self) {
        let quick = self.open_quick_note().ok();
        let quick = quick.map(|quick| &self.quick.get_or_init(|| quick).1);
        self.shell.start_background(quick);
    }

    fn open_quick_note(&self) -> Result<(Window, Rc<Shell>)> {
        let (window, shell) = self.open_shell("Quick note", Opens::QuickNote)?;
        frame::prepare(shell.hwnd())?;
        Ok((window, shell))
    }

    /// Makes one more window that is still hidden.
    fn open_shell(&self, title: &str, opens: Opens) -> Result<(Window, Rc<Shell>)> {
        let (window, connect) = open_window(title)?;
        let hwnd = HWND(window.hwnd());
        let shell = Shell::new(hwnd, opens, self.fonts.clone(), self.shared.clone())?;
        let shell = Rc::new(shell);
        connect(&shell);
        Ok((window, shell))
    }

    fn open_note(&self, new: NewWindow) -> Result<()> {
        let (window, shell) = self.open_shell("Minchu", Opens::Note(new))?;
        shell.show()?;
        shell.come_forward();
        self.shared.windows.add(&shell);
        self.more.borrow_mut().push((window, shell));
        Ok(())
    }

    /// Destroys the windows that were closed, and opens those that were asked for.
    fn update_windows(&self) {
        let closed: Vec<_> = {
            let mut more = self.more.borrow_mut();
            more.extract_if(.., |(_, shell)| shell.is_closed())
                .collect()
        };
        // Windows sends messages to the other windows meanwhile, so nothing is borrowed.
        drop(closed);
        while let Some(new) = self.shared.windows.take_wanted() {
            if let Err(error) = self.open_note(new) {
                self.shell.report_not_opened(&error.message());
            }
        }
    }

    pub fn run(&self) {
        let mut message = MSG::default();
        while unsafe { GetMessageW(&mut message, None, 0, 0) }.0 > 0 {
            self.dispatch(&message);
        }
    }

    pub fn dispatch(&self, message: &MSG) {
        let was_ready = self.shell.is_ready();
        let shell = {
            let more = self.more.borrow();
            let mut others = self.quick.get().into_iter().chain(more.iter());
            let shell = others.find(|(_, shell)| shell.hwnd() == message.hwnd);
            Rc::clone(shell.map_or(&self.shell, |(_, shell)| shell))
        };
        shell.dispatch(message);
        self.update_windows();
        if self.quick.get().is_none() && !was_ready && self.shell.is_ready() {
            self.start_background();
        }
    }

    // The tests play a text service in this process and need to look inside.

    #[doc(hidden)]
    pub fn hwnd(&self) -> HWND {
        self.shell.hwnd()
    }

    #[doc(hidden)]
    pub fn text(&self) -> String {
        let text = self.shell.with(|app| app.text().to_string());
        text.unwrap_or_default()
    }

    #[doc(hidden)]
    pub fn text_input(&self) -> Option<&TextInput> {
        self.shell.text_input()
    }

    #[doc(hidden)]
    pub fn search(&self) {
        self.shell.queue(Command::Search);
    }

    #[doc(hidden)]
    pub fn undo(&self) {
        self.shell.queue(Command::Act(Action::Undo));
    }
}

/// The same path in full, whatever the current folder is later.
fn absolute(path: PathBuf) -> PathBuf {
    std::path::absolute(&path).unwrap_or(path)
}

/// Makes a hidden window, and a function that connects it to its shell.
fn open_window(title: &str) -> Result<(Window, impl FnOnce(&Rc<Shell>))> {
    let target = Rc::new(OnceCell::<Weak<Shell>>::new());
    let handler = Rc::clone(&target);
    let window = Window::new(title)
        .visible(false)
        .quit_on_close(false)
        .on_message(move |_, message, wparam, lparam| {
            let shell = handler.get()?.upgrade()?;
            shell.on_message(message, WPARAM(wparam), LPARAM(lparam))
        })
        .create()?;
    system::set_window_icon(HWND(window.hwnd()));
    let connect = move |shell: &Rc<Shell>| {
        let _ = target.set(Rc::downgrade(shell));
    };
    Ok((window, connect))
}
