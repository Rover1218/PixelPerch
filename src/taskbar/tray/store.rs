//! The icons apps have added, kept by Windows' own rules.

use super::click::{VERSION_3, VERSION_4};
use super::parse::{NIF_ICON, NIF_INFO, NIF_MESSAGE, NIF_STATE, NIF_TIP, NIM_ADD, NIM_DELETE, NIM_MODIFY, NIM_SETFOCUS, NIM_SETVERSION, NIS_HIDDEN, TrayMsg};
pub use super::parse::TrayId;

/// One icon in the notification area. `I` is its picture.
#[derive(Clone, Debug, PartialEq)]
pub struct TrayIcon<I> {
    pub id: TrayId,
    pub hwnd: u32,
    pub uid: u32,
    /// The message the app wants its clicks as.
    pub callback: u32,
    pub icon: Option<I>,
    pub tip: String,
    pub hidden: bool,
    pub version: u32,
    /// The app's program (its window's process).
    pub exe: String,
}

/// Which fields of an adopted icon are still backed by a saved snapshot.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct SnapshotBacked {
    id: TrayId,
    icon: bool,
    tip: bool,
}

/// Every icon, in the order they were added.
#[derive(Debug)]
pub struct TrayStore<I> {
    icons: Vec<TrayIcon<I>>,
    /// Those taken from Windows' taskbar that their apps haven't added yet.
    adopted: Vec<TrayId>,
    /// Adopted icons still showing a saved `IconSnapshot` and/or `InitialTooltip`.
    snapshot_backed: Vec<SnapshotBacked>,
}

impl<I> Default for TrayStore<I> {
    fn default() -> Self {
        TrayStore { icons: Vec::new(), adopted: Vec::new(), snapshot_backed: Vec::new() }
    }
}

impl<I: Clone> TrayStore<I> {
    /// Applies one message: (whether Windows would accept it, whether what
    /// the bar shows changed).
    pub fn apply(&mut self, m: &TrayMsg, icon: Option<I>, exe: &str) -> (bool, bool) {
        let id = m.id();
        let at = self.icons.iter().position(|t| t.id == id);
        match (m.op, at) {
            (NIM_ADD, None) => {
                self.icons.push(TrayIcon { version: version_hint(m).unwrap_or(0), ..updated(blank(m, exe), m, icon) });
                (true, true)
            }
            (NIM_ADD, Some(i)) if self.adopted.contains(&id) => {
                self.adopted.retain(|a| *a != id);
                self.clear_snapshot_fields(id, m.flags);
                // Its version was a guess; the app says it next, if it has one.
                self.icons[i] = TrayIcon { version: version_hint(m).unwrap_or(0), ..updated(self.icons[i].clone(), m, icon) };
                (true, true)
            }
            (NIM_MODIFY, Some(i)) => {
                self.clear_snapshot_fields(id, m.flags);
                self.icons[i] = updated(self.icons[i].clone(), m, icon);
                (true, true)
            }
            (NIM_DELETE, Some(i)) => {
                self.icons.remove(i);
                self.adopted.retain(|a| *a != id);
                self.snapshot_backed.retain(|s| s.id != id);
                (true, true)
            }
            (NIM_SETFOCUS, _) => (true, false),
            (NIM_SETVERSION, Some(i)) => {
                self.icons[i] = TrayIcon { version: m.version, ..self.icons[i].clone() };
                (true, false)
            }
            _ => (false, false),
        }
    }

    pub fn icons(&self) -> &[TrayIcon<I>] {
        &self.icons
    }

    /// Adds an icon Windows' taskbar already held, unless its app has sent
    /// it meanwhile; whether it was added.
    pub fn adopt(&mut self, icon: TrayIcon<I>) -> bool {
        if self.icons.iter().any(|t| t.id == icon.id) {
            return false;
        }
        self.adopted.push(icon.id);
        self.snapshot_backed.push(SnapshotBacked { id: icon.id, icon: true, tip: true });
        self.icons.push(icon);
        true
    }

    /// Windows 10's taskbar doesn't say the GUID of an icon, so one taken from
    /// there is known by its window. When its app names it by the GUID, it is
    /// that icon and not one more.
    pub fn learn_guid(&mut self, m: &TrayMsg) {
        let id = m.id();
        if m.guid.is_none() || m.hwnd == 0 || self.icons.iter().any(|t| t.id == id) {
            return;
        }
        let of_window: Vec<(TrayId, u32)> =
            self.icons.iter().filter(|t| t.hwnd == m.hwnd && matches!(t.id, TrayId::Window(..)) && self.adopted.contains(&t.id)).map(|t| (t.id, t.uid)).collect();
        let same = of_window.iter().find(|(_, uid)| *uid == m.uid);
        // An add with another number can be the app's second icon.
        let only = of_window.first().filter(|_| of_window.len() == 1 && m.op != NIM_ADD);
        let Some(&(old, _)) = same.or(only) else { return };
        self.icons.iter_mut().filter(|t| t.id == old).for_each(|t| t.id = id);
        self.adopted.iter_mut().filter(|a| **a == old).for_each(|a| *a = id);
        self.snapshot_backed.iter_mut().filter(|s| s.id == old).for_each(|s| s.id = id);
    }

    /// Takes an icon from a change to it, when Windows' taskbar knows the icon
    /// and we don't: it was added while that taskbar was in front of ours, and
    /// its app only sends changes from then on. Windows Security answers with
    /// one even when asked to add its icon. Whether it was taken. Windows' own
    /// signs are left: whether they are hidden isn't known from a change. Its
    /// version was missed too; with this one it gets every message it may be
    /// waiting for (NordVPN's menu comes only for the later ones).
    pub fn take_missed(&mut self, m: &TrayMsg, icon: Option<I>, exe: &str) -> bool {
        if m.op != NIM_MODIFY || super::windows_sign(m.id()).is_some() {
            return false;
        }
        let id = m.id();
        if self.icons.iter().any(|t| t.id == id) {
            return false;
        }
        self.adopted.push(id);
        let version = version_hint(m).unwrap_or(VERSION_3);
        self.icons.push(TrayIcon { version, ..updated(blank(m, exe), m, icon) });
        true
    }

    /// Clears snapshot eligibility for fields supplied in `flags`.
    fn clear_snapshot_fields(&mut self, id: TrayId, flags: u32) {
        if let Some(sb) = self.snapshot_backed.iter_mut().find(|s| s.id == id) {
            if flags & NIF_ICON != 0 {
                sb.icon = false;
            }
            if flags & NIF_TIP != 0 {
                sb.tip = false;
            }
        }
        self.snapshot_backed.retain(|s| s.icon || s.tip);
    }

    /// Adopted icons with at least one field still backed by a saved snapshot.
    pub fn snapshot_backed(&self) -> Vec<TrayId> {
        self.snapshot_backed.iter().filter(|s| s.icon || s.tip).map(|s| s.id).collect()
    }

    /// Updates snapshot-backed fields of an adopted icon; returns true only if
    /// at least one field was actually updated.
    pub fn refresh_adopted(&mut self, id: TrayId, icon: Option<I>, tip: Option<String>) -> bool {
        let Some(sb) = self.snapshot_backed.iter().find(|s| s.id == id).copied() else {
            return false;
        };
        let apply_icon = sb.icon.then_some(icon).flatten();
        let apply_tip = sb.tip.then_some(tip).flatten();
        if apply_icon.is_none() && apply_tip.is_none() {
            return false;
        }
        let Some(t) = self.icons.iter_mut().find(|t| t.id == id) else {
            return false;
        };
        if let Some(i) = apply_icon {
            t.icon = Some(i);
        }
        if let Some(s) = apply_tip {
            t.tip = s;
        }
        true
    }

    /// The icons in sight that have no picture: an empty slot on the dock.
    pub fn blank(&self) -> Vec<TrayIcon<I>> {
        self.icons.iter().filter(|t| !t.hidden && t.icon.is_none()).cloned().collect()
    }

    /// Gives icon `id` a picture, unless its app has sent one meanwhile;
    /// whether it took it.
    pub fn fill(&mut self, id: TrayId, icon: I) -> bool {
        let Some(t) = self.icons.iter_mut().find(|t| t.id == id && t.icon.is_none()) else { return false };
        t.icon = Some(icon);
        true
    }

    /// Adopted icons whose app hasn't said where their clicks go.
    pub fn silent(&self) -> Vec<TrayId> {
        self.icons.iter().filter(|t| t.callback == 0 && self.adopted.contains(&t.id)).map(|t| t.id).collect()
    }

    /// The icons taken from Windows' taskbar that their apps haven't added
    /// since: (id, window, uid).
    pub fn adopted(&self) -> Vec<(TrayId, u32, u32)> {
        self.icons.iter().filter(|t| self.adopted.contains(&t.id)).map(|t| (t.id, t.hwnd, t.uid)).collect()
    }

    /// Drops those of `ids` that are still only taken from Windows' taskbar,
    /// once it let go of them (Explorer removes its own icons, Bluetooth's
    /// say, without telling us); whether there were any.
    pub fn drop_adopted(&mut self, ids: &[TrayId]) -> bool {
        let gone = |t: &TrayIcon<I>| ids.contains(&t.id) && self.adopted.contains(&t.id);
        let before = self.icons.len();
        let kept: Vec<TrayIcon<I>> = self.icons.iter().filter(|t| !gone(t)).cloned().collect();
        self.icons = kept;
        self.adopted.retain(|a| !ids.contains(a));
        self.snapshot_backed.retain(|s| self.icons.iter().any(|t| t.id == s.id));
        self.icons.len() != before
    }

    /// Drops the icons whose window isn't `alive`; whether there were any.
    pub fn remove_dead(&mut self, alive: impl Fn(u32) -> bool) -> bool {
        let dead: Vec<u32> = self.icons.iter().map(|t| t.hwnd).filter(|h| !alive(*h)).collect();
        dead.into_iter().fold(false, |any, h| self.remove_window(h) || any)
    }

    /// Drops the icons of a window that is gone; whether there were any.
    pub fn remove_window(&mut self, hwnd: u32) -> bool {
        let before = self.icons.len();
        self.icons.retain(|t| t.hwnd != hwnd);
        self.adopted.retain(|a| self.icons.iter().any(|t| t.id == *a));
        self.snapshot_backed.retain(|s| self.icons.iter().any(|t| t.id == s.id));
        self.icons.len() != before
    }
}

/// The version an app means to use, when it is already filled in before it is
/// set: setting it is a message of its own, which may go to Windows' taskbar.
/// The field is a notification's time otherwise.
fn version_hint(m: &TrayMsg) -> Option<u32> {
    (m.flags & NIF_INFO == 0 && (VERSION_3..=VERSION_4).contains(&m.version)).then_some(m.version)
}

/// The icon `m` is about, before any of its fields are known.
fn blank<I>(m: &TrayMsg, exe: &str) -> TrayIcon<I> {
    TrayIcon { id: m.id(), hwnd: m.hwnd, uid: m.uid, callback: 0, icon: None, tip: String::new(), hidden: false, version: 0, exe: exe.to_string() }
}

/// `t` with the fields `m` carries (each only under its flag).
fn updated<I>(t: TrayIcon<I>, m: &TrayMsg, icon: Option<I>) -> TrayIcon<I> {
    let has = |f: u32| m.flags & f != 0;
    let moved = m.guid.is_some() && m.hwnd != 0;
    TrayIcon {
        // A GUID icon may move to another window (or be adopted before its app registers it).
        hwnd: if moved { m.hwnd } else { t.hwnd },
        uid: if moved { m.uid } else { t.uid },
        callback: if has(NIF_MESSAGE) { m.callback } else { t.callback },
        icon: if has(NIF_ICON) { icon } else { t.icon },
        tip: if has(NIF_TIP) { m.tip.clone() } else { t.tip },
        hidden: if has(NIF_STATE) && m.state_mask & NIS_HIDDEN != 0 { m.state & NIS_HIDDEN != 0 } else { t.hidden },
        ..t
    }
}

#[cfg(test)]
mod tests {
    use super::super::parse::{parse_tray, tests::nid};
    use super::*;

    #[test]
    fn store_add_modify_delete_follow_windows_rules() {
        let mut s: TrayStore<u8> = TrayStore::default();
        let add = parse_tray(&nid(0, 956, 2 | 4, 1, 1, 0, 3, "a", 0, 0, 0, None)).unwrap();
        assert_eq!(s.apply(&add, Some(3), "x.exe"), (true, true));
        assert_eq!(s.apply(&add, Some(3), "x.exe").0, false);
        let modify_missing = parse_tray(&nid(1, 956, 4, 9, 9, 0, 0, "b", 0, 0, 0, None)).unwrap();
        assert_eq!(s.apply(&modify_missing, None, "x.exe").0, false);
        let del = parse_tray(&nid(2, 956, 0, 1, 1, 0, 0, "", 0, 0, 0, None)).unwrap();
        assert_eq!(s.apply(&del, None, "x.exe"), (true, true));
        assert!(s.icons().is_empty());
    }

    #[test]
    fn fields_change_only_under_their_flags() {
        let mut s: TrayStore<u8> = TrayStore::default();
        let add = parse_tray(&nid(0, 956, 1 | 2 | 4, 1, 1, 0x401, 3, "first", 0, 0, 0, None)).unwrap();
        s.apply(&add, Some(3), "x.exe");
        let tip_only = parse_tray(&nid(1, 956, 4, 1, 1, 0x999, 8, "second", 0, 0, 0, None)).unwrap();
        assert_eq!(s.apply(&tip_only, Some(8), "y.exe"), (true, true));
        let t = &s.icons()[0];
        assert_eq!((t.tip.as_str(), t.callback, t.icon, t.exe.as_str()), ("second", 0x401, Some(3), "x.exe"));
    }

    #[test]
    fn guid_icons_are_matched_by_guid_not_window() {
        let mut s: TrayStore<u8> = TrayStore::default();
        let add = parse_tray(&nid(0, 956, 4, 1, 1, 0, 0, "a", 0, 0, 0, Some(7))).unwrap();
        assert!(s.apply(&add, None, "x.exe").0);
        let modify = parse_tray(&nid(1, 956, 4, 2, 5, 0, 0, "b", 0, 0, 0, Some(7))).unwrap();
        assert!(s.apply(&modify, None, "x.exe").0);
        assert_eq!(s.icons().len(), 1);
        assert_eq!(s.icons()[0].tip, "b");
    }

    #[test]
    fn hidden_state_and_version_are_kept() {
        let mut s: TrayStore<u8> = TrayStore::default();
        s.apply(&parse_tray(&nid(0, 956, 0, 1, 1, 0, 0, "", 0, 0, 0, None)).unwrap(), None, "x.exe");
        let hide = parse_tray(&nid(1, 956, 8, 1, 1, 0, 0, "", 1, 1, 0, None)).unwrap();
        s.apply(&hide, None, "x.exe");
        assert!(s.icons()[0].hidden);
        let v4 = parse_tray(&nid(4, 956, 0, 1, 1, 0, 0, "", 0, 0, 4, None)).unwrap();
        assert!(s.apply(&v4, None, "x.exe").0);
        assert_eq!(s.icons()[0].version, 4);
        let unmasked = parse_tray(&nid(1, 956, 8, 1, 1, 0, 0, "", 0, 0, 0, None)).unwrap();
        s.apply(&unmasked, None, "x.exe");
        assert!(s.icons()[0].hidden, "a state change outside the mask leaves it hidden");
    }

    #[test]
    fn an_adopted_icon_follows_its_app_from_then_on() {
        let held = TrayIcon { id: TrayId::Window(1, 1), hwnd: 1, uid: 1, callback: 0xB00, icon: Some(1), tip: "old".into(), hidden: false, version: 3, exe: "x.exe".into() };
        let mut s: TrayStore<u8> = TrayStore::default();
        assert!(s.adopt(held.clone()));
        assert!(!s.adopt(held.clone()), "only once");
        // Its app may still add it: accepted, and brought up to date.
        let add = parse_tray(&nid(0, 956, 1 | 2 | 4, 1, 1, 0x401, 3, "new", 0, 0, 0, None)).unwrap();
        assert_eq!(s.apply(&add, Some(3), "x.exe"), (true, true));
        assert_eq!((s.icons().len(), s.icons()[0].callback, s.icons()[0].tip.as_str()), (1, 0x401, "new"));
        assert_eq!(s.icons()[0].version, 0, "an added icon starts with the plain messages");
        // Now it is an ordinary icon: a second add is refused.
        assert_eq!(s.apply(&add, Some(3), "x.exe"), (false, false));
    }

    #[test]
    fn an_icon_taken_by_its_window_is_the_one_its_app_names_by_a_guid() {
        let held = |hwnd, uid| TrayIcon { id: TrayId::Window(hwnd, uid), hwnd, uid, callback: 0x8001, icon: Some(1), tip: "old".into(), hidden: false, version: 3, exe: "x.exe".into() };
        let says = |op, hwnd, uid| parse_tray(&nid(op, 956, 4, hwnd, uid, 0, 0, "new", 0, 0, 0, Some(7))).unwrap();
        let after = |op, hwnd, uid| {
            let mut s: TrayStore<u8> = TrayStore::default();
            assert!(s.adopt(held(1, 5)) && s.adopt(held(2, 5)));
            let m = says(op, hwnd, uid);
            s.learn_guid(&m);
            s.apply(&m, None, "x.exe");
            s
        };
        for op in [0, 1] {
            let s = after(op, 1, 5);
            assert_eq!(s.icons().len(), 2, "not one more");
            assert_eq!((s.icons()[0].id, s.icons()[0].tip.as_str(), s.icons()[0].icon), (TrayId::Guid(7), "new", Some(1)));
        }
        assert_eq!(after(2, 1, 5).icons().len(), 1, "and it goes when its app takes it away");
        // Changed under another number: the window has only this one.
        assert_eq!(after(1, 1, 9).icons()[0].id, TrayId::Guid(7));
        // Added under another number, it is the app's second icon.
        assert_eq!(after(0, 1, 9).icons().len(), 3);
        // Nobody's window, or no window said: nothing is mixed up.
        assert!(after(1, 3, 5).icons().iter().all(|t| t.tip == "old") && after(1, 0, 5).icons().iter().all(|t| t.tip == "old"));
    }

    #[test]
    fn an_icon_added_behind_our_back_is_taken_from_its_next_change() {
        let mut s: TrayStore<u8> = TrayStore::default();
        let change = parse_tray(&nid(1, 956, 2 | 4, 1, 1, 0, 3, "in a call", 0, 0, 0, None)).unwrap();
        assert_eq!(s.apply(&change, Some(3), ""), (false, false), "not known yet");
        assert!(s.take_missed(&change, Some(3), "x.exe"));
        assert!(!s.take_missed(&change, Some(3), "x.exe"), "only once");
        let t = &s.icons()[0];
        assert_eq!((t.icon, t.tip.as_str(), t.exe.as_str()), (Some(3), "in a call", "x.exe"));
        assert_eq!(s.silent(), vec![TrayId::Window(1, 1)], "its app is asked where clicks go");
        // The next change is followed like any other.
        let next = parse_tray(&nid(1, 956, 2, 1, 1, 0, 4, "", 0, 0, 0, None)).unwrap();
        assert_eq!(s.apply(&next, Some(4), ""), (true, true));
        assert_eq!(s.icons()[0].icon, Some(4));
        // One with a GUID too, in place of the older picture Windows saved.
        let guid = parse_tray(&nid(1, 956, 2, 2, 1, 0, 0, "", 0, 0, 0, Some(7))).unwrap();
        assert!(s.take_missed(&guid, Some(5), "x.exe"));
        assert!(!s.adopt(TrayIcon { icon: Some(9), ..s.icons()[1].clone() }));
        assert_eq!((s.icons()[1].id, s.icons()[1].hwnd, s.icons()[1].icon), (TrayId::Guid(7), 2, Some(5)));
        // Only changes say so, and not those of Windows' own signs.
        let del = parse_tray(&nid(2, 956, 0, 3, 1, 0, 0, "", 0, 0, 0, None)).unwrap();
        let mic = super::super::settings::guid_from_text("{7820ae82-23e3-4229-82c1-e41cb67d5b9c}");
        let sign = parse_tray(&nid(1, 956, 4, 3, 1, 0, 0, "a", 0, 0, 0, mic)).unwrap();
        assert!(!s.take_missed(&del, None, "x.exe") && !s.take_missed(&sign, None, "x.exe"));
    }

    #[test]
    fn a_version_that_was_missed_is_taken_from_the_app_or_guessed() {
        let mut s: TrayStore<u8> = TrayStore::default();
        let msg = |op, flags, uid, version| parse_tray(&nid(op, 956, flags, 1, uid, 0x400, 0, "", 0, 0, version, None)).unwrap();
        s.apply(&msg(0, 1, 1, 4), None, "x.exe");
        s.apply(&msg(0, 1, 2, 0), None, "x.exe");
        s.apply(&msg(0, 1 | 0x10, 3, 4), None, "x.exe");
        s.take_missed(&msg(1, 1, 4, 0), None, "x.exe");
        s.take_missed(&msg(1, 1, 5, 4), None, "x.exe");
        // An old app's stays plain, and a notification's time is no version.
        assert_eq!(s.icons().iter().map(|t| t.version).collect::<Vec<_>>(), [4, 0, 0, 3, 4]);
    }

    #[test]
    fn an_icon_without_a_picture_is_filled_only_until_its_app_sends_one() {
        let mut s: TrayStore<u8> = TrayStore::default();
        let add = |uid, state| parse_tray(&nid(0, 956, 4 | 8, 1, uid, 0, 0, "a", state, 1, 0, None)).unwrap();
        s.apply(&add(1, 0), None, "x.exe");
        s.apply(&add(2, 1), None, "x.exe");
        let ids = |s: &TrayStore<u8>| s.blank().iter().map(|t| t.id).collect::<Vec<_>>();
        assert_eq!(ids(&s), [TrayId::Window(1, 1)], "a hidden one leaves no empty slot");
        assert!(s.fill(TrayId::Window(1, 1), 7));
        assert!(ids(&s).is_empty() && !s.fill(TrayId::Window(1, 1), 8), "it has one now");
        assert!(!s.fill(TrayId::Window(9, 9), 8), "gone meanwhile");
        let own = parse_tray(&nid(1, 956, 2, 1, 1, 0, 3, "", 0, 0, 0, None)).unwrap();
        s.apply(&own, Some(3), "x.exe");
        assert_eq!(s.icons()[0].icon, Some(3), "its app's own goes before it");
    }

    #[test]
    fn an_adopted_icon_is_silent_until_its_app_says_where_clicks_go() {
        let held = |uid, callback| TrayIcon { id: TrayId::Window(uid, 1), hwnd: uid, uid: 1, callback, icon: Some(1), tip: String::new(), hidden: false, version: 0, exe: "x.exe".into() };
        let mut s: TrayStore<u8> = TrayStore::default();
        s.adopt(held(1, 0));
        s.adopt(held(2, 0xB00));
        // An app may want no clicks at all: that one isn't silent.
        s.apply(&parse_tray(&nid(0, 956, 4, 3, 1, 0, 0, "c", 0, 0, 0, None)).unwrap(), None, "y.exe");
        assert_eq!(s.silent(), vec![TrayId::Window(1, 1)]);
        s.apply(&parse_tray(&nid(1, 956, 4, 1, 1, 0, 0, "tip", 0, 0, 0, None)).unwrap(), None, "x.exe");
        assert_eq!(s.silent().len(), 1, "a new tip alone doesn't help");
        s.apply(&parse_tray(&nid(0, 956, 1, 1, 1, 0x401, 0, "", 0, 0, 0, None)).unwrap(), None, "x.exe");
        assert!(s.silent().is_empty());
    }

    #[test]
    fn an_adopted_icon_windows_let_go_of_is_dropped_unless_its_app_added_it() {
        let held = |hwnd| TrayIcon { id: TrayId::Window(hwnd, 1), hwnd, uid: 1, callback: 0, icon: Some(1), tip: String::new(), hidden: false, version: 0, exe: "x.exe".into() };
        let mut s: TrayStore<u8> = TrayStore::default();
        s.adopt(held(1));
        s.adopt(held(2));
        // The app of the second adds it itself meanwhile: it's its own now.
        s.apply(&parse_tray(&nid(0, 956, 1, 2, 1, 0x401, 0, "", 0, 0, 0, None)).unwrap(), None, "x.exe");
        assert_eq!(s.adopted(), vec![(TrayId::Window(1, 1), 1, 1)]);
        // Windows let go of both: only the adopted one goes.
        assert!(s.drop_adopted(&[TrayId::Window(1, 1), TrayId::Window(2, 1)]));
        assert_eq!(s.icons().iter().map(|t| t.hwnd).collect::<Vec<_>>(), [2]);
        assert!(s.adopted().is_empty());
        assert!(!s.drop_adopted(&[TrayId::Window(1, 1)]), "nothing more to drop");
    }

    #[test]
    fn setfocus_is_accepted_without_change_and_windows_can_be_dropped() {
        let mut s: TrayStore<u8> = TrayStore::default();
        s.apply(&parse_tray(&nid(0, 956, 0, 1, 1, 0, 0, "", 0, 0, 0, None)).unwrap(), None, "x.exe");
        s.apply(&parse_tray(&nid(0, 956, 0, 2, 1, 0, 0, "", 0, 0, 0, None)).unwrap(), None, "y.exe");
        assert_eq!(s.apply(&parse_tray(&nid(3, 956, 0, 1, 1, 0, 0, "", 0, 0, 0, None)).unwrap(), None, "x.exe"), (true, false));
        assert!(s.remove_window(1));
        assert!(!s.remove_window(1));
        assert_eq!(s.icons().len(), 1);
    }

    #[test]
    fn icons_of_windows_that_are_gone_are_dropped() {
        let mut s: TrayStore<u8> = TrayStore::default();
        s.apply(&parse_tray(&nid(0, 956, 0, 1, 1, 0, 0, "", 0, 0, 0, None)).unwrap(), None, "x.exe");
        s.apply(&parse_tray(&nid(0, 956, 0, 2, 1, 0, 0, "", 0, 0, 0, None)).unwrap(), None, "y.exe");
        assert!(s.remove_dead(|h| h != 2));
        assert_eq!(s.icons().iter().map(|t| t.hwnd).collect::<Vec<_>>(), [1]);
        assert!(!s.remove_dead(|h| h != 2), "nothing more to drop");
    }

    #[test]
    fn adopting_a_guid_icon_then_adding_it_takes_its_window_and_uid() {
        let mut s: TrayStore<u8> = TrayStore::default();
        s.adopt(TrayIcon { id: TrayId::Guid(0xAB), hwnd: 0, uid: 0, callback: 0, icon: Some(1), tip: String::new(), hidden: false, version: 0, exe: "x.exe".into() });
        let add = parse_tray(&nid(0, 956, 1 | 0x20, 42, 7, 0x401, 0, "", 0, 0, 0, Some(0xAB))).unwrap();
        assert_eq!(s.apply(&add, None, "x.exe"), (true, true));
        let t = &s.icons()[0];
        assert_eq!((t.id, t.hwnd, t.uid, t.callback), (TrayId::Guid(0xAB), 42, 7, 0x401));
        assert!(s.adopted().is_empty());
        assert!(s.silent().is_empty());
    }

    #[test]
    fn a_snapshot_adopted_icon_refreshes_until_its_app_sends_a_picture() {
        let id = TrayId::Window(1, 1);
        let held = TrayIcon { id, hwnd: 1, uid: 1, callback: 0, icon: Some(1), tip: "offline".into(), hidden: false, version: 3, exe: "qq.exe".into() };
        let mut s: TrayStore<u8> = TrayStore::default();
        assert!(s.adopt(held));
        assert_eq!(s.snapshot_backed(), vec![id]);
        // Tip-only live change freezes the tip while keeping the picture eligible for refresh.
        let tip_only = parse_tray(&nid(1, 956, NIF_TIP, 1, 1, 0, 0, "connecting", 0, 0, 0, None)).unwrap();
        assert_eq!(s.apply(&tip_only, None, ""), (true, true));
        assert_eq!(s.snapshot_backed(), vec![id]);
        assert!(s.refresh_adopted(id, Some(2), Some("online".into())));
        assert_eq!((s.icons()[0].icon, s.icons()[0].tip.as_str()), (Some(2), "connecting"));
        assert!(!s.refresh_adopted(id, None, Some("stale".into())));
        assert!(!s.refresh_adopted(id, None, None));
        // A live picture replaces the snapshot permanently.
        let with_icon = parse_tray(&nid(1, 956, NIF_ICON, 1, 1, 0, 9, "", 0, 0, 0, None)).unwrap();
        assert_eq!(s.apply(&with_icon, Some(9), ""), (true, true));
        assert!(s.snapshot_backed().is_empty());
        assert!(!s.refresh_adopted(id, Some(3), Some("stale".into())));
        assert_eq!((s.icons()[0].icon, s.icons()[0].tip.as_str()), (Some(9), "connecting"));
    }

    #[test]
    fn a_missed_icon_taken_from_a_change_is_not_overwritten_by_a_snapshot() {
        let mut s: TrayStore<u8> = TrayStore::default();
        let change = parse_tray(&nid(1, 956, NIF_ICON | NIF_TIP, 1, 1, 0, 5, "live", 0, 0, 0, None)).unwrap();
        assert!(s.take_missed(&change, Some(5), "qq.exe"));
        assert!(s.snapshot_backed().is_empty());
        assert!(!s.refresh_adopted(TrayId::Window(1, 1), Some(1), Some("stale".into())));
        assert_eq!((s.icons()[0].icon, s.icons()[0].tip.as_str()), (Some(5), "live"));
    }

    #[test]
    fn a_partial_add_keeps_unsupplied_snapshot_fields_refreshable() {
        let id = TrayId::Window(1, 1);
        let held = TrayIcon { id, hwnd: 1, uid: 1, callback: 0, icon: Some(1), tip: "offline".into(), hidden: false, version: 3, exe: "qq.exe".into() };
        let mut s: TrayStore<u8> = TrayStore::default();
        assert!(s.adopt(held));
        let partial_add = parse_tray(&nid(0, 956, NIF_TIP, 1, 1, 0, 0, "live tip", 0, 0, 0, None)).unwrap();
        assert_eq!(s.apply(&partial_add, None, "qq.exe"), (true, true));
        assert!(s.adopted().is_empty());
        assert!(!s.drop_adopted(&[id]));
        assert_eq!(s.snapshot_backed(), vec![id]);
        assert!(s.refresh_adopted(id, Some(2), Some("stale".into())));
        assert_eq!((s.icons()[0].icon, s.icons()[0].tip.as_str()), (Some(2), "live tip"));
    }
}
