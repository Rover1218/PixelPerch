//! Win+1 to Win+9 for the dock's apps, in the dock's order (with Shift, a
//! new window). Windows' own taskbar keeps these keys even while hidden and
//! counts by its own order, so a low-level keyboard hook on its own thread
//! takes them first. Every other key passes straight through.
//!
//! The same hook lets the Windows key alone open the dock's Start menu
//! (`[taskbar] start_menu`). The key itself is never held back: as it goes
//! down, a key Windows gives no meaning is pressed, so Windows' Start stays
//! shut when it comes up; with nothing else pressed meanwhile, ours opens.
//! Win+E and the like work as before.

use std::cell::Cell;
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU32, Ordering};
use std::sync::mpsc::Sender;
use std::thread::JoinHandle;

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBD_EVENT_FLAGS, KEYBDINPUT, KEYEVENTF_KEYUP, SendInput, VIRTUAL_KEY, VK_CONTROL, VK_LWIN, VK_MENU, VK_RWIN, VK_SHIFT,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, GetMessageW, HC_ACTION, KBDLLHOOKSTRUCT, LLKHF_INJECTED, LLKHF_UP, MSG, PM_NOREMOVE, PeekMessageW, PostMessageW, PostThreadMessageW, SetWindowsHookExW,
    UnhookWindowsHookEx, WH_KEYBOARD_LL, WM_QUIT,
};

use crate::events::{WM_APP_NUMBER, WM_APP_START};

/// Which modifier keys are down.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Mods {
    pub win: bool,
    pub shift: bool,
    pub other: bool,
}

/// The app (counted from 0) `vk` asks for, if the dock takes it: 1 to 9
/// with Win, alone or with Shift.
pub fn number(vk: u32, m: Mods) -> Option<usize> {
    let digit = vk.checked_sub(u32::from(b'1')).filter(|d| *d < 9)?;
    (m.win && !m.other).then_some(digit as usize)
}

/// The Windows key as the hook saw it go down and up.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct WinAlone {
    down: bool,
    /// Nothing else was pressed since.
    alone: bool,
    /// When it was last seen down (ms, the keys' own clock).
    at: u32,
}

/// What a key means for the Start menu.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum StartKey {
    Nothing,
    /// The Windows key went down: keep Windows' Start from opening.
    Hold,
    /// It came up with nothing pressed meanwhile: open ours.
    Open,
}

/// A key held down repeats sooner than this (ms). A press seen later is a
/// new one, even when its release never came (Win+L, a UAC prompt).
const REPEAT_MS: u32 = 1500;

impl WinAlone {
    /// A real key `vk` went down, or `up`, at `at`.
    fn key(&mut self, vk: u32, up: bool, at: u32) -> StartKey {
        let win = vk == u32::from(VK_LWIN.0) || vk == u32::from(VK_RWIN.0);
        match (win, up) {
            (true, false) if self.down && at.wrapping_sub(self.at) < REPEAT_MS => {
                self.at = at;
                StartKey::Nothing
            }
            (true, false) => {
                *self = WinAlone { down: true, alone: true, at };
                StartKey::Hold
            }
            (true, true) => {
                let alone = self.down && self.alone;
                *self = WinAlone::default();
                if alone { StartKey::Open } else { StartKey::Nothing }
            }
            (false, false) => {
                self.alone = false;
                StartKey::Nothing
            }
            (false, true) => StartKey::Nothing,
        }
    }
}

/// The window told about a press (`WM_APP_NUMBER`, `WM_APP_START`).
static TARGET: AtomicIsize = AtomicIsize::new(0);
/// Whether the Windows key alone opens our Start menu.
static START_KEY: AtomicBool = AtomicBool::new(false);

thread_local! {
    /// The Windows key, on the hook's own thread.
    static WIN: Cell<WinAlone> = const { Cell::new(WinAlone { down: false, alone: false, at: 0 }) };
}

/// The Windows key alone opens our Start menu from now on, or Windows' again.
pub fn set_start_key(on: bool) {
    START_KEY.store(on, Ordering::Relaxed);
}

/// The digit taken and still held, whose repeats do nothing.
static HELD: AtomicU32 = AtomicU32::new(0);
/// A key Windows gives no meaning: pressed while Win is down, it keeps
/// Start from opening when Win is let go (the digit itself never arrives).
const VK_NOTHING: VIRTUAL_KEY = VIRTUAL_KEY(0xE8);

/// The hook and its thread; dropping it gives the keys back to Windows.
pub struct NumberKeys {
    thread_id: u32,
    handle: Option<JoinHandle<()>>,
}

impl NumberKeys {
    pub fn start(target: HWND) -> Result<NumberKeys, String> {
        TARGET.store(target.0 as isize, Ordering::Relaxed);
        let (tx, rx) = std::sync::mpsc::channel();
        let handle = std::thread::Builder::new().name("number-keys".into()).spawn(move || run(&tx)).map_err(|e| format!("number keys: {e}"))?;
        match rx.recv() {
            Ok(Ok(thread_id)) => Ok(NumberKeys { thread_id, handle: Some(handle) }),
            Ok(Err(e)) => Err(e),
            Err(_) => Err("number keys thread ended early".into()),
        }
    }

    /// Presses go to another window from now on.
    pub fn report_to(&self, target: HWND) {
        TARGET.store(target.0 as isize, Ordering::Relaxed);
    }
}

impl Drop for NumberKeys {
    fn drop(&mut self) {
        unsafe {
            let _ = PostThreadMessageW(self.thread_id, WM_QUIT, WPARAM(0), LPARAM(0));
        }
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

fn run(ready: &Sender<Result<u32, String>>) {
    let mut msg = MSG::default();
    let id = unsafe {
        // Give the thread its message queue before anyone posts to it.
        let _ = PeekMessageW(&mut msg, None, 0, 0, PM_NOREMOVE);
        GetCurrentThreadId()
    };
    let hook = unsafe { GetModuleHandleW(None).and_then(|m| SetWindowsHookExW(WH_KEYBOARD_LL, Some(hook_proc), Some(m.into()), 0)) };
    let hook = match hook {
        Ok(h) => h,
        Err(e) => {
            let _ = ready.send(Err(format!("number keys hook: {e}")));
            return;
        }
    };
    let _ = ready.send(Ok(id));
    while unsafe { GetMessageW(&mut msg, None, 0, 0) }.0 > 0 {}
    unsafe {
        let _ = UnhookWindowsHookEx(hook);
    }
}

fn down(vk: VIRTUAL_KEY) -> bool {
    unsafe { GetAsyncKeyState(i32::from(vk.0)) < 0 }
}

fn mods() -> Mods {
    Mods { win: down(VK_LWIN) || down(VK_RWIN), shift: down(VK_SHIFT), other: down(VK_CONTROL) || down(VK_MENU) }
}

fn press_nothing() {
    let key = |flags: KEYBD_EVENT_FLAGS| INPUT { r#type: INPUT_KEYBOARD, Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: VK_NOTHING, dwFlags: flags, ..Default::default() } } };
    unsafe {
        SendInput(&[key(KEYBD_EVENT_FLAGS(0)), key(KEYEVENTF_KEYUP)], size_of::<INPUT>() as i32);
    }
}

fn post(msg: u32, wp: WPARAM, lp: LPARAM) {
    let target = HWND(TARGET.load(Ordering::Relaxed) as *mut _);
    unsafe {
        let _ = PostMessageW(Some(target), msg, wp, lp);
    }
}

/// Runs for every key on the system: only looks closer at the Windows key
/// and a digit.
unsafe extern "system" fn hook_proc(code: i32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 {
        // SAFETY: for HC_ACTION, lParam points to the key's KBDLLHOOKSTRUCT.
        let k = unsafe { &*(lp.0 as *const KBDLLHOOKSTRUCT) };
        // Keys we press ourselves (and others' made-up ones) aren't the user's.
        let real = k.flags.0 & LLKHF_INJECTED.0 == 0;
        if real {
            let said = WIN.with(|w| {
                let mut s = w.get();
                let said = s.key(k.vkCode, k.flags.0 & LLKHF_UP.0 != 0, k.time);
                w.set(s);
                said
            });
            match said {
                _ if !START_KEY.load(Ordering::Relaxed) => {}
                StartKey::Hold => press_nothing(),
                StartKey::Open => post(WM_APP_START, WPARAM(0), LPARAM(0)),
                StartKey::Nothing => {}
            }
        }
        let digit = (u32::from(b'1')..=u32::from(b'9')).contains(&k.vkCode) && real;
        if digit {
            let held = HELD.load(Ordering::Relaxed) == k.vkCode;
            if k.flags.0 & LLKHF_UP.0 != 0 {
                if held {
                    // Its press never arrived anywhere; nor does this.
                    HELD.store(0, Ordering::Relaxed);
                    return LRESULT(1);
                }
            } else if held {
                return LRESULT(1);
            } else {
                let m = mods();
                if let Some(n) = number(k.vkCode, m) {
                    HELD.store(k.vkCode, Ordering::Relaxed);
                    press_nothing();
                    post(WM_APP_NUMBER, WPARAM(n), LPARAM(isize::from(m.shift)));
                    return LRESULT(1);
                }
            }
        }
    }
    unsafe { CallNextHookEx(None, code, wp, lp) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_win_and_a_digit_is_taken() {
        let win = Mods { win: true, ..Mods::default() };
        assert_eq!(number(u32::from(b'1'), win), Some(0));
        assert_eq!(number(u32::from(b'9'), win), Some(8));
        assert_eq!(number(u32::from(b'3'), Mods { shift: true, ..win }), Some(2));
        // Typing a digit, Win+0, Win+D and Win+Alt+1 are not ours.
        assert_eq!(number(u32::from(b'1'), Mods::default()), None);
        assert_eq!(number(u32::from(b'0'), win), None);
        assert_eq!(number(u32::from(b'D'), win), None);
        assert_eq!(number(u32::from(b'1'), Mods { other: true, ..win }), None);
    }

    const LWIN: u32 = VK_LWIN.0 as u32;
    const E: u32 = b'E' as u32;

    #[test]
    fn the_windows_key_alone_opens_the_start_menu_and_with_another_does_not() {
        let mut w = WinAlone::default();
        assert_eq!(w.key(LWIN, false, 0), StartKey::Hold);
        // Held down, it repeats.
        assert_eq!(w.key(LWIN, false, 500), StartKey::Nothing);
        assert_eq!(w.key(LWIN, false, 530), StartKey::Nothing);
        assert_eq!(w.key(LWIN, true, 600), StartKey::Open);
        // Win+E.
        assert_eq!(w.key(LWIN, false, 1000), StartKey::Hold);
        assert_eq!(w.key(E, false, 1100), StartKey::Nothing);
        assert_eq!(w.key(E, true, 1150), StartKey::Nothing);
        assert_eq!(w.key(LWIN, true, 1200), StartKey::Nothing);
        // A key let go of that was pressed before changes nothing.
        assert_eq!(w.key(LWIN, false, 2000), StartKey::Hold);
        assert_eq!(w.key(E, true, 2050), StartKey::Nothing);
        assert_eq!(w.key(LWIN, true, 2100), StartKey::Open);
    }

    #[test]
    fn a_press_whose_release_never_came_is_followed_by_a_new_one() {
        let mut w = WinAlone::default();
        // Win+L: the release goes to the lock screen.
        w.key(LWIN, false, 0);
        w.key(u32::from(b'L'), false, 100);
        assert_eq!(w.key(LWIN, false, 60_000), StartKey::Hold);
        assert_eq!(w.key(LWIN, true, 60_100), StartKey::Open);
        // A release without a press seen.
        assert_eq!(WinAlone::default().key(LWIN, true, 5), StartKey::Nothing);
    }
}
