//! Tray icons on the dock: the ones the person keeps there, the "^"
//! flyout with the rest, clicks passed to their apps, and the tips that
//! name what the pointer rests on.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use windows::Win32::Foundation::{LPARAM, POINT, RECT};
use windows::Win32::Graphics::Direct2D::ID2D1Bitmap1;
use windows::Win32::UI::WindowsAndMessaging::{GetCursorPos, GetForegroundWindow, GetWindowRect, KillTimer, SetTimer, WM_LBUTTONDBLCLK, WM_LBUTTONUP, WM_RBUTTONUP};

use super::bar::{BarHit, TRAY_ICON, centred};
use super::buttons::OpenFlyout;
use super::flyout::{self, Flyout, FlyoutKind, RowHit};
use super::tray::click::{TrayClick, post_click};
use super::tray::host::{Icon, OwnedIcon};
use super::tray::parse::TrayId;
use super::tray::settings::{self, IconSetting};
use super::tray::store::TrayIcon;
use super::tray::{choice_key, in_order, is_mic_sign, on_dock, order_key, sign_page, split_icons};
use super::tuck::{menu_against, rect_of};
use super::{Host, TIMER_TRAY_ASK, TIMER_TRAY_MENU, clock, icons};
use crate::config::BarMonitors;
use crate::layout::RectI;
use crate::log;
use crate::monitors::MonitorInfo;
use crate::render::image::sign_bitmap;
use crate::window::tray::wants_dark_menu;
use crate::i18n::tr;

/// What the dock knows of the tray between redraws.
#[derive(Default)]
pub(super) struct TrayView {
    /// On the dock, and under "^", in the order apps added them.
    pub shown: Vec<Icon>,
    pub more: Vec<Icon>,
    /// An app is using the microphone: what Windows says about it.
    pub mic_use: Option<String>,
    /// Windows' choices, read again when the set of icons changes (`None` when
    /// Windows has no `NotifyIconSettings` key, as on Windows 10).
    settings: Option<Vec<IconSetting>>,
    ids: Vec<TrayId>,
    /// Pictures by icon, picture id, size and whether the dock is dark (a
    /// failed one is remembered).
    bitmaps: HashMap<(TrayId, u64, i32, bool), Option<ID2D1Bitmap1>>,
    /// The left button's next release ends a double click already sent.
    swallow_up: bool,
}

fn guid_of(id: TrayId) -> Option<u128> {
    match id {
        TrayId::Guid(g) => Some(g),
        TrayId::Window(..) => None,
    }
}

/// The icons by the clock whose clicks can be passed on, to go to an app that
/// has no window open (#284).
pub struct TrayApps(Vec<Icon>);

impl TrayApps {
    pub(super) fn new(all: Vec<Icon>) -> TrayApps {
        TrayApps(all.into_iter().filter(|i| i.callback != 0 && !i.hidden && !i.exe.is_empty()).collect())
    }

    /// Clicks the icon of the program `exe`, once or twice; false without one.
    pub fn click(&self, exe: &str, double: bool) -> bool {
        let kind = if double { TrayClick::Double } else { TrayClick::Left };
        // The very file first: two programs can have one name.
        let exact = self.0.iter().filter(|i| i.exe.eq_ignore_ascii_case(exe));
        let named = self.0.iter().filter(|i| !i.exe.eq_ignore_ascii_case(exe) && same_program(&i.exe, exe));
        exact.chain(named).any(|i| post_click(i, kind, cursor()))
    }
}

/// An icon that Settings lists to be kept on the dock or under "^" (#399).
pub struct TrayChoice {
    /// What the choice is kept by.
    pub key: String,
    pub exe: String,
    pub tip: String,
    /// Where Windows has it: on the dock, or not.
    pub windows: bool,
    pub picture: Option<Arc<OwnedIcon>>,
}

/// The same program file, by its name: a tray icon's path can begin with a
/// folder's GUID.
pub fn same_program(a: &str, b: &str) -> bool {
    let name = |p: &str| p.rsplit(['\\', '/']).next().unwrap_or_default().to_ascii_lowercase();
    !name(a).is_empty() && name(a) == name(b)
}

fn cursor() -> (i32, i32) {
    let mut p = POINT::default();
    unsafe {
        let _ = GetCursorPos(&mut p);
    }
    (p.x, p.y)
}

fn point(lp: LPARAM) -> (i32, i32) {
    ((lp.0 & 0xFFFF) as i16 as i32, ((lp.0 >> 16) & 0xFFFF) as i16 as i32)
}

impl Host {
    /// Tray icon `from`, on the dock or (`in_more`) in the "^" flyout,
    /// dragged to where icon `to` is.
    pub(super) fn move_tray_icon(&mut self, in_more: bool, from: usize, to: usize) {
        let keys = |v: &[Icon]| v.iter().map(order_key).collect::<Vec<String>>();
        let (dock, more) = (keys(&self.tray_view.shown), keys(&self.tray_view.more));
        let len = if in_more { more.len() } else { dock.len() };
        if from == to || from >= len || to >= len {
            return;
        }
        self.cfg.tray_order = super::drag::tray_order_after(&dock, &more, &self.cfg.tray_order, in_more, from, to);
        self.refresh_tray();
        self.refresh_overflow();
    }

    /// Windows' choice of icons may have changed (the person was just in
    /// Settings): read it again, and redraw if the dock's icons change.
    pub(super) fn recheck_tray_settings(&mut self) {
        if self.tray.is_none() {
            return;
        }
        let before: Vec<TrayId> = self.tray_view.shown.iter().map(|i| i.id).collect();
        self.tray_view.ids.clear();
        self.refresh_tray();
        let after: Vec<TrayId> = self.tray_view.shown.iter().map(|i| i.id).collect();
        if before != after {
            self.refresh_overflow();
            self.redraw_tray_bars();
        }
    }

    /// The icons there are now, less Windows' own signs, which aren't chosen.
    pub(super) fn tray_choices(&self) -> Vec<TrayChoice> {
        let view = &self.tray_view;
        let s = view.settings.as_deref();
        let apps = view.shown.iter().chain(&view.more).filter(|i| sign_page(i.id).is_none());
        apps.map(|i| TrayChoice { key: choice_key(i), exe: i.exe.clone(), tip: i.tip.clone(), windows: settings::is_promoted(s, guid_of(i.id), i.uid, &i.exe), picture: i.icon.clone() }).collect()
    }

    /// Drops the icons of apps that are gone, and shows the rest.
    pub(super) fn sweep_tray(&mut self) {
        if self.tray.as_ref().is_some_and(|t| t.remove_dead()) {
            self.on_tray_changed();
        }
    }

    /// Reads the icons again from the receiver.
    pub(super) fn refresh_tray(&mut self) {
        let Some(t) = &self.tray else {
            self.tray_view = TrayView::default();
            return;
        };
        let all = t.snapshot();
        let view = &mut self.tray_view;
        let ids: Vec<TrayId> = all.iter().map(|i| i.id).collect();
        if ids != view.ids {
            view.settings = settings::read_settings();
            view.ids = ids;
        }
        let s = view.settings.as_deref();
        let cfg = &self.cfg;
        let (shown, more) = split_icons(&all, |i| on_dock(&choice_key(i), &cfg.tray_shown, &cfg.tray_hidden, settings::is_promoted(s, guid_of(i.id), i.uid, &i.exe)));
        let shown = in_order(shown, &self.cfg.tray_order);
        let more = in_order(more, &self.cfg.tray_order);
        view.mic_use = shown.iter().find(|i| is_mic_sign(i.id)).map(|i| i.tip.clone());
        view.shown = shown;
        view.more = more;
        if hides_windows_mic(self.cfg.mic, self.mic_button().is_some()) {
            self.tray_view.shown.retain(|i| !is_mic_sign(i.id));
        }
        let view = &mut self.tray_view;
        // Pictures of icons that changed or went are forgotten.
        let live: HashSet<(TrayId, u64)> = all.iter().filter_map(|i| Some((i.id, i.icon.as_ref()?.id()))).collect();
        view.bitmaps.retain(|(id, pic, ..), _| live.contains(&(*id, *pic)));
    }

    fn tray_bitmap(&mut self, icon: &Icon, scale: f32) -> Option<ID2D1Bitmap1> {
        let owned = icon.icon.as_ref()?;
        let px = icons::native_icon_px(TRAY_ICON, scale);
        let dark = wants_dark_menu(&self.theme);
        let key = (icon.id, owned.id(), px, dark);
        if let Some(b) = self.tray_view.bitmaps.get(&key) {
            return b.clone();
        }
        let b = sign_bitmap(&self.dev, owned.handle(), px.max(1) as u32, dark).map_err(|e| log::debug(&format!("tray icon picture failed: {e}"))).ok();
        self.tray_view.bitmaps.insert(key, b.clone());
        b
    }

    /// The main dock: the primary monitor's (or the first when none is marked).
    pub(super) fn main_bar(&self) -> Option<usize> {
        self.bars.iter().position(|b| b.monitor.primary).or((!self.bars.is_empty()).then_some(0))
    }

    /// Whether dock `i` shows the tray icons and "^" button.
    pub(super) fn bar_has_tray(&self, i: usize) -> bool {
        bar_shows_tray(self.cfg.tray, self.main_bar(), i)
    }

    /// Redraws every dock that shows the tray.
    pub(super) fn redraw_tray_bars(&mut self) {
        for i in 0..self.bars.len() {
            if self.bar_has_tray(i) {
                self.redraw(i);
            }
        }
    }

    /// What dock `i` shows of the tray: its icons' pictures, and the "^"
    /// button (whether its flyout is open on this dock) when some are kept off it.
    pub(super) fn tray_scene(&mut self, i: usize) -> (Vec<Option<ID2D1Bitmap1>>, Option<bool>) {
        if !self.bar_has_tray(i) {
            return (Vec::new(), None);
        }
        let scale = self.bars[i].monitor.scale;
        let shown = self.tray_view.shown.clone();
        let cells = shown.iter().map(|ic| self.tray_bitmap(ic, scale)).collect();
        let open = self.flyout.as_ref().is_some_and(|f| f.flyout.kind == FlyoutKind::TrayOverflow && f.bar == i);
        (cells, (!self.tray_view.more.is_empty()).then_some(open))
    }

    /// Tells the receiver where the shown icons are, for apps that ask.
    /// When `bar` is given (e.g. a click or hover on another screen), its
    /// rects are reported so apps open their popups on that screen.
    pub(super) fn publish_tray_rects_for(&self, bar: Option<usize>) {
        let Some(t) = &self.tray else { return };
        let mut rects = Vec::new();
        let target = bar.filter(|&i| i < self.bars.len() && self.bar_has_tray(i)).or_else(|| self.main_bar());
        if let Some(i) = target {
            for (k, ic) in self.tray_view.shown.iter().enumerate() {
                rects.extend(self.bars[i].part_on_screen(BarHit::Tray(k)).map(|r| (ic.id, r)));
            }
        }
        if let Some(f) = self.flyout.as_ref().filter(|f| f.flyout.kind == FlyoutKind::TrayOverflow) {
            rects.extend(f.tray.iter().map(|ic| ic.id).zip(overflow_on_screen(f)));
        }
        t.set_rects(rects);
    }

    /// A click on dock `i`'s tray icon `k`.
    pub(super) fn click_tray(&mut self, i: usize, k: usize, msg: u32) {
        if let Some(icon) = self.tray_view.shown.get(k).cloned() {
            self.tray_click(i, &icon, msg);
        }
    }

    /// Passes a button message on an icon on dock `i` to its app as Windows does.
    fn tray_click(&mut self, i: usize, icon: &Icon, msg: u32) {
        let click = match msg {
            WM_LBUTTONDBLCLK => {
                self.tray_view.swallow_up = true;
                TrayClick::Double
            }
            WM_LBUTTONUP if std::mem::take(&mut self.tray_view.swallow_up) => return,
            WM_LBUTTONUP => TrayClick::Left,
            WM_RBUTTONUP => TrayClick::Right,
            _ => return,
        };
        self.tip.hide();
        if let Some(page) = sign_page(icon.id) {
            if click != TrayClick::Double {
                crate::controls::system::open(page);
            }
            return;
        }
        self.publish_tray_rects_for(Some(i));
        let silent = self.tray.as_ref().is_some_and(|t| t.is_silent(icon.id));
        if click != TrayClick::Right {
            super::winwatch::expect_app(super::tray::wide_handle(icon.hwnd));
        }
        if !post_click(icon, click, cursor()) {
            // Its app is gone without saying so.
            if let Some(t) = &self.tray {
                t.remove_window(icon.hwnd);
            }
            self.on_tray_changed();
        } else if silent {
            self.click_silent(i, icon, click);
        }
    }

    /// A click whose app hasn't said where clicks go: it is asked once more. A
    /// right click waits for the answer, a left one opens its program.
    fn click_silent(&mut self, bar: usize, icon: &Icon, click: TrayClick) {
        if let Some(t) = &self.tray {
            t.ask_silent();
        }
        let Some(i) = (bar < self.bars.len()).then_some(bar).or_else(|| self.main_bar()) else { return };
        if click == TrayClick::Right {
            self.tray_asked = Some(icon.id);
            if unsafe { SetTimer(Some(self.bars[i].hwnd), TIMER_TRAY_ASK, ANSWER_MS, None) } == 0 {
                self.on_tray_asked(i);
            }
        } else if click == TrayClick::Left {
            crate::controls::system::open(&icon.exe);
        }
    }

    /// The app of a right-clicked icon has had time to answer: its own menu,
    /// or ours when it said nothing.
    pub(super) fn on_tray_asked(&mut self, i: usize) {
        unsafe {
            let _ = KillTimer(Some(self.bars[i].hwnd), TIMER_TRAY_ASK);
        }
        let Some(id) = self.tray_asked.take() else { return };
        // As it is now: the answer may not have reached the view yet.
        let Some(t) = &self.tray else { return };
        let Some(icon) = t.snapshot().into_iter().find(|s| s.id == id) else { return };
        if icon.hwnd != 0 && icon.callback != 0 {
            self.publish_tray_rects_for(Some(i));
            post_click(&icon, TrayClick::Right, cursor());
            return;
        }
        let on_dock = self.tray_view.shown.iter().position(|s| s.id == id);
        let anchor = self.bars[i].part_on_screen(on_dock.map_or(BarHit::Chevron, BarHit::Tray));
        self.silent_menu(i, &icon, anchor);
    }

    /// "^": opens the flyout with the icons kept off the dock, or closes it.
    pub(super) fn toggle_overflow(&mut self, i: usize) {
        let kind = FlyoutKind::TrayOverflow;
        if let Some(f) = self.flyout.as_ref().filter(|f| f.flyout.kind == kind) {
            let same = f.bar == i;
            self.close_flyout();
            if same {
                return;
            }
        }
        self.sweep_tray();
        let last = self.last_close.as_ref().filter(|(_, b, _)| *b == i).map(|(k, _, t)| (k, *t));
        if !flyout::should_reopen(last, &kind, super::buttons::now_ms()) || self.tray_view.more.is_empty() {
            return;
        }
        let Some(anchor) = self.bars[i].part_on_screen(BarHit::Chevron) else { return };
        self.tip.hide();
        let icons = self.tray_view.more.clone();
        let size = flyout::overflow_size(icons.len());
        match Flyout::open(&self.dev, &self.theme, kind, anchor, &self.bars[i].monitor, self.side, size) {
            Ok(f) => {
                let open = OpenFlyout::tray(f, i, anchor, icons);
                self.draw_overflow(&open);
                open.flyout.show();
                self.replace_flyout(open);
                self.redraw(i);
                self.publish_tray_rects_for(Some(i));
            }
            Err(e) => log::debug(&format!("taskbar tray flyout failed: {e}")),
        }
    }

    fn draw_overflow(&mut self, f: &OpenFlyout) {
        let scale = f.flyout.scale();
        let pictures: Vec<Option<ID2D1Bitmap1>> = f.tray.iter().map(|ic| self.tray_bitmap(ic, scale)).collect();
        let cells = flyout::overflow_cells(f.tray.len());
        let res = f.flyout.draw(&self.dev, &self.text, &self.theme, |p| {
            for (c, bmp) in cells.iter().zip(&pictures) {
                if let Some(bmp) = bmp {
                    p.crisp_image(bmp, centred(*c, TRAY_ICON));
                }
            }
        });
        if let Err(e) = res {
            log::debug(&format!("taskbar tray flyout draw failed: {e}"));
        }
    }

    /// Keeps an open "^" flyout in step with the icons.
    pub(super) fn refresh_overflow(&mut self) {
        let Some(f) = self.flyout.as_ref().filter(|f| f.flyout.kind == FlyoutKind::TrayOverflow) else { return };
        // The same icons, in any order: drawn again in place (a drag in it
        // goes on).
        let ids = |v: &[Icon]| v.iter().map(|i| i.id).collect::<HashSet<_>>();
        if self.tray_view.more.is_empty() {
            self.close_flyout();
        } else if f.tray.len() == self.tray_view.more.len() && ids(&f.tray) == ids(&self.tray_view.more) {
            let mut open = self.flyout.take();
            if let Some(o) = open.as_mut() {
                o.tray = self.tray_view.more.clone();
                self.draw_overflow(o);
            }
            self.flyout = open;
        } else {
            // Icons came or went: the flyout takes its new size.
            let bar = f.bar;
            self.close_flyout();
            self.last_close = None;
            self.toggle_overflow(bar);
        }
    }

    /// The open flyout lost the focus, or Esc was pressed: it closes. The "^"
    /// flyout stays while the menu of an icon in it is open, as Windows'
    /// does, and the dock with it (#142).
    pub(super) fn on_flyout_left(&mut self) {
        let Some(f) = self.flyout.as_ref() else { return };
        let hwnd = f.flyout.hwnd;
        if self.tray_menu_open() && unsafe { SetTimer(Some(hwnd), TIMER_TRAY_MENU, TRAY_MENU_MS, None) } != 0 {
            return;
        }
        self.close_flyout();
    }

    /// Looks whether that menu has gone.
    pub(super) fn on_tray_menu_timer(&mut self) {
        let Some(hwnd) = self.flyout.as_ref().map(|f| f.flyout.hwnd) else { return };
        // Clicked again, it has the focus and closes by losing it.
        let focused = unsafe { GetForegroundWindow() } == hwnd;
        if !focused && self.tray_menu_open() {
            return;
        }
        unsafe {
            let _ = KillTimer(Some(hwnd), TIMER_TRAY_MENU);
        }
        if !focused {
            self.close_flyout();
        }
    }

    fn tray_menu_open(&self) -> bool {
        let Some(f) = self.flyout.as_ref().filter(|f| f.is_overflow()) else { return false };
        let (Some(at), Some(b), Some(r)) = (self.tray_menu, self.bars.get(f.bar), rect_of(f.flyout.hwnd)) else { return false };
        waits_for_menu(super::buttons::now_ms().saturating_sub(at), || menu_against(r, b.monitor.rect))
    }

    /// A button message in the "^" flyout (client px).
    pub(super) fn overflow_click(&mut self, msg: u32, lp: windows::Win32::Foundation::LPARAM) {
        let Some(f) = self.flyout.as_ref() else { return };
        let bar = f.bar;
        let (px, py) = point(lp);
        let (x, y) = f.flyout.to_dip(px, py);
        let cells = flyout::overflow_cells(f.tray.len());
        if let Some(icon) = flyout::menu_hit(&cells, x, y).and_then(|k| f.tray.get(k).cloned()) {
            self.tray_menu = (msg == WM_RBUTTONUP).then(super::buttons::now_ms);
            self.tray_click(bar, &icon, msg);
        }
    }

    /// The pointer has rested on an icon in the "^" flyout: its tip, and the
    /// hover its app may want, as for the icons on the dock (#177).
    pub(super) fn on_overflow_hover(&mut self) {
        let Some(f) = self.flyout.as_ref().filter(|f| f.is_overflow()) else { return };
        let Some(RowHit::Open(k)) = f.hover else { return };
        let (Some(icon), Some(anchor)) = (f.tray.get(k).cloned(), overflow_on_screen(f).get(k).copied()) else { return };
        let bar = f.bar;
        let Some(mon) = self.bars.get(bar).map(|b| b.monitor.clone()) else { return };
        self.publish_tray_rects_for(Some(bar));
        post_click(&icon, TrayClick::Hover, cursor());
        self.tip.show(&self.dev, &self.text, &self.theme, &icon.tip, anchor, &mon, self.side);
        self.tip.names_icon(icon.id, icon.tip);
    }

    /// The icons were read again: a tip up over one of them says its app's
    /// new text at once, not only when the pointer comes back. The app gets
    /// no other hover for it.
    pub(super) fn update_tray_tip(&mut self) {
        if self.tip.icon().is_none() {
            return;
        }
        let under = self.tray_icon_under_pointer();
        let more = self.flyout.as_ref().filter(|f| f.is_overflow());
        let icons = more.map_or(&self.tray_view.shown, |f| &f.tray);
        let Some((id, text)) = tip_news(self.tip.icon(), under.as_ref().map(|u| u.0), icons) else { return };
        let Some((_, anchor, mon)) = under.filter(|_| !text.is_empty()) else { return self.tip.hide() };
        self.tip.update(&self.dev, &self.text, &self.theme, &text, anchor, &mon, self.side);
        self.tip.names_icon(id, text);
    }

    /// The tray icon the pointer is on now, and where it is on which screen:
    /// in an open "^" flyout, or else on the dock. `hover` only has its
    /// number, which another icon may have by now.
    fn tray_icon_under_pointer(&self) -> Option<(TrayId, RectI, MonitorInfo)> {
        let (x, y) = cursor();
        if let Some(f) = self.flyout.as_ref().filter(|f| f.is_overflow()) {
            let win = rect_of(f.flyout.hwnd)?;
            let (x, y) = f.flyout.to_dip(x - win.left, y - win.top);
            let k = flyout::menu_hit(&flyout::overflow_cells(f.tray.len()), x, y)?;
            return Some((f.tray.get(k)?.id, overflow_on_screen(f).get(k).copied()?, self.bars.get(f.bar)?.monitor.clone()));
        }
        let (key, _) = self.hover?;
        let bar = self.bars.iter().find(|b| b.hwnd.0 as isize == key)?;
        let win = rect_of(bar.hwnd)?;
        let Some(part @ BarHit::Tray(k)) = bar.hit(x - win.left, y - win.top) else { return None };
        Some((self.tray_view.shown.get(k)?.id, bar.part_on_screen(part)?, bar.monitor.clone()))
    }

    /// The volume changed: a tip up over the speaker says the new level at
    /// once, not only when the pointer comes back (#60).
    pub(super) fn update_sound_tip(&mut self, volume: Option<(f32, bool)>) {
        let Some((key, BarHit::Sound)) = self.hover else { return };
        if !self.tip.is_shown() {
            return;
        }
        let Some(i) = self.bars.iter().position(|b| b.hwnd.0 as isize == key) else { return };
        let Some(anchor) = self.bars[i].part_on_screen(BarHit::Sound) else { return };
        let mon = self.bars[i].monitor.clone();
        let words = if volume.is_some() { sound_words(volume) } else { sound_tip() };
        self.tip.update(&self.dev, &self.text, &self.theme, &words, anchor, &mon, self.side);
    }

    /// The pointer has rested on a part of dock `i`: its tip (and, on a tray
    /// icon, the hover its app may want).
    pub(super) fn on_bar_hover(&mut self, i: usize) {
        let key = self.bars[i].hwnd.0 as isize;
        let Some(part) = self.hover.filter(|(h, _)| *h == key).map(|(_, p)| p) else { return };
        if self.flyout.is_some() || self.press.is_some() {
            return;
        }
        if let BarHit::Task(g) = part
            && self.show_peek(i, g)
        {
            return;
        }
        let mut icon = None;
        let text = match part {
            BarHit::Tray(k) => match self.tray_view.shown.get(k).cloned() {
                Some(ic) => {
                    self.publish_tray_rects_for(Some(i));
                    post_click(&ic, TrayClick::Hover, cursor());
                    icon = Some(ic.id);
                    ic.tip
                }
                None => String::new(),
            },
            BarHit::Task(g) => self.task_tip(i, g),
            BarHit::Clock => clock::long_date(),
            BarHit::Start => tr("Start").into(),
            BarHit::Search => tr("Search").into(),
            BarHit::Chevron => tr("Show hidden icons").into(),
            BarHit::More => tr("More apps").into(),
            BarHit::Bin => tr("Recycle Bin").into(),
            BarHit::Mic => match (&self.tray_view.mic_use, self.mic) {
                (_, Some(true)) => tr("Microphone is muted").into(),
                (Some(who), _) if !who.is_empty() => who.clone(),
                (Some(_), _) => tr("Microphone in use").into(),
                _ => tr("Microphone").into(),
            },
            BarHit::Lang => tr("Keyboard language").into(),
            BarHit::Battery => String::new(),
            // While its speed shows, that is the tip.
            BarHit::Net if self.speed.as_ref().is_some_and(|s| !s.in_menu) => return,
            BarHit::Net => self.speed_tip(None),
            BarHit::Sound => sound_tip(),
            BarHit::Quick => tr("Quick settings").into(),
            BarHit::Desktop => tr("Show desktop").into(),
        };
        let Some(anchor) = self.bars[i].part_on_screen(part) else { return };
        let mon = self.bars[i].monitor.clone();
        self.tip.show(&self.dev, &self.text, &self.theme, &text, anchor, &mon, self.side);
        if let Some(id) = icon {
            self.tip.names_icon(id, text);
        }
    }
}

/// Where an open "^" flyout's icons are (screen px); none if its window is gone.
fn overflow_on_screen(f: &OpenFlyout) -> Vec<RectI> {
    let mut win = RECT::default();
    if unsafe { GetWindowRect(f.flyout.hwnd, &mut win) }.is_err() {
        return Vec::new();
    }
    let px = |v: f32| (v * f.flyout.scale()).round() as i32;
    let cells = flyout::overflow_cells(f.tray.len());
    cells.iter().map(|c| f.flyout.shown_at(*c)).map(|c| RectI { left: win.left + px(c.x), top: win.top + px(c.y), right: win.left + px(c.x + c.w), bottom: win.top + px(c.y + c.h) }).collect()
}

/// "Volume 45%", or "Muted".
fn sound_tip() -> String {
    sound_words(crate::controls::audio::Audio::new().ok().and_then(|a| a.volume()))
}

/// The speaker tip's words for a level and mute.
fn sound_words(volume: Option<(f32, bool)>) -> String {
    match volume {
        Some((_, true)) => tr("Muted").into(),
        Some((level, false)) => format!("{} {}%", tr("Volume"), (level * 100.0).round() as u8),
        None => tr("Sound").into(),
    }
}

/// What the tip that is `up` (whose icon it names, and its words) has to say
/// now that the icons were read again; `None` when that is nothing new. The
/// icon is known by its id, as others come and go beside it. No words take
/// the tip down, and so does an icon that is gone or no longer the one
/// `under` the pointer.
fn tip_news<I>(up: Option<(TrayId, &str)>, under: Option<TrayId>, icons: &[TrayIcon<I>]) -> Option<(TrayId, String)> {
    let (id, said) = up?;
    let now = icons.iter().find(|i| i.id == id && under == Some(id)).map_or("", |i| i.tip.as_str());
    (now != said).then(|| (id, now.to_string()))
}

/// How often an icon's open menu is looked for.
const TRAY_MENU_MS: u32 = 150;
/// How long an app gets to say where its clicks go (WhatsApp takes 60 ms).
const ANSWER_MS: u32 = 250;
/// How long an app may take to put up its menu.
const MENU_COMES_MS: u64 = 700;

/// Whether the "^" flyout stays, `since` ms after a right click in it.
fn waits_for_menu(since: u64, open: impl FnOnce() -> bool) -> bool {
    since < MENU_COMES_MS || open()
}

/// Whether dock `i` shows the tray icons and "^" button.
pub(super) fn bar_shows_tray(mode: BarMonitors, main: Option<usize>, i: usize) -> bool {
    match mode {
        BarMonitors::All => true,
        BarMonitors::Primary => main == Some(i),
    }
}

/// Whether Windows' own "microphone in use" icon leaves the dock's tray:
/// when the dock's mic is off in Settings (no mic shows at all), or when
/// the dock's own mic button already says it.
fn hides_windows_mic(dock_mic: bool, own_button: bool) -> bool {
    !dock_mic || own_button
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_speaker_tip_says_the_level_or_muted() {
        assert_eq!(sound_words(Some((0.45, false))), "Volume 45%");
        assert_eq!(sound_words(Some((0.45, true))), "Muted");
        assert_eq!(sound_words(None), "Sound");
    }

    fn saying(uid: u32, tip: &str) -> TrayIcon<u8> {
        TrayIcon { id: TrayId::Window(1, uid), hwnd: 1, uid, callback: 0, icon: None, tip: tip.into(), hidden: false, version: 0, exe: String::new() }
    }

    #[test]
    fn an_open_tip_says_its_icons_new_text() {
        let id = TrayId::Window(1, 7);
        let icons = [saying(6, "Chat"), saying(7, "processor 41%")];
        assert_eq!(tip_news(Some((id, "processor 36%")), Some(id), &icons), Some((id, "processor 41%".into())));
    }

    #[test]
    fn an_open_tip_is_left_alone_while_its_icons_text_is_the_same() {
        let id = TrayId::Window(1, 7);
        // Another app's new text is none of its business.
        let icons = [saying(6, "Chat: 1 new"), saying(7, "processor 36%")];
        assert_eq!(tip_news(Some((id, "processor 36%")), Some(id), &icons), None);
    }

    #[test]
    fn an_open_tip_follows_its_icon_as_others_come_and_go() {
        let id = TrayId::Window(1, 7);
        let said = Some((id, "processor 36%"));
        let first = [saying(7, "processor 41%"), saying(6, "Chat")];
        let last = [saying(6, "Chat"), saying(5, "Mail"), saying(7, "processor 41%")];
        assert_eq!(tip_news(said, Some(id), &first), Some((id, "processor 41%".into())));
        assert_eq!(tip_news(said, Some(id), &last), Some((id, "processor 41%".into())));
    }

    #[test]
    fn an_open_tip_goes_when_its_icon_has_no_text_or_is_gone() {
        let id = TrayId::Window(1, 7);
        let said = Some((id, "processor 36%"));
        assert_eq!(tip_news(said, Some(id), &[saying(6, "Chat"), saying(7, "")]), Some((id, String::new())));
        assert_eq!(tip_news(said, Some(id), &[saying(6, "Chat")]), Some((id, String::new())));
    }

    #[test]
    fn an_open_tip_goes_when_its_icon_moved_away_from_the_pointer() {
        let id = TrayId::Window(1, 7);
        let said = Some((id, "processor 36%"));
        let icons = [saying(6, "Chat"), saying(7, "processor 41%")];
        assert_eq!(tip_news(said, Some(TrayId::Window(1, 6)), &icons), Some((id, String::new())), "another icon is there now");
        assert_eq!(tip_news(said, None, &icons), Some((id, String::new())), "no icon is there");
    }

    #[test]
    fn a_new_text_opens_no_tip() {
        assert_eq!(tip_news(None, Some(TrayId::Window(1, 7)), &[saying(7, "processor 41%")]), None);
    }

    #[test]
    fn windows_mic_icon_is_hidden_when_the_dock_mic_is_off() {
        // Off in Settings: no mic of any kind on the dock.
        assert!(hides_windows_mic(false, false));
        // On, with its own button: that button says it.
        assert!(hides_windows_mic(true, true));
        // On, but this PC has no mic button: Windows' sign stays.
        assert!(!hides_windows_mic(true, false));
    }

    #[test]
    fn the_flyout_stays_while_an_icons_menu_comes_and_is_open() {
        assert!(waits_for_menu(50, || false), "the menu is on its way");
        assert!(waits_for_menu(60_000, || true), "as long as it is open");
        assert!(!waits_for_menu(MENU_COMES_MS, || false), "none came, or it has gone");
    }

    #[test]
    fn tray_shows_only_on_main_screen_or_on_every_screen() {
        assert!(bar_shows_tray(BarMonitors::Primary, Some(0), 0));
        assert!(!bar_shows_tray(BarMonitors::Primary, Some(0), 1));
        assert!(bar_shows_tray(BarMonitors::Primary, Some(1), 1));
        assert!(!bar_shows_tray(BarMonitors::Primary, Some(1), 0));
        assert!(!bar_shows_tray(BarMonitors::Primary, None, 0));
        assert!(bar_shows_tray(BarMonitors::All, Some(0), 0));
        assert!(bar_shows_tray(BarMonitors::All, Some(0), 1));
        assert!(bar_shows_tray(BarMonitors::All, Some(1), 0));
    }
}
