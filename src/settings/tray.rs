//! Settings' list of the icons by the clock: which of them stay on the dock
//! and which go under "^" (#399).

use std::collections::{HashMap, HashSet};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

use windows::Win32::Graphics::Direct2D::ID2D1Bitmap1;

use super::apps::{BOTTOM, LINE_H, TOP, chip_at, grid_h, note};
use super::widgets::{self, Pointer};
use crate::config::TaskbarCfg;
use crate::i18n::tr;
use crate::layout::RectF;
use crate::log;
use crate::render::device::RenderDevice;
use crate::render::image::sign_bitmap;
use crate::taskbar::pins::{expand_known_folder, known_folder};
use crate::taskbar::tray::{chosen, on_dock};
use crate::taskbar::{TrayChoice, tray_choices};
use crate::ui::painter::Painter;

/// One icon in the list.
pub struct TrayApp {
    key: String,
    name: String,
    /// What it says of itself, where a program has more than one.
    sub: Option<String>,
    /// Windows has it on the taskbar.
    windows: bool,
    picture_id: Option<u64>,
    picture: Option<ID2D1Bitmap1>,
}

/// A press: the icon to put on the dock (or not), and where Windows has it.
#[derive(Clone, Debug, PartialEq)]
pub struct TrayHit {
    key: String,
    show: bool,
    windows: bool,
}

impl TrayHit {
    /// `tray_shown` and `tray_hidden` after it.
    pub fn lists(&self, cfg: &TaskbarCfg) -> (Vec<String>, Vec<String>) {
        chosen(&self.key, self.show, self.windows, &cfg.tray_shown, &cfg.tray_hidden)
    }
}

/// What programs call themselves, by their path; read on a thread, as a virus
/// scanner may look at each file first.
static NAMES: Mutex<Option<HashMap<String, String>>> = Mutex::new(None);
static NAMING: AtomicBool = AtomicBool::new(false);

pub(super) fn file_stem(exe: &str) -> String {
    let name = exe.rsplit(['\\', '/']).next().unwrap_or(exe);
    name.strip_suffix(".exe").or_else(|| name.strip_suffix(".EXE")).unwrap_or(name).to_string()
}

fn first_line(tip: &str) -> Option<String> {
    tip.lines().map(str::trim).find(|l| !l.is_empty()).map(str::to_string)
}

/// The icons as listed, by name: what each program is called, or for
/// Explorer's own, what the icon says.
fn listed(choices: Vec<TrayChoice>, names: &HashMap<String, String>) -> Vec<(TrayApp, TrayChoice)> {
    let mut seen = HashSet::new();
    let mut list: Vec<(TrayApp, TrayChoice)> = choices
        .into_iter()
        .filter(|c| seen.insert(c.key.clone()))
        .map(|c| {
            let stem = file_stem(&c.exe);
            let tip = first_line(&c.tip);
            let called = names.get(&c.exe).cloned().filter(|_| !stem.eq_ignore_ascii_case("explorer"));
            let own = if stem.eq_ignore_ascii_case("explorer") { tip.clone() } else { None };
            let name = own.or(called).or((!stem.is_empty()).then_some(stem)).or(tip).unwrap_or_else(|| "?".into());
            let picture_id = c.picture.as_ref().map(|i| i.id());
            (TrayApp { key: c.key.clone(), name, sub: None, windows: c.windows, picture_id, picture: None }, c)
        })
        .collect();
    let mut count: HashMap<String, usize> = HashMap::new();
    for (a, _) in &list {
        *count.entry(a.name.to_lowercase()).or_default() += 1;
    }
    for (a, c) in &mut list {
        if count[&a.name.to_lowercase()] > 1 {
            a.sub = first_line(&c.tip).filter(|t| *t != a.name);
        }
    }
    list.sort_by_cached_key(|(a, _)| (a.name.to_lowercase(), a.key.clone()));
    list
}

/// Reads what the programs `exes` are called, then has `done` called.
fn name_them(exes: Vec<String>, done: impl FnOnce() + Send + 'static) {
    if exes.is_empty() || NAMING.swap(true, Ordering::SeqCst) {
        return;
    }
    let spawned = std::thread::Builder::new().name("settings-tray".into()).spawn(move || {
        let found: Vec<(String, String)> = exes
            .into_iter()
            .map(|e| {
                let name = crate::taskmgr::sys::file_description(&expand_known_folder(&e, known_folder)).unwrap_or_else(|| file_stem(&e));
                (e, name)
            })
            .collect();
        if let Ok(mut n) = NAMES.lock() {
            n.get_or_insert_default().extend(found);
        }
        NAMING.store(false, Ordering::SeqCst);
        done();
    });
    if let Err(e) = spawned {
        log::debug(&format!("settings tray names: {e}"));
        NAMING.store(false, Ordering::SeqCst);
    }
}

/// What is known of the names of `exes`; `done` is called once the others are.
pub(super) fn names_of<'a>(exes: impl Iterator<Item = &'a String>, done: impl FnOnce() + Send + 'static) -> HashMap<String, String> {
    let names = NAMES.lock().ok().and_then(|n| n.clone()).unwrap_or_default();
    let unknown: Vec<String> = exes.filter(|e| !e.is_empty() && !names.contains_key(*e)).cloned().collect::<HashSet<_>>().into_iter().collect();
    name_them(unknown, done);
    names
}

/// Looks at the icons again; whether the list has changed. The pictures are
/// made for a scale and a dark or light window; `done` is called once names
/// that aren't known yet are.
pub fn look(list: &mut Vec<TrayApp>, dev: &RenderDevice, scale: f32, dark: bool, done: impl FnOnce() + Send + 'static) -> bool {
    let Some(choices) = tray_choices() else { return false };
    let names = names_of(choices.iter().map(|c| &c.exe), done);
    let new = listed(choices, &names);
    let same = |a: &TrayApp, b: &TrayApp| (&a.key, &a.name, &a.sub, a.windows, a.picture_id) == (&b.key, &b.name, &b.sub, b.windows, b.picture_id);
    if new.len() == list.len() && new.iter().zip(list.iter()).all(|((a, _), b)| same(a, b)) {
        return false;
    }
    let px = (widgets::PICTURE * scale).round().max(1.0) as u32;
    *list = new
        .into_iter()
        .map(|(a, c)| TrayApp { picture: c.picture.and_then(|i| sign_bitmap(dev, i.handle(), px, dark).ok()), ..a })
        .collect();
    true
}

pub fn height(list: &[TrayApp], w: f32) -> f32 {
    TOP + if list.is_empty() { LINE_H } else { grid_h(list.len(), w) } + BOTTOM
}

pub fn draw(p: &mut Painter, ptr: &Pointer, r: RectF, list: &[TrayApp], cfg: &TaskbarCfg, hits: &mut Vec<(RectF, TrayHit)>) {
    let top = r.y + TOP;
    if list.is_empty() {
        let words = if cfg.enabled { tr("No app has an icon there now.") } else { tr("Turn on PixelPerch's taskbar to choose them here.") };
        return note(p, r, top, words);
    }
    for (i, a) in list.iter().enumerate() {
        let chip = chip_at(r, top, i);
        let on = on_dock(&a.key, &cfg.tray_shown, &cfg.tray_hidden, a.windows);
        widgets::picture_chip(p, ptr, chip, a.picture.as_ref(), &a.name, a.sub.as_deref(), on);
        hits.push((chip, TrayHit { key: a.key.clone(), show: !on, windows: a.windows }));
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;

    /// A made-up icon: its key, name and whether Windows shows it.
    pub fn app(key: &str, name: &str, sub: Option<&str>, windows: bool) -> TrayApp {
        TrayApp { key: key.into(), name: name.into(), sub: sub.map(str::to_string), windows, picture_id: None, picture: None }
    }

    fn choice(key: &str, exe: &str, tip: &str) -> TrayChoice {
        TrayChoice { key: key.into(), exe: exe.into(), tip: tip.into(), windows: false, picture: None }
    }

    #[test]
    fn icons_are_listed_once_by_what_their_program_is_called() {
        let names = HashMap::from([(r"C:\chat.exe".to_string(), "Chat for Windows".to_string()), (r"C:\Windows\explorer.exe".into(), "Windows Explorer".into()), (r"C:\hw.exe".into(), "Sensors".into())]);
        let list = listed(
            vec![
                choice("w", r"C:\Windows\explorer.exe", "Safely remove\nUSB"),
                choice("h1", r"C:\hw.exe", "CPU 41"),
                choice("c", r"C:\chat.exe", "3 new messages"),
                choice("c", r"C:\chat.exe", "again, from another window"),
                choice("h2", r"C:\hw.exe", "GPU 50"),
                choice("n", r"C:\new\Newer.exe", ""),
            ],
            &names,
        );
        let got: Vec<(&str, Option<&str>)> = list.iter().map(|(a, _)| (a.name.as_str(), a.sub.as_deref())).collect();
        assert_eq!(got, [("Chat for Windows", None), ("Newer", None), ("Safely remove", None), ("Sensors", Some("CPU 41")), ("Sensors", Some("GPU 50"))]);
    }

    #[test]
    fn a_press_is_kept_only_where_windows_says_otherwise() {
        let cfg = TaskbarCfg { tray_hidden: vec!["b".into()], ..TaskbarCfg::default() };
        let press = |key: &str, show, windows| TrayHit { key: key.into(), show, windows }.lists(&cfg);
        assert_eq!(press("a", false, true), (vec![], vec!["b".to_string(), "a".into()]));
        assert_eq!(press("b", true, true), (vec![], vec![]));
        assert_eq!(press("c", true, false), (vec!["c".to_string()], vec!["b".to_string()]));
    }
}
