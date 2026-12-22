//! What each line of a note looks like. Every range is in bytes of the line.
//!
//! A line is judged on its own, so an edit never changes how another line looks.

use std::ops::Range;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Block {
    Text,
    /// With its level, from 1 to 6.
    Heading(u8),
    Item,
    Task(Task),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Task {
    /// Where the `-` is, or the `[` without one. A checkbox is drawn in place of everything from
    /// here to the body.
    pub start: usize,
    /// The character between the brackets.
    pub state: usize,
    pub done: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Style {
    /// A Markdown symbol, which is dimmed.
    Symbol,
    Bold,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Line {
    pub block: Block,
    /// Where the text starts, after a heading's or list item's marker and one space.
    pub body: usize,
    /// In order and apart from each other, all of them in the body.
    pub spans: Vec<(Range<usize>, Style)>,
}

impl Line {
    pub fn parse(line: &str) -> Self {
        let (block, body) = block(line);
        Self {
            block,
            body,
            spans: bold(line, body),
        }
    }
}

fn block(line: &str) -> (Block, usize) {
    let bytes = line.as_bytes();
    let hashes = bytes.iter().take_while(|&&byte| byte == b'#').count();
    if (1..=6).contains(&hashes) && bytes.get(hashes) == Some(&b' ') {
        return (Block::Heading(hashes as u8), hashes + 1);
    }
    let start = line.len() - line.trim_start_matches([' ', '\t']).len();
    let item = &line[start..];
    let has_bullet = item.starts_with(['-', '*', '+']) && item[1..].starts_with(' ');
    let brackets = if has_bullet { start + 2 } else { start };
    let done = match line.get(brackets..brackets + 4) {
        Some("[ ] ") => Some(false),
        Some("[x] " | "[X] ") => Some(true),
        _ => None,
    };
    if let Some(done) = done {
        let state = brackets + 1;
        return (Block::Task(Task { start, state, done }), brackets + 4);
    }
    if has_bullet {
        return (Block::Item, start + 2);
    }
    let digits = item.bytes().take_while(u8::is_ascii_digit).count();
    let after = &item[digits..];
    if (1..=9).contains(&digits) && (after.starts_with(". ") || after.starts_with(") ")) {
        return (Block::Item, start + digits + 2);
    }
    (Block::Text, 0)
}

/// Finds `**bold**` and `__bold__` outside of `code`.
fn bold(line: &str, body: usize) -> Vec<(Range<usize>, Style)> {
    let mut spans = Vec::new();
    let mut at = body;
    while let Some(char) = line[at..].chars().next() {
        at = match char {
            '\\' => {
                let escaped = line[at + 1..].chars().next();
                at + 1 + escaped.map_or(0, char::len_utf8)
            }
            '`' => after_code(line, at),
            '*' | '_' => {
                let mark = if char == '*' { "**" } else { "__" };
                match closing(line, at, mark) {
                    Some(close) => {
                        spans.push((at..at + 2, Style::Symbol));
                        spans.push((at + 2..close, Style::Bold));
                        spans.push((close..close + 2, Style::Symbol));
                        close + 2
                    }
                    None => at + run(line, at, char),
                }
            }
            _ => at + char.len_utf8(),
        };
    }
    spans
}

/// Where the bold text that opens with `mark` at `open` closes again.
fn closing(line: &str, open: usize, mark: &str) -> Option<usize> {
    let symbol = mark.chars().next()?;
    let start = open + mark.len();
    // Names such as __init__ and snake__case are not bold inside a word.
    let in_word = |char: Option<char>| symbol == '_' && char.is_some_and(char::is_alphanumeric);
    if !line[open..].starts_with(mark)
        || line[start..].starts_with(char::is_whitespace)
        || in_word(line[..open].chars().next_back())
    {
        return None;
    }
    let mut at = start;
    while let Some(char) = line[at..].chars().next() {
        at = match char {
            '\\' => {
                let escaped = line[at + 1..].chars().next();
                at + 1 + escaped.map_or(0, char::len_utf8)
            }
            '`' => after_code(line, at),
            _ if char == symbol => {
                let end = at + run(line, at, symbol);
                let closes = end - at >= mark.len()
                    && !line[..at].ends_with(char::is_whitespace)
                    && !in_word(line[end..].chars().next());
                // The outer two of ***both*** belong to the bold text.
                let close = end - mark.len();
                if closes && close > start {
                    return Some(close);
                }
                end
            }
            _ => at + char.len_utf8(),
        };
    }
    None
}

fn run(line: &str, at: usize, symbol: char) -> usize {
    line[at..].len() - line[at..].trim_start_matches(symbol).len()
}

/// Skips `code`, or only the backticks if nothing closes them.
fn after_code(line: &str, open: usize) -> usize {
    let ticks = run(line, open, '`');
    let start = open + ticks;
    let mut at = start;
    while let Some(next) = line[at..].find('`') {
        let close = at + next;
        let end = close + run(line, close, '`');
        if end - close == ticks {
            return end;
        }
        at = end;
    }
    start
}

#[cfg(test)]
mod tests {
    use super::*;

    fn block_and_body(line: &str) -> (Block, &str) {
        let parsed = Line::parse(line);
        (parsed.block, &line[parsed.body..])
    }
    fn bold_parts(line: &str) -> Vec<&str> {
        let spans = Line::parse(line).spans;
        let bold = spans.into_iter().filter(|(_, style)| *style == Style::Bold);
        bold.map(|(range, _)| &line[range]).collect()
    }

    #[test]
    fn a_heading_needs_a_space_after_its_marks() {
        assert_eq!(block_and_body("# Title"), (Block::Heading(1), "Title"));
        assert_eq!(block_and_body("###### Küche"), (Block::Heading(6), "Küche"));
        assert_eq!(block_and_body("## "), (Block::Heading(2), ""));
        for text in ["#tag", "#", "####### seven", " # indented", "", "C# is"] {
            assert_eq!(block_and_body(text), (Block::Text, text));
        }
    }

    #[test]
    fn lists_have_bullets_or_numbers() {
        for line in ["- a", "* a", "+ a", "  - a", "\t- a", "1. a", "12) a"] {
            assert_eq!(block_and_body(line), (Block::Item, "a"), "{line:?}");
        }
        for text in [
            "-a",
            "-",
            "1.a",
            "2026-12-21",
            "**bold** start",
            "1234567890. a",
        ] {
            assert_eq!(block_and_body(text), (Block::Text, text));
        }
    }

    #[test]
    fn a_task_knows_where_its_state_is() {
        for (line, done) in [
            ("- [ ] milk", false),
            ("  * [x] milk", true),
            ("\t+ [X] milk", true),
            ("[ ] milk", false),
            ("  [x] milk", true),
        ] {
            let (block, body) = block_and_body(line);
            let Block::Task(task) = block else {
                panic!("{line:?} is {block:?}");
            };
            assert_eq!((task.done, body), (done, "milk"));
            let state = &line[task.state..=task.state];
            assert_eq!(state != " ", done);
        }
        // While it is being typed it is still a list item.
        for line in ["- [ ]", "- [] a", "- [y] a", "- [ä] a", "- [ ]a"] {
            assert_eq!(block_and_body(line).0, Block::Item, "{line:?}");
        }
        for text in [
            "[ ]",
            "[x](https://example.com)",
            "a [x] b",
            "\\[ ] a",
            "[] a",
        ] {
            assert_eq!(block_and_body(text), (Block::Text, text));
        }
    }

    #[test]
    fn bold_text_lies_between_two_pairs_of_marks() {
        assert_eq!(bold_parts("a **b c** d __e__"), ["b c", "e"]);
        assert_eq!(bold_parts("- [ ] **ü**ber"), ["ü"]);
        assert_eq!(bold_parts("***both***"), ["*both*"]);
        assert_eq!(bold_parts("**a `**` b**"), ["a `**` b"]);
        let symbols = Line::parse("**b**").spans;
        assert_eq!(symbols[0], (0..2, Style::Symbol));
        assert_eq!(symbols[2], (3..5, Style::Symbol));
    }

    #[test]
    fn other_stars_and_underscores_are_plain_text() {
        for line in [
            "2 ** 3 ** 4",
            "**open",
            "****",
            "**",
            "*italic*",
            "`**code**`",
            "\\**no**",
            "**no\\**",
            "a__init__b",
            "snake__case__name",
            "** a**",
            "\\",
        ] {
            assert!(bold_parts(line).is_empty(), "{line:?}");
        }
    }
}
