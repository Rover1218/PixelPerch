//! The Aladdin (genie) window effect: pure geometry and pixels.
//!
//! A window going away is drawn as a sheet pouring into its app's button:
//! every row of the window is squeezed towards the button's point and slides
//! towards it, the rows nearest the button first, so the sheet turns into a
//! funnel that folds into the icon, with a soft glow there at the end. The
//! same warp played backwards pours the window back out. Rows pile up on
//! their way in, so the fold is drawn line by line from the window.
//!
//! The shape follows the mac-genie effect of ui-layouts.

use crate::layout::RectI;

/// The longest an animation may run, whatever the spring does.
pub const MAX_MS: u64 = 700;
/// How late a line starts moving: the near lines go at once, the far ones
/// wait this share of the animation.
const DELAY_ACROSS: f32 = 0.65;
const DELAY_ALONG: f32 = 0.2;
/// A line narrower than this has folded into the button and is not drawn.
const THIN: f32 = 0.8;
/// The glow at the button: when it starts, its radius and strength.
const GLOW_FROM: f32 = 0.75;
const GLOW_RADIUS: f32 = 55.0;
const GLOW_ALPHA: f32 = 0.3;

/// Smooth start and end for a linear progress 0..=1.
pub fn ease_in_out(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    if t < 0.5 {
        4.0 * t * t * t
    } else {
        1.0 - (-2.0 * t + 2.0).powi(3) / 2.0
    }
}

/// Slow start, fast end.
pub fn ease_in(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    t * t
}

/// Fast start, slow end.
pub fn ease_out(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    1.0 - (1.0 - t) * (1.0 - t)
}

fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

/// A warped frame: its screen rectangle and premultiplied BGRA pixels.
pub struct Frame {
    pub rect: RectI,
    pub px: Vec<u8>,
}

/// One window line on its way to the button: how far across it spans, and
/// where along it has got.
struct Line {
    from: f32,
    to: f32,
    at: f32,
}

/// Where every line of the window is at progress `t` (0: the window, 1:
/// folded into the button's point).
fn lines(src: RectI, button: RectI, lines: usize, vertical: bool, t: f32) -> Vec<Line> {
    let (across0, across1, along0) = if vertical {
        (src.left as f32, src.right as f32, src.top as f32)
    } else {
        (src.top as f32, src.bottom as f32, src.left as f32)
    };
    let point = if vertical {
        (button.left + button.right) as f32 / 2.0
    } else {
        (button.top + button.bottom) as f32 / 2.0
    };
    let along_point = if vertical {
        (button.top + button.bottom) as f32 / 2.0
    } else {
        (button.left + button.right) as f32 / 2.0
    };
    (0..lines)
        .map(|i| {
            let r = i as f32 / lines.max(1) as f32;
            let start_across = (1.0 - r) * DELAY_ACROSS;
            let start_along = (1.0 - r) * DELAY_ALONG;
            let e_across = ease_in_out((t - start_across) / (1.0 - start_across));
            let e_along = ease_in((t - start_along) / (1.0 - start_along));
            Line {
                from: lerp(across0, point, e_across),
                to: lerp(across1, point, e_across),
                at: lerp(along0 + i as f32, along_point, e_along),
            }
        })
        .collect()
}

/// Warps the `w` x `h` snapshot from `src` into `target` at progress `q`
/// (0: the window as it is, 1: folded into the button), with the glow that
/// blooms on the button at the end.
pub fn warp(src: RectI, target: RectI, w: usize, h: usize, px: &[u8], q: f32) -> Frame {
    pour(src, target, w, h, px, q, true)
}

/// The same warp played out of the button (a window coming back): no glow,
/// which would flash on the button as it starts.
pub fn unfold(src: RectI, target: RectI, w: usize, h: usize, px: &[u8], q: f32) -> Frame {
    pour(src, target, w, h, px, q, false)
}

fn pour(src: RectI, target: RectI, w: usize, h: usize, px: &[u8], q: f32, with_glow: bool) -> Frame {
    if w == 0 || h == 0 || px.len() < w * h * 4 {
        return Frame { rect: src, px: Vec::new() };
    }
    let t = q.clamp(0.0, 1.0);
    let vertical = ((target.left + target.right) as f32 - (src.left + src.right) as f32).abs()
        <= ((target.top + target.bottom) as f32 - (src.top + src.bottom) as f32).abs();
    let count = if vertical { h } else { w };
    let sheet = lines(src, target, count, vertical, t);
    let glow = if with_glow { ease_out((t - GLOW_FROM) / (1.0 - GLOW_FROM)) * GLOW_ALPHA } else { 0.0 };
    let (gx, gy) = (
        (target.left + target.right) as f32 / 2.0,
        (target.top + target.bottom) as f32 / 2.0,
    );
    // What the lines and the glow cover.
    let (mut lo, mut hi, mut top, mut bottom) = (f32::INFINITY, f32::NEG_INFINITY, f32::INFINITY, f32::NEG_INFINITY);
    for line in &sheet {
        if line.to - line.from < THIN {
            continue;
        }
        if vertical {
            lo = lo.min(line.from);
            hi = hi.max(line.to);
            top = top.min(line.at);
            bottom = bottom.max(line.at + 1.0);
        } else {
            lo = lo.min(line.at);
            hi = hi.max(line.at + 1.0);
            top = top.min(line.from);
            bottom = bottom.max(line.to);
        }
    }
    if glow > 0.0 {
        lo = lo.min(gx - GLOW_RADIUS);
        hi = hi.max(gx + GLOW_RADIUS);
        top = top.min(gy - GLOW_RADIUS);
        bottom = bottom.max(gy + GLOW_RADIUS);
    }
    if lo >= hi || top >= bottom {
        return Frame { rect: src, px: Vec::new() };
    }
    let rect = RectI { left: lo.floor() as i32, top: top.floor() as i32, right: hi.ceil() as i32, bottom: bottom.ceil() as i32 };
    let (fw, fh) = (rect.width().max(0) as usize, rect.height().max(0) as usize);
    let mut out = vec![0u8; fw * fh * 4];
    // Lines paint in window order: where they pile up the nearer one wins,
    // and where they spread out each covers the way to the next one, so the
    // sheet never breaks into lines.
    let limit = if vertical { fh } else { fw };
    for (i, line) in sheet.iter().enumerate() {
        let span = line.to - line.from;
        if span < THIN {
            continue;
        }
        let next = sheet.get(i + 1).map_or(line.at + 1.0, |n| n.at);
        let (here, there) = (line.at.round() as i32, next.round() as i32);
        let (first, last) = (here.min(there), here.max(there));
        let origin = if vertical { rect.left } else { rect.top };
        let fixed_origin = if vertical { rect.top } else { rect.left };
        let x0 = (line.from.floor() as i32 - origin).max(0) as usize;
        let x1 = ((line.to.ceil() as i32 - origin) as usize).min(if vertical { fw } else { fh });
        for at in first..=last {
            let fixed = (at - fixed_origin) as usize;
            if fixed >= limit {
                break;
            }
            for o in x0..x1 {
                let c = origin as f32 + o as f32 + 0.5;
                let u = ((c - line.from) / span).clamp(0.0, 1.0);
                let j = ((u * if vertical { w } else { h } as f32) as usize).min(if vertical { w } else { h } - 1);
                let s = if vertical { (i * w + j) * 4 } else { (j * w + i) * 4 };
                let (ox, oy) = if vertical { (o, fixed) } else { (fixed, o) };
                let d = (oy * fw + ox) * 4;
                out[d..d + 4].copy_from_slice(&px[s..s + 4]);
            }
        }
    }
    if glow > 0.0 {
        // A soft white bloom at the button, over what landed there.
        for oy in 0..fh {
            for ox in 0..fw {
                let x = rect.left as f32 + ox as f32 + 0.5;
                let y = rect.top as f32 + oy as f32 + 0.5;
                let d = ((x - gx).powi(2) + (y - gy).powi(2)).sqrt();
                let a = glow * (1.0 - d / GLOW_RADIUS).clamp(0.0, 1.0);
                if a <= 0.0 {
                    continue;
                }
                let o = (oy * fw + ox) * 4;
                let white = (a * 255.0).round() as u8;
                for c in 0..3 {
                    out[o + c] = ((out[o + c] as f32 * (1.0 - a)) as u8).saturating_add(white);
                }
                out[o + 3] = out[o + 3].max(white);
            }
        }
    }
    Frame { rect, px: out }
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
        // It is on its way down to the button.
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
            let late = warp(src, target, 400, 300, &px, 0.7);
            assert!(early.px.iter().any(|b| *b > 0), "nothing drawn at 0.3 for {target:?}");
            // The sheet shrinks as it pours.
            let area = |r: &RectI| r.width().max(0) * r.height().max(0);
            assert!(area(&late.rect) < area(&early.rect), "{target:?} grew: {:?} then {:?}", early.rect, late.rect);
            // And it heads for the button.
            let to = ((target.left + target.right) as f32 / 2.0, (target.top + target.bottom) as f32 / 2.0);
            let near = |r: &RectI| ((r.left + r.right) as f32 / 2.0 - to.0).abs() + ((r.top + r.bottom) as f32 / 2.0 - to.1).abs();
            assert!(near(&late.rect) < near(&early.rect), "{target:?} went away from the button");
        }
    }

    #[test]
    fn it_folds_away_to_nothing() {
        let src = RectI { left: 100, top: 50, right: 300, bottom: 250 };
        let target = RectI { left: 180, top: 1030, right: 228, bottom: 1040 };
        let px = solid(200, 200, [20, 40, 200, 255]);
        // At the end only the glow is left, a bloom on the button.
        let gone = warp(src, target, 200, 200, &px, 1.0);
        assert!(gone.rect.width() <= 111 && gone.rect.height() <= 111, "{:?}", gone.rect);
        assert_eq!((gone.rect.left + gone.rect.right) / 2, 204);
        assert_eq!((gone.rect.top + gone.rect.bottom) / 2, 1035);
        // Coming back, it grows out of the button again.
        let early = warp(src, target, 200, 200, &px, 0.7);
        let late = warp(src, target, 200, 200, &px, 0.3);
        assert!(early.rect.height() < late.rect.height());
    }

    #[test]
    fn the_button_glows_as_the_last_of_it_lands() {
        let src = RectI { left: 300, top: 200, right: 1300, bottom: 900 };
        let target = RectI { left: 900, top: 1030, right: 926, bottom: 1056 };
        let frame = warp(src, target, 100, 70, &solid(100, 70, [20, 40, 200, 255]), 0.97);
        let w = frame.rect.width() as usize;
        let (ox, oy) = (913 - frame.rect.left, 1043 - frame.rect.top);
        assert!(ox >= 0 && oy >= 0 && (ox as usize) < w && (oy as usize) < frame.rect.height() as usize);
        let p = &frame.px[((oy as usize) * w + ox as usize) * 4..][..4];
        assert!(p[3] > 0, "nothing at the button");
    }

    #[test]
    fn the_curves_start_and_end_where_they_should() {
        assert_eq!(ease_in_out(0.0), 0.0);
        assert_eq!(ease_in_out(1.0), 1.0);
        assert_eq!(ease_in_out(0.5), 0.5);
        assert_eq!(ease_in(0.0), 0.0);
        assert_eq!(ease_in(1.0), 1.0);
        assert_eq!(ease_out(0.0), 0.0);
        assert_eq!(ease_out(1.0), 1.0);
        assert!(ease_in(0.25) < ease_out(0.25));
    }
}
