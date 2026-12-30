//! Native Windows Window Snapping adapted from Switchblade (`src/windows/window_frames.blood`).
//! Finds the topmost real application window in Z-order (skipping PixelPerch's own process,
//! cloaked/tool/desktop windows) and moves it to the target rect on its monitor's work area.

use windows::Win32::Foundation::{HWND, LPARAM, RECT};
use windows::Win32::Graphics::Dwm::{DWMWA_CLOAKED, DWMWA_EXTENDED_FRAME_BOUNDS, DwmGetWindowAttribute};
use windows::Win32::Graphics::Gdi::{GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow};
use windows::Win32::System::Threading::GetCurrentProcessId;
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GWL_EXSTYLE, GetClassNameW, GetWindowLongPtrW, GetWindowRect, GetWindowThreadProcessId,
    IsIconic, IsWindowVisible, SW_RESTORE, SWP_ASYNCWINDOWPOS, SWP_NOZORDER, SWP_SHOWWINDOW, SetForegroundWindow,
    SetWindowPos, ShowWindowAsync, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
};
use windows::core::BOOL;

use crate::layout::RectI;
use crate::search::score;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SnapKind {
    LeftHalf,
    RightHalf,
    TopHalf,
    BottomHalf,
    Center,
    Maximize,
    TopLeft,
    TopRight,
    BottomLeft,
    BottomRight,
}

pub struct SnapSpec {
    pub kind: SnapKind,
    pub id: &'static str,
    pub title: &'static str,
    pub keywords: &'static [&'static str],
}

pub const SNAPS: &[SnapSpec] = &[
    SnapSpec { kind: SnapKind::LeftHalf, id: "left", title: "Snap Window Left", keywords: &["snap", "left", "half", "tile", "window"] },
    SnapSpec { kind: SnapKind::RightHalf, id: "right", title: "Snap Window Right", keywords: &["snap", "right", "half", "tile", "window"] },
    SnapSpec { kind: SnapKind::TopHalf, id: "top", title: "Snap Window Top", keywords: &["snap", "top", "half", "tile", "window"] },
    SnapSpec { kind: SnapKind::BottomHalf, id: "bottom", title: "Snap Window Bottom", keywords: &["snap", "bottom", "half", "tile", "window"] },
    SnapSpec { kind: SnapKind::Center, id: "center", title: "Center Window", keywords: &["snap", "center", "middle", "window"] },
    SnapSpec { kind: SnapKind::Maximize, id: "max", title: "Maximize Window", keywords: &["snap", "maximize", "full", "window"] },
    SnapSpec { kind: SnapKind::TopLeft, id: "top-left", title: "Snap Window Top-Left", keywords: &["snap", "quarter", "top", "left"] },
    SnapSpec { kind: SnapKind::TopRight, id: "top-right", title: "Snap Window Top-Right", keywords: &["snap", "quarter", "top", "right"] },
    SnapSpec { kind: SnapKind::BottomLeft, id: "bottom-left", title: "Snap Window Bottom-Left", keywords: &["snap", "quarter", "bottom", "left"] },
    SnapSpec { kind: SnapKind::BottomRight, id: "bottom-right", title: "Snap Window Bottom-Right", keywords: &["snap", "quarter", "bottom", "right"] },
];

/// Pure geometry calculation for snapping inside a monitor work area.
pub fn target_rect(work: RectI, kind: SnapKind) -> RectI {
    let w = work.width();
    let h = work.height();
    let half_w = w / 2;
    let half_h = h / 2;
    match kind {
        SnapKind::LeftHalf => RectI { left: work.left, top: work.top, right: work.left + half_w, bottom: work.bottom },
        SnapKind::RightHalf => RectI { left: work.left + half_w, top: work.top, right: work.right, bottom: work.bottom },
        SnapKind::TopHalf => RectI { left: work.left, top: work.top, right: work.right, bottom: work.top + half_h },
        SnapKind::BottomHalf => RectI { left: work.left, top: work.top + half_h, right: work.right, bottom: work.bottom },
        SnapKind::Maximize => work,
        SnapKind::Center => {
            let cw = (w * 3) / 4;
            let ch = (h * 4) / 5;
            let x = work.left + (w - cw) / 2;
            let y = work.top + (h - ch) / 2;
            RectI { left: x, top: y, right: x + cw, bottom: y + ch }
        }
        SnapKind::TopLeft => RectI { left: work.left, top: work.top, right: work.left + half_w, bottom: work.top + half_h },
        SnapKind::TopRight => RectI { left: work.left + half_w, top: work.top, right: work.right, bottom: work.top + half_h },
        SnapKind::BottomLeft => RectI { left: work.left, top: work.top + half_h, right: work.left + half_w, bottom: work.bottom },
        SnapKind::BottomRight => RectI { left: work.left + half_w, top: work.top + half_h, right: work.right, bottom: work.bottom },
    }
}

/// Finds the topmost visible, non-cloaked application window in Z-order that does
/// NOT belong to PixelPerch's own process (since PixelPerch's Search holds focus when Enter is pressed).
pub fn find_target_window(exclude_hwnd: HWND) -> Option<HWND> {
    struct FindCtx {
        own_pid: u32,
        exclude: HWND,
        found: Option<HWND>,
    }

    unsafe extern "system" fn callback(hwnd: HWND, lparam: LPARAM) -> BOOL {
        let ctx = unsafe { &mut *(lparam.0 as *mut FindCtx) };
        if hwnd == ctx.exclude || !unsafe { IsWindowVisible(hwnd).as_bool() } || unsafe { IsIconic(hwnd).as_bool() } {
            return BOOL(1);
        }
        let mut pid = 0u32;
        unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
        if pid == 0 || pid == ctx.own_pid {
            return BOOL(1);
        }
        let ex = unsafe { GetWindowLongPtrW(hwnd, GWL_EXSTYLE) } as u32;
        if (ex & WS_EX_TOOLWINDOW.0) != 0 || (ex & WS_EX_NOACTIVATE.0) != 0 {
            return BOOL(1);
        }
        let mut cloaked = 0u32;
        if unsafe { DwmGetWindowAttribute(hwnd, DWMWA_CLOAKED, (&raw mut cloaked).cast(), size_of::<u32>() as u32) }.is_ok() && cloaked != 0 {
            return BOOL(1);
        }
        let mut rect = RECT::default();
        if unsafe { GetWindowRect(hwnd, &mut rect) }.is_err() || (rect.right - rect.left) < 50 || (rect.bottom - rect.top) < 50 {
            return BOOL(1);
        }
        let mut cls = [0u16; 64];
        let n = unsafe { GetClassNameW(hwnd, &mut cls) } as usize;
        let class_name = String::from_utf16_lossy(&cls[..n]);
        if matches!(class_name.as_str(), "Progman" | "WorkerW" | "Shell_TrayWnd" | "Shell_SecondaryTrayWnd" | "Windows.UI.Core.CoreWindow") {
            return BOOL(1);
        }
        ctx.found = Some(hwnd);
        BOOL(0) // Stop at the topmost real app window in Z-order
    }

    let mut ctx = FindCtx {
        own_pid: unsafe { GetCurrentProcessId() },
        exclude: exclude_hwnd,
        found: None,
    };
    unsafe {
        let _ = EnumWindows(Some(callback), LPARAM((&raw mut ctx) as isize));
    }
    ctx.found
}

/// Compensates Windows 11 invisible DWM shadow borders (`GetWindowRect - DWMWA_EXTENDED_FRAME_BOUNDS`)
/// so the visible window frame aligns flush with `dst` without a 7px visual gap.
fn compensate_dwm_frame(hwnd: HWND, dst: RectI) -> RectI {
    unsafe {
        let mut outer = RECT::default();
        let mut visible = RECT::default();
        if GetWindowRect(hwnd, &mut outer).is_ok()
            && DwmGetWindowAttribute(hwnd, DWMWA_EXTENDED_FRAME_BOUNDS, (&raw mut visible).cast(), size_of::<RECT>() as u32).is_ok()
        {
            let pad_l = visible.left - outer.left;
            let pad_t = visible.top - outer.top;
            let pad_r = outer.right - visible.right;
            let pad_b = outer.bottom - visible.bottom;
            // Only apply sane DWM shadow margins (0..=24 px)
            if (0..=24).contains(&pad_l) && (0..=24).contains(&pad_t) && (0..=24).contains(&pad_r) && (0..=24).contains(&pad_b) {
                return RectI {
                    left: dst.left - pad_l,
                    top: dst.top - pad_t,
                    right: dst.right + pad_r,
                    bottom: dst.bottom + pad_b,
                };
            }
        }
    }
    dst
}

/// Applies `kind` to a specific `hwnd` on its monitor's work area.
pub fn snap_window(hwnd: HWND, kind: SnapKind) -> bool {
    unsafe {
        let mon = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
        let mut mi = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
        if !GetMonitorInfoW(mon, &mut mi).as_bool() {
            return false;
        }
        let r: RECT = mi.rcWork;
        let work = RectI { left: r.left, top: r.top, right: r.right, bottom: r.bottom };
        let dst = target_rect(work, kind);
        // Use async Win32 calls so a hung target window never freezes PixelPerch's UI thread.
        let _ = ShowWindowAsync(hwnd, SW_RESTORE);
        let adjusted = compensate_dwm_frame(hwnd, dst);
        let ok = SetWindowPos(
            hwnd,
            None,
            adjusted.left,
            adjusted.top,
            adjusted.width(),
            adjusted.height(),
            SWP_NOZORDER | SWP_SHOWWINDOW | SWP_ASYNCWINDOWPOS,
        )
        .is_ok();
        if ok {
            let _ = SetForegroundWindow(hwnd);
        }
        ok
    }
}

/// Applies `kind` to the topmost non-PixelPerch application window in Z-order.
pub fn snap_foreground(kind: SnapKind, exclude_hwnd: HWND) -> bool {
    let Some(hwnd) = find_target_window(exclude_hwnd) else {
        return false;
    };
    snap_window(hwnd, kind)
}

/// Matches window-snapping commands from Search (triggers on `snap ...` or exact title).
pub fn search(query: &str) -> Vec<(u32, &'static SnapSpec)> {
    let q = query.trim();
    if q.is_empty() {
        return Vec::new();
    }
    let low = q.to_ascii_lowercase();
    let is_snap_prefix = low == "snap" || low.starts_with("snap ");
    let needle = low.strip_prefix("snap ").unwrap_or(&low).trim();
    let mut out = Vec::new();
    for spec in SNAPS {
        if is_snap_prefix && needle.is_empty() {
            out.push((5, spec));
            continue;
        }
        if is_snap_prefix && spec.id.starts_with(needle) {
            out.push((2, spec));
            continue;
        }
        if let Some(s) = score(spec.title, q) {
            out.push((s + 4, spec));
        }
    }
    out.sort_by_key(|(s, _)| *s);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn computes_exact_half_quarter_and_center_rects() {
        let work = RectI { left: 0, top: 40, right: 1920, bottom: 1080 };
        assert_eq!(target_rect(work, SnapKind::LeftHalf), RectI { left: 0, top: 40, right: 960, bottom: 1080 });
        assert_eq!(target_rect(work, SnapKind::RightHalf), RectI { left: 960, top: 40, right: 1920, bottom: 1080 });
        assert_eq!(target_rect(work, SnapKind::BottomRight), RectI { left: 960, top: 560, right: 1920, bottom: 1080 });
        let c = target_rect(work, SnapKind::Center);
        assert_eq!(c.width(), 1440);
        assert_eq!(c.height(), 832);
    }

    #[test]
    fn snap_prefix_finds_expected_command() {
        let hits = search("snap left");
        assert!(!hits.is_empty());
        assert_eq!(hits[0].1.kind, SnapKind::LeftHalf);
    }

    #[test]
    fn finds_a_real_non_self_window_on_desktop() {
        // On a live Windows desktop with at least one open window, find_target_window must
        // never return a window owned by the test process itself.
        if let Some(hwnd) = find_target_window(HWND::default()) {
            let mut pid = 0u32;
            unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
            assert_ne!(pid, unsafe { GetCurrentProcessId() });
        }
    }

    #[test]
    fn live_win32_oracle_snaps_real_window_to_monitor_work_area() {
        use windows::Win32::UI::WindowsAndMessaging::{CreateWindowExW, DestroyWindow, WS_OVERLAPPEDWINDOW, WS_VISIBLE};
        use windows::core::w;
        unsafe {
            let hwnd = CreateWindowExW(
                Default::default(),
                w!("STATIC"),
                w!("PixelPerchSnapOracle"),
                WS_OVERLAPPEDWINDOW | WS_VISIBLE,
                100,
                100,
                400,
                300,
                None,
                None,
                None,
                None,
            )
            .expect("create disposable oracle window");

            let mon = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
            let mut mi = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
            assert!(GetMonitorInfoW(mon, &mut mi).as_bool());
            let work = RectI { left: mi.rcWork.left, top: mi.rcWork.top, right: mi.rcWork.right, bottom: mi.rcWork.bottom };
            let expected = target_rect(work, SnapKind::LeftHalf);

            assert!(snap_window(hwnd, SnapKind::LeftHalf), "snap_window must succeed");
            // Pump pending async window-pos messages on this test thread before reading oracle rect.
            std::thread::sleep(std::time::Duration::from_millis(25));
            let mut msg = windows::Win32::UI::WindowsAndMessaging::MSG::default();
            while windows::Win32::UI::WindowsAndMessaging::PeekMessageW(
                &mut msg,
                Some(hwnd),
                0,
                0,
                windows::Win32::UI::WindowsAndMessaging::PM_REMOVE,
            )
            .as_bool()
            {
                let _ = windows::Win32::UI::WindowsAndMessaging::DispatchMessageW(&msg);
            }

            // Independent Win32 oracle: read actual post-condition rect from OS
            let mut actual = RECT::default();
            let got_dwm = DwmGetWindowAttribute(hwnd, DWMWA_EXTENDED_FRAME_BOUNDS, (&raw mut actual).cast(), size_of::<RECT>() as u32).is_ok();
            if !got_dwm {
                GetWindowRect(hwnd, &mut actual).unwrap();
            }
            let _ = DestroyWindow(hwnd);

            let tol = 20; // Allow minor Win11 DPI/theme border rounding
            assert!((actual.left - expected.left).abs() <= tol, "left: {} vs {}", actual.left, expected.left);
            assert!((actual.top - expected.top).abs() <= tol, "top: {} vs {}", actual.top, expected.top);
            assert!((actual.right - expected.right).abs() <= tol, "right: {} vs {}", actual.right, expected.right);
            assert!((actual.bottom - expected.bottom).abs() <= tol, "bottom: {} vs {}", actual.bottom, expected.bottom);
        }
    }
}
