use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use windows::core::Interface;
use windows::Media::Control::{
    GlobalSystemMediaTransportControlsSession, GlobalSystemMediaTransportControlsSessionManager,
    GlobalSystemMediaTransportControlsSessionMediaProperties,
    GlobalSystemMediaTransportControlsSessionPlaybackStatus,
};
use windows::Storage::Streams::{DataReader, IInputStream};

const RECENT_TRACK_HISTORY_LIMIT: usize = 4;
const RECENT_TRACK_MAX_AGE: Duration = Duration::from_secs(600);

#[derive(Clone, Copy)]
pub(super) enum GsmtcAction {
    PlayPause,
    Previous,
    Next,
}

#[derive(Clone, Copy, Debug)]
pub(super) struct TimelineSnapshot {
    pub(super) has_timeline: bool,
    pub(super) position_secs: f64,
    pub(super) duration_secs: f64,
    pub(super) end_ticks: i64,
}

pub(super) struct MediaPropsResult {
    pub(super) title: String,
    pub(super) artist: String,
    pub(super) thumb_id: u64,
    pub(super) thumb_bytes: Option<Arc<Vec<u8>>>,
    pub(super) metadata_shielded: bool,
    pub(super) invalidate_uia: bool,
}

pub(super) struct GsmtcClient {
    manager: Option<GlobalSystemMediaTransportControlsSessionManager>,
}

impl GsmtcClient {
    pub(super) fn new() -> Self {
        Self { manager: None }
    }

    pub(super) fn ensure_manager(
        &mut self,
    ) -> Option<&GlobalSystemMediaTransportControlsSessionManager> {
        if self.manager.is_none() {
            if let Ok(op) = GlobalSystemMediaTransportControlsSessionManager::RequestAsync() {
                if let Ok(mgr) = op.get() {
                    self.manager = Some(mgr);
                }
            }
        }
        self.manager.as_ref()
    }

    pub(super) fn reset(&mut self) {
        self.manager = None;
    }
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

pub(super) struct SessionThumbState {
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
    pub(super) gsmtc_corrupted: bool,
    /// Remembers whether GSMTC ever reported `can_next = true` on the current track.
    pub(super) ever_had_next_enabled: bool,
    /// Tracks continuous silence while GSMTC claims `Playing` (unmuted browser) to detect stuck state.
    pub(super) silent_while_playing_since: Option<Instant>,
    /// Tracks continuous audio while GSMTC claims `Paused` to detect stuck state.
    pub(super) audible_while_paused_since: Option<Instant>,
    /// Thumbnail hash of the previous track on this session (detects Chromium stale carry-over).
    prev_track_hash: u64,
    /// When the current track_key started on this session.
    track_changed_at: Instant,
    /// When we last read GSMTC's thumbnail stream for this session.
    last_checked_at: Instant,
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

pub(super) struct ThumbCache {
    sessions: HashMap<String, SessionThumbState>,
    next_thumb_id: u64,
}

impl ThumbCache {
    pub(super) fn new() -> Self {
        Self {
            sessions: HashMap::new(),
            next_thumb_id: 1,
        }
    }

    pub(super) fn get_mut(&mut self, session_key: &str) -> Option<&mut SessionThumbState> {
        self.sessions.get_mut(session_key)
    }

    pub(super) fn mark_corrupted(&mut self, item_key: &str) {
        if let Some(cache_key) = item_key.strip_prefix("gsmtc:") {
            if let Some(entry) = self.sessions.get_mut(cache_key) {
                entry.gsmtc_corrupted = true;
            }
        }
    }

    pub(super) fn retain_active(&mut self, active_keys: &HashSet<String>) {
        self.sessions
            .retain(|session_key, _| active_keys.contains(session_key));
    }

    pub(super) fn read_media_props(
        &mut self,
        sess: &GlobalSystemMediaTransportControlsSession,
        session_key: &str,
        is_browser: bool,
        can_next: bool,
        raw_tl: TimelineSnapshot,
        now: Instant,
    ) -> MediaPropsResult {
        let props = match sess.TryGetMediaPropertiesAsync().and_then(|op| op.get()) {
            Ok(p) => p,
            Err(_) => {
                return MediaPropsResult {
                    title: String::new(),
                    artist: String::new(),
                    thumb_id: 0,
                    thumb_bytes: None,
                    metadata_shielded: false,
                    invalidate_uia: false,
                };
            }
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
        if self.sessions.len() > 16 && !self.sessions.contains_key(session_key) {
            self.sessions.clear();
        }

        let mut invalidate_uia = false;
        let should_fetch = match self.sessions.get_mut(session_key) {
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
                        return MediaPropsResult {
                            title: entry.title.clone(),
                            artist: entry.artist.clone(),
                            thumb_id: entry.thumb_id,
                            thumb_bytes: entry.bytes.clone(),
                            metadata_shielded: true,
                            invalidate_uia: false,
                        };
                    }

                    if entry.try_restore_from_recent_timeline(is_browser, &track_key, raw_tl, now) {
                        entry.gsmtc_corrupted = true;
                        return MediaPropsResult {
                            title: entry.title.clone(),
                            artist: entry.artist.clone(),
                            thumb_id: entry.thumb_id,
                            thumb_bytes: entry.bytes.clone(),
                            metadata_shielded: true,
                            invalidate_uia: false,
                        };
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
                        return MediaPropsResult {
                            title: entry.title.clone(),
                            artist: entry.artist.clone(),
                            thumb_id: entry.thumb_id,
                            thumb_bytes: entry.bytes.clone(),
                            metadata_shielded: true,
                            invalidate_uia: false,
                        };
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

        if !should_fetch {
            if let Some(entry) = self.sessions.get(session_key) {
                return MediaPropsResult {
                    title,
                    artist: display_artist,
                    thumb_id: entry.thumb_id,
                    thumb_bytes: entry.bytes.clone(),
                    metadata_shielded: false,
                    invalidate_uia,
                };
            }
        }

        let bytes = read_gsmtc_thumbnail_bytes(&props);
        let new_hash = bytes.as_deref().map(|b| fnv1a_hash(b)).unwrap_or(0);

        if let Some(entry) = self.sessions.get_mut(session_key) {
            entry.last_checked_at = now;
            if new_hash != entry.thumb_hash {
                entry.thumb_hash = new_hash;
                entry.bytes = bytes.clone();
                entry.thumb_id = if bytes.is_some() {
                    let id = self.next_thumb_id;
                    self.next_thumb_id += 1;
                    id
                } else {
                    0
                };
            }
            return MediaPropsResult {
                title,
                artist: display_artist,
                thumb_id: entry.thumb_id,
                thumb_bytes: entry.bytes.clone(),
                metadata_shielded: false,
                invalidate_uia,
            };
        }

        let thumb_id = if bytes.is_some() {
            let id = self.next_thumb_id;
            self.next_thumb_id += 1;
            id
        } else {
            0
        };

        self.sessions.insert(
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

        MediaPropsResult {
            title,
            artist: display_artist,
            thumb_id,
            thumb_bytes: bytes,
            metadata_shielded: false,
            invalidate_uia,
        }
    }
}

pub(super) fn find_gsmtc_session(
    gsmtc: &mut GsmtcClient,
    aumid: &str,
    session_idx: usize,
) -> Option<GlobalSystemMediaTransportControlsSession> {
    let mgr = gsmtc.ensure_manager()?;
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

pub(super) fn gsmtc_session_is_playing(
    gsmtc: &mut GsmtcClient,
    aumid: &str,
    session_idx: usize,
) -> Option<bool> {
    let sess = find_gsmtc_session(gsmtc, aumid, session_idx)?;
    let st = sess.GetPlaybackInfo().ok()?.PlaybackStatus().ok()?;
    Some(st == GlobalSystemMediaTransportControlsSessionPlaybackStatus::Playing)
}

pub(super) fn invoke_gsmtc_action(
    gsmtc: &mut GsmtcClient,
    aumid: &str,
    session_idx: usize,
    currently_playing: bool,
    action: GsmtcAction,
) -> bool {
    let Some(sess) = find_gsmtc_session(gsmtc, aumid, session_idx) else {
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

pub(super) fn invoke_gsmtc_seek(
    gsmtc: &mut GsmtcClient,
    aumid: &str,
    session_idx: usize,
    target_ticks: i64,
) -> bool {
    let Some(sess) = find_gsmtc_session(gsmtc, aumid, session_idx) else {
        return false;
    };
    sess.TryChangePlaybackPositionAsync(target_ticks)
        .and_then(|op| op.get())
        .unwrap_or(false)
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

pub(super) fn read_gsmtc_timeline(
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
    props: &GlobalSystemMediaTransportControlsSessionMediaProperties,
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

#[cfg(test)]
mod tests {
    use super::*;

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
        assert!(!twitch.0);
        assert!(!twitch.1);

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
