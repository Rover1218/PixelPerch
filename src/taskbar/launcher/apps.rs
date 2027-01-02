//! "All apps": Windows' apps by name, under their first letters.

use std::cmp::Ordering;

use windows::Win32::Globalization::{COMPARE_STRING_FLAGS, CompareStringEx, FoldStringW, GetUserDefaultLocaleName, LINGUISTIC_IGNORECASE, MAP_COMPOSITE};
use windows::core::{PCWSTR, w};

use crate::i18n::fold;
use crate::search::AppItem;

/// Names that start with a digit or a sign stand under this, first.
pub const DIGITS: char = '#';
/// Chinese characters have no short alphabet: they share one heading, unless
/// they are read by pinyin (`reads_pinyin`).
const HAN: char = '文';
/// The first character of each letter as Windows sorts them by pinyin. Measured
/// (2 January 2027) against a dictionary: of the 6,763 common characters all but
/// 20 get the letter of one of their readings, and those 20 are only parts of
/// characters. One with several readings has Windows' (重庆 stands under Z).
const PINYIN: [(char, char); 23] = [
    ('A', '吖'), ('B', '八'), ('C', '攃'), ('D', '咑'), ('E', '妸'), ('F', '发'), ('G', '旮'), ('H', '哈'), ('J', '丌'), ('K', '咔'), ('L', '㕇'), ('M', '呒'),
    ('N', '拏'), ('O', '噢'), ('P', '帊'), ('Q', '七'), ('R', '冄'), ('S', '仨'), ('T', '他'), ('W', '屲'), ('X', '夕'), ('Y', '丫'), ('Z', '帀'),
];
/// From here on come those without a reading.
const NO_PINYIN: char = '䶶';
const SIMPLIFIED_CHINESE: PCWSTR = w!("zh-CN");
/// The consonants Korean syllables start with, in their order.
const JAMO: [char; 19] = ['ㄱ', 'ㄲ', 'ㄴ', 'ㄷ', 'ㄸ', 'ㄹ', 'ㅁ', 'ㅂ', 'ㅃ', 'ㅅ', 'ㅆ', 'ㅇ', 'ㅈ', 'ㅉ', 'ㅊ', 'ㅋ', 'ㅌ', 'ㅍ', 'ㅎ'];
const PER_JAMO: u32 = 21 * 28;

/// A Latin letter without its accents ("é" is "e").
fn plain(c: char) -> char {
    const LATIN_END: u32 = 0x0250;
    if c.is_ascii() || u32::from(c) >= LATIN_END {
        return c;
    }
    let (mut from, mut to) = ([0u16; 2], [0u16; 8]);
    // SAFETY: both buffers are as long as they say.
    let n = unsafe { FoldStringW(MAP_COMPOSITE, c.encode_utf16(&mut from), Some(&mut to)) };
    if n < 1 { c } else { char::from_u32(u32::from(to[0])).unwrap_or(c) }
}

/// Whether the person knows Chinese names by pinyin: Windows or PixelPerch is in
/// Simplified Chinese (#581). In Taiwan and Japan they are ordered otherwise.
fn reads_pinyin() -> bool {
    let mut name = [0u16; 85];
    // SAFETY: the buffer is as long as it says.
    let n = unsafe { GetUserDefaultLocaleName(&mut name) }.max(1) as usize;
    let name = String::from_utf16_lossy(&name[..n - 1]);
    crate::i18n::current() == crate::i18n::Lang::ZhCn || ["zh-CN", "zh-SG", "zh-Hans"].iter().any(|l| name.starts_with(l))
}

/// The Latin letter a Chinese character's pinyin begins with.
fn pinyin_initial(c: char) -> Option<char> {
    let (mut a, mut b) = ([0u8; 4], [0u8; 4]);
    let c: &str = c.encode_utf8(&mut a);
    if compare(c, NO_PINYIN.encode_utf8(&mut b), SIMPLIFIED_CHINESE) != Ordering::Less {
        return None;
    }
    let after = PINYIN.partition_point(|(_, first)| compare(first.encode_utf8(&mut [0; 4]), c, SIMPLIFIED_CHINESE) != Ordering::Greater);
    after.checked_sub(1).map(|i| PINYIN[i].0)
}

/// The heading `name` stands under; Chinese ones by `pinyin`, or all together.
fn letter_of(name: &str, pinyin: bool) -> char {
    let Some(first) = fold(name.trim()).chars().next().map(plain) else { return DIGITS };
    match u32::from(first) {
        n @ 0xAC00..=0xD7A3 => JAMO[((n - 0xAC00) / PER_JAMO) as usize],
        0x3400..=0x9FFF | 0xF900..=0xFAFF | 0x20000..=0x3FFFF => if pinyin { pinyin_initial(first).unwrap_or(HAN) } else { HAN },
        _ if first.is_alphabetic() => first.to_uppercase().next().unwrap_or(first),
        _ => DIGITS,
    }
}

/// As `language` sorts names, whatever their case; null is the user's.
fn compare(a: &str, b: &str, language: PCWSTR) -> Ordering {
    let wide = |s: &str| s.encode_utf16().collect::<Vec<u16>>();
    // SAFETY: plain comparison of two strings; `language` is null or a literal.
    let r = unsafe { CompareStringEx(language, COMPARE_STRING_FLAGS(LINGUISTIC_IGNORECASE.0), &wide(a), &wide(b), None, None, None) }.0;
    match r {
        1 => Ordering::Less,
        2 => Ordering::Equal,
        3 => Ordering::Greater,
        // Windows couldn't: by their characters then.
        _ => a.cmp(b),
    }
}

/// The heading of the apps that came lately, before all others.
pub const NEW: char = '★';

/// One heading and the apps below it, as places in the list they came from.
#[derive(Clone, Debug, PartialEq)]
pub struct Section {
    pub letter: char,
    pub apps: Vec<usize>,
}

pub fn sections(apps: &[AppItem]) -> Vec<Section> {
    sections_by(apps, reads_pinyin())
}

fn sections_by(apps: &[AppItem], pinyin: bool) -> Vec<Section> {
    let language = if pinyin { SIMPLIFIED_CHINESE } else { PCWSTR::null() };
    let mut order: Vec<usize> = (0..apps.len()).collect();
    order.sort_by(|a, b| compare(&apps[*a].name, &apps[*b].name, language));
    let mut out: Vec<Section> = Vec::new();
    for i in order {
        let letter = letter_of(&apps[i].name, pinyin);
        match out.iter_mut().find(|s| s.letter == letter) {
            Some(s) => s.apps.push(i),
            None => out.push(Section { letter, apps: vec![i] }),
        }
    }
    // Digits and signs sort on both sides of the letters. By pinyin, a letter that
    // only Chinese names have would come after all the Latin ones.
    out.sort_by_key(|s| (s.letter != DIGITS, if pinyin { s.letter } else { DIGITS }));
    out
}

/// The same with the apps that came lately (their ids) on top.
pub fn with_new(apps: &[AppItem], new: &[String]) -> Vec<Section> {
    let lately: Vec<usize> = new.iter().filter_map(|id| apps.iter().position(|a| a.id == *id)).collect();
    let top = (!lately.is_empty()).then_some(Section { letter: NEW, apps: lately });
    top.into_iter().chain(sections(apps)).collect()
}

/// A line of the list: a heading (its section), or a row of that section's
/// apps, from place `from` in it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Line {
    Letter(usize),
    Apps { section: usize, from: usize },
}

/// How many apps stand in a row, and the heights of the lines (DIP).
pub const ACROSS: usize = 3;
pub const LETTER_H: f32 = 36.0;
pub const APP_H: f32 = 48.0;

/// Every line and where it starts, and how tall they all are.
pub fn lines(sections: &[Section]) -> (Vec<(Line, f32)>, f32) {
    let mut y = 0.0;
    let mut out = Vec::new();
    for (section, s) in sections.iter().enumerate() {
        out.push((Line::Letter(section), y));
        y += LETTER_H;
        for from in (0..s.apps.len()).step_by(ACROSS) {
            out.push((Line::Apps { section, from }, y));
            y += APP_H;
        }
    }
    (out, y)
}

/// The height of `line`.
pub fn height(line: Line) -> f32 {
    match line {
        Line::Letter(_) => LETTER_H,
        Line::Apps { .. } => APP_H,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn app(name: &str) -> AppItem {
        AppItem { name: name.into(), id: name.to_lowercase() }
    }

    #[test]
    fn a_name_stands_under_its_first_letter_in_any_language() {
        assert_eq!(letter_of("notepad", false), 'N');
        assert_eq!(letter_of("Éditeur", false), 'E');
        assert_eq!(letter_of("7-Zip", false), DIGITS);
        assert_eq!(letter_of("(old) thing", false), DIGITS);
        assert_eq!(letter_of("", false), DIGITS);
        assert_eq!(letter_of("Проводник", false), 'П');
        assert_eq!(letter_of("계산기", false), 'ㄱ');
        assert_eq!(letter_of("하늘", false), 'ㅎ');
        assert_eq!(letter_of("计算器", false), '文');
    }

    #[test]
    fn chinese_names_stand_under_their_pinyin_letter() {
        let names = [
            ("阿里云盘", 'A'), ("爱奇艺", 'A'), ("百度网盘", 'B'), ("哔哩哔哩", 'B'), ("菜鸟", 'C'), ("钉钉", 'D'), ("抖音", 'D'), ("豆包", 'D'), ("饿了么", 'E'), ("飞书", 'F'), ("高德地图", 'G'),
            ("画图", 'H'), ("计算器", 'J'), ("剪映专业版", 'J'), ("夸克", 'K'), ("鲁大师", 'L'), ("美图秀秀", 'M'), ("脑图", 'N'), ("欧路词典", 'O'), ("拼多多", 'P'), ("企业微信", 'Q'), ("日历", 'R'),
            ("设置", 'S'), ("搜狗输入法", 'S'), ("腾讯会议", 'T'), ("微信", 'W'), ("网易云音乐", 'W'), ("迅雷", 'X'), ("优酷", 'Y'), ("照片", 'Z'), ("支付宝", 'Z'),
        ];
        for (name, letter) in names {
            assert_eq!(letter_of(name, true), letter, "{name}");
            assert_eq!(letter_of(name, false), HAN);
        }
        for (letter, first) in PINYIN {
            assert_eq!(pinyin_initial(first), Some(letter));
        }
        assert_eq!(letter_of("𠮷", true), HAN, "no reading known");
        assert_eq!((letter_of("WeChat", true), letter_of("7-Zip", true), letter_of("계산기", true)), ('W', DIGITS, 'ㄱ'));
    }

    #[test]
    fn by_pinyin_latin_and_chinese_names_share_their_letters() {
        let list = [app("微信"), app("Zoom"), app("百度网盘"), app("WPS Office"), app("7-Zip"), app("哔哩哔哩"), app("Edge"), app("网易云音乐"), app("爱奇艺")];
        let s = sections_by(&list, true);
        assert_eq!(s.iter().map(|s| s.letter).collect::<String>(), "#ABEWZ", "A and B have only Chinese names");
        let names = |k: usize| s[k].apps.iter().map(|i| list[*i].name.as_str()).collect::<Vec<_>>();
        assert_eq!(names(2), ["百度网盘", "哔哩哔哩"]);
        assert_eq!(names(4), ["WPS Office", "网易云音乐", "微信"]);
        assert_eq!(sections_by(&list, false).iter().filter(|s| s.letter == HAN).map(|s| s.apps.len()).sum::<usize>(), 5, "everybody else has them together");
    }

    #[test]
    fn apps_are_sorted_under_letters_with_digits_first() {
        let list = [app("Zoom"), app("paint"), app("7-Zip"), app("Photos"), app("Editor"), app("édition")];
        let s = sections_by(&list, false);
        assert_eq!(s.iter().map(|s| s.letter).collect::<String>(), "#EPZ");
        let names = |k: usize| s[k].apps.iter().map(|i| list[*i].name.as_str()).collect::<Vec<_>>();
        assert_eq!(names(1), ["édition", "Editor"]);
        assert_eq!(names(2), ["paint", "Photos"]);
        assert!(sections(&[]).is_empty());
    }

    #[test]
    fn new_apps_stand_on_top_and_under_their_letter() {
        let list = [app("Zoom"), app("Paint")];
        let s = with_new(&list, &["zoom".into(), "gone".into()]);
        assert_eq!(s.iter().map(|s| s.letter).collect::<String>(), "★PZ");
        assert_eq!(s[0].apps, [0]);
        assert_eq!(with_new(&list, &[]).len(), 2);
    }

    #[test]
    fn the_lines_stand_one_under_the_other() {
        let s = sections(&[app("b"), app("a1"), app("a2"), app("a3"), app("a4")]);
        let (l, h) = lines(&s);
        assert_eq!(l.iter().map(|x| x.1).collect::<Vec<_>>(), [0.0, 36.0, 84.0, 132.0, 168.0]);
        assert_eq!(l[0].0, Line::Letter(0));
        assert_eq!(l[2].0, Line::Apps { section: 0, from: 3 }, "the fourth is in a row of its own");
        assert_eq!(h, 216.0);
    }
}
