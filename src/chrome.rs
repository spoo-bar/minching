//! When the window buttons and hints are visible: on mouse movement, for two seconds, never
//! while typing.

use std::time::{Duration, Instant};

pub const VISIBLE_FOR: Duration = Duration::from_secs(2);
pub const FADE: Duration = Duration::from_millis(100);

const FRAME: Duration = Duration::from_millis(16);

pub struct Chrome {
    fade: Duration,
    pinned: bool,
    /// `None` when hidden by typing or never shown.
    showing: Option<Showing>,
}

#[derive(Clone, Copy)]
struct Showing {
    /// The fade in starts at `since` from the opacity `from`.
    since: Instant,
    from: f32,
    /// The fade out starts here, unless the chrome is pinned.
    until: Instant,
}

impl Chrome {
    /// With `reduced_motion` it appears and disappears without a fade.
    pub fn new(reduced_motion: bool) -> Self {
        Self {
            fade: if reduced_motion { Duration::ZERO } else { FADE },
            pinned: false,
            showing: None,
        }
    }
    pub fn mouse_moved(&mut self, now: Instant) {
        self.show(now, now + VISIBLE_FOR);
    }
    /// Hides at once, so that only the text is visible while typing.
    pub fn typed(&mut self) {
        self.showing = None;
    }
    /// Keeps it visible while the pointer rests on a button or before the first note exists.
    pub fn set_pinned(&mut self, pinned: bool, now: Instant) {
        if pinned && !self.pinned {
            self.show(now, now);
        }
        if !pinned
            && self.pinned
            && let Some(showing) = &mut self.showing
        {
            showing.until = showing.until.max(now);
        }
        self.pinned = pinned;
    }
    /// 0.0 is hidden and 1.0 is fully visible.
    pub fn opacity(&self, now: Instant) -> f32 {
        let Some(showing) = self.showing else {
            return 0.0;
        };
        let risen = |at| {
            let progress = self.progress(showing.since, at);
            showing.from + (1.0 - showing.from) * progress
        };
        if self.stays(showing, now) {
            risen(now)
        } else {
            risen(showing.until) * (1.0 - self.progress(showing.until, now))
        }
    }
    /// When to draw next. `None` means nothing changes until the next input, so the app sleeps.
    pub fn next_change(&self, now: Instant) -> Option<Instant> {
        let showing = self.showing?;
        let stays = self.stays(showing, now);
        let fade_start = if stays { showing.since } else { showing.until };
        if now < fade_start + self.fade {
            Some(now + FRAME)
        } else if stays && !self.pinned {
            Some(showing.until)
        } else {
            None
        }
    }

    fn show(&mut self, now: Instant, until: Instant) {
        self.showing = Some(match self.showing {
            Some(showing) if self.stays(showing, now) => Showing {
                until: showing.until.max(until),
                ..showing
            },
            _ => Showing {
                since: now,
                from: self.opacity(now),
                until,
            },
        });
    }
    fn stays(&self, showing: Showing, now: Instant) -> bool {
        self.pinned || now < showing.until
    }
    /// How much of a fade that began at `start` is done at `now`, from 0.0 to 1.0.
    fn progress(&self, start: Instant, now: Instant) -> f32 {
        let elapsed = now.saturating_duration_since(start);
        if elapsed >= self.fade {
            1.0
        } else {
            elapsed.div_duration_f32(self.fade)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ms(ms: u64) -> Duration {
        Duration::from_millis(ms)
    }
    fn assert_near(actual: f32, expected: f32) {
        assert!((actual - expected).abs() < 0.001, "{actual} {expected}");
    }

    #[test]
    fn hidden_until_the_mouse_moves() {
        let start = Instant::now();
        let chrome = Chrome::new(false);
        assert_eq!(chrome.opacity(start), 0.0);
        assert_eq!(chrome.next_change(start), None);
    }

    #[test]
    fn a_mouse_move_shows_it_for_two_seconds() {
        let start = Instant::now();
        let mut chrome = Chrome::new(false);
        chrome.mouse_moved(start);
        assert_near(chrome.opacity(start), 0.0);
        assert_near(chrome.opacity(start + ms(50)), 0.5);
        assert_near(chrome.opacity(start + ms(100)), 1.0);
        assert_near(chrome.opacity(start + ms(1999)), 1.0);
        assert_near(chrome.opacity(start + ms(2050)), 0.5);
        assert_near(chrome.opacity(start + ms(2100)), 0.0);
    }

    #[test]
    fn it_wakes_the_app_only_while_something_changes() {
        let start = Instant::now();
        let mut chrome = Chrome::new(false);
        chrome.mouse_moved(start);
        assert_eq!(chrome.next_change(start), Some(start + ms(16)));
        assert_eq!(
            chrome.next_change(start + ms(100)),
            Some(start + VISIBLE_FOR)
        );
        let fading = start + ms(2050);
        assert_eq!(chrome.next_change(fading), Some(fading + ms(16)));
        assert_eq!(chrome.next_change(start + ms(2100)), None);
    }

    #[test]
    fn more_movement_extends_it_without_a_flicker() {
        let start = Instant::now();
        let mut chrome = Chrome::new(false);
        chrome.mouse_moved(start);
        chrome.mouse_moved(start + ms(50));
        assert_near(chrome.opacity(start + ms(50)), 0.5);
        chrome.mouse_moved(start + ms(1500));
        assert_near(chrome.opacity(start + ms(3499)), 1.0);
        assert_near(chrome.opacity(start + ms(3600)), 0.0);
    }

    #[test]
    fn movement_during_the_fade_out_fades_in_from_there() {
        let start = Instant::now();
        let mut chrome = Chrome::new(false);
        chrome.mouse_moved(start);
        let fading = start + ms(2050);
        chrome.mouse_moved(fading);
        assert_near(chrome.opacity(fading), 0.5);
        assert_near(chrome.opacity(fading + ms(50)), 0.75);
        assert_near(chrome.opacity(fading + ms(100)), 1.0);
    }

    #[test]
    fn typing_hides_it_at_once_even_when_pinned() {
        let start = Instant::now();
        let mut chrome = Chrome::new(false);
        chrome.set_pinned(true, start);
        chrome.mouse_moved(start);
        chrome.typed();
        assert_eq!(chrome.opacity(start + ms(100)), 0.0);
        assert_eq!(chrome.next_change(start + ms(100)), None);
        chrome.mouse_moved(start + ms(200));
        assert_near(chrome.opacity(start + ms(300)), 1.0);
    }

    #[test]
    fn pinned_it_stays_and_lets_the_app_sleep() {
        let start = Instant::now();
        let mut chrome = Chrome::new(false);
        chrome.set_pinned(true, start);
        assert_near(chrome.opacity(start + ms(50)), 0.5);
        let later = start + ms(60_000);
        assert_near(chrome.opacity(later), 1.0);
        assert_eq!(chrome.next_change(later), None);

        chrome.set_pinned(false, later);
        assert_near(chrome.opacity(later + ms(50)), 0.5);
        assert_near(chrome.opacity(later + ms(100)), 0.0);
    }

    #[test]
    fn unpinning_still_honours_the_last_mouse_move() {
        let start = Instant::now();
        let mut chrome = Chrome::new(false);
        chrome.mouse_moved(start);
        chrome.set_pinned(true, start + ms(500));
        chrome.set_pinned(false, start + ms(1000));
        assert_near(chrome.opacity(start + ms(1999)), 1.0);
        assert_near(chrome.opacity(start + ms(2100)), 0.0);
    }

    #[test]
    fn reduced_motion_has_no_fade() {
        let start = Instant::now();
        let mut chrome = Chrome::new(true);
        chrome.mouse_moved(start);
        assert_eq!(chrome.opacity(start), 1.0);
        assert_eq!(chrome.next_change(start), Some(start + VISIBLE_FOR));
        assert_eq!(chrome.opacity(start + VISIBLE_FOR), 0.0);
        assert_eq!(chrome.next_change(start + VISIBLE_FOR), None);
    }
}
