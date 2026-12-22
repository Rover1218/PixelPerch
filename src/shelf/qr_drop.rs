//! QR code matrix generation and crisp Direct2D drawing for Local Wi-Fi Drop.

use qrcodegen::{QrCode, QrCodeEcc};

use crate::config::Rgba;
use crate::layout::RectF;
use crate::ui::painter::Painter;

const WHITE: Rgba = Rgba(0xFF, 0xFF, 0xFF, 0xFF);
const BLACK: Rgba = Rgba(0x11, 0x11, 0x14, 0xFF);
/// Quiet zone in modules around the QR code.
const QUIET: usize = 3;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct QrMatrix {
    pub size: usize,
    pub dark: Vec<bool>,
}

impl QrMatrix {
    pub fn encode(text: &str) -> Result<Self, String> {
        let qr = QrCode::encode_text(text, QrCodeEcc::Medium).map_err(|e| format!("{e:?}"))?;
        let size = qr.size() as usize;
        let mut dark = Vec::with_capacity(size * size);
        for y in 0..size {
            for x in 0..size {
                dark.push(qr.get_module(x as i32, y as i32));
            }
        }
        Ok(Self { size, dark })
    }

    pub fn is_dark(&self, x: usize, y: usize) -> bool {
        x < self.size && y < self.size && self.dark[y * self.size + x]
    }
}

/// Draws a rounded white card with the QR matrix centered inside it.
pub fn draw_qr(p: &mut Painter, r: RectF, qr: &QrMatrix) {
    p.round_rect(r, 12.0, WHITE);
    if qr.size == 0 {
        return;
    }
    let total = (qr.size + QUIET * 2) as f32;
    let side = r.w.min(r.h);
    let cell = side / total;
    let ox = r.x + (r.w - side) / 2.0 + QUIET as f32 * cell;
    let oy = r.y + (r.h - side) / 2.0 + QUIET as f32 * cell;
    for y in 0..qr.size {
        for x in 0..qr.size {
            if qr.is_dark(x, y) {
                p.crisp_rect(
                    RectF {
                        x: ox + x as f32 * cell,
                        y: oy + y as f32 * cell,
                        w: cell,
                        h: cell,
                    },
                    BLACK,
                );
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encodes_valid_square_qr_matrix() {
        let m = QrMatrix::encode("http://192.168.1.10:54321/abc123/").unwrap();
        assert!(m.size >= 21 && (m.size - 21) % 4 == 0);
        assert_eq!(m.dark.len(), m.size * m.size);
        // Top-left finder pattern corner is always dark.
        assert!(m.is_dark(0, 0));
    }
}
