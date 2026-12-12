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

/// The dock (and the point in it) a pointer at `pt` belongs to, when
/// `under`, the window Windows finds there, is another one.
pub fn catch_at(
    pt: (i32, i32),
    bars: &[(isize, RectI)],
    under: isize,
) -> Option<(isize, i32, i32)> {
    let (x, y) = pt;
    let &(bar, r) = bars
        .iter()
        .find(|(_, r)| x >= r.left && x < r.right && y >= r.top && y < r.bottom)?;
    (under != bar).then_some((bar, x - r.left, y - r.top))
}

/// The docks' windows.
static BARS: Mutex<Vec<isize>> = Mutex::new(Vec::new());
/// The dock the pointer was last handed to, told when it leaves.
static INSIDE: AtomicIsize = AtomicIsize::new(0);

/// The hook and its thread; dropping it stops handing over.
pub struct Catcher {
    thread_id: u32,
    handle: Option<JoinHandle<()>>,
}

impl Catcher {
    pub fn start(bars: &[HWND]) -> Result<Catcher, String> {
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

    /// The docks to hand the pointer to.
    pub fn watch(bars: &[HWND]) {
        if let Ok(mut b) = BARS.lock() {
            *b = bars.iter().map(|h| h.0 as isize).collect();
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

/// Hands one mouse event over; whether it is taken from the window under it.
fn hand_over(msg: u32, pt: POINT) -> bool {
    let bars: Vec<(isize, RectI)> = BARS
        .lock()
        .map(|b| {
            b.iter()
                .filter_map(|&h| {
                    let mut r = RECT::default();
                    unsafe { GetWindowRect(HWND(h as *mut _), &mut r) }.ok()?;
                    Some((
                        h,
                        RectI {
                            left: r.left,
                            top: r.top,
                            right: r.right,
                            bottom: r.bottom,
                        },
                    ))
                })
                .collect()
        })
        .unwrap_or_default();
    let under = unsafe { GetAncestor(WindowFromPoint(pt), GA_ROOT) }.0 as isize;
    let Some((bar, x, y)) = catch_at((pt.x, pt.y), &bars, under) else {
        let inside = INSIDE.swap(0, Ordering::Relaxed);
        if inside != 0 {
            post(inside, WM_MOUSELEAVE, 0, (0, 0));
        }
        return false;
    };
    INSIDE.store(bar, Ordering::Relaxed);
    let keys = match msg {
        WM_MOUSEMOVE | WM_LBUTTONUP | WM_RBUTTONUP => 0,
        WM_LBUTTONDOWN => MK_LBUTTON.0,
        WM_RBUTTONDOWN => MK_RBUTTON.0,
        _ => return false,
    };
    post(bar, msg, keys, (x, y));
    // The pointer keeps moving; only the press itself is the dock's.
    msg != WM_MOUSEMOVE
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
    use crate::layout::RectI;

    const DOCK: RectI = RectI {
        left: 700,
        top: 1022,
        right: 1220,
        bottom: 1080,
    };

    #[test]
    fn only_windows_start_and_search_turn_the_catcher_on() {
        assert!(is_shell_panel(
            r"C:\Windows\SystemApps\MicrosoftWindows.Client.CBS_cw5n1h2txyewy\SearchHost.exe"
        ));
        assert!(is_shell_panel(
            r"C:\Windows\SystemApps\Microsoft.Windows.StartMenuExperienceHost_cw5n1h2txyewy\StartMenuExperienceHost.exe"
        ));
        assert!(!is_shell_panel(r"C:\Program Files\App\app.exe"));
        assert!(!is_shell_panel(r"C:\Windows\explorer.exe"));
    }

    #[test]
    fn a_click_on_the_dock_under_another_window_goes_to_the_dock() {
        let bars = [(7, DOCK)];
        assert_eq!(catch_at((719, 1052), &bars, 99), Some((7, 19, 30)));
        // The dock gets it by itself.
        assert_eq!(catch_at((719, 1052), &bars, 7), None);
        // Not over the dock.
        assert_eq!(catch_at((719, 900), &bars, 99), None);
        assert_eq!(catch_at((1220, 1052), &bars, 99), None);
    }
}
