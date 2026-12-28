//! What text services change, such as the emoji panel or input for Japanese. They know what they
//! changed, so only the new layout is reported back to them.

use super::App;
use crate::document::{EditKind, Selection};
use std::ops::Range;

impl App {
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
}
