//! The Animations tab: sections of effects for the island and Windows,
//! starting with how windows open and close.

use crate::config::{Rgba, WindowClose};
use crate::events::AppEvent;
use crate::i18n::tr;
use crate::layout::RectF;
use crate::panels::{Ctx, Panel, PanelId};
use crate::settings::edit::{save_key, toml_string};
use crate::ui::hit::{Action, HitRegion};
use crate::ui::painter::{Painter, TextStyle};

const HEAD_H: f32 = 24.0;
const CARD_H: f32 = 108.0;
const CARD_R: f32 = 16.0;
const GAP: f32 = 10.0;
const PAD: f32 = 14.0;
const ICON: f32 = 28.0;
const SECTION_GAP: f32 = 18.0;

/// A click on one of the tab's cards.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AnimAction {
    /// Close windows the chosen way.
    WindowClose(WindowClose),
}

/// One option in a section, drawn as a card beside the others.
struct Choice {
    title: &'static str,
    desc: &'static str,
    value: WindowClose,
}

struct Section {
    title: &'static str,
    cards: &'static [Choice],
}

/// The sections of the tab. Dock and app-opening animations join this list.
const SECTIONS: &[Section] = &[Section {
    title: k!("App windows"),
    cards: &[
        Choice {
            title: k!("From Windows"),
            desc: k!("Does nothing: leaves windows as Windows draws them"),
            value: WindowClose::Windows,
        },
        Choice {
            title: k!("Closing windows"),
            desc: k!("Aladdin effect: the window bends as it closes"),
            value: WindowClose::Aladdin,
        },
    ],
}];

#[derive(Default)]
pub struct AnimationsPanel {
    window_close: WindowClose,
}

impl AnimationsPanel {
    pub fn new() -> Self {
        Self::default()
    }

    /// Chooses how windows close and keeps it in the config.
    fn choose(&mut self, value: WindowClose) {
        if self.window_close == value {
            return;
        }
        match save_key("animations", "window_close", &toml_string(value.name())) {
            Ok(cfg) => self.window_close = cfg.animations.window_close,
            Err(e) => crate::log::debug(&format!("animations: {e}")),
        }
    }
}

/// One row of cards at `y`, sharing the area's width.
fn row(area: RectF, y: f32, count: usize) -> Vec<RectF> {
    let n = count.max(1) as f32;
    let w = (area.w - GAP * (n - 1.0)) / n;
    (0..count)
        .map(|i| RectF { x: area.x + i as f32 * (w + GAP), y, w, h: CARD_H })
        .collect()
}

fn faint(c: Rgba, a: u8) -> Rgba {
    Rgba(c.0, c.1, c.2, a)
}

/// A small window outline for a card's icon.
fn draw_window(p: &mut Painter, r: RectF, color: Rgba) {
    let w = RectF { x: r.x + 6.0, y: r.y + 7.0, w: r.w - 12.0, h: r.h - 14.0 };
    p.round_rect_stroke(w, 2.5, 1.4, color);
    p.round_rect(RectF { x: w.x + 3.0, y: w.y + 4.0, w: w.w - 6.0, h: 1.0 }, 0.5, color);
}

fn draw_card(p: &mut Painter, r: RectF, card: &Choice, chosen: bool) {
    let theme = p.theme.clone();
    let fill = if chosen { 0x1E } else { 0x12 };
    p.round_rect(r, CARD_R, faint(theme.text, fill));
    if chosen {
        p.round_rect_stroke(r, CARD_R, 1.5, faint(theme.accent, 0xCC));
    } else {
        p.round_rect_stroke(r, CARD_R, 1.0, faint(theme.text, 0x1C));
    }
    let icon = RectF { x: r.x + PAD, y: r.y + PAD, w: ICON, h: ICON };
    p.round_rect(icon, 8.0, faint(theme.text, 0x14));
    draw_window(p, icon, theme.text);
    let title_st = TextStyle { size: 14.0, weight: 700, color: theme.text, ..TextStyle::default() };
    let title_x = icon.x + icon.w + 10.0;
    let title_w = r.x + r.w - PAD - title_x - if chosen { 14.0 } else { 0.0 };
    p.text(tr(card.title), RectF { x: title_x, y: r.y + PAD - 1.0, w: title_w, h: 22.0 }, &title_st);
    if chosen {
        p.circle(r.x + r.w - PAD - 4.0, r.y + PAD + 9.0, 4.0, theme.accent);
    }
    let desc_st = TextStyle { size: 11.5, color: theme.subtext, ellipsis: false, ..TextStyle::default() };
    p.text(
        tr(card.desc),
        RectF { x: r.x + PAD, y: r.y + PAD + ICON + 8.0, w: r.w - 2.0 * PAD, h: 38.0 },
        &desc_st,
    );
}

/// The cards of a section, in order.
fn cards_of(section: &Section) -> &'static [Choice] {
    section.cards
}

impl Panel for AnimationsPanel {
    fn id(&self) -> PanelId {
        PanelId::Animations
    }

    fn on_open(&mut self, ctx: &mut Ctx) {
        self.window_close = ctx.cfg.animations.window_close;
    }

    fn on_close(&mut self, _ctx: &mut Ctx) {}

    fn draw(&mut self, p: &mut Painter, area: RectF, hits: &mut Vec<HitRegion>) {
        let theme = p.theme.clone();
        let head_st = TextStyle { size: 12.5, weight: 700, color: theme.subtext, ..TextStyle::default() };
        let mut y = area.y;
        for section in SECTIONS {
            p.text(tr(section.title), RectF { x: area.x, y, w: area.w, h: HEAD_H - 4.0 }, &head_st);
            y += HEAD_H;
            for (r, card) in row(area, y, cards_of(section).len()).iter().zip(cards_of(section)) {
                let chosen = card.value == self.window_close;
                draw_card(p, *r, card, chosen);
                hits.push(HitRegion {
                    rect: *r,
                    action: Action::Anim(AnimAction::WindowClose(card.value)),
                    drag: false,
                });
            }
            y += CARD_H + SECTION_GAP;
        }
    }

    fn on_action(&mut self, a: &Action, _ctx: &mut Ctx) -> bool {
        let Action::Anim(AnimAction::WindowClose(value)) = a else { return false };
        self.choose(*value);
        true
    }

    fn on_event(&mut self, _e: &AppEvent, _ctx: &mut Ctx) -> bool {
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_window_cards_share_a_row_and_fit() {
        let area = RectF { x: 0.0, y: 0.0, w: 464.0, h: 198.0 };
        let cards = row(area, area.y + HEAD_H, SECTIONS[0].cards.len());
        assert_eq!(cards.len(), 2);
        assert_eq!(cards[0].y, cards[1].y);
        assert!(cards[0].x + cards[0].w < cards[1].x);
        for c in &cards {
            assert!(c.x >= area.x && c.x + c.w <= area.x + area.w + 0.01);
            assert!(c.y + c.h <= area.y + area.h);
        }
        assert_eq!(SECTIONS[0].cards[0].value, WindowClose::Windows);
        assert_eq!(SECTIONS[0].cards[1].value, WindowClose::Aladdin);
    }

    #[test]
    fn each_card_is_a_click_that_picks_its_close_style() {
        let area = RectF { x: 0.0, y: 0.0, w: 528.0, h: 202.0 };
        let mut hits = Vec::new();
        crate::ui::painter::shot::take("animations", 528, 202, |p| {
            AnimationsPanel::new().draw(p, area, &mut hits);
        });
        assert_eq!(hits.len(), 2);
        let actions: Vec<Action> = hits.iter().map(|h| h.action.clone()).collect();
        assert_eq!(actions[0], Action::Anim(AnimAction::WindowClose(WindowClose::Windows)));
        assert_eq!(actions[1], Action::Anim(AnimAction::WindowClose(WindowClose::Aladdin)));
        // The pointer on the second card lands on Aladdin's card.
        let r = hits[1].rect;
        assert_eq!(
            crate::ui::hit::hit_test(&hits, r.x + r.w / 2.0, r.y + r.h / 2.0).map(|h| h.action.clone()),
            Some(Action::Anim(AnimAction::WindowClose(WindowClose::Aladdin)))
        );
    }

    #[test]
    #[ignore = "a picture for the README"]
    fn picture_animations() {
        crate::ui::painter::shot::tab(PanelId::Animations, |p, area, hits| AnimationsPanel::new().draw(p, area, hits));
    }
}
