use super::frame;
use super::paragraph::Paragraph;
use super::view::{Caret, Fonts, Hit, View};
use super::watch::FolderWatch;
use crate::autosave::{Autosaver, FileEvent};
use crate::chrome::Chrome;
use crate::document::{Change, Document, EditKind, Selection};
use crate::store::OpenNote;
use crate::theme::Palette;
use ropey::Rope;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver};
use std::time::Instant;
use windows::Win32::Foundation::{HWND, LPARAM, POINT, WPARAM};
use windows::Win32::Graphics::Gdi::InvalidateRect;
use windows::Win32::UI::Input::KeyboardAndMouse::GetCapture;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows_canvas::{Rect, Vector2};

pub const FOLDER_LINK: &str = "Choose another folder";

pub const TIMER_CHROME: usize = 1;
pub const WM_FILE_EVENT: u32 = WM_APP;
pub const WM_FOLDER_CHANGED: u32 = WM_APP + 2;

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

struct Note {
    path: PathBuf,
    folder: String,
    /// There is a file, or text that will become one within the second.
    exists: bool,
    notice: Option<String>,
}

pub struct App {
    hwnd: HWND,
    doc: Document,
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
    over_checkbox: bool,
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
        let (saver, file_events) = start_saver(hwnd, &note);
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
            over_checkbox: false,
            composing: None,
            group_open: false,
            note: Note::new(&note, folder),
            saver,
            save_error: None,
            file_events,
            watch: None,
            words: None,
            edited_line: None,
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
    pub fn draw_text(&mut self, draw: impl FnMut(Vector2, &Paragraph)) {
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

    fn change(&mut self, edit: impl FnOnce(&mut Document) -> Option<Change>) -> Option<TextEdit> {
        let before = self.doc.text().clone();
        let change = edit(&mut self.doc)?;
        if change.start == change.old_end && change.start == change.new_end {
            return None;
        }
        let edit = self.text_edited(before, change);
        self.hovered = None;
        self.update_pin();
        self.chrome.typed();
        self.hide_pointer();
        self.show_caret();
        Some(edit)
    }

    fn text_edited(&mut self, before: Rope, change: Change) -> TextEdit {
        let edit = self.text_changed(before, change);
        self.saver.changed(edit.after.clone());
        self.edited_line = Some(edit.after.char_to_line(change.start));
        edit
    }

    fn text_changed(&mut self, before: Rope, change: Change) -> TextEdit {
        let after = self.doc.text().clone();
        self.view.text_changed(&before, &after, change);
        self.events.layout = true;
        self.words = None;
        self.note.exists = true;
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
            at: doc.outside_checkbox(at, at > caret.at),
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
        self.over_checkbox = !on_link && self.view.checkbox_at(&self.doc, at).is_some();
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
            _ if self.over_checkbox => Some(IDC_HAND),
            _ => Some(IDC_IBEAM),
        };
        let cursor = shape.and_then(|shape| unsafe { LoadCursorW(None, shape) }.ok());
        unsafe { SetCursor(cursor) };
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
    pub fn open_note(&mut self, note: &OpenNote, folder: String) {
        (self.saver, self.file_events) = start_saver(self.hwnd, note);
        self.watch = None;
        self.keep_watch();
        self.note = Note::new(note, folder);
        self.save_error = None;
        self.edited_line = None;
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
        if self.watch.as_ref().is_some_and(FolderWatch::is_running) {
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

    /// The file name of the note, once there is a file.
    pub fn note_name(&self) -> Option<String> {
        let name = self.note.path.file_name()?.to_str()?;
        self.note.exists.then(|| name.to_owned())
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
    fn new(note: &OpenNote, folder: String) -> Self {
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

fn start_saver(hwnd: HWND, note: &OpenNote) -> (Autosaver, Receiver<FileEvent>) {
    let window = Postbox(hwnd);
    let (sender, events) = mpsc::channel();
    let saver = Autosaver::start(note, move |event| {
        let _ = sender.send(event);
        window.post(WM_FILE_EVENT);
    });
    (saver, events)
}
