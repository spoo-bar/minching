//! Reads and writes notes. A crash or a second program never costs any text.

use crate::date::Date;
use crate::markdown;
use ropey::Rope;
use std::ffi::OsString;
use std::fs::{self, File};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::io::{self, BufWriter, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

pub const NOTE_NAME: &str = "Note.md";
const QUICK_NOTE: &str = "Quick note";

const BYTE_ORDER_MARK: &str = "\u{feff}";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LineEnding {
    #[default]
    Lf,
    CrLf,
}

/// What a file needs on save to look the way it was found. In memory lines always end in \n.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FileFormat {
    pub line_ending: LineEnding,
    pub byte_order_mark: bool,
}

/// Tells two contents of a file apart without keeping either in memory.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Version(u64);

impl Version {
    fn of(bytes: &[u8]) -> Self {
        let mut hasher = DefaultHasher::new();
        bytes.hash(&mut hasher);
        Self(hasher.finish())
    }
}

/// What a file held when it was read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Contents {
    pub text: String,
    pub format: FileFormat,
    pub version: Version,
}

#[derive(Debug)]
pub struct OpenNote {
    pub path: PathBuf,
    pub text: String,
    pub format: FileFormat,
    /// `None` when there was no file, so the first save must not replace one.
    pub version: Option<Version>,
    /// A file that exists but cannot be read as UTF-8. It is left alone and a new name is used.
    pub skipped: Option<PathBuf>,
}

impl OpenNote {
    /// A note that has a file.
    fn from_file(path: PathBuf, contents: Contents) -> Self {
        Self {
            path,
            text: contents.text,
            format: contents.format,
            version: Some(contents.version),
            skipped: None,
        }
    }

    /// A note that gets a file at `path` once something is typed.
    fn without_file(path: PathBuf, text: String) -> Self {
        Self {
            path,
            text,
            format: FileFormat::default(),
            version: None,
            skipped: None,
        }
    }
}

/// Opens the note that was open last, or without it the one that changed last. A folder without
/// notes gets a new one.
pub fn open_last_note(dir: &Path, last: Option<&str>) -> io::Result<OpenNote> {
    let last = last
        .map(|name| dir.join(name))
        .filter(|path| path.is_file());
    let Some(path) = last.or_else(|| newest_note(dir)) else {
        return open_note(dir);
    };
    let bytes = read_patiently(&path).map_err(|error| naming(&path, &error))?;
    if let Some(contents) = decode(bytes) {
        return Ok(OpenNote::from_file(path, contents));
    }
    let mut note = open_note(dir)?;
    note.skipped.get_or_insert(path);
    Ok(note)
}

/// How the rest of Minchu writes this path: a note in `dir` as a name in `dir`, however Windows
/// spelled it, and any other file in full.
pub fn resolve(dir: &Path, path: &Path) -> PathBuf {
    let real = fs::canonicalize(path).ok();
    let real_dir = fs::canonicalize(dir).ok();
    match (&real, real_dir) {
        (Some(real), Some(real_dir)) if real.parent() == Some(&real_dir) => {
            dir.join(real.file_name().unwrap_or_default())
        }
        _ => std::path::absolute(path).unwrap_or_else(|_| path.to_owned()),
    }
}

pub fn open_path(path: &Path) -> io::Result<OpenNote> {
    let contents = decode(read_patiently(path)?)
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "it is not readable text"))?;
    Ok(OpenNote::from_file(path.to_owned(), contents))
}

/// Makes a file for a new note with this title, and opens it.
pub fn create(dir: &Path, title: &str) -> io::Result<OpenNote> {
    create_file(dir, title, &format!("# {title}\n"))
}

/// Makes a file for a new note that starts with a hashtag, and opens it.
pub fn create_tagged(dir: &Path, tag: &str) -> io::Result<OpenNote> {
    create_file(dir, "New note", &format!("#{tag} "))
}

fn create_file(dir: &Path, name: &str, text: &str) -> io::Result<OpenNote> {
    let stem = stem_for(name).unwrap_or_else(|| "Note".into());
    let path = write_under_free_name(numbered(dir, &stem), text.as_bytes())?;
    open_path(&path)
}

fn newest_note(dir: &Path) -> Option<PathBuf> {
    let modified = |note: &fs::DirEntry| note.metadata()?.modified();
    let newest = notes(dir).ok()?.max_by_key(|note| modified(note).ok())?;
    Some(newest.path())
}

pub(crate) fn notes(dir: &Path) -> io::Result<impl Iterator<Item = fs::DirEntry>> {
    let is_note = |entry: &fs::DirEntry| {
        let path = entry.path();
        path.extension()
            .is_some_and(|extension| extension.eq_ignore_ascii_case("md"))
            // Asking the file itself takes a while for thousands of notes.
            && entry
                .file_type()
                .is_ok_and(|kind| kind.is_file() || kind.is_symlink() && path.is_file())
    };
    Ok(fs::read_dir(dir)?.filter_map(Result::ok).filter(is_note))
}

/// The same error, with the file that it is about.
fn naming(path: &Path, error: &io::Error) -> io::Error {
    io::Error::new(error.kind(), format!("{}: {error}", path.display()))
}

/// Opens the note in `dir`. A note that does not exist yet opens empty and creates no file.
///
/// Fails when the note exists but cannot be read now, for example because another program locks
/// it. Opening a different note instead would hide what is typed there from the next launch.
pub fn open_note(dir: &Path) -> io::Result<OpenNote> {
    let mut skipped = None;
    let note = first_success(numbered(dir, "Note"), |path| {
        let contents = match read_patiently(&path) {
            Ok(bytes) => decode(bytes),
            Err(error) if is_missing(&error) => {
                return Ok(Some(OpenNote::without_file(path, String::new())));
            }
            Err(_) if path.is_dir() => None,
            Err(error) => return Err(naming(&path, &error)),
        };
        if let Some(contents) = contents {
            return Ok(Some(OpenNote::from_file(path, contents)));
        }
        skipped.get_or_insert(path);
        Ok(None)
    })?;
    Ok(OpenNote { skipped, ..note })
}

/// Reads the note again. `None` when it is missing or not readable as UTF-8.
pub fn read_note(path: &Path) -> io::Result<Option<Contents>> {
    match fs::read(path) {
        Ok(bytes) => Ok(decode(bytes)),
        Err(error) if is_missing(&error) => Ok(None),
        Err(error) => Err(error),
    }
}

/// For Note: Note.md, Note 2.md, Note 3.md and so on.
fn numbered(dir: &Path, stem: &str) -> impl Iterator<Item = PathBuf> {
    let others = (2u64..).map(move |number| format!("{stem} {number}.md"));
    std::iter::once(format!("{stem}.md"))
        .chain(others)
        .map(move |name| dir.join(name))
}

/// For Note.md: Note (other version).md, Note (other version 2).md and so on.
fn copy_names(path: &Path) -> impl Iterator<Item = PathBuf> {
    let stem = path.file_stem().unwrap_or_default().to_owned();
    let numbers = std::iter::once(String::new()).chain((2u64..).map(|number| format!(" {number}")));
    numbers.map(move |number| {
        let mut name = stem.clone();
        name.push(format!(" (other version{number}).md"));
        path.with_file_name(name)
    })
}

/// Tries one name after the other until `attempt` returns something. The names never end.
fn first_success<T>(
    mut names: impl Iterator<Item = PathBuf>,
    mut attempt: impl FnMut(PathBuf) -> io::Result<Option<T>>,
) -> io::Result<T> {
    names
        .find_map(|name| attempt(name).transpose())
        .expect("there is always another name")
}

/// Writes a file under the first of these names that no file has, and returns its path.
fn write_under_free_name(
    names: impl Iterator<Item = PathBuf>,
    bytes: &[u8],
) -> io::Result<PathBuf> {
    first_success(names, |path| {
        let is_free = Draft::write(&path, |file| file.write_all(bytes))?.keep_existing()?;
        Ok(is_free.then_some(path))
    })
}

/// Waits up to a second for a file that another program holds for a moment.
pub(crate) fn read_patiently(path: &Path) -> io::Result<Vec<u8>> {
    for _ in 0..20 {
        match fs::read(path) {
            Err(error) if !is_missing(&error) && !path.is_dir() => {
                std::thread::sleep(Duration::from_millis(50));
            }
            result => return result,
        }
    }
    fs::read(path)
}

pub(crate) fn is_missing(error: &io::Error) -> bool {
    matches!(
        error.kind(),
        io::ErrorKind::NotFound | io::ErrorKind::NotADirectory
    )
}

#[derive(Debug, PartialEq, Eq)]
pub struct Saved {
    pub path: PathBuf,
    pub version: Version,
    /// Where the versions went that another program had saved in the meantime.
    pub copies: Vec<PathBuf>,
}

/// Saves a new note at `path`, or under the first free name like it. A file can turn up after the
/// note was opened, for example when a USB drive is plugged in.
pub fn save_new(path: &Path, text: &Rope, format: FileFormat) -> io::Result<Saved> {
    let bytes = encode(text, format)?;
    let (Some(dir), Some(stem)) = (path.parent(), path.file_stem()) else {
        return Err(io::ErrorKind::InvalidInput.into());
    };
    let path = write_under_free_name(numbered(dir, &stem.to_string_lossy()), &bytes)?;
    Ok(Saved {
        path,
        version: Version::of(&bytes),
        copies: Vec::new(),
    })
}

/// Replaces `path` in one step: after a crash or power cut it holds the old or the new text.
///
/// `known` is the version that `text` is based on. If the file holds anything else by now,
/// another program changed it, and that version is copied beside it first.
pub fn save(path: &Path, text: &Rope, format: FileFormat, mut known: Version) -> io::Result<Saved> {
    let bytes = encode(text, format)?;
    let version = Version::of(&bytes);
    let draft = Draft::write(path, |file| file.write_all(&bytes))?;
    let mut copies = Vec::new();
    // Read as late as possible, and again after a copy, because writing one takes a while.
    while let Some(theirs) = read_if_there(path)? {
        let found = Version::of(&theirs);
        if found == known || found == version {
            break;
        }
        copies.push(save_copy(path, &theirs)?);
        known = found;
    }
    draft.replace_existing()?;
    Ok(Saved {
        path: path.to_owned(),
        version,
        copies,
    })
}

/// Opens the daily note of a day. Without one, a new note with this title opens, and there is no
/// file until something is typed.
pub fn open_day(dir: &Path, day: Date, title: &str) -> io::Result<OpenNote> {
    let path = dir.join(format!("{}.md", day.file_stem()));
    match open_path(&path) {
        Err(error) if is_missing(&error) => {
            Ok(OpenNote::without_file(path, format!("# {title}\n")))
        }
        result => result,
    }
}

/// A quick note that is still empty and has no file.
pub fn quick_note(dir: &Path) -> OpenNote {
    let path = dir.join(format!("{QUICK_NOTE}.md"));
    OpenNote::without_file(path, String::new())
}

/// Whether the file still has the name that every quick note starts with.
pub fn is_unnamed_quick_note(path: &Path) -> bool {
    let stem = path.file_stem().unwrap_or_default().to_string_lossy();
    stem.strip_prefix(QUICK_NOTE).is_some_and(|number| {
        let number = number.trim_start();
        number.bytes().all(|byte| byte.is_ascii_digit())
    })
}

/// Names the file after `title`, and returns its new path. A number tells it from other notes
/// with that title. A daily note keeps its name, because that is its day.
pub fn rename(path: &Path, title: &str) -> io::Result<PathBuf> {
    if Date::of_daily_note(path).is_some() {
        return Ok(path.to_owned());
    }
    let (Some(dir), Some(stem)) = (path.parent(), stem_for(title)) else {
        return Ok(path.to_owned());
    };
    first_success(numbered(dir, &stem), |name| {
        let is_named = name == path || move_unless_taken(path, &name)?;
        Ok(is_named.then_some(name))
    })
}

/// What Windows accepts of `title` as a file name. `None` if nothing is left.
fn stem_for(title: &str) -> Option<String> {
    const LONGEST: usize = 100;
    let allowed = title.replace(
        |char: char| char.is_control() || r#"<>:"/\|?*"#.contains(char),
        " ",
    );
    let words = allowed.split_whitespace().collect::<Vec<_>>().join(" ");
    let cut: String = words
        .trim_start_matches('.')
        .chars()
        .take(LONGEST)
        .collect();
    let stem = cut.trim_matches([' ', '.']);
    match stem {
        "" => None,
        _ if is_device(stem) => Some(format!("_{stem}")),
        _ => Some(stem.to_owned()),
    }
}

/// Whether Windows takes a file with this name for a device, such as CON or COM1.
fn is_device(stem: &str) -> bool {
    let name = stem.split('.').next().unwrap_or_default();
    let name = name.trim_end().to_uppercase();
    let port = name
        .strip_prefix("COM")
        .or_else(|| name.strip_prefix("LPT"));
    matches!(name.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || port.is_some_and(|port| port.chars().count() == 1)
}

/// The first heading, or without one the file name.
pub fn title<L: AsRef<str>>(path: &Path, lines: impl IntoIterator<Item = L>) -> String {
    markdown::title(lines).unwrap_or_else(|| {
        path.file_stem()
            .unwrap_or_default()
            .to_string_lossy()
            .into()
    })
}

/// Changes `[[old]]` to `[[new]]` in every note beside `renamed`. Does nothing while another
/// note still has the old title, because the links may mean that one.
pub fn update_links(renamed: &Path, old: &str, new: &str) -> io::Result<()> {
    let Some(dir) = renamed.parent() else {
        return Ok(());
    };
    if new.contains(['[', ']']) {
        return Ok(());
    }
    let mut linking = Vec::new();
    for note in notes(dir)? {
        let path = note.path();
        if path == renamed {
            continue;
        }
        let Ok(text) = fs::read_to_string(&path) else {
            continue;
        };
        if markdown::same_title(&title(&path, text.lines()), old) {
            return Ok(());
        }
        if replace_links(&text, old, new).is_some() {
            linking.push(path);
        }
    }
    // One note that cannot be written must not keep the others from being updated.
    let mut result = Ok(());
    for path in linking {
        result = result.and(rewrite_links(&path, old, new));
    }
    result
}

fn rewrite_links(path: &Path, old: &str, new: &str) -> io::Result<()> {
    loop {
        let bytes = read_patiently(path)?;
        let text = str::from_utf8(&bytes).ok();
        let Some(text) = text.and_then(|text| replace_links(text, old, new)) else {
            return Ok(());
        };
        let draft = Draft::write(path, |file| file.write_all(text.as_bytes()))?;
        // Another program may have saved the note in the meantime.
        if read_patiently(path)? == bytes {
            return draft.replace_existing();
        }
    }
}

fn replace_links(text: &str, old: &str, new: &str) -> Option<String> {
    let mut links = markdown::links(text);
    links.retain(|link| markdown::same_title(&text[link.clone()], old));
    if links.is_empty() {
        return None;
    }
    let mut replaced = String::with_capacity(text.len());
    let mut at = 0;
    for link in links {
        replaced += &text[at..link.start];
        replaced += new;
        at = link.end;
    }
    Some(replaced + &text[at..])
}

/// A retried save finds the copy that the failed one made, instead of making another.
fn save_copy(path: &Path, bytes: &[u8]) -> io::Result<PathBuf> {
    first_success(copy_names(path), |copy| {
        let is_there = Draft::write(&copy, |file| file.write_all(bytes))?.keep_existing()?
            || fs::read(&copy).is_ok_and(|existing| existing == bytes);
        Ok(is_there.then_some(copy))
    })
}

fn read_if_there(path: &Path) -> io::Result<Option<Vec<u8>>> {
    match read_patiently(path) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(error) if is_missing(&error) => Ok(None),
        Err(error) => Err(error),
    }
}

fn encode(text: &Rope, format: FileFormat) -> io::Result<Vec<u8>> {
    let mut bytes = Vec::with_capacity(text.len_bytes());
    write_note(&mut bytes, text, format)?;
    Ok(bytes)
}

fn decode(bytes: Vec<u8>) -> Option<Contents> {
    let version = Version::of(&bytes);
    let (text, format) = parse(&String::from_utf8(bytes).ok()?);
    Some(Contents {
        text,
        format,
        version,
    })
}

fn write_note(file: &mut impl Write, text: &Rope, format: FileFormat) -> io::Result<()> {
    if format.byte_order_mark {
        file.write_all(BYTE_ORDER_MARK.as_bytes())?;
    }
    for chunk in text.chunks() {
        match format.line_ending {
            LineEnding::Lf => file.write_all(chunk.as_bytes())?,
            LineEnding::CrLf => {
                for piece in chunk.split_inclusive('\n') {
                    match piece.strip_suffix('\n') {
                        Some(line) => {
                            file.write_all(line.as_bytes())?;
                            file.write_all(b"\r\n")?;
                        }
                        None => file.write_all(piece.as_bytes())?,
                    }
                }
            }
        }
    }
    Ok(())
}

fn parse(contents: &str) -> (String, FileFormat) {
    let text = contents.strip_prefix(BYTE_ORDER_MARK);
    let byte_order_mark = text.is_some();
    let text = text.unwrap_or(contents);
    let crlf = text.matches("\r\n").count();
    let lf = text.matches('\n').count() - crlf;
    let format = FileFormat {
        line_ending: if crlf > lf {
            LineEnding::CrLf
        } else {
            LineEnding::Lf
        },
        byte_order_mark,
    };
    (text.replace("\r\n", "\n").replace('\r', "\n"), format)
}

/// Writes a file beside `path` and moves it into place once it is complete and on the disk. On
/// failure `path` is untouched.
pub(crate) fn replace_file(
    path: &Path,
    write: impl FnOnce(&mut BufWriter<File>) -> io::Result<()>,
) -> io::Result<()> {
    Draft::write(path, write)?.replace_existing()
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Existing {
    Replace,
    Keep,
}

/// A complete file beside its target, on the disk but not yet in place. Dropping it removes it.
struct Draft {
    temp: PathBuf,
    target: PathBuf,
}

impl Draft {
    fn write(
        path: &Path,
        write: impl FnOnce(&mut BufWriter<File>) -> io::Result<()>,
    ) -> io::Result<Self> {
        // A link stays a link: its target is what gets replaced.
        let target = fs::canonicalize(path).unwrap_or_else(|_| path.to_owned());
        if let Some(dir) = target.parent() {
            fs::create_dir_all(dir)?;
        }
        let mut name = OsString::from(".");
        name.push(target.file_name().ok_or(io::ErrorKind::InvalidInput)?);
        name.push(".tmp");
        let temp = target.with_file_name(name);
        let draft = Self { temp, target };
        write_to_disk(&draft.temp, write)?;
        Ok(draft)
    }

    fn replace_existing(self) -> io::Result<()> {
        move_into_place(&self.temp, &self.target, Existing::Replace)
    }

    /// Returns `false` if a file was in the way and had to be kept.
    fn keep_existing(self) -> io::Result<bool> {
        move_unless_taken(&self.temp, &self.target)
    }
}

impl Drop for Draft {
    fn drop(&mut self) {
        // It is gone already once it has been moved into place.
        let _ = fs::remove_file(&self.temp);
    }
}

fn write_to_disk(
    path: &Path,
    write: impl FnOnce(&mut BufWriter<File>) -> io::Result<()>,
) -> io::Result<()> {
    let mut file = BufWriter::new(File::create(path)?);
    write(&mut file)?;
    file.into_inner()?.sync_all()
}

/// Returns `false` if there is a file at `to` already. Both files then stay as they are.
fn move_unless_taken(from: &Path, to: &Path) -> io::Result<bool> {
    match move_into_place(from, to, Existing::Keep) {
        Ok(()) => Ok(true),
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => Ok(false),
        Err(error) => Err(error),
    }
}

/// Unlike `std::fs::rename`, this returns only once the move itself is on the disk.
#[cfg(windows)]
fn move_into_place(from: &Path, to: &Path, existing: Existing) -> io::Result<()> {
    use windows::Win32::Storage::FileSystem::{
        MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH, MoveFileExW,
    };
    use windows::core::HSTRING;

    let (from, to) = (HSTRING::from(from), HSTRING::from(to));
    let flags = match existing {
        Existing::Replace => MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
        Existing::Keep => MOVEFILE_WRITE_THROUGH,
    };
    // A virus scanner or the search indexer can hold the old file open for a moment.
    let mut attempt = 0;
    loop {
        if unsafe { MoveFileExW(&from, &to, flags) }.is_ok() {
            return Ok(());
        }
        let error = io::Error::last_os_error();
        if attempt == 10 || error.kind() == io::ErrorKind::AlreadyExists {
            return Err(error);
        }
        attempt += 1;
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[cfg(not(windows))]
fn move_into_place(from: &Path, to: &Path, existing: Existing) -> io::Result<()> {
    match existing {
        Existing::Replace => fs::rename(from, to),
        // Unlike a rename, a link never replaces a file.
        Existing::Keep => fs::hard_link(from, to).and_then(|()| fs::remove_file(from)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    const CRLF: FileFormat = FileFormat {
        line_ending: LineEnding::CrLf,
        byte_order_mark: false,
    };

    /// Saves text that is based on what the file holds now.
    fn save_over(path: &Path, text: &str, format: FileFormat) -> io::Result<Saved> {
        let known = Version::of(&fs::read(path).unwrap_or_default());
        save(path, &Rope::from_str(text), format, known)
    }

    fn read(path: &Path) -> String {
        fs::read_to_string(path).unwrap()
    }

    fn files(dir: &Path) -> Vec<String> {
        let mut names: Vec<_> = fs::read_dir(dir)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        names
    }

    #[test]
    fn a_missing_note_opens_empty_and_creates_nothing() {
        let root = tempdir().unwrap();
        let dir = root.path().join("Notes");
        let note = open_note(&dir).unwrap();
        assert_eq!(note.path, dir.join("Note.md"));
        assert_eq!(note.text, "");
        assert_eq!(note.format, FileFormat::default());
        assert_eq!(note.skipped, None);
        assert!(!dir.exists());
    }

    #[test]
    fn saving_creates_the_folder_and_only_the_note() {
        let root = tempdir().unwrap();
        let dir = root.path().join("Documents").join("Notes");
        let path = dir.join(NOTE_NAME);
        let saved = save_new(
            &path,
            &Rope::from_str("küche 仮名\n"),
            FileFormat::default(),
        )
        .unwrap();
        assert_eq!(saved.path, path);
        assert_eq!(fs::read(&path).unwrap(), "küche 仮名\n".as_bytes());
        assert_eq!(files(&dir), ["Note.md"]);
    }

    #[test]
    fn a_note_keeps_its_line_endings_and_byte_order_mark() {
        for original in [
            "a\nb\n",
            "a\r\nb\r\n",
            "\u{feff}a\r\nb",
            "\u{feff}a\nb",
            "\u{feff}",
        ] {
            let dir = tempdir().unwrap();
            let path = dir.path().join(NOTE_NAME);
            fs::write(&path, original).unwrap();
            let note = open_note(dir.path()).unwrap();
            assert!(!note.text.contains(['\r', '\u{feff}']));
            save_over(&note.path, &note.text, note.format).unwrap();
            assert_eq!(fs::read_to_string(&path).unwrap(), original);
        }
    }

    #[test]
    fn mixed_line_endings_follow_the_majority() {
        let dir = tempdir().unwrap();
        let path = dir.path().join(NOTE_NAME);
        fs::write(&path, "a\r\nb\r\nc\nd\re").unwrap();
        let note = open_note(dir.path()).unwrap();
        assert_eq!(note.text, "a\nb\nc\nd\ne");
        assert_eq!(note.format, CRLF);
        fs::write(&path, "a\r\nb\nc\n").unwrap();
        assert_eq!(open_note(dir.path()).unwrap().format, FileFormat::default());
    }

    #[test]
    fn a_long_note_is_saved_whole() {
        let dir = tempdir().unwrap();
        let path = dir.path().join(NOTE_NAME);
        let line = "Eine Zeile mit Umlauten: äöü.\n";
        save_over(&path, &line.repeat(50_000), CRLF).unwrap();
        let expected = line.replace('\n', "\r\n").repeat(50_000);
        assert!(fs::read_to_string(&path).unwrap() == expected);
    }

    #[test]
    fn unreadable_files_are_left_alone_and_the_next_name_is_used() {
        let dir = tempdir().unwrap();
        fs::write(dir.path().join("Note.md"), b"\xff\xfea\0").unwrap();
        fs::create_dir(dir.path().join("Note 2.md")).unwrap();
        let note = open_note(dir.path()).unwrap();
        assert_eq!(note.path, dir.path().join("Note 3.md"));
        assert_eq!(note.text, "");
        assert_eq!(note.skipped, Some(dir.path().join("Note.md")));

        fs::write(dir.path().join("Note 3.md"), "found").unwrap();
        assert_eq!(open_note(dir.path()).unwrap().text, "found");
        assert_eq!(
            fs::read(dir.path().join("Note.md")).unwrap(),
            b"\xff\xfea\0"
        );
    }

    #[test]
    fn a_notes_folder_that_is_a_file_still_opens_an_empty_note() {
        let dir = tempdir().unwrap();
        let not_a_folder = dir.path().join("Notes");
        fs::write(&not_a_folder, "a file").unwrap();
        let note = open_note(&not_a_folder).unwrap();
        assert_eq!(note.text, "");
        assert!(
            save_new(
                &not_a_folder.join(NOTE_NAME),
                &Rope::from_str("x"),
                note.format
            )
            .is_err()
        );
        assert_eq!(fs::read_to_string(&not_a_folder).unwrap(), "a file");
    }

    #[test]
    fn a_failed_save_keeps_what_was_there_and_cleans_up() {
        let dir = tempdir().unwrap();
        let path = dir.path().join(NOTE_NAME);
        fs::create_dir(&path).unwrap();
        fs::write(path.join("old"), "old").unwrap();
        assert!(save_over(&path, "new", FileFormat::default()).is_err());
        assert_eq!(fs::read_to_string(path.join("old")).unwrap(), "old");
        assert_eq!(files(dir.path()), ["Note.md"]);
    }

    #[cfg(unix)]
    #[test]
    fn saving_through_a_link_updates_its_target() {
        let dir = tempdir().unwrap();
        let target = dir.path().join("elsewhere.md");
        let link = dir.path().join(NOTE_NAME);
        fs::write(&target, "old").unwrap();
        std::os::unix::fs::symlink(&target, &link).unwrap();
        save_over(&link, "new", FileFormat::default()).unwrap();
        assert!(link.symlink_metadata().unwrap().is_symlink());
        assert_eq!(fs::read_to_string(&target).unwrap(), "new");
    }

    #[test]
    fn a_new_note_never_replaces_a_file_that_turned_up_later() {
        let dir = tempdir().unwrap();
        assert_eq!(open_note(dir.path()).unwrap().version, None);
        fs::write(dir.path().join("Note.md"), "years of notes").unwrap();
        fs::create_dir(dir.path().join("Note 2.md")).unwrap();

        let saved = save_new(
            &dir.path().join(NOTE_NAME),
            &Rope::from_str("new"),
            FileFormat::default(),
        )
        .unwrap()
        .path;
        assert_eq!(saved, dir.path().join("Note 3.md"));
        assert_eq!(fs::read_to_string(&saved).unwrap(), "new");
        let old = open_note(dir.path()).unwrap();
        assert_eq!(old.text, "years of notes");
        assert_eq!(files(dir.path()), ["Note 2.md", "Note 3.md", "Note.md"]);
    }

    #[test]
    fn a_version_from_another_program_is_copied_before_it_is_replaced() {
        let dir = tempdir().unwrap();
        let path = dir.path().join(NOTE_NAME);
        fs::write(&path, "both").unwrap();
        let known = open_note(dir.path()).unwrap().version.unwrap();
        // Not UTF-8, so only an exact copy of the bytes keeps it.
        fs::write(&path, b"theirs \xff").unwrap();

        let ours = Rope::from_str("ours");
        let saved = save(&path, &ours, FileFormat::default(), known).unwrap();
        let copy = dir.path().join("Note (other version).md");
        assert_eq!(saved.copies, std::slice::from_ref(&copy));
        assert_eq!(read(&path), "ours");
        assert_eq!(fs::read(&copy).unwrap(), b"theirs \xff");

        let again = Rope::from_str("ours again");
        let saved = save(&path, &again, FileFormat::default(), saved.version).unwrap();
        assert!(saved.copies.is_empty());

        fs::write(&path, "theirs again").unwrap();
        save(&path, &ours, FileFormat::default(), saved.version).unwrap();
        assert_eq!(fs::read(&copy).unwrap(), b"theirs \xff");
        let second = dir.path().join("Note (other version 2).md");
        assert_eq!(read(&second), "theirs again");
        assert_eq!(files(dir.path()).len(), 3);
    }

    #[test]
    fn a_note_is_named_after_its_title() {
        let dir = tempdir().unwrap();
        let name = |title: &str, from: &Path| {
            let path = rename(from, title).unwrap();
            assert_eq!(read(&path), "text");
            path
        };
        let path = dir.path().join(NOTE_NAME);
        fs::write(&path, "text").unwrap();
        let path = name("todo", &path);
        assert_eq!(files(dir.path()), ["todo.md"]);
        let path = name("Todo", &path);
        assert_eq!(files(dir.path()), ["Todo.md"]);
        fs::write(dir.path().join("Plan.md"), "another").unwrap();
        let path = name("Plan", &path);
        assert_eq!(files(dir.path()), ["Plan 2.md", "Plan.md"]);
        assert_eq!(name("Plan", &path), path);
        assert_eq!(name("...", &path), path);
        assert_eq!(read(&dir.path().join("Plan.md")), "another");
    }

    #[test]
    fn a_daily_note_has_a_file_once_it_is_saved_and_keeps_its_name() {
        let dir = tempdir().unwrap();
        let day = Date {
            year: 2026,
            month: 12,
            day: 21,
        };
        let note = open_day(dir.path(), day, "Monday").unwrap();
        assert_eq!((note.text.as_str(), note.version), ("# Monday\n", None));
        assert!(files(dir.path()).is_empty());
        let text = Rope::from_str("# Monday\ntext");
        let saved = save_new(&note.path, &text, note.format).unwrap();
        assert_eq!(rename(&saved.path, "Monday").unwrap(), saved.path);
        assert_eq!(files(dir.path()), ["2026-12-21.md"]);
        let again = open_day(dir.path(), day, "Montag").unwrap();
        assert_eq!(again.text, "# Monday\ntext");
    }

    #[test]
    fn a_title_becomes_a_name_that_windows_accepts() {
        for (title, stem) in [
            ("Grüße an Anna", "Grüße an Anna"),
            ("Call: Jonas / shelves?", "Call Jonas shelves"),
            ("..hidden. ", "hidden"),
            ("con", "_con"),
            ("NUL.txt", "_NUL.txt"),
            ("lpt1", "_lpt1"),
            ("Contact", "Contact"),
            ("COM port", "COM port"),
        ] {
            assert_eq!(stem_for(title).as_deref(), Some(stem));
        }
        assert_eq!(stem_for(" ?.. "), None);
        assert_eq!(stem_for(&"ü".repeat(300)).unwrap().chars().count(), 100);
    }

    #[test]
    fn a_path_is_a_note_only_directly_in_the_folder() {
        let root = tempdir().unwrap();
        let dir = root.path().join("Notes");
        fs::create_dir_all(dir.join("Old")).unwrap();
        for path in ["Notes/a.md", "Notes/Old/b.md", "c.md"] {
            fs::write(root.path().join(path), "").unwrap();
        }
        let detour = dir.join("Old").join("..").join("a.md");
        assert_eq!(resolve(&dir, &detour), dir.join("a.md"));
        for path in [dir.join("Old").join("b.md"), root.path().join("c.md")] {
            assert_eq!(resolve(&dir, &path), path);
        }
        let missing = root.path().join("none.md");
        assert_eq!(resolve(&root.path().join("nowhere"), &missing), missing);
    }

    #[test]
    fn a_created_note_has_its_title_and_replaces_nothing() {
        let dir = tempdir().unwrap();
        let folder = dir.path().join("Notes");
        let note = create(&folder, "Tea: green").unwrap();
        assert_eq!(note.path, folder.join("Tea green.md"));
        assert_eq!(note.text, "# Tea: green\n");
        let second = create(&folder, "Tea? green").unwrap();
        assert_eq!(second.path, folder.join("Tea green 2.md"));
        assert_eq!(read(&note.path), "# Tea: green\n");
        assert_eq!(create(&folder, "?").unwrap().path, folder.join("Note.md"));
    }

    #[test]
    fn links_follow_a_new_title() {
        let dir = tempdir().unwrap();
        let file = |name: &str| dir.path().join(name);
        fs::write(file("New.md"), "# New\n[[Old]]").unwrap();
        fs::write(
            file("a.md"),
            "\u{feff}see [[old]]\r\nand [[Older]]\n`[[Old]]`",
        )
        .unwrap();
        fs::write(file("b.md"), b"[[Old]] \xff").unwrap();
        fs::write(file("c.txt"), "[[Old]]").unwrap();
        update_links(&file("New.md"), "Old", "New").unwrap();
        assert_eq!(
            read(&file("a.md")),
            "\u{feff}see [[New]]\r\nand [[Older]]\n`[[Old]]`"
        );
        assert_eq!(fs::read(file("b.md")).unwrap(), b"[[Old]] \xff");
        assert_eq!(read(&file("c.txt")), "[[Old]]");
        assert_eq!(files(dir.path()).len(), 4);
    }

    #[test]
    fn links_stay_while_another_note_has_the_old_title() {
        let dir = tempdir().unwrap();
        let file = |name: &str| dir.path().join(name);
        fs::write(file("New.md"), "# New").unwrap();
        fs::write(file("Old 2.md"), "# old").unwrap();
        fs::write(file("a.md"), "[[Old]]").unwrap();
        update_links(&file("New.md"), "Old", "New").unwrap();
        assert_eq!(read(&file("a.md")), "[[Old]]");
    }

    #[test]
    fn the_last_note_opens_again_or_else_the_newest() {
        let dir = tempdir().unwrap();
        let open = |last| open_last_note(dir.path(), last).unwrap();
        assert_eq!(open(Some("gone.md")).version, None);
        let old = std::time::SystemTime::now() - Duration::from_secs(60);
        for (name, changed) in [("a.md", old), ("b.md", old + Duration::from_secs(9))] {
            fs::write(dir.path().join(name), name).unwrap();
            let file = File::options().write(true).open(dir.path().join(name));
            file.unwrap().set_modified(changed).unwrap();
        }
        fs::write(dir.path().join("newer.txt"), "").unwrap();
        assert_eq!(open(Some("a.md")).text, "a.md");
        assert_eq!(open(Some("gone.md")).text, "b.md");
        assert_eq!(open(None).text, "b.md");

        fs::write(dir.path().join("a.md"), b"\xff").unwrap();
        let note = open(Some("a.md"));
        assert_eq!(note.skipped, Some(dir.path().join("a.md")));
        assert_eq!(note.version, None);
    }

    #[test]
    fn a_retried_save_does_not_copy_the_same_version_twice() {
        let dir = tempdir().unwrap();
        let path = dir.path().join(NOTE_NAME);
        fs::write(&path, "both").unwrap();
        let known = open_note(dir.path()).unwrap().version.unwrap();
        for _ in 0..2 {
            fs::write(&path, "theirs").unwrap();
            save(&path, &Rope::from_str("ours"), FileFormat::default(), known).unwrap();
        }
        assert_eq!(files(dir.path()), ["Note (other version).md", "Note.md"]);
    }

    #[test]
    fn a_deleted_note_is_saved_again_and_the_same_text_is_no_conflict() {
        let dir = tempdir().unwrap();
        let path = dir.path().join(NOTE_NAME);
        fs::write(&path, "both").unwrap();
        let known = open_note(dir.path()).unwrap().version.unwrap();
        let ours = Rope::from_str("ours");
        fs::remove_file(&path).unwrap();
        save(&path, &ours, FileFormat::default(), known).unwrap();
        assert_eq!(read(&path), "ours");
        save(&path, &ours, FileFormat::default(), known).unwrap();
        assert_eq!(files(dir.path()), ["Note.md"]);
    }

    #[cfg(windows)]
    #[test]
    fn a_locked_note_is_an_error_and_not_a_different_note() {
        use std::os::windows::fs::OpenOptionsExt;
        let dir = tempdir().unwrap();
        let path = dir.path().join(NOTE_NAME);
        fs::write(&path, "locked").unwrap();
        let lock = File::options()
            .read(true)
            .share_mode(0)
            .open(&path)
            .unwrap();
        assert!(open_note(dir.path()).is_err());
        drop(lock);
        assert_eq!(open_note(dir.path()).unwrap().text, "locked");
    }

    #[test]
    fn a_tagged_note_starts_with_its_hashtag() {
        let dir = tempdir().unwrap();
        for name in ["New note.md", "New note 2.md"] {
            let note = create_tagged(dir.path(), "baking").unwrap();
            assert_eq!(note.path, dir.path().join(name));
            assert_eq!(note.text, "#baking ");
            assert!(note.version.is_some());
        }
    }

    #[test]
    fn a_folder_that_is_none_is_an_error() {
        let dir = tempdir().unwrap();
        let file = dir.path().join("file");
        fs::write(&file, "").unwrap();
        assert!(create(&file, "Title").is_err());
        assert!(save_new(&file.join(NOTE_NAME), &Rope::new(), FileFormat::default()).is_err());
        assert!(rename(&file.join(NOTE_NAME), "Title").is_err());
    }
}
