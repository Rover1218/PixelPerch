use windows::Win32::System::Diagnostics::Debug::MessageBeep;
use windows::Win32::UI::WindowsAndMessaging::MB_ICONINFORMATION;

use super::schedule;
use super::state::{WaterState, now_min};
use crate::config::{Rgba, WaterDays, WaterDisplayUnit, WaterPopupDetail, data_dir};
use crate::events::AppEvent;
use crate::i18n::{tr, trf};
use crate::layout::RectF;
use crate::panels::{Ctx, Panel, PanelId, StripIndicator};
use crate::popups::PopupKind;
use crate::ui::hit::{Action, HitRegion};
use crate::ui::painter::{Align, Painter, TextStyle};

const PAD: f32 = 18.0;
const GAP: f32 = 8.0;
const BTN_H: f32 = 30.0;
const BAR_H: f32 = 10.0;
const DUE_COLOR: Rgba = Rgba(0x4F, 0xC3, 0xF7, 0xFF);

const GLYPH_CUP: char = crate::ui::painter::Painter::WATER_CUP_GLYPH;
const GLYPH_DROP: char = '\u{E95E}';
const GLYPH_UNDO: char = '\u{E7A7}';
const GLYPH_SNOOZE: char = '\u{E823}';
const GLYPH_PAUSE: char = '\u{E769}';
const GLYPH_PLAY: char = '\u{E768}';

#[derive(Clone, Debug, PartialEq)]
pub enum WaterAction {
    AddMl(u32),
    Undo,
    Snooze,
    TogglePause,
    ResetToday,
}

pub struct WaterPanel {
    state: WaterState,
    popups: Vec<PopupKind>,
    file: std::path::PathBuf,
    // cached config
    enabled: bool,
    interval_min: u32,
    goal_ml: u32,
    cup_ml: u32,
    quick_add_ml: u32,
    active_start_hour: u8,
    active_end_hour: u8,
    active_days: WaterDays,
    snooze_min: u32,
    show_popup: bool,
    sound: bool,
    remind_after_goal: bool,
    display_unit: WaterDisplayUnit,
    popup_detail: WaterPopupDetail,
}

impl WaterPanel {
    pub fn new(tx: &crate::events::EventSender) -> Self {
        let file = data_dir().join("water.json");
        let state = WaterState::load(file.clone());
        let cfg = crate::config::parse(&std::fs::read_to_string(crate::config::config_path()).unwrap_or_default()).unwrap_or_default().water;
        let mut p = Self {
            state,
            popups: Vec::new(),
            file,
            enabled: cfg.enabled,
            interval_min: cfg.interval_min.clamp(15, 240),
            goal_ml: cfg.normalized_goal_ml(),
            cup_ml: cfg.cup_ml.clamp(50, 1000),
            quick_add_ml: cfg.quick_add_ml.clamp(50, 1000),
            active_start_hour: cfg.active_start_hour.min(23),
            active_end_hour: cfg.active_end_hour.min(23),
            active_days: cfg.active_days,
            snooze_min: cfg.snooze_min.clamp(5, 120),
            show_popup: cfg.show_popup,
            sound: cfg.sound,
            remind_after_goal: cfg.remind_after_goal,
            display_unit: cfg.display_unit,
            popup_detail: cfg.popup_detail,
        };
        if p.enabled {
            p.rearm_with_tx(tx);
        }
        p
    }

    fn sync_cfg(&mut self, ctx: &Ctx) {
        let c = &ctx.cfg.water;
        self.enabled = c.enabled;
        self.interval_min = c.interval_min.clamp(15, 240);
        self.goal_ml = c.normalized_goal_ml();
        self.cup_ml = c.cup_ml.clamp(50, 1000);
        self.quick_add_ml = c.quick_add_ml.clamp(50, 1000);
        self.active_start_hour = c.active_start_hour.min(23);
        self.active_end_hour = c.active_end_hour.min(23);
        self.active_days = c.active_days;
        self.snooze_min = c.snooze_min.clamp(5, 120);
        self.show_popup = c.show_popup;
        self.sound = c.sound;
        self.remind_after_goal = c.remind_after_goal;
        self.display_unit = c.display_unit;
        self.popup_detail = c.popup_detail;
    }

    fn cfg(&self) -> crate::config::WaterCfg {
        crate::config::WaterCfg {
            enabled: self.enabled,
            interval_min: self.interval_min,
            goal_ml: self.goal_ml,
            daily_goal_cups: (self.goal_ml / self.cup_ml.max(1)).max(1),
            cup_ml: self.cup_ml,
            quick_add_ml: self.quick_add_ml,
            active_start_hour: self.active_start_hour,
            active_end_hour: self.active_end_hour,
            active_days: self.active_days,
            snooze_min: self.snooze_min,
            show_popup: self.show_popup,
            sound: self.sound,
            remind_after_goal: self.remind_after_goal,
            display_unit: self.display_unit,
            popup_detail: self.popup_detail,
        }
    }

    fn save(&self) {
        self.state.save(&self.file);
    }

    fn rearm_with_tx(&mut self, tx: &crate::events::EventSender) {
        let cfg = self.cfg();
        let now = now_min();
        if cfg.enabled && !self.state.is_paused(now) {
            let next = match self.state.snoozed_until_min {
                Some(at) if at > now => Some(at),
                _ => match self.state.next_due_min {
                    Some(at) if at > now && self.state.snoozed_until_min.is_none() => Some(at),
                    _ => schedule::next_due(&cfg, now, self.state.last_drink_min),
                },
            };
            self.state.next_due_min = next;
            if let Some(at) = next {
                schedule::arm_at(tx, at);
            } else {
                schedule::disarm();
            }
        } else {
            if !cfg.enabled {
                self.state.next_due_min = None;
                self.state.clear_due();
            }
            schedule::disarm();
        }
        self.save();
    }

    fn rearm(&mut self, ctx: &Ctx) {
        self.rearm_with_tx(ctx.tx);
    }

    fn add_ml(&mut self, ctx: &Ctx, ml: u32) {
        let at = now_min();
        self.state.rollover(crate::calendar::dates::Day::from_number(at.div_euclid(crate::calendar::words::DAY_MIN)).number());
        self.state.drink(ml, at);
        self.state.next_due_min = None;
        self.rearm(ctx);
    }

    fn undo(&mut self, ctx: &Ctx) {
        self.state.undo_last();
        self.state.next_due_min = None;
        self.rearm(ctx);
    }

    fn snooze(&mut self, ctx: &Ctx) {
        let until = now_min() + self.snooze_min.clamp(5, 120) as i64;
        self.state.snooze(until);
        schedule::arm_at(ctx.tx, until);
        self.save();
    }

    fn toggle_pause(&mut self, ctx: &Ctx) {
        let now = now_min();
        if self.state.is_paused(now) {
            self.state.resume();
            self.state.next_due_min = None;
            self.rearm(ctx);
        } else {
            // pause for 2 hours by default
            self.state.pause_until(now + 120);
            self.rearm(ctx);
        }
    }

    fn reset_today(&mut self, ctx: &Ctx) {
        self.state.reset_today(crate::calendar::dates::Day::today().number());
        self.state.next_due_min = None;
        self.rearm(ctx);
    }

    fn popup_detail_text(&self) -> String {
        let goal = self.goal_ml;
        match self.popup_detail {
            WaterPopupDetail::Summary => trf(
                "{} / {} ml  •  {} / {} {}",
                &[&self.state.drank_ml, &goal, &self.state.cups, &((goal + self.cup_ml.max(1)-1) / self.cup_ml.max(1)), &tr("cups")],
            ),
            WaterPopupDetail::Remaining => {
                let rem = self.state.remaining_ml(goal);
                if rem == 0 { tr("Daily goal reached").into() } else { trf("{} ml left today", &[&rem]) }
            }
            WaterPopupDetail::Next => {
                match self.state.next_due_text(now_min()) {
                    Some(t) => trf("Next reminder: {}", &[&t]),
                    None => tr("Time for a glass of water").into(),
                }
            }
        }
    }

    fn on_due(&mut self, ctx: &Ctx) -> bool {
        self.sync_cfg(ctx);
        let cfg = self.cfg();
        let now = now_min();
        self.state.rollover(crate::calendar::dates::Day::from_number(now.div_euclid(crate::calendar::words::DAY_MIN)).number());
        if !cfg.enabled || self.state.is_paused(now) {
            return false;
        }
        if !self.remind_after_goal && self.state.drank_ml >= self.goal_ml {
            // schedule next day/start window check by pushing to next interval anyway
            let next = schedule::next_due(&cfg, now + 1, Some(now));
            self.state.next_due_min = next;
            if let Some(at) = next { schedule::arm_at(ctx.tx, at); }
            self.save();
            return false;
        }

        self.state.mark_due(now);
        if self.show_popup {
            self.popups.push(PopupKind::Water {
                title: tr("Time to drink water").into(),
                detail: self.popup_detail_text(),
            });
        }
        if self.sound {
            unsafe { let _ = MessageBeep(MB_ICONINFORMATION); }
        }
        let next = schedule::next_due(&cfg, now + 1, Some(now));
        self.state.next_due_min = next;
        if let Some(at) = next { schedule::arm_at(ctx.tx, at); }
        self.save();
        true
    }

    fn status_line(&self) -> String {
        let now = now_min();
        if !self.enabled { return tr("Water reminders are off").into(); }
        if self.state.is_paused(now) { return self.state.next_due_text(now).unwrap_or_else(|| tr("Paused").into()); }
        if self.state.is_due() { return tr("Time to drink water").into(); }
        match self.state.next_due_text(now) {
            Some(t) => trf("Next reminder: {}", &[&t]),
            None => tr("No reminder scheduled").into(),
        }
    }
}

impl Panel for WaterPanel {
    fn id(&self) -> PanelId { PanelId::Water }
    fn on_open(&mut self, ctx: &mut Ctx) {
        self.sync_cfg(ctx);
        self.state.rollover(crate::calendar::dates::Day::today().number());
        let c = Ctx { cfg: ctx.cfg, tx: ctx.tx, hwnd: ctx.hwnd, dev: ctx.dev };
        self.rearm(&c);
    }
    fn on_close(&mut self, _ctx: &mut Ctx) {}

    fn draw(&mut self, p: &mut Painter, area: RectF, hits: &mut Vec<HitRegion>) {
        let theme = p.theme.clone();
        let x = area.x + PAD;
        let mut y = area.y + PAD;
        let w = (area.w - PAD * 2.0).max(120.0);

        let title = TextStyle { size: 20.0, weight: 700, color: theme.text, ..TextStyle::default() };
        let sub = TextStyle { size: 11.5, color: theme.subtext, ..TextStyle::default() };
        p.icon(GLYPH_CUP, RectF { x, y, w: 22.0, h: 24.0 }, 14.0, DUE_COLOR);
        p.text(tr("Water"), RectF { x: x + 28.0, y, w: w - 28.0, h: 26.0 }, &title);
        y += 30.0;

        let goal = self.goal_ml;
        let prog = self.state.progress(goal);
        let pct = (prog * 100.0).round() as i32;
        let summary = match self.display_unit {
            WaterDisplayUnit::Ml => trf("{} / {} ml", &[&self.state.drank_ml, &goal]),
            WaterDisplayUnit::Cups => {
                let goal_cups = (goal + self.cup_ml.max(1) - 1) / self.cup_ml.max(1);
                trf("{} / {} {}", &[&self.state.cups, &goal_cups, &tr("cups")])
            }
            WaterDisplayUnit::Both => trf("{} / {} ml - {} {}", &[&self.state.drank_ml, &goal, &self.state.cups, &tr("cups")]),
        };
        p.text(&summary, RectF { x, y, w, h: 22.0 }, &TextStyle { size: 15.0, weight: 600, color: theme.text, ..TextStyle::default() });
        y += 24.0;

        // progress bar
        let bar = RectF { x, y, w, h: BAR_H };
        p.round_rect(bar, BAR_H / 2.0, Rgba(theme.text.0, theme.text.1, theme.text.2, 0x22));
        let fill_w = (w * prog).max(0.0).min(w);
        if fill_w > 1.0 { p.round_rect(RectF { w: fill_w, ..bar }, BAR_H / 2.0, DUE_COLOR); }
        y += BAR_H + 6.0;
        let rem = self.state.remaining_ml(goal);
        let detail = if rem == 0 { tr("Daily goal reached").into() } else { trf("{}% of daily goal - {} ml left", &[&pct, &rem]) };
        p.text(&detail, RectF { x, y, w, h: 18.0 }, &sub);
        y += 20.0;

        let status = self.status_line();
        let status_color = if self.state.is_due() { DUE_COLOR } else { theme.subtext };
        p.text(&status, RectF { x, y, w, h: 18.0 }, &TextStyle { size: 11.5, color: status_color, ..TextStyle::default() });
        y += 22.0;

        // quick add buttons
        let mut bx = x;
        let mut buttons: Vec<(RectF, String, WaterAction, bool)> = Vec::new();
        let b1 = trf("+{} ml", &[&self.cup_ml]);
        let b2 = trf("+{} ml", &[&self.quick_add_ml]);
        let bw1 = 86.0f32;
        let bw2 = 86.0f32;
        buttons.push((RectF { x: bx, y, w: bw1, h: BTN_H }, b1, WaterAction::AddMl(self.cup_ml), true));
        bx += bw1 + GAP;
        if self.quick_add_ml != self.cup_ml {
            buttons.push((RectF { x: bx, y, w: bw2, h: BTN_H }, b2, WaterAction::AddMl(self.quick_add_ml), true));
            bx += bw2 + GAP;
        }
        let snooze_label = trf("Snooze {}m", &[&self.snooze_min]);
        buttons.push((RectF { x: bx, y, w: 96.0, h: BTN_H }, snooze_label, WaterAction::Snooze, self.enabled));
        y += BTN_H + GAP;

        // second row
        let pause_label = if self.state.is_paused(now_min()) { tr("Resume").to_string() } else { tr("Pause 2h").to_string() };
        let undo_label = tr("Undo").to_string();
        let reset_label = tr("Reset today").to_string();
        let mut row2: Vec<(RectF, String, WaterAction, bool)> = Vec::new();
        let mut bx2 = x;
        row2.push((RectF { x: bx2, y, w: 86.0, h: BTN_H }, pause_label, WaterAction::TogglePause, self.enabled));
        bx2 += 86.0 + GAP;
        row2.push((RectF { x: bx2, y, w: 72.0, h: BTN_H }, undo_label, WaterAction::Undo, !self.state.history.is_empty()));
        bx2 += 72.0 + GAP;
        row2.push((RectF { x: bx2, y, w: 96.0, h: BTN_H }, reset_label, WaterAction::ResetToday, !self.state.history.is_empty() || self.state.drank_ml > 0));
        y += BTN_H + 10.0;

        for (rect, label, action, on) in buttons.into_iter().chain(row2.into_iter()) {
            let bg = if on { Rgba(theme.text.0, theme.text.1, theme.text.2, 0x1E) } else { Rgba(theme.text.0, theme.text.1, theme.text.2, 0x10) };
            let fg = if on { theme.text } else { theme.subtext };
            p.round_rect(rect, BTN_H / 2.0, bg);
            p.text(&label, RectF { x: rect.x + 8.0, y: rect.y, w: rect.w - 16.0, h: rect.h }, &TextStyle { size: 11.5, weight: 600, color: fg, align: Align::Center, ..TextStyle::default() });
            if on {
                hits.push(HitRegion { rect, action: Action::Water(action), drag: false });
            }
        }

        // recent entries
        p.text(tr("Recent drinks"), RectF { x, y, w, h: 16.0 }, &TextStyle { size: 11.0, weight: 600, color: theme.subtext, ..TextStyle::default() });
        y += 18.0;
        if self.state.history.is_empty() {
            p.text(tr("No drink logged today"), RectF { x, y, w, h: 18.0 }, &sub);
        } else {
            for e in self.state.history.iter().rev().take(3) {
                let t = crate::taskbar::clock::time_of(e.at_min.rem_euclid(crate::calendar::words::DAY_MIN) as u16);
                let line = trf("{} - {} ml", &[&t, &e.ml]);
                p.text(&line, RectF { x, y, w, h: 18.0 }, &TextStyle { size: 11.5, color: theme.text, ..TextStyle::default() });
                y += 18.0;
            }
        }
    }

    fn on_action(&mut self, a: &Action, ctx: &mut Ctx) -> bool {
        let Action::Water(a) = a else { return false };
        self.sync_cfg(ctx);
        match a.clone() {
            WaterAction::AddMl(ml) => self.add_ml(ctx, ml),
            WaterAction::Undo => self.undo(ctx),
            WaterAction::Snooze => self.snooze(ctx),
            WaterAction::TogglePause => self.toggle_pause(ctx),
            WaterAction::ResetToday => self.reset_today(ctx),
        }
        true
    }

    fn on_event(&mut self, e: &AppEvent, ctx: &mut Ctx) -> bool {
        match e {
            AppEvent::WaterDue => self.on_due(ctx),
            AppEvent::ConfigChanged => { self.sync_cfg(ctx); self.rearm(ctx); true }
            _ => false,
        }
    }

    fn take_popups(&mut self) -> Vec<PopupKind> { std::mem::take(&mut self.popups) }

    fn strip_indicator(&self) -> Option<StripIndicator> {
        let now = now_min();
        if self.enabled && self.state.is_due() && !self.state.is_paused(now) {
            Some(StripIndicator { glyph: GLYPH_CUP, color: DUE_COLOR, badge: None })
        } else { None }
    }
}

impl Drop for WaterPanel {
    fn drop(&mut self) { schedule::disarm(); }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn water_action_round_trip() {
        let a = Action::Water(WaterAction::AddMl(250));
        assert_eq!(a, Action::Water(WaterAction::AddMl(250)));
    }
}
