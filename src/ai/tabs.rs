//! Goes to a website's tab that is open already, in front or not, instead of
//! opening another. Browsers show their tabs and address bar to Windows' UI
//! Automation, as screen readers use it. Read only on a click, never kept or
//! logged.

use std::time::Duration;

use windows::Win32::Foundation::HWND;
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance};
use windows::Win32::System::Variant::VARIANT;
use windows::Win32::UI::Accessibility::{
    CUIAutomation8, IUIAutomation2, IUIAutomationCacheRequest, IUIAutomationCondition, IUIAutomationElement,
    IUIAutomationSelectionItemPattern, IUIAutomationValuePattern, TreeScope_Descendants, UIA_ClassNamePropertyId,
    UIA_ControlTypePropertyId, UIA_EditControlTypeId, UIA_NamePropertyId, UIA_SelectionItemPatternId,
    UIA_TabItemControlTypeId, UIA_ValuePatternId,
};
use windows::core::Result;

use super::{has_word, is_site};
use crate::controls::system;
use crate::search::running::launch_in_background;
use crate::taskbar::tasks::{TaskWindow, is_web_app};
use crate::taskbar::winwatch;

const BROWSERS: [&str; 10] = [
    "chrome.exe", "msedge.exe", "firefox.exe", "brave.exe", "opera.exe", "vivaldi.exe", "arc.exe", "zen.exe", "chromium.exe",
    "librewolf.exe",
];

/// A browser that hangs holds up the click no longer than this per question.
const ANSWER_MS: u32 = 2000;

/// How long the address bar gets to follow a tab that was switched to.
const SETTLE_STEPS: usize = 10;
const SETTLE_STEP: Duration = Duration::from_millis(30);

/// Whether the address bar's text is a page of the site at `url`. Browsers
/// leave out "https://" and some "www.".
fn on_site(address: &str, url: &str) -> bool {
    fn bare(s: &str) -> &str {
        let s = s.split_once("://").map_or(s, |(_, rest)| rest);
        let s = s.split(['?', '#']).next().unwrap_or_default();
        s.strip_prefix("www.").unwrap_or(s).trim_end_matches('/')
    }
    let address = address.trim();
    if address.contains("://") && !is_site(address) {
        return false;
    }
    let (page, site) = (bare(address).to_ascii_lowercase(), bare(url).to_ascii_lowercase());
    !site.is_empty() && page.strip_prefix(&site).is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
}

/// Whether a tab is the browser's own ("Tab", "EdgeTab", "BraveTab", Firefox'
/// "tabbrowser-tab"), not one drawn inside a page.
fn is_browser_tab(class: &str) -> bool {
    class.ends_with("Tab") || class.contains("tabbrowser-tab")
}

struct Reader {
    automation: IUIAutomation2,
    edits: IUIAutomationCondition,
    tabs: IUIAutomationCondition,
    /// Names and classes come with the list, not one question for each tab.
    cache: IUIAutomationCacheRequest,
}

impl Reader {
    fn new() -> Result<Reader> {
        unsafe {
            let automation: IUIAutomation2 = CoCreateInstance(&CUIAutomation8, None, CLSCTX_INPROC_SERVER)?;
            automation.SetConnectionTimeout(ANSWER_MS)?;
            automation.SetTransactionTimeout(ANSWER_MS)?;
            let edits = automation.CreatePropertyCondition(UIA_ControlTypePropertyId, &VARIANT::from(UIA_EditControlTypeId.0))?;
            let tabs = automation.CreatePropertyCondition(UIA_ControlTypePropertyId, &VARIANT::from(UIA_TabItemControlTypeId.0))?;
            let cache = automation.CreateCacheRequest()?;
            cache.AddProperty(UIA_NamePropertyId)?;
            cache.AddProperty(UIA_ClassNamePropertyId)?;
            Ok(Reader { automation, edits, tabs, cache })
        }
    }

    fn window(&self, hwnd: isize) -> Result<IUIAutomationElement> {
        unsafe { self.automation.ElementFromHandle(HWND(hwnd as *mut _)) }
    }

    /// Whether the tab in front shows the site. The address bar is the first
    /// box in a browser's window.
    fn shows(&self, window: &IUIAutomationElement, url: &str) -> bool {
        let address = || -> Result<String> {
            unsafe {
                let bar = window.FindFirst(TreeScope_Descendants, &self.edits)?;
                let value: IUIAutomationValuePattern = bar.GetCurrentPatternAs(UIA_ValuePatternId)?;
                Ok(String::from_utf16_lossy(&value.CurrentValue()?))
            }
        };
        address().is_ok_and(|a| on_site(&a, url))
    }

    /// Switches to the window's tab with the site. Only a tab's title can be
    /// read before it is in front, so its address is checked then, and one
    /// that only mentions the name ("claude - Google Search") is left again.
    fn switch(&self, window: &IUIAutomationElement, name: &str, url: &str) -> Result<bool> {
        unsafe {
            let list = window.FindAllBuildCache(TreeScope_Descendants, &self.tabs, &self.cache)?;
            let mut front: Option<IUIAutomationSelectionItemPattern> = None;
            let mut named = Vec::new();
            for i in 0..list.Length()? {
                let tab = list.GetElement(i)?;
                if !is_browser_tab(&String::from_utf16_lossy(&tab.CachedClassName()?)) {
                    continue;
                }
                let item: IUIAutomationSelectionItemPattern = tab.GetCurrentPatternAs(UIA_SelectionItemPatternId)?;
                if item.CurrentIsSelected()?.as_bool() {
                    front = Some(item);
                } else if has_word(&String::from_utf16_lossy(&tab.CachedName()?), name) {
                    named.push(item);
                }
            }
            for item in &named {
                if item.Select().is_err() {
                    continue;
                }
                for _ in 0..SETTLE_STEPS {
                    if self.shows(window, url) {
                        return Ok(true);
                    }
                    std::thread::sleep(SETTLE_STEP);
                }
            }
            if let Some(front) = front.filter(|_| !named.is_empty()) {
                front.Select()?;
            }
            Ok(false)
        }
    }
}

/// Whether a window is a browser's with tabs. A website installed as an app
/// has none.
fn has_tabs(w: &TaskWindow) -> bool {
    let file = w.exe.rsplit('\\').next().unwrap_or_default();
    BROWSERS.iter().any(|b| b.eq_ignore_ascii_case(file)) && !w.aumid.as_deref().is_some_and(is_web_app)
}

/// Goes to the open tab of a website, or opens it in a new one. On a thread
/// of its own: browsers may answer slowly.
pub fn open(name: &str, url: &str) {
    let (name, url) = (name.to_string(), url.to_string());
    launch_in_background(move || {
        let windows = winwatch::enum_tasks();
        let browsers: Vec<&TaskWindow> = windows.iter().filter(|w| has_tabs(w)).collect();
        if !go_to(&browsers, &name, &url) {
            system::open(&url);
        }
    });
}

/// Brings the tab that shows `url` forward. False when no browser has one.
fn go_to(browsers: &[&TaskWindow], name: &str, url: &str) -> bool {
    if browsers.is_empty() {
        return false;
    }
    let reader = match Reader::new() {
        Ok(reader) => reader,
        Err(e) => {
            crate::log::debug(&format!("ai: open tabs can't be read: {e}"));
            return false;
        }
    };
    // A window that can't be read (closed meanwhile, an administrator's) is skipped.
    let open: Vec<_> = browsers.iter().filter_map(|w| Some((w.hwnd, reader.window(w.hwnd).ok()?))).collect();
    // All tabs in front first: that switches nothing.
    let found = open
        .iter()
        .find(|(_, window)| reader.shows(window, url))
        .or_else(|| open.iter().find(|(_, window)| reader.switch(window, name, url).unwrap_or(false)));
    if let Some((hwnd, _)) = found {
        winwatch::activate(*hwnd);
    }
    found.is_some()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn any_page_of_the_site_counts_however_the_browser_writes_it() {
        for address in ["claude.ai", "claude.ai/chat/1", "https://claude.ai/new?q=1", "www.claude.ai/", "Claude.ai#top"] {
            assert!(on_site(address, "https://claude.ai/"), "{address}");
        }
        assert!(on_site("perplexity.ai/search", "https://www.perplexity.ai/"));
    }

    #[test]
    fn pages_that_only_mention_the_site_do_not_count() {
        for address in ["", "claude", "google.com/search?q=claude.ai", "claude.ai.example.com", "notclaude.ai", "docs.claude.ai", "edge://claude.ai"] {
            assert!(!on_site(address, "https://claude.ai/"), "{address}");
        }
    }

    #[test]
    fn a_site_in_a_folder_is_not_the_whole_host() {
        let chat = "https://huggingface.co/chat/";
        assert!(on_site("huggingface.co/chat", chat));
        assert!(on_site("huggingface.co/chat/conversation/1", chat));
        assert!(!on_site("huggingface.co/models", chat));
        assert!(!on_site("huggingface.co/chatty", chat));
    }

    #[test]
    fn only_browser_windows_with_tabs_are_looked_at() {
        let win = |exe: &str, aumid: &str| TaskWindow { hwnd: 1, title: "Claude".into(), aumid: Some(aumid.into()), exe: exe.into() };
        assert!(has_tabs(&win(r"C:\Apps\Chrome.exe", "Chrome")));
        assert!(!has_tabs(&win(r"C:\Apps\chrome.exe", "Chrome._crx_abc")), "a website installed as an app");
        assert!(!has_tabs(&win(r"C:\Apps\claude.exe", "Claude")));
    }

    #[test]
    fn a_name_counts_only_as_a_whole_word() {
        assert!(has_word("Trip plan - Claude", "Claude"));
        assert!(!has_word("Poetry Guide", "Poe"));
        assert!(!has_word("Anything", ""));
    }

    #[test]
    fn tabs_inside_a_page_are_left_alone() {
        for class in ["Tab", "EdgeTab", "BraveTab", "tabbrowser-tab"] {
            assert!(is_browser_tab(class), "{class}");
        }
        for class in ["", "nav-tab active", "TabStrip"] {
            assert!(!is_browser_tab(class), "{class}");
        }
    }
}
