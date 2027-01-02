//! Icons Windows' taskbar already holds that their apps never sent us.
//!
//! When our bar starts it asks running apps to add their icons again, but
//! Windows keeps that request from apps running as administrator, a few apps
//! ignore it, and at sign-in others answer while Windows' taskbar is in front
//! of ours. Explorer still has their icons, and Windows' settings keep each
//! one's picture and tip, so we take them from there. Where their clicks go
//! isn't kept anywhere: `ask_again` has their apps say it. Windows 10 has all
//! of it in its taskbar instead (`toolbar.rs`).

use std::collections::HashMap;
use std::sync::Arc;

use windows::Win32::Foundation::{E_INVALIDARG, HWND, LPARAM, WPARAM};
use windows::Win32::Graphics::Imaging::{
    CLSID_WICImagingFactory, GUID_WICPixelFormat32bppBGRA, IWICImagingFactory, WICBitmapDitherTypeNone, WICBitmapPaletteTypeMedianCut,
    WICDecodeMetadataCacheOnDemand,
};
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoUninitialize};
use windows::Win32::System::DataExchange::COPYDATASTRUCT;
use windows::Win32::UI::Shell::{SHGSI_ICON, SHGetStockIconInfo, SHSTOCKICONINFO, SIID_SHIELD};
use windows::Win32::UI::WindowsAndMessaging::{
    CopyIcon, CreateIconFromResourceEx, FindWindowExW, GetShellWindow, GetWindowThreadProcessId, HICON, HWND_MESSAGE, LR_DEFAULTCOLOR, PostMessageW, RegisterWindowMessageW,
    SMTO_ABORTIFHUNG, SendMessageTimeoutW, WM_COPYDATA, WM_MOUSEMOVE, WM_USER,
};

use super::click::VERSION_3;
use super::host::{DATA_ICON_RECT, FIRST_REGISTERED, Icon, OwnedIcon, QUERY_SIZE};
use super::parse::{TrayId, icon_query, icon_query_guid};
use super::settings::{self, IconSetting, read_look};
use super::toolbar::{self, Held};
use super::{wide_handle, windows_sign};
use crate::events::WM_APP_TRAY;
use crate::log;
use crate::taskmgr::sys;
use windows::core::{Result, w};

/// How long Explorer gets to answer each question.
const ASK_MS: u32 = 500;
/// The icon format CreateIconFromResourceEx reads (also for PNG data).
const ICON_FORMAT: u32 = 0x0003_0000;
/// The largest saved picture worth reading (px; Windows keeps up to 256).
const MAX_PICTURE: u32 = 512;
/// How far apart a grey's channels may be.
const GREY_SPREAD: u8 = 4;

/// A window and the file name of its program.
#[derive(Clone, Debug, PartialEq)]
pub struct Owner {
    pub hwnd: u32,
    pub pid: u32,
    pub image: String,
}

/// The windows that may own the icon of `s`: those of its program. Icons
/// known by GUID only can't be asked about this way.
pub fn candidates<'a>(s: &IconSetting, windows: &'a [Owner]) -> Vec<&'a Owner> {
    let file = s.exe.rsplit(['\\', '/']).next().unwrap_or_default();
    if s.uid.is_none() || file.is_empty() {
        return Vec::new();
    }
    windows.iter().filter(|w| w.image.eq_ignore_ascii_case(file)).collect()
}

/// What Windows remembers of the icon `id` of program `exe`.
fn setting_of<'a>(settings: &'a [IconSetting], id: TrayId, exe: &str) -> Option<&'a IconSetting> {
    settings.iter().find(|s| match id {
        TrayId::Guid(g) => s.guid == Some(g),
        TrayId::Window(_, uid) => s.uid == Some(uid) && s.exe.eq_ignore_ascii_case(exe),
    })
}

/// The message an icon's app takes its clicks as, given which messages
/// Windows lets through to it: the icon's own is the only one opened.
pub fn click_message(lets_in: &mut dyn FnMut(u32) -> bool) -> Option<u32> {
    let mut open = (WM_USER..FIRST_REGISTERED).filter(|&m| lets_in(m));
    let first = open.next()?;
    open.next().is_none().then_some(first)
}

/// Whose icons are looked for.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Whose {
    Everyone,
    /// Only Explorer's own (Bluetooth's), which it never tells us about.
    Explorer,
}

/// Maximum decode retries for the same failing saved PNG bytes.
const MAX_PNG_RETRIES: u8 = 3;

/// The last saved registry look seen for an adopted icon.
struct AdoptedLook {
    key: String,
    png: Option<(usize, u64)>,
    failed_png: Option<((usize, u64), u8)>,
    tip: String,
}

/// Length and 64-bit FNV-1a hash of saved PNG bytes.
fn png_stamp(png: Option<&[u8]>) -> Option<(usize, u64)> {
    let bytes = png?;
    let mut hash = 0xcbf2_9ce4_8422_2325u64;
    for &b in bytes {
        hash ^= u64::from(b);
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    Some((bytes.len(), hash))
}

/// Whether `next_png` should be decoded given the last decoded and failed stamps.
fn should_decode_png(prev_png: Option<(usize, u64)>, failed_png: Option<((usize, u64), u8)>, next_png: Option<(usize, u64)>) -> bool {
    let Some(stamp) = next_png else { return false };
    if prev_png == Some(stamp) {
        return false;
    }
    !matches!(failed_png, Some((failed_stamp, tries)) if failed_stamp == stamp && tries >= MAX_PNG_RETRIES)
}

/// Whether the saved picture or tip changed; a missing/unreadable picture or
/// tooltip (`None`) never replaces a known one.
fn look_changed(
    prev_png: Option<(usize, u64)>,
    failed_png: Option<((usize, u64), u8)>,
    prev_tip: &str,
    next_png: Option<(usize, u64)>,
    next_tip: Option<&str>,
) -> (bool, bool) {
    let png_changed = should_decode_png(prev_png, failed_png, next_png);
    let tip_changed = matches!(next_tip, Some(t) if t != prev_tip);
    (png_changed, tip_changed)
}

/// Records the outcome of decoding saved PNG bytes for `stamp`.
fn record_png_outcome(look: &mut AdoptedLook, stamp: (usize, u64), decoded: bool) {
    if decoded {
        look.png = Some(stamp);
        look.failed_png = None;
    } else {
        let tries = match look.failed_png {
            Some((prev, n)) if prev == stamp => n.saturating_add(1).min(MAX_PNG_RETRIES),
            _ => 1,
        };
        look.failed_png = Some((stamp, tries));
    }
}

/// Looks for icons only Explorer holds, again and again: what is slow to
/// read and seldom changes is kept from one look to the next.
#[derive(Default)]
pub struct Finder {
    settings: Vec<IconSetting>,
    /// What `settings::stamp` said when they were read.
    stamp: Option<(u32, u64)>,
    /// The programs of the processes that have windows.
    names: HashMap<u32, String>,
    /// Registry looks of adopted icons, to pick up updated `IconSnapshot`s.
    adopted_looks: HashMap<TrayId, AdoptedLook>,
    /// The icons in Windows 10's taskbar at the last look; none on Windows 11.
    bar: Option<Vec<Held>>,
    /// Picture and tip of those taken from it, as they were then.
    bar_looks: HashMap<TrayId, (isize, String)>,
}

/// An icon we have: what it is known by, its window, and its number there.
pub type Known = (TrayId, u32, u32);

/// Whether the icon `h` of Windows 10's taskbar is one of ours already. That
/// taskbar doesn't say a GUID, so an icon known by one counts by its window.
fn has(known: &[Known], h: &Held) -> bool {
    known.iter().any(|(id, hwnd, uid)| *hwnd == h.hwnd && (*uid == h.uid || matches!(id, TrayId::Guid(_))))
}

impl Finder {
    /// Looks at Windows 10's taskbar, before the others are asked. Windows 11
    /// has nothing to read there. Without an answer it is as it was.
    pub fn look(&mut self, explorer: HWND) {
        if crate::winver::is_11() {
            return;
        }
        self.bar = toolbar::held(explorer).or_else(|| self.bar.take()).or_else(|| Some(Vec::new()));
    }

    /// Whether Explorer let go of an icon we took from it.
    pub fn let_go(&self, explorer: HWND, (id, hwnd, uid): Known) -> bool {
        match id {
            TrayId::Guid(g) => still_holds_guid(explorer, g) == Some(false),
            TrayId::Window(..) => match self.on_bar(hwnd, uid) {
                // One its app has hidden comes back when it shows again.
                Some(shown) => !shown,
                None => still_holds(explorer, hwnd, uid) == Some(false),
            },
        }
    }

    /// Whether the icon shows on Windows 10's taskbar, or under its "^";
    /// `None` when it isn't there at all. One can be in both, hidden in one.
    fn on_bar(&self, hwnd: u32, uid: u32) -> Option<bool> {
        let mut all = self.bar.iter().flatten().filter(|h| (h.hwnd, h.uid) == (hwnd, uid)).peekable();
        all.peek()?;
        Some(all.any(|h| !h.hidden))
    }

    /// The icons in Windows 10's taskbar that their apps never sent us. Of
    /// Explorer's own only Bluetooth's: the dock has the others itself.
    fn missing_on_bar(&mut self, known: &[Known]) -> Vec<Icon> {
        let Some(bar) = &self.bar else { return Vec::new() };
        let shell = process_of(unsafe { GetShellWindow() });
        let wanted = |h: &Held| {
            let hwnd = HWND(wide_handle(h.hwnd) as *mut _);
            process_of(hwnd) != shell || crate::taskbar::winwatch::class_of(hwnd) == BLUETOOTH
        };
        let new: Vec<Held> = bar.iter().filter(|h| !h.hidden && !has(known, h) && wanted(h)).cloned().collect();
        new.into_iter()
            .map(|h| {
                let id = TrayId::Window(h.hwnd, h.uid);
                let exe = sys::exe_path(process_of(HWND(wide_handle(h.hwnd) as *mut _))).unwrap_or_default();
                self.bar_looks.insert(id, (h.picture, h.tip.clone()));
                Icon { id, hwnd: h.hwnd, uid: h.uid, callback: h.callback, icon: copied(h.picture), tip: h.tip, hidden: false, version: VERSION_3, exe }
            })
            .collect()
    }

    /// What changed on Windows 10's taskbar about the icons taken from it.
    fn changed_on_bar(&mut self, ids: &[TrayId]) -> Vec<(TrayId, Option<Arc<OwnedIcon>>, Option<String>)> {
        self.bar_looks.retain(|id, _| ids.contains(id));
        let mut out = Vec::new();
        for h in self.bar.iter().flatten().filter(|h| !h.hidden) {
            let id = TrayId::Window(h.hwnd, h.uid);
            let Some((picture, tip)) = self.bar_looks.get_mut(&id) else { continue };
            let (new_picture, new_tip) = (*picture != h.picture, *tip != h.tip);
            if new_picture || new_tip {
                out.push((id, new_picture.then(|| copied(h.picture)).flatten(), new_tip.then(|| h.tip.clone())));
                (*picture, *tip) = (h.picture, h.tip.clone());
            }
        }
        out
    }

    /// Every icon Explorer holds that isn't among `known`. Runs on a thread
    /// of its own (it waits for Explorer, and sets up COM for the pictures).
    pub fn missing(&mut self, explorer: HWND, known: &[Known], whose: Whose) -> Vec<Icon> {
        if self.bar.is_some() {
            return self.missing_on_bar(known);
        }
        let known: Vec<TrayId> = known.iter().map(|k| k.0).collect();
        self.read_settings(whose);
        let mut shell = 0u32;
        unsafe { GetWindowThreadProcessId(explorer, Some(&mut shell)) };
        let mut windows = self.windows();
        if whose == Whose::Explorer {
            windows.retain(|w| w.pid == shell);
        }
        let mut found: Vec<(&IconSetting, &Owner, u32)> = Vec::new();
        let mut found_guid: Vec<(&IconSetting, u128)> = Vec::new();
        for s in &self.settings {
            let Some(uid) = s.uid else {
                if whose == Whose::Everyone
                    && let Some(guid) = s.guid
                    && windows_sign(TrayId::Guid(guid)).is_none()
                    && !known.contains(&TrayId::Guid(guid))
                    && !found_guid.iter().any(|(_, g)| *g == guid)
                    && still_holds_guid(explorer, guid) == Some(true)
                {
                    found_guid.push((s, guid));
                }
                continue;
            };
            for w in candidates(s, &windows) {
                let seen = known.contains(&TrayId::Window(w.hwnd, uid)) || found.iter().any(|(_, o, u)| (o.hwnd, *u) == (w.hwnd, uid));
                if !seen && holds(explorer, w.hwnd, uid) {
                    found.push((s, w, uid));
                }
            }
        }
        if found.is_empty() && found_guid.is_empty() {
            return Vec::new();
        }
        let com = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        let mut icons: Vec<Icon> = Vec::with_capacity(found.len() + found_guid.len());
        for (s, w, uid) in found {
            let (icon, look) = held_icon(s, w, uid);
            self.adopted_looks.extend(look.map(|l| (icon.id, l)));
            icons.push(icon);
        }
        for (s, guid) in found_guid {
            let (icon, look) = held_guid_icon(s, guid);
            self.adopted_looks.extend(look.map(|l| (icon.id, l)));
            icons.push(icon);
        }
        if com.is_ok() {
            unsafe { CoUninitialize() };
        }
        icons
    }

    /// Re-reads saved `IconSnapshot` and `InitialTooltip` values for adopted
    /// icons that have not received a live `NIM_ICON` yet.
    pub fn refresh(&mut self, snapshot_ids: &[TrayId]) -> Vec<(TrayId, Option<Arc<OwnedIcon>>, Option<String>)> {
        if self.bar.is_some() {
            return self.changed_on_bar(snapshot_ids);
        }
        self.adopted_looks.retain(|id, _| snapshot_ids.contains(id));
        if self.adopted_looks.is_empty() {
            return Vec::new();
        }
        struct PendingRefresh {
            id: TrayId,
            png: Option<Vec<u8>>,
            stamp: Option<(usize, u64)>,
            tip: Option<String>,
        }
        let mut pending: Vec<PendingRefresh> = Vec::new();
        let mut needs_com = false;
        for (&id, look) in &self.adopted_looks {
            let (tip, png) = settings::read_look(&look.key);
            let next_stamp = png_stamp(png.as_deref());
            let (png_changed, tip_changed) = look_changed(look.png, look.failed_png, &look.tip, next_stamp, tip.as_deref());
            if !png_changed && !tip_changed {
                continue;
            }
            if png_changed {
                needs_com = true;
            }
            pending.push(PendingRefresh {
                id,
                png: png_changed.then_some(png).flatten(),
                stamp: png_changed.then_some(next_stamp).flatten(),
                tip: tip_changed.then_some(tip).flatten(),
            });
        }
        if pending.is_empty() {
            return Vec::new();
        }
        let com = needs_com.then(|| unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) });
        let mut updates = Vec::new();
        for p in pending {
            let icon = p.png.as_deref().and_then(icon_from_png);
            if let Some(look) = self.adopted_looks.get_mut(&p.id) {
                if let Some(stamp) = p.stamp {
                    record_png_outcome(look, stamp, icon.is_some());
                }
                if let Some(ref tip) = p.tip {
                    look.tip.clone_from(tip);
                }
            }
            if icon.is_some() || p.tip.is_some() {
                updates.push((p.id, icon, p.tip));
            }
        }
        if matches!(com, Some(hr) if hr.is_ok()) {
            unsafe { CoUninitialize() };
        }
        updates
    }

    /// The pictures Windows keeps for `blank` icons, as far as it has any, from
    /// the settings the last look read.
    pub fn pictures(&self, blank: &[Icon]) -> Vec<(TrayId, Arc<OwnedIcon>)> {
        if blank.is_empty() {
            return Vec::new();
        }
        let com = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        let found = blank
            .iter()
            .filter_map(|i| {
                Some((i.id, saved_look(setting_of(&self.settings, i.id, &i.exe)?).1?))
            })
            .collect();
        if com.is_ok() {
            unsafe { CoUninitialize() };
        }
        found
    }

    /// Windows' settings, when an icon was added to them. A look for
    /// everyone reads them anyway: a new one may not have been whole yet.
    fn read_settings(&mut self, whose: Whose) {
        let stamp = settings::stamp();
        if whose == Whose::Everyone || stamp.is_none() || stamp != self.stamp {
            self.settings = settings::read_settings().unwrap_or_default();
            self.stamp = stamp;
        }
    }

    /// Every top-level and message-only window, with its program's file name
    /// (admin apps' paths can't be read, their names can).
    fn windows(&mut self) -> Vec<Owner> {
        let found = window_pids();
        if found.iter().any(|(_, pid)| !self.names.contains_key(pid)) {
            self.names = sys::ProcReader::default().read().into_iter().map(|p| (p.id.pid, p.image)).collect();
        }
        // A process that has gone gives its number back: forgotten here.
        self.names.retain(|pid, _| found.iter().any(|(_, p)| p == pid));
        found.into_iter().filter_map(|(hwnd, pid)| Some(Owner { hwnd, pid, image: self.names.get(&pid)?.clone() })).collect()
    }
}

/// The processes of these icons' apps, each known by its window, or else (one
/// taken by its GUID has none yet) by its program's file name.
fn processes_of(owners: &[(u32, String)], pid_of: impl Fn(u32) -> u32, running: &[(u32, String)]) -> Vec<u32> {
    let file = |p: &str| p.rsplit(['\\', '/']).next().unwrap_or_default().to_ascii_lowercase();
    let named = |exe: &str| {
        let name = file(exe);
        running.iter().filter(move |(_, image)| !name.is_empty() && file(image) == name).map(|(pid, _)| *pid).collect::<Vec<u32>>()
    };
    owners.iter().flat_map(|(h, exe)| if *h != 0 { vec![pid_of(*h)] } else { named(exe) }).collect()
}

/// Asks the apps of these icons (window, program) to add them again, as Windows
/// does after Explorer restarts. The window that listens is often another one of
/// the same app, so all its windows are asked, the message-only ones too:
/// Windows' own broadcast never reaches those (#332).
pub fn ask_again(owners: &[(u32, String)]) {
    let pid_of = |h: HWND| {
        let mut pid = 0u32;
        unsafe { GetWindowThreadProcessId(h, Some(&mut pid)) };
        pid
    };
    // Explorer is what would have restarted: it isn't asked.
    let shell = pid_of(unsafe { GetShellWindow() });
    let running: Vec<(u32, String)> = if owners.iter().any(|(h, _)| *h == 0) {
        sys::ProcReader::default().read().into_iter().map(|p| (p.id.pid, p.image)).collect()
    } else {
        Vec::new()
    };
    let mut pids = processes_of(owners, |h| pid_of(HWND(wide_handle(h) as *mut _)), &running);
    pids.retain(|&p| p != 0 && p != shell);
    if pids.is_empty() {
        return;
    }
    let created = unsafe { RegisterWindowMessageW(w!("TaskbarCreated")) };
    for (h, _) in window_pids().into_iter().filter(|(_, pid)| pids.contains(pid)) {
        // Refused by most administrator apps.
        let _ = unsafe { PostMessageW(Some(HWND(wide_handle(h) as *mut _)), created, WPARAM(0), LPARAM(0)) };
    }
}

fn process_of(h: HWND) -> u32 {
    let mut pid = 0u32;
    unsafe { GetWindowThreadProcessId(h, Some(&mut pid)) };
    pid
}

/// The window behind Bluetooth's icon, one of Explorer's.
const BLUETOOTH: &str = "BluetoothNotificationAreaIconWindowClass";

/// A picture of our own from Explorer's.
fn copied(picture: isize) -> Option<Arc<OwnedIcon>> {
    let icon = unsafe { CopyIcon(HICON(picture as *mut _)) }.ok()?;
    Some(Arc::new(OwnedIcon::new(icon)))
}

/// Whether the program is Windows Security's, whose icon is a status.
fn is_windows_security(exe: &str) -> bool {
    exe.rsplit(['\\', '/']).next().is_some_and(|f| f.eq_ignore_ascii_case("SecurityHealthSystray.exe"))
}

/// The tip and picture Windows saved of an icon, and what to compare later ones
/// with. They can be old: for Windows Security that would be a false warning, or
/// a false all-clear, so it gets a plain shield until it says how things are.
fn saved_look(s: &IconSetting) -> (String, Option<Arc<OwnedIcon>>, Option<AdoptedLook>) {
    if is_windows_security(&s.exe) {
        return (String::new(), plain_shield(), None);
    }
    let (tip, png) = read_look(&s.key);
    let tip = tip.unwrap_or_default();
    let stamp = png_stamp(png.as_deref());
    let pic = png.and_then(|b| icon_from_png(&b));
    let mut look = AdoptedLook { key: s.key.clone(), png: None, failed_png: None, tip: tip.clone() };
    if let Some(st) = stamp {
        record_png_outcome(&mut look, st, pic.is_some());
    }
    (tip, pic, Some(look))
}

fn plain_shield() -> Option<Arc<OwnedIcon>> {
    let mut info = SHSTOCKICONINFO { cbSize: size_of::<SHSTOCKICONINFO>() as u32, ..Default::default() };
    unsafe { SHGetStockIconInfo(SIID_SHIELD, SHGSI_ICON, &mut info) }.ok()?;
    Some(Arc::new(OwnedIcon::new(info.hIcon)))
}

fn held_icon(s: &IconSetting, w: &Owner, uid: u32) -> (Icon, Option<AdoptedLook>) {
    let (tip, pic, look) = saved_look(s);
    let hwnd = HWND(wide_handle(w.hwnd) as *mut _);
    // Any message reaches an ordinary app, so only an admin app's can be told.
    let callback = if w.pid == std::process::id() {
        Some(WM_APP_TRAY)
    } else if sys::needs_admin(w.pid) {
        // A pointer passing over the icon: what Windows itself sends.
        click_message(&mut |m| unsafe { PostMessageW(Some(hwnd), m, WPARAM(uid as usize), LPARAM(WM_MOUSEMOVE as isize)) }.is_ok())
    } else {
        None
    };
    let icon = Icon {
        id: TrayId::Window(w.hwnd, uid),
        hwnd: w.hwnd,
        uid,
        callback: callback.unwrap_or(0),
        icon: pic,
        tip,
        hidden: false,
        // Not kept either: with this one the app gets every message it may be
        // waiting for.
        version: VERSION_3,
        exe: s.exe.clone(),
    };
    (icon, look)
}

fn icon_from_png(png: &[u8]) -> Option<Arc<OwnedIcon>> {
    let (w, h, px) = decode(png).map_err(|e| log::debug(&format!("tray: saved picture failed: {e}"))).ok()?;
    let data = icon_resource(w, h, &without_backing(w as usize, h as usize, px));
    let icon = unsafe { CreateIconFromResourceEx(&data, true, ICON_FORMAT, w as i32, h as i32, LR_DEFAULTCOLOR) }.ok()?;
    Some(Arc::new(OwnedIcon::new(icon)))
}

/// A PNG as (width, height, BGRA).
fn decode(png: &[u8]) -> Result<(u32, u32, Vec<u8>)> {
    unsafe {
        let wic: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
        let stream = wic.CreateStream()?;
        stream.InitializeFromMemory(png)?;
        let frame = wic.CreateDecoderFromStream(&stream, std::ptr::null(), WICDecodeMetadataCacheOnDemand)?.GetFrame(0)?;
        let conv = wic.CreateFormatConverter()?;
        conv.Initialize(&frame, &GUID_WICPixelFormat32bppBGRA, WICBitmapDitherTypeNone, None, 0.0, WICBitmapPaletteTypeMedianCut)?;
        let (mut w, mut h) = (0u32, 0u32);
        conv.GetSize(&mut w, &mut h)?;
        if w.max(h) > MAX_PICTURE {
            return Err(E_INVALIDARG.into());
        }
        let mut px = vec![0u8; (w * h * 4) as usize];
        conv.CopyPixels(std::ptr::null(), w * 4, &mut px)?;
        Ok((w, h, px))
    }
}

/// BGRA pixels in the form an icon is stored in a program: a bitmap header
/// (twice the height), the rows bottom-up, and an empty mask.
fn icon_resource(w: u32, h: u32, px: &[u8]) -> Vec<u8> {
    let header: [u32; 10] = [40, w, h * 2, 1 | (32 << 16), 0, 0, 0, 0, 0, 0];
    let mask = (w.div_ceil(32) * 4 * h) as usize;
    let mut out: Vec<u8> = header.iter().flat_map(|v| v.to_le_bytes()).collect();
    px.chunks_exact((w * 4) as usize).rev().for_each(|row| out.extend_from_slice(row));
    out.resize(out.len() + mask, 0);
    out
}

/// `px` (BGRA) without the plain grey backing Windows bakes into some saved
/// pictures: what differs from the backing stays, as strongly as it does.
/// Anything else comes back as it is.
fn without_backing(w: usize, h: usize, px: Vec<u8>) -> Vec<u8> {
    let at = |x: usize, y: usize| px.get((y * w + x) * 4..(y * w + x) * 4 + 4);
    if w == 0 || h == 0 || px.len() != w * h * 4 {
        return px;
    }
    let Some(&[b, g, r, a]) = at(0, 0) else { return px };
    let corners = [at(w - 1, 0), at(0, h - 1), at(w - 1, h - 1)];
    let grey = b.max(g).max(r) - b.min(g).min(r) <= GREY_SPREAD;
    if a != 255 || !grey || corners.iter().any(|c| *c != at(0, 0)) {
        return px;
    }
    let back = [b, g, r].map(|v| v as f32);
    px.chunks_exact(4).flat_map(|p| lifted(p, back)).collect()
}

/// One pixel lifted off `back`: the least alpha that still gives its colour.
fn lifted(p: &[u8], back: [f32; 3]) -> [u8; 4] {
    let part = |i: usize| {
        let d = p[i] as f32 - back[i];
        d.abs() / (if d > 0.0 { 255.0 - back[i] } else { back[i] }).max(1.0)
    };
    let alpha = part(0).max(part(1)).max(part(2)).min(1.0);
    if alpha == 0.0 {
        return [0; 4];
    }
    let c = |i: usize| (back[i] + (p[i] as f32 - back[i]) / alpha).round().clamp(0.0, 255.0) as u8;
    [c(0), c(1), c(2), (alpha * 255.0).round() as u8]
}

/// Whether Explorer has an icon `uid` of window `hwnd`.
fn holds(explorer: HWND, hwnd: u32, uid: u32) -> bool {
    still_holds(explorer, hwnd, uid) == Some(true)
}

fn held_guid_icon(s: &IconSetting, guid: u128) -> (Icon, Option<AdoptedLook>) {
    let (tip, pic, look) = saved_look(s);
    let icon = Icon {
        id: TrayId::Guid(guid),
        hwnd: 0,
        uid: 0,
        callback: 0,
        icon: pic,
        tip,
        hidden: false,
        version: VERSION_3,
        exe: s.exe.clone(),
    };
    (icon, look)
}

/// The same; None when Explorer didn't answer.
pub fn still_holds(explorer: HWND, hwnd: u32, uid: u32) -> Option<bool> {
    let q = icon_query(QUERY_SIZE, hwnd, uid);
    let cds = COPYDATASTRUCT { dwData: DATA_ICON_RECT, cbData: q.len() as u32, lpData: q.as_ptr() as *mut _ };
    let mut answer = 0usize;
    let (wp, lp) = (WPARAM(wide_handle(hwnd) as usize), LPARAM(&cds as *const COPYDATASTRUCT as isize));
    let sent = unsafe { SendMessageTimeoutW(explorer, WM_COPYDATA, wp, lp, SMTO_ABORTIFHUNG, ASK_MS, Some(&mut answer)) };
    (sent.0 != 0).then_some(answer != 0)
}

/// Whether Explorer still holds a GUID-identified icon; None when it didn't answer.
pub fn still_holds_guid(explorer: HWND, guid: u128) -> Option<bool> {
    let q = icon_query_guid(QUERY_SIZE, guid);
    let cds = COPYDATASTRUCT { dwData: DATA_ICON_RECT, cbData: q.len() as u32, lpData: q.as_ptr() as *mut _ };
    let mut answer = 0usize;
    let (wp, lp) = (WPARAM(0), LPARAM(&cds as *const COPYDATASTRUCT as isize));
    let sent = unsafe { SendMessageTimeoutW(explorer, WM_COPYDATA, wp, lp, SMTO_ABORTIFHUNG, ASK_MS, Some(&mut answer)) };
    (sent.0 != 0).then_some(answer != 0)
}

/// Every top-level and message-only window, and its process.
fn window_pids() -> Vec<(u32, u32)> {
    let mut out = Vec::new();
    for parent in [None, Some(HWND_MESSAGE)] {
        let mut after = None;
        while let Ok(h) = unsafe { FindWindowExW(parent, after, None, None) } {
            let mut pid = 0u32;
            unsafe { GetWindowThreadProcessId(h, Some(&mut pid)) };
            if pid != 0 {
                out.push((h.0 as isize as u32, pid));
            }
            after = Some(h);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn owner(hwnd: u32, image: &str) -> Owner {
        Owner { hwnd, pid: 1, image: image.into() }
    }

    fn setting(uid: Option<u32>, exe: &str) -> IconSetting {
        IconSetting { key: String::new(), guid: None, uid, exe: exe.into(), promoted: false }
    }

    #[test]
    fn an_icon_of_windows_10s_taskbar_is_taken_once() {
        let held = |hwnd, uid| Held { hwnd, uid, callback: 0x8001, picture: 0, tip: String::new(), hidden: false };
        let known = [(TrayId::Window(1, 5), 1, 5), (TrayId::Guid(9), 2, 0)];
        assert!(has(&known, &held(1, 5)));
        assert!(!has(&known, &held(1, 6)), "the same app's second icon");
        assert!(has(&known, &held(2, 77)), "known by its GUID, which that taskbar doesn't say");
        assert!(!has(&known, &held(3, 5)));
    }

    #[test]
    fn an_icon_hidden_in_one_toolbar_still_shows_in_the_other() {
        let held = |uid, hidden| Held { hwnd: 1, uid, callback: 0x8001, picture: 0, tip: String::new(), hidden };
        let f = Finder { bar: Some(vec![held(5, true), held(6, true), held(5, false)]), ..Finder::default() };
        assert_eq!((f.on_bar(1, 5), f.on_bar(1, 6), f.on_bar(1, 7)), (Some(true), Some(false), None));
        assert!(f.let_go(HWND::default(), (TrayId::Window(1, 6), 1, 6)), "its app has hidden it");
        assert!(!f.let_go(HWND::default(), (TrayId::Window(1, 5), 1, 5)));
    }

    #[test]
    fn what_changes_on_windows_10s_taskbar_is_told_once() {
        let id = TrayId::Window(1, 5);
        let held = |tip: &str| Held { hwnd: 1, uid: 5, callback: 0x8001, picture: 0, tip: tip.into(), hidden: false };
        let mut f = Finder { bar: Some(vec![held("2 messages")]), bar_looks: HashMap::from([(id, (0, "1 message".to_string()))]), ..Finder::default() };
        let told = f.refresh(&[id]);
        assert_eq!(told.len(), 1);
        assert!(told[0].0 == id && told[0].1.is_none() && told[0].2.as_deref() == Some("2 messages"));
        assert!(f.refresh(&[id]).is_empty());
        // Its app has sent it meanwhile: it isn't followed any more.
        f.bar = Some(vec![held("3 messages")]);
        assert!(f.refresh(&[]).is_empty() && f.refresh(&[id]).is_empty());
    }

    #[test]
    fn an_icon_belongs_to_a_window_of_its_program() {
        let wins = [owner(1, "Fan.EXE"), owner(2, "otherfan.exe"), owner(3, "fan.exe"), owner(4, "")];
        let hwnds = |s: &IconSetting| candidates(s, &wins).iter().map(|w| w.hwnd).collect::<Vec<_>>();
        assert_eq!(hwnds(&setting(Some(1), r"C:\Tools\fan.exe")), vec![1, 3]);
        assert!(hwnds(&setting(None, r"C:\Tools\fan.exe")).is_empty());
        assert!(hwnds(&setting(Some(1), "")).is_empty());
    }

    #[test]
    fn a_blank_icons_picture_is_looked_up_by_its_guid_or_its_program_and_number() {
        let chat = IconSetting { guid: Some(7), ..setting(None, r"C:\Apps\chat.exe") };
        let all = [setting(Some(1), r"C:\Tools\fan.exe"), setting(Some(2), r"C:\Tools\fan.exe"), chat];
        let at = |id, exe| setting_of(&all, id, exe).and_then(|s| all.iter().position(|a| a == s));
        assert_eq!(at(TrayId::Guid(7), ""), Some(2));
        assert_eq!(at(TrayId::Window(99, 2), r"c:\tools\FAN.exe"), Some(1));
        assert_eq!(at(TrayId::Window(99, 3), r"C:\Tools\fan.exe"), None, "not another icon's");
        assert_eq!(at(TrayId::Guid(8), r"C:\Apps\chat.exe"), None);
    }

    #[test]
    fn an_icon_without_a_window_is_asked_about_by_its_program() {
        let running = [(5, "Chat.exe".to_string()), (6, "other.exe".into()), (7, "chat.exe".into())];
        let owners = [(1, r"C:\Tools\fan.exe".to_string()), (0, r"C:\Apps\chat.exe".into()), (0, String::new())];
        assert_eq!(processes_of(&owners, |h| h + 100, &running), [101, 5, 7]);
    }

    #[test]
    fn windows_security_never_shows_a_saved_status() {
        let s = setting(None, r"C:\Windows\System32\SecurityHealthSystray.exe");
        let (tip, icon, look) = saved_look(&s);
        assert!(tip.is_empty() && icon.is_some(), "a plain shield, though nothing was saved");
        assert!(look.is_none(), "nor does a later look at what is saved bring one");
        assert!(!is_windows_security(r"C:\Apps\chat.exe"));
    }

    #[test]
    fn a_picture_is_stored_bottom_up_with_a_mask() {
        let r = icon_resource(1, 2, &[1, 2, 3, 4, 5, 6, 7, 8]);
        assert_eq!((r.len(), r[0], r[4], r[8], r[12], r[14]), (40 + 8 + 8, 40, 1, 4, 1, 32));
        assert_eq!(r[40..48], [5, 6, 7, 8, 1, 2, 3, 4]);
    }

    #[test]
    fn a_saved_pictures_grey_backing_is_removed() {
        let grey = [30u8, 30, 29, 255];
        let mut px = grey.repeat(9);
        px[16..20].copy_from_slice(&[0, 255, 0, 255]);
        let out = without_backing(3, 3, px);
        assert_eq!(out[0..4], [0, 0, 0, 0]);
        assert_eq!(out[16..20], [0, 255, 0, 255]);
        // Clear corners, or a coloured tile: the picture is its own.
        let mut clear = grey.repeat(9);
        clear[3] = 0;
        assert_eq!(without_backing(3, 3, clear.clone()), clear);
        let tile = [200u8, 80, 20, 255].repeat(9);
        assert_eq!(without_backing(3, 3, tile.clone()), tile);
    }

    #[test]
    fn the_one_message_let_in_is_the_icons() {
        assert_eq!(click_message(&mut |m| m == 0xB00), Some(0xB00));
        assert_eq!(click_message(&mut |_| false), None);
        // An app that takes anything: none can be told apart, and it isn't
        // flooded with guesses.
        let mut sent = 0;
        assert_eq!(click_message(&mut |_| { sent += 1; true }), None);
        assert_eq!(sent, 2);
    }

    #[test]
    fn a_changed_saved_picture_or_tip_is_noticed_and_an_unchanged_one_is_not() {
        let a = png_stamp(Some(b"gray"));
        let b = png_stamp(Some(b"color"));
        assert_eq!(look_changed(a, None, "offline", a, Some("offline")), (false, false));
        assert_eq!(look_changed(None, None, "offline", b, Some("offline")), (true, false));
        assert_eq!(look_changed(a, None, "offline", b, Some("offline")), (true, false));
        assert_eq!(look_changed(a, None, "offline", None, Some("offline")), (false, false), "a missing snapshot never blanks an icon");
        assert_eq!(look_changed(a, None, "offline", a, Some("online")), (false, true));
        assert_eq!(look_changed(a, None, "offline", a, None), (false, false), "an unreadable tooltip preserves the previous one");
        assert_eq!(look_changed(a, None, "offline", a, Some("")), (false, true), "an explicitly empty tooltip applies");
    }

    #[test]
    fn a_failed_saved_picture_retries_until_the_cap_then_accepts_new_bytes() {
        let old = png_stamp(Some(b"old")).unwrap();
        let bad = png_stamp(Some(b"bad")).unwrap();
        let fresh = png_stamp(Some(b"fresh")).unwrap();
        let mut look = AdoptedLook { key: String::new(), png: Some(old), failed_png: None, tip: String::new() };
        for expected in 1..=MAX_PNG_RETRIES {
            assert!(should_decode_png(look.png, look.failed_png, Some(bad)));
            record_png_outcome(&mut look, bad, false);
            assert_eq!(look.png, Some(old));
            assert_eq!(look.failed_png, Some((bad, expected)));
        }
        assert!(!should_decode_png(look.png, look.failed_png, Some(bad)), "stops retrying after MAX_PNG_RETRIES");
        assert!(should_decode_png(look.png, look.failed_png, Some(fresh)), "new bytes are tried immediately");
        record_png_outcome(&mut look, fresh, true);
        assert_eq!((look.png, look.failed_png), (Some(fresh), None));
    }

    /// Live check (run with --ignored): with the tray just started, what
    /// Explorer holds and we don't is found. Counts only.
    #[test]
    #[ignore]
    fn live_held_icons_are_found() {
        let explorer = crate::taskbar::explorer::explorer_main_tray().expect("taskbar");
        let icons = Finder::default().missing(explorer, &[], Whose::Everyone);
        let n = |f: &dyn Fn(&Icon) -> bool| icons.iter().filter(|i| f(i)).count();
        println!("held {}, with picture {}, with tip {}, clickable {}", icons.len(), n(&|i| i.icon.is_some()), n(&|i| !i.tip.is_empty()), n(&|i| i.callback != 0));
        assert!(!icons.is_empty());
        assert!(icons.iter().all(|i| i.icon.is_some()));
    }

    /// Live check (run with --ignored): what each look costs, and that one
    /// with kept names finds the same windows as a fresh one. Counts only.
    #[test]
    #[ignore]
    fn live_a_look_costs_little() {
        let explorer = crate::taskbar::explorer::explorer_main_tray().expect("taskbar");
        let mut finder = Finder::default();
        for whose in [Whose::Everyone, Whose::Everyone, Whose::Explorer, Whose::Explorer] {
            let at = std::time::Instant::now();
            let n = finder.missing(explorer, &[], whose).len();
            println!("{whose:?}: {n} held, {:?}", at.elapsed());
        }
        let pids = |mut f: Finder| f.windows().into_iter().map(|w| (w.pid, w.image)).collect::<std::collections::BTreeSet<_>>();
        assert_eq!(pids(finder), pids(Finder::default()));
    }

    /// Live check (run with --ignored): how many of Explorer's own icons
    /// (Bluetooth's among them) it holds now. Counts only.
    #[test]
    #[ignore]
    fn live_explorers_own_icons_held() {
        let explorer = crate::taskbar::explorer::explorer_main_tray().expect("taskbar");
        let settings = super::super::settings::read_settings().unwrap_or_default();
        let own: Vec<_> = settings.iter().filter(|s| s.exe.to_ascii_lowercase().ends_with("\\explorer.exe") && s.uid.is_some()).collect();
        let windows = Finder::default().windows();
        let held: usize = own.iter().map(|s| candidates(s, &windows).iter().filter(|w| s.uid.is_some_and(|u| holds(explorer, w.hwnd, u))).count()).sum();
        println!("Explorer's own icons: known {}, held now {}", own.len(), held);
    }
}
