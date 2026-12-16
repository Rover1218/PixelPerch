//! A damped spring, for movements that start at once and land firmly.

/// A damped spring for the animation's progress: it starts at once, keeps
/// its speed through the middle and lands firmly instead of on a clock.
#[derive(Clone, Copy)]
pub struct Spring {
    value: f32,
    velocity: f32,
    stiffness: f32,
    damping: f32,
}

impl Spring {
    pub fn new(stiffness: f32, damping: f32) -> Spring {
        Spring { value: 0.0, velocity: 0.0, stiffness, damping }
    }

    /// The spring a minimize uses: a long, smooth pour.
    pub fn minimize() -> Spring {
        Spring::new(60.0, 15.5)
    }

    /// The spring a restore uses: eager to pull the window back out.
    pub fn restore() -> Spring {
        Spring::new(85.0, 18.5)
    }

    /// Moves the spring one frame of `dt` seconds (long frames are split
    /// into sub-steps so it stays stable).
    pub fn step(&mut self, dt: f32) {
        let dt = dt.clamp(0.0, 1.0 / 30.0);
        let steps = 4;
        let sub = dt / steps as f32;
        for _ in 0..steps {
            let force = (1.0 - self.value) * self.stiffness - self.velocity * self.damping;
            self.velocity += force * sub;
            self.value += self.velocity * sub;
        }
    }

    /// How far along it is (0 at the window, 1 at the button).
    pub fn value(&self) -> f32 {
        self.value
    }

    /// Whether it has arrived and stopped.
    pub fn done(&self) -> bool {
        (1.0 - self.value).abs() < 0.004 && self.velocity.abs() < 0.02
    }
}

#[cfg(test)]
mod tests {
    use super::*;

#[test]
fn the_spring_starts_at_once_and_lands_firmly() {
    let mut s = Spring::minimize();
    assert_eq!(s.value(), 0.0);
    // A quarter of a second in it is already most of the way...
    let mut t = 0.0;
    while t < 0.25 {
        s.step(1.0 / 60.0);
        t += 1.0 / 60.0;
    }
    assert!(s.value() > 0.5 && s.value() < 0.75, "at {}", s.value());
    // ...and it settles near the button without overshooting much.
    let mut frames = 0;
    while !s.done() && frames < 200 {
        s.step(1.0 / 60.0);
        frames += 1;
    }
    assert!(s.done(), "still moving at {}", s.value());
    assert!((s.value() - 1.0).abs() < 0.02, "ended at {}", s.value());
    // Long frames are split into sub-steps, not allowed to explode.
    let mut jumpy = Spring::restore();
    jumpy.step(0.5);
    assert!(jumpy.value() >= 0.0 && jumpy.value() <= 1.5, "jumped to {}", jumpy.value());
}
}
