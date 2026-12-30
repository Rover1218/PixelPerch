//! Native Windows Window Snapping adapted from Switchblade (`src/windows/window_frames.blood`).
//! Computes target rects from the active monitor's work area (`crate::monitors::work_area`)
//! and moves the foreground window via `SetWindowPos`.

use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::Graphics::Gdi::{MONITOR_DEFAULTTONEAREST, MONITORINFO, GetMonitorInfoW, MonitorFromWindow};
use windows::Win32::UI::WindowsAndMessaging::{
    GetForegroundWindow, SW_RESTORE, SWP_NOACTIVATE, SWP_NOZORDER, SetWindowPos, ShowWindow,
};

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

/// Applies `kind` to the current foreground window (skipping `exclude_hwnd` such as PixelPerch's own overlay).
pub fn snap_foreground(kind: SnapKind, exclude_hwnd: HWND) -> bool {
    unsafe {
        let hwnd = GetForegroundWindow();
        if hwnd.0.is_null() || hwnd == exclude_hwnd {
            return false;
        }
        let mon = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
        let mut mi = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
        if !GetMonitorInfoW(mon, &mut mi).as_bool() {
            return false;
        }
        let r: RECT = mi.rcWork;
        let work = RectI { left: r.left, top: r.top, right: r.right, bottom: r.bottom };
        let dst = target_rect(work, kind);
        let _ = ShowWindow(hwnd, SW_RESTORE);
        SetWindowPos(hwnd, None, dst.left, dst.top, dst.width(), dst.height(), SWP_NOZORDER | SWP_NOACTIVATE).is_ok()
    }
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
}
