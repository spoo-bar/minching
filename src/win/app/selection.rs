//! The caret and the selection: where they are on the screen, and how keys and the mouse move them.

use super::{App, Motion};
use crate::document::Selection;
use crate::win::view::{Caret, Hit};
use std::ops::Range;
use windows::Win32::UI::Input::KeyboardAndMouse::GetCapture;
use windows_canvas::{Rect, Vector2};

pub(super) struct Drag {
    clicks: u32,
    origin: Range<usize>,
    last: Vector2,
}

impl App {
    pub(super) fn caret(&self) -> Caret {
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

    pub fn hit(&mut self, point: Vector2) -> Hit {
        self.view.hit(&self.doc, point)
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

    pub(super) fn select(&mut self, anchor: usize, head: Caret) {
        self.doc.set_selection(Selection {
            anchor,
            head: head.at,
        });
        self.events.selection = true;
        self.caret_moved(head.upstream);
    }

    pub fn go_to_start(&mut self) {
        self.select(0, Caret::default());
        self.show_caret();
    }

    pub fn go_to_end(&mut self) {
        let end = Caret {
            at: self.text().len_chars(),
            upstream: false,
        };
        self.select(end.at, end);
        self.show_caret();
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

    pub(super) fn move_caret(&mut self, motion: Motion, extend: bool) {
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

    pub(super) fn target(&mut self, motion: Motion) -> Caret {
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

    pub(super) fn press(&mut self, at: Vector2, clicks: u32, extend: bool) {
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

    pub(super) fn drag_to(&mut self, at: Vector2) {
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
}
