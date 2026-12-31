//! An app's running windows: whether opening it from Search goes to one of
//! them or opens another.

use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE, CoInitializeEx, CoUninitialize};

use crate::log;
use crate::taskbar::tasks::{PinKeys, TaskWindow};
use crate::taskbar::{pins, tasks, winwatch};

fn exe_file_name(path: &str) -> Option<&str> {
    let name = path.rsplit(['\\', '/']).next()?;
    (!name.is_empty()).then_some(name)
}

fn is_generic_host_exe(name: &str) -> bool {
    matches!(
        name.to_ascii_lowercase().as_str(),
        "applicationframehost.exe"
            | "explorer.exe"
            | "rundll32.exe"
            | "cmd.exe"
            | "powershell.exe"
            | "pwsh.exe"
            | "conhost.exe"
            | "wt.exe"
            | "python.exe"
            | "pythonw.exe"
            | "java.exe"
            | "javaw.exe"
            | "msedgewebview2.exe"
    )
}

/// The running windows matching an app's keys, the front-most first (tasks
/// are in Z order).
/// Falls back to exe matching when AUMIDs differ (common for desktop and
/// Electron apps whose Start-menu id differs from their runtime AUMID), while
/// keeping installed web apps matched strictly by their own AUMID.
pub fn windows_of<'a>(windows: &'a [TaskWindow], keys: &PinKeys, app_name: &str) -> Vec<&'a TaskWindow> {
    let all = |fits: &dyn Fn(&TaskWindow) -> bool| windows.iter().filter(|w| fits(w)).collect::<Vec<_>>();
    let not_web = |w: &TaskWindow| !w.aumid.as_deref().is_some_and(tasks::is_web_app);
    let by_keys = all(&|w| tasks::matches_pin(w, keys));
    if !by_keys.is_empty() || keys.aumid.as_deref().is_some_and(tasks::is_web_app) {
        return by_keys;
    }
    if let Some(exe) = keys.exe.as_deref().filter(|s| !s.is_empty()) {
        let by_exe = PinKeys { aumid: None, exe: Some(exe.to_string()) };
        let found = all(&|w| tasks::matches_pin(w, &by_exe));
        if !found.is_empty() {
            return found;
        }
        if let Some(fname) = exe_file_name(exe).filter(|f| !is_generic_host_exe(f)) {
            let found = all(&|w| not_web(w) && exe_file_name(&w.exe).is_some_and(|wf| wf.eq_ignore_ascii_case(fname)));
            if !found.is_empty() {
                return found;
            }
        }
    }
    let name = app_name.trim().to_lowercase();
    if name.chars().count() < 2 {
        return Vec::new();
    }
    all(&|w| not_web(w) && w.title.to_lowercase() == name)
}

/// Programs people keep several windows of: opening one from Search while it
/// runs gives a new window. Any other comes to the front.
const MANY_WINDOWS: [&str; 19] = [
    "code", "code - insiders", "vscodium", "cursor", "windsurf",
    "chrome", "msedge", "firefox", "brave", "opera", "vivaldi", "arc", "zen", "chromium", "librewolf",
    "explorer", "windowsterminal", "wezterm-gui", "alacritty",
];

/// Whether opening the app of `w` again should give a new window; `more` are
/// the programs added in the settings file, with or without ".exe".
pub fn wants_new_window(w: &TaskWindow, more: &[String]) -> bool {
    if w.aumid.as_deref().is_some_and(tasks::is_web_app) {
        return false;
    }
    let bare = |s: &str| {
        let low = s.trim().to_lowercase();
        low.strip_suffix(".exe").map(String::from).unwrap_or(low)
    };
    let Some(name) = exe_file_name(&w.exe).map(bare) else { return false };
    MANY_WINDOWS.contains(&name.as_str()) || more.iter().any(|m| bare(m) == name)
}

/// What opening an app does.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Opening {
    Launch,
    Activate(isize),
}

/// `new`: a new window was asked for. `windows` are the app's own.
pub fn opening(windows: &[&TaskWindow], new: bool, more: &[String]) -> Opening {
    match windows.first() {
        Some(w) if !new && !wants_new_window(w, more) => Opening::Activate(w.hwnd),
        _ => Opening::Launch,
    }
}

/// Most windows listed under an app.
const MOST_LISTED: usize = 6;

/// An app's open windows as Search lists them: handle and title. One that
/// opening the app goes to anyway isn't worth a row.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Open {
    pub running: bool,
    pub listed: Vec<(isize, String)>,
}

pub fn open_windows(windows: &[&TaskWindow], more: &[String]) -> Open {
    let listed = match windows {
        [] => return Open::default(),
        [one] if !wants_new_window(one, more) => Vec::new(),
        all => all.iter().take(MOST_LISTED).map(|w| (w.hwnd, w.title.clone())).collect(),
    };
    Open { running: true, listed }
}

pub fn app_keys(id: &str) -> PinKeys {
    let mut keys = pins::keys_for(&format!("shell:AppsFolder\\{id}"));
    if keys.exe.is_none() {
        keys.exe = pins::program_of_app(id);
    }
    keys
}

pub fn launch_in_background(work: impl FnOnce() + Send + 'static) -> bool {
    match std::thread::Builder::new().name("search-launch".into()).spawn(move || {
        let com = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) }.is_ok();
        work();
        if com {
            unsafe {
                CoUninitialize();
            }
        }
    }) {
        Ok(_) => true,
        Err(e) => {
            log::debug(&format!("search launch thread failed: {e}"));
            false
        }
    }
}

/// How long an app gets to show its window after a click on its tray icon.
const TRAY_WAIT: std::time::Duration = std::time::Duration::from_millis(2000);
const TRAY_STEP: std::time::Duration = std::time::Duration::from_millis(100);

/// The program whose tray icon opens an app without a window. An app from
/// the Store goes to its running copy by itself, and a host such as python
/// runs more than one app.
fn tray_program<'a>(id: &str, keys: &'a PinKeys) -> Option<&'a str> {
    let exe = keys.exe.as_deref().filter(|_| !id.contains('!'))?;
    exe_file_name(exe).filter(|n| !is_generic_host_exe(n)).map(|_| exe)
}

/// The program an app names by its file alone, as media players do
/// ("Spotify.exe"), among those running (#343).
fn named_by_file(id: &str, all: &[(u32, u32, String)], path: impl Fn(u32) -> Option<String>) -> Option<String> {
    if !id.to_ascii_lowercase().ends_with(".exe") || id.contains('\\') || is_generic_host_exe(id) {
        return None;
    }
    all.iter().filter(|(.., name)| name.eq_ignore_ascii_case(id)).find_map(|(pid, ..)| path(*pid))
}

/// Goes to the open window of an app: the one a notification came from, or
/// the one that plays the music. Without a window its icon by the clock is
/// clicked, as the user would, and only an app that isn't there either is
/// opened: started again, some ask to sign in anew (#284). On the UI thread,
/// where the icons are.
pub fn go_to(id: &str, name: &str) {
    // Any program can name itself anything: an unsound id opens nothing.
    if !pins::valid_app_id(id) {
        return;
    }
    let (id, name) = (id.to_string(), name.to_string());
    let icons = crate::taskbar::tray_apps();
    // From the click: what is chosen while this looks comes in front.
    let turn = winwatch::next_turn();
    launch_in_background(move || {
        let mut keys = app_keys(&id);
        let by_file = keys.exe.is_none().then(|| named_by_file(&id, &crate::tools::office::processes(), crate::taskmgr::sys::exe_path)).flatten();
        keys.exe = keys.exe.or_else(|| by_file.clone());
        let open = || windows_of(&winwatch::enum_tasks(), &keys, &name).first().map(|w| w.hwnd);
        if let Some(h) = open() {
            winwatch::activate_for(h, turn);
            return;
        }
        if let Some(exe) = tray_program(&id, &keys) {
            // Some open on one click, some on two. Anything of the app's in
            // front (a menu, a small window) is its answer: a second click
            // would close it again.
            let answered = || winwatch::foreground().and_then(winwatch::program_of).is_some_and(|p| crate::taskbar::same_program(&p, exe));
            for double in [false, true] {
                if !icons.click(exe, double) {
                    // Not there after all, or gone after the first click.
                    if double {
                        return;
                    }
                    break;
                }
                let since = std::time::Instant::now();
                while since.elapsed() < TRAY_WAIT {
                    std::thread::sleep(TRAY_STEP);
                    if let Some(h) = open() {
                        winwatch::activate_for(h, turn);
                        return;
                    }
                    if answered() {
                        return;
                    }
                }
                if double {
                    // It runs: started again it would ask to sign in anew.
                    return log::debug("an app didn't answer the clicks on its icon");
                }
            }
        }
        // One known only by its running program's file is opened by that.
        let opened = pins::launch_app(&id) || by_file.as_deref().is_some_and(pins::launch);
        if !opened {
            log::debug("an app failed to open");
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn first(windows: &[TaskWindow], keys: &PinKeys, name: &str) -> Option<isize> {
        windows_of(windows, keys, name).first().map(|w| w.hwnd)
    }

    #[test]
    fn only_a_desktop_app_of_its_own_is_gone_to_by_its_tray_icon() {
        let keys = |exe: Option<&str>| PinKeys { aumid: None, exe: exe.map(String::from) };
        let qq = keys(Some(r"C:\Program Files\Tencent\QQNT\QQ.exe"));
        assert_eq!(tray_program("QQ", &qq), qq.exe.as_deref());
        assert_eq!(tray_program("Tencent.QQ_abc!App", &qq), None, "from the Store");
        assert_eq!(tray_program("Tool", &keys(Some(r"C:\Python\pythonw.exe"))), None);
        assert_eq!(tray_program("Tool", &keys(None)), None);
    }

    #[test]
    fn a_player_named_by_its_file_is_found_among_the_running_programs() {
        let all = [(4, 0, "System".to_string()), (8, 4, "spotify.exe".into()), (9, 8, "Spotify.exe".into()), (12, 4, "python.exe".into())];
        let path = |pid: u32| (pid != 8).then(|| format!(r"C:\Apps\{pid}\Spotify.exe"));
        let found = named_by_file("Spotify.exe", &all, path);
        assert_eq!(found.as_deref(), Some(r"C:\Apps\9\Spotify.exe"), "the first whose path Windows tells");
        for id in ["Spotify", "AIMP.exe", "python.exe", r"C:\Apps\Spotify.exe"] {
            assert_eq!(named_by_file(id, &all, path), None, "{id}");
        }
        // Its window names itself otherwise than its music does.
        let window = TaskWindow { aumid: Some("Spotify".into()), title: "A song".into(), ..win(7, r"C:\Apps\9\Spotify.exe") };
        let keys = PinKeys { aumid: Some("Spotify.exe".into()), exe: found };
        assert_eq!(first(&[window], &keys, "Spotify"), Some(7));
    }

    fn win(hwnd: isize, exe: &str) -> TaskWindow {
        TaskWindow { hwnd, title: format!("Window {hwnd}"), aumid: None, exe: exe.into() }
    }

    #[test]
    fn running_windows_match_by_aumid_or_exe_in_z_order() {
        let wins = vec![
            TaskWindow { hwnd: 10, title: "Top".into(), aumid: Some("App.One".into()), exe: r"C:\Apps\one.exe".into() },
            TaskWindow { hwnd: 20, title: "Older".into(), aumid: Some("App.One".into()), exe: r"C:\Apps\one.exe".into() },
            TaskWindow { hwnd: 30, title: "WeChat".into(), aumid: Some("WeChat.Runtime".into()), exe: r"C:\Program Files\Tencent\WeChat\WeChat.exe".into() },
            TaskWindow { hwnd: 40, title: "Edge".into(), aumid: Some("MSEdge".into()), exe: r"C:\Program Files\Edge\msedge.exe".into() },
            TaskWindow { hwnd: 50, title: "YouTube".into(), aumid: Some("MSEdge._crx_youtube".into()), exe: r"C:\Program Files\Edge\msedge.exe".into() },
            TaskWindow { hwnd: 60, title: "Host".into(), aumid: None, exe: r"C:\Windows\System32\python.exe".into() },
        ];
        let by_id = PinKeys { aumid: Some("app.one".into()), exe: None };
        assert_eq!(first(&wins, &by_id, ""), Some(10));
        assert_eq!(windows_of(&wins, &by_id, "").len(), 2);
        let by_exe = PinKeys { aumid: Some("WeChat.Shortcut".into()), exe: Some(r"C:\Program Files\Tencent\WeChat\WeChat.exe".into()) };
        assert_eq!(first(&wins, &by_exe, ""), Some(30));
        let by_fname = PinKeys { aumid: Some("WeChat.Shortcut".into()), exe: Some(r"C:\Other\WeChat.exe".into()) };
        assert_eq!(first(&wins, &by_fname, ""), Some(30));
        let pwa = PinKeys { aumid: Some("MSEdge._crx_other".into()), exe: Some(r"C:\Program Files\Edge\msedge.exe".into()) };
        assert_eq!(first(&wins, &pwa, "Other"), None);
        let pwa_hit = PinKeys { aumid: Some("MSEdge._crx_youtube".into()), exe: Some(r"C:\Program Files\Edge\msedge.exe".into()) };
        assert_eq!(first(&wins, &pwa_hit, "YouTube"), Some(50));
        let generic = PinKeys { aumid: Some("Other.Python".into()), exe: Some(r"D:\Tools\python.exe".into()) };
        assert_eq!(first(&wins, &generic, "Tool"), None);
        let short_name = PinKeys { aumid: Some("Custom.App".into()), exe: None };
        assert_eq!(first(&wins, &short_name, "App"), None);
        let exact_title = PinKeys { aumid: Some("Custom.WeChat".into()), exe: None };
        assert_eq!(first(&wins, &exact_title, "WeChat"), Some(30));
    }

    #[test]
    fn an_editor_gets_a_new_window_and_a_chat_app_comes_forward() {
        let (code, chat) = (win(1, r"C:\Apps\VS Code\Code.exe"), win(2, r"C:\Apps\Chat\Chat.exe"));
        assert_eq!(opening(&[&code], false, &[]), Opening::Launch);
        assert_eq!(opening(&[&chat], false, &[]), Opening::Activate(2));
        assert_eq!(opening(&[&chat], true, &[]), Opening::Launch, "asked for");
        assert_eq!(opening(&[], false, &[]), Opening::Launch);
        // Added in the settings file.
        assert_eq!(opening(&[&chat], false, &["chat".into()]), Opening::Launch);
        assert_eq!(opening(&[&chat], false, &["CHAT.EXE".into()]), Opening::Launch);
    }

    #[test]
    fn a_browsers_web_app_is_one_window() {
        let app = TaskWindow { aumid: Some("MSEdge._crx_youtube".into()), ..win(5, r"C:\Edge\msedge.exe") };
        assert_eq!(opening(&[&app], false, &[]), Opening::Activate(5));
        assert_eq!(opening(&[&win(6, r"C:\Edge\msedge.exe")], false, &[]), Opening::Launch);
    }

    #[test]
    fn windows_are_listed_when_there_is_a_choice() {
        let (code, chat, chat2) = (win(1, r"C:\Code.exe"), win(2, r"C:\Chat.exe"), win(3, r"C:\Chat.exe"));
        assert_eq!(open_windows(&[], &[]), Open::default());
        assert_eq!(open_windows(&[&chat], &[]), Open { running: true, listed: Vec::new() });
        assert_eq!(open_windows(&[&code], &[]).listed, [(1, "Window 1".to_string())]);
        assert_eq!(open_windows(&[&chat, &chat2], &[]).listed.len(), 2);
        assert_eq!(open_windows(&[&chat; 9], &[]).listed.len(), MOST_LISTED);
    }
}
