//! The batteries of a wireless mouse, keyboard and headset on the dock
//! (`[taskbar] devices`). They are asked every other minute while this is on
//! (`hid.rs`); what is off, or not there, doesn't show.

use super::hid::{self, Device, Found, Kind};
use crate::config::{Rgba, Theme};
use crate::events::{AppEvent, EventSender};
use crate::i18n::trf;
use crate::layout::RectF;
use crate::ui::painter::{Align, Painter, TextStyle};
use crate::widgets::timer::now_ms;

/// A click opens Windows' page for devices.
pub const PAGE: &str = "ms-settings:bluetooth";

/// How often they are asked. The dock looks once a minute, not to the second.
const EVERY_MS: u64 = 110_000;
/// A mouse that lies still sleeps and doesn't answer: its last level is kept
/// this long.
const ASLEEP_MS: u64 = 60 * 60_000;
/// More than this the dock has no room for.
const MOST: usize = 4;
/// From here down the percentage is red.
const LOW: u8 = 15;

const ICON: f32 = 16.0;
const GAP: f32 = 3.0;
const LINE_H: f32 = 16.0;
const TEXT: f32 = 12.0;
const RED: Rgba = Rgba(0xF0, 0x4F, 0x4F, 0xFF);

#[derive(Default)]
pub struct Devices {
    on: bool,
    asked: Option<u64>,
    asking: bool,
    /// Each with when it last answered.
    known: Vec<(Device, u64)>,
}

impl Devices {
    pub fn follow(&mut self, on: bool) {
        if on != self.on {
            *self = Devices { on, ..Devices::default() };
        }
    }

    /// Asks in the background; `AppEvent::Devices` brings the answers.
    pub fn look(&mut self, tx: &EventSender) {
        let now = now_ms();
        if !self.is_due(now) {
            return;
        }
        (self.asked, self.asking) = (Some(now), true);
        let (tx, known) = (tx.clone(), self.now());
        crate::net::spawn("batteries", move || tx.send(AppEvent::Devices(hid::look(&known))));
    }

    fn is_due(&self, now: u64) -> bool {
        self.on && !self.asking && self.asked.is_none_or(|t| now.saturating_sub(t) >= EVERY_MS)
    }

    /// Takes the answers; true when the dock is to draw them.
    pub fn take(&mut self, found: Found) -> bool {
        self.take_at(found, now_ms())
    }

    fn take_at(&mut self, found: Found, now: u64) -> bool {
        self.asking = false;
        if !self.on {
            return false;
        }
        let before = self.now();
        let Found { devices, receivers } = found;
        // A mouse on its cable answers there, under the same name.
        let answered = |d: &Device| devices.iter().any(|n| n.name == d.name || (n.receiver == d.receiver && n.slot == d.slot));
        self.known.retain(|(d, heard)| receivers.contains(&d.receiver) && now.saturating_sub(*heard) < ASLEEP_MS && !answered(d));
        self.known.extend(devices.into_iter().map(|d| (d, now)));
        self.known.sort_by(|(a, _), (b, _)| (a.kind, &a.name).cmp(&(b.kind, &b.name)));
        self.now() != before
    }

    /// Empty when it is off, or nothing answers.
    pub fn now(&self) -> Vec<Device> {
        self.known.iter().take(MOST).map(|(d, _)| d.clone()).collect()
    }

    /// "Arctis Nova 7P: 60% · G502 X PLUS: 79%, charging"
    pub fn tip(&self) -> String {
        let one = |d: &Device| {
            let level = format!("{}: {}%", d.name, d.level);
            if d.charging { trf("{}, charging", &[&level]) } else { level }
        };
        self.now().iter().map(one).collect::<Vec<_>>().join(" \u{00B7} ")
    }
}

fn glyph(kind: Kind) -> char {
    match kind {
        Kind::Headset => '\u{E7F6}',
        Kind::Mouse => '\u{E962}',
        Kind::Keyboard => '\u{E765}',
    }
}

/// Each device's picture beside its percentage; down a side, over it.
pub fn draw(p: &mut Painter, cell: RectF, all: &[Device], theme: &Theme, charging: Rgba, narrow: bool) {
    let n = all.len().max(1) as f32;
    for (i, d) in all.iter().enumerate() {
        let i = i as f32;
        let part = if narrow { RectF { y: cell.y + cell.h / n * i, h: cell.h / n, ..cell } } else { RectF { x: cell.x + cell.w / n * i, w: cell.w / n, ..cell } };
        let icon = if d.charging { charging } else { theme.text };
        let color = if d.level <= LOW && !d.charging { RED } else { theme.text };
        let label = format!("{}%", d.level);
        let mid = part.y + part.h / 2.0;
        let st = TextStyle { size: TEXT, color, align: Align::Left, ..TextStyle::default() };
        if narrow {
            p.icon(glyph(d.kind), RectF { y: mid - LINE_H, h: LINE_H, ..part }, ICON, icon);
            p.text(&label, RectF { y: mid, h: LINE_H, ..part }, &TextStyle { align: Align::Center, ..st });
        } else {
            let w = p.text_width(&label, &st).ceil() + 1.0;
            let x = part.x + (part.w - ICON - GAP - w) / 2.0;
            p.icon(glyph(d.kind), RectF { x, w: ICON, ..part }, ICON, icon);
            p.text(&label, RectF { x: x + ICON + GAP, y: mid - LINE_H / 2.0, w, h: LINE_H }, &st);
        }
    }
}

/// Made-up devices for pictures and tests.
#[cfg(test)]
pub fn sample() -> Vec<Device> {
    let one = |kind, name: &str, level| Device { receiver: "r".into(), slot: 1, kind, name: name.into(), level, charging: false };
    vec![one(Kind::Headset, "Headset", 60), one(Kind::Mouse, "Mouse", 79)]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn on() -> Devices {
        Devices { on: true, ..Devices::default() }
    }

    fn found(devices: Vec<Device>, receivers: &[&str]) -> Found {
        Found { devices, receivers: receivers.iter().map(|r| (*r).into()).collect() }
    }

    fn mouse(receiver: &str, level: u8) -> Device {
        Device { receiver: receiver.into(), level, ..sample().remove(1) }
    }

    fn headset() -> Device {
        Device { receiver: "h".into(), ..sample().remove(0) }
    }

    #[test]
    fn a_sleeping_mouse_keeps_its_level_for_an_hour_and_a_headset_that_is_off_goes() {
        let mut d = on();
        assert!(d.take_at(found(vec![mouse("m", 79), headset()], &["m"]), 0));
        assert_eq!(d.now(), [headset(), mouse("m", 79)], "the headset first");
        assert!(d.take_at(found(vec![], &["m"]), 1000));
        assert_eq!(d.now(), [mouse("m", 79)]);
        assert!(!d.take_at(found(vec![], &["m"]), ASLEEP_MS - 1), "nothing new to draw");
        assert!(d.take_at(found(vec![], &["m"]), ASLEEP_MS) && d.now().is_empty());
    }

    #[test]
    fn a_mouse_goes_with_its_receiver_and_shows_once_on_its_cable() {
        let mut d = on();
        d.take_at(found(vec![mouse("m", 79)], &["m"]), 0);
        d.take_at(found(vec![mouse("cable", 80)], &["m"]), 1);
        assert_eq!(d.now(), [mouse("cable", 80)]);
        d.take_at(found(vec![], &[]), 2);
        assert!(d.now().is_empty());
    }

    #[test]
    fn they_are_asked_every_other_minute_and_only_while_on() {
        let mut d = Devices::default();
        assert!(!d.is_due(0) && !d.take_at(found(sample(), &[]), 0) && d.now().is_empty());
        d.follow(true);
        assert!(d.is_due(0));
        (d.asked, d.asking) = (Some(0), true);
        assert!(!d.is_due(EVERY_MS), "still waiting for the last answer");
        assert!(d.take_at(found(sample(), &[]), 1));
        assert!(!d.is_due(60_000) && d.is_due(120_000));
        d.follow(false);
        assert!(d.now().is_empty() && d.tip().is_empty());
    }

    #[test]
    fn the_tip_names_each_device() {
        let mut d = on();
        d.take_at(found(vec![headset(), Device { charging: true, ..mouse("m", 79) }], &[]), 0);
        assert_eq!(d.tip(), "Headset: 60% \u{00B7} Mouse: 79%, charging");
    }
}
