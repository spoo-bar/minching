//! The search, which takes the place of the note, and the library that it looks in.

use super::{Action, App, Postbox, WM_LIBRARY};
use crate::document::{Document, EditKind};
use crate::library::Librarian;
use crate::win::jump::RecentNote;
use crate::win::search::{Parked, Row, Search, tag_query};
use crate::win::{frame, jump};
use crate::{markdown, store};
use std::borrow::Cow;
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use windows_canvas::{Rect, Vector2};

/// What a row of the search leads to.
pub enum Choice {
    /// The note that is open already.
    Stay,
    Open(PathBuf),
    Create(String),
    /// Searches for this hashtag.
    Tag(String),
    /// Creates a note with this hashtag in it.
    CreateTagged(String),
    /// The open note goes to the Recycle Bin.
    Delete,
    /// The note that was open before.
    Previous,
    /// Today's daily note.
    Today,
    /// What was the quick note, to go on writing at its end.
    TakeOver(PathBuf),
}

impl App {
    /// Reads all notes of the folder in the background.
    pub fn read_library(&mut self) {
        if self.is_quick {
            return;
        }
        let window = Postbox(self.hwnd);
        let (sender, libraries) = mpsc::channel();
        let librarian = Librarian::start(self.note.folder.path.clone(), move |library| {
            let _ = sender.send(library);
            window.post(WM_LIBRARY);
        });
        self.librarian = Some((librarian, libraries));
    }

    /// The notes that changed last, as they are on the disk.
    pub fn recent_notes(&self) -> Option<Vec<RecentNote>> {
        let recent = self.library.as_ref()?.recent(jump::RECENT);
        let notes = recent.iter().map(|note| RecentNote {
            title: note.title.clone(),
            path: note.path.clone(),
            modified: note.modified,
        });
        Some(notes.collect())
    }

    /// Takes over what the librarian has read. Returns how many notes there are.
    pub fn take_library(&mut self) -> Option<usize> {
        let (_, libraries) = self.librarian.as_ref()?;
        let library = libraries.try_iter().last()?;
        let count = library.len();
        self.library = Some(library);
        self.find_in_library();
        Some(count)
    }

    pub fn searching(&self) -> bool {
        self.search.is_some()
    }

    /// Puts an empty query in the place of the note.
    pub fn open_search(&mut self) {
        if self.search.is_some() {
            return self.act(Action::SelectAll);
        }
        if self.edited_line.take().is_some() {
            self.saver.finished();
        }
        if let Some((librarian, _)) = &self.librarian {
            librarian.refresh();
        }
        let before = self.text().clone();
        let view = self.view.for_query();
        self.search = Some(Search::new(Parked {
            doc: std::mem::replace(&mut self.doc, Document::new("")),
            view: std::mem::replace(&mut self.view, view),
            upstream: std::mem::take(&mut self.upstream),
        }));
        self.end_drag();
        self.find_in_library();
        self.update_pin();
        self.text_replaced(before);
    }

    /// Goes back to the note, to the same place in it.
    pub fn close_search(&mut self) {
        let Some(search) = self.search.take() else {
            return;
        };
        let before = self.text().clone();
        self.unpark(search.parked);
        self.end_drag();
        self.update_pin();
        self.text_replaced(before);
    }

    pub(super) fn unpark(&mut self, parked: Parked) {
        let (size, scale) = (self.view.size(), self.view.scale());
        self.doc = parked.doc;
        self.view = parked.view;
        self.upstream = parked.upstream;
        self.view.resize(&self.doc, size, scale);
    }

    pub(super) fn find(&mut self) {
        let query = String::from(self.doc.text());
        if let Some(search) = &mut self.search {
            search.find(query.trim());
        }
        self.redraw();
    }

    /// Searches in what is known now, with the open note as it is in the window.
    pub(super) fn find_in_library(&mut self) {
        let query = String::from(self.doc.text());
        if let (Some(search), Some(library)) = (&mut self.search, &self.library) {
            let (path, text) = (&self.note.path, search.parked.doc.text());
            let (library, title) = if self.note.exists {
                let title = store::title(path, text.lines().map(Cow::<str>::from));
                let library = if self.note.is_outside() {
                    library.clone()
                } else {
                    library.with_note(path, text.into())
                };
                (library, Some(title))
            } else {
                (library.clone(), None)
            };
            search.find_again(library, title, query.trim());
        }
        self.redraw();
    }

    /// Searches for a hashtag.
    pub fn search_tag(&mut self, tag: &str) {
        if self.search.is_none() {
            self.open_search();
        }
        let all = 0..self.text().len_chars();
        self.edit(|doc| Some(doc.replace(all, &format!("#{tag}"), EditKind::Discrete)));
    }

    /// The query is a single line.
    pub(super) fn fitting(&self, text: String) -> String {
        if self.search.is_some() {
            text.replace('\n', " ")
        } else {
            text
        }
    }

    /// The visible rows of the search, and whether each is selected.
    pub fn rows(&mut self) -> Vec<(&Row, Rect, bool)> {
        let area = self.view.rows_area(&self.doc);
        let Some(search) = &self.search else {
            return Vec::new();
        };
        search
            .visible(area)
            .filter_map(|(index, rect)| {
                Some((search.row(index)?, rect, index == search.selected()))
            })
            .collect()
    }

    pub fn row_at(&mut self, point: Vector2) -> Option<usize> {
        let search = self.search.as_ref()?;
        let area = self.view.rows_area(&self.doc);
        let mut rows = search.visible(area);
        rows.find(|(_, rect)| frame::contains(*rect, point))
            .map(|(index, _)| index)
    }

    /// What a row leads to, or the selected one without an index.
    pub fn choose(&self, row: Option<usize>) -> Option<Choice> {
        let search = self.search.as_ref()?;
        match search.row(row.unwrap_or(search.selected()))? {
            Row::Note(found) => Some(self.choice(&found.note.path)),
            Row::Create(title) => Some(Choice::Create(title.clone())),
            Row::Tag(tag, _) => Some(Choice::Tag(tag.clone())),
            Row::CreateTagged(tag) => Some(Choice::CreateTagged(tag.clone())),
            Row::Delete(_) => Some(Choice::Delete),
        }
    }

    /// A new note with the query as its title, or the note that has this title already.
    pub fn choose_new(&self) -> Option<Choice> {
        let library = self.search.as_ref()?.library.as_ref()?;
        let query = String::from(self.doc.text());
        let title = query.trim();
        if let Some(tag) = tag_query(title) {
            return (!tag.is_empty()).then(|| Choice::CreateTagged(markdown::tag_id(tag)));
        }
        match library.titled(title) {
            Some(note) => Some(self.choice(&note.path)),
            None if title.is_empty() => None,
            None => Some(Choice::Create(title.into())),
        }
    }

    fn choice(&self, path: &Path) -> Choice {
        if path == self.note.path {
            Choice::Stay
        } else {
            Choice::Open(path.to_owned())
        }
    }
}
