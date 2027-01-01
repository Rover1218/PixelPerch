//! The Widgets tab: three tiles side by side.

use std::f32::consts::TAU;

use windows::Foundation::Numerics::Vector2;
use windows::Win32::System::Diagnostics::Debug::MessageBeep;
use windows::Win32::UI::WindowsAndMessaging::MB_ICONINFORMATION;

use super::drives::{self, Drive, LINE_H};
use super::sky::{self, Sky};
use super::timer::{self, State, Timer, left_text, now_ms};
use super::weather::{self, Choice, DAYS, DayAhead, Report, Trouble, degrees, degrees_unit};
use crate::config::{Rgba, TempUnit, Theme};
use crate::events::AppEvent;
use crate::i18n::{tr, trf};
use crate::layout::RectF;
use crate::log;
use crate::panels::{Ctx, Panel, PanelId};
use crate::popups::PopupKind;
use crate::settings::edit::{save_key, save_keys, toml_string};
use crate::ui::field::Field;
use crate::ui::hit::{Action, HitRegion};
use crate::ui::painter::{Align, Painter, TextStyle};

const GAP: f32 = 8.0;
/// The tab's width, as asked in #55: half for the weather, about a third for
/// the drives, and the rest for the timer's compact list.
const WEATHER_SHARE: f32 = 0.50;
const DRIVES_SHARE: f32 = 0.31;
/// Between a drive's name and its free space, at least.
const WORDS_APART: f32 = 8.0;
/// Never narrower than this, so its list and ring still fit.
const TIMER_MIN_W: f32 = 96.0;
/// The timer's name above its list of minutes.
const TIMER_HEAD: f32 = 28.0;
/// A minute button is never shorter than this to click; a short island
/// gets them two by two instead of in a list.
const MINUTE_MIN_H: f32 = 22.0;
const MINUTE_GAP: f32 = 4.0;
/// The pause and stop buttons under the ring, and their distance from its middle.
const TIMER_BUTTON: f32 = 32.0;
const BUTTON_SPREAD: f32 = 19.0;
const PAD: f32 = 14.0;
const RADIUS: f32 = 16.0;
const TILE_ALPHA: u8 = 0x12;
const BUTTON_ALPHA: u8 = 0x1C;
/// A drive's card: its corners, and the room beside its words.
const CARD_RADIUS: f32 = 9.0;
const CARD_SIDE: f32 = 10.0;
const CARD_SIDE_NARROW: f32 = 4.0;
const DRIVES_HEAD: f32 = 22.0;
const TICK_MS: u32 = 1000;
const FRESH_MS: u64 = 30 * 60_000;
/// After a failure, opening the tab again tries once more.
const RETRY_MS: u64 = 20_000;
/// The places to choose from: the words above them, and one's row.
const PLACES_HEAD: f32 = 24.0;
const PLACE_ROW: f32 = 26.0;
/// The countdown ring at most; a narrow tile gets a smaller one.
const RING: f32 = 104.0;
const RING_W: f32 = 6.0;
const MINUTES: [u32; 4] = [5, 15, 25, 60];
/// The most minutes a typed timer may have.
const CUSTOM_MOST: u32 = 999;

const GLYPH_EDIT: char = '\u{E70F}';
const GLYPH_PAUSE: char = '\u{E769}';
const GLYPH_PLAY: char = '\u{E768}';
const GLYPH_STOP: char = '\u{E711}';
const GLYPH_DONE: char = '\u{E73E}';

#[derive(Clone, Debug, PartialEq)]
pub enum WidgetAction {
    /// Type (another) place for the weather.
    EditPlace,
    /// The weather is for this one of the places found.
    ChoosePlace(usize),
    SwitchUnit,
    Start(u32),
    /// Type a number of minutes of one's own.
    CustomTime,
    PauseOrGoOn,
    Stop,
    /// The timer key: start, pause or go on.
    TimerKey,
    /// Show this drive in File Explorer.
    OpenDrive(char),
}

#[derive(Default)]
pub struct WidgetsPanel {
    /// The place from the settings, as typed.
    place: String,
    /// The chosen place itself (name, country, coordinates), when saved.
    chosen: Option<(String, String, (f64, f64))>,
    units: TempUnit,
    field: Field,
    editing: bool,
    /// The name being looked for, and the places that have it.
    finding: Option<String>,
    choices: Vec<Choice>,
    report: Option<Report>,
    trouble: Option<Trouble>,
    /// When the weather was last asked for, and whether an answer is due.
    asked: Option<u64>,
    waiting: bool,
    drives: Vec<Drive>,
    timer: Timer,
    /// The minutes being typed, while they are.
    custom: Option<Field>,
    popups: Vec<PopupKind>,
}

fn faint(c: Rgba, a: u8) -> Rgba {
    Rgba(c.0, c.1, c.2, a)
}

fn style(size: f32, weight: u16, color: Rgba) -> TextStyle {
    TextStyle { size, weight, color, ..TextStyle::default() }
}

/// A drive's name and free space, in the longest words that fit side by side:
/// some languages need more room than English (#344).
fn drive_words(d: &Drive, wide: bool, fits: impl Fn(&str, &str) -> bool) -> (String, String) {
    if !wide {
        return (d.letter.to_string(), d.free.clone());
    }
    let (short, free) = (format!("{}:", d.letter), trf("{} free", &[&d.free]));
    let ways = [(trf("Drive {}", &[&d.letter]), free.clone()), (short.clone(), free)];
    ways.into_iter().find(|(name, free)| fits(name, free)).unwrap_or((short, d.free.clone()))
}

fn button(p: &mut Painter, r: RectF, a: WidgetAction, hits: &mut Vec<HitRegion>) {
    let c = faint(p.theme.text, BUTTON_ALPHA);
    p.round_rect(r, r.h.min(r.w) / 2.0, c);
    hits.push(HitRegion { rect: r, action: Action::Widget(a), drag: false });
}

/// Points round a circle from the top, clockwise, for `part` (0..=1) of it.
fn arc(cx: f32, cy: f32, r: f32, part: f32) -> Vec<Vector2> {
    const STEPS: f32 = 96.0;
    let n = (STEPS * part.clamp(0.0, 1.0)).ceil().max(1.0) as usize;
    (0..=n)
        .map(|i| {
            let (sin, cos) = (TAU * part.clamp(0.0, 1.0) * i as f32 / n as f32).sin_cos();
            Vector2 { x: cx + r * sin, y: cy - r * cos }
        })
        .collect()
}

/// The weather, drives and timer side by side across `area` (#55).
fn columns(area: RectF) -> (RectF, RectF, RectF) {
    let room = area.w - 2.0 * GAP;
    let timer_w = (room * (1.0 - WEATHER_SHARE - DRIVES_SHARE)).max(TIMER_MIN_W);
    let drives_w = room * DRIVES_SHARE;
    let weather = RectF { w: room - drives_w - timer_w, ..area };
    let drives = RectF { x: weather.x + weather.w + GAP, w: drives_w, ..area };
    let timer = RectF { x: drives.x + drives_w + GAP, w: timer_w, ..area };
    (weather, drives, timer)
}

/// One column of minutes when each is tall enough to click, else two.
fn minute_columns(inner: RectF) -> usize {
    let n = MINUTES.len() as f32;
    let one = (inner.h - TIMER_HEAD - (n - 1.0) * MINUTE_GAP) / n;
    if one >= MINUTE_MIN_H { 1 } else { 2 }
}

/// The timer's minutes below its name: a list, or two by two on a short island.
fn minute_rows(inner: RectF) -> Vec<RectF> {
    let cols = minute_columns(inner);
    let rows = MINUTES.len().div_ceil(cols) as f32;
    let top = inner.y + TIMER_HEAD;
    let w = (inner.w - (cols - 1) as f32 * MINUTE_GAP) / cols as f32;
    let h = ((inner.h - TIMER_HEAD - (rows - 1.0) * MINUTE_GAP) / rows).max(0.0);
    (0..MINUTES.len())
        .map(|i| RectF { x: inner.x + (i % cols) as f32 * (w + MINUTE_GAP), y: top + (i / cols) as f32 * (h + MINUTE_GAP), w, h })
        .collect()
}

/// The countdown ring: as big as it may be, with room below for its buttons.
fn ring_size(inner: RectF) -> f32 {
    RING.min(inner.w).min(inner.h - TIMER_BUTTON - GAP).max(0.0)
}

/// The rows of the places to choose from: as many as fit in `inner`.
fn place_rows(n: usize, inner: RectF) -> Vec<RectF> {
    let fit = ((inner.h - PLACES_HEAD) / PLACE_ROW).floor().max(1.0) as usize;
    (0..n.min(fit)).map(|i| RectF { y: inner.y + PLACES_HEAD + i as f32 * PLACE_ROW, h: PLACE_ROW - MINUTE_GAP, ..inner }).collect()
}

/// The minutes typed, when they make a timer.
fn typed_minutes(text: &str) -> Option<u32> {
    // A Japanese or Chinese keyboard may type the wide digits.
    let digits: String = text.chars().map(|c| if ('０'..='９').contains(&c) { char::from(b'0' + (u32::from(c) - u32::from('０')) as u8) } else { c }).collect();
    if !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    digits.parse().ok().filter(|m| (1..=CUSTOM_MOST).contains(m))
}

/// Whether to ask for the weather again on opening the tab.
fn stale(asked: Option<u64>, failed: bool, now: u64) -> bool {
    let keep = if failed { RETRY_MS } else { FRESH_MS };
    asked.is_none_or(|t| now.saturating_sub(t) >= keep)
}

impl WidgetsPanel {
    pub fn new() -> Self {
        Self::default()
    }

    /// Follows the settings; another place makes the old report worthless.
    fn follow(&mut self, ctx: &Ctx) {
        let w = &ctx.cfg.widgets;
        self.units = w.units;
        let chosen = weather::saved_choice(&w.place, &w.place_saved_for, &w.place_name, &w.place_country, &w.place_at);
        if self.place != w.place.trim() || self.chosen != chosen {
            self.place = w.place.trim().to_string();
            self.chosen = chosen;
            self.report = None;
            self.trouble = None;
            self.asked = None;
        }
    }

    fn ask(&mut self, ctx: &Ctx) {
        if self.place.is_empty() || !stale(self.asked, self.trouble.is_some(), now_ms()) {
            return;
        }
        self.asked = Some(now_ms());
        self.waiting = true;
        weather::fetch(self.place.clone(), self.chosen.clone(), ctx.tx.clone());
    }

    fn stop_editing(&mut self) {
        self.editing = false;
        self.finding = None;
        self.choices.clear();
        self.field.release();
    }

    fn stop_typing_minutes(&mut self) {
        if let Some(mut f) = self.custom.take() {
            f.release();
        }
    }

    fn start(&mut self, minutes: u32, ctx: &Ctx) {
        self.stop_typing_minutes();
        self.timer = self.timer.start(minutes, now_ms());
        timer::wait(self.timer, ctx.tx.clone());
        // For the key, after a restart too; nobody else needs it written.
        let w = &ctx.cfg.widgets;
        if !w.timer_key.is("off")
            && w.timer_minutes != minutes
            && let Err(e) = save_key("widgets", "timer_minutes", &minutes.to_string())
        {
            log::debug(&format!("timer minutes: {e}"));
        }
    }

    fn draw_weather(&self, p: &mut Painter, r: RectF, hits: &mut Vec<HitRegion>) {
        let theme = p.theme.clone();
        p.round_rect(r, RADIUS, faint(theme.text, TILE_ALPHA));
        let inner = r.inset(PAD);
        if !self.choices.is_empty() {
            return self.draw_places(p, inner, &theme, hits);
        }
        match &self.report {
            Some(w) if !self.editing => self.draw_report(p, inner, w, &theme, hits),
            _ => self.draw_ask(p, inner, &theme, hits),
        }
    }

    fn draw_report(&self, p: &mut Painter, r: RectF, w: &Report, theme: &Theme, hits: &mut Vec<HitRegion>) {
        let head = RectF { h: 18.0, w: r.w - 22.0, ..r };
        p.text(&w.place, head, &style(12.5, 600, theme.text));
        let edit = RectF { x: r.x + r.w - 20.0, y: r.y - 2.0, w: 22.0, h: 22.0 };
        p.icon(GLYPH_EDIT, edit, 11.0, theme.subtext);
        hits.push(HitRegion { rect: edit, action: Action::Widget(WidgetAction::EditPlace), drag: false });

        let f = weather::fahrenheit(self.units, &w.country);
        let temp = RectF { y: r.y + 19.0, w: r.w - 62.0, h: 50.0, ..r };
        p.text(&degrees_unit(w.now, f), temp, &style(38.0, 600, theme.text));
        hits.push(HitRegion { rect: temp, action: Action::Widget(WidgetAction::SwitchUnit), drag: false });
        sky::draw(p, RectF { x: r.x + r.w - 58.0, y: r.y + 18.0, w: 58.0, h: 58.0 }, w.sky, w.is_day);
        let words = trf("{}, feels like {}", &[&tr(w.words), &degrees(w.feels, f)]);
        p.text(&words, RectF { y: r.y + 70.0, h: 16.0, ..r }, &style(11.5, 400, theme.text));
        let span = |d: &DayAhead| format!("{} – {}", degrees(d.low, f), degrees(d.high, f));
        if let Some(today) = w.days.first() {
            p.text(&trf("Today {} to {}", &[&degrees(today.low, f), &degrees(today.high, f)]), RectF { y: r.y + 86.0, h: 16.0, ..r }, &style(11.5, 400, theme.subtext));
        }

        let cw = r.w / DAYS as f32;
        let small = TextStyle { align: Align::Center, ..style(11.0, 600, theme.subtext) };
        for (i, d) in w.days.iter().skip(1).take(DAYS).enumerate() {
            let c = RectF { x: r.x + i as f32 * cw, y: r.y + 109.0, w: cw, h: r.h - 109.0 };
            p.text(&d.day.text("ddd"), RectF { h: 16.0, ..c }, &small);
            sky::draw(p, RectF { y: c.y + 18.0, h: 26.0, ..c }, d.sky, true);
            p.text(&span(d), RectF { y: c.y + 47.0, h: 16.0, ..c }, &TextStyle { color: theme.text, ..small });
        }
    }

    /// Several places have the name typed: which one.
    fn draw_places(&self, p: &mut Painter, r: RectF, theme: &Theme, hits: &mut Vec<HitRegion>) {
        p.text(tr("Which one?"), RectF { h: 18.0, ..r }, &style(12.5, 600, theme.text));
        for (i, (choice, row)) in self.choices.iter().zip(place_rows(self.choices.len(), r)).enumerate() {
            button(p, row, WidgetAction::ChoosePlace(i), hits);
            p.text(&choice.label, RectF { x: row.x + 12.0, w: row.w - 24.0, ..row }, &style(11.5, 400, theme.text));
        }
    }

    /// No weather yet: ask for a place, or say what is going on.
    fn draw_ask(&self, p: &mut Painter, r: RectF, theme: &Theme, hits: &mut Vec<HitRegion>) {
        sky::draw(p, RectF { y: r.y + 4.0, h: 56.0, ..r }, Sky::Partly, true);
        let mid = |size, weight, color| TextStyle { align: Align::Center, ..style(size, weight, color) };
        p.text(tr("Weather"), RectF { y: r.y + 66.0, h: 20.0, ..r }, &mid(14.0, 600, theme.text));
        let loading = (self.waiting || self.finding.is_some()) && !self.editing;
        let note = match self.trouble {
            _ if loading => tr("Looking outside…"),
            _ if self.editing => tr("Press Enter to save"),
            Some(Trouble::NoSuchPlace) => tr("No place by that name"),
            Some(Trouble::Offline) => tr("The weather service didn't answer"),
            None => tr("Type your town to see it here"),
        };
        p.text(note, RectF { y: r.y + 86.0, h: 18.0, ..r }, &mid(11.5, 400, theme.subtext));
        if loading {
            return;
        }
        let f = RectF { y: r.y + 120.0, h: 30.0, ..r };
        p.round_rect(f, f.h / 2.0, faint(theme.text, if self.field.active() { 0x2C } else { BUTTON_ALPHA }));
        let hint = if self.place.is_empty() { tr("Town or city") } else { self.place.as_str() };
        self.field.draw(p, RectF { x: f.x + 14.0, w: f.w - 28.0, ..f }, hint, 12.5);
        hits.push(HitRegion { rect: f, action: Action::Widget(WidgetAction::EditPlace), drag: false });
    }

    fn draw_drives(&self, p: &mut Painter, r: RectF, hits: &mut Vec<HitRegion>) {
        let theme = p.theme.clone();
        p.round_rect(r, RADIUS, faint(theme.text, TILE_ALPHA));
        let inner = r.inset(PAD);
        let head = RectF { h: 18.0, ..inner };
        let right = TextStyle { align: Align::Right, ..style(11.0, 400, theme.subtext) };
        p.text(tr("Drives"), head, &style(12.5, 600, theme.text));
        let inner = RectF { y: inner.y + DRIVES_HEAD, h: inner.h - DRIVES_HEAD, ..inner };
        let cells = drives::cells(self.drives.len(), inner);
        let left_out = self.drives.len() - cells.len();
        if left_out > 0 {
            p.text(&trf("+{} more", &[&left_out]), head, &right);
        }
        for (d, cell) in self.drives.iter().zip(&cells) {
            let wide = cell.w == inner.w;
            let card = drives::card(*cell);
            p.round_rect(card, CARD_RADIUS, faint(theme.text, BUTTON_ALPHA));
            hits.push(HitRegion { rect: card, action: Action::Widget(WidgetAction::OpenDrive(d.letter)), drag: false });
            let side = if wide { CARD_SIDE } else { CARD_SIDE_NARROW };
            let top = card.y + (card.h - LINE_H) / 2.0;
            let line = RectF { x: card.x + side, y: top, w: card.w - 2.0 * side, h: 16.0 };
            let left = style(11.5, 400, theme.text);
            let (name, free) = drive_words(d, wide, |name, free| p.text_width(name, &left) + WORDS_APART + p.text_width(free, &right) <= line.w);
            p.text(&name, line, &left);
            p.text(&free, line, &right);
            p.progress(RectF { y: top + LINE_H - 6.0, h: 4.0, ..line }, d.value, theme.accent);
        }
    }

    fn draw_timer(&self, p: &mut Painter, r: RectF, hits: &mut Vec<HitRegion>) {
        if self.timer.state == State::Idle {
            return self.draw_minutes(p, r, hits);
        }
        let theme = p.theme.clone();
        p.round_rect(r, RADIUS, faint(theme.text, TILE_ALPHA));
        let inner = r.inset(PAD);
        let mid = |size, weight, color| TextStyle { align: Align::Center, ..style(size, weight, color) };
        let now = now_ms();
        let done = self.timer.state == State::Done;
        let ring = ring_size(inner);
        let (cx, cy) = (inner.x + inner.w / 2.0, inner.y + ring / 2.0 + 2.0);
        let radius = (ring - RING_W) / 2.0;
        p.stroke(&arc(cx, cy, radius, 1.0), RING_W, faint(theme.accent, if done { 0xFF } else { 0x30 }));
        if !done && self.timer.fraction(now) > 0.0 {
            p.stroke(&arc(cx, cy, radius, self.timer.fraction(now)), RING_W, theme.accent);
        }
        let face = RectF { x: cx - ring / 2.0, y: cy - 16.0, w: ring, h: 32.0 };
        // A smaller ring takes smaller numbers.
        let k = ring / RING;
        if done {
            p.text(tr("Time's up"), face, &mid(14.0 * k.max(0.85), 600, theme.text));
        } else {
            let left = self.timer.left(now).unwrap_or(0);
            let size = if left > 3_600_000 { 16.0 } else { 20.0 } * k.max(0.75);
            p.text(&left_text(left), face, &TextStyle { mono: true, ..mid(size, 600, theme.text) });
        }
        let y = inner.y + inner.h - TIMER_BUTTON;
        let b = |x: f32| RectF { x: x - TIMER_BUTTON / 2.0, y, w: TIMER_BUTTON, h: TIMER_BUTTON };
        if done {
            button(p, b(cx), WidgetAction::Stop, hits);
            p.icon(GLYPH_DONE, b(cx), 13.0, theme.text);
        } else {
            let running = matches!(self.timer.state, State::Running { .. });
            button(p, b(cx - BUTTON_SPREAD), WidgetAction::PauseOrGoOn, hits);
            p.icon(if running { GLYPH_PAUSE } else { GLYPH_PLAY }, b(cx - BUTTON_SPREAD), 13.0, theme.text);
            button(p, b(cx + BUTTON_SPREAD), WidgetAction::Stop, hits);
            p.icon(GLYPH_STOP, b(cx + BUTTON_SPREAD), 12.0, theme.text);
        }
    }

    /// No timer running: its name, and the minutes to start one, in a list.
    fn draw_minutes(&self, p: &mut Painter, r: RectF, hits: &mut Vec<HitRegion>) {
        let theme = p.theme.clone();
        p.round_rect(r, RADIUS, faint(theme.text, TILE_ALPHA));
        let inner = r.inset(PAD);
        let mid = |size, weight, color| TextStyle { align: Align::Center, ..style(size, weight, color) };
        // The name, or in its place the minutes being typed.
        let head = RectF { y: inner.y - 2.0, h: 22.0, ..inner };
        match &self.custom {
            Some(f) => {
                p.round_rect(head, head.h / 2.0, faint(theme.text, 0x2C));
                f.draw(p, RectF { x: head.x + 10.0, w: head.w - 20.0, ..head }, "", 12.5);
            }
            None => {
                // A long word for "Timer" takes the pencil's room.
                let name = mid(13.0, 600, theme.text);
                let (wide, room) = (p.text_width(tr("Timer"), &name).ceil() + 1.0, r.w - 8.0);
                let pencil = wide + 12.0 <= room;
                let w = if pencil { wide } else { room };
                let x = r.x + (r.w - w - if pencil { 12.0 } else { 0.0 }) / 2.0;
                p.text(tr("Timer"), RectF { x, w, ..head }, &name);
                if pencil {
                    p.icon(GLYPH_EDIT, RectF { x: x + w, w: 12.0, ..head }, 10.0, theme.subtext);
                }
            }
        }
        // As wide as a long word may be drawn, not only as the field.
        hits.push(HitRegion { rect: RectF { x: r.x + 4.0, w: r.w - 8.0, ..head }, action: Action::Widget(WidgetAction::CustomTime), drag: false });
        let list = minute_columns(inner) == 1;
        for (m, b) in MINUTES.into_iter().zip(minute_rows(inner)) {
            p.round_rect(b, (b.h / 2.0).min(14.0), faint(theme.text, BUTTON_ALPHA));
            if list {
                p.text(&format!("{m} {}", tr("min")), b, &mid(13.0, 600, theme.text));
            } else {
                // Too narrow for "5 min" on one line: the number over the word.
                p.text(&m.to_string(), RectF { y: b.y + b.h / 2.0 - 17.0, h: 20.0, ..b }, &mid(15.0, 600, theme.text));
                p.text(tr("min"), RectF { y: b.y + b.h / 2.0 + 2.0, h: 14.0, ..b }, &mid(10.0, 400, theme.subtext));
            }
            hits.push(HitRegion { rect: b, action: Action::Widget(WidgetAction::Start(m)), drag: false });
        }
    }

    /// Saves `place` with the chosen place itself, or without one (typed
    /// by hand): stale coordinates must not outlive the label they were for.
    fn save_place(&mut self, place: String, chosen: Option<(String, String, (f64, f64))>, ctx: &Ctx) {
        let (name, country, at) = match &chosen {
            Some((name, country, (lat, lon))) => (toml_string(name), toml_string(country), format!("[{lat}, {lon}]")),
            None => (toml_string(""), toml_string(""), "[]".to_string()),
        };
        let saved_for = if chosen.is_some() { toml_string(&place) } else { toml_string("") };
        let keys = [("place", toml_string(&place)), ("place_saved_for", saved_for), ("place_name", name), ("place_country", country), ("place_at", at)];
        match save_keys("widgets", &keys.iter().map(|(k, v)| (*k, v.as_str())).collect::<Vec<_>>()) {
            Ok(_) => {
                self.place = place;
                self.chosen = chosen;
                self.report = None;
                self.trouble = None;
                self.asked = None;
                self.ask(ctx);
            }
            Err(e) => log::debug(&e.to_string()),
        }
    }
}

impl Panel for WidgetsPanel {
    fn id(&self) -> PanelId {
        PanelId::Widgets
    }

    fn on_open(&mut self, ctx: &mut Ctx) {
        self.follow(ctx);
        self.ask(ctx);
        self.drives = drives::read();
    }

    fn on_close(&mut self, _ctx: &mut Ctx) {
        self.stop_editing();
        self.stop_typing_minutes();
    }

    fn holds_open(&self) -> bool {
        self.custom.as_ref().is_some_and(Field::has_keyboard)
    }

    fn draw(&mut self, p: &mut Painter, area: RectF, hits: &mut Vec<HitRegion>) {
        let (weather, drives, timer) = columns(area);
        self.draw_weather(p, weather, hits);
        self.draw_drives(p, drives, hits);
        self.draw_timer(p, timer, hits);
    }

    fn on_action(&mut self, a: &Action, ctx: &mut Ctx) -> bool {
        let Action::Widget(a) = a else { return false };
        match a {
            WidgetAction::EditPlace => {
                if let Some(mut f) = self.custom.take() {
                    self.field.take_over(&mut f);
                }
                if !self.editing {
                    self.finding = None;
                    self.choices.clear();
                    self.editing = true;
                    self.field.text.clear();
                }
                self.field.focus(ctx.hwnd);
            }
            WidgetAction::ChoosePlace(i) => {
                if let Some(choice) = self.choices.get(*i).cloned() {
                    self.choices.clear();
                    self.save_place(choice.label, Some((choice.name, choice.country, choice.at)), ctx);
                }
            }
            WidgetAction::SwitchUnit => {
                let country = self.report.as_ref().map_or("", |r| r.country.as_str());
                let to = if weather::fahrenheit(self.units, country) { TempUnit::Celsius } else { TempUnit::Fahrenheit };
                match save_key("widgets", "units", &toml_string(to.name())) {
                    Ok(_) => self.units = to,
                    Err(e) => log::debug(&e.to_string()),
                }
            }
            WidgetAction::Start(m) => self.start(*m, ctx),
            WidgetAction::CustomTime => {
                let mut f = self.custom.take().unwrap_or_default();
                if self.editing {
                    f.take_over(&mut self.field);
                    self.stop_editing();
                }
                f.focus(ctx.hwnd);
                self.custom = Some(f);
            }
            WidgetAction::PauseOrGoOn => {
                self.timer = self.timer.pause_or_go_on(now_ms());
                timer::wait(self.timer, ctx.tx.clone());
            }
            WidgetAction::Stop => self.timer = self.timer.stop(),
            WidgetAction::TimerKey => {
                self.stop_typing_minutes();
                self.timer = self.timer.pressed(ctx.cfg.widgets.timer_minutes.min(CUSTOM_MOST), now_ms());
                timer::wait(self.timer, ctx.tx.clone());
            }
            WidgetAction::OpenDrive(letter) => {
                crate::controls::system::open(&drives::root(*letter));
                ctx.tx.send(AppEvent::CloseIsland);
            }
        }
        true
    }

    fn on_event(&mut self, e: &AppEvent, ctx: &mut Ctx) -> bool {
        match e {
            AppEvent::Places { asked, choices } if self.finding.as_ref() == Some(asked) => {
                self.finding = None;
                if choices.len() > 1 {
                    self.choices = choices.clone();
                } else if let Some(choice) = choices.first() {
                    // The only one: keep what was typed, save the place.
                    self.save_place(asked.clone(), Some((choice.name.clone(), choice.country.clone(), choice.at)), ctx);
                } else {
                    // None: the weather's answer says so.
                    self.save_place(asked.clone(), None, ctx);
                }
                true
            }
            AppEvent::Weather { place, at, answer } if *place == self.place && *at == self.chosen.as_ref().map(|c| c.2) => {
                self.waiting = false;
                match answer {
                    Ok(r) => {
                        self.report = Some(r.clone());
                        self.trouble = None;
                    }
                    Err(t) => self.trouble = Some(*t),
                }
                true
            }
            AppEvent::TimerEnded(run) => {
                let Some(t) = self.timer.ended(*run) else { return false };
                self.timer = t;
                self.popups.push(PopupKind::Timer { minutes: t.minutes });
                unsafe {
                    let _ = MessageBeep(MB_ICONINFORMATION);
                }
                true
            }
            _ => false,
        }
    }

    fn tick_ms(&self) -> Option<u32> {
        Some(TICK_MS)
    }

    /// Only while one is typed into: else the same click begins that.
    fn field(&mut self) -> Option<&mut Field> {
        self.custom.as_mut().or_else(|| self.editing.then_some(&mut self.field))
    }

    fn on_char(&mut self, c: char, ctx: &mut Ctx) -> bool {
        if let Some(f) = &mut self.custom {
            match c {
                '\r' => {
                    if let Some(m) = typed_minutes(&f.text) {
                        self.start(m, ctx);
                    }
                }
                '\u{1b}' => self.stop_typing_minutes(),
                // Everything else is kept, also what isn't a digit: a composing
                // keyboard takes back with Backspace what it has typed.
                c => f.on_char(c, ctx.hwnd),
            }
            return true;
        }
        if !self.field.active() {
            return false;
        }
        match c {
            '\r' => {
                let text = self.field.text.trim().to_string();
                self.stop_editing();
                if text.contains(',') {
                    // Said which one already.
                    self.save_place(text, None, ctx);
                } else if !text.is_empty() {
                    self.finding = Some(text.clone());
                    weather::find(text, ctx.tx.clone());
                }
            }
            '\u{1b}' => self.stop_editing(),
            c => self.field.on_char(c, ctx.hwnd),
        }
        true
    }

    fn take_popups(&mut self) -> Vec<PopupKind> {
        std::mem::take(&mut self.popups)
    }

    fn countdown(&self) -> Option<String> {
        matches!(self.timer.state, State::Running { .. }).then(|| left_text(self.timer.left(now_ms()).unwrap_or(0)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_drive_shown_has_a_card_that_opens_it() {
        for n in [1usize, 4, 8] {
            let mut w = WidgetsPanel::new();
            w.drives = (0..n).map(|i| Drive { letter: char::from(b'C' + i as u8), free: "812 GB".into(), value: 0.5 }).collect();
            let mut hits = Vec::new();
            crate::ui::painter::shot::take(&format!("drives-{n}"), 528, 202, |p| w.draw(p, RectF { x: 0.0, y: 0.0, w: 528.0, h: 202.0 }, &mut hits));
            let opens: Vec<char> = hits.iter().filter_map(|h| if let Action::Widget(WidgetAction::OpenDrive(c)) = h.action { Some(c) } else { None }).collect();
            assert_eq!(opens, w.drives.iter().map(|d| d.letter).collect::<Vec<_>>());
        }
    }

    #[test]
    fn the_widgets_share_the_tab_half_weather_a_third_drives_and_the_timer_the_rest() {
        // #55: weather ~50%, drives 30-35%, timers 15-20%.
        let area = RectF { x: 10.0, y: 0.0, w: 528.0, h: 200.0 };
        let (w, d, t) = super::columns(area);
        let share = |r: RectF| r.w / (area.w - 2.0 * super::GAP);
        assert!((share(w) - 0.50).abs() < 0.01, "weather {}", share(w));
        assert!((0.30..=0.35).contains(&share(d)), "drives {}", share(d));
        assert!((0.15..=0.20 + 0.001).contains(&share(t)), "timer {}", share(t));
        assert!((w.x - area.x).abs() < 0.01 && (d.x - (w.x + w.w + super::GAP)).abs() < 0.01 && (t.x - (d.x + d.w + super::GAP)).abs() < 0.01);
        assert!((t.x + t.w - (area.x + area.w)).abs() < 0.01, "fills the tab");
    }

    #[test]
    fn the_timer_keeps_room_for_its_list_on_a_narrow_island() {
        let (_, _, t) = super::columns(RectF { x: 0.0, y: 0.0, w: 420.0, h: 200.0 });
        assert!(t.w >= super::TIMER_MIN_W);
    }

    #[test]
    fn the_timer_minutes_are_a_compact_list_under_its_name() {
        let inner = RectF { x: 0.0, y: 0.0, w: 80.0, h: 180.0 };
        assert_eq!(super::minute_columns(inner), 1);
        let rows = super::minute_rows(inner);
        assert_eq!(rows.len(), super::MINUTES.len());
        assert!(rows.iter().all(|r| r.w == inner.w && r.y >= inner.y + super::TIMER_HEAD));
        assert!(rows.windows(2).all(|p| p[1].y > p[0].y + p[0].h - 0.01), "one under another");
        assert!(rows.last().map(|r| r.y + r.h <= inner.y + inner.h + 0.01).unwrap());
    }

    #[test]
    fn a_short_island_gets_the_minutes_two_by_two_big_enough_to_click() {
        // The shortest open island (200 DIP) leaves the timer about 110 DIP.
        let inner = RectF { x: 0.0, y: 0.0, w: 70.0, h: 110.0 };
        assert_eq!(super::minute_columns(inner), 2);
        let rows = super::minute_rows(inner);
        assert_eq!(rows.len(), super::MINUTES.len());
        assert!(rows.iter().all(|r| r.h >= super::MINUTE_MIN_H && r.w > 0.0), "{rows:?}");
        assert!(rows.iter().all(|r| r.y + r.h <= inner.y + inner.h + 0.01 && r.x + r.w <= inner.x + inner.w + 0.01));
        // Nothing goes below zero however little room there is.
        let tiny = RectF { h: 20.0, ..inner };
        assert!(super::minute_rows(tiny).iter().all(|r| r.h >= 0.0));
        assert!(super::ring_size(tiny) >= 0.0);
    }

    #[test]
    fn the_running_timer_ring_fits_its_narrower_tile() {
        let inner = RectF { x: 0.0, y: 0.0, w: 80.0, h: 180.0 };
        let ring = super::ring_size(inner);
        assert!(ring <= inner.w && ring <= super::RING);
        assert!(ring + super::TIMER_BUTTON + super::GAP <= inner.h, "room for its buttons");
    }

    #[test]
    fn places_of_one_name_are_offered_as_rows_to_click() {
        let mut w = WidgetsPanel::new();
        w.choices = ["London, England, United Kingdom", "London, Ontario, Canada", "London, Kentucky, United States", "London, Ohio, United States", "London, Arkansas, United States", "London, Texas, United States", "London, California, United States"].map(|label| Choice { label: label.into(), name: "London".into(), country: String::new(), at: (0.0, 0.0) }).to_vec();
        let mut hits = Vec::new();
        crate::ui::painter::shot::take("places", 528, 202, |p| w.draw(p, RectF { x: 0.0, y: 0.0, w: 528.0, h: 202.0 }, &mut hits));
        let rows: Vec<(usize, RectF)> = hits.iter().filter_map(|h| if let Action::Widget(WidgetAction::ChoosePlace(i)) = h.action { Some((i, h.rect)) } else { None }).collect();
        assert!(rows.len() >= 5, "{} rows", rows.len());
        assert!(rows.iter().enumerate().all(|(n, (i, r))| n == *i && r.y + r.h <= 202.0 - PAD + 0.01));
        // Even the shortest island offers more than one.
        assert!(place_rows(7, RectF { x: 0.0, y: 0.0, w: 220.0, h: 110.0 }).len() >= 3);
    }

    #[test]
    fn a_drives_words_get_shorter_until_they_fit_side_by_side() {
        let d = Drive { letter: 'C', free: "137 GB".into(), value: 0.7 };
        let words = |wide, most: usize| drive_words(&d, wide, |a, b| a.chars().count() + b.chars().count() <= most);
        let of = |a: &str, b: &str| (a.to_string(), b.to_string());
        assert_eq!(words(true, 100), of("Drive C", "137 GB free"));
        assert_eq!(words(true, 14), of("C:", "137 GB free"));
        assert_eq!(words(true, 5), of("C:", "137 GB"));
        assert_eq!(words(false, 100), of("C", "137 GB"));
    }

    #[test]
    fn typed_minutes_start_a_timer_only_from_1_to_999() {
        assert_eq!(typed_minutes("90"), Some(90));
        assert_eq!(typed_minutes("007"), Some(7));
        assert_eq!(typed_minutes("999"), Some(999));
        assert_eq!(typed_minutes("９０"), Some(90));
        for no in ["", "0", "000", "1000", "+5", "-5", "1.5", "ten"] {
            assert_eq!(typed_minutes(no), None, "{no:?}");
        }
    }

    #[test]
    fn the_timers_name_is_clicked_to_type_minutes() {
        for (name, custom) in [("timer-name", None), ("timer-typing", Some(Field::typed("90")))] {
            let w = WidgetsPanel { custom, ..WidgetsPanel::new() };
            let mut hits = Vec::new();
            crate::ui::painter::shot::take(name, 528, 202, |p| w.draw_timer(p, RectF { x: 0.0, y: 0.0, w: 100.0, h: 180.0 }, &mut hits));
            assert!(hits.iter().any(|h| h.action == Action::Widget(WidgetAction::CustomTime)));
        }
    }

    #[test]
    fn weather_is_asked_again_after_half_an_hour_or_sooner_after_a_failure() {
        assert!(stale(None, false, 0));
        assert!(!stale(Some(0), false, FRESH_MS - 1));
        assert!(stale(Some(0), false, FRESH_MS));
        assert!(!stale(Some(0), true, RETRY_MS - 1));
        assert!(stale(Some(0), true, RETRY_MS));
    }

    #[test]
    fn the_ring_starts_at_the_top_and_ends_where_its_part_ends() {
        let near = |p: Vector2, x: f32, y: f32| (p.x - x).abs() < 0.01 && (p.y - y).abs() < 0.01;
        let quarter = arc(0.0, 0.0, 10.0, 0.25);
        assert!(near(quarter[0], 0.0, -10.0) && near(*quarter.last().unwrap(), 10.0, 0.0));
        assert!(near(*arc(0.0, 0.0, 10.0, 1.0).last().unwrap(), 0.0, -10.0));
    }

    #[test]
    #[ignore = "a picture for the README"]
    fn picture_widgets() {
        use super::super::sky::Sky;
        use super::super::weather::DayAhead;
        let day = |n: u8, sky, high, low| DayAhead { day: crate::calendar::dates::Day { year: 2026, month: 12, day: n }, sky, high, low };
        let days = vec![day(7, Sky::Partly, 9.0, 3.0), day(8, Sky::Clear, 11.0, 2.0), day(9, Sky::Rain, 8.0, 5.0), day(10, Sky::Cloudy, 7.0, 4.0), day(11, Sky::Snow, 1.0, -3.0)];
        let report = Report { place: "Lisbon".into(), country: "PT".into(), now: 8.0, feels: 6.0, sky: Sky::Partly, words: "Partly cloudy", is_day: true, days };
        let drive = |letter, free: &str, value| Drive { letter, free: free.into(), value };
        let mut w = WidgetsPanel { report: Some(report), place: "Lisbon".into(), ..WidgetsPanel::new() };
        w.drives = vec![drive('C', "182 GB", 0.62), drive('D', "640 GB", 0.34)];
        crate::ui::painter::shot::tab(PanelId::Widgets, |p, area, hits| w.draw(p, area, hits));
    }
}
