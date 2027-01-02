//! Where the pieces of glass of Start and Search are, and what is in them
//! (pure; DIP from the window's corner).
//!
//! Start is a body of islands over a bar, which is on the dock's side: the
//! picture with the time, what plays now, the pins and what was opened
//! before, over the account, the search field and the round buttons. The
//! body turns into one large island for "All apps" and for what is found, and
//! the buttons grow into their menus.

use crate::layout::RectF;

/// Room around the pieces, for their springs.
pub const MARGIN: f32 = 16.0;
pub const GAP: f32 = 12.0;
pub const BAR: f32 = 48.0;
const START_W: f32 = 780.0;
const HERO_H: f32 = 150.0;
/// The narrow islands on the right: what plays, what was opened.
const ASIDE_W: f32 = 262.0;
/// Inside an island.
pub const PAD: f32 = 14.0;
pub const HEAD_H: f32 = 40.0;
pub const TILE_H: f32 = 94.0;
pub const COLS: usize = 5;
/// Search is a long bar in the middle of the screen, with round buttons
/// beside it and what it finds below.
const SPOT_W: f32 = 560.0;
pub const SPOT_H: f32 = 46.0;
const SPOT_GAP: f32 = 8.0;
/// How far down the screen it is.
const SPOT_DOWN: f32 = 0.2;
/// What was opened before, in one row under the bar.
pub const STRIP_H: f32 = 120.0;
pub const STRIP_HEAD: f32 = 28.0;
pub const STRIP_COLS: usize = 7;
const SPOT_PAD: f32 = 8.0;
const SPOT_ROWS: usize = 8;
const LEAST_ROWS: usize = 2;
const MOST_ROWS: usize = 3;
/// "Recently added", over its one row.
const NEW_HEAD: f32 = 24.0;
const MAIN_END: f32 = 10.0;
pub const RADIUS: f32 = 26.0;
/// A menu's and a card's corners.
pub const CARD_RADIUS: f32 = 22.0;
/// An open folder: so many apps beside one another, its name over them, and
/// how near it comes to the edge of the island it lies on.
const FOLDER_COLS: (usize, usize) = (3, 4);
pub const FOLDER_HEAD: f32 = 46.0;
const FOLDER_IN: f32 = 8.0;
/// So many of its apps show on a folder's tile.
pub const SMALL_ICONS: usize = 4;
/// This far from the middle of a pin a dragged one is meant to go onto it,
/// further out beside it (DIP).
const ONTO: f32 = 24.0;

/// The pieces of glass, the last in front.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Part {
    Hero,
    Now,
    Recent,
    Main,
    Field,
    Settings,
    Account,
    Power,
    /// The round buttons beside Search.
    Apps,
    Files,
    Pages,
    Menu,
}

/// An open folder of Start is in the piece of a button that only Search has:
/// one more would take memory whether there are folders or not.
pub const FOLDER: Part = Part::Pages;

pub const PARTS: usize = 12;

impl Part {
    pub const ALL: [Part; PARTS] = [Part::Hero, Part::Now, Part::Recent, Part::Main, Part::Field, Part::Settings, Part::Account, Part::Power, Part::Apps, Part::Files, Part::Pages, Part::Menu];

    pub fn index(self) -> usize {
        self as usize
    }
}

/// What the body shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Body {
    /// Start with its pins.
    Home,
    /// One island over all of it.
    One,
}

/// A piece's place and its corners.
pub type Place = (RectF, f32);

fn main_h(rows: usize) -> f32 {
    HEAD_H + rows as f32 * TILE_H + NEW_HEAD + MAIN_END
}

/// The size of Start's window, with `room` on the screen: three rows of apps,
/// of which the last can be what came lately.
pub fn start_size(room: (f32, f32)) -> (f32, f32) {
    let rows = MOST_ROWS;
    let whole = HERO_H + GAP + main_h(rows) + GAP + BAR;
    // On a small screen the picture goes before the pins do.
    let h = if whole <= room.1 { whole } else { (main_h(rows) + GAP + BAR).min(room.1) };
    (START_W.min(room.0) + 2.0 * MARGIN, h + 2.0 * MARGIN)
}

/// The size of Search's window on a screen this large: with room for all it
/// can find.
pub fn spot_size(screen: (f32, f32)) -> (f32, f32) {
    let rows = 2.0 * SPOT_PAD + SPOT_ROWS as f32 * crate::search::panel::DOCK_ROW_H;
    let h = (SPOT_H + SPOT_GAP + rows).min(screen.1 * (1.0 - SPOT_DOWN) - 2.0 * MARGIN);
    (SPOT_W.min(screen.0 - 4.0 * MARGIN) + 2.0 * MARGIN, h + 2.0 * MARGIN)
}

/// How far below the screen's top edge its window starts (DIP).
pub fn spot_down(screen_h: f32) -> f32 {
    screen_h * SPOT_DOWN - MARGIN
}

/// Search's pieces: `alone`, the bar takes all of the width (something is
/// typed, or a kind was chosen); `found` is how many results show, none for
/// what was opened before.
pub fn spot(size: (f32, f32), alone: bool, found: Option<usize>) -> Vec<(Part, Place)> {
    let all = RectF { x: MARGIN, y: MARGIN, w: size.0 - 2.0 * MARGIN, h: size.1 - 2.0 * MARGIN };
    let buttons = [Part::Apps, Part::Files, Part::Pages];
    let beside = if alone { 0.0 } else { buttons.len() as f32 * (SPOT_H + SPOT_GAP) };
    let field = RectF { w: all.w - beside, h: SPOT_H, ..all };
    let mut out = vec![(Part::Field, (field, SPOT_H / 2.0))];
    if !alone {
        for (i, part) in buttons.into_iter().enumerate() {
            let x = field.x + field.w + SPOT_GAP + i as f32 * (SPOT_H + SPOT_GAP);
            out.push((part, (RectF { x, y: all.y, w: SPOT_H, h: SPOT_H }, SPOT_H / 2.0)));
        }
    }
    let below = all.y + SPOT_H + SPOT_GAP;
    let h = match found {
        None => STRIP_H,
        // One line for the hint when nothing was found.
        Some(n) => 2.0 * SPOT_PAD + n.clamp(1, SPOT_ROWS) as f32 * crate::search::panel::DOCK_ROW_H,
    };
    let h = h.min(all.y + all.h - below);
    if h > crate::search::panel::DOCK_ROW_H {
        out.push((Part::Main, (RectF { y: below, h, ..all }, RADIUS)));
    }
    out
}

/// The rows in the island below Search.
pub fn spot_list(island: RectF) -> RectF {
    island.inset(SPOT_PAD)
}

/// The body and the bar of a window `size` large; the bar is on top for a
/// dock along the top.
pub fn split(size: (f32, f32), bar_first: bool) -> (RectF, RectF) {
    let all = RectF { x: MARGIN, y: MARGIN, w: size.0 - 2.0 * MARGIN, h: size.1 - 2.0 * MARGIN };
    let body_h = all.h - BAR - GAP;
    let (body_y, bar_y) = if bar_first { (all.y + BAR + GAP, all.y) } else { (all.y, all.y + body_h + GAP) };
    (RectF { y: body_y, h: body_h, ..all }, RectF { y: bar_y, h: BAR, ..all })
}

/// The islands of the body.
pub fn body(area: RectF, shows: Body) -> Vec<(Part, Place)> {
    if shows == Body::One {
        return vec![(Part::Main, (area, RADIUS))];
    }
    let hero = area.h >= HERO_H + GAP + main_h(LEAST_ROWS) - 1.0;
    let low = if hero { RectF { y: area.y + HERO_H + GAP, h: area.h - HERO_H - GAP, ..area } } else { area };
    let wide = area.w - ASIDE_W - GAP;
    let aside = area.x + wide + GAP;
    let mut out = Vec::new();
    if hero {
        out.push((Part::Hero, (RectF { w: wide, h: HERO_H, ..area }, RADIUS)));
        out.push((Part::Now, (RectF { x: aside, w: ASIDE_W, h: HERO_H, ..area }, RADIUS)));
    }
    out.push((Part::Recent, (RectF { x: aside, w: ASIDE_W, ..low }, RADIUS)));
    out.push((Part::Main, (RectF { w: wide, ..low }, RADIUS)));
    out
}

/// The bar of Start.
pub fn bar(area: RectF) -> Vec<(Part, Place)> {
    let round = |x: f32| (RectF { x, w: BAR, ..area }, BAR / 2.0);
    let power = area.x + area.w - BAR;
    let settings = power - GAP - BAR;
    let field = area.x + BAR + GAP;
    vec![
        (Part::Field, (RectF { x: field, w: settings - GAP - field, ..area }, BAR / 2.0)),
        (Part::Settings, round(settings)),
        (Part::Account, round(area.x)),
        (Part::Power, round(power)),
    ]
}

/// A round button of the bar grown into a card `size` large: into the body,
/// from its own corner. `right`: it is at the right end.
pub fn grown(area: RectF, size: (f32, f32), right: bool, bar_first: bool) -> RectF {
    let x = if right { area.x + area.w - size.0 } else { area.x };
    let y = if bar_first { area.y } else { area.y + area.h - size.1 };
    RectF { x, y, w: size.0, h: size.1 }
}

/// The part of an island below its heading, inside its padding.
pub fn below_head(island: RectF) -> RectF {
    RectF { x: island.x + PAD, y: island.y + HEAD_H, w: island.w - 2.0 * PAD, h: island.h - HEAD_H - MAIN_END }
}

/// The pins on view: whole rows only.
pub fn grid(island: RectF) -> RectF {
    let r = below_head(island);
    RectF { h: ((r.h + 0.5) / TILE_H).floor().max(1.0) * TILE_H, ..r }
}

/// Room for what came lately under so many pins: its heading and its row;
/// none where the pins fill the island.
pub fn new_row(island: RectF, pins: usize) -> Option<(RectF, RectF)> {
    let r = below_head(island);
    let y = r.y + pins.div_ceil(COLS).max(1) as f32 * TILE_H;
    let row = RectF { y: y + NEW_HEAD, h: TILE_H, ..r };
    (row.y + row.h <= r.y + r.h + 0.5).then_some((RectF { y, h: NEW_HEAD, ..r }, row))
}

/// The place of pin `i` in the whole grid of `cols`, before it is scrolled.
pub fn tile(grid: RectF, i: usize, cols: usize) -> RectF {
    let w = grid.w / cols as f32;
    RectF { x: grid.x + (i % cols) as f32 * w, y: grid.y + (i / cols) as f32 * TILE_H, w, h: TILE_H }
}

/// How tall all the pins are.
pub fn grid_content(pins: usize, cols: usize) -> f32 {
    pins.div_ceil(cols) as f32 * TILE_H
}

/// Which place in the grid of `cols` a pin dragged to `at` takes, of `n`.
pub fn slot_at(grid: RectF, cols: usize, scroll: f32, at: (f32, f32), n: usize) -> usize {
    let w = grid.w / cols as f32;
    let col = (((at.0 - grid.x) / w).floor().max(0.0) as usize).min(cols - 1);
    let row = ((at.1 - grid.y + scroll) / TILE_H).floor().max(0.0) as usize;
    (row * cols + col).min(n.saturating_sub(1))
}

/// What an app that is dragged over the pins does there.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Over {
    /// It takes this place, and the others make room.
    Place(usize),
    /// Let go, it is in a folder with what is at this place.
    Onto(usize),
    /// Nothing yet.
    Stay,
}

/// The same for one that has place `from` of `n` now. The others make room
/// once it is past the middle of one, as they would at once if nothing could
/// be put onto them: a pin that steps aside is never reached. Where the
/// pointer `rests` it is clear what is meant.
pub fn over(grid: RectF, scroll: f32, at: (f32, f32), n: usize, from: usize, rests: bool) -> Over {
    let to = slot_at(grid, COLS, scroll, at, n);
    if to == from {
        return Over::Stay;
    }
    let r = tile(grid, to, COLS);
    let r = RectF { y: r.y - scroll, ..r };
    let aside = at.0 - r.x - r.w / 2.0;
    let past = if to > from { aside > ONTO } else { aside < -ONTO };
    // After the last, beside them all, or over a row that is scrolled away.
    if past || !r.contains(at.0, at.1) || !grid.contains(at.0, at.1) {
        Over::Place(to)
    } else if !rests {
        Over::Stay
    } else if aside.abs() <= ONTO {
        Over::Onto(to)
    } else {
        Over::Place(to)
    }
}

/// How many apps stand beside one another in an open folder.
pub fn folder_cols(apps: usize) -> usize {
    apps.clamp(FOLDER_COLS.0, FOLDER_COLS.1)
}

/// An open folder with so many `apps`: over the island of the pins, as near
/// to its tile (`from`) as fits. Its apps are as far apart as the pins.
pub fn folder(island: RectF, from: RectF, apps: usize) -> RectF {
    let cols = folder_cols(apps);
    let most = ((island.h - 2.0 * FOLDER_IN - FOLDER_HEAD - MAIN_END) / TILE_H).floor().max(1.0) as usize;
    let w = cols as f32 * grid(island).w / COLS as f32 + 2.0 * PAD;
    let h = FOLDER_HEAD + apps.div_ceil(cols).clamp(1, most) as f32 * TILE_H + MAIN_END;
    let place = |middle: f32, size: f32, start: f32, room: f32| (middle - size / 2.0).min(start + room - FOLDER_IN - size).max(start + FOLDER_IN).round();
    RectF { x: place(from.x + from.w / 2.0, w, island.x, island.w), y: place(from.y + from.h / 2.0, h, island.y, island.h), w, h }
}

/// The apps in an open folder.
pub fn folder_grid(r: RectF) -> RectF {
    RectF { x: r.x + PAD, y: r.y + FOLDER_HEAD, w: r.w - 2.0 * PAD, h: r.h - FOLDER_HEAD - MAIN_END }
}

/// The small picture of app `i` on a folder's tile: two by two.
pub fn small_icon(plate: RectF, i: usize) -> RectF {
    let (side, gap) = (plate.w * 0.31, plate.w * 0.07);
    let at = |k: usize| (plate.w - 2.0 * side - gap) / 2.0 + k as f32 * (side + gap);
    RectF { x: plate.x + at(i % 2), y: plate.y + at(i / 2), w: side, h: side }
}

/// A menu `size` large with its corner near `at`, kept inside the window.
pub fn menu_at(at: (f32, f32), size: (f32, f32), whole: (f32, f32)) -> RectF {
    let place = |at: f32, size: f32, whole: f32| at.min(whole - MARGIN - size).max(MARGIN);
    RectF { x: place(at.0, size.0, whole.0), y: place(at.1, size.1, whole.1), w: size.0, h: size.1 }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Way {
    Up,
    Down,
    Left,
    Right,
}

/// What an arrow key goes to from `from`: the closest row that way, and in it
/// what is straightest ahead. Sideways only within the same row.
pub fn nearest(rects: &[RectF], from: RectF, way: Way) -> Option<usize> {
    /// Rows this close together count as one.
    const SAME_ROW: f32 = 20.0;
    let middle = |r: &RectF| (r.x + r.w / 2.0, r.y + r.h / 2.0);
    let here = middle(&from);
    let look = |r: &RectF| {
        let there = middle(r);
        let (along, across) = match way {
            Way::Up => (from.y - (r.y + r.h), (there.0 - here.0).abs()),
            Way::Down => (r.y - (from.y + from.h), (there.0 - here.0).abs()),
            Way::Left => (from.x - (r.x + r.w), (there.1 - here.1).abs()),
            Way::Right => (r.x - (from.x + from.w), (there.1 - here.1).abs()),
        };
        let aside = matches!(way, Way::Left | Way::Right) && across >= (r.h + from.h) / 2.0;
        // Touching edges may overlap by a rounding.
        (along > -1.0 && !aside).then_some((along.max(0.0), across))
    };
    let all: Vec<(usize, (f32, f32))> = rects.iter().enumerate().filter_map(|(i, r)| Some((i, look(r)?))).collect();
    let closest = all.iter().map(|(_, (along, _))| *along).min_by(f32::total_cmp)?;
    all.iter().filter(|(_, (along, _))| *along <= closest + SAME_ROW).min_by(|a, b| a.1.1.total_cmp(&b.1.1)).map(|(i, _)| *i)
}

#[cfg(test)]
mod tests {
    use super::*;

    const ROOM: (f32, f32) = (1500.0, 900.0);

    fn inside(r: RectF, outer: RectF) -> bool {
        r.x >= outer.x - 0.01 && r.y >= outer.y - 0.01 && r.x + r.w <= outer.x + outer.w + 0.01 && r.y + r.h <= outer.y + outer.h + 0.01
    }

    fn apart(all: &[(Part, Place)]) -> bool {
        let touch = |a: RectF, b: RectF| a.x < b.x + b.w && b.x < a.x + a.w && a.y < b.y + b.h && b.y < a.y + a.h;
        all.iter().enumerate().all(|(i, a)| all[i + 1..].iter().all(|b| !touch(a.1.0, b.1.0)))
    }

    #[test]
    fn the_islands_stand_apart_and_inside_on_every_side_of_the_screen() {
        for bar_first in [false, true] {
            let size = start_size(ROOM);
            let (b, line) = split(size, bar_first);
            let whole = RectF { x: MARGIN, y: MARGIN, w: size.0 - 2.0 * MARGIN, h: size.1 - 2.0 * MARGIN };
            let mut all = body(b, Body::Home);
            all.extend(bar(line));
            assert_eq!(all.len(), 8);
            assert!(apart(&all), "{all:?}");
            assert!(all.iter().all(|(_, (r, _))| inside(*r, whole)));
            // The bar is on the dock's side.
            assert_eq!(line.y < b.y, bar_first);
            assert_eq!(body(b, Body::One), [(Part::Main, (b, RADIUS))]);
        }
        assert_eq!(Part::ALL.iter().map(|p| p.index()).collect::<Vec<_>>(), (0..PARTS).collect::<Vec<_>>());
    }

    #[test]
    fn the_search_bar_grows_over_its_buttons_and_with_what_it_finds() {
        let size = spot_size((1707.0, 1067.0));
        let at = |all: &[(Part, Place)], p: Part| all.iter().find(|(q, _)| *q == p).map(|(_, (r, _))| *r);
        let idle = spot(size, false, None);
        let typed = spot(size, true, Some(3));
        assert!(apart(&idle) && apart(&typed));
        assert!(at(&idle, Part::Files).is_some() && at(&typed, Part::Files).is_none());
        assert_eq!(at(&typed, Part::Field).unwrap().w, SPOT_W);
        assert!(at(&idle, Part::Field).unwrap().w < SPOT_W - 2.0 * SPOT_H);
        let h = |n| at(&spot(size, true, Some(n)), Part::Main).unwrap().h;
        assert!(h(5) > h(3) && h(8) == h(14), "more than eight scroll");
        let main = at(&spot(size, true, Some(20)), Part::Main).unwrap();
        assert!(main.y + main.h <= size.1 - MARGIN + 0.01);
        // A small screen: 768 px high at 150 %.
        let small = spot_size((910.0, 512.0));
        assert!(small.1 + spot_down(512.0) <= 512.0, "{small:?}");
    }

    #[test]
    fn three_rows_of_pins_fit_and_more_scroll() {
        let size = start_size(ROOM);
        let main = body(split(size, false).0, Body::Home).iter().find(|(p, _)| *p == Part::Main).unwrap().1.0;
        assert_eq!(grid(main).h, 3.0 * TILE_H);
        assert!(grid_content(60, COLS) > grid(main).h);
        // Under two rows of pins is room for what came lately, not under three.
        let (head, row) = new_row(main, 10).unwrap();
        assert_eq!(head.y, grid(main).y + 2.0 * TILE_H);
        assert!(row.y + row.h <= main.y + main.h);
        assert!(new_row(main, 2).unwrap().1.y < row.y && new_row(main, 11).is_none());
    }

    #[test]
    fn on_a_small_screen_the_picture_goes_and_the_pins_stay() {
        // 768 px high at 150 %.
        let room = (1366.0 / 1.5 - 24.0, 768.0 / 1.5 - 80.0);
        let size = start_size(room);
        assert!(size.1 <= room.1 + 2.0 * MARGIN && size.0 <= room.0 + 2.0 * MARGIN);
        let all = body(split(size, false).0, Body::Home);
        assert!(all.iter().all(|(p, _)| *p != Part::Hero));
        let main = all.iter().find(|(p, _)| *p == Part::Main).unwrap().1.0;
        assert!(grid(main).h >= 2.0 * TILE_H);
    }

    #[test]
    fn a_button_grows_into_the_body_from_its_own_corner() {
        let (_, line) = split(start_size(ROOM), false);
        let r = grown(line, (300.0, 400.0), true, false);
        assert_eq!((r.x + r.w, r.y + r.h), (line.x + line.w, line.y + line.h));
        let r = grown(line, (300.0, 400.0), false, true);
        assert_eq!((r.x, r.y), (line.x, line.y));
    }

    #[test]
    fn a_dragged_pin_takes_the_place_it_is_over() {
        let grid = RectF { x: 20.0, y: 100.0, w: 500.0, h: 3.0 * TILE_H };
        let at = |scroll, x, y, n| slot_at(grid, COLS, scroll, (x, y), n);
        assert_eq!(at(0.0, 25.0, 110.0, 10), 0);
        assert_eq!(at(0.0, 325.0, 200.0, 10), 8);
        assert_eq!(at(0.0, 500.0, 340.0, 10), 9, "after the last is the last");
        assert_eq!(at(TILE_H, 25.0, 110.0, 30), 5, "scrolled by a row");
        assert_eq!(at(0.0, -50.0, 20.0, 10), 0);
        assert_eq!(slot_at(grid, 4, 0.0, (400.0, 200.0), 10), 7, "a folder has four beside one another");
    }

    #[test]
    fn a_pin_steps_aside_only_once_it_is_passed() {
        // Tiles are 100 wide: the middle of the second is at 170.
        let grid = RectF { x: 20.0, y: 100.0, w: 500.0, h: 3.0 * TILE_H };
        let go = |x: f32, from, rests| over(grid, 0.0, (x, 130.0), 8, from, rests);
        assert_eq!(go(60.0, 0, true), Over::Stay, "its own place");
        // From the left: nothing until past the middle.
        assert_eq!([125.0, 170.0, 190.0].map(|x| go(x, 0, false)), [Over::Stay; 3]);
        assert_eq!(go(200.0, 0, false), Over::Place(1));
        // And from the right the same way round.
        assert_eq!([215.0, 170.0, 150.0].map(|x| go(x, 2, false)), [Over::Stay; 3]);
        assert_eq!(go(140.0, 2, false), Over::Place(1));
        // Resting says what is meant: onto it, or to its place.
        assert_eq!(go(170.0, 0, true), Over::Onto(1));
        assert_eq!((go(125.0, 0, true), go(215.0, 2, true)), (Over::Place(1), Over::Place(1)));
    }

    #[test]
    fn beside_the_pins_and_after_the_last_it_goes_at_once() {
        let grid = RectF { x: 20.0, y: 100.0, w: 500.0, h: 3.0 * TILE_H };
        assert_eq!(over(grid, 0.0, (450.0, 200.0), 8, 2, true), Over::Place(7), "after the last one nothing is under it");
        assert_eq!(over(grid, 0.0, (5.0, 130.0), 8, 2, true), Over::Place(0));
        assert_eq!(over(grid, 0.0, (170.0, 100.0 + 3.5 * TILE_H), 30, 0, true), Over::Place(16), "onto nothing that doesn't show");
        // Scrolled by a row, the second row is where the first was.
        assert_eq!(over(grid, TILE_H, (170.0, 130.0), 30, 0, true), Over::Onto(6));
    }

    #[test]
    fn an_open_folder_lies_on_the_pins_near_its_tile() {
        for room in [ROOM, (1366.0 / 1.5 - 24.0, 768.0 / 1.5 - 80.0)] {
            let main = body(split(start_size(room), false).0, Body::Home).iter().find(|(p, _)| *p == Part::Main).unwrap().1.0;
            for i in [0, 4, 7] {
                for n in [2, 4, 5, 40] {
                    let from = tile(grid(main), i, COLS);
                    let r = folder(main, from, n);
                    assert!(inside(r, main), "{n} apps at {i}: {r:?} in {main:?}");
                    let g = folder_grid(r);
                    assert!(inside(g, r) && (g.h / TILE_H).fract() < 0.01, "whole rows");
                    assert!((g.w / folder_cols(n) as f32 - from.w).abs() < 0.01, "as far apart as the pins");
                }
            }
            let (left, right) = (folder(main, tile(grid(main), 0, COLS), 2), folder(main, tile(grid(main), 4, COLS), 2));
            assert!(left.x < right.x);
            // As many rows as there have to be, until they scroll.
            let h = |n| folder(main, main, n).h;
            assert!(h(4) == h(2) && h(5) > h(4) && h(40) == h(100));
        }
    }

    #[test]
    fn four_small_icons_stand_apart_on_a_tile() {
        let plate = RectF { x: 10.0, y: 20.0, w: 58.0, h: 58.0 };
        let all: Vec<RectF> = (0..SMALL_ICONS).map(|i| small_icon(plate, i)).collect();
        assert!(all.iter().all(|r| inside(*r, plate)));
        assert!(all[0].x + all[0].w < all[1].x && all[0].y + all[0].h < all[2].y);
        assert!((all[0].x - plate.x - (plate.x + plate.w - all[3].x - all[3].w)).abs() < 0.01, "in the middle");
    }

    #[test]
    fn a_menu_stays_inside() {
        let whole = (640.0, 500.0);
        assert_eq!(menu_at((100.0, 100.0), (220.0, 200.0), whole), RectF { x: 100.0, y: 100.0, w: 220.0, h: 200.0 });
        assert_eq!(menu_at((600.0, 480.0), (220.0, 200.0), whole), RectF { x: 404.0, y: 284.0, w: 220.0, h: 200.0 });
        assert_eq!(menu_at((-5.0, 2.0), (220.0, 200.0), whole), RectF { x: MARGIN, y: MARGIN, w: 220.0, h: 200.0 });
    }

    #[test]
    fn arrows_go_to_the_nearest_that_way() {
        let grid = RectF { x: 20.0, y: 100.0, w: 500.0, h: 3.0 * TILE_H };
        let mut all: Vec<RectF> = (0..8).map(|i| tile(grid, i, COLS)).collect();
        // A wide row below the pins, and a button at the right end.
        all.push(RectF { x: 20.0, y: 320.0, w: 290.0, h: 34.0 });
        all.push(RectF { x: 460.0, y: 420.0, w: 40.0, h: 40.0 });
        let go = |from: usize, way| nearest(&all, all[from], way);
        assert_eq!(go(0, Way::Right), Some(1));
        assert_eq!(go(1, Way::Down), Some(6));
        assert_eq!(go(6, Way::Up), Some(1));
        assert_eq!(go(6, Way::Down), Some(8));
        assert_eq!(go(0, Way::Up), None);
        assert_eq!(go(0, Way::Left), None);
        assert_eq!(go(4, Way::Right), None, "not down to what is further right");
        assert_eq!(go(4, Way::Down), Some(7), "nothing right below: the closest one");
        assert_eq!(go(8, Way::Down), Some(9));
    }
}
