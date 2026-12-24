//! Settings' "Followed clubs": search any football club worldwide via ESPN,
//! pick from popular clubs, and add or remove followed clubs.

use std::sync::Mutex;

use super::widgets::{self, INSET, Pointer, R_CONTROL, faint, ink, lit, window_accent};
use crate::config::Rgba;
use crate::football::{FollowedTeam, FootballStore, TeamResult, notify_teams_changed, parse_hex_color, parse_search, popular_teams, store_path};
use crate::i18n::tr;
use crate::kept;
use crate::layout::RectF;
use crate::log;
use crate::net::{Net, spawn, url_encode};
use crate::ui::painter::{Align, Painter, TextStyle};

const ESPN_SEARCH: &str = "https://site.api.espn.com/apis/common/v3/search";
const LIVE_GREEN: Rgba = Rgba(0x2E, 0xAD, 0x5B, 0xFF);
const TROUBLE: Rgba = Rgba(0xFF, 0xC4, 0x4D, 0xFF);

const TOP: f32 = 58.0;
const SEARCH_H: f32 = 32.0;
const ROW_H: f32 = 32.0;
const GRID_GAP: f32 = 8.0;
const HEAD_H: f32 = 22.0;

#[derive(Clone, Debug, PartialEq)]
pub enum ClubHit {
    FocusSearch,
    ClearSearch,
    RunSearch,
    ToggleClub(String),
    RemoveClub(String),
}

#[derive(Default)]
struct SearchState {
    busy: bool,
    failed: bool,
    ran_for: String,
    results: Vec<TeamResult>,
}

static SEARCH: Mutex<SearchState> = Mutex::new(SearchState {
    busy: false,
    failed: false,
    ran_for: String::new(),
    results: Vec::new(),
});

pub fn is_searching() -> bool {
    SEARCH.lock().unwrap_or_else(|e| e.into_inner()).busy
}

pub fn clear_search() {
    let mut s = SEARCH.lock().unwrap_or_else(|e| e.into_inner());
    s.busy = false;
    s.failed = false;
    s.ran_for.clear();
    s.results.clear();
}

pub fn start_search(query: String) {
    let q = query.trim().to_string();
    if q.is_empty() {
        clear_search();
        return;
    }
    {
        let mut s = SEARCH.lock().unwrap_or_else(|e| e.into_inner());
        s.busy = true;
        s.failed = false;
        s.ran_for = q.clone();
        s.results.clear();
    }
    spawn("settings-football", move || {
        let url = format!("{ESPN_SEARCH}?query={}&limit=8&type=team&sport=soccer", url_encode(&q));
        let answer = Net::new().and_then(|net| net.json(&url));
        let mut s = SEARCH.lock().unwrap_or_else(|e| e.into_inner());
        // Drop stale results if the user started another search meanwhile.
        if s.ran_for != q {
            return;
        }
        s.busy = false;
        match answer {
            Ok(Some(v)) => {
                s.results = parse_search(&v);
                s.failed = false;
            }
            Ok(None) => {
                s.results.clear();
                s.failed = false;
            }
            Err(e) => {
                log::debug(&format!("settings football search failed: {e}"));
                s.results.clear();
                s.failed = true;
            }
        }
    });
}

fn load_followed() -> Vec<FollowedTeam> {
    kept::load::<FootballStore>(&store_path()).teams
}

fn save_followed(teams: Vec<FollowedTeam>) {
    let store = FootballStore { teams };
    if let Err(e) = kept::save(&store_path(), &store) {
        log::debug(&format!("settings football save failed: {e}"));
        return;
    }
    notify_teams_changed();
}

pub fn toggle_club(id: &str) {
    let mut teams = load_followed();
    if let Some(pos) = teams.iter().position(|t| t.id == id) {
        teams.remove(pos);
    } else {
        let from_search = SEARCH
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .results
            .iter()
            .find(|t| t.id == id)
            .cloned();
        let found = from_search.or_else(|| popular_teams().into_iter().find(|t| t.id == id));
        if let Some(team) = found {
            teams.push(team.into_followed());
        }
    }
    save_followed(teams);
}

pub fn remove_club(id: &str) {
    let mut teams = load_followed();
    let before = teams.len();
    teams.retain(|t| t.id != id);
    if teams.len() != before {
        save_followed(teams);
    }
}

/// Height of the `FootballClubs` block card.
pub fn height() -> f32 {
    let s = SEARCH.lock().unwrap_or_else(|e| e.into_inner());
    let showing_search = s.busy || s.failed || !s.ran_for.is_empty();
    let results_len = s.results.len();
    drop(s);
    let followed_len = load_followed().len();
    height_for(showing_search, results_len, followed_len, popular_teams().len())
}

pub fn height_for(showing_search: bool, results_len: usize, followed_len: usize, popular_len: usize) -> f32 {
    let mut h = TOP + SEARCH_H + 14.0;
    if showing_search {
        if results_len == 0 {
            h += 28.0;
        } else {
            h += results_len as f32 * (ROW_H + 4.0) + 4.0;
        }
        return h + 12.0;
    }
    // Followed section
    h += HEAD_H;
    if followed_len == 0 {
        h += 26.0;
    } else {
        h += followed_len as f32 * ROW_H + 6.0;
    }
    // Popular clubs 2-column grid
    h += 10.0 + HEAD_H + popular_len.div_ceil(2) as f32 * (ROW_H + 6.0) + 12.0;
    h
}

pub fn draw(p: &mut Painter, ptr: &Pointer, r: RectF, query: &str, focused: bool, hits: &mut Vec<(RectF, ClubHit)>) {
    let x0 = r.x + INSET;
    let w = (r.w - 2.0 * INSET).max(120.0);
    let sy = r.y + TOP;

    // Search button on the right, text input on the left.
    let btn_label = tr("Search");
    let btn_st = TextStyle { size: 12.5, weight: 600, color: ink(), align: Align::Center, ..TextStyle::default() };
    let btn_w = (p.text_width(btn_label, &btn_st).ceil() + 26.0).max(74.0);
    let box_w = (w - btn_w - 8.0).max(100.0);
    let box_r = RectF { x: x0, y: sy, w: box_w, h: SEARCH_H };
    let look = ptr.look(box_r);

    let fill = if focused { faint(0x16) } else { lit(0x0E, look) };
    p.round_rect(box_r, R_CONTROL, fill);
    p.round_rect_stroke(box_r, R_CONTROL, 1.0, faint(if focused { 0x38 } else { 0x1E }));
    if focused {
        let acc = window_accent(p.theme.accent);
        p.round_rect(RectF { x: box_r.x + 2.0, y: box_r.y + box_r.h - 2.0, w: box_r.w - 4.0, h: 2.0 }, 1.0, acc);
    }
    hits.push((box_r, ClubHit::FocusSearch));

    let text_pad_r = if query.is_empty() { 10.0 } else { 28.0 };
    let text_r = RectF { x: box_r.x + 10.0, y: box_r.y, w: (box_r.w - 10.0 - text_pad_r).max(20.0), h: box_r.h };
    let (shown, col) = if query.is_empty() && !focused { (tr("Search football team…"), faint(0x88)) } else { (query, ink()) };
    let st = TextStyle { size: 12.5, color: col, ..TextStyle::default() };
    p.text(shown, text_r, &st);
    if focused {
        let tw = p.text_width(query, &st).ceil().min(text_r.w - 2.0);
        p.round_rect(RectF { x: text_r.x + tw + 1.0, y: text_r.y + 9.0, w: 1.5, h: 14.0 }, 0.75, ink());
    }
    if !query.is_empty() {
        let clr = RectF { x: box_r.x + box_r.w - 26.0, y: box_r.y + 2.0, w: 24.0, h: box_r.h - 4.0 };
        widgets::cross(p, ptr, clr, 9.5);
        hits.push((clr, ClubHit::ClearSearch));
    }

    let btn = widgets::button(p, ptr, box_r.x + box_r.w + 8.0, sy + (SEARCH_H - 30.0) / 2.0, btn_label);
    hits.push((btn, ClubHit::RunSearch));

    let followed = load_followed();
    let (busy, failed, ran_for, results) = {
        let s = SEARCH.lock().unwrap_or_else(|e| e.into_inner());
        (s.busy, s.failed, s.ran_for.clone(), s.results.clone())
    };
    let mut y = sy + SEARCH_H + 14.0;
    let showing_search = busy || failed || !ran_for.is_empty();

    if showing_search {
        if busy {
            p.text(tr("Searching…"), RectF { x: x0, y, w, h: 22.0 }, &TextStyle { size: 12.0, color: faint(0x88), ..TextStyle::default() });
            return;
        }
        if failed {
            p.text(tr("Match service didn't answer"), RectF { x: x0, y, w, h: 22.0 }, &TextStyle { size: 12.0, color: TROUBLE, ..TextStyle::default() });
            return;
        }
        if results.is_empty() {
            p.text(tr("No matches"), RectF { x: x0, y, w, h: 22.0 }, &TextStyle { size: 12.0, color: faint(0x88), ..TextStyle::default() });
            return;
        }
        for t in &results {
            let row = RectF { x: x0, y, w, h: ROW_H };
            let is_on = followed.iter().any(|f| f.id == t.id);
            draw_result_row(p, ptr, row, t, is_on, hits);
            y += ROW_H + 4.0;
        }
        return;
    }

    // Followed clubs section.
    let head = TextStyle { size: 11.5, weight: 600, color: faint(0x99), ..TextStyle::default() };
    p.text(tr("Following"), RectF { x: x0, y, w, h: HEAD_H }, &head);
    y += HEAD_H;
    if followed.is_empty() {
        p.text(
            tr("No requests are made until you follow a club."),
            RectF { x: x0, y, w, h: 22.0 },
            &TextStyle { size: 12.0, color: faint(0x7A), ..TextStyle::default() },
        );
        y += 26.0;
    } else {
        for t in &followed {
            let row = RectF { x: x0, y, w, h: ROW_H };
            let dot = t.color.as_deref().and_then(parse_hex_color).unwrap_or_else(|| window_accent(p.theme.accent));
            p.circle(row.x + 6.0, row.y + ROW_H / 2.0, 4.0, dot);
            p.text(&t.name, RectF { x: row.x + 18.0, w: w * 0.55, ..row }, &TextStyle { size: 12.5, weight: 600, color: ink(), ..TextStyle::default() });
            p.text(
                &t.league,
                RectF { x: row.x + w * 0.55, w: w * 0.45 - 34.0, ..row },
                &TextStyle { size: 11.5, color: faint(0x88), align: Align::Right, ..TextStyle::default() },
            );
            let rm = RectF { x: row.x + w - 28.0, w: 28.0, ..row };
            widgets::cross(p, ptr, rm, 10.0);
            hits.push((rm, ClubHit::RemoveClub(t.id.clone())));
            y += ROW_H;
        }
        y += 6.0;
    }

    // Popular clubs 2-column quick-pick grid.
    y += 10.0;
    p.text(tr("Popular clubs"), RectF { x: x0, y, w, h: HEAD_H }, &head);
    y += HEAD_H;
    let popular = popular_teams();
    let col_w = (w - GRID_GAP) / 2.0;
    for (i, t) in popular.iter().enumerate() {
        let cx = x0 + (i % 2) as f32 * (col_w + GRID_GAP);
        let cy = y + (i / 2) as f32 * (ROW_H + 6.0);
        let cell = RectF { x: cx, y: cy, w: col_w, h: ROW_H };
        let is_on = followed.iter().any(|f| f.id == t.id);
        let look = ptr.look(cell);
        let bg = if is_on {
            Rgba(LIVE_GREEN.0, LIVE_GREEN.1, LIVE_GREEN.2, if look == widgets::Look::Idle { 0x26 } else { 0x34 })
        } else {
            lit(0x0D, look)
        };
        p.round_rect(cell, R_CONTROL, bg);
        let dot = t.color.as_deref().and_then(parse_hex_color).unwrap_or_else(|| window_accent(p.theme.accent));
        p.circle(cell.x + 12.0, cell.y + ROW_H / 2.0, 4.0, dot);
        p.text(&t.name, RectF { x: cell.x + 24.0, w: (cell.w - 54.0).max(20.0), ..cell }, &TextStyle { size: 12.0, weight: 500, color: ink(), ..TextStyle::default() });
        let mark = RectF { x: cell.x + cell.w - 28.0, w: 24.0, ..cell };
        p.icon(if is_on { '\u{E73E}' } else { '\u{E710}' }, mark, 10.5, if is_on { LIVE_GREEN } else { faint(0x99) });
        hits.push((cell, ClubHit::ToggleClub(t.id.clone())));
    }
}

fn draw_result_row(p: &mut Painter, ptr: &Pointer, row: RectF, t: &TeamResult, is_on: bool, hits: &mut Vec<(RectF, ClubHit)>) {
    let look = ptr.look(row);
    let bg = if is_on {
        Rgba(LIVE_GREEN.0, LIVE_GREEN.1, LIVE_GREEN.2, if look == widgets::Look::Idle { 0x22 } else { 0x30 })
    } else {
        lit(0x0B, look)
    };
    p.round_rect(row, R_CONTROL, bg);
    let dot = t.color.as_deref().and_then(parse_hex_color).unwrap_or_else(|| window_accent(p.theme.accent));
    p.circle(row.x + 12.0, row.y + ROW_H / 2.0, 4.0, dot);
    let pill_w = 82.0;
    p.text(&t.name, RectF { x: row.x + 24.0, w: (row.w - 24.0 - pill_w - 110.0).max(40.0), ..row }, &TextStyle { size: 12.5, weight: 600, color: ink(), ..TextStyle::default() });
    p.text(&t.league, RectF { x: row.x + row.w - pill_w - 114.0, w: 104.0, ..row }, &TextStyle { size: 11.5, color: faint(0x88), align: Align::Right, ..TextStyle::default() });
    let pill = RectF { x: row.x + row.w - pill_w - 6.0, y: row.y + 4.0, w: pill_w, h: row.h - 8.0 };
    let label = if is_on { tr("Following") } else { tr("Follow") };
    let col = if is_on { LIVE_GREEN } else { window_accent(p.theme.accent) };
    p.round_rect(pill, R_CONTROL, Rgba(col.0, col.1, col.2, 0x28));
    p.text(label, pill, &TextStyle { size: 11.0, weight: 600, color: col, align: Align::Center, ..TextStyle::default() });
    hits.push((row, ClubHit::ToggleClub(t.id.clone())));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn height_grows_with_followed_clubs_and_search_results() {
        assert!(height_for(false, 0, 3, 10) > height_for(false, 0, 0, 10));
        assert!(height_for(true, 5, 0, 10) > height_for(true, 1, 0, 10));
    }
}
