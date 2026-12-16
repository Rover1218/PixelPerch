//! The Aladdin (genie) effect for app windows: a window going bends into its
//! app's button, and one coming back pours out of it.
//!
//! While the choice is on, a low-level mouse and keyboard hook on its own
//! thread notices a click on a window's close or minimize button
//! (WM_NCHITTEST = HTCLOSE or HTMINBUTTON), a click where an app draws its
//! own buttons, Alt+F4 and Win+Down; the system's own events say when a window
//! goes (minimized, hidden, destroyed) or comes back. The window is pictured
//! just before it goes; once it has really gone, a click-through layered
//! window plays the snapshot bending into the button (see `genie`), with the
//! system's own shrinking animation turned off meanwhile. Which effect plays
//! is the one `registry` offers under the name config.toml chose.
//!
//! The dock's own Close and Minimize commands call `closing` and `minimizing`
//! before posting, so they get the same effect. Everything is off while the
//! choice is Windows.

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::Graphics::Dwm::{
    DwmFlush, DwmGetWindowAttribute, DwmSetWindowAttribute, DWMWA_CLOAKED, DWMWA_TRANSITIONS_FORCEDISABLED,
};
use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::Accessibility::{HWINEVENTHOOK, SetWinEventHook, UnhookWinEvent};
use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_DOWN, VK_F4, VK_LWIN, VK_MENU, VK_RWIN};
use windows::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, DispatchMessageW, EVENT_OBJECT_DESTROY, EVENT_OBJECT_HIDE, EVENT_SYSTEM_MINIMIZEEND,
    EVENT_SYSTEM_MINIMIZESTART, GA_ROOT, GetAncestor, GetClassNameW, GetForegroundWindow, GetMessageW,
    IsIconic, IsWindow, IsWindowVisible, KBDLLHOOKSTRUCT, MSLLHOOKSTRUCT, MSG, OBJID_WINDOW, PM_NOREMOVE, PeekMessageW,
    PostThreadMessageW, SetWindowsHookExW, TranslateMessage, UnhookWindowsHookEx,
    WH_KEYBOARD_LL, WH_MOUSE_LL, WINEVENT_OUTOFCONTEXT, WINEVENT_SKIPOWNPROCESS, WM_APP, WM_KEYDOWN, WM_LBUTTONDOWN,
    WM_LBUTTONUP, WM_QUIT, WM_SYSKEYDOWN, WindowFromPoint,
};
use super::capture::{Snapshot, button_target_at, capture_window, is_app_window, slit_rect, title_button_at};
use super::overlay::Overlay;
use super::registry::{self, Effect, Kind};
use super::{genie, spots};
use crate::layout::RectI;
use crate::log;

const WM_MOUSE_ACT: u32 = WM_APP + 1;
const WM_KEY_ACT: u32 = WM_APP + 2;
/// How long the window is given to go after a close or minimize is asked
/// for; an editor showing "Save changes?" stays open and gets no animation.
const GONE_WAIT_MS: u64 = 90;
/// One close or minimize noticed twice (a click and the system's event)
/// plays only once.
const SAME_WINDOW_MS: u64 = 600;


enum Msg {
    /// The window is going: bend it into its button.
    Show { hwnd: isize, snapshot: Snapshot, kind: Kind },
    /// The window is coming back: pour it out of its button.
    Restore { hwnd: isize },
    Stop,
}

/// Where the effect jobs go, for `closing` and `minimizing` on other threads.
static SENDER: Mutex<Option<Sender<Msg>>> = Mutex::new(None);
/// Whether the effect is running (so `closing` costs nothing while off).
static ACTIVE: AtomicBool = AtomicBool::new(false);
/// The hook thread's id, for posting it mouse and key notices.
static HOOK_TID: AtomicU32 = AtomicU32::new(0);
/// The last window sent for an effect, with when.
static LAST: Mutex<Option<(isize, Instant)>> = Mutex::new(None);
/// The last window sent for a restore, with when (a minimize and a restore
/// of the same window are separate animations).
static LAST_RESTORE: Mutex<Option<(isize, Instant)>> = Mutex::new(None);
/// Windows pictured before they went (a title bar button, a taskbar spot),
/// for when the system says one is closing or minimizing.
static PRE: Mutex<Vec<Pre>> = Mutex::new(Vec::new());
/// A picture kept for a window that may be about to go.
struct Pre {
    hwnd: isize,
    snapshot: Snapshot,
    at: Instant,
}
/// How long a picture is kept for its window to go.
const PRE_KEEP: Duration = Duration::from_secs(3);
/// How long a restored window is left to settle before it is pictured.
const RESTORE_SETTLE_MS: u64 = 140;
/// The window whose system minimize animation was turned off, until ours
/// has played (then it is turned back on).
static MUTED: Mutex<Option<(isize, Instant)>> = Mutex::new(None);

/// The Aladdin window effect and its two threads; dropping it turns the
/// effect off and gives the mouse and keyboard back untouched.
pub struct AladdinClose {
    thread_id: u32,
    hook: Option<JoinHandle<()>>,
    render: Option<JoinHandle<()>>,
    sender: Sender<Msg>,
    stop: Arc<AtomicBool>,
}

impl AladdinClose {
    /// Starts the effect named `name` (see `registry`), if it is one.
    pub fn start(name: &str) -> Result<AladdinClose, String> {
        let (tx, rx) = mpsc::channel::<Msg>();
        let stop = Arc::new(AtomicBool::new(false));
        let stop_render = stop.clone();
        let chosen = name.to_string();
        let render = std::thread::Builder::new()
            .name("aladdin-anim".into())
            .spawn(move || render_loop(rx, stop_render, &chosen))
            .map_err(|e| format!("aladdin animation thread: {e}"))?;
        let (ready_tx, ready_rx) = mpsc::channel();
        let tx_hook = tx.clone();
        let stop_hook = stop.clone();
        let hook = match std::thread::Builder::new().name("aladdin-hooks".into()).spawn(move || hook_loop(tx_hook, &ready_tx, stop_hook)) {
            Ok(h) => h,
            Err(e) => {
                let _ = tx.send(Msg::Stop);
                let _ = render.join();
                return Err(format!("aladdin hook thread: {e}"));
            }
        };
        match ready_rx.recv() {
            Ok(Ok(thread_id)) => {
                *SENDER.lock().unwrap_or_else(|e| e.into_inner()) = Some(tx.clone());
                ACTIVE.store(true, Ordering::Release);
                Ok(AladdinClose { thread_id, hook: Some(hook), render: Some(render), sender: tx, stop })
            }
            Ok(Err(e)) => {
                stop.store(true, Ordering::Relaxed);
                let _ = tx.send(Msg::Stop);
                let _ = hook.join();
                let _ = render.join();
                Err(e)
            }
            Err(_) => {
                stop.store(true, Ordering::Relaxed);
                let _ = tx.send(Msg::Stop);
                let _ = hook.join();
                let _ = render.join();
                Err("aladdin hook thread ended early".into())
            }
        }
    }
}

impl Drop for AladdinClose {
    fn drop(&mut self) {
        ACTIVE.store(false, Ordering::Release);
        *SENDER.lock().unwrap_or_else(|e| e.into_inner()) = None;
        self.stop.store(true, Ordering::Relaxed);
        if self.thread_id != 0 {
            unsafe {
                let _ = PostThreadMessageW(self.thread_id, WM_QUIT, WPARAM(0), LPARAM(0));
            }
        }
        let _ = self.sender.send(Msg::Stop);
        if let Some(h) = self.hook.take() {
            let _ = h.join();
        }
        if let Some(r) = self.render.take() {
            let _ = r.join();
        }
    }
}

/// Whether this window was sent for an effect a moment ago.
fn recently_sent(h: isize) -> bool {
    let last = LAST.lock().unwrap_or_else(|e| e.into_inner());
    last.is_some_and(|(w, at)| w == h && at.elapsed() < Duration::from_millis(SAME_WINDOW_MS))
}

/// Whether this window was sent for a restore a moment ago.
fn recently_restored(h: isize) -> bool {
    let last = LAST_RESTORE.lock().unwrap_or_else(|e| e.into_inner());
    last.is_some_and(|(w, at)| w == h && at.elapsed() < Duration::from_millis(SAME_WINDOW_MS))
}

/// Keeps a picture of a window that may be about to go.
fn remember(snapshot: Snapshot, hwnd: isize) {
    let mut pre = PRE.lock().unwrap_or_else(|e| e.into_inner());
    pre.retain(|p| p.at.elapsed() < PRE_KEEP && p.hwnd != hwnd);
    pre.push(Pre { hwnd, snapshot, at: Instant::now() });
    if pre.len() > 4 {
        pre.remove(0);
    }
}

/// The picture kept for `h`, taken just before it went.
fn take_pre(h: isize) -> Option<Snapshot> {
    let mut pre = PRE.lock().unwrap_or_else(|e| e.into_inner());
    let i = pre.iter().position(|p| p.hwnd == h && p.at.elapsed() < PRE_KEEP)?;
    Some(pre.remove(i).snapshot)
}

/// Sends a window's snapshot to be poured back out of its button.
fn send_restore(hwnd: isize) {
    let now = Instant::now();
    {
        let mut last = LAST_RESTORE.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((w, at)) = *last
            && w == hwnd
            && now.duration_since(at) < Duration::from_millis(SAME_WINDOW_MS)
        {
            return;
        }
        *last = Some((hwnd, now));
    }
    let sender = SENDER.lock().unwrap_or_else(|e| e.into_inner()).clone();
    if let Some(tx) = sender {
        let _ = tx.send(Msg::Restore { hwnd });
    }
}

/// Sends one window's snapshot to the animation thread, unless the same
/// window is already on its way from another notice. False when it was not
/// sent.
fn send(hwnd: isize, snapshot: Snapshot, kind: Kind) -> bool {
    let now = Instant::now();
    {
        let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((w, at)) = *last
            && w == hwnd
            && now.duration_since(at) < Duration::from_millis(SAME_WINDOW_MS)
        {
            return false;
        }
        *last = Some((hwnd, now));
    }
    let sender = SENDER.lock().unwrap_or_else(|e| e.into_inner()).clone();
    match sender {
        Some(tx) => tx.send(Msg::Show { hwnd, snapshot, kind }).is_ok(),
        None => false,
    }
}

/// Before posting WM_CLOSE to `h` (raw handle), pictures it and queues the
/// close animation, when the effect is on.
pub fn closing(h: isize) {
    if !ACTIVE.load(Ordering::Acquire) || recently_sent(h) {
        return;
    }
    let hwnd = HWND(h as *mut _);
    // Windows would draw its own shrinking window under ours.
    mute(h);
    match capture_window(hwnd) {
        Some(snapshot) => {
            if !send(h, snapshot, Kind::Close) {
                give_back(h);
            }
        }
        None => give_back(h),
    }
}

/// Before bringing `h` (raw handle) back from minimized: turns the system's
/// own restore animation off, so only the genie shows.
pub fn restoring(h: isize) {
    if !ACTIVE.load(Ordering::Acquire) {
        return;
    }
    mute(h);
}

/// Before minimizing `h` (raw handle), pictures it and queues the animation,
/// when the effect is on.
pub fn minimizing(h: isize) {
    if !ACTIVE.load(Ordering::Acquire) || recently_sent(h) {
        return;
    }
    let hwnd = HWND(h as *mut _);
    mute(h);
    match capture_window(hwnd) {
        Some(snapshot) => {
            if !send(h, snapshot, Kind::Minimize) {
                give_back(h);
            }
        }
        None => give_back(h),
    }
}

/// Whether the window has gone, hidden or been minimized since it was
/// pictured.
fn window_gone(h: isize) -> bool {
    let hwnd = HWND(h as *mut _);
    unsafe {
        if !IsWindow(Some(hwnd)).as_bool() || !IsWindowVisible(hwnd).as_bool() || IsIconic(hwnd).as_bool() {
            return true;
        }
        let mut cloaked = 0u32;
        let _ = DwmGetWindowAttribute(hwnd, DWMWA_CLOAKED, (&raw mut cloaked).cast(), size_of::<u32>() as u32);
        cloaked != 0
    }
}

fn wait_gone(h: isize, stop: &AtomicBool) -> bool {
    let start = Instant::now();
    loop {
        if stop.load(Ordering::Relaxed) {
            return false;
        }
        if window_gone(h) {
            return true;
        }
        if start.elapsed().as_millis() as u64 >= GONE_WAIT_MS {
            return false;
        }
        std::thread::sleep(Duration::from_millis(6));
    }
}

// --- The animation thread -------------------------------------------------

/// Which way a sheet pours: into the button (a window going) or out of it
/// (a window coming back).
#[derive(Clone, Copy, PartialEq, Eq)]
enum Pour {
    In,
    Out,
}

fn render_loop(rx: mpsc::Receiver<Msg>, stop: Arc<AtomicBool>, name: &str) {
    let mut overlay: Option<Overlay> = None;
    while let Ok(msg) = rx.recv() {
        match msg {
            Msg::Stop => break,
            Msg::Show { hwnd, snapshot, kind } => {
                let Some(effect) = registry::find(kind, name) else { continue };
                let target = target_for(&snapshot);
                let gone = wait_gone(hwnd, &stop);
                give_back(hwnd);
                if !gone {
                    continue;
                }
                let Some(win) = overlay_for(&mut overlay) else { continue };
                play(win, &snapshot, target, &stop, Pour::In, effect, kind);
            }
            Msg::Restore { hwnd } => {
                let Some(effect) = registry::find(Kind::Restore, name) else { continue };
                // Let Windows finish its own restore animation before
                // picturing the window, or the picture is of a window in
                // motion.
                std::thread::sleep(Duration::from_millis(RESTORE_SETTLE_MS));
                let window = HWND(hwnd as *mut _);
                if unsafe { is_app_window(window) }
                    && let Some(snapshot) = capture_window(window)
                {
                    let target = target_for(&snapshot);
                    if let Some(win) = overlay_for(&mut overlay) {
                        play(win, &snapshot, target, &stop, Pour::Out, effect, Kind::Restore);
                    }
                }
                give_back(hwnd);
            }
        }
    }
}

/// The overlay window, made the first time one is needed.
fn overlay_for(overlay: &mut Option<Overlay>) -> Option<&mut Overlay> {
    if overlay.is_none() {
        match Overlay::new() {
            Ok(o) => *overlay = Some(o),
            Err(e) => {
                log::debug(&e);
                return None;
            }
        }
    }
    overlay.as_mut()
}

/// Where the sheet goes: the app's button (the dock knows where it is,
/// Windows' taskbar is asked), or the bottom of the screen as a last resort.
fn target_for(snapshot: &Snapshot) -> RectI {
    snapshot
        .spot
        .or_else(|| spots::taskbar_of(snapshot.rect, &snapshot.app))
        .map(spots::icon_rect)
        .unwrap_or_else(|| slit_rect(snapshot.rect))
}

/// Plays an effect until its spring has landed: a window going is bent into
/// its button over everything; one coming back pours out from under it.
fn play(
    overlay: &mut Overlay,
    snap: &Snapshot,
    target: RectI,
    stop: &AtomicBool,
    pour: Pour,
    effect: &'static dyn Effect,
    kind: Kind,
) {
    let started = Instant::now();
    let mut last = started;
    let mut spring = effect.spring(kind);
    let mut shown = false;
    loop {
        if stop.load(Ordering::Relaxed) {
            break;
        }
        let now = Instant::now();
        if now.duration_since(started).as_millis() as u64 > genie::MAX_MS {
            break;
        }
        spring.step(now.duration_since(last).as_secs_f32());
        last = now;
        let q = match pour {
            Pour::In => spring.value(),
            Pour::Out => 1.0 - spring.value(),
        };
        let frame = effect.frame(kind, snap.rect, target, snap.w, snap.h, &snap.px, q);
        if frame.rect.width() <= 0 || frame.rect.height() <= 0 {
            break;
        }
        overlay.draw(&frame);
        if !shown {
            overlay.show(effect.behind(kind));
            shown = true;
        }
        if spring.done() {
            break;
        }
        if unsafe { DwmFlush() }.is_err() {
            std::thread::sleep(Duration::from_millis(16));
        }
    }
    overlay.hide();
}

// --- The hook thread ------------------------------------------------------

fn hook_loop(_tx: Sender<Msg>, ready: &Sender<Result<u32, String>>, stop: Arc<AtomicBool>) {
    // Picturing a window reads its app id from a shell property store, which
    // wants COM on this thread too.
    let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
    let mut msg = MSG::default();
    let id = unsafe {
        // Give the thread its message queue before anyone posts to it.
        let _ = PeekMessageW(&mut msg, None, 0, 0, PM_NOREMOVE);
        GetCurrentThreadId()
    };
    let module = match unsafe { GetModuleHandleW(None) } {
        Ok(m) => m,
        Err(e) => {
            let _ = ready.send(Err(format!("aladdin hooks: {e}")));
            return;
        }
    };
    let mouse = match unsafe { SetWindowsHookExW(WH_MOUSE_LL, Some(mouse_hook), Some(module.into()), 0) } {
        Ok(h) => h,
        Err(e) => {
            let _ = ready.send(Err(format!("aladdin mouse hook: {e}")));
            return;
        }
    };
    let key = match unsafe { SetWindowsHookExW(WH_KEYBOARD_LL, Some(key_hook), Some(module.into()), 0) } {
        Ok(h) => h,
        Err(e) => {
            unsafe {
                let _ = UnhookWindowsHookEx(mouse);
            }
            let _ = ready.send(Err(format!("aladdin key hook: {e}")));
            return;
        }
    };
    // Windows going, coming back, being hidden or destroyed: caught as a
    // backstop for whatever the mouse and key hooks miss (Windows' taskbar,
    // Win+M, a title bar button drawn by the app itself).
    let mut win_events = Vec::new();
    for (first, last) in [(EVENT_SYSTEM_MINIMIZESTART, EVENT_SYSTEM_MINIMIZEEND), (EVENT_OBJECT_DESTROY, EVENT_OBJECT_HIDE)] {
        win_events.push(unsafe {
            SetWinEventHook(first, last, None, Some(on_event), 0, 0, WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS)
        });
    }
    HOOK_TID.store(id, Ordering::Relaxed);
    let _ = ready.send(Ok(id));

    let mut pending: Option<(isize, Snapshot)> = None;
    while unsafe { GetMessageW(&mut msg, None, 0, 0) }.0 > 0 {
        if stop.load(Ordering::Relaxed) {
            break;
        }
        match msg.message {
            WM_MOUSE_ACT => {
                let event = msg.wParam.0 as u32;
                let packed = msg.lParam.0 as u32;
                let x = (packed & 0xFFFF) as u16 as i16 as i32;
                let y = ((packed >> 16) & 0xFFFF) as u16 as i16 as i32;
                if event == WM_LBUTTONDOWN {
                    pending = None;
                    give_back_stale();
                    if let Some(hwnd) = button_target_at(x, y) {
                        if let Some(snapshot) = capture_window(hwnd) {
                            mute(hwnd.0 as isize);
                            pending = Some((hwnd.0 as isize, snapshot));
                        }
                    } else if over_taskbar(x, y) {
                        // Windows' taskbar minimizes the foreground window on
                        // release; picture it now, before it becomes iconic.
                        remember_foreground();
                    } else if let Some(hwnd) = title_button_at(x, y) {
                        // An app that draws its own buttons: the system's
                        // events tell us when it really goes.
                        if let Some(snapshot) = capture_window(hwnd) {
                            remember(snapshot, hwnd.0 as isize);
                        }
                    }
                } else if event == WM_LBUTTONUP {
                    if let Some((h, snapshot)) = pending.take() {
                        // The click may already have closed or minimized the
                        // window; if it is still on the button, or already
                        // gone, play.
                        let on_button = button_target_at(x, y).is_some_and(|w| w.0 as isize == h);
                        let gone = window_gone(h);
                        if (on_button || gone) && !stop.load(Ordering::Relaxed) {
                            send(h, snapshot, Kind::Minimize);
                        } else {
                            give_back(h);
                        }
                    }
                }
            }
            WM_KEY_ACT => {
                // Alt+F4 closes and Win+Down minimizes the window in front:
                // picture it; the animation thread checks that it really goes.
                unsafe {
                    let front = GetForegroundWindow();
                    if !front.is_invalid() && is_app_window(front) {
                        let h = front.0 as isize;
                        if !recently_sent(h) {
                            mute(h);
                            match capture_window(front) {
                                Some(snapshot) => {
                                    if !send(h, snapshot, Kind::Minimize) {
                                        give_back(h);
                                    }
                                }
                                None => give_back(h),
                            }
                        }
                    }
                }
            }
            // The WinEvent hook is delivered through the thread's messages.
            _ => unsafe {
                let _ = TranslateMessage(&msg);
                let _ = DispatchMessageW(&msg);
            },
        }
    }
    HOOK_TID.store(0, Ordering::Relaxed);
    unsafe {
        for hook in win_events {
            if !hook.0.is_null() {
                let _ = UnhookWinEvent(hook);
            }
        }
        let _ = UnhookWindowsHookEx(mouse);
        let _ = UnhookWindowsHookEx(key);
    }
}

unsafe extern "system" fn mouse_hook(code: i32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if code >= 0 {
        let event = wp.0 as u32;
        if event == WM_LBUTTONDOWN || event == WM_LBUTTONUP {
            // SAFETY: for HC_ACTION, lParam is the mouse event's MSLLHOOKSTRUCT.
            let m = unsafe { &*(lp.0 as *const MSLLHOOKSTRUCT) };
            let packed = ((m.pt.x as i16 as u16 as u32) | ((m.pt.y as i16 as u16 as u32) << 16)) as isize;
            let tid = HOOK_TID.load(Ordering::Relaxed);
            if tid != 0 {
                unsafe {
                    let _ = PostThreadMessageW(tid, WM_MOUSE_ACT, WPARAM(event as usize), LPARAM(packed));
                }
            }
        }
    }
    unsafe { CallNextHookEx(None, code, wp, lp) }
}

unsafe extern "system" fn key_hook(code: i32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if code >= 0 {
        let event = wp.0 as u32;
        if event == WM_KEYDOWN || event == WM_SYSKEYDOWN {
            // SAFETY: for HC_ACTION, lParam is the key event's KBDLLHOOKSTRUCT.
            let k = unsafe { &*(lp.0 as *const KBDLLHOOKSTRUCT) };
            let tid = HOOK_TID.load(Ordering::Relaxed);
            if tid != 0 {
                let alt = unsafe { GetAsyncKeyState(VK_MENU.0 as i32) } < 0;
                let win = unsafe { GetAsyncKeyState(VK_LWIN.0 as i32) } < 0
                    || unsafe { GetAsyncKeyState(VK_RWIN.0 as i32) } < 0;
                let hot = (k.vkCode == u32::from(VK_F4.0) && alt) || (k.vkCode == u32::from(VK_DOWN.0) && win);
                if hot {
                    unsafe {
                        let _ = PostThreadMessageW(tid, WM_KEY_ACT, WPARAM(0), LPARAM(0));
                    }
                }
            }
        }
    }
    unsafe { CallNextHookEx(None, code, wp, lp) }
}

/// Something happened to a window: it started or ended minimizing, or it
/// was hidden or destroyed (a close).
unsafe extern "system" fn on_event(
    _hook: HWINEVENTHOOK,
    event: u32,
    hwnd: HWND,
    object: i32,
    child: i32,
    _thread: u32,
    _time: u32,
) {
    if hwnd.is_invalid() || object != OBJID_WINDOW.0 || child != 0 {
        return;
    }
    match event {
        EVENT_SYSTEM_MINIMIZESTART => minimize_seen(hwnd.0 as isize),
        EVENT_SYSTEM_MINIMIZEEND => restore_seen(hwnd.0 as isize),
        EVENT_OBJECT_DESTROY | EVENT_OBJECT_HIDE => hide_seen(hwnd.0 as isize),
        _ => {}
    }
}

fn minimize_seen(h: isize) {
    if !ACTIVE.load(Ordering::Acquire) || recently_sent(h) {
        return;
    }
    let hwnd = HWND(h as *mut _);
    if unsafe { is_app_window(hwnd) } {
        if let Some(snapshot) = capture_window(hwnd) {
            send(h, snapshot, Kind::Minimize);
        }
        return;
    }
    // By the time the system says a window is minimizing it is often already
    // iconic; use the picture taken just before.
    if let Some(snapshot) = take_pre(h) {
        send(h, snapshot, Kind::Minimize);
    }
}

/// A window was hidden or destroyed: if it was pictured just before, it is
/// going away, and the sheet follows it.
fn hide_seen(h: isize) {
    if !ACTIVE.load(Ordering::Acquire) || recently_sent(h) {
        return;
    }
    if let Some(snapshot) = take_pre(h) {
        send(h, snapshot, Kind::Close);
    }
}

/// A window came back from being minimized: pour it out of its button.
fn restore_seen(h: isize) {
    if !ACTIVE.load(Ordering::Acquire) || recently_restored(h) {
        return;
    }
    // The picture is taken once the system's own restore animation is over
    // (see the animation thread), or it catches the window half way.
    send_restore(h);
}

/// Pictures the foreground app window before a taskbar click can minimize it.
fn remember_foreground() {
    unsafe {
        let front = GetForegroundWindow();
        if !front.is_invalid() && is_app_window(front) {
            let h = front.0 as isize;
            if let Some(snapshot) = capture_window(front) {
                // The system's own shrink into the taskbar would show under
                // the genie; ours is the only one until it has played.
                mute(h);
                remember(snapshot, h);
            }
        }
    }
}

/// Turns the system's own minimize and restore animation for window `h`
/// off (or back on), so the genie is the only one.
fn set_transitions(h: isize, disabled: bool) {
    let hwnd = HWND(h as *mut _);
    if hwnd.is_invalid() {
        return;
    }
    let value: i32 = i32::from(disabled);
    unsafe {
        let _ = DwmSetWindowAttribute(hwnd, DWMWA_TRANSITIONS_FORCEDISABLED, (&raw const value).cast(), size_of::<i32>() as u32);
    }
}

/// Turns the system animation for `h` off and remembers it, until
/// `give_back`.
fn mute(h: isize) {
    if h == 0 {
        return;
    }
    set_transitions(h, true);
    *MUTED.lock().unwrap_or_else(|e| e.into_inner()) = Some((h, Instant::now()));
}

/// Turns the system animation for `h` back on.
fn give_back(h: isize) {
    {
        let mut muted = MUTED.lock().unwrap_or_else(|e| e.into_inner());
        if muted.is_some_and(|(w, _)| w == h) {
            *muted = None;
        }
    }
    set_transitions(h, false);
}

/// Gives back a window muted long ago whose animation never came (a click
/// that closed or minimized nothing).
fn give_back_stale() {
    let old = {
        let mut muted = MUTED.lock().unwrap_or_else(|e| e.into_inner());
        match *muted {
            Some((h, at)) if at.elapsed() > Duration::from_millis(1500) => {
                *muted = None;
                Some(h)
            }
            _ => None,
        }
    };
    if let Some(h) = old {
        set_transitions(h, false);
    }
}

/// Whether `(x, y)` is over Windows' taskbar or the dock's bar.
fn over_taskbar(x: i32, y: i32) -> bool {
    unsafe {
        let under = WindowFromPoint(POINT { x, y });
        if under.is_invalid() {
            return false;
        }
        let root = GetAncestor(under, GA_ROOT);
        if root.is_invalid() {
            return false;
        }
        let mut name = [0u16; 64];
        let n = GetClassNameW(root, &mut name).max(0) as usize;
        let class = String::from_utf16_lossy(&name[..n]);
        matches!(class.as_str(), "Shell_TrayWnd" | "Shell_SecondaryTrayWnd" | "PixelPerchBar")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_window_handle_is_needed_to_animate_a_close() {
        // `closing` does nothing while the effect is off.
        assert!(!ACTIVE.load(Ordering::Acquire));
        closing(0);
        minimizing(0);
    }
}
