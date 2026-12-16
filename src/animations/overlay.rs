//! The click-through window an effect is drawn in.

use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, SIZE, WPARAM};
use windows::Win32::Graphics::Gdi::{
    AC_SRC_ALPHA, AC_SRC_OVER, BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BLENDFUNCTION, CreateCompatibleDC, CreateDIBSection,
    DIB_RGB_COLORS, DeleteDC, DeleteObject, GetDC, HBITMAP, HDC, HGDIOBJ, ReleaseDC, SelectObject,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, HWND_BOTTOM, HWND_NOTOPMOST, HWND_TOPMOST, RegisterClassExW,
    SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_SHOWWINDOW, SetWindowPos, ShowWindow, SW_HIDE, SW_SHOWNOACTIVATE, ULW_ALPHA,
    UpdateLayeredWindow, WNDCLASSEXW, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT,
    WS_POPUP,
};
use windows::core::{PCWSTR, w};

use super::genie;

const OVERLAY_CLASS: PCWSTR = w!("PixelPerchAladdin");

/// The click-through window effects are drawn in.
pub struct Overlay {
    hwnd: HWND,
    canvas: Canvas,
}

impl Overlay {
    /// Makes the overlay; the class is registered again each time (after a
    /// stop and start) harmlessly.
    pub fn new() -> Result<Overlay, String> {
        unsafe {
            let instance = GetModuleHandleW(None).map_err(|e| e.to_string())?;
            let wc = WNDCLASSEXW {
                cbSize: size_of::<WNDCLASSEXW>() as u32,
                lpfnWndProc: Some(overlay_wndproc),
                hInstance: instance.into(),
                lpszClassName: OVERLAY_CLASS,
                ..Default::default()
            };
            let _ = RegisterClassExW(&wc);
            let hwnd = CreateWindowExW(
                WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE,
                OVERLAY_CLASS,
                w!(""),
                WS_POPUP,
                0,
                0,
                1,
                1,
                None,
                None,
                Some(instance.into()),
                None,
            )
            .map_err(|e| format!("aladdin overlay: {e}"))?;
            Ok(Overlay { hwnd, canvas: Canvas::default() })
        }
    }

    /// Shows it over everything (a window going) or under the window it
    /// comes from (a restore).
    pub fn show(&mut self, behind: bool) {
        unsafe {
            let _ = ShowWindow(self.hwnd, SW_SHOWNOACTIVATE);
            if behind {
                // Under the window it comes from, or the sheet would cover it.
                let _ = SetWindowPos(self.hwnd, Some(HWND_NOTOPMOST), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
                let _ = SetWindowPos(self.hwnd, Some(HWND_BOTTOM), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW);
            } else {
                let _ = SetWindowPos(self.hwnd, Some(HWND_TOPMOST), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW);
            }
        }
    }

    /// Puts one frame on screen.
    pub fn draw(&mut self, frame: &genie::Frame) {
        self.canvas.draw(self.hwnd, frame);
    }

    /// Takes it off screen.
    pub fn hide(&mut self) {
        unsafe {
            let _ = ShowWindow(self.hwnd, SW_HIDE);
        }
    }
}

impl Drop for Overlay {
    fn drop(&mut self) {
        unsafe {
            let _ = DestroyWindow(self.hwnd);
        }
    }
}

unsafe extern "system" fn overlay_wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe { DefWindowProcW(hwnd, msg, wp, lp) }
}

/// The overlay's drawing surface, kept from frame to frame: a bitmap for
/// every frame was a good share of a big window's animation cost.
#[derive(Default)]
struct Canvas {
    screen: HDC,
    dc: HDC,
    bmp: Option<HBITMAP>,
    old: HGDIOBJ,
    bits: *mut core::ffi::c_void,
    size: (i32, i32),
}

impl Canvas {
    fn draw(&mut self, hwnd: HWND, frame: &genie::Frame) {
        let (w, h) = (frame.rect.width(), frame.rect.height());
        if w <= 0 || h <= 0 {
            return;
        }
        unsafe {
            if self.screen.is_invalid() {
                self.screen = GetDC(None);
                self.dc = CreateCompatibleDC(Some(self.screen));
            }
            if self.dc.is_invalid() {
                return;
            }
            if self.size != (w, h) {
                if let Some(bmp) = self.bmp.take() {
                    SelectObject(self.dc, self.old);
                    let _ = DeleteObject(bmp.into());
                }
                let info = BITMAPINFO {
                    bmiHeader: BITMAPINFOHEADER {
                        biSize: size_of::<BITMAPINFOHEADER>() as u32,
                        biWidth: w,
                        // From the top down.
                        biHeight: -h,
                        biPlanes: 1,
                        biBitCount: 32,
                        biCompression: BI_RGB.0,
                        ..Default::default()
                    },
                    ..Default::default()
                };
                let mut bits = std::ptr::null_mut();
                match CreateDIBSection(Some(self.dc), &info, DIB_RGB_COLORS, &mut bits, None, 0) {
                    Ok(bmp) => {
                        self.old = SelectObject(self.dc, bmp.into());
                        self.bmp = Some(bmp);
                        self.bits = bits;
                        self.size = (w, h);
                    }
                    Err(_) => return,
                }
            }
            let n = (w as usize * h as usize * 4).min(frame.px.len());
            if self.bits.is_null() || n == 0 {
                return;
            }
            std::ptr::copy_nonoverlapping(frame.px.as_ptr(), self.bits.cast::<u8>(), n);
            let dst = POINT { x: frame.rect.left, y: frame.rect.top };
            let size = SIZE { cx: w, cy: h };
            let src = POINT { x: 0, y: 0 };
            let blend = BLENDFUNCTION {
                BlendOp: AC_SRC_OVER as u8,
                BlendFlags: 0,
                SourceConstantAlpha: 255,
                AlphaFormat: AC_SRC_ALPHA as u8,
            };
            let _ = UpdateLayeredWindow(
                hwnd,
                None,
                Some(&dst as *const POINT),
                Some(&size as *const SIZE),
                Some(self.dc),
                Some(&src as *const POINT),
                COLORREF(0),
                Some(&blend as *const BLENDFUNCTION),
                ULW_ALPHA,
            );
        }
    }
}

impl Drop for Canvas {
    fn drop(&mut self) {
        unsafe {
            if let Some(bmp) = self.bmp.take() {
                SelectObject(self.dc, self.old);
                let _ = DeleteObject(bmp.into());
            }
            if !self.dc.is_invalid() {
                let _ = DeleteDC(self.dc);
            }
            if !self.screen.is_invalid() {
                ReleaseDC(None, self.screen);
            }
        }
    }
}
