use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use windows::core::{w, Interface, PCWSTR, PWSTR};
use windows::Media::Control::{
    GlobalSystemMediaTransportControlsSession, GlobalSystemMediaTransportControlsSessionManager,
    GlobalSystemMediaTransportControlsSessionPlaybackStatus,
};
use windows::Storage::Streams::{DataReader, IInputStream};
use windows::Win32::Foundation::{BOOL, CloseHandle, HWND, LPARAM, S_OK, WPARAM};
use windows::Win32::Media::Audio::Endpoints::IAudioMeterInformation;
use windows::Win32::Media::Audio::{
    eConsole, eMultimedia, eRender, AudioSessionState, AudioSessionStateActive,
    AudioSessionStateExpired, IAudioSessionControl, IAudioSessionControl2, IAudioSessionManager2,
    IMMDeviceEnumerator, ISimpleAudioVolume, MMDeviceEnumerator,
};
use windows::Win32::Storage::FileSystem::{
    GetFileVersionInfoSizeW, GetFileVersionInfoW, GetLogicalDriveStringsW, QueryDosDeviceW,
    VerQueryValueW,
};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, CLSCTX_ALL,
    COINIT_MULTITHREADED,
};
use windows::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_SZ};
use windows::Win32::System::Threading::{
    OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    MapVirtualKeyW, SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_KEYUP,
    MAPVK_VK_TO_VSC, VIRTUAL_KEY, VK_MEDIA_NEXT_TRACK, VK_MEDIA_PLAY_PAUSE, VK_MEDIA_PREV_TRACK,
    VK_N, VK_P, VK_SPACE,
};
use windows::Win32::UI::Shell::{IShellItem, SHCreateItemFromParsingName, SIGDN_NORMALDISPLAY};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetWindow, GetWindowTextLengthW, GetWindowTextW, GetWindowThreadProcessId,
    IsWindowVisible, PostMessageW, GW_OWNER, WM_KEYDOWN, WM_KEYUP,
};

use crate::to_wide_null;
use crate::vlc_http::VlcHttpClient;
use crate::youtube_uia::{PlayPauseUiaResult, YouTubeUiaController};

const TITLE_SEPARATORS: &[&str] = &[" - ", " — ", " – ", " | "];

pub const WM_APP_STATE_UPDATED: u32 = 0x8000 + 20;

#[derive(Clone, Debug)]
pub struct MediaAppItem {
    /// Stable key identifying this app entry (either `gsmtc:<aumid>` or `wasapi:<stem>`).
    pub key: String,
    /// Display name of the application (e.g., "Spotify", "Google Chrome").
    pub app_name: String,
    /// Normalized executable key for WASAPI volume targeting (if matched).
    pub wasapi_stem: Option<String>,
    /// Full executable path of the application (used to display app icon when no album art exists).
    pub exe_path: Option<String>,
    /// Main top-level window handle for sending targeted WM_KEYDOWN/WM_KEYUP keys to WASAPI-only players (e.g. VLC).
    pub window_hwnd: Option<isize>,
    /// True when a browser GSMTC session was detected as corrupted (e.g. by a YouTube hover preview)
    /// and should use cached UIA live sync + transport fallback.
    pub gsmtc_corrupted: bool,
    /// Matched visible YouTube window HWND when `gsmtc_corrupted` is active.
    pub youtube_hwnd: Option<isize>,
    /// Original GSMTC AUMID (if backed by a GSMTC session).
    pub gsmtc_aumid: Option<String>,
    /// Occurrence index among GSMTC sessions sharing the same AUMID (usually 0).
    pub gsmtc_session_idx: usize,
    /// Current track title (or fallback description for WASAPI-only apps).
    pub title: String,
    /// Current artist / subtitle.
    pub artist: String,
    /// Whether playback is currently active (Playing or emitting audio).
    pub is_playing: bool,
    /// Whether this app has GSMTC transport controls.
    pub has_gsmtc: bool,
    /// Whether previous/next buttons are enabled (or fallback supported).
    pub can_prev: bool,
    pub can_next: bool,
    /// Current per-app volume in 0.0..=1.0 (if WASAPI session found).
    pub volume: f32,
    /// Whether per-app audio is muted.
    pub is_muted: bool,
    /// Whether a WASAPI audio session is currently attached for volume control.
    pub has_volume: bool,
    /// Real-time audio peak meter (0.0..=1.0).
    pub audio_peak: f32,
    /// Whether playback timeline (position & duration) is available.
    pub has_timeline: bool,
    /// Whether seeking is supported on this session.
    pub can_seek: bool,
    /// Current playback position in seconds.
    pub position_secs: f64,
    /// Total track/media duration in seconds.
    pub duration_secs: f64,
    /// Raw GSMTC timeline bounds in 100ns ticks (for accurate seeking).
    pub timeline_start_ticks: i64,
    pub timeline_end_ticks: i64,
    /// Whether VLC's localhost HTTP interface is actively responding for this entry.
    pub vlc_http_connected: bool,
    /// Unique signature for the current thumbnail image (used by UI to avoid re-decoding).
    pub thumbnail_id: u64,
    /// Encoded image bytes (PNG/JPG/BMP) from GSMTC thumbnail, if available.
    pub thumbnail_bytes: Option<Arc<Vec<u8>>>,
}

impl MediaAppItem {
    /// Returns true if this item represents VLC media player (regardless of localized display name).
    pub fn is_vlc(&self) -> bool {
        let exe_is_vlc = self
            .exe_path
            .as_deref()
            .and_then(|p| Path::new(p).file_stem())
            .and_then(|s| s.to_str())
            .map(|s| s.eq_ignore_ascii_case("vlc"))
            .unwrap_or(false);
        let stem_is_vlc = self
            .wasapi_stem
            .as_deref()
            .map(|k| k == "vlc" || k.ends_with("\\vlc.exe") || k.ends_with("/vlc.exe"))
            .unwrap_or(false);
        exe_is_vlc
            || stem_is_vlc
            || self.app_name.eq_ignore_ascii_case("VLC Media Player")
            || self.app_name.eq_ignore_ascii_case("VLC")
    }
}

#[derive(Clone, Debug, Default)]
pub struct AppSnapshot {
    pub apps: Vec<MediaAppItem>,
    pub selected_index: usize,
    /// True when the user manually selected a specific app instead of auto-following.
    pub manual_selection: bool,
}

impl AppSnapshot {
    pub fn current(&self) -> Option<&MediaAppItem> {
        self.apps.get(self.selected_index)
    }
}

#[derive(Debug)]
pub enum MediaCommand {
    PlayPause,
    Previous,
    Next,
    SetVolume(f32),
    AdjustVolume(f32),
    SeekFraction(f32),
    ToggleMute,
    SelectDelta(isize),
    EnableAutoFollow,
    SetFastPolling(bool),
    Shutdown,
}

pub struct MediaControllerHandle {
    pub tx: Sender<MediaCommand>,
    pub state: Arc<Mutex<Arc<AppSnapshot>>>,
}

struct WasapiGroup {
    /// Unique group key (normalized lowercase full exe path, or fallback stem).
    group_key: String,
    /// Full executable path with original casing (for clean app-name extraction).
    exe_path: String,
    /// Pre-lowercased executable path (avoids repeated lowercasing during matching).
    path_lower: String,
    /// Lowercase executable file stem (e.g. "chrome", "spotify").
    stem: String,
    display_name: String,
    pids: Vec<u32>,
    session_ids_lower: Vec<String>,
    volume: f32,
    muted: bool,
    is_active: bool,
    peak: f32,
}

#[derive(Clone)]
struct RecentTrackSnapshot {
    track_key: String,
    title: String,
    artist: String,
    thumb_id: u64,
    thumb_hash: u64,
    bytes: Option<Arc<Vec<u8>>>,
    timeline_end_ticks: i64,
    last_seen_at: Instant,
}

struct SessionThumbState {
    track_key: String,
    title: String,
    artist: String,
    thumb_id: u64,
    thumb_hash: u64,
    bytes: Option<Arc<Vec<u8>>>,
    /// Finite timeline snapshot of the current track (for timeline-continuity hover guard).
    has_timeline: bool,
    timeline_end_ticks: i64,
    duration_secs: f64,
    /// Recent finite-timeline tracks for this browser session (display metadata recovery only).
    recent_tracks: Vec<RecentTrackSnapshot>,
    /// True once a YouTube hover preview corrupted this session's GSMTC state/handlers.
    gsmtc_corrupted: bool,
    /// Remembers whether GSMTC ever reported `can_next = true` on the current track.
    ever_had_next_enabled: bool,
    /// Tracks continuous silence while GSMTC claims `Playing` (unmuted browser) to detect stuck state.
    silent_while_playing_since: Option<Instant>,
    /// Tracks continuous audio while GSMTC claims `Paused` to detect stuck state.
    audible_while_paused_since: Option<Instant>,
    /// Thumbnail hash of the previous track on this session (detects Chromium stale carry-over).
    prev_track_hash: u64,
    /// When the current track_key started on this session.
    track_changed_at: Instant,
    /// When we last read GSMTC's thumbnail stream for this session.
    last_checked_at: Instant,
}

struct WorkerState {
    manager: Option<GlobalSystemMediaTransportControlsSessionManager>,
    device_enumerator: Option<IMMDeviceEnumerator>,
    thumb_cache: HashMap<String, SessionThumbState>,
    next_thumb_id: u64,
    manual_key: Option<String>,
    fast_polling: bool,
    /// Optimistic volume timestamp so a quick poll doesn't fight slider dragging.
    last_volume_write: Option<(String, f32, Instant)>,
    /// Optimistic seek timestamp so a quick poll doesn't snap back immediately after seeking.
    last_seek_write: Option<(String, f64, Instant)>,
    /// Persistent AUMID -> WASAPI group_key pairing so Chromium forks never lose volume control.
    aumid_wasapi_cache: HashMap<String, String>,
    /// Last audible timestamp per WASAPI group_key (prevents brief silences from losing auto-focus).
    wasapi_last_audible: HashMap<String, Instant>,
    vlc_http: VlcHttpClient,
    vlc_auto_configured_once: bool,
    youtube_uia: YouTubeUiaController,
    aumid_name_cache: HashMap<String, Option<String>>,
    exe_meta_cache: HashMap<String, Option<String>>,
    pid_exe_cache: HashMap<u32, Option<String>>,
    win_pid_exe_cache: HashMap<u32, Option<String>>,
    /// Cached NT device prefix -> Win32 drive prefix map (e.g. `\device\harddiskvolume3\` -> `C:\`).
    nt_device_map: Vec<(String, String)>,
}

impl WorkerState {
    fn new() -> Self {
        let vlc_configured = crate::vlc_http::ensure_default_vlc_integration();
        Self {
            manager: None,
            device_enumerator: None,
            thumb_cache: HashMap::new(),
            next_thumb_id: 1,
            manual_key: None,
            fast_polling: false,
            last_volume_write: None,
            last_seek_write: None,
            aumid_wasapi_cache: HashMap::new(),
            wasapi_last_audible: HashMap::new(),
            vlc_http: VlcHttpClient::new(),
            vlc_auto_configured_once: vlc_configured,
            youtube_uia: YouTubeUiaController::new(),
            aumid_name_cache: HashMap::new(),
            exe_meta_cache: HashMap::new(),
            pid_exe_cache: HashMap::new(),
            win_pid_exe_cache: HashMap::new(),
            nt_device_map: build_nt_device_drive_map(),
        }
    }

    fn ensure_manager(&mut self) -> Option<&GlobalSystemMediaTransportControlsSessionManager> {
        if self.manager.is_none() {
            if let Ok(op) = GlobalSystemMediaTransportControlsSessionManager::RequestAsync() {
                if let Ok(mgr) = op.get() {
                    self.manager = Some(mgr);
                }
            }
        }
        self.manager.as_ref()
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

    fn apply_optimistic_volume(&self, wasapi_key: &str, raw_volume: f32) -> f32 {
        if let Some((ref w_key, w_vol, w_time)) = self.last_volume_write {
            if wasapi_key == w_key && w_time.elapsed() < Duration::from_millis(350) {
                return w_vol;
            }
        }
        raw_volume
    }

    fn apply_optimistic_position(&self, item_key: &str, raw_pos: f64, duration_secs: f64) -> f64 {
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

    fn resolve_session_identity(
        &mut self,
        pid: u32,
        session_id: &str,
    ) -> Option<(String, String, String)> {
        let exe_path = self
            .cached_process_exe_path(pid, session_id)
            .or_else(|| {
                extract_path_from_session_id(session_id)
                    .map(|p| normalize_nt_device_path(&p, &self.nt_device_map))
            })?;
        let stem = Path::new(&exe_path)
            .file_stem()
            .and_then(|s| s.to_str())
            .map(|s| s.to_lowercase())?;
        if stem.is_empty() {
            return None;
        }
        let group_key = exe_path.to_lowercase();
        Some((group_key, exe_path, stem))
    }

    fn cached_process_exe_path(&mut self, pid: u32, session_id: &str) -> Option<String> {
        if pid == 0 {
            return None;
        }
        let sid_stem = extract_path_from_session_id(session_id).and_then(|p| {
            Path::new(&p)
                .file_stem()
                .and_then(|s| s.to_str())
                .map(|s| s.to_lowercase())
        });
        if let Some(cached) = self.pid_exe_cache.get(&pid) {
            let matches_sid = match (cached.as_deref(), sid_stem.as_deref()) {
                (Some(cpath), Some(sstem)) => Path::new(cpath)
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .map(|s| s.eq_ignore_ascii_case(sstem))
                    .unwrap_or(false),
                _ => true,
            };
            if matches_sid {
                return cached.clone();
            }
        }
        if self.pid_exe_cache.len() > 256 {
            self.pid_exe_cache.clear();
        }
        let resolved = process_exe_path(pid);
        self.pid_exe_cache.insert(pid, resolved.clone());
        resolved
    }

    fn cached_window_exe_path_lower(&mut self, pid: u32) -> Option<String> {
        if pid == 0 {
            return None;
        }
        if let Some(cached) = self.win_pid_exe_cache.get(&pid) {
            return cached.clone();
        }
        if self.win_pid_exe_cache.len() > 128 {
            self.win_pid_exe_cache.clear();
        }
        let resolved = process_exe_path(pid).map(|p| p.to_lowercase());
        self.win_pid_exe_cache.insert(pid, resolved.clone());
        resolved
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

fn snapshot_visually_equal(a: &AppSnapshot, b: &AppSnapshot) -> bool {
    if a.selected_index != b.selected_index
        || a.manual_selection != b.manual_selection
        || a.apps.len() != b.apps.len()
    {
        return false;
    }
    a.apps.iter().zip(b.apps.iter()).all(|(x, y)| {
        x.key == y.key
            && x.app_name == y.app_name
            && x.wasapi_stem == y.wasapi_stem
            && x.exe_path == y.exe_path
            && x.window_hwnd == y.window_hwnd
            && x.gsmtc_aumid == y.gsmtc_aumid
            && x.gsmtc_session_idx == y.gsmtc_session_idx
            && x.title == y.title
            && x.artist == y.artist
            && x.is_playing == y.is_playing
            && x.has_gsmtc == y.has_gsmtc
            && x.can_prev == y.can_prev
            && x.can_next == y.can_next
            && x.is_muted == y.is_muted
            && x.has_volume == y.has_volume
            && x.has_timeline == y.has_timeline
            && x.can_seek == y.can_seek
            && x.timeline_start_ticks == y.timeline_start_ticks
            && x.timeline_end_ticks == y.timeline_end_ticks
            && x.vlc_http_connected == y.vlc_http_connected
            && x.thumbnail_id == y.thumbnail_id
            && (x.volume - y.volume).abs() < 0.0005
            && (x.audio_peak - y.audio_peak).abs() < 0.002
            && (x.position_secs - y.position_secs).abs() < 0.05
            && (x.duration_secs - y.duration_secs).abs() < 0.05
    })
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

fn publish_snapshot(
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

fn gsmtc_session_is_playing(
    ws: &mut WorkerState,
    aumid: &str,
    session_idx: usize,
) -> Option<bool> {
    let sess = find_gsmtc_session(ws, aumid, session_idx)?;
    let st = sess.GetPlaybackInfo().ok()?.PlaybackStatus().ok()?;
    Some(st == GlobalSystemMediaTransportControlsSessionPlaybackStatus::Playing)
}

fn mark_session_gsmtc_corrupted(ws: &mut WorkerState, item_key: &str) {
    if let Some(cache_key) = item_key.strip_prefix("gsmtc:") {
        if let Some(entry) = ws.thumb_cache.get_mut(cache_key) {
            entry.gsmtc_corrupted = true;
        }
    }
}

fn resolve_youtube_hwnd_for_item(ws: &mut WorkerState, item: &MediaAppItem) -> Option<isize> {
    if let Some(h) = item.youtube_hwnd {
        return Some(h);
    }
    let aumid_lower = item.gsmtc_aumid.as_deref().unwrap_or("").to_lowercase();
    let exe_lower = item.exe_path.as_deref().map(|p| p.to_lowercase());
    let stem = item
        .exe_path
        .as_deref()
        .and_then(|p| Path::new(p).file_stem())
        .and_then(|s| s.to_str());
    if !is_browser_session(&aumid_lower, item.exe_path.as_deref(), stem) {
        return None;
    }
    find_youtube_browser_window(ws, &aumid_lower, exe_lower.as_deref(), &item.title)
}

fn dispatch_transport_action(ws: &mut WorkerState, snap: &AppSnapshot, action: GsmtcAction) {
    let (vlc_cmd, vlc_vk, media_vk, settle_ms) = match action {
        GsmtcAction::PlayPause => ("command=pl_pause", VK_SPACE, VK_MEDIA_PLAY_PAUSE, 80),
        GsmtcAction::Previous => ("command=pl_previous", VK_P, VK_MEDIA_PREV_TRACK, 90),
        GsmtcAction::Next => ("command=pl_next", VK_N, VK_MEDIA_NEXT_TRACK, 90),
    };

    if let Some(cur) = snap.current().cloned() {
        let mut settled = false;
        let done = if let Some(ref aumid) = cur.gsmtc_aumid {
            if cur.gsmtc_corrupted {
                if let Some(yt_hwnd) = resolve_youtube_hwnd_for_item(ws, &cur) {
                    let uia_ok = match action {
                        GsmtcAction::PlayPause => matches!(
                            ws.youtube_uia
                                .play_pause(yt_hwnd, cur.duration_secs, cur.is_playing),
                            PlayPauseUiaResult::Invoked
                                | PlayPauseUiaResult::AlreadyInDesiredState
                        ),
                        GsmtcAction::Next => {
                            ws.youtube_uia.skip(yt_hwnd, cur.duration_secs, true)
                        }
                        GsmtcAction::Previous => {
                            ws.youtube_uia.skip(yt_hwnd, cur.duration_secs, false)
                        }
                    };
                    if uia_ok {
                        true
                    } else {
                        invoke_gsmtc_action(
                            ws,
                            aumid,
                            cur.gsmtc_session_idx,
                            cur.is_playing,
                            action,
                        )
                    }
                } else {
                    invoke_gsmtc_action(ws, aumid, cur.gsmtc_session_idx, cur.is_playing, action)
                }
            } else {
                let before_playing = if matches!(action, GsmtcAction::PlayPause) {
                    gsmtc_session_is_playing(ws, aumid, cur.gsmtc_session_idx)
                } else {
                    None
                };
                let gsmtc_ok =
                    invoke_gsmtc_action(ws, aumid, cur.gsmtc_session_idx, cur.is_playing, action);

                match action {
                    GsmtcAction::PlayPause => {
                        thread::sleep(Duration::from_millis(120));
                        settled = true;
                        let after_playing =
                            gsmtc_session_is_playing(ws, aumid, cur.gsmtc_session_idx);
                        let changed = before_playing.is_some()
                            && after_playing.is_some()
                            && before_playing != after_playing;
                        if changed {
                            true
                        } else if let Some(yt_hwnd) = resolve_youtube_hwnd_for_item(ws, &cur) {
                            let res = ws.youtube_uia.play_pause(
                                yt_hwnd,
                                cur.duration_secs,
                                cur.is_playing,
                            );
                            if matches!(
                                res,
                                PlayPauseUiaResult::Invoked
                                    | PlayPauseUiaResult::AlreadyInDesiredState
                            ) {
                                mark_session_gsmtc_corrupted(ws, &cur.key);
                                thread::sleep(Duration::from_millis(80));
                                true
                            } else {
                                gsmtc_ok
                            }
                        } else {
                            gsmtc_ok
                        }
                    }
                    GsmtcAction::Next | GsmtcAction::Previous => {
                        if gsmtc_ok {
                            true
                        } else if let Some(yt_hwnd) = resolve_youtube_hwnd_for_item(ws, &cur) {
                            let is_next = matches!(action, GsmtcAction::Next);
                            if ws.youtube_uia.skip(yt_hwnd, cur.duration_secs, is_next) {
                                mark_session_gsmtc_corrupted(ws, &cur.key);
                                true
                            } else {
                                false
                            }
                        } else {
                            false
                        }
                    }
                }
            }
        } else if cur.is_vlc() {
            ws.vlc_http.send_command(vlc_cmd)
                || cur
                    .window_hwnd
                    .map(|h| send_key_to_window(h, vlc_vk))
                    .unwrap_or(false)
        } else {
            false
        };
        if !done && (!cur.has_gsmtc || snap.apps.len() <= 1) {
            send_media_key(media_vk);
        }
        if !settled {
            thread::sleep(Duration::from_millis(settle_ms));
        }
    } else {
        send_media_key(media_vk);
        thread::sleep(Duration::from_millis(settle_ms));
    }
}

fn handle_command(
    cmd: MediaCommand,
    ws: &mut WorkerState,
    snap: &mut AppSnapshot,
    shared: &Arc<Mutex<Arc<AppSnapshot>>>,
    notify_hwnd_raw: isize,
) -> bool {
    match cmd {
        MediaCommand::Shutdown => return false,
        MediaCommand::SetFastPolling(fast) => {
            ws.fast_polling = fast;
            if fast {
                *snap = refresh_snapshot(ws);
                publish_snapshot(shared, snap, notify_hwnd_raw);
            }
        }
        MediaCommand::PlayPause | MediaCommand::Previous | MediaCommand::Next => {
            let action = match cmd {
                MediaCommand::PlayPause => GsmtcAction::PlayPause,
                MediaCommand::Previous => GsmtcAction::Previous,
                _ => GsmtcAction::Next,
            };
            dispatch_transport_action(ws, snap, action);
            *snap = refresh_snapshot(ws);
            publish_snapshot(shared, snap, notify_hwnd_raw);
        }
        MediaCommand::SeekFraction(frac) => {
            let clamped = frac.clamp(0.0, 1.0);
            if let Some(cur) = snap.current().cloned() {
                if cur.has_timeline && cur.can_seek && cur.duration_secs.is_finite() && cur.duration_secs > 0.0 {
                    let target_secs = (cur.duration_secs * clamped as f64)
                        .clamp(0.0, cur.duration_secs);
                    let mut final_pos = target_secs;
                    let ok = if let Some(ref aumid) = cur.gsmtc_aumid {
                        if cur.gsmtc_corrupted {
                            if let Some(yt_hwnd) = resolve_youtube_hwnd_for_item(ws, &cur) {
                                if let Some(actual_pos) = ws.youtube_uia.seek(
                                    yt_hwnd,
                                    clamped,
                                    cur.duration_secs,
                                    notify_hwnd_raw,
                                ) {
                                    final_pos = actual_pos;
                                    true
                                } else {
                                    false
                                }
                            } else {
                                let span = cur
                                    .timeline_end_ticks
                                    .saturating_sub(cur.timeline_start_ticks)
                                    .max(0);
                                let target_ticks = cur.timeline_start_ticks.saturating_add(
                                    ((span as f64) * clamped as f64) as i64,
                                );
                                invoke_gsmtc_seek(ws, aumid, cur.gsmtc_session_idx, target_ticks)
                            }
                        } else {
                            let span = cur
                                .timeline_end_ticks
                                .saturating_sub(cur.timeline_start_ticks)
                                .max(0);
                            let target_ticks = cur
                                .timeline_start_ticks
                                .saturating_add(((span as f64) * clamped as f64) as i64);
                            let gsmtc_ok =
                                invoke_gsmtc_seek(ws, aumid, cur.gsmtc_session_idx, target_ticks);
                            if gsmtc_ok {
                                true
                            } else if let Some(yt_hwnd) = resolve_youtube_hwnd_for_item(ws, &cur) {
                                if let Some(actual_pos) = ws.youtube_uia.seek(
                                    yt_hwnd,
                                    clamped,
                                    cur.duration_secs,
                                    notify_hwnd_raw,
                                ) {
                                    mark_session_gsmtc_corrupted(ws, &cur.key);
                                    final_pos = actual_pos;
                                    true
                                } else {
                                    false
                                }
                            } else {
                                false
                            }
                        }
                    } else if cur.is_vlc() {
                        let target_secs_u64 = target_secs.round() as u64;
                        ws.vlc_http
                            .send_command(&format!("command=seek&val={}", target_secs_u64))
                    } else {
                        false
                    };
                    if ok {
                        ws.last_seek_write = Some((cur.key.clone(), final_pos, Instant::now()));
                        if let Some(item) = snap.apps.get_mut(snap.selected_index) {
                            item.position_secs = final_pos;
                        }
                        publish_snapshot(shared, snap, notify_hwnd_raw);
                    }
                }
            }
        }
        MediaCommand::SetVolume(vol) => {
            apply_volume_command(ws, snap, vol);
            publish_snapshot(shared, snap, notify_hwnd_raw);
        }
        MediaCommand::AdjustVolume(delta) => {
            if let Some(cur) = snap.current() {
                let target = (cur.volume + delta).clamp(0.0, 1.0);
                apply_volume_command(ws, snap, target);
                publish_snapshot(shared, snap, notify_hwnd_raw);
            }
        }
        MediaCommand::ToggleMute => {
            if let Some(cur) = snap.apps.get_mut(snap.selected_index) {
                if let Some(ref stem) = cur.wasapi_stem {
                    let new_mute = !cur.is_muted;
                    if update_wasapi_volume(ws, stem, None, Some(new_mute)) {
                        cur.is_muted = new_mute;
                    }
                }
            }
            publish_snapshot(shared, snap, notify_hwnd_raw);
        }
        MediaCommand::SelectDelta(delta) => {
            if !snap.apps.is_empty() {
                let len = snap.apps.len() as isize;
                let next_idx = ((snap.selected_index as isize + delta).rem_euclid(len)) as usize;
                snap.selected_index = next_idx;
                snap.manual_selection = true;
                ws.manual_key = Some(snap.apps[next_idx].key.clone());
                publish_snapshot(shared, snap, notify_hwnd_raw);
            }
        }
        MediaCommand::EnableAutoFollow => {
            ws.manual_key = None;
            *snap = refresh_snapshot(ws);
            publish_snapshot(shared, snap, notify_hwnd_raw);
        }
    }
    true
}

fn apply_volume_command(ws: &mut WorkerState, snap: &mut AppSnapshot, vol: f32) {
    let clamped = vol.clamp(0.0, 1.0);
    if let Some(cur) = snap.apps.get_mut(snap.selected_index) {
        if let Some(ref stem) = cur.wasapi_stem {
            let unmute = clamped > 0.005 && cur.is_muted;
            let mute_opt = if unmute { Some(false) } else { None };
            if update_wasapi_volume(ws, stem, Some(clamped), mute_opt) {
                cur.volume = clamped;
                if unmute {
                    cur.is_muted = false;
                }
                ws.last_volume_write = Some((stem.clone(), clamped, Instant::now()));
            }
        }
    }
}

#[derive(Clone, Copy)]
enum GsmtcAction {
    PlayPause,
    Previous,
    Next,
}

fn find_gsmtc_session(
    ws: &mut WorkerState,
    aumid: &str,
    session_idx: usize,
) -> Option<GlobalSystemMediaTransportControlsSession> {
    let mgr = ws.ensure_manager()?;
    let sessions = mgr.GetSessions().ok()?;
    let count = sessions.Size().unwrap_or(0);
    let mut first_match: Option<GlobalSystemMediaTransportControlsSession> = None;
    let mut seen = 0usize;
    for i in 0..count {
        if let Ok(sess) = sessions.GetAt(i) {
            if let Ok(id) = sess.SourceAppUserModelId() {
                if id.to_string().eq_ignore_ascii_case(aumid) {
                    if seen == session_idx {
                        return Some(sess);
                    }
                    if first_match.is_none() {
                        first_match = Some(sess);
                    }
                    seen += 1;
                }
            }
        }
    }
    first_match
}

fn invoke_gsmtc_action(
    ws: &mut WorkerState,
    aumid: &str,
    session_idx: usize,
    currently_playing: bool,
    action: GsmtcAction,
) -> bool {
    let Some(sess) = find_gsmtc_session(ws, aumid, session_idx) else {
        return false;
    };
    match action {
        GsmtcAction::PlayPause => {
            sess.TryTogglePlayPauseAsync()
                .and_then(|op| op.get())
                .unwrap_or(false)
                || if currently_playing {
                    sess.TryPauseAsync()
                        .and_then(|op| op.get())
                        .unwrap_or(false)
                } else {
                    sess.TryPlayAsync()
                        .and_then(|op| op.get())
                        .unwrap_or(false)
                }
        }
        GsmtcAction::Previous => sess
            .TrySkipPreviousAsync()
            .and_then(|op| op.get())
            .unwrap_or(false),
        GsmtcAction::Next => sess
            .TrySkipNextAsync()
            .and_then(|op| op.get())
            .unwrap_or(false),
    }
}

fn invoke_gsmtc_seek(
    ws: &mut WorkerState,
    aumid: &str,
    session_idx: usize,
    target_ticks: i64,
) -> bool {
    let Some(sess) = find_gsmtc_session(ws, aumid, session_idx) else {
        return false;
    };
    sess.TryChangePlaybackPositionAsync(target_ticks)
        .and_then(|op| op.get())
        .unwrap_or(false)
}

/// Sends a standard WM_KEYDOWN + WM_KEYUP media key directly to a window (safe for Qt5/VLC!).
fn send_key_to_window(hwnd_raw: isize, vk: VIRTUAL_KEY) -> bool {
    if hwnd_raw == 0 {
        return false;
    }
    unsafe {
        let hwnd = HWND(hwnd_raw as *mut std::ffi::c_void);
        let sc = MapVirtualKeyW(vk.0 as u32, MAPVK_VK_TO_VSC) as usize;
        let down_lparam = LPARAM((1usize | (sc << 16)) as isize);
        let up_lparam = LPARAM((1usize | (sc << 16) | (1usize << 30) | (1usize << 31)) as isize);
        let ok1 = PostMessageW(hwnd, WM_KEYDOWN, WPARAM(vk.0 as usize), down_lparam).is_ok();
        let ok2 = PostMessageW(hwnd, WM_KEYUP, WPARAM(vk.0 as usize), up_lparam).is_ok();
        ok1 && ok2
    }
}

fn current_filetime_ticks() -> i64 {
    // 100ns ticks between 1601-01-01 (Windows FILETIME epoch) and 1970-01-01 (Unix epoch)
    const EPOCH_DIFF_100NS: i64 = 116_444_736_000_000_000;
    let dur = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    let unix_100ns = (dur.as_secs() as i64) * 10_000_000 + (dur.subsec_nanos() as i64) / 100;
    unix_100ns + EPOCH_DIFF_100NS
}

fn send_media_key(vk: VIRTUAL_KEY) {
    unsafe {
        let inputs = [
            INPUT {
                r#type: INPUT_KEYBOARD,
                Anonymous: INPUT_0 {
                    ki: KEYBDINPUT {
                        wVk: vk,
                        ..Default::default()
                    },
                },
            },
            INPUT {
                r#type: INPUT_KEYBOARD,
                Anonymous: INPUT_0 {
                    ki: KEYBDINPUT {
                        wVk: vk,
                        dwFlags: KEYEVENTF_KEYUP,
                        ..Default::default()
                    },
                },
            },
        ];
        let _ = SendInput(&inputs, std::mem::size_of::<INPUT>() as i32);
    }
}

struct RawGsmtcSession {
    sess: GlobalSystemMediaTransportControlsSession,
    aumid: String,
    aumid_lower: String,
    session_idx: usize,
    item_key: String,
    cache_key: String,
    is_playing: bool,
    is_current: bool,
    can_prev: bool,
    can_next: bool,
    has_timeline: bool,
    can_seek: bool,
    position_secs: f64,
    raw_position_secs: f64,
    duration_secs: f64,
    tl_start: i64,
    tl_end: i64,
    wasapi_idx: Option<usize>,
}

fn refresh_snapshot(ws: &mut WorkerState) -> AppSnapshot {
    let now = Instant::now();
    let wasapi_groups = enumerate_wasapi_groups(ws);

    // Track recently audible WASAPI groups so brief quiet gaps don't lose auto-focus
    // to a silent browser hover preview.
    let active_group_keys: HashSet<&str> = wasapi_groups
        .iter()
        .map(|g| g.group_key.as_str())
        .collect();
    for g in &wasapi_groups {
        if g.peak > 0.001 {
            ws.wasapi_last_audible.insert(g.group_key.clone(), now);
        }
    }
    ws.wasapi_last_audible.retain(|k, t| {
        active_group_keys.contains(k.as_str())
            && now.saturating_duration_since(*t) < Duration::from_secs(10)
    });

    // Map WASAPI group_key -> owner aumid_lower so duplicate-AUMID browser sessions share
    // the browser's WASAPI volume/peak group without stealing from other apps.
    let mut matched_wasapi_owners: HashMap<String, String> = HashMap::new();
    let mut active_gsmtc_cache_keys: HashSet<String> = HashSet::new();
    let mut items: Vec<(MediaAppItem, i32)> = Vec::new();

    // 1a. Collect GSMTC sessions & pair them with WASAPI BEFORE reading metadata/props
    let current_gsmtc_aumid = ws
        .ensure_manager()
        .and_then(|m| m.GetCurrentSession().ok())
        .and_then(|s| s.SourceAppUserModelId().ok())
        .map(|s| s.to_string());

    let gsmtc_sessions: Vec<GlobalSystemMediaTransportControlsSession> =
        match ws.ensure_manager().map(|m| m.GetSessions()) {
            Some(Ok(list)) => {
                let n = list.Size().unwrap_or(0);
                (0..n).filter_map(|i| list.GetAt(i).ok()).collect()
            }
            Some(Err(_)) => {
                // Re-acquire GSMTC manager on next poll if the WinRT proxy disconnected
                ws.manager = None;
                Vec::new()
            }
            None => Vec::new(),
        };

    let mut raw_sessions_with_id: Vec<(GlobalSystemMediaTransportControlsSession, String, String)> =
        Vec::with_capacity(gsmtc_sessions.len());
    let mut aumid_totals: HashMap<String, usize> = HashMap::new();
    for sess in gsmtc_sessions {
        let aumid = match sess.SourceAppUserModelId() {
            Ok(id) => id.to_string(),
            Err(_) => continue,
        };
        if aumid.is_empty() {
            continue;
        }
        let aumid_lower = aumid.to_lowercase();
        *aumid_totals.entry(aumid_lower.clone()).or_insert(0) += 1;
        raw_sessions_with_id.push((sess, aumid, aumid_lower));
    }

    let mut aumid_seen: HashMap<String, usize> = HashMap::new();
    let mut raw_gsmtc: Vec<RawGsmtcSession> = Vec::with_capacity(raw_sessions_with_id.len());

    for (sess, aumid, aumid_lower) in raw_sessions_with_id {
        let session_idx = *aumid_seen
            .entry(aumid_lower.clone())
            .and_modify(|c| *c += 1)
            .or_insert(0);
        let has_dups = aumid_totals.get(&aumid_lower).copied().unwrap_or(1) > 1;
        let cache_key = if has_dups {
            format!("{}#{}", aumid_lower, session_idx)
        } else {
            aumid_lower.clone()
        };
        active_gsmtc_cache_keys.insert(cache_key.clone());

        let playback_info = sess.GetPlaybackInfo().ok();
        let status = playback_info
            .as_ref()
            .and_then(|p| p.PlaybackStatus().ok())
            .unwrap_or(GlobalSystemMediaTransportControlsSessionPlaybackStatus::Closed);
        let is_playing =
            status == GlobalSystemMediaTransportControlsSessionPlaybackStatus::Playing;
        let is_current = current_gsmtc_aumid
            .as_deref()
            .map(|c| c.eq_ignore_ascii_case(&aumid))
            .unwrap_or(false);

        let (can_prev, can_next, can_seek_ctrl) = playback_info
            .as_ref()
            .and_then(|p| p.Controls().ok())
            .map(|c| {
                (
                    c.IsPreviousEnabled().unwrap_or(true),
                    c.IsNextEnabled().unwrap_or(true),
                    c.IsPlaybackPositionEnabled().unwrap_or(true),
                )
            })
            .unwrap_or((true, true, true));

        let item_key = format!("gsmtc:{}", cache_key);
        let (has_timeline, can_seek, mut position_secs, raw_position_secs, duration_secs, tl_start, tl_end) =
            read_gsmtc_timeline(&sess, is_playing, can_seek_ctrl);

        if has_timeline {
            position_secs = ws.apply_optimistic_position(&item_key, position_secs, duration_secs);
        }

        let cached_group = ws.aumid_wasapi_cache.get(&aumid_lower).map(|s| s.as_str());
        let wasapi_idx = find_matching_wasapi_group(
            &aumid_lower,
            &wasapi_groups,
            &matched_wasapi_owners,
            cached_group,
        );
        if let Some(g_idx) = wasapi_idx {
            let g_key = wasapi_groups[g_idx].group_key.clone();
            matched_wasapi_owners.insert(g_key.clone(), aumid_lower.clone());
            if ws.aumid_wasapi_cache.len() > 64 && !ws.aumid_wasapi_cache.contains_key(&aumid_lower)
            {
                ws.aumid_wasapi_cache.clear();
            }
            ws.aumid_wasapi_cache.insert(aumid_lower.clone(), g_key);
        }

        raw_gsmtc.push(RawGsmtcSession {
            sess,
            aumid,
            aumid_lower,
            session_idx,
            item_key,
            cache_key,
            is_playing,
            is_current,
            can_prev,
            can_next,
            has_timeline,
            can_seek,
            position_secs,
            raw_position_secs,
            duration_secs,
            tl_start,
            tl_end,
            wasapi_idx,
        });
    }

    // 1b. Smart fallback pairing BEFORE reading media props so Chromium forks & hash-AUMID
    // browsers get full is_browser detection, audio_peak, and exe_path for preview protection!
    let unmatched_gsmtc_indices: Vec<usize> = raw_gsmtc
        .iter()
        .enumerate()
        .filter(|(_, r)| r.wasapi_idx.is_none())
        .map(|(idx, _)| idx)
        .collect();
    let unmatched_active_wasapi: Vec<usize> = wasapi_groups
        .iter()
        .enumerate()
        .filter(|(_, g)| !matched_wasapi_owners.contains_key(&g.group_key))
        .filter(|(_, g)| g.is_active || g.peak > 0.001)
        .map(|(idx, _)| idx)
        .collect();

    if unmatched_active_wasapi.len() == 1 {
        let g_idx = unmatched_active_wasapi[0];
        let playing_unmatched_aumids: Vec<&str> = unmatched_gsmtc_indices
            .iter()
            .copied()
            .filter(|&idx| raw_gsmtc[idx].is_playing)
            .map(|idx| raw_gsmtc[idx].aumid_lower.as_str())
            .collect();

        if let Some(owner_aumid) =
            select_fallback_pairing_aumid(&playing_unmatched_aumids, &wasapi_groups[g_idx])
        {
            let g_key = wasapi_groups[g_idx].group_key.clone();
            matched_wasapi_owners.insert(g_key.clone(), owner_aumid.clone());
            // Only cache fallback pairings when the target group is actively emitting audio
            if wasapi_groups[g_idx].peak > 0.001 {
                if ws.aumid_wasapi_cache.len() > 64
                    && !ws.aumid_wasapi_cache.contains_key(&owner_aumid)
                {
                    ws.aumid_wasapi_cache.clear();
                }
                ws.aumid_wasapi_cache.insert(owner_aumid.clone(), g_key);
            }
            for r in &mut raw_gsmtc {
                if r.wasapi_idx.is_none() && r.aumid_lower == owner_aumid {
                    r.wasapi_idx = Some(g_idx);
                }
            }
        }
    }

    // Collect candidate unmatched WASAPI sessions & check whether any GSMTC session is a browser
    let candidate_wasapi: Vec<(&WasapiGroup, bool, String)> = wasapi_groups
        .iter()
        .filter(|g| !matched_wasapi_owners.contains_key(&g.group_key))
        .filter_map(|g| {
            let is_known_player = is_known_media_player_stem(&g.stem);
            let wasapi_key_str = format!("wasapi:{}", g.group_key);
            let is_manually_selected = ws.manual_key.as_deref() == Some(wasapi_key_str.as_str());
            if !g.is_active && g.peak <= 0.001 && !is_known_player && !is_manually_selected {
                return None;
            }
            Some((g, is_known_player, wasapi_key_str))
        })
        .collect();

    let needed_pids: HashSet<u32> = candidate_wasapi
        .iter()
        .flat_map(|(g, _, _)| g.pids.iter().copied())
        .collect();

    let window_map = collect_main_windows_for_pids(&needed_pids);

    // 1c. Build GSMTC MediaAppItems
    for r in raw_gsmtc {
        let (
            wasapi_key,
            matched_exe_path,
            matched_stem,
            matched_display_name,
            matched_pids,
            mut volume,
            is_muted,
            has_volume,
            audio_peak,
            wasapi_active,
        ) = if let Some(g_idx) = r.wasapi_idx {
            let g = &wasapi_groups[g_idx];
            (
                Some(g.group_key.clone()),
                Some(g.exe_path.clone()),
                Some(g.stem.as_str()),
                Some(g.display_name.as_str()),
                Some(g.pids.as_slice()),
                g.volume,
                g.muted,
                true,
                g.peak,
                g.is_active,
            )
        } else {
            (None, None, None, None, None, 1.0, false, false, 0.0, false)
        };

        let is_browser =
            is_browser_session(&r.aumid_lower, matched_exe_path.as_deref(), matched_stem);

        let raw_tl = TimelineSnapshot {
            has_timeline: r.has_timeline,
            position_secs: r.position_secs,
            duration_secs: r.duration_secs,
            end_ticks: r.tl_end,
        };

        let (mut title, mut artist, thumb_id, thumb_bytes, metadata_shielded) =
            read_gsmtc_media_props(ws, &r.sess, &r.cache_key, is_browser, r.can_next, raw_tl, now);

        // Strictly detect when a browser's GSMTC session has been corrupted (e.g. YouTube hover
        // preview wiped action handlers / stuck PlaybackStatus), with zero false positives on
        // normal healthy playback.
        let unmuted_audio = has_volume && !is_muted && volume >= 0.01;
        let mut gsmtc_corrupted = false;
        let mut silent_stuck_playing = false;
        if is_browser {
            if let Some(entry) = ws.thumb_cache.get_mut(&r.cache_key) {
                if r.can_next {
                    entry.ever_had_next_enabled = true;
                }
                if r.is_playing && unmuted_audio && audio_peak <= 0.001 {
                    let since = *entry.silent_while_playing_since.get_or_insert(now);
                    if now.saturating_duration_since(since) >= Duration::from_millis(2000) {
                        entry.gsmtc_corrupted = true;
                        silent_stuck_playing = true;
                    }
                } else {
                    entry.silent_while_playing_since = None;
                }

                if !r.is_playing && audio_peak > 0.002 {
                    let since = *entry.audible_while_paused_since.get_or_insert(now);
                    if now.saturating_duration_since(since) >= Duration::from_millis(1000) {
                        entry.gsmtc_corrupted = true;
                    }
                } else {
                    entry.audible_while_paused_since = None;
                }

                if entry.ever_had_next_enabled && !r.can_next {
                    entry.gsmtc_corrupted = true;
                }

                gsmtc_corrupted = entry.gsmtc_corrupted;
            }
        }

        // Honor recent optimistic write for 350ms to keep slider drag silky smooth
        if let Some(ref key) = wasapi_key {
            volume = ws.apply_optimistic_volume(key, volume);
        }

        let app_name = resolve_app_name(
            ws,
            Some(&r.aumid),
            matched_exe_path.as_deref(),
            matched_stem,
            matched_display_name,
            None,
            matched_pids,
        );
        let recently_sounding = audio_peak > 0.001
            || wasapi_key
                .as_deref()
                .and_then(|k| ws.wasapi_last_audible.get(k))
                .map(|t| now.saturating_duration_since(*t) <= Duration::from_millis(2600))
                .unwrap_or(false);

        let mut effective_playing = r.is_playing;
        let mut effective_can_prev = r.can_prev;
        let mut effective_can_next = r.can_next;
        let mut effective_has_timeline = r.has_timeline;
        let mut effective_can_seek = r.can_seek;
        let mut effective_position_secs = r.position_secs;
        let mut effective_duration_secs = r.duration_secs;
        let mut youtube_hwnd: Option<isize> = None;

        // ONLY when GSMTC is confirmed corrupted on a browser session, read live authoritative
        // Play/Pause state, exact position/duration, and button availability from YouTube's
        // cached UIA player controls (< 2ms). Normal healthy playback never touches UIA.
        if is_browser && gsmtc_corrupted {
            let exe_lower = matched_exe_path.as_deref().map(|p| p.to_lowercase());
            youtube_hwnd =
                find_youtube_browser_window(ws, &r.aumid_lower, exe_lower.as_deref(), &title);
            if let Some(yt_hwnd) = youtube_hwnd {
                if let Some(uia) = ws
                    .youtube_uia
                    .read_live_state(yt_hwnd, r.duration_secs, now)
                {
                    if let Some(real_playing) = uia.is_playing {
                        effective_playing = real_playing;
                    }
                    if let (Some(real_pos), Some(real_dur)) =
                        (uia.position_secs, uia.duration_secs)
                    {
                        effective_has_timeline = true;
                        effective_duration_secs = real_dur;
                        effective_position_secs =
                            ws.apply_optimistic_position(&r.item_key, real_pos, real_dur);
                    }
                    effective_can_prev = r.can_prev || uia.can_prev;
                    effective_can_next = r.can_next || uia.can_next;
                    effective_can_seek = r.can_seek || uia.can_seek;

                    // If GSMTC visibly healed on its own, drop back to pure GSMTC cleanly.
                    let gsmtc_healed = !metadata_shielded
                        && uia.is_playing == Some(r.is_playing)
                        && (!uia.can_next || r.can_next)
                        && uia
                            .position_secs
                            .map(|p| (r.position_secs - p).abs() <= 2.5)
                            .unwrap_or(false);
                    if gsmtc_healed {
                        if let Some(entry) = ws.thumb_cache.get_mut(&r.cache_key) {
                            entry.gsmtc_corrupted = false;
                        }
                        ws.youtube_uia.invalidate_cache();
                        gsmtc_corrupted = false;
                    }
                } else if silent_stuck_playing {
                    // YouTube is in a background tab and GSMTC is stuck Playing in silence:
                    // stop extrapolating position into the future and reflect Paused.
                    effective_playing = false;
                    effective_position_secs = r.raw_position_secs;
                }
            } else if silent_stuck_playing {
                effective_playing = false;
                effective_position_secs = r.raw_position_secs;
            }
        }

        if title.trim().is_empty() {
            title = app_name.clone();
        }
        if artist.trim().is_empty() {
            artist = if effective_playing {
                "Reproduciendo".to_string()
            } else {
                "En pausa".to_string()
            };
        }

        // Priority score for auto-selection:
        // Actively sounding apps always outrank silent browser sessions.
        let mut score = 10;
        if effective_playing && recently_sounding {
            score += 1000;
        } else if effective_playing {
            score += 550;
        } else if audio_peak > 0.001 {
            score += 400;
        } else if wasapi_active {
            score += 200;
        }
        if r.is_current {
            score += 120;
        }
        if has_volume {
            score += 25;
        }

        items.push((
            MediaAppItem {
                key: r.item_key,
                app_name,
                wasapi_stem: wasapi_key,
                exe_path: matched_exe_path,
                window_hwnd: None,
                gsmtc_corrupted,
                youtube_hwnd,
                gsmtc_aumid: Some(r.aumid),
                gsmtc_session_idx: r.session_idx,
                title,
                artist,
                is_playing: effective_playing,
                has_gsmtc: true,
                can_prev: effective_can_prev,
                can_next: effective_can_next,
                volume,
                is_muted,
                has_volume,
                audio_peak,
                has_timeline: effective_has_timeline,
                can_seek: effective_can_seek,
                position_secs: effective_position_secs,
                duration_secs: effective_duration_secs,
                timeline_start_ticks: r.tl_start,
                timeline_end_ticks: r.tl_end,
                vlc_http_connected: false,
                thumbnail_id: thumb_id,
                thumbnail_bytes: thumb_bytes,
            },
            score,
        ));
    }

    // Drop cached album artwork for GSMTC sessions that are no longer present
    ws.thumb_cache
        .retain(|session_key, _| active_gsmtc_cache_keys.contains(session_key));

    // 2. Build unmatched WASAPI-only entries (VLC, mpv, MPC-HC, games, etc.)
    for (g, is_known_player, wasapi_key_str) in candidate_wasapi {
        let win_info = best_window_from_map(&g.pids, &window_map);
        // For inactive known players, only keep them if their window is still open
        if !g.is_active && g.peak <= 0.001 && win_info.is_none() {
            continue;
        }

        let volume = ws.apply_optimistic_volume(&g.group_key, g.volume);

        let window_hwnd = win_info.map(|(h, _)| h);
        let raw_win_title = win_info.map(|(_, t)| t);
        let app_name = resolve_app_name(
            ws,
            None,
            if g.exe_path.is_empty() {
                None
            } else {
                Some(g.exe_path.as_str())
            },
            Some(&g.stem),
            Some(&g.display_name),
            raw_win_title,
            None,
        );
        let media_title = raw_win_title
            .and_then(|raw_title| clean_media_window_title(raw_title, &g.stem, &app_name));

        // If this is VLC, ensure localhost HTTP config & fetch live timeline!
        let vlc_status = if g.stem == "vlc" {
            if !ws.vlc_auto_configured_once && !ws.vlc_http.is_configured() {
                ws.vlc_auto_configured_once = crate::vlc_http::ensure_default_vlc_integration();
                ws.vlc_http.invalidate_cache();
            }
            ws.vlc_http.fetch_status()
        } else {
            None
        };
        let vlc_http_connected = vlc_status.is_some();

        let is_sounding = vlc_status
            .as_ref()
            .map(|vs| vs.is_playing)
            .unwrap_or_else(|| g.peak > 0.001 || (is_known_player && g.is_active));

        let (has_timeline, can_seek, mut position_secs, duration_secs) =
            if let Some(ref vs) = vlc_status {
                if vs.duration_secs >= 1.0 {
                    (true, true, vs.position_secs, vs.duration_secs)
                } else {
                    (false, false, 0.0, 0.0)
                }
            } else {
                (false, false, 0.0, 0.0)
            };

        if has_timeline {
            position_secs =
                ws.apply_optimistic_position(&wasapi_key_str, position_secs, duration_secs);
        }

        let (title, artist) = if let Some(mt) = media_title
            .or_else(|| vlc_status.as_ref().and_then(|vs| vs.title.clone()))
        {
            let sub = vlc_status
                .as_ref()
                .and_then(|vs| vs.artist.clone())
                .unwrap_or_else(|| {
                    if is_sounding {
                        "Reproduciendo".to_string()
                    } else if g.is_active {
                        "Activo".to_string()
                    } else {
                        "En pausa".to_string()
                    }
                });
            (mt, sub)
        } else {
            let sub = if is_sounding {
                "Reproduciendo audio".to_string()
            } else if g.is_active {
                "Sesión de audio activa".to_string()
            } else {
                "En pausa".to_string()
            };
            (app_name.clone(), sub)
        };

        let recently_sounding = g.peak > 0.001
            || (g.is_active
                && ws
                    .wasapi_last_audible
                    .get(&g.group_key)
                    .map(|t| now.saturating_duration_since(*t) <= Duration::from_millis(2600))
                    .unwrap_or(false));

        let score = if recently_sounding
            || vlc_status.as_ref().map(|v| v.is_playing).unwrap_or(false)
        {
            800
        } else if g.is_active {
            250
        } else {
            60
        };

        items.push((
            MediaAppItem {
                key: wasapi_key_str,
                app_name,
                wasapi_stem: Some(g.group_key.clone()),
                exe_path: if g.exe_path.is_empty() {
                    None
                } else {
                    Some(g.exe_path.clone())
                },
                window_hwnd,
                gsmtc_corrupted: false,
                youtube_hwnd: None,
                gsmtc_aumid: None,
                gsmtc_session_idx: 0,
                title,
                artist,
                is_playing: is_sounding,
                has_gsmtc: false,
                can_prev: true,
                can_next: true,
                volume,
                is_muted: g.muted,
                has_volume: true,
                audio_peak: g.peak,
                has_timeline,
                can_seek,
                position_secs,
                duration_secs,
                timeline_start_ticks: 0,
                timeline_end_ticks: 0,
                vlc_http_connected,
                thumbnail_id: 0,
                thumbnail_bytes: None,
            },
            score,
        ));
    }

    // Stable deterministic ordering: keep highest-priority first only for auto selection,
    // sort by score desc then app_name asc.
    items.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.app_name.cmp(&b.0.app_name)));

    let apps: Vec<MediaAppItem> = items.into_iter().map(|(item, _)| item).collect();

    // Determine selected index
    let (selected_index, manual_selection) = if apps.is_empty() {
        ws.manual_key = None;
        (0, false)
    } else if let Some(ref manual) = ws.manual_key {
        if let Some(pos) = apps.iter().position(|a| &a.key == manual) {
            (pos, true)
        } else {
            // Manually chosen app closed -> revert to auto
            ws.manual_key = None;
            (0, false)
        }
    } else {
        // Auto mode: index 0 has highest priority score!
        (0, false)
    };

    AppSnapshot {
        apps,
        selected_index,
        manual_selection,
    }
}

fn compute_timeline_from_ticks(
    start: i64,
    end: i64,
    raw_pos_ticks: i64,
    last_updated_ft: i64,
    now_ft: i64,
    is_playing: bool,
    can_seek_ctrl: bool,
) -> (bool, bool, f64, f64, f64, i64, i64) {
    // Live streams (e.g. Twitch) report negative/zero EndTime (such as Start=0, End=-10).
    // Validate bounds BEFORE clamping to avoid Ord::clamp(min > max) panics.
    if end <= start {
        return (false, false, 0.0, 0.0, 0.0, 0, 0);
    }

    let raw_pos = raw_pos_ticks.clamp(start, end);
    let mut pos = raw_pos;

    if is_playing && last_updated_ft > 0 {
        let delta = now_ft.saturating_sub(last_updated_ft);
        // Extrapolate smoothly when playing (cap delta at 12 hours to guard bad timestamps)
        if delta > 0 && delta < 12 * 3600 * 10_000_000 {
            pos = pos.saturating_add(delta);
        }
    }
    pos = pos.clamp(start, end);

    let span_ticks = end.saturating_sub(start);
    let duration_secs = span_ticks as f64 / 10_000_000.0;
    // Reject invalid or infinite-sentinel durations (e.g. > 365 days)
    if !duration_secs.is_finite() || duration_secs < 1.0 || duration_secs > 365.0 * 86_400.0 {
        return (false, false, 0.0, 0.0, 0.0, 0, 0);
    }

    let position_secs = pos.saturating_sub(start).max(0) as f64 / 10_000_000.0;
    let raw_position_secs = raw_pos.saturating_sub(start).max(0) as f64 / 10_000_000.0;

    (
        true,
        can_seek_ctrl,
        position_secs.clamp(0.0, duration_secs),
        raw_position_secs.clamp(0.0, duration_secs),
        duration_secs,
        start,
        end,
    )
}

fn read_gsmtc_timeline(
    sess: &GlobalSystemMediaTransportControlsSession,
    is_playing: bool,
    can_seek_ctrl: bool,
) -> (bool, bool, f64, f64, f64, i64, i64) {
    let Ok(tl) = sess.GetTimelineProperties() else {
        return (false, false, 0.0, 0.0, 0.0, 0, 0);
    };
    let start = tl.StartTime().map(|t| t.Duration).unwrap_or(0);
    let end = tl.EndTime().map(|t| t.Duration).unwrap_or(0);
    let raw_pos = tl.Position().map(|t| t.Duration).unwrap_or(0);
    let last_upd = tl.LastUpdatedTime().map(|t| t.UniversalTime).unwrap_or(0);
    compute_timeline_from_ticks(
        start,
        end,
        raw_pos,
        last_upd,
        current_filetime_ticks(),
        is_playing,
        can_seek_ctrl,
    )
}

fn fnv1a_hash(data: &[u8]) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for &b in data {
        hash ^= b as u64;
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    if hash == 0 {
        1
    } else {
        hash
    }
}

fn read_gsmtc_thumbnail_bytes(
    props: &windows::Media::Control::GlobalSystemMediaTransportControlsSessionMediaProperties,
) -> Option<Arc<Vec<u8>>> {
    let thumb_ref = props.Thumbnail().ok()?;
    let stream = thumb_ref.OpenReadAsync().ok()?.get().ok()?;
    let size = stream.Size().ok()?;
    if size == 0 || size > 6 * 1024 * 1024 {
        return None;
    }
    let _ = stream.Seek(0);
    let input_stream: IInputStream = stream.cast().ok()?;
    let reader = DataReader::CreateDataReader(&input_stream).ok()?;
    let total = size as usize;
    let mut buf = Vec::with_capacity(total);
    while buf.len() < total {
        let remaining = (total - buf.len()).min(256 * 1024) as u32;
        let loaded = reader.LoadAsync(remaining).ok()?.get().ok()? as usize;
        if loaded == 0 {
            break;
        }
        let start = buf.len();
        buf.resize(start + loaded, 0);
        if reader.ReadBytes(&mut buf[start..]).is_err() {
            return None;
        }
    }
    if buf.is_empty() {
        None
    } else {
        Some(Arc::new(buf))
    }
}

#[derive(Clone, Copy, Debug)]
struct TimelineSnapshot {
    has_timeline: bool,
    position_secs: f64,
    duration_secs: f64,
    end_ticks: i64,
}

fn is_browser_session(aumid_lower: &str, exe_path: Option<&str>, stem: Option<&str>) -> bool {
    let p = exe_path.unwrap_or("").to_lowercase();
    let s = stem.unwrap_or("").to_lowercase();
    matches!(
        s.as_str(),
        "chrome"
            | "msedge"
            | "firefox"
            | "brave"
            | "opera"
            | "vivaldi"
            | "zen"
            | "chromium"
            | "waterfox"
            | "librewolf"
            | "floorp"
            | "arc"
            | "yandex"
            | "thorium"
            | "supermium"
    ) || aumid_lower.contains("chrome")
        || aumid_lower.contains("chromium")
        || aumid_lower.contains("helium")
        || aumid_lower.contains("thorium")
        || aumid_lower.contains("supermium")
        || aumid_lower.contains("msedge")
        || aumid_lower.contains("microsoftedge")
        || aumid_lower.contains("firefox")
        || aumid_lower.contains("308046b0af4a39cb")
        || aumid_lower.contains("brave")
        || aumid_lower.contains("opera")
        || aumid_lower.contains("vivaldi")
        || aumid_lower.contains("zen")
        || aumid_lower.contains("floorp")
        || aumid_lower.contains("waterfox")
        || aumid_lower.contains("librewolf")
        || aumid_lower.contains("arc")
        || p.contains("helium")
        || p.contains("chrome")
        || p.contains("chromium")
        || p.contains("firefox")
        || p.contains("msedge")
        || p.contains("brave")
        || p.contains("opera")
        || p.contains("vivaldi")
        || p.contains("thorium")
        || p.contains("supermium")
        || p.contains("floorp")
        || p.contains("waterfox")
        || p.contains("librewolf")
}

const RECENT_TRACK_HISTORY_LIMIT: usize = 4;
const RECENT_TRACK_MAX_AGE: Duration = Duration::from_secs(600);

/// Lightweight timeline-continuity guard: ignores spurious YouTube hover-preview
/// metadata overwrites ONLY when the exact same finite track timeline is still
/// running mid-video (never alters playback status, controls, or real timeline).
fn is_same_finite_timeline_metadata_hijack(
    is_browser: bool,
    prev_has_timeline: bool,
    prev_duration_secs: f64,
    prev_end_ticks: i64,
    raw_tl: TimelineSnapshot,
) -> bool {
    is_browser
        && prev_has_timeline
        && raw_tl.has_timeline
        && prev_duration_secs >= 10.0
        && (raw_tl.end_ticks - prev_end_ticks).abs() <= 2_000_000
        && raw_tl.position_secs >= 2.0
}

impl SessionThumbState {
    fn remember_current_track(&mut self, now: Instant) {
        if !self.has_timeline || self.duration_secs < 10.0 || self.title.trim().is_empty() {
            return;
        }
        self.recent_tracks.retain(|h| {
            h.track_key != self.track_key
                && now.saturating_duration_since(h.last_seen_at) <= RECENT_TRACK_MAX_AGE
        });
        self.recent_tracks.push(RecentTrackSnapshot {
            track_key: self.track_key.clone(),
            title: self.title.clone(),
            artist: self.artist.clone(),
            thumb_id: self.thumb_id,
            thumb_hash: self.thumb_hash,
            bytes: self.bytes.clone(),
            timeline_end_ticks: self.timeline_end_ticks,
            last_seen_at: now,
        });
        if self.recent_tracks.len() > RECENT_TRACK_HISTORY_LIMIT {
            let excess = self.recent_tracks.len() - RECENT_TRACK_HISTORY_LIMIT;
            self.recent_tracks.drain(0..excess);
        }
    }

    /// Restores display metadata from `recent_tracks` if a browser timeline jumps back
    /// mid-video (`position >= 2s`) to a recently-played track's exact finite `EndTime`
    /// while GSMTC metadata is still stuck on a hover preview.
    fn try_restore_from_recent_timeline(
        &mut self,
        is_browser: bool,
        incoming_track_key: &str,
        raw_tl: TimelineSnapshot,
        now: Instant,
    ) -> bool {
        if !is_browser
            || !raw_tl.has_timeline
            || raw_tl.duration_secs < 10.0
            || raw_tl.position_secs < 2.0
        {
            return false;
        }
        // Only trigger when the incoming timeline actually differs from the current
        // (potentially hover-preview) entry's timeline.
        let current_already_matches = self.has_timeline
            && (raw_tl.end_ticks - self.timeline_end_ticks).abs() <= 2_000_000;
        if current_already_matches {
            return false;
        }

        self.recent_tracks
            .retain(|h| now.saturating_duration_since(h.last_seen_at) <= RECENT_TRACK_MAX_AGE);

        let match_idx = self.recent_tracks.iter().rposition(|h| {
            h.track_key != incoming_track_key
                && (raw_tl.end_ticks - h.timeline_end_ticks).abs() <= 2_000_000
        });
        let Some(idx) = match_idx else {
            return false;
        };

        let restored = self.recent_tracks.remove(idx);
        self.track_key = restored.track_key;
        self.title = restored.title;
        self.artist = restored.artist;
        self.thumb_id = restored.thumb_id;
        self.thumb_hash = restored.thumb_hash;
        self.bytes = restored.bytes;
        self.prev_track_hash = restored.thumb_hash;
        self.has_timeline = true;
        self.timeline_end_ticks = raw_tl.end_ticks;
        self.duration_secs = raw_tl.duration_secs;
        self.last_checked_at = now;
        true
    }
}

fn read_gsmtc_media_props(
    ws: &mut WorkerState,
    sess: &GlobalSystemMediaTransportControlsSession,
    session_key: &str,
    is_browser: bool,
    can_next: bool,
    raw_tl: TimelineSnapshot,
    now: Instant,
) -> (String, String, u64, Option<Arc<Vec<u8>>>, bool) {
    let props = match sess.TryGetMediaPropertiesAsync().and_then(|op| op.get()) {
        Ok(p) => p,
        Err(_) => return (String::new(), String::new(), 0, None, false),
    };

    let title = props.Title().map(|s| s.to_string()).unwrap_or_default();
    let artist = props.Artist().map(|s| s.to_string()).unwrap_or_default();
    let album = props.AlbumTitle().map(|s| s.to_string()).unwrap_or_default();

    let display_artist = if !artist.trim().is_empty() {
        artist.clone()
    } else {
        album.clone()
    };

    let track_key = format!("{}|{}|{}", title, artist, album);

    // Keep session cache bounded
    if ws.thumb_cache.len() > 16 && !ws.thumb_cache.contains_key(session_key) {
        ws.thumb_cache.clear();
    }

    let mut invalidate_uia = false;
    let should_fetch = match ws.thumb_cache.get_mut(session_key) {
        None => true,
        Some(entry) => {
            if entry.track_key != track_key {
                if is_same_finite_timeline_metadata_hijack(
                    is_browser,
                    entry.has_timeline,
                    entry.duration_secs,
                    entry.timeline_end_ticks,
                    raw_tl,
                ) {
                    entry.gsmtc_corrupted = true;
                    return (
                        entry.title.clone(),
                        entry.artist.clone(),
                        entry.thumb_id,
                        entry.bytes.clone(),
                        true,
                    );
                }

                if entry.try_restore_from_recent_timeline(is_browser, &track_key, raw_tl, now) {
                    entry.gsmtc_corrupted = true;
                    return (
                        entry.title.clone(),
                        entry.artist.clone(),
                        entry.thumb_id,
                        entry.bytes.clone(),
                        true,
                    );
                }

                // Real track change (or temporary hover preview with its own timeline):
                // save the outgoing finite-timeline track in recent_tracks so we can
                // restore its display metadata if the timeline snaps back to it.
                if is_browser {
                    entry.remember_current_track(now);
                }
                if entry.gsmtc_corrupted {
                    invalidate_uia = true;
                }
                entry.prev_track_hash = entry.thumb_hash;
                entry.track_key = track_key.clone();
                entry.title = title.clone();
                entry.artist = display_artist.clone();
                entry.has_timeline = raw_tl.has_timeline;
                entry.timeline_end_ticks = raw_tl.end_ticks;
                entry.duration_secs = raw_tl.duration_secs;
                entry.gsmtc_corrupted = false;
                entry.ever_had_next_enabled = can_next;
                entry.silent_while_playing_since = None;
                entry.audible_while_paused_since = None;
                entry.track_changed_at = now;
                true
            } else {
                if entry.try_restore_from_recent_timeline(is_browser, &track_key, raw_tl, now) {
                    entry.gsmtc_corrupted = true;
                    return (
                        entry.title.clone(),
                        entry.artist.clone(),
                        entry.thumb_id,
                        entry.bytes.clone(),
                        true,
                    );
                }

                entry.has_timeline = raw_tl.has_timeline;
                entry.timeline_end_ticks = raw_tl.end_ticks;
                entry.duration_secs = raw_tl.duration_secs;

                let since_change = now.saturating_duration_since(entry.track_changed_at);
                let since_check = now.saturating_duration_since(entry.last_checked_at);
                let looks_stale =
                    entry.prev_track_hash != 0 && entry.thumb_hash == entry.prev_track_hash;

                if since_change < Duration::from_secs(8) {
                    since_check >= Duration::from_millis(350)
                } else if (entry.bytes.is_none() || looks_stale)
                    && since_change < Duration::from_secs(25)
                {
                    since_check >= Duration::from_millis(600)
                } else {
                    since_check >= Duration::from_secs(10)
                }
            }
        }
    };

    if invalidate_uia {
        ws.youtube_uia.invalidate_cache();
    }

    if !should_fetch {
        if let Some(entry) = ws.thumb_cache.get(session_key) {
            return (
                title,
                display_artist,
                entry.thumb_id,
                entry.bytes.clone(),
                false,
            );
        }
    }

    let bytes = read_gsmtc_thumbnail_bytes(&props);
    let new_hash = bytes.as_deref().map(|b| fnv1a_hash(b)).unwrap_or(0);

    if let Some(entry) = ws.thumb_cache.get_mut(session_key) {
        entry.last_checked_at = now;
        if new_hash != entry.thumb_hash {
            entry.thumb_hash = new_hash;
            entry.bytes = bytes.clone();
            entry.thumb_id = if bytes.is_some() {
                let id = ws.next_thumb_id;
                ws.next_thumb_id += 1;
                id
            } else {
                0
            };
        }
        return (
            title,
            display_artist,
            entry.thumb_id,
            entry.bytes.clone(),
            false,
        );
    }

    let thumb_id = if bytes.is_some() {
        let id = ws.next_thumb_id;
        ws.next_thumb_id += 1;
        id
    } else {
        0
    };

    ws.thumb_cache.insert(
        session_key.to_string(),
        SessionThumbState {
            track_key,
            title: title.clone(),
            artist: display_artist.clone(),
            thumb_id,
            thumb_hash: new_hash,
            bytes: bytes.clone(),
            has_timeline: raw_tl.has_timeline,
            timeline_end_ticks: raw_tl.end_ticks,
            duration_secs: raw_tl.duration_secs,
            recent_tracks: Vec::new(),
            gsmtc_corrupted: false,
            ever_had_next_enabled: can_next,
            silent_while_playing_since: None,
            audible_while_paused_since: None,
            prev_track_hash: 0,
            track_changed_at: now,
            last_checked_at: now,
        },
    );

    (title, display_artist, thumb_id, bytes, false)
}

fn browser_family_tag(text_lower: &str) -> Option<&'static str> {
    if text_lower.contains("helium") {
        Some("helium")
    } else if text_lower.contains("thorium") {
        Some("thorium")
    } else if text_lower.contains("supermium") {
        Some("supermium")
    } else if text_lower.contains("msedge") || text_lower.contains("microsoftedge") {
        Some("msedge")
    } else if text_lower.contains("firefox")
        || text_lower.contains("mozilla")
        || text_lower.contains("308046b0af4a39cb")
    {
        Some("firefox")
    } else if text_lower.contains("brave") {
        Some("brave")
    } else if text_lower.contains("opera") {
        Some("opera")
    } else if text_lower.contains("vivaldi") {
        Some("vivaldi")
    } else if text_lower.contains("waterfox") {
        Some("waterfox")
    } else if text_lower.contains("librewolf") {
        Some("librewolf")
    } else if text_lower.contains("floorp") {
        Some("floorp")
    } else if text_lower.contains("zen") {
        Some("zen")
    } else if text_lower.contains("arc") {
        Some("arc")
    } else if text_lower.contains("chrome") || text_lower.contains("chromium") {
        Some("chrome")
    } else {
        None
    }
}

fn strip_leading_notification_badge(s: &str) -> &str {
    let trimmed = s.trim_start();
    if let Some(rest) = trimmed.strip_prefix('(') {
        if let Some(close_idx) = rest.find(')') {
            let inside = &rest[..close_idx];
            if !inside.is_empty() && inside.chars().all(|c| c.is_ascii_digit() || c == '+') {
                return rest[close_idx + 1..].trim_start();
            }
        }
    }
    trimmed
}

fn is_valid_post_youtube_suffix(after: &str) -> bool {
    if after.is_empty() {
        return true;
    }
    let after_low = after.to_lowercase();
    if after_low.starts_with(" music") {
        return false;
    }
    TITLE_SEPARATORS.iter().any(|sep| after.starts_with(sep))
        || after_low.starts_with(" and ")
        || after_low.starts_with(" y ")
        || after_low.starts_with(" und ")
        || after_low.starts_with(" et ")
}

fn extract_youtube_page_title(raw_title: &str) -> Option<String> {
    let cleaned: String = raw_title
        .chars()
        .filter(|&c| !matches!(c, '\u{200b}' | '\u{feff}' | '\u{200e}' | '\u{200f}'))
        .collect();
    let s = strip_leading_notification_badge(cleaned.trim());
    if s.is_empty() {
        return None;
    }
    let mut best_pos: Option<usize> = None;
    for (byte_idx, _) in s.char_indices() {
        let tail = &s[byte_idx..];
        for marker in [" - YouTube", " — YouTube", " – YouTube"] {
            if let Some(after) = strip_prefix_ignore_case(tail, marker) {
                if is_valid_post_youtube_suffix(after) {
                    best_pos = Some(byte_idx);
                }
            }
        }
    }
    if let Some(pos) = best_pos {
        let page = strip_leading_notification_badge(s[..pos].trim());
        return Some(page.trim().to_string());
    }
    if let Some(after) = strip_prefix_ignore_case(s, "YouTube") {
        if is_valid_post_youtube_suffix(after) {
            return Some(String::new());
        }
    }
    None
}

fn normalize_title_for_match(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut prev_ws = true;
    for c in s.chars() {
        if matches!(c, '\u{200b}' | '\u{feff}' | '\u{200e}' | '\u{200f}') {
            continue;
        }
        if c.is_whitespace() {
            if !prev_ws {
                out.push(' ');
                prev_ws = true;
            }
        } else {
            for lc in c.to_lowercase() {
                out.push(lc);
            }
            prev_ws = false;
        }
    }
    out.trim()
        .trim_end_matches("...")
        .trim_end_matches('…')
        .trim()
        .to_string()
}

fn titles_match_normalized(page_title: &str, media_title: &str) -> bool {
    let a = normalize_title_for_match(page_title);
    let b = normalize_title_for_match(media_title);
    if a.is_empty() || b.is_empty() {
        return false;
    }
    if a == b {
        return true;
    }
    let (short, long) = if a.len() <= b.len() {
        (a.as_str(), b.as_str())
    } else {
        (b.as_str(), a.as_str())
    };
    short.chars().count() >= 6 && long.starts_with(short)
}

unsafe extern "system" fn enum_youtube_windows_cb(hwnd: HWND, lparam: LPARAM) -> BOOL {
    let list = &mut *(lparam.0 as *mut Vec<(isize, u32, String)>);
    if list.len() >= 64 {
        return BOOL(0);
    }
    if !IsWindowVisible(hwnd).as_bool() {
        return BOOL(1);
    }
    let is_unowned = GetWindow(hwnd, GW_OWNER)
        .map(|owner| owner.is_invalid())
        .unwrap_or(true);
    if !is_unowned {
        return BOOL(1);
    }
    let len = GetWindowTextLengthW(hwnd);
    if len <= 0 {
        return BOOL(1);
    }
    let mut buf = vec![0u16; (len + 1) as usize];
    let copied = GetWindowTextW(hwnd, &mut buf);
    if copied <= 0 {
        return BOOL(1);
    }
    let title = String::from_utf16_lossy(&buf[..copied as usize]);
    if extract_youtube_page_title(&title).is_none() {
        return BOOL(1);
    }
    let mut pid = 0u32;
    let _ = GetWindowThreadProcessId(hwnd, Some(&mut pid));
    if pid != 0 {
        list.push((hwnd.0 as isize, pid, title));
    }
    BOOL(1)
}

/// Locates the visible browser window showing YouTube for this browser session.
/// Only called when GSMTC is confirmed corrupted or a transport action failed.
fn find_youtube_browser_window(
    ws: &mut WorkerState,
    aumid_lower: &str,
    matched_exe_lower: Option<&str>,
    expected_title: &str,
) -> Option<isize> {
    let mut candidates: Vec<(isize, u32, String)> = Vec::new();
    unsafe {
        let _ = EnumWindows(
            Some(enum_youtube_windows_cb),
            LPARAM(&mut candidates as *mut Vec<(isize, u32, String)> as isize),
        );
    }
    if candidates.is_empty() {
        return None;
    }

    let mut fallback_any_yt: Option<isize> = None;
    for (hwnd, pid, raw_title) in candidates {
        let Some(win_exe_lower) = ws.cached_window_exe_path_lower(pid) else {
            continue;
        };
        let same_browser = if let Some(m) = matched_exe_lower.filter(|s| !s.is_empty()) {
            win_exe_lower == m
        } else {
            match (
                browser_family_tag(&win_exe_lower),
                browser_family_tag(aumid_lower),
            ) {
                (Some(wf), Some(af)) => wf == af,
                _ => false,
            }
        };
        if !same_browser {
            continue;
        }
        if let Some(yt_page) = extract_youtube_page_title(&raw_title) {
            if titles_match_normalized(&yt_page, expected_title) {
                return Some(hwnd);
            }
            if fallback_any_yt.is_none() {
                fallback_any_yt = Some(hwnd);
            }
        }
    }
    fallback_any_yt
}

fn is_generic_path_segment(seg: &str) -> bool {
    matches!(
        seg,
        "" | "c:"
            | "d:"
            | "e:"
            | "f:"
            | "users"
            | "appdata"
            | "local"
            | "roaming"
            | "programs"
            | "program files"
            | "program files (x86)"
            | "programdata"
            | "application"
            | "applications"
            | "app"
            | "bin"
            | "win32"
            | "win64"
            | "x64"
            | "x86"
            | "amd64"
            | "arm64"
            | "windows"
            | "system32"
            | "common files"
            | "microsoft"
            | "desktop"
            | "downloads"
            | "temp"
            | "tmp"
            | "portable"
            | "release"
            | "debug"
            | "dist"
            | "build"
            | "resources"
            | "current"
            | "runtime"
            | "packages"
            | "exe"
    )
}

fn resolve_aumid_alias(aumid_lower: &str) -> Option<&'static str> {
    if aumid_lower.contains("spotify") {
        Some("spotify")
    } else if aumid_lower.contains("msedge") || aumid_lower.contains("microsoftedge") {
        Some("msedge")
    } else if aumid_lower.contains("firefox")
        || aumid_lower.contains("mozilla")
        || aumid_lower == "308046b0af4a39cb"
    {
        Some("firefox")
    } else if aumid_lower.contains("brave") {
        Some("brave")
    } else if aumid_lower.contains("opera") {
        Some("opera")
    } else if aumid_lower.contains("vivaldi") {
        Some("vivaldi")
    } else if aumid_lower.contains("zen") {
        Some("zen")
    } else if aumid_lower.contains("waterfox") {
        Some("waterfox")
    } else if aumid_lower.contains("librewolf") {
        Some("librewolf")
    } else if aumid_lower.contains("floorp") {
        Some("floorp")
    } else if aumid_lower.contains("arc") {
        Some("arc")
    } else if aumid_lower.contains("vlc") {
        Some("vlc")
    } else if aumid_lower.contains("applemusic") {
        Some("applemusic")
    } else if aumid_lower.contains("zunemusic") || aumid_lower.contains("mediaplayer") {
        Some("microsoft.media.player")
    } else if aumid_lower.contains("tidal") {
        Some("tidal")
    } else if aumid_lower.contains("discord") {
        Some("discord")
    } else if aumid_lower.contains("musicbee") {
        Some("musicbee")
    } else if aumid_lower.contains("foobar") {
        Some("foobar2000")
    } else {
        None
    }
}

fn can_fallback_pair(aumid_lower: &str, group: &WasapiGroup) -> bool {
    // Never steal a dedicated WASAPI-only media player (VLC, mpv, MPC-HC, etc.)
    if is_known_media_player_stem(&group.stem) {
        return false;
    }

    // Known app aliases must never bind to an unrelated process whose stem doesn't match
    if let Some(alias) = resolve_aumid_alias(aumid_lower) {
        if group.stem != alias && !group.stem.contains(alias) && !alias.contains(&group.stem) {
            return false;
        }
    }

    // A recognized browser AUMID (e.g. Helium, Chrome, Firefox) must never bind to a non-browser app (e.g. cs2.exe)
    let aumid_is_browser = is_browser_session(aumid_lower, None, None);
    let group_is_browser = is_browser_session("", Some(&group.exe_path), Some(&group.stem));
    if aumid_is_browser && !group_is_browser {
        return false;
    }

    // Never cross-pair two different known browser families (e.g. Helium vs Google Chrome)
    if let (Some(af), Some(gf)) = (
        browser_family_tag(aumid_lower),
        browser_family_tag(&group.path_lower),
    ) {
        if af != gf {
            return false;
        }
    }

    true
}

fn select_fallback_pairing_aumid(
    unmatched_playing_aumids: &[&str],
    group: &WasapiGroup,
) -> Option<String> {
    let unique: HashSet<&str> = unmatched_playing_aumids.iter().copied().collect();
    if unique.len() != 1 {
        return None;
    }
    let owner_aumid = *unique.iter().next()?;
    if !can_fallback_pair(owner_aumid, group) {
        return None;
    }
    Some(owner_aumid.to_string())
}

fn find_matching_wasapi_group(
    aumid_lower: &str,
    groups: &[WasapiGroup],
    used_owners: &HashMap<String, String>,
    cached_group_key: Option<&str>,
) -> Option<usize> {
    let aumid_stem = Path::new(aumid_lower)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or(aumid_lower);
    let aumid_tokens: Vec<&str> = aumid_lower
        .split(|c: char| !c.is_alphanumeric())
        .filter(|t| t.len() >= 3 && !is_generic_path_segment(t))
        .collect();

    let alias_stem = resolve_aumid_alias(aumid_lower);

    let mut best: Option<(usize, i32)> = None;

    for (idx, g) in groups.iter().enumerate() {
        if let Some(owner) = used_owners.get(&g.group_key) {
            if owner != aumid_lower {
                continue;
            }
        }
        let path_lower = g.path_lower.as_str();
        let mut score = 0;

        // 0. Persistent cached pairing from an earlier poll (keeps opaque/hash-AUMID forks paired
        // across pauses, while staying strictly below deterministic matches >= 150 so real matches always win)
        if cached_group_key == Some(g.group_key.as_str()) && can_fallback_pair(aumid_lower, g) {
            score = score.max(120);
        }

        // 1. Exact directory/segment match in full exe path (handles Chromium forks like Helium, Thorium, etc.!)
        for tok in &aumid_tokens {
            for seg in path_lower
                .split(['\\', '/'])
                .filter(|s| !is_generic_path_segment(s))
            {
                if seg == *tok {
                    score = score.max(300);
                } else if tok.len() >= 4
                    && (seg.contains(tok) || (seg.len() >= 4 && tok.contains(seg)))
                {
                    score = score.max(220);
                }
            }
        }

        // 2. Match against WASAPI session identifier (often contains the exact AUMID or full exe path)
        if g.session_ids_lower
            .iter()
            .any(|sid| sid.contains(aumid_lower))
        {
            score = score.max(260);
        }

        // 3. Direct executable stem match (guarding chrome.exe so Chromium forks don't steal Google Chrome)
        if g.stem == aumid_stem {
            if g.stem == "chrome" {
                if path_lower.contains("\\google\\chrome\\") || path_lower.is_empty() {
                    score = score.max(240);
                } else {
                    score = score.max(80);
                }
            } else {
                score = score.max(240);
            }
        }

        // 3b. Chromium-branded AUMIDs prefer non-Google Chromium forks (e.g. Helium) over Google Chrome
        if aumid_lower.contains("chromium") && (g.stem == "chrome" || g.stem == "chromium") {
            if path_lower.contains("\\google\\chrome\\") {
                score = score.max(100);
            } else {
                score = score.max(160);
            }
        }

        // 4. Known AUMID aliases
        if let Some(alias) = alias_stem {
            if g.stem == alias || g.stem.contains(alias) || alias.contains(&g.stem) {
                score = score.max(200);
            }
        }

        // 5. Token substring match against WASAPI stem
        for tok in &aumid_tokens {
            if tok.len() >= 4
                && g.stem.len() >= 3
                && (g.stem.contains(tok) || tok.contains(&g.stem))
            {
                score = score.max(150);
            }
        }

        // Tie-breaker: prefer active/sounding sessions
        if score > 0 {
            if g.peak > 0.001 {
                score += 15;
            } else if g.is_active {
                score += 5;
            }
            if best.map(|(_, bs)| score > bs).unwrap_or(true) {
                best = Some((idx, score));
            }
        }
    }

    best.map(|(idx, _)| idx)
}

const TECHNICAL_SUFFIXES: &[&str] = &[
    "shell", "ng", "gui", "bin", "cli", "win64", "win32", "win", "x64", "x86", "amd64", "arm64",
    "desktop", "client", "app", "helper", "service", "runtime", "host", "wrapper", "launcher",
    "electron", "webview",
];

fn strip_technical_suffixes(stem: &str) -> &str {
    let mut current = stem.trim();
    loop {
        let mut stripped_any = false;
        for sfx in TECHNICAL_SUFFIXES {
            if let Some(without_sfx) = strip_suffix_ignore_case(current, sfx) {
                if let Some(before_sep) = without_sfx
                    .strip_suffix('-')
                    .or_else(|| without_sfx.strip_suffix('_'))
                {
                    if before_sep.len() >= 2 {
                        current = before_sep;
                        stripped_any = true;
                        break;
                    }
                }
            }
        }
        if !stripped_any {
            break;
        }
    }
    current
}

fn has_technical_suffix(name: &str) -> bool {
    let trimmed = name.trim();
    if trimmed.is_empty() {
        return false;
    }
    strip_technical_suffixes(trimmed).len() < trimmed.len()
}

fn strip_trailing_version(name: &str) -> &str {
    let t = name.trim();
    if let Some(pos) = t.rfind(['-', '_', ' ']) {
        let suffix = t[pos + 1..].trim_start_matches(['v', 'V']);
        if !suffix.is_empty()
            && suffix.chars().all(|c| c.is_ascii_digit() || c == '.')
            && suffix.chars().any(|c| c.is_ascii_digit())
            && pos >= 2
        {
            return t[..pos].trim();
        }
    }
    t
}

fn is_non_google_chrome_fork(exe_path: Option<&str>, stem: Option<&str>) -> bool {
    let Some(s) = stem else {
        return false;
    };
    if !s.eq_ignore_ascii_case("chrome") {
        return false;
    }
    let Some(p) = exe_path else {
        return false;
    };
    !p.is_empty() && !p.to_lowercase().contains("\\google\\chrome\\")
}

fn is_generic_host_stem(stem: Option<&str>) -> bool {
    let Some(s) = stem else {
        return false;
    };
    matches!(
        s.to_lowercase().as_str(),
        "electron" | "nw" | "nwjs" | "app" | "main" | "launcher" | "shell" | "runner" | "player"
    )
}

fn is_generic_os_or_runtime_name(name: &str) -> bool {
    let low = name.trim().to_lowercase();
    if low.is_empty() || low.len() > 64 || low.starts_with("todo:") || low.contains("\\") {
        return true;
    }
    if low.contains("operating system") || low.contains("sistema operativo") {
        return true;
    }
    matches!(
        low.as_str(),
        "electron"
            | "nw.js"
            | "nwjs"
            | "qt"
            | "libmpv"
            | "libvlc"
            | "audio"
            | "sound"
            | "application"
            | "executable"
            | "host"
            | "webview2"
            | "msedgewebview2"
            | "microsoft edge webview2"
    )
}

fn is_generic_chromium_brand(name: &str) -> bool {
    matches!(
        name.trim().to_lowercase().as_str(),
        "chromium" | "google chrome" | "chrome"
    )
}

fn clean_candidate_app_name(
    raw: &str,
    stem: Option<&str>,
    is_chrome_fork: bool,
) -> Option<String> {
    let mut s = raw.trim().to_string();
    if s.is_empty() || s.starts_with('@') || s.contains("%SystemRoot%") {
        return None;
    }
    // Strip trailing ".exe" if a metadata field echoed the executable filename
    if strip_suffix_ignore_case(&s, ".exe").is_some() {
        return None;
    }
    // Strip trailing library/version parentheticals like "VLC media player (LibVLC 3.0.24)"
    if let Some(open) = s.rfind(" (") {
        if s.ends_with(')') && open >= 2 {
            s = s[..open].trim().to_string();
        }
    }
    if is_generic_os_or_runtime_name(&s) {
        return None;
    }
    if is_chrome_fork && is_generic_chromium_brand(&s) {
        return None;
    }
    // Reject if the metadata merely echoed a technical executable stem like "stremio-ng-shell"
    if has_technical_suffix(&s) {
        if let Some(st) = stem {
            if s.eq_ignore_ascii_case(st) {
                return None;
            }
        }
        // Also reject raw lowercase hyphenated technical names like "stremio-shell-ng"
        if !s.contains(' ') && s.chars().all(|c| !c.is_uppercase()) {
            return None;
        }
    }
    Some(s)
}

fn resolve_aumid_display_name(aumid: &str) -> Option<String> {
    if aumid.is_empty() {
        return None;
    }
    let parsing_name = to_wide_null(&format!("shell:AppsFolder\\{}", aumid));
    unsafe {
        let item: IShellItem =
            SHCreateItemFromParsingName(PCWSTR(parsing_name.as_ptr()), None).ok()?;
        let pwstr = item.GetDisplayName(SIGDN_NORMALDISPLAY).ok()?;
        let name = take_cotaskmem_string(pwstr);
        let trimmed = name.trim();
        if trimmed.is_empty() || trimmed.eq_ignore_ascii_case(aumid) || trimmed.contains('!') {
            None
        } else {
            Some(trimmed.to_string())
        }
    }
}

fn query_pe_version_string(buf: &[u8], lang: u16, cp: u16, field: &str) -> Option<String> {
    let sub = to_wide_null(&format!("\\StringFileInfo\\{:04x}{:04x}\\{}", lang, cp, field));
    let mut ptr: *mut std::ffi::c_void = std::ptr::null_mut();
    let mut len: u32 = 0;
    unsafe {
        let ok = VerQueryValueW(
            buf.as_ptr() as *const std::ffi::c_void,
            PCWSTR(sub.as_ptr()),
            &mut ptr,
            &mut len,
        )
        .as_bool();
        if !ok || ptr.is_null() || len == 0 {
            return None;
        }
        let slice = std::slice::from_raw_parts(ptr as *const u16, len as usize);
        let end = slice.iter().position(|&c| c == 0).unwrap_or(slice.len());
        let text = String::from_utf16_lossy(&slice[..end]).trim().to_string();
        if text.is_empty() {
            None
        } else {
            Some(text)
        }
    }
}

fn read_pe_version_strings(exe_path: &str) -> (Option<String>, Option<String>) {
    if exe_path.is_empty() || exe_path.starts_with("\\Device\\") {
        return (None, None);
    }
    let wide = to_wide_null(exe_path);
    let mut handle = 0u32;
    let size = unsafe { GetFileVersionInfoSizeW(PCWSTR(wide.as_ptr()), Some(&mut handle)) };
    if size == 0 || size > 4 * 1024 * 1024 {
        return (None, None);
    }

    let mut buf = vec![0u8; size as usize];
    if unsafe {
        GetFileVersionInfoW(
            PCWSTR(wide.as_ptr()),
            0,
            size,
            buf.as_mut_ptr() as *mut std::ffi::c_void,
        )
    }
    .is_err()
    {
        return (None, None);
    }

    let mut translations: Vec<(u16, u16)> = Vec::new();
    let mut trans_ptr: *mut std::ffi::c_void = std::ptr::null_mut();
    let mut trans_len: u32 = 0;
    unsafe {
        if VerQueryValueW(
            buf.as_ptr() as *const std::ffi::c_void,
            w!("\\VarFileInfo\\Translation"),
            &mut trans_ptr,
            &mut trans_len,
        )
        .as_bool()
            && !trans_ptr.is_null()
            && trans_len >= 4
        {
            let count = (trans_len as usize / 4).min(8);
            let pairs = std::slice::from_raw_parts(trans_ptr as *const u16, count * 2);
            for &[lang, cp] in pairs.as_chunks::<2>().0 {
                translations.push((lang, cp));
            }
        }
    }
    for fallback in [(0x0409u16, 0x04B0u16), (0x0409, 0x04E4), (0x0000, 0x04B0)] {
        if !translations.contains(&fallback) {
            translations.push(fallback);
        }
    }

    let mut product_name = None;
    let mut file_desc = None;
    for (lang, cp) in translations {
        if product_name.is_none() {
            product_name = query_pe_version_string(&buf, lang, cp, "ProductName");
        }
        if file_desc.is_none() {
            file_desc = query_pe_version_string(&buf, lang, cp, "FileDescription");
        }
        if product_name.is_some() && file_desc.is_some() {
            break;
        }
    }
    (product_name, file_desc)
}

fn read_muicache_app_name(exe_path: &str) -> Option<String> {
    if exe_path.is_empty() || exe_path.starts_with("\\Device\\") {
        return None;
    }
    let val_name = to_wide_null(&format!("{}.FriendlyAppName", exe_path));
    let mut buf = [0u16; 260];
    let mut bytes = (buf.len() * std::mem::size_of::<u16>()) as u32;
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            w!("Software\\Classes\\Local Settings\\Software\\Microsoft\\Windows\\Shell\\MuiCache"),
            PCWSTR(val_name.as_ptr()),
            RRF_RT_REG_SZ,
            None,
            Some(buf.as_mut_ptr() as *mut std::ffi::c_void),
            Some(&mut bytes),
        )
    };
    if status.is_err() || bytes < 2 {
        return None;
    }
    let chars = (bytes as usize / 2).min(buf.len());
    let end = buf[..chars].iter().position(|&c| c == 0).unwrap_or(chars);
    let text = String::from_utf16_lossy(&buf[..end]).trim().to_string();
    if text.is_empty() {
        None
    } else {
        Some(text)
    }
}

fn pick_best_pe_name(
    product_name: Option<&str>,
    file_desc: Option<&str>,
    stem: Option<&str>,
    is_chrome_fork: bool,
) -> Option<String> {
    let prod = product_name.and_then(|p| clean_candidate_app_name(p, stem, is_chrome_fork));
    let desc = file_desc.and_then(|d| clean_candidate_app_name(d, stem, is_chrome_fork));

    match (prod, desc) {
        (Some(p), Some(d)) => {
            let p_low = p.to_lowercase();
            let d_low = d.to_lowercase();
            if d_low.contains(&p_low) {
                Some(p)
            } else if p_low.contains(&d_low) {
                Some(d)
            } else if p.len() <= 32 {
                Some(p)
            } else {
                Some(d)
            }
        }
        (Some(p), None) => Some(p),
        (None, Some(d)) => Some(d),
        (None, None) => None,
    }
}

fn leading_stem_token(stem: &str) -> String {
    let cleaned = strip_technical_suffixes(stem);
    cleaned
        .split(|c: char| !c.is_alphanumeric())
        .find(|t| t.len() >= 3)
        .unwrap_or(cleaned)
        .to_lowercase()
}

fn extract_brand_from_exe_path(
    exe_path: &str,
    stem: Option<&str>,
    is_chrome_fork: bool,
) -> Option<String> {
    let parts: Vec<&str> = exe_path.split(['\\', '/']).collect();
    if parts.len() < 2 {
        return None;
    }
    let stem_tok = stem.map(leading_stem_token).unwrap_or_default();
    let stem_low = stem.unwrap_or("").to_lowercase();
    let allow_any_parent = is_chrome_fork || is_generic_host_stem(stem);

    for &seg in parts[..parts.len() - 1].iter().rev() {
        let low = seg.to_lowercase();
        if is_generic_path_segment(&low) || (is_chrome_fork && (low == "google" || low == "chrome"))
        {
            continue;
        }
        let cleaned = strip_trailing_version(seg);
        if cleaned.len() < 2 {
            continue;
        }
        if allow_any_parent {
            return Some(cleaned.to_string());
        }
        let cleaned_alnum: String = cleaned
            .chars()
            .filter(|c| c.is_alphanumeric())
            .flat_map(|c| c.to_lowercase())
            .collect();
        if cleaned_alnum.len() >= 3
            && !stem_tok.is_empty()
            && (cleaned_alnum == stem_tok
                || stem_low.starts_with(&cleaned_alnum)
                || cleaned_alnum.starts_with(&stem_tok))
        {
            return Some(cleaned.to_string());
        }
    }
    None
}

fn extract_brand_from_window_title(window_title: &str, stem: Option<&str>) -> Option<String> {
    let stem_tok = stem.map(leading_stem_token)?;
    if stem_tok.len() < 3 {
        return None;
    }
    let trimmed = window_title.trim();
    if trimmed.is_empty() {
        return None;
    }

    let mut candidates: Vec<&str> = Vec::new();
    for sep in TITLE_SEPARATORS {
        if let Some((first, _)) = trimmed.split_once(sep) {
            candidates.push(first.trim());
        }
        if let Some((_, last)) = trimmed.rsplit_once(sep) {
            candidates.push(last.trim());
        }
    }
    candidates.push(trimmed);

    for cand in candidates {
        if cand.len() < 2 || cand.len() > 36 {
            continue;
        }
        let norm: String = cand
            .chars()
            .filter(|c| c.is_alphanumeric())
            .flat_map(|c| c.to_lowercase())
            .collect();
        if norm == stem_tok {
            return Some(cand.to_string());
        }
    }
    None
}

fn capitalize_first(s: &str) -> String {
    let mut chars = s.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
        None => "Audio".to_string(),
    }
}

fn resolve_app_name(
    ws: &mut WorkerState,
    aumid: Option<&str>,
    exe_path: Option<&str>,
    wasapi_stem: Option<&str>,
    wasapi_display_name: Option<&str>,
    window_title: Option<&str>,
    pids_for_lazy_win_lookup: Option<&[u32]>,
) -> String {
    let is_chrome_fork = is_non_google_chrome_fork(exe_path, wasapi_stem);

    // 1. Windows Shell AppsFolder display name (canonical for Store/MSIX & registered AUMIDs)
    if let Some(id) = aumid.filter(|s| !s.is_empty()) {
        let cache_key = id.to_lowercase();
        if ws.aumid_name_cache.len() > 128 && !ws.aumid_name_cache.contains_key(&cache_key) {
            ws.aumid_name_cache.clear();
        }
        let cached = ws
            .aumid_name_cache
            .entry(cache_key)
            .or_insert_with(|| resolve_aumid_display_name(id))
            .clone();
        if let Some(raw) = cached {
            if let Some(clean) = clean_candidate_app_name(&raw, wasapi_stem, is_chrome_fork) {
                return clean;
            }
        }
    }

    // 2. Executable PE VS_VERSION_INFO (ProductName / FileDescription) + Windows MuiCache
    if let Some(path) = exe_path.filter(|s| !s.is_empty()) {
        let cache_key = path.to_lowercase();
        if ws.exe_meta_cache.len() > 128 && !ws.exe_meta_cache.contains_key(&cache_key) {
            ws.exe_meta_cache.clear();
        }
        let cached = ws
            .exe_meta_cache
            .entry(cache_key)
            .or_insert_with(|| {
                let (prod, desc) = read_pe_version_strings(path);
                pick_best_pe_name(
                    prod.as_deref(),
                    desc.as_deref(),
                    wasapi_stem,
                    is_chrome_fork,
                )
                .or_else(|| {
                    read_muicache_app_name(path)
                        .and_then(|m| clean_candidate_app_name(&m, wasapi_stem, is_chrome_fork))
                })
            })
            .clone();
        if let Some(name) = cached {
            return name;
        }
    }

    // 3. WASAPI session display name (if clean & non-technical)
    if let Some(dn) = wasapi_display_name.filter(|s| !s.is_empty()) {
        if let Some(clean) = clean_candidate_app_name(dn, wasapi_stem, is_chrome_fork) {
            return clean;
        }
    }

    // 4. Parent install folder matching the app stem (or fork brand for Chromium forks)
    if let Some(path) = exe_path.filter(|s| !s.is_empty()) {
        if let Some(brand) = extract_brand_from_exe_path(path, wasapi_stem, is_chrome_fork) {
            return brand;
        }
    }

    // 5. Main window title segment matching the app stem (lazy lookup if needed)
    let lazy_title = if window_title.is_none() {
        pids_for_lazy_win_lookup
            .and_then(find_main_window_for_pids)
            .map(|(_, t)| t)
    } else {
        None
    };
    if let Some(wt) = window_title.or(lazy_title.as_deref()) {
        if let Some(brand) = extract_brand_from_window_title(wt, wasapi_stem) {
            return brand;
        }
    }

    // 6. Clean fallback from stem / AUMID, stripping technical suffixes (-shell, -ng, -win64, etc.)
    let raw = if let Some(stem) = wasapi_stem.filter(|s| !s.is_empty()) {
        stem.to_string()
    } else if let Some(id) = aumid.filter(|s| !s.is_empty()) {
        let after_bang = id.rsplit('!').next().unwrap_or(id);
        let without_exe = after_bang
            .strip_suffix(".exe")
            .or_else(|| after_bang.strip_suffix(".EXE"))
            .unwrap_or(after_bang);
        without_exe
            .rsplit('\\')
            .next()
            .unwrap_or(without_exe)
            .to_string()
    } else {
        String::new()
    };

    let cleaned = strip_technical_suffixes(&raw);
    capitalize_first(cleaned)
}

fn take_cotaskmem_string(pwstr: PWSTR) -> String {
    if pwstr.is_null() {
        return String::new();
    }
    unsafe {
        let s = pwstr.to_string().unwrap_or_default();
        CoTaskMemFree(Some(pwstr.0 as *const std::ffi::c_void));
        s
    }
}

fn process_exe_path(pid: u32) -> Option<String> {
    if pid == 0 {
        return None;
    }
    unsafe {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut buf = [0u16; 1024];
        let mut len = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(
            handle,
            PROCESS_NAME_WIN32,
            PWSTR(buf.as_mut_ptr()),
            &mut len,
        )
        .is_ok();
        let _ = CloseHandle(handle);
        if !ok || len == 0 {
            return None;
        }
        Some(String::from_utf16_lossy(&buf[..len as usize]))
    }
}

fn build_nt_device_drive_map() -> Vec<(String, String)> {
    let mut map = Vec::new();
    let mut drives_buf = [0u16; 256];
    let len = unsafe { GetLogicalDriveStringsW(Some(&mut drives_buf)) } as usize;
    if len == 0 || len > drives_buf.len() {
        return map;
    }

    let mut target_buf = [0u16; 512];
    for entry in drives_buf[..len].split(|&c| c == 0) {
        if entry.len() < 2 {
            continue;
        }
        // QueryDosDeviceW expects "C:" (without trailing backslash)
        let drive_colon = [entry[0], entry[1], 0];
        let written =
            unsafe { QueryDosDeviceW(PCWSTR(drive_colon.as_ptr()), Some(&mut target_buf)) }
                as usize;
        if written == 0 {
            continue;
        }
        let end = target_buf[..written.min(target_buf.len())]
            .iter()
            .position(|&c| c == 0)
            .unwrap_or(written.min(target_buf.len()));
        if end == 0 {
            continue;
        }
        let mut nt_prefix = String::from_utf16_lossy(&target_buf[..end]).to_lowercase();
        if !nt_prefix.ends_with('\\') {
            nt_prefix.push('\\');
        }
        let drive_prefix = format!("{}\\", String::from_utf16_lossy(&entry[..2]));
        map.push((nt_prefix, drive_prefix));
    }
    map
}

fn normalize_nt_device_path(path: &str, nt_device_map: &[(String, String)]) -> String {
    if !path.starts_with('\\') {
        return path.to_string();
    }
    let path_lower = path.to_lowercase();
    for (nt_prefix, drive_prefix) in nt_device_map {
        if path_lower.starts_with(nt_prefix) {
            if let Some(rest) = path.get(nt_prefix.len()..) {
                return format!("{}{}", drive_prefix, rest);
            }
        }
    }
    path.to_string()
}

fn extract_path_from_session_id(session_id: &str) -> Option<String> {
    // Typical format: "{0.0.0.00000000}.{guid}|\Device\HarddiskVolume3\...\chrome.exe%b{...}"
    let after_pipe = session_id.split('|').nth(1)?;
    let before_pct = after_pipe.split('%').next()?;
    if before_pct.is_empty() {
        None
    } else {
        Some(before_pct.to_string())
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

fn for_each_wasapi_session<F>(ws: &mut WorkerState, mut f: F)
where
    F: FnMut(WasapiSessionEntry),
{
    let Some(mgr) = ws.session_manager() else {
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

        let Some((group_key, exe_path, stem)) = ws.resolve_session_identity(pid, &session_id) else {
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

fn enumerate_wasapi_groups(ws: &mut WorkerState) -> Vec<WasapiGroup> {
    let mut map: HashMap<String, WasapiGroup> = HashMap::new();
    let mut seen_pids: HashSet<u32> = HashSet::new();

    for_each_wasapi_session(ws, |s| unsafe {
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

    // Evict PIDs whose audio sessions disappeared so recycled PIDs never linger
    ws.pid_exe_cache.retain(|pid, _| seen_pids.contains(pid));

    map.into_values().collect()
}

fn is_known_media_player_stem(stem: &str) -> bool {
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

fn clean_media_window_title(raw_title: &str, stem: &str, app_name: &str) -> Option<String> {
    let mut t = raw_title.trim();
    if t.is_empty() {
        return None;
    }

    // Dynamically strip " - <app_name>" / " — <app_name>" / " | <app_name>" suffixes and "<app_name> - " prefixes
    if !app_name.is_empty() {
        if let Some(before_app) = strip_suffix_ignore_case(t, app_name) {
            for sep in TITLE_SEPARATORS {
                if let Some(stripped) = before_app.strip_suffix(sep) {
                    t = stripped.trim();
                    break;
                }
            }
        } else if let Some(after_app) = strip_prefix_ignore_case(t, app_name) {
            for sep in TITLE_SEPARATORS {
                if let Some(stripped) = after_app.strip_prefix(sep) {
                    let candidate = stripped.trim();
                    if !candidate.is_empty() {
                        t = candidate;
                        break;
                    }
                }
            }
        }
    }

    // Strip common player suffixes (localized Spanish & English)
    const SUFFIXES: &[&str] = &[
        " - Reproductor multimedia VLC",
        " - VLC media player",
        " - VLC",
        " - Media Player Classic Home Cinema",
        " - MPC-HC",
        " - MPC-BE",
        " - PotPlayer",
        " - mpv",
        " - foobar2000",
        " - MusicBee",
        " - Windows Media Player",
        " - Reproductor de Windows Media",
    ];
    for sfx in SUFFIXES {
        if let Some(stripped) = strip_suffix_ignore_case(t, sfx) {
            t = stripped.trim();
            break;
        }
    }

    // If only the bare app name remains (e.g. VLC with nothing loaded), treat as no media title
    let low = t.to_lowercase();
    if low.is_empty()
        || low == "reproductor multimedia vlc"
        || low == "vlc media player"
        || low == "vlc"
        || low == app_name.to_lowercase()
        || low == stem
    {
        return None;
    }

    Some(t.to_string())
}

fn strip_prefix_ignore_case<'a>(s: &'a str, prefix: &str) -> Option<&'a str> {
    if s.len() < prefix.len() || !s.is_char_boundary(prefix.len()) {
        return None;
    }
    let (head, tail) = s.split_at(prefix.len());
    if head.eq_ignore_ascii_case(prefix) {
        Some(tail)
    } else {
        None
    }
}

fn strip_suffix_ignore_case<'a>(s: &'a str, suffix: &str) -> Option<&'a str> {
    if s.len() < suffix.len() {
        return None;
    }
    let split_idx = s.len() - suffix.len();
    if !s.is_char_boundary(split_idx) {
        return None;
    }
    let (head, tail) = s.split_at(split_idx);
    if tail.eq_ignore_ascii_case(suffix) {
        Some(head)
    } else {
        None
    }
}

struct WindowBatchCtx<'a> {
    pids: &'a HashSet<u32>,
    best_by_pid: HashMap<u32, (isize, String, i32)>,
}

fn collect_main_windows_for_pids(pids: &HashSet<u32>) -> HashMap<u32, (isize, String, i32)> {
    if pids.is_empty() {
        return HashMap::new();
    }
    let mut ctx = WindowBatchCtx {
        pids,
        best_by_pid: HashMap::new(),
    };
    unsafe {
        let _ = EnumWindows(
            Some(enum_windows_batch_cb),
            LPARAM(&mut ctx as *mut WindowBatchCtx as isize),
        );
    }
    ctx.best_by_pid
}

fn best_window_from_map<'a>(
    pids: &[u32],
    win_map: &'a HashMap<u32, (isize, String, i32)>,
) -> Option<(isize, &'a str)> {
    pids.iter()
        .filter_map(|pid| win_map.get(pid))
        .max_by_key(|(_, _, score)| *score)
        .map(|(h, title, _)| (*h, title.as_str()))
}

fn find_main_window_for_pids(pids: &[u32]) -> Option<(isize, String)> {
    if pids.is_empty() {
        return None;
    }
    let pid_set: HashSet<u32> = pids.iter().copied().collect();
    let map = collect_main_windows_for_pids(&pid_set);
    best_window_from_map(pids, &map).map(|(h, t)| (h, t.to_string()))
}

unsafe extern "system" fn enum_windows_batch_cb(hwnd: HWND, lparam: LPARAM) -> BOOL {
    let ctx = &mut *(lparam.0 as *mut WindowBatchCtx);
    let mut pid = 0u32;
    let _ = GetWindowThreadProcessId(hwnd, Some(&mut pid));
    if pid == 0 || !ctx.pids.contains(&pid) {
        return BOOL(1);
    }
    if !IsWindowVisible(hwnd).as_bool() {
        return BOOL(1);
    }
    let is_unowned = GetWindow(hwnd, GW_OWNER)
        .map(|owner| owner.is_invalid())
        .unwrap_or(true);
    let len = GetWindowTextLengthW(hwnd);
    if len <= 0 {
        return BOOL(1);
    }
    let mut buf = vec![0u16; (len + 1) as usize];
    let copied = GetWindowTextW(hwnd, &mut buf);
    if copied <= 0 {
        return BOOL(1);
    }
    let title = String::from_utf16_lossy(&buf[..copied as usize]);
    if title.trim().is_empty() {
        return BOOL(1);
    }

    // Prefer top-level unowned main windows with longer informative titles
    let score = if is_unowned { 1000 } else { 100 } + (title.len().min(300) as i32);

    let replace = ctx
        .best_by_pid
        .get(&pid)
        .map(|(_, _, prev_score)| score > *prev_score)
        .unwrap_or(true);
    if replace {
        ctx.best_by_pid.insert(pid, (hwnd.0 as isize, title, score));
    }
    BOOL(1)
}

fn update_wasapi_volume(
    ws: &mut WorkerState,
    target_key: &str,
    volume: Option<f32>,
    mute: Option<bool>,
) -> bool {
    let mut updated = false;
    for_each_wasapi_session(ws, |s| unsafe {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_stremio_without_hardcoding() {
        // 1. PE metadata says "Stremio"
        assert_eq!(
            pick_best_pe_name(
                Some("Stremio"),
                Some("Stremio Shell"),
                Some("stremio-ng-shell"),
                false,
            ),
            Some("Stremio".to_string())
        );

        // 2. PE ProductName echoes raw technical stem, FileDescription has clean name
        assert_eq!(
            pick_best_pe_name(
                Some("stremio-ng-shell"),
                Some("Stremio"),
                Some("stremio-ng-shell"),
                false,
            ),
            Some("Stremio".to_string())
        );

        // 3. PE metadata missing or raw technical stem -> parent install folder
        assert_eq!(
            extract_brand_from_exe_path(
                r"C:\Users\Leandro\AppData\Local\Programs\LNV\Stremio-5\stremio-ng-shell.exe",
                Some("stremio-ng-shell"),
                false,
            ),
            Some("Stremio".to_string())
        );

        // 4. Window title fallback
        assert_eq!(
            extract_brand_from_window_title("Stremio - Freedom to Stream", Some("stremio-ng-shell")),
            Some("Stremio".to_string())
        );

        // 5. Stem suffix cleanup fallback
        assert_eq!(
            capitalize_first(strip_technical_suffixes("stremio-ng-shell")),
            "Stremio"
        );
        assert_eq!(
            capitalize_first(strip_technical_suffixes("stremio-shell-ng")),
            "Stremio"
        );
    }

    #[test]
    fn handles_os_generic_and_chromium_forks() {
        // Windows built-in app with generic OS ProductName
        assert_eq!(
            pick_best_pe_name(
                Some("Microsoft® Windows® Operating System"),
                Some("Windows Media Player"),
                Some("wmplayer"),
                false,
            ),
            Some("Windows Media Player".to_string())
        );

        // Chromium fork whose PE still reports "Chromium"
        let helium_path = r"C:\Users\Leandro\AppData\Local\imput\Helium\Application\chrome.exe";
        let is_fork = is_non_google_chrome_fork(Some(helium_path), Some("chrome"));
        assert!(is_fork);
        assert_eq!(
            pick_best_pe_name(Some("Chromium"), Some("Chromium"), Some("chrome"), is_fork),
            None
        );
        assert_eq!(
            extract_brand_from_exe_path(helium_path, Some("chrome"), is_fork),
            Some("Helium".to_string())
        );
    }

    #[test]
    fn cleans_dynamic_window_titles() {
        assert_eq!(
            clean_media_window_title(
                "Breaking.Bad.S01E01.1080p.WEB-DL.mkv - Stremio",
                "stremio-ng-shell",
                "Stremio",
            ),
            Some("Breaking.Bad.S01E01.1080p.WEB-DL.mkv".to_string())
        );
        assert_eq!(
            clean_media_window_title("Stremio - Freedom to Stream", "stremio-ng-shell", "Stremio"),
            Some("Freedom to Stream".to_string())
        );
        assert_eq!(
            clean_media_window_title("Stremio", "stremio-ng-shell", "Stremio"),
            None
        );
    }

    #[test]
    fn normalizes_nt_device_paths_for_wasapi_grouping() {
        let map = vec![
            ("\\device\\harddiskvolume3\\".to_string(), "C:\\".to_string()),
            ("\\device\\harddiskvolume30\\".to_string(), "D:\\".to_string()),
        ];
        assert_eq!(
            normalize_nt_device_path(
                r"\Device\HarddiskVolume3\Users\Leandro\AppData\Local\imput\Helium\Application\chrome.exe",
                &map,
            ),
            r"C:\Users\Leandro\AppData\Local\imput\Helium\Application\chrome.exe"
        );
        assert_eq!(
            normalize_nt_device_path(
                r"\Device\HarddiskVolume30\Apps\Helium\chrome.exe",
                &map,
            ),
            r"D:\Apps\Helium\chrome.exe"
        );
        // Already Win32 path stays untouched
        assert_eq!(
            normalize_nt_device_path(r"C:\Program Files\VLC\vlc.exe", &map),
            r"C:\Program Files\VLC\vlc.exe"
        );
    }

    #[test]
    fn guards_only_same_finite_timeline_browser_metadata_overwrites() {
        let prev_end = 240 * 10_000_000i64;
        // Mid-video hover preview overwrote metadata while the exact same timeline continues
        assert!(is_same_finite_timeline_metadata_hijack(
            true,
            true,
            240.0,
            prev_end,
            TimelineSnapshot {
                has_timeline: true,
                position_secs: 45.0,
                duration_secs: 240.0,
                end_ticks: prev_end,
            },
        ));
        // Real new video with different duration is accepted immediately
        assert!(!is_same_finite_timeline_metadata_hijack(
            true,
            true,
            240.0,
            prev_end,
            TimelineSnapshot {
                has_timeline: true,
                position_secs: 0.5,
                duration_secs: 180.0,
                end_ticks: 180 * 10_000_000,
            },
        ));
        // Real restart/new video of same duration starting at 0:00 is accepted immediately
        assert!(!is_same_finite_timeline_metadata_hijack(
            true,
            true,
            240.0,
            prev_end,
            TimelineSnapshot {
                has_timeline: true,
                position_secs: 0.4,
                duration_secs: 240.0,
                end_ticks: prev_end,
            },
        ));
        // Non-browser apps are never guarded
        assert!(!is_same_finite_timeline_metadata_hijack(
            false,
            true,
            240.0,
            prev_end,
            TimelineSnapshot {
                has_timeline: true,
                position_secs: 45.0,
                duration_secs: 240.0,
                end_ticks: prev_end,
            },
        ));
    }

    #[test]
    fn restores_display_metadata_when_timeline_returns_after_hover_preview() {
        let t0 = Instant::now();
        let gotham_end = 29 * 10_000_000i64;
        let baity_end = 1200 * 10_000_000i64;
        let dune_end = 900 * 10_000_000i64;

        let mut entry = SessionThumbState {
            track_key: "Gotham chess farming aura|Ychess|".to_string(),
            title: "Gotham chess farming aura".to_string(),
            artist: "Ychess".to_string(),
            thumb_id: 7,
            thumb_hash: 111,
            bytes: Some(Arc::new(vec![1, 2, 3])),
            has_timeline: true,
            timeline_end_ticks: gotham_end,
            duration_secs: 29.0,
            recent_tracks: Vec::new(),
            gsmtc_corrupted: false,
            ever_had_next_enabled: true,
            silent_while_playing_since: None,
            audible_while_paused_since: None,
            prev_track_hash: 0,
            track_changed_at: t0,
            last_checked_at: t0,
        };

        // 1. User hovers BaityLive -> preview temporarily pushes its own timeline (20:00)
        entry.remember_current_track(t0 + Duration::from_secs(1));
        entry.track_key = "Un streamer copia|BaityLive|".to_string();
        entry.title = "Un streamer copia".to_string();
        entry.artist = "BaityLive".to_string();
        entry.thumb_id = 8;
        entry.thumb_hash = 222;
        entry.timeline_end_ticks = baity_end;
        entry.duration_secs = 1200.0;

        // 2. User hovers a second video (Dune 15:00) before leaving the sidebar
        entry.remember_current_track(t0 + Duration::from_secs(2));
        entry.track_key = "Dune|Channel|".to_string();
        entry.title = "Dune".to_string();
        entry.artist = "Channel".to_string();
        entry.thumb_id = 9;
        entry.thumb_hash = 333;
        entry.timeline_end_ticks = dune_end;
        entry.duration_secs = 900.0;

        // 3. A brand-new track of 29s starting at 0:00 must NOT falsely restore Gotham
        assert!(!entry.try_restore_from_recent_timeline(
            true,
            "Dune|Channel|",
            TimelineSnapshot {
                has_timeline: true,
                position_secs: 0.4,
                duration_secs: 29.0,
                end_ticks: gotham_end,
            },
            t0 + Duration::from_secs(3),
        ));

        // 4. Cursor leaves sidebar -> real video timeline snaps back to 0:13 / 0:29 while
        // GSMTC metadata stays stuck on "Dune" -> restores Gotham title, artist & art!
        assert!(entry.try_restore_from_recent_timeline(
            true,
            "Dune|Channel|",
            TimelineSnapshot {
                has_timeline: true,
                position_secs: 13.0,
                duration_secs: 29.0,
                end_ticks: gotham_end,
            },
            t0 + Duration::from_secs(3),
        ));
        assert_eq!(entry.title, "Gotham chess farming aura");
        assert_eq!(entry.artist, "Ychess");
        assert_eq!(entry.thumb_id, 7);
        assert_eq!(entry.thumb_hash, 111);

        // 5. On the next poll GSMTC still sends "Dune" at 0:14 / 0:29 -> timeline-continuity keeps Gotham!
        assert!(is_same_finite_timeline_metadata_hijack(
            true,
            entry.has_timeline,
            entry.duration_secs,
            entry.timeline_end_ticks,
            TimelineSnapshot {
                has_timeline: true,
                position_secs: 14.0,
                duration_secs: 29.0,
                end_ticks: gotham_end,
            },
        ));
    }

    #[test]
    fn shares_wasapi_group_across_duplicate_aumid_sessions_only() {
        let helium_group = WasapiGroup {
            group_key: r"c:\users\leandro\appdata\local\imput\helium\application\chrome.exe"
                .to_string(),
            exe_path: r"C:\Users\Leandro\AppData\Local\imput\Helium\Application\chrome.exe"
                .to_string(),
            path_lower: r"c:\users\leandro\appdata\local\imput\helium\application\chrome.exe"
                .to_string(),
            stem: "chrome".to_string(),
            display_name: String::new(),
            pids: vec![1234],
            session_ids_lower: Vec::new(),
            volume: 0.8,
            muted: false,
            is_active: true,
            peak: 0.2,
        };
        let groups = [helium_group];
        let mut owners: HashMap<String, String> = HashMap::new();

        // First Chromium/Helium session claims the group
        let idx1 = find_matching_wasapi_group("chromium.helium", &groups, &owners, None);
        assert_eq!(idx1, Some(0));
        owners.insert(groups[0].group_key.clone(), "chromium.helium".to_string());

        // Second session with the SAME AUMID can still share volume control
        let idx2 = find_matching_wasapi_group("chromium.helium", &groups, &owners, None);
        assert_eq!(idx2, Some(0));

        // A DIFFERENT app AUMID cannot steal it
        let idx3 = find_matching_wasapi_group("chrome", &groups, &owners, None);
        assert_eq!(idx3, None);
    }

    #[test]
    fn helium_never_splits_or_hijacks_unrelated_active_wasapi_app() {
        let cs2_group = WasapiGroup {
            group_key: r"c:\program files (x86)\steam\steamapps\common\counter-strike global offensive\game\bin\win64\cs2.exe"
                .to_string(),
            exe_path: r"C:\Program Files (x86)\Steam\steamapps\common\Counter-Strike Global Offensive\game\bin\win64\cs2.exe"
                .to_string(),
            path_lower: r"c:\program files (x86)\steam\steamapps\common\counter-strike global offensive\game\bin\win64\cs2.exe"
                .to_string(),
            stem: "cs2".to_string(),
            display_name: String::new(),
            pids: vec![16256],
            session_ids_lower: Vec::new(),
            volume: 1.0,
            muted: false,
            is_active: true,
            peak: 0.08,
        };
        let helium_group = WasapiGroup {
            group_key: r"c:\users\leandro\appdata\local\imput\helium\application\chrome.exe"
                .to_string(),
            exe_path: r"C:\Users\Leandro\AppData\Local\imput\Helium\Application\chrome.exe"
                .to_string(),
            path_lower: r"c:\users\leandro\appdata\local\imput\helium\application\chrome.exe"
                .to_string(),
            stem: "chrome".to_string(),
            display_name: String::new(),
            pids: vec![15172],
            session_ids_lower: Vec::new(),
            volume: 1.0,
            muted: false,
            is_active: true,
            peak: 0.12,
        };
        let google_chrome_group = WasapiGroup {
            group_key: r"c:\program files\google\chrome\application\chrome.exe".to_string(),
            exe_path: r"C:\Program Files\Google\Chrome\Application\chrome.exe".to_string(),
            path_lower: r"c:\program files\google\chrome\application\chrome.exe".to_string(),
            stem: "chrome".to_string(),
            display_name: String::new(),
            pids: vec![9999],
            session_ids_lower: Vec::new(),
            volume: 1.0,
            muted: false,
            is_active: true,
            peak: 0.05,
        };

        let helium_aumid = "helium.n7x43mgj27uyzibkx56kcbeuom";

        // 1. Paused GSMTC session (empty playing list) must never fallback-pair with cs2.exe
        assert_eq!(select_fallback_pairing_aumid(&[], &cs2_group), None);

        // 2. Even if Helium claims playing, browser AUMID must never fallback-pair with cs2.exe or Google Chrome
        assert_eq!(
            select_fallback_pairing_aumid(&[helium_aumid], &cs2_group),
            None
        );
        assert_eq!(
            select_fallback_pairing_aumid(&[helium_aumid], &google_chrome_group),
            None
        );

        // 3. Even if cache was somehow poisoned with cs2.exe or Google Chrome, Helium's real group always wins
        let groups = [cs2_group, helium_group];
        let owners = HashMap::new();
        assert_eq!(
            find_matching_wasapi_group(
                helium_aumid,
                &groups,
                &owners,
                Some(groups[0].group_key.as_str()),
            ),
            Some(1)
        );

        // 4. Opaque hash-AUMID browser still fallback-pairs when playing and keeps its cached pairing across pauses
        let opaque_aumid = "e7cf176e110c211b";
        assert_eq!(
            select_fallback_pairing_aumid(&[opaque_aumid], &groups[1]),
            Some(opaque_aumid.to_string())
        );
        assert_eq!(
            find_matching_wasapi_group(
                opaque_aumid,
                &groups,
                &owners,
                Some(groups[1].group_key.as_str()),
            ),
            Some(1)
        );
    }

    #[test]
    fn clean_candidate_app_name_handles_utf8_and_emoji_safely() {
        assert_eq!(
            clean_candidate_app_name("Vídeo", Some("video"), false).as_deref(),
            Some("Vídeo")
        );
        assert_eq!(
            clean_candidate_app_name("💩App", Some("app"), false).as_deref(),
            Some("💩App")
        );
        assert_eq!(
            clean_candidate_app_name("Música", Some("musica"), false).as_deref(),
            Some("Música")
        );
        assert_eq!(
            clean_candidate_app_name("Player.EXE", Some("player"), false),
            None
        );
    }

    #[test]
    fn timeline_handles_live_streams_with_negative_or_inverted_bounds() {
        // Exact values reported by Chromium/Helium GSMTC on Twitch livestreams
        let twitch = compute_timeline_from_ticks(
            0,
            -10,
            2_489_017_120,
            134_429_576_624_408_963,
            134_429_576_650_000_000,
            true,
            true,
        );
        assert_eq!(twitch.0, false);
        assert_eq!(twitch.1, false);

        // Inverted bounds (start > end) or zero span
        assert!(!compute_timeline_from_ticks(500, 100, 250, 0, 0, true, true).0);
        assert!(!compute_timeline_from_ticks(100, 100, 100, 0, 0, true, true).0);

        // Infinite-sentinel huge duration (e.g. i64::MAX)
        assert!(!compute_timeline_from_ticks(0, i64::MAX, 50_000_000, 0, 0, true, true).0);

        // Normal finite track with 3s of live playback extrapolation
        let finite = compute_timeline_from_ticks(
            0,
            120 * 10_000_000,
            10 * 10_000_000,
            1_000_000_000,
            1_030_000_000,
            true,
            true,
        );
        assert!(finite.0);
        assert!(finite.1);
        assert!((finite.2 - 13.0).abs() < 0.01);
        assert!((finite.3 - 10.0).abs() < 0.01);
        assert!((finite.4 - 120.0).abs() < 0.01);
    }
}
