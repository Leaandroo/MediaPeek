use windows::core::PCWSTR;
use windows::Win32::Foundation::{BOOL, HWND, LPARAM, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    CreateBitmap, CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, BITMAPINFO,
    BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS,
};
use windows::Win32::UI::Shell::{
    Shell_NotifyIconGetRect, Shell_NotifyIconW, NIF_ICON, NIF_INFO, NIF_MESSAGE, NIF_TIP,
    NIIF_INFO, NIIF_RESPECT_QUIET_TIME, NIM_ADD, NIM_DELETE, NIM_MODIFY, NOTIFYICONDATAW,
    NOTIFYICONIDENTIFIER,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreateIconIndirect, CreatePopupMenu, DestroyIcon, DestroyMenu, GetCursorPos,
    PostMessageW, SetForegroundWindow, TrackPopupMenu, HICON, ICONINFO, MF_CHECKED, MF_SEPARATOR,
    MF_STRING, MF_UNCHECKED, TPM_BOTTOMALIGN, TPM_LEFTALIGN, TPM_RIGHTBUTTON, WM_NULL,
};

use crate::icon_art::render_app_icon_argb;
use crate::to_wide_null;

pub const WM_APP_TRAY: u32 = 0x8000 + 1;
const TRAY_ICON_ID: u32 = 1001;

pub const IDM_PREV: usize = 2003;
pub const IDM_PLAY_PAUSE: usize = 2004;
pub const IDM_NEXT: usize = 2005;
pub const IDM_AUTOSTART: usize = 2006;
pub const IDM_EXIT: usize = 2007;
pub const IDM_HOTKEY: usize = 2008;
pub const IDM_CHECK_UPDATES: usize = 2009;
pub const IDM_AUTO_UPDATE: usize = 2010;

pub struct TrayIcon {
    hwnd: HWND,
    icon_idle: HICON,
    icon_playing: HICON,
    showing_playing: bool,
    last_tooltip: String,
    added: bool,
}

impl TrayIcon {
    pub fn new(hwnd: HWND) -> Self {
        let icon_idle = create_tray_hicon(false);
        let icon_playing = create_tray_hicon(true);
        let mut tray = Self {
            hwnd,
            icon_idle,
            icon_playing,
            showing_playing: false,
            last_tooltip: String::new(),
            added: false,
        };
        tray.add("MediaPeek — Control multimedia");
        tray
    }

    pub fn add(&mut self, tooltip: &str) {
        let mut nid = self.base_nid();
        nid.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP;
        nid.uCallbackMessage = WM_APP_TRAY;
        nid.hIcon = if self.showing_playing {
            self.icon_playing
        } else {
            self.icon_idle
        };
        write_tooltip(&mut nid.szTip, tooltip);
        unsafe {
            let _ = Shell_NotifyIconW(NIM_ADD, &nid);
        }
        self.last_tooltip = tooltip.to_string();
        self.added = true;
    }

    pub fn update(&mut self, is_playing: bool, tooltip: &str) {
        if !self.added {
            self.add(tooltip);
            return;
        }
        if self.showing_playing == is_playing && self.last_tooltip == tooltip {
            return;
        }
        self.showing_playing = is_playing;
        self.last_tooltip = tooltip.to_string();

        let mut nid = self.base_nid();
        nid.uFlags = NIF_ICON | NIF_TIP;
        nid.hIcon = if is_playing {
            self.icon_playing
        } else {
            self.icon_idle
        };
        write_tooltip(&mut nid.szTip, tooltip);
        unsafe {
            let _ = Shell_NotifyIconW(NIM_MODIFY, &nid);
        }
    }

    pub fn show_balloon(&self, title: &str, body: &str) {
        if !self.added {
            return;
        }
        let mut nid = self.base_nid();
        nid.uFlags = NIF_INFO;
        nid.dwInfoFlags = NIIF_INFO | NIIF_RESPECT_QUIET_TIME;
        write_wide_buf(&mut nid.szInfoTitle, title);
        write_wide_buf(&mut nid.szInfo, body);
        unsafe {
            let _ = Shell_NotifyIconW(NIM_MODIFY, &nid);
        }
    }

    pub fn get_rect(&self) -> Option<RECT> {
        let ident = NOTIFYICONIDENTIFIER {
            cbSize: std::mem::size_of::<NOTIFYICONIDENTIFIER>() as u32,
            hWnd: self.hwnd,
            uID: TRAY_ICON_ID,
            ..Default::default()
        };
        unsafe { Shell_NotifyIconGetRect(&ident).ok() }
    }

    fn base_nid(&self) -> NOTIFYICONDATAW {
        NOTIFYICONDATAW {
            cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: self.hwnd,
            uID: TRAY_ICON_ID,
            ..Default::default()
        }
    }
}

pub fn show_context_menu(
    hwnd: HWND,
    is_playing: bool,
    autostart_enabled: bool,
    hotkey_label: &str,
    auto_update_enabled: bool,
    available_update_version: Option<&str>,
) {
    unsafe {
        let Ok(menu) = CreatePopupMenu() else {
            return;
        };

        append_item(menu, MF_STRING, IDM_PREV, "Anterior");
        let pp_text = if is_playing { "Pausar" } else { "Reproducir" };
        append_item(menu, MF_STRING, IDM_PLAY_PAUSE, pp_text);
        append_item(menu, MF_STRING, IDM_NEXT, "Siguiente");

        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());

        let hotkey_text = format!("Atajo global ({})...", hotkey_label);
        append_item(menu, MF_STRING, IDM_HOTKEY, &hotkey_text);

        let auto_flags = MF_STRING
            | if autostart_enabled {
                MF_CHECKED
            } else {
                MF_UNCHECKED
            };
        append_item(menu, auto_flags, IDM_AUTOSTART, "Iniciar con Windows");

        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());

        let update_label = match available_update_version {
            Some(v) => format!("Actualizar a v{}...", v),
            None => "Buscar actualizaciones...".to_string(),
        };
        append_item(menu, MF_STRING, IDM_CHECK_UPDATES, &update_label);

        let auto_upd_flags = MF_STRING
            | if auto_update_enabled {
                MF_CHECKED
            } else {
                MF_UNCHECKED
            };
        append_item(
            menu,
            auto_upd_flags,
            IDM_AUTO_UPDATE,
            "Actualizaciones automáticas",
        );

        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
        append_item(menu, MF_STRING, IDM_EXIT, "Salir");

        let mut pt = POINT::default();
        let _ = GetCursorPos(&mut pt);
        let _ = SetForegroundWindow(hwnd);
        let _ = TrackPopupMenu(
            menu,
            TPM_LEFTALIGN | TPM_BOTTOMALIGN | TPM_RIGHTBUTTON,
            pt.x,
            pt.y,
            0,
            hwnd,
            None,
        );
        let _ = PostMessageW(hwnd, WM_NULL, WPARAM(0), LPARAM(0));
        let _ = DestroyMenu(menu);
    }
}

impl Drop for TrayIcon {
    fn drop(&mut self) {
        if self.added {
            let nid = self.base_nid();
            unsafe {
                let _ = Shell_NotifyIconW(NIM_DELETE, &nid);
            }
        }
        unsafe {
            if !self.icon_idle.is_invalid() {
                let _ = DestroyIcon(self.icon_idle);
            }
            if !self.icon_playing.is_invalid() {
                let _ = DestroyIcon(self.icon_playing);
            }
        }
    }
}

unsafe fn append_item(
    menu: windows::Win32::UI::WindowsAndMessaging::HMENU,
    flags: windows::Win32::UI::WindowsAndMessaging::MENU_ITEM_FLAGS,
    id: usize,
    text: &str,
) {
    let wide = to_wide_null(text);
    let _ = AppendMenuW(menu, flags, id, PCWSTR(wide.as_ptr()));
}

fn write_tooltip(dst: &mut [u16; 128], text: &str) {
    write_wide_buf(dst, text);
}

fn write_wide_buf(dst: &mut [u16], text: &str) {
    dst.fill(0);
    if dst.is_empty() {
        return;
    }
    let max_chars = dst.len() - 1;
    for (slot, ch) in dst[..max_chars].iter_mut().zip(text.encode_utf16()) {
        *slot = ch;
    }
}

/// Renders a crisp 32x32 ARGB system tray icon using the shared Peek Card art
/// (plus a green active indicator when playing).
fn create_tray_hicon(playing: bool) -> HICON {
    const SIZE: usize = 32;
    let pixels = render_app_icon_argb(SIZE, playing, playing);

    unsafe {
        let bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: SIZE as i32,
                biHeight: -(SIZE as i32), // top-down DIB
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };

        let hdc = CreateCompatibleDC(None);
        let mut bits: *mut std::ffi::c_void = std::ptr::null_mut();
        let hbm_color = match CreateDIBSection(hdc, &bmi, DIB_RGB_COLORS, &mut bits, None, 0) {
            Ok(h) => h,
            Err(_) => {
                let _ = DeleteDC(hdc);
                return HICON::default();
            }
        };

        if !bits.is_null() {
            std::ptr::copy_nonoverlapping(pixels.as_ptr(), bits as *mut u32, pixels.len());
        }

        let mask_bits = [0u8; (SIZE * SIZE) / 8];
        let hbm_mask = CreateBitmap(
            SIZE as i32,
            SIZE as i32,
            1,
            1,
            Some(mask_bits.as_ptr() as *const std::ffi::c_void),
        );

        let info = ICONINFO {
            fIcon: BOOL(1),
            xHotspot: 0,
            yHotspot: 0,
            hbmMask: hbm_mask,
            hbmColor: hbm_color,
        };
        let hicon = CreateIconIndirect(&info).unwrap_or_default();

        let _ = DeleteObject(hbm_color);
        let _ = DeleteObject(hbm_mask);
        let _ = DeleteDC(hdc);
        hicon
    }
}
