//! Media sessions from Windows' media controls (GSMTC): every app that shows
//! up in the Windows volume flyout — browser tabs, Spotify, media players.
//!
//! All WinRT work happens on threadpool/MTA threads; the UI thread only gets
//! `AppEvent::Media` snapshots and calls `act` for buttons (non-blocking).

use std::sync::{Arc, Mutex, Weak};

use windows::Foundation::TypedEventHandler;
use windows::Media::Control::{
    GlobalSystemMediaTransportControlsSession as Session,
    GlobalSystemMediaTransportControlsSessionManager as Manager,
    GlobalSystemMediaTransportControlsSessionPlaybackStatus as Status,
};
use windows::Storage::Streams::DataReader;
use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx};
use windows::Win32::System::SystemInformation::{GetSystemTimeAsFileTime, GetTickCount64};
use windows::core::Result;

use super::timeline::{ART_RETRIES, SessionState, art_retry_due, choose_art, pick_session, prefer};
use super::{MediaSnapshot, MusicAction};
use crate::events::{AppEvent, EventSender};
use crate::log;

/// The player the island follows (`music.player`, #27); "" = the usual rule.
static PLAYER: Mutex<String> = Mutex::new(String::new());
/// Every player that had a session since PixelPerch started, for Settings.
static SEEN: Mutex<Vec<String>> = Mutex::new(Vec::new());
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
        let spawned = std::thread::Builder::new().name("music-pick".into()).spawn(move || {
            unsafe {
                let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            }
            refresh(&weak);
        });
        if let Err(e) = spawned {
            log::debug(&format!("music: {e}"));
        }
    }
}

/// The players seen with music since PixelPerch started, oldest first.
pub fn players_seen() -> Vec<String> {
    SEEN.lock().map(|s| s.clone()).unwrap_or_default()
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
    manager: Option<Manager>,
    sessions: Vec<Tracked>,
    /// The track the picture is for.
    art_key: Option<(String, String)>,
    art: Option<Arc<Vec<u8>>>,
    /// The last track's picture: a browser gives it a little longer.
    art_before: Option<Arc<Vec<u8>>>,
    /// Late-art lookups made for this track, and whether one is on its way.
    art_tries: u8,
    art_pending: bool,
    /// Track for which we already attempted an online cover fallback.
    art_web_key: Option<(String, String)>,
    last_sent: Option<Option<MediaSnapshot>>,
}

/// Wait between looks for art that arrives after the title.
const ART_RETRY_MS: u64 = 700;

/// The session buttons act on, kept apart so the UI never waits on `State`.
#[derive(Default)]
struct Shown {
    session: Option<Session>,
    start_ticks: i64,
    duration_ms: u64,
}

struct Shared {
    tx: EventSender,
    state: Mutex<State>,
    shown: Mutex<Shown>,
}

pub struct MusicService {
    shared: Arc<Shared>,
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
        let shared = Arc::new(Shared { tx, state: Mutex::new(State::default()), shown: Mutex::new(Shown::default()) });
        let weak = Arc::downgrade(&shared);
        if let Ok(mut live) = LIVE.lock() {
            *live = Some(weak.clone());
        }
        let spawned = std::thread::Builder::new().name("music".into()).spawn(move || {
            unsafe {
                let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            }
            if let Err(e) = init(&weak) {
                log::debug(&format!("media sessions unavailable: {e}"));
            }
        });
        if let Err(e) = spawned {
            log::debug(&format!("music thread failed: {e}"));
        }
        MusicService { shared }
    }

    /// Sends a button press to the shown session. Never blocks the caller.
    pub fn act(&self, a: MusicAction) {
        let Ok(shown) = self.shared.shown.lock() else { return };
        let Some(s) = &shown.session else { return };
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
        }
    }
}

impl Drop for MusicService {
    fn drop(&mut self) {
        if let Ok(mut st) = self.shared.state.lock() {
            for t in st.sessions.drain(..) {
                unsubscribe(&t);
            }
            if let Some(m) = st.manager.take() {
                drop(m);
            }
        }
    }
}

fn init(weak: &Weak<Shared>) -> Result<()> {
    let manager = Manager::RequestAsync()?.join()?;
    let w = weak.clone();
    manager.SessionsChanged(&TypedEventHandler::new(move |_, _| {
        refresh(&w);
        Ok(())
    }))?;
    let w = weak.clone();
    manager.CurrentSessionChanged(&TypedEventHandler::new(move |_, _| {
        refresh(&w);
        Ok(())
    }))?;
    if let Some(shared) = weak.upgrade() {
        if let Ok(mut st) = shared.state.lock() {
            st.manager = Some(manager);
        }
    }
    refresh(weak);
    Ok(())
}

fn subscribe(session: &Session, weak: &Weak<Shared>) -> [i64; 3] {
    let mk = || {
        let w = weak.clone();
        move || refresh(&w)
    };
    let a = mk();
    let b = mk();
    let c = mk();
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

fn is_playing(s: &Session) -> bool {
    s.GetPlaybackInfo().and_then(|p| p.PlaybackStatus()).map(|st| st == Status::Playing).unwrap_or(false)
}

/// Re-reads all sessions, picks one, and sends a snapshot if anything changed.
fn refresh(weak: &Weak<Shared>) {
    let Some(shared) = weak.upgrade() else { return };
    let Ok(mut st) = shared.state.lock() else { return };
    let Some(manager) = st.manager.clone() else { return };
    let now = now_ms();

    // Sync the tracked list with the manager's sessions.
    let list: Vec<Session> = manager.GetSessions().map(|v| v.into_iter().collect()).unwrap_or_default();
    let mut kept = Vec::with_capacity(list.len());
    let mut old = std::mem::take(&mut st.sessions);
    for s in list {
        let t = match old.iter().position(|t| t.session == s) {
            Some(i) => old.swap_remove(i),
            None => Tracked {
                id: s.SourceAppUserModelId().map(|h| h.to_string_lossy()).unwrap_or_default(),
                tokens: subscribe(&s, weak),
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
    for t in &mut kept {
        let playing = is_playing(&t.session);
        if playing && !t.playing {
            t.last_active_ms = now;
        }
        t.playing = playing;
    }
    st.sessions = kept;
    if let Ok(mut seen) = SEEN.lock() {
        for t in &st.sessions {
            if !t.id.is_empty() && !seen.iter().any(|s| s.eq_ignore_ascii_case(&t.id)) {
                seen.push(t.id.clone());
            }
        }
    }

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

    let snap = pick.and_then(|i| snapshot(&mut st, i));
    if let Ok(mut shown) = shared.shown.lock() {
        *shown = match (&snap, pick) {
            (Some(s), Some(i)) => Shown {
                session: Some(st.sessions[i].session.clone()),
                start_ticks: st.sessions[i]
                    .session
                    .GetTimelineProperties()
                    .and_then(|t| t.StartTime())
                    .map(|t| t.duration)
                    .unwrap_or(0),
                duration_ms: s.duration_ms,
            },
            _ => Shown::default(),
        };
    }
    let retry = snap.is_some() && wants_art_retry(&mut st);
    // If SMTC gave no thumbnail after retries (e.g. MusicBee external art),
    // fetch cover art once in the background via iTunes Search.
    let web_fallback = snap.as_ref().and_then(|s| {
        if s.art.is_none() && !retry && !st.art_pending && !s.title.is_empty() {
            let key = (s.title.clone(), s.artist.clone());
            if st.art_web_key.as_ref() != Some(&key) {
                st.art_web_key = Some(key.clone());
                return Some((key, s.album.clone()));
            }
        }
        None
    });
    let changed = st.last_sent.as_ref() != Some(&snap);
    if changed {
        st.last_sent = Some(snap.clone());
    }
    drop(st);
    if changed {
        shared.tx.send(AppEvent::Media(snap));
    }
    if let Some((key, album)) = web_fallback {
        let w = weak.clone();
        crate::net::spawn("music-art-web", move || {
            if let Some(bytes) = fetch_web_art(&key.0, &key.1, &album) {
                let art = Arc::new(bytes);
                if let Some(shared) = w.upgrade() {
                    let updated = if let Ok(mut st) = shared.state.lock() {
                        if st.art_key.as_ref() == Some(&key) && st.art.is_none() {
                            st.art = Some(art.clone());
                            if let Some(Some(ref mut s)) = st.last_sent {
                                s.art = Some(art);
                                Some(s.clone())
                            } else {
                                None
                            }
                        } else {
                            None
                        }
                    } else {
                        None
                    };
                    if let Some(s) = updated {
                        shared.tx.send(AppEvent::Media(Some(s)));
                    }
                }
            }
        });
    }
    if retry {
        let w = weak.clone();
        let spawned = std::thread::Builder::new().name("music-art".into()).spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(ART_RETRY_MS));
            unsafe {
                let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            }
            if let Some(shared) = w.upgrade()
                && let Ok(mut st) = shared.state.lock()
            {
                st.art_pending = false;
            }
            refresh(&w);
        });
        if let Err(e) = spawned {
            log::debug(&format!("art retry thread failed: {e}"));
            if let Ok(mut st) = shared.state.lock() {
                st.art_pending = false;
            }
        }
    }
}

/// Counts a late-art lookup for the shown track, one at a time.
fn wants_art_retry(st: &mut State) -> bool {
    let due = !st.art_pending && art_retry_due(st.art_tries);
    if due {
        st.art_tries += 1;
        st.art_pending = true;
    }
    due
}

fn snapshot(st: &mut State, i: usize) -> Option<MediaSnapshot> {
    let t = &st.sessions[i];
    let props = t.session.TryGetMediaPropertiesAsync().ok()?.join().ok()?;
    let title = props.Title().map(|h| h.to_string_lossy()).unwrap_or_default();
    let artist = props.Artist().map(|h| h.to_string_lossy()).unwrap_or_default();
    let album = props.AlbumTitle().map(|h| h.to_string_lossy()).unwrap_or_default();
    let info = t.session.GetPlaybackInfo().ok();
    let rate = info.as_ref().and_then(|p| p.PlaybackRate().ok()).and_then(|r| r.Value().ok()).unwrap_or(1.0);
    let (position_ms, duration_ms, updated_at_ms) = match t.session.GetTimelineProperties() {
        Ok(tl) => {
            let start = tl.StartTime().map(|d| d.duration).unwrap_or(0);
            let end = tl.EndTime().map(|d| d.duration).unwrap_or(0);
            let pos = tl.Position().map(|d| d.duration).unwrap_or(0);
            let upd = tl.LastUpdatedTime().map(|d| d.universal_time).unwrap_or(0);
            (
                ((pos - start).max(0) / TICKS_PER_MS) as u64,
                ((end - start).max(0) / TICKS_PER_MS) as u64,
                datetime_to_tick_ms(upd),
            )
        }
        Err(_) => (0, 0, now_ms()),
    };
    let playing = t.playing;
    let app_id = t.id.clone();

    let key = (title.clone(), artist.clone());
    if st.art_key.as_ref() != Some(&key) {
        st.art_before = st.art.take().or(st.art_before.take());
        st.art_key = Some(key);
        st.art_tries = 0;
    }
    // Apps often send the title first and the thumbnail a moment later, so
    // it is read again until the last late look.
    if st.art_tries <= ART_RETRIES {
        let settled = st.art_tries == ART_RETRIES && !st.art_pending;
        let read = read_thumbnail(&props).map(Arc::new);
        st.art = choose_art(read, st.art.take(), st.art_before.as_ref(), settled);
        if settled {
            st.art_tries += 1;
        }
    }
    Some(MediaSnapshot {
        app_id,
        title,
        artist,
        album,
        playing,
        position_ms,
        duration_ms,
        updated_at_ms,
        rate,
        art: st.art.clone(),
    })
}

fn read_thumbnail(props: &windows::Media::Control::GlobalSystemMediaTransportControlsSessionMediaProperties) -> Option<Vec<u8>> {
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

/// Fallback album art lookup via the public iTunes Search API when a player
/// (such as MusicBee with external covers) does not send an SMTC thumbnail.
fn fetch_web_art(title: &str, artist: &str, album: &str) -> Option<Vec<u8>> {
    let net = crate::net::Net::new().ok()?;
    let queries = [
        if artist.is_empty() { title.to_string() } else { format!("{artist} {title}") },
        if !album.is_empty() && !artist.is_empty() { format!("{artist} {album}") } else { String::new() },
    ];
    for q in queries {
        if q.is_empty() {
            continue;
        }
        let url = format!("https://itunes.apple.com/search?term={}&entity=song&limit=1", crate::net::url_encode(&q));
        let Some(json) = net.json(&url).ok().flatten() else { continue };
        let Some(art_url) = json
            .get("results")
            .and_then(|r| r.as_array())
            .and_then(|a| a.first())
            .and_then(|item| item.get("artworkUrl100"))
            .and_then(|u| u.as_str())
        else {
            continue;
        };
        let hi_res = art_url.replace("100x100bb", "300x300bb");
        if let Ok(Some(bytes)) = net.bytes_up_to(&hi_res, MAX_ART_BYTES) {
            if !bytes.is_empty() {
                return Some(bytes);
            }
        }
    }
    None
}
