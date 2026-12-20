//! Media sessions from Windows' media controls (GSMTC): every app that shows
//! up in the Windows volume flyout — browser tabs, Spotify, media players.
//!
//! All WinRT work happens on threadpool/MTA threads; the UI thread only gets
//! `AppEvent::Media` snapshots and calls `act` for buttons (non-blocking).

mod audio;
mod caption;

use std::sync::{Arc, Mutex, Weak, mpsc};
use std::time::{Duration, Instant};

use windows::Foundation::TypedEventHandler;
use windows::Media::Control::{
    GlobalSystemMediaTransportControlsSession as Session,
    GlobalSystemMediaTransportControlsSessionManager as Manager,
    GlobalSystemMediaTransportControlsSessionMediaProperties as Properties,
    GlobalSystemMediaTransportControlsSessionPlaybackStatus as Status,
};
use windows::Storage::Streams::DataReader;
use windows::Win32::System::SystemInformation::{GetSystemTimeAsFileTime, GetTickCount64};
use windows::core::Result;

use super::timeline::{ART_RETRIES, SessionState, art_retry_due, choose_art, pick_session, prefer};
use super::{MediaSnapshot, MusicAction};
use crate::events::{AppEvent, EventSender};
use crate::log;

/// The player the island follows (`music.player`, #27); "" = the usual rule.
static PLAYER: Mutex<String> = Mutex::new(String::new());
/// Every player that had a session since PixelPerch started, for Settings.
static SEEN: Mutex<Vec<Player>> = Mutex::new(Vec::new());

struct Player {
    id: String,
    name: Option<String>,
    exe: Option<String>,
}

/// Chromium-based desktop players can publish an opaque Start menu id.
/// Resolve it once on the media thread. Keep the id for session selection.
fn remember(id: &str) {
    if id.is_empty() || SEEN.lock().is_ok_and(|s| s.iter().any(|p| p.id.eq_ignore_ascii_case(id))) {
        return;
    }
    let player = resolve_player(id, crate::taskbar::icons::shell_name, crate::taskbar::pins::program_of_app);
    if let Ok(mut seen) = SEEN.lock() && !seen.iter().any(|p| p.id.eq_ignore_ascii_case(id)) {
        seen.push(player);
    }
}

fn resolve_player(id: &str, name: impl FnOnce(&str) -> Option<String>, program: impl FnOnce(&str) -> Option<String>) -> Player {
    let mut player = Player { id: id.into(), name: None, exe: None };
    if let Some((prefix, suffix)) = id.split_once('.')
        && prefix.eq_ignore_ascii_case("chromium")
        && !suffix.is_empty() && suffix.bytes().all(|b| b.is_ascii_alphanumeric())
        && crate::taskbar::pins::valid_app_id(id)
    {
        player.name = name(&format!(r"shell:AppsFolder\{id}")).filter(|n| !n.eq_ignore_ascii_case(id));
        player.exe = program(id).and_then(|path| {
            let path = std::path::Path::new(&path);
            if !path.extension()?.eq_ignore_ascii_case("exe") {
                return None;
            }
            path.file_name()?.to_str().map(str::to_owned)
        });
        if player.name.is_none() && let Some(exe) = &player.exe {
            player.name = std::path::Path::new(exe).file_stem().map(|s| s.to_string_lossy().into_owned());
        }
    }
    player
}

pub(super) fn chromium_player(id: &str) -> (Option<String>, Option<String>) {
    SEEN.lock().ok().and_then(|s| s.iter().find(|p| p.id.eq_ignore_ascii_case(id))
        .map(|p| (p.name.clone(), p.exe.clone()))).unwrap_or_default()
}
/// The running service, so a new choice shows at once.
static LIVE: Mutex<Option<Weak<Shared>>> = Mutex::new(None);

/// Follows `player` from now on ("" = the one playing).
pub fn set_player(player: &str) {
    let changed = PLAYER.lock().is_ok_and(|mut p| {
        let changed = *p != player;
        *p = player.to_string();
        changed
    });
    let live = LIVE.lock().ok().and_then(|l| l.clone());
    if let (true, Some(weak)) = (changed, live) {
        wake(&weak, Signal::Change);
    }
}

/// The players seen with music since PixelPerch started, oldest first.
pub fn players_seen() -> Vec<String> {
    SEEN.lock().map(|s| s.iter().map(|p| p.id.clone()).collect()).unwrap_or_default()
}

/// Largest thumbnail we read (bytes); art is small, this guards odd sources.
const MAX_ART_BYTES: u32 = 4 * 1024 * 1024;
const TICKS_PER_MS: i64 = 10_000;

struct Tracked {
    session: Session,
    id: String,
    playing: bool,
    last_active_ms: u64,
    tokens: [i64; 3],
}

#[derive(Default)]
struct State {
    sessions: Vec<Tracked>,
    watch: Option<audio::Watch>,
    active: Option<bool>,
    edge: Option<(bool, u64)>,
    last_sent: Option<MediaSnapshot>,
    /// Dropping this token cancels the previous track's cover and retries.
    cover: Arc<()>,
}

pub(crate) fn spotify(id: &str) -> bool {
    id.to_ascii_lowercase().contains("spotify") || chromium_player(id).1.is_some_and(|e| e.eq_ignore_ascii_case("spotify.exe"))
}

fn set_playing(s: &mut MediaSnapshot, playing: bool, now: u64) {
    s.position_ms = super::timeline::estimate_position(s, now);
    s.updated_at_ms = now;
    s.playing = playing;
}

// Only override Windows briefly after an actual local stream transition.
// An idle Spotify process alone says nothing about remote playback.
const STREAM_GRACE_MS: u64 = 12_000;

fn reconcile(s: &mut MediaSnapshot, old: Option<&MediaSnapshot>, edge: Option<(bool, u64)>, now: u64) {
    let Some((playing, at)) = edge else { return };
    if now.saturating_sub(at) >= STREAM_GRACE_MS { return; }
    if let Some(prev) = old.filter(|p| same_track(p, s) && p.playing == playing && s.updated_at_ms < at) {
        s.position_ms = prev.position_ms;
        s.updated_at_ms = prev.updated_at_ms;
        s.playing = playing;
    } else if s.updated_at_ms < at && playing {
        s.updated_at_ms = at;
        s.playing = true;
    } else if s.playing != playing {
        set_playing(s, playing, now);
    }
}

enum Signal {
    CaptionIdle(bool),
    Seek(u64),
    Audio,
    Streams,
    Device,
    Change,
    Timeline,
    Cover(Weak<()>, Arc<Vec<u8>>),
}

/// Windows can signal a track change before its title or playback state
/// is readable. Check again briefly even if no second event arrives.
const RECHECK_MS: [u64; 3] = [100, 300, 800];
const ART_RETRY_MS: u64 = 700;

/// Timeline and cover events must neither postpone nor consume a recheck.
#[derive(Default)]
struct Rechecks {
    next: Option<Instant>,
    index: usize,
}

impl Rechecks {
    fn start(&mut self, now: Instant) {
        self.index = 0;
        self.next = Some(now + Duration::from_millis(RECHECK_MS[0]));
    }

    fn take_due(&mut self, now: Instant) -> bool {
        if !self.next.is_some_and(|at| now >= at) {
            return false;
        }
        self.index += 1;
        self.next = RECHECK_MS.get(self.index).map(|ms| now + Duration::from_millis(*ms));
        true
    }
}

/// The session buttons act on, kept apart so the UI never waits on `State`.
#[derive(Default)]
struct Shown {
    session: Option<Session>,
    start_ticks: i64,
    duration_ms: u64,
}

struct Shared {
    tx: EventSender,
    wake: mpsc::Sender<Signal>,
    shown: Mutex<Shown>,
}

pub struct MusicService {
    shared: Arc<Shared>,
    caption: Option<caption::Watch>,
}

fn now_ms() -> u64 {
    unsafe { GetTickCount64() }
}

/// Converts a WinRT DateTime (100 ns since 1601, same as FILETIME) to tick ms.
fn datetime_to_tick_ms(universal: i64) -> u64 {
    let ft = unsafe { GetSystemTimeAsFileTime() };
    let now_ft = ((ft.dwHighDateTime as i64) << 32) | ft.dwLowDateTime as i64;
    let now = now_ms();
    if universal <= 0 || universal > now_ft {
        return now;
    }
    now.saturating_sub(((now_ft - universal) / TICKS_PER_MS) as u64)
}

impl MusicService {
    pub fn start(tx: EventSender) -> Self {
        let (wake, rx) = mpsc::channel();
        let shared = Arc::new(Shared { tx, wake, shown: Mutex::new(Shown::default()) });
        let weak = Arc::downgrade(&shared);
        if let Ok(mut live) = LIVE.lock() {
            *live = Some(weak.clone());
        }
        crate::net::spawn("music", move || {
            if let Err(e) = run(&weak, rx) {
                log::debug(&format!("media sessions unavailable: {e}"));
            }
        });
        MusicService { shared, caption: None }
    }

    pub(super) fn watch_caption(&mut self, id: Option<&str>) {
        if !id.is_some_and(spotify) {
            self.caption = None;
        } else if !self.caption.as_ref().is_some_and(caption::Watch::valid) {
            self.caption = None;
            self.caption = caption::Watch::new(Arc::downgrade(&self.shared));
        }
    }

    pub(super) fn device_changed(&self) {
        let _ = self.shared.wake.send(Signal::Device);
    }

    /// Sends a button press to the shown session. Never blocks the caller.
    pub fn act(&self, a: MusicAction, seek_until: Option<u64>) -> bool {
        let Ok(shown) = self.shared.shown.lock() else { return false };
        let Some(s) = &shown.session else { return false };
        let r = match a {
            MusicAction::PlayPause => s.TryTogglePlayPauseAsync().map(drop),
            MusicAction::Next => s.TrySkipNextAsync().map(drop),
            MusicAction::Prev => s.TrySkipPreviousAsync().map(drop),
            MusicAction::Seek(f) => {
                let ms = (f.clamp(0.0, 1.0) as f64 * shown.duration_ms as f64) as i64;
                s.TryChangePlaybackPositionAsync(shown.start_ticks + ms * TICKS_PER_MS).map(drop)
            }
        };
        if let Err(e) = r {
            log::debug(&format!("media action failed: {e}"));
            return false;
        }
        if let Some(until) = seek_until {
            let _ = self.shared.wake.send(Signal::Seek(until));
        }
        true
    }
}

fn wake(weak: &Weak<Shared>, signal: Signal) {
    if let Some(shared) = weak.upgrade() {
        let _ = shared.wake.send(signal);
    }
}

/// Callbacks only signal. One reader coalesces bursts, publishes in order
/// and sleeps until the next event once the short rechecks are over.
fn run(weak: &Weak<Shared>, rx: mpsc::Receiver<Signal>) -> Result<()> {
    let manager = Manager::RequestAsync()?.join()?;
    let w = weak.clone();
    let sessions = manager.SessionsChanged(&TypedEventHandler::new(move |_, _| {
        wake(&w, Signal::Change);
        Ok(())
    }))?;
    let w = weak.clone();
    let current = manager.CurrentSessionChanged(&TypedEventHandler::new(move |_, _| {
        wake(&w, Signal::Change);
        Ok(())
    }))?;
    let mut st = State::default();
    let mut rechecks = Rechecks::default();
    let mut signal = Signal::Change;
    let mut seek_until = None;
    let mut confirm_pause = None;
    loop {
        let Some(shared) = weak.upgrade() else { break };
        if st.edge.is_some_and(|(_, at)| now_ms().saturating_sub(at) >= STREAM_GRACE_MS) {
            st.edge = None;
        }
        let mut change = false;
        let mut timeline = false;
        let mut cover = None;
        let mut audio = false;
        let mut idle = None;
        let mut streams = false;
        for event in std::iter::once(signal).chain(rx.try_iter()) {
            match event {
                Signal::Seek(until) => {
                    seek_until = Some(until);
                    change = true;
                }
                Signal::Device => {
                    st.watch = None;
                    st.active = None;
                    st.edge = None;
                    change = true;
                }
                Signal::CaptionIdle(value) => idle = Some(value),
                Signal::Audio => audio = true,
                Signal::Streams => streams = true,
                Signal::Change => change = true,
                Signal::Timeline => timeline = true,
                Signal::Cover(token, art) if token.strong_count() != 0 => cover = Some((token, art)),
                Signal::Cover(..) => {}
            }
        }
        let mut transition = None;
        let verify = confirm_pause.is_some_and(|at| Instant::now() >= at);
        if (audio || streams || verify || idle.is_some()) && let Some(watch) = &mut st.watch {
            if streams { let _ = watch.rescan(); }
            let active = watch.active();
            if active != st.active {
                if active == Some(true) || st.active == Some(true) {
                    transition = Some(active == Some(true));
                }
                st.active = active;
            }
            if active != Some(true) {
                confirm_pause = None;
            } else if idle == Some(true) && st.last_sent.as_ref().is_some_and(|s| s.playing && spotify(&s.app_id)) {
                // Don't wait for the audio tail. If the stream stays active
                // (a title reset or rapid resume), correct the hint once.
                transition = Some(false);
                confirm_pause = Some(Instant::now() + Duration::from_millis(500));
            } else if confirm_pause.is_some() && (verify || idle == Some(false)) {
                transition = Some(true);
                confirm_pause = None;
            }
        } else if st.watch.is_none() {
            confirm_pause = None;
        }
        if let Some(playing) = transition {
            let now = now_ms();
            st.edge = Some((playing, now));
            if let Some(s) = st.last_sent.as_mut().filter(|s| spotify(&s.app_id) && s.playing != playing) {
                set_playing(s, playing, now);
                shared.tx.send(AppEvent::Media(Some(s.clone())));
            }
            change = true;
        }
        if change {
            rechecks.start(Instant::now());
        }
        let due = rechecks.take_due(Instant::now());
        // A rejected seek may leave the raw timeline unchanged. Publish it
        // once more when the optimistic position expires, even while paused.
        let verify_seek = seek_until.is_some_and(|until| now_ms() >= until);
        if verify_seek { seek_until = None; }
        if change || timeline || due || verify_seek {
            let settled = rechecks.next.is_none();
            let ready = refresh(&manager, &mut st, &shared, settled, verify_seek);
            // A timeline event can also be the first sign of a new track.
            // Retry a failed read, but never restart from the last retry.
            if !ready && settled && !due {
                rechecks.start(Instant::now());
            }
        }
        if let Some(art) = cover.filter(|(token, _)| token.strong_count() != 0).map(|(_, art)| art)
            && let Some(snap) = &mut st.last_sent
        {
            snap.art = Some(art);
            shared.tx.send(AppEvent::Media(Some(snap.clone())));
        }
        drop(shared);
        let expiry = st.edge.map(|(_, at)| Instant::now() + Duration::from_millis((at + STREAM_GRACE_MS).saturating_sub(now_ms())));
        let verify = seek_until.map(|until| Instant::now() + Duration::from_millis(until.saturating_sub(now_ms())));
        signal = match rechecks.next.into_iter().chain(expiry).chain(verify).chain(confirm_pause).min() {
            Some(at) => match rx.recv_timeout(at.saturating_duration_since(Instant::now())) {
                Ok(event) => event,
                Err(mpsc::RecvTimeoutError::Timeout) => Signal::Timeline,
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
            },
            None => match rx.recv() {
                Ok(event) => event,
                Err(_) => break,
            },
        };
    }
    for t in &st.sessions {
        unsubscribe(t);
    }
    let _ = manager.RemoveSessionsChanged(sessions);
    let _ = manager.RemoveCurrentSessionChanged(current);
    Ok(())
}

fn subscribe(session: &Session, weak: &Weak<Shared>) -> [i64; 3] {
    let mk = |timeline| {
        let w = weak.clone();
        move || wake(&w, if timeline { Signal::Timeline } else { Signal::Change })
    };
    let a = mk(false);
    let b = mk(false);
    let c = mk(true);
    [
        session.MediaPropertiesChanged(&TypedEventHandler::new(move |_, _| {
            a();
            Ok(())
        })),
        session.PlaybackInfoChanged(&TypedEventHandler::new(move |_, _| {
            b();
            Ok(())
        })),
        session.TimelinePropertiesChanged(&TypedEventHandler::new(move |_, _| {
            c();
            Ok(())
        })),
    ]
    .map(|r| r.unwrap_or(0))
}

fn unsubscribe(t: &Tracked) {
    let [a, b, c] = t.tokens;
    let _ = t.session.RemoveMediaPropertiesChanged(a);
    let _ = t.session.RemovePlaybackInfoChanged(b);
    let _ = t.session.RemoveTimelinePropertiesChanged(c);
}

/// Re-reads all sessions, picks one, and sends a snapshot if anything changed.
/// False means the player has not supplied all its properties yet.
fn refresh(manager: &Manager, st: &mut State, shared: &Arc<Shared>, settled: bool, verify_seek: bool) -> bool {
    let weak = Arc::downgrade(shared);
    let now = now_ms();

    // Sync the tracked list with the manager's sessions.
    let Ok(list) = manager.GetSessions() else { return false };
    let list: Vec<Session> = list.into_iter().collect();
    let mut kept = Vec::with_capacity(list.len());
    let mut old = std::mem::take(&mut st.sessions);
    for s in list {
        let t = match old.iter().position(|t| t.session == s) {
            Some(i) => old.swap_remove(i),
            None => Tracked {
                id: String::new(),
                tokens: subscribe(&s, &weak),
                session: s,
                playing: false,
                last_active_ms: now,
            },
        };
        kept.push(t);
    }
    for gone in &old {
        unsubscribe(gone);
    }
    let mut ready = true;
    for t in &mut kept {
        if t.id.is_empty() {
            t.id = t.session.SourceAppUserModelId().map(|h| h.to_string_lossy()).unwrap_or_default();
            remember(&t.id);
        }
    }
    if kept.iter().any(|t| spotify(&t.id)) {
        if st.watch.is_none() {
            st.watch = audio::Watch::new(weak.clone()).ok();
            st.active = st.watch.as_ref().and_then(audio::Watch::active);
        }
    } else {
        st.watch = None;
        st.active = None;
        st.edge = None;
    }
    for t in &mut kept {
        let Ok(status) = t.session.GetPlaybackInfo().and_then(|p| p.PlaybackStatus()) else {
            // A failed lookup is not a pause.
            ready = false;
            continue;
        };
        let playing = st.edge.filter(|(_, at)| now.saturating_sub(*at) < STREAM_GRACE_MS && spotify(&t.id))
            .map_or(status == Status::Playing, |(active, _)| active);
        if playing && !t.playing {
            t.last_active_ms = now;
        }
        t.playing = playing;
    }
    st.sessions = kept;

    let current = manager.GetCurrentSession().ok().and_then(|s| st.sessions.iter().position(|t| t.session == s));
    let current_id = current.map(|i| st.sessions[i].id.clone());
    let states: Vec<SessionState> = st
        .sessions
        .iter()
        .map(|t| SessionState { id: t.id.clone(), playing: t.playing, last_active_ms: t.last_active_ms })
        .collect();
    // Prefer exactly Windows' current session object when ids repeat (browser tabs).
    let player = PLAYER.lock().map(|p| p.clone()).unwrap_or_default();
    let pick = prefer(&states, &player).or_else(|| {
        pick_session(&states, current_id.as_deref()).map(|i| if !states[i].playing && current.is_some() { current.unwrap_or(i) } else { i })
    });

    let Some(i) = pick else {
        // A replacement session can briefly leave the list empty.
        if settled && st.last_sent.take().is_some() {
            st.cover = Arc::new(());
            if let Ok(mut shown) = shared.shown.lock() {
                *shown = Shown::default();
            }
            shared.tx.send(AppEvent::Media(None));
        }
        return true;
    };
    let t = &st.sessions[i];
    let Some((mut snap, start_ticks, props)) = snapshot(t) else { return false };
    if spotify(&snap.app_id) {
        reconcile(&mut snap, st.last_sent.as_ref(), st.edge, now);
    }
    if !settled && snap.title.is_empty() && st.last_sent.is_some() {
        return false;
    }
    ready &= !snap.title.is_empty() && !snap.app_id.is_empty();
    if let Ok(mut shown) = shared.shown.lock() {
        *shown = Shown { session: Some(t.session.clone()), start_ticks, duration_ms: snap.duration_ms };
    }
    let same = st.last_sent.as_ref().is_some_and(|old| same_track(old, &snap));
    let previous = st.last_sent.as_ref().and_then(|s| s.art.clone());
    if same {
        snap.art = previous.clone();
    }
    if verify_seek || st.last_sent.as_ref() != Some(&snap) {
        st.last_sent = Some(snap.clone());
        shared.tx.send(AppEvent::Media(Some(snap)));
    }
    if !same {
        st.cover = Arc::new(());
        fetch_cover(weak, Arc::downgrade(&st.cover), t.session.clone(), props, previous);
    }
    ready
}

pub(super) fn same_track(a: &MediaSnapshot, b: &MediaSnapshot) -> bool {
    a.app_id == b.app_id && a.title == b.title && a.artist == b.artist && a.album == b.album
}

/// A slow thumbnail must never delay the title, controls or next song.
fn fetch_cover(weak: Weak<Shared>, token: Weak<()>, session: Session, mut props: Properties, previous: Option<Arc<Vec<u8>>>) {
    crate::net::spawn("music-art", move || {
        for attempt in 0..=ART_RETRIES {
            if attempt > 0 {
                std::thread::sleep(Duration::from_millis(ART_RETRY_MS));
            }
            if token.strong_count() == 0 || weak.strong_count() == 0 {
                return;
            }
            if attempt > 0 {
                let Ok(next) = session.TryGetMediaPropertiesAsync().and_then(|op| op.join()) else { continue };
                if next.Title().ok() != props.Title().ok() || next.Artist().ok() != props.Artist().ok() {
                    return;
                }
                props = next;
            }
            let read = read_thumbnail(&props).map(Arc::new);
            if let Some(art) = choose_art(read, None, previous.as_ref(), !art_retry_due(attempt)) {
                wake(&weak, Signal::Cover(token, art));
                return;
            }
        }
    });
}

/// Apple Music for Windows puts "Artist — Album" in the artist and leaves
/// the album empty, which hides the song from the lyrics search. Only spaced
/// em or en dashes split it, so a name like "AC-DC" stays whole.
const APPLE_MUSIC_ID: &str = "applemusic";
const APPLE_SEPARATORS: [&str; 2] = [" \u{2014} ", " \u{2013} "];

/// The artist and album, told apart when the app ran them together.
fn artist_and_album(app_id: &str, artist: &str, album: &str) -> (String, String) {
    let whole = (artist.to_string(), album.to_string());
    if !album.is_empty() || !app_id.to_ascii_lowercase().contains(APPLE_MUSIC_ID) {
        return whole;
    }
    APPLE_SEPARATORS
        .iter()
        .find_map(|sep| artist.split_once(sep))
        .map(|(a, b)| (a.trim().to_string(), b.trim().to_string()))
        .filter(|(a, _)| !a.is_empty())
        .unwrap_or(whole)
}

/// Extracts (position_ms, duration_ms, start_ticks) from GSMTC timeline ticks,
/// falling back to MinSeekTime/MaxSeekTime when a player leaves EndTime at 0.
fn parse_timeline(start: i64, end: i64, min_seek: i64, max_seek: i64, pos: i64) -> (u64, u64, i64) {
    let (origin, finish) = if end > start {
        (start, end)
    } else if max_seek > min_seek {
        (min_seek, max_seek)
    } else if max_seek > 0 {
        (0, max_seek)
    } else {
        (start, end)
    };
    let pos_ms = ((pos - origin).max(0) / TICKS_PER_MS) as u64;
    let dur_ms = ((finish - origin).max(0) / TICKS_PER_MS) as u64;
    (pos_ms, dur_ms, origin)
}

fn snapshot(t: &Tracked) -> Option<(MediaSnapshot, i64, Properties)> {
    let props = t.session.TryGetMediaPropertiesAsync().ok()?.join().ok()?;
    let title = props.Title().map(|h| h.to_string_lossy()).unwrap_or_default();
    let artist = props.Artist().map(|h| h.to_string_lossy()).unwrap_or_default();
    let album = props.AlbumTitle().map(|h| h.to_string_lossy()).unwrap_or_default();
    let (artist, album) = artist_and_album(&t.id, &artist, &album);
    let info = t.session.GetPlaybackInfo().ok();
    let raw_rate = info.as_ref().and_then(|p| p.PlaybackRate().ok()).and_then(|r| r.Value().ok()).unwrap_or(1.0);
    let rate = if raw_rate.is_finite() && raw_rate > 0.0 { raw_rate } else { 1.0 };
    let (position_ms, duration_ms, start_ticks, updated_at_ms) = match t.session.GetTimelineProperties() {
        Ok(tl) => {
            let start = tl.StartTime().map(|d| d.duration).unwrap_or(0);
            let end = tl.EndTime().map(|d| d.duration).unwrap_or(0);
            let min_seek = tl.MinSeekTime().map(|d| d.duration).unwrap_or(0);
            let max_seek = tl.MaxSeekTime().map(|d| d.duration).unwrap_or(0);
            let pos = tl.Position().map(|d| d.duration).unwrap_or(0);
            let upd = tl.LastUpdatedTime().map(|d| d.universal_time).unwrap_or(0);
            let (pos_ms, dur_ms, origin) = parse_timeline(start, end, min_seek, max_seek, pos);
            (pos_ms, dur_ms, origin, datetime_to_tick_ms(upd))
        }
        Err(_) => (0, 0, 0, now_ms()),
    };
    let playing = t.playing;
    let app_id = t.id.clone();

    Some((
        MediaSnapshot {
            app_id,
            title,
            artist,
            album,
            playing,
            position_ms,
            duration_ms,
            updated_at_ms,
            rate,
            art: None,
        },
        start_ticks,
        props,
    ))
}

fn read_thumbnail(props: &Properties) -> Option<Vec<u8>> {
    let stream = props.Thumbnail().ok()?.OpenReadAsync().ok()?.join().ok()?;
    let size = stream.Size().ok()?;
    if size == 0 || size > MAX_ART_BYTES as u64 {
        return None;
    }
    let reader = DataReader::CreateDataReader(&stream.GetInputStreamAt(0).ok()?).ok()?;
    let n = reader.LoadAsync(size as u32).ok()?.join().ok()?;
    let mut buf = vec![0u8; n as usize];
    reader.ReadBytes(&mut buf).ok()?;
    Some(buf)
}

#[cfg(test)]
mod tests {
    use super::*;

    const APPLE: &str = "AppleInc.AppleMusicWin_nzyj5cx40ttqa!App";

    #[test]
    fn an_opaque_player_id_resolves_through_start_and_keeps_its_session_id() {
        let id = "Chromium.ABC123";
        let player = resolve_player(id, |path| {
            assert_eq!(path, r"shell:AppsFolder\Chromium.ABC123");
            Some("Spotify".into())
        }, |_| Some(r"C:\Music\Spotify.exe".into()));
        assert_eq!(player.id, id);
        assert_eq!(player.name.as_deref(), Some("Spotify"));
        assert_eq!(player.exe.as_deref(), Some("Spotify.exe"));
        let other = resolve_player("chromium.XYZ", |_| None, |_| Some(r"C:\Music\Other.exe".into()));
        assert_eq!(other.name.as_deref(), Some("Other"));
        let bad = resolve_player(r"Chromium.X\Y", |_| panic!(), |_| panic!());
        assert!(bad.name.is_none());
    }

    #[test]
    fn rechecks_survive_early_cover_events_and_stop_after_the_last_look() {
        let mut retry = Rechecks::default();
        let mut now = Instant::now();
        retry.start(now);
        for delay in RECHECK_MS {
            assert!(!retry.take_due(now + Duration::from_millis(delay - 1)));
            now += Duration::from_millis(delay);
            assert!(retry.take_due(now));
        }
        assert!(retry.next.is_none());
        assert!(!retry.take_due(now + Duration::from_secs(30)));
    }

    #[test]
    fn a_new_source_or_album_cannot_inherit_the_previous_cover() {
        let a = MediaSnapshot { app_id: "one".into(), title: "Same".into(), ..Default::default() };
        assert!(same_track(&a, &MediaSnapshot { playing: true, ..a.clone() }));
        assert!(!same_track(&a, &MediaSnapshot { app_id: "two".into(), ..a.clone() }));
        assert!(!same_track(&a, &MediaSnapshot { album: "Live".into(), ..a.clone() }));
    }

    #[test]
    fn late_playback_info_cannot_rewind_a_pause_or_resume() {
        let stale = MediaSnapshot { playing: true, position_ms: 2000, updated_at_ms: 1000, rate: 1.0, ..Default::default() };
        let mut paused = stale.clone();
        set_playing(&mut paused, false, 1500);
        assert_eq!(paused.position_ms, 2500);
        let mut next = stale.clone();
        reconcile(&mut next, Some(&paused), Some((false, 1500)), 3000);
        assert_eq!(next, paused);
        let mut resumed = paused.clone();
        set_playing(&mut resumed, true, 4000);
        reconcile(&mut next, Some(&resumed), Some((true, 4000)), 6000);
        assert_eq!(super::super::timeline::estimate_position(&next, 6000), 4500);
        let mut expired = stale.clone();
        reconcile(&mut expired, Some(&paused), Some((false, 1500)), 1500 + STREAM_GRACE_MS);
        assert_eq!(expired, stale);
    }

    #[test]
    #[ignore = "toggles desktop Spotify twice and restores the initial state"]
    fn live_spotify_toggle_latency() {
        unsafe { windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED).ok().unwrap(); }
        let id = std::env::var("NP_SPOTIFY_ID").unwrap();
        set_player(&id);
        let (tx, rx) = EventSender::new(Default::default());
        let mut service = MusicService::start(tx);
        // As in the UI, wait for the media reader to resolve opaque IDs.
        let first = rx.recv_timeout(Duration::from_secs(5)).expect("first media snapshot");
        let AppEvent::Media(Some(snap)) = first else { panic!("no media snapshot") };
        service.watch_caption(Some(&snap.app_id));
        eprintln!("Caption hook active={}", service.caption.is_some());
        std::thread::sleep(Duration::from_secs(1));
        let session = service.shared.shown.lock().unwrap().session.clone().expect("no player");
        assert!(session.SourceAppUserModelId().unwrap().to_string_lossy().eq_ignore_ascii_case(&id));
        let playing = || session.GetPlaybackInfo().unwrap().PlaybackStatus().unwrap() == Status::Playing;
        let original = playing();
        let mut fast = true;
        eprintln!("Initially playing={original}");
        for want in [!original, original] {
            rx.try_iter().for_each(drop);
            let start = Instant::now();
            let action = if want { session.TryPlayAsync() } else { session.TryPauseAsync() };
            let _action = action.unwrap();
            eprintln!("requested after {}ms", start.elapsed().as_millis());
            let mut raw = false;
            let mut observed = false;
            while start.elapsed() < Duration::from_secs(11) {
                use windows::Win32::UI::WindowsAndMessaging::{MSG, PeekMessageW, PM_NOREMOVE};
                unsafe { let _ = PeekMessageW(&mut MSG::default(), None, 0, 0, PM_NOREMOVE); }
                if !raw && playing() == want {
                    raw = true;
                    eprintln!("GSMTC playing={want} after {}ms", start.elapsed().as_millis());
                }
                for event in rx.try_iter() {
                    if let AppEvent::Media(Some(s)) = event && s.playing == want && !observed {
                        eprintln!("Island playing={want} after {}ms", start.elapsed().as_millis());
                        fast &= start.elapsed() < Duration::from_secs(1);
                        observed = true;
                    }
                }
                if raw && observed { break; }
                std::thread::sleep(Duration::from_millis(10));
            }
            fast &= observed;
            std::thread::sleep(Duration::from_millis(1500));
        }
        assert_eq!(playing(), original);
        assert!(fast, "Spotify transitions should arrive within a second");
    }

    #[test]
    #[ignore = "reads the running desktop Spotify session, without controlling playback"]
    fn live_spotify_reports_its_title_before_its_cover() {
        let id = std::env::var("NP_SPOTIFY_ID").unwrap();
        set_player(&id);
        let (tx, rx) = EventSender::new(Default::default());
        let start = Instant::now();
        let _service = MusicService::start(tx);
        let mut title = false;
        while start.elapsed() < Duration::from_secs(5) {
            let Ok(AppEvent::Media(Some(s))) = rx.recv_timeout(Duration::from_secs(1)) else { continue };
            if !s.app_id.eq_ignore_ascii_case(&id) || s.title.is_empty() {
                continue;
            }
            if !title {
                assert!(s.art.is_none());
                assert_eq!(crate::music::panel::app_name(&id), "Spotify");
                assert!(spotify(&id));
                assert!(chromium_player(&id).1.is_some_and(|p| p.eq_ignore_ascii_case("Spotify.exe")));
                eprintln!("Title ready after {} ms", start.elapsed().as_millis());
                title = true;
            }
            if s.art.is_some() {
                eprintln!("Cover ready after {} ms", start.elapsed().as_millis());
                break;
            }
        }
        assert!(title, "no desktop Spotify track available");
    }

    #[test]
    fn timeline_falls_back_to_seek_bounds_when_end_time_is_zero() {
        assert_eq!(parse_timeline(0, 0, 0, 180_000 * TICKS_PER_MS, 45_000 * TICKS_PER_MS), (45_000, 180_000, 0));
        assert_eq!(parse_timeline(10 * TICKS_PER_MS, 100 * TICKS_PER_MS, 0, 0, 40 * TICKS_PER_MS), (30, 90, 10 * TICKS_PER_MS));
        assert_eq!(parse_timeline(0, 0, 0, 0, 0), (0, 0, 0));
    }

    #[test]
    fn apple_music_artist_and_album_are_told_apart() {
        // Apple Music for Windows sends "Artist — Album" as the artist and
        // leaves the album empty.
        let got = artist_and_album(APPLE, "Queen \u{2014} A Night at the Opera", "");
        assert_eq!(got, ("Queen".to_string(), "A Night at the Opera".to_string()));
        let got = artist_and_album(APPLE, "Queen \u{2013} Jazz", "");
        assert_eq!(got, ("Queen".to_string(), "Jazz".to_string()));
    }

    #[test]
    fn other_artists_and_apps_are_left_as_they_are() {
        let keep = |id: &str, a: &str, b: &str| artist_and_album(id, a, b) == (a.to_string(), b.to_string());
        assert!(keep(APPLE, "AC-DC", ""));
        assert!(keep(APPLE, "Queen \u{2014} Live", "Live Killers"));
        assert!(keep("Spotify.exe", "Queen \u{2014} Jazz", ""));
    }
}
