//! The menu of the dock's network button: the Wi-Fi networks around, to
//! switch to one, with how fast data moves on top. Windows is asked on a
//! thread of its own (the first list may wait for the user's answer about
//! location). A PC without Wi-Fi gets the speed by itself (`net.rs`).

use std::time::Duration;

use super::Host;
use super::bar::{BarHit, Net};
use super::buttons::{MenuCmd, MenuItem};
use super::flyout::{self, FlyoutKind, MENU_HEADER_H, MENU_ROW_H, MENU_SEP_H, MenuOf, PAD};
use super::net::speed_text;
use crate::controls::panel::WIFI_BARS;
use crate::controls::radios::Radios;
use crate::controls::wifi::{LOCATION_OFF, NEEDS_PASSWORD, Wifi, WifiNet};
use crate::events::{AppEvent, EventSender};
use crate::i18n::{tr, trf};

const WIDTH: f32 = 280.0;
/// The nearest networks; the rest are in Windows' settings.
const MAX_NETS: usize = 8;
const GLYPH_SETTINGS: char = '\u{E713}';
const GLYPH_LOCATION: char = '\u{E81D}';
const LOCATION_PAGE: &str = "ms-settings:privacy-location";
const WIFI_PAGE: &str = "ms-settings:network-wifi";
/// What a scan finds comes in over the next few seconds.
const SCAN: Duration = Duration::from_secs(4);
/// How long joining may take: looks, a second apart.
const JOIN_LOOKS: u32 = 15;

/// Answers from the background.
#[derive(Clone, Debug)]
pub enum News {
    /// Whether this PC has a Wi-Fi adapter.
    Adapter(bool),
    Nets(Result<Vec<WifiNet>, String>),
    /// Joining this network is over, and why it failed.
    Joined(String, Option<String>),
}

#[derive(Default)]
pub(super) struct NetMenu {
    /// The list as last read, kept so that it is there at once next time.
    nets: Option<Result<Vec<WifiNet>, String>>,
    /// There is an adapter, as last seen.
    adapter: bool,
    /// The dock that was clicked while that wasn't known.
    waiting: Option<usize>,
    /// The network being joined, and why the last one couldn't be.
    joining: Option<String>,
    error: Option<String>,
    /// Bytes per second, down and up.
    pub rates: (f64, f64),
}

/// A line of the menu.
#[derive(Debug, PartialEq)]
enum Line {
    Title(String),
    Net(WifiNet),
    Note(String),
    Separator,
    Location,
    Settings,
}

/// The menu's lines, with at most `most` networks.
fn lines(m: &NetMenu, net: Net, most: usize) -> Vec<Line> {
    let title = match (&m.joining, &m.error, net) {
        (Some(_), ..) => tr("Working on it…").to_string(),
        (_, Some(e), _) => tr(e).to_string(),
        (_, _, Net::Offline) => tr("Not connected").to_string(),
        (_, _, Net::LocalWired) => format!("{}   {}", tr("Wired"), tr("No internet")),
        (_, _, Net::LocalWifi(_)) => format!("{}   {}", tr("Wi-Fi"), tr("No internet")),
        (_, _, Net::Wired) => format!("{}   {}", tr("Wired"), speed_text(m.rates)),
        (_, _, Net::Wifi(_)) => format!("{}   {}", tr("Wi-Fi"), speed_text(m.rates)),
    };
    let mut out = vec![Line::Title(title)];
    match &m.nets {
        None => out.push(Line::Note(tr("Looking… Windows may ask for your location first").into())),
        Some(Ok(nets)) if nets.is_empty() => out.push(Line::Note(tr("No networks found").into())),
        Some(Ok(nets)) => out.extend(nets.iter().take(most).cloned().map(Line::Net)),
        Some(Err(e)) => {
            out.push(Line::Note(tr(e).into()));
            if e == LOCATION_OFF {
                out.push(Line::Location);
            }
        }
    }
    out.extend([Line::Separator, Line::Settings]);
    out
}

fn item(l: Line) -> MenuItem {
    match l {
        Line::Title(t) => MenuItem::header(t),
        Line::Net(n) => {
            let bars = WIFI_BARS[usize::from(n.bars.min(4))];
            MenuItem::item(n.ssid.clone(), Some(bars), None, n.connected, MenuCmd::JoinWifi(n.clone())).locked(n.secure)
        }
        Line::Note(t) => MenuItem::note(t),
        Line::Separator => MenuItem::separator(),
        Line::Location => MenuItem::item(tr("Location").into(), Some(GLYPH_LOCATION), None, false, MenuCmd::Page(LOCATION_PAGE)),
        Line::Settings => MenuItem::item(tr("More Wi-Fi settings").into(), Some(GLYPH_SETTINGS), None, false, MenuCmd::Page(WIFI_PAGE)),
    }
}

/// How many networks fit into a menu `room` DIP high.
fn fitting(room: f32) -> usize {
    let rest = 2.0 * PAD + MENU_HEADER_H + MENU_SEP_H + MENU_ROW_H;
    (((room - rest) / MENU_ROW_H).max(1.0) as usize).min(MAX_NETS)
}

/// `new` with the networks that were there before in their old order, so a
/// row doesn't move away under the pointer just before a click.
fn in_old_order(old: &[WifiNet], mut new: Vec<WifiNet>) -> Vec<WifiNet> {
    let place = |n: &WifiNet| old.iter().position(|o| o.ssid == n.ssid && o.secure == n.secure).unwrap_or(old.len());
    new.sort_by_key(|n| (!n.connected, place(n)));
    new
}

/// The networks around, or what to say instead.
fn read(w: &Wifi) -> Result<Vec<WifiNet>, String> {
    let got = w.networks();
    let may_be_off = match &got {
        Ok(nets) => nets.is_empty(),
        Err(e) => e != LOCATION_OFF,
    };
    if may_be_off && Radios::new().states().0 == Some(false) { Err(k!("Wi-Fi is off").into()) } else { got }
}

/// Reads the list; with `scan` once more when Windows has looked around.
fn look(tx: EventSender, scan: bool) {
    crate::net::spawn("dock-wifi", move || {
        let say = |n| tx.send(AppEvent::DockWifi(n));
        let Some(w) = Wifi::open() else { return say(News::Adapter(false)) };
        say(News::Adapter(true));
        if scan {
            w.scan();
        }
        say(News::Nets(read(&w)));
        if scan {
            std::thread::sleep(SCAN);
            say(News::Nets(read(&w)));
        }
    });
}

fn join(tx: EventSender, net: WifiNet) {
    crate::net::spawn("dock-wifi-join", move || {
        let say = |n| tx.send(AppEvent::DockWifi(n));
        let Some(w) = Wifi::open() else { return say(News::Adapter(false)) };
        let done = w.connect(&net).and_then(|()| wait_for(&w, &net));
        if matches!(&done, Err(e) if e == NEEDS_PASSWORD) {
            crate::controls::system::open("ms-availablenetworks:");
        }
        say(News::Nets(read(&w)));
        say(News::Joined(net.ssid, done.err()));
    });
}

/// Windows says yes before it has joined: a wrong password shows only here.
fn wait_for(w: &Wifi, net: &WifiNet) -> Result<(), String> {
    for _ in 0..JOIN_LOOKS {
        std::thread::sleep(Duration::from_secs(1));
        if w.networks().is_ok_and(|l| l.iter().any(|n| n.connected && n.ssid == net.ssid && n.secure == net.secure)) {
            return Ok(());
        }
    }
    Err(trf("Windows couldn't join {}", &[&net.ssid]))
}

impl Host {
    /// A click on the network button: the networks, or on a PC without Wi-Fi
    /// only the speed.
    pub(super) fn click_net(&mut self, i: usize) {
        if self.stop_speed_tip() {
            return;
        }
        if self.net_menu.adapter || matches!(self.net, Net::Wifi(_) | Net::LocalWifi(_)) {
            self.toggle_net_menu(i);
            if !self.net_menu_open() {
                return;
            }
        } else {
            self.net_menu.waiting = Some(i);
        }
        look(self.tx.clone(), true);
    }

    pub(super) fn net_menu_open(&self) -> bool {
        self.flyout.as_ref().is_some_and(|f| f.flyout.kind == FlyoutKind::Menu(MenuOf::Network))
    }

    fn toggle_net_menu(&mut self, i: usize) {
        let Some(anchor) = self.bars.get(i).and_then(|b| b.part_on_screen(BarHit::Net)) else { return };
        self.net_menu.error = None;
        self.net_menu.rates = (0.0, 0.0);
        let items = self.net_items(i);
        self.toggle_menu(i, MenuOf::Network, items, Some(anchor), WIDTH);
        if self.net_menu_open() {
            self.tip.hide();
            self.start_speed(i, true);
        }
    }

    fn net_items(&self, i: usize) -> Vec<MenuItem> {
        let most = self.bars.get(i).and_then(|b| {
            let anchor = b.part_on_screen(BarHit::Net)?;
            Some(fitting(flyout::menu_max_height(anchor, b.monitor.rect, b.monitor.scale, self.side)))
        });
        lines(&self.net_menu, self.net, most.unwrap_or(MAX_NETS)).into_iter().map(item).collect()
    }

    /// Shows what has changed in the menu, if it is open.
    pub(super) fn refresh_net_menu(&mut self) {
        if !self.net_menu_open() {
            return;
        }
        let Some(i) = self.flyout.as_ref().map(|f| f.bar) else { return };
        let items = self.net_items(i);
        self.change_menu(items);
    }

    /// The connection changed: the open menu asks which network it is now.
    pub(super) fn reread_net_menu(&self) {
        if self.net_menu_open() {
            look(self.tx.clone(), false);
        }
    }

    /// A click on a network. The menu stays and says how it goes.
    pub(super) fn join_wifi(&mut self, net: WifiNet) {
        if net.connected {
            return self.close_flyout();
        }
        self.net_menu.joining = Some(net.ssid.clone());
        self.net_menu.error = None;
        self.refresh_net_menu();
        join(self.tx.clone(), net);
    }

    pub(super) fn on_wifi_news(&mut self, news: News) {
        let m = &mut self.net_menu;
        match news {
            News::Adapter(true) => {
                m.adapter = true;
                if let Some(i) = m.waiting.take() {
                    self.toggle_net_menu(i);
                }
            }
            News::Adapter(false) => {
                let mut bar = m.waiting.take();
                *m = NetMenu::default();
                if self.net_menu_open() {
                    bar = self.flyout.as_ref().map(|f| f.bar);
                    self.close_flyout();
                }
                if let Some(i) = bar.filter(|i| *i < self.bars.len()) {
                    self.show_speed_tip(i);
                }
            }
            News::Nets(got) => {
                let old = match m.nets.take() {
                    Some(Ok(old)) => old,
                    _ => Vec::new(),
                };
                m.nets = Some(got.map(|new| in_old_order(&old, new)));
                self.refresh_net_menu();
            }
            // Another one may have been clicked meanwhile.
            News::Joined(ssid, error) if m.joining.as_ref() == Some(&ssid) => {
                m.joining = None;
                m.error = error;
                self.refresh_net_menu();
            }
            News::Joined(..) => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn net(ssid: &str, bars: u8, secure: bool, connected: bool) -> WifiNet {
        WifiNet { ssid: ssid.into(), bars, secure, connected }
    }

    fn some() -> Vec<WifiNet> {
        vec![net("Home", 4, true, true), net("Cafe", 3, false, false), net("Library", 2, true, false)]
    }

    fn menu(nets: Option<Result<Vec<WifiNet>, String>>) -> NetMenu {
        NetMenu { nets, rates: (1_550_000.0, 1_250.0), ..NetMenu::default() }
    }

    #[test]
    fn the_menu_lists_the_networks_below_the_speed() {
        let got = lines(&menu(Some(Ok(some()))), Net::Wifi(Some(4)), 2);
        let title = Line::Title("Wi-Fi   \u{2193} 12.4 Mbps   \u{2191} 10 Kbps".into());
        assert_eq!(got, [title, Line::Net(some()[0].clone()), Line::Net(some()[1].clone()), Line::Separator, Line::Settings]);
    }

    #[test]
    fn without_a_list_the_menu_says_why() {
        let note = |m: &NetMenu| lines(m, Net::Offline, 8);
        assert!(matches!(note(&menu(None))[1], Line::Note(ref t) if t.starts_with("Looking")));
        assert_eq!(note(&menu(Some(Ok(Vec::new()))))[1], Line::Note("No networks found".into()));
        assert_eq!(note(&menu(Some(Err("Wi-Fi is off".into()))))[1..], [Line::Note("Wi-Fi is off".into()), Line::Separator, Line::Settings]);
        assert_eq!(note(&menu(Some(Err(LOCATION_OFF.into()))))[2], Line::Location, "a way to turn it on");
    }

    #[test]
    fn joining_and_its_failure_take_the_place_of_the_speed() {
        let title = |m: &NetMenu| lines(m, Net::Offline, 8).remove(0);
        let mut m = menu(Some(Ok(some())));
        assert_eq!(title(&m), Line::Title("Not connected".into()));
        assert_eq!(lines(&m, Net::LocalWifi(Some(4)), 8).remove(0), Line::Title("Wi-Fi   No internet".into()));
        m.error = Some("Windows couldn't join Cafe".into());
        assert_eq!(title(&m), Line::Title("Windows couldn't join Cafe".into()));
        m.joining = Some("Library".into());
        assert_eq!(title(&m), Line::Title("Working on it…".into()));
    }

    #[test]
    fn networks_keep_their_place_while_the_menu_is_open() {
        let new = vec![net("Library", 4, true, false), net("Attic", 4, true, false), net("Cafe", 1, false, false), net("Home", 4, true, false)];
        let names = |l: Vec<WifiNet>| l.into_iter().map(|n| n.ssid).collect::<Vec<_>>();
        assert_eq!(names(in_old_order(&some(), new.clone())), ["Home", "Cafe", "Library", "Attic"]);
        assert_eq!(names(in_old_order(&[], new.clone())), ["Library", "Attic", "Cafe", "Home"], "the first list as it comes");
        let joined = new.into_iter().map(|n| WifiNet { connected: n.ssid == "Library", ..n }).collect();
        assert_eq!(names(in_old_order(&some(), joined)), ["Library", "Home", "Cafe", "Attic"], "the joined one comes first");
    }

    #[test]
    fn a_low_screen_gets_fewer_networks_but_at_least_one() {
        assert_eq!(fitting(1000.0), MAX_NETS);
        assert_eq!(fitting(200.0), 3);
        assert_eq!(fitting(50.0), 1);
    }

    /// The menu as it looks, with invented networks.
    #[test]
    #[ignore = "pictures to look at"]
    fn picture_network_menu() {
        let many = (1..=6).map(|i| net(&format!("A network with quite a long name {i}"), 4, true, false));
        let busy = NetMenu { joining: Some("Cafe".into()), ..menu(Some(Ok(some()))) };
        for (name, m, on) in [
            ("net-menu", menu(Some(Ok(some()))), Net::Wifi(Some(4))),
            ("net-menu-long", menu(Some(Ok(some().into_iter().chain(many).collect()))), Net::Wired),
            ("net-menu-joining", busy, Net::Wifi(Some(4))),
            ("net-menu-looking", menu(None), Net::Offline),
            ("net-menu-location", menu(Some(Err(LOCATION_OFF.into()))), Net::Wifi(Some(4))),
        ] {
            let items: Vec<MenuItem> = lines(&m, on, MAX_NETS).into_iter().map(item).collect();
            super::super::buttons::menu_shot(name, &items, WIDTH);
        }
    }
}
