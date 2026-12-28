use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use windows::Win32::System::SystemInformation::GetLocalTime;

use crate::calendar::words::DAY_MIN;
use crate::config::WaterCfg;
use crate::events::{AppEvent, EventSender};
use crate::net;

use super::state::now_min;

static WAIT: AtomicU64 = AtomicU64::new(0);

/// Returns local minutes since 1970 for the next reminder, or None when disabled.
pub fn next_due(cfg: &WaterCfg, now: i64, last_drink: Option<i64>) -> Option<i64> {
    if !cfg.enabled {
        return None;
    }
    let interval = cfg.interval_min.clamp(15, 240) as i64;
    let base = last_drink.unwrap_or(now);
    let mut candidate = if last_drink.is_some() { base + interval } else { now + interval };
    if candidate < now {
        candidate = now;
    }
    Some(adjust_to_active(cfg, candidate))
}

fn weekday_mon0(day_num: i64) -> u8 {
    // Day::number() is days since 1970-01-01 which was a Thursday (Mon0=3).
    ((day_num + 3).rem_euclid(7)) as u8
}

fn adjust_to_active(cfg: &WaterCfg, at: i64) -> i64 {
    let start_h = cfg.active_start_hour.min(23) as i64;
    let end_h = cfg.active_end_hour.min(23) as i64;
    let mut t = at;
    // limit iterations to avoid infinite loops on bad config
    for _ in 0..14 {
        let day_num = t.div_euclid(DAY_MIN);
        let min_of_day = t.rem_euclid(DAY_MIN);
        let start = start_h * 60;
        let end = end_h * 60;
        let day_ok = cfg.active_days.allows(weekday_mon0(day_num));

        if !day_ok {
            t = (day_num + 1) * DAY_MIN + start;
            continue;
        }

        if start_h == end_h {
            return t;
        }

        if start < end {
            if min_of_day < start {
                return day_num * DAY_MIN + start;
            }
            if min_of_day >= end {
                t = (day_num + 1) * DAY_MIN + start;
                continue;
            }
            return t;
        }

        // overnight window, e.g. 22:00-06:00
        if min_of_day >= end && min_of_day < start {
            // before start, but overnight means evening is allowed; move to start today
            t = day_num * DAY_MIN + start;
            continue;
        }
        return t;
    }
    t
}

pub fn arm_at(tx: &EventSender, at: i64) {
    let run = WAIT.fetch_add(1, Ordering::Relaxed) + 1;
    let tx = tx.clone();
    net::spawn("water-reminder", move || loop {
        if WAIT.load(Ordering::Relaxed) != run {
            return;
        }
        let now = now_min();
        let left = at - now;
        if left <= 0 {
            if WAIT.load(Ordering::Relaxed) == run {
                tx.send(AppEvent::WaterDue);
            }
            return;
        }
        let t = unsafe { GetLocalTime() };
        let to_minute = Duration::from_millis(crate::taskbar::clock::ms_to_next_minute(t.wSecond, t.wMilliseconds).into());
        let cap = Duration::from_secs(20);
        std::thread::sleep(to_minute.min(cap).min(Duration::from_secs((left as u64).saturating_mul(60))));
    });
}

pub fn arm(tx: &EventSender, cfg: &WaterCfg, last_drink: Option<i64>) {
    let Some(at) = next_due(cfg, now_min(), last_drink) else {
        disarm();
        return;
    };
    arm_at(tx, at);
}

pub fn disarm() {
    WAIT.fetch_add(1, Ordering::Relaxed);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{WaterCfg, WaterDays};

    fn cfg() -> WaterCfg {
        WaterCfg { enabled: true, interval_min: 60, goal_ml: 2000, daily_goal_cups: 8, cup_ml: 250, quick_add_ml: 500, active_start_hour: 8, active_end_hour: 23, active_days: WaterDays::Daily, snooze_min: 10, show_popup: true, sound: true, remind_after_goal: false, display_unit: crate::config::WaterDisplayUnit::Both, popup_detail: crate::config::WaterPopupDetail::Summary }
    }

    #[test]
    fn next_due_uses_interval() {
        let c = cfg();
        let day = 20_000 * DAY_MIN;
        let now = day + 9 * 60;
        let at = next_due(&c, now, Some(day + 8 * 60)).unwrap();
        assert_eq!(at, day + 9 * 60);
    }

    #[test]
    fn next_due_moves_before_active_start() {
        let c = cfg();
        let day = 20_000 * DAY_MIN;
        let now = day + 6 * 60;
        let at = next_due(&c, now, None).unwrap();
        assert_eq!(at, day + 8 * 60);
    }

    #[test]
    fn next_due_moves_after_active_end_to_next_day() {
        let c = cfg();
        let day = 20_000 * DAY_MIN;
        let now = day + 23 * 60 + 30;
        let at = next_due(&c, now, None).unwrap();
        assert_eq!(at, (day + DAY_MIN) + 8 * 60);
    }

    #[test]
    fn weekdays_skip_weekend() {
        let mut c = cfg();
        c.active_days = WaterDays::Weekdays;
        // 2024-01-06 is a Saturday? Let's compute from known day: 1970-01-01 was Thu.
        // day_num 0 = 1970-01-01 Thu. We want a Saturday: +2 days => day 2.
        let sat = 2 * DAY_MIN + 12 * 60;
        let at = next_due(&c, sat, None).unwrap();
        // should move to Monday 8:00
        let mon = 4 * DAY_MIN + 8 * 60;
        assert_eq!(at, mon);
    }
}
