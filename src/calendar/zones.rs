//! Time zones from Windows' ICU (`icu.dll`), for turning zoned calendar
//! times into UTC instants and back without bundling a tzdb copy.

use std::cell::RefCell;
use std::collections::HashMap;
use std::marker::PhantomData;

use chrono::{DateTime, NaiveDateTime, Utc};
use windows::Win32::Globalization::{
    U_ZERO_ERROR, UCAL_DST_OFFSET, UCAL_GREGORIAN, UCAL_ZONE_OFFSET, ucal_close, ucal_get, ucal_getCanonicalTimeZoneID, ucal_getTimeZoneIDForWindowsID, ucal_open, ucal_setMillis,
};
use windows::core::{PCSTR, s};

/// Open ICU calendar handles kept per thread before older ones are closed.
const MAX_OPEN: usize = 64;
/// Raw TZID -> zone lookup entries kept per thread before clearing.
const MAX_INPUT_CACHE: usize = 512;
const DAY_MS: i64 = 86_400_000;

/// A time zone known to Windows' ICU, pinned to the thread that looked it up.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Zone(u16, PhantomData<*const ()>);

struct Cal(*mut *mut core::ffi::c_void);

impl Cal {
    fn open(zone_utf16: &[u16]) -> Option<Self> {
        let len = i32::try_from(zone_utf16.len()).ok()?;
        let mut status = U_ZERO_ERROR;
        let ptr = unsafe { ucal_open(zone_utf16.as_ptr(), len, s!(""), UCAL_GREGORIAN, &mut status) };
        if status.0 > 0 || ptr.is_null() {
            if !ptr.is_null() {
                unsafe { ucal_close(ptr) };
            }
            return None;
        }
        Some(Self(ptr))
    }

    fn offset_ms(&self, utc_ms: i64) -> Option<i64> {
        let mut status = U_ZERO_ERROR;
        unsafe { ucal_setMillis(self.0, utc_ms as f64, &mut status) };
        if status.0 > 0 {
            return None;
        }
        let mut status = U_ZERO_ERROR;
        let zone = unsafe { ucal_get(self.0.cast(), UCAL_ZONE_OFFSET, &mut status) };
        if status.0 > 0 {
            return None;
        }
        let mut status = U_ZERO_ERROR;
        let dst = unsafe { ucal_get(self.0.cast(), UCAL_DST_OFFSET, &mut status) };
        if status.0 > 0 {
            return None;
        }
        Some(i64::from(zone) + i64::from(dst))
    }
}

impl Drop for Cal {
    fn drop(&mut self) {
        unsafe { ucal_close(self.0) };
    }
}

#[derive(Default)]
struct Cache {
    inputs: HashMap<String, Option<u16>>,
    by_canon: HashMap<Box<[u16]>, u16>,
    names: Vec<Box<[u16]>>,
    open: Vec<(u16, Cal)>,
}

thread_local! {
    static CACHE: RefCell<Cache> = RefCell::new(Cache::default());
}

/// Checks ICU's canonical system zone list so unknown names do not silently
/// fall back to GMT inside `ucal_open`.
fn canonical_id(name: &str) -> Option<Box<[u16]>> {
    if name.is_empty() || name.len() > 256 {
        return None;
    }
    let wide: Vec<u16> = name.encode_utf16().collect();
    let len = i32::try_from(wide.len()).ok()?;
    let mut out = [0u16; 128];
    let mut is_system = 0i8;
    let mut status = U_ZERO_ERROR;
    let n = unsafe { ucal_getCanonicalTimeZoneID(wide.as_ptr(), len, out.as_mut_ptr(), out.len() as i32, &mut is_system, &mut status) };
    if status.0 > 0 || is_system == 0 || n <= 0 {
        return None;
    }
    let n = usize::try_from(n).ok()?;
    if n > out.len() {
        return None;
    }
    Some(out[..n].into())
}

/// Resolves an IANA time zone name or alias (`"Europe/Berlin"`, `"Asia/Calcutta"`,
/// `"UTC"`, `"Etc/GMT+5"`). Unknown names return `None`.
pub fn named(name: &str) -> Option<Zone> {
    if name.is_empty() || name.len() > 256 {
        return None;
    }
    CACHE.with(|cell| {
        if let Some(&cached) = cell.borrow().inputs.get(name) {
            return cached.map(|id| Zone(id, PhantomData));
        }
        let id = canonical_id(name).and_then(|canon| {
            let mut cache = cell.borrow_mut();
            if let Some(&id) = cache.by_canon.get(&canon) {
                return Some(id);
            }
            let id = u16::try_from(cache.names.len()).ok()?;
            cache.names.push(canon.clone());
            cache.by_canon.insert(canon, id);
            Some(id)
        });
        let mut cache = cell.borrow_mut();
        if cache.inputs.len() >= MAX_INPUT_CACHE {
            cache.inputs.clear();
        }
        cache.inputs.insert(name.to_owned(), id);
        id.map(|id| Zone(id, PhantomData))
    })
}

/// Resolves a Windows time zone name (`"India Standard Time"`) via ICU.
pub fn windows(name: &str) -> Option<Zone> {
    if name.is_empty() || name.len() > 256 {
        return None;
    }
    let wide: Vec<u16> = name.encode_utf16().collect();
    let len = i32::try_from(wide.len()).ok()?;
    let mut out = [0u16; 64];
    let mut status = U_ZERO_ERROR;
    let n = unsafe { ucal_getTimeZoneIDForWindowsID(wide.as_ptr(), len, PCSTR::null(), out.as_mut_ptr(), out.len() as i32, &mut status) };
    if status.0 > 0 || n <= 0 {
        return None;
    }
    let n = usize::try_from(n).ok()?;
    if n > out.len() {
        return None;
    }
    let iana = String::from_utf16_lossy(&out[..n]);
    named(&iana)
}

fn with_cal<T>(zone: Zone, f: impl FnOnce(&Cal) -> Option<T>) -> Option<T> {
    CACHE.with(|cell| {
        let mut cache = cell.borrow_mut();
        if let Some(pos) = cache.open.iter().position(|(id, _)| *id == zone.0) {
            let last = cache.open.len() - 1;
            if pos != last {
                let entry = cache.open.remove(pos);
                cache.open.push(entry);
            }
            return f(&cache.open.last()?.1);
        }
        let utf16 = cache.names.get(usize::from(zone.0))?.clone();
        let cal = Cal::open(&utf16)?;
        if cache.open.len() >= MAX_OPEN {
            cache.open.remove(0);
        }
        cache.open.push((zone.0, cal));
        f(&cache.open.last()?.1)
    })
}

/// Turns a UTC instant into wall-clock time in `zone`.
pub fn to_wall(zone: Zone, utc: DateTime<Utc>) -> Option<NaiveDateTime> {
    let utc_ms = utc.timestamp_millis();
    let off_ms = with_cal(zone, |cal| cal.offset_ms(utc_ms))?;
    let wall_ms = utc_ms.checked_add(off_ms)?;
    Some(DateTime::from_timestamp_millis(wall_ms)?.naive_utc())
}

/// Turns a wall-clock time in `zone` into the earliest matching UTC instant,
/// or `None` when clocks skip that wall time.
pub fn to_utc(zone: Zone, wall: NaiveDateTime) -> Option<DateTime<Utc>> {
    let wall_ms = wall.and_utc().timestamp_millis();
    with_cal(zone, |cal| {
        let a = cal.offset_ms(wall_ms.checked_sub(DAY_MS)?)?;
        let b = cal.offset_ms(wall_ms.checked_add(DAY_MS)?)?;
        let both = if a == b { [Some(a), None] } else { [Some(a), Some(b)] };
        let mut best: Option<i64> = None;
        for off in both.into_iter().flatten() {
            let t = wall_ms - off;
            if cal.offset_ms(t)? == off {
                best = Some(best.map_or(t, |cur| cur.min(t)));
            }
        }
        DateTime::from_timestamp_millis(best?)
    })
}

#[cfg(test)]
mod tests {
    use chrono::{NaiveDate, TimeZone};

    use super::*;

    fn ymd_hms(y: i32, m: u32, d: u32, h: u32, min: u32, s: u32) -> NaiveDateTime {
        NaiveDate::from_ymd_opt(y, m, d).unwrap().and_hms_opt(h, min, s).unwrap()
    }

    fn utc(y: i32, m: u32, d: u32, h: u32, min: u32, s: u32) -> DateTime<Utc> {
        Utc.from_utc_datetime(&ymd_hms(y, m, d, h, min, s))
    }

    #[test]
    fn new_york_in_winter_and_summer_converts_both_ways() {
        let ny = named("America/New_York").expect("New York");
        assert_eq!(to_utc(ny, ymd_hms(2026, 12, 10, 9, 0, 0)), Some(utc(2026, 12, 10, 14, 0, 0)));
        assert_eq!(to_wall(ny, utc(2026, 12, 10, 14, 0, 0)), Some(ymd_hms(2026, 12, 10, 9, 0, 0)));
        assert_eq!(to_utc(ny, ymd_hms(2026, 7, 10, 9, 0, 0)), Some(utc(2026, 7, 10, 13, 0, 0)));
        assert_eq!(to_wall(ny, utc(2026, 7, 10, 13, 0, 0)), Some(ymd_hms(2026, 7, 10, 9, 0, 0)));
    }

    #[test]
    fn skipped_and_repeated_hours_match_earliest_and_none() {
        let ny = named("America/New_York").expect("New York");
        assert_eq!(to_utc(ny, ymd_hms(2026, 3, 8, 2, 30, 0)), None);
        assert_eq!(to_utc(ny, ymd_hms(2026, 3, 8, 3, 30, 0)), Some(utc(2026, 3, 8, 7, 30, 0)));
        assert_eq!(to_utc(ny, ymd_hms(2026, 11, 1, 1, 30, 0)), Some(utc(2026, 11, 1, 5, 30, 0)));
        assert_eq!(to_wall(ny, utc(2026, 11, 1, 5, 30, 0)), Some(ymd_hms(2026, 11, 1, 1, 30, 0)));
        assert_eq!(to_wall(ny, utc(2026, 11, 1, 6, 30, 0)), Some(ymd_hms(2026, 11, 1, 1, 30, 0)));
    }

    #[test]
    fn half_hour_offsets_and_thirty_minute_dst_are_handled() {
        let ist = named("Asia/Kolkata").expect("Kolkata");
        assert_eq!(to_utc(ist, ymd_hms(2026, 12, 10, 9, 0, 0)), Some(utc(2026, 12, 10, 3, 30, 0)));
        assert_eq!(to_wall(ist, utc(2026, 12, 10, 3, 30, 0)), Some(ymd_hms(2026, 12, 10, 9, 0, 0)));

        let lh = named("Australia/Lord_Howe").expect("Lord Howe");
        assert_eq!(to_utc(lh, ymd_hms(2026, 7, 10, 10, 30, 0)), Some(utc(2026, 7, 10, 0, 0, 0)));
        assert_eq!(to_utc(lh, ymd_hms(2026, 1, 10, 11, 0, 0)), Some(utc(2026, 1, 10, 0, 0, 0)));
        assert_eq!(to_utc(lh, ymd_hms(2026, 10, 4, 2, 15, 0)), None);
        assert_eq!(to_utc(lh, ymd_hms(2026, 4, 5, 1, 45, 0)), Some(utc(2026, 4, 4, 14, 45, 0)));
    }

    #[test]
    fn aliases_windows_names_utc_etc_and_unknown_zones_resolve_properly() {
        assert_eq!(named("Asia/Calcutta"), named("Asia/Kolkata"));
        assert_eq!(windows("India Standard Time"), named("Asia/Kolkata"));

        let z_utc = named("UTC").expect("UTC");
        assert_eq!(to_utc(z_utc, ymd_hms(2026, 7, 10, 9, 0, 0)), Some(utc(2026, 7, 10, 9, 0, 0)));

        let gmt5 = named("Etc/GMT+5").expect("Etc/GMT+5");
        assert_eq!(to_utc(gmt5, ymd_hms(2026, 7, 10, 9, 0, 0)), Some(utc(2026, 7, 10, 14, 0, 0)));

        for bad in ["", "Nowhere/City", "Nowhere Standard Time", "GMT+05:00", "Mars/Olympus"] {
            assert_eq!(named(bad), None, "{bad}");
            assert_eq!(windows(bad), None, "{bad}");
        }
    }

    #[test]
    fn more_than_cache_capacity_zones_still_convert_cleanly() {
        let mut seen = Vec::new();
        for h in -11..=14 {
            let name = if h == 0 {
                "Etc/GMT".to_string()
            } else if h > 0 {
                format!("Etc/GMT+{h}")
            } else {
                format!("Etc/GMT{h}")
            };
            if let Some(z) = named(&name) {
                seen.push(z);
            }
        }
        for city in [
            "Africa/Abidjan",
            "Africa/Cairo",
            "Africa/Johannesburg",
            "Africa/Lagos",
            "Africa/Nairobi",
            "America/Anchorage",
            "America/Argentina/Buenos_Aires",
            "America/Bogota",
            "America/Chicago",
            "America/Denver",
            "America/Halifax",
            "America/Lima",
            "America/Los_Angeles",
            "America/Mexico_City",
            "America/New_York",
            "America/Phoenix",
            "America/Santiago",
            "America/Sao_Paulo",
            "America/St_Johns",
            "America/Toronto",
            "America/Vancouver",
            "Asia/Bangkok",
            "Asia/Colombo",
            "Asia/Dhaka",
            "Asia/Dubai",
            "Asia/Hong_Kong",
            "Asia/Jakarta",
            "Asia/Jerusalem",
            "Asia/Karachi",
            "Asia/Kathmandu",
            "Asia/Kolkata",
            "Asia/Manila",
            "Asia/Riyadh",
            "Asia/Seoul",
            "Asia/Shanghai",
            "Asia/Singapore",
            "Asia/Taipei",
            "Asia/Tehran",
            "Asia/Tokyo",
            "Asia/Yangon",
            "Australia/Adelaide",
            "Australia/Brisbane",
            "Australia/Darwin",
            "Australia/Lord_Howe",
            "Australia/Melbourne",
            "Australia/Perth",
            "Australia/Sydney",
            "Europe/Amsterdam",
            "Europe/Athens",
            "Europe/Berlin",
            "Europe/Brussels",
            "Europe/Dublin",
            "Europe/Helsinki",
            "Europe/Istanbul",
            "Europe/Lisbon",
            "Europe/London",
            "Europe/Madrid",
            "Europe/Moscow",
            "Europe/Oslo",
            "Europe/Paris",
            "Europe/Prague",
            "Europe/Rome",
            "Europe/Stockholm",
            "Europe/Vienna",
            "Europe/Warsaw",
            "Europe/Zurich",
            "Pacific/Auckland",
            "Pacific/Fiji",
            "Pacific/Honolulu",
        ] {
            seen.push(named(city).expect(city));
        }
        assert!(seen.len() > MAX_OPEN);
        let sample = utc(2026, 6, 15, 12, 0, 0);
        for z in &seen {
            let wall = to_wall(*z, sample).expect("wall");
            assert!(to_utc(*z, wall).is_some());
        }
        assert_eq!(to_utc(seen[0], to_wall(seen[0], sample).unwrap()), Some(sample));
        assert_eq!(CACHE.with(|c| c.borrow().open.len()), MAX_OPEN);
    }
}
