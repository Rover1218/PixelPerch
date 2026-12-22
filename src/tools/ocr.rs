//! Offline text recognition using Windows' built-in `Windows.Media.Ocr`.
//! Includes a smart preprocessing pipeline (dark-mode auto-invert, bilinear
//! upscale for small crops, and white quiet-zone padding) so small dark-mode
//! captures are read accurately. Runs on a worker thread so the UI never blocks.

use windows::Graphics::Imaging::{BitmapPixelFormat, SoftwareBitmap};
use windows::Media::Ocr::OcrEngine;
use windows::Storage::Streams::DataWriter;
use windows::core::Result;

use super::News;
use super::capture::Shot;
use crate::events::{AppEvent, EventSender};
use crate::net;

/// Quiet-zone border (white pixels) added on every side of the preprocessed image.
const PAD_PX: usize = 32;
/// Never exceed this dimension so `OcrEngine::MaxImageDimension` is respected.
const MAX_DIM: usize = 2600;

/// Joins OCR lines into clean text separated by CRLF.
pub fn format_lines<I, S>(lines: I) -> String
where
    I: IntoIterator<Item = S>,
    S: AsRef<str>,
{
    lines
        .into_iter()
        .map(|l| l.as_ref().trim().to_string())
        .filter(|l| !l.is_empty())
        .collect::<Vec<_>>()
        .join("\r\n")
}

/// Short single-line snippet for notification popups.
pub fn preview(text: &str, max_chars: usize) -> String {
    let flat = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if flat.chars().count() <= max_chars {
        return flat;
    }
    let head: String = flat.chars().take(max_chars.saturating_sub(1)).collect();
    format!("{head}…")
}

/// Returns `true` when the average luminance of BGRA pixels is dark (`< 128`).
pub fn is_dark(px: &[u8]) -> bool {
    let mut sum = 0u64;
    let mut count = 0u64;
    for p in px.chunks_exact(4) {
        let luma = (299 * u64::from(p[2]) + 587 * u64::from(p[1]) + 114 * u64::from(p[0])) / 1000;
        sum += luma;
        count += 1;
    }
    count > 0 && (sum / count) < 128
}

/// Chooses an integer upscale factor for small crops while staying within `MAX_DIM`.
pub fn scale_factor(w: usize, h: usize) -> usize {
    let want = if h < 100 {
        3
    } else if h < 220 || w < 600 {
        2
    } else {
        1
    };
    let max_w = MAX_DIM.saturating_sub(PAD_PX * 2) / w.max(1);
    let max_h = MAX_DIM.saturating_sub(PAD_PX * 2) / h.max(1);
    want.min(max_w).min(max_h).max(1)
}

/// Bilinear upscale + optional dark-mode invert/contrast stretch + white padding.
pub fn preprocess(w: usize, h: usize, px: &[u8], invert_if_dark: bool) -> (usize, usize, Vec<u8>) {
    let scale = scale_factor(w, h);
    let uw = (w * scale).max(1);
    let uh = (h * scale).max(1);
    let out_w = uw + PAD_PX * 2;
    let out_h = uh + PAD_PX * 2;
    let dark = invert_if_dark && is_dark(px);

    // Fill with solid white BGRA (quiet zone).
    let mut out = vec![0xFFu8; out_w * out_h * 4];

    let sample = |sx: usize, sy: usize, c: usize| -> f32 {
        let idx = (sy.min(h - 1) * w + sx.min(w - 1)) * 4 + c;
        let v = px.get(idx).copied().unwrap_or(0xFF) as f32;
        if dark { 255.0 - v } else { v }
    };

    for oy in 0..uh {
        let fy = if scale == 1 { oy as f32 } else { (oy as f32 + 0.5) / scale as f32 - 0.5 }.clamp(0.0, (h - 1) as f32);
        let y0 = fy.floor() as usize;
        let y1 = (y0 + 1).min(h - 1);
        let ty = fy - y0 as f32;

        for ox in 0..uw {
            let fx = if scale == 1 { ox as f32 } else { (ox as f32 + 0.5) / scale as f32 - 0.5 }.clamp(0.0, (w - 1) as f32);
            let x0 = fx.floor() as usize;
            let x1 = (x0 + 1).min(w - 1);
            let tx = fx - x0 as f32;

            let dst = ((oy + PAD_PX) * out_w + (ox + PAD_PX)) * 4;
            for c in 0..3 {
                let top = sample(x0, y0, c) * (1.0 - tx) + sample(x1, y0, c) * tx;
                let bot = sample(x0, y1, c) * (1.0 - tx) + sample(x1, y1, c) * tx;
                let mut v = top * (1.0 - ty) + bot * ty;
                if dark {
                    // Slight contrast stretch so inverted anti-aliased text stays crisp.
                    v = (v - 128.0) * 1.25 + 128.0;
                }
                out[dst + c] = v.round().clamp(0.0, 255.0) as u8;
            }
            out[dst + 3] = 0xFF;
        }
    }
    (out_w, out_h, out)
}

fn create_engine() -> Result<OcrEngine> {
    match OcrEngine::TryCreateFromUserProfileLanguages() {
        Ok(e) => Ok(e),
        Err(_) => {
            let langs = OcrEngine::AvailableRecognizerLanguages()?;
            if langs.Size()? == 0 {
                return Err(windows::core::Error::from_hresult(windows::core::HRESULT(0x80070490u32 as i32)));
            }
            OcrEngine::TryCreateFromLanguage(&langs.GetAt(0)?)
        }
    }
}

fn run_engine(engine: &OcrEngine, w: usize, h: usize, px: &[u8]) -> Result<String> {
    let writer = DataWriter::new()?;
    writer.WriteBytes(px)?;
    let buffer = writer.DetachBuffer()?;
    let bitmap = SoftwareBitmap::CreateCopyFromBuffer(&buffer, BitmapPixelFormat::Bgra8, w as i32, h as i32)?;
    let res = engine.RecognizeAsync(&bitmap)?.join()?;
    let lines = res.Lines()?;
    let count = lines.Size()?;
    let mut out = Vec::with_capacity(count as usize);
    for i in 0..count {
        out.push(lines.GetAt(i)?.Text()?.to_string_lossy());
    }
    Ok(format_lines(out))
}

fn recognize_sync(shot: &Shot) -> Result<String> {
    let (w, h) = (shot.at.width(), shot.at.height());
    if w <= 0 || h <= 0 {
        return Ok(String::new());
    }
    let engine = create_engine()?;
    let (pw, ph, ppx) = preprocess(w as usize, h as usize, &shot.px, true);
    let primary = run_engine(&engine, pw, ph, &ppx)?;
    if !primary.is_empty() {
        return Ok(primary);
    }
    // Fallback: if the dark-mode pass returned nothing, retry without inversion.
    if is_dark(&shot.px) {
        let (fw, fh, fpx) = preprocess(w as usize, h as usize, &shot.px, false);
        return run_engine(&engine, fw, fh, &fpx);
    }
    Ok(primary)
}

/// Runs OCR on `shot` in the background; answers with `News::Ocr`.
pub fn recognize(shot: Shot, tx: EventSender) {
    net::spawn("ocr", move || {
        let answer = recognize_sync(&shot).map_err(|e| e.to_string());
        tx.send(AppEvent::Tool(News::Ocr(answer)));
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_and_trims_ocr_lines() {
        assert_eq!(format_lines(["  Hello world  ", "", "   ", "Second line"]), "Hello world\r\nSecond line");
        assert_eq!(format_lines(["", "  "]), "");
    }

    #[test]
    fn preview_collapses_whitespace_and_truncates() {
        assert_eq!(preview("Hello\r\n   world", 40), "Hello world");
        assert_eq!(preview("One two three four five", 10), "One two t…");
    }

    #[test]
    fn detects_dark_and_light_images() {
        let dark_px = [16, 16, 16, 255, 20, 20, 20, 255];
        let light_px = [240, 240, 240, 255, 250, 250, 250, 255];
        assert!(is_dark(&dark_px));
        assert!(!is_dark(&light_px));
    }

    #[test]
    fn scale_and_preprocess_upscale_invert_and_pad() {
        assert_eq!(scale_factor(200, 60), 3);
        assert_eq!(scale_factor(500, 150), 2);
        assert_eq!(scale_factor(1200, 800), 1);
        assert!(scale_factor(2000, 2000) == 1);

        let w = 4;
        let h = 4;
        // Solid black image should invert to white inside the padded canvas.
        let px = vec![0u8, 0, 0, 255].repeat(w * h);
        let (ow, oh, out) = preprocess(w, h, &px, true);
        assert_eq!(ow, w * 3 + PAD_PX * 2);
        assert_eq!(oh, h * 3 + PAD_PX * 2);
        assert_eq!(out.len(), ow * oh * 4);
        // Border pixel is white quiet zone.
        assert_eq!(&out[0..4], &[255, 255, 255, 255]);
        // Center pixel inverted from black to white.
        let mid = ((oh / 2) * ow + (ow / 2)) * 4;
        assert!(out[mid] >= 250 && out[mid + 1] >= 250 && out[mid + 2] >= 250);
    }
}
