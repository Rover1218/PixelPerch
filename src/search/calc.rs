//! Sums typed into Search ("12*7+3", "200*15%"), worked out (pure).

/// The answer to `text` when it is a sum; `None` for words, a bare number
/// or a sum without an answer (1/0).
pub fn eval(text: &str) -> Option<f64> {
    if is_date(text) {
        return None;
    }
    let mut s = Sum { chars: text.chars().map(|c| if c == '−' { '-' } else { c }).collect(), at: 0, depth: 0, worked: false };
    let v = s.expr()?;
    s.skip_spaces();
    (s.at == s.chars.len() && s.worked && v.is_finite()).then_some(v)
}

/// The answer to `text` as written in the result row, with a comma where
/// `text` has one. Also handles Switchblade-style natural answers:
/// - percentages (`20% off 150`, `15% of 200`)
/// - unit conversions (`72 F to C`, `10 km to mi`, `5 kg to lb`, `2 gb to mb`)
/// - timezone conversions (`3pm pst in est`, `14:00 utc in cet`)
/// - hex color conversions (`#ff5500` -> `rgb(...) · hsl(...)`)
pub fn answer(text: &str) -> Option<String> {
    if let Some(v) = eval(text) {
        let s = shown(v);
        return Some(if text.contains(',') { s.replace('.', ",") } else { s });
    }
    natural_answer(text)
}

fn natural_answer(text: &str) -> Option<String> {
    let t = text.trim();
    if t.is_empty() {
        return None;
    }
    color_convert(t)
        .or_else(|| percent_phrase(t))
        .or_else(|| unit_convert(t))
        .or_else(|| tz_convert(t))
}

fn color_convert(t: &str) -> Option<String> {
    let hex = t.strip_prefix('#')?;
    if !hex.chars().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    let (r, g, b) = match hex.len() {
        3 => {
            let d = |i: usize| u8::from_str_radix(&hex[i..i + 1], 16).ok().map(|v| v * 17);
            (d(0)?, d(1)?, d(2)?)
        }
        6 => {
            let b = |i: usize| u8::from_str_radix(&hex[i..i + 2], 16).ok();
            (b(0)?, b(2)?, b(4)?)
        }
        _ => return None,
    };
    let (rf, gf, bf) = (f64::from(r) / 255.0, f64::from(g) / 255.0, f64::from(b) / 255.0);
    let max = rf.max(gf).max(bf);
    let min = rf.min(gf).min(bf);
    let l = (max + min) / 2.0;
    let (h, s) = if (max - min).abs() < 1e-9 {
        (0.0, 0.0)
    } else {
        let d = max - min;
        let s = if l > 0.5 { d / (2.0 - max - min) } else { d / (max + min) };
        let h = if (max - rf).abs() < 1e-9 {
            ((gf - bf) / d + if gf < bf { 6.0 } else { 0.0 }) * 60.0
        } else if (max - gf).abs() < 1e-9 {
            ((bf - rf) / d + 2.0) * 60.0
        } else {
            ((rf - gf) / d + 4.0) * 60.0
        };
        (h, s)
    };
    Some(format!("rgb({r}, {g}, {b}) · hsl({}°, {}%, {}%)", h.round() as u32, (s * 100.0).round() as u32, (l * 100.0).round() as u32))
}

fn percent_phrase(t: &str) -> Option<String> {
    let low = t.to_ascii_lowercase();
    let parts: Vec<&str> = low.split_whitespace().collect();
    if parts.len() != 3 {
        return None;
    }
    let pct: f64 = parts[0].strip_suffix('%')?.parse().ok()?;
    let base: f64 = parts[2].parse().ok()?;
    let val = match parts[1] {
        "of" => base * (pct / 100.0),
        "off" => base * (1.0 - pct / 100.0),
        "on" | "plus" => base * (1.0 + pct / 100.0),
        _ => return None,
    };
    Some(shown(finite(val)?))
}

fn unit_convert(t: &str) -> Option<String> {
    let low = t.to_ascii_lowercase();
    let (left, right) = low.split_once(" to ").or_else(|| low.split_once(" in "))?;
    let to_unit = right.trim();
    if to_unit.is_empty() || to_unit.contains(char::is_whitespace) {
        return None;
    }
    let left = left.trim();
    let split_at = left.find(|c: char| !(c.is_ascii_digit() || matches!(c, '.' | '-' | '+')))?;
    let num: f64 = left[..split_at].trim().parse().ok()?;
    let from_unit = left[split_at..].trim();
    if from_unit.is_empty() {
        return None;
    }
    // Temperature
    let temp = match (from_unit, to_unit) {
        ("f" | "fahrenheit", "c" | "celsius") => Some(((num - 32.0) * 5.0 / 9.0, "°C")),
        ("c" | "celsius", "f" | "fahrenheit") => Some((num * 9.0 / 5.0 + 32.0, "°F")),
        ("c" | "celsius", "k" | "kelvin") => Some((num + 273.15, "K")),
        ("k" | "kelvin", "c" | "celsius") => Some((num - 273.15, "°C")),
        _ => None,
    };
    if let Some((v, sym)) = temp {
        return Some(format!("{} {sym}", shown((v * 100.0).round() / 100.0)));
    }
    // Linear dimensions: (group, factor_to_base, display_label)
    let linear = |u: &str| -> Option<(&'static str, f64, &'static str)> {
        match u {
            "mm" => Some(("len", 0.001, "mm")),
            "cm" => Some(("len", 0.01, "cm")),
            "m" | "meter" | "meters" => Some(("len", 1.0, "m")),
            "km" | "kilometer" | "kilometers" => Some(("len", 1000.0, "km")),
            "in" | "inch" | "inches" => Some(("len", 0.0254, "in")),
            "ft" | "foot" | "feet" => Some(("len", 0.3048, "ft")),
            "yd" | "yard" | "yards" => Some(("len", 0.9144, "yd")),
            "mi" | "mile" | "miles" => Some(("len", 1609.344, "mi")),
            "mg" => Some(("mass", 0.001, "mg")),
            "g" | "gram" | "grams" => Some(("mass", 1.0, "g")),
            "kg" | "kilogram" | "kilograms" => Some(("mass", 1000.0, "kg")),
            "oz" | "ounce" | "ounces" => Some(("mass", 28.349523125, "oz")),
            "lb" | "lbs" | "pound" | "pounds" => Some(("mass", 453.59237, "lb")),
            "b" | "byte" | "bytes" => Some(("data", 1.0, "B")),
            "kb" => Some(("data", 1024.0, "KB")),
            "mb" => Some(("data", 1024.0 * 1024.0, "MB")),
            "gb" => Some(("data", 1024.0 * 1024.0 * 1024.0, "GB")),
            "tb" => Some(("data", 1024.0 * 1024.0 * 1024.0 * 1024.0, "TB")),
            _ => None,
        }
    };
    let (g1, f1, _) = linear(from_unit)?;
    let (g2, f2, label) = linear(to_unit)?;
    if g1 != g2 {
        return None;
    }
    let out = finite(num * f1 / f2)?;
    Some(format!("{} {label}", shown((out * 10_000.0).round() / 10_000.0)))
}

fn tz_offset_min(tz: &str) -> Option<(i32, &'static str)> {
    match tz {
        "utc" | "gmt" => Some((0, "UTC")),
        "cet" => Some((60, "CET")),
        "cest" => Some((120, "CEST")),
        "est" => Some((-300, "EST")),
        "edt" => Some((-240, "EDT")),
        "cst" => Some((-360, "CST")),
        "cdt" => Some((-300, "CDT")),
        "mst" => Some((-420, "MST")),
        "mdt" => Some((-360, "MDT")),
        "pst" => Some((-480, "PST")),
        "pdt" => Some((-420, "PDT")),
        "ist" => Some((330, "IST")),
        "jst" => Some((540, "JST")),
        _ => None,
    }
}

fn tz_convert(t: &str) -> Option<String> {
    let low = t.to_ascii_lowercase();
    let (left, right) = low.split_once(" in ").or_else(|| low.split_once(" to "))?;
    let (to_off, to_label) = tz_offset_min(right.trim())?;
    let mut parts = left.split_whitespace();
    let time_s = parts.next()?;
    let from_tz = parts.next()?;
    if parts.next().is_some() {
        return None;
    }
    let (from_off, _) = tz_offset_min(from_tz)?;

    let (is_pm, is_am, core) = if let Some(c) = time_s.strip_suffix("pm") {
        (true, false, c)
    } else if let Some(c) = time_s.strip_suffix("am") {
        (false, true, c)
    } else {
        (false, false, time_s)
    };
    let (mut h, m): (i32, i32) = match core.split_once(':') {
        Some((hs, ms)) => (hs.parse().ok()?, ms.parse().ok()?),
        None => (core.parse().ok()?, 0),
    };
    if m < 0 || m >= 60 {
        return None;
    }
    if is_pm || is_am {
        if !(1..=12).contains(&h) {
            return None;
        }
        if is_pm && h != 12 {
            h += 12;
        } else if is_am && h == 12 {
            h = 0;
        }
    } else if !(0..=23).contains(&h) {
        return None;
    }
    let total = (h * 60 + m - from_off + to_off).rem_euclid(24 * 60);
    Some(format!("{:02}:{:02} {to_label}", total / 60, total % 60))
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

/// The answer as written in the result row: no needless zeros.
fn shown(v: f64) -> String {
    if v != 0.0 && v.abs() < 1e-10 {
        return format!("{v:e}");
    }
    // Scaling first can add a fractional part to an exact integer.
    let text = format!("{v:.10}");
    let text = text.trim_end_matches('0').trim_end_matches('.');
    if text == "-0" { "0".into() } else { text.into() }
}

/// The digits of a number, with a dot for a decimal comma ("1,5"). "1,000" is
/// a thousand to some and one to others, so it is no number here.
fn with_dot(digits: &str) -> Option<String> {
    let Some((whole, part)) = digits.split_once(',') else { return Some(digits.into()) };
    let thousands = part.len() == 3 && matches!(whole.len(), 1..=3) && !whole.starts_with('0');
    let decimal = !part.is_empty() && part.chars().all(|c| c.is_ascii_digit()) && !whole.contains('.');
    (decimal && !thousands).then(|| format!("{whole}.{part}"))
}

/// Reads a sum from left to right; each level binds tighter than the last.
struct Sum {
    chars: Vec<char>,
    at: usize,
    depth: u8,
    /// There was something to work out: a bare number is no sum.
    worked: bool,
}

fn finite(v: f64) -> Option<f64> {
    v.is_finite().then_some(v)
}

impl Sum {
    // Each nested expression uses the UI thread's stack.
    fn nested(&mut self, read: fn(&mut Self) -> Option<f64>) -> Option<f64> {
        if self.depth >= 32 {
            return None;
        }
        self.depth += 1;
        let result = read(self);
        self.depth -= 1;
        result
    }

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

    fn term(&mut self) -> Option<f64> {
        let mut v = self.unary()?;
        while let Some(op) = self.eat(&['*', 'x', 'X', '×', '/', '÷']) {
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
        Some(v)
    }

    /// A minus in front is taken after the power, as calculators do: -2^2 is -4.
    fn unary(&mut self) -> Option<f64> {
        if self.eat(&['-']).is_some() {
            return Some(-self.nested(Self::unary)?);
        }
        if self.eat(&['+']).is_some() {
            return self.nested(Self::unary);
        }
        self.power()
    }

    /// `^` groups to the right: 2^3^2 is 2^9, and 2^-1 is a half.
    fn power(&mut self) -> Option<f64> {
        let base = self.percent()?;
        if self.eat(&['^']).is_none() {
            return Some(base);
        }
        self.worked = true;
        finite(base.powf(self.nested(Self::unary)?))
    }

    fn percent(&mut self) -> Option<f64> {
        let v = self.atom()?;
        if self.eat(&['%']).is_some() {
            self.worked = true;
            return Some(v / 100.0);
        }
        Some(v)
    }

    fn atom(&mut self) -> Option<f64> {
        if self.eat(&['(']).is_some() {
            let v = self.nested(Self::expr)?;
            self.eat(&[')'])?;
            return Some(v);
        }
        self.skip_spaces();
        let start = self.at;
        while self.peek().is_some_and(|c| c.is_ascii_digit() || matches!(c, '.' | ',')) {
            self.at += 1;
        }
        let digits = with_dot(&self.chars[start..self.at].iter().collect::<String>())?;
        let power = self.at;
        if matches!(self.peek(), Some('e' | 'E')) {
            self.at += 1;
            if matches!(self.peek(), Some('+' | '-')) {
                self.at += 1;
            }
            while self.peek().is_some_and(|c| c.is_ascii_digit()) {
                self.at += 1;
            }
        }
        finite((digits + &self.chars[power..self.at].iter().collect::<String>()).parse().ok()?)
    }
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
    fn a_decimal_comma_works_and_the_answer_has_one_too() {
        for (sum, is) in [("1,5*2", "3"), ("2,5+0,25", "2,75"), ("10/4,0", "2,5"), ("0,125*2", "0,25"), ("1234,567+1", "1235,567"), ("1,5e3+0,5", "1500,5")] {
            assert_eq!(answer(sum).as_deref(), Some(is), "{sum}");
        }
        assert_eq!(answer("1.5*3").as_deref(), Some("4.5"));
    }

    #[test]
    fn an_answer_that_looks_like_thousands_keeps_its_comma_and_makes_no_wrong_sum() {
        assert_eq!(answer("0,617*2").as_deref(), Some("1,234"));
        assert_eq!(answer("1,234*2"), None);
    }

    #[test]
    fn a_comma_that_could_mean_something_else_makes_no_sum() {
        for text in ["1,000+1", "12,345*2", "1.234,5+1", "1,234.5+1", "1,2,3+1", "1,+2", "1, 5+2", "1,5", "3,5 inch"] {
            assert_eq!(eval(text), None, "{text:?}");
        }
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

    #[test]
    fn chained_sums_that_cannot_be_dates_are_worked_out() {
        assert_eq!(eval("100-20-5"), Some(75.0));
        assert_eq!(eval("100/10/2"), Some(5.0));
        assert_eq!(eval("50-40-10"), Some(0.0));
        assert_eq!(eval("8/2/2"), Some(2.0));
    }

    #[test]
    fn a_large_integer_keeps_its_digits_in_the_result_row() {
        assert_eq!(shown(eval("1000000000000+1").unwrap()), "1000000000001");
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

    #[test]
    fn switchblade_style_natural_conversions_work() {
        assert_eq!(answer("20% off 150").as_deref(), Some("120"));
        assert_eq!(answer("15% of 200").as_deref(), Some("30"));
        assert_eq!(answer("72 F to C").as_deref(), Some("22.22 °C"));
        assert_eq!(answer("100 C to F").as_deref(), Some("212 °F"));
        assert_eq!(answer("10 km to mi").as_deref(), Some("6.2137 mi"));
        assert_eq!(answer("2 gb to mb").as_deref(), Some("2048 MB"));
        assert_eq!(answer("3pm pst in est").as_deref(), Some("18:00 EST"));
        assert_eq!(answer("14:00 utc in cet").as_deref(), Some("15:00 CET"));
        assert_eq!(answer("#ff5500").as_deref(), Some("rgb(255, 85, 0) · hsl(20°, 100%, 50%)"));
    }

    #[test]
    fn differential_oracle_against_chrono_tz_matches_standard_timezones() {
        use chrono::{TimeZone, Timelike};
        use chrono_tz::Tz;
        // Use a winter date (Jan 15) where standard offsets (EST/PST/CET/UTC/IST/JST) match IANA zones exactly
        let cases: [(&str, Tz, Tz, u32, u32, &str); 5] = [
            ("3pm pst in est", chrono_tz::Etc::GMTPlus8, chrono_tz::Etc::GMTPlus5, 15, 0, "EST"),
            ("14:00 utc in cet", chrono_tz::UTC, chrono_tz::Etc::GMTMinus1, 14, 0, "CET"),
            ("11pm utc in jst", chrono_tz::UTC, chrono_tz::Asia::Tokyo, 23, 0, "JST"),
            ("12am est in utc", chrono_tz::Etc::GMTPlus5, chrono_tz::UTC, 0, 0, "UTC"),
            ("12pm utc in ist", chrono_tz::UTC, chrono_tz::Asia::Kolkata, 12, 0, "IST"),
        ];
        for (query, from_tz, to_tz, h, m, label) in cases {
            let src = from_tz.with_ymd_and_hms(2026, 1, 15, h, m, 0).unwrap();
            let dst = src.with_timezone(&to_tz);
            let oracle = format!("{:02}:{:02} {label}", dst.hour(), dst.minute());
            assert_eq!(answer(query).as_deref(), Some(oracle.as_str()), "mismatch for {query}");
        }
    }
}
