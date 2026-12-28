//! The open windows, and those still to open.

use super::Shell;
use crate::settings::Placement;
use crate::store::OpenNote;
use crate::win::frame;
use std::cell::RefCell;
use std::collections::VecDeque;
use std::path::Path;
use std::rc::{Rc, Weak};

/// What a window is for, and the note it starts with.
pub enum Opens {
    /// The main window, with the note that was asked for or the last one.
    Main,
    QuickNote,
    /// One more window.
    Note(NewWindow),
}

pub struct NewWindow {
    pub note: OpenNote,
    /// It is there to be read, not to go on writing at its end.
    pub at_top: bool,
}

/// The main window and those beside it, in the order they were opened, without the quick note.
#[derive(Default)]
pub struct Windows {
    pub(super) shells: RefCell<Vec<Weak<Shell>>>,
    /// Windows that the main loop has still to open.
    pub(super) wanted: RefCell<VecDeque<NewWindow>>,
}

impl Windows {
    pub fn add(&self, shell: &Rc<Shell>) {
        let mut shells = self.shells.borrow_mut();
        shells.retain(|shell| shell.strong_count() > 0);
        shells.push(Rc::downgrade(shell));
    }

    pub fn take_wanted(&self) -> Option<NewWindow> {
        self.wanted.borrow_mut().pop_front()
    }

    pub(super) fn all(&self) -> Vec<Rc<Shell>> {
        let shells = self.shells.borrow();
        shells.iter().filter_map(Weak::upgrade).collect()
    }

    /// The window on the screen that shows the note at `path`. Two windows with the same note
    /// would save over each other.
    pub(super) fn showing(&self, path: &Path) -> Option<Rc<Shell>> {
        let mut shells = self.all().into_iter();
        shells.find(|shell| shell.is_visible() && shell.with(|app| app.is_open(path)) == Some(true))
    }

    /// Where to put one more window: a step away from the newest one.
    pub(super) fn next_placement(&self) -> Option<Placement> {
        let shells = self.all();
        let newest = shells.iter().rev().find(|shell| shell.is_visible())?;
        frame::placement_beside(newest.hwnd)
    }
}
