use crate::date::Date;
use crate::{markdown, store};
use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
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
    tags: Vec<(String, Range<usize>)>,
}

impl Entry {
    fn new(path: PathBuf, text: String, modified: SystemTime, size: u64) -> Self {
        let title = store::title(&path, text.lines());
        Self {
            title_id: markdown::title_id(&title),
            folded_title: lowercase_keeping_offsets(&title),
            folded_text: lowercase_keeping_offsets(&text),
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

    /// How well this note matches a folded query, and where if only its text does.
    fn rank(&self, query: &str) -> Option<(Rank, Option<Range<usize>>)> {
        match self.folded_title.find(query) {
            Some(0) if self.folded_title.len() == query.len() => Some((Rank::WholeTitle, None)),
            Some(0) => Some((Rank::TitleStart, None)),
            Some(_) => Some((Rank::InTitle, None)),
            None => {
                let at = self.folded_text.find(query)?;
                Some((Rank::InText, Some(at..at + query.len())))
            }
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct Library {
    notes: Vec<Arc<Entry>>,
}

#[derive(Clone, Debug)]
pub struct Found {
    pub note: Arc<Entry>,
    at: Option<Range<usize>>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Suggestion {
    pub rest: String,
    pub replaced: usize,
    pub inserted: String,
    pub name: String,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Excerpt {
    pub text: String,
    pub found: Range<usize>,
}

impl Library {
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
            // The newest first.
            b.modified
                .cmp(&a.modified)
                .then_with(|| a.title.cmp(&b.title))
        });
        Self { notes }
    }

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

    pub fn recent(&self, count: usize) -> &[Arc<Entry>] {
        &self.notes[..count.min(self.notes.len())]
    }

    #[must_use]
    pub fn without(&self, path: &Path) -> Self {
        let mut notes = self.notes.clone();
        notes.retain(|note| note.path != path);
        Self { notes }
    }

    pub fn tags(&self, start: &str) -> Vec<(String, usize)> {
        let start = markdown::tag_id(start);
        let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
        for note in &self.notes {
            let tags: BTreeSet<&str> = note.tags.iter().map(|(tag, _)| tag.as_str()).collect();
            for tag in tags.into_iter().filter(|tag| tag.starts_with(&start)) {
                *counts.entry(tag).or_default() += 1;
            }
        }
        counts
            .into_iter()
            .map(|(tag, count)| (tag.to_owned(), count))
            .collect()
    }

    pub fn complete_tag(&self, typed: &str) -> Vec<Suggestion> {
        let typed = markdown::tag_id(typed);
        let mut tags = self.tags(&typed);
        tags.sort_by_key(|(_, count)| Reverse(*count));
        tags.into_iter()
            .filter(|(tag, _)| *tag != typed)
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

    pub fn complete_title(&self, typed: &str, open: &Path) -> Vec<Suggestion> {
        const MOST: usize = 50;
        let length = typed.chars().count();
        let typed = typed.to_lowercase();
        let mut seen = HashSet::new();
        self.notes
            .iter()
            .filter(|note| {
                let start: String = note.title.chars().take(length).collect();
                note.path != open
                    && !note.title.contains(['[', ']'])
                    && start.to_lowercase() == typed
                    && seen.insert(&note.title_id)
            })
            .take(MOST)
            .map(|note| {
                let rest: String = note.title.chars().skip(length).collect();
                Suggestion {
                    rest: rest + "]]",
                    replaced: length,
                    inserted: format!("{}]]", note.title),
                    name: note.title.clone(),
                }
            })
            .collect()
    }

    pub fn tagged(&self, tag: &str) -> Vec<Found> {
        let tag = markdown::tag_id(tag);
        self.notes
            .iter()
            .filter_map(|note| {
                let (_, at) = note.tags.iter().find(|(name, _)| *name == tag)?;
                Some(Found {
                    note: Arc::clone(note),
                    at: Some(at.clone()),
                })
            })
            .collect()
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

    pub fn titled_elsewhere(&self, title: &str, path: &Path) -> Option<&Arc<Entry>> {
        let id = markdown::title_id(title);
        self.notes
            .iter()
            .find(|note| note.title_id == id && note.path != path)
    }

    pub fn day_beside(&self, day: Date, later: bool) -> Option<&Arc<Entry>> {
        let days = self.notes.iter().filter_map(|note| {
            let other = Date::of_daily_note(&note.path)?;
            Some((other, note))
        });
        let beside = if later {
            days.filter(|(other, _)| *other > day)
                .min_by_key(|(other, _)| *other)
        } else {
            days.filter(|(other, _)| *other < day)
                .max_by_key(|(other, _)| *other)
        };
        beside.map(|(_, note)| note)
    }

    pub fn at(&self, path: &Path) -> Option<&Arc<Entry>> {
        self.notes.iter().find(|note| note.path == path)
    }

    fn is_same(&self, other: &Self) -> bool {
        self.notes.len() == other.notes.len()
            && self
                .notes
                .iter()
                .zip(&other.notes)
                .all(|(a, b)| Arc::ptr_eq(a, b))
    }

    pub fn find(&self, query: &str) -> Vec<Found> {
        let matching = |note: &Arc<Entry>, at| Found {
            note: Arc::clone(note),
            at,
        };
        if query.is_empty() {
            return self.notes.iter().map(|note| matching(note, None)).collect();
        }
        let query = lowercase_keeping_offsets(query);
        let mut ranked: Vec<(Rank, Found)> = self
            .notes
            .iter()
            .filter_map(|note| {
                let (rank, at) = note.rank(&query)?;
                Some((rank, matching(note, at)))
            })
            .collect();
        // The sort is stable, so equals stay in their order.
        ranked.sort_by_key(|(rank, _)| *rank);
        ranked.into_iter().map(|(_, found)| found).collect()
    }
}

/// Where a note matches a query, the best place first.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Rank {
    WholeTitle,
    TitleStart,
    InTitle,
    InText,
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

fn lowercase_keeping_offsets(text: &str) -> String {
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

pub struct Librarian {
    requests: Sender<Request>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Request {
    Now,
    Soon,
}

const SOON: Duration = Duration::from_secs(1);

impl Librarian {
    pub fn start(dir: PathBuf, publish: impl Fn(Library) + Send + 'static) -> Self {
        let (requests, inbox) = mpsc::channel();
        thread::spawn(move || {
            let mut library = Library::read(&dir, &Library::default());
            publish(library.clone());
            while let Some(request) = next_request(&inbox) {
                let new = Library::read(&dir, &library);
                let is_news = !new.is_same(&library);
                library = new;
                if is_news || request == Request::Now {
                    publish(library.clone());
                }
            }
        });
        Self { requests }
    }

    pub fn refresh(&self) {
        let _ = self.requests.send(Request::Now);
    }

    pub fn refresh_soon(&self) {
        let _ = self.requests.send(Request::Soon);
    }
}

/// Waits until the notes must be read. All that ask for it to happen soon are answered together,
/// unless one asks for it now. `None` once the librarian is gone.
fn next_request(inbox: &Receiver<Request>) -> Option<Request> {
    let mut request = inbox.recv().ok()?;
    let due = Instant::now() + SOON;
    while request == Request::Soon {
        let left = due.saturating_duration_since(Instant::now());
        match inbox.recv_timeout(left) {
            Ok(next) => request = next,
            Err(RecvTimeoutError::Timeout) => break,
            Err(RecvTimeoutError::Disconnected) => return None,
        }
    }
    Some(request)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use tempfile::{TempDir, tempdir};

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
    fn the_day_beside_another_has_a_note() {
        let dir = folder(&[
            ("2026-12-19.md", "# Saturday"),
            ("2026-12-28.md", "# Monday"),
            ("2025-12-30.md", ""),
            ("2026-12-20 2.md", ""),
            ("Plan.md", ""),
        ]);
        let library = read(&dir);
        let date = |month, day| Date {
            year: 2026,
            month,
            day,
        };
        let beside = |day, later| {
            let note = library.day_beside(day, later);
            note.map(|note| note.title.as_str())
        };
        assert_eq!(beside(date(12, 21), false), Some("Saturday"));
        assert_eq!(beside(date(12, 21), true), Some("Monday"));
        assert_eq!(beside(date(12, 19), false), Some("2025-12-30"));
        assert_eq!(beside(date(12, 28), true), None);
    }

    #[test]
    fn a_missing_folder_is_an_empty_library() {
        let dir = tempdir().unwrap();
        let library = Library::read(&dir.path().join("none"), &Library::default());
        assert!(library.is_empty());
    }

    #[test]
    fn a_request_for_now_does_not_wait_for_the_one_before() {
        let dir = folder(&[("a.md", "")]);
        let (sender, libraries) = mpsc::channel();
        let publish = move |library: Library| {
            let _ = sender.send(library.len());
        };
        let librarian = Librarian::start(dir.path().into(), publish);
        let patience = Duration::from_secs(10);
        assert_eq!(libraries.recv_timeout(patience), Ok(1));
        let asked = Instant::now();
        librarian.refresh_soon();
        librarian.refresh();
        assert_eq!(libraries.recv_timeout(patience), Ok(1));
        assert!(asked.elapsed() < SOON);
    }

    #[test]
    fn an_empty_query_finds_every_note_in_its_order() {
        let dir = folder(&[("a.md", "x"), ("b.md", "# Title"), ("c.md", "")]);
        let library = read(&dir);
        let found = library.find("");
        assert!(found.iter().all(|found| !found.has_excerpt()));
        let found: Vec<_> = found.iter().map(|found| &found.note.path).collect();
        let recent: Vec<_> = library.recent(9).iter().map(|note| &note.path).collect();
        assert_eq!(found, recent);
        assert_eq!(found.len(), 3);
    }
}
