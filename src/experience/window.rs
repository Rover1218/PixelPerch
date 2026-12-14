//! The window of the welcome tour, what's new, an update's notes, a new
//! playlist and backups: drawn like the setup's, on a thread of its own.

use std::path::PathBuf;
use std::sync::atomic::{AtomicIsize, Ordering};

use windows::Foundation::Numerics::Vector2;
use windows::UI::Composition::Desktop::DesktopWindowTarget;
use windows::UI::Composition::{CompositionDrawingSurface, CompositionStretch, SpriteVisual};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{GetMonitorInfoW, MONITOR_DEFAULTTOPRIMARY, MONITORINFO, MonitorFromPoint};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::WinRT::Composition::ICompositorDesktopInterop;
use windows::Win32::UI::HiDpi::{AdjustWindowRectExForDpi, GetDpiForWindow};
use windows::Win32::UI::Input::KeyboardAndMouse::{GetKeyState, VIRTUAL_KEY, VK_DOWN, VK_ESCAPE, VK_LEFT, VK_RETURN, VK_RIGHT, VK_SHIFT, VK_SPACE, VK_TAB, VK_UP};
use windows::Win32::UI::WindowsAndMessaging::{
    CW_USEDEFAULT, CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GWLP_USERDATA, GetClientRect, GetMessageW, GetWindowLongPtrW, IDC_ARROW, IDC_HAND,
    LoadCursorW, LoadIconW, MSG, PostMessageW, PostQuitMessage, RegisterClassExW, SW_SHOWNORMAL, SWP_NOACTIVATE, SWP_NOZORDER, SetCursor, SetWindowLongPtrW, SetWindowPos,
    ShowWindow, TranslateMessage, WINDOW_STYLE, WM_APP, WM_CHAR, WM_CLOSE, WM_DESTROY, WM_DPICHANGED, WM_KEYDOWN, WM_LBUTTONDOWN, WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_NCDESTROY,
    WM_SETCURSOR, WM_SIZE, WNDCLASSEXW, WS_CAPTION, WS_EX_NOREDIRECTIONBITMAP, WS_MINIMIZEBOX, WS_OVERLAPPED, WS_SYSMENU,
};
use windows::core::{HSTRING, Interface, PCWSTR, Result, w};

use super::backup::{self, Backup};
use crate::config::{Rgba, Theme};
use crate::events::AppEvent;
use crate::i18n::tr;
use crate::layout::RectF;
use crate::log;
use crate::render::device::RenderDevice;
use crate::settings::widgets::{self, switch};
use crate::settings::window::{aurora, glass, raise};
use crate::ui::painter::{Align, Painter, TextCache, TextStyle, draw_on};

const CLASS: PCWSTR = w!("PixelPerchWelcome");
pub const W: f32 = 560.0;
pub const H: f32 = 468.0;
const PAD: f32 = 30.0;
const TOP: f32 = 96.0;
const BUTTON_H: f32 = 38.0;
const STYLE: WINDOW_STYLE = WINDOW_STYLE(WS_OVERLAPPED.0 | WS_CAPTION.0 | WS_SYSMENU.0 | WS_MINIMIZEBOX.0);
/// An action that may show a dialog of its own: run once nothing of the
/// window is borrowed.
const WM_ACT: u32 = WM_APP + 1;
const WM_LEAVE: u32 = WM_APP + 2;
const WHITE: Rgba = Rgba(0xFF, 0xFF, 0xFF, 0xFF);
const INK: Rgba = Rgba(0x10, 0x10, 0x12, 0xFF);
const RED: Rgba = Rgba(0xFF, 0x7A, 0x7A, 0xFF);
const STEPS: usize = 3;
const MOST_TYPED: usize = 300;

static OPEN: AtomicIsize = AtomicIsize::new(0);

fn faint(a: u8) -> Rgba {
    Rgba(0xFF, 0xFF, 0xFF, a)
}

/// What the window shows.
pub enum Sheet {
    Tour(usize),
    News,
    Update { version: String, notes: String },
    Playlist,
    Export([bool; 3]),
    Restore { path: PathBuf, backup: Backup },
    Done { ok: bool, title: String, text: String },
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Act {
    Next,
    Back,
    /// Closes; the tour and what's new count as seen.
    Close,
    TrySearch,
    TryAgenda,
    Tour,
    Install,
    Save,
    Export,
    Restore,
    Toggle(usize),
    Field(usize),
}

pub struct View {
    pub sheet: Sheet,
    pub fields: [String; 2],
    pub field: usize,
    pub error: Option<String>,
    scroll: f32,
    hover: Option<usize>,
    focus: Option<usize>,
    /// Ctrl+A chose the whole field: the next key replaces it.
    chosen: bool,
}

impl View {
    pub fn new(sheet: Sheet) -> View {
        View { sheet, fields: Default::default(), field: 0, error: None, scroll: 0.0, hover: None, focus: None, chosen: false }
    }
}

/// Brings the open window forward; false: there is none.
pub fn raise_open() -> bool {
    let h = OPEN.load(Ordering::Acquire);
    if h != 0 {
        raise(HWND(h as *mut _));
    }
    h != 0
}

struct Win {
    hwnd: HWND,
    dev: RenderDevice,
    _target: DesktopWindowTarget,
    content: SpriteVisual,
    surface: CompositionDrawingSurface,
    text: TextCache,
    view: View,
    hits: Vec<(RectF, Act)>,
    scale: f32,
}

/// Shows `sheet` until the window is closed. Runs on the calling thread.
pub fn show(sheet: Sheet) -> std::result::Result<(), String> {
    let _queue = crate::ui_thread().map_err(|e| e.to_string())?;
    let hwnd = create(sheet).map_err(|e| e.to_string())?;
    OPEN.store(hwnd.0 as isize, Ordering::Release);
    raise(hwnd);
    let mut msg = MSG::default();
    unsafe {
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
    OPEN.store(0, Ordering::Release);
    Ok(())
}

fn create(sheet: Sheet) -> Result<HWND> {
    unsafe {
        let instance = GetModuleHandleW(None)?;
        let icon = LoadIconW(Some(instance.into()), PCWSTR(1 as _)).unwrap_or_default();
        let wc = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(wndproc),
            hInstance: instance.into(),
            hCursor: LoadCursorW(None, IDC_ARROW)?,
            hIcon: icon,
            hIconSm: icon,
            lpszClassName: CLASS,
            ..Default::default()
        };
        RegisterClassExW(&wc);
        let hwnd = CreateWindowExW(
            WS_EX_NOREDIRECTIONBITMAP,
            CLASS,
            &HSTRING::from("PixelPerch"),
            STYLE,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            W as i32,
            H as i32,
            None,
            None,
            Some(instance.into()),
            None,
        )?;
        let dpi = GetDpiForWindow(hwnd);
        centre(hwnd, dpi);
        glass(hwnd);
        let win = Win::new(hwnd, View::new(sheet), dpi as f32 / 96.0)?;
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, Box::into_raw(Box::new(win)) as isize);
        // The process's first ShowWindow may follow how it was started
        // (minimised, hidden); the second is as asked.
        let _ = ShowWindow(hwnd, SW_SHOWNORMAL);
        let _ = ShowWindow(hwnd, SW_SHOWNORMAL);
        if let Some(w) = state(hwnd) {
            w.layout();
        }
        Ok(hwnd)
    }
}

fn centre(hwnd: HWND, dpi: u32) {
    unsafe {
        let k = dpi as f32 / 96.0;
        let mut r = RECT { left: 0, top: 0, right: (W * k) as i32, bottom: (H * k) as i32 };
        let _ = AdjustWindowRectExForDpi(&mut r, STYLE, false, WS_EX_NOREDIRECTIONBITMAP, dpi);
        let (w, h) = (r.right - r.left, r.bottom - r.top);
        let mut info = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
        let _ = GetMonitorInfoW(MonitorFromPoint(POINT::default(), MONITOR_DEFAULTTOPRIMARY), &mut info);
        let a = info.rcWork;
        let _ = SetWindowPos(hwnd, None, (a.left + a.right - w) / 2, (a.top + a.bottom - h) / 2, w, h, SWP_NOZORDER | SWP_NOACTIVATE);
    }
}

fn state(hwnd: HWND) -> Option<&'static mut Win> {
    let p = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *mut Win;
    // SAFETY: set from Box::into_raw in `create`, cleared in WM_NCDESTROY;
    // only this window's thread touches it, and never while a dialog runs.
    unsafe { p.as_mut() }
}

fn post(hwnd: HWND, msg: u32, wparam: usize) {
    unsafe {
        let _ = PostMessageW(Some(hwnd), msg, WPARAM(wparam), LPARAM(0));
    }
}

extern "system" fn wndproc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    let usual = || unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) };
    match msg {
        WM_NCDESTROY => {
            let p = unsafe { SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0) } as *mut Win;
            if !p.is_null() {
                drop(unsafe { Box::from_raw(p) });
            }
            usual()
        }
        WM_DESTROY => {
            unsafe { PostQuitMessage(0) };
            LRESULT(0)
        }
        WM_LEAVE => {
            let _ = unsafe { DestroyWindow(hwnd) };
            LRESULT(0)
        }
        WM_ACT => {
            if let Some(act) = ACTS.get(wparam.0) {
                perform(hwnd, *act);
            }
            LRESULT(0)
        }
        _ => state(hwnd).and_then(|w| w.handle(msg, wparam, lparam)).unwrap_or_else(usual),
    }
}

/// Every action, so one can travel in a message as its index.
const ACTS: [Act; 15] = [
    Act::Next,
    Act::Back,
    Act::Close,
    Act::TrySearch,
    Act::TryAgenda,
    Act::Tour,
    Act::Install,
    Act::Save,
    Act::Export,
    Act::Restore,
    Act::Toggle(0),
    Act::Toggle(1),
    Act::Toggle(2),
    Act::Field(0),
    Act::Field(1),
];

/// Runs `act` with nothing of the window borrowed: the file dialog pumps
/// messages to this window while it is open.
fn perform(hwnd: HWND, act: Act) {
    let leave = || post(hwnd, WM_LEAVE, 0);
    let Some(w) = state(hwnd) else { return };
    match act {
        Act::Next => {
            if let Sheet::Tour(step) = &mut w.view.sheet {
                *step = (*step + 1).min(STEPS - 1);
            }
        }
        Act::Back => {
            if let Sheet::Tour(step) = &mut w.view.sheet {
                *step = step.saturating_sub(1);
            }
        }
        Act::Close => {
            if matches!(w.view.sheet, Sheet::Tour(_) | Sheet::News) {
                super::seen();
            }
            return leave();
        }
        Act::TrySearch | Act::TryAgenda => {
            super::seen();
            super::send(if act == Act::TrySearch { AppEvent::TrySearch } else { AppEvent::OpenAgenda });
            return leave();
        }
        Act::Tour => {
            super::seen();
            w.view = View::new(Sheet::Tour(0));
        }
        Act::Install => {
            super::send(AppEvent::Run(crate::window::tray::TrayCommand::Update));
            return leave();
        }
        Act::Save => match crate::music::playlists::parse(&w.view.fields[0], &w.view.fields[1]).and_then(crate::music::playlists::add) {
            Ok(()) => {
                super::send(AppEvent::PlaylistsChanged);
                return leave();
            }
            Err(e) => w.view.error = Some(e),
        },
        Act::Export => {
            let Sheet::Export(include) = w.view.sheet else { return };
            let dir = crate::config::data_dir();
            let done = (|| -> std::result::Result<Option<PathBuf>, String> {
                let b = Backup::collect(&dir, include).map_err(|e| e.to_string())?;
                // The dialog runs its own messages: `w` is not used meanwhile.
                let Some(path) = backup::pick(true, Some(hwnd)).map_err(|e| e.message().to_string())? else { return Ok(None) };
                b.write(&path).map_err(|e| e.to_string())?;
                Ok(Some(path))
            })();
            let Some(w) = state(hwnd) else { return };
            match done {
                Ok(None) => {}
                Ok(Some(path)) => w.view = View::new(Sheet::Done { ok: true, title: tr("Backup saved").into(), text: path.display().to_string() }),
                Err(e) => w.view.error = Some(e),
            }
        }
        Act::Restore => {
            let Sheet::Restore { backup, .. } = &w.view.sheet else { return };
            match backup.stage(&crate::config::data_dir()) {
                Ok(()) => {
                    super::send(AppEvent::Run(crate::window::tray::TrayCommand::Restart));
                    return leave();
                }
                Err(e) => w.view.error = Some(e.to_string()),
            }
        }
        Act::Toggle(i) => {
            if let Sheet::Export(include) = &mut w.view.sheet {
                include[i] = !include[i];
            }
        }
        Act::Field(i) => {
            w.view.field = i;
            w.view.chosen = false;
        }
    }
    if let Some(w) = state(hwnd) {
        w.redraw();
    }
}

impl Win {
    fn new(hwnd: HWND, view: View, scale: f32) -> Result<Win> {
        let dev = RenderDevice::new()?;
        let c = &dev.compositor;
        let interop: ICompositorDesktopInterop = c.cast()?;
        let target = unsafe { interop.CreateDesktopWindowTarget(hwnd, false)? };
        let content = c.CreateSpriteVisual()?;
        target.SetRoot(&content)?;
        let surface = dev.create_surface(1.0, 1.0)?;
        Ok(Win { hwnd, _target: target, content, surface, dev, text: TextCache::default(), view, hits: Vec::new(), scale })
    }

    fn act(&self, act: Act) {
        if let Some(i) = ACTS.iter().position(|a| *a == act) {
            post(self.hwnd, WM_ACT, i);
        }
    }

    fn at(&self, lparam: LPARAM) -> Option<usize> {
        let x = (lparam.0 & 0xFFFF) as i16 as f32 / self.scale;
        let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32 / self.scale;
        self.hits.iter().rposition(|(r, _)| r.contains(x, y))
    }

    /// The main button: the last one drawn.
    fn primary(&self) -> Option<Act> {
        self.hits.iter().rev().map(|(_, a)| *a).find(|a| !matches!(a, Act::Field(_) | Act::Toggle(_)))
    }

    fn handle(&mut self, msg: u32, wparam: WPARAM, lparam: LPARAM) -> Option<LRESULT> {
        match msg {
            WM_SIZE => self.layout(),
            WM_DPICHANGED => {
                self.scale = (wparam.0 & 0xFFFF) as f32 / 96.0;
                let r = unsafe { &*(lparam.0 as *const RECT) };
                unsafe {
                    let _ = SetWindowPos(self.hwnd, None, r.left, r.top, r.right - r.left, r.bottom - r.top, SWP_NOZORDER | SWP_NOACTIVATE);
                }
                self.layout();
            }
            WM_MOUSEMOVE => {
                let over = self.at(lparam);
                if over != self.view.hover {
                    self.view.hover = over;
                    self.redraw();
                }
            }
            WM_SETCURSOR if self.view.hover.is_some() => unsafe {
                let _ = LoadCursorW(None, IDC_HAND).map(|c| SetCursor(Some(c)));
                return Some(LRESULT(1));
            },
            WM_LBUTTONDOWN => {
                self.view.focus = None;
                if let Some(i) = self.at(lparam) {
                    self.act(self.hits[i].1);
                }
                self.redraw();
            }
            WM_MOUSEWHEEL => {
                let delta = (wparam.0 >> 16) as u16 as i16 as f32;
                self.view.scroll = (self.view.scroll - delta / 120.0 * 48.0).max(0.0);
                self.redraw();
            }
            WM_KEYDOWN => return self.key(VIRTUAL_KEY(wparam.0 as u16)),
            WM_CHAR => return self.typed(wparam.0 as u32),
            WM_CLOSE => self.act(Act::Close),
            _ => return None,
        }
        Some(LRESULT(0))
    }

    fn key(&mut self, key: VIRTUAL_KEY) -> Option<LRESULT> {
        let n = self.hits.len();
        let tour = matches!(self.view.sheet, Sheet::Tour(_));
        match key {
            VK_TAB if n > 0 => {
                let back = unsafe { GetKeyState(VK_SHIFT.0 as i32) } < 0;
                // Typing in a field counts as being on it.
                let field = self.view.field;
                let now = self.view.focus.or_else(|| self.hits.iter().position(|(_, a)| *a == Act::Field(field)));
                let i = super::next_focus(now, n, back);
                self.view.focus = Some(i);
                if let Act::Field(f) = self.hits[i].1 {
                    self.view.field = f;
                }
                self.redraw();
            }
            VK_RETURN | VK_SPACE => {
                let focused = self.view.focus.and_then(|i| self.hits.get(i)).map(|h| h.1);
                // In a field, Space is typed and Enter saves.
                let typing = matches!(self.view.sheet, Sheet::Playlist) && !matches!(focused, Some(a) if !matches!(a, Act::Field(_)));
                if key == VK_SPACE && (typing || focused.is_none()) {
                    return None;
                }
                let act = match focused {
                    Some(a) if !matches!(a, Act::Field(_)) => Some(a),
                    _ => self.primary(),
                };
                if let Some(a) = act {
                    self.act(a);
                }
            }
            VK_ESCAPE => self.act(Act::Close),
            VK_RIGHT if tour => self.act(Act::Next),
            VK_LEFT if tour => self.act(Act::Back),
            VK_DOWN | VK_UP => {
                self.view.scroll = (self.view.scroll + if key == VK_DOWN { 40.0 } else { -40.0 }).max(0.0);
                self.redraw();
            }
            _ => return None,
        }
        Some(LRESULT(0))
    }

    /// What is typed into the playlist's fields.
    fn typed(&mut self, c: u32) -> Option<LRESULT> {
        if !matches!(self.view.sheet, Sheet::Playlist) || matches!(c, 9 | 13 | 27) {
            return Some(LRESULT(0));
        }
        let v = &mut self.view;
        let text = &mut v.fields[v.field];
        let chosen = std::mem::take(&mut v.chosen);
        match c {
            // Ctrl+A
            1 => v.chosen = !text.is_empty(),
            // Ctrl+V
            0x16 => {
                let pasted = crate::clipboard::watch::read_text(self.hwnd).unwrap_or_default();
                if chosen {
                    text.clear();
                }
                text.extend(pasted.chars().filter(|c| !c.is_control()));
            }
            8 if chosen => text.clear(),
            8 => {
                text.pop();
            }
            c => {
                let Some(c) = char::from_u32(c).filter(|c| !c.is_control()) else { return Some(LRESULT(0)) };
                if chosen {
                    text.clear();
                }
                text.push(c);
            }
        }
        if text.chars().count() > MOST_TYPED {
            *text = text.chars().take(MOST_TYPED).collect();
        }
        v.error = None;
        self.redraw();
        Some(LRESULT(0))
    }

    fn layout(&mut self) {
        let mut r = RECT::default();
        unsafe {
            let _ = GetClientRect(self.hwnd, &mut r);
        }
        if let Err(e) = self.resize(r.right.max(1) as f32, r.bottom.max(1) as f32) {
            log::debug(&format!("welcome resize failed: {e}"));
        }
        self.redraw();
    }

    fn resize(&mut self, w: f32, h: f32) -> Result<()> {
        self.surface = self.dev.create_surface(w, h)?;
        let brush = self.dev.compositor.CreateSurfaceBrushWithSurface(&self.surface)?;
        brush.SetStretch(CompositionStretch::None)?;
        brush.SetHorizontalAlignmentRatio(0.0)?;
        brush.SetVerticalAlignmentRatio(0.0)?;
        self.content.SetBrush(&brush)?;
        self.content.SetSize(Vector2 { x: w, y: h })
    }

    fn redraw(&mut self) {
        let mut hits = Vec::new();
        let blur = crate::render::transparency_enabled();
        let view = &mut self.view;
        let res = draw_on(&self.surface, &self.dev.dwrite, &self.text, &theme(), self.scale, |p| {
            if !blur {
                aurora(p, W, H);
            }
            draw(p, view, &mut hits);
        });
        if let Err(e) = res {
            log::debug(&format!("welcome draw failed: {e}"));
        }
        self.hits = hits;
    }
}

pub fn theme() -> Theme {
    let accent = Theme::default().accent;
    Theme { text: WHITE, subtext: faint(0x9E), accent: Rgba(accent.0, accent.1, accent.2, 0xFF), ..Theme::default() }
}

fn tint(c: Rgba, a: u8) -> Rgba {
    Rgba(c.0, c.1, c.2, a)
}

/// The whole window: a heading, the sheet, its buttons.
pub fn draw(p: &mut Painter, v: &mut View, hits: &mut Vec<(RectF, Act)>) {
    let (subtitle, buttons): (String, Vec<(&str, Act)>) = match &v.sheet {
        Sheet::Tour(step) => (
            format!("{} · {} / {STEPS}", tr("Welcome"), step + 1),
            match step {
                0 => vec![(tr("Skip"), Act::Close), (tr("Next"), Act::Next)],
                1 => vec![(tr("Back"), Act::Back), (tr("Next"), Act::Next)],
                _ => vec![(tr("Back"), Act::Back), (tr("Try it now"), Act::TrySearch), (tr("Done"), Act::Close)],
            },
        ),
        Sheet::News => (
            format!("{} {}", tr("What's new in version"), env!("CARGO_PKG_VERSION")),
            vec![(tr("Welcome tour"), Act::Tour), (tr("Try Agenda"), Act::TryAgenda), (tr("Done"), Act::Close)],
        ),
        Sheet::Update { version, .. } => (format!("{} {version}", tr("Update")), vec![(tr("Later"), Act::Close), (tr("Install and restart"), Act::Install)]),
        Sheet::Playlist => ("Spotify".into(), vec![(tr("Cancel"), Act::Close), (tr("Save"), Act::Save)]),
        Sheet::Export(_) => (tr("Backup").into(), vec![(tr("Cancel"), Act::Close), (tr("Choose where to save"), Act::Export)]),
        Sheet::Restore { .. } => (tr("Restore backup").into(), vec![(tr("Cancel"), Act::Close), (tr("Restore and restart"), Act::Restore)]),
        Sheet::Done { .. } => (String::new(), vec![(tr("Close"), Act::Close)]),
    };
    head(p, &subtitle);
    let body = RectF { x: PAD, y: TOP, w: W - 2.0 * PAD, h: H - TOP - 80.0 };
    match &mut v.sheet {
        Sheet::Tour(step) => tour(p, body, *step),
        Sheet::News => news(p, body),
        Sheet::Update { version, notes } => {
            let (version, notes) = (version.clone(), notes.clone());
            update(p, body, &version, &notes, &mut v.scroll);
        }
        Sheet::Playlist => playlist(p, body, &v.fields, v.field, hits),
        Sheet::Export(include) => export(p, body, *include, hits),
        Sheet::Restore { path, backup } => restore(p, body, path, backup),
        Sheet::Done { ok, title, text } => done(p, body, *ok, title, text),
    }
    if let Some(e) = &v.error {
        let st = TextStyle { size: 12.5, color: RED, ..TextStyle::default() };
        p.text(e, RectF { x: PAD, y: H - 92.0, w: W - 2.0 * PAD, h: 18.0 }, &st);
    }
    // Buttons from the right; the last given is the main one.
    let mut x = W - PAD;
    let count = buttons.len();
    let mut placed = Vec::new();
    for (i, (label, act)) in buttons.iter().enumerate().rev() {
        let main = i + 1 == count;
        let st = TextStyle { size: 13.5, weight: if main { 700 } else { 600 }, color: if main { INK } else { WHITE }, align: Align::Center, ..TextStyle::default() };
        let w = (p.text_width(label, &st).ceil() + 40.0).max(if main { 128.0 } else { 96.0 });
        // A first button that leads back stands on the left.
        let left = i == 0 && count > 1 && matches!(act, Act::Back | Act::Close);
        let b = RectF { x: if left { PAD } else { x - w }, y: H - 62.0, w, h: BUTTON_H };
        if !left {
            x -= w + 10.0;
        }
        placed.push((b, *act, label.to_string(), st, main));
    }
    for (b, act, label, st, main) in placed.into_iter().rev() {
        let n = hits.len();
        let lit = v.hover == Some(n) || v.focus == Some(n);
        let accent = p.theme.accent;
        let fill = if main { accent } else { faint(if lit { 0x2C } else { 0x1A }) };
        p.round_rect(b, BUTTON_H / 2.0, fill);
        if main && lit {
            p.round_rect(b, BUTTON_H / 2.0, faint(0x30));
        }
        p.text(&label, b, &st);
        hits.push((b, act));
    }
    if let Some((r, _)) = v.focus.and_then(|i| hits.get(i)) {
        let ring = RectF { x: r.x - 3.0, y: r.y - 3.0, w: r.w + 6.0, h: r.h + 6.0 };
        p.round_rect_stroke(ring, (ring.h / 2.0).min(14.0), 2.0, WHITE);
    }
}

fn head(p: &mut Painter, subtitle: &str) {
    let accent = p.theme.accent;
    // A tiny island as the logo.
    p.round_rect(RectF { x: PAD, y: 36.0, w: 46.0, h: 18.0 }, 9.0, Rgba(0, 0, 0, 0xFF));
    p.circle(PAD + 37.0, 45.0, 3.4, accent);
    p.text("PixelPerch", RectF { x: PAD + 60.0, y: 24.0, w: 300.0, h: 28.0 }, &TextStyle { size: 20.0, weight: 700, color: WHITE, ..TextStyle::default() });
    p.text(subtitle, RectF { x: PAD + 60.0, y: 51.0, w: 400.0, h: 18.0 }, &TextStyle { size: 12.0, color: faint(0x96), ..TextStyle::default() });
}

/// Wrapped text from `y` down; its height.
fn para(p: &mut Painter, text: &str, x: f32, y: f32, w: f32, st: &TextStyle) -> f32 {
    let Some(lines) = p.lines(text, w, st) else { return 0.0 };
    let mut m = Default::default();
    let h = unsafe { lines.GetMetrics(&mut m) }.map_or(st.size * 1.4, |_| m.height);
    p.draw_lines(&lines, x, y, st.color);
    h
}

fn keycap(p: &mut Painter, x: f32, y: f32, label: &str) -> f32 {
    let st = TextStyle { size: 12.0, weight: 700, color: WHITE, align: Align::Center, ..TextStyle::default() };
    let w = p.text_width(label, &st).ceil() + 22.0;
    let r = RectF { x, y, w, h: 28.0 };
    p.round_rect(r, 7.0, faint(0x1E));
    p.round_rect_stroke(r, 7.0, 1.0, faint(0x40));
    p.text(label, r, &st);
    w
}

/// A pointer, its tip at (x, y).
fn pointer(p: &mut Painter, x: f32, y: f32) {
    let pts = [(0.0, 0.0), (0.0, 17.0), (4.5, 13.0), (7.5, 20.0), (10.5, 18.8), (7.6, 12.0), (13.0, 12.0)];
    let at = |s: f32, (a, b): (f32, f32)| Vector2 { x: x + a * s - (s - 1.0) * 3.0, y: y + b * s - (s - 1.0) * 3.0 };
    p.fill_polygon(&pts.map(|q| at(1.25, q)), Rgba(0, 0, 0, 0xFF));
    p.fill_polygon(&pts.map(|q| at(1.0, q)), WHITE);
}

fn tour(p: &mut Painter, body: RectF, step: usize) {
    let accent = p.theme.accent;
    let art = RectF { h: 176.0, ..body };
    p.round_rect(art, 16.0, faint(0x0C));
    p.round_rect_stroke(art, 16.0, 1.0, faint(0x18));
    p.push_clip(art);
    p.glow(art.x + art.w / 2.0, art.y + 20.0, 160.0, tint(accent, 0x30));
    let cx = art.x + art.w / 2.0;
    let black = Rgba(0, 0, 0, 0xFF);
    match step {
        0 => {
            // The island, closed, and opened below it.
            let pill = RectF { x: cx - 64.0, y: art.y + 14.0, w: 128.0, h: 30.0 };
            p.round_rect(pill, 15.0, black);
            p.text("4:05", RectF { x: pill.x + 16.0, w: 60.0, ..pill }, &TextStyle { size: 13.0, weight: 700, color: WHITE, ..TextStyle::default() });
            p.circle(pill.x + pill.w - 20.0, pill.y + 15.0, 4.0, accent);
            let open = RectF { x: cx - 170.0, y: art.y + 56.0, w: 340.0, h: 104.0 };
            p.round_rect(open, 26.0, black);
            for (i, g) in ['\u{E8D6}', '\u{E721}', '\u{E787}', '\u{E70F}', '\u{E713}'].into_iter().enumerate() {
                let c = if i == 0 { WHITE } else { faint(0x70) };
                p.icon(g, RectF { x: open.x + 98.0 + i as f32 * 30.0, y: open.y + 8.0, w: 24.0, h: 24.0 }, 13.0, c);
            }
            let cover = RectF { x: open.x + 22.0, y: open.y + 40.0, w: 50.0, h: 50.0 };
            p.round_rect(cover, 10.0, accent);
            p.icon('\u{E8D6}', cover, 20.0, INK);
            p.round_rect(RectF { x: cover.x + 64.0, y: cover.y + 8.0, w: 140.0, h: 10.0 }, 5.0, faint(0xD0));
            p.round_rect(RectF { x: cover.x + 64.0, y: cover.y + 26.0, w: 96.0, h: 8.0 }, 4.0, tint(accent, 0xC0));
            p.circle(open.x + open.w - 44.0, open.y + 65.0, 15.0, accent);
            p.icon('\u{E769}', RectF { x: open.x + open.w - 59.0, y: open.y + 50.0, w: 30.0, h: 30.0 }, 13.0, INK);
            pointer(p, pill.x + pill.w + 6.0, pill.y + 18.0);
        }
        1 => {
            let bar = RectF { x: cx - 190.0, y: art.y + 46.0, w: 380.0, h: 56.0 };
            p.round_rect(bar, 28.0, black);
            let glyphs = ['\u{E8D6}', '\u{E721}', '\u{E787}', '\u{E70F}', '\u{E77F}', '\u{E9D9}', '\u{E713}'];
            for (i, g) in glyphs.into_iter().enumerate() {
                let r = RectF { x: bar.x + 30.0 + i as f32 * 48.0, y: bar.y + 10.0, w: 36.0, h: 36.0 };
                if i == 2 {
                    p.round_rect(r, 10.0, tint(accent, 0x38));
                    p.circle(r.x + r.w / 2.0, r.y + r.h + 4.0, 2.2, accent);
                }
                p.icon(g, r, 16.0, if i == 2 { accent } else { faint(0xB0) });
            }
            // One tab being dragged to its new place.
            let lifted = RectF { x: bar.x + 30.0 + 4.0 * 48.0 + 14.0, y: bar.y + 50.0, w: 40.0, h: 40.0 };
            p.round_rect(lifted, 12.0, Rgba(0x26, 0x26, 0x2C, 0xFF));
            p.round_rect_stroke(lifted, 12.0, 1.5, accent);
            p.icon('\u{E77F}', lifted, 16.0, WHITE);
            pointer(p, lifted.x + 26.0, lifted.y + 24.0);
            p.text(tr("Drag to reorder"), RectF { x: bar.x, y: art.y + art.h - 40.0, w: 200.0, h: 20.0 }, &TextStyle { size: 12.0, color: faint(0x90), ..TextStyle::default() });
        }
        _ => {
            let cap = TextStyle { size: 12.0, weight: 700, ..TextStyle::default() };
            let space = tr("Space");
            let total = p.text_width("Alt", &cap).ceil() + p.text_width(space, &cap).ceil() + 44.0 + 30.0;
            let mut x = cx - total / 2.0;
            x += keycap(p, x, art.y + 16.0, "Alt") + 8.0;
            p.text("+", RectF { x, y: art.y + 16.0, w: 14.0, h: 28.0 }, &TextStyle { size: 14.0, weight: 700, color: faint(0x90), align: Align::Center, ..TextStyle::default() });
            keycap(p, x + 22.0, art.y + 16.0, space);
            let search = RectF { x: cx - 200.0, y: art.y + 56.0, w: 400.0, h: 42.0 };
            p.round_rect(search, 21.0, black);
            p.icon('\u{E721}', RectF { x: search.x + 12.0, w: 28.0, ..search }, 14.0, faint(0x90));
            let typed = tr("timer 15 min");
            let st = TextStyle { size: 14.0, color: WHITE, ..TextStyle::default() };
            let tw = p.text_width(typed, &st).ceil();
            p.text(typed, RectF { x: search.x + 46.0, w: 300.0, ..search }, &st);
            p.round_rect(RectF { x: search.x + 48.0 + tw, y: search.y + 12.0, w: 1.6, h: 18.0 }, 0.8, accent);
            let row = RectF { x: search.x, y: search.y + 52.0, w: search.w, h: 40.0 };
            p.round_rect(row, 12.0, tint(accent, 0x2E));
            p.icon('\u{E916}', RectF { x: row.x + 12.0, w: 28.0, ..row }, 15.0, accent);
            p.text(tr("Start timer · 15 min"), RectF { x: row.x + 46.0, w: 260.0, ..row }, &TextStyle { size: 13.5, weight: 700, color: WHITE, ..TextStyle::default() });
            keycap(p, row.x + row.w - 70.0, row.y + 6.0, "Enter");
        }
    }
    p.pop_clip();
    // Where in the tour.
    let dots_y = art.y + art.h + 16.0;
    let mut x = body.x;
    for i in 0..STEPS {
        let w = if i == step { 22.0 } else { 7.0 };
        p.round_rect(RectF { x, y: dots_y, w, h: 7.0 }, 3.5, if i == step { accent } else { faint(0x40) });
        x += w + 6.0;
    }
    let (title, text) = [
        (
            tr("Your island, always at hand"),
            tr("Rest the pointer on the island at the top of the screen and it opens: your music, your agenda and your tools. Move away and it tucks itself in."),
        ),
        (tr("Make it yours"), tr("Choose the tabs you want in Settings → Tabs, and drag them in the island into the order you like.")),
        (
            tr("Ask for what you need"),
            tr("Press Alt + Space in any app and type “timer 15 min”, “screenshot” or “create note”. Enter does it. Tab moves through the island and Esc goes back."),
        ),
    ][step.min(STEPS - 1)];
    let y = dots_y + 22.0;
    p.text(title, RectF { x: body.x, y, w: body.w, h: 28.0 }, &TextStyle { size: 19.0, weight: 700, color: WHITE, ..TextStyle::default() });
    para(p, text, body.x, y + 32.0, body.w, &TextStyle { size: 13.5, color: faint(0xC8), ..TextStyle::default() });
}

fn news(p: &mut Painter, body: RectF) {
    let accent = p.theme.accent;
    let items = [
        ('\u{E721}', tr("Quick actions"), tr("Alt + Space: “timer 15 min”, “screenshot”, “create note”, “downloads”…")),
        ('\u{E787}', tr("A seven-day agenda"), tr("In Calendar, tap Agenda; every event opens in full")),
        ('\u{E8D6}', tr("Pinned playlists"), tr("Keep your Spotify playlists and open them with one click")),
        ('\u{E768}', tr("Spotify in one click"), tr("Open it even when it's closed; the album shows under the artist")),
        ('\u{E765}', tr("All by keyboard"), tr("Tab moves through the island with visible focus; Enter acts, Esc goes back")),
        ('\u{E74E}', tr("Backups"), tr("Export and restore your settings in Settings → Data & about")),
    ];
    let row_h = body.h / items.len() as f32;
    for (i, (glyph, title, text)) in items.into_iter().enumerate() {
        let y = body.y + i as f32 * row_h;
        p.circle(body.x + 18.0, y + row_h / 2.0, 18.0, tint(accent, 0x2A));
        p.icon(glyph, RectF { x: body.x, y: y + row_h / 2.0 - 18.0, w: 36.0, h: 36.0 }, 15.0, accent);
        let x = body.x + 52.0;
        p.text(title, RectF { x, y: y + row_h / 2.0 - 19.0, w: body.w - 52.0, h: 20.0 }, &TextStyle { size: 14.0, weight: 700, color: WHITE, ..TextStyle::default() });
        p.text(text, RectF { x, y: y + row_h / 2.0 + 1.0, w: body.w - 52.0, h: 18.0 }, &TextStyle { size: 12.0, color: faint(0xA8), ..TextStyle::default() });
    }
}

/// GitHub's notes as plain lines: no headings' hashes, bold or links' marks.
pub fn plain_notes(md: &str) -> String {
    md.lines()
        .map(|l| {
            let l = l.trim_end();
            let t = l.trim_start();
            let t = t.trim_start_matches('#').trim_start();
            let t = if let Some(rest) = t.strip_prefix("- ").or_else(|| t.strip_prefix("* ")) { format!("•  {rest}") } else { t.to_string() };
            t.replace("**", "").replace('`', "")
        })
        .collect::<Vec<_>>()
        .join("\n")
        .trim()
        .to_string()
}

fn update(p: &mut Painter, body: RectF, version: &str, notes: &str, scroll: &mut f32) {
    let title = format!("{} {version}", tr("Ready to install: PixelPerch"));
    p.text(&title, RectF { h: 26.0, ..body }, &TextStyle { size: 18.0, weight: 700, color: WHITE, ..TextStyle::default() });
    p.text(
        tr("This is what it brings. It installs only when you press the button."),
        RectF { y: body.y + 28.0, h: 18.0, ..body },
        &TextStyle { size: 12.5, color: faint(0x96), ..TextStyle::default() },
    );
    let card = RectF { y: body.y + 58.0, h: body.h - 58.0, ..body };
    widgets::card(p, card);
    let inner = RectF { x: card.x + 18.0, y: card.y + 14.0, w: card.w - 36.0, h: card.h - 28.0 };
    let st = TextStyle { size: 13.0, color: faint(0xD8), ..TextStyle::default() };
    let Some(lines) = p.lines(notes, inner.w, &st) else { return };
    let mut m = Default::default();
    let tall = unsafe { lines.GetMetrics(&mut m) }.map_or(0.0, |_| m.height);
    *scroll = scroll.min((tall - inner.h).max(0.0));
    p.push_clip(inner);
    p.draw_lines(&lines, inner.x, inner.y - *scroll, st.color);
    p.pop_clip();
    if tall > inner.h {
        // Where in the notes.
        let track = RectF { x: card.x + card.w - 8.0, y: inner.y, w: 3.0, h: inner.h };
        let thumb_h = (inner.h * inner.h / tall).max(24.0);
        let y = track.y + (track.h - thumb_h) * (*scroll / (tall - inner.h));
        p.round_rect(RectF { y, h: thumb_h, ..track }, 1.5, faint(0x60));
    }
}

fn playlist(p: &mut Painter, body: RectF, fields: &[String; 2], field: usize, hits: &mut Vec<(RectF, Act)>) {
    let accent = p.theme.accent;
    p.text(tr("Pin a playlist"), RectF { h: 26.0, ..body }, &TextStyle { size: 18.0, weight: 700, color: WHITE, ..TextStyle::default() });
    para(
        p,
        tr("In Spotify: ··· → Share → Copy link to playlist. Then paste it here."),
        body.x,
        body.y + 30.0,
        body.w,
        &TextStyle { size: 12.5, color: faint(0x9E), ..TextStyle::default() },
    );
    let labels = [(tr("Name"), tr("For example: Focus")), (tr("Playlist link"), "https://open.spotify.com/playlist/…")];
    for (i, (label, hint)) in labels.into_iter().enumerate() {
        let y = body.y + 78.0 + i as f32 * 78.0;
        p.text(label, RectF { x: body.x, y, w: body.w, h: 18.0 }, &TextStyle { size: 12.5, weight: 600, color: faint(0xD0), ..TextStyle::default() });
        let r = RectF { x: body.x, y: y + 24.0, w: body.w, h: 40.0 };
        let on = i == field;
        p.round_rect(r, 10.0, faint(if on { 0x14 } else { 0x0C }));
        p.round_rect_stroke(r, 10.0, if on { 2.0 } else { 1.0 }, if on { accent } else { faint(0x28) });
        let inner = RectF { x: r.x + 14.0, w: r.w - 28.0, ..r };
        let text = &fields[i];
        let st = TextStyle { size: 13.5, color: if text.is_empty() { faint(0x60) } else { WHITE }, ellipsis: false, ..TextStyle::default() };
        let shown = if text.is_empty() { hint } else { text.as_str() };
        let one = TextStyle { ellipsis: true, ..st };
        let tw = if text.is_empty() { 0.0 } else { p.text_width(shown, &one).ceil() };
        // Too long: its end shows, where the typing is.
        let over = (tw + 4.0 - inner.w).max(0.0);
        p.push_clip(inner);
        p.text(shown, RectF { x: inner.x - over, w: (tw + 4.0).max(inner.w), ..inner }, &one);
        p.pop_clip();
        if on {
            p.round_rect(RectF { x: inner.x + tw - over + 1.0, y: r.y + 11.0, w: 1.6, h: 18.0 }, 0.8, accent);
        }
        hits.push((r, Act::Field(i)));
    }
}

fn export(p: &mut Painter, body: RectF, include: [bool; 3], hits: &mut Vec<(RectF, Act)>) {
    p.text(tr("Keep your PixelPerch in a file"), RectF { h: 26.0, ..body }, &TextStyle { size: 18.0, weight: 700, color: WHITE, ..TextStyle::default() });
    para(
        p,
        tr("Your settings, tabs, shortcuts and playlists always go. Choose whether to add what's personal too:"),
        body.x,
        body.y + 30.0,
        body.w,
        &TextStyle { size: 12.5, color: faint(0x9E), ..TextStyle::default() },
    );
    let rows = [(tr("Notes"), tr("What you wrote in the Notes tab")), (tr("Tasks"), tr("Your to-do list")), (tr("Reminders"), tr("The ones you made in Calendar"))];
    for (i, (label, text)) in rows.into_iter().enumerate() {
        let r = RectF { x: body.x, y: body.y + 78.0 + i as f32 * 62.0, w: body.w, h: 54.0 };
        widgets::card(p, r);
        p.text(label, RectF { x: r.x + 18.0, y: r.y + 8.0, w: r.w - 100.0, h: 20.0 }, &TextStyle { size: 13.5, weight: 600, color: WHITE, ..TextStyle::default() });
        p.text(text, RectF { x: r.x + 18.0, y: r.y + 28.0, w: r.w - 100.0, h: 18.0 }, &TextStyle { size: 11.5, color: faint(0x96), ..TextStyle::default() });
        switch(p, r.x + r.w - 18.0, r.y + r.h / 2.0, include[i]);
        hits.push((r, Act::Toggle(i)));
    }
}

fn restore(p: &mut Painter, body: RectF, path: &std::path::Path, backup: &Backup) {
    p.text(tr("Restore this backup?"), RectF { h: 26.0, ..body }, &TextStyle { size: 18.0, weight: 700, color: WHITE, ..TextStyle::default() });
    let name = path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
    p.text(&name, RectF { y: body.y + 28.0, h: 18.0, ..body }, &TextStyle { size: 12.5, color: faint(0x96), ..TextStyle::default() });
    let card = RectF { y: body.y + 58.0, h: 150.0, ..body };
    widgets::card(p, card);
    let accent = p.theme.accent;
    for (i, line) in backup.summary().lines().take(5).enumerate() {
        let y = card.y + 14.0 + i as f32 * 26.0;
        p.icon('\u{E73E}', RectF { x: card.x + 14.0, y, w: 22.0, h: 22.0 }, 12.0, accent);
        p.text(line, RectF { x: card.x + 42.0, y, w: card.w - 60.0, h: 22.0 }, &TextStyle { size: 13.0, color: WHITE, ..TextStyle::default() });
    }
    para(
        p,
        tr("This replaces what you have now in those parts. PixelPerch restarts to use it."),
        body.x,
        card.y + card.h + 14.0,
        body.w,
        &TextStyle { size: 12.5, color: faint(0xB0), ..TextStyle::default() },
    );
}

fn done(p: &mut Painter, body: RectF, ok: bool, title: &str, text: &str) {
    let c = if ok { p.theme.accent } else { RED };
    let cx = body.x + body.w / 2.0;
    p.circle(cx, body.y + 52.0, 34.0, tint(c, 0x2A));
    p.icon(if ok { '\u{E73E}' } else { '\u{E783}' }, RectF { x: cx - 34.0, y: body.y + 18.0, w: 68.0, h: 68.0 }, 28.0, c);
    p.text(title, RectF { y: body.y + 104.0, h: 28.0, ..body }, &TextStyle { size: 19.0, weight: 700, color: WHITE, align: Align::Center, ..TextStyle::default() });
    let st = TextStyle { size: 13.0, color: faint(0xB8), align: Align::Center, ellipsis: false, ..TextStyle::default() };
    p.text(text, RectF { y: body.y + 138.0, h: 60.0, ..body }, &st);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Draws a sheet as the window shows it; its actions in order.
    fn drawn(name: &str, v: &mut View) -> Vec<Act> {
        let mut hits = Vec::new();
        crate::ui::painter::shot::take(name, W as u32, H as u32, |p| {
            aurora(p, W, H);
            draw(p, v, &mut hits);
        });
        assert!(hits.iter().all(|(r, _)| r.x >= 0.0 && r.x + r.w <= W && r.y + r.h <= H), "{name}: inside the window");
        hits.into_iter().map(|(_, a)| a).collect()
    }

    #[test]
    fn each_sheet_offers_its_way_on_and_its_main_button_last() {
        assert_eq!(drawn("welcome-1", &mut View::new(Sheet::Tour(0))), [Act::Close, Act::Next]);
        assert_eq!(drawn("welcome-2", &mut View::new(Sheet::Tour(1))), [Act::Back, Act::Next]);
        assert_eq!(drawn("welcome-3", &mut View::new(Sheet::Tour(2))), [Act::Back, Act::TrySearch, Act::Close]);
        assert_eq!(drawn("news", &mut View::new(Sheet::News)), [Act::Tour, Act::TryAgenda, Act::Close]);
        let notes = plain_notes("## Fixes\n- **Faster** dock\n* Calendar `agenda`\n\nThanks!");
        assert_eq!(notes, "Fixes\n•  Faster dock\n•  Calendar agenda\n\nThanks!");
        let mut v = View::new(Sheet::Update { version: "1.3.1".into(), notes: format!("{notes}\n\n").repeat(12) });
        v.scroll = 1e9;
        assert_eq!(drawn("update", &mut v), [Act::Close, Act::Install]);
        assert!(v.scroll > 0.0 && v.scroll < 1e9, "the notes scroll no further than their end");
        let mut v = View::new(Sheet::Playlist);
        v.fields = ["Para trabajar".into(), "https://open.spotify.com/intl-es/playlist/37i9dQZF1DX8Uebhn9wzrS?si=0123456789abcdef".into()];
        v.field = 1;
        v.error = Some("Escribe un nombre y pega un enlace de playlist de Spotify válido.".into());
        assert_eq!(drawn("playlist", &mut v), [Act::Field(0), Act::Field(1), Act::Close, Act::Save]);
        assert_eq!(drawn("export", &mut View::new(Sheet::Export([true, false, true]))), [Act::Toggle(0), Act::Toggle(1), Act::Toggle(2), Act::Close, Act::Export]);
        let done = Sheet::Done { ok: true, title: "Copia guardada".into(), text: r"C:\Users\You\Documents\PixelPerch.pixelperch".into() };
        assert_eq!(drawn("done", &mut View::new(done)), [Act::Close]);
    }

    #[test]
    fn every_action_can_travel_in_a_message() {
        for a in [Act::Next, Act::Back, Act::Close, Act::TrySearch, Act::TryAgenda, Act::Tour, Act::Install, Act::Save, Act::Export, Act::Restore, Act::Toggle(2), Act::Field(1)] {
            assert!(ACTS.contains(&a), "{a:?}");
        }
    }

    /// Run alone with NP_SHOTS set: it switches the language while it draws.
    #[test]
    #[ignore = "pictures to look at"]
    fn picture_new_welcome_es() {
        crate::i18n::set(crate::i18n::Lang::Es);
        each_sheet_offers_its_way_on_and_its_main_button_last();
        crate::i18n::set(crate::i18n::Lang::En);
    }
}
