//! What a service is asked for now and then, for the dock: when it is due, and
//! how long an answer counts.

use crate::widgets::timer::now_ms;

/// How soon it is asked again. Each failure doubles it, up to the last one:
/// where nothing can answer, it isn't asked all day long.
const AGAIN_MS: u64 = 5 * 60_000;
const LATEST_MS: u64 = 40 * 60_000;
/// Without a newer answer the last one goes after this long.
const OLD_MS: u64 = 60 * 60_000;

pub struct Asked<T> {
    /// On whose behalf, or `None` while it is off: another one starts anew.
    of: Option<u64>,
    asked: Option<u64>,
    /// Times in a row without an answer.
    failed: u32,
    /// The last answer, and when it came.
    last: Option<(T, u64)>,
}

impl<T> Default for Asked<T> {
    fn default() -> Self {
        Asked { of: None, asked: None, failed: 0, last: None }
    }
}

impl<T: PartialEq> Asked<T> {
    pub fn follow(&mut self, of: Option<u64>) {
        if of != self.of {
            *self = Asked { of, ..Asked::default() };
        }
    }

    /// Whether to ask now; it counts as asked then.
    pub fn ask_now(&mut self) -> bool {
        let now = now_ms();
        let due = self.is_due(now);
        if due {
            self.asked = Some(now);
        }
        due
    }

    fn is_due(&self, now: u64) -> bool {
        let wait = (AGAIN_MS << self.failed.min(8)).min(LATEST_MS);
        self.of.is_some() && self.asked.is_none_or(|t| now.saturating_sub(t) >= wait)
    }

    /// Takes an answer; true when the dock is to draw it.
    pub fn take(&mut self, answer: Option<T>) -> bool {
        self.take_at(answer, now_ms())
    }

    fn take_at(&mut self, answer: Option<T>, now: u64) -> bool {
        if self.of.is_none() {
            return false;
        }
        // After a failure the last one stays until it is too old.
        let Some(answer) = answer else {
            self.failed += 1;
            return false;
        };
        self.failed = 0;
        let is_new = self.at(now) != Some(&answer);
        self.last = Some((answer, now));
        is_new
    }

    fn at(&self, now: u64) -> Option<&T> {
        self.last.as_ref().filter(|(_, came)| now.saturating_sub(*came) < OLD_MS).map(|(l, _)| l)
    }

    /// `None` when it is off, or nothing is known.
    pub fn now(&self) -> Option<&T> {
        self.at(now_ms())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn failures_make_it_ask_ever_more_seldom() {
        let mut a = Asked::default();
        assert!(!a.is_due(0), "off");
        a.follow(Some(0));
        assert!(a.is_due(0));
        a.asked = Some(0);
        assert!(!a.is_due(AGAIN_MS - 1) && a.is_due(AGAIN_MS));
        a.take_at(None, 0);
        assert!(!a.is_due(2 * AGAIN_MS - 1) && a.is_due(2 * AGAIN_MS));
        for _ in 0..100 {
            a.take_at(None, 0);
        }
        assert!(!a.is_due(LATEST_MS - 1) && a.is_due(LATEST_MS));
        a.take_at(Some(1), 0);
        assert!(a.is_due(AGAIN_MS));
    }

    #[test]
    fn the_last_answer_stays_for_an_hour_and_goes_when_it_is_off() {
        let mut a = Asked::default();
        assert!(!a.take_at(Some(1), 0) && a.last.is_none(), "off");
        a.follow(Some(0));
        assert!(a.take_at(Some(1), 0) && !a.take_at(Some(1), 1), "drawn once");
        assert!(!a.take_at(None, 2) && a.at(OLD_MS) == Some(&1));
        assert_eq!(a.at(OLD_MS + 1), None);
        a.follow(None);
        assert_eq!(a.at(2), None);
    }

    #[test]
    fn another_key_is_asked_for_at_once_and_forgets_the_old_answer() {
        let mut a = Asked::default();
        a.follow(Some(1));
        a.asked = Some(0);
        a.take_at(Some(1), 0);
        a.follow(Some(1));
        assert!(a.at(1).is_some() && !a.is_due(1));
        a.follow(Some(2));
        assert!(a.at(1).is_none() && a.is_due(1));
    }
}
