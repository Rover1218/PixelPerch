//! Dragging app buttons, tray icons and the system buttons (network, sound,
//! battery, clock and so on) along the dock to put them in another order.
//! The others make way as the pointer passes them. Pinned apps, tray icons
//! and system buttons keep their new order for good; the rest, until they
//! close.

use std::cmp::Ordering;

use windows::Win32::UI::Input::KeyboardAndMouse::{ReleaseCapture, SetCapture};
use windows::Win32::UI::WindowsAndMessaging::{GetSystemMetrics, SM_CXDRAG};

use super::Host;
use super::bar::BarHit;
use super::tray::order_key;
use crate::config::StatusItem;
use crate::layout::RectF;

/// A button held down, and dragged once the pointer has moved enough.
pub(super) struct Press {
    /// The dock (index), the app's group key, and where it was pressed (px).
    bar: usize,
    key: String,
    at: (i32, i32),
    dragging: bool,
    /// A tray icon, `key` its order key.
    tray: bool,
    /// A system button, and the part of the dock it is.
    sys: Option<(StatusItem, BarHit)>,
}

/// The button a pointer at `pos` (along the dock) is on, the ends reaching
/// to infinity.
pub fn slot_at(cells: &[RectF], pos: f32, vertical: bool) -> Option<usize> {
    let end = |r: &RectF| if vertical { r.y + r.h } else { r.x + r.w };
    let last = cells.len().checked_sub(1)?;
    Some(cells.iter().position(|r| pos < end(r)).unwrap_or(last))
}

/// Where the cell at `from` goes with the pointer at `pos`. Cells differ in
/// length here: it takes a longer one's place only once it would then lie
/// under the pointer, or the two would change places with every move.
fn slot_for(cells: &[RectF], from: usize, pos: f32, vertical: bool) -> Option<usize> {
    let along = |r: &RectF| if vertical { (r.y, r.h) } else { (r.x, r.w) };
    let to = slot_at(cells, pos, vertical)?;
    let (_, own) = along(cells.get(from)?);
    let (start, len) = along(&cells[to]);
    Some(match to.cmp(&from) {
        Ordering::Greater if pos < start + len - own => to - 1,
        Ordering::Less if pos >= start + own => to + 1,
        _ => to,
    })
}

/// The tray order after icon `from` is dragged to `to`, on the dock or (`in_more`)
/// in the "^" flyout: the dock's icons, then the flyout's, then those of apps
/// not running now, as `before` had them.
pub fn tray_order_after(dock: &[String], more: &[String], before: &[String], in_more: bool, from: usize, to: usize) -> Vec<String> {
    let (dock, more) = if in_more { (dock.to_vec(), moved(more, from, to)) } else { (moved(dock, from, to), more.to_vec()) };
    let mut all = [dock, more].concat();
    let away: Vec<String> = before.iter().filter(|k| !all.contains(k)).cloned().collect();
    all.extend(away);
    all
}

/// A press on an icon in the "^" flyout: which, where (px), and whether it
/// is being dragged.
#[derive(Clone, Copy)]
pub(super) struct FlyoutPress {
    icon: usize,
    at: (i32, i32),
    dragging: bool,
}

/// `list` with the item at `from` moved to `to`.
pub fn moved<T: Clone>(list: &[T], from: usize, to: usize) -> Vec<T> {
    let mut v = list.to_vec();
    if from < v.len() && to < v.len() {
        let item = v.remove(from);
        v.insert(to, item);
    }
    v
}

impl Host {
    /// The button went down on the "^" flyout's icon `icon`, at `at` (px).
    pub(super) fn flyout_press(&mut self, icon: Option<usize>, at: (i32, i32)) {
        self.flyout_press = icon.map(|icon| FlyoutPress { icon, at, dragging: false });
    }

    /// The pointer moved in the "^" flyout with the button down, over icon
    /// `over`; whether a drag is on.
    pub(super) fn flyout_drag(&mut self, hwnd: windows::Win32::Foundation::HWND, at: (i32, i32), over: Option<usize>) -> bool {
        let far = unsafe { GetSystemMetrics(SM_CXDRAG) }.max(4) * 2;
        let Some(mut p) = self.flyout_press else { return false };
        if !p.dragging {
            if (at.0 - p.at.0).abs().max((at.1 - p.at.1).abs()) < far {
                return false;
            }
            p.dragging = true;
            unsafe {
                SetCapture(hwnd);
            }
            self.tip.hide();
        }
        if let Some(to) = over.filter(|to| *to != p.icon) {
            self.move_tray_icon(true, p.icon, to);
            p.icon = to;
        }
        self.flyout_press = Some(p);
        true
    }

    /// The button came up in the "^" flyout; whether it ends a drag (and so
    /// isn't a click).
    pub(super) fn flyout_release(&mut self) -> bool {
        let Some(_) = self.flyout_press.take().filter(|p| p.dragging) else { return false };
        unsafe {
            let _ = ReleaseCapture();
        }
        self.save_tray_order();
        true
    }

    pub(super) fn save_tray_order(&self) {
        self.save("tray_order", &crate::settings::edit::toml_array(&self.cfg.tray_order));
    }

    pub(super) fn on_press(&mut self, i: usize, x: i32, y: i32) {
        self.press = match self.bars[i].hit(x, y) {
            Some(BarHit::Task(g)) => self.bar_groups(i).get(g).map(|g| Press { bar: i, key: g.key.clone(), at: (x, y), dragging: false, tray: false, sys: None }),
            Some(BarHit::Tray(k)) => self.tray_view.shown.get(k).map(|ic| Press { bar: i, key: order_key(ic), at: (x, y), dragging: false, tray: true, sys: None }),
            Some(h) => sys_item(h).map(|s| Press { bar: i, key: String::new(), at: (x, y), dragging: false, tray: false, sys: Some((s, h)) }),
            None => None,
        };
    }

    /// The pointer moved with the button down; whether a drag is on.
    pub(super) fn on_drag(&mut self, i: usize, x: i32, y: i32) -> bool {
        let far = unsafe { GetSystemMetrics(SM_CXDRAG) }.max(4) * 2;
        let Some(p) = self.press.as_mut().filter(|p| p.bar == i) else { return false };
        if !p.dragging {
            if (x - p.at.0).abs().max((y - p.at.1).abs()) < far {
                return false;
            }
            p.dragging = true;
            let hwnd = self.bars[i].hwnd;
            unsafe {
                SetCapture(hwnd);
            }
            self.tip.hide();
            self.close_peek();
        }
        self.drag_to(i, x, y);
        true
    }

    fn drag_to(&mut self, i: usize, x: i32, y: i32) {
        let Some((key, tray, sys)) = self.press.as_ref().map(|p| (p.key.clone(), p.tray, p.sys)) else { return };
        let vertical = self.side.is_vertical();
        let pos = if vertical { y } else { x } as f32 / self.bars[i].monitor.scale;
        if let Some((item, part)) = sys {
            return self.drag_sys_to(i, item, part, pos, vertical);
        }
        if tray {
            return self.drag_tray_to(i, &key, pos, vertical);
        }
        let groups = self.bar_groups(i);
        let Some(to) = slot_at(&self.bars[i].parts.tasks, pos, vertical) else { return };
        let Some(from) = groups.iter().position(|g| g.key == key) else { return };
        let Some(target) = groups.get(to).filter(|_| to != from).cloned() else { return };
        match (groups[from].pin, target.pin) {
            (Some(a), Some(b)) => {
                let list = self.cfg.pinned.clone().unwrap_or_default();
                self.cfg.pinned = Some(moved(&list, a, b));
                // Pins without an app of their own are told apart by place.
                if groups.iter().any(|g| g.key.starts_with("pin:")) {
                    self.icons.clear();
                }
                // The same pins in another order: nothing to read again, which
                // could hold up the drag at every step (#183).
                self.tasks.move_pin(a, b);
            }
            (None, None) => self.tasks.move_group(&key, &target.key),
            // Pinned apps stay in front of the rest.
            _ => return,
        }
        self.redraw_all();
        self.set_hover(i, Some(BarHit::Task(to)));
    }

    fn drag_tray_to(&mut self, i: usize, key: &str, pos: f32, vertical: bool) {
        let Some(to) = slot_at(&self.bars[i].parts.tray, pos, vertical) else { return };
        let Some(from) = self.tray_view.shown.iter().position(|ic| order_key(ic) == key) else { return };
        if from == to {
            return;
        }
        self.move_tray_icon(false, from, to);
        self.redraw_tray_bars();
        self.set_hover(i, Some(BarHit::Tray(to)));
    }

    fn drag_sys_to(&mut self, i: usize, item: StatusItem, part: BarHit, pos: f32, vertical: bool) {
        let order = self.cfg.order();
        let cells = self.bars[i].parts.sys_cells(&order);
        let rects: Vec<RectF> = cells.iter().map(|(_, r)| *r).collect();
        let Some(from) = cells.iter().position(|(s, _)| *s == item) else { return };
        let Some(to) = slot_for(&rects, from, pos, vertical) else { return };
        let target = cells[to].0;
        if target == item {
            return;
        }
        self.cfg.status_order = item_moved(&order, item, target);
        self.bars.iter_mut().for_each(|b| b.set_status_order(self.cfg.order()));
        self.redraw_all();
        self.set_hover(i, Some(part));
    }

    /// The button came up, or the drag was broken off. Whether it ends a
    /// drag (and so isn't a click).
    pub(super) fn end_press(&mut self) -> bool {
        let Some(p) = self.press.take().filter(|p| p.dragging) else { return false };
        unsafe {
            let _ = ReleaseCapture();
        }
        if p.tray {
            self.save_tray_order();
            return true;
        }
        if p.sys.is_some() {
            let names: Vec<String> = self.cfg.order().iter().map(|s| s.name().to_string()).collect();
            self.save("status_order", &crate::settings::edit::toml_array(&names));
            return true;
        }
        if self.tasks.groups().iter().any(|g| g.key == p.key && g.pin.is_some())
            && let Some(list) = self.cfg.pinned.clone()
        {
            self.save("pinned", &crate::settings::edit::toml_array(&list));
        }
        true
    }
}

/// The order after `from` was dragged onto `to`: it takes `to`'s place and
/// the others make way, hidden ones keeping theirs among them.
fn item_moved(order: &[StatusItem], from: StatusItem, to: StatusItem) -> Vec<StatusItem> {
    let at = |x: StatusItem| order.iter().position(|s| *s == x).unwrap_or(0);
    moved(order, at(from), at(to))
}

/// The system button a part of the dock is, if it is one.
fn sys_item(h: BarHit) -> Option<StatusItem> {
    Some(match h {
        BarHit::Mic => StatusItem::Mic,
        BarHit::Lang => StatusItem::Language,
        BarHit::Net => StatusItem::Network,
        BarHit::Sound => StatusItem::Sound,
        BarHit::Quick => StatusItem::Quick,
        BarHit::Battery => StatusItem::Battery,
        BarHit::Devices => StatusItem::Devices,
        BarHit::Codex => StatusItem::Codex,
        BarHit::Claude => StatusItem::Claude,
        BarHit::Gemini => StatusItem::Gemini,
        BarHit::OpenCode => StatusItem::OpenCode,
        BarHit::DeepSeek => StatusItem::DeepSeek,
        BarHit::Weather => StatusItem::Weather,
        BarHit::Clock => StatusItem::Clock,
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_dragged_system_button_takes_the_place_of_the_one_it_is_dropped_on() {
        use StatusItem::*;
        let o = crate::config::DEFAULT_STATUS_ORDER;
        // To the right: after the clock, past the hidden ones between.
        assert_eq!(item_moved(&o, Network, Clock).last(), Some(&Network));
        // To the left: before the network.
        assert_eq!(item_moved(&o, Clock, Network)[..5], [Tray, Mic, Language, Clock, Network]);
        assert_eq!(item_moved(&o, Sound, Sound), o);
    }

    #[test]
    fn a_dragged_button_stays_put_while_the_pointer_rests_on_a_longer_one() {
        // The sound (36), the weather (96) and the clock (74), side by side.
        let lens = [36.0, 96.0, 74.0];
        let laid = |order: &[usize]| {
            let mut x = 0.0;
            order.iter().map(|i| { x += lens[*i]; RectF { x: x - lens[*i], y: 0.0, w: lens[*i], h: 48.0 } }).collect::<Vec<_>>()
        };
        for dragged in 0..3 {
            for pos in 0..210 {
                let mut order = vec![0, 1, 2];
                let mut step = || {
                    let from = order.iter().position(|i| *i == dragged).unwrap();
                    let to = slot_for(&laid(&order), from, pos as f32, false).unwrap();
                    order = moved(&order, from, to);
                    order.clone()
                };
                let first = step();
                assert_eq!(step(), first, "{dragged} at {pos}");
            }
        }
        // It still gets to both ends.
        assert_eq!(slot_for(&laid(&[0, 1, 2]), 0, 500.0, false), Some(2));
        assert_eq!(slot_for(&laid(&[1, 2, 0]), 2, -5.0, false), Some(0));
    }

    #[test]
    fn the_pointer_is_always_over_some_button() {
        let cells: Vec<RectF> = (0..3).map(|i| RectF { x: 0.0, y: 50.0 + 36.0 * i as f32, w: 36.0, h: 36.0 }).collect();
        assert_eq!(slot_at(&cells, 0.0, true), Some(0));
        assert_eq!(slot_at(&cells, 100.0, true), Some(1));
        assert_eq!(slot_at(&cells, 900.0, true), Some(2));
        assert_eq!(slot_at(&[], 10.0, true), None);
    }

    #[test]
    fn a_tray_drag_keeps_the_order_of_the_other_place_and_of_apps_not_running() {
        let v = |s: &[&str]| s.iter().map(|x| x.to_string()).collect::<Vec<_>>();
        let (dock, more, before) = (v(&["a", "b"]), v(&["c", "d", "e"]), v(&["gone", "a", "b", "c", "d", "e"]));
        // In the "^" flyout: e goes first there.
        assert_eq!(tray_order_after(&dock, &more, &before, true, 2, 0), v(&["a", "b", "e", "c", "d", "gone"]));
        // On the dock.
        assert_eq!(tray_order_after(&dock, &more, &before, false, 0, 1), v(&["b", "a", "c", "d", "e", "gone"]));
    }

    #[test]
    fn the_others_make_way() {
        assert_eq!(moved(&["a", "b", "c", "d"], 0, 2), ["b", "c", "a", "d"]);
        assert_eq!(moved(&["a", "b", "c", "d"], 3, 1), ["a", "d", "b", "c"]);
        assert_eq!(moved(&["a"], 0, 4), ["a"]);
    }
}
