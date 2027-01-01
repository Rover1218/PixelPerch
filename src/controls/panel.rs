//! The Quick Controls tab, laid out like Windows' quick settings: volume
//! (with the output device) and brightness on the left, two pages of
//! tiles on the right, battery and a settings button underneath. The work
//! runs on a service thread that exists only while the tab is open.

use windows::Win32::System::SystemInformation::GetTickCount64;

use super::access::AccessItem;
use super::bluetooth;
use super::display::{Contrast, Screen};
use super::project::{self, ProjectMode};
use super::service::{ControlAction, ControlsState, DetailKind, Service};
use super::system::KEYS_CAST;
use super::wifi::LOCATION_OFF;
use crate::i18n::{tr, trf};
use crate::config::{Rgba, Theme};
use crate::events::AppEvent;
use crate::layout::RectF;
use crate::panels::{Ctx, Panel, PanelId};
use crate::ui::hit::{Action, HitRegion};
use crate::ui::painter::{Align, Painter, TextStyle};
use crate::ui::touch;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Slider {
    Volume,
    Brightness,
    /// In the brightness slider's place.
    Contrast,
    /// The level of the app in that row of the apps list.
    App(usize),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum TileId {
    Wifi,
    Bluetooth,
    Airplane,
    Accessibility,
    EnergySaver,
    LiveCaptions,
    NightLight,
    Hotspot,
    Nearby,
    Cast,
    Project,
    Mic,
}

#[derive(Clone, Debug, PartialEq)]
pub enum CtlAction {
    /// A slider's region; dragging it reports `Slide`.
    Slider(Slider),
    /// Dragged to a fraction; `true` when released.
    Slide(Slider, f32, bool),
    SpeakerMute,
    /// The brightness card's screen chip: the next screen.
    SwitchScreen,
    /// The brightness card's round button: brightness or contrast.
    SwitchLight,
    /// Its chain: the slider changes the brightness and the contrast at once.
    LinkLight,
    ShowOutputs,
    PickOutput(usize),
    /// Opens or closes the list of apps with their own levels.
    ShowApps,
    /// Mutes or unmutes one app in the per-app volume list.
    AppMute(usize),
    /// The tile's switch.
    Toggle(TileId),
    /// The tile's › part, or a tile that opens something.
    More(TileId),
    Page(usize),
    Settings,
    /// Back from an in-island page to the tiles.
    Back,
    Rescan,
    /// The page's "More … settings" link.
    MoreSettings,
    /// The button under an empty page's text (see `detail_help`).
    Help,
    WifiRow(usize),
    BtRow(usize),
    AccessRow(AccessItem),
    ProjectRow(ProjectMode),
    CastRow,
}

/// What sits at the right end of a page row.
#[derive(Clone, Debug, PartialEq)]
pub enum RowControl {
    None,
    Switch(bool),
    Button(&'static str),
}

/// One row of an in-island page (a network, a device, a switch).
#[derive(Clone, Debug, PartialEq)]
pub struct DetailRow {
    pub glyph: char,
    pub title: String,
    pub sub: Option<String>,
    /// Highlighted like Windows' connected or current row.
    pub selected: bool,
    pub control: RowControl,
    pub action: Option<CtlAction>,
}

pub(crate) const WIFI_BARS: [char; 5] = ['\u{E871}', '\u{E872}', '\u{E873}', '\u{E874}', '\u{E701}'];

fn row(glyph: char, title: &str, sub: Option<String>, selected: bool, control: RowControl, action: Option<CtlAction>) -> DetailRow {
    DetailRow { glyph, title: title.to_string(), sub, selected, control, action }
}

fn wifi_rows(st: &ControlsState, pending: Option<&str>) -> Vec<DetailRow> {
    st.networks
        .iter()
        .enumerate()
        .map(|(i, n)| {
            let sub = match (pending == Some(n.ssid.as_str()), n.connected, n.secure) {
                (true, _, _) => tr("Working on it…"),
                (_, true, true) => tr("Connected, secured"),
                (_, true, false) => tr("Connected"),
                (_, false, true) => tr("Secured"),
                (_, false, false) => tr("Open network"),
            };
            let button = if n.connected { tr("Disconnect") } else { tr("Connect") };
            let glyph = WIFI_BARS[usize::from(n.bars.min(4))];
            row(glyph, &n.ssid, Some(sub.into()), n.connected, RowControl::Button(button), Some(CtlAction::WifiRow(i)))
        })
        .collect()
}

fn bt_rows(st: &ControlsState, pending: Option<&str>) -> Vec<DetailRow> {
    st.bt_devices
        .iter()
        .enumerate()
        .map(|(i, d)| {
            // The connected device's battery, when it says.
            let battery = st.bt_connected.as_ref().filter(|(name, _)| d.connected && *name == d.name).and_then(|(_, pct)| *pct);
            let sub = if pending == Some(d.address.as_str()) {
                tr("Working on it…").to_string()
            } else if let Some(pct) = battery {
                format!("{} \u{00B7} {pct}%", tr("Connected"))
            } else if d.connected {
                tr("Connected").to_string()
            } else {
                tr("Paired").to_string()
            };
            let glyph = if d.audio { '\u{E7F6}' } else { '\u{E702}' };
            let (control, action) = if d.audio {
                (RowControl::Button(if d.connected { tr("Disconnect") } else { tr("Connect") }), Some(CtlAction::BtRow(i)))
            } else {
                (RowControl::None, None)
            };
            row(glyph, &d.name, Some(sub), d.connected, control, action)
        })
        .collect()
}

fn access_rows(st: &ControlsState) -> Vec<DetailRow> {
    let a = &st.access;
    [
        (AccessItem::Magnifier, '\u{E71E}', tr("Magnifier"), a.magnifier),
        (AccessItem::ColorFilters, '\u{E790}', tr("Color filters"), a.color_filters),
        (AccessItem::Narrator, '\u{ED1E}', tr("Narrator"), a.narrator),
        (AccessItem::MonoAudio, '\u{E767}', tr("Mono audio"), a.mono_audio),
        (AccessItem::LiveCaptions, '\u{ED1E}', tr("Live captions"), a.live_captions),
        (AccessItem::StickyKeys, '\u{E765}', tr("Sticky keys"), a.sticky_keys),
        (AccessItem::VoiceAccess, '\u{E720}', tr("Voice access"), a.voice_access),
    ]
    .into_iter()
    .filter_map(|(item, glyph, title, on)| {
        let on = on?;
        Some(row(glyph, title, None, false, RowControl::Switch(on), Some(CtlAction::AccessRow(item))))
    })
    .collect()
}

fn project_rows(st: &ControlsState) -> Vec<DetailRow> {
    project::ALL
        .into_iter()
        .map(|m| {
            let glyph = match m {
                ProjectMode::PcOnly => '\u{E7F8}',
                ProjectMode::Duplicate => '\u{EBC6}',
                ProjectMode::Extend => '\u{E7F4}',
                ProjectMode::SecondOnly => '\u{E7F4}',
            };
            row(glyph, project::label(m), None, st.project == Some(m), RowControl::None, Some(CtlAction::ProjectRow(m)))
        })
        .collect()
}

fn cast_rows(st: &ControlsState) -> Vec<DetailRow> {
    st.cast_targets.iter().map(|n| row('\u{EC15}', n, None, false, RowControl::None, Some(CtlAction::CastRow))).collect()
}

/// The rows of an in-island page for the current state.
pub fn detail_rows(kind: DetailKind, st: &ControlsState, pending: Option<&str>) -> Vec<DetailRow> {
    match kind {
        DetailKind::Wifi => wifi_rows(st, pending),
        DetailKind::Bluetooth => bt_rows(st, pending),
        DetailKind::Accessibility => access_rows(st),
        DetailKind::Project => project_rows(st),
        DetailKind::Cast => cast_rows(st),
    }
}

fn detail_title(kind: DetailKind) -> &'static str {
    match kind {
        DetailKind::Wifi => tr("Wi-Fi"),
        DetailKind::Bluetooth => tr("Bluetooth"),
        DetailKind::Accessibility => tr("Accessibility"),
        DetailKind::Project => tr("Project"),
        DetailKind::Cast => tr("Cast"),
    }
}

/// (link text, Windows page) for the page's footer.
fn detail_link(kind: DetailKind) -> (&'static str, &'static str) {
    match kind {
        DetailKind::Wifi => (tr("More Wi-Fi settings"), "ms-settings:network-wifi"),
        DetailKind::Bluetooth => (tr("More Bluetooth settings"), "ms-settings:bluetooth"),
        DetailKind::Accessibility => (tr("More accessibility settings"), "ms-settings:easeofaccess"),
        DetailKind::Project | DetailKind::Cast => (tr("More display settings"), "ms-settings:display"),
    }
}

/// What the page says when it has no rows.
fn detail_empty(kind: DetailKind, st: &ControlsState) -> &'static str {
    match kind {
        DetailKind::Bluetooth if !st.list_ready && st.list_slow => {
            tr("Windows hasn't found your Bluetooth devices. If its own Bluetooth page keeps searching too, Windows can look for the problem.")
        }
        DetailKind::Wifi if !st.list_ready => tr("Looking… Windows may ask for your location first"),
        _ if !st.list_ready => tr("Looking…"),
        DetailKind::Wifi if st.wifi == Some(false) => tr("Wi-Fi is off"),
        DetailKind::Wifi if location_off(kind, st) => tr(LOCATION_OFF),
        DetailKind::Wifi => tr("No networks found"),
        DetailKind::Bluetooth if st.bluetooth == Some(false) => tr("Bluetooth is off"),
        DetailKind::Bluetooth => tr("No paired devices"),
        DetailKind::Cast => tr("No wireless displays found"),
        DetailKind::Accessibility | DetailKind::Project => tr("Not available"),
    }
}

/// The Wi-Fi page is empty because Windows keeps the networks from it, not
/// because there are none.
fn location_off(kind: DetailKind, st: &ControlsState) -> bool {
    let empty = st.list_ready && st.wifi != Some(false) && st.networks.is_empty();
    kind == DetailKind::Wifi && empty && st.error.as_deref() == Some(LOCATION_OFF)
}

/// Where apps are allowed to know the location.
const LOCATION_PAGE: &str = "ms-settings:privacy-location";

/// Windows' troubleshooters, offered when Windows itself is stuck.
const TROUBLESHOOT: &str = "ms-settings:troubleshoot";

/// A button under the empty page's text: (label, Windows page).
fn detail_help(kind: DetailKind, st: &ControlsState) -> Option<(&'static str, &'static str)> {
    if location_off(kind, st) {
        return Some((tr("Location"), LOCATION_PAGE));
    }
    (kind == DetailKind::Bluetooth && !st.list_ready && st.list_slow).then_some((tr("Troubleshoot"), TROUBLESHOOT))
}

fn detail_kind_of(id: TileId) -> Option<DetailKind> {
    Some(match id {
        TileId::Wifi => DetailKind::Wifi,
        TileId::Bluetooth => DetailKind::Bluetooth,
        TileId::Accessibility => DetailKind::Accessibility,
        TileId::Project => DetailKind::Project,
        TileId::Cast => DetailKind::Cast,
        _ => return None,
    })
}

/// How a tile looks: on (accent), off, or not on this PC (greyed).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum TileState {
    On,
    Off,
    Missing,
}

/// What clicking a tile does.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum TileKind {
    /// The whole tile switches.
    Switch,
    /// Left part switches, › opens more (Wi-Fi, Bluetooth).
    Split,
    /// Opens something; `true` draws a ›.
    Open(bool),
}

#[derive(Clone, Debug, PartialEq)]
pub struct TileSpec {
    pub id: TileId,
    pub glyph: char,
    pub label: String,
    /// Trailing text pinned on the right when `label` is trimmed (e.g. battery %).
    pub suffix: Option<String>,
    pub state: TileState,
    pub kind: TileKind,
}

pub const TILES_PER_PAGE: usize = 6;
/// Slider updates go out at most this often while dragging (~30 Hz).
const SEND_EVERY_MS: u64 = 33;
const GAP: f32 = 8.0;
/// The round button or icon at the top of the volume and brightness cards.
const CARD_ICON: f32 = 26.0;
const CARD_GLYPH: f32 = 12.0;
const CARD_PAD: f32 = 8.0;
/// Between the rows inside those cards.
const ROW_GAP: f32 = 5.0;
const BAR_H: f32 = 16.0;
const CHIP_H: f32 = 24.0;
/// The volume card's contents: icon and heading, slider, then the output.
const VOLUME_CARD_H: f32 = CARD_PAD + CARD_ICON + ROW_GAP + BAR_H + ROW_GAP + CHIP_H + CARD_PAD;
/// The same with little under the output, for an island a bit lower.
const VOLUME_CARD_LOW_H: f32 = VOLUME_CARD_H - 6.0;
/// The brightness card's: icon and heading over its slider.
const BRIGHTNESS_BODY_H: f32 = CARD_ICON + ROW_GAP + BAR_H;
/// The least the brightness card needs, drawn close together (see `spread`).
const BRIGHTNESS_MIN_H: f32 = CARD_ICON + BAR_H + 9.0;
const CARD_RADIUS: f32 = 14.0;
const TILE_RADIUS: f32 = 10.0;
const LABEL_H: f32 = 20.0;
/// A quick tile's button is never taller than this, so a big island keeps
/// short, wide buttons like Windows' quick settings (#57).
const TILE_BTN_MAX_H: f32 = 48.0;
/// Between the two rows of tiles (the label sits under each button).
const TILE_ROW_GAP: f32 = 6.0;
const FOOT_H: f32 = 22.0;
/// The button under an empty page's text.
const HELP_W: f32 = 120.0;
const HELP_H: f32 = 28.0;
const DOTS_W: f32 = 14.0;
const ROW_H: f32 = 28.0;
const OUTPUT_ROW_H: f32 = 25.0;
const OUTPUT_GAP: f32 = 2.0;
/// An app's row in the apps list: its name over its slider.
const APP_ROW_H: f32 = 38.0;
/// The button beside the output chip that opens the apps list.
const APPS_BTN: f32 = 28.0;
const DETAIL_ROW_H: f32 = 42.0;
const HEAD_H: f32 = 30.0;
const WHEEL_STEP: f32 = 42.0;
const DANGER: Rgba = Rgba(0xFF, 0x45, 0x3A, 0xFF);
const ON_ICON: Rgba = Rgba(0x10, 0x10, 0x12, 0xFF);
const GLYPH_MUTE: char = '\u{E74F}';
const GLYPH_VOLUME: [char; 4] = ['\u{E992}', '\u{E993}', '\u{E994}', '\u{E995}'];
const GLYPH_SUN: char = '\u{E706}';
const GLYPH_CONTRAST: char = '\u{E7A1}';
const GLYPH_LINK: char = '\u{E71B}';
const GLYPH_SWITCH: char = '\u{E8AB}';
/// The brightness card's screen chip.
const SCREEN_CHIP_W: f32 = 96.0;
const SCREEN_CHIP_H: f32 = 22.0;
/// Room for "100%" after the brightness slider.
const PERCENT_W: f32 = 42.0;
const LINK_BTN: f32 = 22.0;
const GLYPH_SPEAKERS: char = '\u{E7F5}';
const GLYPH_CHEVRON: char = '\u{E76C}';
const GLYPH_BACK: char = '\u{E72B}';
const GLYPH_APPS: char = '\u{E71D}';
const GLYPH_CHECK: char = '\u{E73E}';
const GLYPH_GEAR: char = '\u{E713}';
const GLYPH_REFRESH: char = '\u{E72C}';
const GLYPH_BATTERY_FULL: char = '\u{E83F}';
const GLYPH_BATTERY_0: u32 = 0xE850;
const GLYPH_CHARGING_0: u32 = 0xE85A;
const GLYPH_CHARGING_9: char = '\u{E83E}';
const GLYPH_CHARGING_FULL: char = '\u{EA93}';
/// A charging battery is green, as on a phone; darker on a light theme,
/// where the bright one would be faint.
const CHARGING: Rgba = Rgba(0x34, 0xC7, 0x59, 0xFF);
const CHARGING_ON_LIGHT: Rgba = Rgba(0x24, 0x8A, 0x3D, 0xFF);

/// Windows tells of each brightness late, one after the other: for this long
/// after a change made here, what it says may be an older step.
pub const LIGHT_ECHO_MS: u64 = 800;
/// The same for the volume, which it tells of much sooner.
const VOLUME_ECHO_MS: u64 = 250;

/// Wheel movement that makes one percent (a notch is 120).
const WHEEL_PER_PERCENT: i32 = 24;

/// The whole percents in `delta` and what was left over, and the new rest:
/// a touchpad sends many movements smaller than a percent.
fn wheel_percent(rest: i32, delta: i32) -> (i32, i32) {
    let all = rest + delta;
    (all / WHEEL_PER_PERCENT, all % WHEEL_PER_PERCENT)
}

/// Whether a slider value goes out now: always on release, otherwise at
/// most every `SEND_EVERY_MS`.
pub fn should_send(last: Option<u64>, now: u64, done: bool) -> bool {
    done || last.is_none_or(|t| now.saturating_sub(t) >= SEND_EVERY_MS)
}

/// A fresh state from the service, keeping the value under the pointer so a
/// slider being dragged doesn't jump back.
pub fn merged(mut incoming: ControlsState, dragging: Option<(Slider, f32)>) -> ControlsState {
    match dragging {
        Some((Slider::Volume, v)) => incoming.volume = incoming.volume.map(|(_, m)| (v, m)),
        Some((Slider::Brightness, v)) => incoming.brightness = incoming.brightness.map(|_| v),
        Some((Slider::Contrast, v)) => {
            if let Contrast::At(c) = &mut incoming.contrast {
                *c = v;
            }
        }
        Some((Slider::App(i), v)) => {
            if let Some(a) = incoming.apps.get_mut(i) {
                a.level = v;
            }
        }
        None => {}
    }
    incoming
}

fn switch(v: Option<bool>) -> TileState {
    match v {
        Some(true) => TileState::On,
        Some(false) => TileState::Off,
        None => TileState::Missing,
    }
}

/// The tiles in Windows' order (Microphone last), as the state shows them.
pub fn tiles(st: &ControlsState) -> Vec<TileSpec> {
    let t = |id, glyph, label: &str, state, kind| TileSpec { id, glyph, label: label.to_string(), suffix: None, state, kind };
    let wifi_label = st.wifi_name.as_deref().filter(|_| st.wifi == Some(true)).unwrap_or(tr("Wi-Fi"));
    let (bt_label, bt_suffix) = bluetooth::tile_label(st.bluetooth, st.bt_connected.as_ref(), tr("Bluetooth"));
    let mic = match st.mic_muted {
        Some(m) => switch(Some(!m)),
        None => TileState::Missing,
    };
    vec![
        t(TileId::Wifi, '\u{E701}', wifi_label, switch(st.wifi), TileKind::Split),
        TileSpec { id: TileId::Bluetooth, glyph: '\u{E702}', label: bt_label, suffix: bt_suffix, state: switch(st.bluetooth), kind: TileKind::Split },
        t(TileId::Airplane, '\u{E709}', tr("Airplane mode"), switch(st.airplane), TileKind::Switch),
        t(TileId::Accessibility, '\u{E776}', tr("Accessibility"), TileState::Off, TileKind::Open(true)),
        t(TileId::EnergySaver, '\u{EC0A}', tr("Energy saver"), switch(st.energy_saver), TileKind::Switch),
        t(TileId::LiveCaptions, '\u{ED1E}', tr("Live captions"), switch(Some(st.live_captions)), TileKind::Switch),
        t(TileId::NightLight, '\u{E708}', tr("Night light"), switch(st.night_light), TileKind::Switch),
        t(TileId::Hotspot, '\u{E704}', tr("Mobile hotspot"), switch(st.hotspot), TileKind::Switch),
        t(TileId::Nearby, '\u{E72D}', tr("Nearby sharing"), switch(st.nearby), TileKind::Switch),
        t(TileId::Cast, '\u{EC15}', tr("Cast"), TileState::Off, TileKind::Open(true)),
        t(TileId::Project, '\u{EBC6}', tr("Project"), TileState::Off, TileKind::Open(true)),
        t(TileId::Mic, if st.mic_muted == Some(true) { '\u{EC54}' } else { '\u{E720}' }, tr("Microphone"), mic, TileKind::Switch),
    ]
}

/// What this PC doesn't have goes to the end; the rest keeps its order.
fn present_first(mut all: Vec<TileSpec>) -> Vec<TileSpec> {
    all.sort_by_key(|t| t.state == TileState::Missing);
    all
}

/// The service call for flipping a tile, and the new value to show.
fn flip(st: &mut ControlsState, id: TileId) -> Option<ControlAction> {
    fn toggle(v: &mut Option<bool>) -> Option<bool> {
        let on = !(*v)?;
        *v = Some(on);
        Some(on)
    }
    Some(match id {
        TileId::Wifi => ControlAction::Wifi(toggle(&mut st.wifi)?),
        TileId::Bluetooth => ControlAction::Bluetooth(toggle(&mut st.bluetooth)?),
        TileId::Airplane => ControlAction::Airplane(toggle(&mut st.airplane)?),
        TileId::NightLight => ControlAction::NightLight(toggle(&mut st.night_light)?),
        TileId::Hotspot => ControlAction::Hotspot(toggle(&mut st.hotspot)?),
        TileId::Nearby => ControlAction::Nearby(toggle(&mut st.nearby)?),
        TileId::EnergySaver => ControlAction::EnergySaver(toggle(&mut st.energy_saver)?),
        TileId::Mic => ControlAction::MicMute(toggle(&mut st.mic_muted)?),
        TileId::LiveCaptions => {
            st.live_captions = !st.live_captions;
            ControlAction::LiveCaptions(st.live_captions)
        }
        TileId::Accessibility | TileId::Cast | TileId::Project => return None,
    })
}

fn percent(v: f32) -> String {
    format!("{}%", (v.clamp(0.0, 1.0) * 100.0).round() as i32)
}

pub(crate) fn volume_glyph(level: f32, muted: bool) -> char {
    if muted || level <= 0.0 {
        return GLYPH_MUTE;
    }
    GLYPH_VOLUME[((level * 3.0).ceil() as usize).min(3)]
}

pub(crate) fn battery_glyph(pct: u8, charging: bool) -> char {
    let tenth = ((f32::from(pct) / 10.0).round() as u32).min(10);
    let pick = |base: u32| char::from_u32(base + tenth).unwrap_or(GLYPH_BATTERY_FULL);
    match (charging, tenth) {
        (false, 10) => GLYPH_BATTERY_FULL,
        (false, _) => pick(GLYPH_BATTERY_0),
        (true, 10) => GLYPH_CHARGING_FULL,
        (true, 9) => GLYPH_CHARGING_9,
        (true, _) => pick(GLYPH_CHARGING_0),
    }
}

/// The battery icon's colour: green while it charges, else the text's.
pub(crate) fn battery_color(charging: bool, theme: &Theme) -> Rgba {
    let Rgba(r, g, b, _) = theme.text;
    // Dark text means a light theme.
    let on_light = 0.299 * f32::from(r) + 0.587 * f32::from(g) + 0.114 * f32::from(b) < 128.0;
    match (charging, on_light) {
        (false, _) => theme.text,
        (true, false) => CHARGING,
        (true, true) => CHARGING_ON_LIGHT,
    }
}

fn tick_ms() -> u64 {
    unsafe { GetTickCount64() }
}

fn fade(c: Rgba, a: u8) -> Rgba {
    Rgba(c.0, c.1, c.2, a)
}

fn pages(n: usize) -> usize {
    n.div_ceil(TILES_PER_PAGE).max(1)
}

pub struct ControlsPanel {
    service: Option<Service>,
    state: Option<ControlsState>,
    dragging: Option<(Slider, f32)>,
    last_send: Option<u64>,
    outputs_open: bool,
    outputs_scroll: f32,
    apps_open: bool,
    apps_scroll: f32,
    over_left: bool,
    left_end_x: f32,
    /// The volume and brightness cards as last drawn: the wheel over one
    /// turns its slider.
    cards: Vec<(Slider, RectF)>,
    /// The card under the pointer.
    over_card: Option<Slider>,
    /// Wheel movement too small for a whole percent yet.
    wheel_rest: i32,
    /// The brightness last asked for here, and when.
    asked_light: Option<(f32, u64)>,
    /// The volumes asked for here lately, and when.
    asked_volume: Vec<(f32, u64)>,
    /// The brightness card has the contrast's slider, where there can be one.
    contrast_shown: bool,
    /// What the service was told: the contrast follows the brightness.
    linked: bool,
    /// On the way to another screen or output, or just opened: the levels not
    /// known yet.
    switching: Vec<Slider>,
    page: usize,
    /// Where the pages are scrolled to while the wheel glides between them
    /// (DIP); none when the page is simply the one chosen.
    page_scroll: Option<f32>,
    detail: Option<DetailKind>,
    detail_scroll: f32,
    /// A network or device being connected (cleared by the next state).
    pending: Option<String>,
}

impl ControlsPanel {
    pub fn new() -> Self {
        ControlsPanel {
            service: None,
            state: None,
            dragging: None,
            last_send: None,
            outputs_open: false,
            outputs_scroll: 0.0,
            apps_open: false,
            apps_scroll: 0.0,
            over_left: false,
            left_end_x: 0.0,
            cards: Vec::new(),
            over_card: None,
            wheel_rest: 0,
            asked_light: None,
            asked_volume: Vec::new(),
            contrast_shown: false,
            linked: false,
            switching: Vec::new(),
            page: 0,
            page_scroll: None,
            detail: None,
            detail_scroll: 0.0,
            pending: None,
        }
    }

    fn act(&self, a: ControlAction) {
        if let Some(s) = &self.service {
            s.act(a);
        }
    }

    fn slide(&mut self, s: Slider, f: f32, done: bool) -> bool {
        let Some(st) = &mut self.state else { return false };
        let action = match s {
            Slider::Volume => match st.volume {
                Some((_, muted)) => {
                    st.volume = Some((f, muted && f <= 0.0));
                    ControlAction::Volume(f)
                }
                None => return false,
            },
            Slider::Brightness if st.brightness.is_none() => return false,
            Slider::Brightness => {
                st.brightness = Some(f);
                ControlAction::Brightness(f)
            }
            Slider::Contrast => {
                let Contrast::At(c) = &mut st.contrast else { return false };
                *c = f;
                ControlAction::Contrast(f)
            }
            Slider::App(i) => {
                let Some(a) = st.apps.get_mut(i) else { return false };
                (a.level, a.muted) = (f, a.muted && f <= 0.0);
                ControlAction::AppVolume(a.key.clone(), f)
            }
        };
        self.dragging = (!done).then_some((s, f));
        let now = tick_ms();
        if s == Slider::Brightness {
            // A drag on its way puts an end to what was asked for before.
            self.asked_light = done.then_some((f, now));
        }
        if should_send(self.last_send, now, done) {
            if s == Slider::Volume {
                self.asked_volume.retain(|(_, at)| now.saturating_sub(*at) < VOLUME_ECHO_MS);
                self.asked_volume.push((f, now));
            }
            self.act(action);
            self.last_send = if done { None } else { Some(now) };
        }
        true
    }

    /// The wheel over a slider's card: 5% a notch.
    fn wheel_slider(&mut self, s: Slider, delta: i32) -> bool {
        if self.switching.contains(&s) || self.dragging.is_some() {
            return false;
        }
        let level = self.state.as_ref().and_then(|st| match s {
            Slider::Volume => st.volume.map(|(v, _)| v),
            Slider::Brightness => st.brightness,
            Slider::Contrast => match st.contrast {
                Contrast::At(v) => Some(v),
                Contrast::Unasked | Contrast::Missing => None,
            },
            Slider::App(_) => None,
        });
        let Some(level) = level else { return false };
        let (percent, rest) = wheel_percent(self.wheel_rest, delta);
        self.wheel_rest = rest;
        if percent == 0 {
            return false;
        }
        let level = (level + percent as f32 / 100.0).clamp(0.0, 1.0);
        self.slide(s, level, true)
    }

    /// The brightness just after it was changed here, which stays whatever
    /// Windows says.
    fn held_light(&self, now: u64) -> Option<(Slider, f32)> {
        let light = self.asked_light.filter(|(_, at)| now.saturating_sub(*at) < LIGHT_ECHO_MS);
        light.map(|(v, _)| (Slider::Brightness, v))
    }

    /// The volume to show when Windows tells of `level`. One asked for here a
    /// moment ago stands for the newest: quick notches would otherwise count on
    /// from an older one and lose a step. Any other was changed elsewhere.
    fn heard_volume(&self, level: f32, now: u64) -> f32 {
        let ours = self.asked_volume.iter().any(|(v, at)| (v - level).abs() < 0.005 && now.saturating_sub(*at) < VOLUME_ECHO_MS);
        self.asked_volume.last().filter(|_| ours).map_or(level, |(v, _)| *v)
    }

    /// A fresh state from the service.
    fn take(&mut self, s: ControlsState) {
        self.switching.clear();
        // Another screen has a brightness of its own, and a change that failed
        // shows what the screen really has.
        if s.error.is_some() || self.state.as_ref().is_some_and(|old| old.screen != s.screen) {
            self.asked_light = None;
        }
        if s.error.is_some() {
            self.asked_volume.clear();
        }
        let light = self.held_light(tick_ms());
        self.state = Some(merged(merged(s, light), self.dragging));
    }

    fn pick_output(&mut self, i: usize) -> bool {
        self.outputs_open = false;
        let Some(st) = &mut self.state else { return true };
        let Some(id) = st.outputs.get(i).map(|o| o.id.clone()) else { return true };
        for (n, o) in st.outputs.iter_mut().enumerate() {
            o.default = n == i;
        }
        self.act(ControlAction::OutputDevice(id));
        self.switching.push(Slider::Volume);
        self.asked_volume.clear();
        true
    }

    fn draw_volume(&self, p: &mut Painter, r: RectF, st: &ControlsState, hits: &mut Vec<HitRegion>) {
        let theme = p.theme.clone();
        card(p, r);
        let (level, muted) = st.volume.unwrap_or((0.0, false));
        let has = st.volume.is_some();
        // Without room for the output's row, what is left stands halfway down.
        let outputs = r.h >= VOLUME_CARD_LOW_H;
        let (pad, gap) = if !outputs { spread(r.h) } else { (CARD_PAD, ROW_GAP) };
        let btn = RectF { x: r.x + CARD_PAD, y: r.y + pad, w: CARD_ICON, h: CARD_ICON };
        let (bg, fg) = if muted { (fade(DANGER, 0x38), DANGER) } else { (fade(theme.text, 0x18), theme.text) };
        p.round_rect(btn, CARD_ICON / 2.0, bg);
        p.icon(volume_glyph(level, muted), btn, CARD_GLYPH, fg);
        if has {
            hits.push(HitRegion { rect: btn, action: Action::Ctl(CtlAction::SpeakerMute), drag: false });
        }
        heading(p, r, btn, tr("Volume"), has.then(|| percent(level)).as_deref());
        let bar = RectF { x: r.x + 14.0, y: btn.y + btn.h + gap, w: r.w - 28.0, h: BAR_H };
        draw_slider(p, bar, level, has && !muted, Slider::Volume, has, hits);
        if !outputs {
            return;
        }
        let chip = RectF { x: r.x + CARD_PAD, y: bar.y + bar.h + ROW_GAP, w: r.w - 2.0 * CARD_PAD - APPS_BTN - 6.0, h: CHIP_H };
        let apps = RectF { x: chip.x + chip.w + 6.0, w: APPS_BTN, ..chip };
        p.round_rect(apps, 12.0, fade(theme.text, 0x10));
        p.icon(GLYPH_APPS, apps, 11.0, theme.subtext);
        hits.push(HitRegion { rect: apps, action: Action::Ctl(CtlAction::ShowApps), drag: false });
        let name = st.outputs.iter().find(|o| o.default).map_or(tr("No output device"), |o| o.name.as_str());
        p.round_rect(chip, 12.0, fade(theme.text, 0x10));
        p.icon(GLYPH_SPEAKERS, RectF { w: 26.0, ..chip }, 11.0, theme.subtext);
        let t = TextStyle { size: 11.5, color: theme.subtext, ..TextStyle::default() };
        p.text(name, RectF { x: chip.x + 26.0, w: chip.w - 50.0, ..chip }, &t);
        if st.outputs.len() > 1 {
            p.icon(GLYPH_CHEVRON, RectF { x: chip.x + chip.w - 24.0, w: 20.0, ..chip }, 9.0, theme.subtext);
            hits.push(HitRegion { rect: chip, action: Action::Ctl(CtlAction::ShowOutputs), drag: false });
        }
    }

    /// Which slider the brightness card has: only monitors have a contrast.
    fn light_slider(&self, st: &ControlsState) -> Slider {
        if self.contrast_shown && !self.linked && has_contrast_button(st) { Slider::Contrast } else { Slider::Brightness }
    }

    fn draw_brightness(&self, p: &mut Painter, r: RectF, st: &ControlsState, hits: &mut Vec<HitRegion>) {
        let theme = p.theme.clone();
        card(p, r);
        let which = self.light_slider(st);
        let (name, glyph, value) = match (which, st.contrast) {
            (Slider::Contrast, Contrast::At(v)) => (tr("Contrast"), GLYPH_CONTRAST, Some(v)),
            (Slider::Contrast, _) => (tr("Contrast"), GLYPH_CONTRAST, None),
            _ => (tr("Brightness"), GLYPH_SUN, st.brightness),
        };
        let has = value.is_some();
        let level = value.unwrap_or(0.0);
        let (pad, gap) = spread(r.h);
        let ico = RectF { x: r.x + CARD_PAD, y: r.y + pad, w: CARD_ICON, h: CARD_ICON };
        p.round_rect(ico, CARD_ICON / 2.0, fade(theme.text, 0x18));
        p.icon(glyph, ico, CARD_GLYPH, if has { theme.text } else { theme.subtext });
        // Linked, one slider is for both: there is nothing to switch to.
        if has_contrast_button(st) && !self.linked {
            hits.push(HitRegion { rect: ico, action: Action::Ctl(CtlAction::SwitchLight), drag: false });
        }
        // With more than one screen, a chip in the percentage's place names
        // the one the slider changes; a click goes on to the next (#36).
        let chip = screen_chip(r, ico);
        let several = st.screens > 1 && st.screen.is_some();
        let row = RectF { x: r.x + 14.0, y: ico.y + ico.h + gap, w: r.w - 28.0, h: BAR_H };
        let linkable = has && has_contrast_button(st) && st.contrast != Contrast::Missing;
        if linkable {
            let link = link_button(row, if several { row } else { ico });
            if self.linked {
                p.round_rect(link, link.h / 2.0, fade(theme.accent, 0x38));
            }
            p.icon(GLYPH_LINK, link, 12.0, if self.linked { theme.accent } else { theme.subtext });
            hits.push(HitRegion { rect: link, action: Action::Ctl(CtlAction::LinkLight), drag: false });
        }
        match st.screen.filter(|_| several) {
            Some(screen) => {
                // A long name ends before the chip.
                heading(p, RectF { w: chip.x + 10.0 - r.x, ..r }, ico, name, None);
                p.round_rect(chip, SCREEN_CHIP_H / 2.0, fade(theme.text, 0x10));
                let t = TextStyle { size: 11.0, color: theme.subtext, ..TextStyle::default() };
                p.text(&screen_name(screen), RectF { x: chip.x + 9.0, w: chip.w - 30.0, ..chip }, &t);
                p.icon(GLYPH_SWITCH, RectF { x: chip.x + chip.w - 22.0, w: 16.0, ..chip }, 10.0, theme.subtext);
                hits.push(HitRegion { rect: chip, action: Action::Ctl(CtlAction::SwitchScreen), drag: false });
            }
            None => heading(p, r, ico, name, has.then(|| percent(level)).as_deref()),
        }
        let mut bar = brightness_bar(row, several);
        if several && linkable {
            bar.w -= LINK_BTN + 4.0;
        }
        if has {
            draw_slider(p, bar, level, true, which, true, hits);
            if bar.w < row.w {
                let t = TextStyle { size: 12.0, color: theme.subtext, align: Align::Right, mono: true, ..TextStyle::default() };
                p.text(&percent(level), RectF { y: row.y - 6.0, h: row.h + 12.0, ..row }, &t);
            }
        } else if which == Slider::Brightness || st.contrast == Contrast::Missing {
            let t = TextStyle { size: 11.5, color: theme.subtext, ..TextStyle::default() };
            p.text(tr("Not adjustable on this screen"), row, &t);
        }
    }

    fn draw_outputs(&mut self, p: &mut Painter, r: RectF, st: &ControlsState, hits: &mut Vec<HitRegion>) {
        let theme = p.theme.clone();
        card(p, r);
        let head = RectF { x: r.x + 8.0, y: r.y + 5.0, w: r.w - 16.0, h: 24.0 };
        p.icon(GLYPH_BACK, RectF { w: 24.0, ..head }, 11.0, theme.text);
        let t = TextStyle { size: 12.5, weight: 700, color: theme.text, ..TextStyle::default() };
        p.text(tr("Sound output"), RectF { x: head.x + 28.0, w: head.w - 28.0, ..head }, &t);
        hits.push(HitRegion { rect: head, action: Action::Ctl(CtlAction::ShowOutputs), drag: false });
        let list_y = head.y + head.h + 3.0;
        let list = RectF { x: r.x + 6.0, y: list_y, w: r.w - 12.0, h: (r.y + r.h - 4.0 - list_y).max(0.0) };
        let step = OUTPUT_ROW_H + OUTPUT_GAP;
        let total = if st.outputs.is_empty() { 0.0 } else { st.outputs.len() as f32 * step - OUTPUT_GAP };
        self.outputs_scroll = self.outputs_scroll.clamp(0.0, (total - list.h).max(0.0));
        crate::ui::scroll::report(list, self.outputs_scroll, total, false, WHEEL_STEP);
        let first_hit = hits.len();
        p.push_clip(list);
        let mut y = list.y - self.outputs_scroll;
        for (i, o) in st.outputs.iter().enumerate() {
            let row = RectF { x: list.x, y, w: list.w, h: OUTPUT_ROW_H };
            if row.y + row.h >= list.y && row.y <= list.y + list.h {
                if o.default {
                    p.round_rect(row, 9.0, fade(theme.accent, 0x30));
                }
                let s = TextStyle { size: 12.0, weight: if o.default { 600 } else { 400 }, color: theme.text, ..TextStyle::default() };
                p.text(&o.name, RectF { x: row.x + 10.0, w: row.w - 38.0, ..row }, &s);
                if o.default {
                    p.icon(GLYPH_CHECK, RectF { x: row.x + row.w - 28.0, w: 24.0, ..row }, 11.0, theme.accent);
                }
                hits.push(HitRegion { rect: row, action: Action::Ctl(CtlAction::PickOutput(i)), drag: false });
            }
            y += step;
        }
        p.pop_clip();
        clip_hits(hits, first_hit, list);
    }

    /// Each app playing sound, with its own level (in place of the cards).
    fn draw_apps(&mut self, p: &mut Painter, r: RectF, st: &ControlsState, hits: &mut Vec<HitRegion>) {
        let theme = p.theme.clone();
        card(p, r);
        let head = RectF { x: r.x + 8.0, y: r.y + 6.0, w: r.w - 16.0, h: 26.0 };
        p.icon(GLYPH_BACK, RectF { w: 24.0, ..head }, 11.0, theme.text);
        let t = TextStyle { size: 12.5, weight: 700, color: theme.text, ..TextStyle::default() };
        p.text(tr("Volume per app"), RectF { x: head.x + 28.0, w: head.w - 28.0, ..head }, &t);
        hits.push(HitRegion { rect: head, action: Action::Ctl(CtlAction::ShowApps), drag: false });
        let body = RectF { x: r.x + 14.0, y: head.y + head.h + 4.0, w: r.w - 28.0, h: (r.h - head.h - 14.0).max(0.0) };
        if st.apps.is_empty() {
            let t = TextStyle { size: 11.5, color: theme.subtext, ..TextStyle::default() };
            return p.text(tr("No app is playing sound"), RectF { h: ROW_H, ..body }, &t);
        }
        let total = st.apps.len() as f32 * APP_ROW_H;
        self.apps_scroll = self.apps_scroll.clamp(0.0, (total - body.h).max(0.0));
        crate::ui::scroll::report(RectF { x: r.x + 4.0, w: r.w - 8.0, ..body }, self.apps_scroll, total, false, WHEEL_STEP);
        let name = TextStyle { size: 11.5, color: theme.text, ..TextStyle::default() };
        let first_hit = hits.len();
        p.push_clip(RectF { x: r.x + 4.0, w: r.w - 8.0, ..body });
        let mut y = body.y - self.apps_scroll;
        for (i, a) in st.apps.iter().enumerate() {
            if y + APP_ROW_H >= body.y && y <= body.y + body.h {
                p.text(&a.name, RectF { x: body.x, y, w: body.w, h: 16.0 }, &name);
                let (mute, bar) = app_row_rects(body, y);
                let tint = if a.muted { theme.subtext } else { theme.text };
                p.icon(volume_glyph(a.level, a.muted), mute, 12.0, tint);
                hits.push(HitRegion { rect: mute, action: Action::Ctl(CtlAction::AppMute(i)), drag: false });
                draw_slider(p, bar, a.level, !a.muted, Slider::App(i), true, hits);
            }
            y += APP_ROW_H;
        }
        p.pop_clip();
        clip_hits(hits, first_hit, body);
    }

    fn draw_footer(&self, p: &mut Painter, r: RectF, st: &ControlsState, hits: &mut Vec<HitRegion>) {
        let theme = p.theme.clone();
        let mut x = r.x + 4.0;
        if let Some((pct, charging)) = st.battery {
            p.icon(battery_glyph(pct, charging), RectF { x, w: 22.0, ..r }, 13.0, battery_color(charging, &theme));
            let t = TextStyle { size: 12.0, weight: 600, color: theme.text, mono: true, ..TextStyle::default() };
            p.text(&format!("{pct}%"), RectF { x: x + 26.0, w: 44.0, ..r }, &t);
            x += 74.0;
        }
        if let Some(e) = &st.error {
            let t = TextStyle { size: 11.0, color: DANGER, ..TextStyle::default() };
            p.text(tr(e), RectF { x, w: r.x + r.w - x - 30.0, ..r }, &t);
        }
        let gear = RectF { x: r.x + r.w - 26.0, w: 26.0, ..r };
        p.icon(GLYPH_GEAR, gear, 13.0, theme.subtext);
        hits.push(HitRegion { rect: gear, action: Action::Ctl(CtlAction::Settings), drag: false });
    }

    fn open_detail(&mut self, kind: DetailKind) -> bool {
        self.detail = Some(kind);
        self.detail_scroll = 0.0;
        self.pending = None;
        self.act(ControlAction::Detail(Some(kind)));
        true
    }

    fn close_detail(&mut self) -> bool {
        self.detail = None;
        self.pending = None;
        self.act(ControlAction::Detail(None));
        true
    }

    fn toggle_app_mute(&mut self, i: usize) -> bool {
        let Some(st) = &mut self.state else { return false };
        let Some(app) = st.apps.get_mut(i) else { return false };
        app.muted = !app.muted;
        let a = ControlAction::AppMute(app.key.clone(), app.muted);
        self.act(a);
        true
    }

    /// A row click on an in-island page.
    fn row_action(&mut self, a: &CtlAction) -> bool {
        let Some(st) = &mut self.state else { return false };
        let out = match a {
            CtlAction::WifiRow(i) => st.networks.get(*i).map(|n| {
                self.pending = Some(n.ssid.clone());
                if n.connected { ControlAction::WifiDisconnect } else { ControlAction::WifiConnect(n.clone()) }
            }),
            CtlAction::BtRow(i) => st.bt_devices.get(*i).filter(|d| d.audio).map(|d| {
                self.pending = Some(d.address.clone());
                ControlAction::BtConnect(d.address.clone(), !d.connected)
            }),
            CtlAction::AccessRow(item) => {
                let a = &mut st.access;
                let slot = match item {
                    AccessItem::Magnifier => &mut a.magnifier,
                    AccessItem::ColorFilters => &mut a.color_filters,
                    AccessItem::Narrator => &mut a.narrator,
                    AccessItem::MonoAudio => &mut a.mono_audio,
                    AccessItem::LiveCaptions => &mut a.live_captions,
                    AccessItem::StickyKeys => &mut a.sticky_keys,
                    AccessItem::VoiceAccess => &mut a.voice_access,
                };
                slot.map(|on| {
                    *slot = Some(!on);
                    ControlAction::Access(*item, !on)
                })
            }
            CtlAction::ProjectRow(m) => {
                st.project = Some(*m);
                Some(ControlAction::Project(*m))
            }
            CtlAction::CastRow => Some(ControlAction::Keys(KEYS_CAST)),
            _ => None,
        };
        match out {
            Some(c) => {
                self.act(c);
                true
            }
            None => false,
        }
    }

    fn draw_detail(&mut self, p: &mut Painter, area: RectF, kind: DetailKind, st: &ControlsState, hits: &mut Vec<HitRegion>) {
        let theme = p.theme.clone();
        let head = RectF { h: HEAD_H, ..area };
        let back = RectF { w: 30.0, ..head };
        p.round_rect(back, 10.0, fade(theme.text, 0x10));
        p.icon(GLYPH_BACK, back, 11.0, theme.text);
        hits.push(HitRegion { rect: back, action: Action::Ctl(CtlAction::Back), drag: false });
        let t = TextStyle { size: 13.5, weight: 700, color: theme.text, ..TextStyle::default() };
        p.text(detail_title(kind), RectF { x: head.x + 40.0, w: 200.0, ..head }, &t);
        let radio = match kind {
            DetailKind::Wifi => Some((TileId::Wifi, st.wifi)),
            DetailKind::Bluetooth => Some((TileId::Bluetooth, st.bluetooth)),
            _ => None,
        };
        if let Some((id, Some(on))) = radio {
            let sw = RectF { x: head.x + head.w - 44.0, y: head.y + 5.0, w: 40.0, h: 20.0 };
            draw_switch(p, sw, on);
            hits.push(HitRegion { rect: sw, action: Action::Ctl(CtlAction::Toggle(id)), drag: false });
        }

        let foot = RectF { y: area.y + area.h - FOOT_H, h: FOOT_H, ..area };
        let (link, _) = detail_link(kind);
        let lt = TextStyle { size: 12.0, color: theme.text, ..TextStyle::default() };
        let lr = RectF { x: foot.x + 4.0, w: (p.text_width(link, &lt).ceil() + 4.0).min(foot.w * 0.6), ..foot };
        p.text(link, lr, &lt);
        hits.push(HitRegion { rect: lr, action: Action::Ctl(CtlAction::MoreSettings), drag: false });
        // The empty page says it itself.
        if let Some(e) = st.error.as_ref().filter(|_| !location_off(kind, st)) {
            let et = TextStyle { size: 11.0, color: DANGER, align: Align::Right, ..TextStyle::default() };
            let x = lr.x + lr.w + 12.0;
            p.text(tr(e), RectF { x, w: foot.x + foot.w - 36.0 - x, ..foot }, &et);
        }
        if matches!(kind, DetailKind::Wifi | DetailKind::Bluetooth | DetailKind::Cast) {
            let rr = RectF { x: foot.x + foot.w - 26.0, w: 26.0, ..foot };
            p.icon(GLYPH_REFRESH, rr, 12.0, theme.subtext);
            hits.push(HitRegion { rect: rr, action: Action::Ctl(CtlAction::Rescan), drag: false });
        }

        let list = RectF { y: head.y + head.h + 8.0, h: foot.y - head.y - head.h - 14.0, ..area };
        let rows = detail_rows(kind, st, self.pending.as_deref());
        if rows.is_empty() {
            let et = TextStyle { size: 12.5, color: theme.subtext, align: Align::Center, ellipsis: false, ..TextStyle::default() };
            let Some((label, _)) = detail_help(kind, st) else { return p.text(detail_empty(kind, st), list, &et) };
            let words = RectF { x: list.x + 24.0, w: list.w - 48.0, h: list.h - HELP_H - 8.0, ..list };
            p.text(detail_empty(kind, st), words, &et);
            let help = TextStyle { size: 12.0, weight: 600, color: theme.text, align: Align::Center, ..TextStyle::default() };
            let w = (p.text_width(label, &help).ceil() + 32.0).clamp(HELP_W, list.w);
            let b = RectF { x: list.x + (list.w - w) / 2.0, y: words.y + words.h, w, h: HELP_H };
            p.round_rect(b, HELP_H / 2.0, fade(theme.text, 0x18));
            p.text(label, b, &help);
            hits.push(HitRegion { rect: b, action: Action::Ctl(CtlAction::Help), drag: false });
            return;
        }
        let total = rows.len() as f32 * (DETAIL_ROW_H + 4.0);
        self.detail_scroll = self.detail_scroll.clamp(0.0, (total - list.h).max(0.0));
        crate::ui::scroll::report(list, self.detail_scroll, total, false, WHEEL_STEP);
        let first_hit = hits.len();
        p.push_clip(list);
        let mut y = list.y - self.detail_scroll;
        for r in &rows {
            let rr = RectF { x: list.x, y, w: list.w, h: DETAIL_ROW_H };
            if rr.y + rr.h >= list.y && rr.y <= list.y + list.h {
                draw_row(p, rr, r, hits);
            }
            y += DETAIL_ROW_H + 4.0;
        }
        p.pop_clip();
        // Rows scrolled out of view must not take clicks.
        let tail: Vec<HitRegion> = hits.split_off(first_hit);
        hits.extend(tail.into_iter().filter(|h| h.rect.y + h.rect.h > list.y && h.rect.y < list.y + list.h));
    }

    fn draw_tiles(&mut self, p: &mut Painter, r: RectF, st: &ControlsState, hits: &mut Vec<HitRegion>) {
        let all = present_first(tiles(st));
        let n_pages = pages(all.len());
        // The pages lie one under the other. The wheel glides between them;
        // the page lit in the dots is the one that is nearest.
        let grid = RectF { w: r.w - DOTS_W, ..r };
        let pos = self.page_scroll.unwrap_or(self.page.min(n_pages - 1) as f32 * r.h).clamp(0.0, (n_pages - 1) as f32 * r.h);
        let page = ((pos / r.h).round() as usize).min(n_pages - 1);
        self.page = page;
        // Only one thing scrolls at a time: over an open list, the list does.
        let list_scrolls = (self.outputs_open || self.apps_open) && self.over_left;
        if n_pages > 1 && !list_scrolls {
            crate::ui::scroll::report_paged(grid, pos, n_pages as f32 * r.h, r.h);
        }
        let cells = tile_cells(r);
        let first_hit = hits.len();
        p.push_clip(grid);
        for k in 0..n_pages {
            let dy = k as f32 * r.h - pos;
            if dy.abs() >= r.h {
                continue;
            }
            for (t, cell) in all.iter().skip(k * TILES_PER_PAGE).take(TILES_PER_PAGE).zip(cells.iter()) {
                draw_tile(p, RectF { y: cell.y + dy, ..*cell }, t, hits);
            }
        }
        p.pop_clip();
        // Tiles scrolled out of view must not take clicks.
        let tail: Vec<HitRegion> = hits.split_off(first_hit);
        hits.extend(tail.into_iter().filter(|h| h.rect.y + h.rect.h > grid.y && h.rect.y < grid.y + grid.h));
        if n_pages > 1 {
            let theme = p.theme.clone();
            let cx = r.x + r.w - DOTS_W / 2.0 + 2.0;
            let top = r.y + r.h / 2.0 - (n_pages as f32 * 14.0) / 2.0;
            for i in 0..n_pages {
                let cy = top + i as f32 * 14.0 + 7.0;
                let c = if i == page { theme.text } else { fade(theme.subtext, 0x66) };
                p.circle(cx, cy, if i == page { 3.5 } else { 3.0 }, c);
                let hit = RectF { x: cx - 7.0, y: cy - 7.0, w: 14.0, h: 14.0 };
                hits.push(HitRegion { rect: hit, action: Action::Ctl(CtlAction::Page(i)), drag: false });
            }
        }
    }
}

/// An on/off switch like Windows' (accent pill with a dark knob when on).
fn draw_switch(p: &mut Painter, r: RectF, on: bool) {
    let theme = p.theme.clone();
    let knob_r = r.h / 2.0 - 4.0;
    if on {
        p.round_rect(r, r.h / 2.0, theme.accent);
        p.circle(r.x + r.w - r.h / 2.0, r.y + r.h / 2.0, knob_r, ON_ICON);
    } else {
        p.round_rect(r, r.h / 2.0, fade(theme.text, 0x30));
        p.circle(r.x + r.h / 2.0, r.y + r.h / 2.0, knob_r, theme.text);
    }
}

fn draw_row(p: &mut Painter, r: RectF, row: &DetailRow, hits: &mut Vec<HitRegion>) {
    let theme = p.theme.clone();
    let bg = if row.selected { fade(theme.text, 0x18) } else { fade(theme.text, 0x0C) };
    p.round_rect(r, 10.0, bg);
    if row.selected {
        p.round_rect(RectF { x: r.x + 2.0, y: r.y + 8.0, w: 3.0, h: r.h - 16.0 }, 1.5, theme.accent);
    }
    p.icon(row.glyph, RectF { x: r.x + 8.0, w: 30.0, ..r }, 14.0, theme.text);
    let right_w = match row.control {
        RowControl::None => 0.0,
        RowControl::Switch(_) => 52.0,
        RowControl::Button(label) => button_w(p, label, r) + 8.0,
    };
    let text_x = r.x + 44.0;
    let text_w = r.w - 44.0 - right_w - 8.0;
    let title = TextStyle { size: 12.5, weight: if row.selected { 700 } else { 600 }, color: theme.text, ..TextStyle::default() };
    match &row.sub {
        Some(sub) => {
            p.text(&row.title, RectF { x: text_x, y: r.y + 4.0, w: text_w, h: 18.0 }, &title);
            let st = TextStyle { size: 11.0, color: theme.subtext, ..TextStyle::default() };
            p.text(sub, RectF { x: text_x, y: r.y + 21.0, w: text_w, h: 16.0 }, &st);
        }
        None => p.text(&row.title, RectF { x: text_x, w: text_w, ..r }, &title),
    }
    if row.selected && row.control == RowControl::None {
        p.icon(GLYPH_CHECK, RectF { x: r.x + r.w - 30.0, w: 24.0, ..r }, 11.0, theme.accent);
    }
    let Some(action) = &row.action else { return };
    let hit = match row.control {
        RowControl::None => r,
        RowControl::Switch(on) => {
            let sw = RectF { x: r.x + r.w - 50.0, y: r.y + r.h / 2.0 - 10.0, w: 40.0, h: 20.0 };
            draw_switch(p, sw, on);
            r
        }
        RowControl::Button(label) => {
            let w = button_w(p, label, r);
            let b = RectF { x: r.x + r.w - w - 8.0, y: r.y + r.h / 2.0 - 13.0, w, h: 26.0 };
            p.round_rect(b, 8.0, fade(theme.text, 0x1C));
            let bt = button_style(theme.text);
            p.text(label, b, &bt);
            b
        }
    };
    hits.push(HitRegion { rect: hit, action: Action::Ctl(action.clone()), drag: false });
}

fn card(p: &mut Painter, r: RectF) {
    let c = p.theme.text;
    p.round_rect(r, CARD_RADIUS, fade(c, 0x12));
}

/// Clamps scrolled hit regions vertically to `view` and drops any scrolled out
/// of sight, so rows never steal clicks from the header or footer outside it.
fn clip_hits(hits: &mut Vec<HitRegion>, from: usize, view: RectF) {
    let tail: Vec<HitRegion> = hits.split_off(from);
    hits.extend(tail.into_iter().filter_map(|mut h| {
        let top = h.rect.y.max(view.y);
        let bot = (h.rect.y + h.rect.h).min(view.y + view.h);
        (bot - top >= 6.0).then(|| {
            h.rect.y = top;
            h.rect.h = bot - top;
            h
        })
    }));
}

/// "Volume ............ 40%" beside a card's round icon.
fn button_style(c: Rgba) -> TextStyle {
    TextStyle { size: 11.5, weight: 600, color: c, align: Align::Center, ..TextStyle::default() }
}

/// A row's button: wide enough for its word, at least 88.
fn button_w(p: &Painter, label: &str, r: RectF) -> f32 {
    (p.text_width(label, &button_style(p.theme.text)).ceil() + 24.0).clamp(88.0, (r.w * 0.4).max(88.0))
}

/// Where the brightness card's screen chip goes: at the right of its
/// heading, level with the icon.
fn screen_chip(card: RectF, icon: RectF) -> RectF {
    RectF { x: card.x + card.w - CARD_PAD - SCREEN_CHIP_W, y: icon.y + (icon.h - SCREEN_CHIP_H) / 2.0, w: SCREEN_CHIP_W, h: SCREEN_CHIP_H }
}

/// The chain that links brightness and contrast: just before the percentage,
/// which ends with the slider's `row` and is level with `beside`.
fn link_button(row: RectF, beside: RectF) -> RectF {
    RectF { x: row.x + row.w - PERCENT_W - LINK_BTN + 6.0, y: beside.y + (beside.h - LINK_BTN) / 2.0, w: LINK_BTN, h: LINK_BTN }
}

/// The brightness slider in its `row`: shorter when the percentage stands at
/// its end, as the screen's chip has its place in the heading (#191).
fn brightness_bar(row: RectF, chip: bool) -> RectF {
    RectF { w: if chip { row.w - PERCENT_W } else { row.w }, ..row }
}

/// The card's round button switches to the contrast on a monitor that says its
/// brightness; only those are ever asked for one.
fn has_contrast_button(st: &ControlsState) -> bool {
    matches!(st.screen, Some(Screen::External(_)))
}

/// "Built-in screen", "Screen 1", "Screen 2"...
fn screen_name(s: Screen) -> String {
    match s {
        Screen::BuiltIn => tr("Built-in screen").into(),
        Screen::External(i) => trf("Screen {}", &[&(i + 1)]),
    }
}

/// Where a page's six tiles go in `r`: three across, two down, centred top
/// to bottom, each a button with its label under it.
fn tile_cells(r: RectF) -> Vec<RectF> {
    let gw = r.w - DOTS_W;
    let w = (gw - 2.0 * GAP) / 3.0;
    let btn = ((r.h - TILE_ROW_GAP) / 2.0 - LABEL_H).min(TILE_BTN_MAX_H);
    let h = btn + LABEL_H;
    let top = r.y + (r.h - 2.0 * h - TILE_ROW_GAP) / 2.0;
    (0..TILES_PER_PAGE)
        .map(|i| RectF { x: r.x + (i % 3) as f32 * (w + GAP), y: top + (i / 3) as f32 * (h + TILE_ROW_GAP), w, h })
        .collect()
}

/// Where a heading and its slider stand in a card `h` tall: how far down the
/// heading starts, and the gap between the two. Halfway down, and closer
/// together in a low island, so the slider never leaves its card.
fn spread(h: f32) -> (f32, f32) {
    let spare = (h - CARD_ICON - BAR_H).max(0.0);
    let gap = ROW_GAP.min(spare / 5.0);
    (((spare - gap) / 2.0).floor(), gap)
}

/// The volume card as tall as what is on it, brightness under it with the
/// rest (#36: its slider ran into its bottom edge). In a low island the
/// output's row goes, and the two share the height.
fn left_cards(left: RectF) -> (RectF, RectF) {
    let both = left.h - GAP;
    let room = (both - BRIGHTNESS_MIN_H).floor().min(VOLUME_CARD_H);
    let vol_h = if room >= VOLUME_CARD_LOW_H { room } else { (both / 2.0).floor() };
    (RectF { h: vol_h, ..left }, RectF { y: left.y + vol_h + GAP, h: left.h - vol_h - GAP, ..left })
}

fn heading(p: &mut Painter, card: RectF, icon: RectF, label: &str, value: Option<&str>) {
    let theme = p.theme.clone();
    let row = RectF { x: icon.x + icon.w + 8.0, w: card.x + card.w - icon.x - icon.w - 22.0, ..icon };
    let t = TextStyle { size: 12.5, weight: 700, color: theme.text, ..TextStyle::default() };
    p.text(label, row, &t);
    if let Some(v) = value {
        let s = TextStyle { size: 12.0, color: theme.subtext, align: Align::Right, mono: true, ..TextStyle::default() };
        p.text(v, row, &s);
    }
}

fn draw_slider(p: &mut Painter, bar: RectF, value: f32, live: bool, which: Slider, enabled: bool, hits: &mut Vec<HitRegion>) {
    let c = if live { p.theme.accent } else { p.theme.subtext };
    p.slider(bar, value, c);
    if enabled {
        // A taller grab area than the bar; x and width must match the bar.
        let grab = RectF { y: bar.y - 6.0, h: bar.h + 12.0, ..bar };
        hits.push(HitRegion { rect: grab, action: Action::Ctl(CtlAction::Slider(which)), drag: true });
    }
}

/// Splits a tile's label rect when `label` + `suffix` don't fit together,
/// keeping the suffix (battery %) visible on the right.
fn tile_label_rects(r: RectF, name_w: f32, suffix_w: f32) -> Option<(RectF, RectF)> {
    if name_w + suffix_w <= r.w {
        return None;
    }
    let sw = suffix_w.min(r.w);
    Some((RectF { w: (r.w - sw).max(0.0), ..r }, RectF { x: r.x + r.w - sw, w: sw, ..r }))
}

/// A Windows-style tile: a rounded button (split for Wi-Fi and Bluetooth)
/// with its label underneath.
fn draw_tile(p: &mut Painter, cell: RectF, t: &TileSpec, hits: &mut Vec<HitRegion>) {
    let theme = p.theme.clone();
    let btn = RectF { h: cell.h - LABEL_H, ..cell };
    let (bg, fg) = match t.state {
        TileState::On => (theme.accent, ON_ICON),
        TileState::Off => (fade(theme.text, 0x16), theme.text),
        TileState::Missing => (fade(theme.text, 0x08), fade(theme.subtext, 0x70)),
    };
    p.round_rect(btn, TILE_RADIUS, bg);
    let live = t.state != TileState::Missing;
    match t.kind {
        TileKind::Split => {
            let split_x = btn.x + (btn.w * 0.58).round();
            let left = RectF { w: split_x - btn.x, ..btn };
            let right = RectF { x: split_x, w: btn.x + btn.w - split_x, ..btn };
            p.icon(t.glyph, left, 14.0, fg);
            p.round_rect(RectF { x: split_x, y: btn.y + 8.0, w: 1.0, h: btn.h - 16.0 }, 0.5, fade(fg, 0x40));
            p.icon(GLYPH_CHEVRON, right, 11.0, fg);
            if live {
                hits.push(HitRegion { rect: left, action: Action::Ctl(CtlAction::Toggle(t.id)), drag: false });
                hits.push(HitRegion { rect: right, action: Action::Ctl(CtlAction::More(t.id)), drag: false });
            }
        }
        TileKind::Open(chevron) => {
            if chevron {
                p.icon(t.glyph, RectF { x: btn.x - 9.0, ..btn }, 14.0, fg);
                p.icon(GLYPH_CHEVRON, RectF { x: btn.x + 13.0, ..btn }, 10.0, fg);
            } else {
                p.icon(t.glyph, btn, 14.0, fg);
            }
            hits.push(HitRegion { rect: btn, action: Action::Ctl(CtlAction::More(t.id)), drag: false });
        }
        TileKind::Switch => {
            p.icon(t.glyph, btn, 14.0, fg);
            if live {
                hits.push(HitRegion { rect: btn, action: Action::Ctl(CtlAction::Toggle(t.id)), drag: false });
            }
        }
    }
    let label = TextStyle {
        size: 11.5,
        color: if live { theme.text } else { fade(theme.subtext, 0x90) },
        align: Align::Center,
        ..TextStyle::default()
    };
    let label_rect = RectF { y: btn.y + btn.h + 2.0, h: LABEL_H - 2.0, ..cell };
    match t.suffix.as_deref() {
        Some(suffix) => {
            let sw = p.text_width(suffix, &label).ceil();
            let nw = p.text_width(&t.label, &label).ceil();
            match tile_label_rects(label_rect, nw, sw) {
                Some((left, right)) => {
                    if left.w > 0.0 {
                        p.text(&t.label, left, &TextStyle { align: Align::Left, ..label });
                    }
                    p.text(suffix, right, &TextStyle { align: Align::Right, ellipsis: sw > label_rect.w, ..label });
                }
                None => p.text(&format!("{}{}", t.label, suffix), label_rect, &label),
            }
        }
        None => p.text(&t.label, label_rect, &label),
    }
}

impl Panel for ControlsPanel {
    fn id(&self) -> PanelId {
        PanelId::Controls
    }

    fn on_open(&mut self, ctx: &mut Ctx) {
        if self.service.is_none() {
            self.linked = ctx.cfg.controls.link_contrast;
            self.service = Some(Service::start(ctx.tx.clone(), self.linked));
        }
    }

    fn on_close(&mut self, _ctx: &mut Ctx) {
        // Dropping the service ends its thread.
        self.service = None;
        self.dragging = None;
        // What was asked for is the old service's: the next one reads anew.
        self.asked_light = None;
        self.asked_volume.clear();
        self.contrast_shown = false;
        self.switching = vec![Slider::Volume, Slider::Brightness];
        self.last_send = None;
        self.outputs_open = false;
        self.outputs_scroll = 0.0;
        self.apps_open = false;
        self.apps_scroll = 0.0;
        self.detail = None;
        self.pending = None;
    }

    fn draw(&mut self, p: &mut Painter, area: RectF, hits: &mut Vec<HitRegion>) {
        self.cards.clear();
        let Some(st) = self.state.clone() else {
            let t = TextStyle { size: 12.5, color: p.theme.subtext, align: Align::Center, ..TextStyle::default() };
            return p.text(tr("Loading controls…"), area, &t);
        };
        if let Some(kind) = self.detail {
            return self.draw_detail(p, area, kind, &st, hits);
        }
        let left_w = (area.w * 0.42).floor();
        self.left_end_x = area.x + left_w + GAP / 2.0;
        let left = RectF { w: left_w, h: area.h - FOOT_H - GAP, ..area };
        let right = RectF { x: area.x + left_w + GAP + 4.0, w: area.w - left_w - GAP - 4.0, ..area };
        if self.apps_open {
            self.draw_apps(p, left, &st, hits);
        } else if self.outputs_open {
            self.draw_outputs(p, left, &st, hits);
        } else {
            let (volume, brightness) = left_cards(left);
            self.cards = vec![(Slider::Volume, volume), (self.light_slider(&st), brightness)];
            self.draw_volume(p, volume, &st, hits);
            self.draw_brightness(p, brightness, &st, hits);
        }
        self.draw_footer(p, RectF { y: area.y + area.h - FOOT_H, h: FOOT_H, ..RectF { w: left_w, ..area } }, &st, hits);
        self.draw_tiles(p, right, &st, hits);
    }

    fn on_action(&mut self, a: &Action, _ctx: &mut Ctx) -> bool {
        let Action::Ctl(a) = a else { return false };
        match a {
            CtlAction::Slider(_) => false,
            CtlAction::Slide(s, f, done) => self.slide(*s, *f, *done),
            CtlAction::ShowOutputs => {
                self.outputs_open = !self.outputs_open;
                if self.outputs_open {
                    // Bring a default device far down the list into view immediately.
                    let idx = self.state.as_ref().and_then(|s| s.outputs.iter().position(|o| o.default)).unwrap_or(0);
                    let step = OUTPUT_ROW_H + OUTPUT_GAP;
                    self.outputs_scroll = if idx >= 5 { (idx.saturating_sub(3)) as f32 * step } else { 0.0 };
                }
                true
            }
            CtlAction::ShowApps => {
                self.apps_open = !self.apps_open;
                self.apps_scroll = 0.0;
                self.outputs_open = false;
                true
            }
            CtlAction::AppMute(i) => self.toggle_app_mute(*i),
            CtlAction::PickOutput(i) => self.pick_output(*i),
            CtlAction::SwitchScreen => {
                self.act(ControlAction::SwitchScreen);
                self.switching.extend([Slider::Brightness, Slider::Contrast]);
                false
            }
            CtlAction::SwitchLight => {
                self.contrast_shown = !self.contrast_shown;
                // The pointer is still over the card, which has another slider now.
                self.over_card = None;
                self.wheel_rest = 0;
                self.act(ControlAction::ShowContrast(self.contrast_shown));
                true
            }
            CtlAction::LinkLight => {
                self.linked = !self.linked;
                self.over_card = None;
                self.wheel_rest = 0;
                if std::mem::take(&mut self.contrast_shown) {
                    self.act(ControlAction::ShowContrast(false));
                }
                self.act(ControlAction::LinkContrast(self.linked));
                // A test leaves the settings alone.
                if !cfg!(test) && let Err(e) = crate::settings::edit::save_key("controls", "link_contrast", &self.linked.to_string()) {
                    crate::log::debug(&format!("linking brightness and contrast: {e}"));
                }
                true
            }
            CtlAction::SpeakerMute => {
                let Some(st) = &mut self.state else { return false };
                let Some(v) = st.volume.as_mut() else { return false };
                v.1 = !v.1;
                let a = ControlAction::SpeakerMute(v.1);
                self.act(a);
                true
            }
            CtlAction::Toggle(id) => {
                let Some(st) = &mut self.state else { return false };
                let Some(a) = flip(st, *id) else { return false };
                self.act(a);
                true
            }
            CtlAction::More(id) => {
                match detail_kind_of(*id) {
                    Some(kind) => self.open_detail(kind),
                    None => false,
                }
            }
            CtlAction::Back => self.close_detail(),
            CtlAction::Rescan => {
                self.act(ControlAction::Rescan);
                false
            }
            CtlAction::MoreSettings => {
                if let Some(kind) = self.detail {
                    self.act(ControlAction::Open(detail_link(kind).1));
                }
                false
            }
            CtlAction::Help => {
                let help = self.detail.zip(self.state.as_ref()).and_then(|(kind, st)| detail_help(kind, st));
                if let Some((_, page)) = help {
                    self.act(ControlAction::Open(page));
                }
                false
            }
            CtlAction::WifiRow(_) | CtlAction::BtRow(_) | CtlAction::AccessRow(_) | CtlAction::ProjectRow(_) | CtlAction::CastRow => {
                self.row_action(a)
            }
            CtlAction::Page(i) => {
                self.page = *i;
                self.page_scroll = None;
                true
            }
            CtlAction::Settings => {
                self.act(ControlAction::Open("ms-settings:"));
                false
            }
        }
    }

    fn on_hover(&mut self, x: f32, y: f32) {
        self.over_left = x <= self.left_end_x;
        // A finger scrolls, also on its way over a card.
        let over = if touch::from_finger() { None } else { self.cards.iter().find(|(_, r)| r.contains(x, y)).map(|(s, _)| *s) };
        if over != self.over_card {
            self.over_card = over;
            self.wheel_rest = 0;
        }
    }

    fn smooth_wheel(&self) -> bool {
        self.over_card.is_none()
    }

    fn set_scroll(&mut self, offset: f32) {
        if self.detail.is_some() {
            self.detail_scroll = offset;
        } else if self.apps_open && self.over_left {
            self.apps_scroll = offset;
        } else if self.outputs_open && self.over_left {
            self.outputs_scroll = offset;
        } else {
            self.page_scroll = Some(offset);
        }
    }

    fn on_press_end(&mut self, _let_go: bool, _ctx: &mut Ctx) -> bool {
        // A drag another window took away: no last value follows.
        self.dragging = None;
        false
    }

    fn on_wheel(&mut self, delta: i32) -> bool {
        if let Some(s) = self.over_card {
            return self.wheel_slider(s, delta);
        }
        let step = delta as f32 / 120.0 * WHEEL_STEP;
        if self.detail.is_some() {
            self.detail_scroll = (self.detail_scroll - step).max(0.0);
            return true;
        }
        if self.outputs_open && self.over_left {
            self.outputs_scroll = (self.outputs_scroll - step).max(0.0);
            return true;
        }
        if self.apps_open && self.over_left {
            self.apps_scroll = (self.apps_scroll - step).max(0.0);
            return true;
        }
        let n = self.state.as_ref().map_or(1, |st| pages(tiles(st).len()));
        let page = if delta < 0 { (self.page + 1).min(n - 1) } else { self.page.saturating_sub(1) };
        let changed = page != self.page;
        self.page = page;
        self.page_scroll = None;
        changed
    }

    fn on_event(&mut self, e: &AppEvent, ctx: &mut Ctx) -> bool {
        match e {
            AppEvent::Controls(s) => {
                // Also one a closed tab's service still sent.
                if self.service.as_ref().is_none_or(|v| v.is_old(s)) {
                    return false;
                }
                self.pending = None;
                self.take(s.clone());
                true
            }
            AppEvent::Volume { level, muted, .. } => {
                let level = self.heard_volume(*level, tick_ms());
                let Some(st) = &mut self.state else { return false };
                if !matches!(self.dragging, Some((Slider::Volume, _))) {
                    st.volume = Some((level, *muted));
                }
                true
            }
            AppEvent::MicMuted(m) => {
                let Some(st) = &mut self.state else { return false };
                st.mic_muted = Some(*m);
                true
            }
            AppEvent::Brightness(b) => {
                let held = self.dragging.filter(|(s, _)| *s == Slider::Brightness).or(self.held_light(tick_ms()));
                let Some(st) = &mut self.state else { return false };
                // Windows tells of the built-in screen only.
                if held.is_none() && !matches!(st.screen, Some(Screen::External(_))) {
                    st.brightness = Some(f32::from(*b) / 100.0);
                }
                true
            }
            AppEvent::ConfigChanged => {
                let link = ctx.cfg.controls.link_contrast;
                if link != self.linked {
                    self.linked = link;
                    self.act(ControlAction::LinkContrast(link));
                }
                false
            }
            _ => false,
        }
    }
}

/// Mute glyph and volume slider rects for one row in the per-app volume list.
fn app_row_rects(body: RectF, y: f32) -> (RectF, RectF) {
    let mute = RectF { x: body.x, y: y + 15.0, w: 20.0, h: 20.0 };
    let bar = RectF { x: body.x + 24.0, y: y + 17.0, w: (body.w - 24.0).max(0.0), h: 16.0 };
    (mute, bar)
}

#[cfg(test)]
mod tests {
    #[test]
    fn quick_tiles_stay_compact_however_tall_the_island_is() {
        // #57: short, wide buttons like Windows' quick settings, centred.
        let tall = super::RectF { x: 300.0, y: 40.0, w: 330.0, h: 260.0 };
        let cells = super::tile_cells(tall);
        assert_eq!(cells.len(), super::TILES_PER_PAGE);
        for c in &cells {
            assert!(c.h - super::LABEL_H <= super::TILE_BTN_MAX_H, "button {} tall", c.h - super::LABEL_H);
            assert!(c.x >= tall.x && c.x + c.w <= tall.x + tall.w - super::DOTS_W + 0.01);
            assert!(c.y >= tall.y && c.y + c.h <= tall.y + tall.h + 0.01);
        }
        let (top, bottom) = (cells[0].y - tall.y, tall.y + tall.h - (cells[5].y + cells[5].h));
        assert!((top - bottom).abs() < 1.0, "centred: {top} above, {bottom} below");
    }

    #[test]
    fn quick_tiles_shrink_to_fit_a_short_island() {
        let short = super::RectF { x: 0.0, y: 0.0, w: 300.0, h: 120.0 };
        let cells = super::tile_cells(short);
        assert!(cells.iter().all(|c| c.y >= 0.0 && c.y + c.h <= 120.0 + 0.01));
        assert!(cells[0].h - super::LABEL_H > 20.0, "still a button");
    }

    use super::*;

    #[test]
    fn a_bluetooth_list_windows_never_gives_offers_its_troubleshooter() {
        let asked = ControlsState { list_ready: false, ..state() };
        assert_eq!(detail_empty(DetailKind::Bluetooth, &asked), "Looking…");
        assert_eq!(detail_help(DetailKind::Bluetooth, &asked), None);
        let slow = ControlsState { list_slow: true, ..asked.clone() };
        assert!(detail_empty(DetailKind::Bluetooth, &slow).starts_with("Windows hasn't found"));
        assert_eq!(detail_help(DetailKind::Bluetooth, &slow), Some(("Troubleshoot", "ms-settings:troubleshoot")));
        // Wi-Fi waits for the location question instead.
        assert_eq!(detail_help(DetailKind::Wifi, &slow), None);
        // A late list replaces it.
        let late = ControlsState { list_ready: true, ..slow };
        assert_eq!(detail_help(DetailKind::Bluetooth, &late), None);
    }

    #[test]
    fn with_location_off_the_wifi_page_says_so_and_opens_its_settings() {
        let off = ControlsState { list_ready: true, error: Some(LOCATION_OFF.into()), ..state() };
        assert_eq!(detail_empty(DetailKind::Wifi, &off), LOCATION_OFF);
        assert_eq!(detail_help(DetailKind::Wifi, &off), Some(("Location", "ms-settings:privacy-location")));
        assert_eq!(detail_help(DetailKind::Bluetooth, &off), None);
        // Another error, or none: there is nothing to turn on.
        for error in [None, Some("Windows couldn't list Wi-Fi networks".to_string())] {
            let st = ControlsState { error, ..off.clone() };
            assert_eq!(detail_empty(DetailKind::Wifi, &st), "No networks found");
            assert_eq!(detail_help(DetailKind::Wifi, &st), None);
        }
        // Where the page shows something else, the line below still says it.
        let net = super::super::wifi::WifiNet { ssid: "Home".into(), bars: 4, secure: true, connected: false };
        assert!(!location_off(DetailKind::Wifi, &ControlsState { networks: vec![net], ..off.clone() }));
        assert!(!location_off(DetailKind::Wifi, &ControlsState { wifi: Some(false), ..off.clone() }));
        assert!(!location_off(DetailKind::Wifi, &ControlsState { list_ready: false, ..off.clone() }));
        let mut c = ControlsPanel::new();
        (c.state, c.detail) = (Some(off), Some(DetailKind::Wifi));
        let mut hits = Vec::new();
        crate::ui::painter::shot::take("controls-wifi-location-off", 528, 202, |p| c.draw(p, RectF { x: 0.0, y: 0.0, w: 528.0, h: 202.0 }, &mut hits));
        assert!(hits.iter().any(|h| matches!(&h.action, Action::Ctl(CtlAction::Help))), "the button can be clicked");
    }

    fn state() -> ControlsState {
        ControlsState {
            volume: Some((0.2, false)),
            mic_muted: Some(false),
            brightness: Some(0.5),
            wifi: Some(true),
            wifi_name: Some("Home".into()),
            bluetooth: Some(false),
            ..ControlsState::default()
        }
    }

    #[test]
    fn the_wheel_over_a_card_turns_its_slider_and_elsewhere_the_pages() {
        let mut c = ControlsPanel::new();
        c.state = Some(ControlsState { volume: Some((0.5, false)), brightness: Some(0.5), ..state() });
        let area = RectF { x: 0.0, y: 0.0, w: 528.0, h: 202.0 };
        crate::ui::painter::shot::take("controls-wheel", 528, 202, |p| c.draw(p, area, &mut Vec::new()));
        let levels = |c: &ControlsPanel| {
            let st = c.state.as_ref().unwrap();
            ((st.volume.unwrap().0 * 100.0).round() as i32, (st.brightness.unwrap() * 100.0).round() as i32)
        };
        let cards = c.cards.clone();
        let over = |c: &mut ControlsPanel, r: RectF, delta: i32| {
            c.on_hover(r.x + r.w / 2.0, r.y + r.h / 2.0);
            c.on_wheel(delta)
        };
        assert!(over(&mut c, cards[0].1, 120));
        assert_eq!(levels(&c), (55, 50));
        assert!(over(&mut c, cards[1].1, -120));
        assert_eq!(levels(&c), (55, 45));
        assert!(!c.smooth_wheel(), "the pages don't glide with it");
        assert!(over(&mut c, cards[1].1, -120 * 100));
        assert_eq!(levels(&c), (55, 0), "it stops at the end");
        c.on_hover(500.0, 60.0);
        assert!(c.smooth_wheel());
        c.on_wheel(-120);
        assert_eq!(levels(&c), (55, 0), "over the tiles the sliders stay");
    }

    #[test]
    fn small_wheel_movements_add_up_to_whole_percents() {
        assert_eq!(wheel_percent(0, 120), (5, 0));
        assert_eq!(wheel_percent(0, -240), (-10, 0));
        assert_eq!(wheel_percent(0, 7), (0, 7));
        assert_eq!(wheel_percent(20, 8), (1, 4));
        assert_eq!(wheel_percent(-20, -8), (-1, -4));
    }

    #[test]
    fn late_word_of_an_older_brightness_does_not_pull_the_wheel_back() {
        let mut c = ControlsPanel::new();
        c.state = Some(state());
        assert!(c.wheel_slider(Slider::Brightness, 120));
        let (level, at) = c.asked_light.unwrap();
        assert!((level - 0.55).abs() < 1e-6);
        assert_eq!(c.held_light(at + LIGHT_ECHO_MS - 1), Some((Slider::Brightness, level)));
        assert_eq!(merged(state(), c.held_light(at)).brightness, Some(level));
        // Later on, a change made elsewhere shows again.
        assert_eq!(c.held_light(at + LIGHT_ECHO_MS), None);
        // Dragging the volume meanwhile doesn't let it go.
        c.dragging = Some((Slider::Volume, 0.3));
        c.take(ControlsState { volume: Some((0.5, false)), ..state() });
        let st = c.state.as_ref().unwrap();
        assert_eq!((st.volume, st.brightness), (Some((0.3, false)), Some(level)));
    }

    #[test]
    fn late_word_of_an_older_volume_does_not_lose_a_notch() {
        let mut c = ControlsPanel::new();
        c.state = Some(ControlsState { volume: Some((0.5, false)), ..state() });
        assert!(c.wheel_slider(Slider::Volume, 120) && c.wheel_slider(Slider::Volume, 120));
        let (level, at) = *c.asked_volume.last().unwrap();
        assert!((level - 0.6).abs() < 1e-6);
        assert_eq!(c.heard_volume(0.55, at), level, "the first notch, told late");
        assert_eq!(c.heard_volume(0.3, at), 0.3, "changed elsewhere");
        assert_eq!(c.heard_volume(0.55, at + VOLUME_ECHO_MS), 0.55, "later on also to one of those");
        // Another output has a level of its own.
        c.switching = vec![Slider::Volume, Slider::Brightness];
        assert!(!c.wheel_slider(Slider::Volume, 120) && !c.wheel_slider(Slider::Brightness, 120));
        c.take(state());
        // A slider being dragged stays with the pointer, whatever the wheel does.
        c.dragging = Some((Slider::Volume, 0.4));
        assert!(!c.wheel_slider(Slider::Volume, 120) && !c.wheel_slider(Slider::Brightness, 120));
        assert_eq!(c.dragging, Some((Slider::Volume, 0.4)));
    }

    #[test]
    fn the_brightness_kept_is_the_last_one_and_only_this_screens() {
        let on = |screen, level| ControlsState { brightness: Some(level), screen: Some(screen), screens: 2, ..state() };
        let mut c = ControlsPanel::new();
        c.state = Some(on(Screen::BuiltIn, 0.5));
        let light = |c: &ControlsPanel| c.state.as_ref().unwrap().brightness;
        assert!(c.wheel_slider(Slider::Brightness, 120));
        // Dragged elsewhere right after: that is what counts.
        assert!(c.slide(Slider::Brightness, 0.2, false) && c.slide(Slider::Brightness, 0.2, true));
        c.take(on(Screen::BuiltIn, 0.55));
        assert_eq!(light(&c), Some(0.2));
        // A drag another window took away doesn't bring back the one before it.
        assert!(c.slide(Slider::Brightness, 0.4, false));
        c.dragging = None;
        c.take(on(Screen::BuiltIn, 0.4));
        assert_eq!(light(&c), Some(0.4));
        // The next screen starts from its own, once that is known.
        c.switching.push(Slider::Brightness);
        assert!(!c.wheel_slider(Slider::Brightness, 120));
        c.take(on(Screen::External(0), 0.8));
        assert_eq!(light(&c), Some(0.8));
        // A change that failed isn't kept either.
        assert!(c.wheel_slider(Slider::Brightness, 120));
        c.take(ControlsState { error: Some("no".into()), ..on(Screen::External(0), 0.8) });
        assert_eq!(light(&c), Some(0.8));
    }

    #[test]
    fn slider_values_go_out_at_most_every_33ms_but_always_on_release() {
        assert!(should_send(None, 1000, false));
        assert!(!should_send(Some(1000), 1020, false));
        assert!(should_send(Some(1000), 1033, false));
        assert!(should_send(Some(1000), 1001, true));
    }

    #[test]
    fn incoming_state_keeps_the_value_being_dragged() {
        let got = merged(state(), Some((Slider::Volume, 0.8)));
        assert_eq!(got.volume, Some((0.8, false)));
        assert_eq!(got.brightness, Some(0.5));
        let got = merged(state(), Some((Slider::Brightness, 0.1)));
        assert_eq!(got.brightness, Some(0.1));
        assert_eq!(merged(state(), None), state());
    }

    #[test]
    fn volume_icon_follows_level_and_mute() {
        assert_eq!(volume_glyph(0.5, true), GLYPH_MUTE);
        assert_eq!(volume_glyph(0.0, false), GLYPH_MUTE);
        assert_eq!(volume_glyph(0.1, false), GLYPH_VOLUME[1]);
        assert_eq!(volume_glyph(1.0, false), GLYPH_VOLUME[3]);
    }

    #[test]
    fn tiles_follow_windows_order_on_two_pages_without_power_mode() {
        let t = tiles(&state());
        let ids: Vec<TileId> = t.iter().map(|t| t.id).collect();
        assert_eq!(
            ids,
            [
                TileId::Wifi,
                TileId::Bluetooth,
                TileId::Airplane,
                TileId::Accessibility,
                TileId::EnergySaver,
                TileId::LiveCaptions,
                TileId::NightLight,
                TileId::Hotspot,
                TileId::Nearby,
                TileId::Cast,
                TileId::Project,
                TileId::Mic,
            ]
        );
        assert_eq!(pages(t.len()), 2);
    }

    #[test]
    fn wifi_tile_shows_the_network_name_only_while_on() {
        assert_eq!(tiles(&state())[0].label, "Home");
        let off = ControlsState { wifi: Some(false), ..state() };
        assert_eq!(tiles(&off)[0].label, "Wi-Fi");
        assert_eq!(tiles(&off)[0].state, TileState::Off);
    }

    #[test]
    fn missing_hardware_is_greyed_and_a_flip_does_nothing() {
        let mut st = state();
        assert_eq!(tiles(&st)[7].state, TileState::Missing);
        assert_eq!(flip(&mut st, TileId::Hotspot), None);
        assert_eq!(flip(&mut st, TileId::Bluetooth), Some(ControlAction::Bluetooth(true)));
        assert_eq!(st.bluetooth, Some(true));
        assert_eq!(flip(&mut st, TileId::Mic), Some(ControlAction::MicMute(true)));
    }

    #[test]
    fn wifi_page_puts_the_connected_network_first_with_disconnect() {
        use super::super::wifi::WifiNet;
        let st = ControlsState {
            networks: vec![
                WifiNet { ssid: "Home".into(), bars: 4, secure: true, connected: true },
                WifiNet { ssid: "Cafe".into(), bars: 2, secure: false, connected: false },
            ],
            ..state()
        };
        let rows = detail_rows(DetailKind::Wifi, &st, Some("Cafe"));
        assert_eq!(rows[0].control, RowControl::Button("Disconnect"));
        assert_eq!(rows[0].sub.as_deref(), Some("Connected, secured"));
        assert!(rows[0].selected);
        assert_eq!(rows[1].control, RowControl::Button("Connect"));
        assert_eq!(rows[1].sub.as_deref(), Some("Working on it…"));
        assert_eq!(rows[1].action, Some(CtlAction::WifiRow(1)));
    }

    #[test]
    fn a_connected_bluetooth_device_shows_its_battery_beside_connected() {
        use super::super::bluetooth::BtDevice;
        let dev = |name: &str, connected| BtDevice { address: name.into(), name: name.into(), connected, audio: true };
        let st = ControlsState { bt_devices: vec![dev("Buds", true), dev("Speaker", false)], bt_connected: Some(("Buds".into(), Some(80))), ..state() };
        let rows = detail_rows(DetailKind::Bluetooth, &st, None);
        assert_eq!(rows[0].sub.as_deref(), Some("Connected \u{00B7} 80%"));
        assert_eq!(rows[1].sub.as_deref(), Some("Paired"));
        // Not known yet: just connected.
        let unknown = ControlsState { bt_connected: Some(("Buds".into(), None)), ..st };
        assert_eq!(detail_rows(DetailKind::Bluetooth, &unknown, None)[0].sub.as_deref(), Some("Connected"));
    }

    #[test]
    fn project_page_lists_four_modes_and_marks_the_current_one() {
        let st = ControlsState { project: Some(ProjectMode::Extend), ..state() };
        let rows = detail_rows(DetailKind::Project, &st, None);
        assert_eq!(rows.len(), 4);
        assert_eq!(rows.iter().filter(|r| r.selected).map(|r| r.title.as_str()).collect::<Vec<_>>(), ["Extend"]);
    }

    #[test]
    fn accessibility_page_has_switches_and_skips_missing_items() {
        let mut st = state();
        st.access.magnifier = Some(true);
        st.access.sticky_keys = Some(false);
        let rows = detail_rows(DetailKind::Accessibility, &st, None);
        let got: Vec<(&str, RowControl)> = rows.iter().map(|r| (r.title.as_str(), r.control.clone())).collect();
        assert_eq!(got, [("Magnifier", RowControl::Switch(true)), ("Sticky keys", RowControl::Switch(false))]);
    }

    #[test]
    fn the_more_arrow_opens_a_page_for_wifi_bluetooth_accessibility_cast_and_project() {
        for id in [TileId::Wifi, TileId::Bluetooth, TileId::Accessibility, TileId::Cast, TileId::Project] {
            assert!(detail_kind_of(id).is_some(), "{id:?}");
        }
        assert_eq!(detail_kind_of(TileId::EnergySaver), None);
    }

    #[test]
    fn energy_saver_is_a_switch_that_flips_in_place_not_a_settings_link() {
        let mut st = ControlsState { energy_saver: Some(false), ..state() };
        assert_eq!(tiles(&st)[4].kind, TileKind::Switch);
        assert_eq!(flip(&mut st, TileId::EnergySaver), Some(ControlAction::EnergySaver(true)));
        assert_eq!(st.energy_saver, Some(true));
    }

    #[test]
    fn battery_icon_tracks_level_and_charging() {
        assert_eq!(battery_glyph(100, false), GLYPH_BATTERY_FULL);
        assert_eq!(battery_glyph(83, true), char::from_u32(GLYPH_CHARGING_0 + 8).unwrap());
        assert_eq!(battery_glyph(4, false), char::from_u32(GLYPH_BATTERY_0).unwrap());
    }

    #[test]
    fn a_charging_battery_is_green_on_every_theme() {
        let cfg = crate::config::Config::default();
        for (name, theme) in &cfg.themes {
            assert_eq!(battery_color(false, theme), theme.text, "{name}");
            let want = if name == "light" { CHARGING_ON_LIGHT } else { CHARGING };
            assert_eq!(battery_color(true, theme), want, "{name}");
        }
    }

    #[test]
    #[ignore = "a picture for the README"]
    fn picture_controls() {
        let mut c = ControlsPanel::new();
        c.state = Some(ControlsState {
            volume: Some((0.62, false)),
            brightness: Some(0.8),
            bluetooth: Some(true),
            airplane: Some(false),
            energy_saver: Some(false),
            night_light: Some(true),
            hotspot: Some(false),
            nearby: Some(false),
            battery: Some((84, false)),
            outputs: vec![crate::controls::audio::Output { id: String::new(), name: "Speakers".into(), default: true }],
            ..state()
        });
        crate::ui::painter::shot::tab(PanelId::Controls, |p, area, hits| c.draw(p, area, hits));
    }

    /// A desktop PC on a cable: no radios, battery, microphone or brightness.
    #[test]
    fn a_pc_without_any_of_it_shows_grey_tiles_that_do_nothing() {
        let mut c = ControlsPanel::new();
        c.state = Some(ControlsState { volume: Some((0.4, false)), ..ControlsState::default() });
        let mut hits = Vec::new();
        crate::ui::painter::shot::take("controls-bare", 528, 202, |p| c.draw(p, RectF { x: 0.0, y: 0.0, w: 528.0, h: 202.0 }, &mut hits));
        let has = |a: CtlAction| hits.iter().any(|h| matches!(&h.action, Action::Ctl(b) if *b == a));
        for id in [TileId::Wifi, TileId::Bluetooth, TileId::Airplane, TileId::EnergySaver] {
            assert!(!has(CtlAction::Toggle(id)) && !has(CtlAction::More(id)), "{id:?}");
        }
        assert!(has(CtlAction::Toggle(TileId::LiveCaptions)));
        // What there is fills the first places.
        let order = present_first(tiles(c.state.as_ref().unwrap()));
        let ids: Vec<TileId> = order.iter().take(5).map(|t| t.id).collect();
        assert_eq!(ids, [TileId::Accessibility, TileId::LiveCaptions, TileId::Cast, TileId::Project, TileId::Wifi]);
    }

    #[test]
    fn the_brightness_slider_has_room_below_it_in_its_card() {
        // The open island's usual left column (the default 260 tall island).
        let left = RectF { x: 0.0, y: 0.0, w: 220.0, h: 166.0 };
        let (v, b) = left_cards(left);
        assert_eq!(v.h, VOLUME_CARD_H, "no empty space under the output");
        assert_eq!(b.y + b.h, left.y + left.h);
        // The slider's knob stands out of its bar: it keeps clear of the edge.
        assert!(b.h - BRIGHTNESS_BODY_H >= 2.0 * CARD_PAD, "{}", b.h);
    }

    #[test]
    fn both_sliders_stay_in_their_cards_at_every_island_height() {
        // Open heights from 200 to 400 leave the column 106 to 306.
        for tall in (106..=306).step_by(10) {
            let left = RectF { x: 0.0, y: 0.0, w: 220.0, h: tall as f32 };
            let (v, b) = left_cards(left);
            assert_eq!(b.y + b.h, left.h, "{tall}");
            // Outputs and apps stay in reach from an open height of 240 on.
            assert_eq!(v.h >= VOLUME_CARD_LOW_H, tall >= 146, "{tall}");
            let sliders = if tall >= 146 { vec![b] } else { vec![v, b] };
            for c in sliders {
                let (pad, gap) = spread(c.h);
                assert!(pad >= 2.0 && gap >= 1.0, "{tall}: {pad} {gap}");
                assert!(pad + CARD_ICON + gap + BAR_H <= c.h - 2.0, "{tall}: the slider leaves its card");
            }
        }
    }

    #[test]
    fn a_low_island_draws_both_sliders_above_the_footer() {
        let mut c = ControlsPanel::new();
        c.state = Some(ControlsState { volume: Some((0.0, true)), brightness: Some(1.0), battery: Some((100, true)), screen: Some(Screen::BuiltIn), screens: 2, ..state() });
        for h in [142u32, 162, 182, 202] {
            let area = RectF { x: 0.0, y: 0.0, w: 528.0, h: h as f32 };
            let mut hits = Vec::new();
            crate::ui::painter::shot::take(&format!("controls-low-{h}"), 528, h, |p| c.draw(p, area, &mut hits));
            let foot = area.h - FOOT_H;
            let sliders: Vec<RectF> = hits.iter().filter(|x| matches!(x.action, Action::Ctl(CtlAction::Slider(_)))).map(|x| x.rect).collect();
            assert_eq!(sliders.len(), 2, "{h}");
            assert!(sliders.iter().all(|s| s.y + s.h <= foot), "{h}: {sliders:?}");
        }
    }

    #[test]
    fn the_brightness_percentage_has_room_beside_the_slider_with_several_screens() {
        let row = RectF { x: 14.0, y: 50.0, w: 192.0, h: BAR_H };
        assert_eq!(brightness_bar(row, false), row);
        let bar = brightness_bar(row, true);
        assert_eq!((bar.x, bar.w), (row.x, row.w - PERCENT_W));
    }

    #[test]
    fn the_screen_chip_shows_only_with_two_screens_and_switches_them() {
        let mut c = ControlsPanel::new();
        let mut hits = Vec::new();
        let area = RectF { x: 0.0, y: 0.0, w: 528.0, h: 202.0 };
        let switch = |hits: &Vec<HitRegion>| hits.iter().any(|h| matches!(&h.action, Action::Ctl(CtlAction::SwitchScreen)));
        c.state = Some(ControlsState { brightness: Some(0.5), screen: Some(Screen::BuiltIn), screens: 1, ..state() });
        crate::ui::painter::shot::take("controls-one-screen", 528, 202, |p| c.draw(p, area, &mut hits));
        assert!(!switch(&hits));
        hits.clear();
        c.state = Some(ControlsState { brightness: Some(0.5), screen: Some(Screen::External(0)), screens: 2, ..state() });
        crate::ui::painter::shot::take("controls-two-screens", 528, 202, |p| c.draw(p, area, &mut hits));
        assert!(switch(&hits));
        assert_eq!(screen_name(Screen::External(1)), "Screen 2");
    }

    #[test]
    fn the_round_button_switches_to_a_monitors_contrast() {
        let area = RectF { x: 0.0, y: 0.0, w: 528.0, h: 202.0 };
        let on = |screen, contrast| ControlsState { brightness: Some(0.5), contrast, screen: Some(screen), screens: 2, ..state() };
        let mut c = ControlsPanel::new();
        let draw = |c: &mut ControlsPanel, name: &str| {
            let mut hits = Vec::new();
            crate::ui::painter::shot::take(name, 528, 202, |p| c.draw(p, area, &mut hits));
            let has = |a: CtlAction| hits.iter().any(|h| matches!(&h.action, Action::Ctl(b) if *b == a));
            (has(CtlAction::SwitchLight), has(CtlAction::Slider(Slider::Brightness)), has(CtlAction::Slider(Slider::Contrast)))
        };
        c.state = Some(on(Screen::External(0), Contrast::At(0.7)));
        assert_eq!(draw(&mut c, "controls-light"), (true, true, false), "brightness first");
        c.contrast_shown = true;
        assert_eq!(draw(&mut c, "controls-contrast"), (true, false, true));
        // The wheel over the card turns the slider that is there.
        let card = c.cards[1].1;
        c.on_hover(card.x + 30.0, card.y + 20.0);
        assert!(c.on_wheel(120));
        let st = c.state.as_ref().unwrap();
        assert_eq!((st.contrast, st.brightness), (Contrast::At(0.75), Some(0.5)));
        // None on this one: no slider, and the way back stays.
        c.state = Some(on(Screen::External(1), Contrast::Missing));
        assert_eq!(draw(&mut c, "controls-no-contrast"), (true, false, false));
        assert!(!c.slide(Slider::Contrast, 0.2, true));
        // The built-in screen has none at all.
        c.state = Some(on(Screen::BuiltIn, Contrast::Missing));
        assert_eq!(draw(&mut c, "controls-built-in"), (false, true, false));
    }

    #[test]
    fn the_chain_makes_one_slider_change_both() {
        let area = RectF { x: 0.0, y: 0.0, w: 528.0, h: 202.0 };
        let on = |contrast, screens| ControlsState { brightness: Some(0.5), contrast, screen: Some(Screen::External(0)), screens, ..state() };
        let mut c = ControlsPanel::new();
        let draw = |c: &mut ControlsPanel, name: &str| {
            let mut hits = Vec::new();
            crate::ui::painter::shot::take(name, 528, 202, |p| c.draw(p, area, &mut hits));
            let at = |a: CtlAction| hits.iter().find(|h| matches!(&h.action, Action::Ctl(b) if *b == a)).map(|h| h.rect);
            (at(CtlAction::LinkLight), at(CtlAction::SwitchLight), at(CtlAction::SwitchScreen), at(CtlAction::Slider(Slider::Brightness)))
        };
        for (screens, name) in [(1, "controls-link-one"), (2, "controls-link-off")] {
            c.state = Some(on(Contrast::At(0.7), screens));
            let (link, switch, chip, _) = draw(&mut c, name);
            let link = link.expect("the chain");
            assert!(switch.is_some() && chip.is_none_or(|r| r.y + r.h <= link.y), "{link:?} {chip:?}");
        }
        // Linked from the contrast's slider, the brightness has the card again.
        (c.contrast_shown, c.linked) = (true, true);
        let (link, switch, _, slider) = draw(&mut c, "controls-link-on");
        assert!(link.is_some() && switch.is_none() && slider.is_some());
        // A monitor without a contrast has nothing to link.
        c.state = Some(on(Contrast::Missing, 2));
        assert_eq!(draw(&mut c, "controls-link-none").0, None);
    }

    #[test]
    fn a_contrast_being_dragged_keeps_its_place() {
        let incoming = ControlsState { contrast: Contrast::At(0.1), ..state() };
        let got = merged(incoming, Some((Slider::Contrast, 0.7)));
        assert_eq!((got.contrast, got.brightness), (Contrast::At(0.7), Some(0.5)));
        assert_eq!(merged(state(), Some((Slider::Contrast, 0.7))).contrast, Contrast::Unasked);
    }

    #[test]
    fn an_app_slider_being_dragged_keeps_its_place() {
        let app = |level| crate::controls::audio::AppVolume { key: "k".into(), name: "App".into(), level, ..Default::default() };
        let incoming = ControlsState { apps: vec![app(0.1)], ..state() };
        assert_eq!(merged(incoming, Some((Slider::App(0), 0.7))).apps[0].level, 0.7);
    }

    #[test]
    fn five_outputs_fit_at_once_and_more_scroll_into_reach() {
        let out = |i| crate::controls::audio::Output { id: format!("id-{i}"), name: format!("Device {i}"), default: i == 6 };
        let mut c = ControlsPanel::new();
        c.state = Some(ControlsState { outputs: (0..7).map(out).collect(), ..state() });
        c.outputs_open = true;
        let area = RectF { x: 0.0, y: 0.0, w: 528.0, h: 202.0 };
        let mut hits = Vec::new();
        crate::ui::painter::shot::take("controls-outputs-top", 528, 202, |p| c.draw(p, area, &mut hits));
        let picked = |hits: &[HitRegion], idx| hits.iter().any(|h| matches!(&h.action, Action::Ctl(CtlAction::PickOutput(i)) if *i == idx));
        for i in 0..5 {
            assert!(picked(&hits, i), "output {i} should be clickable without scrolling");
        }
        c.on_hover(50.0, 80.0);
        assert!(c.smooth_wheel());
        assert!(c.on_wheel(-240));
        hits.clear();
        crate::ui::painter::shot::take("controls-outputs-scrolled", 528, 202, |p| c.draw(p, area, &mut hits));
        assert!(picked(&hits, 6), "output 6 should be clickable after scrolling");
    }

    #[test]
    fn per_app_mute_glyph_and_slider_do_not_overlap_and_toggle_safely() {
        // Check geometry at the minimum open island width (520 DIP).
        let body = RectF { x: 14.0, y: 36.0, w: crate::layout::OPEN_WIDTH_MIN - 28.0, h: 150.0 };
        let (mute, bar) = app_row_rects(body, body.y);
        assert!(mute.x >= body.x && mute.x + mute.w <= bar.x, "mute button sits left of slider without overlap");
        assert!(bar.x + bar.w <= body.x + body.w + 1e-4 && bar.w > 100.0, "slider stays inside body");
        assert!(mute.y >= body.y && mute.y + mute.h <= body.y + APP_ROW_H);

        let app = |k: &str, name: &str, muted| crate::controls::audio::AppVolume {
            key: k.into(),
            name: name.into(),
            level: 0.6,
            muted,
            ..Default::default()
        };
        let mut c = ControlsPanel::new();
        c.state = Some(ControlsState { apps: vec![app("a.exe", "Alpha", false), app("b.exe", "Beta", true)], ..state() });
        c.apps_open = true;
        let area = RectF { x: 0.0, y: 0.0, w: crate::layout::OPEN_WIDTH_MIN, h: 202.0 };
        let mut hits = Vec::new();
        crate::ui::painter::shot::take("controls-apps-mute", 520, 202, |p| c.draw(p, area, &mut hits));
        assert!(hits.iter().any(|h| !h.drag && matches!(h.action, Action::Ctl(CtlAction::AppMute(0)))));
        assert!(hits.iter().any(|h| !h.drag && matches!(h.action, Action::Ctl(CtlAction::AppMute(1)))));

        // Toggle muting optimistically and safely ignore out-of-bounds indices.
        assert!(c.toggle_app_mute(0));
        assert!(c.state.as_ref().unwrap().apps[0].muted);
        assert!(c.toggle_app_mute(1));
        assert!(!c.state.as_ref().unwrap().apps[1].muted);
        assert!(!c.toggle_app_mute(99));
    }

    #[test]
    fn long_tile_labels_keep_their_battery_suffix_visible() {
        let r = RectF { x: 10.0, y: 20.0, w: 88.0, h: 18.0 };
        assert_eq!(tile_label_rects(r, 30.0, 32.0), None);
        let (left, right) = tile_label_rects(r, 140.0, 32.0).unwrap();
        assert_eq!((left.x, left.w), (10.0, 56.0));
        assert_eq!((right.x, right.w), (66.0, 32.0));
        let (left, right) = tile_label_rects(r, 50.0, 120.0).unwrap();
        assert_eq!(left.w, 0.0);
        assert_eq!((right.x, right.w), (10.0, 88.0));
    }
}
