//! The Aladdin (genie) window effect: pure geometry and pixels.
//!
//! A window being closed or minimized is drawn as a sheet sucked into the
//! dock, as in macOS's genie effect: its bottom rows reach the target first,
//! the sides curve inward like a funnel and the lower content stretches into
//! the tail, and at the end the top follows. The mapping is inverse (each
//! destination pixel finds its source pixel), so any snapshot can be warped
//! without meshes.

use crate::layout::RectI;

/// How long the animation runs.
pub const DURATION_MS: u64 = 440;
/// How strongly the sides curve in towards the bottom of the funnel.
const FUNNEL: f32 = 1.8;
/// From this progress on the top edge is pulled in too and rushes down.
const RUSH_FROM: f32 = 0.55;
/// How much the lower content stretches into the tail at full progress.
const STRETCH: f32 = 1.3;
/// The last part of the fall fades out into the dock.
const FADE_FROM: f32 = 0.86;

/// Smooth start and end for a linear progress 0..=1.
pub fn ease(q: f32) -> f32 {
    let q = q.clamp(0.0, 1.0);
    q * q * (3.0 - 2.0 * q)
}

/// How visible the sheet is at progress `q` (1 until it nears the dock).
pub fn opacity(q: f32) -> f32 {
    let q = q.clamp(0.0, 1.0);
    if q <= FADE_FROM {
        1.0
    } else {
        ((1.0 - q) / (1.0 - FADE_FROM)).clamp(0.0, 1.0)
    }
}

/// How far row `v` (0 top .. 1 bottom) has been sucked into the target at
/// progress `q`: 0 is untouched, 1 is on the target. The bottom rows get
/// there first; the taper climbs up the window like a growing funnel.
fn sucked(v: f32, q: f32) -> f32 {
    if q <= 0.0 {
        return 0.0;
    }
    if q >= 1.0 {
        return 1.0;
    }
    let v = v.clamp(0.0, 1.0);
    let reach = q.powf(0.8);
    let local = ((v - (1.0 - reach)) / reach).clamp(0.0, 1.0).powf(FUNNEL);
    let rush = ease((q - RUSH_FROM) / (1.0 - RUSH_FROM));
    local.max(rush)
}

/// The sheet's vertical span at progress `q`: the bottom reaches the target
/// quickly, while the top lags and then rushes down at the end.
fn span(src: RectI, target: RectI, q: f32) -> (f32, f32) {
    let q = q.clamp(0.0, 1.0);
    let top = src.top as f32 + (target.top - src.top) as f32 * q.powi(3);
    let travel = 1.0 - (1.0 - q).powf(4.0);
    let bottom = src.bottom as f32 + (target.bottom - src.bottom) as f32 * travel;
    (top, bottom.max(top + 0.25))
}

/// The vertical mapping's exponent: below 1 it stretches the lower rows of
/// the source into the tail while squeezing the top ones a little.
fn stretch(q: f32) -> f32 {
    1.0 / (1.0 + STRETCH * q.clamp(0.0, 1.0))
}

/// A row's left and right edges in screen space.
fn row(src: RectI, target: RectI, v: f32, q: f32) -> (f32, f32) {
    let e = sucked(v, q);
    let left = src.left as f32 + (target.left - src.left) as f32 * e;
    let right = src.right as f32 + (target.right - src.right) as f32 * e;
    (left, right)
}

/// Where the warped sheet is on screen at progress `q` (pixels).
pub fn bounds(src: RectI, target: RectI, q: f32) -> RectI {
    let q = q.clamp(0.0, 1.0);
    if q <= 0.0 {
        return src;
    }
    if q >= 1.0 {
        return target;
    }
    let (top, bottom) = span(src, target, q);
    let (mut left, mut right) = (f32::INFINITY, f32::NEG_INFINITY);
    for i in 0..=96 {
        let (l, r) = row(src, target, i as f32 / 96.0, q);
        left = left.min(l);
        right = right.max(r);
    }
    RectI {
        left: left.floor() as i32,
        top: top.floor() as i32,
        right: right.ceil() as i32,
        bottom: bottom.ceil() as i32,
    }
}

/// A warped frame: its screen rectangle and premultiplied BGRA pixels.
pub struct Frame {
    pub rect: RectI,
    pub px: Vec<u8>,
}

/// Warps the `w` x `h` snapshot (opaque BGRA) from `src` into `target` at
/// progress `q`. Pixels outside the sheet are transparent.
pub fn warp(src: RectI, target: RectI, w: usize, h: usize, px: &[u8], q: f32) -> Frame {
    let qc = q.clamp(0.0, 1.0);
    let rect = bounds(src, target, qc);
    let (fw, fh) = (rect.width().max(0) as usize, rect.height().max(0) as usize);
    let mut out = vec![0u8; fw * fh * 4];
    if fw == 0 || fh == 0 || w == 0 || h == 0 || px.len() < w * h * 4 {
        return Frame { rect, px: out };
    }
    let (top, bottom) = span(src, target, qc);
    let sheet_h = (bottom - top).max(0.0001);
    let inv = stretch(qc);
    let alpha = opacity(qc);
    let src_w = w as f32;
    let src_h = h as f32;
    for oy in 0..fh {
        let yc = (rect.top + oy as i32) as f32 + 0.5;
        let v = (yc - top) / sheet_h;
        if !(0.0..=1.0).contains(&v) {
            continue;
        }
        // Soft top and bottom edges.
        let cov_y = (yc - top + 0.5).min(bottom - yc + 0.5).clamp(0.0, 1.0);
        let (x0, x1) = row(src, target, v, qc);
        let rw = x1 - x0;
        if rw <= 0.0 {
            continue;
        }
        let sy = (v.powf(inv) * src_h).clamp(0.5, src_h - 0.5);
        let bx0 = ((x0 - rect.left as f32).floor() as i32 - 1).max(0) as usize;
        let bx1 = (((x1 - rect.left as f32).ceil() as i32) + 1).clamp(0, fw as i32) as usize;
        for ox in bx0..bx1 {
            let xc = (rect.left + ox as i32) as f32 + 0.5;
            // Soft curved sides.
            let cov_x = (xc - x0 + 0.5).min(x1 - xc + 0.5).clamp(0.0, 1.0);
            if cov_x <= 0.0 {
                continue;
            }
            let u = ((xc - x0) / rw).clamp(0.0, 1.0);
            let sx = (u * src_w).clamp(0.5, src_w - 0.5);
            let (b, g, r, a) = bilinear(px, w, h, sx - 0.5, sy - 0.5);
            let k = alpha * cov_x * cov_y * (a as f32 / 255.0);
            if k <= 0.0 {
                continue;
            }
            let o = (oy * fw + ox) * 4;
            out[o] = (b as f32 * k).round().clamp(0.0, 255.0) as u8;
            out[o + 1] = (g as f32 * k).round().clamp(0.0, 255.0) as u8;
            out[o + 2] = (r as f32 * k).round().clamp(0.0, 255.0) as u8;
            out[o + 3] = (a as f32 * k).round().clamp(0.0, 255.0) as u8;
        }
    }
    Frame { rect, px: out }
}

/// Bilinear sample at pixel-centre coordinates `x, y` (centres at i + 0.5),
/// premultiplied, transparent outside the picture.
fn bilinear(px: &[u8], w: usize, h: usize, x: f32, y: f32) -> (u8, u8, u8, u8) {
    let x0 = x.floor() as i32;
    let y0 = y.floor() as i32;
    let fx = x - x0 as f32;
    let fy = y - y0 as f32;
    let sample = |ix: i32, iy: i32| -> (f32, f32, f32, f32) {
        if ix < 0 || iy < 0 || ix >= w as i32 || iy >= h as i32 {
            return (0.0, 0.0, 0.0, 0.0);
        }
        let o = (iy as usize * w + ix as usize) * 4;
        let a = px[o + 3] as f32 / 255.0;
        (px[o] as f32 * a, px[o + 1] as f32 * a, px[o + 2] as f32 * a, px[o + 3] as f32)
    };
    let mix = |a: (f32, f32, f32, f32), b: (f32, f32, f32, f32), t: f32| {
        (a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t, a.2 + (b.2 - a.2) * t, a.3 + (b.3 - a.3) * t)
    };
    let top = mix(sample(x0, y0), sample(x0 + 1, y0), fx);
    let bottom = mix(sample(x0, y0 + 1), sample(x0 + 1, y0 + 1), fx);
    let p = mix(top, bottom, fy);
    (
        p.0.round().clamp(0.0, 255.0) as u8,
        p.1.round().clamp(0.0, 255.0) as u8,
        p.2.round().clamp(0.0, 255.0) as u8,
        p.3.round().clamp(0.0, 255.0) as u8,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn solid(w: usize, h: usize, bgra: [u8; 4]) -> Vec<u8> {
        let mut v = Vec::with_capacity(w * h * 4);
        for _ in 0..w * h {
            v.extend_from_slice(&bgra);
        }
        v
    }

    /// The first and last solid pixel of row `oy`, in frame pixels.
    fn row_span(frame: &Frame, oy: usize) -> (usize, usize) {
        let w = frame.rect.width() as usize;
        let row = &frame.px[oy * w * 4..(oy + 1) * w * 4];
        let lit: Vec<usize> = row.chunks_exact(4).enumerate().filter(|(_, p)| p[3] > 160).map(|(i, _)| i).collect();
        (lit.first().copied().unwrap_or(0), lit.last().copied().unwrap_or(0))
    }

    #[test]
    fn at_rest_the_frame_is_the_window_and_at_the_end_the_target() {
        let src = RectI { left: 100, top: 50, right: 300, bottom: 250 };
        let target = RectI { left: 180, top: 1030, right: 228, bottom: 1040 };
        assert_eq!(bounds(src, target, 0.0), src);
        assert_eq!(bounds(src, target, 1.0), target);
    }

    #[test]
    fn the_sides_curve_into_a_funnel_and_land_at_the_target() {
        let src = RectI { left: 0, top: 0, right: 200, bottom: 120 };
        let target = RectI { left: 260, top: 380, right: 300, bottom: 390 };
        let q = 0.55;
        let frame = warp(src, target, 200, 120, &solid(200, 120, [20, 40, 200, 255]), q);
        let fh = frame.rect.height() as usize;
        assert!(fh > 0 && frame.rect.width() > 0);
        let (t0, t1) = row_span(&frame, 1);
        let (b0, b1) = row_span(&frame, fh - 2);
        // The bottom is narrower than the top: curved sides, not a plain slide.
        assert!(b1 - b0 < t1 - t0, "bottom {} wide, top {} wide", b1 - b0, t1 - t0);
        // The sides are curved, not straight: the middle is wider than a line
        // between the top and bottom edges would be.
        let (m0, m1) = row_span(&frame, fh / 2);
        let straight = ((t1 - t0) + (b1 - b0)) as f32 / 2.0;
        assert!((m1 - m0) as f32 > straight * 1.05, "middle {} wide, straight {}", m1 - m0, straight);
        // The bottom has moved further towards the target's centre.
        let target_x = 280.0;
        let top_mid = (t0 + t1) as f32 / 2.0 + frame.rect.left as f32;
        let bottom_mid = (b0 + b1) as f32 / 2.0 + frame.rect.left as f32;
        assert!((bottom_mid - target_x).abs() < (top_mid - target_x).abs());
        // The bounding box is wider than the funnel at the bottom: its
        // lower-left corner is transparent, not part of the sheet.
        let fw = frame.rect.width() as usize;
        assert_eq!(frame.px[(fh - 1) * fw * 4 + 3], 0);
        // The colour survives the warp (inside the curved sheet).
        let mid_oy = fh / 2;
        let ox = (m0 + m1) / 2;
        let mid = &frame.px[(mid_oy * frame.rect.width() as usize + ox) * 4..][..4];
        assert_eq!((mid[0], mid[1], mid[2]), (20, 40, 200));
    }

    #[test]
    fn the_lower_content_stretches_into_the_tail() {
        let src = RectI { left: 0, top: 0, right: 100, bottom: 100 };
        let target = RectI { left: 40, top: 300, right: 60, bottom: 310 };
        // Top half red, bottom half blue (BGRA).
        let mut px = solid(100, 100, [0, 0, 255, 255]);
        for row in 50..100 {
            for col in 0..100 {
                let o = (row * 100 + col) * 4;
                px[o..o + 4].copy_from_slice(&[255, 0, 0, 255]);
            }
        }
        let frame = warp(src, target, 100, 100, &px, 0.6);
        let w = frame.rect.width() as usize;
        let fh = frame.rect.height() as usize;
        let (mut red, mut blue) = (0, 0);
        for oy in 2..fh - 2 {
            let (a, b) = row_span(&frame, oy);
            let ox = (a + b) / 2;
            let p = &frame.px[(oy * w + ox) * 4..][..4];
            if p[2] > p[0] {
                red += 1;
            } else if p[0] > p[2] {
                blue += 1;
            }
        }
        assert!(red > 0 && blue > red, "red {red} rows, blue {blue} rows");
        // The bottom rows of the sheet are narrower than the top ones.
        let (t0, t1) = row_span(&frame, 2);
        let (b0, b1) = row_span(&frame, fh - 3);
        assert!(b1 - b0 < t1 - t0);
    }

    #[test]
    fn the_sheet_fades_only_at_the_very_end() {
        assert_eq!(opacity(0.0), 1.0);
        assert_eq!(opacity(0.5), 1.0);
        assert!(opacity(0.95) < 0.8);
        assert_eq!(opacity(1.0), 0.0);
        assert_eq!(ease(0.0), 0.0);
        assert_eq!(ease(1.0), 1.0);
    }

    #[test]
    fn the_top_edge_lags_then_follows() {
        let src = RectI { left: 100, top: 100, right: 300, bottom: 300 };
        let target = RectI { left: 180, top: 1030, right: 228, bottom: 1040 };
        // Early on the top hardly moves, while the bottom heads to the dock.
        let early = bounds(src, target, 0.25);
        assert!(early.top - src.top < 20, "top moved to {}", early.top);
        assert!(early.bottom > src.bottom + 60, "bottom only at {}", early.bottom);
        // At the end the top rushes the rest of the way.
        let late = bounds(src, target, 0.9);
        assert!(late.top as f32 > src.top as f32 + (target.top - src.top) as f32 * 0.6);
    }
}
