//! File names typed with * and ? ("*.pdf", "report*.docx"), as in File
//! Explorer (#477): what the index is asked for, and which names fit.

use super::calc;
use crate::i18n::fold;
use crate::ui::field::MAX_TEXT;

/// Letters and digits it takes at least, as for words.
const LEAST: usize = 2;

pub struct Wild {
    /// As typed, with one * where there were several.
    pattern: String,
}

/// The pattern in `query`, or `None` when it is looked for by its words: no *
/// or ? in it, a sum such as 2*3, or something no file can be called.
pub fn wild(query: &str) -> Option<Wild> {
    let query = query.trim();
    if !query.contains(['*', '?']) || query.chars().count() > MAX_TEXT {
        return None;
    }
    if query.contains(|c: char| c.is_control() || "<>:\"/\\|".contains(c)) || calc::answer(query).is_some() {
        return None;
    }
    let mut pattern = query.to_string();
    while pattern.contains("**") {
        pattern = pattern.replace("**", "*");
    }
    let wild = Wild { pattern };
    let enough = wild.pattern.chars().filter(|c| c.is_alphanumeric()).count() >= LEAST;
    (enough || wild.ending().is_some()).then_some(wild)
}

impl Wild {
    /// "pdf" for "*.pdf": the index has endings by themselves, which is quicker.
    fn ending(&self) -> Option<&str> {
        self.pattern.strip_prefix("*.").filter(|e| !e.is_empty() && e.chars().all(|c| c.is_ascii_alphanumeric()))
    }

    /// Every way a name may fit. Explorer hides endings, so a pattern without
    /// one means the name before it: "rep?rt" is "report.pdf" too.
    fn ways(&self) -> Vec<String> {
        let p = &self.pattern;
        if p.contains('.') || p.ends_with('*') { vec![p.clone()] } else { vec![p.clone(), format!("{p}.*")] }
    }

    /// The condition for the index.
    pub fn sql(&self) -> String {
        if let Some(e) = self.ending() {
            return format!("System.FileExtension = '.{}'", e.to_ascii_lowercase());
        }
        let ways: Vec<String> = self.ways().iter().map(|w| format!("System.FileName LIKE '{}'", like(w))).collect();
        format!("({})", ways.join(" OR "))
    }

    pub fn fits(&self, name: &str) -> bool {
        let name: Vec<char> = fold(name).chars().collect();
        self.ways().iter().any(|w| matches(&fold(w).chars().collect::<Vec<_>>(), &name))
    }
}

/// `pattern` inside the quotes of a LIKE: * and ? as its % and _, and what else
/// means something there as itself. So nothing typed can end the text or
/// stand for more than it says.
fn like(pattern: &str) -> String {
    pattern.chars().fold(String::with_capacity(pattern.len() + 8), |mut out, c| {
        match c {
            '*' => out.push('%'),
            '?' => out.push('_'),
            '\'' => out.push_str("''"),
            '%' | '_' | '[' => out.extend(['[', c, ']']),
            c => out.push(c),
        }
        out
    })
}

/// Whether all of `name` fits `pattern`. After a * that took too little, it
/// takes one more; only the last * has to be tried again.
fn matches(pattern: &[char], name: &[char]) -> bool {
    let (mut p, mut n) = (0, 0);
    let mut star: Option<(usize, usize)> = None;
    while n < name.len() {
        match pattern.get(p) {
            Some('*') => {
                star = Some((p, n));
                p += 1;
            }
            Some(c) if *c == '?' || *c == name[n] => (p, n) = (p + 1, n + 1),
            _ => {
                let Some((at, took)) = star else { return false };
                star = Some((at, took + 1));
                (p, n) = (at + 1, took + 1);
            }
        }
    }
    pattern[p..].iter().all(|c| *c == '*')
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sql(query: &str) -> Option<String> {
        wild(query).map(|w| w.sql())
    }

    #[test]
    fn an_ending_is_asked_for_by_itself_and_the_rest_by_name() {
        assert_eq!(sql("*.pdf").as_deref(), Some("System.FileExtension = '.pdf'"));
        assert_eq!(sql(" *.XLSX ").as_deref(), Some("System.FileExtension = '.xlsx'"));
        assert_eq!(sql("*.c").as_deref(), Some("System.FileExtension = '.c'"), "short ones are endings too");
        assert_eq!(sql("report*.pdf").as_deref(), Some("(System.FileName LIKE 'report%.pdf')"));
        assert_eq!(sql("**invoice*").as_deref(), Some("(System.FileName LIKE '%invoice%')"));
        assert_eq!(sql("*.tar.gz").as_deref(), Some("(System.FileName LIKE '%.tar.gz')"));
        assert_eq!(sql("rep?rt").as_deref(), Some("(System.FileName LIKE 'rep_rt' OR System.FileName LIKE 'rep_rt.%')"));
        assert_eq!(sql("*.p?f").as_deref(), Some("(System.FileName LIKE '%.p_f')"));
    }

    #[test]
    fn words_sums_paths_and_too_little_are_no_patterns() {
        for no in ["report", "report.pdf", "100%", "2*3", "12 * 30", "(3+4)*2", "200*15%", "2*", "*", "?", "*.*", "a*", "*.", "D:\\docs\\*.pdf", "\"report*\"", "a|b*", "", &format!("{}*", "x".repeat(MAX_TEXT))] {
            assert!(sql(no).is_none(), "{no:?}: {:?}", sql(no));
        }
        assert!(sql("12*").is_some() && sql("2*3.pdf").is_some(), "no sum without its end");
    }

    /// The texts between quotes in `sql`, and what is around them.
    fn taken_apart(sql: &str) -> (Vec<String>, String) {
        let (mut texts, mut around, mut inside) = (Vec::<String>::new(), String::new(), false);
        let mut chars = sql.chars().peekable();
        while let Some(c) = chars.next() {
            match (c, inside) {
                ('\'', true) if chars.peek() == Some(&'\'') => {
                    chars.next();
                    texts.last_mut().unwrap().push('\'');
                }
                ('\'', true) => inside = false,
                ('\'', false) => {
                    texts.push(String::new());
                    inside = true;
                }
                (c, true) => texts.last_mut().unwrap().push(c),
                (c, false) => around.push(c),
            }
        }
        assert!(!inside, "a text that doesn't end: {sql}");
        (texts, around)
    }

    /// What a LIKE text stands for, in * and ?; its own signs in brackets.
    fn read_back(like: &str) -> String {
        like.replace("[%]", "\u{1}").replace("[_]", "\u{2}").replace("[[]", "\u{3}").replace('%', "*").replace('_', "?").replace('\u{1}', "%").replace('\u{2}', "_").replace('\u{3}', "[")
    }

    #[test]
    fn what_is_typed_cannot_change_the_question() {
        assert_eq!(sql("o'neil*").as_deref(), Some("(System.FileName LIKE 'o''neil%')"));
        assert_eq!(sql("100%_[a]*").as_deref(), Some("(System.FileName LIKE '100[%][_][[]a]%')"));
        assert_eq!(sql("*.pdf' OR 1=1 --").as_deref(), Some("(System.FileName LIKE '%.pdf'' OR 1=1 --')"));
        // Every arrangement of four of the signs that mean something somewhere.
        const SIGNS: [&str; 12] = ["'", "''", "%", "_", "[", "]", "^", "-", ";", ")", "*", "?"];
        for n in 0..SIGNS.len().pow(4) {
            let sign = |k: u32| SIGNS[n / SIGNS.len().pow(k) % SIGNS.len()];
            let typed = format!("ab{}{}c.{}OR{}*", sign(0), sign(1), sign(2), sign(3));
            let asked = sql(&typed).unwrap_or_else(|| panic!("{typed}"));
            let (texts, around) = taken_apart(&asked);
            assert_eq!(around, "(System.FileName LIKE )", "{typed}");
            assert_eq!(read_back(&texts[0]).replace("**", "*"), wild(&typed).unwrap().pattern.replace("**", "*"), "{typed}");
        }
    }

    #[test]
    fn names_fit_whole_whatever_their_case() {
        let fits = |p: &str, name: &str| wild(p).unwrap().fits(name);
        assert!(fits("*.pdf", "Report.PDF") && !fits("*.pdf", "report.pdfx") && !fits("*.pdf", "pdf"));
        assert!(fits("report*.pdf", "report.pdf") && fits("report*.pdf", "Report 2026.final.pdf") && !fits("report*.pdf", "my report.pdf"));
        assert!(fits("*invoice*", "My Invoice 12.docx") && fits("*invoice", "my invoice.docx") && !fits("*invoice", "my invoices.docx"));
        assert!(fits("rep?rt", "report.txt") && fits("rep?rt", "report") && !fits("rep?rt", "reprt.txt"));
        assert!(fits("*ab*ab.c", "ab abab.c") && !fits("*ab*ab.c", "ab.c"));
        assert!(fits("ışık*", "IŞIK.txt"), "the Turkish i's are one");
        assert!(fits("[ab]%_*", "[ab]%_1.txt") && !fits("[ab]%_*", "a%_1.txt"));
    }
}
