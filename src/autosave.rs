//! Saves on a background thread. The thread owns the timing, so neither a slow disk nor a busy
//! window can delay the other.

use crate::store::{self, OpenNote};
use ropey::Rope;
use std::io;
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

const SAVE_AFTER: Duration = Duration::from_millis(300);
const RETRY_AFTER: Duration = Duration::from_secs(1);

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SaveStatus {
    /// The file that now holds the text. Not the one that was opened if a new note's name was
    /// taken in the meantime.
    Saved(PathBuf),
    /// The text is still held in memory and the save is retried every second.
    Failed(String),
}

pub struct Autosaver {
    messages: Option<Sender<Message>>,
    thread: Option<JoinHandle<()>>,
}

enum Message {
    Changed(Rope),
    Flush(Sender<io::Result<()>>),
}

struct Unsaved {
    text: Rope,
    due: Instant,
}

impl Autosaver {
    /// `report` runs on the save thread after every attempt.
    pub fn start(note: &OpenNote, report: impl Fn(SaveStatus) + Send + 'static) -> Self {
        let (messages, inbox) = mpsc::channel();
        let (mut path, mut is_new, format) = (note.path.clone(), note.is_new, note.format);
        let save = move |text: &Rope| {
            let result = match path.parent() {
                Some(dir) if is_new => store::save_new(dir, text, format).map(|saved| {
                    path = saved;
                    is_new = false;
                }),
                _ => store::save(&path, text, format),
            };
            report(match &result {
                Ok(()) => SaveStatus::Saved(path.clone()),
                Err(error) => SaveStatus::Failed(error.to_string()),
            });
            result
        };
        Self {
            messages: Some(messages),
            thread: Some(thread::spawn(move || run(&inbox, save))),
        }
    }
    /// Hands over the latest text. It is on disk well within the second that F2 allows.
    pub fn changed(&self, text: Rope) {
        self.send(Message::Changed(text));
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

fn run(inbox: &Receiver<Message>, mut save: impl FnMut(&Rope) -> io::Result<()>) {
    let mut unsaved: Option<Unsaved> = None;
    loop {
        let now = Instant::now();
        let message = match &unsaved {
            None => inbox.recv().map_err(RecvTimeoutError::from),
            // Without this case a steady stream of changes could put off the save for ever.
            Some(unsaved) if unsaved.due <= now => Err(RecvTimeoutError::Timeout),
            Some(unsaved) => inbox.recv_timeout(unsaved.due - now),
        };
        if let Ok(Message::Changed(text)) = message {
            let due = unsaved.map_or_else(|| Instant::now() + SAVE_AFTER, |unsaved| unsaved.due);
            unsaved = Some(Unsaved { text, due });
            continue;
        }
        let result = match unsaved.take() {
            None => Ok(()),
            Some(Unsaved { text, .. }) => {
                let result = save(&text);
                if result.is_err() {
                    let due = Instant::now() + RETRY_AFTER;
                    unsaved = Some(Unsaved { text, due });
                }
                result
            }
        };
        match message {
            Ok(Message::Flush(reply)) => drop(reply.send(result)),
            Err(RecvTimeoutError::Disconnected) => return,
            _ => {}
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

    fn start(path: &Path) -> (Autosaver, Receiver<SaveStatus>) {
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
    fn is_failure(status: &SaveStatus) -> bool {
        matches!(status, SaveStatus::Failed(_))
    }

    #[test]
    fn the_latest_text_is_saved_without_being_asked() {
        let (_dir, path) = note();
        let (saver, statuses) = start(&path);
        saver.changed("a".into());
        saver.changed("ab".into());
        assert_eq!(
            statuses.recv_timeout(PATIENCE),
            Ok(SaveStatus::Saved(path.clone()))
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
            assert_eq!(statuses.recv_timeout(PATIENCE), Ok(SaveStatus::Saved(own)));
        }
        assert_eq!(fs::read_to_string(&path).unwrap(), "years of notes");
    }
}
