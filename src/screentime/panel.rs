//! The Screen time tab: a week, a month or a year at the left, the apps of
//! what is picked there at the right.

use std::collections::HashMap;

use windows::Win32::Graphics::Direct2D::ID2D1Bitmap1;

use super::span::{Scale, Span, change, count, month_days};
use super::watch::{Counter, read_icons};
use super::{DAYS, History, Icon, MINUTE, News, Used, short_time_text, time_text};
use crate::calendar::dates::{Day, Month, week_start};
use crate::calendar::panel::on_accent;
use crate::clipboard::panel::{clear_confirmed, tick_ms};
use crate::config::{Rgba, data_dir};
use crate::events::AppEvent;
use crate::layout::RectF;
use crate::panels::{Ctx, Panel, PanelId};
use crate::render::image::upload_pbgra;
use crate::ui::hit::{Action, HitRegion};
use crate::ui::painter::{Align, Painter, TextStyle};
use crate::i18n::{tr, trf};

const LEFT_W: f32 = 206.0;
const GAP: f32 = 18.0;
const PILL_H: f32 = 26.0;
const PILL_GAP: f32 = 4.0;
/// The room beside a pill's word, both sides together: as much as there is.
const PILL_PAD: (f32, f32) = (8.0, 24.0);
/// Below the pills: the time, what it is of, and how it compares.
const TOTAL_H: f32 = 28.0;
const NAME_H: f32 = 18.0;
const SUM_H: f32 = 15.0;
const BUTTON: f32 = 26.0;
const ROW_H: f32 = 36.0;
const ICON: f32 = 20.0;
const LABEL_H: f32 = 16.0;
/// Beside each app's bar: how long it ran in the background.
const BEHIND_W: f32 = 138.0;
const BAR_W: f32 = 18.0;
const YEAR_BAR_W: f32 = 11.0;
/// Every so many months have their name below them: all have no room.
const NAMED: usize = 3;
/// The weekdays above a month.
const WEEKDAYS_H: f32 = 13.0;
/// A week lower than this has no room for words: a low island (Open height).
const WEEK_MIN: f32 = 12.0;
/// Apps listed at most; the rest are seconds.
const MOST: usize = 30;
/// Shown again this often while open.
const TICK_MS: u32 = 5000;
const DANGER: Rgba = Rgba(0xFF, 0x6B, 0x62, 0xFF);

const GLYPH_APP: char = '\u{E7AC}';
const GLYPH_DELETE: char = '\u{E74D}';
const GLYPH_TIME: char = '\u{E823}';
const GLYPH_BACK: char = '\u{E76B}';
const GLYPH_ON: char = '\u{E76C}';

#[derive(Clone, Debug, PartialEq)]
pub enum TimeAction {
    Today,
    Show(Scale),
    /// A day (its number) of the chart.
    Day(i64),
    Month(Month),
    /// Back (-1) or forward (1).
    Move(i64),
    /// Forget everything; only the second click does it.
    Clear,
}

pub struct TimePanel {
    /// None only for pictures and tests.
    counter: Option<Counter>,
    history: History,
    /// The first day kept.
    first: Option<i64>,
    /// The older days were asked for, and have come. They are let go of when
    /// the tab closes.
    asked: bool,
    came: bool,
    span: Span,
    /// The day it was drawn last: it may be open at midnight.
    today: i64,
    week_starts: u8,
    /// None while one is read, and when an app has none.
    icons: HashMap<String, Option<ID2D1Bitmap1>>,
    scroll: f32,
    clear_armed: Option<u64>,
}

/// A bar of a chart.
struct Bar {
    ms: u64,
    on: bool,
    /// None for days still to come.
    action: Option<TimeAction>,
}

fn faint(c: Rgba, a: u8) -> Rgba {
    Rgba(c.0, c.1, c.2, a)
}

/// How wide the pills are for words this wide: together never wider than `room`.
fn pill_widths(words: &[f32], room: f32) -> Vec<f32> {
    let n = words.len() as f32;
    let room = room - PILL_GAP * (n - 1.0);
    let sum: f32 = words.iter().sum();
    let pad = ((room - sum) / n).clamp(PILL_PAD.0, PILL_PAD.1);
    let narrower = (room / (sum + pad * n)).min(1.0);
    words.iter().map(|w| (w + pad) * narrower).collect()
}

/// How strong a day's colour is, by its part of the month's longest.
fn strength(ms: u64, most: u64) -> u8 {
    let part = ms as f32 / most.max(1) as f32;
    // Most days are alike: the curve sets them apart.
    (0x30 as f32 + part.powf(1.5) * (0xFF - 0x30) as f32) as u8
}

/// What reads on the accent this strong. Glass is dark below light words, and
/// light below dark ones.
fn ink(accent: Rgba, strength: u8, text: Rgba) -> Rgba {
    let dark_words = on_accent(text).0 == 0xFF;
    let (glass, a) = (if dark_words { 225.0 } else { 40.0 }, f32::from(strength) / 255.0);
    let mix = |c: u8| (f32::from(c) * a + glass * (1.0 - a)) as u8;
    on_accent(Rgba(mix(accent.0), mix(accent.1), mix(accent.2), 0xFF))
}

/// "12% less"; what it is less than is the week, month or year before.
fn change_text(percent: i64) -> String {
    match percent {
        0 => tr("Same as before").into(),
        p if p < 0 => trf("{}% less", &[&-p]),
        p => trf("{}% more", &[&p]),
    }
}

impl TimePanel {
    /// It is counted from the start, whether the tab is opened or not.
    pub fn new() -> Self {
        TimePanel { counter: Some(Counter::start(data_dir().join("screentime.json"))), ..Self::bare() }
    }

    fn bare() -> Self {
        let today = Day::today().number();
        TimePanel {
            counter: None,
            history: History::default(),
            first: None,
            asked: false,
            came: false,
            span: Span::today(today),
            today,
            week_starts: 0,
            icons: HashMap::new(),
            scroll: 0.0,
            clear_armed: None,
        }
    }

    /// Takes what was counted so far.
    fn see(&mut self) {
        let today = Day::today().number();
        self.span = self.span.passed(self.today, today);
        self.today = today;
        if let Some(c) = &self.counter {
            let (recent, first) = c.log(today);
            self.history.renew(recent);
            self.first = first;
        }
    }

    /// And what drawing it needs: the older days, and the apps' icons.
    fn read(&mut self, ctx: &Ctx) {
        self.see();
        if let Some(c) = &self.counter
            && !self.asked
            && self.span.needs_older(self.today)
        {
            self.asked = true;
            c.read_older(ctx.tx.clone());
        }
        let mut bare = Vec::new();
        for Used { name, .. } in self.history.apps(self.span.days(self.today)).into_iter().take(MOST) {
            // Where an app is may be known only from the older days.
            if !self.icons.contains_key(&name)
                && let Some(exe) = self.history.exe(&name).map(String::from)
            {
                self.icons.insert(name.clone(), None);
                bare.push((name, exe));
            }
        }
        if !bare.is_empty() {
            read_icons(bare, ctx.tx.clone());
        }
    }

    fn let_go(&mut self) {
        self.history = History::default();
        (self.asked, self.came) = (false, false);
    }

    fn draw_pills(&self, p: &mut Painter, r: RectF, hits: &mut Vec<HitRegion>) {
        let theme = p.theme.clone();
        let is_today = self.span.is_today(self.today);
        let shown = |scale| !is_today && self.span.scale == scale;
        let pills = [
            (tr("Today"), TimeAction::Today, is_today),
            (tr("7 days"), TimeAction::Show(Scale::Week), shown(Scale::Week)),
            (tr("Month"), TimeAction::Show(Scale::Month), shown(Scale::Month)),
            (tr("Year"), TimeAction::Show(Scale::Year), shown(Scale::Year)),
        ];
        let st = TextStyle { size: 12.0, weight: 600, color: theme.subtext, align: Align::Center, ..TextStyle::default() };
        let words: Vec<f32> = pills.iter().map(|(label, ..)| p.text_width(label, &st).ceil()).collect();
        let mut x = r.x;
        for ((label, action, on), w) in pills.into_iter().zip(pill_widths(&words, r.w)) {
            let b = RectF { x, w, ..r };
            if on {
                p.round_rect(b, b.h / 2.0, faint(theme.text, 0x1F));
            }
            p.text(label, b, &TextStyle { color: if on { theme.text } else { theme.subtext }, ..st });
            hits.push(HitRegion { rect: b, action: Action::Time(action), drag: false });
            x += w + PILL_GAP;
        }
    }

    /// The time, and the bin at its end.
    fn draw_total(&self, p: &mut Painter, r: RectF, hits: &mut Vec<HitRegion>) {
        let theme = p.theme.clone();
        let end = r.x + r.w;
        let bin = if clear_confirmed(self.clear_armed, tick_ms()) {
            let st = TextStyle { size: 12.0, weight: 600, color: DANGER, align: Align::Center, ..TextStyle::default() };
            let w = (p.text_width(tr("Clear?"), &st).ceil() + 20.0).max(66.0);
            let b = RectF { x: end - w, y: r.y + 1.0, w, h: PILL_H };
            p.round_rect(b, b.h / 2.0, faint(DANGER, 0x33));
            p.text(tr("Clear?"), b, &st);
            b
        } else {
            let b = RectF { x: end - BUTTON, y: r.y + 1.0, w: BUTTON, h: PILL_H };
            p.icon(GLYPH_DELETE, b, 12.0, theme.subtext);
            b
        };
        hits.push(HitRegion { rect: bin, action: Action::Time(TimeAction::Clear), drag: false });
        let total = self.history.total(self.span.days(self.today));
        let (words, room) = (short_time_text(total), bin.x - r.x - 4.0);
        let st = TextStyle { size: 24.0, weight: 600, color: theme.text, ..TextStyle::default() };
        // Smaller while the bin asks: it takes some of the room.
        let size = (st.size * room / (p.text_width(&words, &st).ceil() + 2.0)).min(st.size);
        // Higher than its line: letters reach below it in some languages.
        p.text(&words, RectF { y: r.y - 3.0, w: room, h: r.h + 6.0, ..r }, &TextStyle { size, ..st });
    }

    /// What it is the time of, between the arrows' room and the edge.
    fn draw_name(&self, p: &mut Painter, r: RectF, hits: &mut Vec<HitRegion>) {
        let theme = p.theme.clone();
        let on = RectF { x: r.x + r.w - BUTTON, y: r.y - 1.0, w: BUTTON, h: r.h + 2.0 };
        let back = RectF { x: on.x - BUTTON, ..on };
        for (cell, glyph, by) in [(back, GLYPH_BACK, -1), (on, GLYPH_ON, 1)] {
            let can = self.span.can_move(by, self.first, self.today);
            p.icon(glyph, cell, 10.0, if can { theme.text } else { faint(theme.text, 0x38) });
            if can {
                hits.push(HitRegion { rect: cell, action: Action::Time(TimeAction::Move(by)), drag: false });
            }
        }
        p.text(&self.span.text(self.today), RectF { w: back.x - r.x - 2.0, ..r }, &TextStyle { size: 12.0, color: theme.subtext, ..TextStyle::default() });
    }

    /// How much more than the time before, in percent; only when that was
    /// counted from its first day on.
    fn change(&self) -> Option<i64> {
        let (these, before) = self.span.compared(self.today)?;
        if self.first? > *before.start() || (self.span.needs_older(self.today) && !self.came) {
            return None;
        }
        let of = |days: std::ops::RangeInclusive<i64>| (self.history.total(days.clone()), count(&days));
        change(of(these), of(before))
    }

    fn draw_sum(&self, p: &mut Painter, r: RectF) {
        if self.span.day.is_some() {
            return;
        }
        let days = self.span.days(self.today);
        let used = self.history.used_days(days.clone());
        if used == 0 {
            return;
        }
        let st = TextStyle { size: 11.5, color: p.theme.subtext, ..TextStyle::default() };
        let mut w = r.w;
        if let Some(percent) = self.change() {
            let st = TextStyle { weight: 600, align: Align::Right, ..st };
            let words = change_text(percent);
            let own = p.text_width(&words, &st).ceil() + 2.0;
            // The arrows above it have some air at their sides.
            p.text(&words, RectF { x: r.x + r.w - own - 7.0, w: own, ..r }, &st);
            w -= own + 13.0;
        }
        p.text(&trf("{} a day", &[&time_text(self.history.total(days) / used as u64)]), RectF { w, ..r }, &st);
    }

    fn draw_chart(&self, p: &mut Painter, r: RectF, hits: &mut Vec<HitRegion>) {
        match self.span.scale {
            Scale::Week => self.draw_week(p, r, hits),
            Scale::Month => self.draw_month(p, r, hits),
            Scale::Year => self.draw_year(p, r, hits),
        }
    }

    /// Bars side by side; a click on one shows its apps.
    fn draw_bars(&self, p: &mut Painter, r: RectF, bar_w: f32, bars: Vec<Bar>, hits: &mut Vec<HitRegion>) {
        let theme = p.theme.clone();
        let most = bars.iter().map(|b| b.ms).max().unwrap_or(0).max(1) as f32;
        let w = r.w / bars.len() as f32;
        let room = r.h - LABEL_H - 4.0;
        for (i, Bar { ms, on, action }) in bars.into_iter().enumerate() {
            let cell = RectF { x: r.x + i as f32 * w, w, ..r };
            let h = (ms as f32 / most * room).max(3.0);
            let bar = RectF { x: cell.x + (w - bar_w) / 2.0, y: r.y + room - h, w: bar_w, h };
            let color = if ms == 0 { faint(theme.text, 0x1C) } else if on { theme.accent } else { faint(theme.text, 0x40) };
            p.round_rect(bar, (bar_w / 3.0).min(h / 2.0), color);
            if let Some(action) = action {
                hits.push(HitRegion { rect: cell, action: Action::Time(action), drag: false });
            }
        }
    }

    fn draw_week(&self, p: &mut Painter, r: RectF, hits: &mut Vec<HitRegion>) {
        let theme = p.theme.clone();
        let picked = self.span.days(self.today);
        let days = self.span.chart();
        let bars = days.clone().map(|d| Bar { ms: self.history.total(d..=d), on: picked.contains(&d), action: Some(TimeAction::Day(d)) });
        self.draw_bars(p, r, BAR_W, bars.collect(), hits);
        let w = r.w / DAYS as f32;
        for (i, d) in days.enumerate() {
            let on = picked.contains(&d);
            let st = TextStyle { size: 11.0, weight: if on { 600 } else { 400 }, color: if on { theme.text } else { theme.subtext }, align: Align::Center, ..TextStyle::default() };
            p.text(&Day::from_number(d).text("ddd"), RectF { x: r.x + i as f32 * w, y: r.y + r.h - LABEL_H, w, h: LABEL_H }, &st);
        }
    }

    /// The twelve months; a click opens one.
    fn draw_year(&self, p: &mut Painter, r: RectF, hits: &mut Vec<HitRegion>) {
        let year = self.span.month().year;
        let months: Vec<Month> = (1..=12).map(|month| Month { year, month }).collect();
        let bars = months.iter().map(|m| Bar {
            ms: self.history.total(month_days(*m)),
            on: true,
            action: (m.first().number() <= self.today).then_some(TimeAction::Month(*m)),
        });
        self.draw_bars(p, r, YEAR_BAR_W, bars.collect(), hits);
        let w = r.w / 12.0;
        let st = TextStyle { size: 11.0, color: p.theme.subtext, ..TextStyle::default() };
        for (i, m) in months.iter().enumerate().step_by(NAMED) {
            // Below its bar's left side.
            let x = r.x + i as f32 * w + (w - YEAR_BAR_W) / 2.0;
            p.text(&m.first().text("MMM"), RectF { x, y: r.y + r.h - LABEL_H, w: w * NAMED as f32 - 4.0, h: LABEL_H }, &st);
        }
    }

    /// The month as a calendar; the longer a day, the stronger its colour.
    fn draw_month(&self, p: &mut Painter, r: RectF, hits: &mut Vec<HitRegion>) {
        let theme = p.theme.clone();
        let days = self.span.chart();
        let (from, to) = (*days.start(), *days.end());
        let grid = self.span.month().grid(self.week_starts);
        let cw = r.w / 7.0;
        let name = TextStyle { size: 10.0, weight: 600, color: theme.subtext, align: Align::Center, ..TextStyle::default() };
        let lead = from - grid[0].number();
        // Only as many weeks as it has: four to six.
        let weeks = ((lead + count(&days) + 6) / 7) as f32;
        let words = (r.h - WEEKDAYS_H - 1.0) / weeks >= WEEK_MIN;
        if words {
            for (i, d) in grid[..7].iter().enumerate() {
                p.text(&d.text("ddd"), RectF { x: r.x + i as f32 * cw, w: cw, h: WEEKDAYS_H, ..r }, &name);
            }
        }
        let top = r.y + if words { WEEKDAYS_H + 1.0 } else { 0.0 };
        let ch = (r.y + r.h - top) / weeks;
        let most = days.clone().map(|d| self.history.total(d..=d)).max().unwrap_or(0);
        for d in from..=to {
            let i = lead + d - from;
            let cell = RectF { x: r.x + (i % 7) as f32 * cw, y: top + (i / 7) as f32 * ch, w: cw, h: ch };
            let mark = RectF { x: cell.x + 1.0, y: cell.y + 1.0, w: cw - 2.0, h: ch - 2.0 };
            let ms = self.history.total(d..=d);
            let color = if ms > 0 {
                let a = strength(ms, most);
                p.round_rect(mark, 4.0, faint(theme.accent, a));
                ink(theme.accent, a, theme.text)
            } else if d <= self.today {
                p.round_rect(mark, 4.0, faint(theme.text, 0x10));
                theme.subtext
            } else {
                faint(theme.subtext, theme.subtext.3 / 2)
            };
            if self.span.day == Some(d) {
                p.round_rect_stroke(mark, 4.0, 1.5, theme.text);
            }
            let weight = if d == self.today || self.span.day == Some(d) { 700 } else { 400 };
            if words {
                p.text(&(d - from + 1).to_string(), cell, &TextStyle { size: 10.0, weight, color, align: Align::Center, ..TextStyle::default() });
            }
            if d <= self.today {
                hits.push(HitRegion { rect: cell, action: Action::Time(TimeAction::Day(d)), drag: false });
            }
        }
    }

    fn draw_apps(&mut self, p: &mut Painter, r: RectF) {
        let theme = p.theme.clone();
        let apps = self.history.apps(self.span.days(self.today));
        let Some(most) = apps.first().map(|a| a.front.max(1) as f32) else {
            // Still being read: it is there in a moment.
            if self.asked && !self.came {
                return;
            }
            let mid = r.y + r.h / 2.0;
            let st = TextStyle { size: 13.5, weight: 600, color: theme.text, align: Align::Center, ..TextStyle::default() };
            p.icon(GLYPH_TIME, RectF { y: mid - 44.0, h: 30.0, ..r }, 24.0, theme.subtext);
            p.text(tr("Nothing counted here yet"), RectF { y: mid - 6.0, h: 20.0, ..r }, &st);
            p.text(tr("It stays on your PC. Off in Settings, Tabs."), RectF { y: mid + 14.0, h: 18.0, ..r }, &TextStyle { size: 12.0, weight: 400, color: theme.subtext, ..st });
            return;
        };
        let shown = apps.len().min(MOST);
        let any_behind = apps.iter().any(|a| a.behind >= MINUTE);
        self.scroll = self.scroll.min(shown as f32 * ROW_H - r.h).max(0.0);
        crate::ui::scroll::report(r, self.scroll, shown as f32 * ROW_H, false, ROW_H);
        p.push_clip(r);
        for (i, Used { name, front, behind }) in apps.iter().take(shown).enumerate() {
            let row = RectF { y: r.y + i as f32 * ROW_H - self.scroll, h: ROW_H, ..r };
            if row.y + row.h <= r.y || row.y >= r.y + r.h {
                continue;
            }
            let icon = RectF { x: row.x, y: row.y + (ROW_H - ICON) / 2.0 - 1.0, w: ICON, h: ICON };
            match self.icons.get(name).and_then(Option::as_ref) {
                Some(b) => p.scaled_image(b, icon),
                None => p.icon(GLYPH_APP, icon, 16.0, theme.subtext),
            }
            let st = TextStyle { size: 12.5, color: theme.text, ..TextStyle::default() };
            let (x, words) = (row.x + ICON + 10.0, time_text(*front));
            let soft = TextStyle { size: 12.0, color: theme.subtext, align: Align::Right, ..st };
            let tw = p.text_width(&words, &soft).ceil() + 2.0;
            let line = RectF { x, y: row.y + 3.0, w: row.x + row.w - x, h: 18.0 };
            p.text(name, RectF { w: line.w - tw - 8.0, ..line }, &st);
            p.text(&words, RectF { x: line.x + line.w - tw, w: tw, ..line }, &soft);
            if *behind >= MINUTE {
                let st = TextStyle { size: 11.0, ..soft };
                p.text(&trf("+{} background", &[&time_text(*behind)]), RectF { x: line.x + line.w - BEHIND_W, y: row.y + 18.0, w: BEHIND_W, h: 15.0 }, &st);
            }
            let w = if any_behind { line.w - BEHIND_W - 8.0 } else { line.w };
            p.progress(RectF { x, y: row.y + 24.0, w, h: 3.0 }, *front as f32 / most, theme.accent);
        }
        p.pop_clip();
    }
}

impl Panel for TimePanel {
    fn id(&self) -> PanelId {
        PanelId::ScreenTime
    }

    fn on_open(&mut self, ctx: &mut Ctx) {
        self.week_starts = week_start();
        self.today = Day::today().number();
        self.span = Span::today(self.today);
        self.scroll = 0.0;
        self.read(ctx);
    }

    fn on_close(&mut self, _ctx: &mut Ctx) {
        self.clear_armed = None;
        // The icons of the last days stay; those of long ago go too.
        let recent = self.history.recent.known();
        self.icons.retain(|name, icon| icon.is_some() && recent.contains_key(name));
        self.let_go();
    }

    fn draw(&mut self, p: &mut Painter, area: RectF, hits: &mut Vec<HitRegion>) {
        self.see();
        self.clear_armed = self.clear_armed.filter(|t| clear_confirmed(Some(*t), tick_ms()));
        let left = RectF { w: LEFT_W, ..area };
        self.draw_pills(p, RectF { h: PILL_H, ..left }, hits);
        let line = RectF { x: left.x + 2.0, w: left.w - 2.0, ..left };
        let mut y = left.y + PILL_H + 4.0;
        self.draw_total(p, RectF { y, h: TOTAL_H, ..line }, hits);
        y += TOTAL_H;
        self.draw_name(p, RectF { y, h: NAME_H, ..line }, hits);
        y += NAME_H;
        self.draw_sum(p, RectF { y, h: SUM_H, ..line });
        y += SUM_H + 4.0;
        self.draw_chart(p, RectF { y, h: left.y + left.h - y, ..left }, hits);
        let x = area.x + LEFT_W + GAP;
        self.draw_apps(p, RectF { x, w: area.x + area.w - x, ..area });
    }

    fn on_action(&mut self, a: &Action, ctx: &mut Ctx) -> bool {
        let Action::Time(a) = a else { return false };
        self.scroll = 0.0;
        let today = self.today;
        match a {
            TimeAction::Today => self.span = Span::today(today),
            TimeAction::Show(scale) => self.span = self.span.scaled(*scale, today),
            // Today is there from the start: clicking it is no wish for the week.
            TimeAction::Day(d) if *d == today && self.span.is_today(today) => {}
            TimeAction::Day(d) => self.span = self.span.picked(*d),
            TimeAction::Month(m) => self.span = Span::of_month(*m),
            TimeAction::Move(by) => self.span = self.span.moved(*by, today),
            TimeAction::Clear if !clear_confirmed(self.clear_armed, tick_ms()) => self.clear_armed = Some(tick_ms()),
            TimeAction::Clear => {
                self.clear_armed = None;
                self.counter.iter().for_each(Counter::clear);
                self.let_go();
                self.span = Span::today(today);
            }
        }
        self.read(ctx);
        true
    }

    fn on_event(&mut self, e: &AppEvent, ctx: &mut Ctx) -> bool {
        let AppEvent::ScreenTime(news) = e else { return false };
        match news {
            // After the tab was closed or cleared they are too late.
            News::Older(_) if !self.asked => return false,
            News::Older(older) => {
                self.history.read(older.clone());
                self.came = true;
                self.read(ctx);
            }
            News::Icons(icons) => {
                for Icon { name, size, pixels } in icons {
                    self.icons.insert(name.clone(), upload_pbgra(ctx.dev, size.0, size.1, pixels).ok());
                }
            }
        }
        true
    }

    fn tick_ms(&self) -> Option<u32> {
        Some(if self.clear_armed.is_some() { 500 } else { TICK_MS })
    }

    fn smooth_wheel(&self) -> bool {
        true
    }

    fn set_scroll(&mut self, v: f32) {
        self.scroll = v;
    }

    fn on_wheel(&mut self, delta: i32) -> bool {
        self.scroll -= delta as f32 / 120.0 * ROW_H;
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    use crate::screentime::{App, Log};
    use crate::ui::painter::shot;

    #[test]
    fn the_pills_share_the_room_there_is() {
        let wide = pill_widths(&[30.0, 30.0, 30.0, 20.0], 206.0);
        assert!(wide.iter().sum::<f32>() + 3.0 * PILL_GAP <= 206.01 && wide[0] > 40.0);
        // Long words: closer together, and never past the edge.
        let long = pill_widths(&[70.0, 60.0, 60.0, 50.0], 206.0);
        assert!((long.iter().sum::<f32>() + 3.0 * PILL_GAP - 206.0).abs() < 0.1);
        assert_eq!(pill_widths(&[10.0, 10.0], 206.0), [34.0, 34.0]);
    }

    #[test]
    fn a_longer_day_has_a_stronger_colour() {
        assert!(strength(1, 100) < strength(50, 100) && strength(50, 100) < strength(100, 100));
        assert_eq!((strength(100, 100), strength(0, 0)), (0xFF, 0x30));
    }

    #[test]
    fn the_number_reads_on_every_strength() {
        let (white, black) = (Rgba(0xFF, 0xFF, 0xFF, 0xFF), Rgba(0x10, 0x10, 0x12, 0xFF));
        let yellow = Rgba(0xFF, 0xD0, 0x40, 0xFF);
        assert_eq!((ink(yellow, 0x30, white), ink(yellow, 0xFF, white)), (white, black));
        let navy = Rgba(0x10, 0x20, 0x80, 0xFF);
        assert_eq!((ink(navy, 0x30, black), ink(navy, 0xFF, black)), (black, white));
    }

    #[test]
    fn a_change_is_said_in_words() {
        assert_eq!([change_text(-12), change_text(0), change_text(30)], ["12% less", "Same as before", "30% more"]);
    }

    #[test]
    fn nothing_is_compared_with_days_before_the_first() {
        let mut t = TimePanel::bare();
        let today = t.today;
        (0..14).for_each(|back| t.history.recent.add(today - back, &App { name: "a".into(), exe: String::new() }, if back < 7 { 50 } else { 100 }));
        t.span = Span::today(today).scaled(Scale::Week, today);
        t.first = Some(today - 13);
        assert_eq!(t.change(), Some(-50));
        t.first = Some(today - 12);
        assert_eq!(t.change(), None);
    }

    /// A year and more of made-up days.
    fn filled(p: &mut Painter) -> TimePanel {
        let mut t = TimePanel::bare();
        let today = t.today;
        let apps = [
            ("Browser", '\u{E774}', Rgba(0x2B, 0x7C, 0xD3, 0xFF), 124),
            ("Code editor", '\u{E943}', Rgba(0x3A, 0x8F, 0xB7, 0xFF), 96),
            ("Chat", '\u{E8BD}', Rgba(0x58, 0x65, 0xF2, 0xFF), 41),
            ("Space Racer: Anniversary Edition Remastered", '\u{E7FC}', Rgba(0xD2, 0x5B, 0x3B, 0xFF), 35),
            ("Music", '\u{E8D6}', Rgba(0x1D, 0xA8, 0x5A, 0xFF), 18),
            ("Photos", '\u{EB9F}', Rgba(0xE0, 0x9A, 0x38, 0xFF), 7),
            ("Notepad", '\u{E70B}', Rgba(0x6C, 0x74, 0x80, 0xFF), 0),
        ];
        let mut older = Log::default();
        for back in 0..700 {
            let part = match back {
                0..7 => [100, 125, 75, 110, 40, 85, 60][back as usize],
                _ if back % 23 == 0 => continue,
                _ => 30 + (back * 37 % 101) as u64 + (back / 30 * 53 % 60) as u64,
            };
            let to = if back < 14 { &mut t.history.recent } else { &mut older };
            for (name, _, _, minutes) in apps {
                to.add(today - back, &App { name: name.into(), exe: String::new() }, minutes * 600 * part);
            }
        }
        for (name, minutes) in [("Chat", 185), ("Music", 142), ("Browser", 75), ("Code editor", 34)] {
            t.history.recent.add_behind(today, name, minutes * 60_000);
        }
        t.history.older = Arc::new(older);
        t.first = Some(today - 699);
        (t.asked, t.came) = (true, true);
        for (name, glyph, c, _) in apps {
            let icon = shot::app_icon(p, 40, glyph, c);
            t.icons.insert(name.into(), Some(icon));
        }
        t
    }

    #[test]
    #[ignore = "a picture for the README"]
    fn picture_screentime() {
        shot::tab(PanelId::ScreenTime, |p, area, hits| {
            let mut t = filled(p);
            // Whole whatever the date is.
            t.span = Span::today(t.today).scaled(Scale::Month, t.today).moved(-1, t.today);
            t.draw(p, area, hits);
        });
    }

    fn whole(t: &TimePanel, scale: Scale) -> Span {
        Span::today(t.today).scaled(scale, t.today)
    }

    /// Its other looks. NP_LANG: in another language.
    #[test]
    #[ignore = "pictures to look at"]
    fn look_screentime() {
        if let Ok(code) = std::env::var("NP_LANG") {
            crate::i18n::apply(&code);
        }
        let look = |name: &str, change: fn(&mut TimePanel)| {
            shot::tab_as(&format!("screentime-{name}"), PanelId::ScreenTime, |p, area, hits| {
                let mut t = filled(p);
                change(&mut t);
                t.draw(p, area, hits);
            });
        };
        look("today", |_| ());
        look("empty", |t| *t = TimePanel::bare());
        look("week", |t| t.span = whole(t, Scale::Week));
        look("week-before", |t| t.span = whole(t, Scale::Week).moved(-1, t.today));
        look("month", |t| t.span = whole(t, Scale::Month));
        look("day-of-month", |t| t.span = whole(t, Scale::Month).moved(-1, t.today).picked(*whole(t, Scale::Month).moved(-1, t.today).chart().start() + 9));
        look("year", |t| t.span = whole(t, Scale::Year));
        look("year-before", |t| t.span = whole(t, Scale::Year).moved(-1, t.today));
        look("clear", |t| t.clear_armed = Some(tick_ms()));
        // The lowest island there is.
        shot::tab_as("screentime-low", PanelId::ScreenTime, |p, area, hits| {
            let mut t = filled(p);
            t.span = whole(&t, Scale::Month);
            t.draw(p, RectF { h: area.h - 60.0, ..area }, hits);
        });
    }
}
