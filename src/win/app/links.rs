//! Where the hashtags and links of a note lead, and the days beside a daily note.

use super::App;
use super::searching::Choice;
use crate::date::Date;
use crate::library::{Entry, Library};
use crate::markdown::Line;
use crate::{markdown, store};
use ropey::Rope;
use std::borrow::Cow;
use std::cell::OnceCell;
use std::path::Path;

/// What a hashtag or link in a note leads to.
pub enum Target {
    /// A hashtag, and how many notes have it.
    Tag(String, usize),
    Note(String),
    /// A link to a note that does not exist yet.
    NoNote(String),
}

/// Answers whether a link leads to a note, while the text is drawn.
pub struct Titles<'a> {
    /// `None` until the notes have been read. Until then every note is taken to exist.
    library: Option<&'a Library>,
    path: &'a Path,
    text: &'a Rope,
    /// The open note's title, which can be newer than in the library.
    open: OnceCell<String>,
}

impl<'a> Titles<'a> {
    pub(super) fn new(library: Option<&'a Library>, path: &'a Path, text: &'a Rope) -> Self {
        Self {
            library,
            path,
            text,
            open: OnceCell::new(),
        }
    }

    pub fn exist(&self, title: &str) -> bool {
        let Some(library) = self.library else {
            return true;
        };
        library.titled_elsewhere(title, self.path).is_some() || {
            let lines = self.text.lines().map(Cow::<str>::from);
            let open = self.open.get_or_init(|| store::title(self.path, lines));
            markdown::same_title(open, title)
        }
    }
}

impl App {
    /// The hashtag or link at an offset of the note. Both of its ends count.
    fn target_at(&self, at: usize) -> Option<Target> {
        let line = self.text().char_to_line(at);
        if self.search.is_some() || self.view.is_code(line) {
            return None;
        }
        let library = self.library.as_ref()?;
        let chars = self.doc.line_range(line);
        let text = Cow::<str>::from(self.text().slice(chars.clone()));
        let at = self.text().char_to_byte(at) - self.text().char_to_byte(chars.start);
        let parsed = Line::parse(&text);
        let mut tags = parsed.tags.into_iter();
        if let Some(tag) = tags.find(|tag| (tag.start..=tag.end).contains(&at)) {
            let tag = markdown::tag_id(&text[tag.start + 1..tag.end]);
            let notes = library.tagged(&tag);
            let others = notes
                .iter()
                .filter(|found| found.note.path != self.note.path);
            let count = others.count() + 1;
            return Some(Target::Tag(tag, count));
        }
        let mut links = parsed.links.into_iter();
        let link = links.find(|link| (link.start - 2..=link.end + 2).contains(&at))?;
        let title = text[link].trim().to_owned();
        Some(if self.titles().exist(&title) {
            Target::Note(title)
        } else {
            Target::NoNote(title)
        })
    }

    pub fn target_at_caret(&self) -> Option<Target> {
        self.target_at(self.caret().at)
    }

    /// What Ctrl+Enter or a Ctrl+click at this offset leads to.
    pub fn choose_at(&self, at: usize) -> Option<Choice> {
        Some(match self.target_at(at)? {
            Target::Tag(tag, _) => Choice::Tag(tag),
            Target::NoNote(title) => Choice::Create(title),
            Target::Note(title) => {
                let library = self.library.as_ref()?;
                match library.titled_elsewhere(&title, &self.note.path) {
                    Some(note) => Choice::Open(note.path.clone()),
                    None => Choice::Stay,
                }
            }
        })
    }

    fn titles(&self) -> Titles<'_> {
        Titles::new(self.library.as_ref(), &self.note.path, self.doc.text())
    }

    /// From a daily note, the one before or after it.
    pub fn choose_day(&self, later: bool) -> Option<Choice> {
        let note = self.day_beside(later)?;
        Some(Choice::Open(note.path.clone()))
    }

    fn day_beside(&self, later: bool) -> Option<&Entry> {
        if self.search.is_some() || self.note.is_outside() {
            return None;
        }
        let day = Date::of_daily_note(&self.note.path)?;
        let library = self.library.as_ref()?;
        library.day_beside(day, later).map(|note| &**note)
    }

    /// The title of the daily note that Alt+Up leads to.
    pub fn earlier_day(&self) -> Option<String> {
        self.day_beside(false).map(|note| note.title.clone())
    }
}
