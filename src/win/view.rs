//! Where the text sits in the window: paragraph layouts, the scroll position, and conversions
//! between char offsets and points. Lengths are DIPs.
//!
//! Only paragraphs near the visible part are ever laid out, so nothing here may depend on the
//! height of the whole note.

use crate::document::{Change, Document};
use ropey::Rope;
use std::collections::HashMap;
use std::ops::Range;
use windows::core::{Error, Result};
use windows_canvas::{Rect, Vector2};
use windows_text::{
    FontCollection, FontFallback, FontStyle, FontWeight, LineSpacing, TextFormat, TextLayout,
    Trimming, WordWrapping,
};

pub const LINE_HEIGHT: f32 = 30.0;
const CARET: Vector2 = Vector2 { x: 2.0, y: 24.0 };
const FAMILY: &str = "Atkinson Hyperlegible Next";
/// The caret line stays at least this far from the top and bottom edge, clear of the chrome.
const CARET_MARGIN: f32 = 60.0;
/// How far a selected line end reaches past the text, so that selected empty lines show.
const NEWLINE_WIDTH: f32 = 6.0;
/// Beyond the end of any visual line.
const FAR_RIGHT: f32 = 1e6;
/// Paragraphs kept laid out on either side of the visible ones.
const KEPT_PARAGRAPHS: usize = 50;

pub struct Fonts {
    pub body: TextFormat,
    pub footer: TextFormat,
}

impl Fonts {
    pub fn load() -> Result<Self> {
        let data = include_bytes!("../../assets/AtkinsonHyperlegibleNext.ttf");
        let bundled = FontCollection::from_data([data.as_slice()])?;
        let face = bundled
            .find(FAMILY, FontWeight::NORMAL, FontStyle::Normal)
            .ok_or_else(Error::empty)?;
        let fallback = FontFallback::new(
            &FontCollection::system(),
            &["Segoe UI Variable Text", "Segoe UI Variable"],
        );
        let metrics = face.metrics();
        let em = f32::from(metrics.design_units_per_em);
        let ascent = f32::from(metrics.ascent) / em;
        let descent = f32::from(metrics.descent) / em;
        let format = |size: f32, height: f32| {
            // CSS centres the text in the line height, DirectWrite wants the baseline.
            let baseline = (height - (ascent + descent) * size) / 2.0 + ascent * size;
            TextFormat::new(FAMILY, size)
                .with_collection(&bundled)
                .with_fallback(&fallback)
                .with_line_spacing(LineSpacing::Uniform { height, baseline })
        };
        Ok(Self {
            body: format(18.0, LINE_HEIGHT),
            footer: format(14.0, 20.0)
                .with_word_wrapping(WordWrapping::NoWrap)
                .with_trimming(Trimming::Character),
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

/// The character nearest to a point.
pub struct Hit {
    pub chars: Range<usize>,
    /// The point lies on the character, not only near it.
    pub inside: bool,
    /// The caret position nearest to the point.
    pub caret: Caret,
}

struct Paragraph {
    layout: TextLayout,
    height: f32,
}

pub struct View {
    fonts: Fonts,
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
            size: Vector2 { x: 0.0, y: 0.0 },
            scale: 1.0,
            paragraphs: HashMap::new(),
            scroll: Spot::default(),
        }
    }

    pub fn resize(&mut self, doc: &Document, size: Vector2, scale: f32) {
        let column = self.column();
        self.size = size;
        self.scale = scale;
        if self.column() != column {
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
        if self.narrow() { 64.0 } else { 104.0 }
    }
    /// The width of the text column.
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
    /// The column from its top, for the hints of an empty note.
    pub fn text_area(&self) -> Rect {
        Rect::from_xywh(self.left(), self.top(), self.column(), self.size.y)
    }

    fn paragraph(&mut self, doc: &Document, line: usize) -> &Paragraph {
        let column = self.column();
        self.paragraphs.entry(line).or_insert_with(|| {
            let text = String::from(doc.text().slice(doc.line_range(line)));
            let layout = TextLayout::new(&text, &self.fonts.body, column, f32::MAX);
            let height = layout.metrics().height.max(LINE_HEIGHT);
            Paragraph { layout, height }
        })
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
        if self.scroll.line > old_last {
            self.scroll.line = self.scroll.line - old_last + new_last;
        } else if self.scroll.line > new_last {
            self.scroll = Spot {
                line: new_last,
                y: 0.0,
            };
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
        let layout = &self.paragraph(doc, line).layout;
        let before = layout.text()[..byte].char_indices().next_back();
        let bounds = match before {
            Some((previous, _)) if caret.upstream => layout.caret_bounds(previous, true),
            _ => layout.caret_bounds(byte, false),
        };
        // Spaces at a wrap hang past the column. The caret does not.
        let spot = Spot {
            line,
            y: bounds.top,
        };
        (spot, bounds.left.min(column))
    }

    fn hit_spot(&mut self, doc: &Document, spot: Spot, x: f32) -> Hit {
        let layout = &self.paragraph(doc, spot.line).layout;
        let hit = layout.hit_test_point(Vector2 { x, y: spot.y });
        let end = hit.text_range.end;
        let upstream = hit.is_trailing_hit
            && end < layout.text().len()
            && layout.caret_bounds(end, false).top > hit.bounds.top;
        let start = doc.text().line_to_byte(spot.line);
        let char_at = |byte| doc.text().byte_to_char(start + byte);
        Hit {
            chars: char_at(hit.text_range.start)..char_at(end),
            inside: hit.is_inside,
            caret: Caret {
                at: char_at(hit.caret_position()),
                upstream,
            },
        }
    }

    pub fn hit(&mut self, doc: &Document, point: Vector2) -> Hit {
        let spot = self.walk(doc, self.scroll, point.y - self.top());
        self.hit_spot(doc, spot, point.x - self.left())
    }

    /// The horizontal position that Up and Down try to keep.
    pub fn caret_x(&mut self, doc: &Document, caret: Caret) -> f32 {
        self.locate(doc, caret).1
    }

    /// The caret `by` below another one, near `x`.
    pub fn caret_below(&mut self, doc: &Document, caret: Caret, by: f32, x: f32) -> Caret {
        let (mut spot, _) = self.locate(doc, caret);
        spot.y += LINE_HEIGHT / 2.0;
        let spot = self.walk(doc, spot, by);
        self.hit_spot(doc, spot, x).caret
    }

    /// The start or end of the visual line that holds `caret`.
    pub fn line_edge(&mut self, doc: &Document, caret: Caret, end: bool) -> Caret {
        let (mut spot, _) = self.locate(doc, caret);
        spot.y += LINE_HEIGHT / 2.0;
        self.hit_spot(doc, spot, if end { FAR_RIGHT } else { -1.0 })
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

    /// The last line can go up to the middle of the window, no further.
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
        let room_below = self.size.y - CARET_MARGIN - LINE_HEIGHT - self.top();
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

    /// Calls `draw` with each visible paragraph and its top left.
    pub fn draw_text(&mut self, doc: &Document, mut draw: impl FnMut(Vector2, &TextLayout)) {
        let x = self.left();
        let visible = self.visible(doc);
        for &(line, top) in &visible {
            let origin = Vector2 {
                x,
                y: self.snap(top),
            };
            draw(origin, &self.paragraph(doc, line).layout);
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
            let layout = &self.paragraph(doc, line).layout;
            if !covered.is_empty() {
                let bounds = layout.range_bounds(byte(covered.start)..byte(covered.end));
                rects.extend(bounds.iter().map(|rect| rect.offset(left, top)));
            }
            if range.end > chars.end {
                let mut newline = layout.caret_bounds(byte(chars.end), false);
                newline.right += NEWLINE_WIDTH;
                rects.push(newline.offset(left, top));
            }
        }
        rects
    }

    /// The caret, centred in its line and between the characters. `None` when out of sight.
    pub fn caret_rect(&mut self, doc: &Document, caret: Caret) -> Option<Rect> {
        let (spot, x) = self.locate(doc, caret);
        let (_, top) = self
            .visible(doc)
            .into_iter()
            .find(|(line, _)| *line == spot.line)?;
        let left = self.snap(self.left() + x - CARET.x / 2.0);
        let y = self.snap(self.snap(top) + spot.y + (LINE_HEIGHT - CARET.y) / 2.0);
        let width = self.snap(CARET.x).max(1.0 / self.scale);
        let rect = Rect::from_xywh(left, y, width, self.snap(CARET.y));
        (rect.bottom > 0.0 && rect.top < self.size.y).then_some(rect)
    }

    /// The box of a one-line label at the left of the footer.
    pub fn footer_label(&self, label: &str) -> Rect {
        let room = (self.size.x - 2.0 * 28.0).max(1.0);
        let layout = TextLayout::new(label, &self.fonts.footer, room, 20.0);
        let width = layout.metrics().width.min(room);
        Rect::from_xywh(28.0, self.size.y - 40.0, width, 20.0)
    }
}
