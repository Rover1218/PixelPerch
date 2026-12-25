//! How much of its limits Claude has used, on the dock (`[taskbar] claude`).
//! Claude Code keeps no file of it, so Claude Code itself is asked, with its
//! own `/usage` command: it signs in by itself, no message is sent to Claude and
//! nothing of the limits is used up. We never read or pass on its sign-in.
//! The answer counts for the whole account, wherever Claude was used.

use std::io::Read;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::Duration;

use serde_json::Value;
use windows::Win32::System::Threading::CREATE_NO_WINDOW;

use super::asked::Asked;
use super::codex::{self, Limit};
use crate::calendar::dates::Day;
use crate::events::{AppEvent, EventSender};

/// A click opens Claude's own page about it.
pub const PAGE: &str = "https://claude.ai/settings/usage";

/// Claude Code answers in a second or two; one that hangs is ended.
const PATIENCE: Duration = Duration::from_secs(60);

/// Only its built-in parts (no hooks, plugins or servers of the user's), and
/// no session is kept of it.
const ASK: [&str; 7] = ["-p", "/usage", "--safe-mode", "--no-session-persistence", "--output-format", "stream-json", "--verbose"];

/// The limits, or `None` when there was no answer.
pub type News = Option<Vec<Limit>>;

#[derive(Default)]
pub struct Claude(Asked<Vec<Limit>>);

impl Claude {
    pub fn follow(&mut self, on: bool) {
        self.0.follow(on.then_some(0));
    }

    /// Asks in the background; `AppEvent::Claude` brings the answer.
    pub fn ask_if_due(&mut self, tx: &EventSender) {
        if !self.0.ask_now() {
            return;
        }
        let tx = tx.clone();
        crate::net::spawn("claude", move || {
            tx.send(AppEvent::Claude(program().and_then(|p| ask(&p)).and_then(|said| limits_in(&said))));
        });
    }

    /// Takes an answer; true when the dock is to draw it.
    pub fn take(&mut self, news: News) -> bool {
        self.0.take(news)
    }

    /// `None` when it is off, or nothing is known.
    pub fn now(&self) -> Option<Vec<Limit>> {
        self.0.now().map(|l| codex::as_of_now(l))
    }

    /// "Claude  5h: 31% used, resets 24 Dec 21:30"
    pub fn tip(&self) -> String {
        codex::tip("Claude", &self.now().unwrap_or_default())
    }
}

/// Claude Code's program: where its installer puts it, else on the PATH, where
/// npm has it in a folder of its own.
fn program() -> Option<PathBuf> {
    let own = std::env::var_os("USERPROFILE").map(|h| Path::new(&h).join(r".local\bin"));
    let path = std::env::var_os("PATH").unwrap_or_default();
    find(own.into_iter().chain(std::env::split_paths(&path)))
}

fn find(dirs: impl Iterator<Item = PathBuf>) -> Option<PathBuf> {
    // Never beside whatever folder we were started in.
    dirs.filter(|d| d.is_absolute())
        .flat_map(|d| ["claude.exe", r"node_modules\@anthropic-ai\claude-code\bin\claude.exe"].map(|f| d.join(f)))
        .find(|p| p.is_file())
}

/// Everything it says to `/usage`.
fn ask(program: &Path) -> Option<String> {
    let mut child = Command::new(program)
        .args(ASK)
        // Updating itself is not what it is started for.
        .env("DISABLE_AUTOUPDATER", "1")
        .current_dir(std::env::temp_dir())
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW.0)
        .spawn()
        .inspect_err(|e| crate::log::debug(&format!("claude: {e}")))
        .ok()?;
    let mut out = child.stdout.take()?;
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let mut said = Vec::new();
        let _ = out.read_to_end(&mut said);
        let _ = tx.send(said);
    });
    let said = rx.recv_timeout(PATIENCE).ok();
    if said.is_none() {
        let _ = child.kill();
    }
    let _ = child.wait();
    said.map(|s| String::from_utf8_lossy(&s).into_owned())
}

/// The limits in its report (`SDKUsageReport` in Claude's Agent SDK): the five
/// hours' and the week's. Those of single models are left out.
fn limits_in(said: &str) -> Option<Vec<Limit>> {
    let report = said
        .lines()
        .filter(|l| l.contains("\"usage_report\""))
        .find_map(|l| serde_json::from_str::<Value>(l).ok()?.get("usage_report").cloned())?;
    let rows = report.get("rate_limits")?.get("limits")?.as_array()?;
    let one = |(kind, minutes): (&str, u64)| {
        let row = rows.iter().find(|r| r.get("kind").and_then(Value::as_str) == Some(kind))?;
        let used = row.get("percent")?.as_f64()?.clamp(0.0, 100.0) as f32;
        Some(Limit { used, minutes, resets: row.get("resets_at").and_then(Value::as_str).and_then(unix) })
    };
    let all: Vec<Limit> = [("session", 5 * 60), ("weekly_all", 7 * 24 * 60)].into_iter().filter_map(one).collect();
    (!all.is_empty()).then_some(all)
}

/// "2026-12-25T14:00:00.123+00:00" or "…Z" as seconds since 1970.
pub fn unix(iso: &str) -> Option<i64> {
    let number = |from: usize, to: usize| iso.get(from..to)?.parse::<i64>().ok();
    let day = Day { year: number(0, 4)? as i32, month: number(5, 7)? as u8, day: number(8, 10)? as u8 };
    let clock = number(11, 13)? * 3600 + number(14, 16)? * 60 + number(17, 19)?;
    let zone = iso.get(19..)?.trim_start_matches(|c: char| c == '.' || c.is_ascii_digit());
    let ahead = match zone.as_bytes().first()? {
        b'Z' => 0,
        sign @ (b'+' | b'-') => {
            let part = |from: usize, to: usize| zone.get(from..to)?.parse::<i64>().ok();
            (part(1, 3)? * 3600 + part(4, 6)? * 60) * if *sign == b'-' { -1 } else { 1 }
        }
        _ => return None,
    };
    Some(day.number() * 86_400 + clock - ahead)
}

/// Made-up limits for pictures and tests.
#[cfg(test)]
pub fn sample() -> Vec<Limit> {
    vec![Limit { used: 42.0, minutes: 300, resets: None }, Limit { used: 18.0, minutes: 10_080, resets: None }]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn said(rate_limits: &str) -> String {
        format!(
            "{}\n{}\n{}\n",
            r#"{"type":"system","subtype":"init","slash_commands":["usage"]}"#,
            format_args!(r#"{{"type":"assistant","message":{{"content":[]}},"usage_report":{{"session":{{}},"rate_limits":{rate_limits}}}}}"#),
            r#"{"type":"result","subtype":"success","result":"Current session: 42% used"}"#
        )
    }

    fn row(kind: &str, percent: f32, resets: &str) -> String {
        format!(r#"{{"kind":"{kind}","group":"x","percent":{percent},"resets_at":{resets},"severity":"normal","is_active":false}}"#)
    }

    #[test]
    fn the_five_hours_and_the_week_are_read_from_the_report() {
        let rows = [
            row("weekly_scoped", 99.0, "null"),
            row("weekly_all", 18.0, "null"),
            row("session", 42.5, "\"2026-12-25T14:00:00.5+00:00\""),
        ];
        let all = limits_in(&said(&format!(r#"{{"limits":[{}]}}"#, rows.join(",")))).unwrap();
        assert_eq!(all, [Limit { used: 42.5, minutes: 300, resets: Some(1_798_207_200) }, Limit { used: 18.0, minutes: 10_080, resets: None }]);
    }

    #[test]
    fn an_answer_without_limits_is_none() {
        for nothing in ["null", r#"{"limits":null}"#, r#"{"limits":[]}"#] {
            assert_eq!(limits_in(&said(nothing)), None, "{nothing}");
        }
        // Too old for a report, or not signed in.
        assert_eq!(limits_in(r#"{"type":"result","result":"Total cost: $0.00"}"#), None);
        assert_eq!(limits_in("{\"usage_report\": cut off"), None);
    }

    #[test]
    fn times_are_read_in_any_zone() {
        assert_eq!(unix("1970-01-01T00:00:00Z"), Some(0));
        assert_eq!(unix("2026-12-25T14:00:00Z"), Some(1_798_207_200));
        assert_eq!(unix("2026-12-25T17:00:00.123456+03:00"), Some(1_798_207_200));
        assert_eq!(unix("2026-12-25T08:30:00-05:30"), Some(1_798_207_200));
        for bad in ["", "tomorrow", "2026-12-25", "2026-12-25T14:00:00", "2026-12-25T14:00:00+"] {
            assert_eq!(unix(bad), None, "{bad}");
        }
    }

    #[test]
    fn the_program_is_found_as_installed_by_itself_or_by_npm() {
        let dir = std::env::temp_dir().join(format!("pixelperch-claude-{}", std::process::id()));
        let (own, npm) = (dir.join("own"), dir.join("npm"));
        let deep = npm.join(r"node_modules\@anthropic-ai\claude-code\bin");
        std::fs::create_dir_all(&own).unwrap();
        std::fs::create_dir_all(&deep).unwrap();
        let dirs = || [PathBuf::from("relative"), own.clone(), npm.clone()].into_iter();
        assert_eq!(find(dirs()), None);
        std::fs::write(deep.join("claude.exe"), "").unwrap();
        assert_eq!(find(dirs()), Some(deep.join("claude.exe")));
        std::fs::write(own.join("claude.exe"), "").unwrap();
        assert_eq!(find(dirs()), Some(own.join("claude.exe")));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Asks this PC's Claude Code: cargo test live_claude -- --ignored --nocapture
    #[test]
    #[ignore = "starts Claude Code on this PC"]
    fn live_claude_limits() {
        let t = std::time::Instant::now();
        let program = program();
        println!("Claude Code found: {}", program.is_some());
        let said = program.and_then(|p| ask(&p));
        println!("it answered: {}, with a report: {}", said.is_some(), said.as_ref().is_some_and(|s| s.contains("\"usage_report\"")));
        println!("{:?} in {:?}", said.and_then(|s| limits_in(&s)), t.elapsed());
    }
}
