//! The Aladdin (genie) window effect: pure geometry and pixels.
//!
//! A window being closed or minimized is drawn as a sheet pouring into the
//! app's button, as in macOS's genie effect: the edge facing the button
//! reaches it first, the sides curve inward like a funnel, the content
//! stretches into the tail and the whole sheet follows it in. The mapping
//! is inverse (each destination pixel finds its source pixel), so any
//! snapshot can be warped without meshes. It pours along whichever screen
//! axis the button is furthest away on, so docks on every edge work.

use crate::layout::RectI;

/// The longest an animation may run, whatever the spring does.
pub const MAX_MS: u64 = 700;
/// How strongly the sides curve in towards the tail.
const FUNNEL: f32 = 2.0;
/// From this progress on the far edge is pulled in too and rushes along.
const RUSH_FROM: f32 = 0.55;
/// How much the content stretches into the tail at full progress.
const STRETCH: f32 = 1.4;
/// The last part of the fall fades out into the button.
const FADE_FROM: f32 = 0.8;
/// The tail's sway, as a share of the window's width, and its shape.
const WAVE_AMP: f32 = 0.05;
const WAVE_LEN: f32 = 5.0;
const WAVE_SPEED: f32 = 8.5;
/// How fast the far and the near edges travel: the near one darts ahead,
/// the far one lags and then rushes in.
const FAR_POW: f32 = 2.4;
const NEAR_POW: f32 = 3.5;

/// Smooth start and end for a linear progress 0..=1.
pub fn ease(q: f32) -> f32 {
    let q = q.clamp(0.0, 1.0);
    q * q * (3.0 - 2.0 * q)
}

/// How visible the sheet is at progress `q` (1 until it nears the button).
pub fn opacity(q: f32) -> f32 {
    let q = q.clamp(0.0, 1.0);
    if q <= FADE_FROM {
        1.0
    } else {
        ((1.0 - q) / (1.0 - FADE_FROM)).clamp(0.0, 1.0)
    }
}

/// How far row `v` (0 at the sheet's far edge, 1 at the button) has been
/// sucked in at progress `q`: 0 is untouched, 1 is on the target. The rows
/// facing the button get there first; the taper climbs up the window like a
/// growing funnel, and near the end the rest rushes after it.
fn sucked(v: f32, q: f32) -> f32 {
    if q <= 0.0 {
        return 0.0;
    }
    if q >= 1.0 {
        return 1.0;
    }
    let v = v.clamp(0.0, 1.0);
    let reach = q.powf(0.55);
    let local = ((v - (1.0 - reach)) / reach).clamp(0.0, 1.0).powf(FUNNEL);
    let rush = ease((q - RUSH_FROM) / (1.0 - RUSH_FROM));
    local.max(rush)
}

/// How the sheet lines up with its target: the warp runs along the axis
/// the target is furthest away on, pouring towards it.
#[derive(Clone, Copy)]
struct Axis {
    /// Along y (a dock above or below) rather than x.
    vertical: bool,
    /// The target is on the + side of the source (below or right).
    forward: bool,
    /// The source's and the target's spans along the axis and across it.
    src_a: (f32, f32),
    src_n: (f32, f32),
    tgt_a: (f32, f32),
    tgt_n: (f32, f32),
}

impl Axis {
    fn new(src: RectI, target: RectI) -> Axis {
        let (sx, sy) = ((src.left + src.right) as f32 / 2.0, (src.top + src.bottom) as f32 / 2.0);
        let (tx, ty) = ((target.left + target.right) as f32 / 2.0, (target.top + target.bottom) as f32 / 2.0);
        let vertical = (ty - sy).abs() >= (tx - sx).abs();
        let forward = if vertical { ty >= sy } else { tx >= sx };
        let (src_a, src_n, tgt_a, tgt_n) = if vertical {
            (
                (src.top as f32, src.bottom as f32),
                (src.left as f32, src.right as f32),
                (target.top as f32, target.bottom as f32),
                (target.left as f32, target.right as f32),
            )
        } else {
            (
                (src.left as f32, src.right as f32),
                (src.top as f32, src.bottom as f32),
                (target.left as f32, target.right as f32),
                (target.top as f32, target.bottom as f32),
            )
        };
        Axis { vertical, forward, src_a, src_n, tgt_a, tgt_n }
    }

    /// The source's far and near edges along the axis, then the target's.
    fn edges(&self) -> (f32, f32, f32, f32) {
        if self.forward {
            (self.src_a.0, self.src_a.1, self.tgt_a.0, self.tgt_a.1)
        } else {
            (self.src_a.1, self.src_a.0, self.tgt_a.1, self.tgt_a.0)
        }
    }

    /// The sheet's span along the axis at progress `q`: from its far edge to
    /// its near one (at the target). Along the screen's + direction the near
    /// edge may be the smaller coordinate (a target above or left).
    fn span(&self, q: f32) -> (f32, f32) {
        let (far, near, tfar, tnear) = self.edges();
        let q = q.clamp(0.0, 1.0);
        let from = far + (tfar - far) * q.powf(FAR_POW);
        let travel = 1.0 - (1.0 - q).powf(NEAR_POW);
        let to = near + (tnear - near) * travel;
        (from, to)
    }

    /// A row's start and end across the axis at `v` along the sheet.
    fn row(&self, v: f32, q: f32) -> (f32, f32) {
        let e = sucked(v, q);
        let n0 = self.src_n.0 + (self.tgt_n.0 - self.src_n.0) * e;
        let n1 = self.src_n.1 + (self.tgt_n.1 - self.src_n.1) * e;
        // The funnel sways and breathes a little as it pours, most in the
        // middle of its travel and none once it has landed.
        let env = 4.0 * e * (1.0 - e) * q;
        let phase = v * WAVE_LEN - q * WAVE_SPEED;
        let mid = 0.5 * (n0 + n1) + (self.src_n.1 - self.src_n.0) * WAVE_AMP * env * phase.sin();
        let half = 0.5 * (n1 - n0) * (1.0 + 0.06 * q * env * (phase * 0.8 + 0.7).cos());
        (mid - half, mid + half)
    }

    /// A point from its coordinates along and across the axis.
    fn point(&self, a: f32, n: f32) -> (f32, f32) {
        if self.vertical { (n, a) } else { (a, n) }
    }
}

/// The along-axis mapping's exponent: below 1 it stretches the source
/// rows facing the button into the tail while squeezing the far ones a little.
fn stretch(q: f32) -> f32 {
    1.0 / (1.0 + STRETCH * q.clamp(0.0, 1.0))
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
    let ax = Axis::new(src, target);
    let (from, to) = ax.span(q);
    let (mut lo, mut hi) = (f32::INFINITY, f32::NEG_INFINITY);
    for i in 0..=96 {
        let (a, b) = ax.row(i as f32 / 96.0, q);
        lo = lo.min(a);
        hi = hi.max(b);
    }
    let p0 = ax.point(from, lo);
    let p1 = ax.point(to, hi);
    RectI {
        left: p0.0.min(p1.0).floor() as i32,
        top: p0.1.min(p1.1).floor() as i32,
        right: p0.0.max(p1.0).ceil() as i32,
        bottom: p0.1.max(p1.1).ceil() as i32,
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
    let ax = Axis::new(src, target);
    let rect = bounds(src, target, qc);
    let (fw, fh) = (rect.width().max(0) as usize, rect.height().max(0) as usize);
    let mut out = vec![0u8; fw * fh * 4];
    if fw == 0 || fh == 0 || w == 0 || h == 0 || px.len() < w * h * 4 {
        return Frame { rect, px: out };
    }
    let (from, to) = ax.span(qc);
    if (to - from).abs() < 0.5 {
        return Frame { rect, px: out };
    }
    // Lines run along the axis, steps across it.
    let lines = if ax.vertical { fh } else { fw };
    let (sfar, snear, _, _) = ax.edges();
    let pour = Pour {
        ax,
        src,
        q: qc,
        from,
        to,
        inv: stretch(qc),
        alpha: opacity(qc),
        sfar,
        snear,
        px,
        w,
        h,
        fw,
        steps: if ax.vertical { fw } else { fh },
        along0: if ax.vertical { rect.top } else { rect.left } as f32,
        across0: if ax.vertical { rect.left } else { rect.top } as f32,
    };
    // Every core takes a band of rows: the sheet is widest where the warp
    // costs most, and a small one is not worth the threads.
    let bands = if ax.vertical && fw * fh > 120_000 { workers(lines) } else { 1 };
    if bands <= 1 {
        pour.band(&mut out, 0, lines);
    } else {
        let per = lines.div_ceil(bands);
        std::thread::scope(|scope| {
            for (i, part) in out.chunks_mut(per * fw * 4).enumerate() {
                let pour = &pour;
                let first = i * per;
                let count = part.len() / (fw * 4);
                scope.spawn(move || pour.band(part, first, count));
            }
        });
    }
    Frame { rect, px: out }
}

/// How many threads to pour with.
fn workers(lines: usize) -> usize {
    let cores = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(1);
    cores.clamp(1, 8).min(lines)
}

/// One frame's warp, ready to be poured in bands by several threads.
struct Pour<'a> {
    ax: Axis,
    src: RectI,
    q: f32,
    from: f32,
    to: f32,
    inv: f32,
    alpha: f32,
    sfar: f32,
    snear: f32,
    px: &'a [u8],
    w: usize,
    h: usize,
    fw: usize,
    steps: usize,
    along0: f32,
    across0: f32,
}

impl Pour<'_> {
    /// Pours lines `first .. first + count` into `out`: a band of rows when
    /// the warp runs vertically, the whole frame otherwise.
    fn band(&self, out: &mut [u8], first: usize, count: usize) {
        let (ax, q, fw) = (self.ax, self.q, self.fw);
        let sheet = self.to - self.from;
        let (lo, hi) = (self.from.min(self.to), self.from.max(self.to));
        for li in first..first + count {
            let a = self.along0 + li as f32 + 0.5;
            let v = (a - self.from) / sheet;
            if !(0.0..=1.0).contains(&v) {
                continue;
            }
            // Soft ends, along the sheet.
            let cov_a = (a - lo + 0.5).min(hi - a + 0.5).clamp(0.0, 1.0);
            let (n0, n1) = ax.row(v, q);
            if n1 <= n0 {
                continue;
            }
            let vs = v.powf(self.inv);
            let a_src = self.sfar + vs * (self.snear - self.sfar);
            let s0 = ((n0 - self.across0).floor() as i32 - 1).max(0) as usize;
            let s1 = (((n1 - self.across0).ceil() as i32) + 1).clamp(0, self.steps as i32) as usize;
            // Along the row the source point moves in a straight line, so it
            // is walked step by step instead of divided again for every
            // pixel.
            let step = (ax.src_n.1 - ax.src_n.0) / (n1 - n0);
            let mut n_src = ax.src_n.0 + ((self.across0 + s0 as f32 + 0.5) - n0) * step;
            let fixed = if ax.vertical { a_src - self.src.top as f32 } else { a_src - self.src.left as f32 };
            for st in s0..s1 {
                let c = self.across0 + st as f32 + 0.5;
                // Soft curved sides.
                let cov_c = (c - n0 + 0.5).min(n1 - c + 0.5).clamp(0.0, 1.0);
                let at = n_src.clamp(ax.src_n.0, ax.src_n.1);
                n_src += step;
                if cov_c <= 0.0 {
                    continue;
                }
                let (sx, sy) = if ax.vertical {
                    (at - self.src.left as f32, fixed)
                } else {
                    (fixed, at - self.src.top as f32)
                };
                let (b, g, r, al) = bilinear(self.px, self.w, self.h, sx - 0.5, sy - 0.5);
                let k = self.alpha * cov_a * cov_c;
                if k <= 0.0 {
                    continue;
                }
                let (ox, oy) = if ax.vertical { (st, li - first) } else { (li, st) };
                let o = (oy * fw + ox) * 4;
                out[o] = (b as f32 * k).round().clamp(0.0, 255.0) as u8;
                out[o + 1] = (g as f32 * k).round().clamp(0.0, 255.0) as u8;
                out[o + 2] = (r as f32 * k).round().clamp(0.0, 255.0) as u8;
                out[o + 3] = (al as f32 * k).round().clamp(0.0, 255.0) as u8;
            }
        }
    }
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

    /// The first and last solid pixel of column `ox`, in frame pixels.
    fn col_span(frame: &Frame, ox: usize) -> (usize, usize) {
        let w = frame.rect.width() as usize;
        let h = frame.rect.height() as usize;
        let lit: Vec<usize> = (0..h).filter(|&oy| frame.px[(oy * w + ox) * 4 + 3] > 160).collect();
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
        assert!((bottom_mid - target_x).abs() < (top_mid - target_x).abs(), "bottom {b0}..{b1} top {t0}..{t1} rect {:?}", frame.rect);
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
        assert!(opacity(0.95) < 0.5);
        assert_eq!(opacity(1.0), 0.0);
        assert_eq!(ease(0.0), 0.0);
        assert_eq!(ease(1.0), 1.0);
    }

    #[test]
    fn the_far_edge_lags_then_follows() {
        let src = RectI { left: 100, top: 100, right: 300, bottom: 300 };
        let target = RectI { left: 180, top: 1030, right: 228, bottom: 1040 };
        // Early on the far (top) edge hardly moves, while the near one heads
        // to the dock.
        let early = bounds(src, target, 0.25);
        assert!(early.top - src.top < 40, "top moved to {}", early.top);
        assert!(early.bottom > src.bottom + 60, "bottom only at {}", early.bottom);
        // At the end the far edge rushes the rest of the way.
        let late = bounds(src, target, 0.9);
        assert!(late.top as f32 > src.top as f32 + (target.top - src.top) as f32 * 0.6);
    }

    #[test]
    fn it_pours_towards_the_target_from_every_side() {
        let src = RectI { left: 400, top: 300, right: 800, bottom: 600 };
        let some = solid(400, 300, [30, 60, 90, 255]);
        let targets = [
            // Below, above, left and right.
            RectI { left: 580, top: 690, right: 620, bottom: 710 },
            RectI { left: 580, top: 190, right: 620, bottom: 210 },
            RectI { left: 190, top: 430, right: 210, bottom: 470 },
            RectI { left: 990, top: 430, right: 1010, bottom: 470 },
        ];
        for target in targets {
            let ax = Axis::new(src, target);
            let frame = warp(src, target, 400, 300, &some, 0.6);
            let (w, h) = (frame.rect.width() as usize, frame.rect.height() as usize);
            let lines = if ax.vertical { h } else { w };
            let span = |i: usize| if ax.vertical { row_span(&frame, i) } else { col_span(&frame, i) };
            let lit = |i: usize| {
                let (a, b) = span(i);
                b > a
            };
            let first = (0..lines).find(|&i| lit(i)).expect("a sheet");
            let last = (0..lines).rev().find(|&i| lit(i)).expect("a sheet");
            // The line nearest the target is the narrow end of the funnel.
            let (near, far) = if ax.forward { (last, first) } else { (first, last) };
            let (a0, a1) = span(near);
            let (b0, b1) = span(far);
            assert!(a1 - a0 < b1 - b0, "target {target:?}: near {} wide, far {}", a1 - a0, b1 - b0);
        }
    }
}
