//! The jump list, which Windows shows for the taskbar icon.

use super::system::Trace;
use std::cell::OnceCell;
use std::collections::HashMap;
use std::mem::ManuallyDrop;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;
use std::time::SystemTime;
use windows::Win32::Foundation::PROPERTYKEY;
use windows::Win32::System::Com::StructuredStorage::{
    PROPVARIANT, PROPVARIANT_0, PROPVARIANT_0_0, PROPVARIANT_0_0_0,
};
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx,
};
use windows::Win32::System::Variant::VT_LPWSTR;
use windows::Win32::UI::Shell::Common::{IObjectArray, IObjectCollection};
use windows::Win32::UI::Shell::PropertiesSystem::IPropertyStore;
use windows::Win32::UI::Shell::{
    DestinationList, EnumerableObjectCollection, ICustomDestinationList, IShellLinkW, SHStrDupW,
    ShellLink,
};
use windows::core::{GUID, HSTRING, Interface, Result, w};

/// How many recent notes the list has.
pub const RECENT: usize = 5;

const PKEY_TITLE: PROPERTYKEY = PROPERTYKEY {
    fmtid: GUID::from_u128(0xf29f85e0_4ff9_1068_ab91_08002b27b3d9),
    pid: 2,
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RecentNote {
    pub title: String,
    pub path: PathBuf,
    pub modified: SystemTime,
}

/// Writes the list on a thread of its own, because Windows stores it in a file.
pub struct JumpList {
    options: String,
    trace: Option<Trace>,
    writer: OnceCell<Sender<Vec<RecentNote>>>,
}

impl JumpList {
    /// `options` go before the arguments of every row, so that it finds this Minchu.
    pub fn new(options: String, trace: Option<Trace>) -> Self {
        Self {
            options,
            trace,
            writer: OnceCell::new(),
        }
    }

    pub fn show(&self, notes: Vec<RecentNote>) {
        let writer = self.writer.get_or_init(|| {
            let (sender, inbox) = mpsc::channel::<Vec<RecentNote>>();
            let (options, trace) = (self.options.clone(), self.trace);
            thread::spawn(move || keep_writing(&options, trace, &inbox));
            sender
        });
        let _ = writer.send(notes);
    }
}

/// Writes the list whenever other notes arrive.
fn keep_writing(options: &str, trace: Option<Trace>, inbox: &Receiver<Vec<RecentNote>>) {
    let _ = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
    let mut removed = HashMap::new();
    let mut shown = None;
    while let Ok(notes) = inbox.recv() {
        let notes = inbox.try_iter().last().unwrap_or(notes);
        if shown.as_ref() == Some(&notes) {
            continue;
        }
        if let Ok(titles) = write(options, &notes, &mut removed)
            && let Some(trace) = trace
        {
            trace.line(format_args!("jump {}", titles.join("|")));
        }
        shown = Some(notes);
    }
}

/// Returns the titles of the notes that the list has now.
fn write(
    options: &str,
    notes: &[RecentNote],
    removed: &mut HashMap<String, SystemTime>,
) -> Result<Vec<String>> {
    unsafe {
        let list: ICustomDestinationList =
            CoCreateInstance(&DestinationList, None, CLSCTX_INPROC_SERVER)?;
        let mut slots = 0;
        let gone: IObjectArray = list.BeginList(&mut slots)?;
        // Windows refuses a list with a row that the user has just removed. It comes back once
        // the note has changed.
        for index in 0..gone.GetCount()? {
            removed.insert(arguments_of(&gone.GetAt(index)?)?, SystemTime::now());
        }
        let recent: IObjectCollection =
            CoCreateInstance(&EnumerableObjectCollection, None, CLSCTX_INPROC_SERVER)?;
        let mut titles = Vec::new();
        for note in notes {
            let arguments = format!("{options}{}", quoted(&note.path));
            if removed.get(&arguments).is_none_or(|at| note.modified > *at) {
                recent.AddObject(&link(&note.title, &arguments)?)?;
                titles.push(note.title.clone());
            }
        }
        // This fails if the user has turned off recent items in the settings of Windows. The
        // tasks are shown all the same.
        if !titles.is_empty() && list.AppendCategory(w!("Recent notes"), &recent).is_err() {
            titles.clear();
        }
        let tasks: IObjectCollection =
            CoCreateInstance(&EnumerableObjectCollection, None, CLSCTX_INPROC_SERVER)?;
        tasks.AddObject(&link("Today’s note", &format!("{options}--today"))?)?;
        tasks.AddObject(&link("Quick note", &format!("{options}--quick"))?)?;
        list.AddUserTasks(&tasks)?;
        list.CommitList()?;
        Ok(titles)
    }
}

/// The arguments tell the rows apart.
fn arguments_of(link: &IShellLinkW) -> Result<String> {
    let mut text = [0u16; 2048];
    unsafe { link.GetArguments(&mut text) }?;
    let end = text.iter().position(|&unit| unit == 0).unwrap_or(0);
    Ok(String::from_utf16_lossy(&text[..end]))
}

/// A row that starts Minchu with these arguments.
fn link(title: &str, arguments: &str) -> Result<IShellLinkW> {
    let exe = HSTRING::from(std::env::current_exe()?.as_path());
    unsafe {
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
        link.SetPath(&exe)?;
        link.SetArguments(&HSTRING::from(arguments))?;
        link.SetIconLocation(&exe, 0)?;
        // The variant frees the text.
        let title = PROPVARIANT {
            Anonymous: PROPVARIANT_0 {
                Anonymous: ManuallyDrop::new(PROPVARIANT_0_0 {
                    vt: VT_LPWSTR,
                    Anonymous: PROPVARIANT_0_0_0 {
                        pwszVal: SHStrDupW(&HSTRING::from(title))?,
                    },
                    ..Default::default()
                }),
            },
        };
        let properties: IPropertyStore = link.cast()?;
        properties.SetValue(&PKEY_TITLE, &title)?;
        properties.Commit()?;
        Ok(link)
    }
}

/// A path as one argument of a command line. Windows allows no quotes in paths, but a backslash
/// before the closing quote would escape it.
pub fn quoted(path: &Path) -> String {
    let path = path.display().to_string();
    let end = if path.ends_with('\\') { "\\" } else { "" };
    format!("\"{path}{end}\"")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_path_is_one_argument() {
        assert_eq!(
            quoted(Path::new(r"C:\My notes\a.md")),
            r#""C:\My notes\a.md""#
        );
        assert_eq!(quoted(Path::new(r"D:\")), r#""D:\\""#);
    }
}
