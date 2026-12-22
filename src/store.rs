use ropey::Rope;
use std::ffi::OsString;
use std::fs::{self, File};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::io::{self, BufWriter, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

pub const NOTE_NAME: &str = "Note.md";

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

/// Opens the note in `dir`. A note that does not exist yet opens empty and creates no file.
///
/// Fails when the note exists but cannot be read now, for example because another program locks
/// it. Opening a different note instead would hide what is typed there from the next launch.
pub fn open_note(dir: &Path) -> io::Result<OpenNote> {
    let mut skipped = None;
    for path in names(dir) {
        let contents = match read_patiently(&path) {
            Ok(bytes) => decode(bytes),
            Err(error) if is_missing(&error) => {
                return Ok(OpenNote {
                    path,
                    text: String::new(),
                    format: FileFormat::default(),
                    version: None,
                    skipped,
                });
            }
            Err(_) if path.is_dir() => None,
            Err(error) => {
                let message = format!("{}: {error}", path.display());
                return Err(io::Error::new(error.kind(), message));
            }
        };
        if let Some(contents) = contents {
            return Ok(OpenNote {
                path,
                text: contents.text,
                format: contents.format,
                version: Some(contents.version),
                skipped,
            });
        }
        skipped.get_or_insert(path);
    }
    unreachable!("there is always another name")
}

/// Reads the note again. `None` when it is missing or not readable as UTF-8.
pub fn read_note(path: &Path) -> io::Result<Option<Contents>> {
    match fs::read(path) {
        Ok(bytes) => Ok(decode(bytes)),
        Err(error) if is_missing(&error) => Ok(None),
        Err(error) => Err(error),
    }
}

/// Note.md, Note 2.md, Note 3.md and so on.
fn names(dir: &Path) -> impl Iterator<Item = PathBuf> {
    let others = (2u64..).map(|number| format!("Note {number}.md"));
    std::iter::once(NOTE_NAME.to_owned())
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

/// Saves a new note in `dir` under the first free name. A file can turn up after the note was
/// opened, for example when a USB drive is plugged in.
pub fn save_new(dir: &Path, text: &Rope, format: FileFormat) -> io::Result<Saved> {
    let bytes = encode(text, format)?;
    for path in names(dir) {
        if Draft::write(&path, |file| file.write_all(&bytes))?.keep_existing()? {
            return Ok(Saved {
                path,
                version: Version::of(&bytes),
                copies: Vec::new(),
            });
        }
    }
    unreachable!("there is always another name")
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

/// A retried save finds the copy that the failed one made, instead of making another.
fn save_copy(path: &Path, bytes: &[u8]) -> io::Result<PathBuf> {
    for copy in copy_names(path) {
        if Draft::write(&copy, |file| file.write_all(bytes))?.keep_existing()?
            || fs::read(&copy).is_ok_and(|existing| existing == bytes)
        {
            return Ok(copy);
        }
    }
    unreachable!("there is always another name")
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
        match move_into_place(&self.temp, &self.target, Existing::Keep) {
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => Ok(false),
            result => result.map(|()| true),
        }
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
        let saved = save_new(&dir, &Rope::from_str("küche 仮名\n"), FileFormat::default()).unwrap();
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
        assert!(save_new(&not_a_folder, &Rope::from_str("x"), note.format).is_err());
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

        let saved = save_new(dir.path(), &Rope::from_str("new"), FileFormat::default())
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
}
