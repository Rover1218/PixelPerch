//! The Aladdin (genie) window-close warp: pure geometry and pixels.
//!
//! A closing window is drawn as a sheet sucked into the taskbar: its bottom
//! rows narrow and line up with the target first, while the top rows lag
//! behind, so the sides curve like a funnel and the middle bends in an S.
//! The mapping is inverse (each destination pixel finds its source pixel),
//! so any snapshot can be warped without meshes.

use crate::layout::RectI;

/// How long the close animation runs.
pub const DURATION_MS: u64 = 420;
/// How much more the bottom rows collapse than the top ones.
const CURVE: f32 = 1.6;
/// The last part of the fall fades out into the dock.
const FADE_FROM: f32 = 0.82;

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

/// The sheet's vertical span and per-row scale/centre at progress `q`.
#[derive(Clone, Copy)]
struct Pose {
    top: f32,
    bottom: f32,
    src_cx: f32,
    tgt_cx: f32,
    src_w: f32,
    tgt_w: f32,
}

impl Pose {
    fn at(src: RectI, target: RectI, q: f32) -> Pose {
        let e = ease(q);
        let qb = e.powf(0.6);
        let qt = e.powf(1.5);
        let (sy0, sy1) = (src.top as f32, src.bottom as f32);
        let (ty0, ty1) = (target.top as f32, target.bottom as f32);
        let top = sy0 + (ty0 - sy0) * qt;
        let bottom = sy1 + (ty1 - sy1) * qb;
        let src_w = src.width().max(1) as f32;
        let tgt_w = target.width().max(1) as f32;
        Pose {
            top,
            bottom: bottom.max(top + 0.01),
            src_cx: (src.left + src.right) as f32 / 2.0,
            tgt_cx: (target.left + target.right) as f32 / 2.0,
            src_w,
            tgt_w: tgt_w.min(src_w),
        }
    }

    /// Row `v` (0 top .. 1 bottom): its horizontal scale and centre.
    fn row(&self, v: f32, q: f32) -> (f32, f32) {
        let q = q.clamp(0.0, 1.0);
        // Bottom rows collapse sooner; all reach the target at q = 1.
        let c = 1.0 - (1.0 - q).powf(1.0 + CURVE * v.clamp(0.0, 1.0));
        let cs = c * c * (3.0 - 2.0 * c);
        let scale = (1.0 + (self.tgt_w / self.src_w - 1.0) * cs).max(0.0001);
        let cx = self.src_cx + (self.tgt_cx - self.src_cx) * cs;
        (scale, cx)
    }
}

/// Where the warped sheet is on screen at progress `q` (pixels).
pub fn bounds(src: RectI, target: RectI, q: f32) -> RectI {
    let pose = Pose::at(src, target, q);
    let q = q.clamp(0.0, 1.0);
    let (mut left, mut right) = (f32::INFINITY, f32::NEG_INFINITY);
    for i in 0..=64 {
        let v = i as f32 / 64.0;
        let (scale, cx) = pose.row(v, q);
        let half = pose.src_w * scale / 2.0;
        left = left.min(cx - half);
        right = right.max(cx + half);
    }
    RectI {
        left: left.floor() as i32,
        top: pose.top.floor() as i32,
        right: right.ceil() as i32,
        bottom: pose.bottom.ceil() as i32,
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
    let rect = bounds(src, target, q);
    let (fw, fh) = (rect.width().max(0) as usize, rect.height().max(0) as usize);
    let mut out = vec![0u8; fw * fh * 4];
    if fw == 0 || fh == 0 || w == 0 || h == 0 || px.len() < w * h * 4 {
        return Frame { rect, px: out };
    }
    let pose = Pose::at(src, target, q);
    let qc = q.clamp(0.0, 1.0);
    let alpha = opacity(qc);
    let src_h = h as f32;
    let span = pose.bottom - pose.top;
    for oy in 0..fh {
        let yc = (rect.top + oy as i32) as f32 + 0.5;
        let v = (yc - pose.top) / span;
        if !(0.0..=1.0).contains(&v) {
            continue;
        }
        let (scale, cx) = pose.row(v, qc);
        let half = pose.src_w * scale / 2.0;
        let x0 = (cx - half).max(rect.left as f32);
        let x1 = (cx + half).min(rect.right as f32);
        let sy = v * src_h;
        if x1 <= x0 {
            continue;
        }
        let bx0 = (x0 - rect.left as f32).floor() as usize;
        let bx1 = ((x1 - rect.left as f32).ceil() as usize).min(fw);
        for ox in bx0..bx1 {
            let xc = (rect.left + ox as i32) as f32 + 0.5;
            let sx = pose.src_w / 2.0 + (xc - cx) / scale;
            if sx < 0.0 || sx > pose.src_w || sy < 0.0 || sy > src_h {
                continue;
            }
            let (b, g, r, a) = bilinear(px, w, h, sx - 0.5, sy - 0.5);
            if a == 0 {
                continue;
            }
            let o = (oy * fw + ox) * 4;
            let k = alpha;
            out[o] = (b as f32 * k).round() as u8;
            out[o + 1] = (g as f32 * k).round() as u8;
            out[o + 2] = (r as f32 * k).round() as u8;
            out[o + 3] = (a as f32 * k).round() as u8;
        }
    }
    Frame { rect, px: out }
}

/// Bilinear sample at edge coordinates `x, y` (pixel centres at i + 0.5),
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
    (p.0.round().clamp(0.0, 255.0) as u8, p.1.round().clamp(0.0, 255.0) as u8, p.2.round().clamp(0.0, 255.0) as u8, p.3.round().clamp(0.0, 255.0) as u8)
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

    fn row_span(frame: &Frame, oy: usize) -> (usize, usize) {
        let w = frame.rect.width() as usize;
        let row = &frame.px[oy * w * 4..(oy + 1) * w * 4];
        let lit: Vec<usize> = row.chunks_exact(4).enumerate().filter(|(_, p)| p[3] > 0).map(|(i, _)| i).collect();
        (lit.first().copied().unwrap_or(0), lit.last().copied().unwrap_or(0))
    }

    #[test]
    fn at_rest_the_frame_is_the_window_and_at_the_end_the_target() {
        let src = RectI { left: 100, top: 50, right: 300, bottom: 250 };
        let target = RectI { left: 180, top: 1030, right: 228, bottom: 1040 };
        let b0 = bounds(src, target, 0.0);
        assert_eq!(b0, src);
        let b1 = bounds(src, target, 1.0);
        assert_eq!(b1, target);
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
        // The bottom has moved further towards the target's centre.
        let target_x = 280.0;
        let top_mid = (t0 + t1) as f32 / 2.0 + frame.rect.left as f32;
        let bottom_mid = (b0 + b1) as f32 / 2.0 + frame.rect.left as f32;
        assert!((bottom_mid - target_x).abs() < (top_mid - target_x).abs());
        // The corners of the bounding box are transparent: a real warp.
        assert_eq!(frame.px[3], 0);
        // The colour survives the warp (inside the curved sheet).
        let mid_oy = fh / 2;
        let (m0, m1) = row_span(&frame, mid_oy);
        let ox = (m0 + m1) / 2;
        let mid = &frame.px[(mid_oy * frame.rect.width() as usize + ox) * 4..][..4];
        assert_eq!((mid[0], mid[1], mid[2]), (20, 40, 200));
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
}
