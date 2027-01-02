//! The app buttons: what a click does, the glass menus (right click on an
//! app or the dock, and "more"), the windows flyout, and where a minimised
//! window animates to.

use std::cell::Cell;

use windows::Win32::Foundation::{LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::System::SystemServices::MK_LBUTTON;
use windows::Win32::Graphics::Direct2D::ID2D1Bitmap1;
use windows::Win32::System::SystemInformation::GetTickCount64;
use windows::Win32::System::Threading::GetCurrentThreadStackLimits;
use windows::Win32::UI::Input::KeyboardAndMouse::{TME_HOVER, TME_LEAVE};
use windows::Win32::UI::WindowsAndMessaging::{
    IsWindow, KillTimer, SHELLHOOKINFO, SetTimer, WM_CAPTURECHANGED, WM_CLOSE, WM_LBUTTONDBLCLK, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE, WM_RBUTTONUP, WM_TIMER,
};

use super::bar::{BarHit, ICON, TaskCell};
use super::flyout::{self, Flyout, FlyoutKind, JumpKind, MenuOf, MenuRowKind, RowHit};
use super::geometry;
use super::jumplist::{self, JumpAction};
use super::pins::{self, PinTarget};
use super::tasks::{self, Group, MiddleClick, PinKeys, TaskClick, TaskWindow, click_action, matches_pin};
use super::tray::host::Icon;
use super::{Host, LANG_MS, TIMER_FADE, TIMER_LANG, TIMER_TRAY_MENU, WM_MOUSEHOVER, WM_MOUSELEAVE, badges, bin, icons, lang, point, relaunch, track_leave, winwatch};
use crate::config::{BarApps, BarHide, Rgba, Theme};
use crate::controls::wifi::WifiNet;
use crate::events::AppEvent;
use crate::layout::{RectF, RectI};
use crate::log;
use crate::settings::edit::{save_key, toml_array};
use crate::ui::painter::{Align, Painter, TextStyle};
use crate::window::tray::TrayCommand;
use crate::i18n::{tr, trf};

/// The least size of the icon drawn grown under the pointer (px).
const LARGE_PX: i32 = 48;
/// The windows flyout lists at most this many.
const MAX_ROWS: usize = 12;
/// Segoe Fluent Icons' close glyph.
const GLYPH_CLOSE: char = '\u{E8BB}';
/// "End task": a stop sign.
const GLYPH_END: char = '\u{E71A}';
const CLOSE_SIZE: f32 = 10.0;
const ROW_TEXT: f32 = 13.0;
const HEADER_TEXT: f32 = 11.5;
const SEP_ALPHA: u8 = 0x22;
const ROW_INDENT: f32 = 12.0;
/// A menu line's leading icon or glyph (DIP), and the gap after it.
const MENU_ICON: f32 = 16.0;
const MENU_GLYPH: f32 = 14.0;
const MENU_GAP: f32 = 10.0;
const LOCK_SIZE: f32 = 11.0;
/// Segoe Fluent Icons for the menus.
const GLYPH_PIN: char = '\u{E718}';
const GLYPH_UNPIN: char = '\u{E77A}';
const GLYPH_SETTINGS: char = '\u{E713}';
const GLYPH_OPEN: char = '\u{E8A7}';
const GLYPH_LOCK: char = '\u{E72E}';
const GLYPH_BIN: char = '\u{E74D}';
const GLYPH_TASKBAR: char = '\u{E75B}';
const GLYPH_PAUSE: char = '\u{E769}';
const GLYPH_PLAY: char = '\u{E768}';
const GLYPH_REFRESH: char = '\u{E72C}';
/// The pulse the island's own Task Manager tab wears too.
const GLYPH_TASK_MANAGER: char = '\u{E9D9}';
const TASK_MANAGER_EXE: &str = "taskmgr.exe";
/// How long a dock click steers a window's minimise or restore animation (ms).
const MIN_BAR_MS: u64 = 3000;
/// Recent windows kept in `MOVING` so overlapping clicks still answer while busy.
const RECENT_MOVING: usize = 8;

/// A line of an app's right-click menu.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum TaskLine {
    Pin,
    Unpin,
    ShowInFolder,
    CloseOne,
    CloseAll,
    /// Ends the app's programs, as Windows' taskbar can.
    EndTask,
}

impl TaskLine {
    fn label(self) -> &'static str {
        match self {
            TaskLine::Pin => k!("Pin to taskbar"),
            TaskLine::Unpin => k!("Unpin from taskbar"),
            TaskLine::ShowInFolder => k!("Show in folder"),
            TaskLine::CloseOne => k!("Close window"),
            TaskLine::CloseAll => k!("Close all windows"),
            TaskLine::EndTask => k!("End task"),
        }
    }

    fn glyph(self) -> char {
        match self {
            TaskLine::Pin => GLYPH_PIN,
            TaskLine::Unpin => GLYPH_UNPIN,
            TaskLine::ShowInFolder => '\u{E838}',
            TaskLine::CloseOne | TaskLine::CloseAll => GLYPH_CLOSE,
            TaskLine::EndTask => GLYPH_END,
        }
    }
}

/// An app's menu: pin or unpin, optionally show its executable in its folder
/// (when Shift is held), and close its `windows` that can be closed; with
/// `end_task` (Windows' own switch for it), end it too.
fn task_lines(pinned: bool, windows: usize, end_task: bool, show_in_folder: bool) -> Vec<TaskLine> {
    let pin = if pinned { TaskLine::Unpin } else { TaskLine::Pin };
    let mut v = vec![pin];
    if show_in_folder {
        v.push(TaskLine::ShowInFolder);
    }
    match windows {
        0 => {}
        1 => v.push(TaskLine::CloseOne),
        _ => v.push(TaskLine::CloseAll),
    }
    if windows > 0 && end_task {
        v.push(TaskLine::EndTask);
    }
    v
}

/// A line of the dock's own right-click menu: PixelPerch's commands (also on
/// the tray icon's menu, which can be hidden), with the dock's own between.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum DockLine {
    /// Install the update that is ready.
    Update,
    /// Windows' Task Manager, as on Windows' own taskbar menu.
    TaskManager,
    Settings,
    /// Pause the notch, or show it again while paused.
    Pause(bool),
    /// Turn the dock's auto-hide on or off.
    Autohide(bool),
    WindowsTaskbar,
    Restart,
    Quit,
}

impl DockLine {
    fn label(self) -> &'static str {
        match self {
            DockLine::Update => k!("Install update"),
            DockLine::TaskManager => k!("Task Manager"),
            DockLine::Settings => k!("Settings"),
            DockLine::Pause(paused) => if paused { k!("Show notch") } else { k!("Pause notch") },
            DockLine::Autohide(on) => if on { k!("Turn auto-hide on") } else { k!("Turn auto-hide off") },
            DockLine::WindowsTaskbar => k!("Show Windows' taskbar"),
            DockLine::Restart => k!("Restart"),
            DockLine::Quit => k!("Quit"),
        }
    }

    fn glyph(self) -> Option<char> {
        match self {
            DockLine::Update => None,
            DockLine::TaskManager => Some(GLYPH_TASK_MANAGER),
            DockLine::Settings => Some(GLYPH_SETTINGS),
            DockLine::Pause(paused) => Some(if paused { GLYPH_PLAY } else { GLYPH_PAUSE }),
            DockLine::Autohide(on) => Some(if on { GLYPH_UNPIN } else { GLYPH_PIN }),
            DockLine::WindowsTaskbar => Some(GLYPH_TASKBAR),
            DockLine::Restart => Some(GLYPH_REFRESH),
            DockLine::Quit => Some(GLYPH_CLOSE),
        }
    }

    fn cmd(self) -> MenuCmd {
        match self {
            DockLine::Update => MenuCmd::Run(TrayCommand::Update),
            DockLine::TaskManager => MenuCmd::Start(TASK_MANAGER_EXE.into()),
            DockLine::Settings => MenuCmd::Run(TrayCommand::OpenSettings),
            DockLine::Pause(_) => MenuCmd::Run(TrayCommand::TogglePause),
            DockLine::Autohide(on) => MenuCmd::SetAutohide(on),
            DockLine::WindowsTaskbar => MenuCmd::Run(TrayCommand::ShowWindowsTaskbar),
            DockLine::Restart => MenuCmd::Run(TrayCommand::Restart),
            DockLine::Quit => MenuCmd::Run(TrayCommand::Quit),
        }
    }
}

/// The dock menu's lines, top to bottom: a ready update first, Task Manager,
/// then Settings and Pause, auto-hide, Windows' taskbar back while ours replaces
/// it, and Restart and Quit last.
fn dock_lines(paused: bool, hides: bool, windows_taskbar: bool, update: bool) -> Vec<DockLine> {
    let mut v = Vec::new();
    if update {
        v.push(DockLine::Update);
    }
    v.push(DockLine::TaskManager);
    v.push(DockLine::Settings);
    v.push(DockLine::Pause(paused));
    v.push(DockLine::Autohide(!hides));
    if windows_taskbar {
        v.push(DockLine::WindowsTaskbar);
    }
    v.push(DockLine::Restart);
    v.push(DockLine::Quit);
    v
}

/// Whether "End task" is on in Windows (Settings, System, Advanced or For
/// developers). Newer Windows keeps it a key deeper than older.
fn windows_offers_end_task() -> bool {
    use crate::controls::registry::read_number;
    use windows::core::w;
    let name = w!("TaskbarEndTask");
    let now = read_number(w!(r"Software\Microsoft\Windows\CurrentVersion\Explorer\Advanced\TaskbarDeveloperSettings"), name);
    now.or_else(|| read_number(w!(r"Software\Microsoft\Windows\CurrentVersion\Explorer\Advanced"), name)) == Some(1)
}

/// The programs to end, each once, from the app's windows' (process id,
/// program path). Never PixelPerch (`own`), and never Explorer: that would
/// take the desktop and taskbar down; its windows are closed instead.
fn to_end(running: &[(u32, &str)], own: u32) -> Vec<u32> {
    let mut v: Vec<u32> = Vec::new();
    for &(pid, exe) in running {
        let explorer = exe.rsplit('\\').next().is_some_and(|n| n.eq_ignore_ascii_case("explorer.exe"));
        if pid != 0 && pid != own && !explorer && !v.contains(&pid) {
            v.push(pid);
        }
    }
    v
}

/// Ends a program the person asked to end. Fails quietly for ones running
/// as administrator.
fn end_program(pid: u32) {
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::System::Threading::{OpenProcess, PROCESS_TERMINATE, TerminateProcess};
    unsafe {
        match OpenProcess(PROCESS_TERMINATE, false, pid) {
            Ok(h) => {
                if let Err(e) = TerminateProcess(h, 1) {
                    log::debug(&format!("taskbar: end task failed: {e}"));
                }
                let _ = CloseHandle(h);
            }
            Err(e) => log::debug(&format!("taskbar: end task not allowed: {e}")),
        }
    }
}

/// Where to look for an app's icon, best first: its pin, its app id, its
/// program. For our own windows the program comes first: its embedded icon
/// is always current, unlike the package's logo.
fn icon_order(pin: Option<String>, entry: Option<String>, exe: &str, own_exe: &str, window: Option<String>, custom: Option<String>) -> Vec<String> {
    let ours = !exe.is_empty() && exe.eq_ignore_ascii_case(own_exe);
    let mut v: Vec<String> = Vec::with_capacity(5);
    if ours {
        v.push(exe.to_string());
    }
    // A program with no icon inside: its window's own comes first (#49).
    v.extend(window.filter(|_| !ours));
    v.extend(pin);
    // An icon the app set on its window: after the pin, as Windows' taskbar
    // keeps a pinned app's icon (#63).
    v.extend(custom.filter(|_| !ours));
    v.extend(entry);
    if !ours {
        v.push(exe.to_string());
    }
    v
}

/// Whether an app's button shows its window's own icon: when its program
/// has none inside (#49), or when the app set another one on its window
/// (picked in its settings, or a web app's, #63). An app that names itself
/// with an app id (a packaged app, a browser) keeps the icon Windows shows
/// for that id, as Windows' taskbar does.
fn uses_window_icon(program_has_icon: bool, named: bool, custom: bool) -> bool {
    !program_has_icon || (custom && !named)
}

/// What opens a running window's app: a packaged app or a browser's web app
/// (#54) by its id, else its program.
fn window_launch(w: &TaskWindow) -> Option<String> {
    match w.aumid.as_deref() {
        Some(id) if id.contains('!') || tasks::is_web_app(id) => Some(pins::entry_for_window(w)),
        _ if !w.exe.is_empty() => Some(w.exe.clone()),
        _ => Some(pins::entry_for_window(w)).filter(|e| !e.is_empty()),
    }
}

/// What a menu line does. Apps are named by group key: the list may change
/// while the menu is up.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum MenuCmd {
    TogglePin(String),
    ShowInFolder(String),
    CloseAll(String),
    EndTask(String),
    Launch(String),
    Jump(JumpAction),
    Open(String),
    Run(TrayCommand),
    SetAutohide(bool),
    /// Start this program (one already running then shows itself).
    Start(String),
    /// Type with this keyboard layout.
    Language(isize),
    OpenBin,
    EmptyBin,
    JoinWifi(WifiNet),
    /// A page of Windows' Settings.
    Page(&'static str),
    /// Open this as administrator; Windows asks first.
    Admin(String),
    /// The menu with what ends the session.
    PowerMenu,
    Power(super::launcher::power::Power),
}

pub(super) struct MenuItem {
    kind: MenuRowKind,
    label: String,
    glyph: Option<char>,
    icon: Option<ID2D1Bitmap1>,
    /// The app in front, in the "more" list.
    bold: bool,
    /// A lock at the end: a network with a password.
    locked: bool,
    cmd: Option<MenuCmd>,
}

impl MenuItem {
    pub(super) fn item(label: String, glyph: Option<char>, icon: Option<ID2D1Bitmap1>, bold: bool, cmd: MenuCmd) -> Self {
        Self { kind: MenuRowKind::Item, label, glyph, icon, bold, locked: false, cmd: Some(cmd) }
    }

    pub(super) fn locked(self, locked: bool) -> Self {
        Self { locked, ..self }
    }

    pub(super) fn header(label: String) -> Self {
        Self { kind: MenuRowKind::Header, label, ..Self::separator() }
    }

    pub(super) fn note(label: String) -> Self {
        Self { kind: MenuRowKind::Note, label, ..Self::separator() }
    }

    pub(super) fn separator() -> Self {
        Self { kind: MenuRowKind::Separator, label: String::new(), glyph: None, icon: None, bold: false, locked: false, cmd: None }
    }
}

/// Draws a menu's lines, `width` DIP wide.
fn paint_menu(p: &mut Painter, items: &[MenuItem], width: f32, theme: &Theme) {
    let kinds: Vec<MenuRowKind> = items.iter().map(|it| it.kind).collect();
    let (rows, _) = flyout::menu_layout(&kinds, width);
    for (r, it) in rows.iter().zip(items) {
        match it.kind {
            MenuRowKind::Header => {
                let st = TextStyle { size: HEADER_TEXT, weight: 600, color: theme.subtext, align: Align::Left, ..TextStyle::default() };
                p.text(&it.label, RectF { x: r.x + ROW_INDENT, y: r.y + 3.0, w: r.w - 2.0 * ROW_INDENT, h: r.h - 3.0 }, &st);
            }
            MenuRowKind::Note => {
                let st = TextStyle { size: ROW_TEXT, color: theme.text, align: Align::Left, ellipsis: false, ..TextStyle::default() };
                p.text(&it.label, RectF { x: r.x + ROW_INDENT, w: r.w - 2.0 * ROW_INDENT, ..*r }, &st);
            }
            MenuRowKind::Separator => {
                let line = RectF { x: r.x + ROW_INDENT, y: r.y + (r.h - 1.0) / 2.0, w: r.w - 2.0 * ROW_INDENT, h: 1.0 };
                p.round_rect(line, 0.0, Rgba(theme.text.0, theme.text.1, theme.text.2, SEP_ALPHA));
            }
            MenuRowKind::Item => {
                let lead = RectF { x: r.x + ROW_INDENT, y: r.y + (r.h - MENU_ICON) / 2.0, w: MENU_ICON, h: MENU_ICON };
                if let Some(bmp) = &it.icon {
                    p.crisp_image(bmp, lead);
                } else if let Some(g) = it.glyph {
                    p.icon(g, lead, MENU_GLYPH, theme.text);
                }
                let mut end = r.x + r.w - ROW_INDENT;
                if it.locked {
                    p.icon(GLYPH_LOCK, RectF { x: end - MENU_ICON, ..lead }, LOCK_SIZE, theme.subtext);
                    end -= MENU_ICON + MENU_GAP;
                }
                let st = TextStyle { size: ROW_TEXT, weight: if it.bold { 600 } else { 400 }, color: theme.text, align: Align::Left, ..TextStyle::default() };
                let tx = lead.x + MENU_ICON + MENU_GAP;
                p.text(&it.label, RectF { x: tx, w: end - tx, ..*r }, &st);
            }
        }
    }
}

/// A picture of a menu, for looking at.
#[cfg(test)]
pub(super) fn menu_shot(name: &str, items: &[MenuItem], width: f32) {
    let kinds: Vec<MenuRowKind> = items.iter().map(|it| it.kind).collect();
    let (_, (w, h)) = flyout::menu_layout(&kinds, width);
    crate::ui::painter::shot::take(name, w as u32, h as u32, |p| {
        let theme = p.theme.clone();
        paint_menu(p, items, width, &theme);
    });
}

/// The Recycle Bin's menu: nothing to empty, nothing offered.
fn bin_lines(full: bool) -> &'static [(&'static str, char, MenuCmd)] {
    const LINES: [(&str, char, MenuCmd); 2] = [(k!("Open"), GLYPH_OPEN, MenuCmd::OpenBin), (k!("Empty Recycle Bin"), GLYPH_BIN, MenuCmd::EmptyBin)];
    if full { &LINES } else { &LINES[..1] }
}

fn section_title(raw: &str) -> String {
    match raw {
        "Tasks" => tr("Tasks").to_string(),
        "Pinned" => tr("Pinned").to_string(),
        "Recent" => tr("Recent").to_string(),
        "Frequent" => tr("Frequent").to_string(),
        other => other.to_string(),
    }
}

pub(super) fn now_ms() -> u64 {
    unsafe { GetTickCount64() }
}

/// An open flyout and what it shows.
pub(super) struct OpenFlyout {
    pub flyout: Flyout,
    /// The bar it hangs from, and its anchor (screen px).
    pub bar: usize,
    pub anchor: RectI,
    /// A windows flyout's windows, one per row.
    pub rows: Vec<isize>,
    /// A menu's lines.
    pub items: Vec<MenuItem>,
    pub menu_width: f32,
    pub hover: Option<RowHit>,
    /// Leave tracking is on.
    pub tracking: bool,
    /// The "^" flyout's icons, one per cell.
    pub tray: Vec<Icon>,
}

impl OpenFlyout {
    /// The "^" flyout with `tray`'s icons.
    pub fn tray(flyout: Flyout, bar: usize, anchor: RectI, tray: Vec<Icon>) -> OpenFlyout {
        OpenFlyout { flyout, bar, anchor, rows: Vec::new(), items: Vec::new(), menu_width: flyout::MENU_W, hover: None, tracking: false, tray }
    }

    /// Start or Search, whose content is `Host::launcher`.
    pub fn launcher(flyout: Flyout, bar: usize, anchor: RectI) -> OpenFlyout {
        OpenFlyout { flyout, bar, anchor, rows: Vec::new(), items: Vec::new(), menu_width: flyout::MENU_W, hover: None, tracking: false, tray: Vec::new() }
    }

    pub(super) fn is_launcher(&self) -> bool {
        matches!(self.flyout.kind, FlyoutKind::Start | FlyoutKind::Search)
    }

    fn is_menu(&self) -> bool {
        matches!(self.flyout.kind, FlyoutKind::Menu(_))
    }

    pub(super) fn is_overflow(&self) -> bool {
        self.flyout.kind == FlyoutKind::TrayOverflow
    }

    /// What is under a point (DIP), and the part a hover lights up.
    fn hit(&self, x: f32, y: f32) -> Option<(RowHit, RectF)> {
        if self.is_overflow() {
            let cells = flyout::overflow_cells(self.tray.len());
            let i = flyout::menu_hit(&cells, x, y)?;
            return Some((RowHit::Open(i), cells[i]));
        }
        if self.is_menu() {
            let kinds: Vec<MenuRowKind> = self.items.iter().map(|it| it.kind).collect();
            let (rows, _) = flyout::menu_layout(&kinds, self.menu_width);
            let i = flyout::menu_hit_kinds(&rows, &kinds, x, y)?;
            return Some((RowHit::Open(i), rows[i]));
        }
        let rows = flyout::row_rects(self.rows.len(), flyout::LIST_W);
        let h = flyout::row_hit(&rows, x, y)?;
        Some((h, flyout::hit_rect(&rows, h)?))
    }
}

impl Host {
    /// The size (px) bar `i` draws app icons at, and the one for its zoom.
    fn icon_px(&self, i: usize) -> (i32, i32) {
        let scale = self.bars[i].monitor.scale;
        (icons::native_icon_px(ICON, scale), LARGE_PX.max(icons::native_icon_px(ICON * 2.0, scale)))
    }

    /// The Recycle Bin's button, as full as it was last seen.
    pub(super) fn bin_cell(&mut self, i: usize) -> TaskCell {
        const KEY: &str = "recycle bin";
        let (px, large_px) = self.icon_px(i);
        let sources = bin::icon_sources(self.bin_full);
        let icon = self.icons.get(&self.dev, KEY, &sources, px);
        let large = if self.cfg.zoom { self.icons.get_zoom(&self.dev, KEY, &sources, px, large_px) } else { None };
        TaskCell { icon, large, badge: None, running: false, active: false, flashing: false }
    }

    /// One button per app, for a bar at `scale`.
    pub(super) fn task_cells(&mut self, i: usize) -> Vec<TaskCell> {
        let (px, large_px) = self.icon_px(i);
        let active = self.tasks.active();
        let groups = self.bar_groups(i);
        let mut out = Vec::with_capacity(groups.len());
        for g in &groups {
            let sources = self.icon_sources(g);
            let icon = self.icons.get(&self.dev, &g.key, &sources, px);
            let large = if self.cfg.zoom { self.icons.get_zoom(&self.dev, &g.key, &sources, px, large_px) } else { None };
            let unread = if self.cfg.badges { self.badges.count(&self.app_ids(g)) } else { 0 };
            out.push(TaskCell {
                icon,
                large,
                badge: badges::label(unread),
                running: !g.windows.is_empty(),
                active: active.is_some_and(|a| g.windows.contains(&a)),
                flashing: g.flashing,
            });
        }
        out
    }

    /// Whether each dock shows only its own screen's windows.
    pub(super) fn apart(&self) -> bool {
        self.cfg.apps != BarApps::All && self.bars.len() > 1
    }

    /// The apps dock `i` shows, in order (a button's number is its index).
    pub(super) fn bar_groups(&self, i: usize) -> Vec<Group> {
        if !self.apart() {
            return self.tasks.groups().to_vec();
        }
        let id = &self.bars[i].monitor.id;
        // A window not placed yet shows everywhere rather than nowhere.
        tasks::on_screen(self.tasks.groups(), self.cfg.apps == BarApps::Screen, |w| self.screens.get(&w).is_none_or(|s| s == id))
    }

    /// The ids (lower case) an app's notifications can carry.
    pub(super) fn app_ids(&self, g: &Group) -> Vec<String> {
        let pin = self.pin_entry(g).and_then(|e| match pins::pin_target(&e) {
            PinTarget::App(id) => Some(id),
            PinTarget::Path(_) => None,
        });
        let windows = g.windows.iter().filter_map(|h| self.tasks.window(*h)?.aumid.clone());
        windows.chain(pin).chain([g.key.clone()]).map(|s| s.to_lowercase()).collect()
    }

    /// The app in front has shown what it had to say.
    pub(super) fn saw_active(&mut self) {
        let g = self.tasks.active().and_then(|a| self.tasks.group_of(a)).map(|k| self.tasks.groups()[k].clone());
        if let Some(g) = g {
            let ids = self.app_ids(&g);
            self.badges.saw(&ids);
        }
    }

    /// Win and a digit: app `n`, on the main dock.
    pub(super) fn on_number(&mut self, n: usize, new_window: bool) {
        let Some(i) = self.main_bar() else { return };
        let Some(g) = self.bar_groups(i).get(n).cloned() else { return };
        self.close_peek();
        match tasks::number_action(&g, self.tasks.active().filter(|_| !self.past_view)) {
            _ if new_window => self.launch_group(&g),
            TaskClick::Launch | TaskClick::Choose => self.launch_group(&g),
            TaskClick::Activate(h) => self.bring(h, i),
            TaskClick::Minimize(h) => self.tuck_away(h, i),
        }
    }

    fn pin_entry(&self, g: &Group) -> Option<String> {
        let slot = g.pin?;
        self.cfg.pinned.as_ref()?.get(slot).cloned()
    }

    pub(super) fn first_window(&self, g: &Group) -> Option<&TaskWindow> {
        g.windows.first().and_then(|h| self.tasks.window(*h))
    }

    /// Where an app's icon can come from, best first.
    fn icon_sources(&self, g: &Group) -> Vec<String> {
        let own = std::env::current_exe().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default();
        match self.first_window(g) {
            Some(w) if winwatch::is_this_program(w.hwnd) => {
                // By its process: started by another spelling of its path, our
                // own program looked like someone else's. The window's icon is
                // there for when none of the others can be read (#261).
                let mut v = icon_order(self.pin_entry(g), Some(pins::entry_for_window(w)), &own, &own, None, None);
                v.push(icons::window_source(w.hwnd));
                v
            }
            Some(w) => {
                let has_icon = icons::has_icon(&w.exe);
                let named = w.aumid.as_deref().is_some_and(|id| !tasks::is_web_app(id));
                let custom = if has_icon && !named { icons::custom_window_icon(w.hwnd, &w.exe) } else { None };
                let window = (!has_icon).then(|| icons::window_source(w.hwnd));
                let custom = custom.filter(|_| uses_window_icon(has_icon, named, true)).map(|icon| icons::custom_source(w.hwnd, icon));
                let mut v = icon_order(self.pin_entry(g), Some(pins::entry_for_window(w)), &w.exe, &own, window, custom);
                // As on Windows: the icon the window asks for (a browser
                // profile's, with its picture), unless it's under a pin.
                if let Some(icon) = self.own_relaunch(g).and_then(relaunch::icon) {
                    v.insert(0, icon);
                }
                v
            }
            None => self.pin_entry(g).into_iter().collect(),
        }
    }

    /// The window whose own icon, name and command the button takes, as on
    /// Windows' taskbar: an unpinned app's first window, when it names its
    /// own app id (they come with one).
    fn own_relaunch(&self, g: &Group) -> Option<isize> {
        let w = self.first_window(g).filter(|_| g.pin.is_none())?;
        w.aumid.as_ref().filter(|a| !a.is_empty()).map(|_| w.hwnd)
    }

    /// What opens the app (and what pinning it saves): its pin, else its
    /// packaged app id, else its program.
    pub(super) fn launch_entry(&self, g: &Group) -> Option<String> {
        if let Some(e) = self.pin_entry(g) {
            return Some(e);
        }
        window_launch(self.first_window(g)?)
    }

    /// The app's name as Start shows it, else its window's title, else its
    /// program's.
    fn group_name(&self, g: &Group) -> String {
        if let Some(name) = self.own_relaunch(g).and_then(|h| relaunch::of_window(h)?.1) {
            return name;
        }
        let shell = self
            .pin_entry(g)
            .into_iter()
            .chain(self.first_window(g).map(pins::entry_for_window))
            .filter(|e| matches!(pins::pin_target(e), PinTarget::App(_)) || e.to_lowercase().ends_with(".lnk"))
            .find_map(|e| icons::shell_name(&e));
        shell
            .or_else(|| self.first_window(g).map(|w| w.title.clone()).filter(|t| !t.is_empty()))
            .or_else(|| self.pin_entry(g).and_then(|e| icons::shell_name(&e)))
            .or_else(|| self.first_window(g).and_then(|w| std::path::Path::new(&w.exe).file_stem().map(|s| s.to_string_lossy().into_owned())))
            .unwrap_or_else(|| g.key.clone())
    }

    /// The application's own display name for the menu's launch row (never a
    /// document or channel window title).
    fn app_menu_name(&self, g: &Group) -> String {
        if let Some(name) = self.own_relaunch(g).and_then(|h| relaunch::of_window(h)?.1) {
            return name;
        }
        let shell = self
            .pin_entry(g)
            .into_iter()
            .chain(self.first_window(g).map(pins::entry_for_window))
            .filter(|e| matches!(pins::pin_target(e), PinTarget::App(_)) || e.to_lowercase().ends_with(".lnk"))
            .find_map(|e| icons::shell_name(&e));
        let exe = self
            .first_window(g)
            .map(|w| w.exe.clone())
            .filter(|e| !e.is_empty())
            .or_else(|| self.pin_entry(g).and_then(|e| pins::keys_for(&e).exe));
        shell
            .or_else(|| exe.as_deref().and_then(crate::taskmgr::sys::file_description))
            .or_else(|| exe.as_deref().and_then(|p| std::path::Path::new(p).file_stem().map(|s| s.to_string_lossy().into_owned())))
            .unwrap_or_else(|| self.group_name(g))
    }

    /// A left click on app `g` (anchor: its button on screen, for the
    /// windows flyout).
    pub(super) fn click_task(&mut self, i: usize, g: usize, anchor: Option<RectI>) {
        let Some(group) = self.bar_groups(i).get(g).cloned() else { return };
        match click_action(&group, self.tasks.active().filter(|_| !self.past_view), winwatch::is_minimised) {
            TaskClick::Launch => self.launch_group(&group),
            TaskClick::Activate(h) => self.bring(h, i),
            TaskClick::Minimize(h) => self.tuck_away(h, i),
            TaskClick::Choose => self.choose_window(i, g, &group.key, anchor),
        }
    }

    /// A click with the middle button on app `g`, `pressed` being the key of
    /// the app it went down on.
    pub(super) fn middle_click(&mut self, i: usize, g: usize, pressed: Option<&str>) {
        let Some(group) = self.bar_groups(i).get(g).cloned() else { return };
        match tasks::middle_action(&group, self.tasks.active(), self.cfg.middle_close) {
            MiddleClick::New => self.launch_group(&group),
            // Slid here from another app: nothing is closed by accident.
            _ if pressed != Some(group.key.as_str()) => {}
            MiddleClick::Close(h) => {
                self.tip.hide();
                if let Err(e) = winwatch::request_close(h) {
                    log::debug(&format!("taskbar: closing with the middle button failed: {e}"));
                }
                self.look_again();
            }
            MiddleClick::Choose => {
                let anchor = self.bars[i].part_on_screen(BarHit::Task(g));
                self.choose_window(i, g, &group.key, anchor);
            }
            MiddleClick::Nothing => {}
        }
    }

    /// The windows of app `g` to choose from: as previews, or listed when
    /// there are more than fit.
    fn choose_window(&mut self, i: usize, g: usize, key: &str, anchor: Option<RectI>) {
        if let Some(a) = anchor
            && !(g < self.bars[i].shown_tasks() && self.show_peek(i, g))
        {
            self.toggle_windows_flyout(i, key, a);
        }
    }

    /// Opens the app (a new window when it's running), or opens Settings
    /// when the button belongs to PixelPerch itself (#223).
    pub(super) fn launch_group(&self, g: &Group) {
        let (own_exe, own_aumid) = own_identity();
        let pin_keys = self.pin_entry(g).map(|e| pins::keys_for(&e));
        if is_own_group(pin_keys.as_ref(), self.first_window(g), own_exe, own_aumid.as_deref()) {
            self.tx.send(AppEvent::Run(TrayCommand::OpenSettings));
            return;
        }
        // A window that says how it's reopened (a browser: in its profile).
        if let Some((l, _)) = self.own_relaunch(g).and_then(relaunch::of_window)
            && relaunch::open(&l)
        {
            return;
        }
        let Some(e) = self.launch_entry(g) else { return };
        if !pins::launch(&e)
            && let Some(w) = self.first_window(g)
            && !w.exe.is_empty()
            && w.exe != e
        {
            pins::launch(&w.exe);
        }
    }

    /// Right click on app `g`: Jump List (if any), launch new window, pin or
    /// unpin, and close its windows.
    pub(super) fn task_menu(&mut self, i: usize, g: usize, shift: bool) {
        let Some(group) = self.bar_groups(i).get(g).cloned() else { return };
        let key = group.key.clone();
        let jl = jumplist::load_for_group(self.first_window(&group), self.pin_entry(&group).as_deref());
        // The icons have their own time: a slow list doesn't take it.
        let deadline = std::time::Instant::now() + jumplist::LOAD_BUDGET;
        let anchor = self.bars[i].part_on_screen(BarHit::Task(g));
        // Windows lets nobody but an administrator close or end those of a
        // program run as one: not offered, rather than doing nothing (#281).
        let closable = group.windows.iter().filter(|w| !winwatch::is_administrators(**w)).count();
        // Only looked for with Shift: the shell is asked, which takes a moment.
        let folder_target = shift.then(|| self.program_of(&group)).flatten();
        let base_lines = task_lines(group.pin.is_some(), closable, windows_offers_end_task(), folder_target.is_some());
        let fixed_items = 1 + base_lines.len();
        let section_meta: Vec<(usize, JumpKind, bool)> = jl
            .sections
            .iter()
            .map(|s| {
                let kind = match s.title.as_str() {
                    jumplist::PINNED => JumpKind::Pinned,
                    jumplist::TASKS => JumpKind::Tasks,
                    _ => JumpKind::Other,
                };
                (s.items.len(), kind, !s.title.is_empty())
            })
            .collect();
        let keep = if let Some(a) = anchor {
            let max_h = flyout::menu_max_height(a, self.bars[i].monitor.rect, self.bars[i].monitor.scale, self.bars[i].side);
            flyout::fit_jump_sections(&section_meta, fixed_items, max_h)
        } else {
            section_meta.iter().map(|s| s.0).collect()
        };
        let fitted: Vec<_> = jl
            .sections
            .into_iter()
            .zip(keep)
            .filter_map(|(mut s, k)| {
                if k == 0 {
                    return None;
                }
                s.items.truncate(k);
                Some(s)
            })
            .collect();
        let has_jump = !fitted.is_empty();
        let icon_px = icons::native_icon_px(MENU_ICON, self.bars[i].monitor.scale);
        let app_icon = self.icons.get(&self.dev, &group.key, &self.icon_sources(&group), icon_px);

        let mut items = Vec::new();
        for (idx, section) in fitted.into_iter().enumerate() {
            if idx > 0 {
                items.push(MenuItem::separator());
            }
            if !section.title.is_empty() {
                items.push(MenuItem::header(section_title(&section.title)));
            }
            for item in section.items {
                let icon = if std::time::Instant::now() < deadline {
                    jumplist::load_item_icon(&self.dev, &item, icon_px).or_else(|| app_icon.clone())
                } else {
                    app_icon.clone()
                };
                items.push(MenuItem::item(item.label, None, icon, false, MenuCmd::Jump(item.action)));
            }
        }
        if has_jump {
            items.push(MenuItem::separator());
        }
        items.push(MenuItem::item(self.app_menu_name(&group), None, app_icon, false, MenuCmd::Launch(key.clone())));
        for l in base_lines {
            let cmd = match l {
                TaskLine::Pin | TaskLine::Unpin => MenuCmd::TogglePin(key.clone()),
                TaskLine::ShowInFolder => MenuCmd::ShowInFolder(folder_target.clone().unwrap_or_default()),
                TaskLine::CloseOne | TaskLine::CloseAll => MenuCmd::CloseAll(key.clone()),
                TaskLine::EndTask => MenuCmd::EndTask(key.clone()),
            };
            items.push(MenuItem::item(tr(l.label()).to_string(), Some(l.glyph()), None, false, cmd));
        }

        let width = if has_jump { flyout::MENU_TASK_W } else { flyout::MENU_W };
        self.toggle_menu(i, MenuOf::Task(key), items, anchor, width);
    }

    /// The program file behind an app on the dock; none for apps from the Store.
    fn program_of(&self, group: &Group) -> Option<String> {
        self.pin_entry(group).as_deref().and_then(pins::program_file).filter(|p| std::path::Path::new(p).is_file()).or_else(|| {
            self.first_window(group)
                .filter(|w| !w.aumid.as_deref().is_some_and(|id| id.contains('!')) && !w.exe.to_ascii_lowercase().contains("\\windowsapps\\"))
                .and_then(|w| pins::program_file(&w.exe))
        })
    }

    /// The apps that didn't fit, with their icons; picking one acts like a
    /// click on it.
    pub(super) fn more_menu(&mut self, i: usize) {
        let shown = self.bars[i].shown_tasks();
        let hidden: Vec<Group> = self.bar_groups(i).into_iter().skip(shown).collect();
        if hidden.is_empty() {
            return;
        }
        let px = icons::native_icon_px(MENU_ICON, self.bars[i].monitor.scale);
        let active = self.tasks.active();
        let mut items = Vec::with_capacity(hidden.len());
        for g in &hidden {
            let sources = self.icon_sources(g);
            let icon = self.icons.get(&self.dev, &g.key, &sources, px);
            items.push(MenuItem::item(
                self.group_name(g),
                None,
                icon,
                active.is_some_and(|a| g.windows.contains(&a)),
                MenuCmd::Open(g.key.clone()),
            ));
        }
        let anchor = self.bars[i].part_on_screen(BarHit::More);
        self.toggle_menu(i, MenuOf::More, items, anchor, flyout::MENU_W);
    }

    /// Right click on the Recycle Bin.
    pub(super) fn bin_menu(&mut self, i: usize) {
        let items = bin_lines(self.bin_full).iter().map(|(label, glyph, cmd)| MenuItem::item(tr(label).into(), Some(*glyph), None, false, cmd.clone())).collect();
        let anchor = self.bars[i].part_on_screen(BarHit::Bin);
        self.toggle_menu(i, MenuOf::Bin, items, anchor, flyout::MENU_W);
    }

    /// The keyboard languages, the one in use in bold; picking one switches.
    pub(super) fn lang_menu(&mut self, i: usize) {
        // The menu takes the focus: the switch goes to the app in front now.
        let front = winwatch::foreground().filter(|h| !self.is_ours(*h)).or(self.front);
        self.lang_target = front.unwrap_or_default();
        let items = lang::rows(&lang::installed(), lang::current_hkl())
            .into_iter()
            .map(|(hkl, label, bold)| MenuItem::item(label, None, None, bold, MenuCmd::Language(hkl)))
            .collect();
        let anchor = self.bars[i].part_on_screen(BarHit::Lang);
        self.toggle_menu(i, MenuOf::Lang, items, anchor, flyout::MENU_W);
    }

    /// Right click on the dock itself, at (`x`, `y`) in bar `i` (client px).
    /// PixelPerch's own commands are here as well as on the tray icon, so the
    /// icon can be hidden without losing Settings, Pause, Restart and Quit.
    pub(super) fn dock_menu(&mut self, i: usize, x: i32, y: i32) {
        let hides = self.cfg.hiding() != BarHide::Off;
        let update = matches!(crate::update::status(), crate::update::Status::Ready(_));
        let items = dock_lines(super::paused(), hides, super::enabled(), update)
            .into_iter()
            .map(|l| MenuItem::item(tr(l.label()).into(), l.glyph(), None, l == DockLine::Update, l.cmd()))
            .collect();
        let b = &self.bars[i];
        let anchor = geometry::pointer_anchor(b.rect, b.rect.left + x, b.rect.top + y, b.side.is_vertical());
        self.toggle_menu(i, MenuOf::Dock, items, Some(anchor), flyout::MENU_W);
    }

    /// Right click on a tray icon whose app can't be reached for its own menu.
    pub(super) fn silent_menu(&mut self, i: usize, icon: &Icon, anchor: Option<RectI>) {
        let open = MenuItem::item(tr("Open").into(), Some(GLYPH_OPEN), None, false, MenuCmd::Start(icon.exe.clone()));
        self.toggle_menu(i, MenuOf::Tray(icon.id), vec![open], anchor, flyout::MENU_W);
    }

    /// Opens a glass menu beside `anchor`, or closes it when it's already
    /// open (or only just closed).
    pub(super) fn toggle_menu(&mut self, i: usize, of: MenuOf, items: Vec<MenuItem>, anchor: Option<RectI>, width: f32) {
        let Some(anchor) = anchor else { return };
        let kind = FlyoutKind::Menu(of);
        if let Some(f) = self.flyout.as_ref().filter(|f| f.flyout.kind == kind) {
            let same = f.bar == i;
            self.close_flyout();
            if same {
                return;
            }
        }
        let last = self.last_close.as_ref().filter(|(_, b, _)| *b == i).map(|(k, _, t)| (k, *t));
        if !flyout::should_reopen(last, &kind, now_ms()) {
            return;
        }
        self.show_menu(i, kind, items, anchor, width);
    }

    /// Other lines for the open menu: drawn in place when they take the same
    /// room, else on a new sheet of glass.
    pub(super) fn change_menu(&mut self, items: Vec<MenuItem>) {
        let Some(f) = self.flyout.as_mut().filter(|f| f.is_menu()) else { return };
        if f.items.iter().map(|it| it.kind).eq(items.iter().map(|it| it.kind)) {
            f.items = items;
            if let Some(f) = &self.flyout {
                self.draw_menu(f);
            }
            return;
        }
        let (i, kind, anchor, width) = (f.bar, f.flyout.kind.clone(), f.anchor, f.menu_width);
        self.show_menu(i, kind, items, anchor, width);
    }

    fn show_menu(&mut self, i: usize, kind: FlyoutKind, items: Vec<MenuItem>, anchor: RectI, width: f32) {
        let kinds: Vec<MenuRowKind> = items.iter().map(|it| it.kind).collect();
        let (_, size) = flyout::menu_layout(&kinds, width);
        match Flyout::open(&self.dev, &self.theme, kind, anchor, &self.bars[i].monitor, self.side, size) {
            Ok(f) => {
                let open = OpenFlyout { flyout: f, bar: i, anchor, rows: Vec::new(), items, menu_width: width, hover: None, tracking: false, tray: Vec::new() };
                self.draw_menu(&open);
                open.flyout.show();
                self.replace_flyout(open);
            }
            Err(e) => log::debug(&format!("taskbar menu failed: {e}")),
        }
    }

    fn draw_menu(&self, f: &OpenFlyout) {
        let res = f.flyout.draw(&self.dev, &self.text, &self.theme, |p| paint_menu(p, &f.items, f.menu_width, &self.theme));
        if let Err(e) = res {
            log::debug(&format!("taskbar menu draw failed: {e}"));
        }
    }

    /// Saves one of the dock's settings; the change arrives with the config.
    pub(super) fn save(&self, key: &str, value: &str) {
        if let Err(e) = save_key("taskbar", key, value) {
            log::debug(&format!("taskbar: {e}"));
        }
    }

    /// Does what a menu line says.
    fn run_menu(&mut self, i: usize, cmd: MenuCmd) {
        let groups = self.bar_groups(i);
        let find = |key: &str| groups.iter().position(|g| g.key == key);
        match cmd {
            MenuCmd::TogglePin(key) => {
                if let Some(g) = find(&key) {
                    self.toggle_pin(&groups[g]);
                }
            }
            MenuCmd::CloseAll(key) => {
                if let Some(g) = find(&key) {
                    groups[g].windows.iter().for_each(|w| winwatch::close(*w));
                }
            }
            MenuCmd::ShowInFolder(path) => {
                if !path.is_empty() {
                    crate::search::shell::show_in_folder(&path);
                }
            }
            MenuCmd::EndTask(key) => {
                if let Some(g) = find(&key) {
                    self.end_task(&groups[g]);
                    self.sweep_tray_soon(self.bars[i].hwnd);
                }
            }
            MenuCmd::Launch(key) => {
                if let Some(g) = find(&key) {
                    self.launch_group(&groups[g]);
                }
            }
            MenuCmd::Jump(action) => {
                jumplist::launch_item(&action);
            }
            MenuCmd::Open(key) => {
                if let Some(g) = find(&key) {
                    let anchor = self.bars[i].part_on_screen(BarHit::More);
                    self.click_task(i, g, anchor);
                }
            }
            MenuCmd::Run(c) => self.tx.send(AppEvent::Run(c)),
            MenuCmd::Start(exe) => crate::controls::system::open(&exe),
            MenuCmd::OpenBin => bin::open(),
            MenuCmd::EmptyBin => bin::empty(),
            MenuCmd::JoinWifi(net) => self.join_wifi(net),
            MenuCmd::Page(page) => crate::controls::system::open(page),
            MenuCmd::Admin(what) => pins::launch_as_admin(&what),
            MenuCmd::PowerMenu => self.power_menu(i),
            MenuCmd::Power(p) => super::launcher::power::run(p, self.bars[i].hwnd),
            MenuCmd::SetAutohide(on) => self.save("autohide", if on { "true" } else { "false" }),
            MenuCmd::Language(hkl) => {
                lang::switch_to(self.lang_target, hkl);
                // The app takes it a moment later; the label follows then.
                unsafe {
                    SetTimer(Some(self.bars[i].hwnd), TIMER_LANG, LANG_MS, None);
                }
            }
        }
    }

    /// Ends the app's programs; Explorer's windows are only closed.
    fn end_task(&self, g: &Group) {
        use windows::Win32::Foundation::HWND;
        use windows::Win32::System::Threading::GetCurrentProcessId;
        use windows::Win32::UI::WindowsAndMessaging::GetWindowThreadProcessId;
        let running: Vec<(u32, &str, isize)> = g
            .windows
            .iter()
            .map(|&h| {
                let mut pid = 0u32;
                unsafe {
                    GetWindowThreadProcessId(HWND(h as *mut _), Some(&mut pid));
                }
                (pid, self.tasks.window(h).map_or("", |w| w.exe.as_str()), h)
            })
            .collect();
        let pids: Vec<(u32, &str)> = running.iter().map(|&(p, e, _)| (p, e)).collect();
        let ending = to_end(&pids, unsafe { GetCurrentProcessId() });
        for &(pid, _, h) in &running {
            if !ending.contains(&pid) {
                winwatch::close(h);
            }
        }
        ending.into_iter().for_each(end_program);
    }

    fn toggle_pin(&mut self, g: &Group) {
        let list = self.cfg.pinned.clone().unwrap_or_default();
        let unpinned = g.pin.and_then(|slot| list.get(slot).cloned());
        let new = match g.pin {
            Some(slot) => pins::pinned_without(&list, slot),
            None => match self.launch_entry(g) {
                Some(e) => pins::pinned_with(&list, &e),
                None => return,
            },
        };
        self.set_pinned(new);
        // Off Windows' own taskbar too, or Start still offers to unpin it (#38).
        if let Some(entry) = unpinned {
            let done = pins::unpin_from_windows(&entry);
            log::debug(&format!("taskbar: unpinned in Windows too: {done}"));
        }
    }

    /// Saves the pins and shows them at once (the config reload that
    /// follows then changes nothing).
    pub(super) fn set_pinned(&mut self, list: Vec<String>) {
        if let Err(e) = save_key("taskbar", "pinned", &toml_array(&list)) {
            log::debug(&format!("taskbar: {e}"));
            return;
        }
        self.cfg.pinned = Some(list);
        self.load_pins();
        self.redraw_all();
    }

    fn group_windows(&self, key: &str) -> Vec<isize> {
        self.tasks.groups().iter().find(|g| g.key == key).map(|g| g.windows.iter().take(MAX_ROWS).copied().collect()).unwrap_or_default()
    }

    /// A click on an app with several windows: opens its list, or closes it
    /// when it's already open (or only just closed).
    fn toggle_windows_flyout(&mut self, i: usize, key: &str, anchor: RectI) {
        let kind = FlyoutKind::Windows(key.to_string());
        if let Some(f) = self.flyout.as_ref().filter(|f| f.flyout.kind == kind) {
            let same = f.bar == i;
            self.close_flyout();
            if same {
                return;
            }
        }
        let last = self.last_close.as_ref().filter(|(_, b, _)| *b == i).map(|(k, _, t)| (k, *t));
        if flyout::should_reopen(last, &kind, now_ms()) {
            self.show_windows_flyout(i, key, anchor);
        }
    }

    /// Opens (or replaces) the windows list of app `key`.
    fn show_windows_flyout(&mut self, i: usize, key: &str, anchor: RectI) {
        let rows = self.group_windows(key);
        if rows.is_empty() {
            self.close_flyout();
            return;
        }
        let size = (flyout::LIST_W, flyout::list_height(rows.len()));
        let kind = FlyoutKind::Windows(key.to_string());
        match Flyout::open(&self.dev, &self.theme, kind, anchor, &self.bars[i].monitor, self.side, size) {
            Ok(f) => {
                let open = OpenFlyout { flyout: f, bar: i, anchor, rows, items: Vec::new(), menu_width: flyout::MENU_W, hover: None, tracking: false, tray: Vec::new() };
                self.draw_windows_flyout(&open);
                open.flyout.show();
                self.replace_flyout(open);
            }
            Err(e) => log::debug(&format!("taskbar flyout failed: {e}")),
        }
    }

    fn draw_windows_flyout(&self, f: &OpenFlyout) {
        let rows = flyout::row_rects(f.rows.len(), flyout::LIST_W);
        let active = self.tasks.active();
        let items: Vec<(String, bool)> =
            f.rows.iter().map(|h| (self.tasks.window(*h).map(|w| w.title.clone()).unwrap_or_default(), Some(*h) == active)).collect();
        let theme = &self.theme;
        let res = f.flyout.draw(&self.dev, &self.text, theme, |p| {
            for (r, (title, front)) in rows.iter().zip(&items) {
                let st = TextStyle {
                    size: ROW_TEXT,
                    weight: if *front { 600 } else { 400 },
                    color: theme.text,
                    align: Align::Left,
                    ..TextStyle::default()
                };
                let text = RectF { x: r.x + ROW_INDENT, w: r.w - ROW_INDENT - flyout::CLOSE_W, ..*r };
                p.text(if title.is_empty() { tr("Untitled window") } else { title }, text, &st);
                let close = RectF { x: r.x + r.w - flyout::CLOSE_W, w: flyout::CLOSE_W, ..*r };
                p.icon(GLYPH_CLOSE, close, CLOSE_SIZE, theme.subtext);
            }
        });
        if let Err(e) = res {
            log::debug(&format!("taskbar flyout draw failed: {e}"));
        }
    }

    /// The tip of app button `g`: its window's title, or how many it has.
    pub(super) fn task_tip(&self, i: usize, g: usize) -> String {
        let Some(group) = self.bar_groups(i).get(g).cloned() else { return String::new() };
        let name = self.group_name(&group);
        match group.windows.as_slice() {
            [] => name,
            [one] => self.tasks.window(*one).map(|w| w.title.clone()).filter(|t| !t.is_empty()).unwrap_or(name),
            many => trf("{} — {} windows", &[&name, &many.len()]),
        }
    }

    /// Keeps an open windows list in step with the app's windows.
    pub(super) fn refresh_flyout(&mut self) {
        let Some(f) = &self.flyout else { return };
        let FlyoutKind::Windows(key) = &f.flyout.kind else { return };
        let rows = self.group_windows(key);
        if rows == f.rows {
            self.draw_windows_flyout(f);
        } else if rows.len() < 2 {
            // Nothing left to choose between.
            self.close_flyout();
        } else {
            let (i, anchor, key) = (f.bar, f.anchor, key.clone());
            self.show_windows_flyout(i, &key, anchor);
        }
    }

    /// Puts `open` up in place of any flyout showing (which fades away).
    pub(super) fn replace_flyout(&mut self, open: OpenFlyout) {
        self.launcher_closes();
        if let Some(old) = self.flyout.replace(open) {
            self.tip.hide();
            let was_launcher = old.is_launcher();
            self.fade(old.flyout);
            // The dock that came out with Start goes back.
            if was_launcher {
                self.refresh_hiding();
            }
        }
    }

    /// Closes the flyout, remembering it so a click on its button right
    /// after doesn't reopen it.
    pub(super) fn close_flyout(&mut self) {
        self.launcher_closes();
        if let Some(f) = self.flyout.take() {
            let was_tray = f.is_overflow();
            let bar = f.bar;
            if was_tray {
                self.tip.hide();
            }
            self.last_close = Some((f.flyout.kind.clone(), bar, now_ms()));
            self.fade(f.flyout);
            // The "^" points back into the screen.
            if was_tray && bar < self.bars.len() {
                self.redraw(bar);
            }
        }
    }

    /// Lets a closed flyout shrink and fade before its window goes.
    fn fade(&mut self, mut f: Flyout) {
        f.fade_out();
        self.fading.push(f);
        if let Some(b) = self.bars.first() {
            unsafe {
                SetTimer(Some(b.hwnd), TIMER_FADE, flyout::FADE_MS, None);
            }
        }
    }

    /// The fade is over: the closed flyouts' windows go.
    pub(super) fn drop_faded(&mut self) {
        self.fading.clear();
        if let Some(b) = self.bars.first() {
            unsafe {
                let _ = KillTimer(Some(b.hwnd), TIMER_FADE);
            }
        }
    }

    /// Messages for the open flyout's window.
    pub(super) fn on_flyout(&mut self, msg: u32, wp: WPARAM, lp: LPARAM) -> Option<LRESULT> {
        if self.flyout.as_ref().is_some_and(OpenFlyout::is_launcher) {
            return self.on_launcher(msg, wp, lp);
        }
        let overflow = self.flyout.as_ref().is_some_and(OpenFlyout::is_overflow);
        let icon_at = |f: &OpenFlyout| {
            let (px, py) = point(lp);
            let (x, y) = f.flyout.to_dip(px, py);
            match f.hit(x, y) {
                Some((RowHit::Open(k), _)) => Some(k),
                _ => None,
            }
        };
        match msg {
            WM_LBUTTONDOWN if overflow => {
                let icon = self.flyout.as_ref().and_then(icon_at);
                self.flyout_press(icon, point(lp));
            }
            WM_MOUSEMOVE if overflow && wp.0 & MK_LBUTTON.0 as usize != 0 && self.flyout_press.is_some() => {
                let f = self.flyout.as_ref()?;
                let (hwnd, over) = (f.flyout.hwnd, icon_at(f));
                self.flyout_drag(hwnd, point(lp), over);
            }
            // The end of a drag isn't a click.
            WM_LBUTTONUP if overflow && self.flyout_release() => {}
            WM_CAPTURECHANGED if overflow => {
                self.flyout_release();
            }
            WM_MOUSEMOVE => {
                self.flyout_press = None;
                let f = self.flyout.as_mut()?;
                let (px, py) = point(lp);
                let (x, y) = f.flyout.to_dip(px, py);
                let found = f.hit(x, y);
                let hit = found.map(|(h, _)| h);
                if !f.tracking {
                    track_leave(f.flyout.hwnd, TME_LEAVE);
                    f.tracking = true;
                }
                if hit != f.hover {
                    f.hover = hit;
                    f.flyout.show_hover(found.map(|(_, r)| r), &self.theme);
                    if overflow {
                        self.tip.hide();
                        if hit.is_some() {
                            // Hover tracking ends with each hover: armed again per icon.
                            track_leave(f.flyout.hwnd, TME_HOVER | TME_LEAVE);
                        }
                    }
                }
            }
            WM_MOUSEHOVER if overflow => self.on_overflow_hover(),
            WM_MOUSELEAVE => {
                if overflow {
                    self.tip.hide();
                }
                let f = self.flyout.as_mut()?;
                f.tracking = false;
                if f.hover.take().is_some() {
                    f.flyout.show_hover(None, &self.theme);
                }
            }
            WM_LBUTTONUP | WM_LBUTTONDBLCLK | WM_RBUTTONUP if self.flyout.as_ref().is_some_and(OpenFlyout::is_overflow) => {
                self.overflow_click(msg, lp);
            }
            WM_LBUTTONUP => {
                let f = self.flyout.as_ref()?;
                let (px, py) = point(lp);
                let (x, y) = f.flyout.to_dip(px, py);
                let hit = f.hit(x, y).map(|(h, _)| h);
                if f.is_menu() {
                    if let Some(RowHit::Open(k)) = hit
                        && let Some(cmd) = f.items.get(k).and_then(|it| it.cmd.clone())
                    {
                        let bar = f.bar;
                        // The networks stay, to say whether it was joined.
                        if !matches!(cmd, MenuCmd::JoinWifi(_)) {
                            self.close_flyout();
                        }
                        self.run_menu(bar, cmd);
                    }
                    return Some(LRESULT(0));
                }
                match hit {
                    Some(RowHit::Open(r)) => {
                        let (h, bar) = (f.rows[r], f.bar);
                        // Activate first, while the flyout still holds the focus:
                        // not from another thread, as `bring` does.
                        self.note_button(h, bar);
                        winwatch::activate(h);
                        self.close_flyout();
                    }
                    Some(RowHit::Close(r)) => winwatch::close(f.rows[r]),
                    None => {}
                }
            }
            WM_CLOSE => self.on_flyout_left(),
            WM_TIMER if wp.0 == TIMER_TRAY_MENU => self.on_tray_menu_timer(),
            _ => return None,
        }
        Some(LRESULT(0))
    }

    /// `HSHELL_GETMINRECT`: a window is minimising; it animates into its
    /// app's button (or into "more"), as `button_of` picks it.
    ///
    /// Any program can send the dock this message with any number as lParam
    /// (GHSA-grp4-h77j-fgxm), and a forged one looks the same as the real one.
    /// The real one comes from Windows, which copies SHELLHOOKINFO onto this
    /// thread's stack above the running code, so a pointer anywhere else is
    /// refused before it is read or written. One that lands on the stack by
    /// luck is still only written to when it names a window of the dock's.
    pub(super) fn min_rect(&self, lp: isize) -> LRESULT {
        answer_min_rect(lp, |h| self.button_of(h))
    }

    /// Where window `h` minimises to and is restored from, on screen: its
    /// button on the dock it was just clicked on, else on the dock of its own
    /// screen, else on the first dock.
    fn button_of(&self, h: isize) -> Option<RectI> {
        let docks: Vec<&str> = self.bars.iter().map(|b| b.monitor.id.as_str()).collect();
        let i = pick_min_bar(&docks, h, self.window_monitor(h).as_deref(), self.min_bar, now_ms())?;
        let key = self.tasks.group_of(h).map(|g| self.tasks.groups()[g].key.as_str());
        let bar = &self.bars[i];
        bar.part_on_screen(min_rect_hit(&self.bar_groups(i), h, key, bar.shown_tasks())?)
    }

    /// The screen `h` is on: the one last seen while it was on screen
    /// (minimised windows are parked off-screen), else a direct lookup for one
    /// not seen yet.
    fn window_monitor(&self, h: isize) -> Option<String> {
        if let Some(id) = self.screens.get(&h) {
            return Some(id.clone());
        }
        use windows::Win32::Foundation::HWND;
        use windows::Win32::Graphics::Gdi::{MONITOR_DEFAULTTONULL, MonitorFromWindow};
        // Null for a window already parked at (-32000, -32000), so pick_min_bar
        // falls back to the first dock instead of a random edge.
        let mon = unsafe { MonitorFromWindow(HWND(h as *mut _), MONITOR_DEFAULTTONULL) };
        crate::monitors::info_for(mon).map(|m| m.id)
    }

    /// Remembers where `h`'s button is before the dock minimises or restores
    /// it: Windows asks a moment later, often while the dock is still busy
    /// with the click (`min_rect_while_busy`). `bar` is the dock it was asked on.
    pub(super) fn note_button(&mut self, h: isize, bar: usize) {
        let now = now_ms();
        self.min_bar = Some((h, bar, now));
        if let Some(r) = self.button_of(h) {
            let mut recent = MOVING.get();
            record_moving(&mut recent, h, r, now);
            MOVING.set(recent);
        }
    }

    /// Brings window `h` forward, out of its button when it is minimised.
    /// Restores off the UI thread so this thread stays free to answer
    /// `HSHELL_GETMINRECT` while Windows animates the restore (#473).
    pub(super) fn bring(&mut self, h: isize, bar: usize) {
        self.note_button(h, bar);
        winwatch::activate_aside(h);
    }

    /// Minimises window `h` into its button.
    fn tuck_away(&mut self, h: isize, bar: usize) {
        self.note_button(h, bar);
        winwatch::minimize(h);
    }

    /// Whether `h` is one of our own windows (their activation isn't a
    /// window change for the dock).
    pub(super) fn is_ours(&self, h: isize) -> bool {
        self.bars.iter().any(|b| b.hwnd.0 as isize == h)
            || self.peek.as_ref().is_some_and(|p| p.hwnd.0 as isize == h)
            || self.flyout.as_ref().is_some_and(|f| f.flyout.hwnd.0 as isize == h)
            || self.fading.iter().any(|f| f.hwnd.0 as isize == h)
            || self.handoff.is_hwnd(h)
    }
}

/// Which dock a window minimises to or restores from: the one its button was
/// just clicked on, else the dock on its screen, else the first dock.
fn pick_min_bar(bar_monitors: &[&str], hwnd: isize, window_monitor: Option<&str>, clicked: Option<(isize, usize, u64)>, now_ms: u64) -> Option<usize> {
    if bar_monitors.is_empty() {
        return None;
    }
    if let Some((clicked_hwnd, bar, at)) = clicked
        && clicked_hwnd == hwnd
        && bar < bar_monitors.len()
        && now_ms.saturating_sub(at) <= MIN_BAR_MS
    {
        return Some(bar);
    }
    if let Some(mon) = window_monitor
        && let Some(i) = bar_monitors.iter().position(|id| *id == mon)
    {
        return Some(i);
    }
    Some(0)
}

/// Which part of a dock a minimising or restoring window animates to: its
/// app's button on that dock, or "more" when the button overflowed.
fn min_rect_hit(groups: &[Group], hwnd: isize, group_key: Option<&str>, shown: usize) -> Option<BarHit> {
    let g = groups
        .iter()
        .position(|g| g.windows.contains(&hwnd))
        .or_else(|| group_key.and_then(|k| groups.iter().position(|g| g.key == k)))?;
    Some(if g < shown { BarHit::Task(g) } else { BarHit::More })
}

fn own_identity() -> &'static (String, Option<String>) {
    static OWN: std::sync::OnceLock<(String, Option<String>)> = std::sync::OnceLock::new();
    OWN.get_or_init(|| {
        let exe = std::env::current_exe().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default();
        (exe, winwatch::own_aumid())
    })
}

/// Whether a dock button's pin or open window belongs to this PixelPerch copy.
fn is_own_group(pin: Option<&PinKeys>, window: Option<&TaskWindow>, own_exe: &str, own_aumid: Option<&str>) -> bool {
    let own_win = TaskWindow { hwnd: 0, title: String::new(), aumid: own_aumid.map(str::to_string), exe: own_exe.to_string() };
    if pin.is_some_and(|p| matches_pin(&own_win, p)) {
        return true;
    }
    let own_pin = PinKeys { aumid: own_aumid.map(str::to_string), exe: (!own_exe.is_empty()).then(|| own_exe.to_string()) };
    window.is_some_and(|w| matches_pin(w, &own_pin))
}

type MovingEntry = Option<(isize, RectI, u64)>;

thread_local! {
    /// Recent windows the dock minimised or brought forward, and their buttons.
    static MOVING: Cell<[MovingEntry; RECENT_MOVING]> = const { Cell::new([None; RECENT_MOVING]) };
}

/// Drops cached button rects when the docks are rebuilt, moved, or torn down.
pub(super) fn clear_moving() {
    MOVING.set([None; RECENT_MOVING]);
}

/// Stores `(hwnd, rect, at)` at the front of `recent`, keeping the newest
/// `RECENT_MOVING` distinct windows so overlapping clicks don't evict each other.
fn record_moving(recent: &mut [MovingEntry; RECENT_MOVING], hwnd: isize, rect: RectI, at: u64) {
    let mut next = [None; RECENT_MOVING];
    next[0] = Some((hwnd, rect, at));
    let mut dst = 1;
    for entry in recent.iter().copied().flatten() {
        if entry.0 != hwnd && dst < RECENT_MOVING {
            next[dst] = Some(entry);
            dst += 1;
        }
    }
    *recent = next;
}

/// Looks up a fresh cached rect for `hwnd` within `MIN_BAR_MS`.
fn find_moving(recent: &[MovingEntry; RECENT_MOVING], hwnd: isize, now: u64) -> Option<RectI> {
    recent
        .iter()
        .copied()
        .flatten()
        .find(|&(h, _, at)| h == hwnd && now.saturating_sub(at) <= MIN_BAR_MS)
        .map(|(_, r, _)| r)
}

/// `HSHELL_GETMINRECT` while the host runs and can't be asked. Left without an
/// answer, Windows restores the window from nowhere, and Windows 10 may then
/// not draw it at all (#363).
pub(super) fn min_rect_while_busy(lp: isize) -> LRESULT {
    let recent = MOVING.get();
    let now = now_ms();
    answer_min_rect(lp, |h| find_moving(&recent, h, now))
}

/// Writes where `button_of` says the window in the SHELLHOOKINFO at `lp` goes.
/// Never inlined: its frame has to lie below the caller's.
#[inline(never)]
fn answer_min_rect(lp: isize, button_of: impl FnOnce(isize) -> Option<RectI>) -> LRESULT {
    let here = 0u8;
    let (mut low, mut high) = (0usize, 0usize);
    unsafe { GetCurrentThreadStackLimits(&mut low, &mut high) };
    if !minrect_on_our_stack(lp as usize, &here as *const u8 as usize, high) {
        return LRESULT(0);
    }
    let info = lp as *mut SHELLHOOKINFO;
    // SAFETY: `info` is aligned and lies whole in the committed, live part
    // of this thread's stack (where Windows puts the real SHELLHOOKINFO),
    // so reading it cannot fault.
    let hwnd = unsafe { (*info).hwnd };
    if !unsafe { IsWindow(Some(hwnd)) }.as_bool() {
        return LRESULT(0);
    }
    let Some(r) = button_of(hwnd.0 as isize) else { return LRESULT(0) };
    unsafe {
        (*info).rc = RECT { left: r.left, top: r.top, right: r.right, bottom: r.bottom };
    }
    LRESULT(1)
}

/// True when a SHELLHOOKINFO at `p` is aligned and lies whole between this
/// call's own stack frame (`here`) and the top of the thread's stack (`high`).
fn minrect_on_our_stack(p: usize, here: usize, high: usize) -> bool {
    p % std::mem::align_of::<SHELLHOOKINFO>() == 0 && p > here && p.checked_add(std::mem::size_of::<SHELLHOOKINFO>()).is_some_and(|end| end <= high)
}

#[cfg(test)]
mod tests {
    #[test]
    fn an_empty_bin_offers_nothing_to_empty() {
        let labels = |full| super::bin_lines(full).iter().map(|(label, ..)| *label).collect::<Vec<_>>();
        assert_eq!(labels(true), ["Open", "Empty Recycle Bin"]);
        assert_eq!(labels(false), ["Open"]);
    }

    #[test]
    fn a_window_the_dock_restores_has_its_place_while_the_dock_is_busy() {
        use crate::layout::RectI;
        use std::hint::black_box;
        use windows::Win32::UI::WindowsAndMessaging::{GetDesktopWindow, SHELLHOOKINFO};
        let (h, r) = (unsafe { GetDesktopWindow() }, RectI { left: 10, top: 20, right: 58, bottom: 68 });
        // As Windows does it: SHELLHOOKINFO further up this thread's stack.
        let ask = || {
            let mut info = SHELLHOOKINFO { hwnd: h, ..Default::default() };
            let got = super::min_rect_while_busy(black_box(&mut info) as *mut _ as isize).0;
            let rc = black_box(&info).rc;
            (got, (rc.left, rc.top, rc.right, rc.bottom))
        };
        super::clear_moving();
        assert_eq!(ask(), (0, (0, 0, 0, 0)), "nothing moves");
        let now = super::now_ms();
        let mut recent = [None; super::RECENT_MOVING];
        super::record_moving(&mut recent, h.0 as isize, r, now);
        super::MOVING.set(recent);
        assert_eq!(ask(), (1, (10, 20, 58, 68)));
        let mut other = [None; super::RECENT_MOVING];
        super::record_moving(&mut other, h.0 as isize + 1, r, now);
        super::MOVING.set(other);
        assert_eq!(ask(), (0, (0, 0, 0, 0)), "another window's place");
        super::clear_moving();
    }

    #[test]
    fn recent_moving_buttons_survive_overlapping_clicks_and_expire() {
        let mut recent = [None; RECENT_MOVING];
        let r1 = RectI { left: 10, top: 20, right: 50, bottom: 60 };
        let r2 = RectI { left: 100, top: 20, right: 140, bottom: 60 };
        let r1_new = RectI { left: 12, top: 20, right: 52, bottom: 60 };
        record_moving(&mut recent, 1, r1, 1000);
        record_moving(&mut recent, 2, r2, 1100);
        assert_eq!(find_moving(&recent, 1, 1200), Some(r1));
        assert_eq!(find_moving(&recent, 2, 1200), Some(r2));
        // Updating an existing window replaces it without duplicating.
        record_moving(&mut recent, 1, r1_new, 1300);
        assert_eq!(find_moving(&recent, 1, 1400), Some(r1_new));
        assert_eq!(recent.iter().flatten().filter(|(h, ..)| *h == 1).count(), 1);
        // Stale rects expire after MIN_BAR_MS.
        assert_eq!(find_moving(&recent, 2, 1100 + MIN_BAR_MS + 1), None);
        assert_eq!(find_moving(&recent, 1, 1300 + MIN_BAR_MS), Some(r1_new));
    }

    #[test]
    fn a_minimise_rectangle_is_only_written_on_the_stack_windows_gave_it() {
        use super::minrect_on_our_stack as ok;
        let size = std::mem::size_of::<windows::Win32::UI::WindowsAndMessaging::SHELLHOOKINFO>();
        let (here, high) = (0x1000_0000usize, 0x1010_0000usize);
        assert!(ok(here + 0x400, here, high));
        assert!(ok(high - size, here, high));
        // Below the running code, past the top, cut off at the top, misaligned, and zero.
        assert!(!ok(here - 0x400, here, high));
        assert!(!ok(high, here, high));
        assert!(!ok(high - size + 8, here, high));
        assert!(!ok(here + 0x401, here, high));
        assert!(!ok(0, here, high));
        assert!(!ok(usize::MAX - 7, here, high));
    }

    #[test]
    fn a_web_app_opens_as_itself_and_not_its_browser() {
        let chrome = r"C:\Program Files\Google\Chrome\Application\chrome.exe";
        let win = |aumid: Option<&str>| TaskWindow { hwnd: 1, title: String::new(), aumid: aumid.map(String::from), exe: chrome.into() };
        assert_eq!(window_launch(&win(Some("Chrome._crx_abcdefghijklmnop"))), Some(r"shell:AppsFolder\Chrome._crx_abcdefghijklmnop".to_string()));
        assert_eq!(window_launch(&win(Some("Chrome"))), Some(chrome.to_string()));
        assert_eq!(window_launch(&win(None)), Some(chrome.to_string()));
    }

    use super::*;

    #[test]
    fn our_own_windows_take_the_icon_from_our_program() {
        let own = r"E:\app\pixelperch.exe";
        let pkg = r"shell:AppsFolder\PixelPerch!App".to_string();
        // Someone else's app: pin, then its app id, then its program.
        assert_eq!(
            icon_order(Some("pin".into()), Some(pkg.clone()), r"C:\x.exe", own, None, None),
            ["pin".to_string(), pkg.clone(), r"C:\x.exe".to_string()]
        );
        // Ours (any letter case): the program first.
        assert_eq!(icon_order(None, Some(pkg), r"e:\APP\PixelPerch.exe", own, None, None)[0], r"e:\APP\PixelPerch.exe");
    }

    #[test]
    fn a_window_icon_is_used_when_the_program_has_none_or_the_app_picked_its_own() {
        // (program has an icon, app names itself with an id, window's icon differs)
        assert!(uses_window_icon(false, false, false), "Avalonia apps (#49)");
        assert!(uses_window_icon(true, false, true), "a custom or web app icon (#63)");
        assert!(!uses_window_icon(true, false, false), "the program's own is sharper");
        assert!(!uses_window_icon(true, true, true), "packaged apps and browsers keep their id's icon");
    }

    #[test]
    fn a_custom_window_icon_comes_after_the_pin_and_before_the_program() {
        // As Windows' taskbar: a pinned app keeps its pin's icon (#63).
        let own = r"E:\app\pixelperch.exe";
        let v = icon_order(Some("pin".into()), Some("entry".into()), r"C:\files.exe", own, None, Some("window:7:9".into()));
        assert_eq!(v, ["pin", "window:7:9", "entry", r"C:\files.exe"]);
        let v = icon_order(None, Some("entry".into()), r"C:\files.exe", own, None, Some("window:7:9".into()));
        assert_eq!(v[0], "window:7:9");
    }

    #[test]
    fn an_app_whose_program_has_no_icon_shows_its_windows_own() {
        // Avalonia apps set their icon on the window only (#49).
        let own = r"E:\app\pixelperch.exe";
        let v = icon_order(Some("pin".into()), Some("entry".into()), r"C:\game.exe", own, Some("window:7".into()), None);
        assert_eq!(v, ["window:7", "pin", "entry", r"C:\game.exe"]);
    }

    #[test]
    fn an_apps_menu_offers_pinning_and_closing_what_is_open() {
        assert_eq!(task_lines(false, 0, false, false), [TaskLine::Pin]);
        assert_eq!(task_lines(true, 1, false, false), [TaskLine::Unpin, TaskLine::CloseOne]);
        assert_eq!(task_lines(false, 3, false, false), [TaskLine::Pin, TaskLine::CloseAll]);
        assert_eq!(task_lines(true, 1, false, true), [TaskLine::Unpin, TaskLine::ShowInFolder, TaskLine::CloseOne]);
        assert_eq!((TaskLine::Unpin.label(), TaskLine::CloseAll.label()), ("Unpin from taskbar", "Close all windows"));
    }

    #[test]
    fn end_task_is_offered_only_when_windows_offers_it_and_something_runs() {
        assert_eq!(task_lines(false, 1, true, false), [TaskLine::Pin, TaskLine::CloseOne, TaskLine::EndTask]);
        assert_eq!(task_lines(true, 0, true, false), [TaskLine::Unpin], "nothing running to end");
        assert_eq!(TaskLine::EndTask.label(), "End task");
    }

    #[test]
    fn the_dock_menu_opens_windows_task_manager_like_windows_taskbar_does() {
        let lines = dock_lines(false, true, true, false);
        assert_eq!(lines[0], DockLine::TaskManager);
        assert_eq!(DockLine::TaskManager.label(), "Task Manager");
        assert!(matches!(DockLine::TaskManager.cmd(), MenuCmd::Start(ref e) if e == "taskmgr.exe"));
        // A ready update still comes first.
        assert_eq!(dock_lines(false, true, true, true)[..2], [DockLine::Update, DockLine::TaskManager]);
    }

    #[test]
    fn the_dock_menu_keeps_pixelperchs_commands_for_a_hidden_tray_icon() {
        // No update ready, notch showing, auto-hide on, our bar replacing Windows'.
        assert_eq!(
            dock_lines(false, true, true, false),
            [
                DockLine::TaskManager,
                DockLine::Settings,
                DockLine::Pause(false),
                DockLine::Autohide(false),
                DockLine::WindowsTaskbar,
                DockLine::Restart,
                DockLine::Quit
            ]
        );
        // A ready update goes first; a paused notch offers to show again.
        let lines = dock_lines(true, false, false, true);
        assert_eq!(lines[0], DockLine::Update);
        assert!(lines.contains(&DockLine::Pause(true)));
        assert!(lines.contains(&DockLine::Autohide(true)));
        // Windows' taskbar is offered only while ours replaces it.
        assert!(!lines.contains(&DockLine::WindowsTaskbar));
        assert_eq!((DockLine::Pause(true).label(), DockLine::Pause(false).label()), ("Show notch", "Pause notch"));
        // Settings, Restart and Quit are always there, Restart and Quit last.
        assert_eq!(lines[lines.len() - 2..], [DockLine::Restart, DockLine::Quit]);
    }

    #[test]
    fn end_task_never_ends_pixelperch_or_explorer_and_ends_each_program_once() {
        let running = [(10, "C:\\A\\app.exe"), (10, "C:\\A\\app.exe"), (11, "C:\\A\\app.exe"), (7, "C:\\Windows\\Explorer.EXE"), (5, "E:\\pp\\pixelperch.exe")];
        assert_eq!(to_end(&running, 5), [10, 11]);
    }

    #[test]
    fn pixelperchs_own_pin_or_window_is_recognised() {
        let own_exe = r"C:\Users\me\AppData\Local\Programs\PixelPerch\pixelperch.exe";
        let store_id = "Rover1218.PixelPerch_abc!PixelPerch";
        let exe_pin = PinKeys { aumid: None, exe: Some(own_exe.to_ascii_uppercase()) };
        let store_pin = PinKeys { aumid: Some(store_id.into()), exe: None };
        let other_pin = PinKeys { aumid: None, exe: Some(r"C:\Windows\notepad.exe".into()) };

        assert!(is_own_group(Some(&exe_pin), None, own_exe, None));
        assert!(is_own_group(Some(&store_pin), None, own_exe, Some(store_id)));
        assert!(!is_own_group(Some(&other_pin), None, own_exe, Some(store_id)));

        let own_win = TaskWindow { hwnd: 1, title: "PixelPerch Settings".into(), aumid: None, exe: own_exe.into() };
        let other_win = TaskWindow { hwnd: 2, title: "Notepad".into(), aumid: None, exe: r"C:\Windows\notepad.exe".into() };
        assert!(is_own_group(None, Some(&own_win), own_exe, None));
        assert!(!is_own_group(None, Some(&other_win), own_exe, None));
    }

    #[test]
    fn a_minimising_window_picks_the_dock_on_its_own_screen() {
        let bars = [r"\\.\DISPLAY1", r"\\.\DISPLAY2"];
        assert_eq!(pick_min_bar(&bars, 10, Some(r"\\.\DISPLAY2"), None, 5000), Some(1));
        assert_eq!(pick_min_bar(&bars, 10, Some(r"\\.\DISPLAY1"), None, 5000), Some(0));
    }

    #[test]
    fn a_recent_dock_click_steers_the_minimise_animation_to_that_dock() {
        let bars = [r"\\.\DISPLAY1", r"\\.\DISPLAY2"];
        // Window lives on monitor 1, but its button was clicked on monitor 2's dock.
        assert_eq!(pick_min_bar(&bars, 10, Some(r"\\.\DISPLAY1"), Some((10, 1, 4000)), 4500), Some(1));
        // Another window isn't steered by that click.
        assert_eq!(pick_min_bar(&bars, 20, Some(r"\\.\DISPLAY1"), Some((10, 1, 4000)), 4500), Some(0));
        // An expired click falls back to the window's own screen.
        assert_eq!(pick_min_bar(&bars, 10, Some(r"\\.\DISPLAY1"), Some((10, 1, 4000)), 4000 + MIN_BAR_MS + 1), Some(0));
        // A stale bar index past the end of the current bars is ignored.
        assert_eq!(pick_min_bar(&bars, 10, Some(r"\\.\DISPLAY2"), Some((10, 3, 4000)), 4500), Some(1));
    }

    #[test]
    fn a_window_on_a_screen_without_a_dock_falls_back_to_the_first_dock() {
        let primary_only = [r"\\.\DISPLAY1"];
        assert_eq!(pick_min_bar(&primary_only, 10, Some(r"\\.\DISPLAY2"), None, 5000), Some(0));
        assert_eq!(pick_min_bar(&primary_only, 10, None, None, 5000), Some(0));
        assert_eq!(pick_min_bar(&[], 10, Some(r"\\.\DISPLAY1"), None, 5000), None);
    }

    #[test]
    fn min_rect_uses_each_docks_own_button_index_and_more_when_overflowed() {
        let grp = |key: &str, pin, windows: &[isize]| Group { key: key.into(), pin, windows: windows.to_vec(), flashing: false };
        // Global list: PinA (0), PinB (1), AppOnMon1 (2), AppOnMon2 (3).
        let all = [grp("pin_a", Some(0), &[]), grp("pin_b", Some(1), &[30]), grp("mon1_app", None, &[10]), grp("mon2_app", None, &[20])];
        // apps = "screen" on monitor 2: PinA (0), PinB (1), AppOnMon2 (2) — index 2, not 3.
        let screen_mon2 = tasks::on_screen(&all, true, |w| matches!(w, 20 | 30));
        assert_eq!(min_rect_hit(&screen_mon2, 20, Some("mon2_app"), 5), Some(BarHit::Task(2)));
        assert_eq!(min_rect_hit(&screen_mon2, 20, Some("mon2_app"), 2), Some(BarHit::More));
        // apps = "open" on monitor 2: PinB (0), AppOnMon2 (1) — indices 0 and 1, not 1 and 3.
        let open_mon2 = tasks::on_screen(&all, false, |w| matches!(w, 20 | 30));
        assert_eq!(min_rect_hit(&open_mon2, 30, Some("pin_b"), 5), Some(BarHit::Task(0)));
        assert_eq!(min_rect_hit(&open_mon2, 20, Some("mon2_app"), 5), Some(BarHit::Task(1)));
        // A pinned app on another screen still matches its pin on a fallback dock via group key.
        let screen_mon1 = tasks::on_screen(&all, true, |w| w == 10);
        assert_eq!(min_rect_hit(&screen_mon1, 30, Some("pin_b"), 5), Some(BarHit::Task(1)));
        // An unpinned window absent from the dock returns None.
        assert_eq!(min_rect_hit(&screen_mon1, 20, Some("mon2_app"), 5), None);
    }
}
