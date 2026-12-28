//! Copies and pastes text.

use std::time::Duration;
use windows::Win32::Foundation::{GlobalFree, HANDLE, HGLOBAL, HWND};
use windows::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, GetClipboardData, OpenClipboard, SetClipboardData,
};
use windows::Win32::System::Memory::{
    GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock,
};
use windows::Win32::System::Ole::CF_UNICODETEXT;
use windows::core::{Error, Result};

/// Text in memory ends its lines with \n only.
pub fn normalize_newlines(text: &str) -> String {
    text.replace("\r\n", "\n").replace('\r', "\n")
}

struct Clipboard;

impl Clipboard {
    /// Another program may hold the clipboard for a moment, so this tries for about 100 ms.
    pub(super) fn open(owner: HWND) -> Result<Self> {
        let mut attempt = 0;
        loop {
            match unsafe { OpenClipboard(Some(owner)) } {
                Ok(()) => return Ok(Self),
                Err(error) if attempt == 10 => return Err(error),
                Err(_) => attempt += 1,
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    }
}

impl Drop for Clipboard {
    fn drop(&mut self) {
        let _ = unsafe { CloseClipboard() };
    }
}

pub fn copy_text(owner: HWND, text: &str) -> Result<()> {
    let wide: Vec<u16> = text
        .replace('\n', "\r\n")
        .encode_utf16()
        .chain([0])
        .collect();
    let _clipboard = Clipboard::open(owner)?;
    unsafe {
        EmptyClipboard()?;
        let memory = GlobalAlloc(GMEM_MOVEABLE, size_of_val(&wide[..]))?;
        let target = GlobalLock(memory).cast::<u16>();
        let stored = if target.is_null() {
            Err(Error::from_thread())
        } else {
            target.copy_from_nonoverlapping(wide.as_ptr(), wide.len());
            let _ = GlobalUnlock(memory);
            SetClipboardData(CF_UNICODETEXT.0.into(), Some(HANDLE(memory.0)))
        };
        // The clipboard owns the memory only once it has accepted it.
        stored.map(drop).inspect_err(|_| {
            let _ = GlobalFree(Some(memory));
        })
    }
}

pub fn paste_text(owner: HWND) -> Option<String> {
    let _clipboard = Clipboard::open(owner).ok()?;
    unsafe {
        let memory = HGLOBAL(GetClipboardData(CF_UNICODETEXT.0.into()).ok()?.0);
        let source = GlobalLock(memory).cast::<u16>();
        if source.is_null() {
            return None;
        }
        let units = std::slice::from_raw_parts(source, GlobalSize(memory) / 2);
        let end = units.iter().position(|&unit| unit == 0);
        let text = String::from_utf16_lossy(&units[..end.unwrap_or(units.len())]);
        let _ = GlobalUnlock(memory);
        Some(normalize_newlines(&text))
    }
}
