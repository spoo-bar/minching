//! Minchu, a notes app for Windows.
//!
//! The modules here know nothing of Windows, so their tests run anywhere. What is on the screen and
//! everything else that needs Windows is in `win`.

pub mod autosave;
pub mod chrome;
pub mod date;
pub mod document;
pub mod library;
pub mod markdown;
pub mod settings;
pub mod shortcut;
pub mod spelling;
pub mod store;
pub mod theme;
#[cfg(windows)]
pub mod win;
