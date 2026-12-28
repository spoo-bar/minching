//! The mouse pointer, what it is over, and the window buttons that appear when it moves.

use super::{App, Control, FOLDER_LINK, TIMER_CHROME};
use crate::win::frame;
use std::time::Instant;
use windows::Win32::Foundation::POINT;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows_canvas::{Rect, Vector2};

impl App {
    pub(super) fn update_pin(&mut self) {
        let on_control = self.hovered.is_some();
        let pinned = on_control || self.offers_folder();
        self.chrome.set_pinned(pinned, Instant::now());
        self.schedule_chrome();
    }

    pub fn schedule_chrome(&self) {
        let now = Instant::now();
        unsafe {
            match self.chrome.next_change(now) {
                Some(next) => {
                    let wait = next
                        .saturating_duration_since(now)
                        .as_micros()
                        .div_ceil(1000);
                    SetTimer(Some(self.hwnd), TIMER_CHROME, wait as u32, None);
                }
                None => {
                    let _ = KillTimer(Some(self.hwnd), TIMER_CHROME);
                }
            }
        }
    }

    /// Returns whether the mouse moved, given its position on the screen.
    pub fn mouse_moved(&mut self, to: POINT) -> bool {
        if to == self.mouse {
            return false;
        }
        self.mouse = to;
        self.pointer_hidden = false;
        let now = Instant::now();
        self.chrome.mouse_moved(now);
        if self.chrome.opacity(now) < 1.0 {
            self.redraw();
        }
        self.schedule_chrome();
        true
    }

    /// Notes what the mouse is over in the client area.
    pub fn point_at(&mut self, at: Vector2) {
        let on_link = self.on_folder_link(at);
        let row = self.row_at(at);
        if let (Some(search), Some(row)) = (&mut self.search, row)
            && search.selected() != row
        {
            search.select(row);
            self.redraw();
        }
        self.over_target = row.is_some() || self.view.checkbox_at(&self.doc, at).is_some();
        self.hover(on_link.then_some(Control::FolderLink));
        self.set_pointer();
    }

    pub fn hover(&mut self, control: Option<Control>) {
        if self.hovered != control {
            self.hovered = control;
            self.update_pin();
            self.redraw();
        }
    }

    pub(super) fn hide_pointer(&mut self) {
        self.pointer_hidden = true;
        unsafe { SetCursor(None) };
    }

    pub fn set_pointer(&self) {
        let shape = match self.hovered {
            _ if self.pointer_hidden => None,
            Some(Control::FolderLink) => Some(IDC_HAND),
            _ if self.over_target => Some(IDC_HAND),
            _ => Some(IDC_IBEAM),
        };
        let cursor = shape.and_then(|shape| unsafe { LoadCursorW(None, shape) }.ok());
        unsafe { SetCursor(cursor) };
    }

    /// Whether a click at `at` does something else than place the caret.
    pub fn is_control(&mut self, at: Vector2) -> bool {
        self.on_folder_link(at) || self.row_at(at).is_some()
    }

    pub fn on_folder_link(&self, point: Vector2) -> bool {
        let label = self.view.footer_label(FOLDER_LINK);
        let area = Rect {
            top: label.top - 12.0,
            bottom: label.bottom + 12.0,
            ..label
        };
        self.offers_folder() && frame::contains(area, point)
    }
}
