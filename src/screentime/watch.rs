//! Looks every few seconds which app is in front and whether anyone is
//! there, on a thread of its own.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};
use windows::Win32::System::Power::{CallNtPowerInformation, ES_DISPLAY_REQUIRED, SystemExecutionState};
use windows::Win32::System::SystemInformation::{GetTickCount, GetTickCount64};
use windows::Win32::UI::Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO};
use windows::Win32::UI::WindowsAndMessaging::{GA_ROOTOWNER, GetAncestor, GetForegroundWindow, GetWindowThreadProcessId};

use super::{App, Icon, Log, News, RECENT, too_old};
use crate::calendar::dates::Day;
use crate::config::KeepTime;
use crate::events::{AppEvent, EventSender};
use crate::taskbar::icons::icon_pixels;
use crate::taskbar::winwatch::{class_of, process_of};
use crate::taskmgr::calc::display_fallback;
use crate::taskmgr::sys::{ProcReader, exe_path, file_description};
use crate::{kept, log, net};

const EVERY: Duration = Duration::from_secs(5);
/// What runs behind the front is looked for at every so many looks.
const LOOKS: u32 = 6;
/// A longer gap was sleep, not use.
const MOST_MS: u64 = 10_000;
/// Nobody is there after this long without keys or mouse, unless something
/// plays.
const AWAY_MS: u32 = 2 * 60_000;
const SAVE_MS: u64 = 60_000;
/// Days are sorted once the date has been the same for so long: Windows may
/// still have to put the clock right after a start.
const SETTLED_MS: u64 = 10 * 60_000;
const DAY_MS: u64 = 24 * 60 * 60_000;
/// Icons read within so long come together: each time, the tab is drawn anew.
const TOGETHER: Duration = Duration::from_millis(250);
/// Read at this size and drawn smaller.
const ICON_PX: i32 = 64;

/// Days that are kept, with today (`[screentime] keep`).
static KEEP: AtomicI64 = AtomicI64::new(KeepTime::TwoYears.days());

/// Taken up at the next start or when the next day begins: whoever only tries
/// the choices in Settings loses nothing.
pub fn set_keep(days: i64) {
    KEEP.store(days, Ordering::Relaxed);
}

fn keep() -> i64 {
    KEEP.load(Ordering::Relaxed)
}

/// Windows' own surfaces, and the lock screen: no app is used.
const NOT_APPS: [&str; 8] = [
    "lockapp.exe",
    "logonui.exe",
    "searchhost.exe",
    "searchapp.exe",
    "startmenuexperiencehost.exe",
    "shellexperiencehost.exe",
    "textinputhost.exe",
    "screenclippinghost.exe",
];
/// Explorer's folders; its other windows are the desktop and the taskbar.
const FOLDERS: [&str; 2] = ["CabinetWClass", "ExploreWClass"];

#[derive(Default)]
struct State {
    /// The last days; those before them are only in their file.
    log: Log,
    /// The first of the older days.
    older_from: Option<i64>,
    /// How often everything was cleared: what was read before doesn't count.
    cleared: u32,
    /// Cleared, but the file of the older days could not be deleted yet.
    leftover: bool,
    off: bool,
    dirty: bool,
    saved_at: u64,
}

/// The counting; it ends when this is dropped.
pub struct Counter {
    state: Arc<Mutex<State>>,
    file: PathBuf,
}

fn locked(state: &Mutex<State>) -> MutexGuard<'_, State> {
    state.lock().unwrap_or_else(PoisonError::into_inner)
}

fn save(s: &mut State, file: &Path) {
    if !s.dirty {
        return;
    }
    s.saved_at = unsafe { GetTickCount64() };
    match kept::save(file, &s.log) {
        Ok(()) => s.dirty = false,
        Err(e) => log::debug(&format!("keeping the screen time failed: {e}")),
    }
}

/// The file of the days before the last ones, beside `file`.
fn older_file(file: &Path) -> PathBuf {
    let name = file.file_stem().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    file.with_file_name(format!("{name}-older.json"))
}

/// The older days. An error only when the file is there but can't be read
/// just now: writing it anew would lose them. (One that is damaged, or
/// another account's, is put aside by `kept`.)
fn load_older(file: &Path) -> io::Result<Log> {
    match kept::read(file) {
        Err(e) if !matches!(e.kind(), io::ErrorKind::NotFound | io::ErrorKind::Other) => Err(e),
        // Not read twice: the second time may fail.
        Ok(bytes) => Ok(serde_json::from_slice(&bytes).unwrap_or_else(|_| kept::load(file))),
        Err(_) => Ok(kept::load(file)),
    }
}

/// Whether `file` is gone.
fn delete(file: &Path) -> bool {
    match std::fs::remove_file(file) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => {
            log::debug(&format!("deleting {} failed: {e}", file.display()));
            false
        }
        _ => true,
    }
}

/// Tries again what clearing could not delete.
fn delete_leftover(s: &mut State, file: &Path) {
    if s.leftover {
        s.leftover = !delete(&older_file(file));
    }
}

/// Finds the first of the older days, for the tab's arrows.
fn look_back(state: &Mutex<State>, file: &Path, today: i64) -> io::Result<()> {
    let cleared = locked(state).cleared;
    let first = load_older(&older_file(file))?.first(today, keep());
    let mut s = locked(state);
    if s.cleared == cleared {
        s.older_from = first;
    }
    Ok(())
}

/// Puts the days that aren't among the last ones any more into their own
/// file, and forgets those that were kept for `keep` days. The file comes
/// first: cut off in between, a day is in both, and counts once. Days that a
/// wrong date had put there come back.
fn sort_out(state: &Mutex<State>, file: &Path, today: i64, keep: i64) -> io::Result<()> {
    let to = older_file(file);
    let cleared = {
        let mut s = locked(state);
        delete_leftover(&mut s, file);
        if s.leftover {
            return Ok(());
        }
        s.cleared
    };
    let mut older = load_older(&to)?;
    let (mut going, moved, mut all) = {
        let s = locked(state);
        let going = too_old(&s.log.numbers(), today, RECENT, 2 * RECENT as usize);
        let moved = s.log.part(&going);
        (going, moved, s.log.numbers())
    };
    older.join(moved);
    let had = older.numbers();
    all.extend(&had);
    let gone = too_old(&all, today, keep, keep as usize);
    older.remove(&gone);
    let left = older.numbers();
    if left.is_empty() {
        delete(&to);
    } else if !going.is_empty() || left != had {
        kept::save(&to, &older)?;
    }
    let back = older.part(&left.range(today - RECENT + 1..=today).copied().collect());
    let mut s = locked(state);
    if s.cleared != cleared {
        // Cleared meanwhile: what was written is no more.
        s.leftover = !delete(&to);
        return Ok(());
    }
    // The last days too: with few of them, some are older than wanted.
    going.extend(gone);
    if !going.is_disjoint(&s.log.numbers()) {
        s.log.remove(&going);
        s.dirty = true;
    }
    if back != Log::default() {
        s.log.join(back);
        s.dirty = true;
    }
    s.older_from = older.first(today, keep);
    Ok(())
}

impl Counter {
    pub fn start(file: PathBuf) -> Counter {
        let log: Log = kept::load(&file);
        let state = Arc::new(Mutex::new(State { log, saved_at: unsafe { GetTickCount64() }, ..State::default() }));
        let (shared, to) = (state.clone(), file.clone());
        net::spawn("screen-time", move || run(&shared, &to));
        Counter { state, file }
    }

    /// The last days, and the first day of all that are kept.
    pub fn log(&self, today: i64) -> (Log, Option<i64>) {
        let s = locked(&self.state);
        let first = s.log.first(today, keep()).into_iter().chain(s.older_from).min();
        (s.log.clone(), first.map(|d| d.max(today - keep() + 1)))
    }

    /// Reads the older days on a thread of its own; they come as an event.
    pub fn read_older(&self, tx: EventSender) {
        let file = older_file(&self.file);
        let cleared = locked(&self.state).leftover;
        net::spawn("older-screen-time", move || {
            let read = if cleared { Ok(Log::default()) } else { load_older(&file) };
            let older = read.unwrap_or_else(|e| {
                log::debug(&format!("reading older screen time failed: {e}"));
                Log::default()
            });
            tx.send(AppEvent::ScreenTime(News::Older(Arc::new(older))));
        });
    }

    pub fn clear(&self) {
        let mut s = locked(&self.state);
        s.log = Log::default();
        s.older_from = None;
        s.cleared += 1;
        s.dirty = true;
        s.leftover = true;
        delete_leftover(&mut s, &self.file);
        save(&mut s, &self.file);
    }
}

/// Reads the icons of these apps (name, program) on a thread of its own: a
/// program of long ago may be on a drive that takes seconds to say it's gone.
pub fn read_icons(apps: Vec<(String, String)>, tx: EventSender) {
    let spawned = std::thread::Builder::new().name("screen-time-icons".into()).spawn(move || {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        }
        let (mut icons, mut sent) = (Vec::new(), Instant::now());
        for (name, exe) in apps {
            if !icons.is_empty() && sent.elapsed() >= TOGETHER {
                tx.send(AppEvent::ScreenTime(News::Icons(std::mem::take(&mut icons))));
                sent = Instant::now();
            }
            if let Ok((w, h, pixels)) = icon_pixels(&exe, ICON_PX) {
                icons.push(Icon { name, size: (w, h), pixels });
            }
        }
        if !icons.is_empty() {
            tx.send(AppEvent::ScreenTime(News::Icons(icons)));
        }
    });
    if let Err(e) = spawned {
        log::debug(&format!("screen-time-icons thread failed: {e}"));
    }
}

impl Drop for Counter {
    fn drop(&mut self) {
        let mut s = locked(&self.state);
        s.off = true;
        delete_leftover(&mut s, &self.file);
        save(&mut s, &self.file);
    }
}

/// Whether it can be `today`, so long after the day it was at the start. One
/// more or less is midnight, or a journey.
fn fits(start: i64, today: i64, since_ms: u64) -> bool {
    (today - start - (since_ms / DAY_MS) as i64).abs() <= 1
}

fn run(state: &Mutex<State>, file: &Path) {
    let mut finder = Finder::default();
    let mut last = unsafe { GetTickCount64() };
    let (mut running, mut looks) = (BTreeSet::new(), 0);
    let mut cleared = locked(state).cleared;
    // The date, since when it is the same, and whether its days were sorted.
    let (mut date, mut since, mut sorted) = (Day::today().number(), last, false);
    let start = (date, last);
    // As chosen when the day began: a choice made since then can be undone.
    let mut keeping = keep();
    if let Err(e) = look_back(state, file, date) {
        log::debug(&format!("reading older screen time failed: {e}"));
    }
    loop {
        std::thread::sleep(EVERY);
        let now = unsafe { GetTickCount64() };
        let ms = now - std::mem::replace(&mut last, now);
        let here = ms <= MOST_MS && present(idle_ms(), playing());
        let app = if here { finder.in_front() } else { None };
        if here {
            if looks % LOOKS == 0 {
                let known = locked(state).log.known().clone();
                running = finder.running(&known);
            }
            looks = looks.wrapping_add(1);
        }
        let today = Day::today().number();
        if today != date {
            (date, since, sorted) = (today, now, false);
            keeping = keep();
        }
        if !sorted && now - since >= SETTLED_MS && fits(start.0, today, now - start.1) {
            sorted = true;
            // Nothing is lost: they stay where they are until the next time.
            if let Err(e) = sort_out(state, file, today, keeping.max(keep())) {
                log::debug(&format!("putting older screen time away failed: {e}"));
            }
        }
        let mut s = locked(state);
        if s.off {
            return;
        }
        delete_leftover(&mut s, file);
        if s.cleared != cleared {
            // What still runs would be back at once.
            cleared = s.cleared;
            running.clear();
        }
        if here {
            let front = app.as_ref().map(|a| a.name.as_str());
            for name in running.iter().filter(|n| Some(n.as_str()) != front) {
                s.log.add_behind(today, name, ms);
                s.dirty = true;
            }
        }
        if let Some(app) = app {
            s.log.add(today, &app, ms);
            s.dirty = true;
        }
        if now - s.saved_at >= SAVE_MS {
            save(&mut s, file);
        }
    }
}

fn present(idle: u32, playing: bool) -> bool {
    idle < AWAY_MS || playing
}

fn idle_ms() -> u32 {
    let mut i = LASTINPUTINFO { cbSize: size_of::<LASTINPUTINFO>() as u32, dwTime: 0 };
    if unsafe { GetLastInputInfo(&mut i) }.as_bool() { unsafe { GetTickCount() }.wrapping_sub(i.dwTime) } else { 0 }
}

/// Something keeps the screen on: a video, a game, a call.
fn playing() -> bool {
    let mut state = 0u32;
    let out = Some((&mut state as *mut u32).cast());
    let read = unsafe { CallNtPowerInformation(SystemExecutionState, None, 0, out, size_of::<u32>() as u32) };
    read.is_ok() && state & ES_DISPLAY_REQUIRED.0 != 0
}

/// Whether a window of this kind, of this program, is an app in use.
fn is_app(exe: &str, class: &str) -> bool {
    match file_of(exe).as_str() {
        "" => false,
        "explorer.exe" => FOLDERS.contains(&class),
        f => !NOT_APPS.contains(&f),
    }
}

fn file_of(path: &str) -> String {
    Path::new(path).file_name().map(|n| n.to_string_lossy().to_lowercase()).unwrap_or_default()
}

/// Windows' own programs run all the time, or sleep after they were closed.
fn is_windows_own(exe: &str) -> bool {
    let root = std::env::var("SystemRoot").unwrap_or_else(|_| "C:\\Windows".into()).to_lowercase();
    exe.to_lowercase().starts_with(&format!("{root}\\")) || file_of(exe) == "explorer.exe"
}

#[derive(Default)]
struct Finder {
    /// The last window looked at, and what it was.
    last: Option<(isize, u32, Option<App>)>,
    names: HashMap<String, String>,
    procs: ProcReader,
}

impl Finder {
    fn in_front(&mut self) -> Option<App> {
        // A dialog belongs to its app's window.
        let front = unsafe { GetAncestor(GetForegroundWindow(), GA_ROOTOWNER) };
        if front.is_invalid() {
            return None;
        }
        let mut pid = 0u32;
        unsafe { GetWindowThreadProcessId(front, Some(&mut pid)) };
        if pid == std::process::id() {
            return None;
        }
        let key = (front.0 as isize, pid);
        if let Some((hwnd, p, app)) = &self.last
            && (*hwnd, *p) == key
        {
            return app.clone();
        }
        let (app_pid, path) = process_of(front);
        let exe = if path.is_empty() { self.image(app_pid) } else { path };
        let app = is_app(&exe, &class_of(front)).then(|| App { name: self.name(&exe), exe });
        self.last = Some((key.0, key.1, app.clone()));
        app
    }

    /// Which of the `known` apps (name, program) run now, with a window or
    /// without. Others are never counted: most of what runs is no app.
    fn running(&mut self, known: &BTreeMap<String, String>) -> BTreeSet<String> {
        let files: HashMap<String, &String> = known.iter().filter(|(_, exe)| !is_windows_own(exe)).map(|(name, exe)| (file_of(exe), name)).collect();
        let mut out = BTreeSet::new();
        for p in self.procs.read() {
            let Some(name) = files.get(&p.image.to_lowercase()) else { continue };
            // Two apps may have programs of the same name; and one that was
            // updated is in another folder.
            let name = exe_path(p.id.pid).map_or_else(|| name.to_string(), |exe| self.name(&exe));
            if known.contains_key(&name) {
                out.insert(name);
            }
        }
        out
    }

    /// Only the program's name: some games don't let anyone look at them.
    fn image(&mut self, pid: u32) -> String {
        self.procs.read().into_iter().find(|p| p.id.pid == pid).map(|p| p.image).unwrap_or_default()
    }

    fn name(&mut self, exe: &str) -> String {
        if let Some(n) = self.names.get(exe) {
            return n.clone();
        }
        let file = Path::new(exe).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let name = file_description(exe).unwrap_or_else(|| display_fallback(&file));
        self.names.insert(exe.into(), name.clone());
        name
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn away_means_no_input_and_nothing_playing() {
        assert!(present(0, false) && present(AWAY_MS - 1, false));
        assert!(!present(AWAY_MS, false) && present(AWAY_MS, true));
    }

    #[test]
    fn windows_own_surfaces_are_no_apps() {
        assert!(is_app("C:\\Windows\\explorer.exe", "CabinetWClass"));
        assert!(!is_app("C:\\Windows\\explorer.exe", "Progman"));
        assert!(!is_app("C:\\Windows\\SystemApps\\x\\LockApp.exe", "Windows.UI.Core.CoreWindow"));
        assert!(is_app("D:\\game.exe", "Game") && is_app("game.exe", "Game") && !is_app("", "Game"));
    }

    #[test]
    fn only_known_apps_that_run_are_behind() {
        let exe = std::env::current_exe().unwrap().to_string_lossy().into_owned();
        let mut f = Finder::default();
        let me = f.name(&exe);
        let known = |exe: &str| BTreeMap::from([(me.clone(), exe.to_string()), ("gone".into(), "C:/gone/none.exe".into())]);
        assert_eq!(f.running(&known(&exe)), BTreeSet::from([me.clone()]));
        // After an update it is in another folder.
        assert_eq!(f.running(&known(&format!("C:\\old\\{}", file_of(&exe)))), BTreeSet::from([me.clone()]));
        assert!(f.running(&BTreeMap::new()).is_empty());
        assert!(is_windows_own("C:\\Windows\\explorer.exe") && !is_windows_own(&exe));
    }

    #[test]
    fn what_was_counted_is_kept_when_it_is_switched_off() {
        let file = kept::test_file("screentime");
        let c = Counter::start(file.clone());
        let today = Day::today().number();
        {
            let mut s = locked(&c.state);
            s.log.add(today, &App { name: "a".into(), exe: "a.exe".into() }, 90_000);
            s.dirty = true;
        }
        let state = c.state.clone();
        drop(c);
        assert!(locked(&state).off);
        let c = Counter::start(file.clone());
        assert_eq!(front(&c.log(today).0, today), 90_000);
        c.clear();
        drop(c);
        assert_eq!(kept::load::<Log>(&file), Log::default());
        std::fs::remove_file(file).unwrap();
    }

    fn front(log: &Log, day: i64) -> u64 {
        super::super::History { recent: log.clone(), ..Default::default() }.total(day..=day)
    }

    fn state_of(days: std::ops::RangeInclusive<i64>) -> Mutex<State> {
        let mut log = Log::default();
        days.for_each(|d| log.add(d, &App { name: "a".into(), exe: "a.exe".into() }, 60_000));
        Mutex::new(State { log, ..State::default() })
    }

    #[test]
    fn older_days_go_to_their_file_and_then_away() {
        let file = kept::test_file("sorted");
        let older = older_file(&file);
        let state = state_of(100..=120);
        sort_out(&state, &file, 120, 92).unwrap();
        assert_eq!(locked(&state).log.numbers(), (107..=120).collect());
        assert_eq!(locked(&state).older_from, Some(100));
        assert!(locked(&state).dirty);
        assert_eq!(kept::load::<Log>(&older).numbers(), (100..=106).collect());
        // Again on the same day: nothing changes.
        sort_out(&state, &file, 120, 92).unwrap();
        assert_eq!(kept::load::<Log>(&older).numbers(), (100..=106).collect());
        // Two weeks chosen: the next time they are gone, and the file too.
        sort_out(&state, &file, 120, 14).unwrap();
        assert!(!older.exists() && locked(&state).older_from.is_none());
        assert_eq!(locked(&state).log.numbers().len(), 14);
    }

    #[test]
    fn a_day_written_to_both_files_counts_once() {
        let file = kept::test_file("twice");
        let older = older_file(&file);
        // Stopped after the older days were written, before the last ones were.
        let mut both = Log::default();
        both.add(100, &App { name: "a".into(), exe: "a.exe".into() }, 60_000);
        kept::save(&older, &both).unwrap();
        let state = state_of(100..=120);
        sort_out(&state, &file, 120, 731).unwrap();
        assert_eq!(front(&kept::load::<Log>(&older), 100), 60_000);
        std::fs::remove_file(older).unwrap();
    }

    #[test]
    fn older_days_that_cannot_be_read_now_are_not_written_over() {
        // A folder of that name: there, but no file to read.
        let file = kept::test_file("locked");
        let older = older_file(&file);
        std::fs::create_dir(&older).unwrap();
        let state = state_of(100..=120);
        assert!(sort_out(&state, &file, 120, 731).is_err());
        assert_eq!(locked(&state).log.numbers().len(), 21);
        std::fs::remove_dir(older).unwrap();
    }

    #[test]
    fn clearing_takes_the_older_days_too() {
        let file = kept::test_file("cleared");
        let older = older_file(&file);
        kept::save(&older, &state_of(1..=5).into_inner().unwrap().log).unwrap();
        let state = Arc::new(state_of(100..=120));
        let c = Counter { state, file: file.clone() };
        c.clear();
        assert!(!older.exists());
        assert_eq!(c.log(120), (Log::default(), None));
        drop(c);
        std::fs::remove_file(file).unwrap();
    }

    #[test]
    fn what_could_not_be_deleted_is_tried_again_and_not_shown() {
        let file = kept::test_file("leftover");
        let older = older_file(&file);
        // Something in a folder of that name: it can't be deleted as a file.
        std::fs::create_dir(&older).unwrap();
        let state = Arc::new(state_of(100..=120));
        let c = Counter { state: state.clone(), file: file.clone() };
        c.clear();
        assert!(locked(&state).leftover);
        assert!(sort_out(&state, &file, 120, 731).is_ok());
        assert!(locked(&state).older_from.is_none());
        std::fs::remove_dir(&older).unwrap();
        drop(c);
        assert!(!locked(&state).leftover);
        std::fs::remove_file(file).unwrap();
    }

    #[test]
    fn a_clock_that_was_moved_is_noticed() {
        let hours = |h: u64| h * 60 * 60_000;
        // Over midnight, after a weekend asleep, and in another time zone.
        assert!(fits(100, 101, hours(1)) && fits(100, 103, hours(65)) && fits(100, 99, hours(1)));
        for moved in [-365, -20, -2, 2, 5, 10, 14, 20, 365] {
            assert!(!fits(100, 100 + moved, hours(1)), "{moved}");
        }
    }

    #[test]
    fn days_put_away_by_a_wrong_date_come_back() {
        let file = kept::test_file("back");
        let state = state_of(100..=120);
        // Two weeks ahead, already when the PC started.
        sort_out(&state, &file, 134, 731).unwrap();
        assert!(!locked(&state).log.numbers().contains(&115));
        sort_out(&state, &file, 120, 731).unwrap();
        assert_eq!(locked(&state).log.numbers(), (107..=120).collect());
        assert_eq!(load_older(&older_file(&file)).unwrap().numbers().first(), Some(&100));
        std::fs::remove_file(older_file(&file)).unwrap();
    }

    #[test]
    fn with_few_days_the_last_ones_go_by_their_age_too() {
        let file = kept::test_file("seldom");
        let mut log = Log::default();
        (0..5).for_each(|w| log.add(100 + 7 * w, &App { name: "a".into(), exe: "a.exe".into() }, 60_000));
        let state = Mutex::new(State { log, ..State::default() });
        sort_out(&state, &file, 128, 14).unwrap();
        assert_eq!(locked(&state).log.numbers(), [121, 128].into());
        assert!(!older_file(&file).exists());
    }

    #[test]
    fn the_first_day_is_never_before_what_is_kept() {
        let state = state_of(100..=120);
        locked(&state).older_from = Some(20);
        let c = Counter { state: Arc::new(state), file: kept::test_file("first") };
        assert_eq!(c.log(120).1, Some(20));
        assert_eq!(c.log(900).1, Some(900 - keep() + 1));
    }

    /// Live check (run with --ignored): the calls work here. Names nothing.
    #[test]
    #[ignore]
    fn live_screen_time_calls_work() {
        let app = Finder::default().in_front();
        println!("app found {}, idle {} s, playing {}", app.is_some_and(|a| !a.name.is_empty()), idle_ms() / 1000, playing());
    }
}
