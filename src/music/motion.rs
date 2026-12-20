//! Short visual transitions. The media clock remains authoritative.
use super::{MediaSnapshot, session, timeline::estimate_position};

#[derive(Default)]
pub(super) struct Motion {
    from: f32,
    target: Option<f32>,
    start: u64,
    duration: u64,
}

impl Motion {
    pub fn moving(&self, now: u64) -> bool {
        now.saturating_sub(self.start) < self.duration
    }

    fn value(&self, now: u64) -> f32 {
        let to = self.target.unwrap_or_default();
        if !self.moving(now) { return to; }
        let t = now.saturating_sub(self.start) as f32 / self.duration as f32;
        self.from + (to - self.from) * t * t * (3.0 - 2.0 * t)
    }

    /// Small changes follow the clock without restarting an active slide.
    pub fn sample(&mut self, to: f32, now: u64, duration: u64, threshold: f32) -> f32 {
        if self.target.is_some_and(|old| (old - to).abs() > threshold) {
            self.from = self.value(now);
            self.start = now;
            self.duration = duration;
        }
        self.target = Some(to);
        self.value(now)
    }
}

/// Reports can arrive out of order after multiple seeks. Keep the local
/// timeline until the player reaches the requested position or times out.
#[derive(Clone, Copy)]
pub(super) struct Seek {
    pub at: u64,
    pub until: u64,
}

impl Seek {
    pub fn new(s: &MediaSnapshot, now: u64) -> Self {
        let wait = if session::spotify(&s.app_id) { 12_000 } else { 2_000 };
        Self { at: now, until: now + wait }
    }

    pub fn pending(self, local: &MediaSnapshot, report: &mut MediaSnapshot, now: u64) -> bool {
        if now >= self.until || !session::same_track(local, report) { return false; }
        let expected = estimate_position(local, now);
        let actual = estimate_position(report, now);
        if report.updated_at_ms >= self.at && actual.abs_diff(expected) <= 750 { return false; }
        // Accept artwork and playback changes while preserving the seek.
        report.position_ms = expected;
        report.updated_at_ms = now;
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_reversed_seek_continues_from_the_visible_thumb() {
        let mut m = Motion::default();
        let mut step = |target, now| m.sample(target, now, 120, 0.001);
        assert_eq!(step(0.2, 0), 0.2);
        assert_eq!(step(0.8, 10), 0.2);
        let halfway = step(0.8, 70);
        assert!((halfway - 0.5).abs() < 0.001);
        assert_eq!(step(0.1, 70), halfway);
        assert_eq!(step(0.1, 190), 0.1);
        assert!(!m.moving(190));
    }

    #[test]
    fn changing_clock_does_not_restart_the_slide() {
        let mut m = Motion::default();
        m.sample(0.0, 0, 120, 0.01);
        for i in 0..=12 {
            m.sample(0.5 + i as f32 / 1000.0, i * 10, 120, 0.01);
        }
        assert!(!m.moving(120));
        assert_eq!(m.sample(0.2, 130, 0, 0.0), 0.2);
    }

    #[test]
    fn stale_positions_in_both_directions_cannot_undo_the_latest_seek() {
        let local = MediaSnapshot { position_ms: 40_000, playing: true, updated_at_ms: 500, rate: 1.0, ..Default::default() };
        let seek = Seek::new(&local, 500);
        for pos in [10_000, 100_000] {
            let mut report = MediaSnapshot { position_ms: pos, updated_at_ms: 550, playing: false, ..local.clone() };
            assert!(seek.pending(&local, &mut report, 600));
            assert_eq!(report.position_ms, 40_100);
            assert!(!report.playing);
        }
        let mut accepted = local.clone();
        assert!(!seek.pending(&local, &mut accepted, 600));
        let mut other = MediaSnapshot { title: "Next".into(), position_ms: 0, ..local.clone() };
        assert!(!seek.pending(&local, &mut other, 600));
        assert_eq!(other.position_ms, 0);
        other.title.clear();
        assert!(!seek.pending(&local, &mut other, seek.until));
    }
}
