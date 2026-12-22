//! Text input through the Text Services Framework: the emoji panel, dictation, handwriting and
//! input for languages such as Japanese.
//!
//! TSF counts UTF-16 code units, which it calls ACPs. The rest of the app counts chars. This is
//! the only file that converts between the two.
//!
//! Text services read and write the note through [`TextStore`], and only while they hold its
//! lock. The app makes its own changes from the main loop, where nothing can hold the lock, and
//! reports them afterwards through [`TextInput::notify`].

use super::app::{App, Events, TextEdit};
use super::frame;
use super::shell::Shell;
use super::system::normalize_newlines;
use ropey::Rope;
use std::cell::{Cell, RefCell};
use std::ops::Range;
use std::rc::{Rc, Weak};
use windows::Win32::Foundation::{E_INVALIDARG, E_NOTIMPL, E_UNEXPECTED, HWND, POINT, RECT, S_OK};
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, FORMATETC, IDataObject};
use windows::Win32::System::Ole::{CONNECT_E_ADVISELIMIT, CONNECT_E_NOCONNECTION};
use windows::Win32::UI::Input::KeyboardAndMouse::GetFocus;
use windows::Win32::UI::TextServices::*;
use windows::Win32::UI::WindowsAndMessaging::{
    IsIconic, MSG, WM_KEYDOWN, WM_KEYUP, WM_SYSKEYDOWN, WM_SYSKEYUP,
};
use windows::core::{
    BOOL, ComObject, Error, GUID, HRESULT, IUnknown, Interface, PCWSTR, PWSTR, Ref, Result,
    implement,
};

/// The store has one view of the note, the window.
const VIEW: u32 = 1;
const READ: u32 = TS_LF_READ.0;
const READ_WRITE: u32 = TS_LF_READWRITE.0;

/// The app's connection to TSF.
pub struct TextInput {
    pub thread_manager: ITfThreadMgr,
    pub client_id: u32,
    pub context: ITfContext,
    keys: ITfKeystrokeMgr,
    documents: ITfDocumentMgr,
    store: ComObject<TextStore>,
}

impl TextInput {
    pub fn activate(shell: &Rc<Shell>) -> Result<Self> {
        unsafe {
            let thread_manager: ITfThreadMgr =
                CoCreateInstance(&CLSID_TF_ThreadMgr, None, CLSCTX_INPROC_SERVER)?;
            let client_id = thread_manager.Activate()?;
            let documents = thread_manager.CreateDocumentMgr()?;
            let store = ComObject::new(TextStore {
                shell: Rc::downgrade(shell),
                sink: RefCell::default(),
                lock: Cell::new(0),
                wanted: Cell::new(0),
                composition: RefCell::default(),
            });
            let mut context = None;
            let mut cookie = 0;
            let unknown: IUnknown = store.to_interface();
            documents.CreateContext(client_id, 0, &unknown, &mut context, &mut cookie)?;
            let context = context.ok_or(E_UNEXPECTED)?;
            documents.Push(&context)?;
            // This reports the window's previous document, which is none and comes back as an
            // error. A real failure would show in SetFocus.
            let _ = thread_manager.AssociateFocus(shell.hwnd(), &documents);
            if GetFocus() == shell.hwnd() {
                thread_manager.SetFocus(&documents)?;
            }
            Ok(Self {
                keys: thread_manager.cast()?,
                thread_manager,
                client_id,
                context,
                documents,
                store,
            })
        }
    }

    pub fn close(&self) {
        unsafe {
            let _ = self.documents.Pop(TF_POPF_ALL);
            let _ = self.thread_manager.Deactivate();
        }
    }

    /// Offers a key to the text services first. Returns whether one of them used it.
    pub fn takes_key(&self, message: &MSG) -> bool {
        let (key, info) = (message.wParam, message.lParam);
        let used = |answer: Result<BOOL>| answer.is_ok_and(|eaten| eaten.as_bool());
        unsafe {
            match message.message {
                WM_KEYDOWN | WM_SYSKEYDOWN => {
                    used(self.keys.TestKeyDown(key, info)) && used(self.keys.KeyDown(key, info))
                }
                WM_KEYUP | WM_SYSKEYUP => {
                    used(self.keys.TestKeyUp(key, info)) && used(self.keys.KeyUp(key, info))
                }
                _ => false,
            }
        }
    }

    /// Ends a running composition and keeps its text, so that the app can edit safely.
    pub fn end_composition(&self) {
        let composition = self.store.composition.borrow().clone();
        if let Some(composition) = composition
            && let Ok(services) = self.context.cast::<ITfContextOwnerCompositionServices>()
        {
            let _ = unsafe { services.TerminateComposition(&composition) };
        }
    }

    /// Tells the text services what the app itself changed.
    pub fn notify(&self, events: &Events) {
        let Some((sink, mask)) = self.store.sink.borrow().clone() else {
            return;
        };
        unsafe {
            if mask & TS_AS_TEXT_CHANGE != 0 {
                for edit in &events.edits {
                    let _ = sink.OnTextChange(TS_ST_NONE, &acp_change(edit));
                }
            }
            if mask & TS_AS_SEL_CHANGE != 0 && events.selection {
                let _ = sink.OnSelectionChange();
            }
            if mask & TS_AS_LAYOUT_CHANGE != 0 && events.layout {
                let _ = sink.OnLayoutChange(TS_LC_CHANGE, VIEW);
            }
        }
    }
}

fn acp(text: &Rope, at: usize) -> i32 {
    text.char_to_utf16_cu(at) as i32
}

fn acp_change(edit: &TextEdit) -> TS_TEXTCHANGE {
    TS_TEXTCHANGE {
        acpStart: acp(&edit.before, edit.change.start),
        acpOldEnd: acp(&edit.before, edit.change.old_end),
        acpNewEnd: acp(&edit.after, edit.change.new_end),
    }
}

/// Checks a range from a text service. An end of -1 means the end of the note.
fn check_range(text: &Rope, start: i32, end: i32) -> Result<Range<usize>> {
    let len = text.len_utf16_cu();
    let end = if end == -1 { len as i32 } else { end };
    if start < 0 || start > end || end as usize > len {
        return Err(TS_E_INVALIDPOS.into());
    }
    Ok(start as usize..end as usize)
}

/// Rounds outwards, so that half of a surrogate pair selects the whole character.
fn chars(text: &Rope, units: Range<usize>) -> Range<usize> {
    let start = text.utf16_cu_to_char(units.start);
    let end = text.utf16_cu_to_char(units.end);
    let cut = text.char_to_utf16_cu(end) < units.end;
    start..end + usize::from(cut)
}

/// The text from a UTF-16 position on, which may be the second half of a surrogate pair.
fn units_from(text: &Rope, start: usize) -> impl Iterator<Item = u16> {
    let first = text.utf16_cu_to_char(start);
    text.chars_at(first)
        .flat_map(|char| {
            let mut buffer = [0; 2];
            let len = char.encode_utf16(&mut buffer).len();
            buffer.into_iter().take(len)
        })
        .skip(start - text.char_to_utf16_cu(first))
}

/// The note as TSF sees it.
#[implement(ITextStoreACP, ITfContextOwnerCompositionSink, Agile = false)]
pub struct TextStore {
    shell: Weak<Shell>,
    sink: RefCell<Option<(ITextStoreACPSink, u32)>>,
    /// The lock a text service holds now: 0, `READ` or `READ_WRITE`.
    lock: Cell<u32>,
    /// The lock requested while another was held, granted right after it.
    wanted: Cell<u32>,
    composition: RefCell<Option<ITfCompositionView>>,
}

// SAFETY: COM calls the store only in the single-threaded apartment that made it, because it is
// not agile. The thread of the window owns that apartment and drops the store.
unsafe impl Send for TextStore {}
unsafe impl Sync for TextStore {}

impl TextStore {
    fn shell(&self) -> Result<Rc<Shell>> {
        self.shell.upgrade().ok_or(E_UNEXPECTED.into())
    }

    fn with<R>(&self, f: impl FnOnce(&mut App) -> Result<R>) -> Result<R> {
        self.shell()?.with(f).unwrap_or(Err(E_UNEXPECTED.into()))
    }

    fn require(&self, lock: u32) -> Result<()> {
        if self.lock.get() & lock == lock {
            Ok(())
        } else {
            Err(TS_E_NOLOCK.into())
        }
    }

    fn grant(&self, sink: &ITextStoreACPSink, lock: u32) -> HRESULT {
        self.lock.set(lock);
        let result = unsafe { sink.OnLockGranted(TEXT_STORE_LOCK_FLAGS(lock)) };
        self.lock.set(0);
        let composing = self.composing_units();
        let _ = self.with(|app| {
            let composing = composing.map(|units| chars(app.text(), units));
            app.text_service_done(composing);
            Ok(())
        });
        match result {
            Ok(()) => S_OK,
            Err(error) => error.code(),
        }
    }

    /// TSF moves the composition's range along with the text, so ask instead of tracking it.
    fn composing_units(&self) -> Option<Range<usize>> {
        let composition = self.composition.borrow().clone()?;
        let (mut start, mut len) = (0, 0);
        unsafe {
            let range: ITfRangeACP = composition.GetRange().ok()?.cast().ok()?;
            range.GetExtent(&mut start, &mut len).ok()?;
        }
        let units = self.with(|app| check_range(app.text(), start, start + len));
        units.ok()
    }

    /// Replaces text on behalf of a text service and leaves the caret after it.
    fn replace(&self, units: Range<usize>, text: &PCWSTR, len: u32) -> Result<TS_TEXTCHANGE> {
        let text = if len == 0 {
            String::new()
        } else if text.is_null() {
            return Err(E_INVALIDARG.into());
        } else {
            let units = unsafe { std::slice::from_raw_parts(text.0, len as usize) };
            normalize_newlines(&String::from_utf16_lossy(units))
        };
        self.with(|app| {
            let range = chars(app.text(), units);
            let start = acp(app.text(), range.start);
            let old_end = acp(app.text(), range.end);
            app.text_service_replace(range, &text);
            Ok(TS_TEXTCHANGE {
                acpStart: start,
                acpOldEnd: old_end,
                acpNewEnd: start + text.encode_utf16().count() as i32,
            })
        })
    }

    fn selected_units(app: &App) -> Range<usize> {
        let range = app.selection().range();
        let text = app.text();
        text.char_to_utf16_cu(range.start)..text.char_to_utf16_cu(range.end)
    }
}

fn check_view(view: u32) -> Result<()> {
    if view == VIEW {
        Ok(())
    } else {
        Err(E_INVALIDARG.into())
    }
}

impl ITextStoreACP_Impl for TextStore_Impl {
    fn AdviseSink(&self, riid: *const GUID, punk: Ref<IUnknown>, mask: u32) -> Result<()> {
        if riid.is_null() || unsafe { *riid } != ITextStoreACPSink::IID {
            return Err(E_INVALIDARG.into());
        }
        let offered: IUnknown = punk.ok()?.cast()?;
        let new: ITextStoreACPSink = offered.cast().map_err(|_| Error::from(E_UNEXPECTED))?;
        let mut sink = self.sink.borrow_mut();
        if let Some((current, _)) = &*sink
            && current.cast::<IUnknown>()? != offered
        {
            return Err(CONNECT_E_ADVISELIMIT.into());
        }
        *sink = Some((new, mask));
        Ok(())
    }

    fn UnadviseSink(&self, punk: Ref<IUnknown>) -> Result<()> {
        let offered: IUnknown = punk.ok()?.cast()?;
        let current = self.sink.borrow().clone();
        match current {
            Some((current, _)) if current.cast::<IUnknown>()? == offered => {
                self.sink.replace(None);
                Ok(())
            }
            _ => Err(CONNECT_E_NOCONNECTION.into()),
        }
    }

    fn RequestLock(&self, flags: u32) -> Result<HRESULT> {
        let sink = self.sink.borrow().clone().map(|(sink, _)| sink);
        let sink = sink.ok_or(E_UNEXPECTED)?;
        let lock = flags & READ_WRITE;
        if lock & READ == 0 {
            return Err(E_INVALIDARG.into());
        }
        if self.lock.get() != 0 {
            if flags & TS_LF_SYNC != 0 {
                return Ok(TS_E_SYNCHRONOUS);
            }
            self.wanted.set(self.wanted.get() | lock);
            return Ok(TS_S_ASYNC);
        }
        let result = self.grant(&sink, lock);
        while self.wanted.get() != 0 {
            // The service that asked was told TS_S_ASYNC, so nobody waits for this result.
            let _ = self.grant(&sink, self.wanted.take());
        }
        self.shell()?.wake();
        Ok(result)
    }

    fn GetStatus(&self) -> Result<TS_STATUS> {
        Ok(TS_STATUS {
            dwDynamicFlags: 0,
            dwStaticFlags: TS_SS_NOHIDDENTEXT,
        })
    }

    fn QueryInsert(
        &self,
        start: i32,
        end: i32,
        _len: u32,
        result_start: *mut i32,
        result_end: *mut i32,
    ) -> Result<()> {
        if result_start.is_null() || result_end.is_null() {
            return Err(E_INVALIDARG.into());
        }
        self.with(|app| check_range(app.text(), start, end))?;
        unsafe {
            *result_start = start;
            *result_end = end;
        }
        Ok(())
    }

    fn GetSelection(
        &self,
        index: u32,
        count: u32,
        selection: *mut TS_SELECTION_ACP,
        fetched: *mut u32,
    ) -> Result<()> {
        if selection.is_null() || fetched.is_null() {
            return Err(E_INVALIDARG.into());
        }
        unsafe { *fetched = 0 };
        self.require(READ)?;
        if index != TS_DEFAULT_SELECTION && index != 0 {
            return Err(TS_E_NOSELECTION.into());
        }
        if count == 0 {
            return Ok(());
        }
        let (units, backwards) = self.with(|app| {
            let backwards = app.selection().head < app.selection().anchor;
            Ok((TextStore::selected_units(app), backwards))
        })?;
        unsafe {
            *selection = TS_SELECTION_ACP {
                acpStart: units.start as i32,
                acpEnd: units.end as i32,
                style: TS_SELECTIONSTYLE {
                    ase: if backwards { TS_AE_START } else { TS_AE_END },
                    fInterimChar: false.into(),
                },
            };
            *fetched = 1;
        }
        Ok(())
    }

    fn SetSelection(&self, count: u32, selection: *const TS_SELECTION_ACP) -> Result<()> {
        if selection.is_null() || count != 1 {
            return Err(E_INVALIDARG.into());
        }
        self.require(READ_WRITE)?;
        let selection = unsafe { *selection };
        self.with(|app| {
            let units = check_range(app.text(), selection.acpStart, selection.acpEnd)?;
            let range = chars(app.text(), units);
            app.text_service_select(range, selection.style.ase == TS_AE_START);
            Ok(())
        })
    }

    fn GetText(
        &self,
        start: i32,
        end: i32,
        plain: PWSTR,
        plain_size: u32,
        plain_len: *mut u32,
        runs: *mut TS_RUNINFO,
        runs_size: u32,
        runs_len: *mut u32,
        next: *mut i32,
    ) -> Result<()> {
        if plain_len.is_null()
            || runs_len.is_null()
            || next.is_null()
            || (plain.is_null() && plain_size != 0)
            || (runs.is_null() && runs_size != 0)
        {
            return Err(E_INVALIDARG.into());
        }
        unsafe {
            *plain_len = 0;
            *runs_len = 0;
            *next = start;
        }
        self.require(READ)?;
        self.with(|app| {
            let text = app.text();
            let mut units = check_range(text, start, end)?;
            if plain_size != 0 {
                units.end = units.end.min(units.start + plain_size as usize);
            }
            if units.is_empty() {
                return Ok(());
            }
            unsafe {
                if plain_size != 0 {
                    for (at, unit) in units_from(text, units.start).take(units.len()).enumerate() {
                        plain.0.add(at).write(unit);
                    }
                    *plain_len = units.len() as u32;
                }
                if runs_size != 0 {
                    *runs = TS_RUNINFO {
                        uCount: units.len() as u32,
                        r#type: TS_RT_PLAIN,
                    };
                    *runs_len = 1;
                }
                *next = units.end as i32;
            }
            Ok(())
        })
    }

    fn SetText(
        &self,
        _flags: u32,
        start: i32,
        end: i32,
        text: &PCWSTR,
        len: u32,
    ) -> Result<TS_TEXTCHANGE> {
        self.require(READ_WRITE)?;
        let units = self.with(|app| check_range(app.text(), start, end))?;
        self.replace(units, text, len)
    }

    fn GetFormattedText(&self, _start: i32, _end: i32) -> Result<IDataObject> {
        Err(E_NOTIMPL.into())
    }

    fn GetEmbedded(&self, _at: i32, _service: *const GUID, _riid: *const GUID) -> Result<IUnknown> {
        Err(E_NOTIMPL.into())
    }

    fn QueryInsertEmbedded(
        &self,
        _service: *const GUID,
        _format: *const FORMATETC,
    ) -> Result<BOOL> {
        Ok(false.into())
    }

    fn InsertEmbedded(
        &self,
        _flags: u32,
        _start: i32,
        _end: i32,
        _object: Ref<IDataObject>,
    ) -> Result<TS_TEXTCHANGE> {
        Err(E_NOTIMPL.into())
    }

    fn InsertTextAtSelection(
        &self,
        flags: u32,
        text: &PCWSTR,
        len: u32,
        start: *mut i32,
        end: *mut i32,
        change: *mut TS_TEXTCHANGE,
    ) -> Result<()> {
        let query_only = flags & TS_IAS_QUERYONLY != 0;
        self.require(if query_only { READ } else { READ_WRITE })?;
        let units = self.with(|app| Ok(TextStore::selected_units(app)))?;
        let (from, to) = if query_only {
            (units.start as i32, units.end as i32)
        } else {
            let done = self.replace(units, text, len)?;
            if !change.is_null() {
                unsafe { *change = done };
            }
            (done.acpStart, done.acpNewEnd)
        };
        // With TS_IAS_NOQUERY the caller may pass null for these.
        unsafe {
            if !start.is_null() {
                *start = from;
            }
            if !end.is_null() {
                *end = to;
            }
        }
        Ok(())
    }

    fn InsertEmbeddedAtSelection(
        &self,
        _flags: u32,
        _object: Ref<IDataObject>,
        _start: *mut i32,
        _end: *mut i32,
        _change: *mut TS_TEXTCHANGE,
    ) -> Result<()> {
        Err(E_NOTIMPL.into())
    }

    // The note is plain text, so it has no attributes. The requests succeed and
    // RetrieveRequestedAttrs then returns none.

    fn RequestSupportedAttrs(&self, _flags: u32, _count: u32, _filter: *const GUID) -> Result<()> {
        Ok(())
    }

    fn RequestAttrsAtPosition(
        &self,
        _at: i32,
        _count: u32,
        _filter: *const GUID,
        _flags: u32,
    ) -> Result<()> {
        Ok(())
    }

    fn RequestAttrsTransitioningAtPosition(
        &self,
        _at: i32,
        _count: u32,
        _filter: *const GUID,
        _flags: u32,
    ) -> Result<()> {
        Ok(())
    }

    fn FindNextAttrTransition(
        &self,
        _start: i32,
        halt: i32,
        _count: u32,
        _filter: *const GUID,
        _flags: u32,
        next: *mut i32,
        found: *mut BOOL,
        offset: *mut i32,
    ) -> Result<()> {
        if next.is_null() || found.is_null() || offset.is_null() {
            return Err(E_INVALIDARG.into());
        }
        unsafe {
            *next = halt;
            *found = false.into();
            *offset = 0;
        }
        Ok(())
    }

    fn RetrieveRequestedAttrs(
        &self,
        _count: u32,
        _values: *mut TS_ATTRVAL,
        fetched: *mut u32,
    ) -> Result<()> {
        if fetched.is_null() {
            return Err(E_INVALIDARG.into());
        }
        unsafe { *fetched = 0 };
        Ok(())
    }

    fn GetEndACP(&self) -> Result<i32> {
        self.require(READ)?;
        self.with(|app| Ok(app.text().len_utf16_cu() as i32))
    }

    fn GetActiveView(&self) -> Result<u32> {
        Ok(VIEW)
    }

    fn GetACPFromPoint(&self, view: u32, screen: *const POINT, flags: u32) -> Result<i32> {
        check_view(view)?;
        if screen.is_null() {
            return Err(E_INVALIDARG.into());
        }
        self.require(READ)?;
        let point = frame::to_client_dips(self.shell()?.hwnd(), unsafe { *screen });
        self.with(|app| {
            let hit = app.hit(point);
            if !hit.inside && flags & GXFPF_NEAREST == 0 {
                return Err(TS_E_INVALIDPOINT.into());
            }
            let at = if flags & GXFPF_ROUND_NEAREST != 0 {
                hit.caret.at
            } else {
                hit.chars.start
            };
            Ok(acp(app.text(), at))
        })
    }

    fn GetTextExt(
        &self,
        view: u32,
        start: i32,
        end: i32,
        rect: *mut RECT,
        clipped: *mut BOOL,
    ) -> Result<()> {
        check_view(view)?;
        if rect.is_null() || clipped.is_null() {
            return Err(E_INVALIDARG.into());
        }
        self.require(READ)?;
        let hwnd = self.shell()?.hwnd();
        let (area, cut) = self.with(|app| {
            let units = check_range(app.text(), start, end)?;
            Ok(app.visible_area(chars(app.text(), units)))
        })?;
        // Text that cannot be seen is a valid answer: an empty rectangle.
        let area = area.filter(|_| !unsafe { IsIconic(hwnd) }.as_bool());
        unsafe {
            *clipped = (cut || area.is_none()).into();
            *rect = area.map_or(RECT::default(), |area| frame::to_screen(hwnd, area));
        }
        Ok(())
    }

    fn GetScreenExt(&self, view: u32) -> Result<RECT> {
        check_view(view)?;
        let hwnd = self.shell()?.hwnd();
        if unsafe { IsIconic(hwnd) }.as_bool() {
            return Ok(RECT::default());
        }
        self.with(|app| Ok(frame::to_screen(hwnd, app.client_area())))
    }

    fn GetWnd(&self, view: u32) -> Result<HWND> {
        check_view(view)?;
        Ok(self.shell()?.hwnd())
    }
}

impl ITfContextOwnerCompositionSink_Impl for TextStore_Impl {
    fn OnStartComposition(&self, composition: Ref<ITfCompositionView>) -> Result<BOOL> {
        self.composition.replace(composition.cloned());
        self.with(|app| {
            app.composition_started();
            Ok(true.into())
        })
    }

    fn OnUpdateComposition(
        &self,
        _composition: Ref<ITfCompositionView>,
        _new_range: Ref<ITfRange>,
    ) -> Result<()> {
        // The range is read once the text service releases its lock.
        Ok(())
    }

    fn OnEndComposition(&self, _composition: Ref<ITfCompositionView>) -> Result<()> {
        self.composition.replace(None);
        self.with(|app| {
            app.composition_ended();
            Ok(())
        })
    }
}
