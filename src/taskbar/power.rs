//! What the Start menu's power button offers: lock, sign out, sleep,
//! restart and shut down, through the same calls Windows' own Start uses.
//! Nothing is forced: an app with unsaved work can still say no.

use windows::Win32::Foundation::{CloseHandle, ERROR_NOT_ALL_ASSIGNED, GetLastError, HANDLE, LUID};
use windows::Win32::Security::{
    AdjustTokenPrivileges, LUID_AND_ATTRIBUTES, LookupPrivilegeValueW, SE_PRIVILEGE_ENABLED, SE_SHUTDOWN_NAME, TOKEN_ADJUST_PRIVILEGES, TOKEN_PRIVILEGES, TOKEN_QUERY,
};
use windows::Win32::System::Power::{IsPwrSuspendAllowed, SetSuspendState};
use windows::Win32::System::Registry::{HKEY_LOCAL_MACHINE, RRF_RT_REG_DWORD, RegGetValueW};
use windows::Win32::System::Shutdown::{
    EWX_HYBRID_SHUTDOWN, EWX_LOGOFF, EWX_POWEROFF, EWX_REBOOT, EWX_SHUTDOWN, EXIT_WINDOWS_FLAGS, ExitWindowsEx, LockWorkStation, SHTDN_REASON_FLAG_PLANNED,
    SHTDN_REASON_MAJOR_OTHER, SHTDN_REASON_MINOR_OTHER,
};
use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
use windows::core::{Error, PCWSTR, Result, w};

use crate::log;

/// One of the power button's choices.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Power {
    Lock,
    SignOut,
    Sleep,
    Restart,
    ShutDown,
}

impl Power {
    pub fn label(self) -> &'static str {
        match self {
            Power::Lock => "Lock",
            Power::SignOut => "Sign out",
            Power::Sleep => "Sleep",
            Power::Restart => "Restart",
            Power::ShutDown => "Shut down",
        }
    }

    /// It ends only this session, not what the PC does.
    pub fn is_session(self) -> bool {
        matches!(self, Power::Lock | Power::SignOut)
    }

    /// Segoe Fluent Icons.
    pub fn glyph(self) -> char {
        match self {
            Power::Lock => '\u{E72E}',
            Power::SignOut => '\u{F3B1}',
            Power::Sleep => '\u{E708}',
            Power::Restart => '\u{E777}',
            Power::ShutDown => '\u{E7E8}',
        }
    }
}

/// The choices, in their order: the session's first, then the machine's.
/// Sleep only where Windows says this PC has the usual sleep (S1 to S3):
/// there is no documented call that sends one with only Modern Standby.
pub fn choices(can_sleep: bool) -> Vec<Power> {
    [Power::Lock, Power::SignOut, Power::Sleep, Power::Restart, Power::ShutDown].into_iter().filter(|p| *p != Power::Sleep || can_sleep).collect()
}

pub fn can_sleep() -> bool {
    unsafe { IsPwrSuspendAllowed() != 0 }
}

/// Shutting down as Windows' Start does: ready for a fast start when
/// "Fast startup" is on.
fn shutdown_flags(fast: bool) -> EXIT_WINDOWS_FLAGS {
    let flags = EWX_SHUTDOWN | EWX_POWEROFF;
    if fast { flags | EWX_HYBRID_SHUTDOWN } else { flags }
}

/// Whether "Fast startup" is switched on in Windows' power options.
fn fast_startup() -> bool {
    let mut v = 0u32;
    let mut len = size_of::<u32>() as u32;
    let key = w!("SYSTEM\\CurrentControlSet\\Control\\Session Manager\\Power");
    let r = unsafe { RegGetValueW(HKEY_LOCAL_MACHINE, key, w!("HiberbootEnabled"), RRF_RT_REG_DWORD, None, Some((&mut v as *mut u32).cast()), Some(&mut len)) };
    r.is_ok() && v == 1
}

/// Every user may shut the PC down, but a program has to switch that on
/// for itself first.
fn allow_shutdown() -> Result<()> {
    unsafe {
        let mut token = HANDLE::default();
        OpenProcessToken(GetCurrentProcess(), TOKEN_ADJUST_PRIVILEGES | TOKEN_QUERY, &mut token)?;
        let mut luid = LUID::default();
        let looked = LookupPrivilegeValueW(PCWSTR::null(), SE_SHUTDOWN_NAME, &mut luid);
        let wanted = TOKEN_PRIVILEGES { PrivilegeCount: 1, Privileges: [LUID_AND_ATTRIBUTES { Luid: luid, Attributes: SE_PRIVILEGE_ENABLED }] };
        let adjusted = looked.and_then(|_| AdjustTokenPrivileges(token, false, Some(&raw const wanted), 0, None, None));
        // It "succeeds" without the privilege too; only the last error tells.
        let missing = GetLastError() == ERROR_NOT_ALL_ASSIGNED;
        let _ = CloseHandle(token);
        adjusted?;
        if missing { Err(Error::from(ERROR_NOT_ALL_ASSIGNED)) } else { Ok(()) }
    }
}

/// Does it. A failure is only logged: Windows says nothing either.
pub fn run(p: Power) {
    let reason = SHTDN_REASON_MAJOR_OTHER | SHTDN_REASON_MINOR_OTHER | SHTDN_REASON_FLAG_PLANNED;
    let done = unsafe {
        match p {
            Power::Lock => LockWorkStation(),
            Power::SignOut => ExitWindowsEx(EWX_LOGOFF, reason),
            Power::Sleep => allow_shutdown().and_then(|_| if SetSuspendState(0, 0, 0) != 0 { Ok(()) } else { Err(Error::from_thread()) }),
            Power::Restart => allow_shutdown().and_then(|_| ExitWindowsEx(EWX_REBOOT, reason)),
            Power::ShutDown => allow_shutdown().and_then(|_| ExitWindowsEx(shutdown_flags(fast_startup()), reason)),
        }
    };
    if let Err(e) = done {
        log::debug(&format!("{} failed: {e}", p.label()));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sleep_is_offered_only_where_the_pc_can_sleep() {
        assert_eq!(choices(true), [Power::Lock, Power::SignOut, Power::Sleep, Power::Restart, Power::ShutDown]);
        assert_eq!(choices(false), [Power::Lock, Power::SignOut, Power::Restart, Power::ShutDown]);
    }

    #[test]
    fn shutting_down_turns_the_power_off_and_keeps_fast_startup() {
        assert_eq!(shutdown_flags(false), EWX_SHUTDOWN | EWX_POWEROFF);
        assert_eq!(shutdown_flags(true), EWX_SHUTDOWN | EWX_POWEROFF | EWX_HYBRID_SHUTDOWN);
    }

    #[test]
    fn every_choice_has_a_name_and_a_picture() {
        for p in choices(true) {
            assert!(!p.label().is_empty() && p.glyph() > '\u{E000}');
        }
    }
}
