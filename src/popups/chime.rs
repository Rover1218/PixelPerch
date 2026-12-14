//! Windows' own notification sound for a notification on the island, never
//! while Windows itself keeps quiet: Do not disturb (Focus assist), a
//! presentation, a fullscreen game, or a locked screen.

use std::ffi::c_void;

use windows::Win32::Media::Audio::{PlaySoundW, SND_ALIAS, SND_ASYNC, SND_NODEFAULT, SND_SYSTEM};
use windows::Win32::UI::Shell::{QUNS_ACCEPTS_NOTIFICATIONS, QUNS_APP, SHQueryUserNotificationState};
use windows::core::w;

/// Several notifications at once make one sound.
const APART_MS: u64 = 2000;

/// Windows' Do not disturb (Focus assist) profile: 0 when off. Windows has
/// no documented way to read it; its own Settings page listens to this.
const WNF_SHEL_QUIETHOURS_ACTIVE_PROFILE_CHANGED: u64 = 0x0D83_063E_A3BF_1C75;

#[link(name = "ntdll", kind = "raw-dylib")]
unsafe extern "system" {
    fn NtQueryWnfStateData(name: *const u64, type_id: *const c_void, scope: *const c_void, stamp: *mut u32, buffer: *mut c_void, size: *mut u32) -> i32;
}

/// When the last sound was made, so a burst of notifications makes one.
#[derive(Default)]
pub struct Chime {
    last_ms: Option<u64>,
}

impl Chime {
    /// Whether a notification popping up at `now_ms` makes a sound.
    pub fn due(&mut self, now_ms: u64) -> bool {
        if self.last_ms.is_some_and(|t| now_ms.saturating_sub(t) < APART_MS) {
            return false;
        }
        self.last_ms = Some(now_ms);
        true
    }
}

/// Whether Windows keeps quiet now: `state` is what `SHQueryUserNotificationState`
/// says, `profile` the Do not disturb profile (0 off, unknown if `None`).
pub fn keeps_quiet(state: Option<i32>, profile: Option<u32>) -> bool {
    let busy = state.is_some_and(|s| s != QUNS_ACCEPTS_NOTIFICATIONS.0 && s != QUNS_APP.0);
    busy || profile.is_some_and(|p| p != 0)
}

fn quiet_profile() -> Option<u32> {
    let (mut stamp, mut value, mut size) = (0u32, 0u32, 4u32);
    let status = unsafe {
        NtQueryWnfStateData(&WNF_SHEL_QUIETHOURS_ACTIVE_PROFILE_CHANGED, std::ptr::null(), std::ptr::null(), &mut stamp, (&raw mut value).cast(), &mut size)
    };
    (status >= 0 && size == 4).then_some(value)
}

/// Windows says it keeps notifications quiet now.
pub fn windows_keeps_quiet() -> bool {
    // SAFETY: plain queries.
    let state = unsafe { SHQueryUserNotificationState() }.ok().map(|s| s.0);
    keeps_quiet(state, quiet_profile())
}

/// Plays the sound chosen for notifications in Windows' Sound settings, at
/// the volume of system sounds. Returns at once.
pub fn play() {
    // SAFETY: an alias by name; nothing is played when there is none.
    let ok = unsafe { PlaySoundW(w!("Notification.Default"), None, SND_ALIAS | SND_ASYNC | SND_NODEFAULT | SND_SYSTEM) };
    if !ok.as_bool() {
        crate::log::debug("notification sound could not be played");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::UI::Shell::{QUNS_BUSY, QUNS_NOT_PRESENT, QUNS_PRESENTATION_MODE, QUNS_QUIET_TIME, QUNS_RUNNING_D3D_FULL_SCREEN};

    #[test]
    fn a_burst_of_notifications_makes_one_sound() {
        let mut c = Chime::default();
        assert!(c.due(10_000));
        assert!(!c.due(10_500));
        assert!(!c.due(11_999));
        assert!(c.due(12_000));
    }

    #[test]
    fn do_not_disturb_and_busy_screens_keep_it_quiet() {
        let open = Some(QUNS_ACCEPTS_NOTIFICATIONS.0);
        assert!(!keeps_quiet(open, Some(0)));
        assert!(!keeps_quiet(Some(QUNS_APP.0), None));
        assert!(!keeps_quiet(None, None), "nothing known: as Windows would");
        assert!(keeps_quiet(open, Some(1)), "priority only");
        assert!(keeps_quiet(open, Some(2)), "alarms only");
        for busy in [QUNS_BUSY, QUNS_NOT_PRESENT, QUNS_PRESENTATION_MODE, QUNS_QUIET_TIME, QUNS_RUNNING_D3D_FULL_SCREEN] {
            assert!(keeps_quiet(Some(busy.0), Some(0)), "{busy:?}");
        }
    }

    #[test]
    #[ignore = "reads Windows' state on this PC; prints nothing private"]
    fn reads_whether_windows_keeps_quiet() {
        println!("profile {:?}, quiet {}", quiet_profile(), windows_keeps_quiet());
    }
}
