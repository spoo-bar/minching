mod app;
mod frame;
mod paint;
mod paragraph;
mod search;
mod shell;
mod system;
mod tsf;
mod view;
mod watch;

use app::Action;
use shell::{Command, Places, Shell};
use std::cell::OnceCell;
use std::path::PathBuf;
use std::rc::{Rc, Weak};
use std::thread;
use system::{SingleInstance, Trace};
use tsf::TextInput;
use windows::Win32::Foundation::{E_FAIL, HANDLE, HWND, LPARAM, WPARAM};
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};
use windows::Win32::UI::Shell::{FOLDERID_Documents, FOLDERID_LocalAppData};
use windows::Win32::UI::WindowsAndMessaging::{GetMessageW, MSG};
use windows::core::{Error, Result};
use windows_canvas::GpuDevice;
use windows_window::Window;

use crate::settings::Settings;

#[derive(Default)]
pub struct Options {
    pub state_dir: Option<PathBuf>,
    pub notes_dir: Option<PathBuf>,
    pub trace: bool,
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
                _ => {}
            }
        }
        options
    }
}

pub fn run() {
    match Minching::start(Options::from_args()) {
        Ok(Some(minching)) => minching.run(),
        Ok(None) => {}
        Err(error) => system::show_start_error(&error),
    }
}

struct Handover(Result<GpuDevice>);
// SAFETY: Direct3D devices are free-threaded, and Direct2D's
// single-threaded objects may change threads as long as only one uses them at a time.
unsafe impl Send for Handover {}

/// The running app.
pub struct Minching {
    // Dropped first, because the shell cleans up while its window is destroyed.
    _window: Window,
    shell: Rc<Shell>,
    _instance: SingleInstance,
    _running: HANDLE,
}

impl Minching {
    /// Opens the window with the note in it. `None` when another process already shows it.
    pub fn start(options: Options) -> Result<Option<Self>> {
        let state_dir = match options.state_dir {
            Some(dir) => dir,
            None => system::known_folder(&FOLDERID_LocalAppData)?.join("Minching"),
        };
        let Some(instance) = SingleInstance::claim(&state_dir) else {
            return Ok(None);
        };
        // These two take the longest, so they run beside everything else.
        let device = thread::spawn(|| Handover(GpuDevice::new_or_warp()));
        let fonts = thread::spawn(view::Fonts::load);
        unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }.ok()?;

        let settings_file = state_dir.join("settings.ini");
        let places = Places {
            settings: Settings::load(&settings_file).map_err(|error| {
                let message = format!("{}: {error}", settings_file.display());
                Error::new(E_FAIL, message)
            })?,
            settings_file,
            notes_dir: options.notes_dir,
            default_notes_dir: system::known_folder(&FOLDERID_Documents)?.join("Notes"),
        };

        let target = Rc::new(OnceCell::<Weak<Shell>>::new());
        let handler = Rc::clone(&target);
        let window = Window::new("Minching")
            .visible(false)
            .quit_on_close(false)
            .on_message(move |_, message, wparam, lparam| {
                let shell = handler.get()?.upgrade()?;
                shell.on_message(message, WPARAM(wparam), LPARAM(lparam))
            })
            .create()?;
        system::set_window_icon(HWND(window.hwnd()));
        let shell = Rc::new(Shell::new(
            HWND(window.hwnd()),
            fonts.join().unwrap_or(Err(E_FAIL.into()))?,
            places,
            instance.activate_message(),
            options.trace.then_some(Trace),
        )?);
        let _ = target.set(Rc::downgrade(&shell));
        shell.show(|| device.join().map_or(Err(E_FAIL.into()), |device| device.0))?;
        Ok(Some(Self {
            _window: window,
            shell,
            _instance: instance,
            _running: system::mark_running(),
        }))
    }

    pub fn run(&self) {
        let mut message = MSG::default();
        while unsafe { GetMessageW(&mut message, None, 0, 0) }.0 > 0 {
            self.dispatch(&message);
        }
    }

    pub fn dispatch(&self, message: &MSG) {
        self.shell.dispatch(message);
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
