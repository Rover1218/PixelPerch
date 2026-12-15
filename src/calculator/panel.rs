//! The Calculator tab: the sum and its answer, the keypad (with the
//! scientific block when it is on), and the last answers at the right.

use std::path::PathBuf;

use super::{BASIC, Cap, Kept, Key, SCIENTIFIC, back, equals, live, typed};
use crate::clipboard::panel::tick_ms;
use crate::clipboard::watch::{Payload, write};
use crate::config::{Rgba, data_dir};
use crate::events::AppEvent;
use crate::i18n::tr;
use crate::kept;
use crate::layout::RectF;
use crate::log;
use crate::panels::{Ctx, Panel, PanelId};
use crate::search::calc::{Angle, work_out};
use crate::ui::field::Field;
use crate::ui::hit::{Action, HitRegion};
use crate::ui::painter::{Align, Painter, TextStyle};

const GAP: f32 = 10.0;
const KEY_GAP: f32 = 4.0;
const DISPLAY_H: f32 = 50.0;
const ROWS: f32 = 5.0;
const HISTORY_MIN: f32 = 140.0;
const HISTORY_MAX: f32 = 210.0;
const CHIP_H: f32 = 26.0;
const LINE_H: f32 = 24.0;
/// "Copied" shows this long on the key.
const COPIED_MS: u64 = 1500;

const GLYPH_ON: char = '\u{E73A}';
const GLYPH_OFF: char = '\u{E739}';

#[derive(Clone, Debug, PartialEq)]
pub enum CalcAction {
    /// Type into the sum.
    Focus,
    Key(Key),
    /// A line of the history back into the sum.
    Recall(usize),
    Scientific,
}

#[derive(Default)]
pub struct CalcPanel {
    kept: Kept,
    /// Where it is kept, once read.
    file: Option<PathBuf>,
    /// The sum (`field.text`) and the keyboard.
    field: Field,
    /// "=" put the answer in place: a new number starts a new sum.
    fresh: bool,
    copied_at: Option<u64>,
}

fn faint(c: Rgba, a: u8) -> Rgba {
    Rgba(c.0, c.1, c.2, a)
}

/// What typing a key on the keyboard writes; `None` for what is no sum.
fn typed_char(c: char) -> Option<String> {
    match c {
        '*' => Some("×".into()),
        '/' => Some("÷".into()),
        '-' => Some("−".into()),
        c if c.is_control() => None,
        c => Some(c.to_string()),
    }
}

impl CalcPanel {
    pub fn new() -> Self {
        Self::default()
    }

    fn load(&mut self, file: PathBuf) {
        self.kept = kept::load::<Kept>(&file);
        self.file = Some(file);
    }

    fn save(&self) {
        let Some(file) = &self.file else { return };
        if let Err(e) = kept::save(file, &self.kept) {
            log::debug(&format!("keeping the calculator failed: {e}"));
        }
    }

    /// Writes `s` at the end; after "=", a number starts a new sum and an
    /// operator goes on from the answer.
    fn put(&mut self, s: &str) {
        let goes_on = s.starts_with(['+', '−', '×', '÷', '^', '%', '!', ')']);
        if self.fresh && !goes_on {
            self.field.text.clear();
        }
        // "-4" squared is 16, not -(4²).
        if self.fresh && s.starts_with(['^', '!']) && self.field.text.starts_with('-') {
            self.field.text = format!("({})", self.field.text);
        }
        self.fresh = false;
        self.field.text = typed(&self.field.text, s);
    }

    /// Every key but Copy, which needs the window.
    fn press(&mut self, key: Key) {
        match key {
            Key::Put(s) => self.put(s),
            Key::Back => {
                self.fresh = false;
                self.field.text = back(&self.field.text);
            }
            Key::Clear => {
                self.fresh = false;
                self.field.text.clear();
            }
            Key::Equals => {
                if let Some(answer) = equals(&mut self.kept, &self.field.text) {
                    self.field.text = answer;
                    self.fresh = true;
                    self.save();
                }
            }
            Key::Angle => {
                self.kept.angle = if self.kept.angle == Angle::Deg { Angle::Rad } else { Angle::Deg };
                self.save();
            }
            Key::Copy => {}
        }
    }

    fn copy(&mut self, ctx: &Ctx) {
        let Some(answer) = live(&self.field.text, self.kept.angle) else { return };
        match write(ctx.hwnd, Payload::Text(&answer)) {
            Ok(()) => self.copied_at = Some(tick_ms()),
            Err(e) => log::debug(&format!("copying the answer failed: {e}")),
        }
    }

    fn copied(&self) -> bool {
        self.copied_at.is_some_and(|t| tick_ms().saturating_sub(t) < COPIED_MS)
    }

    fn draw_display(&self, p: &mut Painter, r: RectF, hits: &mut Vec<HitRegion>) {
        let theme = p.theme.clone();
        p.round_rect(r, 14.0, faint(theme.text, if self.field.active() { 0x24 } else { 0x14 }));
        hits.push(HitRegion { rect: r, action: Action::Calc(CalcAction::Focus), drag: false });
        let inner = RectF { x: r.x + 14.0, y: r.y + 4.0, w: r.w - 28.0, h: r.h - 8.0 };
        let text = &self.field.text;
        if text.is_empty() && !self.field.active() {
            let st = TextStyle { size: 13.0, color: theme.subtext, ..TextStyle::default() };
            p.text(tr("Type or tap a sum"), inner, &st);
            return;
        }
        let top = RectF { h: 18.0, ..inner };
        let st = TextStyle { size: 13.0, color: theme.subtext, ..TextStyle::default() };
        let tw = p.text_width(text, &st).ceil() + 2.0;
        // A long sum shows its end, where the typing is.
        p.push_clip(top);
        p.text(text, RectF { x: top.x + top.w - tw, w: tw, ..top }, &st);
        p.pop_clip();
        if self.field.active() {
            let c = theme.text;
            p.round_rect(RectF { x: top.x + top.w + 2.0, y: top.y + 2.0, w: 1.5, h: 14.0 }, 0.75, c);
        }
        let worked = work_out(text, self.kept.angle).filter(|(_, w)| *w).map(|(v, _)| crate::search::calc::shown(v));
        if let Some(a) = worked {
            let big = TextStyle { size: 20.0, weight: 600, color: theme.text, align: Align::Right, ..TextStyle::default() };
            p.text(&format!("= {a}"), RectF { y: top.y + 18.0, h: inner.h - 18.0, ..inner }, &big);
        }
    }

    fn draw_key(&self, p: &mut Painter, r: RectF, c: &Cap, hits: &mut Vec<HitRegion>) {
        let theme = p.theme.clone();
        let (fill, color) = match c.key {
            Key::Equals => (faint(theme.accent, 0x55), theme.text),
            Key::Put(s) if s.starts_with(|ch: char| ch.is_ascii_digit() || ch == '.') => (faint(theme.text, 0x1C), theme.text),
            _ => (faint(theme.text, 0x10), theme.text),
        };
        p.round_rect(r, 8.0, fill);
        let label = match c.key {
            Key::Copy if self.copied() => tr("Copied"),
            Key::Copy => tr("Copy"),
            Key::Angle if self.kept.angle == Angle::Rad => "Rad",
            _ => c.label,
        };
        let st = TextStyle { size: if label.chars().count() > 3 { 12.0 } else { 14.0 }, weight: 600, color, align: Align::Center, ..TextStyle::default() };
        p.text(label, r, &st);
        hits.push(HitRegion { rect: r, action: Action::Calc(CalcAction::Key(c.key)), drag: false });
    }

    fn draw_pad(&self, p: &mut Painter, r: RectF, hits: &mut Vec<HitRegion>) {
        let sci = self.kept.scientific;
        let cols = if sci { 8.0 } else { 5.0 };
        // A wider gap between the scientific block and the rest.
        let split = if sci { GAP - KEY_GAP } else { 0.0 };
        let w = (r.w - KEY_GAP * (cols - 1.0) - split) / cols;
        let h = (r.h - KEY_GAP * (ROWS - 1.0)) / ROWS;
        let place = |c: &Cap, x0: f32| RectF { x: x0 + f32::from(c.col) * (w + KEY_GAP), y: r.y + f32::from(c.row) * (h + KEY_GAP), w: w * f32::from(c.span) + KEY_GAP * f32::from(c.span - 1), h };
        let basic_x = if sci { r.x + 3.0 * (w + KEY_GAP) + split } else { r.x };
        if sci {
            for c in &SCIENTIFIC {
                self.draw_key(p, place(c, r.x), c, hits);
            }
        }
        for c in &BASIC {
            self.draw_key(p, place(c, basic_x), c, hits);
        }
    }

    fn draw_history(&self, p: &mut Painter, r: RectF, hits: &mut Vec<HitRegion>) {
        let theme = p.theme.clone();
        let chip = RectF { h: CHIP_H, ..r };
        p.round_rect(chip, CHIP_H / 2.0, faint(theme.text, if self.kept.scientific { 0x24 } else { 0x12 }));
        let on = self.kept.scientific;
        p.icon(if on { GLYPH_ON } else { GLYPH_OFF }, RectF { x: chip.x + 8.0, w: 18.0, ..chip }, 12.0, if on { theme.accent } else { theme.subtext });
        p.text(tr("Scientific"), RectF { x: chip.x + 30.0, w: chip.w - 36.0, ..chip }, &TextStyle { size: 12.0, weight: 600, color: theme.text, ..TextStyle::default() });
        hits.push(HitRegion { rect: chip, action: Action::Calc(CalcAction::Scientific), drag: false });
        let list = RectF { y: r.y + CHIP_H + 8.0, h: r.h - CHIP_H - 8.0, ..r };
        let soft = TextStyle { size: 11.5, color: theme.subtext, ..TextStyle::default() };
        if self.kept.history.is_empty() {
            p.text(tr("The last ones show here"), RectF { h: LINE_H, ..list }, &soft);
            return;
        }
        let fits = ((list.h + 2.0) / LINE_H).floor() as usize;
        let bold = TextStyle { size: 12.5, weight: 600, color: theme.text, align: Align::Right, ..TextStyle::default() };
        for (i, line) in self.kept.history.iter().take(fits).enumerate() {
            let row = RectF { y: list.y + i as f32 * LINE_H, h: LINE_H, ..list };
            let aw = (p.text_width(&line.answer, &bold).ceil() + 4.0).min(row.w * 0.6);
            p.text(&line.sum, RectF { w: row.w - aw - 8.0, ..row }, &soft);
            p.text(&line.answer, RectF { x: row.x + row.w - aw, w: aw, ..row }, &bold);
            hits.push(HitRegion { rect: row, action: Action::Calc(CalcAction::Recall(i)), drag: false });
        }
    }
}

impl Panel for CalcPanel {
    fn id(&self) -> PanelId {
        PanelId::Calculator
    }

    fn on_open(&mut self, _ctx: &mut Ctx) {
        if self.file.is_none() {
            self.load(data_dir().join("calculator.json"));
        }
    }

    fn on_close(&mut self, _ctx: &mut Ctx) {
        self.field.release();
    }

    fn draw(&mut self, p: &mut Painter, area: RectF, hits: &mut Vec<HitRegion>) {
        let hist_w = (area.w * 0.28).clamp(HISTORY_MIN, HISTORY_MAX);
        let left = RectF { w: area.w - hist_w - GAP, ..area };
        self.draw_display(p, RectF { h: DISPLAY_H, ..left }, hits);
        self.draw_pad(p, RectF { y: left.y + DISPLAY_H + 8.0, h: left.h - DISPLAY_H - 8.0, ..left }, hits);
        self.draw_history(p, RectF { x: left.x + left.w + GAP, w: hist_w, ..area }, hits);
    }

    fn on_action(&mut self, a: &Action, ctx: &mut Ctx) -> bool {
        let Action::Calc(a) = a else { return false };
        match a {
            CalcAction::Focus => {}
            CalcAction::Key(Key::Copy) => self.copy(ctx),
            CalcAction::Key(k) => self.press(*k),
            CalcAction::Recall(i) => {
                if let Some(line) = self.kept.history.get(*i) {
                    self.field.text = line.sum.clone();
                    self.fresh = false;
                }
            }
            CalcAction::Scientific => {
                self.kept.scientific = !self.kept.scientific;
                self.save();
            }
        }
        // Keys and clicks leave the keyboard here, ready to type on.
        self.field.focus(ctx.hwnd);
        true
    }

    fn on_event(&mut self, _e: &AppEvent, _ctx: &mut Ctx) -> bool {
        false
    }

    /// Only while "Copied" shows.
    fn tick_ms(&self) -> Option<u32> {
        self.copied().then_some(250)
    }

    fn on_char(&mut self, c: char, _ctx: &mut Ctx) -> bool {
        if !self.field.active() {
            return false;
        }
        match c {
            '\r' | '=' => self.press(Key::Equals),
            '\u{8}' => self.press(Key::Back),
            '\u{1b}' if self.field.text.is_empty() => self.field.release(),
            '\u{1b}' => self.press(Key::Clear),
            c => {
                if let Some(s) = typed_char(c) {
                    self.put(&s);
                }
            }
        }
        true
    }

    fn holds_open(&self) -> bool {
        self.field.has_keyboard()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn keys(c: &mut CalcPanel, text: &str) {
        for ch in text.chars() {
            match ch {
                '=' => c.press(Key::Equals),
                ch => c.put(&typed_char(ch).unwrap()),
            }
        }
    }

    #[test]
    fn a_number_after_equals_starts_a_new_sum() {
        let mut c = CalcPanel::new();
        keys(&mut c, "6*7=");
        assert_eq!(c.field.text, "42");
        keys(&mut c, "5");
        assert_eq!(c.field.text, "5");
    }

    #[test]
    fn an_operator_after_equals_goes_on_from_the_answer() {
        let mut c = CalcPanel::new();
        keys(&mut c, "6*7=+1=");
        assert_eq!(c.field.text, "43");
        assert_eq!(c.kept.history.len(), 2);
        assert_eq!(c.kept.history[0].sum, "42+1");
    }

    #[test]
    fn a_negative_answer_is_squared_whole() {
        let mut c = CalcPanel::new();
        keys(&mut c, "2-6=");
        assert_eq!(c.field.text, "-4");
        c.press(Key::Put("^2"));
        c.press(Key::Equals);
        assert_eq!(c.field.text, "16");
        keys(&mut c, "0-3=!");
        assert_eq!(c.field.text, "(-3)!");
    }

    #[test]
    fn the_keyboard_signs_become_the_keys_signs() {
        let mut c = CalcPanel::new();
        keys(&mut c, "8/2-1*3");
        assert_eq!(c.field.text, "8÷2−1×3");
        c.press(Key::Equals);
        assert_eq!(c.field.text, "1");
    }

    #[test]
    fn the_angle_and_the_scientific_switch_are_kept() {
        let file = kept::test_file("calc-kept");
        let mut c = CalcPanel::new();
        c.load(file.clone());
        c.press(Key::Angle);
        keys(&mut c, "1+1=");
        drop(c);
        let mut c = CalcPanel::new();
        c.load(file.clone());
        assert_eq!((c.kept.angle, c.kept.history.len()), (Angle::Rad, 1));
        std::fs::remove_file(file).unwrap();
    }

    #[test]
    #[ignore = "a picture to look at"]
    fn picture_calculator() {
        let mut c = CalcPanel::new();
        c.kept.history = vec![
            super::super::Line { sum: "12×7+3".into(), answer: "87".into() },
            super::super::Line { sum: "2^10".into(), answer: "1024".into() },
            super::super::Line { sum: "sin(30)+cos(60)".into(), answer: "1".into() },
        ];
        c.field = Field::typed("200×15%+√(16)");
        crate::ui::painter::shot::tab_as("tab-calculator", PanelId::Calculator, |p, area, hits| c.draw(p, area, hits));
        c.kept.scientific = true;
        crate::ui::painter::shot::tab_as("tab-calculator-sci", PanelId::Calculator, |p, area, hits| c.draw(p, area, hits));
    }
}
