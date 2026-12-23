//! AltSnap-style window moving and resizing: hold Alt and drag anywhere
//! inside a window with the left button to move it, or the right button to
//! resize it from the nearest edges or corner.
//!
//! Runs a low-level mouse hook (`WH_MOUSE_LL`) on its own thread so a busy
//! UI thread can never stall the cursor or cause Windows to drop the hook.
//! Uses no DLL injection, never touches keyboard events (so `Alt+Space`
//! search and typing stay untouched), ignores `AltGr` (`Ctrl+Alt`), skips
//! shell/desktop/fullscreen/own windows, and moves windows asynchronously
//! (`SWP_ASYNCWINDOWPOS`) so a hung app cannot freeze the hook.

use std::cell::RefCell;
use std::sync::mpsc::Sender;
use std::thread::JoinHandle;

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::SystemInformation::GetTickCount64;
use windows::Win32::System::Threading::{GetCurrentProcessId, GetCurrentThreadId};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, VK_CONTROL, VK_LCONTROL, VK_LMENU, VK_LSHIFT, VK_LWIN, VK_MENU, VK_RCONTROL, VK_RMENU, VK_RSHIFT, VK_RWIN, VK_SHIFT,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, GA_ROOT, GWL_STYLE, GetAncestor, GetMessageW, GetWindowLongW, GetWindowPlacement, GetWindowRect, GetWindowThreadProcessId,
    HC_ACTION, IsWindow, IsWindowVisible, IsZoomed, MSG, MSLLHOOKSTRUCT, PM_NOREMOVE, PeekMessageW, PostThreadMessageW, SW_RESTORE,
    SWP_ASYNCWINDOWPOS, SWP_NOACTIVATE, SWP_NOZORDER, SetWindowPos, SetWindowsHookExW, ShowWindowAsync, UnhookWindowsHookEx, WH_MOUSE_LL,
    WINDOWPLACEMENT, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE, WM_QUIT, WM_RBUTTONDOWN, WM_RBUTTONUP, WS_CAPTION, WS_THICKFRAME,
};

use crate::layout::RectI;
use crate::monitors::{is_desktop, is_fullscreen};
use crate::taskbar::winwatch::class_of;

/// Smallest size (physical px) a resized window is clamped to.
const MIN_W: i32 = 120;
const MIN_H: i32 = 80;
/// Pointer travel (physical px) before restoring a maximized window on drag.
const RESTORE_THRESHOLD_PX: i32 = 6;
/// Rate-limit window moves during dragging (~120 Hz) so high-polling mice
/// never flood slower apps; the final position is always applied on release.
const UPDATE_EVERY_MS: u64 = 8;

/// Shell and menu window classes that must never be dragged or resized.
const IGNORED_CLASSES: [&str; 9] = [
    "Progman",
    "WorkerW",
    "Shell_TrayWnd",
    "Shell_SecondaryTrayWnd",
    "Windows.UI.Core.CoreWindow",
    "MultitaskingViewFrame",
    "ForegroundStaging",
    "NotifyIconOverflowWindow",
    "#32768",
];

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum DragMode {
    Move,
    Resize(ResizeEdges),
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct ResizeEdges {
    left: bool,
    right: bool,
    top: bool,
    bottom: bool,
}

#[derive(Clone, Copy, Debug)]
struct ActiveDrag {
    hwnd: isize,
    mode: DragMode,
    start_pt: (i32, i32),
    start_rect: RectI,
    /// When dragging a maximized window, it restores once moved past threshold.
    maximized: bool,
    last_apply_ms: u64,
    last_rect: RectI,
}

thread_local! {
    static DRAG: RefCell<Option<ActiveDrag>> = const { RefCell::new(None) };
}

/// The active Alt+Drag hook and its thread; dropping it unhooks and stops both.
pub struct AltDrag {
    thread_id: u32,
    handle: Option<JoinHandle<()>>,
}

impl AltDrag {
    pub fn start() -> Result<AltDrag, String> {
        let (tx, rx) = std::sync::mpsc::channel();
        let handle = std::thread::Builder::new()
            .name("alt-drag".into())
            .spawn(move || run(&tx))
            .map_err(|e| format!("alt-drag: {e}"))?;
        match rx.recv() {
            Ok(Ok(thread_id)) => Ok(AltDrag { thread_id, handle: Some(handle) }),
            Ok(Err(e)) => Err(format!("alt-drag: {e}")),
            Err(_) => Err("alt-drag ended early".into()),
        }
    }
}

impl Drop for AltDrag {
    fn drop(&mut self) {
        unsafe {
            let _ = PostThreadMessageW(self.thread_id, WM_QUIT, WPARAM(0), LPARAM(0));
        }
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

fn run(ready: &Sender<windows::core::Result<u32>>) {
    let mut msg = MSG::default();
    let id = unsafe {
        // Give the thread its message queue before anyone posts WM_QUIT to it.
        let _ = PeekMessageW(&mut msg, None, 0, 0, PM_NOREMOVE);
        GetCurrentThreadId()
    };
    let hook = unsafe { GetModuleHandleW(None).and_then(|m| SetWindowsHookExW(WH_MOUSE_LL, Some(mouse_proc), Some(m.into()), 0)) };
    let hook = match hook {
        Ok(h) => h,
        Err(e) => {
            let _ = ready.send(Err(e));
            return;
        }
    };
    let _ = ready.send(Ok(id));
    while unsafe { GetMessageW(&mut msg, None, 0, 0) }.0 > 0 {}
    DRAG.with(|d| *d.borrow_mut() = None);
    unsafe {
        let _ = UnhookWindowsHookEx(hook);
    }
}

/// Whether a window class belongs to the desktop, taskbar, shell UI, or menus.
fn is_ignored_class(class: &str) -> bool {
    is_desktop(class) || IGNORED_CLASSES.contains(&class)
}

/// Chooses which edges to resize based on where inside `rect` the click landed.
/// Uses a 3×3 grid, falling back to the nearest corner inside the center cell
/// so right-dragging anywhere inside a window always works predictably.
fn edges_for_point(rect: RectI, px: i32, py: i32) -> ResizeEdges {
    let w = (rect.right - rect.left).max(1);
    let h = (rect.bottom - rect.top).max(1);
    let rx = (px - rect.left).clamp(0, w);
    let ry = (py - rect.top).clamp(0, h);
    let mut left = rx < w / 3;
    let mut right = rx > w * 2 / 3;
    let mut top = ry < h / 3;
    let mut bottom = ry > h * 2 / 3;
    if !left && !right && !top && !bottom {
        if rx * 2 < w {
            left = true;
        } else {
            right = true;
        }
        if ry * 2 < h {
            top = true;
        } else {
            bottom = true;
        }
    }
    ResizeEdges { left, right, top, bottom }
}

/// Computes the new window rectangle from the initial state and pointer delta.
fn compute_rect(mode: DragMode, start: RectI, dx: i32, dy: i32) -> RectI {
    match mode {
        DragMode::Move => RectI {
            left: start.left + dx,
            top: start.top + dy,
            right: start.right + dx,
            bottom: start.bottom + dy,
        },
        DragMode::Resize(e) => {
            let mut r = start;
            if e.left {
                r.left = (start.left + dx).min(start.right - MIN_W);
            } else if e.right {
                r.right = (start.right + dx).max(start.left + MIN_W);
            }
            if e.top {
                r.top = (start.top + dy).min(start.bottom - MIN_H);
            } else if e.bottom {
                r.bottom = (start.bottom + dy).max(start.top + MIN_H);
            }
            r
        }
    }
}

/// Positions a restored window of size `(normal_w, normal_h)` so `pt` stays at
/// the same relative point inside it as on `maximized_rect`.
fn restore_rect_for_drag(maximized_rect: RectI, normal_rect: RectI, pt: (i32, i32)) -> RectI {
    let mw = (maximized_rect.right - maximized_rect.left).max(1) as f64;
    let mh = (maximized_rect.bottom - maximized_rect.top).max(1) as f64;
    let nw = (normal_rect.right - normal_rect.left).max(MIN_W);
    let nh = (normal_rect.bottom - normal_rect.top).max(MIN_H);
    let fx = ((pt.0 - maximized_rect.left) as f64 / mw).clamp(0.0, 1.0);
    let fy = ((pt.1 - maximized_rect.top) as f64 / mh).clamp(0.0, 1.0);
    let left = pt.0 - (nw as f64 * fx).round() as i32;
    let top = pt.1 - (nh as f64 * fy).round() as i32;
    RectI { left, top, right: left + nw, bottom: top + nh }
}

/// True only when Alt is held and Ctrl, Shift, and Win are all released.
/// This prevents conflicts with `AltGr` (`Ctrl+Alt` on Turkish/EU layouts),
/// `Ctrl+Alt+D`, `Ctrl+Alt+Del`, and editor shortcuts like `Ctrl+Alt+Click`.
fn only_alt_down() -> bool {
    let down = |vk: u16| unsafe { GetAsyncKeyState(i32::from(vk)) < 0 };
    let alt = down(VK_MENU.0) || down(VK_LMENU.0) || down(VK_RMENU.0);
    let ctrl = down(VK_CONTROL.0) || down(VK_LCONTROL.0) || down(VK_RCONTROL.0);
    let shift = down(VK_SHIFT.0) || down(VK_LSHIFT.0) || down(VK_RSHIFT.0);
    let win = down(VK_LWIN.0) || down(VK_RWIN.0);
    alt && !ctrl && !shift && !win
}

fn monitor_rect_of(hwnd: HWND) -> Option<RectI> {
    unsafe {
        let mon = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
        let mut mi = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
        if !GetMonitorInfoW(mon, &mut mi).as_bool() {
            return None;
        }
        let r = mi.rcMonitor;
        Some(RectI { left: r.left, top: r.top, right: r.right, bottom: r.bottom })
    }
}

fn normal_rect_of(hwnd: HWND, fallback: RectI) -> RectI {
    unsafe {
        let mut wp = WINDOWPLACEMENT { length: size_of::<WINDOWPLACEMENT>() as u32, ..Default::default() };
        if GetWindowPlacement(hwnd, &mut wp).is_ok() {
            let r = wp.rcNormalPosition;
            if r.right - r.left >= MIN_W && r.bottom - r.top >= MIN_H {
                return RectI { left: r.left, top: r.top, right: r.right, bottom: r.bottom };
            }
        }
    }
    fallback
}

/// Finds a safe, draggable top-level window under `pt`.
/// Returns `(hwnd, rect, maximized)`.
fn pick_target(pt: POINT, resize: bool) -> Option<(HWND, RectI, bool)> {
    unsafe {
        let hit = windows::Win32::UI::WindowsAndMessaging::WindowFromPoint(pt);
        if hit.0.is_null() {
            return None;
        }
        let hwnd = GetAncestor(hit, GA_ROOT);
        if hwnd.0.is_null() || !IsWindow(Some(hwnd)).as_bool() || !IsWindowVisible(hwnd).as_bool() {
            return None;
        }
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        if pid == 0 || pid == GetCurrentProcessId() {
            return None;
        }
        let class = class_of(hwnd);
        if is_ignored_class(&class) {
            return None;
        }
        let style = GetWindowLongW(hwnd, GWL_STYLE) as u32;
        let maximized = IsZoomed(hwnd).as_bool();
        if resize && (maximized || style & WS_THICKFRAME.0 == 0) {
            return None;
        }
        let mut r = RECT::default();
        if GetWindowRect(hwnd, &mut r).is_err() {
            return None;
        }
        let rect = RectI { left: r.left, top: r.top, right: r.right, bottom: r.bottom };
        // Leave borderless fullscreen games and videos untouched.
        if let Some(screen) = monitor_rect_of(hwnd)
            && is_fullscreen(rect, screen, &class)
            && style & WS_CAPTION.0 == 0
        {
            return None;
        }
        Some((hwnd, rect, maximized))
    }
}

fn apply_rect(hwnd: isize, r: RectI) {
    let h = HWND(hwnd as *mut _);
    unsafe {
        if IsWindow(Some(h)).as_bool() {
            let _ = SetWindowPos(
                h,
                None,
                r.left,
                r.top,
                (r.right - r.left).max(1),
                (r.bottom - r.top).max(1),
                SWP_NOZORDER | SWP_NOACTIVATE | SWP_ASYNCWINDOWPOS,
            );
        }
    }
}

unsafe extern "system" fn mouse_proc(code: i32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 && lp.0 != 0 {
        // SAFETY: Windows passes a valid MSLLHOOKSTRUCT pointer for HC_ACTION.
        let info = unsafe { &*(lp.0 as *const MSLLHOOKSTRUCT) };
        let msg = wp.0 as u32;
        match msg {
            WM_LBUTTONDOWN | WM_RBUTTONDOWN => {
                // Any fresh click clears a stale drag state before checking again.
                DRAG.with(|d| *d.borrow_mut() = None);
                if only_alt_down() {
                    let resize = msg == WM_RBUTTONDOWN;
                    if let Some((hwnd, rect, maximized)) = pick_target(info.pt, resize) {
                        let mode = if resize {
                            DragMode::Resize(edges_for_point(rect, info.pt.x, info.pt.y))
                        } else {
                            DragMode::Move
                        };
                        let now = unsafe { GetTickCount64() };
                        DRAG.with(|d| {
                            *d.borrow_mut() = Some(ActiveDrag {
                                hwnd: hwnd.0 as isize,
                                mode,
                                start_pt: (info.pt.x, info.pt.y),
                                start_rect: rect,
                                maximized,
                                last_apply_ms: now,
                                last_rect: rect,
                            });
                        });
                        return LRESULT(1);
                    }
                }
            }
            WM_MOUSEMOVE => {
                let mut update = None;
                let mut restore = None;
                DRAG.with(|d| {
                    let mut slot = d.borrow_mut();
                    let Some(active) = slot.as_mut() else { return };
                    let h = HWND(active.hwnd as *mut _);
                    if !unsafe { IsWindow(Some(h)).as_bool() } {
                        *slot = None;
                        return;
                    }
                    let dx = info.pt.x - active.start_pt.0;
                    let dy = info.pt.y - active.start_pt.1;
                    if active.maximized {
                        if dx.abs() < RESTORE_THRESHOLD_PX && dy.abs() < RESTORE_THRESHOLD_PX {
                            return;
                        }
                        let normal = normal_rect_of(h, active.start_rect);
                        let restored = restore_rect_for_drag(active.start_rect, normal, (info.pt.x, info.pt.y));
                        active.maximized = false;
                        active.start_pt = (info.pt.x, info.pt.y);
                        active.start_rect = restored;
                        active.last_rect = restored;
                        active.last_apply_ms = unsafe { GetTickCount64() };
                        restore = Some((active.hwnd, restored));
                        return;
                    }
                    let next = compute_rect(active.mode, active.start_rect, dx, dy);
                    let now = unsafe { GetTickCount64() };
                    if next != active.last_rect && now.saturating_sub(active.last_apply_ms) >= UPDATE_EVERY_MS {
                        active.last_rect = next;
                        active.last_apply_ms = now;
                        update = Some((active.hwnd, next));
                    }
                });
                if let Some((hwnd, rect)) = restore {
                    unsafe {
                        let _ = ShowWindowAsync(HWND(hwnd as *mut _), SW_RESTORE);
                    }
                    apply_rect(hwnd, rect);
                } else if let Some((hwnd, rect)) = update {
                    apply_rect(hwnd, rect);
                }
                // Always pass WM_MOUSEMOVE through so the OS cursor keeps moving.
            }
            WM_LBUTTONUP | WM_RBUTTONUP => {
                let finish = DRAG.with(|d| {
                    let mut slot = d.borrow_mut();
                    let matches = match slot.as_ref().map(|a| a.mode) {
                        Some(DragMode::Move) => msg == WM_LBUTTONUP,
                        Some(DragMode::Resize(_)) => msg == WM_RBUTTONUP,
                        None => false,
                    };
                    if matches { slot.take() } else { None }
                });
                if let Some(active) = finish {
                    if !active.maximized {
                        let dx = info.pt.x - active.start_pt.0;
                        let dy = info.pt.y - active.start_pt.1;
                        let next = compute_rect(active.mode, active.start_rect, dx, dy);
                        if next != active.last_rect {
                            apply_rect(active.hwnd, next);
                        }
                    }
                    return LRESULT(1);
                }
            }
            _ => {}
        }
    }
    unsafe { CallNextHookEx(None, code, wp, lp) }
}

#[cfg(test)]
mod tests {
    use super::*;

    const BOX: RectI = RectI { left: 100, top: 100, right: 400, bottom: 300 };

    #[test]
    fn shell_and_menu_windows_are_never_dragged() {
        for c in ["Progman", "WorkerW", "Shell_TrayWnd", "Shell_SecondaryTrayWnd", "#32768"] {
            assert!(is_ignored_class(c), "{c}");
        }
        assert!(!is_ignored_class("CabinetWClass"));
        assert!(!is_ignored_class("Notepad"));
    }

    #[test]
    fn moving_translates_all_four_edges() {
        let moved = compute_rect(DragMode::Move, BOX, 25, -40);
        assert_eq!(moved, RectI { left: 125, top: 60, right: 425, bottom: 260 });
    }

    #[test]
    fn resizing_from_corners_and_edges_clamps_minimum_size() {
        let tl = edges_for_point(BOX, 110, 110);
        assert_eq!((tl.left, tl.right, tl.top, tl.bottom), (true, false, true, false));
        // Pulling top-left far past bottom-right keeps minimum size.
        let clamped = compute_rect(DragMode::Resize(tl), BOX, 500, 500);
        assert_eq!(clamped, RectI { left: 400 - MIN_W, top: 300 - MIN_H, right: 400, bottom: 300 });

        let right_edge = edges_for_point(BOX, 390, 200);
        assert_eq!((right_edge.left, right_edge.right, right_edge.top, right_edge.bottom), (false, true, false, false));
        let wider = compute_rect(DragMode::Resize(right_edge), BOX, 50, 80);
        assert_eq!(wider, RectI { left: 100, top: 100, right: 450, bottom: 300 });
    }

    #[test]
    fn resizing_from_the_center_picks_the_nearest_corner() {
        let e = edges_for_point(BOX, 240, 205);
        assert_eq!((e.left, e.right, e.top, e.bottom), (true, false, false, true));
    }

    #[test]
    fn restoring_a_maximized_window_keeps_the_pointer_at_the_same_ratio() {
        let max = RectI { left: 0, top: 0, right: 1920, bottom: 1080 };
        let norm = RectI { left: 100, top: 100, right: 1060, bottom: 640 }; // 960 x 540
        let restored = restore_rect_for_drag(max, norm, (960, 270));
        assert_eq!(restored, RectI { left: 480, top: 135, right: 1440, bottom: 675 });
    }
}
