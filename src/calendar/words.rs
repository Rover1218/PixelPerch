//! "call mum 6pm" into what and when (pure). Times are minutes of local time
//! since 1970, as the clock on the wall shows them.

use super::dates::{Day, Month};
use crate::i18n::Lang;

pub const DAY_MIN: i64 = 24 * 60;
/// A day without a time means this one (9:00), "tonight" this one (20:00).
const MORNING: i64 = 9 * 60;
const EVENING: i64 = 20 * 60;
/// From this hour on a bare "7" or "at 7" on another day is in the morning.
const DAY_STARTS: u32 = 7;
/// The furthest "in 3 hours", "in 2 weeks" can be.
const MOST_IN: i64 = 100_000;

/// Words that belong to the time after them.
const LINKS: [&str; 8] = ["at", "@", "on", "by", "next", "this", "around", "from"];
const LEADS: [&str; 3] = ["remind me to ", "remind me ", "reminder "];

const WEEKDAYS: [&str; 7] = ["monday", "tuesday", "wednesday", "thursday", "friday", "saturday", "sunday"];
const MONTHS: [&str; 12] = ["january", "february", "march", "april", "may", "june", "july", "august", "september", "october", "november", "december"];

/// Why there is no reminder in it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Why {
    NoTime,
    Past,
}

/// A time as it was written.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Clock {
    minute: i64,
    /// Could be in the morning or in the evening.
    either: bool,
}

/// The words, and which of them are about the time.
struct Words<'a> {
    all: Vec<&'a str>,
    low: Vec<String>,
    used: Vec<bool>,
}

impl<'a> Words<'a> {
    fn new(text: &'a str) -> Self {
        let all: Vec<&str> = text.split_whitespace().collect();
        let low: Vec<String> = all.iter().map(|w| w.trim_end_matches([',', ';', '!', '?', '.']).to_lowercase()).collect();
        Words { used: vec![false; all.len()], all, low }
    }

    fn at(&self, i: usize) -> &str {
        self.low.get(i).map_or("", String::as_str)
    }

    fn before(&self, i: usize) -> &str {
        i.checked_sub(1).map_or("", |b| self.at(b))
    }

    /// Takes `n` words from `i` on, and what leads up to them.
    fn take(&mut self, i: usize, n: usize) {
        self.used[i..i + n].fill(true);
        let mut b = i;
        while b > 0 && !self.used[b - 1] && LINKS.contains(&self.before(b)) {
            b -= 1;
            self.used[b] = true;
        }
    }

    fn rest(&self) -> String {
        let left: Vec<&str> = self.all.iter().zip(&self.used).filter(|(_, u)| !**u).map(|(w, _)| *w).collect();
        left.join(" ")
    }
}

/// "6", "6:30", "6.30" as hour and minute.
fn hour_minute(s: &str) -> Option<(u32, u32)> {
    let digits = |s: &str, most: usize| (!s.is_empty() && s.len() <= most && s.bytes().all(|b| b.is_ascii_digit())).then(|| s.parse().ok()).flatten();
    match s.split_once([':', '.']) {
        Some((h, m)) if m.len() == 2 => Some((digits(h, 2)?, digits(m, 2).filter(|m| *m < 60)?)),
        Some(_) => None,
        None => Some((digits(s, 2)?, 0)),
    }
}

/// With "am" or "pm" after it.
fn with_half(s: &str, half: &str) -> Option<Clock> {
    let late = match half {
        "am" | "a.m" => 0,
        "pm" | "p.m" => 12,
        _ => return None,
    };
    let (h, m) = hour_minute(s).filter(|(h, _)| (1..=12).contains(h))?;
    Some(Clock { minute: i64::from((h % 12 + late) * 60 + m), either: false })
}

/// `s` is a time by itself; `led`: after "at", where less will do.
fn clock(s: &str, led: bool) -> Option<Clock> {
    match s {
        "noon" => return Some(Clock { minute: 12 * 60, either: false }),
        "midnight" => return Some(Clock { minute: DAY_MIN, either: false }),
        _ => {}
    }
    if let Some(c) = ["am", "pm", "a.m", "p.m"].iter().find_map(|half| with_half(s.strip_suffix(half)?, half)) {
        return Some(c);
    }
    if !led && !s.contains(':') {
        return None;
    }
    let (h, m) = hour_minute(s).filter(|(h, _)| *h < 24)?;
    Some(Clock { minute: i64::from(h * 60 + m), either: (1..12).contains(&h) && !s.starts_with('0') })
}

/// The time in the words; the last one counts.
fn find_clock(w: &mut Words) -> Option<(usize, Clock)> {
    for i in (0..w.low.len()).rev().filter(|i| !w.used[*i]).collect::<Vec<_>>() {
        if let Some(c) = with_half(w.at(i).trim_start_matches('@'), w.at(i + 1)) {
            w.take(i, 2);
            return Some((i, c));
        }
        if let Some(c) = clock(w.at(i).trim_start_matches('@'), w.at(i).starts_with('@')) {
            w.take(i, 1);
            return Some((i, c));
        }
    }
    // "at 6", unless more follows it ("at 5 Park Street").
    for i in (1..w.low.len()).rev() {
        let next = w.at(i + 1);
        let weekday = WEEKDAYS.contains(&next)
            || (matches!(next, "on" | "next" | "this") && named(&WEEKDAYS, w.at(i + 2)).is_some());
        let ends = weekday || i + 1 == w.low.len() || w.used[i + 1]
            || matches!(w.at(i + 1), "today" | "tonight" | "tomorrow" | "tmrw" | "tmr");
        if ends && !w.used[i] && matches!(w.before(i), "at" | "@") {
            if let Some(c) = clock(w.at(i), true) {
                w.take(i, 1);
                return Some((i, c));
            }
        }
    }
    None
}

/// Durations run from now. Calendar days can take their own clock time.
enum Offset {
    Minutes(i64),
    Days(i64),
}

fn find_in(w: &mut Words) -> Option<Offset> {
    for i in 0..w.low.len().saturating_sub(1) {
        if w.at(i) != "in" {
            continue;
        }
        if w.at(i + 1) == "half" && w.at(i + 2) == "an" && w.at(i + 3) == "hour" {
            w.take(i, 4);
            return Some(Offset::Minutes(30));
        }
        let (number, unit) = w.at(i + 1).split_at(w.at(i + 1).find(|c: char| !c.is_ascii_digit()).unwrap_or(w.at(i + 1).len()));
        let (n, unit, words) = match (number, unit) {
            ("", "a" | "an" | "one") => (1, w.at(i + 2), 3),
            ("", _) => continue,
            (n, "") => (n.parse().unwrap_or(0), w.at(i + 2), 3),
            (n, unit) => (n.parse().unwrap_or(0), unit, 2),
        };
        let each = match unit {
            "m" | "min" | "mins" | "minute" | "minutes" => 1,
            "h" | "hr" | "hrs" | "hour" | "hours" => 60,
            "d" | "day" | "days" => DAY_MIN,
            "week" | "weeks" => 7 * DAY_MIN,
            _ => continue,
        };
        if (1..=MOST_IN).contains(&n) {
            w.take(i, words);
            return Some(if each >= DAY_MIN {
                Offset::Days(n * (each / DAY_MIN))
            } else {
                Offset::Minutes(n * each)
            });
        }
    }
    None
}

/// The place in `names` of `s`, written out or as its first letters.
fn named(names: &[&str], s: &str) -> Option<usize> {
    names.iter().position(|n| *n == s || (s.len() >= 3 && s.len() <= 4 && n.starts_with(s)))
}

/// 1..=31 out of "12", "12th", "3rd".
fn day_number(s: &str) -> Option<u8> {
    let digits = s.trim_end_matches(|c: char| c.is_ascii_alphabetic());
    if digits.len() > 2 || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let day: u8 = digits.parse().ok().filter(|d| (1..=31).contains(d))?;
    let suffix = match day {
        1 | 21 | 31 => "st",
        2 | 22 => "nd",
        3 | 23 => "rd",
        _ => "th",
    };
    (s == digits || s[digits.len()..] == *suffix).then_some(day)
}

/// The next `day`.`month` that isn't over.
fn next_date(month: u8, day: u8, today: Day) -> Option<Day> {
    let there = |d: &Day| Month::of(Day::from_number(d.number())) == Month::of(*d);
    (0..=8).map(|y| Day { year: today.year + y, month, day }).find(|d| there(d) && *d >= today)
}

/// Today, tomorrow and Monday to Sunday in the selected language.
/// Require an adjacent time: "Morgen" and "pazar" can be ordinary nouns too.
fn local_day(w: &mut Words, lang: Lang, today: Day) -> Option<Day> {
    let names = match lang {
        Lang::Hi => ["आज", "कल", "सोमवार", "मंगलवार", "बुधवार", "गुरुवार", "शुक्रवार", "शनिवार", "रविवार"],
        Lang::Vi => ["hôm nay", "ngày mai", "thứ hai", "thứ ba", "thứ tư", "thứ năm", "thứ sáu", "thứ bảy", "chủ nhật"],
        Lang::Ru => ["сегодня", "завтра", "понедельник", "вторник", "среда", "четверг", "пятница", "суббота", "воскресенье"],
        Lang::ZhCn => ["今天", "明天", "星期一", "星期二", "星期三", "星期四", "星期五", "星期六", "星期日"],
        Lang::Ko => ["오늘", "내일", "월요일", "화요일", "수요일", "목요일", "금요일", "토요일", "일요일"],
        Lang::Ja => ["今日", "明日", "月曜日", "火曜日", "水曜日", "木曜日", "金曜日", "土曜日", "日曜日"],
        Lang::PtBr => ["hoje", "amanhã", "segunda-feira", "terça-feira", "quarta-feira", "quinta-feira", "sexta-feira", "sábado", "domingo"],
        Lang::Fr => ["aujourd’hui", "demain", "lundi", "mardi", "mercredi", "jeudi", "vendredi", "samedi", "dimanche"],
        Lang::Es => ["hoy", "mañana", "lunes", "martes", "miércoles", "jueves", "viernes", "sábado", "domingo"],
        Lang::De => ["heute", "morgen", "montag", "dienstag", "mittwoch", "donnerstag", "freitag", "samstag", "sonntag"],
        Lang::Tr => ["bugün", "yarın", "pazartesi", "salı", "çarşamba", "perşembe", "cuma", "cumartesi", "pazar"],
        _ => return None,
    };
    for (index, name) in names.iter().enumerate() {
        let count = name.split_whitespace().count();
        for i in 0..w.low.len() {
            let end = i + count;
            if !((i > 0 && w.used[i - 1]) || w.used.get(end) == Some(&true)) {
                continue;
            }
            if !name.split_whitespace().enumerate().all(|(j, part)| {
                let word = w.at(i + j);
                word == part || (lang == Lang::Fr && word == "aujourd'hui" && part == "aujourd’hui")
                    || (lang == Lang::Tr && (word.replace('i', "ı") == part || word.replace("i\u{307}", "i") == part))
            }) {
                continue;
            }
            w.take(i, count);
            let days = match index {
                0 | 1 => index as i64,
                _ => (index as i64 - 2 - i64::from(today.weekday()) - 1).rem_euclid(7) + 1,
            };
            return Some(Day::from_number(today.number() + days));
        }
    }
    None
}

/// A day in the words. `time`: where the time was found; short names of
/// weekdays count only next to it ("fri 3pm", not "sun cream").
fn find_day(w: &mut Words, time: Option<usize>, today: Day) -> Option<(Day, bool)> {
    for i in 0..w.low.len() {
        if w.used[i] {
            continue;
        }
        let ahead = match w.at(i) {
            "today" => Some((0, false)),
            "tonight" => Some((0, true)),
            "tomorrow" | "tmrw" | "tmr" => Some((1, false)),
            _ => None,
        };
        if let Some((n, tonight)) = ahead {
            w.take(i, 1);
            return Some((Day::from_number(today.number() + n), tonight));
        }
        let by_time = time.is_some_and(|_| (i > 0 && w.used[i - 1]) || w.used.get(i + 1) == Some(&true));
        let led = matches!(w.before(i), "on" | "next" | "this" | "by");
        if let Some(n) = named(&WEEKDAYS, w.at(i)).filter(|n| WEEKDAYS[*n] == w.at(i) || by_time || led) {
            let on = (n as i64 - i64::from(today.weekday())).rem_euclid(7);
            w.take(i, 1);
            // "Next" and a day is never today.
            return Some((Day::from_number(today.number() + if on == 0 { 7 } else { on }), false));
        }
        for (m, d) in [(i, i + 1), (i + 1, i)] {
            let free = !w.used.get(m).is_none_or(|u| *u) && !w.used.get(d).is_none_or(|u| *u);
            if let (true, Some(month), Some(day)) = (free, named(&MONTHS, w.at(m)), day_number(w.at(d))) {
                let Some(date) = next_date(month as u8 + 1, day, today) else { continue };
                w.take(i, 2);
                return Some((date, false));
            }
        }
    }
    None
}

fn capital(s: &str) -> String {
    let mut c = s.chars();
    c.next().map(|f| f.to_uppercase().chain(c).collect()).unwrap_or_default()
}

/// What to say, and when. `picked` is the day on show, for text that names none.
pub fn read(text: &str, picked: Day, now: i64) -> Result<(String, i64), Why> {
    read_in(text, picked, now, crate::i18n::current())
}

fn read_in(text: &str, picked: Day, now: i64, lang: Lang) -> Result<(String, i64), Why> {
    let low = text.trim_start().to_lowercase();
    let text = LEADS.iter().find(|l| low.starts_with(**l)).and_then(|l| text.trim_start().get(l.len()..)).unwrap_or(text);
    let mut w = Words::new(text);
    let today = Day::from_number(now.div_euclid(DAY_MIN));
    let ahead = find_in(&mut w);
    let at = match ahead {
        Some(Offset::Minutes(m)) => now + m,
        _ => {
            let time = find_clock(&mut w);
            let named = match ahead {
                Some(Offset::Days(d)) => Some((Day::from_number(today.number() + d), false)),
                _ => time.and_then(|_| local_day(&mut w, lang, today)).map(|day| (day, false))
                    .or_else(|| find_day(&mut w, time.map(|t| t.0), today)),
            };
            when(time.map(|t| t.1), named, picked.max(today), today, now)?
        }
    };
    let what = capital(w.rest().trim_end_matches([',', ';', '-', ' ']));
    Ok((if what.is_empty() { crate::i18n::tr("Reminder").into() } else { what }, at))
}

fn when(time: Option<Clock>, named: Option<(Day, bool)>, picked: Day, today: Day, now: i64) -> Result<i64, Why> {
    let (day, tonight) = named.unwrap_or((picked, false));
    let start = day.number() * DAY_MIN;
    let Some(t) = time else {
        let at = start + if tonight { EVENING } else { MORNING };
        return if (named.is_some() || day > today) && at > now { Ok(at) } else { Err(Why::NoTime) };
    };
    let half = DAY_MIN / 2;
    let later = |d: i64| d + if t.either && t.minute < i64::from(DAY_STARTS) * 60 { t.minute + half } else { t.minute };
    if t.either && (tonight || day == today) {
        let both = [start + t.minute, start + t.minute + half];
        if let Some(at) = both.into_iter().skip(usize::from(tonight)).find(|at| *at > now) {
            return Ok(at);
        }
    } else if later(start) > now {
        return Ok(later(start));
    }
    // Over for today, and nobody said today: tomorrow.
    if named.is_none() { Ok(later(start + DAY_MIN)) } else { Err(Why::Past) }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A Monday, 14:05.
    const TODAY: Day = Day { year: 2026, month: 12, day: 7 };

    fn now() -> i64 {
        TODAY.number() * DAY_MIN + 14 * 60 + 5
    }

    /// What, days from today, and the time.
    fn got(text: &str) -> (String, i64, String) {
        on(text, TODAY)
    }

    fn on(text: &str, picked: Day) -> (String, i64, String) {
        let (what, at) = read(text, picked, now()).unwrap_or_else(|e| panic!("{text}: {e:?}"));
        let m = at.rem_euclid(DAY_MIN);
        (what, at.div_euclid(DAY_MIN) - TODAY.number(), format!("{}:{:02}", m / 60, m % 60))
    }

    fn is(what: &str, days: i64, time: &str) -> (String, i64, String) {
        (what.into(), days, time.into())
    }

    #[test]
    fn a_time_anywhere_in_the_words() {
        assert_eq!(got("call mum 6pm"), is("Call mum", 0, "18:00"));
        assert_eq!(got("6:30 pm call mum"), is("Call mum", 0, "18:30"));
        assert_eq!(got("remind me to call Mum at 18:30"), is("Call Mum", 0, "18:30"));
        assert_eq!(got("Take the cake out @5"), is("Take the cake out", 0, "17:00"));
        assert_eq!(got("lunch 12pm"), is("Lunch", 1, "12:00"));
        assert_eq!(got("new year midnight"), is("New year", 1, "0:00"));
        assert_eq!(got("pills, 8.15 p.m."), is("Pills", 0, "20:15"));
        assert_eq!(got("6pm"), is("Reminder", 0, "18:00"));
    }

    #[test]
    fn a_time_that_is_over_means_tomorrow_unless_today_was_said() {
        assert_eq!(got("stretch 9am"), is("Stretch", 1, "9:00"));
        assert_eq!(read("stretch today 9am", TODAY, now()), Err(Why::Past));
    }

    #[test]
    fn without_am_or_pm_the_next_one_is_meant() {
        assert_eq!(got("tea at 3"), is("Tea", 0, "15:00"));
        assert_eq!(got("tea at 1"), is("Tea", 1, "13:00"));
        assert_eq!(got("tea at 2:30"), is("Tea", 0, "14:30"));
        assert_eq!(got("run tomorrow at 8"), is("Run", 1, "8:00"));
        assert_eq!(got("dinner tomorrow at 6"), is("Dinner", 1, "18:00"));
        assert_eq!(got("run tomorrow 06:30"), is("Run", 1, "6:30"));
        assert_eq!(got("film tonight at 9"), is("Film", 0, "21:00"));
    }

    #[test]
    fn days_by_name_and_by_date() {
        assert_eq!(got("dentist tomorrow 10am"), is("Dentist", 1, "10:00"));
        assert_eq!(got("dentist on friday at 10"), is("Dentist", 4, "10:00"));
        assert_eq!(got("meeting fri 3pm"), is("Meeting", 4, "15:00"));
        assert_eq!(got("3pm wed meeting"), is("Meeting", 2, "15:00"));
        assert_eq!(got("bins next monday"), is("Bins", 7, "9:00"));
        assert_eq!(got("Mira's birthday 12 dec"), is("Mira's birthday", 5, "9:00"));
        assert_eq!(got("Mira's birthday Jan 3rd 8pm"), is("Mira's birthday", 27, "20:00"));
        assert_eq!(got("feed the cat tonight"), is("Feed the cat", 0, "20:00"));
        assert_eq!(read("taxes feb 31 9am", TODAY, now()).map(|r| r.1.div_euclid(DAY_MIN) - TODAY.number()), Ok(1));
    }

    #[test]
    fn so_long_from_now() {
        assert_eq!(got("tea in 10 minutes"), is("Tea", 0, "14:15"));
        assert_eq!(got("in 2h call back"), is("Call back", 0, "16:05"));
        assert_eq!(got("walk in half an hour"), is("Walk", 0, "14:35"));
        assert_eq!(got("walk in an hour"), is("Walk", 0, "15:05"));
        assert_eq!(got("renew in 3 days at 5pm"), is("Renew", 3, "17:00"));
        assert_eq!(got("look in the attic 5pm"), is("Look in the attic", 0, "17:00"));
    }

    #[test]
    fn the_picked_day_counts_when_none_is_named() {
        let friday = Day { day: 11, ..TODAY };
        assert_eq!(on("call mum 6pm", friday), is("Call mum", 4, "18:00"));
        assert_eq!(on("call mum", friday), is("Call mum", 4, "9:00"));
        assert_eq!(on("call mum tomorrow 6pm", friday), is("Call mum", 1, "18:00"));
        // A day that is over is no day for a reminder.
        assert_eq!(on("call mum 6pm", Day { day: 1, ..TODAY }), is("Call mum", 0, "18:00"));
    }

    #[test]
    fn ordinary_words_and_numbers_stay_words() {
        assert_eq!(got("buy sun cream 6pm"), is("Buy sun cream", 0, "18:00"));
        assert_eq!(got("pay 6.30 for 2 tickets at 5pm"), is("Pay 6.30 for 2 tickets", 0, "17:00"));
        assert_eq!(got("meet at 5 Park Street 6pm"), is("Meet at 5 Park Street", 0, "18:00"));
        assert_eq!(got("মাকে ফোন 6pm"), is("মাকে ফোন", 0, "18:00"));
    }

    #[test]
    fn without_a_time_there_is_none() {
        for t in ["", "call mum", "call mum today", "call 12 people", "at", "in", "25:00", "13pm", "in 0 minutes", "ß 6", "@"] {
            assert_eq!(read(t, TODAY, now()), Err(Why::NoTime), "{t}");
        }
    }

    #[test]
    fn elapsed_hours_do_not_become_a_calendar_day_at_nine() {
        assert_eq!(got("check in 24 hours"), is("Check", 1, "14:05"));
        assert_eq!(got("check in 2880 min"), is("Check", 2, "14:05"));
        assert_eq!(got("check in 1 day"), is("Check", 1, "9:00"));
        assert_eq!(got("check in 2 weeks at noon"), is("Check", 14, "12:00"));
    }

    #[test]
    fn a_day_after_the_hour_is_not_part_of_the_reminder_text() {
        assert_eq!(got("tea at 5 tomorrow"), is("Tea", 1, "17:00"));
        assert_eq!(got("film at 9 tonight"), is("Film", 0, "21:00"));
        assert_eq!(got("meet at 5 Park Street tomorrow"), is("Meet at 5 Park Street", 1, "9:00"));
    }

    #[test]
    fn the_weekday_can_come_after_at_and_an_hour() {
        assert_eq!(got("lesson at 4 on Friday"), is("Lesson", 4, "16:00"));
        assert_eq!(got("lesson at 8 Tuesday"), is("Lesson", 1, "8:00"));
        assert_eq!(got("lesson at 8 next Mon"), is("Lesson", 7, "8:00"));
    }

    #[test]
    fn a_quantity_next_to_a_month_is_not_always_a_date() {
        for s in ["+3", "3th", "1nd", "11st", "21th", "0th", "32nd"] {
            assert_eq!(day_number(s), None, "{s}");
        }
        for (s, n) in [("01", 1), ("2nd", 2), ("3rd", 3), ("11th", 11), ("12th", 12), ("13th", 13), ("21st", 21), ("31st", 31)] {
            assert_eq!(day_number(s), Some(n));
        }
    }

    #[test]
    fn an_impossible_date_does_not_hide_the_valid_one_after_it() {
        assert_eq!(got("review Feb 30 tomorrow 18:00"), is("Review Feb 30", 1, "18:00"));
        assert_eq!(got("review Feb 30 18:00"), is("Review Feb 30", 0, "18:00"));
    }

    #[test]
    fn february_29_can_be_eight_years_away() {
        let after = Day { year: 2096, month: 3, day: 1 };
        assert_eq!(next_date(2, 29, after), Some(Day { year: 2104, month: 2, day: 29 }));
        assert_eq!(next_date(2, 30, after), None);
        assert_eq!(next_date(12, 31, TODAY), Some(Day { day: 31, ..TODAY }));
    }

    #[test]
    fn tr_day_names_are_read_next_to_the_clock() {
        let parse = |s| read_in(s, TODAY, now(), Lang::Tr);
        let tomorrow = (TODAY.number() + 1) * DAY_MIN;
        assert_eq!(parse("Ders yarın 15:30"), Ok(("Ders".into(), tomorrow + 930)));
        assert_eq!(parse("16:00 SALI Ders"), Ok(("Ders".into(), tomorrow + 960)));
        assert_eq!(parse("Ders PAZARTESİ 15:30"), Ok(("Ders".into(), tomorrow + 6 * DAY_MIN + 930)));
        assert_eq!(parse("Ders bugün 10:00"), Err(Why::Past));
    }

    #[test]
    fn de_day_names_are_read_next_to_the_clock() {
        let parse = |s| read_in(s, TODAY, now(), Lang::De);
        let tomorrow = (TODAY.number() + 1) * DAY_MIN;
        assert_eq!(parse("Anruf morgen 15:30"), Ok(("Anruf".into(), tomorrow + 930)));
        assert_eq!(parse("16:00 Dienstag Anruf"), Ok(("Anruf".into(), tomorrow + 960)));
        assert_eq!(parse("Anruf heute 10:00"), Err(Why::Past));
    }

    #[test]
    fn es_day_names_are_read_next_to_the_clock() {
        let parse = |s| read_in(s, TODAY, now(), Lang::Es);
        let tomorrow = (TODAY.number() + 1) * DAY_MIN;
        assert_eq!(parse("Clase mañana 15:30"), Ok(("Clase".into(), tomorrow + 930)));
        assert_eq!(parse("16:00 martes Clase"), Ok(("Clase".into(), tomorrow + 960)));
        assert_eq!(parse("Clase hoy 10:00"), Err(Why::Past));
    }

    #[test]
    fn fr_day_names_are_read_next_to_the_clock() {
        let parse = |s| read_in(s, TODAY, now(), Lang::Fr);
        let tomorrow = (TODAY.number() + 1) * DAY_MIN;
        assert_eq!(parse("Cours demain 15:30"), Ok(("Cours".into(), tomorrow + 930)));
        assert_eq!(parse("16:00 mardi Cours"), Ok(("Cours".into(), tomorrow + 960)));
        assert_eq!(parse("Cours aujourd’hui 10:00"), Err(Why::Past));
    }

    #[test]
    fn ptbr_day_names_are_read_next_to_the_clock() {
        let parse = |s| read_in(s, TODAY, now(), Lang::PtBr);
        let tomorrow = (TODAY.number() + 1) * DAY_MIN;
        assert_eq!(parse("Aula amanhã 15:30"), Ok(("Aula".into(), tomorrow + 930)));
        assert_eq!(parse("16:00 terça-feira Aula"), Ok(("Aula".into(), tomorrow + 960)));
        assert_eq!(parse("Aula hoje 10:00"), Err(Why::Past));
    }

    #[test]
    fn ja_day_names_are_read_next_to_the_clock() {
        let parse = |s| read_in(s, TODAY, now(), Lang::Ja);
        let tomorrow = (TODAY.number() + 1) * DAY_MIN;
        assert_eq!(parse("授業 明日 15:30"), Ok(("授業".into(), tomorrow + 930)));
        assert_eq!(parse("16:00 火曜日 授業"), Ok(("授業".into(), tomorrow + 960)));
        assert_eq!(parse("授業 今日 10:00"), Err(Why::Past));
    }

    #[test]
    fn ko_day_names_are_read_next_to_the_clock() {
        let parse = |s| read_in(s, TODAY, now(), Lang::Ko);
        let tomorrow = (TODAY.number() + 1) * DAY_MIN;
        assert_eq!(parse("수업 내일 15:30"), Ok(("수업".into(), tomorrow + 930)));
        assert_eq!(parse("16:00 화요일 수업"), Ok(("수업".into(), tomorrow + 960)));
        assert_eq!(parse("수업 오늘 10:00"), Err(Why::Past));
    }

    #[test]
    fn zhcn_day_names_are_read_next_to_the_clock() {
        let parse = |s| read_in(s, TODAY, now(), Lang::ZhCn);
        let tomorrow = (TODAY.number() + 1) * DAY_MIN;
        assert_eq!(parse("上课 明天 15:30"), Ok(("上课".into(), tomorrow + 930)));
        assert_eq!(parse("16:00 星期二 上课"), Ok(("上课".into(), tomorrow + 960)));
        assert_eq!(parse("上课 今天 10:00"), Err(Why::Past));
    }

    #[test]
    fn ru_day_names_are_read_next_to_the_clock() {
        let parse = |s| read_in(s, TODAY, now(), Lang::Ru);
        let tomorrow = (TODAY.number() + 1) * DAY_MIN;
        assert_eq!(parse("Урок завтра 15:30"), Ok(("Урок".into(), tomorrow + 930)));
        assert_eq!(parse("16:00 вторник Урок"), Ok(("Урок".into(), tomorrow + 960)));
        assert_eq!(parse("Урок сегодня 10:00"), Err(Why::Past));
    }

    #[test]
    fn vi_day_names_are_read_next_to_the_clock() {
        let parse = |s| read_in(s, TODAY, now(), Lang::Vi);
        let tomorrow = (TODAY.number() + 1) * DAY_MIN;
        assert_eq!(parse("Học ngày mai 15:30"), Ok(("Học".into(), tomorrow + 930)));
        assert_eq!(parse("16:00 thứ ba Học"), Ok(("Học".into(), tomorrow + 960)));
        assert_eq!(parse("Học hôm nay 10:00"), Err(Why::Past));
    }

    #[test]
    fn hi_day_names_are_read_next_to_the_clock() {
        let parse = |s| read_in(s, TODAY, now(), Lang::Hi);
        let tomorrow = (TODAY.number() + 1) * DAY_MIN;
        assert_eq!(parse("कक्षा कल 15:30"), Ok(("कक्षा".into(), tomorrow + 930)));
        assert_eq!(parse("16:00 मंगलवार कक्षा"), Ok(("कक्षा".into(), tomorrow + 960)));
        assert_eq!(parse("कक्षा आज 10:00"), Err(Why::Past));
    }

    #[test]
    fn local_day_words_require_the_right_language_and_a_clock() {
        assert_eq!(read_in("Pazar listesi", TODAY, now(), Lang::Tr), Err(Why::NoTime));
        assert_eq!(read_in("Guten Morgen", TODAY, now(), Lang::De), Err(Why::NoTime));
        assert_eq!(read_in("tea yarın 16:00", TODAY, now(), Lang::En), Ok(("Tea yarın".into(), TODAY.number() * DAY_MIN + 960)));
        for lang in Lang::ALL {
            assert_eq!(read_in("tea tomorrow 16:00", TODAY, now(), lang), read("tea tomorrow 16:00", TODAY, now()));
        }
    }
}
