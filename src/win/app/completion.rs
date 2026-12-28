//! Ways to complete the hashtag or link that is being typed.

use super::App;
use crate::document::{EditKind, Selection};
use crate::markdown::{self, Line};
use std::borrow::Cow;
use windows_canvas::Rect;
use windows_text::TextFormat;

impl App {
    pub(super) fn suggest(&mut self) {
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
            let mut note = self.text().clone();
            note.remove(head - typed.chars().count()..head);
            let library = self.note.added_to(library, note.into());
            self.suggestions = library.complete_tag(typed).into();
        }
    }

    pub fn suggested_text(&mut self) -> Option<(String, Rect, TextFormat)> {
        let rest = self.suggestions.front()?.rest.clone();
        let caret = self.caret();
        let (area, format) = self.view.after_caret(&self.doc, caret)?;
        Some((rest, area, format))
    }

    pub fn next_suggestion(&self) -> Option<Option<&str>> {
        self.suggestions.front()?;
        Some(self.suggestions.get(1).map(|next| next.name.as_str()))
    }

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
}
