//! The catalogue of window animations.
//!
//! The hooks know no effect by name: they ask here for the one config.toml
//! chose. An effect's full id is its kind's and its own name: "windows-close"
//! is a window closing, "windows-close-aladdin" the genie. A new effect is a
//! file next to genie.rs with an `Effect` impl and one more line in
//! `EFFECTS`.

use super::genie::{self, Frame};
use super::spring::Spring;
use crate::layout::RectI;

/// What a window is doing when an effect plays.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Close,
    Minimize,
    Restore,
}

impl Kind {
    /// Its id: the first part of an effect's name in config.toml.
    pub fn id(self) -> &'static str {
        match self {
            Kind::Close => "windows-close",
            Kind::Minimize => "windows-minimize",
            Kind::Restore => "windows-restore",
        }
    }
}

/// One way of animating a window.
pub trait Effect: Sync {
    /// Its name after its kind's id ("aladdin" in "windows-close-aladdin").
    fn name(&self) -> &'static str;
    /// The kinds of move it animates.
    fn kinds(&self) -> &'static [Kind];
    /// One frame at `q` for `kind`: 0 is the window's own picture, 1 is on
    /// its button.
    fn frame(&self, kind: Kind, window: RectI, button: RectI, w: usize, h: usize, px: &[u8], q: f32) -> Frame;
    /// The spring it moves with.
    fn spring(&self, kind: Kind) -> Spring {
        match kind {
            Kind::Restore => Spring::restore(),
            _ => Spring::minimize(),
        }
    }
    /// Whether the sheet is drawn under the window (a restore).
    fn behind(&self, kind: Kind) -> bool {
        kind == Kind::Restore
    }
}

/// The Aladdin (genie) effect: the window pours into its button.
pub struct Aladdin;

impl Effect for Aladdin {
    fn name(&self) -> &'static str {
        "aladdin"
    }
    fn kinds(&self) -> &'static [Kind] {
        &[Kind::Close, Kind::Minimize, Kind::Restore]
    }
    fn frame(&self, kind: Kind, window: RectI, button: RectI, w: usize, h: usize, px: &[u8], q: f32) -> Frame {
        // Coming back, the sheet unfolds out of the button: no glow, or it
        // would flash there as the window starts to show.
        if kind == Kind::Restore {
            genie::unfold(window, button, w, h, px, q)
        } else {
            genie::warp(window, button, w, h, px, q)
        }
    }
}

/// Every effect on offer.
static EFFECTS: &[&dyn Effect] = &[&Aladdin];

/// The effect named `name` for `kind`, if one is.
pub fn find(kind: Kind, name: &str) -> Option<&'static dyn Effect> {
    EFFECTS.iter().copied().find(|e| e.kinds().contains(&kind) && e.name().eq_ignore_ascii_case(name))
}

/// The effects on offer for `kind`, in order.
pub fn names(kind: Kind) -> impl Iterator<Item = &'static str> {
    EFFECTS.iter().filter(move |e| e.kinds().contains(&kind)).map(|e| e.name())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn effects_are_found_by_kind_and_name() {
        assert!(find(Kind::Close, "aladdin").is_some());
        assert!(find(Kind::Minimize, "Aladdin").is_some());
        assert!(find(Kind::Restore, "aladdin").is_some());
        assert!(find(Kind::Close, "nope").is_none());
        assert_eq!(names(Kind::Close).collect::<Vec<_>>(), ["aladdin"]);
    }

    #[test]
    fn a_restore_springs_under_the_window() {
        let e = find(Kind::Restore, "aladdin").unwrap();
        assert!(e.behind(Kind::Restore));
        assert!(!e.behind(Kind::Minimize));
        assert_eq!(Kind::Close.id(), "windows-close");
        assert_eq!(Kind::Restore.id(), "windows-restore");
    }

    #[test]
    fn a_frame_is_the_window_at_rest_and_the_button_at_the_end() {
        let e = find(Kind::Close, "aladdin").unwrap();
        let window = RectI { left: 10, top: 20, right: 210, bottom: 140 };
        let button = RectI { left: 500, top: 1000, right: 526, bottom: 1026 };
        let px = vec![255u8; 200 * 120 * 4];
        assert_eq!(e.frame(Kind::Close, window, button, 200, 120, &px, 0.0).rect, window);
        // At the end the sheet has folded into the button: only its glow is
        // left, centred on it.
        let end = e.frame(Kind::Close, window, button, 200, 120, &px, 1.0).rect;
        assert!(end.width() <= 111 && end.height() <= 111, "{end:?}");
        assert_eq!((end.left + end.right) / 2, (button.left + button.right) / 2);
        assert_eq!((end.top + end.bottom) / 2, (button.top + button.bottom) / 2);
    }
}
