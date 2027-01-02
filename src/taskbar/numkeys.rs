//! Win+1 to Win+9 for the dock's apps, in the dock's order (with Shift, a
//! new window). Windows' own taskbar keeps these keys even while hidden and
//! counts by its own order, so a low-level keyboard hook on its own thread
//! takes them first. Win alone can open our Start, Win+S and Win+Q our
//! Search. So can the Copilot key (Win+Shift+F23) when set to Search in Windows.

use std::cell::Cell;
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};
use std::sync::mpsc::Sender;
use std::thread::JoinHandle;

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::{GetCurrentThread, GetCurrentThreadId, SetThreadPriority, THREAD_PRIORITY_TIME_CRITICAL};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBD_EVENT_FLAGS, KEYBDINPUT, KEYEVENTF_EXTENDEDKEY, KEYEVENTF_KEYUP, SendInput, VIRTUAL_KEY, VK_CONTROL, VK_F23, VK_LWIN,
    VK_MENU, VK_RWIN, VK_SHIFT,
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

/// Whether the dock takes Windows' Start and Search keys.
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
fn is_search_chord(vk: u32, m: Mods) -> bool {
    (vk == u32::from(b'S') || vk == u32::from(b'Q')) && m.win && !m.other && !m.shift
}

fn is_copilot_search(vk: u32, m: Mods) -> bool {
    vk == u32::from(VK_F23.0) && m.win && m.shift && !m.other
}

fn copilot_choice_opens_search(choice: Option<&str>) -> bool {
    choice.is_some_and(|s| s.trim().eq_ignore_ascii_case("search"))
}

fn copilot_key_opens_search() -> bool {
    let choice = registry::read_string(w!("Software\\Microsoft\\Windows\\Shell\\BrandedKey"), w!("BrandedKeyChoiceType"));
    copilot_choice_opens_search(choice.as_deref())
}

#[derive(Debug, PartialEq, Eq)]
enum KeyAction {
    Pass,
    Swallow,
    Number(usize),
    Search,
}

fn key_action(vk: u32, m: Mods, up: bool, held: bool, want_search: bool, copilot: impl FnOnce() -> bool) -> KeyAction {
    // Finish a press even if the settings changed since it began.
    if up {
        return if held { KeyAction::Swallow } else { KeyAction::Pass };
    }
    if held && m.win {
        return KeyAction::Swallow;
    }
    if let Some(n) = number(vk, m) {
        return KeyAction::Number(n);
    }
    if want_search && (is_search_chord(vk, m) || (is_copilot_search(vk, m) && copilot())) {
        return KeyAction::Search;
    }
    KeyAction::Pass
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
    /// A second shortcut mustn't lose the first one's release.
    static HELD: [Cell<bool>; 256] = const { [const { Cell::new(false) }; 256] };
    static ALONE: Cell<WinAlone> = const { Cell::new(WinAlone(false)) };
}

/// The window told about a press (`WM_APP_NUMBER`).
static TARGET: AtomicIsize = AtomicIsize::new(0);
/// A key Windows gives no meaning: pressed while Win is down, it keeps
/// Start from opening when Win is let go (the key itself never arrives).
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
        let vk = k.vkCode;
        let digit = (u32::from(b'1')..=u32::from(b'9')).contains(&vk);
        let search = vk == u32::from(b'S') || vk == u32::from(b'Q') || vk == u32::from(VK_F23.0);
        if real && (digit || search) {
            let held = HELD.with(|keys| keys[vk as usize].get());
            let want_search = WANT_SEARCH.load(Ordering::Relaxed);
            let m = if up || (!digit && !want_search && !held) { Mods::default() } else { mods() };
            // A press left to Windows can repeat too. Only read its choice once.
            let action = key_action(vk, m, up, held, want_search, || !down(VK_F23) && copilot_key_opens_search());
            // A key held as the PC was locked may never have been let go here.
            HELD.with(|keys| keys[vk as usize].set(!up && action != KeyAction::Pass));
            match action {
                KeyAction::Pass => {}
                KeyAction::Swallow => return LRESULT(1),
                KeyAction::Number(n) => {
                    press_nothing();
                    tell(WM_APP_NUMBER, n, isize::from(m.shift));
                    return LRESULT(1);
                }
                KeyAction::Search => {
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
    fn the_copilot_key_never_opens_start() {
        for shift_first in [false, true] {
            let mut a = WinAlone::default();
            if shift_first {
                a.on_key(false, false, true, false);
            }
            a.on_key(true, false, true, shift_first);
            if !shift_first {
                a.on_key(false, false, true, false);
            }
            a.on_key(false, false, true, false); // F23 down
            a.on_key(false, true, false, false); // F23 up
            a.on_key(false, true, false, false); // Shift up
            assert!(!a.on_key(true, true, false, false));
        }
    }

    #[test]
    fn win_and_s_or_q_asks_for_search() {
        let win = Mods { win: true, ..Mods::default() };
        for vk in [u32::from(b'S'), u32::from(b'Q')] {
            assert!(is_search_chord(vk, win));
            assert!(!is_search_chord(vk, Mods::default()));
            assert!(!is_search_chord(vk, Mods { other: true, ..win }));
            // Win+Shift+S takes a screenshot.
            let shifted = Mods { shift: true, ..win };
            assert!(!is_search_chord(vk, shifted));
            assert!(!is_copilot_search(vk, shifted));
        }
        assert!(!is_search_chord(u32::from(b'A'), win));
    }

    #[test]
    fn only_win_shift_f23_can_be_the_copilot_key() {
        let vk = u32::from(VK_F23.0);
        let both = Mods { win: true, shift: true, other: false };
        assert!(is_copilot_search(vk, both));
        assert!(!is_search_chord(vk, both));
        assert!(!is_copilot_search(vk, Mods::default()));
        assert!(!is_copilot_search(vk, Mods { shift: false, ..both }));
        assert!(!is_copilot_search(vk, Mods { win: false, ..both }));
        assert!(!is_copilot_search(vk, Mods { other: true, ..both })); // Ctrl or Alt
    }

    #[test]
    fn only_an_explicit_search_choice_takes_the_copilot_key() {
        for choice in ["Search", "search", " SEARCH "] {
            assert!(copilot_choice_opens_search(Some(choice)));
        }
        for choice in [None, Some(""), Some("App"), Some("AppEnforcedByPolicy")] {
            assert!(!copilot_choice_opens_search(choice));
        }
    }

    #[test]
    fn the_copilot_choice_is_asked_only_on_the_first_press() {
        let vk = u32::from(VK_F23.0);
        let m = Mods { win: true, shift: true, other: false };
        let never = || -> bool { panic!("unexpected registry read") };
        assert_eq!(key_action(vk, m, false, false, true, || true), KeyAction::Search);
        assert_eq!(key_action(vk, m, false, false, true, || false), KeyAction::Pass);
        assert_eq!(key_action(vk, m, false, false, false, never), KeyAction::Pass);
        for enabled in [true, false] {
            assert_eq!(key_action(vk, m, false, true, enabled, never), KeyAction::Swallow);
            assert_eq!(key_action(vk, Mods::default(), true, true, enabled, never), KeyAction::Swallow);
            assert_eq!(key_action(vk, m, true, false, enabled, never), KeyAction::Pass);
        }
        let win = Mods { shift: false, ..m };
        assert_eq!(key_action(vk, win, false, false, true, never), KeyAction::Pass);
        assert_eq!(key_action(u32::from(b'S'), win, false, false, true, never), KeyAction::Search);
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
