use std::cell::RefCell;
use std::sync::Arc;
use std::time::{Duration, Instant};

use windows::core::{w, Interface, PCWSTR};
use windows::Foundation::Numerics::Matrix3x2;
use windows::Win32::Foundation::{
    BOOL, COLORREF, HINSTANCE, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM,
};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_COLOR_F, D2D1_FIGURE_BEGIN_FILLED,
    D2D1_FIGURE_BEGIN_HOLLOW, D2D1_FIGURE_END_CLOSED, D2D1_FIGURE_END_OPEN, D2D1_PIXEL_FORMAT,
    D2D_POINT_2F, D2D_RECT_F, D2D_SIZE_U,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1CreateFactory, ID2D1Bitmap, ID2D1Factory, ID2D1Geometry, ID2D1HwndRenderTarget,
    ID2D1PathGeometry, ID2D1SolidColorBrush, ID2D1StrokeStyle, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
    D2D1_BITMAP_INTERPOLATION_MODE_LINEAR, D2D1_CAP_STYLE_ROUND, D2D1_DRAW_TEXT_OPTIONS_CLIP,
    D2D1_ELLIPSE, D2D1_FACTORY_TYPE_SINGLE_THREADED, D2D1_HWND_RENDER_TARGET_PROPERTIES,
    D2D1_LAYER_OPTIONS_NONE, D2D1_LAYER_PARAMETERS, D2D1_LINE_JOIN_ROUND,
    D2D1_PRESENT_OPTIONS_NONE, D2D1_QUADRATIC_BEZIER_SEGMENT, D2D1_RENDER_TARGET_PROPERTIES,
    D2D1_ROUNDED_RECT, D2D1_STROKE_STYLE_PROPERTIES,
};
use windows::Win32::Graphics::DirectWrite::{
    DWriteCreateFactory, IDWriteFactory, IDWriteTextFormat, IDWriteTextLayout,
    DWRITE_FACTORY_TYPE_SHARED, DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL,
    DWRITE_FONT_WEIGHT, DWRITE_FONT_WEIGHT_BOLD, DWRITE_FONT_WEIGHT_MEDIUM,
    DWRITE_FONT_WEIGHT_REGULAR, DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_LINE_METRICS,
    DWRITE_LINE_SPACING_METHOD_UNIFORM, DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
    DWRITE_PARAGRAPH_ALIGNMENT_NEAR, DWRITE_TEXT_ALIGNMENT, DWRITE_TEXT_ALIGNMENT_CENTER,
    DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_TEXT_ALIGNMENT_TRAILING, DWRITE_TEXT_METRICS,
    DWRITE_TRIMMING, DWRITE_TRIMMING_GRANULARITY_CHARACTER, DWRITE_WORD_WRAPPING_EMERGENCY_BREAK,
    DWRITE_WORD_WRAPPING_NO_WRAP,
};
use windows::Win32::Graphics::Dwm::{
    DwmExtendFrameIntoClientArea, DwmSetWindowAttribute, DWMWINDOWATTRIBUTE, DWMWA_BORDER_COLOR,
    DWMWA_SYSTEMBACKDROP_TYPE, DWMWA_USE_IMMERSIVE_DARK_MODE, DWMWA_WINDOW_CORNER_PREFERENCE,
    DWMWCP_DONOTROUND, DWMWCP_ROUND,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::Graphics::Gdi::{
    BeginPaint, EndPaint, GetMonitorInfoW, InvalidateRect, MonitorFromPoint, MONITORINFO,
    MONITOR_DEFAULTTONEAREST, PAINTSTRUCT,
};
use windows::Win32::Graphics::Imaging::{
    CLSID_WICImagingFactory, GUID_WICPixelFormat32bppPBGRA, IWICBitmapSource, IWICImagingFactory,
    WICBitmapDitherTypeNone, WICBitmapPaletteTypeCustom, WICDecodeMetadataCacheOnDemand,
};
use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Controls::{MARGINS, WM_MOUSELEAVE};
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    ReleaseCapture, SetCapture, TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT, VK_DOWN, VK_ESCAPE,
    VK_LEFT, VK_M, VK_RIGHT, VK_SPACE, VK_UP,
};
use windows::Win32::UI::Shell::{
    SHGetFileInfoW, NIN_BALLOONUSERCLICK, SHFILEINFOW, SHGFI_ICON, SHGFI_LARGEICON,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyIcon, DispatchMessageW, GetClientRect, GetCursorPos,
    GetMessageW, GetWindowRect, LoadCursorW, PostQuitMessage, PrivateExtractIconsW,
    RegisterClassExW, RegisterWindowMessageW, SetCursor, SetForegroundWindow, SetWindowPos,
    ShowWindow, SystemParametersInfoW, TranslateMessage, CS_DBLCLKS, CS_HREDRAW, CS_VREDRAW,
    HCURSOR, HICON, HWND_TOPMOST, IDC_ARROW, IDC_HAND, MSG, SPI_GETWORKAREA, SWP_NOACTIVATE,
    SWP_NOSIZE, SWP_NOZORDER, SW_HIDE, SW_SHOW, WA_INACTIVE, WHEEL_DELTA, WM_ACTIVATE, WM_CHAR,
    WM_COMMAND, WM_DESTROY, WM_DPICHANGED, WM_ERASEBKGND, WM_HOTKEY, WM_KEYDOWN, WM_KEYUP,
    WM_LBUTTONDBLCLK, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_PAINT,
    WM_RBUTTONUP, WM_SETCURSOR, WM_SIZE, WM_SYSCHAR, WM_SYSKEYDOWN, WM_SYSKEYUP, WNDCLASSEXW,
    WS_CLIPCHILDREN, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
};

use crate::audio_media::{
    spawn_media_worker, AppSnapshot, MediaAppItem, MediaCommand, MediaControllerHandle,
    WM_APP_STATE_UPDATED,
};
use crate::hotkey::{self, Hotkey, DEFAULT_HOTKEY, HOTKEY_ID};
use crate::startup;
use crate::to_wide_null;
use crate::tray::{
    TrayIcon, IDM_AUTOSTART, IDM_AUTO_UPDATE, IDM_CHECK_UPDATES, IDM_EXIT, IDM_HOTKEY, IDM_NEXT,
    IDM_PLAY_PAUSE, IDM_PREV, WM_APP_TRAY,
};
use crate::updater::{
    self, UpdateManager, UpdatePhase, UpdateSnapshot, CURRENT_VERSION, WM_APP_UPDATE_READY_TO_EXIT,
    WM_APP_UPDATE_STATE,
};

pub const WINDOW_CLASS_NAME: PCWSTR = w!("MediaPeekPopupClass");
pub const WM_APP_SHOW_EXISTING: u32 = 0x8000 + 30;

const CARD_W: f32 = 348.0;
const CARD_H: f32 = 230.0;

// Layout geometry in DIPs
const ART_RECT: D2D_RECT_F = rect(14.0, 52.0, 80.0, 118.0);
const PIN_BTN: D2D_RECT_F = rect(310.0, 8.0, 336.0, 32.0);
const APP_PREV_BTN: D2D_RECT_F = rect(218.0, 10.0, 238.0, 30.0);
const APP_NEXT_BTN: D2D_RECT_F = rect(278.0, 10.0, 298.0, 30.0);
const APP_COUNT_RECT: D2D_RECT_F = rect(238.0, 10.0, 278.0, 30.0);

const PREV_BTN: D2D_RECT_F = rect(108.0, 104.0, 140.0, 136.0);
const PLAY_BTN: D2D_RECT_F = rect(154.0, 101.0, 192.0, 139.0);
const NEXT_BTN: D2D_RECT_F = rect(206.0, 104.0, 238.0, 136.0);

// Playback progress bar row
const PROG_TIME_LEFT: D2D_RECT_F = rect(14.0, 150.0, 56.0, 170.0);
const PROG_TIME_RIGHT: D2D_RECT_F = rect(292.0, 150.0, 334.0, 170.0);
const PROG_HIT: D2D_RECT_F = rect(58.0, 148.0, 290.0, 172.0);
const PROG_TRACK_LEFT: f32 = 62.0;
const PROG_TRACK_RIGHT: f32 = 286.0;
const PROG_TRACK_Y: f32 = 160.0;

// Volume bar row
const MUTE_BTN: D2D_RECT_F = rect(12.0, 188.0, 42.0, 218.0);
const SLIDER_HIT: D2D_RECT_F = rect(46.0, 188.0, 292.0, 218.0);
const SLIDER_TRACK_LEFT: f32 = 52.0;
const SLIDER_TRACK_RIGHT: f32 = 286.0;
const SLIDER_TRACK_Y: f32 = 203.0;
const VOL_PCT_RECT: D2D_RECT_F = rect(294.0, 190.0, 336.0, 216.0);

// Inline global hotkey editor layout
const HOTKEY_CLOSE_BTN: D2D_RECT_F = rect(310.0, 8.0, 336.0, 32.0);
const HOTKEY_BOX_RECT: D2D_RECT_F = rect(20.0, 68.0, 328.0, 124.0);
const HOTKEY_CLEAR_BTN: D2D_RECT_F = rect(18.0, 180.0, 114.0, 212.0);
const HOTKEY_RESET_BTN: D2D_RECT_F = rect(122.0, 180.0, 226.0, 212.0);
const HOTKEY_SAVE_BTN: D2D_RECT_F = rect(234.0, 180.0, 330.0, 212.0);

// Inline update panel & header badge layout
const UPDATE_BADGE_SINGLE_RECT: D2D_RECT_F = rect(248.0, 10.0, 304.0, 30.0);
const UPDATE_BADGE_MULTI_RECT: D2D_RECT_F = rect(186.0, 10.0, 212.0, 30.0);
const UPDATE_CLOSE_BTN: D2D_RECT_F = rect(310.0, 8.0, 336.0, 32.0);
const UPDATE_CARD_RECT: D2D_RECT_F = rect(18.0, 62.0, 330.0, 166.0);
const UPDATE_BTN_LEFT: D2D_RECT_F = rect(18.0, 180.0, 114.0, 212.0);
const UPDATE_BTN_MID: D2D_RECT_F = rect(122.0, 180.0, 226.0, 212.0);
const UPDATE_BTN_RIGHT: D2D_RECT_F = rect(234.0, 180.0, 330.0, 212.0);

const fn rect(left: f32, top: f32, right: f32, bottom: f32) -> D2D_RECT_F {
    D2D_RECT_F {
        left,
        top,
        right,
        bottom,
    }
}

const fn rgba(r: u8, g: u8, b: u8, a: f32) -> D2D1_COLOR_F {
    D2D1_COLOR_F {
        r: r as f32 / 255.0,
        g: g as f32 / 255.0,
        b: b as f32 / 255.0,
        a,
    }
}

fn pt_in_rect(x: f32, y: f32, r: D2D_RECT_F) -> bool {
    x >= r.left && x <= r.right && y >= r.top && y <= r.bottom
}

#[derive(Clone, Copy, Debug)]
struct WindowBackdropCaps {
    /// True when Windows 11 DWM handles native rounded corners & border.
    native_corners: bool,
    /// True when Windows 11 22H2+ DWM handles native Acrylic backdrop blur.
    native_acrylic: bool,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum HitZone {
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
struct HotkeyEditorState {
    draft: Option<Hotkey>,
    live_modifiers: u32,
    error: Option<String>,
}

const PREV_CX: f32 = (PREV_BTN.left + PREV_BTN.right) * 0.5;
const PREV_CY: f32 = (PREV_BTN.top + PREV_BTN.bottom) * 0.5;
const PLAY_CX: f32 = (PLAY_BTN.left + PLAY_BTN.right) * 0.5;
const PLAY_CY: f32 = (PLAY_BTN.top + PLAY_BTN.bottom) * 0.5;
const NEXT_CX: f32 = (NEXT_BTN.left + NEXT_BTN.right) * 0.5;
const NEXT_CY: f32 = (NEXT_BTN.top + NEXT_BTN.bottom) * 0.5;
const PIN_CX: f32 = 323.0;
const PIN_CY: f32 = 20.0;
const SPEAKER_CX: f32 = 27.0;
const SPEAKER_CY: f32 = SLIDER_TRACK_Y;

struct PaintParams<'a> {
    snap: &'a AppSnapshot,
    hover: HitZone,
    pressed: HitZone,
    is_pinned: bool,
    backdrop: WindowBackdropCaps,
    drag_vol_override: Option<f32>,
    drag_prog_override: Option<f32>,
    hotkey_editor: Option<&'a HotkeyEditorState>,
    saved_hotkey: Option<Hotkey>,
    hotkey_registered: bool,
    update_view_open: bool,
    update_snap: &'a UpdateSnapshot,
}

struct Renderer {
    dwrite_factory: IDWriteFactory,
    wic_factory: IWICImagingFactory,
    d2d_factory: ID2D1Factory,
    rt: Option<ID2D1HwndRenderTarget>,
    brush: Option<ID2D1SolidColorBrush>,
    stroke_round: ID2D1StrokeStyle,
    art_clip_geom: ID2D1Geometry,
    geom_play: ID2D1PathGeometry,
    geom_prev: ID2D1PathGeometry,
    geom_next: ID2D1PathGeometry,
    geom_pin_filled: ID2D1PathGeometry,
    geom_pin_outline: ID2D1PathGeometry,
    geom_speaker_cone: ID2D1PathGeometry,
    geom_wave_inner: ID2D1PathGeometry,
    geom_wave_outer: ID2D1PathGeometry,
    fmt_app: IDWriteTextFormat,
    fmt_title: IDWriteTextFormat,
    fmt_artist: IDWriteTextFormat,
    fmt_small_center: IDWriteTextFormat,
    fmt_time_left: IDWriteTextFormat,
    fmt_time_right: IDWriteTextFormat,
    fmt_pct: IDWriteTextFormat,
    fmt_hotkey_combo: IDWriteTextFormat,
    fmt_btn_center: IDWriteTextFormat,
    cached_thumb_id: u64,
    cached_thumb_bmp: Option<ID2D1Bitmap>,
    cached_icon_path: String,
    cached_icon_bmp: Option<ID2D1Bitmap>,
    cached_title_text: String,
    cached_title_layout: Option<IDWriteTextLayout>,
    cached_title_lines: u32,
}

impl Renderer {
    fn new() -> windows::core::Result<Self> {
        unsafe {
            let d2d_factory: ID2D1Factory =
                D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?;
            let dwrite_factory: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;
            let wic_factory: IWICImagingFactory =
                CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;

            let stroke_props = D2D1_STROKE_STYLE_PROPERTIES {
                startCap: D2D1_CAP_STYLE_ROUND,
                endCap: D2D1_CAP_STYLE_ROUND,
                lineJoin: D2D1_LINE_JOIN_ROUND,
                ..Default::default()
            };
            let stroke_round = d2d_factory.CreateStrokeStyle(&stroke_props, None)?;

            // Pre-build static device-independent geometries once instead of every frame
            let art_rr = D2D1_ROUNDED_RECT {
                rect: ART_RECT,
                radiusX: 10.0,
                radiusY: 10.0,
            };
            let art_clip_geom: ID2D1Geometry = d2d_factory
                .CreateRoundedRectangleGeometry(&art_rr)?
                .cast()?;
            let geom_play = build_play_geometry(&d2d_factory, PLAY_CX + 1.0, PLAY_CY)?;
            let geom_prev = build_skip_triangle_geometry(&d2d_factory, PREV_CX, PREV_CY, -1.0)?;
            let geom_next = build_skip_triangle_geometry(&d2d_factory, NEXT_CX, NEXT_CY, 1.0)?;
            let geom_pin_filled = build_pin_geometry(&d2d_factory, PIN_CX, PIN_CY, true)?;
            let geom_pin_outline = build_pin_geometry(&d2d_factory, PIN_CX, PIN_CY, false)?;
            let geom_speaker_cone = build_speaker_cone_geometry(&d2d_factory, SPEAKER_CX, SPEAKER_CY)?;
            let geom_wave_inner =
                build_wave_arc_geometry(&d2d_factory, SPEAKER_CX + 1.8, SPEAKER_CY, 3.2)?;
            let geom_wave_outer =
                build_wave_arc_geometry(&d2d_factory, SPEAKER_CX + 4.4, SPEAKER_CY, 5.2)?;

            let fmt_app = create_text_format(
                &dwrite_factory,
                11.5,
                DWRITE_FONT_WEIGHT_SEMI_BOLD,
                DWRITE_TEXT_ALIGNMENT_LEADING,
            )?;
            let fmt_title = create_wrapped_text_format(
                &dwrite_factory,
                13.8,
                DWRITE_FONT_WEIGHT_SEMI_BOLD,
                17.5,
                13.8,
            )?;
            let fmt_artist = create_text_format(
                &dwrite_factory,
                12.0,
                DWRITE_FONT_WEIGHT_REGULAR,
                DWRITE_TEXT_ALIGNMENT_LEADING,
            )?;
            let fmt_small_center = create_text_format(
                &dwrite_factory,
                11.0,
                DWRITE_FONT_WEIGHT_MEDIUM,
                DWRITE_TEXT_ALIGNMENT_CENTER,
            )?;
            let fmt_time_left = create_text_format(
                &dwrite_factory,
                10.5,
                DWRITE_FONT_WEIGHT_MEDIUM,
                DWRITE_TEXT_ALIGNMENT_LEADING,
            )?;
            let fmt_time_right = create_text_format(
                &dwrite_factory,
                10.5,
                DWRITE_FONT_WEIGHT_MEDIUM,
                DWRITE_TEXT_ALIGNMENT_TRAILING,
            )?;
            let fmt_pct = create_text_format(
                &dwrite_factory,
                11.5,
                DWRITE_FONT_WEIGHT_BOLD,
                DWRITE_TEXT_ALIGNMENT_TRAILING,
            )?;
            let fmt_hotkey_combo = create_text_format(
                &dwrite_factory,
                17.0,
                DWRITE_FONT_WEIGHT_SEMI_BOLD,
                DWRITE_TEXT_ALIGNMENT_CENTER,
            )?;
            let fmt_btn_center = create_text_format(
                &dwrite_factory,
                11.8,
                DWRITE_FONT_WEIGHT_SEMI_BOLD,
                DWRITE_TEXT_ALIGNMENT_CENTER,
            )?;

            Ok(Self {
                dwrite_factory,
                wic_factory,
                d2d_factory,
                rt: None,
                brush: None,
                stroke_round,
                art_clip_geom,
                geom_play,
                geom_prev,
                geom_next,
                geom_pin_filled,
                geom_pin_outline,
                geom_speaker_cone,
                geom_wave_inner,
                geom_wave_outer,
                fmt_app,
                fmt_title,
                fmt_artist,
                fmt_small_center,
                fmt_time_left,
                fmt_time_right,
                fmt_pct,
                fmt_hotkey_combo,
                fmt_btn_center,
                cached_thumb_id: 0,
                cached_thumb_bmp: None,
                cached_icon_path: String::new(),
                cached_icon_bmp: None,
                cached_title_text: String::new(),
                cached_title_layout: None,
                cached_title_lines: 1,
            })
        }
    }

    fn ensure_target(
        &mut self,
        hwnd: HWND,
    ) -> windows::core::Result<(ID2D1HwndRenderTarget, ID2D1SolidColorBrush)> {
        if let (Some(ref rt), Some(ref brush)) = (&self.rt, &self.brush) {
            return Ok((rt.clone(), brush.clone()));
        }
        unsafe {
            let mut rc = RECT::default();
            let _ = GetClientRect(hwnd, &mut rc);
            let w = (rc.right - rc.left).max(1) as u32;
            let h = (rc.bottom - rc.top).max(1) as u32;
            let dpi = get_window_dpi(hwnd);

            let rt_props = D2D1_RENDER_TARGET_PROPERTIES {
                pixelFormat: D2D1_PIXEL_FORMAT {
                    format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
                },
                dpiX: dpi,
                dpiY: dpi,
                ..Default::default()
            };
            let hwnd_props = D2D1_HWND_RENDER_TARGET_PROPERTIES {
                hwnd,
                pixelSize: D2D_SIZE_U {
                    width: w,
                    height: h,
                },
                presentOptions: D2D1_PRESENT_OPTIONS_NONE,
            };

            let rt = self
                .d2d_factory
                .CreateHwndRenderTarget(&rt_props, &hwnd_props)?;
            rt.SetDpi(dpi, dpi);
            let brush = rt.CreateSolidColorBrush(&rgba(255, 255, 255, 1.0), None)?;
            self.rt = Some(rt.clone());
            self.brush = Some(brush.clone());
            Ok((rt, brush))
        }
    }

    fn resize(&mut self, hwnd: HWND, width: u32, height: u32) {
        if let Some(ref rt) = self.rt {
            let dpi = get_window_dpi(hwnd);
            unsafe {
                let _ = rt.Resize(&D2D_SIZE_U {
                    width: width.max(1),
                    height: height.max(1),
                });
                rt.SetDpi(dpi, dpi);
            }
        }
    }

    fn discard_target(&mut self) {
        self.cached_thumb_bmp = None;
        self.cached_thumb_id = 0;
        self.cached_icon_bmp = None;
        self.cached_icon_path.clear();
        self.brush = None;
        self.rt = None;
    }

    unsafe fn wic_source_to_bitmap(
        &self,
        rt: &ID2D1HwndRenderTarget,
        source: &IWICBitmapSource,
    ) -> Option<ID2D1Bitmap> {
        let converter = self.wic_factory.CreateFormatConverter().ok()?;
        converter
            .Initialize(
                source,
                &GUID_WICPixelFormat32bppPBGRA,
                WICBitmapDitherTypeNone,
                None,
                0.0,
                WICBitmapPaletteTypeCustom,
            )
            .ok()?;
        rt.CreateBitmapFromWicBitmap(&converter, None).ok()
    }

    fn sync_app_icon(&mut self, rt: &ID2D1HwndRenderTarget, item: Option<&MediaAppItem>) {
        // Only needed when there's no album cover thumbnail
        if self.cached_thumb_bmp.is_some() {
            return;
        }
        let path = item.and_then(|i| i.exe_path.as_deref()).unwrap_or("");
        if path.is_empty() {
            self.cached_icon_path.clear();
            self.cached_icon_bmp = None;
            return;
        }
        if self.cached_icon_path.eq_ignore_ascii_case(path) {
            return;
        }
        self.cached_icon_path = path.to_string();
        self.cached_icon_bmp = None;

        unsafe {
            let wide = to_wide_null(path);
            let mut hicon = HICON::default();
            let mut icon_id = 0u32;

            // Try high-res 64x64 icon first (crisp on HiDPI displays, e.g. VLC cone!)
            let mut extracted = 0u32;
            if wide.len() <= 260 {
                let mut fixed = [0u16; 260];
                fixed[..wide.len()].copy_from_slice(&wide);
                extracted = PrivateExtractIconsW(
                    &fixed,
                    0,
                    64,
                    64,
                    Some(std::slice::from_mut(&mut hicon)),
                    Some(&mut icon_id),
                    0,
                );
            }

            if extracted == 0 || hicon.is_invalid() {
                let mut shfi = SHFILEINFOW::default();
                let res = SHGetFileInfoW(
                    PCWSTR(wide.as_ptr()),
                    windows::Win32::Storage::FileSystem::FILE_FLAGS_AND_ATTRIBUTES(0),
                    Some(&mut shfi),
                    std::mem::size_of::<SHFILEINFOW>() as u32,
                    SHGFI_ICON | SHGFI_LARGEICON,
                );
                if res != 0 && !shfi.hIcon.is_invalid() {
                    hicon = shfi.hIcon;
                }
            }

            if hicon.is_invalid() {
                return;
            }

            if let Ok(wic_bmp) = self.wic_factory.CreateBitmapFromHICON(hicon) {
                if let Ok(src) = wic_bmp.cast::<IWICBitmapSource>() {
                    self.cached_icon_bmp = self.wic_source_to_bitmap(rt, &src);
                }
            }

            let _ = DestroyIcon(hicon);
        }
    }

    fn sync_thumbnail(&mut self, rt: &ID2D1HwndRenderTarget, item: Option<&MediaAppItem>) {
        let Some(item) = item else {
            self.cached_thumb_id = 0;
            self.cached_thumb_bmp = None;
            return;
        };
        if item.thumbnail_id == self.cached_thumb_id {
            return;
        }
        self.cached_thumb_id = item.thumbnail_id;
        self.cached_thumb_bmp = None;

        let Some(ref bytes) = item.thumbnail_bytes else {
            return;
        };
        if bytes.is_empty() {
            return;
        }

        unsafe {
            let Ok(stream) = self.wic_factory.CreateStream() else {
                return;
            };
            if stream.InitializeFromMemory(bytes).is_err() {
                return;
            }
            let Ok(decoder) = self.wic_factory.CreateDecoderFromStream(
                &stream,
                std::ptr::null(),
                WICDecodeMetadataCacheOnDemand,
            ) else {
                return;
            };
            let Ok(frame) = decoder.GetFrame(0) else {
                return;
            };
            if let Ok(src) = frame.cast::<IWICBitmapSource>() {
                self.cached_thumb_bmp = self.wic_source_to_bitmap(rt, &src);
            }
        }
    }

    fn sync_title_layout(&mut self, title_str: &str) {
        if self.cached_title_layout.is_some() && self.cached_title_text == title_str {
            return;
        }
        if let Ok((layout, lines)) =
            unsafe { build_wrapped_clamped_layout(&self.dwrite_factory, &self.fmt_title, title_str, 240.0, 2) }
        {
            self.cached_title_text.clear();
            self.cached_title_text.push_str(title_str);
            self.cached_title_layout = Some(layout);
            self.cached_title_lines = lines;
        }
    }

    fn paint(&mut self, hwnd: HWND, params: &PaintParams<'_>) {
        let Ok((rt, brush)) = self.ensure_target(hwnd) else {
            return;
        };
        let current = params.snap.current();
        self.sync_thumbnail(&rt, current);
        self.sync_app_icon(&rt, current);
        let title_str = current
            .map(|c| c.title.as_str())
            .unwrap_or("No hay audio activo");
        self.sync_title_layout(title_str);

        unsafe {
            rt.BeginDraw();
            rt.SetTransform(&Matrix3x2::identity());
            rt.Clear(Some(&D2D1_COLOR_F {
                r: 0.0,
                g: 0.0,
                b: 0.0,
                a: 0.0,
            }));

            let _ = self.draw_card(&rt, &brush, params);

            if rt.EndDraw(None, None).is_err() {
                self.discard_target();
            }
        }
    }

    unsafe fn draw_card(
        &self,
        rt: &ID2D1HwndRenderTarget,
        brush: &ID2D1SolidColorBrush,
        params: &PaintParams<'_>,
    ) -> windows::core::Result<()> {
        let snap = params.snap;
        let hover = params.hover;
        let pressed = params.pressed;
        let is_pinned = params.is_pinned;
        let backdrop = params.backdrop;

        let set_color = |c: D2D1_COLOR_F| {
            brush.SetColor(&c);
            brush
        };

        if backdrop.native_corners {
            // Windows 11: native DWM rounded corners & border; translucent over Acrylic (22H2+)
            // or rich matte slate on Win11 21H2 where DWMWA_SYSTEMBACKDROP_TYPE isn't available.
            let bg_alpha = if backdrop.native_acrylic { 0.84 } else { 0.96 };
            rt.FillRectangle(
                &rect(0.0, 0.0, CARD_W, CARD_H),
                set_color(rgba(22, 23, 30, bg_alpha)),
            );

            // Subtle top highlight line
            rt.DrawLine(
                D2D_POINT_2F { x: 0.0, y: 0.5 },
                D2D_POINT_2F { x: CARD_W, y: 0.5 },
                set_color(rgba(255, 255, 255, 0.09)),
                1.0,
                None,
            );
        } else {
            // Windows 10 visual mode: GPU anti-aliased rounded corners, rich matte dark Fluent
            // surface (crisp over any background without Acrylic blur) and clean 1px border.
            let card_rect = rect(0.75, 0.75, CARD_W - 0.75, CARD_H - 0.75);
            let card_rr = D2D1_ROUNDED_RECT {
                rect: card_rect,
                radiusX: 10.0,
                radiusY: 10.0,
            };

            rt.FillRoundedRectangle(&card_rr, set_color(rgba(25, 27, 35, 0.97)));

            // Subtle inner top highlight
            rt.DrawLine(
                D2D_POINT_2F { x: 11.0, y: 1.75 },
                D2D_POINT_2F {
                    x: CARD_W - 11.0,
                    y: 1.75,
                },
                set_color(rgba(255, 255, 255, 0.08)),
                1.0,
                None,
            );

            // Crisp rounded Fluent border
            rt.DrawRoundedRectangle(&card_rr, set_color(rgba(255, 255, 255, 0.14)), 1.0, None);
        }

        if let Some(editor) = params.hotkey_editor {
            return self.draw_hotkey_editor(
                rt,
                brush,
                editor,
                params.saved_hotkey,
                params.hotkey_registered,
                hover,
                pressed,
            );
        }

        if params.update_view_open {
            return self.draw_update_view(rt, brush, params.update_snap, hover, pressed);
        }

        let cur = snap.current();
        let has_app = cur.is_some();
        let is_playing = cur.map(|c| c.is_playing).unwrap_or(false);
        let update_avail = params.update_snap.available.as_ref();

        // --- Header row ---
        // Status dot
        let dot_color = if is_playing {
            rgba(76, 217, 138, 1.0)
        } else if has_app {
            rgba(245, 194, 107, 0.9)
        } else {
            rgba(130, 134, 148, 0.65)
        };
        if is_playing {
            rt.FillEllipse(
                &D2D1_ELLIPSE {
                    point: D2D_POINT_2F { x: 19.0, y: 20.0 },
                    radiusX: 6.0,
                    radiusY: 6.0,
                },
                set_color(rgba(76, 217, 138, 0.25)),
            );
        }
        rt.FillEllipse(
            &D2D1_ELLIPSE {
                point: D2D_POINT_2F { x: 19.0, y: 20.0 },
                radiusX: 3.4,
                radiusY: 3.4,
            },
            set_color(dot_color),
        );

        // App name label — optically center capital height on y = 20.0 (matching status dot & pin)
        let app_label = cur
            .map(|c| c.app_name.as_str())
            .unwrap_or("Sin reproducción activa");
        let app_right = if snap.apps.len() > 1 {
            if update_avail.is_some() {
                182.0
            } else {
                214.0
            }
        } else if update_avail.is_some() {
            242.0
        } else {
            304.0
        };
        draw_text_ellipsis_cap_centered(
            rt,
            &self.dwrite_factory,
            &self.fmt_app,
            app_label,
            rect(29.0, 10.0, app_right, 30.0),
            20.0,
            11.5,
            set_color(if has_app {
                rgba(222, 226, 238, 0.95)
            } else {
                rgba(154, 158, 174, 0.85)
            }),
        )?;

        // Subtle update pill in header when a newer GitHub release is available
        if let Some(upd) = update_avail {
            let badge_rect = if snap.apps.len() > 1 {
                UPDATE_BADGE_MULTI_RECT
            } else {
                UPDATE_BADGE_SINGLE_RECT
            };
            let bg = if pressed == HitZone::UpdateBadge {
                rgba(96, 205, 255, 0.34)
            } else if hover == HitZone::UpdateBadge {
                rgba(96, 205, 255, 0.25)
            } else {
                rgba(96, 205, 255, 0.16)
            };
            let rr = D2D1_ROUNDED_RECT {
                rect: badge_rect,
                radiusX: 6.0,
                radiusY: 6.0,
            };
            rt.FillRoundedRectangle(&rr, set_color(bg));
            rt.DrawRoundedRectangle(&rr, set_color(rgba(96, 205, 255, 0.42)), 1.0, None);
            let badge_text = if snap.apps.len() > 1 {
                "↑".to_string()
            } else {
                format!("↑ v{}", upd.version)
            };
            draw_text_ellipsis(
                rt,
                &self.dwrite_factory,
                &self.fmt_small_center,
                &badge_text,
                badge_rect,
                set_color(rgba(146, 224, 255, 0.98)),
            )?;
        }

        // App switcher (< 1/2 >) when multiple audio apps exist
        if snap.apps.len() > 1 {
            // Pill container
            rt.FillRoundedRectangle(
                &D2D1_ROUNDED_RECT {
                    rect: rect(218.0, 10.0, 298.0, 30.0),
                    radiusX: 6.0,
                    radiusY: 6.0,
                },
                set_color(rgba(255, 255, 255, 0.06)),
            );

            if hover == HitZone::AppPrev {
                rt.FillRoundedRectangle(
                    &D2D1_ROUNDED_RECT {
                        rect: APP_PREV_BTN,
                        radiusX: 5.0,
                        radiusY: 5.0,
                    },
                    set_color(rgba(255, 255, 255, 0.12)),
                );
            }
            if hover == HitZone::AppNext {
                rt.FillRoundedRectangle(
                    &D2D1_ROUNDED_RECT {
                        rect: APP_NEXT_BTN,
                        radiusX: 5.0,
                        radiusY: 5.0,
                    },
                    set_color(rgba(255, 255, 255, 0.12)),
                );
            }
            if hover == HitZone::AppAuto && snap.manual_selection {
                rt.FillRoundedRectangle(
                    &D2D1_ROUNDED_RECT {
                        rect: APP_COUNT_RECT,
                        radiusX: 4.0,
                        radiusY: 4.0,
                    },
                    set_color(rgba(96, 205, 255, 0.16)),
                );
            }

            let chevron_b = set_color(rgba(220, 224, 236, 0.9));
            draw_chevron(rt, 228.0, 20.0, -1.0, chevron_b, &self.stroke_round);
            draw_chevron(rt, 288.0, 20.0, 1.0, chevron_b, &self.stroke_round);

            let counter_str = if snap.manual_selection && hover == HitZone::AppAuto {
                "Auto".to_string()
            } else {
                format!("{}/{}", snap.selected_index + 1, snap.apps.len())
            };
            draw_text_ellipsis(
                rt,
                &self.dwrite_factory,
                &self.fmt_small_center,
                &counter_str,
                APP_COUNT_RECT,
                set_color(if snap.manual_selection {
                    rgba(96, 205, 255, 0.95)
                } else {
                    rgba(182, 188, 204, 0.9)
                }),
            )?;
        }

        // Pin button (top-right)
        let pin_bg_color = if is_pinned {
            if hover == HitZone::PinBtn {
                rgba(96, 205, 255, 0.28)
            } else {
                rgba(96, 205, 255, 0.18)
            }
        } else if hover == HitZone::PinBtn {
            rgba(255, 255, 255, 0.11)
        } else {
            rgba(255, 255, 255, 0.0)
        };
        if pin_bg_color.a > 0.0 {
            rt.FillRoundedRectangle(
                &D2D1_ROUNDED_RECT {
                    rect: PIN_BTN,
                    radiusX: 6.0,
                    radiusY: 6.0,
                },
                set_color(pin_bg_color),
            );
        }
        self.draw_pin_icon(
            rt,
            is_pinned,
            set_color(if is_pinned {
                rgba(96, 205, 255, 1.0)
            } else if hover == HitZone::PinBtn {
                rgba(240, 244, 255, 0.95)
            } else {
                rgba(162, 168, 184, 0.85)
            }),
        );

        // --- Middle Section: Album Art + Metadata + 3 Transport Buttons ---
        self.draw_album_art(rt, brush, is_playing, has_app);

        let artist_str = cur.map(|c| c.artist.as_str()).unwrap_or("");

        let title_lines = self.cached_title_lines;
        if let Some(ref layout) = self.cached_title_layout {
            let draw_y = if !has_app && title_lines <= 1 {
                60.0
            } else if title_lines <= 1 {
                43.0
            } else {
                37.0
            };
            rt.DrawTextLayout(
                D2D_POINT_2F { x: 94.0, y: draw_y },
                layout,
                set_color(if has_app {
                    rgba(246, 248, 252, 1.0)
                } else {
                    rgba(186, 190, 204, 0.88)
                }),
                D2D1_DRAW_TEXT_OPTIONS_CLIP,
            );
        }

        if !artist_str.is_empty() {
            let artist_rect = if title_lines <= 1 {
                rect(94.0, 62.0, 334.0, 79.0)
            } else {
                rect(94.0, 74.0, 334.0, 91.0)
            };
            draw_text_ellipsis(
                rt,
                &self.dwrite_factory,
                &self.fmt_artist,
                artist_str,
                artist_rect,
                set_color(rgba(156, 162, 178, 0.92)),
            )?;
        }

        // 3 Multimedia buttons: Prev, Play/Pause, Next
        let prev_alpha = match cur {
            Some(c) if !c.has_gsmtc || c.can_prev => 0.95,
            Some(_) => 0.50,
            None => 0.45,
        };
        let next_alpha = match cur {
            Some(c) if !c.has_gsmtc || c.can_next => 0.95,
            Some(_) => 0.50,
            None => 0.45,
        };
        draw_transport_button(
            rt,
            brush,
            PREV_BTN,
            hover == HitZone::PrevTrack,
            pressed == HitZone::PrevTrack,
            false,
            has_app,
        );
        draw_skip_icon(
            rt,
            PREV_CX,
            PREV_CY,
            -1.0,
            &self.geom_prev,
            set_color(if has_app {
                rgba(238, 242, 250, prev_alpha)
            } else {
                rgba(130, 134, 148, prev_alpha)
            }),
        );

        draw_transport_button(
            rt,
            brush,
            PLAY_BTN,
            hover == HitZone::PlayPause,
            pressed == HitZone::PlayPause,
            true,
            has_app,
        );
        let play_fg = set_color(if has_app {
            rgba(16, 18, 24, 1.0)
        } else {
            rgba(32, 34, 42, 0.75)
        });
        if is_playing {
            draw_pause_icon(rt, PLAY_CX, PLAY_CY, play_fg);
        } else {
            rt.FillGeometry(&self.geom_play, play_fg, None);
        }

        draw_transport_button(
            rt,
            brush,
            NEXT_BTN,
            hover == HitZone::NextTrack,
            pressed == HitZone::NextTrack,
            false,
            has_app,
        );
        draw_skip_icon(
            rt,
            NEXT_CX,
            NEXT_CY,
            1.0,
            &self.geom_next,
            set_color(if has_app {
                rgba(238, 242, 250, next_alpha)
            } else {
                rgba(130, 134, 148, next_alpha)
            }),
        );

        let is_vlc_card = cur.map(|c| c.is_vlc()).unwrap_or(false);
        let vlc_connected = cur.map(|c| c.vlc_http_connected).unwrap_or(false);

        // Subtle live audio level equalizer bars on the right side of the transport row
        if let Some(c) = cur {
            if c.has_volume && !c.is_muted && c.audio_peak > 0.002 {
                let p = c.audio_peak.clamp(0.0, 1.0);
                let eq_brush = set_color(rgba(96, 205, 255, 0.78));
                let heights = [
                    4.0 + (p * 14.0).min(13.0),
                    5.0 + (p * 19.0).min(17.0),
                    4.0 + (p * 12.0).min(11.0),
                ];
                for (i, &bh) in heights.iter().enumerate() {
                    let bx = 308.0 + i as f32 * 6.0;
                    let by_bot = 129.0;
                    rt.FillRoundedRectangle(
                        &D2D1_ROUNDED_RECT {
                            rect: rect(bx, by_bot - bh, bx + 3.2, by_bot),
                            radiusX: 1.6,
                            radiusY: 1.6,
                        },
                        eq_brush,
                    );
                }
            }
        }

        // --- Playback Progress Bar Row ---
        let has_tl = cur.map(|c| c.has_timeline).unwrap_or(false);
        let can_seek = cur.map(|c| c.has_timeline && c.can_seek).unwrap_or(false);
        if is_vlc_card && !vlc_connected {
            draw_text_ellipsis(
                rt,
                &self.dwrite_factory,
                &self.fmt_small_center,
                "Enlace VLC activo — reiniciá VLC para ver progreso",
                rect(14.0, 150.0, CARD_W - 14.0, 170.0),
                set_color(rgba(245, 194, 107, 0.88)),
            )?;
        } else {
            let dur_secs = cur.map(|c| c.duration_secs).unwrap_or(0.0);
            let valid_tl = has_tl && dur_secs.is_finite() && dur_secs > 0.0;
            let pos_frac = if valid_tl {
                params
                    .drag_prog_override
                    .unwrap_or_else(|| {
                        let raw = cur.map(|c| c.position_secs).unwrap_or(0.0) / dur_secs;
                        if raw.is_finite() { raw as f32 } else { 0.0 }
                    })
                    .clamp(0.0, 1.0)
            } else {
                0.0
            };
            let display_pos_secs = if valid_tl {
                (dur_secs * pos_frac as f64).clamp(0.0, dur_secs)
            } else {
                0.0
            };

            let left_time_str = if has_tl {
                format_duration(display_pos_secs)
            } else {
                "--:--".to_string()
            };
            let right_time_str = if has_tl {
                format_duration(dur_secs)
            } else {
                "--:--".to_string()
            };
            let time_brush = set_color(if has_tl {
                rgba(184, 190, 206, 0.92)
            } else {
                rgba(120, 126, 142, 0.50)
            });
            draw_text_ellipsis(
                rt,
                &self.dwrite_factory,
                &self.fmt_time_left,
                &left_time_str,
                PROG_TIME_LEFT,
                time_brush,
            )?;
            draw_text_ellipsis(
                rt,
                &self.dwrite_factory,
                &self.fmt_time_right,
                &right_time_str,
                PROG_TIME_RIGHT,
                time_brush,
            )?;

            let prog_active_hover =
                can_seek && (hover == HitZone::ProgressSlider || pressed == HitZone::ProgressSlider);
            let prog_h = if prog_active_hover { 4.4 } else { 3.4 };
            rt.FillRoundedRectangle(
                &D2D1_ROUNDED_RECT {
                    rect: rect(
                        PROG_TRACK_LEFT,
                        PROG_TRACK_Y - prog_h * 0.5,
                        PROG_TRACK_RIGHT,
                        PROG_TRACK_Y + prog_h * 0.5,
                    ),
                    radiusX: prog_h * 0.5,
                    radiusY: prog_h * 0.5,
                },
                set_color(rgba(255, 255, 255, if has_tl { 0.16 } else { 0.08 })),
            );

            let prog_w = PROG_TRACK_RIGHT - PROG_TRACK_LEFT;
            let prog_knob_x = PROG_TRACK_LEFT + prog_w * pos_frac;

            if has_tl && pos_frac > 0.002 {
                rt.FillRoundedRectangle(
                    &D2D1_ROUNDED_RECT {
                        rect: rect(
                            PROG_TRACK_LEFT,
                            PROG_TRACK_Y - prog_h * 0.5,
                            prog_knob_x.max(PROG_TRACK_LEFT + prog_h),
                            PROG_TRACK_Y + prog_h * 0.5,
                        ),
                        radiusX: prog_h * 0.5,
                        radiusY: prog_h * 0.5,
                    },
                    set_color(rgba(96, 205, 255, 0.95)),
                );
            }

            if can_seek {
                let thumb_r = if pressed == HitZone::ProgressSlider {
                    6.0
                } else if prog_active_hover {
                    5.5
                } else {
                    3.6
                };
                rt.FillEllipse(
                    &D2D1_ELLIPSE {
                        point: D2D_POINT_2F {
                            x: prog_knob_x,
                            y: PROG_TRACK_Y,
                        },
                        radiusX: thumb_r,
                        radiusY: thumb_r,
                    },
                    set_color(if prog_active_hover {
                        rgba(245, 248, 255, 1.0)
                    } else {
                        rgba(186, 232, 255, 0.9)
                    }),
                );
            }
        }

        // --- Divider ---
        rt.DrawLine(
            D2D_POINT_2F { x: 14.0, y: 179.0 },
            D2D_POINT_2F {
                x: CARD_W - 14.0,
                y: 179.0,
            },
            set_color(rgba(255, 255, 255, 0.08)),
            1.0,
            None,
        );

        // --- Bottom Section: Per-App Volume Control ---
        let has_vol = cur.map(|c| c.has_volume).unwrap_or(false);
        let is_muted = cur.map(|c| c.is_muted).unwrap_or(false);
        let vol = params
            .drag_vol_override
            .or_else(|| cur.map(|c| c.volume))
            .unwrap_or(0.0)
            .clamp(0.0, 1.0);
        let effective_vol = if is_muted { 0.0 } else { vol };

        // Mute button background on hover
        if has_vol && hover == HitZone::MuteBtn {
            rt.FillRoundedRectangle(
                &D2D1_ROUNDED_RECT {
                    rect: MUTE_BTN,
                    radiusX: 7.0,
                    radiusY: 7.0,
                },
                set_color(rgba(255, 255, 255, 0.10)),
            );
        }
        let speaker_color = if !has_vol {
            rgba(120, 124, 138, 0.45)
        } else if is_muted || effective_vol <= 0.005 {
            rgba(255, 112, 112, 0.95)
        } else {
            rgba(228, 232, 242, 0.95)
        };
        self.draw_speaker_icon(rt, effective_vol, is_muted, set_color(speaker_color));

        // Slider track background
        let track_h = 4.6;
        rt.FillRoundedRectangle(
            &D2D1_ROUNDED_RECT {
                rect: rect(
                    SLIDER_TRACK_LEFT,
                    SLIDER_TRACK_Y - track_h * 0.5,
                    SLIDER_TRACK_RIGHT,
                    SLIDER_TRACK_Y + track_h * 0.5,
                ),
                radiusX: track_h * 0.5,
                radiusY: track_h * 0.5,
            },
            set_color(rgba(255, 255, 255, if has_vol { 0.16 } else { 0.08 })),
        );

        let track_w = SLIDER_TRACK_RIGHT - SLIDER_TRACK_LEFT;
        let knob_x = SLIDER_TRACK_LEFT + track_w * effective_vol;

        // Slider active fill (effective_vol > 0.005 already implies !is_muted)
        if has_vol && effective_vol > 0.005 {
            rt.FillRoundedRectangle(
                &D2D1_ROUNDED_RECT {
                    rect: rect(
                        SLIDER_TRACK_LEFT,
                        SLIDER_TRACK_Y - track_h * 0.5,
                        knob_x.max(SLIDER_TRACK_LEFT + track_h),
                        SLIDER_TRACK_Y + track_h * 0.5,
                    ),
                    radiusX: track_h * 0.5,
                    radiusY: track_h * 0.5,
                },
                set_color(rgba(96, 205, 255, 1.0)),
            );
        }

        // Slider thumb (Fluent circular knob with accent inner dot)
        if has_vol {
            let active_slider = hover == HitZone::VolumeSlider || pressed == HitZone::VolumeSlider;
            let outer_r = if active_slider { 8.5 } else { 7.2 };
            let inner_r = if pressed == HitZone::VolumeSlider {
                3.4
            } else if active_slider {
                4.8
            } else {
                4.2
            };

            rt.FillEllipse(
                &D2D1_ELLIPSE {
                    point: D2D_POINT_2F {
                        x: knob_x,
                        y: SLIDER_TRACK_Y,
                    },
                    radiusX: outer_r + 1.0,
                    radiusY: outer_r + 1.0,
                },
                set_color(rgba(62, 66, 78, 1.0)),
            );
            rt.FillEllipse(
                &D2D1_ELLIPSE {
                    point: D2D_POINT_2F {
                        x: knob_x,
                        y: SLIDER_TRACK_Y,
                    },
                    radiusX: outer_r,
                    radiusY: outer_r,
                },
                set_color(rgba(245, 248, 255, 0.96)),
            );
            rt.FillEllipse(
                &D2D1_ELLIPSE {
                    point: D2D_POINT_2F {
                        x: knob_x,
                        y: SLIDER_TRACK_Y,
                    },
                    radiusX: inner_r,
                    radiusY: inner_r,
                },
                set_color(if is_muted {
                    rgba(145, 150, 162, 1.0)
                } else {
                    rgba(96, 205, 255, 1.0)
                }),
            );
        }

        // Volume percentage text
        let pct_str = if !has_vol {
            "—".to_string()
        } else if is_muted {
            "0%".to_string()
        } else {
            format!("{}%", (vol * 100.0).round() as i32)
        };
        draw_text_ellipsis(
            rt,
            &self.dwrite_factory,
            &self.fmt_pct,
            &pct_str,
            VOL_PCT_RECT,
            set_color(if !has_vol {
                rgba(128, 132, 144, 0.55)
            } else if is_muted {
                rgba(255, 120, 120, 0.9)
            } else {
                rgba(218, 222, 234, 0.95)
            }),
        )?;

        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    unsafe fn draw_hotkey_editor(
        &self,
        rt: &ID2D1HwndRenderTarget,
        brush: &ID2D1SolidColorBrush,
        editor: &HotkeyEditorState,
        saved_hotkey: Option<Hotkey>,
        hotkey_registered: bool,
        hover: HitZone,
        pressed: HitZone,
    ) -> windows::core::Result<()> {
        let set_color = |c: D2D1_COLOR_F| {
            brush.SetColor(&c);
            brush
        };

        // Header dot & title
        rt.FillEllipse(
            &D2D1_ELLIPSE {
                point: D2D_POINT_2F { x: 19.0, y: 20.0 },
                radiusX: 6.0,
                radiusY: 6.0,
            },
            set_color(rgba(96, 205, 255, 0.22)),
        );
        rt.FillEllipse(
            &D2D1_ELLIPSE {
                point: D2D_POINT_2F { x: 19.0, y: 20.0 },
                radiusX: 3.4,
                radiusY: 3.4,
            },
            set_color(rgba(96, 205, 255, 1.0)),
        );

        draw_text_ellipsis(
            rt,
            &self.dwrite_factory,
            &self.fmt_app,
            "Atajo global — MediaPeek",
            rect(29.0, 10.0, 302.0, 30.0),
            set_color(rgba(226, 230, 242, 0.96)),
        )?;

        // Close (X) button
        if hover == HitZone::HotkeyClose || pressed == HitZone::HotkeyClose {
            let bg = if pressed == HitZone::HotkeyClose {
                rgba(255, 255, 255, 0.16)
            } else {
                rgba(255, 255, 255, 0.10)
            };
            rt.FillRoundedRectangle(
                &D2D1_ROUNDED_RECT {
                    rect: HOTKEY_CLOSE_BTN,
                    radiusX: 6.0,
                    radiusY: 6.0,
                },
                set_color(bg),
            );
        }
        let cx = (HOTKEY_CLOSE_BTN.left + HOTKEY_CLOSE_BTN.right) * 0.5;
        let cy = (HOTKEY_CLOSE_BTN.top + HOTKEY_CLOSE_BTN.bottom) * 0.5;
        let x_brush = set_color(if hover == HitZone::HotkeyClose {
            rgba(245, 248, 255, 0.98)
        } else {
            rgba(182, 188, 204, 0.86)
        });
        rt.DrawLine(
            D2D_POINT_2F {
                x: cx - 4.2,
                y: cy - 4.2,
            },
            D2D_POINT_2F {
                x: cx + 4.2,
                y: cy + 4.2,
            },
            x_brush,
            1.6,
            &self.stroke_round,
        );
        rt.DrawLine(
            D2D_POINT_2F {
                x: cx + 4.2,
                y: cy - 4.2,
            },
            D2D_POINT_2F {
                x: cx - 4.2,
                y: cy + 4.2,
            },
            x_brush,
            1.6,
            &self.stroke_round,
        );

        // Instruction label
        draw_text_ellipsis(
            rt,
            &self.dwrite_factory,
            &self.fmt_small_center,
            "Presioná la nueva combinación de teclas",
            rect(18.0, 42.0, CARD_W - 18.0, 62.0),
            set_color(rgba(176, 182, 198, 0.9)),
        )?;

        // Key-capture box
        let has_err = editor.error.is_some();
        let box_rr = D2D1_ROUNDED_RECT {
            rect: HOTKEY_BOX_RECT,
            radiusX: 10.0,
            radiusY: 10.0,
        };
        rt.FillRoundedRectangle(&box_rr, set_color(rgba(255, 255, 255, 0.055)));
        let border_col = if has_err {
            rgba(255, 118, 118, 0.85)
        } else if editor.live_modifiers != 0 {
            rgba(96, 205, 255, 0.95)
        } else {
            rgba(96, 205, 255, 0.62)
        };
        rt.DrawRoundedRectangle(&box_rr, set_color(border_col), 1.5, None);

        let (combo_text, combo_color) = if editor.live_modifiers != 0 {
            (
                hotkey::format_modifiers_preview(editor.live_modifiers),
                rgba(96, 205, 255, 0.98),
            )
        } else if let Some(hk) = editor.draft {
            (hk.display_string(), rgba(244, 247, 255, 0.98))
        } else {
            ("Desactivado".to_string(), rgba(154, 160, 176, 0.82))
        };
        draw_text_ellipsis(
            rt,
            &self.dwrite_factory,
            &self.fmt_hotkey_combo,
            &combo_text,
            rect(
                HOTKEY_BOX_RECT.left + 10.0,
                HOTKEY_BOX_RECT.top + 4.0,
                HOTKEY_BOX_RECT.right - 10.0,
                HOTKEY_BOX_RECT.bottom - 4.0,
            ),
            set_color(combo_color),
        )?;

        // Feedback / hint lines
        if let Some(ref err) = editor.error {
            draw_text_ellipsis(
                rt,
                &self.dwrite_factory,
                &self.fmt_small_center,
                err,
                rect(16.0, 134.0, CARD_W - 16.0, 154.0),
                set_color(rgba(255, 134, 134, 0.96)),
            )?;
        } else if !hotkey_registered && saved_hotkey.is_some() && editor.draft == saved_hotkey {
            draw_text_ellipsis(
                rt,
                &self.dwrite_factory,
                &self.fmt_small_center,
                "El atajo actual está en uso por otra aplicación",
                rect(16.0, 134.0, CARD_W - 16.0, 154.0),
                set_color(rgba(245, 194, 107, 0.95)),
            )?;
        } else {
            draw_text_ellipsis(
                rt,
                &self.dwrite_factory,
                &self.fmt_small_center,
                "Ej.: Ctrl + Alt + M, Alt + F9 o Win + Alt + M",
                rect(16.0, 134.0, CARD_W - 16.0, 154.0),
                set_color(rgba(154, 160, 176, 0.82)),
            )?;
        }

        draw_text_ellipsis(
            rt,
            &self.dwrite_factory,
            &self.fmt_small_center,
            "Esc cancela sin guardar",
            rect(16.0, 152.0, CARD_W - 16.0, 170.0),
            set_color(rgba(134, 140, 156, 0.72)),
        )?;

        // Action buttons: Desactivar | Por defecto | Guardar
        let draw_pill_btn = |r: D2D_RECT_F,
                             label: &str,
                             zone: HitZone,
                             accent: bool|
         -> windows::core::Result<()> {
            let is_hover = hover == zone;
            let is_press = pressed == zone;
            let bg = if accent {
                if is_press {
                    rgba(72, 186, 240, 0.92)
                } else if is_hover {
                    rgba(116, 214, 255, 0.98)
                } else {
                    rgba(96, 205, 255, 0.92)
                }
            } else if is_press {
                rgba(255, 255, 255, 0.16)
            } else if is_hover {
                rgba(255, 255, 255, 0.12)
            } else {
                rgba(255, 255, 255, 0.07)
            };
            let rr = D2D1_ROUNDED_RECT {
                rect: r,
                radiusX: 7.0,
                radiusY: 7.0,
            };
            rt.FillRoundedRectangle(&rr, set_color(bg));
            if !accent {
                rt.DrawRoundedRectangle(&rr, set_color(rgba(255, 255, 255, 0.09)), 1.0, None);
            }
            let text_col = if accent {
                rgba(12, 16, 24, 0.98)
            } else {
                rgba(226, 230, 242, 0.94)
            };
            draw_text_ellipsis(
                rt,
                &self.dwrite_factory,
                &self.fmt_btn_center,
                label,
                r,
                set_color(text_col),
            )
        };

        draw_pill_btn(HOTKEY_CLEAR_BTN, "Desactivar", HitZone::HotkeyClear, false)?;
        draw_pill_btn(HOTKEY_RESET_BTN, "Por defecto", HitZone::HotkeyReset, false)?;
        draw_pill_btn(HOTKEY_SAVE_BTN, "Guardar", HitZone::HotkeySave, true)?;

        Ok(())
    }

    unsafe fn draw_update_view(
        &self,
        rt: &ID2D1HwndRenderTarget,
        brush: &ID2D1SolidColorBrush,
        update_snap: &UpdateSnapshot,
        hover: HitZone,
        pressed: HitZone,
    ) -> windows::core::Result<()> {
        let set_color = |c: D2D1_COLOR_F| {
            brush.SetColor(&c);
            brush
        };

        let is_applying = matches!(update_snap.phase, UpdatePhase::Applying { .. });

        // Header dot & title
        let dot_col = match update_snap.phase {
            UpdatePhase::Error { .. } => rgba(255, 124, 124, 1.0),
            UpdatePhase::UpToDate { .. } => rgba(76, 217, 138, 1.0),
            _ => rgba(96, 205, 255, 1.0),
        };
        rt.FillEllipse(
            &D2D1_ELLIPSE {
                point: D2D_POINT_2F { x: 19.0, y: 20.0 },
                radiusX: 6.0,
                radiusY: 6.0,
            },
            set_color(D2D1_COLOR_F { a: 0.22, ..dot_col }),
        );
        rt.FillEllipse(
            &D2D1_ELLIPSE {
                point: D2D_POINT_2F { x: 19.0, y: 20.0 },
                radiusX: 3.4,
                radiusY: 3.4,
            },
            set_color(dot_col),
        );

        draw_text_ellipsis(
            rt,
            &self.dwrite_factory,
            &self.fmt_app,
            "Actualizaciones — MediaPeek",
            rect(29.0, 10.0, 302.0, 30.0),
            set_color(rgba(226, 230, 242, 0.96)),
        )?;

        // Close (X) button
        if !is_applying {
            if hover == HitZone::UpdateClose || pressed == HitZone::UpdateClose {
                let bg = if pressed == HitZone::UpdateClose {
                    rgba(255, 255, 255, 0.16)
                } else {
                    rgba(255, 255, 255, 0.10)
                };
                rt.FillRoundedRectangle(
                    &D2D1_ROUNDED_RECT {
                        rect: UPDATE_CLOSE_BTN,
                        radiusX: 6.0,
                        radiusY: 6.0,
                    },
                    set_color(bg),
                );
            }
            let cx = (UPDATE_CLOSE_BTN.left + UPDATE_CLOSE_BTN.right) * 0.5;
            let cy = (UPDATE_CLOSE_BTN.top + UPDATE_CLOSE_BTN.bottom) * 0.5;
            let x_brush = set_color(if hover == HitZone::UpdateClose {
                rgba(245, 248, 255, 0.98)
            } else {
                rgba(182, 188, 204, 0.86)
            });
            rt.DrawLine(
                D2D_POINT_2F {
                    x: cx - 4.2,
                    y: cy - 4.2,
                },
                D2D_POINT_2F {
                    x: cx + 4.2,
                    y: cy + 4.2,
                },
                x_brush,
                1.6,
                &self.stroke_round,
            );
            rt.DrawLine(
                D2D_POINT_2F {
                    x: cx + 4.2,
                    y: cy - 4.2,
                },
                D2D_POINT_2F {
                    x: cx - 4.2,
                    y: cy + 4.2,
                },
                x_brush,
                1.6,
                &self.stroke_round,
            );
        }

        // Installed version subtitle
        let auto_label = if update_snap.auto_update_enabled {
            "Automáticas: activas"
        } else {
            "Automáticas: desactivadas"
        };
        let subtitle = format!("Versión actual: v{}  •  {}", CURRENT_VERSION, auto_label);
        draw_text_ellipsis(
            rt,
            &self.dwrite_factory,
            &self.fmt_small_center,
            &subtitle,
            rect(16.0, 38.0, CARD_W - 16.0, 56.0),
            set_color(rgba(164, 170, 188, 0.86)),
        )?;

        // Main status card
        let card_rr = D2D1_ROUNDED_RECT {
            rect: UPDATE_CARD_RECT,
            radiusX: 10.0,
            radiusY: 10.0,
        };
        rt.FillRoundedRectangle(&card_rr, set_color(rgba(255, 255, 255, 0.05)));
        let border_col = match update_snap.phase {
            UpdatePhase::Error { .. } => rgba(255, 118, 118, 0.65),
            UpdatePhase::UpToDate { .. } => rgba(76, 217, 138, 0.48),
            UpdatePhase::Available(_)
            | UpdatePhase::Downloading { .. }
            | UpdatePhase::Verifying { .. }
            | UpdatePhase::Applying { .. } => rgba(96, 205, 255, 0.62),
            _ => rgba(255, 255, 255, 0.12),
        };
        rt.DrawRoundedRectangle(&card_rr, set_color(border_col), 1.3, None);

        let draw_progress = |frac: f32| {
            let track = rect(34.0, 112.0, 314.0, 118.0);
            rt.FillRoundedRectangle(
                &D2D1_ROUNDED_RECT {
                    rect: track,
                    radiusX: 3.0,
                    radiusY: 3.0,
                },
                set_color(rgba(255, 255, 255, 0.14)),
            );
            let f = frac.clamp(0.0, 1.0);
            if f > 0.005 {
                let fill_r = track.left + (track.right - track.left) * f;
                rt.FillRoundedRectangle(
                    &D2D1_ROUNDED_RECT {
                        rect: rect(track.left, track.top, fill_r.max(track.left + 6.0), track.bottom),
                        radiusX: 3.0,
                        radiusY: 3.0,
                    },
                    set_color(rgba(96, 205, 255, 0.96)),
                );
            }
        };

        match &update_snap.phase {
            UpdatePhase::Idle | UpdatePhase::Checking => {
                draw_text_ellipsis(
                    rt,
                    &self.dwrite_factory,
                    &self.fmt_btn_center,
                    "Buscando actualizaciones...",
                    rect(28.0, 86.0, 320.0, 112.0),
                    set_color(rgba(236, 240, 250, 0.96)),
                )?;
                draw_text_ellipsis(
                    rt,
                    &self.dwrite_factory,
                    &self.fmt_small_center,
                    "Consultando la última versión en GitHub Releases",
                    rect(28.0, 116.0, 320.0, 138.0),
                    set_color(rgba(162, 168, 186, 0.86)),
                )?;
            }
            UpdatePhase::UpToDate { no_releases_yet } => {
                let headline = if *no_releases_yet {
                    "Todavía no hay releases publicadas"
                } else {
                    "MediaPeek está actualizado"
                };
                let detail = if *no_releases_yet {
                    "Se comprobará automáticamente cuando haya una nueva versión"
                } else {
                    "Ya tenés instalada la última versión disponible"
                };
                draw_text_ellipsis(
                    rt,
                    &self.dwrite_factory,
                    &self.fmt_btn_center,
                    headline,
                    rect(28.0, 86.0, 320.0, 112.0),
                    set_color(rgba(116, 232, 164, 0.98)),
                )?;
                draw_text_ellipsis(
                    rt,
                    &self.dwrite_factory,
                    &self.fmt_small_center,
                    detail,
                    rect(28.0, 116.0, 320.0, 138.0),
                    set_color(rgba(174, 180, 198, 0.88)),
                )?;
            }
            UpdatePhase::Available(info) => {
                let headline = format!("Nueva versión disponible: v{}", info.version);
                let mode_str = if info.will_use_msi {
                    "Se actualizará usando el instalador MSI"
                } else {
                    "Se actualizará la copia portable (.zip)"
                };
                draw_text_ellipsis(
                    rt,
                    &self.dwrite_factory,
                    &self.fmt_btn_center,
                    &headline,
                    rect(26.0, 76.0, 322.0, 102.0),
                    set_color(rgba(130, 220, 255, 0.98)),
                )?;
                draw_text_ellipsis(
                    rt,
                    &self.dwrite_factory,
                    &self.fmt_small_center,
                    mode_str,
                    rect(26.0, 106.0, 322.0, 126.0),
                    set_color(rgba(218, 222, 236, 0.92)),
                )?;
                draw_text_ellipsis(
                    rt,
                    &self.dwrite_factory,
                    &self.fmt_small_center,
                    "Verificación automática de integridad SHA-256",
                    rect(26.0, 128.0, 322.0, 148.0),
                    set_color(rgba(154, 160, 178, 0.82)),
                )?;
            }
            UpdatePhase::Downloading {
                info,
                downloaded,
                total,
            } => {
                let headline = format!("Descargando MediaPeek v{}...", info.version);
                draw_text_ellipsis(
                    rt,
                    &self.dwrite_factory,
                    &self.fmt_btn_center,
                    &headline,
                    rect(28.0, 78.0, 320.0, 102.0),
                    set_color(rgba(236, 240, 250, 0.98)),
                )?;
                let frac = if *total > 0 {
                    (*downloaded as f32 / *total as f32).clamp(0.0, 1.0)
                } else {
                    0.25
                };
                draw_progress(frac);
                let status = if *total > 0 {
                    format!(
                        "{} / {} ({}%)",
                        format_bytes(*downloaded),
                        format_bytes(*total),
                        (frac * 100.0).round() as u32
                    )
                } else {
                    format!("Descargados {}", format_bytes(*downloaded))
                };
                draw_text_ellipsis(
                    rt,
                    &self.dwrite_factory,
                    &self.fmt_small_center,
                    &status,
                    rect(28.0, 128.0, 320.0, 148.0),
                    set_color(rgba(176, 182, 200, 0.9)),
                )?;
            }
            UpdatePhase::Verifying { info } => {
                let headline = format!("Verificando v{}...", info.version);
                draw_text_ellipsis(
                    rt,
                    &self.dwrite_factory,
                    &self.fmt_btn_center,
                    &headline,
                    rect(28.0, 78.0, 320.0, 102.0),
                    set_color(rgba(236, 240, 250, 0.98)),
                )?;
                draw_progress(1.0);
                draw_text_ellipsis(
                    rt,
                    &self.dwrite_factory,
                    &self.fmt_small_center,
                    "Comprobando integridad SHA-256...",
                    rect(28.0, 128.0, 320.0, 148.0),
                    set_color(rgba(176, 182, 200, 0.9)),
                )?;
            }
            UpdatePhase::Applying { info } => {
                let headline = format!("Instalando MediaPeek v{}...", info.version);
                draw_text_ellipsis(
                    rt,
                    &self.dwrite_factory,
                    &self.fmt_btn_center,
                    &headline,
                    rect(28.0, 78.0, 320.0, 102.0),
                    set_color(rgba(116, 232, 164, 0.98)),
                )?;
                draw_progress(1.0);
                draw_text_ellipsis(
                    rt,
                    &self.dwrite_factory,
                    &self.fmt_small_center,
                    "MediaPeek se reiniciará automáticamente",
                    rect(28.0, 128.0, 320.0, 148.0),
                    set_color(rgba(176, 182, 200, 0.9)),
                )?;
            }
            UpdatePhase::Error { message, .. } => {
                draw_text_ellipsis(
                    rt,
                    &self.dwrite_factory,
                    &self.fmt_btn_center,
                    "No se pudo completar la actualización",
                    rect(28.0, 78.0, 320.0, 102.0),
                    set_color(rgba(255, 134, 134, 0.96)),
                )?;
                draw_text_ellipsis(
                    rt,
                    &self.dwrite_factory,
                    &self.fmt_small_center,
                    message,
                    rect(26.0, 108.0, 322.0, 148.0),
                    set_color(rgba(206, 210, 224, 0.9)),
                )?;
            }
        }

        // Bottom pill buttons
        let draw_pill_btn = |r: D2D_RECT_F,
                             label: &str,
                             zone: HitZone,
                             accent: bool|
         -> windows::core::Result<()> {
            let is_hover = hover == zone;
            let is_press = pressed == zone;
            let bg = if accent {
                if is_press {
                    rgba(72, 186, 240, 0.92)
                } else if is_hover {
                    rgba(116, 214, 255, 0.98)
                } else {
                    rgba(96, 205, 255, 0.92)
                }
            } else if is_press {
                rgba(255, 255, 255, 0.16)
            } else if is_hover {
                rgba(255, 255, 255, 0.12)
            } else {
                rgba(255, 255, 255, 0.07)
            };
            let rr = D2D1_ROUNDED_RECT {
                rect: r,
                radiusX: 7.0,
                radiusY: 7.0,
            };
            rt.FillRoundedRectangle(&rr, set_color(bg));
            if !accent {
                rt.DrawRoundedRectangle(&rr, set_color(rgba(255, 255, 255, 0.09)), 1.0, None);
            }
            let text_col = if accent {
                rgba(12, 16, 24, 0.98)
            } else {
                rgba(226, 230, 242, 0.94)
            };
            draw_text_ellipsis(
                rt,
                &self.dwrite_factory,
                &self.fmt_btn_center,
                label,
                r,
                set_color(text_col),
            )
        };

        match &update_snap.phase {
            UpdatePhase::Available(_) => {
                draw_pill_btn(UPDATE_BTN_LEFT, "Ver cambios", HitZone::UpdateLeft, false)?;
                draw_pill_btn(UPDATE_BTN_MID, "Más tarde", HitZone::UpdateMid, false)?;
                draw_pill_btn(UPDATE_BTN_RIGHT, "Actualizar", HitZone::UpdateRight, true)?;
            }
            UpdatePhase::Downloading { .. } => {
                draw_pill_btn(UPDATE_BTN_RIGHT, "Cancelar", HitZone::UpdateRight, false)?;
            }
            UpdatePhase::Checking => {
                draw_pill_btn(UPDATE_BTN_RIGHT, "Cerrar", HitZone::UpdateRight, false)?;
            }
            UpdatePhase::UpToDate { .. } | UpdatePhase::Idle => {
                draw_pill_btn(UPDATE_BTN_MID, "Reintentar", HitZone::UpdateMid, false)?;
                draw_pill_btn(UPDATE_BTN_RIGHT, "Cerrar", HitZone::UpdateRight, true)?;
            }
            UpdatePhase::Error { .. } => {
                draw_pill_btn(UPDATE_BTN_LEFT, "GitHub", HitZone::UpdateLeft, false)?;
                draw_pill_btn(UPDATE_BTN_MID, "Reintentar", HitZone::UpdateMid, false)?;
                draw_pill_btn(UPDATE_BTN_RIGHT, "Cerrar", HitZone::UpdateRight, true)?;
            }
            UpdatePhase::Verifying { .. } | UpdatePhase::Applying { .. } => {}
        }

        Ok(())
    }

    unsafe fn draw_album_art(
        &self,
        rt: &ID2D1HwndRenderTarget,
        brush: &ID2D1SolidColorBrush,
        is_playing: bool,
        has_app: bool,
    ) {
        let rr = D2D1_ROUNDED_RECT {
            rect: ART_RECT,
            radiusX: 10.0,
            radiusY: 10.0,
        };

        if let Some(ref bmp) = self.cached_thumb_bmp {
            let layer_params = D2D1_LAYER_PARAMETERS {
                contentBounds: ART_RECT,
                geometricMask: std::mem::ManuallyDrop::new(Some(self.art_clip_geom.clone())),
                maskAntialiasMode: D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
                maskTransform: Matrix3x2::identity(),
                opacity: 1.0,
                opacityBrush: std::mem::ManuallyDrop::new(None),
                layerOptions: D2D1_LAYER_OPTIONS_NONE,
            };
            rt.PushLayer(&layer_params, None);

            // Center-crop square source rect so 16:9 YouTube thumbnails look crisp, not stretched
            let sz = bmp.GetSize();
            let side = sz.width.min(sz.height).max(1.0);
            let sx = (sz.width - side) * 0.5;
            let sy = (sz.height - side) * 0.5;
            let src_rect = rect(sx, sy, sx + side, sy + side);

            rt.DrawBitmap(
                bmp,
                Some(&ART_RECT),
                1.0,
                D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
                Some(&src_rect),
            );
            rt.PopLayer();

            // Clean up ManuallyDrop COM reference from layer_params
            let mut mask = layer_params.geometricMask;
            std::mem::ManuallyDrop::drop(&mut mask);
        } else if let Some(ref icon_bmp) = self.cached_icon_bmp {
            // Sleek dark tile with crisp application icon centered inside
            brush.SetColor(&if is_playing {
                rgba(40, 48, 62, 0.92)
            } else {
                rgba(36, 38, 48, 0.92)
            });
            rt.FillRoundedRectangle(&rr, brush);

            let pad = 11.0;
            let icon_rect = rect(
                ART_RECT.left + pad,
                ART_RECT.top + pad,
                ART_RECT.right - pad,
                ART_RECT.bottom - pad,
            );
            rt.DrawBitmap(
                icon_bmp,
                Some(&icon_rect),
                1.0,
                D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
                None,
            );
        } else {
            // Sleek placeholder card with music note icon
            brush.SetColor(&if is_playing {
                rgba(40, 56, 76, 0.92)
            } else {
                rgba(38, 40, 50, 0.92)
            });
            rt.FillRoundedRectangle(&rr, brush);

            brush.SetColor(&if is_playing {
                rgba(96, 205, 255, 0.95)
            } else if has_app {
                rgba(176, 184, 204, 0.85)
            } else {
                rgba(116, 120, 136, 0.55)
            });
            let cx = (ART_RECT.left + ART_RECT.right) * 0.5;
            let cy = (ART_RECT.top + ART_RECT.bottom) * 0.5;
            draw_music_note_icon(rt, cx, cy, brush, &self.stroke_round);
        }

        // Subtle 1px border around artwork
        brush.SetColor(&rgba(255, 255, 255, 0.14));
        rt.DrawRoundedRectangle(&rr, brush, 1.0, None);
    }

    unsafe fn draw_pin_icon(
        &self,
        rt: &ID2D1HwndRenderTarget,
        pinned: bool,
        brush: &ID2D1SolidColorBrush,
    ) {
        if pinned {
            rt.FillGeometry(&self.geom_pin_filled, brush, None);
            rt.DrawLine(
                D2D_POINT_2F {
                    x: PIN_CX,
                    y: PIN_CY + 1.5,
                },
                D2D_POINT_2F {
                    x: PIN_CX,
                    y: PIN_CY + 6.4,
                },
                brush,
                1.7,
                &self.stroke_round,
            );
        } else {
            rt.DrawGeometry(&self.geom_pin_outline, brush, 1.4, &self.stroke_round);
            rt.DrawLine(
                D2D_POINT_2F {
                    x: PIN_CX - 0.8,
                    y: PIN_CY + 0.8,
                },
                D2D_POINT_2F {
                    x: PIN_CX - 5.2,
                    y: PIN_CY + 5.2,
                },
                brush,
                1.5,
                &self.stroke_round,
            );
        }
    }

    unsafe fn draw_speaker_icon(
        &self,
        rt: &ID2D1HwndRenderTarget,
        vol: f32,
        muted: bool,
        brush: &ID2D1SolidColorBrush,
    ) {
        rt.FillGeometry(&self.geom_speaker_cone, brush, None);

        if muted || vol <= 0.005 {
            rt.DrawLine(
                D2D_POINT_2F {
                    x: SPEAKER_CX + 2.4,
                    y: SPEAKER_CY - 3.0,
                },
                D2D_POINT_2F {
                    x: SPEAKER_CX + 7.6,
                    y: SPEAKER_CY + 3.0,
                },
                brush,
                1.7,
                &self.stroke_round,
            );
            rt.DrawLine(
                D2D_POINT_2F {
                    x: SPEAKER_CX + 7.6,
                    y: SPEAKER_CY - 3.0,
                },
                D2D_POINT_2F {
                    x: SPEAKER_CX + 2.4,
                    y: SPEAKER_CY + 3.0,
                },
                brush,
                1.7,
                &self.stroke_round,
            );
        } else {
            if vol > 0.01 {
                rt.DrawGeometry(&self.geom_wave_inner, brush, 1.5, &self.stroke_round);
            }
            if vol > 0.45 {
                rt.DrawGeometry(&self.geom_wave_outer, brush, 1.5, &self.stroke_round);
            }
        }
    }
}

unsafe fn draw_transport_button(
    rt: &ID2D1HwndRenderTarget,
    brush: &ID2D1SolidColorBrush,
    r: D2D_RECT_F,
    hovered: bool,
    pressed: bool,
    primary: bool,
    enabled: bool,
) {
    let cx = (r.left + r.right) * 0.5;
    let cy = (r.top + r.bottom) * 0.5;
    let mut rad = (r.right - r.left) * 0.5;
    if pressed {
        rad -= 1.0;
    }

    let fill = if primary {
        if !enabled {
            rgba(130, 138, 152, 0.35)
        } else if pressed {
            rgba(76, 186, 238, 1.0)
        } else if hovered {
            rgba(122, 216, 255, 1.0)
        } else {
            rgba(96, 205, 255, 0.96)
        }
    } else if !enabled {
        rgba(255, 255, 255, 0.0)
    } else if pressed {
        rgba(255, 255, 255, 0.18)
    } else if hovered {
        rgba(255, 255, 255, 0.11)
    } else {
        rgba(255, 255, 255, 0.04)
    };

    if fill.a > 0.0 {
        brush.SetColor(&fill);
        rt.FillEllipse(
            &D2D1_ELLIPSE {
                point: D2D_POINT_2F { x: cx, y: cy },
                radiusX: rad,
                radiusY: rad,
            },
            brush,
        );
    }
}

unsafe fn create_base_text_format(
    factory: &IDWriteFactory,
    size: f32,
    weight: DWRITE_FONT_WEIGHT,
) -> windows::core::Result<IDWriteTextFormat> {
    factory.CreateTextFormat(
        w!("Segoe UI Variable Text"),
        None,
        weight,
        DWRITE_FONT_STYLE_NORMAL,
        DWRITE_FONT_STRETCH_NORMAL,
        size,
        w!("es-ES"),
    )
}

unsafe fn create_text_format(
    factory: &IDWriteFactory,
    size: f32,
    weight: DWRITE_FONT_WEIGHT,
    align: DWRITE_TEXT_ALIGNMENT,
) -> windows::core::Result<IDWriteTextFormat> {
    let fmt = create_base_text_format(factory, size, weight)?;
    fmt.SetTextAlignment(align)?;
    fmt.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER)?;
    fmt.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP)?;

    let trimming_sign = factory.CreateEllipsisTrimmingSign(&fmt)?;
    let trimming = DWRITE_TRIMMING {
        granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER,
        delimiter: 0,
        delimiterCount: 0,
    };
    fmt.SetTrimming(&trimming, &trimming_sign)?;
    Ok(fmt)
}

unsafe fn create_wrapped_text_format(
    factory: &IDWriteFactory,
    size: f32,
    weight: DWRITE_FONT_WEIGHT,
    line_spacing: f32,
    baseline: f32,
) -> windows::core::Result<IDWriteTextFormat> {
    let fmt = create_base_text_format(factory, size, weight)?;
    fmt.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_LEADING)?;
    fmt.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_NEAR)?;
    fmt.SetWordWrapping(DWRITE_WORD_WRAPPING_EMERGENCY_BREAK)?;
    fmt.SetLineSpacing(DWRITE_LINE_SPACING_METHOD_UNIFORM, line_spacing, baseline)?;
    Ok(fmt)
}

unsafe fn build_wrapped_clamped_layout(
    dwrite: &IDWriteFactory,
    fmt: &IDWriteTextFormat,
    text: &str,
    width: f32,
    max_lines: u32,
) -> windows::core::Result<(IDWriteTextLayout, u32)> {
    let wide: Vec<u16> = text.encode_utf16().collect();
    let w = width.max(1.0);
    let max_h = (max_lines as f32) * 18.0 + 4.0;
    let layout = dwrite.CreateTextLayout(&wide, fmt, w, max_h)?;

    let mut metrics = DWRITE_TEXT_METRICS::default();
    layout.GetMetrics(&mut metrics)?;

    if metrics.lineCount <= max_lines {
        return Ok((layout, metrics.lineCount.max(1)));
    }

    // Overflowed max_lines: find exact UTF-16 boundary for max_lines and append '…'
    let mut line_metrics = vec![DWRITE_LINE_METRICS::default(); metrics.lineCount as usize];
    let mut actual_lines = 0u32;
    let mut keep_len = wide.len();
    if layout
        .GetLineMetrics(Some(&mut line_metrics), &mut actual_lines)
        .is_ok()
        && actual_lines >= max_lines
    {
        let sum: u32 = line_metrics[..max_lines as usize]
            .iter()
            .map(|lm| lm.length)
            .sum();
        keep_len = (sum as usize).min(wide.len());
    }

    while keep_len > 0 && matches!(wide[keep_len - 1], 0x20 | 0x09 | 0x0A | 0x0D) {
        keep_len -= 1;
    }

    let mut final_layout = layout;
    for _ in 0..24 {
        let mut cand = Vec::with_capacity(keep_len + 1);
        cand.extend_from_slice(&wide[..keep_len]);
        cand.push(0x2026); // '…'
        let cand_layout = dwrite.CreateTextLayout(&cand, fmt, w, max_h)?;
        let mut cm = DWRITE_TEXT_METRICS::default();
        cand_layout.GetMetrics(&mut cm)?;
        final_layout = cand_layout;
        if cm.lineCount <= max_lines || keep_len == 0 {
            break;
        }
        keep_len -= 1;
        // Never split a UTF-16 surrogate pair
        if keep_len > 0 && (0xD800..=0xDBFF).contains(&wide[keep_len - 1]) {
            keep_len -= 1;
        }
        while keep_len > 0 && matches!(wide[keep_len - 1], 0x20 | 0x09) {
            keep_len -= 1;
        }
    }

    Ok((final_layout, max_lines))
}

unsafe fn draw_text_ellipsis_cap_centered(
    rt: &ID2D1HwndRenderTarget,
    dwrite: &IDWriteFactory,
    fmt: &IDWriteTextFormat,
    text: &str,
    bounds: D2D_RECT_F,
    target_cy: f32,
    font_size: f32,
    brush: &ID2D1SolidColorBrush,
) -> windows::core::Result<()> {
    let wide: Vec<u16> = text.encode_utf16().collect();
    let w = (bounds.right - bounds.left).max(1.0);
    let h = (bounds.bottom - bounds.top).max(1.0);
    let layout = dwrite.CreateTextLayout(&wide, fmt, w, h)?;

    let mut lm = [DWRITE_LINE_METRICS::default(); 2];
    let mut line_count = 0u32;
    let mut draw_y = bounds.top;
    if layout.GetLineMetrics(Some(&mut lm), &mut line_count).is_ok() && line_count > 0 {
        let cap_center_from_top = (h - lm[0].height) * 0.5 + lm[0].baseline - (font_size * 0.35);
        draw_y = target_cy - cap_center_from_top;
    }

    rt.DrawTextLayout(
        D2D_POINT_2F {
            x: bounds.left,
            y: draw_y,
        },
        &layout,
        brush,
        D2D1_DRAW_TEXT_OPTIONS_CLIP,
    );
    Ok(())
}

unsafe fn draw_text_ellipsis(
    rt: &ID2D1HwndRenderTarget,
    dwrite: &IDWriteFactory,
    fmt: &IDWriteTextFormat,
    text: &str,
    bounds: D2D_RECT_F,
    brush: &ID2D1SolidColorBrush,
) -> windows::core::Result<()> {
    let wide: Vec<u16> = text.encode_utf16().collect();
    let w = (bounds.right - bounds.left).max(1.0);
    let h = (bounds.bottom - bounds.top).max(1.0);
    let layout = dwrite.CreateTextLayout(&wide, fmt, w, h)?;
    rt.DrawTextLayout(
        D2D_POINT_2F {
            x: bounds.left,
            y: bounds.top,
        },
        &layout,
        brush,
        D2D1_DRAW_TEXT_OPTIONS_CLIP,
    );
    Ok(())
}

unsafe fn build_play_geometry(
    factory: &ID2D1Factory,
    cx: f32,
    cy: f32,
) -> windows::core::Result<ID2D1PathGeometry> {
    let geom = factory.CreatePathGeometry()?;
    let sink = geom.Open()?;
    sink.BeginFigure(
        D2D_POINT_2F {
            x: cx - 5.0,
            y: cy - 6.8,
        },
        D2D1_FIGURE_BEGIN_FILLED,
    );
    sink.AddLine(D2D_POINT_2F {
        x: cx + 6.5,
        y: cy,
    });
    sink.AddLine(D2D_POINT_2F {
        x: cx - 5.0,
        y: cy + 6.8,
    });
    sink.EndFigure(D2D1_FIGURE_END_CLOSED);
    sink.Close()?;
    Ok(geom)
}

unsafe fn draw_pause_icon(
    rt: &ID2D1HwndRenderTarget,
    cx: f32,
    cy: f32,
    brush: &ID2D1SolidColorBrush,
) {
    let left_bar = D2D1_ROUNDED_RECT {
        rect: rect(cx - 5.4, cy - 6.5, cx - 1.7, cy + 6.5),
        radiusX: 1.4,
        radiusY: 1.4,
    };
    let right_bar = D2D1_ROUNDED_RECT {
        rect: rect(cx + 1.7, cy - 6.5, cx + 5.4, cy + 6.5),
        radiusX: 1.4,
        radiusY: 1.4,
    };
    rt.FillRoundedRectangle(&left_bar, brush);
    rt.FillRoundedRectangle(&right_bar, brush);
}

unsafe fn build_skip_triangle_geometry(
    factory: &ID2D1Factory,
    cx: f32,
    cy: f32,
    dir: f32,
) -> windows::core::Result<ID2D1PathGeometry> {
    let geom = factory.CreatePathGeometry()?;
    let sink = geom.Open()?;
    sink.BeginFigure(
        D2D_POINT_2F {
            x: cx - dir * 5.8,
            y: cy - 5.8,
        },
        D2D1_FIGURE_BEGIN_FILLED,
    );
    sink.AddLine(D2D_POINT_2F {
        x: cx + dir * 3.2,
        y: cy,
    });
    sink.AddLine(D2D_POINT_2F {
        x: cx - dir * 5.8,
        y: cy + 5.8,
    });
    sink.EndFigure(D2D1_FIGURE_END_CLOSED);
    sink.Close()?;
    Ok(geom)
}

unsafe fn draw_skip_icon(
    rt: &ID2D1HwndRenderTarget,
    cx: f32,
    cy: f32,
    dir: f32,
    tri_geom: &ID2D1PathGeometry,
    brush: &ID2D1SolidColorBrush,
) {
    let (left, right) = if dir < 0.0 {
        (cx - 6.2, cx - 4.0)
    } else {
        (cx + 4.0, cx + 6.2)
    };
    rt.FillRoundedRectangle(
        &D2D1_ROUNDED_RECT {
            rect: rect(left, cy - 5.5, right, cy + 5.5),
            radiusX: 1.0,
            radiusY: 1.0,
        },
        brush,
    );
    rt.FillGeometry(tri_geom, brush, None);
}

unsafe fn draw_chevron(
    rt: &ID2D1HwndRenderTarget,
    cx: f32,
    cy: f32,
    dir: f32,
    brush: &ID2D1SolidColorBrush,
    stroke: &ID2D1StrokeStyle,
) {
    let tip = D2D_POINT_2F {
        x: cx + dir * 2.2,
        y: cy,
    };
    let top = D2D_POINT_2F {
        x: cx - dir * 1.8,
        y: cy - 3.6,
    };
    let bot = D2D_POINT_2F {
        x: cx - dir * 1.8,
        y: cy + 3.6,
    };
    rt.DrawLine(top, tip, brush, 1.5, stroke);
    rt.DrawLine(tip, bot, brush, 1.5, stroke);
}

unsafe fn build_pin_geometry(
    factory: &ID2D1Factory,
    cx: f32,
    cy: f32,
    pinned: bool,
) -> windows::core::Result<ID2D1PathGeometry> {
    let geom = factory.CreatePathGeometry()?;
    let sink = geom.Open()?;
    if pinned {
        sink.BeginFigure(
            D2D_POINT_2F {
                x: cx - 3.2,
                y: cy - 5.5,
            },
            D2D1_FIGURE_BEGIN_FILLED,
        );
        sink.AddLine(D2D_POINT_2F {
            x: cx + 3.2,
            y: cy - 5.5,
        });
        sink.AddLine(D2D_POINT_2F {
            x: cx + 2.4,
            y: cy - 0.5,
        });
        sink.AddLine(D2D_POINT_2F {
            x: cx + 4.8,
            y: cy + 1.5,
        });
        sink.AddLine(D2D_POINT_2F {
            x: cx - 4.8,
            y: cy + 1.5,
        });
        sink.AddLine(D2D_POINT_2F {
            x: cx - 2.4,
            y: cy - 0.5,
        });
        sink.EndFigure(D2D1_FIGURE_END_CLOSED);
    } else {
        sink.BeginFigure(
            D2D_POINT_2F {
                x: cx + 1.0,
                y: cy - 5.8,
            },
            D2D1_FIGURE_BEGIN_HOLLOW,
        );
        sink.AddLine(D2D_POINT_2F {
            x: cx + 5.8,
            y: cy - 1.0,
        });
        sink.AddLine(D2D_POINT_2F {
            x: cx + 1.6,
            y: cy + 1.0,
        });
        sink.AddLine(D2D_POINT_2F {
            x: cx + 2.2,
            y: cy + 3.2,
        });
        sink.AddLine(D2D_POINT_2F {
            x: cx - 3.2,
            y: cy - 2.2,
        });
        sink.AddLine(D2D_POINT_2F {
            x: cx - 1.0,
            y: cy - 1.6,
        });
        sink.EndFigure(D2D1_FIGURE_END_CLOSED);
    }
    sink.Close()?;
    Ok(geom)
}

unsafe fn build_speaker_cone_geometry(
    factory: &ID2D1Factory,
    cx: f32,
    cy: f32,
) -> windows::core::Result<ID2D1PathGeometry> {
    let geom = factory.CreatePathGeometry()?;
    let sink = geom.Open()?;
    sink.BeginFigure(
        D2D_POINT_2F {
            x: cx - 7.5,
            y: cy - 2.6,
        },
        D2D1_FIGURE_BEGIN_FILLED,
    );
    sink.AddLine(D2D_POINT_2F {
        x: cx - 4.2,
        y: cy - 2.6,
    });
    sink.AddLine(D2D_POINT_2F {
        x: cx - 0.5,
        y: cy - 6.0,
    });
    sink.AddLine(D2D_POINT_2F {
        x: cx - 0.5,
        y: cy + 6.0,
    });
    sink.AddLine(D2D_POINT_2F {
        x: cx - 4.2,
        y: cy + 2.6,
    });
    sink.AddLine(D2D_POINT_2F {
        x: cx - 7.5,
        y: cy + 2.6,
    });
    sink.EndFigure(D2D1_FIGURE_END_CLOSED);
    sink.Close()?;
    Ok(geom)
}

unsafe fn build_wave_arc_geometry(
    factory: &ID2D1Factory,
    x: f32,
    cy: f32,
    half_h: f32,
) -> windows::core::Result<ID2D1PathGeometry> {
    let geom = factory.CreatePathGeometry()?;
    let sink = geom.Open()?;
    sink.BeginFigure(
        D2D_POINT_2F {
            x,
            y: cy - half_h,
        },
        D2D1_FIGURE_BEGIN_HOLLOW,
    );
    sink.AddQuadraticBezier(&D2D1_QUADRATIC_BEZIER_SEGMENT {
        point1: D2D_POINT_2F {
            x: x + half_h * 0.65,
            y: cy,
        },
        point2: D2D_POINT_2F {
            x,
            y: cy + half_h,
        },
    });
    sink.EndFigure(D2D1_FIGURE_END_OPEN);
    sink.Close()?;
    Ok(geom)
}

unsafe fn draw_music_note_icon(
    rt: &ID2D1HwndRenderTarget,
    cx: f32,
    cy: f32,
    brush: &ID2D1SolidColorBrush,
    stroke: &ID2D1StrokeStyle,
) {
    // Two eighth notes joined by a beam
    rt.FillEllipse(
        &D2D1_ELLIPSE {
            point: D2D_POINT_2F {
                x: cx - 7.5,
                y: cy + 9.0,
            },
            radiusX: 4.5,
            radiusY: 3.4,
        },
        brush,
    );
    rt.FillEllipse(
        &D2D1_ELLIPSE {
            point: D2D_POINT_2F {
                x: cx + 6.5,
                y: cy + 6.5,
            },
            radiusX: 4.5,
            radiusY: 3.4,
        },
        brush,
    );
    rt.DrawLine(
        D2D_POINT_2F {
            x: cx - 3.6,
            y: cy + 8.0,
        },
        D2D_POINT_2F {
            x: cx - 3.6,
            y: cy - 9.5,
        },
        brush,
        2.3,
        stroke,
    );
    rt.DrawLine(
        D2D_POINT_2F {
            x: cx + 10.4,
            y: cy + 5.5,
        },
        D2D_POINT_2F {
            x: cx + 10.4,
            y: cy - 12.0,
        },
        brush,
        2.3,
        stroke,
    );
    rt.DrawLine(
        D2D_POINT_2F {
            x: cx - 3.6,
            y: cy - 9.5,
        },
        D2D_POINT_2F {
            x: cx + 10.4,
            y: cy - 12.0,
        },
        brush,
        3.2,
        stroke,
    );
}

fn format_duration(secs: f64) -> String {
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

struct AppState {
    hwnd: HWND,
    tray: TrayIcon,
    media: MediaControllerHandle,
    renderer: Renderer,
    snapshot: Arc<AppSnapshot>,
    cursor_hand: HCURSOR,
    visible: bool,
    pinned: bool,
    backdrop: WindowBackdropCaps,
    custom_pos: Option<(i32, i32)>,
    hover: HitZone,
    pressed: HitZone,
    dragging_volume: bool,
    drag_vol: Option<f32>,
    dragging_progress: bool,
    drag_prog: Option<f32>,
    dragging_window: bool,
    drag_start_cursor: POINT,
    drag_start_win: POINT,
    tracking_mouse: bool,
    last_deactivate_hide: Option<Instant>,
    taskbar_created_msg: u32,
    hotkey: Option<Hotkey>,
    hotkey_registered: bool,
    hotkey_editor: Option<HotkeyEditorState>,
    updater: UpdateManager,
    update_snap: UpdateSnapshot,
    update_view_open: bool,
}

thread_local! {
    static APP: RefCell<Option<AppState>> = const { RefCell::new(None) };
}

pub fn run_app(force_win10: bool, start_minimized: bool) -> windows::core::Result<()> {
    unsafe {
        let hinstance: HINSTANCE = GetModuleHandleW(None)?.into();

        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            style: CS_HREDRAW | CS_VREDRAW | CS_DBLCLKS,
            lpfnWndProc: Some(wnd_proc),
            hInstance: hinstance,
            hCursor: LoadCursorW(None, IDC_ARROW)?,
            lpszClassName: WINDOW_CLASS_NAME,
            ..Default::default()
        };
        RegisterClassExW(&wc);

        let hwnd = CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_TOPMOST,
            WINDOW_CLASS_NAME,
            w!("MediaPeek"),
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
        let tray = TrayIcon::new(hwnd);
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

        APP.with(|cell| {
            *cell.borrow_mut() = Some(AppState {
                hwnd,
                tray,
                media,
                renderer,
                snapshot: initial_snapshot,
                cursor_hand,
                visible: false,
                pinned: false,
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

        APP.with(|cell| {
            if let Ok(mut guard) = cell.try_borrow_mut() {
                if let Some(app) = guard.take() {
                    app.updater.shutdown();
                    let _ = app.media.tx.send(MediaCommand::Shutdown);
                    drop(app);
                }
            }
        });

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

fn get_window_dpi(hwnd: HWND) -> f32 {
    let dpi = unsafe { GetDpiForWindow(hwnd) };
    if dpi == 0 {
        96.0
    } else {
        dpi as f32
    }
}

impl AppState {
    fn scale(&self) -> f32 {
        get_window_dpi(self.hwnd) / 96.0
    }

    fn pixel_size(&self) -> (i32, i32) {
        let s = self.scale();
        ((CARD_W * s).round() as i32, (CARD_H * s).round() as i32)
    }

    fn invalidate(&self) {
        unsafe {
            let _ = InvalidateRect(self.hwnd, None, false);
        }
    }

    fn compute_window_rect(&self) -> (HWND, i32, i32, i32, i32) {
        let (pw, ph) = self.pixel_size();
        let (x, y) = if let Some((cx, cy)) = self.custom_pos {
            clamp_to_monitor_work_area(cx, cy, pw, ph)
        } else {
            self.default_tray_position(pw, ph)
        };
        (self.hwnd, x, y, pw, ph)
    }

    fn default_tray_position(&self, pw: i32, ph: i32) -> (i32, i32) {
        let margin = (10.0 * self.scale()).round() as i32;
        unsafe {
            let mut work = RECT::default();
            let _ = SystemParametersInfoW(
                SPI_GETWORKAREA,
                0,
                Some(&mut work as *mut _ as *mut std::ffi::c_void),
                windows::Win32::UI::WindowsAndMessaging::SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
            );

            if let Some(icon_rc) = self.tray.get_rect() {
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

    fn sync_state_from_worker(&mut self) {
        if let Ok(guard) = self.media.state.lock() {
            self.snapshot = Arc::clone(&guard);
        }
        let is_playing = self
            .snapshot
            .current()
            .map(|c| c.is_playing)
            .unwrap_or(false);
        let tooltip = if let Some(cur) = self.snapshot.current() {
            let pct = if !cur.has_volume {
                String::new()
            } else if cur.is_muted {
                " [Silenciado]".to_string()
            } else {
                format!(" [{}%]", (cur.volume * 100.0).round() as i32)
            };
            if !cur.artist.is_empty() && cur.title != cur.app_name {
                format!("{} — {} ({}){}", cur.title, cur.artist, cur.app_name, pct)
            } else {
                format!("MediaPeek — {}{}", cur.app_name, pct)
            }
        } else {
            "MediaPeek — Sin reproducción activa".to_string()
        };
        self.tray.update(is_playing, &tooltip);

        if self.visible {
            self.invalidate();
        }
    }

    fn sync_update_state(&mut self) {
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

    fn is_update_busy_foreground(&self) -> bool {
        self.update_view_open
            && matches!(
                self.update_snap.phase,
                UpdatePhase::Downloading { .. }
                    | UpdatePhase::Verifying { .. }
                    | UpdatePhase::Applying { .. }
            )
    }

    fn hotkey_menu_label(&self) -> String {
        match self.hotkey {
            Some(hk) if self.hotkey_registered => hk.display_string(),
            Some(hk) => format!("{} — en uso", hk.display_string()),
            None => "Desactivado".to_string(),
        }
    }

    fn hit_test(&self, x: f32, y: f32) -> HitZone {
        if self.hotkey_editor.is_some() {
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
            return HitZone::None;
        }
        if self.update_view_open {
            if !matches!(self.update_snap.phase, UpdatePhase::Applying { .. })
                && pt_in_rect(x, y, UPDATE_CLOSE_BTN)
            {
                return HitZone::UpdateClose;
            }
            match &self.update_snap.phase {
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
            return HitZone::None;
        }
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

    fn slider_x_to_volume(x: f32) -> f32 {
        ((x - SLIDER_TRACK_LEFT) / (SLIDER_TRACK_RIGHT - SLIDER_TRACK_LEFT)).clamp(0.0, 1.0)
    }

    fn prog_x_to_fraction(x: f32) -> f32 {
        ((x - PROG_TRACK_LEFT) / (PROG_TRACK_RIGHT - PROG_TRACK_LEFT)).clamp(0.0, 1.0)
    }

    fn update_slider_from_x(&mut self, x: f32) {
        let vol = Self::slider_x_to_volume(x);
        self.drag_vol = Some(vol);
        let _ = self.media.tx.send(MediaCommand::SetVolume(vol));
        self.invalidate();
    }

    fn update_progress_preview_from_x(&mut self, x: f32) {
        let frac = Self::prog_x_to_fraction(x);
        self.drag_prog = Some(frac);
        self.invalidate();
    }
}

/// Re-entrancy-safe window positioning (never holds APP borrow across SetWindowPos).
fn do_position_window() {
    let target = APP.with(|cell| {
        cell.try_borrow()
            .ok()
            .and_then(|g| g.as_ref().map(|app| app.compute_window_rect()))
    });
    let Some((hwnd, x, y, pw, ph)) = target else {
        return;
    };
    unsafe {
        let _ = SetWindowPos(hwnd, HWND_TOPMOST, x, y, pw, ph, SWP_NOACTIVATE);
    }
    APP.with(|cell| {
        if let Ok(mut guard) = cell.try_borrow_mut() {
            if let Some(ref mut app) = *guard {
                app.renderer.resize(hwnd, pw as u32, ph as u32);
            }
        }
    });
}

/// Re-entrancy-safe show (never holds APP borrow across SetWindowPos/ShowWindow/SetForegroundWindow).
fn do_show_popup() {
    let hwnd = APP.with(|cell| {
        let Ok(mut guard) = cell.try_borrow_mut() else {
            return None;
        };
        let app = guard.as_mut()?;
        app.visible = true;
        app.last_deactivate_hide = None;
        let _ = app.media.tx.send(MediaCommand::SetFastPolling(true));
        Some(app.hwnd)
    });
    let Some(hwnd) = hwnd else {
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
fn do_hide_popup(from_deactivate: bool) {
    let hwnd = APP.with(|cell| {
        let Ok(mut guard) = cell.try_borrow_mut() else {
            return None;
        };
        let app = guard.as_mut()?;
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
    });
    if let Some(hwnd) = hwnd {
        unsafe {
            let _ = ShowWindow(hwnd, SW_HIDE);
        }
    }
}

fn do_toggle_popup_from_tray() {
    enum Action {
        Hide,
        CancelEditorAndHide,
        Show,
        Ignore,
    }
    let action = APP.with(|cell| {
        let Ok(mut guard) = cell.try_borrow_mut() else {
            return Action::Ignore;
        };
        let Some(ref mut app) = *guard else {
            return Action::Ignore;
        };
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
    });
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

fn do_toggle_popup_from_hotkey() {
    enum Action {
        Hide,
        Show,
        Ignore,
    }
    let action = APP.with(|cell| {
        let Ok(guard) = cell.try_borrow() else {
            return Action::Ignore;
        };
        let Some(ref app) = *guard else {
            return Action::Ignore;
        };
        if app.hotkey_editor.is_some() {
            return Action::Ignore;
        }
        if app.visible {
            Action::Hide
        } else {
            Action::Show
        }
    });
    match action {
        Action::Hide => do_hide_popup(false),
        Action::Show => do_show_popup(),
        Action::Ignore => {}
    }
}

/// Re-entrancy-safe transition into the inline hotkey editor.
/// Unregisters the active hotkey while capturing so pressing it doesn't toggle the popup.
fn do_open_hotkey_editor() {
    let hwnd = APP.with(|cell| {
        let Ok(mut guard) = cell.try_borrow_mut() else {
            return None;
        };
        let app = guard.as_mut()?;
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
        Some(app.hwnd)
    });
    if let Some(hwnd) = hwnd {
        hotkey::unregister(hwnd);
        do_show_popup();
    }
}

/// Cancels hotkey editing and restores the previously saved global hotkey.
fn do_cancel_hotkey_editor() {
    let restore = APP.with(|cell| {
        let Ok(mut guard) = cell.try_borrow_mut() else {
            return None;
        };
        let app = guard.as_mut()?;
        app.hotkey_editor = None;
        app.hover = HitZone::None;
        app.pressed = HitZone::None;
        Some((app.hwnd, app.hotkey))
    });
    let Some((hwnd, saved)) = restore else {
        return;
    };
    let registered = saved.map(|hk| hotkey::register(hwnd, hk)).unwrap_or(false);
    APP.with(|cell| {
        if let Ok(mut guard) = cell.try_borrow_mut() {
            if let Some(ref mut app) = *guard {
                app.hotkey_registered = registered;
                app.invalidate();
            }
        }
    });
}

/// Attempts to register and persist the draft hotkey from the inline editor.
fn do_save_hotkey_editor() {
    let pending = APP.with(|cell| {
        let Ok(guard) = cell.try_borrow() else {
            return None;
        };
        let app = guard.as_ref()?;
        let editor = app.hotkey_editor.as_ref()?;
        Some((app.hwnd, editor.draft))
    });
    let Some((hwnd, draft)) = pending else {
        return;
    };

    match draft {
        Some(hk) => {
            if hotkey::register(hwnd, hk) {
                let _ = hotkey::save_hotkey(Some(hk));
                APP.with(|cell| {
                    if let Ok(mut guard) = cell.try_borrow_mut() {
                        if let Some(ref mut app) = *guard {
                            app.hotkey = Some(hk);
                            app.hotkey_registered = true;
                            app.hotkey_editor = None;
                            app.hover = HitZone::None;
                            app.pressed = HitZone::None;
                            app.invalidate();
                        }
                    }
                });
            } else {
                APP.with(|cell| {
                    if let Ok(mut guard) = cell.try_borrow_mut() {
                        if let Some(ref mut app) = *guard {
                            if let Some(ref mut editor) = app.hotkey_editor {
                                editor.error = Some(format!(
                                    "{} ya está en uso por otra app",
                                    hk.display_string()
                                ));
                            }
                            app.invalidate();
                        }
                    }
                });
            }
        }
        None => {
            hotkey::unregister(hwnd);
            let _ = hotkey::save_hotkey(None);
            APP.with(|cell| {
                if let Ok(mut guard) = cell.try_borrow_mut() {
                    if let Some(ref mut app) = *guard {
                        app.hotkey = None;
                        app.hotkey_registered = false;
                        app.hotkey_editor = None;
                        app.hover = HitZone::None;
                        app.pressed = HitZone::None;
                        app.invalidate();
                    }
                }
            });
        }
    }
}

fn do_open_update_view(trigger_check_if_idle: bool) {
    let was_editing_hotkey = APP.with(|cell| {
        cell.try_borrow()
            .ok()
            .and_then(|g| g.as_ref().map(|a| a.hotkey_editor.is_some()))
            .unwrap_or(false)
    });
    if was_editing_hotkey {
        do_cancel_hotkey_editor();
    }

    let should_show = APP.with(|cell| {
        let Ok(mut guard) = cell.try_borrow_mut() else {
            return false;
        };
        let Some(ref mut app) = *guard else {
            return false;
        };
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
    });

    if should_show {
        do_show_popup();
    }
}

fn do_close_update_view() {
    APP.with(|cell| {
        if let Ok(mut guard) = cell.try_borrow_mut() {
            if let Some(ref mut app) = *guard {
                if !matches!(app.update_snap.phase, UpdatePhase::Applying { .. }) {
                    app.update_view_open = false;
                    app.hover = HitZone::None;
                    app.pressed = HitZone::None;
                    app.invalidate();
                }
            }
        }
    });
}

fn do_open_context_menu() {
    let menu_state = APP.with(|cell| {
        cell.try_borrow().ok().and_then(|g| {
            g.as_ref().map(|app| {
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
            })
        })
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

fn do_toggle_pin() {
    enum PostAction {
        None,
        Reposition,
        Show,
    }
    let (post, hwnd) = APP.with(|cell| {
        let Ok(mut guard) = cell.try_borrow_mut() else {
            return (PostAction::None, None);
        };
        let Some(ref mut app) = *guard else {
            return (PostAction::None, None);
        };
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
    });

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

fn clamp_to_monitor_work_area(x: i32, y: i32, w: i32, h: i32) -> (i32, i32) {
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

fn format_bytes(bytes: u64) -> String {
    if bytes >= 1024 * 1024 {
        format!("{:.1} MB", bytes as f64 / (1024.0 * 1024.0))
    } else if bytes >= 1024 {
        format!("{} KB", bytes / 1024)
    } else {
        format!("{} B", bytes)
    }
}

fn lparam_to_xy(lparam: LPARAM) -> (i32, i32) {
    let x = (lparam.0 & 0xFFFF) as i16 as i32;
    let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
    (x, y)
}

unsafe extern "system" fn wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    // Handle custom TaskbarCreated message (Explorer restart)
    let is_taskbar_created = APP.with(|cell| {
        cell.try_borrow()
            .ok()
            .and_then(|g| {
                g.as_ref()
                    .map(|a| a.taskbar_created_msg != 0 && msg == a.taskbar_created_msg)
            })
            .unwrap_or(false)
    });
    if is_taskbar_created {
        APP.with(|cell| {
            if let Ok(mut guard) = cell.try_borrow_mut() {
                if let Some(ref mut app) = *guard {
                    app.tray.add("MediaPeek — Control multimedia");
                    app.sync_state_from_worker();
                }
            }
        });
        return LRESULT(0);
    }

    match msg {
        WM_ERASEBKGND => LRESULT(1),

        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            let _ = BeginPaint(hwnd, &mut ps);
            APP.with(|cell| {
                if let Ok(mut guard) = cell.try_borrow_mut() {
                    if let Some(ref mut app) = *guard {
                        let params = PaintParams {
                            snap: &app.snapshot,
                            hover: app.hover,
                            pressed: app.pressed,
                            is_pinned: app.pinned,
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
                    }
                }
            });
            let _ = EndPaint(hwnd, &ps);
            LRESULT(0)
        }

        WM_SIZE => {
            let w = (lparam.0 & 0xFFFF) as u32;
            let h = ((lparam.0 >> 16) & 0xFFFF) as u32;
            APP.with(|cell| {
                if let Ok(mut guard) = cell.try_borrow_mut() {
                    if let Some(ref mut app) = *guard {
                        app.renderer.resize(hwnd, w, h);
                    }
                }
            });
            LRESULT(0)
        }

        WM_DPICHANGED => {
            do_position_window();
            let _ = InvalidateRect(hwnd, None, false);
            LRESULT(0)
        }

        WM_ACTIVATE => {
            let active_state = (wparam.0 & 0xFFFF) as u32;
            if active_state == WA_INACTIVE
                && !crate::youtube_uia::SUPPRESS_DEACTIVATE_HIDE
                    .load(std::sync::atomic::Ordering::Acquire)
            {
                let should_hide = APP.with(|cell| {
                    cell.try_borrow()
                        .ok()
                        .and_then(|g| {
                            g.as_ref().map(|a| {
                                a.visible
                                    && !a.pinned
                                    && a.hotkey_editor.is_none()
                                    && !a.is_update_busy_foreground()
                                    && !a.dragging_window
                                    && !a.dragging_volume
                                    && !a.dragging_progress
                            })
                        })
                        .unwrap_or(false)
                });
                if should_hide {
                    do_hide_popup(true);
                }
            }
            LRESULT(0)
        }

        WM_APP_STATE_UPDATED => {
            APP.with(|cell| {
                if let Ok(mut guard) = cell.try_borrow_mut() {
                    if let Some(ref mut app) = *guard {
                        app.sync_state_from_worker();
                    }
                }
            });
            LRESULT(0)
        }

        WM_APP_UPDATE_STATE => {
            APP.with(|cell| {
                if let Ok(mut guard) = cell.try_borrow_mut() {
                    if let Some(ref mut app) = *guard {
                        app.sync_update_state();
                    }
                }
            });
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
            let is_vis = APP.with(|cell| {
                cell.try_borrow()
                    .ok()
                    .and_then(|g| g.as_ref().map(|a| a.visible))
                    .unwrap_or(false)
            });
            if is_vis {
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

        WM_APP_TRAY => {
            let mouse_msg = (lparam.0 & 0xFFFF) as u32;
            match mouse_msg {
                WM_LBUTTONUP => {
                    do_toggle_popup_from_tray();
                }
                WM_RBUTTONUP => {
                    do_open_context_menu();
                }
                NIN_BALLOONUSERCLICK => {
                    do_open_update_view(false);
                }
                _ => {}
            }
            LRESULT(0)
        }

        WM_RBUTTONUP => {
            let allow_menu = APP.with(|cell| {
                cell.try_borrow()
                    .ok()
                    .and_then(|g| {
                        g.as_ref().map(|a| {
                            a.hotkey_editor.is_none()
                                && !a.update_view_open
                                && !a.dragging_window
                                && !a.dragging_volume
                                && !a.dragging_progress
                        })
                    })
                    .unwrap_or(false)
            });
            if allow_menu {
                do_open_context_menu();
            }
            LRESULT(0)
        }

        WM_COMMAND => {
            let id = wparam.0 & 0xFFFF;
            match id {
                IDM_PREV | IDM_PLAY_PAUSE | IDM_NEXT => {
                    APP.with(|cell| {
                        if let Ok(guard) = cell.try_borrow() {
                            if let Some(ref app) = *guard {
                                let cmd = match id {
                                    IDM_PREV => MediaCommand::Previous,
                                    IDM_PLAY_PAUSE => MediaCommand::PlayPause,
                                    _ => MediaCommand::Next,
                                };
                                let _ = app.media.tx.send(cmd);
                            }
                        }
                    });
                }
                IDM_HOTKEY => {
                    do_open_hotkey_editor();
                }
                IDM_AUTOSTART => {
                    let enabled = startup::is_autostart_enabled();
                    let _ = startup::set_autostart(!enabled);
                }
                IDM_CHECK_UPDATES => {
                    do_open_update_view(true);
                }
                IDM_AUTO_UPDATE => {
                    let next = !updater::is_auto_update_enabled();
                    let _ = updater::set_auto_update_enabled(next);
                    APP.with(|cell| {
                        if let Ok(mut guard) = cell.try_borrow_mut() {
                            if let Some(ref mut app) = *guard {
                                app.update_snap.auto_update_enabled = next;
                                if next {
                                    app.updater.check_now(false);
                                }
                                if app.visible {
                                    app.invalidate();
                                }
                            }
                        }
                    });
                }
                IDM_EXIT => {
                    PostQuitMessage(0);
                }
                _ => {}
            }
            LRESULT(0)
        }

        WM_MOUSEMOVE => {
            let (px, py) = lparam_to_xy(lparam);
            let mut move_window_to: Option<(i32, i32, bool)> = None;

            APP.with(|cell| {
                if let Ok(mut guard) = cell.try_borrow_mut() {
                    if let Some(ref mut app) = *guard {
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
                            return;
                        }
                        if app.dragging_progress {
                            app.update_progress_preview_from_x(dx);
                            return;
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
                            move_window_to = Some((nx, ny, pinned_changed));
                            return;
                        }

                        let new_hover = app.hit_test(dx, dy);
                        if new_hover != app.hover {
                            app.hover = new_hover;
                            app.invalidate();
                        }
                    }
                }
            });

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

        WM_MOUSELEAVE => {
            APP.with(|cell| {
                if let Ok(mut guard) = cell.try_borrow_mut() {
                    if let Some(ref mut app) = *guard {
                        app.tracking_mouse = false;
                        if !app.dragging_volume
                            && !app.dragging_progress
                            && app.hover != HitZone::None
                        {
                            app.hover = HitZone::None;
                            app.invalidate();
                        }
                    }
                }
            });
            LRESULT(0)
        }

        WM_SETCURSOR => {
            let hand_cursor = APP.with(|cell| {
                cell.try_borrow()
                    .ok()
                    .and_then(|g| {
                        g.as_ref().and_then(|a| {
                            if (a.hover != HitZone::None || a.dragging_volume || a.dragging_progress)
                                && !a.cursor_hand.is_invalid()
                            {
                                Some(a.cursor_hand)
                            } else {
                                None
                            }
                        })
                    })
            });
            if let Some(hcur) = hand_cursor {
                SetCursor(hcur);
                return LRESULT(1);
            }
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }

        WM_LBUTTONDOWN => {
            let (px, py) = lparam_to_xy(lparam);
            let mut need_capture = false;

            APP.with(|cell| {
                if let Ok(mut guard) = cell.try_borrow_mut() {
                    if let Some(ref mut app) = *guard {
                        let scale = app.scale();
                        let dx = px as f32 / scale;
                        let dy = py as f32 / scale;
                        let zone = app.hit_test(dx, dy);
                        app.pressed = zone;
                        need_capture = true;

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
                    }
                }
            });

            if need_capture {
                SetCapture(hwnd);
            }
            LRESULT(0)
        }

        WM_LBUTTONUP => {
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
            let mut post_click = PostClick::None;

            APP.with(|cell| {
                if let Ok(mut guard) = cell.try_borrow_mut() {
                    if let Some(ref mut app) = *guard {
                        if app.dragging_volume {
                            app.dragging_volume = false;
                            app.drag_vol = None;
                            app.pressed = HitZone::None;
                            app.invalidate();
                            return;
                        }
                        if app.dragging_progress {
                            let scale = app.scale();
                            let dx = px as f32 / scale;
                            let frac = AppState::prog_x_to_fraction(dx);
                            app.dragging_progress = false;
                            app.drag_prog = None;
                            app.pressed = HitZone::None;
                            let _ = app.media.tx.send(MediaCommand::SeekFraction(frac));
                            app.invalidate();
                            return;
                        }
                        if app.dragging_window {
                            app.dragging_window = false;
                            app.pressed = HitZone::None;
                            app.invalidate();
                            return;
                        }

                        let scale = app.scale();
                        let dx = px as f32 / scale;
                        let dy = py as f32 / scale;
                        let release_zone = app.hit_test(dx, dy);
                        let pressed_zone = app.pressed;
                        app.pressed = HitZone::None;

                        if release_zone == pressed_zone {
                            match release_zone {
                                HitZone::PinBtn => post_click = PostClick::TogglePin,
                                HitZone::UpdateBadge => post_click = PostClick::OpenUpdateView,
                                HitZone::UpdateClose => post_click = PostClick::CloseUpdateView,
                                HitZone::UpdateLeft => match &app.update_snap.phase {
                                    UpdatePhase::Available(info) => {
                                        post_click = PostClick::OpenUrl(info.release_url.clone());
                                    }
                                    UpdatePhase::Error { release_url, .. } => {
                                        post_click = PostClick::OpenUrl(release_url.clone());
                                    }
                                    _ => {}
                                },
                                HitZone::UpdateMid => match &app.update_snap.phase {
                                    UpdatePhase::Available(_) => {
                                        post_click = PostClick::CloseUpdateView;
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
                                        post_click = PostClick::CloseUpdateView;
                                    }
                                    _ => {}
                                },
                                HitZone::HotkeyClose => post_click = PostClick::CancelHotkey,
                                HitZone::HotkeySave => post_click = PostClick::SaveHotkey,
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
                    }
                }
            });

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

        WM_LBUTTONDBLCLK => {
            let (px, py) = lparam_to_xy(lparam);
            let reset_pos = APP.with(|cell| {
                let Ok(mut guard) = cell.try_borrow_mut() else {
                    return false;
                };
                let Some(ref mut app) = *guard else {
                    return false;
                };
                let scale = app.scale();
                let dx = px as f32 / scale;
                let dy = py as f32 / scale;
                if app.hit_test(dx, dy) == HitZone::None && dy < 36.0 {
                    app.custom_pos = None;
                    true
                } else {
                    false
                }
            });
            if reset_pos {
                do_position_window();
                let _ = InvalidateRect(hwnd, None, false);
            }
            LRESULT(0)
        }

        WM_MOUSEWHEEL => {
            let delta = ((wparam.0 >> 16) as i16) as f32 / WHEEL_DELTA as f32;
            APP.with(|cell| {
                if let Ok(guard) = cell.try_borrow() {
                    if let Some(ref app) = *guard {
                        if app.hotkey_editor.is_none() && !app.update_view_open {
                            let _ = app.media.tx.send(MediaCommand::AdjustVolume(delta * 0.05));
                        }
                    }
                }
            });
            LRESULT(0)
        }

        WM_KEYDOWN | WM_SYSKEYDOWN => {
            let vk = wparam.0 as u32;
            enum KeyPost {
                None,
                Hide,
                CancelHotkey,
                CloseUpdate,
                PassToDef,
            }
            let mut post = KeyPost::None;

            APP.with(|cell| {
                if let Ok(mut guard) = cell.try_borrow_mut() {
                    if let Some(ref mut app) = *guard {
                        if let Some(ref mut editor) = app.hotkey_editor {
                            let mods = hotkey::current_modifiers_pressed();
                            if vk == VK_ESCAPE.0 as u32 && mods == 0 {
                                post = KeyPost::CancelHotkey;
                            } else if hotkey::is_modifier_vk(vk) {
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
                                    editor.error = Some(
                                        "Usá Ctrl, Alt o Win + una tecla (o F1–F24)".to_string(),
                                    );
                                }
                                app.invalidate();
                            }
                            return;
                        }

                        if msg == WM_SYSKEYDOWN {
                            post = KeyPost::PassToDef;
                            return;
                        }

                        if app.update_view_open {
                            if vk as u16 == VK_ESCAPE.0
                                && !matches!(app.update_snap.phase, UpdatePhase::Applying { .. })
                            {
                                post = KeyPost::CloseUpdate;
                            }
                            return;
                        }

                        let vk16 = vk as u16;
                        if vk16 == VK_ESCAPE.0 && !app.pinned {
                            post = KeyPost::Hide;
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
                    }
                }
            });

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

        WM_KEYUP | WM_SYSKEYUP => {
            let handled = APP.with(|cell| {
                let Ok(mut guard) = cell.try_borrow_mut() else {
                    return false;
                };
                let Some(ref mut app) = *guard else {
                    return false;
                };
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
            });
            if handled {
                LRESULT(0)
            } else {
                DefWindowProcW(hwnd, msg, wparam, lparam)
            }
        }

        WM_CHAR | WM_SYSCHAR => {
            let editing = APP.with(|cell| {
                cell.try_borrow()
                    .ok()
                    .and_then(|g| g.as_ref().map(|a| a.hotkey_editor.is_some()))
                    .unwrap_or(false)
            });
            if editing {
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
