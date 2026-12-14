//! How things move, and what Windows says about it.
//!
//! The durations are Windows 11's own (Fluent motion): fast for a press or a
//! hover, base for most changes, slow for a whole page. "Animation effects"
//! in Settings > Accessibility > Visual effects turns motion off; High
//! Contrast asks for the system's colours. Both are read once and again on
//! `WM_SETTINGCHANGE`, so nothing here costs anything while drawing.

use std::sync::atomic::{AtomicBool, Ordering};

use windows::Win32::Graphics::Gdi::{COLOR_GRAYTEXT, COLOR_HIGHLIGHT, COLOR_WINDOW, COLOR_WINDOWTEXT, GetSysColor, SYS_COLOR_INDEX};
use windows::Win32::UI::Accessibility::{HCF_HIGHCONTRASTON, HIGHCONTRASTW};
use windows::Win32::UI::WindowsAndMessaging::{SPI_GETCLIENTAREAANIMATION, SPI_GETHIGHCONTRAST, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, SystemParametersInfoW};

use crate::config::{Backdrop, Rgba, Theme};

/// A press or a hover.
pub const FAST_MS: i64 = 83;
/// Most changes: a switch, a row coming or going.
pub const BASE_MS: i64 = 167;
/// A whole page.
pub const SLOW_MS: i64 = 250;

/// With animations off, everything still arrives, just at once.
const OFF_FACTOR: f32 = 0.02;

static ANIMATIONS: AtomicBool = AtomicBool::new(true);
static CONTRAST: AtomicBool = AtomicBool::new(false);

/// Reads both settings again.
pub fn refresh() {
    let mut on = 1i32;
    let ok = unsafe { SystemParametersInfoW(SPI_GETCLIENTAREAANIMATION, 0, Some((&mut on as *mut i32).cast()), SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0)) };
    ANIMATIONS.store(ok.is_err() || on != 0, Ordering::Relaxed);

    let mut hc = HIGHCONTRASTW { cbSize: size_of::<HIGHCONTRASTW>() as u32, ..Default::default() };
    let ok = unsafe { SystemParametersInfoW(SPI_GETHIGHCONTRAST, hc.cbSize, Some((&mut hc as *mut HIGHCONTRASTW).cast()), SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0)) };
    CONTRAST.store(ok.is_ok() && hc.dwFlags.0 & HCF_HIGHCONTRASTON.0 != 0, Ordering::Relaxed);
}

/// "Animation effects" is on.
pub fn animations() -> bool {
    ANIMATIONS.load(Ordering::Relaxed)
}

/// Windows is in a High Contrast theme.
pub fn high_contrast() -> bool {
    CONTRAST.load(Ordering::Relaxed)
}

/// What to multiply a duration by: 1, or almost nothing with animations off.
pub fn factor() -> f32 {
    if animations() { 1.0 } else { OFF_FACTOR }
}

/// `ms` as 100 ns ticks (a `TimeSpan`), shortened when animations are off;
/// never less than 1 ms, which no one sees.
pub fn ticks(ms: i64, pace: f32) -> i64 {
    ((ms as f32 * pace * factor()) as i64).max(1) * 10_000
}

fn sys(i: SYS_COLOR_INDEX) -> Rgba {
    let c = unsafe { GetSysColor(i) };
    Rgba((c & 0xFF) as u8, ((c >> 8) & 0xFF) as u8, ((c >> 16) & 0xFF) as u8, 0xFF)
}

/// `t` in High Contrast's colours: solid, with the system's text, grey text
/// and highlight. Without High Contrast, `t` itself.
pub fn for_contrast(t: Theme) -> Theme {
    if !high_contrast() {
        return t;
    }
    Theme { backdrop: Backdrop::Solid, tint: sys(COLOR_WINDOW), text: sys(COLOR_WINDOWTEXT), subtext: sys(COLOR_GRAYTEXT), accent: sys(COLOR_HIGHLIGHT) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_duration_is_never_zero_and_shrinks_with_animations_off() {
        assert_eq!(ticks(167, 1.0), if animations() { 167 * 10_000 } else { 10_000 });
        assert_eq!(ticks(0, 1.0), 10_000);
        assert_eq!(ticks(100, 2.0), if animations() { 200 * 10_000 } else { 40_000 });
    }

    #[test]
    fn the_durations_run_from_quick_to_slow() {
        assert!(FAST_MS < BASE_MS && BASE_MS < SLOW_MS);
    }
}
