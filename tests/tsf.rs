#![cfg(windows)]

use minchu::win::{Minchu, Options};
use std::cell::{Cell, RefCell};
use std::fs;
use std::rc::Rc;
use std::sync::Once;
use std::sync::Once;
use std::time::{Duration, Instant};
use tempfile::TempDir;
use windows::Win32::Foundation::{LPARAM, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::ClientToScreen;
use windows::Win32::System::Com::CoIncrementMTAUsage;
use windows::Win32::System::Com::CoIncrementMTAUsage;
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::Input::KeyboardAndMouse::{VIRTUAL_KEY, VK_ESCAPE, VK_HOME};
use windows::Win32::UI::TextServices::*;
use windows::Win32::UI::WindowsAndMessaging::{
    GetClientRect, GetWindowRect, MSG, PM_REMOVE, PeekMessageW, PostMessageW, SendMessageW,
    WM_CHAR, WM_DPICHANGED, WM_KEYDOWN,
};
use windows::core::{BOOL, Interface, Ref, Result, implement};

const PATIENCE: Duration = Duration::from_secs(10);

#[test]
fn the_emoji_panel_inserts_at_the_caret() {
    let editor = Editor::open("Well done");
    let context = editor.context();
    editor.edit(move |cookie| {
        let place: ITfInsertAtSelection = context.cast()?;
        let text = Vec::from_iter(" 🎉".encode_utf16());
        let flags = INSERT_TEXT_AT_SELECTION_FLAGS(0);
        unsafe { place.InsertTextAtSelection(cookie, flags, &text) }.map(drop)
    });
    assert_eq!(editor.text(), "Well done 🎉");
    editor.type_text("!");
    assert_eq!(editor.text(), "Well done 🎉!");
}

#[test]
fn undo_removes_a_whole_composition() {
    let editor = Editor::open("Name: ");
    let composition = editor.compose(&["k", "か", "かな", "仮名"]);
    editor.edit(move |cookie| unsafe { composition.EndComposition(cookie) });
    assert_eq!(editor.text(), "Name: 仮名");
    editor.undo();
    assert_eq!(editor.text(), "Name: ");
}

#[test]
fn an_edit_by_the_app_ends_a_composition_first() {
    let editor = Editor::open("Name: ");
    editor.compose(&["k", "か"]);
    assert!(!editor.terminated.get());
    editor.type_text("!");
    assert!(
        editor.terminated.get(),
        "the text service still believes that it is composing"
    );
    assert_eq!(editor.text(), "Name: か!");
    editor.undo();
    editor.undo();
    assert_eq!(editor.text(), "Name: ");
}

#[test]
fn a_composition_works_in_the_search_too() {
    let editor = Editor::open("Name: ");
    editor.search();
    assert_eq!(editor.text(), "");
    let composition = editor.compose(&["k", "か", "仮名"]);
    editor.edit(move |cookie| unsafe { composition.EndComposition(cookie) });
    assert_eq!(editor.text(), "仮名");
    editor.press(VK_ESCAPE);
    assert_eq!(editor.text(), "Name: ");
    let composition = editor.compose(&["仮"]);
    editor.edit(move |cookie| unsafe { composition.EndComposition(cookie) });
    assert_eq!(editor.text(), "Name: 仮");
}

#[test]
fn a_text_service_can_read_what_was_typed() {
    let editor = Editor::open("");
    editor.type_text("Grüße 🎉");
    let context = editor.context();
    let read = editor.edit(move |cookie| {
        let all = unsafe { context.GetStart(cookie) }?;
        shift_end(&all, cookie, 100)?;
        read(&all, cookie)
    });
    assert_eq!(read, "Grüße 🎉");
}

#[test]
fn a_text_service_keeps_its_place_while_the_user_types() {
    let editor = Editor::open("one two");
    let context = editor.context();
    let two = editor.edit(move |cookie| {
        let range = unsafe { context.GetStart(cookie) }?;
        shift_end(&range, cookie, 7)?;
        unsafe { range.ShiftStart(cookie, 4, &mut 0, std::ptr::null()) }?;
        Ok(range)
    });
    editor.press(VK_HOME);
    editor.type_text("🎉 zero ");
    assert_eq!(editor.text(), "🎉 zero one two");
    assert_eq!(editor.edit(move |cookie| read(&two, cookie)), "two");
}

#[test]
fn a_text_service_finds_the_caret_on_the_screen() {
    let editor = Editor::open("");
    let window = editor.app.hwnd();
    let (mut client, mut origin) = (RECT::default(), POINT::default());
    let scale = unsafe {
        GetClientRect(window, &mut client).unwrap();
        let _ = ClientToScreen(window, &mut origin);
        GetDpiForWindow(window) as f32 / 96.0
    };
    let empty = editor.caret_on_screen();
    editor.type_text("moving on");
    let after = editor.caret_on_screen();

    let left = origin.x + ((client.right as f32 - 620.0 * scale) / 2.0) as i32;
    let top = origin.y + (104.0 * scale) as i32;
    let line = top..=top + (30.0 * scale) as i32;
    assert!((empty.left - left).abs() <= 3, "{empty:?} is not at {left}");
    for rect in [empty, after] {
        assert!(rect.top < rect.bottom, "{rect:?} has no height");
        assert!(
            line.contains(&rect.top) && line.contains(&rect.bottom),
            "{rect:?} is not in the first line, {line:?}"
        );
    }
    let moved = after.left - empty.left;
    let expected = (40.0 * scale) as i32..(120.0 * scale) as i32;
    assert!(
        expected.contains(&moved),
        "9 letters moved the caret by {moved}"
    );
}

#[test]
fn a_move_to_a_sharper_monitor_brings_no_title_bar() {
    let editor = Editor::open("");
    let window = editor.app.hwnd();
    let mut suggested = RECT {
        left: 40,
        top: 40,
        right: 940,
        bottom: 640,
    };
    let dpi = WPARAM(144 << 16 | 144);
    let mut outer = RECT::default();
    let mut client = POINT::default();
    unsafe {
        SendMessageW(
            window,
            WM_DPICHANGED,
            Some(dpi),
            Some(LPARAM(&raw mut suggested as isize)),
        );
        GetWindowRect(window, &mut outer).unwrap();
        ClientToScreen(window, &mut client).unwrap();
    }
    assert_eq!(outer, suggested, "the window ignored its new size");
    assert_eq!(client.y, outer.top, "a title bar is above the text");
}

struct Editor {
    app: Minchu,
    terminated: Rc<Cell<bool>>,
    _folder: TempDir,
}

impl Editor {
    fn open(text: &str) -> Self {
        keep_com_loaded();
        keep_com_loaded_between_tests();
        let folder = tempfile::tempdir().unwrap();
        fs::write(folder.path().join("Note.md"), text).unwrap();
        let options = Options {
            state_dir: Some(folder.path().join("state")),
            notes_dir: Some(folder.path().into()),
            ..Options::default()
        };
        let app = Minchu::start(options)
            .expect("Minchu did not start")
            .expect("another Minchu uses the same folder");
        let editor = Self {
            app,
            terminated: Rc::default(),
            _folder: folder,
        };
        editor.run_main_loop();
        assert!(
            editor.app.text_input().is_some(),
            "Minchu did not connect to the Text Services Framework"
        );
        editor
    }

    fn run_main_loop(&self) {
        let deadline = Instant::now() + PATIENCE;
        let mut message = MSG::default();
        while unsafe { PeekMessageW(&mut message, None, 0, 0, PM_REMOVE) }.as_bool() {
            self.app.dispatch(&message);
            assert!(Instant::now() < deadline, "the messages never end");
        }
    }

    fn text(&self) -> String {
        self.app.text()
    }

    fn undo(&self) {
        self.app.undo();
        self.run_main_loop();
    }

    fn search(&self) {
        self.app.search();
        self.run_main_loop();
    }

    fn type_text(&self, text: &str) {
        for unit in text.encode_utf16() {
            self.post(WM_CHAR, unit.into());
        }
    }

    fn press(&self, key: VIRTUAL_KEY) {
        self.post(WM_KEYDOWN, key.0.into());
    }

    fn post(&self, message: u32, wparam: usize) {
        let window = Some(self.app.hwnd());
        unsafe { PostMessageW(window, message, WPARAM(wparam), LPARAM(1)) }.unwrap();
        self.run_main_loop();
    }

    fn context(&self) -> ITfContext {
        self.app.text_input().unwrap().context.clone()
    }

    fn edit<R: 'static>(&self, work: impl FnOnce(u32) -> Result<R> + 'static) -> R {
        let done = Rc::new(RefCell::new(None));
        let result = Rc::clone(&done);
        let session: ITfEditSession = EditSession(Cell::new(Some(Box::new(move |cookie| {
            result.replace(Some(work(cookie)));
        }))))
        .into();
        let input = self.app.text_input().unwrap();
        let flags = TF_ES_SYNC | TF_ES_READWRITE;
        unsafe {
            input
                .context
                .RequestEditSession(input.client_id, &session, flags)
        }
        .expect("the request for access failed")
        .ok()
        .expect("access was denied");
        self.run_main_loop();
        let result = done.take().expect("Windows did not run the edit");
        result.expect("the edit failed")
    }

    fn compose(&self, steps: &[&str]) -> ITfComposition {
        let before = self.text();
        let context = self.context();
        let sink: ITfCompositionSink = CompositionSink(Rc::clone(&self.terminated)).into();
        let composition = self.edit(move |cookie| {
            let composer: ITfContextComposition = context.cast()?;
            let caret = selection(&context, cookie)?;
            unsafe { composer.StartComposition(cookie, &caret, &sink) }
        });
        for step in steps {
            let (context, composition) = (self.context(), composition.clone());
            let text = Vec::from_iter(step.encode_utf16());
            self.edit(move |cookie| unsafe {
                let range = composition.GetRange()?;
                range.SetText(cookie, 0, &text)?;
                range.Collapse(cookie, TF_ANCHOR_END)?;
                let caret = TF_SELECTION {
                    range: std::mem::ManuallyDrop::new(Some(range)),
                    style: TF_SELECTIONSTYLE::default(),
                };
                context.SetSelection(cookie, &[caret])
            });
            assert_eq!(self.text(), format!("{before}{step}"));
        }
        composition
    }

    fn caret_on_screen(&self) -> RECT {
        let context = self.context();
        let (rect, clipped) = self.edit(move |cookie| {
            let caret = selection(&context, cookie)?;
            let (mut rect, mut clipped) = (RECT::default(), BOOL::default());
            unsafe {
                let view = context.GetActiveView()?;
                view.GetTextExt(cookie, &caret, &mut rect, &mut clipped)?;
            }
            Ok((rect, clipped))
        });
        assert!(!clipped.as_bool(), "the visible caret counts as clipped");
        rect
    }
}

/// The app has one main thread, but here each test has its own. Without this, Windows unloads its
/// components when the last thread that uses COM ends, while the `windows` crate still keeps
/// pointers to them for the next test.
fn keep_com_loaded() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        unsafe { CoIncrementMTAUsage() }.expect("COM did not start");
    });
}

/// Every test has a thread of its own. When the last one that uses COM ends, Windows unloads
/// objects that windows-core still keeps a pointer to.
fn keep_com_loaded_between_tests() {
    static KEPT: Once = Once::new();
    KEPT.call_once(|| {
        unsafe { CoIncrementMTAUsage() }.unwrap();
    });
}

fn selection(context: &ITfContext, cookie: u32) -> Result<ITfRange> {
    let mut selection = [TF_SELECTION::default()];
    let mut count = 0;
    unsafe { context.GetSelection(cookie, TF_DEFAULT_SELECTION, &mut selection, &mut count) }?;
    let [selection] = selection;
    let range = std::mem::ManuallyDrop::into_inner(selection.range);
    Ok(range.expect("there is no selection"))
}

fn shift_end(range: &ITfRange, cookie: u32, by: i32) -> Result<()> {
    unsafe { range.ShiftEnd(cookie, by, &mut 0, std::ptr::null()) }
}

fn read(range: &ITfRange, cookie: u32) -> Result<String> {
    let (mut text, mut len) = ([0; 100], 0);
    unsafe { range.GetText(cookie, 0, &mut text, &mut len) }?;
    Ok(String::from_utf16_lossy(&text[..len as usize]))
}

type Work = Box<dyn FnOnce(u32)>;

#[implement(ITfEditSession, Agile = false)]
struct EditSession(Cell<Option<Work>>);
// SAFETY: these tests use COM on one thread only.
unsafe impl Send for EditSession {}
unsafe impl Sync for EditSession {}

impl ITfEditSession_Impl for EditSession_Impl {
    fn DoEditSession(&self, cookie: u32) -> Result<()> {
        if let Some(work) = self.0.take() {
            work(cookie);
        }
        Ok(())
    }
}

#[implement(ITfCompositionSink, Agile = false)]
struct CompositionSink(Rc<Cell<bool>>);
// SAFETY: these tests use COM on one thread only.
unsafe impl Send for CompositionSink {}
unsafe impl Sync for CompositionSink {}

impl ITfCompositionSink_Impl for CompositionSink_Impl {
    fn OnCompositionTerminated(&self, _: u32, _: Ref<ITfComposition>) -> Result<()> {
        self.0.set(true);
        Ok(())
    }
}
