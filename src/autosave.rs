//! Saves on a background thread. The thread owns the timing, so neither a slow disk nor a busy
//! window can delay the other.
//!
//! It also owns the file, and knows which version of it the window's text is based on. When
//! another program changes the file, the thread offers the new text to the window. The window
//! takes it only if it holds no newer text of its own. Otherwise that text is about to be saved,
//! and the save keeps both.

use crate::store::{self, Contents, FileFormat, OpenNote, Version};
use ropey::Rope;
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
        let (messages, inbox) = mpsc::channel();
        let file = NoteFile {
            path: note.path.clone(),
            format: note.format,
            version: note.version,
            report,
        };
        Self {
            messages: Some(messages),
            thread: Some(thread::spawn(move || run(&inbox, file))),
            sent: Cell::new(0),
        }
    }
    /// Hands over the latest text. It is on disk well within the second that F2 allows.
    pub fn changed(&self, text: Rope) {
        self.sent.set(self.sent.get() + 1);
        self.send(Message::Changed(text));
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
    /// Saves anything outstanding now and waits for the result.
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
    format: FileFormat,
    /// What the window's text is based on. `None` until there is a file.
    version: Option<Version>,
    report: R,
}

impl<R: Fn(FileEvent)> NoteFile<R> {
    fn save(&mut self, text: &Rope) -> io::Result<()> {
        let result = match (self.version, self.path.parent()) {
            (Some(known), _) => store::save(&self.path, text, self.format, known),
            (None, Some(dir)) => store::save_new(dir, text, self.format),
            (None, None) => Err(io::ErrorKind::InvalidInput.into()),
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

fn run(inbox: &Receiver<Message>, mut file: NoteFile<impl Fn(FileEvent)>) {
    let mut unsaved: Option<Unsaved> = None;
    let mut look_due: Option<Instant> = None;
    let mut received = 0;
    loop {
        let now = Instant::now();
        // A save looks at the file itself, so while one is due nothing else has to.
        let due = unsaved.as_ref().map(|unsaved| unsaved.due).or(look_due);
        let message = match due {
            None => inbox.recv().map_err(RecvTimeoutError::from),
            // Without this case a steady stream of changes could put off the save for ever.
            Some(due) if due <= now => Err(RecvTimeoutError::Timeout),
            Some(due) => inbox.recv_timeout(due - now),
        };
        let (reply, ended) = match message {
            Ok(Message::Changed(text)) => {
                received += 1;
                let due =
                    unsaved.map_or_else(|| Instant::now() + SAVE_AFTER, |unsaved| unsaved.due);
                unsaved = Some(Unsaved { text, due });
                continue;
            }
            Ok(Message::Look) => {
                look_due.get_or_insert_with(|| Instant::now() + LOOK_AFTER);
                continue;
            }
            Ok(Message::Accepted { format, version }) => {
                file.format = format;
                file.version = Some(version);
                continue;
            }
            Ok(Message::Flush(reply)) => (Some(reply), false),
            Err(error) => (None, error == RecvTimeoutError::Disconnected),
        };
        let result = match unsaved.take() {
            Some(Unsaved { text, .. }) => {
                let result = file.save(&text);
                if result.is_err() {
                    let due = Instant::now() + RETRY_AFTER;
                    unsaved = Some(Unsaved { text, due });
                }
                result
            }
            None => {
                if look_due.take().is_some() && file.look(received).is_err() {
                    // Another program still holds the file.
                    look_due = Some(Instant::now() + RETRY_AFTER);
                }
                Ok(())
            }
        };
        if let Some(reply) = reply {
            let _ = reply.send(result);
        }
        if ended {
            return;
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
