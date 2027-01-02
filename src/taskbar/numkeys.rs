//! Win+1 to Win+9 for the dock's apps, in the dock's order (with Shift, a
//! new window). Windows' own taskbar keeps these keys even while hidden and
//! counts by its own order, so a low-level keyboard hook on its own thread
//! takes them first. The Windows key by itself and Win+S are taken too while
//! they open the dock's own Start and Search (`want`), and so is the Copilot
//! key where Windows' settings have it open Search. Every other key passes
//! straight through.

use std::cell::Cell;
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU32, Ordering};
use std::sync::mpsc::Sender;
use std::thread::JoinHandle;

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::{GetCurrentThread, GetCurrentThreadId, SetThreadPriority, THREAD_PRIORITY_TIME_CRITICAL};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBD_EVENT_FLAGS, KEYBDINPUT, KEYEVENTF_EXTENDEDKEY, KEYEVENTF_KEYUP, SendInput, VIRTUAL_KEY, VK_CONTROL, VK_F23,
    VK_LWIN, VK_MENU, VK_RWIN, VK_SHIFT,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, GetMessageW, HC_ACTION, KBDLLHOOKSTRUCT, LLKHF_INJECTED, LLKHF_UP, MSG, PM_NOREMOVE, PeekMessageW, PostMessageW,
    PostThreadMessageW, SetWindowsHookExW, UnhookWindowsHookEx, WH_KEYBOARD_LL, WM_QUIT,
};
use windows::core::w;

use crate::controls::registry;
use crate::events::{WM_APP_LAUNCHER, WM_APP_NUMBER};

/// `WM_APP_LAUNCHER`'s wParam: our own Start, or Search.
pub const ASKS_START: usize = 0;
pub const ASKS_SEARCH: usize = 1;

/// Whether the Windows key opens our Start, and Win+S our Search.
static WANT_START: AtomicBool = AtomicBool::new(false);
static WANT_SEARCH: AtomicBool = AtomicBool::new(false);

pub fn want(start: bool, search: bool) {
    WANT_START.store(start, Ordering::Relaxed);
    WANT_SEARCH.store(search, Ordering::Relaxed);
}

/// Whether our Start and our Search are wanted (see `want`).
pub fn wanted() -> (bool, bool) {
    (WANT_START.load(Ordering::Relaxed), WANT_SEARCH.load(Ordering::Relaxed))
}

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

/// Whether `vk` asks for Search: S or Q with Win alone, as in Windows.
fn is_search(vk: u32, m: Mods) -> bool {
    (vk == u32::from(b'S') || vk == u32::from(b'Q')) && m.win && !m.other && !m.shift
}

/// Whether it is the Copilot key of newer keyboards, which says Win+Shift+F23.
fn is_copilot(vk: u32, m: Mods) -> bool {
    vk == u32::from(VK_F23.0) && m.win && m.shift && !m.other
}

/// Whether that key opens Search by Windows' settings (Personalisation, Text
/// input). It can also open Copilot or another app, which isn't ours to take
/// (#574). Read when it is pressed: nothing says when it changes.
fn copilot_opens_search() -> bool {
    registry::text_is(w!(r"Software\Microsoft\Windows\Shell\BrandedKey"), w!("BrandedKeyChoiceType"), "Search")
}

/// Whether the Windows key was pressed and let go with nothing in between.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct WinAlone(bool);

impl WinAlone {
    /// Any key going down or up; `win`: it is the Windows key, `fresh`: it
    /// wasn't down already (keys repeat), `held`: Ctrl, Alt or Shift is.
    /// True when Start is to open.
    fn on_key(&mut self, win: bool, up: bool, fresh: bool, held: bool) -> bool {
        match (win, up) {
            (true, true) => std::mem::take(&mut self.0),
            (true, false) if fresh => {
                self.0 = !held;
                false
            }
            (false, false) => {
                self.0 = false;
                false
            }
            _ => false,
        }
    }
}

thread_local! {
    /// On the hook's thread only.
    static ALONE: Cell<WinAlone> = const { Cell::new(WinAlone(false)) };
}

/// The window told about a press (`WM_APP_NUMBER`).
static TARGET: AtomicIsize = AtomicIsize::new(0);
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
        // As in `switcher::keys`: a game can keep it waiting too long.
        let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_TIME_CRITICAL);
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

fn key(vk: VIRTUAL_KEY, flags: KEYBD_EVENT_FLAGS) -> INPUT {
    INPUT { r#type: INPUT_KEYBOARD, Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: vk, dwFlags: flags, ..Default::default() } } }
}

pub fn press_nothing() {
    unsafe {
        SendInput(&[key(VK_NOTHING, KEYBD_EVENT_FLAGS(0)), key(VK_NOTHING, KEYEVENTF_KEYUP)], size_of::<INPUT>() as i32);
    }
}

/// Lets the Windows key go for the programs, in a way that opens no Start:
/// its real letting go was taken, and this comes after a key of no meaning.
fn let_win_go(vk: VIRTUAL_KEY) {
    unsafe {
        SendInput(&[key(VK_NOTHING, KEYBD_EVENT_FLAGS(0)), key(VK_NOTHING, KEYEVENTF_KEYUP), key(vk, KEYEVENTF_KEYUP | KEYEVENTF_EXTENDEDKEY)], size_of::<INPUT>() as i32);
    }
}

fn tell(msg: u32, wp: usize, lp: isize) {
    let target = HWND(TARGET.load(Ordering::Relaxed) as *mut _);
    unsafe {
        let _ = PostMessageW(Some(target), msg, WPARAM(wp), LPARAM(lp));
    }
}

/// The Windows key goes down or up, or another key does: true when it was
/// the end of a press that opens our Start.
fn win_alone(vk: u32, up: bool) -> bool {
    let win = vk == u32::from(VK_LWIN.0) || vk == u32::from(VK_RWIN.0);
    let m = if win && !up { mods() } else { Mods::default() };
    let mut a = ALONE.get();
    let opens = a.on_key(win, up, !down(VIRTUAL_KEY(vk as u16)), m.other || m.shift);
    ALONE.set(a);
    opens
}

/// Runs for every key on the system: only looks closer at the few it takes.
unsafe extern "system" fn hook_proc(code: i32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 {
        // SAFETY: for HC_ACTION, lParam points to the key's KBDLLHOOKSTRUCT.
        let k = unsafe { &*(lp.0 as *const KBDLLHOOKSTRUCT) };
        let real = k.flags.0 & LLKHF_INJECTED.0 == 0;
        let up = k.flags.0 & LLKHF_UP.0 != 0;
        if real && WANT_START.load(Ordering::Relaxed) && win_alone(k.vkCode, up) {
            let_win_go(VIRTUAL_KEY(k.vkCode as u16));
            tell(WM_APP_LAUNCHER, ASKS_START, 0);
            return LRESULT(1);
        }
        let digit = (u32::from(b'1')..=u32::from(b'9')).contains(&k.vkCode);
        let search = WANT_SEARCH.load(Ordering::Relaxed) && [u32::from(b'S'), u32::from(b'Q'), u32::from(VK_F23.0)].contains(&k.vkCode);
        if real && (digit || search) {
            let held = HELD.load(Ordering::Relaxed) == k.vkCode;
            if up {
                if held {
                    // Its press never arrived anywhere; nor does this.
                    HELD.store(0, Ordering::Relaxed);
                    return LRESULT(1);
                }
            } else if held && mods().win {
                return LRESULT(1);
            } else {
                // One held as the PC was locked was never let go here.
                HELD.store(0, Ordering::Relaxed);
                let m = mods();
                if let Some(n) = number(k.vkCode, m) {
                    HELD.store(k.vkCode, Ordering::Relaxed);
                    press_nothing();
                    tell(WM_APP_NUMBER, n, isize::from(m.shift));
                    return LRESULT(1);
                }
                if is_search(k.vkCode, m) || (is_copilot(k.vkCode, m) && copilot_opens_search()) {
                    HELD.store(k.vkCode, Ordering::Relaxed);
                    press_nothing();
                    tell(WM_APP_LAUNCHER, ASKS_SEARCH, 0);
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
    fn the_windows_key_counts_only_by_itself() {
        let (win, other) = (true, false);
        let mut a = WinAlone::default();
        assert!(!a.on_key(win, false, true, false));
        // Held down, it repeats.
        assert!(!a.on_key(win, false, false, false));
        assert!(a.on_key(win, true, false, false), "pressed and let go");
        assert!(!a.on_key(win, true, false, false), "only once");
        // Win+D: the D goes down in between.
        a.on_key(win, false, true, false);
        a.on_key(other, false, true, false);
        a.on_key(other, true, true, false);
        assert!(!a.on_key(win, true, false, false));
        // A key let go in between was pressed before: it doesn't count.
        a.on_key(win, false, true, false);
        a.on_key(other, true, true, false);
        assert!(a.on_key(win, true, false, false));
        // With Ctrl held it is another shortcut.
        a.on_key(win, false, true, true);
        assert!(!a.on_key(win, true, false, false));
        // Win+L: the letting go was never seen. The next press counts again.
        a.on_key(win, false, true, false);
        a.on_key(other, false, true, false);
        a.on_key(win, false, true, false);
        assert!(a.on_key(win, true, false, false));
    }

    #[test]
    fn win_and_s_or_q_asks_for_search() {
        let win = Mods { win: true, ..Mods::default() };
        assert!(is_search(u32::from(b'S'), win) && is_search(u32::from(b'Q'), win));
        // Win+Shift+S takes a screenshot.
        assert!(!is_search(u32::from(b'S'), Mods { shift: true, ..win }));
        assert!(!is_search(u32::from(b'S'), Mods::default()));
        assert!(!is_search(u32::from(b'A'), win));
    }

    #[test]
    fn the_copilot_key_is_win_shift_and_f23() {
        let f23 = u32::from(VK_F23.0);
        let copilot = Mods { win: true, shift: true, other: false };
        assert!(is_copilot(f23, copilot));
        // F23 by itself or in another shortcut, and Win+Shift+S, are not it.
        assert!(!is_copilot(f23, Mods::default()));
        assert!(!is_copilot(f23, Mods { shift: false, ..copilot }) && !is_copilot(f23, Mods { other: true, ..copilot }));
        assert!(!is_copilot(u32::from(b'S'), copilot));
        assert!(!is_search(f23, copilot), "what it opens is asked first");
    }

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
}
