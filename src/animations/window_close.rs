//! The Aladdin close effect for app windows.
//!
//! While the choice is on, a low-level mouse and keyboard hook on its own
//! thread notices a click on a window's close button (WM_NCHITTEST = HTCLOSE)
//! or Alt+F4. The window is pictured just before it goes; once it has really
//! closed, a click-through layered window plays the snapshot bending into
//! the bottom of its monitor's work area (see `genie`).
//!
//! The dock's own Close commands call `closing` before posting WM_CLOSE so
//! they get the same effect. Everything is off while the choice is Windows.

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM};
use windows::Win32::Graphics::Dwm::{DwmFlush, DwmGetWindowAttribute, DWMWA_CLOAKED, DWMWA_EXTENDED_FRAME_BOUNDS};
use windows::Win32::Graphics::Gdi::{
    AC_SRC_ALPHA, AC_SRC_OVER, BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BLENDFUNCTION, CreateCompatibleDC, CreateDIBSection,
    DIB_RGB_COLORS, DeleteDC, DeleteObject, GetDC, ReleaseDC, SelectObject,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_F4, VK_MENU};
use windows::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, CreateWindowExW, DefWindowProcW, DestroyWindow, GetAncestor, GetClassNameW, GetForegroundWindow,
    GetMessageW, GetWindowRect, HTCLOSE, HWND_TOPMOST, IsIconic, IsWindow, IsWindowVisible, KBDLLHOOKSTRUCT, MSG,
    MSLLHOOKSTRUCT, PM_NOREMOVE, PeekMessageW, PostThreadMessageW, RegisterClassExW, SMTO_ABORTIFHUNG, SWP_NOACTIVATE,
    SWP_NOMOVE, SWP_NOSIZE, SWP_SHOWWINDOW, SendMessageTimeoutW, SetWindowPos, SetWindowsHookExW, ShowWindow, SW_HIDE,
    SW_SHOWNOACTIVATE, ULW_ALPHA, UnhookWindowsHookEx, UpdateLayeredWindow, WH_KEYBOARD_LL, WH_MOUSE_LL, WNDCLASSEXW,
    WM_APP, WM_KEYDOWN, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_NCHITTEST, WM_QUIT, WM_SYSKEYDOWN, WindowFromPoint,
    WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP, GA_ROOT,
};
use windows::core::{PCWSTR, w};

use super::genie;
use crate::layout::RectI;
use crate::log;

const OVERLAY_CLASS: PCWSTR = w!("PixelPerchAladdin");
const WM_MOUSE_ACT: u32 = WM_APP + 1;
const WM_KEY_ACT: u32 = WM_APP + 2;
/// How long the window is given to disappear after a close is asked for;
/// an editor showing "Save changes?" stays open and gets no animation.
const GONE_WAIT_MS: u64 = 90;

struct Snapshot {
    rect: RectI,
    target: RectI,
    w: usize,
    h: usize,
    /// Opaque BGRA, top-down.
    px: Vec<u8>,
}

enum Msg {
    Show { hwnd: isize, snapshot: Snapshot },
    Stop,
}

/// Where the close job goes, for `closing` on the dock's threads.
static SENDER: Mutex<Option<Sender<Msg>>> = Mutex::new(None);
/// Whether the effect is running (so `closing` costs nothing while off).
static ACTIVE: AtomicBool = AtomicBool::new(false);
/// The hook thread's id, for posting it mouse and key notices.
static HOOK_TID: AtomicU32 = AtomicU32::new(0);

/// The Aladdin close effect and its two threads; dropping it turns the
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

/// Before posting WM_CLOSE to `h` (raw handle), pictures it and queues the
/// close animation, when the effect is on.
pub fn closing(h: isize) {
    if !ACTIVE.load(Ordering::Acquire) {
        return;
    }
    let hwnd = HWND(h as *mut _);
    let Some(snapshot) = capture_window(hwnd) else { return };
    let sender = SENDER.lock().unwrap_or_else(|e| e.into_inner()).clone();
    if let Some(tx) = sender {
        let _ = tx.send(Msg::Show { hwnd: h, snapshot });
    }
}

/// Whether the window has gone, hidden or minimized since it was pictured.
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
                if !wait_gone(hwnd, &stop) {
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
                play(win, &snapshot, &stop);
            }
        }
    }
    if let Some(h) = overlay {
        unsafe {
            let _ = DestroyWindow(h);
        }
    }
}

fn play(hwnd: HWND, snap: &Snapshot, stop: &AtomicBool) {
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
        let frame = genie::warp(snap.rect, snap.target, snap.w, snap.h, &snap.px, q);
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

fn hook_loop(tx: Sender<Msg>, ready: &Sender<Result<u32, String>>, stop: Arc<AtomicBool>) {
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
                    if let Some(hwnd) = close_target_at(x, y) {
                        if let Some(snapshot) = capture_window(hwnd) {
                            pending = Some((hwnd.0 as isize, snapshot));
                        }
                    }
                } else if event == WM_LBUTTONUP {
                    if let Some((h, snapshot)) = pending.take() {
                        // The click may already have closed the window by now;
                        // if it is still on the button, or already gone, play.
                        let on_close = close_target_at(x, y).is_some_and(|w| w.0 as isize == h);
                        let gone = window_gone(h);
                        if (on_close || gone) && !stop.load(Ordering::Relaxed) {
                            let _ = tx.send(Msg::Show { hwnd: h, snapshot });
                        }
                    }
                }
            }
            WM_KEY_ACT => {
                // Alt+F4: picture the foreground window; the animation
                // thread checks that it really goes before playing.
                unsafe {
                    let front = GetForegroundWindow();
                    if !front.is_invalid() && is_app_window(front) {
                        if let Some(snapshot) = capture_window(front) {
                            let _ = tx.send(Msg::Show { hwnd: front.0 as isize, snapshot });
                        }
                    }
                }
            }
            _ => {}
        }
    }
    HOOK_TID.store(0, Ordering::Relaxed);
    unsafe {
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
            if k.vkCode == u32::from(VK_F4.0) && unsafe { GetAsyncKeyState(VK_MENU.0 as i32) } < 0 {
                let tid = HOOK_TID.load(Ordering::Relaxed);
                if tid != 0 {
                    unsafe {
                        let _ = PostThreadMessageW(tid, WM_KEY_ACT, WPARAM(0), LPARAM(0));
                    }
                }
            }
        }
    }
    unsafe { CallNextHookEx(None, code, wp, lp) }
}

// --- Finding and picturing a window --------------------------------------

/// The top-level app window whose close button is under `(x, y)`, if any.
fn close_target_at(x: i32, y: i32) -> Option<HWND> {
    unsafe {
        let under = WindowFromPoint(POINT { x, y });
        if under.is_invalid() {
            return None;
        }
        let root = GetAncestor(under, GA_ROOT);
        if root.is_invalid() || !is_app_window(root) {
            return None;
        }
        // Shift into the window's own hit test, which knows its close button.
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
        (ok.0 != 0 && result as u32 == HTCLOSE).then_some(root)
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
    let target = target_rect(rect);
    Some(Snapshot { rect, target, w, h, px: shot.px })
}

/// Where the sheet goes: the middle of the bottom of the window's monitor
/// work area, a small slit like a taskbar spot.
fn target_rect(src: RectI) -> RectI {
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
    fn the_target_is_a_small_slit_at_the_bottom_of_the_monitor() {
        let src = RectI { left: 200, top: 100, right: 900, bottom: 700 };
        let t = target_rect(src);
        assert!(t.width() > 0 && t.height() > 0);
        assert!(t.width() < src.width() && t.height() < src.height());
    }

    #[test]
    fn a_window_handle_is_needed_to_animate_a_close() {
        // `closing` does nothing while the effect is off.
        assert!(!ACTIVE.load(Ordering::Acquire));
        closing(0);
    }
}
