use std::cell::RefCell;
use std::sync::Arc;
use std::time::Instant;

use windows::Win32::Foundation::{HWND, POINT};
use windows::Win32::Graphics::Gdi::InvalidateRect;
use windows::Win32::UI::WindowsAndMessaging::HCURSOR;

use crate::audio_media::{AppSnapshot, MediaCommand, MediaControllerHandle};
use crate::hotkey::Hotkey;
use crate::tray::TrayIcon;
use crate::updater::{UpdateManager, UpdatePhase, UpdateSnapshot};

use super::layout::{
    prog_x_to_fraction, pt_in_rect, slider_x_to_volume, HitZone, HotkeyEditorState,
    WindowBackdropCaps, APP_COUNT_RECT, APP_NEXT_BTN, APP_PREV_BTN, CARD_H, CARD_W,
    HOTKEY_CLEAR_BTN, HOTKEY_CLOSE_BTN, HOTKEY_RESET_BTN, HOTKEY_SAVE_BTN, MUTE_BTN, NEXT_BTN,
    PIN_BTN, PLAY_BTN, PREV_BTN, PROG_HIT, SLIDER_HIT, UPDATE_BADGE_MULTI_RECT,
    UPDATE_BADGE_SINGLE_RECT, UPDATE_BTN_LEFT, UPDATE_BTN_MID, UPDATE_BTN_RIGHT, UPDATE_CLOSE_BTN,
};
use super::render::Renderer;
use super::window::{clamp_to_monitor_work_area, default_tray_position, get_window_dpi};

pub(super) struct AppState {
    pub(super) hwnd: HWND,
    pub(super) tray: TrayIcon,
    pub(super) media: MediaControllerHandle,
    pub(super) renderer: Renderer,
    pub(super) snapshot: Arc<AppSnapshot>,
    pub(super) cursor_hand: HCURSOR,
    pub(super) visible: bool,
    pub(super) pinned: bool,
    pub(super) dev_mode: bool,
    pub(super) backdrop: WindowBackdropCaps,
    pub(super) custom_pos: Option<(i32, i32)>,
    pub(super) hover: HitZone,
    pub(super) pressed: HitZone,
    pub(super) dragging_volume: bool,
    pub(super) drag_vol: Option<f32>,
    pub(super) dragging_progress: bool,
    pub(super) drag_prog: Option<f32>,
    pub(super) dragging_window: bool,
    pub(super) drag_start_cursor: POINT,
    pub(super) drag_start_win: POINT,
    pub(super) tracking_mouse: bool,
    pub(super) last_deactivate_hide: Option<Instant>,
    pub(super) taskbar_created_msg: u32,
    pub(super) hotkey: Option<Hotkey>,
    pub(super) hotkey_registered: bool,
    pub(super) hotkey_editor: Option<HotkeyEditorState>,
    pub(super) updater: UpdateManager,
    pub(super) update_snap: UpdateSnapshot,
    pub(super) update_view_open: bool,
}

thread_local! {
    static APP: RefCell<Option<AppState>> = const { RefCell::new(None) };
}

pub(super) fn init_app(state: AppState) {
    APP.with(|cell| {
        *cell.borrow_mut() = Some(state);
    });
}

pub(super) fn take_app() -> Option<AppState> {
    APP.with(|cell| cell.try_borrow_mut().ok().and_then(|mut g| g.take()))
}

/// Re-entrancy-safe read access to `AppState` (always uses `try_borrow`).
/// NEVER invoke synchronous Win32 APIs that can dispatch messages inside `f`.
pub(super) fn with_app<R>(f: impl FnOnce(&AppState) -> R) -> Option<R> {
    APP.with(|cell| cell.try_borrow().ok().and_then(|g| g.as_ref().map(f)))
}

/// Re-entrancy-safe mutable access to `AppState` (always uses `try_borrow_mut`).
/// NEVER invoke synchronous Win32 APIs that can dispatch messages inside `f`.
pub(super) fn with_app_mut<R>(f: impl FnOnce(&mut AppState) -> R) -> Option<R> {
    APP.with(|cell| {
        cell.try_borrow_mut()
            .ok()
            .and_then(|mut g| g.as_mut().map(f))
    })
}

impl AppState {
    pub(super) fn scale(&self) -> f32 {
        get_window_dpi(self.hwnd) / 96.0
    }

    pub(super) fn pixel_size(&self) -> (i32, i32) {
        let s = self.scale();
        ((CARD_W * s).round() as i32, (CARD_H * s).round() as i32)
    }

    pub(super) fn invalidate(&self) {
        unsafe {
            let _ = InvalidateRect(self.hwnd, None, false);
        }
    }

    pub(super) fn compute_window_rect(&self) -> (HWND, i32, i32, i32, i32) {
        let (pw, ph) = self.pixel_size();
        let (x, y) = if let Some((cx, cy)) = self.custom_pos {
            clamp_to_monitor_work_area(cx, cy, pw, ph)
        } else {
            default_tray_position(&self.tray, self.scale(), pw, ph)
        };
        (self.hwnd, x, y, pw, ph)
    }

    pub(super) fn initial_tray_tooltip(&self) -> &'static str {
        if self.dev_mode {
            "[dev] MediaPeek — Control multimedia"
        } else {
            "MediaPeek — Control multimedia"
        }
    }

    pub(super) fn sync_state_from_worker(&mut self) {
        if let Ok(guard) = self.media.state.lock() {
            self.snapshot = Arc::clone(&guard);
        }
        let is_playing = self
            .snapshot
            .current()
            .map(|c| c.is_playing)
            .unwrap_or(false);
        let prefix = if self.dev_mode { "[dev] " } else { "" };
        let tooltip = if let Some(cur) = self.snapshot.current() {
            let pct = if !cur.has_volume {
                String::new()
            } else if cur.is_muted {
                " [Silenciado]".to_string()
            } else {
                format!(" [{}%]", (cur.volume * 100.0).round() as i32)
            };
            if !cur.artist.is_empty() && cur.title != cur.app_name {
                format!(
                    "{}{} — {} ({}){}",
                    prefix, cur.title, cur.artist, cur.app_name, pct
                )
            } else {
                format!("{}MediaPeek — {}{}", prefix, cur.app_name, pct)
            }
        } else {
            format!("{}MediaPeek — Sin reproducción activa", prefix)
        };
        self.tray.update(is_playing, &tooltip);

        if self.visible {
            self.invalidate();
        }
    }

    pub(super) fn sync_update_state(&mut self) {
        self.update_snap = self.updater.snapshot();
        if let Some(info) = self.updater.take_pending_balloon() {
            if !self.visible {
                let title = format!("MediaPeek v{} disponible", info.version);
                let body = "Hacé clic aquí para descargar e instalar la nueva versión.";
                self.tray.show_balloon(&title, body);
            }
        }
        if self.visible {
            self.invalidate();
        }
    }

    pub(super) fn is_update_busy_foreground(&self) -> bool {
        self.update_view_open
            && matches!(
                self.update_snap.phase,
                UpdatePhase::Downloading { .. }
                    | UpdatePhase::Verifying { .. }
                    | UpdatePhase::Applying { .. }
            )
    }

    pub(super) fn hotkey_menu_label(&self) -> String {
        match self.hotkey {
            Some(hk) if self.hotkey_registered => hk.display_string(),
            Some(hk) => format!("{} — en uso", hk.display_string()),
            None => "Desactivado".to_string(),
        }
    }

    pub(super) fn hit_test(&self, x: f32, y: f32) -> HitZone {
        if self.hotkey_editor.is_some() {
            return hit_test_hotkey_editor(x, y);
        }
        if self.update_view_open {
            return hit_test_update_view(&self.update_snap.phase, x, y);
        }
        self.hit_test_media_view(x, y)
    }

    fn hit_test_media_view(&self, x: f32, y: f32) -> HitZone {
        if self.update_snap.available.is_some() {
            let badge_rect = if self.snapshot.apps.len() > 1 {
                UPDATE_BADGE_MULTI_RECT
            } else {
                UPDATE_BADGE_SINGLE_RECT
            };
            if pt_in_rect(x, y, badge_rect) {
                return HitZone::UpdateBadge;
            }
        }
        if pt_in_rect(x, y, PIN_BTN) {
            return HitZone::PinBtn;
        }
        if self.snapshot.apps.len() > 1 {
            if pt_in_rect(x, y, APP_PREV_BTN) {
                return HitZone::AppPrev;
            }
            if pt_in_rect(x, y, APP_NEXT_BTN) {
                return HitZone::AppNext;
            }
            if self.snapshot.manual_selection && pt_in_rect(x, y, APP_COUNT_RECT) {
                return HitZone::AppAuto;
            }
        }
        if pt_in_rect(x, y, PREV_BTN) {
            return HitZone::PrevTrack;
        }
        if pt_in_rect(x, y, PLAY_BTN) {
            return HitZone::PlayPause;
        }
        if pt_in_rect(x, y, NEXT_BTN) {
            return HitZone::NextTrack;
        }
        let can_seek = self
            .snapshot
            .current()
            .map(|c| c.has_timeline && c.can_seek)
            .unwrap_or(false);
        if can_seek && pt_in_rect(x, y, PROG_HIT) {
            return HitZone::ProgressSlider;
        }
        let has_vol = self
            .snapshot
            .current()
            .map(|c| c.has_volume)
            .unwrap_or(false);
        if has_vol {
            if pt_in_rect(x, y, MUTE_BTN) {
                return HitZone::MuteBtn;
            }
            if pt_in_rect(x, y, SLIDER_HIT) {
                return HitZone::VolumeSlider;
            }
        }
        HitZone::None
    }

    pub(super) fn update_slider_from_x(&mut self, x: f32) {
        let vol = slider_x_to_volume(x);
        self.drag_vol = Some(vol);
        let _ = self.media.tx.send(MediaCommand::SetVolume(vol));
        self.invalidate();
    }

    pub(super) fn update_progress_preview_from_x(&mut self, x: f32) {
        let frac = prog_x_to_fraction(x);
        self.drag_prog = Some(frac);
        self.invalidate();
    }
}

fn hit_test_hotkey_editor(x: f32, y: f32) -> HitZone {
    if pt_in_rect(x, y, HOTKEY_CLOSE_BTN) {
        return HitZone::HotkeyClose;
    }
    if pt_in_rect(x, y, HOTKEY_CLEAR_BTN) {
        return HitZone::HotkeyClear;
    }
    if pt_in_rect(x, y, HOTKEY_RESET_BTN) {
        return HitZone::HotkeyReset;
    }
    if pt_in_rect(x, y, HOTKEY_SAVE_BTN) {
        return HitZone::HotkeySave;
    }
    HitZone::None
}

fn hit_test_update_view(phase: &UpdatePhase, x: f32, y: f32) -> HitZone {
    if !matches!(phase, UpdatePhase::Applying { .. }) && pt_in_rect(x, y, UPDATE_CLOSE_BTN) {
        return HitZone::UpdateClose;
    }
    match phase {
        UpdatePhase::Available(_) | UpdatePhase::Error { .. } => {
            if pt_in_rect(x, y, UPDATE_BTN_LEFT) {
                return HitZone::UpdateLeft;
            }
            if pt_in_rect(x, y, UPDATE_BTN_MID) {
                return HitZone::UpdateMid;
            }
            if pt_in_rect(x, y, UPDATE_BTN_RIGHT) {
                return HitZone::UpdateRight;
            }
        }
        UpdatePhase::UpToDate { .. } | UpdatePhase::Idle => {
            if pt_in_rect(x, y, UPDATE_BTN_MID) {
                return HitZone::UpdateMid;
            }
            if pt_in_rect(x, y, UPDATE_BTN_RIGHT) {
                return HitZone::UpdateRight;
            }
        }
        UpdatePhase::Downloading { .. } | UpdatePhase::Checking => {
            if pt_in_rect(x, y, UPDATE_BTN_RIGHT) {
                return HitZone::UpdateRight;
            }
        }
        UpdatePhase::Verifying { .. } | UpdatePhase::Applying { .. } => {}
    }
    HitZone::None
}
