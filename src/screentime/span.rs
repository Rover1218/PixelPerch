//! Which days the Screen time tab looks at: a chart of a week, a month or a
//! year, or one day in it. Only sums with dates, no drawing.

use std::ops::RangeInclusive;

use super::{DAYS, RECENT};
use crate::calendar::dates::{Day, Month, distance};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Scale {
    /// Seven days, not a calendar's week: on a Monday it would be empty.
    Week,
    Month,
    Year,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Span {
    pub scale: Scale,
    /// A day of the chart; a week's last one.
    at: i64,
    /// The one day looked at; none for all of them.
    pub day: Option<i64>,
}

fn first_of(year: i32, month: u8) -> i64 {
    Day { year, month, day: 1 }.number()
}

/// The days of a month.
pub fn month_days(m: Month) -> RangeInclusive<i64> {
    let next = if m.month == 12 { first_of(m.year + 1, 1) } else { first_of(m.year, m.month + 1) };
    m.first().number()..=next - 1
}

pub fn count(days: &RangeInclusive<i64>) -> i64 {
    (days.end() - days.start() + 1).max(0)
}

impl Span {
    pub fn today(today: i64) -> Span {
        Span { scale: Scale::Week, at: today, day: Some(today) }
    }

    pub fn is_today(&self, today: i64) -> bool {
        *self == Span::today(today)
    }

    pub fn month(&self) -> Month {
        Month::of(Day::from_number(self.at))
    }

    /// The days of the chart, those still to come too.
    pub fn chart(&self) -> RangeInclusive<i64> {
        match self.scale {
            Scale::Week => self.at - DAYS + 1..=self.at,
            Scale::Month => month_days(self.month()),
            Scale::Year => {
                let year = self.month().year;
                first_of(year, 1)..=first_of(year + 1, 1) - 1
            }
        }
    }

    /// The days whose apps are listed.
    pub fn days(&self, today: i64) -> RangeInclusive<i64> {
        match self.day {
            Some(d) => d..=d,
            None => *self.chart().start()..=today.min(*self.chart().end()),
        }
    }

    /// Another chart, around what is looked at now. The one that is there
    /// already lets go of its day, and then comes back to the present.
    pub fn scaled(self, scale: Scale, today: i64) -> Span {
        let at = match () {
            _ if scale != self.scale => *self.days(today).end(),
            _ if self.day.is_some() => self.at,
            _ => today,
        };
        Span { scale, at, day: None }
    }

    /// One day of the chart; a second click on it gives all of them again.
    pub fn picked(self, day: i64) -> Span {
        Span { day: if self.day == Some(day) { None } else { Some(day) }, ..self }
    }

    pub fn of_month(m: Month) -> Span {
        Span { scale: Scale::Month, at: m.first().number(), day: None }
    }

    /// Forward or back by one: a day when one is looked at, else a chart.
    pub fn moved(self, by: i64, today: i64) -> Span {
        let Some(d) = self.day.map(|d| d + by) else {
            let at = match self.scale {
                Scale::Week => (self.at + by * DAYS).min(today),
                Scale::Month => self.month().moved(by as i32).first().number(),
                Scale::Year => first_of(self.month().year + by as i32, 1),
            };
            return Span { at, ..self };
        };
        let at = match self.scale {
            Scale::Week if self.chart().contains(&d) => self.at,
            Scale::Week => (self.at + by.signum() * DAYS).min(today),
            _ => d,
        };
        Span { at, day: Some(d), ..self }
    }

    /// Whether to go that way: back to `first`, the first day kept, and
    /// forward to today, from an empty month before it too.
    pub fn can_move(self, by: i64, first: Option<i64>, today: i64) -> bool {
        let to = self.moved(by, today);
        let days = to.days(today);
        to != self && *days.start() <= today && (by > 0 || first.is_some_and(|f| *days.end() >= f))
    }

    /// The same view after midnight, if it was of the present.
    pub fn passed(self, before: i64, today: i64) -> Span {
        match () {
            _ if before == today => self,
            _ if self.is_today(before) => Span::today(today),
            _ if self.scale == Scale::Week && self.at == before && self.day.is_none() => Span { at: today, ..self },
            _ => self,
        }
    }

    /// What is compared, and the days before it that it is compared with: as
    /// many, unless both are whole months or years. Today isn't over, so it
    /// is left out.
    pub fn compared(&self, today: i64) -> Option<(RangeInclusive<i64>, RangeInclusive<i64>)> {
        if self.day.is_some() {
            return None;
        }
        let chart = self.chart();
        let these = *chart.start()..=(today - 1).min(*chart.end());
        if these.is_empty() {
            return None;
        }
        let before = match self.scale {
            Scale::Week => return Some((these.clone(), these.start() - DAYS..=these.end() - DAYS)),
            _ => self.moved(-1, today).chart(),
        };
        if these == chart {
            return Some((these, before));
        }
        let end = (before.start() + count(&these) - 1).min(*before.end());
        Some((these, *before.start()..=end))
    }

    /// Whether it takes more than the last days.
    pub fn needs_older(&self, today: i64) -> bool {
        let from = self.compared(today).map_or(*self.chart().start(), |(_, before)| *before.start());
        from <= today - RECENT
    }

    /// What is looked at, in words.
    pub fn text(&self, today: i64) -> String {
        let chart = self.chart();
        let as_day = Day::from_number;
        match (self.day, self.scale) {
            (Some(d), _) if d == today => as_day(d).text("dddd d MMMM"),
            (Some(d), _) if (today - DAYS + 1..today).contains(&d) => format!("{}, {}", as_day(d).text("dddd"), distance(as_day(d), as_day(today)).to_lowercase()),
            (Some(d), _) => as_day(d).text("ddd d MMM yyyy"),
            (None, Scale::Week) => {
                let (from, to) = (as_day(*chart.start()), as_day(*chart.end()));
                let picture = if to.year == as_day(today).year { "d MMM" } else { "d MMM yyyy" };
                format!("{} – {}", from.text("d MMM"), to.text(picture))
            }
            (None, Scale::Month) => self.month().first().text("MMMM yyyy"),
            (None, Scale::Year) => self.month().first().text("yyyy"),
        }
    }
}

/// How much more (or less, below zero) in percent, a day on average. None
/// when there is nothing to compare with.
pub fn change(these: (u64, i64), before: (u64, i64)) -> Option<i64> {
    let a_day = |(ms, days): (u64, i64)| ms as f64 / days.max(1) as f64;
    let (now, then) = (a_day(these), a_day(before));
    let percent = ((now / then - 1.0) * 100.0).round();
    // Next to nothing before: thousands of percent say nothing.
    (then > 0.0 && percent < 1000.0).then_some(percent as i64)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn n(year: i32, month: u8, day: u8) -> i64 {
        Day { year, month, day }.number()
    }

    fn whole(scale: Scale, at: i64) -> Span {
        Span { scale, at, day: None }
    }

    #[test]
    fn a_chart_is_seven_days_a_month_or_a_year() {
        let today = n(2026, 12, 26);
        assert_eq!(Span::today(today).days(today), today..=today);
        assert_eq!(whole(Scale::Week, today).days(today), today - 6..=today);
        let month = whole(Scale::Month, today);
        assert_eq!((month.chart(), month.days(today)), (n(2026, 12, 1)..=n(2026, 12, 31), n(2026, 12, 1)..=today));
        let year = whole(Scale::Year, today);
        assert_eq!((year.chart(), year.days(today)), (n(2026, 1, 1)..=n(2026, 12, 31), n(2026, 1, 1)..=today));
        assert_eq!(month_days(Month { year: 2028, month: 2 }), n(2028, 2, 1)..=n(2028, 2, 29));
    }

    #[test]
    fn another_chart_stays_around_what_is_looked_at() {
        let today = n(2026, 12, 26);
        assert_eq!(Span::today(today).scaled(Scale::Month, today), whole(Scale::Month, today));
        let march = whole(Scale::Month, n(2026, 3, 1));
        assert_eq!(march.scaled(Scale::Week, today), whole(Scale::Week, n(2026, 3, 31)));
        assert_eq!(march.scaled(Scale::Year, today).chart(), n(2026, 1, 1)..=n(2026, 12, 31));
        // The same one again: first without its day, then the present.
        let day = march.picked(n(2026, 3, 9));
        assert_eq!(day.scaled(Scale::Month, today), march);
        assert_eq!(march.scaled(Scale::Month, today), whole(Scale::Month, today));
        assert_eq!(Span::today(today).scaled(Scale::Week, today), whole(Scale::Week, today));
    }

    #[test]
    fn a_second_click_on_a_day_lets_go_of_it() {
        let week = whole(Scale::Week, 100);
        assert_eq!(week.picked(97).day, Some(97));
        assert_eq!(week.picked(97).picked(97), week);
        assert_eq!(week.picked(97).picked(98).day, Some(98));
    }

    #[test]
    fn the_arrows_go_by_what_is_looked_at() {
        let today = n(2026, 12, 26);
        // Days, and the week goes along at its ends.
        let mut s = Span::today(today);
        for back in 1..=6 {
            s = s.moved(-1, today);
            assert_eq!((s.day, s.at), (Some(today - back), today));
        }
        s = s.moved(-1, today);
        assert_eq!((s.day, s.at), (Some(today - 7), today - 7));
        assert_eq!(s.moved(1, today).at, today);
        assert_eq!(whole(Scale::Week, today).moved(-1, today), whole(Scale::Week, today - 7));
        assert_eq!(whole(Scale::Month, today).moved(-1, today).days(today), n(2026, 11, 1)..=n(2026, 11, 30));
        assert_eq!(whole(Scale::Year, today).moved(-1, today).days(today), n(2025, 1, 1)..=n(2025, 12, 31));
        // From the first of a month into the one before.
        let first = Span { scale: Scale::Month, at: n(2026, 12, 1), day: Some(n(2026, 12, 1)) };
        assert_eq!(first.moved(-1, today).chart(), n(2026, 11, 1)..=n(2026, 11, 30));
    }

    #[test]
    fn the_arrows_end_where_the_days_do() {
        let today = n(2026, 12, 26);
        let first = Some(n(2026, 11, 30));
        for s in [Span::today(today), whole(Scale::Week, today), whole(Scale::Month, today)] {
            assert!(!s.can_move(1, first, today) && s.can_move(-1, first, today), "{s:?}");
            assert!(!s.can_move(-1, None, today));
        }
        assert!(!whole(Scale::Year, today).can_move(-1, first, today));
        let november = whole(Scale::Month, n(2026, 11, 1));
        assert!(november.can_move(1, first, today) && !november.can_move(-1, first, today));
        // Out of an empty month, picked in the year.
        let january = Span::of_month(Month { year: 2026, month: 1 });
        assert!(january.can_move(1, first, today) && !january.can_move(-1, first, today));
        // A week that doesn't end today still leads to the one that does.
        assert_eq!(whole(Scale::Week, today - 3).moved(1, today), whole(Scale::Week, today));
        assert!(whole(Scale::Week, today - 3).can_move(1, first, today));
    }

    #[test]
    fn a_week_of_another_year_names_it() {
        let today = n(2026, 12, 26);
        assert!(!whole(Scale::Week, today).text(today).contains("2026"));
        assert!(whole(Scale::Week, n(2025, 3, 31)).text(today).contains("2025"));
    }

    #[test]
    fn midnight_takes_the_present_along_and_leaves_the_past() {
        assert_eq!(Span::today(100).passed(100, 101), Span::today(101));
        assert_eq!(whole(Scale::Week, 100).passed(100, 101), whole(Scale::Week, 101));
        let past = Span::today(100).picked(98);
        assert_eq!(past.passed(100, 101), past);
        assert_eq!(whole(Scale::Week, 93).passed(100, 101), whole(Scale::Week, 93));
    }

    #[test]
    fn like_is_compared_with_like_and_today_left_out() {
        let today = n(2026, 12, 26);
        assert_eq!(Span::today(today).compared(today), None);
        assert_eq!(whole(Scale::Week, today).compared(today), Some((today - 6..=today - 1, today - 13..=today - 8)));
        assert_eq!(whole(Scale::Week, today - 7).compared(today), Some((today - 13..=today - 7, today - 20..=today - 14)));
        assert_eq!(whole(Scale::Month, today).compared(today), Some((n(2026, 12, 1)..=n(2026, 12, 25), n(2026, 11, 1)..=n(2026, 11, 25))));
        assert_eq!(whole(Scale::Month, n(2026, 3, 1)).compared(today), Some((n(2026, 3, 1)..=n(2026, 3, 31), n(2026, 2, 1)..=n(2026, 2, 28))));
        // More days than the month before has.
        let end = n(2026, 3, 31);
        assert_eq!(whole(Scale::Month, end).compared(end), Some((n(2026, 3, 1)..=n(2026, 3, 30), n(2026, 2, 1)..=n(2026, 2, 28))));
        assert_eq!(whole(Scale::Year, today).compared(today).map(|c| c.1), Some(n(2025, 1, 1)..=n(2025, 12, 25)));
        // On the first there is nothing yet.
        assert_eq!(whole(Scale::Month, n(2026, 12, 1)).compared(n(2026, 12, 1)), None);
    }

    #[test]
    fn the_present_week_reads_no_older_days() {
        let today = n(2026, 12, 26);
        assert!(!Span::today(today).needs_older(today) && !whole(Scale::Week, today).needs_older(today));
        assert!(whole(Scale::Week, today - 7).needs_older(today));
        assert!(whole(Scale::Month, today).needs_older(today) && whole(Scale::Year, today).needs_older(today));
        // Even early in a month: it is compared with the one before.
        assert!(whole(Scale::Month, n(2026, 12, 2)).needs_older(n(2026, 12, 2)));
    }

    #[test]
    fn changes_are_a_day_on_average() {
        assert_eq!(change((88, 10), (100, 10)), Some(-12));
        assert_eq!(change((31, 31), (28, 28)), Some(0));
        assert_eq!(change((0, 7), (10, 7)), Some(-100));
        assert_eq!((change((10, 7), (0, 7)), change((90_000, 7), (1, 7))), (None, None));
    }
}
