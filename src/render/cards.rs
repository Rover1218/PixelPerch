//! Cards that glide over a darkened screen, beneath what Windows itself puts
//! on the window (live pictures of other windows): Alt+Tab.
//!
//! Each piece of a card is drawn once, on a surface no larger than it needs.
//! After that the compositor only puts the cards elsewhere, larger, smaller
//! or fainter: while they glide nothing is drawn at all.
//!
//! ```text
//! root (ContainerVisual, window-sized: fades in and out)
//! ├── backdrop (host-backdrop blur, where Windows can)
//! ├── dark
//! └── a card (ContainerVisual: its place, size and how much of it shows)
//!     └── its pieces (SpriteVisual each)
//! ```

use windows::Foundation::Numerics::{Vector2, Vector3};
use windows::UI::Composition::Desktop::DesktopWindowTarget;
use windows::UI::Composition::{CompositionBrush, CompositionDrawingSurface, CompositionStretch, CompositionSurfaceBrush, Compositor, ContainerVisual, SpriteVisual};
use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Dwm::{DWMWA_USE_HOSTBACKDROPBRUSH, DwmSetWindowAttribute};
use windows::Win32::System::WinRT::Composition::ICompositorDesktopInterop;
use windows::core::{BOOL, HSTRING, Interface, Result};

use super::device::RenderDevice;
use super::panes::{color, fade};
use crate::config::{Rgba, Theme};
use crate::layout::RectF;

/// Everything behind the cards is blurred (where Windows can) and darkened.
const DARK: Rgba = Rgba(0, 0, 0, 0x8C);
const DARK_ON_BLUR: Rgba = Rgba(0, 0, 0, 0x66);
const IN_MS: f32 = 110.0;

pub struct Cards {
    _target: DesktopWindowTarget,
    compositor: Compositor,
    root: ContainerVisual,
}

/// What a piece shows.
pub enum Look<'a> {
    /// One colour.
    Plain(Rgba),
    /// A drawing, stretched over the piece.
    Drawn(&'a CompositionDrawingSurface),
    /// A drawing whose edges, this many px wide, are not stretched.
    Framed(&'a CompositionDrawingSurface, f32),
}

pub struct Card {
    whole: ContainerVisual,
    row: ContainerVisual,
    pieces: Vec<SpriteVisual>,
}

impl Cards {
    pub fn new(dev: &RenderDevice, hwnd: HWND, theme: &Theme) -> Result<Cards> {
        let c = dev.compositor.clone();
        let interop: ICompositorDesktopInterop = c.cast()?;
        let target = unsafe { interop.CreateDesktopWindowTarget(hwnd, false)? };
        let full = Vector2 { x: 1.0, y: 1.0 };
        let root = c.CreateContainerVisual()?;
        root.SetRelativeSizeAdjustment(full)?;
        root.SetOpacity(0.0)?;
        target.SetRoot(&root)?;
        let sheet = |brush: CompositionBrush| -> Result<()> {
            let s = c.CreateSpriteVisual()?;
            s.SetRelativeSizeAdjustment(full)?;
            s.SetBrush(&brush)?;
            root.Children()?.InsertAtTop(&s)
        };
        let blur = theme.backdrop.is_glass() && super::blur_behind();
        if blur {
            let on = BOOL(1);
            unsafe {
                let _ = DwmSetWindowAttribute(hwnd, DWMWA_USE_HOSTBACKDROPBRUSH, (&raw const on).cast(), size_of_val(&on) as u32);
            }
            sheet(c.CreateHostBackdropBrush()?.cast()?)?;
        }
        sheet(c.CreateColorBrushWithColor(color(if blur { DARK_ON_BLUR } else { DARK }))?.cast()?)?;
        Ok(Cards { _target: target, compositor: c, root })
    }

    /// All of it fades in.
    pub fn come(&self) -> Result<()> {
        self.root.StartAnimation(&HSTRING::from("Opacity"), &fade(&self.compositor, None, 1.0, IN_MS, 0.0)?)
    }

    /// All of it fades out, within `ms`.
    pub fn go(&self, ms: f32) -> Result<()> {
        self.root.StartAnimation(&HSTRING::from("Opacity"), &fade(&self.compositor, None, 0.0, ms, 0.0)?)
    }

    /// A new card, in front of the others.
    pub fn card(&self) -> Result<Card> {
        let whole = self.compositor.CreateContainerVisual()?;
        self.root.Children()?.InsertAtTop(&whole)?;
        Ok(Card { whole, row: self.root.clone(), pieces: Vec::new() })
    }

    /// Puts `card` in front of the others.
    pub fn raise(&self, card: &Card) -> Result<()> {
        let all = self.root.Children()?;
        all.Remove(&card.whole)?;
        all.InsertAtTop(&card.whole)
    }

    fn drawn(&self, s: &CompositionDrawingSurface) -> Result<CompositionSurfaceBrush> {
        let b = self.compositor.CreateSurfaceBrushWithSurface(s)?;
        b.SetStretch(CompositionStretch::Fill)?;
        Ok(b)
    }

    /// Puts a piece on `card`, over those it has: at `r` (px from the card's
    /// corner).
    pub fn piece(&self, card: &mut Card, r: RectF, look: Look) -> Result<()> {
        let brush: CompositionBrush = match look {
            Look::Plain(c) => self.compositor.CreateColorBrushWithColor(color(c))?.cast()?,
            Look::Drawn(s) => self.drawn(s)?.cast()?,
            Look::Framed(s, edge) => {
                let b = self.compositor.CreateNineGridBrush()?;
                b.SetSource(&self.drawn(s)?)?;
                b.SetInsets(edge)?;
                b.cast()?
            }
        };
        let v = self.compositor.CreateSpriteVisual()?;
        v.SetBrush(&brush)?;
        v.SetOffset(Vector3 { x: r.x, y: r.y, z: 0.0 })?;
        v.SetSize(Vector2 { x: r.w, y: r.h })?;
        card.whole.Children()?.InsertAtTop(&v)?;
        card.pieces.push(v);
        Ok(())
    }
}

impl Card {
    /// Its corner is at `at` (px), it is `scale` as large as it was made, and
    /// `shows` (0 to 1) of it can be seen.
    pub fn place(&self, at: (f32, f32), scale: f32, shows: f32) -> Result<()> {
        self.whole.SetOffset(Vector3 { x: at.0, y: at.1, z: 0.0 })?;
        self.whole.SetScale(Vector3 { x: scale, y: scale, z: 1.0 })?;
        self.whole.SetOpacity(shows)
    }

    /// How much of piece `i` shows, of what shows of the card.
    pub fn light(&self, i: usize, shows: f32) -> Result<()> {
        self.pieces[i].SetOpacity(shows)
    }
}

impl Drop for Card {
    fn drop(&mut self) {
        let gone = self.row.Children().and_then(|c| c.Remove(&self.whole));
        if let Err(e) = gone {
            crate::log::debug(&format!("a card stays: {e}"));
        }
    }
}
