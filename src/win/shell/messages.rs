//! The window procedure and the keyboard.

use super::Shell;
use super::command::Command;
use super::mouse::{CLIENT, TIMER_DRAG};
use crate::document::EditKind;
use crate::win::app::{
    Action, App, Motion, TIMER_CHROME, WM_FILE_EVENT, WM_FOLDER_CHANGED, WM_LIBRARY,
};
use crate::win::spell::WM_SPELLING;
use crate::win::tray::{Tray, WM_TRAY};
use crate::win::{frame, system};
use windows::Win32::Foundation::{LPARAM, WPARAM};
use windows::Win32::UI::Controls::WM_MOUSELEAVE;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::Shell::NIN_SELECT;
use windows::Win32::UI::WindowsAndMessaging::*;

pub(super) const WM_COLORS: u32 = WM_APP + 1;

/// The Enter key or the space bar on the tray icon.
const NIN_KEYSELECT: u32 = NIN_SELECT + 1;

pub(super) fn is_down(key: VIRTUAL_KEY) -> bool {
    unsafe { GetKeyState(key.0.into()) < 0 }
}

/// What a key does together with Alt.
fn alt_key_command(key: WPARAM) -> Option<Command> {
    match VIRTUAL_KEY(key.0 as u16) {
        VK_LEFT => Some(Command::Previous),
        VK_UP => Some(Command::Day { later: false }),
        VK_DOWN => Some(Command::Day { later: true }),
        _ => None,
    }
}

/// What a key does alone, or together with Ctrl or Shift.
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
        (VK_INSERT | VK_C, true, false) => Command::Copy,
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

impl Shell {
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
                self.focus_changed(message == WM_SETFOCUS);
                return None;
            }

            WM_KEYDOWN => {
                self.queue(key_command(wparam)?);
            }
            WM_CHAR => self.on_char(wparam.0 as u16),
            // Alt with another key. Ctrl with Alt is AltGr, which types characters.
            WM_SYSKEYDOWN if !is_down(VK_CONTROL) => {
                self.queue(alt_key_command(wparam)?);
            }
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
                let button = frame::button_for(wparam);
                self.on_frame_mouse_move(button, lparam);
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
            WM_LIBRARY => self.library_read(),
            WM_SPELLING => self.spelling_checked(),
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
            _ if message == self.messages.taskbar && self.is_main => self.taskbar_restarted(),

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
                    // An installer ends Minchu like this to replace its exe.
                    self.queue(Command::Quit { ask: false });
                }
            }
            WM_DESTROY => self.destroyed(),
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

    fn focus_changed(&self, focused: bool) {
        self.high_surrogate.set(None);
        self.with(|app| {
            app.focused = focused;
            if focused {
                // For folders where Windows reports no changes, such as some network drives.
                app.look();
            }
            app.redraw();
        });
        // This message is sent, not posted, so the main loop does not notice it.
        self.wake();
    }

    fn library_read(&self) {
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

    fn spelling_checked(&self) {
        let words = self.with(App::take_spelling).flatten();
        if let (Some(words), Some(trace)) = (words, &self.trace) {
            trace.line(format_args!("misspelled {}", words.join("|")));
        }
    }

    /// The new taskbar does not have the icon yet.
    fn taskbar_restarted(&self) {
        let added = self.tray.borrow().as_ref().map(Tray::add);
        if added.is_none() && self.is_ready.get() {
            self.tray.replace(Tray::new(self.hwnd));
        }
    }

    /// Lets go of everything that needs the window.
    fn destroyed(&self) {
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
}
