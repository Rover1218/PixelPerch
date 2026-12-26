//! Screen time: how long each app was in front, and how long it ran behind
//! the others meanwhile, day by day. Only counted while its tab is on, and
//! only kept in the data folder: the last days in `screentime.json`, which is
//! written every minute, the days before them in `screentime-older.json`,
//! which is written at most once a day, and in memory only while it is sorted
//! or looked at.

pub mod panel;
pub mod span;
pub mod watch;

use std::collections::{BTreeMap, BTreeSet};
use std::ops::RangeInclusive;
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use crate::i18n::{tr, trf};

/// Days in a week's chart.
pub const DAYS: i64 = 7;
/// Days in the file that is written all the time, with today: a week and the
/// one it is compared with.
pub const RECENT: i64 = 14;
/// A date is believed when so many days were counted in the four weeks up to
/// it. Until then nothing goes by its age: a PC that starts with a wrong date
/// would lose everything.
const SURE: usize = 3;
const MINUTE: u64 = 60_000;

/// What the tab's threads have read.
#[derive(Debug)]
pub enum News {
    Older(Arc<Log>),
    Icons(Vec<Icon>),
}

/// An app's icon, premultiplied BGRA.
#[derive(Debug)]
pub struct Icon {
    pub name: String,
    pub size: (u32, u32),
    pub pixels: Vec<u8>,
}

/// An app in front.
#[derive(Clone, Debug, PartialEq)]
pub struct App {
    pub name: String,
    pub exe: String,
}

type Apps = BTreeMap<String, u64>;
type Days = BTreeMap<i64, Apps>;

/// An app of some days: milliseconds in front, and behind others.
#[derive(Clone, Debug, PartialEq)]
pub struct Used {
    pub name: String,
    pub front: u64,
    pub behind: u64,
}

/// What one file holds.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Log {
    /// Per day (its number) and app: milliseconds in front.
    days: Days,
    /// The same for running while something else was in front.
    behind: Days,
    /// Where each app's program is, for its icon. Not what an app is known
    /// by: many are in another folder after every update.
    exes: BTreeMap<String, String>,
}

impl Log {
    pub fn add(&mut self, day: i64, app: &App, ms: u64) {
        *self.days.entry(day).or_default().entry(app.name.clone()).or_default() += ms;
        if self.exes.get(&app.name) != Some(&app.exe) {
            self.exes.insert(app.name.clone(), app.exe.clone());
        }
    }

    pub fn add_behind(&mut self, day: i64, name: &str, ms: u64) {
        *self.behind.entry(day).or_default().entry(name.into()).or_default() += ms;
    }

    /// Every app that was in front on one of its days, and its program.
    pub fn known(&self) -> &BTreeMap<String, String> {
        &self.exes
    }

    fn numbers(&self) -> BTreeSet<i64> {
        self.days.keys().chain(self.behind.keys()).copied().collect()
    }

    /// The first day of the last `within`, if there is one.
    pub fn first(&self, today: i64, within: i64) -> Option<i64> {
        self.numbers().range(today - within + 1..=today).next().copied()
    }

    /// Only these days, with where their apps are.
    pub fn part(&self, which: &BTreeSet<i64>) -> Log {
        let some = |days: &Days| days.iter().filter(|(d, _)| which.contains(d)).map(|(d, apps)| (*d, apps.clone())).collect();
        let mut out = Log { days: some(&self.days), behind: some(&self.behind), exes: self.exes.clone() };
        out.tidy();
        out
    }

    pub fn remove(&mut self, which: &BTreeSet<i64>) {
        for days in [&mut self.days, &mut self.behind] {
            days.retain(|d, _| !which.contains(d));
        }
        self.tidy();
    }

    fn tidy(&mut self) {
        let days = &self.days;
        self.exes.retain(|name, _| days.values().any(|apps| apps.contains_key(name)));
    }

    /// Takes in the days of `other`. A day both have counts once, by the
    /// longer time: after a stop between two files it is in each of them.
    pub fn join(&mut self, other: Log) {
        for (mine, theirs) in [(&mut self.days, other.days), (&mut self.behind, other.behind)] {
            for (day, apps) in theirs {
                let to = mine.entry(day).or_default();
                for (name, ms) in apps {
                    let had = to.entry(name).or_default();
                    *had = ms.max(*had);
                }
            }
        }
        self.exes.extend(other.exes);
    }
}

/// Which of `days` are too old when the last `within` stay: by the date, once
/// it is believed, and until then the first ones when there are more than
/// `most`. Days after today never are: one of the two is wrong.
fn too_old(days: &BTreeSet<i64>, today: i64, within: i64, most: usize) -> BTreeSet<i64> {
    let sure = days.range(today - 2 * RECENT + 1..=today).count() >= SURE;
    let gone = if sure { days.range(..=today - within).count() } else { days.len().saturating_sub(most) };
    days.iter().copied().take(gone).collect()
}

/// Everything that can be looked at: the last days, and those before them
/// once they were read.
#[derive(Clone, Debug, Default)]
pub struct History {
    pub recent: Log,
    pub older: Arc<Log>,
}

impl History {
    /// Takes what was counted so far. A day that has just moved to the older
    /// ones is kept here too: they were read before it did.
    pub fn renew(&mut self, recent: Log) {
        let left = &self.recent.numbers() - &recent.numbers();
        if !left.is_empty() {
            Arc::make_mut(&mut self.older).join(self.recent.part(&left));
        }
        self.recent = recent;
    }

    /// Takes the older days that were read, with those that moved meanwhile.
    pub fn read(&mut self, older: Arc<Log>) {
        let moved = std::mem::replace(&mut self.older, older);
        if *moved != Log::default() {
            Arc::make_mut(&mut self.older).join(Arc::unwrap_or_clone(moved));
        }
    }

    fn on(&self, day: i64, which: fn(&Log) -> &Days) -> Option<&Apps> {
        which(&self.recent).get(&day).or_else(|| which(&self.older).get(&day))
    }

    pub fn total(&self, days: RangeInclusive<i64>) -> u64 {
        days.filter_map(|d| self.on(d, |l| &l.days)).flat_map(BTreeMap::values).sum()
    }

    /// The apps of some days, the most used first.
    pub fn apps(&self, days: RangeInclusive<i64>) -> Vec<Used> {
        let mut sums: BTreeMap<&str, (u64, u64)> = BTreeMap::new();
        for d in days {
            for (name, ms) in self.on(d, |l| &l.days).into_iter().flatten() {
                sums.entry(name).or_default().0 += ms;
            }
            for (name, ms) in self.on(d, |l| &l.behind).into_iter().flatten() {
                sums.entry(name).or_default().1 += ms;
            }
        }
        let mut out: Vec<Used> = sums.into_iter().map(|(n, (front, behind))| Used { name: n.into(), front, behind }).collect();
        out.sort_by_key(|u| std::cmp::Reverse((u.front, u.behind)));
        out
    }

    pub fn exe(&self, name: &str) -> Option<&str> {
        self.recent.exes.get(name).or_else(|| self.older.exes.get(name)).map(String::as_str)
    }

    /// How many of the days anything was counted on.
    pub fn used_days(&self, days: RangeInclusive<i64>) -> usize {
        days.filter(|d| self.on(*d, |l| &l.days).is_some()).count()
    }
}

/// "2 h 5 min", "12 min", "under 1 min", "0 min".
pub fn time_text(ms: u64) -> String {
    let m = ms / MINUTE;
    match (m / 60, m % 60) {
        (0, 0) if ms == 0 => tr("0 min").into(),
        (0, 0) => tr("under 1 min").into(),
        (0, m) => trf("{} min", &[&m]),
        (h, 0) => trf("{} h", &[&h]),
        (h, m) => trf("{} h {} min", &[&h, &m]),
    }
}

/// The same for large letters: from 100 hours on the minutes don't matter.
pub fn short_time_text(ms: u64) -> String {
    let hour = 60 * MINUTE;
    time_text(if ms >= 100 * hour { ms / hour * hour } else { ms })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn app(name: &str) -> App {
        App { name: name.into(), exe: format!("C:/{name}.exe") }
    }

    fn week(today: i64) -> RangeInclusive<i64> {
        today - DAYS + 1..=today
    }

    fn of(recent: Log) -> History {
        History { recent, ..History::default() }
    }

    fn set(days: &[i64]) -> BTreeSet<i64> {
        days.iter().copied().collect()
    }

    #[test]
    fn times_add_up_per_day_and_over_the_week() {
        let mut l = Log::default();
        l.add(100, &app("a"), 5);
        l.add(101, &app("b"), 7);
        l.add(101, &app("a"), 1);
        l.add(101, &app("a"), 1);
        let h = of(l);
        let used = |name: &str, front, behind| Used { name: name.into(), front, behind };
        assert_eq!(h.apps(101..=101), [used("b", 7, 0), used("a", 2, 0)]);
        assert_eq!((h.total(101..=101), h.total(week(101)), h.total(99..=99)), (9, 14, 0));
        assert_eq!(h.apps(week(101))[0], used("a", 7, 0));
    }

    #[test]
    fn time_behind_others_is_told_apart() {
        let mut l = Log::default();
        l.add(100, &app("game"), 50);
        l.add(100, &app("chat"), 1);
        l.add_behind(100, "chat", 50);
        l.add_behind(101, "chat", 9);
        let h = of(l);
        let used = |front, behind| Used { name: "chat".into(), front, behind };
        assert_eq!((h.apps(100..=100)[1].clone(), h.apps(101..=101)), (used(1, 50), vec![used(0, 9)]));
        // It isn't time of one's own.
        assert_eq!((h.total(week(101)), h.used_days(week(101))), (51, 1));
    }

    #[test]
    fn what_was_kept_before_there_was_a_behind_still_reads() {
        let l: Log = serde_json::from_str(r#"{"days":{"100":{"a":5}},"exes":{"a":"C:/a.exe"}}"#).unwrap();
        assert_eq!((l.behind.len(), of(l).total(100..=100)), (0, 5));
    }

    #[test]
    fn older_days_are_seen_with_the_last_ones_and_none_twice() {
        let (mut recent, mut older) = (Log::default(), Log::default());
        recent.add(100, &app("a"), 5);
        older.add(50, &app("old"), 7);
        // Still in both files.
        older.add(100, &app("a"), 5);
        let h = History { recent, older: Arc::new(older) };
        assert_eq!((h.total(50..=100), h.used_days(50..=100)), (12, 2));
        assert_eq!((h.exe("old"), h.exe("a"), h.exe("none")), (Some("C:/old.exe"), Some("C:/a.exe"), None));
    }

    #[test]
    fn days_too_far_away_go_and_their_apps_with_them() {
        let mut l = Log::default();
        l.add(100, &app("old"), 5);
        l.add_behind(99, "old", 5);
        (101..=114).for_each(|d| l.add(d, &app("new"), 5));
        let old = too_old(&l.numbers(), 114, 14, 28);
        assert_eq!(old, set(&[99, 100]));
        let part = l.part(&old);
        assert_eq!((part.numbers(), part.known().len()), (old.clone(), 1));
        l.remove(&old);
        assert_eq!((l.numbers().len(), l.known().contains_key("old")), (14, false));
        assert_eq!((l.first(114, 14), l.first(114, 3), l.first(50, 14)), (Some(101), Some(112), None));
    }

    #[test]
    fn a_wrong_date_for_a_while_costs_nothing() {
        // Two years, and a clock that says something else.
        let today = 20_000;
        let days: BTreeSet<i64> = (today - 730..=today).collect();
        for wrong in [0, today - 1400, today - 745, today + 40, today + 365, today + 9000] {
            assert!(too_old(&days, wrong, 731, 731).is_empty(), "{wrong}");
        }
        // Behind, among the days that were counted: those after it stay.
        assert!(too_old(&days, today - 20, 731, 731).is_empty());
        let recent: BTreeSet<i64> = (today - 13..=today).collect();
        assert!(too_old(&recent, today - 20, 14, 28).is_empty() && too_old(&recent, 0, 14, 28).is_empty());
        // A day counted long ago by mistake goes when it is right again.
        assert_eq!(too_old(&(&days | &set(&[3])), today, 731, 731), set(&[3]));
        // And days of next year take no real one's place.
        let ahead: BTreeSet<i64> = (today + 365..today + 385).collect();
        assert!(too_old(&(&recent | &ahead), today, 14, 14).is_empty());
    }

    #[test]
    fn a_day_that_moves_while_it_is_looked_at_stays() {
        let mut before = Log::default();
        (100..=114).for_each(|d| before.add(d, &app("a"), 5));
        let after = |l: &Log| {
            let mut l = l.clone();
            l.remove(&set(&[100]));
            l
        };
        let mut older = Log::default();
        older.add(50, &app("a"), 5);
        let mut h = of(before.clone());
        h.renew(after(&before));
        assert_eq!(h.total(1..=200), 75);
        // Read before it moved, but here only now.
        h.read(Arc::new(older));
        assert_eq!((h.total(1..=200), h.recent.numbers().len()), (80, 14));
    }

    #[test]
    fn days_go_too_when_the_pc_is_seldom_used() {
        let weekly: BTreeSet<i64> = (0..40).map(|w| w * 7).collect();
        assert_eq!(&weekly - &too_old(&weekly, 273, 14, 28), set(&[266, 273]));
        // Once a month: the date is never sure, but their number is.
        let monthly: BTreeSet<i64> = (0..40).map(|m| m * 30).collect();
        let old = too_old(&monthly, 1170, 14, 28);
        assert_eq!((old.len(), old.last()), (12, Some(&330)));
    }

    #[test]
    fn joining_twice_is_joining_once() {
        let (mut a, mut b) = (Log::default(), Log::default());
        a.add(100, &app("a"), 5);
        b.add(100, &app("a"), 9);
        b.add(101, &app("b"), 1);
        b.add_behind(101, "a", 2);
        a.join(b.clone());
        let once = a.clone();
        a.join(b);
        assert_eq!((&a, of(once.clone()).total(100..=101)), (&once, 10));
    }

    #[test]
    fn the_kept_file_reads_back() {
        let mut l = Log::default();
        l.add(100, &app("a"), 5);
        let text = serde_json::to_string(&l).unwrap();
        assert_eq!(serde_json::from_str::<Log>(&text).unwrap(), l);
        assert_eq!(serde_json::from_str::<Log>("{}").unwrap(), Log::default());
    }

    #[test]
    fn times_are_short() {
        let t = |m: u64| time_text(m * MINUTE);
        assert_eq!([t(0), time_text(5), t(12), t(60), t(125)], ["0 min", "under 1 min", "12 min", "1 h", "2 h 5 min"]);
        assert_eq!([short_time_text(125 * MINUTE), short_time_text(6065 * MINUTE)], ["2 h 5 min", "101 h"]);
    }
}
