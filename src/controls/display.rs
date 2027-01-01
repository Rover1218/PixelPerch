//! Screen brightness: the built-in panel through WMI, external monitors
//! through DDC/CI. Both are best-effort; a PC with neither gets Unsupported.
//! Contrast is for external monitors only, and they are first asked about it
//! when someone wants to see or change it.

use std::cell::Cell;
use std::collections::{BTreeMap, HashSet};
use std::sync::Mutex;

use windows::Win32::Devices::Display::{
    DestroyPhysicalMonitors, GetMonitorBrightness, GetNumberOfPhysicalMonitorsFromHMONITOR, GetPhysicalMonitorsFromHMONITOR,
    GetVCPFeatureAndVCPFeatureReply, PHYSICAL_MONITOR, SetMonitorBrightness, SetVCPFeature,
};
use windows::Win32::Foundation::{LPARAM, RECT};
use windows::Win32::Graphics::Gdi::{
    DISPLAY_DEVICEW, EnumDisplayDevicesW, EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITORINFOEXW,
};
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, CoCreateInstance, CoSetProxyBlanket, EOAC_NONE, RPC_C_AUTHN_LEVEL_CALL, RPC_C_IMP_LEVEL_IMPERSONATE,
};
use windows::Win32::System::Rpc::{RPC_C_AUTHN_WINNT, RPC_C_AUTHZ_NONE};
use windows::Win32::System::Variant::{VARIANT, VARIANT_0, VARIANT_0_0, VARIANT_0_0_0, VT_I4};
use windows::Win32::System::Wmi::{
    IWbemClassObject, IWbemLocator, IWbemServices, WBEM_FLAG_FORWARD_ONLY, WBEM_FLAG_RETURN_IMMEDIATELY, WBEM_INFINITE,
    WbemLocator,
};
use windows::core::{BOOL, BSTR, PCWSTR, Result, w};

/// A screen whose brightness can change.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Screen {
    /// The laptop's own panel, through WMI.
    BuiltIn,
    /// An external monitor that answers DDC/CI: the 1st, 2nd, ... one.
    External(usize),
}

/// The contrast of the chosen screen.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Contrast {
    /// Nobody wanted to know yet.
    #[default]
    Unasked,
    /// This screen has none that can be changed.
    Missing,
    /// 0..=1 of what the monitor allows.
    At(f32),
}

/// The screens in the order the brightness card goes through them: the
/// built-in panel first.
pub fn screens(built_in: bool, externals: usize) -> Vec<Screen> {
    built_in.then_some(Screen::BuiltIn).into_iter().chain((0..externals).map(Screen::External)).collect()
}

/// The next screen after `now` (the first when `now` is gone).
pub fn next_screen(all: &[Screen], now: Option<Screen>) -> Option<Screen> {
    let at = now.and_then(|n| all.iter().position(|s| *s == n));
    match at {
        Some(i) => all.get((i + 1) % all.len()).copied(),
        None => all.first().copied(),
    }
}

pub struct Display {
    wmi: Option<IWbemServices>,
    built_in: bool,
    /// External monitors that answered DDC/CI when last looked for.
    ddc: Vec<Ddc>,
    /// The screen the slider changes; only that one (#36).
    chosen: Option<Screen>,
    /// The physical identity of `chosen` when it is an external monitor, so
    /// rediscovery keeps the same target even if another monitor drops out or
    /// shares an HMONITOR with a sibling.
    chosen_key: Option<DdcTarget>,
    /// The monitors there were when last looked for (handles and device IDs).
    monitors: Vec<MonitorKey>,
    /// When the chosen screen last failed to answer and was looked for again.
    looked: Option<std::time::Instant>,
    /// Someone looks at the contrast: each screen chosen is asked for its own.
    contrast_shown: bool,
}

impl Display {
    pub fn new() -> Display {
        let wmi = connect().ok();
        let mut d = Display { wmi, built_in: false, ddc: Vec::new(), chosen: None, chosen_key: None, monitors: Vec::new(), looked: None, contrast_shown: false };
        d.find_screens();
        d
    }

    /// Looks again for the screens whose brightness can change. It talks to
    /// each external monitor, which is slow: only at the start, when a
    /// monitor comes or goes, and when the user switches screens.
    fn find_screens(&mut self) {
        self.built_in = self.wmi.as_ref().is_some_and(|s| wmi_brightness(s).is_ok());
        let list = connected_monitors();
        self.ddc = ddc_screens(&list);
        self.monitors = list.into_iter().map(|(_, k)| k).collect();
        no_contrast().retain(|f| self.monitors.contains(&f.key.key));
        let all = self.screens();
        if let Some(target) = &self.chosen_key {
            if let Some(i) = self.ddc.iter().position(|m| &m.target == target) {
                self.chosen = Some(Screen::External(i));
            } else {
                self.chosen = all.first().copied();
                self.chosen_key = self.chosen_external_key();
            }
        } else if self.chosen.is_none_or(|c| !all.contains(&c)) {
            self.chosen = all.first().copied();
            self.chosen_key = self.chosen_external_key();
        }
    }

    fn chosen_external_key(&self) -> Option<DdcTarget> {
        match self.chosen? {
            Screen::BuiltIn => None,
            Screen::External(i) => self.ddc.get(i).map(|m| m.target.clone()),
        }
    }

    /// A monitor was plugged in, out or swapped: look again.
    pub fn follow_monitors(&mut self) {
        let now: Vec<MonitorKey> = connected_monitors().into_iter().map(|(_, k)| k).collect();
        if now != self.monitors {
            self.find_screens();
        }
    }

    /// The chosen screen didn't answer (its handle can go stale over sleep):
    /// looks for the screens again, at most every half minute, and reads
    /// the brightness again.
    pub fn look_again(&mut self) -> Option<f32> {
        let now = std::time::Instant::now();
        if !should_look_again(self.chosen, self.looked, now) {
            return None;
        }
        self.looked = Some(now);
        self.find_screens();
        self.brightness()
    }

    /// Like `look_again`, but also reports whether the rediscovered screen is
    /// the same physical target that failed. Returns `None` when skipped by
    /// cooldown (so callers keep their cached brightness).
    pub fn look_again_same_target(&mut self) -> Option<(Option<f32>, bool)> {
        let now = std::time::Instant::now();
        if !should_look_again(self.chosen, self.looked, now) {
            return None;
        }
        let before = (self.chosen.map(|s| matches!(s, Screen::BuiltIn)), self.chosen_key.clone());
        self.looked = Some(now);
        self.find_screens();
        let fresh = self.brightness();
        let after = (self.chosen.map(|s| matches!(s, Screen::BuiltIn)), self.chosen_key.clone());
        Some((fresh, same_target(before, after)))
    }

    pub fn screens(&self) -> Vec<Screen> {
        screens(self.built_in, self.ddc.len())
    }

    pub fn chosen(&self) -> Option<Screen> {
        self.chosen
    }

    /// Which external monitor is chosen; none for the built-in screen.
    pub fn target(&self) -> Option<&DdcTarget> {
        self.chosen_key.as_ref()
    }

    /// The slider goes on to the next screen.
    pub fn switch_screen(&mut self) {
        self.find_screens();
        self.chosen = next_screen(&self.screens(), self.chosen);
        self.chosen_key = self.chosen_external_key();
    }

    /// The chosen screen's brightness, 0..=1.
    pub fn brightness(&self) -> Option<f32> {
        match self.chosen? {
            Screen::BuiltIn => self.wmi.as_ref().and_then(|s| wmi_brightness(s).ok()).map(|v| f32::from(v) / 100.0),
            Screen::External(i) => self.ddc.get(i)?.get(),
        }
    }

    /// Changes the chosen screen only.
    pub fn set_brightness(&self, v: f32) -> bool {
        let pct = (v.clamp(0.0, 1.0) * 100.0).round() as u8;
        match self.chosen {
            Some(Screen::BuiltIn) => self.wmi.as_ref().is_some_and(|s| wmi_set(s, pct).is_ok()),
            Some(Screen::External(i)) => self.ddc.get(i).is_some_and(|m| m.set(v)),
            None => false,
        }
    }

    fn chosen_monitor(&self) -> Option<&Ddc> {
        match self.chosen? {
            Screen::BuiltIn => None,
            Screen::External(i) => self.ddc.get(i),
        }
    }

    /// Whether the contrast is looked at: then it is read anew.
    pub fn show_contrast(&mut self, on: bool) {
        self.contrast_shown = on;
        if on && let Some(m) = self.chosen_monitor() && m.contrast.get() != Contrast::Missing {
            m.contrast.set(Contrast::Unasked);
        }
    }

    /// The chosen screen's contrast. Only one that is looked at is asked for.
    pub fn contrast(&self) -> Contrast {
        let Some(m) = self.chosen_monitor() else { return Contrast::Missing };
        if self.contrast_shown { m.ask_contrast() } else { m.contrast.get() }
    }

    /// Changes the chosen screen's contrast only. A monitor without one is
    /// never sent a change.
    pub fn set_contrast(&self, v: f32) -> bool {
        self.chosen_monitor().is_some_and(|m| m.set_contrast(v))
    }
}

fn connect() -> Result<IWbemServices> {
    unsafe {
        let loc: IWbemLocator = CoCreateInstance(&WbemLocator, None, CLSCTX_INPROC_SERVER)?;
        let svc = loc.ConnectServer(&BSTR::from(r"root\wmi"), &BSTR::new(), &BSTR::new(), &BSTR::new(), 0, &BSTR::new(), None)?;
        CoSetProxyBlanket(&svc, RPC_C_AUTHN_WINNT, RPC_C_AUTHZ_NONE, None, RPC_C_AUTHN_LEVEL_CALL, RPC_C_IMP_LEVEL_IMPERSONATE, None, EOAC_NONE)?;
        Ok(svc)
    }
}

fn first(svc: &IWbemServices, query: &str) -> Result<IWbemClassObject> {
    unsafe {
        let it = svc.ExecQuery(&BSTR::from("WQL"), &BSTR::from(query), WBEM_FLAG_FORWARD_ONLY | WBEM_FLAG_RETURN_IMMEDIATELY, None)?;
        let mut row = [None];
        let mut got = 0u32;
        it.Next(WBEM_INFINITE, &mut row, &mut got).ok()?;
        row[0].take().ok_or_else(|| windows::core::Error::from_hresult(windows::Win32::Foundation::E_FAIL))
    }
}

fn wmi_brightness(svc: &IWbemServices) -> Result<u8> {
    let obj = first(svc, "SELECT CurrentBrightness FROM WmiMonitorBrightness WHERE Active=TRUE")?;
    let mut v = VARIANT::default();
    unsafe { obj.Get(w!("CurrentBrightness"), 0, &mut v, None, None)? };
    u32::try_from(&v).map(|x| x.min(100) as u8)
}

/// A VT_I4 variant (WMI coerces it to the property's integer type).
fn int_variant(v: i32) -> VARIANT {
    let inner = VARIANT_0_0 { vt: VT_I4, wReserved1: 0, wReserved2: 0, wReserved3: 0, Anonymous: VARIANT_0_0_0 { lVal: v } };
    VARIANT { Anonymous: VARIANT_0 { Anonymous: std::mem::ManuallyDrop::new(inner) } }
}

fn wmi_set(svc: &IWbemServices, pct: u8) -> Result<()> {
    unsafe {
        let inst = first(svc, "SELECT * FROM WmiMonitorBrightnessMethods WHERE Active=TRUE")?;
        let mut path = VARIANT::default();
        inst.Get(w!("__PATH"), 0, &mut path, None, None)?;
        let path = BSTR::try_from(&path)?;
        let mut class = None;
        svc.GetObject(&BSTR::from("WmiMonitorBrightnessMethods"), Default::default(), None, Some(&mut class), None)?;
        let class = class.ok_or_else(|| windows::core::Error::from_hresult(windows::Win32::Foundation::E_FAIL))?;
        let mut def = None;
        class.GetMethod(w!("WmiSetBrightness"), 0, &mut def, std::ptr::null_mut())?;
        let def = def.ok_or_else(|| windows::core::Error::from_hresult(windows::Win32::Foundation::E_FAIL))?;
        let args = def.SpawnInstance(0)?;
        args.Put(w!("Timeout"), 0, &int_variant(0), 0)?;
        args.Put(w!("Brightness"), 0, &int_variant(i32::from(pct)), 0)?;
        svc.ExecMethod(&path, &BSTR::from("WmiSetBrightness"), Default::default(), None, &args, None, None)
    }
}

/// How an external monitor answered a brightness question.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum DdcWay {
    /// The high-level `GetMonitorBrightness` / `SetMonitorBrightness` API.
    HighLevel,
    /// Low-level DDC/CI VCP luminance (`0x10`), for monitors (often over
    /// DisplayPort) where the high-level call fails or lacks capabilities data.
    Vcp,
}

/// Outcome of a single DDC/CI brightness query.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ProbeReply {
    /// The API call failed (no DDC/CI reply).
    NoReply,
    /// The monitor acknowledged the call, but its range cannot be used.
    Unusable,
    /// The monitor returned a usable `(min, cur, max)` range.
    Usable(u32, u32, u32),
}

impl ProbeReply {
    fn usable(self) -> Option<(u32, u32, u32)> {
        match self {
            ProbeReply::Usable(min, cur, max) => Some((min, cur, max)),
            ProbeReply::NoReply | ProbeReply::Unusable => None,
        }
    }

    fn answered(self) -> bool {
        !matches!(self, ProbeReply::NoReply)
    }
}

/// Physical monitor identity, including its index within `HMONITOR` so
/// monitors grouped under the same `HMONITOR` stay distinguishable.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DdcTarget {
    key: MonitorKey,
    physical_index: usize,
}

/// One external monitor that speaks DDC/CI, with the range it reported.
struct Ddc {
    target: DdcTarget,
    monitor: PHYSICAL_MONITOR,
    way: Cell<DdcWay>,
    min: Cell<u32>,
    max: Cell<u32>,
    /// What it said when it was looked for, until that is read.
    said: Cell<Option<f32>>,
    contrast: Cell<Contrast>,
    /// The highest contrast it takes, once known; the lowest is 0.
    contrast_max: Cell<u32>,
}

/// MCCS VCP code for display luminance (brightness).
const VCP_LUMINANCE: u8 = 0x10;
/// The same for contrast.
const VCP_CONTRAST: u8 = 0x12;

/// How long a monitor that was just asked gets before it is asked again: the
/// DDC/CI standard gives it 50 ms.
const DDC_PAUSE: std::time::Duration = std::time::Duration::from_millis(60);

/// Tries a DDC/CI call once, then once more after `pause` when it misses.
fn retry_ddc<T>(mut ask: impl FnMut() -> Option<T>, mut pause: impl FnMut()) -> Option<T> {
    ask().or_else(|| {
        pause();
        ask()
    })
}

/// Picks the high-level brightness API when it answers, otherwise falls back
/// to low-level VCP luminance.
fn choose_ddc<T>(high: impl FnOnce() -> Option<T>, vcp: impl FnOnce() -> Option<T>) -> Option<(DdcWay, T)> {
    high().map(|v| (DdcWay::HighLevel, v)).or_else(|| vcp().map(|v| (DdcWay::Vcp, v)))
}

/// Maps a normalized slider fraction `0..=1` onto `[min, max]`.
fn target_level(min: u32, max: u32, v: f32) -> u32 {
    min + ((max - min) as f32 * v.clamp(0.0, 1.0)).round() as u32
}

/// True only when both targets refer to the exact same physical screen.
fn same_target(before: (Option<bool>, Option<DdcTarget>), after: (Option<bool>, Option<DdcTarget>)) -> bool {
    before.0.is_some() && before == after
}

/// Where `cur` lies in the range a monitor reported, 0..=1.
fn level(min: u32, cur: u32, max: u32) -> Option<f32> {
    (max > min).then(|| (cur.clamp(min, max) - min) as f32 / (max - min) as f32)
}

fn read_high_level(monitor: &PHYSICAL_MONITOR) -> ProbeReply {
    let (mut min, mut cur, mut max) = (0u32, 0u32, 0u32);
    let ok = unsafe { GetMonitorBrightness(monitor.hPhysicalMonitor, &mut min, &mut cur, &mut max) } != 0;
    if !ok {
        ProbeReply::NoReply
    } else if level(min, cur, max).is_some() {
        ProbeReply::Usable(min, cur, max)
    } else {
        ProbeReply::Unusable
    }
}

fn read_vcp(monitor: &PHYSICAL_MONITOR, code: u8) -> ProbeReply {
    let (mut cur, mut max) = (0u32, 0u32);
    let ok = unsafe { GetVCPFeatureAndVCPFeatureReply(monitor.hPhysicalMonitor, code, None, &mut cur, Some(&mut max)) } != 0;
    if !ok {
        ProbeReply::NoReply
    } else if level(0, cur, max).is_some() {
        ProbeReply::Usable(0, cur, max)
    } else {
        ProbeReply::Unusable
    }
}

impl Ddc {
    /// Some monitors don't answer a second question right after the first:
    /// what it said when it was looked for counts once (#273).
    fn get(&self) -> Option<f32> {
        self.said.take().or_else(|| {
            let (min, cur, max) = match self.way.get() {
                DdcWay::HighLevel => read_high_level(&self.monitor).usable()?,
                DdcWay::Vcp => read_vcp(&self.monitor, VCP_LUMINANCE).usable()?,
            };
            self.min.set(min);
            self.max.set(max);
            level(min, cur, max)
        })
    }

    fn set(&self, v: f32) -> bool {
        let pause = || std::thread::sleep(DDC_PAUSE);
        let set_high = || {
            let target = target_level(self.min.get(), self.max.get(), v);
            unsafe { SetMonitorBrightness(self.monitor.hPhysicalMonitor, target) != 0 }.then_some(())
        };
        let set_vcp_with_range = |min: u32, max: u32| {
            let target = target_level(min, max, v);
            unsafe { SetVCPFeature(self.monitor.hPhysicalMonitor, VCP_LUMINANCE, target) != 0 }.then_some(())
        };
        self.said.set(None);
        match self.way.get() {
            DdcWay::HighLevel => {
                if retry_ddc(set_high, pause).is_some() {
                    return true;
                }
                // Read and validate the VCP range before sending a fallback write,
                // so a different range never applies the wrong brightness level.
                let Some((min, _, max)) = retry_ddc(|| read_vcp(&self.monitor, VCP_LUMINANCE).usable(), pause) else {
                    return false;
                };
                if retry_ddc(|| set_vcp_with_range(min, max), pause).is_some() {
                    self.way.set(DdcWay::Vcp);
                    self.min.set(min);
                    self.max.set(max);
                    true
                } else {
                    false
                }
            }
            DdcWay::Vcp => retry_ddc(|| set_vcp_with_range(self.min.get(), self.max.get()), pause).is_some(),
        }
    }

    /// The contrast, asked for unless it is known.
    fn ask_contrast(&self) -> Contrast {
        if self.contrast.get() == Contrast::Unasked {
            self.contrast.set(self.read_contrast());
        }
        self.contrast.get()
    }

    fn read_contrast(&self) -> Contrast {
        let now = tick_ms();
        let mut failed = no_contrast();
        if !may_ask(&failed, &self.target, now) {
            return Contrast::Missing;
        }
        let ask = || Some(read_vcp(&self.monitor, VCP_CONTRAST)).filter(|r| r.answered());
        let reply = retry_ddc(ask, || std::thread::sleep(DDC_PAUSE)).unwrap_or(ProbeReply::NoReply);
        note_answer(&mut failed, &self.target, now, reply);
        match reply.usable().and_then(|(min, cur, max)| Some((max, level(min, cur, max)?))) {
            Some((max, v)) => {
                self.contrast_max.set(max);
                Contrast::At(v)
            }
            None => Contrast::Missing,
        }
    }

    fn set_contrast(&self, v: f32) -> bool {
        // Its range has to be known first.
        if !matches!(self.ask_contrast(), Contrast::At(_)) {
            return false;
        }
        let pause = || std::thread::sleep(DDC_PAUSE);
        let target = target_level(0, self.contrast_max.get(), v);
        let set = || unsafe { SetVCPFeature(self.monitor.hPhysicalMonitor, VCP_CONTRAST, target) != 0 }.then_some(());
        let done = retry_ddc(set, pause).is_some();
        if done {
            self.contrast.set(Contrast::At(v.clamp(0.0, 1.0)));
        }
        // A monitor may lose the next change while it takes this one in.
        pause();
        done
    }
}

impl Drop for Ddc {
    fn drop(&mut self) {
        unsafe {
            let _ = DestroyPhysicalMonitors(&[self.monitor]);
        }
    }
}

fn monitors() -> Vec<HMONITOR> {
    unsafe extern "system" fn each(h: HMONITOR, _: HDC, _: *mut RECT, out: LPARAM) -> BOOL {
        let list = unsafe { &mut *(out.0 as *mut Vec<HMONITOR>) };
        list.push(h);
        BOOL(1)
    }
    let mut mons: Vec<HMONITOR> = Vec::new();
    unsafe {
        let _ = EnumDisplayMonitors(None, None, Some(each), LPARAM(&mut mons as *mut _ as isize));
    }
    mons
}

/// A connected monitor's identity: handle plus PnP device ID (read from GDI,
/// without touching DDC/CI) so a swapped monitor is still probed afresh even
/// if Windows reuses the handle.
#[derive(Clone, Debug, PartialEq, Eq)]
struct MonitorKey {
    handle: isize,
    device: String,
}

fn monitor_device_id(h: HMONITOR) -> String {
    unsafe {
        let mut mi = MONITORINFOEXW::default();
        mi.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
        if !GetMonitorInfoW(h, &mut mi as *mut _ as *mut _).as_bool() {
            return String::new();
        }
        let mut dev = DISPLAY_DEVICEW { cb: size_of::<DISPLAY_DEVICEW>() as u32, ..Default::default() };
        if !EnumDisplayDevicesW(PCWSTR(mi.szDevice.as_ptr()), 0, &mut dev, 0).as_bool() {
            return String::new();
        }
        let len = dev.DeviceID.iter().position(|&c| c == 0).unwrap_or(dev.DeviceID.len());
        String::from_utf16_lossy(&dev.DeviceID[..len])
    }
}

fn connected_monitors() -> Vec<(HMONITOR, MonitorKey)> {
    monitors().into_iter().map(|h| (h, MonitorKey { handle: h.0 as isize, device: monitor_device_id(h) })).collect()
}

/// The least time between two looks for a screen that stopped answering.
const LOOK_AGAIN_SECS: u64 = 30;

/// Only re-probe when a previously working screen stopped answering (e.g.
/// stale handle after sleep), not when no screen supported brightness at all.
fn should_look_again(chosen: Option<Screen>, looked: Option<std::time::Instant>, now: std::time::Instant) -> bool {
    chosen.is_some() && looked.is_none_or(|t| now.saturating_duration_since(t) >= std::time::Duration::from_secs(LOOK_AGAIN_SECS))
}

/// A monitor that gave no answer is asked again after this long, once: it may
/// only have been waking up (#413).
const SECOND_CHANCE_MS: u64 = 60_000;

/// A monitor that couldn't be used, since when (ms), and whether that is final
/// while it stays connected.
struct Failed<K> {
    key: K,
    at: u64,
    done: bool,
}

/// The monitors that have brightness but gave no contrast. Like those without
/// brightness they are left alone while they stay connected, after a second
/// chance for one that gave no answer at all.
static NO_CONTRAST: Mutex<Vec<Failed<DdcTarget>>> = Mutex::new(Vec::new());

fn no_contrast() -> std::sync::MutexGuard<'static, Vec<Failed<DdcTarget>>> {
    NO_CONTRAST.lock().unwrap_or_else(|e| e.into_inner())
}

fn may_ask<K: PartialEq>(failed: &[Failed<K>], key: &K, now_ms: u64) -> bool {
    failed.iter().find(|f| f.key == *key).is_none_or(|f| !f.done && now_ms.saturating_sub(f.at) >= SECOND_CHANCE_MS)
}

fn note_answer<K: Clone + PartialEq>(failed: &mut Vec<Failed<K>>, key: &K, now_ms: u64, reply: ProbeReply) {
    let before = failed.len();
    failed.retain(|f| f.key != *key);
    let again = failed.len() < before;
    if reply.usable().is_none() {
        failed.push(Failed { key: key.clone(), at: now_ms, done: reply.answered() || again });
    }
}

fn tick_ms() -> u64 {
    unsafe { windows::Win32::System::SystemInformation::GetTickCount64() }
}

/// Remembers which monitors answered DDC/CI and which failed, across
/// `Display` instances (Quick Controls drops its service on close). A monitor
/// that never supported DDC/CI is skipped while it stays connected, after a
/// second chance: active adapters such as DP-to-VGA blank the screen on every
/// failed `GetMonitorBrightness` query (#85).
struct DdcMemory<K> {
    worked: Vec<K>,
    failed: Vec<Failed<K>>,
}

impl<K> DdcMemory<K> {
    const fn new() -> DdcMemory<K> {
        DdcMemory { worked: Vec::new(), failed: Vec::new() }
    }
}

impl<K: Clone + PartialEq> DdcMemory<K> {
    /// `query` tells what was found, and whether the monitor answered at all:
    /// one that did and can't be used won't change its mind.
    fn probe<T>(&mut self, current: &[K], now_ms: u64, mut query: impl FnMut(&K) -> (Vec<T>, bool)) -> Vec<T> {
        self.worked.retain(|k| current.contains(k));
        self.failed.retain(|f| current.contains(&f.key));
        let mut out = Vec::new();
        for key in current {
            let before = self.failed.iter().position(|f| f.key == *key);
            if before.is_some_and(|i| self.failed[i].done || now_ms.saturating_sub(self.failed[i].at) < SECOND_CHANCE_MS) {
                continue;
            }
            let (found, answered) = query(key);
            if let Some(i) = before {
                self.failed.remove(i);
            }
            if found.is_empty() {
                if !self.worked.contains(key) {
                    self.failed.push(Failed { key: key.clone(), at: now_ms, done: answered || before.is_some() });
                }
            } else {
                if !self.worked.contains(key) {
                    self.worked.push(key.clone());
                }
                out.extend(found);
            }
        }
        out
    }
}

#[derive(Default)]
struct DdcFailures {
    counts: BTreeMap<String, u8>,
    seen: HashSet<String>,
}

fn parse_ddc_failures(text: &str, version: &str) -> Option<BTreeMap<String, u8>> {
    let mut counts = BTreeMap::new();
    let mut lines = text.lines().peekable();
    // The first line is the app version; after an update every skipped monitor gets one more try.
    let retry = lines.next_if(|line| !line.contains('\t')) != Some(version);
    for line in lines {
        let (count, device) = line.split_once('\t')?;
        let count = match count {
            "1" => 1,
            "2" => 2,
            _ => return None,
        };
        let count = if retry { 1 } else { count };
        if device.is_empty() || device.contains(char::is_control) || counts.insert(device.to_owned(), count).is_some() {
            return None;
        }
    }
    Some(counts)
}

fn should_skip_ddc(failures: &DdcFailures, device: &str) -> bool {
    // A second failure only changes what happens on the next start.
    failures.counts.get(device) == Some(&2) && !failures.seen.contains(device)
}

fn remember_ddc_result(failures: &mut DdcFailures, device: &str, answered: bool) -> bool {
    if device.is_empty() {
        return false;
    }
    let first = failures.seen.insert(device.to_owned());
    if answered {
        return failures.counts.remove(device).is_some();
    }
    if first {
        let count = failures.counts.entry(device.to_owned()).or_default();
        *count = (*count + 1).min(2);
    }
    first
}

fn ddc_skip_path() -> std::path::PathBuf {
    crate::config::data_dir().join("ddc-skip.txt")
}

fn read_ddc_failures() -> DdcFailures {
    let counts = std::fs::read_to_string(ddc_skip_path()).ok().and_then(|text| parse_ddc_failures(&text, env!("CARGO_PKG_VERSION")));
    DdcFailures { counts: counts.unwrap_or_default(), seen: HashSet::new() }
}

fn write_ddc_failures(failures: &DdcFailures) -> std::io::Result<()> {
    use std::fmt::Write;

    let path = ddc_skip_path();
    let tmp = path.with_extension("tmp");
    let mut text = String::new();
    let _ = writeln!(text, "{}", env!("CARGO_PKG_VERSION"));
    for (device, count) in &failures.counts {
        let _ = writeln!(text, "{count}\t{device}");
    }
    std::fs::write(&tmp, text)?;
    std::fs::rename(&tmp, &path)
}

static DDC_MEMORY: Mutex<Option<(DdcMemory<MonitorKey>, DdcFailures)>> = Mutex::new(None);

fn probe_ddc_monitor(h: HMONITOR, key: &MonitorKey) -> (Vec<Ddc>, Option<bool>) {
    let mut n = 0u32;
    if unsafe { GetNumberOfPhysicalMonitorsFromHMONITOR(h, &mut n) }.is_err() || n == 0 {
        return (Vec::new(), None);
    }
    let mut list = vec![PHYSICAL_MONITOR::default(); n as usize];
    if unsafe { GetPhysicalMonitorsFromHMONITOR(h, &mut list) }.is_err() {
        return (Vec::new(), None);
    }
    let mut out = Vec::new();
    let mut answered = false;
    for (idx, monitor) in list.into_iter().enumerate() {
        if idx > 0 {
            std::thread::sleep(DDC_PAUSE);
        }
        let pause = || std::thread::sleep(DDC_PAUSE);
        // Issue only one high-level query per monitor during probing so active
        // adapters that blank on each failed call (#85) are not triggered twice.
        let high = read_high_level(&monitor);
        answered |= high.answered();
        let found = choose_ddc(
            || high.usable(),
            || {
                pause();
                retry_ddc(
                    || {
                        let reply = read_vcp(&monitor, VCP_LUMINANCE);
                        answered |= reply.usable().is_some();
                        reply.usable()
                    },
                    pause,
                )
            },
        );
        if let Some((way, (min, cur, max))) = found
            && let Some(v) = level(min, cur, max)
        {
            out.push(Ddc {
                target: DdcTarget { key: key.clone(), physical_index: idx },
                monitor,
                way: Cell::new(way),
                min: Cell::new(min),
                max: Cell::new(max),
                said: Cell::new(Some(v)),
                contrast: Cell::default(),
                contrast_max: Cell::new(0),
            });
        } else {
            unsafe {
                let _ = DestroyPhysicalMonitors(&[monitor]);
            }
        }
    }
    (out, Some(answered))
}

/// Every external monitor that answers a brightness question; the rest
/// (the built-in panel and monitors without DDC/CI) are let go at once and
/// remembered to avoid repeated queries, including across app starts.
fn ddc_screens(connected: &[(HMONITOR, MonitorKey)]) -> Vec<Ddc> {
    let keys: Vec<MonitorKey> = connected.iter().map(|(_, k)| k.clone()).collect();
    let mut state = DDC_MEMORY.lock().unwrap_or_else(|e| e.into_inner());
    let (mem, failures) = state.get_or_insert_with(|| (DdcMemory::new(), read_ddc_failures()));
    let mut changed = false;
    let now = tick_ms();
    let found = mem.probe(&keys, now, |key| {
        if should_skip_ddc(failures, &key.device) {
            return (Vec::new(), true);
        }
        let (found, answered) = connected.iter().find(|(_, k)| k == key).map(|(h, k)| probe_ddc_monitor(*h, k)).unwrap_or_default();
        if let Some(answered) = answered {
            changed |= remember_ddc_result(failures, &key.device, answered);
        }
        (found, answered.unwrap_or(false))
    });
    if changed {
        let _ = write_ddc_failures(failures);
    }
    found
}

#[cfg(test)]
mod screen_tests {
    use super::*;
    use windows::Win32::Foundation::HANDLE;

    #[test]
    fn brightness_goes_through_the_screens_built_in_first() {
        let all = screens(true, 2);
        assert_eq!(all, [Screen::BuiltIn, Screen::External(0), Screen::External(1)]);
        assert_eq!(next_screen(&all, Some(Screen::BuiltIn)), Some(Screen::External(0)));
        assert_eq!(next_screen(&all, Some(Screen::External(1))), Some(Screen::BuiltIn), "round again");
        // A monitor that went away: back to the first.
        assert_eq!(next_screen(&screens(true, 0), Some(Screen::External(1))), Some(Screen::BuiltIn));
        assert_eq!(next_screen(&[], None), None);
        assert_eq!(screens(false, 1), [Screen::External(0)]);
    }

    #[test]
    fn a_monitor_that_fails_ddc_is_skipped_until_disconnected() {
        let mut mem = DdcMemory::new();
        let (hdmi, vga) = (1, 2);
        let mut queried = Vec::new();
        let found = mem.probe(&[hdmi, vga], 0, |&m| {
            queried.push(m);
            (if m == hdmi { vec!["hdmi"] } else { vec![] }, true)
        });
        assert_eq!(found, ["hdmi"]);
        assert_eq!(queried, [hdmi, vga]);

        // Reopening Quick Controls does not query the failing monitor again.
        queried.clear();
        let found = mem.probe(&[hdmi, vga], 10 * SECOND_CHANCE_MS, |&m| {
            queried.push(m);
            (if m == hdmi { vec!["hdmi"] } else { vec![] }, true)
        });
        assert_eq!(found, ["hdmi"]);
        assert_eq!(queried, [hdmi]);

        // Once disconnected, a later monitor on that slot is probed again.
        queried.clear();
        let _ = mem.probe(&[hdmi], 0, |&m| {
            queried.push(m);
            (vec!["hdmi"], true)
        });
        queried.clear();
        let found = mem.probe(&[hdmi, vga], 0, |&m| {
            queried.push(m);
            (vec![m], true)
        });
        assert_eq!(found, [hdmi, vga]);
        assert_eq!(queried, [hdmi, vga]);
    }

    #[test]
    fn a_swapped_monitor_with_the_same_handle_is_probed_again() {
        let mut mem = DdcMemory::new();
        let old = MonitorKey { handle: 2, device: "MONITOR\\OLD".into() };
        let new = MonitorKey { handle: 2, device: "MONITOR\\NEW".into() };
        assert!(mem.probe(std::slice::from_ref(&old), 0, |_| (Vec::<&str>::new(), true)).is_empty());
        let mut probed = false;
        let found = mem.probe(std::slice::from_ref(&new), 0, |_| {
            probed = true;
            (vec!["ddc"], true)
        });
        assert!(probed);
        assert_eq!(found, ["ddc"]);
    }

    #[test]
    fn a_previously_working_monitor_is_not_permanently_skipped_after_a_miss() {
        let mut mem = DdcMemory::new();
        assert_eq!(mem.probe(&[1], 0, |_| (vec!["ok"], true)), ["ok"]);
        // A transient miss (for instance waking from sleep) still retries next time.
        assert!(mem.probe(&[1], 0, |_| (Vec::<&str>::new(), false)).is_empty());
        let mut retried = false;
        let found = mem.probe(&[1], 0, |_| {
            retried = true;
            (vec!["back"], true)
        });
        assert!(retried);
        assert_eq!(found, ["back"]);
    }

    #[test]
    fn a_monitor_that_gave_no_answer_gets_one_more_chance_a_minute_later() {
        // How often it is asked, looked for at these times (s).
        let asked = |times: &[u64], answers: &[(bool, bool)]| {
            let (mut mem, mut n) = (DdcMemory::new(), 0);
            let found: Vec<bool> = times
                .iter()
                .map(|s| {
                    !mem.probe(&[1], s * 1000, |_| {
                        let (works, answered) = answers[n];
                        n += 1;
                        (if works { vec!["it"] } else { vec![] }, answered)
                    })
                    .is_empty()
                })
                .collect();
            (n, found)
        };
        let (no, yes, useless) = ((false, false), (true, true), (false, true));
        // Waking up the first time: there the second.
        assert_eq!(asked(&[0, 30, 61, 62], &[no, yes, yes]), (3, vec![false, false, true, true]));
        // Silent twice: left alone, for the sake of adapters that blank (#85).
        assert_eq!(asked(&[0, 61, 200, 9000], &[no, no]), (2, vec![false; 4]));
        // It answered, but has no brightness: once is enough.
        assert_eq!(asked(&[0, 61, 9000], &[useless]), (1, vec![false; 3]));
    }

    #[test]
    fn ddc_failure_file_requires_valid_unique_entries() {
        let counts = parse_ddc_failures("1.0\r\n1\tMONITOR\\ONE\r\n2\tMONITOR\\TWO\n", "1.0").unwrap();
        assert_eq!(counts, BTreeMap::from([("MONITOR\\ONE".into(), 1), ("MONITOR\\TWO".into(), 2)]));
        assert_eq!(parse_ddc_failures("", "1.0"), Some(BTreeMap::new()));
        for bad in ["1.0\ngarbled", "1.0\n2\t", "1.0\n3\tMONITOR\\ONE", "1.0\n1\tMONITOR\\ONE\tbad", "1.0\n2\tA\n1\tA"] {
            assert_eq!(parse_ddc_failures(bad, "1.0"), None);
        }
    }

    #[test]
    fn ddc_update_gives_skipped_monitors_one_more_try() {
        let text = "1.0\n2\tMONITOR\\ONE\n1\tMONITOR\\TWO\n";
        let same = parse_ddc_failures(text, "1.0").unwrap();
        assert_eq!(same, BTreeMap::from([("MONITOR\\ONE".into(), 2), ("MONITOR\\TWO".into(), 1)]));
        let device = "MONITOR\\ONE";
        assert!(should_skip_ddc(&DdcFailures { counts: same, seen: HashSet::new() }, device));

        let newer = parse_ddc_failures(text, "1.1").unwrap();
        assert_eq!(newer, BTreeMap::from([("MONITOR\\ONE".into(), 1), ("MONITOR\\TWO".into(), 1)]));
        let mut run = DdcFailures { counts: newer, seen: HashSet::new() };
        assert!(!should_skip_ddc(&run, device));
        // One more failure after the update skips it again from the next start.
        assert!(remember_ddc_result(&mut run, device, false));
        assert!(should_skip_ddc(&DdcFailures { counts: run.counts, seen: HashSet::new() }, device));

        // A file from before versions were saved counts as an older version.
        assert_eq!(parse_ddc_failures("2\tMONITOR\\ONE\n", "1.0"), Some(BTreeMap::from([(device.into(), 1)])));
    }

    #[test]
    fn ddc_skips_only_after_two_separate_failed_runs() {
        let device = "MONITOR\\TEST";
        let mut run = DdcFailures::default();
        assert!(!should_skip_ddc(&run, device));
        assert!(remember_ddc_result(&mut run, device, false));
        assert!(!remember_ddc_result(&mut run, device, false));
        assert_eq!(run.counts.get(device), Some(&1));

        let mut run = DdcFailures { counts: run.counts, seen: HashSet::new() };
        assert!(!should_skip_ddc(&run, device));
        assert!(remember_ddc_result(&mut run, device, false));
        assert!(!should_skip_ddc(&run, device));

        let run = DdcFailures { counts: run.counts, seen: HashSet::new() };
        assert!(should_skip_ddc(&run, device));
        assert!(!should_skip_ddc(&run, "MONITOR\\OTHER"));
        assert!(!should_skip_ddc(&run, ""));
    }

    #[test]
    fn ddc_answers_clear_failures_and_empty_ids_are_ignored() {
        let device = "MONITOR\\TEST";
        let mut run = DdcFailures { counts: BTreeMap::from([(device.into(), 1)]), seen: HashSet::new() };
        assert!(remember_ddc_result(&mut run, device, false));
        assert!(remember_ddc_result(&mut run, device, true));
        assert!(!remember_ddc_result(&mut run, device, false));
        assert!(!remember_ddc_result(&mut run, "", false));
        assert!(run.counts.is_empty());
    }

    #[test]
    fn a_monitor_is_not_asked_again_right_after_it_was_found() {
        // This handle is no monitor: asked, it fails as a busy one does (#273).
        let found = |v, id: &str| Ddc {
            target: DdcTarget { key: MonitorKey { handle: 1, device: id.into() }, physical_index: 0 },
            monitor: PHYSICAL_MONITOR { hPhysicalMonitor: HANDLE(0xFFFF as *mut _), ..Default::default() },
            way: Cell::new(DdcWay::HighLevel),
            min: Cell::new(0),
            max: Cell::new(100),
            said: Cell::new(Some(v)),
            contrast: Cell::default(),
            contrast_max: Cell::new(0),
        };
        let d = Display {
            wmi: None,
            built_in: false,
            ddc: vec![found(0.3, "A"), found(0.7, "B")],
            chosen: Some(Screen::External(1)),
            chosen_key: Some(DdcTarget { key: MonitorKey { handle: 1, device: "B".into() }, physical_index: 0 }),
            monitors: Vec::new(),
            looked: None,
            contrast_shown: false,
        };
        assert_eq!(d.brightness(), Some(0.7));
        // From then on it is asked.
        assert_eq!(d.brightness(), None);
    }

    /// External monitors `A`, `B`... with these contrasts, the first chosen.
    /// Their handles are no monitors: any question or change fails.
    fn with_contrasts(all: &[Contrast]) -> Display {
        let target = |i: usize| DdcTarget { key: MonitorKey { handle: 0xC0 + i as isize, device: format!("TEST\\{i}") }, physical_index: 0 };
        let ddc = all.iter().enumerate().map(|(i, c)| Ddc {
            target: target(i),
            monitor: PHYSICAL_MONITOR { hPhysicalMonitor: HANDLE(0xFFFF as *mut _), ..Default::default() },
            way: Cell::new(DdcWay::HighLevel),
            min: Cell::new(0),
            max: Cell::new(100),
            said: Cell::new(Some(0.5)),
            contrast: Cell::new(*c),
            contrast_max: Cell::new(100),
        });
        Display {
            wmi: None,
            built_in: true,
            ddc: ddc.collect(),
            chosen: Some(Screen::External(0)),
            chosen_key: Some(target(0)),
            monitors: Vec::new(),
            looked: None,
            contrast_shown: true,
        }
    }

    #[test]
    fn each_screen_has_a_contrast_of_its_own_and_the_built_in_one_has_none() {
        let mut d = with_contrasts(&[Contrast::At(0.2), Contrast::Missing, Contrast::At(0.9)]);
        let mut seen = Vec::new();
        for s in d.screens() {
            d.chosen = Some(s);
            seen.push(d.contrast());
        }
        assert_eq!(seen, [Contrast::Missing, Contrast::At(0.2), Contrast::Missing, Contrast::At(0.9)]);
        // Without one, nothing is sent, and the brightness is as before.
        d.chosen = Some(Screen::External(1));
        assert!(!d.set_contrast(0.5));
        assert_eq!((d.contrast(), d.brightness()), (Contrast::Missing, Some(0.5)));
    }

    #[test]
    fn a_contrast_that_could_not_be_set_stays_what_it_was() {
        let d = with_contrasts(&[Contrast::At(0.4), Contrast::At(0.9)]);
        assert!(!d.set_contrast(0.8));
        assert_eq!(d.contrast(), Contrast::At(0.4));
        assert_eq!(d.ddc[1].contrast.get(), Contrast::At(0.9), "the other screen isn't touched");
    }

    #[test]
    fn nobody_is_asked_for_a_contrast_that_is_not_looked_at() {
        let mut d = with_contrasts(&[Contrast::Unasked]);
        d.contrast_shown = false;
        assert_eq!(d.contrast(), Contrast::Unasked);
        d.show_contrast(true);
        assert_eq!(d.contrast(), Contrast::Missing, "asked, this one gives no answer");
        // Looked at again, it isn't asked at once.
        d.show_contrast(true);
        assert_eq!(d.contrast(), Contrast::Missing);
        assert!(!may_ask(&no_contrast(), &d.ddc[0].target, tick_ms()));
    }

    #[test]
    fn a_monitor_without_contrast_is_asked_twice_at_most() {
        let (none, useless, fine) = (ProbeReply::NoReply, ProbeReply::Unusable, ProbeReply::Usable(0, 50, 100));
        let mut failed = Vec::new();
        assert!(may_ask(&failed, &1, 0));
        note_answer(&mut failed, &1, 0, none);
        assert!(!may_ask(&failed, &1, SECOND_CHANCE_MS - 1) && may_ask(&failed, &1, SECOND_CHANCE_MS));
        assert!(may_ask(&failed, &2, 0), "another monitor is its own matter");
        note_answer(&mut failed, &1, SECOND_CHANCE_MS, none);
        assert!(!may_ask(&failed, &1, u64::MAX));
        // It answered without one: once is enough.
        note_answer(&mut failed, &2, 0, useless);
        assert!(!may_ask(&failed, &2, u64::MAX));
        // Awake at the second try: forgotten.
        note_answer(&mut failed, &3, 0, none);
        note_answer(&mut failed, &3, SECOND_CHANCE_MS, fine);
        assert!(may_ask(&failed, &3, SECOND_CHANCE_MS));
    }

    #[test]
    fn the_same_percentage_means_the_same_part_of_each_range() {
        for (max, want) in [(100, 75), (255, 191), (50, 38)] {
            let raw = target_level(0, max, 0.75);
            assert_eq!(raw, want);
            assert!((level(0, raw, max).unwrap() - 0.75).abs() < 0.011, "{max}");
        }
        assert_eq!((target_level(0, 80, -1.0), target_level(0, 80, 2.0)), (0, 80), "never past what it allows");
    }

    #[test]
    fn an_unusable_reply_still_counts_as_an_answer() {
        assert!(!ProbeReply::NoReply.answered());
        assert!(ProbeReply::Unusable.answered());
        assert_eq!(ProbeReply::Unusable.usable(), None);
        assert!(ProbeReply::Usable(0, 50, 100).answered());
        assert_eq!(ProbeReply::Usable(0, 50, 100).usable(), Some((0, 50, 100)));
    }

    #[test]
    fn recovery_refuses_to_replay_a_write_onto_another_monitor() {
        let a = DdcTarget { key: MonitorKey { handle: 1, device: "MONITOR\\A".into() }, physical_index: 0 };
        let a_sibling = DdcTarget { key: MonitorKey { handle: 1, device: "MONITOR\\A".into() }, physical_index: 1 };
        let b = DdcTarget { key: MonitorKey { handle: 2, device: "MONITOR\\B".into() }, physical_index: 0 };
        assert!(same_target((Some(false), Some(a.clone())), (Some(false), Some(a.clone()))));
        assert!(!same_target((Some(false), Some(a.clone())), (Some(false), Some(a_sibling))));
        assert!(!same_target((Some(false), Some(a)), (Some(false), Some(b))));
        assert!(same_target((Some(true), None), (Some(true), None)));
        assert!(!same_target((Some(true), None), (Some(false), None)));
        assert!(!same_target((None, None), (None, None)));
    }

    #[test]
    fn target_level_scales_against_the_active_range() {
        assert_eq!(target_level(0, 100, 0.5), 50);
        assert_eq!(target_level(0, 200, 0.5), 100);
        assert_eq!(target_level(20, 120, 0.25), 45);
    }

    #[test]
    fn a_ddc_query_retries_once_after_a_pause() {
        let mut tries = 0;
        let mut pauses = 0;
        let got = retry_ddc(
            || {
                tries += 1;
                (tries == 2).then_some(42)
            },
            || pauses += 1,
        );
        assert_eq!((got, tries, pauses), (Some(42), 2, 1));
    }

    #[test]
    fn vcp_luminance_is_used_when_high_level_brightness_fails() {
        let got = choose_ddc(|| Some((0, 50, 100)), || panic!("vcp should not run"));
        assert_eq!(got, Some((DdcWay::HighLevel, (0, 50, 100))));
        let got = choose_ddc(|| None, || Some((0, 75, 100)));
        assert_eq!(got, Some((DdcWay::Vcp, (0, 75, 100))));
        let got = choose_ddc(|| None::<(u32, u32, u32)>, || None);
        assert_eq!(got, None);
    }

    #[test]
    fn look_again_waits_for_a_chosen_screen_and_its_cooldown() {
        let now = std::time::Instant::now();
        let old = now - std::time::Duration::from_secs(LOOK_AGAIN_SECS);
        let recent = now - std::time::Duration::from_secs(LOOK_AGAIN_SECS - 1);
        assert!(!should_look_again(None, None, now));
        assert!(!should_look_again(None, Some(old), now));
        assert!(should_look_again(Some(Screen::External(0)), None, now));
        assert!(!should_look_again(Some(Screen::External(0)), Some(recent), now));
        assert!(should_look_again(Some(Screen::External(0)), Some(old), now));
    }

    #[test]
    #[ignore = "reads this PC's screens"]
    fn live_the_screens_say_their_brightness() {
        unsafe {
            let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED);
        }
        let mut d = Display::new();
        println!("{:?}, chosen {:?}: {:?}", d.screens(), d.chosen(), d.brightness());
        let first = d.brightness().expect("a screen that says its brightness");
        assert!((0.0..=1.0).contains(&first));
        assert_eq!(d.look_again(), Some(first));
    }
}
