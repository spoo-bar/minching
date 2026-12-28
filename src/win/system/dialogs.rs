//! The dialogs of Windows.

use super::take_path;
use std::path::{Path, PathBuf};
use windows::Win32::Foundation::{E_ABORT, HWND};
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance};
use windows::Win32::UI::Shell::{
    FOF_ALLOWUNDO, FOF_NOCONFIRMATION, FOF_WANTNUKEWARNING, FOFX_RECYCLEONDELETE,
    FOS_FORCEFILESYSTEM, FOS_PICKFOLDERS, FileOpenDialog, FileOperation, IFileOpenDialog,
    IFileOperation, IShellItem, SHCreateItemFromParsingName, SIGDN_FILESYSPATH,
};
use windows::Win32::UI::WindowsAndMessaging::{
    IDYES, MB_DEFBUTTON2, MB_ICONERROR, MB_ICONWARNING, MB_OK, MB_YESNO, MessageBoxW,
};
use windows::core::{Error, HSTRING, Result, w};

/// Asks for a folder. `None` when the dialog was cancelled.
pub fn pick_folder(owner: HWND) -> Option<PathBuf> {
    unsafe {
        let dialog: IFileOpenDialog =
            CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER).ok()?;
        let options = dialog.GetOptions().ok()?;
        dialog
            .SetOptions(options | FOS_PICKFOLDERS | FOS_FORCEFILESYSTEM)
            .ok()?;
        dialog.Show(Some(owner)).ok()?;
        let folder = dialog.GetResult().ok()?;
        folder.GetDisplayName(SIGDN_FILESYSPATH).ok().map(take_path)
    }
}

/// Moves a file to the Recycle Bin. Where there is none, for example on a network drive, Windows
/// asks before it deletes the file for good.
pub fn recycle(owner: HWND, path: &Path) -> Result<()> {
    unsafe {
        let operation: IFileOperation =
            CoCreateInstance(&FileOperation, None, CLSCTX_INPROC_SERVER)?;
        operation.SetOwnerWindow(owner)?;
        operation.SetOperationFlags(
            FOF_ALLOWUNDO | FOFX_RECYCLEONDELETE | FOF_NOCONFIRMATION | FOF_WANTNUKEWARNING,
        )?;
        let file: IShellItem = SHCreateItemFromParsingName(&HSTRING::from(path), None)?;
        operation.DeleteItem(&file, None)?;
        operation.PerformOperations()?;
        if operation.GetAnyOperationsAborted()?.as_bool() {
            return Err(Error::new(E_ABORT, "it was cancelled"));
        }
    }
    Ok(())
}

pub fn confirm_close(owner: HWND, reason: &str) -> bool {
    let text = HSTRING::from(format!(
        "Minchu could not save your note: {reason}. Close anyway?"
    ));
    let style = MB_YESNO | MB_ICONWARNING | MB_DEFBUTTON2;
    unsafe { MessageBoxW(Some(owner), &text, w!("Minchu"), style) == IDYES }
}

pub fn show_start_error(error: &Error) {
    let text = HSTRING::from(format!("Minchu could not start: {}", error.message()));
    unsafe { MessageBoxW(None, &text, w!("Minchu"), MB_OK | MB_ICONERROR) };
}
