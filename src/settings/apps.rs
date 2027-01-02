//! Settings' app pickers (#27): which assistants the AI tab shows, adding
//! the user's own, the music player the island follows, and the user's own
//! players (#481).

use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};

use super::widgets::{self, INSET, Pointer, faint};
use crate::ai::{self, LINKS};
use crate::config::{AiApp, AiCfg, Config};
use crate::i18n::tr;
use crate::layout::RectF;
use crate::log;
use crate::music::own;
use crate::ui::painter::{Painter, TextStyle};

/// What a press does here.
#[derive(Clone, Debug, PartialEq)]
pub enum AppsHit {
    /// A built-in assistant shown (true) or hidden.
    Show(&'static str, bool),
    /// Takes the user's own assistant number `n` away.
    Remove(usize),
    Add(AiApp),
    Paste,
    /// The player to follow; "" = the one playing.
    Player(String),
    /// A player of the user's own, or the one number `n` taken away.
    AddPlayer(AiApp),
    RemovePlayer(usize),
    PastePlayer,
    /// Every app to choose from, or only the music players again.
    AllApps(bool),
}

/// From the row's top to the first chip; chips' least width, height and gap.
pub(super) const TOP: f32 = 60.0;
const CHIP_W: f32 = 150.0;
const CHIP_H: f32 = 42.0;
const GAP: f32 = 10.0;
pub(super) const LINE_H: f32 = 20.0;
const BUTTON_H: f32 = 30.0;
/// Under the last thing in a row.
pub(super) const BOTTOM: f32 = 20.0;

fn in_row(w: f32) -> usize {
    ((w - 2.0 * INSET + GAP) / (CHIP_W + GAP)).max(1.0) as usize
}

/// Chip number `i`, the chips sharing the card's width.
pub(super) fn chip_at(r: RectF, top: f32, i: usize) -> RectF {
    let n = in_row(r.w);
    let w = (r.w - 2.0 * INSET - (n - 1) as f32 * GAP) / n as f32;
    RectF { x: r.x + INSET + (i % n) as f32 * (w + GAP), y: top + (i / n) as f32 * (CHIP_H + GAP), w, h: CHIP_H }
}

pub(super) fn grid_h(count: usize, w: f32) -> f32 {
    if count == 0 { 0.0 } else { count.div_ceil(in_row(w)) as f32 * (CHIP_H + GAP) - GAP }
}

pub(super) fn note(p: &mut Painter, r: RectF, y: f32, words: &str) {
    let st = TextStyle { size: 12.0, color: faint(0x80), ..TextStyle::default() };
    p.text(words, RectF { x: r.x + INSET, y, w: r.w - 2.0 * INSET, h: LINE_H }, &st);
}

// --- Which assistants the AI tab shows ---------------------------------

pub fn assistants_height(cfg: &Config, w: f32) -> f32 {
    TOP + grid_h(LINKS.len() + cfg.ai.apps.len(), w) + BOTTOM
}

/// The built-in ones lit when shown, then the user's own with ×.
pub fn draw_assistants(p: &mut Painter, ptr: &Pointer, r: RectF, cfg: &Config, hits: &mut Vec<(RectF, AppsHit)>) {
    let top = r.y + TOP;
    for (i, entry) in ai::ordered_entries(&cfg.ai).into_iter().enumerate() {
        let chip = chip_at(r, top, i);
        match entry {
            ai::Entry::BuiltIn(link) => {
                let shown = !ai::is_hidden(&cfg.ai, link.id);
                widgets::chip(p, ptr, chip, link.name, None, shown);
                hits.push((chip, AppsHit::Show(link.id, !shown)));
            }
            ai::Entry::Own(j, app) => {
                let kind = if ai::is_site(&app.target) { tr("Website") } else { tr("App") };
                widgets::own_chip(p, ptr, chip, &app.name, Some(kind));
                let x = RectF { x: chip.x + chip.w - 30.0, w: 26.0, ..chip };
                widgets::cross(p, ptr, x, 9.0);
                hits.push((x, AppsHit::Remove(j)));
            }
        }
    }
}

/// `ai.hidden` after showing or hiding `id`; the last tile shown stays.
pub fn hidden_after(cfg: &Config, id: &str, show: bool) -> Option<Vec<String>> {
    let list: Vec<String> = if show {
        cfg.ai.hidden.iter().filter(|h| *h != id).cloned().collect()
    } else {
        cfg.ai.hidden.iter().cloned().chain([id.to_string()]).collect()
    };
    let left = crate::config::AiCfg { hidden: list.clone(), apps: cfg.ai.apps.clone(), ..Default::default() };
    (show || !ai::tiles(&left).is_empty()).then_some(list)
}

// --- Adding one's own ---------------------------------------------------

/// The apps Windows lists (name, AppUserModelID), once read.
static APPS: Mutex<Option<Vec<(String, String)>>> = Mutex::new(None);
static LOOKING: AtomicBool = AtomicBool::new(false);

/// Reads the apps on this PC again, on a thread of its own.
pub fn look_again() {
    if LOOKING.swap(true, Ordering::SeqCst) {
        return;
    }
    if let Ok(mut a) = APPS.lock() {
        *a = None;
    }
    let spawned = std::thread::Builder::new().name("settings-apps".into()).spawn(|| {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        }
        let list = crate::search::shell::app_list();
        if let Ok(mut a) = APPS.lock() {
            *a = Some(list);
        }
        LOOKING.store(false, Ordering::SeqCst);
    });
    if let Err(e) = spawned {
        log::debug(&format!("settings apps: {e}"));
        LOOKING.store(false, Ordering::SeqCst);
    }
}

/// Whether the apps are still being read.
pub fn looking() -> bool {
    LOOKING.load(Ordering::SeqCst)
}

/// What shows in the found part: the apps not added yet, or a line saying why none.
#[derive(Debug, PartialEq)]
enum Found {
    Apps(Vec<AiApp>),
    Words(&'static str),
}

fn found_part(cfg: &Config) -> Found {
    if !ai::has_room(&cfg.ai) {
        return Found::Words(k!("The AI tab is full: hide one to add another."));
    }
    match APPS.lock().ok().as_deref() {
        Some(Some(apps)) => found_among(apps, &cfg.ai),
        _ => Found::Words(k!("Looking for apps on this PC\u{2026}")),
    }
}

fn found_among(apps: &[(String, String)], cfg: &AiCfg) -> Found {
    let new = ai::found(apps, cfg);
    if !new.is_empty() {
        return Found::Apps(new);
    }
    // Without the user's own list, those added already are found too.
    if ai::found(apps, &AiCfg::default()).is_empty() {
        Found::Words(k!("No AI apps found on this PC."))
    } else {
        Found::Words(k!("The AI apps on this PC are all in the AI tab."))
    }
}

pub fn add_height(cfg: &Config, w: f32) -> f32 {
    let part = match found_part(cfg) {
        Found::Apps(list) => grid_h(list.len(), w),
        Found::Words(_) => LINE_H,
    };
    TOP + part + GAP + LINE_H + 8.0 + BUTTON_H + BOTTOM
}

/// The assistants found on this PC, then Paste link; `said` is what the
/// last paste found wrong.
pub fn draw_add(p: &mut Painter, ptr: &Pointer, r: RectF, cfg: &Config, said: Option<&str>, hits: &mut Vec<(RectF, AppsHit)>) {
    let top = r.y + TOP;
    let mut y = top;
    match found_part(cfg) {
        Found::Apps(list) => {
            for (i, a) in list.iter().enumerate() {
                let chip = chip_at(r, top, i);
                widgets::chip(p, ptr, chip, &a.name, Some(tr("Click to add")), false);
                hits.push((chip, AppsHit::Add(a.clone())));
            }
            y += grid_h(list.len(), r.w);
        }
        Found::Words(w) => {
            note(p, r, y, tr(w));
            y += LINE_H;
        }
    }
    y += GAP;
    note(p, r, y, tr("Or copy a website's link or a program's path, then press Paste link."));
    y += LINE_H + 8.0;
    if ai::has_room(&cfg.ai) {
        let b = widgets::button(p, ptr, r.x + INSET, y, tr("Paste link"));
        hits.push((b, AppsHit::Paste));
        if let Some(said) = said {
            let st = TextStyle { size: 12.0, color: faint(0xB0), ..TextStyle::default() };
            p.text(said, RectF { x: b.x + b.w + 12.0, y: y + 5.0, w: r.x + r.w - INSET - b.x - b.w - 12.0, h: LINE_H }, &st);
        }
    }
}

/// `ai.apps` with `new` added at the end, unless it is there already or
/// the tab is full.
pub fn apps_after_adding(cfg: &Config, new: AiApp) -> Option<Vec<AiApp>> {
    let there = cfg.ai.apps.iter().any(|a| a.target.eq_ignore_ascii_case(&new.target));
    (!there && ai::has_room(&cfg.ai) && ai::opens(&new.target)).then(|| cfg.ai.apps.iter().cloned().chain([new]).collect())
}

// --- The music player to follow -----------------------------------------

/// The players to pick from: those seen with music, and the chosen one.
fn players(cfg: &Config) -> Vec<String> {
    let mut list = crate::music::session::players_seen();
    let chosen = &cfg.music.player;
    if !chosen.is_empty() && !list.iter().any(|p| p.eq_ignore_ascii_case(chosen)) {
        list.push(chosen.clone());
    }
    list
}

pub fn player_height(cfg: &Config, w: f32) -> f32 {
    let n = players(cfg).len();
    TOP + grid_h(n + 1, w) + if n == 0 { GAP + LINE_H } else { 0.0 } + BOTTOM
}

pub fn draw_player(p: &mut Painter, ptr: &Pointer, r: RectF, cfg: &Config, hits: &mut Vec<(RectF, AppsHit)>) {
    let top = r.y + TOP;
    let chosen = &cfg.music.player;
    let auto = chip_at(r, top, 0);
    widgets::chip(p, ptr, auto, tr("Automatic"), Some(tr("The one playing")), chosen.is_empty());
    hits.push((auto, AppsHit::Player(String::new())));
    let list = players(cfg);
    for (i, id) in list.iter().enumerate() {
        let chip = chip_at(r, top, i + 1);
        let name = crate::music::panel::app_name(id);
        widgets::chip(p, ptr, chip, &name, None, id.eq_ignore_ascii_case(chosen));
        hits.push((chip, AppsHit::Player(id.clone())));
    }
    if list.is_empty() {
        note(p, r, top + CHIP_H + GAP, tr("Apps show up here once they play something."));
    }
}

// --- The user's own players (#481) ---------------------------------------

/// What can be added; `all`: every app, not only the music players.
fn players_to_add(own: &[AiApp], all: bool) -> Found {
    if !own::has_room(own) {
        return Found::Words(k!("No room for more: take one away first."));
    }
    match APPS.lock().ok().as_deref() {
        Some(Some(apps)) => {
            let list = own::to_add(apps, own, all);
            if list.is_empty() { Found::Words(k!("No more music apps found on this PC.")) } else { Found::Apps(list) }
        }
        _ => Found::Words(k!("Looking for apps on this PC\u{2026}")),
    }
}

/// From the row's top: where what can be added begins, the words under it,
/// the buttons, and the row's end.
fn own_places(own: usize, found: &Found, w: f32) -> (f32, f32, f32, f32) {
    let found_y = TOP + if own == 0 { 0.0 } else { grid_h(own, w) + 2.0 * GAP };
    let words_y = match found {
        Found::Apps(list) => found_y + grid_h(list.len(), w) + GAP,
        // No words about adding when there is no room.
        Found::Words(_) => found_y + LINE_H,
    };
    let buttons_y = words_y + LINE_H + 8.0;
    (found_y, words_y, buttons_y, if own < own::MOST { buttons_y + BUTTON_H + BOTTOM } else { words_y + BOTTOM })
}

pub fn own_height(cfg: &Config, all: bool, w: f32) -> f32 {
    let own = &cfg.music.players;
    own_places(own.len(), &players_to_add(own, all), w).3
}

/// The user's own players with ×, those on this PC to add, then All apps and
/// Paste link. `seen`: the window's height; of a long list only what is in it is drawn.
pub fn draw_own(p: &mut Painter, ptr: &Pointer, r: RectF, own: &[AiApp], all: bool, said: Option<&str>, seen: f32, hits: &mut Vec<(RectF, AppsHit)>) {
    for (i, a) in own.iter().enumerate() {
        let chip = chip_at(r, r.y + TOP, i);
        widgets::own_chip(p, ptr, chip, &a.name, Some(if ai::is_site(&a.target) { tr("Website") } else { tr("App") }));
        let x = RectF { x: chip.x + chip.w - 30.0, w: 26.0, ..chip };
        widgets::cross(p, ptr, x, 9.0);
        hits.push((x, AppsHit::RemovePlayer(i)));
    }
    let found = players_to_add(own, all);
    let (found_y, words_y, buttons_y, _) = own_places(own.len(), &found, r.w);
    match &found {
        Found::Apps(list) => {
            for (i, a) in list.iter().enumerate() {
                let chip = chip_at(r, r.y + found_y, i);
                if chip.y + chip.h > 0.0 && chip.y < seen {
                    widgets::chip(p, ptr, chip, &a.name, Some(tr("Click to add")), false);
                    hits.push((chip, AppsHit::AddPlayer(a.clone())));
                }
            }
        }
        Found::Words(w) => note(p, r, r.y + found_y, tr(w)),
    }
    if !own::has_room(own) {
        return;
    }
    note(p, r, r.y + words_y, tr("Or copy a website's link or a program's path, then press Paste link."));
    let y = r.y + buttons_y;
    let more = widgets::button(p, ptr, r.x + INSET, y, if all { tr("Back") } else { tr("All apps") });
    hits.push((more, AppsHit::AllApps(!all)));
    let paste = widgets::button(p, ptr, more.x + more.w + GAP, y, tr("Paste link"));
    hits.push((paste, AppsHit::PastePlayer));
    if let Some(said) = said {
        let x = paste.x + paste.w + 12.0;
        let st = TextStyle { size: 12.0, color: faint(0xB0), ..TextStyle::default() };
        p.text(said, RectF { x, y: y + 5.0, w: r.x + r.w - INSET - x, h: LINE_H }, &st);
    }
}

/// For pictures: the apps this PC would have.
#[cfg(test)]
pub fn pretend_apps(names: &[&str]) {
    *APPS.lock().unwrap() = Some(names.iter().map(|n| (n.to_string(), format!("{}.app!App", n.replace(' ', "")))).collect());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ones_own_players_and_what_can_be_added_dont_overlap() {
        let apps = |n: usize| Found::Apps((0..n).map(|i| own::app("P", &format!("p{i}.exe"))).collect());
        for w in [420.0, 600.0, 900.0] {
            for own in 0..=own::MOST {
                for found in [apps(1), apps(7), Found::Words("none")] {
                    let (found_y, words_y, buttons_y, end) = own_places(own, &found, w);
                    assert!(own == 0 || found_y > TOP + grid_h(own, w), "{own} at {w}");
                    assert!(found_y < words_y && words_y < buttons_y && end > words_y);
                }
            }
        }
    }

    #[test]
    fn hiding_and_showing_an_assistant_writes_the_list_once_each() {
        let mut cfg = Config::default();
        let hidden = hidden_after(&cfg, "poe", false).expect("hidden");
        assert_eq!(hidden, vec!["poe".to_string()]);
        cfg.ai.hidden = hidden;
        assert_eq!(hidden_after(&cfg, "poe", true), Some(vec![]));
    }

    #[test]
    fn the_last_assistant_shown_stays() {
        let mut cfg = Config::default();
        cfg.ai.hidden = LINKS.iter().skip(1).map(|l| l.id.to_string()).collect();
        assert_eq!(hidden_after(&cfg, LINKS[0].id, false), None);
    }

    #[test]
    fn an_assistant_is_added_once_and_only_while_there_is_room() {
        let mut cfg = Config::default();
        let jan = AiApp { name: "Jan".into(), target: r"shell:AppsFolder\Jan.ai!App".into() };
        let list = apps_after_adding(&cfg, jan.clone()).expect("added");
        cfg.ai.apps = list;
        assert_eq!(apps_after_adding(&cfg, jan), None, "already there");
        cfg.ai.apps = (0..7).map(|i| AiApp { name: format!("S{i}"), target: format!("https://s{i}.example.com/") }).collect();
        assert_eq!(apps_after_adding(&cfg, AiApp { name: "X".into(), target: "https://x.example.com/".into() }), None, "full");
        assert_eq!(apps_after_adding(&Config::default(), AiApp { name: "X".into(), target: "cmd /c x".into() }), None, "not openable");
    }

    #[test]
    fn no_ai_apps_and_all_of_them_added_are_told_apart() {
        let pc = |names: &[&str]| -> Vec<(String, String)> { names.iter().map(|n| (n.to_string(), format!("{n}.app!App"))).collect() };
        let mut cfg = AiCfg::default();
        assert_eq!(found_among(&pc(&["Notepad"]), &cfg), Found::Words("No AI apps found on this PC."));
        let Found::Apps(new) = found_among(&pc(&["Notepad", "Claude"]), &cfg) else { panic!("Claude is found") };
        cfg.apps = new;
        assert_eq!(found_among(&pc(&["Notepad", "Claude"]), &cfg), Found::Words("The AI apps on this PC are all in the AI tab."));
        assert!(matches!(found_among(&pc(&["Claude", "Jan"]), &cfg), Found::Apps(l) if l.len() == 1), "one is new");
    }

    #[test]
    fn chips_stay_inside_the_card_and_heights_grow_with_them() {
        let r = RectF { x: 0.0, y: 0.0, w: 600.0, h: 400.0 };
        for i in 0..20 {
            let c = chip_at(r, TOP, i);
            assert!(c.x >= INSET - 0.01 && c.x + c.w <= r.w - INSET + 0.01);
        }
        let mut cfg = Config::default();
        let before = assistants_height(&cfg, r.w);
        cfg.ai.apps = (0..4).map(|i| AiApp { name: format!("S{i}"), target: format!("https://s{i}.example.com/") }).collect();
        assert!(assistants_height(&cfg, r.w) > before);
    }
}
