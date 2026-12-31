use windows::core::{w, PCWSTR};
use windows::Win32::Graphics::Direct2D::Common::{D2D1_COLOR_F, D2D_RECT_F};

use crate::audio_media::AppSnapshot;
use crate::hotkey::Hotkey;
use crate::updater::UpdateSnapshot;

pub const WINDOW_CLASS_NAME: PCWSTR = w!("MediaPeekPopupClass");
pub const WINDOW_CLASS_NAME_DEV: PCWSTR = w!("MediaPeekPopupClassDev");
pub const WM_APP_SHOW_EXISTING: u32 = 0x8000 + 30;

pub(super) const CARD_W: f32 = 348.0;
pub(super) const CARD_H: f32 = 230.0;

// Header & dev badge geometry in DIPs
pub(super) const DEV_BADGE_RECT: D2D_RECT_F = rect(29.0, 12.0, 58.0, 28.0);
pub(super) const HEADER_TITLE_LEFT_NORMAL: f32 = 29.0;
pub(super) const HEADER_TITLE_LEFT_DEV: f32 = 64.0;

// Layout geometry in DIPs
pub(super) const ART_RECT: D2D_RECT_F = rect(14.0, 52.0, 80.0, 118.0);
pub(super) const PIN_BTN: D2D_RECT_F = rect(310.0, 8.0, 336.0, 32.0);
pub(super) const APP_PREV_BTN: D2D_RECT_F = rect(218.0, 10.0, 238.0, 30.0);
pub(super) const APP_NEXT_BTN: D2D_RECT_F = rect(278.0, 10.0, 298.0, 30.0);
pub(super) const APP_COUNT_RECT: D2D_RECT_F = rect(238.0, 10.0, 278.0, 30.0);

pub(super) const PREV_BTN: D2D_RECT_F = rect(108.0, 104.0, 140.0, 136.0);
pub(super) const PLAY_BTN: D2D_RECT_F = rect(154.0, 101.0, 192.0, 139.0);
pub(super) const NEXT_BTN: D2D_RECT_F = rect(206.0, 104.0, 238.0, 136.0);

// Playback progress bar row
pub(super) const PROG_TIME_LEFT: D2D_RECT_F = rect(14.0, 150.0, 56.0, 170.0);
pub(super) const PROG_TIME_RIGHT: D2D_RECT_F = rect(292.0, 150.0, 334.0, 170.0);
pub(super) const PROG_HIT: D2D_RECT_F = rect(58.0, 148.0, 290.0, 172.0);
pub(super) const PROG_TRACK_LEFT: f32 = 62.0;
pub(super) const PROG_TRACK_RIGHT: f32 = 286.0;
pub(super) const PROG_TRACK_Y: f32 = 160.0;

// Volume bar row
pub(super) const MUTE_BTN: D2D_RECT_F = rect(12.0, 188.0, 42.0, 218.0);
pub(super) const SLIDER_HIT: D2D_RECT_F = rect(46.0, 188.0, 292.0, 218.0);
pub(super) const SLIDER_TRACK_LEFT: f32 = 52.0;
pub(super) const SLIDER_TRACK_RIGHT: f32 = 286.0;
pub(super) const SLIDER_TRACK_Y: f32 = 203.0;
pub(super) const VOL_PCT_RECT: D2D_RECT_F = rect(294.0, 190.0, 336.0, 216.0);

// Inline global hotkey editor layout
pub(super) const HOTKEY_CLOSE_BTN: D2D_RECT_F = rect(310.0, 8.0, 336.0, 32.0);
pub(super) const HOTKEY_BOX_RECT: D2D_RECT_F = rect(20.0, 68.0, 328.0, 124.0);
pub(super) const HOTKEY_CLEAR_BTN: D2D_RECT_F = rect(18.0, 180.0, 114.0, 212.0);
pub(super) const HOTKEY_RESET_BTN: D2D_RECT_F = rect(122.0, 180.0, 226.0, 212.0);
pub(super) const HOTKEY_SAVE_BTN: D2D_RECT_F = rect(234.0, 180.0, 330.0, 212.0);

// Inline update panel & header badge layout
pub(super) const UPDATE_BADGE_SINGLE_RECT: D2D_RECT_F = rect(248.0, 10.0, 304.0, 30.0);
pub(super) const UPDATE_BADGE_MULTI_RECT: D2D_RECT_F = rect(186.0, 10.0, 212.0, 30.0);
pub(super) const UPDATE_CLOSE_BTN: D2D_RECT_F = rect(310.0, 8.0, 336.0, 32.0);
pub(super) const UPDATE_CARD_RECT: D2D_RECT_F = rect(18.0, 62.0, 330.0, 166.0);
pub(super) const UPDATE_BTN_LEFT: D2D_RECT_F = rect(18.0, 180.0, 114.0, 212.0);
pub(super) const UPDATE_BTN_MID: D2D_RECT_F = rect(122.0, 180.0, 226.0, 212.0);
pub(super) const UPDATE_BTN_RIGHT: D2D_RECT_F = rect(234.0, 180.0, 330.0, 212.0);

pub(super) const PREV_CX: f32 = (PREV_BTN.left + PREV_BTN.right) * 0.5;
pub(super) const PREV_CY: f32 = (PREV_BTN.top + PREV_BTN.bottom) * 0.5;
pub(super) const PLAY_CX: f32 = (PLAY_BTN.left + PLAY_BTN.right) * 0.5;
pub(super) const PLAY_CY: f32 = (PLAY_BTN.top + PLAY_BTN.bottom) * 0.5;
pub(super) const NEXT_CX: f32 = (NEXT_BTN.left + NEXT_BTN.right) * 0.5;
pub(super) const NEXT_CY: f32 = (NEXT_BTN.top + NEXT_BTN.bottom) * 0.5;
pub(super) const PIN_CX: f32 = 323.0;
pub(super) const PIN_CY: f32 = 20.0;
pub(super) const SPEAKER_CX: f32 = 27.0;
pub(super) const SPEAKER_CY: f32 = SLIDER_TRACK_Y;

pub(super) const fn rect(left: f32, top: f32, right: f32, bottom: f32) -> D2D_RECT_F {
    D2D_RECT_F {
        left,
        top,
        right,
        bottom,
    }
}

pub(super) const fn rgba(r: u8, g: u8, b: u8, a: f32) -> D2D1_COLOR_F {
    D2D1_COLOR_F {
        r: r as f32 / 255.0,
        g: g as f32 / 255.0,
        b: b as f32 / 255.0,
        a,
    }
}

pub(super) fn pt_in_rect(x: f32, y: f32, r: D2D_RECT_F) -> bool {
    x >= r.left && x <= r.right && y >= r.top && y <= r.bottom
}

pub(super) fn header_title_left(dev_mode: bool) -> f32 {
    if dev_mode {
        HEADER_TITLE_LEFT_DEV
    } else {
        HEADER_TITLE_LEFT_NORMAL
    }
}

pub(super) fn slider_x_to_volume(x: f32) -> f32 {
    ((x - SLIDER_TRACK_LEFT) / (SLIDER_TRACK_RIGHT - SLIDER_TRACK_LEFT)).clamp(0.0, 1.0)
}

pub(super) fn prog_x_to_fraction(x: f32) -> f32 {
    ((x - PROG_TRACK_LEFT) / (PROG_TRACK_RIGHT - PROG_TRACK_LEFT)).clamp(0.0, 1.0)
}

pub(super) fn format_duration(secs: f64) -> String {
    let total = secs.max(0.0).round() as u64;
    let h = total / 3600;
    let m = (total % 3600) / 60;
    let s = total % 60;
    if h > 0 {
        format!("{}:{:02}:{:02}", h, m, s)
    } else {
        format!("{}:{:02}", m, s)
    }
}

pub(super) fn format_bytes(bytes: u64) -> String {
    if bytes >= 1024 * 1024 {
        format!("{:.1} MB", bytes as f64 / (1024.0 * 1024.0))
    } else if bytes >= 1024 {
        format!("{} KB", bytes / 1024)
    } else {
        format!("{} B", bytes)
    }
}

#[derive(Clone, Copy, Debug)]
pub(super) struct WindowBackdropCaps {
    /// True when Windows 11 DWM handles native rounded corners & border.
    pub(super) native_corners: bool,
    /// True when Windows 11 22H2+ DWM handles native Acrylic backdrop blur.
    pub(super) native_acrylic: bool,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum HitZone {
    None,
    PinBtn,
    AppPrev,
    AppNext,
    AppAuto,
    PrevTrack,
    PlayPause,
    NextTrack,
    ProgressSlider,
    MuteBtn,
    VolumeSlider,
    HotkeyClose,
    HotkeyClear,
    HotkeyReset,
    HotkeySave,
    UpdateBadge,
    UpdateClose,
    UpdateLeft,
    UpdateMid,
    UpdateRight,
}

#[derive(Clone, Debug)]
pub(super) struct HotkeyEditorState {
    pub(super) draft: Option<Hotkey>,
    pub(super) live_modifiers: u32,
    pub(super) error: Option<String>,
}

pub(super) struct PaintParams<'a> {
    pub(super) snap: &'a AppSnapshot,
    pub(super) hover: HitZone,
    pub(super) pressed: HitZone,
    pub(super) is_pinned: bool,
    pub(super) dev_mode: bool,
    pub(super) backdrop: WindowBackdropCaps,
    pub(super) drag_vol_override: Option<f32>,
    pub(super) drag_prog_override: Option<f32>,
    pub(super) hotkey_editor: Option<&'a HotkeyEditorState>,
    pub(super) saved_hotkey: Option<Hotkey>,
    pub(super) hotkey_registered: bool,
    pub(super) update_view_open: bool,
    pub(super) update_snap: &'a UpdateSnapshot,
}
