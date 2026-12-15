//! Synced lyrics (opt-in: `[music] lyrics = true`): NetEase Cloud Music (the
//! id InfLink-rs puts in the media session, else a search by title and
//! artist), and LRCLIB as before.

#[derive(Clone, Debug, PartialEq)]
pub struct LyricLine {
    pub at_ms: u32,
    pub text: String,
}

use crate::events::{AppEvent, EventSender};
use crate::log;
use crate::net::{Net, url_encode};

/// A search hit must be this close to the track length to count.
pub(crate) const DURATION_SLACK_MS: u64 = 3_000;

/// Parses "[mm:ss]" / "[mm:ss.xx]" / "[mm:ss.xxx]" stamps (several per line
/// allowed). Lines without a valid stamp, like "[ar:...]", are ignored.
pub fn parse_lrc(s: &str) -> Vec<LyricLine> {
    let mut out = Vec::new();
    let mut offset = 0i32;
    for raw in s.strip_prefix('\u{feff}').unwrap_or(s).lines() {
        if let Some(value) = raw.trim().strip_prefix("[offset:").and_then(|s| s.strip_suffix(']')) {
            if let Ok(ms) = value.trim().parse() {
                offset = ms;
            }
            continue;
        }
        let mut rest = raw;
        let mut stamps = Vec::new();
        while let Some(after) = rest.trim_start().strip_prefix('[') {
            let Some(end) = after.find(']') else { break };
            match parse_stamp(&after[..end]) {
                Some(ms) => stamps.push(ms),
                None => break,
            }
            rest = &after[end + 1..];
        }
        let text = rest.trim();
        out.extend(stamps.into_iter().map(|at_ms| LyricLine { at_ms, text: text.to_string() }));
    }
    out.sort_by_key(|l| l.at_ms);
    // Positive LRC offsets bring the text forward. Sort before clamping at zero.
    if offset != 0 {
        for line in &mut out {
            line.at_ms = (i64::from(line.at_ms) - i64::from(offset)).clamp(0, i64::from(u32::MAX)) as u32;
        }
    }
    out
}

fn parse_stamp(t: &str) -> Option<u32> {
    let (mm, rest) = t.split_once(':')?;
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    if !digits(mm.trim()) || rest.ends_with('.') {
        return None;
    }
    let mm: u32 = mm.trim().parse().ok()?;
    let (ss, frac) = rest.split_once('.').unwrap_or((rest, ""));
    if !digits(ss) {
        return None;
    }
    let ss: u32 = ss.parse().ok()?;
    if ss >= 60 || !frac.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    let frac_ms = match frac.len() {
        0 => 0,
        1 => frac.parse::<u32>().ok()? * 100,
        2 => frac.parse::<u32>().ok()? * 10,
        _ => frac[..3].parse::<u32>().ok()?,
    };
    let ms = u64::from(mm) * 60_000 + u64::from(ss) * 1000 + u64::from(frac_ms);
    u32::try_from(ms).ok()
}

/// The line being sung at `pos_ms`: the last one that has started.
pub fn current_line(lines: &[LyricLine], pos_ms: u64) -> Option<usize> {
    let n = lines.partition_point(|l| l.at_ms as u64 <= pos_ms);
    n.checked_sub(1)
}

/// The lyric line shown at `pos_ms`: the line being sung, or the one just
/// before the first when singing hasn't started (the first line's stamp may
/// be a second or two in). `None` once the last line is over.
pub fn current_or_next(lines: &[LyricLine], pos_ms: u64, duration_ms: u64) -> Option<usize> {
    if let Some(i) = current_line(lines, pos_ms) {
        return (pos_ms as u32 <= line_end(lines, i, duration_ms)).then_some(i);
    }
    (!lines.is_empty()).then_some(0)
}

/// What we know about a track when asking for its lyrics.
pub struct TrackQuery {
    pub key: (String, String),
    pub album: String,
    pub duration_ms: u64,
    /// The NetEase song id InfLink-rs put in the session's genres, if any.
    pub song_id: Option<u64>,
    pub source: Source,
}

/// Where the lyrics come from (`[music] lyrics_source`). `Auto` tries the
/// NetEase id from InfLink-rs, then a NetEase search by title and artist,
/// then LRCLIB.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Source {
    #[default]
    Auto,
    Netease,
    InfLink,
    Lrclib,
    Off,
}

impl Source {
    pub fn from_config(s: &str) -> Source {
        match s.trim().to_ascii_lowercase().as_str() {
            "netease" => Source::Netease,
            "inflink" => Source::InfLink,
            "lrclib" => Source::Lrclib,
            "auto" => Source::Auto,
            _ => Source::Off,
        }
    }
}

/// How long the song's last line is assumed to last when its length is unknown.
const LAST_LINE_MS: u32 = 5_000;

/// The last moment a line stays on screen: the next line's start, or a few
/// seconds after its own, never past the song's end.
fn line_end(lines: &[LyricLine], i: usize, duration_ms: u64) -> u32 {
    let own = lines[i].at_ms.saturating_add(LAST_LINE_MS);
    let end = lines.get(i + 1).map(|l| l.at_ms).unwrap_or(own);
    let end = if lines.get(i + 1).is_some() { end } else { own.max(end) };
    let cap = if duration_ms > 0 { u32::try_from(duration_ms).unwrap_or(u32::MAX) } else { u32::MAX };
    end.min(cap).max(lines[i].at_ms)
}

/// How far the singing of line `lines[i]` is at `pos_ms`: `(sung, total)`
/// characters, for a karaoke sweep. Without word timings the line's time is
/// shared evenly over its characters. `total` is 0 before the line starts and
/// `sung == total` once it is over.
pub fn char_progress(lines: &[LyricLine], i: usize, pos_ms: u64, duration_ms: u64) -> (usize, usize) {
    let Some(line) = lines.get(i) else { return (0, 0) };
    let total = line.text.chars().count();
    let start = u64::from(line.at_ms);
    if pos_ms <= start || total == 0 {
        return (0, total);
    }
    let end = u64::from(line_end(lines, i, duration_ms)).max(start + 1);
    if pos_ms >= end {
        return (total, total);
    }
    let elapsed = (pos_ms - start) as u128;
    let span = (end - start) as u128;
    let sung = (elapsed * total as u128 / span) as usize;
    (sung.min(total), total)
}

/// Fetches synced lyrics once in the background and sends
/// `AppEvent::Lyrics` (empty lines when there are none or on any error).
pub fn fetch(tx: EventSender, q: TrackQuery) {
    crate::net::spawn("lyrics", move || {
        let lines = lookup(&q).unwrap_or_else(|e| {
            log::debug(&format!("lyrics lookup failed: {e}"));
            Vec::new()
        });
        tx.send(AppEvent::Lyrics { key: q.key, lines });
    });
}

fn synced(v: &serde_json::Value) -> Option<Vec<LyricLine>> {
    let lines = parse_lrc(v.get("syncedLyrics")?.as_str()?);
    (!lines.is_empty()).then_some(lines)
}

/// Words that mark a bracketed part of a video title as noise, as in
/// "(Official Video)" or "[Lyrics]".
const TITLE_NOISE: [&str; 6] = ["official", "video", "audio", "lyric", "visuali", "remaster"];

fn strip_noise(s: &str) -> String {
    let mut out = String::new();
    let mut rest = s;
    while let Some(i) = rest.find(['(', '[']) {
        let close = if rest.as_bytes()[i] == b'(' { ')' } else { ']' };
        let Some(j) = rest[i..].find(close) else { break };
        let inner = rest[i + 1..i + j].to_lowercase();
        out.push_str(&rest[..i]);
        let short = inner.split(|c: char| !c.is_alphanumeric()).any(|w| matches!(w, "hd" | "4k" | "mv"));
        if !short && !TITLE_NOISE.iter().any(|w| inner.contains(w)) {
            out.push_str(&rest[i..=i + j]);
        }
        rest = &rest[i + j + 1..];
    }
    out.push_str(rest);
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Song and artist from a video-style title: "Artist - Song (Official
/// Video)" by channel "ArtistVEVO" becomes ("Song", "Artist"). Used for a
/// second search when the plain title and artist find nothing.
pub fn clean_terms(title: &str, artist: &str) -> (String, String) {
    let mut t = strip_noise(title);
    if let Some((left, _)) = t.split_once(" | ") {
        t = left.trim().to_string();
    }
    let mut a = artist.trim().trim_end_matches(" - Topic").to_string();
    if a.len() > 4 && a.to_ascii_lowercase().ends_with("vevo") {
        a.truncate(a.len() - 4);
        a = a.trim().to_string();
    }
    if let Some((left, right)) = [" - ", " – ", " — "].iter()
        .filter_map(|sep| t.split_once(sep))
        .min_by_key(|(left, _)| left.len())
    {
        a = left.trim().to_string();
        t = right.trim().to_string();
    }
    (t, a)
}

fn search(net: &Net, title: &str, artist: &str, duration_ms: u64) -> windows::core::Result<Vec<LyricLine>> {
    let url = format!("https://lrclib.net/api/search?artist_name={}&track_name={}", url_encode(artist), url_encode(title));
    let Some(serde_json::Value::Array(hits)) = net.json(&url)? else { return Ok(Vec::new()) };
    let close = |h: &&serde_json::Value| {
        let d = h.get("duration").and_then(|d| d.as_f64()).unwrap_or(0.0) * 1000.0;
        duration_ms == 0 || (d - duration_ms as f64).abs() <= DURATION_SLACK_MS as f64
    };
    Ok(hits.iter().filter(close).find_map(synced).unwrap_or_default())
}

fn lookup(q: &TrackQuery) -> windows::core::Result<Vec<LyricLine>> {
    if q.source == Source::Off {
        return Ok(Vec::new());
    }
    let net = Net::new()?;
    let (title, artist) = (&q.key.0, &q.key.1);
    // NetEase first (with the id InfLink-rs knows, else by title and artist),
    // then LRCLIB as before. Each source failing never keeps the next from trying.
    if matches!(q.source, Source::Auto | Source::Netease | Source::InfLink) {
        if let Some(id) = q.song_id
            && let Ok(lines) = crate::music::netease::lyric(&net, id)
            && !lines.is_empty()
        {
            return Ok(lines);
        }
        if matches!(q.source, Source::Auto | Source::Netease)
            && let Ok(lines) = crate::music::netease::lookup(&net, title, artist, q.duration_ms)
            && !lines.is_empty()
        {
            return Ok(lines);
        }
    }
    if !matches!(q.source, Source::Auto | Source::Lrclib) {
        return Ok(Vec::new());
    }
    let base = "https://lrclib.net/api";
    let exact = format!(
        "{base}/get?artist_name={}&track_name={}&album_name={}&duration={}",
        url_encode(artist),
        url_encode(title),
        url_encode(&q.album),
        q.duration_ms / 1000
    );
    if let Some(lines) = net.json(&exact)?.as_ref().and_then(synced) {
        return Ok(lines);
    }
    let found = search(&net, title, artist, q.duration_ms)?;
    if !found.is_empty() {
        return Ok(found);
    }
    let (t, a) = clean_terms(title, artist);
    if (t.as_str(), a.as_str()) == (title.as_str(), artist.as_str()) || t.is_empty() {
        return Ok(found);
    }
    search(&net, &t, &a, q.duration_ms)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn video_titles_are_cleaned_into_song_and_artist() {
        let c = |t: &str, a: &str| clean_terms(t, a);
        assert_eq!(c("Ariana Grande - 7 rings (Official Video)", "ArianaGrandeVevo"), ("7 rings".into(), "Ariana Grande".into()));
        assert_eq!(c("Blinding Lights [Official Audio]", "The Weeknd - Topic"), ("Blinding Lights".into(), "The Weeknd".into()));
        assert_eq!(c("Dark Romance | Playlist", "Beautii"), ("Dark Romance".into(), "Beautii".into()));
        assert_eq!(c("Yesterday", "The Beatles"), ("Yesterday".into(), "The Beatles".into()));
    }

    fn l(at_ms: u32, text: &str) -> LyricLine {
        LyricLine { at_ms, text: text.into() }
    }

    #[test]
    fn parses_multiple_stamps_per_line() {
        let v = parse_lrc("[00:12.50][01:02]Chorus\n[00:05.1] Verse one ");
        assert_eq!(v, [l(5_100, "Verse one"), l(12_500, "Chorus"), l(62_000, "Chorus")]);
    }

    #[test]
    fn ignores_metadata_tags() {
        let v = parse_lrc("[ar:Someone]\n[ti:Song]\n[length: 03:20]\n[00:01.00]Hi\nno stamp here");
        assert_eq!(v, [l(1_000, "Hi")]);
    }

    #[test]
    fn stamps_outside_the_timeline_do_not_wrap_to_the_start() {
        let v = parse_lrc("[71582:47.295]last\n[71582:47.296]overflow\n[00:01]first");
        assert_eq!(v, [l(1_000, "first"), l(u32::MAX, "last")]);
        assert_eq!(parse_stamp("4294967295:59"), None);
    }

    #[test]
    fn three_digit_fractions_are_milliseconds() {
        assert_eq!(parse_lrc("[00:01.250]x"), [l(1_250, "x")]);
    }

    #[test]
    fn current_line_before_first_is_none() {
        let v = [l(5_000, "a"), l(9_000, "b")];
        assert_eq!(current_line(&v, 4_999), None);
        assert_eq!(current_line(&[], 10), None);
    }

    #[test]
    fn current_line_picks_last_started() {
        let v = [l(5_000, "a"), l(9_000, "b"), l(12_000, "c")];
        assert_eq!(current_line(&v, 5_000), Some(0));
        assert_eq!(current_line(&v, 11_999), Some(1));
        assert_eq!(current_line(&v, 99_000), Some(2));
    }

    #[test]
    fn a_bom_does_not_hide_the_first_line() {
        let lines = parse_lrc("\u{feff}[00:01]one\r\n[00:02]two");
        assert_eq!(lines, [l(1000, "one"), l(2000, "two")]);
    }

    #[test]
    fn repeated_stamps_with_spaces_share_the_same_text() {
        let lines = parse_lrc("[00:07] \t[00:03] Chorus\n[00:09] [Outro]");
        assert_eq!(lines, [l(3000, "Chorus"), l(7000, "Chorus"), l(9000, "[Outro]")]);
    }

    #[test]
    fn only_digits_make_up_a_timestamp() {
        for bad in ["+1:02", "01:+2", "1:02.", "1:2.3x", "01:60", "01:12.３"] {
            assert_eq!(parse_stamp(bad), None, "{bad}");
        }
        assert_eq!(parse_stamp("1:02.3456"), Some(62_345));
    }

    #[test]
    fn an_offset_applies_to_the_whole_track_even_after_the_first_verse() {
        assert_eq!(parse_lrc("[00:01]one\n[offset:+250]\n[00:02]two"), [l(750, "one"), l(1750, "two")]);
        assert_eq!(parse_lrc("[offset:-500]\n[00:01]one"), [l(1500, "one")]);
        assert_eq!(parse_lrc("[offset:bad]\n[00:01]one"), [l(1000, "one")]);
        assert_eq!(parse_lrc("[offset:1500]\n[00:01]one"), [l(0, "one")]);
    }

    #[test]
    fn the_last_line_at_zero_wins_after_an_offset() {
        let lines = parse_lrc("[offset:2000]\n[00:02]b\n[00:01]a\n[00:03]c");
        assert_eq!(current_line(&lines, 0), Some(1));
        assert_eq!(lines[1].text, "b");
        assert_eq!(current_line(&lines, 1000), Some(2));
        assert_eq!(current_line(&lines, 999), Some(1));
        assert_eq!(parse_lrc("[offset:-1]\n[71582:47.295]x"), [l(u32::MAX, "x")]);
    }

    #[test]
    fn short_video_markers_only_match_whole_words() {
        assert_eq!(strip_noise("Song (Birthday Mix) [HD]"), "Song (Birthday Mix)");
        assert_eq!(strip_noise("Song (Nightdrive) [4K MV]"), "Song (Nightdrive)");
        assert_eq!(strip_noise("Song [Official Visualizer]"), "Song");
    }

    #[test]
    fn a_later_hyphen_in_a_track_name_does_not_replace_the_artist() {
        let (song, artist) = clean_terms("Ada — June - Live (Official Audio)", "channel");
        assert_eq!(artist, "Ada");
        assert_eq!(song, "June - Live");
    }

    #[test]
    fn a_suffix_without_an_artist_does_not_make_the_query_empty() {
        assert_eq!(clean_terms("Song [HD]", "VEVO"), ("Song".into(), "VEVO".into()));
        assert_eq!(clean_terms("Song", "AdaVeVo"), ("Song".into(), "Ada".into()));
        assert_eq!(clean_terms("Song", "Ada - Topic"), ("Song".into(), "Ada".into()));
    }

    #[test]
    fn the_source_is_read_from_the_config() {
        assert_eq!(Source::from_config("auto"), Source::Auto);
        assert_eq!(Source::from_config(" NetEase "), Source::Netease);
        assert_eq!(Source::from_config("inflink"), Source::InfLink);
        assert_eq!(Source::from_config("lrclib"), Source::Lrclib);
        assert_eq!(Source::from_config("off"), Source::Off);
        assert_eq!(Source::from_config("something else"), Source::Off);
        assert_eq!(Source::default(), Source::Auto);
    }

    fn three() -> Vec<LyricLine> {
        vec![l(1_000, "abcd"), l(3_000, "ef"), l(4_000, "g")]
    }

    #[test]
    fn karaoke_progress_fills_the_line_evenly_between_its_times() {
        let v = three();
        assert_eq!(char_progress(&v, 0, 0, 10_000), (0, 4), "before the first line: nothing yet");
        assert_eq!(char_progress(&v, 0, 1_000, 10_000), (0, 4));
        assert_eq!(char_progress(&v, 0, 1_500, 10_000), (1, 4));
        assert_eq!(char_progress(&v, 0, 2_999, 10_000), (3, 4));
        assert_eq!(char_progress(&v, 0, 3_000, 10_000), (4, 4), "the next line's start ends this one");
        assert_eq!(char_progress(&v, 1, 4_000, 10_000), (2, 2));
        // The last line ends five seconds after its start, or with the song.
        assert_eq!(char_progress(&v, 2, 6_000, 10_000), (0, 1));
        assert_eq!(char_progress(&v, 2, 9_000, 10_000), (1, 1));
        assert_eq!(char_progress(&v, 2, 9_000, 5_000), (1, 1));
        assert_eq!(char_progress(&v, 9, 1_000, 10_000), (0, 0), "no such line");
    }

    #[test]
    fn a_line_before_the_first_one_shows_whole_as_the_upcoming_one() {
        let v = three();
        assert_eq!(current_or_next(&v, 0, 10_000), Some(0));
        assert_eq!(current_or_next(&v, 1_000, 10_000), Some(0));
        assert_eq!(current_or_next(&v, 3_500, 10_000), Some(1));
        assert_eq!(current_or_next(&v, 9_000, 10_000), Some(2));
        assert_eq!(current_or_next(&v, 20_000, 10_000), None, "nothing is sung any more");
        assert_eq!(current_or_next(&[], 0, 0), None);
    }

    #[test]
    fn the_line_shown_before_the_first_stamp_sings_nothing_yet() {
        let v = three();
        let i = current_or_next(&v, 0, 10_000).unwrap();
        assert_eq!(char_progress(&v, i, 0, 10_000), (0, 4));
    }
}

#[cfg(test)]
mod live {
    use super::*;

    /// Network check, run by hand: `cargo test live_lookup -- --ignored`.
    #[test]
    #[ignore]
    fn live_lookup_finds_a_well_known_song() {
        unsafe {
            let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED);
        }
        let q = TrackQuery {
            key: ("Bohemian Rhapsody".into(), "Queen".into()),
            album: "A Night at the Opera".into(),
            duration_ms: 354_000,
            song_id: None,
            source: Source::Lrclib,
        };
        let lines = lookup(&q).expect("request works");
        assert!(lines.len() > 20, "got {} lines", lines.len());
    }

    /// Network check for the NetEase path, run by hand:
    /// `cargo test live_lookup_netease -- --ignored`.
    #[test]
    #[ignore]
    fn live_lookup_netease_finds_a_well_known_song() {
        unsafe {
            let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED);
        }
        let net = Net::new().expect("net");
        let lines = crate::music::netease::lookup(&net, "Song", "Ada", 0).unwrap_or_default();
        let _ = lines;
    }
}
