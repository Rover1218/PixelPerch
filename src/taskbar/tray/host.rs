//! Our `Shell_TrayWnd`: receives the icons apps add and passes every
//! message on to Windows' taskbar.
//!
//! Apps send their icons to the first window of that class. Ours is made
//! topmost so it comes first. It runs on its own thread, so a slow app or a
//! busy Explorer never holds up the bar.

use std::cell::RefCell;
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, mpsc};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{ERROR_CLASS_ALREADY_EXISTS, GetLastError, HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::DataExchange::COPYDATASTRUCT;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::{
    CopyIcon, CreateWindowExW, DefWindowProcW, DestroyIcon, DestroyWindow, DispatchMessageW, FindWindowW, GetMessageW,
    GetPropW, GetWindowThreadProcessId, HICON, HWND_BOTTOM, HWND_TOPMOST, InSendMessage, IsWindow, MSG, PostMessageW, PostQuitMessage, RegisterClassExW, RemovePropW,
    SMTO_ABORTIFHUNG, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, SendMessageTimeoutW, SetPropW, SetWindowPos, TranslateMessage,
    WINDOW_EX_STYLE, WM_CLOSE, WM_COMMAND, WM_COPYDATA, WM_DESTROY, WM_USER, WNDCLASSEXW, WNDPROC, WS_CHILD, WS_EX_TOOLWINDOW,
    WS_EX_TOPMOST, WS_POPUP,
};
use windows::core::{PCWSTR, w};

use super::settings::read_settings;
use super::parse::{NIF_ICON, NIM_ADD, NIM_MODIFY, NIM_SETVERSION, TrayId, TrayMsg, parse_icon_query, parse_tray};
use super::store::{TrayIcon, TrayStore};
use super::held::{self, Finder, Whose};
use super::wide_handle;
use crate::events::{AppEvent, EventSender};
use crate::layout::RectI;
use crate::log;
use crate::taskbar::explorer;

static NEXT_ICON_ID: AtomicU64 = AtomicU64::new(1);

/// An icon's picture: our own copy, destroyed with the last reference.
#[derive(Debug)]
pub struct OwnedIcon {
    handle: isize,
    id: u64,
}

impl OwnedIcon {
    /// Takes over `h`, which must be ours to destroy.
    pub fn new(h: HICON) -> OwnedIcon {
        OwnedIcon { handle: h.0 as isize, id: NEXT_ICON_ID.fetch_add(1, Ordering::Relaxed) }
    }

    pub fn handle(&self) -> HICON {
        HICON(self.handle as *mut _)
    }

    pub fn id(&self) -> u64 {
        self.id
    }
}

impl Drop for OwnedIcon {
    fn drop(&mut self) {
        unsafe {
            let _ = DestroyIcon(self.handle());
        }
    }
}

/// An icon as the bar sees it.
pub type Icon = TrayIcon<Arc<OwnedIcon>>;

/// What the tray thread and the bar share.
struct Shared {
    store: Mutex<TrayStore<Arc<OwnedIcon>>>,
    /// Where each shown icon is on screen, for apps that ask.
    rects: Mutex<Vec<(TrayId, RectI)>>,
    /// Set by `stop`; any other `WM_CLOSE` is not ours to act on.
    stopping: AtomicBool,
    held: HeldThread,
    tx: EventSender,
}

/// Tells the one "tray-held" thread to start over or to end, also while it
/// waits.
#[derive(Default)]
struct HeldThread {
    orders: Mutex<Orders>,
    changed: Condvar,
}

#[derive(Default)]
struct Orders {
    started: bool,
    /// Kept until the next wait, so one that comes during a look isn't lost.
    restart: bool,
    stopping: bool,
}

#[derive(Debug, PartialEq)]
enum Woken {
    Due,
    Restart,
    Stop,
}

impl HeldThread {
    /// Starts the thread with `spawn`, or has the running one start over.
    /// `spawn` runs under the lock and must not wait for the new thread.
    fn start_over(&self, spawn: impl FnOnce() -> std::io::Result<()>) -> std::io::Result<()> {
        let mut orders = lock(&self.orders);
        if orders.stopping {
            return Ok(());
        }
        if orders.started {
            orders.restart = true;
            self.changed.notify_all();
            return Ok(());
        }
        let spawned = spawn();
        // One that couldn't start is tried again the next time.
        orders.started = spawned.is_ok();
        spawned
    }

    /// Doesn't wait for the thread: it may be asking a slow Explorer.
    fn stop(&self) {
        lock(&self.orders).stopping = true;
        self.changed.notify_all();
    }

    fn wait(&self, wait: Duration) -> Woken {
        // A fixed end: a condvar may also wake for no reason.
        let until = Instant::now() + wait;
        let mut orders = lock(&self.orders);
        loop {
            if orders.stopping {
                return Woken::Stop;
            }
            if std::mem::take(&mut orders.restart) {
                return Woken::Restart;
            }
            let left = until.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Woken::Due;
            }
            orders = self.changed.wait_timeout(orders, left).unwrap_or_else(|e| e.into_inner()).0;
        }
    }

    /// Calls `look` after each of the `first` waits (with `None`), then every
    /// `then` with its number from 1, until stopped. Starting over also starts
    /// with a new `S`.
    fn run<S: Default>(&self, first: &[Duration], then: Duration, mut look: impl FnMut(&mut S, Option<u32>)) {
        'over: loop {
            let mut state = S::default();
            let waits = first.iter().map(|w| (*w, None)).chain((1u32..).map(|n| (then, Some(n))));
            for (wait, n) in waits {
                match self.wait(wait) {
                    Woken::Due => look(&mut state, n),
                    Woken::Restart => continue 'over,
                    Woken::Stop => return,
                }
            }
        }
    }
}

thread_local! {
    /// The tray thread's view of `Shared` (its window procedure has no
    /// other way in).
    static SHARED: RefCell<Option<Arc<Shared>>> = const { RefCell::new(None) };
}

/// Running apps get this long to add their icons again before the rest are
/// taken from Windows' taskbar, and then to answer when asked again. Several
/// times: at sign-in everything starts at once, and slowly.
const ADOPT_AFTER: [Duration; 4] = [Duration::from_secs(3), Duration::from_secs(5), Duration::from_secs(15), Duration::from_secs(40)];
/// How often an app that hasn't said where its clicks go is asked after that.
const ASK_AGAIN: u32 = 3;
/// After that, how often the icons only Windows' taskbar is told about are
/// checked: Explorer adds and removes its own (Bluetooth's) without us.
const FOLLOW_EVERY: Duration = Duration::from_secs(5);
/// Every how many of those looks other apps' icons are looked for too: they
/// tell us themselves, so one only Explorer knows is rare, and slow to find.
const EVERYONE: u32 = 6;
/// How long Windows' taskbar gets to answer a passed-on message.
const FORWARD_MS: u32 = 2000;
/// `COPYDATASTRUCT::dwData` of an icon message.
const DATA_ICON: usize = 1;
/// `COPYDATASTRUCT::dwData` of "where is my icon?".
pub(super) const DATA_ICON_RECT: usize = 3;
/// What "where is my icon?" asks: its top-left corner, or its size.
const QUERY_POS: u32 = 1;
pub(super) const QUERY_SIZE: u32 = 2;
/// Registered messages (broadcasts such as TaskbarCreated) start here.
pub(super) const FIRST_REGISTERED: u32 = 0xC000;

/// The running receiver. Dropping it (or `stop`) takes the window down.
pub struct TrayHost {
    hwnd: isize,
    shared: Arc<Shared>,
    thread: Option<JoinHandle<()>>,
}

impl TrayHost {
    /// Starts the tray thread and its window; returns once apps can reach it.
    pub fn start(tx: EventSender) -> Result<TrayHost, String> {
        let shared = Arc::new(Shared {
            store: Mutex::new(TrayStore::default()),
            rects: Mutex::new(Vec::new()),
            stopping: AtomicBool::new(false),
            held: HeldThread::default(),
            tx,
        });
        let (ready_tx, ready_rx) = mpsc::channel::<Result<isize, String>>();
        let theirs = shared.clone();
        let thread = std::thread::Builder::new()
            .name("tray".into())
            .spawn(move || run(theirs, ready_tx))
            .map_err(|e| format!("tray thread: {e}"))?;
        match ready_rx.recv() {
            Ok(Ok(hwnd)) => {
                RUNNING.store(hwnd, Ordering::SeqCst);
                Ok(TrayHost { hwnd, shared, thread: Some(thread) })
            }
            Ok(Err(e)) => {
                let _ = thread.join();
                Err(e)
            }
            Err(_) => {
                let _ = thread.join();
                Err("tray thread ended before it was ready".into())
            }
        }
    }

    /// Takes the window down and ends the thread.
    pub fn stop(self) {
        drop(self);
    }

    pub fn hwnd(&self) -> HWND {
        HWND(self.hwnd as *mut _)
    }

    /// Once running apps have had time to add their icons again, takes the
    /// ones only Windows' taskbar has (see `held`), and asks their apps where
    /// the clicks go. Called again (Explorer restarted), it starts over.
    pub fn adopt_missing_later(&self) {
        let (shared, hwnd) = (self.shared.clone(), self.hwnd);
        let work = move || {
            // Kept across restarts so already-adopted icons keep their snapshot
            // tracking for `refresh_adopted`.
            let mut finder = Finder::default();
            shared.held.run(&ADOPT_AFTER, FOLLOW_EVERY, |asked: &mut Vec<_>, look| {
                let Some(look) = look else {
                    refresh_adopted(&shared, &mut finder);
                    adopt_missing(&shared, &mut finder);
                    ask_silent(&shared, HWND(hwnd as *mut _));
                    return;
                };
                sweep_dead(&shared);
                follow_explorer(&shared, &mut finder, whose_turn(look));
                let silent = lock(&shared.store).silent();
                if still_to_ask(&silent, asked) {
                    ask_silent(&shared, HWND(hwnd as *mut _));
                }
            });
        };
        let spawned = self.shared.held.start_over(|| std::thread::Builder::new().name("tray-held".into()).spawn(work).map(drop));
        if let Err(e) = spawned {
            log::debug(&format!("tray: held icons skipped: {e}"));
        }
    }

    /// Asks the apps of icons that can't be clicked yet once more.
    pub fn ask_silent(&self) {
        ask_silent(&self.shared, self.hwnd());
    }

    /// Whether clicks on this icon have nowhere to go: it was taken from
    /// Windows' taskbar and its app hasn't answered.
    pub fn is_silent(&self, id: TrayId) -> bool {
        lock(&self.shared.store).silent().contains(&id)
    }

    /// Every icon, in the order apps added them.
    pub fn snapshot(&self) -> Vec<Icon> {
        lock(&self.shared.store).icons().to_vec()
    }

    /// Where the icons are on screen now (only those shown).
    pub fn set_rects(&self, rects: Vec<(TrayId, RectI)>) {
        *lock(&self.shared.rects) = rects;
    }

    /// Our window takes the bar's place (apps read it to find the taskbar);
    /// it is never shown.
    pub fn set_frame(&self, r: RectI) {
        unsafe {
            let _ = SetWindowPos(self.hwnd(), None, r.left, r.top, r.width(), r.height(), SWP_NOZORDER | SWP_NOACTIVATE);
        }
    }

    /// Puts ours back in front if Windows' taskbar came above it; whether it
    /// had to.
    pub fn ensure_first(&self) -> bool {
        link_band(self.hwnd());
        come_first(self.hwnd())
    }

    /// Runs `ask` with ours behind Windows' own taskbar, which is then the one
    /// that is asked. A dock's strip has to go there directly: to a window of
    /// the same program Windows sends the question without the place, and its
    /// taskbar then says yes and keeps no room (#410).
    pub fn aside<R>(&self, ask: impl FnOnce() -> R) -> R {
        behind(self.hwnd(), ask)
    }

    /// Drops the icons of a window that is gone; whether there were any.
    pub fn remove_window(&self, hwnd: u32) -> bool {
        lock(&self.shared.store).remove_window(hwnd)
    }

    /// Drops the icons of apps that ended without saying so (Windows'
    /// own taskbar waits for the pointer to find them); whether any went.
    pub fn remove_dead(&self) -> bool {
        remove_dead_in(&self.shared.store)
    }
}

fn remove_dead_in(store: &Mutex<TrayStore<Arc<OwnedIcon>>>) -> bool {
    lock(store).remove_dead(|h| h == 0 || unsafe { IsWindow(Some(HWND(wide_handle(h) as *mut _))) }.as_bool())
}

/// Drops tray icons whose owning window is gone and notifies the bar.
fn sweep_dead(shared: &Shared) {
    if remove_dead_in(&shared.store) {
        shared.tx.send(AppEvent::TrayChanged);
    }
}

impl Drop for TrayHost {
    fn drop(&mut self) {
        self.shared.stopping.store(true, Ordering::SeqCst);
        let _ = RUNNING.compare_exchange(self.hwnd, 0, Ordering::SeqCst, Ordering::SeqCst);
        self.shared.held.stop();
        unsafe {
            let _ = PostMessageW(Some(self.hwnd()), WM_CLOSE, WPARAM(0), LPARAM(0));
        }
        if let Some(t) = self.thread.take() {
            crate::window::keyhook::finish(t);
        }
    }
}

/// A lock that survives a panic elsewhere (the data stays usable).
fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// The window of the receiver that runs, for those outside the dock; 0 for none.
static RUNNING: AtomicIsize = AtomicIsize::new(0);

/// As `TrayHost::aside`, for the island: it asks Windows for room too, and has
/// no way to the dock's receiver (#566). Without one it just asks.
pub fn past_ours<R>(ask: impl FnOnce() -> R) -> R {
    match RUNNING.load(Ordering::SeqCst) {
        0 => ask(),
        hwnd => behind(HWND(hwnd as *mut _), ask),
    }
}

fn behind<R>(hwnd: HWND, ask: impl FnOnce() -> R) -> R {
    unsafe {
        let _ = SetWindowPos(hwnd, Some(HWND_BOTTOM), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
    }
    let answer = ask();
    link_band(hwnd);
    come_first(hwnd);
    answer
}

fn come_first(hwnd: HWND) -> bool {
    let first = unsafe { FindWindowW(w!("Shell_TrayWnd"), PCWSTR::null()) }.ok();
    let behind = first != Some(hwnd);
    if behind {
        bring_to_front(hwnd);
    }
    behind
}

fn bring_to_front(hwnd: HWND) {
    unsafe {
        let _ = SetWindowPos(hwnd, Some(HWND_TOPMOST), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
    }
}

/// Where Windows looks for the part of the taskbar that holds the buttons.
const BAND: PCWSTR = w!("TaskbandHWND");

/// Apps take their windows off the taskbar and put them back through the
/// first `Shell_TrayWnd`. Ours leads them on to Windows' taskbar: without it
/// every such call fails, and a window once taken off never comes back.
fn link_band(hwnd: HWND) {
    let Some(theirs) = explorer::explorer_main_tray() else { return };
    unsafe {
        let band = GetPropW(theirs, BAND);
        if !band.is_invalid()
            && GetPropW(hwnd, BAND) != band
            && let Err(e) = SetPropW(hwnd, BAND, Some(band))
        {
            log::debug(&format!("tray: the taskbar's buttons can't be linked: {e}"));
        }
    }
}

/// The answers go to the first `Shell_TrayWnd`, so ours is put there first.
fn ask_silent(shared: &Shared, hwnd: HWND) {
    let owners: Vec<(u32, String)> = {
        let store = lock(&shared.store);
        let silent = store.silent();
        store.icons().iter().filter(|i| silent.contains(&i.id)).map(|i| (i.hwnd, i.exe.clone())).collect()
    };
    if !owners.is_empty() {
        log::debug(&format!("tray: asking about {} icon(s) that can't be clicked", owners.len()));
        come_first(hwnd);
        held::ask_again(&owners);
    }
}

/// Whether one of the `silent` icons is still to be asked about, which then
/// counts in `asked`. What an app says about its icon is several messages, and
/// any of them can go to Windows' taskbar; but some never answer.
fn still_to_ask(silent: &[TrayId], asked: &mut Vec<(TrayId, u32)>) -> bool {
    asked.retain(|(id, _)| silent.contains(id));
    for id in silent {
        if !asked.iter().any(|(a, _)| a == id) {
            asked.push((*id, 0));
        }
    }
    let due = asked.iter().any(|(_, n)| *n < ASK_AGAIN);
    if due {
        asked.iter_mut().for_each(|(_, n)| *n += 1);
    }
    due
}

/// Drops the taken icons Explorer let go of and takes any new ones.
fn follow_explorer(shared: &Shared, finder: &mut Finder, whose: Whose) {
    let Some(explorer) = explorer::explorer_main_tray() else { return };
    // Asked outside the lock: Explorer may be slow.
    let adopted = lock(&shared.store).adopted();
    if whose == Whose::Everyone || !adopted.is_empty() {
        finder.look(explorer);
    }
    let gone: Vec<TrayId> = adopted.into_iter().filter(|i| finder.let_go(explorer, *i)).map(|(id, ..)| id).collect();
    if !gone.is_empty() && lock(&shared.store).drop_adopted(&gone) {
        log::debug(&format!("tray: {} icon(s) Windows' taskbar let go of", gone.len()));
        shared.tx.send(AppEvent::TrayChanged);
    }
    refresh_adopted(shared, finder);
    adopt_from(shared, explorer, finder, whose);
}

/// Re-reads saved `IconSnapshot` / `InitialTooltip` values for adopted icons
/// that have not received a live `NIM_ICON` yet.
fn refresh_adopted(shared: &Shared, finder: &mut Finder) {
    let snapshot_ids = lock(&shared.store).snapshot_backed();
    let updates = finder.refresh(&snapshot_ids);
    if updates.is_empty() {
        return;
    }
    let refreshed = {
        let mut store = lock(&shared.store);
        updates.into_iter().filter(|(id, icon, tip)| store.refresh_adopted(*id, icon.clone(), tip.clone())).count()
    };
    if refreshed > 0 {
        log::debug(&format!("tray: {refreshed} adopted icon(s) refreshed from Windows' taskbar"));
        shared.tx.send(AppEvent::TrayChanged);
    }
}

/// Whose icons a look for new ones is about.
fn whose_turn(look: u32) -> Whose {
    if look.is_multiple_of(EVERYONE) { Whose::Everyone } else { Whose::Explorer }
}

fn adopt_missing(shared: &Shared, finder: &mut Finder) {
    if let Some(tray) = explorer::explorer_main_tray() {
        finder.look(tray);
        adopt_from(shared, tray, finder, Whose::Everyone);
    }
}

/// Takes the icons only Explorer holds; how many.
fn adopt_from(shared: &Shared, explorer: HWND, finder: &mut Finder, whose: Whose) -> usize {
    // Not under the lock: Explorer may be slow, and apps may be adding.
    let known: Vec<held::Known> = lock(&shared.store).icons().iter().map(|i| (i.id, i.hwnd, i.uid)).collect();
    let found = finder.missing(explorer, &known, whose);
    let added = found.into_iter().filter(|i| lock(&shared.store).adopt(i.clone())).count();
    if added > 0 {
        log::debug(&format!("tray: {added} icon(s) taken from Windows' taskbar"));
        shared.tx.send(AppEvent::TrayChanged);
    }
    if whose == Whose::Everyone {
        fill_blank(shared, finder);
    }
    added
}

/// Icons that came without a picture get the one Windows keeps of them: at
/// sign-in it may not have been saved yet when an icon was taken, and an app
/// seldom sends its picture twice (WhatsApp's slot stayed empty).
fn fill_blank(shared: &Shared, finder: &Finder) {
    let blank = lock(&shared.store).blank();
    let pictures = finder.pictures(&blank);
    let filled = pictures.into_iter().filter(|(id, p)| lock(&shared.store).fill(*id, p.clone())).count();
    if filled > 0 {
        log::debug(&format!("tray: {filled} empty icon(s) given Windows' picture"));
        shared.tx.send(AppEvent::TrayChanged);
    }
}

/// The tray thread: our windows, then their messages until `stop`.
fn run(shared: Arc<Shared>, ready: mpsc::Sender<Result<isize, String>>) {
    SHARED.with_borrow_mut(|s| *s = Some(shared));
    let hwnd = match create_windows() {
        Ok(h) => h,
        Err(e) => {
            let _ = ready.send(Err(e));
            return;
        }
    };
    link_band(hwnd);
    bring_to_front(hwnd);
    let _ = ready.send(Ok(hwnd.0 as isize));
    let mut msg = MSG::default();
    unsafe {
        while GetMessageW(&mut msg, None, 0, 0).0 > 0 {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
    SHARED.with_borrow_mut(|s| *s = None);
}

fn register(class: PCWSTR, proc: WNDPROC) -> Result<(), String> {
    let instance = unsafe { GetModuleHandleW(None) }.map_err(|e| e.to_string())?;
    let wc = WNDCLASSEXW {
        cbSize: size_of::<WNDCLASSEXW>() as u32,
        lpfnWndProc: proc,
        hInstance: instance.into(),
        lpszClassName: class,
        ..Default::default()
    };
    // A second start in the same run finds the class already there.
    if unsafe { RegisterClassExW(&wc) } == 0 {
        let e = unsafe { GetLastError() };
        if e != ERROR_CLASS_ALREADY_EXISTS {
            return Err(format!("tray class: {e:?}"));
        }
    }
    Ok(())
}

/// `Shell_TrayWnd` (a never-shown topmost tool window) and the
/// `TrayNotifyWnd` child some apps look for inside it.
fn create_windows() -> Result<HWND, String> {
    register(w!("Shell_TrayWnd"), Some(tray_proc))?;
    register(w!("TrayNotifyWnd"), Some(plain_proc))?;
    let instance = unsafe { GetModuleHandleW(None) }.map_err(|e| e.to_string())?;
    let ex = WS_EX_TOOLWINDOW | WS_EX_TOPMOST;
    let hwnd = unsafe { CreateWindowExW(ex, w!("Shell_TrayWnd"), w!(""), WS_POPUP, 0, 0, 0, 0, None, None, Some(instance.into()), None) }
        .map_err(|e| format!("tray window: {e}"))?;
    let child = unsafe {
        CreateWindowExW(WINDOW_EX_STYLE(0), w!("TrayNotifyWnd"), w!(""), WS_CHILD, 0, 0, 0, 0, Some(hwnd), None, Some(instance.into()), None)
    };
    if let Err(e) = child {
        log::debug(&format!("tray: TrayNotifyWnd failed: {e}"));
    }
    Ok(hwnd)
}

unsafe extern "system" fn plain_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe { DefWindowProcW(hwnd, msg, wp, lp) }
}

unsafe extern "system" fn tray_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_COPYDATA => on_copydata(wp, lp),
        WM_CLOSE => {
            if SHARED.with_borrow(|s| s.as_ref().is_some_and(|s| s.stopping.load(Ordering::SeqCst))) {
                unsafe {
                    let _ = DestroyWindow(hwnd);
                }
            }
            LRESULT(0)
        }
        WM_DESTROY => {
            unsafe {
                let _ = RemovePropW(hwnd, BAND);
                PostQuitMessage(0);
            }
            LRESULT(0)
        }
        // Explorer's own messages. Registered ones are broadcasts, which
        // reach Explorer by themselves.
        m if m == WM_COMMAND || (WM_USER..FIRST_REGISTERED).contains(&m) => {
            if unsafe { InSendMessage() }.as_bool() {
                forward(m, wp, lp)
            } else {
                post_on(m, wp, lp);
                LRESULT(0)
            }
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wp, lp) },
    }
}

fn on_copydata(wp: WPARAM, lp: LPARAM) -> LRESULT {
    if lp.0 == 0 {
        return LRESULT(0);
    }
    // SAFETY: WM_COPYDATA's lParam is a COPYDATASTRUCT for the whole call.
    let cds = unsafe { &*(lp.0 as *const COPYDATASTRUCT) };
    let bytes: &[u8] = if cds.lpData.is_null() || cds.cbData == 0 {
        &[]
    } else {
        // SAFETY: lpData holds cbData bytes for the whole call.
        unsafe { std::slice::from_raw_parts(cds.lpData as *const u8, cds.cbData as usize) }
    };
    match cds.dwData {
        DATA_ICON => match parse_tray(bytes) {
            Some(m) => on_icon(&m, wp, lp),
            None => forward(WM_COPYDATA, wp, lp),
        },
        DATA_ICON_RECT => {
            let Some((what, id)) = parse_icon_query(bytes) else { return LRESULT(0) };
            let rect = SHARED.with_borrow(|s| s.as_ref().and_then(|s| lock(&s.rects).iter().find(|(i, _)| *i == id).map(|(_, r)| *r)));
            LRESULT(rect_answer(what, rect))
        }
        // App bars and anything else are Windows' taskbar's business.
        _ => forward(WM_COPYDATA, wp, lp),
    }
}

/// One `Shell_NotifyIcon` call: kept for our bar, then passed on so
/// Windows' taskbar keeps the same icons.
fn on_icon(m: &TrayMsg, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let icon = if m.flags & NIF_ICON != 0 && m.icon != 0 { copy_icon(m.icon) } else { None };
    let m = &with_usable_picture(m, icon.is_some());
    let exe = if m.op == NIM_ADD { exe_of(m.hwnd) } else { String::new() };
    let from_toolbars = !crate::winver::is_11();
    let applied = SHARED.with_borrow(|s| {
        let mut store = lock(&s.as_ref()?.store);
        if from_toolbars {
            store.learn_guid(m);
        }
        Some(store.apply(m, icon.clone(), &exe))
    });
    let Some((mut accepted, mut changed)) = applied else {
        return forward(WM_COPYDATA, wp, lp);
    };
    let answer = forward(WM_COPYDATA, wp, lp);
    if !accepted && m.op == NIM_SETVERSION {
        // Of an icon only Windows' taskbar knows.
        accepted = answer.0 != 0;
    }
    if !accepted && m.op == NIM_MODIFY && answer.0 != 0 {
        let exe = exe_of_icon(m);
        // One that says only its GUID can't be told from those taken from
        // Windows 10's taskbar, where the next look finds it anyway.
        let unclear = from_toolbars && m.hwnd == 0;
        let taken = !unclear && SHARED.with_borrow(|s| s.as_ref().is_some_and(|s| lock(&s.store).take_missed(m, icon, &exe)));
        (accepted, changed) = (true, taken);
    }
    if changed {
        SHARED.with_borrow(|s| s.iter().for_each(|s| s.tx.send(AppEvent::TrayChanged)));
    }
    LRESULT(accepted as isize)
}

/// `m` without its new picture when that couldn't be copied: the icon then
/// keeps the one it has, rather than going blank.
fn with_usable_picture(m: &TrayMsg, copied: bool) -> TrayMsg {
    let failed = m.flags & NIF_ICON != 0 && m.icon != 0 && !copied;
    TrayMsg { flags: if failed { m.flags & !NIF_ICON } else { m.flags }, ..m.clone() }
}

fn copy_icon(v: u32) -> Option<Arc<OwnedIcon>> {
    match unsafe { CopyIcon(HICON(wide_handle(v) as *mut _)) } {
        Ok(copy) => Some(Arc::new(OwnedIcon::new(copy))),
        Err(e) => {
            log::debug(&format!("tray: CopyIcon failed for handle {v:#x}: {e}"));
            None
        }
    }
}

/// The program of the icon `m` is about. A change may name its GUID alone
/// (WhatsApp's do): then Windows' settings know the program.
fn exe_of_icon(m: &TrayMsg) -> String {
    let exe = exe_of(m.hwnd);
    match m.guid {
        Some(g) if exe.is_empty() => read_settings().unwrap_or_default().into_iter().find(|s| s.guid == Some(g)).map(|s| s.exe).unwrap_or_default(),
        _ => exe,
    }
}

/// The program of the window an icon belongs to.
fn exe_of(hwnd: u32) -> String {
    let mut pid = 0u32;
    unsafe { GetWindowThreadProcessId(HWND(wide_handle(hwnd) as *mut _), Some(&mut pid)) };
    if pid == 0 {
        return String::new();
    }
    crate::taskmgr::sys::exe_path(pid).unwrap_or_default()
}

/// Sends a message on to Windows' taskbar and returns its answer (0 when
/// Explorer isn't there or doesn't answer in time).
fn forward(msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let Some(tray) = explorer::explorer_main_tray() else { return LRESULT(0) };
    let mut result = 0usize;
    let ok = unsafe { SendMessageTimeoutW(tray, msg, wp, lp, SMTO_ABORTIFHUNG, FORWARD_MS, Some(&mut result)) };
    if ok.0 == 0 { LRESULT(0) } else { LRESULT(result as isize) }
}

/// Posts a message on to Windows' taskbar (it was posted to us).
fn post_on(msg: u32, wp: WPARAM, lp: LPARAM) {
    if let Some(tray) = explorer::explorer_main_tray() {
        unsafe {
            let _ = PostMessageW(Some(tray), msg, wp, lp);
        }
    }
}

/// The answer to "where is my icon?": its corner or its size packed as two
/// 16-bit halves, 0 when we don't show it.
pub fn rect_answer(what: u32, rect: Option<RectI>) -> isize {
    let pack = |lo: i32, hi: i32| ((lo as u16 as u32) | ((hi as u16 as u32) << 16)) as isize;
    match (what, rect) {
        (QUERY_POS, Some(r)) => pack(r.left, r.top),
        (QUERY_SIZE, Some(r)) => pack(r.width(), r.height()),
        _ => 0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn explorers_own_icons_are_looked_for_each_time_the_rest_twice_a_minute() {
        let turns: Vec<Whose> = (1..=12).map(whose_turn).collect();
        assert_eq!(turns.iter().filter(|t| **t == Whose::Everyone).count(), 2);
        assert_eq!((turns[0], turns[5], turns[11]), (Whose::Explorer, Whose::Everyone, Whose::Everyone));
        assert_eq!(FOLLOW_EVERY * EVERYONE, Duration::from_secs(30));
    }

    #[test]
    fn an_app_that_never_answers_is_asked_only_a_few_times() {
        let (a, b) = (TrayId::Window(1, 1), TrayId::Guid(2));
        let mut asked = Vec::new();
        assert!(!still_to_ask(&[], &mut asked));
        let times = (0..10).filter(|_| still_to_ask(&[a], &mut asked)).count();
        assert_eq!(times, ASK_AGAIN as usize);
        assert!(still_to_ask(&[a, b], &mut asked), "a new one is asked about");
        // It answered, and later went silent again.
        assert!(!still_to_ask(&[], &mut asked) && still_to_ask(&[a], &mut asked));
    }

    /// Far longer than a test may take: only a wake-up gets past it.
    const LONG: Duration = Duration::from_secs(3600);
    const SOON: Duration = Duration::from_secs(10);

    /// Runs `held` on a thread. Each look is reported (how many since it last
    /// started over, and its number) and then lasts until `go` is sent to.
    fn run_held(held: &Arc<HeldThread>, first: [Duration; 2], then: Duration) -> (mpsc::Receiver<(u32, Option<u32>)>, mpsc::Sender<()>) {
        let (looks_tx, looks) = mpsc::channel();
        let (go, going) = mpsc::channel();
        let theirs = held.clone();
        let work = move || {
            theirs.run(&first, then, |count: &mut u32, n| {
                *count += 1;
                let _ = looks_tx.send((*count, n));
                let _ = going.recv();
            });
        };
        held.start_over(|| std::thread::Builder::new().spawn(work).map(drop)).unwrap();
        (looks, go)
    }

    fn never_spawned() -> std::io::Result<()> {
        panic!("a second thread")
    }

    #[test]
    fn held_icons_are_looked_for_on_one_thread_only() {
        let held = HeldThread::default();
        assert!(held.start_over(|| Err(std::io::Error::other("no thread"))).is_err());
        let mut spawns = 0;
        for _ in 0..5 {
            held.start_over(|| {
                spawns += 1;
                Ok(())
            })
            .unwrap();
        }
        assert_eq!(spawns, 1, "tried again after a failure, then never twice");
    }

    #[test]
    fn starting_over_wakes_a_waiting_thread() {
        let held = Arc::new(HeldThread::default());
        let (looks, go) = run_held(&held, [Duration::ZERO, LONG], LONG);
        for _ in 0..3 {
            assert_eq!(looks.recv_timeout(SOON), Ok((1, None)));
            go.send(()).unwrap();
            // Time to fall asleep; it must start over without it too.
            std::thread::sleep(Duration::from_millis(20));
            held.start_over(never_spawned).unwrap();
        }
        assert_eq!(looks.recv_timeout(SOON), Ok((1, None)));
        held.stop();
        go.send(()).unwrap();
        assert_eq!(looks.recv_timeout(SOON), Err(mpsc::RecvTimeoutError::Disconnected));
    }

    #[test]
    fn starting_over_during_a_look_is_not_lost() {
        let held = Arc::new(HeldThread::default());
        let (looks, go) = run_held(&held, [Duration::ZERO; 2], Duration::ZERO);
        let next = || looks.recv_timeout(SOON).unwrap();
        // Once among the first looks, and once among those that follow.
        assert_eq!(next(), (1, None));
        held.start_over(never_spawned).unwrap();
        for _ in 0..2 {
            for look in [(1, None), (2, None), (3, Some(1)), (4, Some(2))] {
                go.send(()).unwrap();
                assert_eq!(next(), look);
            }
            held.start_over(never_spawned).unwrap();
        }
        held.stop();
        go.send(()).unwrap();
        assert_eq!(looks.recv_timeout(SOON), Err(mpsc::RecvTimeoutError::Disconnected));
    }

    #[test]
    fn stopping_ends_a_waiting_thread_for_good() {
        let held = Arc::new(HeldThread::default());
        let (looks, _go) = run_held(&held, [LONG; 2], LONG);
        std::thread::sleep(Duration::from_millis(20));
        held.stop();
        assert_eq!(looks.recv_timeout(SOON), Err(mpsc::RecvTimeoutError::Disconnected));
        held.start_over(never_spawned).unwrap();
        let unused = HeldThread::default();
        unused.stop();
        unused.start_over(never_spawned).unwrap();
    }

    #[test]
    fn waking_for_no_reason_changes_no_wait() {
        let held = HeldThread::default();
        let (wait, done) = (Duration::from_millis(60), AtomicBool::new(false));
        let (ready_tx, ready_rx) = mpsc::channel();
        std::thread::scope(|s| {
            s.spawn(|| {
                let _ = ready_tx.send(());
                let began = Instant::now();
                while !done.load(Ordering::SeqCst) && began.elapsed() < SOON {
                    held.changed.notify_all();
                    std::thread::sleep(Duration::from_millis(5));
                }
            });
            ready_rx.recv_timeout(SOON).unwrap();
            let began = Instant::now();
            assert_eq!(held.wait(wait), Woken::Due);
            let took = began.elapsed();
            done.store(true, Ordering::SeqCst);
            assert!(took >= wait && took < SOON, "{took:?}");
        });
    }

    #[test]
    fn a_picture_that_cannot_be_copied_leaves_the_old_one() {
        let m = TrayMsg { flags: NIF_ICON | 4, icon: 9, ..TrayMsg::default() };
        assert_eq!(with_usable_picture(&m, true), m);
        assert_eq!(with_usable_picture(&m, false).flags, 4);
        // An app may take its picture away on purpose.
        let none = TrayMsg { icon: 0, ..m };
        assert_eq!(with_usable_picture(&none, false), none);
    }

    #[test]
    fn an_icon_rect_is_answered_as_corner_then_size() {
        let r = RectI { left: -40, top: 1000, right: -10, bottom: 1032 };
        assert_eq!(rect_answer(QUERY_POS, Some(r)), ((-40i32 as u16 as u32) | (1000 << 16)) as isize);
        assert_eq!(rect_answer(QUERY_SIZE, Some(r)), (30 | (32 << 16)) as isize);
        assert_eq!(rect_answer(QUERY_POS, None), 0);
        assert_eq!(rect_answer(7, Some(r)), 0);
    }

    /// Live check (run with --ignored): running apps re-add their icons to
    /// us when asked, as when Explorer restarts. Counts only.
    #[test]
    #[ignore]
    fn live_running_apps_add_their_icons() {
        use windows::Win32::UI::WindowsAndMessaging::{HWND_BROADCAST, RegisterWindowMessageW};
        let (tx, _rx) = EventSender::new(HWND::default());
        let host = TrayHost::start(tx).expect("tray host");
        host.ensure_first();
        unsafe {
            let created = RegisterWindowMessageW(w!("TaskbarCreated"));
            let _ = PostMessageW(Some(HWND_BROADCAST), created, WPARAM(0), LPARAM(0));
        }
        std::thread::sleep(std::time::Duration::from_secs(3));
        let icons = host.snapshot();
        host.stop();
        let settings = super::super::settings::read_settings();
        let count = |f: &dyn Fn(&Icon) -> bool| icons.iter().filter(|i| f(i)).count();
        println!(
            "icons {}, with picture {}, with tip {}, with program {}, with callback {}, hidden {}, guid {}, promoted {}",
            icons.len(),
            count(&|i| i.icon.is_some()),
            count(&|i| !i.tip.is_empty()),
            count(&|i| !i.exe.is_empty()),
            count(&|i| i.callback != 0),
            count(&|i| i.hidden),
            count(&|i| matches!(i.id, TrayId::Guid(_))),
            count(&|i| super::super::settings::is_promoted(settings.as_deref(), match i.id { TrayId::Guid(g) => Some(g), _ => None }, i.uid, &i.exe)),
        );
        assert!(!icons.is_empty());
    }

    /// Live check (run with --ignored): at sign-in apps may add their icons
    /// while Windows' taskbar is in front, so we only take them over, with no
    /// way to click them. Asked again, their apps tell us. Counts only.
    #[test]
    #[ignore]
    fn live_icons_we_only_took_over_can_be_clicked_after_asking() {
        use windows::Win32::UI::WindowsAndMessaging::{FindWindowExW, GetShellWindow};
        let (tx, _rx) = EventSender::new(HWND::default());
        let host = TrayHost::start(tx).expect("tray host");
        // Explorer's own, also while the app runs with its dock.
        let pid_of = |h: HWND| {
            let mut pid = 0u32;
            unsafe { GetWindowThreadProcessId(h, Some(&mut pid)) };
            pid
        };
        let shell = pid_of(unsafe { GetShellWindow() });
        let mut tray = None;
        while let Ok(h) = unsafe { FindWindowExW(None, tray, w!("Shell_TrayWnd"), None) } {
            tray = Some(h);
            if pid_of(h) == shell {
                break;
            }
        }
        adopt_from(&host.shared, tray.expect("Windows' taskbar"), &mut Finder::default(), Whose::Everyone);
        let (all, before) = (host.snapshot().len(), lock(&host.shared.store).silent().len());
        host.ask_silent();
        std::thread::sleep(Duration::from_secs(3));
        let after = lock(&host.shared.store).silent().len();
        host.stop();
        println!("icons {all}, not clickable: {before} before asking, {after} after");
        assert!(before > 0 && after < before);
    }

    /// Live check (run with --ignored): beside our receiver the strip along
    /// the top is only kept when Windows' own taskbar is the one asked (#566).
    /// Maximised windows move down for a moment.
    #[test]
    #[ignore = "moves maximised windows"]
    fn live_the_island_keeps_its_room_beside_ours() {
        use crate::taskbar::{appbar, geometry::Side};
        use windows::Win32::UI::WindowsAndMessaging::{CreateWindowExW, DestroyWindow, WINDOW_EX_STYLE, WS_POPUP};
        let screen = crate::monitors::cursor_monitor().expect("a screen").rect;
        let top = || {
            std::thread::sleep(std::time::Duration::from_millis(400));
            crate::monitors::work_area(screen).expect("its work area").top - screen.top
        };
        let before = top();
        let strip = RectI { bottom: screen.top + before + 40, ..screen };
        let (tx, _rx) = EventSender::new(HWND::default());
        let host = TrayHost::start(tx).expect("tray host");
        host.ensure_first();
        let window = || unsafe { CreateWindowExW(WINDOW_EX_STYLE(0), w!("STATIC"), w!(""), WS_POPUP, 0, 0, 1, 1, None, None, None, None) }.expect("a window");
        let (plain, past) = (window(), window());
        appbar::apply(plain, Side::Top, None, Some(strip));
        let asked_ours = top() - before;
        appbar::remove(plain);
        past_ours(|| appbar::apply(past, Side::Top, None, Some(strip)));
        let asked_windows = top() - before;
        past_ours(|| appbar::remove(past));
        let after = top() - before;
        host.stop();
        unsafe {
            let _ = DestroyWindow(plain);
            let _ = DestroyWindow(past);
        }
        println!("room kept: {asked_ours} px as before, {asked_windows} px past ours, {after} px at the end");
        assert_eq!((asked_windows, after), (40, 0));
    }

    /// Live check (run with --ignored): an app asking where its icon is
    /// (Shell_NotifyIconGetRect) reaches our window and gets our rect back.
    /// Everything else in that moment is passed on to Windows' taskbar.
    #[test]
    #[ignore]
    fn live_icon_rect_query_reaches_us() {
        use windows::Win32::Foundation::RECT;
        use windows::Win32::UI::Shell::{NOTIFYICONIDENTIFIER, Shell_NotifyIconGetRect};
        let (tx, _rx) = EventSender::new(HWND::default());
        let host = TrayHost::start(tx).expect("tray host");
        let me = host.hwnd();
        let r = RectI { left: 11, top: 22, right: 43, bottom: 54 };
        host.set_rects(vec![(TrayId::Window(me.0 as isize as u32, 7), r)]);
        host.ensure_first();
        let nii = NOTIFYICONIDENTIFIER { cbSize: size_of::<NOTIFYICONIDENTIFIER>() as u32, hWnd: me, uID: 7, ..Default::default() };
        let got = unsafe { Shell_NotifyIconGetRect(&nii) };
        host.stop();
        assert_eq!(got.ok(), Some(RECT { left: 11, top: 22, right: 43, bottom: 54 }));
    }
}
