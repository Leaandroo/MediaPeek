mod hotkey_view;
mod media_view;
mod text;
mod update_view;
mod widgets;

use windows::core::{Interface, PCWSTR};
use windows::Foundation::Numerics::Matrix3x2;
use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_COLOR_F, D2D1_PIXEL_FORMAT, D2D_POINT_2F, D2D_SIZE_U,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1CreateFactory, ID2D1Bitmap, ID2D1Factory, ID2D1Geometry, ID2D1HwndRenderTarget,
    ID2D1PathGeometry, ID2D1SolidColorBrush, ID2D1StrokeStyle, D2D1_CAP_STYLE_ROUND,
    D2D1_FACTORY_TYPE_SINGLE_THREADED, D2D1_HWND_RENDER_TARGET_PROPERTIES, D2D1_LINE_JOIN_ROUND,
    D2D1_PRESENT_OPTIONS_NONE, D2D1_RENDER_TARGET_PROPERTIES, D2D1_ROUNDED_RECT,
    D2D1_STROKE_STYLE_PROPERTIES,
};
use windows::Win32::Graphics::DirectWrite::{
    DWriteCreateFactory, IDWriteFactory, IDWriteTextFormat, IDWriteTextLayout,
    DWRITE_FACTORY_TYPE_SHARED, DWRITE_FONT_WEIGHT_BOLD, DWRITE_FONT_WEIGHT_MEDIUM,
    DWRITE_FONT_WEIGHT_REGULAR, DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_TEXT_ALIGNMENT_CENTER,
    DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_TEXT_ALIGNMENT_TRAILING,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::Graphics::Imaging::{
    CLSID_WICImagingFactory, GUID_WICPixelFormat32bppPBGRA, IWICBitmapSource, IWICImagingFactory,
    WICBitmapDitherTypeNone, WICBitmapPaletteTypeCustom, WICDecodeMetadataCacheOnDemand,
};
use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER};
use windows::Win32::UI::Shell::{SHGetFileInfoW, SHFILEINFOW, SHGFI_ICON, SHGFI_LARGEICON};
use windows::Win32::UI::WindowsAndMessaging::{
    DestroyIcon, GetClientRect, PrivateExtractIconsW, HICON,
};

use crate::audio_media::MediaAppItem;
use crate::to_wide_null;

use super::layout::{
    rect, rgba, PaintParams, WindowBackdropCaps, ART_RECT, CARD_H, CARD_W, NEXT_CX, NEXT_CY,
    PIN_CX, PIN_CY, PLAY_CX, PLAY_CY, PREV_CX, PREV_CY, SPEAKER_CX, SPEAKER_CY,
};
use super::window::get_window_dpi;

use text::{build_wrapped_clamped_layout, create_text_format, create_wrapped_text_format};
use widgets::{
    build_pin_geometry, build_play_geometry, build_skip_triangle_geometry,
    build_speaker_cone_geometry, build_wave_arc_geometry,
};

pub(super) struct Renderer {
    pub(self) dwrite_factory: IDWriteFactory,
    wic_factory: IWICImagingFactory,
    d2d_factory: ID2D1Factory,
    rt: Option<ID2D1HwndRenderTarget>,
    brush: Option<ID2D1SolidColorBrush>,
    pub(self) stroke_round: ID2D1StrokeStyle,
    pub(self) art_clip_geom: ID2D1Geometry,
    pub(self) geom_play: ID2D1PathGeometry,
    pub(self) geom_prev: ID2D1PathGeometry,
    pub(self) geom_next: ID2D1PathGeometry,
    pub(self) geom_pin_filled: ID2D1PathGeometry,
    pub(self) geom_pin_outline: ID2D1PathGeometry,
    pub(self) geom_speaker_cone: ID2D1PathGeometry,
    pub(self) geom_wave_inner: ID2D1PathGeometry,
    pub(self) geom_wave_outer: ID2D1PathGeometry,
    pub(self) fmt_app: IDWriteTextFormat,
    fmt_title: IDWriteTextFormat,
    pub(self) fmt_artist: IDWriteTextFormat,
    pub(self) fmt_small_center: IDWriteTextFormat,
    pub(self) fmt_dev_badge: IDWriteTextFormat,
    pub(self) fmt_time_left: IDWriteTextFormat,
    pub(self) fmt_time_right: IDWriteTextFormat,
    pub(self) fmt_pct: IDWriteTextFormat,
    pub(self) fmt_hotkey_combo: IDWriteTextFormat,
    pub(self) fmt_btn_center: IDWriteTextFormat,
    cached_thumb_id: u64,
    pub(self) cached_thumb_bmp: Option<ID2D1Bitmap>,
    cached_icon_path: String,
    pub(self) cached_icon_bmp: Option<ID2D1Bitmap>,
    cached_title_text: String,
    pub(self) cached_title_layout: Option<IDWriteTextLayout>,
    pub(self) cached_title_lines: u32,
}

impl Renderer {
    pub(super) fn new() -> windows::core::Result<Self> {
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
            let geom_speaker_cone =
                build_speaker_cone_geometry(&d2d_factory, SPEAKER_CX, SPEAKER_CY)?;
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
            let fmt_dev_badge = create_text_format(
                &dwrite_factory,
                10.0,
                DWRITE_FONT_WEIGHT_BOLD,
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
                fmt_dev_badge,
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

    pub(super) fn resize(&mut self, hwnd: HWND, width: u32, height: u32) {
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
        if let Ok((layout, lines)) = unsafe {
            build_wrapped_clamped_layout(&self.dwrite_factory, &self.fmt_title, title_str, 240.0, 2)
        } {
            self.cached_title_text.clear();
            self.cached_title_text.push_str(title_str);
            self.cached_title_layout = Some(layout);
            self.cached_title_lines = lines;
        }
    }

    pub(super) fn paint(&mut self, hwnd: HWND, params: &PaintParams<'_>) {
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
        draw_card_background(rt, brush, params.backdrop);

        if let Some(editor) = params.hotkey_editor {
            return self.draw_hotkey_editor(
                rt,
                brush,
                editor,
                params.saved_hotkey,
                params.hotkey_registered,
                params.dev_mode,
                params.hover,
                params.pressed,
            );
        }

        if params.update_view_open {
            return self.draw_update_view(
                rt,
                brush,
                params.update_snap,
                params.dev_mode,
                params.hover,
                params.pressed,
            );
        }

        self.draw_media_view(rt, brush, params)
    }

    pub(self) unsafe fn draw_pin_icon(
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

    pub(self) unsafe fn draw_speaker_icon(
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

unsafe fn draw_card_background(
    rt: &ID2D1HwndRenderTarget,
    brush: &ID2D1SolidColorBrush,
    backdrop: WindowBackdropCaps,
) {
    if backdrop.native_corners {
        // Windows 11: native DWM rounded corners & border; translucent over Acrylic (22H2+)
        // or rich matte slate on Win11 21H2 where DWMWA_SYSTEMBACKDROP_TYPE isn't available.
        let bg_alpha = if backdrop.native_acrylic { 0.84 } else { 0.96 };
        brush.SetColor(&rgba(22, 23, 30, bg_alpha));
        rt.FillRectangle(&rect(0.0, 0.0, CARD_W, CARD_H), brush);

        // Subtle top highlight line
        brush.SetColor(&rgba(255, 255, 255, 0.09));
        rt.DrawLine(
            D2D_POINT_2F { x: 0.0, y: 0.5 },
            D2D_POINT_2F { x: CARD_W, y: 0.5 },
            brush,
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

        brush.SetColor(&rgba(25, 27, 35, 0.97));
        rt.FillRoundedRectangle(&card_rr, brush);

        // Subtle inner top highlight
        brush.SetColor(&rgba(255, 255, 255, 0.08));
        rt.DrawLine(
            D2D_POINT_2F { x: 11.0, y: 1.75 },
            D2D_POINT_2F {
                x: CARD_W - 11.0,
                y: 1.75,
            },
            brush,
            1.0,
            None,
        );

        // Crisp rounded Fluent border
        brush.SetColor(&rgba(255, 255, 255, 0.14));
        rt.DrawRoundedRectangle(&card_rr, brush, 1.0, None);
    }
}
