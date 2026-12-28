use std::path::PathBuf;

use windows::Win32::System::Diagnostics::Debug::MessageBeep;
use windows::Win32::UI::WindowsAndMessaging::MB_ICONINFORMATION;

use super::schedule;
use super::state::{HabitDays, HabitItem, HabitKind, HabitsFile, now_min, slot_key};
use crate::calendar::words::DAY_MIN;
use crate::config::{Rgba, data_dir};
use crate::events::AppEvent;
use crate::i18n::{tr, trf};
use crate::layout::RectF;
use crate::panels::{Ctx, Panel, PanelId, StripIndicator};
use crate::popups::PopupKind;
use crate::ui::field::Field;
use crate::ui::hit::{Action, HitRegion};
use crate::ui::painter::{Align, Painter, TextStyle};

const PAD: f32 = 16.0;
const GAP: f32 = 8.0;
const ROW_H: f32 = 28.0;
const BTN_H: f32 = 28.0;
const DUE_COLOR: Rgba = Rgba(0xFF, 0xB3, 0x5C, 0xFF);

#[derive(Clone, Debug, PartialEq)]
pub enum HabitsAction {
    FocusName,
    Add(HabitKind),
    Select(usize),
    MarkDone(usize),
    Snooze(usize),
    ToggleEnabled(usize),
    Delete(usize),
    AddTime(usize),
    RemoveTime(usize),
    CycleDays(usize),
}

pub struct HabitsPanel {
    file_path: PathBuf,
    data: HabitsFile,
    field: Field,
    selected: Option<usize>,
    popups: Vec<PopupKind>,
    cfg_enabled: bool,
    cfg_popup: bool,
    cfg_sound: bool,
    cfg_snooze: u32,
    cfg_strip: bool,
}

impl HabitsPanel {
    pub fn new(tx: &crate::events::EventSender) -> Self {
        let file_path = data_dir().join("habits.json");
        let data = HabitsFile::load(file_path.clone());
        let cfg = crate::config::parse(&std::fs::read_to_string(crate::config::config_path()).unwrap_or_default()).unwrap_or_default().habits;
        let mut p = Self {
            file_path, data, field: Field::default(), selected: None, popups: Vec::new(),
            cfg_enabled: cfg.enabled, cfg_popup: cfg.show_popup, cfg_sound: cfg.sound, cfg_snooze: cfg.default_snooze_min.clamp(5,120), cfg_strip: cfg.show_strip_indicator,
        };
        p.rearm_with_tx(tx);
        p
    }

    fn sync_cfg(&mut self, ctx: &Ctx) {
        let c = &ctx.cfg.habits;
        self.cfg_enabled = c.enabled;
        self.cfg_popup = c.show_popup;
        self.cfg_sound = c.sound;
        self.cfg_snooze = c.default_snooze_min.clamp(5,120);
        self.cfg_strip = c.show_strip_indicator;
    }

    fn save(&self) { self.data.save(&self.file_path); }

    fn rearm_with_tx(&mut self, tx: &crate::events::EventSender) {
        if !self.cfg_enabled { schedule::disarm(); return; }
        let now = now_min();
        if let Some((at, item, slot)) = schedule::next_due(&self.data, now) {
            schedule::arm_at(tx, at, &item, slot);
        } else {
            schedule::disarm();
        }
    }

    fn rearm(&mut self, ctx: &Ctx) { self.rearm_with_tx(ctx.tx); }

    fn selected_item(&self) -> Option<&HabitItem> { self.selected.and_then(|i| self.data.items.get(i)) }

    fn parse_time(s: &str) -> Option<u16> {
        let t = s.trim();
        let (h,m) = t.split_once(':')?;
        let h: u16 = h.trim().parse().ok()?;
        let m: u16 = m.trim().parse().ok()?;
        if h>23 || m>59 { return None; }
        Some(h*60+m)
    }

    fn fmt_time(min: u16) -> String {
        format!("{:02}:{:02}", min/60, min%60)
    }

    fn add_item(&mut self, kind: HabitKind, ctx: &Ctx) {
        let name = self.field.text.trim();
        if name.is_empty() { return; }
        let mut times = vec![9*60];
        // allow "name 09:00" or "name 09:00,21:00"
        let mut final_name = name.to_string();
        if let Some((n, tail)) = name.rsplit_once(' ') {
            let parsed: Vec<u16> = tail.split(',').filter_map(Self::parse_time).collect();
            if !parsed.is_empty() { final_name = n.trim().to_string(); times = parsed; }
        }
        if final_name.is_empty() { return; }
        let item = HabitItem { id:0, name: final_name, note:String::new(), kind, enabled:true, times, days:HabitDays::Daily, snooze_min:self.cfg_snooze, popup:true, sound:true };
        let id = self.data.add_item(item);
        let _ = id;
        self.field.text.clear();
        self.selected = Some(self.data.items.len().saturating_sub(1));
        self.save();
        self.rearm(ctx);
    }

    fn mark_done(&mut self, idx: usize, ctx: &Ctx) {
        let now = now_min();
        let Some(item) = self.data.items.get(idx).cloned() else { return; };
        // mark nearest pending/past slot today, else next slot
        let day = crate::calendar::dates::Day::from_number(now.div_euclid(DAY_MIN)).number();
        let now_m = now.rem_euclid(DAY_MIN) as u16;
        let mut slot = item.normalized_times().into_iter().filter(|t| *t <= now_m && !self.data.is_done(item.id, *t)).last();
        if slot.is_none() { slot = item.normalized_times().into_iter().find(|t| !self.data.is_done(item.id,*t)); }
        if let Some(s) = slot {
            self.data.rollover(day);
            if self.data.is_done(item.id, s) { self.data.undo_done(item.id, s); }
            else { self.data.mark_done(item.id, s); }
            self.save();
            self.rearm(ctx);
        }
    }

    fn snooze(&mut self, idx: usize, ctx: &Ctx) {
        let Some(item) = self.data.items.get(idx).cloned() else { return; };
        let now = now_min();
        let day = crate::calendar::dates::Day::from_number(now.div_euclid(DAY_MIN)).number();
        self.data.rollover(day);
        let now_m = now.rem_euclid(DAY_MIN) as u16;
        let slot = item.normalized_times().into_iter().filter(|t| *t <= now_m && !self.data.is_done(item.id,*t)).last()
            .or_else(|| item.normalized_times().into_iter().find(|t| !self.data.is_done(item.id,*t)));
        if let Some(s) = slot {
            self.data.snooze(item.id, s, now + item.snooze_min.clamp(5,120) as i64);
            self.save();
            self.rearm(ctx);
        }
    }

    fn delete(&mut self, idx: usize, ctx: &Ctx) {
        if let Some(item) = self.data.items.get(idx) { let id=item.id; self.data.remove_item(id); }
        self.selected = None;
        self.save();
        self.rearm(ctx);
    }

    fn on_due(&mut self, id: &str, name: &str, kind: &str, note: &str, ctx: &Ctx) -> bool {
        self.sync_cfg(ctx);
        if !self.cfg_enabled { return false; }
        let now = now_min();
        self.data.rollover(crate::calendar::dates::Day::from_number(now.div_euclid(DAY_MIN)).number());
        // mark notified for matching slot(s) in the past
        if let Ok(idn) = id.parse::<u64>() {
            if let Some(item) = self.data.items.iter().find(|i| i.id == idn).cloned() {
                let now_m = now.rem_euclid(DAY_MIN) as u16;
                if let Some(slot) = item.normalized_times().into_iter().filter(|t| *t <= now_m).last() {
                    let key = slot_key(item.id, slot);
                    let last = self.data.state.last_notified.get(&key).copied().unwrap_or(i64::MIN);
                    if last == now { return false; }
                    self.data.state.last_notified.insert(key, now);
                    if self.cfg_popup && item.popup {
                        let title = match kind { "medication" => tr("Medication time").to_string(), _ => tr("Habit time").to_string() };
                        let detail = if note.trim().is_empty() { name.to_string() } else { trf("{}  •  {}", &[&name, &note]) };
                        self.popups.push(PopupKind::Habit { title, detail, glyph: item.kind.glyph() });
                    }
                    if self.cfg_sound && item.sound { unsafe { let _ = MessageBeep(MB_ICONINFORMATION); } }
                }
            }
        }
        self.save();
        self.rearm(ctx);
        true
    }

    fn item_status(&self, item: &HabitItem) -> String {
        let now = now_min();
        let now_m = now.rem_euclid(DAY_MIN) as u16;
        let times = item.normalized_times();
        let done_count = times.iter().filter(|t| self.data.is_done(item.id, **t)).count();
        let next = times.iter().copied().find(|t| !self.data.is_done(item.id, *t) && *t >= now_m);
        if done_count == times.len() && !times.is_empty() { return tr("Done today").into(); }
        if let Some(t) = next { return trf("Next: {}", &[&Self::fmt_time(t)]); }
        if times.iter().any(|t| !self.data.is_done(item.id,*t)) { return tr("Pending").into(); }
        tr("No times").into()
    }
}

impl Panel for HabitsPanel {
    fn id(&self) -> PanelId { PanelId::Habits }
    fn on_open(&mut self, ctx: &mut Ctx) { self.sync_cfg(ctx); self.data.rollover(crate::calendar::dates::Day::today().number()); self.rearm(ctx); }
    fn on_close(&mut self, _ctx: &mut Ctx) {}

    fn draw(&mut self, p: &mut Painter, area: RectF, hits: &mut Vec<HitRegion>) {
        let theme = p.theme.clone();
        let x = area.x + PAD;
        let mut y = area.y + PAD;
        let w = (area.w - PAD*2.0).max(120.0);
        p.text(tr("Habits"), RectF { x, y, w, h: 24.0 }, &TextStyle { size: 20.0, weight: 700, color: theme.text, ..TextStyle::default() });
        let today_done = self.data.items.iter().filter(|i| { let t=i.normalized_times(); !t.is_empty() && t.iter().all(|m| self.data.is_done(i.id,*m)) }).count();
        let summary = trf("{} / {} done today", &[&today_done, &self.data.items.len()]);
        p.text(&summary, RectF { x, y: y+24.0, w, h: 18.0 }, &TextStyle { size: 11.5, color: theme.subtext, ..TextStyle::default() });
        y += 48.0;

        // Name input + add buttons
        let input = RectF { x, y, w: w*0.52, h: 28.0 };
        p.round_rect(input, 8.0, Rgba(theme.text.0, theme.text.1, theme.text.2, 0x18));
        self.field.draw(p, RectF { x: input.x+10.0, y: input.y, w: input.w-20.0, h: input.h }, tr("New habit or medication"), 12.0);
        hits.push(HitRegion { rect: input, action: Action::Habits(HabitsAction::FocusName), drag:false });

        let add_med = RectF { x: input.x + input.w + GAP, y, w: 72.0, h: 28.0 };
        let add_hab = RectF { x: add_med.x + add_med.w + GAP, y, w: 64.0, h: 28.0 };
        for (r,label,kind) in [(&add_med, tr("Medication"), HabitKind::Medication), (&add_hab, tr("Habit"), HabitKind::Habit)] {
            p.round_rect(*r, 8.0, Rgba(theme.text.0, theme.text.1, theme.text.2, 0x1E));
            p.text(label, *r, &TextStyle { size: 11.0, weight:600, color: theme.text, align: Align::Center, ..TextStyle::default() });
            hits.push(HitRegion { rect:*r, action: Action::Habits(HabitsAction::Add(kind)), drag:false });
        }
        y += 36.0;

        // list
        let max_rows = ((area.y + area.h - PAD - y - 40.0) / (ROW_H + 4.0)).floor().max(1.0) as usize;
        for (idx, item) in self.data.items.iter().take(max_rows).enumerate() {
            let row = RectF { x, y, w, h: ROW_H };
            let selected = self.selected == Some(idx);
            let bg = if selected { Rgba(theme.text.0, theme.text.1, theme.text.2, 0x20) } else { Rgba(theme.text.0, theme.text.1, theme.text.2, 0x10) };
            p.round_rect(row, 8.0, bg);
            hits.push(HitRegion { rect: row, action: Action::Habits(HabitsAction::Select(idx)), drag:false });
            p.icon(item.kind.glyph(), RectF { x: x+8.0, y, w: 18.0, h: ROW_H }, 11.0, if selected { DUE_COLOR } else { theme.subtext });
            let times = item.normalized_times().into_iter().map(Self::fmt_time).collect::<Vec<_>>().join(",");
            let label = format!("{}  {}  {}", item.name, if item.note.is_empty(){String::new()} else {format!("• {}", item.note)}, if times.is_empty(){String::new()} else {format!("({times})")});
            p.text(&label, RectF { x: x+30.0, y, w: w-170.0, h: ROW_H }, &TextStyle { size: 12.0, color: theme.text, ..TextStyle::default() });
            let status = self.item_status(item);
            p.text(&status, RectF { x: x + w - 140.0, y, w: 132.0, h: ROW_H }, &TextStyle { size: 10.5, color: theme.subtext, align: Align::Right, ..TextStyle::default() });
            y += ROW_H + 4.0;
        }

        // selected actions
        if let Some(idx) = self.selected {
            if idx < self.data.items.len() {
                let ay = area.y + area.h - PAD - BTN_H;
                let mut bx = x;
                let actions = [
                    (tr("Done/Undo").to_string(), HabitsAction::MarkDone(idx), 86.0),
                    (trf("Snooze {}m", &[&self.data.items[idx].snooze_min]), HabitsAction::Snooze(idx), 86.0),
                    (tr("Days").to_string(), HabitsAction::CycleDays(idx), 54.0),
                    (tr("Add 09:00").to_string(), HabitsAction::AddTime(idx), 74.0),
                    (tr("Delete").to_string(), HabitsAction::Delete(idx), 64.0),
                ];
                for (label, action, bw) in actions {
                    let r = RectF { x: bx, y: ay, w: bw, h: BTN_H };
                    p.round_rect(r, 8.0, Rgba(theme.text.0, theme.text.1, theme.text.2, 0x1A));
                    p.text(&label, r, &TextStyle { size: 10.5, weight:600, color: theme.text, align: Align::Center, ..TextStyle::default() });
                    hits.push(HitRegion { rect:r, action: Action::Habits(action), drag:false });
                    bx += bw + GAP;
                    if bx > x+w-60.0 { break; }
                }
                // show selected details
                let item = &self.data.items[idx];
                let days = match item.days { HabitDays::Daily=>tr("Every day"), HabitDays::Weekdays=>tr("Weekdays"), HabitDays::Weekends=>tr("Weekends") };
                let times = item.normalized_times().into_iter().map(Self::fmt_time).collect::<Vec<_>>().join(", ");
                let info = trf("Days: {}  •  Times: {}", &[&days, &times]);
                p.text(&info, RectF { x, y: ay-22.0, w, h: 18.0 }, &TextStyle { size: 10.5, color: theme.subtext, ..TextStyle::default() });
            }
        }
    }

    fn on_action(&mut self, a: &Action, ctx: &mut Ctx) -> bool {
        let Action::Habits(a) = a else { return false };
        self.sync_cfg(ctx);
        match a.clone() {
            HabitsAction::FocusName => { self.field.focus(ctx.hwnd); }
            HabitsAction::Add(kind) => self.add_item(kind, ctx),
            HabitsAction::Select(i) => self.selected = Some(i),
            HabitsAction::MarkDone(i) => self.mark_done(i, ctx),
            HabitsAction::Snooze(i) => self.snooze(i, ctx),
            HabitsAction::ToggleEnabled(i) => { if let Some(it)=self.data.items.get_mut(i){ it.enabled=!it.enabled; self.save(); self.rearm(ctx);} }
            HabitsAction::Delete(i) => self.delete(i, ctx),
            HabitsAction::AddTime(i) => {
                if let Some(it)=self.data.items.get_mut(i){
                    let next = if it.times.is_empty() { 9*60 } else { (*it.times.iter().max().unwrap() + 60).min(23*60+59) };
                    it.times.push(next); self.save(); self.rearm(ctx);
                }
            }
            HabitsAction::RemoveTime(_i) => {}
            HabitsAction::CycleDays(i) => {
                if let Some(it)=self.data.items.get_mut(i){
                    it.days = match it.days { HabitDays::Daily=>HabitDays::Weekdays, HabitDays::Weekdays=>HabitDays::Weekends, HabitDays::Weekends=>HabitDays::Daily };
                    self.save(); self.rearm(ctx);
                }
            }
        }
        true
    }

    fn on_event(&mut self, e: &AppEvent, ctx: &mut Ctx) -> bool {
        match e {
            AppEvent::HabitDue { id, name, kind, note } => self.on_due(id, name, kind, note, ctx),
            AppEvent::ConfigChanged => { self.sync_cfg(ctx); self.rearm(ctx); true }
            _ => false,
        }
    }

    fn take_popups(&mut self) -> Vec<PopupKind> { std::mem::take(&mut self.popups) }

    fn strip_indicator(&self) -> Option<StripIndicator> {
        if !self.cfg_enabled || !self.cfg_strip { return None; }
        let now = now_min();
        if !self.data.pending_today(now).is_empty() {
            Some(StripIndicator { glyph: '\u{E8F1}', color: DUE_COLOR, badge: None })
        } else { None }
    }

    fn tick_ms(&self) -> Option<u32> { Some(30_000) }
    fn field(&mut self) -> Option<&mut Field> { Some(&mut self.field) }
    fn holds_open(&self) -> bool { self.field.has_keyboard() }
    fn on_char(&mut self, c: char, ctx: &mut Ctx) -> bool {
        if !self.field.active() { return false; }
        match c {
            '\r' => {
                // Default to habit on Enter.
                self.add_item(HabitKind::Habit, ctx);
                true
            }
            '\u{1b}' if self.field.text.is_empty() => { self.field.release(); true }
            c => { self.field.on_char(c, ctx.hwnd); true }
        }
    }
}

impl Drop for HabitsPanel {
    fn drop(&mut self) { schedule::disarm(); }
}
