//! Where the text sits in the window: paragraph layouts, the scroll position, and conversions
//! between char offsets and points. Lengths are DIPs.
//!
//! Only paragraphs near the visible part are ever laid out, so nothing here may depend on the
//! height of the whole note.

use super::paragraph::{Face, Paragraph};
use super::search::{ROW_LINE, ROW_PADDING};
use crate::document::{Change, Document};
use crate::markdown;
use ropey::Rope;
use std::borrow::Cow;
use std::collections::HashMap;
use std::ops::{Range, RangeInclusive};
use windows::core::{Error, Result};
use windows_canvas::{Rect, Vector2};
use windows_text::{
    FontCollection, FontStyle, FontWeight, LineSpacing, TextFormat, TextLayout, Trimming,
    WordWrapping,
};

pub const LINE_HEIGHT: f32 = 30.0;
/// Between the footer and the left and right edge of the window.
pub const FOOTER_MARGIN: f32 = 28.0;
pub const FOOTER_HEIGHT: f32 = 20.0;
const CARET_WIDTH: f32 = 2.0;
/// Fluent's typeface, which comes with Windows 11, and what to use where it is missing.
const FAMILIES: [&str; 2] = ["Segoe UI Variable Text", "Segoe UI"];
/// The caret line stays at least this far from the top and bottom edge, clear of the chrome.
const CARET_MARGIN: f32 = 60.0;
/// Room left of the column that the longest heading marks need. More of it changes nothing.
const WIDEST_MARGIN: f32 = 100.0;
/// How far a selected line end reaches past the text, so that selected empty lines show.
const NEWLINE_WIDTH: f32 = 6.0;
/// Beyond either end of any visual line.
const FAR_AWAY: f32 = 1e6;
/// Paragraphs kept laid out on either side of the visible ones.
const KEPT_PARAGRAPHS: usize = 50;

#[derive(Clone)]
pub struct Fonts {
    pub body: Face,
    pub title: Face,
    pub heading: Face,
    pub query: Face,
    pub row: TextFormat,
    pub excerpt: TextFormat,
    pub date: TextFormat,
    pub footer: TextFormat,
}

impl Fonts {
    pub fn load() -> Result<Self> {
        let installed = FontCollection::system();
        let find = |family| {
            let face = installed.find(family, FontWeight::NORMAL, FontStyle::Normal)?;
            Some((family, face))
        };
        let (family, face) = FAMILIES
            .into_iter()
            .find_map(find)
            .ok_or_else(Error::empty)?;
        let metrics = face.metrics();
        let em = f32::from(metrics.design_units_per_em);
        let ascent = f32::from(metrics.ascent) / em;
        let descent = f32::from(metrics.descent) / em;
        // CSS centres the text in the line height, DirectWrite wants the baseline.
        let baseline =
            |size: f32, height: f32| (height - (ascent + descent) * size) / 2.0 + ascent * size;
        let format = |size: f32, height: f32| {
            let baseline = baseline(size, height);
            TextFormat::new(family, size)
                .with_line_spacing(LineSpacing::Uniform { height, baseline })
        };
        let face = |size, line_height, weight| Face {
            format: format(size, line_height).with_weight(weight),
            size,
            line_height,
            baseline: baseline(size, line_height),
        };
        let one_line = |size, height| {
            format(size, height)
                .with_word_wrapping(WordWrapping::NoWrap)
                .with_trimming(Trimming::Character)
        };
        Ok(Self {
            body: face(18.0, LINE_HEIGHT, FontWeight::NORMAL),
            title: face(28.0, 38.0, FontWeight::SEMI_BOLD),
            heading: face(20.0, 27.0, FontWeight::SEMI_BOLD),
            query: face(28.0, 38.0, FontWeight::NORMAL),
            row: one_line(18.0, ROW_LINE),
            excerpt: one_line(14.0, ROW_LINE),
            date: one_line(14.0, ROW_LINE),
            footer: one_line(14.0, FOOTER_HEIGHT),
        })
    }
}

/// A place in the note: `y` below the top of paragraph `line`.
#[derive(Clone, Copy, Debug, Default, PartialEq, PartialOrd)]
struct Spot {
    line: usize,
    y: f32,
}

/// At a soft wrap the same offset is the end of one visual line and the start of the next.
/// `upstream` means the end of the first one.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Caret {
    pub at: usize,
    pub upstream: bool,
}

impl Caret {
    /// At a soft wrap this is the start of the second line.
    pub fn new(at: usize) -> Self {
        Self {
            at,
            upstream: false,
        }
    }
}

pub struct Hit {
    pub chars: Range<usize>,
    /// The point lies on the character, not only near it.
    pub inside: bool,
    pub caret: Caret,
}

pub struct View {
    fonts: Fonts,
    /// Shows a search instead of a note, so without Markdown.
    is_query: bool,
    /// In the small window of a quick note.
    is_quick: bool,
    /// The lines in code blocks, which show no Markdown.
    code: Vec<Range<usize>>,
    size: Vector2,
    scale: f32,
    paragraphs: HashMap<usize, Paragraph>,
    /// What is drawn at the top margin. Never a position from the start of the note, because
    /// that would need the height of everything above.
    scroll: Spot,
}

impl View {
    pub fn new(fonts: Fonts) -> Self {
        Self {
            fonts,
            is_query: false,
            is_quick: false,
            code: Vec::new(),
            size: Vector2 { x: 0.0, y: 0.0 },
            scale: 1.0,
            paragraphs: HashMap::new(),
            scroll: Spot::default(),
        }
    }

    pub fn for_quick_note(fonts: Fonts) -> Self {
        Self {
            is_quick: true,
            ..Self::new(fonts)
        }
    }

    /// For the query of a search, in the same place as the note.
    pub fn for_query(&self) -> Self {
        Self {
            is_query: true,
            size: self.size,
            scale: self.scale,
            ..Self::new(self.fonts.clone())
        }
    }

    pub fn resize(&mut self, doc: &Document, size: Vector2, scale: f32) {
        let room = (self.column(), self.margin());
        self.size = size;
        self.scale = scale;
        if (self.column(), self.margin()) != room {
            self.paragraphs.clear();
        }
        self.scroll_by(doc, 0.0);
    }

    pub fn fonts(&self) -> &Fonts {
        &self.fonts
    }

    pub fn size(&self) -> Vector2 {
        self.size
    }

    pub fn scale(&self) -> f32 {
        self.scale
    }

    /// Rounds to a whole number of physical pixels.
    pub fn snap(&self, dips: f32) -> f32 {
        (dips * self.scale).round() / self.scale
    }

    fn narrow(&self) -> bool {
        self.size.x < 700.0
    }

    fn top(&self) -> f32 {
        if self.is_quick {
            36.0
        } else if self.narrow() {
            64.0
        } else {
            104.0
        }
    }

    fn column(&self) -> f32 {
        if self.narrow() {
            (self.size.x - 2.0 * 32.0).max(1.0)
        } else {
            620.0
        }
    }

    fn left(&self) -> f32 {
        self.snap((self.size.x - self.column()) / 2.0)
    }

    /// What heading marks may use left of the column. In a narrow window they stay in it.
    fn margin(&self) -> f32 {
        if self.narrow() {
            0.0
        } else {
            self.left().min(WIDEST_MARGIN)
        }
    }

    pub fn text_area(&self) -> Rect {
        Rect::from_xywh(self.left(), self.top(), self.column(), self.size.y)
    }

    fn paragraph(&mut self, doc: &Document, line: usize) -> &Paragraph {
        let (column, margin) = (self.column(), self.margin());
        let code = self.is_code(line);
        self.paragraphs.entry(line).or_insert_with(|| {
            let text = String::from(doc.text().slice(doc.line_range(line)));
            if self.is_query {
                Paragraph::query(&text, &self.fonts.query, column)
            } else if code {
                Paragraph::plain(&text, &self.fonts.body, column)
            } else {
                Paragraph::new(&text, &self.fonts, column, margin)
            }
        })
    }

    /// Finds the code blocks of a note that is shown for the first time.
    pub fn note_opened(&mut self, text: &Rope) {
        self.code = markdown::code_blocks(text.lines().map(Cow::<str>::from));
        self.paragraphs.clear();
    }

    /// Whether `line` belongs to a code block.
    pub fn is_code(&self, line: usize) -> bool {
        self.code.iter().any(|block| block.contains(&line))
    }

    /// Drops the layouts that `change` made wrong and renumbers those after it.
    pub fn text_changed(&mut self, before: &Rope, after: &Rope, change: Change) {
        let first = before.char_to_line(change.start);
        let old_last = before.char_to_line(change.old_end);
        let new_last = after.char_to_line(change.new_end);
        self.paragraphs = std::mem::take(&mut self.paragraphs)
            .into_iter()
            .filter_map(|(line, paragraph)| {
                if line < first {
                    Some((line, paragraph))
                } else {
                    (line > old_last).then(|| (line - old_last + new_last, paragraph))
                }
            })
            .collect();
        if !self.is_query {
            self.update_code(before, first..=old_last, after, first..=new_last);
        }
        if self.scroll.line > old_last {
            self.scroll.line = self.scroll.line - old_last + new_last;
        } else if self.scroll.line > new_last {
            self.scroll = Spot {
                line: new_last,
                y: 0.0,
            };
        }
    }

    /// Finds the code blocks again if an edited line started or ended one, or could now.
    fn update_code(
        &mut self,
        before: &Rope,
        old_lines: RangeInclusive<usize>,
        after: &Rope,
        new_lines: RangeInclusive<usize>,
    ) {
        let (old_last, new_last) = (*old_lines.end(), *new_lines.end());
        let fences = |text: &Rope, mut lines: RangeInclusive<usize>| {
            lines.any(|line| markdown::is_fence(&Cow::<str>::from(text.line(line))))
        };
        if fences(before, old_lines) || fences(after, new_lines) {
            let code = markdown::code_blocks(after.lines().map(Cow::<str>::from));
            if code != self.code {
                self.code = code;
                self.paragraphs.clear();
            }
            return;
        }
        // The blocks are the same, but lines may have moved. The first and last line of a block
        // did not change, except that an open block ends with the note.
        for block in &mut self.code {
            if block.start > old_last {
                block.start = block.start - old_last + new_last;
            }
            if block.end > old_last {
                block.end = block.end - old_last + new_last;
            }
        }
    }

    /// The spot `by` below `from`, or the start or end of the note if that comes first.
    fn walk(&mut self, doc: &Document, from: Spot, by: f32) -> Spot {
        let last = doc.text().len_lines() - 1;
        let Spot { mut line, y } = from;
        let mut y = y + by;
        while y < 0.0 {
            if line == 0 {
                return Spot::default();
            }
            line -= 1;
            y += self.paragraph(doc, line).height;
        }
        loop {
            let height = self.paragraph(doc, line).height;
            if y < height {
                return Spot { line, y };
            }
            if line == last {
                return Spot { line, y: height };
            }
            y -= height;
            line += 1;
        }
    }

    /// The top left of a caret, relative to its paragraph.
    fn locate(&mut self, doc: &Document, caret: Caret) -> (Spot, f32) {
        let text = doc.text();
        let line = text.char_to_line(caret.at);
        let byte = text.char_to_byte(caret.at) - text.line_to_byte(line);
        let column = self.column();
        let Vector2 { x, y } = self.paragraph(doc, line).caret(byte, caret.upstream);
        // Spaces at a wrap hang past the column. The caret does not.
        (Spot { line, y }, x.min(column))
    }

    fn hit_spot(&mut self, doc: &Document, spot: Spot, x: f32) -> Hit {
        let paragraph = self.paragraph(doc, spot.line);
        let hit = paragraph.hit(Vector2 { x, y: spot.y });
        let start = doc.text().line_to_byte(spot.line);
        let char_at = |byte| doc.text().byte_to_char(start + byte);
        Hit {
            chars: char_at(hit.range.start)..char_at(hit.range.end),
            inside: hit.inside,
            caret: Caret {
                at: char_at(hit.caret),
                upstream: hit.upstream,
            },
        }
    }

    pub fn hit(&mut self, doc: &Document, point: Vector2) -> Hit {
        let spot = self.walk(doc, self.scroll, point.y - self.top());
        self.hit_spot(doc, spot, point.x - self.left())
    }

    /// The line whose checkbox is at `point`.
    pub fn checkbox_at(&mut self, doc: &Document, point: Vector2) -> Option<usize> {
        let spot = self.walk(doc, self.scroll, point.y - self.top());
        let x = point.x - self.left();
        let area = self.paragraph(doc, spot.line).checkbox()?.area;
        let near = area.left - 6.0 <= x && x < area.right + 6.0;
        (near && area.top - 6.0 <= spot.y && spot.y < area.bottom + 6.0).then_some(spot.line)
    }

    pub fn caret_x(&mut self, doc: &Document, caret: Caret) -> f32 {
        self.locate(doc, caret).1
    }

    /// The caret `by` below another one, near `x`.
    pub fn caret_below(&mut self, doc: &Document, caret: Caret, by: f32, x: f32) -> Caret {
        let (mut spot, _) = self.locate(doc, caret);
        spot.y += self.paragraph(doc, spot.line).line_height / 2.0;
        let spot = self.walk(doc, spot, by);
        self.hit_spot(doc, spot, x).caret
    }

    /// The caret one visual line up or down, near `x`. Lines differ in height.
    pub fn caret_in_next_line(
        &mut self,
        doc: &Document,
        caret: Caret,
        down: bool,
        x: f32,
    ) -> Caret {
        let (from, _) = self.locate(doc, caret);
        let last = doc.text().len_lines() - 1;
        let paragraph = self.paragraph(doc, from.line);
        let middle = from.y + paragraph.line_height / 2.0;
        let within = if down {
            paragraph.line_below(from.y)
        } else {
            paragraph.line_above(from.y)
        };
        let spot = match within {
            Some(y) => Spot { y, ..from },
            None if down && from.line < last => Spot {
                line: from.line + 1,
                y: 1.0,
            },
            None if !down && from.line > 0 => {
                let line = from.line - 1;
                let y = self.paragraph(doc, line).last_line();
                Spot { line, y }
            }
            None => Spot { y: middle, ..from },
        };
        self.hit_spot(doc, spot, x).caret
    }

    pub fn line_edge(&mut self, doc: &Document, caret: Caret, end: bool) -> Caret {
        let (mut spot, _) = self.locate(doc, caret);
        spot.y += self.paragraph(doc, spot.line).line_height / 2.0;
        self.hit_spot(doc, spot, if end { FAR_AWAY } else { -FAR_AWAY })
            .caret
    }

    /// How far PageUp and PageDown go: a window of text, less one line for orientation.
    pub fn page(&self) -> f32 {
        let lines = ((self.size.y - 2.0 * CARET_MARGIN) / LINE_HEIGHT).floor() - 1.0;
        lines.max(1.0) * LINE_HEIGHT
    }

    pub fn scroll_by(&mut self, doc: &Document, by: f32) {
        let scroll = self.walk(doc, self.scroll, by);
        self.scroll_to(doc, scroll);
    }

    fn scroll_to(&mut self, doc: &Document, scroll: Spot) {
        let line = doc.text().len_lines() - 1;
        let y = self.paragraph(doc, line).height - LINE_HEIGHT;
        let up = self.top() - self.size.y / 2.0;
        let furthest = self.walk(doc, Spot { line, y }, up);
        self.scroll = if scroll > furthest { furthest } else { scroll };
    }

    /// Scrolls just enough to bring the caret into view. Returns whether that moved the text.
    pub fn reveal(&mut self, doc: &Document, caret: Caret) -> bool {
        let (spot, _) = self.locate(doc, caret);
        let room_above = self.top() - CARET_MARGIN;
        let line_height = self.paragraph(doc, spot.line).line_height;
        let room_below = self.size.y - CARET_MARGIN - line_height - self.top();
        let caret_at_top = self.walk(doc, spot, room_above);
        let caret_at_bottom = self.walk(doc, spot, -room_below);
        let mut scroll = self.scroll;
        if scroll < caret_at_bottom {
            scroll = caret_at_bottom;
        }
        if scroll > caret_at_top {
            scroll = caret_at_top;
        }
        let before = self.scroll;
        self.scroll_to(doc, scroll);
        self.scroll != before
    }

    /// Whether both ends of `range` lie in paragraphs that are at least partly visible.
    pub fn reaches(&mut self, doc: &Document, range: &Range<usize>) -> bool {
        let first = doc.text().char_to_line(range.start);
        let last = doc.text().char_to_line(range.end);
        let visible = self.visible(doc);
        visible.first().is_some_and(|(line, _)| *line <= first)
            && visible.last().is_some_and(|(line, _)| *line >= last)
    }

    pub fn visible_lines(&mut self, doc: &Document) -> Vec<usize> {
        let visible = self.visible(doc);
        visible.into_iter().map(|(line, _)| line).collect()
    }

    /// The visible paragraphs with the y at which each starts.
    fn visible(&mut self, doc: &Document) -> Vec<(usize, f32)> {
        let mut line = self.scroll.line;
        let mut top = self.top() - self.scroll.y;
        while top > 0.0 && line > 0 {
            line -= 1;
            top -= self.paragraph(doc, line).height;
        }
        let mut visible = Vec::new();
        while top < self.size.y && line < doc.text().len_lines() {
            visible.push((line, top));
            top += self.paragraph(doc, line).height;
            line += 1;
        }
        visible
    }

    /// The y at which a paragraph starts. `None` when it is out of sight.
    fn top_of(&mut self, doc: &Document, line: usize) -> Option<f32> {
        let mut visible = self.visible(doc).into_iter();
        visible
            .find(|(number, _)| *number == line)
            .map(|(_, top)| top)
    }

    /// Calls `draw` for each visible paragraph, with its top left.
    pub fn draw_text(&mut self, doc: &Document, mut draw: impl FnMut(Vector2, &Paragraph)) {
        let x = self.left();
        let visible = self.visible(doc);
        for &(line, top) in &visible {
            let origin = Vector2 {
                x,
                y: self.snap(top),
            };
            draw(origin, self.paragraph(doc, line));
        }
        if let (Some((first, _)), Some((last, _))) = (visible.first(), visible.last()) {
            let kept = first.saturating_sub(KEPT_PARAGRAPHS)..=last + KEPT_PARAGRAPHS;
            self.paragraphs.retain(|line, _| kept.contains(line));
        }
    }

    /// The parts of `range` in visible paragraphs, one or more rectangles per visual line.
    pub fn range_rects(&mut self, doc: &Document, range: &Range<usize>) -> Vec<Rect> {
        let text = doc.text();
        let left = self.left();
        let mut rects = Vec::new();
        for (line, top) in self.visible(doc) {
            let top = self.snap(top);
            let chars = doc.line_range(line);
            if range.start > chars.end || range.end <= chars.start {
                continue;
            }
            let start = text.line_to_byte(line);
            let byte = |at: usize| text.char_to_byte(at) - start;
            let covered = range.start.max(chars.start)..range.end.min(chars.end);
            let paragraph = self.paragraph(doc, line);
            if !covered.is_empty() {
                let bounds = paragraph.rects(byte(covered.start)..byte(covered.end));
                rects.extend(bounds.iter().map(|rect| rect.offset(left, top)));
            }
            if range.end > chars.end {
                let Vector2 { x, y } = paragraph.caret(byte(chars.end), false);
                let newline = Rect::from_xywh(x, y, NEWLINE_WIDTH, paragraph.line_height);
                rects.push(newline.offset(left, top));
            }
        }
        rects
    }

    /// Where the errors of some visible lines are, given as bytes in each line.
    pub fn error_rects(
        &mut self,
        doc: &Document,
        lines: &[(usize, Vec<Range<usize>>)],
    ) -> Vec<Rect> {
        let left = self.left();
        let mut rects = Vec::new();
        for (line, top) in self.visible(doc) {
            let Some((_, errors)) = lines.iter().find(|(with_errors, _)| *with_errors == line)
            else {
                continue;
            };
            let top = self.snap(top);
            self.paragraph(doc, line);
            if let Some(paragraph) = self.paragraphs.get_mut(&line) {
                let found = paragraph.error_rects(errors).iter();
                rects.extend(found.map(|rect| rect.offset(left, top)));
            }
        }
        rects
    }

    /// The caret, centred in its line and between the characters. `None` when out of sight.
    pub fn caret_rect(&mut self, doc: &Document, caret: Caret) -> Option<Rect> {
        let (spot, x) = self.locate(doc, caret);
        let top = self.top_of(doc, spot.line)?;
        let paragraph = self.paragraph(doc, spot.line);
        let (line_height, height) = (paragraph.line_height, paragraph.caret_height);
        let left = self.snap(self.left() + x - CARET_WIDTH / 2.0);
        let y = self.snap(self.snap(top) + spot.y + (line_height - height) / 2.0);
        let width = self.snap(CARET_WIDTH).max(1.0 / self.scale);
        let rect = Rect::from_xywh(left, y, width, self.snap(height));
        (rect.bottom > 0.0 && rect.top < self.size.y).then_some(rect)
    }

    /// Where the rows of a search go: below the query, down to the footer.
    pub fn rows_area(&mut self, doc: &Document) -> Rect {
        let top = self.top() + self.paragraph(doc, 0).height + 26.0;
        Rect::new(
            self.left() - ROW_PADDING.x,
            top,
            self.left() + self.column() + ROW_PADDING.x,
            self.size.y - 52.0,
        )
    }

    /// Where text that follows the caret goes: its top left, the room up to the end of the
    /// column, and its font. `None` when out of sight.
    pub fn after_caret(&mut self, doc: &Document, caret: Caret) -> Option<(Rect, TextFormat)> {
        const CARET_ROOM: f32 = 2.0;
        let (spot, x) = self.locate(doc, caret);
        let top = self.top_of(doc, spot.line)?;
        let line = String::from(doc.text().slice(doc.line_range(spot.line)));
        let face = match markdown::Line::parse(&line).block {
            markdown::Block::Heading(1) => &self.fonts.title,
            markdown::Block::Heading(_) => &self.fonts.heading,
            _ => &self.fonts.body,
        };
        let x = x + CARET_ROOM;
        let room = (self.column() - x).max(1.0);
        let area = Rect::from_xywh(
            self.left() + x,
            self.snap(top) + spot.y,
            room,
            face.line_height,
        );
        let format = face
            .format
            .clone()
            .with_word_wrapping(WordWrapping::NoWrap)
            .with_trimming(Trimming::Character);
        Some((area, format))
    }

    /// The y at which the footer starts.
    pub fn footer_top(&self) -> f32 {
        self.size.y - 40.0
    }

    /// Where a text at the left end of the footer goes.
    pub fn footer_label(&self, label: &str) -> Rect {
        let room = (self.size.x - 2.0 * FOOTER_MARGIN).max(1.0);
        let layout = TextLayout::new(label, &self.fonts.footer, room, FOOTER_HEIGHT);
        let width = layout.metrics().width.min(room);
        Rect::from_xywh(FOOTER_MARGIN, self.footer_top(), width, FOOTER_HEIGHT)
    }
}
