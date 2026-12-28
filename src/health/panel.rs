use crate::config::{Rgba, WaterDays, WaterDisplayUnit, WaterPopupDetail, data_dir};
use crate::events::AppEvent;
use crate::habits::schedule as hsched;
use crate::habits::state::{HabitDays, HabitItem, HabitKind, HabitsFile, slot_key};
use crate::i18n::{tr, trf};
use crate::layout::RectF;
use crate::panels::{Ctx, Panel, PanelId, StripIndicator};
use crate::popups::PopupKind;
use crate::ui::field::Field;
use crate::ui::hit::{Action, HitRegion};
use crate::ui::painter::{Align, Painter, TextStyle};
use crate::water::schedule as wsched;
use crate::water::state::WaterState;

const PAD: f32 = 16.0;
const GAP: f32 = 6.0;
const BTN_H: f32 = 28.0;
const WATER_COLOR: Rgba = Rgba(0x4F, 0xC3, 0xF7, 0xFF);
const HABIT_COLOR: Rgba = Rgba(0xFF, 0xB3, 0x5C, 0xFF);
const GLYPH_CUP: char = crate::ui::painter::Painter::WATER_CUP_GLYPH;
const GLYPH_PILL: char = '\u{E95E}';

#[derive(Clone, Debug, PartialEq)]
pub enum HealthAction {
    Tab(HealthTab),
    // water
    AddWater(u32),
    UndoWater,
    SnoozeWater,
    TogglePauseWater,
    ResetWater,
    // habits
    SelectHabit(usize),
    NewHabit(HabitKind),
    FocusName,
    FocusNote,
    SaveHabit,
    DeleteHabit,
    MarkDoneHabit,
    SnoozeHabit,
    Kind(HabitKind),
    Days(HabitDays),
    HourDelta(i16),
    MinuteDelta(i16),
    AddTime,
    RemoveTime(usize),
    ToggleHabitEnabled,
    ToggleHabitPopup,
    ToggleHabitSound,
    SnoozeDelta(i32),
    StopSound,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HealthTab { Water, Habits }

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HabitsMode { List, Edit }

pub struct HealthPanel {
    tab: HealthTab,
    habits_mode: HabitsMode,
    scroll: f32,
    content_h: f32,
    // water
    wstate: WaterState,
    wfile: std::path::PathBuf,
    w_enabled: bool,
    w_interval: u32,
    w_goal: u32,
    w_cup: u32,
    w_quick: u32,
    w_start: u8,
    w_end: u8,
    w_days: WaterDays,
    w_snooze: u32,
    w_popup: bool,
    w_sound: bool,
    w_after_goal: bool,
    w_display: WaterDisplayUnit,
    w_popup_detail: WaterPopupDetail,
    // habits
    hfile: std::path::PathBuf,
    hdata: HabitsFile,
    h_enabled: bool,
    h_popup: bool,
    h_sound: bool,
    h_snooze: u32,
    h_strip: bool,
    selected: Option<usize>,
    name: Field,
    note: Field,
    active_field: u8, // 0 none, 1 name, 2 note
    draft_kind: HabitKind,
    draft_days: HabitDays,
    draft_hour: u8,
    draft_min: u8,
    draft_times: Vec<u16>,
    draft_snooze: u32,
    draft_popup: bool,
    draft_sound: bool,
    draft_enabled: bool,
    editing_id: Option<u64>,
    popups: Vec<PopupKind>,
}

impl HealthPanel {
    pub fn new(tx: &crate::events::EventSender) -> Self {
        let cfg = crate::config::parse(&std::fs::read_to_string(crate::config::config_path()).unwrap_or_default()).unwrap_or_default();
        let wfile = data_dir().join("water.json");
        let wstate = WaterState::load(wfile.clone());
        let hfile = data_dir().join("habits.json");
        let hdata = HabitsFile::load(hfile.clone());
        let mut p = Self {
            tab: HealthTab::Water,
            habits_mode: HabitsMode::List,
            scroll: 0.0,
            content_h: 0.0,
            wstate, wfile,
            w_enabled: cfg.water.enabled,
            w_interval: cfg.water.interval_min.clamp(15,240),
            w_goal: cfg.water.normalized_goal_ml(),
            w_cup: cfg.water.cup_ml.clamp(50,1000),
            w_quick: cfg.water.quick_add_ml.clamp(50,1000),
            w_start: cfg.water.active_start_hour.min(23),
            w_end: cfg.water.active_end_hour.min(23),
            w_days: cfg.water.active_days,
            w_snooze: cfg.water.snooze_min.clamp(5,120),
            w_popup: cfg.water.show_popup,
            w_sound: cfg.water.sound,
            w_after_goal: cfg.water.remind_after_goal,
            w_display: cfg.water.display_unit,
            w_popup_detail: cfg.water.popup_detail,
            hfile, hdata,
            h_enabled: cfg.habits.enabled,
            h_popup: cfg.habits.show_popup,
            h_sound: cfg.habits.sound,
            h_snooze: cfg.habits.default_snooze_min.clamp(5,120),
            h_strip: cfg.habits.show_strip_indicator,
            selected: None,
            name: Field::default(), note: Field::default(), active_field: 0,
            draft_kind: HabitKind::Medication,
            draft_days: HabitDays::Daily,
            draft_hour: 9, draft_min: 0,
            draft_times: vec![9*60],
            draft_snooze: 10,
            draft_popup: true, draft_sound: true, draft_enabled: true,
            editing_id: None,
            popups: Vec::new(),
        };
        p.rearm_water(tx);
        p.rearm_habits(tx);
        p
    }

    fn sync_cfg(&mut self, ctx: &Ctx) {
        let w = &ctx.cfg.water;
        self.w_enabled=w.enabled; self.w_interval=w.interval_min.clamp(15,240); self.w_goal=w.normalized_goal_ml();
        self.w_cup=w.cup_ml.clamp(50,1000); self.w_quick=w.quick_add_ml.clamp(50,1000);
        if self.w_cup == 200 && self.w_quick == 200 { self.w_cup = 150; self.w_quick = 200; }
        self.w_start=w.active_start_hour.min(23); self.w_end=w.active_end_hour.min(23); self.w_days=w.active_days;
        self.w_snooze=w.snooze_min.clamp(5,120); self.w_popup=w.show_popup; self.w_sound=w.sound;
        self.w_after_goal=w.remind_after_goal; self.w_display=w.display_unit; self.w_popup_detail=w.popup_detail;
        let h=&ctx.cfg.habits;
        self.h_enabled=h.enabled; self.h_popup=h.show_popup; self.h_sound=h.sound; self.h_snooze=h.default_snooze_min.clamp(5,120); self.h_strip=h.show_strip_indicator;
    }

    fn water_cfg(&self) -> crate::config::WaterCfg {
        crate::config::WaterCfg { enabled:self.w_enabled, interval_min:self.w_interval, goal_ml:self.w_goal,
            daily_goal_cups:(self.w_goal/self.w_cup.max(1)).max(1), cup_ml:self.w_cup, quick_add_ml:self.w_quick,
            active_start_hour:self.w_start, active_end_hour:self.w_end, active_days:self.w_days, snooze_min:self.w_snooze,
            show_popup:self.w_popup, sound:self.w_sound, remind_after_goal:self.w_after_goal, display_unit:self.w_display, popup_detail:self.w_popup_detail }
    }

    fn now(&self) -> i64 { crate::water::state::now_min() }

    fn persist_water(&mut self, before: &crate::water::state::WaterState) -> bool {
        match self.wstate.save(&self.wfile) {
            Ok(()) => true,
            Err(e) => {
                crate::log::debug(&format!("water save failed: {e}"));
                self.wstate = before.clone();
                self.popups.push(PopupKind::Error(tr("Could not save water data").into()));
                false
            }
        }
    }

    fn persist_habits(&mut self, before: &HabitsFile) -> bool {
        match self.hdata.save(&self.hfile) {
            Ok(()) => true,
            Err(e) => {
                crate::log::debug(&format!("habits save failed: {e}"));
                self.hdata = before.clone();
                self.popups.push(PopupKind::Error(tr("Could not save habit data").into()));
                false
            }
        }
    }

    fn rearm_water(&mut self, tx: &crate::events::EventSender) {
        let before = self.wstate.clone();
        let cfg = self.water_cfg();
        let now = self.now();
        if cfg.enabled {
            if self.wstate.is_paused(now) {
                if let Some(until) = self.wstate.paused_until_min {
                    self.wstate.next_due_min = Some(until);
                    if self.persist_water(&before) { wsched::arm_at(tx, until); }
                } else {
                    if self.persist_water(&before) { wsched::disarm(); }
                }
                return;
            }
            let next = match self.wstate.snoozed_until_min { Some(at) if at>now => Some(at), _ => match self.wstate.next_due_min { Some(at) if at>now && self.wstate.snoozed_until_min.is_none()=>Some(at), _=>wsched::next_due(&cfg, now, self.wstate.last_drink_min) } };
            self.wstate.next_due_min = next;
            if self.persist_water(&before) {
                if let Some(at)=next { wsched::arm_at(tx, at); } else { wsched::disarm(); }
            }
        } else {
            self.wstate.next_due_min=None; self.wstate.clear_due();
            if self.persist_water(&before) {
                crate::reminders::stop(crate::reminders::ReminderKind::Water); wsched::disarm();
            }
        }
    }
    fn rearm_water_ctx(&mut self, ctx:&Ctx){ self.rearm_water(ctx.tx); }

    fn rearm_habits(&mut self, tx:&crate::events::EventSender) {
        if !self.h_enabled { hsched::disarm(); crate::reminders::stop(crate::reminders::ReminderKind::Habit); return; }
        let now = self.now();
        if let Some((at,item,slot)) = hsched::next_due(&self.hdata, now) { hsched::arm_at(tx, at, &item, slot); } else { hsched::disarm(); }
    }
    fn rearm_habits_ctx(&mut self, ctx:&Ctx){ self.rearm_habits(ctx.tx); self.catch_up_missed_habit(ctx); }

    fn fmt_time(min:u16)->String { format!("{:02}:{:02}", min/60, min%60) }

    fn catch_up_missed_habit(&mut self, _ctx:&Ctx) {
        if !self.h_enabled { return; }
        let now = self.now();
        self.hdata.rollover(crate::calendar::dates::Day::from_number(now.div_euclid(crate::calendar::words::DAY_MIN)).number());
        let pending = self.hdata.pending_today(now);
        let mut changed = false;
        let before = self.hdata.clone();
        let mut emitted = 0usize;
        let mut ring = false;
        for (item, slot) in pending.into_iter().rev() {
            let key = slot_key(item.id, slot);
            let last = self.hdata.state.last_notified.get(&key).copied().unwrap_or(i64::MIN);
            if last == now { continue; }
            self.hdata.state.last_notified.insert(key.clone(), now);
            self.hdata.state.pending.insert(key, true);
            changed = true;
            if emitted < 3 {
                let show_popup = (self.h_popup && item.popup) || (self.h_sound && item.sound);
                if show_popup {
                    let title = match item.kind { HabitKind::Medication => tr("Medication time").to_string(), _ => tr("Habit time").to_string() };
                    let name = item.name.clone();
                    let detail = if item.note.trim().is_empty() { name } else { trf("{} - {}", &[&name, &item.note]) };
                    self.popups.push(PopupKind::Habit { id: item.id.to_string(), slot, title, detail, glyph: item.kind.glyph() });
                }
                if self.h_sound && item.sound { ring = true; }
                emitted += 1;
            }
        }
        if changed {
            if !self.persist_habits(&before) { return; }
            if ring { crate::reminders::start(crate::reminders::ReminderKind::Habit); }
        }
    }

    fn load_draft_from(&mut self, idx:usize) {
        if let Some(item)=self.hdata.items.get(idx).cloned() {
            self.editing_id = Some(item.id);
            self.name.text = item.name.clone();
            self.note.text = item.note.clone();
            self.draft_kind=item.kind; self.draft_days=item.days; self.draft_snooze=item.snooze_min.clamp(5,120);
            self.draft_popup=item.popup; self.draft_sound=item.sound; self.draft_enabled=item.enabled;
            self.draft_times=item.normalized_times(); if self.draft_times.is_empty(){ self.draft_times.push(9*60); }
            let t=self.draft_times[0]; self.draft_hour=(t/60) as u8; self.draft_min=(t%60) as u8;
            self.selected = Some(idx);
        }
    }

    fn new_draft(&mut self, kind:HabitKind) {
        self.editing_id=None; self.selected=None; self.name.text.clear(); self.note.text.clear();
        self.draft_kind=kind; self.draft_days=HabitDays::Daily; self.draft_hour=9; self.draft_min=0;
        self.draft_times=vec![9*60]; self.draft_snooze=self.h_snooze; self.draft_popup=true; self.draft_sound=true; self.draft_enabled=true;
    }

    fn save_draft(&mut self, ctx:&Ctx) {
        let name = self.name.text.trim().to_string();
        if name.is_empty() || self.draft_times.is_empty() { return; }
        let before = self.hdata.clone();
        let mut times = self.draft_times.clone(); times.sort_unstable(); times.dedup();
        if let Some(id)=self.editing_id {
            if let Some(item)=self.hdata.items.iter_mut().find(|i| i.id==id) {
                item.name=name; item.note=self.note.text.trim().to_string(); item.kind=self.draft_kind; item.days=self.draft_days;
                item.times=times; item.snooze_min=self.draft_snooze; item.popup=self.draft_popup; item.sound=self.draft_sound; item.enabled=self.draft_enabled;
            }
        } else {
            let item = HabitItem { id:0, name, note:self.note.text.trim().to_string(), kind:self.draft_kind, enabled:self.draft_enabled, times, days:self.draft_days, snooze_min:self.draft_snooze, popup:self.draft_popup, sound:self.draft_sound };
            let _ = self.hdata.add_item(item);
            self.selected = Some(self.hdata.items.len().saturating_sub(1));
            self.editing_id = self.selected.and_then(|i| self.hdata.items.get(i)).map(|i| i.id);
        }
        if !self.persist_habits(&before) { return; }
        self.rearm_habits_ctx(ctx);
    }

    fn mark_done_selected(&mut self, ctx:&Ctx) {
        let Some(idx)=self.selected else { return; };
        let Some(item)=self.hdata.items.get(idx).cloned() else { return; };
        let before = self.hdata.clone();
        let now=self.now();
        let day = crate::calendar::dates::Day::from_number(now.div_euclid(crate::calendar::words::DAY_MIN)).number();
        let now_m = now.rem_euclid(crate::calendar::words::DAY_MIN) as u16;
        self.hdata.rollover(day);
        let times = item.normalized_times();
        let slot = times.iter().copied().filter(|t| *t<=now_m).last().or_else(|| times.first().copied());
        if let Some(s)=slot { if self.hdata.is_done(item.id,s){ self.hdata.undo_done(item.id,s);} else { self.hdata.mark_done(item.id,s);} }
        if !self.persist_habits(&before) { return; }
        self.rearm_habits_ctx(ctx);
    }

    fn snooze_selected(&mut self, ctx:&Ctx) {
        let Some(idx)=self.selected else { return; };
        let Some(item)=self.hdata.items.get(idx).cloned() else { return; };
        let before = self.hdata.clone();
        let now=self.now(); let now_m = now.rem_euclid(crate::calendar::words::DAY_MIN) as u16;
        let slot = item.normalized_times().into_iter().filter(|t| *t<=now_m && !self.hdata.is_done(item.id,*t)).last()
            .or_else(|| item.normalized_times().into_iter().find(|t| !self.hdata.is_done(item.id,*t)));
        if let Some(s)=slot { self.hdata.snooze(item.id,s, now + item.snooze_min.clamp(5,120) as i64); if !self.persist_habits(&before) { return; } self.rearm_habits_ctx(ctx); }
    }

    fn on_water_due(&mut self, ctx:&Ctx) -> bool {
        self.sync_cfg(ctx);
        let before = self.wstate.clone();
        let cfg=self.water_cfg(); let now=self.now();
        self.wstate.rollover(crate::calendar::dates::Day::from_number(now.div_euclid(crate::calendar::words::DAY_MIN)).number());
        if !cfg.enabled || self.wstate.is_paused(now) {
            let next = if self.wstate.is_paused(now) { self.wstate.paused_until_min } else { None };
            self.wstate.next_due_min = next;
            if !self.persist_water(&before) { return false; }
            if let Some(at)=next { wsched::arm_at(ctx.tx, at); } else { wsched::disarm(); }
            return false;
        }
        if !self.w_after_goal && self.wstate.drank_ml >= self.w_goal {
            let next = wsched::next_due(&cfg, now+1, Some(now)); self.wstate.next_due_min=next;
            if !self.persist_water(&before) { return false; }
            if let Some(at)=next{ wsched::arm_at(ctx.tx, at);} return false;
        }
        self.wstate.mark_due(now);
        let next = wsched::next_due(&cfg, now+1, Some(now));
        let show_popup = self.w_popup || self.w_sound;
        if show_popup {
            let goal=self.w_goal; let rem=self.wstate.remaining_ml(goal);
            let detail = match self.w_popup_detail {
                WaterPopupDetail::Summary => trf("{} / {} ml - {} {}", &[&self.wstate.drank_ml, &goal, &self.wstate.cups, &tr("cups")]),
                WaterPopupDetail::Remaining => if rem==0 { tr("Daily goal reached").into() } else { trf("{} ml left today", &[&rem]) },
                WaterPopupDetail::Next => next.map(|m| crate::taskbar::clock::time_of(m.rem_euclid(crate::calendar::words::DAY_MIN) as u16)).map(|t| trf("Next reminder: {}", &[&t])).unwrap_or_else(|| tr("Time for a glass of water").into()),
            };
            self.popups.push(PopupKind::Water { title: tr("Time to drink water").into(), detail });
        }
        if self.w_sound { crate::reminders::start(crate::reminders::ReminderKind::Water); }
        self.wstate.next_due_min=next;
        if !self.persist_water(&before) { return false; }
        if let Some(at)=next { wsched::arm_at(ctx.tx, at);} true
    }

    fn on_habit_due(&mut self, id:&str, slot:u16, name:&str, kind:&str, note:&str, ctx:&Ctx) -> bool {
        self.sync_cfg(ctx);
        if !self.h_enabled { return false; }
        let now=self.now();
        self.hdata.rollover(crate::calendar::dates::Day::from_number(now.div_euclid(crate::calendar::words::DAY_MIN)).number());
        if let Ok(idn)=id.parse::<u64>() {
            if let Some(item)=self.hdata.items.iter().find(|i| i.id==idn).cloned() {
                if !item.enabled { let before=self.hdata.clone(); let _=self.persist_habits(&before); self.rearm_habits_ctx(ctx); return false; }
                let key=slot_key(item.id,slot);
                let last=self.hdata.state.last_notified.get(&key).copied().unwrap_or(i64::MIN);
                if last==now { return false; }
                if self.hdata.is_done(item.id, slot) {
                    let before=self.hdata.clone(); let _=self.persist_habits(&before); self.rearm_habits_ctx(ctx); return false;
                }
                self.hdata.state.last_notified.insert(key.clone(), now);
                self.hdata.state.pending.insert(key.clone(), true);
                let show_popup = (self.h_popup && item.popup) || (self.h_sound && item.sound);
                if show_popup {
                    let title = match kind { "medication" => tr("Medication time").to_string(), _ => tr("Habit time").to_string() };
                    let detail = if note.trim().is_empty() { name.to_string() } else { trf("{} - {}", &[&name, &note]) };
                    self.popups.push(PopupKind::Habit { id: item.id.to_string(), slot, title, detail, glyph: item.kind.glyph() });
                }
                if self.h_sound && item.sound {
                    crate::reminders::start(crate::reminders::ReminderKind::Habit);
                }
            }
        }
        let before=self.hdata.clone();
        if !self.persist_habits(&before) { return false; }
        self.rearm_habits_ctx(ctx); true
    }

    fn on_water_popup_confirm(&mut self, ctx:&Ctx) -> bool {
        self.sync_cfg(ctx);
        let before = self.wstate.clone();
        let at=self.now();
        self.wstate.rollover(crate::calendar::dates::Day::from_number(at.div_euclid(crate::calendar::words::DAY_MIN)).number());
        self.wstate.drink(self.w_cup.max(1), at);
        self.wstate.pending_due_min = None;
        self.wstate.next_due_min = None;
        if !self.persist_water(&before) { return false; }
        crate::reminders::stop(crate::reminders::ReminderKind::Water);
        self.rearm_water_ctx(ctx);
        true
    }

    fn on_water_popup_dismiss(&mut self, ctx:&Ctx) -> bool {
        self.sync_cfg(ctx);
        let before = self.wstate.clone();
        let now=self.now();
        self.wstate.rollover(crate::calendar::dates::Day::from_number(now.div_euclid(crate::calendar::words::DAY_MIN)).number());
        // "İçmedim": stop current ring and do not log drink; next scheduled reminder will ask again.
        self.wstate.pending_due_min = None;
        if !self.persist_water(&before) { return false; }
        crate::reminders::stop(crate::reminders::ReminderKind::Water);
        self.rearm_water_ctx(ctx);
        true
    }

    fn on_water_popup_snooze(&mut self, ctx:&Ctx) -> bool {
        self.sync_cfg(ctx);
        let before = self.wstate.clone();
        let now=self.now();
        self.wstate.rollover(crate::calendar::dates::Day::from_number(now.div_euclid(crate::calendar::words::DAY_MIN)).number());
        self.wstate.snooze(now + self.w_snooze.max(5) as i64);
        if !self.persist_water(&before) { return false; }
        crate::reminders::stop(crate::reminders::ReminderKind::Water);
        self.rearm_water_ctx(ctx);
        true
    }

    fn pending_habit_slot(&self, id: u64) -> Option<u16> {
        let now = self.now();
        let now_m = now.rem_euclid(crate::calendar::words::DAY_MIN) as u16;
        let item = self.hdata.items.iter().find(|i| i.id == id)?;
        // prefer pending slots
        let mut slots = item.normalized_times();
        slots.sort();
        for s in slots.iter().rev() {
            if *s > now_m { continue; }
            let key = slot_key(id, *s);
            if self.hdata.state.pending.get(&key).copied().unwrap_or(false) { return Some(*s); }
        }
        // fallback: latest non-done slot
        slots.into_iter().rev().find(|s| *s <= now_m && !self.hdata.is_done(id, *s))
    }

    fn on_habit_popup_done(&mut self, id: &str, slot: u16, ctx:&Ctx) -> bool {
        self.sync_cfg(ctx);
        let Ok(idn)=id.parse::<u64>() else { return false; };
        let before = self.hdata.clone();
        self.hdata.mark_done(idn, slot);
        if !self.persist_habits(&before) { return false; }
        crate::reminders::stop(crate::reminders::ReminderKind::Habit);
        self.rearm_habits_ctx(ctx);
        true
    }

    fn on_habit_popup_snooze(&mut self, id: &str, slot: u16, ctx:&Ctx) -> bool {
        self.sync_cfg(ctx);
        let Ok(idn)=id.parse::<u64>() else { return false; };
        let before = self.hdata.clone();
        let now=self.now();
        let mins = self.hdata.items.iter().find(|i| i.id==idn).map(|i| i.snooze_min.max(5)).unwrap_or(self.h_snooze.max(5));
        self.hdata.snooze(idn, slot, now + mins as i64);
        if !self.persist_habits(&before) { return false; }
        crate::reminders::stop(crate::reminders::ReminderKind::Habit);
        self.rearm_habits_ctx(ctx);
        true
    }


}

impl Panel for HealthPanel {
    fn id(&self) -> PanelId { PanelId::Health }
    fn on_open(&mut self, ctx:&mut Ctx) {
        self.sync_cfg(ctx);
        let now = self.now();
        self.wstate.rollover(crate::calendar::dates::Day::today().number());
        self.hdata.rollover(crate::calendar::dates::Day::today().number());
        let c=Ctx{cfg:ctx.cfg,tx:ctx.tx,hwnd:ctx.hwnd,dev:ctx.dev};
        self.rearm_water_ctx(&c); self.rearm_habits_ctx(&c);
        // Catch-up: show one missed habit popup on open (no spam; mark notified).
        if self.h_enabled {
            let pending = self.hdata.pending_today(now);
            if let Some((item, slot)) = pending.into_iter().last() {
                let key = slot_key(item.id, slot);
                let last = self.hdata.state.last_notified.get(&key).copied().unwrap_or(i64::MIN);
                if last != now {
                    self.hdata.state.last_notified.insert(key.clone(), now);
                    self.hdata.state.pending.insert(key, true);
                    let show_popup = (self.h_popup && item.popup) || (self.h_sound && item.sound);
                    if show_popup {
                        let title = match item.kind { HabitKind::Medication => tr("Medication time").to_string(), _ => tr("Habit time").to_string() };
                        let name = item.name.clone();
                        let detail = if item.note.trim().is_empty() { name } else { trf("{} - {}", &[&name, &item.note]) };
                        self.popups.push(PopupKind::Habit { id: item.id.to_string(), slot, title, detail, glyph: item.kind.glyph() });
                    }
                    if self.h_sound && item.sound {
                        crate::reminders::start(crate::reminders::ReminderKind::Habit);
                    }
                    let _ = self.hdata.save(&self.hfile);
                }
            }
        }
    }
    fn on_close(&mut self, _ctx:&mut Ctx) {}

    fn draw(&mut self, p:&mut Painter, area:RectF, hits:&mut Vec<HitRegion>) {
        let theme=p.theme.clone();
        let x=area.x+PAD; let w=(area.w-PAD*2.0).max(120.0);
        let mut y=area.y+PAD;
        // header + tabs
        p.text(tr("Health"), RectF{x,y,w:w-120.0,h:24.0}, &TextStyle{size:20.0,weight:700,color:theme.text,..TextStyle::default()});
        let tabw=74.0; let tabh=24.0; let tx0=x+w-tabw*2.0-GAP;
        for (i,(label,tab)) in [(tr("Water"),HealthTab::Water),(tr("Habits"),HealthTab::Habits)].iter().enumerate() {
            let r=RectF{x:tx0+i as f32*(tabw+GAP), y, w:tabw, h:tabh};
            let active=self.tab==*tab;
            p.round_rect(r, 12.0, if active { WATER_COLOR } else { Rgba(theme.text.0,theme.text.1,theme.text.2,0x18) });
            let fg = if active { Rgba(0x10,0x10,0x10,0xFF) } else { theme.text };
            p.text(label, r, &TextStyle{size:11.0,weight:600,color:fg,align:Align::Center,..TextStyle::default()});
            hits.push(HitRegion{rect:r, action:Action::Health(HealthAction::Tab(*tab)), drag:false});
        }
        y+=32.0;
        if crate::reminders::is_ringing(crate::reminders::ReminderKind::Water) || crate::reminders::is_ringing(crate::reminders::ReminderKind::Habit) {
            let rr = RectF { x: x+w-92.0, y: y-28.0, w: 92.0, h: 22.0 };
            p.round_rect(rr, 7.0, Rgba(0xE8,0x6A,0x6A,0x40));
            p.text(tr("Stop sound"), rr, &TextStyle{size:10.5, weight:600, color:theme.text, align:Align::Center, ..TextStyle::default()});
            hits.push(HitRegion{rect:rr, action:Action::Health(HealthAction::StopSound), drag:false});
        }
        match self.tab { HealthTab::Water => self.draw_water(p, area, hits, x, y, w, &theme), HealthTab::Habits => self.draw_habits(p, area, hits, x, y, w, &theme) }
    }

    fn on_action(&mut self, a:&Action, ctx:&mut Ctx) -> bool {
        match a {
            Action::Water(wa) => { self.sync_cfg(ctx); match wa {
                crate::water::WaterAction::Drink => { crate::reminders::stop(crate::reminders::ReminderKind::Water); let at=self.now(); self.wstate.rollover(crate::calendar::dates::Day::from_number(at.div_euclid(crate::calendar::words::DAY_MIN)).number()); self.wstate.drink(self.w_cup, at); self.wstate.next_due_min=None; self.rearm_water_ctx(ctx); }
                crate::water::WaterAction::Undo => { crate::reminders::stop(crate::reminders::ReminderKind::Water); self.wstate.undo_last(); self.wstate.next_due_min=None; self.rearm_water_ctx(ctx); }
            } true }
            Action::Habits(ha) => { self.handle_habit_action(ha.clone(), ctx); true }
            Action::Health(ha) => { self.handle_health_action(ha.clone(), ctx); true }
            _ => false
        }
    }

    fn on_event(&mut self, e:&AppEvent, ctx:&mut Ctx) -> bool {
        match e {
            AppEvent::WaterDue => self.on_water_due(ctx),
            AppEvent::HabitDue { id,slot,name,kind,note } => self.on_habit_due(id,*slot,name,kind,note,ctx),
            AppEvent::WaterPopupConfirm => self.on_water_popup_confirm(ctx),
            AppEvent::WaterPopupDismiss => self.on_water_popup_dismiss(ctx),
            AppEvent::WaterPopupSnooze => self.on_water_popup_snooze(ctx),
            AppEvent::HabitPopupDone { id, slot } => self.on_habit_popup_done(id, *slot, ctx),
            AppEvent::HabitPopupSnooze { id, slot } => self.on_habit_popup_snooze(id, *slot, ctx),
            AppEvent::ConfigChanged => { self.sync_cfg(ctx); self.rearm_water_ctx(ctx); self.rearm_habits_ctx(ctx); true }
            _ => false
        }
    }

    fn take_popups(&mut self) -> Vec<PopupKind> { std::mem::take(&mut self.popups) }
    fn strip_indicator(&self) -> Option<StripIndicator> {
        let now=self.now();
        if self.w_enabled && self.wstate.is_due() && !self.wstate.is_paused(now) { return Some(StripIndicator{glyph:GLYPH_CUP,color:WATER_COLOR,badge:None}); }
        if self.h_enabled && self.h_strip && !self.hdata.pending_today(now).is_empty() { return Some(StripIndicator{glyph:GLYPH_PILL,color:HABIT_COLOR,badge:None}); }
        None
    }
    fn tick_ms(&self) -> Option<u32> { Some(30_000) }
    fn field(&mut self) -> Option<&mut Field> { match self.active_field { 1=>Some(&mut self.name), 2=>Some(&mut self.note), _=>None } }
    fn on_char(&mut self, c:char, ctx:&mut Ctx) -> bool {
        let f = match self.active_field { 1=>&mut self.name, 2=>&mut self.note, _=>return false };
        if !f.active() { return false; }
        match c { '\r' => { if self.active_field==1 { self.active_field=0; f.release(); } true }
            '\u{1b}' if f.text.is_empty() => { f.release(); self.active_field=0; true }
            c => { f.on_char(c, ctx.hwnd); true } }
    }
    fn holds_open(&self) -> bool { self.name.has_keyboard() || self.note.has_keyboard() }
    fn smooth_wheel(&self) -> bool { self.tab == HealthTab::Habits && self.habits_mode == HabitsMode::Edit }
    fn on_wheel(&mut self, delta:i32) -> bool {
        if !(self.tab == HealthTab::Habits && self.habits_mode == HabitsMode::Edit) { return false; }
        let step = 40.0;
        let max = (self.content_h - 120.0).max(0.0);
        self.scroll = (self.scroll - (delta as f32 / 120.0) * step).clamp(0.0, max);
        true
    }
    fn set_scroll(&mut self, offset: f32) {
        let max = (self.content_h - 120.0).max(0.0);
        self.scroll = offset.clamp(0.0, max);
    }
}

impl HealthPanel {
    fn draw_water(&mut self, p:&mut Painter, area:RectF, hits:&mut Vec<HitRegion>, x:f32, mut y:f32, w:f32, theme:&crate::config::Theme) {
        let goal=self.w_goal; let prog=self.wstate.progress(goal); let pct=(prog*100.0).round() as i32; let rem=self.wstate.remaining_ml(goal);
        let summary = match self.w_display {
            WaterDisplayUnit::Ml => trf("{} / {} ml", &[&self.wstate.drank_ml, &goal]),
            WaterDisplayUnit::Cups => { let gc=(goal+self.w_cup.max(1)-1)/self.w_cup.max(1); trf("{} / {} {}", &[&self.wstate.cups, &gc, &tr("cups")]) }
            WaterDisplayUnit::Both => trf("{} / {} ml - {} {}", &[&self.wstate.drank_ml,&goal,&self.wstate.cups,&tr("cups")]),
        };
        p.text(&summary, RectF{x,y,w,h:22.0}, &TextStyle{size:15.0,weight:600,color:theme.text,..TextStyle::default()}); y+=24.0;
        let bar=RectF{x,y,w,h:10.0}; p.round_rect(bar,5.0,Rgba(theme.text.0,theme.text.1,theme.text.2,0x22));
        let fill=(w*prog).max(0.0).min(w); if fill>1.0 { p.round_rect(RectF{w:fill,..bar},5.0,WATER_COLOR);} y+=16.0;
        let detail = if rem==0 { tr("Daily goal reached").into() } else { trf("{}% of daily goal - {} ml left", &[&pct,&rem]) };
        p.text(&detail, RectF{x,y,w,h:16.0}, &TextStyle{size:11.0,color:theme.subtext,..TextStyle::default()}); y+=18.0;
        let status = if !self.w_enabled { tr("Water reminders are off").into() } else if self.wstate.is_paused(self.now()) { self.wstate.next_due_text(self.now()).unwrap_or_else(|| tr("Paused").into()) } else if self.wstate.is_due() { tr("Time to drink water").into() } else { self.wstate.next_due_text(self.now()).map(|t| trf("Next reminder: {}", &[&t])).unwrap_or_else(|| tr("No reminder scheduled").into()) };
        let scolor = if self.wstate.is_due() { WATER_COLOR } else { theme.subtext };
        p.text(&status, RectF{x,y,w,h:16.0}, &TextStyle{size:11.0,color:scolor,..TextStyle::default()}); y+=22.0;
        // buttons
        let mut bx=x;
        let buttons:Vec<(String,Action,f32)> = vec![
            (trf("+{} ml", &[&self.w_cup]), Action::Water(crate::water::WaterAction::Drink), 82.0),
            (trf("+{} ml", &[&self.w_quick]), Action::Health(HealthAction::AddWater(self.w_quick)), 82.0),
            (trf("Snooze {}m", &[&self.w_snooze]), Action::Health(HealthAction::SnoozeWater), 90.0),
        ];
        for (label,action,bw) in buttons { let r=RectF{x:bx,y,w:bw,h:BTN_H}; p.round_rect(r,8.0,Rgba(theme.text.0,theme.text.1,theme.text.2,0x1E)); p.text(&label,r,&TextStyle{size:11.0,weight:600,color:theme.text,align:Align::Center,..TextStyle::default()}); hits.push(HitRegion{rect:r,action,drag:false}); bx+=bw+GAP; }
        y+=BTN_H+GAP; bx=x;
        let pause = if self.wstate.is_paused(self.now()) { tr("Resume").to_string() } else { tr("Pause 2h").to_string() };
        for (label,action,bw,en) in [(pause, Action::Health(HealthAction::TogglePauseWater), 84.0, self.w_enabled),(tr("Undo").to_string(), Action::Health(HealthAction::UndoWater), 64.0, !self.wstate.history.is_empty()),(tr("Reset today").to_string(), Action::Health(HealthAction::ResetWater), 92.0, self.wstate.drank_ml>0)] {
            let r=RectF{x:bx,y,w:bw,h:BTN_H}; let fg=if en{theme.text}else{theme.subtext}; p.round_rect(r,8.0,Rgba(theme.text.0,theme.text.1,theme.text.2,if en{0x1A}else{0x10})); p.text(&label,r,&TextStyle{size:11.0,weight:600,color:fg,align:Align::Center,..TextStyle::default()}); if en{hits.push(HitRegion{rect:r,action,drag:false});} bx+=bw+GAP;
        }
        y+=BTN_H+10.0;
        p.text(tr("Recent drinks"), RectF{x,y,w,h:16.0}, &TextStyle{size:11.0,weight:600,color:theme.subtext,..TextStyle::default()}); y+=18.0;
        if self.wstate.history.is_empty() { p.text(tr("No drink logged today"), RectF{x,y,w,h:18.0}, &TextStyle{size:11.0,color:theme.subtext,..TextStyle::default()}); }
        else { for e in self.wstate.history.iter().rev().take(3) { let t=crate::taskbar::clock::time_of(e.at_min.rem_euclid(crate::calendar::words::DAY_MIN) as u16); let line=trf("{} - {} ml", &[&t,&e.ml]); p.text(&line, RectF{x,y,w,h:18.0}, &TextStyle{size:11.5,color:theme.text,..TextStyle::default()}); y+=18.0; } }
        let _=area;
    }


    fn draw_habits(&mut self, p:&mut Painter, area:RectF, hits:&mut Vec<HitRegion>, x:f32, mut y:f32, w:f32, theme:&crate::config::Theme) {
        // summary
        let today_done = self.hdata.items.iter().filter(|i|{ let t=i.normalized_times(); !t.is_empty() && t.iter().all(|m| self.hdata.is_done(i.id,*m)) }).count();
        let summary = trf("{} / {} done today", &[&today_done, &self.hdata.items.len()]);
        p.text(&summary, RectF{x,y,w:w-160.0,h:16.0}, &TextStyle{size:11.0,color:theme.subtext,..TextStyle::default()});
        // top actions
        let new_med = RectF{x:x+w-156.0,y:y-2.0,w:74.0,h:24.0};
        let new_hab = RectF{x:x+w-78.0,y:y-2.0,w:74.0,h:24.0};
        for (r,label,kind) in [(&new_med, tr("New med"), HabitKind::Medication), (&new_hab, tr("New habit"), HabitKind::Habit)] {
            p.round_rect(*r,7.0,Rgba(theme.text.0,theme.text.1,theme.text.2,0x1A));
            p.text(label,*r,&TextStyle{size:10.5,weight:600,color:theme.text,align:Align::Center,..TextStyle::default()});
            hits.push(HitRegion{rect:*r,action:Action::Health(HealthAction::NewHabit(kind)),drag:false});
        }
        y+=22.0;

        if self.habits_mode == HabitsMode::List {
            self.content_h = 0.0;
            if self.hdata.items.is_empty() {
                p.text(tr("No habits yet. Add a medication or habit."), RectF{x,y:y+10.0,w,h:20.0}, &TextStyle{size:11.5,color:theme.subtext,..TextStyle::default()});
                return;
            }
            let row_h = 30.0f32;
            let max = ((area.y + area.h - PAD - y) / row_h).floor().max(1.0) as usize;
            for (idx,item) in self.hdata.items.iter().take(max).enumerate() {
                let r=RectF{x,y,w,h:row_h-4.0};
                let sel=self.selected==Some(idx);
                p.round_rect(r,8.0, if sel { Rgba(theme.text.0,theme.text.1,theme.text.2,0x22) } else { Rgba(theme.text.0,theme.text.1,theme.text.2,0x10) });
                p.icon(item.kind.glyph(), RectF{x:r.x+8.0,y:r.y,w:16.0,h:r.h}, 10.0, if sel{HABIT_COLOR}else{theme.subtext});
                let times=item.normalized_times().into_iter().map(Self::fmt_time).collect::<Vec<_>>().join(",");
                let name = if item.note.is_empty(){ item.name.clone() } else { format!("{} - {}", item.name, item.note) };
                p.text(&name, RectF{x:r.x+28.0,y:r.y,w:r.w-180.0,h:r.h}, &TextStyle{size:11.5,color:theme.text,..TextStyle::default()});
                let status = if item.normalized_times().iter().all(|m| self.hdata.is_done(item.id,*m)) && !item.times.is_empty() { tr("Done today").to_string() } else { times };
                p.text(&status, RectF{x:r.x+r.w-150.0,y:r.y,w:142.0,h:r.h}, &TextStyle{size:10.0,color:theme.subtext,align:Align::Right,..TextStyle::default()});
                hits.push(HitRegion{rect:r, action:Action::Health(HealthAction::SelectHabit(idx)), drag:false});
                y+=row_h;
            }
            return;
        }

        // Edit mode (scrollable)
        let view = RectF { x, y, w, h: (area.y + area.h - PAD - y).max(40.0) };
        let start_y = y - self.scroll;
        let mut yy = start_y;
        // back
        let back = RectF{x, y:yy, w:70.0, h:24.0};
        p.push_clip(view);
        let hits_start = hits.len();
        p.round_rect(back,7.0,Rgba(theme.text.0,theme.text.1,theme.text.2,0x16));
        p.text(tr("Back"), back, &TextStyle{size:10.5,weight:600,color:theme.text,align:Align::Center,..TextStyle::default()});
        hits.push(HitRegion{rect:RectF{x:back.x,y:back.y,w:back.w,h:back.h}, action:Action::Health(HealthAction::Tab(HealthTab::Habits)), drag:false});
        let title = if self.editing_id.is_some(){tr("Edit reminder")} else {tr("New reminder")};
        p.text(title, RectF{x:x+78.0,y:yy,w:w-78.0,h:24.0}, &TextStyle{size:12.0,weight:700,color:theme.text,..TextStyle::default()});
        yy+=30.0;
        // name / note
        let name_r = RectF{x, y:yy, w:w*0.48, h:26.0};
        let note_r = RectF{x:x+w*0.50, y:yy, w:w*0.50, h:26.0};
        for (r,ph,which) in [(&name_r, tr("Name"), 1u8), (&note_r, tr("Dose/note"), 2u8)] {
            p.round_rect(*r,7.0,Rgba(theme.text.0,theme.text.1,theme.text.2, if self.active_field==which{0x2A}else{0x16}));
            let f = if which==1 { &self.name } else { &self.note };
            f.draw(p, RectF{x:r.x+8.0,y:r.y,w:r.w-16.0,h:r.h}, ph, 11.5);
            let act = if which==1 { HealthAction::FocusName } else { HealthAction::FocusNote };
            hits.push(HitRegion{rect:*r, action:Action::Health(act), drag:false});
        }
        yy+=32.0;
        // kind / days
        let mut bx=x;
        for (label,action,active) in [(tr("Medication").to_string(),Action::Health(HealthAction::Kind(HabitKind::Medication)), self.draft_kind==HabitKind::Medication),(tr("Habit").to_string(),Action::Health(HealthAction::Kind(HabitKind::Habit)), self.draft_kind==HabitKind::Habit)] {
            let r=RectF{x:bx,y:yy,w:78.0,h:24.0}; p.round_rect(r,7.0, if active{HABIT_COLOR}else{Rgba(theme.text.0,theme.text.1,theme.text.2,0x16)}); let fg=if active{Rgba(0x10,0x10,0x10,0xFF)}else{theme.text}; p.text(&label,r,&TextStyle{size:10.5,weight:600,color:fg,align:Align::Center,..TextStyle::default()}); hits.push(HitRegion{rect:r,action,drag:false}); bx+=84.0;
        }
        bx+=8.0;
        for (label,days) in [(tr("Every day"),HabitDays::Daily),(tr("Weekdays"),HabitDays::Weekdays),(tr("Weekends"),HabitDays::Weekends)] {
            let active=self.draft_days==days; let r=RectF{x:bx,y:yy,w:68.0,h:24.0}; p.round_rect(r,7.0, if active{Rgba(theme.text.0,theme.text.1,theme.text.2,0x2A)}else{Rgba(theme.text.0,theme.text.1,theme.text.2,0x12)}); p.text(label,r,&TextStyle{size:10.0,weight:600,color:theme.text,align:Align::Center,..TextStyle::default()}); hits.push(HitRegion{rect:r,action:Action::Health(HealthAction::Days(days)),drag:false}); bx+=72.0;
        }
        yy+=30.0;
        // time picker
        p.text(tr("Time"), RectF{x,y:yy,w:40.0,h:24.0}, &TextStyle{size:11.0,color:theme.subtext,..TextStyle::default()});
        let mut bx=x+42.0;
        let time_box = |p:&mut Painter, hits:&mut Vec<HitRegion>, bx:&mut f32, yy:f32, val:String, down:HealthAction, up:HealthAction, theme:&crate::config::Theme| {
            let dr=RectF{x:*bx,y:yy,w:24.0,h:24.0}; p.round_rect(dr,6.0,Rgba(theme.text.0,theme.text.1,theme.text.2,0x18)); p.text("-",dr,&TextStyle{size:12.0,weight:700,color:theme.text,align:Align::Center,..TextStyle::default()}); hits.push(HitRegion{rect:dr,action:Action::Health(down),drag:false}); *bx+=26.0;
            let vr=RectF{x:*bx,y:yy,w:34.0,h:24.0}; p.round_rect(vr,6.0,Rgba(theme.text.0,theme.text.1,theme.text.2,0x10)); p.text(&val,vr,&TextStyle{size:12.0,weight:700,color:theme.text,align:Align::Center,..TextStyle::default()}); *bx+=36.0;
            let ur=RectF{x:*bx,y:yy,w:24.0,h:24.0}; p.round_rect(ur,6.0,Rgba(theme.text.0,theme.text.1,theme.text.2,0x18)); p.text("+",ur,&TextStyle{size:12.0,weight:700,color:theme.text,align:Align::Center,..TextStyle::default()}); hits.push(HitRegion{rect:ur,action:Action::Health(up),drag:false}); *bx+=28.0;
        };
        time_box(p,hits,&mut bx,yy,format!("{:02}",self.draft_hour), HealthAction::HourDelta(-1), HealthAction::HourDelta(1), theme);
        p.text(":", RectF{x:bx-2.0,y:yy,w:10.0,h:24.0}, &TextStyle{size:12.0,weight:700,color:theme.text,align:Align::Center,..TextStyle::default()}); bx+=8.0;
        time_box(p,hits,&mut bx,yy,format!("{:02}",self.draft_min), HealthAction::MinuteDelta(-5), HealthAction::MinuteDelta(5), theme);
        let add_r=RectF{x:bx+4.0,y:yy,w:72.0,h:24.0}; p.round_rect(add_r,7.0,Rgba(theme.text.0,theme.text.1,theme.text.2,0x1E)); p.text(tr("Add time"),add_r,&TextStyle{size:10.5,weight:600,color:theme.text,align:Align::Center,..TextStyle::default()}); hits.push(HitRegion{rect:add_r,action:Action::Health(HealthAction::AddTime),drag:false});
        yy+=30.0;
        // time chips
        let mut bx=x;
        p.text(tr("Times:"), RectF{x,y:yy,w:44.0,h:22.0}, &TextStyle{size:10.5,color:theme.subtext,..TextStyle::default()}); bx+=46.0;
        for (i,tv) in self.draft_times.clone().iter().enumerate().take(8) {
            let label=format!("{} x", Self::fmt_time(*tv)); let tw=52.0;
            let r=RectF{x:bx,y:yy,w:tw,h:22.0}; p.round_rect(r,6.0,Rgba(theme.text.0,theme.text.1,theme.text.2,0x18)); p.text(&label,r,&TextStyle{size:10.0,color:theme.text,align:Align::Center,..TextStyle::default()}); hits.push(HitRegion{rect:r,action:Action::Health(HealthAction::RemoveTime(i)),drag:false}); bx+=tw+4.0;
            if bx > x+w-60.0 { bx=x+46.0; yy+=24.0; }
        }
        yy+=28.0;
        // toggles / snooze
        let mut bx=x;
        let snooze = trf("Snooze {}m", &[&self.draft_snooze]);
        for (label,action) in [("-5m".to_string(), HealthAction::SnoozeDelta(-5)), (snooze, HealthAction::SnoozeDelta(5)), (if self.draft_popup{tr("Popup: on").to_string()}else{tr("Popup: off").to_string()}, HealthAction::ToggleHabitPopup), (if self.draft_sound{tr("Sound: on").to_string()}else{tr("Sound: off").to_string()}, HealthAction::ToggleHabitSound), (if self.draft_enabled{tr("Enabled").to_string()}else{tr("Disabled").to_string()}, HealthAction::ToggleHabitEnabled)] {
            let bw=76.0; let r=RectF{x:bx,y:yy,w:bw,h:24.0}; p.round_rect(r,7.0,Rgba(theme.text.0,theme.text.1,theme.text.2,0x16)); p.text(&label,r,&TextStyle{size:10.0,weight:600,color:theme.text,align:Align::Center,..TextStyle::default()}); hits.push(HitRegion{rect:r,action:Action::Health(action),drag:false}); bx+=bw+GAP;
            if bx > x+w-70.0 { bx=x; yy+=28.0; }
        }
        yy+=30.0;
        // actions
        let mut bx=x;
        for (label,action,bw) in [(tr("Save").to_string(),Action::Health(HealthAction::SaveHabit),64.0),(tr("Done/Undo").to_string(),Action::Health(HealthAction::MarkDoneHabit),84.0),(tr("Snooze").to_string(),Action::Health(HealthAction::SnoozeHabit),64.0),(tr("Delete").to_string(),Action::Health(HealthAction::DeleteHabit),64.0)] {
            let r=RectF{x:bx,y:yy,w:bw,h:26.0}; p.round_rect(r,7.0,Rgba(theme.text.0,theme.text.1,theme.text.2,0x1E)); p.text(&label,r,&TextStyle{size:10.5,weight:600,color:theme.text,align:Align::Center,..TextStyle::default()}); hits.push(HitRegion{rect:r,action,drag:false}); bx+=bw+GAP;
        }
        yy+=34.0;
        self.content_h = (yy - start_y).max(0.0);
        p.pop_clip();
        // fix hit rects to be clipped/offset? we drew in scrolled coords but hit regions were recorded in same coords.
        // Adjust: since we pushed clip and drew in scrolled space, we need to convert hit regions to screen space? 
        // Painter uses same coords; hit regions are in same coord space as drawing. But we drew content at y - scroll (visual moved up).
        // Our hit regions used those same y values (scrolled). That's correct for drawing and hit-testing (both in same space).
        // But we must also clip hits to view.
        let top=view.y; let bot=view.y+view.h;
        let mut kept: Vec<HitRegion> = hits.drain(..).collect();
        let mut tail = kept.split_off(hits_start);
        tail.retain(|h| !(h.rect.y + h.rect.h < top-2.0 || h.rect.y > bot+2.0));
        kept.extend(tail);
        *hits = kept;
        // report scroll
        crate::ui::scroll::report(view, self.scroll, self.content_h, false, 40.0);
        let max_scroll = (self.content_h - view.h).max(0.0);
        if self.scroll > max_scroll { self.scroll = max_scroll; }
    }

    fn handle_health_action(&mut self, a:HealthAction, ctx:&mut Ctx) {
        self.sync_cfg(ctx);
        match a {
            HealthAction::Tab(t)=>{ if t==HealthTab::Habits && self.tab==HealthTab::Habits { self.habits_mode=HabitsMode::List; self.active_field=0; self.name.release(); self.note.release(); } else { self.tab=t; if t==HealthTab::Habits { /* keep mode */ } } self.scroll=0.0; }
            HealthAction::AddWater(ml)=>{ crate::reminders::stop(crate::reminders::ReminderKind::Water); let at=self.now(); self.wstate.rollover(crate::calendar::dates::Day::from_number(at.div_euclid(crate::calendar::words::DAY_MIN)).number()); self.wstate.drink(ml,at); self.wstate.next_due_min=None; self.rearm_water_ctx(ctx); }
            HealthAction::UndoWater=>{ crate::reminders::stop(crate::reminders::ReminderKind::Water); self.wstate.undo_last(); self.wstate.next_due_min=None; self.rearm_water_ctx(ctx); }
            HealthAction::SnoozeWater=>{ crate::reminders::stop(crate::reminders::ReminderKind::Water); let before=self.wstate.clone(); let until=self.now()+self.w_snooze.clamp(5,120) as i64; self.wstate.snooze(until); if self.persist_water(&before) { wsched::arm_at(ctx.tx, until); } }
            HealthAction::TogglePauseWater=>{ crate::reminders::stop(crate::reminders::ReminderKind::Water); let now=self.now(); if self.wstate.is_paused(now){ self.wstate.resume(); self.wstate.next_due_min=None; self.rearm_water_ctx(ctx);} else { self.wstate.pause_until(now+120); self.rearm_water_ctx(ctx);} }
            HealthAction::ResetWater=>{ self.wstate.reset_today(crate::calendar::dates::Day::today().number()); self.wstate.next_due_min=None; self.rearm_water_ctx(ctx); }
            HealthAction::SelectHabit(i)=>{ self.load_draft_from(i); self.habits_mode=HabitsMode::Edit; self.scroll=0.0; }
            HealthAction::NewHabit(kind)=>{ self.new_draft(kind); self.habits_mode=HabitsMode::Edit; self.scroll=0.0; self.active_field=1; self.name.focus(ctx.hwnd); }
            HealthAction::FocusName=>{ self.active_field=1; self.note.release(); self.name.focus(ctx.hwnd); }
            HealthAction::FocusNote=>{ self.active_field=2; self.name.release(); self.note.focus(ctx.hwnd); }
            HealthAction::SaveHabit=>{ self.save_draft(ctx); self.name.release(); self.note.release(); self.active_field=0; self.habits_mode=HabitsMode::List; }
            HealthAction::DeleteHabit=>{ if let Some(id)=self.editing_id { let before=self.hdata.clone(); self.hdata.remove_item(id); if self.persist_habits(&before) { self.new_draft(self.draft_kind); self.rearm_habits_ctx(ctx);} } self.name.release(); self.note.release(); self.active_field=0; self.habits_mode=HabitsMode::List; }
            HealthAction::StopSound=>{ crate::reminders::stop_all(); }
            HealthAction::MarkDoneHabit=>{ self.mark_done_selected(ctx); }
            HealthAction::SnoozeHabit=>{ self.snooze_selected(ctx); }
            HealthAction::Kind(k)=>{ self.draft_kind=k; }
            HealthAction::Days(d)=>{ self.draft_days=d; }
            HealthAction::HourDelta(d)=>{ let v=self.draft_hour as i16 + d; self.draft_hour=((v%24+24)%24) as u8; }
            HealthAction::MinuteDelta(d)=>{ let v=self.draft_min as i16 + d; self.draft_min=((v%60+60)%60) as u8; }
            HealthAction::AddTime=>{ let t=self.draft_hour as u16*60 + self.draft_min as u16; if !self.draft_times.contains(&t){ self.draft_times.push(t); self.draft_times.sort_unstable(); } }
            HealthAction::RemoveTime(i)=>{ if i<self.draft_times.len(){ self.draft_times.remove(i); } }
            HealthAction::ToggleHabitEnabled=>{ self.draft_enabled=!self.draft_enabled; }
            HealthAction::ToggleHabitPopup=>{ self.draft_popup=!self.draft_popup; }
            HealthAction::ToggleHabitSound=>{ self.draft_sound=!self.draft_sound; }
            HealthAction::SnoozeDelta(d)=>{ let v=self.draft_snooze as i32 + d; self.draft_snooze=v.clamp(5,120) as u32; }
        }
    }

    fn handle_habit_action(&mut self, a:crate::habits::HabitsAction, ctx:&mut Ctx) {
        match a {
            crate::habits::HabitsAction::FocusName=>{ self.active_field=1; self.note.release(); self.name.focus(ctx.hwnd); }
            crate::habits::HabitsAction::Add(kind)=>{ self.new_draft(kind); self.habits_mode=HabitsMode::Edit; self.active_field=1; self.name.focus(ctx.hwnd); }
            crate::habits::HabitsAction::Select(i)=>{ self.load_draft_from(i); self.habits_mode=HabitsMode::Edit; }
            crate::habits::HabitsAction::MarkDone(i)=>{ self.selected=Some(i); self.load_draft_from(i); self.mark_done_selected(ctx); }
            crate::habits::HabitsAction::Snooze(i)=>{ self.selected=Some(i); self.load_draft_from(i); self.snooze_selected(ctx); }
            crate::habits::HabitsAction::ToggleEnabled(i)=>{ let before=self.hdata.clone(); if let Some(it)=self.hdata.items.get_mut(i){ it.enabled=!it.enabled; if self.persist_habits(&before) { self.rearm_habits_ctx(ctx);} } }
            crate::habits::HabitsAction::Delete(i)=>{ if let Some(it)=self.hdata.items.get(i){ let id=it.id; let before=self.hdata.clone(); self.hdata.remove_item(id); if self.persist_habits(&before) { self.new_draft(self.draft_kind); self.rearm_habits_ctx(ctx);} } self.name.release(); self.note.release(); self.active_field=0; self.habits_mode=HabitsMode::List; }
            crate::habits::HabitsAction::AddTime(i)=>{ self.selected=Some(i); self.load_draft_from(i); let t=self.draft_hour as u16*60+self.draft_min as u16; if !self.draft_times.contains(&t){ self.draft_times.push(t); self.draft_times.sort_unstable(); } self.save_draft(ctx); }
            crate::habits::HabitsAction::RemoveTime(_)=>{}
            crate::habits::HabitsAction::CycleDays(i)=>{ self.selected=Some(i); self.load_draft_from(i); self.draft_days = match self.draft_days { HabitDays::Daily=>HabitDays::Weekdays, HabitDays::Weekdays=>HabitDays::Weekends, HabitDays::Weekends=>HabitDays::Daily }; self.save_draft(ctx); }
        }
    }
}

impl Drop for HealthPanel {
    fn drop(&mut self) {
        wsched::disarm(); hsched::disarm();
        crate::reminders::stop(crate::reminders::ReminderKind::Water);
        crate::reminders::stop(crate::reminders::ReminderKind::Habit);
    }
}
