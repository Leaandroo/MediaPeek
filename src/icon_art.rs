/// Shared procedural icon rasterizer ("Peek Card") used by both `build.rs`
/// (embedded `.ico` at 32x32 + 64x64) and `src/tray.rs` (runtime 32x32 System Tray HICONs).
///
/// Returns `size * size` top-down ARGB (`0xAARRGGBB`, little-endian BGRA) pixels.
pub fn render_app_icon_argb(size: usize, playing: bool, show_active_dot: bool) -> Vec<u32> {
    let scale = size as f32 / 32.0;
    let mut pixels = vec![0u32; size * size];

    let blend = |dst: u32, r: u8, g: u8, b: u8, a: f32| -> u32 {
        let a = a.clamp(0.0, 1.0);
        if a <= 0.001 {
            return dst;
        }
        let da = ((dst >> 24) & 0xFF) as f32 / 255.0;
        let dr = ((dst >> 16) & 0xFF) as f32;
        let dg = ((dst >> 8) & 0xFF) as f32;
        let db = (dst & 0xFF) as f32;

        let out_a = a + da * (1.0 - a);
        if out_a <= 0.001 {
            return 0;
        }
        let out_r = (r as f32 * a + dr * da * (1.0 - a)) / out_a;
        let out_g = (g as f32 * a + dg * da * (1.0 - a)) / out_a;
        let out_b = (b as f32 * a + db * da * (1.0 - a)) / out_a;

        (((out_a * 255.0).round() as u32) << 24)
            | (((out_r.round() as u32) & 0xFF) << 16)
            | (((out_g.round() as u32) & 0xFF) << 8)
            | ((out_b.round() as u32) & 0xFF)
    };

    // Signed distance to a rounded rectangle centered at (cx, cy) with half-extents (hx, hy) and radius r.
    let sd_round_rect = |px: f32, py: f32, cx: f32, cy: f32, hx: f32, hy: f32, r: f32| -> f32 {
        let qx = (px - cx).abs() - (hx - r);
        let qy = (py - cy).abs() - (hy - r);
        let out_d = qx.max(0.0).hypot(qy.max(0.0)) - r;
        let in_d = qx.max(qy).min(0.0);
        out_d + in_d
    };

    // Exact signed distance to a 2D triangle (negative inside, positive outside).
    let sd_triangle =
        |px: f32, py: f32, p0: (f32, f32), p1: (f32, f32), p2: (f32, f32)| -> f32 {
            let e0 = (p1.0 - p0.0, p1.1 - p0.1);
            let e1 = (p2.0 - p1.0, p2.1 - p1.1);
            let e2 = (p0.0 - p2.0, p0.1 - p2.1);

            let v0 = (px - p0.0, py - p0.1);
            let v1 = (px - p1.0, py - p1.1);
            let v2 = (px - p2.0, py - p2.1);

            let dot = |a: (f32, f32), b: (f32, f32)| a.0 * b.0 + a.1 * b.1;
            let pq = |v: (f32, f32), e: (f32, f32)| {
                let t = (dot(v, e) / dot(e, e)).clamp(0.0, 1.0);
                (v.0 - e.0 * t, v.1 - e.1 * t)
            };
            let pq0 = pq(v0, e0);
            let pq1 = pq(v1, e1);
            let pq2 = pq(v2, e2);

            let s = (e0.0 * e2.1 - e0.1 * e2.0).signum();
            let d0 = (dot(pq0, pq0), s * (v0.0 * e0.1 - v0.1 * e0.0));
            let d1 = (dot(pq1, pq1), s * (v1.0 * e1.1 - v1.1 * e1.0));
            let d2 = (dot(pq2, pq2), s * (v2.0 * e2.1 - v2.1 * e2.0));

            let min_sq = d0.0.min(d1.0).min(d2.0);
            let min_side = d0.1.min(d1.1).min(d2.1);
            -min_sq.sqrt() * min_side.signum()
        };

    // Mini floating "Peek Card" geometry in 32x32 design coordinates
    let card_top = if playing { 7.5 } else { 9.2 };
    let card_h = 16.5;
    let card_bottom = card_top + card_h;
    let card_cy = (card_top + card_bottom) * 0.5;

    // Rounded Play triangle centered in the upper area of the mini card
    let tri_p0 = (13.8, card_top + 4.1);
    let tri_p1 = (20.1, card_top + 7.5);
    let tri_p2 = (13.8, card_top + 10.9);
    let tri_round = 0.85;

    // Mini progress bar near the bottom of the card
    let bar_cy = card_bottom - 2.6;
    let bar_left = 9.0;
    let bar_right = 23.0;
    let bar_fill_right = if playing { 18.2 } else { 13.6 };

    for y in 0..size {
        for x in 0..size {
            let px = (x as f32 + 0.5) / scale;
            let py = (y as f32 + 0.5) / scale;
            let mut col = 0u32;

            // 1. Outer rounded Fluent tile
            let d_bg = sd_round_rect(px, py, 16.0, 16.0, 14.0, 14.0, 7.0);
            let a_bg = (0.5 - d_bg * scale).clamp(0.0, 1.0);
            if a_bg > 0.0 {
                let t = ((py - 2.0) / 28.0).clamp(0.0, 1.0);
                let bg_r = (37.0 - t * 14.0) as u8;
                let bg_g = (41.0 - t * 16.0) as u8;
                let bg_b = (54.0 - t * 19.0) as u8;
                col = blend(col, bg_r, bg_g, bg_b, a_bg);

                // Crisp subtle border around the outer tile
                let border_a = (1.0 - ((d_bg + 0.65) * scale).abs()).clamp(0.0, 1.0) * 0.25;
                col = blend(col, 200, 225, 255, border_a);
            }

            // 2. Inner floating Peek Card
            let d_card = sd_round_rect(px, py, 16.0, card_cy, 10.0, card_h * 0.5, 4.0);
            let a_card = (0.5 - d_card * scale).clamp(0.0, 1.0);
            if a_card > 0.0 {
                col = blend(col, 255, 255, 255, a_card * 0.09);
                let card_border_a = (1.0 - ((d_card + 0.45) * scale).abs()).clamp(0.0, 1.0) * 0.30;
                col = blend(col, 160, 215, 255, card_border_a);
            }

            // 3. Rounded Play triangle
            let d_tri = sd_triangle(px, py, tri_p0, tri_p1, tri_p2) - tri_round;
            let a_tri = (0.5 - d_tri * scale).clamp(0.0, 1.0);
            if a_tri > 0.0 {
                if playing {
                    let g = (((px - 13.0) + (py - (card_top + 3.0))) / 15.0).clamp(0.0, 1.0);
                    let r = (124.0 - g * 68.0) as u8;
                    let gr = (224.0 - g * 56.0) as u8;
                    let b = (255.0 - g * 10.0) as u8;
                    col = blend(col, r, gr, b, a_tri);
                } else {
                    col = blend(col, 154, 166, 186, a_tri);
                }
            }

            // 4. Mini progress bar track & active fill
            let d_track = sd_round_rect(
                px,
                py,
                (bar_left + bar_right) * 0.5,
                bar_cy,
                (bar_right - bar_left) * 0.5,
                0.8,
                0.8,
            );
            let a_track = (0.5 - d_track * scale).clamp(0.0, 1.0);
            if a_track > 0.0 {
                col = blend(col, 255, 255, 255, a_track * 0.18);
            }

            let d_fill = sd_round_rect(
                px,
                py,
                (bar_left + bar_fill_right) * 0.5,
                bar_cy,
                (bar_fill_right - bar_left) * 0.5,
                0.8,
                0.8,
            );
            let a_fill = (0.5 - d_fill * scale).clamp(0.0, 1.0);
            if a_fill > 0.0 {
                if playing {
                    col = blend(col, 96, 205, 255, a_fill);
                } else {
                    col = blend(col, 133, 146, 166, a_fill);
                }
            }

            // 5. Active green indicator dot in top-right when playing (tray icon)
            if show_active_dot {
                let d_dot = (px - 25.0).hypot(py - 7.0) - 2.35;
                let a_ring = (0.8 - (d_dot - 0.9) * scale).clamp(0.0, 1.0);
                if a_ring > 0.0 {
                    col = blend(col, 24, 27, 36, a_ring);
                }
                let a_dot = (0.5 - d_dot * scale).clamp(0.0, 1.0);
                if a_dot > 0.0 {
                    col = blend(col, 76, 217, 138, a_dot);
                }
            }

            pixels[y * size + x] = col;
        }
    }

    pixels
}
