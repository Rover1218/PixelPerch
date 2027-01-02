//! The dock's own Start and Search (#336, #375), made of several pieces of
//! glass (`layout::Part`) that spring out of the dock, turn into one another
//! and grow: what is in them, and what a click or key does. `host.rs` opens
//! their window and does what is asked for (`Todo`); `draw.rs` paints them.
//!
//! Search here is a second `SearchPanel`, with its own history, apart from
//! the island's. Start has the same one behind its field: typing anywhere
//! searches.

pub mod account;
pub mod added;
mod apps;
mod draw;
pub mod folders;
mod host;
pub mod layout;
mod open;
pub mod power;
pub mod scenery;
#[cfg(test)]
mod tests;

pub use host::ours;

use std::collections::HashMap;
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::Graphics::Direct2D::ID2D1Bitmap1;
use windows::Win32::UI::Input::Ime::{GCS_COMPSTR, GCS_RESULTSTR, ISC_SHOWUICOMPOSITIONWINDOW};
use windows::Win32::UI::Input::KeyboardAndMouse::{GetKeyState, VIRTUAL_KEY, VK_APPS, VK_DOWN, VK_END, VK_ESCAPE, VK_F10, VK_HOME, VK_LEFT, VK_NEXT, VK_PRIOR, VK_RETURN, VK_RIGHT, VK_SHIFT, VK_TAB, VK_UP};
use windows::Win32::UI::WindowsAndMessaging::{
    ASFW_ANY, AllowSetForegroundWindow, DefWindowProcW, WM_CHAR, WM_IME_COMPOSITION, WM_IME_ENDCOMPOSITION, WM_IME_REQUEST, WM_IME_SETCONTEXT, WM_IME_STARTCOMPOSITION, WM_KEYDOWN, WM_KILLFOCUS,
    WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_RBUTTONUP, WM_SYSKEYDOWN,
};

use self::account::Account;
use self::apps::{Line, Section};
use self::folders::{Kept, Key, Slot, moved};
use self::layout::{Body, COLS, FOLDER, Over, PARTS, Part, Place, Way};
use self::open::{Open, folder_commands};
use self::power::Power;
use super::pins::{self, PinTarget};
use crate::app::{ime_steps, ime_string, joined};
use crate::config::{Config, Rgba};
use crate::events::{AppEvent, EventSender, WM_APP_FRAME};
use crate::layout::RectF;
use crate::panels::{Ctx, Panel};
use crate::render::device::RenderDevice;
use crate::music::{MediaSnapshot, MusicAction};
use crate::search::panel::{Only, SearchAction, SearchPanel, open_app};
use crate::search::{AppItem, Found, News, Target};
use crate::ui::glide::{Frames, Glide, on_pixel};
use crate::ui::hit::{Action, HitRegion, hit_test};
use crate::ui::scroll::ScrollInfo;

/// What of it is open.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum What {
    Start,
    Search,
}

/// What shows below the field while nothing is typed.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum View {
    #[default]
    Home,
    Apps,
}

/// Where the account's links lead: Microsoft's own pages.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Link {
    Microsoft,
    Office,
    Storage,
    Benefits,
    Account,
    Settings,
}

impl Link {
    pub fn address(self) -> &'static str {
        match self {
            Link::Microsoft => "https://account.microsoft.com/",
            Link::Office => "https://portal.office.com/account",
            Link::Storage => "https://onedrive.live.com/",
            // Its page of what was bought, and what comes with it.
            Link::Benefits => "https://account.microsoft.com/services",
            Link::Account => "ms-settings:yourinfo",
            Link::Settings => "ms-settings:",
        }
    }
}

/// A line of the menu an app or a folder has on a right click.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AppCmd {
    Open,
    AsAdmin,
    ShowInFolder,
    Pin,
    Unpin,
    ToFront,
    ToDock,
    OffDock,
    Uninstall,
    /// A folder's: another name, and its apps among the pins again.
    Rename,
    Ungroup,
}

impl AppCmd {
    fn name(self) -> &'static str {
        match self {
            AppCmd::Open => k!("Open"),
            AppCmd::AsAdmin => k!("Run as administrator"),
            AppCmd::ShowInFolder => k!("Show in folder"),
            AppCmd::Pin => k!("Pin to Start"),
            AppCmd::Unpin => k!("Unpin from Start"),
            AppCmd::ToFront => k!("Move to front"),
            AppCmd::ToDock => k!("Pin to taskbar"),
            AppCmd::OffDock => k!("Unpin from taskbar"),
            AppCmd::Uninstall => k!("Uninstall"),
            AppCmd::Rename => k!("Rename"),
            AppCmd::Ungroup => k!("Ungroup"),
        }
    }

    fn glyph(self) -> char {
        match self {
            AppCmd::Open => '\u{E8A7}',
            AppCmd::AsAdmin => '\u{E7EF}',
            AppCmd::ShowInFolder => '\u{E838}',
            AppCmd::Pin | AppCmd::ToDock => '\u{E718}',
            AppCmd::Unpin | AppCmd::OffDock => '\u{E77A}',
            AppCmd::ToFront => '\u{E898}',
            AppCmd::Uninstall => '\u{E74D}',
            AppCmd::Rename => '\u{E8AC}',
            AppCmd::Ungroup => '\u{E80A}',
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum StartAction {
    /// A pinned app, by its entry.
    Pin(String),
    /// A folder among the pins.
    Folder(u32),
    /// The name of the open folder: it is typed there.
    FolderName,
    /// An app of "All apps".
    App(usize),
    All,
    Home,
    /// A letter beside "All apps": to its apps.
    Letter(usize),
    /// Only one kind of result.
    Only(Only),
    /// The chosen result: opens it, or (true) shows it in its folder.
    Chosen(bool),
    Account,
    PowerMenu,
    Do(Power),
    Link(Link),
    Cmd(AppCmd),
    /// Outside an open card: it closes.
    CloseCard,
    /// Part of a card that does nothing.
    Nothing,
}

/// A small menu over Start.
#[derive(Clone, Debug, PartialEq)]
enum Card {
    Power,
    Account,
    /// Of an app (its entry and name), opened at a point.
    App { entry: String, name: String, cmds: Vec<AppCmd>, at: (f32, f32) },
    /// The same of a folder.
    Folder { id: u32, cmds: Vec<AppCmd>, at: (f32, f32) },
}

impl Card {
    /// The piece of glass it is in: two of the buttons grow into theirs.
    fn part(&self) -> Part {
        match self {
            Card::Power => Part::Power,
            Card::Account => Part::Account,
            Card::App { .. } | Card::Folder { .. } => Part::Menu,
        }
    }
}

/// What the dock has to do for it.
#[derive(Clone, Debug, PartialEq)]
pub enum Todo {
    Close,
    /// Something was opened: what comes gets the keyboard.
    Opened,
    /// All of the pins, and the folders among them when those have changed.
    SavePins(Vec<String>, Option<Vec<Kept>>),
    /// Puts this entry on the dock, or takes it off.
    Dock(String, bool),
    Power(Power),
}

/// What came of a message.
#[derive(Default)]
pub struct Reply {
    pub result: Option<LRESULT>,
    pub redraw: bool,
    pub todo: Option<Todo>,
}

impl Reply {
    fn done(redraw: bool) -> Reply {
        Reply { result: Some(LRESULT(0)), redraw, todo: None }
    }

    fn asks(t: Todo) -> Reply {
        Reply { result: Some(LRESULT(0)), redraw: true, todo: Some(t) }
    }
}

/// A pin held down, or dragged to another place.
struct Drag {
    what: Key,
    /// The pins as they were.
    before: Vec<Slot>,
    /// Where it was pressed, and where the pointer is.
    from: (f32, f32),
    at: (f32, f32),
    moving: bool,
    /// Where the pointer rests, and since when.
    rests: ((f32, f32), Instant),
    /// What it goes into a folder with when it is let go.
    onto: Option<Key>,
}

impl Drag {
    fn new(what: Key, before: Vec<Slot>, at: (f32, f32)) -> Drag {
        Drag { what, before, from: at, at, moving: false, rests: (at, Instant::now()), onto: None }
    }

    fn to(&mut self, at: (f32, f32)) {
        self.at = at;
        self.moving |= apart(at, self.from) > DRAG_FROM;
        if apart(at, self.rests.0) > RESTS_WITHIN {
            self.rests = (at, Instant::now());
        }
    }
}

/// How far a held pin moves before it is dragged (DIP).
const DRAG_FROM: f32 = 6.0;
/// A dragged pin rests after this long, within so much (DIP): over the middle
/// of another it is then meant to go into a folder with it.
const RESTS_AFTER: Duration = Duration::from_millis(350);
const RESTS_WITHIN: f32 = 4.0;
/// This far out of an open folder (DIP), an app is taken out of it.
const TAKEN_OUT: f32 = 12.0;
/// How fast things settle where they belong: the part of the way left after
/// a second is e^-this.
const SETTLE: f32 = 18.0;
/// How much larger an app's icon is under the pointer, and pressed.
const GROWN: f32 = 1.0;
const PRESSED: f32 = -0.6;
/// The scroll of a notch of the wheel in "All apps" (DIP).
const NOTCH: f32 = 96.0;
/// Something under the pointer, and the piece it is in.
type Under = (Part, Action);

pub struct Launcher {
    cfg: Config,
    tx: EventSender,
    search: SearchPanel,
    what: What,
    view: View,
    /// Something is typed: results show in place of the view.
    typed: bool,
    pins: Vec<Slot>,
    /// What they are made of, as it is kept: the plain list, the folders, and
    /// which apps in those are gone from this PC.
    saved: Vec<String>,
    folders: Vec<Kept>,
    gone: Vec<String>,
    /// The same as it was heard while someone was at the pins: for the next time.
    gone_since: Option<Vec<String>>,
    open: Option<Open>,
    /// The dock's own pins.
    dock: Vec<String>,
    /// What pins are called.
    names: HashMap<String, String>,
    /// The colour of each icon: its tile is lit in it.
    shades: HashMap<String, Rgba>,
    /// The ids of the apps that came lately.
    new: Vec<String>,
    sections: Vec<Section>,
    lines: Vec<(Line, f32)>,
    lines_h: f32,
    account: Account,
    picture: Option<ID2D1Bitmap1>,
    scenery: Option<scenery::Seen>,
    wall: Option<ID2D1Bitmap1>,
    media: Option<MediaSnapshot>,
    art: Option<crate::render::image::Art>,
    can: power::Can,
    card: Option<Card>,
    /// When what shows in the largest piece came in.
    came: Instant,
    animate: bool,
    pace: f32,
    size: (f32, f32),
    scale: f32,
    /// The dock is along the top: so is the bar.
    bar_first: bool,
    hits: [Vec<HitRegion>; PARTS],
    /// The pieces that have to be drawn again.
    marked: [bool; PARTS],
    pointer: Option<(f32, f32)>,
    hover: Option<Under>,
    pressed: Option<Under>,
    /// What the arrow keys are on.
    focus: Option<Under>,
    /// How much larger things are drawn now: they grow under the pointer.
    grown: Vec<(Under, f32)>,
    /// Where each pin is drawn: they glide to a new place.
    spots: HashMap<Key, (f32, f32)>,
    drag: Option<Drag>,
    /// The letters beside "All apps" are pulled along.
    on_rail: bool,
    near_rail: bool,
    scroll: f32,
    info: Option<ScrollInfo>,
    /// The scrollbar is dragged: how far into its thumb.
    bar_drag: Option<f32>,
    glide: Glide,
    frames: Option<Frames>,
    /// Something changed that can wait for the next frame.
    waits: bool,
    last_frame: Option<Instant>,
    cursor: crate::ui::ime::Cursor,
    half: Option<u16>,
    /// Enter or Esc did something as a key: its character does nothing more.
    done_as_key: bool,
    composed: String,
    /// What everything else has stepped back for.
    pub stepped_back: Option<Part>,
}

/// The icon an entry of the pins has: its own.
fn found_for(name: &str, entry: &str) -> Found {
    let (detail, target) = match pins::pin_target(entry) {
        PinTarget::App(id) => (k!("App").to_string(), Target::App(id)),
        PinTarget::Path(p) => (crate::search::split_path(&p).1.to_string(), Target::File(p.clone())),
    };
    Found { name: name.to_string(), detail, target }
}

/// The entry of an app from the Applications folder.
fn entry_of(app: &AppItem) -> String {
    format!("shell:AppsFolder\\{}", app.id)
}

/// The further of the two ways, across and down.
fn apart(a: (f32, f32), b: (f32, f32)) -> f32 {
    (a.0 - b.0).abs().max((a.1 - b.1).abs())
}

/// The menu of an app: `pinned` is its place among Start's pins. Packaged apps
/// get "Run as administrator" only when Windows Shell exposes the `runas` verb.
fn commands(pinned: Option<usize>, on_dock: bool, can_admin: bool, show_in_folder: bool) -> Vec<AppCmd> {
    let mut out = vec![AppCmd::Open];
    if can_admin {
        out.push(AppCmd::AsAdmin);
    }
    if show_in_folder {
        out.push(AppCmd::ShowInFolder);
    }
    out.push(if pinned.is_some() { AppCmd::Unpin } else { AppCmd::Pin });
    if pinned.is_some_and(|i| i > 0) {
        out.push(AppCmd::ToFront);
    }
    out.push(if on_dock { AppCmd::OffDock } else { AppCmd::ToDock });
    out.push(AppCmd::Uninstall);
    out
}

/// The pin a click on `a` would open.
fn pin_of(a: &Action) -> Option<Key> {
    match a {
        Action::Start(StartAction::Pin(e)) => Some(Key::App(e.clone())),
        Action::Start(StartAction::Folder(id)) => Some(Key::Folder(*id)),
        _ => None,
    }
}

fn action_of(k: &Key) -> Action {
    Action::Start(match k {
        Key::App(e) => StartAction::Pin(e.clone()),
        Key::Folder(id) => StartAction::Folder(*id),
    })
}

fn key_down(k: VIRTUAL_KEY) -> bool {
    unsafe { GetKeyState(i32::from(k.0)) < 0 }
}

impl Launcher {
    pub fn new(cfg: &Config, tx: &EventSender) -> Launcher {
        Launcher {
            cfg: cfg.clone(),
            tx: tx.clone(),
            search: SearchPanel::on_the_dock(),
            what: What::Start,
            view: View::Home,
            typed: false,
            pins: Vec::new(),
            saved: Vec::new(),
            folders: Vec::new(),
            gone: Vec::new(),
            gone_since: None,
            open: None,
            dock: Vec::new(),
            names: HashMap::new(),
            shades: HashMap::new(),
            new: Vec::new(),
            sections: Vec::new(),
            lines: Vec::new(),
            lines_h: 0.0,
            account: Account::default(),
            picture: None,
            scenery: None,
            wall: None,
            media: None,
            art: None,
            can: power::Can::default(),
            card: None,
            came: Instant::now(),
            animate: true,
            pace: 1.0,
            size: (0.0, 0.0),
            scale: 1.0,
            bar_first: false,
            hits: Default::default(),
            marked: [true; PARTS],
            pointer: None,
            hover: None,
            pressed: None,
            focus: None,
            grown: Vec::new(),
            spots: HashMap::new(),
            drag: None,
            on_rail: false,
            near_rail: false,
            scroll: 0.0,
            info: None,
            bar_drag: None,
            glide: Glide::default(),
            frames: None,
            waits: false,
            last_frame: None,
            cursor: crate::ui::ime::Cursor::default(),
            half: None,
            done_as_key: false,
            composed: String::new(),
            stepped_back: None,
        }
    }

    pub fn set_config(&mut self, cfg: &Config) {
        self.cfg = cfg.clone();
    }

    /// The folders among the pins, as they were kept.
    pub fn set_folders(&mut self, all: Vec<Kept>) {
        self.folders = all;
    }

    pub fn what(&self) -> What {
        self.what
    }

    /// Runs `f` on the search with what a panel may use.
    fn with_search<R>(&mut self, dev: &RenderDevice, hwnd: HWND, f: impl FnOnce(&mut SearchPanel, &mut Ctx) -> R) -> R {
        let mut ctx = Ctx { cfg: &self.cfg, tx: &self.tx, hwnd, dev };
        f(&mut self.search, &mut ctx)
    }

    /// Gets ready to open: Start's own pins (`None`: never changed, so the
    /// dock's), and the dock's.
    pub fn prepare(&mut self, what: What, dev: &RenderDevice, own: Option<&[String]>, dock: &[String]) {
        self.what = what;
        self.dock = dock.to_vec();
        self.saved = own.unwrap_or(dock).to_vec();
        self.gone = self.gone_since.take().unwrap_or(std::mem::take(&mut self.gone));
        self.pins = folders::slots(&self.saved, &self.folders, &self.gone);
        self.open = None;
        self.view = View::Home;
        self.typed = false;
        self.card = None;
        self.stepped_back = None;
        self.drag = None;
        self.on_rail = false;
        self.focus = None;
        self.hover = None;
        self.pressed = None;
        self.pointer = None;
        self.grown.clear();
        self.spots.clear();
        self.scroll = 0.0;
        self.glide = Glide::default();
        self.can = power::can();
        self.mark_all();
        // No window yet: opening Search needs none.
        self.with_search(dev, HWND::default(), |s, ctx| s.on_open(ctx));
        self.ask_names();
        if what == What::Start {
            let (tx, seen) = (self.tx.clone(), self.scenery.clone());
            let together: Vec<String> = self.folders.iter().flat_map(|f| f.apps.iter().cloned()).collect();
            std::thread::spawn(move || {
                unsafe {
                    let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_APARTMENTTHREADED);
                }
                let (account, picture) = account::read();
                tx.send(AppEvent::DockSearch(News::Account { account, picture }));
                if let Some((seen, picture)) = scenery::look(seen.as_ref()) {
                    tx.send(AppEvent::DockSearch(News::Scenery { seen, picture }));
                }
                // Last: a network folder that doesn't answer takes its time.
                if !together.is_empty() {
                    tx.send(AppEvent::DockSearch(News::Gone(folders::gone(together, pins::still_opens, std::path::Path::exists))));
                }
            });
        }
    }

    /// The song that plays, or none: for the piece beside the picture.
    pub fn set_media(&mut self, media: Option<MediaSnapshot>, dev: &RenderDevice) {
        const ART_PX: u32 = 420;
        let same_art = |a: &Option<MediaSnapshot>, b: &Option<MediaSnapshot>| match (a.as_ref().and_then(|m| m.art.as_ref()), b.as_ref().and_then(|m| m.art.as_ref())) {
            (Some(a), Some(b)) => std::sync::Arc::ptr_eq(a, b),
            (None, None) => true,
            _ => false,
        };
        if !same_art(&self.media, &media) || (self.art.is_none() && media.is_some()) {
            self.art = media.as_ref().and_then(|m| m.art.as_ref()).and_then(|a| crate::render::image::decode_art(dev, a, ART_PX).ok());
        }
        self.media = media;
        self.mark(Part::Now);
    }

    /// The clock's minute is over.
    pub fn tick(&mut self) {
        self.mark(Part::Hero);
        self.mark(Part::Now);
    }

    fn ask_names(&mut self) {
        let missing: Vec<String> = folders::all(&self.pins).chain(&self.dock).filter(|e| !self.names.contains_key(*e)).cloned().collect();
        if !missing.is_empty() {
            self.search.ask_names(missing);
        }
    }

    /// The size of its window with `room` (DIP) for Start beside the dock, or
    /// on a `screen` for Search.
    pub fn wanted_size(&self, room: (f32, f32), screen: (f32, f32)) -> (f32, f32) {
        match self.what {
            What::Start => layout::start_size(room),
            What::Search => layout::spot_size(screen),
        }
    }

    /// Its window is there, `size` large (DIP).
    pub fn opened(&mut self, size: (f32, f32), scale: f32, bar_first: bool) {
        self.size = size;
        self.scale = scale;
        self.bar_first = bar_first;
        self.pace = super::pace();
        self.enter();
    }

    /// Its window goes.
    pub fn closed(&mut self, dev: &RenderDevice, hwnd: HWND) {
        self.frames = None;
        self.last_frame = None;
        self.drag = None;
        self.close_folder();
        self.bar_drag = None;
        self.composed.clear();
        self.cursor.lost_keyboard(hwnd);
        self.with_search(dev, hwnd, |s, ctx| s.on_close(ctx));
        self.hits = Default::default();
        // Large, and soon out of date.
        self.art = None;
    }

    /// It has been closed for a while. The icons stay: together they are small,
    /// and reading them again is work.
    pub fn slim(&mut self) {
        self.grown = Vec::new();
        self.spots = HashMap::new();
    }

    /// What the largest piece shows now comes in.
    fn enter(&mut self) {
        self.came = Instant::now();
        self.mark_all();
    }

    fn mark(&mut self, part: Part) {
        self.marked[part.index()] = true;
    }

    /// Everything that has pins in it.
    fn mark_pins(&mut self) {
        self.mark(Part::Main);
        if self.open.is_some() {
            self.mark(FOLDER);
        }
    }

    fn mark_all(&mut self) {
        self.marked = [true; PARTS];
    }

    /// Whether `part` has to be drawn again; it counts as drawn from now on.
    pub fn take_mark(&mut self, part: Part) -> bool {
        std::mem::take(&mut self.marked[part.index()])
    }

    /// The pieces that show now, and where.
    pub fn arrange(&self) -> Vec<(Part, Place)> {
        if self.what == What::Search {
            let found = self.is_listing().then(|| self.search.found().len());
            let mut all = layout::spot(self.size, found.is_some(), found);
            if let Some(menu @ (Card::App { .. } | Card::Folder { .. })) = &self.card {
                all.push((Part::Menu, self.card_place(menu)));
            }
            return all;
        }
        let (area, bar) = layout::split(self.size, self.bar_first);
        let one = self.typed || self.view == View::Apps;
        let mut all = layout::body(area, if one { Body::One } else { Body::Home });
        all.extend(layout::bar(bar));
        if let Some(r) = self.folder_place() {
            all.push((FOLDER, (r, layout::CARD_RADIUS)));
        }
        if let Some(card) = &self.card {
            let (part, place) = (card.part(), self.card_place(card));
            match all.iter_mut().find(|(p, _)| *p == part) {
                Some(button) => button.1 = place,
                None => all.push((part, place)),
            }
        }
        all
    }

    /// Pieces that don't show can't be clicked, or reached with the keys.
    pub fn forget_absent(&mut self, shown: &[(Part, Place)]) {
        for part in Part::ALL {
            if !shown.iter().any(|(p, _)| *p == part) {
                self.hits[part.index()].clear();
            }
        }
    }

    fn card_place(&self, card: &Card) -> Place {
        let size = self.card_size(card);
        let (_, bar) = layout::split(self.size, self.bar_first);
        let r = match card {
            Card::App { at, .. } | Card::Folder { at, .. } => layout::menu_at(*at, size, self.size),
            Card::Account => layout::grown(bar, size, false, self.bar_first),
            Card::Power => layout::grown(bar, size, true, self.bar_first),
        };
        (r, layout::CARD_RADIUS)
    }

    pub fn place_of(&self, part: Part) -> Option<RectF> {
        self.arrange().into_iter().find(|(p, _)| *p == part).map(|(_, (r, _))| r)
    }

    /// The piece that everything else steps back for.
    pub fn in_front(&self) -> Option<Part> {
        self.card.as_ref().map(Card::part).or(self.open.as_ref().map(|_| FOLDER))
    }

    /// Takes what is open in front away.
    fn close_front(&mut self) -> bool {
        self.close_card() || self.close_folder()
    }

    /// The pins have changed: they are kept as they are now.
    fn save_pins(&mut self) -> Todo {
        let (pins, now) = folders::with_gone(&self.pins, &self.saved, &self.folders, &self.gone);
        let changed = (now != self.folders).then(|| now.clone());
        (self.saved, self.folders) = (pins, now);
        Todo::SavePins(self.saved.clone(), changed)
    }

    /// Those in a folder that can't be opened any more don't show in it. They
    /// stay with the pins that are kept: an app that is just being updated, or
    /// a PC that has just started, looks the same.
    fn take_gone(&mut self, gone: Vec<String>) -> bool {
        if gone == self.gone {
            return false;
        }
        if self.drag.is_some() || self.open.is_some() || self.card.is_some() {
            self.gone_since = Some(gone);
            return false;
        }
        self.gone = gone;
        self.pins = folders::slots(&self.saved, &self.folders, &self.gone);
        self.spots.clear();
        self.mark(Part::Main);
        true
    }

    fn start_frames(&mut self, hwnd: HWND) {
        if self.frames.is_none() && self.is_moving() {
            self.last_frame = Some(Instant::now());
            self.frames = Some(Frames::start(hwnd.0 as isize, WM_APP_FRAME));
        }
    }

    /// News from the background; true: draw again.
    /// It is drawn with the next frame: many of them can come at once.
    pub fn on_news(&mut self, news: News, dev: &RenderDevice, hwnd: HWND) -> bool {
        let changed = self.take_news(news, dev, hwnd);
        if changed && !hwnd.is_invalid() {
            self.waits = true;
            self.start_frames(hwnd);
        }
        changed
    }

    fn take_news(&mut self, news: News, dev: &RenderDevice, hwnd: HWND) -> bool {
        match news {
            News::Names(list) => {
                self.names.extend(list);
                self.mark_all();
                true
            }
            News::Added(new) => {
                self.new = new;
                self.sort_apps();
                self.mark(Part::Main);
                true
            }
            News::Gone(list) => self.take_gone(list),
            News::Account { account, picture } => {
                self.account = account;
                self.picture = picture.and_then(|(w, h, px)| crate::render::image::upload_pbgra(dev, w, h, &px).ok());
                self.mark(Part::Account);
                self.mark(Part::Hero);
                true
            }
            News::Scenery { seen, picture: (w, h, px) } => {
                self.scenery = Some(seen);
                self.wall = crate::render::image::upload_pbgra(dev, w, h, &px).ok();
                self.mark(Part::Hero);
                true
            }
            other => {
                let (apps, icon) = (matches!(other, News::Apps(_)), matches!(other, News::Icons(_)));
                if let News::Icons(all) = &other {
                    self.shades.extend(all.iter().filter_map(|i| Some((i.of.clone(), scenery::shade_of(&i.pixels)?))));
                }
                let changed = self.with_search(dev, hwnd, |s, ctx| s.on_event(&AppEvent::DockSearch(other), ctx));
                if apps {
                    self.search.ask_added();
                    self.sort_apps();
                }
                self.mark_pins();
                if !icon {
                    self.mark(Part::Field);
                }
                if !icon || self.view == View::Home {
                    self.mark(Part::Recent);
                }
                changed
            }
        }
    }

    fn sort_apps(&mut self) {
        self.sections = apps::with_new(self.search.apps(), &self.new);
        (self.lines, self.lines_h) = apps::lines(&self.sections);
    }

    /// What came lately and isn't pinned: entries for one row.
    fn new_entries(&self) -> Vec<String> {
        self.new.iter().map(|id| format!("shell:AppsFolder\\{id}")).filter(|e| !folders::all(&self.pins).any(|p| p.eq_ignore_ascii_case(e))).take(COLS).collect()
    }

    fn name_of(&self, entry: &str) -> String {
        if let Some(n) = self.names.get(entry) {
            return n.clone();
        }
        match pins::pin_target(entry) {
            PinTarget::App(id) => self.search.apps().iter().find(|a| a.id == id).map(|a| a.name.clone()).unwrap_or_default(),
            PinTarget::Path(p) => {
                if p.get(..6).is_some_and(|s| s.eq_ignore_ascii_case("shell:"))
                    && let Some(name) = super::icons::shell_name(&p)
                {
                    return name;
                }
                std::path::Path::new(&p).file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default()
            }
        }
    }

    /// Messages of its window. `at`: the pointer in DIP, for those of the mouse.
    pub fn on_message(&mut self, dev: &RenderDevice, hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM, at: impl Fn(LPARAM) -> (f32, f32)) -> Reply {
        // A click anywhere else keeps the name that is typed.
        let named = match msg {
            WM_LBUTTONDOWN | WM_RBUTTONUP if self.is_naming() && !self.is_on_name(at(lp)) => {
                // A word that isn't done is in the name; it mustn't go on in the search.
                if !std::mem::take(&mut self.composed).is_empty() {
                    crate::ui::ime::give_up(hwnd);
                    self.cursor.composing(hwnd, false);
                }
                self.keep_name()
            }
            _ => None,
        };
        let mut reply = match msg {
            WM_APP_FRAME => self.on_frame(),
            WM_MOUSEMOVE => self.on_move(at(lp)),
            super::WM_MOUSELEAVE => {
                self.pointer = None;
                self.find_hover();
                self.mark_rail();
                Reply::done(true)
            }
            WM_LBUTTONDOWN => self.on_press(hwnd, at(lp)),
            WM_LBUTTONUP => self.on_release(dev, hwnd, at(lp)),
            WM_RBUTTONUP => self.on_right_click(at(lp)),
            WM_MOUSEWHEEL => self.on_wheel(((wp.0 >> 16) & 0xFFFF) as i16 as i32),
            WM_KEYDOWN | WM_SYSKEYDOWN => self.on_key(dev, hwnd, VIRTUAL_KEY(wp.0 as u16), msg == WM_SYSKEYDOWN),
            WM_CHAR => match joined(&mut self.half, wp.0 as u16) {
                Some(c) => Reply::done(self.on_char(c, dev, hwnd)),
                None => Reply::done(false),
            },
            _ => self.on_composing(dev, hwnd, msg, wp, lp),
        };
        reply.todo = reply.todo.or(named);
        // While frames come, the next one draws it all: many moves of the mouse
        // or icons between two frames would only make both late.
        if reply.redraw && self.frames.is_some() && matches!(msg, WM_MOUSEMOVE | WM_MOUSEWHEEL | super::WM_MOUSELEAVE) {
            self.waits = true;
            reply.redraw = false;
        }
        // Moving the pointer and frames say themselves what they changed.
        if reply.redraw && !matches!(msg, WM_APP_FRAME | WM_MOUSEMOVE | super::WM_MOUSELEAVE) {
            self.mark_all();
        }
        self.start_frames(hwnd);
        // The beat goes on only while something moves.
        if msg == WM_APP_FRAME {
            match &self.frames {
                Some(f) if self.is_moving() => f.done(),
                _ => {
                    self.frames = None;
                    self.last_frame = None;
                    // The last picture is of everything at rest.
                    self.mark_pins();
                    reply.redraw = true;
                }
            }
        }
        reply
    }

    /// A keyboard that composes (Chinese, Japanese, Korean), as on the island.
    fn on_composing(&mut self, dev: &RenderDevice, hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> Reply {
        match msg {
            WM_IME_SETCONTEXT => {
                let lp = LPARAM(lp.0 & !(ISC_SHOWUICOMPOSITIONWINDOW as isize));
                Reply { result: Some(unsafe { DefWindowProcW(hwnd, msg, wp, lp) }), ..Reply::default() }
            }
            WM_IME_STARTCOMPOSITION => {
                self.composed.clear();
                self.cursor.composing(hwnd, true);
                Reply::done(false)
            }
            WM_IME_COMPOSITION => {
                let flags = lp.0 as u32;
                if flags & GCS_RESULTSTR.0 != 0 {
                    self.retype(&ime_string(hwnd, GCS_RESULTSTR), dev, hwnd);
                    self.composed.clear();
                    self.cursor.composing(hwnd, false);
                    self.cursor.composing(hwnd, true);
                }
                if flags & GCS_COMPSTR.0 != 0 || flags & GCS_RESULTSTR.0 == 0 {
                    let now = if flags & GCS_COMPSTR.0 != 0 { ime_string(hwnd, GCS_COMPSTR) } else { String::new() };
                    self.retype(&now, dev, hwnd);
                }
                Reply::done(true)
            }
            WM_IME_ENDCOMPOSITION => {
                self.retype("", dev, hwnd);
                self.cursor.composing(hwnd, false);
                Reply::done(true)
            }
            WM_IME_REQUEST if self.cursor.answer(hwnd, wp.0, lp) => Reply { result: Some(LRESULT(1)), ..Reply::default() },
            WM_KILLFOCUS => {
                self.cursor.lost_keyboard(hwnd);
                Reply::default()
            }
            _ => Reply::default(),
        }
    }

    fn retype(&mut self, want: &str, dev: &RenderDevice, hwnd: HWND) {
        let (back, then) = ime_steps(&self.composed, want);
        for _ in 0..back {
            self.on_char('\u{8}', dev, hwnd);
        }
        for c in then.chars() {
            self.on_char(c, dev, hwnd);
        }
        self.composed = want.to_string();
    }

    /// Typing searches, wherever Start is. Enter, Esc and Tab come as keys
    /// first; here they only count in what is typed.
    fn on_char(&mut self, c: char, dev: &RenderDevice, hwnd: HWND) -> bool {
        const PASTE: char = '\u{16}';
        const BACK: char = '\u{8}';
        const ESC: char = '\u{1b}';
        if std::mem::take(&mut self.done_as_key) && matches!(c, ESC | '\r' | '\n') {
            return false;
        }
        if let Some(name) = self.open.as_mut().and_then(|o| o.name.as_mut()) {
            name.on_char(c, hwnd);
            return true;
        }
        if !self.typed && c == BACK && self.search.only().is_some() {
            self.search.set_only(None);
            self.enter();
            return true;
        }
        // Esc came as a key; Enter counts where there is a list.
        if !self.typed && c.is_control() && c != PASTE && (c == ESC || !self.is_listing()) {
            return false;
        }
        self.close_card();
        self.drop_held();
        self.close_folder();
        let changed = self.with_search(dev, hwnd, |s, ctx| s.on_char(c, ctx));
        self.show_typed();
        changed
    }

    /// A list of results shows, with one of them chosen.
    fn is_listing(&self) -> bool {
        self.typed || self.search.only().is_some()
    }

    /// The results come when something is typed, and go with it.
    fn show_typed(&mut self) {
        let typed = self.search.is_typed();
        if typed != self.typed {
            self.typed = typed;
            self.view = View::Home;
            self.scroll = 0.0;
            self.glide = Glide::default();
            self.focus = None;
            self.enter();
        }
        self.find_hover();
    }

    fn on_key(&mut self, dev: &RenderDevice, hwnd: HWND, key: VIRTUAL_KEY, alt: bool) -> Reply {
        self.done_as_key = false;
        if alt && key != VK_F10 {
            // Alt+F4 and the like stay Windows'.
            return Reply::default();
        }
        if self.is_naming() {
            return self.on_naming_key(key);
        }
        if self.is_listing() && self.card.is_none() && (self.typed || key != VK_ESCAPE) {
            // Esc, Enter and letters come as characters.
            let changed = self.with_search(dev, hwnd, |s, ctx| s.on_key(key, ctx));
            return Reply::done(changed);
        }
        self.done_as_key = matches!(key, VK_ESCAPE | VK_RETURN);
        match key {
            VK_ESCAPE => self.back(),
            VK_RETURN => match self.focus.clone() {
                Some(u) => {
                    let reply = self.act(&u.1, dev, hwnd);
                    self.focus_first_in_folder();
                    reply
                }
                None => Reply::done(false),
            },
            VK_TAB => Reply::done(self.next_focus(key_down(VK_SHIFT))),
            VK_APPS => self.menu_for_focus(),
            VK_F10 if key_down(VK_SHIFT) => self.menu_for_focus(),
            VK_UP => Reply::done(self.arrow(Way::Up)),
            VK_DOWN => Reply::done(self.arrow(Way::Down)),
            // Mirrored, left is right.
            VK_LEFT => Reply::done(self.arrow(if crate::i18n::rtl() { Way::Right } else { Way::Left })),
            VK_RIGHT => Reply::done(self.arrow(if crate::i18n::rtl() { Way::Left } else { Way::Right })),
            VK_HOME => Reply::done(self.scroll_by(-self.lines_h)),
            VK_END => Reply::done(self.scroll_by(self.lines_h)),
            VK_NEXT => Reply::done(self.scroll_by(self.info.map_or(0.0, |i| i.view.h - NOTCH))),
            VK_PRIOR => Reply::done(self.scroll_by(-self.info.map_or(0.0, |i| i.view.h - NOTCH))),
            _ => Reply::default(),
        }
    }

    /// Esc: one step back, and at last it closes.
    fn back(&mut self) -> Reply {
        self.drop_held();
        if self.close_front() {
            return Reply::done(true);
        }
        if self.search.only().is_some() {
            self.search.set_only(None);
            self.enter();
            return Reply::done(true);
        }
        match self.view {
            View::Home => Reply::asks(Todo::Close),
            View::Apps => {
                self.go(View::Home);
                Reply::done(true)
            }
        }
    }

    fn go(&mut self, view: View) {
        self.close_folder();
        self.scroll = 0.0;
        self.glide = Glide::default();
        self.view = view;
        self.focus = None;
        self.enter();
    }

    fn open_card(&mut self, card: Card) {
        self.focus = None;
        self.hover = None;
        self.card = Some(card);
        self.mark_all();
    }

    fn close_card(&mut self) -> bool {
        let was = self.card.take().is_some();
        if was {
            self.focus = None;
            self.hover = None;
            self.mark_all();
        }
        was
    }

    // ---- the pointer ----

    fn on_move(&mut self, at: (f32, f32)) -> Reply {
        self.pointer = Some(at);
        self.mark_rail();
        if let (Some(info), Some(into)) = (self.info, self.bar_drag) {
            let to = info.offset_for(info.along(at.0, at.1) - into);
            self.glide.jump(to);
            self.set_scroll(to);
            self.mark_pins();
            return Reply::done(true);
        }
        if self.on_rail {
            self.pull_rail();
            return Reply::done(true);
        }
        if let Some(d) = &mut self.drag {
            d.to(at);
            if d.moving {
                self.pressed = None;
                self.follow_drag();
                self.mark_pins();
                return Reply::done(true);
            }
        }
        self.find_hover();
        Reply::done(self.marked.iter().any(|m| *m))
    }

    /// The letters beside "All apps" swell near the pointer, and shrink once
    /// after it has left them.
    fn mark_rail(&mut self) {
        let near = self.view == View::Apps && !self.typed && self.pointer.is_some_and(|(x, _)| x > self.rail().x - draw::RAIL_NEAR);
        if near || std::mem::replace(&mut self.near_rail, near) {
            self.mark(Part::Main);
        }
        self.near_rail = near;
    }

    /// Held on the letters: the list follows the one under the pointer.
    fn pull_rail(&mut self) {
        let Some((_, y)) = self.pointer else { return };
        let rail = self.rail();
        let Some(k) = (0..self.sections.len()).min_by(|a, b| {
            let far = |i: usize| (draw::rail_letter(rail, i, self.sections.len()).y + 6.0 - y).abs();
            far(*a).total_cmp(&far(*b))
        }) else {
            return;
        };
        self.glide_to(k);
    }

    /// The pins make room where one is dragged; where an app rests on another,
    /// they stay, and it is meant to go into a folder with that.
    fn follow_drag(&mut self) {
        let Some((what, at)) = self.drag.as_ref().filter(|d| d.moving).map(|d| (d.what.clone(), d.at)) else { return };
        if self.open.is_some() && !self.is_taken_out(&what, at) {
            return;
        }
        let Some(from) = self.pins.iter().position(|s| s.is(&what)) else { return };
        let to = self.slot_under(at);
        let over = match what {
            // No folder goes into another.
            Key::Folder(_) => Over::Place(to),
            Key::App(_) => layout::over(self.grid(), self.scroll, at, self.pins.len(), from, self.rests_on(to)),
        };
        if let Over::Place(to) = over
            && from != to
        {
            self.pins = moved(&self.pins, from, to);
        }
        let onto = if let Over::Onto(i) = over { self.pins.get(i).map(Slot::key) } else { None };
        // It grows, as under the pointer.
        if let Some(u) = onto.as_ref().map(|k| (Part::Main, action_of(k))).filter(|u| !self.grown.iter().any(|(g, _)| g == u)) {
            self.grown.push((u, 0.0));
        }
        if let Some(d) = &mut self.drag {
            d.onto = onto;
        }
    }

    /// The place among the pins that is at a point.
    fn slot_under(&self, at: (f32, f32)) -> usize {
        layout::slot_at(self.grid(), COLS, self.scroll, at, self.pins.len())
    }

    /// Whether the dragged pin rests, or does already on what is at `to`.
    fn rests_on(&self, to: usize) -> bool {
        let Some(d) = &self.drag else { return false };
        d.rests.1.elapsed() >= RESTS_AFTER || d.onto.as_ref().is_some_and(|k| self.pins.get(to).is_some_and(|s| s.is(k)))
    }

    /// In an open folder the dragged app changes places with the others; out
    /// of it, it is among the pins again (true).
    fn is_taken_out(&mut self, what: &Key, at: (f32, f32)) -> bool {
        let (Key::App(entry), Some(r), Some(f)) = (what, self.folder_place(), self.opened_folder()) else { return false };
        if r.inset(-TAKEN_OUT).contains(at.0, at.1) {
            let scroll = self.open.as_ref().map_or(0.0, |o| o.scroll);
            let to = layout::slot_at(layout::folder_grid(r), layout::folder_cols(f.apps.len()), scroll, at, f.apps.len());
            if let Some(from) = f.apps.iter().position(|e| e == entry)
                && from != to
            {
                self.pins = folders::moved_within(&self.pins, f.id, from, to);
            }
            return false;
        }
        let last = folders::taken_out(&self.pins, entry, usize::MAX);
        let to = layout::slot_at(self.grid(), COLS, self.scroll, at, last.len());
        self.pins = moved(&last, last.len() - 1, to);
        self.close_folder();
        if let Some(d) = &mut self.drag {
            d.rests = (at, Instant::now());
        }
        true
    }

    /// The pins after the dragged one was let go.
    fn dropped(&mut self, d: &Drag) -> Vec<Slot> {
        let Some(from) = self.pins.iter().position(|s| s.is(&d.what)) else { return self.pins.clone() };
        match (&d.what, &d.onto) {
            (Key::App(entry), Some(onto)) => {
                let now = folders::joined(&self.pins, entry, onto);
                // A new folder is where the pin was that it is made of.
                if let (Some(at), Some(w)) = (self.spots.get(onto).copied(), folders::find(&now, |e| e == entry)) {
                    self.spots.insert(now[w.slot].key(), at);
                }
                now
            }
            // On its way past another: it has that place, as if it had rested.
            _ => moved(&self.pins, from, self.slot_under(d.at)),
        }
    }

    /// What is under a point: only the open card counts while there is one.
    fn under(&self, x: f32, y: f32) -> Option<Under> {
        let look = |part: Part| hit_test(&self.hits[part.index()], x, y).map(|h| (part, h.action.clone()));
        if let Some(front) = self.in_front() {
            return look(front).or(Some((front, Action::Start(StartAction::CloseCard))));
        }
        Part::ALL.into_iter().rev().find_map(look)
    }

    /// What is under the pointer now; true when that is something else.
    fn find_hover(&mut self) -> bool {
        let now = self.pointer.and_then(|(x, y)| self.under(x, y));
        if now == self.hover {
            return false;
        }
        for u in [&self.hover, &now].into_iter().flatten() {
            self.marked[u.0.index()] = true;
        }
        if let Some(u) = &now
            && grows(&u.1)
            && !self.grown.iter().any(|(g, _)| g == u)
        {
            self.grown.push((u.clone(), 0.0));
        }
        self.hover = now;
        true
    }

    fn on_press(&mut self, hwnd: HWND, at: (f32, f32)) -> Reply {
        self.pointer = Some(at);
        self.find_hover();
        self.focus = None;
        unsafe {
            windows::Win32::UI::Input::KeyboardAndMouse::SetCapture(hwnd);
        }
        if let Some(info) = self.info.filter(|i| self.card.is_none() && i.grabs(at.0, at.1)) {
            self.bar_drag = Some(info.along(at.0, at.1) - info.thumb_start());
            return Reply::done(false);
        }
        self.pressed = self.hover.clone();
        match &self.pressed {
            Some((Part::Main | FOLDER, a)) if self.what == What::Start && pin_of(a).is_some() => {
                self.drag = pin_of(a).map(|what| Drag::new(what, self.pins.clone(), at));
            }
            Some((_, Action::Start(StartAction::Letter(_)))) => {
                self.on_rail = true;
                self.pull_rail();
            }
            _ => {}
        }
        Reply::done(true)
    }

    fn on_release(&mut self, dev: &RenderDevice, hwnd: HWND, at: (f32, f32)) -> Reply {
        unsafe {
            let _ = windows::Win32::UI::Input::KeyboardAndMouse::ReleaseCapture();
        }
        self.pointer = Some(at);
        if self.bar_drag.take().is_some() {
            return Reply::done(true);
        }
        let drag = self.drag.take().filter(|d| d.moving);
        let pressed = self.pressed.take();
        self.find_hover();
        if std::mem::take(&mut self.on_rail) {
            return Reply::done(true);
        }
        if let Some(d) = drag {
            // The end of a drag isn't a click; dropped where it was, the pins
            // go on being the dock's.
            self.pins = self.dropped(&d);
            return if self.pins == d.before { Reply::done(true) } else { Reply::asks(self.save_pins()) };
        }
        match self.hover.clone() {
            Some(u) if pressed.as_ref() == Some(&u) => self.act(&u.1, dev, hwnd),
            // Between the pieces is the screen behind them: that is outside.
            None if pressed.is_none() && !self.arrange().iter().any(|(_, (r, _))| r.contains(at.0, at.1)) => Reply::asks(Todo::Close),
            _ => Reply::done(true),
        }
    }

    fn on_right_click(&mut self, at: (f32, f32)) -> Reply {
        self.pointer = Some(at);
        self.find_hover();
        match self.hover.clone() {
            Some((_, Action::Start(StartAction::CloseCard))) => Reply::done(self.close_front()),
            Some((_, a)) if self.card.is_none() => Reply::done(self.menu_of(&a, at)),
            _ => Reply::done(false),
        }
    }

    fn menu_for_focus(&mut self) -> Reply {
        let Some((u, r)) = self.focus.clone().and_then(|u| self.rect_of(&u).map(|r| (u, r))) else { return Reply::done(false) };
        Reply::done(self.menu_of(&u.1, (r.x + r.w / 2.0, r.y + r.h / 2.0)))
    }

    /// The menu of the app or folder `a` stands for, if it is one.
    fn menu_of(&mut self, a: &Action, at: (f32, f32)) -> bool {
        let entry = match a {
            Action::Start(StartAction::Pin(e)) => e.clone(),
            Action::Start(StartAction::Folder(id)) => {
                let Some(i) = self.pins.iter().position(|s| s.is(&Key::Folder(*id))) else { return false };
                self.open_card(Card::Folder { id: *id, cmds: folder_commands(i), at });
                return true;
            }
            Action::Start(StartAction::App(i)) => match self.search.apps().get(*i) {
                Some(app) => entry_of(app),
                None => return false,
            },
            Action::Search(SearchAction::Open(i)) => match self.search.found().get(*i).map(|f| &f.target) {
                Some(Target::App(id)) => format!("shell:AppsFolder\\{id}"),
                _ => return false,
            },
            _ => return false,
        };
        let known = pins::Known::new(pins::keys_for);
        let pinned = folders::find(&self.pins, |p| known.same_app(p, &entry)).map(|w| w.within.unwrap_or(w.slot));
        let on_dock = self.dock.iter().any(|p| known.same_app(p, &entry));
        let name = self.name_of(&entry);
        let show_in_folder = key_down(VK_SHIFT) && pins::program_file(&entry).is_some();
        let cmds = commands(pinned, on_dock, pins::can_run_as_admin(&entry), show_in_folder);
        self.open_card(Card::App { name, cmds, entry, at });
        true
    }

    // ---- scrolling ----

    fn on_wheel(&mut self, delta: i32) -> Reply {
        if self.card.is_some() {
            return Reply::done(false);
        }
        let Some(info) = self.info.filter(|i| i.max() > 0.5) else { return Reply::done(false) };
        if !self.glide.moving() {
            self.glide.jump(info.offset);
        }
        if info.bar {
            self.glide.wheel(delta, info.step * crate::ui::glide::BOOST, info.max());
        } else {
            self.glide.wheel_pages(delta, info.step, info.max(), crate::ui::glide::now_ms());
        }
        self.settle_scroll();
        Reply::done(!self.animate)
    }

    fn scroll_by(&mut self, by: f32) -> bool {
        let Some(info) = self.info.filter(|i| i.max() > 0.5) else { return false };
        if !self.glide.moving() {
            self.glide.jump(info.offset);
        }
        self.glide.shift(by, info.max());
        self.settle_scroll();
        true
    }

    /// Without animations the scroll is where it goes at once.
    fn settle_scroll(&mut self) {
        while !self.animate && self.glide.moving() {
            let at = self.glide.step(1.0);
            self.set_scroll(at);
        }
    }

    fn scroll_now(&self) -> f32 {
        if let Some(o) = &self.open {
            o.scroll
        } else if self.is_listing() { self.search.scrolled() } else { self.scroll }
    }

    fn set_scroll(&mut self, at: f32) {
        let at = on_pixel(at, self.scale);
        if let Some(o) = &mut self.open {
            o.scroll = at;
        } else if self.is_listing() {
            self.search.set_scroll(at);
        } else {
            self.scroll = at;
        }
    }

    // ---- the keyboard ----

    fn rect_of(&self, u: &Under) -> Option<RectF> {
        self.hits[u.0.index()].iter().rev().find(|h| h.action == u.1).map(|h| h.rect)
    }

    /// What the arrow keys can go to: a card's lines while one is open.
    fn reachable(&self) -> Vec<(RectF, Under)> {
        let parts: Vec<Part> = match self.in_front() {
            Some(front) => vec![front],
            None => vec![Part::Main, Part::Recent, Part::Now, Part::Apps, Part::Files, Part::Pages, Part::Account, Part::Settings, Part::Power],
        };
        let counts = |a: &Action| !matches!(a, Action::Start(StartAction::Nothing | StartAction::CloseCard | StartAction::Letter(_)) | Action::Search(SearchAction::Focus | SearchAction::Forget(_)));
        parts.into_iter().flat_map(|p| self.hits[p.index()].iter().map(move |h| (p, h))).filter(|(_, h)| counts(&h.action) && h.rect.w > 0.5 && h.rect.h > 0.5).map(|(p, h)| (h.rect, (p, h.action.clone()))).collect()
    }

    fn arrow(&mut self, way: Way) -> bool {
        let all = self.reachable();
        let rects: Vec<RectF> = all.iter().map(|(r, _)| *r).collect();
        let here = self.focus.as_ref().and_then(|f| self.rect_of(f));
        let to = match here {
            Some(r) => layout::nearest(&rects, r, way),
            None if self.card.is_none() && way == Way::Up => rects.len().checked_sub(1),
            None => (!rects.is_empty()).then_some(0),
        };
        match to {
            Some(i) => self.focus = Some(all[i].1.clone()),
            // At the end of what shows of a long list: it moves on.
            None if self.card.is_none() && matches!(way, Way::Up | Way::Down) => {
                return self.scroll_by(if way == Way::Down { NOTCH } else { -NOTCH });
            }
            None => return false,
        }
        self.keep_focus_in_view(way);
        true
    }

    /// The list follows the arrow keys.
    fn keep_focus_in_view(&mut self, way: Way) {
        let (Some(info), Some(r)) = (self.info, self.focus.as_ref().filter(|f| f.0 == Part::Main).and_then(|f| self.rect_of(f))) else { return };
        if info.bar && self.view == View::Apps && info.over(r.x + r.w / 2.0, r.y + r.h / 2.0) {
            let near_end = r.y + r.h > info.view.y + info.view.h - NOTCH && way == Way::Down;
            let near_start = r.y < info.view.y + NOTCH && way == Way::Up;
            if near_end || near_start {
                self.scroll_by(if near_end { apps::APP_H } else { -apps::APP_H });
            }
        }
    }

    fn next_focus(&mut self, back: bool) -> bool {
        let all = self.reachable();
        if all.is_empty() {
            return false;
        }
        let n = all.len();
        let at = self.focus.as_ref().and_then(|f| all.iter().position(|(_, a)| a == f));
        let to = match (at, back) {
            (None, false) => 0,
            (None, true) => n - 1,
            (Some(i), false) => (i + 1) % n,
            (Some(i), true) => (i + n - 1) % n,
        };
        self.focus = Some(all[to].1.clone());
        true
    }

    // ---- doing it ----

    fn act(&mut self, a: &Action, dev: &RenderDevice, hwnd: HWND) -> Reply {
        if let Action::Music(m) = a {
            crate::music::session::press(*m);
            // Its answer comes a moment later; the button shows it at once.
            if let (MusicAction::PlayPause, Some(media)) = (m, &mut self.media) {
                media.playing = !media.playing;
            }
            return Reply::done(true);
        }
        let Action::Start(a) = a else {
            let changed = self.with_search(dev, hwnd, |s, ctx| s.on_action(a, ctx));
            self.show_typed();
            return Reply::done(changed);
        };
        match a {
            StartAction::Pin(entry) => {
                let name = self.name_of(entry);
                self.open(entry, &name)
            }
            StartAction::Folder(id) => Reply::done(self.open_folder(*id)),
            StartAction::FolderName => {
                self.start_naming(hwnd);
                Reply::done(true)
            }
            StartAction::App(i) => match self.search.apps().get(*i).cloned() {
                Some(app) => self.open(&entry_of(&app), &app.name),
                None => Reply::done(false),
            },
            StartAction::All => {
                self.go(View::Apps);
                self.read_all_icons();
                Reply::done(true)
            }
            StartAction::Home => {
                self.go(View::Home);
                Reply::done(true)
            }
            StartAction::Letter(k) => {
                self.glide_to(*k);
                Reply::done(true)
            }
            StartAction::Chosen(show) => {
                let i = self.search.chosen_at();
                let a = Action::Search(if *show { SearchAction::Show(i) } else { SearchAction::Open(i) });
                self.act(&a, dev, hwnd)
            }
            StartAction::Only(only) => {
                self.search.set_only(Some(*only));
                self.enter();
                Reply::done(true)
            }
            StartAction::Account => {
                self.open_card(Card::Account);
                Reply::done(true)
            }
            StartAction::PowerMenu => {
                self.open_card(Card::Power);
                Reply::done(true)
            }
            StartAction::Do(p) => Reply::asks(Todo::Power(*p)),
            StartAction::Link(l) => {
                let_come_forward();
                crate::controls::system::open(l.address());
                Reply::asks(Todo::Opened)
            }
            StartAction::Cmd(c) => match self.card {
                Some(Card::Folder { id, .. }) => self.folder_command(id, *c, hwnd),
                _ => self.command(*c),
            },
            StartAction::CloseCard => Reply::done(self.close_front()),
            StartAction::Nothing => Reply::done(false),
        }
    }

    /// Every app's icon, from the top of the list on: they are there before
    /// they are scrolled to.
    fn read_all_icons(&mut self) {
        let all: Vec<String> = self.sections.iter().flat_map(|s| &s.apps).filter_map(|i| self.search.apps().get(*i)).map(entry_of).collect();
        for of in all {
            self.search.picture(&of);
        }
    }

    /// Scrolls "All apps" to heading `k`.
    fn glide_to(&mut self, k: usize) {
        let y = self.lines.iter().find(|(l, _)| *l == Line::Letter(k)).map_or(0.0, |(_, y)| *y);
        let max = (self.lines_h - self.list_area().h).max(0.0);
        if !self.glide.moving() {
            self.glide.jump(self.scroll);
        }
        self.glide.limit(max);
        self.glide.aim(y.min(max));
        self.settle_scroll();
        self.mark(Part::Main);
    }

    /// Opens an app, always anew, as Windows' Start does.
    fn open(&mut self, entry: &str, name: &str) -> Reply {
        let_come_forward();
        let opened = match pins::pin_target(entry) {
            PinTarget::App(id) => open_app(&id, name, true, &[]),
            PinTarget::Path(p) => pins::launch(&p),
        };
        if !opened {
            return Reply::done(true);
        }
        if !name.is_empty() {
            self.search.note_opened(&found_for(name, entry));
        }
        Reply::asks(Todo::Opened)
    }

    fn command(&mut self, c: AppCmd) -> Reply {
        let Some(Card::App { entry, name, .. }) = self.card.clone() else { return Reply::done(false) };
        self.close_card();
        let known = pins::Known::new(pins::keys_for);
        let at = folders::find(&self.pins, |p| known.same_app(p, &entry));
        match c {
            AppCmd::Open => return self.open(&entry, &name),
            AppCmd::AsAdmin => {
                let_come_forward();
                pins::launch_as_admin(&entry);
                return Reply::asks(Todo::Opened);
            }
            AppCmd::ShowInFolder => {
                if let Some(path) = pins::program_file(&entry) {
                    let_come_forward();
                    crate::search::shell::show_in_folder(&path);
                }
                return Reply::asks(Todo::Opened);
            }
            AppCmd::Uninstall => {
                let_come_forward();
                crate::controls::system::open("ms-settings:appsfeatures");
                return Reply::asks(Todo::Opened);
            }
            AppCmd::ToDock => {
                self.dock = pins::pinned_with(&self.dock, &entry);
                return Reply::asks(Todo::Dock(entry, true));
            }
            AppCmd::OffDock => {
                self.dock.retain(|p| !known.same_app(p, &entry));
                return Reply::asks(Todo::Dock(entry, false));
            }
            AppCmd::Pin => {
                if at.is_none() && !entry.is_empty() {
                    self.pins.push(Slot::App(entry));
                }
            }
            AppCmd::Unpin => {
                // As it is written among the pins, which can be another way.
                let pin = folders::all(&self.pins).find(|p| known.same_app(p, &entry)).cloned();
                self.pins = pin.map_or(self.pins.clone(), |p| folders::without(&self.pins, &p));
            }
            AppCmd::ToFront => self.pins = at.map_or(self.pins.clone(), |w| folders::to_front(&self.pins, w)),
            AppCmd::Rename | AppCmd::Ungroup => return Reply::done(false),
        }
        self.leave_lost_folder();
        self.ask_names();
        Reply::asks(self.save_pins())
    }

    // ---- moving ----

    fn is_moving(&self) -> bool {
        self.waits
            || self.animate
            && (self.glide.moving() || self.came.elapsed().as_secs_f32() < draw::ENTRANCE_S * self.pace || self.grown.iter().any(|(u, v)| (v - self.wanted_growth(u)).abs() > 0.01) || self.spots_moving())
    }

    fn wanted_growth(&self, u: &Under) -> f32 {
        let onto = self.drag.as_ref().and_then(|d| d.onto.as_ref()).is_some_and(|k| pin_of(&u.1).as_ref() == Some(k));
        if onto {
            GROWN
        } else if self.pressed.as_ref() == Some(u) {
            PRESSED
        } else if self.hover.as_ref() == Some(u) {
            GROWN
        } else {
            0.0
        }
    }

    fn spots_moving(&self) -> bool {
        self.drag.as_ref().is_some_and(|d| d.moving) || self.spots.iter().any(|(e, at)| self.spot_of(e).is_some_and(|to| (to.0 - at.0).abs() + (to.1 - at.1).abs() > 0.5))
    }

    /// Where a pin belongs (the grid unscrolled), also in the open folder.
    fn spot_of(&self, k: &Key) -> Option<(f32, f32)> {
        let inside = self.opened_folder().and_then(|f| Some((f.apps.iter().position(|e| matches!(k, Key::App(a) if a == e))?, f.apps.len())));
        let r = match inside {
            Some((i, n)) => layout::tile(layout::folder_grid(self.folder_place()?), i, layout::folder_cols(n)),
            None => layout::tile(self.grid(), self.pins.iter().position(|s| s.is(k))?, COLS),
        };
        Some((r.x, r.y))
    }

    fn on_frame(&mut self) -> Reply {
        self.waits = false;
        let now = Instant::now();
        let dt = self.last_frame.map_or(0.016, |t| now.duration_since(t).as_secs_f32()).min(0.1);
        self.last_frame = Some(now);
        if self.glide.moving() {
            let was = self.scroll_now();
            let at = self.glide.step(dt);
            self.set_scroll(at);
            // Less than a pixel further nothing looks different.
            if self.scroll_now() != was {
                self.mark_pins();
            }
        }
        if self.came.elapsed().as_secs_f32() < draw::ENTRANCE_S * self.pace + 0.1 {
            self.mark(Part::Main);
        }
        let part = 1.0 - (-dt * SETTLE / self.pace.max(0.1)).exp();
        let wanted: Vec<f32> = self.grown.iter().map(|(u, _)| self.wanted_growth(u)).collect();
        for ((u, v), to) in self.grown.iter_mut().zip(&wanted) {
            if (to - *v).abs() > 0.005 {
                self.marked[u.0.index()] = true;
            }
            *v += (to - *v) * part;
        }
        let mut k = 0;
        self.grown.retain(|(_, v)| {
            k += 1;
            wanted[k - 1] != 0.0 || v.abs() > 0.01
        });
        // Held still, a pin comes to rest without a word from the mouse.
        self.follow_drag();
        if self.spots_moving() {
            self.mark_pins();
        }
        let targets: Vec<(Key, (f32, f32))> = self.spots.keys().filter_map(|e| Some((e.clone(), self.spot_of(e)?))).collect();
        for (e, to) in targets {
            if let Some(at) = self.spots.get_mut(&e) {
                at.0 += (to.0 - at.0) * part;
                at.1 += (to.1 - at.1) * part;
            }
        }
        Reply::done(true)
    }

    fn main_part(&self) -> RectF {
        self.place_of(Part::Main).unwrap_or(RectF { x: 0.0, y: 0.0, w: 0.0, h: 0.0 })
    }

    /// The pins on view.
    fn grid(&self) -> RectF {
        layout::grid(self.main_part())
    }

    /// The room of "All apps", beside its letters.
    fn list_area(&self) -> RectF {
        let r = layout::below_head(self.main_part());
        RectF { w: r.w - draw::RAIL_W, ..r }
    }

    /// The letters beside "All apps".
    fn rail(&self) -> RectF {
        let r = layout::below_head(self.main_part());
        RectF { x: r.x + r.w - draw::RAIL_W + 8.0, w: draw::RAIL_W - 8.0, ..r }
    }
}

/// What opens now may come to the front.
fn let_come_forward() {
    unsafe {
        let _ = AllowSetForegroundWindow(ASFW_ANY);
    }
}

/// Whether something grows a little under the pointer.
fn grows(a: &Action) -> bool {
    match a {
        Action::Start(a) => matches!(a, StartAction::Pin(_) | StartAction::Folder(_) | StartAction::Account | StartAction::PowerMenu | StartAction::Do(_) | StartAction::Only(_) | StartAction::Link(Link::Settings)),
        Action::Music(_) => true,
        // Those in one row under Search; long rows light up instead.
        Action::Search(SearchAction::Open(_)) => true,
        _ => false,
    }
}
