use std::collections::{HashMap, HashSet};

use windows::core::Interface;
use windows::Win32::Foundation::S_OK;
use windows::Win32::Media::Audio::Endpoints::IAudioMeterInformation;
use windows::Win32::Media::Audio::{
    eConsole, eMultimedia, eRender, AudioSessionState, AudioSessionStateActive,
    AudioSessionStateExpired, IAudioSessionControl, IAudioSessionControl2, IAudioSessionManager2,
    IMMDeviceEnumerator, ISimpleAudioVolume, MMDeviceEnumerator,
};
use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_ALL};

use super::win32_inspect::{take_cotaskmem_string, ProcessPathCache};

pub(super) struct WasapiGroup {
    /// Unique group key (normalized lowercase full exe path, or fallback stem).
    pub(super) group_key: String,
    /// Full executable path with original casing (for clean app-name extraction).
    pub(super) exe_path: String,
    /// Pre-lowercased executable path (avoids repeated lowercasing during matching).
    pub(super) path_lower: String,
    /// Lowercase executable file stem (e.g. "chrome", "spotify").
    pub(super) stem: String,
    pub(super) display_name: String,
    pub(super) pids: Vec<u32>,
    pub(super) session_ids_lower: Vec<String>,
    pub(super) volume: f32,
    pub(super) muted: bool,
    pub(super) is_active: bool,
    pub(super) peak: f32,
}

pub(super) struct WasapiClient {
    device_enumerator: Option<IMMDeviceEnumerator>,
}

impl WasapiClient {
    pub(super) fn new() -> Self {
        Self {
            device_enumerator: None,
        }
    }

    fn session_manager(&mut self) -> Option<IAudioSessionManager2> {
        unsafe {
            if self.device_enumerator.is_none() {
                self.device_enumerator =
                    CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).ok();
            }
            let enumerator = self.device_enumerator.as_ref()?;
            let device = match enumerator
                .GetDefaultAudioEndpoint(eRender, eMultimedia)
                .or_else(|_| enumerator.GetDefaultAudioEndpoint(eRender, eConsole))
            {
                Ok(dev) => dev,
                Err(_) => {
                    self.device_enumerator = None;
                    return None;
                }
            };
            match device.Activate::<IAudioSessionManager2>(CLSCTX_ALL, None) {
                Ok(mgr) => Some(mgr),
                Err(_) => {
                    self.device_enumerator = None;
                    None
                }
            }
        }
    }
}

struct WasapiSessionEntry {
    ctrl: IAudioSessionControl,
    state: AudioSessionState,
    pid: u32,
    session_id: String,
    group_key: String,
    exe_path: String,
    stem: String,
}

fn for_each_wasapi_session<F>(
    wasapi: &mut WasapiClient,
    procs: &mut ProcessPathCache,
    mut f: F,
) where
    F: FnMut(WasapiSessionEntry),
{
    let Some(mgr) = wasapi.session_manager() else {
        return;
    };
    let Ok(enumerator) = (unsafe { mgr.GetSessionEnumerator() }) else {
        return;
    };
    let count = unsafe { enumerator.GetCount().unwrap_or(0) };

    for i in 0..count {
        let (ctrl, state, pid, session_id) = unsafe {
            let Ok(ctrl) = enumerator.GetSession(i) else {
                continue;
            };
            let Ok(state) = ctrl.GetState() else {
                continue;
            };
            if state == AudioSessionStateExpired {
                continue;
            }
            let Ok(ctrl2) = ctrl.cast::<IAudioSessionControl2>() else {
                continue;
            };
            if ctrl2.IsSystemSoundsSession() == S_OK {
                continue;
            }
            let pid = ctrl2.GetProcessId().unwrap_or(0);
            let session_id = ctrl2
                .GetSessionIdentifier()
                .map(take_cotaskmem_string)
                .unwrap_or_default();
            (ctrl, state, pid, session_id)
        };

        let Some((group_key, exe_path, stem)) = procs.resolve_session_identity(pid, &session_id)
        else {
            continue;
        };

        f(WasapiSessionEntry {
            ctrl,
            state,
            pid,
            session_id,
            group_key,
            exe_path,
            stem,
        });
    }
}

pub(super) fn enumerate_wasapi_groups(
    wasapi: &mut WasapiClient,
    procs: &mut ProcessPathCache,
) -> Vec<WasapiGroup> {
    let mut map: HashMap<String, WasapiGroup> = HashMap::new();
    let mut seen_pids: HashSet<u32> = HashSet::new();

    for_each_wasapi_session(wasapi, procs, |s| unsafe {
        if s.pid != 0 {
            seen_pids.insert(s.pid);
        }

        let raw_display = s
            .ctrl
            .GetDisplayName()
            .map(take_cotaskmem_string)
            .unwrap_or_default();
        let clean_display = if raw_display.is_empty()
            || raw_display.starts_with('@')
            || raw_display.contains("%SystemRoot%")
        {
            String::new()
        } else {
            raw_display
        };

        let (vol, muted) = s
            .ctrl
            .cast::<ISimpleAudioVolume>()
            .map(|sv| {
                let raw_v = sv.GetMasterVolume().unwrap_or(1.0);
                let v = if raw_v.is_finite() {
                    raw_v.clamp(0.0, 1.0)
                } else {
                    1.0
                };
                let m = sv.GetMute().map(|b| b.as_bool()).unwrap_or(false);
                (v, m)
            })
            .unwrap_or((1.0, false));

        let raw_peak = s
            .ctrl
            .cast::<IAudioMeterInformation>()
            .and_then(|m| m.GetPeakValue())
            .unwrap_or(0.0);
        let peak = if raw_peak.is_finite() {
            raw_peak.clamp(0.0, 1.0)
        } else {
            0.0
        };

        let is_active = s.state == AudioSessionStateActive;

        let entry = map
            .entry(s.group_key.clone())
            .or_insert_with(|| WasapiGroup {
                path_lower: s.exe_path.to_lowercase(),
                group_key: s.group_key,
                exe_path: s.exe_path,
                stem: s.stem,
                display_name: clean_display.clone(),
                pids: Vec::new(),
                session_ids_lower: Vec::new(),
                volume: vol,
                muted,
                is_active,
                peak,
            });

        if s.pid != 0 && !entry.pids.contains(&s.pid) {
            entry.pids.push(s.pid);
        }
        if !s.session_id.is_empty() {
            entry.session_ids_lower.push(s.session_id.to_lowercase());
        }
        if entry.display_name.is_empty() && !clean_display.is_empty() {
            entry.display_name = clean_display;
        }

        // Prefer volume/mute values from the loudest or active session in this app group
        if peak > entry.peak || (is_active && !entry.is_active) {
            entry.volume = vol;
            entry.muted = muted;
        }
        if is_active {
            entry.is_active = true;
        }
        if peak > entry.peak {
            entry.peak = peak;
        }
    });

    procs.retain_pids(&seen_pids);

    map.into_values().collect()
}

pub(super) fn update_wasapi_volume(
    wasapi: &mut WasapiClient,
    procs: &mut ProcessPathCache,
    target_key: &str,
    volume: Option<f32>,
    mute: Option<bool>,
) -> bool {
    let mut updated = false;
    for_each_wasapi_session(wasapi, procs, |s| unsafe {
        if s.group_key == target_key {
            if let Ok(sv) = s.ctrl.cast::<ISimpleAudioVolume>() {
                if let Some(vol) = volume {
                    if sv.SetMasterVolume(vol, std::ptr::null()).is_ok() {
                        updated = true;
                    }
                }
                if let Some(m) = mute {
                    if sv.SetMute(m, std::ptr::null()).is_ok() {
                        updated = true;
                    }
                }
            }
        }
    });
    updated
}

pub(super) fn is_known_media_player_stem(stem: &str) -> bool {
    matches!(
        stem,
        "vlc"
            | "mpv"
            | "mpc-hc"
            | "mpc-hc64"
            | "mpc-be"
            | "mpc-be64"
            | "potplayermini"
            | "potplayermini64"
            | "foobar2000"
            | "musicbee"
            | "aimp"
            | "winamp"
            | "wmplayer"
    )
}
