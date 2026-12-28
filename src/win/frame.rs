//! The window frame without a title bar: its borders, the caption buttons and hit testing.
//! Buttons are measured in DIPs, everything Windows asks about in physical pixels.

use super::app::Control;
use std::sync::atomic::{AtomicIsize, Ordering};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    ClientToScreen, GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow,
    ScreenToClient,
};
use windows::Win32::UI::HiDpi::{GetDpiForWindow, GetSystemMetricsForDpi};
use windows::Win32::UI::WindowsAndMessaging::{
    CallWindowProcW, DefWindowProcW, GWLP_WNDPROC, GetClientRect, GetWindowLongPtrW,
    GetWindowPlacement, HTCAPTION, HTCLIENT, HTCLOSE, HTMAXBUTTON, HTMINBUTTON, HTTOP, IsZoomed,
    MINMAXINFO, NCCALCSIZE_PARAMS, SM_CXPADDEDBORDER, SM_CYSIZEFRAME, SW_SHOWMAXIMIZED,
    SW_SHOWMINIMIZED, SW_SHOWNORMAL, SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE,
    SWP_NOZORDER, SetWindowLongPtrW, SetWindowPlacement, SetWindowPos, ShowWindow, WINDOWPLACEMENT,
    WM_NCCALCSIZE, WM_NCHITTEST, WNDPROC, WPF_RESTORETOMAXIMIZED,
};
use windows::core::Result;
use windows_canvas::{Rect, Vector2};

use crate::settings::Placement;

pub const BUTTON: Vector2 = Vector2 { x: 46.0, y: 32.0 };
pub const BUTTONS: [Control; 3] = [Control::Minimize, Control::Maximize, Control::Close];
const DRAG_STRIP: f32 = 32.0;
const FIRST_SIZE: (f32, f32) = (1200.0, 760.0);
const QUICK_SIZE: (f32, f32) = (520.0, 320.0);
const LEAST_SIZE: (f32, f32) = (320.0, 240.0);

pub fn scale(hwnd: HWND) -> f32 {
    unsafe { GetDpiForWindow(hwnd) as f32 / 96.0 }
}

/// The client area in physical pixels.
pub fn client_size(hwnd: HWND) -> (u32, u32) {
    let mut rect = RECT::default();
    let _ = unsafe { GetClientRect(hwnd, &mut rect) };
    (rect.right as u32, rect.bottom as u32)
}

pub fn button_rect(control: Control, width: f32) -> Rect {
    let from_right = BUTTONS.iter().rev().position(|&button| button == control);
    let x = width - BUTTON.x * (from_right.unwrap_or(0) + 1) as f32;
    Rect::from_xywh(x, 0.0, BUTTON.x, BUTTON.y)
}

pub fn contains(rect: Rect, point: Vector2) -> bool {
    (rect.left..rect.right).contains(&point.x) && (rect.top..rect.bottom).contains(&point.y)
}

/// Splits a mouse message's position. Coordinates are negative on monitors left of the main one.
pub fn point(lparam: LPARAM) -> POINT {
    POINT {
        x: i32::from(lparam.0 as i16),
        y: i32::from((lparam.0 >> 16) as i16),
    }
}

pub fn to_client_dips(hwnd: HWND, mut screen: POINT) -> Vector2 {
    let _ = unsafe { ScreenToClient(hwnd, &mut screen) };
    let scale = scale(hwnd);
    Vector2 {
        x: screen.x as f32 / scale,
        y: screen.y as f32 / scale,
    }
}

pub fn to_screen(hwnd: HWND, rect: Rect) -> RECT {
    let mut origin = POINT::default();
    let _ = unsafe { ClientToScreen(hwnd, &mut origin) };
    let scale = scale(hwnd);
    RECT {
        left: origin.x + (rect.left * scale).floor() as i32,
        top: origin.y + (rect.top * scale).floor() as i32,
        right: origin.x + (rect.right * scale).ceil() as i32,
        bottom: origin.y + (rect.bottom * scale).ceil() as i32,
    }
}

/// The height of the border that resizes the window, in physical pixels.
fn border(hwnd: HWND) -> i32 {
    unsafe {
        let dpi = GetDpiForWindow(hwnd);
        GetSystemMetricsForDpi(SM_CYSIZEFRAME, dpi) + GetSystemMetricsForDpi(SM_CXPADDEDBORDER, dpi)
    }
}

/// Removes the title bar for good.
///
/// Windows asks for the frame's size inside other calls such as `SetWindowPos`, and
/// windows-window does not pass on messages that arrive while it is handling another one. So
/// this answers before windows-window sees the question.
fn remove_title_bar(hwnd: HWND) {
    static NEXT: AtomicIsize = AtomicIsize::new(0);

    unsafe extern "system" fn procedure(
        hwnd: HWND,
        message: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        if message == WM_NCCALCSIZE
            && let Some(result) = calc_size(hwnd, wparam, lparam)
        {
            return LRESULT(result);
        }
        // SAFETY: NEXT holds the procedure that every window of this class started with.
        unsafe {
            let next = std::mem::transmute::<isize, WNDPROC>(NEXT.load(Ordering::Relaxed));
            CallWindowProcW(next, hwnd, message, wparam, lparam)
        }
    }

    unsafe {
        NEXT.store(GetWindowLongPtrW(hwnd, GWLP_WNDPROC), Ordering::Relaxed);
        SetWindowLongPtrW(hwnd, GWLP_WNDPROC, procedure as *const () as isize);
    }
}

/// Answers `WM_NCCALCSIZE`: the standard frame at the sides and bottom, which also keeps the
/// Windows 11 corners and shadow, and no title bar.
fn calc_size(hwnd: HWND, wparam: WPARAM, lparam: LPARAM) -> Option<isize> {
    if wparam.0 == 0 {
        return None;
    }
    unsafe {
        let params = lparam.0 as *mut NCCALCSIZE_PARAMS;
        let top = (*params).rgrc[0].top;
        let result = DefWindowProcW(hwnd, WM_NCCALCSIZE, wparam, lparam);
        // A maximised window is larger than the screen by its borders.
        let inset = if IsZoomed(hwnd).as_bool() {
            border(hwnd)
        } else {
            0
        };
        (*params).rgrc[0].top = top + inset;
        Some(result.0)
    }
}

/// `has_buttons` is false for the quick note, which closes with Esc.
pub fn hit_test(hwnd: HWND, has_buttons: bool, wparam: WPARAM, lparam: LPARAM) -> isize {
    let standard = unsafe { DefWindowProcW(hwnd, WM_NCHITTEST, wparam, lparam) }.0;
    if standard != HTCLIENT as isize {
        return standard;
    }
    let scale = scale(hwnd);
    let at = to_client_dips(hwnd, point(lparam));
    let zoomed = unsafe { IsZoomed(hwnd) }.as_bool();
    if !zoomed && at.y * scale < border(hwnd) as f32 {
        return HTTOP as isize;
    }
    let width = client_size(hwnd).0 as f32 / scale;
    let button = BUTTONS
        .into_iter()
        .filter(|_| has_buttons)
        .find(|&button| contains(button_rect(button, width), at));
    let code = match button {
        Some(Control::Minimize) => HTMINBUTTON,
        Some(Control::Maximize) => HTMAXBUTTON,
        Some(Control::Close) => HTCLOSE,
        _ if at.y < DRAG_STRIP => HTCAPTION,
        _ => HTCLIENT,
    };
    code as isize
}

pub fn button_for(hit: WPARAM) -> Option<Control> {
    match hit.0 as u32 {
        HTMINBUTTON => Some(Control::Minimize),
        HTMAXBUTTON => Some(Control::Maximize),
        HTCLOSE => Some(Control::Close),
        _ => None,
    }
}

pub fn limit_size(hwnd: HWND, lparam: LPARAM) {
    let scale = scale(hwnd);
    let info = lparam.0 as *mut MINMAXINFO;
    unsafe {
        (*info).ptMinTrackSize = POINT {
            x: (LEAST_SIZE.0 * scale) as i32,
            y: (LEAST_SIZE.1 * scale) as i32,
        };
    }
}

/// Takes the title bar off a window that is not shown yet.
pub fn prepare(hwnd: HWND) -> Result<()> {
    remove_title_bar(hwnd);
    // Windows measured the frame while the title bar was still there.
    let flags = SWP_FRAMECHANGED | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE;
    unsafe { SetWindowPos(hwnd, None, 0, 0, 0, 0, flags) }
}

/// Puts the quick note in the middle of the screen that `beside` is on.
pub fn place_quick(hwnd: HWND, beside: HWND) -> Result<()> {
    let near = if beside.is_invalid() { hwnd } else { beside };
    let flags = SWP_NOZORDER | SWP_NOACTIVATE;
    // The first move changes the window's scale to the one of that screen.
    for _ in 0..2 {
        let RECT {
            left,
            top,
            right,
            bottom,
        } = centered(near, QUICK_SIZE, scale(hwnd));
        unsafe { SetWindowPos(hwnd, None, left, top, right - left, bottom - top, flags) }?;
    }
    Ok(())
}

/// Shows the window where it was last time, or centred on the first launch.
pub fn show(hwnd: HWND, placement: Option<Placement>) -> Result<()> {
    unsafe {
        prepare(hwnd)?;
        let Some(placement) = placement else {
            let RECT {
                left,
                top,
                right,
                bottom,
            } = centered(hwnd, FIRST_SIZE, scale(hwnd));
            let flags = SWP_NOZORDER | SWP_NOACTIVATE;
            SetWindowPos(hwnd, None, left, top, right - left, bottom - top, flags)?;
            let _ = ShowWindow(hwnd, SW_SHOWNORMAL);
            return Ok(());
        };
        let command = if placement.maximized {
            SW_SHOWMAXIMIZED
        } else {
            SW_SHOWNORMAL
        };
        SetWindowPlacement(
            hwnd,
            &WINDOWPLACEMENT {
                length: size_of::<WINDOWPLACEMENT>() as u32,
                showCmd: command.0 as u32,
                rcNormalPosition: RECT {
                    left: placement.left,
                    top: placement.top,
                    right: placement.right,
                    bottom: placement.bottom,
                },
                ..Default::default()
            },
        )
    }
}

/// The screen that `near` is on, without the taskbar.
fn work_area(near: HWND) -> RECT {
    let mut info = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    let _ =
        unsafe { GetMonitorInfoW(MonitorFromWindow(near, MONITOR_DEFAULTTONEAREST), &mut info) };
    info.rcWork
}

/// A window of this size in the middle of the screen that `near` is on.
fn centered(near: HWND, size: (f32, f32), scale: f32) -> RECT {
    let work = work_area(near);
    let width = ((size.0 * scale) as i32).min(work.right - work.left);
    let height = ((size.1 * scale) as i32).min(work.bottom - work.top);
    let left = work.left + (work.right - work.left - width) / 2;
    let top = work.top + (work.bottom - work.top - height) / 2;
    RECT {
        left,
        top,
        right: left + width,
        bottom: top + height,
    }
}

/// Where a window goes that opens beside this one: a step down and to the right, so that both can
/// be seen. Where the screen ends, it starts again at the top left.
pub fn placement_beside(hwnd: HWND) -> Option<Placement> {
    let mut place = placement(hwnd)?;
    let step = (BUTTON.y * scale(hwnd)) as i32;
    let work = work_area(hwnd);
    let (width, height) = (place.right - place.left, place.bottom - place.top);
    place.left += step;
    place.top += step;
    if place.left + width > work.right {
        place.left = work.left;
    }
    if place.top + height > work.bottom {
        place.top = work.top;
    }
    place.right = place.left + width;
    place.bottom = place.top + height;
    Some(place)
}

pub fn placement(hwnd: HWND) -> Option<Placement> {
    let mut found = WINDOWPLACEMENT {
        length: size_of::<WINDOWPLACEMENT>() as u32,
        ..Default::default()
    };
    unsafe { GetWindowPlacement(hwnd, &mut found) }.ok()?;
    let minimized = found.showCmd == SW_SHOWMINIMIZED.0 as u32;
    let maximized = found.showCmd == SW_SHOWMAXIMIZED.0 as u32
        || minimized && found.flags.contains(WPF_RESTORETOMAXIMIZED);
    let RECT {
        left,
        top,
        right,
        bottom,
    } = found.rcNormalPosition;
    Some(Placement {
        left,
        top,
        right,
        bottom,
        maximized,
    })
}
