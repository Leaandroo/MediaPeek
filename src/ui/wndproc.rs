use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{BeginPaint, EndPaint, InvalidateRect, PAINTSTRUCT};
use windows::Win32::UI::Controls::WM_MOUSELEAVE;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    ReleaseCapture, SetCapture, TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT, VK_DOWN, VK_ESCAPE,
    VK_LEFT, VK_M, VK_RIGHT, VK_SPACE, VK_UP,
};
use windows::Win32::UI::Shell::NIN_BALLOONUSERCLICK;
use windows::Win32::UI::WindowsAndMessaging::{
    DefWindowProcW, GetCursorPos, GetWindowRect, PostQuitMessage, SetCursor, SetForegroundWindow,
    SetWindowPos, HWND_TOPMOST, SWP_NOACTIVATE, SWP_NOSIZE, SWP_NOZORDER, WA_INACTIVE, WHEEL_DELTA,
    WM_ACTIVATE, WM_CHAR, WM_COMMAND, WM_DESTROY, WM_DPICHANGED, WM_ERASEBKGND, WM_HOTKEY,
    WM_KEYDOWN, WM_KEYUP, WM_LBUTTONDBLCLK, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE,
    WM_MOUSEWHEEL, WM_PAINT, WM_RBUTTONUP, WM_SETCURSOR, WM_SIZE, WM_SYSCHAR, WM_SYSKEYDOWN,
    WM_SYSKEYUP,
};

use crate::audio_media::{MediaCommand, WM_APP_STATE_UPDATED};
use crate::hotkey::{self, Hotkey, DEFAULT_HOTKEY, HOTKEY_ID};
use crate::startup;
use crate::tray::{
    IDM_AUTOSTART, IDM_AUTO_UPDATE, IDM_CHECK_UPDATES, IDM_EXIT, IDM_HOTKEY, IDM_NEXT,
    IDM_PLAY_PAUSE, IDM_PREV, WM_APP_TRAY,
};
use crate::updater::{
    self, UpdatePhase, WM_APP_UPDATE_READY_TO_EXIT, WM_APP_UPDATE_STATE,
};

use super::actions::{
    do_cancel_hotkey_editor, do_close_update_view, do_hide_popup, do_open_context_menu,
    do_open_hotkey_editor, do_open_update_view, do_position_window, do_save_hotkey_editor,
    do_show_popup, do_toggle_pin, do_toggle_popup_from_hotkey, do_toggle_popup_from_tray,
};
use super::layout::{prog_x_to_fraction, HitZone, PaintParams, WM_APP_SHOW_EXISTING};
use super::state::{with_app, with_app_mut};
use super::window::lparam_to_xy;

pub(super) unsafe extern "system" fn wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    // Handle custom TaskbarCreated message (Explorer restart)
    let is_taskbar_created =
        with_app(|a| a.taskbar_created_msg != 0 && msg == a.taskbar_created_msg).unwrap_or(false);
    if is_taskbar_created {
        with_app_mut(|app| {
            let tip = app.initial_tray_tooltip();
            app.tray.add(tip);
            app.sync_state_from_worker();
        });
        return LRESULT(0);
    }

    match msg {
        WM_ERASEBKGND => LRESULT(1),
        WM_PAINT => handle_paint(hwnd),
        WM_SIZE => {
            let w = (lparam.0 & 0xFFFF) as u32;
            let h = ((lparam.0 >> 16) & 0xFFFF) as u32;
            with_app_mut(|app| app.renderer.resize(hwnd, w, h));
            LRESULT(0)
        }
        WM_DPICHANGED => {
            do_position_window();
            let _ = InvalidateRect(hwnd, None, false);
            LRESULT(0)
        }
        WM_ACTIVATE => handle_activate(wparam),
        WM_APP_STATE_UPDATED => {
            with_app_mut(|app| app.sync_state_from_worker());
            LRESULT(0)
        }
        WM_APP_UPDATE_STATE => {
            with_app_mut(|app| app.sync_update_state());
            LRESULT(0)
        }
        WM_APP_UPDATE_READY_TO_EXIT => {
            PostQuitMessage(0);
            LRESULT(0)
        }
        WM_APP_SHOW_EXISTING => {
            do_show_popup();
            LRESULT(0)
        }
        crate::youtube_uia::WM_APP_RESTORE_FOCUS => {
            if with_app(|a| a.visible).unwrap_or(false) {
                let _ = SetForegroundWindow(hwnd);
            }
            LRESULT(0)
        }
        WM_HOTKEY => {
            if wparam.0 as i32 == HOTKEY_ID {
                do_toggle_popup_from_hotkey();
            }
            LRESULT(0)
        }
        WM_APP_TRAY => handle_tray_message(lparam),
        WM_RBUTTONUP => {
            let allow_menu = with_app(|a| {
                a.hotkey_editor.is_none()
                    && !a.update_view_open
                    && !a.dragging_window
                    && !a.dragging_volume
                    && !a.dragging_progress
            })
            .unwrap_or(false);
            if allow_menu {
                do_open_context_menu();
            }
            LRESULT(0)
        }
        WM_COMMAND => handle_command(wparam),
        WM_MOUSEMOVE => handle_mouse_move(hwnd, lparam),
        WM_MOUSELEAVE => handle_mouse_leave(),
        WM_SETCURSOR => handle_set_cursor(hwnd, msg, wparam, lparam),
        WM_LBUTTONDOWN => handle_lbutton_down(hwnd, lparam),
        WM_LBUTTONUP => handle_lbutton_up(lparam),
        WM_LBUTTONDBLCLK => handle_lbutton_dblclk(hwnd, lparam),
        WM_MOUSEWHEEL => handle_mouse_wheel(wparam),
        WM_KEYDOWN | WM_SYSKEYDOWN => handle_key_down(hwnd, msg, wparam, lparam),
        WM_KEYUP | WM_SYSKEYUP => handle_key_up(hwnd, msg, wparam, lparam),
        WM_CHAR | WM_SYSCHAR => {
            if with_app(|a| a.hotkey_editor.is_some()).unwrap_or(false) {
                LRESULT(0)
            } else {
                DefWindowProcW(hwnd, msg, wparam, lparam)
            }
        }
        WM_DESTROY => {
            PostQuitMessage(0);
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

unsafe fn handle_paint(hwnd: HWND) -> LRESULT {
    let mut ps = PAINTSTRUCT::default();
    let _ = BeginPaint(hwnd, &mut ps);
    with_app_mut(|app| {
        let params = PaintParams {
            snap: &app.snapshot,
            hover: app.hover,
            pressed: app.pressed,
            is_pinned: app.pinned,
            dev_mode: app.dev_mode,
            backdrop: app.backdrop,
            drag_vol_override: app.drag_vol,
            drag_prog_override: app.drag_prog,
            hotkey_editor: app.hotkey_editor.as_ref(),
            saved_hotkey: app.hotkey,
            hotkey_registered: app.hotkey_registered,
            update_view_open: app.update_view_open,
            update_snap: &app.update_snap,
        };
        app.renderer.paint(hwnd, &params);
    });
    let _ = EndPaint(hwnd, &ps);
    LRESULT(0)
}

fn handle_activate(wparam: WPARAM) -> LRESULT {
    let active_state = (wparam.0 & 0xFFFF) as u32;
    if active_state == WA_INACTIVE
        && !crate::youtube_uia::SUPPRESS_DEACTIVATE_HIDE.load(std::sync::atomic::Ordering::Acquire)
    {
        let should_hide = with_app(|a| {
            a.visible
                && !a.pinned
                && a.hotkey_editor.is_none()
                && !a.is_update_busy_foreground()
                && !a.dragging_window
                && !a.dragging_volume
                && !a.dragging_progress
        })
        .unwrap_or(false);
        if should_hide {
            do_hide_popup(true);
        }
    }
    LRESULT(0)
}

fn handle_tray_message(lparam: LPARAM) -> LRESULT {
    let mouse_msg = (lparam.0 & 0xFFFF) as u32;
    match mouse_msg {
        WM_LBUTTONUP => do_toggle_popup_from_tray(),
        WM_RBUTTONUP => do_open_context_menu(),
        NIN_BALLOONUSERCLICK => do_open_update_view(false),
        _ => {}
    }
    LRESULT(0)
}

unsafe fn handle_command(wparam: WPARAM) -> LRESULT {
    let id = wparam.0 & 0xFFFF;
    match id {
        IDM_PREV | IDM_PLAY_PAUSE | IDM_NEXT => {
            with_app(|app| {
                let cmd = match id {
                    IDM_PREV => MediaCommand::Previous,
                    IDM_PLAY_PAUSE => MediaCommand::PlayPause,
                    _ => MediaCommand::Next,
                };
                let _ = app.media.tx.send(cmd);
            });
        }
        IDM_HOTKEY => do_open_hotkey_editor(),
        IDM_AUTOSTART => {
            let enabled = startup::is_autostart_enabled();
            let _ = startup::set_autostart(!enabled);
        }
        IDM_CHECK_UPDATES => do_open_update_view(true),
        IDM_AUTO_UPDATE => {
            let next = !updater::is_auto_update_enabled();
            let _ = updater::set_auto_update_enabled(next);
            with_app_mut(|app| {
                app.update_snap.auto_update_enabled = next;
                if next {
                    app.updater.check_now(false);
                }
                if app.visible {
                    app.invalidate();
                }
            });
        }
        IDM_EXIT => PostQuitMessage(0),
        _ => {}
    }
    LRESULT(0)
}

unsafe fn handle_mouse_move(hwnd: HWND, lparam: LPARAM) -> LRESULT {
    let (px, py) = lparam_to_xy(lparam);
    let move_window_to = with_app_mut(|app| {
        if !app.tracking_mouse {
            let mut tme = TRACKMOUSEEVENT {
                cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                dwFlags: TME_LEAVE,
                hwndTrack: hwnd,
                dwHoverTime: 0,
            };
            let _ = TrackMouseEvent(&mut tme);
            app.tracking_mouse = true;
        }

        let scale = app.scale();
        let dx = px as f32 / scale;
        let dy = py as f32 / scale;

        if app.dragging_volume {
            app.update_slider_from_x(dx);
            return None;
        }
        if app.dragging_progress {
            app.update_progress_preview_from_x(dx);
            return None;
        }
        if app.dragging_window {
            let mut cur = POINT::default();
            let _ = GetCursorPos(&mut cur);
            let nx = app.drag_start_win.x + (cur.x - app.drag_start_cursor.x);
            let ny = app.drag_start_win.y + (cur.y - app.drag_start_cursor.y);
            app.custom_pos = Some((nx, ny));
            let mut pinned_changed = false;
            if !app.pinned
                && ((cur.x - app.drag_start_cursor.x).abs() > 6
                    || (cur.y - app.drag_start_cursor.y).abs() > 6)
            {
                app.pinned = true;
                pinned_changed = true;
            }
            return Some((nx, ny, pinned_changed));
        }

        let new_hover = app.hit_test(dx, dy);
        if new_hover != app.hover {
            app.hover = new_hover;
            app.invalidate();
        }
        None
    })
    .flatten();

    if let Some((nx, ny, pinned_changed)) = move_window_to {
        let _ = SetWindowPos(
            hwnd,
            HWND_TOPMOST,
            nx,
            ny,
            0,
            0,
            SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
        );
        if pinned_changed {
            let _ = InvalidateRect(hwnd, None, false);
        }
    }
    LRESULT(0)
}

fn handle_mouse_leave() -> LRESULT {
    with_app_mut(|app| {
        app.tracking_mouse = false;
        if !app.dragging_volume && !app.dragging_progress && app.hover != HitZone::None {
            app.hover = HitZone::None;
            app.invalidate();
        }
    });
    LRESULT(0)
}

unsafe fn handle_set_cursor(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let hand_cursor = with_app(|a| {
        if (a.hover != HitZone::None || a.dragging_volume || a.dragging_progress)
            && !a.cursor_hand.is_invalid()
        {
            Some(a.cursor_hand)
        } else {
            None
        }
    })
    .flatten();

    if let Some(hcur) = hand_cursor {
        SetCursor(hcur);
        return LRESULT(1);
    }
    DefWindowProcW(hwnd, msg, wparam, lparam)
}

unsafe fn handle_lbutton_down(hwnd: HWND, lparam: LPARAM) -> LRESULT {
    let (px, py) = lparam_to_xy(lparam);
    let need_capture = with_app_mut(|app| {
        let scale = app.scale();
        let dx = px as f32 / scale;
        let dy = py as f32 / scale;
        let zone = app.hit_test(dx, dy);
        app.pressed = zone;

        if zone == HitZone::VolumeSlider {
            app.dragging_volume = true;
            app.update_slider_from_x(dx);
        } else if zone == HitZone::ProgressSlider {
            app.dragging_progress = true;
            app.update_progress_preview_from_x(dx);
        } else if zone == HitZone::None {
            let mut cur = POINT::default();
            let _ = GetCursorPos(&mut cur);
            let mut wr = RECT::default();
            let _ = GetWindowRect(hwnd, &mut wr);
            app.dragging_window = true;
            app.drag_start_cursor = cur;
            app.drag_start_win = POINT {
                x: wr.left,
                y: wr.top,
            };
        } else {
            app.invalidate();
        }
        true
    })
    .unwrap_or(false);

    if need_capture {
        SetCapture(hwnd);
    }
    LRESULT(0)
}

unsafe fn handle_lbutton_up(lparam: LPARAM) -> LRESULT {
    let (px, py) = lparam_to_xy(lparam);
    let _ = ReleaseCapture();

    enum PostClick {
        None,
        TogglePin,
        CancelHotkey,
        SaveHotkey,
        OpenUpdateView,
        CloseUpdateView,
        OpenUrl(String),
    }

    let post_click = with_app_mut(|app| {
        if app.dragging_volume {
            app.dragging_volume = false;
            app.drag_vol = None;
            app.pressed = HitZone::None;
            app.invalidate();
            return PostClick::None;
        }
        if app.dragging_progress {
            let scale = app.scale();
            let dx = px as f32 / scale;
            let frac = prog_x_to_fraction(dx);
            app.dragging_progress = false;
            app.drag_prog = None;
            app.pressed = HitZone::None;
            let _ = app.media.tx.send(MediaCommand::SeekFraction(frac));
            app.invalidate();
            return PostClick::None;
        }
        if app.dragging_window {
            app.dragging_window = false;
            app.pressed = HitZone::None;
            app.invalidate();
            return PostClick::None;
        }

        let scale = app.scale();
        let dx = px as f32 / scale;
        let dy = py as f32 / scale;
        let release_zone = app.hit_test(dx, dy);
        let pressed_zone = app.pressed;
        app.pressed = HitZone::None;

        let mut post = PostClick::None;
        if release_zone == pressed_zone {
            match release_zone {
                HitZone::PinBtn => post = PostClick::TogglePin,
                HitZone::UpdateBadge => post = PostClick::OpenUpdateView,
                HitZone::UpdateClose => post = PostClick::CloseUpdateView,
                HitZone::UpdateLeft => match &app.update_snap.phase {
                    UpdatePhase::Available(info) => {
                        post = PostClick::OpenUrl(info.release_url.clone());
                    }
                    UpdatePhase::Error { release_url, .. } => {
                        post = PostClick::OpenUrl(release_url.clone());
                    }
                    _ => {}
                },
                HitZone::UpdateMid => match &app.update_snap.phase {
                    UpdatePhase::Available(_) => {
                        post = PostClick::CloseUpdateView;
                    }
                    UpdatePhase::UpToDate { .. }
                    | UpdatePhase::Idle
                    | UpdatePhase::Error { .. } => {
                        app.updater.check_now(true);
                        app.update_snap = app.updater.snapshot();
                    }
                    _ => {}
                },
                HitZone::UpdateRight => match &app.update_snap.phase {
                    UpdatePhase::Available(_) => {
                        app.updater.start_download_and_apply();
                        app.update_snap = app.updater.snapshot();
                    }
                    UpdatePhase::Downloading { .. } => {
                        app.updater.cancel_download();
                    }
                    UpdatePhase::Checking
                    | UpdatePhase::UpToDate { .. }
                    | UpdatePhase::Idle
                    | UpdatePhase::Error { .. } => {
                        post = PostClick::CloseUpdateView;
                    }
                    _ => {}
                },
                HitZone::HotkeyClose => post = PostClick::CancelHotkey,
                HitZone::HotkeySave => post = PostClick::SaveHotkey,
                HitZone::HotkeyClear => {
                    if let Some(ref mut editor) = app.hotkey_editor {
                        editor.draft = None;
                        editor.live_modifiers = 0;
                        editor.error = None;
                    }
                }
                HitZone::HotkeyReset => {
                    if let Some(ref mut editor) = app.hotkey_editor {
                        editor.draft = Some(DEFAULT_HOTKEY);
                        editor.live_modifiers = 0;
                        editor.error = None;
                    }
                }
                HitZone::AppPrev => {
                    let _ = app.media.tx.send(MediaCommand::SelectDelta(-1));
                }
                HitZone::AppNext => {
                    let _ = app.media.tx.send(MediaCommand::SelectDelta(1));
                }
                HitZone::AppAuto => {
                    let _ = app.media.tx.send(MediaCommand::EnableAutoFollow);
                }
                HitZone::PrevTrack => {
                    let _ = app.media.tx.send(MediaCommand::Previous);
                }
                HitZone::PlayPause => {
                    let _ = app.media.tx.send(MediaCommand::PlayPause);
                }
                HitZone::NextTrack => {
                    let _ = app.media.tx.send(MediaCommand::Next);
                }
                HitZone::MuteBtn => {
                    let _ = app.media.tx.send(MediaCommand::ToggleMute);
                }
                _ => {}
            }
        }
        app.invalidate();
        post
    })
    .unwrap_or(PostClick::None);

    match post_click {
        PostClick::TogglePin => do_toggle_pin(),
        PostClick::CancelHotkey => do_cancel_hotkey_editor(),
        PostClick::SaveHotkey => do_save_hotkey_editor(),
        PostClick::OpenUpdateView => do_open_update_view(false),
        PostClick::CloseUpdateView => do_close_update_view(),
        PostClick::OpenUrl(url) => updater::open_release_page(&url),
        PostClick::None => {}
    }
    LRESULT(0)
}

unsafe fn handle_lbutton_dblclk(hwnd: HWND, lparam: LPARAM) -> LRESULT {
    let (px, py) = lparam_to_xy(lparam);
    let reset_pos = with_app_mut(|app| {
        let scale = app.scale();
        let dx = px as f32 / scale;
        let dy = py as f32 / scale;
        if app.hit_test(dx, dy) == HitZone::None && dy < 36.0 {
            app.custom_pos = None;
            true
        } else {
            false
        }
    })
    .unwrap_or(false);

    if reset_pos {
        do_position_window();
        let _ = InvalidateRect(hwnd, None, false);
    }
    LRESULT(0)
}

fn handle_mouse_wheel(wparam: WPARAM) -> LRESULT {
    let delta = ((wparam.0 >> 16) as i16) as f32 / WHEEL_DELTA as f32;
    with_app(|app| {
        if app.hotkey_editor.is_none() && !app.update_view_open {
            let _ = app.media.tx.send(MediaCommand::AdjustVolume(delta * 0.05));
        }
    });
    LRESULT(0)
}

unsafe fn handle_key_down(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    let vk = wparam.0 as u32;
    enum KeyPost {
        None,
        Hide,
        CancelHotkey,
        CloseUpdate,
        PassToDef,
    }

    let post = with_app_mut(|app| {
        if let Some(ref mut editor) = app.hotkey_editor {
            let mods = hotkey::current_modifiers_pressed();
            if vk == VK_ESCAPE.0 as u32 && mods == 0 {
                return KeyPost::CancelHotkey;
            }
            if hotkey::is_modifier_vk(vk) {
                editor.live_modifiers = mods;
                editor.error = None;
                app.invalidate();
            } else {
                editor.live_modifiers = 0;
                if hotkey::is_valid_hotkey(mods, vk) {
                    editor.draft = Some(Hotkey {
                        modifiers: mods,
                        vk,
                    });
                    editor.error = None;
                } else {
                    editor.error =
                        Some("Usá Ctrl, Alt o Win + una tecla (o F1–F24)".to_string());
                }
                app.invalidate();
            }
            return KeyPost::None;
        }

        if msg == WM_SYSKEYDOWN {
            return KeyPost::PassToDef;
        }

        if app.update_view_open {
            if vk as u16 == VK_ESCAPE.0
                && !matches!(app.update_snap.phase, UpdatePhase::Applying { .. })
            {
                return KeyPost::CloseUpdate;
            }
            return KeyPost::None;
        }

        let vk16 = vk as u16;
        if vk16 == VK_ESCAPE.0 && !app.pinned {
            return KeyPost::Hide;
        } else if vk16 == VK_SPACE.0 {
            let _ = app.media.tx.send(MediaCommand::PlayPause);
        } else if vk16 == VK_LEFT.0 {
            let _ = app.media.tx.send(MediaCommand::Previous);
        } else if vk16 == VK_RIGHT.0 {
            let _ = app.media.tx.send(MediaCommand::Next);
        } else if vk16 == VK_UP.0 {
            let _ = app.media.tx.send(MediaCommand::AdjustVolume(0.05));
        } else if vk16 == VK_DOWN.0 {
            let _ = app.media.tx.send(MediaCommand::AdjustVolume(-0.05));
        } else if vk16 == VK_M.0 {
            let _ = app.media.tx.send(MediaCommand::ToggleMute);
        }
        KeyPost::None
    })
    .unwrap_or(KeyPost::None);

    match post {
        KeyPost::Hide => {
            do_hide_popup(false);
            LRESULT(0)
        }
        KeyPost::CancelHotkey => {
            do_cancel_hotkey_editor();
            LRESULT(0)
        }
        KeyPost::CloseUpdate => {
            do_close_update_view();
            LRESULT(0)
        }
        KeyPost::PassToDef => DefWindowProcW(hwnd, msg, wparam, lparam),
        KeyPost::None => LRESULT(0),
    }
}

unsafe fn handle_key_up(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    let handled = with_app_mut(|app| {
        if let Some(ref mut editor) = app.hotkey_editor {
            let mods = hotkey::current_modifiers_pressed();
            if editor.live_modifiers != mods {
                editor.live_modifiers = mods;
                app.invalidate();
            }
            true
        } else {
            false
        }
    })
    .unwrap_or(false);

    if handled {
        LRESULT(0)
    } else {
        DefWindowProcW(hwnd, msg, wparam, lparam)
    }
}
