//! What each line of a note looks like, and a note's title, hashtags and links. Every range is in
//! bytes.
//!
//! The look of a line depends on that line alone, except that nothing in a code block is Markdown.
//! [`code_blocks`] finds those.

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
    /// The hashtags with their `#`, which can lie in bold text.
    pub tags: Vec<Range<usize>>,
    /// The titles between `[[` and `]]`.
    pub links: Vec<Range<usize>>,
}

impl Line {
    pub fn parse(line: &str) -> Self {
        let (block, body) = block(line);
        Self {
            block,
            body,
            spans: bold(line, body),
            tags: tags_in_line(line, body).collect(),
            links: links_in_line(line).collect(),
        }
    }
}

/// The line with spaces in place of everything that is not prose: symbols, code, hashtags, links,
/// addresses, and names such as `main.rs` or `F12`. It has as many bytes as the line.
pub fn prose(line: &str) -> String {
    let prose = blank_out(line, not_prose(line));
    let names = words(&prose)
        .filter(|(_, word)| is_name(word))
        .map(|(start, word)| start..start + word.len())
        .collect();
    blank_out(&prose, names)
}

/// The parts of a line that are symbols, code, hashtags, links or addresses.
fn not_prose(line: &str) -> Vec<Range<usize>> {
    let parsed = Line::parse(line);
    let mut hidden = parsed.tags;
    hidden.push(0..parsed.body);
    for (range, style) in parsed.spans {
        if style == Style::Symbol {
            hidden.push(range);
        }
    }
    let mut at = parsed.body;
    while let Some(char) = char_at(line, at) {
        let start = at;
        at = match char {
            '\\' => after_escape(line, at),
            '`' => after_code(line, at),
            '[' if line[at..].starts_with("[[") => after_link(line, at),
            '[' if after_link(line, at) > at + 1 => {
                // The text of [a link](address) is prose.
                let end = after_link(line, at);
                let middle = line[at..end].find("](").map_or(at, |middle| at + middle);
                hidden.push(middle..end);
                at + 1
            }
            _ => {
                at += char.len_utf8();
                continue;
            }
        };
        hidden.push(start..at);
    }
    hidden
}

/// The text with a space in place of every byte in `hidden`.
fn blank_out(text: &str, hidden: Vec<Range<usize>>) -> String {
    let mut bytes = text.as_bytes().to_vec();
    for range in hidden {
        bytes[range].fill(b' ');
    }
    String::from_utf8(bytes).unwrap_or_default()
}

/// The words of a text, each with where it starts.
fn words(text: &str) -> impl Iterator<Item = (usize, &str)> {
    let mut next = 0;
    text.split_inclusive(char::is_whitespace).map(move |word| {
        let start = next;
        next += word.len();
        (start, word.trim_end())
    })
}

/// Whether a dictionary cannot know this word, such as an address, a file or a number.
fn is_name(word: &str) -> bool {
    let word = word.trim_matches(|char: char| !char.is_alphanumeric());
    let dot_inside = word.trim_end_matches('.').contains('.');
    let has_digit = word.contains(|char: char| char.is_ascii_digit());
    dot_inside || has_digit || word.contains("://") || word.contains(['@', '\\', '_'])
}

/// The first heading, without its symbols. Headings in code blocks do not count.
pub fn title<L: AsRef<str>>(lines: impl IntoIterator<Item = L>) -> Option<String> {
    let mut code = CodeBlocks::default();
    lines.into_iter().find_map(|line| {
        let line = line.as_ref().trim_end_matches(['\r', '\n']);
        if code.contain(line) {
            return None;
        }
        let parsed = Line::parse(line);
        if !matches!(parsed.block, Block::Heading(_)) {
            return None;
        }
        let title = without_symbols(line, &parsed);
        let title = title.trim();
        (!title.is_empty()).then(|| title.to_owned())
    })
}

/// The body of a line, without the symbols around bold text.
fn without_symbols(line: &str, parsed: &Line) -> String {
    let mut text = String::new();
    let mut at = parsed.body;
    for (range, style) in &parsed.spans {
        if *style == Style::Symbol {
            text += &line[at..range.start];
            at = range.end;
        }
    }
    text + &line[at..]
}

/// The first words of a note, for one without a heading.
pub fn first_words<L: AsRef<str>>(lines: impl IntoIterator<Item = L>) -> Option<String> {
    const LONGEST: usize = 50;
    lines.into_iter().find_map(|line| {
        let line = line.as_ref();
        let mut words = String::new();
        for word in line[Line::parse(line).body..].split_whitespace() {
            if !words.is_empty() && words.chars().count() + 1 + word.chars().count() > LONGEST {
                break;
            }
            if !words.is_empty() {
                words.push(' ');
            }
            words += word;
        }
        (!words.is_empty()).then_some(words)
    })
}

/// The hashtags with their `#`, outside of code and links.
pub fn tags(text: &str) -> Vec<Range<usize>> {
    lines_outside_code(text)
        .flat_map(|(start, line)| {
            let in_line = tags_in_line(line, block(line).1);
            in_line.map(move |range| start + range.start..start + range.end)
        })
        .collect()
}

/// Hashtags match as a whole, ignoring capitals. This is the form that they are compared in.
pub fn tag_id(name: &str) -> String {
    name.to_lowercase()
}

/// Whether `name` can follow a `#`.
pub fn is_tag_name(name: &str) -> bool {
    !name.is_empty() && tag_length(name) == name.len()
}

fn tags_in_line(line: &str, body: usize) -> impl Iterator<Item = Range<usize>> {
    let mut at = body;
    std::iter::from_fn(move || {
        while let Some(char) = char_at(line, at) {
            let start = at;
            at = match char {
                '\\' => after_escape(line, at),
                '`' => after_code(line, at),
                '[' => after_link(line, at),
                _ => at + char.len_utf8(),
            };
            if char != '#' || !can_precede_tag(line[..start].chars().next_back()) {
                continue;
            }
            let length = tag_length(&line[at..]);
            if length > 0 {
                at += length;
                return Some(start..at);
            }
        }
        None
    })
}

/// In a word or an address such as example.com/#top, a `#` starts no hashtag.
fn can_precede_tag(char: Option<char>) -> bool {
    char.is_none_or(|char| char.is_whitespace() || "(*_\"'\u{201c}\u{201e}\u{2018}".contains(char))
}

/// The length of the hashtag at the start of `text`, or 0. The first character is a letter.
fn tag_length(text: &str) -> usize {
    if !text.starts_with(char::is_alphabetic) {
        return 0;
    }
    let belongs = |char: char| {
        // Some programs write ü as u and a combining mark.
        let combines = ('\u{300}'..='\u{36f}').contains(&char);
        char.is_alphanumeric() || combines || char == '-' || char == '_'
    };
    let end = text.find(|char| !belongs(char)).unwrap_or(text.len());
    text[..end].trim_end_matches(['-', '_']).len()
}

/// Skips `[[a link]]` and `[a link](address)`, or only the bracket if it is neither.
fn after_link(line: &str, open: usize) -> usize {
    let rest = &line[open..];
    if rest.starts_with("[[") {
        return rest.find("]]").map_or(open + 2, |close| open + close + 2);
    }
    let address = rest.find("](").and_then(|middle| {
        let close = rest[middle..].find(')')?;
        Some(open + middle + close + 1)
    });
    address.unwrap_or(open + 1)
}

/// The code blocks between ``` or ~~~, as ranges of lines that include those two.
pub fn code_blocks<L: AsRef<str>>(lines: impl IntoIterator<Item = L>) -> Vec<Range<usize>> {
    let mut code = CodeBlocks::default();
    let mut blocks: Vec<Range<usize>> = Vec::new();
    for (number, line) in lines.into_iter().enumerate() {
        let was_open = code.open.is_some();
        if code.contain(line.as_ref()) {
            match blocks.last_mut() {
                Some(block) if was_open => block.end = number + 1,
                _ => blocks.push(number..number + 1),
            }
        }
    }
    blocks
}

/// Whether the line can start or end a code block.
pub fn is_fence(line: &str) -> bool {
    let line = line.trim_start();
    line.starts_with("```") || line.starts_with("~~~")
}

/// Titles match as a whole, ignoring capitals.
pub fn same_title(a: &str, b: &str) -> bool {
    title_id(a) == title_id(b)
}

/// The form in which titles are compared.
pub fn title_id(title: &str) -> String {
    title.trim().to_lowercase()
}

/// The titles between `[[` and `]]`, outside of code.
pub fn links(text: &str) -> Vec<Range<usize>> {
    lines_outside_code(text)
        .flat_map(|(start, line)| {
            links_in_line(line).map(move |range| start + range.start..start + range.end)
        })
        .collect()
}

/// The lines that belong to no code block, each with where it starts.
fn lines_outside_code(text: &str) -> impl Iterator<Item = (usize, &str)> {
    let mut code = CodeBlocks::default();
    let mut next = 0;
    text.split_inclusive('\n').filter_map(move |line| {
        let start = next;
        next += line.len();
        (!code.contain(line)).then_some((start, line))
    })
}

/// What was typed of a link that is still open at the end of `line`.
pub fn open_link(line: &str) -> Option<&str> {
    let mut at = 0;
    while let Some(char) = char_at(line, at) {
        at = match char {
            '\\' => after_escape(line, at),
            '`' => after_code(line, at),
            '[' if line[at..].starts_with("[[") => {
                let typed = &line[at + 2..];
                if !typed.contains(['[', ']']) {
                    return Some(typed);
                }
                after_link(line, at).max(at + 1)
            }
            _ => at + char.len_utf8(),
        };
    }
    None
}

fn links_in_line(line: &str) -> impl Iterator<Item = Range<usize>> {
    let mut at = 0;
    std::iter::from_fn(move || {
        while let Some(char) = char_at(line, at) {
            at = match char {
                '\\' => after_escape(line, at),
                '`' => after_code(line, at),
                '[' if line[at..].starts_with("[[") => {
                    let start = at + 2;
                    let Some(length) = line[start..].find("]]") else {
                        at = line.len();
                        return None;
                    };
                    let title = &line[start..start + length];
                    // In [[a [[b]] only b is a title.
                    if title.contains('[') {
                        at += 1;
                        continue;
                    }
                    at = start + length + 2;
                    if title.trim().is_empty() {
                        continue;
                    }
                    return Some(start..start + length);
                }
                _ => at + char.len_utf8(),
            };
        }
        None
    })
}

/// Follows the code blocks between ``` or ~~~ from the first line of a note on.
#[derive(Default)]
struct CodeBlocks {
    open: Option<(char, usize)>,
}

impl CodeBlocks {
    /// Whether the next line belongs to a code block. The lines around the code do too.
    fn contain(&mut self, line: &str) -> bool {
        let line = line.trim();
        let symbol = if line.starts_with('~') { '~' } else { '`' };
        let length = run(line, 0, symbol);
        match self.open {
            Some((open, least)) => {
                if symbol == open && length >= least && length == line.len() {
                    self.open = None;
                }
                true
            }
            None if length >= 3 && !line[length..].contains('`') => {
                self.open = Some((symbol, length));
                true
            }
            None => false,
        }
    }
}

/// What kind of line this is, and where its body starts.
fn block(line: &str) -> (Block, usize) {
    heading(line)
        .or_else(|| task(line))
        .or_else(|| item(line))
        .unwrap_or((Block::Text, 0))
}

/// `# A heading`, with up to six symbols.
fn heading(line: &str) -> Option<(Block, usize)> {
    let hashes = run(line, 0, '#');
    let level = u8::try_from(hashes)
        .ok()
        .filter(|level| (1..=6).contains(level))?;
    let has_space = line[hashes..].starts_with(' ');
    has_space.then_some((Block::Heading(level), hashes + 1))
}

/// `- [ ] a task`, or the same without the bullet.
fn task(line: &str) -> Option<(Block, usize)> {
    let start = indentation(line);
    let brackets = after_bullet(line, start).unwrap_or(start);
    let done = match line.get(brackets..brackets + 4)? {
        "[ ] " => false,
        "[x] " | "[X] " => true,
        _ => return None,
    };
    let state = brackets + 1;
    Some((Block::Task(Task { start, state, done }), brackets + 4))
}

/// `- an item`, or a numbered one such as `1. an item`.
fn item(line: &str) -> Option<(Block, usize)> {
    let start = indentation(line);
    let body = after_bullet(line, start).or_else(|| after_number(line, start))?;
    Some((Block::Item, body))
}

fn indentation(line: &str) -> usize {
    line.len() - line.trim_start_matches([' ', '\t']).len()
}

fn after_bullet(line: &str, start: usize) -> Option<usize> {
    let rest = line[start..].strip_prefix(['-', '*', '+'])?;
    rest.starts_with(' ').then_some(start + 2)
}

fn after_number(line: &str, start: usize) -> Option<usize> {
    let digits = line[start..].bytes().take_while(u8::is_ascii_digit).count();
    let end = start + digits;
    let has_mark = line[end..].starts_with(". ") || line[end..].starts_with(") ");
    ((1..=9).contains(&digits) && has_mark).then_some(end + 2)
}

/// Finds `**bold**` and `__bold__` outside of `code`.
fn bold(line: &str, body: usize) -> Vec<(Range<usize>, Style)> {
    let mut spans = Vec::new();
    let mut at = body;
    while let Some(char) = char_at(line, at) {
        at = match char {
            '\\' => after_escape(line, at),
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
    while let Some(char) = char_at(line, at) {
        at = match char {
            '\\' => after_escape(line, at),
            '`' => after_code(line, at),
            _ if char == symbol => {
                let end = at + run(line, at, symbol);
                let closes = end - at >= mark.len()
                    && !line[..at].ends_with(char::is_whitespace)
                    && !in_word(char_at(line, end));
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

/// The character that starts at byte `at`. `None` at the end of the line.
fn char_at(line: &str, at: usize) -> Option<char> {
    line[at..].chars().next()
}

/// Skips a backslash and the character that it escapes.
fn after_escape(line: &str, at: usize) -> usize {
    at + 1 + char_at(line, at + 1).map_or(0, char::len_utf8)
}

/// How many times `symbol` stands there in a row.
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

    #[test]
    fn prose_leaves_out_what_no_dictionary_knows() {
        for (line, expected) in [
            ("## Grüße **an** alle", "   Grüße   an   alle"),
            ("- [ ] Milch #einkauf kaufen", "      Milch          kaufen"),
            ("siehe [[Mein Plan]] dazu", "siehe               dazu"),
            ("run `carg tset` now", "run             now"),
            (
                "[der Text](https://a.de/x) hier",
                " der Text                  hier",
            ),
            ("in main.rs, F12 und a@b.de.", "in              und        "),
            ("snake_case und __fett__", "           und   fett  "),
            ("Ende. Neuer Satz", "Ende. Neuer Satz"),
            ("", ""),
        ] {
            let prose = prose(line);
            assert_eq!(prose, expected);
            assert_eq!(prose.len(), line.len());
        }
    }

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
    fn the_title_is_the_first_heading() {
        let title = |text: &str| title(text.lines());
        assert_eq!(
            title("a\n#\n# \n## **Two** __b__ \n# One"),
            Some("Two b".into())
        );
        assert_eq!(title("```sh\n# no\n```\n# yes\r"), Some("yes".into()));
        assert_eq!(title("~~~\n```\n# no\n~~~\n# yes"), Some("yes".into()));
        assert_eq!(title("```\n# never closed"), None);
        assert_eq!(title("#tag\ntext"), None);
    }

    #[test]
    fn the_first_words_stand_in_for_a_title() {
        let words = |text: &str| first_words(text.lines());
        assert_eq!(
            words("\n  \n- [ ] ask  Jonas\nmore"),
            Some("ask Jonas".into())
        );
        let long = "Ask Jonas if the shelf brackets hold 20 kg, and whether he can come";
        let short = "Ask Jonas if the shelf brackets hold 20 kg, and";
        assert_eq!(words(long), Some(short.into()));
        assert_eq!(words(&"x".repeat(80)).unwrap().len(), 80);
        assert_eq!(words(" \n"), None);
    }

    #[test]
    fn links_are_found_outside_of_code() {
        let found = |text: &str| -> Vec<String> {
            let ranges = links(text).into_iter();
            ranges.map(|range| text[range].to_owned()).collect()
        };
        assert_eq!(found("ü [[A b]] and [[C]]\r\n[[D]]"), ["A b", "C", "D"]);
        assert_eq!(found("[[a [[b]] [x] [[]] [[ ]] [[c"), ["b"]);
        assert_eq!(
            found("`[[a]]` \\[[b]] [[c]]\n```\n[[d]]\n```\n[[e]]"),
            ["c", "e"]
        );
        assert!(same_title(" Küche", "KÜCHE "));
    }

    #[test]
    fn a_hashtag_is_a_hash_and_a_word() {
        let found = |text: &str| -> Vec<String> {
            let ranges = tags(text).into_iter();
            ranges.map(|range| text[range].to_owned()).collect()
        };
        assert_eq!(
            found("#küche and (#a-b_2). #Ärger!"),
            ["#küche", "#a-b_2", "#Ärger"]
        );
        assert_eq!(
            found("# Title #one\n- [ ] **#two**\n__#three__"),
            ["#one", "#two", "#three"]
        );
        assert_eq!(found("#ku\u{308}che"), ["#ku\u{308}che"]);
        for text in ["# word", "#1", "a#b", "##two", "\\#no", "#", "#-a", "C# is"] {
            assert!(found(text).is_empty(), "{text:?}");
        }
        assert!(is_tag_name("küche") && !is_tag_name("two words") && !is_tag_name(""));
    }

    #[test]
    fn a_link_is_open_until_its_brackets_close() {
        assert_eq!(open_link("see [[Fl"), Some("Fl"));
        assert_eq!(open_link("[[a]] and [["), Some(""));
        assert_eq!(open_link("[[a [[b"), Some("b"));
        for line in ["[[a]]", "[a", "`[[a`", "\\[[a", "[[a]", ""] {
            assert_eq!(open_link(line), None, "{line:?}");
        }
    }

    #[test]
    fn code_and_links_have_no_hashtags() {
        let text = "`#no` [[a #no]] [a #no](b #no) https://example.com/#no\n```\n#no\n```\n\
            [ #yes ] [[ #too";
        let found: Vec<_> = tags(text).into_iter().map(|range| &text[range]).collect();
        assert_eq!(found, ["#yes", "#too"]);
    }

    #[test]
    fn code_blocks_are_found_by_their_lines() {
        let blocks = |text: &str| code_blocks(text.lines());
        assert_eq!(blocks("a\n```sh\n# b\n```\nc\n~~~\n~~~"), [1..4, 5..7]);
        assert_eq!(blocks("```\na\n```\n```\nb"), [0..3, 3..5]);
        assert!(blocks("a\n`b`\n").is_empty());
        assert!(is_fence("  ```sh") && is_fence("~~~~") && !is_fence("``a``"));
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

    #[test]
    fn prose_leaves_out_escapes_and_open_links_but_not_open_code() {
        for (line, expected) in [
            (r"ein \*Stern\* hier", "ein   Stern   hier"),
            ("offen `code", "offen  code"),
            ("offen [Text", "offen [Text"),
            ("zwei  Wörter\u{a0}main.rs", "zwei  Wörter\u{a0}       "),
        ] {
            assert_eq!(prose(line), expected);
        }
    }

    #[test]
    fn a_task_needs_its_whole_box() {
        for text in ["[ ]", "[y] a", "[ü] a"] {
            assert_eq!(block_and_body(text), (Block::Text, text));
        }
        for (line, body) in [
            ("- [ ]", "[ ]"),
            ("- [y] a", "[y] a"),
            ("1. [ ] a", "[ ] a"),
        ] {
            assert_eq!(block_and_body(line), (Block::Item, body));
        }
    }
}
