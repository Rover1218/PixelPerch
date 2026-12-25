//! How much of its limits Codex has used, on the dock (`[taskbar] codex`).
//! Codex notes them in its own session files on this PC after each answer, so
//! nothing is asked online and no sign-in is touched. It is looked at once a
//! minute, and read only when a file has changed. Use on other PCs shows after
//! the next answer here.

use std::cell::RefCell;
use std::fs::{self, File};
use std::io::{BufReader, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::Value;
use windows::Win32::Foundation::{FILETIME, SYSTEMTIME};
use windows::Win32::System::Time::{FileTimeToSystemTime, SystemTimeToTzSpecificLocalTime};

use super::clock;
use crate::calendar::dates::Day;
use crate::config::{Rgba, Theme};
use crate::events::{AppEvent, EventSender};
use crate::i18n::trf;
use crate::layout::RectF;
use crate::ui::brand::{Brand, Brands};
use crate::ui::painter::{Align, Painter, TextStyle};

/// A click opens Codex's own page about it.
pub const PAGE: &str = "https://chatgpt.com/codex/settings/usage";

/// The day folders looked into, newest first, and the files of them read
/// until one says something.
const DAYS: usize = 8;
const FILES: usize = 4;
/// The end of a file that is read.
const TAIL: u64 = 1024 * 1024;
/// Codex packs a session with zstd once it was left alone for some days. Its
/// end can only be read by unpacking all of it, so larger ones are left out.
const PACKED: u64 = 32 * 1024 * 1024;
/// Rows the dock has room for.
const ROWS: usize = 2;

const LOGO: f32 = 18.0;
const GAP: f32 = 6.0;
const LABEL_W: f32 = 22.0;
const BAR_W: f32 = 36.0;
const BAR_H: f32 = 4.0;
const PERCENT_W: f32 = 32.0;
const ROW_H: f32 = 15.0;
const TEXT: f32 = 11.0;

/// One limit: so much of it used in a window of so many minutes.
#[derive(Clone, Debug, PartialEq)]
pub struct Limit {
    pub used: f32,
    pub minutes: u64,
    /// When it starts anew (seconds since 1970).
    pub resets: Option<i64>,
}

impl Limit {
    /// Used at `now`: nothing once it has started anew.
    fn at(&self, now: i64) -> Limit {
        if self.resets.is_some_and(|r| r <= now) { Limit { used: 0.0, resets: None, ..*self } } else { self.clone() }
    }

    /// "5h", "7d"
    fn name(&self) -> String {
        let hours = (self.minutes + 30) / 60;
        if hours >= 24 { trf("{}d", &[&((hours + 12) / 24).to_string()]) } else { trf("{}h", &[&hours.max(1).to_string()]) }
    }

    fn percent(&self) -> String {
        format!("{}%", self.used.round() as u32)
    }
}

/// The newest session file and when it was written.
pub type Seen = (PathBuf, SystemTime);

/// What a look brought.
#[derive(Clone, Debug)]
pub struct News {
    seen: Seen,
    limits: Vec<Limit>,
}

#[derive(Default)]
pub struct Codex {
    on: bool,
    seen: Option<Seen>,
    limits: Vec<Limit>,
}

impl Codex {
    pub fn follow(&mut self, on: bool) {
        if on != self.on {
            *self = Codex { on, ..Codex::default() };
        }
    }

    /// Looks in the background; `AppEvent::Codex` brings what is new.
    pub fn look(&self, tx: &EventSender) {
        if !self.on {
            return;
        }
        let (seen, tx) = (self.seen.clone(), tx.clone());
        crate::net::spawn("codex", move || {
            if let Some(news) = folder().and_then(|dir| news(&dir, seen.as_ref())) {
                tx.send(AppEvent::Codex(news));
            }
        });
    }

    /// Takes what a look brought; true when the dock is to draw it.
    pub fn take(&mut self, news: News) -> bool {
        if !self.on {
            return false;
        }
        self.seen = Some(news.seen);
        // A session that says nothing yet leaves what was known.
        if news.limits.is_empty() || news.limits == self.limits {
            return false;
        }
        self.limits = news.limits;
        true
    }

    /// `None` when it is off, or Codex has noted nothing here.
    pub fn now(&self) -> Option<Vec<Limit>> {
        (!self.limits.is_empty()).then(|| as_of_now(&self.limits))
    }

    /// "Codex  5h: 31% used, resets 24 Dec 21:30"
    pub fn tip(&self) -> String {
        tip("Codex", &self.now().unwrap_or_default())
    }
}

/// The limits as they are by now: those that started anew are unused.
pub fn as_of_now(limits: &[Limit]) -> Vec<Limit> {
    let now = unix_now();
    limits.iter().map(|l| l.at(now)).collect()
}

/// `of` and each of its limits; empty without any.
pub fn tip(of: &str, limits: &[Limit]) -> String {
    let one = |l: &Limit| match l.resets.and_then(when) {
        Some(t) => trf("{}: {} used, resets {}", &[&l.name(), &l.percent(), &t]),
        None => trf("{}: {} used", &[&l.name(), &l.percent()]),
    };
    let all: Vec<String> = limits.iter().map(one).collect();
    if all.is_empty() { String::new() } else { format!("{of}  {}", all.join(" \u{00B7} ")) }
}

fn unix_now() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64)
}

/// "24 Dec 21:30", in the user's time zone and formats.
fn when(unix: i64) -> Option<String> {
    let t = u64::try_from(unix.checked_add(11_644_473_600)?).ok()?.checked_mul(10_000_000)?;
    let ft = FILETIME { dwLowDateTime: t as u32, dwHighDateTime: (t >> 32) as u32 };
    let (mut utc, mut local) = (SYSTEMTIME::default(), SYSTEMTIME::default());
    unsafe {
        FileTimeToSystemTime(&ft, &mut utc).ok()?;
        SystemTimeToTzSpecificLocalTime(None, &utc, &mut local).ok()?;
    }
    Some(format!("{} {}", Day::of_file_time(t)?.text("d MMM"), clock::time_of(local.wHour * 60 + local.wMinute)))
}

/// Where Codex keeps its sessions, by year, month and day.
fn folder() -> Option<PathBuf> {
    let own = std::env::var_os("CODEX_HOME").filter(|d| !d.is_empty()).map(PathBuf::from);
    let home = own.or_else(|| std::env::var_os("USERPROFILE").map(|h| Path::new(&h).join(".codex")))?;
    Some(home.join("sessions")).filter(|d| d.is_dir())
}

/// The folders in `dir`, last name first.
fn folders(dir: &Path) -> Vec<PathBuf> {
    let mut all: Vec<PathBuf> = fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.is_dir()).collect();
    all.sort_unstable_by(|a, b| b.cmp(a));
    all
}

/// The session files of the last days, last written first.
fn newest(sessions: &Path) -> Vec<Seen> {
    let days = folders(sessions).into_iter().flat_map(|y| folders(&y)).flat_map(|m| folders(&m)).take(DAYS);
    let files = days.flat_map(|d| fs::read_dir(d).into_iter().flatten().flatten().map(|e| e.path()));
    // Asked of the file itself: its folder may not know yet of a file still
    // being written.
    let mut all: Vec<Seen> = files
        .filter(|p| p.extension().is_some_and(|e| e == "jsonl") || is_packed(p))
        .filter_map(|p| fs::metadata(&p).and_then(|m| m.modified()).ok().map(|t| (p, t)))
        .collect();
    all.sort_unstable_by_key(|f| std::cmp::Reverse(f.1));
    all
}

/// What Codex noted last, unless nothing was written since `seen`.
fn news(sessions: &Path, seen: Option<&Seen>) -> Option<News> {
    let files = newest(sessions);
    let first = files.first().filter(|f| Some(*f) != seen)?.clone();
    let limits = files.iter().take(FILES).find_map(|(p, _)| last_limits(&tail(p)?)).unwrap_or_default();
    Some(News { seen: first, limits })
}

/// "….jsonl.zst"
fn is_packed(file: &Path) -> bool {
    file.file_name().is_some_and(|n| n.to_string_lossy().ends_with(".jsonl.zst"))
}

fn tail(file: &Path) -> Option<String> {
    let mut f = File::open(file).ok()?;
    let len = f.metadata().ok()?.len();
    if is_packed(file) {
        let all = ruzstd::decoding::StreamingDecoder::new(BufReader::new(f)).ok().filter(|_| len <= PACKED)?;
        return Some(String::from_utf8_lossy(&end_of(all)?).into_owned());
    }
    f.seek(SeekFrom::Start(len.saturating_sub(TAIL))).ok()?;
    let mut end = Vec::new();
    f.take(TAIL).read_to_end(&mut end).ok()?;
    Some(String::from_utf8_lossy(&end).into_owned())
}

/// The last `TAIL` bytes of what can only be read from its start.
fn end_of(mut all: impl Read) -> Option<Vec<u8>> {
    let tail = TAIL as usize;
    let (mut end, mut piece) = (Vec::new(), vec![0; 64 * 1024]);
    loop {
        match all.read(&mut piece).ok()? {
            0 => break,
            n => end.extend_from_slice(&piece[..n]),
        }
        if end.len() > 2 * tail {
            end.drain(..end.len() - tail);
        }
    }
    end.drain(..end.len().saturating_sub(tail));
    Some(end)
}

/// The last limits noted in these lines.
fn last_limits(lines: &str) -> Option<Vec<Limit>> {
    lines.lines().rev().filter(|l| l.contains("\"rate_limits\":")).find_map(limits_in)
}

fn limits_in(line: &str) -> Option<Vec<Limit>> {
    let v: Value = serde_json::from_str(line).ok()?;
    let note = v.get("payload").filter(|p| p.get("type").and_then(Value::as_str) == Some("token_count"))?.get("rate_limits")?;
    // Some models have limits of their own, noted under another name.
    if note.get("limit_id").and_then(Value::as_str).is_some_and(|id| id != "codex") {
        return None;
    }
    let one = |key: &str| {
        let w = note.get(key)?;
        let used = w.get("used_percent")?.as_f64()?.clamp(0.0, 100.0) as f32;
        Some(Limit { used, minutes: w.get("window_minutes")?.as_u64()?, resets: w.get("resets_at").and_then(Value::as_i64) })
    };
    let all: Vec<Limit> = ["primary", "secondary"].into_iter().filter_map(one).collect();
    (!all.is_empty()).then_some(all)
}

/// Green, then amber from 70 %, red from 90 %.
fn colour(used: f32) -> Rgba {
    match used {
        u if u >= 90.0 => Rgba(0xF0, 0x4F, 0x4F, 0xFF),
        u if u >= 70.0 => Rgba(0xF2, 0xB0, 0x2E, 0xFF),
        _ => Rgba(0x34, 0xC7, 0x6A, 0xFF),
    }
}

thread_local! {
    static LOGOS: RefCell<Brands> = RefCell::default();
}

/// The logo of whose limits they are, with a bar for each limit beside it; down a side, the logo
/// over the fullest one's percentage.
pub fn draw(p: &mut Painter, cell: RectF, of: Brand, limits: &[Limit], theme: &Theme, narrow: bool) {
    let mid = cell.y + cell.h / 2.0;
    let logo = |p: &mut Painter, x: f32, y: f32| LOGOS.with_borrow_mut(|l| l.draw(p, of, RectF { x, y, w: LOGO, h: LOGO }));
    let st = TextStyle { size: TEXT, color: theme.text, align: Align::Left, ..TextStyle::default() };
    if narrow {
        let Some(most) = limits.iter().max_by(|a, b| a.used.total_cmp(&b.used)) else { return };
        logo(p, cell.x + (cell.w - LOGO) / 2.0, mid - LOGO - 1.0);
        p.text(&most.percent(), RectF { y: mid + 1.0, h: ROW_H, ..cell }, &TextStyle { align: Align::Center, ..st });
        return;
    }
    // The first one, and the fuller of those after it: the one that stops first.
    let after = limits.iter().skip(1).max_by(|a, b| a.used.total_cmp(&b.used));
    let shown = limits.iter().take(1).chain(after);
    let rows = limits.len().min(ROWS);
    let wide = LOGO + GAP + LABEL_W + BAR_W + GAP + PERCENT_W;
    let x = cell.x + (cell.w - wide) / 2.0;
    logo(p, x, mid - LOGO / 2.0);
    let sub = TextStyle { color: theme.subtext, ..st };
    for (i, l) in shown.enumerate() {
        let y = mid + (i as f32 - rows as f32 / 2.0) * ROW_H;
        let at = x + LOGO + GAP;
        p.text(&l.name(), RectF { x: at, y, w: LABEL_W, h: ROW_H }, &sub);
        let bar = RectF { x: at + LABEL_W, y: y + (ROW_H - BAR_H) / 2.0, w: BAR_W, h: BAR_H };
        p.progress(bar, l.used / 100.0, colour(l.used));
        p.text(&l.percent(), RectF { x: bar.x + BAR_W + GAP, y, w: PERCENT_W, h: ROW_H }, &st);
    }
}

/// Made-up limits for pictures and tests.
#[cfg(test)]
pub fn sample() -> Vec<Limit> {
    vec![Limit { used: 31.0, minutes: 300, resets: None }, Limit { used: 74.0, minutes: 10_080, resets: None }]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(id: &str, primary: &str, secondary: &str) -> String {
        format!(r#"{{"timestamp":"2026-12-24T10:00:00Z","type":"event_msg","payload":{{"type":"token_count","info":null,"rate_limits":{{"limit_id":{id},"primary":{primary},"secondary":{secondary},"credits":null}}}}}}"#)
    }

    fn window(used: f32, minutes: u64) -> String {
        format!(r#"{{"used_percent":{used:.1},"window_minutes":{minutes},"resets_at":2000}}"#)
    }

    fn used(lines: &str) -> Option<Vec<f32>> {
        last_limits(lines).map(|l| l.iter().map(|l| l.used).collect())
    }

    #[test]
    fn the_last_note_counts_with_one_window_or_two() {
        let old = line("\"codex\"", &window(10.0, 300), &window(20.0, 10_080));
        let new = line("null", &window(66.0, 43_200), "null");
        assert_eq!(used(&old), Some(vec![10.0, 20.0]));
        assert_eq!(used(&format!("{old}\n{new}\n")), Some(vec![66.0]));
        assert_eq!(last_limits(&new).unwrap()[0], Limit { used: 66.0, minutes: 43_200, resets: Some(2000) });
    }

    #[test]
    fn other_lines_are_passed_over() {
        let good = line("\"codex\"", &window(10.0, 300), "null");
        let other = line("\"another_model\"", &window(99.0, 300), "null");
        let empty = line("\"codex\"", "null", "null");
        // Cut off by the start of the tail, and one still being written.
        let (cut, half) = (&good[40..], &good[..good.len() - 9]);
        // Somebody talking about it is no note.
        let talk = r#"{"type":"response_item","payload":{"type":"message","rate_limits":{"primary":{"used_percent":5,"window_minutes":300}}}}"#;
        assert_eq!(used(&[cut, &good, &other, &empty, talk, half].join("\n")), Some(vec![10.0]));
        assert_eq!(used(&[cut, talk, "", "no json"].join("\n")), None);
    }

    #[test]
    fn a_limit_that_started_anew_is_unused() {
        let l = Limit { used: 66.0, minutes: 300, resets: Some(2000) };
        assert_eq!(l.at(1999), l);
        assert_eq!((l.at(2000).used, l.at(2000).resets), (0.0, None));
    }

    #[test]
    fn windows_are_named_by_hours_or_days() {
        let name = |minutes| Limit { used: 0.0, minutes, resets: None }.name();
        assert_eq!([name(300), name(299), name(1440), name(10_080), name(43_200)], ["5h", "5h", "1d", "7d", "30d"]);
    }

    #[test]
    fn files_are_read_again_only_after_a_change() {
        let dir = std::env::temp_dir().join(format!("pixelperch-codex-{}", std::process::id()));
        let day = |d: &str| dir.join("2026").join("12").join(d);
        fs::create_dir_all(day("23")).unwrap();
        assert!(news(&dir, None).is_none(), "no session yet");
        fs::write(day("23").join("a.jsonl"), line("\"codex\"", &window(10.0, 300), "null")).unwrap();
        let first = news(&dir, None).unwrap();
        assert_eq!(first.limits[0].used, 10.0);
        assert!(news(&dir, Some(&first.seen)).is_none());
        // A session just begun has no note: the one before it still counts.
        fs::create_dir_all(day("24")).unwrap();
        let b = day("24").join("b.jsonl");
        fs::write(&b, "{}\n").unwrap();
        let later = first.seen.1 + std::time::Duration::from_secs(5);
        File::options().write(true).open(&b).unwrap().set_modified(later).unwrap();
        let second = news(&dir, Some(&first.seen)).unwrap();
        assert_eq!((&second.seen.0, second.limits[0].used), (&b, 10.0));
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_session_codex_has_packed_is_read_too() {
        use ruzstd::encoding::{CompressionLevel, compress_to_vec};
        let dir = std::env::temp_dir().join(format!("pixelperch-codex-zst-{}", std::process::id()));
        let day = dir.join("2026").join("12").join("02");
        fs::create_dir_all(&day).unwrap();
        let text = format!("{}\n{}\n", "x".repeat(3 * TAIL as usize), line("\"codex\"", &window(65.0, 43_200), "null"));
        let packed = compress_to_vec(text.as_bytes(), CompressionLevel::Fastest);
        fs::write(day.join("a.jsonl.zst"), &packed).unwrap();
        assert_eq!(news(&dir, None).unwrap().limits, [Limit { used: 65.0, minutes: 43_200, resets: Some(2000) }]);
        // Cut short, or no such file at all.
        fs::write(day.join("a.jsonl.zst"), &packed[..packed.len() / 2]).unwrap();
        assert!(news(&dir, None).unwrap().limits.is_empty());
        fs::write(day.join("a.jsonl.zst"), "no zstd").unwrap();
        assert!(news(&dir, None).unwrap().limits.is_empty());
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn only_the_end_of_a_long_session_is_kept() {
        let tail = TAIL as usize;
        let long: Vec<u8> = (0..5 * tail + 7).map(|i| (i % 251) as u8).collect();
        assert_eq!(end_of(&long[..]).unwrap(), long[4 * tail + 7..]);
        assert_eq!(end_of(&long[..9]).unwrap(), long[..9]);
    }

    #[test]
    fn nothing_shows_while_it_is_off_or_nothing_is_noted() {
        let news = |limits| News { seen: (PathBuf::new(), UNIX_EPOCH), limits };
        let mut c = Codex::default();
        assert!(!c.take(news(sample())) && c.now().is_none());
        c.follow(true);
        assert!(!c.take(news(vec![])) && c.now().is_none() && c.tip().is_empty());
        assert!(c.take(news(sample())) && !c.take(news(sample())), "drawn once");
        assert!(!c.take(news(vec![])) && c.now() == Some(sample()));
        c.follow(false);
        assert!(c.now().is_none());
    }

    /// Reads this PC's own notes: cargo test live_codex -- --ignored --nocapture
    #[test]
    #[ignore = "reads Codex's files on this PC"]
    fn live_codex_limits() {
        let t = std::time::Instant::now();
        let found = folder().and_then(|d| news(&d, None));
        println!("{:?} in {:?}", found.map(|n| n.limits), t.elapsed());
    }
}
