//! Settings' "Your calendars": following a calendar by its secret link, with
//! the steps to find that link at Google Calendar, Outlook and Todoist.

use crate::calendar::feeds::{self, Check, Feed};
use crate::config::Rgba;
use crate::layout::RectF;
use crate::ui::painter::{Align, Painter, TextStyle};

/// Where the link is found: the name, the settings page, and the steps.
pub struct Provider {
    pub name: &'static str,
    pub page: &'static str,
    pub steps: [&'static str; 3],
}

pub const PROVIDERS: [Provider; 3] = [
    Provider {
        name: "Google",
        page: "https://calendar.google.com/calendar/r/settings",
        steps: [
            "Open Google Calendar's settings with the button below.",
            "On the left, under \u{201C}Settings for my calendars\u{201D}, pick a calendar.",
            "Copy \u{201C}Secret address in iCal format\u{201D}, then press Paste link.",
        ],
    },
    Provider {
        name: "Outlook",
        page: "https://outlook.live.com/calendar/0/options/calendar/SharedCalendars",
        steps: [
            "Open Outlook's shared calendar settings with the button below.",
            "Under \u{201C}Publish a calendar\u{201D}, pick a calendar and \u{201C}Can view all details\u{201D}, then Publish.",
            "Copy the ICS link, then press Paste link.",
        ],
    },
    Provider {
        name: "Todoist",
        page: "https://app.todoist.com/app/settings/integrations",
        steps: [
            "Open Todoist's integration settings with the button below.",
            "Find \u{201C}Calendar Subscription URL\u{201D} (or a project's \u{201C}Project calendar feed\u{201D}).",
            "Copy the link, then press Paste link.",
        ],
    },
];

const GOOD: Rgba = Rgba(0x5E, 0xD6, 0x7E, 0xFF);
const TROUBLE: Rgba = Rgba(0xFF, 0xC4, 0x4D, 0xFF);
const LINE_H: f32 = 20.0;
const FEED_H: f32 = 30.0;
/// From the row's top to the provider choice.
const FIRST: f32 = 58.0;
/// The part above the list of calendars.
const ABOVE_LIST: f32 = 236.0;

/// What a press does here.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum CalHit {
    Provider(usize),
    Open(usize),
    Paste,
    Remove(usize),
}

/// The row's height with `feeds` calendars followed.
pub fn height(feeds: usize) -> f32 {
    ABOVE_LIST + feeds as f32 * FEED_H + 12.0
}

/// What the last link added came to, and in what colour.
pub fn words(c: &Check) -> (String, Option<Rgba>) {
    match c {
        Check::Idle => ("Only read: Lumo never changes your calendar.".into(), None),
        Check::Checking => ("Checking the link\u{2026}".into(), None),
        Check::Found { name, events } => (format!("Found {events} {} in {name} \u{2713}", if *events == 1 { "event" } else { "events" }), Some(GOOD)),
        Check::NotALink => ("That isn't a calendar link: copy the link first, then press Paste link.".into(), Some(TROUBLE)),
        Check::NotCalendar => ("That link gives a web page, not a calendar: copy the secret (iCal) address.".into(), Some(TROUBLE)),
        Check::NoAnswer => ("The link didn't answer: check the internet connection, or copy it again.".into(), Some(TROUBLE)),
        Check::Already => ("That calendar is here already.".into(), None),
        Check::TooMany => ("Up to 8 calendars can be followed.".into(), Some(TROUBLE)),
    }
}

/// How a followed calendar is doing.
fn state_of(f: &Feed) -> String {
    match f.count {
        Some(1) => "1 event".into(),
        Some(n) => format!("{n} events"),
        None => "Not read yet".into(),
    }
}

fn faint(a: u8) -> Rgba {
    Rgba(0xFF, 0xFF, 0xFF, a)
}

/// Draws the part below the row's label; `chosen` is the provider shown.
pub fn draw(p: &mut Painter, r: RectF, chosen: usize, hits: &mut Vec<(RectF, CalHit)>, button: &mut dyn FnMut(&mut Painter, f32, f32, &str) -> RectF) {
    let x0 = r.x + 18.0;
    let mut x = x0;
    let y = r.y + FIRST;
    for (i, pr) in PROVIDERS.iter().enumerate() {
        let s = RectF { x, y, w: 26.0 + pr.name.len() as f32 * 7.2, h: 28.0 };
        let on = i == chosen;
        p.round_rect(s, 14.0, faint(if on { 0x2A } else { 0x10 }));
        let st = TextStyle { size: 12.0, weight: if on { 600 } else { 400 }, color: faint(if on { 0xFF } else { 0xA8 }), align: Align::Center, ..TextStyle::default() };
        p.text(pr.name, s, &st);
        hits.push((s, CalHit::Provider(i)));
        x += s.w + 6.0;
    }
    let pr = &PROVIDERS[chosen.min(PROVIDERS.len() - 1)];
    let step = TextStyle { size: 12.0, color: faint(0xD8), ..TextStyle::default() };
    for (k, s) in pr.steps.iter().enumerate() {
        p.text(&format!("{}.  {s}", k + 1), RectF { x: x0, y: y + 40.0 + k as f32 * LINE_H, w: r.w - 36.0, h: LINE_H }, &step);
    }
    let by = y + 40.0 + 3.0 * LINE_H + 8.0;
    let open = button(p, x0, by, &format!("Open {}", pr.name));
    hits.push((open, CalHit::Open(chosen)));
    let paste = button(p, open.x + open.w + 10.0, by, "Paste link");
    hits.push((paste, CalHit::Paste));
    let (said, colour) = words(&feeds::check());
    let st = TextStyle { size: 12.0, weight: if colour.is_some() { 600 } else { 400 }, color: colour.unwrap_or(faint(0x88)), ..TextStyle::default() };
    p.text(&said, RectF { x: x0, y: by + 40.0, w: r.w - 36.0, h: LINE_H }, &st);
    let mut fy = r.y + ABOVE_LIST;
    for (i, f) in feeds::feeds().iter().enumerate() {
        let line = RectF { x: x0, y: fy, w: r.w - 36.0, h: FEED_H };
        p.circle(line.x + 5.0, line.y + FEED_H / 2.0, 4.0, f.colour);
        let name = TextStyle { size: 12.5, weight: 600, color: faint(0xFF), ellipsis: true, ..TextStyle::default() };
        p.text(&f.name, RectF { x: line.x + 18.0, w: line.w * 0.5, ..line }, &name);
        let soft = TextStyle { size: 12.0, color: faint(0x88), align: Align::Right, ..TextStyle::default() };
        p.text(&state_of(f), RectF { x: line.x + line.w * 0.5, w: line.w * 0.5 - 36.0, ..line }, &soft);
        let x = RectF { x: line.x + line.w - 28.0, w: 28.0, ..line };
        p.icon('\u{E711}', x, 10.0, faint(0xA8));
        hits.push((x, CalHit::Remove(i)));
        fy += FEED_H;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "pictures to look at"]
    fn look_calendars() {
        let ev = |start: i64| crate::calendar::ics::Event { title: String::new(), start, end: start, all_day: false };
        feeds::pretend(&["Work", "Todoist"], vec![(0, ev(0)), (0, ev(1)), (1, ev(2))]);
        crate::ui::painter::shot::take("settings-calendars", 640, height(2) as u32, |p| {
            let mut hits = Vec::new();
            let mut button = |p: &mut Painter, x: f32, y: f32, label: &str| {
                let b = RectF { x, y, w: 26.0 + label.len() as f32 * 6.9, h: 30.0 };
                p.round_rect(b, 15.0, faint(0x1C));
                p.text(label, b, &TextStyle { size: 12.0, weight: 600, color: faint(0xFF), align: Align::Center, ..TextStyle::default() });
                b
            };
            draw(p, RectF { x: 0.0, y: 0.0, w: 640.0, h: height(2) }, 0, &mut hits, &mut button);
        });
    }

    #[test]
    fn each_provider_opens_its_own_settings_over_https() {
        for p in &PROVIDERS {
            assert!(p.page.starts_with("https://"), "{}", p.name);
            assert!(p.steps.iter().all(|s| !s.is_empty()));
        }
        assert!(PROVIDERS[2].steps[1].contains("Calendar Subscription URL"));
    }

    #[test]
    fn what_a_link_came_to_is_said_plainly() {
        assert_eq!(words(&Check::Found { name: "Work".into(), events: 12 }), ("Found 12 events in Work \u{2713}".to_string(), Some(GOOD)));
        assert!(words(&Check::Found { name: "W".into(), events: 1 }).0.contains("1 event in"));
        assert_eq!(words(&Check::NotCalendar).1, Some(TROUBLE));
        assert_eq!(words(&Check::Idle).1, None);
        assert_eq!(height(0) + 2.0 * FEED_H, height(2));
    }
}
