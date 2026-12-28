//! All notes of the folder in memory, for search. A background thread reads them after the first
//! frame, and later only those that changed.

use crate::{markdown, store};
use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::thread;
use std::time::{Duration, Instant, SystemTime};

#[derive(Debug)]
pub struct Entry {
    pub path: PathBuf,
    pub title: String,
    pub text: String,
    pub modified: SystemTime,
    size: u64,
    title_id: String,
    folded_title: String,
    folded_text: String,
    /// The hashtags, each with its place in the text.
    tags: Vec<(String, Range<usize>)>,
}

impl Entry {
    fn new(path: PathBuf, text: String, modified: SystemTime, size: u64) -> Self {
        let title = store::title(&path, text.lines());
        Self {
            title_id: markdown::title_id(&title),
            folded_title: fold(&title),
            folded_text: fold(&text),
            tags: markdown::tags(&text)
                .into_iter()
                .map(|range| (markdown::tag_id(&text[range.start + 1..range.end]), range))
                .collect(),
            path,
            title,
            text,
            modified,
            size,
        }
    }
}

/// Cheap to clone. The notes are in order, the one that changed last first.
#[derive(Clone, Debug, Default)]
pub struct Library {
    notes: Vec<Arc<Entry>>,
}

#[derive(Clone, Debug)]
pub struct Found {
    pub note: Arc<Entry>,
    /// Where the text matches, if the title does not.
    at: Option<Range<usize>>,
}

/// A way to complete what was typed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Suggestion {
    /// What is still missing.
    pub rest: String,
    /// How many of the typed characters make way for `inserted`.
    pub replaced: usize,
    pub inserted: String,
    /// All of it, to show in a hint.
    pub name: String,
}

/// A piece of a note around a match, on one line.
#[derive(Debug, PartialEq, Eq)]
pub struct Excerpt {
    pub text: String,
    pub found: Range<usize>,
}

impl Library {
    /// Reads the notes in `dir`, except those that `known` already holds as they are.
    fn read(dir: &Path, known: &Self) -> Self {
        let known: HashMap<&Path, &Arc<Entry>> = known
            .notes
            .iter()
            .map(|note| (note.path.as_path(), note))
            .collect();
        let files = store::notes(dir).into_iter().flatten();
        let read = |file: std::fs::DirEntry| {
            let path = file.path();
            let metadata = file.metadata().ok()?;
            let (modified, size) = (metadata.modified().ok()?, metadata.len());
            if let Some(&note) = known.get(path.as_path())
                && (note.modified, note.size) == (modified, size)
            {
                return Some(Arc::clone(note));
            }
            let contents = store::read_note(&path).ok()??;
            Some(Arc::new(Entry::new(path, contents.text, modified, size)))
        };
        let mut notes: Vec<_> = files.filter_map(read).collect();
        notes.sort_by(|a, b| {
            let newest_first = b.modified.cmp(&a.modified);
            newest_first.then_with(|| a.title.cmp(&b.title))
        });
        Self { notes }
    }

    /// With `text` for the note at `path`, which may have changed since it was read.
    #[must_use]
    pub fn with_note(&self, path: &Path, text: String) -> Self {
        let mut notes = self.notes.clone();
        match notes.iter_mut().find(|note| note.path == path) {
            Some(note) if note.text == text => {}
            Some(note) => {
                *note = Arc::new(Entry::new(path.into(), text, note.modified, note.size));
            }
            None => notes.insert(
                0,
                Arc::new(Entry::new(path.into(), text, SystemTime::now(), 0)),
            ),
        }
        Self { notes }
    }

    /// Without the note at `path`, which was deleted.
    #[must_use]
    pub fn without(&self, path: &Path) -> Self {
        let mut notes = self.notes.clone();
        notes.retain(|note| note.path != path);
        Self { notes }
    }

    /// The hashtags that start with `start`, in alphabetical order, each with the number of notes
    /// that have it.
    pub fn tags(&self, start: &str) -> Vec<(String, usize)> {
        let start = markdown::tag_id(start);
        let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
        for note in &self.notes {
            let tags: BTreeSet<&str> = note.tags.iter().map(|(tag, _)| tag.as_str()).collect();
            for tag in tags.into_iter().filter(|tag| tag.starts_with(&start)) {
                *counts.entry(tag).or_default() += 1;
            }
        }
        let owned = counts.into_iter();
        owned.map(|(tag, count)| (tag.to_owned(), count)).collect()
    }

    /// Longer hashtags that start like `typed`, the most used one first.
    pub fn complete_tag(&self, typed: &str) -> Vec<Suggestion> {
        let typed = markdown::tag_id(typed);
        let mut tags = self.tags(&typed);
        tags.sort_by_key(|(_, count)| Reverse(*count));
        let longer = tags.into_iter().filter(|(tag, _)| *tag != typed);
        longer
            .map(|(tag, _)| {
                let rest = tag[typed.len()..].to_owned();
                Suggestion {
                    rest: rest.clone(),
                    replaced: 0,
                    inserted: rest,
                    name: format!("#{tag}"),
                }
            })
            .collect()
    }

    /// Titles that start like `typed`, of the notes besides the one at `open`. The one that
    /// changed last comes first.
    pub fn complete_title(&self, typed: &str, open: &Path) -> Vec<Suggestion> {
        const MOST: usize = 50;
        let length = typed.chars().count();
        let typed = typed.to_lowercase();
        let mut seen = HashSet::new();
        let matching = self.notes.iter().filter(|note| {
            let start: String = note.title.chars().take(length).collect();
            note.path != open
                && !note.title.contains(['[', ']'])
                && start.to_lowercase() == typed
                && seen.insert(&note.title_id)
        });
        matching
            .take(MOST)
            .map(|note| {
                let rest: String = note.title.chars().skip(length).collect();
                Suggestion {
                    rest: rest + "]]",
                    // With the capitals that the title has.
                    replaced: length,
                    inserted: format!("{}]]", note.title),
                    name: note.title.clone(),
                }
            })
            .collect()
    }

    /// The notes with exactly this hashtag, the one that changed last first.
    pub fn tagged(&self, tag: &str) -> Vec<Found> {
        let tag = markdown::tag_id(tag);
        let found = self.notes.iter().filter_map(|note| {
            let (_, at) = note.tags.iter().find(|(name, _)| *name == tag)?;
            Some(Found {
                note: Arc::clone(note),
                at: Some(at.clone()),
            })
        });
        found.collect()
    }

    pub fn len(&self) -> usize {
        self.notes.len()
    }
    pub fn is_empty(&self) -> bool {
        self.notes.is_empty()
    }

    pub fn titled(&self, title: &str) -> Option<&Arc<Entry>> {
        let id = markdown::title_id(title);
        self.notes.iter().find(|note| note.title_id == id)
    }

    /// A note with this title besides the one at `path`.
    pub fn titled_elsewhere(&self, title: &str, path: &Path) -> Option<&Arc<Entry>> {
        let id = markdown::title_id(title);
        let mut notes = self.notes.iter();
        notes.find(|note| note.title_id == id && note.path != path)
    }

    pub fn at(&self, path: &Path) -> Option<&Arc<Entry>> {
        self.notes.iter().find(|note| note.path == path)
    }

    /// Whether nothing was read again to get from one library to the other.
    fn is_same(&self, other: &Self) -> bool {
        self.notes.len() == other.notes.len()
            && self
                .notes
                .iter()
                .zip(&other.notes)
                .all(|(a, b)| Arc::ptr_eq(a, b))
    }

    /// The notes with `query` in their title or text, ignoring capitals. Better matches come
    /// first, and among equals the note that changed last. An empty query finds every note.
    pub fn find(&self, query: &str) -> Vec<Found> {
        let query = fold(query);
        let mut found: Vec<(u8, Found)> = Vec::new();
        for note in &self.notes {
            let title = note.folded_title.find(&query);
            let (rank, at) = match title {
                Some(0) if note.folded_title.len() == query.len() => (0, None),
                Some(0) => (1, None),
                Some(_) => (2, None),
                None => match note.folded_text.find(&query) {
                    Some(at) => (3, Some(at..at + query.len())),
                    None => continue,
                },
            };
            let note = Arc::clone(note);
            found.push((if query.is_empty() { 0 } else { rank }, Found { note, at }));
        }
        found.sort_by_key(|(rank, _)| *rank);
        found.into_iter().map(|(_, found)| found).collect()
    }
}

impl Found {
    pub fn has_excerpt(&self) -> bool {
        self.at.is_some()
    }

    pub fn excerpt(&self) -> Option<Excerpt> {
        const BEFORE: usize = 24;
        const LENGTH: usize = 90;
        let text = &self.note.text;
        let at = self.at.clone()?;
        let mut start = 0;
        if at.start > BEFORE {
            let near = text.floor_char_boundary(at.start - BEFORE);
            // A whole word to start with, if there is one before the match.
            let word = text[near..at.start].find(char::is_whitespace);
            start = near + word.map_or(0, |space| space + 1);
        }
        let end = text.ceil_char_boundary((start + LENGTH).max(at.end).min(text.len()));
        let clean = |part: &str| part.replace(['\n', '\t'], " ");
        let before = clean(&text[start..at.start]);
        let before = before.trim_start();
        let found = clean(&text[at.clone()]);
        let after = clean(&text[at.end..end]);
        Some(Excerpt {
            found: before.len()..before.len() + found.len(),
            text: format!("{before}{found}{}", after.trim_end()),
        })
    }
}

/// Lower case, but only where that takes as many bytes, so that a place in the result is the
/// same place in `text`.
fn fold(text: &str) -> String {
    let lower = |char: char| {
        if char.is_ascii() {
            return char.to_ascii_lowercase();
        }
        let mut lower = char.to_lowercase();
        match (lower.next(), lower.next()) {
            (Some(one), None) if one.len_utf8() == char.len_utf8() => one,
            _ => char,
        }
    };
    text.chars().map(lower).collect()
}

/// Reads the library on a thread of its own.
pub struct Librarian {
    requests: Sender<Request>,
}

enum Request {
    Now,
    Soon,
}

/// While someone types, the folder changes several times a second.
const SOON: Duration = Duration::from_secs(1);

impl Librarian {
    /// Reads all notes in `dir` now. `publish` runs on the reading thread.
    pub fn start(dir: PathBuf, publish: impl Fn(Library) + Send + 'static) -> Self {
        let (requests, inbox) = mpsc::channel();
        thread::spawn(move || {
            let mut library = Library::read(&dir, &Library::default());
            publish(library.clone());
            while let Ok(mut request) = inbox.recv() {
                let due = Instant::now() + SOON;
                while let Request::Soon = request {
                    let left = due.saturating_duration_since(Instant::now());
                    match inbox.recv_timeout(left) {
                        Ok(next) => request = next,
                        Err(RecvTimeoutError::Timeout) => break,
                        Err(RecvTimeoutError::Disconnected) => return,
                    }
                }
                let new = Library::read(&dir, &library);
                let is_news = !new.is_same(&library);
                library = new;
                if is_news || matches!(request, Request::Now) {
                    publish(library.clone());
                }
            }
        });
        Self { requests }
    }

    /// Looks for changed notes now, and publishes in any case.
    pub fn refresh(&self) {
        let _ = self.requests.send(Request::Now);
    }

    /// Looks for changed notes within a second, and publishes only if there are any.
    pub fn refresh_soon(&self) {
        let _ = self.requests.send(Request::Soon);
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Date {
    pub year: i32,
    pub month: u8,
    pub day: u8,
}

impl Date {
    /// Days since some fixed day, in the Gregorian calendar.
    fn number(self) -> i32 {
        // Counting years from March puts the leap day at the end.
        let month = i32::from(self.month);
        let (year, month) = if month > 2 {
            (self.year, month - 3)
        } else {
            (self.year - 1, month + 9)
        };
        let leap_days = year.div_euclid(4) - year.div_euclid(100) + year.div_euclid(400);
        year * 365 + leap_days + (month * 153 + 2) / 5 + i32::from(self.day)
    }

    /// Today, Yesterday, 18 Dec, or 18 Dec 2025 in another year.
    pub fn label(self, today: Self) -> String {
        const MONTHS: [&str; 12] = [
            "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
        ];
        let month = MONTHS[usize::from(self.month.clamp(1, 12) - 1)];
        match today.number() - self.number() {
            0 => "Today".into(),
            1 => "Yesterday".into(),
            _ if self.year == today.year => format!("{} {month}", self.day),
            _ => format!("{} {month} {}", self.day, self.year),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use tempfile::{TempDir, tempdir};

    /// The first note is the newest.
    fn folder(notes: &[(&str, &str)]) -> TempDir {
        let dir = tempdir().unwrap();
        for (age, (name, text)) in notes.iter().enumerate() {
            let path = dir.path().join(name);
            fs::write(&path, text).unwrap();
            let changed = SystemTime::now() - Duration::from_secs(60 * (age as u64 + 1));
            let file = fs::File::options().write(true).open(&path).unwrap();
            file.set_modified(changed).unwrap();
        }
        dir
    }
    fn read(dir: &TempDir) -> Library {
        Library::read(dir.path(), &Library::default())
    }
    fn titles(found: &[Found]) -> Vec<&str> {
        found
            .iter()
            .map(|found| found.note.title.as_str())
            .collect()
    }

    #[test]
    fn titles_match_before_text_and_newer_notes_before_older() {
        let dir = folder(&[
            ("a.md", "# Bread\nsee tea"),
            ("b.md", "# Green Tea"),
            ("Teapot.md", "no heading"),
            ("c.md", "# Old\nTEA time"),
            ("d.md", "# tea"),
            ("e.txt", "tea"),
            ("f.md", "# Coffee"),
        ]);
        let library = read(&dir);
        assert_eq!(
            titles(&library.find("Tea")),
            ["tea", "Teapot", "Green Tea", "Bread", "Old"]
        );
        assert_eq!(library.find("").len(), 6);
        assert_eq!(titles(&library.find(""))[0], "Bread");
        assert!(library.find("cocoa").is_empty());
        assert_eq!(library.titled("TEA ").unwrap().title, "tea");
        assert!(library.titled("te").is_none());
    }

    #[test]
    fn hashtags_are_counted_by_note_and_match_as_a_whole() {
        let dir = folder(&[
            ("a.md", "# A\n#Küche #baking #küche"),
            ("b.md", "# B\nsome #KÜCHE\n```\n#code\n```"),
            ("c.md", "# C\n#bakingtray küche"),
        ]);
        let library = read(&dir);
        let count = |tag: &str, count| (tag.to_owned(), count);
        let all = [
            count("baking", 1),
            count("bakingtray", 1),
            count("küche", 2),
        ];
        assert_eq!(library.tags(""), all);
        assert_eq!(library.tags("Baking"), all[..2]);
        assert_eq!(titles(&library.tagged("Küche")), ["A", "B"]);
        assert_eq!(titles(&library.tagged("baking")), ["A"]);
        let excerpt = library.tagged("küche")[1].excerpt().unwrap();
        assert_eq!(&excerpt.text[excerpt.found], "#KÜCHE");
        assert!(library.tagged("code").is_empty());
    }

    #[test]
    fn suggestions_start_like_what_was_typed() {
        let dir = folder(&[
            ("a.md", "# Flat meeting\n#baking #bay"),
            ("b.md", "# Über uns\n#balcony"),
            ("c.md", "# flat Meeting\n#Baking"),
            ("d.md", "# Flour [old]\n#ba"),
            ("e.md", "# Flour"),
        ]);
        let library = read(&dir);
        let parts = |suggestions: Vec<Suggestion>| -> Vec<(String, String)> {
            let parts = suggestions.into_iter();
            parts.map(|one| (one.rest, one.name)).collect()
        };
        let pair = |rest: &str, name: &str| (rest.to_owned(), name.to_owned());
        assert_eq!(
            parts(library.complete_tag("Ba")),
            [
                pair("king", "#baking"),
                pair("lcony", "#balcony"),
                pair("y", "#bay")
            ]
        );
        let none = Path::new("");
        assert_eq!(
            parts(library.complete_title("fl", none)),
            [pair("at meeting]]", "Flat meeting"), pair("our]]", "Flour")]
        );
        assert_eq!(
            parts(library.complete_title("ÜBER", none)),
            [pair(" uns]]", "Über uns")]
        );
        assert_eq!(
            library.complete_title("", &dir.path().join("a.md"))[0].name,
            "Über uns"
        );
        assert!(library.complete_title("x", none).is_empty());
    }

    #[test]
    fn capitals_do_not_matter_in_any_language() {
        let dir = folder(&[("a.md", "# x\nẞ İ KÜCHE Ärger")]);
        let library = read(&dir);
        for query in ["küche", "KÜCHE", "ärger"] {
            let found = library.find(query);
            let excerpt = found[0].excerpt().unwrap();
            assert_eq!(
                excerpt.text[excerpt.found].to_lowercase(),
                query.to_lowercase()
            );
        }
    }

    #[test]
    fn an_excerpt_is_one_line_around_the_match() {
        let text = "# Bread\nThis time I am changing\none thing only: a colder, longer\nsecond \
            rise. And then there is much more to say about bread, flour, water and salt, so \
            this goes on.";
        let dir = folder(&[("a.md", text), ("b.md", "# B\nü second rise")]);
        let library = read(&dir);
        let found = library.find("Second Rise");
        let excerpt = found[0].excerpt().unwrap();
        assert!(
            excerpt
                .text
                .starts_with("only: a colder, longer second rise. And then")
        );
        assert_eq!(&excerpt.text[excerpt.found.clone()], "second rise");
        assert!(!excerpt.text.contains('\n') && excerpt.text.len() < 110);
        assert_eq!(found[1].excerpt().unwrap().text, "# B ü second rise");
        assert_eq!(library.find("bread")[0].excerpt(), None);
    }

    #[test]
    fn only_changed_notes_are_read_again() {
        let dir = folder(&[("a.md", "# A"), ("b.md", "# B"), ("c.md", "# C")]);
        let before = read(&dir);
        fs::write(dir.path().join("b.md"), "# Better").unwrap();
        fs::remove_file(dir.path().join("c.md")).unwrap();
        let after = Library::read(dir.path(), &before);
        assert_eq!(titles(&after.find("")), ["Better", "A"]);
        assert!(Arc::ptr_eq(&after.notes[1], &before.notes[0]));
    }

    #[test]
    fn the_open_note_is_searched_as_it_is_now() {
        let dir = folder(&[("a.md", "# A\nold"), ("b.md", "# B")]);
        let library = read(&dir).with_note(&dir.path().join("a.md"), "# A\nnew".into());
        assert!(library.find("old").is_empty());
        assert_eq!(titles(&library.find("new")), ["A"]);
        let library = library.with_note(&dir.path().join("c.md"), "# Unsaved".into());
        assert_eq!(titles(&library.find("")), ["Unsaved", "A", "B"]);
        let library = library.without(&dir.path().join("a.md"));
        assert_eq!(titles(&library.find("")), ["Unsaved", "B"]);
    }

    #[test]
    fn a_title_is_found_besides_the_open_note() {
        let dir = folder(&[("a.md", "# Tea"), ("b.md", "# tea"), ("c.md", "# C")]);
        let library = read(&dir);
        let path = |name| dir.path().join(name);
        let other = library.titled_elsewhere("TEA", &path("a.md"));
        assert_eq!(other.unwrap().path, path("b.md"));
        assert!(library.titled_elsewhere("c", &path("c.md")).is_none());
    }

    #[test]
    fn a_later_refresh_reports_only_news() {
        let dir = folder(&[("a.md", "# A")]);
        let (sender, libraries) = mpsc::channel();
        let publish = move |library: Library| sender.send(library.len()).unwrap();
        let librarian = Librarian::start(dir.path().into(), publish);
        let patience = Duration::from_secs(10);
        assert_eq!(libraries.recv_timeout(patience), Ok(1));
        librarian.refresh_soon();
        assert!(libraries.recv_timeout(SOON * 2).is_err());
        fs::write(dir.path().join("b.md"), "").unwrap();
        librarian.refresh_soon();
        assert_eq!(libraries.recv_timeout(patience), Ok(2));
        librarian.refresh();
        assert_eq!(libraries.recv_timeout(patience), Ok(2));
    }

    #[test]
    fn a_missing_folder_is_an_empty_library() {
        let dir = tempdir().unwrap();
        let library = Library::read(&dir.path().join("none"), &Library::default());
        assert!(library.is_empty());
    }

    #[test]
    fn dates_are_short() {
        let date = |year, month, day| Date { year, month, day };
        let label = |a: Date, today| a.label(today);
        assert_eq!(label(date(2026, 12, 21), date(2026, 12, 21)), "Today");
        assert_eq!(label(date(2025, 12, 31), date(2026, 1, 1)), "Yesterday");
        assert_eq!(label(date(2024, 2, 29), date(2024, 3, 1)), "Yesterday");
        assert_eq!(label(date(2026, 2, 28), date(2026, 3, 1)), "Yesterday");
        assert_eq!(label(date(2026, 12, 9), date(2026, 12, 21)), "9 Dec");
        assert_eq!(label(date(2025, 12, 9), date(2026, 12, 21)), "9 Dec 2025");
        assert_eq!(label(date(2026, 12, 22), date(2026, 12, 21)), "22 Dec");
    }
}
