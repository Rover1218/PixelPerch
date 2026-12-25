//! OpenCode Go's limits and DeepSeek's balance on the dock (`[taskbar]
//! opencode`, `deepseek`). Both services answer this themselves, each at an
//! address made for it, to the user's own API key. The user pastes the key in
//! Settings: it is never looked for in other programs' files, is kept sealed
//! for this Windows account (`data\keys.json`), goes to its own service only,
//! and is never shown or logged.

use std::cell::RefCell;
use std::path::PathBuf;
use std::sync::{Mutex, MutexGuard};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::claude::unix;
use super::codex::Limit;
use crate::clipboard::secret;
use crate::config::{Rgba, Theme, data_dir};
use crate::events::{AppEvent, EventSender};
use crate::i18n::{tr, trf};
use crate::layout::RectF;
use crate::net::{self, Net};
use crate::ui::brand::{Brand, Brands};
use crate::ui::painter::{Align, Painter, TextStyle};
use crate::{kept, log};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Service {
    OpenCode,
    DeepSeek,
}

impl Service {
    /// Its switch in `[taskbar]`.
    pub fn name(self) -> &'static str {
        match self {
            Service::OpenCode => "opencode",
            Service::DeepSeek => "deepseek",
        }
    }

    /// Where it is asked (opencode.ai/docs/go, api-docs.deepseek.com).
    fn address(self) -> &'static str {
        match self {
            Service::OpenCode => "https://opencode.ai/inference/go/v1/usage",
            Service::DeepSeek => "https://api.deepseek.com/user/balance",
        }
    }

    /// A click opens its own page about it.
    pub fn page(self) -> &'static str {
        match self {
            Service::OpenCode => "https://opencode.ai/console",
            Service::DeepSeek => "https://platform.deepseek.com/usage",
        }
    }
}

/// What is left on a DeepSeek account.
#[derive(Clone, Debug, PartialEq)]
pub struct Balance {
    /// "$12.34"
    pub left: String,
    /// Too little for its API to answer.
    pub is_empty: bool,
}

/// How the last key pasted fared, for Settings.
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub enum Check {
    #[default]
    Idle,
    Checking,
    Works,
    NotAKey,
    Refused,
    NoAnswer,
}

/// The keys as kept on disk, sealed.
#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(default)]
struct Kept {
    opencode: Option<String>,
    deepseek: Option<String>,
}

#[derive(Default)]
struct State {
    loaded: bool,
    /// Each with a number of its own, so that a new one is noticed.
    keys: [Option<(String, u64)>; 2],
    checks: [Check; 2],
    given: u64,
}

impl State {
    fn put(&mut self, s: Service, key: Option<String>) {
        self.given += 1;
        self.keys[s as usize] = key.map(|k| (k, self.given));
    }
}

static STATE: Mutex<State> = Mutex::new(State { loaded: false, keys: [None, None], checks: [Check::Idle; 2], given: 0 });
/// Tells the dock of a new key.
static DOCK: Mutex<Option<EventSender>> = Mutex::new(None);

fn file() -> PathBuf {
    data_dir().join("keys.json")
}

/// The keys, read from disk the first time.
fn state() -> MutexGuard<'static, State> {
    let mut s = STATE.lock().unwrap_or_else(|e| e.into_inner());
    if !s.loaded {
        s.loaded = true;
        let kept: Kept = kept::load(&file());
        s.put(Service::OpenCode, kept.opencode.and_then(|k| secret::unseal(&k)));
        s.put(Service::DeepSeek, kept.deepseek.and_then(|k| secret::unseal(&k)));
    }
    s
}

/// Keeps the keys, and tells the dock.
fn save(s: &State) {
    let sealed = |of: Service| s.keys[of as usize].as_ref().and_then(|(k, _)| secret::seal(k));
    if let Err(e) = kept::save(&file(), &Kept { opencode: sealed(Service::OpenCode), deepseek: sealed(Service::DeepSeek) }) {
        log::debug(&format!("keeping the keys failed: {e}"));
    }
    if let Some(tx) = &*DOCK.lock().unwrap_or_else(|e| e.into_inner()) {
        tx.send(AppEvent::KeysChanged);
    }
}

/// The dock wants to hear of new keys.
pub fn tell(tx: &EventSender) {
    *DOCK.lock().unwrap_or_else(|e| e.into_inner()) = Some(tx.clone());
}

/// The number of the key there is now, if there is one.
pub fn key_number(of: Service) -> Option<u64> {
    state().keys[of as usize].as_ref().map(|(_, n)| *n)
}

pub fn check(of: Service) -> Check {
    state().checks[of as usize]
}

/// The key in what was copied: one long word of plain letters. Nothing else
/// is sent anywhere.
fn key_in(text: &str) -> Option<&str> {
    let t = text.trim();
    let fits = (20..=256).contains(&t.len()) && t.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b));
    fits.then_some(t)
}

/// Tries the key on the clipboard, in the background (see `check`). One that
/// is refused isn't kept; the one before it stays.
pub fn add(of: Service, text: &str) {
    let mut s = state();
    if s.checks[of as usize] == Check::Checking {
        return;
    }
    let Some(key) = key_in(text).map(String::from) else {
        s.checks[of as usize] = Check::NotAKey;
        return;
    };
    s.checks[of as usize] = Check::Checking;
    drop(s);
    net::spawn("key check", move || {
        let found = match ask(of, &key) {
            Ok(_) => Check::Works,
            Err(why) => why,
        };
        let mut s = state();
        s.checks[of as usize] = found;
        // Without an answer it may still be right.
        if found != Check::Refused {
            s.put(of, Some(key));
            save(&s);
        }
    });
}

pub fn remove(of: Service) {
    let mut s = state();
    s.put(of, None);
    s.checks[of as usize] = Check::Idle;
    save(&s);
}

/// What it answers to this key.
fn ask(of: Service, key: &str) -> Result<Value, Check> {
    let (status, body) = Net::new_direct().and_then(|n| n.json_with_key(of.address(), key)).map_err(|e| {
        log::debug(&format!("{}: {e}", of.name()));
        Check::NoAnswer
    })?;
    match status {
        200..=299 => body.ok_or(Check::NoAnswer),
        401 | 403 => Err(Check::Refused),
        _ => Err(Check::NoAnswer),
    }
}

/// Asks with the key there is, in the background; `event` brings the answer.
pub fn fetch<T: 'static>(of: Service, read: fn(&Value) -> Option<T>, event: fn(Option<T>) -> AppEvent, tx: &EventSender) {
    let tx = tx.clone();
    net::spawn(of.name(), move || {
        let key = state().keys[of as usize].as_ref().map(|(k, _)| k.clone());
        tx.send(event(key.and_then(|k| ask(of, &k).ok()).and_then(|v| read(&v))));
    });
}

/// Go's five hours, its week and its month.
pub fn limits_in(answer: &Value) -> Option<Vec<Limit>> {
    let usage = answer.get("usage")?;
    let one = |(key, minutes): (&str, u64)| {
        let meter = usage.get(key)?;
        let used = meter.get("percent")?.as_f64()?.clamp(0.0, 100.0) as f32;
        Some(Limit { used, minutes, resets: meter.get("resetsAt").and_then(Value::as_str).and_then(unix) })
    };
    let all: Vec<Limit> = [("rolling", 5 * 60), ("weekly", 7 * 24 * 60), ("monthly", 30 * 24 * 60)].into_iter().filter_map(one).collect();
    (!all.is_empty()).then_some(all)
}

/// An account can have one in dollars and one in yuan: the first with
/// something on it counts.
pub fn balance_in(answer: &Value) -> Option<Balance> {
    let all: Vec<(f64, &str)> = answer
        .get("balance_infos")?
        .as_array()?
        .iter()
        .filter_map(|b| Some((b.get("total_balance")?.as_str()?.parse().ok()?, b.get("currency")?.as_str()?)))
        .collect();
    let (left, currency) = all.iter().find(|(n, _)| *n > 0.0).or(all.first())?;
    Some(Balance { left: money(*left, currency), is_empty: answer.get("is_available").and_then(Value::as_bool) == Some(false) })
}

/// "$12.34", "¥1234"
fn money(n: f64, currency: &str) -> String {
    let sign = match currency {
        "USD" => "$",
        "CNY" => "\u{A5}",
        other => other,
    };
    if n >= 1000.0 { format!("{sign}{n:.0}") } else { format!("{sign}{n:.2}") }
}

/// "DeepSeek  $12.34 left"
pub fn tip(b: Option<&Balance>) -> String {
    b.map_or(String::new(), |b| format!("DeepSeek  {}", trf("{} left", &[&b.left])))
}

const LOGO: f32 = 18.0;
const GAP: f32 = 6.0;
const ROW_H: f32 = 15.0;

thread_local! {
    static LOGOS: RefCell<Brands> = RefCell::default();
}

/// DeepSeek's logo beside what is left (over it down a side).
pub fn draw(p: &mut Painter, cell: RectF, b: &Balance, theme: &Theme, narrow: bool) {
    let mid = cell.y + cell.h / 2.0;
    let logo = |p: &mut Painter, x: f32, y: f32| LOGOS.with_borrow_mut(|l| l.draw(p, Brand::DeepSeek, RectF { x, y, w: LOGO, h: LOGO }));
    let color = if b.is_empty { Rgba(0xF0, 0x4F, 0x4F, 0xFF) } else { theme.text };
    let st = TextStyle { size: 11.0, color, align: Align::Left, ..TextStyle::default() };
    if narrow {
        logo(p, cell.x + (cell.w - LOGO) / 2.0, mid - LOGO - 1.0);
        p.text(&b.left, RectF { y: mid + 1.0, h: ROW_H, ..cell }, &TextStyle { size: 10.0, align: Align::Center, ..st });
        return;
    }
    let x = cell.x + GAP;
    logo(p, x, mid - LOGO / 2.0);
    let words = RectF { x: x + LOGO + GAP, y: mid - ROW_H, w: cell.w - LOGO - 3.0 * GAP, h: ROW_H };
    p.text(&b.left, words, &st);
    p.text(tr("Balance"), RectF { y: mid, ..words }, &TextStyle { color: theme.subtext, ellipsis: true, ..st });
}

/// Made-up answers for pictures and tests.
#[cfg(test)]
pub fn sample_limits() -> Vec<Limit> {
    let one = |used, minutes| Limit { used, minutes, resets: None };
    vec![one(12.0, 300), one(35.0, 10_080), one(92.0, 43_200)]
}

#[cfg(test)]
pub fn sample_balance() -> Balance {
    Balance { left: "$12.34".into(), is_empty: false }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn json(s: &str) -> Value {
        serde_json::from_str(s).unwrap()
    }

    #[test]
    fn opencodes_three_meters_are_read() {
        let v = json(
            r#"{"usage":{"rolling":{"status":"ok","percent":30,"resetsAt":"2026-12-25T14:00:00.000Z"},
                "weekly":{"status":"rate-limited","percent":100,"resetsAt":"soon"},"monthly":{"status":"ok","percent":50.5}}}"#,
        );
        let one = |used, minutes, resets| Limit { used, minutes, resets };
        assert_eq!(limits_in(&v).unwrap(), [one(30.0, 300, Some(1_798_207_200)), one(100.0, 10_080, None), one(50.5, 43_200, None)]);
        for nothing in ["{}", r#"{"usage":{}}"#, r#"{"usage":{"rolling":{"percent":"30"}}}"#] {
            assert_eq!(limits_in(&json(nothing)), None, "{nothing}");
        }
    }

    #[test]
    fn the_balance_with_something_on_it_counts() {
        let of = |available: bool, infos: &str| balance_in(&json(&format!(r#"{{"is_available":{available},"balance_infos":[{infos}]}}"#)));
        let info = |c: &str, n: &str| format!(r#"{{"currency":"{c}","total_balance":"{n}","granted_balance":"0.00","topped_up_balance":"{n}"}}"#);
        assert_eq!(of(true, &info("USD", "12.34")), Some(sample_balance()));
        assert_eq!(of(true, &[info("CNY", "0.00"), info("USD", "5.00")].join(",")).unwrap().left, "$5.00");
        assert_eq!(of(true, &info("CNY", "1234.56")).unwrap().left, "\u{A5}1235");
        assert_eq!(of(false, &info("USD", "0.00")), Some(Balance { left: "$0.00".into(), is_empty: true }));
        assert_eq!(of(true, ""), None);
        assert_eq!(balance_in(&json(r#"{"error":{"message":"no"}}"#)), None);
    }

    #[test]
    fn only_something_like_a_key_is_ever_sent() {
        let key = "sk-0123456789abcdef0123";
        assert_eq!(key_in(&format!("  {key}\r\n")), Some(key));
        for bad in ["", "sk-short", "https://opencode.ai/console/keys", "two words that are long enough", "p\u{E4}ssword-with-an-umlaut-in-it"] {
            assert_eq!(key_in(bad), None, "{bad}");
        }
        assert_eq!(key_in(&"a".repeat(257)), None);
    }

    #[test]
    fn a_key_goes_only_to_its_own_service_and_encrypted() {
        assert!(Service::OpenCode.address().starts_with("https://opencode.ai/"));
        assert!(Service::DeepSeek.address().starts_with("https://api.deepseek.com/"));
    }

    #[test]
    fn each_new_key_has_a_number_of_its_own() {
        let mut s = State::default();
        s.put(Service::OpenCode, Some("a".into()));
        let first = s.keys[0].clone().unwrap().1;
        s.put(Service::OpenCode, Some("a".into()));
        assert_ne!(s.keys[0].clone().unwrap().1, first);
        assert!(s.keys[1].is_none());
        s.put(Service::OpenCode, None);
        assert!(s.keys[0].is_none());
    }

    /// Says no without a real key: cargo test live_keys -- --ignored --nocapture
    #[test]
    #[ignore = "asks both services over the internet"]
    fn live_keys_are_refused_when_wrong() {
        for of in [Service::OpenCode, Service::DeepSeek] {
            assert_eq!(ask(of, "sk-00000000000000000000000000000000"), Err(Check::Refused), "{of:?}");
        }
    }
}
