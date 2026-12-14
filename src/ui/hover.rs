//! Hover feedback in the open island: a soft highlight over the clickable
//! thing under the pointer, faded in and out like Windows' own controls.
//!
//! It works from the hit regions every panel already records, so no tab has
//! to know about it. It is drawn last, over the content.

use crate::layout::RectF;
use crate::ui::hit::{Action, HitRegion, drag_out};

const RADIUS: f32 = 9.0;

/// Whether a region should light up. Seek bars and sliders show their own
/// state, and big areas (a whole note, a whole list) would just look grey.
fn hoverable(r: &HitRegion, area: RectF) -> bool {
    if r.drag && drag_out(&r.action).is_none() {
        return false;
    }
    let (w, h) = (r.rect.w, r.rect.h);
    w >= 10.0 && h >= 10.0 && h <= 110.0 && w * h <= 0.3 * area.w * area.h
}

/// The rectangle to light up for a pointer at (`x`, `y`): the topmost
/// region under it that may light up.
pub fn target(hits: &[HitRegion], area: RectF, x: f32, y: f32) -> Option<RectF> {
    hits.iter().rev().find(|r| r.rect.contains(x, y) && hoverable(r, area)).map(|r| match r.action {
        // Tabs are drawn as bare icons; the highlight sits snug around one.
        Action::SelectTab(_) => r.rect.inset(1.0),
        _ => r.rect,
    })
}

/// The corner radius of a highlight around `r`.
pub fn radius(r: RectF) -> f32 {
    RADIUS.min(r.h / 2.0)
}

/// How bright the highlight is (0 to 1): softer while hovering, full while
/// the button is down.
const HOVER_STRENGTH: f32 = 0.6;

/// What is lit under the pointer. The drawing is the compositor's
/// (`IslandVisual::set_hover`): it fades and glides by itself, so moving the
/// pointer costs no redraw.
#[derive(Default)]
pub struct Hover {
    /// Where the pointer is on the island, if it is there.
    pointer: Option<(f32, f32)>,
    now: Option<RectF>,
    pressed: bool,
    /// The content area of the last drawing.
    area: RectF,
}

impl Hover {
    pub fn set_pointer(&mut self, p: Option<(f32, f32)>) {
        self.pointer = p;
    }

    /// Where the pointer is on the island, if it is there.
    pub fn pointer(&self) -> Option<(f32, f32)> {
        self.pointer
    }

    pub fn set_area(&mut self, area: RectF) {
        self.area = area;
    }

    /// The button went down or up; true when that changes the look.
    pub fn set_pressed(&mut self, down: bool) -> bool {
        let changed = self.pressed != down && self.now.is_some();
        self.pressed = down;
        changed
    }

    /// Looks again at what is under the pointer; true when the lit place changed.
    pub fn sync(&mut self, hits: &[HitRegion]) -> bool {
        let want = self.pointer.and_then(|(x, y)| target(hits, self.area, x, y));
        let changed = want != self.now;
        self.now = want;
        changed
    }

    /// The rectangle that is lit.
    pub fn rect(&self) -> Option<RectF> {
        self.now
    }

    pub fn strength(&self) -> f32 {
        if self.pressed { 1.0 } else { HOVER_STRENGTH }
    }

    /// Nothing is lit any more (the island closed).
    pub fn clear(&mut self) {
        self.pointer = None;
        self.now = None;
        self.pressed = false;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::panels::PanelId;

    fn region(x: f32, y: f32, w: f32, h: f32, action: Action, drag: bool) -> HitRegion {
        HitRegion { rect: RectF { x, y, w, h }, action, drag }
    }

    const AREA: RectF = RectF { x: 0.0, y: 0.0, w: 500.0, h: 300.0 };

    #[test]
    fn a_button_under_the_pointer_lights_up_and_empty_space_does_not() {
        let hits = [region(10.0, 10.0, 40.0, 30.0, Action::ToggleMute, false)];
        assert_eq!(target(&hits, AREA, 20.0, 20.0), Some(hits[0].rect));
        assert_eq!(target(&hits, AREA, 200.0, 200.0), None);
    }

    #[test]
    fn the_topmost_region_wins() {
        let hits = [
            region(0.0, 0.0, 200.0, 40.0, Action::ToggleMute, false),
            region(10.0, 5.0, 30.0, 30.0, Action::Update, false),
        ];
        assert_eq!(target(&hits, AREA, 20.0, 20.0), Some(hits[1].rect));
    }

    #[test]
    fn seek_bars_and_sliders_never_light_up_but_drag_out_rows_do() {
        let bar = [region(10.0, 10.0, 200.0, 12.0, Action::VolumeBar, true)];
        assert_eq!(target(&bar, AREA, 20.0, 15.0), None);
        let row = [region(10.0, 10.0, 200.0, 40.0, Action::Shelf(crate::shelf::panel::ShelfAction::All), true)];
        assert!(target(&row, AREA, 20.0, 20.0).is_some());
    }

    #[test]
    fn huge_regions_stay_plain() {
        let hits = [region(0.0, 0.0, 500.0, 250.0, Action::ToggleMute, false)];
        assert_eq!(target(&hits, AREA, 20.0, 20.0), None);
    }

    #[test]
    fn a_tab_is_lit_a_little_inside_its_cell() {
        let hits = [region(100.0, 4.0, 36.0, 32.0, Action::SelectTab(PanelId::Music), false)];
        let r = target(&hits, AREA, 110.0, 10.0).unwrap();
        assert_eq!((r.x, r.w), (101.0, 34.0));
    }

    #[test]
    fn pressing_only_changes_the_look_while_something_is_lit() {
        let mut h = Hover::default();
        h.set_area(AREA);
        let hits = [region(10.0, 10.0, 40.0, 30.0, Action::ToggleMute, false)];
        assert!(!h.set_pressed(true));
        h.set_pressed(false);
        h.set_pointer(Some((20.0, 20.0)));
        assert!(h.sync(&hits));
        assert!(!h.sync(&hits));
        assert!(h.set_pressed(true));
        assert!(h.strength() > HOVER_STRENGTH);
        h.set_pointer(None);
        assert!(h.sync(&hits) && h.rect().is_none());
    }
}
