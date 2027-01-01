//! Several pieces of glass in one window, each a rounded shape with its own
//! drawing: the dock's Start is made of them. The compositor springs each
//! from place to place and size to size, so nothing is drawn meanwhile.
//!
//! ```text
//! root (ContainerVisual, window-sized)
//! └── a pane (ContainerVisual, window-sized: comes, goes and dims)
//!     └── glass (ContainerVisual, clipped to the pane's rounded rectangle)
//!         ├── backdrop (host-backdrop blur, or nothing)
//!         ├── tint
//!         ├── content (its D2D surface, where the pane is going)
//!         └── veil (black, while something else counts)
//! ```

use windows::Foundation::Numerics::{Vector2, Vector3};
use windows::Foundation::{IReference, TimeSpan};
use windows::UI::Composition::Desktop::DesktopWindowTarget;
use windows::UI::Composition::{
    AnimationDelayBehavior, CompositionBrush, CompositionDrawingSurface, CompositionRoundedRectangleGeometry, CompositionStretch, Compositor, ContainerVisual, ScalarKeyFrameAnimation, SpriteVisual,
    SpringVector2NaturalMotionAnimation, SpringVector3NaturalMotionAnimation,
};
use windows::Win32::Foundation::HWND;
use windows::Win32::System::WinRT::Composition::ICompositorDesktopInterop;
use windows::core::{HSTRING, Interface, Result};

use super::device::RenderDevice;
use super::liquid::Rim;
use crate::config::{Backdrop, Rgba, Theme};
use crate::layout::RectF;

/// How the shapes spring: a little past their end and back.
const SHAPE_DAMPING: f32 = 0.78;
const SHAPE_PERIOD_MS: f32 = 52.0;
/// How they come in: softer.
const COME_DAMPING: f32 = 0.7;
const COME_PERIOD_MS: f32 = 60.0;
const COME_SMALL: f32 = 0.9;
/// How much sooner everything is there over a game.
const CALM_PACE: f32 = 0.15;
const FADE_IN_MS: f32 = 170.0;
const FADE_OUT_MS: f32 = 110.0;
const CONTENT_MS: f32 = 190.0;
/// New content starts this faint.
const CONTENT_FROM: f32 = 0.25;
/// Without a blur behind it the glass is at least this solid: Start has a lot
/// to read, over whatever is on the screen.
const SOLID_ALPHA: u8 = 0xF4;
const TICKS_PER_MS: f32 = 10_000.0;

struct Pane {
    whole: ContainerVisual,
    glass: ContainerVisual,
    /// The light on its edge, with the Liquid Glass theme only.
    rim: Option<Rim>,
    geometry: CompositionRoundedRectangleGeometry,
    backdrop: SpriteVisual,
    tint: SpriteVisual,
    content: SpriteVisual,
    veil: SpriteVisual,
    surface: CompositionDrawingSurface,
    /// Where it is, or is going (px in the window), and how large its surface is.
    at: RectF,
    radius: f32,
    surface_size: (f32, f32),
    here: bool,
}

pub struct Panes {
    _target: DesktopWindowTarget,
    compositor: Compositor,
    hwnd: HWND,
    list: Vec<Pane>,
    pace: f32,
    /// Over a game (see `new`).
    calm: bool,
}

pub(super) fn span(ms: f32) -> TimeSpan {
    TimeSpan { duration: (ms.max(1.0) * TICKS_PER_MS) as i64 }
}

pub(super) fn color(c: Rgba) -> windows::UI::Color {
    windows::UI::Color { A: c.3, R: c.0, G: c.1, B: c.2 }
}

/// The glass's own colour under a theme, with or without a blur behind it.
fn glass(t: &Theme, blur: bool) -> Rgba {
    match t.backdrop {
        Backdrop::Solid => t.tint,
        _ if blur => t.tint,
        _ => Rgba(t.tint.0, t.tint.1, t.tint.2, t.tint.3.max(SOLID_ALPHA)),
    }
}

impl Panes {
    /// `n` panes, the last in front; none of them shows yet. `calm`: over a
    /// game, which needs the PC for itself. They are there at once then, and
    /// without a blur, which Windows would do again with each of its frames.
    pub fn new(dev: &RenderDevice, hwnd: HWND, n: usize, theme: &Theme, pace: f32, calm: bool) -> Result<Panes> {
        let c = dev.compositor.clone();
        let interop: ICompositorDesktopInterop = c.cast()?;
        let target = unsafe { interop.CreateDesktopWindowTarget(hwnd, true)? };
        let root = c.CreateContainerVisual()?;
        root.SetRelativeSizeAdjustment(Vector2 { x: 1.0, y: 1.0 })?;
        target.SetRoot(&root)?;
        let list = (0..n)
            .map(|_| {
                let p = Pane::new(&c, dev)?;
                root.Children()?.InsertAtTop(&p.whole)?;
                Ok(p)
            })
            .collect::<Result<Vec<_>>>()?;
        let mut panes = Panes { _target: target, compositor: c, hwnd, list, pace: if calm { pace * CALM_PACE } else { pace }, calm };
        panes.set_theme(theme)?;
        Ok(panes)
    }

    pub fn set_theme(&mut self, t: &Theme) -> Result<()> {
        let c = &self.compositor;
        let blur = t.backdrop.is_glass() && !self.calm && super::blur_behind();
        let back: Option<CompositionBrush> = if blur { Some(c.CreateHostBackdropBrush()?.cast()?) } else { None };
        let tint = c.CreateColorBrushWithColor(color(glass(t, blur)))?;
        let liquid = t.backdrop == Backdrop::Liquid && !self.calm;
        let scale = unsafe { windows::Win32::UI::HiDpi::GetDpiForWindow(self.hwnd) }.max(96) as f32 / 96.0;
        for p in &mut self.list {
            p.backdrop.SetBrush(back.as_ref())?;
            p.tint.SetBrush(&tint)?;
            p.rim = match p.rim.take() {
                _ if !liquid => None,
                Some(r) => Some(r),
                None => Some(Rim::new(c, &p.geometry, &p.glass, &p.tint, scale)?),
            };
        }
        Ok(())
    }

    /// Puts pane `i` at `at` (px), springing there from where it is when it
    /// already shows. Its surface is then of that size, and empty when that
    /// is new (true).
    pub fn place(&mut self, i: usize, dev: &RenderDevice, at: RectF, radius: f32) -> Result<bool> {
        let (c, pace) = (self.compositor.clone(), self.pace);
        let p = &mut self.list[i];
        // Asked for again with each frame: nothing to tell the compositor.
        if p.here && p.at == at && p.radius == radius {
            return Ok(false);
        }
        p.radius = radius;
        let grown = (at.w - p.surface_size.0).abs() > 0.5 || (at.h - p.surface_size.1).abs() > 0.5;
        if grown {
            p.set_surface(&c, dev, (at.w, at.h))?;
        }
        p.content.SetOffset(Vector3 { x: at.x, y: at.y, z: 0.0 })?;
        let (offset, size, r) = (Vector2 { x: at.x, y: at.y }, Vector2 { x: at.w, y: at.h }, Vector2 { x: radius, y: radius });
        let moved = p.at != at;
        p.at = at;
        // The spring takes over from the plain value.
        p.whole.SetCenterPoint(Vector3 { x: at.x + at.w / 2.0, y: at.y + at.h / 2.0, z: 0.0 })?;
        let shape = [("Offset", offset), ("Size", size), ("CornerRadius", r)];
        if !p.here {
            for (name, _) in shape {
                p.geometry.StopAnimation(&HSTRING::from(name))?;
            }
            p.geometry.SetOffset(offset)?;
            p.geometry.SetSize(size)?;
            p.geometry.SetCornerRadius(r)?;
        } else if moved {
            for (name, v) in shape {
                p.geometry.StartAnimation(&HSTRING::from(name), &spring2(&c, v, pace)?)?;
            }
        }
        if p.here && grown {
            // What was drawn for the old size is gone: the new comes in softly.
            p.content.StartAnimation(&HSTRING::from("Opacity"), &fade(&c, Some(CONTENT_FROM), 1.0, CONTENT_MS * pace, 0.0)?)?;
        }
        Ok(grown)
    }

    /// Pane `i` comes in from `by` px away, `wait` ms from now.
    pub fn come(&mut self, i: usize, by: (f32, f32), wait: f32) -> Result<()> {
        let (c, pace) = (&self.compositor, self.pace);
        let p = &mut self.list[i];
        p.here = true;
        p.whole.SetIsVisible(true)?;
        let from = Vector3 { x: by.0, y: by.1, z: 0.0 };
        let small = Vector3 { x: COME_SMALL, y: COME_SMALL, z: 1.0 };
        p.whole.StartAnimation(&HSTRING::from("Offset"), &spring3(c, Some(from), Vector3::default(), pace, wait * pace)?)?;
        p.whole.StartAnimation(&HSTRING::from("Scale"), &spring3(c, Some(small), Vector3 { x: 1.0, y: 1.0, z: 1.0 }, pace, wait * pace)?)?;
        p.whole.StartAnimation(&HSTRING::from("Opacity"), &fade(c, Some(0.0), 1.0, FADE_IN_MS * pace, wait * pace)?)
    }

    /// Pane `i` leaves towards `by`.
    pub fn go(&mut self, i: usize, by: (f32, f32), wait: f32) -> Result<()> {
        let (c, pace) = (&self.compositor, self.pace);
        let p = &mut self.list[i];
        if !p.here {
            return Ok(());
        }
        p.here = false;
        let to = Vector3 { x: by.0, y: by.1, z: 0.0 };
        let small = Vector3 { x: COME_SMALL, y: COME_SMALL, z: 1.0 };
        p.whole.StartAnimation(&HSTRING::from("Offset"), &spring3(c, None, to, pace, wait * pace)?)?;
        p.whole.StartAnimation(&HSTRING::from("Scale"), &spring3(c, None, small, pace, wait * pace)?)?;
        p.whole.StartAnimation(&HSTRING::from("Opacity"), &fade(c, None, 0.0, FADE_OUT_MS * pace, wait * pace)?)
    }

    /// Darkens pane `i` this much (0 to 1), while something else counts. It
    /// stays as solid as it was: what is behind would only distract.
    pub fn darken(&self, i: usize, to: f32) -> Result<()> {
        self.list[i].veil.StartAnimation(&HSTRING::from("Opacity"), &fade(&self.compositor, None, to, FADE_IN_MS * self.pace, 0.0)?)
    }

    /// All leave towards the point `to` (px in the window).
    pub fn leave(&mut self, to: (f32, f32)) {
        const PART: f32 = 0.16;
        for i in 0..self.list.len() {
            let at = self.list[i].at;
            let by = ((to.0 - at.x - at.w / 2.0) * PART, (to.1 - at.y - at.h / 2.0) * PART);
            if let Err(e) = self.go(i, by, 0.0) {
                crate::log::debug(&format!("glass leaving failed: {e}"));
            }
        }
    }

    pub fn is_here(&self, i: usize) -> bool {
        self.list[i].here
    }

    /// Its surface, and where its corner is in the window (px).
    pub fn surface(&self, i: usize) -> (&CompositionDrawingSurface, (f32, f32)) {
        let p = &self.list[i];
        (&p.surface, (p.at.x, p.at.y))
    }
}

impl Pane {
    fn new(c: &Compositor, dev: &RenderDevice) -> Result<Pane> {
        let full = Vector2 { x: 1.0, y: 1.0 };
        let whole = c.CreateContainerVisual()?;
        whole.SetRelativeSizeAdjustment(full)?;
        whole.SetIsVisible(false)?;
        let glass = c.CreateContainerVisual()?;
        glass.SetRelativeSizeAdjustment(full)?;
        let geometry = c.CreateRoundedRectangleGeometry()?;
        glass.SetClip(&c.CreateGeometricClipWithGeometry(&geometry)?)?;
        let sprite = || -> Result<SpriteVisual> {
            let s = c.CreateSpriteVisual()?;
            s.SetRelativeSizeAdjustment(full)?;
            Ok(s)
        };
        let (backdrop, tint) = (sprite()?, sprite()?);
        let content = c.CreateSpriteVisual()?;
        let veil = sprite()?;
        veil.SetBrush(&c.CreateColorBrushWithColor(color(Rgba(0, 0, 0, 0xFF)))?)?;
        veil.SetOpacity(0.0)?;
        for s in [&backdrop, &tint, &content, &veil] {
            glass.Children()?.InsertAtTop(s)?;
        }
        whole.Children()?.InsertAtTop(&glass)?;
        let surface = dev.create_surface(1.0, 1.0)?;
        Ok(Pane { whole, glass, rim: None, geometry, backdrop, tint, content, veil, surface, at: RectF { x: 0.0, y: 0.0, w: 0.0, h: 0.0 }, radius: 0.0, surface_size: (0.0, 0.0), here: false })
    }

    fn set_surface(&mut self, c: &Compositor, dev: &RenderDevice, size: (f32, f32)) -> Result<()> {
        self.surface = dev.create_surface(size.0, size.1)?;
        let brush = c.CreateSurfaceBrushWithSurface(&self.surface)?;
        brush.SetStretch(CompositionStretch::None)?;
        brush.SetHorizontalAlignmentRatio(0.0)?;
        brush.SetVerticalAlignmentRatio(0.0)?;
        self.content.SetBrush(&brush)?;
        self.content.SetSize(Vector2 { x: size.0, y: size.1 })?;
        self.surface_size = size;
        Ok(())
    }
}

fn spring2(c: &Compositor, to: Vector2, pace: f32) -> Result<SpringVector2NaturalMotionAnimation> {
    let a = c.CreateSpringVector2Animation()?;
    a.SetFinalValue(&IReference::from(to))?;
    a.SetDampingRatio(SHAPE_DAMPING)?;
    a.SetPeriod(span(SHAPE_PERIOD_MS * pace))?;
    Ok(a)
}

fn spring3(c: &Compositor, from: Option<Vector3>, to: Vector3, pace: f32, wait: f32) -> Result<SpringVector3NaturalMotionAnimation> {
    let a = c.CreateSpringVector3Animation()?;
    if let Some(f) = from {
        a.SetInitialValue(&IReference::from(f))?;
    }
    a.SetFinalValue(&IReference::from(to))?;
    a.SetDampingRatio(COME_DAMPING)?;
    a.SetPeriod(span(COME_PERIOD_MS * pace))?;
    if wait > 0.0 {
        // Until then it is where it starts from.
        a.SetDelayTime(span(wait))?;
        a.SetDelayBehavior(AnimationDelayBehavior::SetInitialValueBeforeDelay)?;
    }
    Ok(a)
}

pub(super) fn fade(c: &Compositor, from: Option<f32>, to: f32, ms: f32, wait: f32) -> Result<ScalarKeyFrameAnimation> {
    let a = c.CreateScalarKeyFrameAnimation()?;
    if let Some(f) = from {
        a.InsertKeyFrame(0.0, f)?;
    }
    a.InsertKeyFrame(1.0, to)?;
    a.SetDuration(span(ms))?;
    if wait > 0.0 {
        a.SetDelayTime(span(wait))?;
        a.SetDelayBehavior(AnimationDelayBehavior::SetInitialValueBeforeDelay)?;
    }
    Ok(a)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn without_a_blur_the_glass_is_solid_enough_to_read_on() {
        let t = Theme::default();
        assert_eq!(glass(&t, true), t.tint);
        assert_eq!(glass(&t, false).3, SOLID_ALPHA);
        let solid = Theme { backdrop: Backdrop::Solid, tint: Rgba(1, 2, 3, 0xFF), ..t };
        assert_eq!(glass(&solid, false), solid.tint);
    }
}
