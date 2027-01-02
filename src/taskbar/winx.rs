//! The menu of a right-click on the dock's Start button: what Windows' own
//! Win+X menu has, in the dock's glass and above the button. Windows' opens in
//! the corner where its own Start was, and goes back there when it is moved
//! (#463). Its entries are shortcuts in a folder, with names in the user's
//! language, and people change them; so that folder is read each time.

use std::path::{Path, PathBuf};

use super::Host;
use super::bar::BarHit;
use super::buttons::{MenuCmd, MenuItem};
use super::geometry::Side;
use super::flyout::{self, MENU_ROW_H, MENU_SEP_H, MenuOf, PAD};
use super::launcher::power::{self, Power};
use crate::i18n::{tr, trf};
use crate::layout::RectI;

/// With fewer entries than this something is wrong: Windows' menu opens.
const FEWEST: usize = 5;
const GLYPH_POWER: char = '\u{E7E8}';
const GLYPH_SHIELD: char = '\u{E7EF}';

/// One entry: its shortcut and group (a folder's name).
#[derive(Clone, Debug, PartialEq, Eq)]
struct Entry {
    group: String,
    file: String,
}

/// As Windows shows them: the last group first, and each from its last entry.
fn in_order(mut all: Vec<Entry>) -> Vec<Entry> {
    all.retain(|e| e.file.to_ascii_lowercase().ends_with(".lnk"));
    all.sort_by(|a, b| (b.group.to_lowercase(), b.file.to_lowercase()).cmp(&(a.group.to_lowercase(), a.file.to_lowercase())));
    all
}

/// What the entry of this file name is for, if it is one of Windows' own.
fn glyph(file: &str) -> Option<char> {
    const KNOWN: [(&str, char); 17] = [
        ("powershell", '\u{E756}'),
        ("command prompt", '\u{E756}'),
        ("computer management", '\u{E977}'),
        ("disk management", '\u{EDA2}'),
        ("network", '\u{E774}'),
        ("device manager", '\u{E772}'),
        ("systemabout", '\u{E7F8}'),
        ("event viewer", '\u{E7BA}'),
        ("power", '\u{E83F}'),
        ("mobility", '\u{E7F4}'),
        ("apps", '\u{E71D}'),
        ("control panel", '\u{E713}'),
        ("task manager", '\u{E9D9}'),
        ("explorer", '\u{EC50}'),
        ("search", '\u{E721}'),
        ("run", '\u{E8A7}'),
        ("desktop", '\u{E8FC}'),
    ];
    let file = file.to_ascii_lowercase();
    KNOWN.iter().find(|(word, _)| file.contains(word)).map(|(_, g)| *g)
}

/// The console's two entries are told apart by their number only: 01 is the one
/// run as administrator. Whether `file` is a console, and that one.
fn console(file: &str) -> Option<bool> {
    let lower = file.to_ascii_lowercase();
    (lower.contains("powershell") || lower.contains("command prompt")).then(|| lower.starts_with("01"))
}

fn folder() -> Option<PathBuf> {
    Some(PathBuf::from(std::env::var_os("LOCALAPPDATA")?).join(r"Microsoft\Windows\WinX"))
}

fn names_in(dir: &Path) -> Vec<String> {
    std::fs::read_dir(dir).into_iter().flatten().filter_map(|e| e.ok()?.file_name().into_string().ok()).collect()
}

fn read(dir: &Path) -> Vec<Entry> {
    let all = names_in(dir).into_iter().flat_map(|group| names_in(&dir.join(&group)).into_iter().map(move |file| Entry { group: group.clone(), file }));
    in_order(all.collect())
}

/// Windows Terminal, which Windows puts in the consoles' place when it is there.
fn terminal() -> Option<String> {
    let p = PathBuf::from(std::env::var_os("LOCALAPPDATA")?).join(r"Microsoft\WindowsApps\wt.exe");
    // A link only Windows can read: it "exists" as such.
    std::fs::symlink_metadata(&p).is_ok().then(|| p.to_string_lossy().into_owned())
}

fn item(dir: &Path, e: &Entry, terminal: Option<&str>) -> MenuItem {
    let path = dir.join(&e.group).join(&e.file).to_string_lossy().into_owned();
    let own = || super::icons::shell_name(&path).unwrap_or_else(|| e.file.trim_end_matches(".lnk").to_string());
    let (name, cmd) = match (console(&e.file), terminal) {
        (None, _) => (own(), MenuCmd::Start(path)),
        (Some(admin), t) => {
            let (name, what) = t.map_or_else(|| (own(), path.clone()), |t| ("Terminal".to_string(), t.to_string()));
            if admin { (trf("{} (Admin)", &[&name]), MenuCmd::Admin(what)) } else { (name, MenuCmd::Start(what)) }
        }
    };
    let sign = if console(&e.file) == Some(true) { Some(GLYPH_SHIELD) } else { glyph(&e.file) };
    MenuItem::item(name, sign, None, false, cmd)
}

fn items(dir: &Path, entries: &[Entry]) -> Vec<MenuItem> {
    let terminal = terminal();
    let groups: Vec<&[Entry]> = entries.chunk_by(|a, b| a.group == b.group).collect();
    let mut out = Vec::new();
    for (k, group) in groups.iter().enumerate() {
        if k > 0 {
            out.push(MenuItem::separator());
        }
        // As in Windows' own, between the tools and "Desktop".
        if k + 1 == groups.len() {
            out.push(MenuItem::item(tr("Shut down or sign out").into(), Some(GLYPH_POWER), None, false, MenuCmd::PowerMenu));
        }
        out.extend(group.iter().map(|e| item(dir, e, terminal.as_deref())));
    }
    out
}

/// How high the menu gets (DIP): `rows` entries and `lines` between groups.
fn height(rows: usize, lines: usize) -> f32 {
    2.0 * PAD + rows as f32 * MENU_ROW_H + lines as f32 * MENU_SEP_H
}

/// Menus end where their button ends, which suits those at the dock's end. This
/// one stands in the middle above Start: what to place it by (px).
fn middle(button: RectI, width: f32, scale: f32, side: Side) -> RectI {
    if side.is_vertical() {
        return button;
    }
    let end = (button.left + button.right + (width * scale).round() as i32) / 2;
    RectI { left: end, right: end, ..button }
}

impl Host {
    /// Opens it on dock `i`; false when it can't, and Windows' own has to.
    pub(super) fn start_menu(&mut self, i: usize) -> bool {
        let (Some(dir), Some(b)) = (folder(), self.bars.get(i)) else { return false };
        let entries = read(&dir);
        let Some(anchor) = b.part_on_screen(BarHit::Start) else { return false };
        let room = flyout::menu_max_height(anchor, b.monitor.rect, b.monitor.scale, self.side);
        let groups = entries.chunk_by(|a, b| a.group == b.group).count();
        if entries.len() < FEWEST || height(entries.len() + 1, groups) > room {
            return false;
        }
        let anchor = middle(anchor, flyout::MENU_TASK_W, b.monitor.scale, self.side);
        self.toggle_menu(i, MenuOf::Start, items(&dir, &entries), Some(anchor), flyout::MENU_TASK_W);
        true
    }

    /// "Shut down or sign out": what of it, in a menu of its own, so that one
    /// wrong click doesn't end the day.
    pub(super) fn power_menu(&mut self, i: usize) {
        let items = [Power::SignOut].into_iter().chain(power::offered(power::can())).map(|p: Power| MenuItem::item(tr(p.name()).into(), Some(p.glyph()), None, false, MenuCmd::Power(p))).collect();
        let anchor = self.bars.get(i).and_then(|b| Some(middle(b.part_on_screen(BarHit::Start)?, flyout::MENU_TASK_W, b.monitor.scale, self.side)));
        self.toggle_menu(i, MenuOf::Power, items, anchor, flyout::MENU_TASK_W);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn e(group: &str, file: &str) -> Entry {
        Entry { group: group.into(), file: file.into() }
    }

    #[test]
    fn the_entries_come_as_windows_shows_them() {
        let all = vec![e("Group1", "1 - Desktop.lnk"), e("Group2", "1 - Run.lnk"), e("Group2", "5 - Task Manager.lnk"), e("Group2", "desktop.ini"), e("Group3", "01a - Windows PowerShell.lnk"), e("Group3", "10 - AppsAndFeatures.lnk")];
        let files: Vec<String> = in_order(all).into_iter().map(|e| e.file).collect();
        assert_eq!(files, ["10 - AppsAndFeatures.lnk", "01a - Windows PowerShell.lnk", "5 - Task Manager.lnk", "1 - Run.lnk", "1 - Desktop.lnk"]);
    }

    #[test]
    fn the_first_console_is_the_administrators() {
        assert_eq!(console("01a - Windows PowerShell.lnk"), Some(true));
        assert_eq!(console("02a - Windows PowerShell.lnk"), Some(false));
        assert_eq!(console("02 - Command Prompt.lnk"), Some(false));
        assert_eq!(console("10 - AppsAndFeatures.lnk"), None);
    }

    #[test]
    fn windows_own_entries_have_a_sign_and_others_none() {
        assert_eq!((glyph("08 - PowerAndSleep.lnk"), glyph("01a - Windows PowerShell.lnk")), (Some('\u{E83F}'), Some('\u{E756}')));
        assert_eq!(glyph("My tool.lnk"), None);
    }

    /// The menu as it is on this PC.
    #[test]
    #[ignore = "pictures to look at"]
    fn picture_start_menu() {
        unsafe {
            let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_APARTMENTTHREADED);
        }
        let dir = folder().unwrap();
        super::super::buttons::menu_shot("start-menu-winx", &items(&dir, &read(&dir)), flyout::MENU_TASK_W);
    }

    #[test]
    fn the_menu_stands_in_the_middle_above_start() {
        let button = RectI { left: 727, top: 1030, right: 785, bottom: 1080 };
        let screen = RectI { left: 0, top: 0, right: 1920, bottom: 1080 };
        let at = crate::taskbar::geometry::flyout_rect(middle(button, 260.0, 1.25, Side::Bottom), 325, 758, screen, 10, Side::Bottom);
        assert!(((at.left + at.right) - (button.left + button.right)).abs() <= 2, "{at:?}");
        assert_eq!(middle(button, 260.0, 1.25, Side::Left), button);
    }

    #[test]
    fn a_menu_is_as_high_as_its_rows_and_lines() {
        assert_eq!(height(18, 3), 2.0 * PAD + 18.0 * MENU_ROW_H + 3.0 * MENU_SEP_H);
    }
}
