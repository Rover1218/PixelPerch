//! Recording the screen with Bloodsnap's command line, `bsnap.exe`, when it
//! is beside PixelPerch or on PATH. Bloodsnap asks once for its own switch,
//! "Let agents capture screen and sound", before bsnap does anything.
//!
//! A recording runs for the time chosen (its most) or until it is stopped:
//! bsnap is asked to stop the way Ctrl+Break in its console does, and a
//! Bloodsnap that keeps what it filmed when stopped finishes the file and
//! prints where it is. (Stock 1.2.0 ends with "bsnap: stopped" and keeps
//! nothing.)

use std::ffi::OsString;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use windows::Win32::System::Console::{AttachConsole, CTRL_BREAK_EVENT, FreeConsole, GenerateConsoleCtrlEvent, SetConsoleCtrlHandler};
use windows::Win32::System::Threading::{CREATE_NEW_PROCESS_GROUP, CREATE_NO_WINDOW};
use windows::core::BOOL;

use super::News;
use crate::config::RecorderCfg;
use crate::events::{AppEvent, EventSender};
use crate::i18n::tr;
use crate::log;

/// Where Bloodsnap's releases are, when bsnap.exe isn't on this PC.
pub const SITE: &str = "https://github.com/navinor/bloodsnap/releases/latest";

/// One recording, as bsnap reports it when it is done.
#[derive(Clone, Debug, PartialEq)]
pub struct Saved {
    pub file: PathBuf,
    /// What it really lasted: the time chosen, or less when stopped.
    pub seconds: f32,
}

/// How a recording ended.
#[derive(Debug)]
pub enum Outcome {
    Saved(Saved),
    Failed(String),
}

/// How often the running bsnap is looked at, so that a stop ends it soon.
const LOOK: Duration = Duration::from_millis(100);
/// After being asked to stop, how long bsnap gets to finish its file.
const STOP_WAIT: Duration = Duration::from_secs(8);

/// One recording at a time; `stop` asks the running one to end and keep what
/// it has.
static BUSY: AtomicBool = AtomicBool::new(false);
static STOP: AtomicBool = AtomicBool::new(false);

/// `bsnap.exe` in the first of `dirs` that has it.
fn locate_in(dirs: impl IntoIterator<Item = PathBuf>) -> Option<PathBuf> {
    dirs.into_iter().map(|d| d.join("bsnap.exe")).find(|p| p.is_file())
}

/// Where bsnap.exe is: beside PixelPerch, or on PATH (Bloodsnap's setup adds
/// it there when asked).
pub fn locate() -> Option<PathBuf> {
    let beside = std::env::current_exe().ok().and_then(|e| e.parent().map(Path::to_path_buf));
    let on_path = std::env::var_os("PATH").map(|v| std::env::split_paths(&v).collect::<Vec<_>>()).unwrap_or_default();
    locate_in(beside.into_iter().chain(on_path))
}

/// Whether bsnap.exe is there.
pub fn available() -> bool {
    locate().is_some()
}

/// The arguments for `bsnap record`: the most time, the sound asked for, and
/// JSON so that the path of the file can be read back.
fn arguments(cfg: &RecorderCfg) -> Vec<OsString> {
    let mut a: Vec<OsString> = vec!["record".into(), "--seconds".into(), cfg.length.seconds().to_string().into()];
    if cfg.sound {
        a.push("--sound".into());
    }
    if cfg.microphone {
        a.extend(["--microphone".into(), "default".into()]);
    }
    a.push("--json".into());
    a
}

/// What bsnap printed after a recording: `{"path": "...", "seconds": 2.0, …}`.
fn parse_saved(stdout: &str) -> Option<Saved> {
    let text = stdout.trim().trim_start_matches('\u{FEFF}');
    let v: serde_json::Value = serde_json::from_str(text).ok()?;
    let file = PathBuf::from(v.get("path")?.as_str()?);
    let seconds = v.get("seconds").and_then(serde_json::Value::as_f64).unwrap_or(0.0) as f32;
    Some(Saved { file, seconds })
}

/// What to tell the user when bsnap ended with an error. Its own messages
/// about its switch and about stopping are the ones worth saying; the rest
/// goes to the log.
fn trouble(stderr: &str, stopped: bool) -> String {
    if stderr.contains("Let agents capture screen and sound") {
        tr("Turn on agent captures in Bloodsnap's settings").into()
    } else if stopped && stderr.contains("stopped") {
        tr("This Bloodsnap doesn't keep a clip when stopped").into()
    } else {
        tr("Bloodsnap couldn't record the screen").into()
    }
}

/// Set by `ask_stop`'s handler when this process sees the stop signal.
static SEEN: AtomicBool = AtomicBool::new(false);

/// Asks bsnap to end the recording now, as Ctrl+Break in its console does.
/// This process must not take the signal: it goes to every process on that
/// console, this one included while attached. The handler stays on until it
/// has seen the signal, so none arrives after the console is let go.
fn ask_stop(pid: u32) -> bool {
    unsafe extern "system" fn ignored(_: u32) -> BOOL {
        SEEN.store(true, Ordering::Relaxed);
        BOOL(1)
    }
    unsafe {
        SEEN.store(false, Ordering::Relaxed);
        let _ = FreeConsole();
        if AttachConsole(pid).is_err() {
            return false;
        }
        if SetConsoleCtrlHandler(Some(ignored), true).is_err() {
            let _ = FreeConsole();
            return false;
        }
        // In place before the signal goes out.
        std::thread::sleep(Duration::from_millis(100));
        let sent = GenerateConsoleCtrlEvent(CTRL_BREAK_EVENT, 0).is_ok();
        for _ in 0..20 {
            if SEEN.load(Ordering::Relaxed) {
                break;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        // The console tells the other processes on it too.
        std::thread::sleep(Duration::from_millis(100));
        let _ = SetConsoleCtrlHandler(Some(ignored), false);
        let _ = FreeConsole();
        sent
    }
}

/// Records for at most the time in `cfg`, or until `stop` is set; then the
/// file is finished and kept.
fn record(cfg: &RecorderCfg, stop: &AtomicBool) -> Outcome {
    let Some(program) = locate() else {
        return Outcome::Failed(tr("Bloodsnap isn't on this PC").into());
    };
    let mut run = Command::new(&program);
    run.args(arguments(cfg)).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).creation_flags(CREATE_NO_WINDOW.0 | CREATE_NEW_PROCESS_GROUP.0);
    let mut child = match run.spawn() {
        Ok(c) => c,
        Err(e) => {
            log::debug(&format!("bsnap: {e}"));
            return Outcome::Failed(tr("Bloodsnap couldn't record the screen").into());
        }
    };
    let mut stop_asked = false;
    let mut deadline: Option<Instant> = None;
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) => {
                if !stop_asked && stop.load(Ordering::Relaxed) {
                    stop_asked = true;
                    deadline = Some(Instant::now() + STOP_WAIT);
                    if !ask_stop(child.id()) {
                        let _ = child.kill();
                    }
                } else if deadline.is_some_and(|at| Instant::now() > at) {
                    // A bsnap that doesn't take the signal is ended, keeping nothing.
                    let _ = child.kill();
                    deadline = None;
                }
                std::thread::sleep(LOOK);
            }
            Err(e) => {
                log::debug(&format!("bsnap: {e}"));
                let _ = child.kill();
                let _ = child.wait();
                return Outcome::Failed(tr("Bloodsnap couldn't record the screen").into());
            }
        }
    }
    let out = match child.wait_with_output() {
        Ok(o) => o,
        Err(e) => {
            log::debug(&format!("bsnap: {e}"));
            return Outcome::Failed(tr("Bloodsnap couldn't record the screen").into());
        }
    };
    let said = String::from_utf8_lossy(&out.stderr);
    if !out.status.success() {
        log::debug(&format!("bsnap record failed ({}): {}", out.status, said.trim()));
        return Outcome::Failed(if out.status.code() == Some(1) { trouble(&said, stop_asked) } else { tr("Bloodsnap couldn't record the screen").into() });
    }
    let printed = String::from_utf8_lossy(&out.stdout);
    match parse_saved(&printed) {
        Some(saved) => Outcome::Saved(saved),
        None => {
            log::debug(&format!("bsnap record printed: {}", printed.trim()));
            Outcome::Failed(tr("Bloodsnap couldn't record the screen").into())
        }
    }
}

/// Starts a recording in the background; `News::Recorded` says how it ended.
pub fn start(cfg: RecorderCfg, tx: EventSender) {
    if BUSY.swap(true, Ordering::Relaxed) {
        return;
    }
    STOP.store(false, Ordering::Relaxed);
    let spawned = std::thread::Builder::new().name("record-screen".into()).spawn(move || {
        let outcome = record(&cfg, &STOP);
        BUSY.store(false, Ordering::Relaxed);
        tx.send(AppEvent::Tool(News::Recorded(outcome)));
    });
    if let Err(e) = spawned {
        BUSY.store(false, Ordering::Relaxed);
        log::debug(&format!("recorder thread failed: {e}"));
    }
}

/// Ends the recording that runs; what was filmed is kept.
pub fn stop() {
    if BUSY.load(Ordering::Relaxed) {
        STOP.store(true, Ordering::Relaxed);
    }
}

/// "0:42" for the time left.
pub fn clock_text(seconds: u32) -> String {
    format!("{}:{:02}", seconds / 60, seconds % 60)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::RecordLength;

    fn cfg(length: RecordLength, sound: bool, microphone: bool) -> RecorderCfg {
        RecorderCfg { length, sound, microphone, ..RecorderCfg::default() }
    }

    fn words(c: &RecorderCfg) -> Vec<String> {
        arguments(c).iter().map(|x| x.to_string_lossy().into_owned()).collect()
    }

    #[test]
    fn arguments_ask_for_the_length_json_and_the_sounds_chosen() {
        assert_eq!(words(&cfg(RecordLength::Min2, false, false)), ["record", "--seconds", "120", "--json"]);
        assert_eq!(words(&cfg(RecordLength::Sec30, true, true)), ["record", "--seconds", "30", "--sound", "--microphone", "default", "--json"]);
    }

    #[test]
    fn the_json_bsnap_prints_after_a_recording_gives_the_file_and_its_length() {
        let printed = "{\"path\":\"D:\\\\Videos\\\\Screen Recordings\\\\a.mp4\",\"width\":1920,\"height\":1080,\"seconds\":2.5}\n";
        let s = parse_saved(printed).unwrap();
        assert_eq!(s.file, PathBuf::from(r"D:\Videos\Screen Recordings\a.mp4"));
        assert_eq!(s.seconds, 2.5);
        assert!(parse_saved("not json").is_none());
        assert!(parse_saved("{\"width\":1}").is_none());
    }

    #[test]
    fn its_own_messages_are_said_plainly_and_other_errors_stay_short() {
        let off = "bsnap: Captures from the command line are off. To allow them, right-click the Bloodsnap icon, open Settings and turn on \"Let agents capture screen and sound\".";
        assert_eq!(trouble(off, false), "Turn on agent captures in Bloodsnap's settings");
        assert_eq!(trouble("bsnap: stopped", true), "This Bloodsnap doesn't keep a clip when stopped");
        assert_eq!(trouble("bsnap: stopped", false), "Bloodsnap couldn't record the screen");
        assert_eq!(trouble("something else", true), "Bloodsnap couldn't record the screen");
    }

    #[test]
    fn bsnap_is_found_in_the_first_folder_that_has_it() {
        let base = std::env::temp_dir().join(format!("np-bsnap-{}", std::process::id()));
        let (one, two) = (base.join("one"), base.join("two"));
        std::fs::create_dir_all(&two).unwrap();
        std::fs::write(two.join("bsnap.exe"), b"x").unwrap();
        assert_eq!(locate_in([one.clone(), two.clone()]), Some(two.join("bsnap.exe")));
        assert_eq!(locate_in([one]), None);
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn time_left_reads_as_minutes_and_seconds() {
        assert_eq!(clock_text(0), "0:00");
        assert_eq!(clock_text(9), "0:09");
        assert_eq!(clock_text(60), "1:00");
        assert_eq!(clock_text(125), "2:05");
    }
}
