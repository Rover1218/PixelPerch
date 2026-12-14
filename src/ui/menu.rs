//! A right-click menu over something in the open island: Windows' own popup
//! menu (dark or light to match the island, like the tray's), not a drawn
//! copy, so it behaves as every other menu does.

use windows::Win32::Foundation::{HWND, POINT};
use windows::Win32::UI::WindowsAndMessaging::{AppendMenuW, CreatePopupMenu, DestroyMenu, GetCursorPos, MF_STRING, SetForegroundWindow, TPM_LEFTALIGN, TPM_RETURNCMD, TPM_RIGHTBUTTON, TPM_TOPALIGN, TrackPopupMenu};
use windows::core::HSTRING;

/// Shows `labels` at the pointer and returns the one chosen, if any.
/// Blocks until the menu closes; messages still reach the window meanwhile.
pub fn pick(hwnd: HWND, dark: bool, labels: &[String]) -> Option<usize> {
    if labels.is_empty() {
        return None;
    }
    crate::window::tray::theme_menus(dark);
    unsafe {
        let menu = CreatePopupMenu().ok()?;
        for (i, label) in labels.iter().enumerate() {
            let _ = AppendMenuW(menu, MF_STRING, i + 1, &HSTRING::from(label.as_str()));
        }
        let mut pt = POINT::default();
        let _ = GetCursorPos(&mut pt);
        // Needed so the menu closes when clicking elsewhere (documented quirk).
        let _ = SetForegroundWindow(hwnd);
        let cmd = TrackPopupMenu(menu, TPM_RETURNCMD | TPM_RIGHTBUTTON | TPM_LEFTALIGN | TPM_TOPALIGN, pt.x, pt.y, None, hwnd, None);
        let _ = DestroyMenu(menu);
        (cmd.0 > 0).then(|| cmd.0 as usize - 1)
    }
}
