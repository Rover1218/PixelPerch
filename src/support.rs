//! Features that some PCs or Windows builds don't offer: a control shows
//! greyed out with the reason instead of breaking.

use windows::Wdk::System::SystemServices::RtlGetVersion;
use windows::Win32::System::SystemInformation::OSVERSIONINFOW;

/// What PixelPerch needs at least: Windows 10 version 2004. Every Windows
/// API it calls exists there; Windows 11 adds the glass and notifications.
pub const MIN_BUILD: u32 = 19041;

/// The first Windows 11. From it a desktop window may blur what is behind it
/// (`DWMWA_USE_HOSTBACKDROPBRUSH`) and take the sparse package that gives it
/// an identity for notifications.
pub const WINDOWS_11: u32 = 22000;

/// The Windows build number (10.0.build): the real one, whatever the
/// manifest says.
pub fn windows_build() -> u32 {
    let mut v = OSVERSIONINFOW { dwOSVersionInfoSize: size_of::<OSVERSIONINFOW>() as u32, ..Default::default() };
    let _ = unsafe { RtlGetVersion(&mut v) };
    v.dwBuildNumber
}

#[derive(Clone, Debug, PartialEq)]
pub enum Support<T> {
    Available(T),
    Unsupported(String),
}

impl<T> Support<T> {
    pub fn ok(self) -> Option<T> {
        match self {
            Support::Available(v) => Some(v),
            Support::Unsupported(_) => None,
        }
    }
}

/// Runs an OS call; a failure becomes `Unsupported` (and is logged).
pub fn guard<T>(f: impl FnOnce() -> windows::core::Result<T>) -> Support<T> {
    match f() {
        Ok(v) => Support::Available(v),
        Err(e) => {
            crate::log::debug(&format!("unsupported: {:#010x} {}", e.code().0, e.message()));
            Support::Unsupported(crate::i18n::tr("Not supported on this Windows build").into())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::Foundation::E_NOTIMPL;

    #[test]
    fn guard_maps_error_to_unsupported_with_message() {
        let r: Support<u8> = guard(|| Err(windows::core::Error::from_hresult(E_NOTIMPL)));
        assert_eq!(r, Support::Unsupported("Not supported on this Windows build".into()));
        assert_eq!(guard(|| Ok(5u8)), Support::Available(5));
    }

    #[test]
    fn the_real_build_is_read_whatever_the_manifest_says() {
        let build = windows_build();
        assert!(build >= 10000, "Windows 10 is 10.0.10240 or newer, got {build}");
        assert!(build < 100_000, "got {build}");
    }
}
