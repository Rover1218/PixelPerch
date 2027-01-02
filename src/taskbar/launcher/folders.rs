//! Folders among Start's pins (#447, #544, #548): which apps are together,
//! and what becomes of them when one is dragged, unpinned or gone.
//!
//! The pins stay one plain list in `config.toml`, also those in a folder: they
//! stand one after another where their folder is. So a PixelPerch that knows
//! of no folders shows them all, and one that lost the file with the folders
//! (`FILE`) only has to be told again what belongs together.

use std::io;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::i18n::tr;
use crate::kept;
use crate::ui::field::MAX_TEXT;

pub const FILE: &str = "start-folders.json";
/// With fewer apps in it, a folder is none any more.
const FEWEST: usize = 2;

/// A folder as its file has it.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Kept {
    /// Empty until someone gives it one.
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub apps: Vec<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Folder {
    /// Tells it from the others while Start is there; not kept.
    pub id: u32,
    pub name: String,
    pub apps: Vec<String>,
}

impl Folder {
    pub fn shown_name(&self) -> &str {
        if self.name.is_empty() { tr("Folder") } else { &self.name }
    }
}

/// What stands at one place among the pins.
#[derive(Clone, Debug, PartialEq)]
pub enum Slot {
    App(String),
    Folder(Folder),
}

/// Which of them: an app by its entry, a folder by its number.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Key {
    App(String),
    Folder(u32),
}

impl Slot {
    pub fn key(&self) -> Key {
        match self {
            Slot::App(e) => Key::App(e.clone()),
            Slot::Folder(f) => Key::Folder(f.id),
        }
    }

    pub fn is(&self, k: &Key) -> bool {
        match (self, k) {
            (Slot::App(a), Key::App(b)) => a == b,
            (Slot::Folder(f), Key::Folder(id)) => f.id == *id,
            _ => false,
        }
    }

    fn apps(&self) -> &[String] {
        match self {
            Slot::App(e) => std::slice::from_ref(e),
            Slot::Folder(f) => &f.apps,
        }
    }
}

/// Where an app is: at this place, or so far into the folder there.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Where {
    pub slot: usize,
    pub within: Option<usize>,
}

/// The pins with their folders. A folder stands where the first of its apps
/// does, and has them in the order of the pins. What is in none of the pins
/// any more isn't in its folder either, nor what is `gone` from this PC.
pub fn slots(pins: &[String], kept: &[Kept], gone: &[String]) -> Vec<Slot> {
    let mut out: Vec<Slot> = Vec::with_capacity(pins.len());
    let mut places: Vec<Option<usize>> = vec![None; kept.len()];
    for entry in pins {
        let same = |a: &String| a.eq_ignore_ascii_case(entry);
        let Some(k) = kept.iter().position(|f| f.apps.iter().any(same)) else {
            out.push(Slot::App(entry.clone()));
            continue;
        };
        if gone.iter().any(same) {
            continue;
        }
        match places[k].map(|i| &mut out[i]) {
            Some(Slot::Folder(f)) => {
                if !f.apps.iter().any(same) {
                    f.apps.push(entry.clone());
                }
            }
            _ => {
                places[k] = Some(out.len());
                let name = kept[k].name.chars().take(MAX_TEXT).collect();
                out.push(Slot::Folder(Folder { id: k as u32 + 1, name, apps: vec![entry.clone()] }));
            }
        }
    }
    settled(out)
}

/// A folder with one app left is that app again.
fn settled(slots: Vec<Slot>) -> Vec<Slot> {
    slots
        .into_iter()
        .filter_map(|s| match s {
            Slot::Folder(f) if f.apps.len() < FEWEST => f.apps.into_iter().next().map(Slot::App),
            other => Some(other),
        })
        .collect()
}

/// Every app, also those in folders, in order.
pub fn all(slots: &[Slot]) -> impl Iterator<Item = &String> {
    slots.iter().flat_map(Slot::apps)
}

/// The plain list of pins.
pub fn flat(slots: &[Slot]) -> Vec<String> {
    all(slots).cloned().collect()
}

/// The folders, to be kept.
pub fn to_keep(slots: &[Slot]) -> Vec<Kept> {
    let folder = |s: &Slot| match s {
        Slot::Folder(f) => Some(Kept { name: f.name.clone(), apps: f.apps.clone() }),
        Slot::App(_) => None,
    };
    slots.iter().filter_map(folder).collect()
}

/// What to keep of `slots`: the plain list and the folders. Apps that were
/// left out of them for being `gone` (see `slots`) stay beside those they were
/// with: they may be back, and nobody has unpinned them. `pins` and `kept` are
/// what was kept until now.
pub fn with_gone(slots: &[Slot], pins: &[String], kept: &[Kept], gone: &[String]) -> (Vec<String>, Vec<Kept>) {
    let has = |list: &[String], e: &String| list.iter().any(|a| a.eq_ignore_ascii_case(e));
    let (mut list, mut folders) = (flat(slots), to_keep(slots));
    for old in kept {
        let inside: Vec<&String> = pins.iter().filter(|e| has(&old.apps, e)).collect();
        // With one app left it showed as that, and is a folder with the others.
        let was_shown = inside.iter().filter(|e| !has(gone, e)).count() >= FEWEST;
        for (i, e) in inside.iter().enumerate() {
            if !has(gone, e) || has(&list, e) {
                continue;
            }
            let place = |list: &[String], of: &String| list.iter().position(|a| a.eq_ignore_ascii_case(of));
            let others = || inside[..i].iter().rev().chain(&inside[i + 1..]).copied();
            let folder = others().find_map(|o| Some((o, folders.iter().position(|f| has(&f.apps, o))?)));
            let beside = folder.map(|(o, _)| o).or_else(|| others().find(|o| has(&list, o)));
            match (folder, beside) {
                (Some((_, f)), _) => folders[f].apps.push((*e).clone()),
                (None, Some(o)) if !was_shown => folders.push(Kept { name: old.name.clone(), apps: vec![o.clone(), (*e).clone()] }),
                _ => {}
            }
            let at = match beside.and_then(|o| Some((o, place(&list, o)?))) {
                // In the order they had.
                Some((o, at)) if inside[..i].contains(&o) => at + 1,
                Some((_, at)) => at,
                None => place(pins, e).unwrap_or(list.len()).min(list.len()),
            };
            list.insert(at, (*e).clone());
        }
    }
    // In the order of the list: the same folder as before is no change.
    for f in &mut folders {
        f.apps.sort_by_key(|a| list.iter().position(|e| e == a));
    }
    (list, folders)
}

pub fn find(slots: &[Slot], is: impl Fn(&str) -> bool) -> Option<Where> {
    slots.iter().enumerate().find_map(|(slot, s)| {
        let i = s.apps().iter().position(|e| is(e))?;
        Some(Where { slot, within: matches!(s, Slot::Folder(_)).then_some(i) })
    })
}

pub fn folder(slots: &[Slot], id: u32) -> Option<&Folder> {
    slots.iter().find_map(|s| match s {
        Slot::Folder(f) if f.id == id => Some(f),
        _ => None,
    })
}

/// `slots` with `change` made to folder `id`.
fn with_folder(slots: &[Slot], id: u32, change: impl Fn(&Folder) -> Folder) -> Vec<Slot> {
    let changed = |s: &Slot| match s {
        Slot::Folder(f) if f.id == id => Slot::Folder(change(f)),
        other => other.clone(),
    };
    settled(slots.iter().map(changed).collect())
}

/// `list` with what is at `from` moved to `to`.
pub fn moved<T: Clone>(list: &[T], from: usize, to: usize) -> Vec<T> {
    let mut out = list.to_vec();
    if from < out.len() {
        let e = out.remove(from);
        out.insert(to.min(out.len()), e);
    }
    out
}

/// App `from` of folder `id` moved to place `to` in it.
pub fn moved_within(slots: &[Slot], id: u32, from: usize, to: usize) -> Vec<Slot> {
    with_folder(slots, id, |f| Folder { apps: moved(&f.apps, from, to), ..f.clone() })
}

/// What is at `at` comes first: of all, or in its folder.
pub fn to_front(slots: &[Slot], at: Where) -> Vec<Slot> {
    match (slots.get(at.slot), at.within) {
        (Some(Slot::Folder(f)), Some(i)) => moved_within(slots, f.id, i, 0),
        _ => moved(slots, at.slot, 0),
    }
}

/// The pins without this app, wherever it is.
pub fn without(slots: &[Slot], entry: &str) -> Vec<Slot> {
    let left = |s: &Slot| match s {
        Slot::App(e) => (e != entry).then(|| s.clone()),
        Slot::Folder(f) => Some(Slot::Folder(Folder { apps: f.apps.iter().filter(|e| *e != entry).cloned().collect(), ..f.clone() })),
    };
    settled(slots.iter().filter_map(left).collect())
}

/// The app at `entry` put onto `onto`: at the end of that folder, or into a
/// new one with that app, which stands where that was.
pub fn joined(slots: &[Slot], entry: &str, onto: &Key) -> Vec<Slot> {
    let id = 1 + slots.iter().filter_map(|s| if let Slot::Folder(f) = s { Some(f.id) } else { None }).max().unwrap_or(0);
    let mut out = without(slots, entry);
    let Some(i) = out.iter().position(|s| s.is(onto)) else { return slots.to_vec() };
    out[i] = Slot::Folder(match &out[i] {
        Slot::App(first) => Folder { id, name: String::new(), apps: vec![first.clone(), entry.to_string()] },
        Slot::Folder(f) => Folder { apps: f.apps.iter().cloned().chain([entry.to_string()]).collect(), ..f.clone() },
    });
    out
}

/// The app taken out of its folder, to place `to` among the pins.
pub fn taken_out(slots: &[Slot], entry: &str, to: usize) -> Vec<Slot> {
    let mut out = without(slots, entry);
    out.insert(to.min(out.len()), Slot::App(entry.to_string()));
    out
}

/// Folder `id` taken apart: its apps stand where it was.
pub fn apart(slots: &[Slot], id: u32) -> Vec<Slot> {
    slots
        .iter()
        .flat_map(|s| match s {
            Slot::Folder(f) if f.id == id => f.apps.iter().cloned().map(Slot::App).collect(),
            other => vec![other.clone()],
        })
        .collect()
}

pub fn renamed(slots: &[Slot], id: u32, name: &str) -> Vec<Slot> {
    with_folder(slots, id, |f| Folder { name: name.to_string(), ..f.clone() })
}

/// The name to keep of what was typed: none for the usual one, which is in
/// whatever language is shown.
pub fn name_of(typed: &str) -> String {
    let t = typed.trim();
    if t == tr("Folder") { String::new() } else { t.to_string() }
}

/// Which of these apps were uninstalled. One on a drive or a network folder
/// that isn't there just now will be back.
pub fn gone(apps: Vec<String>, opens: impl Fn(&str) -> bool, is_there: impl Fn(&Path) -> bool) -> Vec<String> {
    let away = |e: &str| {
        let p = Path::new(e);
        p.is_absolute() && !p.ancestors().last().is_some_and(&is_there)
    };
    apps.into_iter().filter(|e| !opens(e) && !away(e)).collect()
}

pub fn load(dir: &Path) -> Vec<Kept> {
    kept::load(&dir.join(FILE))
}

pub fn save(dir: &Path, all: &[Kept]) -> io::Result<()> {
    kept::save(&dir.join(FILE), &all)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    fn kept(name: &str, apps: &[&str]) -> Kept {
        Kept { name: name.into(), apps: names(apps) }
    }

    /// "a b (c d) e": folders in brackets.
    fn shown(slots: &[Slot]) -> String {
        let one = |s: &Slot| match s {
            Slot::App(e) => e.clone(),
            Slot::Folder(f) => format!("({})", f.apps.join(" ")),
        };
        slots.iter().map(one).collect::<Vec<_>>().join(" ")
    }

    fn sample() -> Vec<Slot> {
        slots(&names(&["a", "b", "c", "d", "e", "f"]), &[kept("Games", &["b", "c", "d"]), kept("", &["e", "f"])], &[])
    }

    #[test]
    fn a_folder_stands_where_its_first_app_is() {
        assert_eq!(shown(&sample()), "a (b c d) (e f)");
        // Moved about by a PixelPerch that knows no folders: still together,
        // in the order of the pins.
        let moved = slots(&names(&["d", "a", "c", "b"]), &[kept("", &["b", "c", "d"])], &[]);
        assert_eq!(shown(&moved), "(d c b) a");
        assert_eq!(shown(&slots(&names(&["a", "b"]), &[], &[])), "a b");
        assert!(slots(&[], &[kept("x", &["a", "b"])], &[]).is_empty());
    }

    #[test]
    fn the_plain_list_has_every_app_and_gives_the_same_folders_again() {
        let s = sample();
        assert_eq!(flat(&s), names(&["a", "b", "c", "d", "e", "f"]));
        assert_eq!(to_keep(&s), [kept("Games", &["b", "c", "d"]), kept("", &["e", "f"])]);
        assert_eq!(slots(&flat(&s), &to_keep(&s), &[]), s);
    }

    #[test]
    fn an_app_that_was_unpinned_elsewhere_or_is_gone_leaves_its_folder() {
        let k = [kept("Games", &["b", "c", "d"])];
        assert_eq!(shown(&slots(&names(&["a", "b", "d"]), &k, &[])), "a (b d)");
        assert_eq!(shown(&slots(&names(&["a", "d"]), &k, &[])), "a d", "one left: that app again");
        assert_eq!(shown(&slots(&names(&["a"]), &k, &[])), "a", "none left: nothing");
        let all = names(&["a", "b", "c", "d"]);
        assert_eq!(shown(&slots(&all, &k, &names(&["C"]))), "a (b d)");
        assert_eq!(shown(&slots(&all, &k, &names(&["b", "c", "d"]))), "a");
        assert_eq!(shown(&slots(&all, &k, &names(&["a"]))), "a (b c d)", "outside a folder a pin stays, as ever");
    }

    #[test]
    fn what_is_gone_is_only_out_of_sight_until_someone_unpins_it() {
        let (pins, k) = (names(&["a", "b", "c", "d", "e"]), [kept("Games", &["b", "c", "d"])]);
        // Kept after `change`, and what shows once all is back.
        let after = |gone: &[&str], change: &dyn Fn(&[Slot]) -> Vec<Slot>| {
            let gone = names(gone);
            let now = change(&slots(&pins, &k, &gone));
            let (list, folders) = with_gone(&now, &pins, &k, &gone);
            assert!(pins.iter().filter(|e| *e != "a").all(|e| list.contains(e)), "{list:?}");
            assert_eq!(list.len(), list.iter().collect::<std::collections::HashSet<_>>().len(), "none is there twice");
            (shown(&slots(&list, &folders, &gone)), shown(&slots(&list, &folders, &[])), folders.first().map(|f| f.name.clone()))
        };
        let same = |s: &[Slot]| s.to_vec();
        let games = || Some("Games".to_string());
        for gone in [&["b"][..], &["c"], &["d"], &["b", "d"], &["b", "c", "d"]] {
            let (_, back, name) = after(gone, &same);
            assert_eq!((back.as_str(), name), ("a (b c d) e", games()), "{gone:?}");
        }
        assert_eq!(after(&["c"], &same).0, "a (b d) e");
        assert_eq!(after(&["b", "c"], &same).0, "a d e");
        // Changes to the others leave it with them.
        assert_eq!(after(&["c"], &|s| without(s, "a")).1, "(b c d) e");
        assert_eq!(after(&["c"], &|s| moved(s, 1, 2)).1, "a e (b c d)");
        assert_eq!(after(&["c"], &|s| joined(s, "a", &Key::Folder(1))).1, "(b c d a) e");
        assert_eq!(after(&["c", "d"], &|s| joined(s, "e", &Key::App("b".into()))).1, "a (b c d e)");
        // Without a folder to be in, it is a pin as any other.
        let (now, back, name) = after(&["c"], &|s| apart(s, 1));
        assert_eq!((now.as_str(), back.as_str(), name), ("a b c d e", "a b c d e", None));
        // Pinned again meanwhile, it is where it was put.
        let (_, back, _) = after(&["c"], &|s| [s, &[Slot::App("c".into())]].concat());
        assert_eq!(back, "a (b d) e c");
    }

    #[test]
    fn nothing_is_shown_twice() {
        // In two folders, or written twice by hand.
        let k = [kept("x", &["a", "b"]), kept("y", &["b", "c", "d"])];
        assert_eq!(shown(&slots(&names(&["a", "b", "c", "d"]), &k, &[])), "(a b) (c d)");
        assert_eq!(shown(&slots(&names(&["a", "b", "A"]), &k, &[])), "(a b)");
        assert_eq!(shown(&slots(&names(&["A", "B"]), &k, &[])), "(A B)", "Windows doesn't tell them apart either");
    }

    #[test]
    fn one_app_on_another_makes_a_folder_where_that_was() {
        let s = slots(&names(&["a", "b", "c", "d"]), &[], &[]);
        let on = |what: &str, onto: &str| joined(&s, what, &Key::App(onto.into()));
        assert_eq!(shown(&on("a", "c")), "b (c a) d");
        assert_eq!(shown(&on("d", "b")), "a (b d) c");
        let made = on("a", "b");
        assert!(matches!(&made[0], Slot::Folder(f) if f.name.is_empty() && f.id == 1));
        assert_eq!(on("a", "a"), s, "on itself: nothing");
        assert_eq!(on("a", "x"), s, "on what isn't there: nothing, and it isn't lost");
    }

    #[test]
    fn an_app_on_a_folder_goes_to_its_end() {
        let s = sample();
        let more = joined(&s, "a", &Key::Folder(1));
        assert_eq!(shown(&more), "(b c d a) (e f)");
        assert_eq!(folder(&more, 1).unwrap().name, "Games");
        // A new folder's number is none that is used.
        let s = slots(&names(&["x", "y", "b", "c", "d"]), &[kept("", &["b", "c"])], &[]);
        let two = joined(&s, "x", &Key::App("y".into()));
        assert_eq!(two.iter().map(Slot::key).collect::<Vec<_>>(), [Key::Folder(2), Key::Folder(1), Key::App("d".into())]);
    }

    #[test]
    fn taken_out_an_app_is_a_pin_again_and_the_last_one_too() {
        let s = sample();
        assert_eq!(shown(&taken_out(&s, "c", 0)), "c a (b d) (e f)");
        assert_eq!(shown(&taken_out(&s, "e", 2)), "a (b c d) e f");
        assert_eq!(shown(&taken_out(&s, "e", 99)), "a (b c d) f e");
        assert_eq!(flat(&taken_out(&s, "c", 1)).len(), 6, "none is lost");
    }

    #[test]
    fn taken_apart_its_apps_stand_where_it_was() {
        assert_eq!(shown(&apart(&sample(), 1)), "a b c d (e f)");
        assert_eq!(shown(&apart(&sample(), 9)), "a (b c d) (e f)");
    }

    #[test]
    fn apps_change_places_in_their_folder() {
        assert_eq!(shown(&moved_within(&sample(), 1, 0, 2)), "a (c d b) (e f)");
        assert_eq!(shown(&to_front(&sample(), Where { slot: 1, within: Some(2) })), "a (d b c) (e f)");
        assert_eq!(shown(&to_front(&sample(), Where { slot: 2, within: None })), "(e f) a (b c d)");
    }

    #[test]
    fn an_app_is_found_in_its_folder_and_unpinned_from_it() {
        let s = sample();
        assert_eq!(find(&s, |e| e == "a"), Some(Where { slot: 0, within: None }));
        assert_eq!(find(&s, |e| e == "d"), Some(Where { slot: 1, within: Some(2) }));
        assert_eq!(find(&s, |e| e == "x"), None);
        assert_eq!(shown(&without(&s, "d")), "a (b c) (e f)");
        assert_eq!(shown(&without(&s, "f")), "a (b c d) e");
        assert_eq!(shown(&without(&s, "a")), "(b c d) (e f)");
    }

    #[test]
    fn a_folder_without_a_name_has_the_usual_one() {
        let s = renamed(&sample(), 2, &name_of("  Work "));
        assert_eq!(folder(&s, 2).unwrap().shown_name(), "Work");
        let s = renamed(&s, 2, &name_of(" "));
        assert_eq!(folder(&s, 2).unwrap().shown_name(), "Folder");
        assert_eq!(name_of("Folder"), "", "left as it was: it follows the language");
        let long = slots(&names(&["a", "b"]), &[kept(&"x".repeat(999), &["a", "b"])], &[]);
        assert_eq!(folder(&long, 1).unwrap().name.len(), MAX_TEXT);
    }

    #[test]
    fn only_what_was_uninstalled_is_gone() {
        let apps = names(&["shell:AppsFolder\\Maker.App!App", "shell:AppsFolder\\Old", "C:\\Old\\old.exe", "C:\\New\\new.exe", "X:\\Games\\game.exe"]);
        let opens = |e: &str| e.contains("Maker") || e.contains("new");
        let found = gone(apps, opens, |root| root == Path::new("C:\\"));
        assert_eq!(found, ["shell:AppsFolder\\Old", "C:\\Old\\old.exe"], "drive X: isn't plugged in");
    }

    #[test]
    fn folders_are_kept_in_a_file_of_their_own() {
        let dir = std::env::temp_dir().join(format!("pixelperch-folders-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        assert!(load(&dir).is_empty(), "none yet");
        let all = [kept("משחקים", &["a", "C:\\b.lnk"]), kept("", &["c", "d"])];
        save(&dir, &all).unwrap();
        assert_eq!(load(&dir), all);
        // What a later version adds is no reason to lose them.
        std::fs::write(dir.join(FILE), r#"[{"apps":["a","b"],"colour":3},{"name":"x"}]"#).unwrap();
        assert_eq!(load(&dir), [kept("", &["a", "b"]), kept("x", &[])]);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
