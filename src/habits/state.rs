use std::collections::BTreeMap;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::calendar::dates::Day;
use crate::calendar::remind::now;
use crate::calendar::words::DAY_MIN;
use crate::{kept, log};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum HabitKind {
    Medication,
    #[default]
    Habit,
    Custom,
}

impl HabitKind {
    pub fn name(self) -> &'static str {
        match self {
            HabitKind::Medication => "medication",
            HabitKind::Habit => "habit",
            HabitKind::Custom => "custom",
        }
    }
    pub fn glyph(self) -> char {
        match self {
            HabitKind::Medication => '\u{E95E}',
            HabitKind::Habit => '\u{E73E}',
            HabitKind::Custom => '\u{E718}',
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum HabitDays {
    #[default]
    Daily,
    Weekdays,
    Weekends,
}

impl HabitDays {
    pub fn name(self) -> &'static str {
        match self { HabitDays::Daily=>"daily", HabitDays::Weekdays=>"weekdays", HabitDays::Weekends=>"weekends" }
    }
    pub fn allows(self, weekday_mon0: u8) -> bool {
        match self {
            HabitDays::Daily => true,
            HabitDays::Weekdays => weekday_mon0 < 5,
            HabitDays::Weekends => weekday_mon0 >= 5,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct HabitItem {
    pub id: u64,
    pub name: String,
    #[serde(default)]
    pub note: String,
    #[serde(default)]
    pub kind: HabitKind,
    #[serde(default = "true_v")]
    pub enabled: bool,
    /// Minutes of day (local), e.g. 540 = 09:00.
    #[serde(default)]
    pub times: Vec<u16>,
    #[serde(default)]
    pub days: HabitDays,
    #[serde(default = "default_snooze")]
    pub snooze_min: u32,
    #[serde(default = "true_v")]
    pub popup: bool,
    #[serde(default = "true_v")]
    pub sound: bool,
}
fn true_v() -> bool { true }
fn default_snooze() -> u32 { 10 }

impl HabitItem {
    pub fn normalized_times(&self) -> Vec<u16> {
        let mut t: Vec<u16> = self.times.iter().copied().filter(|m| *m < 24*60).collect();
        t.sort_unstable();
        t.dedup();
        t
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Default)]
pub struct DayState {
    pub day: i64,
    /// key "id:minute" -> done
    #[serde(default)]
    pub done: BTreeMap<String, bool>,
    /// key "id:minute" -> until minute since 1970
    #[serde(default)]
    pub snoozed_until: BTreeMap<String, i64>,
    /// key "id:minute" -> last notified minute since 1970
    #[serde(default)]
    pub last_notified: BTreeMap<String, i64>,
    /// key "id:minute" -> pending confirmation (ringing until user acts)
    #[serde(default)]
    pub pending: BTreeMap<String, bool>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Default)]
pub struct HabitsFile {
    #[serde(default)]
    pub items: Vec<HabitItem>,
    #[serde(default)]
    pub state: DayState,
    #[serde(default)]
    pub next_id: u64,
}

pub fn slot_key(id: u64, minute_of_day: u16) -> String {
    format!("{id}:{minute_of_day}")
}

fn weekday_mon0(day_num: i64) -> u8 { ((day_num + 3).rem_euclid(7)) as u8 }

impl HabitsFile {
    pub fn load(file: PathBuf) -> Self {
        let mut h: HabitsFile = kept::load(&file);
        h.rollover(Day::today().number());
        h
    }

    pub fn save(&self, file: &PathBuf) {
        if let Err(e) = kept::save(file, self) {
            log::debug(&format!("keeping habits failed: {e}"));
        }
    }

    pub fn rollover(&mut self, today: i64) {
        if self.state.day != today {
            self.state.day = today;
            self.state.done.clear();
            self.state.snoozed_until.clear();
            self.state.last_notified.clear();
            self.state.pending.clear();
        }
    }

    pub fn add_item(&mut self, mut item: HabitItem) -> u64 {
        self.next_id = self.next_id.max(self.items.iter().map(|i| i.id).max().unwrap_or(0) + 1);
        item.id = self.next_id;
        self.next_id += 1;
        if item.times.is_empty() { item.times.push(9*60); }
        self.items.push(item);
        self.items.last().map(|i| i.id).unwrap_or(0)
    }

    pub fn remove_item(&mut self, id: u64) {
        self.items.retain(|i| i.id != id);
        let prefix = format!("{id}:");
        self.state.done.retain(|k,_| !k.starts_with(&prefix));
        self.state.snoozed_until.retain(|k,_| !k.starts_with(&prefix));
        self.state.last_notified.retain(|k,_| !k.starts_with(&prefix));
        self.state.pending.retain(|k,_| !k.starts_with(&prefix));
    }

    pub fn mark_done(&mut self, id: u64, minute_of_day: u16) {
        let key = slot_key(id, minute_of_day);
        self.state.done.insert(key.clone(), true);
        self.state.snoozed_until.remove(&key);
        self.state.pending.remove(&key);
    }

    pub fn undo_done(&mut self, id: u64, minute_of_day: u16) {
        self.state.done.remove(&slot_key(id, minute_of_day));
    }

    pub fn snooze(&mut self, id: u64, minute_of_day: u16, until_min: i64) {
        let key = slot_key(id, minute_of_day);
        self.state.snoozed_until.insert(key.clone(), until_min);
        self.state.pending.remove(&key);
    }

    pub fn set_pending(&mut self, id: u64, minute_of_day: u16, pending: bool) {
        let key = slot_key(id, minute_of_day);
        if pending { self.state.pending.insert(key, true); } else { self.state.pending.remove(&key); }
    }

    pub fn is_done(&self, id: u64, minute_of_day: u16) -> bool {
        self.state.done.get(&slot_key(id, minute_of_day)).copied().unwrap_or(false)
    }

    pub fn is_snoozed(&self, id: u64, minute_of_day: u16, now_min: i64) -> bool {
        self.state.snoozed_until.get(&slot_key(id, minute_of_day)).copied().is_some_and(|u| u > now_min)
    }

    pub fn pending_today(&self, now_min: i64) -> Vec<(HabitItem, u16)> {
        let day = Day::from_number(now_min.div_euclid(DAY_MIN)).number();
        let weekday = weekday_mon0(day);
        let minute_now = now_min.rem_euclid(DAY_MIN) as u16;
        let mut out = Vec::new();
        for item in &self.items {
            if !item.enabled || !item.days.allows(weekday) { continue; }
            for t in item.normalized_times() {
                if t > minute_now { continue; }
                if self.is_done(item.id, t) { continue; }
                if self.is_snoozed(item.id, t, now_min) { continue; }
                out.push((item.clone(), t));
            }
        }
        out.sort_by_key(|(_, t)| *t);
        out
    }

    pub fn next_due_min(&self, now_min: i64) -> Option<(i64, HabitItem, u16)> {
        let mut best: Option<(i64, HabitItem, u16)> = None;
        for day_offset in 0..8 {
            let day_num = Day::from_number(now_min.div_euclid(DAY_MIN)).number() + day_offset;
            let weekday = weekday_mon0(day_num);
            let day_start = day_num * DAY_MIN;
            for item in &self.items {
                if !item.enabled || !item.days.allows(weekday) { continue; }
                for t in item.normalized_times() {
                    let at = day_start + t as i64;
                    if at < now_min { continue; }
                    let key = slot_key(item.id, t);
                    if day_offset == 0 && self.state.done.get(&key).copied().unwrap_or(false) { continue; }
                    let at = if day_offset == 0 {
                        if let Some(until) = self.state.snoozed_until.get(&key).copied() {
                            if until > now_min { until } else { at.max(now_min) }
                        } else { at }
                    } else { at };
                    if at < now_min { continue; }
                    let take = match &best { Some((b,_,_)) => at < *b, None => true };
                    if take { best = Some((at, item.clone(), t)); }
                }
            }
            if best.is_some() && day_offset == 0 {
                // there may be later today snoozed earlier than tomorrow; keep scanning today only already done
            }
            if day_offset > 0 && best.is_some() { break; }
        }
        // Also consider snoozed items today that may be earlier than fixed times
        let day_num = Day::from_number(now_min.div_euclid(DAY_MIN)).number();
        for item in &self.items {
            if !item.enabled || !item.days.allows(weekday_mon0(day_num)) { continue; }
            for t in item.normalized_times() {
                let key = slot_key(item.id, t);
                if self.state.done.get(&key).copied().unwrap_or(false) { continue; }
                if let Some(until) = self.state.snoozed_until.get(&key).copied() {
                    if until >= now_min {
                        let take = match &best { Some((b,_,_)) => until < *b, None => true };
                        if take { best = Some((until, item.clone(), t)); }
                    }
                }
            }
        }
        best
    }
}

pub fn now_min() -> i64 { now() }

#[cfg(test)]
mod tests {
    use super::*;

    fn item(id:u64, name:&str, times:Vec<u16>) -> HabitItem {
        HabitItem { id, name:name.into(), note:String::new(), kind:HabitKind::Habit, enabled:true, times, days:HabitDays::Daily, snooze_min:10, popup:true, sound:true }
    }

    #[test]
    fn done_and_pending() {
        let mut h = HabitsFile::default();
        h.state.day = 100;
        h.items.push(item(1,"A",vec![9*60]));
        let now = 100*DAY_MIN + 10*60;
        assert_eq!(h.pending_today(now).len(), 1);
        h.mark_done(1, 9*60);
        assert!(h.pending_today(now).is_empty());
    }
}
