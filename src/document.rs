//! The note's text, selection and undo history. Every offset is a char index into the rope.

use ropey::Rope;
use std::ops::Range;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Selection {
    pub anchor: usize,
    pub head: usize,
}

impl Selection {
    pub fn caret(at: usize) -> Self {
        Self {
            anchor: at,
            head: at,
        }
    }
    pub fn range(self) -> Range<usize> {
        self.anchor.min(self.head)..self.anchor.max(self.head)
    }
    pub fn is_empty(self) -> bool {
        self.anchor == self.head
    }
}

/// What an edit replaced: `start..old_end` became `start..new_end`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Change {
    pub start: usize,
    pub old_end: usize,
    pub new_end: usize,
}

/// Decides which consecutive edits undo as one step.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EditKind {
    /// A typed character. Joins the typing run it continues, one word at a time.
    Typing,
    /// Backspace or Delete. Joins an adjacent deletion.
    Deleting,
    /// Paste, cut, newline and everything else. Always its own step.
    Discrete,
}

/// Undo steps are rope snapshots, which share memory and cost O(1) to take.
pub struct Document {
    text: Rope,
    selection: Selection,
}

impl Document {
    pub fn new(text: &str) -> Self {
        Self {
            text: Rope::from_str(text),
            selection: Selection::default(),
        }
    }
    pub fn text(&self) -> &Rope {
        &self.text
    }
    pub fn selection(&self) -> Selection {
        self.selection
    }
    /// Clamps to the text and ends the current typing run.
    pub fn set_selection(&mut self, _selection: Selection) {
        todo!()
    }
    /// Replaces `range` and leaves the caret after the inserted text.
    pub fn replace(&mut self, _range: Range<usize>, _text: &str, _kind: EditKind) -> Change {
        todo!()
    }
    /// Edits until the matching `end_group` undo as one step. An IME composition is one group.
    pub fn begin_group(&mut self) {
        todo!()
    }
    pub fn end_group(&mut self) {
        todo!()
    }
    /// `None` when there is nothing to undo. Closes an open group first.
    pub fn undo(&mut self) -> Option<Change> {
        todo!()
    }
    pub fn redo(&mut self) -> Option<Change> {
        todo!()
    }

    pub fn prev_grapheme(&self, _at: usize) -> usize {
        todo!()
    }
    pub fn next_grapheme(&self, _at: usize) -> usize {
        todo!()
    }
    /// The start of the word before `at`, as Ctrl+Left moves in Windows.
    pub fn prev_word(&self, _at: usize) -> usize {
        todo!()
    }
    /// The start of the word after `at`, as Ctrl+Right moves in Windows.
    pub fn next_word(&self, _at: usize) -> usize {
        todo!()
    }
    /// The word around `at`, for a double click.
    pub fn word_at(&self, _at: usize) -> Range<usize> {
        todo!()
    }
    /// The chars of a line, without its newline.
    pub fn line_range(&self, _line: usize) -> Range<usize> {
        todo!()
    }
    pub fn word_count(&self) -> usize {
        todo!()
    }
}
