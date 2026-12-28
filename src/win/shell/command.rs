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
    /// The Enter key without Ctrl.
    Enter,
    /// The Tab key without Ctrl or Shift.
    Tab,
    Search,
    /// The Escape key.
    Back,
    /// Follows a row of the search.
    Choose(usize),
    /// In a search, creates a note from the query. In a note, follows the hashtag at the caret.
    CtrlEnter,
    /// Follows the hashtag at a point of the note, if there is one.
    FollowAt(Vector2),
    /// Goes back to the note that was open before.
    Previous,
    /// Opens today's daily note.
    Today,
    /// From a daily note, opens the next one, or the one before.
    Day {
        later: bool,
    },
    FinishStart,
    /// Opens the quick note, or brings it to the front.
    QuickNote,
    /// Shows a window with what was the quick note, if that has a file.
    TakeOver(Option<PathBuf>),
    /// Opens the quick note in a big window.
    OpenFullSize,
    TrayMenu,
    /// Opens the menu of the text at a point of the client area, or at the caret.
    TextMenu(Option<Vector2>),
    /// Does what another start of Minchu was for.
    Serve(Request),
    Close,
    /// Ends the app. Without `ask`, also when a note cannot be saved.
    Quit {
        ask: bool,
    },
}
