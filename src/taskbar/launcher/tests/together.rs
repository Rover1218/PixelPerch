//! Folders among the pins: made, opened, named and taken apart.

use super::*;
use crate::taskbar::launcher::folders::Folder;

fn app(k: usize) -> Key {
    Key::App(PROGRAMS[k].1.into())
}

/// Start with its first pins in a folder: so many, and the rest after it.
fn with_folder(n: usize, name: &str) -> Launcher {
    let mut l = sample(What::Start);
    l.folders = vec![Kept { name: name.into(), apps: l.saved[..n].to_vec() }];
    l.pins = folders::slots(&l.saved, &l.folders, &[]);
    l
}

fn the_folder(l: &Launcher, slot: usize) -> Folder {
    match &l.pins[slot] {
        Slot::Folder(f) => f.clone(),
        Slot::App(e) => panic!("{e} is there"),
    }
}

fn middle(l: &Launcher, part: Part, a: Action) -> (f32, f32) {
    let r = l.rect_of(&(part, a)).unwrap();
    (r.x + r.w / 2.0, r.y + r.h / 2.0)
}

/// Long enough at one point.
fn rest(l: &mut Launcher) {
    l.drag.as_mut().unwrap().rests.1 = Instant::now() - RESTS_AFTER;
    l.follow_drag();
}

struct Mouse {
    dev: RenderDevice,
    none: HWND,
}

impl Mouse {
    fn new() -> Mouse {
        Mouse { dev: RenderDevice::new().unwrap(), none: HWND::default() }
    }

    fn send(&self, l: &mut Launcher, msg: u32, at: (f32, f32)) -> Reply {
        l.on_message(&self.dev, self.none, msg, WPARAM(0), LPARAM(0), |_| at)
    }

    fn click(&self, l: &mut Launcher, at: (f32, f32)) -> Option<Todo> {
        let down = self.send(l, WM_LBUTTONDOWN, at).todo;
        down.or(self.send(l, WM_LBUTTONUP, at).todo)
    }

    fn key(&self, l: &mut Launcher, k: VIRTUAL_KEY) -> Option<Todo> {
        l.on_message(&self.dev, self.none, WM_KEYDOWN, WPARAM(usize::from(k.0)), LPARAM(0), |_| (0.0, 0.0)).todo
    }

    fn write(&self, l: &mut Launcher, text: &str) {
        for c in text.chars() {
            l.on_char(c, &self.dev, self.none);
        }
    }
}

#[test]
fn an_app_that_rests_on_another_goes_into_a_folder_with_it() {
    let _queue = crate::ui_thread().unwrap();
    let m = Mouse::new();
    let mut l = sample(What::Start);
    shot("start-together", &mut l);
    let (first, third) = (middle(&l, Part::Main, action_of(&app(0))), middle(&l, Part::Main, action_of(&app(2))));
    // Without a rest it takes that place, as ever.
    m.send(&mut l, WM_LBUTTONDOWN, first);
    m.send(&mut l, WM_MOUSEMOVE, third);
    assert!(l.pins[2].is(&app(2)), "nothing steps aside under the pointer");
    let Some(Todo::SavePins(list, None)) = m.send(&mut l, WM_LBUTTONUP, third).todo else { panic!() };
    assert_eq!(list[..3], [PROGRAMS[1].1, PROGRAMS[2].1, PROGRAMS[0].1]);
    // With one they are together, where the other was.
    let mut l = sample(What::Start);
    shot("start-together", &mut l);
    m.send(&mut l, WM_LBUTTONDOWN, first);
    m.send(&mut l, WM_MOUSEMOVE, third);
    rest(&mut l);
    assert_eq!(l.drag.as_ref().unwrap().onto, Some(app(2)));
    m.send(&mut l, WM_MOUSEMOVE, (third.0 + 8.0, third.1));
    assert!(l.drag.as_ref().unwrap().onto.is_some(), "a shaky hand changes nothing");
    let Some(Todo::SavePins(list, Some(kept))) = m.send(&mut l, WM_LBUTTONUP, third).todo else { panic!() };
    assert_eq!(list[..3], [PROGRAMS[1].1, PROGRAMS[2].1, PROGRAMS[0].1]);
    assert_eq!(kept, [Kept { name: String::new(), apps: names(&[PROGRAMS[2].1, PROGRAMS[0].1]) }]);
    assert_eq!(the_folder(&l, 1).shown_name(), "Folder");
    assert_eq!(l.pins.len(), PROGRAMS.len() - 1);
    // Another goes into it, and the folder itself into nothing.
    shot("start-together", &mut l);
    let (folder, fourth) = (Key::Folder(the_folder(&l, 1).id), middle(&l, Part::Main, action_of(&app(3))));
    let at = middle(&l, Part::Main, action_of(&folder));
    m.send(&mut l, WM_LBUTTONDOWN, fourth);
    m.send(&mut l, WM_MOUSEMOVE, at);
    rest(&mut l);
    m.send(&mut l, WM_LBUTTONUP, at);
    assert_eq!(the_folder(&l, 1).apps.len(), 3);
    shot("start-together", &mut l);
    m.send(&mut l, WM_LBUTTONDOWN, at);
    m.send(&mut l, WM_MOUSEMOVE, first);
    rest(&mut l);
    assert!(l.drag.as_ref().unwrap().onto.is_none() && l.pins[0].is(&folder), "it only changes places");
}

#[test]
fn leaving_the_middle_of_a_pin_makes_no_folder() {
    let mut l = sample(What::Start);
    shot("start-together", &mut l);
    let (first, second) = (middle(&l, Part::Main, action_of(&app(0))), middle(&l, Part::Main, action_of(&app(1))));
    l.drag = Some(Drag::new(app(0), l.pins.clone(), first));
    l.on_move(second);
    rest(&mut l);
    assert!(l.drag.as_ref().unwrap().onto.is_some());
    l.on_move((second.0 + 40.0, second.1));
    assert!(l.drag.as_ref().unwrap().onto.is_none() && l.pins[1].is(&app(0)), "past it, it has its place");
    // Held still before it, that place is meant too.
    let mut l = sample(What::Start);
    shot("start-together", &mut l);
    l.drag = Some(Drag::new(app(0), l.pins.clone(), first));
    l.on_move((second.0 - 40.0, second.1));
    assert!(l.pins[0].is(&app(0)));
    rest(&mut l);
    assert!(l.pins[1].is(&app(0)) && l.drag.as_ref().unwrap().onto.is_none());
}

#[test]
fn a_folder_opens_over_the_pins_and_closes_beside_it() {
    let _queue = crate::ui_thread().unwrap();
    let m = Mouse::new();
    let mut l = with_folder(7, "Tools");
    shot("start-folder", &mut l);
    assert!(l.place_of(FOLDER).is_none());
    let id = the_folder(&l, 0).id;
    let tile = middle(&l, Part::Main, action_of(&Key::Folder(id)));
    assert_eq!(m.click(&mut l, tile), None);
    shot("start-folder", &mut l);
    let r = l.place_of(FOLDER).unwrap();
    assert!((0..7).all(|k| on_top(&l, FOLDER, &StartAction::Pin(PROGRAMS[k].1.into())).is_some()));
    assert_eq!(l.under(r.x + r.w - 4.0, r.y + 4.0).map(|u| u.1), Some(Action::Start(StartAction::Nothing)), "its glass is no way out");
    // Beside it a click only closes it.
    assert_eq!(m.click(&mut l, (r.x + r.w / 2.0, r.y - 30.0)), None);
    assert!(l.open.is_none() && l.pins.len() == PROGRAMS.len() - 6);
    shot("start-folder", &mut l);
    // And so does Esc, a step at a time.
    l.open_folder(id);
    shot("start-folder", &mut l);
    let inside = middle(&l, FOLDER, action_of(&app(1)));
    m.send(&mut l, WM_RBUTTONUP, inside);
    assert!(matches!(&l.card, Some(Card::App { cmds, .. }) if cmds.contains(&AppCmd::Unpin) && cmds.contains(&AppCmd::ToFront)));
    assert_eq!(l.in_front(), Some(Part::Menu));
    assert_eq!(l.back().todo, None);
    assert!(l.card.is_none() && l.open.is_some());
    assert_eq!(l.back().todo, None);
    assert!(l.open.is_none());
    assert_eq!(l.back().todo, Some(Todo::Close));
}

#[test]
fn in_an_open_folder_apps_change_places_and_come_out_of_it() {
    let _queue = crate::ui_thread().unwrap();
    let m = Mouse::new();
    let mut l = with_folder(3, "Tools");
    l.open_folder(1);
    shot("start-inside", &mut l);
    let at = |l: &Launcher, k: usize| middle(l, FOLDER, action_of(&app(k)));
    let (a, c) = (at(&l, 0), at(&l, 2));
    m.send(&mut l, WM_LBUTTONDOWN, a);
    m.send(&mut l, WM_MOUSEMOVE, c);
    let Some(Todo::SavePins(list, Some(kept))) = m.send(&mut l, WM_LBUTTONUP, c).todo else { panic!() };
    assert_eq!(list[..3], [PROGRAMS[1].1, PROGRAMS[2].1, PROGRAMS[0].1]);
    assert_eq!((kept[0].name.as_str(), &kept[0].apps[..]), ("Tools", &list[..3]));
    assert!(l.open.is_some());
    shot("start-inside", &mut l);
    // Out of it, over the last place of the first row of the pins.
    let (first, grid) = (at(&l, 1), l.grid());
    let last = (grid.x + grid.w - 40.0, grid.y + 30.0);
    assert!(!l.place_of(FOLDER).unwrap().inset(-TAKEN_OUT).contains(last.0, last.1));
    m.send(&mut l, WM_LBUTTONDOWN, first);
    m.send(&mut l, WM_MOUSEMOVE, last);
    assert!(l.open.is_none() && l.pins[COLS - 1].is(&app(1)), "the folder is closed, and it is held over the pins");
    shot("start-inside", &mut l);
    let Some(Todo::SavePins(list, Some(kept))) = m.send(&mut l, WM_LBUTTONUP, last).todo else { panic!() };
    assert_eq!((list.len(), kept[0].apps.len()), (PROGRAMS.len(), 2));
    // The next one out leaves one: that is an app again.
    l.open_folder(the_folder(&l, 0).id);
    shot("start-inside", &mut l);
    let first = at(&l, 2);
    m.send(&mut l, WM_LBUTTONDOWN, first);
    m.send(&mut l, WM_MOUSEMOVE, last);
    let Some(Todo::SavePins(list, Some(kept))) = m.send(&mut l, WM_LBUTTONUP, last).todo else { panic!() };
    assert!(kept.is_empty() && list.len() == PROGRAMS.len() && l.pins.iter().all(|s| matches!(s, Slot::App(_))));
}

#[test]
fn a_folder_s_name_is_typed_where_it_stands() {
    let _queue = crate::ui_thread().unwrap();
    let m = Mouse::new();
    let mut l = with_folder(3, "");
    l.open_folder(1);
    shot("start-name", &mut l);
    let name = |l: &Launcher| the_folder(l, 0).shown_name().to_string();
    let on_it = middle(&l, FOLDER, Action::Start(StartAction::FolderName));
    m.click(&mut l, on_it);
    assert!(l.is_naming() && l.typed_in() == FOLDER);
    // All of it is chosen: typing replaces it, and doesn't search.
    m.write(&mut l, "Gamez");
    m.write(&mut l, "\u{8}s");
    shot("start-name", &mut l);
    assert!(!l.typed && l.search.found().iter().all(|f| !f.name.contains("Game")));
    let Some(Todo::SavePins(list, Some(kept))) = m.key(&mut l, VK_RETURN) else { panic!() };
    assert_eq!((list, kept[0].name.as_str(), name(&l).as_str()), (l.saved.clone(), "Games", "Games"));
    assert!(!l.on_char('\r', &m.dev, m.none), "the same press opens nothing");
    assert!(!l.is_naming() && l.open.is_some() && l.typed_in() == Part::Field);
    // Esc leaves it as it was, and the folder open.
    l.start_naming(m.none);
    m.write(&mut l, "x");
    assert_eq!(m.key(&mut l, VK_ESCAPE), None);
    assert!(l.open.is_some() && name(&l) == "Games");
    // A click elsewhere keeps it.
    l.start_naming(m.none);
    m.write(&mut l, "  Work ");
    shot("start-name", &mut l);
    let r = l.place_of(FOLDER).unwrap();
    assert!(matches!(m.click(&mut l, (r.x + r.w - 4.0, r.y + 4.0)), Some(Todo::SavePins(_, Some(k))) if k[0].name == "Work"));
    assert!(l.open.is_some());
    // So does whatever closes Start; nothing new is nothing to keep.
    l.start_naming(m.none);
    m.write(&mut l, "");
    assert_eq!(l.keep_name(), None);
    l.start_naming(m.none);
    m.write(&mut l, "\u{8}");
    assert!(l.keep_name().is_some());
    assert_eq!(name(&l), "Folder", "none: the usual one");
}

#[test]
fn a_folder_s_menu_names_it_and_takes_it_apart() {
    let _queue = crate::ui_thread().unwrap();
    let m = Mouse::new();
    assert_eq!(folder_commands(0), [AppCmd::Open, AppCmd::Rename, AppCmd::Ungroup]);
    assert_eq!(folder_commands(2), [AppCmd::Open, AppCmd::Rename, AppCmd::ToFront, AppCmd::Ungroup]);
    let mut l = with_folder(4, "Tools");
    shot("start-folder-menu", &mut l);
    let tile = middle(&l, Part::Main, action_of(&Key::Folder(1)));
    let pick = |l: &mut Launcher, c: AppCmd| {
        m.send(l, WM_RBUTTONUP, tile);
        shot("start-folder-menu", l);
        assert!(has(l, Part::Menu, StartAction::Cmd(c)));
        let at = middle(l, Part::Menu, Action::Start(StartAction::Cmd(c)));
        m.click(l, at)
    };
    assert_eq!(pick(&mut l, AppCmd::Rename), None);
    assert!(l.is_naming() && l.card.is_none());
    l.end_naming();
    l.close_folder();
    shot("start-folder-menu", &mut l);
    let Some(Todo::SavePins(list, Some(kept))) = pick(&mut l, AppCmd::Ungroup) else { panic!() };
    assert!(kept.is_empty() && list == l.saved && l.pins == pins_of(&PROGRAMS.map(|p| p.1)));
}

#[test]
fn unpinned_in_its_folder_an_app_is_gone_from_both() {
    let mut l = with_folder(3, "Tools");
    l.open_folder(1);
    let unpin = |l: &mut Launcher, k: usize| {
        l.card = Some(Card::App { entry: PROGRAMS[k].1.into(), name: "x".into(), cmds: vec![AppCmd::Unpin], at: (100.0, 100.0) });
        l.command(AppCmd::Unpin).todo
    };
    assert!(matches!(unpin(&mut l, 0), Some(Todo::SavePins(list, Some(k))) if list.len() == PROGRAMS.len() - 1 && k[0].apps.len() == 2));
    assert!(l.open.is_some());
    assert!(matches!(unpin(&mut l, 1), Some(Todo::SavePins(_, Some(k))) if k.is_empty()));
    assert!(l.open.is_none() && l.pins[0].is(&app(2)), "with one left there is nothing to have open");
    // One that is in a folder is pinned: it isn't offered as new, or twice.
    let mut l = with_folder(3, "");
    l.new = vec![PROGRAMS[1].1.to_string()];
    l.saved[1] = format!("shell:AppsFolder\\{}", PROGRAMS[1].1);
    l.folders[0].apps = l.saved[..3].to_vec();
    l.pins = folders::slots(&l.saved, &l.folders, &[]);
    assert!(l.new_entries().is_empty());
}

#[test]
fn an_uninstalled_app_leaves_its_folder_once_start_knows() {
    let mut l = with_folder(3, "Tools");
    let gone = |k: &[usize]| k.iter().map(|k| PROGRAMS[*k].1.to_string()).collect::<Vec<_>>();
    assert!(!l.take_gone(Vec::new()), "nothing new");
    assert!(l.take_gone(gone(&[1])));
    assert_eq!(the_folder(&l, 0).apps.len(), 2);
    assert!(l.take_gone(gone(&[0, 1])) && l.pins[0].is(&app(2)));
    // Installed again, it is back where it was.
    assert!(l.take_gone(Vec::new()) && the_folder(&l, 0).apps.len() == 3);
    // Whatever is changed meanwhile, it isn't unpinned.
    assert!(l.take_gone(gone(&[1])));
    l.pins = moved(&l.pins, 0, 3);
    let Todo::SavePins(list, None) = l.save_pins() else { panic!("the folder is the same") };
    assert!(list.len() == PROGRAMS.len() && list.contains(&PROGRAMS[1].1.to_string()));
    assert!(l.take_gone(Vec::new()) && the_folder(&l, 3).apps.len() == 3);
    // While someone is at it nothing goes away: it is heard, for the next time.
    let id = the_folder(&l, 3).id;
    l.open_folder(id);
    assert!(!l.take_gone(gone(&[1])) && the_folder(&l, 3).apps.len() == 3);
    assert_eq!(l.gone_since, Some(gone(&[1])));
}

#[test]
fn esc_puts_an_app_back_that_is_dragged_in_its_folder() {
    let _queue = crate::ui_thread().unwrap();
    let m = Mouse::new();
    let mut l = with_folder(3, "Tools");
    l.open_folder(1);
    shot("start-inside", &mut l);
    let before = l.pins.clone();
    let (a, c) = (middle(&l, FOLDER, action_of(&app(0))), middle(&l, FOLDER, action_of(&app(2))));
    m.send(&mut l, WM_LBUTTONDOWN, a);
    m.send(&mut l, WM_MOUSEMOVE, c);
    assert_ne!(l.pins, before);
    assert_eq!(m.key(&mut l, VK_ESCAPE), None);
    assert!(l.drag.is_none() && l.open.is_none() && l.pins == before);
    assert_eq!(m.send(&mut l, WM_LBUTTONUP, c).todo, None);
}

#[test]
fn folders_are_gone_through_with_the_keys() {
    let _queue = crate::ui_thread().unwrap();
    let m = Mouse::new();
    let mut l = with_folder(6, "Tools");
    shot("start-folder-keys", &mut l);
    l.focus = Some((Part::Main, action_of(&Key::Folder(1))));
    m.key(&mut l, VK_RETURN);
    assert_eq!(l.focus, Some((FOLDER, action_of(&app(0)))), "Enter opens it, at its first app");
    shot("start-folder-keys", &mut l);
    m.key(&mut l, VK_RIGHT);
    m.key(&mut l, VK_DOWN);
    assert_eq!(l.focus, Some((FOLDER, action_of(&app(5)))), "four beside one another");
    m.key(&mut l, VK_UP);
    m.key(&mut l, VK_UP);
    assert_eq!(l.focus, Some((FOLDER, Action::Start(StartAction::FolderName))));
    assert!(l.reachable().iter().all(|(_, u)| u.0 == FOLDER), "nothing behind it");
    m.key(&mut l, VK_RETURN);
    assert!(l.is_naming());
    m.key(&mut l, VK_ESCAPE);
    m.key(&mut l, VK_ESCAPE);
    assert!(l.open.is_none());
    assert_eq!(l.focus, Some((Part::Main, action_of(&Key::Folder(1)))), "back on its tile");
}

#[test]
fn a_large_folder_scrolls_and_the_pins_stay() {
    let mut l = with_folder(14, "All");
    l.open_folder(1);
    shot("start-folder-large", &mut l);
    let info = l.info.unwrap();
    assert_eq!(info.view, layout::folder_grid(l.place_of(FOLDER).unwrap()));
    assert!(info.max() > 0.0 && l.scroll_by(layout::TILE_H));
    assert!((l.open.as_ref().unwrap().scroll - layout::TILE_H).abs() < 1.0 && l.scroll == 0.0);
    shot("start-folder-large", &mut l);
    assert!(l.rect_of(&(FOLDER, action_of(&app(0)))).is_none_or(|r| r.h < 1.0) && l.rect_of(&(FOLDER, action_of(&app(13)))).is_some());
}

#[test]
fn typing_searches_from_an_open_folder_too() {
    let _queue = crate::ui_thread().unwrap();
    let m = Mouse::new();
    let mut l = with_folder(3, "Tools");
    l.open_folder(1);
    m.write(&mut l, "c");
    assert!(l.open.is_none() && l.typed);
}

/// To look at. NP_LANG: in another language; NP_THEME: in another theme.
#[test]
#[ignore = "pictures to look at"]
fn picture_start_folders() {
    if let Ok(code) = std::env::var("NP_LANG") {
        crate::i18n::apply(&code);
    }
    let mut l = sample(What::Start);
    let take = |from: usize, n: usize, name: &str| Kept { name: name.into(), apps: l.saved[from..from + n].to_vec() };
    l.folders = vec![take(0, 2, ""), take(3, 3, "Tools"), take(7, 4, "A name that is far too long")];
    l.pins = folders::slots(&l.saved, &l.folders, &[]);
    l.new = vec!["spotify".into(), "gimp".into()];
    shot("folders-tiles", &mut l);
    // One app rests on another.
    let (from, to) = (middle(&l, Part::Main, action_of(&app(2))), middle(&l, Part::Main, action_of(&app(6))));
    l.drag = Some(Drag::new(app(2), l.pins.clone(), from));
    l.on_move((to.0 + 6.0, to.1 + 4.0));
    rest(&mut l);
    l.grown = vec![((Part::Main, action_of(&app(6))), 1.0)];
    shot("folders-onto", &mut l);
    l.drag = None;
    l.pins = folders::slots(&l.saved, &l.folders, &[]);
    l.open_folder(3);
    shot("folders-open-4", &mut l);
    l.start_naming(HWND::default());
    shot("folders-name", &mut l);
    let mut l = with_folder(7, "Tools");
    l.open_folder(1);
    l.hover = Some((FOLDER, action_of(&app(2))));
    l.grown = vec![(l.hover.clone().unwrap(), 1.0)];
    shot("folders-open-7", &mut l);
    l.open_card(Card::App { entry: PROGRAMS[2].1.into(), name: "Calculator".into(), cmds: commands(Some(2), true, true, false), at: (260.0, 300.0) });
    shot("folders-app-menu", &mut l);
    let mut l = with_folder(14, "Everything");
    l.open_folder(1);
    shot("folders-open-14", &mut l);
    l.close_folder();
    l.open_card(Card::Folder { id: 1, cmds: folder_commands(1), at: (120.0, 260.0) });
    shot("folders-menu", &mut l);
}
