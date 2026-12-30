//! Object-oriented `SearchProvider` trait and concrete providers for all
//! Switchblade-derived capabilities (extensions, snippets, SSH, emoji, snap, OCR, paste deck).

use std::path::Path;
use std::time::SystemTime;

use crate::clipboard::deck::PasteDeck;
use crate::search::{Found, Target};

use super::emoji;
use super::registry::Registry;
use super::snap;
use super::snippets::SnippetStore;
use super::ssh::{self, SshHost};

/// Polymorphic provider interface contributing scored `Found` items to Search.
pub trait SearchProvider {
    /// Returns `(score, Found)` matches for `query` (lower score = higher priority).
    fn search(&self, query: &str) -> Vec<(u32, Found)>;

    /// Reloads backing state from `data_dir` if modified on disk.
    fn reload(&mut self, _data_dir: &Path) {}
}

fn dir_mtime(path: &Path) -> Option<SystemTime> {
    std::fs::metadata(path).ok()?.modified().ok()
}

/// Provider for Switchblade Tier 0 (`schema = 1`) and Tier 1 (`schema = 2`) manifests.
#[derive(Default)]
pub struct ManifestProvider {
    pub registry: Registry,
    ext_mtime: Option<SystemTime>,
    prov_mtime: Option<SystemTime>,
    loaded: bool,
}

impl SearchProvider for ManifestProvider {
    fn search(&self, query: &str) -> Vec<(u32, Found)> {
        self.registry
            .search(query)
            .into_iter()
            .take(4)
            .map(|m| {
                let name = if m.arg.is_empty() {
                    m.command.title.clone()
                } else {
                    format!("{}: {}", m.command.title, m.arg)
                };
                (
                    m.score,
                    Found {
                        name,
                        detail: m.command.pack_title.clone(),
                        target: Target::Extension { id: m.command.id(), arg: m.arg },
                    },
                )
            })
            .collect()
    }

    fn reload(&mut self, data_dir: &Path) {
        let em = dir_mtime(&data_dir.join("extensions"));
        let pm = dir_mtime(&data_dir.join("providers.d"));
        if self.loaded && em == self.ext_mtime && pm == self.prov_mtime {
            return;
        }
        self.registry = Registry::load(data_dir);
        self.ext_mtime = em;
        self.prov_mtime = pm;
        self.loaded = true;
    }
}

/// Provider for text snippets (`data/snippets.json`).
#[derive(Default)]
pub struct SnippetProvider {
    pub store: SnippetStore,
    file_mtime: Option<SystemTime>,
    loaded: bool,
}

impl SearchProvider for SnippetProvider {
    fn search(&self, query: &str) -> Vec<(u32, Found)> {
        self.store
            .search(query)
            .into_iter()
            .take(3)
            .map(|(s, sn)| {
                (
                    s,
                    Found {
                        name: sn.name.clone(),
                        detail: format!("Snippet {}", sn.keyword),
                        target: Target::Snippet(sn.body.clone()),
                    },
                )
            })
            .collect()
    }

    fn reload(&mut self, data_dir: &Path) {
        let path = data_dir.join("snippets.json");
        let fm = dir_mtime(&path);
        if self.loaded && fm == self.file_mtime {
            return;
        }
        self.store = SnippetStore::load(&path);
        self.file_mtime = fm;
        self.loaded = true;
    }
}

/// Provider for SSH hosts discovered from `~/.ssh/config`.
#[derive(Default)]
pub struct SshProvider {
    hosts: Vec<SshHost>,
    cfg_mtime: Option<SystemTime>,
    loaded: bool,
}

impl SearchProvider for SshProvider {
    fn search(&self, query: &str) -> Vec<(u32, Found)> {
        ssh::search(&self.hosts, query)
            .into_iter()
            .take(3)
            .map(|(s, h)| {
                (
                    s,
                    Found {
                        name: format!("ssh {}", h.alias),
                        detail: h.hostname.clone().unwrap_or_else(|| "SSH".into()),
                        target: Target::Ssh(h.alias.clone()),
                    },
                )
            })
            .collect()
    }

    fn reload(&mut self, _data_dir: &Path) {
        let Some(path) = ssh::default_config_path() else { return };
        let fm = dir_mtime(&path);
        if self.loaded && fm == self.cfg_mtime {
            return;
        }
        self.hosts = ssh::load_hosts(&path);
        self.cfg_mtime = fm;
        self.loaded = true;
    }
}

/// Provider for curated emoji search (`:fire`, `emoji rocket`).
#[derive(Default)]
pub struct EmojiProvider;

impl SearchProvider for EmojiProvider {
    fn search(&self, query: &str) -> Vec<(u32, Found)> {
        // Fast path: avoid scanning unless query starts with `:` or `emoji`
        let b0 = query.as_bytes().first().copied().unwrap_or(0);
        if b0 != b':' && !b0.eq_ignore_ascii_case(&b'e') {
            return Vec::new();
        }
        emoji::search(query)
            .into_iter()
            .take(4)
            .map(|(s, em)| {
                (
                    s,
                    Found {
                        name: format!("{} {}", em.glyph, em.name),
                        detail: "Emoji".into(),
                        target: Target::Answer(em.glyph.into()),
                    },
                )
            })
            .collect()
    }
}

/// Provider for Win32 window snapping (`snap left`, `snap center`, etc.).
#[derive(Default)]
pub struct SnapProvider;

impl SearchProvider for SnapProvider {
    fn search(&self, query: &str) -> Vec<(u32, Found)> {
        snap::search(query)
            .into_iter()
            .take(4)
            .map(|(s, sp)| {
                (
                    s,
                    Found {
                        name: sp.title.into(),
                        detail: "Window Snap".into(),
                        target: Target::QuickAction(format!("snap:{}", sp.id)),
                    },
                )
            })
            .collect()
    }
}

/// Provider for WinRT Screen OCR (`ocr`, `screen ocr`).
#[derive(Default)]
pub struct OcrProvider;

impl SearchProvider for OcrProvider {
    fn search(&self, query: &str) -> Vec<(u32, Found)> {
        let q = query.trim();
        if q.eq_ignore_ascii_case("ocr")
            || q.eq_ignore_ascii_case("screen ocr")
            || q.get(..4).is_some_and(|p| p.eq_ignore_ascii_case("ocr "))
        {
            vec![(
                1,
                Found {
                    name: "Screen OCR (Copy screen text)".into(),
                    detail: "Tools · OCR".into(),
                    target: Target::QuickAction("ocr:screen".into()),
                },
            )]
        } else {
            Vec::new()
        }
    }
}

/// Provider for Clipboard Paste Deck (`deck push <text>`, `deck`, `deck pop`, `deck together`, `deck clear`).
#[derive(Default)]
pub struct PasteDeckProvider {
    pub deck: PasteDeck,
}

impl SearchProvider for PasteDeckProvider {
    fn search(&self, query: &str) -> Vec<(u32, Found)> {
        let q = query.trim();
        let is_deck = q.eq_ignore_ascii_case("deck") || q.get(..5).is_some_and(|p| p.eq_ignore_ascii_case("deck "));
        if !is_deck {
            return Vec::new();
        }
        let arg = q.get(4..).unwrap_or("").trim();
        let queued = format!("{} queued", self.deck.len());
        if let Some(rest) = arg.get(..5).filter(|p| p.eq_ignore_ascii_case("push ")).and_then(|_| arg.get(5..)).map(str::trim).filter(|s| !s.is_empty()) {
            return vec![(
                1,
                Found {
                    name: format!("Paste Deck: Queue \"{rest}\""),
                    detail: queued,
                    target: Target::QuickAction(format!("deck:push:{rest}")),
                },
            )];
        }
        vec![
            (2, Found { name: "Paste Deck: Copy Next".into(), detail: queued.clone(), target: Target::QuickAction("deck:pop".into()) }),
            (3, Found { name: "Paste Deck: Paste Together".into(), detail: queued.clone(), target: Target::QuickAction("deck:together".into()) }),
            (4, Found { name: "Paste Deck: Clear".into(), detail: queued, target: Target::QuickAction("deck:clear".into()) }),
        ]
    }
}
