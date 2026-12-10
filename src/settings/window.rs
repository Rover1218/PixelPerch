//! The Settings window: a normal app window with Windows 11 acrylic glass,
//! a sidebar of pages and switch / choice / slider rows. Every change is
//! written straight into config.toml, which the island already watches, so
//! it applies live.

use std::cell::Cell;

use windows::Foundation::Numerics::Vector2;
use windows::UI::Composition::Desktop::DesktopWindowTarget;
use windows::UI::Composition::{CompositionDrawingSurface, CompositionStretch, SpriteVisual};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::{
    DWMSBT_TRANSIENTWINDOW, DWMWA_SYSTEMBACKDROP_TYPE, DWMWA_USE_IMMERSIVE_DARK_MODE, DwmExtendFrameIntoClientArea,
    DwmSetWindowAttribute,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::WinRT::Composition::ICompositorDesktopInterop;
use windows::Win32::UI::Controls::MARGINS;
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::Input::KeyboardAndMouse::{ReleaseCapture, SetCapture};
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::{
    CS_HREDRAW, CS_VREDRAW, KillTimer, SetTimer, WM_TIMER, HWND_NOTOPMOST, HWND_TOPMOST, SWP_NOMOVE, SWP_NOSIZE, CW_USEDEFAULT, CreateWindowExW, DefWindowProcW, DestroyWindow, GWLP_USERDATA, GetClientRect,
    GetSystemMetrics, GetWindowLongPtrW, HICON, IDC_ARROW, IMAGE_ICON, IsIconic, LR_DEFAULTCOLOR, LoadCursorW, LoadIconW, LoadImageW, MINMAXINFO,
    SM_CXSMICON, SM_CYSMICON, RegisterClassExW, SW_RESTORE, SW_SHOWNORMAL,
    SWP_NOACTIVATE, SWP_NOZORDER, SetForegroundWindow, SetWindowLongPtrW, SetWindowPos, ShowWindow, WM_ACTIVATE,
    WM_CLOSE, WM_DPICHANGED, WM_GETMINMAXINFO, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_NCDESTROY,
    WM_SIZE, WNDCLASSEXW, WS_EX_NOREDIRECTIONBITMAP, WS_OVERLAPPEDWINDOW,
};
use windows::core::{BOOL, HSTRING, Interface, PCWSTR, Result, w};

use super::calendars::{self, CalHit, PROVIDERS};
use super::edit::{toml_array, toml_string};
use crate::calendar::feeds::{self, Check};
use super::model::{Control, Page, Row, pages, slider_toml, slider_value, toggle_panel};
use crate::config::{self, Config, Rgba, Theme};
use crate::layout::RectF;
use crate::log;
use crate::render::device::RenderDevice;
use crate::update::Status;
use crate::ui::painter::{Align, Painter, TextCache, TextStyle, draw_on};

const CLASS: PCWSTR = w!("LumoSettings");
const START_W: f32 = 940.0;
const START_H: f32 = 660.0;
const MIN_W: f32 = 780.0;
const MIN_H: f32 = 520.0;
const SIDEBAR_W: f32 = 232.0;
const PAD: f32 = 28.0;
const TOP: f32 = 78.0;
const ROW_GAP: f32 = 8.0;
const WHEEL_STEP: f32 = 60.0;
const WHITE: Rgba = Rgba(0xFF, 0xFF, 0xFF, 0xFF);

fn faint(a: u8) -> Rgba {
    Rgba(0xFF, 0xFF, 0xFF, a)
}

thread_local! {
    /// The open window, so the tray brings it forward instead of opening a second.
    static OPEN: Cell<isize> = const { Cell::new(0) };
}

#[derive(Clone, Debug)]
enum Hit {
    Nav(usize),
    Toggle(&'static str, &'static str, bool),
    Choice(&'static str, &'static str, &'static str),
    Slider(usize, RectF),
    Panel(&'static str, bool),
    Theme(String),
    Unmute(String),
    OpenData,
    OpenConfig,
    Project,
    CheckUpdate,
    InstallUpdate,
    Cal(CalHit),
}

/// Looks again while a calendar link is being checked.
const TIMER_CHECK: usize = 1;
const CHECK_MS: u32 = 250;

struct Win {
    hwnd: HWND,
    dev: RenderDevice,
    _target: DesktopWindowTarget,
    content: SpriteVisual,
    surface: CompositionDrawingSurface,
    text: TextCache,
    pages: Vec<Page>,
    page: usize,
    cfg: Config,
    hits: Vec<(RectF, Hit)>,
    scroll: f32,
    /// Slider being dragged: (row index, track, value shown).
    drag: Option<(usize, RectF, f32)>,
    /// Whose steps "Your calendars" shows.
    provider: usize,
    scale: f32,
    size: (f32, f32),
}

/// Opens the Settings window, or brings it forward if it is already open.
pub fn open(dev: &RenderDevice) {
    let open = OPEN.with(|o| o.get());
    if open != 0 {
        let h = HWND(open as *mut _);
        unsafe {
            if IsIconic(h).as_bool() {
                let _ = ShowWindow(h, SW_RESTORE);
            }
            raise(h);
        }
        return;
    }
    if let Err(e) = create(dev) {
        log::debug(&format!("settings window failed: {e}"));
    }
}

/// Something it shows has changed elsewhere.
pub fn refresh() {
    if let Some(w) = state(HWND(OPEN.get() as *mut _)) {
        w.redraw();
    }
}

/// The settings themselves mean something else now.
pub fn reread() {
    if let Some(w) = state(HWND(OPEN.get() as *mut _)) {
        w.cfg = read_config();
        w.redraw();
    }
}

fn create(dev: &RenderDevice) -> Result<()> {
    unsafe {
        let instance = GetModuleHandleW(None)?;
        let wc = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(wndproc),
            hInstance: instance.into(),
            hCursor: LoadCursorW(None, IDC_ARROW)?,
            // The app icon (resource 1) on the title bar and taskbar button.
            hIcon: LoadIconW(Some(instance.into()), PCWSTR(1 as _)).unwrap_or_default(),
            hIconSm: LoadImageW(Some(instance.into()), PCWSTR(1 as _), IMAGE_ICON, GetSystemMetrics(SM_CXSMICON), GetSystemMetrics(SM_CYSMICON), LR_DEFAULTCOLOR)
                .map(|h| HICON(h.0))
                .unwrap_or_default(),
            lpszClassName: CLASS,
            ..Default::default()
        };
        RegisterClassExW(&wc);
        let hwnd = CreateWindowExW(
            WS_EX_NOREDIRECTIONBITMAP,
            CLASS,
            w!("Lumo Settings"),
            WS_OVERLAPPEDWINDOW,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            START_W as i32,
            START_H as i32,
            None,
            None,
            Some(instance.into()),
            None,
        )?;
        let scale = GetDpiForWindow(hwnd) as f32 / 96.0;
        let _ = SetWindowPos(hwnd, None, 0, 0, (START_W * scale) as i32, (START_H * scale) as i32, SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOMOVE);
        glass(hwnd);
        let win = Win::new(hwnd, dev.clone(), scale)?;
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, Box::into_raw(Box::new(win)) as isize);
        OPEN.with(|o| o.set(hwnd.0 as isize));
        let _ = ShowWindow(hwnd, SW_SHOWNORMAL);
        raise(hwnd);
        if let Some(w) = state(hwnd) {
            w.layout();
        }
    }
    Ok(())
}

/// Brings the window to the front. Windows may refuse focus to a process
/// the user isn't using, so it is also lifted in the z-order directly.
pub fn raise(h: HWND) {
    unsafe {
        let _ = SetWindowPos(h, Some(HWND_TOPMOST), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE);
        let _ = SetWindowPos(h, Some(HWND_NOTOPMOST), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE);
        let _ = SetForegroundWindow(h);
    }
}

/// Dark title bar and acrylic glass behind the whole window.
pub fn glass(hwnd: HWND) {
    unsafe {
        let dark = BOOL(1);
        let _ = DwmSetWindowAttribute(hwnd, DWMWA_USE_IMMERSIVE_DARK_MODE, (&dark as *const BOOL).cast(), size_of::<BOOL>() as u32);
        let kind = DWMSBT_TRANSIENTWINDOW;
        let _ = DwmSetWindowAttribute(hwnd, DWMWA_SYSTEMBACKDROP_TYPE, &kind as *const _ as *const std::ffi::c_void, size_of_val(&kind) as u32);
        let m = MARGINS { cxLeftWidth: -1, cxRightWidth: -1, cyTopHeight: -1, cyBottomHeight: -1 };
        let _ = DwmExtendFrameIntoClientArea(hwnd, &m);
    }
}

fn state(hwnd: HWND) -> Option<&'static mut Win> {
    let p = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *mut Win;
    // SAFETY: set from Box::into_raw in `create`, cleared in WM_NCDESTROY; only
    // this window's procedure (one UI thread) touches it.
    unsafe { p.as_mut() }
}

extern "system" fn wndproc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if msg == WM_NCDESTROY {
        let p = unsafe { SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0) } as *mut Win;
        if !p.is_null() {
            drop(unsafe { Box::from_raw(p) });
        }
        OPEN.with(|o| o.set(0));
        return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) };
    }
    if msg == WM_GETMINMAXINFO {
        let scale = unsafe { GetDpiForWindow(hwnd) } as f32 / 96.0;
        let info = unsafe { &mut *(lparam.0 as *mut MINMAXINFO) };
        info.ptMinTrackSize.x = (MIN_W * scale) as i32;
        info.ptMinTrackSize.y = (MIN_H * scale) as i32;
        return LRESULT(0);
    }
    match state(hwnd) {
        Some(w) => w.handle(msg, wparam, lparam).unwrap_or_else(|| unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }),
        None => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

impl Win {
    fn new(hwnd: HWND, dev: RenderDevice, scale: f32) -> Result<Win> {
        let c = &dev.compositor;
        let interop: ICompositorDesktopInterop = c.cast()?;
        let target = unsafe { interop.CreateDesktopWindowTarget(hwnd, false)? };
        let root = c.CreateContainerVisual()?;
        root.SetRelativeSizeAdjustment(Vector2 { x: 1.0, y: 1.0 })?;
        target.SetRoot(&root)?;
        let content = c.CreateSpriteVisual()?;
        root.Children()?.InsertAtTop(&content)?;
        let surface = dev.create_surface(1.0, 1.0)?;
        Ok(Win {
            hwnd,
            dev,
            _target: target,
            content,
            surface,
            text: TextCache::default(),
            pages: pages(),
            page: 0,
            cfg: read_config(),
            hits: Vec::new(),
            scroll: 0.0,
            drag: None,
            provider: 0,
            scale,
            size: (0.0, 0.0),
        })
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
            WM_ACTIVATE => {
                // Pick up edits made in the file or the island meanwhile.
                self.cfg = read_config();
                self.redraw();
                return None;
            }
            WM_LBUTTONDOWN => self.on_down(self.dip(lparam)),
            WM_MOUSEMOVE if self.drag.is_some() => self.on_drag(self.dip(lparam).0),
            WM_LBUTTONUP if self.drag.is_some() => self.on_drag_end(),
            WM_MOUSEWHEEL => {
                let delta = ((wparam.0 >> 16) & 0xFFFF) as i16 as f32;
                self.scroll -= delta / 120.0 * WHEEL_STEP;
                self.redraw();
            }
            WM_TIMER if wparam.0 == TIMER_CHECK => {
                if feeds::check() != Check::Checking {
                    unsafe {
                        let _ = KillTimer(Some(self.hwnd), TIMER_CHECK);
                    }
                }
                self.redraw();
            }
            WM_CLOSE => unsafe {
                let _ = DestroyWindow(self.hwnd);
            },
            _ => return None,
        }
        Some(LRESULT(0))
    }

    fn dip(&self, lparam: LPARAM) -> (f32, f32) {
        let x = (lparam.0 & 0xFFFF) as i16 as f32;
        let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
        (x / self.scale, y / self.scale)
    }

    /// Matches the drawing surface to the client area and redraws.
    fn layout(&mut self) {
        let mut r = RECT::default();
        unsafe {
            let _ = GetClientRect(self.hwnd, &mut r);
        }
        let (pw, ph) = ((r.right - r.left).max(1) as f32, (r.bottom - r.top).max(1) as f32);
        if (pw, ph) != (self.size.0 * self.scale, self.size.1 * self.scale) || self.size.0 == 0.0 {
            if let Err(e) = self.resize(pw, ph) {
                log::debug(&format!("settings resize failed: {e}"));
                return;
            }
            self.size = (pw / self.scale, ph / self.scale);
        }
        self.redraw();
    }

    fn resize(&mut self, pw: f32, ph: f32) -> Result<()> {
        self.surface = self.dev.create_surface(pw, ph)?;
        let brush = self.dev.compositor.CreateSurfaceBrushWithSurface(&self.surface)?;
        brush.SetStretch(CompositionStretch::None)?;
        brush.SetHorizontalAlignmentRatio(0.0)?;
        brush.SetVerticalAlignmentRatio(0.0)?;
        self.content.SetBrush(&brush)?;
        self.content.SetSize(Vector2 { x: pw, y: ph })
    }

    fn redraw(&mut self) {
        let accent = self.cfg.active_theme().accent;
        let theme = Theme { text: WHITE, subtext: faint(0x9E), accent: Rgba(accent.0, accent.1, accent.2, 0xFF), ..Theme::default() };
        let (w, h) = self.size;
        let mut hits = Vec::new();
        let surface = self.surface.clone();
        let dwrite = self.dev.dwrite.clone();
        self.clamp_scroll();
        let blur = crate::render::transparency_enabled();
        let res = draw_on(&surface, &dwrite, &self.text, &theme, self.scale, |p| {
            if !blur {
                aurora(p, w, h);
            }
            self.draw_sidebar(p, h, &mut hits);
            self.draw_page(p, RectF { x: SIDEBAR_W, y: 0.0, w: w - SIDEBAR_W, h }, &mut hits);
        });
        if let Err(e) = res {
            log::debug(&format!("settings draw failed: {e}"));
        }
        self.hits = hits;
    }

    fn draw_sidebar(&self, p: &mut Painter, h: f32, hits: &mut Vec<(RectF, Hit)>) {
        let accent = p.theme.accent;
        p.round_rect(RectF { x: 0.0, y: 0.0, w: SIDEBAR_W, h }, 0.0, faint(0x07));
        // A tiny island as the logo, in the Lumo gradient (blue to purple to pink).
        p.gradient_round_rect(
            RectF { x: 22.0, y: 30.0, w: 34.0, h: 13.0 },
            6.5,
            &[
                (0.0, Rgba(0x2F, 0x70, 0xFD, 0xFF)),
                (0.28, Rgba(0x55, 0x31, 0xF1, 0xFF)),
                (0.5, Rgba(0x91, 0x13, 0xF6, 0xFF)),
                (0.72, Rgba(0xC2, 0x2A, 0xE9, 0xFF)),
                (1.0, Rgba(0xFF, 0x61, 0xBD, 0xFF)),
            ],
        );
        p.circle(49.0, 36.5, 2.6, accent);
        let title = TextStyle { size: 17.0, weight: 700, color: WHITE, ..TextStyle::default() };
        p.text("Lumo", RectF { x: 66.0, y: 24.0, w: 150.0, h: 24.0 }, &title);
        let sub = TextStyle { size: 11.5, color: faint(0x88), ..TextStyle::default() };
        p.text("Settings", RectF { x: 66.0, y: 45.0, w: 150.0, h: 16.0 }, &sub);
        for (i, page) in self.pages.iter().enumerate() {
            let r = RectF { x: 12.0, y: 84.0 + i as f32 * 40.0, w: SIDEBAR_W - 24.0, h: 36.0 };
            let on = i == self.page;
            if on {
                p.round_rect(r, 9.0, faint(0x16));
                p.round_rect(RectF { x: r.x, y: r.y + 10.0, w: 3.0, h: 16.0 }, 1.5, accent);
            }
            p.icon(page.glyph, RectF { x: r.x + 10.0, w: 24.0, ..r }, 14.0, if on { WHITE } else { faint(0xB0) });
            let st = TextStyle { size: 13.0, weight: if on { 600 } else { 400 }, color: if on { WHITE } else { faint(0xC8) }, ..TextStyle::default() };
            p.text(page.title, RectF { x: r.x + 42.0, w: r.w - 48.0, ..r }, &st);
            hits.push((r, Hit::Nav(i)));
        }
    }

    fn row_height(&self, r: &Row) -> f32 {
        row_height(r, self.size.0 - SIDEBAR_W - 2.0 * PAD, self.cfg.themes.len())
    }

    /// Keeps the page's scroll within its content.
    fn clamp_scroll(&mut self) {
        let page = &self.pages[self.page];
        let preview = if page.title == "Appearance" { 130.0 } else { 0.0 };
        let total: f32 = page.rows.iter().map(|r| self.row_height(r) + ROW_GAP).sum::<f32>() + preview;
        let view_h = self.size.1 - TOP;
        self.scroll = self.scroll.clamp(0.0, (total - view_h + 20.0).max(0.0));
    }

    fn draw_page(&self, p: &mut Painter, area: RectF, hits: &mut Vec<(RectF, Hit)>) {
        let page = &self.pages[self.page];
        let title = TextStyle { size: 26.0, weight: 700, color: WHITE, ..TextStyle::default() };
        p.text(page.title, RectF { x: area.x + PAD, y: 22.0, w: area.w - 2.0 * PAD, h: 36.0 }, &title);
        let view = RectF { x: area.x, y: TOP, w: area.w, h: area.h - TOP };
        let x = area.x + PAD;
        let w = area.w - 2.0 * PAD;
        let preview = page.title == "Appearance";
        p.push_clip(view);
        let mut y = TOP - self.scroll;
        if preview {
            self.draw_preview(p, RectF { x, y, w, h: 122.0 });
            y += 130.0;
        }
        for (i, row) in page.rows.iter().enumerate() {
            let r = RectF { x, y, w, h: self.row_height(row) };
            if r.y + r.h > view.y && r.y < view.y + view.h {
                self.draw_row(p, r, i, row, hits);
            }
            y += r.h + ROW_GAP;
        }
        p.pop_clip();
        hits.retain(|(r, h)| matches!(h, Hit::Nav(_)) || (r.y + r.h > view.y && r.y < view.y + view.h));
    }

    /// The island as it will look: closed and open, in the current theme.
    fn draw_preview(&self, p: &mut Painter, r: RectF) {
        p.round_rect(r, 14.0, faint(0x0A));
        let theme = self.cfg.active_theme();
        let isl = &self.cfg.island;
        let fill = Rgba(theme.tint.0, theme.tint.1, theme.tint.2, theme.tint.3.max(0xC0));
        let cw = isl.collapsed_w.min(r.w / 2.0 - 40.0);
        let closed = RectF { x: r.x + r.w * 0.25 - cw / 2.0, y: r.y + r.h / 2.0 - isl.collapsed_h / 2.0, w: cw, h: isl.collapsed_h };
        p.round_rect(closed, isl.radius_collapsed.min(closed.h / 2.0), fill);
        p.circle(closed.x + closed.w - 18.0, closed.y + closed.h / 2.0, 3.5, theme.accent);
        let k = (r.h - 24.0) / isl.expanded_h;
        let open = RectF { w: isl.expanded_w * k, h: isl.expanded_h * k, x: r.x + r.w * 0.72 - isl.expanded_w * k / 2.0, y: r.y + 12.0 };
        p.round_rect(open, isl.radius_expanded * k, fill);
        let st = TextStyle { size: 11.0, align: Align::Center, ..TextStyle::default() };
        p.text("Music · Tasks · Clipboard", RectF { y: open.y + 8.0, h: 16.0, ..open }, &TextStyle { color: theme.text, ..st });
        p.progress(RectF { x: open.x + 16.0, y: open.y + open.h - 22.0, w: open.w - 32.0, h: 4.0 }, 0.4, theme.accent);
    }

    fn draw_row(&self, p: &mut Painter, r: RectF, i: usize, row: &Row, hits: &mut Vec<(RectF, Hit)>) {
        p.round_rect(r, 12.0, faint(0x0C));
        let label = TextStyle { size: 13.5, weight: 600, color: WHITE, ..TextStyle::default() };
        let has_desc = !row.desc.is_empty();
        let ly = if has_desc { r.y + 12.0 } else { r.y + (TOP_ROW_H - 20.0) / 2.0 };
        p.text(row.label, RectF { x: r.x + 18.0, y: ly, w: r.w * 0.55, h: 20.0 }, &label);
        if has_desc {
            let d = TextStyle { size: 11.5, color: faint(0x96), ..TextStyle::default() };
            p.text(row.desc, RectF { x: r.x + 18.0, y: r.y + 33.0, w: r.w * 0.55, h: 18.0 }, &d);
        }
        let cy = r.y + if has_desc { 32.0 } else { TOP_ROW_H / 2.0 };
        let right = r.x + r.w - 18.0;
        match &row.control {
            Control::Toggle { table, key, get } => {
                let on = get(&self.cfg);
                let t = switch(p, right, cy, on);
                hits.push((t, Hit::Toggle(table, key, !on)));
            }
            Control::Panel(name) => {
                let on = self.cfg.panels.iter().any(|p| p == name);
                let t = switch(p, right, cy, on);
                hits.push((t, Hit::Panel(name, !on)));
            }
            Control::Choice { table, key, options, get } => {
                let cur = get(&self.cfg);
                let mut x = right - options.iter().map(|(_, l)| seg_w(l)).sum::<f32>() - 6.0;
                let bg = RectF { x: x - 3.0, y: cy - 16.0, w: right - x + 3.0, h: 32.0 };
                p.round_rect(bg, 16.0, faint(0x10));
                for (v, l) in options.iter() {
                    let s = RectF { x, y: cy - 13.0, w: seg_w(l), h: 26.0 };
                    let on = *v == cur;
                    if on {
                        p.round_rect(s, 13.0, faint(0x2A));
                    }
                    let st = TextStyle { size: 12.0, weight: if on { 600 } else { 400 }, color: if on { WHITE } else { faint(0xA8) }, align: Align::Center, ..TextStyle::default() };
                    p.text(l, s, &st);
                    hits.push((s, Hit::Choice(table, key, v)));
                    x += s.w;
                }
            }
            Control::Slider { min, max, step, unit, get, .. } => {
                let v = match self.drag {
                    Some((di, _, dv)) if di == i => dv,
                    _ => get(&self.cfg),
                };
                let track = RectF { x: right - 230.0, y: cy - 10.0, w: 230.0, h: 20.0 };
                p.slider(track, (v - min) / (max - min), p.theme.accent);
                let st = TextStyle { size: 12.0, color: faint(0xC8), align: Align::Right, mono: true, ..TextStyle::default() };
                p.text(&format!("{}{unit}", slider_toml(v, *step)), RectF { x: track.x - 92.0, y: cy - 9.0, w: 80.0, h: 18.0 }, &st);
                hits.push((RectF { x: track.x - 8.0, w: track.w + 16.0, ..track }, Hit::Slider(i, track)));
            }
            Control::Themes => self.draw_themes(p, r, hits),
            Control::Muted => self.draw_muted(p, r, hits),
            Control::DataFolder => draw_data(p, r, hits),
            Control::Updates => draw_updates(p, r, &crate::update::status(), hits),
            Control::Calendars => {
                let mut cal = Vec::new();
                calendars::draw(p, r, self.provider, &mut cal, &mut button);
                hits.extend(cal.into_iter().map(|(r, h)| (r, Hit::Cal(h))));
            }
        }
    }

    fn draw_themes(&self, p: &mut Painter, r: RectF, hits: &mut Vec<(RectF, Hit)>) {
        let in_row = themes_in_row(r.w);
        for (i, name) in self.cfg.theme_names().into_iter().enumerate() {
            let Some(t) = self.cfg.themes.get(name) else { continue };
            let x = r.x + 18.0 + (i % in_row) as f32 * (CARD_W + CARD_GAP);
            let card = RectF { x, y: r.y + 60.0 + (i / in_row) as f32 * CARD_STEP, w: CARD_W, h: 62.0 };
            if *name == self.cfg.theme {
                p.round_rect(RectF { x: card.x - 2.5, y: card.y - 2.5, w: card.w + 5.0, h: card.h + 5.0 }, 13.0, p.theme.accent);
            }
            let fill = Rgba(t.tint.0, t.tint.1, t.tint.2, t.tint.3.max(0xD0));
            p.round_rect(card, 11.0, fill);
            p.round_rect(RectF { x: card.x + 14.0, y: card.y + 14.0, w: 44.0, h: 10.0 }, 5.0, Rgba(t.text.0, t.text.1, t.text.2, 0xE0));
            p.circle(card.x + card.w - 18.0, card.y + 19.0, 5.0, t.accent);
            let st = TextStyle { size: 12.0, weight: 600, color: t.text, ..TextStyle::default() };
            p.text(&capitalise(name), RectF { x: card.x + 14.0, y: card.y + 34.0, w: card.w - 20.0, h: 18.0 }, &st);
            hits.push((card, Hit::Theme(name.to_string())));
        }
    }

    fn draw_muted(&self, p: &mut Painter, r: RectF, hits: &mut Vec<(RectF, Hit)>) {
        let muted = &self.cfg.notifications.muted_apps;
        let y = r.y + 58.0;
        if muted.is_empty() {
            let st = TextStyle { size: 12.0, color: faint(0x80), ..TextStyle::default() };
            p.text("None. Use the bell-off button on a notification to mute its app.", RectF { x: r.x + 18.0, y, w: r.w - 36.0, h: 20.0 }, &st);
            return;
        }
        let mut x = r.x + 18.0;
        for app in muted {
            let w = 34.0 + app.chars().count() as f32 * 7.0;
            let chip = RectF { x, y, w, h: 26.0 };
            p.round_rect(chip, 13.0, faint(0x18));
            let st = TextStyle { size: 12.0, color: WHITE, ..TextStyle::default() };
            p.text(app, RectF { x: chip.x + 12.0, w: chip.w - 30.0, ..chip }, &st);
            let x_btn = RectF { x: chip.x + chip.w - 24.0, w: 22.0, ..chip };
            p.icon('\u{E711}', x_btn, 9.0, faint(0xC0));
            hits.push((x_btn, Hit::Unmute(app.clone())));
            x += w + 8.0;
        }
    }

    fn on_down(&mut self, (x, y): (f32, f32)) {
        let Some((_, hit)) = self.hits.iter().rev().find(|(r, _)| x >= r.x && x <= r.x + r.w && y >= r.y && y <= r.y + r.h).cloned() else {
            return;
        };
        match hit {
            Hit::Nav(i) => {
                self.page = i;
                self.scroll = 0.0;
            }
            Hit::Toggle(t, k, on) => self.write(t, k, &on.to_string()),
            Hit::Choice(t, k, v) => self.write(t, k, &toml_string(v)),
            Hit::Panel(name, on) => {
                let list = toggle_panel(&self.cfg.panels, name, on);
                if list.is_empty() {
                    return; // At least one tab stays.
                }
                self.write_all("", &[("panels", &toml_array(&list)), ("panels_version", &config::PANELS_VERSION.to_string())]);
            }
            Hit::Theme(name) => self.write("", "theme", &toml_string(&name)),
            Hit::Unmute(app) => {
                let list: Vec<String> = self.cfg.notifications.muted_apps.iter().filter(|a| **a != app).cloned().collect();
                self.write("notifications", "muted_apps", &toml_array(&list));
            }
            Hit::OpenData => shell_open(&config::data_dir().to_string_lossy()),
            Hit::OpenConfig => shell_open(&config::config_path().to_string_lossy()),
            Hit::Project => shell_open(crate::update::PAGE),
            Hit::CheckUpdate => crate::update::check_now(),
            Hit::InstallUpdate => crate::update::ask_install(),
            Hit::Slider(i, track) => {
                unsafe {
                    SetCapture(self.hwnd);
                }
                self.drag = Some((i, track, 0.0));
                self.on_drag(x);
                return;
            }
            Hit::Cal(h) => self.on_calendar(h),
        }
        self.redraw();
    }

    fn on_calendar(&mut self, h: CalHit) {
        match h {
            CalHit::Provider(i) => self.provider = i,
            CalHit::Open(i) => shell_open(PROVIDERS[i.min(PROVIDERS.len() - 1)].page),
            CalHit::Paste => {
                // Only on a press: the clipboard is read once and not kept.
                let text = crate::clipboard::watch::read_text(self.hwnd).unwrap_or_default();
                feeds::add(&text);
                unsafe {
                    SetTimer(Some(self.hwnd), TIMER_CHECK, CHECK_MS, None);
                }
            }
            CalHit::Remove(i) => feeds::remove(i),
        }
    }

    fn slider_of(&self, i: usize) -> Option<(&'static str, &'static str, f32, f32, f32)> {
        match self.pages[self.page].rows.get(i)?.control {
            Control::Slider { table, key, min, max, step, .. } => Some((table, key, min, max, step)),
            _ => None,
        }
    }

    fn on_drag(&mut self, x: f32) {
        let Some((i, track, _)) = self.drag else { return };
        let Some((_, _, min, max, step)) = self.slider_of(i) else { return };
        let v = slider_value((x - track.x) / track.w, min, max, step);
        self.drag = Some((i, track, v));
        self.redraw();
    }

    fn on_drag_end(&mut self) {
        unsafe {
            let _ = ReleaseCapture();
        }
        let Some((i, _, v)) = self.drag.take() else { return };
        if let Some((t, k, _, _, step)) = self.slider_of(i) {
            self.write(t, k, &slider_toml(v, step));
        }
        self.redraw();
    }

    /// Sets one key in config.toml (the island reloads it by itself).
    fn write(&mut self, table: &str, key: &str, value: &str) {
        self.write_all(table, &[(key, value)]);
    }

    fn write_all(&mut self, table: &str, keys: &[(&str, &str)]) {
        match super::edit::save_keys(table, keys) {
            Ok(c) => self.cfg = c,
            Err(e) => log::debug(&format!("settings: {e}")),
        }
    }
}

/// The top part of a row (where label and control sit) for rows without a description.
const TOP_ROW_H: f32 = 52.0;

/// Theme cards.
const CARD_W: f32 = 104.0;
const CARD_GAP: f32 = 14.0;
const CARD_STEP: f32 = 76.0;

/// How many fit side by side in a row this wide.
fn themes_in_row(w: f32) -> usize {
    ((w - 36.0 + CARD_GAP) / (CARD_W + CARD_GAP)).max(1.0) as usize
}

fn row_height(r: &Row, w: f32, themes: usize) -> f32 {
    match r.control {
        Control::Themes => 62.0 + themes.div_ceil(themes_in_row(w)) as f32 * CARD_STEP,
        Control::Muted => 98.0,
        Control::DataFolder => 150.0,
        Control::Updates => 112.0,
        Control::Calendars => calendars::height(feeds::feeds().len()),
        _ if r.desc.is_empty() => TOP_ROW_H,
        _ => 64.0,
    }
}

fn seg_w(label: &str) -> f32 {
    26.0 + label.chars().count() as f32 * 6.8
}

/// An on/off switch with its right edge at `right`; returns its rect.
pub fn switch(p: &mut Painter, right: f32, cy: f32, on: bool) -> RectF {
    let t = RectF { x: right - 42.0, y: cy - 11.0, w: 42.0, h: 22.0 };
    p.round_rect(t, 11.0, if on { p.theme.accent } else { faint(0x30) });
    let kx = if on { t.x + t.w - 11.0 } else { t.x + 11.0 };
    p.circle(kx, cy, 8.0, if on { Rgba(0x10, 0x10, 0x12, 0xFF) } else { faint(0xE0) });
    t
}

/// With Windows' transparency off there is no acrylic: paint a deep
/// background with soft colour glows so the frosted cards still read as glass.
pub fn aurora(p: &mut Painter, w: f32, h: f32) {
    p.round_rect(RectF { x: 0.0, y: 0.0, w, h }, 0.0, Rgba(0x0E, 0x0E, 0x14, 0xFF));
    let a = p.theme.accent;
    for (cx, cy, r, c) in [
        (w * 0.85, h * 0.10, h * 0.70, Rgba(a.0, a.1, a.2, 0x40)),
        (w * 0.30, h * 1.00, h * 0.80, Rgba(0x8A, 0x3F, 0xFC, 0x55)),
        (w * 0.02, h * 0.15, h * 0.45, Rgba(0xFF, 0x3D, 0x9A, 0x38)),
    ] {
        p.glow(cx, cy, r, c);
    }
}

fn draw_data(p: &mut Painter, r: RectF, hits: &mut Vec<(RectF, Hit)>) {
    let mono = TextStyle { size: 12.0, color: faint(0xD8), mono: true, ..TextStyle::default() };
    let dir = config::data_dir();
    p.text(&dir.to_string_lossy(), RectF { x: r.x + 18.0, y: r.y + 58.0, w: r.w - 36.0, h: 18.0 }, &mono);
    draw_buttons(p, r.x + 18.0, r.y + 86.0, [("Open data folder", Hit::OpenData), ("Open config file", Hit::OpenConfig)], hits);
    let ident = if crate::notifications::listener::has_package_identity() { "set up" } else { "not set up yet: see the Notifications tab" };
    let st = TextStyle { size: 11.5, color: faint(0x88), ..TextStyle::default() };
    p.text(&format!("Notifications: {ident}"), RectF { x: r.x + 18.0, y: r.y + 124.0, w: r.w - 36.0, h: 18.0 }, &st);
}

fn draw_buttons<const N: usize>(p: &mut Painter, mut x: f32, y: f32, all: [(&str, Hit); N], hits: &mut Vec<(RectF, Hit)>) {
    for (label, hit) in all {
        let b = button(p, x, y, label);
        hits.push((b, hit));
        x += b.w + 10.0;
    }
}

/// A pill button at (`x`, `y`); returns where it is.
fn button(p: &mut Painter, x: f32, y: f32, label: &str) -> RectF {
    let b = RectF { x, y, w: 26.0 + label.len() as f32 * 6.9, h: 30.0 };
    p.round_rect(b, 15.0, faint(0x1C));
    let st = TextStyle { size: 12.0, weight: 600, color: WHITE, align: Align::Center, ..TextStyle::default() };
    p.text(label, b, &st);
    b
}

/// Where things stand, and what the button is for.
fn update_words(s: &Status) -> (String, &'static str, Hit) {
    let check = |words: &str| (words.to_string(), "Check for updates", Hit::CheckUpdate);
    match s {
        Status::Unknown if crate::store::STORE => check(" · Updates come from the Microsoft Store"),
        Status::Unknown => check(""),
        Status::Looking => check(" · Looking…"),
        Status::Latest => check(" · This is the newest"),
        Status::Trouble => check(" · GitHub couldn't be asked"),
        Status::Ready(o) => (format!(" · {} is ready", o.version), "Install and restart", Hit::InstallUpdate),
    }
}

fn draw_updates(p: &mut Painter, r: RectF, status: &Status, hits: &mut Vec<(RectF, Hit)>) {
    let (words, label, hit) = update_words(status);
    let st = TextStyle { size: 12.0, color: faint(0xD8), ..TextStyle::default() };
    let line = format!("Version {}{words}", env!("CARGO_PKG_VERSION"));
    p.text(&line, RectF { x: r.x + 18.0, y: r.y + 40.0, w: r.w - 36.0, h: 18.0 }, &st);
    draw_buttons(p, r.x + 18.0, r.y + 68.0, [(label, hit), ("Project page", Hit::Project)], hits);
}

fn capitalise(s: &str) -> String {
    let mut c = s.chars();
    c.next().map(|f| f.to_uppercase().chain(c).collect()).unwrap_or_default()
}

fn read_config() -> Config {
    let text = std::fs::read_to_string(config::config_path()).unwrap_or_default();
    config::parse(&text).unwrap_or_default()
}

fn shell_open(path: &str) {
    unsafe {
        ShellExecuteW(None, w!("open"), &HSTRING::from(path), None, None, SW_SHOWNORMAL);
    }
}
