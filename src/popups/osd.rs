//! Keeps Windows' own volume and brightness popup away while the notch
//! shows the same thing.
//!
//! Most volume keys never reach Windows (see `volume_keys`), but a headset,
//! a touchpad gesture or the brightness keys still bring up its popup: a
//! small Explorer window near the bottom of the screen. It is hidden as it
//! comes, and only while the notch shows a level itself, so every other use
//! of that window (aeroplane mode, for one) stays.

use std::cell::Cell;
use std::sync::atomic::{AtomicU64, Ordering};

use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::System::SystemInformation::GetTickCount64;
use windows::Win32::UI::Accessibility::{HWINEVENTHOOK, SetWinEventHook, UnhookWinEvent};
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::WindowsAndMessaging::{
    EVENT_OBJECT_SHOW, FindWindowExW, FindWindowW, GetClassNameW, GetWindowRect, GetWindowThreadProcessId, IsWindowVisible, OBJID_WINDOW, SW_HIDE,
    ShowWindowAsync, WINEVENT_OUTOFCONTEXT,
};
use windows::core::{PCWSTR, w};

const CLASS: PCWSTR = w!("XamlExplorerHostIslandWindow");
/// Windows 10 volume/media OSD host window (contains a DirectUIHWND child).
const WIN10_CLASS: PCWSTR = w!("NativeHWNDHost");
const WIN10_CHILD: PCWSTR = w!("DirectUIHWND");
/// Windows' popup is smaller than this (DIP). The same class also carries
/// Alt+Tab and Task View, which are far larger.
const MAX_W: i32 = 420;
const MAX_H: i32 = 130;

/// Until when (ms) the notch shows a level.
static UNTIL: AtomicU64 = AtomicU64::new(0);

thread_local! {
    static HOOK: Cell<Option<HWINEVENTHOOK>> = const { Cell::new(None) };
}

/// Whether a window of that class and size (px) is the popup.
fn is_popup_size(w: i32, h: i32, dpi: u32) -> bool {
    let dip = |v: i32| v * 96 / dpi.max(96) as i32;
    w > 0 && h > 0 && dip(w) <= MAX_W && dip(h) <= MAX_H
}

fn shell_process() -> u32 {
    let mut pid = 0;
    unsafe {
        if let Ok(tray) = FindWindowW(w!("Shell_TrayWnd"), None) {
            GetWindowThreadProcessId(tray, Some(&mut pid));
        }
    }
    pid
}

/// Watches for Windows' popup (again after Explorer restarted).
pub fn watch() {
    stop();
    let pid = shell_process();
    if pid == 0 {
        return;
    }
    let hook = unsafe { SetWinEventHook(EVENT_OBJECT_SHOW, EVENT_OBJECT_SHOW, None, Some(on_show), pid, 0, WINEVENT_OUTOFCONTEXT) };
    HOOK.set((!hook.is_invalid()).then_some(hook));
}

pub fn stop() {
    if let Some(h) = HOOK.take() {
        unsafe {
            let _ = UnhookWinEvent(h);
        }
    }
}

/// Arms the hook to hide Windows' OSD for the next `ms` without enumerating
/// windows (safe to call from a low-level keyboard hook).
pub fn arm(ms: u64) {
    UNTIL.store(unsafe { GetTickCount64() } + ms, Ordering::Relaxed);
}

/// The notch shows a level for the next `ms`: Windows' popup goes.
pub fn keep_away(ms: u64) {
    arm(ms);
    let pid = shell_process();
    let mut at = None;
    // Explorer has a handful of these; the bound only guards against a loop.
    for _ in 0..64 {
        let Ok(h) = (unsafe { FindWindowExW(None, at, CLASS, None) }) else { break };
        hide_if_popup(h, pid, false);
        at = Some(h);
    }
    let mut at10 = None;
    for _ in 0..64 {
        let Ok(h) = (unsafe { FindWindowExW(None, at10, WIN10_CLASS, None) }) else { break };
        hide_if_popup(h, pid, true);
        at10 = Some(h);
    }
}

fn hide_if_popup(h: HWND, pid: u32, win10: bool) {
    let (mut r, mut owner) = (RECT::default(), 0);
    unsafe {
        GetWindowThreadProcessId(h, Some(&mut owner));
        if owner != pid || !IsWindowVisible(h).as_bool() || GetWindowRect(h, &mut r).is_err() {
            return;
        }
        if win10 {
            if FindWindowExW(Some(h), None, WIN10_CHILD, None).is_ok() {
                let _ = ShowWindowAsync(h, SW_HIDE);
            }
        } else if is_popup_size(r.right - r.left, r.bottom - r.top, GetDpiForWindow(h)) {
            let _ = ShowWindowAsync(h, SW_HIDE);
        }
    }
}

unsafe extern "system" fn on_show(_hook: HWINEVENTHOOK, _event: u32, hwnd: HWND, object: i32, child: i32, _thread: u32, _time: u32) {
    if object != OBJID_WINDOW.0 || child != 0 || unsafe { GetTickCount64() } >= UNTIL.load(Ordering::Relaxed) {
        return;
    }
    let mut buf = [0u16; 64];
    let n = unsafe { GetClassNameW(hwnd, &mut buf) } as usize;
    let slice = &buf[..n.min(buf.len())];
    // SAFETY: CLASS and WIN10_CLASS are static string literals.
    if slice == unsafe { CLASS.as_wide() } {
        hide_if_popup(hwnd, shell_process(), false);
    } else if slice == unsafe { WIN10_CLASS.as_wide() } {
        hide_if_popup(hwnd, shell_process(), true);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_small_popup_is_hidden_never_alt_tab() {
        // As measured at 125%.
        assert!(is_popup_size(211, 76, 120));
        assert!(!is_popup_size(1920, 1080, 120));
        assert!(!is_popup_size(0, 0, 120));
        assert!(is_popup_size(800, 240, 192) && !is_popup_size(800, 300, 192));
    }
}
