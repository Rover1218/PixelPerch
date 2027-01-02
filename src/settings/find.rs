//! The search in Settings (#500): a box above the pages that finds a setting
//! on any of them by its name, its explanation, its page or its choices, in the
//! language shown and in English, as guides are often in English. Everything
//! comes from `pages()`. It is read anew for each letter and nothing is kept.

use super::apps::LINE_H;
use super::calendars::PROVIDERS;
use super::model::{Control, Page, Row, languages};
use super::widgets::{self, INSET, Look, Pointer, R_CONTROL, faint, ink};
use super::window::theme_name;
use crate::ai::LINKS;
use crate::config::Config;
use crate::i18n::{Lang, current, plain, tr};
use crate::layout::RectF;
use crate::ui::field::Field;
use crate::ui::painter::{Painter, TextStyle};

/// A result's card, and from one to the next.
const FOUND_H: f32 = 56.0;
const FOUND_STEP: f32 = FOUND_H + 4.0;
/// The accent bar of the chosen one.
const BAR_W: f32 = 3.0;
const BAR_H: f32 = 20.0;
const ICON: f32 = 16.0;
const GLYPH_SEARCH: char = '\u{E721}';

/// What was found, by its place in `pages()`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Found {
    Page(usize),
    /// A page, and the row on it.
    Row(usize, usize),
    /// What's new, which opens from this page.
    Notes(usize),
}

/// What a press does here.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum FindHit {
    /// Into the box.
    Box,
    Clear,
    Open(Found),
}

#[derive(Default)]
pub struct Find {
    pub field: Field,
    pub found: Vec<Found>,
    /// The chosen one: Enter opens it.
    pub at: usize,
    pub scroll: f32,
}

impl Find {
    /// The results show instead of a page.
    pub fn is_typed(&self) -> bool {
        !self.field.text.trim().is_empty()
    }

    /// Looks for what is typed now.
    pub fn look(&mut self, pages: &[Page], cfg: &Config) {
        self.found = if self.is_typed() { find(pages, cfg, &self.field.text) } else { Vec::new() };
        self.at = 0;
        self.scroll = 0.0;
    }

    /// Back to the page, with an empty box.
    pub fn clear(&mut self) {
        self.field.text.clear();
        self.found = Vec::new();
        self.at = 0;
        self.scroll = 0.0;
    }

    /// The next result, or the one before it, within a list `view_h` high.
    pub fn step(&mut self, by: isize, view_h: f32) {
        self.at = self.at.saturating_add_signed(by).min(self.found.len().saturating_sub(1));
        self.scroll = in_view(self.at, self.scroll, view_h);
    }

    /// How tall all results are.
    pub fn height(&self) -> f32 {
        self.found.len() as f32 * FOUND_STEP
    }
}

/// The scroll that shows result `i` whole, moved no further than that takes.
fn in_view(i: usize, scroll: f32, view_h: f32) -> f32 {
    let top = i as f32 * FOUND_STEP;
    scroll.min(top).max(top + FOUND_H - view_h)
}

/// What was typed: all of it, and its words.
struct Asked {
    phrase: String,
    words: Vec<String>,
}

/// `text` as it is compared: a hyphen doesn't count, so "wifi" finds "Wi-Fi".
fn key(text: &str) -> String {
    plain(text).replace(['-', '\u{2011}'], "")
}

impl Asked {
    fn new(typed: &str) -> Asked {
        let words: Vec<String> = key(typed).split_whitespace().map(str::to_string).collect();
        Asked { phrase: words.join(" "), words }
    }

    /// How well a setting called `label` fits, lower being better: its name
    /// starts with what was typed, has it, or only what belongs to it does.
    fn rank(&self, label: &str, rest: &str) -> Option<u8> {
        let label = key(label);
        if label.starts_with(&self.phrase) {
            return Some(0);
        }
        let missing: Vec<&String> = self.words.iter().filter(|w| !label.contains(w.as_str())).collect();
        if missing.is_empty() {
            return Some(1);
        }
        let rest = key(rest);
        missing.iter().all(|w| rest.contains(w.as_str())).then_some(2)
    }
}

/// What is on a row besides its name and explanation: its choices, or the
/// names and buttons of a block. `say` puts it into a language.
fn also(c: &Control, cfg: &Config, say: fn(&'static str) -> &'static str) -> Vec<String> {
    let said = |keys: &[&'static str]| keys.iter().map(|k| say(k).to_string()).collect();
    match c {
        Control::Choice { options, .. } => options.iter().map(|(_, l)| say(l).to_string()).collect(),
        // The user's own have no other name than the one in config.toml.
        Control::Themes => cfg.theme_names().into_iter().flat_map(|n| [n.to_string(), theme_name(n)]).collect(),
        Control::DataFolder => said(&[k!("Open data folder"), k!("Open config file"), "config.toml"]),
        Control::Backup => said(&[k!("Export"), k!("Restore")]),
        Control::Updates => said(&[k!("Check for updates"), k!("Project page"), k!("Support PixelPerch"), "GitHub YouTube Discord"]),
        Control::Calendars => PROVIDERS.iter().map(|p| p.name.to_string()).chain(["iCal ICS".into()]).collect(),
        Control::AiAssistants => LINKS.iter().map(|l| l.name.to_string()).collect(),
        Control::AiAdd => said(&[k!("Paste link")]),
        Control::Language => languages().into_iter().map(|(_, name)| say(name).to_string()).collect(),
        Control::TrayIcons => said(&[k!("Tray icons"), "system tray"]),
        Control::OwnPlayers => said(&["AIMP foobar2000 VLC MusicBee Winamp player"]),
        Control::Toggle { .. } | Control::Slider { .. } | Control::Panel(_) | Control::Skipped | Control::Muted | Control::Player => Vec::new(),
    }
}

/// How well one thing fits, in the language shown or in English.
fn best(asked: &Asked, label: &'static str, rest: impl Fn(fn(&'static str) -> &'static str) -> String) -> Option<u8> {
    let rank = |say: fn(&'static str) -> &'static str| asked.rank(say(label), &rest(say));
    let english = rank(|s| s);
    if current() == Lang::En { english } else { english.into_iter().chain(rank(tr)).min() }
}

/// Everything that fits `typed`, the best first; equals in the pages' order.
pub fn find(pages: &[Page], cfg: &Config, typed: &str) -> Vec<Found> {
    let asked = Asked::new(typed);
    if asked.phrase.is_empty() {
        return Vec::new();
    }
    // A line break between two texts, so that nothing is found across them.
    let of_row = |page: &Page, r: &Row| best(&asked, r.label, |say| format!("{}\n{}\n{}", say(r.desc), say(page.title), also(&r.control, cfg, say).join("\n")));
    let mut all: Vec<(u8, Found)> = Vec::new();
    for (n, page) in pages.iter().enumerate() {
        all.extend(best(&asked, page.title, |say| say(page.subtitle).to_string()).map(|s| (s, Found::Page(n))));
        all.extend(page.rows.iter().enumerate().filter_map(|(i, r)| Some((of_row(page, r)?, Found::Row(n, i)))));
        if page.rows.iter().any(|r| matches!(r.control, Control::Updates)) {
            all.extend(best(&asked, NOTES, |say| format!("{}\nrelease notes changelog", say(NOTES_SUB))).map(|s| (s, Found::Notes(n))));
        }
    }
    all.sort_by_key(|(s, _)| *s);
    all.into_iter().map(|(_, f)| f).collect()
}

pub const NOTES: &str = k!("What's new");
pub const NOTES_SUB: &str = k!("Everything that changed in each version");

/// A result's page, its name, and the line under it: which page, and what it does.
fn words(pages: &[Page], f: Found) -> (&Page, &'static str, String) {
    let on = |page: &Page, more: &'static str| if more.is_empty() { tr(page.title).to_string() } else { format!("{}  ·  {}", tr(page.title), tr(more)) };
    match f {
        Found::Page(n) => (&pages[n], tr(pages[n].title), tr(pages[n].subtitle).to_string()),
        Found::Row(n, i) => (&pages[n], tr(pages[n].rows[i].label), on(&pages[n], pages[n].rows[i].desc)),
        Found::Notes(n) => (&pages[n], tr(NOTES), on(&pages[n], NOTES_SUB)),
    }
}

/// The box, as Windows' own: a line in the accent colour under it while it is
/// typed in, and a × once there is something to clear.
pub fn draw_box(p: &mut Painter, ptr: &Pointer, r: RectF, find: &Find, hits: &mut Vec<(RectF, FindHit)>) {
    let active = find.field.active();
    let look = if active { Look::Idle } else { ptr.look(r) };
    p.round_rect(r, R_CONTROL, if active { faint(0x08) } else { widgets::lit(0x0F, look) });
    p.round_rect_stroke(r, R_CONTROL, 1.0, faint(0x18));
    let line = RectF { x: r.x + 2.0, y: r.y + r.h - 2.0, w: r.w - 4.0, h: 2.0 };
    let accent = p.theme.accent;
    p.round_rect(line, 1.0, if active { accent } else { faint(0x40) });
    find.field.draw(p, RectF { x: r.x + 12.0, w: r.w - 12.0 - r.h, ..r }, tr("Search"), 13.0);
    hits.push((r, FindHit::Box));
    let end = RectF { x: r.x + r.w - r.h, w: r.h, ..r };
    if find.field.text.is_empty() {
        p.icon(GLYPH_SEARCH, end, 12.0, faint(0xA8));
    } else {
        widgets::cross(p, ptr, end, 10.0);
        hits.push((end, FindHit::Clear));
    }
}

/// The results that can be seen in `view`, as cards from `x`, `w` wide.
pub fn draw_list(p: &mut Painter, ptr: &Pointer, view: RectF, x: f32, w: f32, pages: &[Page], find: &Find, hits: &mut Vec<(RectF, FindHit)>) {
    for (i, f) in find.found.iter().enumerate() {
        let r = RectF { x, y: view.y - find.scroll + i as f32 * FOUND_STEP, w, h: FOUND_H };
        if r.y + r.h <= view.y || r.y >= view.y + view.h {
            continue;
        }
        let (page, name, line) = words(pages, *f);
        widgets::card(p, r);
        widgets::card_lit(p, r, ptr.look(r));
        if i == find.at {
            p.round_rect(r, widgets::R_CARD, faint(0x0F));
            let accent = p.theme.accent;
            p.round_rect(RectF { x: r.x, y: r.y + (r.h - BAR_H) / 2.0, w: BAR_W, h: BAR_H }, BAR_W / 2.0, accent);
        }
        p.icon(page.glyph, RectF { x: r.x + INSET, w: ICON, ..r }, ICON, page.colour);
        let words = RectF { x: r.x + INSET + 34.0, w: r.w - 2.0 * INSET - 34.0, ..r };
        p.text(name, RectF { y: r.y + 8.0, h: LINE_H, ..words }, &TextStyle { size: 14.0, color: ink(), ..TextStyle::default() });
        p.text(&line, RectF { y: r.y + 29.0, h: 18.0, ..words }, &TextStyle { size: 12.0, color: faint(0xA8), ..TextStyle::default() });
        hits.push((r, FindHit::Open(*f)));
    }
}

#[cfg(test)]
mod tests {
    use super::super::model::pages;
    use super::*;

    /// What is found, by name.
    fn names(typed: &str) -> Vec<&'static str> {
        let pages = pages();
        find(&pages, &Config::default(), typed).into_iter().map(|f| words(&pages, f).1).collect()
    }

    #[test]
    fn a_setting_is_found_by_its_name_first_then_by_what_belongs_to_it() {
        assert_eq!(names("opacity")[0], "Opacity");
        // Its name starts with it, has it, or only its explanation does.
        let all = names("clock");
        let at = |name: &str| all.iter().position(|n| *n == name).unwrap_or_else(|| panic!("{name} in {all:?}"));
        assert!(at("Clock on the dock") < at("Always show clock in fullscreen") && at("Always show clock in fullscreen") < at("When nothing is playing"));
        // By a choice, by the page, and by words from both.
        assert!(names("thin line").contains(&"Over maximised windows"));
        assert!(names("taskbar size").contains(&"Size"));
        assert_eq!(names("qqqq"), Vec::<&str>::new());
        assert_eq!((names(""), names(" - ")), (vec![], vec![]));
    }

    #[test]
    fn case_hyphens_and_order_dont_matter() {
        assert_eq!(names("wifi")[0], "Wi-Fi");
        assert_eq!(names("AUTO hide")[0], "Auto-hide");
        assert!(names("key search").contains(&"Search key"));
    }

    #[test]
    fn pages_with_a_view_of_their_own_are_found_too() {
        for (typed, name) in [
            ("ai", "AI"),
            ("gemini", "Assistants"),
            ("outlook", "Your calendars"),
            ("ics", "Your calendars"),
            ("release notes", "What's new"),
            ("what's new", "What's new"),
            ("system tray", "Icons by the clock"),
            ("export", "Backup"),
            ("discord", "Updates"),
            ("deutsch", "Language"),
            ("ocean", "Theme"),
        ] {
            assert!(names(typed).contains(&name), "{typed}: {:?}", names(typed));
        }
    }

    #[test]
    fn every_setting_is_found_by_its_whole_name() {
        let (pages, cfg) = (pages(), Config::default());
        for (n, page) in pages.iter().enumerate() {
            assert!(find(&pages, &cfg, page.title).contains(&Found::Page(n)), "{}", page.title);
            for (i, r) in page.rows.iter().enumerate() {
                let found = find(&pages, &cfg, r.label);
                let at = found.iter().position(|f| *f == Found::Row(n, i));
                assert!(at.is_some_and(|at| at < 6), "{}: {at:?}", r.label);
            }
        }
    }

    #[test]
    fn the_language_shown_and_english_both_find_it() {
        // As `best` asks, without changing the app's language for other tests.
        let asked = Asked::new("grosse");
        assert_eq!(asked.rank("Size", "How thick the dock is"), None);
        assert_eq!(asked.rank("Größe", "Wie dick das Dock ist"), Some(0));
        assert_eq!(asked.rank("Symbolgröße", ""), Some(1));
        assert_eq!(Asked::new("ngon ngu").rank("Ngôn ngữ", ""), Some(0));
        assert_eq!(Asked::new("IŞIK").rank("Işık", ""), Some(0));
    }

    #[test]
    fn the_keys_go_through_the_list_and_it_follows() {
        let mut f = Find { field: Field::typed("the"), ..Find::default() };
        f.look(&pages(), &Config::default());
        let n = f.found.len();
        assert!(n > 10 && f.at == 0);
        f.step(-1, 300.0);
        assert_eq!((f.at, f.scroll), (0, 0.0));
        for _ in 0..5 {
            f.step(1, 300.0);
        }
        assert_eq!((f.at, f.scroll), (5, 5.0 * FOUND_STEP + FOUND_H - 300.0), "just far enough");
        f.step(-1, 300.0);
        assert_eq!(f.scroll, 5.0 * FOUND_STEP + FOUND_H - 300.0, "still in view");
        f.step(1000, 300.0);
        assert_eq!(f.at, n - 1);
        f.step(-1000, 300.0);
        assert_eq!((f.at, f.scroll), (0, 0.0));
        f.clear();
        assert!(!f.is_typed() && f.found.is_empty());
        f.step(1, 300.0);
        assert_eq!(f.at, 0);
    }
}
