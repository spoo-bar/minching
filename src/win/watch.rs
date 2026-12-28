//! Watches a folder for changes by other programs.

use std::path::Path;
use std::thread::{self, JoinHandle};
use windows::Win32::Foundation::{HANDLE, WAIT_OBJECT_0};
use windows::Win32::Storage::FileSystem::{
    FILE_NOTIFY_CHANGE_FILE_NAME, FILE_NOTIFY_CHANGE_LAST_WRITE, FILE_NOTIFY_CHANGE_SIZE,
    FindCloseChangeNotification, FindFirstChangeNotificationW, FindNextChangeNotification,
};
use windows::Win32::System::Threading::{CreateEventW, INFINITE, SetEvent, WaitForMultipleObjects};
use windows::core::{HSTRING, Owned, Result};

pub struct FolderWatch {
    stop: Owned<HANDLE>,
    thread: Option<JoinHandle<()>>,
}

struct Stop(HANDLE);
// SAFETY: any thread may wait for an event, and the watch joins this one before it closes it.
unsafe impl Send for Stop {}

impl FolderWatch {
    pub fn start(folder: &Path, changed: impl Fn() + Send + 'static) -> Result<Self> {
        let folder = HSTRING::from(folder);
        let stop = unsafe { Owned::new(CreateEventW(None, true, false, None)?) };
        let stopped = Stop(*stop);
        let thread = thread::spawn(move || {
            let stopped = stopped;
            watch(&folder, stopped.0, changed);
        });
        Ok(Self {
            stop,
            thread: Some(thread),
        })
    }

    pub fn is_running(&self) -> bool {
        self.thread
            .as_ref()
            .is_some_and(|thread| !thread.is_finished())
    }
}

impl Drop for FolderWatch {
    fn drop(&mut self) {
        let _ = unsafe { SetEvent(*self.stop) };
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

fn watch(folder: &HSTRING, stopped: HANDLE, changed: impl Fn()) {
    let kinds =
        FILE_NOTIFY_CHANGE_FILE_NAME | FILE_NOTIFY_CHANGE_LAST_WRITE | FILE_NOTIFY_CHANGE_SIZE;
    unsafe {
        let Ok(changes) = FindFirstChangeNotificationW(folder, false, kinds) else {
            return;
        };
        changed();
        let second = WAIT_OBJECT_0.0 + 1;
        while WaitForMultipleObjects(&[stopped, changes], false, INFINITE).0 == second
            && FindNextChangeNotification(changes).is_ok()
        {
            changed();
        }
        let _ = FindCloseChangeNotification(changes);
    }
}
