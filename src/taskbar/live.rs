//! Full-size, click-through previews for a window under a dock preview.

use windows::Win32::Foundation::{COLORREF, HWND, RECT};
use windows::Win32::Graphics::Dwm::{
    DWM_THUMBNAIL_PROPERTIES, DWM_TNP_OPACITY, DWM_TNP_RECTDESTINATION,
    DWM_TNP_SOURCECLIENTAREAONLY, DWM_TNP_VISIBLE, DWMWA_EXTENDED_FRAME_BOUNDS,
    DwmGetWindowAttribute, DwmQueryThumbnailSourceSize, DwmRegisterThumbnail,
    DwmUnregisterThumbnail, DwmUpdateThumbnailProperties,
};
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromRect, MonitorFromWindow,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DestroyWindow, GetWindowPlacement, GetWindowRect, HWND_TOPMOST, IsIconic,
    LWA_ALPHA, SWP_HIDEWINDOW, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, SWP_SHOWWINDOW,
    SetLayeredWindowAttributes, SetWindowPos, WINDOW_STYLE, WINDOWPLACEMENT,
    WPF_RESTORETOMAXIMIZED, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
    WS_EX_TRANSPARENT, WS_POPUP,
};
use windows::core::{BOOL, Result, w};

use crate::layout::RectI;
use crate::log;

const DIM_ALPHA: u8 = 164;
const STATIC_BLACK_RECT: WINDOW_STYLE = WINDOW_STYLE(0x0000_0004);
const NO_MOVE_OR_SIZE: windows::Win32::UI::WindowsAndMessaging::SET_WINDOW_POS_FLAGS =
    windows::Win32::UI::WindowsAndMessaging::SET_WINDOW_POS_FLAGS(
        SWP_NOMOVE.0 | SWP_NOSIZE.0 | SWP_NOACTIVATE.0,
    );

struct WindowBounds {
    bounds: RectI,
    monitor: RectI,
    minimized: Option<MinimizedPlacement>,
}

struct MinimizedPlacement {
    normal: RectI,
    work_area: RectI,
    restore_to_maximized: bool,
}

struct Thumbnail(isize);

impl Thumbnail {
    fn new(destination: HWND, source: HWND) -> Option<Self> {
        let handle = match unsafe { DwmRegisterThumbnail(destination, source) } {
            Ok(handle) => handle,
            Err(e) => {
                log::debug(&format!("taskbar live thumbnail registration failed: {e}"));
                return None;
            }
        };
        let thumb = Self(handle);
        let size = match unsafe { DwmQueryThumbnailSourceSize(thumb.0) } {
            Ok(size) => size,
            Err(e) => {
                log::debug(&format!("taskbar live thumbnail size query failed: {e}"));
                return None;
            }
        };
        if size.cx <= 0 || size.cy <= 0 {
            log::debug(&format!(
                "taskbar live thumbnail has invalid source size: cx={}, cy={}",
                size.cx, size.cy
            ));
            return None;
        }
        Some(thumb)
    }

    fn place(&self, width: i32, height: i32) -> Result<()> {
        let props = DWM_THUMBNAIL_PROPERTIES {
            dwFlags: DWM_TNP_RECTDESTINATION
                | DWM_TNP_VISIBLE
                | DWM_TNP_OPACITY
                | DWM_TNP_SOURCECLIENTAREAONLY,
            rcDestination: RECT {
                left: 0,
                top: 0,
                right: width,
                bottom: height,
            },
            opacity: 255,
            fVisible: BOOL(1),
            fSourceClientAreaOnly: BOOL(0),
            ..Default::default()
        };
        unsafe { DwmUpdateThumbnailProperties(self.0, &props) }
    }
}

impl Drop for Thumbnail {
    fn drop(&mut self) {
        unsafe {
            let _ = DwmUnregisterThumbnail(self.0);
        }
    }
}

/// A dim layer and a live thumbnail, kept separate so the picture stays clear.
pub(super) struct LivePreview {
    backdrop: HWND,
    picture: HWND,
    thumb: Option<Thumbnail>,
    source: Option<isize>,
}

impl LivePreview {
    pub fn new() -> Result<Self> {
        let ex =
            WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW | WS_EX_TOPMOST;
        let make = || unsafe {
            CreateWindowExW(
                ex,
                w!("STATIC"),
                w!(""),
                WS_POPUP | STATIC_BLACK_RECT,
                0,
                0,
                1,
                1,
                None,
                None,
                None,
                None,
            )
        };
        let backdrop = make()?;
        if let Err(e) =
            unsafe { SetLayeredWindowAttributes(backdrop, COLORREF(0), DIM_ALPHA, LWA_ALPHA) }
        {
            unsafe {
                let _ = DestroyWindow(backdrop);
            }
            return Err(e);
        }
        let picture = match make() {
            Ok(hwnd) => hwnd,
            Err(e) => {
                unsafe {
                    let _ = DestroyWindow(backdrop);
                }
                return Err(e);
            }
        };
        if let Err(e) = unsafe { SetLayeredWindowAttributes(picture, COLORREF(0), 255, LWA_ALPHA) }
        {
            unsafe {
                let _ = DestroyWindow(picture);
                let _ = DestroyWindow(backdrop);
            }
            return Err(e);
        }
        Ok(Self {
            backdrop,
            picture,
            thumb: None,
            source: None,
        })
    }

    /// Shows `source` without changing the foreground window or taking input.
    pub fn show(&mut self, source: HWND, dock: HWND, popup: HWND) -> bool {
        let Some(window) = window_bounds(source) else {
            self.hide();
            return false;
        };
        if let Some(minimized) = &window.minimized {
            log::debug(&format!(
                "taskbar minimized live preview: normal={:?}, monitor={:?}, work_area={:?}, bounds={:?}, restore_to_maximized={}",
                minimized.normal,
                window.monitor,
                minimized.work_area,
                window.bounds,
                minimized.restore_to_maximized
            ));
        }
        let (bounds, monitor) = (window.bounds, window.monitor);
        let Some(size) = valid_size(bounds) else {
            log::debug(&format!(
                "taskbar live preview has invalid bounds: {bounds:?}"
            ));
            self.hide();
            return false;
        };

        let mut next = if self.source == Some(source.0 as isize) {
            None
        } else {
            let Some(thumb) = Thumbnail::new(self.picture, source) else {
                self.hide();
                return false;
            };
            Some(thumb)
        };
        let thumb = next
            .as_ref()
            .or(self.thumb.as_ref())
            .expect("a new thumbnail was registered");
        if let Err(e) = thumb.place(size.0, size.1) {
            log::debug(&format!("taskbar live preview failed: {e}"));
            self.hide();
            return false;
        }

        let show = SWP_SHOWWINDOW | SWP_NOACTIVATE;
        let position = unsafe {
            SetWindowPos(
                dock,
                Some(HWND_TOPMOST),
                0,
                0,
                0,
                0,
                NO_MOVE_OR_SIZE,
            )
            .and_then(|_| {
                SetWindowPos(
                    popup,
                    Some(dock),
                    0,
                    0,
                    0,
                    0,
                    NO_MOVE_OR_SIZE,
                )
            })
            .and_then(|_| {
                SetWindowPos(
                    self.picture,
                    Some(popup),
                    bounds.left,
                    bounds.top,
                    size.0,
                    size.1,
                    show,
                )
            })
            .and_then(|_| {
                SetWindowPos(
                    self.backdrop,
                    Some(self.picture),
                    monitor.left,
                    monitor.top,
                    monitor.width(),
                    monitor.height(),
                    show,
                )
            })
        };
        if let Err(e) = position {
            log::debug(&format!("taskbar live preview placement failed: {e}"));
            self.hide();
            return false;
        }
        if let Some(thumb) = next.take() {
            self.thumb = Some(thumb);
        }
        self.source = Some(source.0 as isize);
        true
    }

    pub fn shows(&self, source: isize) -> bool {
        self.source == Some(source)
    }

    pub fn is_active(&self) -> bool {
        self.source.is_some()
    }

    pub fn hide(&mut self) {
        self.source = None;
        self.thumb = None;
        let hide = SWP_HIDEWINDOW | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE;
        for hwnd in [self.backdrop, self.picture] {
            if let Err(e) = unsafe { SetWindowPos(hwnd, None, 0, 0, 0, 0, hide) } {
                log::debug(&format!("taskbar live preview hide failed: {e}"));
            }
        }
    }
}

impl Drop for LivePreview {
    fn drop(&mut self) {
        self.hide();
        unsafe {
            let _ = DestroyWindow(self.picture);
            let _ = DestroyWindow(self.backdrop);
        }
    }
}

/// The window frame and its monitor, both in screen pixels.
fn window_bounds(hwnd: HWND) -> Option<WindowBounds> {
    let iconic = unsafe { IsIconic(hwnd) }.as_bool();
    let placement = if iconic {
        let mut placement = WINDOWPLACEMENT {
            length: size_of::<WINDOWPLACEMENT>() as u32,
            ..Default::default()
        };
        if let Err(e) = unsafe { GetWindowPlacement(hwnd, &mut placement) } {
            log::debug(&format!("taskbar live window placement failed: {e}"));
            return None;
        }
        Some(placement)
    } else {
        None
    };
    let monitor = unsafe {
        match placement.as_ref() {
            Some(placement) => {
                MonitorFromRect(&placement.rcNormalPosition, MONITOR_DEFAULTTONEAREST)
            }
            None => MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST),
        }
    };
    let mut info = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    if monitor.is_invalid() {
        log::debug("taskbar live preview could not find the window monitor");
        return None;
    }
    if !unsafe { GetMonitorInfoW(monitor, &mut info) }.as_bool() {
        log::debug("taskbar live preview could not read monitor information");
        return None;
    }
    let screen = rect(info.rcMonitor);
    let minimized = placement.map(|placement| MinimizedPlacement {
        normal: rect(placement.rcNormalPosition),
        work_area: rect(info.rcWork),
        restore_to_maximized: placement.flags.contains(WPF_RESTORETOMAXIMIZED),
    });
    let bounds = if let Some(minimized) = &minimized {
        minimized_bounds(
            minimized.normal,
            screen,
            minimized.work_area,
            minimized.restore_to_maximized,
        )
    } else {
        let mut frame = RECT::default();
        if unsafe {
            DwmGetWindowAttribute(
                hwnd,
                DWMWA_EXTENDED_FRAME_BOUNDS,
                (&mut frame as *mut RECT).cast(),
                size_of::<RECT>() as u32,
            )
        }
        .is_ok()
        {
            rect(frame)
        } else {
            let mut fallback = RECT::default();
            unsafe { GetWindowRect(hwnd, &mut fallback) }.ok()?;
            rect(fallback)
        }
    };
    Some(WindowBounds {
        bounds,
        monitor: screen,
        minimized,
    })
}

fn rect(r: RECT) -> RectI {
    RectI {
        left: r.left,
        top: r.top,
        right: r.right,
        bottom: r.bottom,
    }
}

fn valid_size(r: RectI) -> Option<(i32, i32)> {
    let (width, height) = (r.right.checked_sub(r.left)?, r.bottom.checked_sub(r.top)?);
    (width > 0 && height > 0).then_some((width, height))
}

fn minimized_bounds(
    normal: RectI,
    monitor: RectI,
    work_area: RectI,
    restore_to_maximized: bool,
) -> RectI {
    if restore_to_maximized {
        return work_area;
    }
    let dx = work_area.left.saturating_sub(monitor.left);
    let dy = work_area.top.saturating_sub(monitor.top);
    RectI {
        left: normal.left.saturating_add(dx),
        top: normal.top.saturating_add(dy),
        right: normal.right.saturating_add(dx),
        bottom: normal.bottom.saturating_add(dy),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_left_monitor_offsets_only_its_top_taskbar() {
        assert_eq!(
            minimized_bounds(
                RectI { left: -1820, top: 100, right: -820, bottom: 900 },
                RectI { left: -1920, top: 0, right: 0, bottom: 1080 },
                RectI { left: -1920, top: 40, right: 0, bottom: 1080 },
                false,
            ),
            RectI { left: -1820, top: 140, right: -820, bottom: 940 }
        );
    }

    #[test]
    fn a_right_monitor_does_not_add_a_bottom_taskbar_offset() {
        assert_eq!(
            minimized_bounds(
                RectI { left: 2020, top: 100, right: 3020, bottom: 900 },
                RectI { left: 1920, top: 0, right: 3840, bottom: 1080 },
                RectI { left: 1920, top: 0, right: 3840, bottom: 1040 },
                false,
            ),
            RectI { left: 2020, top: 100, right: 3020, bottom: 900 }
        );
    }

    #[test]
    fn minimized_window_restores_to_the_work_area_when_maximized() {
        let monitor = RectI { left: -1920, top: 0, right: 0, bottom: 1080 };
        let work_area = RectI { left: -1920, top: 40, right: -100, bottom: 1040 };

        assert_eq!(
            minimized_bounds(RectI::default(), monitor, work_area, true),
            work_area
        );
    }

    #[test]
    fn live_preview_requires_positive_representable_dimensions() {
        assert_eq!(valid_size(RectI { left: -10, top: 5, right: 20, bottom: 15 }), Some((30, 10)));
        assert_eq!(valid_size(RectI { left: 20, top: 5, right: 10, bottom: 15 }), None);
        assert_eq!(valid_size(RectI { left: i32::MIN, top: 0, right: i32::MAX, bottom: 1 }), None);
    }
}
