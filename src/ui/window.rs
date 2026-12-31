use std::sync::Arc;

use windows::core::w;
use windows::Win32::Foundation::{BOOL, COLORREF, HINSTANCE, HWND, LPARAM, POINT, RECT};
use windows::Win32::Graphics::Dwm::{
    DwmExtendFrameIntoClientArea, DwmSetWindowAttribute, DWMWINDOWATTRIBUTE, DWMWA_BORDER_COLOR,
    DWMWA_SYSTEMBACKDROP_TYPE, DWMWA_USE_IMMERSIVE_DARK_MODE, DWMWA_WINDOW_CORNER_PREFERENCE,
    DWMWCP_DONOTROUND, DWMWCP_ROUND,
};
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MonitorFromPoint, MONITORINFO, MONITOR_DEFAULTTONEAREST,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Controls::MARGINS;
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DispatchMessageW, GetMessageW, LoadCursorW, RegisterClassExW,
    RegisterWindowMessageW, SystemParametersInfoW, TranslateMessage, CS_DBLCLKS, CS_HREDRAW,
    CS_VREDRAW, IDC_ARROW, IDC_HAND, MSG, SPI_GETWORKAREA, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS,
    WNDCLASSEXW, WS_CLIPCHILDREN, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
};

use crate::audio_media::{spawn_media_worker, AppSnapshot, MediaCommand};
use crate::hotkey;
use crate::tray::TrayIcon;
use crate::updater::UpdateManager;

use super::actions::do_show_popup;
use super::layout::{
    HitZone, WindowBackdropCaps, CARD_H, CARD_W, WINDOW_CLASS_NAME, WINDOW_CLASS_NAME_DEV,
};
use super::render::Renderer;
use super::state::{init_app, take_app, AppState};
use super::wndproc::wnd_proc;

pub fn run_app(
    force_win10: bool,
    start_minimized: bool,
    dev_mode: bool,
) -> windows::core::Result<()> {
    unsafe {
        let hinstance: HINSTANCE = GetModuleHandleW(None)?.into();
        let class_name = if dev_mode {
            WINDOW_CLASS_NAME_DEV
        } else {
            WINDOW_CLASS_NAME
        };
        let window_title = if dev_mode {
            w!("MediaPeek (dev)")
        } else {
            w!("MediaPeek")
        };

        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            style: CS_HREDRAW | CS_VREDRAW | CS_DBLCLKS,
            lpfnWndProc: Some(wnd_proc),
            hInstance: hinstance,
            hCursor: LoadCursorW(None, IDC_ARROW)?,
            lpszClassName: class_name,
            ..Default::default()
        };
        RegisterClassExW(&wc);

        let hwnd = CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_TOPMOST,
            class_name,
            window_title,
            WS_POPUP | WS_CLIPCHILDREN,
            0,
            0,
            CARD_W as i32,
            CARD_H as i32,
            None,
            None,
            hinstance,
            None,
        )?;

        let backdrop = apply_fluent_window_style(hwnd, force_win10);

        let renderer = Renderer::new()?;
        let mut tray = TrayIcon::new(hwnd);
        if dev_mode {
            tray.update(false, "[dev] MediaPeek — Control multimedia");
        }
        let media = spawn_media_worker(hwnd.0 as isize);
        let updater = UpdateManager::start(hwnd.0 as isize);
        let update_snap = updater.snapshot();
        let taskbar_created_msg = RegisterWindowMessageW(w!("TaskbarCreated"));
        let saved_hotkey = hotkey::load_hotkey();
        let hotkey_registered = saved_hotkey
            .map(|hk| hotkey::register(hwnd, hk))
            .unwrap_or(false);

        let initial_snapshot = media
            .state
            .lock()
            .map(|g| Arc::clone(&g))
            .unwrap_or_else(|_| Arc::new(AppSnapshot::default()));
        let cursor_hand = LoadCursorW(None, IDC_HAND).unwrap_or_default();

        init_app(AppState {
            hwnd,
            tray,
            media,
            renderer,
            snapshot: initial_snapshot,
            cursor_hand,
            visible: false,
            pinned: false,
            dev_mode,
            backdrop,
            custom_pos: None,
            hover: HitZone::None,
            pressed: HitZone::None,
            dragging_volume: false,
            drag_vol: None,
            dragging_progress: false,
            drag_prog: None,
            dragging_window: false,
            drag_start_cursor: POINT::default(),
            drag_start_win: POINT::default(),
            tracking_mouse: false,
            last_deactivate_hide: None,
            taskbar_created_msg,
            hotkey: saved_hotkey,
            hotkey_registered,
            hotkey_editor: None,
            updater,
            update_snap,
            update_view_open: false,
        });

        // Show popup on manual launch, but stay hidden in the system tray when
        // launched minimized (e.g. Windows startup with `--minimized`).
        if !start_minimized {
            do_show_popup();
        }

        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }

        hotkey::unregister(hwnd);

        if let Some(app) = take_app() {
            app.updater.shutdown();
            let _ = app.media.tx.send(MediaCommand::Shutdown);
            drop(app);
        }

        Ok(())
    }
}

unsafe fn apply_fluent_window_style(hwnd: HWND, force_win10: bool) -> WindowBackdropCaps {
    // Dark mode (Win10 2004+ / Win11 = attr 20, fallback to Win10 1809-1909 = attr 19)
    let dark = BOOL(1);
    if DwmSetWindowAttribute(
        hwnd,
        DWMWA_USE_IMMERSIVE_DARK_MODE,
        &dark as *const _ as *const std::ffi::c_void,
        std::mem::size_of::<BOOL>() as u32,
    )
    .is_err()
    {
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWINDOWATTRIBUTE(19),
            &dark as *const _ as *const std::ffi::c_void,
            std::mem::size_of::<BOOL>() as u32,
        );
    }

    let (native_corners, native_acrylic) = if force_win10 {
        // Preview/force Windows 10 visual mode even on Windows 11 by disabling Win11 DWM extras
        let no_round = DWMWCP_DONOTROUND;
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_WINDOW_CORNER_PREFERENCE,
            &no_round as *const _ as *const std::ffi::c_void,
            std::mem::size_of_val(&no_round) as u32,
        );
        let no_border = COLORREF(0xFFFFFFFE); // DWMWA_COLOR_NONE
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_BORDER_COLOR,
            &no_border as *const _ as *const std::ffi::c_void,
            std::mem::size_of::<COLORREF>() as u32,
        );
        let no_backdrop: i32 = 1; // DWMSBT_NONE
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_SYSTEMBACKDROP_TYPE,
            &no_backdrop as *const _ as *const std::ffi::c_void,
            std::mem::size_of::<i32>() as u32,
        );
        (false, false)
    } else {
        // Windows 11 rounded corners (returns Err on Windows 10 -> triggers D2D rounded fallback)
        let corner = DWMWCP_ROUND;
        let corners_ok = DwmSetWindowAttribute(
            hwnd,
            DWMWA_WINDOW_CORNER_PREFERENCE,
            &corner as *const _ as *const std::ffi::c_void,
            std::mem::size_of_val(&corner) as u32,
        )
        .is_ok();

        if corners_ok {
            // Subtle crisp border color (COLORREF is 0x00BBGGRR)
            let border_col = COLORREF(0x0046423E);
            let _ = DwmSetWindowAttribute(
                hwnd,
                DWMWA_BORDER_COLOR,
                &border_col as *const _ as *const std::ffi::c_void,
                std::mem::size_of::<COLORREF>() as u32,
            );
        }

        // Windows 11 22H2+ Acrylic backdrop (DWMSBT_TRANSIENTWINDOW = 3; returns Err on Win10 / Win11 21H2)
        let backdrop: i32 = 3;
        let acrylic_ok = DwmSetWindowAttribute(
            hwnd,
            DWMWA_SYSTEMBACKDROP_TYPE,
            &backdrop as *const _ as *const std::ffi::c_void,
            std::mem::size_of::<i32>() as u32,
        )
        .is_ok();

        (corners_ok, acrylic_ok)
    };

    // Extend DWM glass into full client area so Direct2D premultiplied alpha works on BOTH
    // Windows 11 (Acrylic behind) and Windows 10 (true anti-aliased transparent rounded corners)
    let margins = MARGINS {
        cxLeftWidth: -1,
        cxRightWidth: -1,
        cyTopHeight: -1,
        cyBottomHeight: -1,
    };
    let _ = DwmExtendFrameIntoClientArea(hwnd, &margins);

    WindowBackdropCaps {
        native_corners,
        native_acrylic,
    }
}

pub(super) fn get_window_dpi(hwnd: HWND) -> f32 {
    let dpi = unsafe { GetDpiForWindow(hwnd) };
    if dpi == 0 {
        96.0
    } else {
        dpi as f32
    }
}

pub(super) fn default_tray_position(tray: &TrayIcon, scale: f32, pw: i32, ph: i32) -> (i32, i32) {
    let margin = (10.0 * scale).round() as i32;
    unsafe {
        let mut work = RECT::default();
        let _ = SystemParametersInfoW(
            SPI_GETWORKAREA,
            0,
            Some(&mut work as *mut _ as *mut std::ffi::c_void),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        );

        if let Some(icon_rc) = tray.get_rect() {
            let icon_cx = (icon_rc.left + icon_rc.right) / 2;
            let icon_cy = (icon_rc.top + icon_rc.bottom) / 2;
            // Only anchor to icon rect if it looks like a valid taskbar rect
            if icon_rc.right > icon_rc.left && icon_rc.bottom > icon_rc.top {
                let mon_work = monitor_work_area_for_point(POINT {
                    x: icon_cx,
                    y: icon_cy,
                })
                .unwrap_or(work);
                let min_x = mon_work.left + margin;
                let max_x = (mon_work.right - pw - margin).max(min_x);
                let x = (icon_cx - pw / 2).clamp(min_x, max_x);
                let y = (mon_work.bottom - ph - margin).max(mon_work.top + margin);
                return (x, y);
            }
        }

        let x = (work.right - pw - margin).max(work.left);
        let y = (work.bottom - ph - margin).max(work.top);
        (x, y)
    }
}

unsafe fn monitor_work_area_for_point(pt: POINT) -> Option<RECT> {
    let hmon = MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST);
    let mut mi = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    if GetMonitorInfoW(hmon, &mut mi).as_bool() {
        Some(mi.rcWork)
    } else {
        None
    }
}

pub(super) fn clamp_to_monitor_work_area(x: i32, y: i32, w: i32, h: i32) -> (i32, i32) {
    let center = POINT {
        x: x + w / 2,
        y: y + h / 2,
    };
    if let Some(work) = unsafe { monitor_work_area_for_point(center) } {
        let cx = x.clamp(work.left, (work.right - w).max(work.left));
        let cy = y.clamp(work.top, (work.bottom - h).max(work.top));
        (cx, cy)
    } else {
        (x, y)
    }
}

pub(super) fn lparam_to_xy(lparam: LPARAM) -> (i32, i32) {
    let x = (lparam.0 & 0xFFFF) as i16 as i32;
    let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
    (x, y)
}
