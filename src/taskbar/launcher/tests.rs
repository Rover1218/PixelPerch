use windows::Win32::Foundation::HWND;

use super::*;
use crate::ui::painter::Painter;

mod together;

fn names(list: &[&str]) -> Vec<String> {
    list.iter().map(|s| s.to_string()).collect()
}

fn pins_of(list: &[&str]) -> Vec<Slot> {
    folders::slots(&names(list), &[], &[])
}

fn launcher(what: What, pins: &[&str]) -> Launcher {
    let (tx, _rx) = EventSender::new(HWND::default());
    let mut l = Launcher::new(&Config::default(), &tx);
    l.what = what;
    l.saved = names(pins);
    l.pins = pins_of(pins);
    l.dock = names(pins);
    l.animate = false;
    l.can = power::Can { sleep: true, standby: false, hibernate: true };
    l
}

#[test]
fn a_store_app_has_run_as_administrator_only_when_shell_supports_it() {
    use AppCmd::*;
    assert_eq!(commands(None, false, false, false), [Open, Pin, ToDock, Uninstall]);
    assert_eq!(commands(Some(2), true, true, false), [Open, AsAdmin, Unpin, ToFront, OffDock, Uninstall]);
    assert_eq!(commands(Some(0), false, true, false), [Open, AsAdmin, Unpin, ToDock, Uninstall], "the first is in front already");
    assert_eq!(commands(None, false, true, true), [Open, AsAdmin, ShowInFolder, Pin, ToDock, Uninstall]);
}

#[test]
fn a_pin_moves_to_where_it_is_dragged() {
    let l = names(&["a", "b", "c", "d"]);
    assert_eq!(moved(&l, 0, 2), ["b", "c", "a", "d"]);
    assert_eq!(moved(&l, 3, 0), ["d", "a", "b", "c"]);
    assert_eq!(moved(&l, 1, 9), ["a", "c", "d", "b"]);
    assert_eq!(moved(&l, 7, 0), l);
}

#[test]
fn esc_goes_back_a_step_at_a_time() {
    let mut l = launcher(What::Start, &["a"]);
    l.go(View::Apps);
    l.open_card(Card::Power);
    assert_eq!(l.back().todo, None);
    assert!(l.card.is_none());
    assert_eq!(l.back().todo, None);
    assert_eq!(l.view, View::Home);
    assert_eq!(l.back().todo, Some(Todo::Close));
}

/// What a click at the middle of `a`, in `part`, would hit.
fn on_top(l: &Launcher, part: Part, a: &StartAction) -> Option<Action> {
    let r = l.rect_of(&(part, Action::Start(a.clone())))?;
    l.under(r.x + r.w / 2.0, r.y + r.h / 2.0).map(|u| u.1)
}

fn has(l: &Launcher, part: Part, a: StartAction) -> bool {
    on_top(l, part, &a) == Some(Action::Start(a))
}

/// Draws all of `l` over a made-up desktop, with real icons of Windows' own
/// programs; twice, as what is lit is known only from the first.
fn shot(name: &str, l: &mut Launcher) {
    shot_with(name, l, |_| {});
}

fn shot_with(name: &str, l: &mut Launcher, ready: impl Fn(&mut Launcher)) {
    use windows::Win32::Graphics::Direct2D::Common::{D2D_SIZE_U, D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_PIXEL_FORMAT};
    use windows::Win32::Graphics::Direct2D::D2D1_BITMAP_PROPERTIES1;
    use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
    unsafe {
        let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_APARTMENTTHREADED);
    }
    let size = l.size;
    // To look at it in another theme.
    let theme = std::env::var("NP_THEME").ok().map(|t| crate::config::parse(&format!("theme = \"{t}\"")).unwrap().active_theme().clone());
    let theme: Option<&'static crate::config::Theme> = theme.map(|t| &*Box::leak(Box::new(t)));
    crate::ui::painter::shot::take(name, size.0 as u32, size.1 as u32, |p: &mut Painter| {
        p.theme = theme.unwrap_or(p.theme);
        let mut all = Vec::new();
        for (_, e) in PROGRAMS {
            let Ok((w, h, px)) = crate::taskbar::icons::icon_pixels(e, 64) else { continue };
            if let Some(c) = scenery::shade_of(&px) {
                l.shades.insert(e.to_string(), c);
                l.shades.insert(format!("shell:AppsFolder\\{e}"), c);
            }
            let how = D2D1_BITMAP_PROPERTIES1 { pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED }, ..Default::default() };
            if let Ok(b) = unsafe { p.ctx.CreateBitmap(D2D_SIZE_U { width: w, height: h }, Some(px.as_ptr().cast()), w * 4, &how) } {
                all.push((e.to_string(), b.clone()));
                all.push((format!("shell:AppsFolder\\{e}"), b));
            }
        }
        l.search.filled(l.search.apps().to_vec(), all, &[]);
        let desktop = crate::ui::painter::shot::landscape(p, 1280, 800, 0);
        l.wall = Some(crate::ui::painter::shot::landscape(p, 1280, 400, 1));
        if l.media.is_some() {
            l.art = Some(crate::render::image::Art { bitmap: crate::ui::painter::shot::landscape(p, 420, 420, 2), accent: Some(Rgba(0xF2, 0x9A, 0x5B, 0xFF)) });
        }
        for _ in 0..2 {
            ready(l);
            let shown = l.arrange();
            l.forget_absent(&shown);
            p.image(&desktop, RectF { x: 0.0, y: 0.0, w: size.0, h: size.1 }, 0.0);
            if crate::i18n::rtl() && p.mirrored().is_none() {
                p.mirror(size.0);
            }
            for (part, (r, radius)) in l.arrange() {
                let t = p.theme.tint;
                p.round_rect(r, radius, Rgba(t.0, t.1, t.2, 0xF4));
                l.draw_part(p, part, (r, radius));
                if l.in_front().is_some_and(|f| f != part) {
                    p.round_rect(r, radius, Rgba(0, 0, 0, 0x99));
                }
            }
        }
    });
}

/// Windows' own programs, for pictures.
const PROGRAMS: [(&str, &str); 14] = [
    ("File Explorer", "C:\\Windows\\explorer.exe"),
    ("Notepad", "C:\\Windows\\System32\\notepad.exe"),
    ("Calculator", "C:\\Windows\\System32\\calc.exe"),
    ("Command Prompt", "C:\\Windows\\System32\\cmd.exe"),
    ("Registry Editor", "C:\\Windows\\regedit.exe"),
    ("Task Manager", "C:\\Windows\\System32\\Taskmgr.exe"),
    ("Character Map", "C:\\Windows\\System32\\charmap.exe"),
    ("Control Panel", "C:\\Windows\\System32\\control.exe"),
    ("Disk Cleanup", "C:\\Windows\\System32\\cleanmgr.exe"),
    ("Magnifier", "C:\\Windows\\System32\\Magnify.exe"),
    ("On-Screen Keyboard", "C:\\Windows\\System32\\osk.exe"),
    ("Resource Monitor", "C:\\Windows\\System32\\perfmon.exe"),
    ("Remote Desktop Connection", "C:\\Windows\\System32\\mstsc.exe"),
    ("Steps Recorder", "C:\\Windows\\System32\\msinfo32.exe"),
];

fn sample(what: What) -> Launcher {
    let entries: Vec<&str> = PROGRAMS.iter().map(|p| p.1).collect();
    let mut l = launcher(what, &entries);
    l.names = PROGRAMS.iter().map(|(n, e)| (e.to_string(), n.to_string())).collect();
    let more = ["7-Zip", "Audacity", "Blender", "Calendar", "Camera", "Discord", "Edge", "Firefox", "GIMP", "Inkscape", "Maps", "OBS Studio", "Paint", "Photos", "Settings", "Spotify", "Terminal", "VLC", "Weather"];
    let own = PROGRAMS.iter().map(|(n, e)| AppItem { name: n.to_string(), id: e.to_string() });
    let apps = more.iter().map(|n| AppItem { name: n.to_string(), id: n.to_lowercase() }).chain(own).collect();
    let file = |n: &str, d: &str| Found { name: n.into(), detail: d.into(), target: Target::File(format!("D:\\{n}")) };
    let app = |k: usize| Found { name: PROGRAMS[k].0.into(), detail: "App".into(), target: Target::App(PROGRAMS[k].1.into()) };
    l.search.filled(apps, Vec::<(String, ID2D1Bitmap1)>::new(), &[file("Holiday plan.docx", "D:\\Documents"), app(5), file("Budget.xlsx", "D:\\Documents\\2026"), app(4), file("Evening.mp3", "D:\\Music"), app(9), file("Slides.pptx", "D:\\Work")]);
    l.sort_apps();
    l.account = Account { name: "Ada Lovelace".into(), mail: Some("ada@example.com".into()) };
    l.scale = 1.0;
    l.size = l.wanted_size((1200.0, 900.0), (1707.0, 1067.0));
    l
}

fn song() -> MediaSnapshot {
    MediaSnapshot { title: "Evening Lights".into(), artist: "The Sample Band".into(), playing: true, duration_ms: 200_000, ..Default::default() }
}

/// Run with NP_SHOTS set to look at it.
#[test]
fn start_shows_pins_recent_things_the_account_and_power() {
    let mut l = sample(What::Start);
    shot("start-home", &mut l);
    assert!(has(&l, Part::Main, StartAction::All));
    assert!(has(&l, Part::Account, StartAction::Account) && has(&l, Part::Power, StartAction::PowerMenu));
    assert!(has(&l, Part::Settings, StartAction::Link(Link::Settings)));
    assert!(has(&l, Part::Main, StartAction::Pin(PROGRAMS[13].1.into())));
    assert!(has(&l, Part::Recent, StartAction::Pin(draw::FOLDERS[1].into())));
    // Everything is inside its own piece of glass.
    for (part, (r, _)) in l.arrange() {
        assert!(l.hits[part.index()].iter().all(|h| h.rect.x >= r.x - 0.5 && h.rect.y >= r.y - 0.5 && h.rect.x + h.rect.w <= r.x + r.w + 0.5 && h.rect.y + h.rect.h <= r.y + r.h + 0.5), "{part:?}");
    }
    // While a song plays it is beside the picture, with its buttons.
    l.media = Some(song());
    l.hover = Some((Part::Main, Action::Start(StartAction::Pin(PROGRAMS[1].1.into()))));
    l.grown = vec![(l.hover.clone().unwrap(), 1.0)];
    shot("start-song", &mut l);
    assert!(l.hits[Part::Now.index()].iter().any(|h| h.action == Action::Music(MusicAction::PlayPause)));
}

/// Run with NP_SHOTS set to look at it.
#[test]
fn all_apps_stand_under_their_letters() {
    let mut l = sample(What::Start);
    l.go(View::Apps);
    assert!(l.arrange().iter().all(|(p, _)| !matches!(p, Part::Hero | Part::Now | Part::Recent)), "one island for all of them");
    l.pointer = l.arrange().iter().find(|(p, _)| *p == Part::Main).map(|(_, (r, _))| (r.x + r.w - 24.0, r.y + r.h * 0.5));
    shot("start-apps", &mut l);
    assert!(l.info.is_some_and(|i| i.max() > 0.0));
    let list = l.list_area();
    let apps = |l: &Launcher| l.hits[Part::Main.index()].iter().filter_map(|h| if let Action::Start(StartAction::App(i)) = h.action { Some((i, h.rect)) } else { None }).collect::<Vec<_>>();
    assert!(apps(&l).iter().all(|(_, r)| r.y >= list.y && r.y + r.h <= list.y + list.h));
    // A letter leads to its apps.
    let m = l.sections.iter().position(|s| s.letter == 'M').unwrap();
    l.glide_to(m);
    shot("start-letter", &mut l);
    let first = apps(&l).into_iter().filter(|(_, r)| r.h > 40.0).min_by(|a, b| (a.1.y, a.1.x).partial_cmp(&(b.1.y, b.1.x)).unwrap()).unwrap();
    assert_eq!(l.search.apps()[first.0].name, "Magnifier");
}

/// Run with NP_SHOTS set to look at it.
#[test]
fn the_buttons_grow_into_the_power_row_and_the_account() {
    let mut l = sample(What::Start);
    let small = l.place_of(Part::Power).unwrap();
    l.open_card(Card::Power);
    let large = l.place_of(Part::Power).unwrap();
    assert!(large.w > 4.0 * small.w && (large.x + large.w - small.x - small.w).abs() < 0.01, "from its own corner");
    l.hover = Some((Part::Power, Action::Start(StartAction::Do(Power::Restart))));
    l.grown = vec![(l.hover.clone().unwrap(), 1.0)];
    shot("start-power", &mut l);
    for p in [Power::Lock, Power::Sleep, Power::Hibernate, Power::ShutDown, Power::Restart] {
        assert!(has(&l, Part::Power, StartAction::Do(p)), "{p:?}");
    }
    // Beside it, a click closes it and opens nothing.
    assert_eq!(l.under(60.0, 260.0).map(|u| u.1), Some(Action::Start(StartAction::CloseCard)));
    l.open_card(Card::Account);
    shot("start-account", &mut l);
    for a in [StartAction::Do(Power::SignOut), StartAction::Link(Link::Microsoft), StartAction::Link(Link::Office), StartAction::Link(Link::Storage), StartAction::Link(Link::Benefits), StartAction::Link(Link::Account)] {
        assert!(has(&l, Part::Account, a.clone()), "{a:?}");
    }
    // An account of this PC only has none of Microsoft's pages.
    l.account.mail = None;
    shot("start-local", &mut l);
    assert!(!has(&l, Part::Account, StartAction::Link(Link::Microsoft)) && !has(&l, Part::Account, StartAction::Link(Link::Office)));
    let cmds = commands(Some(2), true, true, false);
    l.open_card(Card::App { entry: PROGRAMS[2].1.into(), name: "Calculator".into(), cmds, at: (260.0, 300.0) });
    l.hover = Some((Part::Menu, Action::Start(StartAction::Cmd(AppCmd::ToFront))));
    shot("start-menu", &mut l);
    assert!(has(&l, Part::Menu, StartAction::Cmd(AppCmd::ToFront)));
}

/// Run with NP_SHOTS set to look at it.
#[test]
fn typing_in_start_searches_with_the_chosen_one_beside() {
    let mut l = sample(What::Start);
    l.search.typed("ca");
    l.show_typed();
    shot("start-found", &mut l);
    assert!(l.typed && l.hits[Part::Main.index()].iter().any(|h| h.action == Action::Search(SearchAction::Open(0))));
    assert!(has(&l, Part::Main, StartAction::Chosen(false)));
}

/// Run with NP_SHOTS set to look at it.
#[test]
fn search_is_a_bar_that_grows_as_something_is_typed() {
    let mut l = sample(What::Search);
    shot("spot-idle", &mut l);
    assert!(has(&l, Part::Apps, StartAction::Only(Only::Apps)));
    assert!(l.place_of(Part::Power).is_none(), "nothing but the search");
    let (bar, strip) = (l.place_of(Part::Field).unwrap(), l.place_of(Part::Main).unwrap());
    l.search.typed("cal");
    l.show_typed();
    shot("spot-found", &mut l);
    assert!(l.place_of(Part::Field).unwrap().w > bar.w + 100.0);
    assert!(l.place_of(Part::Main).unwrap().h != strip.h && l.place_of(Part::Files).is_none());
    // Only one kind: its name stands in the bar, and Backspace takes it off.
    l.search.typed("");
    l.show_typed();
    l.search.set_only(Some(Only::Files));
    shot("spot-files", &mut l);
    assert!(l.search.found().iter().all(|f| matches!(f.target, Target::File(_))));
    assert!(l.place_of(Part::Files).is_none());
}

/// Run with NP_SHOTS set to look at it.
#[test]
fn what_was_opened_can_be_taken_off_one_by_one_or_all() {
    let mut l = sample(What::Search);
    shot("spot-idle", &mut l);
    let all = Action::Search(SearchAction::ForgetAll);
    let shows = |l: &Launcher, p: Part, a: &Action| l.hits[p.index()].iter().any(|h| h.action == *a);
    assert!(shows(&l, Part::Main, &all));
    assert!(!shows(&l, Part::Main, &Action::Search(SearchAction::Forget(2))), "the × shows only under the pointer");
    l.hover = Some((Part::Main, Action::Search(SearchAction::Open(2))));
    shot("spot-forget", &mut l);
    let x = l.rect_of(&(Part::Main, Action::Search(SearchAction::Forget(2)))).unwrap();
    assert_eq!(l.under(x.x + 10.0, x.y + 10.0).map(|u| u.1), Some(Action::Search(SearchAction::Forget(2))), "over its tile");
    // Pinned apps fill the places that are left.
    for _ in 0..5 {
        l.search.forget_recent(0);
    }
    shot("spot-few", &mut l);
    let pins = l.hits[Part::Main.index()].iter().filter(|h| matches!(h.action, Action::Start(StartAction::Pin(_)))).count();
    assert_eq!(pins, layout::STRIP_COLS - 2);
    let mut l = sample(What::Start);
    shot("start-clear", &mut l);
    assert!(shows(&l, Part::Recent, &all));
}

/// Run with NP_SHOTS set to look at it.
#[test]
fn new_apps_stand_under_the_pins_and_on_top_of_all_apps() {
    let mut l = sample(What::Start);
    let entry = |n: usize| format!("shell:AppsFolder\\{}", PROGRAMS[n].1);
    l.pins.truncate(2);
    l.new = [3, 5, 8].map(|n| PROGRAMS[n].1.to_string()).into();
    l.sort_apps();
    shot("start-new", &mut l);
    assert!(has(&l, Part::Main, StartAction::Pin(entry(3))) && has(&l, Part::Main, StartAction::Pin(entry(8))));
    // One that is pinned isn't shown twice.
    l.pins.push(Slot::App(entry(3)));
    shot("start-new", &mut l);
    assert_eq!(l.new_entries(), [entry(5), entry(8)]);
    l.go(View::Apps);
    shot("start-new-apps", &mut l);
    assert_eq!(l.sections[0].letter, apps::NEW);
    let first = l.hits[Part::Main.index()].iter().find_map(|h| if let Action::Start(StartAction::App(i)) = h.action { Some(i) } else { None }).unwrap();
    assert_eq!(l.search.apps()[first].name, PROGRAMS[3].0);
}

#[test]
fn closed_for_a_while_it_keeps_its_icons() {
    let _queue = crate::ui_thread().unwrap();
    let dev = RenderDevice::new().unwrap();
    let mut l = sample(What::Start);
    let dot = || crate::render::image::upload_pbgra(&dev, 1, 1, &[0, 0, 255, 255]).unwrap();
    l.search.filled(Vec::new(), PROGRAMS[..2].iter().map(|p| (p.1.to_string(), dot())).collect(), &[]);
    l.slim();
    assert!((0..2).all(|k| l.search.picture(PROGRAMS[k].1).is_some()), "reading them again is work");
}

/// Halfway in: run with NP_SHOTS set to look at it.
#[test]
fn things_come_in_one_after_the_other() {
    let mut l = sample(What::Start);
    l.animate = true;
    let halfway = |l: &mut Launcher| l.came = Instant::now() - std::time::Duration::from_millis(130);
    halfway(&mut l);
    assert!(l.came_in(0) > l.came_in(2) && l.came_in(2) > l.came_in(4));
    assert!(l.is_moving());
    shot_with("start-coming", &mut l, halfway);
    l.came = Instant::now() - std::time::Duration::from_secs(2);
    assert_eq!(l.came_in(20), 1.0);
    assert!(!l.is_moving(), "at rest nothing is drawn again");
}

#[test]
fn arrow_keys_go_through_start_and_a_card_keeps_them() {
    let mut l = sample(What::Start);
    shot("start-keys", &mut l);
    assert!(l.arrow(Way::Down));
    let first = l.focus.clone();
    assert!(first.is_some());
    // Tab goes everywhere and comes back around.
    let n = l.reachable().len();
    for _ in 0..n {
        l.next_focus(false);
    }
    assert_eq!(l.focus, first);
    l.open_card(Card::Power);
    shot("start-keys", &mut l);
    assert_eq!(l.reachable().len(), 5, "only the menu's buttons");
    l.arrow(Way::Right);
    l.arrow(Way::Right);
    assert_eq!(l.focus, Some((Part::Power, Action::Start(StartAction::Do(Power::Sleep)))));
}

#[test]
fn a_dragged_pin_changes_places_with_the_others() {
    let mut l = sample(What::Start);
    shot("start-drag", &mut l);
    let a = l.pins[0].clone();
    let r = l.rect_of(&(Part::Main, action_of(&a.key()))).unwrap();
    let from = (r.x + 40.0, r.y + 40.0);
    l.drag = Some(Drag::new(a.key(), l.pins.clone(), from));
    assert!(l.on_move((from.0 + 3.0, from.1)).todo.is_none());
    assert_eq!(l.pins[0], a, "a shaky click is no drag");
    // Past the middle of the third, the others have made room.
    l.on_move((from.0 + 230.0, from.1));
    assert_eq!(l.pins[2], a);
    shot("start-drag", &mut l);
}

#[test]
fn what_doesnt_show_cant_be_clicked() {
    let mut l = sample(What::Start);
    shot("start-absent", &mut l);
    let recent = l.place_of(Part::Recent).unwrap();
    let at = (recent.x + 60.0, recent.y + 60.0);
    assert!(matches!(l.under(at.0, at.1), Some((Part::Recent, _))));
    l.go(View::Apps);
    shot("start-absent", &mut l);
    assert!(!matches!(l.under(at.0, at.1), Some((Part::Recent, _))), "\"All apps\" lies there now");
    // A menu leaves nothing behind.
    l.open_card(Card::App { entry: "x".into(), name: "x".into(), cmds: vec![AppCmd::Open], at: (300.0, 300.0) });
    shot("start-absent", &mut l);
    l.close_card();
    shot("start-absent", &mut l);
    assert!(!matches!(l.under(310.0, 340.0), Some((Part::Menu, _))));
    // The bar of Search grows over its round buttons.
    let mut l = sample(What::Search);
    shot("start-absent", &mut l);
    let b = l.place_of(Part::Files).unwrap();
    l.search.typed("cal");
    l.show_typed();
    shot("start-absent", &mut l);
    assert_eq!(l.under(b.x + 10.0, b.y + 10.0).map(|u| u.0), Some(Part::Field));
}

/// Needs a graphics device, but no window.
#[test]
fn one_press_of_enter_or_esc_does_one_thing() {
    let _queue = crate::ui_thread().unwrap();
    let dev = RenderDevice::new().unwrap();
    let none = HWND::default();
    let mut l = sample(What::Search);
    shot("start-once", &mut l);
    // Enter on a round button chooses that kind; it opens nothing.
    l.focus = Some((Part::Files, Action::Start(StartAction::Only(Only::Files))));
    l.on_key(&dev, none, VK_RETURN, false);
    assert_eq!(l.search.only(), Some(Only::Files));
    assert!(!l.on_char('\r', &dev, none), "the same press");
    assert_eq!(l.search.recent()[0].name, "Holiday plan.docx", "nothing was opened");
    // Esc closes a menu, and what is typed stays.
    l.search.typed("cal");
    l.show_typed();
    l.open_card(Card::App { entry: "x".into(), name: "x".into(), cmds: vec![AppCmd::Open], at: (100.0, 100.0) });
    l.on_key(&dev, none, VK_ESCAPE, false);
    assert!(!l.on_char('\u{1b}', &dev, none));
    assert!(l.card.is_none() && l.search.is_typed());
}

#[test]
fn only_what_changed_is_drawn_again() {
    let mut l = sample(What::Start);
    shot("start-marks", &mut l);
    l.marked = [false; PARTS];
    let at = |l: &Launcher, p: Part, a: StartAction| l.rect_of(&(p, Action::Start(a))).map(|r| (r.x + r.w / 2.0, r.y + r.h / 2.0)).unwrap();
    let power = at(&l, Part::Power, StartAction::PowerMenu);
    l.on_move(power);
    assert!(l.take_mark(Part::Power) && !l.take_mark(Part::Hero) && !l.take_mark(Part::Main));
    l.on_move((power.0 + 1.0, power.1));
    assert!(!l.take_mark(Part::Power), "still over the same button");
    l.tick();
    assert!(l.take_mark(Part::Hero) && !l.take_mark(Part::Main));
}

/// Made-up apps for the README: a name, a glyph and a colour.
const MADE_UP: [(&str, char, Rgba); 15] = [
    ("Files", '\u{E8B7}', Rgba(0xE8, 0xA8, 0x38, 0xFF)),
    ("Browser", '\u{E774}', Rgba(0x2F, 0x80, 0xED, 0xFF)),
    ("Mail", '\u{E715}', Rgba(0x35, 0x9C, 0xE8, 0xFF)),
    ("Photos", '\u{EB9F}', Rgba(0xE0, 0x5A, 0x8A, 0xFF)),
    ("Music", '\u{E8D6}', Rgba(0xE5, 0x4B, 0x4B, 0xFF)),
    ("Calendar", '\u{E787}', Rgba(0xE8, 0x74, 0x3B, 0xFF)),
    ("Notes", '\u{E70B}', Rgba(0xD9, 0xB4, 0x2C, 0xFF)),
    ("Calculator", '\u{E8EF}', Rgba(0x4C, 0x9F, 0x8A, 0xFF)),
    ("Terminal", '\u{E756}', Rgba(0x5A, 0x62, 0x70, 0xFF)),
    ("Camera", '\u{E722}', Rgba(0x8B, 0x5C, 0xE6, 0xFF)),
    ("Maps", '\u{E707}', Rgba(0x3A, 0xA6, 0x55, 0xFF)),
    ("Chat", '\u{E8BD}', Rgba(0x5B, 0x6E, 0xE8, 0xFF)),
    ("Games", '\u{E7FC}', Rgba(0x4F, 0xB0, 0x4A, 0xFF)),
    ("Paint", '\u{E790}', Rgba(0xD8, 0x55, 0xB5, 0xFF)),
    ("Weather", '\u{E706}', Rgba(0x3F, 0xB4, 0xD8, 0xFF)),
];

/// The pieces of `l` for the README, without glass: scripts/pictures.py puts
/// it under them, in the shapes of a second picture.
fn picture(name: &str, l: &mut Launcher) {
    use crate::ui::painter::shot;
    let size = l.size;
    shot::clear(name, size.0 as u32, size.1 as u32, |p| {
        let mut all = Vec::new();
        for (n, glyph, c) in MADE_UP {
            let icon = shot::app_icon(p, 128, glyph, c);
            for of in [n.to_string(), format!("shell:AppsFolder\\{n}")] {
                l.shades.insert(of.clone(), c);
                all.push((of, icon.clone()));
            }
        }
        for (i, f) in draw::FOLDERS.into_iter().enumerate() {
            let c = [Rgba(0x6C, 0x8C, 0xC8, 0xFF), Rgba(0x3A, 0xA6, 0x75, 0xFF), Rgba(0x35, 0x9C, 0xE8, 0xFF), Rgba(0xE8, 0x74, 0x3B, 0xFF)][i];
            all.push((f.to_string(), shot::app_icon(p, 96, ['\u{E8A5}', '\u{E896}', '\u{EB9F}', '\u{E8D6}'][i], c)));
        }
        l.search.filled(l.search.apps().to_vec(), all, &[]);
        l.wall = Some(shot::landscape(p, 1280, 400, 1));
        l.art = Some(crate::render::image::Art { bitmap: shot::landscape(p, 420, 420, 2), accent: Some(Rgba(0xF2, 0x9A, 0x5B, 0xFF)) });
        let shown = l.arrange();
        l.forget_absent(&shown);
        // An open card is over the others, which are darker behind it.
        let front = l.in_front();
        for (part, (r, radius)) in shown {
            if front == Some(part) {
                p.round_rect(r, radius, Rgba(0x26, 0x24, 0x2E, 0xFF));
            }
            l.draw_part(p, part, (r, radius));
            if front.is_some_and(|f| f != part) {
                p.round_rect(r, radius, Rgba(0, 0, 0, 0x90));
            }
        }
    });
    shot::clear(&format!("{name}-shape"), size.0 as u32, size.1 as u32, |p| {
        for (_, (r, radius)) in l.arrange() {
            p.round_rect(r, radius, Rgba(0xFF, 0xFF, 0xFF, 0xFF));
        }
    });
}

fn made_up(what: What) -> Launcher {
    let mut l = sample(what);
    l.pins = MADE_UP.iter().map(|a| Slot::App(a.0.to_string())).collect();
    l.dock = folders::flat(&l.pins);
    l.names = MADE_UP.iter().map(|a| (a.0.to_string(), a.0.to_string())).collect();
    let apps = MADE_UP.iter().map(|a| AppItem { name: a.0.into(), id: a.0.into() }).collect();
    let mut s = SearchPanel::on_the_dock();
    let app = |n: &str| Found { name: n.into(), detail: "App".into(), target: Target::App(n.into()) };
    let file = |n: &str, d: &str| Found { name: n.into(), detail: d.into(), target: Target::File(format!("D:\\{n}")) };
    s.filled(apps, Vec::<(String, ID2D1Bitmap1)>::new(), &[file("Holiday plan.docx", "D:\\Documents"), app("Photos"), file("Budget.xlsx", "D:\\Documents"), app("Music"), file("Slides.pptx", "D:\\Work"), app("Calendar"), app("Notes")]);
    l.search = s;
    l.pins.truncate(10);
    l.new = MADE_UP[10..].iter().map(|a| a.0.to_string()).collect();
    l.sort_apps();
    l.media = Some(song());
    l.size = l.wanted_size((1200.0, 900.0), (1707.0, 1067.0));
    l
}

#[test]
#[ignore = "pictures for the README"]
fn picture_start_and_search() {
    let mut l = made_up(What::Start);
    picture("start", &mut l);
    l.open_card(Card::Power);
    picture("start-power", &mut l);
    let mut l = made_up(What::Search);
    l.search.typed("ca");
    l.show_typed();
    picture("dock-search", &mut l);
}

/// Start and Search for scripts/film.py: the pointer goes over three pins, and
/// a word is typed.
#[test]
#[ignore = "pictures for the README's film"]
fn film_start_and_search() {
    let mut l = made_up(What::Start);
    for (i, pin) in [None, Some(1), Some(3), Some(4)].into_iter().enumerate() {
        l.hover = pin.map(|k: usize| (Part::Main, Action::Start(StartAction::Pin(MADE_UP[k].0.into()))));
        for (k, up) in [0.5, 1.0].into_iter().enumerate() {
            l.grown = l.hover.clone().map(|u| (u, up)).into_iter().collect();
            picture(&format!("film-start-{:03}", 2 * i + k), &mut l);
        }
    }
    let mut l = made_up(What::Search);
    let word = "cale";
    for i in 0..=word.len() {
        l.search.typed(&word[..i]);
        l.show_typed();
        picture(&format!("film-spot-{i:03}"), &mut l);
    }
}

/// Opens the real thing over a preview dock for a few seconds, and keeps
/// pictures of it from the screen (NP_SHOTS). Run:
/// cargo test live_start_opens -- --ignored --nocapture
#[test]
#[ignore = "shows Start on screen for a while"]
fn live_start_opens() {
    use crate::taskbar::{HOST, enter, sync};
    use windows::Win32::UI::WindowsAndMessaging::{DispatchMessageW, GetWindowRect, MSG, PM_REMOVE, PeekMessageW, TranslateMessage};
    let _queue = crate::ui_thread().unwrap();
    let dev = RenderDevice::new().unwrap();
    let (tx, rx) = EventSender::new(HWND::default());
    let mut cfg = Config::default();
    cfg.taskbar.preview = true;
    cfg.taskbar.start_opens = crate::config::Opens::PixelPerch;
    // The dock's pins, without asking Windows for the owner's.
    cfg.taskbar.pinned = Some(PROGRAMS.iter().map(|p| p.1.to_string()).collect());
    cfg.taskbar.windows_pins = Some(Vec::new());
    cfg.taskbar.start_pinned = cfg.taskbar.pinned.clone();
    cfg.taskbar.search_opens = crate::config::Opens::PixelPerch;
    let pump = |ms: u64| {
        let until = Instant::now() + std::time::Duration::from_millis(ms);
        let mut m = MSG::default();
        let (mut frames, mut longest) = (0, 0.0f32);
        while Instant::now() < until {
            while unsafe { PeekMessageW(&mut m, None, 0, 0, PM_REMOVE) }.as_bool() {
                let t = Instant::now();
                unsafe {
                    let _ = TranslateMessage(&m);
                    DispatchMessageW(&m);
                }
                if m.message == WM_APP_FRAME {
                    frames += 1;
                    longest = longest.max(t.elapsed().as_secs_f32() * 1000.0);
                }
            }
            for e in rx.try_iter() {
                match e {
                    // Whose PC this is stays out of the pictures.
                    AppEvent::DockSearch(News::Account { .. }) => crate::taskbar::on_launcher_news(News::Account { account: Account { name: "Ada Lovelace".into(), mail: Some("ada@example.com".into()) }, picture: None }),
                    AppEvent::DockSearch(n) => crate::taskbar::on_launcher_news(n),
                    _ => {}
                }
            }
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        println!("{ms} ms: {frames} frames, the longest took {longest:.1} ms");
    };
    let picture = |name: &str| {
        let Some(hwnd) = HOST.with_borrow(|h| h.as_ref().and_then(|h| h.launcher_hwnd())) else {
            let front = unsafe { windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow() };
            return println!("{name}: closed; in front is a {}", crate::taskbar::winwatch::class_of(front));
        };
        let mut r = Default::default();
        unsafe { GetWindowRect(hwnd, &mut r).unwrap() };
        let shot = crate::tools::capture::grab(crate::layout::RectI { left: r.left, top: r.top, right: r.right, bottom: r.bottom }).unwrap();
        if let Some(dir) = std::env::var_os("NP_SHOTS") {
            std::fs::write(std::path::Path::new(&dir).join(format!("{name}-{}x{}.raw", shot.at.width(), shot.at.height())), shot.px).unwrap();
        }
    };
    let ask = |f: &dyn Fn(&mut Launcher)| {
        enter(|slot| {
            let h = slot.as_mut().unwrap();
            f(h.launcher.as_mut().unwrap());
            h.refresh_launcher();
        });
        let Some(w) = HOST.with_borrow(|h| h.as_ref().and_then(|h| h.launcher_hwnd())) else { return println!("closed already") };
        // Something moves: the beat starts with the next message.
        let _ = unsafe { windows::Win32::UI::WindowsAndMessaging::PostMessageW(Some(w), WM_APP_FRAME, WPARAM(0), LPARAM(0)) };
    };
    sync(&cfg, &dev, &tx);
    pump(700);
    let open = |what: What| {
        let t = Instant::now();
        enter(|slot| slot.as_mut().unwrap().toggle_launcher(0, what));
        println!("{what:?} opened in {} ms", t.elapsed().as_millis());
    };
    open(What::Start);
    pump(1300);
    picture("live-start");
    let front = unsafe { windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow() };
    println!("it has the keyboard: {}", HOST.with_borrow(|h| h.as_ref().and_then(|h| h.launcher_hwnd())) == Some(front));
    ask(&|l| l.open_card(Card::Account));
    pump(900);
    picture("live-start-account");
    ask(&|l| {
        l.close_card();
    });
    pump(300);
    ask(&|l| l.open_card(Card::Power));
    pump(900);
    picture("live-start-power");
    ask(&|l| {
        l.close_card();
        l.go(View::Apps);
    });
    pump(600);
    // Not a picture of what is installed here: only how fast it scrolls.
    ask(&|l| {
        l.scroll_by(1500.0);
    });
    pump(900);
    enter(|slot| slot.as_mut().unwrap().leave_launcher(true));
    pump(500);
    open(What::Search);
    pump(1000);
    picture("live-search");
    enter(|slot| slot.as_mut().unwrap().leave_launcher(true));
    pump(400);
    crate::taskbar::shutdown();
}

/// What each thing done in the real Start, with this PC's apps, leaves in
/// memory. Prints sizes only. Start is hidden as soon as it is open, but takes
/// the keyboard for a moment. NP_HELPER: a built pixelperch.exe, to read the
/// icons as the app does. Run:
/// cargo test live_memory_step -- --ignored --nocapture
#[test]
#[ignore = "measures, for half a minute"]
fn live_memory_step_by_step() {
    use crate::render::device::tests::{graphics_mb, memory};
    use crate::taskbar::{HOST, enter, sync};
    use windows::Win32::UI::WindowsAndMessaging::{DispatchMessageW, GetForegroundWindow, MSG, PM_REMOVE, PeekMessageW, PostMessageW, SW_HIDE, SetForegroundWindow, ShowWindow, WM_CLOSE};
    let _queue = crate::ui_thread().unwrap();
    let dev = RenderDevice::new().unwrap();
    let (tx, rx) = EventSender::new(HWND::default());
    let mut cfg = Config::default();
    cfg.taskbar.preview = true;
    cfg.taskbar.start_opens = crate::config::Opens::PixelPerch;
    cfg.taskbar.search_opens = crate::config::Opens::PixelPerch;
    cfg.taskbar.pinned = Some(PROGRAMS.iter().map(|p| p.1.to_string()).collect());
    cfg.taskbar.windows_pins = Some(Vec::new());
    cfg.taskbar.start_pinned = cfg.taskbar.pinned.clone();
    let pump = |ms: u64| {
        let until = Instant::now() + std::time::Duration::from_millis(ms);
        let mut m = MSG::default();
        while Instant::now() < until {
            while unsafe { PeekMessageW(&mut m, None, 0, 0, PM_REMOVE) }.as_bool() {
                // The keyboard goes back to whoever had it: it stays open.
                if m.message == WM_CLOSE {
                    continue;
                }
                unsafe { DispatchMessageW(&m) };
            }
            for e in rx.try_iter() {
                if let AppEvent::DockSearch(n) = e {
                    crate::taskbar::on_launcher_news(n);
                }
            }
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
    };
    let say = |s: &str| println!("{s:<34} graphics {:>6.1} MB, {}", graphics_mb(&dev), memory());
    let ask = |f: &dyn Fn(&mut Launcher)| {
        enter(|slot| {
            let h = slot.as_mut().unwrap();
            f(h.launcher.as_mut().unwrap());
            h.refresh_launcher();
        });
        if let Some(w) = HOST.with_borrow(|h| h.as_ref().and_then(|h| h.launcher_hwnd())) {
            let _ = unsafe { PostMessageW(Some(w), WM_APP_FRAME, WPARAM(0), LPARAM(0)) };
        }
    };
    // Out of the way at once: whoever uses this PC isn't held up.
    let open = |what: What| unsafe {
        let front = GetForegroundWindow();
        enter(|slot| slot.as_mut().unwrap().toggle_launcher(0, what));
        if let Some(w) = HOST.with_borrow(|h| h.as_ref().and_then(|h| h.launcher_hwnd())) {
            let _ = ShowWindow(w, SW_HIDE);
        }
        let _ = SetForegroundWindow(front);
    };
    let close = || enter(|slot| slot.as_mut().unwrap().leave_launcher(true));
    let rest = || {
        for _ in 0..crate::render::device::RESTS {
            enter(|slot| slot.as_mut().unwrap().on_rest_timer());
            pump(500);
        }
    };
    sync(&cfg, &dev, &tx);
    pump(900);
    say("the dock alone");
    for k in 0..3 {
        open(What::Start);
        pump(700);
        if k == 0 {
            say("Start open");
        }
        close();
        pump(400);
    }
    say("Start opened 3 times");
    rest();
    say("  rested");
    for k in 0..3 {
        open(What::Start);
        pump(500);
        ask(&|l| l.go(View::Apps));
        pump(1500);
        if k == 0 {
            say("All apps, icons read");
        }
        for by in [1500.0, 3000.0, -4500.0] {
            ask(&|l| {
                l.scroll_by(by);
            });
            pump(700);
        }
        if k == 0 {
            say("All apps scrolled");
        }
        close();
        pump(400);
    }
    say("All apps 3 times");
    rest();
    say("  rested");
    for _ in 0..2 {
        open(What::Search);
        pump(400);
        for t in ["c", "ca", "cal", "m", "mu", "s", "set"] {
            ask(&|l| {
                l.search.typed(t);
                l.show_typed();
            });
            pump(150);
        }
        close();
        pump(400);
    }
    say("Search typed in twice");
    rest();
    say("  rested");
    crate::taskbar::shutdown();
    pump(300);
    dev.rest();
    pump(300);
    say("the dock gone too");
}

/// How long a frame of "All apps" takes to draw while it scrolls, on a
/// surface no window shows. Run: cargo test live_a_scrolled_frame -- --ignored --nocapture
#[test]
#[ignore = "measures"]
fn live_a_scrolled_frame_is_quick() {
    let _queue = crate::ui_thread().unwrap();
    let dev = RenderDevice::new().unwrap();
    let mut l = sample(What::Start);
    let apps: Vec<AppItem> = (0..220u8).map(|i| AppItem { name: format!("{}{} application", (b'A' + i % 26) as char, i), id: format!("app{i}") }).collect();
    let px: Vec<u8> = [60, 140, 220, 255].repeat(64 * 64);
    let icon = crate::render::image::upload_pbgra(&dev, 64, 64, &px).unwrap();
    let icons = apps.iter().map(|a| (entry_of(a), icon.clone())).collect();
    for a in &apps {
        l.shades.insert(entry_of(a), Rgba(220, 140, 60, 255));
    }
    l.search.filled(apps, icons, &[]);
    l.sections = apps::sections(l.search.apps());
    (l.lines, l.lines_h) = apps::lines(&l.sections);
    l.go(View::Apps);
    let scale = 1.5;
    let (text, theme) = (crate::ui::painter::TextCache::default(), crate::config::Theme::default());
    let measure = |l: &mut Launcher, name: &str, each: &dyn Fn(&mut Launcher, usize)| {
        let place = l.arrange().into_iter().find(|(p, _)| *p == Part::Main).unwrap().1;
        let surface = dev.create_surface(place.0.w * scale, place.0.h * scale).unwrap();
        let mut took: Vec<f32> = (0..120)
            .map(|k| {
                each(l, k);
                let t = Instant::now();
                crate::ui::painter::draw_on(&surface, &dev.dwrite, &text, &theme, scale, |p| {
                    p.look_at(place.0.x, place.0.y);
                    l.draw_part(p, Part::Main, place);
                })
                .unwrap();
                t.elapsed().as_secs_f32() * 1000.0
            })
            .collect();
        took.sort_by(f32::total_cmp);
        println!("{name}: a frame takes {:.1} ms, the slowest tenth {:.1} ms or more", took[60], took[108]);
    };
    measure(&mut l, "all apps", &|l, k| {
        l.scroll = k as f32 * 13.7;
        l.glide.jump(l.scroll);
    });
    l.pins = l.search.apps().iter().take(15).map(entry_of).map(Slot::App).collect();
    l.go(View::Home);
    measure(&mut l, "pins", &|_, _| {});
    l.search.typed("app");
    l.show_typed();
    measure(&mut l, "results", &|_, _| {});
}

#[test]
fn a_list_that_glides_stops_at_whole_pixels_only() {
    let mut l = sample(What::Start);
    l.scale = 1.5;
    l.animate = true;
    l.go(View::Apps);
    l.lines_h = 3000.0;
    l.glide.jump(0.0);
    l.glide.shift(500.0, 2000.0);
    for _ in 0..40 {
        l.last_frame = Some(Instant::now() - std::time::Duration::from_millis(7));
        l.on_frame();
        let px = l.scroll * 1.5;
        assert!((px - px.round()).abs() < 1e-2, "{px}");
    }
    assert!(l.scroll > 100.0);
}

#[test]
fn many_changes_between_two_frames_are_drawn_once() {
    let _queue = crate::ui_thread().unwrap();
    let dev = RenderDevice::new().unwrap();
    let mut l = sample(What::Start);
    l.go(View::Apps);
    shot("start-waits", &mut l);
    // The pointer goes down the middle of the list: nothing swells there.
    l.marked = [false; PARTS];
    let list = l.list_area();
    l.on_move((list.x + 200.0, list.y + 20.0));
    l.marked = [false; PARTS];
    l.on_move((list.x + 201.0, list.y + 20.0));
    assert!(!l.take_mark(Part::Main), "over the same app nothing is drawn again");
    l.on_move((l.rail().x + 4.0, list.y + 20.0));
    assert!(l.take_mark(Part::Main), "beside the letters they swell");
    l.on_move((list.x + 200.0, list.y + 20.0));
    assert!(l.take_mark(Part::Main), "and shrink once");
    // An icon that comes while frames do waits for the next.
    l.waits = false;
    let icon = News::Icons(vec![crate::search::IconRead { of: "x".into(), size: (1, 1), pixels: vec![0, 0, 255, 255] }]);
    l.take_news(icon, &dev, HWND::default());
    assert!(l.take_mark(Part::Main) && !l.take_mark(Part::Field), "the field has no icons");
}

/// What opening Start and Search over and over holds on to, in a window that
/// is never shown. Run: cargo test live_start_gives -- --ignored --nocapture
#[test]
#[ignore = "measures"]
fn live_start_gives_its_memory_back() {
    use crate::render::device::tests::memory;
    use crate::taskbar::flyout::{Flyout, FlyoutKind};
    use windows::Win32::UI::WindowsAndMessaging::{DispatchMessageW, MSG, PM_REMOVE, PeekMessageW};
    let _queue = crate::ui_thread().unwrap();
    let dev = RenderDevice::new().unwrap();
    if let Some(mb) = std::env::var("NP_TEX").ok().and_then(|m| m.parse::<u64>().ok()) {
        unsafe { dev.d2d.SetMaximumTextureMemory(mb << 20) };
    }
    println!("Direct2D may keep {} MB", unsafe { dev.d2d.GetMaximumTextureMemory() } >> 20);
    let (text, theme) = (crate::ui::painter::TextCache::default(), crate::config::Theme::default());
    let pump = |ms: u64| {
        let until = Instant::now() + std::time::Duration::from_millis(ms);
        let mut m = MSG::default();
        while Instant::now() < until {
            while unsafe { PeekMessageW(&mut m, None, 0, 0, PM_REMOVE) }.as_bool() {
                unsafe { DispatchMessageW(&m) };
            }
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
    };
    let scale = 1.5;
    let round = |what: What| {
        let mut l = sample(what);
        let px: Vec<u8> = [60, 140, 220, 255].repeat(64 * 64);
        let icons = l.search.apps().iter().map(|a| (entry_of(a), crate::render::image::upload_pbgra(&dev, 64, 64, &px).unwrap())).collect();
        l.search.filled(l.search.apps().to_vec(), icons, &[]);
        let px: Vec<u8> = [90, 60, 30, 255].repeat(1280 * 400);
        l.wall = crate::render::image::upload_pbgra(&dev, 1280, 400, &px).ok();
        let r = crate::layout::RectI { left: 0, top: 0, right: (l.size.0 * scale) as i32, bottom: (l.size.1 * scale) as i32 };
        let mut f = Flyout::pieces(&dev, &theme, FlyoutKind::Start, r, r, scale, l.size, PARTS, false).unwrap();
        let draw = |l: &mut Launcher, f: &mut Flyout| {
            for (part, (r, radius)) in l.arrange() {
                let px = RectF { x: (r.x * scale).round(), y: (r.y * scale).round(), w: (r.w * scale).round(), h: (r.h * scale).round() };
                f.glass().unwrap().place(part.index(), &dev, px, radius * scale).unwrap();
                f.draw_piece(part.index(), &dev, &text, &theme, |p| l.draw_part(p, part, (r, radius))).unwrap();
            }
        };
        let say = |s: &str| if std::env::var_os("NP_STEPS").is_some() { println!("    {what:?} {s}: {}", memory()) };
        say("made");
        // As it comes in: each part on its way, a little fainter.
        l.animate = std::env::var_os("NP_STILL").is_none();
        for ms in (0..400).step_by(20) {
            l.came = Instant::now() - std::time::Duration::from_millis(ms);
            draw(&mut l, &mut f);
            pump(8);
        }
        l.animate = false;
        say("came in");
        draw(&mut l, &mut f);
        say("drawn once");
        if what == What::Start {
            l.go(View::Apps);
            for k in 0..40 {
                l.scroll = k as f32 * 20.0;
                l.glide.jump(l.scroll);
                draw(&mut l, &mut f);
                pump(8);
            }
        } else {
            for t in ["c", "ca", "cal", "calc", "p", "pa", "s", "se", "m", "ma"] {
                l.search.typed(t);
                l.show_typed();
                draw(&mut l, &mut f);
                pump(8);
            }
        }
        say("used");
        pump(60);
        drop(f);
        pump(60);
        say("closed");
    };
    pump(100);
    // The dock and the island, which stay, and are drawn anew at times.
    let stays: std::cell::RefCell<Vec<_>> = Default::default();
    let neighbour = |k: usize| {
        let mut s = stays.borrow_mut();
        if s.len() == 4 {
            s.remove(0);
        }
        let new = dev.create_surface(1500.0 - 40.0 * k as f32, 100.0 + 60.0 * (k % 4) as f32).unwrap();
        crate::ui::painter::draw_on(&new, &dev.dwrite, &text, &theme, scale, |p| p.round_rect(RectF { x: 0.0, y: 0.0, w: 400.0, h: 60.0 }, 8.0, Rgba(9, 9, 9, 255))).unwrap();
        s.push(new);
    };
    println!("at first: {}", memory());
    for k in 1..=12 {
        round(if k % 2 == 1 { What::Start } else { What::Search });
        neighbour(k);
        if k % 4 == 0 {
            println!("after {k} openings: {}", memory());
        }
    }
    for k in 1..=crate::render::device::RESTS {
        dev.rest();
        pump(u64::from(crate::render::device::NEXT_REST_MS) / 2);
        println!("rested {k}: {}", memory());
    }
}
