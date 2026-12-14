//! The row of panel tabs at the top of the expanded island.

use crate::i18n::tr;
use crate::layout::RectF;
use crate::panels::PanelId;
use crate::ui::hit::{Action, HitRegion};
use crate::config::Rgba;
use crate::ui::painter::{Align, Painter, TextStyle};

pub const TAB_ROW_HEIGHT: f32 = 40.0;
const TAB_SIZE: f32 = 32.0;
/// The room between a tab's content and the island's sides and bottom.
const PANEL_INSET: f32 = 16.0;
const TAB_GAP: f32 = 4.0;

/// Kept free on both sides of the tabs: an arrow to update with fits there.
const SIDE: f32 = 44.0;

const UPDATE_W: f32 = 64.0;
const ARROW_W: f32 = 24.0;
const INK: Rgba = Rgba(0x10, 0x10, 0x12, 0xFF);

/// Where `tabs` tabs go: the first one's left edge, and how far it is from
/// one to the next. Many move closer together.
fn row(full: RectF, tabs: usize) -> (f32, f32) {
    let n = tabs.max(1) as f32;
    let step = ((full.w - 2.0 * SIDE) / n).min(TAB_SIZE + TAB_GAP);
    (full.x + (full.w - n * step) / 2.0, step)
}

/// The update button's place right of `tabs` tabs: a word, or only an arrow
/// where there is little room.
fn update_place(full: RectF, tabs: usize, word_w: f32) -> RectF {
    let free = row(full, tabs).0 - full.x - 14.0;
    let wide = word_w.max(UPDATE_W);
    let w = if free >= wide + 4.0 { wide } else { ARROW_W };
    RectF { x: full.x + full.w - 14.0 - w, y: full.y + 11.0, w, h: 24.0 }
}

/// A new version can be put in place.
pub fn draw_update(p: &mut Painter, full: RectF, tabs: usize, hits: &mut Vec<HitRegion>) {
    let st = TextStyle { size: 11.5, weight: 700, color: INK, align: Align::Center, ..TextStyle::default() };
    let word = tr("Update");
    let r = update_place(full, tabs, p.text_width(word, &st).ceil() + 20.0);
    let accent = p.theme.accent;
    p.round_rect(r, r.h / 2.0, accent);
    if r.w < UPDATE_W {
        p.icon('\u{E896}', r, 11.0, INK);
    } else {
        p.text(word, r, &st);
    }
    hits.push(HitRegion { rect: r, action: Action::Update, drag: false });
}

/// A colour `t` of the way from `a` to `b`.
pub fn mix(a: Rgba, b: Rgba, t: f32) -> Rgba {
    let m = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t.clamp(0.0, 1.0)).round() as u8;
    Rgba(m(a.0, b.0), m(a.1, b.1), m(a.2, b.2), m(a.3, b.3))
}

/// How lit tab `id` is, 0 to 1. `change` is the tab that was open before and
/// how far (0 to 1) the change has got: the new one brightens as the old dims.
fn lit(id: PanelId, active: PanelId, change: Option<(PanelId, f32)>) -> f32 {
    match change {
        Some((from, t)) if id == active => ease(t) * if from == active { 0.0 } else { 1.0 } + if from == active { 1.0 } else { 0.0 },
        Some((from, t)) if id == from => 1.0 - ease(t),
        _ => (id == active) as u8 as f32,
    }
}

fn ease(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// The marker under the open tab at cell `r`: a short pill, as in Windows 11's
/// own tab bars. The app shows it as a compositor layer that glides from tab
/// to tab (`IslandVisual::set_indicator`); pictures draw it in place.
pub fn marker(r: RectF) -> RectF {
    RectF { x: r.x + r.w / 2.0 - 6.0, y: r.y + TAB_SIZE - 5.0, w: 12.0, h: 3.0 }
}

/// Draws tab icons centred in the top row (the active one bright with a dot
/// under it) and returns the remaining area.
pub fn draw_tabs(p: &mut Painter, full: RectF, order: &[PanelId], active: PanelId, hits: &mut Vec<HitRegion>, dot: bool, change: Option<(PanelId, f32)>) -> RectF {
    let (mut x, step) = row(full, order.len());
    let y = full.y + (TAB_ROW_HEIGHT - TAB_SIZE) / 2.0 + 4.0;
    let theme = p.theme.clone();
    for &id in order {
        let r = RectF { x, y, w: step, h: TAB_SIZE };
        let selected = id == active;
        let color = mix(theme.subtext, theme.text, lit(id, active, change));
        p.icon(id.glyph(), RectF { h: TAB_SIZE - 6.0, ..r }, 15.0, color);
        if selected && dot {
            p.round_rect(marker(r), 1.5, theme.text);
        }
        hits.push(HitRegion { rect: r, action: Action::SelectTab(id), drag: false });
        x += step;
    }
    // The same room at the sides and below (#22).
    RectF { x: full.x + PANEL_INSET, y: full.y + TAB_ROW_HEIGHT + 6.0, w: full.w - 2.0 * PANEL_INSET, h: full.h - TAB_ROW_HEIGHT - 6.0 - PANEL_INSET }
}

/// One wheel notch (Windows' WHEEL_DELTA).
const NOTCH: i32 = 120;

/// Turns wheel and touchpad steps into tab moves: one tab per notch, so a
/// swipe goes as far as the fingers do.
#[derive(Default)]
pub struct TabWheel {
    acc: i32,
}

impl TabWheel {
    /// Adds `delta` (positive: towards the next tab); returns how many tabs
    /// to move.
    /// How far into the next tab (positive) or the last one (negative) the
    /// fingers are, -1 to 1: what is left over after whole tabs.
    pub fn progress(&self) -> f32 {
        self.acc as f32 / NOTCH as f32
    }

    /// The swipe is over: what was left over is dropped.
    pub fn reset(&mut self) {
        self.acc = 0;
    }

    pub fn turn(&mut self, delta: i32) -> i32 {
        // Turning back drops what was left of the other way.
        if delta.signum() == -self.acc.signum() {
            self.acc = 0;
        }
        self.acc += delta;
        let steps = self.acc / NOTCH;
        self.acc -= steps * NOTCH;
        steps
    }
}

/// The tab `step` away from `active` among `count`, stopping at the ends.
pub fn step_tab(active: usize, count: usize, step: i32) -> usize {
    (active as i64 + step as i64).clamp(0, count.saturating_sub(1) as i64) as usize
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tab_change_brightens_the_new_tab_as_the_old_one_dims() {
        use PanelId::{Music, Notes};
        assert_eq!(lit(Notes, Notes, None), 1.0);
        assert_eq!(lit(Music, Notes, None), 0.0);
        assert_eq!(lit(Notes, Notes, Some((Music, 0.0))), 0.0);
        assert_eq!(lit(Music, Notes, Some((Music, 0.0))), 1.0);
        assert_eq!(lit(Notes, Notes, Some((Music, 1.0))), 1.0);
        assert_eq!(lit(Music, Notes, Some((Music, 1.0))), 0.0);
        assert_eq!(lit(PanelId::Todo, Notes, Some((Music, 0.5))), 0.0);
        assert_eq!(mix(Rgba(0, 0, 0, 0), Rgba(100, 200, 50, 255), 0.5), Rgba(50, 100, 25, 128));
    }

    #[test]
    fn the_update_button_stays_clear_of_the_tabs() {
        let full = |w| RectF { x: 0.0, y: 0.0, w, h: 260.0 };
        for (w, n) in [(560.0, 14), (520.0, 14), (800.0, 14), (520.0, 6), (520.0, 1)] {
            let (x, step) = row(full(w), n);
            let r = update_place(full(w), n, UPDATE_W);
            assert!(r.x >= x + n as f32 * step && r.x + r.w <= w, "{w} {n}");
        }
        assert_eq!(update_place(full(560.0), 6, UPDATE_W).w, UPDATE_W);
    }

    #[test]
    fn many_tabs_move_together_and_few_dont_spread() {
        let full = RectF { x: 10.0, y: 0.0, w: 520.0, h: 260.0 };
        let (x, step) = row(full, 14);
        assert!(step > 28.0 && step < TAB_SIZE && x >= 10.0 + SIDE);
        assert_eq!(row(full, 4).1, TAB_SIZE + TAB_GAP);
    }

    #[test]
    fn one_wheel_notch_moves_one_tab_and_stops_at_the_ends() {
        let mut w = TabWheel::default();
        assert_eq!(w.turn(120), 1);
        assert_eq!(step_tab(0, 5, 1), 1);
        assert_eq!(step_tab(4, 5, 1), 4);
        assert_eq!(step_tab(0, 5, -1), 0);
        assert_eq!(step_tab(3, 5, -1), 2);
    }

    #[test]
    fn a_touchpad_swipe_moves_as_far_as_the_fingers_go() {
        let mut w = TabWheel::default();
        // 750 in small steps: six tabs, as six wheel notches would.
        let moved: i32 = (0..30).map(|_| w.turn(-25)).sum();
        assert_eq!(moved, -6);
        // Turning back starts afresh, without the rest of the last swipe.
        let back: i32 = (0..10).map(|_| w.turn(25)).sum();
        assert_eq!(back, 2);
    }

    #[test]
    fn a_fast_wheel_spin_moves_one_tab_per_notch() {
        let mut w = TabWheel::default();
        let moved: i32 = (0..5).map(|_| w.turn(120)).sum();
        assert_eq!(moved, 5);
        // Windows may join a fast spin's notches into one message.
        assert_eq!(w.turn(360), 3);
        assert_eq!(w.turn(-120), -1);
        // A wheel notch right after a touchpad swipe still counts.
        let mut w = TabWheel::default();
        let _: i32 = (0..8).map(|_| w.turn(25)).sum();
        assert_eq!(w.turn(120), 1);
    }

    #[test]
    fn a_small_nudge_moves_no_tab() {
        let mut w = TabWheel::default();
        assert_eq!(w.turn(40) + w.turn(40), 0);
    }
}
