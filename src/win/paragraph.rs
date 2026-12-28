//! One line of the note, laid out: its marker, and beside that its body, which wraps on its own.
//! Offsets are bytes in the line, lengths are DIPs from the left edge of the text column.

use super::search::tag_query;
use super::view::Fonts;
use crate::markdown::{Block, Line, Style};
use std::ops::Range;
use windows_canvas::{Rect, Vector2};
use windows_text::{FontWeight, TextFormat, TextLayout};

const MARKER_GAP: f32 = 12.0;
const BOX_SIZE: f32 = 20.0;
/// The body keeps at least this width, however deep a list item is indented.
const NARROWEST: f32 = 60.0;

const UNLIMITED: f32 = 1e6;

#[derive(Clone)]
pub struct Face {
    pub format: TextFormat,
    pub size: f32,
    pub line_height: f32,
    /// How far below the top of a line its letters stand.
    pub baseline: f32,
}

pub struct Paragraph {
    marker: Option<Marker>,
    pub body: TextLayout,
    body_start: usize,
    pub body_x: f32,
    /// Parts of the body, in its own offsets.
    pub dimmed: Vec<Range<usize>>,
    underlined: Vec<Underlined>,
    errors: Errors,
    baseline: f32,
    pub line_height: f32,
    pub caret_height: f32,
    text_height: f32,
    /// With the space below it.
    pub height: f32,
}

/// The word of a hashtag or the title of a link, in the body's offsets.
struct Underlined {
    range: Range<usize>,
    is_link: bool,
}

/// The misspelled words of the latest request, and where they are.
#[derive(Default)]
struct Errors {
    words: Vec<Range<usize>>,
    rects: Vec<Rect>,
}

struct Marker {
    x: f32,
    layout: TextLayout,
    /// Drawn in place of the symbols.
    checkbox: Option<Checkbox>,
}

#[derive(Clone, Copy)]
pub struct Checkbox {
    pub area: Rect,
    pub done: bool,
    /// Of the symbols that it stands for.
    start: usize,
}

pub struct ParagraphHit {
    pub range: Range<usize>,
    pub inside: bool,
    pub caret: usize,
    pub upstream: bool,
}

impl Paragraph {
    /// `margin` is the room for the marks of a heading left of the column. Without enough of it
    /// they are the start of the body.
    pub fn new(text: &str, fonts: &Fonts, column: f32, margin: f32) -> Self {
        let line = Line::parse(text);
        let (face, below) = match line.block {
            Block::Text => (&fonts.body, 0.0),
            Block::Heading(1) => (&fonts.title, 14.0),
            Block::Heading(_) => (&fonts.heading, 10.0),
            Block::Item | Block::Task(_) => (&fonts.body, 6.0),
        };
        let marker = (line.body > 0)
            .then(|| Marker::new(&text[..line.body], line.block, face))
            .filter(|marker| -marker.x <= margin);
        let body_start = if marker.is_some() { line.body } else { 0 };
        let body_x = marker.as_ref().map_or(0.0, Marker::body_x);
        let width = (column - body_x).max(NARROWEST);
        let mut body = TextLayout::new(&text[body_start..], &face.format, width, f32::MAX);
        let mut dimmed = Vec::new();
        if body_start < line.body {
            body.set_font_weight(..line.body, FontWeight::NORMAL);
            dimmed.push(0..line.body);
        }
        let in_body = |range: Range<usize>| range.start - body_start..range.end - body_start;
        for (range, style) in line.spans {
            let range = in_body(range);
            match style {
                Style::Bold => body.set_font_weight(range, FontWeight::BOLD),
                Style::Symbol => {
                    body.set_font_weight(range.clone(), FontWeight::NORMAL);
                    dimmed.push(range);
                }
            }
        }
        let mut underlined = Vec::new();
        for tag in line.tags {
            let tag = in_body(tag);
            dimmed.push(tag.start..tag.start + 1);
            underlined.push(Underlined {
                range: tag.start + 1..tag.end,
                is_link: false,
            });
        }
        for link in line.links {
            let link = in_body(link);
            dimmed.push(link.start - 2..link.start);
            dimmed.push(link.end..link.end + 2);
            underlined.push(Underlined {
                range: link,
                is_link: true,
            });
        }
        let done = matches!(line.block, Block::Task(task) if task.done);
        if done && !body.text().is_empty() {
            body.set_strikethrough(.., true);
            dimmed.clear();
            dimmed.push(0..body.text().len());
        }
        let text_height = body.metrics().height.max(face.line_height);
        Self {
            marker,
            body,
            body_start,
            body_x,
            dimmed,
            underlined,
            errors: Errors::default(),
            baseline: face.baseline,
            line_height: face.line_height,
            caret_height: (face.size * 4.0 / 3.0).round(),
            text_height,
            height: text_height + below,
        }
    }

    /// Without any Markdown.
    pub fn plain(text: &str, face: &Face, column: f32) -> Self {
        let body = TextLayout::new(text, &face.format, column, f32::MAX);
        let height = body.metrics().height.max(face.line_height);
        Self {
            marker: None,
            body,
            body_start: 0,
            body_x: 0.0,
            dimmed: Vec::new(),
            underlined: Vec::new(),
            errors: Errors::default(),
            baseline: face.baseline,
            line_height: face.line_height,
            caret_height: (face.size * 4.0 / 3.0).round(),
            text_height: height,
            height,
        }
    }

    /// The query of a search. The `#` of a hashtag is dimmed, as in a note.
    pub fn query(text: &str, face: &Face, column: f32) -> Self {
        let mut paragraph = Self::plain(text, face, column);
        if tag_query(text.trim()).is_some_and(|tag| !tag.is_empty()) {
            let start = text.len() - text.trim_start().len();
            paragraph.dimmed.push(start..start + 1);
        }
        paragraph
    }

    /// Where to draw thin lines, each 1 DIP high, and for a link the title that it leads to.
    pub fn underlines(&self) -> impl Iterator<Item = (Rect, Option<&str>)> {
        const BELOW_BASELINE: f32 = 5.0;
        self.underlined
            .iter()
            .flat_map(move |Underlined { range, is_link }| {
                let title = is_link.then(|| &self.body.text()[range.clone()]);
                let rects = self.body.range_bounds(range.clone()).into_iter();
                rects.map(move |rect| {
                    let y = rect.top + self.baseline + BELOW_BASELINE;
                    let line = Rect::from_xywh(self.body_x + rect.left, y, rect.width(), 1.0);
                    (line, title)
                })
            })
    }

    pub fn checkbox(&self) -> Option<Checkbox> {
        self.marker.as_ref()?.checkbox
    }

    /// The marker's symbols and their x, unless a checkbox is drawn instead.
    pub fn symbols(&self) -> Option<(f32, &TextLayout)> {
        let marker = self.marker.as_ref()?;
        marker
            .checkbox
            .is_none()
            .then_some((marker.x, &marker.layout))
    }

    /// The x of a caret and the top of its visual line. At a soft wrap an `upstream` caret is at
    /// the end of the first line.
    pub fn caret(&self, at: usize, upstream: bool) -> Vector2 {
        if let Some(marker) = &self.marker
            && at < self.body_start
        {
            return Vector2 {
                x: marker.caret_x(at),
                y: 0.0,
            };
        }
        let at = at - self.body_start;
        let previous = self.body.text()[..at].char_indices().next_back();
        let bounds = match previous {
            Some((previous, _)) if upstream => self.body.caret_bounds(previous, true),
            _ => self.body.caret_bounds(at, false),
        };
        Vector2 {
            x: self.body_x + bounds.left,
            y: bounds.top,
        }
    }

    pub fn hit(&self, point: Vector2) -> ParagraphHit {
        if let Some(marker) = &self.marker
            && point.x < self.body_x
            && point.y < self.line_height
        {
            return marker.hit(point, self.body_start);
        }
        let hit = self.body.hit_test_point(Vector2 {
            x: point.x - self.body_x,
            y: point.y,
        });
        let end = hit.text_range.end;
        let upstream = hit.is_trailing_hit
            && end < self.body.text().len()
            && self.body.caret_bounds(end, false).top > hit.bounds.top;
        ParagraphHit {
            range: self.body_start + hit.text_range.start..self.body_start + end,
            inside: hit.is_inside,
            caret: self.body_start + hit.caret_position(),
            upstream,
        }
    }

    /// One or more rectangles per visual line.
    pub fn rects(&self, range: Range<usize>) -> Vec<Rect> {
        let mut rects = Vec::new();
        if range.start < self.body_start {
            let left = self.caret(range.start, false).x;
            let right = self.caret(range.end.min(self.body_start), false).x;
            rects.push(Rect::from_xywh(left, 0.0, right - left, self.line_height));
        }
        if range.end > self.body_start {
            let start = range.start.max(self.body_start) - self.body_start;
            let bounds = self.body.range_bounds(start..range.end - self.body_start);
            rects.extend(bounds.iter().map(|rect| rect.offset(self.body_x, 0.0)));
        }
        rects
    }

    /// The rectangles of all `errors`, down to the baseline of each. They are kept, because most
    /// keys change only one line.
    pub fn error_rects(&mut self, errors: &[Range<usize>]) -> &[Rect] {
        if self.errors.words != errors {
            let rects = errors.iter().flat_map(|error| self.rects(error.clone()));
            let rects = rects.map(|rect| Rect {
                bottom: rect.top + self.baseline,
                ..rect
            });
            self.errors = Errors {
                words: errors.to_vec(),
                rects: rects.collect(),
            };
        }
        &self.errors.rects
    }

    /// A y in the visual line below the one at `top`. `None` below the last one.
    pub fn line_below(&self, top: f32) -> Option<f32> {
        let y = top + self.line_height * 1.5;
        (y < self.text_height).then_some(y)
    }

    /// A y in the visual line above the one at `top`. `None` above the first one.
    pub fn line_above(&self, top: f32) -> Option<f32> {
        let y = top - self.line_height * 0.5;
        (y > 0.0).then_some(y)
    }

    pub fn last_line(&self) -> f32 {
        self.text_height - self.line_height * 0.5
    }
}

impl Marker {
    fn new(text: &str, block: Block, face: &Face) -> Self {
        let mut layout = TextLayout::new(text, &face.format, UNLIMITED, UNLIMITED);
        layout.set_font_weight(.., FontWeight::NORMAL);
        let x = match block {
            Block::Heading(_) => -(layout.metrics().width + MARKER_GAP),
            _ => 0.0,
        };
        let checkbox = match block {
            Block::Task(task) => Some(Checkbox {
                area: Rect::from_xywh(
                    layout.caret_bounds(task.start, false).left,
                    (face.line_height - BOX_SIZE) / 2.0,
                    BOX_SIZE,
                    BOX_SIZE,
                ),
                done: task.done,
                start: task.start,
            }),
            _ => None,
        };
        Self {
            x,
            layout,
            checkbox,
        }
    }

    fn body_x(&self) -> f32 {
        let end = match self.checkbox {
            Some(checkbox) => checkbox.area.right,
            None => self.x + self.layout.metrics().width,
        };
        end + MARKER_GAP
    }

    /// The symbols behind a checkbox are not on the screen, so the caret is before or after it.
    fn caret_x(&self, at: usize) -> f32 {
        match self.checkbox {
            Some(checkbox) if at > checkbox.start => self.body_x(),
            _ => self.x + self.layout.caret_bounds(at, false).left,
        }
    }

    fn hit(&self, point: Vector2, end: usize) -> ParagraphHit {
        let hit = self.layout.hit_test_point(Vector2 {
            x: point.x - self.x,
            y: point.y,
        });
        let caret = hit.caret_position();
        let (range, caret) = match self.checkbox {
            Some(Checkbox { area, start, .. }) if point.x > area.left => {
                let before = point.x < area.left + BOX_SIZE / 2.0;
                (start..end, if before { start } else { end })
            }
            _ => (hit.text_range, caret),
        };
        ParagraphHit {
            range,
            inside: hit.is_inside,
            caret,
            upstream: false,
        }
    }
}
