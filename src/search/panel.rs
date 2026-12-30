//! The Search tab: a field, and what it finds below.

use std::collections::{HashMap, HashSet};

use windows::Win32::UI::Input::KeyboardAndMouse::{VIRTUAL_KEY, VK_DOWN, VK_LEFT, VK_NEXT, VK_PRIOR, VK_RIGHT, VK_UP};
use windows::Win32::UI::WindowsAndMessaging::{ASFW_ANY, AllowSetForegroundWindow};

use super::index::Files;
use super::recent::Recent;
use super::shell::{Shell, show_in_folder};
use super::running::{Open, Opening, app_keys, launch_in_background, opening, windows_of};
use super::{AppItem, Found, News, Target, Tell, pages, rank, with_windows};
use crate::clipboard::watch::{Payload, write};
use crate::config::{Rgba, data_dir};
use crate::controls::system;
use crate::events::AppEvent;
use crate::i18n::tr;
use crate::layout::RectF;
use crate::log;
use crate::net::url_encode;
use crate::panels::{Ctx, Panel, PanelId};
use crate::render::sheet::{Picture, together};
use crate::taskbar::{pins, winwatch};
use crate::ui::field::Field;
use crate::ui::hit::{Action, HitRegion};
use crate::ui::painter::{Align, Painter, TextStyle};

const FIELD_H: f32 = 34.0;
const FIELD_GAP: f32 = 8.0;
const ROW_H: f32 = 30.0;
/// What was opened before, in two columns.
const RECENT_HEAD: f32 = 22.0;
/// The shortest a recent row gets; rows grow from it to fill the list.
const RECENT_ROW: f32 = 26.0;
const COLUMNS: usize = 2;
const COLUMN_GAP: f32 = 12.0;
const FORGET_W: f32 = 24.0;
const ICON: f32 = 18.0;
/// Icons are kept at this size (px) and drawn smaller; the dock's Start
/// draws them larger too.
const ICON_PX: i32 = 32;
const DOCK_ICON_PX: i32 = 64;
/// What the dock's Search finds stands in larger rows.
pub const DOCK_ROW_H: f32 = 38.0;
const DOCK_ROW_ICON: f32 = 22.0;
/// A sum's answer is what was looked for: it is written large.
const ANSWER_TEXT: f32 = 18.0;
const MOST_ICONS: usize = 300;
/// "All apps" on the dock shows every one.
const DOCK_MOST_ICONS: usize = 1500;
const DETAIL_W: f32 = 190.0;
const SHOW_W: f32 = 26.0;
/// Room in the field for a long path.
const MOST_TYPED: usize = 1024;
const WEB: &str = "https://www.google.com/search?q=";

const GLYPH_SEARCH: char = '\u{E721}';
const GLYPH_APP: char = '\u{ECAA}';
const GLYPH_SETTINGS: char = '\u{E713}';
const GLYPH_FILE: char = '\u{E8A5}';
const GLYPH_WEB: char = '\u{E774}';
const GLYPH_FORGET: char = '\u{E711}';
const GLYPH_FOLDER: char = '\u{E838}';
const GLYPH_SUM: char = '\u{E8EF}';
const GLYPH_WINDOW: char = '\u{E737}';
const GLYPH_NEW: char = '\u{E710}';
/// An app's windows stand in from it.
const WINDOW_IN: f32 = 28.0;

#[derive(Clone, Debug, PartialEq)]
pub enum SearchAction {
    /// Type here.
    Focus,
    Open(usize),
    /// Open the folder a file is in, or a new window of an app.
    Show(usize),
    /// Take one, or all, off what was opened before.
    Forget(usize),
    ForgetAll,
}

/// Only one kind of result, chosen beside the dock's Search.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Only {
    Apps,
    Files,
    Settings,
}

impl Only {
    pub fn name(self) -> &'static str {
        match self {
            Only::Apps => k!("Apps"),
            Only::Files => k!("Files"),
            Only::Settings => k!("Settings"),
        }
    }

    pub fn glyph(self) -> char {
        match self {
            Only::Apps => GLYPH_APP,
            Only::Files => GLYPH_FILE,
            Only::Settings => GLYPH_SETTINGS,
        }
    }

    fn fits(self, t: &Target) -> bool {
        match t {
            Target::App(_) | Target::Window(_) => self == Only::Apps,
            Target::File(_) => self == Only::Files,
            Target::Page(_) => self == Only::Settings,
            Target::Web(_) | Target::Answer(_) | Target::Extension { .. } | Target::Snippet(_) | Target::Ssh(_) | Target::QuickAction(_) => false,
        }
    }
}

/// Words that read on `c`: dark on a light colour, white on a dark one.
pub fn ink_on(c: Rgba) -> Rgba {
    let light = 0.299 * f32::from(c.0) + 0.587 * f32::from(c.1) + 0.114 * f32::from(c.2);
    if light > 140.0 { Rgba(0x12, 0x14, 0x18, 0xFF) } else { Rgba(0xFF, 0xFF, 0xFF, 0xFF) }
}

/// Where a Search is. The island's and the dock's are apart: each has its own
/// history, and hears only the answers to its own questions.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Place {
    #[default]
    Island,
    Dock,
}

impl Place {
    fn tell(self) -> Tell {
        match self {
            Place::Island => AppEvent::Search,
            Place::Dock => AppEvent::DockSearch,
        }
    }

    /// The file its history is in.
    fn history(self) -> &'static str {
        match self {
            Place::Island => "search.json",
            Place::Dock => "dock-search.json",
        }
    }

    fn row_h(self) -> f32 {
        match self {
            Place::Island => ROW_H,
            Place::Dock => DOCK_ROW_H,
        }
    }

    fn most_icons(self) -> usize {
        match self {
            Place::Island => MOST_ICONS,
            Place::Dock => DOCK_MOST_ICONS,
        }
    }

    fn icon_px(self) -> i32 {
        match self {
            Place::Island => ICON_PX,
            Place::Dock => DOCK_ICON_PX,
        }
    }

    /// Something was opened, or Esc was pressed.
    fn done(self) -> AppEvent {
        match self {
            Place::Island => AppEvent::CloseIsland,
            Place::Dock => AppEvent::CloseDockSearch,
        }
    }
}

#[derive(Default)]
pub struct SearchPanel {
    place: Place,
    only: Option<Only>,
    field: Field,
    apps: Vec<AppItem>,
    /// The files for what is typed (or was, until new ones come).
    files: Vec<String>,
    /// Windows' search can't be asked.
    no_files: bool,
    asked: u64,
    found: Vec<Found>,
    /// What was opened before; it stands in `found` while nothing is typed.
    recent: Recent,
    selected: usize,
    /// The web row was gone to on purpose: Enter may send the words there.
    web_meant: bool,
    /// The selected result couldn't be opened.
    failed: bool,
    /// How far the list is scrolled (DIP), the room it has, and the row that
    /// was selected when it was last drawn.
    scroll: f32,
    room: f32,
    seen: usize,
    rows: usize,
    icons: HashMap<String, Picture>,
    icons_asked: HashSet<String>,
    /// The open windows of the apps found, by app id, while Search is open.
    windows: HashMap<String, Open>,
    windows_asked: HashSet<String>,
    /// Programs the settings file adds to those with many windows.
    many: Vec<String>,
    shell: Option<Shell>,
    index: Option<Files>,
    extensions: crate::extensions::registry::Registry,
    snippets: crate::extensions::snippets::SnippetStore,
    ssh_hosts: Vec<crate::extensions::ssh::SshHost>,
    paste_deck: crate::clipboard::deck::PasteDeck,
}

fn faint(c: Rgba, a: u8) -> Rgba {
    Rgba(c.0, c.1, c.2, a)
}

/// How many recent rows fit in `room`, and how tall each is so that
/// they fill it with no gap under the last one.
fn recent_fit(room: f32) -> (usize, f32) {
    let rows = ((room / RECENT_ROW).floor() as usize).max(1);
    (rows, room.max(RECENT_ROW) / rows as f32)
}

/// The scroll (DIP) that shows row `selected` whole among `room`, moving the
/// list no further than it must.
fn scroll_to_show(scroll: f32, selected: usize, room: f32, row: f32) -> f32 {
    let (top, bottom) = (selected as f32 * row, (selected + 1) as f32 * row);
    if top < scroll {
        top
    } else if bottom > scroll + room {
        bottom - room
    } else {
        scroll
    }
}

/// The rows that show whole at `scroll`, as first and last.
fn whole_rows(scroll: f32, room: f32, row: f32) -> (usize, usize) {
    // The list stops at whole pixels, half a pixel off a row at most: no more
    // than this is missing of a row then.
    const HARDLY: f32 = 0.75;
    let first = ((scroll - HARDLY) / row).ceil().max(0.0) as usize;
    let end = ((scroll + room + HARDLY) / row).floor() as usize;
    (first, end.saturating_sub(1).max(first))
}

/// Where an arrow or page key moves the selection.
fn moved(selected: usize, key: VIRTUAL_KEY, rows: usize, count: usize) -> Option<usize> {
    let last = count.checked_sub(1)?;
    Some(match key {
        VK_DOWN => (selected + 1).min(last),
        VK_UP => selected.saturating_sub(1),
        VK_NEXT => (selected + rows.max(1)).min(last),
        VK_PRIOR => selected.saturating_sub(rows.max(1)),
        _ => return None,
    })
}

/// The same among columns of `rows`, with the keys for left and right.
fn moved_across(selected: usize, key: VIRTUAL_KEY, rows: usize, count: usize) -> Option<usize> {
    match key {
        VK_RIGHT => Some(if selected + rows < count { selected + rows } else { selected }),
        VK_LEFT => Some(if selected >= rows { selected - rows } else { selected }),
        _ => moved(selected, key, rows, count),
    }
}

/// Whose icon a result shows; settings and the web have a glyph.
fn icon_of(t: &Target) -> Option<String> {
    match t {
        Target::App(id) => Some(format!("shell:AppsFolder\\{id}")),
        Target::File(path) => Some(path.clone()),
        Target::Page(_) | Target::Web(_) | Target::Answer(_) | Target::Window(_) | Target::Extension { .. } | Target::Snippet(_) | Target::Ssh(_) | Target::QuickAction(_) => None,
    }
}

fn glyph_of(t: &Target) -> char {
    match t {
        Target::App(_) => GLYPH_APP,
        Target::Page(_) => GLYPH_SETTINGS,
        Target::File(_) => GLYPH_FILE,
        Target::Web(_) => GLYPH_WEB,
        Target::Answer(_) => GLYPH_SUM,
        Target::Window(_) => GLYPH_WINDOW,
        Target::Extension { .. } => '\u{EA86}',
        Target::Snippet(_) => '\u{E8C8}',
        Target::Ssh(_) => '\u{E756}',
        Target::QuickAction(_) => '\u{E945}',
    }
}

/// Brings an already-running window of `id` to the front, or launches it
/// when it isn't running, is an app of many windows, or a `new` one is asked
/// for; all on a worker thread so pressing Enter never blocks the UI thread.
pub fn open_app(id: &str, name: &str, new: bool, many: &[String]) -> bool {
    if !pins::valid_app_id(id) {
        return false;
    }
    let (id, name, many) = (id.to_string(), name.to_string(), many.to_vec());
    launch_in_background(move || {
        let running = if new { Vec::new() } else { winwatch::enum_tasks() };
        match opening(&windows_of(&running, &app_keys(&id), &name), new, &many) {
            Opening::Activate(hwnd) => winwatch::activate(hwnd),
            Opening::Launch if !pins::launch_app(&id) => log::debug(&format!("search app launch failed: {id}")),
            Opening::Launch => {}
        }
    })
}

/// False when it couldn't be opened.
fn open(t: &Target, name: &str, new: bool, many: &[String]) -> bool {
    unsafe {
        // What opens may come to the front.
        let _ = AllowSetForegroundWindow(ASFW_ANY);
    }
    match t {
        Target::App(id) => return open_app(id, name, new, many),
        Target::Window(h) => {
            // It may have closed since it was listed.
            if !winwatch::is_open(*h) {
                return false;
            }
            winwatch::activate(*h);
        }
        Target::File(path) => return pins::launch(path),
        Target::Page(address) => system::open(&pages::tool_path(address).unwrap_or_else(|| address.to_string())),
        Target::Web(words) => system::open(&format!("{WEB}{}", url_encode(words))),
        // Copied by `run`, which has the window the clipboard needs.
        Target::Answer(_) | Target::Snippet(_) => return false,
        Target::Ssh(alias) => {
            let alias = alias.clone();
            crate::net::spawn("ssh-launch", move || {
                let _ = std::process::Command::new("wt.exe")
                    .args(["ssh", &alias])
                    .spawn()
                    .or_else(|_| std::process::Command::new("cmd.exe").args(["/C", "start", "ssh", &alias]).spawn());
            });
        }
        Target::Extension { .. } | Target::QuickAction(_) => return false,
    }
    true
}

/// False when the clipboard couldn't be had.
fn copy_answer(answer: &str, hwnd: windows::Win32::Foundation::HWND) -> bool {
    match write(hwnd, Payload::Text(answer), false) {
        Ok(()) => true,
        Err(e) => {
            log::debug(&format!("copying the answer failed: {e}"));
            false
        }
    }
}

impl SearchPanel {
    pub fn new() -> Self {
        Self { field: Field::with_room(MOST_TYPED), ..Self::default() }
    }

    /// The dock's own Search, also behind its Start.
    pub fn on_the_dock() -> Self {
        Self { place: Place::Dock, ..Self::new() }
    }

    /// Something is typed: results show, not what was opened before.
    pub fn is_typed(&self) -> bool {
        !self.shows_recent()
    }

    /// Everything Windows' Applications folder has; empty until it is read.
    pub fn apps(&self) -> &[AppItem] {
        &self.apps
    }

    pub fn recent(&self) -> &[Found] {
        self.recent.list()
    }

    /// The picture of an app or a file; asked for the first time, it comes
    /// a moment later as news.
    pub fn picture(&mut self, of: &str) -> Option<Picture> {
        if let Some(b) = self.icons.get(of) {
            return Some(b.clone());
        }
        if let Some(shell) = &self.shell
            && self.icons_asked.insert(of.to_string())
        {
            shell.icon(of, self.place.icon_px());
        }
        None
    }

    /// For pictures of the dock's Start: what the background would say.
    #[cfg(test)]
    pub fn filled(&mut self, apps: Vec<AppItem>, icons: Vec<(String, impl Into<Picture>)>, opened: &[Found]) {
        self.apps = apps;
        self.icons.extend(icons.into_iter().map(|(of, p)| (of, p.into())));
        opened.iter().rev().for_each(|f| self.recent.add(f));
        self.refresh();
    }

    #[cfg(test)]
    pub fn typed(&mut self, text: &str) {
        self.field = Field::typed(text);
        self.look();
    }

    /// The picture of something opened before.
    pub fn picture_of(&mut self, f: &Found) -> Option<Picture> {
        icon_of(&f.target).and_then(|of| self.picture(&of))
    }

    /// Asks what Start calls these pins (`News::Names`).
    pub fn ask_names(&self, of: Vec<String>) {
        if let Some(shell) = &self.shell {
            shell.names(of);
        }
    }

    /// How far the list is scrolled.
    pub fn scrolled(&self) -> f32 {
        self.scroll
    }

    /// Asks which apps came lately (`News::Added`).
    pub fn ask_added(&self) {
        if let Some(shell) = &self.shell {
            shell.added(self.apps.clone());
        }
    }

    /// Keeps `f` as opened, for the next time.
    pub fn note_opened(&mut self, f: &Found) {
        self.recent.add(f);
        self.refresh();
    }

    /// Opens what was opened before, number `i` of `recent`.
    pub fn open_recent(&mut self, i: usize, ctx: &Ctx) {
        if self.shows_recent() {
            self.run(i, false, ctx);
        }
    }

    pub fn forget_recent(&mut self, i: usize) {
        if let Some(f) = self.recent.list().get(i) {
            let target = f.target.clone();
            self.recent.forget(&target);
            self.refresh();
        }
    }

    /// What is typed goes into the field from now on.
    pub fn take_keyboard(&mut self, hwnd: windows::Win32::Foundation::HWND) {
        self.field.focus(hwnd);
    }

    pub fn only(&self) -> Option<Only> {
        self.only
    }

    pub fn set_only(&mut self, only: Option<Only>) {
        self.only = only;
        self.look();
    }

    /// Everything on show, and which of it Enter opens.
    pub fn found(&self) -> &[Found] {
        &self.found
    }

    pub fn chosen(&self) -> Option<&Found> {
        self.found.get(self.selected).filter(|_| self.is_typed() || self.only.is_some())
    }

    pub fn chosen_at(&self) -> usize {
        self.selected
    }

    /// Whether the chosen app has a window already.
    pub fn is_open(&self, t: &Target) -> bool {
        self.is_running(t)
    }

    /// The rest of the chosen result's name, when what is typed starts it.
    fn rest_of_name(&self) -> Option<String> {
        let typed = &self.field.text;
        let f = self.chosen().filter(|_| !self.waits_for_word())?;
        let starts = !typed.is_empty() && !typed.ends_with(' ') && crate::i18n::fold(f.shown_name()).starts_with(&crate::i18n::fold(typed));
        starts.then(|| f.shown_name().chars().skip(typed.chars().count()).collect()).filter(|r: &String| !r.is_empty())
    }

    /// The dock's large field: big letters, the kind it is kept to, and the
    /// rest of the name that Enter would open.
    pub fn draw_large_field(&self, p: &mut Painter, bar: RectF, size: f32, hits: &mut Vec<HitRegion>) {
        let theme = p.theme.clone();
        let glyph = RectF { x: bar.x + size * 0.55, w: size * 1.5, ..bar };
        p.icon(GLYPH_SEARCH, glyph, size * 0.86, theme.subtext);
        let mut x = glyph.x + glyph.w + size * 0.35;
        if let Some(only) = self.only {
            let st = TextStyle { size: size * 0.62, weight: 600, color: ink_on(theme.accent), align: Align::Center, ..TextStyle::default() };
            let w = p.text_width(tr(only.name()), &st).ceil() + size * 1.1;
            let h = size * 1.35;
            let chip = RectF { x, y: bar.y + (bar.h - h) / 2.0, w, h };
            p.round_rect(chip, h / 2.0, theme.accent);
            p.text(tr(only.name()), chip, &st);
            x += w + size * 0.45;
        }
        let r = RectF { x, w: bar.x + bar.w - x - size, ..bar };
        self.field.draw(p, r, tr("Search"), size);
        let hint = TextStyle { size, color: faint(theme.text, 0x5C), ..TextStyle::default() };
        if self.field.text.is_empty() && self.field.active() {
            p.text(tr("Search"), RectF { x: r.x + 4.0, w: r.w - 4.0, ..r }, &hint);
        } else if let Some(rest) = self.rest_of_name() {
            let at = r.x + p.text_width(&self.field.text, &TextStyle { size, ..TextStyle::default() });
            if at + size < r.x + r.w && p.mirrored().is_none() {
                p.text(&rest, RectF { x: at + 1.5, w: r.x + r.w - at - 1.5, ..r }, &hint);
            }
        }
        hits.push(HitRegion { rect: bar, action: Action::Search(SearchAction::Focus), drag: false });
    }

    /// A row of the dock's: larger, and in the accent colour when chosen.
    fn draw_dock_row(&self, p: &mut Painter, r: RectF, i: usize, hits: &mut Vec<HitRegion>) {
        let theme = p.theme.clone();
        let f = &self.found[i];
        let here = i == self.selected && !self.waits_for_word();
        let r = RectF { y: r.y + 1.0, h: r.h - 2.0, ..r };
        let (ink, soft) = if here { (ink_on(theme.accent), faint(ink_on(theme.accent), 0xB0)) } else { (theme.text, theme.subtext) };
        if here {
            p.round_rect(r, 11.0, theme.accent);
        }
        hits.push(HitRegion { rect: r, action: Action::Search(SearchAction::Open(i)), drag: false });
        let inner = if matches!(f.target, Target::Window(_)) { RectF { x: r.x + WINDOW_IN, w: r.w - WINDOW_IN, ..r } } else { r };
        let icon = RectF { x: inner.x + 11.0, y: r.y + (r.h - DOCK_ROW_ICON) / 2.0, w: DOCK_ROW_ICON, h: DOCK_ROW_ICON };
        match icon_of(&f.target).and_then(|of| self.icons.get(&of)) {
            Some(pic) => p.picture(pic, icon, true),
            None => p.icon(glyph_of(&f.target), icon, 15.0, ink),
        }
        let x = icon.x + icon.w + 13.0;
        let mut right = r.x + r.w - 14.0;
        let button = match f.target {
            Target::File(_) if here => Some(GLYPH_FOLDER),
            _ => self.is_running(&f.target).then_some(GLYPH_NEW),
        };
        if let Some(glyph) = button {
            let b = RectF { x: right - 24.0, y: r.y + (r.h - 24.0) / 2.0, w: 24.0, h: 24.0 };
            p.round_rect(b, 12.0, faint(ink, 0x20));
            p.icon(glyph, b, 11.0, ink);
            hits.push(HitRegion { rect: b, action: Action::Search(SearchAction::Show(i)), drag: false });
            right = b.x - 10.0;
        }
        let answer = matches!(f.target, Target::Answer(_));
        let st = TextStyle { size: if answer { ANSWER_TEXT } else { 13.5 }, weight: if here { 600 } else { 400 }, color: ink, ..TextStyle::default() };
        let detail = if here && self.failed { tr("Couldn't be opened") } else { f.shown_detail() };
        let dst = TextStyle { size: 11.5, color: soft, align: Align::Right, ..TextStyle::default() };
        let detail_w = (p.text_width(detail, &dst).ceil() + 4.0).min((right - x) * 0.45);
        p.text(f.shown_name(), RectF { x, w: right - x - detail_w - 12.0, ..r }, &st);
        p.text(detail, RectF { x: right - detail_w, w: detail_w, ..r }, &dst);
    }

    /// Empties the field: back to what was there before typing.
    pub fn clear_typed(&mut self) {
        self.field.text.clear();
        self.look();
    }

    /// The island shows what was opened before in two columns; the dock has
    /// tiles for it, or its usual rows.
    fn in_columns(&self) -> bool {
        self.place == Place::Island && self.shows_recent()
    }

    fn draw_field(&self, p: &mut Painter, bar: RectF, hits: &mut Vec<HitRegion>) {
        let theme = p.theme.clone();
        p.round_rect(bar, bar.h / 2.0, faint(theme.text, if self.field.active() { 0x20 } else { 0x14 }));
        p.icon(GLYPH_SEARCH, RectF { x: bar.x + 8.0, w: 28.0, ..bar }, 14.0, theme.subtext);
        self.field.draw(p, RectF { x: bar.x + 40.0, w: bar.w - 56.0, ..bar }, tr("Search"), 14.0);
        hits.push(HitRegion { rect: bar, action: Action::Search(SearchAction::Focus), drag: false });
    }

    /// What was found, or opened before, in `list`.
    pub fn draw_list(&mut self, p: &mut Painter, list: RectF, hits: &mut Vec<HitRegion>) {
        if self.in_columns() && !self.found.is_empty() {
            self.rows = recent_fit(list.h - RECENT_HEAD).0;
            self.draw_recent(p, list, hits);
            return;
        }
        let row = self.place.row_h();
        self.rows = ((list.h / row).floor() as usize).max(1);
        if self.found.is_empty() {
            self.draw_hint(p, list);
            return;
        }
        let content = self.found.len() as f32 * row;
        self.room = list.h;
        if self.seen != self.selected {
            self.scroll = scroll_to_show(self.scroll, self.selected, list.h, row);
            self.seen = self.selected;
        }
        self.scroll = self.scroll.clamp(0.0, (content - list.h).max(0.0));
        crate::ui::scroll::report(list, self.scroll, content, false, 2.0 * row);
        let first = (self.scroll / row) as usize;
        let into = self.scroll - first as f32 * row;
        // A row half scrolled out is drawn and clicked only where it shows.
        p.push_clip(list);
        for (k, i) in (first..self.found.len()).take(self.rows + 2).enumerate() {
            let at = RectF { y: list.y + k as f32 * row - into, h: row, ..list };
            let before = hits.len();
            match self.place {
                Place::Island => self.draw_row(p, at, i, hits),
                Place::Dock => self.draw_dock_row(p, at, i, hits),
            }
            for h in &mut hits[before..] {
                let (top, bottom) = (h.rect.y.max(list.y), (h.rect.y + h.rect.h).min(list.y + list.h));
                h.rect = RectF { y: top, h: (bottom - top).max(0.0), ..h.rect };
            }
        }
        p.pop_clip();
    }

    fn look(&mut self) {
        self.asked += 1;
        if let Some(i) = &self.index {
            i.ask(self.asked, &self.field.text);
        }
        // Until the new files are there, the old ones that still fit stay.
        let text = self.field.text.clone();
        self.files.retain(|p| super::score(super::split_path(p).0, &text).is_some());
        self.selected = 0;
        self.web_meant = false;
        self.refresh();
    }

    fn refresh(&mut self) {
        self.failed = false;
        // The same result stays selected when better ones come in above it.
        let was = self.found.get(self.selected).filter(|_| self.selected > 0).cloned();
        self.found = if self.shows_recent() { self.recent.list().to_vec() } else { self.results() };
        if let Some(only) = self.only {
            self.found.retain(|f| only.fits(&f.target));
        }
        self.selected = was.and_then(|w| self.found.iter().position(|f| *f == w)).unwrap_or(0);
        // Draw brings the selected one into view.
        self.seen = usize::MAX;
        self.want_windows();
        self.want_icons();
    }

    fn results(&self) -> Vec<Found> {
        // What isn't wanted must not take the others' room.
        let apps = if matches!(self.only, None | Some(Only::Apps)) { self.apps.as_slice() } else { &[] };
        let files = if matches!(self.only, None | Some(Only::Files)) { self.files.as_slice() } else { &[] };
        let mut out = with_windows(rank(apps, files, &self.field.text), &self.windows);
        if self.only.is_none() {
            let q = self.field.text.trim();
            if !q.is_empty() && super::typed_path(q).is_none() {
                let mut extras: Vec<(u32, Found)> = Vec::new();
                for m in self.extensions.search(q).into_iter().take(4) {
                    let name = if m.arg.is_empty() { m.command.title.clone() } else { format!("{}: {}", m.command.title, m.arg) };
                    extras.push((
                        m.score,
                        Found {
                            name,
                            detail: m.command.pack_title.clone(),
                            target: Target::Extension { id: m.command.id(), arg: m.arg },
                        },
                    ));
                }
                for (s, sn) in self.snippets.search(q).into_iter().take(3) {
                    extras.push((
                        s,
                        Found {
                            name: sn.name.clone(),
                            detail: format!("Snippet {}", sn.keyword),
                            target: Target::Snippet(sn.body.clone()),
                        },
                    ));
                }
                for (s, h) in crate::extensions::ssh::search(&self.ssh_hosts, q).into_iter().take(3) {
                    extras.push((
                        s,
                        Found {
                            name: format!("ssh {}", h.alias),
                            detail: h.hostname.clone().unwrap_or_else(|| "SSH".into()),
                            target: Target::Ssh(h.alias.clone()),
                        },
                    ));
                }
                for (s, em) in crate::extensions::emoji::search(q).into_iter().take(4) {
                    extras.push((
                        s,
                        Found {
                            name: format!("{} {}", em.glyph, em.name),
                            detail: "Emoji".into(),
                            target: Target::Answer(em.glyph.into()),
                        },
                    ));
                }
                for (s, sp) in crate::extensions::snap::search(q).into_iter().take(4) {
                    extras.push((
                        s,
                        Found {
                            name: sp.title.into(),
                            detail: "Window Snap".into(),
                            target: Target::QuickAction(format!("snap:{}", sp.id)),
                        },
                    ));
                }
                let ql = q.to_ascii_lowercase();
                if ql == "ocr" || ql == "screen ocr" || ql.starts_with("ocr ") {
                    extras.push((
                        1,
                        Found {
                            name: "Screen OCR (Copy screen text)".into(),
                            detail: "Tools · OCR".into(),
                            target: Target::QuickAction("ocr:screen".into()),
                        },
                    ));
                }
                if ql == "deck" || ql.starts_with("deck ") {
                    let arg = q[4..].trim();
                    if let Some(item) = arg.strip_prefix("push ").map(str::trim).filter(|s| !s.is_empty()) {
                        extras.push((
                            1,
                            Found {
                                name: format!("Paste Deck: Queue \"{item}\""),
                                detail: format!("{} queued", self.paste_deck.len()),
                                target: Target::QuickAction(format!("deck:push:{item}")),
                            },
                        ));
                    } else {
                        extras.push((
                            2,
                            Found {
                                name: "Paste Deck: Copy Next".into(),
                                detail: format!("{} queued", self.paste_deck.len()),
                                target: Target::QuickAction("deck:pop".into()),
                            },
                        ));
                        extras.push((
                            3,
                            Found {
                                name: "Paste Deck: Paste Together".into(),
                                detail: format!("{} queued", self.paste_deck.len()),
                                target: Target::QuickAction("deck:together".into()),
                            },
                        ));
                        extras.push((
                            4,
                            Found {
                                name: "Paste Deck: Clear".into(),
                                detail: format!("{} queued", self.paste_deck.len()),
                                target: Target::QuickAction("deck:clear".into()),
                            },
                        ));
                    }
                }
                extras.sort_by_key(|(s, _)| *s);
                let insert_at = usize::from(out.first().is_some_and(|f| matches!(f.target, Target::Answer(_))));
                let extra_found: Vec<Found> = extras.into_iter().map(|(_, f)| f).collect();
                out.splice(insert_at..insert_at, extra_found);
            }
        }
        out
    }

    /// Asks which windows the apps found have open, once for each app while
    /// Search is open.
    fn want_windows(&mut self) {
        let Some(shell) = self.shell.as_ref().filter(|_| !self.shows_recent()) else { return };
        let mut ask = Vec::new();
        for f in &self.found {
            if let Target::App(id) = &f.target
                && self.windows_asked.insert(id.clone())
            {
                ask.push(AppItem { name: f.name.clone(), id: id.clone() });
            }
        }
        if !ask.is_empty() {
            shell.windows(ask, &self.many);
        }
    }

    fn forget_windows(&mut self) {
        self.windows.clear();
        self.windows_asked.clear();
    }

    fn is_running(&self, t: &Target) -> bool {
        matches!(t, Target::App(id) if self.windows.get(id).is_some_and(|o| o.running))
    }

    /// Nothing is typed.
    fn shows_recent(&self) -> bool {
        self.field.text.trim().is_empty()
    }

    fn want_icons(&mut self) {
        let Some(shell) = &self.shell else { return };
        if self.icons.len() > self.place.most_icons() {
            self.icons.clear();
            self.icons_asked.clear();
        }
        for of in self.found.iter().filter_map(|f| icon_of(&f.target)) {
            if self.icons_asked.insert(of.clone()) {
                shell.icon(&of, self.place.icon_px());
            }
        }
    }

    fn run_extension(&self, id: &str, arg: &str, ctx: &Ctx) -> bool {
        let Some(cmd) = self.extensions.find(id).cloned() else { return false };
        let arg_name = cmd.arg.as_ref().map_or("arg", |a| a.name.as_str()).to_string();
        let optional = cmd.arg.as_ref().is_none_or(|a| a.optional);
        let arg_owned = arg.to_string();
        match cmd.target {
            crate::extensions::manifest::CommandTarget::Url(template) => {
                let ectx = crate::extensions::runner::ExpandCtx {
                    arg_name: &arg_name,
                    arg: &arg_owned,
                    optional,
                    clipboard: "",
                    selection: "",
                };
                match crate::extensions::runner::expand_url(&template, &ectx) {
                    Ok(url) => {
                        system::open(&url);
                        true
                    }
                    Err(e) => {
                        log::debug(&format!("extension url error ({id}): {e}"));
                        false
                    }
                }
            }
            crate::extensions::manifest::CommandTarget::Argv(argv) => {
                let id_owned = id.to_string();
                let hwnd_raw = ctx.hwnd.0 as isize;
                crate::net::spawn("ext-argv", move || {
                    let ectx = crate::extensions::runner::ExpandCtx {
                        arg_name: &arg_name,
                        arg: &arg_owned,
                        optional,
                        clipboard: "",
                        selection: "",
                    };
                    let expanded = crate::extensions::runner::expand_argv(&argv, &ectx);
                    match crate::extensions::runner::run_argv(&expanded, 15_000) {
                        Ok(out) if !out.is_empty() => {
                            let _ = write(windows::Win32::Foundation::HWND(hwnd_raw as *mut _), Payload::Text(&out), false);
                        }
                        Ok(_) => {}
                        Err(e) => log::debug(&format!("extension argv error ({id_owned}): {e}")),
                    }
                });
                true
            }
            crate::extensions::manifest::CommandTarget::Prompt { template, .. } => {
                let id_owned = id.to_string();
                let hwnd_raw = ctx.hwnd.0 as isize;
                crate::net::spawn("ext-ai", move || {
                    let ectx = crate::extensions::runner::ExpandCtx {
                        arg_name: &arg_name,
                        arg: &arg_owned,
                        optional,
                        clipboard: "",
                        selection: "",
                    };
                    let prompt = crate::extensions::runner::expand_prompt(&template, &ectx);
                    let ep = crate::extensions::runner::AiEndpoint::from_env();
                    match crate::extensions::runner::run_ai_prompt(&prompt, &ep) {
                        Ok(reply) if !reply.is_empty() => {
                            let _ = write(windows::Win32::Foundation::HWND(hwnd_raw as *mut _), Payload::Text(&reply), false);
                        }
                        Ok(_) => {}
                        Err(e) => log::debug(&format!("extension ai prompt error ({id_owned}): {e}")),
                    }
                });
                true
            }
            crate::extensions::manifest::CommandTarget::Wasm { module_path, .. } => {
                let id_owned = id.to_string();
                let slug = cmd.pack_slug.clone();
                let cmd_name = cmd.name.clone();
                let (grants, version) = self
                    .extensions
                    .packs
                    .iter()
                    .find(|p| p.slug == cmd.pack_slug)
                    .map(|p| (p.capabilities.clone(), p.version.clone()))
                    .unwrap_or_default();
                let hwnd_raw = ctx.hwnd.0 as isize;
                let plugin_dir = data_dir().join("plugins").join(&slug);
                crate::net::spawn("ext-wasm", move || {
                    let Ok(bytes) = std::fs::read(&module_path) else {
                        log::debug(&format!("wasm module missing ({id_owned}): {}", module_path.display()));
                        return;
                    };
                    let kv_path = plugin_dir.join("kv.json");
                    let sec_path = plugin_dir.join("secrets.json");
                    let kv = crate::extensions::wasm::load_kv(&kv_path);
                    let secrets = crate::extensions::wasm::load_kv(&sec_path);
                    let now_ms = std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .map_or(0, |d| d.as_millis() as i64);
                    let init_cbor = crate::extensions::wasm::encode_init_context(&slug, &version, &cmd_name, &arg_owned, now_ms, 0);
                    let turn = crate::extensions::wasm::TurnInput { now_ms, mono_ms: 0, clipboard_text: String::new() };
                    match crate::extensions::wasm::PluginInstance::spawn_with_storage(&bytes, grants, init_cbor, turn, kv, secrets) {
                        Ok((mut inst, outcome)) => {
                            let mut kv_dirty = false;
                            let mut sec_dirty = false;
                            let mut http_jobs = Vec::new();
                            for eff in outcome.effects {
                                match eff {
                                    crate::extensions::wasm::Effect::ClipWrite { text }
                                    | crate::extensions::wasm::Effect::ClipPaste { text, .. } => {
                                        let _ = write(windows::Win32::Foundation::HWND(hwnd_raw as *mut _), Payload::Text(&text), false);
                                    }
                                    crate::extensions::wasm::Effect::OpenUrl(u) => system::open(&u),
                                    crate::extensions::wasm::Effect::Toast(m) => log::debug(&format!("wasm toast ({id_owned}): {m}")),
                                    crate::extensions::wasm::Effect::StoreDirty => kv_dirty = true,
                                    crate::extensions::wasm::Effect::SecretsDirty => sec_dirty = true,
                                    crate::extensions::wasm::Effect::HttpSend { req_id, url, .. } => http_jobs.push((req_id, url)),
                                    _ => {}
                                }
                            }
                            if !http_jobs.is_empty() {
                                if let Ok(net) = crate::net::Net::new() {
                                    for (req_id, url) in http_jobs {
                                        if let Ok(Some(body)) = net.bytes_up_to(&url, 4 * 1024 * 1024) {
                                            let ev = crate::extensions::wasm::encode_http_done_event(req_id, 200, body);
                                            if let Ok(upd) = inst.send_event(ev, crate::extensions::wasm::TurnInput::default()) {
                                                for eff in upd.effects {
                                                    if let crate::extensions::wasm::Effect::ClipWrite { text } = eff {
                                                        let _ = write(windows::Win32::Foundation::HWND(hwnd_raw as *mut _), Payload::Text(&text), false);
                                                    } else if matches!(eff, crate::extensions::wasm::Effect::StoreDirty) {
                                                        kv_dirty = true;
                                                    }
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                            if kv_dirty {
                                let _ = crate::extensions::wasm::save_kv(&kv_path, &inst.kv_snapshot());
                            }
                            if sec_dirty {
                                let _ = crate::extensions::wasm::save_kv(&sec_path, &inst.secrets_snapshot());
                            }
                            inst.close();
                        }
                        Err(e) => log::debug(&format!("wasm plugin error ({id_owned}): {e}")),
                    }
                });
                true
            }
        }
    }

    fn run_quick_action(&mut self, action: &str, ctx: &Ctx) -> bool {
        if let Some(id) = action.strip_prefix("snap:") {
            if let Some(spec) = crate::extensions::snap::SNAPS.iter().find(|s| s.id == id) {
                return crate::extensions::snap::snap_foreground(spec.kind, ctx.hwnd);
            }
            return false;
        }
        if action == "ocr:screen" {
            let hwnd_raw = ctx.hwnd.0 as isize;
            crate::net::spawn("screen-ocr", move || {
                let rect = crate::tools::capture::whole();
                match crate::tools::ocr::recognize_rect(rect) {
                    Ok(text) if !text.is_empty() => {
                        let _ = write(windows::Win32::Foundation::HWND(hwnd_raw as *mut _), Payload::Text(&text), false);
                    }
                    Ok(_) => log::debug("screen OCR found no text"),
                    Err(e) => log::debug(&format!("screen OCR failed: {e}")),
                }
            });
            return true;
        }
        if let Some(text) = action.strip_prefix("deck:push:") {
            self.paste_deck.push(text);
            return true;
        }
        match action {
            "deck:pop" => {
                if let Some(next) = self.paste_deck.pop_next() {
                    return copy_answer(&next, ctx.hwnd);
                }
                false
            }
            "deck:together" => {
                let joined = self.paste_deck.take_together("\n");
                if !joined.is_empty() {
                    return copy_answer(&joined, ctx.hwnd);
                }
                false
            }
            "deck:clear" => {
                self.paste_deck.clear();
                true
            }
            _ => false,
        }
    }

    fn run(&mut self, i: usize, show: bool, ctx: &Ctx) {
        let Some(f) = self.found.get(i).cloned() else { return };
        let opened = match &f.target {
            Target::File(path) if show => {
                show_in_folder(path);
                true
            }
            Target::Answer(answer) => copy_answer(answer, ctx.hwnd),
            Target::Snippet(body) => {
                let expanded = crate::extensions::snippets::SnippetStore::expand(body, "");
                copy_answer(&expanded, ctx.hwnd)
            }
            Target::Extension { id, arg } => self.run_extension(id, arg, ctx),
            Target::QuickAction(action) => self.run_quick_action(action, ctx),
            t => open(t, &f.name, show, &self.many),
        };
        self.selected = i;
        self.failed = !opened;
        if opened {
            // A window is gone by the next time: its app is kept.
            if let Some(kept) = self.found[..=i].iter().rev().find(|f| !matches!(f.target, Target::Window(_))) {
                self.recent.add(kept);
            }
            // The keyboard goes to what opens, not back to the window before.
            self.field.let_go();
            ctx.tx.send(self.place.done());
        }
    }

    /// Enter: the selected result. The web row only when it was gone to: it
    /// may be there alone because the files haven't come yet, and a file's
    /// name is nobody else's business.
    fn enter(&mut self, show: bool, ctx: &Ctx) {
        if self.waits_for_word() {
            self.web_meant = true;
        } else {
            self.run(self.selected, show, ctx);
        }
    }

    /// The web row is selected only for want of others.
    fn waits_for_word(&self) -> bool {
        !self.web_meant && self.found.get(self.selected).is_some_and(|f| matches!(f.target, Target::Web(_)))
    }

    fn draw_row(&self, p: &mut Painter, r: RectF, i: usize, hits: &mut Vec<HitRegion>) {
        let theme = p.theme.clone();
        let f = &self.found[i];
        let here = i == self.selected && !self.waits_for_word();
        if here {
            p.round_rect(r, 9.0, faint(theme.text, 0x1C));
        }
        let inner = if matches!(f.target, Target::Window(_)) { RectF { x: r.x + WINDOW_IN, w: r.w - WINDOW_IN, ..r } } else { r };
        let x = self.draw_icon(p, inner, f);
        hits.push(HitRegion { rect: r, action: Action::Search(SearchAction::Open(i)), drag: false });
        let mut right = r.x + r.w - 10.0;
        let button = match f.target {
            Target::File(_) if here => Some((GLYPH_FOLDER, 13.0)),
            _ => self.is_running(&f.target).then_some((GLYPH_NEW, 11.0)),
        };
        if let Some((glyph, size)) = button {
            let b = RectF { x: right - SHOW_W + 4.0, y: r.y, w: SHOW_W, h: r.h };
            p.icon(glyph, b, size, theme.text);
            hits.push(HitRegion { rect: b, action: Action::Search(SearchAction::Show(i)), drag: false });
            right = b.x - 4.0;
        }
        let name_st = TextStyle { size: 13.0, weight: if here { 600 } else { 400 }, color: theme.text, ..TextStyle::default() };
        let name_w = if f.detail.is_empty() { right - x } else { (right - x - DETAIL_W).max(120.0).max((p.text_width(f.shown_name(), &name_st) + 2.0).min(right - x - 60.0)) };
        p.text(f.shown_name(), RectF { x, y: r.y, w: name_w, h: r.h }, &name_st);
        let dx = x + name_w + 10.0;
        let detail = if here && self.failed { tr("Couldn't be opened") } else { f.shown_detail() };
        if !detail.is_empty() && right > dx {
            let st = TextStyle { size: 11.5, color: theme.subtext, align: Align::Right, ..TextStyle::default() };
            p.text(detail, RectF { x: dx, y: r.y, w: right - dx, h: r.h }, &st);
        }
    }

    fn draw_recent(&self, p: &mut Painter, list: RectF, hits: &mut Vec<HitRegion>) {
        let theme = p.theme.clone();
        let head = RectF { x: list.x + 9.0, w: list.w - 18.0, h: RECENT_HEAD, ..list };
        let st = TextStyle { size: 11.5, weight: 600, color: theme.subtext, ..TextStyle::default() };
        p.text(tr("Recent"), head, &st);
        p.text(tr("Clear"), head, &TextStyle { align: Align::Right, ..st });
        let clear_w = p.text_width(tr("Clear"), &st).ceil() + 18.0;
        let clear = RectF { x: head.x + head.w - clear_w + 9.0, w: clear_w, ..head };
        hits.push(HitRegion { rect: clear, action: Action::Search(SearchAction::ForgetAll), drag: false });
        let w = (list.w - COLUMN_GAP * (COLUMNS - 1) as f32) / COLUMNS as f32;
        let (_, row_h) = recent_fit(list.h - RECENT_HEAD);
        for i in 0..self.found.len().min(self.rows * COLUMNS) {
            let (column, row) = (i / self.rows, i % self.rows);
            let r = RectF { x: list.x + column as f32 * (w + COLUMN_GAP), y: list.y + RECENT_HEAD + row as f32 * row_h, w, h: row_h };
            self.draw_recent_row(p, r, i, hits);
        }
    }

    fn draw_recent_row(&self, p: &mut Painter, r: RectF, i: usize, hits: &mut Vec<HitRegion>) {
        let theme = p.theme.clone();
        let f = &self.found[i];
        let here = i == self.selected && !self.waits_for_word();
        if here {
            p.round_rect(r, 9.0, faint(theme.text, 0x1C));
        }
        let x = self.draw_icon(p, r, f);
        let forget = RectF { x: r.x + r.w - FORGET_W - 4.0, w: FORGET_W, ..r };
        p.icon(GLYPH_FORGET, forget, 9.0, theme.subtext);
        let st = TextStyle { size: 13.0, color: theme.text, ..TextStyle::default() };
        let name = if here && self.failed { tr("Couldn't be opened") } else { f.shown_name() };
        p.text(name, RectF { x, w: forget.x - x - 4.0, ..r }, &st);
        hits.push(HitRegion { rect: r, action: Action::Search(SearchAction::Open(i)), drag: false });
        hits.push(HitRegion { rect: forget, action: Action::Search(SearchAction::Forget(i)), drag: false });
    }

    /// Draws a row's icon; where its name starts.
    fn draw_icon(&self, p: &mut Painter, r: RectF, f: &Found) -> f32 {
        let icon = RectF { x: r.x + 9.0, y: r.y + (r.h - ICON) / 2.0, w: ICON, h: ICON };
        let color = p.theme.subtext;
        match icon_of(&f.target).and_then(|of| self.icons.get(&of)) {
            Some(pic) => p.picture(pic, icon, false),
            None => p.icon(glyph_of(&f.target), icon, 14.0, color),
        }
        icon.x + ICON + 10.0
    }

    fn draw_hint(&self, p: &mut Painter, r: RectF) {
        let theme = p.theme.clone();
        let st = TextStyle { size: 12.5, color: theme.subtext, align: Align::Center, ..TextStyle::default() };
        let y = r.y + r.h / 2.0 - 22.0;
        p.text(tr("Apps, Windows settings and your files, by name"), RectF { y, h: 20.0, ..r }, &st);
        let keys = if self.no_files { tr("Windows' search isn't running, so files are left out") } else { tr("Enter opens  ·  Ctrl+Enter shows the folder  ·  Esc closes") };
        p.text(keys, RectF { y: y + 22.0, h: 20.0, ..r }, &TextStyle { size: 11.5, ..st });
    }
}

impl Panel for SearchPanel {
    fn id(&self) -> PanelId {
        PanelId::Search
    }

    fn on_open(&mut self, ctx: &mut Ctx) {
        let shell = self.shell.get_or_insert_with(|| Shell::start(ctx.tx.clone(), self.place.tell()));
        // Apps may have been installed since; the old list serves meanwhile.
        shell.apps();
        self.many = ctx.cfg.search.new_window.clone();
        self.forget_windows();
        self.index.get_or_insert_with(|| Files::start(ctx.tx.clone(), self.place.tell()));
        if !self.recent.is_loaded() {
            self.recent = Recent::load(data_dir().join(self.place.history()));
        }
        let dir = data_dir();
        self.extensions = crate::extensions::registry::Registry::load(&dir);
        self.snippets = crate::extensions::snippets::SnippetStore::load(&dir.join("snippets.json"));
        self.ssh_hosts = crate::extensions::ssh::default_config_path()
            .map(|p| crate::extensions::ssh::load_hosts(&p))
            .unwrap_or_default();
        self.refresh();
    }

    fn on_close(&mut self, _ctx: &mut Ctx) {
        self.field.release();
        self.field.text.clear();
        self.only = None;
        self.files.clear();
        self.found.clear();
        self.forget_windows();
        self.selected = 0;
        self.scroll = 0.0;
        self.seen = 0;
        // Answers still on their way are for a search that is over.
        self.asked += 1;
    }

    fn draw(&mut self, p: &mut Painter, area: RectF, hits: &mut Vec<HitRegion>) {
        self.draw_field(p, RectF { h: FIELD_H, ..area }, hits);
        self.draw_list(p, RectF { y: area.y + FIELD_H + FIELD_GAP, h: area.h - FIELD_H - FIELD_GAP, ..area }, hits);
    }

    fn on_action(&mut self, a: &Action, ctx: &mut Ctx) -> bool {
        let Action::Search(a) = a else { return false };
        match a {
            SearchAction::Focus => self.field.focus(ctx.hwnd),
            SearchAction::Open(i) => self.run(*i, false, ctx),
            SearchAction::Show(i) => self.run(*i, true, ctx),
            SearchAction::Forget(i) => {
                if let Some(f) = self.found.get(*i) {
                    self.recent.forget(&f.target);
                    self.refresh();
                }
            }
            SearchAction::ForgetAll => {
                self.recent.clear();
                self.refresh();
            }
        }
        true
    }

    fn field(&mut self) -> Option<&mut Field> {
        Some(&mut self.field)
    }

    fn on_char(&mut self, c: char, ctx: &mut Ctx) -> bool {
        match c {
            '\r' => self.enter(false, ctx),
            // Ctrl+Enter.
            '\n' => self.enter(true, ctx),
            '\u{1b}' if self.field.text.is_empty() => ctx.tx.send(self.place.done()),
            _ => {
                let (before, chosen) = (self.field.text.clone(), self.field.all_selected());
                self.field.on_char(c, ctx.hwnd);
                if self.field.text == before {
                    // Ctrl+A only marks the text: a redraw, no new search.
                    return self.field.all_selected() != chosen;
                }
                self.look();
            }
        }
        true
    }

    fn on_key(&mut self, key: VIRTUAL_KEY, _ctx: &mut Ctx) -> bool {
        // Mirrored, the next column is to the left.
        let key = match key {
            VK_LEFT if crate::i18n::rtl() => VK_RIGHT,
            VK_RIGHT if crate::i18n::rtl() => VK_LEFT,
            other => other,
        };
        let to = if self.in_columns() { moved_across(self.selected, key, self.rows, self.found.len()) } else { moved(self.selected, key, self.rows, self.found.len()) };
        let Some(to) = to else { return false };
        self.selected = to;
        (self.web_meant, self.failed) = (true, false);
        true
    }

    fn smooth_wheel(&self) -> bool {
        true
    }

    /// The list glides, and the selection stays among the rows on view.
    fn set_scroll(&mut self, offset: f32) {
        self.scroll = offset;
        if self.found.is_empty() {
            return;
        }
        let (first, last) = whole_rows(offset, self.room, self.place.row_h());
        let to = self.selected.clamp(first, last.min(self.found.len() - 1));
        if to != self.selected {
            self.selected = to;
            (self.web_meant, self.failed) = (true, false);
        }
        self.seen = self.selected;
    }

    fn on_wheel(&mut self, delta: i32) -> bool {
        // Without animations the wheel moves the selection, a row a notch.
        let key = if delta > 0 { VK_UP } else { VK_DOWN };
        let to = moved(self.selected, key, self.rows, self.found.len());
        let changed = to.is_some_and(|t| t != self.selected);
        self.selected = to.unwrap_or(self.selected);
        if changed {
            (self.web_meant, self.failed) = (true, false);
        }
        changed
    }

    fn holds_open(&self) -> bool {
        self.field.has_keyboard()
    }

    fn on_event(&mut self, e: &AppEvent, ctx: &mut Ctx) -> bool {
        let news = match (self.place, e) {
            (Place::Island, AppEvent::Search(n)) | (Place::Dock, AppEvent::DockSearch(n)) => n,
            _ => return false,
        };
        match news {
            News::Apps(list) => {
                self.apps = list.clone();
                self.refresh();
            }
            News::Files { asked, paths } => {
                if *asked != self.asked {
                    return false;
                }
                self.no_files = paths.is_none();
                self.files = paths.clone().unwrap_or_default();
                self.refresh();
            }
            News::Windows(list) => {
                // Ones asked for before Search closed are out of date.
                self.windows.extend(list.iter().filter(|(id, _)| self.windows_asked.contains(id)).cloned());
                self.refresh();
            }
            // For Start, which asked.
            News::Names(_) | News::Added(_) | News::Account { .. } | News::Scenery { .. } => return false,
            News::Icons(all) => {
                let pixels: Vec<_> = all.iter().map(|i| (i.size.0, i.size.1, i.pixels.as_slice())).collect();
                match together(ctx.dev, &pixels) {
                    Ok(pics) => self.icons.extend(all.iter().map(|i| i.of.clone()).zip(pics)),
                    Err(e) => log::debug(&format!("search icons failed: {e}")),
                }
            }
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_docks_search_has_a_history_of_its_own() {
        assert_ne!(Place::Island.history(), Place::Dock.history());
        assert!(matches!(Place::Island.tell()(News::Apps(Vec::new())), AppEvent::Search(_)));
        assert!(matches!(Place::Dock.tell()(News::Apps(Vec::new())), AppEvent::DockSearch(_)));
        assert!(matches!(Place::Dock.done(), AppEvent::CloseDockSearch));
        assert!(matches!(Place::Island.done(), AppEvent::CloseIsland));
    }

    #[test]
    fn a_chosen_kind_leaves_the_others_out() {
        let mut s = SearchPanel::on_the_dock();
        s.apps = vec![AppItem { name: "Camera".into(), id: "cam".into() }];
        s.files = vec!["D:\\camera notes.txt".into()];
        s.field.text = "camera".into();
        s.refresh();
        assert!(s.found.len() > 3, "an app, a file, a settings page and the web");
        for (only, is) in [(Only::Apps, 1), (Only::Files, 1), (Only::Settings, 1)] {
            s.only = Some(only);
            s.refresh();
            assert!(s.found.len() == is && only.fits(&s.found[0].target), "{only:?}: {:?}", s.found);
        }
    }

    #[test]
    fn the_rest_of_the_name_stands_ready_after_what_is_typed() {
        let mut s = SearchPanel::on_the_dock();
        s.apps = vec![AppItem { name: "Calculator".into(), id: "calc".into() }];
        for (typed, rest) in [("calc", Some("ulator")), ("CALC", Some("ulator")), ("calculator", None), ("lator", None), ("zz", None)] {
            s.field.text = typed.into();
            s.look();
            assert_eq!(s.rest_of_name().as_deref(), rest, "{typed}");
        }
    }

    #[test]
    fn a_long_path_fits_in_the_field_whole() {
        let path = format!("C:/{}report.pdf", "a long folder name/".repeat(12));
        let mut s = SearchPanel::new();
        assert!(s.field.paste(&path));
        assert_eq!(s.field.text, path);
    }

    #[test]
    fn recent_fits_five_rows_at_the_default_height_and_fills_the_list() {
        // The island's default open height (260) less the tabs, margins,
        // search field and the "Recent" line.
        let room = 260.0 - 40.0 - 6.0 - 16.0 - FIELD_H - FIELD_GAP - RECENT_HEAD;
        let (rows, h) = recent_fit(room);
        assert_eq!(rows, 5);
        assert!((rows as f32 * h - room).abs() < 0.01, "no gap under the last row");
        assert_eq!(recent_fit(10.0).0, 1, "always one row");
    }

    #[test]
    fn the_selected_row_is_always_on_view() {
        // Rows are 30 high and the list shows 90 (three rows).
        assert_eq!(scroll_to_show(0.0, 0, 90.0, 30.0), 0.0);
        assert_eq!(scroll_to_show(0.0, 2, 90.0, 30.0), 0.0);
        assert_eq!(scroll_to_show(0.0, 5, 90.0, 30.0), 90.0);
        assert_eq!(scroll_to_show(120.0, 1, 90.0, 30.0), 30.0);
        assert_eq!(scroll_to_show(30.0, 2, 90.0, 30.0), 30.0);
        assert_eq!(whole_rows(0.0, 90.0, 30.0), (0, 2));
        assert_eq!(whole_rows(45.0, 90.0, 30.0), (2, 3));
        // The dock's rows are taller.
        assert_eq!(whole_rows(46.0, 92.0, 46.0), (1, 2));
        // At 125% a row is 57.5 pixels, and the list stops at the 58th.
        assert_eq!(whole_rows(46.4, 92.0, 46.0), (1, 2));
        assert_eq!(whole_rows(45.6, 92.0, 46.0), (1, 2));
    }

    #[test]
    fn keys_move_the_selection_and_stop_at_the_ends() {
        assert_eq!(moved(0, VK_DOWN, 5, 3), Some(1));
        assert_eq!(moved(2, VK_DOWN, 5, 3), Some(2));
        assert_eq!(moved(0, VK_UP, 5, 3), Some(0));
        assert_eq!(moved(1, VK_NEXT, 5, 12), Some(6));
        assert_eq!(moved(0, VK_DOWN, 5, 0), None);
        assert_eq!(moved(0, VIRTUAL_KEY(0x41), 5, 3), None);
    }

    #[test]
    fn left_and_right_go_to_the_other_column_if_there_is_a_row() {
        assert_eq!(moved_across(1, VK_RIGHT, 5, 10), Some(6));
        assert_eq!(moved_across(6, VK_LEFT, 5, 10), Some(1));
        assert_eq!(moved_across(3, VK_RIGHT, 5, 7), Some(3));
        assert_eq!(moved_across(1, VK_LEFT, 5, 7), Some(1));
        assert_eq!(moved_across(4, VK_DOWN, 5, 7), Some(5));
    }

    fn opened(names: &[&str]) -> SearchPanel {
        let mut s = SearchPanel::new();
        for n in names.iter().rev() {
            s.recent.add(&Found { name: n.to_string(), detail: String::new(), target: Target::File(format!("D:\\{n}")) });
        }
        s.refresh();
        s
    }

    #[test]
    fn what_was_opened_shows_until_something_is_typed() {
        let mut s = opened(&["b.txt", "a.txt"]);
        assert_eq!(s.found.iter().map(|f| f.name.as_str()).collect::<Vec<_>>(), ["b.txt", "a.txt"]);
        s.field.text = "bluetooth".into();
        s.look();
        assert!(s.found.iter().all(|f| f.name != "b.txt"));
        s.field.text.clear();
        s.look();
        assert_eq!(s.found.len(), 2);
    }

    /// Run with NP_SHOTS set to look at it.
    #[test]
    fn ten_fit_and_each_can_be_opened_or_taken_off() {
        let names = ["Holiday plan.docx", "A file with quite a long name that has to be cut somewhere.pdf", "Budget.xlsx", "Photos", "Song.mp3", "Notes.txt", "Invoice.pdf", "Report.docx", "Slides.pptx", "Plan.png"];
        let mut s = opened(&names);
        let mut hits = Vec::new();
        crate::ui::painter::shot::take("search-recent", 528, 198, |p| s.draw(p, RectF { x: 0.0, y: 0.0, w: 528.0, h: 198.0 }, &mut hits));
        let has = |a: SearchAction| hits.iter().any(|h| matches!(&h.action, Action::Search(b) if *b == a));
        assert!(has(SearchAction::Open(9)) && has(SearchAction::Forget(9)) && has(SearchAction::ForgetAll));
        assert!(hits.iter().all(|h| h.rect.y + h.rect.h <= 198.0));
    }

    #[test]
    fn the_web_row_is_only_meant_when_gone_to() {
        let mut s = SearchPanel::new();
        s.field.text = "my salary".into();
        s.look();
        assert!(s.found.len() == 1 && s.waits_for_word());
        s.web_meant = true;
        assert!(!s.waits_for_word());
        // Typing on takes it back; a file needs no second word.
        s.look();
        assert!(s.waits_for_word());
        s.files = vec!["D:\\my salary.xlsx".into()];
        s.refresh();
        assert!(!s.waits_for_word());
    }

    #[test]
    fn typing_finds_at_once_and_late_answers_are_dropped() {
        let mut s = SearchPanel::new();
        s.apps = vec![AppItem { name: "Notepad".into(), id: "n".into() }];
        s.field.text = "note".into();
        s.look();
        assert_eq!(s.found[0].name, "Notepad");
        s.files = vec!["D:\\notes.txt".into(), "D:\\other.txt".into()];
        s.look();
        assert_eq!(s.files, ["D:\\notes.txt"]);
        assert_eq!(s.asked, 2);
    }

    /// Run with NP_SHOTS set to look at it.
    #[test]
    fn a_running_app_lists_its_windows_and_offers_a_new_one() {
        let mut s = SearchPanel::new();
        s.apps = vec![AppItem { name: "Visual Studio Code".into(), id: "code".into() }, AppItem { name: "Visual Studio".into(), id: "vs".into() }];
        s.windows.insert("code".into(), Open { running: true, listed: vec![(7, "main.rs - PixelPerch".into()), (8, String::new())] });
        s.field.text = "visual".into();
        s.look();
        let at = s.found.iter().position(|f| f.target == Target::App("code".into())).unwrap();
        assert_eq!(s.found[at + 1].target, Target::Window(7));
        assert_eq!((s.selected, s.found.len()), (0, 5), "two apps, two windows and the web");
        let mut hits = Vec::new();
        crate::ui::painter::shot::take("search-windows", 528, 198, |p| s.draw(p, RectF { x: 0.0, y: 0.0, w: 528.0, h: 198.0 }, &mut hits));
        let plus = |i| hits.iter().any(|h| matches!(h.action, Action::Search(SearchAction::Show(n)) if n == i));
        assert!(plus(at) && !plus(at + 1) && !plus(if at == 0 { 3 } else { 0 }), "only the app that runs");
    }

    #[test]
    #[ignore = "a picture for the README"]
    fn picture_search() {
        let mut s = opened(&["Holiday plan.docx", "Budget.xlsx", "Photos", "Evening.mp3", "Notes.txt", "Invoice.pdf", "Report.docx", "Slides.pptx"]);
        crate::ui::painter::shot::tab(PanelId::Search, |p, area, hits| s.draw(p, area, hits));
    }
}
