//! The Aladdin (genie) window effect: pure geometry and pixels.
//!
//! A window going away is drawn as a sheet pouring into its app's button.
//! Two cubic curves run from the window's far edge to the button's near
//! one: the sheet's sides follow the inside of those curves, its leading
//! edge slides along them first and its trailing edge follows, and the
//! rows stretch in between, so the window folds into the icon like cloth
//! into a bottle. Played backwards the same warp pours the window back out.
//!
//! The shape is a mesh fold (rows land on top of each other on the way in),
//! so it is drawn line by line from the window into the frame: each row for
//! a dock above or below, each column for one to the side. The geometry
//! follows GenieWarpMesh by usagimaru.

use crate::layout::RectI;

/// The longest an animation may run, whatever the spring does.
pub const MAX_MS: u64 = 700;
/// The sides have finished folding in by this share of the animation.
const WIDTH_END: f32 = 0.4;
/// The leading edge starts sliding this late, and is there at the end.
const SLIDE_START: f32 = 0.15;
const SLIDE_END: f32 = 1.0;
/// How much more the trailing rows lag behind the leading one.
const STRETCH_POWER: f32 = 2.0;
/// The curve's control points, as shares of the way from the window's edge
/// to the button's.
const CURVE_P1: f32 = 0.45;
const CURVE_P2: f32 = 0.65;

fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

fn smoothstep(edge0: f32, edge1: f32, x: f32) -> f32 {
    let t = ((x - edge0) / (edge1 - edge0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// How far the sides have folded in (0→1), done early.
fn width_progress(p: f32) -> f32 {
    smoothstep(0.0, WIDTH_END, p)
}

/// How far the leading edge has slid (0→1): a soft start, then straight.
fn slide_progress(p: f32) -> f32 {
    let t = ((p - SLIDE_START) / (SLIDE_END - SLIDE_START)).clamp(0.0, 1.0);
    let b = 0.3;
    let scale = 1.0 / (1.0 - b / 2.0);
    if t < b {
        (t * t) / (2.0 * b) * scale
    } else {
        (t - b / 2.0) * scale
    }
}

#[derive(Clone, Copy, Debug)]
struct Pt {
    x: f32,
    y: f32,
}

/// A point of a cubic curve at `t`.
fn bezier(p: [Pt; 4], t: f32) -> Pt {
    let u = 1.0 - t;
    let (uu, uuu) = (u * u, u * u * u);
    let (tt, ttt) = (t * t, t * t * t);
    Pt {
        x: uuu * p[0].x + 3.0 * uu * t * p[1].x + 3.0 * u * tt * p[2].x + ttt * p[3].x,
        y: uuu * p[0].y + 3.0 * uu * t * p[1].y + 3.0 * u * tt * p[2].y + ttt * p[3].y,
    }
}

/// The curve, and past `t = 1` a straight line on to `far` at `t_max`.
fn extended(p: [Pt; 4], far: Pt, t: f32, t_max: f32) -> Pt {
    if t <= 1.0 {
        return bezier(p, t.max(0.0));
    }
    let len = t_max - 1.0;
    let s = if len > 0.0 { ((t - 1.0) / len).min(1.0) } else { 1.0 };
    Pt { x: p[3].x + (far.x - p[3].x) * s, y: p[3].y + (far.y - p[3].y) * s }
}

/// The two curves the sheet's sides follow, and where the window's shape
/// fits into the button.
struct Curves {
    left: [Pt; 4],
    right: [Pt; 4],
    /// The window's aspect fitted into the button: left, top, right, bottom.
    fit: (f32, f32, f32, f32),
}

/// Which way the window is being poured: along y (a dock above or below) or
/// x, and towards the + side of that axis or the - one.
#[derive(Clone, Copy)]
struct Dir {
    vertical: bool,
    forward: bool,
}

impl Dir {
    fn of(src: RectI, target: RectI) -> Dir {
        let dx = ((target.left + target.right) - (src.left + src.right)) as f32 / 2.0;
        let dy = ((target.top + target.bottom) - (src.top + src.bottom)) as f32 / 2.0;
        let vertical = dy.abs() >= dx.abs();
        Dir { vertical, forward: if vertical { dy >= 0.0 } else { dx >= 0.0 } }
    }
}

fn curves(src: RectI, target: RectI, dir: Dir) -> Curves {
    let (win_left, win_right) = (src.left as f32, src.right as f32);
    let (win_top, win_bottom) = (src.top as f32, src.bottom as f32);
    let (t_left, t_top) = (target.left as f32, target.top as f32);
    let (t_right, t_bottom) = (target.right as f32, target.bottom as f32);
    let (t_w, t_h) = ((t_right - t_left).max(1.0), (t_bottom - t_top).max(1.0));
    // The window keeps its shape inside the button.
    let win_aspect = (win_right - win_left) / (win_bottom - win_top).max(1.0);
    let t_aspect = t_w / t_h;
    let (fit_w, fit_h) = if win_aspect > t_aspect { (t_w, t_w / win_aspect) } else { (t_h * win_aspect, t_h) };
    let (t_cx, t_cy) = ((t_left + t_right) / 2.0, (t_top + t_bottom) / 2.0);
    let (fit_left, fit_right) = (t_cx - fit_w / 2.0, t_cx + fit_w / 2.0);
    let (fit_top, fit_bottom) = (t_cy - fit_h / 2.0, t_cy + fit_h / 2.0);

    let (mut l0, mut l3, mut r0, mut r3);
    if dir.vertical {
        let (trailing, near) = if dir.forward { (win_top, t_top) } else { (win_bottom, t_bottom) };
        l0 = Pt { x: win_left, y: trailing };
        l3 = Pt { x: fit_left, y: near };
        r0 = Pt { x: win_right, y: trailing };
        r3 = Pt { x: fit_right, y: near };
    } else {
        let (trailing, near) = if dir.forward { (win_left, t_left) } else { (win_right, t_right) };
        l0 = Pt { x: trailing, y: win_top };
        l3 = Pt { x: near, y: fit_top };
        r0 = Pt { x: trailing, y: win_bottom };
        r3 = Pt { x: near, y: fit_bottom };
    }
    // The control points keep their side's across coordinate and move along.
    let (l1, l2, r1, r2);
    if dir.vertical {
        l1 = Pt { x: l0.x, y: lerp(l0.y, l3.y, CURVE_P1) };
        l2 = Pt { x: l3.x, y: lerp(l0.y, l3.y, CURVE_P2) };
        r1 = Pt { x: r0.x, y: lerp(r0.y, r3.y, CURVE_P1) };
        r2 = Pt { x: r3.x, y: lerp(r0.y, r3.y, CURVE_P2) };
    } else {
        l1 = Pt { x: lerp(l0.x, l3.x, CURVE_P1), y: l0.y };
        l2 = Pt { x: lerp(l0.x, l3.x, CURVE_P2), y: l3.y };
        r1 = Pt { x: lerp(r0.x, r3.x, CURVE_P1), y: r0.y };
        r2 = Pt { x: lerp(r0.x, r3.x, CURVE_P2), y: r3.y };
    }
    let _ = (&mut l0, &mut l3, &mut r0, &mut r3);
    Curves { left: [l0, l1, l2, l3], right: [r0, r1, r2, r3], fit: (fit_left, fit_top, fit_right, fit_bottom) }
}

/// Where a point of the window (`u`, `v` across and along it, 0..1) is at
/// progress `p`.
fn genie_point(src: RectI, target: RectI, dir: Dir, u: f32, v: f32, p: f32) -> Pt {
    let paths = curves(src, target, dir);
    let slide = slide_progress(p);
    let width = width_progress(p);
    let (win_left, win_right) = (src.left as f32, src.right as f32);
    let (win_top, win_bottom) = (src.top as f32, src.bottom as f32);
    let orig = Pt { x: lerp(win_left, win_right, u), y: lerp(win_top, win_bottom, v) };

    let (main_norm, cross_norm, left_far, right_far, main_dist, win_main);
    if dir.vertical {
        let far_y = if dir.forward { target.bottom as f32 } else { target.top as f32 };
        left_far = Pt { x: paths.left[3].x, y: far_y };
        right_far = Pt { x: paths.right[3].x, y: far_y };
        main_dist = (paths.left[3].y - paths.left[0].y).abs();
        win_main = win_bottom - win_top;
        main_norm = if dir.forward { v } else { 1.0 - v };
        cross_norm = u;
    } else {
        let sign = if dir.forward { 1.0 } else { -1.0 };
        left_far = Pt { x: paths.left[3].x + (paths.fit.2 - paths.fit.0) * sign, y: paths.left[3].y };
        right_far = Pt { x: paths.right[3].x + (paths.fit.2 - paths.fit.0) * sign, y: paths.right[3].y };
        main_dist = (paths.left[3].x - paths.left[0].x).abs();
        win_main = win_right - win_left;
        main_norm = if dir.forward { u } else { 1.0 - u };
        cross_norm = v;
    }
    let far_dist = if dir.vertical { (left_far.y - paths.left[3].y).abs() } else { (left_far.x - paths.left[3].x).abs() };
    let t_max = 1.0 + far_dist / main_dist.max(1.0);
    let win_t = (win_main / main_dist.max(1.0)).min(0.95);
    let stretch = STRETCH_POWER * width * (1.0 - main_norm);
    let row_slide = slide.powf(1.0 + stretch);
    let initial = main_norm * win_t;
    let end = lerp(1.0, t_max, main_norm);
    let t = lerp(initial, end, row_slide);
    let a = extended(paths.left, left_far, t, t_max);
    let b = extended(paths.right, right_far, t, t_max);
    let curve = Pt { x: lerp(a.x, b.x, cross_norm), y: lerp(a.y, b.y, cross_norm) };
    Pt { x: lerp(orig.x, curve.x, width), y: lerp(orig.y, curve.y, width) }
}

/// A warped frame: its screen rectangle and premultiplied BGRA pixels.
pub struct Frame {
    pub rect: RectI,
    pub px: Vec<u8>,
}

/// Warps the `w` x `h` snapshot from `src` into `target` at progress `q`
/// (0: the window as it is, 1: folded into the button).
pub fn warp(src: RectI, target: RectI, w: usize, h: usize, px: &[u8], q: f32) -> Frame {
    if w == 0 || h == 0 || px.len() < w * h * 4 {
        return Frame { rect: src, px: Vec::new() };
    }
    let p = q.clamp(0.0, 1.0);
    let dir = Dir::of(src, target);
    // One line per row (a dock above or below) or per column (beside).
    let lines = if dir.vertical { h } else { w };
    let mut ends = Vec::with_capacity(lines);
    let (mut lo, mut hi, mut top, mut bottom) = (f32::INFINITY, f32::NEG_INFINITY, f32::INFINITY, f32::NEG_INFINITY);
    for i in 0..lines {
        let n = i as f32 / (lines.max(2) - 1) as f32;
        let (a, b) = if dir.vertical {
            (genie_point(src, target, dir, 0.0, n, p), genie_point(src, target, dir, 1.0, n, p))
        } else {
            (genie_point(src, target, dir, n, 0.0, p), genie_point(src, target, dir, n, 1.0, p))
        };
        ends.push((a, b));
        lo = lo.min(a.x).min(b.x);
        hi = hi.max(a.x).max(b.x);
        top = top.min(a.y).min(b.y);
        bottom = bottom.max(a.y).max(b.y);
    }
    if lo >= hi || top >= bottom {
        return Frame { rect: src, px: Vec::new() };
    }
    let rect = RectI { left: lo.floor() as i32, top: top.floor() as i32, right: hi.ceil() as i32, bottom: bottom.ceil() as i32 };
    let (fw, fh) = (rect.width().max(0) as usize, rect.height().max(0) as usize);
    let mut out = vec![0u8; fw * fh * 4];
    // Lines paint in window order; where they pile up the nearer one wins.
    for (i, (a, b)) in ends.iter().enumerate() {
        if dir.vertical {
            let y = a.y.round() as i32 - rect.top;
            if y < 0 || y >= fh as i32 {
                continue;
            }
            paint(&mut out, fw, rect.left, y as usize, *a, *b, px, w, h, i, true);
        } else {
            let x = a.x.round() as i32 - rect.left;
            if x < 0 || x >= fw as i32 {
                continue;
            }
            paint(&mut out, fw, rect.top, x as usize, *a, *b, px, w, h, i, false);
        }
    }
    Frame { rect, px: out }
}

/// Draws source line `i` stretched between `a` and `b` (a row or a column).
#[allow(clippy::too_many_arguments)]
fn paint(
    out: &mut [u8],
    fw: usize,
    origin: i32,
    at: usize,
    a: Pt,
    b: Pt,
    px: &[u8],
    w: usize,
    h: usize,
    i: usize,
    vertical: bool,
) {
    let (start, end) = if vertical { (a.x, b.x) } else { (a.y, b.y) };
    let span = end - start;
    if span.abs() < 0.8 {
        return;
    }
    let (from, to) = if start <= end { (start, end) } else { (end, start) };
    let x0 = (from.floor() as i32 - origin).max(0) as usize;
    let x1 = ((to.ceil() as i32 - origin) as usize).min(if vertical { fw } else { out.len() / 4 / fw });
    for o in x0..x1 {
        let c = origin as f32 + o as f32 + 0.5;
        let t = ((c - start) / span).clamp(0.0, 1.0);
        let (sx, sy) = if vertical {
            (((t * w as f32) as usize).min(w - 1), i)
        } else {
            (i, ((t * h as f32) as usize).min(h - 1))
        };
        let s = (sy * w + sx) * 4;
        let (ox, oy) = if vertical { (o, at) } else { (at, o) };
        let d = (oy * fw + ox) * 4;
        out[d..d + 4].copy_from_slice(&px[s..s + 4]);
    }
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
        let lit: Vec<usize> = row.chunks_exact(4).enumerate().filter(|(_, p)| p[3] > 160).map(|(i, _)| i).collect();
        (lit.first().copied().unwrap_or(0), lit.last().copied().unwrap_or(0))
    }

    /// The rows of a frame with something in them.
    fn lit_rows(frame: &Frame) -> Vec<usize> {
        (0..frame.rect.height() as usize).filter(|&oy| row_span(frame, oy).1 > row_span(frame, oy).0).collect()
    }

    #[test]
    fn it_starts_as_the_window() {
        let src = RectI { left: 100, top: 50, right: 300, bottom: 250 };
        let target = RectI { left: 180, top: 1030, right: 228, bottom: 1040 };
        let frame = warp(src, target, 200, 200, &solid(200, 200, [20, 40, 200, 255]), 0.0);
        assert_eq!(frame.rect, src);
        // Every row of the window is there, edge to edge.
        let rows = lit_rows(&frame);
        assert!(rows.len() > 190, "{} rows", rows.len());
        let (a, b) = row_span(&frame, rows[0]);
        assert_eq!((a, b), (0, 199));
    }

    #[test]
    fn the_sheet_folds_towards_the_button() {
        let src = RectI { left: 0, top: 0, right: 200, bottom: 120 };
        let target = RectI { left: 260, top: 380, right: 300, bottom: 390 };
        let frame = warp(src, target, 200, 120, &solid(200, 120, [20, 40, 200, 255]), 0.6);
        assert!(frame.rect.width() > 0 && frame.rect.height() > 0);
        // It is on its way down to the button, the bottom rows well ahead.
        assert!(frame.rect.top > src.top);
        // Its lower rows are narrower and nearer the button than its upper ones.
        let rows = lit_rows(&frame);
        let (t0, t1) = row_span(&frame, rows[0]);
        let (b0, b1) = row_span(&frame, *rows.last().unwrap());
        assert!(b1 - b0 < t1 - t0, "bottom {} wide, top {}", b1 - b0, t1 - t0);
        let button_x = 280.0;
        let top_mid = (t0 + t1) as f32 / 2.0 + frame.rect.left as f32;
        let bottom_mid = (b0 + b1) as f32 / 2.0 + frame.rect.left as f32;
        assert!((bottom_mid - button_x).abs() < (top_mid - button_x).abs());
    }

    #[test]
    fn it_works_towards_a_dock_on_every_side() {
        let src = RectI { left: 400, top: 300, right: 800, bottom: 600 };
        let px = solid(400, 300, [30, 60, 90, 255]);
        for target in [
            RectI { left: 580, top: 690, right: 620, bottom: 710 },
            RectI { left: 580, top: 190, right: 620, bottom: 210 },
            RectI { left: 190, top: 430, right: 210, bottom: 470 },
            RectI { left: 990, top: 430, right: 1010, bottom: 470 },
        ] {
            let early = warp(src, target, 400, 300, &px, 0.3);
            let late = warp(src, target, 400, 300, &px, 0.8);
            assert!(early.px.iter().any(|b| *b > 0), "nothing drawn at 0.3 for {target:?}");
            // The sheet shrinks as it pours.
            assert!(late.rect.width() <= early.rect.width(), "{target:?} grew");
            assert!(late.rect.height() <= early.rect.height(), "{target:?} grew");
            // And it heads for the button.
            let to = ((target.left + target.right) as f32 / 2.0, (target.top + target.bottom) as f32 / 2.0);
            let near = |r: &RectI| ((r.left + r.right) as f32 / 2.0 - to.0).abs() + ((r.top + r.bottom) as f32 / 2.0 - to.1).abs();
            assert!(near(&late.rect) < near(&early.rect), "{target:?} went away from the button");
        }
    }

    #[test]
    fn the_progress_curves_start_and_end_where_they_should() {
        assert_eq!(width_progress(0.0), 0.0);
        assert_eq!(width_progress(1.0), 1.0);
        assert_eq!(width_progress(WIDTH_END), 1.0);
        assert_eq!(slide_progress(0.0), 0.0);
        assert!((slide_progress(1.0) - 1.0).abs() < 1e-5);
        assert!(slide_progress(0.5) > 0.25);
        // A soft start, then it moves faster.
        let soft = slide_progress(0.25) - slide_progress(0.15);
        let later = slide_progress(0.85) - slide_progress(0.75);
        assert!(soft < later, "soft {soft}, later {later}");
    }
}
