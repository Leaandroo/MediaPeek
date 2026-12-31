use std::path::Path;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    MapVirtualKeyW, SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_KEYUP,
    MAPVK_VK_TO_VSC, VIRTUAL_KEY, VK_MEDIA_NEXT_TRACK, VK_MEDIA_PLAY_PAUSE, VK_MEDIA_PREV_TRACK,
    VK_N, VK_P, VK_SPACE,
};
use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_KEYDOWN, WM_KEYUP};

use crate::youtube_uia::PlayPauseUiaResult;

use super::gsmtc::{gsmtc_session_is_playing, invoke_gsmtc_action, invoke_gsmtc_seek, GsmtcAction};
use super::model::{AppSnapshot, MediaAppItem, MediaCommand};
use super::pairing::is_browser_session;
use super::snapshot::refresh_snapshot;
use super::wasapi::update_wasapi_volume;
use super::win32_inspect::find_youtube_browser_window;
use super::worker::{publish_snapshot, WorkerState};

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
    find_youtube_browser_window(&mut ws.procs, &aumid_lower, exe_lower.as_deref(), &item.title)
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
                            &mut ws.gsmtc,
                            aumid,
                            cur.gsmtc_session_idx,
                            cur.is_playing,
                            action,
                        )
                    }
                } else {
                    invoke_gsmtc_action(
                        &mut ws.gsmtc,
                        aumid,
                        cur.gsmtc_session_idx,
                        cur.is_playing,
                        action,
                    )
                }
            } else {
                let before_playing = if matches!(action, GsmtcAction::PlayPause) {
                    gsmtc_session_is_playing(&mut ws.gsmtc, aumid, cur.gsmtc_session_idx)
                } else {
                    None
                };
                let gsmtc_ok = invoke_gsmtc_action(
                    &mut ws.gsmtc,
                    aumid,
                    cur.gsmtc_session_idx,
                    cur.is_playing,
                    action,
                );

                match action {
                    GsmtcAction::PlayPause => {
                        thread::sleep(Duration::from_millis(120));
                        settled = true;
                        let after_playing =
                            gsmtc_session_is_playing(&mut ws.gsmtc, aumid, cur.gsmtc_session_idx);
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
                                ws.thumbs.mark_corrupted(&cur.key);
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
                                ws.thumbs.mark_corrupted(&cur.key);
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

pub(super) fn handle_command(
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
            handle_seek_command(ws, snap, frac, shared, notify_hwnd_raw);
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
                    if update_wasapi_volume(&mut ws.wasapi, &mut ws.procs, stem, None, Some(new_mute))
                    {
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

fn handle_seek_command(
    ws: &mut WorkerState,
    snap: &mut AppSnapshot,
    frac: f32,
    shared: &Arc<Mutex<Arc<AppSnapshot>>>,
    notify_hwnd_raw: isize,
) {
    let clamped = frac.clamp(0.0, 1.0);
    let Some(cur) = snap.current().cloned() else {
        return;
    };
    if !cur.has_timeline
        || !cur.can_seek
        || !cur.duration_secs.is_finite()
        || cur.duration_secs <= 0.0
    {
        return;
    }

    let target_secs = (cur.duration_secs * clamped as f64).clamp(0.0, cur.duration_secs);
    let mut final_pos = target_secs;
    let ok = if let Some(ref aumid) = cur.gsmtc_aumid {
        let span = cur
            .timeline_end_ticks
            .saturating_sub(cur.timeline_start_ticks)
            .max(0);
        let target_ticks = cur
            .timeline_start_ticks
            .saturating_add(((span as f64) * clamped as f64) as i64);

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
                invoke_gsmtc_seek(&mut ws.gsmtc, aumid, cur.gsmtc_session_idx, target_ticks)
            }
        } else {
            let gsmtc_ok =
                invoke_gsmtc_seek(&mut ws.gsmtc, aumid, cur.gsmtc_session_idx, target_ticks);
            if gsmtc_ok {
                true
            } else if let Some(yt_hwnd) = resolve_youtube_hwnd_for_item(ws, &cur) {
                if let Some(actual_pos) = ws.youtube_uia.seek(
                    yt_hwnd,
                    clamped,
                    cur.duration_secs,
                    notify_hwnd_raw,
                ) {
                    ws.thumbs.mark_corrupted(&cur.key);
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
        ws.optimistic.record_seek(cur.key, final_pos);
        if let Some(item) = snap.apps.get_mut(snap.selected_index) {
            item.position_secs = final_pos;
        }
        publish_snapshot(shared, snap, notify_hwnd_raw);
    }
}

pub(super) fn apply_volume_command(ws: &mut WorkerState, snap: &mut AppSnapshot, vol: f32) {
    let clamped = vol.clamp(0.0, 1.0);
    if let Some(cur) = snap.apps.get_mut(snap.selected_index) {
        if let Some(ref stem) = cur.wasapi_stem {
            let unmute = clamped > 0.005 && cur.is_muted;
            let mute_opt = if unmute { Some(false) } else { None };
            if update_wasapi_volume(&mut ws.wasapi, &mut ws.procs, stem, Some(clamped), mute_opt) {
                cur.volume = clamped;
                if unmute {
                    cur.is_muted = false;
                }
                ws.optimistic.record_volume(stem.clone(), clamped);
            }
        }
    }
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
