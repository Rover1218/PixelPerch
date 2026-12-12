//! Windows' Search panel reaches down to the screen's edge while its
//! taskbar is hidden, so it lies over the dock and takes the clicks meant
//! for it (#26). While Start or Search is in front, a low-level mouse hook
//! hands pointer moves and clicks over the dock to the dock itself.

use std::sync::Mutex;
use std::sync::atomic::{AtomicIsize, Ordering};
use std::sync::mpsc::Sender;
use std::thread::JoinHandle;

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::SystemServices::{MK_LBUTTON, MK_RBUTTON};
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, GA_ROOT, GetAncestor, GetMessageW, GetWindowRect, GetWindowThreadProcessId,
    HC_ACTION, MSG, MSLLHOOKSTRUCT, PM_NOREMOVE, PeekMessageW, PostMessageW, PostThreadMessageW,
    SetWindowsHookExW, UnhookWindowsHookEx, WH_MOUSE_LL, WM_LBUTTONDOWN, WM_LBUTTONUP,
    WM_MOUSEMOVE, WM_QUIT, WM_RBUTTONDOWN, WM_RBUTTONUP, WindowFromPoint,
};

use super::WM_MOUSELEAVE;
use crate::layout::RectI;

/// Whether the program at `exe` is Windows' Start or Search panel.
pub fn is_shell_panel(exe: &str) -> bool {
    let name = exe
        .rsplit(['\\', '/'])
        .next()
        .unwrap_or(exe)
        .to_ascii_lowercase();
    name == "searchhost.exe" || name == "startmenuexperiencehost.exe"
}

/// Whether the window `front` belongs to Windows' Start or Search.
pub fn is_shell_panel_window(front: isize) -> bool {
    let mut pid = 0;
    unsafe { GetWindowThreadProcessId(HWND(front as *mut _), Some(&mut pid)) };
    pid != 0 && crate::taskmgr::sys::exe_path(pid).is_some_and(|e| is_shell_panel(&e))
}

/// A dock as the hook sees it: its window, where it is, and the buttons
/// whose clicks are taken for it. Those are Start and Search, which open by
/// key; an app's button stays Windows' to click, as only the program that
/// got the click may bring a window forward.
#[derive(Clone, Debug, PartialEq)]
pub struct Bar {
    pub hwnd: isize,
    pub rect: RectI,
    pub taken: Vec<RectI>,
}

/// What to do with one mouse event.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hand {
    /// Give the dock this press, at this point in it, and keep it from below.
    Take(isize, i32, i32),
    /// Tell the dock the pointer is here; it still goes on below.
    Post(isize, i32, i32),
    /// The pointer left the dock it was handed to.
    Leave(isize),
    /// The dock is on top and hears the pointer itself.
    Own,
    Nothing,
}

/// What a mouse event `msg` at `pt` means for the docks, with `under` the
/// window Windows finds there and `inside` the dock last handed the pointer.
pub fn hand(msg: u32, pt: (i32, i32), bars: &[Bar], under: isize, inside: isize) -> Hand {
    let within = |r: &RectI| pt.0 >= r.left && pt.0 < r.right && pt.1 >= r.top && pt.1 < r.bottom;
    let Some(b) = bars.iter().find(|b| within(&b.rect)) else {
        return if inside != 0 { Hand::Leave(inside) } else { Hand::Nothing };
    };
    if under == b.hwnd {
        return Hand::Own;
    }
    let (x, y) = (pt.0 - b.rect.left, pt.1 - b.rect.top);
    match msg {
        WM_MOUSEMOVE => Hand::Post(b.hwnd, x, y),
        WM_LBUTTONDOWN | WM_LBUTTONUP | WM_RBUTTONDOWN | WM_RBUTTONUP if b.taken.iter().any(within) => Hand::Take(b.hwnd, x, y),
        _ => Hand::Nothing,
    }
}

/// The docks' windows and the buttons taken for each.
static BARS: Mutex<Vec<(isize, Vec<RectI>)>> = Mutex::new(Vec::new());
/// The dock the pointer was last handed to, told when it leaves.
static INSIDE: AtomicIsize = AtomicIsize::new(0);

/// The hook and its thread; dropping it stops handing over.
pub struct Catcher {
    thread_id: u32,
    handle: Option<JoinHandle<()>>,
}

impl Catcher {
    pub fn start(bars: &[(HWND, Vec<RectI>)]) -> Result<Catcher, String> {
        Self::watch(bars);
        let (tx, rx) = std::sync::mpsc::channel();
        let handle = std::thread::Builder::new()
            .name("dock-catcher".into())
            .spawn(move || run(&tx))
            .map_err(|e| format!("catcher: {e}"))?;
        match rx.recv() {
            Ok(Ok(thread_id)) => Ok(Catcher {
                thread_id,
                handle: Some(handle),
            }),
            Ok(Err(e)) => Err(e),
            Err(_) => Err("catcher thread ended early".into()),
        }
    }

    /// The docks to hand the pointer to, and their Start and Search.
    pub fn watch(bars: &[(HWND, Vec<RectI>)]) {
        if let Ok(mut b) = BARS.lock() {
            *b = bars.iter().map(|(h, taken)| (h.0 as isize, taken.clone())).collect();
        }
    }
}

impl Drop for Catcher {
    fn drop(&mut self) {
        unsafe {
            let _ = PostThreadMessageW(self.thread_id, WM_QUIT, WPARAM(0), LPARAM(0));
        }
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
        let inside = INSIDE.swap(0, Ordering::Relaxed);
        if inside != 0 {
            post(inside, WM_MOUSELEAVE, 0, (0, 0));
        }
    }
}

fn run(ready: &Sender<Result<u32, String>>) {
    let mut msg = MSG::default();
    let id = unsafe {
        let _ = PeekMessageW(&mut msg, None, 0, 0, PM_NOREMOVE);
        GetCurrentThreadId()
    };
    let hook = match unsafe {
        GetModuleHandleW(None)
            .and_then(|m| SetWindowsHookExW(WH_MOUSE_LL, Some(hook_proc), Some(m.into()), 0))
    } {
        Ok(h) => h,
        Err(e) => {
            let _ = ready.send(Err(format!("catcher hook: {e}")));
            return;
        }
    };
    let _ = ready.send(Ok(id));
    while unsafe { GetMessageW(&mut msg, None, 0, 0) }.0 > 0 {}
    unsafe {
        let _ = UnhookWindowsHookEx(hook);
    }
}

fn post(bar: isize, msg: u32, keys: u32, (x, y): (i32, i32)) {
    let lp = ((y as u16 as u32) << 16 | x as u16 as u32) as isize;
    unsafe {
        let _ = PostMessageW(
            Some(HWND(bar as *mut _)),
            msg,
            WPARAM(keys as usize),
            LPARAM(lp),
        );
    }
}

fn window_rect(h: isize) -> Option<RectI> {
    let mut r = RECT::default();
    unsafe { GetWindowRect(HWND(h as *mut _), &mut r) }.ok()?;
    Some(RectI { left: r.left, top: r.top, right: r.right, bottom: r.bottom })
}

/// Hands one mouse event over; whether it is kept from the window under it.
fn hand_over(msg: u32, pt: POINT) -> bool {
    let bars: Vec<Bar> = BARS
        .lock()
        .map(|b| b.iter().filter_map(|(h, taken)| Some(Bar { hwnd: *h, rect: window_rect(*h)?, taken: taken.clone() })).collect())
        .unwrap_or_default();
    let under = unsafe { GetAncestor(WindowFromPoint(pt), GA_ROOT) }.0 as isize;
    match hand(msg, (pt.x, pt.y), &bars, under, INSIDE.load(Ordering::Relaxed)) {
        Hand::Take(bar, x, y) => {
            INSIDE.store(bar, Ordering::Relaxed);
            let keys = match msg {
                WM_LBUTTONDOWN => MK_LBUTTON.0,
                WM_RBUTTONDOWN => MK_RBUTTON.0,
                _ => 0,
            };
            post(bar, msg, keys, (x, y));
            true
        }
        Hand::Post(bar, x, y) => {
            INSIDE.store(bar, Ordering::Relaxed);
            post(bar, WM_MOUSEMOVE, 0, (x, y));
            false
        }
        Hand::Leave(bar) => {
            INSIDE.store(0, Ordering::Relaxed);
            post(bar, WM_MOUSELEAVE, 0, (0, 0));
            false
        }
        Hand::Own => {
            INSIDE.store(0, Ordering::Relaxed);
            false
        }
        Hand::Nothing => false,
    }
}

/// Runs for every mouse event while Start or Search is in front.
unsafe extern "system" fn hook_proc(code: i32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 {
        // SAFETY: for HC_ACTION, lParam points to the event's MSLLHOOKSTRUCT.
        let m = unsafe { &*(lp.0 as *const MSLLHOOKSTRUCT) };
        if hand_over(wp.0 as u32, m.pt) {
            return LRESULT(1);
        }
    }
    unsafe { CallNextHookEx(None, code, wp, lp) }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DOCK: RectI = RectI { left: 700, top: 1022, right: 1220, bottom: 1080 };
    const START: RectI = RectI { left: 700, top: 1022, right: 742, bottom: 1080 };
    const APP: (i32, i32) = (900, 1052);
    const MOVE: u32 = WM_MOUSEMOVE;
    const DOWN: u32 = WM_LBUTTONDOWN;

    fn bars() -> Vec<Bar> {
        vec![Bar { hwnd: 7, rect: DOCK, taken: vec![START] }]
    }

    #[test]
    fn only_windows_start_and_search_turn_the_catcher_on() {
        assert!(is_shell_panel(r"C:\Windows\SystemApps\MicrosoftWindows.Client.CBS_cw5n1h2txyewy\SearchHost.exe"));
        assert!(is_shell_panel(r"C:\Windows\SystemApps\Microsoft.Windows.StartMenuExperienceHost_cw5n1h2txyewy\StartMenuExperienceHost.exe"));
        assert!(!is_shell_panel(r"C:\Program Files\App\app.exe"));
        assert!(!is_shell_panel(r"C:\Windows\explorer.exe"));
    }

    #[test]
    fn start_and_search_clicks_under_another_window_are_taken_for_the_dock() {
        assert_eq!(hand(DOWN, (719, 1052), &bars(), 99, 0), Hand::Take(7, 19, 30));
        // The dock gets it by itself.
        assert_eq!(hand(DOWN, (719, 1052), &bars(), 7, 0), Hand::Own);
    }

    #[test]
    fn app_clicks_pass_through_so_windows_lets_the_app_come_forward() {
        assert_eq!(hand(DOWN, APP, &bars(), 99, 0), Hand::Nothing);
    }

    #[test]
    fn pointer_moves_over_the_dock_reach_it_without_being_taken() {
        assert_eq!(hand(MOVE, APP, &bars(), 99, 0), Hand::Post(7, 200, 30));
    }

    #[test]
    fn the_dock_is_told_the_pointer_left_only_when_it_has() {
        // On top again, it hears the pointer itself: no word.
        assert_eq!(hand(MOVE, APP, &bars(), 7, 7), Hand::Own);
        // Off the dock after being handed the pointer: it is told.
        assert_eq!(hand(MOVE, (719, 900), &bars(), 99, 7), Hand::Leave(7));
        assert_eq!(hand(MOVE, (719, 900), &bars(), 99, 0), Hand::Nothing);
    }
}
