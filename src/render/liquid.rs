//! What makes the Liquid Glass theme: light on the rim of a piece of glass, a
//! soft glow inside it, and a sheen from above. All of it is the compositor's
//! own (shapes and gradients that follow the piece's clip as it springs): no
//! picture is drawn or kept, and while the piece stands still nothing is done.
//! With any other theme none of this exists.

use windows::Foundation::Numerics::Vector2;
use windows::Foundation::TimeSpan;
use windows::UI::Composition::{
    CompositionBrush, CompositionGeometry, CompositionLinearGradientBrush, CompositionRoundedRectangleGeometry, Compositor, ContainerVisual, ShapeVisual, SpriteVisual, Visual,
};
use windows::core::{HSTRING, Interface, Result};

use super::shoulder::Edge;
use crate::config::Rgba;

/// A stop of a gradient: where (0 to 1), and how strong (0 to 1).
type Stop = (f32, f32);

/// The line of light round the edge, from the corner it falls on (top left) to
/// the one it leaves by: bright, faint along the sides, bright again.
const EDGE: [Stop; 5] = [(0.0, 0.95), (0.2, 0.42), (0.5, 0.14), (0.8, 0.28), (1.0, 0.78)];
const EDGE_DIP: f32 = 1.2;
/// The glow inside it: lines of these widths over each other, so that it goes
/// soft towards the middle.
const GLOW: [Stop; 3] = [(0.0, 0.075), (0.5, 0.012), (1.0, 0.05)];
const GLOW_DIP: [f32; 5] = [2.2, 3.8, 5.6, 7.6, 10.0];
/// A piece that hangs from an edge of the screen has light on the other side
/// only: it fades towards where the piece comes from, past its shoulders.
const HUNG_EDGE: [Stop; 4] = [(0.0, 0.85), (0.3, 0.34), (0.62, 0.0), (1.0, 0.0)];
const HUNG_GLOW: [Stop; 3] = [(0.0, 0.07), (0.45, 0.0), (1.0, 0.0)];
/// Light from above, or from where a hanging piece ends.
const SHEEN: [Stop; 3] = [(0.0, 0.17), (0.42, 0.02), (1.0, 0.0)];
/// As the piece changes its shape the light runs along the edge, from this far
/// back (degrees), for this long.
const TURN_FROM: f32 = -80.0;
const TURN_MS: i64 = 620;

pub struct Rim {
    compositor: Compositor,
    lines: ShapeVisual,
    sheen: SpriteVisual,
    edge: CompositionLinearGradientBrush,
    glow: CompositionLinearGradientBrush,
    down: CompositionLinearGradientBrush,
    hung: Option<Edge>,
}

fn white(alpha: f32) -> windows::UI::Color {
    super::panes::color(Rgba(0xFF, 0xFF, 0xFF, (alpha.clamp(0.0, 1.0) * 255.0).round() as u8))
}

fn fill(c: &Compositor, brush: &CompositionLinearGradientBrush, stops: &[Stop]) -> Result<()> {
    let all = brush.ColorStops()?;
    all.Clear()?;
    for (at, alpha) in stops {
        all.Append(&c.CreateColorGradientStopWithOffsetAndColor(*at, white(*alpha))?)?;
    }
    Ok(())
}

/// From where to where the light goes across a piece (parts of its size).
pub fn light_from(hung: Option<Edge>) -> (Vector2, Vector2) {
    let v = |x, y| Vector2 { x, y };
    match hung {
        None => (v(0.0, 0.0), v(1.0, 1.0)),
        Some(Edge::Top) => (v(0.42, 1.0), v(0.58, 0.0)),
        Some(Edge::Bottom) => (v(0.42, 0.0), v(0.58, 1.0)),
        Some(Edge::Left) => (v(1.0, 0.42), v(0.0, 0.58)),
        Some(Edge::Right) => (v(0.0, 0.42), v(1.0, 0.58)),
    }
}

impl Rim {
    /// Light on the piece whose clip is `of`. It goes into `above`, over the
    /// piece's tint (`over`) and under what is drawn on it. `scale`: px per DIP.
    pub fn new(c: &Compositor, of: &CompositionRoundedRectangleGeometry, above: &ContainerVisual, over: &SpriteVisual, scale: f32) -> Result<Rim> {
        let follow = |what: &str| -> Result<_> {
            let e = c.CreateExpressionAnimationWithExpression(&HSTRING::from(what))?;
            e.SetReferenceParameter(&HSTRING::from("g"), of)?;
            Ok(e)
        };
        let full = Vector2 { x: 1.0, y: 1.0 };
        let lines = c.CreateShapeVisual()?;
        lines.SetRelativeSizeAdjustment(full)?;
        let line = |brush: &CompositionLinearGradientBrush, thick: f32| -> Result<()> {
            // Its middle is half its width inside the edge.
            let geo = c.CreateRoundedRectangleGeometry()?;
            let inset = thick / 2.0;
            geo.StartAnimation(&HSTRING::from("Offset"), &follow(&format!("g.Offset + Vector2({inset}, {inset})"))?)?;
            geo.StartAnimation(&HSTRING::from("Size"), &follow(&format!("Max(g.Size - Vector2({thick}, {thick}), Vector2(1, 1))"))?)?;
            geo.StartAnimation(&HSTRING::from("CornerRadius"), &follow(&format!("Max(g.CornerRadius - Vector2({inset}, {inset}), Vector2(0, 0))"))?)?;
            let shape = c.CreateSpriteShapeWithGeometry(&geo.cast::<CompositionGeometry>()?)?;
            shape.SetStrokeBrush(&brush.cast::<CompositionBrush>()?)?;
            shape.SetStrokeThickness(thick)?;
            lines.Shapes()?.Append(&shape)
        };
        let (edge, glow) = (c.CreateLinearGradientBrush()?, c.CreateLinearGradientBrush()?);
        for thick in GLOW_DIP {
            line(&glow, thick * scale)?;
        }
        line(&edge, (EDGE_DIP * scale).max(1.0))?;

        let sheen = c.CreateSpriteVisual()?;
        let down = c.CreateLinearGradientBrush()?;
        fill(c, &down, &SHEEN)?;
        sheen.SetBrush(&down)?;
        sheen.StartAnimation(&HSTRING::from("Offset"), &follow("Vector3(g.Offset.X, g.Offset.Y, 0)")?)?;
        sheen.StartAnimation(&HSTRING::from("Size"), &follow("g.Size")?)?;
        let kids = above.Children()?;
        kids.InsertAbove(&sheen, over)?;
        kids.InsertAbove(&lines, &sheen)?;
        let rim = Rim { compositor: c.clone(), lines, sheen, edge, glow, down, hung: None };
        rim.shine(None)?;
        Ok(rim)
    }

    fn shine(&self, hung: Option<Edge>) -> Result<()> {
        let (from, to) = light_from(hung);
        let (edge, glow): (&[Stop], &[Stop]) = if hung.is_some() { (&HUNG_EDGE, &HUNG_GLOW) } else { (&EDGE, &GLOW) };
        for (brush, stops) in [(&self.edge, edge), (&self.glow, glow)] {
            brush.SetStartPoint(from)?;
            brush.SetEndPoint(to)?;
            fill(&self.compositor, brush, stops)?;
        }
        // Straight down, or straight away from the edge's other side.
        let middle = |v: Vector2| Vector2 { x: if v.x == 0.0 || v.x == 1.0 { v.x } else { 0.5 }, y: if v.y == 0.0 || v.y == 1.0 { v.y } else { 0.5 } };
        let (from, to) = if hung.is_some() { (middle(from), middle(to)) } else { (Vector2 { x: 0.5, y: 0.0 }, Vector2 { x: 0.5, y: 1.0 }) };
        self.down.SetStartPoint(from)?;
        self.down.SetEndPoint(to)
    }

    /// The piece hangs from this edge of the screen now, or stands free.
    pub fn hang(&mut self, hung: Option<Edge>) -> Result<()> {
        if hung == self.hung {
            return Ok(());
        }
        self.hung = hung;
        self.shine(hung)
    }

    /// The light runs along the edge once, as the piece takes another shape. A
    /// hanging piece keeps its light where it is.
    pub fn turn(&self, pace: f32) -> Result<()> {
        if self.hung.is_some() {
            return Ok(());
        }
        let a = self.compositor.CreateScalarKeyFrameAnimation()?;
        a.InsertKeyFrame(0.0, TURN_FROM)?;
        a.InsertKeyFrame(1.0, 0.0)?;
        a.SetDuration(TimeSpan { duration: (TURN_MS as f32 * pace * 10_000.0) as i64 })?;
        self.edge.SetCenterPoint(Vector2 { x: 0.5, y: 0.5 })?;
        self.edge.StartAnimation(&HSTRING::from("RotationAngleInDegrees"), &a)
    }
}

impl Drop for Rim {
    fn drop(&mut self) {
        for v in [self.lines.cast::<Visual>(), self.sheen.cast()].into_iter().flatten() {
            let _ = v.Parent().and_then(|p| p.Children()).and_then(|k| k.Remove(&v));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn light_falls_on_the_side_away_from_the_screens_edge() {
        let y = |e| light_from(Some(e)).0.y;
        let x = |e| light_from(Some(e)).0.x;
        assert_eq!((y(Edge::Top), y(Edge::Bottom)), (1.0, 0.0));
        assert_eq!((x(Edge::Left), x(Edge::Right)), (1.0, 0.0));
        assert_eq!(light_from(None), (Vector2 { x: 0.0, y: 0.0 }, Vector2 { x: 1.0, y: 1.0 }));
    }

    #[test]
    fn every_gradient_goes_from_end_to_end_and_a_hanging_one_ends_dark() {
        for stops in [&EDGE[..], &GLOW, &HUNG_EDGE, &HUNG_GLOW, &SHEEN] {
            assert_eq!((stops[0].0, stops.last().unwrap().0), (0.0, 1.0));
            assert!(stops.windows(2).all(|w| w[0].0 < w[1].0) && stops.iter().all(|s| (0.0..=1.0).contains(&s.1)));
        }
        assert_eq!((HUNG_EDGE[3].1, HUNG_GLOW[2].1), (0.0, 0.0), "no line across the shoulders");
    }

    /// What it looks like, over a colourful window of its own (nothing else is
    /// in the picture): `cargo test live_liquid_glass -- --ignored`, with
    /// NP_SHOTS set.
    #[test]
    #[ignore = "shows windows"]
    fn live_liquid_glass() {
        use crate::config::{Backdrop, Theme};
        use crate::render::{device::RenderDevice, island::IslandVisual};
        use windows::Win32::Foundation::{COLORREF, RECT};
        use windows::Win32::Graphics::Dwm::{DWMWA_USE_HOSTBACKDROPBRUSH, DwmSetWindowAttribute};
        use windows::Win32::Graphics::Gdi::{BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BitBlt, CreateCompatibleBitmap, CreateCompatibleDC, CreateSolidBrush, DIB_RGB_COLORS, DeleteDC, DeleteObject, FillRect, GetDC, GetDIBits, ReleaseDC, SRCCOPY, SelectObject};
        use windows::Win32::UI::WindowsAndMessaging::{CreateWindowExW, DestroyWindow, DispatchMessageW, MSG, PM_REMOVE, PeekMessageW, WS_EX_NOACTIVATE, WS_EX_NOREDIRECTIONBITMAP, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP, WS_VISIBLE};
        use windows::core::{BOOL, w};
        let Some(dir) = std::env::var_os("NP_SHOTS") else { return };
        let _queue = crate::ui_thread().unwrap();
        let dev = RenderDevice::new().unwrap();
        let (x, y, w, h) = (160, 120, 1100, 620);
        let pump = |ms: u64| {
            let end = std::time::Instant::now() + std::time::Duration::from_millis(ms);
            while std::time::Instant::now() < end {
                let mut m = MSG::default();
                while unsafe { PeekMessageW(&mut m, None, 0, 0, PM_REMOVE) }.as_bool() {
                    unsafe { DispatchMessageW(&m) };
                }
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
        };
        let look = || unsafe {
            let (screen, memory) = (GetDC(None), CreateCompatibleDC(None));
            let picture = CreateCompatibleBitmap(screen, w, h);
            let old = SelectObject(memory, picture.into());
            BitBlt(memory, 0, 0, w, h, Some(screen), x, y, SRCCOPY).unwrap();
            SelectObject(memory, old);
            let mut info = BITMAPINFO { bmiHeader: BITMAPINFOHEADER { biSize: size_of::<BITMAPINFOHEADER>() as u32, biWidth: w, biHeight: -h, biPlanes: 1, biBitCount: 32, biCompression: BI_RGB.0, ..Default::default() }, ..Default::default() };
            let mut px = vec![0u8; (w * h * 4) as usize];
            GetDIBits(screen, picture, 0, h as u32, Some(px.as_mut_ptr().cast()), &mut info, DIB_RGB_COLORS);
            let _ = (DeleteObject(picture.into()), DeleteDC(memory), ReleaseDC(None, screen));
            px
        };
        unsafe {
            let make = |ex| CreateWindowExW(ex | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TOPMOST, w!("Static"), w!(""), WS_POPUP | WS_VISIBLE, x, y, w, h, None, None, None, None).unwrap();
            let behind = make(Default::default());
            pump(200);
            let dc = GetDC(Some(behind));
            let colours = [0x00E0A030, 0x003060E0, 0x0050C060, 0x00F0F0F0, 0x00301810, 0x00C050C0, 0x0020C8F0, 0x00807060];
            for (i, c) in colours.into_iter().cycle().take(40).enumerate() {
                let (cx, cy) = (i as i32 % 8 * 138, i as i32 / 8 * 124);
                let b = CreateSolidBrush(COLORREF(c));
                FillRect(dc, &RECT { left: cx, top: cy, right: cx + 138, bottom: cy + 124 }, b);
                let _ = DeleteObject(b.into());
            }
            ReleaseDC(Some(behind), dc);
            for (name, theme) in [
                ("liquid", crate::config::Config::default().themes["liquid"].clone()),
                ("glass", Theme::default()),
                ("liquid-light", Theme { backdrop: Backdrop::Liquid, tint: Rgba(0xF2, 0xF2, 0xF7, 0x70), ..Theme::default() }),
            ] {
                let mut all = Vec::new();
                for (size, at, radius, hang, shoulder) in [((560.0, 240.0), (60.0, 250.0), 30.0, None, 0.0), ((526.0, 54.0), (290.0, 540.0), 27.0, None, 0.0), ((420.0, 190.0), (340.0, 0.0), 26.0, Some(Edge::Top), 16.0), ((190.0, 34.0), (70.0, 180.0), 17.0, None, 0.0), ((330.0, 250.0), (700.0, 240.0), 22.0, None, 0.0)] {
                    let hwnd = make(WS_EX_NOREDIRECTIONBITMAP);
                    let on = BOOL(1);
                    DwmSetWindowAttribute(hwnd, DWMWA_USE_HOSTBACKDROPBRUSH, (&raw const on).cast(), 4).unwrap();
                    let mut v = IslandVisual::new(&dev, hwnd).unwrap();
                    v.set_theme(&theme).unwrap();
                    v.set_shape(Vector2 { x: size.0, y: size.1 }, Vector2 { x: at.0, y: at.1 }, radius, hang, shoulder, false).unwrap();
                    all.push((hwnd, v));
                }
                pump(900);
                std::fs::write(std::path::Path::new(&dir).join(format!("glass-{name}-{w}x{h}.raw")), look()).unwrap();
                for (hwnd, v) in all {
                    drop(v);
                    DestroyWindow(hwnd).unwrap();
                }
            }
            // The same on the pieces of Start.
            let hwnd = make(WS_EX_NOREDIRECTIONBITMAP);
            let on = BOOL(1);
            DwmSetWindowAttribute(hwnd, DWMWA_USE_HOSTBACKDROPBRUSH, (&raw const on).cast(), 4).unwrap();
            let liquid = crate::config::Config::default().themes["liquid"].clone();
            let mut panes = super::super::panes::Panes::new(&dev, hwnd, 4, &liquid, 1.0, false).unwrap();
            for (i, (px, py, pw, ph, r)) in [(40.0, 40.0, 620.0, 180.0, 26.0), (40.0, 236.0, 620.0, 300.0, 26.0), (680.0, 40.0, 360.0, 496.0, 26.0), (40.0, 552.0, 1000.0, 48.0, 24.0)].into_iter().enumerate() {
                panes.place(i, &dev, crate::layout::RectF { x: px, y: py, w: pw, h: ph }, r).unwrap();
                panes.come(i, (0.0, 30.0), 0.0).unwrap();
            }
            pump(1100);
            std::fs::write(std::path::Path::new(&dir).join(format!("glass-start-{w}x{h}.raw")), look()).unwrap();
            drop(panes);
            DestroyWindow(hwnd).unwrap();
            DestroyWindow(behind).unwrap();
        }
    }
}
