//! When the window buttons and hints are visible: on mouse movement, for two seconds, never
//! while typing.

use std::time::{Duration, Instant};

pub const VISIBLE_FOR: Duration = Duration::from_secs(2);
pub const FADE: Duration = Duration::from_millis(100);

pub struct Chrome {}

impl Chrome {
    /// With `reduced_motion` it appears and disappears without a fade.
    pub fn new(_reduced_motion: bool) -> Self {
        todo!()
    }
    pub fn mouse_moved(&mut self, _now: Instant) {
        todo!()
    }
    /// Hides at once, so that only the text is visible while typing.
    pub fn typed(&mut self) {
        todo!()
    }
    /// Keeps it visible while the pointer rests on a button or before the first note exists.
    pub fn set_pinned(&mut self, _pinned: bool, _now: Instant) {
        todo!()
    }
    /// 0.0 is hidden and 1.0 is fully visible.
    pub fn opacity(&self, _now: Instant) -> f32 {
        todo!()
    }
    /// When to draw next. `None` means nothing changes until the next input, so the app sleeps.
    pub fn next_change(&self, _now: Instant) -> Option<Instant> {
        todo!()
    }
}
