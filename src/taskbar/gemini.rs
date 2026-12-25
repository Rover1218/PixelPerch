//! How much of its limits Gemini has used, on the dock (`[taskbar] gemini`).
//! Google gives a personal account's limits only to its own Antigravity
//! programs, and doesn't want its `agy` started again and again by others. But
//! `agy` hands them to a status line of the user's own while it runs (see
//! antigravity.google/docs/cli/statusline). So this program is put there as one,
//! under agy's own: `pixelperch.exe --agy-status` notes the limits in
//! `data\gemini.json` and ends. Nothing is asked online and no sign-in is touched.
//! A status line that is somebody else's is left alone.

use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use windows::Win32::Storage::FileSystem::GetShortPathNameW;
use windows::core::HSTRING;

use super::claude::unix;
use super::codex::{self, Limit};
use crate::config::data_dir;
use crate::events::{AppEvent, EventSender};
use crate::{kept, log, store};

const ARG: &str = "--agy-status";
/// More than agy ever says at once.
const MOST: u64 = 4 * 1024 * 1024;

/// One limit as noted: `Limit` on disk.
#[derive(Debug, PartialEq, Serialize, Deserialize)]
struct Note {
    used: f32,
    minutes: u64,
    resets: Option<i64>,
}

fn file() -> PathBuf {
    data_dir().join("gemini.json")
}

/// Whether agy started us as its status line.
pub fn is_status_line(args: &[String]) -> bool {
    args.get(1).is_some_and(|a| a == ARG)
}

/// Notes what agy says. It may come several times a second, so nothing else
/// of the app is started, and an unchanged note isn't written again.
pub fn note() {
    let mut said = Vec::new();
    let _ = std::io::stdin().take(MOST).read_to_end(&mut said);
    if let Some(notes) = serde_json::from_slice(&said).ok().and_then(|v| notes_in(&v))
        && kept::load::<Vec<Note>>(&file()) != notes
        && let Err(e) = kept::save(&file(), &notes)
    {
        log::debug(&format!("gemini: {e}"));
    }
    // An empty line of its own: agy's own line above it has the words.
    let _ = std::io::stdout().write_all(b"\n");
}

/// Gemini's five hours and week in agy's words; other makers' models have
/// limits of their own there.
fn notes_in(said: &Value) -> Option<Vec<Note>> {
    let quota = said.get("quota")?;
    let one = |(key, minutes): (&str, u64)| {
        let b = quota.get(key).filter(|b| b.get("disabled").and_then(Value::as_bool) != Some(true))?;
        let left = b.get("remaining_fraction")?.as_f64()?.clamp(0.0, 1.0);
        let used = ((1.0 - left) * 1000.0).round() as f32 / 10.0;
        Some(Note { used, minutes, resets: b.get("reset_time").and_then(Value::as_str).and_then(unix) })
    };
    let all: Vec<Note> = [("gemini-5h", 5 * 60), ("gemini-weekly", 7 * 24 * 60)].into_iter().filter_map(one).collect();
    (!all.is_empty()).then_some(all)
}

/// What a look brought.
#[derive(Clone, Debug)]
pub struct News {
    /// agy is here and has a status line, ours or another.
    is_set: bool,
    limits: Vec<Limit>,
}

#[derive(Default)]
pub struct Gemini {
    on: bool,
    is_set: bool,
    limits: Vec<Limit>,
}

impl Gemini {
    pub fn follow(&mut self, on: bool) {
        if on == self.on {
            return;
        }
        *self = Gemini { on, ..Gemini::default() };
        if !on {
            crate::net::spawn("gemini", take_out);
        }
    }

    /// Looks in the background; `AppEvent::Gemini` brings what is noted.
    pub fn look(&self, tx: &EventSender) {
        if !self.on {
            return;
        }
        let (is_set, tx) = (self.is_set, tx.clone());
        crate::net::spawn("gemini", move || {
            // Once only: whoever takes it out again by hand wants it gone.
            let is_set = is_set || put_in();
            let limits = kept::load::<Vec<Note>>(&file()).into_iter().map(|n| Limit { used: n.used, minutes: n.minutes, resets: n.resets }).collect();
            tx.send(AppEvent::Gemini(News { is_set, limits }));
        });
    }

    /// Takes what a look brought; true when the dock is to draw it.
    pub fn take(&mut self, news: News) -> bool {
        if !self.on {
            return false;
        }
        self.is_set = news.is_set;
        let is_new = news.limits != self.limits;
        self.limits = news.limits;
        is_new
    }

    /// `None` when it is off, or agy has said nothing yet.
    pub fn now(&self) -> Option<Vec<Limit>> {
        (!self.limits.is_empty()).then(|| codex::as_of_now(&self.limits))
    }

    pub fn tip(&self) -> String {
        codex::tip("Gemini", &self.now().unwrap_or_default())
    }
}

/// agy's settings, where agy has been used.
fn settings() -> Option<PathBuf> {
    let dir = Path::new(&std::env::var_os("USERPROFILE")?).join(r".gemini\antigravity-cli");
    dir.is_dir().then(|| dir.join("settings.json"))
}

/// Puts our status line into agy's settings, unless there is one. False when
/// that couldn't be done (yet).
fn put_in() -> bool {
    // Nobody outside may start the Store's copy like this.
    if store::STORE {
        return true;
    }
    let (Some(file), Some(command)) = (settings(), command()) else { return false };
    change(&file, |s| with_ours(s, &command))
}

/// Takes our status line out again, when the switch goes off or the app is removed.
pub fn take_out() {
    if let Some(file) = settings() {
        change(&file, without_ours);
    }
}

/// Writes `file` as `new` makes it, if it makes a change. False when it couldn't
/// be read or written: then it stays as it is.
fn change(file: &Path, new: impl Fn(&str) -> Result<Option<String>, serde_json::Error>) -> bool {
    let now = match std::fs::read_to_string(file) {
        Ok(s) => s,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => "{}".into(),
        Err(_) => return false,
    };
    let done = match new(&now) {
        Ok(None) => Ok(()),
        Ok(Some(text)) => kept::write_plain(file, text.as_bytes()),
        Err(e) => Err(e.into()),
    };
    done.inspect_err(|e| log::debug(&format!("gemini: agy's settings: {e}"))).is_ok()
}

/// How agy starts us, through `cmd /c`. Quotes don't come through that safely,
/// so a path with blanks goes by its short name.
fn command() -> Option<String> {
    let exe = std::env::current_exe().ok()?;
    let long = exe.to_str()?.to_string();
    let path = if is_plain(&long) { long } else { short(&long)? };
    is_plain(&path).then(|| format!("{path} {ARG}"))
}

/// Nothing in it means something to cmd.
fn is_plain(path: &str) -> bool {
    !path.contains(|c: char| c.is_whitespace() || "&()^%!\"'`,;=<>|".contains(c))
}

fn short(path: &str) -> Option<String> {
    let mut buf = [0u16; 1024];
    let n = unsafe { GetShortPathNameW(&HSTRING::from(path), Some(&mut buf)) } as usize;
    String::from_utf16(buf.get(..n)?).ok().filter(|s| !s.is_empty())
}

fn read(settings: &str) -> Result<serde_json::Map<String, Value>, serde_json::Error> {
    serde_json::from_str(settings.trim_start_matches('\u{FEFF}'))
}

fn is_ours(line: &Value) -> bool {
    line.get("command").and_then(Value::as_str).is_some_and(|c| c.ends_with(ARG))
}

/// The settings with our status line under agy's own; `None` when there is
/// nothing to change.
fn with_ours(settings: &str, command: &str) -> Result<Option<String>, serde_json::Error> {
    let mut all = read(settings)?;
    match all.get_mut("statusLine") {
        // Ours, perhaps from where the app was before.
        Some(line) if is_ours(line) => {
            if line["command"] == command {
                return Ok(None);
            }
            line["command"] = command.into();
        }
        Some(line) if !line.is_null() => return Ok(None),
        _ => {
            all.insert("statusLine".into(), json!({ "type": "command", "command": command, "stack_with_default": true }));
        }
    }
    serde_json::to_string_pretty(&all).map(Some)
}

fn without_ours(settings: &str) -> Result<Option<String>, serde_json::Error> {
    let mut all = read(settings)?;
    if !all.get("statusLine").is_some_and(is_ours) {
        return Ok(None);
    }
    all.remove("statusLine");
    serde_json::to_string_pretty(&all).map(Some)
}

/// Made-up limits for pictures and tests.
#[cfg(test)]
pub fn sample() -> Vec<Limit> {
    vec![Limit { used: 48.0, minutes: 300, resets: None }, Limit { used: 6.0, minutes: 10_080, resets: None }]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn geminis_limits_are_read_from_what_agy_says() {
        let said = json!({ "model": {}, "quota": {
            "3p-5h": { "remaining_fraction": 0.1 },
            "gemini-weekly": { "remaining_fraction": 0.9378, "reset_time": "2026-12-25T14:00:00Z", "reset_in_seconds": 560580 },
            "gemini-5h": { "remaining_fraction": 0.5, "disabled": false },
        }});
        let week = Note { used: 6.2, minutes: 10_080, resets: Some(1_798_207_200) };
        assert_eq!(notes_in(&said).unwrap(), [Note { used: 50.0, minutes: 300, resets: None }, week]);
        for nothing in [json!({}), json!({ "quota": null }), json!({ "quota": { "gemini-5h": { "remaining_fraction": 0.5, "disabled": true }, "gemini-weekly": { "remaining_amount": 5 } } })] {
            assert_eq!(notes_in(&nothing), None, "{nothing}");
        }
    }

    #[test]
    fn our_status_line_goes_in_and_out_and_the_rest_stays() {
        let before = "\u{FEFF}{ \"model\": \"x\", \"deep\": { \"a\": [1, 2.5] } }";
        let with = with_ours(before, r"C:\pp\pixelperch.exe --agy-status").unwrap().unwrap();
        let v: Value = serde_json::from_str(&with).unwrap();
        assert_eq!(v["statusLine"], json!({ "type": "command", "command": r"C:\pp\pixelperch.exe --agy-status", "stack_with_default": true }));
        assert_eq!(with_ours(&with, r"C:\pp\pixelperch.exe --agy-status").unwrap(), None, "once");
        let moved: Value = serde_json::from_str(&with_ours(&with, r"D:\pixelperch.exe --agy-status").unwrap().unwrap()).unwrap();
        assert_eq!(moved["statusLine"]["command"], r"D:\pixelperch.exe --agy-status");
        let out: Value = serde_json::from_str(&without_ours(&with).unwrap().unwrap()).unwrap();
        assert_eq!(out, json!({ "model": "x", "deep": { "a": [1, 2.5] } }));
        assert!(with_ours("{}", "x --agy-status").unwrap().is_some());
    }

    #[test]
    fn somebody_elses_status_line_and_a_damaged_file_are_left_alone() {
        let theirs = r#"{"statusLine":{"type":"command","command":"my.sh"}}"#;
        assert_eq!(with_ours(theirs, "x --agy-status").unwrap(), None);
        assert_eq!(without_ours(theirs).unwrap(), None);
        for bad in ["", "[]", "{ // mine\n }", "{\"a\":"] {
            assert!(with_ours(bad, "x --agy-status").is_err() && without_ours(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn agy_can_start_us_from_a_folder_with_blanks() {
        assert!(is_plain(r"C:\Users\PC\Desktop\PixelPerch\app\pixelperch.exe"));
        assert!(!is_plain(r"C:\Program Files (x86)\pixelperch.exe"));
        assert!(is_status_line(&["x".into(), ARG.into()]) && !is_status_line(&["x".into(), "--settings".into()]));
    }

    #[test]
    fn nothing_shows_while_it_is_off_or_nothing_is_noted() {
        let news = |limits| News { is_set: true, limits };
        let mut g = Gemini::default();
        assert!(!g.take(news(sample())) && g.now().is_none());
        g.on = true;
        assert!(!g.take(news(vec![])) && g.now().is_none() && g.tip().is_empty());
        assert!(g.take(news(sample())) && !g.take(news(sample())), "drawn once");
        assert_eq!(g.now(), Some(sample()));
    }
}
