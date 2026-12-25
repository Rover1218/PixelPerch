//! A colour the user chooses: its box in a settings row, and the picker that
//! opens under it, with a field to type or paste a code like #FB2A57 into.

use super::widgets::{self, Look, Pointer, R_CONTROL, WHITE, faint, lit};
use crate::config::Rgba;
use crate::i18n::tr;
use crate::layout::RectF;
use crate::ui::field::Field;
use crate::ui::painter::{Painter, TextStyle};

/// The box with the colour and its code, and the × after it.
const BOX_W: f32 = 126.0;
const BOX_H: f32 = 32.0;
const CROSS_W: f32 = 28.0;
const CROSS_GAP: f32 = 4.0;
/// All of the row's control.
pub const CONTROL_W: f32 = BOX_W + CROSS_GAP + CROSS_W;
/// The picker: strong to pale across and bright to dark down, over the hues.
const PICK_W: f32 = 260.0;
const SHADES_H: f32 = 120.0;
const HUES_GAP: f32 = 12.0;
const HUES_H: f32 = 14.0;
/// How much taller the row is while its picker is open.
pub const PICKER_H: f32 = SHADES_H + HUES_GAP + HUES_H + 18.0;
/// "#" and six digits.
const CODE_LEN: usize = 7;
/// Where an unset colour's picker starts: a clear blue.
const FIRST: Hsv = Hsv { h: 210.0, s: 0.75, v: 1.0 };

/// Hue (0..360), saturation and brightness (0..=1), as the picker shows them.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Hsv {
    pub h: f32,
    pub s: f32,
    pub v: f32,
}

impl Hsv {
    pub fn of(c: Rgba) -> Hsv {
        let [r, g, b] = [c.0, c.1, c.2].map(|v| f32::from(v) / 255.0);
        let (most, least) = (r.max(g).max(b), r.min(g).min(b));
        let d = most - least;
        let h = if d == 0.0 {
            0.0
        } else if most == r {
            60.0 * ((g - b) / d).rem_euclid(6.0)
        } else if most == g {
            60.0 * ((b - r) / d + 2.0)
        } else {
            60.0 * ((r - g) / d + 4.0)
        };
        Hsv { h, s: if most == 0.0 { 0.0 } else { d / most }, v: most }
    }

    pub fn rgb(self) -> Rgba {
        let part = |n: f32| {
            let k = (n + self.h / 60.0).rem_euclid(6.0);
            let v = self.v - self.v * self.s * k.min(4.0 - k).clamp(0.0, 1.0);
            (v * 255.0).round() as u8
        };
        Rgba(part(5.0), part(3.0), part(1.0), 0xFF)
    }
}

/// As the settings file has it.
pub fn code(c: Rgba) -> String {
    format!("#{:02X}{:02X}{:02X}", c.0, c.1, c.2)
}

/// What was typed or pasted, once it is a whole code; the "#" may be missing.
pub fn from_code(text: &str) -> Option<Rgba> {
    let hex = text.trim().trim_start_matches('#');
    (hex.len() == 6).then(|| Rgba::parse(&format!("#{hex}"))).flatten()
}

/// What of a colour's row was pressed.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Part {
    Shades(RectF),
    Hues(RectF),
}

/// The picker that is open.
pub struct Picker {
    pub table: &'static str,
    pub key: &'static str,
    at: Hsv,
    pub code: Field,
    /// What the pointer holds while it drags.
    pub held: Option<Part>,
}

impl Picker {
    pub fn new(table: &'static str, key: &'static str, now: Option<Rgba>) -> Picker {
        let mut code_field = Field::with_room(CODE_LEN);
        if let Some(c) = now {
            code_field.text = code(c);
        }
        Picker { table, key, at: now.map_or(FIRST, Hsv::of), code: code_field, held: None }
    }

    pub fn is_for(&self, table: &str, key: &str) -> bool {
        self.table == table && self.key == key
    }

    /// The pointer is at (`x`, `y`) with a part held.
    pub fn drag(&mut self, x: f32, y: f32) {
        let share = |v: f32, from: f32, len: f32| ((v - from) / len).clamp(0.0, 1.0);
        match self.held {
            Some(Part::Shades(r)) => {
                self.at.s = share(x, r.x, r.w);
                self.at.v = 1.0 - share(y, r.y, r.h);
            }
            Some(Part::Hues(r)) => {
                // Not all the way round: that is the first red again.
                self.at.h = share(x, r.x, r.w) * 359.0;
                // White, grey and black have no hue to change.
                if self.at.s == 0.0 || self.at.v == 0.0 {
                    (self.at.s, self.at.v) = (FIRST.s, FIRST.v);
                }
            }
            None => return,
        }
        self.code.text = code(self.at.rgb());
    }

    pub fn colour(&self) -> Rgba {
        self.at.rgb()
    }

    /// The code after it was typed into or pasted over: its colour, once whole.
    pub fn read_code(&mut self) -> Option<Rgba> {
        let c = from_code(&self.code.text)?;
        self.at = Hsv::of(c);
        Some(c)
    }
}

/// The colour's box, ending at `right`, and the × that takes it off (only
/// while there is one). Returns where they are.
pub fn draw_box(p: &mut Painter, ptr: &Pointer, right: f32, cy: f32, now: Option<Rgba>, open: Option<&Picker>) -> (RectF, Option<RectF>) {
    let b = RectF { x: right - CONTROL_W, y: cy - BOX_H / 2.0, w: BOX_W, h: BOX_H };
    let look = ptr.look(b);
    p.round_rect(b, R_CONTROL, lit(0x0F, look));
    if open.is_some() {
        p.round_rect_stroke(b, R_CONTROL, 1.5, p.theme.accent);
    } else {
        p.round_rect_stroke(b, R_CONTROL, 1.0, faint(0x12));
    }
    let shown = match open {
        // While dragging, before it is saved.
        Some(o) if o.held.is_some() => Some(o.colour()),
        _ => now,
    };
    let dot = RectF { x: b.x + 9.0, y: cy - 8.0, w: 16.0, h: 16.0 };
    match shown {
        Some(c) => p.round_rect(dot, 3.0, c),
        None => p.round_rect(dot, 3.0, faint(0x18)),
    }
    p.round_rect_stroke(dot, 3.0, 1.0, faint(0x40));
    let words = RectF { x: dot.x + dot.w + 10.0, w: b.x + b.w - dot.x - dot.w - 18.0, ..b };
    match open {
        Some(o) => o.code.draw(p, words, "#", 13.0),
        None => {
            let st = TextStyle { size: 13.0, color: if look == Look::Pressed { faint(0xC8) } else { WHITE }, ..TextStyle::default() };
            p.text(&now.map_or_else(|| tr("Automatic").to_string(), code), words, &st);
        }
    }
    let off = now.map(|_| {
        let r = RectF { x: right - CROSS_W, y: cy - CROSS_W / 2.0, w: CROSS_W, h: CROSS_W };
        widgets::cross(p, ptr, r, 10.0);
        r
    });
    (b, off)
}

/// The open picker, with its top at `y`; returns the parts that can be held.
pub fn draw_picker(p: &mut Painter, right: f32, y: f32, o: &Picker) -> [(RectF, Part); 2] {
    let shades = RectF { x: right - PICK_W, y, w: PICK_W, h: SHADES_H };
    let pure = Hsv { s: 1.0, v: 1.0, ..o.at }.rgb();
    p.blend(shades, WHITE, pure, true);
    p.blend(shades, Rgba(0, 0, 0, 0), Rgba(0, 0, 0, 0xFF), false);
    p.round_rect_stroke(shades, 0.0, 1.0, faint(0x20));
    let hues = RectF { y: y + SHADES_H + HUES_GAP, h: HUES_H, ..shades };
    for i in 0..6 {
        let hue = |i: usize| Hsv { h: i as f32 * 60.0, s: 1.0, v: 1.0 }.rgb();
        let w = hues.w / 6.0;
        // A little under the next one, or the card shows between them.
        let under = if i < 5 { 1.0 } else { 0.0 };
        p.blend(RectF { x: hues.x + i as f32 * w, w: w + under, ..hues }, hue(i), hue(i + 1), true);
    }
    p.round_rect_stroke(hues, 0.0, 1.0, faint(0x20));
    let mut ring = |x: f32, y: f32, c: Rgba| {
        p.circle(x, y, 8.0, Rgba(0, 0, 0, 0x60));
        p.circle(x, y, 7.0, WHITE);
        p.circle(x, y, 5.0, c);
    };
    ring(shades.x + o.at.s * shades.w, shades.y + (1.0 - o.at.v) * shades.h, o.colour());
    ring(hues.x + o.at.h / 359.0 * hues.w, hues.y + hues.h / 2.0, pure);
    // A little more to hold than is drawn.
    let around = |r: RectF, by: f32| RectF { x: r.x - by, y: r.y - by, w: r.w + 2.0 * by, h: r.h + 2.0 * by };
    [(around(shades, 4.0), Part::Shades(shades)), (around(hues, 5.0), Part::Hues(hues))]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colours_go_to_the_picker_and_back() {
        for c in [Rgba(0xFB, 0x2A, 0x57, 0xFF), Rgba(0x34, 0x1D, 0xCA, 0xFF), Rgba(0, 0, 0, 0xFF), WHITE, Rgba(1, 2, 3, 0xFF), Rgba(0x80, 0xFF, 0x80, 0xFF)] {
            assert_eq!(Hsv::of(c).rgb(), c);
            assert_eq!(from_code(&code(c)), Some(c));
        }
        assert_eq!(Hsv { h: 120.0, s: 1.0, v: 1.0 }.rgb(), Rgba(0, 0xFF, 0, 0xFF));
        assert_eq!(Hsv { h: 360.0, s: 1.0, v: 1.0 }.rgb(), Rgba(0xFF, 0, 0, 0xFF));
    }

    #[test]
    fn only_a_whole_code_is_a_colour() {
        assert_eq!(from_code(" fb2a57 "), Some(Rgba(0xFB, 0x2A, 0x57, 0xFF)));
        for text in ["", "#", "#FB2A5", "#FB2A571", "#GG2A57", "ççç", "red"] {
            assert_eq!(from_code(text), None, "{text}");
        }
    }

    #[test]
    fn dragging_picks_a_shade_and_stops_at_the_edges() {
        let r = RectF { x: 100.0, y: 50.0, w: 200.0, h: 100.0 };
        let mut o = Picker::new("glass", "rim_color", Some(Rgba(0xFF, 0, 0, 0xFF)));
        o.held = Some(Part::Shades(r));
        o.drag(200.0, 50.0);
        assert_eq!((o.colour(), o.code.text.as_str()), (Rgba(0xFF, 0x80, 0x80, 0xFF), "#FF8080"));
        o.drag(900.0, 900.0);
        assert_eq!(o.colour(), Rgba(0, 0, 0, 0xFF));
    }

    #[test]
    fn the_hues_change_white_and_black_too() {
        let r = RectF { x: 0.0, y: 0.0, w: 359.0, h: 14.0 };
        for c in [WHITE, Rgba(0, 0, 0, 0xFF)] {
            let mut o = Picker::new("glass", "rim_color", Some(c));
            o.held = Some(Part::Hues(r));
            o.drag(120.0, 0.0);
            let got = o.colour();
            assert!(got.1 > got.0 && got.1 > got.2, "a green: {got:?}");
        }
    }
}
