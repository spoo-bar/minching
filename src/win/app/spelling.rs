//! Which of the visible words are misspelled, and how to correct them.

use super::{App, Postbox, line_text};
use crate::document::EditKind;
use std::ops::Range;
use windows_canvas::{Rect, Vector2};

impl App {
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

    pub fn check_spelling(&mut self) {
        let lines = self.visible_prose().into_iter().map(|(_, text)| text);
        let lines: Vec<_> = lines.collect();
        self.spelling.check(Postbox(self.hwnd), &lines);
    }

    pub fn take_spelling(&mut self) -> Option<Vec<String>> {
        if !self.spelling.take_answers() {
            return None;
        }
        self.redraw();
        let words = self.misspelled().into_iter();
        let text = self.doc.text();
        Some(words.map(|word| text.slice(word).to_string()).collect())
    }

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

    pub fn misspelled_rects(&mut self) -> Vec<Rect> {
        let lines = self.misspelled_in_lines();
        if lines.is_empty() {
            return Vec::new();
        }
        self.view.error_rects(&self.doc, &lines)
    }

    pub fn open_menu(&mut self, at: Option<Vector2>) -> Option<(Range<usize>, String)> {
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

    pub fn correct(&mut self, range: Range<usize>, word: &str, by: &str) {
        let is_there = self
            .text()
            .get_slice(range.clone())
            .is_some_and(|text| text == word);
        if is_there {
            self.edit(|doc| Some(doc.replace(range, by, EditKind::Discrete)));
        }
    }
}
