//! Notes on disk: UTF-8 Markdown files that a crash never leaves half written.

use ropey::Rope;
use std::io;
use std::path::{Path, PathBuf};

pub const NOTE_NAME: &str = "Note.md";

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

#[derive(Debug)]
pub struct OpenNote {
    pub path: PathBuf,
    pub text: String,
    pub format: FileFormat,
    /// A file that exists but cannot be read as UTF-8. It is left alone and a new name is used.
    pub skipped: Option<PathBuf>,
}

/// Opens the note in `dir`. A note that does not exist yet opens empty and creates no file.
pub fn open_note(_dir: &Path) -> OpenNote {
    todo!()
}

/// Replaces `path` in one step: after a crash or power cut it holds the old or the new text.
pub fn save(_path: &Path, _text: &Rope, _format: FileFormat) -> io::Result<()> {
    todo!()
}
