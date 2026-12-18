//! Our `Shell_TrayWnd`: receives the icons apps add and passes every
//! message on to Windows' taskbar.
//!
//! Apps send their icons to the first window of that class. Ours is made
//! topmost so it comes first. It runs on its own thread, so a slow app or a
//! busy Explorer never holds up the bar.

use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, mpsc};
use std::thread::JoinHandle;
use std::time::Duration;

use windows::Win32::Foundation::{ERROR_CLASS_ALREADY_EXISTS, GetLastError, HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoUninitialize};
use windows::Win32::System::DataExchange::COPYDATASTRUCT;
use windows::Win32::System::SystemInformation::GetTickCount64;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::{
    CopyIcon, CreateWindowExW, DefWindowProcW, DestroyIcon, DestroyWindow, DispatchMessageW, FindWindowW, GetMessageW,
    GetPropW, GetWindowThreadProcessId, HICON, HWND_TOPMOST, InSendMessage, IsWindow, MSG, PostMessageW, PostQuitMessage, RegisterClassExW, RemovePropW,
    SMTO_ABORTIFHUNG, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, SendMessageTimeoutW, SetPropW, SetWindowPos, TranslateMessage,
    WINDOW_EX_STYLE, WM_CLOSE, WM_COMMAND, WM_COPYDATA, WM_DESTROY, WM_USER, WNDCLASSEXW, WNDPROC, WS_CHILD, WS_EX_TOOLWINDOW,
    WS_EX_TOPMOST, WS_POPUP,
};
use windows::core::{PCWSTR, w};

use super::parse::{NIF_ICON, NIF_STATE, NIM_ADD, NIM_DELETE, NIM_MODIFY, NIS_HIDDEN, TrayId, TrayMsg, parse_icon_query, parse_tray};
use super::store::{TrayIcon, TrayStore};
use super::{held, settings};
use super::wide_handle;
use crate::events::{AppEvent, EventSender};
use crate::layout::RectI;
use crate::log;
use crate::taskbar::explorer;

/// An icon's picture: our own copy, destroyed with the last reference.
#[derive(Debug)]
pub struct OwnedIcon(isize);

impl OwnedIcon {
    /// Takes over `h`, which must be ours to destroy.
    pub fn new(h: HICON) -> OwnedIcon {
        OwnedIcon(h.0 as isize)
    }

    pub fn handle(&self) -> HICON {
        HICON(self.0 as *mut _)
    }
}

impl Drop for OwnedIcon {
    fn drop(&mut self) {
        unsafe {
            let _ = DestroyIcon(self.handle());
        }
    }
}

/// An icon as the bar sees it.
pub type Icon = TrayIcon<Arc<OwnedIcon>>;

/// Maximum interval between two alternating blank-blink frames (e.g. WeChat ~350-850ms).
const BLANK_STEP_MAX_MS: u64 = 1300;
/// Allowed interval range for non-blank 2-frame A-B-A-B blinks (strictly < 1000ms to
/// exclude 1-second telemetry monitors such as TrafficMonitor).
const ABA_STEP_MIN_MS: u64 = 120;
const ABA_STEP_MAX_MS: u64 = 920;
/// Jitter allowance for an already-confirmed non-blank A-B blink on the same pair.
const ABA_HOLD_STEP_MAX_MS: u64 = 1150;
/// How long after a confirmed flash frame a tray icon stays flashing (ms).
const FLASH_HOLD_MS: u64 = 1550;
/// Adaptive recovery window when returning from blank to normal icon.
const FLASH_RECOVER_MIN_MS: u64 = 450;
const FLASH_RECOVER_MAX_MS: u64 = 950;
const FLASH_RECOVER_PAD_MS: u64 = 350;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct IconSig {
    hash: u64,
    blank: bool,
}

#[derive(Default, Debug)]
struct IconHistory {
    /// Last seen frame and its timestamp.
    prev: Option<(IconSig, u64)>,
    /// Last visible non-blank frame (used when an app toggles NIS_HIDDEN without NIF_ICON).
    last_visible: Option<IconSig>,
    /// Consecutive blank pulses in an unbroken non-blank <-> blank blink sequence.
    blank_pulses: u8,
    /// Observed half-cycle duration (ms) for adaptive recovery when returning to normal.
    step_ms: u64,
    /// The pair of alternating non-blank frames currently being tracked: (frame_a, frame_b).
    pair: Option<(IconSig, IconSig)>,
    /// Consecutive alternating flips strictly within `pair`.
    streak: u8,
    flashing_until: u64,
}

/// Detects genuine periodic tray icon flashing (WeChat/QQ alternating icon <-> blank,
/// NIS_HIDDEN toggling, or strict 2-frame A <-> B blinking) while ignoring one-shot
/// icon refreshes and dynamic telemetry meters (such as TrafficMonitor / CPU / Docker).
#[derive(Default, Debug)]
struct FlashTracker {
    by_id: HashMap<TrayId, IconHistory>,
}

impl FlashTracker {
    fn last_visible(&self, id: TrayId) -> Option<IconSig> {
        self.by_id.get(&id).and_then(|entry| entry.last_visible)
    }

    /// Records an icon bitmap or visibility update; returns true if the flashing state changed.
    fn note_icon(&mut self, id: TrayId, sig: IconSig, now_ms: u64) -> bool {
        let entry = self.by_id.entry(id).or_default();
        if !sig.blank {
            entry.last_visible = Some(sig);
        }
        let was_flashing = now_ms < entry.flashing_until;
        if let Some((p1, t1)) = entry.prev {
            if sig == p1 {
                return false;
            }
            let dt = now_ms.saturating_sub(t1);
            let is_blank_pair = sig.blank != p1.blank;
            if is_blank_pair {
                entry.pair = None;
                entry.streak = 0;
                if dt <= BLANK_STEP_MAX_MS {
                    entry.step_ms = dt;
                    if sig.blank {
                        entry.blank_pulses = entry.blank_pulses.saturating_add(1);
                        if entry.blank_pulses >= 2 || was_flashing {
                            entry.flashing_until = now_ms.saturating_add(FLASH_HOLD_MS);
                        }
                    } else if was_flashing {
                        let recover = entry
                            .step_ms
                            .clamp(FLASH_RECOVER_MIN_MS, FLASH_RECOVER_MAX_MS)
                            .saturating_add(FLASH_RECOVER_PAD_MS);
                        entry.flashing_until = now_ms.saturating_add(recover);
                    }
                } else {
                    entry.blank_pulses = u8::from(sig.blank);
                }
            } else {
                entry.blank_pulses = 0;
                if !sig.blank {
                    let same_pair = entry.pair.is_some_and(|(a, b)| (sig == a && p1 == b) || (sig == b && p1 == a));
                    let max_dt = if was_flashing && same_pair { ABA_HOLD_STEP_MAX_MS } else { ABA_STEP_MAX_MS };
                    let in_cadence = (ABA_STEP_MIN_MS..=max_dt).contains(&dt);
                    if in_cadence && same_pair {
                        entry.streak = entry.streak.saturating_add(1);
                        if entry.streak >= 3 || was_flashing {
                            entry.flashing_until = now_ms.saturating_add(FLASH_HOLD_MS);
                        }
                    } else {
                        entry.pair = Some((p1, sig));
                        entry.streak = 1;
                        if was_flashing && !same_pair {
                            entry.flashing_until = 0;
                        }
                    }
                }
            }
            entry.prev = Some((sig, now_ms));
        } else {
            entry.prev = Some((sig, now_ms));
            entry.blank_pulses = u8::from(sig.blank);
        }
        (now_ms < entry.flashing_until) != was_flashing
    }

    fn remove(&mut self, id: TrayId) {
        self.by_id.remove(&id);
    }

    fn clear(&mut self, id: TrayId) {
        if let Some(entry) = self.by_id.get_mut(&id) {
            entry.flashing_until = 0;
            entry.blank_pulses = 0;
            entry.streak = 0;
            entry.pair = None;
        }
    }

    fn active(&self, now_ms: u64) -> Vec<TrayId> {
        self.by_id
            .iter()
            .filter_map(|(id, h)| (now_ms < h.flashing_until).then_some(*id))
            .collect()
    }
}

/// What the tray thread and the bar share.
struct Shared {
    store: Mutex<TrayStore<Arc<OwnedIcon>>>,
    /// Where each shown icon is on screen, for apps that ask.
    rects: Mutex<Vec<(TrayId, RectI)>>,
    /// Tracks icons that are flashing for attention (e.g. WeChat/QQ new messages).
    flashes: Mutex<FlashTracker>,
    /// Set by `stop`; any other `WM_CLOSE` is not ours to act on.
    stopping: AtomicBool,
    tx: EventSender,
}

thread_local! {
    /// The tray thread's view of `Shared` (its window procedure has no
    /// other way in).
    static SHARED: RefCell<Option<Arc<Shared>>> = const { RefCell::new(None) };
}

/// Running apps get this long to add their icons again before the rest are
/// taken from Windows' taskbar, and then to answer when asked again. Several
/// times: at sign-in everything starts at once, and slowly.
const ADOPT_AFTER: [Duration; 4] = [Duration::from_secs(3), Duration::from_secs(5), Duration::from_secs(15), Duration::from_secs(40)];
/// After that, how often the icons only Windows' taskbar is told about are
/// checked: Explorer adds and removes its own (Bluetooth's) without us.
const FOLLOW_EVERY: Duration = Duration::from_secs(5);
/// How long Windows' taskbar gets to answer a passed-on message.
const FORWARD_MS: u32 = 2000;
/// `COPYDATASTRUCT::dwData` of an icon message.
const DATA_ICON: usize = 1;
/// `COPYDATASTRUCT::dwData` of "where is my icon?".
pub(super) const DATA_ICON_RECT: usize = 3;
/// What "where is my icon?" asks: its top-left corner, or its size.
const QUERY_POS: u32 = 1;
pub(super) const QUERY_SIZE: u32 = 2;
/// Registered messages (broadcasts such as TaskbarCreated) start here.
pub(super) const FIRST_REGISTERED: u32 = 0xC000;

/// The running receiver. Dropping it (or `stop`) takes the window down.
pub struct TrayHost {
    hwnd: isize,
    shared: Arc<Shared>,
    thread: Option<JoinHandle<()>>,
}

impl TrayHost {
    /// Starts the tray thread and its window; returns once apps can reach it.
    pub fn start(tx: EventSender) -> Result<TrayHost, String> {
        let shared = Arc::new(Shared {
            store: Mutex::new(TrayStore::default()),
            rects: Mutex::new(Vec::new()),
            flashes: Mutex::new(FlashTracker::default()),
            stopping: AtomicBool::new(false),
            tx,
        });
        let (ready_tx, ready_rx) = mpsc::channel::<Result<isize, String>>();
        let theirs = shared.clone();
        let thread = std::thread::Builder::new()
            .name("tray".into())
            .spawn(move || run(theirs, ready_tx))
            .map_err(|e| format!("tray thread: {e}"))?;
        match ready_rx.recv() {
            Ok(Ok(hwnd)) => Ok(TrayHost { hwnd, shared, thread: Some(thread) }),
            Ok(Err(e)) => {
                let _ = thread.join();
                Err(e)
            }
            Err(_) => {
                let _ = thread.join();
                Err("tray thread ended before it was ready".into())
            }
        }
    }

    /// Takes the window down and ends the thread.
    pub fn stop(self) {
        drop(self);
    }

    pub fn hwnd(&self) -> HWND {
        HWND(self.hwnd as *mut _)
    }

    /// Once running apps have had time to add their icons again, takes the
    /// ones only Windows' taskbar has (see `held`), and asks their apps where
    /// the clicks go.
    pub fn adopt_missing_later(&self) {
        let (shared, hwnd) = (self.shared.clone(), self.hwnd);
        let spawned = std::thread::Builder::new().name("tray-held".into()).spawn(move || {
            for wait in ADOPT_AFTER {
                std::thread::sleep(wait);
                if shared.stopping.load(Ordering::SeqCst) {
                    return;
                }
                adopt_missing(&shared);
                ask_silent(&shared, HWND(hwnd as *mut _));
            }
            while !shared.stopping.load(Ordering::SeqCst) {
                std::thread::sleep(FOLLOW_EVERY);
                if !shared.stopping.load(Ordering::SeqCst) {
                    follow_explorer(&shared, HWND(hwnd as *mut _));
                }
            }
        });
        if let Err(e) = spawned {
            log::debug(&format!("tray: held icons skipped: {e}"));
        }
    }

    /// Asks the apps of icons that can't be clicked yet once more.
    pub fn ask_silent(&self) {
        ask_silent(&self.shared, self.hwnd());
    }

    /// Whether clicks on this icon have nowhere to go: it was taken from
    /// Windows' taskbar and its app hasn't answered.
    pub fn is_silent(&self, id: TrayId) -> bool {
        lock(&self.shared.store).silent().contains(&id)
    }

    /// Every icon, in the order apps added them.
    pub fn snapshot(&self) -> Vec<Icon> {
        lock(&self.shared.store).icons().to_vec()
    }

    /// Tray icons currently flashing for attention.
    pub fn flashing_ids(&self) -> Vec<TrayId> {
        let now = unsafe { GetTickCount64() };
        lock(&self.shared.flashes).active(now)
    }

    /// Clears a tray icon's flashing flag immediately (e.g. after clicking it).
    pub fn clear_flash(&self, id: TrayId) {
        lock(&self.shared.flashes).clear(id);
    }

    /// Where the icons are on screen now (only those shown).
    pub fn set_rects(&self, rects: Vec<(TrayId, RectI)>) {
        *lock(&self.shared.rects) = rects;
    }

    /// Our window takes the bar's place (apps read it to find the taskbar);
    /// it is never shown.
    pub fn set_frame(&self, r: RectI) {
        unsafe {
            let _ = SetWindowPos(self.hwnd(), None, r.left, r.top, r.width(), r.height(), SWP_NOZORDER | SWP_NOACTIVATE);
        }
    }

    /// Puts ours back in front if Windows' taskbar came above it.
    pub fn ensure_first(&self) {
        link_band(self.hwnd());
        come_first(self.hwnd());
    }

    /// Drops the icons of a window that is gone; whether there were any.
    pub fn remove_window(&self, hwnd: u32) -> bool {
        lock(&self.shared.store).remove_window(hwnd)
    }

    /// Drops the icons of apps that ended without saying so (Windows'
    /// own taskbar waits for the pointer to find them); whether any went.
    pub fn remove_dead(&self) -> bool {
        lock(&self.shared.store).remove_dead(|h| unsafe { IsWindow(Some(HWND(wide_handle(h) as *mut _))) }.as_bool())
    }
}

impl Drop for TrayHost {
    fn drop(&mut self) {
        self.shared.stopping.store(true, Ordering::SeqCst);
        unsafe {
            let _ = PostMessageW(Some(self.hwnd()), WM_CLOSE, WPARAM(0), LPARAM(0));
        }
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

/// A lock that survives a panic elsewhere (the data stays usable).
fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

fn come_first(hwnd: HWND) {
    let first = unsafe { FindWindowW(w!("Shell_TrayWnd"), PCWSTR::null()) }.ok();
    if first != Some(hwnd) {
        bring_to_front(hwnd);
    }
}

fn bring_to_front(hwnd: HWND) {
    unsafe {
        let _ = SetWindowPos(hwnd, Some(HWND_TOPMOST), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
    }
}

/// Where Windows looks for the part of the taskbar that holds the buttons.
const BAND: PCWSTR = w!("TaskbandHWND");

/// Apps take their windows off the taskbar and put them back through the
/// first `Shell_TrayWnd`. Ours leads them on to Windows' taskbar: without it
/// every such call fails, and a window once taken off never comes back.
fn link_band(hwnd: HWND) {
    let Some(theirs) = explorer::explorer_main_tray() else { return };
    unsafe {
        let band = GetPropW(theirs, BAND);
        if !band.is_invalid()
            && GetPropW(hwnd, BAND) != band
            && let Err(e) = SetPropW(hwnd, BAND, Some(band))
        {
            log::debug(&format!("tray: the taskbar's buttons can't be linked: {e}"));
        }
    }
}

/// The answers go to the first `Shell_TrayWnd`, so ours is put there first.
fn ask_silent(shared: &Shared, hwnd: HWND) {
    let owners: Vec<u32> = {
        let store = lock(&shared.store);
        let silent = store.silent();
        store.icons().iter().filter(|i| silent.contains(&i.id)).map(|i| i.hwnd).collect()
    };
    if !owners.is_empty() {
        log::debug(&format!("tray: asking about {} icon(s) that can't be clicked", owners.len()));
        come_first(hwnd);
        held::ask_again(&owners);
    }
}

/// Drops the taken icons Explorer let go of and takes any new ones.
fn follow_explorer(shared: &Shared, hwnd: HWND) {
    let Some(explorer) = explorer::explorer_main_tray() else { return };
    // Asked outside the lock: Explorer may be slow.
    let adopted = lock(&shared.store).adopted();
    let gone: Vec<TrayId> = adopted.into_iter().filter(|&(_, hwnd, uid)| held::still_holds(explorer, hwnd, uid) == Some(false)).map(|(id, ..)| id).collect();
    if !gone.is_empty() && lock(&shared.store).drop_adopted(&gone) {
        log::debug(&format!("tray: {} icon(s) Windows' taskbar let go of", gone.len()));
        shared.tx.send(AppEvent::TrayChanged);
    }
    if adopt_from(shared, explorer) > 0 {
        ask_silent(shared, hwnd);
    }
}

fn adopt_missing(shared: &Shared) {
    if let Some(tray) = explorer::explorer_main_tray() {
        adopt_from(shared, tray);
    }
}

/// Takes the icons only Explorer holds; how many.
fn adopt_from(shared: &Shared, explorer: HWND) -> usize {
    // Not under the lock: Explorer may be slow, and apps may be adding.
    let known: Vec<TrayId> = lock(&shared.store).icons().iter().map(|i| i.id).collect();
    let found = held::missing_icons(&settings::read_settings(), explorer, &known);
    let added = found.into_iter().filter(|i| lock(&shared.store).adopt(i.clone())).count();
    if added > 0 {
        log::debug(&format!("tray: {added} icon(s) taken from Windows' taskbar"));
        shared.tx.send(AppEvent::TrayChanged);
    }
    added
}

/// The tray thread: our windows, then their messages until `stop`.
fn run(shared: Arc<Shared>, ready: mpsc::Sender<Result<isize, String>>) {
    let com = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }.is_ok();
    SHARED.with_borrow_mut(|s| *s = Some(shared));
    let hwnd = match create_windows() {
        Ok(h) => h,
        Err(e) => {
            let _ = ready.send(Err(e));
            return;
        }
    };
    link_band(hwnd);
    bring_to_front(hwnd);
    let _ = ready.send(Ok(hwnd.0 as isize));
    let mut msg = MSG::default();
    unsafe {
        while GetMessageW(&mut msg, None, 0, 0).0 > 0 {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
    SHARED.with_borrow_mut(|s| *s = None);
    if com {
        unsafe {
            CoUninitialize();
        }
    }
}

fn register(class: PCWSTR, proc: WNDPROC) -> Result<(), String> {
    let instance = unsafe { GetModuleHandleW(None) }.map_err(|e| e.to_string())?;
    let wc = WNDCLASSEXW {
        cbSize: size_of::<WNDCLASSEXW>() as u32,
        lpfnWndProc: proc,
        hInstance: instance.into(),
        lpszClassName: class,
        ..Default::default()
    };
    // A second start in the same run finds the class already there.
    if unsafe { RegisterClassExW(&wc) } == 0 {
        let e = unsafe { GetLastError() };
        if e != ERROR_CLASS_ALREADY_EXISTS {
            return Err(format!("tray class: {e:?}"));
        }
    }
    Ok(())
}

/// `Shell_TrayWnd` (a never-shown topmost tool window) and the
/// `TrayNotifyWnd` child some apps look for inside it.
fn create_windows() -> Result<HWND, String> {
    register(w!("Shell_TrayWnd"), Some(tray_proc))?;
    register(w!("TrayNotifyWnd"), Some(plain_proc))?;
    let instance = unsafe { GetModuleHandleW(None) }.map_err(|e| e.to_string())?;
    let ex = WS_EX_TOOLWINDOW | WS_EX_TOPMOST;
    let hwnd = unsafe { CreateWindowExW(ex, w!("Shell_TrayWnd"), w!(""), WS_POPUP, 0, 0, 0, 0, None, None, Some(instance.into()), None) }
        .map_err(|e| format!("tray window: {e}"))?;
    let child = unsafe {
        CreateWindowExW(WINDOW_EX_STYLE(0), w!("TrayNotifyWnd"), w!(""), WS_CHILD, 0, 0, 0, 0, Some(hwnd), None, Some(instance.into()), None)
    };
    if let Err(e) = child {
        log::debug(&format!("tray: TrayNotifyWnd failed: {e}"));
    }
    Ok(hwnd)
}

unsafe extern "system" fn plain_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe { DefWindowProcW(hwnd, msg, wp, lp) }
}

unsafe extern "system" fn tray_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_COPYDATA => on_copydata(wp, lp),
        WM_CLOSE => {
            if SHARED.with_borrow(|s| s.as_ref().is_some_and(|s| s.stopping.load(Ordering::SeqCst))) {
                unsafe {
                    let _ = DestroyWindow(hwnd);
                }
            }
            LRESULT(0)
        }
        WM_DESTROY => {
            unsafe {
                let _ = RemovePropW(hwnd, BAND);
                PostQuitMessage(0);
            }
            LRESULT(0)
        }
        // Explorer's own messages. Registered ones are broadcasts, which
        // reach Explorer by themselves.
        m if m == WM_COMMAND || (WM_USER..FIRST_REGISTERED).contains(&m) => {
            if unsafe { InSendMessage() }.as_bool() {
                forward(m, wp, lp)
            } else {
                post_on(m, wp, lp);
                LRESULT(0)
            }
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wp, lp) },
    }
}

fn on_copydata(wp: WPARAM, lp: LPARAM) -> LRESULT {
    if lp.0 == 0 {
        return LRESULT(0);
    }
    // SAFETY: WM_COPYDATA's lParam is a COPYDATASTRUCT for the whole call.
    let cds = unsafe { &*(lp.0 as *const COPYDATASTRUCT) };
    let bytes: &[u8] = if cds.lpData.is_null() || cds.cbData == 0 {
        &[]
    } else {
        // SAFETY: lpData holds cbData bytes for the whole call.
        unsafe { std::slice::from_raw_parts(cds.lpData as *const u8, cds.cbData as usize) }
    };
    match cds.dwData {
        DATA_ICON => match parse_tray(bytes) {
            Some(m) => on_icon(&m, wp, lp),
            None => forward(WM_COPYDATA, wp, lp),
        },
        DATA_ICON_RECT => {
            let Some((what, id)) = parse_icon_query(bytes) else { return LRESULT(0) };
            let rect = SHARED.with_borrow(|s| s.as_ref().and_then(|s| lock(&s.rects).iter().find(|(i, _)| *i == id).map(|(_, r)| *r)));
            LRESULT(rect_answer(what, rect))
        }
        // App bars and anything else are Windows' taskbar's business.
        _ => forward(WM_COPYDATA, wp, lp),
    }
}

/// One `Shell_NotifyIcon` call: kept for our bar, then passed on so
/// Windows' taskbar keeps the same icons.
fn on_icon(m: &TrayMsg, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let icon = if m.flags & NIF_ICON != 0 && m.icon != 0 { copy_icon(m.icon) } else { None };
    let sig = if m.flags & NIF_ICON != 0 {
        match &icon {
            Some(ic) => crate::render::image::icon_signature(ic.handle()).map(|(hash, blank)| IconSig { hash, blank }),
            None => Some(IconSig { hash: 0, blank: true }),
        }
    } else {
        None
    };
    let hidden_toggle = if m.flags & NIF_STATE != 0 && m.state_mask & NIS_HIDDEN != 0 {
        Some(m.state & NIS_HIDDEN != 0)
    } else {
        None
    };
    let exe = if m.op == NIM_ADD { exe_of(m.hwnd) } else { String::new() };
    let Some((accepted, changed)) = SHARED.with_borrow(|s| {
        s.as_ref().map(|s| {
            let mut flash_changed = false;
            if m.op == NIM_DELETE {
                lock(&s.flashes).remove(m.id());
            } else if m.op == NIM_MODIFY {
                let mut flashes = lock(&s.flashes);
                let effective_sig = sig.or_else(|| {
                    hidden_toggle.map(|hidden| {
                        if hidden {
                            IconSig { hash: 0, blank: true }
                        } else {
                            flashes.last_visible(m.id()).unwrap_or(IconSig { hash: 1, blank: false })
                        }
                    })
                });
                if let Some(sig) = effective_sig {
                    let now = unsafe { GetTickCount64() };
                    flash_changed = flashes.note_icon(m.id(), sig, now);
                }
            } else if m.op == NIM_ADD
                && let Some(sig) = sig
            {
                let now = unsafe { GetTickCount64() };
                let _ = lock(&s.flashes).note_icon(m.id(), sig, now);
            }
            let (accepted, store_changed) = lock(&s.store).apply(m, icon, &exe);
            (accepted, store_changed || flash_changed)
        })
    }) else {
        return forward(WM_COPYDATA, wp, lp);
    };
    forward(WM_COPYDATA, wp, lp);
    if changed {
        SHARED.with_borrow(|s| s.iter().for_each(|s| s.tx.send(AppEvent::TrayChanged)));
    }
    LRESULT(accepted as isize)
}

fn copy_icon(v: u32) -> Option<Arc<OwnedIcon>> {
    let copy = unsafe { CopyIcon(HICON(wide_handle(v) as *mut _)) }.ok()?;
    Some(Arc::new(OwnedIcon(copy.0 as isize)))
}

/// The program of the window an icon belongs to.
fn exe_of(hwnd: u32) -> String {
    let mut pid = 0u32;
    unsafe { GetWindowThreadProcessId(HWND(wide_handle(hwnd) as *mut _), Some(&mut pid)) };
    if pid == 0 {
        return String::new();
    }
    crate::taskmgr::sys::exe_path(pid).unwrap_or_default()
}

/// Sends a message on to Windows' taskbar and returns its answer (0 when
/// Explorer isn't there or doesn't answer in time).
fn forward(msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let Some(tray) = explorer::explorer_main_tray() else { return LRESULT(0) };
    let mut result = 0usize;
    let ok = unsafe { SendMessageTimeoutW(tray, msg, wp, lp, SMTO_ABORTIFHUNG, FORWARD_MS, Some(&mut result)) };
    if ok.0 == 0 { LRESULT(0) } else { LRESULT(result as isize) }
}

/// Posts a message on to Windows' taskbar (it was posted to us).
fn post_on(msg: u32, wp: WPARAM, lp: LPARAM) {
    if let Some(tray) = explorer::explorer_main_tray() {
        unsafe {
            let _ = PostMessageW(Some(tray), msg, wp, lp);
        }
    }
}

/// The answer to "where is my icon?": its corner or its size packed as two
/// 16-bit halves, 0 when we don't show it.
pub fn rect_answer(what: u32, rect: Option<RectI>) -> isize {
    let pack = |lo: i32, hi: i32| ((lo as u16 as u32) | ((hi as u16 as u32) << 16)) as isize;
    match (what, rect) {
        (QUERY_POS, Some(r)) => pack(r.left, r.top),
        (QUERY_SIZE, Some(r)) => pack(r.width(), r.height()),
        _ => 0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn flash_tracker_catches_real_blinks_and_ignores_telemetry() {
        let mut t = FlashTracker::default();
        let wechat = TrayId::Window(1, 1);
        let normal = IconSig { hash: 0xAA, blank: false };
        let blank = IconSig { hash: 0, blank: true };
        // One-shot blank refresh must not raise the dock.
        assert!(!t.note_icon(wechat, normal, 1000));
        assert!(!t.note_icon(wechat, blank, 1400));
        assert!(!t.note_icon(wechat, normal, 1800));
        assert!(t.active(1900).is_empty());
        // Second consecutive blank pulse confirms real WeChat message flashing.
        assert!(t.note_icon(wechat, blank, 2200));
        assert_eq!(t.active(2300), vec![wechat]);
        // Dismissing returns to normal and settles promptly after adaptive recovery.
        assert!(!t.note_icon(wechat, normal, 2500));
        assert!(t.active(2500 + FLASH_RECOVER_MIN_MS + FLASH_RECOVER_PAD_MS + 1).is_empty());

        // Changing non-blank frames between blank pulses (e.g. avatar/badge changes) still triggers.
        let wecom = TrayId::Window(4, 1);
        let avatar_a = IconSig { hash: 0xA1, blank: false };
        let avatar_b = IconSig { hash: 0xB2, blank: false };
        assert!(!t.note_icon(wecom, normal, 1000));
        assert!(!t.note_icon(wecom, blank, 10_000));
        assert!(!t.note_icon(wecom, avatar_a, 10_450));
        assert!(t.note_icon(wecom, blank, 10_900));
        assert!(!t.note_icon(wecom, avatar_b, 11_350));
        assert!(t.active(11_700).contains(&wecom));

        // Slower blank blink (850ms half-cycle) stays pinned across the normal beat.
        let slow = TrayId::Window(5, 1);
        assert!(!t.note_icon(slow, normal, 1000));
        assert!(!t.note_icon(slow, blank, 10_000));
        assert!(!t.note_icon(slow, normal, 10_850));
        assert!(t.note_icon(slow, blank, 11_700));
        assert!(!t.note_icon(slow, normal, 12_550));
        assert!(t.active(13_350).contains(&slow));

        // Non-blank 2-frame blink (QQ) triggers after 3 strict flips < 920ms.
        let qq = TrayId::Window(2, 1);
        let alt = IconSig { hash: 0xBB, blank: false };
        assert!(!t.note_icon(qq, normal, 1000));
        assert!(!t.note_icon(qq, alt, 1400));
        assert!(!t.note_icon(qq, normal, 1800));
        assert!(t.note_icon(qq, alt, 2200));
        assert_eq!(t.active(2300), vec![qq]);

        // TrafficMonitor (1000ms updates, even oscillating 0 <-> 1) must never trigger.
        let meter = TrayId::Window(3, 1);
        for step in 0..10u64 {
            let sig = if step % 2 == 0 { normal } else { alt };
            assert!(!t.note_icon(meter, sig, 1000 + step * 1000));
        }
        assert!(!t.active(10_500).contains(&meter));
    }

    #[test]
    fn an_icon_rect_is_answered_as_corner_then_size() {
        let r = RectI { left: -40, top: 1000, right: -10, bottom: 1032 };
        assert_eq!(rect_answer(QUERY_POS, Some(r)), ((-40i32 as u16 as u32) | (1000 << 16)) as isize);
        assert_eq!(rect_answer(QUERY_SIZE, Some(r)), (30 | (32 << 16)) as isize);
        assert_eq!(rect_answer(QUERY_POS, None), 0);
        assert_eq!(rect_answer(7, Some(r)), 0);
    }

    /// Live check (run with --ignored): running apps re-add their icons to
    /// us when asked, as when Explorer restarts. Counts only.
    #[test]
    #[ignore]
    fn live_running_apps_add_their_icons() {
        use windows::Win32::UI::WindowsAndMessaging::{HWND_BROADCAST, RegisterWindowMessageW};
        let (tx, _rx) = EventSender::new(HWND::default());
        let host = TrayHost::start(tx).expect("tray host");
        host.ensure_first();
        unsafe {
            let created = RegisterWindowMessageW(w!("TaskbarCreated"));
            let _ = PostMessageW(Some(HWND_BROADCAST), created, WPARAM(0), LPARAM(0));
        }
        std::thread::sleep(std::time::Duration::from_secs(3));
        let icons = host.snapshot();
        host.stop();
        let settings = super::super::settings::read_settings();
        let count = |f: &dyn Fn(&Icon) -> bool| icons.iter().filter(|i| f(i)).count();
        println!(
            "icons {}, with picture {}, with tip {}, with program {}, with callback {}, hidden {}, guid {}, promoted {}",
            icons.len(),
            count(&|i| i.icon.is_some()),
            count(&|i| !i.tip.is_empty()),
            count(&|i| !i.exe.is_empty()),
            count(&|i| i.callback != 0),
            count(&|i| i.hidden),
            count(&|i| matches!(i.id, TrayId::Guid(_))),
            count(&|i| super::super::settings::is_promoted(&settings, match i.id { TrayId::Guid(g) => Some(g), _ => None }, i.uid, &i.exe)),
        );
        assert!(!icons.is_empty());
    }

    /// Live check (run with --ignored): at sign-in apps may add their icons
    /// while Windows' taskbar is in front, so we only take them over, with no
    /// way to click them. Asked again, their apps tell us. Counts only.
    #[test]
    #[ignore]
    fn live_icons_we_only_took_over_can_be_clicked_after_asking() {
        use windows::Win32::UI::WindowsAndMessaging::{FindWindowExW, GetShellWindow};
        let (tx, _rx) = EventSender::new(HWND::default());
        let host = TrayHost::start(tx).expect("tray host");
        // Explorer's own, also while the app runs with its dock.
        let pid_of = |h: HWND| {
            let mut pid = 0u32;
            unsafe { GetWindowThreadProcessId(h, Some(&mut pid)) };
            pid
        };
        let shell = pid_of(unsafe { GetShellWindow() });
        let mut tray = None;
        while let Ok(h) = unsafe { FindWindowExW(None, tray, w!("Shell_TrayWnd"), None) } {
            tray = Some(h);
            if pid_of(h) == shell {
                break;
            }
        }
        adopt_from(&host.shared, tray.expect("Windows' taskbar"));
        let (all, before) = (host.snapshot().len(), lock(&host.shared.store).silent().len());
        host.ask_silent();
        std::thread::sleep(Duration::from_secs(3));
        let after = lock(&host.shared.store).silent().len();
        host.stop();
        println!("icons {all}, not clickable: {before} before asking, {after} after");
        assert!(before > 0 && after < before);
    }

    /// Live check (run with --ignored): an app asking where its icon is
    /// (Shell_NotifyIconGetRect) reaches our window and gets our rect back.
    /// Everything else in that moment is passed on to Windows' taskbar.
    #[test]
    #[ignore]
    fn live_icon_rect_query_reaches_us() {
        use windows::Win32::Foundation::RECT;
        use windows::Win32::UI::Shell::{NOTIFYICONIDENTIFIER, Shell_NotifyIconGetRect};
        let (tx, _rx) = EventSender::new(HWND::default());
        let host = TrayHost::start(tx).expect("tray host");
        let me = host.hwnd();
        let r = RectI { left: 11, top: 22, right: 43, bottom: 54 };
        host.set_rects(vec![(TrayId::Window(me.0 as isize as u32, 7), r)]);
        host.ensure_first();
        let nii = NOTIFYICONIDENTIFIER { cbSize: size_of::<NOTIFYICONIDENTIFIER>() as u32, hWnd: me, uID: 7, ..Default::default() };
        let got = unsafe { Shell_NotifyIconGetRect(&nii) };
        host.stop();
        assert_eq!(got.ok(), Some(RECT { left: 11, top: 22, right: 43, bottom: 54 }));
    }
}
