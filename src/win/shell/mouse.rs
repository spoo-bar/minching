//! What the mouse does in the text and on the window buttons.

use super::Shell;
use super::command::Command;
use super::messages::is_down;
use crate::win::app::{Action, App, Control};
use crate::win::frame;
use crate::win::view::LINE_HEIGHT;
use windows::Win32::Foundation::{LPARAM, POINT, WPARAM};
use windows::Win32::Graphics::Gdi::ClientToScreen;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows_canvas::Vector2;

pub(super) const TIMER_DRAG: usize = 2;

pub(super) const CLIENT: TRACKMOUSEEVENT_FLAGS = TRACKMOUSEEVENT_FLAGS(0);

#[derive(Clone, Copy)]
pub(super) struct Click {
    time: i32,
    at: POINT,
    count: u32,
}

impl Shell {
    /// Asks for one message when the mouse leaves an area: the client area, or with
    /// `TME_NONCLIENT` the frame.
    pub(super) fn track_leave(&self, area: TRACKMOUSEEVENT_FLAGS) {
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

    pub(super) fn on_leave(&self, area: TRACKMOUSEEVENT_FLAGS) {
        // The mouse may already be in the other area, and then that one decides.
        if self.tracked.get() == Some(area) {
            self.tracked.set(None);
            self.with(|app| app.hover(None));
        }
    }

    /// Where a message in the client area says that the mouse is: on the screen in pixels, and in
    /// the client area in DIPs.
    fn mouse_place(&self, lparam: LPARAM) -> (POINT, Vector2) {
        let mut screen = frame::point(lparam);
        let _ = unsafe { ClientToScreen(self.hwnd, &mut screen) };
        (screen, frame::to_client_dips(self.hwnd, screen))
    }

    pub(super) fn on_frame_mouse_move(&self, button: Option<Control>, lparam: LPARAM) {
        self.track_leave(TME_NONCLIENT);
        self.with(|app| {
            if app.mouse_moved(frame::point(lparam)) {
                app.hover(button);
            }
        });
    }

    pub(super) fn on_mouse_move(&self, lparam: LPARAM) {
        self.track_leave(CLIENT);
        let (screen, at) = self.mouse_place(lparam);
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

    pub(super) fn on_press(&self, lparam: LPARAM) {
        let (screen, at) = self.mouse_place(lparam);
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
        let time = unsafe { GetMessageTime() };
        let continues = |last: &Click| unsafe {
            time.wrapping_sub(last.time) as u32 <= GetDoubleClickTime()
                && (at.x - last.at.x).abs() <= GetSystemMetrics(SM_CXDOUBLECLK) / 2
                && (at.y - last.at.y).abs() <= GetSystemMetrics(SM_CYDOUBLECLK) / 2
        };
        let last = self.last_click.get().filter(continues);
        let count = last.map_or(1, |last| last.count % 3 + 1);
        self.last_click.set(Some(Click { time, at, count }));
        count
    }

    pub(super) fn on_release(&self, lparam: LPARAM) {
        let (_, at) = self.mouse_place(lparam);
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

    pub(super) fn end_drag(&self) {
        let _ = unsafe { KillTimer(Some(self.hwnd), TIMER_DRAG) };
        self.with(App::end_drag);
    }

    pub(super) fn on_wheel(&self, wparam: WPARAM) {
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

    pub(super) fn press_button(&self, button: Control) {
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
