//! The row of panel tabs at the top of the expanded island.

use crate::i18n::tr;
use crate::layout::RectF;
use crate::panels::PanelId;
use crate::ui::hit::{Action, HitRegion};
use crate::config::Rgba;
use crate::ui::painter::{Align, Painter, TextStyle, mirror_x};

pub const TAB_ROW_HEIGHT: f32 = 40.0;
const TAB_SIZE: f32 = 32.0;
/// The room between a tab's content and the island's sides and bottom.
const PANEL_INSET: f32 = 16.0;
const TAB_GAP: f32 = 4.0;
/// The corners of the light around a tab's icon.
const TAB_LIGHT_R: f32 = 9.0;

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

/// The dot under tab `index`, at rest. `mirrored` is the island's whole width
/// where it is drawn mirrored (Hebrew): `full` leaves out a hanging notch's
/// shoulders, and the content is mirrored with them.
pub fn tab_dot_rect(full: RectF, tabs: usize, index: usize, mirrored: Option<f32>) -> RectF {
    let (left, step) = row(full, tabs);
    let y = full.y + (TAB_ROW_HEIGHT - TAB_SIZE) / 2.0 + 4.0 + TAB_SIZE - 6.0;
    let center = left + (index as f32 + 0.5) * step;
    let dot = RectF { x: center - 2.0, y, w: 4.0, h: 4.0 };
    mirrored.map_or(dot, |width| mirror_x(dot, width))
}

/// Draws tab icons centred in the top row (the active one bright; its dot is
/// the compositor's, see `tab_dot_rect`) and returns the remaining area.
pub fn draw_tabs(p: &mut Painter, full: RectF, order: &[PanelId], active: PanelId, hits: &mut Vec<HitRegion>) -> RectF {
    let (mut x, step) = row(full, order.len());
    let y = full.y + (TAB_ROW_HEIGHT - TAB_SIZE) / 2.0 + 4.0;
    let theme = p.theme.clone();
    for &id in order {
        let r = RectF { x, y, w: step, h: TAB_SIZE };
        let selected = id == active;
        let color = if selected { theme.text } else { theme.subtext };
        // The dot's room is below the icon, so the icon's middle is not the cell's.
        let icon = RectF { h: TAB_SIZE - 6.0, ..r };
        p.icon(id.glyph(), icon, 15.0, color);
        p.light_as(RectF { x: icon.x + 1.0, w: icon.w - 2.0, ..icon }, TAB_LIGHT_R);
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

/// How far a resting pointer may move (DIP): a hand is never quite still.
const STILL: f32 = 3.0;

/// What a move of the pointer means for the timer that opens a tab.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Rest {
    /// The pointer may have come to rest: the time runs from now on.
    Begins,
    /// As before.
    Goes,
    Ends,
}

/// Opens the tab the pointer rests on (#439): which one it waits for. A tab
/// that was under the pointer when another was opened by a click, a key or
/// the wheel doesn't count until the pointer has been off it, nor does the
/// one the island opened under.
#[derive(Default)]
pub struct TabRest {
    waits: Option<(PanelId, f32, f32)>,
    /// What is under the pointer, if it is a tab.
    under: Option<PanelId>,
    skip: Option<PanelId>,
    /// The first place the pointer is seen at is where it was all along.
    fresh: bool,
}

impl TabRest {
    /// The pointer is at (`x`, `y`), on `tab`.
    pub fn moved(&mut self, tab: Option<PanelId>, open: PanelId, x: f32, y: f32) -> Rest {
        self.under = tab;
        if std::mem::take(&mut self.fresh) {
            self.skip = tab;
        } else if tab != self.skip {
            self.skip = None;
        }
        let Some(id) = tab.filter(|t| *t != open && Some(*t) != self.skip) else {
            return if self.waits.take().is_some() { Rest::Ends } else { Rest::Goes };
        };
        if self.waits.is_some_and(|(was, wx, wy)| was == id && (x - wx).hypot(y - wy) <= STILL) {
            return Rest::Goes;
        }
        self.waits = Some((id, x, y));
        Rest::Begins
    }

    /// The time is up: the tab to open.
    pub fn done(&mut self) -> Option<PanelId> {
        self.waits.take().map(|(id, ..)| id)
    }

    /// Another tab was opened, by whatever.
    pub fn opened(&mut self) {
        self.waits = None;
        self.skip = self.under;
    }

    /// The island has opened, or a tab was dragged elsewhere.
    pub fn anew(&mut self) {
        *self = TabRest { fresh: true, ..TabRest::default() };
    }

    /// The pointer is off the island.
    pub fn left(&mut self) {
        *self = TabRest::default();
    }
}

/// The tab `step` away from `active` among `count`, wrapping around at the ends.
pub fn step_tab(active: usize, count: usize, step: i32) -> usize {
    if count == 0 {
        return 0;
    }
    let n = count as i128;
    ((active % count) as i128 + i128::from(step)).rem_euclid(n) as usize
}

#[cfg(test)]
mod tests {
    use super::*;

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
    fn one_wheel_notch_moves_one_tab_and_wraps_at_the_ends() {
        let mut w = TabWheel::default();
        assert_eq!(w.turn(120), 1);
        assert_eq!(step_tab(0, 5, 1), 1);
        assert_eq!(step_tab(4, 5, 1), 0);
        assert_eq!(step_tab(0, 5, -1), 4);
        assert_eq!(step_tab(3, 5, -1), 2);
        assert_eq!(step_tab(4, 5, 2), 1);
        assert_eq!(step_tab(1, 5, -3), 3);
        assert_eq!(step_tab(0, 1, 1), 0);
        assert_eq!(step_tab(0, 1, -1), 0);
        assert_eq!(step_tab(0, 0, 1), 0);
        assert_eq!(step_tab(0, 0, -1), 0);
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

    const A: PanelId = PanelId::Music;
    const B: PanelId = PanelId::Notes;
    const C: PanelId = PanelId::Tools;

    #[test]
    fn a_tab_opens_when_the_pointer_rests_on_it_not_when_it_passes() {
        let mut r = TabRest::default();
        assert_eq!(r.moved(None, A, 10.0, 90.0), Rest::Goes);
        // Passing over B on the way to C: the time begins anew with each step.
        assert_eq!(r.moved(Some(B), A, 40.0, 20.0), Rest::Begins);
        assert_eq!(r.moved(Some(B), A, 60.0, 20.0), Rest::Begins);
        assert_eq!(r.moved(Some(C), A, 80.0, 20.0), Rest::Begins);
        // At rest there, but for a hand that isn't quite still.
        assert_eq!(r.moved(Some(C), A, 81.0, 21.0), Rest::Goes);
        assert_eq!(r.moved(Some(C), A, 79.0, 19.0), Rest::Goes);
        assert_eq!(r.done(), Some(C));
        r.opened();
        assert_eq!(r.moved(Some(C), C, 80.0, 20.0), Rest::Goes, "it is open now");
        // Off the tabs before the time is up.
        assert_eq!(r.moved(Some(B), C, 50.0, 20.0), Rest::Begins);
        assert_eq!(r.moved(None, C, 50.0, 60.0), Rest::Ends);
        assert_eq!(r.done(), None);
    }

    #[test]
    fn a_pointer_that_was_there_already_opens_no_tab() {
        let mut r = TabRest::default();
        // The island opened under it.
        r.anew();
        assert_eq!(r.moved(Some(B), A, 40.0, 20.0), Rest::Goes);
        assert_eq!(r.moved(Some(B), A, 50.0, 20.0), Rest::Goes);
        assert_eq!(r.moved(Some(C), A, 80.0, 20.0), Rest::Begins, "on to another one");
        assert_eq!(r.moved(Some(B), A, 50.0, 20.0), Rest::Begins, "and back");
        // The wheel over the tabs went on to A while the pointer stays on B.
        r.opened();
        assert_eq!(r.done(), None);
        assert_eq!(r.moved(Some(B), A, 51.0, 20.0), Rest::Goes, "it doesn't go back to B");
        // Gone and come back, it counts again.
        r.left();
        assert_eq!(r.moved(Some(B), A, 51.0, 20.0), Rest::Begins);
    }

    #[test]
    fn a_small_nudge_moves_no_tab() {
        let mut w = TabWheel::default();
        assert_eq!(w.turn(40) + w.turn(40), 0);
    }

    #[test]
    fn the_dot_is_under_its_tab_and_mirrored_with_the_notchs_shoulders() {
        // A floating island, and a hanging one with shoulders of 12.
        for (x, w) in [(0.0, 400.0), (12.0, 376.0)] {
            let full = RectF { x, y: 0.0, w, h: 200.0 };
            let (left, step) = row(full, 5);
            for i in 0..5 {
                let middle = |r: RectF| r.x + r.w / 2.0;
                let tab = left + (i as f32 + 0.5) * step;
                assert!((middle(tab_dot_rect(full, 5, i, None)) - tab).abs() < 0.01);
                assert!((middle(tab_dot_rect(full, 5, i, Some(400.0))) - (400.0 - tab)).abs() < 0.01, "{x} {i}");
            }
        }
    }
}
