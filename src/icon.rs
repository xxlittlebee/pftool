// Shared pure-Rust icon renderer used by both build.rs (EXE icon resource)
// and the runtime window/taskbar icon (egui IconData).
// Design: blue rounded square + white folder + green circular migration badge
// with a bold white right-pointing arrow.

fn sd_rbox(px: f32, py: f32, cx: f32, cy: f32, hx: f32, hy: f32, r: f32) -> f32 {
    let qx = (px - cx).abs() - (hx - r);
    let qy = (py - cy).abs() - (hy - r);
    let ox = qx.max(0.0);
    let oy = qy.max(0.0);
    ox.hypot(oy) + qx.max(qy).min(0.0) - r
}

fn sd_segment(px: f32, py: f32, ax: f32, ay: f32, bx: f32, by: f32, r: f32) -> f32 {
    let (pax, pay) = (px - ax, py - ay);
    let (bax, bay) = (bx - ax, by - ay);
    let h = ((pax * bax + pay * bay) / (bax * bax + bay * bay)).clamp(0.0, 1.0);
    (pax - bax * h).hypot(pay - bay * h) - r
}

// Premultiplied "over" compositing of layer (color, coverage alpha) onto accumulator (pr, pg, pb, pa).
fn over(acc: &mut [f64; 4], color: [f64; 3], alpha: f64) {
    let a = alpha.clamp(0.0, 1.0);
    let inv = 1.0 - a;
    acc[0] = color[0] * a + acc[0] * inv;
    acc[1] = color[1] * a + acc[1] * inv;
    acc[2] = color[2] * a + acc[2] * inv;
    acc[3] = a + acc[3] * inv;
}

pub fn render_rgba(size: usize) -> Vec<u8> {
    let mut out = vec![0u8; size * size * 4];
    let scale = 64.0 / size as f32;
    for y in 0..size {
        for x in 0..size {
            let mut acc = [0.0f64; 4];
            // 4x4 sub-pixel supersampling: compose layers per sample, then average all 16 samples.
            for sy in 0..4 {
                for sx in 0..4 {
                    let mut sub = [0.0f64; 4];
                    let px = (x as f32 + (sx as f32 + 0.5) * 0.25) * scale;
                    let py = (y as f32 + (sy as f32 + 0.5) * 0.25) * scale;

                    // 1) Blue rounded-square background with subtle vertical gradient.
                    let d_bg = sd_rbox(px, py, 32.0, 32.0, 26.0, 26.0, 12.5);
                    let t = ((py - 6.0) / 52.0).clamp(0.0, 1.0) as f64;
                    let bg_col = [
                        59.0 + (37.0 - 59.0) * t,
                        130.0 + (99.0 - 130.0) * t,
                        246.0 + (235.0 - 246.0) * t,
                    ];
                    over(&mut sub, bg_col, (0.5 - d_bg).clamp(0.0, 1.0) as f64);

                    // 2) White folder (tab + body union), shifted slightly up-left.
                    let d_tab = sd_rbox(px, py, 20.5, 21.0, 8.0, 3.2, 1.6);
                    let d_body = sd_rbox(px, py, 28.5, 33.0, 17.0, 11.5, 3.2);
                    let a_folder = (0.5 - d_tab.min(d_body)).clamp(0.0, 1.0) as f64;
                    over(&mut sub, [255.0, 255.0, 255.0], a_folder);

                    // 3) White ring border around the bottom-right green badge (clean separation).
                    let dist_badge = (px - 42.5).hypot(py - 42.5);
                    let a_ring = (0.5 - (dist_badge - 14.2)).clamp(0.0, 1.0) as f64;
                    over(&mut sub, [255.0, 255.0, 255.0], a_ring);

                    // 4) Green circular badge.
                    let d_circle = dist_badge - 12.8;
                    let tg = ((py - 29.7) / 25.6).clamp(0.0, 1.0) as f64;
                    let green_col = [
                        34.0 + (22.0 - 34.0) * tg,
                        197.0 + (163.0 - 197.0) * tg,
                        94.0 + (74.0 - 94.0) * tg,
                    ];
                    over(&mut sub, green_col, (0.5 - d_circle).clamp(0.0, 1.0) as f64);

                    // 5) Bold white right arrow (shaft + chevron head as rounded capsules).
                    let d_shaft = sd_segment(px, py, 36.8, 42.5, 48.6, 42.5, 2.2);
                    let d_w1 = sd_segment(px, py, 42.2, 36.3, 48.6, 42.5, 2.2);
                    let d_w2 = sd_segment(px, py, 42.2, 48.7, 48.6, 42.5, 2.2);
                    let d_arrow = d_shaft.min(d_w1.min(d_w2));
                    over(&mut sub, [255.0, 255.0, 255.0], (0.5 - d_arrow).clamp(0.0, 1.0) as f64);
                    for k in 0..4 {
                        acc[k] += sub[k];
                    }
                }
            }

            let pa = (acc[3] / 16.0).clamp(0.0, 1.0);
            let idx = (y * size + x) * 4;
            if pa > 0.00001 {
                out[idx] = (acc[0] / 16.0 / pa).round().clamp(0.0, 255.0) as u8;
                out[idx + 1] = (acc[1] / 16.0 / pa).round().clamp(0.0, 255.0) as u8;
                out[idx + 2] = (acc[2] / 16.0 / pa).round().clamp(0.0, 255.0) as u8;
            }
            out[idx + 3] = (pa * 255.0).round() as u8;
        }
    }
    out
}

pub fn dib_bytes(size: usize, rgba: &[u8]) -> Vec<u8> {
    let mask_stride = ((size + 31) / 32) * 4;
    let img_size = size * size * 4;
    let mut v = Vec::with_capacity(40 + img_size + mask_stride * size);
    let push_u32 = |v: &mut Vec<u8>, x: u32| v.extend_from_slice(&x.to_le_bytes());
    push_u32(&mut v, 40);
    push_u32(&mut v, size as u32);
    push_u32(&mut v, (size * 2) as u32);
    v.extend_from_slice(&1u16.to_le_bytes());
    v.extend_from_slice(&32u16.to_le_bytes());
    push_u32(&mut v, 0);
    push_u32(&mut v, img_size as u32);
    push_u32(&mut v, 0);
    push_u32(&mut v, 0);
    push_u32(&mut v, 0);
    push_u32(&mut v, 0);
    for y in (0..size).rev() {
        for x in 0..size {
            let i = (y * size + x) * 4;
            v.push(rgba[i + 2]);
            v.push(rgba[i + 1]);
            v.push(rgba[i]);
            v.push(rgba[i + 3]);
        }
    }
    v.resize(40 + img_size + mask_stride * size, 0u8);
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn icon_interior_is_fully_opaque_and_corners_transparent() {
        let size = 64usize;
        let rgba = render_rgba(size);
        // Center of the blue square must be opaque (alpha = 255).
        let center_a = rgba[(32 * size + 32) * 4 + 3];
        // Also sample several points inside the blue square away from folder/badge.
        let left_bg_a = rgba[(40 * size + 8) * 4 + 3];
        assert_eq!(center_a, 255, "center alpha must be 255, got {center_a}");
        assert_eq!(left_bg_a, 255, "left background alpha must be 255, got {left_bg_a}");
        // Outer corner outside rounded square must be fully transparent.
        assert_eq!(rgba[3], 0);
    }
}
