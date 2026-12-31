use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

use windows::Media::Control::{
    GlobalSystemMediaTransportControlsSession,
    GlobalSystemMediaTransportControlsSessionPlaybackStatus,
};

use super::gsmtc::{read_gsmtc_timeline, TimelineSnapshot};
use super::model::{AppSnapshot, MediaAppItem};
use super::pairing::{
    find_matching_wasapi_group, is_browser_session, select_fallback_pairing_aumid,
};
use super::wasapi::{enumerate_wasapi_groups, is_known_media_player_stem, WasapiGroup};
use super::win32_inspect::{
    best_window_from_map, clean_media_window_title, collect_main_windows_for_pids,
    find_youtube_browser_window,
};
use super::worker::WorkerState;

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

pub(super) fn refresh_snapshot(ws: &mut WorkerState) -> AppSnapshot {
    let now = Instant::now();
    let wasapi_groups = enumerate_wasapi_groups(&mut ws.wasapi, &mut ws.procs);
    update_wasapi_audible_history(ws, &wasapi_groups, now);

    // Map WASAPI group_key -> owner aumid_lower so duplicate-AUMID browser sessions share
    // the browser's WASAPI volume/peak group without stealing from other apps.
    let mut matched_wasapi_owners: HashMap<String, String> = HashMap::new();
    let mut active_gsmtc_cache_keys: HashSet<String> = HashSet::new();

    // 1a. Collect GSMTC sessions & pair them with WASAPI BEFORE reading metadata/props
    let mut raw_gsmtc = collect_raw_gsmtc_sessions(
        ws,
        &wasapi_groups,
        &mut matched_wasapi_owners,
        &mut active_gsmtc_cache_keys,
    );

    // 1b. Smart fallback pairing BEFORE reading media props so Chromium forks & hash-AUMID
    // browsers get full is_browser detection, audio_peak, and exe_path for preview protection!
    apply_fallback_wasapi_pairing(ws, &mut raw_gsmtc, &wasapi_groups, &mut matched_wasapi_owners);

    // Collect candidate unmatched WASAPI sessions and batch-query their main windows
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

    let mut items: Vec<(MediaAppItem, i32)> =
        Vec::with_capacity(raw_gsmtc.len() + candidate_wasapi.len());

    // 1c. Build GSMTC MediaAppItems
    for r in raw_gsmtc {
        items.push(build_gsmtc_item(ws, r, &wasapi_groups, now));
    }

    // Drop cached album artwork for GSMTC sessions that are no longer present
    ws.thumbs.retain_active(&active_gsmtc_cache_keys);

    // 2. Build unmatched WASAPI-only entries (VLC, mpv, MPC-HC, games, etc.)
    for (g, is_known_player, wasapi_key_str) in candidate_wasapi {
        if let Some(entry) =
            build_wasapi_only_item(ws, g, is_known_player, wasapi_key_str, &window_map, now)
        {
            items.push(entry);
        }
    }

    // 3. Deterministic ordering and active-app selection
    items.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.app_name.cmp(&b.0.app_name)));
    let apps: Vec<MediaAppItem> = items.into_iter().map(|(item, _)| item).collect();
    let (selected_index, manual_selection) = resolve_selected_index(ws, &apps);

    AppSnapshot {
        apps,
        selected_index,
        manual_selection,
    }
}

fn update_wasapi_audible_history(
    ws: &mut WorkerState,
    wasapi_groups: &[WasapiGroup],
    now: Instant,
) {
    // Track recently audible WASAPI groups so brief quiet gaps don't lose auto-focus
    // to a silent browser hover preview.
    let active_group_keys: HashSet<&str> = wasapi_groups
        .iter()
        .map(|g| g.group_key.as_str())
        .collect();
    for g in wasapi_groups {
        if g.peak > 0.001 {
            ws.wasapi_last_audible.insert(g.group_key.clone(), now);
        }
    }
    ws.wasapi_last_audible.retain(|k, t| {
        active_group_keys.contains(k.as_str())
            && now.saturating_duration_since(*t) < Duration::from_secs(10)
    });
}

fn collect_raw_gsmtc_sessions(
    ws: &mut WorkerState,
    wasapi_groups: &[WasapiGroup],
    matched_wasapi_owners: &mut HashMap<String, String>,
    active_gsmtc_cache_keys: &mut HashSet<String>,
) -> Vec<RawGsmtcSession> {
    let current_gsmtc_aumid = ws
        .gsmtc
        .ensure_manager()
        .and_then(|m| m.GetCurrentSession().ok())
        .and_then(|s| s.SourceAppUserModelId().ok())
        .map(|s| s.to_string());

    let gsmtc_sessions: Vec<GlobalSystemMediaTransportControlsSession> =
        match ws.gsmtc.ensure_manager().map(|m| m.GetSessions()) {
            Some(Ok(list)) => {
                let n = list.Size().unwrap_or(0);
                (0..n).filter_map(|i| list.GetAt(i).ok()).collect()
            }
            Some(Err(_)) => {
                // Re-acquire GSMTC manager on next poll if the WinRT proxy disconnected
                ws.gsmtc.reset();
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
        let (
            has_timeline,
            can_seek,
            mut position_secs,
            raw_position_secs,
            duration_secs,
            tl_start,
            tl_end,
        ) = read_gsmtc_timeline(&sess, is_playing, can_seek_ctrl);

        if has_timeline {
            position_secs = ws
                .optimistic
                .apply_position(&item_key, position_secs, duration_secs);
        }

        let cached_group = ws.aumid_wasapi_cache.get(&aumid_lower).map(|s| s.as_str());
        let wasapi_idx = find_matching_wasapi_group(
            &aumid_lower,
            wasapi_groups,
            matched_wasapi_owners,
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

    raw_gsmtc
}

fn apply_fallback_wasapi_pairing(
    ws: &mut WorkerState,
    raw_gsmtc: &mut [RawGsmtcSession],
    wasapi_groups: &[WasapiGroup],
    matched_wasapi_owners: &mut HashMap<String, String>,
) {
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

    if unmatched_active_wasapi.len() != 1 {
        return;
    }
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
            if ws.aumid_wasapi_cache.len() > 64 && !ws.aumid_wasapi_cache.contains_key(&owner_aumid)
            {
                ws.aumid_wasapi_cache.clear();
            }
            ws.aumid_wasapi_cache.insert(owner_aumid.clone(), g_key);
        }
        for r in raw_gsmtc.iter_mut() {
            if r.wasapi_idx.is_none() && r.aumid_lower == owner_aumid {
                r.wasapi_idx = Some(g_idx);
            }
        }
    }
}

fn build_gsmtc_item(
    ws: &mut WorkerState,
    r: RawGsmtcSession,
    wasapi_groups: &[WasapiGroup],
    now: Instant,
) -> (MediaAppItem, i32) {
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

    let props = ws
        .thumbs
        .read_media_props(&r.sess, &r.cache_key, is_browser, r.can_next, raw_tl, now);
    if props.invalidate_uia {
        ws.youtube_uia.invalidate_cache();
    }
    let mut title = props.title;
    let mut artist = props.artist;
    let thumb_id = props.thumb_id;
    let thumb_bytes = props.thumb_bytes;
    let metadata_shielded = props.metadata_shielded;

    // Strictly detect when a browser's GSMTC session has been corrupted (e.g. YouTube hover
    // preview wiped action handlers / stuck PlaybackStatus), with zero false positives on
    // normal healthy playback.
    let unmuted_audio = has_volume && !is_muted && volume >= 0.01;
    let mut gsmtc_corrupted = false;
    let mut silent_stuck_playing = false;
    if is_browser {
        if let Some(entry) = ws.thumbs.get_mut(&r.cache_key) {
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
        volume = ws.optimistic.apply_volume(key, volume);
    }

    let app_name = ws.names.resolve_app_name(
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
        youtube_hwnd = find_youtube_browser_window(
            &mut ws.procs,
            &r.aumid_lower,
            exe_lower.as_deref(),
            &title,
        );
        if let Some(yt_hwnd) = youtube_hwnd {
            if let Some(uia) = ws
                .youtube_uia
                .read_live_state(yt_hwnd, r.duration_secs, now)
            {
                if let Some(real_playing) = uia.is_playing {
                    effective_playing = real_playing;
                }
                if let (Some(real_pos), Some(real_dur)) = (uia.position_secs, uia.duration_secs) {
                    effective_has_timeline = true;
                    effective_duration_secs = real_dur;
                    effective_position_secs = ws
                        .optimistic
                        .apply_position(&r.item_key, real_pos, real_dur);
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
                    if let Some(entry) = ws.thumbs.get_mut(&r.cache_key) {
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

    (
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
    )
}

fn build_wasapi_only_item(
    ws: &mut WorkerState,
    g: &WasapiGroup,
    is_known_player: bool,
    wasapi_key_str: String,
    window_map: &HashMap<u32, (isize, String, i32)>,
    now: Instant,
) -> Option<(MediaAppItem, i32)> {
    let win_info = best_window_from_map(&g.pids, window_map);
    // For inactive known players, only keep them if their window is still open
    if !g.is_active && g.peak <= 0.001 && win_info.is_none() {
        return None;
    }

    let volume = ws.optimistic.apply_volume(&g.group_key, g.volume);
    let window_hwnd = win_info.map(|(h, _)| h);
    let raw_win_title = win_info.map(|(_, t)| t);
    let app_name = ws.names.resolve_app_name(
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
        position_secs = ws
            .optimistic
            .apply_position(&wasapi_key_str, position_secs, duration_secs);
    }

    let (title, artist) = if let Some(mt) =
        media_title.or_else(|| vlc_status.as_ref().and_then(|vs| vs.title.clone()))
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

    let score =
        if recently_sounding || vlc_status.as_ref().map(|v| v.is_playing).unwrap_or(false) {
            800
        } else if g.is_active {
            250
        } else {
            60
        };

    Some((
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
    ))
}

fn resolve_selected_index(ws: &mut WorkerState, apps: &[MediaAppItem]) -> (usize, bool) {
    if apps.is_empty() {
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
    }
}
