//! Settings' "Your calendars": following a calendar by its secret link, with
//! the steps to find that link at Google Calendar, Outlook and Todoist.

use crate::calendar::feeds::{self, Check, Feed};
use crate::config::Rgba;
use crate::i18n::{tr, trf};
use crate::layout::RectF;
use super::widgets::{self, Pointer, faint};
use crate::ui::field::Field;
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
            k!("Open Google Calendar's settings with the button below."),
            k!("On the left, under \u{201C}Settings for my calendars\u{201D}, pick a calendar."),
            k!("Copy \u{201C}Secret address in iCal format\u{201D}, then press Paste link."),
        ],
    },
    Provider {
        name: "Outlook",
        page: "https://outlook.live.com/calendar/0/options/calendar/SharedCalendars",
        steps: [
            k!("Open Outlook's shared calendar settings with the button below."),
            k!("Under \u{201C}Publish a calendar\u{201D}, pick a calendar and \u{201C}Can view all details\u{201D}, then Publish."),
            k!("Copy the ICS link, then press Paste link."),
        ],
    },
    Provider {
        name: "Todoist",
        page: "https://app.todoist.com/app/settings/integrations",
        steps: [
            k!("Open Todoist's integration settings with the button below."),
            k!("Find \u{201C}Calendar Subscription URL\u{201D} (or a project's \u{201C}Project calendar feed\u{201D})."),
            k!("Copy the link, then press Paste link."),
        ],
    },
];

const GOOD: Rgba = Rgba(0x5E, 0xD6, 0x7E, 0xFF);
const TROUBLE: Rgba = Rgba(0xFF, 0xC4, 0x4D, 0xFF);
const LINE_H: f32 = 20.0;
const INPUT_H: f32 = 30.0;
const ADD_W: f32 = 34.0;
const FEED_H: f32 = 30.0;
/// From the row's top to the provider choice.
const FIRST: f32 = 62.0;
/// The part above the list of calendars.
const ABOVE_LIST: f32 = 278.0;

/// What a press does here.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum CalHit {
    Provider(usize),
    Open(usize),
    Paste,
    InputFocus,
    AddInput,
    Remove(usize),
}

/// The row's height with `feeds` calendars followed.
pub fn height(feeds: usize) -> f32 {
    ABOVE_LIST + feeds as f32 * FEED_H + 12.0
}

/// What the last link(s) added came to, and in what colour.
pub fn words(c: &Check) -> (String, Option<Rgba>) {
    match c {
        Check::Idle => (tr("Only read: PixelPerch never changes your calendar.").into(), None),
        Check::Checking => (tr("Checking the link\u{2026}").into(), None),
        Check::CheckingMany { done, total } => (format!("{} ({done}/{total})", tr("Checking the link\u{2026}")), None),
        Check::Found { name, events } => (if *events == 1 { trf("Found 1 event in {} \u{2713}", &[name]) } else { trf("Found {} events in {} \u{2713}", &[events, name]) }, Some(GOOD)),
        Check::Batch { added, events, already, failed, limit_hit } => {
            if *added > 0 {
                let ev_txt = if *events == 1 { tr("1 event").into() } else { trf("{} events", &[events]) };
                let mut msg = format!("+{added} {} \u{00B7} {ev_txt} \u{2713}", tr("Calendar"));
                let mut notes = Vec::new();
                if *already > 0 {
                    notes.push(format!("{already} ="));
                }
                if *failed > 0 {
                    notes.push(format!("{failed} !"));
                }
                if *limit_hit {
                    notes.push(format!("max {}", feeds::MOST_FEEDS));
                }
                if !notes.is_empty() {
                    msg.push_str(&format!(" ({})", notes.join(", ")));
                }
                let col = if *failed > 0 || *limit_hit { Some(TROUBLE) } else { Some(GOOD) };
                (msg, col)
            } else if *limit_hit {
                (trf("Up to {} calendars can be followed.", &[&feeds::MOST_FEEDS]), Some(TROUBLE))
            } else if *failed > 0 {
                (tr("That link gives a web page, not a calendar: copy the secret (iCal) address.").into(), Some(TROUBLE))
            } else {
                (tr("That calendar is here already.").into(), None)
            }
        }
        Check::NotALink => (tr("That isn't a calendar link: copy the link first, then press Paste link.").into(), Some(TROUBLE)),
        Check::NotCalendar => (tr("That link gives a web page, not a calendar: copy the secret (iCal) address.").into(), Some(TROUBLE)),
        Check::NoAnswer => (tr("The link didn't answer: check the internet connection, or copy it again.").into(), Some(TROUBLE)),
        Check::Already => (tr("That calendar is here already.").into(), None),
        Check::TooMany => (trf("Up to {} calendars can be followed.", &[&feeds::MOST_FEEDS]), Some(TROUBLE)),
    }
}

/// How a followed calendar is doing.
fn state_of(f: &Feed) -> String {
    match f.count {
        Some(1) => tr("1 event").into(),
        Some(n) => trf("{} events", &[&n]),
        None => tr("Not read yet").into(),
    }
}

/// Draws the part below the row's label; `chosen` is the provider shown.
/// The status colours, darker on a light window so they can still be read.
fn on_window(c: Rgba) -> Rgba {
    if !super::widgets::is_light() {
        return c;
    }
    let dim = |v: u8| (u16::from(v) * 11 / 20) as u8;
    Rgba(dim(c.0), dim(c.1), dim(c.2), c.3)
}

pub fn draw(p: &mut Painter, ptr: &Pointer, r: RectF, chosen: usize, cal_input: &Field, hits: &mut Vec<(RectF, CalHit)>) {
    let x0 = r.x + widgets::INSET;
    let content_w = (r.w - 36.0).max(120.0);
    let y = r.y + FIRST;
    let names = PROVIDERS.map(|pr| pr.name);
    let segs = widgets::segments(p, ptr, x0, y + 14.0, &names, Some(chosen));
    hits.extend(segs.into_iter().enumerate().map(|(i, s)| (s, CalHit::Provider(i))));
    let pr = &PROVIDERS[chosen.min(PROVIDERS.len() - 1)];
    let step = TextStyle { size: 12.0, color: faint(0xD8), ..TextStyle::default() };
    for (k, s) in pr.steps.iter().enumerate() {
        p.text(&format!("{}.  {}", k + 1, tr(s)), RectF { x: x0, y: y + 40.0 + k as f32 * LINE_H, w: content_w, h: LINE_H }, &step);
    }
    let by = y + 40.0 + 3.0 * LINE_H + 8.0;
    let open = widgets::button(p, ptr, x0, by, &trf("Open {}", &[&pr.name]));
    hits.push((open, CalHit::Open(chosen)));
    let paste = widgets::button(p, ptr, open.x + open.w + 10.0, by, tr("Paste link"));
    hits.push((paste, CalHit::Paste));

    // Multi-link input field (SSOT Field) + compact "+" submit button.
    let iy = by + 38.0;
    let input_w = (content_w - ADD_W - 8.0).max(80.0);
    let field_r = RectF { x: x0, y: iy, w: input_w, h: INPUT_H };
    let hovered = ptr.at.is_some_and(|(px, py)| px >= field_r.x && px <= field_r.x + field_r.w && py >= field_r.y && py <= field_r.y + field_r.h);
    let active = cal_input.active();
    let fill = if active { faint(0x16) } else if hovered { faint(0x12) } else { faint(0x0B) };
    p.round_rect(field_r, 6.0, fill);
    if active {
        p.round_rect_stroke(field_r, 6.0, 1.5, p.theme.accent);
    } else {
        p.round_rect_stroke(field_r, 6.0, 1.0, if hovered { faint(0x2E) } else { faint(0x1C) });
    }
    let inner = RectF { x: field_r.x + 10.0, y: field_r.y, w: (field_r.w - 20.0).max(16.0), h: field_r.h };
    cal_input.draw(p, inner, "https://\u{2026} , https://\u{2026}", 12.0);
    hits.push((field_r, CalHit::InputFocus));

    let add_r = RectF { x: field_r.x + field_r.w + 8.0, y: iy, w: ADD_W, h: INPUT_H };
    let add_hov = ptr.at.is_some_and(|(px, py)| px >= add_r.x && px <= add_r.x + add_r.w && py >= add_r.y && py <= add_r.y + add_r.h);
    let add_fill = if add_hov { faint(0x1E) } else { faint(0x12) };
    p.round_rect(add_r, 6.0, add_fill);
    p.round_rect_stroke(add_r, 6.0, 1.0, if add_hov { p.theme.accent } else { faint(0x22) });
    let plus = TextStyle { size: 16.0, weight: 600, color: faint(0xFF), align: Align::Center, ..TextStyle::default() };
    p.text("+", add_r, &plus);
    hits.push((add_r, CalHit::AddInput));

    let (said, colour) = words(&feeds::check());
    let st = TextStyle { size: 12.0, weight: if colour.is_some() { 600 } else { 400 }, color: colour.map_or_else(|| faint(0x88), on_window), ellipsis: true, ..TextStyle::default() };
    p.text(&said, RectF { x: x0, y: iy + INPUT_H + 8.0, w: content_w, h: LINE_H }, &st);
    let mut fy = r.y + ABOVE_LIST;
    for (i, f) in feeds::feeds().iter().enumerate() {
        let line = RectF { x: x0, y: fy, w: content_w, h: FEED_H };
        p.circle(line.x + 5.0, line.y + FEED_H / 2.0, 4.0, f.colour);
        let name = TextStyle { size: 12.5, weight: 600, color: faint(0xFF), ellipsis: true, ..TextStyle::default() };
        p.text(&f.name, RectF { x: line.x + 18.0, w: line.w * 0.5, ..line }, &name);
        let soft = TextStyle { size: 12.0, color: faint(0x88), align: Align::Right, ..TextStyle::default() };
        p.text(&state_of(f), RectF { x: line.x + line.w * 0.5, w: line.w * 0.5 - 36.0, ..line }, &soft);
        let x = RectF { x: line.x + line.w - 28.0, w: 28.0, ..line };
        widgets::cross(p, ptr, x, 10.0);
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
        let ev = |start: i64| crate::calendar::ics::Event { title: "".into(), start, end: start, all_day: false };
        feeds::pretend(&["Work", "Todoist"], vec![(0, ev(0)), (0, ev(1)), (1, ev(2))]);
        let input = Field::with_room(16_384);
        crate::ui::painter::shot::take("settings-calendars", 640, height(2) as u32, |p| {
            let mut hits = Vec::new();
            draw(p, &Pointer::default(), RectF { x: 0.0, y: 0.0, w: 640.0, h: height(2) }, 0, &input, &mut hits);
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
