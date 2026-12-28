//! A backup in one file (#154): the settings, notes, tasks and reminders.
//! Left out: the clipboard's history, screen time and the calendars' links,
//! which only this Windows account can read. Screen time is never kept for
//! less than before.
//!
//! Restoring never writes over files that are in use. The file is checked
//! whole, what is there now is copied to `before-restore`, and the backup
//! waits in the data folder. The next start puts it in place, once the copy
//! that asked for it is gone and before any tab has read its file. Cut off
//! in the middle, it is done again at the start after.

use std::io;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use windows::Win32::Foundation::CloseHandle;
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree};
use windows::Win32::System::Threading::{OpenProcess, PROCESS_SYNCHRONIZE, WaitForSingleObject};
use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
use windows::Win32::UI::Shell::{FOS_FORCEFILESYSTEM, FileOpenDialog, FileSaveDialog, IFileDialog, SIGDN_FILESYSPATH};
use windows::core::{HSTRING, w};

use crate::calendar::dates::Day;
use crate::calendar::remind::Reminder;
use crate::config::data_dir;
use crate::notes::Note;
use crate::screentime::watch::has_older;
use crate::settings::edit::{set_value, toml_string};
use crate::todo::Todo;
use crate::{kept, log};

const FORMAT: u32 = 1;
/// Far more than 100 notes and 300 tasks need: no backup is larger.
const MOST_BYTES: u64 = 20 * 1024 * 1024;
const ABOUT: &str = "A PixelPerch backup. Anyone who has this file can read the notes, tasks, reminders and health data in it.";

const SETTINGS: &str = "config.toml";
const NOTES: &str = "notes.json";
const TASKS: &str = "todos.json";
const REMINDERS: &str = "reminders.json";
/// Not in a backup, but its settings say how long this is kept.
const SCREEN_TIME: &str = "screentime.json";
const WATER: &str = "water.json";
const HABITS: &str = "habits.json";
const FILES: [&str; 6] = [SETTINGS, NOTES, TASKS, REMINDERS, WATER, HABITS];

/// The backup that waits for the next start.
const WAITING: &str = "restore.json";
/// What was there before each of the last restores, a folder for each.
const BEFORE: &str = "before-restore";
/// So many are kept: whoever takes the wrong file first still has their own.
const KEPT: usize = 5;
/// How long the copy that asked may take to end.
const ENDING: Duration = Duration::from_secs(10);

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Backup {
    /// For whoever opens the file in an editor.
    about: String,
    format: u32,
    version: String,
    /// The text of config.toml, comments and all.
    settings: String,
    notes: Vec<Note>,
    tasks: Vec<Todo>,
    reminders: Vec<Reminder>,
    #[serde(default)]
    water: Option<serde_json::Value>,
    #[serde(default)]
    habits: Option<serde_json::Value>,
}

#[derive(Serialize, Deserialize)]
struct Waiting {
    /// The process that asked for it.
    pid: u32,
    /// The folder in `before-restore` with what was there.
    before: String,
    backup: Backup,
}

/// Where things stand, for Settings.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum State {
    #[default]
    Idle,
    /// Windows' dialog is up.
    Choosing,
    Saved,
    /// Checked, and waits for a yes.
    Ready,
    Trouble(&'static str),
}

static STATE: Mutex<State> = Mutex::new(State::Idle);
/// The one that waits for a yes.
static CHOSEN: Mutex<Option<Backup>> = Mutex::new(None);

fn keep_chosen(b: Option<Backup>) -> Option<Backup> {
    std::mem::replace(&mut *CHOSEN.lock().unwrap_or_else(|e| e.into_inner()), b)
}

fn set(s: State) {
    *STATE.lock().unwrap_or_else(|e| e.into_inner()) = s;
}

/// For pictures of the Settings page.
#[cfg(test)]
pub fn pretend_chosen(dir: &Path) {
    keep_chosen(Some(collect(dir).unwrap()));
    set(State::Ready);
}

pub fn state() -> State {
    *STATE.lock().unwrap_or_else(|e| e.into_inner())
}

/// Drops what was chosen or said, unless a dialog is still up.
pub fn forget() {
    let mut s = STATE.lock().unwrap_or_else(|e| e.into_inner());
    if *s != State::Choosing {
        keep_chosen(None);
        *s = State::Idle;
    }
}

/// What the data folder `dir` holds now.
fn collect(dir: &Path) -> io::Result<Backup> {
    // A file that is there but can't be read must not end up as "nothing".
    fn list<T: serde::de::DeserializeOwned>(file: PathBuf) -> io::Result<Vec<T>> {
        match kept::read(&file) {
            Ok(b) => Ok(serde_json::from_slice(&b)?),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Vec::new()),
            Err(e) => Err(e),
        }
    }
    let settings = match std::fs::read_to_string(dir.join(SETTINGS)) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => String::new(),
        other => other?,
    };
    fn json_value(file: PathBuf) -> io::Result<Option<serde_json::Value>> {
        match std::fs::read(&file) {
            Ok(b) => Ok(Some(serde_json::from_slice(&b)?)),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e),
        }
    }
    Ok(Backup {
        about: ABOUT.into(),
        format: FORMAT,
        version: env!("CARGO_PKG_VERSION").into(),
        settings,
        notes: list(dir.join(NOTES))?,
        tasks: list(dir.join(TASKS))?,
        reminders: list(dir.join(REMINDERS))?,
        water: json_value(dir.join(WATER))?,
        habits: json_value(dir.join(HABITS))?,
    })
}

/// A backup as read from a file: whole and understood, or not at all.
fn parse(bytes: &[u8]) -> Option<Backup> {
    let b: Backup = serde_json::from_slice(bytes).map_err(|e| log::debug(&format!("backup: {e}"))).ok()?;
    let good = b.format == FORMAT && crate::config::parse(&b.settings).map_err(|e| log::debug(&format!("backup: {e}"))).is_ok();
    good.then_some(b)
}

fn read_backup(file: &Path) -> Option<Backup> {
    let size = std::fs::metadata(file).ok()?.len();
    if size > MOST_BYTES {
        return None;
    }
    parse(&std::fs::read(file).ok()?)
}

/// Keeps what is there now and leaves the backup for the next start.
fn stage(dir: &Path, backup: Backup, pid: u32) -> io::Result<()> {
    let all = dir.join(BEFORE);
    std::fs::create_dir_all(&all)?;
    // Their names are numbers that only grow, so the newest is the largest.
    let mut names = numbered(&all);
    let before = names.last().map_or(1, |n| n + 1);
    let folder = all.join(before.to_string());
    std::fs::create_dir(&folder)?;
    for name in FILES {
        copy_or_remove(&dir.join(name), &folder.join(name))?;
    }
    kept::save(&dir.join(WAITING), &Waiting { pid, before: before.to_string(), backup })?;
    names.push(before);
    for old in &names[..names.len().saturating_sub(KEPT)] {
        let _ = std::fs::remove_dir_all(all.join(old.to_string()));
    }
    Ok(())
}

/// The folders we made in `dir`, the oldest first; nothing else in it.
fn numbered(dir: &Path) -> Vec<u32> {
    let mut all: Vec<u32> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| e.file_name().to_str()?.parse().ok())
        .collect();
    all.sort_unstable();
    all
}

/// `to` becomes what `from` is, also when that is nothing.
fn copy_or_remove(from: &Path, to: &Path) -> io::Result<()> {
    let gone = |r: io::Result<()>| match r {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        other => other,
    };
    if from.exists() { std::fs::copy(from, to).map(drop) } else { gone(std::fs::remove_file(to)) }
}

/// The backup's settings, with screen time kept no shorter than now: it isn't
/// in the backup, and days that go don't come back.
fn settings_for(dir: &Path, backup: &str) -> io::Result<String> {
    // With a mistake in it, the longest: what was chosen isn't known.
    let (now, _, mistake) = crate::app::load_config(&dir.join(SETTINGS));
    let keep = now.screentime.keep;
    let Ok(mut want) = crate::config::parse(backup) else { return Ok(backup.into()) };
    // Nobody gets a longer time by a mistake when there are no older days.
    if want.screentime.keep.days() >= keep.days() || (mistake.is_some() && !has_older(&dir.join(SCREEN_TIME), Day::today().number())) {
        return Ok(backup.into());
    }
    want.screentime.keep = keep;
    let text = set_value(backup, "screentime", "keep", &toml_string(keep.name()));
    if crate::config::parse(&text) == Ok(want) {
        return Ok(text);
    }
    // Written in another way by hand, another place was changed, or the table
    // is in it twice now. Written anew it loses its comments, but no setting.
    let mut all: toml::Table = toml::from_str(backup).map_err(io::Error::other)?;
    if let toml::Value::Table(t) = all.entry("screentime").or_insert_with(|| toml::Table::new().into()) {
        t.insert("keep".into(), keep.name().into());
    }
    Ok(all.to_string())
}

fn put(dir: &Path, b: &Backup) -> io::Result<()> {
    let settings = settings_for(dir, &b.settings)?;
    kept::save(&dir.join(NOTES), &b.notes)?;
    kept::save(&dir.join(TASKS), &b.tasks)?;
    kept::save(&dir.join(REMINDERS), &b.reminders)?;
    // Only overwrite health files when the backup actually contains them.
    // Old backups (pre-Health) don't carry these fields.
    if let Some(v) = &b.water { kept::write_plain(&dir.join(WATER), &serde_json::to_vec_pretty(v)?)?; }
    if let Some(v) = &b.habits { kept::write_plain(&dir.join(HABITS), &serde_json::to_vec_pretty(v)?)?; }
    kept::write_plain(&dir.join(SETTINGS), settings.as_bytes())
}

/// At the start: puts a waiting backup in place.
pub fn finish() {
    finish_in(&data_dir());
}

/// True when there was one.
fn finish_in(dir: &Path) -> bool {
    let file = dir.join(WAITING);
    if !file.exists() {
        return false;
    }
    let waiting = kept::read(&file).ok().and_then(|b| serde_json::from_slice::<Waiting>(&b).ok());
    let done = waiting.is_some_and(|w| {
        // It may still write its own notes as it goes.
        wait_for_end(w.pid);
        // Validate before applying (guards cross-version staged archives).
        if w.backup.format != FORMAT || crate::config::parse(&w.backup.settings).is_err() {
            log::debug("backup: staged backup is invalid for this version");
            return false;
        }
        match put(dir, &w.backup) {
            Ok(()) => true,
            Err(e) => {
                log::debug(&format!("restoring failed: {e}"));
                // Never half of each.
                for name in FILES {
                    if let Err(e) = copy_or_remove(&dir.join(BEFORE).join(&w.before).join(name), &dir.join(name)) {
                        log::debug(&format!("{name} couldn't be put back: {e}"));
                    }
                }
                false
            }
        }
    });
    if let Err(e) = std::fs::remove_file(&file) {
        log::debug(&format!("the waiting backup stays: {e}"));
    }
    done
}

fn wait_for_end(pid: u32) {
    unsafe {
        // Gone already when it can't be opened.
        if let Ok(process) = OpenProcess(PROCESS_SYNCHRONIZE, false, pid) {
            WaitForSingleObject(process, ENDING.as_millis() as u32);
            let _ = CloseHandle(process);
        }
    }
}

/// From Settings: asks where to, and saves.
pub fn export() {
    on_thread(|| {
        let Some(to) = pick(true) else { return State::Idle };
        let saved = collect(&data_dir()).and_then(|b| kept::write_plain(&to, &serde_json::to_vec_pretty(&b)?));
        match saved {
            Ok(()) => State::Saved,
            Err(e) => {
                log::debug(&format!("backup: {e}"));
                State::Trouble(k!("The backup couldn't be saved."))
            }
        }
    });
}

/// From Settings: asks which file, and checks it. Nothing changes yet.
pub fn choose() {
    on_thread(|| {
        let Some(from) = pick(false) else { return State::Idle };
        match read_backup(&from) {
            Some(b) => {
                keep_chosen(Some(b));
                State::Ready
            }
            None => State::Trouble(k!("This is no PixelPerch backup, or it is damaged.")),
        }
    });
}

/// The user said yes. True: the app is to start again now.
pub fn restore() -> bool {
    let Some(b) = keep_chosen(None) else { return false };
    match stage(&data_dir(), b, std::process::id()) {
        Ok(()) => {
            set(State::Idle);
            true
        }
        Err(e) => {
            log::debug(&format!("backup: {e}"));
            set(State::Trouble(k!("The backup couldn't be restored. Nothing was changed.")));
            false
        }
    }
}

/// Windows' dialogs run on a thread of their own: the island goes on.
fn on_thread(work: impl FnOnce() -> State + Send + 'static) {
    if state() == State::Choosing {
        return;
    }
    set(State::Choosing);
    let spawned = std::thread::Builder::new().name("backup".into()).spawn(move || {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        }
        set(work());
    });
    if let Err(e) = spawned {
        log::debug(&format!("backup thread failed: {e}"));
        set(State::Idle);
    }
}

/// The file picked in Windows' dialog; None when it was closed.
fn pick(save: bool) -> Option<PathBuf> {
    let ask = || -> windows::core::Result<PathBuf> {
        unsafe {
            let which = if save { &FileSaveDialog } else { &FileOpenDialog };
            let dialog: IFileDialog = CoCreateInstance(which, None, CLSCTX_INPROC_SERVER)?;
            dialog.SetOptions(dialog.GetOptions()? | FOS_FORCEFILESYSTEM)?;
            dialog.SetFileTypes(&[COMDLG_FILTERSPEC { pszName: w!("PixelPerch"), pszSpec: w!("*.pixelperch") }])?;
            dialog.SetDefaultExtension(w!("pixelperch"))?;
            if save {
                let t = windows::Win32::System::SystemInformation::GetLocalTime();
                dialog.SetFileName(&HSTRING::from(format!("PixelPerch {:04}-{:02}-{:02}", t.wYear, t.wMonth, t.wDay)))?;
            }
            // Fails too when it is closed without a choice.
            dialog.Show(None)?;
            let p = dialog.GetResult()?.GetDisplayName(SIGDN_FILESYSPATH)?;
            let path = PathBuf::from(p.to_string().unwrap_or_default());
            CoTaskMemFree(Some(p.0 as *const _));
            Ok(path)
        }
    };
    ask().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("pixelperch-backup-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn fill(dir: &Path, settings: &str, note: &str) {
        std::fs::write(dir.join(SETTINGS), settings).unwrap();
        kept::save(&dir.join(NOTES), &[Note { text: note.into(), at_ms: 5 }]).unwrap();
        kept::save(&dir.join(TASKS), &[Todo { text: "rent".into(), due: Some(9), done: false, added_ms: 1 }]).unwrap();
    }

    /// No process has this id: they are multiples of four.
    const NOBODY: u32 = 3;

    #[test]
    fn a_backup_comes_back_on_another_pc_as_it_was() {
        let (old, new) = (folder("old"), folder("new"));
        fill(&old, "# mine\ntheme = \"black\"\n", "চা");
        kept::save(&old.join(REMINDERS), &[Reminder { what: "tea".into(), at: 7, said: false, seen: false }]).unwrap();
        let file = serde_json::to_vec_pretty(&collect(&old).unwrap()).unwrap();
        assert!(String::from_utf8_lossy(&file).contains("Anyone who has this file can read"));

        stage(&new, parse(&file).unwrap(), NOBODY).unwrap();
        assert!(!new.join(NOTES).exists(), "nothing changes before the next start");
        assert!(finish_in(&new));
        assert_eq!(collect(&new).unwrap(), collect(&old).unwrap());
        assert_eq!(std::fs::read_to_string(new.join(SETTINGS)).unwrap(), "# mine\ntheme = \"black\"\n");
        assert!(!finish_in(&new), "only once");
        [old, new].iter().for_each(|d| std::fs::remove_dir_all(d).unwrap());
    }

    #[test]
    fn what_was_there_is_kept_beside_it() {
        let (a, b) = (folder("a"), folder("b"));
        fill(&a, "theme = \"black\"", "new");
        fill(&b, "theme = \"glass\"", "old");
        stage(&b, collect(&a).unwrap(), NOBODY).unwrap();
        assert!(finish_in(&b));
        assert_eq!(collect(&b).unwrap().notes[0].text, "new");
        assert_eq!(collect(&b.join(BEFORE).join("1")).unwrap().notes[0].text, "old");
        [a, b].iter().for_each(|d| std::fs::remove_dir_all(d).unwrap());
    }

    #[test]
    fn a_restore_never_shortens_how_long_screen_time_is_kept() {
        let (old, d) = (folder("keep-old"), folder("keep-now"));
        let restored = |backup: &str, now: &str| {
            fill(&old, backup, "new");
            fill(&d, now, "old");
            stage(&d, collect(&old).unwrap(), NOBODY).unwrap();
            let done = finish_in(&d);
            (done, std::fs::read_to_string(d.join(SETTINGS)).unwrap())
        };
        let (year, two) = ("[screentime]\nkeep = \"1 year\"\n", "[screentime]\nkeep = \"2 years\"\n");
        assert_eq!(restored("# mine\ntheme = \"black\"\n", year), (true, format!("# mine\ntheme = \"black\"\n\n{year}")));
        assert_eq!(restored(year, two), (true, two.into()));
        assert_eq!(restored(two, year), (true, two.into()), "the backup's is longer");
        // A mistake now: what was chosen isn't known, but older days show it was longer.
        let mistake = "[screentime]\nkeep = \"1 year\"\nno_such_key = 1\n";
        assert_eq!(restored("", mistake), (true, String::new()));
        // They may be among the last days, too.
        std::fs::write(d.join(SCREEN_TIME), "{").unwrap();
        assert_eq!(restored("", mistake), (true, two.into()));
        std::fs::remove_file(d.join(SCREEN_TIME)).unwrap();
        std::fs::write(d.join("screentime-older.json"), "{}").unwrap();
        assert_eq!(restored("", mistake), (true, two.into()));
        // Written by hand so that the key can't be changed in its place.
        for by_hand in ["screentime = { keep = \"3 months\" }", "screentime.keep = \"3 months\"", "\u{feff}[screentime]\nkeep = \"3 months\"", ""] {
            // A text that looks like it, too.
            let whole = format!("{by_hand}\n[general]\nlanguage = \"de\"\nfixed_monitor = '''\n[screentime]\nkeep = \"3 months\"\n'''\n[island]\nhover_delay_ms = 400\n");
            let mut want = crate::config::parse(&whole).unwrap();
            want.screentime.keep = crate::config::KeepTime::OneYear;
            let (done, text) = restored(&whole, year);
            assert!(done, "{by_hand}");
            assert_eq!(crate::config::parse(&text), Ok(want), "{text}");
        }
        [old, d].iter().for_each(|d| std::fs::remove_dir_all(d).unwrap());
    }

    #[test]
    fn taking_the_wrong_file_first_loses_nothing() {
        let (wrong, d) = (folder("wrong"), folder("own"));
        fill(&wrong, "", "wrong");
        fill(&d, "", "own");
        for _ in 0..3 {
            stage(&d, collect(&wrong).unwrap(), NOBODY).unwrap();
            assert!(finish_in(&d));
        }
        assert_eq!(collect(&d.join(BEFORE).join("1")).unwrap().notes[0].text, "own");
        std::fs::write(d.join(BEFORE).join("mine.txt"), "x").unwrap();
        for _ in 0..4 {
            stage(&d, collect(&wrong).unwrap(), NOBODY).unwrap();
        }
        assert_eq!(numbered(&d.join(BEFORE)), [3, 4, 5, 6, 7], "but they don't pile up");
        assert!(d.join(BEFORE).join("mine.txt").exists());
        [wrong, d].iter().for_each(|d| std::fs::remove_dir_all(d).unwrap());
    }

    #[test]
    fn a_restore_that_cant_be_finished_puts_everything_back() {
        let (a, b) = (folder("full"), folder("blocked"));
        fill(&a, "theme = \"black\"", "new");
        fill(&b, "theme = \"glass\"", "old");
        stage(&b, collect(&a).unwrap(), NOBODY).unwrap();
        // The settings come last; a folder in their way stops them.
        std::fs::create_dir(b.join("config.toml.tmp")).unwrap();
        assert!(!finish_in(&b));
        let now = collect(&b).unwrap();
        assert_eq!((now.settings.as_str(), now.notes[0].text.as_str()), ("theme = \"glass\"", "old"));
        assert!(!b.join(WAITING).exists(), "it isn't tried for ever");
        [a, b].iter().for_each(|d| std::fs::remove_dir_all(d).unwrap());
    }

    #[test]
    fn a_file_that_isnt_a_whole_backup_is_refused() {
        let d = folder("bad");
        fill(&d, "theme = \"black\"", "x");
        let good = collect(&d).unwrap();
        let as_file = |b: &Backup| serde_json::to_vec(b).unwrap();
        assert!(parse(&as_file(&good)).is_some());
        assert!(parse(b"").is_none() && parse(b"{}").is_none() && parse(b"[1]").is_none());
        let whole = as_file(&good);
        assert!(parse(&whole[..whole.len() - 5]).is_none(), "cut off");
        assert!(parse(&as_file(&Backup { settings: "theme = ".into(), ..good.clone() })).is_none(), "settings that can't be read");
        assert!(parse(&as_file(&Backup { format: 2, ..good })).is_none(), "from a later version");
        std::fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn a_damaged_file_stops_the_export_instead_of_going_missing_in_it() {
        let d = folder("damaged");
        std::fs::write(d.join(NOTES), "[{\"te").unwrap();
        assert!(collect(&d).is_err());
        std::fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn a_pc_without_any_files_has_an_empty_backup() {
        let d = folder("empty");
        let b = collect(&d).unwrap();
        assert!(b.settings.is_empty() && b.notes.is_empty() && b.tasks.is_empty() && b.reminders.is_empty());
        assert_eq!(parse(&serde_json::to_vec(&b).unwrap()), Some(b));
        std::fs::remove_dir_all(d).unwrap();
    }
}
