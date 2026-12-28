//! Showing the window, drawing it, and following the colours and scale of Windows.

use super::Shell;
use super::command::Command;
use crate::theme::{Mode, Palette};
use crate::win::app::App;
use crate::win::paint::{Painter, Presented};
use crate::win::{frame, system};
use windows::Win32::Foundation::{HWND, LPARAM, RECT};
use windows::Win32::Graphics::Dwm::{
    DWMWA_CLOAK, DWMWA_USE_IMMERSIVE_DARK_MODE, DWMWINDOWATTRIBUTE, DwmSetWindowAttribute,
};
use windows::Win32::Graphics::Gdi::ValidateRect;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{BOOL, Result};
use windows_canvas::Vector2;

impl Shell {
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

    pub fn come_forward(&self) {
        if !self.was_shown.get() {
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

    pub(super) fn appear(&self) {
        self.cloak(true);
        self.move_to(HWND_TOPMOST, SWP_SHOWWINDOW);
        let drawn = self.render_as_if_focused();
        self.cloak(false);
        if drawn.is_ok()
            && let Some(trace) = &self.trace
        {
            trace.frame();
        }
        let _ = unsafe { SetForegroundWindow(self.hwnd) };
        self.move_to(HWND_NOTOPMOST, SET_WINDOW_POS_FLAGS(0));
        self.show_actual_focus();
    }

    fn render_as_if_focused(&self) -> Result<()> {
        self.with(|app| app.focused = true);
        self.render()
    }

    fn show_actual_focus(&self) {
        let focused = unsafe { GetFocus() } == self.hwnd;
        self.with(|app| {
            if app.focused != focused {
                app.focused = focused;
                app.redraw();
            }
        });
    }

    fn move_to(&self, place: HWND, flags: SET_WINDOW_POS_FLAGS) {
        let flags = flags | SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE;
        let _ = unsafe { SetWindowPos(self.hwnd, Some(place), 0, 0, 0, 0, flags) };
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

    pub(super) fn apply_mode(&self) {
        let dark = self.mode.get() == Mode::Dark;
        self.set_frame_attribute(DWMWA_USE_IMMERSIVE_DARK_MODE, dark);
    }

    pub(super) fn colors_changed(&self) {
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
                Some(Ok(Presented::OnScreen)) | None => return Ok(()),
                Some(Ok(Presented::DeviceLost)) => {}
                Some(Err(error)) => result = Err(error),
            }
            *painter = None;
            self.graphics.forget();
        }
        result
    }

    pub(super) fn paint(&self) {
        if unsafe { IsIconic(self.hwnd) }.as_bool() {
            let _ = unsafe { ValidateRect(Some(self.hwnd), None) };
            return;
        }
        if self.render().is_ok()
            && let Some(trace) = &self.trace
        {
            trace.frame();
        }
        self.with(|app| {
            app.schedule_chrome();
            if self.is_ready.get() {
                app.check_spelling();
            }
        });
    }

    pub(super) fn resized(&self) {
        if unsafe { IsIconic(self.hwnd) }.as_bool() {
            return;
        }
        if let Ok(mut painter) = self.painter.try_borrow_mut() {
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

    pub(super) fn dpi_changed(&self, lparam: LPARAM) {
        // While this message is being handled the new size does not arrive as WM_SIZE.
        if !self.placing.get() {
            // SAFETY: with this message Windows sends the place that it suggests.
            let suggested = unsafe { *(lparam.0 as *const RECT) };
            let _ = frame::move_to(self.hwnd, suggested);
        }
        self.resized();
    }
}
