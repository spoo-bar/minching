//! Saves on a background thread. The thread owns the timing, so neither a slow disk nor a busy
//! window can delay the other.

use crate::store::FileFormat;
use ropey::Rope;
use std::io;
use std::path::PathBuf;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SaveStatus {
    Saved,
    /// The text is still held in memory and the save is retried every second.
    Failed(String),
}

pub struct Autosaver {}

impl Autosaver {
    /// `report` runs on the save thread after every attempt.
    pub fn start(
        _path: PathBuf,
        _format: FileFormat,
        _report: impl Fn(SaveStatus) + Send + 'static,
    ) -> Self {
        todo!()
    }
    /// Hands over the latest text. It is on disk well within the second that F2 allows.
    pub fn changed(&self, _text: Rope) {
        todo!()
    }
    /// Saves anything outstanding now and waits for the result.
    pub fn flush(&self) -> io::Result<()> {
        todo!()
    }
}
