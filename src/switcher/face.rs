//! What a card of Alt+Tab looks like. Its pieces are drawn once, when it comes
//! into sight; then the compositor only moves and dims them (`render::cards`).
//! All sizes are of the card as it is in the middle; those beside it are the
//! same card, smaller.

use windows::Win32::Graphics::Direct2D::ID2D1Bitmap1;
use windows::core::Result;

use super::carousel::{ASIDE, CROSS, HEAD, PAD, Spot, cross, picture};
use crate::config::{Rgba, Theme};
use crate::i18n::tr;
use crate::layout::RectF;
use crate::render::cards::{Card, Cards, Look as Piece};
use crate::render::device::RenderDevice;
use crate::ui::painter::{Painter, TextCache, TextStyle, draw_on};

const APP_GLYPH: char = '\u{ECAA}';
const CROSS_GLYPH: char = '\u{E8BB}';
/// The × under the pointer, as on Windows' own title bars.
const CROSS_RED: Rgba = Rgba(0xE8, 0x3A, 0x3A, 0xFF);
const RADIUS: f32 = 22.0;
/// How far the chosen card's light reaches.
const GLOW: f32 = 40.0;
/// The light has no edges: a small picture of it, stretched, is as good.
const GLOW_FINE: f32 = 0.25;
const TITLE: f32 = 14.5;
/// The titles beside the chosen one stay readable.
const LEAST_TITLE: f32 = 11.5;
const ICON: f32 = 24.0;
/// The icon in place of a picture Windows doesn't have.
const BIG_ICON: f32 = 84.0;

/// An app's icon, and its own colour.
pub type Look = (Option<ID2D1Bitmap1>, Option<Rgba>);

/// How much of a piece shows on a card `near` (0 to 1) the middle.
#[derive(Clone, Copy, Debug, PartialEq)]
enum When {
    Always,
    Chosen,
    /// The title as it is on the chosen card, and on the others.
    TitleChosen,
    TitleBeside,
    /// While the pointer is on the ×.
    Pointed,
}

impl When {
    fn shows(self, near: f32) -> f32 {
        // One title gives way to the other at once: both could be read over
        // each other.
        let swapped = ((near - 0.42) / 0.16).clamp(0.0, 1.0);
        match self {
            When::Always => 1.0,
            When::Chosen => near,
            When::TitleChosen => swapped,
            When::TitleBeside => 1.0 - swapped,
            When::Pointed => 0.0,
        }
    }
}

pub struct Face {
    card: Card,
    when: Vec<When>,
    /// The pointer is on its ×.
    pointed: bool,
}

/// What a face is drawn with.
pub struct Tools<'a> {
    pub dev: &'a RenderDevice,
    pub text: &'a TextCache,
    pub theme: &'a Theme,
    /// Pixels in a DIP.
    pub scale: f32,
}

pub fn faint(c: Rgba, a: f32) -> Rgba {
    Rgba(c.0, c.1, c.2, (a.clamp(0.0, 1.0) * 255.0) as u8)
}

/// How near the middle a card `d` away is: 1 is the chosen one.
pub fn near(d: f32) -> f32 {
    (1.0 - d.abs()).clamp(0.0, 1.0)
}

/// A card of `size` by itself, as it is made.
fn alone((w, h): (f32, f32)) -> Spot {
    Spot { rect: RectF { x: 0.0, y: 0.0, w, h }, scale: 1.0, shows: 1.0 }
}

impl Face {
    /// `pictured`: Windows has a live picture of the window.
    pub fn new(cards: &Cards, t: &Tools, size: (f32, f32), title: &str, pictured: bool, (icon, shade): &Look) -> Result<Face> {
        let own = shade.unwrap_or(t.theme.accent);
        let mut face = Face { card: cards.card()?, when: Vec::new(), pointed: false };
        // A piece at `r` (DIP), drawn `fine` as finely as the screen shows.
        let mut drawn = |r: RectF, fine: f32, edge: Option<f32>, when: When, f: &dyn Fn(&mut Painter)| -> Result<()> {
            let k = t.scale * fine;
            // An edge that isn't stretched needs only a little between.
            let of = edge.map_or((r.w, r.h), |e| (2.0 * e + 4.0, 2.0 * e + 4.0));
            let surface = t.dev.create_surface((of.0 * k).ceil(), (of.1 * k).ceil())?;
            draw_on(&surface, &t.dev.dwrite, t.text, t.theme, k, f)?;
            let look = edge.map_or(Piece::Drawn(&surface), |e| Piece::Framed(&surface, (e * k).round()));
            cards.piece(&mut face.card, scaled(r, t.scale), look)?;
            face.when.push(when);
            Ok(())
        };
        let all = RectF { x: 0.0, y: 0.0, w: size.0, h: size.1 };
        let head = RectF { h: HEAD, ..all };
        drawn(all.inset(-GLOW), GLOW_FINE, None, When::Chosen, &|p| paint_glow(p, size, own))?;
        let edge = RADIUS + 3.0;
        for (when, lit) in [(When::Always, false), (When::Chosen, true)] {
            drawn(all, 1.0, Some(edge), when, &|p| paint_plate(p, RectF { x: 0.0, y: 0.0, w: 2.0 * edge + 4.0, h: 2.0 * edge + 4.0 }, own, lit))?;
        }
        drawn(head, ASIDE, None, When::TitleBeside, &|p| paint_title(p, size.0, title, false))?;
        drawn(head, 1.0, None, When::TitleChosen, &|p| paint_title(p, size.0, title, true))?;
        let at = icon_place();
        drawn(at, 1.0, None, When::Always, &|p| paint_icon(p, RectF { x: 0.0, y: 0.0, ..at }, icon.as_ref()))?;
        let at = cross(alone(size));
        for (when, pointed) in [(When::Always, false), (When::Pointed, true)] {
            drawn(at, 1.0, None, when, &|p| paint_cross(p, RectF { x: 0.0, y: 0.0, ..at }, pointed))?;
        }
        if !pictured {
            let r = picture(alone(size));
            let at = RectF { x: r.x + (r.w - BIG_ICON) / 2.0, y: r.y + (r.h - BIG_ICON) / 2.0, w: BIG_ICON, h: BIG_ICON };
            drawn(at, 1.0, None, When::Always, &|p| paint_icon(p, RectF { x: 0.0, y: 0.0, ..at }, icon.as_ref()))?;
            cards.piece(&mut face.card, scaled(r, t.scale), Piece::Plain(faint(own, 0.10)))?;
            face.when.push(When::Always);
        }
        Ok(face)
    }

    /// Comes in front of the others.
    pub fn raise(&self, cards: &Cards) -> Result<()> {
        cards.raise(&self.card)
    }

    /// Its corner is at `at` (px).
    pub fn place(&self, at: (f32, f32), scale: f32, shows: f32, near: f32) -> Result<()> {
        self.card.place(at, scale, shows)?;
        for (i, when) in self.when.iter().enumerate().filter(|(_, w)| **w != When::Always) {
            self.card.light(i, if *when == When::Pointed { f32::from(u8::from(self.pointed)) } else { when.shows(near) })?;
        }
        Ok(())
    }

    /// The pointer came onto its × or left it.
    pub fn point(&mut self, on: bool) -> Result<()> {
        if std::mem::replace(&mut self.pointed, on) == on {
            return Ok(());
        }
        let at = self.when.iter().position(|w| *w == When::Pointed);
        at.map_or(Ok(()), |i| self.card.light(i, f32::from(u8::from(on))))
    }
}

fn scaled(r: RectF, k: f32) -> RectF {
    RectF { x: r.x * k, y: r.y * k, w: r.w * k, h: r.h * k }
}

/// The light around a card of size `w` by `h`, which begins `GLOW` in.
fn paint_glow(p: &mut Painter, (w, h): (f32, f32), own: Rgba) {
    // Many thin sheets, so no edge of one shows.
    const SHEETS: usize = 14;
    for k in 1..=SHEETS {
        let g = GLOW * (k as f32 / SHEETS as f32).powf(1.4);
        p.round_rect(RectF { x: GLOW - g, y: GLOW - g, w: w + 2.0 * g, h: h + 2.0 * g }, RADIUS + g, faint(own, 0.026));
    }
}

fn paint_plate(p: &mut Painter, r: RectF, own: Rgba, lit: bool) {
    let (tint, text) = (p.theme.tint, p.theme.text);
    p.round_rect(r, RADIUS, Rgba(tint.0, tint.1, tint.2, 0xF4));
    p.round_rect(r, RADIUS, faint(own, if lit { 0.17 } else { 0.06 }));
    if lit {
        p.round_rect_stroke(r, RADIUS, 2.5, faint(own, 0.80));
    } else {
        p.round_rect_stroke(r, RADIUS, 1.0 / ASIDE, faint(text, 0.18));
    }
}

fn icon_place() -> RectF {
    RectF { x: PAD + 2.0, y: (HEAD - ICON) / 2.0, w: ICON, h: ICON }
}

/// The title over the picture, on a card `w` wide.
fn paint_title(p: &mut Painter, w: f32, title: &str, lit: bool) {
    let x = icon_place().x + ICON + 10.0;
    let size = if lit { TITLE } else { TITLE.max(LEAST_TITLE / ASIDE) };
    let st = TextStyle { size, weight: if lit { 600 } else { 400 }, color: p.theme.text, ..TextStyle::default() };
    let title = if title.is_empty() { tr("Untitled window") } else { title };
    p.text(title, RectF { x, y: 0.0, w: cross(alone((w, HEAD))).x - x - 6.0, h: HEAD }, &st);
}

fn paint_cross(p: &mut Painter, r: RectF, pointed: bool) {
    let c = if pointed {
        p.round_rect(r, 9.0, CROSS_RED);
        Rgba(0xFF, 0xFF, 0xFF, 0xFF)
    } else {
        faint(p.theme.text, 0.72)
    };
    p.icon(CROSS_GLYPH, r, CROSS * 0.40, c);
}

fn paint_icon(p: &mut Painter, at: RectF, icon: Option<&ID2D1Bitmap1>) {
    let c = p.theme.text;
    match icon {
        Some(b) => p.scaled_image(b, at),
        None => p.icon(APP_GLYPH, at, at.w * 0.8, c),
    }
}

/// The whole card as the compositor puts it together, on one drawing: for
/// pictures of it.
#[cfg(test)]
pub fn paint_card(p: &mut Painter, size: (f32, f32), title: &str, d: f32, c: Spot, (icon, shade): &Look) {
    use windows::Foundation::Numerics::Matrix3x2;
    let own = shade.unwrap_or(p.theme.accent);
    let near = near(d);
    let mut was = Matrix3x2::default();
    unsafe {
        p.ctx.GetTransform(&mut was);
        p.ctx.SetTransform(&(Matrix3x2 { m11: c.scale, m12: 0.0, m21: 0.0, m22: c.scale, m31: c.rect.x, m32: c.rect.y } * was));
    }
    let all = RectF { x: 0.0, y: 0.0, w: size.0, h: size.1 };
    p.moved(c.shows, (0.0, 0.0), |p| {
        p.moved(near, (-GLOW, -GLOW), |p| paint_glow(p, size, own));
        paint_plate(p, all, own, false);
        p.moved(near, (0.0, 0.0), |p| paint_plate(p, all, own, true));
        p.moved(When::TitleBeside.shows(near), (0.0, 0.0), |p| paint_title(p, size.0, title, false));
        p.moved(When::TitleChosen.shows(near), (0.0, 0.0), |p| paint_title(p, size.0, title, true));
        paint_icon(p, icon_place(), icon.as_ref());
        paint_cross(p, cross(alone(size)), false);
    });
    unsafe { p.ctx.SetTransform(&was) };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_title_shows_at_a_time_and_one_always_does() {
        for i in 0..=100 {
            let near = i as f32 / 100.0;
            let (big, small) = (When::TitleChosen.shows(near), When::TitleBeside.shows(near));
            assert!((big + small - 1.0).abs() < 1e-5, "{near}");
        }
        assert_eq!((When::TitleChosen.shows(1.0), When::TitleBeside.shows(0.0)), (1.0, 1.0));
        assert_eq!((When::TitleChosen.shows(0.3), When::TitleBeside.shows(0.7)), (0.0, 0.0));
    }
}
