//! Windows' Start menu, on the screen whose dock was clicked.
//!
//! Asked through its hidden taskbar, Explorer opens Start on the main screen
//! only. With several screens the shell's own launcher is asked instead, after
//! it was told which screen. It is undocumented: when Windows doesn't have it
//! as expected, Start opens on the main screen, as before.

use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Gdi::{MONITOR_DEFAULTTONEAREST, MonitorFromWindow};
use windows::Win32::UI::WindowsAndMessaging::{AllowSetForegroundWindow, FindWindowW, GetWindowThreadProcessId};
use windows::core::{PCWSTR, w};

use super::{explorer, winwatch};
use crate::log;

/// Opens Start on the screen of the dock whose window is `dock`. The shell is
/// asked on a thread: it lives in Explorer, which may be busy.
pub fn open(dock: HWND) {
    if !names_a_screen(crate::monitors::enumerate().len(), other_menu_runs()) {
        winwatch::open_start();
        return;
    }
    let screen = unsafe { MonitorFromWindow(dock, MONITOR_DEFAULTTONEAREST) }.0 as isize;
    let_explorer_come_forward();
    crate::net::spawn("start menu", move || {
        if let Err(e) = launcher::show_on(screen) {
            log::debug(&format!("taskbar: Start opens on the main screen: {e}"));
            winwatch::open_start();
        }
    });
}

/// Whether the shell is told the screen. With one screen there is nothing to
/// say, and another Start menu only hears of Windows' usual way.
fn names_a_screen(screens: usize, other_menu: bool) -> bool {
    screens > 1 && !other_menu
}

/// Open-Shell, or StartAllBack and its like, in the place of Windows' Start.
fn other_menu_runs() -> bool {
    let there = |class: PCWSTR| unsafe { FindWindowW(class, None) }.is_ok_and(|h| !h.is_invalid());
    there(w!("OpenShell.COwnerWindow")) || there(w!("DV2ControlHost"))
}

/// The click was ours, so only we may let Explorer bring Start to the front.
/// Without that, Start could open without the keyboard.
fn let_explorer_come_forward() {
    let Some(tray) = explorer::explorer_main_tray() else { return };
    let mut pid = 0u32;
    unsafe {
        GetWindowThreadProcessId(tray, Some(&mut pid));
        if let Err(e) = AllowSetForegroundWindow(pid) {
            log::debug(&format!("taskbar: Explorer may not come forward: {e}"));
        }
    }
}

#[allow(non_snake_case)]
mod launcher {
    use core::ffi::c_void;

    use windows::Win32::Foundation::E_NOINTERFACE;
    use windows::Win32::System::Com::{CLSCTX_LOCAL_SERVER, CoCreateInstance, IServiceProvider};
    use windows::core::{GUID, HRESULT, IUnknown, Interface, Result, interface};

    const CLSID_IMMERSIVE_SHELL: GUID = GUID::from_u128(0xc2f03a33_21f5_47fa_b4bb_156362a2f239);
    const SID_MONITORS: GUID = GUID::from_u128(0x47094e3a_0cf2_430f_806f_cf9e4f0f12dd);
    const SID_LAUNCHER: GUID = GUID::from_u128(0x6f86e01c_c649_4d61_be23_f1322ddeca9d);
    /// "The Start button was pressed."
    const START_BUTTON: i32 = 11;
    /// Start still opens when it can't come to the front.
    const EVEN_BEHIND: i32 = 4;

    /// Opens Start on `screen` (a raw `HMONITOR`).
    pub fn show_on(screen: isize) -> Result<()> {
        unsafe {
            let shell: IServiceProvider = CoCreateInstance(&CLSID_IMMERSIVE_SHELL, None, CLSCTX_LOCAL_SERVER)?;
            let monitors: IMonitors = shell.QueryService(&SID_MONITORS)?;
            let mut raw: *mut c_void = core::ptr::null_mut();
            monitors.GetFromHandle(screen, &mut raw).ok()?;
            if raw.is_null() {
                return Err(E_NOINTERFACE.into());
            }
            let monitor = IUnknown::from_raw(raw);
            let launcher: ILauncher = shell.QueryService(&SID_LAUNCHER)?;
            launcher.ConnectToMonitor(monitor.as_raw()).ok()?;
            launcher.ShowStartView(START_BUTTON, EVEN_BEHIND).ok()
        }
    }

    /// Undocumented; only `GetFromHandle` is called. The earlier slots keep
    /// the vtable layout and are never used.
    #[interface("4d4c1e64-e410-4faa-bafa-59ca069bfec2")]
    unsafe trait IMonitors: IUnknown {
        fn GetCount(&self) -> HRESULT;
        fn GetConnectedCount(&self) -> HRESULT;
        fn GetAt(&self) -> HRESULT;
        fn GetFromHandle(&self, screen: isize, monitor: *mut *mut c_void) -> HRESULT;
    }

    /// Undocumented, the same since Windows 10 1607. The slots between the two
    /// that are called keep the vtable layout.
    #[interface("d8d60399-a0f1-f987-5551-321fd1b49864")]
    unsafe trait ILauncher: IUnknown {
        fn ShowStartView(&self, method: i32, flags: i32) -> HRESULT;
        fn Dismiss(&self) -> HRESULT;
        fn DismissToDesktop(&self) -> HRESULT;
        fn DismissAtOnce(&self) -> HRESULT;
        fn IsVisible(&self) -> HRESULT;
        fn OnStartButtonPressed(&self) -> HRESULT;
        fn SetForeground(&self) -> HRESULT;
        fn ConnectToMonitor(&self, monitor: *mut c_void) -> HRESULT;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_shell_is_told_the_screen_only_when_there_are_several() {
        assert!(names_a_screen(2, false));
        assert!(!names_a_screen(1, false), "one screen keeps the usual way");
        assert!(!names_a_screen(2, true), "Open-Shell hears only of the usual way");
    }
}
