//! How the pieces of Start and Search look: each app on a tile lit in its
//! icon's own colour, the desktop's picture behind the time, the round
//! buttons that turn into menus.

use super::apps::{self, Line};
use super::folders::{Folder, Key, Slot};
use super::layout::{self, COLS, FOLDER, Part, Place, TILE_H};
use super::{Card, GROWN, Launcher, Link, StartAction, Under, View, What, power};
use crate::calendar::dates::{Day, Month, week_start};
use crate::config::Rgba;
use crate::i18n::{tr, trf};
use crate::layout::RectF;
use crate::music::MusicAction;
use crate::search::panel::{Only, SearchAction, ink_on};
use crate::search::{Found, Target};
use crate::taskbar::clock;
use crate::ui::hit::{Action, HitRegion};
use crate::ui::painter::{Align, Painter, TextStyle};
use crate::ui::scroll;

/// What is in the largest piece comes in this long after one another, each
/// taking so long (s), from so far below (DIP).
const STEP_S: f32 = 0.03;
const RISE_S: f32 = 0.28;
const RISE: f32 = 18.0;
const MOST_STEPS: usize = 7;
/// All of it: the last is in by then.
pub const ENTRANCE_S: f32 = RISE_S + MOST_STEPS as f32 * STEP_S;

const PLATE: f32 = 58.0;
/// The same in the one row under Search.
const SMALL_PLATE: f32 = 44.0;
/// An icon takes this part of its plate.
const PLATE_ICON: f32 = 0.62;
/// How much of it a tile grows under the pointer.
const GROWTH: f32 = 0.1;
/// A dragged pin is so much larger, and smaller than all others over one that
/// it goes into a folder with.
const HELD: f32 = 1.6;
const HELD_ONTO: f32 = -2.2;
/// That one's plate is this much larger then.
const ONTO_PLATE: f32 = 1.3;
/// The letters beside "All apps", how far the pointer swells them, and how
/// much.
pub const RAIL_W: f32 = 40.0;
/// The pointer counts from this far beside them.
pub const RAIL_NEAR: f32 = 26.0;
const SWELL_FAR: f32 = 52.0;
const SWELL: f32 = 1.0;

const ACCOUNT_W: f32 = 344.0;
const MENU_W: f32 = 244.0;
const LINE_H: f32 = 40.0;
const SEP_H: f32 = 11.0;
const CARD_PAD: f32 = 8.0;
const HEADER_H: f32 = 46.0;
const PERSON_H: f32 = 86.0;
const PERSON: f32 = 64.0;
const MENU_HEAD_H: f32 = 32.0;
const POWER_H: f32 = 112.0;
const POWER_ROUND: f32 = 52.0;
const PREVIEW_W: f32 = 236.0;

const GLYPH_PERSON: char = '\u{E77B}';
const GLYPH_POWER: char = '\u{E7E8}';
const GLYPH_SETTINGS: char = '\u{E713}';
const GLYPH_BACK: char = '\u{E76B}';
const GLYPH_ON: char = '\u{E76C}';
const GLYPH_APP: char = '\u{ECAA}';
const GLYPH_FILE: char = '\u{E8A5}';
const GLYPH_WEB: char = '\u{E774}';
const GLYPH_OFFICE: char = '\u{E8F1}';
const GLYPH_CLOUD: char = '\u{E753}';
const GLYPH_GIFT: char = '\u{E8EC}';
const GLYPH_NOTE: char = '\u{E8D6}';
const GLYPH_CLOSE: char = '\u{E711}';
const GLYPH_PLAY: char = '\u{E768}';
const GLYPH_PAUSE: char = '\u{E769}';
const GLYPH_PREV: char = '\u{E892}';
const GLYPH_NEXT: char = '\u{E893}';

/// Folders of the user's own, at the end of what was opened before.
pub const FOLDERS: [&str; 4] = ["shell:Personal", "shell:Downloads", "shell:My Pictures", "shell:My Music"];

const WHITE: Rgba = Rgba(0xFF, 0xFF, 0xFF, 0xFF);

fn faint(c: Rgba, a: u8) -> Rgba {
    Rgba(c.0, c.1, c.2, a)
}

/// `a` as a part (0..=1) of all there is.
fn part_of(a: f32) -> u8 {
    (a.clamp(0.0, 1.0) * 255.0) as u8
}

/// Quick at first, then settling: 0 to 1.
fn ease(t: f32) -> f32 {
    1.0 - (1.0 - t.clamp(0.0, 1.0)).powi(3)
}

/// Letter `i` of `n` on the rail beside "All apps".
pub fn rail_letter(rail: RectF, i: usize, n: usize) -> RectF {
    const MOST: f32 = 20.0;
    let h = (rail.h / n.max(1) as f32).min(MOST);
    RectF { y: rail.y + (rail.h - h * n as f32) / 2.0 + i as f32 * h, h, ..rail }
}

/// The hello for an hour of the day.
fn hello(hour: u32) -> &'static str {
    match hour {
        5..=11 => k!("Good morning, {}"),
        12..=16 => k!("Good afternoon, {}"),
        _ => k!("Good evening, {}"),
    }
}

/// The name to say hello with: the first of several.
fn first_name(name: &str) -> &str {
    name.split_whitespace().next().unwrap_or(name)
}

/// The round power buttons' colours.
fn colour_of(p: power::Power) -> Rgba {
    match p {
        power::Power::Lock => Rgba(0x2F, 0x80, 0xED, 0xFF),
        power::Power::Sleep => Rgba(0x5B, 0x5F, 0xE8, 0xFF),
        power::Power::Hibernate => Rgba(0x8B, 0x4F, 0xE0, 0xFF),
        power::Power::ShutDown => Rgba(0xE5, 0x3E, 0x3E, 0xFF),
        power::Power::Restart => Rgba(0xE8, 0x8A, 0x1A, 0xFF),
        power::Power::SignOut => Rgba(0x3A, 0xA6, 0x75, 0xFF),
    }
}

/// How wide a power button's place is: the longest name fits below it.
fn power_cell(can: power::Can) -> f32 {
    let longest = power::offered(can).into_iter().map(|p| tr(p.name()).chars().count()).max().unwrap_or(0);
    (longest as f32 * 6.6 + 18.0).clamp(80.0, 118.0)
}

/// A line of a card.
struct Entry {
    glyph: char,
    text: String,
    /// At its other end, fainter.
    more: String,
    action: StartAction,
    /// A thin line above it.
    apart: bool,
}

impl Entry {
    fn new(glyph: char, text: &str, action: StartAction) -> Entry {
        Entry { glyph, text: text.to_string(), more: String::new(), action, apart: false }
    }
}

fn entries_height(all: &[Entry]) -> f32 {
    all.iter().map(|e| LINE_H + if e.apart { SEP_H } else { 0.0 }).sum()
}

/// What a tile shows.
#[derive(Default)]
struct Tile<'a> {
    /// Where its picture comes from; a glyph stands in until it is there.
    of: Option<&'a str>,
    glyph: char,
    /// A folder's: these, small, in place of a picture.
    inside: &'a [String],
    name: &'a str,
    /// 0..=1 under the pointer, less than 0 pressed.
    grown: f32,
    /// How large its plate is.
    plate: f32,
}

/// A grid of pins: where it is, and how far it is scrolled of how much.
struct Grid {
    part: Part,
    at: RectF,
    cols: usize,
    scroll: f32,
    content: f32,
}

impl Launcher {
    /// How far part `k` of the largest piece has come in, 0 to 1.
    pub(super) fn came_in(&self, k: usize) -> f32 {
        if !self.animate {
            return 1.0;
        }
        ease((self.came.elapsed().as_secs_f32() / self.pace - k.min(MOST_STEPS) as f32 * STEP_S) / RISE_S)
    }

    /// Draws part `k` on its way in.
    fn part(&mut self, p: &mut Painter, k: usize, f: impl FnOnce(&mut Self, &mut Painter)) {
        let t = self.came_in(k);
        p.moved(t, (0.0, RISE * (1.0 - t)), |p| f(self, p));
    }

    fn hit(&mut self, part: Part, rect: RectF, a: StartAction) {
        self.hits[part.index()].push(HitRegion { rect, action: Action::Start(a), drag: false });
    }

    fn is_lit(&self, part: Part, a: &StartAction) -> bool {
        let is = |u: &Option<Under>| matches!(u, Some((q, Action::Start(h))) if *q == part && h == a);
        is(&self.hover) || is(&self.focus)
    }

    fn growth(&self, part: Part, a: &Action) -> f32 {
        self.grown.iter().find(|((q, g), _)| *q == part && g == a).map_or(0.0, |(_, v)| *v)
    }

    /// Draws one piece of glass, at its place in the window.
    pub fn draw_part(&mut self, p: &mut Painter, part: Part, (r, radius): Place) {
        // Long rows light up; what grows shows it by itself.
        let row = |u: &&Under| u.0 == part && matches!(&u.1, Action::Search(SearchAction::Open(_)) | Action::Start(StartAction::App(_)));
        let strip = self.what == What::Search && !self.is_listing();
        let lit = self.hover.as_ref().filter(row).filter(|_| !strip).and_then(|u| self.rect_of(u));
        self.hits[part.index()].clear();
        if part != Part::Hero && !(part == Part::Now && self.media.is_some()) {
            self.draw_glass(p, r, radius);
        }
        if let Some(l) = lit {
            p.round_rect(l, 13.0, faint(p.theme.text, 0x18));
        }
        match part {
            Part::Hero => self.draw_hero(p, r, radius),
            Part::Now => self.draw_now(p, r, radius),
            Part::Recent => self.draw_recent(p, r),
            Part::Main => self.draw_main(p, r),
            Part::Field => self.draw_field(p, r),
            Part::Settings => self.draw_round(p, part, r, GLYPH_SETTINGS, StartAction::Link(Link::Settings)),
            Part::Apps => self.draw_round(p, part, r, Only::Apps.glyph(), StartAction::Only(Only::Apps)),
            Part::Files => self.draw_round(p, part, r, Only::Files.glyph(), StartAction::Only(Only::Files)),
            FOLDER if self.what == What::Start => self.draw_open_folder(p, r),
            Part::Pages => self.draw_round(p, part, r, Only::Settings.glyph(), StartAction::Only(Only::Settings)),
            Part::Account if self.in_front() == Some(part) => self.draw_card(p, part, r),
            Part::Power if self.in_front() == Some(part) => self.draw_power(p, r),
            Part::Menu => self.draw_card(p, part, r),
            Part::Account => {
                let k = 1.0 + 0.06 * self.growth(part, &Action::Start(StartAction::Account));
                let side = (r.w - 8.0) * k;
                self.draw_face(p, RectF { x: r.x + (r.w - side) / 2.0, y: r.y + (r.h - side) / 2.0, w: side, h: side });
                self.hit(part, r, StartAction::Account);
            }
            Part::Power => self.draw_round(p, part, r, GLYPH_POWER, StartAction::PowerMenu),
        }
        // An open folder is what scrolls.
        if part == if self.open.is_some() { FOLDER } else { Part::Main } {
            self.info = scroll::take();
            if let Some(i) = self.info {
                self.glide.limit(i.max());
                if !self.glide.moving() {
                    self.glide.jump(i.offset);
                }
            }
        }
        if let Some(f) = self.focus.as_ref().filter(|u| u.0 == part).and_then(|u| self.rect_of(u)) {
            let c = p.theme.accent;
            p.round_rect_stroke(f, 14.0_f32.min(f.h / 2.0), 2.0, c);
        }
    }

    /// Light on the edge of the glass, from above.
    fn draw_glass(&self, p: &mut Painter, r: RectF, radius: f32) {
        let c = p.theme.text;
        p.sheen(RectF { h: r.h.min(90.0), ..r }, radius, c, 0x12);
        p.round_rect_stroke(r, radius, 1.0, faint(c, 0x24));
    }

    fn draw_round(&mut self, p: &mut Painter, part: Part, r: RectF, glyph: char, a: StartAction) {
        let g = self.growth(part, &Action::Start(a.clone()));
        if g > 0.0 {
            p.round_rect(r, r.w / 2.0, faint(p.theme.text, part_of(0.1 * g)));
        }
        p.icon(glyph, r, r.w * 0.34 * (1.0 + GROWTH * 1.6 * g), p.theme.text);
        self.hit(part, r, a);
    }

    fn draw_field(&mut self, p: &mut Painter, r: RectF) {
        let size = if self.what == What::Search { 17.0 } else { 15.0 };
        let mut hits = Vec::new();
        self.search.draw_large_field(p, r, size, &mut hits);
        self.hits[Part::Field.index()].append(&mut hits);
    }

    // ---- the time, and what plays ----

    fn draw_hero(&mut self, p: &mut Painter, r: RectF, radius: f32) {
        let theme = p.theme.clone();
        match &self.wall {
            Some(b) => {
                p.image(b, r, radius);
                p.wash(r, radius, Rgba(0, 0, 0, 0xB8), Rgba(0, 0, 0, 0x10), (r.x, r.y + r.h), (r.x + r.w * 0.72, r.y));
            }
            None => {
                p.round_rect(r, radius, faint(theme.tint, 0xFF));
                p.blend_rect(r, radius, faint(theme.accent, 0xA0), faint(theme.accent, 0x18));
            }
        }
        p.round_rect_stroke(r, radius, 1.0, faint(WHITE, 0x30));
        let hour = chrono::Timelike::hour(&chrono::Local::now());
        let x = r.x + 22.0;
        let w = r.w - 44.0;
        if !self.account.name.is_empty() {
            let st = TextStyle { size: 14.0, weight: 600, color: faint(WHITE, 0xE6), ..TextStyle::default() };
            p.text(&trf(hello(hour), &[&first_name(&self.account.name)]), RectF { x, y: r.y + 16.0, w, h: 22.0 }, &st);
        }
        p.display(&clock::clock_text().0, RectF { x: x - 2.0, y: r.y + 38.0, w, h: 68.0 }, 54.0, 300, WHITE);
        p.text(&clock::long_date(), RectF { x, y: r.y + r.h - 40.0, w, h: 22.0 }, &TextStyle { size: 13.0, color: faint(WHITE, 0xD8), ..TextStyle::default() });
    }

    fn draw_now(&mut self, p: &mut Painter, r: RectF, radius: f32) {
        let Some(m) = self.media.clone() else { return self.draw_month(p, r) };
        let own = self.art.as_ref().and_then(|a| a.accent).unwrap_or(p.theme.accent);
        match self.art.as_ref().map(|a| a.bitmap.clone()) {
            Some(b) => p.image(&b, r, radius),
            None => {
                p.round_rect(r, radius, faint(p.theme.tint, 0xFF));
                p.blend_rect(r, radius, faint(own, 0xA0), faint(own, 0x20));
                p.icon(GLYPH_NOTE, RectF { h: r.h * 0.6, ..r }, 34.0, faint(WHITE, 0x90));
            }
        }
        p.wash(r, radius, Rgba(0, 0, 0, 0xD8), Rgba(0, 0, 0, 0x08), (r.x, r.y + r.h), (r.x, r.y + r.h * 0.12));
        p.round_rect_stroke(r, radius, 1.0, faint(WHITE, 0x30));
        let (x, w) = (r.x + 16.0, r.w - 32.0);
        p.text(&m.title, RectF { x, y: r.y + r.h - 92.0, w, h: 22.0 }, &TextStyle { size: 14.5, weight: 600, color: WHITE, ..TextStyle::default() });
        p.text(&m.artist, RectF { x, y: r.y + r.h - 72.0, w, h: 18.0 }, &TextStyle { size: 12.0, color: faint(WHITE, 0xC8), ..TextStyle::default() });
        let y = r.y + r.h - 46.0;
        let play = if m.playing { GLYPH_PAUSE } else { GLYPH_PLAY };
        for (i, (glyph, a)) in [(GLYPH_PREV, MusicAction::Prev), (play, MusicAction::PlayPause), (GLYPH_NEXT, MusicAction::Next)].into_iter().enumerate() {
            let a = Action::Music(a);
            let k = 1.0 + GROWTH * self.growth(Part::Now, &a);
            let b = RectF { x: x - 2.0 + i as f32 * 42.0, y, w: 34.0, h: 34.0 };
            let (cx, cy) = (b.x + 17.0, b.y + 17.0);
            let main = i == 1;
            p.circle(cx, cy, 17.0 * k, if main { own } else { faint(WHITE, 0x2C) });
            p.icon(glyph, b, 13.0 * k, if main { ink_on(own) } else { WHITE });
            self.hits[Part::Now.index()].push(HitRegion { rect: b, action: a, drag: false });
        }
    }

    /// The month, while nothing plays.
    fn draw_month(&mut self, p: &mut Painter, r: RectF) {
        let theme = p.theme.clone();
        let today = Day::today();
        let left = RectF { x: r.x + 18.0, w: 84.0, ..r };
        let small = TextStyle { size: 11.5, weight: 600, color: theme.accent, ..TextStyle::default() };
        p.text(&today.text("dddd").to_uppercase(), RectF { y: r.y + 22.0, h: 18.0, w: 92.0, ..left }, &small);
        p.display(&today.day.to_string(), RectF { x: left.x - 2.0, y: r.y + 40.0, w: 92.0, h: 60.0 }, 50.0, 300, theme.text);
        p.text(&today.text("MMMM"), RectF { y: r.y + r.h - 46.0, h: 20.0, ..left }, &TextStyle { size: 13.0, color: theme.subtext, ..TextStyle::default() });
        const CELL: f32 = 19.0;
        let grid = Month::of(today).grid(week_start());
        let (gx, gy) = (r.x + r.w - 14.0 - 7.0 * CELL, r.y + 14.0);
        let mid = |c: Rgba, weight: u16| TextStyle { size: 10.0, weight, color: c, align: Align::Center, ..TextStyle::default() };
        for (i, d) in grid.iter().take(7).enumerate() {
            let name: String = d.text("ddd").chars().take(1).collect();
            p.text(&name, RectF { x: gx + i as f32 * CELL, y: gy, w: CELL, h: 16.0 }, &mid(faint(theme.text, 0x70), 600));
        }
        for (i, d) in grid.into_iter().enumerate() {
            if d.month != today.month {
                continue;
            }
            let c = RectF { x: gx + (i % 7) as f32 * CELL, y: gy + 17.0 + (i / 7) as f32 * 17.6, w: CELL, h: 17.6 };
            let is_today = d == today;
            if is_today {
                p.circle(c.x + c.w / 2.0, c.y + c.h / 2.0, 9.2, theme.accent);
            }
            p.text(&d.day.to_string(), c, &mid(if is_today { ink_on(theme.accent) } else { theme.text }, if is_today { 700 } else { 400 }));
        }
    }

    // ---- tiles ----

    /// An app on its tile: a plate lit in the icon's own colour, brighter and
    /// larger under the pointer, with its name below.
    fn draw_tile(&mut self, p: &mut Painter, r: RectF, t: &Tile) {
        let theme = p.theme.clone();
        let up = t.grown.max(0.0);
        let k = 1.0 + GROWTH * t.grown;
        let side = t.plate * k;
        let (cx, cy) = (r.x + r.w / 2.0, r.y + 6.0 + t.plate / 2.0 - 2.0 * up);
        let own = t.of.and_then(|of| self.shades.get(of).copied());
        self.draw_plate(p, RectF { x: cx - side / 2.0, y: cy - side / 2.0, w: side, h: side }, 0.31 * side, own, up);
        let i = t.plate * PLATE_ICON * (1.0 + (GROWTH + 0.05) * t.grown);
        let icon = RectF { x: cx - i / 2.0, y: cy - i / 2.0, w: i, h: i };
        if !t.inside.is_empty() {
            self.draw_inside(p, RectF { x: cx - side / 2.0, y: cy - side / 2.0, w: side, h: side }, t.inside);
        } else {
            match t.of.and_then(|of| self.search.picture(of)) {
                Some(b) => p.picture(&b, icon, true),
                None => p.icon(t.glyph, icon, 0.41 * side, theme.text),
            }
        }
        let small = t.plate < PLATE;
        let st = TextStyle { size: if small { 11.0 } else { 12.0 }, weight: if up > 0.5 { 600 } else { 400 }, color: theme.text, align: Align::Center, ..TextStyle::default() };
        p.text(t.name, RectF { x: r.x + 3.0, y: r.y + t.plate + if small { 9.0 } else { 12.0 }, w: r.w - 6.0, h: 18.0 }, &st);
    }

    /// The first apps of a folder on its plate: the pictures they have as pins,
    /// drawn smaller.
    fn draw_inside(&mut self, p: &mut Painter, plate: RectF, apps: &[String]) {
        for (i, of) in apps.iter().take(layout::SMALL_ICONS).enumerate() {
            let at = layout::small_icon(plate, i);
            match self.search.picture(of) {
                Some(b) => p.picture(&b, at, true),
                None => p.icon(GLYPH_APP, at, at.w * 0.8, p.theme.text),
            }
        }
    }

    fn draw_plate(&self, p: &mut Painter, r: RectF, radius: f32, own: Option<Rgba>, up: f32) {
        let text = p.theme.text;
        let c = own.unwrap_or(text);
        // A grey icon's plate is only a little lighter than the glass.
        let (from, to) = if own.is_some() { (0.40, 0.13) } else { (0.16, 0.07) };
        if up > 0.01 {
            p.glow(r.x + r.w / 2.0, r.y + r.h / 2.0, r.w * 0.95, faint(c, part_of(0.38 * up)));
        }
        p.blend_rect(r, radius, faint(c, part_of(from + 0.3 * up)), faint(c, part_of(to + 0.18 * up)));
        p.sheen(RectF { h: r.h * 0.55, ..r }, radius, WHITE, part_of(0.09 + 0.07 * up));
        p.round_rect_stroke(r, radius, 1.0, faint(if own.is_some() { c } else { text }, part_of(0.30 + 0.3 * up)));
    }

    // ---- the largest piece ----

    fn draw_main(&mut self, p: &mut Painter, r: RectF) {
        let _ = scroll::take();
        match (self.what, self.is_listing(), self.view) {
            (What::Search, true, _) => self.draw_found(p, layout::spot_list(r)),
            (What::Search, false, _) => self.draw_strip(p, r),
            (What::Start, true, _) => {
                let list = RectF { x: r.x + layout::PAD, y: r.y + layout::PAD, w: r.w - PREVIEW_W - 3.0 * layout::PAD, h: r.h - 2.0 * layout::PAD };
                self.draw_found(p, list);
                self.draw_preview(p, RectF { x: list.x + list.w + layout::PAD, w: PREVIEW_W, ..list });
            }
            (What::Start, false, View::Home) => self.draw_pins(p, r),
            (What::Start, false, View::Apps) => self.draw_apps(p, r),
        }
    }

    fn draw_found(&mut self, p: &mut Painter, list: RectF) {
        self.part(p, 0, |s, p| {
            let mut hits = Vec::new();
            s.search.draw_list(p, list, &mut hits);
            s.hits[Part::Main.index()].append(&mut hits);
        });
    }

    /// The chosen result, large.
    fn draw_preview(&mut self, p: &mut Painter, r: RectF) {
        let Some(f) = self.search.chosen().cloned() else { return };
        let theme = p.theme.clone();
        p.round_rect(r, 18.0, faint(theme.text, 0x0C));
        let of = source_of(&f);
        let own = of.as_ref().and_then(|o| self.shades.get(o).copied());
        let side = 92.0;
        let plate = RectF { x: r.x + (r.w - side) / 2.0, y: r.y + 34.0, w: side, h: side };
        self.draw_plate(p, plate, 28.0, own, 0.35);
        let icon = plate.inset(18.0);
        match of.and_then(|o| self.search.picture(&o)) {
            Some(b) => p.picture(&b, icon, true),
            None => p.icon(glyph_for(&f.target), icon, 38.0, theme.text),
        }
        let mid = TextStyle { size: 16.0, weight: 600, color: theme.text, align: Align::Center, ellipsis: false, ..TextStyle::default() };
        p.text(f.shown_name(), RectF { x: r.x + 14.0, y: plate.y + side + 12.0, w: r.w - 28.0, h: 46.0 }, &mid);
        p.text(f.shown_detail(), RectF { x: r.x + 14.0, y: plate.y + side + 58.0, w: r.w - 28.0, h: 18.0 }, &TextStyle { size: 12.0, weight: 400, color: theme.subtext, ellipsis: true, ..mid });
        let mut y = plate.y + side + 92.0;
        let file = matches!(f.target, Target::File(_));
        for (text, a, main) in [(tr("Open"), StartAction::Chosen(false), true), (tr("Show in folder"), StartAction::Chosen(true), false)] {
            if (!main && !file) || y + 36.0 > r.y + r.h - 8.0 {
                continue;
            }
            let b = RectF { x: r.x + 24.0, y, w: r.w - 48.0, h: 36.0 };
            let on = self.is_lit(Part::Main, &a);
            let (back, ink) = if main { (faint(theme.accent, if on { 0xFF } else { 0xD8 }), ink_on(theme.accent)) } else { (faint(theme.text, if on { 0x30 } else { 0x1A }), theme.text) };
            p.round_rect(b, 18.0, back);
            p.text(text, b, &TextStyle { size: 13.0, weight: 600, color: ink, align: Align::Center, ..TextStyle::default() });
            self.hit(Part::Main, b, a);
            y += 44.0;
        }
    }

    /// Under Search with nothing typed: what was opened before, in one row.
    fn draw_strip(&mut self, p: &mut Painter, r: RectF) {
        let head = RectF { h: layout::STRIP_HEAD, ..r };
        let row = RectF { x: r.x + 10.0, y: r.y + layout::STRIP_HEAD, w: r.w - 20.0, h: TILE_H };
        let place = |i: usize| RectF { h: r.h - layout::STRIP_HEAD - 6.0, ..layout::tile(row, i, layout::STRIP_COLS) };
        let recent: Vec<Found> = self.search.recent().iter().take(layout::STRIP_COLS).cloned().collect();
        let n = recent.len();
        let st = TextStyle { size: 12.0, weight: 600, color: p.theme.subtext, ..TextStyle::default() };
        p.text(if n == 0 { tr("Pinned") } else { tr("Recent") }, RectF { x: r.x + 20.0, y: r.y + 4.0, w: r.w / 2.0, h: head.h - 4.0 }, &st);
        if n > 0 {
            self.draw_clear(p, Part::Main, RectF { y: r.y + 3.0, h: head.h - 3.0, ..head });
        }
        // Pinned apps stand in the places that are left, past a thin line.
        let free = layout::STRIP_COLS - n;
        let pins: Vec<String> = self.dock.iter().take(free).cloned().collect();
        if n > 0 && !pins.is_empty() {
            let x = place(n).x;
            p.round_rect(RectF { x, y: row.y + 12.0, w: 1.0, h: SMALL_PLATE - 8.0 }, 0.0, faint(p.theme.text, 0x22));
        }
        for (i, entry) in pins.into_iter().enumerate() {
            self.part(p, n + i, |s, p| s.draw_pin(p, place(n + i), &entry, Part::Main, SMALL_PLATE));
        }
        for (i, f) in recent.into_iter().enumerate() {
            let cell = place(i);
            let a = Action::Search(SearchAction::Open(i));
            let on = matches!(&self.hover, Some((Part::Main, Action::Search(SearchAction::Open(h) | SearchAction::Forget(h)))) if *h == i);
            self.part(p, i, |s, p| {
                let of = source_of(&f);
                let grown = s.growth(Part::Main, &a);
                s.draw_tile(p, cell, &Tile { of: of.as_deref(), glyph: glyph_for(&f.target), name: f.shown_name(), grown, plate: SMALL_PLATE, ..Tile::default() });
                s.hits[Part::Main.index()].push(HitRegion { rect: cell, action: a, drag: false });
                if on {
                    let b = RectF { x: cell.x + cell.w / 2.0 + SMALL_PLATE / 2.0 - 11.0, y: cell.y, w: 20.0, h: 20.0 };
                    s.draw_forget(p, Part::Main, b, i);
                }
            });
        }
    }

    /// The small × that takes one thing off what was opened before.
    fn draw_forget(&mut self, p: &mut Painter, part: Part, b: RectF, i: usize) {
        let theme = p.theme.clone();
        p.circle(b.x + b.w / 2.0, b.y + b.h / 2.0, b.w / 2.0, faint(theme.tint, 0xFF));
        p.circle(b.x + b.w / 2.0, b.y + b.h / 2.0, b.w / 2.0, faint(theme.text, 0x38));
        p.icon(GLYPH_CLOSE, b, b.w * 0.4, theme.text);
        self.hits[part.index()].push(HitRegion { rect: b, action: Action::Search(SearchAction::Forget(i)), drag: false });
    }

    /// "Clear", at the right end of the heading `r`: all of it goes.
    fn draw_clear(&mut self, p: &mut Painter, part: Part, r: RectF) {
        let a = Action::Search(SearchAction::ForgetAll);
        let on = self.hover.as_ref().is_some_and(|u| u.0 == part && u.1 == a);
        let st = TextStyle { size: 11.5, weight: 600, color: if on { p.theme.text } else { p.theme.subtext }, align: Align::Center, ..TextStyle::default() };
        let w = p.text_width(tr("Clear"), &st).ceil() + 20.0;
        let b = RectF { x: r.x + r.w - w - 12.0, y: r.y + (r.h - 22.0) / 2.0, w, h: 22.0 };
        if on {
            p.round_rect(b, 11.0, faint(p.theme.text, 0x20));
        }
        p.text(tr("Clear"), b, &st);
        self.hits[part.index()].push(HitRegion { rect: b, action: a, drag: false });
    }

    fn draw_pin(&mut self, p: &mut Painter, r: RectF, entry: &str, part: Part, plate: f32) {
        let a = StartAction::Pin(entry.to_string());
        let (name, grown) = (self.name_of(entry), self.growth(part, &Action::Start(a.clone())));
        self.draw_tile(p, r, &Tile { of: Some(entry), glyph: GLYPH_APP, name: &name, grown, plate, ..Tile::default() });
        self.hit(part, r, a);
    }

    /// An app or a folder on its tile, without anything to click.
    fn draw_slot(&mut self, p: &mut Painter, r: RectF, slot: &Slot, grown: f32) {
        match slot {
            Slot::App(e) => {
                let name = self.name_of(e);
                self.draw_tile(p, r, &Tile { of: Some(e), glyph: GLYPH_APP, name: &name, grown, plate: PLATE, ..Tile::default() });
            }
            Slot::Folder(f) => self.draw_tile(p, r, &Tile { inside: &f.apps, name: f.shown_name(), grown, plate: PLATE, ..Tile::default() }),
        }
    }

    fn heading(&self, p: &mut Painter, island: RectF, text: &str) {
        let st = TextStyle { size: 14.0, weight: 600, color: p.theme.text, ..TextStyle::default() };
        p.text(text, RectF { x: island.x + 22.0, y: island.y + 6.0, w: island.w - 44.0, h: layout::HEAD_H - 6.0 }, &st);
    }

    /// A small button with a word and an arrow, at the right of the heading.
    fn word_button(&mut self, p: &mut Painter, island: RectF, word: &str, glyph: char, a: StartAction) {
        let on = self.is_lit(Part::Main, &a);
        let (back, ink) = if on { (p.theme.accent, ink_on(p.theme.accent)) } else { (faint(p.theme.text, 0x1C), p.theme.text) };
        let st = TextStyle { size: 12.0, weight: 600, color: ink, ..TextStyle::default() };
        let w = p.text_width(word, &st).ceil() + 38.0;
        let b = RectF { x: island.x + island.w - w - 14.0, y: island.y + 11.0, w, h: 26.0 };
        p.round_rect(b, 13.0, back);
        // "Back" points away from the word, "on" too.
        let (text_x, glyph_x) = if glyph == GLYPH_BACK { (b.x + 25.0, b.x + 8.0) } else { (b.x + 12.0, b.x + b.w - 24.0) };
        p.text(word, RectF { x: text_x, w: b.w - 34.0, ..b }, &st);
        p.icon(glyph, RectF { x: glyph_x, w: 16.0, ..b }, 9.0, ink);
        self.hit(Part::Main, b, a);
    }

    fn draw_pins(&mut self, p: &mut Painter, r: RectF) {
        self.heading(p, r, tr("Pinned"));
        self.word_button(p, r, tr("All apps"), GLYPH_ON, StartAction::All);
        self.draw_new(p, r);
        let grid = layout::grid(r);
        let content = layout::grid_content(self.pins.len(), COLS);
        self.scroll = self.scroll.clamp(0.0, (content - grid.h).max(0.0));
        if content > grid.h {
            scroll::report_paged(grid, self.scroll, content, TILE_H);
        }
        if self.pins.is_empty() {
            let st = TextStyle { size: 12.5, color: p.theme.subtext, align: Align::Center, ..TextStyle::default() };
            p.text(tr("Right-click an app to pin it here"), grid, &st);
            return;
        }
        let pins = |s: &Self, from: usize, n: usize| s.pins.iter().skip(from).take(n).cloned().collect();
        self.draw_grid(p, &Grid { part: Part::Main, at: grid, cols: COLS, scroll: self.scroll, content }, pins);
        if self.open.is_none() {
            self.draw_held(p, grid, COLS, self.scroll);
        }
    }

    /// The rows of a grid that are on view; `pins`: so many, from that one on.
    fn draw_grid(&mut self, p: &mut Painter, g: &Grid, pins: impl Fn(&Self, usize, usize) -> Vec<Slot>) {
        let rows = (g.at.h / TILE_H).round() as usize;
        let first = (g.scroll / TILE_H).floor() as usize;
        // A glow may reach a little out of the grid; rows scrolled out may not.
        let scrolls = g.content > g.at.h;
        if scrolls {
            p.push_clip(g.at);
        }
        for row in first..(first + rows + 1) {
            for (k, slot) in pins(self, row * g.cols, g.cols).into_iter().enumerate() {
                let i = row * g.cols + k;
                self.part(p, row - first + k, |s, p| s.draw_placed_pin(p, g, i, &slot));
            }
        }
        if scrolls {
            p.pop_clip();
        }
    }

    /// The pin that is dragged is over all others, right at the pointer.
    fn draw_held(&mut self, p: &mut Painter, grid: RectF, cols: usize, scroll: f32) {
        let Some(d) = self.drag.as_ref().filter(|d| d.moving) else { return };
        let (what, at, joins) = (d.what.clone(), d.at, d.onto.is_some());
        let slot = match &what {
            Key::App(e) => Slot::App(e.clone()),
            Key::Folder(_) => match self.pins.iter().find(|s| s.is(&what)) {
                Some(s) => s.clone(),
                None => return,
            },
        };
        let w = grid.w / cols as f32;
        let r = RectF { x: at.0 - w / 2.0, y: at.1 - TILE_H / 2.0, w, h: TILE_H };
        self.spots.insert(what, (r.x, r.y + scroll));
        match slot {
            // Only its picture: the name below is that of the other.
            Slot::App(e) if joins => self.draw_tile(p, r, &Tile { of: Some(&e), glyph: GLYPH_APP, grown: HELD_ONTO, plate: PLATE, ..Tile::default() }),
            slot => self.draw_slot(p, r, &slot, HELD),
        }
    }

    /// What was installed lately, where the pins leave room for it.
    fn draw_new(&mut self, p: &mut Painter, r: RectF) {
        let new = self.new_entries();
        let Some((head, row)) = layout::new_row(r, self.pins.len()).filter(|_| !new.is_empty()) else { return };
        let k = self.pins.len().div_ceil(COLS) + 1;
        self.part(p, k, |_, p| {
            let st = TextStyle { size: 12.5, weight: 600, color: p.theme.subtext, ..TextStyle::default() };
            p.text(tr("Recently added"), RectF { x: r.x + 22.0, ..head }, &st);
        });
        for (i, entry) in new.into_iter().enumerate() {
            let r = layout::tile(row, i, COLS);
            self.part(p, k + i, |s, p| s.draw_pin(p, r, &entry, Part::Main, PLATE));
        }
    }

    /// Pin `i`, where it is on its way to its place; a click finds it there.
    fn draw_placed_pin(&mut self, p: &mut Painter, g: &Grid, i: usize, slot: &Slot) {
        let (place, key) = (layout::tile(g.at, i, g.cols), slot.key());
        let at = self.spots.entry(key.clone()).or_insert((place.x, place.y));
        if !self.animate {
            *at = (place.x, place.y);
        }
        let drawn = RectF { x: at.0, y: at.1 - g.scroll, ..place };
        let a = super::action_of(&key);
        let held = self.drag.as_ref().filter(|d| d.moving);
        if held.is_some_and(|d| d.onto.as_ref() == Some(&key)) {
            self.draw_onto(p, drawn, slot, self.growth(g.part, &a));
        } else if held.is_none_or(|d| d.what != key) {
            self.draw_slot(p, drawn, slot, self.growth(g.part, &a));
        }
        let y = place.y - g.scroll;
        let (top, bottom) = (y.max(g.at.y), (y + place.h).min(g.at.y + g.at.h));
        if bottom - top > 1.0 {
            self.hits[g.part.index()].push(HitRegion { rect: RectF { y: top, h: bottom - top, ..place }, action: a, drag: false });
        }
    }

    /// A pin that the dragged one goes into a folder with: a folder already,
    /// in the accent colour, and larger than what is held over it.
    fn draw_onto(&mut self, p: &mut Painter, r: RectF, slot: &Slot, grown: f32) {
        let c = p.theme.accent;
        let side = PLATE * (1.0 + (ONTO_PLATE - 1.0) * (grown / GROWN).clamp(0.0, 1.0));
        let plate = RectF { x: r.x + (r.w - side) / 2.0, y: r.y + 6.0 + (PLATE - side) / 2.0, w: side, h: side };
        p.round_rect(plate, 0.31 * side, faint(c, 0x48));
        p.round_rect_stroke(plate, 0.31 * side, 2.0, c);
        let (name, apps) = match slot {
            Slot::App(e) => (self.name_of(e), std::slice::from_ref(e)),
            Slot::Folder(f) => (f.shown_name().to_string(), f.apps.as_slice()),
        };
        self.draw_inside(p, plate, apps);
        let st = TextStyle { size: 12.0, color: p.theme.text, align: Align::Center, ..TextStyle::default() };
        p.text(&name, RectF { x: r.x + 3.0, y: r.y + PLATE + 12.0, w: r.w - 6.0, h: 18.0 }, &st);
    }

    /// An open folder: its name, and its apps as the pins are.
    fn draw_open_folder(&mut self, p: &mut Painter, r: RectF) {
        let _ = scroll::take();
        let Some(f) = self.opened_folder().cloned() else { return };
        self.hit(FOLDER, r, StartAction::Nothing);
        let (grid, cols) = (layout::folder_grid(r), layout::folder_cols(f.apps.len()));
        let content = layout::grid_content(f.apps.len(), cols);
        let scroll = self.open.as_mut().map_or(0.0, |o| {
            o.scroll = o.scroll.clamp(0.0, (content - grid.h).max(0.0));
            o.scroll
        });
        if content > grid.h {
            scroll::report_paged(grid, scroll, content, TILE_H);
        }
        let apps = |_: &Self, from: usize, n: usize| f.apps.iter().skip(from).take(n).cloned().map(Slot::App).collect();
        self.draw_grid(p, &Grid { part: FOLDER, at: grid, cols, scroll, content }, apps);
        self.draw_folder_name(p, r, &f);
        self.draw_held(p, grid, cols, scroll);
    }

    /// A click on it changes it.
    fn draw_folder_name(&mut self, p: &mut Painter, r: RectF, f: &Folder) {
        const SIZE: f32 = 16.0;
        let theme = p.theme.clone();
        let st = TextStyle { size: SIZE, weight: 600, color: theme.text, ..TextStyle::default() };
        let most = r.w - 2.0 * 12.0;
        let typed = self.open.as_ref().and_then(|o| o.name.as_ref());
        let w = if typed.is_some() { most } else { (p.text_width(f.shown_name(), &st).ceil() + 22.0).min(most) };
        let b = RectF { x: r.x + 12.0, y: r.y + 9.0, w, h: 32.0 };
        let words = RectF { x: b.x + 10.0, w: b.w - 20.0, ..b };
        if let Some(field) = typed {
            p.round_rect(b, 10.0, faint(theme.text, 0x1C));
            p.round_rect_stroke(b, 10.0, 1.0, theme.accent);
            field.draw(p, words, "", SIZE);
        } else {
            if self.is_lit(FOLDER, &StartAction::FolderName) {
                p.round_rect(b, 10.0, faint(theme.text, 0x1C));
            }
            p.text(f.shown_name(), RectF { w: words.w + 2.0, ..words }, &st);
        }
        // After the apps: the arrow keys come to those first.
        self.hit(FOLDER, b, StartAction::FolderName);
    }

    fn draw_apps(&mut self, p: &mut Painter, r: RectF) {
        self.heading(p, r, tr("All apps"));
        self.word_button(p, r, tr("Back"), GLYPH_BACK, StartAction::Home);
        let list = self.list_area();
        self.scroll = self.scroll.clamp(0.0, (self.lines_h - list.h).max(0.0));
        scroll::report(list, self.scroll, self.lines_h, false, super::NOTCH);
        p.push_clip(list);
        let first = self.lines.partition_point(|(l, y)| y + apps::height(*l) <= self.scroll);
        let shown: Vec<(Line, f32)> = self.lines[first..].iter().take_while(|(_, y)| *y < self.scroll + list.h).copied().collect();
        for (k, (line, y)) in shown.into_iter().enumerate() {
            let at = RectF { y: list.y + y - self.scroll, h: apps::height(line), ..list };
            self.part(p, k, |s, p| s.draw_line(p, at, line, list));
        }
        p.pop_clip();
        self.draw_rail(p);
    }

    fn draw_line(&mut self, p: &mut Painter, r: RectF, line: Line, list: RectF) {
        let theme = p.theme.clone();
        match line {
            Line::Letter(k) => {
                let st = TextStyle { size: 15.0, weight: 700, color: theme.accent, ..TextStyle::default() };
                let letter = self.sections[k].letter;
                let word = if letter == apps::NEW { tr("Recently added").to_string() } else { letter.to_string() };
                let w = p.text_width(&word, &st).ceil().max(16.0);
                p.text(&word, RectF { x: r.x + 14.0, w: w + 2.0, ..r }, &st);
                p.round_rect(RectF { x: r.x + 24.0 + w, y: r.y + r.h / 2.0, w: r.w - 44.0 - w, h: 1.0 }, 0.0, faint(theme.text, 0x14));
            }
            Line::Apps { section, from } => {
                let w = r.w / apps::ACROSS as f32;
                let row: Vec<usize> = self.sections[section].apps[from..].iter().take(apps::ACROSS).copied().collect();
                for (n, i) in row.into_iter().enumerate() {
                    let cell = RectF { x: r.x + n as f32 * w, w: w - 6.0, ..r };
                    self.draw_app(p, cell, i, list);
                }
            }
        }
    }

    fn draw_app(&mut self, p: &mut Painter, r: RectF, i: usize, list: RectF) {
        let Some(app) = self.search.apps().get(i).cloned() else { return };
        let theme = p.theme.clone();
        let of = super::entry_of(&app);
        let lit = self.is_lit(Part::Main, &StartAction::App(i));
        let plate = RectF { x: r.x + 8.0, y: r.y + (r.h - 36.0) / 2.0, w: 36.0, h: 36.0 };
        let own = self.shades.get(&of).copied();
        if lit {
            self.draw_plate(p, plate, 11.0, own, 0.8);
        } else {
            // Dozens of these are drawn for each frame of a scroll.
            p.round_rect(plate, 11.0, faint(own.unwrap_or(theme.text), if own.is_some() { 0x48 } else { 0x1E }));
        }
        match self.search.picture(&of) {
            Some(b) => p.picture(&b, plate.inset(6.0), true),
            None => p.icon(GLYPH_APP, plate, 16.0, theme.subtext),
        }
        let st = TextStyle { size: 13.0, weight: if lit { 600 } else { 400 }, color: theme.text, ..TextStyle::default() };
        p.text(&app.name, RectF { x: plate.x + 46.0, w: r.w - 60.0, ..r }, &st);
        let (top, bottom) = (r.y.max(list.y), (r.y + r.h).min(list.y + list.h));
        self.hit(Part::Main, RectF { y: top, h: (bottom - top).max(0.0), ..r }, StartAction::App(i));
    }

    /// The letters beside the list: they swell near the pointer, like the
    /// dock's icons, and pulled along they take the list with them.
    fn draw_rail(&mut self, p: &mut Painter) {
        let rail = self.rail();
        let theme = p.theme.clone();
        let near = self.pointer.filter(|(x, _)| *x > rail.x - RAIL_NEAR);
        let here = self.lines.iter().rev().find_map(|(l, y)| match l {
            Line::Letter(k) if *y <= self.scroll + apps::LETTER_H => Some(*k),
            _ => None,
        });
        let n = self.sections.len();
        for i in 0..n {
            let r = rail_letter(rail, i, n);
            let far = near.map_or(SWELL_FAR, |(_, y)| (r.y + r.h / 2.0 - y).abs());
            let s = ease(1.0 - far / SWELL_FAR);
            let on = here == Some(i);
            let st = TextStyle { size: 10.5 * (1.0 + SWELL * s), weight: 700, color: if on { theme.accent } else { faint(theme.text, part_of(0.55 + 0.45 * s)) }, align: Align::Center, ..TextStyle::default() };
            let c = RectF { x: r.x - 16.0 * s - 6.0, y: r.y - 10.0, w: r.w + 12.0, h: r.h + 20.0 };
            p.text(&self.sections[i].letter.to_string(), c, &st);
            self.hit(Part::Main, r, StartAction::Letter(i));
        }
    }

    // ---- what was opened before ----

    fn draw_recent(&mut self, p: &mut Painter, r: RectF) {
        const ROW: f32 = 46.0;
        const FOLDER_H: f32 = 52.0;
        let theme = p.theme.clone();
        self.heading(p, r, tr("Recent"));
        let list = RectF { x: r.x + 10.0, y: r.y + layout::HEAD_H, w: r.w - 20.0, h: r.h - layout::HEAD_H - FOLDER_H - 8.0 };
        let recent: Vec<Found> = self.search.recent().iter().take((list.h / ROW) as usize).cloned().collect();
        if !recent.is_empty() {
            self.draw_clear(p, Part::Recent, RectF { y: r.y + 6.0, h: layout::HEAD_H - 6.0, ..r });
        }
        if recent.is_empty() {
            let st = TextStyle { size: 12.5, color: theme.subtext, align: Align::Center, ellipsis: false, ..TextStyle::default() };
            p.text(tr("What you open here is kept for next time"), list.inset(16.0), &st);
        }
        for (i, f) in recent.iter().enumerate() {
            let row = RectF { y: list.y + i as f32 * ROW, h: ROW - 2.0, ..list };
            let on = matches!(&self.hover, Some((Part::Recent, Action::Search(SearchAction::Open(h) | SearchAction::Forget(h)))) if *h == i);
            let of = source_of(f);
            let plate = RectF { x: row.x + 7.0, y: row.y + (row.h - 32.0) / 2.0, w: 32.0, h: 32.0 };
            let own = of.as_ref().and_then(|o| self.shades.get(o).copied());
            self.draw_plate(p, plate, 10.0, own, if on { 0.6 } else { 0.0 });
            match of.and_then(|o| self.search.picture(&o)) {
                Some(b) => p.picture(&b, plate.inset(5.0), true),
                None => p.icon(glyph_for(&f.target), plate, 15.0, theme.text),
            }
            let x = plate.x + 42.0;
            let w = row.x + row.w - x - if on { 34.0 } else { 8.0 };
            p.text(f.shown_name(), RectF { x, y: row.y + 4.0, w, h: 20.0 }, &TextStyle { size: 13.0, color: theme.text, ..TextStyle::default() });
            p.text(f.shown_detail(), RectF { x, y: row.y + 23.0, w, h: 16.0 }, &TextStyle { size: 11.0, color: theme.subtext, ..TextStyle::default() });
            let hits = &mut self.hits[Part::Recent.index()];
            hits.push(HitRegion { rect: row, action: Action::Search(SearchAction::Open(i)), drag: false });
            if on {
                let b = RectF { x: row.x + row.w - 30.0, y: row.y + (row.h - 24.0) / 2.0, w: 24.0, h: 24.0 };
                self.draw_forget(p, Part::Recent, b, i);
            }
        }
        self.draw_folders(p, RectF { x: r.x + 12.0, y: r.y + r.h - FOLDER_H - 6.0, w: r.w - 24.0, h: FOLDER_H });
    }

    fn draw_folders(&mut self, p: &mut Painter, r: RectF) {
        p.round_rect(r, 18.0, faint(p.theme.text, 0x0E));
        let w = r.w / FOLDERS.len() as f32;
        for (i, entry) in FOLDERS.into_iter().enumerate() {
            let cell = RectF { x: r.x + i as f32 * w, w, ..r };
            let a = StartAction::Pin(entry.to_string());
            let side = 28.0 * (1.0 + 0.16 * self.growth(Part::Recent, &Action::Start(a.clone())));
            let icon = RectF { x: cell.x + (cell.w - side) / 2.0, y: cell.y + (cell.h - side) / 2.0, w: side, h: side };
            match self.search.picture(entry) {
                Some(b) => p.picture(&b, icon, true),
                None => p.icon('\u{E8B7}', icon, 20.0, p.theme.text),
            }
            self.hit(Part::Recent, cell, a);
        }
    }

    // ---- the cards ----

    /// The account's picture, round; a plain figure without one.
    fn draw_face(&self, p: &mut Painter, r: RectF) {
        match &self.picture {
            Some(b) => p.image(b, r, r.w / 2.0),
            None => {
                let c = p.theme.accent;
                p.blend_rect(r, r.w / 2.0, faint(c, 0xC0), faint(c, 0x50));
                p.icon(GLYPH_PERSON, r, r.w * 0.46, WHITE);
            }
        }
        p.round_rect_stroke(r, r.w / 2.0, 1.0, faint(WHITE, 0x50));
    }

    fn entries(&self, card: &Card) -> Vec<Entry> {
        match card {
            Card::Power => Vec::new(),
            Card::App { cmds, .. } | Card::Folder { cmds, .. } => cmds.iter().map(|c| Entry::new(c.glyph(), tr(c.name()), StartAction::Cmd(*c))).collect(),
            Card::Account => {
                let mut out = Vec::new();
                if self.account.mail.is_some() {
                    let more = |glyph, text, more: &str, link| Entry { more: more.to_string(), ..Entry::new(glyph, text, StartAction::Link(link)) };
                    out.push(Entry { apart: true, ..more(GLYPH_OFFICE, "Microsoft 365", tr("View account"), Link::Office) });
                    out.push(more(GLYPH_CLOUD, tr("Cloud storage"), "OneDrive", Link::Storage));
                    out.push(more(GLYPH_GIFT, tr("View my benefits"), "", Link::Benefits));
                }
                out.push(Entry { apart: true, ..Entry::new(GLYPH_SETTINGS, tr("Account settings"), StartAction::Link(Link::Account)) });
                out.push(Entry::new(power::Power::Lock.glyph(), tr("Lock"), StartAction::Do(power::Power::Lock)));
                out
            }
        }
    }

    pub(super) fn card_size(&self, card: &Card) -> (f32, f32) {
        let lines = entries_height(&self.entries(card)) + 2.0 * CARD_PAD;
        match card {
            Card::Power => (power::offered(self.can).len() as f32 * power_cell(self.can) + 2.0 * 14.0, POWER_H),
            Card::Account => (ACCOUNT_W, lines + HEADER_H + PERSON_H),
            Card::App { .. } | Card::Folder { .. } => (MENU_W, lines + MENU_HEAD_H),
        }
    }

    fn draw_power(&mut self, p: &mut Painter, r: RectF) {
        self.hit(Part::Power, r, StartAction::Nothing);
        let w = power_cell(self.can);
        for (i, a) in power::offered(self.can).into_iter().enumerate() {
            let cell = RectF { x: r.x + 14.0 + i as f32 * w, y: r.y + 6.0, w, h: r.h - 12.0 };
            let act = StartAction::Do(a);
            let g = self.growth(Part::Power, &Action::Start(act.clone())).max(if self.is_lit(Part::Power, &act) { 0.3 } else { -1.0 });
            let c = colour_of(a);
            let side = POWER_ROUND * (1.0 + 0.12 * g);
            let (cx, cy) = (cell.x + w / 2.0, cell.y + 12.0 + POWER_ROUND / 2.0);
            if g > 0.0 {
                p.glow(cx, cy, side * 0.95, faint(c, part_of(0.5 * g)));
            }
            let b = RectF { x: cx - side / 2.0, y: cy - side / 2.0, w: side, h: side };
            let lighter = |v: u8| v.saturating_add(0x30);
            p.blend_rect(b, side / 2.0, Rgba(lighter(c.0), lighter(c.1), lighter(c.2), 0xFF), c);
            p.icon(a.glyph(), b, 20.0 * (1.0 + 0.12 * g), WHITE);
            let st = TextStyle { size: 11.5, weight: 600, color: p.theme.text, align: Align::Center, ..TextStyle::default() };
            p.text(tr(a.name()), RectF { x: cell.x + 2.0, y: cell.y + 72.0, w: w - 4.0, h: 20.0 }, &st);
            self.hit(Part::Power, cell, act);
        }
    }

    fn draw_card(&mut self, p: &mut Painter, part: Part, r: RectF) {
        let Some(card) = self.card.clone() else { return };
        let theme = p.theme.clone();
        self.hit(part, r, StartAction::Nothing);
        let mut y = r.y + CARD_PAD;
        let inner = |y: f32, h: f32| RectF { x: r.x + CARD_PAD, y, w: r.w - 2.0 * CARD_PAD, h };
        match &card {
            Card::Account => {
                self.draw_person(p, part, inner(y, HEADER_H + PERSON_H));
                y += HEADER_H + PERSON_H;
            }
            Card::App { .. } | Card::Folder { .. } => {
                let name = match &card {
                    Card::App { name, .. } => name.as_str(),
                    Card::Folder { id, .. } => super::folders::folder(&self.pins, *id).map_or("", Folder::shown_name),
                    _ => "",
                };
                let st = TextStyle { size: 12.5, weight: 600, color: theme.subtext, ..TextStyle::default() };
                p.text(name, RectF { x: r.x + 20.0, w: r.w - 40.0, ..inner(y, MENU_HEAD_H) }, &st);
                y += MENU_HEAD_H;
            }
            Card::Power => {}
        }
        for e in self.entries(&card) {
            if e.apart {
                p.round_rect(RectF { x: r.x + 18.0, y: y + SEP_H / 2.0, w: r.w - 36.0, h: 1.0 }, 0.0, faint(theme.text, 0x22));
                y += SEP_H;
            }
            self.draw_entry(p, part, inner(y, LINE_H), e);
            y += LINE_H;
        }
    }

    fn draw_entry(&mut self, p: &mut Painter, part: Part, r: RectF, e: Entry) {
        let theme = p.theme.clone();
        let on = self.is_lit(part, &e.action);
        let (ink, soft) = if on { (ink_on(theme.accent), faint(ink_on(theme.accent), 0xB0)) } else { (theme.text, theme.subtext) };
        if on {
            p.round_rect(r, 14.0, theme.accent);
        }
        p.icon(e.glyph, RectF { x: r.x + 8.0, w: 32.0, ..r }, 16.0, ink);
        let st = TextStyle { size: 13.0, weight: if on { 600 } else { 400 }, color: ink, ..TextStyle::default() };
        let more = TextStyle { size: 12.0, color: soft, align: Align::Right, ..TextStyle::default() };
        let more_w = if e.more.is_empty() { 0.0 } else { p.text_width(&e.more, &more).ceil().min(r.w / 2.0) + 12.0 };
        p.text(&e.text, RectF { x: r.x + 48.0, w: r.w - 60.0 - more_w, ..r }, &st);
        if more_w > 0.0 {
            p.text(&e.more, RectF { x: r.x + r.w - more_w - 12.0, w: more_w, ..r }, &more);
        }
        self.hit(part, r, e.action);
    }

    /// The top of the account's card: what kind it is, signing out, and who.
    fn draw_person(&mut self, p: &mut Painter, part: Part, r: RectF) {
        let theme = p.theme.clone();
        let head = RectF { h: HEADER_H, ..r };
        let kind = if self.account.mail.is_some() { tr("Microsoft account") } else { tr("Local account") };
        let st = TextStyle { size: 12.5, weight: 600, color: theme.subtext, ..TextStyle::default() };
        let out = StartAction::Do(power::Power::SignOut);
        let lit = self.is_lit(part, &out);
        let bst = TextStyle { size: 12.0, weight: 600, color: if lit { ink_on(theme.accent) } else { theme.text }, align: Align::Center, ..TextStyle::default() };
        let bw = p.text_width(tr("Sign out"), &bst).ceil() + 26.0;
        let b = RectF { x: head.x + head.w - bw - 6.0, y: head.y + 9.0, w: bw, h: 28.0 };
        p.text(kind, RectF { x: head.x + 12.0, w: head.w - bw - 30.0, ..head }, &st);
        p.round_rect(b, 14.0, if lit { theme.accent } else { faint(theme.text, 0x1C) });
        p.text(tr("Sign out"), b, &bst);
        self.hit(part, b, out);
        let face = RectF { x: r.x + 12.0, y: r.y + HEADER_H + (PERSON_H - PERSON) / 2.0 - 4.0, w: PERSON, h: PERSON };
        self.draw_face(p, face);
        let x = face.x + PERSON + 16.0;
        let w = r.x + r.w - x - 8.0;
        let mail = self.account.mail.clone();
        let mut y = if mail.is_some() { face.y } else { face.y + PERSON / 2.0 - 12.0 };
        p.text(&self.account.name, RectF { x, y, w, h: 24.0 }, &TextStyle { size: 16.0, weight: 600, color: theme.text, ..TextStyle::default() });
        y += 23.0;
        let Some(mail) = mail else { return };
        p.text(&mail, RectF { x, y, w, h: 18.0 }, &TextStyle { size: 12.0, color: theme.subtext, ..TextStyle::default() });
        y += 20.0;
        let link = StartAction::Link(Link::Microsoft);
        let lst = TextStyle { size: 12.0, weight: if self.is_lit(part, &link) { 700 } else { 600 }, color: theme.accent, ..TextStyle::default() };
        let lw = (p.text_width(tr("My Microsoft account"), &lst).ceil() + 4.0).min(w);
        p.text(tr("My Microsoft account"), RectF { x, y, w: lw, h: 20.0 }, &lst);
        self.hit(part, RectF { x: x - 4.0, y, w: lw + 8.0, h: 20.0 }, link);
    }
}

/// Where the picture of a result comes from.
fn source_of(f: &Found) -> Option<String> {
    match &f.target {
        Target::App(id) => Some(format!("shell:AppsFolder\\{id}")),
        Target::File(path) => Some(path.clone()),
        _ => None,
    }
}

fn glyph_for(t: &Target) -> char {
    match t {
        Target::Page(_) => GLYPH_SETTINGS,
        Target::File(_) => GLYPH_FILE,
        Target::Web(_) => GLYPH_WEB,
        Target::Answer(_) => '\u{E8EF}',
        Target::App(_) | Target::Window(_) => GLYPH_APP,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_hello_fits_the_hour() {
        assert_eq!(hello(7), "Good morning, {}");
        assert_eq!(hello(13), "Good afternoon, {}");
        assert_eq!(hello(20), "Good evening, {}");
        assert_eq!(hello(2), "Good evening, {}", "\"good night\" says goodbye");
        assert_eq!(first_name("Ada King Lovelace"), "Ada");
        assert_eq!(first_name("ada"), "ada");
        assert_eq!(first_name(""), "");
    }

    #[test]
    fn the_letters_stand_in_the_middle_of_their_rail() {
        let rail = RectF { x: 0.0, y: 100.0, w: 30.0, h: 400.0 };
        let (a, z) = (rail_letter(rail, 0, 10), rail_letter(rail, 9, 10));
        assert_eq!((a.y - 100.0, a.h), (500.0 - z.y - z.h, 20.0));
        // Many are closer together, and all inside.
        let last = rail_letter(rail, 39, 40);
        assert!((last.y + last.h - 500.0).abs() < 0.01);
    }
}
