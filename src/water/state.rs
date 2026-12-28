use std::io;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::calendar::dates::Day;
use crate::calendar::remind::now;
use crate::calendar::words::DAY_MIN;
use crate::kept;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct DrinkEntry {
    pub at_min: i64,
    pub ml: u32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct WaterState {
    #[serde(default)]
    pub schema_version: u32,
    /// Local day number (days since 1970, local calendar day).
    pub day: i64,
    pub drank_ml: u32,
    #[serde(default)]
    pub cups: u32,
    pub last_drink_min: Option<i64>,
    /// Next scheduled reminder time (local minutes since 1970), if any.
    pub next_due_min: Option<i64>,
    /// The last due that was shown but not acted on yet.
    pub pending_due_min: Option<i64>,
    #[serde(default)]
    pub snoozed_until_min: Option<i64>,
    #[serde(default)]
    pub paused_until_min: Option<i64>,
    #[serde(default)]
    pub history: Vec<DrinkEntry>,
}

impl Default for WaterState {
    fn default() -> Self {
        Self {
            schema_version: 1,
            day: Day::today().number(),
            drank_ml: 0,
            cups: 0,
            last_drink_min: None,
            next_due_min: None,
            pending_due_min: None,
            snoozed_until_min: None,
            paused_until_min: None,
            history: Vec::new(),
        }
    }
}

impl WaterState {
    pub fn load(file: PathBuf) -> Self {
        let mut s: WaterState = kept::load(&file);
        if s.day == 0 {
            s.day = Day::today().number();
        }
        s.rollover(Day::today().number());
        s
    }

    pub fn rollover(&mut self, today: i64) {
        if self.day != today {
            self.day = today;
            self.drank_ml = 0;
            self.cups = 0;
            self.last_drink_min = None;
            self.pending_due_min = None;
            self.snoozed_until_min = None;
            // keep pause? if it was for old day, clear it when expired naturally
            self.history.clear();
            // next_due_min is recomputed by scheduler.
        }
        // clear expired pause
        let n = now();
        if self.paused_until_min.is_some_and(|p| p <= n) {
            self.paused_until_min = None;
        }
    }

    pub fn save(&self, file: &PathBuf) -> io::Result<()> {
        kept::save(file, self)
    }

    pub fn drink(&mut self, ml: u32, at_min: i64) {
        let ml = ml.max(1);
        self.rollover(Day::from_number(at_min.div_euclid(DAY_MIN)).number());
        self.drank_ml = self.drank_ml.saturating_add(ml);
        self.cups = self.cups.saturating_add(1);
        self.last_drink_min = Some(at_min);
        self.pending_due_min = None;
        self.snoozed_until_min = None;
        self.history.push(DrinkEntry { at_min, ml });
        if self.history.len() > 96 {
            let drop = self.history.len() - 96;
            self.history.drain(0..drop);
        }
    }

    pub fn undo_last(&mut self) {
        let Some(last) = self.history.pop() else { return };
        self.drank_ml = self.drank_ml.saturating_sub(last.ml);
        self.cups = self.cups.saturating_sub(1);
        self.last_drink_min = self.history.last().map(|e| e.at_min);
    }

    pub fn reset_today(&mut self, today: i64) {
        self.day = today;
        self.drank_ml = 0;
        self.cups = 0;
        self.last_drink_min = None;
        self.pending_due_min = None;
        self.snoozed_until_min = None;
        self.history.clear();
    }

    pub fn goal_ml(&self, goal_ml: u32) -> u32 {
        goal_ml.max(1)
    }

    pub fn progress(&self, goal_ml: u32) -> f32 {
        let goal = self.goal_ml(goal_ml).max(1);
        (self.drank_ml as f32 / goal as f32).clamp(0.0, 1.0)
    }

    pub fn remaining_ml(&self, goal_ml: u32) -> u32 {
        goal_ml.saturating_sub(self.drank_ml)
    }

    pub fn mark_due(&mut self, at_min: i64) {
        self.rollover(Day::from_number(at_min.div_euclid(DAY_MIN)).number());
        self.pending_due_min = Some(at_min);
        self.snoozed_until_min = None;
    }

    pub fn clear_due(&mut self) {
        self.pending_due_min = None;
    }

    pub fn is_due(&self) -> bool {
        self.pending_due_min.is_some()
    }

    pub fn snooze(&mut self, until_min: i64) {
        self.pending_due_min = None;
        self.snoozed_until_min = Some(until_min);
        self.next_due_min = Some(until_min);
    }

    pub fn pause_until(&mut self, until_min: i64) {
        self.paused_until_min = Some(until_min);
        self.pending_due_min = None;
        self.snoozed_until_min = None;
        self.next_due_min = None;
    }

    pub fn resume(&mut self) {
        self.paused_until_min = None;
    }

    pub fn is_paused(&self, now_min: i64) -> bool {
        self.paused_until_min.is_some_and(|p| p > now_min)
    }

    pub fn next_due_text(&self, now_min: i64) -> Option<String> {
        if let Some(p) = self.paused_until_min {
            if p > now_min {
                let t = crate::taskbar::clock::time_of(p.rem_euclid(DAY_MIN) as u16);
                return Some(crate::i18n::trf("Paused until {}", &[&t]));
            }
        }
        let at = self.next_due_min?;
        if at <= now_min {
            return Some(crate::i18n::tr("Now").into());
        }
        let left = at - now_min;
        let h = left / 60;
        let m = left % 60;
        let time = crate::taskbar::clock::time_of(at.rem_euclid(DAY_MIN) as u16);
        if h > 0 {
            Some(crate::i18n::trf("{} (in {}h {}m)", &[&time, &h, &m]))
        } else {
            Some(crate::i18n::trf("{} (in {} min)", &[&time, &m]))
        }
    }
}

pub fn now_min() -> i64 {
    now()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rollover_clears_day() {
        let mut s = WaterState { schema_version: 1, day: 1, drank_ml: 500, cups: 2, last_drink_min: Some(10), next_due_min: Some(20), pending_due_min: Some(20), snoozed_until_min: None, paused_until_min: None, history: vec![DrinkEntry { at_min: 10, ml: 250 }] };
        s.rollover(2);
        assert_eq!(s.day, 2);
        assert_eq!(s.drank_ml, 0);
        assert_eq!(s.cups, 0);
        assert!(s.history.is_empty());
        assert!(s.pending_due_min.is_none());
    }

    #[test]
    fn drink_and_undo() {
        let mut s = WaterState::default();
        let t = 20_000 * DAY_MIN + 9 * 60;
        s.day = 20_000;
        s.drink(250, t);
        s.drink(250, t + 60);
        assert_eq!((s.drank_ml, s.cups, s.history.len()), (500, 2, 2));
        s.undo_last();
        assert_eq!((s.drank_ml, s.cups, s.history.len()), (250, 1, 1));
        assert_eq!(s.last_drink_min, Some(t));
    }

    #[test]
    fn snooze_clears_pending() {
        let mut s = WaterState::default();
        s.mark_due(100);
        assert!(s.is_due());
        s.snooze(130);
        assert!(!s.is_due());
        assert_eq!(s.next_due_min, Some(130));
    }
}
