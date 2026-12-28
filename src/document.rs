//! The note's text, selection and undo history. Every offset is a char index into the rope.

use crate::markdown::{Block, Line};
use ropey::Rope;
use std::borrow::Cow;
use std::ops::Range;
use unicode_segmentation::{GraphemeCursor, UnicodeSegmentation};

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

impl Change {
    /// Replaces the whole text.
    pub fn of_everything(before: &Rope, after: &Rope) -> Self {
        Self {
            start: 0,
            old_end: before.len_chars(),
            new_end: after.len_chars(),
        }
    }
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
    undo: Vec<Step>,
    redo: Vec<Step>,
    run: Run,
    group: Option<(Rope, Selection)>,
}

struct Checkbox {
    /// The symbols that it is drawn for, up to the body of the item.
    chars: Range<usize>,
    /// The character between the brackets.
    state: usize,
    done: bool,
}

struct Step {
    /// The text on the other side of the step: the older one while the step can be undone, the
    /// newer one while it can be redone.
    text: Rope,
    before: Selection,
    after: Selection,
}

enum Run {
    Ended,
    Typing { ends_in_space: bool },
    Deleting,
}

impl Document {
    pub fn new(text: &str) -> Self {
        Self {
            text: Rope::from_str(text),
            selection: Selection::default(),
            undo: Vec::new(),
            redo: Vec::new(),
            run: Run::Ended,
            group: None,
        }
    }

    pub fn text(&self) -> &Rope {
        &self.text
    }

    pub fn selection(&self) -> Selection {
        self.selection
    }

    /// Clamps to the text and ends the current typing run.
    pub fn set_selection(&mut self, selection: Selection) {
        let len = self.text.len_chars();
        let selection = Selection {
            anchor: selection.anchor.min(len),
            head: selection.head.min(len),
        };
        if selection != self.selection {
            self.selection = selection;
            self.run = Run::Ended;
        }
    }

    /// Replaces `range` and leaves the caret after the inserted text.
    pub fn replace(&mut self, range: Range<usize>, text: &str, kind: EditKind) -> Change {
        let change = Change {
            start: range.start,
            old_end: range.end,
            new_end: range.start + text.chars().count(),
        };
        if range.is_empty() && text.is_empty() {
            self.set_selection(Selection::caret(range.start));
            return change;
        }
        let joins = self.joins_run(&range, text, kind);
        let before = (self.text.clone(), self.selection);
        self.text.remove(range.clone());
        self.text.insert(range.start, text);
        self.selection = Selection::caret(change.new_end);
        if self.group.is_some() {
            return change;
        }
        match self.undo.last_mut() {
            Some(step) if joins => step.after = self.selection,
            _ => self.push_step(before),
        }
        self.run = match kind {
            EditKind::Typing => Run::Typing {
                ends_in_space: text.ends_with(char::is_whitespace),
            },
            EditKind::Deleting => Run::Deleting,
            EditKind::Discrete => Run::Ended,
        };
        change
    }

    /// Edits until the matching `end_group` undo as one step. An IME composition is one group.
    pub fn begin_group(&mut self) {
        if self.group.is_none() {
            self.group = Some((self.text.clone(), self.selection));
            self.run = Run::Ended;
        }
    }

    pub fn end_group(&mut self) {
        if let Some(before) = self.group.take()
            && before.0 != self.text
        {
            self.push_step(before);
        }
    }

    /// `None` when there is nothing to undo. Closes an open group first.
    pub fn undo(&mut self) -> Option<Change> {
        self.end_group();
        let mut step = self.undo.pop()?;
        let change = self.swap_text(&mut step.text);
        self.selection = step.before;
        self.redo.push(step);
        Some(change)
    }

    pub fn redo(&mut self) -> Option<Change> {
        self.end_group();
        let mut step = self.redo.pop()?;
        let change = self.swap_text(&mut step.text);
        self.selection = step.after;
        self.undo.push(step);
        Some(change)
    }

    /// Takes over a text that came from outside the window.
    pub fn reload(&mut self, text: &str) -> Change {
        self.exchange(Rope::from_str(text))
    }

    /// Ticks the checkbox of `line`, or clears it. `None` if the line has none.
    pub fn tick(&mut self, line: usize) -> Option<Change> {
        let checkbox = self.checkbox(line)?;
        let mut text = self.text.clone();
        text.remove(checkbox.state..=checkbox.state);
        text.insert_char(checkbox.state, if checkbox.done { ' ' } else { 'x' });
        Some(self.exchange(text))
    }

    /// Moves an offset out of the symbols that a checkbox hides, to the end or the start of them.
    pub fn outside_checkbox(&self, at: usize, forward: bool) -> usize {
        match self.checkbox(self.text.char_to_line(at)) {
            Some(Checkbox { chars, .. }) if chars.start < at && at < chars.end => {
                if forward {
                    chars.end
                } else {
                    chars.start
                }
            }
            _ => at,
        }
    }

    fn checkbox(&self, line: usize) -> Option<Checkbox> {
        let range = self.line_range(line);
        let text = Cow::<str>::from(self.text.slice(range.clone()));
        let parsed = Line::parse(&text);
        let Block::Task(task) = parsed.block else {
            return None;
        };
        // Only spaces, tabs and ASCII symbols come before the body, so here bytes are chars.
        Some(Checkbox {
            chars: range.start + task.start..range.start + parsed.body,
            state: range.start + task.state,
            done: task.done,
        })
    }

    /// Shows `text` instead, as one undo step. The selection stays with the text around it.
    fn exchange(&mut self, text: Rope) -> Change {
        self.end_group();
        let mut old = text;
        let change = self.swap_text(&mut old);
        if old == self.text {
            return change;
        }
        let before = (old, self.selection);
        let moved = |at: usize| {
            if at >= change.old_end {
                at - change.old_end + change.new_end
            } else {
                at.min(change.new_end)
            }
        };
        self.selection = Selection {
            anchor: moved(self.selection.anchor),
            head: moved(self.selection.head),
        };
        self.push_step(before);
        change
    }

    pub fn prev_grapheme(&self, at: usize) -> usize {
        let (start, line) = self.line_around(at);
        if at == start {
            return at.saturating_sub(1);
        }
        let byte = char_to_byte(&line, at - start);
        GraphemeCursor::new(byte, line.len(), true)
            .prev_boundary(&line, 0)
            .ok()
            .flatten()
            .map_or(start, |byte| start + line[..byte].chars().count())
    }

    pub fn next_grapheme(&self, at: usize) -> usize {
        let (start, line) = self.line_around(at);
        let byte = char_to_byte(&line, at - start);
        if byte == line.len() {
            return (at + 1).min(self.text.len_chars());
        }
        GraphemeCursor::new(byte, line.len(), true)
            .next_boundary(&line, 0)
            .ok()
            .flatten()
            .map_or(at + 1, |next| at + line[byte..next].chars().count())
    }

    /// The start of the word before `at`, as Ctrl+Left moves in Windows. A line end is a stop too.
    pub fn prev_word(&self, at: usize) -> usize {
        let (start, line) = self.line_around(at);
        if at == start {
            return at.saturating_sub(1);
        }
        segments(&line)
            .into_iter()
            .filter(|segment| segment.class != Class::Space)
            .map(|segment| start + segment.chars.start)
            .take_while(|&word| word < at)
            .last()
            .unwrap_or(start)
    }

    /// The start of the word after `at`, as Ctrl+Right moves in Windows. A line end is a stop too.
    pub fn next_word(&self, at: usize) -> usize {
        let (start, line) = self.line_around(at);
        let end = start + line.chars().count();
        if at == end {
            return (at + 1).min(self.text.len_chars());
        }
        segments(&line)
            .into_iter()
            .filter(|segment| segment.class != Class::Space)
            .map(|segment| start + segment.chars.start)
            .find(|&word| word > at)
            .unwrap_or(end)
    }

    /// The word around `at`, for a double click. Between a word and a space or punctuation it is
    /// the word, because a click on the right half of its last letter lands there.
    pub fn word_at(&self, at: usize) -> Range<usize> {
        let (start, line) = self.line_around(at);
        segments(&line)
            .into_iter()
            .filter(|segment| (segment.chars.start..=segment.chars.end).contains(&(at - start)))
            .max_by_key(|segment| segment.class)
            .map_or(at..at, |segment| {
                start + segment.chars.start..start + segment.chars.end
            })
    }

    /// The chars of a line, without its newline.
    pub fn line_range(&self, line: usize) -> Range<usize> {
        let start = self.text.line_to_char(line);
        if line + 1 == self.text.len_lines() {
            start..self.text.len_chars()
        } else {
            start..self.text.line_to_char(line + 1) - 1
        }
    }

    pub fn word_count(&self) -> usize {
        self.text
            .lines()
            .map(|line| Cow::<str>::from(line).unicode_words().count())
            .sum()
    }

    fn joins_run(&self, range: &Range<usize>, text: &str, kind: EditKind) -> bool {
        let caret = self.selection.head;
        match (&self.run, kind) {
            (Run::Typing { ends_in_space }, EditKind::Typing) => {
                *range == (caret..caret)
                    && !(*ends_in_space && text.starts_with(|c: char| !c.is_whitespace()))
            }
            (Run::Deleting, EditKind::Deleting) => {
                text.is_empty() && (range.start == caret || range.end == caret)
            }
            _ => false,
        }
    }

    fn push_step(&mut self, (text, before): (Rope, Selection)) {
        self.undo.push(Step {
            text,
            before,
            after: self.selection,
        });
        self.redo.clear();
    }

    fn swap_text(&mut self, other: &mut Rope) -> Change {
        std::mem::swap(&mut self.text, other);
        self.run = Run::Ended;
        difference(other, &self.text)
    }

    /// The first char of the line that holds `at`, and the line's text without its newline.
    fn line_around(&self, at: usize) -> (usize, Cow<'_, str>) {
        let range = self.line_range(self.text.char_to_line(at));
        (range.start, self.text.slice(range).into())
    }
}

fn char_to_byte(line: &str, at: usize) -> usize {
    line.char_indices()
        .nth(at)
        .map_or(line.len(), |(byte, _)| byte)
}

/// Ordered by what a double click prefers.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Class {
    Space,
    Punctuation,
    Word,
}

struct Segment {
    class: Class,
    chars: Range<usize>,
}

fn segments(line: &str) -> Vec<Segment> {
    let mut segments: Vec<Segment> = Vec::new();
    let mut start = 0;
    for piece in line.split_word_bounds() {
        let class = if piece.contains(char::is_alphanumeric) {
            Class::Word
        } else if piece.contains(char::is_whitespace) {
            Class::Space
        } else {
            Class::Punctuation
        };
        let end = start + piece.chars().count();
        match segments.last_mut() {
            Some(last) if class == Class::Punctuation && last.class == class => {
                last.chars.end = end;
            }
            _ => segments.push(Segment {
                class,
                chars: start..end,
            }),
        }
        start = end;
    }
    segments
}

fn difference(old: &Rope, new: &Rope) -> Change {
    let start = old.byte_to_char(shared_prefix(old.chunks(), new.chunks()));
    let start_byte = old.char_to_byte(start);
    let suffix = shared_suffix(
        old.chunks_at_byte(old.len_bytes()).0.reversed(),
        new.chunks_at_byte(new.len_bytes()).0.reversed(),
    )
    .min(old.len_bytes() - start_byte)
    .min(new.len_bytes() - start_byte);
    // The shared bytes may begin inside a char, and that whole char then belongs to the change.
    let suffix_start = old.len_bytes() - suffix;
    let mut old_end = old.byte_to_char(suffix_start);
    if old.char_to_byte(old_end) < suffix_start {
        old_end += 1;
    }
    Change {
        start,
        old_end,
        new_end: new.len_chars() - (old.len_chars() - old_end),
    }
}

fn shared_prefix<'a>(
    mut a: impl Iterator<Item = &'a str>,
    mut b: impl Iterator<Item = &'a str>,
) -> usize {
    let (mut x, mut y): (&[u8], &[u8]) = (&[], &[]);
    let mut shared = 0;
    loop {
        if x.is_empty() {
            let Some(chunk) = a.next() else { return shared };
            x = chunk.as_bytes();
        }
        if y.is_empty() {
            let Some(chunk) = b.next() else { return shared };
            y = chunk.as_bytes();
        }
        let both = x.len().min(y.len());
        if x[..both] != y[..both] {
            return shared + x.iter().zip(y).take_while(|(x, y)| x == y).count();
        }
        shared += both;
        x = &x[both..];
        y = &y[both..];
    }
}

/// The same from the end, for chunks that arrive last to first.
fn shared_suffix<'a>(
    mut a: impl Iterator<Item = &'a str>,
    mut b: impl Iterator<Item = &'a str>,
) -> usize {
    let (mut x, mut y): (&[u8], &[u8]) = (&[], &[]);
    let mut shared = 0;
    loop {
        if x.is_empty() {
            let Some(chunk) = a.next() else { return shared };
            x = chunk.as_bytes();
        }
        if y.is_empty() {
            let Some(chunk) = b.next() else { return shared };
            y = chunk.as_bytes();
        }
        let both = x.len().min(y.len());
        let (x_rest, x_tail) = x.split_at(x.len() - both);
        let (y_rest, y_tail) = y.split_at(y.len() - both);
        if x_tail != y_tail {
            let pairs = x_tail.iter().rev().zip(y_tail.iter().rev());
            return shared + pairs.take_while(|(x, y)| x == y).count();
        }
        shared += both;
        x = x_rest;
        y = y_rest;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn type_text(document: &mut Document, text: &str) {
        for c in text.chars() {
            let range = document.selection().range();
            document.replace(range, &c.to_string(), EditKind::Typing);
        }
    }

    fn backspace(document: &mut Document) {
        let at = document.selection().head;
        let start = document.prev_grapheme(at);
        document.replace(start..at, "", EditKind::Deleting);
    }

    fn caret_at(document: &mut Document, at: usize) {
        document.set_selection(Selection::caret(at));
    }

    fn undone(document: &mut Document) -> Vec<String> {
        std::iter::from_fn(|| document.undo().map(|_| document.text().to_string())).collect()
    }

    #[test]
    fn a_reload_keeps_the_caret_in_its_place_and_undoes_as_one_step() {
        let mut document = Document::new("one two three");
        caret_at(&mut document, 8);
        document.reload("zero one two three");
        assert_eq!(document.selection(), Selection::caret(13));
        document.reload("zero one two three four");
        assert_eq!(document.selection(), Selection::caret(13));
        document.reload("zero one two three four");
        let steps = ["zero one two three", "one two three"];
        assert_eq!(undone(&mut document), steps);
        assert_eq!(document.selection(), Selection::caret(8));
    }

    #[test]
    fn a_tick_changes_one_character_and_keeps_the_caret() {
        let mut document = Document::new("ü\n  - [ ] milk\n[X] eggs\n- tea");
        caret_at(&mut document, 14);
        document.tick(1).unwrap();
        assert_eq!(document.text(), "ü\n  - [x] milk\n[X] eggs\n- tea");
        assert_eq!(document.selection(), Selection::caret(14));
        document.tick(2).unwrap();
        assert_eq!(document.text(), "ü\n  - [x] milk\n[ ] eggs\n- tea");
        assert_eq!(document.tick(3), None);
        document.undo();
        document.undo();
        assert_eq!(document.text(), "ü\n  - [ ] milk\n[X] eggs\n- tea");
    }

    #[test]
    fn the_caret_passes_a_checkbox_in_one_step() {
        let document = Document::new("a\n  - [ ] milk");
        let (start, end) = (4, 10);
        assert_eq!(document.outside_checkbox(start + 1, true), end);
        assert_eq!(document.outside_checkbox(end - 1, false), start);
        for at in [0, 2, start, end, end + 1] {
            assert_eq!(document.outside_checkbox(at, true), at);
        }
    }

    #[test]
    fn a_reload_that_removes_the_text_around_the_caret_leaves_it_in_the_note() {
        let mut document = Document::new("one two three");
        document.set_selection(Selection {
            anchor: 5,
            head: 13,
        });
        document.reload("one");
        assert_eq!(document.selection(), Selection::caret(3));
        document.reload("");
        assert_eq!(document.selection(), Selection::caret(0));
    }

    #[test]
    fn replace_reports_the_change_and_moves_the_caret() {
        let mut document = Document::new("grüße an alle");
        let change = document.replace(0..5, "küsse😀", EditKind::Discrete);
        assert_eq!(document.text(), "küsse😀 an alle");
        assert_eq!(document.selection(), Selection::caret(6));
        assert_eq!(
            change,
            Change {
                start: 0,
                old_end: 5,
                new_end: 6
            }
        );
    }

    #[test]
    fn typing_undoes_one_word_at_a_time() {
        let mut document = Document::new("");
        type_text(&mut document, "one two  three");
        assert_eq!(undone(&mut document), ["one two  ", "one ", ""]);
    }

    #[test]
    fn moving_the_caret_starts_a_new_step() {
        let mut document = Document::new("");
        type_text(&mut document, "ab");
        caret_at(&mut document, 0);
        caret_at(&mut document, 2);
        type_text(&mut document, "cd");
        assert_eq!(undone(&mut document), ["ab", ""]);
    }

    #[test]
    fn setting_the_same_selection_keeps_the_step() {
        let mut document = Document::new("");
        type_text(&mut document, "ab");
        caret_at(&mut document, 2);
        type_text(&mut document, "cd");
        assert_eq!(undone(&mut document), [""]);
    }

    #[test]
    fn adjacent_deletions_are_one_step_apart_from_typing() {
        let mut document = Document::new("");
        type_text(&mut document, "word");
        backspace(&mut document);
        backspace(&mut document);
        type_text(&mut document, "ld");
        assert_eq!(undone(&mut document), ["wo", "word", ""]);
    }

    #[test]
    fn discrete_edits_never_join() {
        let mut document = Document::new("");
        type_text(&mut document, "a");
        document.replace(1..1, "\n", EditKind::Discrete);
        document.replace(2..2, "\n", EditKind::Discrete);
        type_text(&mut document, "b");
        assert_eq!(undone(&mut document), ["a\n\n", "a\n", "a", ""]);
    }

    #[test]
    fn undo_and_redo_restore_text_and_selection() {
        let mut document = Document::new("one two");
        let word = Selection { anchor: 7, head: 4 };
        document.set_selection(word);
        document.replace(4..7, "2", EditKind::Typing);
        caret_at(&mut document, 0);

        let change = document.undo().unwrap();
        assert_eq!(document.text(), "one two");
        assert_eq!(document.selection(), word);
        assert_eq!(
            change,
            Change {
                start: 4,
                old_end: 5,
                new_end: 7
            }
        );

        document.redo().unwrap();
        assert_eq!(document.text(), "one 2");
        assert_eq!(document.selection(), Selection::caret(5));
        assert_eq!(document.redo(), None);
    }

    #[test]
    fn a_new_edit_discards_redo() {
        let mut document = Document::new("");
        type_text(&mut document, "a");
        document.undo();
        type_text(&mut document, "b");
        assert_eq!(document.redo(), None);
        assert_eq!(document.text(), "b");
    }

    #[test]
    fn a_composition_undoes_as_one_step() {
        let mut document = Document::new("");
        type_text(&mut document, "x");
        document.begin_group();
        document.replace(1..1, "k", EditKind::Typing);
        document.replace(1..2, "か", EditKind::Typing);
        document.replace(1..2, "仮名", EditKind::Discrete);
        document.end_group();
        type_text(&mut document, "y");
        assert_eq!(undone(&mut document), ["x仮名", "x", ""]);
    }

    #[test]
    fn a_cancelled_composition_leaves_no_step_and_keeps_redo() {
        let mut document = Document::new("");
        type_text(&mut document, "a b");
        document.undo();
        document.begin_group();
        document.replace(2..2, "k", EditKind::Typing);
        document.replace(2..3, "", EditKind::Deleting);
        document.end_group();
        document.redo().unwrap();
        assert_eq!(document.text(), "a b");
        assert_eq!(undone(&mut document), ["a ", ""]);
    }

    #[test]
    fn undo_during_a_composition_removes_the_composition() {
        let mut document = Document::new("a");
        document.begin_group();
        document.replace(1..1, "k", EditKind::Typing);
        document.undo().unwrap();
        assert_eq!(document.text(), "a");
        assert_eq!(document.undo(), None);
    }

    #[test]
    fn an_empty_edit_is_no_step() {
        let mut document = Document::new("a");
        document.replace(0..0, "", EditKind::Deleting);
        assert_eq!(document.undo(), None);
    }

    #[test]
    fn undo_reports_a_tight_change_in_a_long_note() {
        let line = "Zeile mit Umlauten: äöü, und 仮名.\n";
        let mut document = Document::new(&line.repeat(20_000));
        let at = document.text().line_to_char(10_000);
        document.replace(at..at, "neu ", EditKind::Discrete);
        assert_eq!(
            document.undo(),
            Some(Change {
                start: at,
                old_end: at + 4,
                new_end: at
            })
        );
        assert_eq!(
            document.redo(),
            Some(Change {
                start: at,
                old_end: at,
                new_end: at + 4
            })
        );
    }

    #[test]
    fn undo_reports_whole_chars_when_only_some_bytes_differ() {
        for (old, new) in [("xéy", "xèy"), ("xéy", "x©y"), ("aaa", "aa")] {
            let mut document = Document::new(old);
            document.replace(0..3, new, EditKind::Discrete);
            let change = document.undo().unwrap();
            let rebuilt = {
                let mut rope = Rope::from_str(new);
                rope.remove(change.start..change.old_end);
                let inserted = document.text().slice(change.start..change.new_end);
                rope.insert(change.start, &inserted.to_string());
                rope
            };
            assert_eq!(rebuilt, old);
            assert!(change.new_end - change.start <= 1, "{old} {new} {change:?}");
        }
    }

    #[test]
    fn selections_are_clamped_to_the_text() {
        let mut document = Document::new("abc");
        document.set_selection(Selection {
            anchor: 1,
            head: 99,
        });
        assert_eq!(document.selection(), Selection { anchor: 1, head: 3 });
    }

    #[test]
    fn graphemes_are_what_a_reader_sees_as_one_character() {
        let clusters = ["a", "👩‍👩‍👧", "\n", "🇩🇪", "🇫🇷", "u\u{308}", "\n", "\n", "각"];
        let document = Document::new(&clusters.concat());
        let mut stops = vec![0];
        for cluster in clusters {
            stops.push(stops.last().unwrap() + cluster.chars().count());
        }
        for pair in stops.windows(2) {
            assert_eq!(document.next_grapheme(pair[0]), pair[1]);
            assert_eq!(document.prev_grapheme(pair[1]), pair[0]);
        }
        let end = document.text().len_chars();
        assert_eq!(document.prev_grapheme(0), 0);
        assert_eq!(document.next_grapheme(end), end);
    }

    #[test]
    fn graphemes_stay_whole_in_a_very_long_line() {
        let family = "👩‍👩‍👧";
        let count = 2_000;
        let document = Document::new(&family.repeat(count));
        let size = family.chars().count();
        let mut at = 0;
        for i in 1..=count {
            at = document.next_grapheme(at);
            assert_eq!(at, i * size);
        }
        for i in (0..count).rev() {
            at = document.prev_grapheme(at);
            assert_eq!(at, i * size);
        }
    }

    fn word_stops(text: &str) -> Vec<usize> {
        let document = Document::new(text);
        let end = document.text().len_chars();
        let mut forward = vec![0];
        while *forward.last().unwrap() < end {
            forward.push(document.next_word(*forward.last().unwrap()));
        }
        let mut backward = vec![end];
        while *backward.last().unwrap() > 0 {
            backward.push(document.prev_word(*backward.last().unwrap()));
        }
        assert_eq!(document.next_word(end), end);
        assert_eq!(document.prev_word(0), 0);
        backward.reverse();
        assert_eq!(forward, backward);
        forward
    }

    #[test]
    fn words_stop_at_their_start_and_at_line_ends() {
        assert_eq!(word_stops("die küche  ist"), [0, 4, 11, 14]);
        assert_eq!(word_stops("don't... stop"), [0, 5, 9, 13]);
        assert_eq!(word_stops("one\n\ntwo"), [0, 3, 4, 5, 8]);
        assert_eq!(word_stops("end  "), [0, 5]);
    }

    #[test]
    fn moving_a_word_from_inside_it() {
        let document = Document::new("die küche ist");
        assert_eq!(document.prev_word(7), 4);
        assert_eq!(document.next_word(7), 10);
    }

    #[test]
    fn double_click_finds_the_word() {
        let document = Document::new("die küche, ja\n\n");
        let word = |at| document.text().slice(document.word_at(at)).to_string();
        assert_eq!(word(4), "küche");
        assert_eq!(word(6), "küche");
        assert_eq!(word(9), "küche");
        assert_eq!(word(13), "ja");
        assert_eq!(word(14), "");
    }

    #[test]
    fn line_ranges_leave_out_the_newline() {
        let document = Document::new("ab\n\ncde");
        assert_eq!(document.line_range(0), 0..2);
        assert_eq!(document.line_range(1), 3..3);
        assert_eq!(document.line_range(2), 4..7);
        assert_eq!(Document::new("a\n").line_range(1), 2..2);
    }

    #[test]
    fn counting_words() {
        let count = |text| Document::new(text).word_count();
        assert_eq!(count(""), 0);
        assert_eq!(count("# Einkauf\n\n- [ ] Milch, don't forget\n"), 4);
    }
}
