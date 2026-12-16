//! Picturing a window before it goes, and finding where its own buttons are.

use windows::Win32::Foundation::{HWND, LPARAM, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_CLOAKED, DWMWA_EXTENDED_FRAME_BOUNDS};
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::WindowsAndMessaging::{
    GA_ROOT, GetAncestor, GetClassNameW, GetWindowRect, HTCLOSE, HTMINBUTTON, IsIconic, IsWindowVisible,
    SMTO_ABORTIFHUNG, SendMessageTimeoutW, WM_NCHITTEST, WindowFromPoint,
};

use super::spots;
use crate::layout::RectI;

/// A window's picture: its place on screen and its pixels.
pub struct Snapshot {
    pub rect: RectI,
    /// Where the sheet lands, when the dock already knows: its app's button.
    pub spot: Option<RectI>,
    /// What the app is, to find its button on Windows' taskbar later.
    pub app: spots::AppKey,
    pub w: usize,
    pub h: usize,
    /// Opaque BGRA, top-down.
    pub px: Vec<u8>,
}

/// Whether `(x, y)` is where a window's own buttons sit: the top-right
/// corner, a title bar tall and a few buttons wide (physical px).
pub fn in_button_zone(rect: RectI, x: i32, y: i32, scale: f32) -> bool {
    let strip = (44.0 * scale).round() as i32;
    let zone = (180.0 * scale).round() as i32;
    y >= rect.top && y < rect.top + strip && x >= rect.right - zone && x < rect.right
}

/// The app window under `(x, y)` when the point is where it draws its own
/// window buttons: many apps do, and then WM_NCHITTEST only says HTCLIENT.
pub fn title_button_at(x: i32, y: i32) -> Option<HWND> {
    unsafe {
        let root = root_at(x, y)?;
        if !is_app_window(root) {
            return None;
        }
        let rect = window_rect(root)?;
        let dpi = GetDpiForWindow(root);
        let scale = if dpi == 0 { 1.0 } else { dpi as f32 / 96.0 };
        in_button_zone(rect, x, y, scale).then_some(root)
    }
}

/// The top-level window under `(x, y)`, if any.
fn root_at(x: i32, y: i32) -> Option<HWND> {
    unsafe {
        let under = WindowFromPoint(POINT { x, y });
        if under.is_invalid() {
            return None;
        }
        let root = GetAncestor(under, GA_ROOT);
        (!root.is_invalid()).then_some(root)
    }
}

/// The top-level app window whose close or minimize button is under
/// `(x, y)`, if any.
pub fn button_target_at(x: i32, y: i32) -> Option<HWND> {
    unsafe {
        let root = root_at(x, y)?;
        if !is_app_window(root) {
            return None;
        }
        // Shift into the window's own hit test, which knows its buttons.
        let mut result: usize = 0;
        let lparam = ((x as i16 as u16 as u32) | ((y as i16 as u16 as u32) << 16)) as i32 as isize;
        let ok = SendMessageTimeoutW(
            root,
            WM_NCHITTEST,
            WPARAM(0),
            LPARAM(lparam),
            SMTO_ABORTIFHUNG,
            45,
            Some(&mut result as *mut usize),
        );
        let hit = result as u32;
        (ok.0 != 0 && (hit == HTCLOSE || hit == HTMINBUTTON)).then_some(root)
    }
}

pub unsafe fn is_app_window(hwnd: HWND) -> bool {
    unsafe {
        if hwnd.is_invalid() || GetAncestor(hwnd, GA_ROOT) != hwnd {
            return false;
        }
        if !IsWindowVisible(hwnd).as_bool() || IsIconic(hwnd).as_bool() {
            return false;
        }
        let mut cloaked = 0u32;
        let _ = DwmGetWindowAttribute(hwnd, DWMWA_CLOAKED, (&raw mut cloaked).cast(), size_of::<u32>() as u32);
        if cloaked != 0 {
            return false;
        }
        let mut name = [0u16; 64];
        let n = GetClassNameW(hwnd, &mut name).max(0) as usize;
        let class = String::from_utf16_lossy(&name[..n]);
        if crate::taskbar::tasks::IGNORED_CLASSES.contains(&class.as_str()) {
            return false;
        }
        !window_rect(hwnd).is_none_or(|r| r.width() < 48 || r.height() < 48)
    }
}

/// The visible rectangle of a window without its invisible resize borders.
unsafe fn window_rect(hwnd: HWND) -> Option<RectI> {
    unsafe {
        let mut r = RECT::default();
        if DwmGetWindowAttribute(hwnd, DWMWA_EXTENDED_FRAME_BOUNDS, (&raw mut r).cast(), size_of::<RECT>() as u32).is_err() {
            GetWindowRect(hwnd, &mut r).ok()?;
        }
        let rect = RectI { left: r.left, top: r.top, right: r.right, bottom: r.bottom };
        (rect.width() > 0 && rect.height() > 0).then_some(rect)
    }
}

pub fn capture_window(hwnd: HWND) -> Option<Snapshot> {
    unsafe {
        if hwnd.is_invalid() || !IsWindowVisible(hwnd).as_bool() || IsIconic(hwnd).as_bool() {
            return None;
        }
    }
    let rect = unsafe { window_rect(hwnd) }?;
    // Keep only what is on a screen.
    let screen = crate::tools::capture::whole();
    let rect = RectI {
        left: rect.left.max(screen.left),
        top: rect.top.max(screen.top),
        right: rect.right.min(screen.right),
        bottom: rect.bottom.min(screen.bottom),
    };
    if rect.width() < 32 || rect.height() < 32 {
        return None;
    }
    let shot = crate::tools::capture::grab(rect).ok()?;
    let (w, h) = (rect.width() as usize, rect.height() as usize);
    if shot.px.len() != w * h * 4 {
        return None;
    }
    let hwnd = hwnd.0 as isize;
    let spot = spots::dock_of(hwnd);
    let app = if spot.is_some() { spots::AppKey::default() } else { spots::AppKey::of(hwnd) };
    Some(Snapshot { rect, spot, app, w, h, px: shot.px })
}

/// Where the sheet goes when no button is known: the middle of the bottom
/// of the window's monitor work area, a small slit like a taskbar spot.
pub fn slit_rect(src: RectI) -> RectI {
    let monitors = crate::monitors::enumerate();
    let cx = (src.left + src.right) / 2;
    let cy = (src.top + src.bottom) / 2;
    let monitor = monitors
        .iter()
        .find(|m| m.rect.contains(cx, cy))
        .or_else(|| monitors.iter().find(|m| m.primary))
        .or_else(|| monitors.first());
    let scale = monitor.map_or(1.0, |m| m.scale).max(0.5);
    let work = crate::monitors::work_area(src)
        .or_else(|| monitor.map(|m| m.rect))
        .unwrap_or(RectI { left: src.left, top: src.top, right: src.right, bottom: src.bottom });
    let tw = (52.0 * scale).round().max(24.0) as i32;
    let th = (12.0 * scale).round().max(6.0) as i32;
    let mx = (work.left + work.right) / 2;
    let bottom = work.bottom - (2.0 * scale).round() as i32;
    let left = (mx - tw / 2).clamp(work.left, (work.right - tw).max(work.left));
    RectI { left, top: bottom - th, right: left + tw, bottom }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_button_zone_is_the_top_right_corner() {
        let r = RectI { left: 100, top: 100, right: 1100, bottom: 700 };
        // The close button's corner.
        assert!(in_button_zone(r, 1080, 110, 1.0));
        // The middle of the title bar is no button.
        assert!(!in_button_zone(r, 600, 110, 1.0));
        // Nor is the body.
        assert!(!in_button_zone(r, 1080, 300, 1.0));
        // A scaled screen has a bigger strip.
        assert!(in_button_zone(r, 1080, 150, 1.5));
        assert!(!in_button_zone(r, 1080, 150, 1.0));
    }

    #[test]
    fn the_fallback_target_is_a_small_slit_at_the_bottom_of_the_monitor() {
        let src = RectI { left: 200, top: 100, right: 900, bottom: 700 };
        let t = slit_rect(src);
        assert!(t.width() > 0 && t.height() > 0);
        assert!(t.width() < src.width() && t.height() < src.height());
    }
}
