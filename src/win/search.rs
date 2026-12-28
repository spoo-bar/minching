//! What is on the screen while searching: the query is edited like a note, and below it are rows.

use super::view::View;
use crate::document::Document;
use crate::library::{Found, Library};
use crate::markdown;
use windows_canvas::{Rect, Vector2};

pub const ROW_PADDING: Vector2 = Vector2 { x: 16.0, y: 9.0 };
pub const ROW_LINE: f32 = 30.0;
const ROW_GAP: f32 = 2.0;
/// Typing the start of this offers to delete the open note.
const DELETE: &str = "delete this note";

/// The note while its place on the screen is taken.
pub struct Parked {
    pub doc: Document,
    pub view: View,
    pub upstream: bool,
}

pub enum Row {
    Note(Found),
    /// A hashtag, and how many notes have it.
    Tag(String, usize),
    /// Offers a new note with this hashtag in it.
    CreateTagged(String),
    /// Offers a new note with this title.
    Create(String),
    /// Offers to delete the open note, which has this title.
    Delete(String),
}

pub struct Search {
    pub parked: Parked,
    /// `None` until the notes have been read for the first time.
    pub library: Option<Library>,
    /// `None` while the open note has no file.
    open_title: Option<String>,
    rows: Vec<Row>,
    selected: usize,
    first_visible: usize,
}

/// The start of a hashtag in a query such as `#ba`, or all hashtags for a single `#`.
pub fn tag_query(query: &str) -> Option<&str> {
    let tag = query.strip_prefix('#')?;
    (tag.is_empty() || markdown::is_tag_name(tag)).then_some(tag)
}

impl Row {
    /// Tells rows apart, also after another search.
    fn identity(&self) -> (u8, String) {
        match self {
            Self::Note(found) => (0, found.note.path.to_string_lossy().into()),
            Self::Tag(tag, _) => (1, tag.clone()),
            Self::CreateTagged(tag) => (2, tag.clone()),
            Self::Create(title) => (3, title.clone()),
            Self::Delete(title) => (4, title.clone()),
        }
    }

    fn height(&self) -> f32 {
        let lines = match self {
            Self::Note(found) if found.has_excerpt() => 2.0,
            _ => 1.0,
        };
        lines * ROW_LINE + 2.0 * ROW_PADDING.y
    }
}

impl Search {
    pub fn new(parked: Parked) -> Self {
        Self {
            parked,
            library: None,
            open_title: None,
            rows: Vec::new(),
            selected: 0,
            first_visible: 0,
        }
    }

    /// Finds the rows for `query`, and selects the first one.
    pub fn find(&mut self, query: &str) {
        self.selected = 0;
        self.first_visible = 0;
        self.rows.clear();
        let Some(library) = &self.library else { return };
        if let Some(tag) = tag_query(query) {
            let notes = library.tagged(tag);
            if notes.is_empty() {
                let tags = library.tags(tag).into_iter();
                self.rows
                    .extend(tags.map(|(tag, count)| Row::Tag(tag, count)));
            }
            self.rows.extend(notes.into_iter().map(Row::Note));
            if !tag.is_empty() {
                self.rows.push(Row::CreateTagged(markdown::tag_id(tag)));
            }
            return;
        }
        self.rows
            .extend(library.find(query).into_iter().map(Row::Note));
        let command = query.to_lowercase();
        if command.len() >= 3
            && DELETE.starts_with(&command)
            && let Some(title) = &self.open_title
        {
            self.rows.push(Row::Delete(title.clone()));
        }
        if !query.is_empty() && library.titled(query).is_none() {
            self.rows.push(Row::Create(query.to_owned()));
        }
    }

    /// Searches other notes for the same query. A selection that the user made stays.
    pub fn find_again(&mut self, library: Library, open_title: Option<String>, query: &str) {
        self.open_title = open_title;
        let chosen = self.rows.get(self.selected).map(Row::identity);
        let (moved, first_visible) = (self.selected > 0, self.first_visible);
        self.library = Some(library);
        self.find(query);
        let mut rows = self.rows.iter().map(Row::identity);
        if moved && let Some(index) = rows.position(|row| Some(row) == chosen) {
            self.selected = index;
            self.first_visible = first_visible.min(index);
        }
    }

    pub fn row(&self, index: usize) -> Option<&Row> {
        self.rows.get(index)
    }

    pub fn selected(&self) -> usize {
        self.selected
    }

    pub fn select(&mut self, index: usize) {
        self.selected = index.min(self.rows.len().saturating_sub(1));
    }

    /// Selects the row above or below, and scrolls to it.
    pub fn step(&mut self, down: bool, area: Rect) {
        self.select(if down {
            self.selected + 1
        } else {
            self.selected.saturating_sub(1)
        });
        self.first_visible = self.first_visible.min(self.selected);
        while self.first_visible < self.selected
            && self.visible(area).all(|(index, _)| index != self.selected)
        {
            self.first_visible += 1;
        }
    }

    pub fn scroll(&mut self, down: bool, area: Rect) {
        if !down {
            self.first_visible = self.first_visible.saturating_sub(1);
        } else if self.visible(area).last().map(|(index, _)| index + 1) < Some(self.rows.len()) {
            self.first_visible += 1;
        }
    }

    /// The rows that fit into `area`, and where they are.
    pub fn visible(&self, area: Rect) -> impl Iterator<Item = (usize, Rect)> {
        let mut top = area.top;
        let rows = self.rows.iter().enumerate().skip(self.first_visible);
        rows.map_while(move |(index, row)| {
            let rect = Rect::from_xywh(area.left, top, area.width(), row.height());
            top = rect.bottom + ROW_GAP;
            (rect.bottom <= area.bottom).then_some((index, rect))
        })
    }
}
