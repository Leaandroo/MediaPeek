use std::path::Path;
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};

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

pub(super) fn snapshot_visually_equal(a: &AppSnapshot, b: &AppSnapshot) -> bool {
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
