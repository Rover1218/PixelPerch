//! Network status for the dock's Wi-Fi/Ethernet icon: event-driven via
//! `NetworkInformation::NetworkStatusChanged` (zero polling) and always read
//! off the UI thread.

use windows::Networking::Connectivity::{ConnectionProfile, NetworkConnectivityLevel, NetworkInformation, NetworkStatusChangedEventHandler};

use crate::controls::radios;
use crate::events::{AppEvent, EventSender};
use crate::log;
use crate::net;

/// Icon shown on the dock's network cell.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum NetIcon {
    /// Wi-Fi signal strength (0..=4 bars).
    Wifi(u8),
    Ethernet,
    Airplane,
    Offline,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NetStatus {
    pub icon: NetIcon,
    pub internet: bool,
    pub label: String,
}

impl Default for NetStatus {
    fn default() -> Self {
        Self { icon: NetIcon::Offline, internet: false, label: "No internet access".into() }
    }
}

/// Pure status builder from connection facts.
pub fn build_status(airplane: bool, wlan: Option<(String, u8, bool)>, ethernet: Option<(String, bool)>) -> NetStatus {
    let wifi_of =
        |ssid: String, bars: u8, internet: bool| NetStatus { icon: NetIcon::Wifi(bars.min(4)), internet, label: if ssid.is_empty() { "Wi-Fi".to_string() } else { ssid } };
    let eth_of = |name: String, internet: bool| NetStatus { icon: NetIcon::Ethernet, internet, label: if name.is_empty() { "Ethernet".to_string() } else { name } };
    if let Some((ssid, bars, true)) = wlan {
        return wifi_of(ssid, bars, true);
    }
    if let Some((name, true)) = ethernet {
        return eth_of(name, true);
    }
    if let Some((ssid, bars, internet)) = wlan {
        return wifi_of(ssid, bars, internet);
    }
    if let Some((name, internet)) = ethernet {
        return eth_of(name, internet);
    }
    if airplane {
        return NetStatus { icon: NetIcon::Airplane, internet: false, label: "Airplane mode".into() };
    }
    NetStatus::default()
}

/// Promotes `internet` to true when an active VPN/tunnel (`other`) carries internet
/// over the underlying Wi-Fi or Ethernet link.
pub fn merge_vpn_internet(
    wlan: Option<(String, u8, bool)>,
    ethernet: Option<(String, bool)>,
    other: Option<(String, bool)>,
) -> (Option<(String, u8, bool)>, Option<(String, bool)>) {
    let other_internet = other.as_ref().is_some_and(|(_, internet)| *internet);
    let wlan = wlan.map(|(n, b, i)| (n, b, i || other_internet));
    let ethernet = ethernet.map(|(n, i)| (n, i || other_internet)).or(other);
    (wlan, ethernet)
}

/// Tooltip text matching Windows' network icon tooltip.
pub fn net_tooltip(s: &NetStatus) -> String {
    match s.icon {
        NetIcon::Wifi(_) | NetIcon::Ethernet => {
            let sub = if s.internet { "Internet access" } else { "No internet" };
            format!("{}\n{sub}", s.label)
        }
        NetIcon::Airplane => "Airplane mode".into(),
        NetIcon::Offline => "Not connected\nNo internet access".into(),
    }
}

fn profile_info(p: &ConnectionProfile) -> Option<(bool, bool, String, u8, bool)> {
    let level = p.GetNetworkConnectivityLevel().ok()?;
    if level == NetworkConnectivityLevel::None {
        return None;
    }
    let internet = level == NetworkConnectivityLevel::InternetAccess;
    let wlan = p.IsWlanConnectionProfile().ok().unwrap_or(false);
    let is_eth = !wlan && p.NetworkAdapter().and_then(|a| a.IanaInterfaceType()).ok() == Some(6);
    let name = p.ProfileName().ok().map(|s| s.to_string_lossy()).unwrap_or_default();
    let bars = if wlan { p.GetSignalBars().ok().and_then(|r| r.Value().ok()).unwrap_or(4).min(4) } else { 0 };
    Some((wlan, is_eth, name, bars, internet))
}

/// Reads the current network status from Windows (run off the UI thread).
pub fn read_status() -> NetStatus {
    let airplane = radios::airplane() == Some(true);
    let mut wlan = None;
    let mut ethernet = None;
    let mut other = None;

    let check = |p: &ConnectionProfile, wlan: &mut Option<(String, u8, bool)>, ethernet: &mut Option<(String, bool)>, other: &mut Option<(String, bool)>| {
        let Some((is_wlan, is_eth, name, bars, internet)) = profile_info(p) else { return };
        if is_wlan {
            if wlan.is_none() || internet {
                *wlan = Some((name, bars, internet));
            }
        } else if is_eth {
            if ethernet.is_none() || internet {
                *ethernet = Some((name, internet));
            }
        } else if other.is_none() || internet {
            *other = Some((name, internet));
        }
    };

    if let Ok(p) = NetworkInformation::GetInternetConnectionProfile() {
        check(&p, &mut wlan, &mut ethernet, &mut other);
    }
    if wlan.as_ref().is_none_or(|w| !w.2)
        && ethernet.as_ref().is_none_or(|e| !e.1)
        && let Ok(list) = NetworkInformation::GetConnectionProfiles()
    {
        for p in list {
            check(&p, &mut wlan, &mut ethernet, &mut other);
        }
    }
    let (wlan, ethernet) = merge_vpn_internet(wlan, ethernet, other);
    build_status(airplane, wlan, ethernet)
}

/// Triggers a non-blocking network status refresh on a background thread.
pub fn refresh_async(tx: EventSender) {
    net::spawn("dock-net", move || {
        tx.send(AppEvent::NetStatus(read_status()));
    });
}

/// Subscribes to Windows network connectivity changes; unsubscribes on drop.
pub struct NetWatch {
    token: Option<i64>,
}

impl NetWatch {
    pub fn start(tx: EventSender) -> NetWatch {
        refresh_async(tx.clone());
        let handler = NetworkStatusChangedEventHandler::new(move |_| {
            refresh_async(tx.clone());
            Ok(())
        });
        let token = match NetworkInformation::NetworkStatusChanged(&handler) {
            Ok(t) => Some(t),
            Err(e) => {
                log::debug(&format!("taskbar net watch failed: {e}"));
                None
            }
        };
        NetWatch { token }
    }
}

impl Drop for NetWatch {
    fn drop(&mut self) {
        if let Some(t) = self.token.take() {
            let _ = NetworkInformation::RemoveNetworkStatusChanged(t);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn network_status_prefers_connected_wifi_or_ethernet_over_offline() {
        let wifi = build_status(false, Some(("Home".into(), 3, true)), None);
        assert_eq!(wifi.icon, NetIcon::Wifi(3));
        assert!(wifi.internet);
        assert_eq!(net_tooltip(&wifi), "Home\nInternet access");

        let eth = build_status(false, None, Some(("Network 2".into(), false)));
        assert_eq!(eth.icon, NetIcon::Ethernet);
        assert_eq!(net_tooltip(&eth), "Network 2\nNo internet");

        let air = build_status(true, None, None);
        assert_eq!(air.icon, NetIcon::Airplane);
        assert_eq!(net_tooltip(&air), "Airplane mode");

        let off = build_status(false, None, None);
        assert_eq!(off.icon, NetIcon::Offline);
        assert_eq!(net_tooltip(&off), "Not connected\nNo internet access");
    }

    #[test]
    fn bars_are_clamped_to_four() {
        assert_eq!(build_status(false, Some((String::new(), 9, true)), None).icon, NetIcon::Wifi(4));
    }

    #[test]
    fn internet_access_beats_local_only_and_vpn_keeps_wifi_online() {
        // Local-only Wi-Fi yields to active Ethernet with internet.
        let got = build_status(false, Some(("LocalWifi".into(), 4, false)), Some(("Ethernet".into(), true)));
        assert_eq!(got.icon, NetIcon::Ethernet);
        assert!(got.internet);

        // Active VPN/tunnel (`other`) over Wi-Fi keeps the Wi-Fi icon marked online.
        let (w, e) = merge_vpn_internet(Some(("Home".into(), 3, false)), None, Some(("WireGuard".into(), true)));
        let vpn = build_status(false, w, e);
        assert_eq!(vpn.icon, NetIcon::Wifi(3));
        assert!(vpn.internet);
        assert_eq!(vpn.label, "Home");
    }
}
