//! Background network worker for football: searches clubs, refreshes team
//! schedules periodically, polls live/nearby matches, and decodes club crests.
//!
//! No requests are made while no teams are followed.

use std::collections::{HashMap, HashSet};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::time::{Duration, Instant};

use crate::events::{AppEvent, EventSender};
use crate::football::{MatchInfo, MatchPhase, News, next_poll_secs, now_utc, parse_event, parse_schedule, parse_search, sort_matches};
use crate::log;
use crate::net::{Net, spawn, url_encode};
use crate::render::image::decode_pixels;

const ESPN_SOCCER: &str = "https://site.api.espn.com/apis/site/v2/sports/soccer";
const ESPN_SEARCH: &str = "https://site.api.espn.com/apis/common/v3/search";

/// How often each followed team's full schedule is re-fetched.
const SCHEDULE_REFRESH: Duration = Duration::from_secs(3 * 3600);
/// Keep finished matches from the last 72h (or the latest finished one per team).
const RECENT_WINDOW_S: i64 = 72 * 3600;
/// Keep upcoming matches within the next 14 days (or the next one per team).
const UPCOMING_WINDOW_S: i64 = 14 * 24 * 3600;
/// Maximum crest download size (bytes) and decoded pixel size.
const MAX_CREST_BYTES: u32 = 512 * 1024;
const CREST_PX: u32 = 64;

pub enum Cmd {
    SetTeams(Vec<String>),
    RefreshNow,
    Search(String),
    FetchCrest(String),
}

pub struct FootballWorker {
    tx: Sender<Cmd>,
}

impl FootballWorker {
    pub fn start(teams: Vec<String>, events: EventSender) -> Self {
        let (tx, rx) = channel();
        spawn("football", move || run(teams, rx, events));
        Self { tx }
    }

    pub fn set_teams(&self, teams: Vec<String>) {
        let _ = self.tx.send(Cmd::SetTeams(teams));
    }

    pub fn refresh(&self) {
        let _ = self.tx.send(Cmd::RefreshNow);
    }

    pub fn search(&self, query: String) {
        let _ = self.tx.send(Cmd::Search(query));
    }

    pub fn fetch_crest(&self, url: String) {
        let _ = self.tx.send(Cmd::FetchCrest(url));
    }
}

fn run(mut teams: Vec<String>, rx: Receiver<Cmd>, events: EventSender) {
    let Ok(net) = Net::new() else {
        log::debug("football: Net::new failed");
        return;
    };
    let mut schedules_at: Option<Instant> = None;
    let mut tracked: HashMap<String, MatchInfo> = HashMap::new();
    let mut fetched_details: HashSet<String> = HashSet::new();
    let mut fetched_crests: HashSet<String> = HashSet::new();
    let mut last_posted: Vec<MatchInfo> = Vec::new();
    let mut force_poll = !teams.is_empty();

    loop {
        if !teams.is_empty() {
            let need_schedule = force_poll || schedules_at.is_none_or(|t| t.elapsed() >= SCHEDULE_REFRESH);
            let mut any_ok = false;
            if need_schedule {
                let (fresh, ok) = fetch_all_schedules(&net, &teams);
                any_ok |= ok;
                if ok {
                    schedules_at = Some(Instant::now());
                    // Preserve already-fetched goal/card details if schedule omits them.
                    let mut merged = HashMap::new();
                    for mut m in fresh {
                        if m.events.is_empty()
                            && let Some(prev) = tracked.get(&m.id)
                            && !prev.events.is_empty()
                        {
                            m.events = prev.events.clone();
                        }
                        merged.insert(m.id.clone(), m);
                    }
                    tracked = merged;
                }
            }

            let now = now_utc();
            let ids_to_detail: Vec<String> = tracked
                .values()
                .filter(|m| {
                    // Always poll live matches and matches kicking off soon.
                    if m.phase.is_live() {
                        return true;
                    }
                    if m.phase == MatchPhase::Scheduled && m.kickoff_utc > 0 && (m.kickoff_utc - now) <= 15 * 60 && (now - m.kickoff_utc) <= 3 * 3600 {
                        return true;
                    }
                    // Fetch details once for recently finished matches so goal scorers show.
                    m.phase.is_finished() && !fetched_details.contains(&m.id)
                })
                .map(|m| m.id.clone())
                .collect();

            for id in ids_to_detail {
                let url = format!("{ESPN_SOCCER}/all/scoreboard/{id}");
                match net.json(&url) {
                    Ok(Some(v)) => {
                        any_ok = true;
                        if let Some(detailed) = parse_event(&v) {
                            if detailed.phase.is_finished() {
                                fetched_details.insert(id.clone());
                            }
                            tracked.insert(id, detailed);
                        }
                    }
                    Ok(None) => {}
                    Err(e) => log::debug(&format!("football detail {id} failed: {e}")),
                }
            }

            let mut list: Vec<MatchInfo> = tracked.values().cloned().collect();
            sort_matches(&mut list);

            // Prefetch crests for visible matches.
            for m in list.iter().take(12) {
                for logo in [&m.home.logo, &m.away.logo].into_iter().flatten() {
                    fetch_crest_once(&net, logo, &mut fetched_crests, &events);
                }
            }

            if force_poll || list != last_posted {
                let offline = !any_ok && list.is_empty();
                last_posted = list.clone();
                events.send(AppEvent::Football(News::Matches { matches: list, offline }));
            }
            force_poll = false;
        }

        let wait = if teams.is_empty() {
            Duration::from_secs(3600)
        } else {
            let list: Vec<MatchInfo> = tracked.values().cloned().collect();
            Duration::from_secs(next_poll_secs(&list, now_utc()))
        };

        match rx.recv_timeout(wait) {
            Ok(cmd) => {
                handle_cmd(cmd, &net, &mut teams, &mut schedules_at, &mut tracked, &mut fetched_details, &mut fetched_crests, &mut last_posted, &mut force_poll, &events);
                // Drain any queued commands before next poll cycle.
                while let Ok(more) = rx.try_recv() {
                    handle_cmd(more, &net, &mut teams, &mut schedules_at, &mut tracked, &mut fetched_details, &mut fetched_crests, &mut last_posted, &mut force_poll, &events);
                }
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => break,
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn handle_cmd(
    cmd: Cmd,
    net: &Net,
    teams: &mut Vec<String>,
    schedules_at: &mut Option<Instant>,
    tracked: &mut HashMap<String, MatchInfo>,
    fetched_details: &mut HashSet<String>,
    fetched_crests: &mut HashSet<String>,
    last_posted: &mut Vec<MatchInfo>,
    force_poll: &mut bool,
    events: &EventSender,
) {
    match cmd {
        Cmd::SetTeams(next) => {
            if *teams != next {
                *teams = next;
                *schedules_at = None;
                tracked.clear();
                fetched_details.clear();
                if teams.is_empty() {
                    last_posted.clear();
                    events.send(AppEvent::Football(News::Matches { matches: Vec::new(), offline: false }));
                    *force_poll = false;
                } else {
                    *force_poll = true;
                }
            }
        }
        Cmd::RefreshNow => {
            *schedules_at = None;
            fetched_details.clear();
            *force_poll = true;
        }
        Cmd::Search(query) => {
            let q = query.trim().to_string();
            if q.is_empty() {
                events.send(AppEvent::Football(News::SearchResults { query: q, teams: Vec::new(), failed: false }));
                return;
            }
            let url = format!("{ESPN_SEARCH}?query={}&limit=8&type=team&sport=soccer", url_encode(&q));
            match net.json(&url) {
                Ok(Some(v)) => {
                    let found = parse_search(&v);
                    for t in found.iter().take(6) {
                        if let Some(logo) = &t.logo {
                            fetch_crest_once(net, logo, fetched_crests, events);
                        }
                    }
                    events.send(AppEvent::Football(News::SearchResults { query: q, teams: found, failed: false }));
                }
                Ok(None) => {
                    events.send(AppEvent::Football(News::SearchResults { query: q, teams: Vec::new(), failed: false }));
                }
                Err(e) => {
                    log::debug(&format!("football search failed: {e}"));
                    events.send(AppEvent::Football(News::SearchResults { query: q, teams: Vec::new(), failed: true }));
                }
            }
        }
        Cmd::FetchCrest(url) => {
            fetch_crest_once(net, &url, fetched_crests, events);
        }
    }
}

fn fetch_all_schedules(net: &Net, teams: &[String]) -> (Vec<MatchInfo>, bool) {
    let now = now_utc();
    let mut by_id: HashMap<String, MatchInfo> = HashMap::new();
    let mut any_ok = false;

    for team_id in teams {
        let mut team_matches = Vec::new();
        // Recent + live matches, and upcoming fixtures.
        for suffix in ["", "?fixture=true"] {
            let url = format!("{ESPN_SOCCER}/all/teams/{team_id}/schedule{suffix}");
            match net.json(&url) {
                Ok(Some(v)) => {
                    any_ok = true;
                    team_matches.extend(parse_schedule(&v));
                }
                Ok(None) => {}
                Err(e) => log::debug(&format!("football schedule {team_id}{suffix} failed: {e}")),
            }
        }

        // Deduplicate within this team before filtering relevant matches.
        let mut local: HashMap<String, MatchInfo> = HashMap::new();
        for m in team_matches {
            local.entry(m.id.clone()).or_insert(m);
        }
        let all: Vec<MatchInfo> = local.into_values().collect();

        // Keep: all live matches, matches within recent/upcoming windows,
        // plus always the single latest finished and next scheduled match so the panel is never blank.
        let latest_finished = all
            .iter()
            .filter(|m| m.phase.is_finished())
            .max_by_key(|m| m.kickoff_utc)
            .map(|m| m.id.clone());
        let next_scheduled = all
            .iter()
            .filter(|m| m.phase == MatchPhase::Scheduled && m.kickoff_utc >= now - 3600)
            .min_by_key(|m| m.kickoff_utc)
            .map(|m| m.id.clone());

        for m in all {
            let keep = m.phase.is_live()
                || (m.phase.is_finished() && (now - m.kickoff_utc) <= RECENT_WINDOW_S)
                || (m.phase == MatchPhase::Scheduled && m.kickoff_utc >= now - 3600 && (m.kickoff_utc - now) <= UPCOMING_WINDOW_S)
                || latest_finished.as_deref() == Some(m.id.as_str())
                || next_scheduled.as_deref() == Some(m.id.as_str());
            if keep {
                by_id.insert(m.id.clone(), m);
            }
        }
    }

    (by_id.into_values().collect(), any_ok)
}

fn fetch_crest_once(net: &Net, url: &str, seen: &mut HashSet<String>, events: &EventSender) {
    if url.is_empty() || !seen.insert(url.to_string()) {
        return;
    }
    match net.bytes_up_to(url, MAX_CREST_BYTES) {
        Ok(Some(bytes)) => match decode_pixels(&bytes, CREST_PX) {
            Ok((w, h, pixels)) => {
                events.send(AppEvent::Football(News::Crest { url: url.to_string(), size: (w, h), pixels }));
            }
            Err(e) => log::debug(&format!("football crest decode failed: {e}")),
        },
        Ok(None) => {}
        Err(e) => log::debug(&format!("football crest fetch failed: {e}")),
    }
}
