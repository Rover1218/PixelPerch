//! Keys that work in every app: "alt+space" in the settings, registered
//! with Windows for the island's window.

use std::fmt;

use serde::{Deserialize, Deserializer};
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    HOT_KEY_MODIFIERS, MOD_ALT, MOD_CONTROL, MOD_NOREPEAT, MOD_SHIFT, MOD_WIN, RegisterHotKey, UnregisterHotKey, VK_F1, VK_INSERT, VK_OEM_3, VK_SNAPSHOT,
    VK_SPACE,
};

/// What a key does; its number with Windows.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Job {
    Search,
    Screenshot,
    ToggleIsland,
    /// Opens the tab at this place in the row, from 0.
    Tab(u8),
    /// Starts the timer, pauses it or goes on (#549).
    Timer,
}

pub const JOBS: [Job; 13] = [
    Job::Search, Job::Screenshot, Job::ToggleIsland,
    Job::Tab(0), Job::Tab(1), Job::Tab(2), Job::Tab(3), Job::Tab(4), Job::Tab(5), Job::Tab(6), Job::Tab(7), Job::Tab(8),
    Job::Timer,
];

impl Job {
    fn id(self) -> usize {
        match self {
            Job::Search => 1,
            Job::Screenshot => 2,
            Job::ToggleIsland => 3,
            Job::Tab(n) => 4 + usize::from(n),
            Job::Timer => 13,
        }
    }

    pub fn from_id(id: usize) -> Option<Job> {
        JOBS.into_iter().find(|j| j.id() == id)
    }
}

/// A key with at least one of Ctrl, Alt, Shift and Win; or none at all.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct Hotkey(Option<(u32, u16)>);

const MODS: [(&str, HOT_KEY_MODIFIERS); 4] = [("ctrl", MOD_CONTROL), ("alt", MOD_ALT), ("shift", MOD_SHIFT), ("win", MOD_WIN)];

fn key_code(name: &str) -> Option<u16> {
    match name {
        "space" => return Some(VK_SPACE.0),
        "printscreen" => return Some(VK_SNAPSHOT.0),
        "insert" => return Some(VK_INSERT.0),
        "`" => return Some(VK_OEM_3.0),
        _ => {}
    }
    if let Some(n) = name.strip_prefix('f').and_then(|n| n.parse::<u16>().ok()) {
        return (1..=24).contains(&n).then(|| VK_F1.0 + n - 1);
    }
    let one = name.as_bytes();
    (one.len() == 1 && one[0].is_ascii_alphanumeric()).then(|| u16::from(one[0].to_ascii_uppercase()))
}

fn key_name(vk: u16) -> String {
    match vk {
        k if k == VK_SPACE.0 => "Space".into(),
        k if k == VK_SNAPSHOT.0 => "Print Screen".into(),
        k if k == VK_INSERT.0 => "Insert".into(),
        k if k == VK_OEM_3.0 => "`".into(),
        k if (VK_F1.0..VK_F1.0 + 24).contains(&k) => format!("F{}", k - VK_F1.0 + 1),
        k => char::from(k as u8).to_string(),
    }
}

impl Hotkey {
    /// Alt+1 for the first tab, Alt+2 for the second…: only for the first
    /// `on` of the `tabs` there are.
    pub fn for_tab(n: u8, on: u8, tabs: usize) -> Hotkey {
        if n < on.min(9) && usize::from(n) < tabs { Hotkey(Some((MOD_ALT.0, u16::from(b'1' + n)))) } else { Hotkey(None) }
    }

    /// `"ctrl+shift+x"`, or `"off"`. A letter alone (or with Shift only)
    /// would be lost for typing, so it is refused.
    pub fn parse(s: &str) -> Option<Hotkey> {
        let s = s.trim().to_ascii_lowercase();
        if s == "off" {
            return Some(Hotkey(None));
        }
        let mut parts: Vec<&str> = s.split('+').map(str::trim).collect();
        let vk = key_code(parts.pop()?)?;
        let mut mods = 0;
        for p in parts {
            mods |= MODS.iter().find(|(n, _)| *n == p)?.1.0;
        }
        (mods & !MOD_SHIFT.0 != 0).then_some(Hotkey(Some((mods, vk))))
    }

    /// As written in the settings file.
    pub fn is(&self, s: &str) -> bool {
        Hotkey::parse(s) == Some(*self)
    }
}

/// "Alt+Space", as people write it.
impl fmt::Display for Hotkey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let Some((mods, vk)) = self.0 else { return f.write_str("Off") };
        for (name, m) in MODS {
            if mods & m.0 != 0 {
                write!(f, "{}{}+", name[..1].to_uppercase(), &name[1..])?;
            }
        }
        f.write_str(&key_name(vk))
    }
}

impl<'de> Deserialize<'de> for Hotkey {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let s = String::deserialize(d)?;
        Hotkey::parse(&s).ok_or_else(|| serde::de::Error::custom(format!("unknown keys {s:?}, expected something like \"alt+space\" or \"off\"")))
    }
}

/// The keys registered now, one per job.
#[derive(Default)]
pub struct Hotkeys([Hotkey; JOBS.len()]);

impl Hotkeys {
    /// Registers `key` for `job` in place of its old one; false when
    /// another program has it.
    pub fn set(&mut self, hwnd: HWND, job: Job, key: Hotkey) -> bool {
        let id = job.id();
        let slot = &mut self.0[id - 1];
        let id = id as i32;
        if *slot == key {
            return true;
        }
        unsafe {
            if slot.0.is_some() {
                let _ = UnregisterHotKey(Some(hwnd), id);
            }
            let ours = match key.0 {
                Some((mods, vk)) => RegisterHotKey(Some(hwnd), id, HOT_KEY_MODIFIERS(mods) | MOD_NOREPEAT, u32::from(vk)).is_ok(),
                None => true,
            };
            // Refused: the next call tries again.
            *slot = if ours { key } else { Hotkey::default() };
            ours
        }
    }
}

/// Keys another program had, and how often they were asked for.
#[derive(Default)]
pub struct Refused(Vec<(Hotkey, u32)>);

impl Refused {
    /// The keys refused this time. Gives those to tell the user about: the
    /// second time only, as a copy of ours may just be closing.
    pub fn note(&mut self, now: &[Hotkey]) -> Vec<Hotkey> {
        let times = |k: &Hotkey| self.0.iter().find(|(o, _)| o == k).map_or(1, |(_, n)| n + 1);
        self.0 = now.iter().map(|k| (*k, times(k))).collect();
        self.0.iter().filter(|(_, n)| *n == 2).map(|(k, _)| *k).collect()
    }

    /// When to ask again (ms).
    pub fn wait(&self) -> Option<u32> {
        let least = self.0.iter().map(|(_, n)| *n).min()?;
        Some(if least == 1 { 3_000 } else { 30_000 })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_refused_key_is_asked_for_again_and_told_once() {
        let key = Hotkey::parse("alt+space").unwrap();
        let mut r = Refused::default();
        assert!(r.note(&[key]).is_empty() && r.wait() == Some(3_000));
        assert_eq!(r.note(&[key]), [key]);
        assert!(r.note(&[key]).is_empty() && r.wait() == Some(30_000));
        assert!(r.note(&[]).is_empty() && r.wait().is_none());
    }

    #[test]
    fn keys_are_read_as_people_write_them() {
        assert_eq!(Hotkey::parse("alt+space").unwrap().to_string(), "Alt+Space");
        assert_eq!(Hotkey::parse(" Ctrl + Shift + x ").unwrap().to_string(), "Ctrl+Shift+X");
        assert_eq!(Hotkey::parse("ctrl+printscreen").unwrap().to_string(), "Ctrl+Print Screen");
        assert_eq!(Hotkey::parse("win+f12").unwrap().to_string(), "Win+F12");
        assert_eq!(Hotkey::parse("off").unwrap(), Hotkey::default());
    }

    #[test]
    fn keys_needed_for_typing_are_refused() {
        for s in ["a", "space", "shift+a", "ctrl+", "ctrl+nonsense", "foo+a", "", "alt+f25"] {
            assert_eq!(Hotkey::parse(s), None, "{s:?}");
        }
    }

    #[test]
    fn only_the_chosen_tabs_that_exist_get_a_key() {
        assert!(Hotkey::for_tab(0, 2, 14).is("alt+1"));
        assert!(Hotkey::for_tab(1, 2, 14).is("alt+2"));
        assert!(Hotkey::for_tab(2, 2, 14).is("off"), "other apps keep Alt+3");
        assert!(Hotkey::for_tab(1, 9, 1).is("off"), "there is no second tab");
        assert!(Hotkey::for_tab(8, 200, 14).is("alt+9"));
        assert!(Hotkey::for_tab(0, 0, 14).is("off"));
    }

    #[test]
    fn jobs_come_back_from_their_numbers() {
        for (slot, j) in JOBS.into_iter().enumerate() {
            assert_eq!(j.id() - 1, slot);
            assert_eq!(Job::from_id(j.id()), Some(j));
        }
        assert_eq!(Job::from_id(3), Some(Job::ToggleIsland));
        assert_eq!(Job::from_id(5), Some(Job::Tab(1)));
        assert_eq!(Job::from_id(13), Some(Job::Timer));
        assert_eq!(Job::from_id(14), None);
        assert_eq!(Job::from_id(0), None);
    }
}
