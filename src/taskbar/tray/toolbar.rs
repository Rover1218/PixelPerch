//! The icons by the clock as Windows 10's own taskbar has them. Windows 11
//! keeps them in its settings (`settings.rs`); Windows 10 keeps them only in
//! two toolbars of Explorer's: one on the taskbar, one under "^" (#529, #540).
//! Asked for a button, a toolbar writes it into its own program's memory, so a
//! page is borrowed there and read from here. Nothing of Explorer's is written.

use std::ffi::c_void;
use std::sync::Mutex;

use windows::Win32::Foundation::{CloseHandle, HANDLE, HWND, LPARAM, WPARAM};
use windows::Win32::System::Diagnostics::Debug::ReadProcessMemory;
use windows::Win32::System::Memory::{MEM_COMMIT, MEM_RELEASE, MEM_RESERVE, PAGE_READWRITE, VirtualAllocEx, VirtualFreeEx};
use windows::Win32::System::Threading::{OpenProcess, PROCESS_VM_OPERATION, PROCESS_VM_READ};
use windows::Win32::UI::Controls::{TB_BUTTONCOUNT, TB_GETBUTTON, TB_GETBUTTONTEXTW, TBBUTTON, TBSTATE_HIDDEN};
use windows::Win32::UI::WindowsAndMessaging::{FindWindowExW, GetWindowThreadProcessId, IsWindow, SMTO_ABORTIFHUNG, SendMessageTimeoutW};
use windows::core::{PCWSTR, w};

use crate::log;

/// How long Explorer gets for each answer.
const ASK_MS: u32 = 500;
/// More icons than anybody has.
const MOST: usize = 256;
/// The borrowed page: a button at its start, then a tip.
const PAGE: usize = 4096;
const TIP_AT: usize = 64;
const TIP_MOST: usize = 512;

/// An icon in one of the toolbars.
#[derive(Clone, Debug, PartialEq)]
pub struct Held {
    pub hwnd: u32,
    pub uid: u32,
    /// The message its app takes its clicks as.
    pub callback: u32,
    /// Explorer's picture of it (an HICON, good in every program).
    pub picture: isize,
    pub tip: String,
    pub hidden: bool,
}

/// What Explorer keeps with each button. Not documented, but the same in every
/// Windows from 7 to 10.
#[repr(C)]
#[derive(Clone, Copy, Default)]
struct Kept {
    hwnd: isize,
    uid: u32,
    callback: u32,
    more: [u32; 2],
    picture: isize,
}

/// The icons in the toolbars of `explorer` (its taskbar), or `None` when there
/// are none such (Windows 11) or Explorer didn't answer.
pub fn held(explorer: HWND) -> Option<Vec<Held>> {
    let bars = toolbars(explorer);
    if bars.is_empty() {
        return None;
    }
    let mut pid = 0u32;
    unsafe { GetWindowThreadProcessId(explorer, Some(&mut pid)) };
    let mut page = Page::borrow(pid)?;
    let mut out = Vec::new();
    for bar in bars {
        out.append(&mut page.icons(bar)?);
    }
    Some(out)
}

fn child(parent: Option<HWND>, class: PCWSTR) -> Option<HWND> {
    unsafe { FindWindowExW(parent, None, class, None) }.ok().filter(|h| !h.is_invalid())
}

fn toolbars(explorer: HWND) -> Vec<HWND> {
    let pid = |h: HWND| {
        let mut p = 0u32;
        unsafe { GetWindowThreadProcessId(h, Some(&mut p)) };
        p
    };
    let bar = w!("ToolbarWindow32");
    let on_bar = child(Some(explorer), w!("TrayNotifyWnd")).and_then(|n| child(Some(n), w!("SysPager"))).and_then(|p| child(Some(p), bar));
    let under = child(None, w!("NotifyIconOverflowWindow")).filter(|o| pid(*o) == pid(explorer)).and_then(|o| child(Some(o), bar));
    on_bar.into_iter().chain(under).collect()
}

/// Pages left behind in a program that didn't answer (see `Page::waiting`).
static LEFT: Mutex<(u32, u32)> = Mutex::new((0, 0));
/// After that many it isn't asked again until it has started anew.
const MOST_LEFT: u32 = 4;

/// How many pages were left in `pid`, with `more` now.
fn left(pid: u32, more: u32) -> u32 {
    let mut l = LEFT.lock().unwrap_or_else(|e| e.into_inner());
    *l = (pid, if l.0 == pid { l.1 + more } else { more });
    l.1
}

/// A page of memory in another program.
struct Page {
    pid: u32,
    process: HANDLE,
    at: *mut c_void,
    /// The toolbar didn't answer in time and may still write to it: then it
    /// stays, rather than hit something else.
    waiting: bool,
}

impl Page {
    fn borrow(pid: u32) -> Option<Page> {
        if left(pid, 0) >= MOST_LEFT {
            return None;
        }
        let process = unsafe { OpenProcess(PROCESS_VM_OPERATION | PROCESS_VM_READ, false, pid) }.map_err(|e| log::debug(&format!("tray: Explorer can't be read: {e}"))).ok()?;
        let at = unsafe { VirtualAllocEx(process, None, PAGE, MEM_COMMIT | MEM_RESERVE, PAGE_READWRITE) };
        if at.is_null() {
            unsafe {
                let _ = CloseHandle(process);
            }
            return None;
        }
        Some(Page { pid, process, at, waiting: false })
    }

    fn ask(&mut self, bar: HWND, msg: u32, wp: usize, lp: isize) -> Option<isize> {
        let mut answer = 0usize;
        let sent = unsafe { SendMessageTimeoutW(bar, msg, WPARAM(wp), LPARAM(lp), SMTO_ABORTIFHUNG, ASK_MS, Some(&mut answer)) };
        if sent.0 == 0 {
            self.waiting = true;
            return None;
        }
        Some(answer as isize)
    }

    /// `T` as it lies at `from` in the other program: numbers only.
    fn read<T: Copy + Default>(&self, from: usize) -> Option<T> {
        let mut out = T::default();
        let mut got = 0usize;
        // SAFETY: `out` has room for all of T, and every T read here is made of
        // plain numbers, good whatever they are.
        unsafe { ReadProcessMemory(self.process, from as *const c_void, (&raw mut out).cast(), size_of::<T>(), Some(&mut got)) }.ok()?;
        (got == size_of::<T>()).then_some(out)
    }

    /// `None` when the toolbar doesn't answer.
    fn icons(&mut self, bar: HWND) -> Option<Vec<Held>> {
        let n = self.ask(bar, TB_BUTTONCOUNT, 0, 0)?.max(0) as usize;
        let mut out = Vec::with_capacity(n.min(MOST));
        for i in 0..n.min(MOST) {
            if self.ask(bar, TB_GETBUTTON, i, self.at as isize)? == 0 {
                continue;
            }
            let Some(button) = self.read::<Button>(self.at as usize) else { continue };
            let Some(kept) = self.read::<Kept>(button.data) else { continue };
            if kept.hwnd == 0 || !unsafe { IsWindow(Some(HWND(kept.hwnd as *mut _))) }.as_bool() {
                continue;
            }
            let tip = self.tip(bar, button.command)?;
            let hidden = u32::from(button.state) & TBSTATE_HIDDEN != 0;
            out.push(Held { hwnd: kept.hwnd as u32, uid: kept.uid, callback: kept.callback, picture: kept.picture, tip, hidden });
        }
        Some(out)
    }

    fn tip(&mut self, bar: HWND, command: i32) -> Option<String> {
        // Asked for its length first: the toolbar writes however long it is.
        let n = self.ask(bar, TB_GETBUTTONTEXTW, command as usize, 0)?;
        if n <= 0 || n as usize >= TIP_MOST {
            return Some(String::new());
        }
        let n = self.ask(bar, TB_GETBUTTONTEXTW, command as usize, self.at as isize + TIP_AT as isize)?.clamp(0, TIP_MOST as isize) as usize;
        let mut units = [0u16; TIP_MOST];
        let mut got = 0usize;
        // SAFETY: `units` has room for the `n` (at most TIP_MOST) units asked for.
        let read = unsafe { ReadProcessMemory(self.process, (self.at as usize + TIP_AT) as *const c_void, units.as_mut_ptr().cast(), n * 2, Some(&mut got)) };
        let units = if read.is_ok() { &units[..got / 2] } else { &[] };
        Some(String::from_utf16_lossy(units.split(|u| *u == 0).next().unwrap_or_default()))
    }
}

impl Drop for Page {
    fn drop(&mut self) {
        unsafe {
            if self.waiting {
                left(self.pid, 1);
            } else {
                let _ = VirtualFreeEx(self.process, self.at, 0, MEM_RELEASE);
            }
            let _ = CloseHandle(self.process);
        }
    }
}

/// A TBBUTTON, as plain numbers.
#[repr(C)]
#[derive(Clone, Copy, Default)]
struct Button {
    bitmap: i32,
    command: i32,
    state: u8,
    style: u8,
    reserved: [u8; 6],
    data: usize,
    text: isize,
}

const _: () = assert!(size_of::<Button>() == size_of::<TBBUTTON>() && size_of::<Kept>() == 32 && size_of::<Button>() <= TIP_AT && TIP_AT + TIP_MOST * 2 <= PAGE);

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader};
    use windows::Win32::UI::Controls::{ICC_BAR_CLASSES, INITCOMMONCONTROLSEX, InitCommonControlsEx, TB_ADDBUTTONSW, TB_BUTTONSTRUCTSIZE};
    use windows::Win32::UI::WindowsAndMessaging::{
        CopyIcon, CreateWindowExW, DestroyIcon, DispatchMessageW, GetIconInfo, HICON, ICONINFO, IDI_INFORMATION, LoadIconW, MSG, PM_REMOVE, PeekMessageW, SendMessageW, WINDOW_EX_STYLE, WS_POPUP,
    };

    /// A toolbar as Explorer's, never shown, and its window.
    fn toolbar() -> HWND {
        unsafe {
            let _ = InitCommonControlsEx(&INITCOMMONCONTROLSEX { dwSize: size_of::<INITCOMMONCONTROLSEX>() as u32, dwICC: ICC_BAR_CLASSES });
            let bar = CreateWindowExW(WINDOW_EX_STYLE(0), w!("ToolbarWindow32"), w!(""), WS_POPUP, 0, 0, 10, 10, None, None, None, None).unwrap();
            SendMessageW(bar, TB_BUTTONSTRUCTSIZE, Some(WPARAM(size_of::<TBBUTTON>())), None);
            let picture = LoadIconW(None, IDI_INFORMATION).unwrap().0 as isize;
            for (i, (hwnd, tip, state)) in [(bar.0 as isize, w!("Chat: 2 messages"), 4u8), (bar.0 as isize, w!("हिन्दी 你好"), 4 | 8), (0x7FFF_FFF0, w!("its window is gone"), 4)].into_iter().enumerate() {
                let kept = Box::leak(Box::new(Kept { hwnd, uid: 7 + i as u32, callback: 0x8001, picture, ..Kept::default() }));
                let b = TBBUTTON { idCommand: 100 + i as i32, fsState: state, dwData: &raw const *kept as usize, iString: tip.0 as isize, ..Default::default() };
                assert_ne!(SendMessageW(bar, TB_ADDBUTTONSW, Some(WPARAM(1)), Some(LPARAM(&raw const b as isize))).0, 0);
            }
            bar
        }
    }

    fn check(icons: &[Held], bar: u32) {
        let short: Vec<_> = icons.iter().map(|h| (h.hwnd, h.uid, h.callback, h.tip.as_str(), h.hidden)).collect();
        assert_eq!(short, [(bar, 7, 0x8001, "Chat: 2 messages", false), (bar, 8, 0x8001, "हिन्दी 你好", true)], "the one without a window is left out");
    }

    #[test]
    fn a_toolbars_icons_are_read_with_their_tips_and_where_clicks_go() {
        let bar = toolbar();
        check(&Page::borrow(std::process::id()).unwrap().icons(bar).unwrap(), bar.0 as u32);
    }

    /// The other program of the next test: has the toolbar, and answers.
    #[test]
    #[ignore = "only runs inside the next one"]
    fn holds_a_toolbar_for_a_while() {
        println!("bar {}", toolbar().0 as isize);
        let (start, mut msg) = (std::time::Instant::now(), MSG::default());
        while start.elapsed().as_secs() < 5 {
            unsafe {
                while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                    DispatchMessageW(&msg);
                }
            }
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
    }

    #[test]
    fn another_programs_toolbar_is_read_and_its_pictures_can_be_copied() {
        let mut other = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["holds_a_toolbar_for_a_while", "--ignored", "--nocapture"])
            .stdout(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        let lines = BufReader::new(other.stdout.take().unwrap()).lines();
        let bar: isize = lines.map_while(Result::ok).find_map(|l| l.split_once("bar ").and_then(|(_, n)| n.trim().parse().ok())).expect("its toolbar");
        let mut page = Page::borrow(other.id()).unwrap();
        let icons = page.icons(HWND(bar as *mut _)).expect("an answer");
        check(&icons, bar as u32);
        unsafe {
            let copy = CopyIcon(HICON(icons[0].picture as *mut _)).expect("a copy of its picture");
            let mut info = ICONINFO::default();
            assert!(GetIconInfo(copy, &mut info).is_ok());
            let _ = DestroyIcon(copy);
        }
        drop(page);
        let _ = other.kill();
        let _ = other.wait();
    }

    #[test]
    fn a_program_that_never_answers_is_left_alone_after_a_few_times() {
        assert_eq!((left(4_000_001, 0), left(4_000_001, 1), left(4_000_001, 1)), (0, 1, 2));
        assert_eq!(left(4_000_002, 0), 0, "it has started anew");
    }

    #[test]
    fn a_program_that_is_gone_has_none() {
        assert!(Page::borrow(0).is_none());
    }
}
