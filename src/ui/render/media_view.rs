use windows::Foundation::Numerics::Matrix3x2;
use windows::Win32::Graphics::Direct2D::Common::{D2D1_COLOR_F, D2D_POINT_2F};
use windows::Win32::Graphics::Direct2D::{
    ID2D1HwndRenderTarget, ID2D1SolidColorBrush, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
    D2D1_BITMAP_INTERPOLATION_MODE_LINEAR, D2D1_DRAW_TEXT_OPTIONS_CLIP, D2D1_ELLIPSE,
    D2D1_LAYER_OPTIONS_NONE, D2D1_LAYER_PARAMETERS, D2D1_ROUNDED_RECT,
};

use crate::audio_media::MediaAppItem;
use crate::ui::layout::{
    format_duration, header_title_left, rect, rgba, HitZone, PaintParams, APP_COUNT_RECT,
    APP_NEXT_BTN, APP_PREV_BTN, ART_RECT, CARD_W, MUTE_BTN, NEXT_BTN, NEXT_CX, NEXT_CY, PIN_BTN,
    PLAY_BTN, PLAY_CX, PLAY_CY, PREV_BTN, PREV_CX, PREV_CY, PROG_TIME_LEFT, PROG_TIME_RIGHT,
    PROG_TRACK_LEFT, PROG_TRACK_RIGHT, PROG_TRACK_Y, SLIDER_TRACK_LEFT, SLIDER_TRACK_RIGHT,
    SLIDER_TRACK_Y, UPDATE_BADGE_MULTI_RECT, UPDATE_BADGE_SINGLE_RECT, VOL_PCT_RECT,
};

use super::text::{draw_text_ellipsis, draw_text_ellipsis_cap_centered};
use super::widgets::{
    draw_chevron, draw_dev_badge, draw_music_note_icon, draw_pause_icon, draw_skip_icon,
    draw_status_dot, draw_transport_button,
};
use super::Renderer;

impl Renderer {
    pub(super) unsafe fn draw_media_view(
        &self,
        rt: &ID2D1HwndRenderTarget,
        brush: &ID2D1SolidColorBrush,
        params: &PaintParams<'_>,
    ) -> windows::core::Result<()> {
        let cur = params.snap.current();
        let has_app = cur.is_some();
        let is_playing = cur.map(|c| c.is_playing).unwrap_or(false);

        self.draw_media_header(rt, brush, params, cur, has_app, is_playing)?;
        self.draw_album_art(rt, brush, is_playing, has_app);
        self.draw_metadata_and_transport(rt, brush, params, cur, has_app, is_playing)?;
        self.draw_progress_row(rt, brush, params, cur)?;
        self.draw_volume_row(rt, brush, params, cur)?;

        Ok(())
    }

    unsafe fn draw_media_header(
        &self,
        rt: &ID2D1HwndRenderTarget,
        brush: &ID2D1SolidColorBrush,
        params: &PaintParams<'_>,
        cur: Option<&MediaAppItem>,
        has_app: bool,
        is_playing: bool,
    ) -> windows::core::Result<()> {
        let snap = params.snap;
        let hover = params.hover;
        let pressed = params.pressed;
        let is_pinned = params.is_pinned;
        let update_avail = params.update_snap.available.as_ref();

        let set_color = |c: D2D1_COLOR_F| {
            brush.SetColor(&c);
            brush
        };

        // Status dot
        let dot_color = if is_playing {
            rgba(76, 217, 138, 1.0)
        } else if has_app {
            rgba(245, 194, 107, 0.9)
        } else {
            rgba(130, 134, 148, 0.65)
        };
        draw_status_dot(rt, brush, dot_color, is_playing.then_some(0.25));

        if params.dev_mode {
            draw_dev_badge(rt, &self.dwrite_factory, &self.fmt_dev_badge, brush)?;
        }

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
            rect(header_title_left(params.dev_mode), 10.0, app_right, 30.0),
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

    unsafe fn draw_metadata_and_transport(
        &self,
        rt: &ID2D1HwndRenderTarget,
        brush: &ID2D1SolidColorBrush,
        params: &PaintParams<'_>,
        cur: Option<&MediaAppItem>,
        has_app: bool,
        is_playing: bool,
    ) -> windows::core::Result<()> {
        let hover = params.hover;
        let pressed = params.pressed;
        let set_color = |c: D2D1_COLOR_F| {
            brush.SetColor(&c);
            brush
        };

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

        Ok(())
    }

    unsafe fn draw_progress_row(
        &self,
        rt: &ID2D1HwndRenderTarget,
        brush: &ID2D1SolidColorBrush,
        params: &PaintParams<'_>,
        cur: Option<&MediaAppItem>,
    ) -> windows::core::Result<()> {
        let hover = params.hover;
        let pressed = params.pressed;
        let set_color = |c: D2D1_COLOR_F| {
            brush.SetColor(&c);
            brush
        };

        let is_vlc_card = cur.map(|c| c.is_vlc()).unwrap_or(false);
        let vlc_connected = cur.map(|c| c.vlc_http_connected).unwrap_or(false);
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
            return Ok(());
        }

        let dur_secs = cur.map(|c| c.duration_secs).unwrap_or(0.0);
        let valid_tl = has_tl && dur_secs.is_finite() && dur_secs > 0.0;
        let pos_frac = if valid_tl {
            params
                .drag_prog_override
                .unwrap_or_else(|| {
                    let raw = cur.map(|c| c.position_secs).unwrap_or(0.0) / dur_secs;
                    if raw.is_finite() {
                        raw as f32
                    } else {
                        0.0
                    }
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

        Ok(())
    }

    unsafe fn draw_volume_row(
        &self,
        rt: &ID2D1HwndRenderTarget,
        brush: &ID2D1SolidColorBrush,
        params: &PaintParams<'_>,
        cur: Option<&MediaAppItem>,
    ) -> windows::core::Result<()> {
        let hover = params.hover;
        let pressed = params.pressed;
        let set_color = |c: D2D1_COLOR_F| {
            brush.SetColor(&c);
            brush
        };

        // Divider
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
}
