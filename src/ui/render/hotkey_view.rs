use windows::Win32::Graphics::Direct2D::Common::D2D1_COLOR_F;
use windows::Win32::Graphics::Direct2D::{
    ID2D1HwndRenderTarget, ID2D1SolidColorBrush, D2D1_ROUNDED_RECT,
};

use crate::hotkey::{self, Hotkey};
use crate::ui::layout::{
    header_title_left, rect, rgba, HitZone, HotkeyEditorState, CARD_W, HOTKEY_BOX_RECT,
    HOTKEY_CLEAR_BTN, HOTKEY_CLOSE_BTN, HOTKEY_RESET_BTN, HOTKEY_SAVE_BTN,
};

use super::text::draw_text_ellipsis;
use super::widgets::{draw_close_button, draw_dev_badge, draw_pill_button, draw_status_dot};
use super::Renderer;

impl Renderer {
    #[allow(clippy::too_many_arguments)]
    pub(super) unsafe fn draw_hotkey_editor(
        &self,
        rt: &ID2D1HwndRenderTarget,
        brush: &ID2D1SolidColorBrush,
        editor: &HotkeyEditorState,
        saved_hotkey: Option<Hotkey>,
        hotkey_registered: bool,
        dev_mode: bool,
        hover: HitZone,
        pressed: HitZone,
    ) -> windows::core::Result<()> {
        let set_color = |c: D2D1_COLOR_F| {
            brush.SetColor(&c);
            brush
        };

        // Header dot, optional dev badge & title
        draw_status_dot(rt, brush, rgba(96, 205, 255, 1.0), Some(0.22));
        if dev_mode {
            draw_dev_badge(rt, &self.dwrite_factory, &self.fmt_dev_badge, brush)?;
        }

        draw_text_ellipsis(
            rt,
            &self.dwrite_factory,
            &self.fmt_app,
            "Atajo global — MediaPeek",
            rect(header_title_left(dev_mode), 10.0, 302.0, 30.0),
            set_color(rgba(226, 230, 242, 0.96)),
        )?;

        draw_close_button(
            rt,
            brush,
            &self.stroke_round,
            HOTKEY_CLOSE_BTN,
            hover == HitZone::HotkeyClose,
            pressed == HitZone::HotkeyClose,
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
        draw_pill_button(
            rt,
            &self.dwrite_factory,
            &self.fmt_btn_center,
            brush,
            HOTKEY_CLEAR_BTN,
            "Desactivar",
            hover == HitZone::HotkeyClear,
            pressed == HitZone::HotkeyClear,
            false,
        )?;
        draw_pill_button(
            rt,
            &self.dwrite_factory,
            &self.fmt_btn_center,
            brush,
            HOTKEY_RESET_BTN,
            "Por defecto",
            hover == HitZone::HotkeyReset,
            pressed == HitZone::HotkeyReset,
            false,
        )?;
        draw_pill_button(
            rt,
            &self.dwrite_factory,
            &self.fmt_btn_center,
            brush,
            HOTKEY_SAVE_BTN,
            "Guardar",
            hover == HitZone::HotkeySave,
            pressed == HitZone::HotkeySave,
            true,
        )?;

        Ok(())
    }
}
