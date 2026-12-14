//! Spotify playlists pinned in the Music tab: a name and the playlist's id,
//! opened with a `spotify:playlist:` link. Nothing goes online.

use crate::{
    config::data_dir,
    experience::{Window, button},
    i18n::tr,
    kept,
    layout::RectF,
    panels::Ctx,
    ui::{
        hit::{Action, HitRegion},
        painter::{Painter, TextStyle},
    },
};
use serde::{Deserialize, Serialize};
use std::{io, sync::Mutex};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Playlist {
    pub name: String,
    pub id: String,
}
pub const MOST: usize = 32;
static WRITE: Mutex<()> = Mutex::new(());

fn id_ok(id: &str) -> bool {
    id.len() == 22 && id.bytes().all(|b| b.is_ascii_alphanumeric())
}
pub fn valid(p: &Playlist) -> bool {
    id_ok(&p.id) && !p.name.trim().is_empty() && p.name.chars().count() <= 64 && !p.name.chars().any(char::is_control)
}
pub fn parse(name: &str, url: &str) -> Result<Playlist, String> {
    let link = url.trim().split(['?', '#']).next().unwrap_or("").trim_end_matches('/');
    let id = link
        .strip_prefix("spotify:playlist:")
        .or_else(|| {
            let path = link.strip_prefix("https://open.spotify.com/")?;
            let path = if path.starts_with("intl-") { path.split_once('/')?.1 } else { path };
            path.strip_prefix("playlist/")
        })
        .unwrap_or("");
    let p = Playlist { name: name.trim().into(), id: id.into() };
    if valid(&p) { Ok(p) } else { Err(tr("Enter a name and a valid Spotify playlist link.").into()) }
}
fn list() -> Vec<Playlist> {
    kept::load(&data_dir().join("playlists.json"))
}
pub fn add(p: Playlist) -> Result<(), String> {
    let _lock = WRITE.lock().unwrap_or_else(|e| e.into_inner());
    let mut all = list();
    if let Some(old) = all.iter_mut().find(|old| old.id == p.id) {
        *old = p;
    } else if all.len() < MOST {
        all.push(p);
    } else {
        return Err(tr("Up to 32 playlists.").into());
    }
    kept::save(&data_dir().join("playlists.json"), &all).map_err(|e| e.to_string())
}
fn remove(id: &str) -> io::Result<()> {
    let _lock = WRITE.lock().unwrap_or_else(|e| e.into_inner());
    let mut all = list();
    all.retain(|p| p.id != id);
    kept::save(&data_dir().join("playlists.json"), &all)
}
#[derive(Default)]
pub struct Panel {
    pub open: bool,
    lists: Vec<Playlist>,
    first: usize,
    rows: usize,
}
impl Panel {
    pub fn reload(&mut self) {
        self.lists = list().into_iter().filter(valid).take(MOST).collect();
    }
    pub fn act(&mut self, a: &Action, ctx: &Ctx) -> bool {
        match a {
            Action::Playlists => {
                self.open = !self.open;
                if self.open {
                    self.reload();
                }
            }
            Action::AddPlaylist => crate::experience::open(Window::Playlist),
            Action::Playlist(id) if id_ok(id) => {
                crate::controls::system::open(&format!("spotify:playlist:{id}"));
                ctx.tx.send(crate::events::AppEvent::CloseIsland);
            }
            Action::RemovePlaylist(id) => match remove(id) {
                Ok(()) => self.reload(),
                Err(e) => crate::experience::error(e.to_string()),
            },
            Action::PlaylistPage(by) => self.first = self.first.saturating_add_signed(*by as isize * self.rows as isize),
            _ => return false,
        }
        true
    }
    pub fn draw(&mut self, p: &mut Painter, r: RectF, hits: &mut Vec<HitRegion>) {
        let t = TextStyle { size: 15.0, weight: 700, color: p.theme.text, ..Default::default() };
        p.text("Playlists", RectF { w: r.w - 200.0, h: 28.0, ..r }, &t);
        button(p, RectF { x: r.x + r.w - 160.0, w: 82.0, h: 25.0, ..r }, tr("+ Add"), Action::AddPlaylist, hits);
        button(p, RectF { x: r.x + r.w - 72.0, w: 72.0, h: 25.0, ..r }, tr("Back"), Action::Playlists, hits);
        self.rows = ((r.h - 62.0) / 32.0).floor().max(1.0) as usize;
        self.first = self.first.min(self.lists.len().saturating_sub(self.rows));
        if self.lists.is_empty() {
            p.text(tr("Add your first Spotify playlist."), RectF { y: r.y + 44.0, h: 30.0, ..r }, &TextStyle { weight: 400, ..t });
        }
        let c = p.theme.text;
        for (i, l) in self.lists.iter().skip(self.first).take(self.rows).enumerate() {
            let row = RectF { x: r.x, y: r.y + 33.0 + i as f32 * 32.0, w: r.w - 40.0, h: 28.0 };
            p.round_rect(row, 7.0, crate::config::Rgba(c.0, c.1, c.2, 0x1C));
            p.icon('\u{E8D6}', RectF { w: 30.0, ..row }, 13.0, p.theme.accent);
            p.text(&l.name, RectF { x: row.x + 32.0, w: row.w - 40.0, ..row }, &TextStyle { size: 13.0, weight: 600, color: c, ellipsis: true, ..Default::default() });
            hits.push(HitRegion { rect: row, action: Action::Playlist(l.id.clone()), drag: false });
            button(p, RectF { x: r.x + r.w - 32.0, w: 32.0, ..row }, "×", Action::RemovePlaylist(l.id.clone()), hits);
        }
        for (i, by, show, label) in [(0, -1, self.first > 0, "‹"), (1, 1, self.first + self.rows < self.lists.len(), "›")] {
            if show {
                button(p, RectF { x: r.x + r.w - 68.0 + i as f32 * 36.0, y: r.y + r.h - 25.0, w: 32.0, h: 25.0 }, label, Action::PlaylistPage(by), hits);
            }
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn accepts_playlist_links_and_rejects_other_targets() {
        let id = "0123456789abcdefghijkl";
        assert_eq!(parse("Work", &format!("https://open.spotify.com/intl-es/playlist/{id}?si=abc")).unwrap().id, id);
        assert!(parse("Work", &format!("spotify:playlist:{id}")).is_ok());
        assert!(parse("Work", "https://example.com/playlist/123").is_err());
        assert!(parse("", id).is_err());
    }

    /// Run alone with NP_SHOTS set: it switches the language while it draws.
    #[test]
    #[ignore = "a picture to look at"]
    fn picture_new_playlists() {
        use crate::i18n::{Lang, set};
        set(Lang::Es);
        let id = |c: char| c.to_string().repeat(22);
        let mut panel = Panel {
            open: true,
            lists: vec![
                Playlist { name: "Para trabajar".into(), id: id('a') },
                Playlist { name: "Gym".into(), id: id('b') },
                Playlist { name: "Lo-fi para estudiar".into(), id: id('c') },
            ],
            first: 0,
            rows: 0,
        };
        crate::ui::painter::shot::tab_as("tab-playlists-es", crate::panels::PanelId::Music, |p, area, hits| panel.draw(p, area, hits));
        let mut empty = Panel { open: true, ..Default::default() };
        crate::ui::painter::shot::tab_as("tab-playlists-empty-es", crate::panels::PanelId::Music, |p, area, hits| empty.draw(p, area, hits));
        set(Lang::En);
    }
}
