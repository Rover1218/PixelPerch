//! Pure layout of one dock: Start and the app icons, a divider, then the
//! status items in the chosen order and the Show desktop strip.
//!
//! A dock lays out along its length: left to right on a bottom or top
//! dock, top to bottom on a left or right one. Below, "along" sizes are
//! measured that way; every cell spans the dock's full thickness, and
//! positions are relative to the dock's own corner.

use crate::config::{DEFAULT_STATUS_ORDER, STATUS_ITEMS, StatusItem};
use crate::layout::RectF;

/// Space before the first cell and after the last.
pub const DOCK_PAD: f32 = 6.0;
pub const BUTTON_W: f32 = 36.0;
/// The slot holding the thin line between the apps and the rest.
pub const DIVIDER: f32 = 13.0;
pub const CHEVRON_W: f32 = 26.0;
pub const TRAY_W: f32 = 30.0;
/// Battery icon and percentage, side by side (stacked on a vertical dock).
pub const BATTERY_LEN: f32 = 62.0;
pub const BATTERY_LEN_V: f32 = 40.0;
/// Time over date (the short two-line clock on a vertical dock).
pub const CLOCK_LEN: f32 = 74.0;
pub const CLOCK_LEN_V: f32 = 40.0;
/// One wireless device: its picture beside its battery's percentage (over it
/// down a side).
pub const DEVICE_LEN: f32 = 56.0;
pub const DEVICE_LEN_V: f32 = 40.0;
/// Codex's logo, or another's, and a bar for each limit (over a percentage down a side).
pub const CODEX_LEN: f32 = 132.0;
pub const CODEX_LEN_V: f32 = 44.0;
/// DeepSeek's logo beside what is left there (over it down a side).
pub const BALANCE_LEN: f32 = 84.0;
pub const BALANCE_LEN_V: f32 = 44.0;
/// The weather: its picture beside the degrees over today's high and low
/// (just the degrees, under it, down a side).
pub const WEATHER_LEN: f32 = 96.0;
pub const WEATHER_LEN_V: f32 = 44.0;
/// The keyboard language: three letters over two (one line down a side).
pub const LANG_LEN: f32 = 48.0;
pub const LANG_LEN_V: f32 = 36.0;
/// The network's speed beside its icon (under it down a side), when it
/// always shows.
pub const SPEED_LEN: f32 = 46.0;
pub const SPEED_LEN_V: f32 = 34.0;
/// The speed on its own, with the network icon turned off.
pub const SPEED_ALONE_LEN: f32 = 52.0;
/// The strip that shows the desktop, at the very end.
pub const DESKTOP_W: f32 = 22.0;

/// Where everything on one dock goes (DIPs, from the dock's corner).
#[derive(Clone, Debug, PartialEq, Default)]
pub struct DockParts {
    /// The dock's length.
    pub len: f32,
    pub start: RectF,
    /// None when it's switched off.
    pub search: Option<RectF>,
    pub tasks: Vec<RectF>,
    /// Shown when not every app fits; lists the rest.
    pub more: Option<RectF>,
    pub divider: RectF,
    /// The "^" button for tray icons kept off the dock.
    pub chevron: Option<RectF>,
    pub tray: Vec<RectF>,
    /// None on a PC without a microphone, or when it's switched off.
    pub mic: Option<RectF>,
    /// Only with more than one keyboard language.
    pub lang: Option<RectF>,
    /// The network: its speed on a click.
    pub net: Option<RectF>,
    /// The speaker: its level, the volume on a click (#37).
    pub sound: Option<RectF>,
    /// Quick settings, on a PC without a battery.
    pub quick: Option<RectF>,
    /// None on a PC without a battery.
    pub battery: Option<RectF>,
    /// Only when it's switched on and its place is known.
    pub weather: Option<RectF>,
    /// Only when it's switched on and a wireless device answers.
    pub devices: Option<RectF>,
    /// Only when it's switched on and Codex has noted its limits.
    pub codex: Option<RectF>,
    /// Only when it's switched on and Claude Code told Claude's limits.
    pub claude: Option<RectF>,
    /// Only when they are switched on and their limits, or balance, known.
    pub gemini: Option<RectF>,
    pub opencode: Option<RectF>,
    pub deepseek: Option<RectF>,
    /// Only when it's switched on (the notch shows the time too).
    pub clock: Option<RectF>,
    /// Room kept for HORUS' mini bar, which draws itself over it.
    pub horus: Option<RectF>,
    /// Room kept for theHUB's mini bar, which draws itself over it.
    pub hub: Option<RectF>,
    /// The "Show desktop" strip, when it's switched on.
    pub desktop: Option<RectF>,
}

impl DockParts {
    /// The system buttons on the dock, in their order along it. The tray
    /// icons are no button of their own: they are dragged among themselves.
    pub fn sys_cells(&self, order: &[StatusItem]) -> Vec<(StatusItem, RectF)> {
        order.iter().filter_map(|s| self.sys_cell(*s).map(|r| (*s, r))).collect()
    }

    /// What shares a box when the items beside the clock have one each: a
    /// widget is alone in its own, plain icons in a row are together. The tray
    /// icons, which bring looks of their own, have none.
    pub fn bubbles(&self, vertical: bool) -> Vec<RectF> {
        let along = |r: &RectF| if vertical { (r.y, r.h) } else { (r.x, r.w) };
        let mut cells = self.sys_cells(&DEFAULT_STATUS_ORDER);
        cells.sort_by(|a, b| along(&a.1).0.total_cmp(&along(&b.1).0));
        let icon = |s: StatusItem| matches!(s, StatusItem::Mic | StatusItem::Network | StatusItem::Sound | StatusItem::Quick);
        let mut out: Vec<(bool, RectF)> = Vec::new();
        for (s, r) in cells {
            match out.last_mut() {
                // Side by side: with a tray icon between them they are apart.
                Some((true, last)) if icon(s) && (along(last).0 + along(last).1 - along(&r).0).abs() < 0.5 => {
                    if vertical { last.h += r.h } else { last.w += r.w }
                }
                _ => out.push((icon(s), r)),
            }
        }
        out.into_iter().map(|(_, r)| r).collect()
    }

    fn sys_cell(&self, s: StatusItem) -> Option<RectF> {
        match s {
            StatusItem::Tray => None,
            StatusItem::Mic => self.mic,
            StatusItem::Language => self.lang,
            StatusItem::Network => self.net,
            StatusItem::Sound => self.sound,
            StatusItem::Quick => self.quick,
            StatusItem::Battery => self.battery,
            StatusItem::Weather => self.weather,
            StatusItem::Devices => self.devices,
            StatusItem::Codex => self.codex,
            StatusItem::Claude => self.claude,
            StatusItem::Gemini => self.gemini,
            StatusItem::OpenCode => self.opencode,
            StatusItem::DeepSeek => self.deepseek,
            StatusItem::Clock => self.clock,
        }
    }
}

/// What a dock holds besides Start.
#[derive(Clone, Copy, Debug)]
pub struct Contents {
    /// Start's button switched off: it takes no room (#40).
    pub no_start: bool,
    pub search: bool,
    pub tasks: usize,
    pub tray: usize,
    pub chevron: bool,
    pub mic: bool,
    pub lang: bool,
    /// The network's icon.
    pub net: bool,
    /// The network's speed always shows: beside its icon, or alone.
    pub net_speed: bool,
    pub sound: bool,
    pub quick: bool,
    pub battery: bool,
    pub weather: bool,
    /// How many wireless devices show their battery.
    pub devices: usize,
    pub codex: bool,
    pub claude: bool,
    pub gemini: bool,
    pub opencode: bool,
    pub deepseek: bool,
    pub clock: bool,
    /// Room for HORUS' mini bar (DIP along the dock); 0 for none.
    pub horus: f32,
    /// Room for theHUB's mini bar (DIP along the dock); 0 for none.
    pub hub: f32,
    pub desktop: bool,
    pub status_order: [StatusItem; STATUS_ITEMS],
}

impl Contents {
    const EMPTY: Self = Self {
        no_start: false, search: false, tasks: 0, tray: 0, chevron: false,
        mic: false, lang: false, net: false, net_speed: false, sound: false,
        quick: false, battery: false, weather: false, devices: 0, codex: false, claude: false, gemini: false, opencode: false, deepseek: false, clock: false, horus: 0.0, hub: 0.0, desktop: false,
        status_order: DEFAULT_STATUS_ORDER,
    };
}

/// So many apps keep their buttons before the widgets do.
const APPS_FIRST: usize = 4;

impl Contents {
    /// Without the next widget to go when the dock is too short; `None` once
    /// all are gone.
    fn with_a_widget_less(self) -> Option<Self> {
        match self {
            Self { weather: true, .. } => Some(Self { weather: false, ..self }),
            Self { devices: 1.., .. } => Some(Self { devices: 0, ..self }),
            Self { deepseek: true, .. } => Some(Self { deepseek: false, ..self }),
            Self { opencode: true, .. } => Some(Self { opencode: false, ..self }),
            Self { gemini: true, .. } => Some(Self { gemini: false, ..self }),
            Self { codex: true, .. } => Some(Self { codex: false, ..self }),
            Self { claude: true, .. } => Some(Self { claude: false, ..self }),
            // The user locked it there, so it is the last to go.
            Self { horus, .. } if horus > 0.0 => Some(Self { horus: 0.0, ..self }),
            _ => None,
        }
    }
}

impl Default for Contents {
    fn default() -> Self {
        Self::EMPTY
    }
}

/// Lays out a dock `thick` DIPs thick that may be at most `max_len` long,
/// with Start's and the apps' buttons `button` long.
pub fn layout_dock(thick: f32, max_len: f32, vertical: bool, contents: Contents, button: f32) -> DockParts {
    let Contents { no_start, search, tasks, tray, chevron, mic, lang, net, net_speed, sound, quick, battery, weather, devices, codex, claude, gemini, opencode, deepseek, clock, horus, hub, desktop, status_order } = contents;
    let cell = |at: f32, size: f32| {
        if vertical { RectF { x: 0.0, y: at, w: thick, h: size } } else { RectF { x: at, y: 0.0, w: size, h: thick } }
    };
    let (battery_len, clock_len) = if vertical { (BATTERY_LEN_V, CLOCK_LEN_V) } else { (BATTERY_LEN, CLOCK_LEN) };
    let battery_len = if battery { battery_len } else { 0.0 };
    let clock_len = if clock { clock_len } else { 0.0 };
    let weather_len = match (weather, vertical) {
        (false, _) => 0.0,
        (true, false) => WEATHER_LEN,
        (true, true) => WEATHER_LEN_V,
    };
    let devices_len = devices as f32 * if vertical { DEVICE_LEN_V } else { DEVICE_LEN };
    let limits_len = if vertical { CODEX_LEN_V } else { CODEX_LEN };
    let codex_len = if codex { limits_len } else { 0.0 };
    let claude_len = if claude { limits_len } else { 0.0 };
    let gemini_len = if gemini { limits_len } else { 0.0 };
    let opencode_len = if opencode { limits_len } else { 0.0 };
    let deepseek_len = match (deepseek, vertical) {
        (false, _) => 0.0,
        (true, false) => BALANCE_LEN,
        (true, true) => BALANCE_LEN_V,
    };
    // With nothing after it, there is nothing to divide.
    let (horus_len, hub_len) = (horus.max(0.0), hub.max(0.0));
    let divider_len = if tray > 0 || chevron || mic || lang || net || sound || quick || battery || weather || devices > 0 || codex || claude || gemini || opencode || deepseek || clock || horus_len > 0.0 || hub_len > 0.0 || desktop { DIVIDER } else { 0.0 };
    let desktop_len = if desktop { DESKTOP_W } else { 0.0 };
    let mic_len = if mic { TRAY_W } else { 0.0 };
    let net_len = match (net, net_speed, vertical) {
        (_, false, _) => TRAY_W,
        (true, true, false) => TRAY_W + SPEED_LEN,
        (true, true, true) => TRAY_W + SPEED_LEN_V,
        (false, true, false) => SPEED_ALONE_LEN,
        (false, true, true) => SPEED_LEN_V,
    };
    let net = net || net_speed;
    let icons_len = if net { net_len } else { 0.0 } + TRAY_W * (usize::from(sound) + usize::from(quick)) as f32;
    let lang_len = match (lang, vertical) {
        (false, _) => 0.0,
        (true, false) => LANG_LEN,
        (true, true) => LANG_LEN_V,
    };
    let tail = divider_len + if chevron { CHEVRON_W } else { 0.0 } + TRAY_W * tray as f32 + mic_len + lang_len + icons_len + battery_len + weather_len + devices_len + codex_len + claude_len + gemini_len + opencode_len + deepseek_len + clock_len + horus_len + hub_len + desktop_len;
    let search_len = if search { button } else { 0.0 };
    let start_len = if no_start { 0.0 } else { button };
    let fixed = DOCK_PAD + start_len + search_len + tail + DOCK_PAD;

    // The apps come first: on a short dock the widgets make room for them.
    if fixed + button * tasks.min(APPS_FIRST) as f32 > max_len
        && let Some(less) = contents.with_a_widget_less()
    {
        return layout_dock(thick, max_len, vertical, less, button);
    }

    // When the apps don't fit, keep a slot for "more".
    let (shown, more) = if fixed + button * tasks as f32 <= max_len {
        (tasks, false)
    } else {
        ((((max_len - fixed - button) / button).floor().max(0.0) as usize).min(tasks), true)
    };

    let mut at = DOCK_PAD;
    let mut take = |size: f32| {
        let r = cell(at, size);
        at += size;
        r
    };
    let start = take(start_len);
    let search = search.then(|| take(search_len));
    let task_cells = (0..shown).map(|_| take(button)).collect();
    let more = more.then(|| take(button));
    let divider = take(divider_len);
    let mut parts = DockParts { start, search, tasks: task_cells, more, divider, ..DockParts::default() };
    for item in status_order {
        match item {
            StatusItem::Tray => {
                parts.chevron = chevron.then(|| take(CHEVRON_W));
                parts.tray = (0..tray).map(|_| take(TRAY_W)).collect();
            }
            StatusItem::Mic => parts.mic = mic.then(|| take(mic_len)),
            StatusItem::Language => parts.lang = lang.then(|| take(lang_len)),
            StatusItem::Network => parts.net = net.then(|| take(net_len)),
            StatusItem::Sound => parts.sound = sound.then(|| take(TRAY_W)),
            StatusItem::Quick => parts.quick = quick.then(|| take(TRAY_W)),
            StatusItem::Battery => parts.battery = battery.then(|| take(battery_len)),
            StatusItem::Devices => parts.devices = (devices > 0).then(|| take(devices_len)),
            StatusItem::Codex => parts.codex = codex.then(|| take(codex_len)),
            StatusItem::Claude => parts.claude = claude.then(|| take(claude_len)),
            StatusItem::Gemini => parts.gemini = gemini.then(|| take(gemini_len)),
            StatusItem::OpenCode => parts.opencode = opencode.then(|| take(opencode_len)),
            StatusItem::DeepSeek => parts.deepseek = deepseek.then(|| take(deepseek_len)),
            StatusItem::Weather => parts.weather = weather.then(|| take(weather_len)),
            StatusItem::Clock => parts.clock = clock.then(|| take(clock_len)),
        }
    }
    parts.horus = (horus_len > 0.0).then(|| take(horus_len));
    parts.hub = (hub_len > 0.0).then(|| take(hub_len));
    parts.desktop = desktop.then(|| take(desktop_len));
    parts.len = at + DOCK_PAD;
    parts
}

/// The same dock stretched to `span` (DIP): Start and the apps
/// centred on it, and from the divider on at its far end, as Windows'
/// taskbar has them. Apps that can't be centred stop before the divider.
/// With `from_start`, Start and the apps stay at the top (or left) end instead,
/// and new apps are added after the last one, so no gap opens before them.
pub fn stretch(parts: &DockParts, span: f32, vertical: bool, from_start: bool) -> DockParts {
    let room = span - parts.len;
    if room <= 0.0 {
        return parts.clone();
    }
    let along = |r: &RectF| if vertical { (r.y, r.h) } else { (r.x, r.w) };
    let last = parts.more.or(parts.tasks.last().copied()).unwrap_or(parts.start);
    let (from, _) = along(&parts.start);
    let (at, len) = along(&last);
    let head = if from_start { 0.0 } else { ((span - from - (at + len)) / 2.0).clamp(0.0, room) };
    let shift = |by: f32| move |r: RectF| if vertical { RectF { y: r.y + by, ..r } } else { RectF { x: r.x + by, ..r } };
    let (h, t) = (shift(head), shift(room));
    DockParts {
        len: span,
        start: h(parts.start),
        search: parts.search.map(h),
        tasks: parts.tasks.iter().copied().map(h).collect(),
        more: parts.more.map(h),
        divider: t(parts.divider),
        chevron: parts.chevron.map(t),
        tray: parts.tray.iter().copied().map(t).collect(),
        mic: parts.mic.map(t),
        lang: parts.lang.map(t),
        net: parts.net.map(t),
        sound: parts.sound.map(t),
        quick: parts.quick.map(t),
        battery: parts.battery.map(t),
        weather: parts.weather.map(t),
        devices: parts.devices.map(t),
        codex: parts.codex.map(t),
        claude: parts.claude.map(t),
        gemini: parts.gemini.map(t),
        opencode: parts.opencode.map(t),
        deepseek: parts.deepseek.map(t),
        clock: parts.clock.map(t),
        horus: parts.horus.map(t),
        hub: parts.hub.map(t),
        desktop: parts.desktop.map(t),
    }
}

impl DockParts {
    /// The same parts with every cell moved by (`dx`, `dy`): from the dock's
    /// corner to its place in a larger window.
    pub fn moved(&self, dx: f32, dy: f32) -> DockParts {
        let m = |r: RectF| RectF { x: r.x + dx, y: r.y + dy, ..r };
        DockParts {
            len: self.len,
            start: m(self.start),
            search: self.search.map(m),
            tasks: self.tasks.iter().copied().map(m).collect(),
            more: self.more.map(m),
            divider: m(self.divider),
            chevron: self.chevron.map(m),
            tray: self.tray.iter().copied().map(m).collect(),
            mic: self.mic.map(m),
            lang: self.lang.map(m),
            net: self.net.map(m),
            sound: self.sound.map(m),
            quick: self.quick.map(m),
            battery: self.battery.map(m),
            weather: self.weather.map(m),
            devices: self.devices.map(m),
            codex: self.codex.map(m),
            claude: self.claude.map(m),
            gemini: self.gemini.map(m),
            opencode: self.opencode.map(m),
            deepseek: self.deepseek.map(m),
            clock: self.clock.map(m),
            horus: self.horus.map(m),
            hub: self.hub.map(m),
            desktop: self.desktop.map(m),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::taskbar::bar::{BarHit, hit_at, hits_of};

    /// Just the battery and the clock.
    const ENDS: Contents = Contents { battery: true, clock: true, ..Contents::EMPTY };

    fn all_status_items() -> Contents {
        Contents {
            tray: 2, chevron: true, mic: true, lang: true, net: true, net_speed: true,
            sound: true, quick: true, battery: true, clock: true, desktop: true, ..Contents::default()
        }
    }

    #[test]
    fn the_default_order_keeps_every_status_item_in_its_old_place() {
        let all = all_status_items();
        for vertical in [false, true] {
            let p = layout_dock(48.0, 900.0, vertical, all, BUTTON_W);
            let empty = Contents { status_order: crate::config::resolved_status_order(&[]), ..all };
            assert_eq!(layout_dock(48.0, 900.0, vertical, empty, BUTTON_W), p);
            let cells = [
                p.start, p.divider, p.chevron.unwrap(), p.tray[0], p.tray[1], p.mic.unwrap(),
                p.lang.unwrap(), p.net.unwrap(), p.sound.unwrap(), p.quick.unwrap(),
                p.battery.unwrap(), p.clock.unwrap(), p.desktop.unwrap(),
            ];
            if vertical {
                assert_eq!(cells.map(|r| r.y), [6.0, 42.0, 55.0, 81.0, 111.0, 141.0, 171.0, 207.0, 271.0, 301.0, 331.0, 371.0, 411.0]);
                assert_eq!(p.len, 439.0);
            } else {
                assert_eq!(cells.map(|r| r.x), [6.0, 42.0, 55.0, 81.0, 111.0, 141.0, 171.0, 219.0, 295.0, 325.0, 355.0, 417.0, 491.0]);
                assert_eq!(p.len, 519.0);
            }
        }
    }

    fn reordered_dock(vertical: bool) -> DockParts {
        use StatusItem::*;
        let status_order = [Clock, Quick, Battery, Sound, Tray, Network, Language, Mic, Devices, Codex, Claude, Gemini, OpenCode, DeepSeek, Weather];
        layout_dock(48.0, 900.0, vertical, Contents { status_order, ..all_status_items() }, BUTTON_W)
    }

    fn reordered_cells(p: &DockParts) -> [(RectF, BarHit); 11] {
        [
            (p.clock.unwrap(), BarHit::Clock),
            (p.quick.unwrap(), BarHit::Quick),
            (p.battery.unwrap(), BarHit::Battery),
            (p.sound.unwrap(), BarHit::Sound),
            (p.chevron.unwrap(), BarHit::Chevron),
            (p.tray[0], BarHit::Tray(0)),
            (p.tray[1], BarHit::Tray(1)),
            (p.net.unwrap(), BarHit::Net),
            (p.lang.unwrap(), BarHit::Lang),
            (p.mic.unwrap(), BarHit::Mic),
            (p.desktop.unwrap(), BarHit::Desktop),
        ]
    }

    #[test]
    fn reordered_cells_fit_together_from_the_divider_to_the_desktop_strip() {
        for vertical in [false, true] {
            let p = reordered_dock(vertical);
            let lengths = if vertical {
                [40.0, 30.0, 40.0, 30.0, 26.0, 30.0, 30.0, 64.0, 36.0, 30.0, 22.0]
            } else {
                [74.0, 30.0, 62.0, 30.0, 26.0, 30.0, 30.0, 76.0, 48.0, 30.0, 22.0]
            };
            let mut at = if vertical { p.divider.y + p.divider.h } else { p.divider.x + p.divider.w };
            for ((r, hit), len) in reordered_cells(&p).into_iter().zip(lengths) {
                let expected = if vertical {
                    RectF { x: 0.0, y: at, w: 48.0, h: len }
                } else {
                    RectF { x: at, y: 0.0, w: len, h: 48.0 }
                };
                assert_eq!(r, expected, "{hit:?}");
                at += len;
            }
            assert_eq!(p.len, at + DOCK_PAD);
            assert_eq!(p.len, if vertical { 439.0 } else { 519.0 });
        }
    }

    #[test]
    fn stretching_moves_every_reordered_cell_with_the_divider() {
        for vertical in [false, true] {
            let fit = reordered_dock(vertical);
            let full = stretch(&fit, fit.len + 100.0, vertical, false);
            let shifted = if vertical { fit.moved(0.0, 100.0) } else { fit.moved(100.0, 0.0) };
            assert_eq!(full.len, fit.len + 100.0);
            assert_eq!(full.divider, shifted.divider);
            assert_eq!(reordered_cells(&full), reordered_cells(&shifted));
        }
    }

    #[test]
    fn clicks_follow_each_reordered_status_item_on_either_axis() {
        for vertical in [false, true] {
            let p = reordered_dock(vertical);
            let hits = hits_of(&p);
            for (r, hit) in reordered_cells(&p) {
                assert_eq!(hit_at(&hits, r.x, r.y), Some(hit));
                assert_eq!(hit_at(&hits, r.x + r.w / 2.0, r.y + r.h / 2.0), Some(hit));
            }
            let end = p.len - 0.5;
            let (x, y) = if vertical { (24.0, end) } else { (end, 24.0) };
            assert_eq!(hit_at(&hits, x, y), Some(BarHit::Desktop));
        }
    }

    #[test]
    fn icons_in_a_row_share_a_bubble_and_each_widget_has_its_own() {
        let c = Contents { tray: 2, mic: true, net: true, sound: true, weather: true, clock: true, desktop: true, ..Contents::default() };
        for vertical in [false, true] {
            let p = layout_dock(48.0, 2000.0, vertical, c, BUTTON_W);
            let len = |r: &RectF| if vertical { r.h } else { r.w };
            let b = p.bubbles(vertical);
            assert_eq!(b.iter().map(len).collect::<Vec<_>>(), [3.0 * TRAY_W, len(&p.weather.unwrap()), len(&p.clock.unwrap())]);
            // The tray dragged in between: the icons are no row any more.
            let split = Contents { status_order: crate::config::resolved_status_order(&[StatusItem::Mic, StatusItem::Tray]), ..c };
            assert_eq!(layout_dock(48.0, 2000.0, vertical, split, BUTTON_W).bubbles(vertical).len(), 4);
        }
        assert!(layout_dock(48.0, 2000.0, false, Contents { tasks: 3, ..Contents::default() }, BUTTON_W).bubbles(false).is_empty());
    }

    #[test]
    fn the_show_desktop_strip_ends_the_dock() {
        let all = Contents { tasks: 3, tray: 1, chevron: true, mic: true, ..ENDS };
        let without = layout_dock(48.0, 1536.0, false, all, BUTTON_W);
        let with = layout_dock(48.0, 1536.0, false, Contents { desktop: true, ..all }, BUTTON_W);
        let d = with.desktop.expect("the strip");
        assert_eq!(with.len, without.len + DESKTOP_W);
        assert_eq!((d.x, d.w, d.h), (with.len - DOCK_PAD - DESKTOP_W, DESKTOP_W, 48.0));
        assert_eq!(without.desktop, None);
        // On its own it still has a divider before it.
        let alone = layout_dock(48.0, 1536.0, false, Contents { desktop: true, ..Contents::default() }, BUTTON_W);
        assert_eq!(alone.divider.w, DIVIDER);
        // Down a side dock it ends the column.
        let v = layout_dock(48.0, 900.0, true, Contents { desktop: true, ..all }, BUTTON_W).desktop.unwrap();
        assert_eq!((v.w, v.h), (48.0, DESKTOP_W));
    }

    #[test]
    fn room_for_thehub_comes_after_the_clock_and_before_show_desktop() {
        let all = Contents { desktop: true, tasks: 2, ..ENDS };
        let without = layout_dock(48.0, 1536.0, false, all, BUTTON_W);
        let with = layout_dock(48.0, 1536.0, false, Contents { hub: 48.0, ..all }, BUTTON_W);
        let (clock, hub, desktop) = (with.clock.unwrap(), with.hub.expect("the room"), with.desktop.unwrap());
        assert_eq!(with.len, without.len + 48.0);
        assert_eq!((hub.x, hub.w, hub.h), (clock.x + clock.w, 48.0, 48.0));
        assert_eq!(desktop.x, hub.x + hub.w);
        assert_eq!(without.hub, None);
        // It stays at the far end of a full-width dock, and moves with it.
        let full = stretch(&with, 1536.0, false, false);
        assert_eq!(full.hub.map(|h| h.x), Some(hub.x + 1536.0 - with.len));
        assert_eq!(with.moved(10.0, 0.0).hub.map(|h| h.x), Some(hub.x + 10.0));
        // On its own it still has a divider before it.
        let alone = layout_dock(48.0, 1536.0, false, Contents { hub: 400.0, ..Contents::default() }, BUTTON_W);
        assert_eq!(alone.divider.w, DIVIDER);
    }

    #[test]
    fn room_for_horus_comes_before_thehubs_and_goes_last_on_a_short_dock() {
        let all = Contents { desktop: true, tasks: 9, weather: true, horus: 540.0, hub: 48.0, ..ENDS };
        let long = layout_dock(48.0, 1920.0, false, all, BUTTON_W);
        let (clock, horus, hub) = (long.clock.unwrap(), long.horus.expect("the room"), long.hub.unwrap());
        assert_eq!((horus.x, horus.w), (clock.x + clock.w, 540.0));
        assert_eq!(hub.x, horus.x + horus.w);
        let full = stretch(&long, 2560.0, false, false);
        assert_eq!(full.horus.map(|h| h.x), Some(horus.x + 2560.0 - long.len));
        assert_eq!(long.moved(10.0, 0.0).horus.map(|h| h.x), Some(horus.x + 10.0));
        // The apps come first here too, but the weather goes before it.
        let least = |c: Contents| layout_dock(48.0, 9000.0, false, Contents { tasks: APPS_FIRST, ..c }, BUTTON_W).len;
        let without_weather = least(Contents { weather: false, ..all });
        let shorter = layout_dock(48.0, without_weather, false, all, BUTTON_W);
        assert!(shorter.weather.is_none() && shorter.horus.is_some());
        let short = layout_dock(48.0, without_weather - 1.0, false, all, BUTTON_W);
        assert!(short.horus.is_none() && short.hub.is_some() && short.tasks.len() >= APPS_FIRST - 1);
    }

    #[test]
    fn widgets_make_room_for_the_apps_on_a_short_dock() {
        let all = Contents { tasks: 9, tray: 3, devices: 2, codex: true, claude: true, gemini: true, opencode: true, deepseek: true, weather: true, ..ENDS };
        for vertical in [false, true] {
            let full = layout_dock(48.0, 4000.0, vertical, all, BUTTON_W);
            assert!(full.weather.is_some() && full.claude.is_some() && full.more.is_none());
            // With a little less than all of it, only apps go under "more".
            let less = layout_dock(48.0, full.len - 1.0, vertical, all, BUTTON_W);
            assert!(less.weather.is_some() && less.more.is_some());
            for max in (400..1200).step_by(20) {
                let p = layout_dock(48.0, max as f32, vertical, all, BUTTON_W);
                assert!(p.len <= max as f32, "{max}: it stays on the screen");
                let widgets = [p.weather, p.devices, p.codex, p.claude, p.gemini, p.opencode, p.deepseek].iter().flatten().count();
                assert!(widgets == 0 || p.tasks.len() + 1 >= APPS_FIRST, "{max}: {} apps, {widgets} widgets", p.tasks.len());
                assert!(p.clock.is_some() && p.battery.is_some(), "{max}: the rest stays");
            }
        }
    }

    #[test]
    fn each_wireless_device_gets_room_before_codex() {
        let all = Contents { codex: true, ..ENDS };
        for (vertical, len) in [(false, DEVICE_LEN), (true, DEVICE_LEN_V)] {
            let along = |r: RectF| if vertical { (r.y, r.h) } else { (r.x, r.w) };
            let with = layout_dock(48.0, 1536.0, vertical, Contents { devices: 3, ..all }, BUTTON_W);
            let without = layout_dock(48.0, 1536.0, vertical, all, BUTTON_W);
            let (at, size) = along(with.devices.expect("devices"));
            assert_eq!((size, at + size, with.len), (3.0 * len, along(with.codex.unwrap()).0, without.len + 3.0 * len));
            assert_eq!(without.devices, None);
        }
        let alone = layout_dock(48.0, 1536.0, false, Contents { devices: 1, ..Contents::default() }, BUTTON_W);
        assert_eq!(alone.divider.w, DIVIDER);
    }

    #[test]
    fn codex_sits_before_the_weather_and_moves_with_the_docks_end() {
        let all = Contents { codex: true, weather: true, ..ENDS };
        for (vertical, len) in [(false, CODEX_LEN), (true, CODEX_LEN_V)] {
            let along = |r: RectF| if vertical { (r.y, r.h) } else { (r.x, r.w) };
            let with = layout_dock(48.0, 1536.0, vertical, all, BUTTON_W);
            let without = layout_dock(48.0, 1536.0, vertical, Contents { codex: false, ..all }, BUTTON_W);
            let (at, size) = along(with.codex.expect("codex"));
            assert_eq!((size, at + size, with.len), (len, along(with.weather.unwrap()).0, without.len + len));
            assert_eq!(without.codex, None);
        }
        let alone = layout_dock(48.0, 1536.0, false, Contents { codex: true, ..Contents::default() }, BUTTON_W);
        assert_eq!(alone.divider.w, DIVIDER);
        assert_eq!(stretch(&alone, alone.len + 100.0, false, true).codex.map(|r| r.x), alone.codex.map(|r| r.x + 100.0));
    }

    #[test]
    fn gemini_opencode_and_deepseek_follow_claude() {
        let all = Contents { claude: true, gemini: true, opencode: true, deepseek: true, ..ENDS };
        for (vertical, len, last) in [(false, CODEX_LEN, BALANCE_LEN), (true, CODEX_LEN_V, BALANCE_LEN_V)] {
            let along = |r: RectF| if vertical { (r.y, r.h) } else { (r.x, r.w) };
            let with = layout_dock(48.0, 1536.0, vertical, all, BUTTON_W);
            let without = layout_dock(48.0, 1536.0, vertical, Contents { gemini: false, opencode: false, deepseek: false, ..all }, BUTTON_W);
            let at = along(with.claude.unwrap()).0;
            let cells = [with.gemini, with.opencode, with.deepseek].map(|r| along(r.unwrap()));
            assert_eq!(cells, [(at + len, len), (at + 2.0 * len, len), (at + 3.0 * len, last)]);
            assert_eq!(with.len, without.len + 2.0 * len + last);
        }
        let alone = layout_dock(48.0, 1536.0, false, Contents { deepseek: true, ..Contents::default() }, BUTTON_W);
        assert_eq!(alone.divider.w, DIVIDER);
        assert_eq!(stretch(&alone, alone.len + 100.0, false, true).deepseek.map(|r| r.x), alone.deepseek.map(|r| r.x + 100.0));
    }

    #[test]
    fn claude_sits_after_codex_and_moves_with_the_docks_end() {
        let all = Contents { codex: true, claude: true, ..ENDS };
        for (vertical, len) in [(false, CODEX_LEN), (true, CODEX_LEN_V)] {
            let along = |r: RectF| if vertical { (r.y, r.h) } else { (r.x, r.w) };
            let with = layout_dock(48.0, 1536.0, vertical, all, BUTTON_W);
            let without = layout_dock(48.0, 1536.0, vertical, Contents { claude: false, ..all }, BUTTON_W);
            let (codex, own) = (along(with.codex.unwrap()), along(with.claude.expect("claude")));
            assert_eq!((own, with.len), ((codex.0 + codex.1, len), without.len + len));
            assert_eq!(without.claude, None);
        }
        let alone = layout_dock(48.0, 1536.0, false, Contents { claude: true, ..Contents::default() }, BUTTON_W);
        assert_eq!(alone.divider.w, DIVIDER);
        assert_eq!(stretch(&alone, alone.len + 100.0, false, true).claude.map(|r| r.x), alone.claude.map(|r| r.x + 100.0));
    }

    #[test]
    fn the_weather_sits_before_the_clock_until_it_is_dragged() {
        for (vertical, len) in [(false, WEATHER_LEN), (true, WEATHER_LEN_V)] {
            let along = |r: RectF| if vertical { (r.y, r.h) } else { (r.x, r.w) };
            let without = layout_dock(48.0, 1536.0, vertical, ENDS, BUTTON_W);
            let with = layout_dock(48.0, 1536.0, vertical, Contents { weather: true, ..ENDS }, BUTTON_W);
            let (at, size) = along(with.weather.expect("the weather"));
            assert_eq!((size, with.len), (len, without.len + len));
            assert_eq!(at + size, along(with.clock.unwrap()).0);
            assert_eq!(without.weather, None);
            let last = crate::config::resolved_status_order(&[StatusItem::Clock, StatusItem::Weather]);
            let mine = layout_dock(48.0, 1536.0, vertical, Contents { weather: true, status_order: last, ..ENDS }, BUTTON_W);
            assert_eq!(along(mine.weather.unwrap()).0, along(mine.clock.unwrap()).0 + along(mine.clock.unwrap()).1);
        }
        // On its own it still has a divider before it, and it moves with the dock's end.
        let alone = layout_dock(48.0, 1536.0, false, Contents { weather: true, ..Contents::default() }, BUTTON_W);
        assert_eq!(alone.divider.w, DIVIDER);
        assert_eq!(stretch(&alone, alone.len + 100.0, false, true).weather.map(|r| r.x), alone.weather.map(|r| r.x + 100.0));
    }

    #[test]
    fn the_keyboard_language_sits_between_the_microphone_and_the_battery() {
        let all = Contents { tasks: 3, tray: 1, chevron: true, mic: true, ..ENDS };
        let without = layout_dock(48.0, 1536.0, false, all, BUTTON_W);
        let with = layout_dock(48.0, 1536.0, false, Contents { lang: true, ..all }, BUTTON_W);
        let l = with.lang.expect("the language");
        assert_eq!(with.len, without.len + LANG_LEN);
        assert_eq!((l.x, l.w), (219.0 + TRAY_W, LANG_LEN));
        assert_eq!(with.battery.map(|b| b.x), without.battery.map(|b| b.x + LANG_LEN));
        assert_eq!(without.lang, None);
        assert_eq!(with.moved(10.0, 0.0).lang.map(|m| m.x), Some(l.x + 10.0));
        let v = layout_dock(48.0, 900.0, true, Contents { lang: true, ..all }, BUTTON_W).lang.unwrap();
        assert_eq!((v.w, v.h), (48.0, LANG_LEN_V));
    }

    #[test]
    fn a_full_width_dock_keeps_its_apps_centred_and_the_rest_at_the_end() {
        let all = Contents { tasks: 3, tray: 1, chevron: true, mic: true, lang: true, desktop: true, ..ENDS };
        let fit = layout_dock(48.0, 1536.0, false, all, BUTTON_W);
        let full = stretch(&fit, 1536.0, false, false);
        assert_eq!(full.len, 1536.0);
        // Start and the apps, centred on the dock.
        let (head_start, head_end) = (full.start.x, full.tasks[2].x + full.tasks[2].w);
        assert!(((head_start + head_end) / 2.0 - 768.0).abs() < 0.01);
        assert_eq!(full.tasks[0].x - full.start.x, fit.tasks[0].x - fit.start.x);
        // The tray and the rest, at the end, as they were laid out.
        let end = full.desktop.unwrap();
        assert_eq!(end.x + end.w, 1536.0 - DOCK_PAD);
        assert_eq!(full.clock.unwrap().x - full.divider.x, fit.clock.unwrap().x - fit.divider.x);
        // From the left, when asked: only the rest goes to the end.
        let left = stretch(&fit, 1536.0, false, true);
        assert_eq!((left.start, &left.tasks), (fit.start, &fit.tasks));
        assert_eq!((left.divider, left.desktop), (full.divider, full.desktop));
        // Down a side, the same along its length, with Start at the top.
        let fit_v = layout_dock(48.0, 900.0, true, all, BUTTON_W);
        let v = stretch(&fit_v, 900.0, true, true);
        assert_eq!(v.desktop.map(|d| d.y + d.h), Some(900.0 - DOCK_PAD));
        assert_eq!(v.start.x, 0.0);
        assert_eq!(v.start.y, DOCK_PAD);
        assert_eq!(v.tasks[2].y, fit_v.tasks[2].y);
        // Centred instead, when asked: the same block, moved to the middle.
        let c = stretch(&fit_v, 900.0, true, false);
        assert!(c.start.y > DOCK_PAD);
        assert_eq!(c.desktop.map(|d| d.y + d.h), Some(900.0 - DOCK_PAD));
    }

    #[test]
    fn centred_down_a_side_the_block_stays_in_the_middle_as_apps_are_added() {
        for tasks in 1..=12 {
            let fit = layout_dock(48.0, 900.0, true, Contents { tasks, ..ENDS }, BUTTON_W);
            let full = stretch(&fit, 900.0, true, false);
            let last = full.more.or(full.tasks.last().copied()).unwrap();
            let centre = (full.start.y + last.y + last.h) / 2.0;
            assert!((centre - 450.0).abs() < 0.01, "{tasks} apps: centre at {centre}");
        }
    }

    #[test]
    fn a_dock_with_no_room_to_stretch_stays_as_it_is() {
        let fit = layout_dock(48.0, 1536.0, false, Contents { search: false, tasks: 30, ..ENDS }, BUTTON_W);
        assert_eq!(stretch(&fit, fit.len, false, true), fit);
        assert_eq!(stretch(&fit, fit.len - 50.0, false, true), fit);
        // Apps too many to centre: they stop before the tray, never on it.
        let crowded = layout_dock(48.0, 400.0, false, Contents { search: false, tasks: 7, ..ENDS }, BUTTON_W);
        let full = stretch(&crowded, crowded.len + 10.0, false, false);
        let last = full.tasks.last().unwrap();
        assert!(last.x + last.w <= full.divider.x + 0.01);
    }

    #[test]
    fn the_network_and_quick_settings_buttons_sit_before_the_battery() {
        let p = layout_dock(48.0, 1536.0, false, Contents { net: true, sound: false, net_speed: false, quick: true, ..ENDS }, BUTTON_W);
        let (net, quick, battery) = (p.net.unwrap(), p.quick.unwrap(), p.battery.unwrap());
        assert_eq!((net.w, quick.w), (TRAY_W, TRAY_W));
        assert_eq!((net.x + net.w, quick.x + quick.w), (quick.x, battery.x));
        assert_eq!(p.len, layout_dock(48.0, 1536.0, false, ENDS, BUTTON_W).len + 2.0 * TRAY_W);
        let moved = stretch(&p, p.len + 100.0, false, true);
        assert_eq!(moved.net.map(|r| r.x), Some(net.x + 100.0));
    }

    #[test]
    fn the_network_widens_for_its_speed_only_when_that_is_on() {
        let off = layout_dock(48.0, 1536.0, false, Contents { net: true, ..ENDS }, BUTTON_W);
        let on = layout_dock(48.0, 1536.0, false, Contents { net: true, net_speed: true, ..ENDS }, BUTTON_W);
        assert_eq!(off.net.unwrap().w, TRAY_W);
        assert_eq!(on.net.unwrap().w, TRAY_W + SPEED_LEN);
        assert_eq!(on.len, off.len + SPEED_LEN);
        assert_eq!(on.net.map(|n| n.x + n.w), on.battery.map(|b| b.x));
        let v = layout_dock(48.0, 900.0, true, Contents { net: true, net_speed: true, ..ENDS }, BUTTON_W).net.unwrap();
        assert_eq!((v.w, v.h), (48.0, TRAY_W + SPEED_LEN_V), "down a side, the speed goes under the icon");
        // Without the network icon the speed shows alone.
        let alone = layout_dock(48.0, 1536.0, false, Contents { net_speed: true, ..ENDS }, BUTTON_W);
        assert_eq!(alone.net.unwrap().w, SPEED_ALONE_LEN);
        assert_eq!(alone.len, off.len - TRAY_W + SPEED_ALONE_LEN);
        let v = layout_dock(48.0, 900.0, true, Contents { net_speed: true, ..ENDS }, BUTTON_W).net.unwrap();
        assert_eq!(v.h, SPEED_LEN_V);
    }

    #[test]
    fn the_sound_button_sits_right_after_the_network() {
        let p = layout_dock(48.0, 1536.0, false, Contents { net: true, sound: true, quick: true, ..ENDS }, BUTTON_W);
        let (net, sound, quick) = (p.net.unwrap(), p.sound.unwrap(), p.quick.unwrap());
        assert_eq!(sound.w, TRAY_W);
        assert_eq!((net.x + net.w, sound.x + sound.w), (sound.x, quick.x), "Wi-Fi, sound, then the rest, as Windows has them (#37)");
        let without = layout_dock(48.0, 1536.0, false, Contents { net: true, sound: false, net_speed: false, quick: true, ..ENDS }, BUTTON_W);
        assert_eq!((without.sound, without.len), (None, p.len - TRAY_W));
        let alone = layout_dock(48.0, 1536.0, false, Contents { sound: true, ..Contents::default() }, BUTTON_W);
        assert_eq!(alone.divider.w, DIVIDER, "it needs the divider before it");
        assert_eq!(stretch(&p, p.len + 100.0, false, true).sound.map(|r| r.x), Some(sound.x + 100.0));
        assert_eq!(p.moved(5.0, 0.0).sound.map(|r| r.x), Some(sound.x + 5.0));
    }

    #[test]
    fn dock_is_as_long_as_its_contents() {
        let all = Contents { tasks: 3, tray: 1, chevron: true, mic: true, ..ENDS };
        let p = layout_dock(48.0, 1536.0, false, all, BUTTON_W);
        assert_eq!(p.len, 391.0);
        assert_eq!((p.start.x, p.tasks[2].x, p.divider.x, p.clock.map(|c| c.x)), (6.0, 114.0, 150.0, Some(311.0)));
        // The microphone sits between the tray icons and the battery.
        assert_eq!(p.mic.map(|m| (m.x, m.w)), Some((219.0, TRAY_W)));
        // Without the clock it ends after the battery.
        let p = layout_dock(48.0, 1536.0, false, Contents { clock: false, ..all }, BUTTON_W);
        assert_eq!((p.len, p.clock), (317.0, None));
        let p = layout_dock(48.0, 1536.0, false, Contents { mic: false, ..all }, BUTTON_W);
        assert_eq!((p.len, p.mic), (361.0, None));
    }

    #[test]
    fn without_start_the_apps_begin_at_the_edge() {
        let with = layout_dock(48.0, 1536.0, false, Contents { tasks: 2, ..ENDS }, BUTTON_W);
        let without = layout_dock(48.0, 1536.0, false, Contents { tasks: 2, no_start: true, ..ENDS }, BUTTON_W);
        assert_eq!(without.start.w, 0.0, "no room for it (#40)");
        assert_eq!(without.tasks[0].x, DOCK_PAD);
        assert_eq!(without.len, with.len - BUTTON_W);
    }

    #[test]
    fn search_comes_right_after_start_and_the_apps_make_room() {
        let p = layout_dock(48.0, 1536.0, false, Contents { search: true, tasks: 2, ..ENDS }, BUTTON_W);
        let without = layout_dock(48.0, 1536.0, false, Contents { search: false, tasks: 2, ..ENDS }, BUTTON_W);
        assert_eq!((p.search.map(|s| s.x), p.tasks[0].x, p.len), (Some(42.0), 78.0, without.len + BUTTON_W));
        assert_eq!(p.moved(10.0, 0.0).search.map(|s| s.x), Some(52.0));
        // A full dock still ends at the side.
        let p = layout_dock(48.0, 600.0, false, Contents { search: true, tasks: 30, ..ENDS }, BUTTON_W);
        assert!(p.len <= 600.0 && p.more.is_some());
    }

    #[test]
    fn with_only_apps_there_is_no_divider() {
        let p = layout_dock(48.0, 1536.0, false, Contents { search: false, tasks: 1, ..Contents::default() }, BUTTON_W);
        assert_eq!((p.divider.w, p.len), (0.0, 84.0));
    }

    #[test]
    fn crowded_dock_stops_at_the_side_and_shows_more() {
        let p = layout_dock(48.0, 600.0, false, Contents { search: false, tasks: 30, ..ENDS }, BUTTON_W);
        assert!(p.len <= 600.0 && p.more.is_some() && p.tasks.len() < 30);
    }

    #[test]
    fn vertical_dock_runs_top_to_bottom() {
        let p = layout_dock(48.0, 864.0, true, Contents { search: false, tasks: 2, ..ENDS }, BUTTON_W);
        assert_eq!(p.start, RectF { x: 0.0, y: 6.0, w: 48.0, h: 36.0 });
        assert_eq!((p.battery.map(|b| b.h), p.clock.map(|c| c.h), p.len), (Some(40.0), Some(40.0), 213.0));
    }

    #[test]
    fn no_battery_means_no_battery_cell() {
        assert!(layout_dock(48.0, 1536.0, false, Contents::default(), BUTTON_W).battery.is_none());
    }

    #[test]
    fn moved_parts_keep_their_sizes() {
        let p = layout_dock(48.0, 1536.0, false, Contents { search: false, tasks: 1, ..ENDS }, BUTTON_W);
        let m = p.moved(10.0, 2.0);
        assert_eq!(m.start, RectF { x: 16.0, y: 2.0, w: 36.0, h: 48.0 });
        assert_eq!((m.tasks[0].x, m.len), (52.0, p.len));
        assert_eq!((m.battery.map(|b| b.x), m.clock.map(|c| c.x)), (p.battery.map(|b| b.x + 10.0), p.clock.map(|c| c.x + 10.0)));
    }

    #[test]
    fn zero_tasks_still_place_the_start_button() {
        assert_eq!(layout_dock(48.0, 1536.0, false, ENDS, BUTTON_W).start.w, 36.0);
    }

    #[test]
    fn the_system_buttons_follow_the_dragged_order() {
        use StatusItem::*;
        let all = Contents { net: true, sound: true, tray: 1, ..ENDS };
        let usual = layout_dock(48.0, 1536.0, false, all, BUTTON_W);
        let status_order = crate::config::resolved_status_order(&[Tray, Clock, Battery]);
        let mine = layout_dock(48.0, 1536.0, false, Contents { status_order, ..all }, BUTTON_W);
        assert_eq!(mine.len, usual.len);
        let along: Vec<_> = mine.sys_cells(&status_order).iter().map(|(s, _)| *s).collect();
        assert_eq!(along, [Clock, Battery, Network, Sound]);
        let (clock, battery, net) = (mine.clock.unwrap(), mine.battery.unwrap(), mine.net.unwrap());
        assert_eq!(clock.x, usual.net.unwrap().x);
        assert_eq!(battery.x, clock.x + clock.w);
        assert_eq!(net.x, battery.x + battery.w);
        // theHUB's room still comes after all of them.
        let hub = layout_dock(48.0, 1536.0, false, Contents { status_order, hub: 48.0, ..all }, BUTTON_W).hub.unwrap();
        assert_eq!(hub.x, mine.sound.unwrap().x + TRAY_W);
    }
}
