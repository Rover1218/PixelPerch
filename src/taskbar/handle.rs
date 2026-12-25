//! The hide tab (`[taskbar] handle`): a small glass pill above the dock's
//! end, over theHUB's room when it has one. A click switches Auto-hide on
//! with "Always", so the dock tucks away at once; the next click puts both
//! settings back as they were and the dock comes out. While the dock is tucked the tab stays
//! against the screen's edge, the only part left to see and click.
//!
//! It only writes the two settings, as Settings' own switches do; the dock
//! follows the config as it always does.

use std::sync::Once;

use windows::Foundation::Numerics::Vector2;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::Graphics::Dwm::{DWMWA_USE_HOSTBACKDROPBRUSH, DwmSetWindowAttribute};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, GWL_EXSTYLE, GetWindowLongW, HWND_TOPMOST, IDC_HAND, LoadCursorW, MA_NOACTIVATE, RegisterClassExW,
    SET_WINDOW_POS_FLAGS, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, SWP_SHOWWINDOW, SetWindowPos, WM_LBUTTONUP, WM_MOUSEACTIVATE, WM_MOUSEMOVE, WNDCLASSEXW, WS_EX_NOACTIVATE,
    WS_EX_NOREDIRECTIONBITMAP, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
};
use windows::core::{BOOL, PCWSTR, Result, w};

use super::geometry::Side;
use super::hide::Place;
use super::{Host, WM_MOUSELEAVE, track_leave};
use crate::config::{BarHide, Rgba, Theme};
use crate::layout::{RectF, RectI};
use crate::log;
use crate::render::device::RenderDevice;
use crate::render::island::IslandVisual;
use crate::render::shoulder::Edge;
use crate::settings::edit::toml_string;
use crate::ui::painter::{TextCache, draw_on};
use windows::Win32::UI::Input::KeyboardAndMouse::TME_LEAVE;

pub const CLASS: PCWSTR = w!("PixelPerchHandle");

/// Sizes (DIP): along the dock, across it, the gap above the dock (as much
/// as the dock grows under the pointer, so the two never meet), and how far
/// from the dock's ends it stays (its corners).
const LEN: f32 = 40.0;
const THICK: f32 = 10.0;
const GAP: f32 = 4.0;
const INSET: f32 = 14.0;
/// The grip line drawn on it (DIP), like a phone's.
const GRIP_LEN: f32 = 18.0;
const GRIP_THICK: f32 = 3.0;
const GRIP_ALPHA: u8 = 0x80;
const GRIP_ALPHA_HOVER: u8 = 0xE0;

/// The tab's sizes on one screen (physical px).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Size {
    pub len: i32,
    pub thick: i32,
    pub gap: i32,
    pub inset: i32,
}

impl Size {
    pub fn at(scale: f32) -> Size {
        let px = |v: f32| (v * scale).round() as i32;
        Size { len: px(LEN), thick: px(THICK), gap: px(GAP), inset: px(INSET) }
    }
}

/// Where a `len` long tab starts between `lo` and `hi`: centred on
/// `centre`, but `inset` clear of both ends; in the middle when there is no
/// room for that.
fn along(centre: i32, lo: i32, hi: i32, len: i32, inset: i32) -> i32 {
    let (lo, hi) = (lo + inset, hi - inset);
    if hi - lo < len {
        return (lo + hi) / 2 - len / 2;
    }
    (centre - len / 2).clamp(lo, hi - len)
}

/// The tab's window (physical px) for a dock resting at `dock` on `screen`,
/// over `near` (theHUB's room, or the dock's end): beside the dock on the
/// screen's side while it is out, against the screen's edge while `tucked`.
pub fn tab_rect(dock: RectI, near: RectI, screen: RectI, side: Side, tucked: bool, s: Size) -> RectI {
    if side.is_vertical() {
        let top = along((near.top + near.bottom) / 2, dock.top, dock.bottom, s.len, s.inset);
        let (left, right) = match (side, tucked) {
            (Side::Left, true) => (screen.left, screen.left + s.thick),
            (Side::Left, false) => (dock.right + s.gap, dock.right + s.gap + s.thick),
            (_, true) => (screen.right - s.thick, screen.right),
            (_, false) => (dock.left - s.gap - s.thick, dock.left - s.gap),
        };
        RectI { left, top, right, bottom: top + s.len }
    } else {
        let left = along((near.left + near.right) / 2, dock.left, dock.right, s.len, s.inset);
        let (top, bottom) = match (side, tucked) {
            (Side::Top, true) => (screen.top, screen.top + s.thick),
            (Side::Top, false) => (dock.bottom + s.gap, dock.bottom + s.gap + s.thick),
            (_, true) => (screen.bottom - s.thick, screen.bottom),
            (_, false) => (dock.top - s.gap - s.thick, dock.top - s.gap),
        };
        RectI { left, top, right: left + s.len, bottom }
    }
}

/// `autohide` and `hide` as they were before the tab hid the dock.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Before {
    pub autohide: bool,
    pub hide: BarHide,
}

/// Whether a click hides the dock; otherwise it is hidden now (always
/// hiding, or tucked) and comes back.
fn hides(hiding: BarHide, out: bool) -> bool {
    hiding != BarHide::Always && out
}

/// The settings a click writes, in this order: Auto-hide on and always, or
/// back to `before` (just off when that isn't known, or was no different).
/// `hide` is written first, so a config read between the two never tucks the
/// dock with the wrong mode.
fn click_keys(hides: bool, before: Option<Before>) -> Vec<(&'static str, String)> {
    let hide = |h: BarHide| ("hide", toml_string(h.name()));
    let autohide = |on: bool| ("autohide", on.to_string());
    match before {
        _ if hides => vec![hide(BarHide::Always), autohide(true)],
        Some(b) if !(b.autohide && b.hide == BarHide::Always) => vec![hide(b.hide), autohide(b.autohide)],
        _ => vec![autohide(false)],
    }
}

/// The grip line in a tab `w` by `h` (DIP).
fn grip(w: f32, h: f32, vertical: bool) -> RectF {
    if vertical {
        RectF { x: (w - GRIP_THICK) / 2.0, y: (h - GRIP_LEN) / 2.0, w: GRIP_THICK, h: GRIP_LEN }
    } else {
        RectF { x: (w - GRIP_LEN) / 2.0, y: (h - GRIP_THICK) / 2.0, w: GRIP_LEN, h: GRIP_THICK }
    }
}

fn edge_of(side: Side) -> Edge {
    match side {
        Side::Bottom => Edge::Bottom,
        Side::Top => Edge::Top,
        Side::Left => Edge::Left,
        Side::Right => Edge::Right,
    }
}

fn register_class() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| unsafe {
        let Ok(instance) = GetModuleHandleW(None) else { return };
        let wc = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(wndproc),
            hInstance: instance.into(),
            hCursor: LoadCursorW(None, IDC_HAND).unwrap_or_default(),
            lpszClassName: CLASS,
            ..Default::default()
        };
        RegisterClassExW(&wc);
    });
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if msg == WM_MOUSEACTIVATE {
        return LRESULT(MA_NOACTIVATE as isize);
    }
    if let Some(r) = super::route(hwnd, msg, wp, lp) {
        return r;
    }
    unsafe { DefWindowProcW(hwnd, msg, wp, lp) }
}

/// One dock's tab.
pub struct Handle {
    pub hwnd: HWND,
    visual: IslandVisual,
    /// Where it is (physical px); empty until first shown.
    pub rect: RectI,
    tucked: bool,
    hover: bool,
}

impl Handle {
    pub fn new(dev: &RenderDevice, theme: &Theme) -> Result<Handle> {
        register_class();
        let ex = WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE | WS_EX_NOREDIRECTIONBITMAP;
        let hwnd = unsafe { CreateWindowExW(ex, CLASS, w!("PixelPerch hide tab"), WS_POPUP, 0, 0, 1, 1, None, None, Some(GetModuleHandleW(None)?.into()), None)? };
        let built = (|| {
            let on = BOOL(1);
            unsafe {
                let _ = DwmSetWindowAttribute(hwnd, DWMWA_USE_HOSTBACKDROPBRUSH, (&on as *const BOOL).cast(), size_of::<BOOL>() as u32);
            }
            let mut visual = IslandVisual::new(dev, hwnd)?;
            visual.set_pace(super::pace());
            visual.set_theme(theme)?;
            Ok(visual)
        })();
        match built {
            Ok(visual) => Ok(Handle { hwnd, visual, rect: RectI::default(), tucked: false, hover: false }),
            Err(e) => {
                unsafe {
                    let _ = DestroyWindow(hwnd);
                }
                Err(e)
            }
        }
    }

    /// Puts it at `r`: flat against the screen's edge while `tucked`, a
    /// pill otherwise. Nothing happens when it is already there.
    #[allow(clippy::too_many_arguments)]
    pub fn show(&mut self, dev: &RenderDevice, text: &TextCache, theme: &Theme, r: RectI, tucked: bool, side: Side, scale: f32) -> Result<()> {
        if r == self.rect && tucked == self.tucked {
            return Ok(());
        }
        let resized = r.width() != self.rect.width() || r.height() != self.rect.height();
        self.rect = r;
        self.tucked = tucked;
        let size = Vector2 { x: r.width() as f32, y: r.height() as f32 };
        let radius = r.width().min(r.height()) as f32 / 2.0;
        let hang = tucked.then(|| edge_of(side));
        if resized {
            self.visual.resize_content(dev, size.x, size.y)?;
        }
        self.visual.set_shape(size, Vector2 { x: 0.0, y: 0.0 }, radius, hang, 0.0, false)?;
        self.draw(dev, text, theme, side, scale)?;
        // It keeps its place among the topmost windows, as the dock does: Windows
        // may be bringing windows back (Win+D). `Bar::raise` brings both forward.
        let topmost = unsafe { GetWindowLongW(self.hwnd, GWL_EXSTYLE) as u32 & WS_EX_TOPMOST.0 != 0 };
        let order = if topmost { SWP_NOZORDER } else { SET_WINDOW_POS_FLAGS(0) };
        unsafe { SetWindowPos(self.hwnd, Some(HWND_TOPMOST), r.left, r.top, r.width(), r.height(), SWP_NOACTIVATE | SWP_SHOWWINDOW | order) }
    }

    fn draw(&self, dev: &RenderDevice, text: &TextCache, theme: &Theme, side: Side, scale: f32) -> Result<()> {
        let (w, h) = (self.rect.width() as f32 / scale, self.rect.height() as f32 / scale);
        let alpha = if self.hover { GRIP_ALPHA_HOVER } else { GRIP_ALPHA };
        let c = Rgba(theme.text.0, theme.text.1, theme.text.2, alpha);
        draw_on(self.visual.content_surface(), &dev.dwrite, text, theme, scale, |p| {
            p.round_rect(grip(w, h, side.is_vertical()), GRIP_THICK / 2.0, c);
        })
    }

    /// Back above other topmost windows, as the tucked dock's strip is.
    pub fn raise(&self) {
        unsafe {
            let _ = SetWindowPos(self.hwnd, Some(HWND_TOPMOST), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
        }
    }
}

impl Drop for Handle {
    fn drop(&mut self) {
        unsafe {
            let _ = DestroyWindow(self.hwnd);
        }
    }
}

impl Host {
    /// Puts each dock's tab where its dock is now, or takes it away.
    pub(super) fn place_handles(&mut self) {
        for i in 0..self.bars.len() {
            self.place_handle(i);
        }
    }

    fn place_handle(&mut self, i: usize) {
        let (dev, text, theme) = (&self.dev, &self.text, &self.theme);
        let b = &mut self.bars[i];
        let place = b.hiding.place();
        let spot = b.handle_spot().filter(|_| self.cfg.handle && place != Place::Gone);
        let Some((dock, near)) = spot else {
            b.handle = None;
            return;
        };
        let (scale, side) = (b.monitor.scale, b.side);
        let tucked = place == Place::Tucked;
        let r = tab_rect(dock, near, b.monitor.rect, side, tucked, Size::at(scale));
        if b.handle.is_none() {
            match Handle::new(dev, theme) {
                Ok(h) => b.handle = Some(h),
                Err(e) => return log::debug(&format!("taskbar: hide tab failed: {e}")),
            }
        }
        if let Some(h) = &mut b.handle
            && let Err(e) = h.show(dev, text, theme, r, tucked, side, scale)
        {
            log::debug(&format!("taskbar: hide tab not shown: {e}"));
        }
    }

    /// The dock whose tab `hwnd` is.
    pub(super) fn handle_index(&self, hwnd: HWND) -> Option<usize> {
        self.bars.iter().position(|b| b.handle.as_ref().is_some_and(|h| h.hwnd == hwnd))
    }

    pub(super) fn on_handle(&mut self, i: usize, msg: u32) -> Option<LRESULT> {
        match msg {
            WM_MOUSEMOVE => self.hover_handle(i, true),
            WM_MOUSELEAVE => self.hover_handle(i, false),
            WM_LBUTTONUP => {
                let hides = hides(self.cfg.hiding(), self.bars[i].hiding.place() == Place::Out);
                let before = self.before_tab.take();
                for (key, value) in click_keys(hides, before) {
                    self.save(key, &value);
                }
                if hides {
                    self.before_tab = Some(Before { autohide: self.cfg.autohide, hide: self.cfg.hide });
                    // Now, not only once the file is read again: a window
                    // coming forward meanwhile would bring the dock back.
                    (self.cfg.autohide, self.cfg.hide) = (true, BarHide::Always);
                    self.send_away();
                } else {
                    // A maximised window may keep it tucked with the old settings.
                    self.call_out(i);
                }
            }
            _ => return None,
        }
        Some(LRESULT(0))
    }

    fn hover_handle(&mut self, i: usize, on: bool) {
        let (dev, text, theme) = (&self.dev, &self.text, &self.theme);
        let b = &mut self.bars[i];
        let (side, scale) = (b.side, b.monitor.scale);
        let Some(h) = b.handle.as_mut().filter(|h| h.hover != on) else { return };
        h.hover = on;
        if on {
            track_leave(h.hwnd, TME_LEAVE);
        }
        if let Err(e) = h.draw(dev, text, theme, side, scale) {
            log::debug(&format!("taskbar: hide tab draw failed: {e}"));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SCREEN: RectI = RectI { left: 0, top: 0, right: 1920, bottom: 1080 };
    const SIZE: Size = Size { len: 40, thick: 10, gap: 4, inset: 14 };

    #[test]
    fn the_tab_sits_above_thehubs_room_and_on_the_edge_once_tucked() {
        let dock = RectI { left: 400, top: 1020, right: 1500, bottom: 1072 };
        let hub = RectI { left: 1400, top: 1020, right: 1460, bottom: 1072 };
        let out = tab_rect(dock, hub, SCREEN, Side::Bottom, false, SIZE);
        assert_eq!(out, RectI { left: 1410, top: 1006, right: 1450, bottom: 1016 });
        let tucked = tab_rect(dock, hub, SCREEN, Side::Bottom, true, SIZE);
        assert_eq!(tucked, RectI { left: 1410, top: 1070, right: 1450, bottom: 1080 });
    }

    #[test]
    fn the_tab_stays_clear_of_the_docks_rounded_ends() {
        let dock = RectI { left: 400, top: 1020, right: 1500, bottom: 1072 };
        // The dock's very end, as when theHUB has no room.
        let end = RectI { left: 1500, right: 1500, ..dock };
        assert_eq!(tab_rect(dock, end, SCREEN, Side::Bottom, false, SIZE).right, 1500 - 14);
        // A dock too short for it: in the middle.
        let tiny = RectI { left: 900, top: 1020, right: 950, bottom: 1072 };
        let r = tab_rect(tiny, tiny, SCREEN, Side::Bottom, false, SIZE);
        assert_eq!((r.left + r.right) / 2, 925);
    }

    #[test]
    fn on_other_edges_the_tab_faces_the_middle_of_the_screen() {
        let top = RectI { left: 400, top: 8, right: 1500, bottom: 60 };
        let end = RectI { left: 1500, right: 1500, ..top };
        assert_eq!(tab_rect(top, end, SCREEN, Side::Top, false, SIZE).top, 64);
        assert_eq!(tab_rect(top, end, SCREEN, Side::Top, true, SIZE).top, 0);
        let left = RectI { left: 8, top: 200, right: 60, bottom: 900 };
        let bottom_end = RectI { top: 900, bottom: 900, ..left };
        let r = tab_rect(left, bottom_end, SCREEN, Side::Left, false, SIZE);
        assert_eq!((r.left, r.width(), r.height(), r.bottom), (64, 10, 40, 900 - 14));
        assert_eq!(tab_rect(left, bottom_end, SCREEN, Side::Left, true, SIZE).left, 0);
        let right = RectI { left: 1860, top: 200, right: 1912, bottom: 900 };
        assert_eq!(tab_rect(right, bottom_end, SCREEN, Side::Right, false, SIZE).right, 1856);
        assert_eq!(tab_rect(right, bottom_end, SCREEN, Side::Right, true, SIZE).right, 1920);
    }

    #[test]
    fn a_click_hides_a_dock_that_is_out_and_brings_back_a_hidden_one() {
        assert!(hides(BarHide::Off, true) && hides(BarHide::Maximized, true));
        // Called out by the pointer while hiding always: the click keeps it.
        assert!(!hides(BarHide::Always, true));
        // Tucked over a maximised window.
        assert!(!hides(BarHide::Maximized, false));
    }

    #[test]
    fn hiding_and_bringing_back_leaves_auto_hide_as_it_was() {
        use crate::settings::edit::set_value;
        let click = |text: &str, hides, before| click_keys(hides, before).iter().fold(text.to_string(), |t, (k, v)| set_value(&t, "taskbar", k, v));
        let read = |text: &str| crate::config::parse(text).unwrap().taskbar;
        for (autohide, hide) in [(true, BarHide::Maximized), (false, BarHide::Maximized), (false, BarHide::Always)] {
            let text = format!("[taskbar]\nautohide = {autohide}\nhide = \"{}\"\n", hide.name());
            let hidden = click(&text, true, None);
            assert_eq!(read(&hidden).hiding(), BarHide::Always);
            assert_eq!(read(&click(&hidden, false, Some(Before { autohide, hide }))), read(&text));
        }
        // Started again in between, or hidden always before: it must come back.
        for before in [None, Some(Before { autohide: true, hide: BarHide::Always })] {
            assert_eq!(read(&click("[taskbar]\nhide = \"always\"\n", false, before)).hiding(), BarHide::Off);
        }
    }
}
