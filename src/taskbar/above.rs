//! The dock over Win+Tab (#542).
//!
//! Task View lies on a layer above every window an ordinary program makes,
//! whatever it asks for. A window owned by Explorer's own `ForegroundStaging`
//! (always there, never seen) is above Task View, though. So while that is
//! open, such a window stands in for each dock: it shows the dock's picture
//! itself, not a copy, and hands everything the mouse does on to the dock.
//! Where Windows doesn't let it, its own taskbar comes instead
//! (`explorer::while_task_view`).
//!
//! It is there only as long as Task View is: with an owner in another program
//! the two share their input, and a dock that hangs must not hold up Explorer.

use std::cell::RefCell;
use std::sync::Once;

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::Graphics::Dwm::{DWMWA_USE_HOSTBACKDROPBRUSH, DwmSetWindowAttribute};
use windows::Win32::Graphics::Gdi::{CreateRectRgn, SetWindowRgn};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, FindWindowExW, GetWindowThreadProcessId, HWND_TOPMOST, IDC_ARROW, LoadCursorW, MA_NOACTIVATE, RegisterClassExW, SWP_NOACTIVATE, SWP_SHOWWINDOW, SendMessageW,
    SetWindowPos, WM_MOUSEACTIVATE, WM_MOUSEFIRST, WM_MOUSELAST, WNDCLASSEXW, WS_EX_NOACTIVATE, WS_EX_NOREDIRECTIONBITMAP, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP, WindowFromPoint,
};
use windows::core::{BOOL, PCWSTR, w};

use super::{WM_MOUSEHOVER, WM_MOUSELEAVE, explorer};
use crate::layout::RectI;

const CLASS: PCWSTR = w!("PixelPerchDockAbove");

thread_local! {
    /// Each dock that has one now, and the window that stands in for it.
    static NOW: RefCell<Vec<(isize, isize)>> = const { RefCell::new(Vec::new()) };
}

/// The window the pointer is over when it is over `dock`.
pub(super) fn stands_in(dock: HWND) -> HWND {
    let now = NOW.with_borrow(|all| all.iter().find(|(d, _)| *d == dock.0 as isize).map(|(_, a)| *a));
    now.map_or(dock, |a| HWND(a as *mut _))
}

fn dock_of(above: HWND) -> Option<HWND> {
    NOW.with_borrow(|all| all.iter().find(|(_, a)| *a == above.0 as isize).map(|(d, _)| HWND(*d as *mut _)))
}

/// What the mouse does, which the dock hears of.
fn is_mouse(msg: u32) -> bool {
    (WM_MOUSEFIRST..=WM_MOUSELAST).contains(&msg) || msg == WM_MOUSELEAVE || msg == WM_MOUSEHOVER
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if msg == WM_MOUSEACTIVATE {
        return LRESULT(MA_NOACTIVATE as isize);
    }
    // They lie in the same place, so a point of one is that of the other.
    if is_mouse(msg)
        && let Some(dock) = dock_of(hwnd)
    {
        return unsafe { SendMessageW(dock, msg, Some(wp), Some(lp)) };
    }
    unsafe { DefWindowProcW(hwnd, msg, wp, lp) }
}

fn register_class() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| unsafe {
        let Ok(instance) = GetModuleHandleW(None) else { return };
        let wc = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            style: windows::Win32::UI::WindowsAndMessaging::CS_DBLCLKS,
            lpfnWndProc: Some(wndproc),
            hInstance: instance.into(),
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            lpszClassName: CLASS,
            ..Default::default()
        };
        RegisterClassExW(&wc);
    });
}

/// Explorer's window that lifts those it owns.
fn lifter() -> Option<HWND> {
    let pid_of = |h: HWND| {
        let mut pid = 0u32;
        unsafe { GetWindowThreadProcessId(h, Some(&mut pid)) };
        pid
    };
    let explorer = pid_of(explorer::explorer_main_tray()?);
    let mut after = None;
    while let Ok(h) = unsafe { FindWindowExW(None, after, w!("ForegroundStaging"), None) } {
        if h.is_invalid() {
            break;
        }
        if pid_of(h) == explorer {
            return Some(h);
        }
        after = Some(h);
    }
    None
}

pub(super) struct Above {
    pub hwnd: HWND,
}

impl Above {
    /// A window for `dock`, which is at `at` and takes the pointer in `clip`
    /// of it. It isn't shown yet.
    pub fn new(dock: HWND, at: RectI, clip: Option<RectI>) -> Option<Above> {
        register_class();
        let owner = lifter()?;
        let hwnd = unsafe {
            let ex = WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE | WS_EX_NOREDIRECTIONBITMAP;
            CreateWindowExW(ex, CLASS, w!("PixelPerch taskbar"), WS_POPUP, at.left, at.top, at.width(), at.height(), Some(owner), None, Some(GetModuleHandleW(None).ok()?.into()), None)
        }
        .inspect_err(|e| crate::log::debug(&format!("taskbar: no dock over Win+Tab: {e}")))
        .ok()?;
        let on = BOOL(1);
        unsafe {
            let _ = DwmSetWindowAttribute(hwnd, DWMWA_USE_HOSTBACKDROPBRUSH, (&raw const on).cast(), size_of_val(&on) as u32);
        }
        NOW.with_borrow_mut(|all| all.push((dock.0 as isize, hwnd.0 as isize)));
        let above = Above { hwnd };
        above.clip(clip);
        Some(above)
    }

    /// It goes where the dock goes.
    pub fn follow(&self, at: RectI) {
        unsafe {
            let _ = SetWindowPos(self.hwnd, Some(HWND_TOPMOST), at.left, at.top, at.width(), at.height(), SWP_NOACTIVATE | SWP_SHOWWINDOW);
        }
    }

    pub fn clip(&self, to: Option<RectI>) {
        unsafe {
            let region = to.map(|r| CreateRectRgn(r.left, r.top, r.right, r.bottom));
            SetWindowRgn(self.hwnd, region, true);
        }
    }

    /// Whether it really is in front at `p`.
    pub fn is_on_top(&self, p: (i32, i32)) -> bool {
        unsafe { WindowFromPoint(POINT { x: p.0, y: p.1 }) == self.hwnd }
    }
}

impl Drop for Above {
    fn drop(&mut self) {
        NOW.with_borrow_mut(|all| all.retain(|(_, a)| *a != self.hwnd.0 as isize));
        unsafe {
            let _ = DestroyWindow(self.hwnd);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::UI::WindowsAndMessaging::{WM_LBUTTONUP, WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_TIMER};

    #[test]
    fn all_the_mouse_does_goes_on_to_the_dock_and_nothing_else() {
        assert!([WM_MOUSEMOVE, WM_LBUTTONUP, WM_MOUSEWHEEL, WM_MOUSELEAVE, WM_MOUSEHOVER].into_iter().all(is_mouse));
        assert!(![WM_TIMER, WM_MOUSEACTIVATE].into_iter().any(is_mouse));
    }

    #[test]
    fn a_dock_without_one_stands_for_itself() {
        let (dock, above) = (HWND(0x10 as *mut _), HWND(0x20 as *mut _));
        assert_eq!(stands_in(dock), dock);
        NOW.with_borrow_mut(|all| all.push((dock.0 as isize, above.0 as isize)));
        assert_eq!((stands_in(dock), dock_of(above), dock_of(dock)), (above, Some(dock), None));
        NOW.with_borrow_mut(Vec::clear);
    }
}
