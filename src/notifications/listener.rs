//! Reads the notifications Windows holds (needs package identity: see
//! setup/identity.rs). Runs on its own thread; the UI gets the
//! full list as `AppEvent::Notifications` whenever it changes.

use std::cell::RefCell;
use std::collections::hash_map::DefaultHasher;
use std::collections::{HashMap, HashSet};
use std::hash::{Hash, Hasher};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::time::{Duration, Instant};

use windows::Foundation::TypedEventHandler;
use windows::UI::Notifications::Management::{UserNotificationListener, UserNotificationListenerAccessStatus};
use windows::UI::Notifications::{KnownNotificationBindings, NotificationKinds, NotificationVisual, UserNotification};
use windows::Win32::Foundation::ERROR_INSUFFICIENT_BUFFER;
use windows::Win32::Storage::Packaging::Appx::GetCurrentPackageFullName;
use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx};
use windows::Win32::System::SystemInformation::GetTickCount64;

use super::store::{DismissTracker, NotifItem};
use super::windows_settings;
use crate::events::{AppEvent, EventSender};
use crate::log;
use crate::taskbar::jumplist::{package_full_name, resolve_indirect_string};

/// Fallback poll period when Windows won't send change events to this app.
const POLL_MS: u64 = 3000;
/// Wait after `ClearNotifications` / `RemoveNotification` before checking what
/// Windows still holds, because WinRT removes toasts asynchronously.
const DISMISS_SETTLE_MS: u64 = 160;
/// Follow-up verification delay after fallback per-ID removals or while
/// tombstones are active.
const DISMISS_VERIFY_MS: u64 = 450;
/// Step and max attempts waiting for Windows' WNF state to reflect a DND toggle.
const DND_SETTLE_STEP_MS: u64 = 30;
const DND_SETTLE_STEPS: usize = 6;
/// 100 ns ticks between 1601-01-01 and 1970-01-01.
const EPOCH_DIFF_TICKS: i64 = 116_444_736_000_000_000;

/// Whether this process runs with a package identity (the sparse package).
pub fn has_package_identity() -> bool {
    let mut len = 0u32;
    unsafe { GetCurrentPackageFullName(&mut len, None) == ERROR_INSUFFICIENT_BUFFER }
}

/// A WinRT `DateTime` (100 ns since 1601) as Unix milliseconds.
pub fn winrt_time_to_unix_ms(universal: i64) -> i64 {
    (universal - EPOCH_DIFF_TICKS) / 10_000
}

/// The start of a text that only names one in the app's own files, as the
/// alarms of Windows' Clock do (#471): "ms-resource:AlarmButton/Content".
const RESOURCE: &str = "ms-resource:";

fn names_resource(line: &str) -> bool {
    line.trim_start().get(..RESOURCE.len()).is_some_and(|s| s.eq_ignore_ascii_case(RESOURCE))
}

/// Where Windows finds the text a `line` names in the package `full`. A bare
/// name is one of the package's Resources.
fn resource_place(line: &str, full: &str) -> Option<String> {
    let name = line.trim().get(RESOURCE.len()..).filter(|n| !n.is_empty() && !n.contains(['{', '}', '?']))?;
    let whole = if name.starts_with("//") {
        name.to_string()
    } else if name.starts_with('/') {
        format!("//{name}")
    } else {
        format!("///Resources/{name}")
    };
    Some(format!("@{{{full}?{RESOURCE}{whole}}}"))
}

/// The text a `line` names, in the user's language; none when the app
/// `aumid` has no such text.
fn resource_text(line: &str, aumid: &str) -> Option<String> {
    let full = package_full_name(aumid.split_once('!')?.0)?;
    let place = resource_place(line, &full)?;
    Some(resolve_indirect_string(&place)).filter(|t| !t.is_empty() && *t != place && !names_resource(t))
}

thread_local! {
    /// The texts looked up, by app and name: the list is read again and again.
    static TEXTS: RefCell<HashMap<(String, String), Option<String>>> = RefCell::new(HashMap::new());
}
const MAX_TEXTS: usize = 50;

fn known_resource_text(line: &str, aumid: &str) -> Option<String> {
    let key = (aumid.to_string(), line.to_string());
    if let Some(known) = TEXTS.with_borrow(|t| t.get(&key).cloned()) {
        return known;
    }
    let text = resource_text(line, aumid);
    TEXTS.with_borrow_mut(|t| {
        if t.len() >= MAX_TEXTS {
            t.clear();
        }
        t.insert(key, text.clone());
    });
    text
}

/// A toast's words as (title, body). A line that only names a text gives way
/// to that text (`text_of`), or is left out; the app's name stands in for a
/// title that is gone with it.
fn in_words(lines: Vec<String>, app: &str, text_of: impl Fn(&str) -> Option<String>) -> (String, String) {
    let named = lines.iter().any(|l| names_resource(l));
    let lines: Vec<String> = lines.into_iter().filter_map(|l| if names_resource(&l) { text_of(&l) } else { Some(l) }).collect();
    let (title, body) = split_text(&lines);
    (if named && title.is_empty() { app.to_string() } else { title }, body)
}

/// A toast's text lines as (title, body): the first line, then the rest.
pub fn split_text(lines: &[String]) -> (String, String) {
    let mut it = lines.iter().map(|l| l.trim()).filter(|l| !l.is_empty());
    let title = it.next().unwrap_or_default().to_string();
    let body = it.collect::<Vec<_>>().join("\n");
    (title, body)
}

/// IDs from `targets` that Windows still reports in `current`, needing a
/// fallback `RemoveNotification(id)` call.
pub fn remaining_to_remove(targets: &HashSet<u32>, current: &[NotifItem]) -> Vec<u32> {
    current.iter().map(|i| i.id).filter(|id| targets.contains(id)).collect()
}

/// Computes the next `recv_timeout` wait duration for the listener loop.
pub fn next_wait(active: bool, events: bool, settle_in: Option<Duration>, has_pending_dismiss: bool) -> Option<Duration> {
    let mut wait = (active && !events).then_some(Duration::from_millis(POLL_MS));
    let take_min = |cur: Option<Duration>, cand: Duration| Some(cur.map_or(cand, |c| c.min(cand)));
    if let Some(d) = settle_in {
        wait = take_min(wait, d);
    } else if has_pending_dismiss {
        wait = take_min(wait, Duration::from_millis(DISMISS_VERIFY_MS));
    }
    wait
}

enum Cmd {
    /// Island visible and not paused (poll) or not (sleep).
    Active(bool),
    Refresh,
    Dismiss(u32),
    DismissAll(Vec<u32>),
    SetDnd(bool),
    /// The tab was switched off. Windows' change events hold a sender too, so
    /// the channel doesn't end by itself.
    Stop,
}

enum Wake {
    Cmd(Cmd),
    Timeout,
}

/// Handle to the listener thread; dropping it stops the thread.
pub struct Listener {
    cmd: Sender<Cmd>,
}

impl Listener {
    pub fn start(tx: EventSender) -> Listener {
        let (cmd, rx) = channel();
        let refresh = cmd.clone();
        let spawned = std::thread::Builder::new().name("notifications".into()).spawn(move || {
            unsafe {
                let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            }
            if let Err(e) = run(&tx, &rx, refresh) {
                log::debug(&format!("notifications listener stopped: {e}"));
            }
        });
        if let Err(e) = spawned {
            log::debug(&format!("notifications thread failed to start: {e}"));
        }
        Listener { cmd }
    }

    pub fn set_active(&self, on: bool) {
        let _ = self.cmd.send(Cmd::Active(on));
    }

    pub fn dismiss(&self, id: u32) {
        let _ = self.cmd.send(Cmd::Dismiss(id));
    }

    pub fn dismiss_all(&self, ids: Vec<u32>) {
        let _ = self.cmd.send(Cmd::DismissAll(ids));
    }

    pub fn set_dnd(&self, on: bool) {
        let _ = self.cmd.send(Cmd::SetDnd(on));
    }
}

impl Drop for Listener {
    fn drop(&mut self) {
        let _ = self.cmd.send(Cmd::Stop);
    }
}

fn run(tx: &EventSender, rx: &Receiver<Cmd>, refresh: Sender<Cmd>) -> windows::core::Result<()> {
    let l = UserNotificationListener::Current()?;
    let status = l.RequestAccessAsync()?.join()?;
    if status != UserNotificationListenerAccessStatus::Allowed {
        tx.send(AppEvent::NotificationAccess(false));
        return Ok(());
    }
    tx.send(AppEvent::NotificationAccess(true));
    // Change events are the cheap path; many desktop apps don't get them,
    // so fall back to polling while the island is on screen.
    let handler = TypedEventHandler::new(move |_, _| {
        let _ = refresh.send(Cmd::Refresh);
        Ok(())
    });
    let events = l.NotificationChanged(&handler).ok();
    serve(&l, tx, rx, events.is_some());
    if let Some(token) = events {
        let _ = l.RemoveNotificationChanged(token);
    }
    Ok(())
}

/// Keeps the UI's list up to date until the handle is dropped.
fn serve(l: &UserNotificationListener, tx: &EventSender, rx: &Receiver<Cmd>, events: bool) {
    log::debug(&format!("notifications: change events {}", if events { "on" } else { "off, polling" }));
    let mut active = true;
    let mut last = 0u64;
    let mut pending_dismiss = DismissTracker::default();
    let mut retry_ids: HashSet<u32> = HashSet::new();
    let mut settle_at: Option<Instant> = None;

    let mut broadcast = |items: &[NotifItem], pending: &mut DismissTracker| {
        let filtered = pending.filter(items, tick_ms());
        let h = digest(&filtered);
        if h != last {
            last = h;
            tx.send(AppEvent::Notifications(filtered));
        }
    };

    if let Ok(items) = read_all(l) {
        broadcast(&items, &mut pending_dismiss);
    }

    loop {
        let now_ms = tick_ms();
        let settle_in = settle_at.map(|t| t.saturating_duration_since(Instant::now()));
        let wait = next_wait(active, events, settle_in, pending_dismiss.has_pending(now_ms));
        let Some(wake) = next(rx, wait) else { break };
        match wake {
            Wake::Cmd(Cmd::Active(on)) => {
                active = on;
                if !on {
                    continue;
                }
                if let Ok(items) = read_all(l) {
                    broadcast(&items, &mut pending_dismiss);
                }
            }
            Wake::Cmd(Cmd::Dismiss(id)) => {
                pending_dismiss.mark(id, tick_ms());
                retry_ids.insert(id);
                if let Err(e) = l.RemoveNotification(id) {
                    log::debug(&format!("dismiss failed: {e}"));
                }
                settle_at = Some(Instant::now() + Duration::from_millis(DISMISS_SETTLE_MS));
            }
            Wake::Cmd(Cmd::DismissAll(ids)) => {
                let mut targets: HashSet<u32> = ids.into_iter().collect();
                if let Ok(current) = read_all(l) {
                    targets.extend(current.into_iter().map(|i| i.id));
                }
                pending_dismiss.mark_all(targets.iter().copied(), tick_ms());
                retry_ids.extend(targets);
                if let Err(e) = l.ClearNotifications() {
                    log::debug(&format!("dismiss all failed: {e}"));
                }
                settle_at = Some(Instant::now() + Duration::from_millis(DISMISS_SETTLE_MS));
            }
            Wake::Cmd(Cmd::Refresh) => {
                if let Ok(items) = read_all(l) {
                    broadcast(&items, &mut pending_dismiss);
                }
            }
            Wake::Cmd(Cmd::Stop) => break,
            Wake::Timeout => {
                let settled = settle_at.is_some_and(|t| Instant::now() >= t);
                let expired = pending_dismiss.prune(tick_ms());
                if settled {
                    settle_at = None;
                    match read_all(l) {
                        Ok(items) => {
                            let retries = std::mem::take(&mut retry_ids);
                            let still_there = remaining_to_remove(&retries, &items);
                            if !still_there.is_empty() {
                                for id in still_there {
                                    if let Err(e) = l.RemoveNotification(id) {
                                        log::debug(&format!("fallback dismiss failed for {id}: {e}"));
                                    }
                                }
                                settle_at = Some(Instant::now() + Duration::from_millis(DISMISS_VERIFY_MS));
                            }
                            broadcast(&items, &mut pending_dismiss);
                        }
                        Err(e) => log::debug(&format!("notifications read failed: {e}")),
                    }
                } else if expired || (active && !events) {
                    match read_all(l) {
                        Ok(items) => broadcast(&items, &mut pending_dismiss),
                        Err(e) => log::debug(&format!("notifications read failed: {e}")),
                    }
                }
            }
            Wake::Cmd(Cmd::SetDnd(on)) => {
                if let Err(e) = windows_settings::set_do_not_disturb(on) {
                    log::debug(&format!("set DND failed: {e}"));
                } else {
                    for _ in 0..DND_SETTLE_STEPS {
                        if windows_settings::quiet_hours_wnf().is_some_and(|(cur, _)| cur == on) {
                            break;
                        }
                        std::thread::sleep(Duration::from_millis(DND_SETTLE_STEP_MS));
                    }
                }
                tx.send(AppEvent::NotificationAccess(true));
            }
        }
    }
}

/// What to do next: a command, a timeout wakeup, or nothing more.
fn next(rx: &Receiver<Cmd>, wait: Option<Duration>) -> Option<Wake> {
    let got = match wait {
        Some(w) => rx.recv_timeout(w),
        None => rx.recv().map_err(|_| RecvTimeoutError::Disconnected),
    };
    match got {
        Ok(Cmd::Stop) | Err(RecvTimeoutError::Disconnected) => None,
        Ok(c) => Some(Wake::Cmd(c)),
        Err(RecvTimeoutError::Timeout) => Some(Wake::Timeout),
    }
}

fn read_all(l: &UserNotificationListener) -> windows::core::Result<Vec<NotifItem>> {
    let list = l.GetNotificationsAsync(NotificationKinds::Toast)?.join()?;
    let mut out = Vec::new();
    for n in list {
        match to_item(&n) {
            Ok(i) => out.push(i),
            Err(e) => log::debug(&format!("notification skipped: {e}")),
        }
    }
    Ok(out)
}

/// Of programs that aren't packages (QQ, WeChat) Windows can't tell everything:
/// what is missing is left out, and the notification is still shown (#521).
/// Without its number it couldn't be told from the others.
fn to_item(n: &UserNotification) -> windows::core::Result<NotifItem> {
    let id = n.Id()?;
    let info = told("its app", n.AppInfo());
    let aumid = info.as_ref().and_then(|i| told("the app's id", i.AppUserModelId())).map(|s| s.to_string_lossy()).unwrap_or_default();
    let name = info.as_ref().and_then(|i| told("the app's name", i.DisplayInfo().and_then(|d| d.DisplayName()))).map(|s| s.to_string_lossy());
    let app = name.filter(|n| !n.trim().is_empty()).unwrap_or_else(|| name_from_id(&aumid));
    let lines = told("its text", n.Notification().and_then(|t| t.Visual()).and_then(|v| text_of(&v))).unwrap_or_default();
    let (title, body) = in_words(lines, &app, |l| known_resource_text(l, &aumid));
    let at_ms = told("its time", n.CreationTime()).map_or_else(now_ms, |t| winrt_time_to_unix_ms(t.universal_time));
    Ok(NotifItem { id, aumid, app, title, body, at_ms })
}

/// What Windows answered; the log says what it wouldn't tell.
fn told<T>(what: &str, r: windows::core::Result<T>) -> Option<T> {
    r.inspect_err(|e| log::debug(&format!("notification without {what}: {e}"))).ok()
}

/// The lines of the kind every toast has now, or else of the first there is.
fn text_of(v: &NotificationVisual) -> windows::core::Result<Vec<String>> {
    let binding = KnownNotificationBindings::ToastGeneric().and_then(|kind| v.GetBinding(&kind)).or_else(|_| v.Bindings()?.GetAt(0))?;
    Ok(binding.GetTextElements()?.into_iter().filter_map(|t| t.Text().ok()).map(|s| s.to_string_lossy()).collect())
}

/// A name for an app that has none: the last word of its id ("Tencent.WeChat").
fn name_from_id(aumid: &str) -> String {
    let id = aumid.split('!').next().unwrap_or_default();
    id.rsplit(['.', '\\', '/']).find(|p| !p.is_empty() && !p.eq_ignore_ascii_case("exe")).unwrap_or_default().to_string()
}

fn now_ms() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as i64)
}

fn digest(items: &[NotifItem]) -> u64 {
    let mut h = DefaultHasher::new();
    for i in items {
        (i.id, &i.title, &i.body).hash(&mut h);
    }
    h.finish().max(1)
}

fn tick_ms() -> u64 {
    unsafe { GetTickCount64() }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(id: u32) -> NotifItem {
        NotifItem { id, aumid: String::new(), app: "Mail".into(), title: "t".into(), body: String::new(), at_ms: id as i64 }
    }

    #[test]
    fn winrt_time_converts_to_unix_ms() {
        assert_eq!(winrt_time_to_unix_ms(EPOCH_DIFF_TICKS), 0);
        assert_eq!(winrt_time_to_unix_ms(EPOCH_DIFF_TICKS + 15_000), 1);
    }

    #[test]
    fn reading_ends_with_the_handle_although_windows_still_holds_a_sender() {
        let (cmd, rx) = channel();
        let windows = cmd.clone();
        let l = Listener { cmd };
        l.dismiss(7);
        drop(l);
        let soon = Some(Duration::from_millis(1));
        assert!(matches!(next(&rx, soon), Some(Wake::Cmd(Cmd::Dismiss(7)))));
        assert!(next(&rx, soon).is_none());
        drop(windows);
    }

    #[test]
    fn an_app_without_a_name_is_called_after_its_id() {
        assert_eq!(name_from_id("QQ"), "QQ");
        assert_eq!(name_from_id("Tencent.WeChat"), "WeChat");
        assert_eq!(name_from_id(r"{6D80}\\Tools\\notes.exe"), "notes");
        assert_eq!(name_from_id("Maker.App_1x!Main"), "App_1x");
        assert_eq!(name_from_id(""), "");
    }

    #[test]
    fn first_text_line_is_the_title_rest_is_body() {
        let l = ["  Anna ".to_string(), "".into(), "Lunch?".into(), "At 1".into()];
        assert_eq!(split_text(&l), ("Anna".into(), "Lunch?\nAt 1".into()));
        assert_eq!(split_text(&[]), (String::new(), String::new()));
    }

    #[test]
    fn a_resources_name_is_never_shown() {
        // #471: the alarms of Windows' Clock.
        let alarm = || vec!["ms-resource:AlarmButton/Content".to_string(), "Morning run".into()];
        let words = |t: &str, b: &str| (t.to_string(), b.to_string());
        assert_eq!(in_words(alarm(), "Clock", |_| Some("Alarm".into())), words("Alarm", "Morning run"));
        assert_eq!(in_words(alarm(), "Clock", |_| None), words("Morning run", ""), "the next line");
        assert_eq!(in_words(alarm()[..1].to_vec(), "Clock", |_| None), words("Clock", ""), "the app's name");
        // Every line, in any case; other texts stay as they are.
        let body = vec!["Clock".to_string(), " MS-Resource:Snooze".into(), "About ms-resource: links".into()];
        assert_eq!(in_words(body, "Clock", |_| None), words("Clock", "About ms-resource: links"));
        assert_eq!(in_words(vec![], "Photos", |_| None), words("", ""));
    }

    #[test]
    fn a_resource_is_looked_for_in_its_own_package() {
        let place = |line: &str| resource_place(line, "Maker.App_1.0_x64__abc");
        let of = |rest: &str| Some(format!("@{{Maker.App_1.0_x64__abc?ms-resource:{rest}}}"));
        assert_eq!(place("ms-resource:AlarmButton/Content"), of("///Resources/AlarmButton/Content"));
        assert_eq!(place(" ms-resource:/Words/Alarm "), of("///Words/Alarm"));
        assert_eq!(place("ms-resource:///Words/Alarm"), of("///Words/Alarm"));
        assert_eq!(place("ms-resource://Maker.App/Words/Alarm"), of("//Maker.App/Words/Alarm"));
        assert_eq!((place("ms-resource:"), place("ms-resource:a}@{b?c")), (None, None));
        // A desktop app has no package, so no such texts.
        assert_eq!(resource_text("ms-resource:Alarm", "Some.Desktop.App"), None);
        assert_eq!(resource_text("ms-resource:Alarm", "No.Such.Package_0000000000000!App"), None);
    }

    #[test]
    fn fallback_removal_only_targets_dismissed_ids_not_brand_new_toasts() {
        let targets = HashSet::from([10, 11, 12]);
        let current = [item(11), item(13)];
        assert_eq!(remaining_to_remove(&targets, &current), [11]);
    }

    #[test]
    fn next_wait_prioritizes_settle_timer_and_sleeps_when_idle() {
        assert_eq!(next_wait(false, true, None, false), None);
        assert_eq!(next_wait(true, false, None, false), Some(Duration::from_millis(POLL_MS)));
        assert_eq!(next_wait(true, true, None, false), None);
        assert_eq!(
            next_wait(true, false, Some(Duration::from_millis(120)), true),
            Some(Duration::from_millis(120))
        );
        assert_eq!(
            next_wait(false, true, None, true),
            Some(Duration::from_millis(DISMISS_VERIFY_MS))
        );
    }
}
