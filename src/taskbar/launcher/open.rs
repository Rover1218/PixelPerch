//! A folder of Start that is open: over the pins, in a piece of glass of its
//! own, with a name that a click lets one type. Dragging is in `mod.rs`, what
//! is in which folder in `folders.rs`.

use windows::Win32::Foundation::HWND;
use windows::Win32::UI::Input::KeyboardAndMouse::{VIRTUAL_KEY, VK_ESCAPE, VK_RETURN, VK_TAB};

use super::folders::{self, Folder, Key, Slot, moved};
use super::layout::{self, Body, COLS, FOLDER, Part};
use super::{AppCmd, Launcher, Reply, StartAction, Todo};
use crate::layout::RectF;
use crate::panels::Panel;
use crate::ui::field::Field;
use crate::ui::glide::Glide;
use crate::ui::hit::Action;
use crate::ui::textbox::CTRL_A;

/// A folder that is open, over the pins.
pub struct Open {
    pub id: u32,
    pub scroll: f32,
    /// Its name while it is typed.
    pub name: Option<Field>,
}

/// The menu of the folder at place `i`.
pub fn folder_commands(i: usize) -> Vec<AppCmd> {
    let mut out = vec![AppCmd::Open, AppCmd::Rename];
    if i > 0 {
        out.push(AppCmd::ToFront);
    }
    out.push(AppCmd::Ungroup);
    out
}

impl Launcher {
    pub(super) fn opened_folder(&self) -> Option<&Folder> {
        folders::folder(&self.pins, self.open.as_ref()?.id)
    }

    pub(super) fn folder_place(&self) -> Option<RectF> {
        let f = self.opened_folder()?;
        let (area, _) = layout::split(self.size, self.bar_first);
        let island = layout::body(area, Body::Home).into_iter().find(|(p, _)| *p == Part::Main)?.1.0;
        let i = self.pins.iter().position(|s| s.is(&Key::Folder(f.id)))?;
        let tile = layout::tile(layout::grid(island), i, COLS);
        Some(layout::folder(island, RectF { y: tile.y - self.scroll, ..tile }, f.apps.len()))
    }

    pub(super) fn open_folder(&mut self, id: u32) -> bool {
        let Some(f) = folders::folder(&self.pins, id) else { return false };
        // They were elsewhere when they were last drawn.
        for e in &f.apps {
            self.spots.remove(&Key::App(e.clone()));
        }
        self.close_card();
        self.open = Some(Open { id, scroll: 0.0, name: None });
        self.focus = None;
        self.hover = None;
        self.glide = Glide::default();
        self.mark_all();
        true
    }

    pub(super) fn close_folder(&mut self) -> bool {
        self.end_naming();
        let Some(o) = self.open.take() else { return false };
        // Someone who came with the keys goes on from its tile.
        self.focus = self.focus.take().map(|_| (Part::Main, Action::Start(StartAction::Folder(o.id))));
        self.hover = None;
        self.glide = Glide::default();
        self.mark_all();
        true
    }

    /// The folder closes under an app that is dragged in it: nothing has moved.
    pub(super) fn drop_held(&mut self) {
        if self.open.is_some()
            && let Some(d) = self.drag.take()
        {
            self.pins = d.before;
        }
    }

    /// An open folder with one app left is none any more.
    pub(super) fn leave_lost_folder(&mut self) {
        if self.open.is_some() && self.opened_folder().is_none() {
            self.close_folder();
        }
    }

    pub(super) fn is_naming(&self) -> bool {
        self.open.as_ref().is_some_and(|o| o.name.is_some())
    }

    /// The piece that is typed in.
    pub fn typed_in(&self) -> Part {
        if self.is_naming() { FOLDER } else { Part::Field }
    }

    /// The open folder's name is typed now, over the one it has.
    pub(super) fn start_naming(&mut self, hwnd: HWND) {
        let Some(name) = self.opened_folder().map(|f| f.shown_name().to_string()).filter(|_| !self.is_naming()) else { return };
        let mut field = Field::default();
        if let Some(search) = self.search.field() {
            field.take_over(search);
        }
        if !field.active() {
            field.focus(hwnd);
        }
        field.text = name;
        field.on_char(CTRL_A, hwnd);
        if let Some(o) = &mut self.open {
            o.name = Some(field);
        }
        self.mark_all();
    }

    /// What is typed goes to the search again; what was typed until now.
    pub(super) fn end_naming(&mut self) -> Option<String> {
        let mut field = self.open.as_mut()?.name.take()?;
        if let Some(search) = self.search.field() {
            search.take_over(&mut field);
        }
        self.mark_all();
        Some(field.text)
    }

    /// The name that was typed stays.
    pub fn keep_name(&mut self) -> Option<Todo> {
        let id = self.open.as_ref()?.id;
        let name = folders::name_of(&self.end_naming()?);
        if folders::folder(&self.pins, id)?.name == name {
            return None;
        }
        self.pins = folders::renamed(&self.pins, id, &name);
        Some(self.save_pins())
    }

    /// Whether a point is on the open folder's name.
    pub(super) fn is_on_name(&self, at: (f32, f32)) -> bool {
        self.rect_of(&(FOLDER, Action::Start(StartAction::FolderName))).is_some_and(|r| r.contains(at.0, at.1))
    }

    /// Letters come as characters; what else the keys do waits.
    pub(super) fn on_naming_key(&mut self, key: VIRTUAL_KEY) -> Reply {
        self.done_as_key = matches!(key, VK_ESCAPE | VK_RETURN);
        match key {
            VK_ESCAPE => Reply::done(self.end_naming().is_some()),
            VK_RETURN | VK_TAB => Reply { todo: self.keep_name(), ..Reply::done(true) },
            _ => Reply::default(),
        }
    }

    /// A folder opened with the keys is gone through with them.
    pub(super) fn focus_first_in_folder(&mut self) {
        if self.focus.is_none() && self.card.is_none() && !self.is_naming() {
            self.focus = self.opened_folder().and_then(|f| f.apps.first()).map(|e| (FOLDER, Action::Start(StartAction::Pin(e.clone()))));
        }
    }

    pub(super) fn folder_command(&mut self, id: u32, c: AppCmd, hwnd: HWND) -> Reply {
        self.close_card();
        let Some(slot) = self.pins.iter().position(|s| s.is(&Key::Folder(id))) else { return Reply::done(true) };
        match c {
            AppCmd::Open => return Reply::done(self.open_folder(id)),
            AppCmd::Rename => {
                self.open_folder(id);
                self.start_naming(hwnd);
                return Reply::done(true);
            }
            AppCmd::ToFront => self.pins = moved(&self.pins, slot, 0),
            AppCmd::Ungroup => {
                // They come out of it, each to its place.
                let from = self.spots.get(&Key::Folder(id)).copied();
                if let (Some(at), Slot::Folder(f)) = (from, &self.pins[slot]) {
                    self.spots.extend(f.apps.iter().map(|e| (Key::App(e.clone()), at)));
                }
                self.pins = folders::apart(&self.pins, id);
            }
            _ => return Reply::done(true),
        }
        Reply::asks(self.save_pins())
    }
}
