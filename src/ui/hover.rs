//! Hover feedback in the open island: a soft highlight over the clickable
//! thing under the pointer, faded in and out like Windows' own controls.
//!
//! It works from the hit regions every panel already records, so no tab has
//! to know about it. It is drawn last, over the content.

use crate::config::Rgba;
use crate::layout::RectF;
use crate::ui::hit::{Action, HitRegion, drag_out};
use crate::ui::painter::Painter;

/// How long a highlight takes to come or go.
pub const FADE_MS: u64 = 120;
/// How strong the highlight is at its fullest (of 255).
const STRENGTH: f32 = 26.0;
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

fn ease(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

#[derive(Default)]
pub struct Hover {
    /// Where the pointer is on the island, if it is there.
    pointer: Option<(f32, f32)>,
    /// What is lit now, what is fading out, and when that started.
    now: Option<RectF>,
    was: Option<RectF>,
    since: u64,
    /// The content area of the last drawing.
    area: RectF,
}

impl Hover {
    pub fn set_pointer(&mut self, p: Option<(f32, f32)>) {
        self.pointer = p;
    }

    /// The pointer moved (or left) and the highlight would change.
    pub fn would_change(&self, hits: &[HitRegion]) -> bool {
        let want = self.pointer.and_then(|(x, y)| target(hits, self.area, x, y));
        want != self.now
    }

    /// Draws the highlight over what is drawn; true while it is still fading.
    pub fn draw(&mut self, p: &mut Painter, hits: &[HitRegion], area: RectF, now_ms: u64) -> bool {
        self.area = area;
        let want = self.pointer.and_then(|(x, y)| target(hits, area, x, y));
        if want != self.now {
            // What was half faded in keeps its strength as it starts to go.
            self.was = self.now;
            self.now = want;
            self.since = now_ms;
        }
        let t = now_ms.saturating_sub(self.since) as f32 / FADE_MS as f32;
        let k = ease(t);
        let c = p.theme.text;
        let mut paint = |r: RectF, level: f32| {
            let a = (STRENGTH * level) as u8;
            if a > 0 {
                p.round_rect(r, RADIUS.min(r.h / 2.0), Rgba(c.0, c.1, c.2, a));
            }
        };
        if let Some(r) = self.was {
            paint(r, 1.0 - k);
        }
        if let Some(r) = self.now {
            paint(r, k);
        }
        if t >= 1.0 {
            self.was = None;
        }
        t < 1.0
    }

    /// Nothing is lit any more (the island closed).
    pub fn clear(&mut self) {
        *self = Hover { area: self.area, ..Hover::default() };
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
    fn the_fade_eases_between_nothing_and_everything() {
        assert_eq!(ease(0.0), 0.0);
        assert_eq!(ease(1.0), 1.0);
        assert!(ease(0.5) > 0.49 && ease(0.5) < 0.51);
        assert_eq!(ease(2.0), 1.0);
    }
}
