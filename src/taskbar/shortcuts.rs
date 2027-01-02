//! Opening Windows' own UI from the dock (Start, Search, Quick Settings,
//! Notification Center, Quick Links and Show Desktop).
//!
//! The dock keeps `WS_EX_NOACTIVATE` so clicking it does not steal focus from
//! the active app. When a windowed game is in the foreground, however, leaving
//! it active lets UIPI (elevated games) or foreground-gated keyboard filtering
//! (`WH_KEYBOARD_LL`, DirectInput) drop the synthetic Win shortcuts. Handing
//! foreground briefly to an invisible, non-topmost tool window avoids both
//! without altering topmost Z-order (#194, #197, #423).

use std::sync::Once;
use std::sync::atomic::{AtomicBool, Ordering};

use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::{VK_ESCAPE, VK_LWIN};
use windows::Win32::UI::Shell::{IShellDispatch4, Shell};
use windows::Win32::UI::WindowsAndMessaging::{
    ASFW_ANY, AllowSetForegroundWindow, CreateWindowExW, DefWindowProcW, DestroyWindow, GetForegroundWindow,
    GetWindowThreadProcessId, IsWindow, KillTimer, LWA_ALPHA, PostMessageW, RegisterClassExW, SC_TASKLIST,
    SW_HIDE, SWP_NOACTIVATE, SWP_NOZORDER, SWP_SHOWWINDOW, SetForegroundWindow, SetLayeredWindowAttributes,
    SetTimer, SetWindowPos, ShowWindow, WA_INACTIVE, WM_ACTIVATE, WM_CLOSE, WM_SYSCOMMAND, WM_TIMER, WNDCLASSEXW,
    WS_EX_LAYERED, WS_EX_TOOLWINDOW, WS_POPUP,
};
use windows::core::{PCWSTR, w};

use super::{explorer, quick, winwatch};
use crate::controls::system::{InputResult, send_keys_checked};
use crate::log;

/// Window class for the invisible, non-topmost foreground handoff helper.
const FOCUS_CLASS: PCWSTR = w!("PixelPerchFocus");
/// Safety timer to hide the handoff helper if no Windows panel takes focus.
const TIMER_HIDE: usize = 1;
const HIDE_MS: u32 = 450;
/// Sends Start's key after the handoff once Windows has settled on the new screen.
const TIMER_SEND: usize = 2;
const SETTLE_MS: u32 = 100;
/// Whether the helper has a pending `TIMER_SEND` (only used on the UI thread).
static SEND_PENDING: AtomicBool = AtomicBool::new(false);

pub const KEYS_START: [u16; 1] = [VK_LWIN.0];
pub const KEYS_SEARCH: [u16; 2] = [VK_LWIN.0, b'S' as u16];
pub const KEYS_QUICK: [u16; 2] = quick::WIN_A;
pub const KEYS_NOTIFICATIONS_11: [u16; 2] = [VK_LWIN.0, b'N' as u16];
pub const KEYS_DESKTOP: [u16; 2] = [VK_LWIN.0, b'D' as u16];
pub const KEYS_QUICK_LINKS: [u16; 2] = [VK_LWIN.0, b'X' as u16];

/// Windows UI surface triggered from the dock.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShellUi {
    Start,
    Search,
    QuickSettings,
    Notifications,
    Desktop,
    QuickLinks,
}

/// What held the foreground when the dock button was clicked.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FrontKind {
    /// One of PixelPerch's own windows (for example, an open flyout).
    Ours,
    /// A recognised Windows shell panel (Start, Search, Quick Settings, Action Center).
    ShellPanel,
    /// A fullscreen app covering its monitor (not an ordinary maximised window).
    Fullscreen,
    /// An ordinary window on another screen than the clicked dock.
    Elsewhere,
    /// Any other application window (ordinary window, windowed game or elevated app).
    Other,
    /// No foreground window.
    None,
}

/// How to carry out a dock click for Windows' own UI.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Dispatch {
    /// The panel was already dismissed by the mouse press; nothing left to do.
    Nothing,
    /// Close an open Start or Search panel that still holds focus.
    CloseEscape,
    /// Close Quick Settings that still holds focus.
    CloseQuick,
    /// Send the shortcut directly without moving foreground.
    SendDirect(&'static [u16]),
    /// Move foreground to our non-topmost handoff window first, then send the
    /// shortcut. When `start_fallback` is set, fall back to Explorer's
    /// `SC_TASKLIST` if handoff or `SendInput` fails.
    HandoffThenSend { keys: &'static [u16], start_fallback: bool },
    /// Move foreground to our non-topmost handoff window, wait briefly for
    /// Windows to settle on the new screen, then send Start's key.
    HandoffThenStart,
    /// Ask Explorer to open Start directly (#209 for fullscreen apps).
    ExplorerStart,
    /// Toggle the desktop via `IShellDispatch4::ToggleDesktop` without key
    /// injection or dock activation.
    ToggleDesktop,
}

/// Pure foreground classification for `plan`.
pub fn classify_front(has_front: bool, is_ours: bool, is_shell_panel: bool, is_fullscreen: bool, elsewhere: bool) -> FrontKind {
    if !has_front {
        FrontKind::None
    } else if is_ours {
        FrontKind::Ours
    } else if is_shell_panel {
        FrontKind::ShellPanel
    } else if is_fullscreen {
        FrontKind::Fullscreen
    } else if elsewhere {
        FrontKind::Elsewhere
    } else {
        FrontKind::Other
    }
}

/// Whether the front window's monitor is a known screen different from the dock's.
pub fn is_elsewhere(front_monitor: Option<&str>, dock_monitor: &str) -> bool {
    front_monitor.is_some_and(|id| id != dock_monitor)
}

/// Pure dispatch plan for a dock click on Windows' own UI.
///
/// Closing an already-open panel never triggers a foreground handoff, so
/// dismissing Start, Search or Quick Settings stays identical to Windows' own
/// taskbar. When opening while an external window (such as a windowed game)
/// holds foreground, we hand foreground to our non-topmost helper first so
/// neither UIPI nor foreground-gated keyboard filtering blocks the shortcut.
pub fn plan(ui: ShellUi, front: FrontKind, was_open: bool, open_now: bool, is_win11: bool) -> Dispatch {
    match ui {
        ShellUi::Start => {
            if was_open {
                return if open_now { Dispatch::CloseEscape } else { Dispatch::Nothing };
            }
            match front {
                FrontKind::Fullscreen => Dispatch::ExplorerStart,
                FrontKind::Ours | FrontKind::ShellPanel => Dispatch::SendDirect(&KEYS_START),
                FrontKind::Elsewhere => Dispatch::HandoffThenStart,
                FrontKind::Other | FrontKind::None => Dispatch::HandoffThenSend { keys: &KEYS_START, start_fallback: true },
            }
        }
        ShellUi::Search => {
            if was_open {
                return if open_now { Dispatch::CloseEscape } else { Dispatch::Nothing };
            }
            match front {
                FrontKind::Ours | FrontKind::ShellPanel => Dispatch::SendDirect(&KEYS_SEARCH),
                FrontKind::Other | FrontKind::Elsewhere | FrontKind::Fullscreen | FrontKind::None => Dispatch::HandoffThenSend { keys: &KEYS_SEARCH, start_fallback: false },
            }
        }
        ShellUi::QuickSettings => {
            if was_open {
                return if open_now { Dispatch::CloseQuick } else { Dispatch::Nothing };
            }
            if open_now {
                return Dispatch::SendDirect(&KEYS_QUICK);
            }
            match front {
                FrontKind::Ours | FrontKind::ShellPanel => Dispatch::SendDirect(&KEYS_QUICK),
                FrontKind::Other | FrontKind::Elsewhere | FrontKind::Fullscreen | FrontKind::None => Dispatch::HandoffThenSend { keys: &KEYS_QUICK, start_fallback: false },
            }
        }
        ShellUi::Notifications => {
            let keys: &'static [u16] = if is_win11 { &KEYS_NOTIFICATIONS_11 } else { &KEYS_QUICK };
            match front {
                FrontKind::Ours | FrontKind::ShellPanel => Dispatch::SendDirect(keys),
                FrontKind::Other | FrontKind::Elsewhere | FrontKind::Fullscreen | FrontKind::None => Dispatch::HandoffThenSend { keys, start_fallback: false },
            }
        }
        ShellUi::QuickLinks => match front {
            FrontKind::Ours | FrontKind::ShellPanel => Dispatch::SendDirect(&KEYS_QUICK_LINKS),
            FrontKind::Other | FrontKind::Elsewhere | FrontKind::Fullscreen | FrontKind::None => Dispatch::HandoffThenSend { keys: &KEYS_QUICK_LINKS, start_fallback: false },
        },
        ShellUi::Desktop => Dispatch::ToggleDesktop,
    }
}

/// Outcome of the handoff + `SendInput` step, used to decide whether Start
/// should fall back to Explorer's `SC_TASKLIST`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HandoffOutcome {
    /// All events were inserted after taking foreground (or no fallback wanted).
    Done,
    /// Handoff or `SendInput` failed on Start; ask Explorer directly.
    FallbackExplorer,
}

/// Pure decision for whether `HandoffThenSend` should fall back to Explorer.
pub fn after_handoff(handoff_ok: bool, input: Option<InputResult>, start_fallback: bool) -> HandoffOutcome {
    if !start_fallback {
        return HandoffOutcome::Done;
    }
    if handoff_ok && input.is_some_and(InputResult::all_sent) {
        HandoffOutcome::Done
    } else {
        HandoffOutcome::FallbackExplorer
    }
}

/// Whether `exe_path` belongs to a Windows shell panel host whose foreground
/// state does not need a handoff (Start, Search, Quick Settings, Action Center).
pub fn is_shell_host_exe(path: &str) -> bool {
    let Some(name) = path.rsplit(['\\', '/']).next() else { return false };
    matches!(
        name.to_ascii_lowercase().as_str(),
        "startmenuexperiencehost.exe" | "searchhost.exe" | "searchapp.exe" | "searchui.exe" | "shellexperiencehost.exe" | "shellhost.exe"
    )
}

/// Whether `class` is the Windows desktop (`Progman` / `WorkerW`).
pub fn is_desktop_class(class: &str) -> bool {
    matches!(class, "Progman" | "WorkerW")
}

/// Whether `front` is currently a recognised Windows shell panel.
pub fn is_shell_panel_window(front: HWND) -> bool {
    if front.is_invalid() {
        return false;
    }
    if is_desktop_class(&winwatch::class_of(front)) || winwatch::shell_panel_in_front().is_some() || quick::is_open() {
        return true;
    }
    winwatch::program_of(front.0 as isize).is_some_and(|p| is_shell_host_exe(&p))
}

/// Invisible, non-topmost, unowned 1x1 tool window on the UI thread used to
/// take foreground briefly before injecting Windows shell shortcuts.
#[derive(Default)]
pub struct FocusHandoff {
    hwnd: Option<HWND>,
}

impl FocusHandoff {
    /// Whether `h` is our handoff window (so the dock ignores its activation).
    pub fn is_hwnd(&self, h: isize) -> bool {
        self.hwnd.is_some_and(|w| w.0 as isize == h)
    }

    /// Takes foreground onto the non-topmost helper at `(x, y)` on the clicked
    /// bar's monitor, grants foreground permission to Windows shell processes,
    /// and arms a short hide timer. Never touches topmost Z-order.
    pub fn take_foreground(&mut self, at: (i32, i32)) -> bool {
        let Some(hwnd) = self.ensure_window(at) else { return false };
        unsafe {
            let _ = KillTimer(Some(hwnd), TIMER_SEND);
            SEND_PENDING.store(false, Ordering::SeqCst);
            let _ = KillTimer(Some(hwnd), TIMER_HIDE);
            let _ = SetWindowPos(hwnd, None, at.0, at.1, 1, 1, SWP_NOZORDER | SWP_NOACTIVATE | SWP_SHOWWINDOW);
            let _ = SetForegroundWindow(hwnd);
            let ok = GetForegroundWindow() == hwnd;
            if ok {
                let _ = AllowSetForegroundWindow(ASFW_ANY);
                SetTimer(Some(hwnd), TIMER_HIDE, HIDE_MS, None);
            } else {
                let _ = ShowWindow(hwnd, SW_HIDE);
            }
            ok
        }
    }

    fn ensure_window(&mut self, at: (i32, i32)) -> Option<HWND> {
        if let Some(h) = self.hwnd
            && unsafe { IsWindow(Some(h)) }.as_bool()
        {
            return Some(h);
        }
        register_focus_class();
        let instance = unsafe { GetModuleHandleW(None) }.ok()?;
        let hwnd = unsafe {
            CreateWindowExW(
                WS_EX_TOOLWINDOW | WS_EX_LAYERED,
                FOCUS_CLASS,
                w!(""),
                WS_POPUP,
                at.0,
                at.1,
                1,
                1,
                None,
                None,
                Some(instance.into()),
                None,
            )
        }
        .map_err(|e| log::debug(&format!("taskbar: focus helper failed: {e}")))
        .ok()?;
        unsafe {
            let _ = SetLayeredWindowAttributes(hwnd, COLORREF(0), 0, LWA_ALPHA);
        }
        self.hwnd = Some(hwnd);
        Some(hwnd)
    }
}

impl Drop for FocusHandoff {
    fn drop(&mut self) {
        if let Some(h) = self.hwnd.take() {
            unsafe {
                let _ = KillTimer(Some(h), TIMER_SEND);
                SEND_PENDING.store(false, Ordering::SeqCst);
                let _ = KillTimer(Some(h), TIMER_HIDE);
                let _ = DestroyWindow(h);
            }
        }
    }
}

fn register_focus_class() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| unsafe {
        let Ok(instance) = GetModuleHandleW(None) else { return };
        let wc = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(focus_wndproc),
            hInstance: instance.into(),
            lpszClassName: FOCUS_CLASS,
            ..Default::default()
        };
        RegisterClassExW(&wc);
    });
}

unsafe extern "system" fn focus_wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_ACTIVATE if (wp.0 & 0xFFFF) as u32 == WA_INACTIVE => {
            unsafe {
                let _ = KillTimer(Some(hwnd), TIMER_SEND);
                SEND_PENDING.store(false, Ordering::SeqCst);
                let _ = KillTimer(Some(hwnd), TIMER_HIDE);
                let _ = ShowWindow(hwnd, SW_HIDE);
            }
            LRESULT(0)
        }
        WM_TIMER if wp.0 == TIMER_HIDE => {
            unsafe {
                let _ = KillTimer(Some(hwnd), TIMER_SEND);
                SEND_PENDING.store(false, Ordering::SeqCst);
                let _ = KillTimer(Some(hwnd), TIMER_HIDE);
                let _ = ShowWindow(hwnd, SW_HIDE);
            }
            LRESULT(0)
        }
        WM_TIMER if wp.0 == TIMER_SEND => {
            unsafe {
                let _ = KillTimer(Some(hwnd), TIMER_SEND);
                SEND_PENDING.store(false, Ordering::SeqCst);
                if GetForegroundWindow() == hwnd {
                    let input = send_keys_checked(&KEYS_START);
                    if !input.all_sent() {
                        let _ = explorer_start();
                    }
                }
            }
            LRESULT(0)
        }
        WM_CLOSE => {
            unsafe {
                let _ = KillTimer(Some(hwnd), TIMER_SEND);
                SEND_PENDING.store(false, Ordering::SeqCst);
                let _ = KillTimer(Some(hwnd), TIMER_HIDE);
                let _ = ShowWindow(hwnd, SW_HIDE);
            }
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wp, lp) },
    }
}

/// Asks Explorer's main taskbar window directly to open Start (`SC_TASKLIST`),
/// granting Explorer foreground permission first. Returns whether the message
/// was posted.
pub fn explorer_start() -> bool {
    let Some(tray) = explorer::explorer_main_tray() else {
        log::debug("taskbar: Explorer tray not found for Start");
        return false;
    };
    let mut pid = 0u32;
    unsafe {
        GetWindowThreadProcessId(tray, Some(&mut pid));
        if pid != 0 {
            let _ = AllowSetForegroundWindow(pid);
        }
        match PostMessageW(Some(tray), WM_SYSCOMMAND, WPARAM(SC_TASKLIST as usize), LPARAM(0)) {
            Ok(()) => true,
            Err(e) => {
                log::debug(&format!("taskbar: Explorer Start post failed: {e}"));
                false
            }
        }
    }
}

/// Toggles Show Desktop via Windows' documented `IShellDispatch4::ToggleDesktop`
/// API without injecting Win+D or activating the topmost dock.
pub fn toggle_desktop() -> bool {
    let result: windows::core::Result<()> = unsafe {
        CoCreateInstance::<_, IShellDispatch4>(&Shell, None, CLSCTX_INPROC_SERVER).and_then(|shell| shell.ToggleDesktop())
    };
    match result {
        Ok(()) => true,
        Err(e) => {
            log::debug(&format!("taskbar: ToggleDesktop failed: {e}"));
            false
        }
    }
}

/// Sends the shortcut after a handoff attempt, falling back to Explorer for Start.
fn send_after_handoff(handoff_ok: bool, keys: &[u16], start_fallback: bool) {
    let input = if handoff_ok || !start_fallback { Some(send_keys_checked(keys)) } else { None };
    if after_handoff(handoff_ok, input, start_fallback) == HandoffOutcome::FallbackExplorer
        && !explorer_start()
        && input.is_none()
    {
        let _ = send_keys_checked(keys);
    }
}

/// Executes a `Dispatch` plan for a dock click. `run_desktop` lets the caller
/// step PixelPerch's proxy `Shell_TrayWnd` aside so `ToggleDesktop` talks to
/// Explorer directly.
pub fn execute(dispatch: Dispatch, handoff: &mut FocusHandoff, at: (i32, i32), run_desktop: impl FnOnce() -> bool) {
    // A second Start click while the settle timer is pending lets the timer send.
    if SEND_PENDING.load(Ordering::SeqCst) && matches!(dispatch, Dispatch::SendDirect(keys) if keys == &KEYS_START[..]) {
        return;
    }
    if let Some(hwnd) = handoff.hwnd {
        unsafe {
            let _ = KillTimer(Some(hwnd), TIMER_SEND);
        }
    }
    SEND_PENDING.store(false, Ordering::SeqCst);
    match dispatch {
        Dispatch::Nothing => {}
        Dispatch::CloseEscape => {
            let _ = send_keys_checked(&[VK_ESCAPE.0]);
        }
        Dispatch::CloseQuick => {
            let _ = send_keys_checked(&KEYS_QUICK);
        }
        Dispatch::SendDirect(keys) => {
            unsafe {
                let _ = AllowSetForegroundWindow(ASFW_ANY);
            }
            let _ = send_keys_checked(keys);
        }
        Dispatch::HandoffThenSend { keys, start_fallback } => {
            let handoff_ok = handoff.take_foreground(at);
            send_after_handoff(handoff_ok, keys, start_fallback);
        }
        Dispatch::HandoffThenStart => {
            let handoff_ok = handoff.take_foreground(at);
            let armed = handoff_ok
                && handoff.hwnd.is_some_and(|hwnd| unsafe { SetTimer(Some(hwnd), TIMER_SEND, SETTLE_MS, None) != 0 });
            if armed {
                SEND_PENDING.store(true, Ordering::SeqCst);
            } else {
                send_after_handoff(handoff_ok, &KEYS_START, true);
            }
        }
        Dispatch::ExplorerStart => {
            if !explorer_start() {
                let _ = handoff.take_foreground(at);
                let _ = send_keys_checked(&KEYS_START);
            }
        }
        Dispatch::ToggleDesktop => {
            if !run_desktop() {
                // Fallback without activating the topmost dock (#194, #197).
                let _ = send_keys_checked(&KEYS_DESKTOP);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_windowed_game_gets_a_foreground_handoff_for_windows_panels() {
        assert_eq!(
            plan(ShellUi::Start, FrontKind::Other, false, false, true),
            Dispatch::HandoffThenSend { keys: &KEYS_START, start_fallback: true }
        );
        assert_eq!(
            plan(ShellUi::Search, FrontKind::Other, false, false, true),
            Dispatch::HandoffThenSend { keys: &KEYS_SEARCH, start_fallback: false }
        );
        assert_eq!(
            plan(ShellUi::QuickSettings, FrontKind::Other, false, false, true),
            Dispatch::HandoffThenSend { keys: &KEYS_QUICK, start_fallback: false }
        );
        assert_eq!(
            plan(ShellUi::Notifications, FrontKind::Other, false, false, true),
            Dispatch::HandoffThenSend { keys: &KEYS_NOTIFICATIONS_11, start_fallback: false }
        );
        assert_eq!(
            plan(ShellUi::QuickLinks, FrontKind::Other, false, false, true),
            Dispatch::HandoffThenSend { keys: &KEYS_QUICK_LINKS, start_fallback: false }
        );
    }

    #[test]
    fn a_focused_flyout_or_shell_panel_needs_no_handoff() {
        for front in [FrontKind::Ours, FrontKind::ShellPanel] {
            assert_eq!(plan(ShellUi::Start, front, false, false, true), Dispatch::SendDirect(&KEYS_START));
            assert_eq!(plan(ShellUi::Search, front, false, false, true), Dispatch::SendDirect(&KEYS_SEARCH));
            assert_eq!(plan(ShellUi::QuickSettings, front, false, false, true), Dispatch::SendDirect(&KEYS_QUICK));
            assert_eq!(plan(ShellUi::Notifications, front, false, false, true), Dispatch::SendDirect(&KEYS_NOTIFICATIONS_11));
            assert_eq!(plan(ShellUi::QuickLinks, front, false, false, true), Dispatch::SendDirect(&KEYS_QUICK_LINKS));
        }
    }

    #[test]
    fn a_fullscreen_app_preserves_explorer_start_and_hands_off_other_panels() {
        assert_eq!(plan(ShellUi::Start, FrontKind::Fullscreen, false, false, true), Dispatch::ExplorerStart);
        assert_eq!(
            plan(ShellUi::Search, FrontKind::Fullscreen, false, false, true),
            Dispatch::HandoffThenSend { keys: &KEYS_SEARCH, start_fallback: false }
        );
        assert_eq!(
            plan(ShellUi::QuickSettings, FrontKind::Fullscreen, false, false, true),
            Dispatch::HandoffThenSend { keys: &KEYS_QUICK, start_fallback: false }
        );
    }

    #[test]
    fn closing_a_panel_never_prepares_foreground() {
        assert_eq!(plan(ShellUi::Start, FrontKind::ShellPanel, true, true, true), Dispatch::CloseEscape);
        assert_eq!(plan(ShellUi::Start, FrontKind::Other, true, false, true), Dispatch::Nothing);
        assert_eq!(plan(ShellUi::Search, FrontKind::ShellPanel, true, true, true), Dispatch::CloseEscape);
        assert_eq!(plan(ShellUi::Search, FrontKind::Other, true, false, true), Dispatch::Nothing);
        assert_eq!(plan(ShellUi::QuickSettings, FrontKind::ShellPanel, true, true, true), Dispatch::CloseQuick);
        assert_eq!(plan(ShellUi::QuickSettings, FrontKind::Other, true, false, true), Dispatch::Nothing);
    }

    #[test]
    fn windows_10_clock_opens_action_center_and_windows_11_uses_win_n() {
        assert_eq!(
            plan(ShellUi::Notifications, FrontKind::Other, false, false, true),
            Dispatch::HandoffThenSend { keys: &KEYS_NOTIFICATIONS_11, start_fallback: false }
        );
        assert_eq!(
            plan(ShellUi::Notifications, FrontKind::Other, false, false, false),
            Dispatch::HandoffThenSend { keys: &KEYS_QUICK, start_fallback: false }
        );
    }

    #[test]
    fn show_desktop_always_uses_toggle_desktop_without_activating_the_dock() {
        for front in [FrontKind::Ours, FrontKind::ShellPanel, FrontKind::Fullscreen, FrontKind::Other, FrontKind::None] {
            assert_eq!(plan(ShellUi::Desktop, front, false, false, true), Dispatch::ToggleDesktop);
        }
    }

    #[test]
    fn start_falls_back_to_explorer_only_when_handoff_or_send_input_fails() {
        let ok = InputResult { requested: 2, inserted: 2 };
        let partial = InputResult { requested: 2, inserted: 1 };
        let blocked = InputResult { requested: 2, inserted: 0 };

        assert_eq!(after_handoff(true, Some(ok), true), HandoffOutcome::Done);
        assert_eq!(after_handoff(false, None, true), HandoffOutcome::FallbackExplorer);
        assert_eq!(after_handoff(true, Some(blocked), true), HandoffOutcome::FallbackExplorer);
        assert_eq!(after_handoff(true, Some(partial), true), HandoffOutcome::FallbackExplorer);
        assert_eq!(after_handoff(false, Some(blocked), false), HandoffOutcome::Done);
    }

    #[test]
    fn front_classification_prioritises_ours_and_shell_before_fullscreen() {
        assert_eq!(classify_front(false, false, false, false, false), FrontKind::None);
        assert_eq!(classify_front(true, true, true, true, true), FrontKind::Ours);
        assert_eq!(classify_front(true, false, true, true, true), FrontKind::ShellPanel);
        assert_eq!(classify_front(true, false, false, true, true), FrontKind::Fullscreen);
        assert_eq!(classify_front(true, false, false, false, true), FrontKind::Elsewhere);
        assert_eq!(classify_front(true, false, false, false, false), FrontKind::Other);
    }

    #[test]
    fn only_a_known_different_monitor_counts_as_elsewhere() {
        assert!(!is_elsewhere(Some("\\\\.\\DISPLAY1"), "\\\\.\\DISPLAY1"));
        assert!(is_elsewhere(Some("\\\\.\\DISPLAY2"), "\\\\.\\DISPLAY1"));
        assert!(!is_elsewhere(None, "\\\\.\\DISPLAY1"));
    }

    #[test]
    fn a_window_on_another_screen_delays_only_start() {
        assert_eq!(plan(ShellUi::Start, FrontKind::Elsewhere, false, false, true), Dispatch::HandoffThenStart);
        for ui in [ShellUi::Search, ShellUi::QuickSettings, ShellUi::Notifications, ShellUi::QuickLinks] {
            assert_eq!(
                plan(ui, FrontKind::Elsewhere, false, false, true),
                plan(ui, FrontKind::Other, false, false, true)
            );
        }
        assert_eq!(plan(ShellUi::Start, FrontKind::Elsewhere, true, true, true), Dispatch::CloseEscape);
        assert_eq!(plan(ShellUi::Start, FrontKind::Elsewhere, true, false, true), Dispatch::Nothing);
    }

    #[test]
    fn windows_10_and_11_shell_panel_hosts_are_recognised() {
        assert!(is_shell_host_exe(r"C:\Windows\SystemApps\Microsoft.Windows.StartMenuExperienceHost_cw5n1h2txyewy\StartMenuExperienceHost.exe"));
        assert!(is_shell_host_exe(r"C:\Windows\SystemApps\MicrosoftWindows.Client.CBS_cw5n1h2txyewy\SearchHost.exe"));
        assert!(is_shell_host_exe(r"C:\Windows\SystemApps\Microsoft.Windows.Search_cw5n1h2txyewy\SearchApp.exe"));
        assert!(is_shell_host_exe(r"C:\Windows\SystemApps\Microsoft.Windows.Cortana_cw5n1h2txyewy\SearchUI.exe"));
        assert!(is_shell_host_exe(r"C:\Windows\SystemApps\ShellExperienceHost_cw5n1h2txyewy\ShellExperienceHost.exe"));
        assert!(is_shell_host_exe(r"C:\Windows\System32\ShellHost.exe"));
        assert!(!is_shell_host_exe(r"C:\Games\NTE\Game.exe"));
        assert!(!is_shell_host_exe(r"C:\Windows\explorer.exe"));
    }

    #[test]
    fn focus_handoff_window_is_non_topmost_tool_window_and_cleans_up_on_drop() {
        use windows::Win32::UI::WindowsAndMessaging::{GWL_EXSTYLE, GetWindowLongPtrW, WS_EX_TOPMOST};
        let mut handoff = FocusHandoff::default();
        assert!(!handoff.is_hwnd(1234));
        let hwnd = handoff.ensure_window((10, 10)).expect("handoff window");
        assert!(handoff.is_hwnd(hwnd.0 as isize));
        let ex = unsafe { GetWindowLongPtrW(hwnd, GWL_EXSTYLE) } as u32;
        assert_eq!(ex & WS_EX_TOPMOST.0, 0, "must never be topmost (#194, #197)");
        assert_ne!(ex & WS_EX_TOOLWINDOW.0, 0, "must not appear in Alt+Tab or taskbar");
        assert_ne!(ex & WS_EX_LAYERED.0, 0, "must stay invisible");
        // WM_CLOSE hides the helper instead of destroying it prematurely.
        let _ = unsafe { windows::Win32::UI::WindowsAndMessaging::SendMessageW(hwnd, WM_CLOSE, Some(WPARAM(0)), Some(LPARAM(0))) };
        assert!(unsafe { IsWindow(Some(hwnd)) }.as_bool());
        let raw = hwnd;
        drop(handoff);
        assert!(!unsafe { IsWindow(Some(raw)) }.as_bool(), "must destroy window on drop");
    }

    #[test]
    fn desktop_windows_are_recognised_as_shell_surface() {
        assert!(is_desktop_class("Progman"));
        assert!(is_desktop_class("WorkerW"));
        assert!(!is_desktop_class("CabinetWClass"));
        assert!(!is_desktop_class("Chrome_WidgetWin_1"));
    }
}
