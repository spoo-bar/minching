mod completion;
mod composition;
mod links;
mod note;
mod pointer;
mod searching;
mod selection;
mod spelling;

use super::paragraph::Paragraph;
use super::search::Search;
use super::spell::Spelling;
use super::view::{Caret, Fonts, View};
use super::watch::FolderWatch;
use crate::autosave::{Autosaver, FileEvent};
use crate::chrome::Chrome;
use crate::document::{Change, Document, EditKind, Selection};
use crate::library::{Librarian, Library, Suggestion};
use crate::store::OpenNote;
use crate::theme::Palette;
pub use links::{Target, Titles};
pub use note::Folder;
use note::{Note, start_saver};
use ropey::Rope;
pub use searching::Choice;
use selection::Drag;
use std::collections::{HashMap, VecDeque};
use std::ops::Range;
use std::path::PathBuf;
use std::sync::mpsc::Receiver;
use windows::Win32::Foundation::{HWND, LPARAM, POINT, WPARAM};
use windows::Win32::Graphics::Gdi::InvalidateRect;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows_canvas::{Rect, Vector2};

pub const FOLDER_LINK: &str = "Choose another folder";

pub const TIMER_CHROME: usize = 1;

pub const WM_FILE_EVENT: u32 = WM_APP;

pub const WM_FOLDER_CHANGED: u32 = WM_APP + 2;

pub const WM_LIBRARY: u32 = WM_APP + 3;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Control {
    Minimize,
    Maximize,
    Close,
    FolderLink,
    /// A row of the search, by its index.
    Row(usize),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Motion {
    Left,
    Right,
    WordLeft,
    WordRight,
    LineStart,
    LineEnd,
    Up,
    Down,
    PageUp,
    PageDown,
    Start,
    End,
}

#[derive(Clone, Debug)]
pub enum Action {
    Insert(String, EditKind),
    Move {
        motion: Motion,
        extend: bool,
    },
    Delete(Motion),
    SelectAll,
    Undo,
    Redo,
    Press {
        at: Vector2,
        clicks: u32,
        extend: bool,
    },
    DragTo(Vector2),
}

/// One change of the text, kept with both texts so that offsets in either can be converted.
pub struct TextEdit {
    pub before: Rope,
    pub after: Rope,
    pub change: Change,
}

#[derive(Default)]
pub struct Events {
    pub edits: Vec<TextEdit>,
    pub selection: bool,
    pub layout: bool,
}

pub struct App {
    hwnd: HWND,
    pub is_quick: bool,
    /// The text that is edited now: the note, or the query while `search` holds the note.
    doc: Document,
    /// The notes that were open before, so that undo works until the app closes.
    earlier: HashMap<PathBuf, Document>,
    /// The notes to go back to, the last one first.
    trail: Vec<PathBuf>,
    upstream: bool,
    goal_x: Option<f32>,
    view: View,
    pub chrome: Chrome,
    pub palette: Palette,
    pub focused: bool,
    pub maximized: bool,
    pub hovered: Option<Control>,
    drag: Option<Drag>,
    /// Where the mouse really is, because Windows also sends moves that are none.
    mouse: POINT,
    pointer_hidden: bool,
    over_target: bool,
    composing: Option<Range<usize>>,
    group_open: bool,
    note: Note,
    saver: Autosaver,
    save_error: Option<String>,
    file_events: Receiver<FileEvent>,
    watch: Option<FolderWatch>,
    words: Option<usize>,
    /// The line of the latest edit, until the caret leaves it.
    edited_line: Option<usize>,
    /// Ways to complete the hashtag or link that is being typed, the one on the screen first.
    suggestions: VecDeque<Suggestion>,
    spelling: Spelling,
    /// The caret after the latest edit. While it stays there, the word may not be finished.
    typed_at: Option<usize>,
    search: Option<Search>,
    library: Option<Library>,
    librarian: Option<(Librarian, Receiver<Library>)>,
    pub events: Events,
}

impl App {
    /// With `is_quick` for the small window of a quick note.
    pub fn new(
        hwnd: HWND,
        is_quick: bool,
        fonts: Fonts,
        palette: Palette,
        reduced_motion: bool,
        note: OpenNote,
        folder: Folder,
    ) -> Self {
        let mut mouse = POINT::default();
        let _ = unsafe { GetCursorPos(&mut mouse) };
        let (saver, file_events) = start_saver(hwnd, &note, &folder);
        let mut app = Self {
            hwnd,
            is_quick,
            doc: Document::new(&note.text),
            earlier: HashMap::new(),
            trail: Vec::new(),
            upstream: false,
            goal_x: None,
            view: if is_quick {
                View::for_quick_note(fonts)
            } else {
                View::new(fonts)
            },
            chrome: Chrome::new(reduced_motion),
            palette,
            focused: false,
            maximized: false,
            hovered: None,
            drag: None,
            mouse,
            pointer_hidden: false,
            over_target: false,
            composing: None,
            group_open: false,
            note: Note::new(&note, folder.clone()),
            saver,
            save_error: None,
            file_events,
            watch: None,
            words: None,
            edited_line: None,
            suggestions: VecDeque::new(),
            spelling: Spelling::default(),
            typed_at: None,
            search: None,
            library: None,
            librarian: None,
            events: Events::default(),
        };
        app.view.note_opened(app.doc.text());
        app.update_pin();
        app
    }

    pub fn text(&self) -> &Rope {
        self.doc.text()
    }

    pub fn selection(&self) -> Selection {
        self.doc.selection()
    }

    pub fn view(&self) -> &View {
        &self.view
    }

    pub fn composing(&self) -> Option<Range<usize>> {
        self.composing.clone()
    }

    pub fn notice(&self) -> Option<String> {
        self.save_error.clone().or_else(|| self.note.notice.clone())
    }

    pub fn offers_folder(&self) -> bool {
        // A daily note starts with its title, and does not offer this.
        !self.note.exists
            && !self.is_quick
            && self.search.is_none()
            && self.text().len_chars() == 0
            && self.notice().is_none()
    }

    /// The folder to mention while no note exists yet.
    pub fn new_note_folder(&self) -> Option<&str> {
        (!self.note.exists && !self.is_quick).then_some(&self.note.folder.name)
    }

    pub fn folder(&self) -> &Folder {
        &self.note.folder
    }

    pub fn word_count(&mut self) -> usize {
        *self.words.get_or_insert_with(|| self.doc.word_count())
    }

    pub fn draw_text(&mut self, mut draw: impl FnMut(Vector2, &Paragraph, &Titles)) {
        let titles = Titles::new(self.library.as_ref(), &self.note.path, self.doc.text());
        self.view.draw_text(&self.doc, |origin, paragraph| {
            draw(origin, paragraph, &titles);
        });
    }

    pub fn client_area(&self) -> Rect {
        let size = self.view.size();
        Rect::from_xywh(0.0, 0.0, size.x, size.y)
    }

    pub fn resize(&mut self, size: Vector2, scale: f32, maximized: bool) {
        self.maximized = maximized;
        self.view.resize(&self.doc, size, scale);
        self.events.layout = true;
        self.redraw();
    }

    pub fn redraw(&self) {
        let _ = unsafe { InvalidateRect(Some(self.hwnd), None, false) };
    }

    fn change(&mut self, edit: impl FnOnce(&mut Document) -> Option<Change>) -> Option<TextEdit> {
        let before = self.doc.text().clone();
        let change = edit(&mut self.doc)?;
        if change.start == change.old_end && change.start == change.new_end {
            return None;
        }
        let edit = if self.search.is_some() {
            let edit = self.text_shown(before, change);
            self.find();
            edit
        } else {
            self.text_edited(before, change)
        };
        self.typed_at = Some(self.caret().at);
        self.hovered = None;
        self.update_pin();
        self.chrome.typed();
        self.hide_pointer();
        self.show_caret();
        self.suggest();
        Some(edit)
    }

    fn text_edited(&mut self, before: Rope, change: Change) -> TextEdit {
        let edit = self.text_changed(before, change);
        self.saver.changed(edit.after.clone());
        self.edited_line = Some(edit.after.char_to_line(change.start));
        edit
    }

    fn text_changed(&mut self, before: Rope, change: Change) -> TextEdit {
        self.words = None;
        self.note.exists = true;
        self.text_shown(before, change)
    }

    fn text_shown(&mut self, before: Rope, change: Change) -> TextEdit {
        let after = self.doc.text().clone();
        self.view.text_changed(&before, &after, change);
        let line = before.char_to_line(change.start);
        if before.char_to_line(change.old_end) == line && after.char_to_line(change.new_end) == line
        {
            let start = before.line_to_byte(line);
            self.spelling.line_changed(
                &line_text(&before, line),
                line_text(&after, line),
                before.char_to_byte(change.start) - start,
                before.char_to_byte(change.old_end) - start,
                after.char_to_byte(change.new_end) - start,
            );
        }
        self.events.layout = true;
        self.caret_moved(false);
        TextEdit {
            before,
            after,
            change,
        }
    }

    fn caret_moved(&mut self, upstream: bool) {
        self.upstream = upstream;
        self.goal_x = None;
        self.suggestions.clear();
        self.redraw();
    }

    fn show_caret(&mut self) {
        let caret = self.caret();
        self.events.layout |= self.view.reveal(&self.doc, caret);
        self.redraw();
    }

    pub fn act(&mut self, action: Action) {
        match action {
            Action::Insert(text, kind) => {
                let text = self.fitting(text);
                let range = self.selection().range();
                self.edit(|doc| Some(doc.replace(range, &text, kind)));
            }
            Action::Undo => self.edit(Document::undo),
            Action::Redo => self.edit(Document::redo),
            Action::Delete(motion) => {
                let range = self.selection().range();
                if !range.is_empty() {
                    return self.edit(|doc| Some(doc.replace(range, "", EditKind::Discrete)));
                }
                let to = self.target(motion).at;
                let range = to.min(range.start)..to.max(range.end);
                self.edit(|doc| Some(doc.replace(range, "", EditKind::Deleting)));
            }
            Action::SelectAll => {
                let head = Caret {
                    at: self.text().len_chars(),
                    upstream: false,
                };
                self.select(0, head);
            }
            Action::Move {
                motion: motion @ (Motion::Up | Motion::Down),
                ..
            } if self.search.is_some() => {
                let area = self.view.rows_area(&self.doc);
                if let Some(search) = &mut self.search {
                    search.step(motion == Motion::Down, area);
                }
                self.redraw();
            }
            Action::Move {
                motion: Motion::Down,
                extend: false,
            } if self.suggestions.len() > 1 => {
                self.suggestions.rotate_left(1);
                self.redraw();
            }
            Action::Move { motion, extend } => self.move_caret(motion, extend),
            Action::Press { at, clicks, extend } => self.press(at, clicks, extend),
            Action::DragTo(at) => self.drag_to(at),
        }
    }

    fn edit(&mut self, edit: impl FnOnce(&mut Document) -> Option<Change>) {
        if let Some(edit) = self.change(edit) {
            self.events.edits.push(edit);
            self.events.selection = true;
        }
    }

    pub fn scroll(&mut self, by: f32) {
        if self.search.is_some() {
            let area = self.view.rows_area(&self.doc);
            if let Some(search) = &mut self.search {
                search.scroll(by > 0.0, area);
            }
            return self.redraw();
        }
        self.view.scroll_by(&self.doc, by);
        self.events.layout = true;
        self.redraw();
    }

    /// Reports that the window shows another text than `before`.
    fn text_replaced(&mut self, before: Rope) {
        let after = self.text().clone();
        let change = Change {
            start: 0,
            old_end: before.len_chars(),
            new_end: after.len_chars(),
        };
        self.events.edits.push(TextEdit {
            before,
            after,
            change,
        });
        self.events.selection = true;
        self.events.layout = true;
        self.goal_x = None;
        self.suggestions.clear();
        self.redraw();
    }
}

#[derive(Clone, Copy)]
pub struct Postbox(pub HWND);

// SAFETY: a window handle is a number that any thread may post to.
unsafe impl Send for Postbox {}

unsafe impl Sync for Postbox {}

impl Postbox {
    pub fn post(&self, message: u32) {
        let _ = unsafe { PostMessageW(Some(self.0), message, WPARAM(0), LPARAM(0)) };
    }
}

/// A line without its line break.
fn line_text(text: &Rope, line: usize) -> String {
    let mut text = String::from(text.line(line));
    if text.ends_with('\n') {
        text.pop();
    }
    text
}
