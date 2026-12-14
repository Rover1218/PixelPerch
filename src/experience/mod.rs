//! What a person sees around the app itself: the welcome tour on the first
//! start, what's new after an update, an update's notes before it is
//! installed, and backups. The window is in `window.rs`, on its own thread.

pub mod backup;
use crate::{
    events::{AppEvent, EventSender},
    i18n::tr,
    kept,
    layout::RectF,
    ui::{
        hit::{Action, HitRegion},
        painter::{Align, Painter, TextStyle},
    },
};
use std::{
    path::Path,
    sync::{
        OnceLock,
        atomic::{AtomicBool, Ordering},
    },
};
use windows::{
    Win32::{
        System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx},
        UI::WindowsAndMessaging::{MB_ICONERROR, MB_OK, MessageBoxW},
    },
    core::{HSTRING, w},
};

/// A message box, for what can't be shown in the window.
pub fn error(msg: String) {
    if msg.is_empty() {
        return;
    }
    unsafe {
        MessageBoxW(None, &HSTRING::from(msg), w!("PixelPerch"), MB_OK | MB_ICONERROR);
    }
}

/// Tab's next place among `count`, or Shift+Tab's.
pub fn next_focus(current: Option<usize>, count: usize, back: bool) -> usize {
    if count == 0 {
        return 0;
    }
    match current.filter(|i| *i < count) {
        Some(i) if back => (i + count - 1) % count,
        Some(i) => (i + 1) % count,
        None if back => count - 1,
        None => 0,
    }
}

/// A small rounded button inside a tab.
pub fn button(p: &mut Painter, r: RectF, label: &str, action: Action, hits: &mut Vec<HitRegion>) {
    let c = p.theme.text;
    p.round_rect(r, 7.0, crate::config::Rgba(c.0, c.1, c.2, 24));
    p.text(label, r.inset(2.0), &TextStyle { size: 12.0, weight: 600, color: c, align: Align::Center, ..Default::default() });
    hits.push(HitRegion { rect: r, action, drag: false });
}

