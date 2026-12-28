//! Ways to complete the hashtag or link that is being typed.

use super::App;
use crate::document::{EditKind, Selection};
use crate::markdown;
use crate::markdown::Line;
use std::borrow::Cow;
use windows_canvas::Rect;
use windows_text::TextFormat;

impl App {
    /// Finds ways to complete a hashtag or link that ends at the caret and at the end of its line.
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
}
