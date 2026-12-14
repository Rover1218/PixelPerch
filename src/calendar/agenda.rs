//! The Calendar tab's Agenda: the linked calendars' next seven days as a
//! list, all-day events first, the next timed one in the accent colour.

use super::{dates::Day, feeds, ics::Event, panel::CalAction, remind};
use crate::{
    experience::button,
    i18n::tr,
    layout::RectF,
    taskbar::clock::time_of,
    ui::{
        hit::{Action, HitRegion},
        painter::{Painter, TextStyle},
    },
};

const HEAD_H: f32 = 32.0;
const DAY_H: f32 = 28.0;
const EMPTY_H: f32 = 22.0;
const LINE_H: f32 = 18.0;
const TIME_W: f32 = 96.0;

/// Where the list starts, and how many rows the last drawing showed.
#[derive(Default)]
pub struct Week {
    first: usize,
    shown: usize,
    more: bool,
}

enum Row {
    Day(Day),
    Entry(Event),
    Empty,
}

fn rows(today: Day, events: impl Fn(Day) -> Vec<Event>) -> Vec<Row> {
    let mut list = Vec::new();
    for n in 0..7 {
        let d = Day::from_number(today.number() + n);
        let mut day = events(d);
        day.sort_by_key(|e| (!e.all_day, e.start));
        list.push(Row::Day(d));
        if day.is_empty() {
            list.push(Row::Empty);
        }
        list.extend(day.into_iter().map(Row::Entry));
    }
    list
}

impl Week {
    pub fn reset(&mut self) {
        self.first = 0;
    }

    /// A page on or back: as many rows as were shown.
    pub fn turn(&mut self, by: i32) {
        let step = self.shown.max(1);
        if by > 0 && self.more {
            self.first += step;
        }
        if by < 0 {
            self.first = self.first.saturating_sub(step);
        }
    }

    pub fn draw(&mut self, p: &mut Painter, r: RectF, hits: &mut Vec<HitRegion>) {
        let now = remind::now();
        let list = rows(Day::today(), |d| feeds::on(d).into_iter().map(|(_, e)| e).collect());
        let next = list
            .iter()
            .filter_map(|r| match r {
                Row::Entry(e) if !e.all_day && e.start >= now => Some(e.start),
                _ => None,
            })
            .min();
        self.first = self.first.min(list.len().saturating_sub(1));
        let theme = p.theme.clone();
        let text = TextStyle { size: 13.0, color: theme.text, ..Default::default() };

        p.text(tr("Next seven days"), RectF { w: r.w - 160.0, h: 26.0, ..r }, &TextStyle { size: 15.0, weight: 700, ..text });
        let month = RectF { x: r.x + r.w - 140.0, w: 68.0, h: 26.0, ..r };
        button(p, month, tr("Month"), Action::Cal(CalAction::Agenda(false)), hits);

        let bottom = r.y + r.h;
        let mut y = r.y + HEAD_H;
        self.shown = 0;
        self.more = false;
        for row in list.iter().skip(self.first) {
            let h = match row {
                Row::Day(_) => DAY_H,
                Row::Empty => EMPTY_H,
                Row::Entry(e) => {
                    let w = r.w - TIME_W - 4.0;
                    let lines = p.lines(preview(e), w, &text).map(|l| {
                        let mut m = Default::default();
                        let tall = unsafe { l.GetMetrics(&mut m) }.map_or(LINE_H, |_| m.height);
                        (l, tall)
                    });
                    let h = lines.as_ref().map_or(LINE_H, |(_, t)| t.min(2.0 * LINE_H + 2.0)) + 8.0;
                    if y + h > bottom {
                        self.more = true;
                        break;
                    }
                    let at = RectF { y, h, ..r };
                    let accent = !e.all_day && next == Some(e.start);
                    let when = if e.all_day { crate::i18n::tr("All day").to_string() } else { time_of(e.start.rem_euclid(1440) as u16) };
                    p.text(
                        &when,
                        RectF { y: y + 2.0, w: TIME_W - 6.0, h: LINE_H, ..r },
                        &TextStyle { color: if accent { theme.accent } else { theme.subtext }, ellipsis: true, ..text },
                    );
                    if let Some((layout, _)) = lines {
                        let title = RectF { x: r.x + TIME_W, y: y + 1.0, w, h: h - 6.0 };
                        p.push_clip(title);
                        p.draw_lines(&layout, title.x, title.y, if accent { theme.accent } else { theme.text });
                        p.pop_clip();
                    }
                    hits.push(HitRegion { rect: at, action: Action::Cal(CalAction::ShowEvent(e.clone())), drag: false });
                    y += h;
                    self.shown += 1;
                    continue;
                }
            };
            if y + h > bottom {
                self.more = true;
                break;
            }
            let at = RectF { y, h, ..r };
            match row {
                Row::Day(d) => {
                    let label = if *d == Day::today() { format!("{} · {}", crate::i18n::tr("Today"), d.text("dddd d MMM")) } else { d.text("dddd, d MMM") };
                    p.text(&label, RectF { y: y + 6.0, h: LINE_H + 2.0, ..at }, &TextStyle { weight: 700, color: theme.accent, ..text });
                }
                _ => {
                    p.text(tr("No events"), RectF { x: r.x + TIME_W, y: y + 1.0, w: r.w - TIME_W, h: LINE_H }, &TextStyle { color: theme.subtext, ..text });
                }
            }
            y += h;
            self.shown += 1;
        }
        for (i, by, label, on) in [(0, -1, "‹", self.first > 0), (1, 1, "›", self.more)] {
            if on {
                button(p, RectF { x: month.x + 74.0 + i as f32 * 34.0, w: 30.0, ..month }, label, Action::Cal(CalAction::AgendaPage(by)), hits);
            }
        }
    }
}

/// Long enough for two lines; the full title is in the event's details.
fn preview(e: &Event) -> &str {
    e.title.char_indices().nth(300).map_or(&*e.title, |(end, _)| &e.title[..end])
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn exactly_seven_days_including_empty_days() {
        let day = Day { year: 2026, month: 12, day: 29 };
        let list = rows(day, |_| vec![]);
        assert_eq!(list.len(), 14);
        assert!(matches!(&list[12], Row::Day(d) if *d == Day::from_number(day.number() + 6)));
    }

    #[test]
    fn pages_go_no_further_than_the_list() {
        let mut w = Week { first: 0, shown: 5, more: false };
        w.turn(1);
        assert_eq!(w.first, 0, "nothing more to show");
        w.more = true;
        w.turn(1);
        assert_eq!(w.first, 5);
        w.turn(-1);
        w.turn(-1);
        assert_eq!(w.first, 0);
    }
}
