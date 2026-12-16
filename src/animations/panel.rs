//! The Animations tab, empty for now.

use crate::events::AppEvent;
use crate::i18n::tr;
use crate::layout::RectF;
use crate::panels::{Ctx, Panel, PanelId};
use crate::ui::hit::{Action, HitRegion};
use crate::ui::painter::{Align, Painter, TextStyle};

#[derive(Default)]
pub struct AnimationsPanel;

impl AnimationsPanel {
    pub fn new() -> Self {
        Self
    }
}

impl Panel for AnimationsPanel {
    fn id(&self) -> PanelId {
        PanelId::Animations
    }

    fn on_open(&mut self, _ctx: &mut Ctx) {}

    fn on_close(&mut self, _ctx: &mut Ctx) {}

    fn draw(&mut self, p: &mut Painter, area: RectF, _hits: &mut Vec<HitRegion>) {
        let theme = p.theme.clone();
        let mid = area.y + area.h / 2.0;
        p.icon(PanelId::Animations.glyph(), RectF { y: mid - 38.0, h: 26.0, ..area }, 20.0, theme.subtext);
        let st = TextStyle { size: 13.0, weight: 600, color: theme.subtext, align: Align::Center, ..TextStyle::default() };
        p.text(tr("Nothing here yet"), RectF { y: mid - 4.0, h: 20.0, ..area }, &st);
    }

    fn on_action(&mut self, _a: &Action, _ctx: &mut Ctx) -> bool {
        false
    }

    fn on_event(&mut self, _e: &AppEvent, _ctx: &mut Ctx) -> bool {
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_animations_tab_has_no_controls_yet() {
        let area = RectF { x: 0.0, y: 0.0, w: 528.0, h: 202.0 };
        let mut hits = Vec::new();
        crate::ui::painter::shot::take("animations", 528, 202, |p| {
            AnimationsPanel::new().draw(p, area, &mut hits);
        });
        assert!(hits.is_empty());
    }

    #[test]
    #[ignore = "a picture for the README"]
    fn picture_animations() {
        crate::ui::painter::shot::tab(PanelId::Animations, |p, area, hits| AnimationsPanel::new().draw(p, area, hits));
    }
}
