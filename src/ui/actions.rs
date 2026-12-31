use std::time::{Duration, Instant};

use windows::Win32::Graphics::Gdi::InvalidateRect;
use windows::Win32::UI::WindowsAndMessaging::{
    SetForegroundWindow, SetWindowPos, ShowWindow, HWND_TOPMOST, SWP_NOACTIVATE, SW_HIDE, SW_SHOW,
};

use crate::audio_media::MediaCommand;
use crate::hotkey;
use crate::startup;
use crate::updater::{self, UpdatePhase};

use super::layout::{HitZone, HotkeyEditorState};
use super::state::{with_app, with_app_mut};

/// Re-entrancy-safe window positioning (never holds APP borrow across SetWindowPos).
pub(super) fn do_position_window() {
    let Some((hwnd, x, y, pw, ph)) = with_app(|app| app.compute_window_rect()) else {
        return;
    };
    unsafe {
        let _ = SetWindowPos(hwnd, HWND_TOPMOST, x, y, pw, ph, SWP_NOACTIVATE);
    }
    with_app_mut(|app| {
        app.renderer.resize(hwnd, pw as u32, ph as u32);
    });
}

/// Re-entrancy-safe show (never holds APP borrow across SetWindowPos/ShowWindow/SetForegroundWindow).
pub(super) fn do_show_popup() {
    let Some(hwnd) = with_app_mut(|app| {
        app.visible = true;
        app.last_deactivate_hide = None;
        let _ = app.media.tx.send(MediaCommand::SetFastPolling(true));
        app.hwnd
    }) else {
        return;
    };
    do_position_window();
    unsafe {
        let _ = ShowWindow(hwnd, SW_SHOW);
        let _ = SetForegroundWindow(hwnd);
        let _ = InvalidateRect(hwnd, None, false);
    }
}

/// Re-entrancy-safe hide (never holds APP borrow across ShowWindow).
pub(super) fn do_hide_popup(from_deactivate: bool) {
    let hwnd = with_app_mut(|app| {
        if !app.visible {
            return None;
        }
        app.visible = false;
        app.hover = HitZone::None;
        app.pressed = HitZone::None;
        app.dragging_volume = false;
        app.drag_vol = None;
        app.dragging_progress = false;
        app.drag_prog = None;
        app.dragging_window = false;
        if from_deactivate {
            app.last_deactivate_hide = Some(Instant::now());
        }
        let _ = app.media.tx.send(MediaCommand::SetFastPolling(false));
        Some(app.hwnd)
    })
    .flatten();

    if let Some(hwnd) = hwnd {
        unsafe {
            let _ = ShowWindow(hwnd, SW_HIDE);
        }
    }
}

pub(super) fn do_toggle_popup_from_tray() {
    enum Action {
        Hide,
        CancelEditorAndHide,
        Show,
        Ignore,
    }
    let action = with_app_mut(|app| {
        if app.visible {
            if app.hotkey_editor.is_some() {
                return Action::CancelEditorAndHide;
            }
            return Action::Hide;
        }
        if let Some(t) = app.last_deactivate_hide {
            if t.elapsed() < Duration::from_millis(240) {
                app.last_deactivate_hide = None;
                return Action::Ignore;
            }
        }
        Action::Show
    })
    .unwrap_or(Action::Ignore);

    match action {
        Action::Hide => do_hide_popup(false),
        Action::CancelEditorAndHide => {
            do_cancel_hotkey_editor();
            do_hide_popup(false);
        }
        Action::Show => do_show_popup(),
        Action::Ignore => {}
    }
}

pub(super) fn do_toggle_popup_from_hotkey() {
    enum Action {
        Hide,
        Show,
        Ignore,
    }
    let action = with_app(|app| {
        if app.hotkey_editor.is_some() {
            return Action::Ignore;
        }
        if app.visible {
            Action::Hide
        } else {
            Action::Show
        }
    })
    .unwrap_or(Action::Ignore);

    match action {
        Action::Hide => do_hide_popup(false),
        Action::Show => do_show_popup(),
        Action::Ignore => {}
    }
}

/// Re-entrancy-safe transition into the inline hotkey editor.
/// Unregisters the active hotkey while capturing so pressing it doesn't toggle the popup.
pub(super) fn do_open_hotkey_editor() {
    let hwnd = with_app_mut(|app| {
        app.hotkey_editor = Some(HotkeyEditorState {
            draft: app.hotkey,
            live_modifiers: 0,
            error: None,
        });
        app.update_view_open = false;
        app.hover = HitZone::None;
        app.pressed = HitZone::None;
        app.dragging_volume = false;
        app.drag_vol = None;
        app.dragging_progress = false;
        app.drag_prog = None;
        app.dragging_window = false;
        app.hwnd
    });
    if let Some(hwnd) = hwnd {
        hotkey::unregister(hwnd);
        do_show_popup();
    }
}

/// Cancels hotkey editing and restores the previously saved global hotkey.
pub(super) fn do_cancel_hotkey_editor() {
    let Some((hwnd, saved)) = with_app_mut(|app| {
        app.hotkey_editor = None;
        app.hover = HitZone::None;
        app.pressed = HitZone::None;
        (app.hwnd, app.hotkey)
    }) else {
        return;
    };
    let registered = saved.map(|hk| hotkey::register(hwnd, hk)).unwrap_or(false);
    with_app_mut(|app| {
        app.hotkey_registered = registered;
        app.invalidate();
    });
}

/// Attempts to register and persist the draft hotkey from the inline editor.
pub(super) fn do_save_hotkey_editor() {
    let Some((hwnd, draft)) = with_app(|app| {
        app.hotkey_editor
            .as_ref()
            .map(|editor| (app.hwnd, editor.draft))
    })
    .flatten() else {
        return;
    };

    match draft {
        Some(hk) => {
            if hotkey::register(hwnd, hk) {
                let _ = hotkey::save_hotkey(Some(hk));
                with_app_mut(|app| {
                    app.hotkey = Some(hk);
                    app.hotkey_registered = true;
                    app.hotkey_editor = None;
                    app.hover = HitZone::None;
                    app.pressed = HitZone::None;
                    app.invalidate();
                });
            } else {
                with_app_mut(|app| {
                    if let Some(ref mut editor) = app.hotkey_editor {
                        editor.error = Some(format!(
                            "{} ya está en uso por otra app",
                            hk.display_string()
                        ));
                    }
                    app.invalidate();
                });
            }
        }
        None => {
            hotkey::unregister(hwnd);
            let _ = hotkey::save_hotkey(None);
            with_app_mut(|app| {
                app.hotkey = None;
                app.hotkey_registered = false;
                app.hotkey_editor = None;
                app.hover = HitZone::None;
                app.pressed = HitZone::None;
                app.invalidate();
            });
        }
    }
}

pub(super) fn do_open_update_view(trigger_check_if_idle: bool) {
    let was_editing_hotkey = with_app(|a| a.hotkey_editor.is_some()).unwrap_or(false);
    if was_editing_hotkey {
        do_cancel_hotkey_editor();
    }

    let should_show = with_app_mut(|app| {
        app.update_view_open = true;
        app.hover = HitZone::None;
        app.pressed = HitZone::None;
        app.dragging_volume = false;
        app.drag_vol = None;
        app.dragging_progress = false;
        app.drag_prog = None;
        app.dragging_window = false;
        if trigger_check_if_idle
            && app.update_snap.available.is_none()
            && !matches!(
                app.update_snap.phase,
                UpdatePhase::Checking
                    | UpdatePhase::Downloading { .. }
                    | UpdatePhase::Verifying { .. }
                    | UpdatePhase::Applying { .. }
            )
        {
            app.updater.check_now(true);
            app.update_snap = app.updater.snapshot();
        }
        true
    })
    .unwrap_or(false);

    if should_show {
        do_show_popup();
    }
}

pub(super) fn do_close_update_view() {
    with_app_mut(|app| {
        if !matches!(app.update_snap.phase, UpdatePhase::Applying { .. }) {
            app.update_view_open = false;
            app.hover = HitZone::None;
            app.pressed = HitZone::None;
            app.invalidate();
        }
    });
}

pub(super) fn do_open_context_menu() {
    let menu_state = with_app(|app| {
        let playing = app
            .snapshot
            .current()
            .map(|c| c.is_playing)
            .unwrap_or(false);
        let avail_ver = app
            .update_snap
            .available
            .as_ref()
            .map(|u| u.version.clone());
        (
            app.hwnd,
            playing,
            app.hotkey_menu_label(),
            updater::is_auto_update_enabled(),
            avail_ver,
        )
    });
    if let Some((h, playing, hotkey_label, auto_upd, avail_ver)) = menu_state {
        crate::tray::show_context_menu(
            h,
            playing,
            startup::is_autostart_enabled(),
            &hotkey_label,
            auto_upd,
            avail_ver.as_deref(),
        );
    }
}

pub(super) fn do_toggle_pin() {
    enum PostAction {
        None,
        Reposition,
        Show,
    }
    let (post, hwnd) = with_app_mut(|app| {
        app.pinned = !app.pinned;
        let act = if !app.pinned {
            app.custom_pos = None;
            if app.visible {
                PostAction::Reposition
            } else {
                PostAction::None
            }
        } else if !app.visible {
            PostAction::Show
        } else {
            PostAction::None
        };
        (act, Some(app.hwnd))
    })
    .unwrap_or((PostAction::None, None));

    match post {
        PostAction::Reposition => do_position_window(),
        PostAction::Show => do_show_popup(),
        PostAction::None => {}
    }
    if let Some(hwnd) = hwnd {
        unsafe {
            let _ = InvalidateRect(hwnd, None, false);
        }
    }
}
