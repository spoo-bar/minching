//! What the app remembers between runs, as `key=value` lines in one small file.

use std::io;
use std::path::{Path, PathBuf};

/// A window rectangle in the workspace coordinates of `GetWindowPlacement`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Placement {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
    pub maximized: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Settings {
    /// `None` means `Documents\Notes`.
    pub notes_dir: Option<PathBuf>,
    pub placement: Option<Placement>,
}

impl Settings {
    /// A missing or damaged file, or a damaged line, falls back to the default.
    pub fn load(_path: &Path) -> Self {
        todo!()
    }
    pub fn save(&self, _path: &Path) -> io::Result<()> {
        todo!()
    }
}
