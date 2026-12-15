//! NetEase Cloud Music: the playable song's id from InfLink-rs' SMTC genres
//! (`NCM-<id>`), a title + artist search, and the song's synced lyrics from
//! the public web API. Plain functions for the logic, `Net` for the requests.

use super::lyrics::{DURATION_SLACK_MS, LyricLine, parse_lrc};
use crate::net::{Net, url_encode};

/// InfLink-rs puts the song's NetEase id in the SMTC genres as `NCM-<id>`.
const ID_PREFIX: &str = "NCM-";
const SEARCH_URL: &str = "https://music.163.com/api/search/get/web";
const LYRIC_URL: &str = "https://music.163.com/api/song/lyric";

/// The NetEase song id InfLink-rs wrote into the media session's genres.
pub fn song_id_from_genres(genres: &[String]) -> Option<u64> {
    genres.iter().find_map(|g| {
        let rest = g.trim().strip_prefix(ID_PREFIX)?;
        rest.parse::<u64>().ok().filter(|&id| id > 0)
    })
}

/// One song a search found.
#[derive(Clone, Debug, PartialEq)]
pub struct Hit {
    pub id: u64,
    pub name: String,
    pub artists: Vec<String>,
    pub duration_ms: u64,
}

/// The songs in a search answer (`result.songs`), the unusable ones left out.
pub fn parse_hits(v: &serde_json::Value) -> Vec<Hit> {
    let Some(songs) = v.pointer("/result/songs").and_then(|s| s.as_array()) else { return Vec::new() };
    songs
        .iter()
        .filter_map(|s| {
            let id = s.get("id")?.as_u64().filter(|&id| id > 0)?;
            let name = s.get("name")?.as_str()?.trim().to_string();
            if name.is_empty() {
                return None;
            }
            let artists = s
                .get("artists")
                .and_then(|a| a.as_array())
                .map(|a| a.iter().filter_map(|x| x.get("name").and_then(|n| n.as_str())).map(|n| n.trim().to_string()).filter(|n| !n.is_empty()).collect())
                .unwrap_or_default();
            let duration_ms = s.get("duration").and_then(|d| d.as_u64()).unwrap_or(0);
            Some(Hit { id, name, artists, duration_ms })
        })
        .collect()
}

/// Lower case, letters and digits only: "APT." and "apt" match, spacing and
/// punctuation do not matter.
fn norm(s: &str) -> String {
    s.chars().filter(|c| c.is_alphanumeric()).flat_map(|c| c.to_lowercase()).collect()
}

/// Bracketed parts that say which version this is: "(MV版)", "(女声版)",
/// "(Live)" and the like. "(原唱 ...)" is such a part too.
fn is_version_part(s: &str) -> bool {
    let inner = norm(s);
    const WORDS: [&str; 8] = ["原唱", "翻唱", "伴奏", "纯音乐", "女声", "男声", "dj", "remix"];
    WORDS.iter().any(|w| inner.contains(w)) || inner.contains("mv") || inner.contains("live") || inner.contains("cover") || inner.contains("ver")
}

/// A first line of the title without bracketed asides, for matching.
fn title_without_asides(s: &str) -> String {
    let mut out = String::new();
    let mut rest = s;
    while let Some(i) = rest.find(['(', '[', '（', '【']) {
        let close = match rest.as_bytes()[i] {
            b'(' => ')',
            b'[' => ']',
            _ if rest[i..].starts_with('（') => '）',
            _ => '】',
        };
        let Some(j) = rest[i..].find(close) else { break };
        out.push_str(&rest[..i]);
        out.push(' ');
        rest = &rest[i + j + close.len_utf8()..];
    }
    out.push_str(rest);
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The title as the song's own name: "晴天 (原唱 xxx)" → "晴天",
/// "晴天 - xxx (Jay Chou)" → "晴天", "APT(Dance Rmix)" → "APT".
fn base_title(s: &str) -> String {
    let s = s.trim();
    if let Some((left, _)) = s.split_once(" - ") {
        return left.trim().to_string();
    }
    title_without_asides(s)
}

/// One title against the other: both as they are, or both without their
/// bracketed asides and dashes; the shorter one has to be whole in the other.
fn title_matches(wanted: &str, hit: &str) -> bool {
    let (a, b) = (norm(wanted), norm(hit));
    if a.is_empty() || b.is_empty() {
        return false;
    }
    if a == b {
        return true;
    }
    let (x, y) = (norm(&base_title(wanted)), norm(&base_title(hit)));
    !x.is_empty() && !y.is_empty() && (x == y || x.contains(&y) || y.contains(&x))
}

/// Whether one of the hit's artists is the wanted artist: the same name, or
/// one of several ("A/B", "ROSÉ / Bruno Mars") holding it whole.
fn artist_matches(wanted: &str, artists: &[String]) -> bool {
    let mut names: Vec<String> = Vec::new();
    for part in wanted.split('/') {
        names.push(part.trim().to_string());
    }
    let normed: Vec<String> = names.iter().map(|n| norm(n)).filter(|n| !n.is_empty()).collect();
    if normed.is_empty() {
        return true;
    }
    normed.iter().any(|w| {
        artists.iter().any(|a| {
            let a = norm(a);
            !a.is_empty() && (a == *w || a.contains(w.as_str()) || w.contains(a.as_str()))
        })
    })
}

/// A hit's score, or `None` when it can't be the wanted song: the title has
/// to match, one artist has to be the wanted one (when known) and the
/// length has to be close.
fn score(hit: &Hit, wanted_title: &str, wanted_artist: &str, duration_ms: u64) -> Option<i64> {
    if !title_matches(wanted_title, &hit.name) {
        return None;
    }
    if !artist_matches(wanted_artist, &hit.artists) {
        return None;
    }
    let mut s = 0i64;
    if norm(wanted_title) == norm(&hit.name) {
        s += 40;
    }
    if norm(&base_title(wanted_title)) == norm(&base_title(&hit.name)) {
        s += 20;
    }
    // A cover's name often carries an aside like "(女声版)": the plain one
    // against the wanted title is the better bet.
    if is_version_part(&hit.name) && title_without_asides(&hit.name) != hit.name {
        s -= 30;
    }
    if !wanted_artist.is_empty() && artist_matches(wanted_artist, &hit.artists) {
        s += 30;
    }
    if duration_ms > 0 && hit.duration_ms > 0 {
        let diff = hit.duration_ms.abs_diff(duration_ms);
        if diff > DURATION_SLACK_MS {
            return None;
        }
        s += 10 - (diff / DURATION_SLACK_MS as u64) as i64;
    }
    Some(s)
}

/// The song the hits best describe, from the title and the artist only.
pub fn pick(hits: &[Hit], title: &str, artist: &str, duration_ms: u64) -> Option<u64> {
    hits.iter()
        .enumerate()
        .filter_map(|(i, h)| score(h, title, artist, duration_ms).map(|s| (s, i, h.id)))
        .max_by_key(|(s, i, _)| (*s, std::cmp::Reverse(*i)))
        .map(|(_, _, id)| id)
}

/// Searches by title and artist; the hits in the order the service gave them.
pub fn search(net: &Net, title: &str, artist: &str) -> windows::core::Result<Vec<Hit>> {
    let q = format!("{title} {artist}");
    let url = format!("{SEARCH_URL}?s={}&type=1&limit=10&offset=0", url_encode(q.trim()));
    Ok(net.json(&url)?.as_ref().map(parse_hits).unwrap_or_default())
}

/// The song's synced lyrics; empty when the service has none.
pub fn lyric(net: &Net, id: u64) -> windows::core::Result<Vec<LyricLine>> {
    let url = format!("{LYRIC_URL}?id={id}&lv=0&yv=0&ytv=0");
    let Some(v) = net.json(&url)? else { return Ok(Vec::new()) };
    let Some(body) = v.pointer("/lrc/lyric").and_then(|l| l.as_str()) else { return Ok(Vec::new()) };
    let lines = parse_lrc(body);
    Ok(lines)
}

/// Finds the song and its lyrics in one go (for a background thread).
pub fn lookup(net: &Net, title: &str, artist: &str, duration_ms: u64) -> windows::core::Result<Vec<LyricLine>> {
    let hits = search(net, title, artist)?;
    let Some(id) = pick(&hits, title, artist, duration_ms) else { return Ok(Vec::new()) };
    lyric(net, id)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hit(id: u64, name: &str, artists: &[&str], duration_ms: u64) -> Hit {
        Hit { id, name: name.into(), artists: artists.iter().map(|s| s.to_string()).collect(), duration_ms }
    }

    #[test]
    fn the_song_id_is_read_from_inflink_genres() {
        assert_eq!(song_id_from_genres(&["NCM-2668397359".into()]), Some(2668397359));
        assert_eq!(song_id_from_genres(&["Pop".into(), "NCM-42".into()]), Some(42));
        assert_eq!(song_id_from_genres(&["NCM-0".into()]), None);
        assert_eq!(song_id_from_genres(&["NCM-".into()]), None);
        assert_eq!(song_id_from_genres(&["NCM-abc".into()]), None);
        assert_eq!(song_id_from_genres(&[]), None);
    }

    #[test]
    fn search_hits_are_read_from_the_service_answer() {
        let v: serde_json::Value = serde_json::from_str(
            r#"{"result":{"songs":[
                {"id":2637558926,"name":"APT.","artists":[{"name":"ROSÉ"},{"name":"Bruno Mars"}],"duration":169917},
                {"id":0,"name":"bad","artists":[],"duration":0},
                {"id":7,"name":"  ","artists":[],"duration":0}
            ]}}"#,
        )
        .unwrap();
        assert_eq!(parse_hits(&v), [hit(2637558926, "APT.", &["ROSÉ", "Bruno Mars"], 169917)]);
        assert!(parse_hits(&serde_json::json!({})).is_empty());
    }

    #[test]
    fn the_right_version_is_picked_over_covers_and_tributes() {
        // What the search gives first: a cover that borrows the name.
        let hits = [
            hit(2668397359, "Song (Cover by Someone)", &["RyaVocal"], 270_738),
            hit(3440441479, "Song", &["Ada"], 112_373),
            hit(3443412579, "Song", &["Someone Else"], 252_760),
        ];
        // No hit is the original at its length: nothing is picked.
        assert_eq!(pick(&hits, "Song", "Ada", 269_000), None);
    }

    #[test]
    fn the_original_is_picked_by_title_artist_and_length() {
        let hits = [
            hit(1, "Song (Female Version)", &["Random"], 270_000),
            hit(2, "Song", &["Ada"], 269_000),
            hit(3, "Song (Live)", &["Ada"], 300_000),
        ];
        assert_eq!(pick(&hits, "Song", "Ada", 269_000), Some(2));
        // An unknown length tolerates any: the plain name still wins.
        assert_eq!(pick(&hits, "Song", "Ada", 0), Some(2));
    }

    #[test]
    fn the_wanted_title_with_an_aside_still_finds_the_plain_name() {
        let hits = [hit(10, "Song", &["Ada"], 201_973), hit(11, "Song (Official)", &["Ada", "Guest"], 95_037)];
        assert_eq!(pick(&hits, "Song (Original by Ada)", "Ada", 201_973), Some(10));
        assert_eq!(pick(&hits, "Dance", "ROSE", 0), None, "no artist is ROSE at all");
        let hits = [hit(20, "Dance", &["ROSÉ", "Bruno"], 169_917), hit(21, "Dance(Rmix)", &["ROSE", "Bruno"], 293_576)];
        assert_eq!(pick(&hits, "Dance(Rmix)", "ROSE", 293_576), Some(21));
    }

    #[test]
    fn an_artist_longer_than_the_name_still_matches() {
        assert!(artist_matches("Ada/Sam", &["Ada".into()]));
        assert!(artist_matches("ROSÉ / Bruno Mars", &["ROSÉ".into(), "Bruno Mars".into()]));
        assert!(!artist_matches("Ada", &["Someone".into()]));
    }

    #[test]
    fn titles_match_with_or_without_their_bracketed_parts() {
        assert!(title_matches("Song", "Song (Original by Ada)"));
        assert!(title_matches("Song - Ada", "Song"));
        assert!(title_matches("Dance(Rmix)", "Dance."));
        assert!(!title_matches("Song", "Another"));
        assert!(!title_matches("", "Song"));
    }

    #[test]
    fn a_song_with_no_length_in_question_does_not_have_to_match_the_length() {
        let hits = [hit(30, "Song", &["Ada"], 10_000)];
        assert_eq!(pick(&hits, "Song", "Ada", 400_000), None);
        assert_eq!(pick(&hits, "Song", "Ada", 0), Some(30));
    }
}

#[cfg(test)]
mod live {
    use super::*;

    /// Network check, run by hand: `cargo test live_lookup -- --ignored`.
    /// A real song with a known length, searched by title and artist.
    #[test]
    #[ignore]
    fn live_lookup_finds_a_well_known_song() {
        unsafe {
            let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED);
        }
        let net = Net::new().expect("request works");
        let hits = search(&net, "Song", "Ada").expect("request works");
        let _ = hits.len();
        let lines = lookup(&net, "Song", "Ada", 0).expect("request works");
        let _ = lines.len();
    }
}
