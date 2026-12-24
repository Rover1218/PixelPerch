//! The Football tab: live scores, goal and card timeline, upcoming fixtures,
//! and club search.

use std::collections::HashMap;

use chrono::TimeZone;
use windows::Win32::Graphics::Direct2D::ID2D1Bitmap1;
use windows::Win32::UI::Input::KeyboardAndMouse::{VIRTUAL_KEY, VK_ESCAPE, VK_RETURN};
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
use windows::core::{HSTRING, w};

use super::worker::FootballWorker;
use super::{
    EventKind, FollowedTeam, FootballStore, MatchEvent, MatchInfo, MatchPhase, News, TeamResult, TeamSide, detect_goals, format_kickoff, now_utc, popular_teams, select_live,
    store_path,
};
use crate::config::{Rgba, Theme};
use crate::events::{AppEvent, EventSender};
use crate::i18n::tr;
use crate::kept;
use crate::layout::RectF;
use crate::log;
use crate::panels::{Ctx, LiveMatch, Panel, PanelId};
use crate::popups::PopupKind;
use crate::render::image::upload_pbgra;
use crate::ui::field::Field;
use crate::ui::hit::{Action, HitRegion};
use crate::ui::painter::{Align, Painter, TextStyle};
use crate::ui::scroll;

const GAP: f32 = 8.0;
const PAD: f32 = 12.0;
const RADIUS: f32 = 16.0;
const TILE_ALPHA: u8 = 0x12;
const BTN_ALPHA: u8 = 0x1E;
const LIST_ROW_H: f32 = 34.0;
const LIST_GAP: f32 = 4.0;
const TEAM_ROW_H: f32 = 30.0;
const MAIN_SHARE: f32 = 0.62;

/// Live green, halftime amber, red card crimson.
pub const LIVE_GREEN: Rgba = Rgba(0x34, 0xD3, 0x99, 0xFF);
const BREAK_AMBER: Rgba = Rgba(0xFB, 0xBF, 0x24, 0xFF);
const RED_CARD: Rgba = Rgba(0xEF, 0x44, 0x44, 0xFF);

const GLYPH_ADD: char = '\u{E710}';
const GLYPH_BACK: char = '\u{E72B}';
const GLYPH_SEARCH: char = '\u{E721}';
const GLYPH_REFRESH: char = '\u{E72C}';
const GLYPH_REMOVE: char = '\u{E711}';
const GLYPH_CHECK: char = '\u{E73E}';
const GLYPH_OPEN: char = '\u{E8A7}';
const GLYPH_FLAG: char = '\u{E7C1}';

#[derive(Clone, Debug, PartialEq)]
pub enum FootballAction {
    SelectMatch(usize),
    OpenTeams,
    CloseTeams,
    FocusSearch,
    RunSearch,
    ToggleTeam(String),
    RemoveTeam(String),
    Refresh,
    OpenUrl(String),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum View {
    Matches,
    Teams,
}

pub struct FootballPanel {
    teams: Vec<FollowedTeam>,
    matches: Vec<MatchInfo>,
    selected: Option<String>,
    view: View,
    field: Field,
    searching: bool,
    search_failed: bool,
    results: Vec<TeamResult>,
    offline: bool,
    loading: bool,
    /// Decoded club crest bitmaps keyed by logo URL.
    crests: HashMap<String, ID2D1Bitmap1>,
    worker: Option<FootballWorker>,
    popups: Vec<PopupKind>,
    list_scroll: f32,
    teams_scroll: f32,
    /// Cached config flags.
    closed_pill: bool,
    goal_popups: bool,
}

fn faint(c: Rgba, a: u8) -> Rgba {
    Rgba(c.0, c.1, c.2, a)
}

fn style(size: f32, weight: u16, color: Rgba) -> TextStyle {
    TextStyle { size, weight, color, ..TextStyle::default() }
}

fn open_url(url: &str) {
    if !url.starts_with("https://") && !url.starts_with("http://") {
        return;
    }
    let wide = HSTRING::from(url);
    unsafe {
        ShellExecuteW(None, w!("open"), &wide, None, None, SW_SHOWNORMAL);
    }
}

impl FootballPanel {
    pub fn new(tx: &EventSender, cfg: &crate::config::FootballCfg) -> Self {
        super::register_sender(tx.clone());
        let store: FootballStore = kept::load(&store_path());
        let teams = store.teams;
        let ids: Vec<String> = teams.iter().map(|t| t.id.clone()).collect();
        let has_teams = !ids.is_empty();
        // Start background polling immediately only when teams are already followed.
        let worker = has_teams.then(|| FootballWorker::start(ids, tx.clone()));
        Self {
            teams,
            matches: Vec::new(),
            selected: None,
            view: if has_teams { View::Matches } else { View::Teams },
            field: Field::default(),
            searching: false,
            search_failed: false,
            results: Vec::new(),
            offline: false,
            loading: has_teams,
            crests: HashMap::new(),
            worker,
            popups: Vec::new(),
            list_scroll: 0.0,
            teams_scroll: 0.0,
            closed_pill: cfg.closed_pill,
            goal_popups: cfg.goal_popups,
        }
    }

    fn ensure_worker(&mut self, tx: &EventSender) -> &FootballWorker {
        if self.worker.is_none() {
            let ids: Vec<String> = self.teams.iter().map(|t| t.id.clone()).collect();
            self.worker = Some(FootballWorker::start(ids, tx.clone()));
        }
        self.worker.as_ref().expect("worker initialized")
    }

    fn save_teams(&self) {
        let store = FootballStore { teams: self.teams.clone() };
        if let Err(e) = kept::save(&store_path(), &store) {
            log::debug(&format!("saving football.json failed: {e}"));
            return;
        }
        crate::settings::window::refresh();
    }

    fn request_missing_crests(&mut self, urls: Vec<String>, tx: &EventSender) {
        let missing: Vec<String> = urls.into_iter().filter(|u| !self.crests.contains_key(u)).collect();
        if missing.is_empty() {
            return;
        }
        let w = self.ensure_worker(tx);
        for url in missing {
            w.fetch_crest(url);
        }
    }

    fn sync_config(&mut self, ctx: &Ctx) -> bool {
        let f = &ctx.cfg.football;
        let changed = self.closed_pill != f.closed_pill || self.goal_popups != f.goal_popups;
        self.closed_pill = f.closed_pill;
        self.goal_popups = f.goal_popups;
        changed
    }

    fn visible_matches(&self) -> &[MatchInfo] {
        &self.matches
    }

    fn current_match(&self) -> Option<&MatchInfo> {
        let list = self.visible_matches();
        if let Some(id) = &self.selected
            && let Some(m) = list.iter().find(|m| &m.id == id)
        {
            return Some(m);
        }
        list.first()
    }

    fn is_followed(&self, id: &str) -> bool {
        self.teams.iter().any(|t| t.id == id)
    }

    fn toggle_team(&mut self, id: &str, ctx: &Ctx) {
        if let Some(pos) = self.teams.iter().position(|t| t.id == id) {
            self.teams.remove(pos);
        } else {
            let picked = self
                .results
                .iter()
                .find(|t| t.id == id)
                .cloned()
                .or_else(|| popular_teams().into_iter().find(|t| t.id == id));
            if let Some(team) = picked {
                if let Some(logo) = &team.logo
                    && !self.crests.contains_key(logo)
                {
                    self.ensure_worker(ctx.tx).fetch_crest(logo.clone());
                }
                self.teams.push(team.into_followed());
            }
        }
        self.save_teams();
        let ids: Vec<String> = self.teams.iter().map(|t| t.id.clone()).collect();
        self.loading = !ids.is_empty();
        if ids.is_empty() {
            // No teams followed: drop the worker so no background thread stays alive.
            self.worker = None;
            self.matches.clear();
            self.selected = None;
        } else {
            self.ensure_worker(ctx.tx).set_teams(ids);
        }
    }

    fn trigger_search(&mut self, ctx: &Ctx) {
        let q = self.field.text.trim().to_string();
        if q.is_empty() {
            self.results.clear();
            self.searching = false;
            self.search_failed = false;
            return;
        }
        self.searching = true;
        self.search_failed = false;
        self.teams_scroll = 0.0;
        self.ensure_worker(ctx.tx).search(q);
    }

    fn draw_crest(&self, p: &mut Painter, side: &TeamSide, r: RectF, theme: &Theme) {
        if let Some(url) = &side.logo
            && let Some(bmp) = self.crests.get(url)
        {
            p.scaled_image(bmp, r);
            return;
        }
        let bg = side.color.map(|c| faint(c, 0x38)).unwrap_or_else(|| faint(theme.text, BTN_ALPHA));
        p.circle(r.x + r.w / 2.0, r.y + r.h / 2.0, r.w.min(r.h) / 2.0, bg);
        let abbr: String = side.abbr.chars().take(3).collect();
        let st = TextStyle { align: Align::Center, ..style((r.h * 0.34).clamp(6.5, 11.0), 700, theme.text) };
        p.text(&abbr, r, &st);
    }

    fn draw_team_logo(&self, p: &mut Painter, logo: Option<&str>, abbr: &str, color: Option<Rgba>, r: RectF, theme: &Theme) {
        if let Some(url) = logo
            && let Some(bmp) = self.crests.get(url)
        {
            p.scaled_image(bmp, r);
            return;
        }
        let bg = color.map(|c| faint(c, 0x38)).unwrap_or_else(|| faint(theme.text, BTN_ALPHA));
        p.circle(r.x + r.w / 2.0, r.y + r.h / 2.0, r.w.min(r.h) / 2.0, bg);
        let st = TextStyle { align: Align::Center, ..style(8.5, 700, theme.text) };
        p.text(&abbr.chars().take(3).collect::<String>(), r, &st);
    }

    fn draw_matches_view(&mut self, p: &mut Painter, area: RectF, hits: &mut Vec<HitRegion>) {
        let theme = p.theme.clone();
        let left_w = ((area.w - GAP) * MAIN_SHARE).floor();
        let left = RectF { w: left_w, ..area };
        let right = RectF { x: area.x + left_w + GAP, w: area.w - left_w - GAP, ..area };

        self.draw_featured(p, left, &theme, hits);
        self.draw_sidebar(p, right, &theme, hits);
    }

    fn draw_featured(&self, p: &mut Painter, r: RectF, theme: &Theme, hits: &mut Vec<HitRegion>) {
        p.round_rect(r, RADIUS, faint(theme.text, TILE_ALPHA));
        let inner = r.inset(PAD);

        let Some(m) = self.current_match() else {
            let mid = |size, weight, color| TextStyle { align: Align::Center, ..style(size, weight, color) };
            let msg = if self.loading {
                tr("Loading matches…")
            } else if self.offline {
                tr("Match service didn't answer")
            } else {
                tr("No upcoming matches found")
            };
            p.icon(GLYPH_FLAG, RectF { y: inner.y + 34.0, h: 36.0, ..inner }, 26.0, faint(theme.text, 0x60));
            p.text(msg, RectF { y: inner.y + 76.0, h: 20.0, ..inner }, &mid(12.5, 500, theme.subtext));
            if !self.loading {
                let btn = RectF { x: inner.x + (inner.w - 110.0) / 2.0, y: inner.y + 108.0, w: 110.0, h: 26.0 };
                p.round_rect(btn, btn.h / 2.0, faint(theme.text, BTN_ALPHA));
                p.text(tr("Refresh"), btn, &mid(11.5, 600, theme.text));
                hits.push(HitRegion { rect: btn, action: Action::Football(FootballAction::Refresh), drag: false });
            }
            return;
        };

        // Header row: League name on left, status badge + open link on right.
        let head_h = 20.0;
        let has_url = m.url.is_some();
        let right_reserve = if has_url { 96.0 } else { 74.0 };
        p.text(
            &m.league,
            RectF { w: (inner.w - right_reserve).max(40.0), h: head_h, ..inner },
            &style(11.0, 600, theme.subtext),
        );

        let mut rx = inner.x + inner.w;
        if let Some(url) = &m.url {
            rx -= 22.0;
            let open_r = RectF { x: rx, y: inner.y - 1.0, w: 22.0, h: 22.0 };
            p.icon(GLYPH_OPEN, open_r, 11.0, theme.subtext);
            hits.push(HitRegion { rect: open_r, action: Action::Football(FootballAction::OpenUrl(url.clone())), drag: false });
            rx -= 4.0;
        }

        // Status pill
        let (badge_text, badge_fg, badge_bg, show_dot) = match m.phase {
            p if p.is_active_play() => (m.phase.short_label(&m.clock), LIVE_GREEN, faint(LIVE_GREEN, 0x26), true),
            p if p.is_live() => (m.phase.short_label(&m.clock), BREAK_AMBER, faint(BREAK_AMBER, 0x26), false),
            MatchPhase::Scheduled => (format_kickoff(m.kickoff_utc, now_utc()), theme.subtext, faint(theme.text, 0x16), false),
            _ => (m.phase.short_label(&m.clock), theme.subtext, faint(theme.text, 0x16), false),
        };
        let badge_st = TextStyle { align: Align::Center, ..style(10.5, 700, badge_fg) };
        let dot_w = if show_dot { 10.0 } else { 0.0 };
        let bw = (p.text_width(&badge_text, &badge_st).ceil() + 14.0 + dot_w).min(120.0);
        let badge_r = RectF { x: rx - bw, y: inner.y + 1.0, w: bw, h: 18.0 };
        p.round_rect(badge_r, 9.0, badge_bg);
        if show_dot {
            p.circle(badge_r.x + 9.0, badge_r.y + badge_r.h / 2.0, 3.0, LIVE_GREEN);
            p.text(&badge_text, RectF { x: badge_r.x + 12.0, w: badge_r.w - 14.0, ..badge_r }, &badge_st);
        } else {
            p.text(&badge_text, badge_r, &badge_st);
        }

        // Scoreboard block: Home crest+name | Score | Away crest+name
        let board_y = inner.y + 28.0;
        let crest_sz = 34.0;
        let center_w = 96.0;
        let side_w = ((inner.w - center_w) / 2.0).max(50.0);

        let home_col = RectF { x: inner.x, y: board_y, w: side_w, h: 58.0 };
        let mid_col = RectF { x: inner.x + side_w, y: board_y, w: center_w, h: 58.0 };
        let away_col = RectF { x: mid_col.x + center_w, y: board_y, w: side_w, h: 58.0 };

        let home_crest = RectF { x: home_col.x + (home_col.w - crest_sz) / 2.0, y: home_col.y, w: crest_sz, h: crest_sz };
        let away_crest = RectF { x: away_col.x + (away_col.w - crest_sz) / 2.0, y: away_col.y, w: crest_sz, h: crest_sz };
        self.draw_crest(p, &m.home, home_crest, theme);
        self.draw_crest(p, &m.away, away_crest, theme);

        let name_st = TextStyle { align: Align::Center, ..style(11.5, 600, theme.text) };
        p.text(&m.home.name, RectF { y: home_col.y + crest_sz + 4.0, h: 18.0, ..home_col }, &name_st);
        p.text(&m.away.name, RectF { y: away_col.y + crest_sz + 4.0, h: 18.0, ..away_col }, &name_st);

        if m.phase == MatchPhase::Scheduled {
            let vs_st = TextStyle { align: Align::Center, mono: true, ..style(18.0, 700, theme.subtext) };
            let time_str = chrono::Local
                .timestamp_opt(m.kickoff_utc, 0)
                .single()
                .map(|dt| dt.format("%H:%M").to_string())
                .unwrap_or_else(|| "vs".into());
            p.text(&time_str, RectF { y: mid_col.y + 8.0, h: 28.0, ..mid_col }, &vs_st);
        } else {
            let score_str = m.score_text();
            let sz = if score_str.len() > 7 { 17.0 } else { 24.0 };
            let score_st = TextStyle { align: Align::Center, mono: true, ..style(sz, 700, theme.text) };
            p.text(&score_str, RectF { y: mid_col.y + 4.0, h: 32.0, ..mid_col }, &score_st);
        }

        // Divider + Events / Timeline
        let div_y = board_y + 62.0;
        p.round_rect(RectF { x: inner.x, y: div_y, w: inner.w, h: 1.0 }, 0.5, faint(theme.text, 0x18));

        let ev_area = RectF { x: inner.x, y: div_y + 6.0, w: inner.w, h: (inner.y + inner.h - (div_y + 6.0)).max(0.0) };
        if m.events.is_empty() {
            let note = if m.phase == MatchPhase::Scheduled {
                format_kickoff(m.kickoff_utc, now_utc())
            } else if m.phase.is_live() {
                tr("No goals yet").into()
            } else {
                tr("No goals recorded").into()
            };
            p.text(&note, ev_area, &TextStyle { align: Align::Center, ..style(11.0, 400, theme.subtext) });
            return;
        }

        let home_ev: Vec<&MatchEvent> = m.events.iter().filter(|e| e.home).collect();
        let away_ev: Vec<&MatchEvent> = m.events.iter().filter(|e| !e.home).collect();
        let row_h = 15.5;
        let max_rows = (ev_area.h / row_h).floor().max(1.0) as usize;
        let half_w = (ev_area.w - 8.0) / 2.0;

        for (i, ev) in home_ev.iter().take(max_rows).enumerate() {
            let y = ev_area.y + i as f32 * row_h;
            draw_event_row(p, ev, RectF { x: ev_area.x, y, w: half_w, h: row_h }, true, theme);
        }
        for (i, ev) in away_ev.iter().take(max_rows).enumerate() {
            let y = ev_area.y + i as f32 * row_h;
            draw_event_row(p, ev, RectF { x: ev_area.x + half_w + 8.0, y, w: half_w, h: row_h }, false, theme);
        }
    }

    fn draw_sidebar(&mut self, p: &mut Painter, r: RectF, theme: &Theme, hits: &mut Vec<HitRegion>) {
        p.round_rect(r, RADIUS, faint(theme.text, TILE_ALPHA));
        let inner = r.inset(PAD);

        // Header: "Matches" + Refresh + Add/Teams buttons.
        let head_h = 22.0;
        p.text(tr("Matches"), RectF { w: (inner.w - 50.0).max(40.0), h: head_h, ..inner }, &style(12.0, 600, theme.text));

        let btn_sz = 22.0;
        let add_r = RectF { x: inner.x + inner.w - btn_sz, y: inner.y, w: btn_sz, h: btn_sz };
        let ref_r = RectF { x: add_r.x - btn_sz - 4.0, y: inner.y, w: btn_sz, h: btn_sz };

        p.round_rect(ref_r, btn_sz / 2.0, faint(theme.text, BTN_ALPHA));
        p.icon(GLYPH_REFRESH, ref_r, 10.5, theme.text);
        hits.push(HitRegion { rect: ref_r, action: Action::Football(FootballAction::Refresh), drag: false });

        p.round_rect(add_r, btn_sz / 2.0, faint(theme.accent, 0x30));
        p.icon(GLYPH_ADD, add_r, 10.5, theme.accent);
        hits.push(HitRegion { rect: add_r, action: Action::Football(FootballAction::OpenTeams), drag: false });

        let list_area = RectF { y: inner.y + head_h + 6.0, h: (inner.h - head_h - 6.0).max(0.0), ..inner };
        let step = LIST_ROW_H + LIST_GAP;
        let content_h = (self.matches.len() as f32 * step - LIST_GAP).max(0.0);
        let max_scroll = (content_h - list_area.h).max(0.0);
        self.list_scroll = self.list_scroll.clamp(0.0, max_scroll);
        scroll::report(list_area, self.list_scroll, content_h, false, step);

        let active_id = self.current_match().map(|m| m.id.clone());
        p.push_clip(list_area);
        for (i, m) in self.matches.iter().enumerate() {
            let y = list_area.y + i as f32 * step - self.list_scroll;
            if y + LIST_ROW_H < list_area.y || y > list_area.y + list_area.h {
                continue;
            }
            let row = RectF { x: list_area.x, y, w: list_area.w, h: LIST_ROW_H };
            let is_sel = active_id.as_deref() == Some(m.id.as_str());
            let bg = if is_sel { faint(theme.accent, 0x26) } else { faint(theme.text, 0x10) };
            p.round_rect(row, 9.0, bg);
            if is_sel {
                p.round_rect(RectF { x: row.x + 2.0, y: row.y + 7.0, w: 2.5, h: row.h - 14.0 }, 1.25, theme.accent);
            }
            if row.y >= list_area.y - 4.0 && row.y + row.h <= list_area.y + list_area.h + 4.0 {
                hits.push(HitRegion { rect: row, action: Action::Football(FootballAction::SelectMatch(i)), drag: false });
            }

            let mut x = row.x + 9.0;
            if m.phase.is_live() {
                let dot_c = if m.phase.is_active_play() { LIVE_GREEN } else { BREAK_AMBER };
                p.circle(x + 3.0, row.y + row.h / 2.0, 2.8, dot_c);
                x += 10.0;
            }
            let right_text = if m.phase == MatchPhase::Scheduled {
                chrono::Local
                    .timestamp_opt(m.kickoff_utc, 0)
                    .single()
                    .map(|dt| dt.format("%d.%m").to_string())
                    .unwrap_or_default()
            } else {
                m.phase.short_label(&m.clock)
            };
            let right_c = if m.phase.is_active_play() {
                LIVE_GREEN
            } else if m.phase.is_live() {
                BREAK_AMBER
            } else {
                theme.subtext
            };
            let right_st = TextStyle { align: Align::Right, mono: true, ..style(10.0, 600, right_c) };
            let rw = (p.text_width(&right_text, &right_st).ceil() + 4.0).min(46.0);

            let logo_sz = 18.0;
            let logo_y = row.y + (row.h - logo_sz) / 2.0;
            self.draw_crest(p, &m.home, RectF { x, y: logo_y, w: logo_sz, h: logo_sz }, theme);
            x += logo_sz + 5.0;

            let mid_text = if m.phase == MatchPhase::Scheduled { "–".to_string() } else { m.compact_score() };
            let mid_st = TextStyle { align: Align::Center, mono: true, ..style(11.5, 700, if m.phase == MatchPhase::Scheduled { theme.subtext } else { theme.text }) };
            let mid_w = (p.text_width(&mid_text, &mid_st).ceil() + 6.0).max(24.0);
            p.text(&mid_text, RectF { x, y: row.y, w: mid_w, h: row.h }, &mid_st);
            x += mid_w + 5.0;

            self.draw_crest(p, &m.away, RectF { x, y: logo_y, w: logo_sz, h: logo_sz }, theme);
            p.text(&right_text, RectF { x: row.x + row.w - 8.0 - rw, y: row.y, w: rw, h: row.h }, &right_st);
        }
        p.pop_clip();
    }

    fn draw_teams_view(&mut self, p: &mut Painter, area: RectF, hits: &mut Vec<HitRegion>) {
        let theme = p.theme.clone();
        p.round_rect(area, RADIUS, faint(theme.text, TILE_ALPHA));
        let inner = area.inset(PAD);

        // Top search bar row.
        let top_h = 28.0;
        let mut x = inner.x;
        let can_back = !self.teams.is_empty();
        if can_back {
            let back = RectF { x, y: inner.y, w: top_h, h: top_h };
            p.round_rect(back, top_h / 2.0, faint(theme.text, BTN_ALPHA));
            p.icon(GLYPH_BACK, back, 11.5, theme.text);
            hits.push(HitRegion { rect: back, action: Action::Football(FootballAction::CloseTeams), drag: false });
            x += top_h + 6.0;
        }
        let search_btn_w = top_h;
        let field_w = (inner.x + inner.w - x - search_btn_w - 6.0).max(80.0);
        let field_r = RectF { x, y: inner.y, w: field_w, h: top_h };
        p.round_rect(field_r, top_h / 2.0, faint(theme.text, if self.field.active() { 0x2C } else { BTN_ALPHA }));
        self.field.draw(p, RectF { x: field_r.x + 12.0, w: field_r.w - 24.0, ..field_r }, tr("Search football team…"), 12.0);
        hits.push(HitRegion { rect: field_r, action: Action::Football(FootballAction::FocusSearch), drag: false });

        let go_r = RectF { x: field_r.x + field_r.w + 6.0, y: inner.y, w: search_btn_w, h: top_h };
        p.round_rect(go_r, top_h / 2.0, faint(theme.accent, 0x34));
        p.icon(GLYPH_SEARCH, go_r, 11.5, theme.accent);
        hits.push(HitRegion { rect: go_r, action: Action::Football(FootballAction::RunSearch), drag: false });

        let body = RectF { y: inner.y + top_h + 8.0, h: (inner.h - top_h - 8.0).max(0.0), ..inner };

        if self.searching {
            p.text(tr("Searching…"), body, &TextStyle { align: Align::Center, ..style(12.0, 400, theme.subtext) });
            return;
        }
        if self.search_failed {
            p.text(tr("Match service didn't answer"), body, &TextStyle { align: Align::Center, ..style(12.0, 400, theme.subtext) });
            return;
        }

        // Show search results when query is non-empty and results exist (or empty message).
        let showing_search = !self.field.text.trim().is_empty() && (!self.results.is_empty() || !self.searching);
        if !self.results.is_empty() {
            let step = TEAM_ROW_H + 4.0;
            let content_h = (self.results.len() as f32 * step - 4.0).max(0.0);
            self.teams_scroll = self.teams_scroll.clamp(0.0, (content_h - body.h).max(0.0));
            scroll::report(body, self.teams_scroll, content_h, false, step);

            p.push_clip(body);
            for (i, t) in self.results.iter().enumerate() {
                let y = body.y + i as f32 * step - self.teams_scroll;
                if y + TEAM_ROW_H < body.y || y > body.y + body.h {
                    continue;
                }
                let row = RectF { x: body.x, y, w: body.w, h: TEAM_ROW_H };
                let followed = self.is_followed(&t.id);
                p.round_rect(row, 8.0, faint(if followed { theme.accent } else { theme.text }, if followed { 0x22 } else { 0x10 }));
                self.draw_team_logo(p, t.logo.as_deref(), &t.abbr, t.color.as_deref().and_then(super::parse_hex_color), RectF { x: row.x + 8.0, y: row.y + 5.0, w: 20.0, h: 20.0 }, &theme);
                let pill_w = 72.0;
                p.text(&t.name, RectF { x: row.x + 36.0, y: row.y, w: (row.w - 36.0 - pill_w - 80.0).max(40.0), h: row.h }, &style(12.0, 600, theme.text));
                p.text(&t.league, RectF { x: row.x + row.w - pill_w - 84.0, y: row.y, w: 76.0, h: row.h }, &TextStyle { align: Align::Right, ..style(10.5, 400, theme.subtext) });

                let pill = RectF { x: row.x + row.w - pill_w - 6.0, y: row.y + 4.0, w: pill_w, h: row.h - 8.0 };
                p.round_rect(pill, pill.h / 2.0, if followed { faint(LIVE_GREEN, 0x30) } else { faint(theme.accent, 0x30) });
                let label = if followed { tr("Following") } else { tr("Follow") };
                let color = if followed { LIVE_GREEN } else { theme.accent };
                p.text(label, pill, &TextStyle { align: Align::Center, ..style(10.5, 600, color) });
                if row.y >= body.y - 4.0 && row.y + row.h <= body.y + body.h + 4.0 {
                    hits.push(HitRegion { rect: row, action: Action::Football(FootballAction::ToggleTeam(t.id.clone())), drag: false });
                }
            }
            p.pop_clip();
            return;
        }
        let _ = showing_search;

        // Otherwise show currently followed teams (if any) + quick-pick popular clubs grid.
        let popular = popular_teams();
        let cols = 2usize;
        let col_gap = 6.0;
        let col_w = (body.w - col_gap) / cols as f32;
        let mut cursor_y = 0.0;
        let mut total_h = 0.0;
        if !self.teams.is_empty() {
            total_h += 18.0 + ((self.teams.len().div_ceil(cols)) as f32 * (TEAM_ROW_H + 4.0)) + 6.0;
        }
        total_h += 18.0 + ((popular.len().div_ceil(cols)) as f32 * (TEAM_ROW_H + 4.0));
        self.teams_scroll = self.teams_scroll.clamp(0.0, (total_h - body.h).max(0.0));
        scroll::report(body, self.teams_scroll, total_h, false, TEAM_ROW_H + 4.0);

        p.push_clip(body);
        if !self.teams.is_empty() {
            let y = body.y + cursor_y - self.teams_scroll;
            p.text(tr("Following"), RectF { x: body.x, y, w: body.w, h: 16.0 }, &style(10.5, 600, theme.subtext));
            cursor_y += 18.0;
            for (i, t) in self.teams.iter().enumerate() {
                let cx = body.x + (i % cols) as f32 * (col_w + col_gap);
                let cy = body.y + cursor_y + (i / cols) as f32 * (TEAM_ROW_H + 4.0) - self.teams_scroll;
                let row = RectF { x: cx, y: cy, w: col_w, h: TEAM_ROW_H };
                if row.y + row.h >= body.y && row.y <= body.y + body.h {
                    p.round_rect(row, 8.0, faint(theme.accent, 0x22));
                    self.draw_team_logo(p, t.logo.as_deref(), &t.abbr, t.color.as_deref().and_then(super::parse_hex_color), RectF { x: row.x + 6.0, y: row.y + 5.0, w: 20.0, h: 20.0 }, &theme);
                    p.text(&t.name, RectF { x: row.x + 32.0, y: row.y, w: (row.w - 58.0).max(20.0), h: row.h }, &style(11.5, 600, theme.text));
                    let rm = RectF { x: row.x + row.w - 24.0, y: row.y + 3.0, w: 22.0, h: 24.0 };
                    p.icon(GLYPH_REMOVE, rm, 9.5, theme.subtext);
                    if row.y >= body.y - 4.0 && row.y + row.h <= body.y + body.h + 4.0 {
                        hits.push(HitRegion { rect: row, action: Action::Football(FootballAction::RemoveTeam(t.id.clone())), drag: false });
                    }
                }
            }
            cursor_y += (self.teams.len().div_ceil(cols) as f32) * (TEAM_ROW_H + 4.0) + 6.0;
        }

        let y = body.y + cursor_y - self.teams_scroll;
        p.text(tr("Popular clubs"), RectF { x: body.x, y, w: body.w, h: 16.0 }, &style(10.5, 600, theme.subtext));
        cursor_y += 18.0;

        for (i, t) in popular.iter().enumerate() {
            let cx = body.x + (i % cols) as f32 * (col_w + col_gap);
            let cy = body.y + cursor_y + (i / cols) as f32 * (TEAM_ROW_H + 4.0) - self.teams_scroll;
            let row = RectF { x: cx, y: cy, w: col_w, h: TEAM_ROW_H };
            if row.y + row.h < body.y || row.y > body.y + body.h {
                continue;
            }
            let followed = self.is_followed(&t.id);
            p.round_rect(row, 8.0, faint(if followed { LIVE_GREEN } else { theme.text }, if followed { 0x22 } else { 0x10 }));
            self.draw_team_logo(p, t.logo.as_deref(), &t.abbr, t.color.as_deref().and_then(super::parse_hex_color), RectF { x: row.x + 6.0, y: row.y + 5.0, w: 20.0, h: 20.0 }, &theme);
            p.text(&t.name, RectF { x: row.x + 32.0, y: row.y, w: (row.w - 58.0).max(20.0), h: row.h }, &style(11.5, 500, theme.text));
            let mark = RectF { x: row.x + row.w - 24.0, y: row.y + 3.0, w: 22.0, h: 24.0 };
            p.icon(if followed { GLYPH_CHECK } else { GLYPH_ADD }, mark, 10.0, if followed { LIVE_GREEN } else { theme.subtext });
            if row.y >= body.y - 4.0 && row.y + row.h <= body.y + body.h + 4.0 {
                hits.push(HitRegion { rect: row, action: Action::Football(FootballAction::ToggleTeam(t.id.clone())), drag: false });
            }
        }
        p.pop_clip();
    }
}

fn draw_event_row(p: &mut Painter, ev: &MatchEvent, r: RectF, home: bool, theme: &Theme) {
    let suffix = match ev.kind {
        EventKind::Penalty => " (P)",
        EventKind::OwnGoal => " (OG)",
        EventKind::Goal | EventKind::RedCard => "",
    };
    let text = if ev.player.is_empty() {
        format!("{}{suffix}", ev.clock)
    } else if home {
        format!("{} {}{suffix}", ev.clock, ev.player)
    } else {
        format!("{}{suffix} {}", ev.player, ev.clock)
    };
    let st = TextStyle { align: if home { Align::Left } else { Align::Right }, ..style(10.5, 400, theme.subtext) };

    let icon_w = 12.0;
    if home {
        draw_event_mark(p, ev.kind, r.x + 3.0, r.y + r.h / 2.0, theme.text);
        p.text(&text, RectF { x: r.x + icon_w + 2.0, w: (r.w - icon_w - 2.0).max(10.0), ..r }, &st);
    } else {
        draw_event_mark(p, ev.kind, r.x + r.w - 5.0, r.y + r.h / 2.0, theme.text);
        p.text(&text, RectF { x: r.x, w: (r.w - icon_w - 2.0).max(10.0), ..r }, &st);
    }
}

fn draw_event_mark(p: &mut Painter, kind: EventKind, cx: f32, cy: f32, text_color: Rgba) {
    match kind {
        EventKind::RedCard => {
            p.round_rect(RectF { x: cx - 2.5, y: cy - 4.0, w: 5.0, h: 8.0 }, 1.0, RED_CARD);
        }
        EventKind::Goal | EventKind::Penalty | EventKind::OwnGoal => {
            let c = if kind == EventKind::OwnGoal { BREAK_AMBER } else { text_color };
            p.circle(cx, cy, 2.8, c);
        }
    }
}

impl Panel for FootballPanel {
    fn id(&self) -> PanelId {
        PanelId::Football
    }

    fn on_open(&mut self, ctx: &mut Ctx) {
        self.sync_config(ctx);
        // Prefetch crests for popular clubs when opening the Teams picker.
        if self.view == View::Teams {
            let logos: Vec<String> = popular_teams().into_iter().filter_map(|t| t.logo).collect();
            self.request_missing_crests(logos, ctx.tx);
        }
    }

    fn on_close(&mut self, _ctx: &mut Ctx) {
        self.field.release();
        if self.teams.is_empty() {
            self.worker = None;
        }
    }

    fn draw(&mut self, p: &mut Painter, area: RectF, hits: &mut Vec<HitRegion>) {
        match self.view {
            View::Matches => self.draw_matches_view(p, area, hits),
            View::Teams => self.draw_teams_view(p, area, hits),
        }
    }

    fn on_action(&mut self, a: &Action, ctx: &mut Ctx) -> bool {
        let Action::Football(fa) = a else { return false };
        match fa {
            FootballAction::SelectMatch(i) => {
                if let Some(m) = self.matches.get(*i) {
                    self.selected = Some(m.id.clone());
                    return true;
                }
                false
            }
            FootballAction::OpenTeams => {
                self.view = View::Teams;
                self.teams_scroll = 0.0;
                let logos: Vec<String> = popular_teams().into_iter().filter_map(|t| t.logo).collect();
                self.request_missing_crests(logos, ctx.tx);
                true
            }
            FootballAction::CloseTeams => {
                self.field.release();
                self.view = View::Matches;
                true
            }
            FootballAction::FocusSearch => {
                self.field.focus(ctx.hwnd);
                true
            }
            FootballAction::RunSearch => {
                self.trigger_search(ctx);
                true
            }
            FootballAction::ToggleTeam(id) => {
                self.toggle_team(id, ctx);
                true
            }
            FootballAction::RemoveTeam(id) => {
                self.toggle_team(id, ctx);
                true
            }
            FootballAction::Refresh => {
                if !self.teams.is_empty() {
                    self.loading = true;
                    self.offline = false;
                    self.ensure_worker(ctx.tx).refresh();
                }
                true
            }
            FootballAction::OpenUrl(url) => {
                open_url(url);
                false
            }
        }
    }

    fn on_event(&mut self, e: &AppEvent, ctx: &mut Ctx) -> bool {
        match e {
            AppEvent::ConfigChanged => self.sync_config(ctx),
            AppEvent::Football(News::Matches { matches, offline }) => {
                if self.goal_popups && !self.matches.is_empty() {
                    for (score, detail) in detect_goals(&self.matches, matches) {
                        self.popups.push(PopupKind::Goal { score, detail });
                    }
                }
                self.matches = matches.clone();
                self.offline = *offline;
                self.loading = false;
                if self.selected.as_ref().is_none_or(|id| !self.matches.iter().any(|m| &m.id == id)) {
                    self.selected = self.matches.first().map(|m| m.id.clone());
                }
                true
            }
            AppEvent::Football(News::SearchResults { query, teams, failed }) => {
                if query != self.field.text.trim() && !query.is_empty() {
                    return false;
                }
                self.searching = false;
                self.search_failed = *failed;
                self.results = teams.clone();
                true
            }
            AppEvent::Football(News::Crest { url, size: (w, h), pixels }) => {
                if let Ok(bmp) = upload_pbgra(ctx.dev, *w, *h, pixels) {
                    self.crests.insert(url.clone(), bmp);
                    return true;
                }
                false
            }
            AppEvent::Football(News::TeamsChanged) => {
                let store: FootballStore = kept::load(&store_path());
                self.teams = store.teams;
                let ids: Vec<String> = self.teams.iter().map(|t| t.id.clone()).collect();
                if ids.is_empty() {
                    self.worker = None;
                    self.matches.clear();
                    self.selected = None;
                    self.loading = false;
                    self.view = View::Teams;
                } else {
                    self.loading = true;
                    self.view = View::Matches;
                    self.ensure_worker(ctx.tx).set_teams(ids);
                }
                true
            }
            _ => false,
        }
    }

    fn on_char(&mut self, c: char, ctx: &mut Ctx) -> bool {
        if self.view != View::Teams || !self.field.has_keyboard() {
            return false;
        }
        if c == '\r' || c == '\n' {
            self.trigger_search(ctx);
            return true;
        }
        if c == '\u{1b}' {
            self.field.text.clear();
            self.results.clear();
            self.field.release();
            return true;
        }
        self.field.type_char(c);
        if self.field.text.trim().is_empty() {
            self.results.clear();
            self.search_failed = false;
        }
        true
    }

    fn on_key(&mut self, key: VIRTUAL_KEY, ctx: &mut Ctx) -> bool {
        if self.view != View::Teams || !self.field.has_keyboard() {
            return false;
        }
        match key {
            VK_RETURN => {
                self.trigger_search(ctx);
                true
            }
            VK_ESCAPE => {
                self.field.release();
                true
            }
            _ => false,
        }
    }

    fn holds_open(&self) -> bool {
        self.view == View::Teams && self.field.has_keyboard()
    }

    fn smooth_wheel(&self) -> bool {
        true
    }

    fn set_scroll(&mut self, offset: f32) {
        match self.view {
            View::Matches => self.list_scroll = offset.max(0.0),
            View::Teams => self.teams_scroll = offset.max(0.0),
        }
    }

    fn on_wheel(&mut self, delta: i32) -> bool {
        let step = -(delta as f32 / 120.0) * (LIST_ROW_H + LIST_GAP);
        match self.view {
            View::Matches => self.list_scroll = (self.list_scroll + step).max(0.0),
            View::Teams => self.teams_scroll = (self.teams_scroll + step).max(0.0),
        }
        true
    }

    fn take_popups(&mut self) -> Vec<PopupKind> {
        std::mem::take(&mut self.popups)
    }

    fn live_match(&self) -> Option<LiveMatch> {
        if !self.closed_pill {
            return None;
        }
        let m = select_live(&self.matches)?;
        Some(LiveMatch {
            home_abbr: m.home.abbr.clone(),
            away_abbr: m.away.abbr.clone(),
            home_score: m.home.score,
            away_score: m.away.score,
            clock: m.phase.short_label(&m.clock),
            active_play: m.phase.is_active_play(),
            home_art: m.home.logo.as_ref().and_then(|u| self.crests.get(u).cloned()),
            away_art: m.away.logo.as_ref().and_then(|u| self.crests.get(u).cloned()),
            home_color: m.home.color,
            away_color: m.away.color,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::football::demo_matches;

    #[test]
    #[ignore]
    fn picture_football() {
        let mut p = FootballPanel {
            teams: vec![popular_teams().remove(0).into_followed()],
            matches: demo_matches(now_utc()),
            selected: Some("demo-1".into()),
            view: View::Matches,
            field: Field::default(),
            searching: false,
            search_failed: false,
            results: Vec::new(),
            offline: false,
            loading: false,
            crests: HashMap::new(),
            worker: None,
            popups: Vec::new(),
            list_scroll: 0.0,
            teams_scroll: 0.0,
            closed_pill: true,
            goal_popups: true,
        };
        crate::ui::painter::shot::tab(PanelId::Football, |painter, area, hits| p.draw(painter, area, hits));
    }
}
