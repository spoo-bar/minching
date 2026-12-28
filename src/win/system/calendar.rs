//! The user's calendar and language.

use crate::date::Date;
use std::time::{SystemTime, UNIX_EPOCH};
use windows::Win32::Foundation::{FILETIME, SYSTEMTIME};
use windows::Win32::Globalization::{
    ENUM_DATE_FORMATS_FLAGS, GetDateFormatEx, GetLocaleInfoEx, GetUserDefaultUILanguage,
    LCIDToLocaleName, LOCALE_SMONTHDAY,
};
use windows::Win32::System::Time::{FileTimeToSystemTime, SystemTimeToTzSpecificLocalTime};
use windows::core::{HSTRING, PCWSTR, h};

/// The day on the user's calendar.
pub fn local_date(time: SystemTime) -> Date {
    // Windows counts in steps of 100 ns from 1601.
    const UNIX_EPOCH_IN_TICKS: u64 = 116_444_736_000_000_000;
    let since = time.duration_since(UNIX_EPOCH).unwrap_or_default();
    let ticks = (since.as_nanos() / 100) as u64 + UNIX_EPOCH_IN_TICKS;
    let ticks = FILETIME {
        dwLowDateTime: ticks as u32,
        dwHighDateTime: (ticks >> 32) as u32,
    };
    let (mut utc, mut local) = (SYSTEMTIME::default(), SYSTEMTIME::default());
    unsafe {
        let _ = FileTimeToSystemTime(&ticks, &mut utc);
        if SystemTimeToTzSpecificLocalTime(None, &utc, &mut local).is_err() {
            local = utc;
        }
    }
    Date {
        year: local.wYear.into(),
        month: local.wMonth as u8,
        day: local.wDay as u8,
    }
}

/// Such as Monday, 21 December, in the language of Windows.
pub fn day_title(day: Date) -> String {
    let day = SYSTEMTIME {
        wYear: day.year as u16,
        wMonth: day.month.into(),
        wDay: day.day.into(),
        ..Default::default()
    };
    // As long as Windows allows a language's name to be.
    let mut language = [0; 85];
    let language = unsafe {
        LCIDToLocaleName(GetUserDefaultUILanguage().into(), Some(&mut language), 0);
        PCWSTR(language.as_ptr())
    };
    // Windows returns lengths that include the null at the end, and 0 for an error.
    let string =
        |text: &[u16], length: i32| String::from_utf16_lossy(&text[..(length.max(1) - 1) as usize]);
    let format = |pattern: &HSTRING| {
        let mut text = [0; 80];
        let none = ENUM_DATE_FORMATS_FLAGS(0);
        let length =
            unsafe { GetDateFormatEx(language, none, Some(&day), pattern, Some(&mut text), None) };
        string(&text, length)
    };
    // Such as d MMMM or MMMM d.
    let mut pattern = [0; 80];
    let length = unsafe { GetLocaleInfoEx(language, LOCALE_SMONTHDAY, Some(&mut pattern)) };
    let pattern = match string(&pattern, length) {
        pattern if pattern.is_empty() => "d MMMM".into(),
        pattern => pattern,
    };
    let (weekday, rest) = (format(h!("dddd")), format(&pattern.into()));
    format!("{weekday}, {rest}")
}
