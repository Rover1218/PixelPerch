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

use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use windows::Win32::Foundation::{CloseHandle, STILL_ACTIVE};
use windows::Win32::System::Threading::{GetExitCodeProcess, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION};

use crate::layout::RectI;
use crate::log;

/// The registered window message theHUB posts to every `PixelPerchBar`
/// window after it changed `hub.json`.
pub const MESSAGE: windows::core::PCWSTR = windows::core::w!("PixelPerch.theHUB");

/// The most room theHUB's bar may take (DIP): an unreadable or wild value
/// never pushes the apps off the dock.
pub const MOST: f32 = 640.0;

/// What theHUB asks for.
#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
pub struct Request {
    /// theHUB's process, so a crashed one keeps no room.
    pub pid: u32,
    /// Room along the dock (DIP); 0 when it isn't in its mini layout.
    pub width: f32,
}

/// Where theHUB's bar goes on one dock (physical px).
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
struct Slot {
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
    /// The dock is out; when it is tucked away or gone, theHUB's bar hides.
    shown: bool,
}

#[derive(Serialize)]
struct Slots {
    /// Our process, so theHUB doesn't follow a dock that crashed.
    pid: u32,
    slots: Vec<Slot>,
}

fn folder() -> Option<PathBuf> {
    Some(PathBuf::from(std::env::var_os("LOCALAPPDATA")?).join("PixelPerch-theHUB"))
}

/// A request from `hub.json`'s text; `None` when it can't be read.
pub fn parse_request(text: &str) -> Option<Request> {
    let r: Request = serde_json::from_str(text).ok()?;
    r.width.is_finite().then_some(r)
}

/// The room to keep (DIP) for a request whose process is (or isn't) alive.
pub fn room_for(request: Option<Request>, alive: impl Fn(u32) -> bool) -> f32 {
    match request {
        Some(r) if r.width > 0.0 && alive(r.pid) => r.width.min(MOST),
        _ => 0.0,
    }
}

/// The room theHUB wants now (DIP); 0 when it doesn't run, isn't in its
/// mini layout, or never said anything.
pub fn wanted() -> f32 {
    let request = folder().and_then(|f| std::fs::read_to_string(f.join("hub.json")).ok()).and_then(|t| parse_request(&t));
    room_for(request, alive)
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

/// The room the docks keep, and what they last told theHUB.
#[derive(Default)]
pub struct Link {
    /// The room kept on each dock (DIP); 0 for none.
    pub width: f32,
    /// `slot.json` as last written; `None` while there is none of ours.
    written: Option<String>,
}

impl Link {
    /// Tells theHUB where its bar goes; writes only when that changed.
    pub fn publish(&mut self, rooms: &[(RectI, bool)]) {
        if rooms.is_empty() {
            return self.clear();
        }
        let text = slots_text(std::process::id(), rooms);
        if self.written.as_deref() == Some(text.as_str()) {
            return;
        }
        let Some(dir) = folder() else { return };
        // Whole or not at all: theHUB may read it at any moment.
        let tmp = dir.join("slot.json.tmp");
        let res = std::fs::create_dir_all(&dir).and_then(|_| std::fs::write(&tmp, &text)).and_then(|_| std::fs::rename(&tmp, dir.join("slot.json")));
        match res {
            Ok(()) => self.written = Some(text),
            Err(e) => log::debug(&format!("taskbar: theHUB's slot not written: {e}")),
        }
    }

    /// theHUB's bar goes back to its own place.
    pub fn clear(&mut self) {
        if self.written.take().is_some()
            && let Some(dir) = folder()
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
        assert_eq!(parse_request(r#"{"pid":42,"width":48}"#), Some(Request { pid: 42, width: 48.0 }));
        assert_eq!(parse_request(r#"{"pid":42,"width":400.5,"later":true}"#).map(|r| r.width), Some(400.5));
        assert_eq!(parse_request(r#"{"pid":42}"#), None);
        assert_eq!(parse_request("half a fi"), None);
    }

    #[test]
    fn only_a_running_thehub_gets_room_and_never_too_much() {
        let r = |width| Some(Request { pid: 7, width });
        assert_eq!(room_for(r(48.0), |_| true), 48.0);
        assert_eq!(room_for(r(48.0), |_| false), 0.0, "it crashed");
        assert_eq!(room_for(r(0.0), |_| true), 0.0, "not in its mini layout");
        assert_eq!(room_for(r(-5.0), |_| true), 0.0);
        assert_eq!(room_for(r(5000.0), |_| true), MOST);
        assert_eq!(room_for(None, |_| true), 0.0);
    }

    #[test]
    fn the_slots_say_where_and_whether_the_dock_is_out() {
        let r = RectI { left: 1500, top: 1020, right: 1572, bottom: 1080 };
        assert_eq!(slots_text(9, &[(r, true)]), r#"{"pid":9,"slots":[{"left":1500,"top":1020,"right":1572,"bottom":1080,"shown":true}]}"#);
        assert_eq!(slots_text(9, &[]), r#"{"pid":9,"slots":[]}"#);
    }
}
