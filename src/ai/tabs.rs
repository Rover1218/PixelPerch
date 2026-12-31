//! Goes to a website's tab that is open already instead of opening another.
//!
//! Browsers show their tabs and pages to Windows' UI Automation, as screen
//! readers use it. It is read only on a click, and never kept or logged.
//! Titles and the address bar only say where to look: a tab counts once its
//! page itself gives the right address. Whatever is unclear opens the link.
//!
//! The reading waits for browsers, so it has a thread of its own. Coming to the
//! front and opening the link are the UI thread's, in the order of the clicks.

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{Sender, channel};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use windows::Foundation::Uri;
use windows::Win32::Foundation::{HWND, LPARAM, TRUE};
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance};
use windows::Win32::System::Variant::VARIANT;
use windows::Win32::UI::Accessibility::{
    CUIAutomation8, IUIAutomation2, IUIAutomationCacheRequest, IUIAutomationCondition, IUIAutomationElement,
    IUIAutomationSelectionItemPattern, IUIAutomationTreeWalker, IUIAutomationValuePattern, TreeScope_Descendants, TreeScope_Subtree,
    UIA_AutomationIdPropertyId, UIA_ClassNamePropertyId, UIA_ControlTypePropertyId, UIA_DocumentControlTypeId, UIA_EditControlTypeId,
    UIA_NamePropertyId, UIA_SelectionItemIsSelectedPropertyId, UIA_SelectionItemPatternId, UIA_TabItemControlTypeId, UIA_ValuePatternId,
};
use windows::Win32::UI::WindowsAndMessaging::{EnumChildWindows, IsWindowVisible};
use windows::core::{BOOL, HSTRING, Result};

use super::{has_word, is_site, site_host};
use crate::controls::system;
use crate::events::{AppEvent, EventSender};
use crate::search::running::launch_in_background;
use crate::taskbar::tasks::{TaskWindow, is_web_app};
use crate::taskbar::winwatch;

/// Built on Chromium, whose pages give their address. Others open the link.
const BROWSERS: [&str; 7] = ["chrome.exe", "msedge.exe", "brave.exe", "opera.exe", "vivaldi.exe", "arc.exe", "chromium.exe"];

/// The window a page is drawn in, and the page in it.
const PAGE_WINDOW: &str = "Chrome_RenderWidgetHostHWND";
const PAGE_ID: &str = "RootWebArea";

/// After this the link opens, whatever a browser is still doing.
const LOOKUP: Duration = Duration::from_millis(2500);
/// No other tab is tried after this, so there is time to put things back.
const PROBING: Duration = Duration::from_millis(1500);
/// How long a browser gets for one question.
const ANSWER_MS: u32 = 700;
const STEP: Duration = Duration::from_millis(30);
/// Steps a tab gets to show its page, and a window to come to the front.
const SETTLE_STEPS: usize = 10;
const FRONT_STEPS: usize = 20;
/// Lookups at once. More than one only waits for a browser that hangs.
const MAX_LOOKUPS: usize = 3;

/// A web address in its parts, to compare.
#[derive(Clone, Debug, PartialEq)]
struct Address {
    scheme: String,
    host: String,
    port: i32,
    path: String,
    query: String,
    fragment: String,
}

impl Address {
    fn parse(url: &str) -> Option<Address> {
        if !is_site(url) {
            return None;
        }
        let uri = Uri::CreateUri(&HSTRING::from(url)).ok()?;
        let host = uri.Host().ok()?.to_string_lossy().to_ascii_lowercase();
        // A name before the host, or two readings of where the host is: made
        // to look like another site.
        if !uri.UserName().ok()?.is_empty() || !site_host(url)?.eq_ignore_ascii_case(&host) {
            return None;
        }
        Some(Address {
            scheme: uri.SchemeName().ok()?.to_string_lossy(),
            host,
            port: uri.Port().ok()?,
            path: uri.Path().ok()?.to_string_lossy().trim_end_matches('/').to_string(),
            query: uri.Query().ok()?.to_string_lossy(),
            fragment: uri.Fragment().ok()?.to_string_lossy(),
        })
    }

    /// Whether `page` belongs to the site at this address: the same place, or
    /// one below it. An address that asks for something (`?`, `#`) is only
    /// that very page.
    fn holds(&self, page: &Address) -> bool {
        let exact = !self.query.is_empty() || !self.fragment.is_empty();
        let below = page.path.strip_prefix(&self.path).is_some_and(|rest| rest.is_empty() || (!exact && rest.starts_with('/')));
        (&self.scheme, &self.host, self.port) == (&page.scheme, &page.host, page.port)
            && below
            && (self.query.is_empty() || self.query == page.query)
            && (self.fragment.is_empty() || self.fragment == page.fragment)
    }

    fn holds_url(&self, url: &str) -> bool {
        Address::parse(url).is_some_and(|page| self.holds(&page))
    }

    /// Whether the address bar may stand for this site. It leaves out
    /// "https://" and "www.", and can be typed in: a hint, never a proof.
    fn hinted_by(&self, bar: &str) -> bool {
        let bar = bar.trim();
        let full = if is_site(bar) { bar.to_string() } else { format!("{}://{bar}", self.scheme) };
        let Some(mut seen) = Address::parse(&full) else { return false };
        if self.host.strip_prefix("www.") == Some(seen.host.as_str()) {
            seen.host.clone_from(&self.host);
        }
        self.holds(&seen)
    }
}

/// What a window's page says.
#[derive(Clone, Debug)]
enum Page {
    At(String),
    /// None is shown: the window is minimised or covered.
    Hidden,
    /// More than one (a side panel, a split view), or no answer yet.
    Unclear,
}

#[derive(Debug, PartialEq)]
enum Outcome {
    /// The site's tab is in front.
    Shown,
    /// The user has gone elsewhere since: nothing more is to happen.
    Left,
    /// No tab is known to have it: the link is to be opened.
    Missing,
}

/// What the search needs from browsers, so that tests can stand in for them.
trait Browsers {
    type Tab;
    fn bar(&self, window: isize) -> Option<String>;
    fn page(&self, window: isize) -> Page;
    /// The tab in front, and the others with `name` in their title.
    fn tabs(&self, window: isize, name: &str) -> Option<(Self::Tab, Vec<Self::Tab>)>;
    fn is_selected(&self, tab: &Self::Tab) -> bool;
    /// The browser may come to the front by itself as it switches.
    fn select(&self, tab: &Self::Tab) -> bool;
    /// Asks the UI thread to bring the window forward.
    fn present(&self, window: isize) -> bool;
    /// None while the front goes from one window to another.
    fn in_front(&self, window: isize) -> Option<bool>;
    fn is_open(&self, window: isize) -> bool;
    /// Whether the click still counts: nothing newer was chosen, and in time.
    fn live(&self) -> bool;
    fn may_probe(&self) -> bool;
    fn rest(&self);
}

/// Finds the site's tab and shows it. Tabs in front come first: that switches
/// nothing.
fn go_to<B: Browsers>(b: &B, windows: &[isize], name: &str, site: &Address) -> Outcome {
    if let Some(&w) = windows.iter().find(|&&w| looks_right(b, w, site, false)) {
        return show(b, w, site);
    }
    windows.iter().find_map(|&w| probe(b, w, name, site)).unwrap_or(Outcome::Missing)
}

/// Whether the tab in front seems to have the site. A page that is shown has to
/// say so itself; one that is covered does once its window is in front. After
/// `switched` both follow a little later.
fn looks_right<B: Browsers>(b: &B, window: isize, site: &Address, switched: bool) -> bool {
    for _ in 0..SETTLE_STEPS {
        if !b.live() {
            return false;
        }
        let hinted = b.bar(window).is_some_and(|bar| site.hinted_by(&bar));
        if hinted {
            match b.page(window) {
                Page::At(url) if site.holds_url(&url) => return true,
                Page::Hidden => return true,
                Page::At(_) if !switched => return false,
                Page::At(_) | Page::Unclear => {}
            }
        } else if !switched {
            return false;
        }
        b.rest();
    }
    false
}

/// Tries the window's tabs named like the site: which page one has can be read
/// only while it is in front. The tab from before comes back, unless someone
/// has chosen another meanwhile: then all tabs are left alone. None when the
/// next window may be tried.
fn probe<B: Browsers>(b: &B, window: isize, name: &str, site: &Address) -> Option<Outcome> {
    let (front, named) = b.tabs(window, name)?;
    let (mut ours, mut shown) = (&front, None);
    for tab in &named {
        if !b.may_probe() {
            break;
        }
        if !b.live() || !b.is_selected(ours) {
            return Some(Outcome::Missing);
        }
        if !b.select(tab) {
            continue;
        }
        ours = tab;
        if looks_right(b, window, site, true) {
            if !b.is_selected(tab) {
                return Some(Outcome::Missing);
            }
            shown = Some(show(b, window, site));
            if shown != Some(Outcome::Missing) {
                return shown;
            }
        }
    }
    if !std::ptr::eq(ours, &front) {
        if !b.live() || !b.is_selected(ours) {
            return Some(Outcome::Missing);
        }
        b.select(&front);
    }
    // One window coming forward for nothing is enough.
    shown
}

/// Brings the window forward, and asks its page once more.
fn show<B: Browsers>(b: &B, window: isize, site: &Address) -> Outcome {
    if !b.live() || !b.present(window) {
        return Outcome::Missing;
    }
    let (mut came, mut waited, mut wrong) = (false, 0, 0);
    while b.live() && waited < FRONT_STEPS && wrong < SETTLE_STEPS {
        match b.in_front(window) {
            Some(true) => {
                came = true;
                match b.page(window) {
                    Page::At(url) if site.holds_url(&url) => return Outcome::Shown,
                    Page::At(_) => wrong += 1,
                    Page::Hidden | Page::Unclear => {}
                }
            }
            Some(false) if came => return if b.is_open(window) { Outcome::Left } else { Outcome::Missing },
            _ => waited += 1,
        }
        b.rest();
    }
    Outcome::Missing
}

/// One click on a website's tile.
#[derive(Debug)]
pub struct Ask {
    url: String,
    /// Its place among all windows chosen, from the moment of the click.
    turn: u64,
    until: Instant,
    /// Answered: nothing may be done for it any more.
    over: AtomicBool,
}

impl Ask {
    fn new(url: &str) -> Ask {
        Ask { url: url.into(), turn: winwatch::next_turn(), until: Instant::now() + LOOKUP, over: AtomicBool::new(false) }
    }

    fn live(&self) -> bool {
        !self.over.load(Ordering::Acquire) && Instant::now() < self.until && winwatch::is_turn(self.turn)
    }

    /// Ends it. True once at most, and only while nothing newer was chosen.
    fn take(&self) -> bool {
        !self.over.swap(true, Ordering::AcqRel) && winwatch::is_turn(self.turn)
    }
}

/// What a lookup asks of the UI thread.
#[derive(Debug)]
pub enum Step {
    Present { ask: Arc<Ask>, window: isize, done: Sender<bool> },
    /// Open the link: no tab has it.
    Open(Arc<Ask>),
}

/// Goes to the open tab of a website, or opens it in a new one.
pub fn open(name: &str, url: &str, tx: &EventSender) {
    let ask = Arc::new(Ask::new(url));
    let started = Address::parse(url).is_some_and(|site| {
        let (ask, name, tx) = (ask.clone(), name.to_string(), tx.clone());
        launch_in_background(move || {
            let (asked, to) = (ask.clone(), tx.clone());
            match look_up(&ask, move || search(asked, &name, &site, to)) {
                Outcome::Missing => tx.send(AppEvent::AiTab(Step::Open(ask))),
                Outcome::Shown | Outcome::Left => ask.over.store(true, Ordering::Release),
            }
        })
    });
    if !started {
        on_step(Step::Open(ask));
    }
}

/// On the UI thread, where clicks are too: none can come in between.
pub fn on_step(step: Step) {
    match step {
        Step::Present { ask, window, done } => {
            let _ = done.send(ask.live() && winwatch::activate_for(window, ask.turn));
        }
        Step::Open(ask) => {
            if ask.take() {
                system::open(&ask.url);
            }
        }
    }
}

/// How many lookups there are, those a browser holds up too.
static LOOKUPS: AtomicUsize = AtomicUsize::new(0);

struct Slot;

impl Slot {
    fn take() -> Option<Slot> {
        let before = LOOKUPS.fetch_add(1, Ordering::AcqRel);
        // One too many gives its place back as it is dropped.
        let slot = Slot;
        (before < MAX_LOOKUPS).then_some(slot)
    }
}

impl Drop for Slot {
    fn drop(&mut self) {
        LOOKUPS.fetch_sub(1, Ordering::AcqRel);
    }
}

/// Runs `search` on yet another thread: one that a browser holds up is left
/// behind, and does nothing more once it is let go (see `Ask::live`).
fn look_up(ask: &Arc<Ask>, search: impl FnOnce() -> Outcome + Send + 'static) -> Outcome {
    /// One at a time, or two would switch the same browser's tabs.
    static ONE: Mutex<()> = Mutex::new(());
    let Some(slot) = Slot::take() else { return Outcome::Missing };
    let (answer, answered) = channel();
    let asked = ask.clone();
    launch_in_background(move || {
        let _slot = slot;
        let _one = ONE.lock().unwrap_or_else(PoisonError::into_inner);
        if asked.live() {
            let _ = answer.send(search());
        }
    });
    // No answer in time, or none at all (`answer` is gone): not found.
    answered.recv_timeout(ask.until.saturating_duration_since(Instant::now())).unwrap_or(Outcome::Missing)
}

/// Looks through the browsers that are open.
fn search(ask: Arc<Ask>, name: &str, site: &Address, tx: EventSender) -> Outcome {
    let windows: Vec<isize> = winwatch::enum_tasks().iter().filter(|w| has_tabs(w)).map(|w| w.hwnd).collect();
    if windows.is_empty() {
        return Outcome::Missing;
    }
    match Reader::new(ask, tx) {
        Ok(reader) => go_to(&reader, &windows, name, site),
        Err(e) => {
            crate::log::debug(&format!("ai: open tabs can't be read: {e}"));
            Outcome::Missing
        }
    }
}

/// Whether a window is a browser's with tabs. A website installed as an app
/// has none.
fn has_tabs(w: &TaskWindow) -> bool {
    let file = w.exe.rsplit('\\').next().unwrap_or_default();
    BROWSERS.iter().any(|b| b.eq_ignore_ascii_case(file)) && !w.aumid.as_deref().is_some_and(is_web_app)
}

/// The real browsers.
struct Reader {
    ask: Arc<Ask>,
    tx: EventSender,
    probe_until: Instant,
    automation: IUIAutomation2,
    bar: IUIAutomationCondition,
    page: IUIAutomationCondition,
    tabs: IUIAutomationCondition,
    /// Names and so on come with the list, not one question for each tab.
    cache: IUIAutomationCacheRequest,
    /// From anything in a page up to that page.
    pages: IUIAutomationTreeWalker,
}

impl Reader {
    fn new(ask: Arc<Ask>, tx: EventSender) -> Result<Reader> {
        unsafe {
            let automation: IUIAutomation2 = CoCreateInstance(&CUIAutomation8, None, CLSCTX_INPROC_SERVER)?;
            automation.SetConnectionTimeout(ANSWER_MS)?;
            automation.SetTransactionTimeout(ANSWER_MS)?;
            let is = |property, value: VARIANT| automation.CreatePropertyCondition(property, &value);
            let bar = is(UIA_ControlTypePropertyId, VARIANT::from(UIA_EditControlTypeId.0))?;
            let document = is(UIA_ControlTypePropertyId, VARIANT::from(UIA_DocumentControlTypeId.0))?;
            let page = automation.CreateAndCondition(&document, &is(UIA_AutomationIdPropertyId, VARIANT::from(PAGE_ID))?)?;
            let tabs = is(UIA_ControlTypePropertyId, VARIANT::from(UIA_TabItemControlTypeId.0))?;
            let cache = automation.CreateCacheRequest()?;
            for property in [UIA_NamePropertyId, UIA_ClassNamePropertyId, UIA_SelectionItemIsSelectedPropertyId] {
                cache.AddProperty(property)?;
            }
            let pages = automation.CreateTreeWalker(&page)?;
            let probe_until = ask.until - (LOOKUP - PROBING);
            Ok(Reader { ask, tx, probe_until, automation, bar, page, tabs, cache, pages })
        }
    }

    fn element(&self, window: isize) -> Result<IUIAutomationElement> {
        unsafe { self.automation.ElementFromHandle(HWND(window as *mut _)) }
    }

    /// Whether something is part of a page, which can look like anything: its
    /// tabs could be named like the browser's own.
    fn in_page(&self, e: &IUIAutomationElement) -> bool {
        unsafe {
            match self.pages.GetParentElement(e).and_then(|p| p.CurrentAutomationId()) {
                // At the top it is the desktop, or nothing.
                Ok(id) => String::from_utf16_lossy(&id) == PAGE_ID,
                Err(e) => e.code().is_err(),
            }
        }
    }

    fn list_tabs(&self, window: isize, name: &str) -> Result<(Option<Tab>, Vec<Tab>)> {
        let (mut front, mut named) = (None, Vec::new());
        unsafe {
            let list = self.element(window)?.FindAllBuildCache(TreeScope_Descendants, &self.tabs, &self.cache)?;
            for i in 0..list.Length()? {
                let tab = list.GetElement(i)?;
                let selected = bool::try_from(&tab.GetCachedPropertyValue(UIA_SelectionItemIsSelectedPropertyId)?).unwrap_or(false);
                // "Tab", "EdgeTab", "BraveTab".
                let wanted = selected || has_word(&String::from_utf16_lossy(&tab.CachedName()?), name);
                if !wanted || !String::from_utf16_lossy(&tab.CachedClassName()?).ends_with("Tab") || self.in_page(&tab) {
                    continue;
                }
                let Ok(item) = tab.GetCurrentPatternAs(UIA_SelectionItemPatternId) else { continue };
                if !selected {
                    named.push(Tab(item));
                } else if front.replace(Tab(item)).is_some() {
                    // Several are marked: which one is in front isn't known.
                    return Ok((None, named));
                }
            }
        }
        Ok((front, named))
    }
}

struct Tab(IUIAutomationSelectionItemPattern);

fn value(e: &IUIAutomationElement) -> Option<String> {
    unsafe {
        let value: IUIAutomationValuePattern = e.GetCurrentPatternAs(UIA_ValuePatternId).ok()?;
        Some(String::from_utf16_lossy(&value.CurrentValue().ok()?))
    }
}

/// The windows in `window` in which a page is shown just now.
fn shown_pages(window: isize) -> Vec<isize> {
    unsafe extern "system" fn each(h: HWND, found: LPARAM) -> BOOL {
        // SAFETY: `found` is the list below, which outlives the call.
        if unsafe { IsWindowVisible(h) }.as_bool() && winwatch::class_of(h) == PAGE_WINDOW {
            unsafe { (*(found.0 as *mut Vec<isize>)).push(h.0 as isize) };
        }
        TRUE
    }
    let mut found: Vec<isize> = Vec::new();
    unsafe {
        let _ = EnumChildWindows(Some(HWND(window as *mut _)), Some(each), LPARAM(&raw mut found as isize));
    }
    found
}

impl Browsers for Reader {
    type Tab = Tab;

    /// The first box that isn't in a page. Browsers give theirs different names.
    fn bar(&self, window: isize) -> Option<String> {
        let bar = unsafe { self.element(window).ok()?.FindFirst(TreeScope_Descendants, &self.bar) }.ok()?;
        if self.in_page(&bar) { None } else { value(&bar) }
    }

    /// The first page in its window is the tab's own; those of frames are in it.
    fn page(&self, window: isize) -> Page {
        let page = match shown_pages(window)[..] {
            [] => return Page::Hidden,
            [one] => self.element(one).and_then(|e| unsafe { e.FindFirst(TreeScope_Subtree, &self.page) }),
            _ => return Page::Unclear,
        };
        page.ok().and_then(|p| value(&p)).filter(|url| !url.is_empty()).map_or(Page::Unclear, Page::At)
    }

    fn tabs(&self, window: isize, name: &str) -> Option<(Tab, Vec<Tab>)> {
        // A window that can't be read (closed meanwhile, an administrator's) is skipped.
        let (front, named) = self.list_tabs(window, name).ok()?;
        Some((front?, named))
    }

    fn is_selected(&self, tab: &Tab) -> bool {
        unsafe { tab.0.CurrentIsSelected() }.is_ok_and(|s| s.as_bool())
    }

    fn select(&self, tab: &Tab) -> bool {
        self.live() && unsafe { tab.0.Select() }.is_ok()
    }

    fn present(&self, window: isize) -> bool {
        let (done, answer) = channel();
        self.tx.send(AppEvent::AiTab(Step::Present { ask: self.ask.clone(), window, done }));
        answer.recv_timeout(self.ask.until.saturating_duration_since(Instant::now())).unwrap_or(false)
    }

    fn in_front(&self, window: isize) -> Option<bool> {
        winwatch::foreground().map(|h| h == window)
    }

    fn is_open(&self, window: isize) -> bool {
        winwatch::is_open(window)
    }

    fn live(&self) -> bool {
        self.ask.live()
    }

    fn may_probe(&self) -> bool {
        Instant::now() < self.probe_until
    }

    fn rest(&self) {
        std::thread::sleep(STEP);
    }
}

#[cfg(test)]
mod tests {
    use std::cell::{Cell, RefCell};

    use super::*;

    fn site(url: &str) -> Address {
        Address::parse(url).unwrap_or_else(|| panic!("{url}"))
    }

    #[test]
    fn any_page_of_the_site_counts() {
        for page in ["https://claude.ai", "https://claude.ai/chat/1", "https://claude.ai/new?q=1", "https://CLAUDE.ai:443/#top"] {
            assert!(site("https://claude.ai/").holds_url(page), "{page}");
        }
        assert!(site("https://WWW.Claude.ai:443/").holds_url("https://www.claude.ai/new"), "however the tile writes it");
        assert!(site("http://example.com:8080/").holds_url("http://example.com:8080/a"));
    }

    #[test]
    fn another_origin_never_counts() {
        for page in [
            "http://claude.ai/",
            "https://claude.ai:8443/",
            "https://www.claude.ai/",
            "https://docs.claude.ai/",
            "https://notclaude.ai/",
            "https://claude.ai.example.com/",
            "https://example.com/claude.ai/",
            "https://example.com/?q=https://claude.ai/",
        ] {
            assert!(!site("https://claude.ai/").holds_url(page), "{page}");
        }
        assert!(!site("https://www.claude.ai/").holds_url("https://claude.ai/"));
        assert!(!site("http://claude.ai/").holds_url("https://claude.ai/"));
    }

    #[test]
    fn addresses_made_to_mislead_are_no_addresses() {
        for page in [
            "https://claude.ai@example.com/",
            "https://claude.ai:443@example.com/",
            "https://user@claude.ai/",
            r"https://claude.ai\@example.com/",
            r"https://example.com\@claude.ai/",
            "https://claude.ai:99999/",
            "https://claude.ai:x/",
            "https:///claude.ai/",
            "https:claude.ai",
            "https://",
            "claude.ai",
            "edge://claude.ai/",
            "javascript:location='https://claude.ai/'",
            "blob:https://claude.ai/1",
            "view-source:https://claude.ai/",
            "https://cl\u{0430}ude.ai/",
            "",
        ] {
            assert_eq!(Address::parse(page), None, "{page}");
        }
    }

    #[test]
    fn a_path_counts_as_it_is_written() {
        let chat = site("https://huggingface.co/chat/");
        assert!(chat.holds_url("https://huggingface.co/chat"));
        assert!(chat.holds_url("https://huggingface.co/chat/conversation/1"));
        for page in ["models", "chatty", "Chat/", "chat%2Fx", "chat/../models"] {
            assert!(!chat.holds_url(&format!("https://huggingface.co/{page}")), "{page}");
        }
    }

    #[test]
    fn a_link_that_asks_for_something_is_only_that_page() {
        let asks = site("https://example.com/Tools?app=Chat");
        assert!(asks.holds_url("https://example.com/Tools?app=Chat"));
        for page in ["Tools", "Tools?app=chat", "Tools?app=Chat&x=1", "Tools/a?app=Chat"] {
            assert!(!asks.holds_url(&format!("https://example.com/{page}")), "{page}");
        }
        let part = site("https://example.com/#/chat");
        assert!(part.holds_url("https://example.com/#/chat"));
        assert!(!part.holds_url("https://example.com/#/mail"));
        assert!(!part.holds_url("https://example.com/"));
    }

    #[test]
    fn the_address_bar_is_read_however_a_browser_shortens_it() {
        let www = site("https://www.perplexity.ai/");
        for bar in ["perplexity.ai/search/1", " www.perplexity.ai ", "https://www.perplexity.ai/"] {
            assert!(www.hinted_by(bar), "{bar}");
        }
        for bar in ["", "perplexity", "what is perplexity.ai", "http://www.perplexity.ai/", "edge://perplexity.ai", "google.com/search?q=perplexity.ai"] {
            assert!(!www.hinted_by(bar), "{bar}");
        }
    }

    #[test]
    fn only_browser_windows_with_tabs_are_looked_at() {
        let win = |exe: &str, aumid: &str| TaskWindow { hwnd: 1, title: "Claude".into(), aumid: Some(aumid.into()), exe: exe.into() };
        assert!(has_tabs(&win(r"C:\Apps\Chrome.exe", "Chrome")));
        assert!(!has_tabs(&win(r"C:\Apps\chrome.exe", "Chrome._crx_abc")), "a website installed as an app");
        assert!(!has_tabs(&win(r"C:\Apps\claude.exe", "Claude")));
        assert!(!has_tabs(&win(r"C:\Apps\firefox.exe", "Firefox")), "its pages' addresses were never tried");
    }

    #[test]
    fn a_name_counts_only_as_a_whole_word() {
        assert!(has_word("Trip plan - Claude", "Claude"));
        assert!(!has_word("Poetry Guide", "Poe"));
        assert!(!has_word("Anything", ""));
    }

    /// What happens to a browser meanwhile, and when.
    type Meanwhile = Box<dyn Fn(&Fake, &str)>;

    /// One browser window, and what was done to it.
    struct Fake {
        /// Titles and pages. The window is number 1.
        tabs: Vec<(&'static str, &'static str)>,
        at: Cell<usize>,
        covered: Cell<bool>,
        /// Typed into the address bar.
        typed: Option<&'static str>,
        /// Questions its page leaves open before it answers.
        asleep: Cell<usize>,
        in_front: Cell<Option<bool>>,
        open: Cell<bool>,
        comes: bool,
        live: Cell<bool>,
        may_probe: Cell<bool>,
        done: RefCell<Vec<String>>,
        meanwhile: Meanwhile,
    }

    impl Fake {
        fn new(tabs: &[(&'static str, &'static str)]) -> Fake {
            Fake {
                tabs: tabs.to_vec(),
                at: Cell::new(0),
                covered: Cell::new(false),
                typed: None,
                asleep: Cell::new(0),
                in_front: Cell::new(Some(false)),
                open: Cell::new(true),
                comes: true,
                live: Cell::new(true),
                may_probe: Cell::new(true),
                done: RefCell::default(),
                meanwhile: Box::new(|_, _| {}),
            }
        }

        fn go(&self) -> Outcome {
            go_to(self, &[1], "Claude", &site("https://claude.ai/"))
        }

        fn note(&self, what: String) {
            self.done.borrow_mut().push(what.clone());
            (self.meanwhile)(self, &what);
        }

        fn did(&self) -> String {
            self.done.borrow().iter().filter(|d| *d != "rest").cloned().collect::<Vec<_>>().join(", ")
        }
    }

    impl Browsers for Fake {
        type Tab = usize;
        fn bar(&self, _: isize) -> Option<String> {
            let url = self.tabs.get(self.at.get())?.1;
            Some(self.typed.unwrap_or(url.split_once("://").map_or(url, |(_, rest)| rest)).to_string())
        }
        fn page(&self, _: isize) -> Page {
            let Some(tab) = self.tabs.get(self.at.get()) else { return Page::Unclear };
            if self.covered.get() {
                return Page::Hidden;
            }
            if self.asleep.get() > 0 {
                self.asleep.set(self.asleep.get() - 1);
                return Page::Unclear;
            }
            Page::At(tab.1.to_string())
        }
        fn tabs(&self, _: isize, name: &str) -> Option<(usize, Vec<usize>)> {
            let at = self.at.get();
            Some((at, (0..self.tabs.len()).filter(|&i| i != at && has_word(self.tabs[i].0, name)).collect()))
        }
        fn is_selected(&self, tab: &usize) -> bool {
            self.at.get() == *tab
        }
        fn select(&self, tab: &usize) -> bool {
            self.at.set(*tab);
            self.note(format!("select {tab}"));
            true
        }
        fn present(&self, _: isize) -> bool {
            if self.comes {
                self.in_front.set(Some(true));
                self.covered.set(false);
            }
            self.note("present".into());
            self.live.get()
        }
        fn in_front(&self, _: isize) -> Option<bool> {
            self.in_front.get()
        }
        fn is_open(&self, _: isize) -> bool {
            self.open.get()
        }
        fn live(&self) -> bool {
            self.live.get()
        }
        fn may_probe(&self) -> bool {
            self.may_probe.get()
        }
        fn rest(&self) {
            self.note("rest".into());
        }
    }

    const MAIL: (&str, &str) = ("Mail", "https://mail.example.com/");
    const SEARCH: (&str, &str) = ("claude - Search", "https://search.example.com/?q=claude");
    const CLAUDE: (&str, &str) = ("Trip plan - Claude", "https://claude.ai/chat/1");
    const PLAIN: (&str, &str) = ("Claude", "http://claude.ai/");

    #[test]
    fn a_tab_in_front_is_shown_without_switching() {
        let b = Fake::new(&[CLAUDE, ("Claude", "https://claude.ai/new")]);
        assert_eq!((b.go(), b.did()), (Outcome::Shown, "present".into()));
    }

    #[test]
    fn a_tab_behind_others_comes_forward_past_one_that_only_has_the_name() {
        let b = Fake::new(&[MAIL, SEARCH, CLAUDE]);
        assert_eq!((b.go(), b.did()), (Outcome::Shown, "select 1, select 2, present".into()));
    }

    #[test]
    fn without_the_site_the_tab_from_before_comes_back() {
        let b = Fake::new(&[MAIL, SEARCH]);
        assert_eq!((b.go(), b.did()), (Outcome::Missing, "select 1, select 0".into()));
        let b = Fake::new(&[MAIL]);
        assert_eq!((b.go(), b.did()), (Outcome::Missing, String::new()));
    }

    #[test]
    fn a_page_without_https_never_counts() {
        let b = Fake::new(&[PLAIN]);
        assert_eq!((b.go(), b.did()), (Outcome::Missing, String::new()), "the address bar leaves out which it is");
        let b = Fake::new(&[MAIL, PLAIN]);
        assert_eq!((b.go(), b.did()), (Outcome::Missing, "select 1, select 0".into()));
        // Covered, it can be told apart only once it is in front.
        let b = Fake::new(&[PLAIN]);
        b.covered.set(true);
        assert_eq!((b.go(), b.did()), (Outcome::Missing, "present".into()));
    }

    #[test]
    fn an_address_that_is_only_typed_never_counts() {
        let mut b = Fake::new(&[MAIL]);
        b.typed = Some("claude.ai");
        assert_eq!((b.go(), b.did()), (Outcome::Missing, String::new()));
        b.covered.set(true);
        assert_eq!((b.go(), b.did()), (Outcome::Missing, "present".into()));
    }

    #[test]
    fn a_covered_window_and_a_page_that_wakes_late_are_found() {
        let b = Fake::new(&[CLAUDE]);
        b.covered.set(true);
        b.asleep.set(4);
        assert_eq!((b.go(), b.did()), (Outcome::Shown, "present".into()));
    }

    #[test]
    fn a_page_that_stays_unclear_is_not_taken() {
        let b = Fake::new(&[CLAUDE]);
        b.asleep.set(usize::MAX);
        assert_eq!((b.go(), b.did()), (Outcome::Missing, String::new()));
    }

    #[test]
    fn a_tab_the_user_chooses_meanwhile_stays() {
        let mut b = Fake::new(&[MAIL, SEARCH, CLAUDE, ("News", "https://news.example.com/")]);
        b.meanwhile = Box::new(|b, what| if what == "select 1" { b.at.set(3) });
        assert_eq!((b.go(), b.did(), b.at.get()), (Outcome::Missing, "select 1".into(), 3));
        // The same while the last one tried is about to be left again.
        let mut b = Fake::new(&[MAIL, SEARCH, ("News", "https://news.example.com/")]);
        let rests = Cell::new(0);
        b.meanwhile = Box::new(move |b, what| {
            rests.set(rests.get() + usize::from(what == "rest"));
            if rests.get() == SETTLE_STEPS {
                b.at.set(2);
            }
        });
        assert_eq!((b.go(), b.did(), b.at.get()), (Outcome::Missing, "select 1".into(), 2));
    }

    #[test]
    fn once_something_newer_is_chosen_nothing_more_is_switched() {
        let mut b = Fake::new(&[MAIL, SEARCH, CLAUDE]);
        b.meanwhile = Box::new(|b, what| if what == "select 1" { b.live.set(false) });
        assert_eq!((b.go(), b.did()), (Outcome::Missing, "select 1".into()), "not even back");
        // Right after the tab was found, and as its window comes forward.
        let mut b = Fake::new(&[CLAUDE]);
        b.meanwhile = Box::new(|b, what| if what == "present" { b.live.set(false) });
        assert_eq!(b.go(), Outcome::Missing);
    }

    #[test]
    fn late_in_the_search_no_more_tabs_are_tried_but_the_first_comes_back() {
        let mut b = Fake::new(&[MAIL, SEARCH, CLAUDE]);
        b.meanwhile = Box::new(|b, what| if what == "select 1" { b.may_probe.set(false) });
        assert_eq!((b.go(), b.did()), (Outcome::Missing, "select 1, select 0".into()));
    }

    #[test]
    fn a_tab_or_window_that_goes_away_is_not_shown() {
        let mut b = Fake::new(&[MAIL, CLAUDE]);
        b.meanwhile = Box::new(|b, what| if what == "select 1" { b.at.set(9) });
        assert_eq!((b.go(), b.did()), (Outcome::Missing, "select 1".into()));
        assert_eq!(go_to(&Fake::new(&[]), &[1], "Claude", &site("https://claude.ai/")), Outcome::Missing);
        assert_eq!(go_to(&Fake::new(&[CLAUDE]), &[], "Claude", &site("https://claude.ai/")), Outcome::Missing);
    }

    #[test]
    fn a_tab_that_changes_as_its_window_comes_is_not_shown() {
        let mut b = Fake::new(&[CLAUDE, MAIL]);
        b.meanwhile = Box::new(|b, what| if what == "present" { b.at.set(1) });
        assert_eq!(b.go(), Outcome::Missing);
    }

    #[test]
    fn a_window_that_does_not_come_forward_was_not_shown() {
        let mut b = Fake::new(&[CLAUDE]);
        b.comes = false;
        assert_eq!((b.go(), b.did()), (Outcome::Missing, "present".into()));
    }

    #[test]
    fn a_user_who_goes_elsewhere_gets_no_link_opened() {
        let mut b = Fake::new(&[CLAUDE]);
        b.covered.set(true);
        b.asleep.set(3);
        b.meanwhile = Box::new(|b, what| if what == "rest" { b.in_front.set(Some(false)) });
        assert_eq!(b.go(), Outcome::Left);
        // For a moment no window is in front: that is nobody leaving.
        let mut b = Fake::new(&[CLAUDE]);
        b.asleep.set(3);
        b.covered.set(true);
        b.meanwhile = Box::new(|b, what| if what == "rest" { b.in_front.set(b.in_front.get().is_none().then_some(true)) });
        assert_eq!(b.go(), Outcome::Shown);
        // A window that is gone was not left by anyone.
        let mut b = Fake::new(&[CLAUDE]);
        b.asleep.set(3);
        b.covered.set(true);
        b.meanwhile = Box::new(|b, what| {
            if what == "rest" {
                b.in_front.set(Some(false));
                b.open.set(false);
            }
        });
        assert_eq!(b.go(), Outcome::Missing);
    }

    #[test]
    fn a_covered_tab_that_turns_out_wrong_makes_way_for_the_right_one() {
        let b = Fake::new(&[MAIL, PLAIN, CLAUDE]);
        b.covered.set(true);
        assert_eq!((b.go(), b.did()), (Outcome::Shown, "select 1, present, select 2, present".into()));
        let b = Fake::new(&[MAIL, PLAIN]);
        b.covered.set(true);
        assert_eq!((b.go(), b.did()), (Outcome::Missing, "select 1, present, select 0".into()));
    }

    fn ask(wait: Duration) -> Arc<Ask> {
        Arc::new(Ask { until: Instant::now() + wait, ..Ask::new("https://claude.ai/") })
    }

    /// One test: the turns and the places for lookups are the program's.
    #[test]
    fn a_click_is_answered_once_and_only_while_it_is_the_newest() {
        const LONG: Duration = Duration::from_secs(60);
        let first = ask(LONG);
        assert!(first.live());
        let second = ask(LONG);
        assert!(!first.live(), "a newer one was chosen, here or on the dock");
        assert!(!first.take(), "so its link doesn't open any more");
        // Its window doesn't come forward either, though it was found.
        let (done, answer) = channel();
        on_step(Step::Present { ask: first, window: 0, done });
        assert_eq!(answer.recv(), Ok(false));
        assert!(!winwatch::activate_for(0, second.turn - 1));
        assert!(second.live() && second.take());
        assert!(!second.take() && !second.live(), "never twice");

        // A browser that hangs: the click is answered, and what comes of the
        // search later finds nothing left to do.
        let slow = ask(Duration::from_millis(500));
        let (let_go, held) = channel::<()>();
        let (late, came) = channel();
        let theirs = slow.clone();
        let outcome = look_up(&slow, move || {
            let _ = held.recv();
            let _ = late.send(theirs.live());
            Outcome::Shown
        });
        assert_eq!(outcome, Outcome::Missing);
        assert!(slow.take());
        // Another click meanwhile waits behind it no longer than its own time.
        let next = ask(Duration::from_millis(50));
        assert_eq!(look_up(&next, || panic!("two at once")), Outcome::Missing);
        // With every place taken nothing new is started.
        let places: Vec<Slot> = std::iter::from_fn(Slot::take).collect();
        assert_eq!(look_up(&ask(LONG), || panic!("too many")), Outcome::Missing);
        drop(places);
        let_go.send(()).unwrap();
        assert_eq!(came.recv(), Ok(false));

        // With a place free again, an answer in time is passed on.
        assert_eq!(look_up(&ask(LONG), || Outcome::Shown), Outcome::Shown);
    }
}
