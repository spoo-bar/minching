//! The open windows, and those still to open.

use super::Shell;
use crate::settings::WorkspacePlacement;
use crate::store::OpenNote;
use crate::win::frame;
use std::cell::RefCell;
use std::collections::VecDeque;
use std::path::Path;
use std::rc::{Rc, Weak};

pub enum Opens {
    Main,
    QuickNote,
    Note(NewWindow),
}

pub struct NewWindow {
    pub note: OpenNote,
    pub at_top: bool,
}

#[derive(Default)]
pub struct Windows {
    pub(super) shells: RefCell<Vec<Weak<Shell>>>,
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

    pub(super) fn showing(&self, path: &Path) -> Option<Rc<Shell>> {
        let mut shells = self.all().into_iter();
        shells.find(|shell| shell.is_visible() && shell.with(|app| app.is_open(path)) == Some(true))
    }

    pub(super) fn next_placement(&self) -> Option<WorkspacePlacement> {
        let shells = self.all();
        let newest = shells.iter().rev().find(|shell| shell.is_visible())?;
        frame::placement_beside(newest.hwnd)
    }
}
