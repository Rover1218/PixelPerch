//! Settings' list of the apps the island hides for: those open now, and those
//! chosen before.

use std::collections::HashSet;

use windows::Win32::Foundation::HWND;

use super::apps::{BOTTOM, LINE_H, TOP, chip_at, grid_h, note};
use super::tray::{file_stem, names_of};
use super::widgets::{self, Pointer};
use crate::i18n::tr;
use crate::layout::RectF;
use crate::presence::app_key;
use crate::taskbar::winwatch::{is_this_program, process_of, task_handles};
use crate::ui::painter::Painter;

/// One app in the list.
#[derive(Clone, Debug, PartialEq)]
pub struct HideApp {
    /// What config.toml keeps (see `app_key`).
    pub key: String,
    pub name: String,
}

/// The apps to list, by name: `open` has the programs with a window now and
/// what they are called; of a `chosen` one that isn't open only the file's name is known.
fn listed(open: Vec<(String, String)>, chosen: &[String]) -> Vec<HideApp> {
    let mut seen = HashSet::new();
    let open = open.into_iter().map(|(exe, name)| HideApp { key: app_key(&exe), name });
    let kept = chosen.iter().map(|c| HideApp { key: app_key(c), name: file_stem(c) });
    let mut list: Vec<HideApp> = open.chain(kept).filter(|a| !a.key.is_empty() && seen.insert(a.key.clone())).collect();
    list.sort_by_cached_key(|a| (a.name.to_lowercase(), a.key.clone()));
    list
}

/// Looks at the open apps again; whether the list has changed. `done` is
/// called once names that aren't known yet are.
pub fn look(list: &mut Vec<HideApp>, chosen: &[String], done: impl FnOnce() + Send + 'static) -> bool {
    let exes: Vec<String> = task_handles().into_iter().filter(|h| !is_this_program(*h)).map(|h| process_of(HWND(h as *mut _)).1).filter(|e| !e.is_empty()).collect();
    let names = names_of(exes.iter(), done);
    let open = exes.into_iter().map(|e| (names.get(&e).cloned().unwrap_or_else(|| file_stem(&e)), e)).map(|(n, e)| (e, n)).collect();
    let new = listed(open, chosen);
    let changed = new != *list;
    *list = new;
    changed
}

/// `chosen` after a press on `key`: with it, or without it.
pub fn pressed(key: &str, chosen: &[String]) -> Vec<String> {
    let mut out: Vec<String> = chosen.iter().filter(|c| app_key(c) != key).cloned().collect();
    if out.len() == chosen.len() {
        out.push(key.to_string());
    }
    out
}

pub fn height(list: &[HideApp], w: f32) -> f32 {
    TOP + if list.is_empty() { LINE_H } else { grid_h(list.len(), w) } + BOTTOM
}

pub fn draw(p: &mut Painter, ptr: &Pointer, r: RectF, list: &[HideApp], chosen: &[String], hits: &mut Vec<(RectF, String)>) {
    let top = r.y + TOP;
    if list.is_empty() {
        return note(p, r, top, tr("Open an app to choose it here."));
    }
    for (i, a) in list.iter().enumerate() {
        let chip = chip_at(r, top, i);
        let on = chosen.iter().any(|c| app_key(c) == a.key);
        widgets::word_chip(p, ptr, chip, &a.name, on);
        hits.push((chip, a.key.clone()));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn open_and_chosen_apps_are_listed_once_by_name() {
        let open = vec![(r"C:\x\Web.exe".to_string(), "Web Browser".to_string()), (r"C:\x\web.EXE".into(), "Web Browser".into()), (r"C:\a\Editor.exe".into(), "An editor".into())];
        let list = listed(open, &["web.exe".into(), "game.exe".into()]);
        let got: Vec<(&str, &str)> = list.iter().map(|a| (a.key.as_str(), a.name.as_str())).collect();
        assert_eq!(got, [("editor.exe", "An editor"), ("game.exe", "game"), ("web.exe", "Web Browser")]);
    }

    #[test]
    fn a_press_chooses_an_app_and_another_lets_it_go() {
        let one = pressed("web.exe", &["game.exe".into()]);
        assert_eq!(one, ["game.exe", "web.exe"]);
        assert_eq!(pressed("web.exe", &one), ["game.exe"]);
        // Written by hand, in other letters.
        assert!(pressed("web.exe", &["Web.EXE".into()]).is_empty());
    }
}
