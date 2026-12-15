//! Sums typed into Search or the Calculator tab ("12*7+3", "200*15%",
//! "sin30"), worked out (pure).

/// The answer to `text` when it is a sum; `None` for words, a bare number
/// or a sum without an answer (1/0). Angles in degrees.
pub fn eval(text: &str) -> Option<f64> {
    if is_date(text) {
        return None;
    }
    let (v, worked) = work_out(text, Angle::Deg)?;
    worked.then_some(v)
}

/// "2024-12-12", "12/12/2024": a file is looked for, not a sum.
fn is_date(text: &str) -> bool {
    let text = text.trim();
    ['-', '/', '.'].iter().any(|sep| {
        let parts: Vec<&str> = text.split(*sep).collect();
        let [a, b, c] = parts.as_slice() else { return false };
        if !parts.iter().all(|p| !p.is_empty() && p.chars().all(|c| c.is_ascii_digit())) {
            return false;
        }
        // Allow year first or last, and both day/month orders.
        let year = |p: &str| matches!(p.len(), 2 | 4);
        let day_month = |x: &str, y: &str| {
            if x.len() > 2 || y.len() > 2 {
                return false;
            }
            let x = x.parse::<u8>().unwrap_or(0);
            let y = y.parse::<u8>().unwrap_or(0);
            (1..=12).contains(&x.min(y)) && x.max(y) <= 31
        };
        (year(a) && day_month(b, c)) || (year(c) && day_month(a, b))
    })
}

/// How angles are read by sin, cos and tan, and given by their inverses.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub enum Angle {
    #[default]
    Deg,
    Rad,
}

/// The answer to anything that can be worked out, a lone number too (the
/// Calculator tab); `None` while it can't.
pub fn answer(text: &str, angle: Angle) -> Option<f64> {
    work_out(text, angle).map(|(v, _)| v)
}

/// The value, and whether there was anything to work out.
pub fn work_out(text: &str, angle: Angle) -> Option<(f64, bool)> {
    let mut s = Sum { chars: text.chars().map(|c| if c == '−' { '-' } else { c }).collect(), at: 0, worked: false, angle, depth: 0 };
    let v = s.expr()?;
    s.skip_spaces();
    (s.at == s.chars.len() && v.is_finite()).then_some((v, s.worked))
}

/// The answer as written in the result row: no needless zeros.
pub fn shown(v: f64) -> String {
    if v != 0.0 && v.abs() < 1e-10 {
        return format!("{v:e}");
    }
    // Scaling first can add a fractional part to an exact integer.
    let text = format!("{v:.10}");
    let text = text.trim_end_matches('0').trim_end_matches('.');
    if text == "-0" { "0".into() } else { text.into() }
}

/// Deeper than this, a sum has no answer: each nested part uses the UI
/// thread's stack.
const MOST_DEPTH: u32 = 32;
/// 170! is the largest that fits in a number.
const MOST_FACTORIAL: f64 = 170.0;

/// Reads a sum from left to right; each level binds tighter than the last.
struct Sum {
    chars: Vec<char>,
    at: usize,
    /// There was something to work out: a bare number is no sum.
    worked: bool,
    angle: Angle,
    depth: u32,
}

fn finite(v: f64) -> Option<f64> {
    v.is_finite().then_some(v)
}

impl Sum {
    fn skip_spaces(&mut self) {
        while self.chars.get(self.at).is_some_and(|c| c.is_whitespace()) {
            self.at += 1;
        }
    }

    /// The next sign, past spaces.
    fn next(&mut self) -> Option<char> {
        self.skip_spaces();
        self.peek()
    }

    fn peek(&self) -> Option<char> {
        self.chars.get(self.at).copied()
    }

    fn eat(&mut self, any: &[char]) -> Option<char> {
        let c = self.next().filter(|c| any.contains(c))?;
        self.at += 1;
        Some(c)
    }

    fn expr(&mut self) -> Option<f64> {
        let mut v = self.term()?;
        while let Some(op) = self.eat(&['+', '-']) {
            let r = self.term()?;
            v = finite(if op == '+' { v + r } else { v - r })?;
            self.worked = true;
        }
        Some(v)
    }

    /// Something that starts a value right after another: 2π, 2(3), 3sin30.
    fn side_by_side(&mut self) -> bool {
        self.next().is_some_and(|c| c == '(' || c == '√' || c == 'π' || (c.is_alphabetic() && !matches!(c, 'x' | 'X')))
    }

    fn term(&mut self) -> Option<f64> {
        let mut v = self.unary()?;
        loop {
            let op = match self.eat(&['*', 'x', 'X', '×', '/', '÷']) {
                Some(op) => op,
                None if self.side_by_side() => '*',
                None => return Some(v),
            };
            let r = self.unary()?;
            v = finite(if matches!(op, '/' | '÷') {
                if r == 0.0 {
                    return None;
                }
                v / r
            } else {
                v * r
            })?;
            self.worked = true;
        }
    }

    /// A minus in front is taken after the power, as calculators do: -2^2 is -4.
    fn unary(&mut self) -> Option<f64> {
        self.depth += 1;
        let v = if self.depth > MOST_DEPTH {
            None
        } else if self.eat(&['-']).is_some() {
            self.unary().map(|v| -v)
        } else if self.eat(&['+']).is_some() {
            self.unary()
        } else {
            self.power()
        };
        self.depth -= 1;
        v
    }

    /// `^` groups to the right: 2^3^2 is 2^9, and 2^-1 is a half.
    fn power(&mut self) -> Option<f64> {
        let base = self.postfix()?;
        if self.eat(&['^']).is_none() {
            return Some(base);
        }
        self.worked = true;
        finite(base.powf(self.unary()?))
    }

    /// `%` and `!` after a value.
    fn postfix(&mut self) -> Option<f64> {
        let mut v = self.atom()?;
        while let Some(op) = self.eat(&['%', '!']) {
            self.worked = true;
            v = if op == '%' { v / 100.0 } else { factorial(v)? };
        }
        Some(v)
    }

    fn atom(&mut self) -> Option<f64> {
        if self.eat(&['(']).is_some() {
            let v = self.expr()?;
            self.eat(&[')'])?;
            return Some(v);
        }
        if self.eat(&['π']).is_some() {
            return Some(std::f64::consts::PI);
        }
        if self.eat(&['√']).is_some() {
            self.worked = true;
            return finite(self.unary()?.sqrt());
        }
        self.skip_spaces();
        let start = self.at;
        if self.peek().is_some_and(char::is_alphabetic) {
            while self.peek().is_some_and(char::is_alphabetic) {
                self.at += 1;
            }
            let name = self.chars[start..self.at].iter().collect::<String>().to_lowercase();
            return self.named(&name);
        }
        while self.peek().is_some_and(|c| c.is_ascii_digit() || c == '.') {
            self.at += 1;
        }
        // "2.5e-3": an exponent belongs to its number, before `e` the constant.
        if matches!(self.peek(), Some('e' | 'E')) {
            self.at += 1;
            if matches!(self.peek(), Some('+' | '-')) {
                self.at += 1;
            }
            while self.peek().is_some_and(|c| c.is_ascii_digit()) {
                self.at += 1;
            }
        }
        finite(self.chars[start..self.at].iter().collect::<String>().parse().ok()?)
    }

    /// A constant, or a function of what follows it ("sin30", "sin(30)").
    fn named(&mut self, name: &str) -> Option<f64> {
        match name {
            "pi" => return Some(std::f64::consts::PI),
            "e" => return Some(std::f64::consts::E),
            _ => {}
        }
        if !matches!(name, "sin" | "cos" | "tan" | "asin" | "acos" | "atan" | "sqrt" | "log" | "ln") {
            return None;
        }
        let x = self.argument()?;
        self.worked = true;
        let to_rad = |x: f64| if self.angle == Angle::Deg { x.to_radians() } else { x };
        let from_rad = |x: f64| if self.angle == Angle::Deg { x.to_degrees() } else { x };
        let v = match name {
            "sin" => to_rad(x).sin(),
            "cos" => to_rad(x).cos(),
            // tan 90° has no answer, though the sum in radians comes out huge.
            "tan" if self.angle == Angle::Deg && (x - 90.0).rem_euclid(180.0) == 0.0 => return None,
            "tan" => to_rad(x).tan(),
            "asin" => from_rad(x.asin()),
            "acos" => from_rad(x.acos()),
            "atan" => from_rad(x.atan()),
            "sqrt" => x.sqrt(),
            "log" => x.log10(),
            _ => x.ln(),
        };
        v.is_finite().then_some(v)
    }
}

impl Sum {
    /// What a function works on: its brackets alone when it has them
    /// ("sin(30)^2" squares the sine), else the value after it with any
    /// constant right behind ("sin2π" is the sine of 2π).
    fn argument(&mut self) -> Option<f64> {
        if self.next() == Some('(') {
            return self.atom();
        }
        let mut x = self.unary()?;
        while let Some(c) = self.constant_ahead() {
            x *= c;
        }
        Some(x)
    }

    /// Takes π, "pi" or "e" when it is next, as a whole word.
    fn constant_ahead(&mut self) -> Option<f64> {
        if self.eat(&['π']).is_some() {
            return Some(std::f64::consts::PI);
        }
        let start = self.at;
        let end = (start..self.chars.len()).find(|&i| !self.chars[i].is_alphabetic()).unwrap_or(self.chars.len());
        let word: String = self.chars[start..end].iter().collect::<String>().to_lowercase();
        let v = match word.as_str() {
            "pi" => std::f64::consts::PI,
            "e" => std::f64::consts::E,
            _ => return None,
        };
        self.at = end;
        Some(v)
    }
}

/// n! for whole numbers 0..=170; nothing else has one here.
fn factorial(v: f64) -> Option<f64> {
    if v < 0.0 || v.fract() != 0.0 || v > MOST_FACTORIAL {
        return None;
    }
    Some((1..=v as u32).fold(1.0, |acc, n| acc * f64::from(n)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sums_follow_the_usual_order() {
        assert_eq!(eval("12*7+3"), Some(87.0));
        assert_eq!(eval("(2+3)^2"), Some(25.0));
        assert_eq!(eval("2^3^2"), Some(512.0));
        assert_eq!(eval("-4+10/4"), Some(-1.5));
        assert_eq!(eval(" 1 + 2 * 3 "), Some(7.0));
    }

    #[test]
    fn x_and_the_signs_on_keys_work_too() {
        assert_eq!(eval("6x7"), Some(42.0));
        assert_eq!(eval("6×7"), Some(42.0));
        assert_eq!(eval("42÷6"), Some(7.0));
        assert_eq!(eval("1.5*2"), Some(3.0));
        assert_eq!(eval("15%"), Some(0.15));
        assert_eq!(eval("200*15%"), Some(30.0));
    }

    #[test]
    fn words_and_bare_numbers_are_not_sums() {
        for text in ["42", "-3", "2024 report", "notes", "", "x", "1/0", "(1+2", "1+", "2..5+1", "0^-1"] {
            assert_eq!(eval(text), None, "{text:?}");
        }
    }

    #[test]
    fn a_minus_in_front_is_taken_after_the_power() {
        assert_eq!(eval("-2^2"), Some(-4.0));
        assert_eq!(eval("2^-1"), Some(0.5));
        assert_eq!(eval("(-2)^2"), Some(4.0));
    }

    #[test]
    fn spaces_inside_a_number_make_it_no_sum() {
        assert_eq!(eval("1 2+3"), None);
        assert_eq!(eval(" 12 + 3 "), Some(15.0));
    }

    #[test]
    fn dates_are_looked_for_not_worked_out() {
        for text in ["2024-12-12", "12/12/2024", "2024.12.12", "12-12-24", "31/1/2024", "1/31/2024", "2024-1-31"] {
            assert_eq!(eval(text), None, "{text:?}");
        }
        assert_eq!(eval("10/12"), Some(10.0 / 12.0));
        assert_eq!(eval("2024-12"), Some(2012.0));
    }

    fn near(a: Option<f64>, b: f64) -> bool {
        a.is_some_and(|a| (a - b).abs() < 1e-9)
    }

    #[test]
    fn functions_work_in_degrees_or_radians() {
        assert!(near(answer("sin(30)", Angle::Deg), 0.5));
        assert!(near(answer("sin30", Angle::Deg), 0.5));
        assert!(near(answer("cos(60)+tan(45)", Angle::Deg), 1.5));
        assert!(near(answer("sin(π/2)", Angle::Rad), 1.0));
        assert!(near(answer("asin(1)", Angle::Deg), 90.0));
        assert!(near(answer("atan(1)", Angle::Rad), std::f64::consts::FRAC_PI_4));
        assert!(near(answer("√16+sqrt(9)", Angle::Deg), 7.0));
        assert!(near(answer("log(1000)", Angle::Deg), 3.0));
        assert!(near(answer("ln(e)", Angle::Deg), 1.0));
    }

    #[test]
    fn constants_factorials_and_side_by_side_products() {
        assert!(near(answer("2π", Angle::Deg), 2.0 * std::f64::consts::PI));
        assert!(near(answer("2(3+1)", Angle::Deg), 8.0));
        assert!(near(answer("3sin30", Angle::Deg), 1.5));
        assert_eq!(answer("5!", Angle::Deg), Some(120.0));
        assert_eq!(answer("3!^2", Angle::Deg), Some(36.0));
        assert_eq!(answer("-3!", Angle::Deg), Some(-6.0));
        for no in ["2.5!", "171!", "(-1)!", "sqrt(-1)", "log(0)", "asin(2)", "tan(90)"] {
            assert_eq!(answer(no, Angle::Deg), None, "{no:?}");
        }
    }

    #[test]
    fn a_functions_brackets_end_its_argument() {
        assert!(near(answer("sin(30)^2", Angle::Deg), 0.25));
        assert!(near(answer("cos(60)^2", Angle::Deg), 0.25));
        assert!(near(answer("ln(e)^2", Angle::Deg), 1.0));
        assert!(near(answer("log(1000)^2", Angle::Deg), 9.0));
        assert!(near(answer("sin(30)cos(60)", Angle::Deg), 0.25));
    }

    #[test]
    fn a_constant_right_after_a_functions_number_belongs_to_it() {
        assert!(near(answer("sin2π", Angle::Rad), 0.0));
        assert!(near(answer("cos 2pi", Angle::Rad), 1.0));
        assert!(near(answer("sin30 cos60", Angle::Deg), 0.25));
    }

    #[test]
    fn the_tab_answers_a_lone_number_but_search_does_not() {
        assert_eq!(answer("42", Angle::Deg), Some(42.0));
        assert!(near(answer("pi", Angle::Deg), std::f64::consts::PI));
        assert_eq!(eval("pi"), None);
        assert_eq!(eval("e"), None);
        assert!(near(eval("sin 30"), 0.5));
        assert_eq!(eval("sin"), None);
        assert_eq!(eval("simple"), None);
    }

    #[test]
    fn deep_nesting_has_no_answer_instead_of_a_crash() {
        let deep = format!("{}1{}", "(".repeat(5000), ")".repeat(5000));
        assert_eq!(answer(&deep, Angle::Deg), None);
        assert_eq!(answer(&"-".repeat(5000), Angle::Deg), None);
        assert_eq!(answer("((((1+1))))", Angle::Deg), Some(2.0));
    }

    #[test]
    fn chained_sums_that_cannot_be_dates_are_worked_out() {
        assert_eq!(eval("100-20-5"), Some(75.0));
        assert_eq!(eval("100/10/2"), Some(5.0));
        assert_eq!(eval("50-40-10"), Some(0.0));
        assert_eq!(eval("8/2/2"), Some(2.0));
    }

    #[test]
    fn answers_are_written_short() {
        assert_eq!(shown(87.0), "87");
        assert_eq!(shown(-1.5), "-1.5");
        assert_eq!(shown(1.0 / 3.0), "0.3333333333");
        assert_eq!(shown(1e20), "100000000000000000000");
        assert_eq!(shown(-0.0), "0");
    }

    #[test]
    fn a_large_integer_keeps_its_digits_in_the_result_row() {
        assert_eq!(shown(eval("1000000000000+1").unwrap()), "1000000000001");
    }

    #[test]
    fn a_power_cannot_turn_division_by_zero_into_an_answer() {
        for input in ["(1/0)^0", "1/(2÷0)", "1/(-0)", "(0/0)^0"] {
            assert_eq!(eval(input), None, "{input}");
        }
    }

    #[test]
    fn invalid_powers_and_overflow_do_not_disappear_in_later_steps() {
        for input in ["((-1)^0.5)^0", "1/(10^999)", "1/(10^200 * 10^200)", "1/(10^308 + 10^308)"] {
            assert_eq!(eval(input), None, "{input}");
        }
        assert_eq!(eval(&format!("1/{}", "9".repeat(400))), None);
    }

    #[test]
    fn deeply_nested_input_stops_but_long_flat_sums_still_work() {
        assert_eq!(eval(&format!("{}1+1{}", "(".repeat(500), ")".repeat(500))), None);
        assert_eq!(eval(&"1^".repeat(500)), None);
        assert_eq!(eval(&format!("{}1", "-".repeat(500))), None);
        assert_eq!(eval(&format!("{}1", "1+".repeat(500))), Some(501.0));
    }

    #[test]
    fn exponents_are_part_of_the_number_and_still_need_a_sum() {
        assert_eq!(eval("2.5e-3 * 1000"), Some(2.5));
        assert_eq!(eval("1E+3/4"), Some(250.0));
        for s in ["2e3", "3e + 2", "2e- + 1", "1e999+2", "2e3e4+1"] {
            assert_eq!(eval(s), None, "{s}");
        }
    }

    #[test]
    fn tiny_results_can_be_copied_back_into_a_sum() {
        assert_eq!(shown(1e-12), "1e-12");
        assert_eq!(shown(-1e-12), "-1e-12");
        assert_eq!(eval(&format!("{}*1e12", shown(1e-12))), Some(1.0));
        assert_eq!(shown(1e-10), "0.0000000001");
    }

    #[test]
    fn a_typeset_minus_works_as_a_sign_or_an_operator() {
        assert_eq!(eval("−2×3−4"), Some(-10.0));
        assert_eq!(eval("2^−3"), Some(0.125));
        assert_eq!(eval("1e−3*1000"), Some(1.0));
        assert_eq!(eval("a–b"), None);
    }

    #[test]
    fn positive_signs_work_in_sums_but_do_not_turn_phone_numbers_into_sums() {
        assert_eq!(eval("(+4)×(-3)"), Some(-12.0));
        assert_eq!(eval("2^+3"), Some(8.0));
        assert_eq!(eval("+12345"), None);
        assert_eq!(eval("2+"), None);
    }

    #[test]
    fn parentheses_disambiguate_calendar_dates_and_chained_division() {
        assert_eq!(eval("12/03/24"), None);
        assert_eq!(eval("(12/03)/24"), Some(4.0 / 24.0));
        assert_eq!(eval("-(50%)^2"), Some(-0.25));
        assert_eq!(eval("(-50%)^2"), Some(0.25));
        assert_eq!(eval("2^-2^2"), Some(0.0625));
    }
}
