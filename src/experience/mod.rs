//! What a person sees around the app itself: the welcome tour on the first
//! start, what's new after an update, an update's notes before it is
//! installed, and backups. The window is in `window.rs`, on its own thread.

pub mod backup;
mod window;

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

const VERSION: &str = env!("CARGO_PKG_VERSION");
static TX: OnceLock<EventSender> = OnceLock::new();
static BUSY: AtomicBool = AtomicBool::new(false);
/// Where the window sends what the island should do.
pub fn connect(tx: EventSender) {
    let _ = TX.set(tx);
}
fn send(event: AppEvent) {
    if let Some(tx) = TX.get() {
        tx.send(event)
    }
}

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

/// What the window can open with.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Window {
    Tour,
    News,
    Available,
    Playlist,
    Export,
    Restore,
}

/// None: this version was seen already. Some(true): the very first start
/// (no files in `data` yet, no update just done); Some(false): after an update.
pub fn arrival(dir: &Path) -> Option<bool> {
    let seen = kept::read(&dir.join("seen-version")).ok();
    if seen.as_deref() == Some(VERSION.as_bytes()) {
        return None;
    }
    let existing = dir.read_dir().ok().is_some_and(|mut entries| entries.any(|e| e.ok().is_some_and(|e| e.file_type().is_ok_and(|t| t.is_file()))));
    Some(seen.is_none() && !existing && !dir.parent().is_some_and(|p| p.join("pixelperch.old").exists()))
}

/// The tour or what's new was shown: not again until the next version.
pub fn seen() {
    let _ = kept::write(&crate::config::data_dir().join("seen-version"), VERSION.as_bytes().to_vec());
}


/// Opens the window on its own thread, or brings the open one forward.
pub fn open(page: Window) {
    if window::raise_open() || BUSY.swap(true, Ordering::AcqRel) {
        window::raise_open();
        return;
    }
    // The update state belongs to the island thread.
    let ready = if page == Window::Available {
        match crate::update::status() {
            crate::update::Status::Ready(o) => Some(o.version),
            _ => None,
        }
    } else {
        None
    };
    let spawn = std::thread::Builder::new().name("pixelperch-welcome".into()).spawn(move || {
        let result = sheet(page, ready).and_then(window::show);
        BUSY.store(false, Ordering::Release);
        if let Err(e) = result {
            error(e);
        }
    });
    if let Err(e) = spawn {
        BUSY.store(false, Ordering::Release);
        error(e.to_string());
    }
}

/// `pixelperch.exe --preview <tour|news|update|playlist|export|done>`: one
/// window alone, to look at; the app is not started.
pub fn preview(name: Option<&str>) {
    use window::Sheet;
    let sheet = match name.unwrap_or("tour") {
        "news" => Sheet::News,
        "update" => Sheet::Update { version: VERSION.into(), notes: release_notes("1.2.9") },
        "playlist" => Sheet::Playlist,
        "export" => Sheet::Export([false; 3]),
        "done" => Sheet::Done { ok: true, title: tr("Backup saved").into(), text: r"C:\Users\You\Documents\PixelPerch.pixelperch".into() },
        _ => Sheet::Tour(0),
    };
    if let Err(e) = window::show(sheet) {
        error(e)
    }
}

/// What the window opens with. Choosing the backup to restore comes first.
fn sheet(page: Window, ready: Option<String>) -> Result<window::Sheet, String> {
    use window::Sheet;
    Ok(match page {
        Window::Tour => Sheet::Tour(0),
        Window::News => Sheet::News,
        Window::Available => match ready {
            Some(version) => {
                let notes = release_notes(&version);
                Sheet::Update { version, notes }
            }
            None => Sheet::News,
        },
        Window::Playlist => Sheet::Playlist,
        Window::Export => Sheet::Export([false; 3]),
        Window::Restore => {
            unsafe {
                let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
            }
            let Some(path) = backup::pick(false, None).map_err(|e| e.message().to_string())? else { return Err(String::new()) };
            match backup::Backup::read(&path) {
                Ok(backup) => Sheet::Restore { path, backup },
                Err(e) => Sheet::Done { ok: false, title: tr("That backup can't be read").into(), text: e.to_string() },
            }
        }
    })
}

/// The notes of a release on GitHub, as plain text.
fn release_notes(version: &str) -> String {
    // Read plain text only, from the tag matching the verified installer.
    let url = format!("https://api.github.com/repos/Rover1218/PixelPerch/releases/tags/v{version}");
    crate::net::Net::new()
        .ok()
        .and_then(|n| n.bytes_up_to(&url, 256 * 1024).ok().flatten())
        .and_then(|b| serde_json::from_slice::<serde_json::Value>(&b).ok())
        .filter(|v| v["tag_name"].as_str() == Some(&format!("v{version}")))
        .and_then(|v| v["body"].as_str().filter(|s| !s.trim().is_empty()).map(|s| window::plain_notes(&s.replace("\r\n", "\n"))))
        .unwrap_or_else(|| tr("Release notes are unavailable for this version.").into())
}
