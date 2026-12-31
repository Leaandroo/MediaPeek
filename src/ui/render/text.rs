use windows::core::w;
use windows::Win32::Graphics::Direct2D::Common::{D2D_POINT_2F, D2D_RECT_F};
use windows::Win32::Graphics::Direct2D::{
    ID2D1HwndRenderTarget, ID2D1SolidColorBrush, D2D1_DRAW_TEXT_OPTIONS_CLIP,
};
use windows::Win32::Graphics::DirectWrite::{
    IDWriteFactory, IDWriteTextFormat, IDWriteTextLayout, DWRITE_FONT_STRETCH_NORMAL,
    DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_WEIGHT, DWRITE_LINE_METRICS,
    DWRITE_LINE_SPACING_METHOD_UNIFORM, DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
    DWRITE_PARAGRAPH_ALIGNMENT_NEAR, DWRITE_TEXT_ALIGNMENT, DWRITE_TEXT_ALIGNMENT_LEADING,
    DWRITE_TEXT_METRICS, DWRITE_TRIMMING, DWRITE_TRIMMING_GRANULARITY_CHARACTER,
    DWRITE_WORD_WRAPPING_EMERGENCY_BREAK, DWRITE_WORD_WRAPPING_NO_WRAP,
};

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

pub(super) unsafe fn create_text_format(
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

pub(super) unsafe fn create_wrapped_text_format(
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

pub(super) unsafe fn build_wrapped_clamped_layout(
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

#[allow(clippy::too_many_arguments)]
pub(super) unsafe fn draw_text_ellipsis_cap_centered(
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

pub(super) unsafe fn draw_text_ellipsis(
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
