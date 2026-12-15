//! Settings' picker of the wallpaper sections the automatic change takes
//! pictures from: any of them, one at random each time.

use super::widgets::{self, INSET, Pointer, faint};
use crate::config::Config;
use crate::i18n::tr;
use crate::layout::RectF;
use crate::ui::painter::{Painter, TextStyle};
use crate::wallpaper::sources::{SECTIONS, Section};

/// What a press does here.
#[derive(Clone, Debug, PartialEq)]
pub enum WallHit {
    /// Takes the section in (true) or out.
    Section(Section, bool),
}

/// From the row's top to the first chip; chips' least width, height and gap.
const TOP: f32 = 60.0;
const CHIP_W: f32 = 150.0;
const CHIP_H: f32 = 42.0;
const GAP: f32 = 10.0;
const BOTTOM: f32 = 20.0;
const LINE_H: f32 = 20.0;

fn in_row(w: f32) -> usize {
    ((w - 2.0 * INSET + GAP) / (CHIP_W + GAP)).max(1.0) as usize
}

/// Chip number `i`, the chips sharing the card's width.
fn chip_at(r: RectF, top: f32, i: usize) -> RectF {
    let n = in_row(r.w);
    let w = (r.w - 2.0 * INSET - (n - 1) as f32 * GAP) / n as f32;
    RectF { x: r.x + INSET + (i % n) as f32 * (w + GAP), y: top + (i / n) as f32 * (CHIP_H + GAP), w, h: CHIP_H }
}

fn grid_h(count: usize, w: f32) -> f32 {
    if count == 0 { 0.0 } else { count.div_ceil(in_row(w)) as f32 * (CHIP_H + GAP) - GAP }
}

/// The sections to offer: the folder's only while there is a folder.
fn shown(cfg: &Config) -> Vec<(Section, &'static str, &'static str)> {
    SECTIONS.iter().copied().filter(|(s, ..)| *s != Section::Folder || !cfg.wallpapers.folder.trim().is_empty()).collect()
}

pub fn height(cfg: &Config, w: f32) -> f32 {
    TOP + grid_h(shown(cfg).len(), w) + GAP + LINE_H + BOTTOM
}

pub fn draw(p: &mut Painter, ptr: &Pointer, r: RectF, cfg: &Config, hits: &mut Vec<(RectF, WallHit)>) {
    let top = r.y + TOP;
    let list = shown(cfg);
    // What the island's switch shows too: the old single one counts as a list of one.
    let picked = cfg.wallpapers.selected();
    for (i, (s, _, name)) in list.iter().enumerate() {
        let chip = chip_at(r, top, i);
        let on = picked.contains(s);
        widgets::chip(p, ptr, chip, tr(name), None, on);
        hits.push((chip, WallHit::Section(*s, !on)));
    }
    let note = if picked.is_empty() {
        tr("None picked: the section the tab's switch is on")
    } else {
        tr("One of them at random each time")
    };
    let st = TextStyle { size: 12.0, color: faint(0x80), ..TextStyle::default() };
    p.text(note, RectF { x: r.x + INSET, y: top + grid_h(list.len(), r.w) + GAP, w: r.w - 2.0 * INSET, h: LINE_H }, &st);
}

/// `current` with `s` in or out, in the tab's order.
pub fn after(current: &[Section], s: Section, on: bool) -> Vec<Section> {
    let mut list: Vec<Section> = current.to_vec();
    if on && !list.contains(&s) {
        list.push(s);
    }
    if !on {
        list.retain(|x| *x != s);
    }
    SECTIONS.iter().map(|(x, ..)| *x).filter(|x| list.contains(x)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn picking_a_section_adds_it_once_and_keeps_the_tabs_order() {
        assert_eq!(after(&[], Section::Space, true), [Section::Space]);
        assert_eq!(after(&[Section::Space], Section::Space, true), [Section::Space]);
        assert_eq!(after(&[Section::Space], Section::Calm, true), [Section::Calm, Section::Space]);
        assert_eq!(after(&[Section::Calm, Section::Space], Section::Calm, false), [Section::Space]);
        assert_eq!(after(&[Section::Space], Section::Anime, false), [Section::Space]);
    }

    #[test]
    fn the_chips_stay_inside_the_card() {
        for w in [300.0, 640.0, 1200.0] {
            let r = RectF { x: 10.0, y: 20.0, w, h: 0.0 };
            for i in 0..10 {
                let chip = chip_at(r, 0.0, i);
                assert!(chip.x >= r.x && chip.x + chip.w <= r.x + w - INSET + 0.01, "{w} chip {i}");
            }
        }
    }
}
