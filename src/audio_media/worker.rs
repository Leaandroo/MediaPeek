use std::collections::HashMap;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_MULTITHREADED};
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;

use crate::vlc_http::VlcHttpClient;
use crate::youtube_uia::YouTubeUiaController;

use super::app_name::AppNameCache;
use super::commands::{apply_volume_command, handle_command};
use super::gsmtc::{GsmtcClient, ThumbCache};
use super::model::{
    snapshot_visually_equal, AppSnapshot, MediaCommand, MediaControllerHandle, WM_APP_STATE_UPDATED,
};
use super::snapshot::refresh_snapshot;
use super::wasapi::WasapiClient;
use super::win32_inspect::ProcessPathCache;

pub(super) struct OptimisticWrites {
    /// Optimistic volume timestamp so a quick poll doesn't fight slider dragging.
    last_volume_write: Option<(String, f32, Instant)>,
    /// Optimistic seek timestamp so a quick poll doesn't snap back immediately after seeking.
    last_seek_write: Option<(String, f64, Instant)>,
}

impl OptimisticWrites {
    fn new() -> Self {
        Self {
            last_volume_write: None,
            last_seek_write: None,
        }
    }

    pub(super) fn record_volume(&mut self, wasapi_key: String, vol: f32) {
        self.last_volume_write = Some((wasapi_key, vol, Instant::now()));
    }

    pub(super) fn record_seek(&mut self, item_key: String, pos_secs: f64) {
        self.last_seek_write = Some((item_key, pos_secs, Instant::now()));
    }

    pub(super) fn apply_volume(&self, wasapi_key: &str, raw_volume: f32) -> f32 {
        if let Some((ref w_key, w_vol, w_time)) = self.last_volume_write {
            if wasapi_key == w_key && w_time.elapsed() < Duration::from_millis(350) {
                return w_vol;
            }
        }
        raw_volume
    }

    pub(super) fn apply_position(
        &self,
        item_key: &str,
        raw_pos: f64,
        duration_secs: f64,
    ) -> f64 {
        if !duration_secs.is_finite() || duration_secs <= 0.0 {
            return 0.0;
        }
        if let Some((ref s_key, s_pos, s_time)) = self.last_seek_write {
            if item_key == s_key && s_time.elapsed() < Duration::from_millis(900) {
                return if s_pos.is_finite() {
                    s_pos.clamp(0.0, duration_secs)
                } else {
                    0.0
                };
            }
        }
        if raw_pos.is_finite() {
            raw_pos.clamp(0.0, duration_secs)
        } else {
            0.0
        }
    }
}

pub(super) struct WorkerState {
    pub(super) gsmtc: GsmtcClient,
    pub(super) wasapi: WasapiClient,
    pub(super) thumbs: ThumbCache,
    pub(super) names: AppNameCache,
    pub(super) procs: ProcessPathCache,
    pub(super) optimistic: OptimisticWrites,
    pub(super) manual_key: Option<String>,
    pub(super) fast_polling: bool,
    /// Persistent AUMID -> WASAPI group_key pairing so Chromium forks never lose volume control.
    pub(super) aumid_wasapi_cache: HashMap<String, String>,
    /// Last audible timestamp per WASAPI group_key (prevents brief silences from losing auto-focus).
    pub(super) wasapi_last_audible: HashMap<String, Instant>,
    pub(super) vlc_http: VlcHttpClient,
    pub(super) vlc_auto_configured_once: bool,
    pub(super) youtube_uia: YouTubeUiaController,
}

impl WorkerState {
    fn new() -> Self {
        let vlc_configured = crate::vlc_http::ensure_default_vlc_integration();
        Self {
            gsmtc: GsmtcClient::new(),
            wasapi: WasapiClient::new(),
            thumbs: ThumbCache::new(),
            names: AppNameCache::new(),
            procs: ProcessPathCache::new(),
            optimistic: OptimisticWrites::new(),
            manual_key: None,
            fast_polling: false,
            aumid_wasapi_cache: HashMap::new(),
            wasapi_last_audible: HashMap::new(),
            vlc_http: VlcHttpClient::new(),
            vlc_auto_configured_once: vlc_configured,
            youtube_uia: YouTubeUiaController::new(),
        }
    }
}

pub fn spawn_media_worker(notify_hwnd_raw: isize) -> MediaControllerHandle {
    let (tx, rx) = mpsc::channel::<MediaCommand>();
    let state = Arc::new(Mutex::new(Arc::new(AppSnapshot::default())));
    let state_clone = Arc::clone(&state);

    thread::spawn(move || {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        }
        loop {
            let res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                worker_loop(&rx, &state_clone, notify_hwnd_raw);
            }));
            match res {
                Ok(()) => break,
                Err(_) => {
                    // Never allow an unexpected WinRT/COM anomaly to silently kill the worker.
                    thread::sleep(Duration::from_millis(250));
                }
            }
        }
        unsafe {
            CoUninitialize();
        }
    });

    MediaControllerHandle { tx, state }
}

fn worker_loop(
    rx: &Receiver<MediaCommand>,
    shared: &Arc<Mutex<Arc<AppSnapshot>>>,
    notify_hwnd_raw: isize,
) {
    let mut ws = WorkerState::new();
    let mut last_snapshot = refresh_snapshot(&mut ws);
    publish_snapshot(shared, &last_snapshot, notify_hwnd_raw);

    loop {
        let timeout = if ws.fast_polling {
            Duration::from_millis(220)
        } else {
            Duration::from_millis(1200)
        };

        match rx.recv_timeout(timeout) {
            Ok(cmd) => {
                if !handle_command(cmd, &mut ws, &mut last_snapshot, shared, notify_hwnd_raw) {
                    break;
                }
                // Drain any coalesced commands (especially rapid SetVolume drags!)
                let mut latest_vol: Option<f32> = None;
                let mut should_exit = false;
                while let Ok(extra) = rx.try_recv() {
                    match extra {
                        MediaCommand::SetVolume(v) => latest_vol = Some(v),
                        MediaCommand::Shutdown => {
                            should_exit = true;
                            break;
                        }
                        other => {
                            if let Some(v) = latest_vol.take() {
                                apply_volume_command(&mut ws, &mut last_snapshot, v);
                            }
                            if !handle_command(
                                other,
                                &mut ws,
                                &mut last_snapshot,
                                shared,
                                notify_hwnd_raw,
                            ) {
                                should_exit = true;
                                break;
                            }
                        }
                    }
                }
                if should_exit {
                    break;
                }
                if let Some(v) = latest_vol {
                    apply_volume_command(&mut ws, &mut last_snapshot, v);
                    publish_snapshot(shared, &last_snapshot, notify_hwnd_raw);
                }
            }
            Err(RecvTimeoutError::Timeout) => {
                let new_snapshot = refresh_snapshot(&mut ws);
                if !snapshot_visually_equal(&last_snapshot, &new_snapshot) {
                    last_snapshot = new_snapshot;
                    publish_snapshot(shared, &last_snapshot, notify_hwnd_raw);
                }
            }
            Err(RecvTimeoutError::Disconnected) => break,
        }
    }
}

pub(super) fn publish_snapshot(
    shared: &Arc<Mutex<Arc<AppSnapshot>>>,
    snap: &AppSnapshot,
    notify_hwnd_raw: isize,
) {
    if let Ok(mut guard) = shared.lock() {
        *guard = Arc::new(snap.clone());
    }
    if notify_hwnd_raw != 0 {
        unsafe {
            let hwnd = HWND(notify_hwnd_raw as *mut std::ffi::c_void);
            let _ = PostMessageW(hwnd, WM_APP_STATE_UPDATED, WPARAM(0), LPARAM(0));
        }
    }
}
