//! The Aladdin (genie) effect for app windows: closing or minimizing bends
//! the window into the dock.
//!
//! While the choice is on, a low-level mouse and keyboard hook on its own
//! thread notices a click on a window's close or minimize button
//! (WM_NCHITTEST = HTCLOSE or HTMINBUTTON), Alt+F4, Win+Down, and the
//! system's minimize event (Windows' taskbar, Win+M...). The window is
//! pictured just before it goes; once it has really gone (closed, hidden or
//! minimized), a click-through layered window plays the snapshot bending into
//! the app's button on the dock or on Windows' taskbar (see `genie`), with
//! the system's own shrinking animation turned off meanwhile.
//!
//! The dock's own Close and Minimize commands call `closing` and `minimizing`
//! before posting, so they get the same effect. Everything is off while the
//! choice is Windows.

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM};
use windows::Win32::Graphics::Dwm::{
    DwmFlush, DwmGetWindowAttribute, DwmSetWindowAttribute, DWMWA_CLOAKED, DWMWA_EXTENDED_FRAME_BOUNDS, DWMWA_TRANSITIONS_FORCEDISABLED,
};
use windows::Win32::Graphics::Gdi::{
    AC_SRC_ALPHA, AC_SRC_OVER, BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BLENDFUNCTION, CreateCompatibleDC, CreateDIBSection,
    DIB_RGB_COLORS, DeleteDC, DeleteObject, GetDC, ReleaseDC, SelectObject,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::Accessibility::{HWINEVENTHOOK, SetWinEventHook, UnhookWinEvent};
use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_DOWN, VK_F4, VK_LWIN, VK_MENU, VK_RWIN};
use windows::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, EVENT_SYSTEM_MINIMIZESTART,
    GA_ROOT, GetAncestor, GetClassNameW, GetForegroundWindow, GetMessageW, GetWindowRect, HTCLOSE, HTMINBUTTON,
    HWND_TOPMOST, IsIconic, IsWindow, IsWindowVisible, KBDLLHOOKSTRUCT, MSG, MSLLHOOKSTRUCT, PM_NOREMOVE, PeekMessageW,
    PostThreadMessageW, RegisterClassExW, SMTO_ABORTIFHUNG, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_SHOWWINDOW,
    SendMessageTimeoutW, SetWindowPos, SetWindowsHookExW, ShowWindow, SW_HIDE, SW_SHOWNOACTIVATE, TranslateMessage,
    ULW_ALPHA, UnhookWindowsHookEx, UpdateLayeredWindow, WH_KEYBOARD_LL, WH_MOUSE_LL, WINEVENT_OUTOFCONTEXT,
    WINEVENT_SKIPOWNPROCESS, WNDCLASSEXW, WM_APP, WM_KEYDOWN, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_NCHITTEST, WM_QUIT,
    WM_SYSKEYDOWN, WindowFromPoint, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT,
    WS_POPUP,
};
use windows::core::{PCWSTR, w};

use super::{genie, spots};
use crate::layout::RectI;
use crate::log;

const OVERLAY_CLASS: PCWSTR = w!("PixelPerchAladdin");
const WM_MOUSE_ACT: u32 = WM_APP + 1;
const WM_KEY_ACT: u32 = WM_APP + 2;
/// How long the window is given to go after a close or minimize is asked
/// for; an editor showing "Save changes?" stays open and gets no animation.
const GONE_WAIT_MS: u64 = 90;
/// One close or minimize noticed twice (a click and the system's event)
/// plays only once.
const SAME_WINDOW_MS: u64 = 600;

struct Snapshot {
    rect: RectI,
    /// Where the sheet lands, when the dock already knows: its app's button.
    spot: Option<RectI>,
    /// What the app is, to find its button on Windows' taskbar later.
    app: spots::AppKey,
    w: usize,
    h: usize,
    /// Opaque BGRA, top-down.
    px: Vec<u8>,
}

enum Msg {
    Show { hwnd: isize, snapshot: Snapshot },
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
/// A window pictured when a taskbar was pressed, before the system minimized it.
static PRE: Mutex<Option<(isize, Snapshot, Instant)>> = Mutex::new(None);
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
    pub fn start() -> Result<AladdinClose, String> {
        let (tx, rx) = mpsc::channel::<Msg>();
        let stop = Arc::new(AtomicBool::new(false));
        let stop_render = stop.clone();
        let render = std::thread::Builder::new()
            .name("aladdin-anim".into())
            .spawn(move || render_loop(rx, stop_render))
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

/// Sends one window's snapshot to the animation thread, unless the same
/// window is already on its way from another notice. False when it was not
/// sent.
fn send(hwnd: isize, snapshot: Snapshot) -> bool {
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
        Some(tx) => tx.send(Msg::Show { hwnd, snapshot }).is_ok(),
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
            if !send(h, snapshot) {
                give_back(h);
            }
        }
        None => give_back(h),
    }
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
            if !send(h, snapshot) {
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

unsafe extern "system" fn overlay_wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe { DefWindowProcW(hwnd, msg, wp, lp) }
}

fn create_overlay() -> Result<HWND, String> {
    unsafe {
        let instance = GetModuleHandleW(None).map_err(|e| e.to_string())?;
        let wc = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(overlay_wndproc),
            hInstance: instance.into(),
            lpszClassName: OVERLAY_CLASS,
            ..Default::default()
        };
        // Registering twice (after a stop and start) is fine.
        let _ = RegisterClassExW(&wc);
        CreateWindowExW(
            WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE,
            OVERLAY_CLASS,
            w!(""),
            WS_POPUP,
            0,
            0,
            1,
            1,
            None,
            None,
            Some(instance.into()),
            None,
        )
        .map_err(|e| format!("aladdin overlay: {e}"))
    }
}

fn render_loop(rx: mpsc::Receiver<Msg>, stop: Arc<AtomicBool>) {
    let mut overlay: Option<HWND> = None;
    while let Ok(msg) = rx.recv() {
        match msg {
            Msg::Stop => break,
            Msg::Show { hwnd, snapshot } => {
                // The sheet goes to the app's button: the dock knows where it
                // is, Windows' taskbar is asked, and the bottom of the screen
                // is the last resort.
                let target = snapshot
                    .spot
                    .or_else(|| spots::taskbar_of(snapshot.rect, &snapshot.app))
                    .map(spots::icon_rect)
                    .unwrap_or_else(|| slit_rect(snapshot.rect));
                let gone = wait_gone(hwnd, &stop);
                give_back(hwnd);
                if !gone {
                    continue;
                }
                if overlay.is_none() {
                    match create_overlay() {
                        Ok(h) => overlay = Some(h),
                        Err(e) => {
                            log::debug(&e);
                            continue;
                        }
                    }
                }
                let Some(win) = overlay else { continue };
                play(win, &snapshot, target, &stop);
            }
        }
    }
    if let Some(h) = overlay {
        unsafe {
            let _ = DestroyWindow(h);
        }
    }
}

fn play(hwnd: HWND, snap: &Snapshot, target: RectI, stop: &AtomicBool) {
    let start = Instant::now();
    let mut shown = false;
    loop {
        if stop.load(Ordering::Relaxed) {
            break;
        }
        let q = (start.elapsed().as_secs_f32() * 1000.0) / genie::DURATION_MS as f32;
        if q >= 1.0 {
            break;
        }
        let frame = genie::warp(snap.rect, target, snap.w, snap.h, &snap.px, q);
        if frame.rect.width() <= 0 || frame.rect.height() <= 0 {
            break;
        }
        draw_layered(hwnd, &frame);
        if !shown {
            unsafe {
                let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
                let _ = SetWindowPos(
                    hwnd,
                    Some(HWND_TOPMOST),
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW,
                );
            }
            shown = true;
        }
        if unsafe { DwmFlush() }.is_err() {
            std::thread::sleep(Duration::from_millis(16));
        }
    }
    unsafe {
        let _ = ShowWindow(hwnd, SW_HIDE);
    }
}

fn draw_layered(hwnd: HWND, frame: &genie::Frame) {
    let (w, h) = (frame.rect.width(), frame.rect.height());
    if w <= 0 || h <= 0 {
        return;
    }
    unsafe {
        let screen = GetDC(None);
        let dc = CreateCompatibleDC(Some(screen));
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w,
                // From the top down.
                biHeight: -h,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits = std::ptr::null_mut();
        let made = CreateDIBSection(Some(dc), &info, DIB_RGB_COLORS, &mut bits, None, 0);
        if let Ok(bmp) = made {
            let n = (w as usize * h as usize * 4).min(frame.px.len());
            if !bits.is_null() && n > 0 {
                std::ptr::copy_nonoverlapping(frame.px.as_ptr(), bits.cast::<u8>(), n);
            }
            let old = SelectObject(dc, bmp.into());
            let dst = POINT { x: frame.rect.left, y: frame.rect.top };
            let size = SIZE { cx: w, cy: h };
            let src = POINT { x: 0, y: 0 };
            let blend = BLENDFUNCTION {
                BlendOp: AC_SRC_OVER as u8,
                BlendFlags: 0,
                SourceConstantAlpha: 255,
                AlphaFormat: AC_SRC_ALPHA as u8,
            };
            let _ = UpdateLayeredWindow(
                hwnd,
                None,
                Some(&dst as *const POINT),
                Some(&size as *const SIZE),
                Some(dc),
                Some(&src as *const POINT),
                COLORREF(0),
                Some(&blend as *const BLENDFUNCTION),
                ULW_ALPHA,
            );
            SelectObject(dc, old);
            let _ = DeleteObject(bmp.into());
        }
        let _ = DeleteDC(dc);
        ReleaseDC(None, screen);
    }
}

// --- The hook thread ------------------------------------------------------

fn hook_loop(_tx: Sender<Msg>, ready: &Sender<Result<u32, String>>, stop: Arc<AtomicBool>) {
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
    // Minimizing from Windows' taskbar or Win+M: caught as a backstop.
    let win_event = unsafe {
        SetWinEventHook(
            EVENT_SYSTEM_MINIMIZESTART,
            EVENT_SYSTEM_MINIMIZESTART,
            None,
            Some(on_minimize),
            0,
            0,
            WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS,
        )
    };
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
                    }
                } else if event == WM_LBUTTONUP {
                    if let Some((h, snapshot)) = pending.take() {
                        // The click may already have closed or minimized the
                        // window; if it is still on the button, or already
                        // gone, play.
                        let on_button = button_target_at(x, y).is_some_and(|w| w.0 as isize == h);
                        let gone = window_gone(h);
                        if (on_button || gone) && !stop.load(Ordering::Relaxed) {
                            send(h, snapshot);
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
                                    if !send(h, snapshot) {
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
        if !win_event.0.is_null() {
            let _ = UnhookWinEvent(win_event);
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

/// The system is minimizing a window (Windows' taskbar, Win+M...).
unsafe extern "system" fn on_minimize(
    _hook: HWINEVENTHOOK,
    event: u32,
    hwnd: HWND,
    _object: i32,
    _child: i32,
    _thread: u32,
    _time: u32,
) {
    if event == EVENT_SYSTEM_MINIMIZESTART && !hwnd.is_invalid() {
        minimize_seen(hwnd.0 as isize);
    }
}

fn minimize_seen(h: isize) {
    if !ACTIVE.load(Ordering::Acquire) || recently_sent(h) {
        return;
    }
    let hwnd = HWND(h as *mut _);
    if unsafe { is_app_window(hwnd) } {
        if let Some(snapshot) = capture_window(hwnd) {
            send(h, snapshot);
        }
        return;
    }
    // By the time the system says a window is minimizing it is often already
    // iconic; use the picture taken when its taskbar spot was pressed.
    let pre = {
        let mut pre = PRE.lock().unwrap_or_else(|e| e.into_inner());
        match pre.take() {
            Some((w, snapshot, at)) if w == h && at.elapsed() < Duration::from_secs(3) => Some(snapshot),
            _ => None,
        }
    };
    if let Some(snapshot) = pre {
        send(h, snapshot);
    }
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
                *PRE.lock().unwrap_or_else(|e| e.into_inner()) = Some((h, snapshot, Instant::now()));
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
            Some((h, at)) if at.elapsed() > Duration::from_secs(4) => {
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

// --- Finding and picturing a window --------------------------------------

/// The top-level app window whose close or minimize button is under
/// `(x, y)`, if any.
fn button_target_at(x: i32, y: i32) -> Option<HWND> {
    unsafe {
        let under = WindowFromPoint(POINT { x, y });
        if under.is_invalid() {
            return None;
        }
        let root = GetAncestor(under, GA_ROOT);
        if root.is_invalid() || !is_app_window(root) {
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

unsafe fn is_app_window(hwnd: HWND) -> bool {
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

fn capture_window(hwnd: HWND) -> Option<Snapshot> {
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
fn slit_rect(src: RectI) -> RectI {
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
    fn the_fallback_target_is_a_small_slit_at_the_bottom_of_the_monitor() {
        let src = RectI { left: 200, top: 100, right: 900, bottom: 700 };
        let t = slit_rect(src);
        assert!(t.width() > 0 && t.height() > 0);
        assert!(t.width() < src.width() && t.height() < src.height());
    }

    #[test]
    fn a_window_handle_is_needed_to_animate_a_close() {
        // `closing` does nothing while the effect is off.
        assert!(!ACTIVE.load(Ordering::Acquire));
        closing(0);
        minimizing(0);
    }
}
