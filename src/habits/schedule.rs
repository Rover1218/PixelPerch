use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use windows::Win32::System::SystemInformation::GetLocalTime;

use crate::events::{AppEvent, EventSender};
use crate::net;

use super::state::{HabitItem, HabitsFile, now_min};

static WAIT: AtomicU64 = AtomicU64::new(0);

pub fn next_due(file: &HabitsFile, now: i64) -> Option<(i64, HabitItem, u16)> {
    file.next_due_min(now)
}

pub fn arm_at(tx: &EventSender, at: i64, item: &HabitItem, slot: u16) {
    let run = WAIT.fetch_add(1, Ordering::Relaxed) + 1;
    let tx = tx.clone();
    let id = item.id.to_string();
    let name = item.name.clone();
    let kind = item.kind.name().to_string();
    let note = item.note.clone();
    let _ = slot;
    net::spawn("habit-reminder", move || loop {
        if WAIT.load(Ordering::Relaxed) != run { return; }
        let now = now_min();
        let left = at - now;
        if left <= 0 {
            if WAIT.load(Ordering::Relaxed) == run {
                tx.send(AppEvent::HabitDue { id, name, kind, note });
            }
            return;
        }
        let t = unsafe { GetLocalTime() };
        let to_minute = Duration::from_millis(crate::taskbar::clock::ms_to_next_minute(t.wSecond, t.wMilliseconds).into());
        let cap = Duration::from_secs(20);
        std::thread::sleep(to_minute.min(cap).min(Duration::from_secs((left as u64).saturating_mul(60))));
    });
}

pub fn disarm() {
    WAIT.fetch_add(1, Ordering::Relaxed);
}
