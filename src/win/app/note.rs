//! The open note and its file: opening another one, and what other programs change.

use super::{App, Postbox, WM_FILE_EVENT, WM_FOLDER_CHANGED};
use crate::autosave::{Autosaver, FileEvent};
use crate::document::{Change, Document, Selection};
use crate::library::Library;
use crate::store::OpenNote;
use crate::win::search::{Parked, Search};
use crate::win::watch::FolderWatch;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver};
use windows::Win32::Foundation::HWND;

#[derive(Clone)]
pub struct Folder {
    pub path: PathBuf,
    pub name: String,
}

pub(super) struct Note {
    pub(super) path: PathBuf,
    pub(super) folder: Folder,
    pub(super) exists: bool,
    pub(super) notice: Option<String>,
}

impl Note {
    /// The library with the open note as it is in the window. A file from elsewhere is not in it.
    pub(super) fn added_to(&self, library: &Library, text: String) -> Library {
        if self.is_outside() {
            library.clone()
        } else {
            library.with_note(&self.path, text)
        }
    }

    pub(super) fn is_outside(&self) -> bool {
        self.path.parent() != Some(&self.folder.path)
    }

    pub(super) fn new(note: &OpenNote, folder: Folder) -> Self {
        Self {
            path: note.path.clone(),
            folder,
            exists: note.version.is_some(),
            notice: note.unreadable.as_deref().map(|unreadable| {
                format!(
                    "{} is not readable text, so this is {}.",
                    file_name(unreadable),
                    file_name(&note.path)
                )
            }),
        }
    }
}

fn file_name(path: &Path) -> std::borrow::Cow<'_, str> {
    path.file_name().unwrap_or_default().to_string_lossy()
}

pub(super) fn start_saver(
    hwnd: HWND,
    note: &OpenNote,
    folder: &Folder,
) -> (Autosaver, Receiver<FileEvent>) {
    let window = Postbox(hwnd);
    let (sender, events) = mpsc::channel();
    let report = move |event| {
        let _ = sender.send(event);
        window.post(WM_FILE_EVENT);
    };
    let saver = if note.path.parent() == Some(&folder.path) {
        Autosaver::start(note, report)
    } else {
        Autosaver::start_in_place(note, report)
    };
    (saver, events)
}

impl App {
    pub fn open_note(&mut self, note: &OpenNote, folder: Folder) -> Option<Selection> {
        let shown = self.text().clone();
        if let Some(search) = self.search.take() {
            self.unpark(search.parked);
        }
        let same_folder = self.note.folder.path == folder.path;
        (self.saver, self.file_events) = start_saver(self.hwnd, note, &folder);
        let left = std::mem::replace(&mut self.note, Note::new(note, folder));
        self.watch = None;
        self.keep_watch();
        self.save_error = None;
        self.edited_line = None;
        self.words = None;
        let before = self.doc.text().clone();
        let mut selection = None;
        let doc = match self.earlier.remove(&note.path) {
            Some(mut doc) => {
                doc.reload(&note.text);
                selection = Some(doc.selection());
                doc
            }
            None => Document::new(&note.text),
        };
        let doc = std::mem::replace(&mut self.doc, doc);
        if left.exists {
            self.earlier.insert(left.path, doc);
        }
        let after = self.doc.text();
        let change = Change::of_everything(&before, after);
        self.view.text_changed(&before, after, change);
        self.text_replaced(shown);
        if !same_folder {
            self.library = None;
            self.read_library();
        } else if note.version.is_some()
            && !self.note.is_outside()
            && let Some(library) = &mut self.library
        {
            *library = library.with_note(&note.path, note.text.clone());
        }
        self.update_pin();
        self.go_to_end();
        selection
    }

    pub fn note_path(&self) -> Option<PathBuf> {
        self.note.exists.then(|| self.note.path.clone())
    }

    pub fn note_name(&self) -> Option<String> {
        let name = self.note.path.file_name()?.to_str()?;
        (self.note.exists && !self.note.is_outside()).then(|| name.to_owned())
    }

    pub fn forget(&mut self, path: &Path) {
        self.earlier.remove(path);
        self.trail.retain(|earlier| earlier != path);
        self.library = self.library.as_ref().map(|library| library.without(path));
    }

    pub fn is_in(&self, folder: &Path) -> bool {
        self.note.path.parent() == Some(folder)
    }

    pub fn is_open(&self, path: &Path) -> bool {
        self.note.path == path
    }

    pub fn previous_title(&self) -> Option<String> {
        let path = self.trail.last()?;
        let known = self.library.as_ref().and_then(|library| library.at(path));
        Some(match known {
            Some(note) => note.title.clone(),
            None => path.file_stem()?.to_string_lossy().into(),
        })
    }

    pub fn add_previous(&mut self, path: PathBuf) {
        self.trail.push(path);
    }

    pub fn take_previous(&mut self) -> Option<PathBuf> {
        self.trail.pop()
    }

    pub fn flush(&self) -> std::io::Result<()> {
        self.saver.flush()
    }

    pub fn set_notice(&mut self, notice: String) {
        self.note.notice = Some(notice);
        self.redraw();
    }

    pub fn keep_watch(&mut self) {
        if self.is_quick || self.watch.as_ref().is_some_and(FolderWatch::is_running) {
            return;
        }
        let window = Postbox(self.hwnd);
        self.watch =
            self.note.path.parent().and_then(|dir| {
                FolderWatch::start(dir, move || window.post(WM_FOLDER_CHANGED)).ok()
            });
    }

    pub fn look(&self) {
        self.saver.look();
    }

    pub fn folder_changed(&self) {
        self.look();
        if let Some((librarian, _)) = &self.librarian {
            librarian.refresh_soon();
        }
    }

    pub fn finish_edit(&mut self) {
        let Some(edited) = self.edited_line else {
            return;
        };
        if !self.focused || self.text().char_to_line(self.caret().at) != edited {
            self.edited_line = None;
            self.saver.finished();
        }
    }

    pub fn next_file_event(&self) -> Option<FileEvent> {
        self.file_events.try_recv().ok()
    }

    pub fn on_file_event(&mut self, event: FileEvent) {
        let error = match event {
            FileEvent::Failed(reason) => Some(format!("Not saved: {reason}. Trying again.")),
            FileEvent::Saved(path) => {
                if path != self.note.path {
                    self.set_notice(format!(
                        "{} already exists, so this is {}.",
                        file_name(&self.note.path),
                        file_name(&path)
                    ));
                    self.note.path = path;
                }
                self.keep_watch();
                None
            }
            FileEvent::Renamed(path) => {
                self.note.path = path;
                return;
            }
            FileEvent::KeptBoth(copy) => {
                self.set_notice(format!(
                    "Another program changed {} too. Its version is in {}.",
                    file_name(&self.note.path),
                    file_name(&copy)
                ));
                return;
            }
            FileEvent::Changed(offer) => {
                if let Some(text) = self.saver.accept(offer) {
                    self.reload(&text);
                }
                return;
            }
        };
        if error != self.save_error {
            self.save_error = error;
            self.redraw();
        }
    }

    fn reload(&mut self, text: &str) {
        if let Some(Search {
            parked: Parked { doc, view, .. },
            ..
        }) = &mut self.search
        {
            let before = doc.text().clone();
            let change = doc.reload(text);
            view.text_changed(&before, doc.text(), change);
            self.words = None;
            self.note.exists = true;
            return self.find_in_library();
        }
        let before = self.doc.text().clone();
        let change = self.doc.reload(text);
        self.note.exists = true;
        self.update_pin();
        if before == *self.doc.text() {
            return;
        }
        self.end_drag();
        let edit = self.text_changed(before, change);
        self.view.scroll_by(&self.doc, 0.0);
        self.events.edits.push(edit);
        self.events.selection = true;
    }
}
