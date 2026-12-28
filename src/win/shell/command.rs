//! What the main loop does for a window, one at a time.

use crate::win::app::Action;
use crate::win::system::Request;
use std::path::PathBuf;
use windows_canvas::Vector2;

pub enum Command {
    Act(Action),
    Cut,
    Copy,
    Paste,
    ChooseFolder,
    ComeForward,
    TakeFileEvents,
    Enter,
    Tab,
    Search,
    Back,
    Choose(usize),
    CtrlEnter,
    FollowAt(Vector2),
    Previous,
    Today,
    Day { later: bool },
    FinishStart,
    QuickNote,
    TakeOver(Option<PathBuf>),
    OpenFullSize,
    TrayMenu,
    TextMenu(Option<Vector2>),
    Serve(Request),
    Close,
    Quit { ask: bool },
}
