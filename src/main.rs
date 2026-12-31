#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod audio_media;
mod hotkey;
mod icon_art;
mod startup;
mod tray;
mod ui;
mod updater;
mod vlc_http;
mod youtube_uia;

pub(crate) fn to_wide_null(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

use windows::core::w;
use windows::Win32::Foundation::{
    CloseHandle, GetLastError, ERROR_ALREADY_EXISTS, LPARAM, WPARAM,
};
use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED};
use windows::Win32::System::Threading::{
    CreateMutexW, GetStartupInfoW, STARTF_USESHOWWINDOW, STARTUPINFOW,
};
use windows::Win32::UI::HiDpi::{
    SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows::Win32::UI::WindowsAndMessaging::{
    FindWindowW, PostMessageW, SHOW_WINDOW_CMD, SW_FORCEMINIMIZE, SW_HIDE, SW_MINIMIZE,
    SW_SHOWMINIMIZED, SW_SHOWMINNOACTIVE,
};

fn started_minimized_by_shell() -> bool {
    unsafe {
        let mut si = STARTUPINFOW {
            cb: std::mem::size_of::<STARTUPINFOW>() as u32,
            ..Default::default()
        };
        GetStartupInfoW(&mut si);
        if (si.dwFlags & STARTF_USESHOWWINDOW).0 == 0 {
            return false;
        }
        matches!(
            SHOW_WINDOW_CMD(si.wShowWindow as i32),
            SW_HIDE | SW_MINIMIZE | SW_SHOWMINIMIZED | SW_SHOWMINNOACTIVE | SW_FORCEMINIMIZE
        )
    }
}

fn main() {
    unsafe {
        // Ensure crisp rendering on high-DPI / mixed-DPI monitors
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);

        let start_minimized = std::env::args().any(|a| {
            a.eq_ignore_ascii_case("--minimized")
                || a.eq_ignore_ascii_case("--tray")
                || a.eq_ignore_ascii_case("--background")
        }) || started_minimized_by_shell();

        let dev_mode = std::env::args().any(|a| a.eq_ignore_ascii_case("--dev"))
            || std::env::var("MEDIAPEEK_DEV")
                .map(|v| v == "1" || v.eq_ignore_ascii_case("true"))
                .unwrap_or(false);

        let mutex_name = if dev_mode {
            w!("Local\\MediaPeek_SingleInstance_Dev_v1")
        } else {
            w!("Local\\MediaPeek_SingleInstance_v1")
        };
        let window_class = if dev_mode {
            ui::WINDOW_CLASS_NAME_DEV
        } else {
            ui::WINDOW_CLASS_NAME
        };

        // Single-instance guard: if already running, bring the existing popup to view
        // (unless explicitly launched minimized, e.g. from Windows autostart).
        // Dev instances use a dedicated mutex & window class so they can run side-by-side
        // with an installed release build.
        let mutex = CreateMutexW(None, false, mutex_name);
        if GetLastError() == ERROR_ALREADY_EXISTS {
            if !start_minimized {
                if let Ok(existing) = FindWindowW(window_class, None) {
                    if !existing.is_invalid() {
                        let _ =
                            PostMessageW(existing, ui::WM_APP_SHOW_EXISTING, WPARAM(0), LPARAM(0));
                    }
                }
            }
            if let Ok(h) = mutex {
                let _ = CloseHandle(h);
            }
            return;
        }

        // Ensure any existing "Iniciar con Windows" entry launches minimized to the tray
        // (skip in --dev mode so debug runs never modify the installed autostart entry).
        if !dev_mode {
            startup::upgrade_autostart_if_needed();
        }

        let force_win10 = std::env::args().any(|a| a.eq_ignore_ascii_case("--win10"))
            || std::env::var("MEDIAPEEK_WIN10")
                .map(|v| v == "1" || v.eq_ignore_ascii_case("true"))
                .unwrap_or(false);

        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let _ = ui::run_app(force_win10, start_minimized, dev_mode);
        CoUninitialize();

        if let Ok(h) = mutex {
            let _ = CloseHandle(h);
        }
    }
}
