use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_COLOR_F, D2D1_FIGURE_BEGIN_FILLED, D2D1_FIGURE_BEGIN_HOLLOW, D2D1_FIGURE_END_CLOSED,
    D2D1_FIGURE_END_OPEN, D2D_POINT_2F, D2D_RECT_F,
};
use windows::Win32::Graphics::Direct2D::{
    ID2D1Factory, ID2D1HwndRenderTarget, ID2D1PathGeometry, ID2D1SolidColorBrush, ID2D1StrokeStyle,
    D2D1_ELLIPSE, D2D1_QUADRATIC_BEZIER_SEGMENT, D2D1_ROUNDED_RECT,
};
use windows::Win32::Graphics::DirectWrite::{IDWriteFactory, IDWriteTextFormat};

use crate::ui::layout::{rect, rgba, DEV_BADGE_RECT};

use super::text::draw_text_ellipsis;

pub(super) unsafe fn draw_status_dot(
    rt: &ID2D1HwndRenderTarget,
    brush: &ID2D1SolidColorBrush,
    dot_color: D2D1_COLOR_F,
    halo_alpha: Option<f32>,
) {
    if let Some(alpha) = halo_alpha {
        let halo = D2D1_COLOR_F {
            a: alpha,
            ..dot_color
        };
        brush.SetColor(&halo);
        rt.FillEllipse(
            &D2D1_ELLIPSE {
                point: D2D_POINT_2F { x: 19.0, y: 20.0 },
                radiusX: 6.0,
                radiusY: 6.0,
            },
            brush,
        );
    }
    brush.SetColor(&dot_color);
    rt.FillEllipse(
        &D2D1_ELLIPSE {
            point: D2D_POINT_2F { x: 19.0, y: 20.0 },
            radiusX: 3.4,
            radiusY: 3.4,
        },
        brush,
    );
}

pub(super) unsafe fn draw_dev_badge(
    rt: &ID2D1HwndRenderTarget,
    dwrite: &IDWriteFactory,
    fmt_badge: &IDWriteTextFormat,
    brush: &ID2D1SolidColorBrush,
) -> windows::core::Result<()> {
    let rr = D2D1_ROUNDED_RECT {
        rect: DEV_BADGE_RECT,
        radiusX: 4.5,
        radiusY: 4.5,
    };
    brush.SetColor(&rgba(255, 176, 59, 0.20));
    rt.FillRoundedRectangle(&rr, brush);
    brush.SetColor(&rgba(255, 188, 84, 0.65));
    rt.DrawRoundedRectangle(&rr, brush, 1.0, None);
    brush.SetColor(&rgba(255, 214, 134, 0.98));
    draw_text_ellipsis(rt, dwrite, fmt_badge, "dev", DEV_BADGE_RECT, brush)
}

pub(super) unsafe fn draw_close_button(
    rt: &ID2D1HwndRenderTarget,
    brush: &ID2D1SolidColorBrush,
    stroke: &ID2D1StrokeStyle,
    bounds: D2D_RECT_F,
    hovered: bool,
    pressed: bool,
) {
    if hovered || pressed {
        let bg = if pressed {
            rgba(255, 255, 255, 0.16)
        } else {
            rgba(255, 255, 255, 0.10)
        };
        brush.SetColor(&bg);
        rt.FillRoundedRectangle(
            &D2D1_ROUNDED_RECT {
                rect: bounds,
                radiusX: 6.0,
                radiusY: 6.0,
            },
            brush,
        );
    }
    let cx = (bounds.left + bounds.right) * 0.5;
    let cy = (bounds.top + bounds.bottom) * 0.5;
    brush.SetColor(&if hovered {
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
        brush,
        1.6,
        stroke,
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
        brush,
        1.6,
        stroke,
    );
}

#[allow(clippy::too_many_arguments)]
pub(super) unsafe fn draw_pill_button(
    rt: &ID2D1HwndRenderTarget,
    dwrite: &IDWriteFactory,
    fmt_btn: &IDWriteTextFormat,
    brush: &ID2D1SolidColorBrush,
    bounds: D2D_RECT_F,
    label: &str,
    hovered: bool,
    pressed: bool,
    accent: bool,
) -> windows::core::Result<()> {
    let bg = if accent {
        if pressed {
            rgba(72, 186, 240, 0.92)
        } else if hovered {
            rgba(116, 214, 255, 0.98)
        } else {
            rgba(96, 205, 255, 0.92)
        }
    } else if pressed {
        rgba(255, 255, 255, 0.16)
    } else if hovered {
        rgba(255, 255, 255, 0.12)
    } else {
        rgba(255, 255, 255, 0.07)
    };
    let rr = D2D1_ROUNDED_RECT {
        rect: bounds,
        radiusX: 7.0,
        radiusY: 7.0,
    };
    brush.SetColor(&bg);
    rt.FillRoundedRectangle(&rr, brush);
    if !accent {
        brush.SetColor(&rgba(255, 255, 255, 0.09));
        rt.DrawRoundedRectangle(&rr, brush, 1.0, None);
    }
    let text_col = if accent {
        rgba(12, 16, 24, 0.98)
    } else {
        rgba(226, 230, 242, 0.94)
    };
    brush.SetColor(&text_col);
    draw_text_ellipsis(rt, dwrite, fmt_btn, label, bounds, brush)
}

pub(super) unsafe fn draw_transport_button(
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

pub(super) unsafe fn build_play_geometry(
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

pub(super) unsafe fn draw_pause_icon(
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

pub(super) unsafe fn build_skip_triangle_geometry(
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

pub(super) unsafe fn draw_skip_icon(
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

pub(super) unsafe fn draw_chevron(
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

pub(super) unsafe fn build_pin_geometry(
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

pub(super) unsafe fn build_speaker_cone_geometry(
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

pub(super) unsafe fn build_wave_arc_geometry(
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

pub(super) unsafe fn draw_music_note_icon(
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
