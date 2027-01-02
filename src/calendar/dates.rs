//! Date sums for the calendar (Gregorian, pure), and the names and first
//! weekday of the user's own Windows region.

use crate::i18n::{tr, trf};
use windows::Win32::Foundation::{FILETIME, SYSTEMTIME};
use windows::Win32::Globalization::{ENUM_DATE_FORMATS_FLAGS, GetDateFormatEx, GetLocaleInfoEx, LOCALE_IFIRSTDAYOFWEEK};
use windows::Win32::System::SystemInformation::GetLocalTime;
use windows::Win32::System::Time::{FileTimeToSystemTime, SystemTimeToTzSpecificLocalTime};
use windows::core::{HSTRING, PCWSTR};

/// Cells in the month grid: six weeks always hold a month.
pub const CELLS: usize = 42;
/// Windows' date functions know the years 1601..=30827; far fewer will do.
const YEARS: std::ops::RangeInclusive<i32> = 1700..=2500;

#[derive(Clone, Copy, PartialEq, Eq, Debug, PartialOrd, Ord)]
pub struct Day {
    pub year: i32,
    /// 1..=12
    pub month: u8,
    pub day: u8,
}

impl Day {
    pub fn today() -> Day {
        let t = unsafe { GetLocalTime() };
        Day { year: t.wYear.into(), month: t.wMonth as u8, day: t.wDay as u8 }
    }

    /// The local day of a file's time (100 ns since 1601, UTC).
    pub fn of_file_time(t: u64) -> Option<Day> {
        let ft = FILETIME { dwLowDateTime: t as u32, dwHighDateTime: (t >> 32) as u32 };
        let (mut utc, mut local) = (SYSTEMTIME::default(), SYSTEMTIME::default());
        unsafe {
            FileTimeToSystemTime(&ft, &mut utc).ok()?;
            SystemTimeToTzSpecificLocalTime(None, &utc, &mut local).ok()?;
        }
        Some(Day { year: local.wYear.into(), month: local.wMonth as u8, day: local.wDay as u8 })
    }

    /// Days since 1 January 1970.
    pub fn number(self) -> i64 {
        // Years counted from March put the leap day last.
        let y = i64::from(self.year) - i64::from(self.month <= 2);
        let era = y.div_euclid(400);
        let yoe = y.rem_euclid(400);
        let m = (i64::from(self.month) + 9) % 12;
        let doy = (153 * m + 2) / 5 + i64::from(self.day) - 1;
        era * 146_097 + yoe * 365 + yoe / 4 - yoe / 100 + doy - 719_468
    }

    pub fn from_number(n: i64) -> Day {
        let z = n + 719_468;
        let era = z.div_euclid(146_097);
        let doe = z.rem_euclid(146_097);
        let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
        let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
        let mp = (5 * doy + 2) / 153;
        let month = if mp < 10 { mp + 3 } else { mp - 9 };
        Day { year: (yoe + era * 400 + i64::from(month <= 2)) as i32, month: month as u8, day: (doy - (153 * mp + 2) / 5 + 1) as u8 }
    }

    /// 0 = Monday .. 6 = Sunday.
    pub fn weekday(self) -> u8 {
        (self.number() + 3).rem_euclid(7) as u8
    }

    /// The ISO week number (1..=53): the week of this week's Thursday.
    pub fn week(self) -> u8 {
        let thursday = self.number() - i64::from(self.weekday()) + 3;
        let first = Day { year: Day::from_number(thursday).year, month: 1, day: 1 };
        ((thursday - first.number()) / 7 + 1) as u8
    }

    /// The same where week 1 is the one with 1 January, as in the US and at many
    /// companies (#451). The last days of December are in it too then, so it
    /// follows week 52. A year has 53 only when it starts on the last day of a
    /// week, or is a leap year that starts on the day before that.
    pub fn week_from_january(self, week_starts: u8) -> u8 {
        let start = |d: Day| d.number() - i64::from((d.weekday() + 7 - week_starts % 7) % 7);
        let this = start(self);
        let year = Day::from_number(this + 6).year;
        ((this - start(Day { year, month: 1, day: 1 })) / 7 + 1) as u8
    }

    /// In the user's language, by a Windows date picture (`dddd`, `MMMM yyyy`).
    pub fn text(self, picture: &str) -> String {
        let t = SYSTEMTIME { wYear: self.year as u16, wMonth: self.month.into(), wDay: self.day.into(), ..Default::default() };
        let mut buf = [0u16; 96];
        let n = unsafe {
            GetDateFormatEx(PCWSTR::null(), ENUM_DATE_FORMATS_FLAGS(0), Some(&t), &HSTRING::from(picture), Some(&mut buf), PCWSTR::null())
        };
        String::from_utf16_lossy(&buf[..usize::try_from(n).unwrap_or(0).saturating_sub(1).min(buf.len())])
    }
}

/// A month on show.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Month {
    pub year: i32,
    pub month: u8,
}

impl Month {
    pub fn of(d: Day) -> Month {
        Month { year: d.year, month: d.month }
    }

    /// `by` months later (earlier when negative), within sensible years.
    pub fn moved(self, by: i32) -> Month {
        let n = self.year * 12 + i32::from(self.month) - 1 + by;
        let to = Month { year: n.div_euclid(12), month: n.rem_euclid(12) as u8 + 1 };
        if YEARS.contains(&to.year) { to } else { self }
    }

    pub fn first(self) -> Day {
        Day { year: self.year, month: self.month, day: 1 }
    }

    /// Six weeks around the month, from its first week's first day;
    /// `week_starts` is 0 for Monday .. 6 for Sunday.
    pub fn grid(self, week_starts: u8) -> [Day; CELLS] {
        let first = self.first();
        let lead = (first.weekday() + 7 - week_starts % 7) % 7;
        let start = first.number() - i64::from(lead);
        std::array::from_fn(|i| Day::from_number(start + i as i64))
    }
}

/// How far `d` is from `today`, in words.
pub fn distance(d: Day, today: Day) -> String {
    match d.number() - today.number() {
        0 => tr("Today").into(),
        1 => tr("Tomorrow").into(),
        -1 => tr("Yesterday").into(),
        n if n > 0 => trf("In {} days", &[&n]),
        n => trf("{} days ago", &[&-n]),
    }
}

/// The user's first day of the week: 0 = Monday .. 6 = Sunday.
pub fn week_start() -> u8 {
    let mut buf = [0u16; 4];
    let n = unsafe { GetLocaleInfoEx(PCWSTR::null(), LOCALE_IFIRSTDAYOFWEEK, Some(&mut buf)) };
    let digit = if n > 1 { char::from_u32(buf[0].into()).and_then(|c| c.to_digit(10)) } else { None };
    digit.filter(|d| *d < 7).unwrap_or(0) as u8
}

#[cfg(test)]
mod tests {
    use super::*;

    fn d(year: i32, month: u8, day: u8) -> Day {
        Day { year, month, day }
    }

    #[test]
    fn days_count_there_and_back_over_centuries() {
        assert_eq!(d(1970, 1, 1).number(), 0);
        assert_eq!(d(2026, 12, 7).number(), 20_794);
        let (from, to) = (d(1799, 12, 25).number(), d(2101, 1, 5).number());
        let mut before = Day::from_number(from - 1);
        for n in from..to {
            let day = Day::from_number(n);
            assert_eq!(day.number(), n);
            assert!(day > before, "{before:?} then {day:?}");
            before = day;
        }
    }

    #[test]
    fn weekdays_and_weeks_match_known_dates() {
        assert_eq!(d(2026, 12, 7).weekday(), 0); // a Monday
        assert_eq!(d(2000, 2, 29).weekday(), 1); // a Tuesday
        assert_eq!(d(2026, 12, 7).week(), 50);
        // The first days of a year can belong to the old year's last week.
        assert_eq!(d(2027, 1, 1).week(), 53);
        assert_eq!(d(2024, 12, 30).week(), 1);
    }

    #[test]
    fn the_week_with_the_first_of_january_is_week_one() {
        const MONDAY: u8 = 0;
        const SUNDAY: u8 = 6;
        // The turn of this year, as at the company that asked: 52, then 1. By ISO
        // it is 53 until 3 January.
        for (day, monday, sunday, iso) in [
            (d(2026, 12, 26), 52, 52, 52),
            (d(2026, 12, 27), 52, 1, 52),
            (d(2026, 12, 28), 1, 1, 53),
            (d(2026, 12, 31), 1, 1, 53),
            (d(2027, 1, 1), 1, 1, 53),
            (d(2027, 1, 2), 1, 1, 53),
            (d(2027, 1, 3), 1, 2, 53),
            (d(2027, 1, 4), 2, 2, 1),
            (d(2026, 1, 1), 1, 1, 1),
            (d(2026, 7, 4), 27, 27, 27),
            // 2024, a leap year, started on a Monday and 2025 on a Wednesday.
            (d(2023, 12, 30), 53, 52, 52),
            (d(2023, 12, 31), 53, 1, 52),
            (d(2024, 1, 1), 1, 1, 1),
            (d(2024, 2, 29), 9, 9, 9),
            (d(2024, 12, 28), 52, 52, 52),
            (d(2024, 12, 29), 52, 1, 52),
            (d(2024, 12, 30), 1, 1, 1),
            // 2028, a leap year too, starts on a Saturday.
            (d(2027, 12, 31), 1, 1, 52),
            (d(2028, 1, 2), 1, 2, 52),
            (d(2028, 12, 30), 53, 53, 52),
            (d(2028, 12, 31), 53, 1, 52),
        ] {
            assert_eq!((day.week_from_january(MONDAY), day.week_from_january(SUNDAY), day.week()), (monday, sunday, iso), "{day:?}");
        }
    }

    #[test]
    fn weeks_count_on_by_one_and_start_again_with_each_january() {
        for starts in 0..7 {
            for year in 1999..2061 {
                let from = Month { year, month: 1 }.grid(starts)[0].number();
                let to = Month { year: year + 1, month: 1 }.grid(starts)[0].number();
                assert!(matches!((to - from) / 7, 52 | 53));
                for n in from..to {
                    assert_eq!(i64::from(Day::from_number(n).week_from_january(starts)), (n - from) / 7 + 1, "{:?}, weeks from day {starts}", Day::from_number(n));
                }
            }
        }
    }

    #[test]
    fn the_grid_holds_the_whole_month_from_the_right_weekday() {
        let dec = Month { year: 2026, month: 12 };
        let monday = dec.grid(0);
        assert_eq!((monday[0], monday[1]), (d(2026, 11, 30), d(2026, 12, 1)));
        assert_eq!(dec.grid(6)[0], d(2026, 11, 29));
        for start in 0..7 {
            for m in 0..240 {
                let month = Month { year: 2020, month: 1 }.moved(m);
                let g = month.grid(start);
                assert_eq!(g[0].weekday(), start);
                assert!(g[..7].contains(&month.first()) && g.contains(&Day::from_number(month.moved(1).first().number() - 1)));
            }
        }
    }

    #[test]
    fn months_roll_over_the_year_and_stop_at_the_ends() {
        assert_eq!(Month { year: 2026, month: 12 }.moved(1), Month { year: 2027, month: 1 });
        assert_eq!(Month { year: 2026, month: 1 }.moved(-1), Month { year: 2025, month: 12 });
        let last = Month { year: 2500, month: 12 };
        assert_eq!(last.moved(1), last);
    }

    #[test]
    fn distances_read_naturally() {
        let t = d(2026, 12, 7);
        assert_eq!(distance(t, t), "Today");
        assert_eq!(distance(d(2026, 12, 8), t), "Tomorrow");
        assert_eq!(distance(d(2026, 12, 6), t), "Yesterday");
        assert_eq!(distance(d(2026, 12, 25), t), "In 18 days");
        assert_eq!(distance(d(2026, 11, 7), t), "30 days ago");
    }
}
