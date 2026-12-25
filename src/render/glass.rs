//! What `[glass]` adds to the glass: the blur, colour and readability of what
//! is behind it, and the light on its edge (rim, sheen, grain, and the glint
//! near the pointer).
//!
//! The looks and their numbers come from OpenTaskbar's glass
//! (<https://github.com/alztrk/opentaskbar>), MIT License, Copyright (c) 2026
//! OpenTaskbar contributors:
//!
//! Permission is hereby granted, free of charge, to any person obtaining a
//! copy of this software and associated documentation files (the "Software"),
//! to deal in the Software without restriction, including without limitation
//! the rights to use, copy, modify, merge, publish, distribute, sublicense,
//! and/or sell copies of the Software, and to permit persons to whom the
//! Software is furnished to do so, subject to the following conditions: The
//! above copyright notice and this permission notice shall be included in all
//! copies or substantial portions of the Software. THE SOFTWARE IS PROVIDED
//! "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR IMPLIED, INCLUDING BUT NOT
//! LIMITED TO THE WARRANTIES OF MERCHANTABILITY, FITNESS FOR A PARTICULAR
//! PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE AUTHORS OR COPYRIGHT
//! HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER LIABILITY, WHETHER IN AN
//! ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM, OUT OF OR IN CONNECTION
//! WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE SOFTWARE.
//!
//! OpenTaskbar draws its rim anew for every size. Ours is a line on the very
//! geometry that clips the island, so it springs along with it and the app
//! still does no work per frame. The clip cuts the line's outer half off.

use windows::Foundation::Numerics::Vector2;
use windows::Foundation::{IPropertyValue, PropertyValue};
use windows::Graphics::Effects::{IGraphicsEffect, IGraphicsEffect_Impl, IGraphicsEffectSource, IGraphicsEffectSource_Impl};
use windows::UI::Color;
use windows::UI::Composition::{
    CompositionBrush, CompositionEffectSourceParameter, CompositionGeometry, CompositionGradientBrush, CompositionGraphicsDevice, CompositionLinearGradientBrush,
    CompositionMappingMode, CompositionPathGeometry, CompositionRadialGradientBrush, CompositionSpriteShape, CompositionStretch, Compositor, ContainerVisual, InsetClip, ShapeVisual,
    SpriteVisual,
};
use windows::Win32::Foundation::{E_INVALIDARG, POINT};
use windows::Win32::Graphics::Direct2D::Common::{D2D_RECT_F, D2D1_COLOR_F};
use windows::Win32::Graphics::Direct2D::{
    CLSID_D2D1ArithmeticComposite, CLSID_D2D1Border, CLSID_D2D1ColorMatrix, CLSID_D2D1GaussianBlur, CLSID_D2D1Saturation, ID2D1DeviceContext, ID2D1Factory1,
};
use windows::Win32::System::WinRT::Composition::ICompositionDrawingSurfaceInterop;
use windows::Win32::System::WinRT::Graphics::Direct2D::{GRAPHICS_EFFECT_PROPERTY_MAPPING, IGraphicsEffectD2D1Interop, IGraphicsEffectD2D1Interop_Impl};
use windows::core::{GUID, HSTRING, Interface, PCWSTR, Result, implement};

use crate::config::glass::{GlassCfg, Rim};
use crate::config::{Backdrop, Theme};
use crate::render::shoulder::{Edge, Shoulders, path, shoulder_corner, shoulder_curve};

/// What of a theme the glass's light and backdrop depend on. Its colour isn't:
/// that changes with the music.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Look {
    pub cfg: GlassCfg,
    /// A dark theme's glass; a light one's edge is brighter, and its
    /// backdrop is lifted instead of dimmed.
    pub dark: bool,
}

impl Look {
    /// `None` for a plain theme: it has no glass.
    pub fn of(t: &Theme) -> Option<Look> {
        let bright = 0.299 * f32::from(t.tint.0) + 0.587 * f32::from(t.tint.1) + 0.114 * f32::from(t.tint.2);
        (t.backdrop == Backdrop::Glass).then_some(Look { cfg: t.glass, dark: bright < 128.0 })
    }

    /// OpenTaskbar's own 88% is its rim as designed.
    fn edge(&self) -> f32 {
        if self.cfg.rim == Rim::None { 0.0 } else { self.cfg.edge_light / 88.0 }
    }

    /// Something lies on the glass.
    fn is_lit(&self) -> bool {
        self.edge() > 0.0 || self.cfg.noise > 0.0
    }
}

// ---- What is behind the glass ----

/// A property of an effect, as the compositor asks for it.
#[derive(Clone)]
enum Prop {
    Number(f32),
    Choice(u32),
    Switch(bool),
    Numbers(Vec<f32>),
}

/// What an effect works on.
struct Sources(Vec<IGraphicsEffectSource>);

// SAFETY: they are effects of ours and the compositor's own parameters, which
// hold nothing that changes, and the compositor reads the whole tree while
// `CreateEffectFactory` runs on the UI thread.
unsafe impl Send for Sources {}
unsafe impl Sync for Sources {}

/// One of Direct2D's effects, described to the compositor.
#[implement(IGraphicsEffect, IGraphicsEffectSource, IGraphicsEffectD2D1Interop)]
struct Effect {
    id: GUID,
    props: Vec<Prop>,
    sources: Sources,
}

impl IGraphicsEffectSource_Impl for Effect_Impl {}

impl IGraphicsEffect_Impl for Effect_Impl {
    fn Name(&self) -> Result<HSTRING> {
        Ok(HSTRING::new())
    }

    fn SetName(&self, _: &HSTRING) -> Result<()> {
        Ok(())
    }
}

impl IGraphicsEffectD2D1Interop_Impl for Effect_Impl {
    fn GetEffectId(&self) -> Result<GUID> {
        Ok(self.id)
    }

    fn GetNamedPropertyMapping(&self, _: &PCWSTR, _: *mut u32, _: *mut GRAPHICS_EFFECT_PROPERTY_MAPPING) -> Result<()> {
        // Nothing here is animated by name.
        Err(E_INVALIDARG.into())
    }

    fn GetPropertyCount(&self) -> Result<u32> {
        Ok(self.props.len() as u32)
    }

    fn GetProperty(&self, i: u32) -> Result<IPropertyValue> {
        let v = match self.props.get(i as usize).ok_or(E_INVALIDARG)? {
            Prop::Number(v) => PropertyValue::CreateSingle(*v)?,
            Prop::Choice(v) => PropertyValue::CreateUInt32(*v)?,
            Prop::Switch(v) => PropertyValue::CreateBoolean(*v)?,
            Prop::Numbers(v) => PropertyValue::CreateSingleArray(v)?,
        };
        v.cast()
    }

    fn GetSource(&self, i: u32) -> Result<IGraphicsEffectSource> {
        self.sources.0.get(i as usize).cloned().ok_or(E_INVALIDARG.into())
    }

    fn GetSourceCount(&self) -> Result<u32> {
        Ok(self.sources.0.len() as u32)
    }
}

fn effect(id: GUID, props: Vec<Prop>, sources: Vec<IGraphicsEffectSource>) -> Result<IGraphicsEffectSource> {
    IGraphicsEffect::from(Effect { id, props, sources: Sources(sources) }).cast()
}

const BEHIND: &str = "Behind";

fn behind() -> Result<IGraphicsEffectSource> {
    CompositionEffectSourceParameter::Create(&HSTRING::from(BEHIND))?.cast()
}

/// Weights (`a`, `b`, `c`) of `a*x*x + b*x + c`, which keeps a bright backdrop
/// from washing out light words. Behind dark glass black and the middle tones
/// barely move while white drops; behind light glass black is lifted instead.
/// Never more than half: beyond that brighter would become darker.
fn readability_curve(strength: f32, dark: bool) -> (f32, f32, f32) {
    let k = 0.5 * strength.clamp(0.0, 1.0);
    if dark { (-k, 1.0, 0.0) } else { (k, 1.0 - 2.0 * k, k) }
}

/// What is behind the window, blurred by Windows, and then as `look` wants it.
pub fn backdrop(c: &Compositor, look: &Look) -> Result<CompositionBrush> {
    through(c, look, c.CreateHostBackdropBrush()?.cast()?)
}

/// `host`, blurred and coloured as `look` wants it.
pub(super) fn through(c: &Compositor, look: &Look, host: CompositionBrush) -> Result<CompositionBrush> {
    let g = &look.cfg;
    if g.blur == 0.0 && g.vibrancy == 100.0 && g.readability == 0.0 {
        return Ok(host);
    }
    let mut top = behind()?;
    if g.readability > 0.0 {
        let (a, b, off) = readability_curve(g.readability / 100.0, look.dark);
        // (source 1 * source 2, source 1, source 2, plain), clamped. The
        // compositor takes only trees, so what is behind is named twice.
        top = effect(CLSID_D2D1ArithmeticComposite, vec![Prop::Numbers(vec![a, b, 0.0, off]), Prop::Switch(true)], vec![behind()?, behind()?])?;
        // That bent the alpha too: the colours stay, the alpha is whole again.
        let mut opaque = vec![0.0; 20];
        for i in [0, 5, 10, 19] {
            opaque[i] = 1.0;
        }
        const STRAIGHT_ALPHA: u32 = 2;
        top = effect(CLSID_D2D1ColorMatrix, vec![Prop::Numbers(opaque), Prop::Choice(STRAIGHT_ALPHA), Prop::Switch(true)], vec![top])?;
    }
    if g.blur > 0.0 {
        // Balanced quality; hard borders, or the glass's own edge would fade.
        top = effect(CLSID_D2D1GaussianBlur, vec![Prop::Number(g.blur), Prop::Choice(1), Prop::Choice(1)], vec![top])?;
    }
    if g.vibrancy != 100.0 {
        top = effect(CLSID_D2D1Saturation, vec![Prop::Number(g.vibrancy / 100.0)], vec![top])?;
    }
    let brush = c.CreateEffectFactory(&top.cast::<IGraphicsEffect>()?)?.CreateBrush()?;
    brush.SetSourceParameter(&HSTRING::from(BEHIND), &host)?;
    brush.cast()
}

// ---- The light on it ----

/// (place along the line, how bright): one gradient.
type Stops = &'static [(f32, f32)];

/// The sheen's line on dark glass, and on light glass.
const SHEEN_LINE: [Stops; 2] = [&[(0.0, 0.54), (0.30, 0.18), (0.65, 0.12), (1.0, 0.32)], &[(0.0, 0.88), (0.30, 0.42), (0.65, 0.28), (1.0, 0.64)]];
const GRADIENT_LINE: Stops = &[(0.0, 0.85), (0.32, 0.31), (1.0, 0.14)];
/// The light from above, over the glass.
const SHEEN: [Stops; 2] = [&[(0.0, 0.055), (0.34, 0.0), (1.0, 0.0)], &[(0.0, 0.18), (0.34, 0.0), (1.0, 0.0)]];
/// The sheen's gradient runs down, and this far across.
const SHEEN_ACROSS: f32 = 0.45;
/// The rims' lines, in DIPs.
const LINE: f32 = 1.0;
const GRADIENT_RIM_LINE: f32 = 1.25;
const GLINT_LINE: f32 = 1.35;
/// The soft glow: lines this thick (DIP) and bright, one over the other. In
/// OpenTaskbar it falls outside; our windows end with the glass, so it falls
/// inwards, a little brighter.
const HALO: [(f32, f32); 4] = [(12.0, 0.030), (8.7, 0.045), (5.4, 0.080), (2.7, 0.125)];
const FADE: Stops = &[(0.0, 0.0), (1.0, 1.0)];
/// How the pointer's light falls off along the edge, and how far (DIP).
const GLINT: Stops = &[(0.0, 0.90), (0.12, 0.78), (0.33, 0.32), (0.55, 0.17), (0.83, 0.07), (1.0, 0.0)];
const GLINT_REACH: f32 = 180.0;
/// Where the pointer's light is while there is no pointer (px).
const FAR: Vector2 = Vector2 { x: -10_000.0, y: -10_000.0 };

fn white(alpha: f32) -> Color {
    Color { A: (alpha.clamp(0.0, 1.0) * 255.0).round() as u8, R: 255, G: 255, B: 255 }
}

fn fill_stops(c: &Compositor, brush: &CompositionGradientBrush, stops: Stops, strength: f32) -> Result<()> {
    // Places are given in pixels, so the body's gradient goes on over its
    // shoulders.
    brush.SetMappingMode(CompositionMappingMode::Absolute)?;
    let all = brush.ColorStops()?;
    for &(at, bright) in stops {
        all.Append(&c.CreateColorGradientStopWithOffsetAndColor(at, white(bright * strength))?)?;
    }
    Ok(())
}

fn linear(c: &Compositor, stops: Stops, strength: f32) -> Result<CompositionLinearGradientBrush> {
    let b = c.CreateLinearGradientBrush()?;
    fill_stops(c, &b.cast()?, stops, strength)?;
    Ok(b)
}

/// The grain's tile, in pixels: a speck in every 3 by 3.
const GRAIN: u32 = 126;
const GRAIN_CELL: u32 = 3;
const GRAIN_ALPHA: f32 = 0.16;

/// The specks of one tile: where, and whether white or black. The same ones
/// every time.
fn specks() -> impl Iterator<Item = (u32, u32, bool)> {
    let mut seed = 0x8e31_bca7u32;
    let n = GRAIN / GRAIN_CELL;
    (0..n * n).map(move |i| {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        (i % n * GRAIN_CELL + seed % GRAIN_CELL, i / n * GRAIN_CELL + (seed >> 4) % GRAIN_CELL, seed & 0x100 == 0)
    })
}

fn grain(c: &Compositor, graphics: &CompositionGraphicsDevice) -> Result<CompositionBrush> {
    use windows::Graphics::DirectX::{DirectXAlphaMode, DirectXPixelFormat};
    let size = windows::Foundation::Size { Width: GRAIN as f32, Height: GRAIN as f32 };
    let tile = graphics.CreateDrawingSurface(size, DirectXPixelFormat::B8G8R8A8UIntNormalized, DirectXAlphaMode::Premultiplied)?;
    unsafe {
        let interop: ICompositionDrawingSurfaceInterop = tile.cast()?;
        let mut at = POINT::default();
        let ctx: ID2D1DeviceContext = interop.BeginDraw(None, &mut at)?;
        ctx.SetDpi(96.0, 96.0);
        ctx.Clear(Some(&D2D1_COLOR_F::default()));
        let drawn = (|| -> Result<()> {
            let ink = |v: f32| ctx.CreateSolidColorBrush(&D2D1_COLOR_F { r: v, g: v, b: v, a: GRAIN_ALPHA }, None);
            let (light, dark) = (ink(1.0)?, ink(0.0)?);
            for (x, y, bright) in specks() {
                let (left, top) = (at.x as f32 + x as f32, at.y as f32 + y as f32);
                ctx.FillRectangle(&D2D_RECT_F { left, top, right: left + 1.0, bottom: top + 1.0 }, if bright { &light } else { &dark });
            }
            Ok(())
        })();
        interop.EndDraw()?;
        drawn?;
    }
    let one = c.CreateSurfaceBrushWithSurface(&tile)?;
    one.SetStretch(CompositionStretch::None)?;
    one.SetHorizontalAlignmentRatio(0.0)?;
    one.SetVerticalAlignmentRatio(0.0)?;
    const WRAP: u32 = 1;
    let tiled = effect(CLSID_D2D1Border, vec![Prop::Choice(WRAP), Prop::Choice(WRAP)], vec![behind()?])?;
    let brush = c.CreateEffectFactory(&tiled.cast::<IGraphicsEffect>()?)?.CreateBrush()?;
    brush.SetSourceParameter(&HSTRING::from(BEHIND), &one)?;
    brush.cast()
}

/// Where the glass is, all in pixels.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Place {
    /// Of the island, with its shoulders.
    pub size: Vector2,
    /// Its corner in the window.
    pub at: Vector2,
    pub hang: Option<Edge>,
    pub shoulder: f32,
    /// Pixels in a DIP.
    pub scale: f32,
}

/// Where the rim's gradient starts and ends on the island.
fn line_ends(rim: Rim, size: Vector2) -> (Vector2, Vector2) {
    let across = if rim == Rim::Gradient { 0.0 } else { SHEEN_ACROSS };
    (Vector2 { x: 0.0, y: 0.0 }, Vector2 { x: size.x * across, y: size.y })
}

/// How far in from each side (left, top, right, bottom) the body's own lines
/// start: along its shoulders the curve takes over.
fn beside_shoulders(hang: Option<Edge>, s: f32) -> (f32, f32, f32, f32) {
    match hang {
        None => (0.0, 0.0, 0.0, 0.0),
        Some(Edge::Left) => (s, 0.0, 0.0, 0.0),
        Some(Edge::Top) => (0.0, s, 0.0, 0.0),
        Some(Edge::Right) => (0.0, 0.0, s, 0.0),
        Some(Edge::Bottom) => (0.0, 0.0, 0.0, s),
    }
}

/// Where the soft glow starts, and where it is all there: from the screen's
/// edge to where the shoulders end, so theirs and the body's meet unseen.
fn fade_ends(p: &Place) -> (Vector2, Vector2) {
    let (s, w, h) = (p.shoulder, p.size.x, p.size.y);
    let v = |x: f32, y: f32| Vector2 { x, y };
    match p.hang.filter(|_| s > 0.0) {
        Some(Edge::Top) => (v(0.0, 0.0), v(0.0, s)),
        Some(Edge::Bottom) => (v(0.0, h), v(0.0, h - s)),
        Some(Edge::Left) => (v(0.0, 0.0), v(s, 0.0)),
        Some(Edge::Right) => (v(w, 0.0), v(w - s, 0.0)),
        // Before the glass begins: all of it is there.
        None => (v(0.0, -h - 2.0), v(0.0, -h - 1.0)),
    }
}

/// The light on one piece of the glass: the body, or one of its shoulders.
struct Piece {
    parent: ContainerVisual,
    layer: ContainerVisual,
    /// The lines' clip, on the body.
    clip: InsetClip,
    sheen: Option<CompositionLinearGradientBrush>,
    line: Option<CompositionLinearGradientBrush>,
    /// The soft glow's lines, which fade out towards the screen's edge.
    glow: Vec<CompositionLinearGradientBrush>,
    glint: Option<(ShapeVisual, CompositionRadialGradientBrush)>,
    /// Each line with its thickness in DIPs.
    strokes: Vec<(CompositionSpriteShape, f32)>,
}

impl Piece {
    fn new(c: &Compositor, look: &Look, parent: &ContainerVisual, outline: &CompositionGeometry, grain: Option<&CompositionBrush>) -> Result<Piece> {
        let full = Vector2 { x: 1.0, y: 1.0 };
        let sprite = |b: &CompositionBrush| -> Result<SpriteVisual> {
            let v = c.CreateSpriteVisual()?;
            v.SetRelativeSizeAdjustment(full)?;
            v.SetBrush(b)?;
            Ok(v)
        };
        let lines = || -> Result<ShapeVisual> {
            let v = c.CreateShapeVisual()?;
            v.SetRelativeSizeAdjustment(full)?;
            Ok(v)
        };
        let layer = c.CreateContainerVisual()?;
        layer.SetRelativeSizeAdjustment(full)?;
        let clip = c.CreateInsetClip()?;
        let mut p = Piece { parent: parent.clone(), layer, clip, sheen: None, line: None, glow: Vec::new(), glint: None, strokes: Vec::new() };
        let on = p.layer.Children()?;
        if let Some(b) = grain {
            let v = sprite(b)?;
            v.SetOpacity(look.cfg.noise / 100.0)?;
            on.InsertAtTop(&v)?;
        }
        let edge = look.edge();
        if edge <= 0.0 {
            return Ok(p);
        }
        let stroke = |brush: &CompositionBrush, dip: f32, to: &ShapeVisual| -> Result<(CompositionSpriteShape, f32)> {
            let s = c.CreateSpriteShapeWithGeometry(outline)?;
            s.SetStrokeBrush(brush)?;
            to.Shapes()?.Append(&s)?;
            Ok((s, dip))
        };
        let shade = usize::from(!look.dark);
        let sheen = linear(c, SHEEN[shade], edge)?;
        on.InsertAtTop(&sprite(&sheen.cast()?)?)?;
        p.sheen = Some(sheen);

        if look.cfg.rim == Rim::Halo {
            // Not clipped as the line is: it would end all at once.
            let halo = lines()?;
            for (dip, bright) in HALO {
                let b = linear(c, FADE, bright * edge)?;
                p.strokes.push(stroke(&b.cast()?, dip, &halo)?);
                p.glow.push(b);
            }
            on.InsertAtTop(&halo)?;
        }
        // One container for the lines, as the body clips them.
        let all = c.CreateContainerVisual()?;
        all.SetRelativeSizeAdjustment(full)?;
        all.SetClip(&p.clip)?;
        on.InsertAtTop(&all)?;
        let rim = lines()?;
        let (stops, dip) = if look.cfg.rim == Rim::Gradient { (GRADIENT_LINE, GRADIENT_RIM_LINE) } else { (SHEEN_LINE[shade], LINE) };
        let line = linear(c, stops, edge)?;
        p.strokes.push(stroke(&line.cast()?, dip, &rim)?);
        p.line = Some(line);
        all.Children()?.InsertAtTop(&rim)?;
        if look.cfg.pointer {
            let glint = lines()?;
            let b = c.CreateRadialGradientBrush()?;
            fill_stops(c, &b.cast()?, GLINT, edge)?;
            b.SetEllipseCenter(FAR)?;
            p.strokes.push(stroke(&b.cast()?, GLINT_LINE, &glint)?);
            all.Children()?.InsertAtTop(&glint)?;
            p.glint = Some((glint, b));
        }
        Ok(p)
    }

    /// `corner`: of this piece on the island. A line as thick as `dip` shows
    /// is drawn twice that, its outer half being cut off.
    fn put(&self, look: &Look, place: &Place, corner: Vector2) -> Result<()> {
        let here = |v: Vector2| Vector2 { x: v.x - corner.x, y: v.y - corner.y };
        if let Some(b) = &self.sheen {
            b.SetStartPoint(here(Vector2 { x: 0.0, y: 0.0 }))?;
            b.SetEndPoint(here(Vector2 { x: 0.0, y: place.size.y }))?;
        }
        if let Some(b) = &self.line {
            let (from, to) = line_ends(look.cfg.rim, place.size);
            b.SetStartPoint(here(from))?;
            b.SetEndPoint(here(to))?;
        }
        let (from, to) = fade_ends(place);
        for b in &self.glow {
            b.SetStartPoint(here(from))?;
            b.SetEndPoint(here(to))?;
        }
        if let Some((_, b)) = &self.glint {
            let r = GLINT_REACH * place.scale;
            b.SetEllipseRadius(Vector2 { x: r, y: r })?;
        }
        for (s, dip) in &self.strokes {
            let glow = HALO.iter().any(|(d, _)| d == dip);
            // The glow's numbers are for the whole line, both halves.
            s.SetStrokeThickness(if glow { dip * place.scale } else { 2.0 * (dip * place.scale).max(1.0) })?;
        }
        Ok(())
    }

    fn point(&self, at: Option<Vector2>) -> Result<()> {
        match &self.glint {
            Some((_, b)) => b.SetEllipseCenter(at.unwrap_or(FAR)),
            None => Ok(()),
        }
    }
}

impl Drop for Piece {
    fn drop(&mut self) {
        if let Ok(all) = self.parent.Children() {
            let _ = all.Remove(&self.layer);
        }
    }
}

/// Everything that lies on the glass. Dropping it takes it away.
pub struct Light {
    look: Look,
    body: Piece,
    shoulders: [Piece; 2],
    curves: [CompositionPathGeometry; 2],
    factory: ID2D1Factory1,
    /// For which edge and size the curves are.
    curved: Option<(Edge, f32)>,
    place: Option<Place>,
    /// In the window's pixels.
    pointer: Option<Vector2>,
}

impl Light {
    /// `None` when `look` adds nothing. `outline` is the body's clip; the
    /// light goes over `under` in `island`.
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        c: &Compositor,
        graphics: &CompositionGraphicsDevice,
        factory: &ID2D1Factory1,
        look: Look,
        island: &ContainerVisual,
        under: &SpriteVisual,
        outline: &CompositionGeometry,
        shoulders: &Shoulders,
    ) -> Result<Option<Light>> {
        if !look.is_lit() {
            return Ok(None);
        }
        let grain = if look.cfg.noise > 0.0 { Some(grain(c, graphics)?) } else { None };
        let body = Piece::new(c, &look, island, outline, grain.as_ref())?;
        island.Children()?.InsertAbove(&body.layer, under)?;
        let curves = [c.CreatePathGeometry()?, c.CreatePathGeometry()?];
        let piece = |i: usize| -> Result<Piece> {
            let root = shoulders.roots()[i];
            let p = Piece::new(c, &look, root, &curves[i].cast()?, grain.as_ref())?;
            root.Children()?.InsertAtTop(&p.layer)?;
            Ok(p)
        };
        let shoulders = [piece(0)?, piece(1)?];
        Ok(Some(Light { look, body, shoulders, curves, factory: factory.clone(), curved: None, place: None, pointer: None }))
    }

    pub fn look(&self) -> &Look {
        &self.look
    }

    fn corner(place: &Place, first: bool) -> Vector2 {
        let (ax, ay) = shoulder_corner(place.hang.unwrap_or(Edge::Top), first);
        Vector2 { x: ax * (place.size.x - place.shoulder), y: ay * (place.size.y - place.shoulder) }
    }

    /// The glass is now at `place` (or springs there: the light on it is a
    /// moment ahead, which nobody sees).
    pub fn put(&mut self, place: Place) -> Result<()> {
        if self.place == Some(place) {
            return Ok(());
        }
        self.place = Some(place);
        let (l, t, r, b) = beside_shoulders(place.hang, place.shoulder);
        self.body.clip.SetLeftInset(l)?;
        self.body.clip.SetTopInset(t)?;
        self.body.clip.SetRightInset(r)?;
        self.body.clip.SetBottomInset(b)?;
        self.body.put(&self.look, &place, Vector2 { x: 0.0, y: 0.0 })?;
        if let Some(edge) = place.hang.filter(|_| place.shoulder > 0.0) {
            for (i, p) in self.shoulders.iter().enumerate() {
                if self.curved != Some((edge, place.shoulder)) {
                    self.curves[i].SetPath(&path(&self.factory, &shoulder_curve(edge, place.shoulder, i == 0), false)?)?;
                }
                p.put(&self.look, &place, Self::corner(&place, i == 0))?;
            }
            self.curved = Some((edge, place.shoulder));
        }
        self.point(self.pointer)
    }

    /// The pointer is at `at` (the window's pixels), or gone.
    pub fn point(&mut self, at: Option<Vector2>) -> Result<()> {
        self.pointer = at;
        let Some(place) = &self.place else { return Ok(()) };
        let on = at.map(|p| Vector2 { x: p.x - place.at.x, y: p.y - place.at.y });
        self.body.point(on)?;
        for (i, p) in self.shoulders.iter().enumerate() {
            let c = Self::corner(place, i == 0);
            p.point(on.map(|v| Vector2 { x: v.x - c.x, y: v.y - c.y }))?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Rgba;

    #[test]
    fn only_glass_themes_have_a_look_and_light_ones_say_so() {
        let glass = Theme::default();
        assert_eq!(Look::of(&glass), Some(Look { cfg: GlassCfg::default(), dark: true }));
        assert!(!Look::of(&Theme { tint: Rgba(0xF2, 0xF2, 0xF7, 0xB3), ..glass.clone() }).unwrap().dark);
        assert_eq!(Look::of(&Theme { backdrop: Backdrop::Solid, ..glass }), None);
    }

    #[test]
    fn the_glass_as_it_comes_has_nothing_on_it() {
        let look = |cfg| Look { cfg, dark: true };
        let plain = GlassCfg::default();
        assert!(!look(plain).is_lit());
        assert!(look(GlassCfg { rim: Rim::Sheen, ..plain }).is_lit());
        assert!(!look(GlassCfg { rim: Rim::Sheen, edge_light: 0.0, ..plain }).is_lit());
        assert!(look(GlassCfg { noise: 5.0, ..plain }).is_lit());
    }

    #[test]
    fn readability_dims_white_behind_dark_glass_and_lifts_black_behind_light() {
        for strength in [0.25, 0.5, 1.0] {
            let at = |dark: bool, x: f32| {
                let (a, b, c) = readability_curve(strength, dark);
                a * x * x + b * x + c
            };
            assert!(at(true, 0.0).abs() < 1e-6 && (at(true, 1.0) - (1.0 - 0.5 * strength)).abs() < 1e-6);
            assert!((at(false, 1.0) - 1.0).abs() < 1e-6 && (at(false, 0.0) - 0.5 * strength).abs() < 1e-6);
            // Brighter stays brighter, so shapes behind stay what they are.
            for i in 0..16 {
                let (x, y) = (i as f32 / 16.0, (i + 1) as f32 / 16.0);
                assert!(at(true, y) > at(true, x) && at(false, y) > at(false, x));
            }
        }
    }

    #[test]
    fn the_grain_has_a_speck_in_every_cell_of_its_tile() {
        let all: Vec<_> = specks().collect();
        assert_eq!(all.len(), (GRAIN / GRAIN_CELL).pow(2) as usize);
        assert!(all.iter().all(|&(x, y, _)| x < GRAIN && y < GRAIN));
        let bright = all.iter().filter(|s| s.2).count() * 100 / all.len();
        assert!((40..60).contains(&bright), "{bright}% are white");
    }

    #[test]
    fn the_glow_fades_only_along_the_shoulders() {
        let v = |x: f32, y: f32| Vector2 { x, y };
        let place = |hang, shoulder| Place { size: v(200.0, 40.0), at: v(0.0, 0.0), hang, shoulder, scale: 1.0 };
        assert_eq!(fade_ends(&place(Some(Edge::Top), 10.0)), (v(0.0, 0.0), v(0.0, 10.0)));
        assert_eq!(fade_ends(&place(Some(Edge::Bottom), 10.0)), (v(0.0, 40.0), v(0.0, 30.0)));
        assert_eq!(fade_ends(&place(Some(Edge::Right), 10.0)), (v(200.0, 0.0), v(190.0, 0.0)));
        for p in [place(None, 0.0), place(Some(Edge::Top), 0.0)] {
            let (from, to) = fade_ends(&p);
            assert!(from.y < to.y && to.y < 0.0, "all there on the glass");
        }
    }

    #[test]
    fn the_bodys_line_stops_where_its_shoulders_begin() {
        assert_eq!(beside_shoulders(None, 10.0), (0.0, 0.0, 0.0, 0.0));
        assert_eq!(beside_shoulders(Some(Edge::Top), 10.0), (0.0, 10.0, 0.0, 0.0));
        assert_eq!(beside_shoulders(Some(Edge::Bottom), 10.0), (0.0, 0.0, 0.0, 10.0));
    }
}
