//! The app's state: the note, what is on the screen, and what each action does to them.

use super::frame;
use super::view::{Caret, Fonts, Hit, LINE_HEIGHT, View};
use crate::autosave::{Autosaver, SaveStatus};
use crate::chrome::Chrome;
use crate::document::{Change, Document, EditKind, Selection};
use crate::store::OpenNote;
use crate::theme::Palette;
use ropey::Rope;
use std::ops::Range;
use std::sync::{Arc, Mutex};
use std::time::Instant;
use windows::Win32::Foundation::{HWND, LPARAM, POINT, WPARAM};
use windows::Win32::Graphics::Gdi::InvalidateRect;
use windows::Win32::UI::Input::KeyboardAndMouse::GetCapture;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows_canvas::{Rect, Vector2};
use windows_text::TextLayout;

pub const FOLDER_LINK: &str = "Choose another folder";

pub const TIMER_CHROME: usize = 1;
/// A save finished. The status waits in `App::save_status`.
pub const WM_SAVED: u32 = WM_APP;

/// Everything the mouse can press besides the text.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Control {
    Minimize,
    Maximize,
    Close,
    FolderLink,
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

/// Something the user does to the text or the selection.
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

/// What the text services have to hear about once nothing is borrowed.
#[derive(Default)]
pub struct Events {
    pub edits: Vec<TextEdit>,
    pub selection: bool,
    pub layout: bool,
}

/// A selection being dragged grows by the unit that the first click selected.
struct Drag {
    clicks: u32,
    origin: Range<usize>,
    last: Vector2,
}

struct Note {
    /// The folder as the hint shows it.
    folder: String,
    /// There is a file, or text that will become one within the second.
    exists: bool,
    notice: Option<String>,
}

pub struct App {
    hwnd: HWND,
    doc: Document,
    upstream: bool,
    /// The horizontal position that Up and Down return to after shorter lines.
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
    /// The text a text service is still composing.
    composing: Option<Range<usize>>,
    /// Edits by a text service collect in one undo step.
    group_open: bool,
    note: Note,
    saver: Autosaver,
    save_error: Option<String>,
    save_status: Arc<Mutex<SaveStatus>>,
    words: Option<usize>,
    pub events: Events,
}

impl App {
    pub fn new(
        hwnd: HWND,
        fonts: Fonts,
        palette: Palette,
        reduced_motion: bool,
        note: OpenNote,
        folder: String,
    ) -> Self {
        let mut mouse = POINT::default();
        let _ = unsafe { GetCursorPos(&mut mouse) };
        let save_status = Arc::new(Mutex::new(SaveStatus::Saved));
        let saver = start_saver(hwnd, &note, &save_status);
        let mut app = Self {
            hwnd,
            doc: Document::new(&note.text),
            upstream: false,
            goal_x: None,
            view: View::new(fonts),
            chrome: Chrome::new(reduced_motion),
            palette,
            focused: false,
            maximized: false,
            hovered: None,
            drag: None,
            mouse,
            pointer_hidden: false,
            composing: None,
            group_open: false,
            note: Note::new(&note, folder),
            saver,
            save_error: None,
            save_status,
            words: None,
            events: Events::default(),
        };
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
        !self.note.exists && self.notice().is_none()
    }
    /// The folder to mention while no note exists yet.
    pub fn new_note_folder(&self) -> Option<&str> {
        (!self.note.exists).then_some(&self.note.folder)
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
    pub fn draw_text(&mut self, draw: impl FnMut(Vector2, &TextLayout)) {
        self.view.draw_text(&self.doc, draw);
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

    /// Changes the text and everything that depends on it.
    fn change(&mut self, edit: impl FnOnce(&mut Document) -> Option<Change>) -> Option<TextEdit> {
        let before = self.doc.text().clone();
        let change = edit(&mut self.doc)?;
        if change.start == change.old_end && change.start == change.new_end {
            return None;
        }
        let after = self.doc.text().clone();
        self.view.text_changed(&before, &after, change);
        self.events.layout = true;
        self.words = None;
        self.note.exists = true;
        self.saver.changed(after.clone());
        self.hovered = None;
        self.update_pin();
        self.chrome.typed();
        self.hide_pointer();
        self.caret_moved(false);
        self.show_caret();
        Some(TextEdit {
            before,
            after,
            change,
        })
    }

    /// Follows up on a new selection or text.
    fn caret_moved(&mut self, upstream: bool) {
        self.upstream = upstream;
        self.goal_x = None;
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

    /// Where `motion` leads from the caret.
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
            Motion::Up => return self.vertical(-LINE_HEIGHT),
            Motion::Down => return self.vertical(LINE_HEIGHT),
            Motion::PageUp => return self.vertical(-self.view.page()),
            Motion::PageDown => return self.vertical(self.view.page()),
        };
        Caret {
            at,
            upstream: false,
        }
    }

    fn vertical(&mut self, by: f32) -> Caret {
        let caret = self.caret();
        let x = self.goal_x.unwrap_or(0.0);
        self.view.caret_below(&self.doc, caret, by, x)
    }

    /// The word or paragraph that a double or triple click selects at `caret`.
    fn unit(&self, caret: Caret, clicks: u32) -> Range<usize> {
        match clicks {
            2 => self.doc.word_at(caret.at),
            3 => self.doc.line_range(self.text().char_to_line(caret.at)),
            _ => caret.at..caret.at,
        }
    }

    fn press(&mut self, at: Vector2, clicks: u32, extend: bool) {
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
        self.view.scroll_by(&self.doc, by);
        self.events.layout = true;
        self.redraw();
    }

    // Text services change the note through these. They know what they changed, so only the new
    // layout is reported back to them.

    pub fn text_service_replace(&mut self, range: Range<usize>, text: &str) {
        self.open_group();
        self.change(|doc| Some(doc.replace(range, text, EditKind::Discrete)));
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
        self.redraw();
    }

    /// A text service gave its lock back.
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

    /// Sleeps until the chrome has something new to show, or for good.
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
            _ => Some(IDC_IBEAM),
        };
        let cursor = shape.and_then(|shape| unsafe { LoadCursorW(None, shape) }.ok());
        unsafe { SetCursor(cursor) };
    }

    /// The area that takes clicks on the folder link, tall enough to hit easily.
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
    pub fn open_note(&mut self, note: &OpenNote, folder: String) {
        self.saver = start_saver(self.hwnd, note, &self.save_status);
        self.note = Note::new(note, folder);
        self.save_error = None;
        self.words = None;
        let before = self.doc.text().clone();
        self.doc = Document::new(&note.text);
        let after = self.doc.text().clone();
        let change = Change {
            start: 0,
            old_end: before.len_chars(),
            new_end: after.len_chars(),
        };
        self.view.text_changed(&before, &after, change);
        self.events.edits.push(TextEdit {
            before,
            after,
            change,
        });
        self.events.layout = true;
        self.update_pin();
        self.go_to_end();
    }

    /// A note opens where writing goes on.
    pub fn go_to_end(&mut self) {
        let end = Caret {
            at: self.text().len_chars(),
            upstream: false,
        };
        self.select(end.at, end);
        self.show_caret();
    }

    pub fn save_finished(&mut self) {
        let status = self.save_status.lock().map(|status| status.clone());
        let error = match status {
            Ok(SaveStatus::Failed(reason)) => Some(format!("Not saved: {reason}. Trying again.")),
            _ => None,
        };
        if error != self.save_error {
            self.save_error = error;
            self.redraw();
        }
    }
}

impl Note {
    fn new(note: &OpenNote, folder: String) -> Self {
        let name = |path: &std::path::Path| {
            path.file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned()
        };
        Self {
            folder,
            exists: note.path.exists(),
            notice: note.skipped.as_deref().map(|skipped| {
                format!(
                    "{} is not readable text, so this is {}.",
                    name(skipped),
                    name(&note.path)
                )
            }),
        }
    }
}

/// `HWND` for another thread, which only posts messages to it.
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

fn start_saver(hwnd: HWND, note: &OpenNote, status: &Arc<Mutex<SaveStatus>>) -> Autosaver {
    let (window, status) = (Postbox(hwnd), Arc::clone(status));
    Autosaver::start(note.path.clone(), note.format, move |new| {
        if let Ok(mut status) = status.lock() {
            *status = new;
        }
        window.post(WM_SAVED);
    })
}
