//! The apps Windows knows and icons for results, read on a thread of their
//! own; and showing a file in its folder.

use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, Instant};

use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoTaskMemFree};
use windows::Win32::UI::Shell::{
    BHID_EnumItems, IEnumShellItems, IShellItem, SHCreateItemFromParsingName, SHGetIDListFromObject, SHOpenFolderAndSelectItems, SIGDN,
    SIGDN_NORMALDISPLAY, SIGDN_PARENTRELATIVEPARSING,
};
use windows::Win32::UI::WindowsAndMessaging::{ASFW_ANY, AllowSetForegroundWindow};
use windows::core::{HSTRING, Result, w};

use super::running::{app_keys, open_windows, windows_of};
use super::{AppItem, IconRead, News, Tell};
use crate::events::EventSender;
use crate::log;
use crate::taskbar::icon_helper::icon_pixels_aside;
use crate::taskbar::icons::shell_name;
use crate::taskbar::pins::valid_app_id;
use crate::taskbar::winwatch::enum_tasks;

/// So many icons are shown together at most, and none waits longer for others.
const TOGETHER: usize = 32;
const SOON: Duration = Duration::from_millis(90);

enum Ask {
    Apps,
    Windows { of: Vec<AppItem>, many: Vec<String> },
    Names(Vec<String>),
    Added(Vec<AppItem>),
    Icon { of: String, px: i32 },
}

/// Answers with `News::Apps`, `News::Windows`, `News::Names` and `News::Icons`.
pub struct Shell(Sender<Ask>);

impl Shell {
    pub fn start(tx: EventSender, tell: Tell) -> Shell {
        let (ask, asked) = channel();
        let spawned = std::thread::Builder::new().name("search-shell".into()).spawn(move || run(&asked, &tx, tell));
        if let Err(e) = spawned {
            log::debug(&format!("app search thread failed: {e}"));
        }
        Shell(ask)
    }

    pub fn apps(&self) {
        let _ = self.0.send(Ask::Apps);
    }

    /// The open windows of these apps; `many`: see `running::wants_new_window`.
    pub fn windows(&self, of: Vec<AppItem>, many: &[String]) {
        let _ = self.0.send(Ask::Windows { of, many: many.to_vec() });
    }

    /// What Start calls these pins.
    pub fn names(&self, of: Vec<String>) {
        let _ = self.0.send(Ask::Names(of));
    }

    /// Which of these came lately.
    pub fn added(&self, of: Vec<AppItem>) {
        let _ = self.0.send(Ask::Added(of));
    }

    pub fn icon(&self, of: &str, px: i32) {
        let _ = self.0.send(Ask::Icon { of: of.into(), px });
    }
}

fn run(asked: &Receiver<Ask>, tx: &EventSender, tell: Tell) {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
    }
    let mut next = None;
    while let Some(ask) = next.take().or_else(|| asked.recv().ok()) {
        match ask {
            Ask::Apps => match apps() {
                Ok(list) => tx.send(tell(News::Apps(list))),
                Err(e) => log::debug(&format!("listing apps failed: {e}")),
            },
            Ask::Windows { of, many } => {
                let all = enum_tasks();
                let open = |a: AppItem| {
                    let found = open_windows(&windows_of(&all, &app_keys(&a.id), &a.name), &many);
                    found.running.then_some((a.id, found))
                };
                let list: Vec<_> = of.into_iter().filter_map(open).collect();
                if !list.is_empty() {
                    tx.send(tell(News::Windows(list)));
                }
            }
            Ask::Names(of) => {
                let named = |e: String| shell_name(&e).map(|n| (e, n));
                tx.send(tell(News::Names(of.into_iter().filter_map(named).collect())));
            }
            Ask::Added(of) => tx.send(tell(News::Added(crate::taskbar::launcher::added::read(&of)))),
            // Without an icon the row keeps its plain glyph.
            Ask::Icon { of, px } => {
                let (icons, other) = read_together((of, px), asked, &icon_pixels_aside);
                next = other;
                if !icons.is_empty() {
                    tx.send(tell(News::Icons(icons)));
                }
            }
        }
    }
}

/// Reads the icon asked for, and those asked for right after it: they are
/// shown, and kept, together. Also what was asked then that is no icon.
fn read_together(first: (String, i32), asked: &Receiver<Ask>, read: &dyn Fn(&str, i32) -> Option<(u32, u32, Vec<u8>)>) -> (Vec<IconRead>, Option<Ask>) {
    let since = Instant::now();
    let (mut icons, mut now) = (Vec::new(), first);
    loop {
        let (of, px) = now;
        if let Some((w, h, pixels)) = read(&of, px) {
            icons.push(IconRead { of, size: (w, h), pixels });
        }
        if icons.len() >= TOGETHER || since.elapsed() >= SOON {
            return (icons, None);
        }
        now = match asked.try_recv() {
            Ok(Ask::Icon { of, px }) => (of, px),
            Ok(other) => return (icons, Some(other)),
            Err(_) => return (icons, None),
        };
    }
}

fn name_of(item: &IShellItem, kind: SIGDN) -> Option<String> {
    unsafe {
        let p = item.GetDisplayName(kind).ok()?;
        let s = p.to_string().ok();
        CoTaskMemFree(Some(p.0 as *const _));
        s.filter(|s| !s.is_empty())
    }
}

/// Every app in Windows' Applications folder (what Start lists).
fn apps() -> Result<Vec<AppItem>> {
    let mut out = Vec::new();
    unsafe {
        let folder: IShellItem = SHCreateItemFromParsingName(w!("shell:AppsFolder"), None)?;
        let items: IEnumShellItems = folder.BindToHandler(None, &BHID_EnumItems)?;
        loop {
            let mut next = [None];
            let mut got = 0;
            items.Next(&mut next, Some(&mut got))?;
            let Some(item) = next[0].take().filter(|_| got == 1) else { break };
            let both = (name_of(&item, SIGDN_NORMALDISPLAY), name_of(&item, SIGDN_PARENTRELATIVEPARSING));
            if let (Some(name), Some(id)) = both {
                if valid_app_id(&id) {
                    out.push(AppItem { name, id });
                }
            }
        }
    }
    Ok(out)
}

/// The apps Windows lists, as (name, AppUserModelID); none if they can't
/// be read. Call with COM started on this thread.
pub fn app_list() -> Vec<(String, String)> {
    match apps() {
        Ok(list) => list.into_iter().map(|a| (a.name, a.id)).collect(),
        Err(e) => {
            log::debug(&format!("listing apps failed: {e}"));
            Vec::new()
        }
    }
}

/// Opens the folder `path` is in, with it selected.
pub fn show_in_folder(path: &str) {
    let path = path.to_string();
    show_found_in_folder(move || Some(path));
}

/// The same for the file `find` comes up with, if it does. Both on a thread of
/// their own: Explorer answers only once its window is there, and until then
/// Start and the dock stood still (#556, #557).
pub fn show_found_in_folder(find: impl FnOnce() -> Option<String> + Send + 'static) {
    unsafe {
        let _ = AllowSetForegroundWindow(ASFW_ANY);
    }
    super::running::launch_in_background(move || {
        if let Some(path) = find() {
            select_in_explorer(&path);
        }
    });
}

/// Waits for Explorer, so never on the UI thread.
fn select_in_explorer(path: &str) {
    let shown = || -> Result<()> {
        unsafe {
            let item: IShellItem = SHCreateItemFromParsingName(&HSTRING::from(path), None)?;
            let list = SHGetIDListFromObject(&item)?;
            let done = SHOpenFolderAndSelectItems(list, None, 0);
            CoTaskMemFree(Some(list as *const _));
            done
        }
    };
    if let Err(e) = shown() {
        log::debug(&format!("showing a file in its folder failed: {e}"));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nobody_waits_for_a_folder_to_open() {
        let (go, wait) = channel::<()>();
        let (tell, told) = channel();
        show_found_in_folder(move || {
            let _ = wait.recv();
            let _ = tell.send(std::thread::current().id());
            None
        });
        // Here before the file is even looked for.
        assert!(told.try_recv().is_err());
        go.send(()).unwrap();
        let on = told.recv_timeout(std::time::Duration::from_secs(10)).unwrap();
        assert_ne!(on, std::thread::current().id());
    }

    #[test]
    fn icons_asked_for_at_once_come_together_and_nothing_else_is_lost() {
        let (ask, asked) = channel();
        let icon = |k: usize| (format!("app{k}"), 32);
        for k in 1..50 {
            let (of, px) = icon(k);
            ask.send(Ask::Icon { of, px }).unwrap();
        }
        ask.send(Ask::Apps).unwrap();
        // One app has no icon.
        let read = |of: &str, _: i32| (of != "app3").then(|| (1, 1, vec![0; 4]));
        let (icons, other) = read_together(icon(0), &asked, &read);
        assert_eq!((icons.len(), other.is_none()), (TOGETHER, true));
        assert_eq!(icons[3].of, "app4");
        let Ok(Ask::Icon { of, px }) = asked.recv() else { panic!("an icon is next") };
        let (icons, other) = read_together((of, px), &asked, &read);
        assert_eq!(icons.len(), 50 - 1 - TOGETHER);
        assert!(matches!(other, Some(Ask::Apps)));
    }

    /// Live check (run with --ignored): opens Windows' folder with Notepad
    /// selected, and says how long the click waits and how long Explorer takes.
    #[test]
    #[ignore = "opens a window of Explorer"]
    fn live_show_in_folder() {
        let notepad = r"C:\Windows\notepad.exe";
        let start = Instant::now();
        show_in_folder(notepad);
        let click = start.elapsed();
        unsafe {
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        }
        let start = Instant::now();
        select_in_explorer(notepad);
        println!("the click waits {click:?}, Explorer takes {:?}", start.elapsed());
        assert!(click < Duration::from_millis(20), "{click:?}");
    }

    /// Live check (run with --ignored): Windows lists its apps. Counts only.
    #[test]
    #[ignore]
    fn apps_are_listed_on_this_pc() {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        }
        let t = std::time::Instant::now();
        let list = apps().expect("apps");
        println!("{} apps in {} ms", list.len(), t.elapsed().as_millis());
        assert!(list.len() > 10);
    }
}
