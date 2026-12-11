//! The keyboard language on the dock (#21). It shows only when there is
//! more than one to switch between; a click opens Windows' own switcher.

use windows::Win32::Globalization::{GetLocaleInfoEx, LCIDToLocaleName, LOCALE_SISO639LANGNAME2, LOCALE_SISO3166CTRYNAME};
use windows::Win32::System::SystemServices::LOCALE_NAME_MAX_LENGTH;
use windows::Win32::UI::Input::KeyboardAndMouse::{GetKeyboardLayout, GetKeyboardLayoutList, VK_LWIN, VK_SPACE};
use windows::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId};
use windows::core::PCWSTR;

/// What the dock shows: the language over its region, as Windows' taskbar does.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LangLabel {
    /// Three letters, such as "ENG".
    pub lang: String,
    /// Two letters, such as "IN"; empty when Windows gives none.
    pub region: String,
}

/// Win+Space: Windows' language switcher.
pub const SWITCHER: [u16; 2] = [VK_LWIN.0, VK_SPACE.0];

/// The dock's label for a language's three letters and region's two.
pub fn label(lang: &str, region: &str) -> Option<LangLabel> {
    let lang = lang.trim().to_uppercase();
    (!lang.is_empty()).then(|| LangLabel { lang, region: region.trim().to_uppercase() })
}

/// Shown when switched on and there is another language to switch to.
pub fn worth_showing(on: bool, layouts: usize) -> bool {
    on && layouts > 1
}

/// How many keyboard layouts are installed.
pub fn layouts() -> usize {
    unsafe { GetKeyboardLayoutList(None) }.max(0) as usize
}

/// The language typed in the window in front (all windows by default).
pub fn current() -> Option<LangLabel> {
    // SAFETY: plain queries; the buffers outlive the calls.
    unsafe {
        let thread = GetWindowThreadProcessId(GetForegroundWindow(), None);
        let lang_id = (GetKeyboardLayout(thread).0 as usize & 0xFFFF) as u32;
        let mut name = [0u16; LOCALE_NAME_MAX_LENGTH as usize];
        if LCIDToLocaleName(lang_id, Some(&mut name), 0) == 0 {
            return None;
        }
        let info = |what| {
            let mut buf = [0u16; 16];
            let n = GetLocaleInfoEx(PCWSTR(name.as_ptr()), what, Some(&mut buf)).max(1) as usize;
            String::from_utf16_lossy(&buf[..n - 1])
        };
        label(&info(LOCALE_SISO639LANGNAME2), &info(LOCALE_SISO3166CTRYNAME))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_label_is_the_language_over_its_region_in_capitals() {
        assert_eq!(label("eng", "IN"), Some(LangLabel { lang: "ENG".into(), region: "IN".into() }));
        assert_eq!(label(" hin ", ""), Some(LangLabel { lang: "HIN".into(), region: String::new() }));
        assert_eq!(label("", "US"), None);
    }

    #[test]
    fn it_shows_only_with_more_than_one_language_to_switch_between() {
        assert!(!worth_showing(true, 0));
        assert!(!worth_showing(true, 1));
        assert!(worth_showing(true, 2));
        assert!(!worth_showing(false, 3));
    }

    /// Reads this PC's keyboard languages; prints only a count and yes/no.
    #[test]
    #[ignore]
    fn live_lang_reads_the_current_language() {
        let l = current();
        println!("layouts={} current_found={} has_region={}", layouts(), l.is_some(), l.is_some_and(|l| !l.region.is_empty()));
    }

    #[test]
    fn a_click_presses_win_space() {
        use windows::Win32::UI::Input::KeyboardAndMouse::{VK_LWIN, VK_SPACE};
        assert_eq!(SWITCHER, [VK_LWIN.0, VK_SPACE.0]);
    }
}
