//! The music panel: art, title, artist, seek bar and transport buttons, plus
//! the closed island's live activity (art + equaliser) while playing.

use crate::i18n::tr;
use std::collections::VecDeque;
use std::sync::Arc;

use windows::Win32::Graphics::Direct2D::ID2D1Bitmap1;
use windows::Win32::System::SystemInformation::GetTickCount64;

use super::lyrics::{LyricLine, TrackQuery, current_line, fetch};
use super::session::MusicService;
use super::timeline::{estimate_position, steady_position};
use super::{MediaSnapshot, MusicAction, empty};
use crate::config::Rgba;
use crate::controls::audio::{AppVolume, Audio};
use crate::events::{AppEvent, EventSender};
use crate::popups::PopupKind;
use crate::layout::RectF;
use crate::log;
use crate::panels::{Ctx, Live, Panel, PanelId};
use crate::render::image::decode_art;
use crate::ui::brand::Brands;
use crate::ui::hit::{Action, HitRegion};
use crate::ui::painter::{Align, Painter, TextStyle};

const ART: f32 = 88.0;
const ART_RADIUS: f32 = 16.0;
/// Decoded art size (px); big enough for the panel at 200 % scaling.
const ART_DECODE_PX: u32 = 192;
const GLYPH_PLAY: char = '\u{E768}';
const GLYPH_PAUSE: char = '\u{E769}';
const GLYPH_PREV: char = '\u{E892}';
const GLYPH_NEXT: char = '\u{E893}';
const GLYPH_MUSIC: char = '\u{E8D6}';

/// Redraw interval while the wave moves or a button press fades (~30 fps).
const FRAME_MS: u32 = 33;
/// How long a pressed button's glow takes to fade.
const PRESS_MS: u64 = 260;
/// Time for the seek wave to travel one wavelength.
const WAVE_PERIOD_MS: u64 = 1400;
const WAVE_LEN: f32 = 17.0;
const WAVE_AMP: f32 = 3.2;
const BUTTON_R: f32 = 22.0;

const SEEK_GAP: f32 = 24.0;
/// The buttons' column, and their centres from its right edge.
const CONTROLS_W: f32 = 156.0;
const PREV_FROM_RIGHT: f32 = 128.0;
const PLAY_FROM_RIGHT: f32 = 74.0;
const NEXT_FROM_RIGHT: f32 = 22.0;
/// The filled play/pause circle.
const PLAY_R: f32 = 23.0;
/// Its light lies under it, so it must be larger to be seen: a ring around it.
const PLAY_LIGHT_R: f32 = PLAY_R + 5.0;
/// Clear space between the titles and the first button.
const TEXT_GAP: f32 = 16.0;
const CHIP_H: f32 = 18.0;
const CHIP_PAD: f32 = 7.0;
/// The pin glyph and the gap before its label.
const PIN_SPACE: f32 = 15.0;
/// The badge's bars while paused.
const EQ_REST: f32 = 0.55;
/// The art's glow while playing.
const GLOW_ALPHA: u8 = 0x48;
/// How much the art darkens while paused.
const PAUSED_SHADE: u8 = 0x5C;
const LYRIC_H: f32 = 44.0;
/// The play buttons' centre, from the top of the controls column; the
/// volume row sits under them.
const CONTROLS_CY: f32 = 34.0;
const NO_LYRICS: &str = k!("No lyrics for this track");
/// How long the closed island keeps a paused song (#550).
const KEEP_PAUSED_MS: u64 = 10 * 60_000;
/// Shortest one-shot wait before the closed island redraws for the next lyric line.
const MIN_LYRIC_DELAY_MS: u32 = 150;

/// Current non-empty synced lyric line and delay (ms) until the next line timestamp.
pub fn live_lyric(lines: &[LyricLine], pos_ms: u64) -> (Option<String>, Option<u32>) {
    if lines.is_empty() {
        return (None, None);
    }
    let (lyric, search_from) = match current_line(lines, pos_ms) {
        Some(i) => {
            let text = lines[i].text.trim();
            ((!text.is_empty()).then(|| text.to_string()), i + 1)
        }
        None => (None, 0),
    };
    let next_ms = lines[search_from..]
        .iter()
        .find(|l| u64::from(l.at_ms) > pos_ms)
        .map(|next| {
            u64::from(next.at_ms)
                .saturating_sub(pos_ms)
                .clamp(u64::from(MIN_LYRIC_DELAY_MS), u64::from(u32::MAX)) as u32
        });
    (lyric, next_ms)
}

/// The note shown in place of lyrics once a lookup found none.
fn lyric_note(on: bool, lines: Option<&Vec<LyricLine>>) -> Option<&'static str> {
    (on && lines.is_some_and(|l| l.is_empty())).then_some(NO_LYRICS)
}
const ON_ACCENT: Rgba = Rgba(0x10, 0x10, 0x12, 0xFF);

fn v(x: f32, y: f32) -> windows::Foundation::Numerics::Vector2 {
    windows::Foundation::Numerics::Vector2 { x, y }
}

/// A filled polygon with softly rounded corners.
fn soft(p: &mut Painter, pts: &[windows::Foundation::Numerics::Vector2], c: Rgba) {
    p.fill_polygon(pts, c);
    let mut ring = pts.to_vec();
    ring.push(pts[0]);
    p.stroke(&ring, 2.5, c);
}

fn play_glyph(p: &mut Painter, cx: f32, cy: f32, s: f32, c: Rgba) {
    soft(p, &[v(cx - s * 0.36, cy - s * 0.5), v(cx + s * 0.5, cy), v(cx - s * 0.36, cy + s * 0.5)], c);
}

fn pause_glyph(p: &mut Painter, cx: f32, cy: f32, s: f32, c: Rgba) {
    let w = s * 0.3;
    for x in [cx - s * 0.12 - w, cx + s * 0.12] {
        p.round_rect(RectF { x, y: cy - s * 0.5, w, h: s }, 2.5, c);
    }
}

/// Where the flat sides of the two skip triangles, each `w` wide, go. A
/// triangle is heavier at its flat side, so it is their weight that is centred
/// on `cx`: with their edges centred they look off in the round light.
fn skip_sides(cx: f32, w: f32, dir: f32) -> [f32; 2] {
    let first = cx - dir * w * 5.0 / 6.0;
    [first, first + dir * w]
}

/// Two triangles pointing right (`dir` = 1) or left (`dir` = -1).
fn skip_glyph(p: &mut Painter, cx: f32, cy: f32, s: f32, dir: f32, c: Rgba) {
    let w = s * 0.5;
    let h = s * 0.62;
    for x0 in skip_sides(cx, w, dir) {
        soft(p, &[v(x0, cy - h / 2.0), v(x0 + dir * w, cy), v(x0, cy + h / 2.0)], c);
    }
}

/// How often the open panel must redraw: every frame while the wave moves
/// or a press glow fades, otherwise never.
fn frame_interval(moving: bool, press_age_ms: Option<u64>) -> Option<u32> {
    let fading = press_age_ms.is_some_and(|a| a <= PRESS_MS);
    (moving || fading).then_some(FRAME_MS)
}

/// The pressed button's glow strength, 1 at the press down to nothing.
fn press_glow(age_ms: u64) -> Option<f32> {
    (age_ms < PRESS_MS).then(|| 1.0 - age_ms as f32 / PRESS_MS as f32)
}

/// Where the travelling wave is at `now_ms`, in radians.
fn wave_phase(now_ms: u64) -> f32 {
    (now_ms % WAVE_PERIOD_MS) as f32 / WAVE_PERIOD_MS as f32 * std::f32::consts::TAU
}

/// Optimistic local change after a button press, so the panel reacts
/// before the app reports back; the next snapshot replaces it.
fn local_update(s: &mut MediaSnapshot, a: MusicAction, now: u64) {
    match a {
        MusicAction::PlayPause => {
            s.position_ms = estimate_position(s, now);
            s.updated_at_ms = now;
            s.playing = !s.playing;
        }
        MusicAction::Seek(f) => {
            s.position_ms = (f.clamp(0.0, 1.0) as f64 * s.duration_ms as f64) as u64;
            s.updated_at_ms = now;
        }
        MusicAction::Next | MusicAction::Prev => {
            s.position_ms = 0;
            s.updated_at_ms = now;
        }
        MusicAction::Switch => {}
    }
}

/// Since when the song shown is paused (`since`: as known before): only one
/// that was playing here, not what a browser still had open at the start. When
/// its player closes, another paused one may take its place: that one doesn't count.
fn paused_since(before: Option<&MediaSnapshot>, now: Option<&MediaSnapshot>, since: Option<u64>, at: u64) -> Option<u64> {
    let (b, n) = (before?, now?);
    let same_player = b.app_id == n.app_id && (b.title == n.title || n.players >= b.players);
    if n.playing || !same_player {
        return None;
    }
    if b.playing { Some(at) } else { since }
}

/// How much longer a song paused at `paused` stays on the closed island (ms).
fn stays_for(paused: u64, now: u64) -> Option<u32> {
    KEEP_PAUSED_MS.checked_sub(now.saturating_sub(paused)).filter(|left| *left > 0).map(|left| left as u32)
}

/// Where the art, the titles and the buttons go in a row at `top`: the
/// titles end `TEXT_GAP` before the first button, however long they are.
fn row_boxes(area: RectF, top: f32) -> (RectF, RectF, RectF) {
    let art = RectF { x: area.x, y: top, w: ART, h: ART };
    let ctl = RectF { x: area.x + area.w - CONTROLS_W, y: top, w: CONTROLS_W, h: ART };
    let tx = art.x + ART + 18.0;
    let first_button = ctl.x + ctl.w - PREV_FROM_RIGHT - BUTTON_R;
    (art, RectF { x: tx, y: top, w: first_button - TEXT_GAP - tx, h: ART }, ctl)
}

/// The three bars on the art's badge (heights, 0.25 to 1): moving with the
/// wave's `phase` while playing, low and still while paused.
fn eq_bars(phase: Option<f32>) -> [f32; 3] {
    let Some(ph) = phase else { return [EQ_REST; 3] };
    // Whole multiples of the phase: each bar is back where it was every round.
    [(1.0, 0.0), (2.0, 1.9), (3.0, 4.1)].map(|(k, off): (f32, f32)| 0.25 + 0.75 * (0.5 + 0.5 * (ph * k + off).sin()))
}

/// Dark on a light colour, white on a dark one: what reads on `c`.
fn ink_on(c: Rgba) -> Rgba {
    let lum = 0.299 * f32::from(c.0) + 0.587 * f32::from(c.1) + 0.114 * f32::from(c.2);
    if lum >= 140.0 { ON_ACCENT } else { Rgba(0xFF, 0xFF, 0xFF, 0xFF) }
}

fn draw_pin(p: &mut Painter, rect: RectF, label: &str, st: TextStyle, bg: Rgba, hits: &mut Vec<HitRegion>) {
    p.round_rect(rect, CHIP_H / 2.0, bg);
    p.icon('\u{E718}', RectF { x: rect.x + CHIP_PAD, w: 11.0, ..rect }, 10.0, st.color);
    p.text(label, RectF { x: rect.x + PIN_SPACE, w: rect.w - PIN_SPACE, ..rect }, &st);
    p.light_as(rect, CHIP_H / 2.0);
    hits.push(HitRegion { rect, action: Action::TogglePinLyrics, drag: false });
}

/// The title, artist and chips below them.
fn draw_titles(p: &mut Painter, r: RectF, s: &MediaSnapshot, accent: Rgba, pin: Option<bool>, hits: &mut Vec<HitRegion>) {
    let theme = p.theme.clone();
    let mid = r.y + r.h / 2.0;
    let title = TextStyle { size: 18.0, weight: 700, color: theme.text, ..TextStyle::default() };
    let name = if s.title.is_empty() { tr("Unknown title") } else { s.title.as_str() };
    p.text(name, RectF { y: mid - 32.0, h: 26.0, ..r }, &title);
    let artist = TextStyle { size: 13.5, weight: 600, color: accent, ..TextStyle::default() };
    let app = app_name(&s.app_id);
    // Browsers often send no artist: where it plays goes in its place, once.
    let (second, app_chip) = if s.artist.is_empty() { (app.as_str(), None) } else { (s.artist.as_str(), Some(app.as_str())) };
    let opens = crate::taskbar::pins::valid_app_id(&s.app_id);
    let Rgba(red, green, blue, _) = theme.text;
    let faint = Rgba(red, green, blue, 0x16);
    let st = TextStyle { size: 10.5, weight: 600, color: theme.subtext, align: Align::Center, ..TextStyle::default() };
    let width = |p: &Painter, label| p.text_width(label, &st).ceil() + 2.0 * CHIP_PAD;
    let paused = if s.playing { 0.0 } else { width(p, tr("Paused")) + 6.0 };
    let dots = if s.players > 1 { player_width(s.players) + 6.0 } else { 0.0 };
    let y = mid + 19.0;
    let mut x = r.x;
    if let Some(app) = app_chip.filter(|a| !a.is_empty()) {
        let w = width(p, app).min(r.w - paused - dots);
        let rect = RectF { x, y, w, h: CHIP_H };
        p.round_rect(rect, CHIP_H / 2.0, faint);
        p.text(app, RectF { x: x + CHIP_PAD, w: w - 2.0 * CHIP_PAD, ..rect }, &st);
        if opens {
            open_on_click(p, rect, hits);
        }
        x += w + 6.0;
    }
    if !s.playing {
        let Rgba(ar, ag, ab, _) = accent;
        let rect = RectF { x, y, w: paused - 6.0, h: CHIP_H };
        p.round_rect(rect, CHIP_H / 2.0, Rgba(ar, ag, ab, 0x26));
        p.text(tr("Paused"), rect, &TextStyle { color: accent, ..st });
        x += paused;
    }
    if s.players > 1 {
        draw_players(p, x, y, s, accent, faint, hits);
        x += dots;
    }

    let mut line = RectF { y: mid - 5.0, h: 20.0, ..r };
    if let Some(pinned) = pin {
        let label = if pinned { tr("Pinned") } else { tr("Pin lyrics") };
        let w = (width(p, label) + PIN_SPACE).min(r.w - 10.0);
        // A crowded row leaves the pin beside the artist, clear of the controls.
        let rect = if x + w <= r.x + r.w {
            RectF { x, y, w, h: CHIP_H }
        } else {
            line.w -= w + 10.0;
            RectF { x: r.x + r.w - w, y: line.y + 1.0, w, h: CHIP_H }
        };
        let (color, bg) = if pinned { (ink_on(accent), accent) } else { (theme.subtext, faint) };
        draw_pin(p, rect, label, TextStyle { color, ..st }, bg, hits);
    }
    p.text(second, line, &artist);
    if opens && app_chip.is_none() && !second.is_empty() {
        let w = p.text_width(second, &artist).ceil().min(line.w);
        open_on_click(p, RectF { x: line.x - 5.0, w: w + 10.0, ..line }, hits);
    }
}

/// The player's name, at `r`: a click goes to its window (#343).
fn open_on_click(p: &mut Painter, r: RectF, hits: &mut Vec<HitRegion>) {
    p.light_as(r, r.h / 2.0);
    // Easier to hit than it looks, up to the dots beside it.
    let rect = RectF { x: r.x - 3.0, y: r.y - 2.0, w: r.w + 6.0, h: r.h + 6.0 };
    hits.push(HitRegion { rect, action: Action::OpenPlayer, drag: false });
}

/// More dots than this would crowd the titles out.
const PLAYER_DOTS: usize = 6;
const DOT_STEP: f32 = 10.0;

fn player_width(players: usize) -> f32 {
    players.min(PLAYER_DOTS) as f32 * DOT_STEP + 2.0 * CHIP_PAD - 4.0
}

/// A dot for each open player, the one shown in the accent; a click shows
/// the next (#261).
fn draw_players(p: &mut Painter, x: f32, y: f32, s: &MediaSnapshot, accent: Rgba, bg: Rgba, hits: &mut Vec<HitRegion>) {
    let n = s.players.min(PLAYER_DOTS);
    let at = s.player.min(n - 1);
    let pill = RectF { x, y, w: player_width(s.players), h: CHIP_H };
    p.round_rect(pill, CHIP_H / 2.0, bg);
    let off = p.theme.subtext;
    for i in 0..n {
        let (radius, color) = if i == at { (3.2, accent) } else { (2.4, off) };
        p.circle(x + CHIP_PAD + 3.0 + i as f32 * DOT_STEP, y + CHIP_H / 2.0, radius, color);
    }
    // Easier to hit than it looks.
    let rect = RectF { x: pill.x - 3.0, y: pill.y - 4.0, w: pill.w + 6.0, h: pill.h + 8.0 };
    p.light_as(pill, CHIP_H / 2.0);
    hits.push(HitRegion { rect, action: Action::Music(MusicAction::Switch), drag: false });
}

/// Previous, play/pause (a filled circle in the accent) and next, at the
/// right of `r`.
fn draw_controls(
    p: &mut Painter,
    r: RectF,
    playing: bool,
    accent: Rgba,
    glow: Option<(MusicAction, f32)>,
    hits: &mut Vec<HitRegion>,
) {
    let theme = p.theme.clone();
    let c = theme.text;
    let cy = r.y + CONTROLS_CY;
    let right = r.x + r.w;
    let (prev, play, next) = (right - PREV_FROM_RIGHT, right - PLAY_FROM_RIGHT, right - NEXT_FROM_RIGHT);
    if let Some((a, k)) = glow {
        let x = match a {
            MusicAction::Prev => Some(prev),
            MusicAction::PlayPause => Some(play),
            MusicAction::Next => Some(next),
            MusicAction::Seek(_) | MusicAction::Switch => None,
        };
        if let Some(x) = x {
            let alpha = (k * 64.0) as u8;
            let grow = BUTTON_R * (0.9 + 0.35 * (1.0 - k));
            p.circle(x, cy, grow, Rgba(theme.text.0, theme.text.1, theme.text.2, alpha));
        }
    }
    skip_glyph(p, prev, cy, 18.0, -1.0, c);
    p.circle(play, cy, PLAY_R, accent);
    let ink = ink_on(accent);
    if playing {
        pause_glyph(p, play, cy, 18.0, ink);
    } else {
        // Play points right in every language.
        let cell = RectF { x: play - PLAY_R, y: cy - PLAY_R, w: 2.0 * PLAY_R, h: 2.0 * PLAY_R };
        p.upright(cell, |p, c| play_glyph(p, c.x + PLAY_R + 2.0, cy, 18.0, ink));
    }
    skip_glyph(p, next, cy, 18.0, 1.0, c);
    for (x, a) in [(prev, MusicAction::Prev), (play, MusicAction::PlayPause), (next, MusicAction::Next)] {
        let radius = if a == MusicAction::PlayPause { PLAY_LIGHT_R } else { BUTTON_R };
        let rect = RectF { x: x - radius, y: cy - radius, w: 2.0 * radius, h: 2.0 * radius };
        p.light_as(rect, radius);
        hits.push(HitRegion { rect, action: Action::Music(a), drag: false });
    }
}

/// The seek line: a wave for the played part (flat while paused), a pill
/// thumb, and a plain track for the rest. `r.y` is the line's centre.
fn draw_seek(p: &mut Painter, r: RectF, frac: f32, phase: Option<f32>, accent: Rgba) {
    let theme = p.theme.clone();
    let (x0, x1, y) = (r.x + 1.5, r.x + r.w - 1.5, r.y);
    let thumb = x0 + (x1 - x0) * frac.clamp(0.0, 1.0);
    if thumb - 6.0 > x0 {
        let (amp, ph) = phase.map_or((0.0, 0.0), |ph| (WAVE_AMP, ph));
        let pts = crate::ui::curves::wave_points(x0, thumb - 6.0, y, amp, WAVE_LEN, ph, 10.0);
        // Paused, the played part rests a little dimmer.
        let c = if phase.is_some() { accent } else { Rgba(accent.0, accent.1, accent.2, 0xA0) };
        p.stroke(&pts, 3.0, c);
    }
    if thumb + 6.0 < x1 {
        p.stroke(&[v(thumb + 6.0, y), v(x1, y)], 3.0, Rgba(theme.text.0, theme.text.1, theme.text.2, 0x2E));
    }
    p.round_rect(RectF { x: thumb - 2.0, y: y - 8.0, w: 4.0, h: 16.0 }, 2.0, theme.text);
}

/// Lyrics kept for this many recent tracks.
const LYRICS_CACHE: usize = 20;
/// A "no lyrics" answer is only kept this long: one failed lookup (a network
/// error, a slow answer) must not hide lyrics for the whole session.
const LYRICS_MISS_MS: u64 = 5 * 60 * 1000;

type TrackKey = (String, String);

/// What is left, counted in whole seconds: it changes together with the time
/// that has passed, not a moment later.
fn left_ms(duration: u64, shown: u64) -> u64 {
    (duration / 1000).saturating_sub(shown / 1000) * 1000
}

pub fn fmt_time(ms: u64) -> String {
    let s = ms / 1000;
    let (h, m, s) = (s / 3600, (s / 60) % 60, s % 60);
    if h > 0 { format!("{h}:{m:02}:{s:02}") } else { format!("{m}:{s:02}") }
}

/// A short name for the app behind a media session (its AppUserModelID).
pub fn app_name(app_id: &str) -> String {
    let lower = app_id.to_ascii_lowercase();
    let known = [
        ("spotify", "Spotify"),
        ("chrome", "Chrome"),
        ("msedge", "Edge"),
        ("opera", "Opera"),
        ("brave", "Brave"),
        ("vivaldi", "Vivaldi"),
        ("308046b0af4a39cb", "Firefox"),
        ("firefox", "Firefox"),
        ("zunemusic", "Media Player"),
        ("applemusic", "Apple Music"),
        ("youtube", "YouTube"),
    ];
    if let Some((_, name)) = known.iter().find(|(k, _)| lower.contains(k)) {
        return (*name).to_string();
    }
    let last = app_id.rsplit(['!', '\\', '/']).next().unwrap_or(app_id);
    let stem = last.strip_suffix(".exe").or_else(|| last.strip_suffix(".EXE")).unwrap_or(last);
    let mut c = stem.chars();
    match c.next() {
        Some(f) => f.to_uppercase().chain(c.flat_map(|ch| ch.to_lowercase())).collect(),
        None => String::new(),
    }
}

/// The audio row of the player behind a media session, matched by program
/// name: the session's AppUserModelID names it ("Spotify.exe", "Chrome",
/// "SpotifyAB.SpotifyMusic_...!Spotify"), while a row's key is its exe path.
/// None when nothing matches, and the caller keeps the master volume.
/// While music plays, a player that isn't heard itself is skipped: its sound
/// comes from another program of its own. One it started itself (`started`)
/// takes its place while it is heard, and keeps it through a silent moment or
/// a pause (`last`: the row before); or else only the main volume reaches it
/// (#236).
fn player_row<'a>(apps: &'a [AppVolume], app_id: &str, playing: bool, last: Option<&str>, started: &dyn Fn(&AppVolume, &AppVolume) -> bool) -> Option<&'a AppVolume> {
    let id = app_id.to_ascii_lowercase();
    // Firefox publishes a hash of its install path instead of its name.
    let id = if id == "308046b0af4a39cb" { "firefox".to_string() } else { id };
    let tokens: Vec<&str> = id.split(|c: char| !c.is_ascii_alphanumeric()).filter(|t| !t.is_empty()).collect();
    let named = |a: &&AppVolume| {
        let exe = a.key.rsplit(['\\', '/']).next().unwrap_or(&a.key).to_ascii_lowercase();
        let stem = exe.strip_suffix(".exe").unwrap_or(&exe);
        !stem.is_empty() && tokens.iter().any(|t| *t == stem || (stem.len() >= 4 && t.starts_with(stem)))
    };
    let own = apps.iter().filter(|a| a.active || !playing).find(named);
    if own.is_some_and(|a| a.peak > 0.0) {
        return own;
    }
    // Its stream may run and still be silent, as Spotifast's does.
    let player = apps.iter().find(named)?;
    let sounds = |a: &AppVolume| (playing && a.active && a.peak > 0.0) || last == Some(a.key.as_str());
    apps.iter().find(|a| a.key != player.key && sounds(a) && started(player, a)).or(own)
}

/// Whether a program of `player`'s started one of `helper`'s, itself or
/// through another. `all`: the running programs, with their parents.
fn started_by(all: &[(u32, u32, String)], player: &AppVolume, helper: &AppVolume) -> bool {
    helper.pids.iter().any(|pid| descends(*pid, &player.pids, &|p| all.iter().find(|(id, ..)| *id == p).map(|(_, parent, _)| *parent)))
}

/// Whether one of `from` is `pid`'s parent, or its parent's, a few steps up.
fn descends(pid: u32, from: &[u32], parent: &dyn Fn(u32) -> Option<u32>) -> bool {
    const STEPS: usize = 4;
    std::iter::successors(parent(pid), |p| parent(*p)).take(STEPS).any(|p| from.contains(&p))
}

/// How often the program that makes the sound is looked for (ms).
const LOOK_AGAIN_MS: u64 = 1000;

fn now_ms() -> u64 {
    unsafe { GetTickCount64() }
}

pub struct MusicPanel {
    svc: MusicService,
    snap: Option<MediaSnapshot>,
    art_src: Option<Arc<Vec<u8>>>,
    art: Option<ID2D1Bitmap1>,
    art_accent: Option<Rgba>,
    /// Seek fraction while the user drags the bar.
    drag: Option<f32>,
    lyrics_on: bool,
    closed_lyrics_on: bool,
    pin_closed_lyrics: bool,
    /// A paused song stays on the closed island, and since when it is paused.
    keep_paused: bool,
    paused_at: Option<u64>,
    /// The song last heard from each player, so that each is announced once, and
    /// since when there is this tab: what is open at the start is no news.
    heard: Vec<(String, TrackKey)>,
    since: u64,
    popups: Vec<PopupKind>,
    lyrics_offset_ms: i32,
    /// Recent tracks' lyrics and when they were fetched (empty = looked up,
    /// none found then; retried once the miss is old enough).
    lyrics: VecDeque<(TrackKey, Vec<LyricLine>, u64)>,
    /// Tracks a lookup is running for. More than one can be running for
    /// the same track when it is left and come back to.
    lyrics_pending: Vec<TrackKey>,
    /// The last button pressed and when, for its fading glow.
    pressed: Option<(MusicAction, u64)>,
    /// The position last shown, for the track it belongs to.
    shown_pos: Option<(TrackKey, u64)>,
    /// The volume row's level and mute: the player's own when its audio
    /// session is found (`volume_key` is then its exe path), else the
    /// speakers' master volume.
    audio: Option<Audio>,
    volume: Option<(f32, bool)>,
    volume_key: Option<String>,
    /// Music plays and the row's program isn't heard: as a song starts nobody
    /// is yet, so it is looked at again (`looked`: when it was).
    unheard: bool,
    looked: u64,
    volume_bar: Option<RectF>,
    over_volume: bool,
    /// For while nothing plays.
    last: Option<empty::Last>,
    places: Vec<empty::Place>,
    brands: Brands,
}

impl MusicPanel {
    pub fn new(tx: EventSender) -> Self {
        MusicPanel {
            svc: MusicService::start(tx),
            snap: None,
            art_src: None,
            art: None,
            art_accent: None,
            drag: None,
            lyrics_on: false,
            closed_lyrics_on: false,
            pin_closed_lyrics: false,
            keep_paused: false,
            paused_at: None,
            heard: Vec::new(),
            since: now_ms(),
            popups: Vec::new(),
            lyrics_offset_ms: 0,
            lyrics: VecDeque::new(),
            lyrics_pending: Vec::new(),
            pressed: None,
            shown_pos: None,
            audio: None,
            volume: None,
            volume_key: None,
            unheard: false,
            looked: 0,
            volume_bar: None,
            over_volume: false,
            last: None,
            places: Vec::new(),
            brands: Brands::default(),
        }
    }

    /// Re-reads the default speaker (it may have changed) and the volume
    /// row: the followed player's own level when its session is found, so
    /// the slider moves that player and not everything; else the master.
    fn refresh_volume(&mut self) {
        self.audio = Audio::new().ok();
        self.looked = now_ms();
        let last = self.volume_key.take();
        self.volume = self.audio.as_ref().and_then(Audio::volume);
        let row = match (&self.audio, &self.snap) {
            (Some(audio), Some(snap)) => {
                // Read once, and only for a player that is silent itself.
                let all = std::cell::OnceCell::new();
                let started = |p: &AppVolume, h: &AppVolume| started_by(all.get_or_init(crate::tools::office::processes), p, h);
                player_row(&audio.apps(), &snap.app_id, snap.playing, last.as_deref(), &started).map(|r| (r.level, r.muted, r.key.clone(), r.peak))
            }
            _ => None,
        };
        let playing = self.snap.as_ref().is_some_and(|s| s.playing);
        self.unheard = playing && row.as_ref().is_none_or(|(.., peak)| *peak <= 0.0);
        if let Some((level, muted, key, _)) = row {
            self.volume = Some((level, muted));
            self.volume_key = Some(key);
        }
    }

    /// Looks for the program that makes the sound once more, while none was
    /// found that does (#236).
    fn look_again(&mut self) {
        if self.unheard && now_ms().saturating_sub(self.looked) >= LOOK_AGAIN_MS {
            self.refresh_volume();
        }
    }

    /// The volume row under the play buttons: a mute button and a bar.
    fn draw_volume(&mut self, p: &mut Painter, r: RectF, accent: Rgba, hits: &mut Vec<HitRegion>) {
        self.look_again();
        let Some((level, muted)) = self.volume else {
            self.volume_bar = None;
            self.over_volume = false;
            return;
        };
        let theme = p.theme.clone();
        let y = r.y + r.h - 10.0;
        let icon = RectF { x: r.x + 4.0, y: y - 10.0, w: 20.0, h: 20.0 };
        p.icon(crate::controls::panel::volume_glyph(level, muted), icon, 12.0, theme.subtext);
        hits.push(HitRegion { rect: icon, action: Action::ToggleMute, drag: false });
        let x = icon.x + icon.w + 8.0;
        let bar = RectF { x, y: y - 6.0, w: r.x + r.w - 10.0 - x, h: 12.0 };
        p.slider(bar, level, if muted { theme.subtext } else { accent });
        // A taller grab area than the bar; x and width must match the bar.
        let grab = RectF { y: bar.y - 5.0, h: bar.h + 10.0, ..bar };
        self.volume_bar = Some(grab);
        hits.push(HitRegion { rect: grab, action: Action::VolumeBar, drag: true });
    }

    fn apply_volume(&mut self, f: f32) {
        self.look_again();
        let f = f.clamp(0.0, 1.0);
        if let Some(a) = &self.audio {
            let done = match &self.volume_key {
                Some(key) => a.set_app_volume(key, f),
                None => a.set_volume(f),
            };
            if let Err(e) = done {
                log::debug(&format!("music volume: {e}"));
            }
        }
        if let Some(v) = &mut self.volume {
            v.0 = f;
            if f > 0.0 {
                v.1 = false;
            }
        }
    }

    /// What the tab offers while nothing plays.
    fn find_places(&mut self, ctx: &Ctx) {
        // Before they are drawn: that asks for their icons.
        if !ctx.cfg.music.players.is_empty() {
            crate::ui::app_icons::start(ctx.tx.clone());
        }
        self.places = empty::places(ctx.dev, &ctx.cfg.music, ctx.cfg.taskbar.pinned.as_deref().unwrap_or_default());
    }

    fn lines_for(&self, key: &TrackKey) -> Option<&Vec<LyricLine>> {
        self.lyrics.iter().find(|(k, _, _)| k == key).map(|(_, l, _)| l)
    }

    /// Whether a cached answer is still good: found lyrics always are, a
    /// miss only for a while.
    fn lyrics_fresh(&self, key: &TrackKey, now: u64) -> bool {
        self.lyrics.iter().find(|(k, _, _)| k == key).is_some_and(|(_, lines, at)| {
            !lines.is_empty() || now.saturating_sub(*at) < LYRICS_MISS_MS
        })
    }

    /// Asks LRCLIB once per track, only when lyrics are turned on.
    fn maybe_fetch_lyrics(&mut self, ctx: &Ctx) {
        self.lyrics_on = ctx.cfg.music.lyrics;
        self.closed_lyrics_on = ctx.cfg.music.closed_lyrics;
        self.pin_closed_lyrics = ctx.cfg.music.pin_closed_lyrics;
        // The thin line has no room for a song.
        self.keep_paused = ctx.cfg.music.keep_paused && !ctx.cfg.island.music_line;
        self.lyrics_offset_ms = ctx.cfg.music.lyrics_offset_ms;
        let Some(s) = &self.snap else { return };
        if !self.lyrics_on || s.title.is_empty() {
            return;
        }
        let key = (s.title.clone(), s.artist.clone());
        let now = unsafe { GetTickCount64() };
        if self.lyrics_fresh(&key, now) || self.lyrics_pending.contains(&key) {
            return;
        }
        self.lyrics.retain(|(k, _, _)| k != &key);
        self.lyrics_pending.push(key.clone());
        fetch(ctx.tx.clone(), TrackQuery { key, album: s.album.clone(), duration_ms: s.duration_ms });
    }

    /// The position lyrics are picked at: the player's, shifted by the
    /// configured offset so late timestamps can be brought forward.
    fn lyric_pos(&self, pos_ms: u64) -> u64 {
        (pos_ms as i64 + i64::from(self.lyrics_offset_ms)).max(0) as u64
    }

    /// The current and next lyric lines, when lyrics are on and known.
    fn lyric_pair(&self, s: &MediaSnapshot, pos_ms: u64) -> Option<(String, String)> {
        if !self.lyrics_on {
            return None;
        }
        let lines = self.lines_for(&(s.title.clone(), s.artist.clone()))?;
        let pos = self.lyric_pos(pos_ms);
        let i = current_line(lines, pos)?;
        let next = lines.get(i + 1).map(|l| l.text.clone()).unwrap_or_default();
        Some((lines[i].text.clone(), next))
    }

    fn accent(&self, theme_accent: Rgba) -> Rgba {
        self.art_accent.unwrap_or(theme_accent)
    }

    fn update_art(&mut self, ctx: &Ctx) {
        let src = self.snap.as_ref().and_then(|s| s.art.clone());
        let same = match (&src, &self.art_src) {
            (Some(a), Some(b)) => Arc::ptr_eq(a, b),
            (None, None) => true,
            _ => false,
        };
        if same {
            return;
        }
        self.art = None;
        self.art_accent = None;
        if let Some(bytes) = &src {
            match decode_art(ctx.dev, bytes, ART_DECODE_PX) {
                Ok(a) => {
                    self.art = Some(a.bitmap);
                    self.art_accent = a.accent;
                }
                Err(e) => log::debug(&format!("album art decode failed: {e}")),
            }
        }
        self.art_src = src;
    }

    /// Optimistic local update so buttons feel instant; the next snapshot
    /// from the session replaces it.
    fn apply_local(&mut self, a: MusicAction) {
        let now = now_ms();
        if !matches!(a, MusicAction::Seek(_) | MusicAction::Switch) {
            self.pressed = Some((a, now));
        }
        if let Some(s) = &mut self.snap {
            let before = s.clone();
            local_update(s, a, now);
            self.paused_at = paused_since(Some(&before), Some(s), self.paused_at, now);
        }
        // A seek or track change is a real jump: don't hold the old time.
        self.shown_pos = None;
    }

    /// Album art (or a placeholder): glowing in the accent while playing,
    /// darker while paused, with a badge of bars on its corner that move
    /// with the music (`phase`).
    fn draw_art(&self, p: &mut Painter, art: RectF, accent: Rgba, phase: Option<f32>) {
        let theme = p.theme.clone();
        if phase.is_some() {
            p.glow(art.x + art.w / 2.0, art.y + art.h / 2.0, art.w * 0.9, Rgba(accent.0, accent.1, accent.2, GLOW_ALPHA));
        }
        match &self.art {
            Some(bmp) => p.image(bmp, art, ART_RADIUS),
            _ => {
                p.round_rect(art, ART_RADIUS, Rgba(theme.text.0, theme.text.1, theme.text.2, 0x14));
                p.icon(GLYPH_MUSIC, art, 28.0, theme.subtext);
            }
        }
        if phase.is_none() {
            p.round_rect(art, ART_RADIUS, Rgba(0, 0, 0, PAUSED_SHADE));
        }
        let ring = RectF { x: art.x + art.w - 22.0, y: art.y + art.h - 22.0, w: 30.0, h: 30.0 };
        p.round_rect(ring, 10.0, Rgba(theme.tint.0, theme.tint.1, theme.tint.2, 0xFF));
        let badge = ring.inset(3.0);
        p.round_rect(badge, 8.0, accent);
        let ink = ink_on(accent);
        let (bar_w, gap, tall) = (2.6, 2.4, badge.h * 0.56);
        let x0 = badge.x + (badge.w - 3.0 * bar_w - 2.0 * gap) / 2.0;
        let bottom = badge.y + (badge.h + tall) / 2.0;
        for (i, h) in eq_bars(phase).into_iter().enumerate() {
            let x = x0 + i as f32 * (bar_w + gap);
            p.round_rect(RectF { x, y: bottom - tall * h, w: bar_w, h: tall * h }, bar_w / 2.0, ink);
        }
    }
}

impl Panel for MusicPanel {
    fn id(&self) -> PanelId {
        PanelId::Music
    }

    fn on_open(&mut self, ctx: &mut Ctx) {
        self.maybe_fetch_lyrics(ctx);
        if self.snap.is_none() {
            self.find_places(ctx);
        }
    }

    fn on_close(&mut self, _ctx: &mut Ctx) {
        self.drag = None;
        self.volume_bar = None;
        self.over_volume = false;
    }

    fn draw(&mut self, p: &mut Painter, area: RectF, hits: &mut Vec<HitRegion>) {
        let theme = p.theme.clone();
        let Some(s) = self.snap.clone() else {
            self.volume_bar = None;
            self.over_volume = false;
            return empty::draw(p, area, self.last.as_ref(), &self.places, &mut self.brands, hits);
        };
        let accent = self.accent(theme.accent);
        let now = now_ms();
        let key = (s.title.clone(), s.artist.clone());
        let last = self.shown_pos.as_ref().filter(|(k, _)| *k == key).map(|(_, p)| *p);
        let pos = steady_position(last, estimate_position(&s, now), s.playing);
        let lyric = self.lyric_pair(&s, pos);
        let note = lyric_note(self.lyrics_on, self.lines_for(&key));
        self.shown_pos = Some((key, pos));
        let block = ART + SEEK_GAP + 26.0 + if lyric.is_some() || note.is_some() { LYRIC_H } else { 0.0 };
        let top = (area.y + (area.h - block) / 2.0).max(area.y).round();
        let (art, text, ctl) = row_boxes(area, top);
        let phase = s.playing.then(|| wave_phase(now));
        self.draw_art(p, art, accent, phase);
        let pin = (self.lyrics_on && self.closed_lyrics_on).then_some(self.pin_closed_lyrics);
        draw_titles(p, text, &s, accent, pin, hits);
        let glow = self.pressed.and_then(|(a, at)| press_glow(now.saturating_sub(at)).map(|k| (a, k)));
        draw_controls(p, ctl, s.playing, accent, glow, hits);
        self.draw_volume(p, ctl, accent, hits);

        let duration = s.duration_ms;
        let frac = match (self.drag, duration) {
            (Some(f), _) => f,
            (None, 0) => 0.0,
            (None, d) => pos as f32 / d as f32,
        };
        let seek_y = art.y + ART + SEEK_GAP;
        draw_seek(p, RectF { x: area.x, y: seek_y, w: area.w, h: 0.0 }, frac, phase, accent);
        if duration > 0 && !s.no_seek {
            hits.push(HitRegion {
                rect: RectF { x: area.x, y: seek_y - 12.0, w: area.w, h: 24.0 },
                action: Action::Music(MusicAction::Seek(0.0)),
                drag: true,
            });
        }
        let times = RectF { x: area.x, y: seek_y + 9.0, w: area.w, h: 18.0 };
        let mono = TextStyle { size: 12.5, weight: 600, color: theme.subtext, mono: true, ..TextStyle::default() };
        if duration > 0 {
            let shown_ms = (frac.clamp(0.0, 1.0) as f64 * duration as f64) as u64;
            p.text(&fmt_time(shown_ms), times, &mono);
            let rem = format!("-{}", fmt_time(left_ms(duration, shown_ms)));
            p.text(&rem, times, &TextStyle { align: Align::Right, ..mono });
        } else {
            let left = if pos > 0 { fmt_time(pos) } else { "--:--".into() };
            p.text(&left, times, &mono);
            p.text("--:--", times, &TextStyle { align: Align::Right, ..mono });
            let hint = TextStyle { size: 11.5, color: theme.subtext, align: Align::Center, ..TextStyle::default() };
            p.text(tr("Player doesn't report progress"), times, &hint);
        }

        if let Some((cur, next)) = lyric {
            let y = times.y + 24.0;
            let st = TextStyle { size: 14.0, weight: 700, color: theme.text, align: Align::Center, ..TextStyle::default() };
            p.text(&cur, RectF { x: area.x, y, w: area.w, h: 20.0 }, &st);
            let nx = TextStyle { size: 12.0, weight: 400, color: theme.subtext, ..st };
            p.text(&next, RectF { x: area.x, y: y + 20.0, w: area.w, h: 18.0 }, &nx);
        } else if let Some(n) = note {
            let st = TextStyle { size: 12.0, color: theme.subtext, align: Align::Center, ..TextStyle::default() };
            p.text(tr(n), RectF { x: area.x, y: times.y + 32.0, w: area.w, h: 18.0 }, &st);
        }
    }

    fn on_action(&mut self, a: &Action, ctx: &mut Ctx) -> bool {
        match a {
            Action::Listen(i) => {
                if let Some(place) = self.places.get(*i) {
                    crate::controls::system::open(&place.target);
                    ctx.tx.send(AppEvent::CloseIsland);
                }
                false
            }
            Action::TogglePinLyrics => {
                let pinned = !self.pin_closed_lyrics;
                let value = if pinned { "true" } else { "false" };
                if let Err(e) = crate::settings::edit::save_key("music", "pin_closed_lyrics", value) {
                    log::debug(&format!("pin lyrics: {e}"));
                    return false;
                }
                self.pin_closed_lyrics = pinned;
                crate::settings::window::reread();
                ctx.tx.send(AppEvent::ConfigChanged);
                true
            }
            Action::OpenPlayer => {
                if let Some(s) = &self.snap {
                    // Checked and opened as a shell item, never as a command line.
                    crate::search::running::go_to(&s.app_id, &app_name(&s.app_id));
                    ctx.tx.send(AppEvent::CloseIsland);
                }
                false
            }
            Action::Music(m) => {
                self.drag = None;
                self.svc.act(*m);
                self.apply_local(*m);
                true
            }
            Action::SeekPreview(f) => {
                self.drag = Some(f.clamp(0.0, 1.0));
                true
            }
            Action::SetVolume(f) => {
                self.apply_volume(*f);
                true
            }
            Action::ToggleMute => {
                if let (Some(a), Some(v)) = (&self.audio, &mut self.volume) {
                    let m = !v.1;
                    let done = match &self.volume_key {
                        Some(key) => a.set_app_mute(key, m),
                        None => a.set_speaker_mute(m),
                    };
                    match done {
                        Ok(()) => v.1 = m,
                        Err(e) => log::debug(&format!("music mute: {e}")),
                    }
                }
                true
            }
            _ => false,
        }
    }

    fn on_event(&mut self, e: &AppEvent, ctx: &mut Ctx) -> bool {
        match e {
            AppEvent::Media(snap) => {
                let before = std::mem::replace(&mut self.snap, snap.clone());
                self.paused_at = paused_since(before.as_ref(), self.snap.as_ref(), self.paused_at, now_ms());
                if let (Some(s), None) = (before, snap) {
                    self.last = Some(empty::Last { title: s.title, artist: s.artist, art: self.art.clone() });
                    self.find_places(ctx);
                }
                self.update_art(ctx);
                self.maybe_fetch_lyrics(ctx);
                self.refresh_volume();
                let starting = now_ms().saturating_sub(self.since) <= START_QUIET_MS;
                if let Some((title, artist)) = new_song(&mut self.heard, self.snap.as_ref(), starting)
                    && !starting
                    && ctx.cfg.popups.song
                {
                    self.popups.push(PopupKind::Song { title, artist });
                }
                true
            }
            AppEvent::Volume { level, muted, .. } => {
                // The master volume moved; the row shows the player's own
                // level when it has one, and that did not change.
                if self.volume_key.is_some() {
                    false
                } else {
                    self.volume = Some((*level, *muted));
                    self.snap.is_some()
                }
            }
            AppEvent::ConfigChanged => {
                self.maybe_fetch_lyrics(ctx);
                self.snap.is_some()
            }
            AppEvent::Lyrics { key, lines } => {
                if let Some(i) = self.lyrics_pending.iter().position(|k| k == key) {
                    self.lyrics_pending.remove(i);
                }
                store_lyrics(&mut self.lyrics, key.clone(), lines.clone(), now_ms());
                true
            }
            _ => false,
        }
    }

    fn take_popups(&mut self) -> Vec<PopupKind> {
        std::mem::take(&mut self.popups)
    }

    fn on_hover(&mut self, x: f32, y: f32) {
        self.over_volume = self.volume_bar.is_some_and(|r| r.contains(x, y));
    }

    fn on_wheel(&mut self, delta: i32) -> bool {
        if !self.over_volume || delta == 0 {
            return false;
        }
        let Some((cur, _)) = self.volume else { return false };
        let next = step_volume(cur, delta);
        self.apply_volume(next);
        true
    }

    fn tick_ms(&self) -> Option<u32> {
        let moving = self.snap.as_ref().is_some_and(|s| s.playing && s.duration_ms > 0);
        let age = self.pressed.map(|(_, at)| now_ms().saturating_sub(at));
        frame_interval(moving, age)
    }

    fn live(&self) -> Option<Live> {
        let s = self.snap.as_ref()?;
        let stays_ms = if s.playing { None } else { Some(self.paused_at.filter(|_| self.keep_paused).and_then(|at| stays_for(at, now_ms()))?) };
        let lines = if s.playing && self.lyrics_on && self.closed_lyrics_on {
            self.lines_for(&(s.title.clone(), s.artist.clone()))
        } else {
            None
        };
        let (lyric, next_lyric_ms) = lines.map(|l| live_lyric(l, self.lyric_pos(estimate_position(s, now_ms())))).unwrap_or((None, None));
        Some(Live {
            art: self.art.clone(),
            color: self.art_accent.unwrap_or(Rgba(0xFF, 0xFF, 0xFF, 0xFF)),
            playing: s.playing,
            title: s.title.clone(),
            artist: s.artist.clone(),
            lyric,
            has_lyrics: lines.is_some_and(|l| !l.is_empty()),
            next_lyric_ms,
            stays_ms,
        })
    }
}

/// For so long after the start a song that is open isn't a new one.
const START_QUIET_MS: u64 = 3000;
/// More players than anybody has open.
const HEARD: usize = 8;

/// The song that plays now, if it is another one than its player had last
/// (`heard`). One that goes on after a pause isn't, nor after a video in a
/// browser; one chosen while paused is as soon as it plays. The artist can come
/// a moment after the title: then it is told again, in place. `starting`: one
/// that is paused is known from now on, too.
fn new_song(heard: &mut Vec<(String, TrackKey)>, now: Option<&MediaSnapshot>, starting: bool) -> Option<TrackKey> {
    let s = now.filter(|s| (s.playing || starting) && !s.title.trim().is_empty())?;
    let key = (s.title.clone(), s.artist.clone());
    let known = heard.iter().position(|(app, _)| *app == s.app_id).map(|i| heard.remove(i));
    let new = known.is_none_or(|(_, last)| last != key);
    if heard.len() >= HEARD {
        heard.remove(0);
    }
    heard.push((s.app_id.clone(), key.clone()));
    new.then_some(key)
}

/// Puts a lookup's answer in the cache. An empty answer never replaces
/// lyrics already found for the track: two lookups for it can be running
/// when it is left and come back to, and the older one may fail last.
fn store_lyrics(cache: &mut VecDeque<(TrackKey, Vec<LyricLine>, u64)>, key: TrackKey, lines: Vec<LyricLine>, now: u64) {
    if lines.is_empty() && cache.iter().any(|(k, l, _)| k == &key && !l.is_empty()) {
        return;
    }
    cache.retain(|(k, _, _)| k != &key);
    if cache.len() >= LYRICS_CACHE {
        cache.pop_front();
    }
    cache.push_back((key, lines, now));
}

/// One wheel detent (`120`) moves the music volume by 2% (matching `taskbar::VOLUME_PER_NOTCH`).
const VOLUME_WHEEL_STEP: f32 = 0.02;

fn step_volume(current: f32, delta: i32) -> f32 {
    (current + (delta as f32 / 120.0) * VOLUME_WHEEL_STEP).clamp(0.0, 1.0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::painter::shot;

    #[test]
    fn no_lyrics_note_shows_only_after_a_lookup_found_none() {
        let line = LyricLine { at_ms: 0, text: "la".into() };
        assert_eq!(lyric_note(true, Some(&Vec::new())), Some(NO_LYRICS));
        assert_eq!(lyric_note(true, Some(&vec![line])), None);
        assert_eq!(lyric_note(true, None), None);
        assert_eq!(lyric_note(false, Some(&Vec::new())), None);
    }

    #[test]
    fn an_older_empty_answer_does_not_replace_lyrics_that_arrived_first() {
        let key: TrackKey = ("Song".into(), "Artist".into());
        let found = vec![LyricLine { at_ms: 0, text: "la".into() }];
        let mut cache = VecDeque::new();
        store_lyrics(&mut cache, key.clone(), found.clone(), 1_000);
        store_lyrics(&mut cache, key.clone(), Vec::new(), 2_000);
        assert_eq!(cache.len(), 1);
        assert_eq!(cache[0].1, found);
        // The other way round, the found lyrics replace the empty answer.
        let mut cache = VecDeque::new();
        store_lyrics(&mut cache, key.clone(), Vec::new(), 1_000);
        store_lyrics(&mut cache, key, found.clone(), 2_000);
        assert_eq!(cache.len(), 1);
        assert_eq!(cache[0].1, found);
    }

    #[test]
    fn live_lyric_handles_before_first_mid_track_instrumental_and_last_line() {
        let l = |at_ms, text: &str| LyricLine { at_ms, text: text.into() };
        let lines = [
            l(5_000, "First line"),
            l(9_000, "   "),
            l(12_000, "Second line"),
            l(15_000, "Final line"),
        ];
        // Empty input yields nothing.
        assert_eq!(live_lyric(&[], 1_000), (None, None));
        // Before first timestamp: no line yet, one-shot wait until first line.
        assert_eq!(live_lyric(&lines, 2_000), (None, Some(3_000)));
        // Exact boundary on first line: shows line and exact wait to next.
        assert_eq!(live_lyric(&lines, 5_000), (Some("First line".into()), Some(4_000)));
        // Very close to next boundary: wait is clamped to MIN_LYRIC_DELAY_MS.
        assert_eq!(live_lyric(&lines, 8_950), (Some("First line".into()), Some(MIN_LYRIC_DELAY_MS)));
        // Empty/whitespace instrumental line falls back to None while still scheduling next.
        assert_eq!(live_lyric(&lines, 9_500), (None, Some(2_500)));
        // Last line has no next boundary.
        assert_eq!(live_lyric(&lines, 15_000), (Some("Final line".into()), None));
        assert_eq!(live_lyric(&lines, 25_000), (Some("Final line".into()), None));
    }

    #[test]
    fn closed_island_live_lyric_requires_both_flags_and_playing() {
        let mut m = playing();
        // Disabled by default (closed_lyrics_on == false): no lyric or timer.
        let live = m.live().expect("playing");
        assert_eq!(live.lyric, None);
        assert_eq!(live.next_lyric_ms, None);

        // Both flags on while playing: populates current lyric and delay to next line.
        m.closed_lyrics_on = true;
        let live = m.live().expect("playing");
        assert_eq!(live.lyric.as_deref(), Some("And the lights come on below"));
        assert!(live.next_lyric_ms.is_some());

        // Main lyrics flag off: clears closed lyric even if closed_lyrics_on is true.
        m.lyrics_on = false;
        let live = m.live().expect("playing");
        assert_eq!(live.lyric, None);
        assert_eq!(live.next_lyric_ms, None);

        // Paused: live() itself is None.
        m.lyrics_on = true;
        m.snap.as_mut().unwrap().playing = false;
        assert!(m.live().is_none());
    }

    #[test]
    fn only_a_song_paused_here_counts_as_paused() {
        let s = |app: &str, title: &str, playing: bool, players: usize| MediaSnapshot { app_id: app.into(), title: title.into(), playing, players, ..MediaSnapshot::default() };
        let (on, off) = (s("a", "Song", true, 2), s("a", "Song", false, 2));
        assert_eq!(paused_since(Some(&on), Some(&off), None, 50), Some(50));
        // It stays paused since then, also when another song is chosen meanwhile.
        assert_eq!(paused_since(Some(&off), Some(&off), Some(50), 90), Some(50));
        assert_eq!(paused_since(Some(&off), Some(&s("a", "Next", false, 2)), Some(50), 90), Some(50));
        assert_eq!(paused_since(Some(&off), Some(&on), Some(50), 90), None, "it plays again");
        // Found paused at the start, closed, or another player's.
        assert_eq!(paused_since(None, Some(&off), None, 50), None);
        assert_eq!(paused_since(Some(&off), None, Some(50), 90), None);
        assert_eq!(paused_since(Some(&on), Some(&s("b", "Song", false, 2)), None, 50), None);
        // A browser's playing tab is closed: its other, paused one is left.
        assert_eq!(paused_since(Some(&on), Some(&s("a", "Other tab", false, 1)), None, 50), None);
        // Another player closes: the paused song stays.
        assert_eq!(paused_since(Some(&off), Some(&s("a", "Song", false, 1)), Some(50), 90), Some(50));
    }

    #[test]
    fn each_song_is_announced_once_when_it_plays() {
        let base = playing().snap.clone().unwrap();
        let song = |title: &str, artist: &str, playing| MediaSnapshot { title: title.into(), artist: artist.into(), playing, ..base.clone() };
        let mut heard = Vec::new();
        let mut hear = |s: MediaSnapshot| new_song(&mut heard, Some(&s), false).map(|(t, a)| format!("{t}|{a}"));
        assert_eq!(hear(song("One", "A", true)).as_deref(), Some("One|A"));
        assert!(hear(song("One", "A", true)).is_none(), "only its position moved");
        assert!(hear(song("One", "A", false)).is_none() && hear(song("One", "A", true)).is_none(), "on after a pause");
        assert!(hear(song("Two", "B", false)).is_none(), "chosen while paused");
        assert_eq!(hear(song("Two", "B", true)).as_deref(), Some("Two|B"));
        assert!(hear(song(" ", "", true)).is_none(), "nothing known of it yet");
        assert_eq!(hear(song("Three", "", true)).as_deref(), Some("Three|"));
        assert_eq!(hear(song("Three", "C", true)).as_deref(), Some("Three|C"), "its artist came later");
        // A video plays in between: the song of the other player goes on.
        let video = |title: &str| MediaSnapshot { app_id: "browser".into(), ..song(title, "", true) };
        assert_eq!(hear(video("Clip")).as_deref(), Some("Clip|"));
        assert!(hear(song("Three", "C", true)).is_none() && hear(video("Clip")).is_none());
        assert!(new_song(&mut heard, None, false).is_none());
        for i in 0..20 {
            new_song(&mut heard, Some(&MediaSnapshot { app_id: i.to_string(), ..song("x", "", true) }), false);
        }
        assert_eq!(heard.len(), HEARD);
        // Paused already as the app starts, and played later: no news.
        let mut heard = Vec::new();
        new_song(&mut heard, Some(&song("Old", "D", false)), true);
        assert!(new_song(&mut heard, Some(&song("Old", "D", true)), false).is_none());
    }

    #[test]
    fn a_paused_song_stays_ten_minutes_without_lyrics_when_chosen() {
        let mut m = playing();
        m.closed_lyrics_on = true;
        m.apply_local(MusicAction::PlayPause);
        assert!(m.live().is_none(), "off at first");
        m.keep_paused = true;
        let live = m.live().expect("kept");
        assert!(!live.playing && live.lyric.is_none() && live.next_lyric_ms.is_none() && !live.has_lyrics);
        assert!(live.stays_ms.is_some_and(|ms| ms > 9 * 60_000));
        m.apply_local(MusicAction::PlayPause);
        assert!(m.live().is_some_and(|l| l.playing && l.stays_ms.is_none()));
        assert_eq!(stays_for(1_000, 1_000), Some(600_000));
        assert_eq!((stays_for(1_000, 600_999), stays_for(1_000, 601_000)), (Some(1), None));
    }

    #[test]
    fn only_the_current_tracks_synced_lines_count_for_pinning() {
        let mut m = playing();
        m.closed_lyrics_on = true;
        m.snap.as_mut().unwrap().position_ms = 0;
        // The song has lyrics even before the first line.
        let live = m.live().unwrap();
        assert!(live.has_lyrics);
        assert!(live.lyric.is_none());
        m.snap.as_mut().unwrap().title = "Another song".into();
        assert!(!m.live().unwrap().has_lyrics);
        m.lyrics.push_back((("Another song".into(), "The Paper Lanterns".into()), Vec::new(), 0));
        assert!(!m.live().unwrap().has_lyrics);
    }

    #[test]
    fn the_pin_is_only_offered_for_closed_lyrics() {
        let mut m = playing();
        for (lyrics, closed) in [(false, false), (false, true), (true, false), (true, true)] {
            m.lyrics_on = lyrics;
            m.closed_lyrics_on = closed;
            assert_eq!(m.live().unwrap().has_lyrics, lyrics && closed);
            shot::tab(PanelId::Music, |p, area, hits| {
                m.draw(p, area, hits);
                let pins = hits.iter().filter(|h| h.action == Action::TogglePinLyrics).count();
                assert_eq!(pins, usize::from(lyrics && closed));
            });
        }
    }

    #[test]
    fn the_pin_stays_clear_of_the_player_and_buttons_on_a_narrow_island() {
        let mut m = playing();
        m.closed_lyrics_on = true;
        let s = m.snap.as_mut().unwrap();
        s.app_id = "A player with a very long name.exe".into();
        s.playing = false;
        s.players = 8;
        for pinned in [false, true] {
            m.pin_closed_lyrics = pinned;
            shot::tab(PanelId::Music, |p, area, hits| {
                // At 520 the shoulders and side margins take 28 each.
                let area = RectF { w: crate::layout::OPEN_WIDTH_MIN - 56.0, ..area };
                m.draw(p, area, hits);
                let pin = hits.iter().find(|h| h.action == Action::TogglePinLyrics).unwrap();
                let (_, text, _) = row_boxes(area, area.y);
                assert!(!pin.drag && pin.rect.w > PIN_SPACE);
                assert!(pin.rect.x >= text.x && pin.rect.x + pin.rect.w <= text.x + text.w);
                for h in hits.iter().filter(|h| matches!(h.action, Action::OpenPlayer | Action::Music(MusicAction::Switch))) {
                    assert!(pin.rect.y + pin.rect.h <= h.rect.y || h.rect.x + h.rect.w <= pin.rect.x);
                }
            });
        }
    }

    #[test]
    fn redraws_fast_only_while_playing_or_a_press_fades() {
        assert_eq!(frame_interval(true, None), Some(FRAME_MS));
        assert_eq!(frame_interval(false, None), None);
        assert_eq!(frame_interval(false, Some(50)), Some(FRAME_MS));
        assert_eq!(frame_interval(false, Some(PRESS_MS + 1)), None);
    }

    #[test]
    fn press_glow_fades_out() {
        assert_eq!(press_glow(0), Some(1.0));
        let mid = press_glow(PRESS_MS / 2).unwrap();
        assert!(mid > 0.0 && mid < 1.0);
        assert_eq!(press_glow(PRESS_MS), None);
    }

    #[test]
    fn wave_phase_advances_with_time() {
        assert!(wave_phase(100) != wave_phase(400));
        assert!((0.0..std::f32::consts::TAU).contains(&wave_phase(123_456)));
    }

    #[test]
    fn skipping_restarts_the_bar_at_once() {
        for a in [MusicAction::Next, MusicAction::Prev] {
            let mut s = MediaSnapshot {
                playing: true,
                position_ms: 90_000,
                duration_ms: 200_000,
                updated_at_ms: 1_000,
                rate: 1.0,
                ..Default::default()
            };
            local_update(&mut s, a, 5_000);
            assert_eq!(estimate_position(&s, 5_000), 0);
        }
    }

    #[test]
    fn time_formats_as_minutes_and_hours() {
        // Both change at the same moment.
        assert_eq!((left_ms(10_700, 2_999), left_ms(10_700, 3_000), left_ms(0, 5)), (8_000, 7_000, 0));
        assert_eq!(fmt_time(0), "0:00");
        assert_eq!(fmt_time(187_400), "3:07");
        assert_eq!(fmt_time(3_725_000), "1:02:05");
    }

    #[test]
    fn app_names_are_friendly() {
        assert_eq!(app_name("Spotify.exe"), "Spotify");
        assert_eq!(app_name("SpotifyAB.SpotifyMusic_zpdnekdrzrea0!Spotify"), "Spotify");
        assert_eq!(app_name("Chrome"), "Chrome");
        assert_eq!(app_name("Opera.exe"), "Opera");
        assert_eq!(app_name("MSEdge"), "Edge");
        assert_eq!(app_name("308046B0AF4A39CB"), "Firefox");
        assert_eq!(app_name("Microsoft.ZuneMusic_8wekyb3d8bbwe!Microsoft.ZuneMusic"), "Media Player");
        assert_eq!(app_name("vlc.exe"), "Vlc");
    }

    #[test]
    fn the_player_row_is_found_by_program_name() {
        let app = |key: &str| AppVolume { key: key.into(), name: String::new(), level: 0.5, active: true, ..Default::default() };
        let apps = vec![app(r"c:\apps\Spotify.exe"), app(r"c:\apps\chrome.exe"), app(r"c:\apps\msedge.exe"), app(r"c:\apps\firefox.exe")];
        let key = |id| player_row(&apps, id, true, None, &|_, _| false).map(|r| r.key.as_str());
        assert_eq!(key("Spotify.exe"), Some(r"c:\apps\Spotify.exe"));
        assert_eq!(key("SpotifyAB.SpotifyMusic_zpdnekdrzrea0!Spotify"), Some(r"c:\apps\Spotify.exe"));
        assert_eq!(key("Chrome"), Some(r"c:\apps\chrome.exe"));
        assert_eq!(key("MSEdge"), Some(r"c:\apps\msedge.exe"));
        assert_eq!(key("308046B0AF4A39CB"), Some(r"c:\apps\firefox.exe"));
        assert_eq!(key("Microsoft.ZuneMusic_8wekyb3d8bbwe!Microsoft.ZuneMusic"), None);
        assert_eq!(key(""), None);
    }

    #[test]
    fn a_playing_player_that_is_silent_itself_leaves_the_slider_on_the_main_volume() {
        let app = |active| AppVolume { key: r"c:\apps\Spotifast.exe".into(), name: String::new(), level: 0.5, active, ..Default::default() };
        let player_row = |apps: &[AppVolume], id: &str, playing| player_row(apps, id, playing, None, &|_, _| false).cloned();
        // Its sound comes from another program of its own (#236): only the main volume changes it.
        assert!(player_row(&[app(false)], "Spotifast.exe", true).is_none());
        assert!(player_row(&[app(true)], "Spotifast.exe", true).is_some());
        // Paused, nothing is heard from anyone: its own row stays.
        assert!(player_row(&[app(false)], "Spotifast.exe", false).is_some());
    }

    #[test]
    fn a_silent_players_slider_moves_the_program_it_started_for_the_sound() {
        let app = |key: &str, peak: f32, pid: u32| AppVolume { key: key.into(), level: 0.5, active: true, peak, pids: vec![pid], ..Default::default() };
        // As measured by the reporter (#236): running, at peak 0, and its child plays.
        let apps = [app(r"c:\a\chrome.exe", 0.4, 30), app(r"c:\s\soloist.exe", 0.3, 20), app(r"c:\s\spotifast.exe", 0.0, 10)];
        let started = |p: &AppVolume, h: &AppVolume| descends(h.pids[0], &p.pids, &|pid| (pid == 20).then_some(10));
        let after = |apps: &[AppVolume], last: Option<&str>| player_row(apps, "Spotifast.exe", true, last, &started).map(|a| a.key.clone());
        let row = |apps: &[AppVolume]| after(apps, None);
        assert_eq!(row(&apps).as_deref(), Some(r"c:\s\soloist.exe"), "never another app's sound");
        // A silent moment: the one that played keeps the slider, and one that
        // only happens to be running doesn't take it.
        let quiet = [app(r"c:\s\soloist.exe", 0.0, 20), app(r"c:\s\spotifast.exe", 0.0, 10)];
        assert_eq!(after(&quiet, Some(r"c:\s\soloist.exe")).as_deref(), Some(r"c:\s\soloist.exe"));
        assert_eq!(row(&quiet).as_deref(), Some(r"c:\s\spotifast.exe"));
        // Paused, and as it goes on: still the one that played, whose stream
        // Windows calls inactive meanwhile.
        let resting = [AppVolume { active: false, ..app(r"c:\s\soloist.exe", 0.0, 20) }, app(r"c:\s\spotifast.exe", 0.0, 10)];
        let paused = |last| player_row(&resting, "Spotifast.exe", false, last, &started).map(|a| a.key.clone());
        assert_eq!(paused(Some(r"c:\s\soloist.exe")).as_deref(), Some(r"c:\s\soloist.exe"));
        assert_eq!(after(&resting, Some(r"c:\s\soloist.exe")).as_deref(), Some(r"c:\s\soloist.exe"));
        assert_eq!(paused(None).as_deref(), Some(r"c:\s\spotifast.exe"));
        assert_eq!(paused(Some(r"c:\a\chrome.exe")).as_deref(), Some(r"c:\s\spotifast.exe"), "another player's from before");
        // Heard itself, it keeps its own slider.
        let loud = [app(r"c:\s\soloist.exe", 0.3, 20), app(r"c:\s\spotifast.exe", 0.2, 10)];
        assert_eq!(row(&loud).as_deref(), Some(r"c:\s\spotifast.exe"));
        // A quiet moment of an ordinary player.
        assert_eq!(row(&[app(r"c:\s\spotifast.exe", 0.0, 10)]).as_deref(), Some(r"c:\s\spotifast.exe"));
    }

    #[test]
    fn a_program_started_through_another_still_belongs_to_its_player() {
        let parent = |p: u32| match p { 5 => Some(4), 4 => Some(3), 3 => Some(1), 9 => Some(9), _ => None };
        assert!(descends(5, &[3], &parent) && descends(5, &[4], &parent));
        assert!(!descends(5, &[5], &parent) && !descends(5, &[7], &parent));
        assert!(!descends(9, &[1], &parent), "a loop ends");
    }

    fn playing() -> MusicPanel {
        let (tx, _rx) = EventSender::new(Default::default());
        let mut m = MusicPanel::new(tx);
        m.snap = Some(MediaSnapshot {
            app_id: String::new(),
            title: "Evening over the hills".into(),
            artist: "The Paper Lanterns".into(),
            album: "Slow Roads".into(),
            playing: true,
            position_ms: 83_000,
            duration_ms: 214_000,
            updated_at_ms: now_ms(),
            rate: 1.0,
            art: None,
            no_seek: false,
            player: 0,
            players: 1,
        });
        m.art_accent = Some(Rgba(0xFF, 0xA8, 0x8C, 0xFF));
        m.volume = Some((0.62, false));
        m.lyrics_on = true;
        let line = |at_ms, text: &str| LyricLine { at_ms, text: text.into() };
        m.lyrics.push_back((("Evening over the hills".into(), "The Paper Lanterns".into()), vec![line(80_000, "And the lights come on below"), line(88_000, "One by one by one")], 0));
        m
    }

    #[test]
    fn a_player_that_cant_seek_has_no_bar_to_drag() {
        let seek_bars = |no_seek: bool| {
            let mut m = playing();
            if let Some(s) = m.snap.as_mut() {
                s.no_seek = no_seek;
            }
            let mut n = 0;
            shot::tab(PanelId::Music, |p, area, hits| {
                m.draw(p, area, hits);
                n = hits.iter().filter(|h| matches!(h.action, Action::Music(MusicAction::Seek(_)))).count();
            });
            n
        };
        assert_eq!(seek_bars(false), 1, "a player that seeks: the bar can be dragged");
        assert_eq!(seek_bars(true), 0, "one that can't (#244): the bar only shows where it is");
    }

    #[test]
    fn several_players_can_be_switched_between() {
        let switches = |players: usize| {
            let mut m = playing();
            if let Some(s) = m.snap.as_mut() {
                (s.player, s.players) = (players - 1, players);
            }
            let mut n = 0;
            shot::tab(PanelId::Music, |p, area, hits| {
                m.draw(p, area, hits);
                n = hits.iter().filter(|h| h.action == Action::Music(MusicAction::Switch)).count();
            });
            n
        };
        assert_eq!([switches(1), switches(2), switches(9)], [0, 1, 1]);
    }

    #[test]
    fn a_click_on_the_players_name_goes_to_it() {
        let click_areas = |app: &str, artist: &str, players: usize| {
            let mut m = playing();
            if let Some(s) = m.snap.as_mut() {
                (s.app_id, s.artist, s.players) = (app.into(), artist.into(), players);
            }
            let mut found = Vec::new();
            shot::tab(PanelId::Music, |p, area, hits| {
                m.draw(p, area, hits);
                found = hits.clone();
            });
            let of = |a: Action| found.iter().filter(|h| h.action == a).map(|h| h.rect).collect::<Vec<_>>();
            (of(Action::OpenPlayer), of(Action::Music(MusicAction::Switch)))
        };
        let (name, dots) = click_areas("Spotify.exe", "The Paper Lanterns", 3);
        assert_eq!((name.len(), dots.len()), (1, 1));
        assert!(name[0].x + name[0].w <= dots[0].x + 0.01, "the name and the dots don't share a place");
        // Without an artist the name stands on the line above.
        let (line, _) = click_areas("Chrome", "", 1);
        assert_eq!(line.len(), 1);
        assert!(line[0].y < name[0].y);
        // No app to go to, or an id that isn't sound.
        assert_eq!(click_areas("", "The Paper Lanterns", 1).0.len(), 0);
        assert_eq!(click_areas("a\"b", "The Paper Lanterns", 1).0.len(), 0);
    }

    #[test]
    #[ignore = "a picture to look at"]
    fn picture_music_players() {
        let mut m = playing();
        if let Some(s) = m.snap.as_mut() {
            (s.app_id, s.player, s.players, s.playing) = ("Spotify.exe".into(), 1, 3, false);
        }
        shot::tab_as("tab-music-players", PanelId::Music, |p, area, hits| {
            m.art = Some(shot::landscape(p, 320, 320, 0));
            m.draw(p, area, hits);
        });
    }

    #[test]
    #[ignore = "a picture for the README"]
    fn picture_music() {
        let mut m = playing();
        shot::tab(PanelId::Music, |p, area, hits| {
            m.art = Some(shot::landscape(p, 320, 320, 0));
            m.draw(p, area, hits);
        });
    }

    #[test]
    fn the_title_ends_well_before_the_buttons_at_any_width() {
        for w in [488.0, 504.0, 640.0, 760.0] {
            let area = RectF { x: 16.0, y: 46.0, w, h: 200.0 };
            let (art, text, ctl) = row_boxes(area, 60.0);
            let first_button = ctl.x + ctl.w - PREV_FROM_RIGHT - BUTTON_R;
            assert!(text.x + text.w + TEXT_GAP <= first_button, "{w}");
            assert!(text.x >= art.x + art.w + 16.0 && ctl.x + ctl.w <= area.x + area.w, "{w}");
        }
    }

    #[test]
    fn the_light_on_the_play_button_is_a_ring_around_it() {
        let area = RectF { x: 0.0, y: 0.0, w: 500.0, h: 200.0 };
        shot::take("music-light", 500, 200, |p| {
            let mut hits = Vec::new();
            p.keep_shapes();
            draw_controls(p, area, true, p.theme.accent, None, &mut hits);
            let shapes = p.take_shapes();
            let (x, y) = (area.w - PLAY_FROM_RIGHT, CONTROLS_CY);
            let (light, radius) = crate::ui::hover::target(&hits, &shapes, area, x, y).unwrap();
            assert_eq!((light.x + radius, light.y + radius), (x, y), "around the button's centre");
            assert_eq!((light.w, light.h), (2.0 * radius, 2.0 * radius), "a circle");
            assert!(radius > PLAY_R, "it can be seen around the button");
            // Clear of the buttons beside it and the volume bar under it.
            assert!(hits.iter().all(|h| h.rect == light || h.rect.x + h.rect.w <= light.x || h.rect.x >= light.x + light.w));
            assert!(light.y >= 0.0 && light.y + light.h <= ART - 21.0);
        });
    }

    #[test]
    fn the_play_button_icon_reads_on_light_and_dark_colours() {
        assert_eq!(ink_on(Rgba(0xFF, 0xA8, 0x8C, 0xFF)), ON_ACCENT);
        assert_eq!(ink_on(Rgba(0x2B, 0xE4, 0xEA, 0xFF)), ON_ACCENT);
        assert_eq!(ink_on(Rgba(0x5A, 0x2D, 0x82, 0xFF)), Rgba(0xFF, 0xFF, 0xFF, 0xFF));
    }

    #[test]
    fn the_weight_of_the_skip_icons_is_in_the_middle_of_their_light() {
        for dir in [-1.0, 1.0] {
            // A triangle's weight is a third of the way from its flat side.
            let weight = skip_sides(100.0, 9.0, dir).iter().map(|x| x + dir * 3.0).sum::<f32>() / 2.0;
            assert!((weight - 100.0).abs() < 0.001, "{dir}: {weight}");
        }
    }

    #[test]
    fn the_badge_bars_move_while_playing_and_rest_when_paused() {
        let rest = eq_bars(None);
        assert!(rest.iter().all(|h| *h == rest[0]));
        let (a, b) = (eq_bars(Some(0.4)), eq_bars(Some(2.1)));
        assert_ne!(a, b);
        assert!(a.iter().chain(&b).all(|h| (0.25..=1.0).contains(h)));
    }

    #[test]
    fn step_volume_moves_by_two_percent_per_notch_and_clamps() {
        assert!((step_volume(0.50, 120) - 0.52).abs() < 1e-6);
        assert!((step_volume(0.50, -120) - 0.48).abs() < 1e-6);
        assert!((step_volume(0.50, 60) - 0.51).abs() < 1e-6);
        assert_eq!(step_volume(0.01, -120), 0.0);
        assert_eq!(step_volume(0.99, 120), 1.0);
    }

    #[test]
    fn scrolling_over_the_music_volume_bar_changes_and_unmutes_volume() {
        let mut m = playing();
        m.volume = Some((0.50, true));
        m.volume_bar = Some(RectF { x: 100.0, y: 60.0, w: 120.0, h: 22.0 });
        // Outside the volume bar: wheel does nothing.
        m.on_hover(10.0, 10.0);
        assert!(!m.on_wheel(120));
        assert_eq!(m.volume, Some((0.50, true)));
        // Inside the volume bar: scroll up raises level and unmutes.
        m.on_hover(150.0, 70.0);
        assert!(m.on_wheel(120));
        let (lvl, muted) = m.volume.unwrap();
        assert!((lvl - 0.52).abs() < 1e-6);
        assert!(!muted);
        // Fractional scroll down works and clamps at 0.0.
        assert!(m.on_wheel(-60));
        assert!((m.volume.unwrap().0 - 0.51).abs() < 1e-6);
        m.volume = Some((0.01, false));
        assert!(m.on_wheel(-120));
        assert_eq!(m.volume.unwrap().0, 0.0);
    }

    #[test]
    #[ignore = "a picture to look at"]
    fn picture_music_long_title_paused() {
        let mut m = playing();
        if let Some(s) = m.snap.as_mut() {
            s.title = "Evening over the hills (the long version, live)".into();
            s.playing = false;
            s.app_id = "Spotify.exe".into();
        }
        shot::tab_as("tab-music-paused", PanelId::Music, |p, area, hits| {
            m.art = Some(shot::landscape(p, 320, 320, 0));
            m.draw(p, area, hits);
        });
    }

    /// The wave once round, a picture every 40 ms. It goes by the clock, so
    /// each waits a whole round and those 40 ms.
    #[test]
    #[ignore = "for scripts/film.py; takes a minute"]
    fn film_music() {
        // As in the app: the music service needs COM on the thread that drops it.
        let _ = unsafe { windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_APARTMENTTHREADED) };
        let mut m = playing();
        let start = std::time::Instant::now();
        for i in 0..(WAVE_PERIOD_MS / 40) {
            let at = std::time::Duration::from_millis(i * (WAVE_PERIOD_MS + 40));
            std::thread::sleep(at.saturating_sub(start.elapsed()));
            shot::tab_as(&format!("film-music-{i:03}"), PanelId::Music, |p, area, hits| {
                m.art = Some(shot::landscape(p, 320, 320, 0));
                m.snap.as_mut().unwrap().updated_at_ms = now_ms();
                m.draw(p, area, hits);
            });
        }
    }
}
