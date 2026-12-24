//! Asks wireless mice, keyboards and headsets for their battery, through the
//! USB receiver they came with. Only questions are sent, nothing is changed.
//!
//! What to ask was learned from OpenTaskbar (github.com/alztrk/opentaskbar,
//! MIT License, Copyright (c) 2026 OpenTaskbar contributors) and Solaar's
//! notes on Logitech's HID++; the code is our own.
//!
//! The makers' own programs may ask at the same time. Windows gives every
//! open handle its own copy of all answers, so each takes only what fits its
//! own question.

use std::time::{Duration, Instant};

use windows::Win32::Devices::HumanInterfaceDevice::{
    HIDP_CAPS, HIDP_STATUS_SUCCESS, HidD_FreePreparsedData, HidD_GetHidGuid, HidD_GetPreparsedData, HidD_GetProductString, HidP_GetCaps,
    PHIDP_PREPARSED_DATA,
};
use windows::Win32::Foundation::{CloseHandle, ERROR_IO_PENDING, GENERIC_READ, GENERIC_WRITE, HANDLE, WAIT_OBJECT_0};
use windows::Win32::Storage::FileSystem::{CreateFileW, FILE_FLAG_OVERLAPPED, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING, ReadFile, WriteFile};
use windows::Win32::System::IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED};
use windows::Win32::System::Threading::{CreateEventW, ResetEvent, WaitForSingleObject};
use windows::core::HSTRING;

use crate::controls::bluetooth::interfaces;

/// How long a device may take to answer: a mouse that rests needs nearly two
/// seconds. One that is off never does.
const WAIT: Duration = Duration::from_millis(2500);
/// Longer names are cut.
const NAME_MAX: usize = 48;

const LOGITECH: u16 = 0x046D;
const STEELSERIES: u16 = 0x1038;

/// In the order the dock shows them.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Kind {
    Headset,
    Mouse,
    Keyboard,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Device {
    /// The receiver it belongs to, and its number there.
    pub receiver: String,
    pub slot: u8,
    pub kind: Kind,
    pub name: String,
    /// 0 to 100.
    pub level: u8,
    pub charging: bool,
}

/// What one look found.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Found {
    pub devices: Vec<Device>,
    /// Receivers that are plugged in, but whose devices may be asleep: a
    /// mouse that lies still doesn't answer.
    pub receivers: Vec<String>,
}

/// Asks everything that is plugged in, which takes some seconds. `known` is
/// what was found before.
pub fn look(known: &[Device]) -> Found {
    let mut found = Found::default();
    let guid = unsafe { HidD_GetHidGuid() };
    for path in interfaces(&guid) {
        // Known by its path, so nothing else is even opened.
        let Some((vendor, product)) = ids(&path) else { continue };
        match vendor {
            // Logitech's webcams (08xx, 09xx) can hang when they are asked.
            LOGITECH if !(0x0800..=0x09FF).contains(&product) => logitech(&path, product, known, &mut found),
            STEELSERIES => found.devices.extend(steps_of(product).and_then(|steps| headset(&path, steps))),
            _ => {}
        }
    }
    found
}

/// Vendor and product out of "\\?\hid#vid_046d&pid_c547&mi_02…".
fn ids(path: &str) -> Option<(u16, u16)> {
    let path = path.to_ascii_lowercase();
    let after = |key: &str| {
        let at = path.find(key)? + key.len();
        u16::from_str_radix(path.get(at..at + 4)?, 16).ok()
    };
    Some((after("vid_")?, after("pid_")?))
}

// SteelSeries Arctis Nova 7 and its relatives.

/// Whether a headset tells its battery in four steps (true) or in percent;
/// `None` for one we don't know how to ask.
fn steps_of(product: u16) -> Option<bool> {
    match product {
        0x2202 | 0x2204 | 0x2206 | 0x2208 | 0x220A | 0x223A | 0x225A | 0x227A | 0x22A4 => Some(true),
        0x2258 | 0x227E | 0x2298 | 0x229E | 0x22A1 | 0x22A5 | 0x22A7 | 0x22A9 | 0x22AB | 0x22AD => Some(false),
        _ => None,
    }
}

fn headset(path: &str, steps: bool) -> Option<Device> {
    let hid = Hid::open(path, |c| c.UsagePage == 0xFFC0 && c.Usage == 1 && c.OutputReportByteLength >= 64)?;
    let answer = hid.ask(&[0x00, 0xB0], |r| r.len() > 4 && r[1] == 0xB0 && r[4] <= 3)?;
    let (level, charging) = nova(&answer, steps)?;
    let name = hid.product().unwrap_or_else(|| "SteelSeries".into());
    Some(Device { receiver: path.into(), slot: 0, kind: Kind::Headset, name, level, charging })
}

/// The battery in a Nova 7's answer; `None` while the headset is off.
fn nova(r: &[u8], steps: bool) -> Option<(u8, bool)> {
    let charging = match r[4] {
        1 | 2 => true,
        3 => false,
        _ => return None,
    };
    let level = match r[3] {
        // Newer firmware of the first kind says percent too.
        n if steps && n <= 4 => n * 25,
        n if n <= 100 => n,
        _ => return None,
    };
    Some((level, charging))
}

// Logitech HID++ 2.0.

const LONG: u8 = 0x11;
const LONG_LEN: usize = 20;
/// Marks our questions among those of G HUB.
const OURS: u8 = 0x0B;
const NAME: u16 = 0x0005;
const BATTERY_STATUS: u16 = 0x1000;
const UNIFIED_BATTERY: u16 = 0x1004;

fn logitech(path: &str, product: u16, known: &[Device], found: &mut Found) {
    let long = |c: &HIDP_CAPS| c.UsagePage == 0xFF00 && c.Usage == 2 && usize::from(c.OutputReportByteLength) == LONG_LEN;
    let Some(hid) = Hid::open(path, long) else { return };
    // A receiver has up to six devices; one on a cable is asked itself.
    let receiver = (0xC500..=0xC5FF).contains(&product);
    if receiver {
        found.receivers.push(path.into());
    }
    let slots: &[u8] = if receiver { &[1, 2, 3, 4, 5, 6] } else { &[0xFF] };
    for (slot, at) in who_answers(&hid, slots) {
        let before = known.iter().find(|d| d.receiver == path && d.slot == slot);
        found.devices.extend(hidpp_device(&hid, path, slot, at, before));
    }
}

/// The devices that are there, each with its place for the newer battery
/// feature (0 for none). All are asked at once, as an empty slot is silent.
fn who_answers(hid: &Hid, slots: &[u8]) -> Vec<(u8, u8)> {
    let until = Instant::now() + WAIT;
    for slot in slots {
        hid.send(&question(*slot, 0, 0, UNIFIED_BATTERY.to_be_bytes()), until);
    }
    let mut there: Vec<(u8, u8)> = Vec::new();
    while there.len() < slots.len() {
        let Some(r) = hid.receive(until) else { break };
        if r.len() >= 7 && r[2..4] == [0, OURS] && slots.contains(&r[1]) && there.iter().all(|(s, _)| *s != r[1]) {
            there.push((r[1], r[4]));
        }
    }
    there
}

/// `before` is what it said last time: its name needn't be asked again.
fn hidpp_device(hid: &Hid, path: &str, slot: u8, battery: u8, before: Option<&Device>) -> Option<Device> {
    let call = |feature: u8, function: u8, args: [u8; 2]| {
        let ask = question(slot, feature, function, args);
        // An answer repeats the question's start; an error has FF before it.
        let r = hid.ask(&ask, |r| r.len() >= 7 && r[1] == slot && (r[2..4] == ask[2..4] || (r[2] == 0xFF && r[3..5] == ask[2..4])))?;
        Some(r).filter(|r| r[2] == feature)
    };
    // Every device has its features in an order of its own; 0 is "not there".
    let find = |id: u16| Some(call(0, 0, id.to_be_bytes())?[4]);
    let (level, charging) = match battery {
        0 => match find(BATTERY_STATUS)? {
            0 => return None,
            at => status(&call(at, 0, [0; 2])?)?,
        },
        at => unified(&call(at, 1, [0; 2])?)?,
    };
    if let Some(d) = before {
        return Some(Device { level, charging, ..d.clone() });
    }
    let at = find(NAME).filter(|at| *at != 0)?;
    let kind = kind_of(call(at, 2, [0; 2])?[4]);
    let len = usize::from(call(at, 0, [0; 2])?[4]).min(NAME_MAX);
    let mut name = Vec::new();
    while name.len() < len {
        name.extend_from_slice(&call(at, 1, [name.len() as u8, 0])?[4..]);
    }
    name.truncate(len);
    Some(Device { receiver: path.into(), slot, kind, name: text(&name).unwrap_or_else(|| "Logitech".into()), level, charging })
}

fn question(slot: u8, feature: u8, function: u8, args: [u8; 2]) -> [u8; LONG_LEN] {
    let mut q = [0; LONG_LEN];
    q[..6].copy_from_slice(&[LONG, slot, feature, function << 4 | OURS, args[0], args[1]]);
    q
}

/// Percent, a rough level for devices that don't know theirs, and charging.
fn unified(r: &[u8]) -> Option<(u8, bool)> {
    let charging = (1..=3).contains(&r[6]);
    let level = match (r[4], r[5]) {
        (n @ 1..=100, _) => n,
        (_, l) if l & 8 != 0 => 90,
        (_, l) if l & 4 != 0 => 50,
        (_, l) if l & 2 != 0 => 20,
        (_, l) if l & 1 != 0 => 5,
        _ => return None,
    };
    Some((level, charging))
}

/// Older devices. While charging they often don't know their level.
fn status(r: &[u8]) -> Option<(u8, bool)> {
    match (r[4], r[6]) {
        (n @ 1..=100, s) => Some((n, (1..=4).contains(&s))),
        (0, 3) => Some((100, true)),
        _ => None,
    }
}

fn kind_of(n: u8) -> Kind {
    match n {
        0 | 2 => Kind::Keyboard,
        8 => Kind::Headset,
        _ => Kind::Mouse,
    }
}

fn text(bytes: &[u8]) -> Option<String> {
    let s = String::from_utf8_lossy(bytes);
    let s = s.trim_matches(|c: char| c.is_control() || c.is_whitespace());
    (!s.is_empty()).then(|| s.into())
}

// One device's open line.

struct Hid {
    file: HANDLE,
    done: HANDLE,
    input: usize,
    output: usize,
}

impl Hid {
    /// Opens it if it is the part of the device that `fits` looks for.
    fn open(path: &str, fits: impl Fn(&HIDP_CAPS) -> bool) -> Option<Hid> {
        unsafe {
            let access = (GENERIC_READ | GENERIC_WRITE).0;
            let file = CreateFileW(&HSTRING::from(path), access, FILE_SHARE_READ | FILE_SHARE_WRITE, None, OPEN_EXISTING, FILE_FLAG_OVERLAPPED, None).ok()?;
            let mut hid = Hid { file, done: HANDLE::default(), input: 0, output: 0 };
            let caps = hid.caps().filter(|c| fits(c))?;
            hid.done = CreateEventW(None, true, false, None).ok()?;
            (hid.input, hid.output) = (caps.InputReportByteLength.into(), caps.OutputReportByteLength.into());
            Some(hid)
        }
    }

    fn caps(&self) -> Option<HIDP_CAPS> {
        unsafe {
            let mut data = PHIDP_PREPARSED_DATA::default();
            if HidD_GetPreparsedData(self.file, &mut data) == 0 {
                return None;
            }
            let mut caps = HIDP_CAPS::default();
            let ok = HidP_GetCaps(data, &mut caps) == HIDP_STATUS_SUCCESS;
            HidD_FreePreparsedData(data);
            ok.then_some(caps)
        }
    }

    fn product(&self) -> Option<String> {
        let mut name = [0u16; 127];
        let ok = unsafe { HidD_GetProductString(self.file, name.as_mut_ptr().cast(), size_of_val(&name) as u32) } != 0;
        let end = name.iter().position(|c| *c == 0)?;
        let name = String::from_utf16_lossy(&name[..end]);
        (ok && !name.trim().is_empty()).then(|| name.trim().into())
    }

    /// Sends a question and waits for the answer that `fits` it.
    fn ask(&self, question: &[u8], fits: impl Fn(&[u8]) -> bool) -> Option<Vec<u8>> {
        let until = Instant::now() + WAIT;
        self.send(question, until)?;
        loop {
            let answer = self.receive(until)?;
            if fits(&answer) {
                return Some(answer);
            }
        }
    }

    fn send(&self, question: &[u8], until: Instant) -> Option<usize> {
        // Windows takes only whole reports.
        let mut whole = question.to_vec();
        whole.resize(self.output, 0);
        self.finish(until, |o| unsafe { WriteFile(self.file, Some(&whole), None, Some(o)) })
    }

    fn receive(&self, until: Instant) -> Option<Vec<u8>> {
        let mut answer = vec![0; self.input];
        let n = self.finish(until, |o| unsafe { ReadFile(self.file, Some(&mut answer), None, Some(o)) })?;
        answer.truncate(n);
        Some(answer)
    }

    /// Runs one read or write until it is done, or takes it back. It has
    /// always ended when this returns: Windows writes into its buffer.
    fn finish(&self, until: Instant, start: impl FnOnce(*mut OVERLAPPED) -> windows::core::Result<()>) -> Option<usize> {
        unsafe {
            let mut o = OVERLAPPED { hEvent: self.done, ..OVERLAPPED::default() };
            ResetEvent(self.done).ok()?;
            let o: *mut OVERLAPPED = &mut o;
            if let Err(e) = start(o)
                && e.code() != ERROR_IO_PENDING.to_hresult()
            {
                return None;
            }
            let left = until.saturating_duration_since(Instant::now()).as_millis() as u32;
            if WaitForSingleObject(self.done, left) != WAIT_OBJECT_0 {
                let _ = CancelIoEx(self.file, Some(o));
            }
            let mut n = 0;
            GetOverlappedResult(self.file, o, &mut n, true).ok().map(|()| n as usize)
        }
    }
}

impl Drop for Hid {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseHandle(self.file);
            if !self.done.is_invalid() {
                let _ = CloseHandle(self.done);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_path_names_its_maker_and_product() {
        assert_eq!(ids(r"\\?\HID#VID_046D&PID_C547&MI_02&Col02#7&1&0&0001#{4d1e55b2}"), Some((0x046D, 0xC547)));
        assert_eq!(ids(r"\\?\hid#vid_1038&pid_22"), None);
        assert_eq!(ids(r"\\?\hid#{00001812-0000}_dev_vid&02046d"), None);
    }

    #[test]
    fn a_headset_that_is_off_has_no_battery() {
        let answer = |level, state| [0, 0xB0, 0, level, state, 0, 0, 0];
        assert_eq!(nova(&answer(3, 0), true), None);
        assert_eq!(nova(&answer(3, 3), true), Some((75, false)));
        assert_eq!(nova(&answer(4, 1), true), Some((100, true)));
        assert_eq!(nova(&answer(60, 3), true), Some((60, false)));
        // One that says percent means it, also when nearly empty.
        assert_eq!(nova(&answer(3, 3), false), Some((3, false)));
        assert_eq!(nova(&answer(200, 3), false), None);
    }

    #[test]
    fn logitech_says_percent_or_a_rough_level() {
        let answer = |a, b, c| [LONG, 1, 6, 0x1B, a, b, c];
        assert_eq!(unified(&answer(79, 8, 0)), Some((79, false)));
        assert_eq!(unified(&answer(100, 8, 3)), Some((100, true)));
        assert_eq!(unified(&answer(0, 4, 1)), Some((50, true)));
        assert_eq!(unified(&answer(0, 0, 0)), None);
        assert_eq!(status(&answer(30, 20, 0)), Some((30, false)));
        assert_eq!(status(&answer(0, 0, 3)), Some((100, true)));
        assert_eq!(status(&answer(0, 0, 1)), None);
    }

    #[test]
    fn a_question_is_a_whole_report_with_our_mark() {
        let q = question(1, 0, 0, UNIFIED_BATTERY.to_be_bytes());
        assert_eq!((q[..6].to_vec(), q.len()), (vec![0x11, 1, 0, 0x0B, 0x10, 0x04], 20));
        assert_eq!(question(2, 6, 1, [0; 2])[3], 0x1B);
        assert_eq!(text(b"G502 X PLUS\0\0"), Some("G502 X PLUS".into()));
        assert_eq!(text(&[0, 0]), None);
    }

    /// cargo test live_batteries -- --ignored --nocapture
    #[test]
    #[ignore = "asks the wireless devices on this PC"]
    fn live_batteries() {
        let mut known = Vec::new();
        for _ in 0..4 {
            let t = Instant::now();
            let f = look(&known);
            for d in &f.devices {
                println!("{:?} {} slot {}: {}% charging {}", d.kind, d.name, d.slot, d.level, d.charging);
            }
            println!("{} receivers, {:?}", f.receivers.len(), t.elapsed());
            known = f.devices;
        }
    }
}
