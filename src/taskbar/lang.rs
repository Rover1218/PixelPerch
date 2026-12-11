//! The keyboard language on the dock (#21). It shows only when there is
//! more than one to switch between; a click lists them to pick from.

use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::Globalization::{GetLocaleInfoEx, LCIDToLocaleName, LOCALE_SISO639LANGNAME2, LOCALE_SISO3166CTRYNAME, LOCALE_SLOCALIZEDDISPLAYNAME};
use windows::Win32::System::SystemServices::LOCALE_NAME_MAX_LENGTH;
use windows::Win32::UI::Input::KeyboardAndMouse::{GetKeyboardLayout, GetKeyboardLayoutList, HKL};
use windows::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId, PostMessageW, WM_INPUTLANGCHANGEREQUEST};
use windows::core::PCWSTR;

/// What the dock shows: the language over its region, as Windows' taskbar does.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LangLabel {
    /// Three letters, such as "ENG".
    pub lang: String,
    /// Two letters, such as "IN"; empty when Windows gives none.
    pub region: String,
}

/// One installed keyboard layout, as the language menu lists it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Layout {
    pub hkl: isize,
    /// Its language in the user's words, such as "English (India)".
    pub name: String,
}

/// The menu's lines: (layout, name, whether it is the one in use).
pub fn rows(all: &[Layout], current: isize) -> Vec<(isize, String, bool)> {
    all.iter().map(|l| (l.hkl, l.name.clone(), l.hkl == current)).collect()
}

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

/// The layout typed in the window in front (all windows by default).
pub fn current_hkl() -> isize {
    // SAFETY: plain queries.
    unsafe { GetKeyboardLayout(GetWindowThreadProcessId(GetForegroundWindow(), None)).0 as isize }
}

/// The language typed in the window in front.
pub fn current() -> Option<LangLabel> {
    label(&locale_info(current_hkl(), LOCALE_SISO639LANGNAME2)?, &locale_info(current_hkl(), LOCALE_SISO3166CTRYNAME).unwrap_or_default())
}

/// Every installed layout, in Windows' order.
pub fn installed() -> Vec<Layout> {
    let mut all = vec![HKL::default(); layouts()];
    // SAFETY: the buffer is as long as Windows said.
    let n = unsafe { GetKeyboardLayoutList(Some(&mut all)) }.max(0) as usize;
    all.truncate(n);
    all.into_iter()
        .map(|h| h.0 as isize)
        .map(|hkl| Layout { hkl, name: locale_info(hkl, LOCALE_SLOCALIZEDDISPLAYNAME).unwrap_or_else(|| format!("{:04X}", hkl & 0xFFFF)) })
        .collect()
}

/// Asks `window` (the app in front) to type with `hkl`; with Windows' usual
/// setting every app follows.
pub fn switch_to(window: isize, hkl: isize) {
    // SAFETY: posting to a window that may be gone only fails.
    unsafe {
        let _ = PostMessageW(Some(HWND(window as *mut _)), WM_INPUTLANGCHANGEREQUEST, WPARAM(0), LPARAM(hkl));
    }
}

/// Something about a layout's language, from Windows' locale data.
fn locale_info(hkl: isize, what: u32) -> Option<String> {
    let lang_id = (hkl as usize & 0xFFFF) as u32;
    let mut name = [0u16; LOCALE_NAME_MAX_LENGTH as usize];
    // SAFETY: the buffers outlive the calls.
    unsafe {
        if LCIDToLocaleName(lang_id, Some(&mut name), 0) == 0 {
            return None;
        }
        let mut buf = [0u16; 128];
        let n = GetLocaleInfoEx(PCWSTR(name.as_ptr()), what, Some(&mut buf));
        (n > 1).then(|| String::from_utf16_lossy(&buf[..n as usize - 1]))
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
    fn the_menu_lists_every_layout_in_order_and_marks_the_current_one() {
        let all = [Layout { hkl: 1, name: "English (India)".into() }, Layout { hkl: 2, name: "Hindi (India)".into() }];
        assert_eq!(rows(&all, 2), vec![(1, "English (India)".to_string(), false), (2, "Hindi (India)".to_string(), true)]);
        assert!(rows(&[], 2).is_empty());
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
}
