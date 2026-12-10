//! Pure iCalendar recurrence rule (RRULE, RFC 5545 section 3.3.10) parser
//! and expander on wall-clock times (`NaiveDate` / `NaiveDateTime`), following
//! `python-dateutil` defaults.

use chrono::{Datelike, Days, NaiveDate, NaiveDateTime, NaiveTime, TimeDelta, Timelike, Weekday};

/// Maximum periods inspected for one rule so pathological or unbounded
/// rules cannot spin.
const MAX_PERIODS: usize = 100_000;
const MAX_YEAR: i32 = 9999;
/// The most times a day (BYHOUR by BYMINUTE by BYSECOND) a rule may give:
/// more is more often than hourly, which isn't followed either.
const MOST_A_DAY: usize = 24;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Freq {
    Daily,
    Weekly,
    Monthly,
    Yearly,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ByDay {
    Every(Weekday),
    Nth(i16, Weekday),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Until {
    /// Date-only (`YYYYMMDD`): inclusive through 23:59:59 in the event's zone.
    Date(NaiveDate),
    /// Floating wall-clock time (`YYYYMMDDTHHMMSS`).
    Local(NaiveDateTime),
    /// UTC instant (`YYYYMMDDTHHMMSSZ`).
    Utc(NaiveDateTime),
}

/// A parsed, validated recurrence rule.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Rule {
    pub freq: Freq,
    pub interval: u32,
    pub count: Option<u32>,
    pub until: Option<Until>,
    pub wkst: Weekday,
    pub by_month: Vec<u8>,
    pub by_month_day: Vec<i8>,
    pub by_year_day: Vec<i16>,
    pub by_day: Vec<ByDay>,
    pub by_set_pos: Vec<i16>,
    pub by_hour: Vec<u8>,
    pub by_minute: Vec<u8>,
    pub by_second: Vec<u8>,
}

impl Rule {
    /// Parses an RRULE value (`FREQ=WEEKLY;...`). Returns `None` for rules
    /// more frequent than daily (also by more than `MOST_A_DAY` times a
    /// day), unsupported parts (`BYWEEKNO`, `BYEASTER`), unknown parts, or
    /// malformed values. COUNT with UNTIL is taken, though RFC 5545 forbids
    /// it: some write both, and whichever ends first ends the rule.
    pub fn parse(s: &str) -> Option<Self> {
        let mut freq: Option<Freq> = None;
        let mut interval: Option<u32> = None;
        let mut count: Option<u32> = None;
        let mut until: Option<Until> = None;
        let mut wkst: Option<Weekday> = None;
        let mut by_month: Option<Vec<u8>> = None;
        let mut by_month_day: Option<Vec<i8>> = None;
        let mut by_year_day: Option<Vec<i16>> = None;
        let mut by_day: Option<Vec<ByDay>> = None;
        let mut by_set_pos: Option<Vec<i16>> = None;
        let mut by_hour: Option<Vec<u8>> = None;
        let mut by_minute: Option<Vec<u8>> = None;
        let mut by_second: Option<Vec<u8>> = None;

        for part in s.split(';') {
            if part.is_empty() {
                continue;
            }
            let (key, val) = part.split_once('=')?;
            if val.is_empty() {
                return None;
            }
            match key.to_ascii_uppercase().as_str() {
                "FREQ" => {
                    if freq.is_some() {
                        return None;
                    }
                    freq = Some(match val.to_ascii_uppercase().as_str() {
                        "DAILY" => Freq::Daily,
                        "WEEKLY" => Freq::Weekly,
                        "MONTHLY" => Freq::Monthly,
                        "YEARLY" => Freq::Yearly,
                        _ => return None,
                    });
                }
                "INTERVAL" => {
                    if interval.is_some() || !val.bytes().all(|b| b.is_ascii_digit()) {
                        return None;
                    }
                    let n = val.parse::<u32>().ok().filter(|&n| n >= 1)?;
                    interval = Some(n);
                }
                "COUNT" => {
                    if count.is_some() || !val.bytes().all(|b| b.is_ascii_digit()) {
                        return None;
                    }
                    count = Some(val.parse::<u32>().ok()?);
                }
                "UNTIL" => {
                    if until.is_some() {
                        return None;
                    }
                    until = Some(parse_until(val)?);
                }
                "WKST" => {
                    if wkst.is_some() {
                        return None;
                    }
                    wkst = Some(parse_weekday(val)?);
                }
                "BYMONTH" => {
                    if by_month.is_some() {
                        return None;
                    }
                    by_month = Some(parse_list(val, |v| {
                        let n = v.parse::<u8>().ok()?;
                        (1..=12).contains(&n).then_some(n)
                    })?);
                }
                "BYMONTHDAY" => {
                    if by_month_day.is_some() {
                        return None;
                    }
                    by_month_day = Some(parse_list(val, |v| {
                        let n = v.parse::<i8>().ok()?;
                        (n != 0 && (-31..=31).contains(&n)).then_some(n)
                    })?);
                }
                "BYYEARDAY" => {
                    if by_year_day.is_some() {
                        return None;
                    }
                    by_year_day = Some(parse_list(val, |v| {
                        let n = v.parse::<i16>().ok()?;
                        (n != 0 && (-366..=366).contains(&n)).then_some(n)
                    })?);
                }
                "BYDAY" => {
                    if by_day.is_some() {
                        return None;
                    }
                    by_day = Some(parse_list(val, parse_by_day)?);
                }
                "BYSETPOS" => {
                    if by_set_pos.is_some() {
                        return None;
                    }
                    by_set_pos = Some(parse_list(val, |v| {
                        let n = v.parse::<i16>().ok()?;
                        (n != 0 && (-366..=366).contains(&n)).then_some(n)
                    })?);
                }
                "BYHOUR" => {
                    if by_hour.is_some() {
                        return None;
                    }
                    by_hour = Some(parse_list(val, |v| v.parse::<u8>().ok().filter(|n| *n <= 23))?);
                }
                "BYMINUTE" => {
                    if by_minute.is_some() {
                        return None;
                    }
                    by_minute = Some(parse_list(val, |v| v.parse::<u8>().ok().filter(|n| *n <= 59))?);
                }
                "BYSECOND" => {
                    if by_second.is_some() {
                        return None;
                    }
                    by_second = Some(parse_list(val, |v| v.parse::<u8>().ok().filter(|n| *n <= 59))?);
                }
                _ => return None,
            }
        }

        let freq = freq?;
        let mut times = [by_hour.unwrap_or_default(), by_minute.unwrap_or_default(), by_second.unwrap_or_default()];
        for list in &mut times {
            list.sort_unstable();
            list.dedup();
        }
        if times.iter().map(|list| list.len().max(1)).product::<usize>() > MOST_A_DAY {
            return None;
        }
        let [by_hour, by_minute, by_second] = times;
        let by_month = by_month.unwrap_or_default();
        let by_month_day = by_month_day.unwrap_or_default();
        let by_year_day = by_year_day.unwrap_or_default();
        let by_day = by_day.unwrap_or_default();
        let by_set_pos = by_set_pos.unwrap_or_default();

        if freq == Freq::Weekly && !by_month_day.is_empty() {
            return None;
        }
        if freq != Freq::Yearly && !by_year_day.is_empty() {
            return None;
        }
        if matches!(freq, Freq::Daily | Freq::Weekly)
            && by_day.iter().any(|b| matches!(b, ByDay::Nth(_, _)))
        {
            return None;
        }

        Some(Rule {
            freq,
            interval: interval.unwrap_or(1),
            count,
            until,
            wkst: wkst.unwrap_or(Weekday::Mon),
            by_month,
            by_month_day,
            by_year_day,
            by_day,
            by_set_pos,
            by_hour,
            by_minute,
            by_second,
        })
    }

    /// Expands this rule starting at `dtstart` (wall-clock time in the event's
    /// zone), keeping at most `limit` occurrences within `from..=to` and
    /// skipping any wall-clock times in `exdates`.
    /// `to_utc` converts an event wall-clock time to UTC when `UNTIL` is a `Z`
    /// instant; for floating/UTC rules pass `Some`.
    /// `None` for a rule that ends before it starts: other calendars show
    /// such an event once, at `dtstart`, and so should the caller.
    pub fn expand(
        &self,
        dtstart: NaiveDateTime,
        from: NaiveDateTime,
        to: NaiveDateTime,
        exdates: &[NaiveDateTime],
        limit: usize,
        to_utc: impl Fn(NaiveDateTime) -> Option<NaiveDateTime>,
    ) -> Option<Vec<NaiveDateTime>> {
        let ends_before_start = match self.until {
            Some(Until::Date(d)) => d < dtstart.date(),
            Some(Until::Local(u)) => u < dtstart,
            Some(Until::Utc(u)) => to_utc(dtstart).is_some_and(|start| u < start),
            None => false,
        };
        if ends_before_start {
            return None;
        }
        if limit == 0 || from > to || self.count == Some(0) {
            return Some(Vec::new());
        }
        let resolved = self.with_defaults(dtstart);

        let stop_dt = match self.until {
            Some(Until::Date(d)) => {
                let Some(end) = d.and_hms_opt(23, 59, 59) else { return Some(Vec::new()) };
                to.min(end)
            }
            Some(Until::Local(dt)) => to.min(dt),
            Some(Until::Utc(u)) => {
                let bound = u.checked_add_signed(TimeDelta::days(2)).unwrap_or(NaiveDateTime::MAX);
                to.min(bound)
            }
            None => to,
        };
        if stop_dt < dtstart {
            return Some(Vec::new());
        }

        let mut excluded: Vec<NaiveDateTime> = exdates.to_vec();
        excluded.sort_unstable();
        excluded.dedup();

        // Each day's times, in order.
        let mut times = Vec::new();
        for &h in &resolved.by_hour {
            for &m in &resolved.by_minute {
                times.extend(resolved.by_second.iter().filter_map(|&s| NaiveTime::from_hms_opt(h.into(), m.into(), s.into())));
            }
        }

        let start_date = dtstart.date();
        let mut remaining = self.count;
        let mut k = if self.count.is_none() && from.date() > start_date {
            jump_period(resolved.freq, resolved.interval, resolved.wkst, start_date, from.date())
        } else {
            0
        };

        let mut out = Vec::new();
        let mut days = Vec::new();
        let mut candidates = Vec::new();
        for _ in 0..MAX_PERIODS {
            let Some(p_start) = period_start(resolved.freq, resolved.interval, resolved.wkst, start_date, k) else {
                break;
            };
            if p_start > stop_dt.date() {
                break;
            }
            days.clear();
            collect_period(&resolved, start_date, k, &mut days);
            // BYSETPOS picks among the times of the period, not its days.
            candidates.clear();
            candidates.extend(days.iter().flat_map(|day| times.iter().map(move |t| day.and_time(*t))));
            for dt in select_pos(&candidates, &resolved.by_set_pos) {
                if dt < dtstart {
                    continue;
                }
                if let Some(until) = self.until {
                    let past = match until {
                        Until::Date(d) => d.and_hms_opt(23, 59, 59).is_none_or(|u| dt > u),
                        Until::Local(u) => dt > u,
                        Until::Utc(u) => to_utc(dt).is_none_or(|utc| utc > u),
                    };
                    if past {
                        return Some(out);
                    }
                }
                if dt > to {
                    return Some(out);
                }
                if let Some(left) = &mut remaining {
                    if *left == 0 {
                        return Some(out);
                    }
                    *left -= 1;
                }
                if dt >= from && excluded.binary_search(&dt).is_err() {
                    out.push(dt);
                    if out.len() >= limit {
                        return Some(out);
                    }
                }
                if remaining == Some(0) {
                    return Some(out);
                }
            }
            k = match k.checked_add(1) {
                Some(next) => next,
                None => break,
            };
        }
        Some(out)
    }

    /// The rule with what it leaves out taken from `dtstart`, as
    /// `python-dateutil` does.
    fn with_defaults(&self, dtstart: NaiveDateTime) -> Rule {
        let start = dtstart.date();
        let mut r = self.clone();
        if r.by_month_day.is_empty() && r.by_year_day.is_empty() && r.by_day.is_empty() {
            match r.freq {
                Freq::Yearly => {
                    if r.by_month.is_empty() {
                        r.by_month.push(start.month() as u8);
                    }
                    r.by_month_day.push(start.day() as i8);
                }
                Freq::Monthly => r.by_month_day.push(start.day() as i8),
                Freq::Weekly => r.by_day.push(ByDay::Every(start.weekday())),
                Freq::Daily => {}
            }
        }
        for (list, of_start) in [(&mut r.by_hour, dtstart.hour()), (&mut r.by_minute, dtstart.minute()), (&mut r.by_second, dtstart.second())] {
            if list.is_empty() {
                list.push(of_start as u8);
            }
        }
        r.by_month.sort_unstable();
        r.by_month.dedup();
        r
    }
}

fn parse_list<T>(val: &str, parse_one: impl Fn(&str) -> Option<T>) -> Option<Vec<T>> {
    let mut out = Vec::new();
    for item in val.split(',') {
        if item.is_empty() {
            return None;
        }
        out.push(parse_one(item)?);
    }
    (!out.is_empty()).then_some(out)
}

fn parse_weekday(s: &str) -> Option<Weekday> {
    match s.to_ascii_uppercase().as_str() {
        "MO" => Some(Weekday::Mon),
        "TU" => Some(Weekday::Tue),
        "WE" => Some(Weekday::Wed),
        "TH" => Some(Weekday::Thu),
        "FR" => Some(Weekday::Fri),
        "SA" => Some(Weekday::Sat),
        "SU" => Some(Weekday::Sun),
        _ => None,
    }
}

fn parse_by_day(s: &str) -> Option<ByDay> {
    if s.len() < 2 {
        return None;
    }
    let (head, tail) = s.split_at(s.len() - 2);
    let wd = parse_weekday(tail)?;
    if head.is_empty() {
        return Some(ByDay::Every(wd));
    }
    let digits = head.strip_prefix(['+', '-']).unwrap_or(head);
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let n = head.parse::<i16>().ok()?;
    (n != 0 && (-53..=53).contains(&n)).then_some(ByDay::Nth(n, wd))
}

fn parse_until(s: &str) -> Option<Until> {
    if s.len() == 8 && s.bytes().all(|b| b.is_ascii_digit()) {
        return NaiveDate::parse_from_str(s, "%Y%m%d").ok().map(Until::Date);
    }
    let upper = s.to_ascii_uppercase();
    if upper.len() == 15 {
        return NaiveDateTime::parse_from_str(&upper, "%Y%m%dT%H%M%S").ok().map(Until::Local);
    }
    if upper.len() == 16 && upper.ends_with('Z') {
        return NaiveDateTime::parse_from_str(&upper[..15], "%Y%m%dT%H%M%S").ok().map(Until::Utc);
    }
    None
}

fn is_leap(year: i32) -> bool {
    (year % 4 == 0 && year % 100 != 0) || year % 400 == 0
}

fn days_in_month(year: i32, month: u32) -> u32 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if is_leap(year) => 29,
        2 => 28,
        _ => 0,
    }
}

fn days_in_year(year: i32) -> u32 {
    if is_leap(year) { 366 } else { 365 }
}

fn week_start_of(d: NaiveDate, wkst: Weekday) -> NaiveDate {
    let diff = (d.weekday().num_days_from_monday() + 7 - wkst.num_days_from_monday()) % 7;
    d - Days::new(u64::from(diff))
}

fn jump_period(freq: Freq, interval: u32, wkst: Weekday, start: NaiveDate, from: NaiveDate) -> u64 {
    let iv = i64::from(interval);
    let k = match freq {
        Freq::Daily => (from - start).num_days() / iv,
        Freq::Weekly => {
            let w0 = week_start_of(start, wkst);
            (from - w0).num_days() / (iv * 7)
        }
        Freq::Monthly => {
            let m0 = i64::from(start.year()) * 12 + i64::from(start.month0());
            let mf = i64::from(from.year()) * 12 + i64::from(from.month0());
            (mf - m0) / iv
        }
        Freq::Yearly => i64::from(from.year() - start.year()) / iv,
    };
    u64::try_from(k.max(0)).unwrap_or(0)
}

fn period_start(freq: Freq, interval: u32, wkst: Weekday, start: NaiveDate, k: u64) -> Option<NaiveDate> {
    let step = i64::try_from(k).ok()?.checked_mul(i64::from(interval))?;
    let date = match freq {
        Freq::Daily => start.checked_add_days(Days::new(u64::try_from(step).ok()?))?,
        Freq::Weekly => {
            let days = u64::try_from(step.checked_mul(7)?).ok()?;
            week_start_of(start, wkst).checked_add_days(Days::new(days))?
        }
        Freq::Monthly => {
            let m = i64::from(start.year()) * 12 + i64::from(start.month0()) + step;
            let year = i32::try_from(m.div_euclid(12)).ok()?;
            let month = (m.rem_euclid(12) + 1) as u32;
            NaiveDate::from_ymd_opt(year, month, 1)?
        }
        Freq::Yearly => {
            let year = start.year().checked_add(i32::try_from(step).ok()?)?;
            NaiveDate::from_ymd_opt(year, 1, 1)?
        }
    };
    (date.year() <= MAX_YEAR).then_some(date)
}

fn collect_period(rule: &Rule, start: NaiveDate, k: u64, out: &mut Vec<NaiveDate>) {
    let Some(p_start) = period_start(rule.freq, rule.interval, rule.wkst, start, k) else {
        return;
    };
    match rule.freq {
        Freq::Daily => {
            if matches_month(&rule.by_month, p_start.month())
                && matches_month_day(&rule.by_month_day, p_start.day(), days_in_month(p_start.year(), p_start.month()))
                && matches_by_day_plain(&rule.by_day, p_start.weekday())
            {
                out.push(p_start);
            }
        }
        Freq::Weekly => {
            let end = p_start + Days::new(7);
            let mut d = if k == 0 { start.max(p_start) } else { p_start };
            while d < end {
                if matches_month(&rule.by_month, d.month()) && matches_by_day_plain(&rule.by_day, d.weekday()) {
                    out.push(d);
                }
                let Some(next) = d.succ_opt() else { break };
                d = next;
            }
        }
        Freq::Monthly => {
            let (year, month) = (p_start.year(), p_start.month());
            if !matches_month(&rule.by_month, month) {
                return;
            }
            let mlen = days_in_month(year, month);
            for day in 1..=mlen {
                let Some(d) = NaiveDate::from_ymd_opt(year, month, day) else { continue };
                if matches_month_day(&rule.by_month_day, day, mlen)
                    && matches_by_day_span(&rule.by_day, d.weekday(), day - 1, mlen)
                {
                    out.push(d);
                }
            }
        }
        Freq::Yearly => {
            let year = p_start.year();
            let ylen = days_in_year(year);
            let by_month_given = !rule.by_month.is_empty();
            let mut yday_before = 0u32;
            for month in 1..=12 {
                let mlen = days_in_month(year, month);
                if matches_month(&rule.by_month, month) {
                    for day in 1..=mlen {
                        let yday = yday_before + day;
                        let Some(d) = NaiveDate::from_ymd_opt(year, month, day) else { continue };
                        let (span_idx, span_len) = if by_month_given { (day - 1, mlen) } else { (yday - 1, ylen) };
                        if matches_year_day(&rule.by_year_day, yday, ylen)
                            && matches_month_day(&rule.by_month_day, day, mlen)
                            && matches_by_day_span(&rule.by_day, d.weekday(), span_idx, span_len)
                        {
                            out.push(d);
                        }
                    }
                }
                yday_before += mlen;
            }
        }
    }
}

fn select_pos<T: Copy + Ord>(candidates: &[T], by_set_pos: &[i16]) -> Vec<T> {
    if by_set_pos.is_empty() {
        return candidates.to_vec();
    }
    let len = candidates.len() as isize;
    let mut out = Vec::with_capacity(by_set_pos.len());
    for &pos in by_set_pos {
        let idx = if pos > 0 { isize::from(pos - 1) } else { len + isize::from(pos) };
        if let Ok(i) = usize::try_from(idx) && let Some(&d) = candidates.get(i) {
            out.push(d);
        }
    }
    out.sort_unstable();
    out.dedup();
    out
}

fn matches_month(by_month: &[u8], month: u32) -> bool {
    by_month.is_empty() || by_month.contains(&(month as u8))
}

fn matches_month_day(by_month_day: &[i8], day: u32, mlen: u32) -> bool {
    if by_month_day.is_empty() {
        return true;
    }
    let pos = day as i8;
    let neg = (day as i32 - mlen as i32 - 1) as i8;
    by_month_day.contains(&pos) || by_month_day.contains(&neg)
}

fn matches_year_day(by_year_day: &[i16], yday: u32, ylen: u32) -> bool {
    if by_year_day.is_empty() {
        return true;
    }
    let pos = yday as i16;
    let neg = (yday as i32 - ylen as i32 - 1) as i16;
    by_year_day.contains(&pos) || by_year_day.contains(&neg)
}

fn matches_by_day_plain(by_day: &[ByDay], wd: Weekday) -> bool {
    by_day.is_empty() || by_day.iter().any(|b| matches!(b, ByDay::Every(w) if *w == wd))
}

fn matches_by_day_span(by_day: &[ByDay], wd: Weekday, idx: u32, len: u32) -> bool {
    if by_day.is_empty() {
        return true;
    }
    let pos = (idx / 7 + 1) as i16;
    let neg = -(((len - 1 - idx) / 7 + 1) as i16);
    by_day.iter().any(|b| match *b {
        ByDay::Every(w) => w == wd,
        ByDay::Nth(n, w) => w == wd && (n == pos || n == neg),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dt(y: i32, m: u32, d: u32, h: u32, min: u32, s: u32) -> NaiveDateTime {
        NaiveDate::from_ymd_opt(y, m, d).unwrap().and_hms_opt(h, min, s).unwrap()
    }

    fn d(y: i32, m: u32, day: u32) -> NaiveDateTime {
        dt(y, m, day, 9, 0, 0)
    }

    fn run(rule: &str, start: NaiveDateTime, from: NaiveDateTime, to: NaiveDateTime) -> Vec<NaiveDateTime> {
        Rule::parse(rule).expect(rule).expand(start, from, to, &[], 1000, Some).expect(rule)
    }

    #[test]
    fn case_insensitive_parts_and_unsupported_or_bad_rules_return_none() {
        assert!(Rule::parse("freq=weekly;interval=2;wkst=su;byday=tu,su").is_some());
        for bad in [
            "",
            "INTERVAL=2",
            "FREQ=HOURLY",
            "FREQ=MINUTELY",
            "FREQ=SECONDLY",
            "FREQ=SOMETIMES",
            "FREQ=DAILY;INTERVAL=0",
            "FREQ=DAILY;INTERVAL=-1",
            "FREQ=DAILY;BYHOUR=24",
            "FREQ=DAILY;BYMINUTE=60",
            "FREQ=DAILY;BYSECOND=-1",
            "FREQ=DAILY;BYHOUR=8,9,10,11,12,13,14;BYMINUTE=0,15,30,45",
            "FREQ=YEARLY;BYWEEKNO=10",
            "FREQ=YEARLY;BYEASTER=0",
            "FREQ=DAILY;FOO=1",
            "FREQ=DAILY;BYMONTH=",
            "FREQ=DAILY;BYMONTH=13",
            "FREQ=MONTHLY;BYMONTHDAY=0",
            "FREQ=WEEKLY;BYMONTHDAY=1",
            "FREQ=MONTHLY;BYYEARDAY=1",
            "FREQ=WEEKLY;BYDAY=2MO",
            "FREQ=DAILY;BYDAY=-1FR",
            "FREQ=MONTHLY;BYDAY=0MO",
            "FREQ=MONTHLY;BYSETPOS=0",
            "FREQ=DAILY;FREQ=WEEKLY",
        ] {
            assert_eq!(Rule::parse(bad), None, "{bad}");
        }
    }

    #[test]
    fn monthly_and_yearly_defaults_skip_missing_days_and_nonmatching_dtstart() {
        assert_eq!(
            run("FREQ=MONTHLY", d(2026, 1, 31), d(2026, 1, 1), d(2026, 6, 30)),
            [d(2026, 1, 31), d(2026, 3, 31), d(2026, 5, 31)]
        );
        assert_eq!(
            run("FREQ=YEARLY", d(2024, 2, 29), d(2024, 1, 1), d(2029, 12, 31)),
            [d(2024, 2, 29), d(2028, 2, 29)]
        );
        // DTSTART is Tuesday; rule asks for Fridays -> DTSTART is not added.
        assert_eq!(
            run("FREQ=MONTHLY;BYDAY=FR;BYMONTHDAY=13", d(1997, 9, 2), d(1997, 1, 1), d(1998, 12, 31)),
            [d(1998, 2, 13), d(1998, 3, 13), d(1998, 11, 13)]
        );
    }

    #[test]
    fn weekly_wkst_changes_which_week_is_skipped_by_interval() {
        assert_eq!(
            run("FREQ=WEEKLY;INTERVAL=2;COUNT=4;BYDAY=TU,SU;WKST=MO", d(1997, 8, 5), d(1997, 1, 1), d(1998, 1, 1)),
            [d(1997, 8, 5), d(1997, 8, 10), d(1997, 8, 19), d(1997, 8, 24)]
        );
        assert_eq!(
            run("FREQ=WEEKLY;INTERVAL=2;COUNT=4;BYDAY=TU,SU;WKST=SU", d(1997, 8, 5), d(1997, 1, 1), d(1998, 1, 1)),
            [d(1997, 8, 5), d(1997, 8, 17), d(1997, 8, 19), d(1997, 8, 31)]
        );
    }

    #[test]
    fn yearly_ordinals_follow_month_when_bymonth_is_present_else_year() {
        // US Thanksgiving (4th Thursday of November).
        assert_eq!(
            run("FREQ=YEARLY;BYMONTH=11;BYDAY=4TH", d(2025, 11, 1), d(2025, 1, 1), d(2027, 12, 31)),
            [d(2025, 11, 27), d(2026, 11, 26), d(2027, 11, 25)]
        );
        // 20th Monday and last Thursday of the year.
        assert_eq!(
            run("FREQ=YEARLY;BYDAY=1TU,-1TH;COUNT=3", d(1997, 9, 2), d(1997, 1, 1), d(2000, 1, 1)),
            [d(1997, 12, 25), d(1998, 1, 6), d(1998, 12, 31)]
        );
    }

    #[test]
    fn bymonthday_byyearday_bysetpos_and_exdates_work_together() {
        assert_eq!(
            run("FREQ=MONTHLY;BYDAY=MO,TU,WE,TH,FR;BYSETPOS=-2", d(1997, 9, 29), d(1997, 9, 1), d(1998, 3, 31)),
            [d(1997, 9, 29), d(1997, 10, 30), d(1997, 11, 27), d(1997, 12, 30), d(1998, 1, 29), d(1998, 2, 26), d(1998, 3, 30)]
        );
        assert_eq!(
            run("FREQ=YEARLY;BYYEARDAY=1,-1;COUNT=4", d(1997, 9, 2), d(1997, 1, 1), d(2000, 1, 1)),
            [d(1997, 12, 31), d(1998, 1, 1), d(1998, 12, 31), d(1999, 1, 1)]
        );
        // EXDATE suppresses an occurrence without extending COUNT.
        let rule = Rule::parse("FREQ=WEEKLY;COUNT=4").unwrap();
        let ex = [d(2026, 12, 8)];
        assert_eq!(
            rule.expand(d(2026, 12, 1), d(2026, 12, 1), d(2027, 1, 1), &ex, 1000, Some),
            Some(vec![d(2026, 12, 1), d(2026, 12, 15), d(2026, 12, 22)])
        );
    }

    #[test]
    fn times_of_the_day_multiply_and_count_one_by_one() {
        assert_eq!(
            run("FREQ=DAILY;BYHOUR=9,17;BYMINUTE=0;COUNT=3", d(2026, 1, 1), d(2026, 1, 1), d(2026, 2, 1)),
            [d(2026, 1, 1), dt(2026, 1, 1, 17, 0, 0), d(2026, 1, 2)]
        );
        // The time DTSTART has, written out again, changes nothing.
        assert_eq!(
            run("FREQ=WEEKLY;BYHOUR=9;BYMINUTE=0;BYSECOND=0;COUNT=2", d(2026, 1, 1), d(2026, 1, 1), d(2026, 2, 1)),
            [d(2026, 1, 1), d(2026, 1, 8)]
        );
        // BYSETPOS picks among the times: the last Monday's last time.
        assert_eq!(
            run("FREQ=MONTHLY;BYDAY=MO;BYHOUR=9,17;BYSETPOS=-1;COUNT=2", d(2026, 1, 1), d(2026, 1, 1), d(2026, 6, 1)),
            [dt(2026, 1, 26, 17, 0, 0), dt(2026, 2, 23, 17, 0, 0)]
        );
        // COUNT with UNTIL: whichever ends first.
        assert_eq!(
            run("FREQ=DAILY;COUNT=10;UNTIL=20260103T235959", d(2026, 1, 1), d(2026, 1, 1), d(2026, 2, 1)),
            [d(2026, 1, 1), d(2026, 1, 2), d(2026, 1, 3)]
        );
        assert_eq!(run("FREQ=DAILY;COUNT=2;UNTIL=20260103", d(2026, 1, 1), d(2026, 1, 1), d(2026, 2, 1)), [d(2026, 1, 1), d(2026, 1, 2)]);
    }

    #[test]
    fn impossible_and_ancient_rules_stay_bounded_and_fast() {
        assert!(run("FREQ=DAILY;BYMONTH=2;BYMONTHDAY=30", d(1950, 1, 1), d(2026, 1, 1), d(2027, 12, 31)).is_empty());
        assert!(run("FREQ=DAILY;BYMONTH=2;BYMONTHDAY=30;COUNT=5", d(1950, 1, 1), d(2026, 1, 1), d(2027, 12, 31)).is_empty());
        let old = run("FREQ=DAILY;INTERVAL=3", d(1950, 1, 1), d(2026, 12, 1), d(2026, 12, 10));
        assert_eq!(old, [d(2026, 12, 3), d(2026, 12, 6), d(2026, 12, 9)]);
    }

    #[test]
    fn mixed_byday_large_ordinals_bysetpos_and_until_before_start_follow_rfc_5545() {
        // Mixed plain + ordinal BYDAY unions both (every Monday and 2nd Tuesday).
        assert_eq!(
            run("FREQ=MONTHLY;BYDAY=MO,2TU;COUNT=6", d(2026, 1, 1), d(2026, 1, 1), d(2026, 6, 1)),
            [
                d(2026, 1, 5),
                d(2026, 1, 12),
                d(2026, 1, 13),
                d(2026, 1, 19),
                d(2026, 1, 26),
                d(2026, 2, 2),
            ]
        );
        // -5MO in a 5-Monday month (August 2026) and -53MO in a 53-Monday leap year (2024).
        assert_eq!(
            run("FREQ=MONTHLY;BYDAY=-5MO", d(2026, 8, 1), d(2026, 8, 1), d(2026, 9, 1)),
            [d(2026, 8, 3)]
        );
        assert_eq!(
            run("FREQ=YEARLY;BYDAY=-53MO", d(2024, 1, 1), d(2024, 1, 1), d(2024, 12, 31)),
            [d(2024, 1, 1)]
        );
        // A rule that ends before it starts isn't followed; the caller shows DTSTART once.
        for ended in ["FREQ=DAILY;UNTIL=20250101T000000Z", "FREQ=DAILY;UNTIL=20251231", "FREQ=DAILY;UNTIL=20260101T085959"] {
            assert_eq!(Rule::parse(ended).unwrap().expand(d(2026, 1, 1), d(2025, 1, 1), d(2027, 1, 1), &[], 1000, Some), None, "{ended}");
        }
        // UNTIL at DTSTART itself keeps that one time.
        assert_eq!(run("FREQ=DAILY;UNTIL=20260101T090000", d(2026, 1, 1), d(2025, 1, 1), d(2027, 1, 1)), [d(2026, 1, 1)]);
        // COUNT=0 produces no occurrences.
        assert!(run("FREQ=DAILY;COUNT=0", d(2026, 1, 1), d(2026, 1, 1), d(2026, 1, 10)).is_empty());
        // BYSETPOS on Period 0 WEEKLY with a mid-week DTSTART selects from DTSTART to week end.
        assert_eq!(
            run("FREQ=WEEKLY;WKST=MO;BYDAY=MO,WE,FR;BYSETPOS=1;COUNT=3", d(2026, 1, 7), d(2026, 1, 1), d(2026, 3, 1)),
            [d(2026, 1, 7), d(2026, 1, 12), d(2026, 1, 19)]
        );
        // Date-only and floating UNTIL are inclusive through end-of-day / written wall time.
        assert_eq!(
            run("FREQ=DAILY;UNTIL=20260103", dt(2026, 1, 1, 18, 0, 0), dt(2026, 1, 1, 0, 0, 0), dt(2026, 1, 10, 0, 0, 0)),
            [dt(2026, 1, 1, 18, 0, 0), dt(2026, 1, 2, 18, 0, 0), dt(2026, 1, 3, 18, 0, 0)]
        );
        assert_eq!(
            run("FREQ=DAILY;UNTIL=20260103T175959", dt(2026, 1, 1, 18, 0, 0), dt(2026, 1, 1, 0, 0, 0), dt(2026, 1, 10, 0, 0, 0)),
            [dt(2026, 1, 1, 18, 0, 0), dt(2026, 1, 2, 18, 0, 0)]
        );
        // Long-ago DTSTART with COUNT and INTERVAL > 1 reaches the future window accurately.
        assert_eq!(
            run("FREQ=MONTHLY;INTERVAL=18;COUNT=5", d(2020, 1, 31), d(2023, 1, 1), d(2027, 1, 1)),
            [d(2023, 1, 31), d(2024, 7, 31), d(2026, 1, 31)]
        );
        // Combined BYMONTH, BYYEARDAY, BYMONTHDAY, BYDAY, BYSETPOS on YEARLY.
        assert_eq!(
            run(
                "FREQ=YEARLY;BYMONTH=1,3,12;BYYEARDAY=1,60,365;BYMONTHDAY=1,31;BYDAY=TH,SA,FR;BYSETPOS=1,-1",
                d(2020, 1, 1),
                d(2020, 1, 1),
                d(2030, 1, 1),
            ),
            [
                d(2021, 1, 1),
                d(2021, 12, 31),
                d(2022, 1, 1),
                d(2022, 12, 31),
                d(2025, 3, 1),
                d(2026, 1, 1),
                d(2026, 12, 31),
                d(2027, 1, 1),
                d(2027, 12, 31),
                d(2028, 1, 1),
                d(2029, 3, 1),
            ]
        );
    }
}
