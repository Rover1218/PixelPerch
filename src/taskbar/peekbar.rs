//! When the previews (see `peek`) open and close, and clicks on them.

use windows::Win32::Foundation::{LPARAM, LRESULT, POINT};
use windows::Win32::UI::Input::KeyboardAndMouse::{TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent};
use windows::Win32::UI::WindowsAndMessaging::{GetCursorPos, KillTimer, SetTimer, WM_LBUTTONUP, WM_MBUTTONUP, WM_MOUSEMOVE};

use super::bar::BarHit;
use super::peek::{self, Peek, PeekHit, PeekOf};
use super::{Host, WM_MOUSELEAVE, point, winwatch};
use crate::layout::RectI;
use crate::log;

/// Looks whether the pointer has left the previews and their button.
pub(super) const TIMER_PEEK: usize = 6;
const PEEK_MS: u32 = 120;
/// Looks in a row that must find it elsewhere: long enough to cross the gap
/// between the dock and the previews.
const AWAY_LOOKS: u32 = 3;

fn pointer_in(r: RectI) -> bool {
    let mut p = POINT::default();
    unsafe { GetCursorPos(&mut p) }.is_ok() && r.contains(p.x, p.y)
}

impl Host {
    /// Opens the previews of app `g` beside its button on dock `i`. Whether
    /// it did: an app without windows, or with too many, has none.
    pub(super) fn show_peek(&mut self, i: usize, g: usize) -> bool {
        let Some(group) = self.bar_groups(i).get(g).cloned() else { return false };
        let (key, windows) = (group.key, group.windows);
        let Some(anchor) = self.bars[i].part_on_screen(BarHit::Task(g)) else { return false };
        if self.peek.as_ref().is_some_and(|p| p.key == key && p.bar == i && p.windows == windows) {
            return true;
        }
        self.open_peek(i, key, windows, anchor)
    }

    fn open_peek(&mut self, i: usize, key: String, windows: Vec<isize>, anchor: RectI) -> bool {
        let mon = self.bars[i].monitor.clone();
        let vertical = self.side.is_vertical();
        let room = if vertical { mon.rect.height() } else { mon.rect.width() } as f32 / mon.scale;
        if !peek::fits(windows.len(), vertical, room) {
            self.close_peek();
            return false;
        }
        self.tip.hide();
        let of = PeekOf { key: &key, bar: i, anchor, monitor: &mon, side: self.side, windows, pops: self.peek.is_none() };
        match Peek::open(&self.dev, &self.theme, of) {
            Ok(p) => {
                self.draw_peek(&p);
                p.show();
                self.peek = Some(p);
                unsafe {
                    SetTimer(Some(self.bars[i].hwnd), TIMER_PEEK, PEEK_MS, None);
                }
                true
            }
            Err(e) => {
                log::debug(&format!("taskbar previews failed: {e}"));
                false
            }
        }
    }

    fn draw_peek(&self, p: &Peek) {
        let active = self.tasks.active();
        let titles: Vec<(String, bool)> = p.windows.iter().map(|h| (self.tasks.window(*h).map(|w| w.title.clone()).unwrap_or_default(), Some(*h) == active)).collect();
        p.draw(&self.dev, &self.text, &self.theme, &titles);
    }

    pub(super) fn close_peek(&mut self) {
        let Some(p) = self.peek.take() else { return };
        // The dock stayed as it was for them (see `on_bar_left`).
        let left = self.bars.get(p.bar).is_some_and(|b| !pointer_in(b.rect));
        if left && self.hover.is_none() {
            self.move_lens(p.bar, None);
            self.bars[p.bar].show_hover(None, &self.theme);
        }
    }

    /// The pointer left dock `i`. On its way to the button's previews, the
    /// dock stays swollen and the button lit: going back and forth between
    /// them would otherwise make it shrink and grow every time. The hover is
    /// forgotten all the same, so coming back to the button tracks it again.
    pub(super) fn on_bar_left(&mut self, i: usize) {
        if self.peek.as_ref().is_some_and(|p| p.bar == i) {
            self.hover = None;
            self.tip.hide();
            return;
        }
        self.move_lens(i, None);
        self.set_hover(i, None);
    }

    /// Keeps open previews in step with the app's windows.
    pub(super) fn refresh_peek(&mut self) {
        let Some(p) = &self.peek else { return };
        let now = self.bar_groups(p.bar).into_iter().find(|g| g.key == p.key).map(|g| g.windows).unwrap_or_default();
        if now == p.windows {
            self.draw_peek(p);
        } else if now.is_empty() {
            self.close_peek();
        } else {
            let (i, key, anchor) = (p.bar, p.key.clone(), p.anchor);
            self.open_peek(i, key, now, anchor);
        }
    }

    /// With previews up, another app's button shows its own at once; another
    /// part of the dock closes them at once.
    pub(super) fn peek_follows(&mut self, i: usize, part: Option<BarHit>) {
        if self.peek.is_none() {
            return;
        }
        match part {
            Some(BarHit::Task(g)) => {
                if !self.show_peek(i, g) {
                    self.close_peek();
                }
            }
            Some(_) => self.close_peek(),
            None => {}
        }
    }

    pub(super) fn on_peek_timer(&mut self, i: usize) {
        if let Some(p) = &mut self.peek {
            p.away = if pointer_in(p.rect) || pointer_in(p.anchor) { 0 } else { p.away + 1 };
            if p.away < AWAY_LOOKS {
                return;
            }
        }
        unsafe {
            let _ = KillTimer(Some(self.bars[i].hwnd), TIMER_PEEK);
        }
        self.close_peek();
    }

    /// Messages for the previews' window.
    pub(super) fn on_peek(&mut self, msg: u32, lp: LPARAM) -> Option<LRESULT> {
        let theme = self.theme.clone();
        let p = self.peek.as_mut()?;
        let (x, y) = point(lp);
        let mut close = None;
        match msg {
            WM_MOUSEMOVE => {
                if !p.tracking {
                    let mut t = TRACKMOUSEEVENT { cbSize: size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: p.hwnd, dwHoverTime: 0 };
                    p.tracking = unsafe { TrackMouseEvent(&mut t) }.is_ok();
                }
                let hit = p.hit(x, y);
                if hit != p.hover {
                    p.hover = hit;
                    p.show_hover(&theme);
                }
            }
            WM_MOUSELEAVE => {
                p.tracking = false;
                p.hover = None;
                p.show_hover(&theme);
            }
            WM_LBUTTONUP | WM_MBUTTONUP => match p.hit(x, y) {
                Some(PeekHit::Open(k)) if msg == WM_LBUTTONUP => {
                    let h = p.windows[k];
                    self.close_peek();
                    winwatch::activate(h);
                }
                // The middle button closes a window, as in Windows.
                Some(PeekHit::Open(k) | PeekHit::Close(k)) => close = Some(p.windows[k]),
                None => {}
            },
            _ => return None,
        }
        if let Some(hwnd) = close {
            self.close_task(hwnd);
        }
        Some(LRESULT(0))
    }
}
