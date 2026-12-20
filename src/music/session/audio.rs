//! Spotify can publish play/pause to GSMTC ten seconds late. Listen to
//! stream transitions, independent of volume and silent passages.
use super::{Shared, Signal, Weak, wake};
use windows::Win32::Media::Audio::*;
use windows::Win32::System::Com::{CLSCTX_ALL, CoCreateInstance};
use windows::core::{BOOL, GUID, Interface, PCWSTR, Ref, Result, implement};

#[implement(IAudioSessionEvents, IAudioSessionNotification)]
struct Callback(Weak<Shared>);

impl IAudioSessionNotification_Impl for Callback_Impl {
    fn OnSessionCreated(&self, _: Ref<IAudioSessionControl>) -> Result<()> {
        wake(&self.0, Signal::Streams);
        Ok(())
    }
}

impl IAudioSessionEvents_Impl for Callback_Impl {
    fn OnStateChanged(&self, _: AudioSessionState) -> Result<()> {
        wake(&self.0, Signal::Audio);
        Ok(())
    }
    fn OnSessionDisconnected(&self, _: AudioSessionDisconnectReason) -> Result<()> {
        wake(&self.0, Signal::Streams);
        Ok(())
    }
    fn OnDisplayNameChanged(&self, _: &PCWSTR, _: *const GUID) -> Result<()> { Ok(()) }
    fn OnIconPathChanged(&self, _: &PCWSTR, _: *const GUID) -> Result<()> { Ok(()) }
    fn OnSimpleVolumeChanged(&self, _: f32, _: BOOL, _: *const GUID) -> Result<()> { Ok(()) }
    fn OnChannelVolumeChanged(&self, _: u32, _: *const f32, _: u32, _: *const GUID) -> Result<()> { Ok(()) }
    fn OnGroupingParamChanged(&self, _: *const GUID, _: *const GUID) -> Result<()> { Ok(()) }
}

pub(super) struct Watch {
    manager: IAudioSessionManager2,
    created: IAudioSessionNotification,
    events: IAudioSessionEvents,
    streams: Vec<IAudioSessionControl2>,
}

impl Watch {
    pub(super) fn new(weak: Weak<Shared>) -> Result<Self> {
        unsafe {
            let en: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
            let manager: IAudioSessionManager2 = en.GetDefaultAudioEndpoint(eRender, eConsole)?.Activate(CLSCTX_ALL, None)?;
            let created: IAudioSessionNotification = Callback(weak).into();
            let events = created.cast()?;
            manager.RegisterSessionNotification(&created)?;
            let mut watch = Self { manager, created, events, streams: Vec::new() };
            watch.rescan()?;
            Ok(watch)
        }
    }

    pub(super) fn rescan(&mut self) -> Result<()> {
        unsafe {
            let list = self.manager.GetSessionEnumerator()?;
            let n = list.GetCount()?;
            self.clear();
            for i in 0..n {
                let Ok(s) = list.GetSession(i).and_then(|c| c.cast::<IAudioSessionControl2>()) else { continue };
                if s.GetProcessId().ok().and_then(crate::taskmgr::sys::exe_path)
                    .is_some_and(|p| p.to_ascii_lowercase().ends_with("\\spotify.exe"))
                    && s.RegisterAudioSessionNotification(&self.events).is_ok()
                {
                    self.streams.push(s);
                }
            }
            Ok(())
        }
    }

    pub(super) fn active(&self) -> Option<bool> {
        self.streams.iter().filter_map(|s| unsafe { s.GetState().ok() })
            .map(|state| state == AudioSessionStateActive).reduce(|a, b| a || b)
    }

    fn clear(&mut self) {
        for s in self.streams.drain(..) {
            unsafe { let _ = s.UnregisterAudioSessionNotification(&self.events); }
        }
    }
}

impl Drop for Watch {
    fn drop(&mut self) {
        self.clear();
        unsafe { let _ = self.manager.UnregisterSessionNotification(&self.created); }
    }
}
