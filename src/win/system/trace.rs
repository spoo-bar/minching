//! Lines on the standard output for the tests and minchu-perf.

use crate::theme::{Mode, Rgb};
use std::io::Write;
use windows::Win32::Graphics::Dwm::DwmFlush;
use windows::Win32::System::Performance::QueryPerformanceCounter;

#[derive(Clone, Copy)]
pub struct Trace;

impl Trace {
    pub fn line(&self, text: std::fmt::Arguments) {
        let mut out = std::io::stdout().lock();
        let _ = writeln!(out, "{text}");
        let _ = out.flush();
    }

    pub fn frame(&self) {
        let presented = ticks();
        let _ = unsafe { DwmFlush() };
        self.line(format_args!("frame {presented} {}", ticks()));
    }

    pub fn colors(&self, mode: Mode, Rgb(r, g, b): Rgb) {
        let mode = match mode {
            Mode::Light => "light",
            Mode::Dark => "dark",
        };
        self.line(format_args!("mode {mode}"));
        self.line(format_args!("caret #{r:02X}{g:02X}{b:02X}"));
    }
}

pub(super) fn ticks() -> i64 {
    let mut ticks = 0;
    let _ = unsafe { QueryPerformanceCounter(&mut ticks) };
    ticks
}
