//! Watches the windows so the island can hide (fullscreen) or go slim
//! (maximized window underneath).
//!
//! Out-of-context WinEvent hooks, delivered on the UI thread:
//! - `EVENT_SYSTEM_FOREGROUND`, system-wide;
//! - windows being minimised or brought back, system-wide: a game left with
//!   Alt+Tab goes a moment after another window has come to the front;
//! - `EVENT_OBJECT_LOCATIONCHANGE`, scoped to the foreground window's
//!   process only (a system-wide one would fire on every mouse move).
//!
//! Each relevant event posts `WM_APP_FOREGROUND`; the app re-evaluates then.

use std::cell::Cell;

use windows::Win32::Foundation::{HWND, LPARAM, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{HMONITOR, MONITOR_DEFAULTTONEAREST, MonitorFromRect, MonitorFromWindow};
use windows::Win32::UI::Accessibility::{HWINEVENTHOOK, SetWinEventHook, UnhookWinEvent};
use windows::Win32::UI::WindowsAndMessaging::{
    EVENT_OBJECT_LOCATIONCHANGE, EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_MINIMIZEEND, EVENT_SYSTEM_MINIMIZESTART, EnumWindows, GWL_EXSTYLE, GWL_STYLE, GetForegroundWindow, GetWindowLongW, GetWindowRect,
    GetWindowThreadProcessId, IsIconic, IsWindowVisible, IsZoomed, OBJID_WINDOW, PostMessageW, WINEVENT_OUTOFCONTEXT,
    WINEVENT_SKIPOWNPROCESS, WS_CAPTION, WS_EX_TOPMOST, WS_THICKFRAME,
};
use windows::core::BOOL;

use crate::events::WM_APP_FOREGROUND;
use crate::layout::RectI;
use crate::monitors::{is_desktop, is_fullscreen};
use crate::taskbar::tasks::counts_as_task;
use crate::taskbar::winwatch::{class_of, facts};

thread_local! {
    static TARGET: Cell<isize> = const { Cell::new(0) };
    static FG_HOOK: Cell<isize> = const { Cell::new(0) };
    static MIN_HOOK: Cell<isize> = const { Cell::new(0) };
    static LOC_HOOK: Cell<isize> = const { Cell::new(0) };
    static LOC_PID: Cell<u32> = const { Cell::new(0) };
}

/// An app's window on the island's screen.
#[derive(Clone, Debug, PartialEq)]
pub struct AppWindow {
    pub rect: RectI,
    pub class: String,
    pub zoomed: bool,
    /// Has a resizable border or a title bar.
    pub framed: bool,
    /// Always on top (picture-in-picture, floating widgets).
    pub topmost: bool,
}

/// (fullscreen, maximized) for a screen showing `windows`, front one first.
/// Only apps count: Start, Windows' key popups, menus and our own windows
/// come and go over a maximised window without uncovering it.
pub fn screen_state(windows: &[AppWindow], screen: RectI) -> (bool, bool) {
    // A maximized window can cover the whole monitor when no taskbar holds
    // any of it; that is "maximized", not "fullscreen". But a browser going
    // fullscreen from maximized can keep the flag: it has no frame and is
    // exactly the screen.
    let fills = |w: &AppWindow| is_fullscreen(w.rect, screen, &w.class) && (!w.zoomed || (!w.framed && w.rect == screen));
    // What is behind the desktop can't be seen.
    let windows = windows.split(|w| is_desktop(&w.class)).next().unwrap_or_default();
    // A small always-on-top window floats over a video without ending it.
    let front = windows.iter().find(|w| !w.topmost || fills(w));
    (front.is_some_and(fills), windows.iter().any(|w| w.zoomed || fills(w)))
}

/// The app windows on the screen at `screen` that can matter to
/// `screen_state`: the front one, every one covering the screen, and the
/// desktop.
pub fn app_windows(screen: RectI) -> Vec<AppWindow> {
    struct Walk {
        monitor: HMONITOR,
        screen: RectI,
        found: Vec<AppWindow>,
    }
    unsafe extern "system" fn each(hwnd: HWND, lp: LPARAM) -> BOOL {
        // SAFETY: lp is the &mut Walk passed below, alive for the call.
        let walk = unsafe { &mut *(lp.0 as *mut Walk) };
        unsafe {
            if !IsWindowVisible(hwnd).as_bool() || IsIconic(hwnd).as_bool() {
                return BOOL(1);
            }
            // The desktop is one window over all screens.
            if MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST) != walk.monitor && !is_desktop(&class_of(hwnd)) {
                return BOOL(1);
            }
            let mut r = RECT::default();
            if GetWindowRect(hwnd, &mut r).is_err() {
                return BOOL(1);
            }
            let rect = RectI { left: r.left, top: r.top, right: r.right, bottom: r.bottom };
            let zoomed = IsZoomed(hwnd).as_bool();
            if walk.found.iter().any(|w| !w.topmost) && !zoomed && !is_fullscreen(rect, walk.screen, "") {
                return BOOL(1);
            }
            let f = facts(hwnd);
            let desktop = is_desktop(&f.class) && is_fullscreen(rect, walk.screen, "");
            if desktop || counts_as_task(&f) {
                let framed = GetWindowLongW(hwnd, GWL_STYLE) as u32 & (WS_THICKFRAME.0 | WS_CAPTION.0) != 0;
                let topmost = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32 & WS_EX_TOPMOST.0 != 0;
                walk.found.push(AppWindow { rect, class: f.class, zoomed, framed, topmost });
            }
        }
        BOOL(1)
    }
    let r = RECT { left: screen.left, top: screen.top, right: screen.right, bottom: screen.bottom };
    let mut walk = Walk { monitor: unsafe { MonitorFromRect(&r, MONITOR_DEFAULTTONEAREST) }, screen, found: Vec::new() };
    unsafe {
        let _ = EnumWindows(Some(each), LPARAM(&mut walk as *mut Walk as isize));
    }
    walk.found
}

fn post() {
    let h = TARGET.with(|t| t.get());
    if h != 0 {
        unsafe {
            let _ = PostMessageW(Some(HWND(h as *mut _)), WM_APP_FOREGROUND, WPARAM(0), LPARAM(0));
        }
    }
}

/// Re-scopes the location hook to the current foreground window's process.
fn rehook_location() {
    unsafe {
        let mut pid = 0u32;
        GetWindowThreadProcessId(GetForegroundWindow(), Some(&mut pid));
        if pid == LOC_PID.with(|p| p.get()) && LOC_HOOK.with(|h| h.get()) != 0 {
            return;
        }
        let old = LOC_HOOK.with(|h| h.replace(0));
        if old != 0 {
            let _ = UnhookWinEvent(HWINEVENTHOOK(old as *mut _));
        }
        LOC_PID.with(|p| p.set(pid));
        if pid == 0 {
            return;
        }
        let h = SetWinEventHook(
            EVENT_OBJECT_LOCATIONCHANGE,
            EVENT_OBJECT_LOCATIONCHANGE,
            None,
            Some(on_event),
            pid,
            0,
            WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS,
        );
        LOC_HOOK.with(|c| c.set(h.0 as isize));
    }
}

unsafe extern "system" fn on_event(
    _hook: HWINEVENTHOOK,
    event: u32,
    hwnd: HWND,
    id_object: i32,
    id_child: i32,
    _thread: u32,
    _time: u32,
) {
    if event == EVENT_SYSTEM_FOREGROUND {
        rehook_location();
        post();
        return;
    }
    if event == EVENT_SYSTEM_MINIMIZESTART || event == EVENT_SYSTEM_MINIMIZEEND {
        post();
        return;
    }
    // Location: only the foreground window itself, not carets/cursors/children.
    if id_object == OBJID_WINDOW.0 && id_child == 0 && hwnd == unsafe { GetForegroundWindow() } {
        post();
    }
}

/// Starts watching; events go to `hwnd` as `WM_APP_FOREGROUND`.
pub fn start(hwnd: HWND) {
    TARGET.with(|t| t.set(hwnd.0 as isize));
    if FG_HOOK.with(|h| h.get()) != 0 {
        return;
    }
    unsafe {
        let h = SetWinEventHook(
            EVENT_SYSTEM_FOREGROUND,
            EVENT_SYSTEM_FOREGROUND,
            None,
            Some(on_event),
            0,
            0,
            WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS,
        );
        FG_HOOK.with(|c| c.set(h.0 as isize));
        let h = SetWinEventHook(EVENT_SYSTEM_MINIMIZESTART, EVENT_SYSTEM_MINIMIZEEND, None, Some(on_event), 0, 0, WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS);
        MIN_HOOK.with(|c| c.set(h.0 as isize));
    }
    rehook_location();
}

/// Stops watching (hide_in_fullscreen and dodge both off, or shutdown).
pub fn stop() {
    for hook in [&FG_HOOK, &MIN_HOOK, &LOC_HOOK] {
        let old = hook.with(|h| h.replace(0));
        if old != 0 {
            unsafe {
                let _ = UnhookWinEvent(HWINEVENTHOOK(old as *mut _));
            }
        }
    }
    LOC_PID.with(|p| p.set(0));
}

#[cfg(test)]
mod tests {
    use super::*;

    const SCREEN: RectI = RectI { left: 0, top: 0, right: 1920, bottom: 1080 };

    fn app(rect: RectI, zoomed: bool) -> AppWindow {
        AppWindow { rect, class: "App".into(), zoomed, framed: true, topmost: false }
    }

    #[test]
    fn a_small_window_in_front_does_not_uncover_a_maximised_one() {
        let max = app(RectI { left: -8, top: -8, right: 1928, bottom: 1088 }, true);
        let small = app(RectI { left: 400, top: 200, right: 900, bottom: 600 }, false);
        assert_eq!(screen_state(&[max.clone()], SCREEN), (false, true));
        assert_eq!(screen_state(&[small.clone(), max], SCREEN), (false, true));
        assert_eq!(screen_state(&[small], SCREEN), (false, false));
        assert_eq!(screen_state(&[], SCREEN), (false, false));
    }

    #[test]
    fn only_the_app_in_front_is_fullscreen() {
        let full = app(SCREEN, false);
        let small = app(RectI { left: 400, top: 200, right: 900, bottom: 600 }, false);
        assert_eq!(screen_state(&[full.clone(), small.clone()], SCREEN), (true, true));
        assert_eq!(screen_state(&[small, full], SCREEN), (false, true));
    }

    #[test]
    fn a_frameless_maximised_window_covering_the_screen_is_fullscreen() {
        let video = AppWindow { framed: false, ..app(SCREEN, true) };
        assert_eq!(screen_state(&[video], SCREEN), (true, true));
    }

    #[test]
    fn a_floating_window_does_not_end_fullscreen() {
        let pip = AppWindow { topmost: true, ..app(RectI { left: 1400, top: 700, right: 1900, bottom: 1000 }, false) };
        assert_eq!(screen_state(&[pip, app(SCREEN, false)], SCREEN), (true, true));
    }

    #[test]
    fn nothing_behind_the_lifted_desktop_counts() {
        // "Show desktop": a game isn't minimised, the desktop comes before it.
        let desktop = AppWindow { class: "Progman".into(), ..app(SCREEN, false) };
        let full = app(SCREEN, false);
        let max = app(SCREEN, true);
        assert_eq!(screen_state(&[desktop.clone(), full.clone(), max.clone()], SCREEN), (false, false));
        assert_eq!(screen_state(&[full, desktop.clone()], SCREEN), (true, true));
        assert_eq!(screen_state(&[max, desktop], SCREEN), (false, true));
    }
}
