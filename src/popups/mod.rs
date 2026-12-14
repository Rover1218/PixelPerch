//! Short popups (volume, mic, caps lock, brightness, Bluetooth, errors,
//! notifications), one at a time: levels and single words in a small pill,
//! the rest at `SizeClass::Popup`, and a notification with more to read at
//! `SizeClass::Message`.

pub mod chime;
pub mod osd;
pub mod sources;
pub mod volume_keys;

use std::collections::VecDeque;
use std::mem::discriminant;

use crate::i18n::{tr, trf};
use crate::config::{PopupsCfg, Rgba};
use crate::layout::{RectF, SizeClass};
use crate::ui::painter::{Align, Painter, TextStyle};

#[derive(Clone, Debug, PartialEq)]
pub enum PopupKind {
    Volume { level: f32, muted: bool },
    Mic(bool),
    Caps(bool),
    Brightness(u8),
    Bluetooth { name: String, battery: Option<u8> },
    Error(String),
    /// The Widgets tab's timer ran out.
    Timer { minutes: u32 },
    /// A reminder from the Calendar tab.
    Reminder { what: String, when: String },
    /// `aumid`: the app it came from, opened by a click (empty: unknown).
    /// `title` is the toast's first line (often who wrote), `body` the rest.
    Notification { app: String, title: String, body: String, aumid: String },
    /// Something the Tools tab has done (or couldn't do).
    Note { glyph: char, title: String, detail: String },
}

const ERROR_MS: u64 = 5000;
const TIMER_MS: u64 = 8000;
const REMINDER_MS: u64 = 12_000;
const LONG_MS: u64 = 3000;
/// What `popups.notification_ms` may be: long enough to see, short enough
/// not to stay for good.
const NOTIFICATION_MS: (u64, u64) = (1000, 60_000);
/// Roughly how many narrow letters a popup's second line holds.
const ONE_LINE: usize = 44;
/// The most lines of a notification's text a popup shows.
const MESSAGE_LINES: usize = 3;

impl PopupKind {
    /// How long this kind shows.
    pub fn duration(&self, cfg: &PopupsCfg) -> u64 {
        match self {
            PopupKind::Error(_) => ERROR_MS,
            PopupKind::Timer { .. } => TIMER_MS,
            PopupKind::Reminder { .. } => REMINDER_MS,
            PopupKind::Notification { .. } => (cfg.notification_ms as u64).clamp(NOTIFICATION_MS.0, NOTIFICATION_MS.1),
            PopupKind::Bluetooth { .. } | PopupKind::Note { .. } => LONG_MS,
            _ => cfg.duration_ms as u64,
        }
    }

    /// The island's size for it.
    pub fn size(&self) -> SizeClass {
        match self {
            PopupKind::Volume { .. } | PopupKind::Brightness(_) | PopupKind::Mic(_) | PopupKind::Caps(_) => SizeClass::Level,
            PopupKind::Notification { body, .. } if !fits_one_line(body) => SizeClass::Message,
            PopupKind::Bluetooth { .. } | PopupKind::Error(_) | PopupKind::Timer { .. } | PopupKind::Reminder { .. } | PopupKind::Notification { .. } | PopupKind::Note { .. } => {
                SizeClass::Popup
            },
        }
    }

    /// Windows has a popup of its own for it.
    pub fn doubles_windows(&self) -> bool {
        matches!(self, PopupKind::Volume { .. } | PopupKind::Brightness(_))
    }

    /// Waits until it can be seen, when the island is hidden or open.
    pub fn can_wait(&self) -> bool {
        matches!(self, PopupKind::Reminder { .. })
    }

    /// `other` takes its place; two reminders both show.
    fn same_variant(&self, other: &PopupKind) -> bool {
        discriminant(self) == discriminant(other) && (!self.can_wait() || self == other)
    }
}

/// Whether `text` fits on a popup's second line. A guess, as the size is
/// chosen before anything is drawn: wide letters (Chinese, Japanese, Korean,
/// emoji) count twice.
pub fn fits_one_line(text: &str) -> bool {
    let text = text.trim();
    if text.contains('\n') {
        return false;
    }
    let wide = |c: char| {
        matches!(c as u32, 0x1100..=0x115F | 0x2E80..=0xA4CF | 0xAC00..=0xD7A3 | 0xF900..=0xFAFF | 0xFE30..=0xFE4F | 0xFF00..=0xFF60 | 0xFFE0..=0xFFE6 | 0x1F300..=0x1FAFF | 0x20000..=0x3FFFD)
    };
    text.chars().map(|c| if wide(c) { 2 } else { 1 }).sum::<usize>() <= ONE_LINE
}

/// One popup at a time.A popup of the same kind replaces the showing one
/// (or a waiting one) and restarts its timer; other kinds wait in order. A
/// waiting popup's time starts when the one before it ends.
#[derive(Default)]
pub struct PopupQueue {
    showing: Option<(PopupKind, u64)>,
    waiting: VecDeque<(PopupKind, u64)>,
}

impl PopupQueue {
    pub fn push(&mut self, k: PopupKind, now_ms: u64, cfg: &PopupsCfg) {
        let dur = k.duration(cfg);
        if let Some((cur, deadline)) = &mut self.showing {
            if cur.same_variant(&k) {
                *cur = k;
                *deadline = now_ms + dur;
                return;
            }
        } else {
            self.showing = Some((k, now_ms + dur));
            return;
        }
        if let Some(slot) = self.waiting.iter_mut().find(|(w, _)| w.same_variant(&k)) {
            *slot = (k, dur);
        } else {
            self.waiting.push_back((k, dur));
        }
    }

    /// The popup to show at `now_ms`, advancing past expired ones.
    pub fn current(&mut self, now_ms: u64) -> Option<&PopupKind> {
        while let Some((_, deadline)) = self.showing {
            if now_ms < deadline {
                break;
            }
            self.showing = self.waiting.pop_front().map(|(k, d)| (k, deadline + d));
        }
        self.showing.as_ref().map(|(k, _)| k)
    }

    /// When the showing popup ends (for arming a one-shot timer).
    pub fn deadline(&self) -> Option<u64> {
        self.showing.as_ref().map(|(_, d)| *d)
    }

    /// Empties it; those that hadn't shown yet and must be seen come back.
    pub fn clear(&mut self) -> Vec<PopupKind> {
        self.showing = None;
        self.waiting.drain(..).map(|(k, _)| k).filter(PopupKind::can_wait).collect()
    }
}

/// What a popup shows: an icon, a title, a detail line and optionally a level bar.
#[derive(Clone, Debug, PartialEq)]
pub struct PopupContent {
    pub glyph: char,
    pub title: String,
    pub detail: String,
    /// Small, after the title: the app a notification came from.
    pub from: String,
    /// 0..=1 for level popups (volume, brightness).
    pub level: Option<f32>,
    /// Muted: its level bar is dimmed.
    pub muted: bool,
}

fn on_off(b: bool) -> String {
    if b { tr("On").into() } else { tr("Off").into() }
}

pub fn popup_content(k: &PopupKind) -> PopupContent {
    let (glyph, title, detail, level) = match k {
        PopupKind::Volume { level, muted } => {
            let glyph = match (*muted, *level) {
                (true, _) => '\u{E74F}',
                (_, l) if l < 0.01 => '\u{E992}',
                (_, l) if l < 0.34 => '\u{E993}',
                (_, l) if l < 0.67 => '\u{E994}',
                _ => '\u{E995}',
            };
            let detail = if *muted { tr("Muted").into() } else { format!("{}%", (level * 100.0).round() as u32) };
            (glyph, tr("Volume").into(), detail, Some(*level))
        }
        PopupKind::Mic(muted) => {
            let glyph = if *muted { '\u{EC54}' } else { '\u{E720}' };
            (glyph, tr("Microphone").into(), if *muted { tr("Muted").into() } else { tr("On").into() }, None)
        }
        PopupKind::Caps(on) => ('\u{E765}', tr("Caps Lock").into(), on_off(*on), None),
        PopupKind::Brightness(b) => ('\u{E706}', tr("Brightness").into(), format!("{b}%"), Some(*b as f32 / 100.0)),
        PopupKind::Bluetooth { name, battery } => {
            let detail = match battery {
                Some(b) => format!("{} · {b}%", tr("Connected")),
                None => tr("Connected").into(),
            };
            ('\u{E702}', name.clone(), detail, None)
        }
        PopupKind::Error(msg) => ('\u{E783}', tr("Settings error").into(), msg.clone(), None),
        PopupKind::Timer { minutes } => ('\u{E916}', tr("Time's up").into(), trf("Your {} minute timer", &[minutes]), None),
        PopupKind::Reminder { what, when } => ('\u{E787}', what.clone(), when.clone(), None),
        // Who wrote, and what; the app is named beside it.
        PopupKind::Notification { app, title, body, .. } if !body.trim().is_empty() => {
            let who = if title.is_empty() { app.clone() } else { title.clone() };
            ('\u{EA8F}', who, body.trim().to_string(), None)
        }
        PopupKind::Notification { app, title, .. } => ('\u{EA8F}', app.clone(), title.clone(), None),
        PopupKind::Note { glyph, title, detail } => (*glyph, title.clone(), detail.clone(), None),
    };
    let muted = matches!(k, PopupKind::Volume { muted: true, .. });
    let from = match k {
        PopupKind::Notification { app, .. } if *app != title => app.clone(),
        _ => String::new(),
    };
    PopupContent { glyph, title, detail, from, level, muted }
}

/// The small pill: an icon, then a bar and its number, or a name and a word.
fn draw_small(p: &mut Painter, r: RectF, c: &PopupContent) {
    let theme = p.theme.clone();
    let icon = RectF { x: r.x + 12.0, y: r.y, w: 20.0, h: r.h };
    p.icon(c.glyph, icon, 15.0, theme.text);
    let word = TextStyle { size: 12.5, weight: 600, color: theme.text, align: Align::Right, ..TextStyle::default() };
    let (left, right) = (icon.x + icon.w + 10.0, r.x + r.w - 16.0);
    // Room for the word, however long it is in this language.
    let word_w = (p.text_width(&c.detail, &word).ceil() + 2.0).clamp(46.0, (right - left) / 2.0);
    p.text(&c.detail, RectF { x: right - word_w, y: r.y, w: word_w, h: r.h }, &word);
    let rest = RectF { x: left, y: r.y, w: right - word_w - 8.0 - left, h: r.h };
    match c.level {
        Some(level) => {
            let color = if c.muted { theme.subtext } else { theme.accent };
            p.progress(RectF { y: r.y + (r.h - 5.0) / 2.0, h: 5.0, ..rest }, level, color);
        }
        None => p.text(&c.title, rest, &TextStyle { align: Align::Left, ..word }),
    }
}

/// Draws a popup filling `r` (the island at the popup's size).
pub fn draw(p: &mut Painter, r: RectF, k: &PopupKind) {
    let c = popup_content(k);
    if k.size() == SizeClass::Level {
        return draw_small(p, r, &c);
    }
    let theme = p.theme.clone();
    let accent = if matches!(k, PopupKind::Error(_)) { Rgba(0xFF, 0x6B, 0x6B, 0xFF) } else { theme.accent };
    let title = TextStyle { size: 13.0, weight: 600, color: theme.text, ..TextStyle::default() };
    let sub = TextStyle { size: 12.0, weight: 400, color: theme.subtext, ..TextStyle::default() };
    let text_x = r.x + 12.0 + 40.0 + 12.0;
    let text_w = r.x + r.w - 16.0 - text_x;
    // A long message: its lines under the title, the two centred together.
    let lines = (k.size() == SizeClass::Message).then(|| p.lines_at_most(&c.detail, text_w, &sub, MESSAGE_LINES)).flatten();
    let top = match &lines {
        Some((_, h)) => (r.y + (r.h - 20.0 - h.ceil()) / 2.0).round(),
        None => r.y + 10.0,
    };
    let tile_y = if lines.is_some() { top } else { r.y + (r.h - 40.0) / 2.0 };
    let tile = RectF { x: r.x + 12.0, y: tile_y, w: 40.0, h: 40.0 };
    // A notification shows its app's own picture once it is ready (#24).
    let app = match k {
        PopupKind::Notification { aumid, .. } => crate::ui::app_icons::get(aumid),
        _ => None,
    };
    match app {
        Some(bmp) => p.scaled_image(&bmp, RectF { x: tile.x + 4.0, y: tile.y + 4.0, w: 32.0, h: 32.0 }),
        None => {
            p.round_rect(tile, 12.0, Rgba(accent.0, accent.1, accent.2, 0x2E));
            p.icon(c.glyph, tile, 18.0, accent);
        }
    }

    // The app's name, small at the end of the title's line, takes at most a third.
    let small = TextStyle { size: 11.0, align: Align::Right, ..sub };
    let from_w = if c.from.is_empty() { 0.0 } else { (p.text_width(&c.from, &small).ceil() + 2.0).min(text_w / 3.0) };
    if from_w > 0.0 {
        p.text(&c.from, RectF { x: text_x + text_w - from_w, y: top, w: from_w, h: 20.0 }, &small);
    }
    let title_w = if from_w > 0.0 { text_w - from_w - 8.0 } else { text_w };
    p.text(&c.title, RectF { x: text_x, y: top, w: title_w, h: 20.0 }, &title);
    match &lines {
        Some((l, _)) => p.draw_lines(l, text_x, top + 20.0, sub.color),
        None => p.text(&c.detail, RectF { x: text_x, y: top + 20.0, w: text_w, h: 18.0 }, &sub),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ms(duration_ms: u32) -> PopupsCfg {
        PopupsCfg { duration_ms, ..PopupsCfg::default() }
    }

    #[test]
    fn volume_content_shows_percent_and_mute_glyph() {
        let c = popup_content(&PopupKind::Volume { level: 0.42, muted: false });
        assert_eq!((c.title.as_str(), c.detail.as_str(), c.level), ("Volume", "42%", Some(0.42)));
        let m = popup_content(&PopupKind::Volume { level: 0.42, muted: true });
        assert_eq!((m.glyph, m.detail.as_str()), ('\u{E74F}', "Muted"));
    }

    #[test]
    fn bluetooth_content_shows_battery_when_known() {
        let c = popup_content(&PopupKind::Bluetooth { name: "Buds".into(), battery: Some(80) });
        assert_eq!((c.title.as_str(), c.detail.as_str(), c.level), ("Buds", "Connected · 80%", None));
        let n = popup_content(&PopupKind::Bluetooth { name: "Mouse".into(), battery: None });
        assert_eq!(n.detail, "Connected");
    }

    #[test]
    fn caps_and_mic_content() {
        assert_eq!(popup_content(&PopupKind::Caps(true)).detail, "On");
        assert_eq!(popup_content(&PopupKind::Mic(true)).glyph, '\u{EC54}');
        assert_eq!(popup_content(&PopupKind::Brightness(70)).level, Some(0.7));
    }

    #[test]
    fn same_kind_replaces_and_extends() {
        let mut q = PopupQueue::default();
        q.push(PopupKind::Volume { level: 0.2, muted: false }, 0, &ms(1500));
        q.push(PopupKind::Volume { level: 0.4, muted: false }, 1000, &ms(1500));
        assert_eq!(q.current(2400), Some(&PopupKind::Volume { level: 0.4, muted: false }));
        assert_eq!(q.current(2600), None);
    }

    #[test]
    fn different_kind_queues_fifo() {
        let mut q = PopupQueue::default();
        q.push(PopupKind::Caps(true), 0, &ms(1500));
        q.push(PopupKind::Mic(true), 100, &ms(1500));
        assert_eq!(q.current(200), Some(&PopupKind::Caps(true)));
        assert_eq!(q.current(1600), Some(&PopupKind::Mic(true)));
        assert_eq!(q.current(3200), None);
    }

    #[test]
    fn two_reminders_for_the_same_time_both_show() {
        let r = |what: &str| PopupKind::Reminder { what: what.into(), when: "Today, 18:00".into() };
        let mut q = PopupQueue::default();
        q.push(r("a"), 0, &ms(1000));
        q.push(r("b"), 0, &ms(1000));
        q.push(r("c"), 0, &ms(1000));
        assert_eq!(q.current(REMINDER_MS - 1), Some(&r("a")));
        assert_eq!(q.current(REMINDER_MS + 1), Some(&r("b")));
        assert_eq!(q.current(2 * REMINDER_MS + 1), Some(&r("c")));
    }

    #[test]
    fn opening_the_island_keeps_the_reminders_not_shown_yet() {
        let r = |what: &str| PopupKind::Reminder { what: what.into(), when: "Today, 18:00".into() };
        let mut q = PopupQueue::default();
        q.push(r("seen"), 0, &ms(1000));
        q.push(PopupKind::Timer { minutes: 5 }, 0, &ms(1000));
        q.push(r("next"), 0, &ms(1000));
        assert_eq!(q.clear(), [r("next")]);
        assert_eq!(q.current(0), None);
    }

    #[test]
    fn expired_popup_advances() {
        let mut q = PopupQueue::default();
        q.push(PopupKind::Brightness(50), 0, &ms(1000));
        q.push(PopupKind::Caps(false), 0, &ms(1000));
        assert_eq!(q.current(1001), Some(&PopupKind::Caps(false)));
        assert!(q.deadline().is_some());
    }

    #[test]
    fn error_uses_5000ms() {
        let mut q = PopupQueue::default();
        q.push(PopupKind::Error("bad".into()), 0, &ms(1500));
        assert!(q.current(4999).is_some());
        assert!(q.current(5001).is_none());
    }

    #[test]
    fn bluetooth_uses_3000ms() {
        let mut q = PopupQueue::default();
        q.push(PopupKind::Bluetooth { name: "Buds".into(), battery: Some(80) }, 0, &ms(1500));
        assert!(q.current(2999).is_some());
        assert!(q.current(3001).is_none());
    }

    #[test]
    fn a_notification_stays_as_long_as_set() {
        let cfg = PopupsCfg::default();
        assert_eq!(cfg.notification_ms, 6000, "long enough to read a message");
        let mut q = PopupQueue::default();
        q.push(notice("Anna", "Lunch?"), 0, &cfg);
        assert!(q.current(5999).is_some());
        assert!(q.current(6001).is_none());
        let long = PopupsCfg { notification_ms: 12_000, ..cfg.clone() };
        assert_eq!(notice("a", "b").duration(&long), 12_000);
        assert_eq!(PopupKind::Caps(true).duration(&long), 1500, "other popups keep their own time");
        let silly = |ms| notice("a", "b").duration(&PopupsCfg { notification_ms: ms, ..cfg.clone() });
        assert_eq!((silly(0), silly(10_000_000)), (1000, 60_000));
    }

    fn notice(title: &str, body: &str) -> PopupKind {
        PopupKind::Notification { app: "Chat".into(), title: title.into(), body: body.into(), aumid: String::new() }
    }

    #[test]
    fn a_notification_shows_who_wrote_and_what_with_its_app_beside() {
        let c = popup_content(&notice("Anna", "  Lunch at one?\n"));
        assert_eq!((c.title.as_str(), c.detail.as_str(), c.from.as_str()), ("Anna", "Lunch at one?", "Chat"));
        let bare = popup_content(&notice("New sign-in", ""));
        assert_eq!((bare.title.as_str(), bare.detail.as_str(), bare.from.as_str()), ("Chat", "New sign-in", ""), "as before: the app, then its line");
        let untitled = popup_content(&notice("", "Backup finished"));
        assert_eq!((untitled.title.as_str(), untitled.from.as_str()), ("Chat", ""));
    }

    #[test]
    fn a_long_message_gets_the_taller_popup() {
        assert_eq!(notice("Anna", "Lunch at one?").size(), SizeClass::Popup);
        assert_eq!(notice("Anna", "").size(), SizeClass::Popup);
        assert_eq!(notice("Anna", "Are we still on for Saturday? I could bring the cake and the candles").size(), SizeClass::Message);
        assert_eq!(notice("Anna", "Yes\nSee you").size(), SizeClass::Message, "more than one line");
        assert!(fits_one_line(&"a".repeat(ONE_LINE)));
        assert!(!fits_one_line(&"a".repeat(ONE_LINE + 1)));
        assert!(!fits_one_line(&"字".repeat(ONE_LINE / 2 + 1)), "wide letters take twice the room");
        assert_eq!(PopupKind::Error("x".into()).size(), SizeClass::Popup);
    }

    const SHORT: &str = "Lunch at one?";
    const LONG: &str = "Are we still on for Saturday? I could bring the cake, the candles and the little paper hats, \
        and Sam asked whether the garden is big enough for the long table, or should we rent the one from the hall instead?";

    /// A notification as the island shows it, at the island's own size.
    fn picture(name: &str, k: &PopupKind, island: &crate::config::IslandCfg) {
        let (w, h) = crate::layout::island_size_dip(island, k.size());
        let sh = crate::layout::shoulder_dip(island, k.size());
        let body = w - 2.0 * sh;
        crate::ui::painter::shot::take(name, body as u32, h as u32, |p| {
            let bmp = crate::ui::painter::shot::app_icon(p, 64, '\u{E8BD}', Rgba(0x25, 0xA8, 0x5A, 0xFF));
            crate::ui::app_icons::put_for_test("chat.app", bmp);
            draw(p, RectF { x: 0.0, y: 0.0, w: body, h }, k)
        });
    }

    #[test]
    #[ignore = "draws pictures into NP_SHOTS"]
    fn picture_notification_popups() {
        let island = crate::config::IslandCfg::default();
        let narrow = crate::config::IslandCfg { expanded_w: crate::layout::OPEN_WIDTH_MIN, ..island.clone() };
        let with = |title: &str, body: &str| PopupKind::Notification { app: "Chat".into(), title: title.into(), body: body.into(), aumid: "chat.app".into() };
        for (cfg, w) in [(&island, "wide"), (&narrow, "520")] {
            picture(&format!("popup-notification-short-{w}"), &with("Anna Lindqvist", SHORT), cfg);
            picture(&format!("popup-notification-long-{w}"), &with("Anna Lindqvist", LONG), cfg);
            picture(&format!("popup-notification-two-lines-{w}"), &with("Anna", "Yes!\nSee you there"), cfg);
            picture(&format!("popup-notification-bare-{w}"), &with("Your backup has finished", ""), cfg);
            picture(&format!("popup-notification-long-name-{w}"), &with(&"Very long name of a group chat ".repeat(3), LONG), cfg);
            picture(&format!("popup-notification-cut-{w}"), &with("Anna Lindqvist", &format!("{LONG} {LONG}")), cfg);
            picture(&format!("popup-notification-wide-letters-{w}"), &with("李明", &"明天下午三点在咖啡馆见面，别忘了带上那本书。".repeat(4)), cfg);
        }
    }

    #[test]
    fn same_kind_waiting_in_queue_is_updated_in_place() {
        let mut q = PopupQueue::default();
        q.push(PopupKind::Caps(true), 0, &ms(1000));
        q.push(PopupKind::Volume { level: 0.1, muted: false }, 0, &ms(1000));
        q.push(PopupKind::Volume { level: 0.9, muted: false }, 10, &ms(1000));
        assert_eq!(q.current(1001), Some(&PopupKind::Volume { level: 0.9, muted: false }));
    }
}
