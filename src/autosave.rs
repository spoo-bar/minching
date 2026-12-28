//! Saves on a background thread. The thread owns the timing, so neither a slow disk nor a busy
//! window can delay the other.
//!
//! It also owns the file, and knows which version of it the window's text is based on. When
//! another program changes the file, the thread offers the new text to the window. The window
//! takes it only if it holds no newer text of its own. Otherwise that text is about to be saved,
//! and the save keeps both.
//!
//! The file is named after the note's title once the window says that an edit is finished. While
//! a title is being typed, every letter would otherwise rename the file.

use crate::markdown;
use crate::store::{self, Contents, FileFormat, OpenNote, Version};
use ropey::Rope;
use std::borrow::Cow;
use std::cell::Cell;
use std::io;
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

const SAVE_AFTER: Duration = Duration::from_millis(300);
const RETRY_AFTER: Duration = Duration::from_secs(1);
/// Many programs empty a file before they write it, so a change is read a moment later.
const LOOK_AFTER: Duration = Duration::from_millis(100);

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FileEvent {
    /// The file that now holds the text. Not the one that was opened if a new note's name was
    /// taken in the meantime.
    Saved(PathBuf),
    /// The text is still held in memory and the save is retried every second.
    Failed(String),
    /// Another program had changed the file before this save. Its version is now in this copy.
    KeptBoth(PathBuf),
    Changed(Offer),
    /// The file is now called after the note's title.
    Renamed(PathBuf),
}

/// What another program saved, for [`Autosaver::accept`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Offer {
    contents: Contents,
    /// How many texts the thread had received from the window by then.
    received: u64,
}

pub struct Autosaver {
    messages: Option<Sender<Message>>,
    thread: Option<JoinHandle<()>>,
    sent: Cell<u64>,
}

enum Message {
    Changed(Rope),
    Flush(Sender<io::Result<()>>),
    Finished,
    Look,
    Accepted {
        format: FileFormat,
        version: Version,
    },
}

struct Unsaved {
    text: Rope,
    due: Instant,
}

impl Autosaver {
    /// `report` runs on the save thread after every attempt to save, and when another program
    /// changed the file.
    pub fn start(note: &OpenNote, report: impl Fn(FileEvent) + Send + 'static) -> Self {
        Self::start_with(note, true, report)
    }

    /// For a file that is not in the notes folder: it keeps its name, whatever its title.
    pub fn start_in_place(note: &OpenNote, report: impl Fn(FileEvent) + Send + 'static) -> Self {
        Self::start_with(note, false, report)
    }

    fn start_with(
        note: &OpenNote,
        follows_title: bool,
        report: impl Fn(FileEvent) + Send + 'static,
    ) -> Self {
        let (messages, inbox) = mpsc::channel();
        let file = NoteFile {
            path: note.path.clone(),
            follows_title,
            format: note.format,
            version: note.version,
            title: note
                .version
                .map(|_| store::title(&note.path, note.text.lines())),
            unnamed: None,
            links: LinkUpdates::default(),
            report,
        };
        Self {
            messages: Some(messages),
            thread: Some(thread::spawn(move || SaveThread::new(file).run(&inbox))),
            sent: Cell::new(0),
        }
    }

    /// Hands over the latest text. It is on disk well within the second that F2 allows.
    pub fn changed(&self, text: Rope) {
        self.sent.set(self.sent.get() + 1);
        self.send(Message::Changed(text));
    }

    /// Names the file after the title once the latest text is saved.
    pub fn finished(&self) {
        self.send(Message::Finished);
    }

    /// Asks the thread to check whether another program changed the file.
    pub fn look(&self) {
        self.send(Message::Look);
    }

    /// Returns the text that the window must show now, or `None` if the window has handed over a
    /// newer text since the offer.
    #[must_use]
    pub fn accept(&self, offer: Offer) -> Option<String> {
        if offer.received != self.sent.get() {
            return None;
        }
        let Contents {
            text,
            format,
            version,
        } = offer.contents;
        self.send(Message::Accepted { format, version });
        Some(text)
    }

    /// Saves anything outstanding now, names the file, updates the links to it, and waits
    /// for the result of the save.
    pub fn flush(&self) -> io::Result<()> {
        let (reply, result) = mpsc::channel();
        self.send(Message::Flush(reply));
        result
            .recv()
            .unwrap_or_else(|_| Err(io::Error::other("the save thread has stopped")))
    }

    fn send(&self, message: Message) {
        if let Some(messages) = &self.messages {
            let _ = messages.send(message);
        }
    }
}

impl Drop for Autosaver {
    fn drop(&mut self) {
        self.messages = None;
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

struct NoteFile<R> {
    path: PathBuf,
    /// The title names the file, and links to it change with the title.
    follows_title: bool,
    format: FileFormat,
    /// What the window's text is based on. `None` until there is a file.
    version: Option<Version>,
    /// What the links in other notes call this one. `None` for a new note.
    title: Option<String>,
    /// The window's latest text, if the file is not yet named after it.
    unnamed: Option<Rope>,
    links: LinkUpdates,
    report: R,
}

impl<R: Fn(FileEvent)> NoteFile<R> {
    fn save(&mut self, text: &Rope) -> io::Result<()> {
        let result = match self.version {
            Some(known) => store::save(&self.path, text, self.format, known),
            None => store::save_new(&self.path, text, self.format),
        };
        match result {
            Ok(saved) => {
                for copy in saved.copies {
                    (self.report)(FileEvent::KeptBoth(copy));
                }
                self.version = Some(saved.version);
                self.path.clone_from(&saved.path);
                (self.report)(FileEvent::Saved(saved.path));
                Ok(())
            }
            Err(error) => {
                (self.report)(FileEvent::Failed(error.to_string()));
                Err(error)
            }
        }
    }

    /// A file that cannot be renamed now is renamed after the next edit.
    fn name(&mut self) {
        let Some(text) = &self.unnamed else { return };
        if self.version.is_none() || !self.follows_title {
            return;
        }
        let lines = || text.lines().map(Cow::<str>::from);
        let wanted = markdown::title(lines()).or_else(|| {
            if store::is_unnamed_quick_note(&self.path) {
                markdown::first_words(lines())
            } else {
                None
            }
        });
        if let Some(title) = wanted {
            let Ok(path) = store::rename(&self.path, &title) else {
                return;
            };
            if path != self.path {
                self.path.clone_from(&path);
                (self.report)(FileEvent::Renamed(path));
            }
        }
        let title = store::title(&self.path, lines());
        if let Some(old) = self.title.replace(title.clone())
            && !markdown::same_title(&title, &old)
        {
            self.links.update(LinkUpdate {
                renamed: self.path.clone(),
                old,
                new: title,
            });
        }
        self.unnamed = None;
    }

    /// The window now shows this version of the file.
    fn accept(&mut self, format: FileFormat, version: Version) {
        self.format = format;
        self.version = Some(version);
        self.unnamed = None;
    }

    /// Offers the window what another program saved, if there is anything new.
    fn look(&self, received: u64) -> io::Result<()> {
        // A deleted note stays in the window, and the next change saves it again.
        if let Some(contents) = store::read_note(&self.path)?
            && Some(contents.version) != self.version
        {
            (self.report)(FileEvent::Changed(Offer { contents, received }));
        }
        Ok(())
    }
}

struct LinkUpdate {
    renamed: PathBuf,
    old: String,
    new: String,
}

/// Updates the links in other notes one title at a time, on a thread of its own, because reading
/// all notes can take longer than a save may wait. Dropping it waits for the last one.
#[derive(Default)]
struct LinkUpdates {
    queue: Option<Sender<LinkUpdate>>,
    thread: Option<JoinHandle<()>>,
}

impl LinkUpdates {
    fn update(&mut self, update: LinkUpdate) {
        let queue = self.queue.get_or_insert_with(|| {
            let (queue, updates) = mpsc::channel::<LinkUpdate>();
            self.thread = Some(thread::spawn(move || {
                for LinkUpdate { renamed, old, new } in updates {
                    // A link that could not be updated is a link to a note that does not exist.
                    let _ = store::update_links(&renamed, &old, &new);
                }
            }));
            queue
        });
        let _ = queue.send(update);
    }
}

impl Drop for LinkUpdates {
    fn drop(&mut self) {
        self.queue = None;
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// Everything the save thread still has to do.
struct SaveThread<R> {
    file: NoteFile<R>,
    unsaved: Option<Unsaved>,
    /// When to check whether another program changed the file.
    look_due: Option<Instant>,
    /// How many texts have arrived from the window.
    received: u64,
    /// An edit is finished, so the file can be named after the title once the text is saved.
    is_finished: bool,
}

impl<R: Fn(FileEvent)> SaveThread<R> {
    fn new(file: NoteFile<R>) -> Self {
        Self {
            file,
            unsaved: None,
            look_due: None,
            received: 0,
            is_finished: false,
        }
    }

    /// Runs until the window is done with the note.
    fn run(mut self, inbox: &Receiver<Message>) {
        loop {
            match self.next_message(inbox) {
                Ok(Message::Changed(text)) => self.text_changed(text),
                Ok(Message::Look) => {
                    self.look_due
                        .get_or_insert_with(|| Instant::now() + LOOK_AFTER);
                }
                Ok(Message::Accepted { format, version }) => self.file.accept(format, version),
                Ok(Message::Finished) => {
                    self.is_finished = true;
                    // Otherwise the save that is due names the file.
                    if self.unsaved.is_none() {
                        let _ = self.catch_up();
                    }
                }
                Ok(Message::Flush(reply)) => {
                    self.is_finished = true;
                    let result = self.catch_up();
                    // Whoever waits may read another note next, so its links must be up to date.
                    self.file.links = LinkUpdates::default();
                    let _ = reply.send(result);
                }
                Err(RecvTimeoutError::Timeout) => {
                    let _ = self.catch_up();
                }
                Err(RecvTimeoutError::Disconnected) => {
                    self.is_finished = true;
                    let _ = self.catch_up();
                    return;
                }
            }
        }
    }

    /// Waits for a message, but only until something is due.
    fn next_message(&self, inbox: &Receiver<Message>) -> Result<Message, RecvTimeoutError> {
        // A save looks at the file itself, so while one is due nothing else has to.
        let save_due = self.unsaved.as_ref().map(|unsaved| unsaved.due);
        let Some(due) = save_due.or(self.look_due) else {
            return inbox.recv().map_err(RecvTimeoutError::from);
        };
        let now = Instant::now();
        if due <= now {
            // Without this case a steady stream of changes could put off the save for ever.
            return Err(RecvTimeoutError::Timeout);
        }
        inbox.recv_timeout(due - now)
    }

    fn text_changed(&mut self, text: Rope) {
        self.received += 1;
        self.file.unnamed = Some(text.clone());
        match &mut self.unsaved {
            // The first change decides when to save.
            Some(unsaved) => unsaved.text = text,
            None => {
                let due = Instant::now() + SAVE_AFTER;
                self.unsaved = Some(Unsaved { text, due });
            }
        }
    }

    /// Saves the text, or without a new one looks at the file if that is due. Then names the file
    /// if it is time. Returns the result of the save.
    fn catch_up(&mut self) -> io::Result<()> {
        let result = match self.unsaved.take() {
            Some(Unsaved { text, .. }) => self.save_or_retry_later(text),
            None => {
                self.look_if_due();
                Ok(())
            }
        };
        if self.unsaved.is_none() && std::mem::take(&mut self.is_finished) {
            self.file.name();
        }
        result
    }

    fn save_or_retry_later(&mut self, text: Rope) -> io::Result<()> {
        let result = self.file.save(&text);
        if result.is_err() {
            let due = Instant::now() + RETRY_AFTER;
            self.unsaved = Some(Unsaved { text, due });
        }
        result
    }

    fn look_if_due(&mut self) {
        if self.look_due.take().is_some() && self.file.look(self.received).is_err() {
            // Another program still holds the file.
            self.look_due = Some(Instant::now() + RETRY_AFTER);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::path::Path;
    use tempfile::{TempDir, tempdir};

    const PATIENCE: Duration = Duration::from_secs(10);

    fn start(path: &Path) -> (Autosaver, Receiver<FileEvent>) {
        let (sender, statuses) = mpsc::channel();
        let report = move |status| sender.send(status).unwrap();
        let saver = Autosaver::start(&store::open_note(path.parent().unwrap()).unwrap(), report);
        (saver, statuses)
    }

    fn note() -> (TempDir, PathBuf) {
        let dir = tempdir().unwrap();
        let path = dir.path().join("Note.md");
        (dir, path)
    }

    fn is_failure(status: &FileEvent) -> bool {
        matches!(status, FileEvent::Failed(_))
    }

    #[test]
    fn the_latest_text_is_saved_without_being_asked() {
        let (_dir, path) = note();
        let (saver, statuses) = start(&path);
        saver.changed("a".into());
        saver.changed("ab".into());
        assert_eq!(
            statuses.recv_timeout(PATIENCE),
            Ok(FileEvent::Saved(path.clone()))
        );
        assert_eq!(fs::read_to_string(&path).unwrap(), "ab");
        assert!(
            statuses.recv_timeout(SAVE_AFTER * 3).is_err(),
            "saved twice"
        );
    }

    #[test]
    fn steady_typing_does_not_put_off_the_save() {
        let (_dir, path) = note();
        let (saver, statuses) = start(&path);
        let started = Instant::now();
        while statuses.try_recv().is_err() {
            assert!(started.elapsed() < PATIENCE, "never saved while typing");
            saver.changed("typing".into());
            thread::sleep(Duration::from_millis(1));
        }
    }

    #[test]
    fn flush_saves_at_once() {
        let (_dir, path) = note();
        let (saver, _statuses) = start(&path);
        saver.changed("now".into());
        saver.flush().unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), "now");
    }

    #[test]
    fn nothing_is_written_when_nothing_changed() {
        let (_dir, path) = note();
        let (saver, statuses) = start(&path);
        saver.look();
        saver.flush().unwrap();
        drop(saver);
        assert!(!path.exists());
        assert_eq!(statuses.iter().count(), 0);
    }

    #[test]
    fn dropping_saves_what_is_outstanding() {
        let (_dir, path) = note();
        let (saver, _statuses) = start(&path);
        saver.changed("last words".into());
        drop(saver);
        assert_eq!(fs::read_to_string(&path).unwrap(), "last words");
    }

    #[test]
    fn a_failed_save_is_reported_and_retried_until_it_works() {
        let (dir, _) = note();
        let folder = dir.path().join("Notes");
        fs::write(&folder, "in the way").unwrap();
        let (saver, statuses) = start(&folder.join("Note.md"));
        saver.changed("kept".into());
        assert!(is_failure(&statuses.recv_timeout(PATIENCE).unwrap()));
        assert!(saver.flush().is_err());
        assert!(is_failure(&statuses.recv_timeout(PATIENCE).unwrap()));

        fs::remove_file(&folder).unwrap();
        while is_failure(&statuses.recv_timeout(PATIENCE).unwrap()) {}
        assert_eq!(fs::read_to_string(folder.join("Note.md")).unwrap(), "kept");
        saver.flush().unwrap();
    }

    #[test]
    fn a_new_note_moves_aside_for_a_file_that_turned_up_later() {
        let (dir, path) = note();
        let (saver, statuses) = start(&path);
        fs::write(&path, "years of notes").unwrap();
        for text in ["new", "newer"] {
            saver.changed(text.into());
            saver.flush().unwrap();
            let own = dir.path().join("Note 2.md");
            assert_eq!(fs::read_to_string(&own).unwrap(), text);
            assert_eq!(statuses.recv_timeout(PATIENCE), Ok(FileEvent::Saved(own)));
        }
        assert_eq!(fs::read_to_string(&path).unwrap(), "years of notes");
    }

    fn expect_offer(statuses: &Receiver<FileEvent>) -> Offer {
        match statuses.recv_timeout(PATIENCE) {
            Ok(FileEvent::Changed(offer)) => offer,
            other => panic!("expected an offer, got {other:?}"),
        }
    }

    #[test]
    fn a_change_from_another_program_is_offered_and_then_built_upon() {
        let (dir, path) = note();
        fs::write(&path, "old").unwrap();
        let (saver, statuses) = start(&path);
        fs::write(&path, "\u{feff}theirs\r\n").unwrap();
        saver.look();
        let text = saver.accept(expect_offer(&statuses));
        assert_eq!(text.as_deref(), Some("theirs\n"));

        saver.changed("theirs\nours".into());
        saver.flush().unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), "\u{feff}theirs\r\nours");
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
    }

    #[test]
    fn a_note_that_another_program_creates_is_offered_to_an_empty_window() {
        let (_dir, path) = note();
        let (saver, statuses) = start(&path);
        fs::write(&path, "theirs").unwrap();
        saver.look();
        let text = saver.accept(expect_offer(&statuses));
        assert_eq!(text.as_deref(), Some("theirs"));
        saver.changed("ours".into());
        saver.flush().unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), "ours");
    }

    #[test]
    fn text_typed_since_the_offer_is_kept_beside_the_other_version() {
        let (dir, path) = note();
        fs::write(&path, "old").unwrap();
        let (saver, statuses) = start(&path);
        fs::write(&path, "theirs").unwrap();
        saver.look();
        let offer = expect_offer(&statuses);
        saver.changed("ours".into());
        assert_eq!(saver.accept(offer), None);

        saver.flush().unwrap();
        let copy = dir.path().join("Note (other version).md");
        assert_eq!(fs::read_to_string(&path).unwrap(), "ours");
        assert_eq!(fs::read_to_string(&copy).unwrap(), "theirs");
        assert_eq!(statuses.recv(), Ok(FileEvent::KeptBoth(copy)));
        assert_eq!(statuses.recv(), Ok(FileEvent::Saved(path)));
    }

    #[test]
    fn a_finished_title_names_the_file_and_updates_links() {
        let (dir, path) = note();
        fs::write(&path, "text").unwrap();
        let other = dir.path().join("Other.md");
        let (saver, statuses) = start(&path);
        fs::write(&other, "[[note]] and [[Todo]]").unwrap();
        saver.changed("# To".into());
        let saved = statuses.recv_timeout(PATIENCE);
        assert_eq!(saved, Ok(FileEvent::Saved(path.clone())));

        saver.changed("# Todo\ntext".into());
        saver.finished();
        let named = dir.path().join("Todo.md");
        let events = [(); 2].map(|()| statuses.recv_timeout(PATIENCE).unwrap());
        assert_eq!(
            events,
            [
                FileEvent::Saved(path.clone()),
                FileEvent::Renamed(named.clone())
            ]
        );
        saver.changed("# Done\ntext".into());
        drop(saver);
        assert!(!path.exists() && !named.exists());
        let done = fs::read_to_string(dir.path().join("Done.md")).unwrap();
        assert_eq!(done, "# Done\ntext");
        assert_eq!(fs::read_to_string(&other).unwrap(), "[[Done]] and [[Done]]");
    }

    #[test]
    fn a_quick_note_is_named_after_its_first_words() {
        let dir = tempdir().unwrap();
        let file = |name: &str| dir.path().join(name);
        for name in ["Ask Jonas.md", "Ask Jonas 2.md"] {
            let saver = Autosaver::start(&store::quick_note(dir.path()), |_| {});
            saver.changed("\n- Ask Jonas\nabout the drill".into());
            saver.flush().unwrap();
            assert!(file(name).exists(), "{name}");
            // It has a name now, and keeps it.
            saver.changed("Ask Anna".into());
            saver.flush().unwrap();
            assert!(file(name).exists(), "{name}");
            saver.changed("# Ask Jonas".into());
        }
        assert!(!store::is_unnamed_quick_note(&file("Quick notes.md")));
        assert!(store::is_unnamed_quick_note(&file("Quick note 12.md")));
    }

    #[test]
    fn a_file_outside_the_notes_folder_keeps_its_name() {
        let (dir, path) = note();
        let other = dir.path().join("Other.md");
        fs::write(&path, "# Old").unwrap();
        fs::write(&other, "[[Old]]").unwrap();
        let saver = Autosaver::start_in_place(&store::open_path(&path).unwrap(), |_| {});
        saver.changed("# New".into());
        drop(saver);
        assert_eq!(fs::read_to_string(&path).unwrap(), "# New");
        assert_eq!(fs::read_to_string(&other).unwrap(), "[[Old]]");
    }

    #[test]
    fn a_new_note_does_not_take_over_links() {
        let (dir, path) = note();
        let (saver, _statuses) = start(&path);
        let other = dir.path().join("Other.md");
        fs::write(&other, "[[Note]]").unwrap();
        saver.changed("# Todo".into());
        drop(saver);
        assert!(dir.path().join("Todo.md").exists());
        assert_eq!(fs::read_to_string(&other).unwrap(), "[[Note]]");
    }

    #[test]
    fn a_title_from_another_program_does_not_rename_the_file() {
        let (_dir, path) = note();
        fs::write(&path, "old").unwrap();
        let (saver, statuses) = start(&path);
        fs::write(&path, "# Theirs").unwrap();
        saver.look();
        saver.accept(expect_offer(&statuses)).unwrap();
        saver.finished();
        drop(saver);
        assert!(path.exists());
    }

    #[test]
    fn its_own_saves_and_a_deleted_file_are_no_change() {
        let (_dir, path) = note();
        let (saver, statuses) = start(&path);
        saver.changed("ours".into());
        saver.flush().unwrap();
        assert_eq!(statuses.recv(), Ok(FileEvent::Saved(path.clone())));
        saver.look();
        saver.flush().unwrap();
        fs::remove_file(&path).unwrap();
        saver.look();
        saver.flush().unwrap();
        drop(saver);
        assert_eq!(statuses.iter().count(), 0);
    }
}
