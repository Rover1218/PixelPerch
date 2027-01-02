//! The keyboard language on the dock (#21). It shows only when there is
//! more than one to switch between; a click lists them to pick from.

use std::collections::HashSet;

use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::Globalization::{GetLocaleInfoEx, LCIDToLocaleName, LOCALE_SISO639LANGNAME2, LOCALE_SISO3166CTRYNAME, LOCALE_SLOCALIZEDDISPLAYNAME};
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance};
use windows::Win32::System::Registry::{HKEY, HKEY_LOCAL_MACHINE, KEY_READ, RRF_RT_REG_SZ, RegCloseKey, RegEnumKeyExW, RegGetValueW, RegOpenKeyExW};
use windows::Win32::System::SystemServices::LOCALE_NAME_MAX_LENGTH;
use windows::Win32::UI::TextServices::{
    CLSID_TF_InputProcessorProfiles, ITfInputProcessorProfileMgr, TF_IPPMF_DONTCARECURRENTINPUTLANGUAGE, TF_IPPMF_FORSESSION, TF_PROFILETYPE_KEYBOARDLAYOUT,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{GetKeyboardLayout, GetKeyboardLayoutList, HKL};
use windows::Win32::UI::Input::Ime::ImmGetDefaultIMEWnd;
use windows::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId, PostMessageW, SMTO_ABORTIFHUNG, SendMessageTimeoutW, WM_IME_CONTROL, WM_INPUTLANGCHANGEREQUEST};
use windows::Win32::UI::Shell::SHLoadIndirectString;
use windows::core::{GUID, HSTRING, PCWSTR, PWSTR, Result};

use crate::log;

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

/// Shown when switched on and there is another layout to switch to.
pub fn worth_showing(on: bool, layouts: usize) -> bool {
    on && layouts > 1
}

/// How many keyboard layouts are installed.
pub fn layouts() -> usize {
    installed_hkls().len()
}

/// Windows can repeat a handle (#237). Its low word alone identifies only the language.
fn dedupe_hkls(mut hkls: Vec<isize>) -> Vec<isize> {
    let mut seen = HashSet::new();
    hkls.retain(|hkl| seen.insert(*hkl));
    hkls
}

fn installed_hkls() -> Vec<isize> {
    // SAFETY: size the buffer for the full list, including repeats.
    let count = unsafe { GetKeyboardLayoutList(None) }.max(0) as usize;
    let mut all = vec![HKL::default(); count];
    let n = unsafe { GetKeyboardLayoutList(Some(&mut all)) }.max(0) as usize;
    all.truncate(n);
    dedupe_hkls(all.into_iter().map(|h| h.0 as isize).collect())
}

/// The layout typed in the window in front (all windows by default).
pub fn current_hkl() -> isize {
    // SAFETY: plain queries.
    unsafe { GetKeyboardLayout(GetWindowThreadProcessId(GetForegroundWindow(), None)).0 as isize }
}

/// The language typed in the window in front.
pub fn current() -> Option<LangLabel> {
    let hkl = current_hkl();
    let own = |h| locale_info(h, LOCALE_SISO3166CTRYNAME);
    let region = keyboard_tag(hkl, &installed_hkls(), own, keyboard_region, keyboard_name).or_else(|| own(hkl)).unwrap_or_default();
    label(&locale_info(hkl, LOCALE_SISO639LANGNAME2)?, &region)
}

/// What stands under the language when several layouts share it (Turkish and
/// US keyboards both under English, say), where its own region would be the
/// same for each: the first that no other layout of the language shows, of the
/// keyboard's region, the language's own and the start of the keyboard's name.
/// `None` when nothing shares it: its own region stays.
fn keyboard_tag(
    hkl: isize,
    all: &[isize],
    own: impl Fn(isize) -> Option<String>,
    region: impl Fn(isize) -> Option<String>,
    name: impl Fn(isize) -> Option<String>,
) -> Option<String> {
    let shared = |h: isize| all.iter().any(|&o| o != h && lang_id(o) == lang_id(h));
    if !shared(hkl) {
        return None;
    }
    // English is one language, whatever its country: the low ten bits.
    let (mut sharing, alone): (Vec<isize>, Vec<isize>) =
        all.iter().copied().filter(|&o| (lang_id(o) ^ lang_id(hkl)) & 0x3FF == 0).partition(|&o| shared(o));
    let mut taken: Vec<String> = alone.into_iter().filter_map(&own).collect();
    // Always in the same order, so that a label doesn't move to another layout.
    sharing.sort_unstable_by_key(|&h| h as u32);
    for h in sharing {
        let start = || name(h).map(|n| n.chars().filter(|c| c.is_alphanumeric()).take(3).collect::<String>().to_uppercase()).filter(|t| !t.is_empty());
        let free = |t: &String| !taken.contains(t);
        let tag = region(h).filter(free).or_else(|| own(h).filter(free)).or_else(|| start().filter(free));
        // With everything taken, a number tells it apart: GB2.
        let tag = tag.or_else(|| {
            let t = region(h).or_else(|| own(h)).or_else(start)?;
            (2..).map(|n: u32| format!("{t}{n}")).find(free)
        });
        if h == hkl {
            return tag;
        }
        taken.extend(tag);
    }
    None
}

/// The region of the keyboard itself, such as "TR", whatever language it types.
fn keyboard_region(hkl: isize) -> Option<String> {
    let key = match klid_of(hkl) {
        Klid::Key(k) => k,
        Klid::LayoutId(id) => key_with_layout_id(id)?,
    };
    locale_info(isize::from_str_radix(&key, 16).ok()?, LOCALE_SISO3166CTRYNAME)
}

/// What the input method in front types now (#274): its own letters or
/// English, as Windows' taskbar shows it. `None` for a layout without one,
/// or when the app in front can't be asked.
pub fn ime_mode() -> Option<&'static str> {
    const IMC_GETCONVERSIONMODE: usize = 1;
    const IMC_GETOPENSTATUS: usize = 5;
    let lang = lang_id(current_hkl());
    if !types_with_ime(lang) {
        return None;
    }
    // SAFETY: plain queries; a window that is gone or hangs only fails.
    let ime = unsafe { ImmGetDefaultIMEWnd(GetForegroundWindow()) };
    if ime.is_invalid() {
        return None;
    }
    let ask = |what: usize| {
        let mut got = 0usize;
        let sent = unsafe { SendMessageTimeoutW(ime, WM_IME_CONTROL, WPARAM(what), LPARAM(0), SMTO_ABORTIFHUNG, IME_WAIT_MS, Some(&mut got)) };
        (sent.0 != 0).then_some(got)
    };
    Some(mode_text(lang, ask(IMC_GETOPENSTATUS)? != 0, ask(IMC_GETCONVERSIONMODE)? as u32))
}

/// The longest the dock waits for the app in front to answer.
const IME_WAIT_MS: u32 = 30;
const CHINESE: u16 = 0x04;
const JAPANESE: u16 = 0x11;
const KOREAN: u16 = 0x12;

/// Whether the language's keyboards type through an input method.
pub fn types_with_ime(lang: u16) -> bool {
    matches!(lang & 0x3FF, CHINESE | JAPANESE | KOREAN)
}

fn mode_text(lang: u16, open: bool, conversion: u32) -> &'static str {
    const NATIVE: u32 = 1;
    const KATAKANA: u32 = 2;
    let native = open && conversion & NATIVE != 0;
    match (lang & 0x3FF, native) {
        (CHINESE, true) => "中",
        (CHINESE, false) => "英",
        (JAPANESE, true) if conversion & KATAKANA != 0 => "カ",
        (JAPANESE, true) => "あ",
        (KOREAN, true) => "가",
        _ => "A",
    }
}

/// The mode large, the language under it; either one alone stands alone.
pub fn with_mode(label: Option<LangLabel>, mode: Option<&str>) -> Option<LangLabel> {
    match mode {
        Some(m) => Some(LangLabel { lang: m.into(), region: label.map(|l| l.lang).unwrap_or_default() }),
        None => label,
    }
}

/// Every installed layout, in Windows' order.
pub fn installed() -> Vec<Layout> {
    let rows = installed_hkls()
        .into_iter()
        .map(|hkl| (hkl, locale_info(hkl, LOCALE_SLOCALIZEDDISPLAYNAME).unwrap_or_else(|| format!("{:04X}", hkl & 0xFFFF))))
        .collect();
    distinct(rows, keyboard_name)
}

/// The layouts with their names; layouts sharing a language name also say
/// their keyboard (`keyboard`), as Windows' own switcher does (#60). It comes
/// first: at the end of a long language name the menu would cut it off.
fn distinct(mut rows: Vec<(isize, String)>, keyboard: impl Fn(isize) -> Option<String>) -> Vec<Layout> {
    let mut seen = HashSet::new();
    rows.retain(|(hkl, _)| seen.insert(*hkl));

    let shared = shared_names(&rows);
    for ((hkl, name), shared) in rows.iter_mut().zip(shared) {
        if shared && let Some(k) = keyboard(*hkl) {
            *name = format!("{k} \u{b7} {name}");
        }
    }

    // Keyboard names can be missing or the same for different layouts.
    let collisions = shared_names(&rows);
    rows.into_iter()
        .zip(collisions)
        .map(|((hkl, name), collides)| {
            let name = if collides {
                format!("{name} \u{b7} {:04X}", (hkl as usize >> 16) & 0xFFFF)
            } else {
                name
            };
            Layout { hkl, name }
        })
        .collect()
}

/// Check all names before changing any of them.
fn shared_names(rows: &[(isize, String)]) -> Vec<bool> {
    rows.iter().map(|(hkl, name)| rows.iter().any(|(other, n)| other != hkl && n == name)).collect()
}

/// Where a layout's keyboard is described, under Windows' keyboard layouts.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Klid {
    /// Its key's name, such as "0000040C".
    Key(String),
    /// A variant (Dvorak and such): the key whose "Layout Id" is this.
    LayoutId(u16),
}

/// Where layout `hkl`'s keyboard is described: its high word names it.
fn klid_of(hkl: isize) -> Klid {
    let hkl = hkl as usize & 0xFFFF_FFFF;
    let high = (hkl >> 16) as u16;
    match high & 0xF000 {
        0xF000 => Klid::LayoutId(high & 0x0FFF),
        // An input method is named by the whole handle.
        0xE000 => Klid::Key(format!("{hkl:08X}")),
        _ => Klid::Key(format!("{high:08X}")),
    }
}

const LAYOUTS_KEY: &str = "SYSTEM\\CurrentControlSet\\Control\\Keyboard Layouts";

/// A text value under the local machine's registry.
fn reg_text(path: &str, value: &str) -> Option<String> {
    let mut buf = [0u16; 260];
    let mut len = (buf.len() * 2) as u32;
    // SAFETY: the buffer outlives the call, and `len` is its size in bytes.
    unsafe { RegGetValueW(HKEY_LOCAL_MACHINE, &HSTRING::from(path), &HSTRING::from(value), RRF_RT_REG_SZ, None, Some(buf.as_mut_ptr().cast()), Some(&mut len)) }
        .ok()
        .ok()?;
    let n = (len as usize / 2).saturating_sub(1);
    Some(String::from_utf16_lossy(&buf[..n])).filter(|s| !s.is_empty())
}

/// The key under Windows' keyboard layouts whose "Layout Id" is `id`.
fn key_with_layout_id(id: u16) -> Option<String> {
    let mut key = HKEY::default();
    // SAFETY: the key is closed below; the name buffer outlives each call.
    unsafe {
        RegOpenKeyExW(HKEY_LOCAL_MACHINE, &HSTRING::from(LAYOUTS_KEY), None, KEY_READ, &mut key).ok().ok()?;
        let mut found = None;
        for i in 0.. {
            let mut name = [0u16; 64];
            let mut len = name.len() as u32;
            if RegEnumKeyExW(key, i, Some(PWSTR(name.as_mut_ptr())), &mut len, None, None, None, None).is_err() {
                break;
            }
            let sub = String::from_utf16_lossy(&name[..len as usize]);
            if reg_text(&format!("{LAYOUTS_KEY}\\{sub}"), "Layout Id").and_then(|v| u16::from_str_radix(v.trim(), 16).ok()) == Some(id) {
                found = Some(sub);
                break;
            }
        }
        let _ = RegCloseKey(key);
        found
    }
}

/// A "@file,-id" text in the user's language.
fn indirect(text: &str) -> Option<String> {
    let mut buf = [0u16; 260];
    // SAFETY: the buffer outlives the call.
    unsafe { SHLoadIndirectString(&HSTRING::from(text), &mut buf, None) }.ok()?;
    let n = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    Some(String::from_utf16_lossy(&buf[..n])).filter(|s| !s.is_empty())
}

/// The keyboard of layout `hkl` in the user's words, such as "French".
fn keyboard_name(hkl: isize) -> Option<String> {
    let key = match klid_of(hkl) {
        Klid::Key(k) => k,
        Klid::LayoutId(id) => key_with_layout_id(id)?,
    };
    let path = format!("{LAYOUTS_KEY}\\{key}");
    reg_text(&path, "Layout Display Name").and_then(|t| indirect(&t)).or_else(|| reg_text(&path, "Layout Text"))
}

/// Types with `hkl` from now on, in every app as Windows' own language
/// switcher does (#37). Only asking `window`, the app in front, did nothing
/// once our menu had taken the focus: Windows ignores the request from an
/// app in the background. It is asked too, for the setting that gives each
/// app its own language.
pub fn switch_to(window: isize, hkl: isize) {
    if let Err(e) = switch_session(hkl) {
        log::debug(&format!("lang: session switch failed: {e}"));
    }
    // SAFETY: posting to a window that may be gone only fails.
    unsafe {
        let _ = PostMessageW(Some(HWND(window as *mut _)), WM_INPUTLANGCHANGEREQUEST, WPARAM(0), LPARAM(hkl));
    }
}

/// The language of layout `hkl`: its low word.
fn lang_id(hkl: isize) -> u16 {
    (hkl & 0xFFFF) as u16
}

/// Switches the whole session to `hkl` through the text services.
fn switch_session(hkl: isize) -> Result<()> {
    let none = GUID::zeroed();
    // SAFETY: COM is set up on this (the UI) thread; the GUIDs outlive the call.
    unsafe {
        let mgr: ITfInputProcessorProfileMgr = CoCreateInstance(&CLSID_TF_InputProcessorProfiles, None, CLSCTX_INPROC_SERVER)?;
        mgr.ActivateProfile(TF_PROFILETYPE_KEYBOARDLAYOUT, lang_id(hkl), &none, &none, HKL(hkl as *mut _), TF_IPPMF_FORSESSION | TF_IPPMF_DONTCARECURRENTINPUTLANGUAGE)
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

    const US: isize = 0x0409_0409;
    const DVORAK: isize = 0xF002_0409u32 as i32 as isize;

    /// Live check (run with --ignored): every installed layout's keyboard
    /// is named. Prints counts only.
    #[test]
    #[ignore]
    fn live_lang_names_every_keyboard() {
        let all = installed_hkls();
        let n = all.len();
        let named = all.iter().filter(|&&hkl| keyboard_name(hkl).is_some()).count();
        // The US keyboard and a Dvorak variant are on every Windows.
        let us = keyboard_name(US).is_some();
        let dvorak = keyboard_name(DVORAK).is_some();
        println!("layouts {n} named {named} us {us} dvorak {dvorak}");
        assert!(us && dvorak);
    }

    #[test]
    fn a_layouts_registry_id_comes_from_its_high_word() {
        assert_eq!(klid_of(0x0409_0409), Klid::Key("00000409".into()), "US");
        assert_eq!(klid_of(0x040C_0409), Klid::Key("0000040C".into()), "English typed on the French keyboard");
        assert_eq!(klid_of(0xF002_0409u32 as i32 as isize), Klid::LayoutId(0x0002), "a variant, such as Dvorak");
        assert_eq!(klid_of(0xE001_0804u32 as i32 as isize), Klid::Key("E0010804".into()), "an input method");
    }

    #[test]
    fn each_layout_is_kept_once_in_the_order_it_first_appears() {
        assert_eq!(dedupe_hkls(vec![US, US]), [US]);
        assert_eq!(dedupe_hkls(vec![DVORAK, US, DVORAK, US]), [DVORAK, US]);
        let rows = vec![(US, "English".into()), (2, "Arabic".into()), (US, "English".into()), (2, "Other".into())];
        let all = distinct(rows, |_| panic!("one layout per language"));
        assert_eq!(all, [Layout { hkl: US, name: "English".into() }, Layout { hkl: 2, name: "Arabic".into() }]);
    }

    #[test]
    fn us_and_dvorak_keep_their_keyboard_names_even_with_the_same_language_id() {
        let rows = vec![(US, "English".into()), (DVORAK, "English".into())];
        let all = distinct(rows, |hkl| Some(if hkl == US { "US" } else { "Dvorak" }.into()));
        assert_eq!(all, [
            Layout { hkl: US, name: "US · English".into() },
            Layout { hkl: DVORAK, name: "Dvorak · English".into() },
        ]);
    }

    #[test]
    fn layouts_sharing_a_language_are_told_apart_by_their_keyboard() {
        // #60: two English (United States) and two Arabic (Tunisia) layouts.
        let rows = vec![(1, "English (United States)".to_string()), (2, "Arabic (Tunisia)".into()), (3, "English (United States)".into()), (4, "Arabic (Tunisia)".into())];
        let keyboard = |h: isize| Some(["US", "Arabic (101)", "French", "French"][h as usize - 1].to_string());
        let names: Vec<String> = distinct(rows, keyboard).into_iter().map(|l| l.name).collect();
        assert_eq!(names, ["US · English (United States)", "Arabic (101) · Arabic (Tunisia)", "French · English (United States)", "French · Arabic (Tunisia)"]);
    }

    #[test]
    fn one_layout_per_language_needs_no_keyboard_lookup() {
        let one = distinct(vec![(1, "English (United States)".to_string()), (2, "Arabic (Tunisia)".into())], |_| panic!("not needed"));
        assert_eq!(one.iter().map(|l| l.name.as_str()).collect::<Vec<_>>(), ["English (United States)", "Arabic (Tunisia)"]);
    }

    #[test]
    fn missing_keyboard_names_are_told_apart_by_the_high_word() {
        let rows = vec![(DVORAK, "English".into()), (US, "English".into())];
        let all = distinct(rows, |_| None);
        assert_eq!(all[0].name, "English · F002");
        assert_eq!(all[1].name, "English · 0409");
    }

    #[test]
    fn only_names_that_still_match_get_the_high_word() {
        let rows = vec![(US, "English".into()), (0x040C_0409, "English".into()), (DVORAK, "English".into())];
        let all = distinct(rows, |hkl| Some(if hkl == 0x040C_0409 { "French" } else { "Standard" }.into()));
        assert_eq!(all[0].name, "Standard · English · 0409");
        assert_eq!(all[1].name, "French · English");
        assert_eq!(all[2].name, "Standard · English · F002");
    }

    #[test]
    fn the_mode_of_an_input_method_is_one_sign() {
        assert_eq!([mode_text(0x0804, true, 1025), mode_text(0x0804, true, 1024), mode_text(0x0404, false, 1)], ["中", "英", "英"]);
        assert_eq!([mode_text(0x0411, true, 9), mode_text(0x0411, true, 11), mode_text(0x0411, false, 9)], ["あ", "カ", "A"]);
        assert_eq!([mode_text(0x0412, true, 1), mode_text(0x0412, true, 0)], ["가", "A"]);
        assert!(types_with_ime(0x0804) && !types_with_ime(0x0409));
    }

    #[test]
    fn the_mode_stands_over_the_language_or_alone() {
        let zho = label("zho", "cn");
        assert_eq!(with_mode(zho.clone(), Some("中")), Some(LangLabel { lang: "中".into(), region: "ZHO".into() }));
        assert_eq!(with_mode(None, Some("英")), Some(LangLabel { lang: "英".into(), region: String::new() }));
        assert_eq!(with_mode(zho.clone(), None), zho);
        assert_eq!(with_mode(None, None), None);
    }

    #[test]
    fn keyboards_sharing_a_language_show_their_own_region() {
        // Turkish, US and Italian keyboards, all under English (United Kingdom).
        let (tr, us, it) = (0x041F_0809, 0x0409_0809, 0x0410_0809);
        let all = [tr, us, it];
        let region = |h: isize| Some(match h >> 16 { 0x041F => "TR", 0x0409 => "US", _ => "IT" }.to_string());
        let own = |_: isize| Some("GB".to_string());
        let tag = |h| keyboard_tag(h, &all, own, region, |_| panic!("the regions differ"));
        assert_eq!([tag(tr), tag(us), tag(it)].map(Option::unwrap), ["TR", "US", "IT"]);
        // Alone in its language, a layout keeps the language's own region.
        assert_eq!(keyboard_tag(US, &[US, tr], own, region, |_| None), None);
    }

    #[test]
    fn keyboards_of_one_region_show_the_start_of_their_names() {
        let name = |h: isize| Some(if h == US { "US" } else { "United States-Dvorak" }.to_string());
        let us = |_: isize| Some("US".to_string());
        let tag = |h| keyboard_tag(h, &[US, DVORAK], us, us, name);
        assert_eq!([tag(US), tag(DVORAK)].map(Option::unwrap), ["US", "UNI"]);
        assert_eq!(keyboard_tag(US, &[US, DVORAK], us, us, |_| None), Some("US".into()));
    }

    #[test]
    fn a_keyboard_is_told_apart_from_the_same_one_under_another_english() {
        // US under English (United States); US, Turkish and Dvorak under
        // English (United Kingdom).
        let (gb_us, gb_tr, gb_dvorak) = (0x0409_0809, 0x041F_0809, 0xF002_0809u32 as i32 as isize);
        let own = |h: isize| Some(if h == US { "US" } else { "GB" }.to_string());
        let region = |h: isize| Some(if h == gb_tr { "TR" } else { "US" }.to_string());
        let name = |h: isize| Some(if h == gb_dvorak { "United States-Dvorak" } else { "US" }.to_string());
        for all in [[US, gb_us, gb_tr, gb_dvorak], [gb_dvorak, gb_tr, gb_us, US]] {
            let tag = |h| keyboard_tag(h, &all, own, region, name);
            assert_eq!(tag(US), None, "alone in its language it keeps US");
            assert_eq!([tag(gb_us), tag(gb_tr), tag(gb_dvorak)].map(Option::unwrap), ["GB", "TR", "UNI"]);
        }
    }

    #[test]
    fn no_two_keyboards_of_a_language_show_the_same() {
        // US and UK keyboards, each under both kinds of English.
        let all = [US, 0x0409_0809, 0x0809_0409, 0x0809_0809];
        let country = |id: isize| Some(if id == 0x0409 { "US" } else { "GB" }.to_string());
        let tags = |name: &dyn Fn(isize) -> Option<String>| all.map(|h| keyboard_tag(h, &all, |h| country(h & 0xFFFF), |h| country(h >> 16), name).unwrap());
        assert_eq!(tags(&|_| Some("United Kingdom".into())), ["US", "GB", "UNI", "GB2"]);
        assert_eq!(tags(&|_| Some("\u{b7}".into())), ["US", "GB", "GB2", "GB3"], "a name without letters is none");
        let many: Vec<isize> = (0..12).map(|n| (n << 16) | 0x0409).collect();
        let us = |_: isize| Some("US".to_string());
        let shown: HashSet<String> = many.iter().map(|&h| keyboard_tag(h, &many, us, us, us).unwrap()).collect();
        assert_eq!(shown.len(), many.len(), "however many there are");
    }

    #[test]
    fn a_layouts_language_is_its_low_word() {
        // English (India) typed with the US keyboard.
        assert_eq!(lang_id(0x0409_4009), 0x4009);
        assert_eq!(lang_id(0x0409_0409), 0x0409);
    }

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
    fn it_shows_only_with_more_than_one_layout_to_switch_between() {
        assert!(!worth_showing(true, 0));
        assert!(!worth_showing(true, 1));
        assert!(!worth_showing(true, dedupe_hkls(vec![US, US]).len()));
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
