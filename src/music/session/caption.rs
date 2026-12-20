//! Desktop Spotify restores its idle caption before the audio fade ends.
//! Watch only its main window, on the UI thread that pumps WinEvents.
use std::cell::RefCell;
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::Accessibility::{HWINEVENTHOOK, SetWinEventHook, UnhookWinEvent};
use windows::Win32::UI::WindowsAndMessaging::{
    EVENT_OBJECT_NAMECHANGE, FindWindowExW, GetWindowTextW, GetWindowThreadProcessId, OBJID_WINDOW, WINEVENT_OUTOFCONTEXT,
};
use super::{Shared, Signal, Weak, wake};

thread_local! {
    static TARGET: RefCell<Option<(HWND, Weak<Shared>)>> = const { RefCell::new(None) };
}

pub(super) struct Watch {
    hook: HWINEVENTHOOK,
    hwnd: HWND,
    pid: u32,
}

fn owner(hwnd: HWND) -> u32 {
    let mut pid = 0;
    unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)); }
    pid
}

impl Watch {
    pub fn valid(&self) -> bool {
        owner(self.hwnd) == self.pid
    }

    pub fn new(shared: Weak<Shared>) -> Option<Self> {
        // Minimized and cloaked players can still be playing. The dock's
        // task list intentionally leaves some of those windows out.
        let mut after = None;
        while let Ok(hwnd) = unsafe { FindWindowExW(None, after, windows::core::w!("Chrome_WidgetWin_1"), None) } {
            after = Some(hwnd);
            let pid = owner(hwnd);
            if pid == 0 || !crate::taskmgr::sys::exe_path(pid).is_some_and(|p| p.to_ascii_lowercase().ends_with("\\spotify.exe")) {
                continue;
            }
            let hook = unsafe {
                SetWinEventHook(EVENT_OBJECT_NAMECHANGE, EVENT_OBJECT_NAMECHANGE, None, Some(changed), pid, 0, WINEVENT_OUTOFCONTEXT)
            };
            if hook.is_invalid() {
                #[cfg(test)]
                eprintln!("Could not register caption hook: {:?}", windows::core::Error::from_thread());
                return None;
            }
            TARGET.replace(Some((hwnd, shared)));
            return Some(Self { hook, hwnd, pid });
        }
        None
    }
}

impl Drop for Watch {
    fn drop(&mut self) {
        TARGET.take();
        unsafe { let _ = UnhookWinEvent(self.hook); }
    }
}

fn idle(title: &str) -> bool {
    matches!(title, "Spotify" | "Spotify Premium" | "Spotify Free")
}

unsafe extern "system" fn changed(_: HWINEVENTHOOK, _: u32, hwnd: HWND, object: i32, child: i32, _: u32, _: u32) {
    if object != OBJID_WINDOW.0 || child != 0 { return; }
    TARGET.with_borrow(|target| {
        let Some((window, shared)) = target else { return };
        if *window != hwnd { return; }
        // One character longer than the longest idle caption. Never store
        // the track name or treat a silent passage as a pause.
        let mut buf = [0u16; 17];
        let n = unsafe { GetWindowTextW(hwnd, &mut buf) };
        if n > 0 {
            wake(shared, Signal::CaptionIdle(idle(&String::from_utf16_lossy(&buf[..n as usize]))));
        }
    });
}

#[cfg(test)]
mod tests {
    #[test]
    #[ignore = "requires desktop Spotify"]
    fn live_spotify_caption() {
        let watch = super::Watch::new(std::sync::Weak::new()).expect("Spotify window hook");
        assert!(watch.valid());
    }

    #[test]
    fn only_exact_idle_captions_signal_pause() {
        for name in ["Spotify", "Spotify Free", "Spotify Premium"] { assert!(super::idle(name)); }
        for name in ["", "Spotify - Track", "Spotify Premium Artist"] { assert!(!super::idle(name)); }
    }
}
