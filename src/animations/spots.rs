//! Where an app's button is on screen, so the genie knows where to go.
//!
//! The dock publishes its buttons by window handle; Windows' taskbar has no
//! such map, so its buttons are found through UI Automation and matched by
//! app id (its AutomationId is "Appid: <app id or program>"), then by title.

use std::collections::HashMap;
use std::sync::Mutex;

use windows::Win32::Foundation::HWND;
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx};
use windows::Win32::UI::Accessibility::{CUIAutomation, IUIAutomation, TreeScope_Descendants};
use windows::Win32::UI::WindowsAndMessaging::{FindWindowExW, FindWindowW};
use windows::core::w;

use crate::layout::RectI;

/// The dock's buttons: window handle -> where its button is (physical px).
static DOCK: Mutex<Option<HashMap<isize, RectI>>> = Mutex::new(None);

/// Replaces the dock's buttons; an empty map forgets them.
pub fn set_dock(spots: HashMap<isize, RectI>) {
    *DOCK.lock().unwrap_or_else(|e| e.into_inner()) = (!spots.is_empty()).then_some(spots);
}

/// Forgets the dock's buttons (it is going away).
pub fn clear_dock() {
    set_dock(HashMap::new());
}

/// The dock's button for \`hwnd\`, if it shows one.
pub fn dock_of(hwnd: isize) -> Option<RectI> {
    let dock = DOCK.lock().unwrap_or_else(|e| e.into_inner());
    dock.as_ref()?.get(&hwnd).copied()
}

/// What an app is, as Windows' taskbar names it.
#[derive(Clone, Default)]
pub struct AppKey {
    pub aumid: Option<String>,
    pub exe: Option<String>,
    pub title: String,
}

impl AppKey {
    /// The window's app, read while it is still there.
    pub fn of(hwnd: isize) -> AppKey {
        crate::taskbar::winwatch::describe(HWND(hwnd as *mut _))
            .map(|w| AppKey { aumid: w.aumid, exe: Some(w.exe).filter(|e| !e.is_empty()), title: w.title })
            .unwrap_or_default()
    }

    fn ids(&self) -> Vec<&str> {
        self.aumid.iter().chain(self.exe.iter()).map(String::as_str).collect()
    }
}

/// A button of Windows' taskbar, as UI Automation shows it.
#[derive(Clone, Debug, PartialEq)]
struct Button {
    id: String,
    name: String,
    rect: RectI,
}

/// The icon inside a button: what the sheet lands on, centered in it.
pub fn icon_rect(button: RectI) -> RectI {
    let side = ((button.width().min(button.height())) as f32 * 0.58).round().max(8.0) as i32;
    let cx = (button.left + button.right) / 2;
    let cy = (button.top + button.bottom) / 2;
    RectI { left: cx - side / 2, top: cy - side / 2, right: cx - side / 2 + side, bottom: cy - side / 2 + side }
}

/// The best of \`buttons\` for \`app\`, nearest \`near\` first among equals.
fn pick(buttons: &[Button], app: &AppKey, near: RectI) -> Option<RectI> {
    let ids = app.ids();
    let named = |b: &Button| {
        let Some(id) = b.id.strip_prefix("Appid: ") else { return 0 };
        if ids.iter().any(|a| id.eq_ignore_ascii_case(a)) {
            return 3;
        }
        let title = app.title.trim().to_lowercase();
        let name = b.name.to_lowercase();
        let short = title.chars().take(12).collect::<String>();
        if title.chars().count() >= 8 && (name.starts_with(&short) || title.starts_with(&name.trim_end_matches(|c: char| !c.is_alphanumeric()))) {
            return 2;
        }
        let stem = app
            .exe
            .as_deref()
            .and_then(|e| std::path::Path::new(e).file_stem())
            .map(|s| s.to_string_lossy().to_lowercase())
            .unwrap_or_default();
        if stem.chars().count() >= 4 && name.contains(&stem) {
            // A button named after the program ("ytm-rs anclado") over one
            // that only mentions it ("Google Chrome - Brave").
            return if name.starts_with(&stem) { 2 } else { 1 };
        }
        0
    };
    let (cx, cy) = ((near.left + near.right) as f64 / 2.0, (near.top + near.bottom) as f64 / 2.0);
    buttons
        .iter()
        .map(|b| {
            let (bx, by) = ((b.rect.left + b.rect.right) as f64 / 2.0, (b.rect.top + b.rect.bottom) as f64 / 2.0);
            (named(b), ((bx - cx).powi(2) + (by - cy).powi(2)).sqrt(), b.rect)
        })
        .filter(|(kind, _, _)| *kind > 0)
        .max_by(|a, b| a.0.cmp(&b.0).then(b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal)))
        .map(|(_, _, rect)| rect)
}

thread_local! {
    /// UI Automation, made on first use (threads that never aim at Windows'
    /// taskbar never pay for it).
    static AUTOMATION: std::cell::RefCell<Option<IUIAutomation>> = const { std::cell::RefCell::new(None) };
}

fn automation() -> Option<IUIAutomation> {
    AUTOMATION.with(|slot| {
        let mut slot = slot.borrow_mut();
        if slot.is_none() {
            unsafe {
                let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
                if let Ok(a) = CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER) {
                    *slot = Some(a);
                }
            }
        }
        slot.clone()
    })
}

/// Windows' taskbars: the main one and one per other monitor.
fn taskbar_windows() -> Vec<HWND> {
    let mut bars = Vec::new();
    unsafe {
        if let Ok(h) = FindWindowW(w!("Shell_TrayWnd"), None)
            && !h.is_invalid()
        {
            bars.push(h);
        }
        let mut last: Option<HWND> = None;
        while let Ok(h) = FindWindowExW(None, last, w!("Shell_SecondaryTrayWnd"), None) {
            if h.is_invalid() {
                break;
            }
            bars.push(h);
            last = Some(h);
        }
    }
    bars
}

/// Every app button on Windows' taskbars, with where it is.
fn taskbar_buttons() -> Vec<Button> {
    let Some(automation) = automation() else { return Vec::new() };
    let mut out = Vec::new();
    for bar in taskbar_windows() {
        let Ok(root) = (unsafe { automation.ElementFromHandle(bar) }) else { continue };
        let Ok(everything) = (unsafe { automation.CreateTrueCondition() }) else { continue };
        let Ok(elements) = (unsafe { root.FindAll(TreeScope_Descendants, &everything) }) else { continue };
        let count = unsafe { elements.Length() }.unwrap_or(0);
        for i in 0..count {
            let Ok(element) = (unsafe { elements.GetElement(i) }) else { continue };
            let Ok(id) = (unsafe { element.CurrentAutomationId() }) else { continue };
            let id = String::from_utf16_lossy(&id);
            if !id.starts_with("Appid: ") {
                continue;
            }
            let Ok(rect) = (unsafe { element.CurrentBoundingRectangle() }) else { continue };
            if rect.right <= rect.left || rect.bottom <= rect.top {
                continue;
            }
            let name = unsafe { element.CurrentName() }.map(|n| String::from_utf16_lossy(&n)).unwrap_or_default();
            out.push(Button { id, name, rect: RectI { left: rect.left, top: rect.top, right: rect.right, bottom: rect.bottom } });
        }
    }
    out
}

/// The button of \`app\` on Windows' taskbar, if it shows one. Called off the
/// UI thread (it talks to Explorer); the first call pays for UI Automation.
pub fn taskbar_of(near: RectI, app: &AppKey) -> Option<RectI> {
    let buttons = taskbar_buttons();
    pick(&buttons, app, near)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn button(id: &str, name: &str, left: i32, top: i32) -> Button {
        Button { id: format!("Appid: {id}"), name: name.into(), rect: RectI { left, top, right: left + 44, bottom: top + 48 } }
    }

    fn key(aumid: Option<&str>, exe: Option<&str>, title: &str) -> AppKey {
        AppKey { aumid: aumid.map(String::from), exe: exe.map(String::from), title: title.into() }
    }

    #[test]
    fn the_dock_map_round_trips() {
        clear_dock();
        assert_eq!(dock_of(7), None);
        let rect = RectI { left: 10, top: 20, right: 54, bottom: 68 };
        set_dock(HashMap::from([(7, rect)]));
        assert_eq!(dock_of(7), Some(rect));
        assert_eq!(dock_of(8), None);
        clear_dock();
        assert_eq!(dock_of(7), None);
    }

    #[test]
    fn the_icon_sits_inside_its_button() {
        let b = RectI { left: 1000, top: 1032, right: 1044, bottom: 1080 };
        let icon = icon_rect(b);
        assert!(icon.left >= b.left && icon.right <= b.right && icon.top >= b.top && icon.bottom <= b.bottom);
        assert!(icon.width() >= 8 && icon.width() == icon.height());
        assert_eq!((icon.left + icon.right) / 2, (b.left + b.right) / 2);
        assert_eq!((icon.top + icon.bottom) / 2, (b.top + b.bottom) / 2);
    }

    #[test]
    fn a_button_is_found_by_app_id_first() {
        let near = RectI { left: 0, top: 0, right: 1920, bottom: 1080 };
        let buttons = [
            button("Chrome", "Google Chrome anclado", 100, 1032),
            button("Brave", "Brave Browser anclado", 200, 1032),
            button("D:\\apps\\ytm-rs.exe", "ytm-rs anclado", 300, 1032),
        ];
        // By user model id.
        assert_eq!(pick(&buttons, &key(Some("Brave"), None, ""), near), Some(buttons[1].rect));
        // By program, whatever the case.
        assert_eq!(pick(&buttons, &key(None, Some("d:\\APPS\\YTM-RS.EXE"), ""), near), Some(buttons[2].rect));
    }

    #[test]
    fn the_nearest_button_wins_on_several_screens() {
        let left = button("Chrome", "Google Chrome", 10, 1032);
        let right = button("Chrome", "Google Chrome", 1930, 1032);
        let buttons = [left.clone(), right.clone()];
        let app = key(Some("Chrome"), None, "");
        assert_eq!(pick(&buttons, &app, RectI { left: 0, top: 0, right: 100, bottom: 100 }), Some(left.rect));
        assert_eq!(pick(&buttons, &app, RectI { left: 1800, top: 0, right: 1920, bottom: 100 }), Some(right.rect));
    }

    #[test]
    fn a_button_without_a_matching_id_is_found_by_its_title() {
        let near = RectI { left: 500, top: 300, right: 900, bottom: 700 };
        let buttons = [
            button("Some.Pin", "Brave Browser anclado", 100, 1032),
            button("Brave.UserData.Profile1", "Google Chrome Kuro - Brave - 1 ventana de ejecución anclado", 200, 1032),
        ];
        let app = key(Some("Brave"), None, "Google Chrome Kuro - Brave");
        assert_eq!(pick(&buttons, &app, near), Some(buttons[1].rect));
    }

    #[test]
    fn a_button_is_found_by_its_program_when_nothing_else_matches() {
        let near = RectI { left: 0, top: 0, right: 100, bottom: 100 };
        let buttons = [button("Other", "Other app", 100, 1032), button("Pin", "ytm-rs anclado", 200, 1032)];
        assert_eq!(pick(&buttons, &key(None, Some("C:\\apps\\ytm-rs.exe"), ""), near), Some(buttons[1].rect));
    }

    #[test]
    fn nothing_is_picked_without_a_match() {
        let near = RectI { left: 0, top: 0, right: 100, bottom: 100 };
        let buttons = [button("Chrome", "Google Chrome", 100, 1032)];
        assert_eq!(pick(&buttons, &key(None, Some("C:\\apps\\unknown.exe"), ""), near), None);
        assert_eq!(pick(&[], &key(Some("Chrome"), None, ""), near), None);
    }
}
