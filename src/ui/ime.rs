//! Where the text cursor is, told to Windows: a keyboard that composes (for
//! Chinese, Japanese and Korean) opens its list of words there. Ours is only
//! drawn, so without this the list opens at the bottom of the screen (#417).

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::ClientToScreen;
use windows::Win32::UI::Input::Ime::{
    CANDIDATEFORM, CFS_EXCLUDE, CFS_POINT, COMPOSITIONFORM, CPS_CANCEL, GCS_COMPSTR, GCS_RESULTSTR, IMECHARPOSITION, IMR_QUERYCHARPOSITION, ISC_SHOWUICOMPOSITIONWINDOW, ImmGetContext,
    ImmNotifyIME, ImmReleaseContext, ImmSetCandidateWindow, ImmSetCompositionWindow, NI_COMPOSITIONSTR,
};
use windows::Win32::UI::Input::KeyboardAndMouse::GetFocus;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateCaret, DefWindowProcW, DestroyCaret, SetCaretPos, WM_CHAR, WM_IME_COMPOSITION, WM_IME_ENDCOMPOSITION, WM_IME_REQUEST, WM_IME_SETCONTEXT, WM_IME_STARTCOMPOSITION,
    WM_KILLFOCUS,
};

use crate::app::{ime_steps, ime_string, joined};
use crate::layout::{RectF, RectI};

/// The drawn cursor's place in the window, and what Windows was told of it.
#[derive(Default)]
pub struct Cursor {
    at: Option<RectI>,
    told: Option<RectI>,
    /// While something is composed the list stays where it opened, instead of
    /// jumping along with every letter.
    composing: bool,
}

impl Cursor {
    /// What was just drawn: the cursor in pixels of the window, or none.
    pub fn drawn(&mut self, hwnd: HWND, at: Option<RectI>) {
        self.at = at.filter(|_| unsafe { GetFocus() } == hwnd);
        // The island can close in the middle of a word, and nobody says so.
        self.composing &= self.at.is_some();
        if !self.composing {
            self.tell(hwnd);
        }
    }

    pub fn composing(&mut self, hwnd: HWND, on: bool) {
        self.composing = on;
        if !on {
            self.tell(hwnd);
        }
    }

    /// Another window has the keyboard now, and may show a cursor of its own.
    pub fn lost_keyboard(&mut self, hwnd: HWND) {
        self.composing = false;
        self.at = None;
        self.tell(hwnd);
    }

    fn tell(&mut self, hwnd: HWND) {
        if self.told == self.at {
            return;
        }
        // Keyboards that don't ask look for Windows' own cursor. It is never
        // shown: ours is drawn. A new height needs a new one.
        unsafe {
            match self.at {
                Some(r) => {
                    if self.told.is_none_or(|t| t.height() != r.height()) {
                        let _ = CreateCaret(hwnd, None, r.width().max(1), r.height());
                    }
                    let _ = SetCaretPos(r.left, r.top);
                    self.place_list(hwnd, r);
                }
                None => {
                    let _ = DestroyCaret();
                }
            }
        }
        self.told = self.at;
    }

    fn place_list(&self, hwnd: HWND, r: RectI) {
        let point = POINT { x: r.left, y: r.top };
        let area = RECT { left: r.left, top: r.top, right: r.right, bottom: r.bottom };
        unsafe {
            let ctx = ImmGetContext(hwnd);
            if ctx.is_invalid() {
                return;
            }
            let _ = ImmSetCompositionWindow(ctx, &COMPOSITIONFORM { dwStyle: CFS_POINT, ptCurrentPos: point, rcArea: area });
            // Beside the line that is typed in, never over it.
            let _ = ImmSetCandidateWindow(ctx, &CANDIDATEFORM { dwIndex: 0, dwStyle: CFS_EXCLUDE, ptCurrentPos: point, rcArea: area });
            let _ = ImmReleaseContext(hwnd, ctx);
        }
    }

    /// WM_IME_REQUEST: some keyboards ask where the text is. False for other
    /// questions, which Windows answers.
    pub fn answer(&self, hwnd: HWND, what: usize, lparam: LPARAM) -> bool {
        let Some(r) = self.told.filter(|_| what == IMR_QUERYCHARPOSITION as usize && lparam.0 != 0) else { return false };
        let mut top_left = POINT { x: r.left, y: r.top };
        // SAFETY: for this question lparam is the keyboard's own IMECHARPOSITION,
        // which says its size.
        unsafe {
            let place = lparam.0 as *mut IMECHARPOSITION;
            if ((*place).dwSize as usize) < size_of::<IMECHARPOSITION>() || !ClientToScreen(hwnd, &mut top_left).as_bool() {
                return false;
            }
            (*place).pt = top_left;
            (*place).cLineHeight = r.height() as u32;
            (*place).rcDocument = RECT { left: top_left.x, top: top_left.y, right: top_left.x + r.width(), bottom: top_left.y + r.height() };
        }
        true
    }
}

/// The keyboard of a window with one box of ours that is typed in: letters, and
/// what a composing keyboard puts together. Its own box would stand away from
/// ours, so that is turned off and the text is typed into ours as it changes.
#[derive(Default)]
pub struct Typing {
    cursor: Cursor,
    /// What is shown of the composition so far.
    composed: String,
    half: Option<u16>,
}

impl Typing {
    /// The box was drawn, with its cursor there (in pixels), or without one.
    pub fn drawn(&mut self, hwnd: HWND, at: Option<RectI>) {
        self.cursor.drawn(hwnd, at);
    }

    /// A message about typing, whose letters go to `on_char`; `None` when it is
    /// another one, or Windows should go on with it.
    pub fn on_message(&mut self, hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM, mut on_char: impl FnMut(char)) -> Option<LRESULT> {
        match msg {
            WM_CHAR => {
                if let Some(c) = joined(&mut self.half, wp.0 as u16) {
                    on_char(c);
                }
            }
            WM_IME_SETCONTEXT => {
                let lp = LPARAM(lp.0 & !(ISC_SHOWUICOMPOSITIONWINDOW as isize));
                return Some(unsafe { DefWindowProcW(hwnd, msg, wp, lp) });
            }
            WM_IME_STARTCOMPOSITION => {
                self.composed.clear();
                self.cursor.composing(hwnd, true);
            }
            WM_IME_COMPOSITION => {
                let flags = lp.0 as u32;
                if flags & GCS_RESULTSTR.0 != 0 {
                    self.retype(&ime_string(hwnd, GCS_RESULTSTR), &mut on_char);
                    self.composed.clear();
                    // What is composed next starts here.
                    self.cursor.composing(hwnd, false);
                    self.cursor.composing(hwnd, true);
                }
                if flags & GCS_COMPSTR.0 != 0 || flags & GCS_RESULTSTR.0 == 0 {
                    // Nothing named: the composition was taken back.
                    let now = if flags & GCS_COMPSTR.0 != 0 { ime_string(hwnd, GCS_COMPSTR) } else { String::new() };
                    self.retype(&now, &mut on_char);
                }
            }
            WM_IME_ENDCOMPOSITION => {
                self.retype("", &mut on_char);
                self.cursor.composing(hwnd, false);
            }
            WM_IME_REQUEST if self.cursor.answer(hwnd, wp.0, lp) => return Some(LRESULT(1)),
            WM_KILLFOCUS => {
                self.cursor.lost_keyboard(hwnd);
                return None;
            }
            _ => return None,
        }
        Some(LRESULT(0))
    }

    /// Only the part that differs is typed again.
    fn retype(&mut self, want: &str, on_char: &mut impl FnMut(char)) {
        let (back, then) = ime_steps(&self.composed, want);
        (0..back).for_each(|_| on_char('\u{8}'));
        then.chars().for_each(on_char);
        self.composed = want.to_string();
    }
}

/// Ends what is being composed without typing it: its box is gone.
pub fn give_up(hwnd: HWND) {
    unsafe {
        let ctx = ImmGetContext(hwnd);
        if !ctx.is_invalid() {
            let _ = ImmNotifyIME(ctx, NI_COMPOSITIONSTR, CPS_CANCEL, 0);
            let _ = ImmReleaseContext(hwnd, ctx);
        }
    }
}

/// The drawn cursor `r` (DIPs of the island) in the window's pixels, where the
/// island's top left corner is at `origin`.
pub fn in_window(r: RectF, scale: f32, origin: (i32, i32)) -> RectI {
    let px = |v: f32| (v * scale).round() as i32;
    let (left, top) = (origin.0 + px(r.x), origin.1 + px(r.y));
    RectI { left, top, right: left + px(r.w).max(1), bottom: top + px(r.h).max(1) }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A hidden window of this thread, with its keyboard.
    fn with_window(f: impl FnOnce(HWND)) {
        use windows::Win32::UI::Input::KeyboardAndMouse::SetFocus;
        use windows::Win32::UI::WindowsAndMessaging::{CreateWindowExW, DestroyWindow, WINDOW_EX_STYLE, WS_POPUP};
        use windows::core::w;
        unsafe {
            let hwnd = CreateWindowExW(WINDOW_EX_STYLE(0), w!("STATIC"), w!(""), WS_POPUP, 300, 200, 400, 100, None, None, None, None).unwrap();
            let _ = SetFocus(Some(hwnd));
            f(hwnd);
            let _ = DestroyWindow(hwnd);
        }
    }

    /// Where Windows has its own cursor, and where the list of words goes.
    fn windows_says(hwnd: HWND) -> ((i32, i32), (i32, i32)) {
        use windows::Win32::UI::Input::Ime::ImmGetCandidateWindow;
        use windows::Win32::UI::WindowsAndMessaging::GetCaretPos;
        let (mut p, mut list) = (POINT::default(), CANDIDATEFORM { dwIndex: 0, dwStyle: 0, ptCurrentPos: POINT::default(), rcArea: RECT::default() });
        unsafe {
            GetCaretPos(&mut p).unwrap();
            let ctx = ImmGetContext(hwnd);
            let _ = ImmGetCandidateWindow(ctx, 0, &mut list);
            let _ = ImmReleaseContext(hwnd, ctx);
        }
        ((p.x, p.y), (list.ptCurrentPos.x, list.ptCurrentPos.y))
    }

    #[test]
    fn windows_learns_where_typing_goes_and_the_list_stays_while_composing() {
        with_window(|hwnd| {
            if unsafe { GetFocus() } != hwnd {
                return eprintln!("no desktop to try it on");
            }
            let at = |x: i32| RectI { left: x, top: 20, right: x + 2, bottom: 34 };
            let mut c = Cursor::default();
            c.drawn(hwnd, Some(at(50)));
            assert_eq!(windows_says(hwnd), ((50, 20), (50, 20)));
            c.composing(hwnd, true);
            c.drawn(hwnd, Some(at(80)));
            assert_eq!(windows_says(hwnd).0, (50, 20), "still composing");
            c.composing(hwnd, false);
            assert_eq!(windows_says(hwnd), ((80, 20), (80, 20)));
            // A keyboard that asks gets the place on the screen.
            // SAFETY: plain numbers, where all zeroes are a value.
            let mut place: IMECHARPOSITION = unsafe { std::mem::zeroed() };
            place.dwSize = size_of::<IMECHARPOSITION>() as u32;
            let asked = LPARAM(&raw mut place as isize);
            assert!(c.answer(hwnd, IMR_QUERYCHARPOSITION as usize, asked) && !c.answer(hwnd, 1, asked));
            assert_eq!((place.pt.x, place.pt.y, place.cLineHeight), (380, 220, 14));
            // Closed in the middle of a word: the next one is told again.
            c.composing(hwnd, true);
            c.drawn(hwnd, None);
            c.drawn(hwnd, Some(at(50)));
            assert_eq!(windows_says(hwnd), ((50, 20), (50, 20)));
            c.lost_keyboard(hwnd);
            assert!(!c.answer(hwnd, IMR_QUERYCHARPOSITION as usize, asked), "no box is typed in");
        });
    }

    #[test]
    fn the_cursor_is_where_it_was_drawn_in_the_window() {
        let r = RectF { x: 100.0, y: 40.0, w: 1.5, h: 14.0 };
        assert_eq!(in_window(r, 1.0, (0, 0)), RectI { left: 100, top: 40, right: 102, bottom: 54 });
        assert_eq!(in_window(r, 1.5, (20, 8)), RectI { left: 170, top: 68, right: 172, bottom: 89 });
        assert!(in_window(RectF { w: 0.2, h: 0.2, ..r }, 1.0, (0, 0)).width() == 1, "never without a size");
    }

    #[test]
    fn letters_and_what_is_composed_are_typed_into_our_own_box() {
        with_window(|hwnd| {
            let (mut t, mut typed) = (Typing::default(), String::new());
            let mut send = |msg, wp: usize| {
                let mut got = Vec::new();
                let answer = t.on_message(hwnd, msg, WPARAM(wp), LPARAM(0), |c| got.push(c));
                typed.extend(got);
                answer.is_some()
            };
            // An emoji comes as two.
            for unit in [0x61, 0xD83D, 0xDE00] {
                assert!(send(WM_CHAR, unit));
            }
            assert!(!send(WM_KILLFOCUS, 0), "Windows goes on with that one");
            assert_eq!(typed, "a\u{1F600}");
            // From one state of a composition to the next.
            let mut keys = String::new();
            for want in ["か", "かn", "かな", "仮名", ""] {
                t.retype(want, &mut |c| keys.push(c));
            }
            assert_eq!(keys, "かn\u{8}な\u{8}\u{8}仮名\u{8}\u{8}");
        });
    }
}
