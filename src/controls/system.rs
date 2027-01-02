//! Smaller Windows switches and shortcuts for the Quick Controls tiles:
//! opening Windows' own pages and flyouts, live captions, nearby sharing,
//! energy saver and the battery.

use std::ffi::c_void;
use std::sync::Once;
use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};

use windows::Win32::Foundation::{HANDLE, HWND, LPARAM, WPARAM};
use windows::Win32::System::Power::{
    DEVICE_NOTIFY_SUBSCRIBE_PARAMETERS, GetSystemPowerStatus, POWERBROADCAST_SETTING, PowerSettingRegisterNotification, SYSTEM_POWER_STATUS,
};
use windows::Win32::System::SystemInformation::GetSystemDirectoryW;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    INPUT, INPUT_0, INPUT_KEYBOARD, KEYBD_EVENT_FLAGS, KEYBDINPUT, KEYEVENTF_KEYUP, SendInput, VIRTUAL_KEY,
};
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::{
    ASFW_ANY, AllowSetForegroundWindow, DEVICE_NOTIFY_CALLBACK, EnumWindows, GetWindowThreadProcessId, IsWindowVisible, PBT_POWERSETTINGCHANGE, PostMessageW, SW_SHOWNORMAL, WM_CLOSE,
};
use windows::core::{BOOL, GUID, HSTRING, w};

use crate::i18n::trf;
use crate::taskmgr::sys::ProcReader;

pub const VK_LWIN: u16 = 0x5B;
pub const KEYS_CAST: &[u16] = &[VK_LWIN, b'K' as u16];
pub const KEYS_PROJECT: &[u16] = &[VK_LWIN, b'P' as u16];
const LIVE_CAPTIONS_EXE: &str = "LiveCaptions.exe";
const CDP_KEY: windows::core::PCWSTR = w!(r"Software\Microsoft\Windows\CurrentVersion\CDP");
const CDP_SETTINGS_KEY: windows::core::PCWSTR = w!(r"Software\Microsoft\Windows\CurrentVersion\CDP\SettingsPage");
const NEAR_SHARE: windows::core::PCWSTR = w!("NearShareChannelUserAuthzPolicy");
const ROME_SDK: windows::core::PCWSTR = w!("RomeSdkChannelUserAuthzPolicy");
const CDP_SESSION: windows::core::PCWSTR = w!("CdpSessionUserAuthzPolicy");
/// Nearby sharing with "My devices only", Windows' default when never set.
const NEAR_SHARE_MY_DEVICES: u32 = 1;
/// Valid non-zero audience policies: 1 My devices, 2 Everyone nearby, 3 Family.
const NEAR_SHARE_MAX: u32 = 3;
/// The notification state Windows' Nearby sharing handler publishes (seen in
/// SettingsHandlers_SharedExperiences_Rome.dll) so Quick Settings and CDP stay in sync.
const WNF_NEAR_SHARE_CHANGE: u64 = 0x4196_0A2E_A3BC_5035;
const NO_BATTERY: u8 = 128;
const UNKNOWN_PERCENT: u8 = 255;

/// Result of injecting a synthetic keyboard chord via `SendInput`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct InputResult {
    pub requested: u32,
    pub inserted: u32,
}

impl InputResult {
    pub fn all_sent(self) -> bool {
        self.inserted == self.requested
    }
}

/// Presses `keys` together: down in order, up in reverse.
pub fn key_sequence(keys: &[u16]) -> Vec<(u16, bool)> {
    keys.iter().map(|k| (*k, false)).chain(keys.iter().rev().map(|k| (*k, true))).collect()
}

pub fn send_keys_checked(keys: &[u16]) -> InputResult {
    let inputs: Vec<INPUT> = key_sequence(keys)
        .into_iter()
        .map(|(vk, up)| INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT { wVk: VIRTUAL_KEY(vk), dwFlags: if up { KEYEVENTF_KEYUP } else { KEYBD_EVENT_FLAGS(0) }, ..Default::default() },
            },
        })
        .collect();
    let requested = inputs.len() as u32;
    let inserted = unsafe { SendInput(&inputs, size_of::<INPUT>() as i32) };
    if inserted != requested {
        crate::log::debug(&format!("input: SendInput inserted {inserted} of {requested}"));
    }
    InputResult { requested, inserted }
}

pub fn send_keys(keys: &[u16]) {
    let _ = send_keys_checked(keys);
}

/// Opens a Windows page or flyout (`ms-settings:…`, `ms-availablenetworks:`).
pub fn open(target: &str) {
    unsafe {
        // Another program shows the page: it may come to the front for this
        // click, or it would open behind the window in use.
        let _ = AllowSetForegroundWindow(ASFW_ANY);
        ShellExecuteW(None, w!("open"), &HSTRING::from(target), None, None, SW_SHOWNORMAL);
    }
}

/// (percent, charging) from GetSystemPowerStatus fields; None without a battery.
pub fn battery_from(flag: u8, percent: u8, ac_line: u8) -> Option<(u8, bool)> {
    if flag & NO_BATTERY != 0 || percent == UNKNOWN_PERCENT {
        return None;
    }
    Some((percent.min(100), ac_line == 1))
}

/// Whether this PC has a battery. Once there was one, it isn't asked again.
pub fn has_battery() -> bool {
    static HAS: AtomicBool = AtomicBool::new(false);
    HAS.load(Ordering::Relaxed) || {
        let has = battery().is_some();
        HAS.store(has, Ordering::Relaxed);
        has
    }
}

pub fn battery() -> Option<(u8, bool)> {
    let mut s = SYSTEM_POWER_STATUS::default();
    unsafe { GetSystemPowerStatus(&mut s) }.ok()?;
    battery_from(s.BatteryFlag, s.BatteryLifePercent, s.ACLineStatus)
}

/// GUID_ENERGY_SAVER_STATUS: 0 off, 1 standard, 2 high savings.
const GUID_ENERGY_SAVER_STATUS: GUID = GUID::from_u128(0x550e8400_e29b_41d4_a716_446655440000);
/// The notification state Windows' own Energy saver switch publishes
/// (seen in SettingsHandlers_OneCore_BatterySaver.dll): 1 on, 2 off.
const WNF_ENERGY_SAVER_OVERRIDE: u64 = 0x41C6_013D_A3BC_3075;
/// The latest status Windows sent, -1 before the first.
static SAVER_STATUS: AtomicI32 = AtomicI32::new(-1);

pub fn saver_override(on: bool) -> u32 {
    if on { 1 } else { 2 }
}

pub fn saver_on(status: i32) -> Option<bool> {
    (status >= 0).then_some(status > 0)
}

unsafe extern "system" fn on_saver_status(_ctx: *const c_void, kind: u32, setting: *const c_void) -> u32 {
    if kind == PBT_POWERSETTINGCHANGE && !setting.is_null() {
        let s = unsafe { &*setting.cast::<POWERBROADCAST_SETTING>() };
        if s.PowerSetting == GUID_ENERGY_SAVER_STATUS && s.DataLength >= 4 {
            let v = unsafe { std::ptr::read_unaligned(s.Data.as_ptr().cast::<i32>()) };
            SAVER_STATUS.store(v, Ordering::Relaxed);
        }
    }
    0
}

/// Subscribes once, for the life of the app; Windows calls back straight
/// away with the current status and again on every change.
fn watch_saver_status() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        let params = Box::leak(Box::new(DEVICE_NOTIFY_SUBSCRIBE_PARAMETERS { Callback: Some(on_saver_status), Context: std::ptr::null_mut() }));
        let mut handle = std::ptr::null_mut();
        let recipient = HANDLE(std::ptr::from_mut(params).cast());
        let r = unsafe { PowerSettingRegisterNotification(&GUID_ENERGY_SAVER_STATUS, DEVICE_NOTIFY_CALLBACK, recipient, &mut handle) };
        if r.0 != 0 {
            crate::log::debug(&format!("energy saver status subscription failed: {}", r.0));
        }
    });
}

/// Energy saver's live status (WinRT's PowerManager can report a stale one).
pub fn energy_saver() -> Option<bool> {
    watch_saver_status();
    saver_on(SAVER_STATUS.load(Ordering::Relaxed))
}

#[link(name = "ntdll", kind = "raw-dylib")]
unsafe extern "system" {
    fn NtUpdateWnfStateData(name: *const u64, buffer: *const c_void, length: u32, type_id: *const c_void, scope: *const c_void, stamp: u32, check: u32) -> i32;
}

/// Publishes a Windows notification state (WNF), as Windows' own switches do.
pub fn publish_wnf(name: u64, data: &[u8]) -> Result<(), String> {
    let len = u32::try_from(data.len()).map_err(|_| "notification too large".to_string())?;
    let buf = if data.is_empty() { std::ptr::null() } else { data.as_ptr().cast() };
    let status = unsafe { NtUpdateWnfStateData(&name, buf, len, std::ptr::null(), std::ptr::null(), 0, 0) };
    if status < 0 { Err(trf("Windows refused the change ({})", &[&format!("{status:#x}")])) } else { Ok(()) }
}

/// Turns Energy saver on or off the way Windows' Settings switch does.
pub fn set_energy_saver(on: bool) -> Result<(), String> {
    publish_wnf(WNF_ENERGY_SAVER_OVERRIDE, &saver_override(on).to_le_bytes())
}

fn pids_of(exe: &str, procs: &mut ProcReader) -> Vec<u32> {
    procs.read().into_iter().filter(|p| p.image.eq_ignore_ascii_case(exe)).map(|p| p.id.pid).collect()
}

pub fn live_captions(procs: &mut ProcReader) -> bool {
    !pids_of(LIVE_CAPTIONS_EXE, procs).is_empty()
}

/// `name` inside the Windows System32 folder, as a full path, so a file of
/// the same name elsewhere (e.g. next to our exe) is never the one started.
pub fn system32(name: &str) -> Option<String> {
    let mut buf = [0u16; 260];
    let n = unsafe { GetSystemDirectoryW(Some(&mut buf)) } as usize;
    (n > 0 && n < buf.len()).then(|| format!("{}\\{name}",String::from_utf16_lossy(&buf[..n])))
}

pub fn set_live_captions(on: bool, procs: &mut ProcReader) {
    set_app_running(LIVE_CAPTIONS_EXE, on, procs);
}

/// Starts a Windows app from System32, or closes its windows (as its own
/// close button would).
pub fn set_app_running(exe: &str, on: bool, procs: &mut ProcReader) {
    if on {
        if let Some(path) = system32(exe) {
            open(&path);
        }
        return;
    }
    unsafe extern "system" fn each(h: HWND, l: LPARAM) -> BOOL {
        let pids = unsafe { &*(l.0 as *const Vec<u32>) };
        let mut pid = 0u32;
        unsafe { GetWindowThreadProcessId(h, Some(&mut pid)) };
        if pids.contains(&pid) && unsafe { IsWindowVisible(h) }.as_bool() {
            unsafe {
                let _ = PostMessageW(Some(h), WM_CLOSE, WPARAM(0), LPARAM(0));
            }
        }
        BOOL(1)
    }
    let pids = pids_of(exe, procs);
    if !pids.is_empty() {
        unsafe {
            let _ = EnumWindows(Some(each), LPARAM(&pids as *const Vec<u32> as isize));
        }
    }
}

fn valid_nearby_audience(v: Option<u32>) -> Option<u32> {
    v.filter(|&n| (1..=NEAR_SHARE_MAX).contains(&n))
}

/// Which audience policy to write when turning Nearby sharing on: keep the
/// current one if active, else restore what Windows remembered in SettingsPage
/// (for example "Everyone nearby" = 2), falling back to "My devices only".
fn nearby_on_value(current: Option<u32>, saved: Option<u32>) -> u32 {
    valid_nearby_audience(current).or_else(|| valid_nearby_audience(saved)).unwrap_or(NEAR_SHARE_MY_DEVICES)
}

/// The non-zero audience to keep in `CDP\SettingsPage` so turning Nearby
/// sharing off and back on restores the user's chosen mode.
fn nearby_saved_value(on: bool, current: Option<u32>, target: u32) -> Option<u32> {
    if on { valid_nearby_audience(Some(target)) } else { valid_nearby_audience(current) }
}

/// `CdpSessionUserAuthzPolicy` stays at the higher of Nearby sharing and the
/// Rome SDK channel policy, as Windows' handler keeps it.
fn cdp_session_policy(near_share: u32, rome_sdk: Option<u32>) -> u32 {
    near_share.max(valid_nearby_audience(rome_sdk).unwrap_or(0))
}

/// Nearby sharing on (any audience) or off; Some(false) when never set.
pub fn nearby() -> Option<bool> {
    Some(valid_nearby_audience(super::registry::read_number(CDP_KEY, NEAR_SHARE)).is_some())
}

pub fn set_nearby(on: bool) -> Result<(), String> {
    let current = super::registry::read_number(CDP_KEY, NEAR_SHARE);
    let saved = super::registry::read_number(CDP_SETTINGS_KEY, NEAR_SHARE);
    let target = if on { nearby_on_value(current, saved) } else { 0 };
    super::registry::write_number(CDP_KEY, NEAR_SHARE, target)?;
    if let Some(remember) = nearby_saved_value(on, current, target) {
        let _ = super::registry::write_number(CDP_SETTINGS_KEY, NEAR_SHARE, remember);
    }
    let rome = super::registry::read_number(CDP_KEY, ROME_SDK);
    let _ = super::registry::write_number(CDP_KEY, CDP_SESSION, cdp_session_policy(target, rome));
    if let Err(e) = publish_wnf(WNF_NEAR_SHARE_CHANGE, &target.to_le_bytes()) {
        crate::log::debug(&format!("nearby sharing notify failed: {e}"));
    }
    Ok(())
}

/// This PC can have Windows Studio Effects. They are a Copilot+ feature, so
/// an NPU is the tell — asking Windows about `ms-controlcenter:studioeffects`
/// doesn't do: the answer only says the scheme is known, and even made-up
/// names come back as available. The effects themselves belong to the camera
/// driver and can only be read with the camera open, which would light its
/// lamp; the tile only opens Windows' own panel, it can't be a switch.
pub fn studio_effects() -> bool {
    // A property of the PC, not something that comes and goes: ask once.
    static HAS: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *HAS.get_or_init(|| !crate::taskmgr::sys::npu_luids().is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore]
    fn live_studio_effects_probe() {
        println!("studio_effects: {}", studio_effects());
    }

    #[test]
    fn energy_saver_sends_the_settings_switch_values_and_reads_any_saving_level_as_on() {
        assert_eq!(saver_override(true), 1);
        assert_eq!(saver_override(false), 2);
        assert_eq!(saver_on(-1), None);
        assert_eq!(saver_on(0), Some(false));
        assert_eq!(saver_on(1), Some(true));
        assert_eq!(saver_on(2), Some(true));
    }

    #[test]
    fn shortcut_keys_go_down_in_order_and_up_in_reverse() {
        assert_eq!(key_sequence(KEYS_CAST), [(VK_LWIN, false), (b'K' as u16, false), (b'K' as u16, true), (VK_LWIN, true)]);
    }

    #[test]
    fn input_result_reports_complete_partial_and_blocked_insertions() {
        assert!(InputResult { requested: 4, inserted: 4 }.all_sent());
        assert!(InputResult { requested: 0, inserted: 0 }.all_sent());
        assert!(!InputResult { requested: 4, inserted: 2 }.all_sent());
        assert!(!InputResult { requested: 4, inserted: 0 }.all_sent());
    }

    #[test]
    fn live_captions_starts_from_its_full_system32_path() {
        let p = system32(LIVE_CAPTIONS_EXE).expect("system folder");
        assert!(p.to_ascii_lowercase().ends_with(r"\system32\livecaptions.exe"), "{p}");
        assert_eq!(&p[1..3], r":\");
    }

    #[test]
    fn battery_is_none_without_one_and_reports_charging() {
        assert_eq!(battery_from(NO_BATTERY, 100, 1), None);
        assert_eq!(battery_from(0, UNKNOWN_PERCENT, 0), None);
        assert_eq!(battery_from(8, 83, 1), Some((83, true)));
        assert_eq!(battery_from(0, 40, 0), Some((40, false)));
    }

    #[test]
    fn nearby_sharing_preserves_chosen_audience_and_computes_session_policy() {
        // Never set: defaults to "My devices only" (1).
        assert_eq!(nearby_on_value(None, None), 1);
        assert_eq!(nearby_on_value(Some(0), Some(0)), 1);
        // Restores "Everyone nearby" (2) remembered in SettingsPage after turning off.
        assert_eq!(nearby_on_value(Some(0), Some(2)), 2);
        assert_eq!(nearby_on_value(None, Some(2)), 2);
        // Keeps the active audience if already on.
        assert_eq!(nearby_on_value(Some(2), Some(1)), 2);
        // Out-of-range values are ignored.
        assert_eq!(nearby_on_value(Some(99), Some(2)), 2);
        assert_eq!(nearby_on_value(Some(0), Some(99)), 1);

        // Remembered value is saved when turning on, or preserved when turning off from an active mode.
        assert_eq!(nearby_saved_value(true, Some(0), 2), Some(2));
        assert_eq!(nearby_saved_value(false, Some(2), 0), Some(2));
        assert_eq!(nearby_saved_value(false, Some(0), 0), None);

        // CdpSessionUserAuthzPolicy matches max(near_share, rome_sdk).
        assert_eq!(cdp_session_policy(2, Some(1)), 2);
        assert_eq!(cdp_session_policy(0, Some(1)), 1);
        assert_eq!(cdp_session_policy(0, None), 0);
        assert_eq!(cdp_session_policy(1, Some(2)), 2);
    }
}
