//! A page of a tab moving into place inside the tab (the next page of tiles,
//! the next month): the old one goes out one way while the new one comes in
//! from the other, both moving the whole way, so it reads as scrolling.
//!
//! The tab draws both pages with `offsets` while `progress` says it is going
//! on, and asks to be redrawn about 60 times a second (`Panel::tick_ms`)
//! until it is over. Whole-tab changes (opening a sub-page) are a compositor
//! slide instead (`Panel::take_motion`).

use windows::Win32::System::SystemInformation::GetTickCount64;

/// How long a page takes to go by (ms).
pub const SLIDE_MS: u64 = 260;
/// The redraw rate while it does (ms).
pub const FRAME_MS: u32 = 16;

pub fn now() -> u64 {
    unsafe { GetTickCount64() }
}

/// Starts fast, settles gently.
pub fn ease(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    1.0 - (1.0 - t).powi(3)
}

#[derive(Clone, Copy, Debug)]
pub struct PageSlide {
    start: u64,
    /// 1: the new page comes from below (or the right), -1: from above.
    pub dir: f32,
}

impl PageSlide {
    pub fn new(dir: f32) -> Self {
        PageSlide { start: now(), dir }
    }

    /// How far along it is, 0 to 1 (eased), or none when it is over or when
    /// Windows' "Animation effects" is off.
    pub fn progress(&self) -> Option<f32> {
        let t = now().saturating_sub(self.start) as f32 / SLIDE_MS as f32;
        (t < 1.0 && crate::render::motion::animations()).then(|| ease(t))
    }

    /// Where the page going out and the page coming in are, in px along the
    /// way, for pages `travel` apart.
    pub fn offsets(&self, k: f32, travel: f32) -> (f32, f32) {
        (-self.dir * k * travel, self.dir * (1.0 - k) * travel)
    }
}

/// The way a page change goes: 1 for a later page, -1 for an earlier one.
pub fn dir(from: usize, to: usize) -> f32 {
    if to >= from { 1.0 } else { -1.0 }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_pages_travel_the_whole_way_and_meet_at_the_end() {
        let s = PageSlide { start: 0, dir: 1.0 };
        assert_eq!(s.offsets(0.0, 100.0), (0.0, 100.0));
        assert_eq!(s.offsets(1.0, 100.0), (-100.0, 0.0));
        let back = PageSlide { start: 0, dir: -1.0 };
        assert_eq!(back.offsets(0.0, 100.0), (0.0, -100.0));
    }

    #[test]
    fn it_eases_out_and_never_overshoots() {
        assert_eq!(ease(0.0), 0.0);
        assert_eq!(ease(1.0), 1.0);
        assert!(ease(0.3) > 0.3 && ease(0.9) < 1.0 + f32::EPSILON);
    }

    #[test]
    fn a_later_page_goes_one_way_and_an_earlier_one_the_other() {
        assert_eq!(dir(0, 1), 1.0);
        assert_eq!(dir(1, 0), -1.0);
    }
}
