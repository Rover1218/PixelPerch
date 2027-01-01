//! Our own Alt+Tab: the open windows glide past as live pictures, the chosen
//! one large in the middle and lit in its app's colour; when Alt is let go
//! its picture flies to where the window is. Off until chosen in Settings.
//!
//! `keys` takes the keys on a thread of its own and tells a hidden window of
//! ours. The windows are shown on a second one over the whole screen, made
//! anew each time: the cards are pieces the compositor moves (`face`), and
//! Windows itself draws the live pictures (DWM thumbnails) over them. It never
//! takes the focus.

mod carousel;
mod face;
mod keys;

pub use keys::task_view_in_front;

use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Once};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::Instant;

use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{MONITOR_DEFAULTTONEAREST, MonitorFromWindow};
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::VK_MENU;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, HWND_MESSAGE, HWND_TOPMOST, IDC_ARROW, KillTimer, LoadCursorW, MA_NOACTIVATE, PostMessageW, RegisterClassExW, SWP_NOACTIVATE, SWP_NOMOVE,
    SWP_NOSIZE, SWP_SHOWWINDOW, SetTimer, SetWindowPos, WINDOW_EX_STYLE, WM_LBUTTONUP, WM_MBUTTONUP, WM_MOUSEACTIVATE, WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_TIMER, WNDCLASSEXW, WS_EX_NOACTIVATE, WS_EX_NOREDIRECTIONBITMAP,
    LWA_ALPHA, SetLayeredWindowAttributes, WM_SYSCHAR, WM_SYSKEYDOWN, WM_SYSKEYUP, WS_EX_LAYERED, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
};
use windows::core::{PCWSTR, Result, w};

use self::carousel::{Row, Spot, card_size, distance, picture, spot};
use self::face::{Face, Look, Tools, near};
use self::keys::{Keys, Says};
use crate::config::{Config, Opens, Theme};
use crate::events::{WM_APP_FRAME, WM_APP_SWITCH};
use crate::layout::RectF;
use crate::log;
use crate::monitors::{self, MonitorInfo};
use crate::render::device::{NEXT_REST_MS, RESTS, RenderDevice};
use crate::render::image::upload_pbgra;
use crate::render::cards::Cards;
use crate::taskbar::launcher::scenery::shade_of;
use crate::taskbar::icon_helper::icon_pixels_aside;
use crate::taskbar::peek::{Thumb, fitted};
use crate::taskbar::{icons, pins, winwatch};
use crate::ui::glide::Frames;
use crate::window::overlay::set_click_through;
use crate::ui::painter::TextCache;

const CLASS: PCWSTR = w!("PixelPerchSwitcher");
/// A quick Alt+Tab only changes windows: nothing shows before this (ms).
const SHOW_AFTER_MS: u32 = 90;
const TIMER_SHOW: usize = 1;
/// Looks whether Alt is still down: its letting go can get lost.
const TIMER_WATCH: usize = 2;
const WATCH_MS: u32 = 120;
/// It has been closed for a while: its memory goes back to Windows.
const TIMER_REST: usize = 3;
const REST_AFTER_MS: u32 = 8_000;
/// How long the row takes to spread out, and the picture to fly home (s).
const OPEN_S: f32 = 0.22;
const HOME_S: f32 = 0.12;
/// A window that takes long to come is waited for this long, its picture in
/// its place (s).
const HOME_MOST_S: f32 = 0.45;
const ICON_PX: i32 = 64;
/// A picture smaller than this (px) is of a minimised window's title only.
const LEAST_PICTURE: f32 = 170.0;

/// A `Look` as read: whose, how large, and its pixels.
type Read = (String, Option<(u32, u32, Vec<u8>)>);
/// `WM_APP_SWITCH`'s wParam for icons that were read.
const ICONS_READ: usize = 100;

/// One window.
struct Item {
    hwnd: isize,
    title: String,
    icon: String,
    thumb: Option<Thumb>,
    /// Its picture's own size (px).
    size: (f32, f32),
    /// Its card, while it is in sight.
    face: Option<Face>,
}

/// The chosen picture on its way to its window.
struct Home {
    chosen: usize,
    since: Instant,
    from: RectF,
    to: RectF,
    /// The window is in front.
    came: Arc<AtomicBool>,
}

/// The windows as they show.
struct Show {
    hwnd: HWND,
    /// Dropped before the window they are on.
    items: Vec<Item>,
    cards: Cards,
    /// With surfaces of its own: they go with it.
    dev: RenderDevice,
    monitor: MonitorInfo,
    frames: Option<Frames>,
    last_frame: Instant,
    since: Instant,
    home: Option<Home>,
    /// The window whose card is in front of the others.
    nearest: Option<usize>,
    /// Where the pointer was last (DIP), once it has moved here.
    pointer: Option<(f32, f32)>,
}

impl Drop for Show {
    fn drop(&mut self) {
        self.frames = None;
        self.items.clear();
        unsafe {
            let _ = DestroyWindow(self.hwnd);
        }
    }
}

struct Switcher {
    /// Dropped first: no key comes after it.
    keys: Option<Keys>,
    inbox: HWND,
    dev: RenderDevice,
    theme: Theme,
    text: TextCache,
    /// By their source; `None` while one is being read in the background.
    icons: HashMap<String, Option<Look>>,
    news: (Sender<Read>, Receiver<Read>),
    /// The windows Alt+Tab goes through now, the front one first.
    list: Vec<(isize, String, String)>,
    row: Row,
    show: Option<Show>,
    /// How often its memory is still to be given back.
    rests_left: u32,
    /// The administrator's window that ours came in front of, by the way of
    /// Windows' own Alt+Tab: it has the keyboard again if nothing is chosen.
    before: Option<isize>,
    /// Whether a window keeps its keys from us.
    keeps_keys: fn(isize) -> bool,
}

impl Drop for Switcher {
    fn drop(&mut self) {
        self.keys = None;
        self.show = None;
        unsafe {
            let _ = DestroyWindow(self.inbox);
        }
    }
}

thread_local! {
    static SWITCHER: RefCell<Option<Switcher>> = const { RefCell::new(None) };
}

/// Starts, changes or stops it to match the settings.
pub fn sync(cfg: &Config, dev: &RenderDevice) {
    let on = cfg.general.alt_tab == Opens::PixelPerch;
    let done = SWITCHER.with(|s| {
        let Ok(mut s) = s.try_borrow_mut() else { return false };
        match (s.as_mut(), on) {
            (Some(now), true) => {
                now.dev = dev.clone();
                now.theme = cfg.active_theme().clone();
                // Its pictures belong to the device they were made with.
                now.icons.clear();
            }
            (None, true) => {
                *s = Switcher::start(cfg, dev).inspect_err(|e| log::debug(&format!("alt+tab: {e}"))).ok();
            }
            (_, false) => *s = None,
        }
        true
    });
    if !done {
        log::debug("alt+tab: busy as the settings changed");
    }
}

/// Ends it, before the app does: what it holds can't be given back once
/// Windows takes the app down.
pub fn stop() {
    SWITCHER.with(|s| {
        if let Ok(mut s) = s.try_borrow_mut() {
            *s = None;
        }
    });
}

fn register_class() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| unsafe {
        let Ok(instance) = GetModuleHandleW(None) else { return };
        let wc = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(wndproc),
            hInstance: instance.into(),
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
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
    // It can have the keyboard (`take_over`), but Alt opens no menu here.
    if matches!(msg, WM_SYSKEYDOWN | WM_SYSKEYUP | WM_SYSCHAR) {
        return LRESULT(0);
    }
    let ours = matches!(msg, WM_APP_SWITCH | WM_APP_FRAME | WM_TIMER | WM_LBUTTONUP | WM_MBUTTONUP | WM_MOUSEMOVE | WM_MOUSEWHEEL);
    if ours {
        let done = SWITCHER.with(|s| match s.try_borrow_mut() {
            Ok(mut s) => {
                if let Some(s) = s.as_mut() {
                    s.on_message(msg, wp, lp);
                }
                true
            }
            Err(_) => false,
        });
        if !done && matches!(msg, WM_APP_SWITCH | WM_APP_FRAME) {
            // Busy with the last one: again, after it.
            unsafe {
                let _ = PostMessageW(Some(hwnd), msg, wp, lp);
            }
        }
        return LRESULT(0);
    }
    unsafe { DefWindowProcW(hwnd, msg, wp, lp) }
}

fn ease(t: f32) -> f32 {
    1.0 - (1.0 - t.clamp(0.0, 1.0)).powi(3)
}

/// Puts the window in front first: one that is always on top comes before it
/// in Windows' order. False when it isn't in the list (the desktop).
fn front_first(list: &mut [(isize, String, String)], front: Option<isize>) -> bool {
    let Some(i) = front.and_then(|f| list.iter().position(|(h, ..)| *h == f)) else { return false };
    list[..=i].rotate_right(1);
    true
}

/// Whether the picture that left `since` seconds ago can go: it is there, and
/// so is its window, or that takes too long.
fn is_home(since: f32, came: bool) -> bool {
    since >= HOME_MOST_S || (came && since >= HOME_S)
}

fn between(a: RectF, b: RectF, t: f32) -> RectF {
    let m = |a: f32, b: f32| a + (b - a) * t;
    RectF { x: m(a.x, b.x), y: m(a.y, b.y), w: m(a.w, b.w), h: m(a.h, b.h) }
}

impl Switcher {
    fn start(cfg: &Config, dev: &RenderDevice) -> std::result::Result<Switcher, String> {
        register_class();
        let inbox = unsafe {
            GetModuleHandleW(None).and_then(|m| CreateWindowExW(WINDOW_EX_STYLE(0), CLASS, w!("PixelPerch Alt+Tab"), WS_POPUP, 0, 0, 0, 0, Some(HWND_MESSAGE), None, Some(m.into()), None))
        }
        .map_err(|e| e.to_string())?;
        let mut s = Switcher { keys: None, inbox, dev: dev.clone(), theme: cfg.active_theme().clone(), text: TextCache::default(), icons: HashMap::new(), news: channel(), list: Vec::new(), row: Row::default(), show: None, rests_left: 0, before: None, keeps_keys: winwatch::is_administrators };
        s.keys = Some(Keys::start(inbox)?);
        Ok(s)
    }

    fn on_message(&mut self, msg: u32, wp: WPARAM, lp: LPARAM) {
        match msg {
            WM_APP_SWITCH if wp.0 == ICONS_READ => self.take_icons(),
            WM_APP_SWITCH => {
                if let Some(says) = Says::from_id(wp.0) {
                    self.on_key(says);
                }
            }
            WM_APP_FRAME => self.on_frame(),
            WM_TIMER if wp.0 == TIMER_SHOW => {
                self.stop_timer(TIMER_SHOW);
                if !self.list.is_empty() && self.show.is_none() {
                    self.open();
                }
            }
            WM_TIMER if wp.0 == TIMER_REST => {
                self.stop_timer(TIMER_REST);
                if self.show.is_none() && self.rests_left > 0 {
                    self.dev.rest();
                    self.rests_left -= 1;
                    self.rest_in(NEXT_REST_MS);
                }
            }
            WM_TIMER if wp.0 == TIMER_WATCH => {
                if !keys::is_down(VK_MENU) {
                    self.finish();
                } else if let Some(s) = self.show.as_ref().filter(|_| self.before.is_some() && keys::windows_own_in_front()) {
                    // On its way out it came to the front once more.
                    winwatch::come_to_front(s.hwnd);
                }
            }
            WM_LBUTTONUP | WM_MBUTTONUP | WM_MOUSEMOVE => {
                let at = (f32::from(lp.0 as u16 as i16), f32::from((lp.0 >> 16) as u16 as i16));
                if msg == WM_MOUSEMOVE {
                    self.on_pointer(at);
                } else {
                    self.on_click(at, msg == WM_MBUTTONUP);
                }
            }
            // Already chosen: the wheel may still be turning.
            WM_MOUSEWHEEL if self.list.is_empty() => {}
            WM_MOUSEWHEEL => {
                let away = ((wp.0 >> 16) & 0xFFFF) as i16 > 0;
                self.row.go(if away { -1 } else { 1 }, self.list.len());
                self.beat();
            }
            _ => {}
        }
    }

    fn rest_in(&self, ms: u32) {
        unsafe {
            SetTimer(Some(self.inbox), TIMER_REST, ms, None);
        }
    }

    fn stop_timer(&self, id: usize) {
        unsafe {
            let _ = KillTimer(Some(self.inbox), id);
        }
    }

    fn on_key(&mut self, says: Says) {
        match says {
            Says::Next | Says::Back => {
                let by = if says == Says::Next { 1 } else { -1 };
                // One that is on its way home is out of the way at once.
                if self.show.as_ref().is_some_and(|s| s.home.is_some()) {
                    self.show = None;
                }
                if self.list.is_empty() {
                    self.begin(by, winwatch::foreground());
                } else {
                    self.row.go(by, self.list.len());
                    self.beat();
                }
            }
            Says::CloseIt => self.close_chosen(self.row.chosen(self.list.len())),
            Says::Cancel => self.leave(),
            Says::Done => self.finish(),
            Says::Instead => self.take_over(1),
            Says::InsteadBack => self.take_over(-1),
        }
    }

    /// Windows' own Alt+Tab has opened over an administrator's window, which
    /// keeps its keys from us. Once ours is in front that one goes, without
    /// changing windows, and the keys come here.
    fn take_over(&mut self, by: i32) {
        if !self.list.is_empty() || self.show.is_some() {
            return;
        }
        // Opened over any other window it was asked for in a way we leave to
        // Windows: by another program's keys, say.
        let keeps = self.keeps_keys;
        let Some(front) = winwatch::topmost_task(&winwatch::enum_tasks(), keeps).filter(|h| keeps(*h)) else { return };
        self.begin(by, Some(front));
        self.stop_timer(TIMER_SHOW);
        if !self.list.is_empty() {
            self.open();
        }
        let Some(hwnd) = self.show.as_ref().map(|s| s.hwnd) else { return self.end() };
        // Let go already: Windows has changed windows by itself.
        if !keys::is_down(VK_MENU) {
            self.end();
            self.show = None;
            return;
        }
        self.before = Some(front);
        keys::taken();
        winwatch::come_to_front(hwnd);
    }

    /// Alt+Tab was pressed in window `front`: which windows there are, and the
    /// one before this.
    fn begin(&mut self, by: i32, front: Option<isize>) {
        self.list = winwatch::enum_tasks()
            .into_iter()
            .map(|t| {
                let icon = Some(pins::entry_for_window(&t)).filter(|e| !e.is_empty()).unwrap_or_else(|| icons::window_source(t.hwnd));
                (t.hwnd, t.title, icon)
            })
            .collect();
        if self.list.is_empty() {
            return;
        }
        self.read_icons();
        let in_list = front_first(&mut self.list, front);
        self.row = Row::default();
        // From the desktop the first window is the one before.
        self.row.go(if in_list || by < 0 { by } else { 0 }, self.list.len());
        unsafe {
            SetTimer(Some(self.inbox), TIMER_SHOW, SHOW_AFTER_MS, None);
            SetTimer(Some(self.inbox), TIMER_WATCH, WATCH_MS, None);
        }
    }

    /// The windows come on screen.
    fn open(&mut self) {
        let front = winwatch::foreground().map(|h| unsafe { MonitorFromWindow(HWND(h as *mut _), MONITOR_DEFAULTTONEAREST) });
        let Some(monitor) = front.and_then(monitors::info_for).or_else(monitors::cursor_monitor) else { return };
        match Show::new(&self.dev, &self.theme, monitor, &self.list) {
            Ok(s) => {
                self.show = Some(s);
                self.rests_left = RESTS;
                self.rest_in(REST_AFTER_MS);
            }
            Err(e) => return log::debug(&format!("alt+tab: {e}")),
        }
        self.draw(false);
        if let Some(s) = &self.show {
            unsafe {
                let _ = SetWindowPos(s.hwnd, Some(HWND_TOPMOST), 0, 0, 0, 0, SWP_SHOWWINDOW | SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
            }
            if let Err(e) = s.cards.come() {
                log::debug(&format!("alt+tab: {e}"));
            }
        }
        self.beat();
    }

    fn beat(&mut self) {
        if let Some(s) = self.show.as_mut().filter(|s| s.frames.is_none()) {
            s.last_frame = Instant::now();
            s.frames = Some(Frames::start(s.hwnd.0 as isize, WM_APP_FRAME));
        }
    }

    fn on_frame(&mut self) {
        let Some(s) = self.show.as_mut() else { return };
        let dt = s.last_frame.elapsed().as_secs_f32();
        s.last_frame = Instant::now();
        if s.home.as_ref().is_some_and(|h| is_home(h.since.elapsed().as_secs_f32(), h.came.load(Ordering::Acquire))) {
            // Its window is where the picture is now.
            self.show = None;
            return;
        }
        self.row.step(dt);
        let moving = self.row.is_moving() || s.home.is_some() || s.since.elapsed().as_secs_f32() < OPEN_S;
        self.draw(!moving);
        if let Some(s) = self.show.as_mut() {
            match &s.frames {
                Some(f) if moving => f.done(),
                _ => s.frames = None,
            }
        }
    }

    /// Reads the icons not seen yet, on a thread of its own: some take long,
    /// and the row would stand still meanwhile.
    fn read_icons(&mut self) {
        let mut missing: Vec<String> = Vec::new();
        for (.., source) in &self.list {
            if !self.icons.contains_key(source) {
                self.icons.insert(source.clone(), None);
                missing.push(source.clone());
            }
        }
        if missing.is_empty() {
            return;
        }
        let (tx, inbox) = (self.news.0.clone(), self.inbox.0 as isize);
        std::thread::spawn(move || {
            unsafe {
                let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
            }
            for source in missing {
                let read = icon_pixels_aside(&source, ICON_PX);
                if tx.send((source, read)).is_err() {
                    return;
                }
                unsafe {
                    let _ = PostMessageW(Some(HWND(inbox as *mut _)), WM_APP_SWITCH, WPARAM(ICONS_READ), LPARAM(0));
                }
            }
        });
    }

    fn take_icons(&mut self) {
        let read: Vec<Read> = self.news.1.try_iter().collect();
        for (source, icon) in read {
            let look = icon.map(|(w, h, px)| (upload_pbgra(&self.dev, w, h, &px).ok(), shade_of(&px))).unwrap_or_default();
            // Its cards are drawn anew, with it.
            for item in self.show.iter_mut().flat_map(|s| &mut s.items).filter(|i| i.icon == source) {
                item.face = None;
            }
            self.icons.insert(source, Some(look));
        }
        let still = self.show.as_ref().is_some_and(|s| s.frames.is_none());
        self.draw(still);
    }

    /// Where the cards are now, those furthest away first.
    fn spots(&self) -> Vec<(usize, f32, Spot)> {
        let Some(s) = &self.show else { return Vec::new() };
        let open = ease(s.since.elapsed().as_secs_f32() / OPEN_S);
        let n = s.items.len();
        let flip = if crate::i18n::rtl() { -1.0 } else { 1.0 };
        let mut out: Vec<(usize, f32, Spot)> = (0..n)
            .map(|i| {
                let d = distance(i, self.row.pos, n) * flip;
                (i, d, spot(d, s.card(), s.middle(), open))
            })
            .filter(|(_, _, c)| c.shows > 0.01)
            .collect();
        out.sort_by(|a, b| b.1.abs().total_cmp(&a.1.abs()));
        out
    }

    /// Puts everything where it is now; `still` once nothing moves any more.
    fn draw(&mut self, still: bool) {
        let spots = self.spots();
        let Some(s) = self.show.as_mut() else { return };
        let home = s.home.as_ref().map(|h| (h.chosen, ease(h.since.elapsed().as_secs_f32() / HOME_S)));
        s.place_pictures(&spots, home);
        // On the way home the cards only fade, with all the rest.
        if home.is_some() {
            return;
        }
        let dev = s.dev.clone();
        let tools = Tools { dev: &dev, text: &self.text, theme: &self.theme, scale: s.monitor.scale };
        let pointed = s.pointed(&spots);
        if let Err(e) = s.place_cards(&tools, &spots, &self.icons, still).and_then(|_| s.point(pointed)) {
            log::debug(&format!("alt+tab draw failed: {e}"));
        }
    }

    /// Alt was let go: the chosen window comes, and its picture flies there.
    fn finish(&mut self) {
        let n = self.list.len();
        let chosen = self.row.chosen(n);
        let Some((hwnd, ..)) = self.list.get(chosen).cloned() else { return self.leave() };
        let from = self.spots().into_iter().find(|(i, ..)| *i == chosen).map(|(.., c)| c);
        self.end();
        self.before = None;
        let window = HWND(hwnd as *mut _);
        // A game that takes the whole screen must find nothing of ours on it, or
        // it minimises itself again: no flight there.
        if winwatch::is_fullscreen_window(window) || winwatch::comes_back_fullscreen(window) {
            self.show = None;
            return winwatch::activate(hwnd);
        }
        // Asked before the window is told to come: one that was minimised is
        // anywhere while it is on its way.
        let place = winwatch::seen_rect(window, self.show.as_ref().and_then(|s| s.items.get(chosen)).map(|i| i.size).unwrap_or_default());
        // The window comes meanwhile: some take long, and nothing here waits.
        let came = winwatch::activate_aside(hwnd);
        let Some(s) = self.show.as_mut() else { return };
        let (Some(card), Some(item)) = (from, s.items.get(chosen)) else {
            self.show = None;
            return;
        };
        // What is clicked from now on is meant for the window.
        set_click_through(s.hwnd, true);
        let k = s.monitor.scale;
        let from = fitted((item.size.0 / k, item.size.1 / k), picture(card));
        let (x, y) = (s.monitor.rect.left as f32, s.monitor.rect.top as f32);
        // A minimised window is nowhere yet: its picture waits where it is.
        let to = place.map_or(from, |r| RectF { x: (r.left as f32 - x) / k, y: (r.top as f32 - y) / k, w: r.width() as f32 / k, h: r.height() as f32 / k });
        s.home = Some(Home { chosen, since: Instant::now(), from, to, came });
        if let Err(e) = s.cards.go(HOME_S * 1000.0) {
            log::debug(&format!("alt+tab: {e}"));
        }
        self.draw(false);
        self.beat();
    }

    /// Nothing is chosen any more; what shows may still be on its way out.
    fn end(&mut self) {
        self.stop_timer(TIMER_SHOW);
        self.stop_timer(TIMER_WATCH);
        self.list.clear();
    }

    /// Everything stays as it was.
    fn leave(&mut self) {
        // A click has chosen already, and Alt is only now let go.
        if self.list.is_empty() && self.show.as_ref().is_some_and(|s| s.home.is_some()) {
            return;
        }
        self.end();
        self.show = None;
        if let Some(h) = self.before.take() {
            winwatch::activate_aside(h);
        }
    }

    fn on_click(&mut self, at: (f32, f32), middle: bool) {
        let Some(s) = self.show.as_ref().filter(|s| s.home.is_none()) else { return };
        let k = s.monitor.scale;
        match carousel::hit(&self.spots(), at.0 / k, at.1 / k) {
            Some((i, cross)) if middle || cross => self.close_chosen(i),
            Some((i, _)) => {
                self.row.go_to(i, self.list.len());
                self.finish();
            }
            // Beside the windows: nothing changes.
            None if !middle => self.leave(),
            None => {}
        }
    }

    /// The pointer moved: a × under it lights up.
    fn on_pointer(&mut self, at: (f32, f32)) {
        let spots = self.spots();
        let Some(s) = self.show.as_mut().filter(|s| s.home.is_none()) else { return };
        s.pointer = Some((at.0 / s.monitor.scale, at.1 / s.monitor.scale));
        let pointed = s.pointed(&spots);
        if let Err(e) = s.point(pointed) {
            log::debug(&format!("alt+tab: {e}"));
        }
    }

    /// Asks window `i` to close, and takes it out of the row.
    fn close_chosen(&mut self, i: usize) {
        if i >= self.list.len() {
            return;
        }
        let chosen = self.row.chosen(self.list.len());
        winwatch::close(self.list.remove(i).0);
        if let Some(s) = &mut self.show {
            s.items.remove(i);
        }
        let n = self.list.len();
        if n == 0 {
            return self.leave();
        }
        let now = carousel::chosen_after(chosen, i, n);
        self.row = Row::default();
        self.row.go_to(now, n);
        self.row.arrive();
        self.draw(false);
        self.beat();
    }
}

impl Show {
    fn new(dev: &RenderDevice, theme: &Theme, monitor: MonitorInfo, list: &[(isize, String, String)]) -> Result<Show> {
        let r = monitor.rect;
        // Layered, so that clicks can go through it at the end.
        let ex = WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE | WS_EX_NOREDIRECTIONBITMAP | WS_EX_LAYERED;
        let hwnd = unsafe { CreateWindowExW(ex, CLASS, w!("PixelPerch Alt+Tab"), WS_POPUP, r.left, r.top, r.width(), r.height(), None, None, Some(GetModuleHandleW(None)?.into()), None)? };
        unsafe {
            let _ = SetLayeredWindowAttributes(hwnd, COLORREF(0), 255, LWA_ALPHA);
        }
        let dev = dev.apart();
        let cards = match Cards::new(&dev, hwnd, theme) {
            Ok(c) => c,
            Err(e) => {
                unsafe {
                    let _ = DestroyWindow(hwnd);
                }
                return Err(e);
            }
        };
        let items = list
            .iter()
            .map(|(h, title, icon)| {
                let thumb = Thumb::new(hwnd, HWND(*h as *mut _));
                let size = thumb.as_ref().and_then(Thumb::source_size).unwrap_or_default();
                let enough = size.0 >= LEAST_PICTURE && size.1 >= LEAST_PICTURE / 2.0;
                Item { hwnd: *h, title: title.clone(), icon: icon.clone(), thumb: thumb.filter(|_| enough), size, face: None }
            })
            .collect();
        let now = Instant::now();
        Ok(Show { hwnd, items, cards, dev, monitor, frames: None, last_frame: now, since: now, home: None, nearest: None, pointer: None })
    }

    fn screen(&self) -> (f32, f32) {
        let r = self.monitor.rect;
        (r.width() as f32 / self.monitor.scale, r.height() as f32 / self.monitor.scale)
    }

    fn card(&self) -> (f32, f32) {
        card_size(self.screen())
    }

    fn middle(&self) -> (f32, f32) {
        let s = self.screen();
        (s.0 / 2.0, s.1 / 2.0)
    }

    /// The window whose × is under the pointer.
    fn pointed(&self, spots: &[(usize, f32, Spot)]) -> Option<usize> {
        let (x, y) = self.pointer?;
        carousel::hit(spots, x, y).filter(|(_, cross)| *cross).map(|(i, _)| i)
    }

    fn point(&mut self, pointed: Option<usize>) -> Result<()> {
        self.items.iter_mut().enumerate().filter_map(|(i, item)| Some((i, item.face.as_mut()?))).try_for_each(|(i, f)| f.point(pointed == Some(i)))
    }

    /// Puts the cards where they are now: those that come into sight are
    /// drawn, and those that leave it are let go of.
    fn place_cards(&mut self, tools: &Tools, spots: &[(usize, f32, Spot)], looks: &HashMap<String, Option<Look>>, still: bool) -> Result<()> {
        let (k, size) = (self.monitor.scale, self.card());
        for (i, item) in self.items.iter_mut().enumerate() {
            if !spots.iter().any(|(n, ..)| *n == i) {
                item.face = None;
            }
        }
        let nearest = spots.last().map(|(i, ..)| *i);
        let mut restack = std::mem::replace(&mut self.nearest, nearest) != nearest;
        for (i, d, c) in spots {
            let item = &mut self.items[*i];
            let face = match item.face.take() {
                Some(f) => f,
                None => {
                    restack = true;
                    let look = looks.get(&item.icon).cloned().flatten().unwrap_or_default();
                    Face::new(&self.cards, tools, size, &item.title, item.thumb.is_some(), &look)?
                }
            };
            // At rest on whole pixels, or the words blur.
            let px = |v: f32| if still { (v * k).round() } else { v * k };
            face.place((px(c.rect.x), px(c.rect.y)), c.scale, c.shows, near(*d))?;
            item.face = Some(face);
        }
        // The nearest is in front of all others.
        for (i, ..) in spots.iter().filter(|_| restack) {
            if let Some(f) = &self.items[*i].face {
                f.raise(&self.cards)?;
            }
        }
        Ok(())
    }

    /// Puts the live pictures into their cards, or the chosen one on its way
    /// `home` (0 to 1).
    fn place_pictures(&self, spots: &[(usize, f32, Spot)], home: Option<(usize, f32)>) {
        let k = self.monitor.scale;
        let px = |r: RectF| RECT { left: (r.x * k).round() as i32, top: (r.y * k).round() as i32, right: ((r.x + r.w) * k).round() as i32, bottom: ((r.y + r.h) * k).round() as i32 };
        for (i, item) in self.items.iter().enumerate() {
            let Some(t) = &item.thumb else { continue };
            let at = match (home, &self.home) {
                (Some((chosen, part)), Some(h)) if i == chosen => Some((between(h.from, h.to, part), 1.0)),
                (Some(_), _) => None,
                _ => spots.iter().find(|(n, ..)| *n == i).map(|(.., c)| (fitted((item.size.0 / k, item.size.1 / k), picture(*c)), c.shows)),
            };
            let done = match at {
                Some((r, shows)) => t.place(px(r), (shows * 255.0) as u8),
                None => t.hide(),
            };
            if let Err(e) = done {
                // The window has just closed.
                log::debug(&format!("alt+tab picture {}: {e}", item.hwnd != 0));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Rgba;

    /// Run with NP_SHOTS set to look at it.
    #[test]
    fn the_cards_glide_past_with_the_chosen_one_lit() {
        let titles = ["Holiday plan - Notepad", "Pictures", "Song of the evening", "Budget 2026", "Settings", "Terminal", "Mail"];
        let shades = [Rgba(0x4A, 0xB7, 0xC9, 0xFF), Rgba(0xF2, 0xB9, 0x3B, 0xFF), Rgba(0x3D, 0xD6, 0x72, 0xFF), Rgba(0x2F, 0xA8, 0x5B, 0xFF), Rgba(0x5B, 0x8D, 0xEF, 0xFF), Rgba(0x9A, 0x6B, 0xE8, 0xFF), Rgba(0xE8, 0x5B, 0x6B, 0xFF)];
        let screen = (1600.0, 1000.0);
        for (name, pos) in [("switch-rest", 1.0), ("switch-moving", 1.45)] {
            crate::ui::painter::shot::take(name, 1600, 1000, |p| {
                let desktop = crate::ui::painter::shot::landscape(p, 1600, 1000, 0);
                p.image(&desktop, RectF { x: 0.0, y: 0.0, w: 1600.0, h: 1000.0 }, 0.0);
                p.round_rect(RectF { x: 0.0, y: 0.0, w: 1600.0, h: 1000.0 }, 0.0, Rgba(0, 0, 0, 0x78));
                let mut all: Vec<(usize, f32, Spot)> = (0..titles.len()).map(|i| (i, distance(i, pos, titles.len()))).map(|(i, d)| (i, d, spot(d, card_size(screen), (800.0, 500.0), 1.0))).filter(|(.., c)| c.shows > 0.01).collect();
                all.sort_by(|a, b| b.1.abs().total_cmp(&a.1.abs()));
                for (i, d, c) in all {
                    face::paint_card(p, card_size(screen), titles[i], d, c, &(None, Some(shades[i])));
                    let view = crate::ui::painter::shot::landscape(p, 480, 300, i % 3);
                    p.image(&view, fitted((1600.0, 1000.0), picture(c)), 0.0);
                }
            });
        }
    }

    #[test]
    #[ignore = "a picture for the README"]
    fn picture_alt_tab() {
        use crate::ui::painter::shot;
        let looks = [
            ("Holiday photos", '\u{EB9F}', Rgba(0xE0, 0x5A, 0x8A, 0xFF)),
            ("Weekend trip - Maps", '\u{E707}', Rgba(0x3A, 0xA6, 0x55, 0xFF)),
            ("Evening Lights - Music", '\u{E8D6}', Rgba(0xE5, 0x4B, 0x4B, 0xFF)),
        ];
        let size = (1100.0, 460.0);
        let card = (430.0, carousel::HEAD + 430.0 * 0.6 + carousel::PAD);
        shot::clear("alt-tab", size.0 as u32, size.1 as u32, |p| {
            let mut all: Vec<(usize, f32, Spot)> = (0..3).map(|i| (i, i as f32 - 1.0)).map(|(i, d)| (i, d, spot(d, card, (size.0 / 2.0, size.1 / 2.0), 1.0))).collect();
            all.sort_by(|a, b| b.1.abs().total_cmp(&a.1.abs()));
            let icons: Vec<_> = looks.iter().map(|(_, glyph, own)| shot::app_icon(p, 96, *glyph, *own)).collect();
            let views: Vec<_> = [1, 0, 2].map(|k| shot::landscape(p, 960, 600, k)).into();
            for (i, d, c) in all {
                let (title, _, own) = looks[i];
                face::paint_card(p, card, title, d, c, &(Some(icons[i].clone()), Some(own)));
                p.image(&views[i], fitted((1600.0, 1000.0), picture(c)), 4.0);
            }
        });
    }

    /// Alt+Tab for scripts/film.py: the windows glide past, 50 pictures a
    /// second, as the row really moves; the last flies home.
    #[test]
    #[ignore = "pictures for the README's film"]
    fn film_alt_tab() {
        use crate::ui::painter::shot;
        const FPS: f32 = 50.0;
        let looks = [
            ("Holiday photos", '\u{EB9F}', Rgba(0xE0, 0x5A, 0x8A, 0xFF)),
            ("Weekend trip - Maps", '\u{E707}', Rgba(0x3A, 0xA6, 0x55, 0xFF)),
            ("Evening Lights - Music", '\u{E8D6}', Rgba(0xF9, 0x73, 0x55, 0xFF)),
            ("Chat", '\u{E8BD}', Rgba(0x5B, 0x6E, 0xE8, 0xFF)),
            ("Paint", '\u{E790}', Rgba(0xD8, 0x55, 0xB5, 0xFF)),
            ("Calendar", '\u{E787}', Rgba(0xE8, 0x74, 0x3B, 0xFF)),
        ];
        let size = (900.0, 506.0);
        let card = card_size((1180.0, 663.0));
        let card = (card.0 * 0.82, card.1 * 0.82);
        let mut row = Row::default();
        row.go(1, looks.len());
        // When Tab is pressed again (s), and Alt let go.
        let (tabs, done) = ([0.62f32, 1.18, 1.74], 2.36f32);
        let (mut next, frames) = (0, ((done + HOME_S + 0.06) * FPS) as usize);
        for f in 0..frames {
            let t = f as f32 / FPS;
            if tabs.get(next).is_some_and(|at| t >= *at) {
                row.go(1, looks.len());
                next += 1;
            }
            let open = ease(t / OPEN_S);
            let home = (t >= done).then(|| ease((t - done) / HOME_S));
            shot::clear(&format!("film-switch-{f:03}"), size.0 as u32, size.1 as u32, |p| {
                let mut all: Vec<(usize, f32, Spot)> = (0..looks.len()).map(|i| (i, distance(i, row.pos, looks.len()))).map(|(i, d)| (i, d, spot(d, card, (size.0 / 2.0, size.1 / 2.0), open))).filter(|(.., c)| c.shows > 0.01).collect();
                all.sort_by(|a, b| b.1.abs().total_cmp(&a.1.abs()));
                let chosen = row.chosen(looks.len());
                // Before anything is drawn: they are drawings themselves.
                let icons: Vec<_> = looks.iter().map(|(_, glyph, own)| shot::app_icon(p, 96, *glyph, *own)).collect();
                let views: Vec<_> = (0..looks.len()).map(|i| if i == chosen && t > done - 0.4 { 3 } else { 1 }).enumerate().map(|(i, fine)| shot::landscape(p, 400 * fine, 250 * fine, i)).collect();
                for (i, d, c) in all {
                    let (title, _, own) = looks[i];
                    let (icon, view) = (icons[i].clone(), views[i].clone());
                    let from = fitted((1600.0, 1000.0), picture(c));
                    let gone = home.unwrap_or(0.0);
                    p.moved(1.0 - gone, (0.0, 0.0), |p| face::paint_card(p, card, title, d, c, &(Some(icon), Some(own))));
                    if home.is_none() || i == chosen {
                        let whole = RectF { x: 0.0, y: -28.0, w: size.0, h: size.0 * 0.625 };
                        p.moved(c.shows, (0.0, 0.0), |p| p.image(&view, between(from, whole, gone), 4.0 * (1.0 - gone)));
                    }
                }
            });
            row.step(1.0 / FPS);
        }
    }

    /// Goes through the real windows and back to the one in front (Esc), so
    /// nothing changes. Keeps one very small picture of the screen (NP_SHOTS),
    /// too small to read. Run: cargo test live_the_windows -- --ignored --nocapture
    #[test]
    #[ignore = "shows Alt+Tab on screen for a while"]
    fn live_the_windows_glide_past() {
        use crate::render::device::tests::{graphics_mb, memory};
        use windows::Win32::UI::WindowsAndMessaging::{DispatchMessageW, MSG, PM_REMOVE, PeekMessageW, TranslateMessage};
        let _queue = crate::ui_thread().unwrap();
        let dev = RenderDevice::new().unwrap();
        let cfg = Config::default();
        SWITCHER.with(|s| *s.borrow_mut() = Some(Switcher::start(&cfg, &dev).unwrap()));
        let pump = |ms: u64| {
            let until = Instant::now() + std::time::Duration::from_millis(ms);
            let mut m = MSG::default();
            let (mut frames, mut longest, mut sum) = (0, 0.0f32, 0.0f32);
            let mut opened = None;
            while Instant::now() < until {
                while unsafe { PeekMessageW(&mut m, None, 0, 0, PM_REMOVE) }.as_bool() {
                    // Alt isn't really held: the watch would end it.
                    if m.message == WM_TIMER && m.wParam.0 == TIMER_WATCH {
                        continue;
                    }
                    let t = Instant::now();
                    unsafe {
                        let _ = TranslateMessage(&m);
                        DispatchMessageW(&m);
                    }
                    if m.message == WM_TIMER && m.wParam.0 == TIMER_SHOW {
                        opened = Some(t.elapsed().as_secs_f32() * 1000.0);
                    }
                    if m.message == WM_APP_FRAME {
                        frames += 1;
                        let ms = t.elapsed().as_secs_f32() * 1000.0;
                        (longest, sum) = (longest.max(ms), sum + ms);
                    }
                }
                std::thread::sleep(std::time::Duration::from_millis(1));
            }
            println!("{ms} ms: {frames} frames, {:.1} ms each, the longest {longest:.1} ms; opening took {opened:?} ms", sum / frames.max(1) as f32);
        };
        println!("before: graphics {:.1} MB, {}", graphics_mb(&dev), memory());
        let front = winwatch::foreground();
        let say = |s: Says| SWITCHER.with(|w| w.borrow_mut().as_mut().unwrap().on_key(s));
        let t = Instant::now();
        say(Says::Next);
        println!("the windows were read in {} ms", t.elapsed().as_millis());
        pump(700);
        let n = SWITCHER.with(|w| w.borrow().as_ref().unwrap().list.len());
        let pictures = SWITCHER.with(|w| w.borrow().as_ref().unwrap().show.as_ref().map(|s| s.items.iter().filter(|i| i.thumb.is_some()).count()));
        println!("{n} windows, {pictures:?} with a live picture");
        if let (Some(dir), Some(m)) = (std::env::var_os("NP_SHOTS"), monitors::cursor_monitor()) {
            const EACH: usize = 6;
            let shot = crate::tools::capture::grab(m.rect).unwrap();
            let (w, h) = (m.rect.width() as usize, m.rect.height() as usize);
            let small: Vec<u8> = (0..h / EACH).flat_map(|y| (0..w / EACH).flat_map(move |x| [(y * EACH * w + x * EACH) * 4; 4].into_iter().enumerate().map(|(k, i)| i + k))).map(|i| shot.px[i]).collect();
            std::fs::write(std::path::Path::new(&dir).join(format!("live-switch-{}x{}.raw", w / EACH, h / EACH)), small).unwrap();
        }
        for _ in 0..3 {
            say(Says::Next);
            pump(160);
        }
        pump(500);
        println!("open: graphics {:.1} MB, {}", graphics_mb(&dev), memory());
        say(Says::Cancel);
        pump(200);
        assert!(SWITCHER.with(|w| w.borrow().as_ref().unwrap().show.is_none()));
        assert_eq!(winwatch::foreground(), front, "Esc leaves everything as it was");
        println!("closed: graphics {:.1} MB, {}", graphics_mb(&dev), memory());
        // There and back, to the window that is in front already.
        say(Says::Next);
        pump(400);
        say(Says::Back);
        pump(300);
        let t = Instant::now();
        say(Says::Done);
        println!("Alt let go: this thread was busy for {:.1} ms", t.elapsed().as_secs_f32() * 1000.0);
        let t = Instant::now();
        while SWITCHER.with(|w| w.borrow().as_ref().unwrap().show.is_some()) {
            pump(5);
            assert!(t.elapsed().as_secs() < 2);
        }
        println!("the window was free after {} ms", t.elapsed().as_millis());
        assert_eq!(winwatch::foreground(), front);
        dev.rest();
        pump(300);
        dev.rest();
        println!("rested: graphics {:.1} MB, {}", graphics_mb(&dev), memory());
        SWITCHER.with(|s| *s.borrow_mut() = None);
    }

    /// Alt+Tab as from Task Manager: our hook gets no key that a program
    /// sends, as it gets none of an administrator's window, so Windows' own
    /// opens. Ours must take its place, and the window in front must be the
    /// same at the end. Run: cargo test live_ours_takes -- --ignored --nocapture
    #[test]
    #[ignore = "shows Alt+Tab on screen for a while, and presses keys"]
    fn live_ours_takes_the_place_of_windows_own() {
        use windows::Win32::UI::Input::KeyboardAndMouse::{INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_KEYUP, SendInput, VIRTUAL_KEY, VK_TAB};
        use windows::Win32::UI::WindowsAndMessaging::{DispatchMessageW, MSG, PM_REMOVE, PeekMessageW};
        let _queue = crate::ui_thread().unwrap();
        let dev = RenderDevice::new().unwrap();
        let mut s = Switcher::start(&Config::default(), &dev).unwrap();
        // The window in front now counts as an administrator's.
        static FRONT: std::sync::atomic::AtomicIsize = std::sync::atomic::AtomicIsize::new(0);
        let front = winwatch::foreground();
        FRONT.store(front.unwrap_or_default(), Ordering::Relaxed);
        if front.is_none_or(winwatch::is_administrators) {
            return println!("not now: no key of ours reaches the window in front");
        }
        s.keeps_keys = |h| h == FRONT.load(Ordering::Relaxed);
        SWITCHER.with(|w| *w.borrow_mut() = Some(s));
        let press = |k: VIRTUAL_KEY, up: bool| unsafe {
            let ki = KEYBDINPUT { wVk: k, dwFlags: if up { KEYEVENTF_KEYUP } else { Default::default() }, ..Default::default() };
            SendInput(&[INPUT { r#type: INPUT_KEYBOARD, Anonymous: INPUT_0 { ki } }], size_of::<INPUT>() as i32);
        };
        let pump = |ms: u64, done: &dyn Fn() -> bool| {
            let since = Instant::now();
            let mut m = MSG::default();
            while since.elapsed().as_millis() < u128::from(ms) && !done() {
                while unsafe { PeekMessageW(&mut m, None, 0, 0, PM_REMOVE) }.as_bool() {
                    unsafe { DispatchMessageW(&m) };
                }
                std::thread::sleep(std::time::Duration::from_millis(1));
            }
            since.elapsed().as_millis()
        };
        let never = || false;
        let ours = || SWITCHER.with(|w| w.borrow().as_ref().unwrap().show.as_ref().map(|s| s.hwnd.0 as isize));
        press(VK_MENU, false);
        pump(30, &never);
        press(VK_TAB, false);
        press(VK_TAB, true);
        let took = pump(900, &|| ours().is_some() && winwatch::foreground() == ours());
        let (shows, in_front) = (ours().is_some(), winwatch::foreground() == ours());
        let (list, chosen) = SWITCHER.with(|w| w.borrow().as_ref().map(|s| (s.list.len(), s.row.chosen(s.list.len()))).unwrap());
        pump(500, &never);
        let still = ours().is_some() && winwatch::foreground() == ours();
        // Back to the window it began in (the mouse may have turned it
        // meanwhile), and Alt is let go.
        SWITCHER.with(|w| {
            let mut w = w.borrow_mut();
            let s = w.as_mut().unwrap();
            s.row.go_to(0, s.list.len());
            s.beat();
        });
        press(VK_MENU, true);
        let gone = pump(1200, &|| ours().is_none());
        pump(150, &never);
        let after = winwatch::foreground();
        SWITCHER.with(|w| *w.borrow_mut() = None);
        println!("ours shows: {shows}, in front after {took} ms: {in_front}, half a second later: {still}; {list} windows, number {chosen} chosen; gone {gone} ms after Alt");
        println!("the same window is in front again: {}", after == front);
        if after != front {
            winwatch::activate(front.unwrap());
        }
        assert!(shows && in_front && still && after == front);
        assert!(list < 2 || chosen == 1, "the window before is chosen");
    }

    #[test]
    fn the_window_in_front_comes_first_also_under_one_always_on_top() {
        let w = |h: isize| (h, String::new(), String::new());
        let mut list = vec![w(9), w(1), w(2)];
        assert!(front_first(&mut list, Some(1)));
        assert_eq!(list.iter().map(|x| x.0).collect::<Vec<_>>(), [1, 9, 2]);
        assert!(!front_first(&mut list, Some(77)), "the desktop");
        assert!(!front_first(&mut list, None));
        assert_eq!(list[0].0, 1);
    }

    #[test]
    fn the_picture_stays_until_its_window_is_there_but_not_for_ever() {
        assert!(!is_home(0.05, true), "still on its way");
        assert!(is_home(HOME_S, true));
        assert!(!is_home(HOME_S + 0.1, false), "the window takes a little longer");
        assert!(is_home(HOME_MOST_S, false), "it may never come");
    }

    #[test]
    fn a_picture_flies_from_its_card_to_its_window() {
        let (a, b) = (RectF { x: 100.0, y: 100.0, w: 200.0, h: 100.0 }, RectF { x: 0.0, y: 0.0, w: 1000.0, h: 500.0 });
        assert_eq!(between(a, b, 0.0), a);
        assert_eq!(between(a, b, 1.0), b);
        assert_eq!(between(a, b, 0.5).w, 600.0);
    }
}
