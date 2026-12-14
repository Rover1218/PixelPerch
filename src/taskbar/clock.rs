//! The bar clock: its text and when to redraw it next.

use std::sync::RwLock;

use windows::Win32::Foundation::SYSTEMTIME;
use windows::Win32::Globalization::{DATE_LONGDATE, DATE_SHORTDATE, ENUM_DATE_FORMATS_FLAGS, GetDateFormatEx, GetTimeFormatEx, TIME_FORMAT_FLAGS, TIME_NOSECONDS, TIME_NOTIMEMARKER};
use windows::Win32::System::SystemInformation::GetLocalTime;
use windows::core::{HSTRING, PCWSTR, w};

use crate::config::{SYSTEM_FORMAT, TimeFormat};

const MINUTE_MS: u32 = 60_000;

/// The date's picture from the config; empty for Windows' short date.
static DATE_PICTURE: RwLock<String> = RwLock::new(String::new());
static TIME_FORMAT: RwLock<TimeFormat> = RwLock::new(TimeFormat::System);

/// Takes `general.date_format` and `time_format`; the clocks follow at their
/// next redraw.
pub fn set_formats(date: &str, time: TimeFormat) {
    if let Ok(mut d) = DATE_PICTURE.write() {
        *d = date_picture(date).unwrap_or_default().to_string();
    }
    if let Ok(mut t) = TIME_FORMAT.write() {
        *t = time;
    }
}

/// The user's own picture for dates, if not Windows' own.
fn date_picture(setting: &str) -> Option<&str> {
    let s = setting.trim();
    (!s.is_empty() && !s.eq_ignore_ascii_case(SYSTEM_FORMAT)).then_some(s)
}

/// The picture for a time of day, or none for Windows' own. `marker` keeps
/// AM/PM, which the narrow bar leaves out.
fn time_picture(format: TimeFormat, marker: bool) -> Option<&'static str> {
    match format {
        TimeFormat::System => None,
        TimeFormat::H24 => Some("HH:mm"),
        TimeFormat::H12 => Some(if marker { "h:mm tt" } else { "h:mm" }),
    }
}

/// Milliseconds from `sec:ms` past the minute to the next minute (1..=60000).
pub fn ms_to_next_minute(sec: u16, ms: u16) -> u32 {
    let into = u32::from(sec.min(59)) * 1_000 + u32::from(ms.min(999));
    MINUTE_MS - into
}

/// Milliseconds until the clock next changes.
pub fn delay_now() -> u32 {
    let t = unsafe { GetLocalTime() };
    ms_to_next_minute(t.wSecond, t.wMilliseconds)
}

/// (time, date) in the user's chosen or Windows' formats, e.g. ("8:45 PM", "12/6/2026").
pub fn clock_text() -> (String, String) {
    (time_text(None, true), date_text())
}

/// The narrow bar's clock, as Windows shows it there: ("8:45", "12/6").
pub fn clock_text_short() -> (String, String) {
    let year = unsafe { GetLocalTime() }.wYear;
    (time_text(None, false), strip_year(&date_text(), year))
}

/// A time of day (minutes from midnight) in the user's format.
pub fn time_of(minute: u16) -> String {
    let t = SYSTEMTIME { wHour: minute / 60 % 24, wMinute: minute % 60, ..Default::default() };
    time_text(Some(&t), true)
}

// A null locale name is LOCALE_NAME_USER_DEFAULT; no time is now.
fn time_text(t: Option<&SYSTEMTIME>, marker: bool) -> String {
    let format = TIME_FORMAT.read().map_or(TimeFormat::System, |f| *f);
    let t = t.map(std::ptr::from_ref);
    let mut buf = [0u16; 64];
    let n = match time_picture(format, marker) {
        Some(p) => unsafe { GetTimeFormatEx(PCWSTR::null(), TIME_FORMAT_FLAGS(0), t, &HSTRING::from(p), Some(&mut buf)) },
        None => {
            let flags = if marker { TIME_NOSECONDS } else { TIME_NOSECONDS | TIME_NOTIMEMARKER };
            unsafe { GetTimeFormatEx(PCWSTR::null(), flags, t, PCWSTR::null(), Some(&mut buf)) }
        }
    };
    wide_to_string(&buf, n)
}

fn date_text() -> String {
    let picture = DATE_PICTURE.read().map(|p| p.clone()).unwrap_or_default();
    let mut buf = [0u16; 64];
    if !picture.is_empty() {
        let n = unsafe { GetDateFormatEx(PCWSTR::null(), ENUM_DATE_FORMATS_FLAGS(0), None, &HSTRING::from(picture), Some(&mut buf), PCWSTR::null()) };
        // A picture Windows can't use: its own short date instead.
        if n > 1 {
            return wide_to_string(&buf, n);
        }
    }
    let n = unsafe { GetDateFormatEx(PCWSTR::null(), DATE_SHORTDATE, None, PCWSTR::null(), Some(&mut buf), PCWSTR::null()) };
    wide_to_string(&buf, n)
}

/// Today in short, with its weekday ("Mon 7 Dec").
pub fn day_text() -> String {
    let mut buf = [0u16; 64];
    let n = unsafe { GetDateFormatEx(PCWSTR::null(), ENUM_DATE_FORMATS_FLAGS(0), None, w!("ddd d MMM"), Some(&mut buf), PCWSTR::null()) };
    wide_to_string(&buf, n)
}

/// Today in the user's long format ("Monday, December 7, 2026"), for the
/// clock's tip.
pub fn long_date() -> String {
    let mut buf = [0u16; 128];
    let n = unsafe { GetDateFormatEx(PCWSTR::null(), DATE_LONGDATE, None, PCWSTR::null(), Some(&mut buf), PCWSTR::null()) };
    wide_to_string(&buf, n)
}

/// A short date without its year (four digits, or two), wherever the
/// user's format puts it, and without the separator next to it.
pub fn strip_year(date: &str, year: u16) -> String {
    let not_part = |c: char| !c.is_alphanumeric();
    for y in [year.to_string(), format!("{:02}", year % 100)] {
        if let Some(rest) = date.strip_suffix(y.as_str()) {
            return rest.trim_end_matches(not_part).to_string();
        }
        if let Some(rest) = date.strip_prefix(y.as_str()) {
            return rest.trim_start_matches(not_part).to_string();
        }
    }
    date.to_string()
}

/// The text GetTimeFormatEx/GetDateFormatEx wrote (`n` counts the trailing nul).
fn wide_to_string(buf: &[u16], n: i32) -> String {
    let len = usize::try_from(n).unwrap_or(0).saturating_sub(1).min(buf.len());
    String::from_utf16_lossy(&buf[..len])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn next_minute_delay_counts_to_the_top_of_the_minute() {
        assert_eq!(ms_to_next_minute(15, 250), 44_750);
        assert_eq!(ms_to_next_minute(59, 999), 1);
        assert_eq!(ms_to_next_minute(0, 0), 60_000);
    }

    #[test]
    fn short_date_drops_the_year_in_any_order() {
        assert_eq!(strip_year("12/6/2026", 2026), "12/6");
        assert_eq!(strip_year("06-12-2026", 2026), "06-12");
        assert_eq!(strip_year("2026-12-06", 2026), "12-06");
        assert_eq!(strip_year("6.12.26", 2026), "6.12");
    }

    #[test]
    fn system_or_nothing_keeps_windows_date() {
        assert_eq!(date_picture("system"), None);
        assert_eq!(date_picture(" System "), None);
        assert_eq!(date_picture(""), None);
        assert_eq!(date_picture("dd/MM/yyyy"), Some("dd/MM/yyyy"));
    }

    #[test]
    fn the_narrow_bar_leaves_out_am_and_pm() {
        assert_eq!(time_picture(TimeFormat::System, true), None);
        assert_eq!(time_picture(TimeFormat::H24, false), Some("HH:mm"));
        assert_eq!(time_picture(TimeFormat::H12, true), Some("h:mm tt"));
        assert_eq!(time_picture(TimeFormat::H12, false), Some("h:mm"));
    }
}
