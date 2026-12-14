//! Pure layout of one dock: Start and the app icons, a divider, then the
//! "^" button, tray icons, battery and clock.
//!
//! A dock lays out along its length: left to right on a bottom or top
//! dock, top to bottom on a left or right one. Below, "along" sizes are
//! measured that way; every cell spans the dock's full thickness, and
//! positions are relative to the dock's own corner.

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
pub const DESKTOP_W: f32 = 16.0;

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
    /// Only when it's switched on (the notch shows the time too).
    pub clock: Option<RectF>,
    /// Room kept for theHUB's mini bar, which draws itself over it.
    pub hub: Option<RectF>,
    /// The "Show desktop" strip, when it's switched on.
    pub desktop: Option<RectF>,
}

/// A system button after the tray icons; their order can be dragged.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SysItem {
    Mic,
    Lang,
    Net,
    Sound,
    Quick,
    Battery,
    Clock,
}

impl SysItem {
    /// As Windows' taskbar has them; a dragged order starts from this.
    pub const ALL: [SysItem; 7] = [SysItem::Mic, SysItem::Lang, SysItem::Net, SysItem::Sound, SysItem::Quick, SysItem::Battery, SysItem::Clock];

    /// Its name in `[taskbar] system_order`, the same as its switch's key.
    pub fn name(self) -> &'static str {
        match self {
            SysItem::Mic => "mic",
            SysItem::Lang => "language",
            SysItem::Net => "network",
            SysItem::Sound => "sound",
            SysItem::Quick => "quick",
            SysItem::Battery => "battery",
            SysItem::Clock => "clock",
        }
    }

    pub fn from_name(name: &str) -> Option<SysItem> {
        SysItem::ALL.into_iter().find(|s| s.name() == name)
    }
}

/// The system buttons in the order they go along the dock.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SysOrder(pub [SysItem; 7]);

impl Default for SysOrder {
    fn default() -> Self {
        SysOrder(SysItem::ALL)
    }
}

impl SysOrder {
    /// The order the config names; unknown names and repeats are skipped,
    /// and buttons it leaves out follow in their usual order.
    pub fn from_names(names: &[String]) -> SysOrder {
        let mut v: Vec<SysItem> = Vec::with_capacity(7);
        for s in names.iter().filter_map(|n| SysItem::from_name(n)).chain(SysItem::ALL) {
            if !v.contains(&s) {
                v.push(s);
            }
        }
        let mut out = SysItem::ALL;
        out.copy_from_slice(&v);
        SysOrder(out)
    }

    pub fn names(&self) -> Vec<String> {
        self.0.iter().map(|s| s.name().to_string()).collect()
    }

    /// The order after `from` was dragged onto `to`: it takes `to`'s place
    /// and the others make way, hidden ones keeping theirs among them.
    pub fn moved(&self, from: SysItem, to: SysItem) -> SysOrder {
        let at = |x: SysItem| self.0.iter().position(|s| *s == x).unwrap_or(0);
        let mut v = self.0.to_vec();
        let item = v.remove(at(from));
        v.insert(at(to), item);
        let mut out = self.0;
        out.copy_from_slice(&v);
        SysOrder(out)
    }
}

impl DockParts {
    /// The system buttons on the dock, in their order along it.
    pub fn sys_cells(&self, order: SysOrder) -> Vec<(SysItem, RectF)> {
        order.0.iter().filter_map(|s| self.sys_cell(*s).map(|r| (*s, r))).collect()
    }

    fn sys_cell(&self, s: SysItem) -> Option<RectF> {
        match s {
            SysItem::Mic => self.mic,
            SysItem::Lang => self.lang,
            SysItem::Net => self.net,
            SysItem::Sound => self.sound,
            SysItem::Quick => self.quick,
            SysItem::Battery => self.battery,
            SysItem::Clock => self.clock,
        }
    }
}

/// What a dock holds besides Start.
#[derive(Clone, Copy, Debug, Default)]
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
    pub clock: bool,
    /// Room for theHUB's mini bar (DIP along the dock); 0 for none.
    pub hub: f32,
    pub desktop: bool,
    /// The order of mic, language, network, sound, quick, battery and clock.
    pub order: SysOrder,
}

/// Lays out a dock `thick` DIPs thick that may be at most `max_len` long,
/// with Start's and the apps' buttons `button` long.
pub fn layout_dock(thick: f32, max_len: f32, vertical: bool, contents: Contents, button: f32) -> DockParts {
    let Contents { no_start, search, tasks, tray, chevron, mic, lang, net, net_speed, sound, quick, battery, clock, hub, desktop, order } = contents;
    let cell = |at: f32, size: f32| {
        if vertical { RectF { x: 0.0, y: at, w: thick, h: size } } else { RectF { x: at, y: 0.0, w: size, h: thick } }
    };
    let (battery_len, clock_len) = if vertical { (BATTERY_LEN_V, CLOCK_LEN_V) } else { (BATTERY_LEN, CLOCK_LEN) };
    let battery_len = if battery { battery_len } else { 0.0 };
    let clock_len = if clock { clock_len } else { 0.0 };
    // With nothing after it, there is nothing to divide.
    let hub_len = hub.max(0.0);
    let divider_len = if tray > 0 || chevron || mic || lang || net || sound || quick || battery || clock || hub_len > 0.0 || desktop { DIVIDER } else { 0.0 };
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
    let tail = divider_len + if chevron { CHEVRON_W } else { 0.0 } + TRAY_W * tray as f32 + mic_len + lang_len + icons_len + battery_len + clock_len + hub_len + desktop_len;
    let search_len = if search { button } else { 0.0 };
    let start_len = if no_start { 0.0 } else { button };
    let fixed = DOCK_PAD + start_len + search_len + tail + DOCK_PAD;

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
    let chevron = chevron.then(|| take(CHEVRON_W));
    let tray_cells = (0..tray).map(|_| take(TRAY_W)).collect();
    let (mut mic_r, mut lang_r, mut net_r, mut sound_r, mut quick_r, mut battery_r, mut clock_r) = (None, None, None, None, None, None, None);
    for s in order.0 {
        match s {
            SysItem::Mic => mic_r = mic.then(|| take(mic_len)),
            SysItem::Lang => lang_r = lang.then(|| take(lang_len)),
            SysItem::Net => net_r = net.then(|| take(net_len)),
            SysItem::Sound => sound_r = sound.then(|| take(TRAY_W)),
            SysItem::Quick => quick_r = quick.then(|| take(TRAY_W)),
            SysItem::Battery => battery_r = battery.then(|| take(battery_len)),
            SysItem::Clock => clock_r = clock.then(|| take(clock_len)),
        }
    }
    let (mic, lang, net, sound, quick, battery, clock) = (mic_r, lang_r, net_r, sound_r, quick_r, battery_r, clock_r);
    let hub = (hub_len > 0.0).then(|| take(hub_len));
    let desktop = desktop.then(|| take(desktop_len));
    DockParts { len: at + DOCK_PAD, start, search, tasks: task_cells, more, divider, chevron, tray: tray_cells, mic, lang, net, sound, quick, battery, clock, hub, desktop }
}

/// The same dock stretched to `span` (DIP): Start and the apps
/// centred on it, and from the divider on at its far end, as Windows'
/// taskbar has them. Apps that can't be centred stop before the divider.
pub fn stretch(parts: &DockParts, span: f32, vertical: bool) -> DockParts {
    let room = span - parts.len;
    if room <= 0.0 {
        return parts.clone();
    }
    let along = |r: &RectF| if vertical { (r.y, r.h) } else { (r.x, r.w) };
    let last = parts.more.or(parts.tasks.last().copied()).unwrap_or(parts.start);
    let (from, _) = along(&parts.start);
    let (at, len) = along(&last);
    let head = ((span - from - (at + len)) / 2.0).clamp(0.0, room);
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
        clock: parts.clock.map(t),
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
            clock: self.clock.map(m),
            hub: self.hub.map(m),
            desktop: self.desktop.map(m),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Just the battery and the clock.
    const ENDS: Contents = Contents { no_start: false, search: false, tasks: 0, tray: 0, chevron: false, mic: false, lang: false, net: false, sound: false, net_speed: false, quick: false, battery: true, clock: true, hub: 0.0, desktop: false, order: SysOrder(SysItem::ALL) };

    #[test]
    fn the_show_desktop_strip_ends_the_dock() {
        let all = Contents { no_start: false, search: false, tasks: 3, tray: 1, chevron: true, mic: true, lang: false, net: false, sound: false, net_speed: false, quick: false, battery: true, clock: true, hub: 0.0, desktop: false, order: SysOrder(SysItem::ALL) };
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
        let full = stretch(&with, 1536.0, false);
        assert_eq!(full.hub.map(|h| h.x), Some(hub.x + 1536.0 - with.len));
        assert_eq!(with.moved(10.0, 0.0).hub.map(|h| h.x), Some(hub.x + 10.0));
        // On its own it still has a divider before it.
        let alone = layout_dock(48.0, 1536.0, false, Contents { hub: 400.0, ..Contents::default() }, BUTTON_W);
        assert_eq!(alone.divider.w, DIVIDER);
    }

    #[test]
    fn the_keyboard_language_sits_between_the_microphone_and_the_battery() {
        let all = Contents { no_start: false, search: false, tasks: 3, tray: 1, chevron: true, mic: true, lang: false, net: false, sound: false, net_speed: false, quick: false, battery: true, clock: true, hub: 0.0, desktop: false, order: SysOrder(SysItem::ALL) };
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
        let all = Contents { no_start: false, search: false, tasks: 3, tray: 1, chevron: true, mic: true, lang: true, net: false, sound: false, net_speed: false, quick: false, battery: true, clock: true, hub: 0.0, desktop: true, order: SysOrder(SysItem::ALL) };
        let fit = layout_dock(48.0, 1536.0, false, all, BUTTON_W);
        let full = stretch(&fit, 1536.0, false);
        assert_eq!(full.len, 1536.0);
        // Start and the apps, centred on the dock.
        let (head_start, head_end) = (full.start.x, full.tasks[2].x + full.tasks[2].w);
        assert!(((head_start + head_end) / 2.0 - 768.0).abs() < 0.01);
        assert_eq!(full.tasks[0].x - full.start.x, fit.tasks[0].x - fit.start.x);
        // The tray and the rest, at the end, as they were laid out.
        let end = full.desktop.unwrap();
        assert_eq!(end.x + end.w, 1536.0 - DOCK_PAD);
        assert_eq!(full.clock.unwrap().x - full.divider.x, fit.clock.unwrap().x - fit.divider.x);
        // Down a side, the same along its length.
        let v = stretch(&layout_dock(48.0, 900.0, true, all, BUTTON_W), 900.0, true);
        assert_eq!(v.desktop.map(|d| d.y + d.h), Some(900.0 - DOCK_PAD));
        assert_eq!(v.start.x, 0.0);
    }

    #[test]
    fn a_dock_with_no_room_to_stretch_stays_as_it_is() {
        let fit = layout_dock(48.0, 1536.0, false, Contents { search: false, tasks: 30, ..ENDS }, BUTTON_W);
        assert_eq!(stretch(&fit, fit.len, false), fit);
        assert_eq!(stretch(&fit, fit.len - 50.0, false), fit);
        // Apps too many to centre: they stop before the tray, never on it.
        let crowded = layout_dock(48.0, 400.0, false, Contents { search: false, tasks: 7, ..ENDS }, BUTTON_W);
        let full = stretch(&crowded, crowded.len + 10.0, false);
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
        let moved = stretch(&p, p.len + 100.0, false);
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
        assert_eq!(stretch(&p, p.len + 100.0, false).sound.map(|r| r.x), Some(sound.x + 100.0));
        assert_eq!(p.moved(5.0, 0.0).sound.map(|r| r.x), Some(sound.x + 5.0));
    }

    #[test]
    fn dock_is_as_long_as_its_contents() {
        let all = Contents { no_start: false, search: false, tasks: 3, tray: 1, chevron: true, mic: true, lang: false, net: false, sound: false, net_speed: false, quick: false, battery: true, clock: true, hub: 0.0, desktop: false, order: SysOrder(SysItem::ALL) };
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
        let all = Contents { net: true, sound: true, ..ENDS };
        let usual = layout_dock(48.0, 1536.0, false, all, BUTTON_W);
        let order = SysOrder::from_names(&["clock".into(), "battery".into()]);
        let mine = layout_dock(48.0, 1536.0, false, Contents { order, ..all }, BUTTON_W);
        assert_eq!(mine.len, usual.len);
        let along = |p: &DockParts| p.sys_cells(order).iter().map(|(s, _)| *s).collect::<Vec<_>>();
        assert_eq!(along(&mine), [SysItem::Clock, SysItem::Battery, SysItem::Net, SysItem::Sound]);
        let (clock, battery, net) = (mine.clock.unwrap(), mine.battery.unwrap(), mine.net.unwrap());
        assert_eq!(clock.x, usual.net.unwrap().x);
        assert_eq!(battery.x, clock.x + clock.w);
        assert_eq!(net.x, battery.x + battery.w);
        // theHUB's room still comes after all of them.
        let hub = layout_dock(48.0, 1536.0, false, Contents { order, hub: 48.0, ..all }, BUTTON_W).hub.unwrap();
        assert_eq!(hub.x, mine.sound.unwrap().x + TRAY_W);
    }

    #[test]
    fn a_system_order_skips_unknown_names_and_keeps_every_button() {
        let names = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let o = SysOrder::from_names(&names(&["clock", "wifi", "clock", "mic"]));
        assert_eq!(o.names(), names(&["clock", "mic", "language", "network", "sound", "quick", "battery"]));
        assert_eq!(SysOrder::from_names(&[]), SysOrder::default());
    }

    #[test]
    fn a_dragged_system_button_takes_the_place_of_the_one_it_is_dropped_on() {
        let o = SysOrder::default();
        // To the right: after the clock, past the hidden ones between.
        assert_eq!(o.moved(SysItem::Net, SysItem::Clock).0[6], SysItem::Net);
        // To the left: before the network.
        let back = o.moved(SysItem::Clock, SysItem::Net);
        assert_eq!(&back.0[..4], [SysItem::Mic, SysItem::Lang, SysItem::Clock, SysItem::Net]);
        assert_eq!(o.moved(SysItem::Sound, SysItem::Sound), o);
    }
}
