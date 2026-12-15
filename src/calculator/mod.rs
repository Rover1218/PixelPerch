//! The Calculator tab: a keypad, a scientific block, and the last answers,
//! kept in `data\calculator.json`. The sums are worked out by
//! `search::calc`, the same as in Search.

pub mod panel;

use serde::{Deserialize, Serialize};

use crate::search::calc::{Angle, answer, shown, work_out};

/// Answers kept in the history.
pub const MOST: usize = 20;
/// The longest sum that can be typed.
pub const MOST_TEXT: usize = 120;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Line {
    pub sum: String,
    pub answer: String,
}

/// What the tab keeps between starts.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Kept {
    /// The newest first.
    pub history: Vec<Line>,
    pub scientific: bool,
    pub angle: Angle,
}

/// What a key does.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Key {
    /// Writes this at the end of the sum.
    Put(&'static str),
    Back,
    Clear,
    Equals,
    Copy,
    /// Degrees or radians.
    Angle,
}

/// A key on the pad: its label, what it does, and where (column, row, width).
#[derive(Clone, Copy, Debug)]
pub struct Cap {
    pub label: &'static str,
    pub key: Key,
    pub col: u8,
    pub row: u8,
    pub span: u8,
}

const fn cap(label: &'static str, key: Key, col: u8, row: u8, span: u8) -> Cap {
    Cap { label, key, col, row, span }
}

const fn put(label: &'static str, text: &'static str, col: u8, row: u8) -> Cap {
    cap(label, Key::Put(text), col, row, 1)
}

/// Five columns, five rows. "Copy" is drawn translated.
pub const BASIC: [Cap; 23] = [
    put("7", "7", 0, 0), put("8", "8", 1, 0), put("9", "9", 2, 0), put("÷", "÷", 3, 0), cap("C", Key::Clear, 4, 0, 1),
    put("4", "4", 0, 1), put("5", "5", 1, 1), put("6", "6", 2, 1), put("×", "×", 3, 1), cap("⌫", Key::Back, 4, 1, 1),
    put("1", "1", 0, 2), put("2", "2", 1, 2), put("3", "3", 2, 2), put("−", "−", 3, 2), put("(", "(", 4, 2),
    put("0", "0", 0, 3), put(".", ".", 1, 3), put("%", "%", 2, 3), put("+", "+", 3, 3), put(")", ")", 4, 3),
    put("^", "^", 0, 4), cap("Copy", Key::Copy, 1, 4, 2), cap("=", Key::Equals, 3, 4, 2),
];

/// Three columns, five rows, at the left of the basic keys.
pub const SCIENTIFIC: [Cap; 14] = [
    put("sin", "sin(", 0, 0), put("cos", "cos(", 1, 0), put("tan", "tan(", 2, 0),
    put("sin⁻¹", "asin(", 0, 1), put("cos⁻¹", "acos(", 1, 1), put("tan⁻¹", "atan(", 2, 1),
    put("√", "√(", 0, 2), put("x²", "^2", 1, 2), put("!", "!", 2, 2),
    put("log", "log(", 0, 3), put("ln", "ln(", 1, 3), put("π", "π", 2, 3),
    put("e", "e", 0, 4), cap("Deg", Key::Angle, 1, 4, 2),
];

/// `text` with `put` at its end, if it still fits.
pub fn typed(text: &str, put: &str) -> String {
    if text.chars().count() + put.chars().count() > MOST_TEXT {
        return text.into();
    }
    format!("{text}{put}")
}

/// `text` without its last sign; a function's name and bracket go together.
pub fn back(text: &str) -> String {
    let whole = SCIENTIFIC.iter().filter_map(|c| match c.key {
        Key::Put(p) if p.ends_with('(') => Some(p),
        _ => None,
    });
    // The longest first: "asin(" before "sin(".
    let mut names: Vec<&str> = whole.collect();
    names.sort_by_key(|n| std::cmp::Reverse(n.len()));
    if let Some(rest) = names.iter().find_map(|n| text.strip_suffix(n)) {
        return rest.into();
    }
    let mut out = text.to_string();
    out.pop();
    out
}

/// Enter or "=": the answer goes into the history and takes the sum's place.
/// `None` while the sum has no answer.
pub fn equals(kept: &mut Kept, text: &str) -> Option<String> {
    let (v, worked) = work_out(text, kept.angle)?;
    let answer = shown(v);
    let line = Line { sum: text.trim().into(), answer: answer.clone() };
    // A lone number, or the same sum again, is no new line.
    if worked && kept.history.first() != Some(&line) {
        kept.history.insert(0, line);
        kept.history.truncate(MOST);
    }
    Some(answer)
}

/// The answer to show under the sum while typing.
pub fn live(text: &str, angle: Angle) -> Option<String> {
    answer(text, angle).map(shown)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_write_at_the_end_up_to_the_most() {
        assert_eq!(typed("12", "+"), "12+");
        assert_eq!(typed("", "sin("), "sin(");
        let full = "1".repeat(MOST_TEXT);
        assert_eq!(typed(&full, "2"), full);
    }

    #[test]
    fn back_takes_a_whole_function_at_once() {
        assert_eq!(back("12+3"), "12+");
        assert_eq!(back("2×sin("), "2×");
        assert_eq!(back("asin("), "");
        assert_eq!(back("√("), "");
        assert_eq!(back("π"), "");
        assert_eq!(back(""), "");
    }

    #[test]
    fn equals_keeps_the_newest_first_and_no_more_than_the_most() {
        let mut k = Kept::default();
        assert_eq!(equals(&mut k, "6×7"), Some("42".into()));
        assert_eq!(equals(&mut k, "1+"), None);
        assert_eq!(equals(&mut k, "2^10"), Some("1024".into()));
        assert_eq!(k.history[0], Line { sum: "2^10".into(), answer: "1024".into() });
        // The same sum again is not a new line.
        equals(&mut k, "2^10");
        assert_eq!(k.history.len(), 2);
        for i in 0..MOST + 5 {
            equals(&mut k, &format!("{i}+1"));
        }
        assert_eq!(k.history.len(), MOST);
    }

    #[test]
    fn equals_follows_the_angle_and_a_lone_number_needs_no_line() {
        let mut k = Kept { angle: Angle::Rad, ..Kept::default() };
        assert_eq!(equals(&mut k, "cos(0)"), Some("1".into()));
        assert_eq!(equals(&mut k, "42"), Some("42".into()));
        assert_eq!(k.history.len(), 1);
    }

    #[test]
    fn every_key_has_its_own_place() {
        let mut seen = std::collections::HashSet::new();
        for c in BASIC {
            for dx in 0..c.span {
                assert!(c.col + dx < 5 && c.row < 5 && seen.insert((c.col + dx, c.row)), "{}", c.label);
            }
        }
        let mut seen = std::collections::HashSet::new();
        for c in SCIENTIFIC {
            for dx in 0..c.span {
                assert!(c.col + dx < 3 && c.row < 5 && seen.insert((c.col + dx, c.row)), "{}", c.label);
            }
        }
    }
}
