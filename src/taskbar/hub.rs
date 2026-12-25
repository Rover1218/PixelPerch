//! theHUB's mini bar at the dock's end (`[taskbar] thehub`).
//!
//! theHUB is a separate app (github.com/isoplease/theHUB). While it runs in
//! its mini layout it writes how much room its bar wants to `hub.json`, then
//! posts `MESSAGE` to our docks. A dock keeps that room after its clock and
//! writes where the room is to `slot.json`; theHUB reads that and puts its
//! own bar there, over our glass, so the two look like one dock. Both files
//! are in `%LOCALAPPDATA%\PixelPerch-theHUB`.
//!
//! We never move theHUB's windows ourselves: it places them (see CLAUDE.md,
//! "No features that drive other apps' windows"). Nothing here polls: the
//! dock looks at `hub.json` when theHUB says so, when the setting changes,
//! and with the clock's tick each minute (to notice a theHUB that crashed).
//!
//! HORUS (github.com/isoplease/HORUS), the owner's PC monitor, does the same
//! with its locked mini bar (`[taskbar] horus`), through `horus.json`,
//! `PixelPerch.Horus` and `%LOCALAPPDATA%\PixelPerch-Horus`. It has one bar,
//! so it also says where that is, and only the dock on that screen keeps room.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use windows::Win32::Foundation::{CloseHandle, STILL_ACTIVE};
use windows::Win32::System::Threading::{GetExitCodeProcess, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION};

use crate::layout::RectI;
use crate::log;

/// An app whose bar sits on the dock.
#[derive(Clone, Copy, Debug)]
pub struct Guest {
    /// The folder both sides write to, in `%LOCALAPPDATA%`.
    folder: &'static str,
    /// The file it asks in.
    asks: &'static str,
    /// The most room its bar may take (DIP): an unreadable or wild value
    /// never pushes the apps off the dock.
    most: f32,
}

pub const THEHUB: Guest = Guest { folder: "PixelPerch-theHUB", asks: "hub.json", most: 640.0 };
/// Its bar grows with every drive.
pub const HORUS: Guest = Guest { folder: "PixelPerch-Horus", asks: "horus.json", most: 960.0 };

/// The registered window message theHUB posts to every `PixelPerchBar`
/// window after it changed `hub.json`.
pub const MESSAGE: windows::core::PCWSTR = windows::core::w!("PixelPerch.theHUB");
/// The same from HORUS, for `horus.json`.
pub const HORUS_MESSAGE: windows::core::PCWSTR = windows::core::w!("PixelPerch.Horus");

/// What a guest asks for.
#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
pub struct Request {
    /// Its process, so a crashed one keeps no room.
    pub pid: u32,
    /// Room along the dock (DIP); 0 when it isn't in its mini layout.
    pub width: f32,
    /// A point on the screen its bar is on (physical px), when it has only
    /// one; without it every dock keeps room.
    #[serde(default)]
    pub at: Option<(i32, i32)>,
}

/// The room to keep: how much (DIP, 0 for none) and on which screen.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Room {
    pub width: f32,
    at: Option<(i32, i32)>,
}

impl Room {
    /// The room on the dock of this screen (DIP).
    pub fn on(&self, screen: RectI) -> f32 {
        if self.at.is_none_or(|(x, y)| screen.contains(x, y)) { self.width } else { 0.0 }
    }
}

/// Where a guest's bar goes on one dock (physical px).
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
struct Slot {
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
    /// The dock is out; when it is tucked away or gone, the bar hides.
    shown: bool,
}

#[derive(Serialize)]
struct Slots {
    /// Our process, so the guest doesn't follow a dock that crashed.
    pid: u32,
    slots: Vec<Slot>,
}

impl Guest {
    fn folder(&self) -> Option<PathBuf> {
        Some(PathBuf::from(std::env::var_os("LOCALAPPDATA")?).join(self.folder))
    }

    /// The room it wants now; none when it doesn't run, isn't in its mini
    /// layout, or never said anything.
    pub fn wanted(&self) -> Room {
        let request = self.folder().and_then(|f| std::fs::read_to_string(f.join(self.asks)).ok()).and_then(|t| parse_request(&t));
        room_for(request, self.most, alive)
    }
}

/// A request from its file's text; `None` when it can't be read.
pub fn parse_request(text: &str) -> Option<Request> {
    let r: Request = serde_json::from_str(text).ok()?;
    r.width.is_finite().then_some(r)
}

/// The room to keep for a request whose process is (or isn't) alive.
pub fn room_for(request: Option<Request>, most: f32, alive: impl Fn(u32) -> bool) -> Room {
    match request {
        Some(r) if r.width > 0.0 && alive(r.pid) => Room { width: r.width.min(most), at: r.at },
        _ => Room::default(),
    }
}

fn alive(pid: u32) -> bool {
    unsafe {
        let Ok(h) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else { return false };
        let mut code = 0u32;
        let running = GetExitCodeProcess(h, &mut code).is_ok() && code == STILL_ACTIVE.0 as u32;
        let _ = CloseHandle(h);
        running
    }
}

/// `slot.json`'s text for the docks' rooms (rect, out).
fn slots_text(pid: u32, rooms: &[(RectI, bool)]) -> String {
    let slots = rooms.iter().map(|(r, shown)| Slot { left: r.left, top: r.top, right: r.right, bottom: r.bottom, shown: *shown }).collect();
    serde_json::to_string(&Slots { pid, slots }).unwrap_or_default()
}

/// The room the docks keep for a guest, and what they last told it.
pub struct Link {
    guest: Guest,
    pub room: Room,
    /// `slot.json` as last written; `None` while there is none of ours.
    written: Option<String>,
}

impl Link {
    pub fn new(guest: Guest) -> Self {
        Self { guest, room: Room::default(), written: None }
    }

    /// Keeps the room its guest wants now, or none when it is switched off;
    /// whether that changed.
    pub fn refresh(&mut self, on: bool) -> bool {
        let wanted = if on { self.guest.wanted() } else { Room::default() };
        std::mem::replace(&mut self.room, wanted) != wanted
    }

    /// Tells the guest where its bar goes; writes only when that changed.
    pub fn publish(&mut self, rooms: &[(RectI, bool)]) {
        if rooms.is_empty() {
            return self.clear();
        }
        let text = slots_text(std::process::id(), rooms);
        if self.written.as_deref() == Some(text.as_str()) {
            return;
        }
        let Some(dir) = self.guest.folder() else { return };
        // Whole or not at all: the guest may read it at any moment.
        let tmp = dir.join("slot.json.tmp");
        let res = std::fs::create_dir_all(&dir).and_then(|_| std::fs::write(&tmp, &text)).and_then(|_| std::fs::rename(&tmp, dir.join("slot.json")));
        match res {
            Ok(()) => self.written = Some(text),
            Err(e) => log::debug(&format!("taskbar: slot in {} not written: {e}", self.guest.folder)),
        }
    }

    /// The guest's bar goes back to its own place.
    pub fn clear(&mut self) {
        if self.written.take().is_some()
            && let Some(dir) = self.guest.folder()
        {
            let _ = std::fs::remove_file(dir.join("slot.json"));
        }
    }
}

impl Drop for Link {
    fn drop(&mut self) {
        self.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_request_is_read_from_thehubs_file() {
        assert_eq!(parse_request(r#"{"pid":42,"width":48}"#), Some(Request { pid: 42, width: 48.0, at: None }));
        assert_eq!(parse_request(r#"{"pid":42,"width":48,"at":[-1200,1060]}"#).and_then(|r| r.at), Some((-1200, 1060)));
        assert_eq!(parse_request(r#"{"pid":42,"width":400.5,"later":true}"#).map(|r| r.width), Some(400.5));
        assert_eq!(parse_request(r#"{"pid":42}"#), None);
        assert_eq!(parse_request("half a fi"), None);
    }

    #[test]
    fn only_a_running_thehub_gets_room_and_never_too_much() {
        let room = |width, alive: bool| room_for(Some(Request { pid: 7, width, at: None }), 640.0, |_| alive).width;
        assert_eq!(room(48.0, true), 48.0);
        assert_eq!(room(48.0, false), 0.0, "it crashed");
        assert_eq!(room(0.0, true), 0.0, "not in its mini layout");
        assert_eq!(room(-5.0, true), 0.0);
        assert_eq!(room(5000.0, true), 640.0);
        assert_eq!(room_for(None, 640.0, |_| true), Room::default());
    }

    #[test]
    fn a_guest_with_one_bar_gets_room_only_on_its_screen() {
        let left = RectI { left: 0, top: 0, right: 1920, bottom: 1080 };
        let right = RectI { left: 1920, top: 0, right: 3840, bottom: 1080 };
        let one = Room { width: 500.0, at: Some((2000, 1060)) };
        assert_eq!((one.on(left), one.on(right)), (0.0, 500.0));
        let every = Room { width: 48.0, at: None };
        assert_eq!((every.on(left), every.on(right)), (48.0, 48.0));
    }

    #[test]
    fn the_slots_say_where_and_whether_the_dock_is_out() {
        let r = RectI { left: 1500, top: 1020, right: 1572, bottom: 1080 };
        assert_eq!(slots_text(9, &[(r, true)]), r#"{"pid":9,"slots":[{"left":1500,"top":1020,"right":1572,"bottom":1080,"shown":true}]}"#);
        assert_eq!(slots_text(9, &[]), r#"{"pid":9,"slots":[]}"#);
    }
}
