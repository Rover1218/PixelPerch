//! Screen OCR using Windows' built-in WinRT `Windows.Media.Ocr` engine
//! (zero external dependencies, adapted from Switchblade `src/camera/screen_ocr.blood`).

use windows::Graphics::Imaging::{BitmapPixelFormat, SoftwareBitmap};
use windows::Media::Ocr::OcrEngine;
use windows::Storage::Streams::DataWriter;
use windows::core::{Error, Result};

use super::capture::{Shot, grab};
use crate::layout::RectI;

/// Recognizes text from an in-memory top-down BGRA `Shot` using the user's Windows OCR languages.
pub fn recognize_shot(shot: &Shot) -> Result<String> {
    let w = shot.at.width();
    let h = shot.at.height();
    if w <= 0 || h <= 0 {
        return Err(Error::empty());
    }
    let writer = DataWriter::new()?;
    writer.WriteBytes(&shot.px)?;
    let buf = writer.DetachBuffer()?;
    let bitmap = SoftwareBitmap::CreateCopyFromBuffer(
        &buf,
        BitmapPixelFormat::Bgra8,
        w,
        h,
    )?;
    let engine = OcrEngine::TryCreateFromUserProfileLanguages()?;
    let result = engine.RecognizeAsync(&bitmap)?.join()?;
    let lines = result.Lines()?;
    let mut out = Vec::with_capacity(lines.Size()? as usize);
    for i in 0..lines.Size()? {
        let line = lines.GetAt(i)?;
        out.push(line.Text()?.to_string_lossy());
    }
    Ok(join_ocr_lines(&out))
}

/// Captures screen rectangle `rect` and runs Windows OCR on it.
pub fn recognize_rect(rect: RectI) -> Result<String> {
    let shot = grab(rect)?;
    recognize_shot(&shot)
}

/// Cleans and joins OCR lines, trimming trailing whitespace and skipping empty lines.
pub fn join_ocr_lines(lines: &[String]) -> String {
    lines
        .iter()
        .map(|l| l.trim())
        .filter(|l| !l.is_empty())
        .collect::<Vec<_>>()
        .join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn joins_and_trims_ocr_lines_cleanly() {
        let lines = vec!["  Hello world  ".into(), "".into(), "   ".into(), "Line 2".into()];
        assert_eq!(join_ocr_lines(&lines), "Hello world\nLine 2");
    }
}
