//! Speaker volume, output device and microphone mute (Core Audio).

use windows::Win32::Devices::FunctionDiscovery::PKEY_Device_FriendlyName;
use windows::Win32::Media::Audio::Endpoints::IAudioEndpointVolume;
use windows::Win32::Media::Audio::{DEVICE_STATE_ACTIVE, EDataFlow, IMMDevice, IMMDeviceEnumerator, MMDeviceEnumerator, eCapture, eConsole, eRender};
use windows::Win32::System::Com::{CLSCTX_ALL, CoCreateInstance, CoTaskMemFree, STGM_READ};
use windows::core::{PCWSTR, Result};

use crate::i18n::tr;
use crate::support::{Support, guard};

/// An output device: endpoint id, friendly name, whether it is the default.
#[derive(Clone, Debug, PartialEq)]
pub struct Output {
    pub id: String,
    pub name: String,
    pub default: bool,
}

pub struct Audio {
    enumerator: IMMDeviceEnumerator,
}

impl Audio {
    pub fn new() -> Result<Audio> {
        let enumerator = unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)? };
        Ok(Audio { enumerator })
    }

    fn endpoint(&self, flow: EDataFlow) -> Result<IAudioEndpointVolume> {
        unsafe { self.enumerator.GetDefaultAudioEndpoint(flow, eConsole)?.Activate(CLSCTX_ALL, None) }
    }

    /// Speaker level (0..=1) and mute, or None without an output device.
    pub fn volume(&self) -> Option<(f32, bool)> {
        let e = self.endpoint(eRender).ok()?;
        unsafe { Some((e.GetMasterVolumeLevelScalar().ok()?, e.GetMute().ok()?.as_bool())) }
    }

    pub fn set_volume(&self, v: f32) -> Result<()> {
        let e = self.endpoint(eRender)?;
        unsafe {
            e.SetMasterVolumeLevelScalar(v.clamp(0.0, 1.0), std::ptr::null())?;
            if v > 0.0 && e.GetMute()?.as_bool() {
                e.SetMute(false, std::ptr::null())?;
            }
        }
        Ok(())
    }

    pub fn set_speaker_mute(&self, on: bool) -> Result<()> {
        unsafe { self.endpoint(eRender)?.SetMute(on, std::ptr::null()) }
    }

    pub fn mic_muted(&self) -> Option<bool> {
        let e = self.endpoint(eCapture).ok()?;
        unsafe { e.GetMute().ok().map(|b| b.as_bool()) }
    }

    pub fn set_mic_mute(&self, on: bool) -> Result<()> {
        unsafe { self.endpoint(eCapture)?.SetMute(on, std::ptr::null()) }
    }

    pub fn default_output_name(&self) -> Option<String> {
        let d = unsafe { self.enumerator.GetDefaultAudioEndpoint(eRender, eConsole) }.ok()?;
        friendly_name(&d)
    }

    pub fn list_outputs(&self) -> Vec<Output> {
        let default = unsafe { self.enumerator.GetDefaultAudioEndpoint(eRender, eConsole) }.ok().and_then(|d| device_id(&d));
        let Ok(all) = (unsafe { self.enumerator.EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE) }) else { return Vec::new() };
        let n = unsafe { all.GetCount() }.unwrap_or(0);
        (0..n)
            .filter_map(|i| {
                let d = unsafe { all.Item(i) }.ok()?;
                let id = device_id(&d)?;
                let name = friendly_name(&d).unwrap_or_else(|| tr("Speakers").into());
                Some(Output { default: default.as_deref() == Some(id.as_str()), id, name })
            })
            .collect()
    }
}

fn device_id(d: &IMMDevice) -> Option<String> {
    unsafe {
        let p = d.GetId().ok()?;
        let s = p.to_string().ok();
        CoTaskMemFree(Some(p.0 as _));
        s
    }
}

fn friendly_name(d: &IMMDevice) -> Option<String> {
    unsafe {
        let store = d.OpenPropertyStore(STGM_READ).ok()?;
        let v = store.GetValue(&PKEY_Device_FriendlyName).ok()?;
        Some(v.to_string()).filter(|s| !s.is_empty())
    }
}

/// Makes `id` the default output for every role. Windows has no public API
/// for this; the policy-config COM object Windows' own sound settings use
/// does it, and may be missing on some builds.
pub fn set_default_output(id: &str) -> Support<()> {
    let wide: Vec<u16> = id.encode_utf16().chain([0]).collect();
    guard(|| policy::set_default(PCWSTR(wide.as_ptr())))
}

#[allow(non_snake_case)]
mod policy {
    use windows::Win32::Media::Audio::{ERole, eCommunications, eConsole, eMultimedia};
    use windows::Win32::System::Com::{CLSCTX_ALL, CoCreateInstance};
    use windows::core::{GUID, HRESULT, IUnknown, PCWSTR, Result, interface};

    const CLSID_POLICY_CONFIG: GUID = GUID::from_u128(0x870af99c_171d_4f9e_af0d_e63df40c2bc9);

    /// `id` (a NUL-terminated endpoint id) becomes the default for every role.
    pub fn set_default(id: PCWSTR) -> Result<()> {
        unsafe {
            let pc: IPolicyConfig = CoCreateInstance(&CLSID_POLICY_CONFIG, None, CLSCTX_ALL)?;
            for role in [eConsole, eMultimedia, eCommunications] {
                pc.SetDefaultEndpoint(id, role).ok()?;
            }
        }
        Ok(())
    }

    /// Undocumented; only `SetDefaultEndpoint` is called. The earlier slots
    /// keep the vtable layout and are never used.
    #[interface("f8679f50-850a-41cf-9c72-430f290290c8")]
    unsafe trait IPolicyConfig: IUnknown {
        fn GetMixFormat(&self) -> HRESULT;
        fn GetDeviceFormat(&self) -> HRESULT;
        fn ResetDeviceFormat(&self) -> HRESULT;
        fn SetDeviceFormat(&self) -> HRESULT;
        fn GetProcessingPeriod(&self) -> HRESULT;
        fn SetProcessingPeriod(&self) -> HRESULT;
        fn GetShareMode(&self) -> HRESULT;
        fn SetShareMode(&self) -> HRESULT;
        fn GetPropertyValue(&self) -> HRESULT;
        fn SetPropertyValue(&self) -> HRESULT;
        fn SetDefaultEndpoint(&self, id: PCWSTR, role: ERole) -> HRESULT;
    }
}
