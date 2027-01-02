//! Pure layout of one dock: Start and the app icons, a divider, then the
//! status items in the chosen order and the Show desktop strip.
//!
//! A dock lays out along its length: left to right on a bottom or top
//! dock, top to bottom on a left or right one. Below, "along" sizes are
//! measured that way; every cell spans the dock's full thickness, and
//! positions are relative to the dock's own corner.

use crate::config::{DEFAULT_STATUS_ORDER, StatusItem};
use crate::layout::RectF;

/// Space before the first cell and after the last.
pub const DOCK_PAD: f32 = 6.0;
pub const BUTTON_W: f32 = 36.0;
/// The slot holding the thin line between the apps and the rest.
pub const DIVIDER: f32 = 13.0;
pub const CHEVRON_W: f32 = 26.0;
pub const TRAY_W: f32 = 30.0;
const COMPACT_CHEVRON_W: f32 = 20.0;
const COMPACT_TRAY_W: f32 = 24.0;
/// Battery icon and percentage, side by side (stacked on a vertical dock).
pub const BATTERY_LEN: f32 = 62.0;
pub const BATTERY_LEN_V: f32 = 40.0;
// Keep room for the percentage (including 100%) and both lines on a side dock.
const COMPACT_BATTERY_LEN: f32 = 58.0;
const COMPACT_BATTERY_LEN_V: f32 = 36.0;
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
    /// The Recycle Bin, between two lines after the apps, when it's switched
    /// on (#364): the slot of the line before it, and its own.
    pub bin_divider: Option<RectF>,
    pub bin: Option<RectF>,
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
    /// The "Show desktop" strip, when it's switched on.
    pub desktop: Option<RectF>,
}

/// What a dock holds besides Start.
#[derive(Clone, Copy, Debug)]
pub struct Contents {
    /// Start's button switched off: it takes no room (#40).
    pub no_start: bool,
    pub search: bool,
    pub tasks: usize,
    pub bin: bool,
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
    pub desktop: bool,
    pub status_order: [StatusItem; 8],
    pub compact_status_icons: bool,
}

impl Contents {
    const EMPTY: Self = Self {
        no_start: false, search: false, tasks: 0, bin: false, tray: 0, chevron: false,
        mic: false, lang: false, net: false, net_speed: false, sound: false,
        quick: false, battery: false, clock: false, desktop: false,
        status_order: DEFAULT_STATUS_ORDER,
        compact_status_icons: false,
    };
}

impl Default for Contents {
    fn default() -> Self {
        Self::EMPTY
    }
}

/// How much the clock, the language, the speed and the battery grow with icons
/// `k` times as large: a little, or the text soon shouts beside them (#459).
pub fn text_scale(k: f32) -> f32 {
    1.0 + (k - 1.0) * 0.3
}

/// Lays out a dock `thick` DIPs thick that may be at most `max_len` long,
/// with Start's and the apps' buttons `button` long.
pub fn layout_dock(thick: f32, max_len: f32, vertical: bool, contents: Contents, button: f32) -> DockParts {
    let Contents { no_start, search, tasks, bin, tray, chevron, mic, lang, net, net_speed, sound, quick, battery, clock, desktop, status_order, compact_status_icons } = contents;
    // The status area grows with the apps' icons, so the tray and the rest
    // stay in the same proportion to them.
    let k = button / BUTTON_W;
    let t = text_scale(k);
    let (chevron_w, tray_w) = if compact_status_icons { (COMPACT_CHEVRON_W, COMPACT_TRAY_W) } else { (CHEVRON_W, TRAY_W) };
    let (chevron_w, tray_w) = (chevron_w * k, tray_w * k);
    let cell = |at: f32, size: f32| {
        if vertical { RectF { x: 0.0, y: at, w: thick, h: size } } else { RectF { x: at, y: 0.0, w: size, h: thick } }
    };
    let battery_len = match (compact_status_icons, vertical) {
        (true, true) => COMPACT_BATTERY_LEN_V,
        (true, false) => COMPACT_BATTERY_LEN,
        (false, true) => BATTERY_LEN_V,
        (false, false) => BATTERY_LEN,
    };
    let clock_len = if vertical { CLOCK_LEN_V } else { CLOCK_LEN };
    let (battery_len, clock_len) = (battery_len * t, clock_len * t);
    let battery_len = if battery { battery_len } else { 0.0 };
    let clock_len = if clock { clock_len } else { 0.0 };
    // With nothing after it, there is nothing to divide; the bin has a line
    // on both sides.
    let divider_len = if bin || tray > 0 || chevron || mic || lang || net || sound || quick || battery || clock || desktop { DIVIDER } else { 0.0 };
    let desktop_len = if desktop { DESKTOP_W } else { 0.0 };
    let mic_len = if mic { tray_w } else { 0.0 };
    let net_len = match (net, net_speed, vertical) {
        (_, false, _) => tray_w,
        (true, true, false) => tray_w + SPEED_LEN * t,
        (true, true, true) => tray_w + SPEED_LEN_V * t,
        (false, true, false) => SPEED_ALONE_LEN * t,
        (false, true, true) => SPEED_LEN_V * t,
    };
    let net = net || net_speed;
    let icons_len = if net { net_len } else { 0.0 } + tray_w * (usize::from(sound) + usize::from(quick)) as f32;
    let lang_len = match (lang, vertical) {
        (false, _) => 0.0,
        (true, false) => LANG_LEN * t,
        (true, true) => LANG_LEN_V * t,
    };
    let tail = divider_len + if chevron { chevron_w } else { 0.0 } + tray_w * tray as f32 + mic_len + lang_len + icons_len + battery_len + clock_len + desktop_len;
    let search_len = if search { button } else { 0.0 };
    let start_len = if no_start { 0.0 } else { button };
    let bin_len = if bin { DIVIDER + button } else { 0.0 };
    let fixed = DOCK_PAD + start_len + search_len + bin_len + tail + DOCK_PAD;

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
    let bin_divider = bin.then(|| take(DIVIDER));
    let bin = bin.then(|| take(button));
    let divider = take(divider_len);
    let mut parts = DockParts { start, search, tasks: task_cells, more, bin_divider, bin, divider, ..DockParts::default() };
    for item in status_order {
        match item {
            StatusItem::Tray => {
                parts.chevron = chevron.then(|| take(chevron_w));
                parts.tray = (0..tray).map(|_| take(tray_w)).collect();
            }
            StatusItem::Mic => parts.mic = mic.then(|| take(mic_len)),
            StatusItem::Language => parts.lang = lang.then(|| take(lang_len)),
            StatusItem::Network => parts.net = net.then(|| take(net_len)),
            StatusItem::Sound => parts.sound = sound.then(|| take(tray_w)),
            StatusItem::Quick => parts.quick = quick.then(|| take(tray_w)),
            StatusItem::Battery => parts.battery = battery.then(|| take(battery_len)),
            StatusItem::Clock => parts.clock = clock.then(|| take(clock_len)),
        }
    }
    parts.desktop = desktop.then(|| take(desktop_len));
    parts.len = at + DOCK_PAD;
    parts
}

/// The same dock stretched to `span` (DIP): Start and the apps
/// centred on it, and from the Recycle Bin or the divider on at its far end, as Windows'
/// taskbar has them. Apps that can't be centred stop before the divider.
/// With `from_start`, Start and the apps stay at the top or left end instead,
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
        bin_divider: parts.bin_divider.map(t),
        bin: parts.bin.map(t),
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
            bin_divider: self.bin_divider.map(m),
            bin: self.bin.map(m),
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

    #[test]
    fn the_recycle_bin_stands_between_two_lines_after_the_apps_and_never_makes_way_for_them() {
        for vertical in [false, true] {
            let at = |r: RectF| if vertical { (r.y, r.h) } else { (r.x, r.w) };
            let with = |tasks, max| layout_dock(48.0, max, vertical, Contents { tasks, bin: true, clock: true, ..Contents::default() }, BUTTON_W);
            let p = with(3, 2000.0);
            let (last, line, bin, divider) = (at(p.tasks[2]), at(p.bin_divider.unwrap()), at(p.bin.unwrap()), at(p.divider));
            assert_eq!(line, (last.0 + last.1, DIVIDER));
            assert_eq!(bin, (line.0 + line.1, BUTTON_W));
            assert_eq!(divider, (bin.0 + bin.1, DIVIDER));
            let alone = layout_dock(48.0, 2000.0, vertical, Contents { tasks: 3, bin: true, ..Contents::default() }, BUTTON_W);
            assert_eq!(at(alone.divider).1, DIVIDER, "with nothing after it too");
            let without = layout_dock(48.0, 2000.0, vertical, Contents { tasks: 3, clock: true, ..Contents::default() }, BUTTON_W);
            assert_eq!((p.len, without.bin, without.bin_divider), (without.len + DIVIDER + BUTTON_W, None, None));
            // Too many apps: "more", then the bin, still within the screen.
            let full = with(30, 500.0);
            let (more, line) = (at(full.more.unwrap()), at(full.bin_divider.unwrap()));
            assert_eq!(line.0, more.0 + more.1);
            assert!(full.len <= 500.0 && !full.tasks.is_empty());
        }
    }

    #[test]
    fn on_a_full_width_dock_the_recycle_bin_keeps_both_its_lines() {
        for vertical in [false, true] {
            let at = |r: RectF| if vertical { r.y } else { r.x };
            let fit = layout_dock(48.0, 2000.0, vertical, Contents { tasks: 3, bin: true, clock: true, ..Contents::default() }, BUTTON_W);
            let full = stretch(&fit, 1500.0, vertical, false);
            let bin = at(full.bin.unwrap());
            assert_eq!((at(full.bin_divider.unwrap()), at(full.divider)), (bin - DIVIDER, bin + BUTTON_W));
            let (start, end) = (at(full.start), at(full.tasks[2]) + BUTTON_W);
            assert!((start + end - 1500.0).abs() < 0.01, "the apps alone are centred: {start} {end}");
        }
    }

    #[test]
    fn status_items_grow_with_the_icon_size() {
        for vertical in [false, true] {
            let normal = layout_dock(48.0, 2000.0, vertical, all_status_items(), BUTTON_W);
            let bigger = layout_dock(48.0, 2000.0, vertical, all_status_items(), BUTTON_W * 1.5);
            let lengths = |p: &DockParts| {
                let len = |r: RectF| if vertical { r.h } else { r.w };
                [
                    len(p.chevron.unwrap()), len(p.tray[0]), len(p.mic.unwrap()),
                    len(p.lang.unwrap()), len(p.net.unwrap()), len(p.sound.unwrap()),
                    len(p.quick.unwrap()), len(p.battery.unwrap()), len(p.clock.unwrap()),
                ]
            };
            let (was, now) = (lengths(&normal), lengths(&bigger));
            for (i, (a, b)) in was.into_iter().zip(now).enumerate() {
                // The language, the battery and the clock are text; the network is
                // an icon with its speed.
                let text = match i {
                    3 | 7 | 8 => a,
                    4 if vertical => SPEED_LEN_V,
                    4 => SPEED_LEN,
                    _ => 0.0,
                };
                let want = (a - text) * 1.5 + text * text_scale(1.5);
                assert!((b - want).abs() < 0.01, "vertical={vertical}, {i}: {a} to {b}");
            }
            let len = |r: RectF| if vertical { r.h } else { r.w };
            assert_eq!(len(bigger.desktop.unwrap()), len(normal.desktop.unwrap()));
        }
    }
    #[test]
    fn compact_status_slots_shrink_without_changing_other_buttons() {
        for vertical in [false, true] {
            for percent in (100..=150).step_by(10) {
                let k = percent as f32 / 100.0;
                let contents = Contents { tasks: 3, search: true, bin: true, ..all_status_items() };
                for net_speed in [false, true] {
                    let contents = Contents { net_speed, ..contents };
                    let normal = layout_dock(72.0, 2000.0, vertical, contents, BUTTON_W * k);
                    let compact = layout_dock(72.0, 2000.0, vertical, Contents { compact_status_icons: true, ..contents }, BUTTON_W * k);
                    let len = |r: RectF| if vertical { r.h } else { r.w };
                    assert_eq!((normal.start, normal.search, &normal.tasks, normal.bin, normal.divider),
                               (compact.start, compact.search, &compact.tasks, compact.bin, compact.divider));
                    let near = |a: f32, b: f32| assert!((a - b).abs() < 0.01, "{a} != {b}");
                    for r in compact.tray.iter().copied().chain([compact.mic.unwrap(), compact.sound.unwrap(), compact.quick.unwrap()]) {
                        near(len(r), COMPACT_TRAY_W * k);
                    }
                    near(len(compact.chevron.unwrap()), COMPACT_CHEVRON_W * k);
                    let speed = if net_speed { if vertical { SPEED_LEN_V } else { SPEED_LEN } } else { 0.0 };
                    near(len(compact.net.unwrap()), COMPACT_TRAY_W * k + speed * text_scale(k));
                    near(len(compact.battery.unwrap()), (if vertical { COMPACT_BATTERY_LEN_V } else { COMPACT_BATTERY_LEN }) * text_scale(k));
                    for (a, b) in [(normal.clock, compact.clock), (normal.lang, compact.lang), (normal.desktop, compact.desktop)] {
                        near(len(a.unwrap()), len(b.unwrap()));
                    }
                    near(normal.len - compact.len, 42.0 * k + 4.0 * text_scale(k));
                }
            }
        }
    }

    #[test]
    fn compact_status_icons_leave_speed_without_an_icon_unchanged() {
        for vertical in [false, true] {
            let contents = Contents { net_speed: true, ..Contents::default() };
            for percent in (100..=150).step_by(10) {
                let button = BUTTON_W * percent as f32 / 100.0;
                let normal = layout_dock(72.0, 2000.0, vertical, contents, button);
                let compact = layout_dock(72.0, 2000.0, vertical, Contents { compact_status_icons: true, ..contents }, button);
                assert_eq!(normal, compact);
            }
        }
    }

    #[test]
    fn every_compact_status_slot_remains_clickable_on_both_axes() {
        use StatusItem::*;
        for vertical in [false, true] {
            for percent in (100..=150).step_by(10) {
                let contents = Contents {
                    status_order: [Clock, Quick, Battery, Sound, Tray, Network, Language, Mic],
                    compact_status_icons: true, ..all_status_items()
                };
                let p = layout_dock(72.0, 2000.0, vertical, contents, BUTTON_W * percent as f32 / 100.0);
                for p in [p.clone(), stretch(&p, 2000.0, vertical, false)] {
                    let hits = hits_of(&p);
                    let cells = reordered_cells(&p);
                    for (r, hit) in cells {
                        for scale in [1.0_f32, 1.25, 1.5, 2.0] {
                            // Corners just inside the slot, converted to physical pixels.
                            for x in [r.x + 1.0, r.x + r.w - 2.0] {
                                for y in [r.y + 1.0, r.y + r.h - 2.0] {
                                    assert_eq!(hit_at(&hits, (x * scale).round() / scale, (y * scale).round() / scale), Some(hit));
                                }
                            }
                        }
                    }
                    for pair in cells.windows(2) {
                        let (a, b) = (pair[0].0, pair[1].0);
                        let gap = if vertical { b.y - a.y - a.h } else { b.x - a.x - a.w };
                        assert!(gap.abs() < 0.01, "gap or overlap between status slots: {gap}");
                    }
                }
            }
        }
    }

    fn reordered_dock(vertical: bool) -> DockParts {
        use StatusItem::*;
        let status_order = [Clock, Quick, Battery, Sound, Tray, Network, Language, Mic];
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
        for from_start in [false, true] {
            let full = stretch(&crowded, crowded.len + 10.0, false, from_start);
            let last = full.more.or(full.tasks.last().copied()).unwrap();
            assert!(last.x + last.w <= full.divider.x + 0.01);
        }
    }

    #[test]
    fn from_the_left_the_apps_stay_put_and_the_rest_is_at_the_right() {
        for tasks in [0, 1, 5, 60] {
            let all = Contents { search: true, tasks, bin: true, tray: 2, desktop: true, ..ENDS };
            let fit = layout_dock(48.0, 1500.0, false, all, BUTTON_W);
            let full = stretch(&fit, 1536.0, false, true);
            assert_eq!(full.start.x, DOCK_PAD);
            assert_eq!((full.start, full.search, &full.tasks, full.more), (fit.start, fit.search, &fit.tasks, fit.more));
            assert_eq!(full.more.is_some(), tasks == 60, "the apps that don't fit go under \"more\"");
            let centred = stretch(&fit, 1536.0, false, false);
            assert_eq!((full.bin, full.divider, &full.tray, full.clock, full.desktop), (centred.bin, centred.divider, &centred.tray, centred.clock, centred.desktop));
            assert_eq!(full.desktop.map(|d| d.x + d.w), Some(1536.0 - DOCK_PAD));
            // Clicks land on what is drawn there.
            for (cell, hit) in hits_of(&full) {
                assert_eq!(hit_at(&hits_of(&full), cell.x + cell.w / 2.0, cell.y + cell.h / 2.0), Some(hit));
            }
        }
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
}
