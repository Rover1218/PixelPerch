//! One overlay per screen. The panels and event sources belong to App.

use super::*;
use windows::Win32::UI::WindowsAndMessaging::DestroyWindow;

pub(super) struct View {
    pub hwnd: HWND,
    extra: bool,
    pub visual: IslandVisual,
    pub monitor: MonitorInfo,
    pub size: SizeClass,
    pub presence: Presence,
    theme: Option<config::Theme>,
    /// Where the window currently is (physical px).
    pub window_rect: RectI,
    /// Where the island is heading (physical px).
    pub target_rect: RectI,
    /// An interrupted spring also posts a completion. Only the last one can restore the clip.
    pub shape_animations: usize,
    pub shrinking: bool,
    /// Where the island may sit: the screen less any bar along its top.
    pub area: RectI,
    /// The strip Windows keeps free for the island, when it does (#28).
    reserved: Option<RectI>,
}

impl Drop for View {
    fn drop(&mut self) {
        if self.extra {
            taskbar::appbar::remove(self.hwnd);
            unsafe {
                let _ = windows::Win32::System::Ole::RevokeDragDrop(self.hwnd);
                let _ = DestroyWindow(self.hwnd);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "creates hidden compositor windows on connected displays"]
    fn live_closed_content_is_in_place_before_the_spring_finishes() -> Result<()> {
        let _queue = crate::ui_thread()?;
        let dev = RenderDevice::new()?;
        let (tx, _rx) = EventSender::new(HWND::default());
        let cfg = Config::default();
        let mut views = Vec::new();
        for monitor in monitors::enumerate() {
            let mut v = View::new(&dev, &tx, monitor, true)?;
            v.resize_content(&cfg, &dev)?;
            v.place(&cfg, SizeClass::Idle, false, false)?;
            for (size, live) in [(SizeClass::Collapsed, true), (SizeClass::Idle, false), (SizeClass::Slim, true), (SizeClass::Slim, false)] {
                v.place(&cfg, size, live, true)?;
                assert_eq!(v.size, size);
            }
            for size in [SizeClass::Expanded, SizeClass::Music, SizeClass::Expanded, SizeClass::Idle] {
                v.place(&cfg, size, false, true)?;
                let r = island_region(v.target_rect, v.window_rect);
                assert_eq!(v.visual.content_origin(), Vector2 { x: r.left as f32, y: r.top as f32 });
                assert!(v.monitor.rect.contains(v.target_rect.left, v.target_rect.top));
            }
            assert!(v.shrinking);
            v.draw_closed(&cfg, &dev, &TextCache::default(), &[], None, None);
            views.push(v);
        }
        assert!(!views.is_empty());
        eprintln!("Checked {} displays", views.len());
        Ok(())
    }
}

impl View {
    pub fn new(dev: &RenderDevice, tx: &EventSender, monitor: MonitorInfo, extra: bool) -> Result<Self> {
        let hwnd = if extra { overlay::create_extra()? } else { tx.hwnd() };
        let mut visual = match IslandVisual::new(dev, hwnd) {
            Ok(v) => v,
            Err(e) => {
                if extra {
                    unsafe { let _ = DestroyWindow(hwnd); }
                }
                return Err(e);
            }
        };
        visual.content_from_island();
        if extra {
            crate::shelf::drop::accept(hwnd, tx.clone());
        }
        Ok(Self {
            hwnd, extra, visual, monitor, theme: None,
            size: SizeClass::Collapsed,
            presence: Presence::Normal,
            window_rect: RectI::default(),
            target_rect: RectI::default(),
            shape_animations: 0,
            shrinking: false,
            area: RectI::default(),
            reserved: None,
        })
    }

    pub fn check_presence(&mut self, cfg: &Config) -> bool {
        let screen = self.monitor.rect;
        let (fullscreen, maximized) = foreground::screen_state(&foreground::app_windows(screen), screen);
        let new = presence(fullscreen, maximized, &cfg.island);
        let changed = new != self.presence;
        self.presence = new;
        changed
    }

    pub fn show(&self, paused: bool) {
        let show = !paused && self.presence != Presence::Hidden;
        let _ = self.visual.set_visible(show);
        unsafe {
            let _ = ShowWindow(self.hwnd, if show { SW_SHOWNOACTIVATE } else { SW_HIDE });
        }
    }

    pub fn rest_size(&self, cfg: &Config, live: bool) -> SizeClass {
        let island = &cfg.island;
        let wide_music = island.music_title || (cfg.music.lyrics && cfg.music.closed_lyrics);
        rest_size(self.presence, live, island.idle, island.music_line, wide_music)
    }

    /// The content surface is always expanded-size; the island clip reveals part of it.
    pub fn resize_content(&mut self, cfg: &Config, dev: &RenderDevice) -> Result<()> {
        let (w, h) = island_size_dip(&cfg.island, SizeClass::Expanded);
        let s = self.monitor.scale;
        self.visual.resize_content(dev, (w * s).ceil(), (h * s).ceil())
    }

    /// Moves/resizes the island to `size` on the current monitor.
    ///
    /// The window stays where it is (`frame_rect`, room for every size) and
    /// the island springs to its new size and place inside it. The window
    /// moves only for another monitor or island settings.
    pub fn place(&mut self, cfg: &Config, size: SizeClass, live: bool, animate: bool) -> Result<()> {
        let island = &cfg.island;
        let scale = self.monitor.scale;
        let area = self.island_area(cfg);
        let target = island_rect(area, scale, island, size);
        let (radius, hang, shoulder) = shape_of(island, size, scale);
        let seen = !unseen(size, live, island.idle);
        let tsize = Vector2 { x: target.width() as f32, y: target.height() as f32 };
        let frame = frame_rect(area, scale, island);
        let moved = self.window_rect != frame;
        if moved {
            self.move_window(frame)?;
        } else if self.presence == Presence::FullscreenClock || ((size == SizeClass::Expanded || size.is_popup())
            && comes_to_front(size, crate::monitors::game_holds_screen())) {
            self.come_to_front();
        }
        let offset = Vector2 { x: (target.left - frame.left) as f32, y: (target.top - frame.top) as f32 };
        let animate = animate && !moved;
        self.visual.set_shape(tsize, offset, radius, hang, shoulder, animate)?;
        if animate {
            self.shape_animations += 1;
        }
        self.visual.set_seen(seen, animate)?;
        // Clipping to the smaller target would cut the spring short.
        self.shrinking = animate && size != SizeClass::Expanded
            && (self.shrinking || target.width() < self.target_rect.width() || target.height() < self.target_rect.height());
        self.size = size;
        self.target_rect = target;
        self.area = area;
        self.keep_room(cfg);
        if animate {
            if let Err(e) = self.visual.reveal_content() {
                log::debug(&format!("content fade failed: {e}"));
            }
        }
        Ok(())
    }

    /// The screen less any bar along its top (#18).
    pub fn island_area(&self, cfg: &Config) -> RectI {
        let screen = self.monitor.rect;
        let clear = (BAR_CLEAR_DIP * self.monitor.scale).round() as i32;
        crate::layout::island_space(screen, crate::monitors::work_area(screen), clear, cfg.island.reserve)
    }

    /// Has Windows keep the strip above the closed island free, or stop (#28).
    fn keep_room(&mut self, cfg: &Config) {
        let island = &cfg.island;
        let want = island.reserve.then(|| crate::layout::reserved_strip(self.monitor.rect, self.monitor.scale, island));
        self.reserved = taskbar::appbar::apply(self.hwnd, taskbar::geometry::Side::Top, self.reserved, want);
        if want.is_some() && self.reserved.is_none() {
            log::debug("island: Windows wouldn't keep room for it");
        }
    }

    /// In front of other topmost windows, where it is.
    fn come_to_front(&self) {
        unsafe {
            let _ = SetWindowPos(self.hwnd, Some(HWND_TOPMOST), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
        }
    }

    fn move_window(&mut self, r: RectI) -> Result<()> {
        unsafe {
            SetWindowPos(self.hwnd, Some(HWND_TOPMOST), r.left, r.top, r.width(), r.height(), SWP_NOACTIVATE)?;
        }
        self.window_rect = r;
        Ok(())
    }

    pub fn idle_hidden(&self, cfg: &Config, paused: bool, live: bool) -> bool {
        !allows_island_action(paused, self.presence) || unseen(self.size, live, cfg.island.idle)
    }

    /// The window has room for the open island. Only the pill should catch clicks when closed.
    pub fn sync_input(&self, cfg: &Config, paused: bool, live: bool, clickable_popup: bool) {
        let hwnd = self.hwnd;
        let through = if self.size == SizeClass::Expanded {
            false
        } else if self.shrinking {
            true
        } else if self.size.is_popup() {
            !clickable_popup
        } else {
            closed_click_through(cfg.island.open_on, false, self.idle_hidden(cfg, paused, live))
        };
        let region = (!through && self.size != SizeClass::Expanded).then(|| island_region(self.target_rect, self.window_rect));
        overlay::set_click_through(hwnd, through);
        overlay::set_region(hwnd, region);
    }

    /// The area that counts as "on the island" right now.
    pub fn hot_zone(&self) -> RectI {
        if self.size == SizeClass::Expanded {
            hover_zone(self.target_rect, self.area.top)
        } else {
            let px = |d: f32| (d * self.monitor.scale).round() as i32;
            catch_zone(self.target_rect, self.area.top, self.monitor.rect.top, px(BAR_CLEAR_DIP), px(BAR_CATCH_DIP))
        }
    }

    pub fn set_theme(&mut self, cfg: &Config, live: Option<&crate::panels::Live>, force: bool) {
        let mut theme = cfg.active_theme().clone();
        let color = live.filter(|l| l.art.is_some()).map(|l| l.color);
        if let Some(c) = music_colour(color, cfg.music.tint, self.size) {
            theme.tint = crate::render::music_tint(theme.tint, c);
        }
        if solid_closed(cfg.island.solid, self.size) {
            theme = solid_of(theme);
        }
        if force || self.theme.as_ref() != Some(&theme) {
            match self.visual.set_theme(&theme) {
                Ok(()) => self.theme = Some(theme),
                Err(e) => log::debug(&format!("theme failed: {e}")),
            }
        }
    }

    /// Equaliser bars on the closed pill while something plays.
    pub fn update_bars(&mut self, cfg: &Config, paused: bool, live: Option<&crate::panels::Live>) {
        let show = matches!(self.size, SizeClass::Collapsed | SizeClass::Music) && allows_island_action(paused, self.presence);
        let place = match (show, live) {
            (true, Some(l)) => {
                let (w, h) = island_size_dip(&cfg.island, self.size);
                let sh = crate::layout::shoulder_dip(&cfg.island, self.size);
                let s = self.monitor.scale;
                Some(((w - sh - LIVE_PAD - 4.0 - LIVE_BARS_W) * s, (h - LIVE_BARS_H) / 2.0 * s, LIVE_BARS_H * s, s, l.color))
            }
            _ => None,
        };
        if let Err(e) = self.visual.set_bars(place) {
            log::debug(&format!("bars failed: {e}"));
        }
    }

    pub fn full(&self, cfg: &Config) -> RectF {
        let (cw, ch) = island_size_dip(&cfg.island, self.size);
        let sh = crate::layout::shoulder_dip(&cfg.island, self.size);
        RectF { x: sh, y: 0.0, w: cw - 2.0 * sh, h: ch }
    }

    pub fn draw_closed(&self, cfg: &Config, dev: &RenderDevice, text: &TextCache,
        panels: &[Box<dyn Panel>], live: Option<&crate::panels::Live>, popup_kind: Option<&PopupKind>) {
        let size = self.size;
        let full = self.full(cfg);
        let theme = cfg.active_theme();
        let glow = slim_glow(live.map(|l| l.color), cfg.music.tint);
        let clock_on = cfg.music.clock;
        let clock_scale = cfg.island.clock_scale();
        let res = draw_on(self.visual.content_surface(), &dev.dwrite, text, theme, self.monitor.scale, |p| {
            match size {
                SizeClass::Expanded => unreachable!("only the active island expands"),
                SizeClass::Slim => {
                    // No room for art here: the line may glow in the music's colour.
                    if let Some(c) = glow {
                        p.round_rect(full, full.h / 2.0, c);
                    }
                }
                SizeClass::Idle => {
                    let dot = panels.iter().find_map(|p| p.strip_indicator());
                    draw_idle(p, full, theme, dot, panels.iter().find_map(|p| p.countdown()), clock_scale);
                }
                SizeClass::Level | SizeClass::Popup if popup_kind.is_some() => {
                    if let Some(k) = popup_kind {
                        popup::draw(p, full, k);
                    }
                }
                SizeClass::Collapsed | SizeClass::Music if live.is_some() => {
                    if let Some(l) = live {
                        let r = RectF { x: full.x + LIVE_PAD, y: (full.h - LIVE_ART) / 2.0, w: LIVE_ART, h: LIVE_ART };
                        match &l.art {
                            Some(bmp) => p.image(bmp, r, 7.0),
                            None => p.icon('\u{E8D6}', r, 13.0, l.color),
                        }
                        match live_middle(size, clock_on) {
                            LiveMiddle::Title => draw_live_title(p, live_title_area(full), l, theme),
                            LiveMiddle::Clock => {
                                let dot = panels.iter().find_map(|p| p.strip_indicator());
                                draw_idle(p, live_title_area(full), theme, dot, panels.iter().find_map(|p| p.countdown()), 1.0);
                            }
                            LiveMiddle::Empty => {}
                        }
                    }
                }
                // A popup on its way out has nothing left to show.
                SizeClass::Level | SizeClass::Popup => {}
                SizeClass::Collapsed | SizeClass::Music => {
                    let indicators: Vec<_> = panels.iter().filter_map(|p| p.strip_indicator()).collect();
                    let widths: Vec<f32> = indicators.iter().map(|i| indicator_width(p, i, 16.0).max(16.0)).collect();
                    let mut x = full.x + full.w - 14.0 - widths.iter().sum::<f32>();
                    for (ind, w) in indicators.iter().zip(widths) {
                        draw_indicator(p, ind, RectF { x, y: 0.0, w, h: full.h }, 11.0, theme.accent);
                        x += w;
                    }
                }
            }
        });
        if let Err(e) = res {
            log::debug(&format!("redraw failed: {e}"));
        }
    }
}
