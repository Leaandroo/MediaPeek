use windows::Win32::Graphics::Direct2D::Common::D2D1_COLOR_F;
use windows::Win32::Graphics::Direct2D::{
    ID2D1HwndRenderTarget, ID2D1SolidColorBrush, D2D1_ROUNDED_RECT,
};

use crate::ui::layout::{
    format_bytes, header_title_left, rect, rgba, HitZone, CARD_W, UPDATE_BTN_LEFT, UPDATE_BTN_MID,
    UPDATE_BTN_RIGHT, UPDATE_CARD_RECT, UPDATE_CLOSE_BTN,
};
use crate::updater::{UpdatePhase, UpdateSnapshot, CURRENT_VERSION};

use super::text::draw_text_ellipsis;
use super::widgets::{draw_close_button, draw_dev_badge, draw_pill_button, draw_status_dot};
use super::Renderer;

impl Renderer {
    pub(super) unsafe fn draw_update_view(
        &self,
        rt: &ID2D1HwndRenderTarget,
        brush: &ID2D1SolidColorBrush,
        update_snap: &UpdateSnapshot,
        dev_mode: bool,
        hover: HitZone,
        pressed: HitZone,
    ) -> windows::core::Result<()> {
        let set_color = |c: D2D1_COLOR_F| {
            brush.SetColor(&c);
            brush
        };

        let is_applying = matches!(update_snap.phase, UpdatePhase::Applying { .. });

        // Header dot, optional dev badge & title
        let dot_col = match update_snap.phase {
            UpdatePhase::Error { .. } => rgba(255, 124, 124, 1.0),
            UpdatePhase::UpToDate { .. } => rgba(76, 217, 138, 1.0),
            _ => rgba(96, 205, 255, 1.0),
        };
        draw_status_dot(rt, brush, dot_col, Some(0.22));
        if dev_mode {
            draw_dev_badge(rt, &self.dwrite_factory, &self.fmt_dev_badge, brush)?;
        }

        draw_text_ellipsis(
            rt,
            &self.dwrite_factory,
            &self.fmt_app,
            "Actualizaciones — MediaPeek",
            rect(header_title_left(dev_mode), 10.0, 302.0, 30.0),
            set_color(rgba(226, 230, 242, 0.96)),
        )?;

        if !is_applying {
            draw_close_button(
                rt,
                brush,
                &self.stroke_round,
                UPDATE_CLOSE_BTN,
                hover == HitZone::UpdateClose,
                pressed == HitZone::UpdateClose,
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
                        rect: rect(
                            track.left,
                            track.top,
                            fill_r.max(track.left + 6.0),
                            track.bottom,
                        ),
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
        let btn = |r, label, zone, accent| {
            draw_pill_button(
                rt,
                &self.dwrite_factory,
                &self.fmt_btn_center,
                brush,
                r,
                label,
                hover == zone,
                pressed == zone,
                accent,
            )
        };

        match &update_snap.phase {
            UpdatePhase::Available(_) => {
                btn(UPDATE_BTN_LEFT, "Ver cambios", HitZone::UpdateLeft, false)?;
                btn(UPDATE_BTN_MID, "Más tarde", HitZone::UpdateMid, false)?;
                btn(UPDATE_BTN_RIGHT, "Actualizar", HitZone::UpdateRight, true)?;
            }
            UpdatePhase::Downloading { .. } => {
                btn(UPDATE_BTN_RIGHT, "Cancelar", HitZone::UpdateRight, false)?;
            }
            UpdatePhase::Checking => {
                btn(UPDATE_BTN_RIGHT, "Cerrar", HitZone::UpdateRight, false)?;
            }
            UpdatePhase::UpToDate { .. } | UpdatePhase::Idle => {
                btn(UPDATE_BTN_MID, "Reintentar", HitZone::UpdateMid, false)?;
                btn(UPDATE_BTN_RIGHT, "Cerrar", HitZone::UpdateRight, true)?;
            }
            UpdatePhase::Error { .. } => {
                btn(UPDATE_BTN_LEFT, "GitHub", HitZone::UpdateLeft, false)?;
                btn(UPDATE_BTN_MID, "Reintentar", HitZone::UpdateMid, false)?;
                btn(UPDATE_BTN_RIGHT, "Cerrar", HitZone::UpdateRight, true)?;
            }
            UpdatePhase::Verifying { .. } | UpdatePhase::Applying { .. } => {}
        }

        Ok(())
    }
}
