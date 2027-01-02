//! The dock's side of its own Start and Search: opening their window from the
//! button or a key, putting their pieces of glass where they belong, passing
//! messages on, and doing what is asked for.

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::UI::Input::KeyboardAndMouse::TME_LEAVE;
use windows::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, KillTimer, SetForegroundWindow, SetTimer, WM_CLOSE, WM_MOUSEMOVE};

use super::layout::{self, PARTS, Part};
use super::{Launcher, Todo, What, folders, power};
use crate::config::{Opens, TaskbarCfg, data_dir};
use crate::layout::{RectF, RectI};
use crate::log;
use crate::music::MediaSnapshot;
use crate::render::device::{NEXT_REST_MS, RESTS};
use crate::search::News;
use crate::settings::edit::{save_key, toml_array};
use crate::taskbar::bar::BarHit;
use crate::taskbar::buttons::{OpenFlyout, now_ms};
use crate::taskbar::flyout::{self, Flyout, FlyoutKind};
use crate::taskbar::geometry::{self, Side};
use crate::taskbar::shortcuts::ShellUi;
use crate::taskbar::{Host, MEDIA, TIMER_REST, pins, track_leave, winwatch};

/// Room kept between Start and the sides of the screen, and the dock (DIP).
const AWAY: f32 = 12.0;
const FROM_DOCK: f32 = 10.0;
/// As Start opens, a piece comes from this part of the way to its button...
const FROM_BUTTON: f32 = 0.3;
/// ...and later the further it is from it (ms for each DIP).
const LATER: f32 = 0.16;
/// How long after it closes its memory is given back (ms).
const REST_AFTER_MS: u32 = 8_000;
/// What is behind an open card is this much darker.
const DARKER: f32 = 0.6;

/// Which of ours a button or key opens, if the settings say so.
pub fn ours(cfg: &TaskbarCfg, ui: ShellUi) -> Option<What> {
    match ui {
        ShellUi::Start if cfg.start_opens == Opens::PixelPerch => Some(What::Start),
        ShellUi::Search if cfg.search_opens == Opens::PixelPerch => Some(What::Search),
        _ => None,
    }
}

fn kind_of(what: What) -> FlyoutKind {
    match what {
        What::Start => FlyoutKind::Start,
        What::Search => FlyoutKind::Search,
    }
}

/// How a piece at `r` comes in, from how far and when: as the window opens
/// (`from`: the middle of the button, as a point of the window), or later.
fn way_in(what: What, part: Part, r: RectF, from: Option<(f32, f32)>) -> ((f32, f32), f32) {
    if what == What::Search {
        // The round buttons come out of the bar, what is found from under it.
        return match part {
            Part::Field => ((0.0, -14.0), 0.0),
            Part::Main => ((0.0, -34.0), if from.is_some() { 90.0 } else { 0.0 }),
            Part::Apps | Part::Files | Part::Pages => {
                let nth = (part.index() - Part::Apps.index()) as f32;
                ((-(nth + 1.0) * 36.0, 0.0), 50.0 + nth * 45.0)
            }
            _ => ((0.0, 0.0), 0.0),
        };
    }
    let middle = (r.x + r.w / 2.0, r.y + r.h / 2.0);
    match from {
        Some(b) => {
            let way = (b.0 - middle.0, b.1 - middle.1);
            ((way.0 * FROM_BUTTON, way.1 * FROM_BUTTON), way.0.hypot(way.1) * LATER)
        }
        None => ((0.0, -22.0), 0.0),
    }
}

impl Host {
    /// The popup hangs from the button, or from the start of a dock that has
    /// no such button.
    fn launcher_anchor(&self, i: usize, what: What) -> RectI {
        let b = &self.bars[i];
        let part = match what {
            What::Start => BarHit::Start,
            What::Search => BarHit::Search,
        };
        b.part_on_screen(part).or_else(|| b.part_on_screen(BarHit::Start)).unwrap_or_else(|| {
            let (r, side) = (b.rect, b.side);
            if side.is_vertical() { RectI { bottom: r.top + r.width(), ..r } } else { RectI { right: r.left + r.height(), ..r } }
        })
    }

    /// Opens Start or Search on dock `i`, or closes it when it is open there.
    pub(in crate::taskbar) fn toggle_launcher(&mut self, i: usize, what: What) {
        let kind = kind_of(what);
        if let Some(f) = self.flyout.as_ref().filter(|f| f.flyout.kind == kind) {
            let same = f.bar == i;
            self.leave_launcher(true);
            if same {
                return;
            }
        }
        let last = self.last_close.as_ref().filter(|(_, b, _)| *b == i).map(|(k, _, t)| (k, *t));
        if flyout::should_reopen(last, &kind, now_ms()) {
            self.open_launcher(i, what);
        }
    }

    fn open_launcher(&mut self, i: usize, what: What) {
        // Whoever has the keyboard gets it back when nothing is opened.
        let over = self.launcher_over.take();
        let front = over.map_or_else(|| unsafe { GetForegroundWindow() }, |h| HWND(h as *mut _));
        self.before_launcher = (!front.is_invalid() && !self.is_ours(front.0 as isize)).then_some(front.0 as isize);
        // A game or a video over the whole screen needs the PC for itself.
        let calm = winwatch::is_fullscreen_window(front) && !crate::monitors::is_desktop(&winwatch::class_of(front));
        self.close_flyout();
        let anchor = self.launcher_anchor(i, what);
        let (monitor, side) = (self.bars[i].monitor.clone(), self.bars[i].side);
        let s = monitor.scale;
        let mut l = self.launcher.take().unwrap_or_else(|| {
            let mut l = Box::new(Launcher::new(&self.whole, &self.tx));
            l.set_folders(folders::load(&data_dir()));
            l
        });
        l.prepare(what, &self.dev, self.cfg.start_pinned.as_deref(), self.cfg.pinned.as_deref().unwrap_or_default());
        l.set_media(MEDIA.with_borrow(Clone::clone), &self.dev);
        let screen = (monitor.rect.width() as f32 / s, monitor.rect.height() as f32 / s);
        let beside = if side.is_vertical() { self.bars[i].rect.width() as f32 / s } else { 0.0 };
        let room = (screen.0 - beside - 2.0 * AWAY, flyout::menu_max_height(anchor, monitor.rect, s, side) - FROM_DOCK);
        let size = l.wanted_size(room, screen);
        let centred = !self.cfg.from_start(side.is_vertical()) && (side.is_vertical() || windows_start_centered());
        let rect = match what {
            What::Start => start_rect(anchor, size, monitor.rect, s, side, centred),
            What::Search => spot_rect(size, monitor.rect, s),
        };
        let dev = self.launcher_dev.get_or_insert_with(|| self.dev.apart());
        match Flyout::pieces(dev, &self.theme, kind_of(what), rect, anchor, s, size, PARTS, calm) {
            Ok(f) => {
                let hwnd = f.hwnd;
                l.opened(size, s, side == Side::Top);
                self.launcher = Some(l);
                self.replace_flyout(OpenFlyout::launcher(f, i, anchor));
                // Its button, as a point of the window.
                let from = ((anchor.left + anchor.right) as f32 / 2.0 - rect.left as f32, (anchor.top + anchor.bottom) as f32 / 2.0 - rect.top as f32);
                self.arrange_launcher(Some((from.0 / s, from.1 / s)));
                if let Some(f) = &self.flyout {
                    f.flyout.show();
                }
                winwatch::come_to_front(hwnd);
                if over.is_some() {
                    // Windows' own closes first: nothing gets past it.
                    winwatch::focus_flyout(hwnd);
                }
                if let Some(l) = &mut self.launcher {
                    l.search.take_keyboard(hwnd);
                    l.mark(Part::Field);
                    l.start_frames(hwnd);
                }
                self.arrange_launcher(None);
                self.refresh_hiding();
            }
            Err(e) => {
                self.launcher = Some(l);
                log::debug(&format!("taskbar: Start or Search failed to open: {e}"));
            }
        }
    }

    pub(in crate::taskbar) fn launcher_hwnd(&self) -> Option<HWND> {
        self.flyout.as_ref().filter(|f| f.is_launcher()).map(|f| f.flyout.hwnd)
    }

    /// Puts every piece of glass where it belongs now, springing there, and
    /// draws those that changed. `opening`: from this point, one after the
    /// other.
    fn arrange_launcher(&mut self, opening: Option<(f32, f32)>) {
        let (Some(l), Some(f)) = (self.launcher.as_mut(), self.flyout.as_mut().filter(|f| f.is_launcher())) else { return };
        let (s, wide) = (f.flyout.scale(), f.flyout.size.0);
        let rtl = crate::i18n::rtl();
        let wanted = l.arrange();
        l.forget_absent(&wanted);
        let what = l.what();
        let Some(panes) = f.flyout.glass() else { return };
        let dev = self.launcher_dev.as_ref().unwrap_or(&self.dev);
        let mut failed = None;
        for part in Part::ALL {
            let i = part.index();
            let done = match wanted.iter().find(|(p, _)| *p == part) {
                Some((_, (r, radius))) => {
                    let shown = if rtl { crate::ui::painter::mirror_x(*r, wide) } else { *r };
                    // Whole pixels, or the words in it blur.
                    let px = RectF { x: (shown.x * s).round(), y: (shown.y * s).round(), w: (shown.w * s).round(), h: (shown.h * s).round() };
                    let new = !panes.is_here(i);
                    let placed = panes.place(i, dev, px, radius * s);
                    if new || matches!(placed, Ok(true)) {
                        l.mark(part);
                    }
                    placed.and_then(|_| {
                        if !new {
                            return Ok(());
                        }
                        let (by, wait) = way_in(what, part, shown, opening);
                        panes.come(i, (by.0 * s, by.1 * s), wait)
                    })
                }
                None => {
                    let by = way_in(what, part, RectF { x: 0.0, y: 0.0, w: 0.0, h: 0.0 }, None).0;
                    panes.go(i, (by.0 * s, by.1 * s), 0.0)
                }
            };
            failed = failed.or(done.err());
        }
        let front = l.in_front();
        if front != l.stepped_back {
            l.stepped_back = front;
            for part in Part::ALL {
                let _ = panes.darken(part.index(), if front.is_none() || front == Some(part) { 0.0 } else { DARKER });
            }
        }
        if let Some(e) = failed {
            log::debug(&format!("taskbar: placing Start failed: {e}"));
        }
        self.draw_launcher();
    }

    /// Draws the pieces that changed.
    fn draw_launcher(&mut self) {
        let (Some(l), Some(f)) = (self.launcher.as_mut(), self.flyout.as_mut().filter(|f| f.is_launcher())) else { return };
        for (part, place) in l.arrange() {
            if !l.take_mark(part) {
                continue;
            }
            let mut cursor = None;
            let res = f.flyout.draw_piece(part.index(), &self.dev, &self.text, &self.theme, |p| {
                l.draw_part(p, part, place);
                cursor = p.take_cursor();
            });
            if let Err(e) = res {
                log::debug(&format!("taskbar: drawing Start failed: {e}"));
            }
            if part == l.typed_in() {
                l.cursor.drawn(f.flyout.hwnd, cursor.map(|c| crate::ui::ime::in_window(c, f.flyout.scale(), (0, 0))));
            }
        }
    }

    /// Something in it may have changed: the clock, the song, a picture.
    pub(in crate::taskbar) fn refresh_launcher(&mut self) {
        if self.launcher_hwnd().is_some() {
            self.arrange_launcher(None);
        }
    }

    pub(in crate::taskbar) fn on_media(&mut self) {
        if self.launcher_hwnd().is_some()
            && let Some(l) = &mut self.launcher
        {
            let media: Option<MediaSnapshot> = MEDIA.with_borrow(Clone::clone);
            l.set_media(media, &self.dev);
            self.refresh_launcher();
        }
    }

    /// Messages of its window.
    pub(in crate::taskbar) fn on_launcher(&mut self, msg: u32, wp: WPARAM, lp: LPARAM) -> Option<LRESULT> {
        if msg == WM_CLOSE {
            // The keyboard went elsewhere.
            self.leave_launcher(false);
            return Some(LRESULT(0));
        }
        let f = self.flyout.as_mut()?;
        let hwnd = f.flyout.hwnd;
        if msg == super::super::WM_MOUSELEAVE {
            f.tracking = false;
        } else if msg == WM_MOUSEMOVE && !f.tracking {
            track_leave(hwnd, TME_LEAVE);
            f.tracking = true;
        }
        let l = self.launcher.as_mut()?;
        let flyout = &f.flyout;
        let reply = l.on_message(&self.dev, hwnd, msg, wp, lp, |lp| {
            let (x, y) = crate::taskbar::point(lp);
            flyout.to_dip(x, y)
        });
        if reply.redraw {
            self.arrange_launcher(None);
        }
        if let Some(todo) = reply.todo {
            self.do_for_launcher(todo, hwnd);
        }
        reply.result
    }

    fn do_for_launcher(&mut self, todo: Todo, hwnd: HWND) {
        match todo {
            Todo::Close => self.leave_launcher(true),
            Todo::Opened => self.leave_launcher(false),
            Todo::SavePins(list, folders) => {
                if self.cfg.start_pinned.as_ref() != Some(&list)
                    && let Err(e) = save_key("taskbar", "start_pinned", &toml_array(&list))
                {
                    log::debug(&format!("taskbar: {e}"));
                }
                self.cfg.start_pinned = Some(list);
                if let Some(Err(e)) = folders.map(|f| folders::save(&data_dir(), &f)) {
                    log::debug(&format!("taskbar: saving Start's folders failed: {e}"));
                }
            }
            Todo::Dock(entry, on) => {
                let now = self.cfg.pinned.clone().unwrap_or_default();
                let list = if on {
                    pins::pinned_with(&now, &entry)
                } else {
                    let known = pins::Known::new(pins::keys_for);
                    // Off Windows' own taskbar too, or it would come back.
                    pins::unpin_from_windows(&entry);
                    now.into_iter().filter(|p| !known.same_app(p, &entry)).collect()
                };
                self.set_pinned(list);
            }
            Todo::Power(p) => {
                let main = self.bars.first().map_or(hwnd, |b| b.hwnd);
                self.leave_launcher(false);
                power::run(p, main);
            }
        }
    }

    /// Closes it. With `back`, the window that had the keyboard before gets
    /// it again.
    pub(in crate::taskbar) fn leave_launcher(&mut self, back: bool) {
        let Some(hwnd) = self.launcher_hwnd() else { return };
        let ours = unsafe { GetForegroundWindow() } == hwnd;
        self.close_flyout();
        if let Some(h) = self.before_launcher.take().filter(|h| back && ours && winwatch::is_open(*h)) {
            unsafe {
                let _ = SetForegroundWindow(HWND(h as *mut _));
            }
        }
        // The dock that came out with it goes back.
        self.refresh_hiding();
    }

    /// Its window is about to go, whatever for (a click on the dock, a menu in
    /// its place, another screen): what was typed goes too, or the next time
    /// a click would open something else than it shows.
    pub(in crate::taskbar) fn launcher_closes(&mut self) {
        let Some(hwnd) = self.launcher_hwnd() else { return };
        // Not so a folder's name: that is kept.
        if let Some(todo) = self.launcher.as_mut().and_then(|l| l.keep_name()) {
            self.do_for_launcher(todo, hwnd);
        }
        if let Some(l) = &mut self.launcher {
            l.closed(&self.dev, hwnd);
            self.rests_left = RESTS;
            self.rest_in(REST_AFTER_MS);
        }
    }

    fn rest_in(&self, ms: u32) {
        if let Some(b) = self.bars.first() {
            unsafe {
                SetTimer(Some(b.hwnd), TIMER_REST, ms, None);
            }
        }
    }

    /// Start or Search has been closed for a while: the memory its pictures
    /// and pieces of glass took goes back to Windows.
    pub(in crate::taskbar) fn on_rest_timer(&mut self) {
        if let Some(b) = self.bars.first() {
            unsafe {
                let _ = KillTimer(Some(b.hwnd), TIMER_REST);
            }
        }
        // Open again: it rests once it is closed.
        if self.launcher_hwnd().is_some() || self.rests_left == 0 {
            return;
        }
        if let Some(l) = &mut self.launcher {
            l.slim();
        }
        self.launcher_dev = None;
        self.dev.rest();
        self.rests_left -= 1;
        self.rest_in(NEXT_REST_MS);
    }

    pub(in crate::taskbar) fn on_launcher_news(&mut self, news: News) {
        let hwnd = self.launcher_hwnd();
        // What changed is drawn with the next frame.
        if let Some(l) = &mut self.launcher {
            l.on_news(news, &self.dev, hwnd.unwrap_or_default());
        }
    }

    /// The Windows key, or Win+S: on the screen the pointer is on.
    pub(in crate::taskbar) fn on_launcher_key(&mut self, what: What) {
        let here = crate::monitors::cursor_monitor().map(|m| m.id);
        let i = self.bars.iter().position(|b| Some(&b.monitor.id) == here.as_ref()).or_else(|| self.main_bar());
        if let Some(i) = i {
            self.close_peek();
            self.toggle_launcher(i, what);
        }
    }
}

/// Whether Windows' taskbar alignment is centred (`TaskbarAl` = 1, the Win11
/// default) rather than left-aligned (`TaskbarAl` = 0).
fn windows_start_centered() -> bool {
    use crate::controls::registry::read_number;
    use windows::core::w;
    read_number(w!(r"Software\Microsoft\Windows\CurrentVersion\Explorer\Advanced"), w!("TaskbarAl")) != Some(0)
}

/// Start's window (px): follows Windows' taskbar alignment on horizontal bars
/// (centred or left-aligned; at the left too over a dock that starts there). Beside
/// a dock down a side it is where the dock's icons are: in the middle, or at the
/// top. With room around it for the pieces to spring.
fn start_rect(anchor: RectI, size: (f32, f32), screen: RectI, scale: f32, side: Side, centered: bool) -> RectI {
    let px = |v: f32| (v * scale).round() as i32;
    let m = px(layout::MARGIN);
    let (w, h) = (px(size.0), px(size.1));
    let (gw, gh) = (w - 2 * m, h - 2 * m);
    let (gap, away) = (px(FROM_DOCK), px(AWAY));
    let r = if side.is_vertical() {
        let r = geometry::flyout_rect(anchor, gw, gh, screen, gap, side);
        let raw_top = if centered { screen.top + (screen.height() - gh) / 2 } else { screen.top + away };
        let top = raw_top.min(screen.bottom - gh).max(screen.top);
        RectI { top, bottom: top + gh, ..r }
    } else {
        let raw_left = if centered {
            screen.left + (screen.width() - gw) / 2
        } else {
            screen.left + away
        };
        let left = raw_left.min(screen.right - gw).max(screen.left);
        let top = match side {
            Side::Bottom => (anchor.top - gap - gh).max(screen.top),
            Side::Top => (anchor.bottom + gap).min(screen.bottom - gh).max(screen.top),
            Side::Left | Side::Right => unreachable!(),
        };
        RectI { left, top, right: left + gw, bottom: top + gh }
    };
    RectI { left: r.left - m, top: r.top - m, right: r.left - m + w, bottom: r.top - m + h }
}

/// Search's window (px): in the middle, some way down the screen.
fn spot_rect(size: (f32, f32), screen: RectI, scale: f32) -> RectI {
    let px = |v: f32| (v * scale).round() as i32;
    let (w, h) = (px(size.0), px(size.1));
    let left = screen.left + (screen.width() - w) / 2;
    let top = screen.top + px(layout::spot_down(screen.height() as f32 / scale));
    RectI { left, top, right: left + w, bottom: top + h }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_own_start_and_search_open_until_ours_are_chosen() {
        let t = TaskbarCfg::default();
        assert_eq!(ours(&t, ShellUi::Start), None);
        assert_eq!(ours(&t, ShellUi::Search), None);
        let t = TaskbarCfg { start_opens: Opens::PixelPerch, search_opens: Opens::PixelPerch, ..t };
        assert_eq!(ours(&t, ShellUi::Start), Some(What::Start));
        assert_eq!(ours(&t, ShellUi::Search), Some(What::Search));
        assert_eq!(ours(&t, ShellUi::QuickLinks), None, "a right click keeps Windows' menu");
    }

    #[test]
    fn beside_a_dock_down_a_side_start_is_where_its_icons_are() {
        let size = (812.0, 612.0);
        // A usual screen, one left of and above it, and one that is barely tall enough.
        for (screen, scale) in [
            (RectI { left: 0, top: 0, right: 1920, bottom: 1080 }, 1.0),
            (RectI { left: -2560, top: -200, right: 0, bottom: 1240 }, 1.5),
            (RectI { left: 0, top: 0, right: 1366, bottom: 600 }, 1.0),
        ] {
            let m = (layout::MARGIN * scale).round() as i32;
            let gap = (FROM_DOCK * scale).round() as i32;
            // Wherever its button is, or the dock's first icon without one.
            for y in [screen.top + 100, screen.bottom - 160] {
                let left = RectI { left: screen.left, top: y, right: screen.left + 60, bottom: y + 60 };
                let right = RectI { left: screen.right - 60, right: screen.right, ..left };
                for (button, side) in [(left, Side::Left), (right, Side::Right)] {
                    let mid = start_rect(button, size, screen, scale, side, true);
                    assert!((mid.top + mid.bottom - screen.top - screen.bottom).abs() <= 1, "in the middle");
                    let top = start_rect(button, size, screen, scale, side, false);
                    let away = (AWAY * scale).round() as i32;
                    let lowest = screen.bottom - (top.height() - 2 * m);
                    assert_eq!(top.top + m, (screen.top + away).min(lowest), "at the top, clear of the edge");
                    for r in [mid, top] {
                        assert!(r.top + m >= screen.top && r.bottom - m <= screen.bottom, "on the screen");
                        let beside = if side == Side::Left { r.left + m - button.right } else { button.left - (r.right - m) };
                        assert_eq!(beside, gap, "next to the dock");
                    }
                }
            }
        }
    }

    #[test]
    fn start_comes_from_its_button_and_search_stands_in_the_middle() {
        let screen = RectI { left: 0, top: 0, right: 2560, bottom: 1600 };
        let button = RectI { left: 900, top: 1530, right: 970, bottom: 1600 };
        let r = start_rect(button, (812.0, 612.0), screen, 1.5, Side::Bottom, true);
        let m = (layout::MARGIN * 1.5) as i32;
        assert_eq!(button.top - (r.bottom - m), (FROM_DOCK * 1.5) as i32, "the glass, not its window, is this far away");
        assert_eq!(r.left + r.right, screen.left + screen.right, "centred Start stands in the middle of the screen");
        let left_r = start_rect(button, (812.0, 612.0), screen, 1.5, Side::Bottom, false);
        assert_eq!(left_r.left + m, screen.left + (AWAY * 1.5).round() as i32, "left-aligned Start aligns to the left edge");
        let s = spot_rect((752.0, 480.0), screen, 1.5);
        assert_eq!(s.left + s.right, 2560);
        assert!(s.top > 200 && s.bottom < 1600);
        // The furthest piece comes last, from the button's side.
        let near = way_in(What::Start, Part::Account, RectF { x: 0.0, y: 550.0, w: 54.0, h: 54.0 }, Some((100.0, 640.0)));
        let far = way_in(What::Start, Part::Now, RectF { x: 530.0, y: 16.0, w: 260.0, h: 150.0 }, Some((100.0, 640.0)));
        assert!(far.1 > near.1 && far.0.0 < 0.0 && far.0.1 > 0.0);
        // Search's round buttons come out of the bar, one after another.
        let b = |p| way_in(What::Search, p, RectF { x: 0.0, y: 0.0, w: 62.0, h: 62.0 }, Some((0.0, 0.0)));
        assert!(b(Part::Files).1 > b(Part::Apps).1 && b(Part::Files).0.0 < 0.0);
        // Every piece has a way, also those that only Start has.
        for p in Part::ALL {
            assert!(b(p).0.0.abs() < 200.0 && b(p).1 < 400.0, "{p:?}");
        }
    }
}
