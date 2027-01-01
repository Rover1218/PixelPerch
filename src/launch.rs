//! Only a manual relaunch or an explicit request should bring Settings forward.
//! And at sign-in on energy saver, the screens are left to settle first.

use std::time::{Duration, Instant};

use windows::Win32::Graphics::Gdi::{DEVMODEW, DISPLAY_DEVICEW, ENUM_CURRENT_SETTINGS, EnumDisplayDevicesW, EnumDisplaySettingsW};
use windows::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};
use windows::core::PCWSTR;

pub const SIGN_IN: &str = "--startup";

/// A laptop signed in to on energy saver may still be turning its second
/// graphics chip off and lowering the screen's rate, and one froze when the
/// glass and the dock came up in the middle of it (#319). So the start waits
/// until nothing has changed for `STILL`, but at least `LEAST` and never
/// longer than `MOST`. Windows' own taskbar is there meanwhile. With one chip
/// there is nothing to wait for (#469).
const LEAST: Duration = Duration::from_secs(15);
const STILL: Duration = Duration::from_secs(6);
const MOST: Duration = Duration::from_secs(45);
const LOOK_EVERY: Duration = Duration::from_secs(1);

fn may_start(waited: Duration, unchanged: Duration) -> bool {
    waited >= MOST || (waited >= LEAST && unchanged >= STILL)
}

/// Waits as above when this is a start at sign-in on energy saver; anything
/// else starts at once.
pub fn let_screens_settle(args: &[String]) {
    if !args.iter().any(|a| a == SIGN_IN) || !on_energy_saver() {
        return;
    }
    let start = Instant::now();
    let (mut seen, mut changed) = (screens(), start);
    if !has_two_chips(&seen) {
        return;
    }
    while !may_start(start.elapsed(), changed.elapsed()) {
        std::thread::sleep(LOOK_EVERY);
        let now = screens();
        if now != seen {
            (seen, changed) = (now, Instant::now());
        }
    }
    crate::log::debug(&format!("start: on energy saver, waited {} s for the screens", start.elapsed().as_secs()));
}

/// How long the start waits for a graphics driver that isn't ready.
const GRAPHICS_MOST: Duration = Duration::from_secs(90);

/// At sign-in the graphics driver may still be starting, or start once more:
/// the app waits for it where it used to end without a word (#462).
pub fn wait_for_graphics(args: &[String]) {
    if !args.iter().any(|a| a == SIGN_IN) {
        return;
    }
    let start = Instant::now();
    while !crate::render::device::works() && start.elapsed() < GRAPHICS_MOST {
        std::thread::sleep(LOOK_EVERY);
    }
    if start.elapsed() > LOOK_EVERY {
        crate::log::debug(&format!("start: waited {} s for the graphics driver", start.elapsed().as_secs()));
    }
}

/// The start of a PCI device's name, which says who made it.
fn maker(id: &[u16]) -> String {
    let text = String::from_utf16_lossy(id.split(|c| *c == 0).next().unwrap_or_default()).to_ascii_uppercase();
    text.split_once("VEN_").map(|(_, v)| v.chars().take(4).collect()).unwrap_or_default()
}

/// Whether the outputs belong to graphics chips of two makers: an integrated
/// one and another that Windows turns off to save energy.
fn has_two_chips(all: &[(Vec<u16>, u32, [u32; 3])]) -> bool {
    let mut makers: Vec<String> = all.iter().map(|(id, ..)| maker(id)).filter(|m| !m.is_empty()).collect();
    makers.sort_unstable();
    makers.dedup();
    makers.len() > 1
}

fn on_energy_saver() -> bool {
    let mut s = SYSTEM_POWER_STATUS::default();
    unsafe { GetSystemPowerStatus(&mut s) }.is_ok() && s.SystemStatusFlag == 1
}

/// Every display output with its chip, state, and mode (size and rate).
fn screens() -> Vec<(Vec<u16>, u32, [u32; 3])> {
    let mut out = Vec::new();
    for i in 0.. {
        let mut d = DISPLAY_DEVICEW { cb: size_of::<DISPLAY_DEVICEW>() as u32, ..Default::default() };
        if !unsafe { EnumDisplayDevicesW(None, i, &mut d, 0) }.as_bool() {
            break;
        }
        let mut m = DEVMODEW { dmSize: size_of::<DEVMODEW>() as u16, ..Default::default() };
        let on = unsafe { EnumDisplaySettingsW(PCWSTR(d.DeviceName.as_ptr()), ENUM_CURRENT_SETTINGS, &mut m) }.as_bool();
        let mode = if on { [m.dmPelsWidth, m.dmPelsHeight, m.dmDisplayFrequency] } else { [0; 3] };
        out.push((d.DeviceID.to_vec(), d.StateFlags.0, mode));
    }
    out
}

pub fn opens_settings(args: &[String], already_running: bool) -> bool {
    args.iter().any(|a| a == "--settings") || (already_running && !args.iter().any(|a| a == SIGN_IN))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shows(args: &[&str], running: bool) -> bool {
        opens_settings(&args.iter().map(|s| s.to_string()).collect::<Vec<_>>(), running)
    }

    #[test]
    fn the_start_waits_for_the_screens_but_not_for_ever() {
        let s = Duration::from_secs;
        assert!(!may_start(s(5), s(5)), "the reporter's froze about ten seconds in");
        assert!(may_start(s(15), s(15)));
        assert!(!may_start(s(20), s(2)), "the screen has just changed");
        assert!(may_start(s(26), s(6)));
        assert!(may_start(s(45), s(0)), "one that keeps changing doesn't keep the app away");
    }

    #[test]
    fn only_a_pc_with_two_graphics_chips_waits() {
        let output = |id: &str| (id.encode_utf16().chain([0, 7]).collect::<Vec<u16>>(), 0, [0; 3]);
        let (intel, nvidia) = ("PCI\\VEN_8086&DEV_A7A0&SUBSYS_1", "PCI\\VEN_10DE&DEV_2882&SUBSYS_2");
        assert!(has_two_chips(&[output(intel), output(intel), output(nvidia)]));
        assert!(!has_two_chips(&[output(nvidia), output(nvidia)]));
        assert!(!has_two_chips(&[output(intel), output("ROOT\\BasicDisplay")]), "what isn't a chip doesn't count");
    }

    #[test]
    fn a_start_by_hand_never_waits_and_the_screens_can_be_read() {
        let start = Instant::now();
        let_screens_settle(&["pixelperch.exe".into(), "--settings".into()]);
        assert!(start.elapsed() < Duration::from_secs(1));
        assert_eq!(screens(), screens(), "nothing changes by itself");
    }

    #[test]
    fn sign_in_is_quiet_for_both_first_and_second_instance() {
        assert!(!shows(&[SIGN_IN], false));
        assert!(!shows(&[SIGN_IN], true));
    }

    #[test]
    fn a_manual_relaunch_opens_settings_but_a_plain_first_launch_does_not() {
        assert!(!shows(&[], false));
        assert!(shows(&[], true));
        assert!(shows(&["--startup-notes"], true));
    }

    #[test]
    fn an_explicit_settings_request_always_wins() {
        for running in [false, true] {
            assert!(shows(&["--settings"], running));
            assert!(shows(&[SIGN_IN, "--settings"], running));
        }
    }

    #[test]
    fn the_store_startup_task_supplies_the_same_flag_as_the_run_entry() {
        let manifest = include_str!("../package/store/AppxManifest.xml");
        let marker = format!("uap10:Parameters=\"{SIGN_IN}\"");
        let startup = manifest.split_once("Category=\"windows.startupTask\"").unwrap().1;
        assert!(startup.split_once('>').unwrap().0.contains(&marker));
        assert_eq!(manifest.matches(&marker).count(), 1);
    }
}
