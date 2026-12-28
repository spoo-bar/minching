//! Days on the calendar, for daily notes and the dates in the search.

use std::ops::Range;
use std::path::Path;

/// A day on the calendar.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Date {
    pub year: i32,
    pub month: u8,
    pub day: u8,
}

impl Date {
    /// The day of a daily note, which is called like 2026-12-21.md.
    pub fn of_daily_note(path: &Path) -> Option<Self> {
        let stem = path.file_stem()?.to_str()?;
        let digits = |range: Range<usize>| -> Option<u16> {
            let part = stem.get(range)?;
            let only_digits = part.bytes().all(|byte| byte.is_ascii_digit());
            only_digits.then(|| part.parse().ok())?
        };
        let date = Self {
            year: digits(0..4)?.into(),
            month: digits(5..7)?.try_into().ok()?,
            day: digits(8..10)?.try_into().ok()?,
        };
        (date.file_stem() == stem && date.exists()).then_some(date)
    }

    /// What a daily note's file is called, without .md.
    pub fn file_stem(self) -> String {
        let Self { year, month, day } = self;
        format!("{year:04}-{month:02}-{day:02}")
    }

    fn exists(self) -> bool {
        let leap = self.year % 4 == 0 && (self.year % 100 != 0 || self.year % 400 == 0);
        let days = match self.month {
            1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
            4 | 6 | 9 | 11 => 30,
            2 if leap => 29,
            2 => 28,
            _ => return false,
        };
        (1..=days).contains(&self.day)
    }

    /// Days since some fixed day, in the Gregorian calendar.
    fn number(self) -> i32 {
        // Counting years from March puts the leap day at the end.
        let month = i32::from(self.month);
        let (year, month) = if month > 2 {
            (self.year, month - 3)
        } else {
            (self.year - 1, month + 9)
        };
        let leap_days = year.div_euclid(4) - year.div_euclid(100) + year.div_euclid(400);
        year * 365 + leap_days + (month * 153 + 2) / 5 + i32::from(self.day)
    }

    /// Today, Yesterday, 18 Dec, or 18 Dec 2025 in another year.
    pub fn label(self, today: Self) -> String {
        const MONTHS: [&str; 12] = [
            "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
        ];
        let month = MONTHS[usize::from(self.month.clamp(1, 12) - 1)];
        match today.number() - self.number() {
            0 => "Today".into(),
            1 => "Yesterday".into(),
            _ if self.year == today.year => format!("{} {month}", self.day),
            _ => format!("{} {month} {}", self.day, self.year),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_daily_note_is_called_after_its_day() {
        let of = |name: &str| Date::of_daily_note(Path::new(name));
        let date = Date {
            year: 2026,
            month: 2,
            day: 9,
        };
        assert_eq!(of("Notes/2026-02-09.md"), Some(date));
        assert_eq!(date.file_stem(), "2026-02-09");
        assert!(of("2024-02-29.md").is_some());
        for name in [
            "2026-02-29.md",
            "2026-13-01.md",
            "2026-00-10.md",
            "2026-2-9.md",
            "2026-02-09 2.md",
            "2026_02_09.md",
            "+026-02-09.md",
            "Note.md",
            "20\u{fc}6-02-09.md",
        ] {
            assert_eq!(of(name), None, "{name}");
        }
    }

    #[test]
    fn dates_are_short() {
        let date = |year, month, day| Date { year, month, day };
        let label = |a: Date, today| a.label(today);
        assert_eq!(label(date(2026, 12, 21), date(2026, 12, 21)), "Today");
        assert_eq!(label(date(2025, 12, 31), date(2026, 1, 1)), "Yesterday");
        assert_eq!(label(date(2024, 2, 29), date(2024, 3, 1)), "Yesterday");
        assert_eq!(label(date(2026, 2, 28), date(2026, 3, 1)), "Yesterday");
        assert_eq!(label(date(2026, 12, 9), date(2026, 12, 21)), "9 Dec");
        assert_eq!(label(date(2025, 12, 9), date(2026, 12, 21)), "9 Dec 2025");
        assert_eq!(label(date(2026, 12, 22), date(2026, 12, 21)), "22 Dec");
    }
}
