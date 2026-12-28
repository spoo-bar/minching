use super::frame;
use super::jump::{self, RecentNote};
use super::paragraph::Paragraph;
use super::search::{Parked, Row, Search, tag_query};
use super::spell::Spelling;
use super::view::{Caret, Fonts, Hit, View};
use super::watch::FolderWatch;
use crate::autosave::{Autosaver, FileEvent};
use crate::chrome::Chrome;
use crate::date::Date;
use crate::document::{Change, Document, EditKind, Selection};
use crate::library::{Entry, Librarian, Library, Suggestion};
use crate::markdown::{self, Line};
use crate::store::{self, OpenNote};
use crate::theme::Palette;
use ropey::Rope;
use std::borrow::Cow;
use std::cell::OnceCell;
use std::collections::{HashMap, VecDeque};
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver};
use std::time::Instant;
use windows::Win32::Foundation::{HWND, LPARAM, POINT, WPARAM};
use windows::Win32::Graphics::Gdi::InvalidateRect;
use windows::Win32::UI::Input::KeyboardAndMouse::GetCapture;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows_canvas::{Rect, Vector2};
use windows_text::TextFormat;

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

/// What a row of the search leads to.
pub enum Choice {
    /// The note that is open already.
    Stay,
    Open(PathBuf),
    Create(String),
    /// Searches for this hashtag.
    Tag(String),
    /// Creates a note with this hashtag in it.
    CreateTagged(String),
    /// The open note goes to the Recycle Bin.
    Delete,
    /// The note that was open before.
    Previous,
    /// Today's daily note.
    Today,
    /// What was the quick note, to go on writing at its end.
    TakeOver(PathBuf),
}

/// What a hashtag or link in a note leads to.
pub enum Target {
    /// A hashtag, and how many notes have it.
    Tag(String, usize),
    Note(String),
    /// A link to a note that does not exist yet.
    NoNote(String),
}

/// Answers whether a link leads to a note, while the text is drawn.
pub struct Titles<'a> {
    /// `None` until the notes have been read. Until then every note is taken to exist.
    library: Option<&'a Library>,
    path: &'a Path,
    text: &'a Rope,
    /// The open note's title, which can be newer than in the library.
    open: OnceCell<String>,
}

impl<'a> Titles<'a> {
    fn new(library: Option<&'a Library>, path: &'a Path, text: &'a Rope) -> Self {
        Self {
            library,
            path,
            text,
            open: OnceCell::new(),
        }
    }

    pub fn exist(&self, title: &str) -> bool {
        let Some(library) = self.library else {
            return true;
        };
        library.titled_elsewhere(title, self.path).is_some() || {
            let lines = self.text.lines().map(Cow::<str>::from);
            let open = self.open.get_or_init(|| store::title(self.path, lines));
            markdown::same_title(open, title)
        }
    }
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

struct Drag {
    clicks: u32,
    origin: Range<usize>,
    last: Vector2,
}

/// Where the notes are.
#[derive(Clone)]
pub struct Folder {
    pub path: PathBuf,
    /// For people.
    pub name: String,
}

struct Note {
    path: PathBuf,
    folder: Folder,
    /// There is a file, or text that will become one within the second.
    exists: bool,
    notice: Option<String>,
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

    fn caret(&self) -> Caret {
        Caret {
            at: self.doc.selection().head,
            upstream: self.upstream,
        }
    }

    pub fn caret_rect(&mut self) -> Option<Rect> {
        let caret = self.caret();
        self.view.caret_rect(&self.doc, caret)
    }

    pub fn range_rects(&mut self, range: &Range<usize>) -> Vec<Rect> {
        self.view.range_rects(&self.doc, range)
    }

    pub fn draw_text(&mut self, mut draw: impl FnMut(Vector2, &Paragraph, &Titles)) {
        let titles = Titles::new(self.library.as_ref(), &self.note.path, self.doc.text());
        self.view.draw_text(&self.doc, |origin, paragraph| {
            draw(origin, paragraph, &titles);
        });
    }

    pub fn hit(&mut self, point: Vector2) -> Hit {
        self.view.hit(&self.doc, point)
    }

    pub fn client_area(&self) -> Rect {
        let size = self.view.size();
        Rect::from_xywh(0.0, 0.0, size.x, size.y)
    }

    /// The box around the visible part of `range`, and whether any of it is out of sight.
    pub fn visible_area(&mut self, range: Range<usize>) -> (Option<Rect>, bool) {
        let rects = if range.is_empty() {
            let caret = Caret {
                at: range.start,
                upstream: self.upstream && range.start == self.caret().at,
            };
            Vec::from_iter(self.view.caret_rect(&self.doc, caret))
        } else {
            self.range_rects(&range)
        };
        let whole = self.client_area();
        let area = rects.into_iter().reduce(|a, b| Rect {
            left: a.left.min(b.left),
            top: a.top.min(b.top),
            right: a.right.max(b.right),
            bottom: a.bottom.max(b.bottom),
        });
        let Some(area) = area else {
            return (None, true);
        };
        let shown = Rect {
            left: area.left.max(whole.left),
            top: area.top.max(whole.top),
            right: area.right.min(whole.right),
            bottom: area.bottom.min(whole.bottom),
        };
        if shown.left > shown.right || shown.top > shown.bottom {
            return (None, true);
        }
        let cut = shown != area || !self.view.reaches(&self.doc, &range);
        (Some(shown), cut)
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

    /// Finds ways to complete a hashtag or link that ends at the caret and at the end of its line.
    fn suggest(&mut self) {
        self.suggestions.clear();
        let Selection { anchor, head } = self.selection();
        let line = self.text().char_to_line(head);
        let chars = self.doc.line_range(line);
        if self.search.is_some()
            || self.composing.is_some()
            || anchor != head
            || head != chars.end
            || self.view.is_code(line)
        {
            return;
        }
        let Some(library) = &self.library else { return };
        let text = Cow::<str>::from(self.text().slice(chars.clone()));
        if let Some(typed) = markdown::open_link(&text) {
            self.suggestions = library.complete_title(typed, &self.note.path).into();
        } else if let Some(tag) = Line::parse(&text).tags.last()
            && tag.end == text.len()
        {
            let typed = &text[tag.start + 1..];
            // Without the half of a word that is being typed, which may be saved already.
            let mut note = self.text().clone();
            note.remove(head - typed.chars().count()..head);
            let suggestions = if self.note.is_outside() {
                library.complete_tag(typed)
            } else {
                let library = library.with_note(&self.note.path, note.into());
                library.complete_tag(typed)
            };
            self.suggestions = suggestions.into();
        }
    }

    /// The visible lines that are prose, with their numbers.
    fn visible_prose(&mut self) -> Vec<(usize, String)> {
        if self.search.is_some() {
            return Vec::new();
        }
        let mut lines = self.view.visible_lines(&self.doc);
        lines.retain(|&line| !self.view.is_code(line));
        let text = self.doc.text();
        let with_text = |line| (line, line_text(text, line));
        lines.into_iter().map(with_text).collect()
    }

    /// Has the visible lines checked that were not checked yet.
    pub fn check_spelling(&mut self) {
        let lines = self.visible_prose().into_iter().map(|(_, text)| text);
        let lines: Vec<_> = lines.collect();
        self.spelling.check(Postbox(self.hwnd), &lines);
    }

    /// Takes over the answers to that. Returns the words to underline if they are others now.
    pub fn take_spelling(&mut self) -> Option<Vec<String>> {
        if !self.spelling.take_answers() {
            return None;
        }
        self.redraw();
        let words = self.misspelled().into_iter();
        let text = self.doc.text();
        Some(words.map(|word| text.slice(word).to_string()).collect())
    }

    /// The visible words to underline.
    fn misspelled(&mut self) -> Vec<Range<usize>> {
        let lines = self.misspelled_in_lines();
        let text = self.doc.text();
        let chars = |(line, errors): (usize, Vec<Range<usize>>)| {
            let start = text.line_to_byte(line);
            let char = move |byte| text.byte_to_char(start + byte);
            errors
                .into_iter()
                .map(move |error| char(error.start)..char(error.end))
        };
        lines.into_iter().flat_map(chars).collect()
    }

    /// The same as bytes in each line.
    fn misspelled_in_lines(&mut self) -> Vec<(usize, Vec<Range<usize>>)> {
        let lines = self.visible_prose();
        let text = self.doc.text();
        let head = self.caret().at;
        let head_line = text.char_to_line(head);
        let head_byte = text.char_to_byte(head) - text.line_to_byte(head_line);
        let is_unfinished = self.typed_at == Some(head) || self.composing.is_some();
        let mut misspelled = Vec::new();
        for (line, content) in lines {
            let mut errors = self.spelling.errors(&content).to_vec();
            if is_unfinished && line == head_line {
                errors.retain(|word| !(word.start <= head_byte && head_byte <= word.end));
            }
            if !errors.is_empty() {
                misspelled.push((line, errors));
            }
        }
        misspelled
    }

    /// Where the words to underline are.
    pub fn misspelled_rects(&mut self) -> Vec<Rect> {
        let lines = self.misspelled_in_lines();
        if lines.is_empty() {
            return Vec::new();
        }
        self.view.error_rects(&self.doc, &lines)
    }

    /// Prepares a menu at a point, or without one at the caret. Returns the misspelled word there.
    pub fn open_menu(&mut self, at: Option<Vector2>) -> Option<(Range<usize>, String)> {
        // The word is wanted now, even if it was only just typed.
        self.typed_at = None;
        if let Some(at) = at {
            let caret = self.hit(at).caret;
            let selection = self.selection().range();
            if !(selection.start..=selection.end).contains(&caret.at) || selection.is_empty() {
                self.select(caret.at, caret);
            }
        }
        let head = self.caret().at;
        let mut words = self.misspelled().into_iter();
        let word = words.find(|word| word.start <= head && head <= word.end)?;
        let text = self.doc.text().slice(word.clone()).to_string();
        Some((word, text))
    }

    pub fn suggest_spelling(&self, word: &str) -> Vec<String> {
        self.spelling.suggest(word)
    }

    pub fn learn_word(&mut self, word: &str) {
        self.spelling.learn(word);
        self.redraw();
    }

    /// Replaces a word, unless something else is there by now.
    pub fn correct(&mut self, range: Range<usize>, word: &str, by: &str) {
        let is_there = self
            .text()
            .get_slice(range.clone())
            .is_some_and(|text| text == word);
        if is_there {
            self.edit(|doc| Some(doc.replace(range, by, EditKind::Discrete)));
        }
    }

    /// The missing part of the first suggestion, and where it goes.
    pub fn suggested_text(&mut self) -> Option<(String, Rect, TextFormat)> {
        let rest = self.suggestions.front()?.rest.clone();
        let caret = self.caret();
        let (area, format) = self.view.after_caret(&self.doc, caret)?;
        Some((rest, area, format))
    }

    /// While something is suggested, the name of the next suggestion if there is one.
    pub fn next_suggestion(&self) -> Option<Option<&str>> {
        self.suggestions.front()?;
        Some(self.suggestions.get(1).map(|next| next.name.as_str()))
    }

    /// Inserts the suggestion on the screen. `false` if there is none.
    pub fn accept_suggestion(&mut self) -> bool {
        let Some(suggestion) = self.suggestions.pop_front() else {
            return false;
        };
        let end = self.caret().at;
        let range = end - suggestion.replaced..end;
        self.edit(|doc| Some(doc.replace(range, &suggestion.inserted, EditKind::Discrete)));
        self.suggestions.clear();
        true
    }

    pub fn dismiss_suggestions(&mut self) {
        self.suggestions.clear();
        self.redraw();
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

    fn select(&mut self, anchor: usize, head: Caret) {
        self.doc.set_selection(Selection {
            anchor,
            head: head.at,
        });
        self.events.selection = true;
        self.caret_moved(head.upstream);
    }

    fn move_caret(&mut self, motion: Motion, extend: bool) {
        let selection = self.selection();
        let range = selection.range();
        let vertical = matches!(
            motion,
            Motion::Up | Motion::Down | Motion::PageUp | Motion::PageDown
        );
        let goal_x = vertical.then(|| {
            let caret = self.caret();
            self.goal_x
                .unwrap_or_else(|| self.view.caret_x(&self.doc, caret))
        });
        self.goal_x = goal_x;
        let caret = match motion {
            Motion::Left if !extend && !range.is_empty() => Caret {
                at: range.start,
                upstream: false,
            },
            Motion::Right if !extend && !range.is_empty() => Caret {
                at: range.end,
                upstream: false,
            },
            _ => self.target(motion),
        };
        match motion {
            Motion::PageUp => self.view.scroll_by(&self.doc, -self.view.page()),
            Motion::PageDown => self.view.scroll_by(&self.doc, self.view.page()),
            _ => {}
        }
        self.select(if extend { selection.anchor } else { caret.at }, caret);
        self.goal_x = goal_x;
        self.show_caret();
    }

    fn target(&mut self, motion: Motion) -> Caret {
        let caret = self.caret();
        let doc = &self.doc;
        let at = match motion {
            Motion::Left => doc.prev_grapheme(caret.at),
            Motion::Right => doc.next_grapheme(caret.at),
            Motion::WordLeft => doc.prev_word(caret.at),
            Motion::WordRight => doc.next_word(caret.at),
            Motion::Start => 0,
            Motion::End => doc.text().len_chars(),
            Motion::LineStart => return self.view.line_edge(doc, caret, false),
            Motion::LineEnd => return self.view.line_edge(doc, caret, true),
            Motion::Up => return self.next_line(false),
            Motion::Down => return self.next_line(true),
            Motion::PageUp => return self.vertical(-self.view.page()),
            Motion::PageDown => return self.vertical(self.view.page()),
        };
        Caret {
            at: if self.view.is_code(doc.text().char_to_line(at)) {
                at
            } else {
                doc.outside_checkbox(at, at > caret.at)
            },
            upstream: false,
        }
    }

    fn next_line(&mut self, down: bool) -> Caret {
        let caret = self.caret();
        let x = self.goal_x.unwrap_or(0.0);
        self.view.caret_in_next_line(&self.doc, caret, down, x)
    }

    fn vertical(&mut self, by: f32) -> Caret {
        let caret = self.caret();
        let x = self.goal_x.unwrap_or(0.0);
        self.view.caret_below(&self.doc, caret, by, x)
    }

    fn unit(&self, caret: Caret, clicks: u32) -> Range<usize> {
        match clicks {
            2 => self.doc.word_at(caret.at),
            3 => self.doc.line_range(self.text().char_to_line(caret.at)),
            _ => caret.at..caret.at,
        }
    }

    fn press(&mut self, at: Vector2, clicks: u32, extend: bool) {
        if let Some(line) = self.view.checkbox_at(&self.doc, at) {
            return self.tick(line);
        }
        let caret = self.hit(at).caret;
        if extend {
            let anchor = self.selection().anchor;
            self.select(anchor, caret);
            self.begin_drag(1, anchor..anchor, at);
        } else {
            let unit = self.unit(caret, clicks);
            let upstream = caret.upstream && clicks == 1;
            self.select(
                unit.start,
                Caret {
                    at: unit.end,
                    upstream,
                },
            );
            self.begin_drag(clicks, unit, at);
        }
    }

    /// Ticks the checkbox of `line`, or clears it. The caret and the scroll position stay.
    fn tick(&mut self, line: usize) {
        let before = self.doc.text().clone();
        let Some(change) = self.doc.tick(line) else {
            return;
        };
        let edit = self.text_edited(before, change);
        self.events.edits.push(edit);
    }

    fn begin_drag(&mut self, clicks: u32, origin: Range<usize>, last: Vector2) {
        // The button may already be up again when the click runs from the queue.
        if unsafe { GetCapture() } == self.hwnd {
            self.drag = Some(Drag {
                clicks,
                origin,
                last,
            });
        }
    }

    fn drag_to(&mut self, at: Vector2) {
        let caret = self.hit(at).caret;
        let Some(drag) = &mut self.drag else { return };
        drag.last = at;
        let (clicks, origin) = (drag.clicks, drag.origin.clone());
        let unit = self.unit(caret, clicks);
        let upstream = caret.upstream && unit.is_empty();
        let (anchor, at) = if unit.start < origin.start {
            (origin.end, unit.start)
        } else {
            (origin.start, unit.end.max(origin.end))
        };
        self.select(anchor, Caret { at, upstream });
    }

    pub fn dragging(&self) -> bool {
        self.drag.is_some()
    }

    pub fn end_drag(&mut self) {
        self.drag = None;
    }

    /// Scrolls while a dragging mouse is above or below the text, and returns where it is. The
    /// outermost pixels count as outside, because in a maximised window the mouse cannot go
    /// further.
    pub fn drag_scroll(&mut self) -> Option<Vector2> {
        let at = self.drag.as_ref()?.last;
        let bottom = (self.view.size().y - 2.0).max(2.0);
        let overshoot = at.y - at.y.clamp(2.0, bottom);
        if overshoot == 0.0 {
            return None;
        }
        self.scroll((overshoot * 4.0).clamp(-90.0, 90.0));
        Some(at)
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

    // Text services change the note through these. They know what they changed, so only the new
    // layout is reported back to them.

    pub fn text_service_replace(&mut self, range: Range<usize>, text: &str) {
        self.open_group();
        let text = self.fitting(text.to_owned());
        self.change(|doc| Some(doc.replace(range, &text, EditKind::Discrete)));
    }

    pub fn text_service_select(&mut self, range: Range<usize>, backwards: bool) {
        let (anchor, head) = if backwards {
            (range.end, range.start)
        } else {
            (range.start, range.end)
        };
        self.doc.set_selection(Selection { anchor, head });
        self.caret_moved(false);
        self.show_caret();
    }

    pub fn composition_started(&mut self) {
        self.open_group();
        let at = self.caret().at;
        self.composing = Some(at..at);
    }

    pub fn composition_ended(&mut self) {
        self.composing = None;
        self.close_group();
        self.suggest();
        self.redraw();
    }

    pub fn text_service_done(&mut self, composing: Option<Range<usize>>) {
        if self.composing.is_none() {
            self.close_group();
        } else if composing.is_some() && composing != self.composing {
            self.composing = composing;
            self.redraw();
        }
    }

    fn open_group(&mut self) {
        if !self.group_open {
            self.group_open = true;
            self.doc.begin_group();
        }
    }

    fn close_group(&mut self) {
        if self.group_open {
            self.group_open = false;
            self.doc.end_group();
        }
    }

    fn update_pin(&mut self) {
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

    fn hide_pointer(&mut self) {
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

    /// Saves anything outstanding now.
    pub fn flush(&self) -> std::io::Result<()> {
        self.saver.flush()
    }

    pub fn set_notice(&mut self, notice: String) {
        self.note.notice = Some(notice);
        self.redraw();
    }

    /// Shows another note instead. Its text comes from the file, so there is nothing to save.
    /// Returns what was selected in it when it was open before.
    pub fn open_note(&mut self, note: &OpenNote, folder: Folder) -> Option<Selection> {
        let shown = self.text().clone();
        if let Some(search) = self.search.take() {
            self.unpark(search.parked);
        }
        let same_folder = self.note.folder.path == folder.path;
        (self.saver, self.file_events) = start_saver(self.hwnd, note, &folder);
        let left = std::mem::replace(&mut self.note, Note::new(note, folder));
        self.watch = None;
        self.keep_watch();
        self.save_error = None;
        self.edited_line = None;
        self.words = None;
        let before = self.doc.text().clone();
        let mut selection = None;
        let doc = match self.earlier.remove(&note.path) {
            Some(mut doc) => {
                doc.reload(&note.text);
                selection = Some(doc.selection());
                doc
            }
            None => Document::new(&note.text),
        };
        let doc = std::mem::replace(&mut self.doc, doc);
        if left.exists {
            self.earlier.insert(left.path, doc);
        }
        let after = self.doc.text();
        let change = Change {
            start: 0,
            old_end: before.len_chars(),
            new_end: after.len_chars(),
        };
        self.view.text_changed(&before, after, change);
        self.text_replaced(shown);
        if !same_folder {
            self.library = None;
            self.read_library();
        } else if note.version.is_some()
            && !self.note.is_outside()
            && let Some(library) = &mut self.library
        {
            // A note that was only just created must not be created again.
            *library = library.with_note(&note.path, note.text.clone());
        }
        self.update_pin();
        self.go_to_end();
        selection
    }

    /// Selects this and scrolls to it, after going back to a note.
    pub fn go_back_to(&mut self, selection: Selection) {
        let head = Caret {
            at: selection.head,
            upstream: false,
        };
        self.select(selection.anchor, head);
        self.show_caret();
    }

    /// Where the open note is, if it has a file.
    pub fn note_path(&self) -> Option<PathBuf> {
        self.note.exists.then(|| self.note.path.clone())
    }

    /// Forgets a note that was deleted, after another one was opened.
    pub fn forget(&mut self, path: &Path) {
        self.earlier.remove(path);
        self.trail.retain(|earlier| earlier != path);
        self.library = self.library.as_ref().map(|library| library.without(path));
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

    pub fn go_to_start(&mut self) {
        self.select(0, Caret::default());
        self.show_caret();
    }

    /// Reads all notes of the folder in the background.
    pub fn read_library(&mut self) {
        if self.is_quick {
            return;
        }
        let window = Postbox(self.hwnd);
        let (sender, libraries) = mpsc::channel();
        let librarian = Librarian::start(self.note.folder.path.clone(), move |library| {
            let _ = sender.send(library);
            window.post(WM_LIBRARY);
        });
        self.librarian = Some((librarian, libraries));
    }

    /// The notes that changed last, as they are on the disk.
    pub fn recent_notes(&self) -> Option<Vec<RecentNote>> {
        let recent = self.library.as_ref()?.recent(jump::RECENT);
        let notes = recent.iter().map(|note| RecentNote {
            title: note.title.clone(),
            path: note.path.clone(),
            modified: note.modified,
        });
        Some(notes.collect())
    }

    /// Takes over what the librarian has read. Returns how many notes there are.
    pub fn take_library(&mut self) -> Option<usize> {
        let (_, libraries) = self.librarian.as_ref()?;
        let library = libraries.try_iter().last()?;
        let count = library.len();
        self.library = Some(library);
        self.find_in_library();
        Some(count)
    }

    pub fn searching(&self) -> bool {
        self.search.is_some()
    }

    /// Puts an empty query in the place of the note.
    pub fn open_search(&mut self) {
        if self.search.is_some() {
            return self.act(Action::SelectAll);
        }
        if self.edited_line.take().is_some() {
            self.saver.finished();
        }
        if let Some((librarian, _)) = &self.librarian {
            librarian.refresh();
        }
        let before = self.text().clone();
        let view = self.view.for_query();
        self.search = Some(Search::new(Parked {
            doc: std::mem::replace(&mut self.doc, Document::new("")),
            view: std::mem::replace(&mut self.view, view),
            upstream: std::mem::take(&mut self.upstream),
        }));
        self.end_drag();
        self.find_in_library();
        self.update_pin();
        self.text_replaced(before);
    }

    /// Goes back to the note, to the same place in it.
    pub fn close_search(&mut self) {
        let Some(search) = self.search.take() else {
            return;
        };
        let before = self.text().clone();
        self.unpark(search.parked);
        self.end_drag();
        self.update_pin();
        self.text_replaced(before);
    }

    fn unpark(&mut self, parked: Parked) {
        let (size, scale) = (self.view.size(), self.view.scale());
        self.doc = parked.doc;
        self.view = parked.view;
        self.upstream = parked.upstream;
        self.view.resize(&self.doc, size, scale);
    }

    fn find(&mut self) {
        let query = String::from(self.doc.text());
        if let Some(search) = &mut self.search {
            search.find(query.trim());
        }
        self.redraw();
    }

    /// Searches in what is known now, with the open note as it is in the window.
    fn find_in_library(&mut self) {
        let query = String::from(self.doc.text());
        if let (Some(search), Some(library)) = (&mut self.search, &self.library) {
            let (path, text) = (&self.note.path, search.parked.doc.text());
            let (library, title) = if self.note.exists {
                let title = store::title(path, text.lines().map(Cow::<str>::from));
                let library = if self.note.is_outside() {
                    library.clone()
                } else {
                    library.with_note(path, text.into())
                };
                (library, Some(title))
            } else {
                (library.clone(), None)
            };
            search.find_again(library, title, query.trim());
        }
        self.redraw();
    }

    /// The visible rows of the search, and whether each is selected.
    pub fn rows(&mut self) -> Vec<(&Row, Rect, bool)> {
        let area = self.view.rows_area(&self.doc);
        let Some(search) = &self.search else {
            return Vec::new();
        };
        search
            .visible(area)
            .filter_map(|(index, rect)| {
                Some((search.row(index)?, rect, index == search.selected()))
            })
            .collect()
    }

    pub fn row_at(&mut self, point: Vector2) -> Option<usize> {
        let search = self.search.as_ref()?;
        let area = self.view.rows_area(&self.doc);
        let mut rows = search.visible(area);
        rows.find(|(_, rect)| frame::contains(*rect, point))
            .map(|(index, _)| index)
    }

    /// What a row leads to, or the selected one without an index.
    pub fn choose(&self, row: Option<usize>) -> Option<Choice> {
        let search = self.search.as_ref()?;
        match search.row(row.unwrap_or(search.selected()))? {
            Row::Note(found) => Some(self.choice(&found.note.path)),
            Row::Create(title) => Some(Choice::Create(title.clone())),
            Row::Tag(tag, _) => Some(Choice::Tag(tag.clone())),
            Row::CreateTagged(tag) => Some(Choice::CreateTagged(tag.clone())),
            Row::Delete(_) => Some(Choice::Delete),
        }
    }

    /// A new note with the query as its title, or the note that has this title already.
    pub fn choose_new(&self) -> Option<Choice> {
        let library = self.search.as_ref()?.library.as_ref()?;
        let query = String::from(self.doc.text());
        let title = query.trim();
        if let Some(tag) = tag_query(title) {
            return (!tag.is_empty()).then(|| Choice::CreateTagged(markdown::tag_id(tag)));
        }
        match library.titled(title) {
            Some(note) => Some(self.choice(&note.path)),
            None if title.is_empty() => None,
            None => Some(Choice::Create(title.into())),
        }
    }

    fn choice(&self, path: &Path) -> Choice {
        if path == self.note.path {
            Choice::Stay
        } else {
            Choice::Open(path.to_owned())
        }
    }

    /// The hashtag or link at an offset of the note. Both of its ends count.
    fn target_at(&self, at: usize) -> Option<Target> {
        let line = self.text().char_to_line(at);
        if self.search.is_some() || self.view.is_code(line) {
            return None;
        }
        let library = self.library.as_ref()?;
        let chars = self.doc.line_range(line);
        let text = Cow::<str>::from(self.text().slice(chars.clone()));
        let at = self.text().char_to_byte(at) - self.text().char_to_byte(chars.start);
        let parsed = Line::parse(&text);
        let mut tags = parsed.tags.into_iter();
        if let Some(tag) = tags.find(|tag| (tag.start..=tag.end).contains(&at)) {
            let tag = markdown::tag_id(&text[tag.start + 1..tag.end]);
            let notes = library.tagged(&tag);
            let others = notes
                .iter()
                .filter(|found| found.note.path != self.note.path);
            let count = others.count() + 1;
            return Some(Target::Tag(tag, count));
        }
        let mut links = parsed.links.into_iter();
        let link = links.find(|link| (link.start - 2..=link.end + 2).contains(&at))?;
        let title = text[link].trim().to_owned();
        Some(if self.titles().exist(&title) {
            Target::Note(title)
        } else {
            Target::NoNote(title)
        })
    }

    pub fn target_at_caret(&self) -> Option<Target> {
        self.target_at(self.caret().at)
    }

    /// What Ctrl+Enter or a Ctrl+click at this offset leads to.
    pub fn choose_at(&self, at: usize) -> Option<Choice> {
        Some(match self.target_at(at)? {
            Target::Tag(tag, _) => Choice::Tag(tag),
            Target::NoNote(title) => Choice::Create(title),
            Target::Note(title) => {
                let library = self.library.as_ref()?;
                match library.titled_elsewhere(&title, &self.note.path) {
                    Some(note) => Choice::Open(note.path.clone()),
                    None => Choice::Stay,
                }
            }
        })
    }

    fn titles(&self) -> Titles<'_> {
        Titles::new(self.library.as_ref(), &self.note.path, self.doc.text())
    }

    /// From a daily note, the one before or after it.
    pub fn choose_day(&self, later: bool) -> Option<Choice> {
        let note = self.day_beside(later)?;
        Some(Choice::Open(note.path.clone()))
    }

    fn day_beside(&self, later: bool) -> Option<&Entry> {
        if self.search.is_some() || self.note.is_outside() {
            return None;
        }
        let day = Date::of_daily_note(&self.note.path)?;
        let library = self.library.as_ref()?;
        library.day_beside(day, later).map(|note| &**note)
    }

    /// The title of the daily note that Alt+Up leads to.
    pub fn earlier_day(&self) -> Option<String> {
        self.day_beside(false).map(|note| note.title.clone())
    }

    pub fn is_in(&self, folder: &Path) -> bool {
        self.note.path.parent() == Some(folder)
    }

    /// Whether this is the open note, with or without a file.
    pub fn is_open(&self, path: &Path) -> bool {
        self.note.path == path
    }

    /// The title of the note that Alt+Left leads to.
    pub fn previous_title(&self) -> Option<String> {
        let path = self.trail.last()?;
        let known = self.library.as_ref().and_then(|library| library.at(path));
        Some(match known {
            Some(note) => note.title.clone(),
            None => path.file_stem()?.to_string_lossy().into(),
        })
    }

    /// Lets Alt+Left lead to this note.
    pub fn add_previous(&mut self, path: PathBuf) {
        self.trail.push(path);
    }

    /// Takes the last note off the trail that Alt+Left follows.
    pub fn take_previous(&mut self) -> Option<PathBuf> {
        self.trail.pop()
    }

    /// Searches for a hashtag.
    pub fn search_tag(&mut self, tag: &str) {
        if self.search.is_none() {
            self.open_search();
        }
        let all = 0..self.text().len_chars();
        self.edit(|doc| Some(doc.replace(all, &format!("#{tag}"), EditKind::Discrete)));
    }

    /// The query is a single line.
    fn fitting(&self, text: String) -> String {
        if self.search.is_some() {
            text.replace('\n', " ")
        } else {
            text
        }
    }

    pub fn go_to_end(&mut self) {
        let end = Caret {
            at: self.text().len_chars(),
            upstream: false,
        };
        self.select(end.at, end);
        self.show_caret();
    }

    /// Watches the folder for changes by other programs, from as soon as there is one.
    pub fn keep_watch(&mut self) {
        if self.is_quick || self.watch.as_ref().is_some_and(FolderWatch::is_running) {
            return;
        }
        let window = Postbox(self.hwnd);
        self.watch =
            self.note.path.parent().and_then(|dir| {
                FolderWatch::start(dir, move || window.post(WM_FOLDER_CHANGED)).ok()
            });
    }

    /// Checks whether another program changed the note.
    pub fn look(&self) {
        self.saver.look();
    }

    pub fn folder_changed(&self) {
        self.look();
        if let Some((librarian, _)) = &self.librarian {
            librarian.refresh_soon();
        }
    }

    /// Once the caret has left the line that was edited, the note's title can name the file.
    pub fn finish_edit(&mut self) {
        let Some(edited) = self.edited_line else {
            return;
        };
        if !self.focused || self.text().char_to_line(self.caret().at) != edited {
            self.edited_line = None;
            self.saver.finished();
        }
    }

    /// The file name of the note, once there is a file, if it is in the notes folder.
    pub fn note_name(&self) -> Option<String> {
        let name = self.note.path.file_name()?.to_str()?;
        (self.note.exists && !self.note.is_outside()).then(|| name.to_owned())
    }

    pub fn next_file_event(&self) -> Option<FileEvent> {
        self.file_events.try_recv().ok()
    }

    pub fn on_file_event(&mut self, event: FileEvent) {
        let error = match event {
            FileEvent::Failed(reason) => Some(format!("Not saved: {reason}. Trying again.")),
            FileEvent::Saved(path) => {
                if path != self.note.path {
                    self.set_notice(format!(
                        "{} already exists, so this is {}.",
                        file_name(&self.note.path),
                        file_name(&path)
                    ));
                    self.note.path = path;
                }
                self.keep_watch();
                None
            }
            FileEvent::Renamed(path) => {
                self.note.path = path;
                return;
            }
            FileEvent::KeptBoth(copy) => {
                self.set_notice(format!(
                    "Another program changed {} too. Its version is in {}.",
                    file_name(&self.note.path),
                    file_name(&copy)
                ));
                return;
            }
            FileEvent::Changed(offer) => {
                if let Some(text) = self.saver.accept(offer) {
                    self.reload(&text);
                }
                return;
            }
        };
        if error != self.save_error {
            self.save_error = error;
            self.redraw();
        }
    }

    fn reload(&mut self, text: &str) {
        if let Some(Search {
            parked: Parked { doc, view, .. },
            ..
        }) = &mut self.search
        {
            let before = doc.text().clone();
            let change = doc.reload(text);
            view.text_changed(&before, doc.text(), change);
            self.words = None;
            self.note.exists = true;
            return self.find_in_library();
        }
        let before = self.doc.text().clone();
        let change = self.doc.reload(text);
        self.note.exists = true;
        self.update_pin();
        if before == *self.doc.text() {
            return;
        }
        self.end_drag();
        let edit = self.text_changed(before, change);
        self.view.scroll_by(&self.doc, 0.0);
        self.events.edits.push(edit);
        self.events.selection = true;
    }
}

impl Note {
    /// A file from somewhere else, which was opened by its path.
    fn is_outside(&self) -> bool {
        self.path.parent() != Some(&self.folder.path)
    }

    fn new(note: &OpenNote, folder: Folder) -> Self {
        Self {
            path: note.path.clone(),
            folder,
            exists: note.version.is_some(),
            notice: note.skipped.as_deref().map(|skipped| {
                format!(
                    "{} is not readable text, so this is {}.",
                    file_name(skipped),
                    file_name(&note.path)
                )
            }),
        }
    }
}

fn file_name(path: &Path) -> std::borrow::Cow<'_, str> {
    path.file_name().unwrap_or_default().to_string_lossy()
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

fn start_saver(hwnd: HWND, note: &OpenNote, folder: &Folder) -> (Autosaver, Receiver<FileEvent>) {
    let window = Postbox(hwnd);
    let (sender, events) = mpsc::channel();
    let report = move |event| {
        let _ = sender.send(event);
        window.post(WM_FILE_EVENT);
    };
    let saver = if note.path.parent() == Some(&folder.path) {
        Autosaver::start(note, report)
    } else {
        Autosaver::start_in_place(note, report)
    };
    (saver, events)
}
