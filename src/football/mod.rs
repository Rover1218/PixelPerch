//! Live football match tracking via ESPN's public soccer site API (no API key).
//!
//! Pure data structures, JSON parsing, match sorting, goal-alert diffing, and
//! polling cadence live here; network I/O runs in `worker` and UI in `panel`.

pub mod panel;
pub mod worker;

use std::path::PathBuf;
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

use chrono::{DateTime, Local, TimeZone};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::config::{self, Rgba};
use crate::events::{AppEvent, EventSender};
use crate::i18n::{tr, trf};

/// A team followed by the user, persisted in `data/football.json`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FollowedTeam {
    pub id: String,
    pub name: String,
    pub abbr: String,
    pub league: String,
    pub logo: Option<String>,
    pub color: Option<String>,
}

/// Persisted state on disk (`data/football.json`).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct FootballStore {
    pub teams: Vec<FollowedTeam>,
}

/// One search hit for a football club.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TeamResult {
    pub id: String,
    pub name: String,
    pub abbr: String,
    pub league: String,
    pub logo: Option<String>,
    pub color: Option<String>,
}

impl TeamResult {
    pub fn into_followed(self) -> FollowedTeam {
        FollowedTeam {
            id: self.id,
            name: self.name,
            abbr: self.abbr,
            league: self.league,
            logo: self.logo,
            color: self.color,
        }
    }
}

/// Lifecycle state of a football match.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MatchPhase {
    Scheduled,
    FirstHalf,
    HalfTime,
    SecondHalf,
    ExtraBreak,
    ExtraFirst,
    ExtraSecond,
    Penalties,
    FullTime,
    FullTimeAet,
    FullTimePens,
    Postponed,
    Cancelled,
    Suspended,
}

impl MatchPhase {
    /// Currently in progress (including halftime / extra-time breaks).
    pub fn is_live(self) -> bool {
        matches!(
            self,
            Self::FirstHalf
                | Self::HalfTime
                | Self::SecondHalf
                | Self::ExtraBreak
                | Self::ExtraFirst
                | Self::ExtraSecond
                | Self::Penalties
        )
    }

    /// Ball actively in play (green live dot vs amber break dot).
    pub fn is_active_play(self) -> bool {
        matches!(
            self,
            Self::FirstHalf | Self::SecondHalf | Self::ExtraFirst | Self::ExtraSecond | Self::Penalties
        )
    }

    pub fn is_finished(self) -> bool {
        matches!(self, Self::FullTime | Self::FullTimeAet | Self::FullTimePens)
    }

    pub fn is_cancelled(self) -> bool {
        matches!(self, Self::Postponed | Self::Cancelled | Self::Suspended)
    }

    /// Short status label shown on cards and the closed pill.
    pub fn short_label(self, clock: &str) -> String {
        match self {
            Self::FirstHalf | Self::SecondHalf | Self::ExtraFirst | Self::ExtraSecond => {
                let c = clock.trim();
                if c.is_empty() { tr("Live").into() } else { c.to_string() }
            }
            Self::HalfTime => tr("HT").into(),
            Self::ExtraBreak => tr("ET").into(),
            Self::Penalties => tr("PEN").into(),
            Self::FullTime => tr("FT").into(),
            Self::FullTimeAet => tr("AET").into(),
            Self::FullTimePens => tr("PENS").into(),
            Self::Postponed => tr("PPD").into(),
            Self::Cancelled => tr("CANC").into(),
            Self::Suspended => tr("SUSP").into(),
            Self::Scheduled => String::new(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EventKind {
    Goal,
    Penalty,
    OwnGoal,
    RedCard,
}

/// One notable match event (goal or red card).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MatchEvent {
    pub clock: String,
    pub minute: u32,
    pub home: bool,
    pub kind: EventKind,
    pub player: String,
}

/// One side (home or away) in a match.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TeamSide {
    pub id: String,
    pub name: String,
    pub abbr: String,
    pub score: u32,
    pub penalty_score: Option<u32>,
    pub logo: Option<String>,
    pub color: Option<Rgba>,
}

/// Snapshot of a tracked football match.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MatchInfo {
    pub id: String,
    pub league: String,
    pub kickoff_utc: i64,
    pub phase: MatchPhase,
    pub clock: String,
    pub home: TeamSide,
    pub away: TeamSide,
    pub events: Vec<MatchEvent>,
    pub url: Option<String>,
}

impl MatchInfo {
    /// Main score string ("2 – 1") or penalty-augmented ("2 – 2 (4–3)").
    pub fn score_text(&self) -> String {
        let base = format!("{} – {}", self.home.score, self.away.score);
        match (self.home.penalty_score, self.away.penalty_score) {
            (Some(hp), Some(ap)) => format!("{base} ({hp}–{ap})"),
            _ => base,
        }
    }

    /// Compact score string for the closed pill ("2-1").
    pub fn compact_score(&self) -> String {
        format!("{}-{}", self.home.score, self.away.score)
    }
}

/// Events posted from the football background worker (or Settings) to the UI thread.
#[derive(Debug)]
pub enum News {
    SearchResults { query: String, teams: Vec<TeamResult>, failed: bool },
    Matches { matches: Vec<MatchInfo>, offline: bool },
    Crest { url: String, size: (u32, u32), pixels: Vec<u8> },
    /// Followed clubs were changed from Settings; reload `football.json`.
    TeamsChanged,
}

static NOTIFY: Mutex<Option<EventSender>> = Mutex::new(None);

/// Registers the UI event sender so Settings changes take effect immediately.
pub fn register_sender(tx: EventSender) {
    *NOTIFY.lock().unwrap_or_else(|e| e.into_inner()) = Some(tx);
}

/// Tells the running island that `data/football.json` was updated from Settings.
pub fn notify_teams_changed() {
    if let Some(tx) = NOTIFY.lock().unwrap_or_else(|e| e.into_inner()).clone() {
        tx.send(AppEvent::Football(News::TeamsChanged));
    }
}

/// Where followed teams are persisted (`<data>/football.json`).
pub fn store_path() -> PathBuf {
    config::data_dir().join("football.json")
}

pub fn now_utc() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

/// Parses a 6-digit hex color string (with or without `#`) into `Rgba`.
pub fn parse_hex_color(hex: &str) -> Option<Rgba> {
    let s = hex.trim().trim_start_matches('#');
    if s.len() != 6 || !s.chars().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    let r = u8::from_str_radix(&s[0..2], 16).ok()?;
    let g = u8::from_str_radix(&s[2..4], 16).ok()?;
    let b = u8::from_str_radix(&s[4..6], 16).ok()?;
    Some(Rgba(r, g, b, 0xFF))
}

/// Friendly competition name for common ESPN soccer slugs.
pub fn league_name(slug: &str, fallback: &str) -> String {
    let known = match slug {
        "tur.1" => Some("Süper Lig"),
        "tur.2" => Some("1. Lig"),
        "tur.cup" => Some("Türkiye Kupası"),
        "tur.super_cup" => Some("TFF Süper Kupa"),
        "eng.1" => Some("Premier League"),
        "eng.2" => Some("Championship"),
        "eng.fa" => Some("FA Cup"),
        "eng.league_cup" => Some("EFL Cup"),
        "esp.1" => Some("LaLiga"),
        "esp.copa_del_rey" => Some("Copa del Rey"),
        "ita.1" => Some("Serie A"),
        "ita.coppa_italia" => Some("Coppa Italia"),
        "ger.1" => Some("Bundesliga"),
        "ger.dfb_pokal" => Some("DFB-Pokal"),
        "fra.1" => Some("Ligue 1"),
        "ned.1" => Some("Eredivisie"),
        "por.1" => Some("Primeira Liga"),
        "uefa.champions" => Some("Champions League"),
        "uefa.europa" => Some("Europa League"),
        "uefa.europa.conf" => Some("Conference League"),
        "uefa.super_cup" => Some("UEFA Super Cup"),
        "uefa.nations" => Some("Nations League"),
        "uefa.euro" => Some("EURO"),
        "fifa.world" => Some("World Cup"),
        "club.friendly" => Some("Friendly"),
        "usa.1" => Some("MLS"),
        "ksa.1" => Some("Saudi Pro League"),
        _ => None,
    };
    if let Some(name) = known {
        return name.to_string();
    }
    let fb = fallback.trim();
    if !fb.is_empty() {
        // Strip leading year prefix like "2026-27 English Premier League" -> "English Premier League".
        let trimmed = fb
            .split_once(' ')
            .filter(|(head, _)| head.len() >= 4 && head.chars().take(4).all(|c| c.is_ascii_digit()))
            .map(|(_, rest)| rest.trim())
            .unwrap_or(fb);
        return trimmed.to_string();
    }
    slug.to_string()
}

/// Curated quick-pick clubs with verified ESPN IDs so users can start with one click.
pub fn popular_teams() -> Vec<TeamResult> {
    let mk = |id: &str, name: &str, abbr: &str, league: &str, color: &str| TeamResult {
        id: id.into(),
        name: name.into(),
        abbr: abbr.into(),
        league: league.into(),
        logo: Some(format!("https://a.espncdn.com/i/teamlogos/soccer/500/{id}.png")),
        color: Some(color.into()),
    };
    vec![
        mk("432", "Galatasaray", "GAL", "Süper Lig", "aa0031"),
        mk("436", "Fenerbahçe", "FEN", "Süper Lig", "f5c518"),
        mk("1895", "Beşiktaş", "BES", "Süper Lig", "ffffff"),
        mk("997", "Trabzonspor", "TRAB", "Süper Lig", "8c1d40"),
        mk("86", "Real Madrid", "RMA", "LaLiga", "ffffff"),
        mk("83", "Barcelona", "BAR", "LaLiga", "990000"),
        mk("359", "Arsenal", "ARS", "Premier League", "e20520"),
        mk("364", "Liverpool", "LIV", "Premier League", "d11317"),
        mk("382", "Manchester City", "MNC", "Premier League", "99c5ea"),
        mk("132", "Bayern München", "MUN", "Bundesliga", "dc052d"),
    ]
}

/// Parses ESPN's `/apis/common/v3/search` response for soccer teams.
pub fn parse_search(v: &Value) -> Vec<TeamResult> {
    let Some(items) = v["items"].as_array() else { return Vec::new() };
    let mut out = Vec::new();
    let mut seen = Vec::new();
    for item in items {
        let Some(id) = item["id"].as_str().filter(|s| !s.is_empty()) else { continue };
        if seen.iter().any(|s| s == id) {
            continue;
        }
        seen.push(id.to_string());
        let name = item["displayName"].as_str().or(item["name"].as_str()).unwrap_or("").trim();
        if name.is_empty() {
            continue;
        }
        let abbr = item["abbreviation"]
            .as_str()
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .unwrap_or_else(|| make_abbr(name));
        let slug = item["league"]
            .as_str()
            .or(item["defaultLeagueSlug"].as_str())
            .unwrap_or("");
        let logo = item["logos"]
            .as_array()
            .and_then(|arr| arr.first())
            .and_then(|l| l["href"].as_str())
            .map(str::to_string)
            .or_else(|| Some(format!("https://a.espncdn.com/i/teamlogos/soccer/500/{id}.png")));
        let color = item["color"].as_str().filter(|s| !s.is_empty()).map(str::to_string);
        out.push(TeamResult {
            id: id.to_string(),
            name: turkish_club_name(name),
            abbr,
            league: league_name(slug, ""),
            logo,
            color,
        });
    }
    out
}

/// Restores proper Turkish diacritics for well-known Turkish clubs that ESPN spells in ASCII.
pub fn turkish_club_name(name: &str) -> String {
    match name {
        "Fenerbahce" => "Fenerbahçe".into(),
        "Besiktas" => "Beşiktaş".into(),
        "Istanbul Basaksehir" | "Basaksehir" => "Başakşehir".into(),
        "Goztepe" => "Göztepe".into(),
        "Eyupspor" => "Eyüpspor".into(),
        "Kasimpasa" => "Kasımpaşa".into(),
        "Kayserispor" => "Kayserispor".into(),
        "Umraniyespor" => "Ümraniyespor".into(),
        "Genclerbirligi" => "Gençlerbirliği".into(),
        "Ankaragucu" | "MKE Ankaragucu" => "Ankaragücü".into(),
        "Corum FK" => "Çorum FK".into(),
        "Caykur Rizespor" => "Çaykur Rizespor".into(),
        "Adana Demirspor" => "Adana Demirspor".into(),
        other => other.to_string(),
    }
}

fn make_abbr(name: &str) -> String {
    name.chars().filter(|c| c.is_alphabetic()).take(3).collect::<String>().to_uppercase()
}

/// Parses an ESPN soccer status type name/state into `MatchPhase`.
pub fn parse_phase(name: &str, state: &str, period: u64) -> MatchPhase {
    match name {
        "STATUS_FIRST_HALF" => MatchPhase::FirstHalf,
        "STATUS_HALFTIME" | "STATUS_END_PERIOD" => MatchPhase::HalfTime,
        "STATUS_SECOND_HALF" => MatchPhase::SecondHalf,
        "STATUS_OVERTIME" | "STATUS_EXTRA_TIME" => {
            if period >= 4 { MatchPhase::ExtraSecond } else { MatchPhase::ExtraFirst }
        }
        "STATUS_FIRST_HALF_EXTRA_TIME" => MatchPhase::ExtraFirst,
        "STATUS_SECOND_HALF_EXTRA_TIME" => MatchPhase::ExtraSecond,
        "STATUS_HALFTIME_ET" | "STATUS_END_OF_REGULATION" | "STATUS_AWAITING_EXTRA_TIME" => MatchPhase::ExtraBreak,
        "STATUS_SHOOTOUT" | "STATUS_PENALTIES" | "STATUS_AWAITING_PENALTIES" => MatchPhase::Penalties,
        "STATUS_FINAL" | "STATUS_FULL_TIME" => MatchPhase::FullTime,
        "STATUS_FINAL_AET" | "STATUS_FULL_TIME_AET" => MatchPhase::FullTimeAet,
        "STATUS_FINAL_PEN" | "STATUS_FULL_TIME_PEN" | "STATUS_FINAL_PK" => MatchPhase::FullTimePens,
        "STATUS_POSTPONED" => MatchPhase::Postponed,
        "STATUS_CANCELED" | "STATUS_CANCELLED" => MatchPhase::Cancelled,
        "STATUS_SUSPENDED" | "STATUS_ABANDONED" | "STATUS_DELAYED" => MatchPhase::Suspended,
        "STATUS_SCHEDULED" | "STATUS_PRE" => MatchPhase::Scheduled,
        _ => match state {
            "in" => {
                if period >= 2 { MatchPhase::SecondHalf } else { MatchPhase::FirstHalf }
            }
            "post" => MatchPhase::FullTime,
            _ => MatchPhase::Scheduled,
        },
    }
}

fn parse_score(v: &Value) -> u32 {
    if let Some(n) = v.as_u64() {
        return n as u32;
    }
    if let Some(f) = v.as_f64() {
        return f.round().max(0.0) as u32;
    }
    if let Some(s) = v.as_str() {
        return s.trim().parse().unwrap_or(0);
    }
    if let Some(val) = v.get("value") {
        return parse_score(val);
    }
    if let Some(dv) = v.get("displayValue").and_then(Value::as_str) {
        return dv.trim().parse().unwrap_or(0);
    }
    0
}

fn parse_shootout_score(comp: &Value) -> Option<u32> {
    let v = comp.get("shootoutScore")?;
    if v.is_null() {
        return None;
    }
    if let Some(n) = v.as_u64() {
        return Some(n as u32);
    }
    if let Some(f) = v.as_f64() {
        return Some(f.round().max(0.0) as u32);
    }
    v.as_str().and_then(|s| s.trim().parse().ok())
}

fn parse_side(c: &Value) -> Option<TeamSide> {
    let team = &c["team"];
    let id = team["id"].as_str().or(c["id"].as_str())?.to_string();
    let raw_name = team["shortDisplayName"]
        .as_str()
        .or(team["displayName"].as_str())
        .or(team["name"].as_str())
        .unwrap_or(&id);
    let name = turkish_club_name(raw_name);
    let abbr = team["abbreviation"]
        .as_str()
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| make_abbr(&name));
    let logo = team["logo"]
        .as_str()
        .or_else(|| team["logos"].as_array().and_then(|a| a.first()).and_then(|l| l["href"].as_str()))
        .map(str::to_string)
        .or_else(|| Some(format!("https://a.espncdn.com/i/teamlogos/soccer/500/{id}.png")));
    let color = team["color"].as_str().and_then(parse_hex_color);
    Some(TeamSide {
        id,
        name,
        abbr,
        score: parse_score(&c["score"]),
        penalty_score: parse_shootout_score(c),
        logo,
        color,
    })
}

fn parse_minute(clock: &str, secs: f64) -> u32 {
    let digits: String = clock.chars().take_while(|c| c.is_ascii_digit()).collect();
    if let Ok(m) = digits.parse::<u32>() {
        return m;
    }
    (secs / 60.0).round().max(0.0) as u32
}

fn parse_details(comp: &Value, home_id: &str) -> Vec<MatchEvent> {
    let Some(details) = comp["details"].as_array() else { return Vec::new() };
    let mut out = Vec::new();
    for d in details {
        let scoring = d["scoringPlay"].as_bool().unwrap_or(false);
        let red = d["redCard"].as_bool().unwrap_or(false);
        let shootout = d["shootout"].as_bool().unwrap_or(false);
        if shootout || (!scoring && !red) {
            continue;
        }
        let kind = if red {
            EventKind::RedCard
        } else if d["ownGoal"].as_bool().unwrap_or(false) {
            EventKind::OwnGoal
        } else if d["penaltyKick"].as_bool().unwrap_or(false) {
            EventKind::Penalty
        } else {
            EventKind::Goal
        };
        let clock = d["clock"]["displayValue"].as_str().unwrap_or("").trim().to_string();
        let secs = d["clock"]["value"].as_f64().unwrap_or(0.0);
        let minute = parse_minute(&clock, secs);
        let team_id = d["team"]["id"].as_str().unwrap_or("");
        let home = team_id == home_id;
        let player = d["athletesInvolved"]
            .as_array()
            .and_then(|a| a.first())
            .and_then(|p| p["shortName"].as_str().or(p["displayName"].as_str()))
            .unwrap_or("")
            .trim()
            .to_string();
        out.push(MatchEvent { clock, minute, home, kind, player });
    }
    out.sort_by_key(|e| e.minute);
    out
}

/// Parses a single ESPN event object (from either `/schedule` or `/scoreboard/{id}`).
pub fn parse_event(v: &Value) -> Option<MatchInfo> {
    let id = v["id"].as_str()?.to_string();
    let comp = v["competitions"].as_array()?.first()?;
    let comps = comp["competitors"].as_array()?;
    let home_val = comps.iter().find(|c| c["homeAway"].as_str() == Some("home")).or_else(|| comps.first())?;
    let away_val = comps.iter().find(|c| c["homeAway"].as_str() == Some("away")).or_else(|| comps.get(1))?;
    let home = parse_side(home_val)?;
    let away = parse_side(away_val)?;

    let status = &comp["status"];
    let st_type = &status["type"];
    let name = st_type["name"].as_str().unwrap_or("");
    let state = st_type["state"].as_str().unwrap_or("");
    let period = status["period"].as_u64().unwrap_or(0);
    let phase = parse_phase(name, state, period);
    let clock = status["displayClock"]
        .as_str()
        .filter(|s| !s.is_empty() && *s != "0:00" && *s != "0'")
        .or_else(|| st_type["shortDetail"].as_str().filter(|s| s.contains('\'')))
        .unwrap_or("")
        .trim()
        .to_string();

    let date_str = comp["date"].as_str().or(v["date"].as_str()).unwrap_or("");
    let kickoff_utc = parse_rfc3339(date_str).unwrap_or(0);

    let slug = v["league"]["slug"].as_str().unwrap_or("");
    let fallback_league = v["league"]["shortName"]
        .as_str()
        .or(v["league"]["name"].as_str())
        .or(v["season"]["displayName"].as_str())
        .unwrap_or("");
    let league = league_name(slug, fallback_league);

    let events = parse_details(comp, &home.id);
    let url = v["links"]
        .as_array()
        .and_then(|arr| arr.iter().find(|l| l["href"].as_str().is_some_and(|h| h.starts_with("http"))))
        .and_then(|l| l["href"].as_str())
        .map(str::to_string)
        .or_else(|| Some(format!("https://www.espn.com/soccer/match/_/gameId/{id}")));

    Some(MatchInfo { id, league, kickoff_utc, phase, clock, home, away, events, url })
}

/// Parses ESPN ISO-8601 dates, handling both `"2026-07-27T18:00Z"` and `"2026-07-27T18:00:00Z"`.
pub fn parse_rfc3339(s: &str) -> Option<i64> {
    if let Ok(dt) = DateTime::parse_from_rfc3339(s) {
        return Some(dt.timestamp());
    }
    // ESPN schedule often omits seconds: "2026-07-27T18:00Z".
    if let Some(stem) = s.strip_suffix('Z')
        && stem.matches(':').count() == 1
    {
        let fixed = format!("{stem}:00Z");
        if let Ok(dt) = DateTime::parse_from_rfc3339(&fixed) {
            return Some(dt.timestamp());
        }
    }
    None
}

/// Parses an ESPN team `/schedule` or `/schedule?fixture=true` response.
pub fn parse_schedule(v: &Value) -> Vec<MatchInfo> {
    v["events"]
        .as_array()
        .map(|arr| arr.iter().filter_map(parse_event).collect())
        .unwrap_or_default()
}

/// Sorts matches: live first, then soonest upcoming, then most recently finished.
pub fn sort_matches(matches: &mut [MatchInfo]) {
    matches.sort_by(|a, b| {
        let rank = |m: &MatchInfo| -> u8 {
            if m.phase.is_live() {
                0
            } else if m.phase == MatchPhase::Scheduled {
                1
            } else if m.phase.is_finished() {
                2
            } else {
                3
            }
        };
        rank(a).cmp(&rank(b)).then_with(|| match rank(a) {
            // Live & upcoming: earliest kickoff first.
            0 | 1 => a.kickoff_utc.cmp(&b.kickoff_utc),
            // Finished: newest match first.
            _ => b.kickoff_utc.cmp(&a.kickoff_utc),
        })
    });
}

/// Picks the highest-priority live match for the closed island pill.
pub fn select_live(matches: &[MatchInfo]) -> Option<&MatchInfo> {
    matches
        .iter()
        .find(|m| m.phase.is_active_play())
        .or_else(|| matches.iter().find(|m| m.phase.is_live()))
}

/// Compares `prev` and `next` snapshots and returns `(title, detail)` for every
/// new goal scored in a live match (suitable for a PixelPerch popup).
pub fn detect_goals(prev: &[MatchInfo], next: &[MatchInfo]) -> Vec<(String, String)> {
    let mut alerts = Vec::new();
    for cur in next {
        if !cur.phase.is_live() {
            continue;
        }
        let Some(old) = prev.iter().find(|m| m.id == cur.id) else { continue };
        let home_scored = cur.home.score > old.home.score;
        let away_scored = cur.away.score > old.away.score;
        if !home_scored && !away_scored {
            continue;
        }
        let scorer = cur
            .events
            .iter()
            .rev()
            .find(|e| {
                matches!(e.kind, EventKind::Goal | EventKind::Penalty | EventKind::OwnGoal)
                    && ((home_scored && e.home) || (away_scored && !e.home))
            });
        let title = format!("{} {} – {} {}", cur.home.abbr, cur.home.score, cur.away.score, cur.away.abbr);
        let team_name = if home_scored { &cur.home.name } else { &cur.away.name };
        let detail = match scorer {
            Some(ev) if !ev.player.is_empty() => {
                let min = if ev.clock.is_empty() { cur.clock.as_str() } else { ev.clock.as_str() };
                trf("Goal! {} · {}", &[&ev.player, &min])
            }
            _ => trf("Goal! {}", &[team_name]),
        };
        alerts.push((title, detail));
    }
    alerts
}

/// How many seconds to wait before the next live poll, based on nearby matches.
pub fn next_poll_secs(matches: &[MatchInfo], now: i64) -> u64 {
    if matches.iter().any(|m| m.phase.is_live()) {
        return 20;
    }
    let soonest = matches
        .iter()
        .filter(|m| m.phase == MatchPhase::Scheduled && m.kickoff_utc > 0)
        .map(|m| m.kickoff_utc - now)
        .min();
    match soonest {
        // Kickoff has passed (or within 15 minutes): poll frequently for kick-off.
        Some(dt) if dt <= 15 * 60 && dt >= -3 * 3600 => 30,
        // Kickoff within 2 hours.
        Some(dt) if dt <= 2 * 3600 => 120,
        _ => 600,
    }
}

/// Formats a match kickoff timestamp in the user's local timezone.
pub fn format_kickoff(kickoff_utc: i64, now: i64) -> String {
    let Some(dt) = Local.timestamp_opt(kickoff_utc, 0).single() else { return String::new() };
    let Some(now_dt) = Local.timestamp_opt(now, 0).single() else {
        return dt.format("%d/%m %H:%M").to_string();
    };
    let time = dt.format("%H:%M").to_string();
    let days = (dt.date_naive() - now_dt.date_naive()).num_days();
    match days {
        0 => trf("Today {}", &[&time]),
        1 => trf("Tomorrow {}", &[&time]),
        -1 => trf("Yesterday {}", &[&time]),
        _ => dt.format("%d.%m %H:%M").to_string(),
    }
}

/// Sample live + upcoming matches used only by unit tests and `picture_football`.
#[cfg(test)]
pub fn demo_matches(now: i64) -> Vec<MatchInfo> {
    vec![
        MatchInfo {
            id: "demo-1".into(),
            league: "Süper Lig".into(),
            kickoff_utc: now - 67 * 60,
            phase: MatchPhase::SecondHalf,
            clock: "67'".into(),
            home: TeamSide {
                id: "432".into(),
                name: "Galatasaray".into(),
                abbr: "GAL".into(),
                score: 2,
                penalty_score: None,
                logo: Some("https://a.espncdn.com/i/teamlogos/soccer/500/432.png".into()),
                color: parse_hex_color("aa0031"),
            },
            away: TeamSide {
                id: "436".into(),
                name: "Fenerbahçe".into(),
                abbr: "FEN".into(),
                score: 1,
                penalty_score: None,
                logo: Some("https://a.espncdn.com/i/teamlogos/soccer/500/436.png".into()),
                color: parse_hex_color("f5c518"),
            },
            events: vec![
                MatchEvent { clock: "23'".into(), minute: 23, home: true, kind: EventKind::Goal, player: "V. Osimhen".into() },
                MatchEvent { clock: "41'".into(), minute: 41, home: false, kind: EventKind::Penalty, player: "D. Tadić".into() },
                MatchEvent { clock: "58'".into(), minute: 58, home: false, kind: EventKind::RedCard, player: "F. Kadıoğlu".into() },
                MatchEvent { clock: "64'".into(), minute: 64, home: true, kind: EventKind::Goal, player: "B. Yılmaz".into() },
            ],
            url: None,
        },
        MatchInfo {
            id: "demo-2".into(),
            league: "Champions League".into(),
            kickoff_utc: now + 26 * 3600,
            phase: MatchPhase::Scheduled,
            clock: String::new(),
            home: TeamSide {
                id: "86".into(),
                name: "Real Madrid".into(),
                abbr: "RMA".into(),
                score: 0,
                penalty_score: None,
                logo: Some("https://a.espncdn.com/i/teamlogos/soccer/500/86.png".into()),
                color: parse_hex_color("ffffff"),
            },
            away: TeamSide {
                id: "359".into(),
                name: "Arsenal".into(),
                abbr: "ARS".into(),
                score: 0,
                penalty_score: None,
                logo: Some("https://a.espncdn.com/i/teamlogos/soccer/500/359.png".into()),
                color: parse_hex_color("e20520"),
            },
            events: Vec::new(),
            url: None,
        },
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn search_response_extracts_teams_and_turkish_names() {
        let json: Value = serde_json::json!({
            "items": [
                {
                    "id": "436",
                    "displayName": "Fenerbahce",
                    "abbreviation": "FEN",
                    "league": "tur.1",
                    "color": "ffff00",
                    "logos": [{"href": "https://a.espncdn.com/i/teamlogos/soccer/500/436.png"}]
                },
                {
                    "id": "436",
                    "displayName": "Fenerbahce",
                    "abbreviation": "FEN",
                    "league": "tur.1"
                }
            ]
        });
        let teams = parse_search(&json);
        assert_eq!(teams.len(), 1, "duplicates by id are dropped");
        assert_eq!(teams[0].name, "Fenerbahçe");
        assert_eq!(teams[0].league, "Süper Lig");
        assert_eq!(teams[0].abbr, "FEN");
    }

    #[test]
    fn event_parses_score_clock_goals_and_red_cards() {
        let json: Value = serde_json::json!({
            "id": "401888220",
            "date": "2026-12-21T17:00Z",
            "league": { "slug": "tur.1" },
            "competitions": [{
                "status": {
                    "displayClock": "67'",
                    "period": 2,
                    "type": { "name": "STATUS_SECOND_HALF", "state": "in", "shortDetail": "67'" }
                },
                "competitors": [
                    {
                        "homeAway": "home",
                        "score": "2",
                        "team": { "id": "432", "displayName": "Galatasaray", "abbreviation": "GAL", "color": "aa0031" }
                    },
                    {
                        "homeAway": "away",
                        "score": "1",
                        "team": { "id": "436", "displayName": "Fenerbahce", "abbreviation": "FEN", "color": "ffff00" }
                    }
                ],
                "details": [
                    {
                        "scoringPlay": true,
                        "redCard": false,
                        "penaltyKick": false,
                        "ownGoal": false,
                        "clock": { "displayValue": "23'", "value": 1380.0 },
                        "team": { "id": "432" },
                        "athletesInvolved": [{ "shortName": "V. Osimhen" }]
                    },
                    {
                        "scoringPlay": false,
                        "redCard": true,
                        "clock": { "displayValue": "55'", "value": 3300.0 },
                        "team": { "id": "436" },
                        "athletesInvolved": [{ "shortName": "A. Djiku" }]
                    }
                ]
            }]
        });
        let m = parse_event(&json).expect("valid match");
        assert_eq!(m.league, "Süper Lig");
        assert_eq!(m.phase, MatchPhase::SecondHalf);
        assert!(m.phase.is_live() && m.phase.is_active_play());
        assert_eq!(m.clock, "67'");
        assert_eq!(m.score_text(), "2 – 1");
        assert_eq!(m.away.name, "Fenerbahçe");
        assert_eq!(m.events.len(), 2);
        assert_eq!((m.events[0].home, m.events[0].kind, m.events[0].player.as_str()), (true, EventKind::Goal, "V. Osimhen"));
        assert_eq!((m.events[1].home, m.events[1].kind, m.events[1].player.as_str()), (false, EventKind::RedCard, "A. Djiku"));
    }

    #[test]
    fn goal_detection_fires_only_when_live_score_increases() {
        let mut before = demo_matches(1_700_000_000);
        let after = before.clone();
        assert!(detect_goals(&before, &after).is_empty());

        before[0].home.score = 1;
        let alerts = detect_goals(&before, &after);
        assert_eq!(alerts.len(), 1);
        assert_eq!(alerts[0].0, "GAL 2 – 1 FEN");
        assert!(alerts[0].1.contains("B. Yılmaz"));
    }

    #[test]
    fn sorting_puts_live_before_upcoming_and_recent() {
        let mut list = demo_matches(1_700_000_000);
        list.reverse();
        sort_matches(&mut list);
        assert!(list[0].phase.is_live());
        assert_eq!(list[1].phase, MatchPhase::Scheduled);
    }

    #[test]
    fn polling_cadence_speeds_up_for_live_and_near_matches() {
        let now = 1_700_000_000;
        let list = demo_matches(now);
        assert_eq!(next_poll_secs(&list, now), 20);
        assert_eq!(next_poll_secs(&list[1..], now), 600);
        let mut soon = list[1..].to_vec();
        soon[0].kickoff_utc = now + 10 * 60;
        assert_eq!(next_poll_secs(&soon, now), 30);
    }
}
