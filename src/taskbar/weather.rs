//! The weather on the dock (`[taskbar] weather`), for the place typed in the
//! Widgets tab. It is asked for every half hour while the dock has it, by the
//! same request as the tab's, and an answer for either serves both.

use crate::config::{TempUnit, WidgetsCfg};
use crate::events::EventSender;
use crate::i18n::{tr, trf};
use crate::widgets::sky::Sky;
use crate::widgets::timer::now_ms;
use crate::widgets::weather::{self, Report, Trouble, degrees};

pub type Answer = Result<Report, Trouble>;

/// How long an answer is good, and how soon a failed one is asked again. The
/// dock looks once a minute.
const FRESH_MS: u64 = 30 * 60_000;
const RETRY_MS: u64 = 2 * 60_000;
/// Without a newer answer the weather goes after this long: it isn't true
/// any more.
const OLD_MS: u64 = 3 * 60 * 60_000;

/// What the dock draws.
#[derive(Clone, Debug, PartialEq)]
pub struct Now {
    pub sky: Sky,
    pub is_day: bool,
    /// "15°"
    pub degrees: String,
    /// Today's high and low, "16° / 12°"; empty when not known.
    pub today: String,
}

#[derive(Default)]
pub struct Weather {
    /// Empty while it is off, or no place is typed.
    place: String,
    units: TempUnit,
    /// The last answer, and when it came.
    report: Option<(Report, u64)>,
    /// When it was last asked for, and whether that failed.
    asked: Option<u64>,
    failed: bool,
}

impl Weather {
    /// Follows the settings; another place makes the old answer worthless.
    pub fn follow(&mut self, w: &WidgetsCfg, on: bool) {
        self.units = w.units;
        let place = if on { w.place.trim() } else { "" };
        if self.place != place {
            *self = Weather { place: place.into(), units: w.units, ..Weather::default() };
        }
    }

    pub fn ask_if_due(&mut self, tx: &EventSender) {
        let now = now_ms();
        if self.is_due(now) {
            self.asked = Some(now);
            weather::fetch(self.place.clone(), tx.clone());
        }
    }

    fn is_due(&self, now: u64) -> bool {
        let keep = if self.failed { RETRY_MS } else { FRESH_MS };
        !self.place.is_empty() && self.asked.is_none_or(|t| now.saturating_sub(t) >= keep)
    }

    /// Takes the answer for `place`, whoever asked. True when the dock is to
    /// draw it.
    pub fn answered(&mut self, place: &str, answer: Answer) -> bool {
        self.take(place, answer, now_ms())
    }

    fn take(&mut self, place: &str, answer: Answer, now: u64) -> bool {
        if self.place.is_empty() || place != self.place {
            return false;
        }
        self.asked = Some(now);
        self.failed = answer.is_err();
        // After a failure the last one stays until it is too old.
        let Ok(r) = answer else { return false };
        self.report = Some((r, now));
        true
    }

    fn report_at(&self, now: u64) -> Option<&Report> {
        self.report.as_ref().filter(|(_, came)| now.saturating_sub(*came) < OLD_MS).map(|(r, _)| r)
    }

    pub fn now(&self) -> Option<Now> {
        self.report_at(now_ms()).map(|r| words(r, self.units))
    }

    /// "Istanbul: Partly cloudy, feels like 13°"
    pub fn tip(&self) -> String {
        let Some(r) = self.report_at(now_ms()) else { return String::new() };
        let f = weather::fahrenheit(self.units, &r.country);
        format!("{}: {}", r.place, trf("{}, feels like {}", &[&tr(r.words), &degrees(r.feels, f)]))
    }
}

fn words(r: &Report, units: TempUnit) -> Now {
    let f = weather::fahrenheit(units, &r.country);
    let today = r.days.first().map(|d| format!("{} / {}", degrees(d.high, f), degrees(d.low, f)));
    Now { sky: r.sky, is_day: r.is_day, degrees: degrees(r.now, f), today: today.unwrap_or_default() }
}

/// Made-up weather for pictures and tests.
#[cfg(test)]
pub fn sample() -> Now {
    Now { sky: Sky::Partly, is_day: true, degrees: "15°".into(), today: "16° / 12°".into() }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::calendar::dates::Day;
    use crate::widgets::weather::DayAhead;

    fn report() -> Report {
        let day = Day { year: 2026, month: 12, day: 24 };
        Report {
            place: "London".into(),
            country: "GB".into(),
            now: 15.2,
            feels: 13.0,
            sky: Sky::Partly,
            words: "Partly cloudy",
            is_day: true,
            days: vec![DayAhead { day, sky: Sky::Partly, high: 16.1, low: 11.8 }],
        }
    }

    fn on(place: &str) -> Weather {
        let mut w = Weather::default();
        w.follow(&WidgetsCfg { place: place.into(), ..WidgetsCfg::default() }, true);
        w
    }

    #[test]
    fn nothing_is_asked_while_it_is_off_or_no_place_is_typed() {
        assert!(!on("").is_due(0) && !on("  ").is_due(0));
        let mut w = on("London");
        assert!(w.is_due(0));
        w.follow(&WidgetsCfg { place: "London".into(), ..WidgetsCfg::default() }, false);
        assert!(!w.is_due(u64::MAX));
        // An answer the tab asked for isn't shown either.
        assert!(!w.take("London", Ok(report()), 0) && !w.take("", Ok(report()), 0));
    }

    #[test]
    fn it_is_asked_again_after_half_an_hour_or_sooner_after_a_failure() {
        let mut w = on("London");
        assert!(w.take("London", Ok(report()), 1000));
        assert!(!w.is_due(1000 + FRESH_MS - 1) && w.is_due(1000 + FRESH_MS));
        assert!(!w.take("London", Err(Trouble::Offline), 1000), "nothing new to draw");
        assert!(!w.is_due(1000 + RETRY_MS - 1) && w.is_due(1000 + RETRY_MS));
    }

    #[test]
    fn the_last_weather_stays_through_a_failure_but_not_for_ever() {
        let mut w = on("London");
        w.take("London", Ok(report()), 0);
        w.take("London", Err(Trouble::Offline), FRESH_MS);
        assert!(w.report_at(OLD_MS - 1).is_some());
        assert!(w.report_at(OLD_MS).is_none());
    }

    #[test]
    fn another_place_forgets_the_old_weather_and_another_unit_keeps_it() {
        let mut w = on("London");
        w.take("London", Ok(report()), 0);
        w.follow(&WidgetsCfg { place: "London".into(), units: TempUnit::Fahrenheit }, true);
        assert!(w.report_at(0).is_some());
        w.follow(&WidgetsCfg { place: "Paris".into(), ..WidgetsCfg::default() }, true);
        assert!(w.report_at(0).is_none() && w.is_due(0));
        assert!(!w.take("London", Ok(report()), 0), "a late answer for the place before");
    }

    #[test]
    fn it_says_the_degrees_and_todays_high_and_low() {
        assert_eq!(words(&report(), TempUnit::Auto), sample());
        let f = words(&report(), TempUnit::Fahrenheit);
        assert_eq!((f.degrees.as_str(), f.today.as_str()), ("59°", "61° / 53°"));
        assert_eq!(words(&Report { days: vec![], ..report() }, TempUnit::Auto).today, "");
    }
}
