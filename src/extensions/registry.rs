//! Discovers user extensions (`data/extensions/<slug>/switchblade.toml` or
//! `manifest.toml`, `data/providers.d/*.toml`) and merges them with bundled packs.

use std::collections::HashSet;
use std::path::Path;

use super::bundled;
use super::manifest::{self, Command, Pack};
use crate::log;
use crate::search::score;

/// A matched extension command ready to display in Search or execute.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MatchedCommand {
    pub score: u32,
    pub command: Command,
    pub arg: String,
}

/// Holds loaded packs (user overrides first, then bundled defaults).
#[derive(Clone, Debug, Default)]
pub struct Registry {
    pub packs: Vec<Pack>,
}

impl Registry {
    /// Loads user extensions from `data_dir` and appends non-shadowed bundled packs.
    pub fn load(data_dir: &Path) -> Self {
        let mut packs = Vec::new();
        let mut seen = HashSet::new();

        // 1. data/extensions/<slug>/{switchblade.toml, manifest.toml}
        let ext_dir = data_dir.join("extensions");
        if let Ok(entries) = std::fs::read_dir(&ext_dir) {
            for entry in entries.flatten() {
                let path = entry.path();
                if !path.is_dir() {
                    continue;
                }
                let file = ["switchblade.toml", "manifest.toml"]
                    .iter()
                    .map(|n| path.join(n))
                    .find(|p| p.is_file());
                let Some(file) = file else { continue };
                match std::fs::read_to_string(&file).map_err(|e| e.to_string()).and_then(|s| manifest::parse(&s, Some(path.clone()))) {
                    Ok(pack) => {
                        if seen.insert(pack.slug.clone()) {
                            packs.push(pack);
                        }
                    }
                    Err(e) => log::debug(&format!("skipping extension {}: {e}", file.display())),
                }
            }
        }

        // 2. data/providers.d/*.toml
        let prov_dir = data_dir.join("providers.d");
        if let Ok(entries) = std::fs::read_dir(&prov_dir) {
            for entry in entries.flatten() {
                let file = entry.path();
                if file.extension().and_then(|e| e.to_str()) != Some("toml") || !file.is_file() {
                    continue;
                }
                match std::fs::read_to_string(&file).map_err(|e| e.to_string()).and_then(|s| manifest::parse(&s, file.parent().map(Path::to_path_buf))) {
                    Ok(pack) => {
                        if seen.insert(pack.slug.clone()) {
                            packs.push(pack);
                        }
                    }
                    Err(e) => log::debug(&format!("skipping provider {}: {e}", file.display())),
                }
            }
        }

        // 3. Bundled packs (shadowed by any user pack with the same slug)
        for pack in bundled::packs() {
            if seen.insert(pack.slug.clone()) {
                packs.push(pack);
            }
        }

        Self { packs }
    }

    /// Finds a command by its `<slug>:<name>` id.
    pub fn find(&self, id: &str) -> Option<&Command> {
        let (slug, name) = id.split_once(':')?;
        self.packs.iter().find(|p| p.slug == slug)?.commands.iter().find(|c| c.name == name)
    }

    /// Matches `query` against all registered commands.
    /// Supports both `<keyword> <arg>` (e.g. `gh rust`) and title/keyword fuzzy search.
    pub fn search(&self, query: &str) -> Vec<MatchedCommand> {
        let trimmed = query.trim();
        if trimmed.is_empty() {
            return Vec::new();
        }
        let (head, rest) = trimmed.split_once(char::is_whitespace).map_or((trimmed, ""), |(h, r)| (h, r.trim()));
        let mut out = Vec::new();

        for pack in &self.packs {
            for cmd in &pack.commands {
                // Exact keyword trigger (`gh my-repo` or `gh`)
                if let Some(kw) = &cmd.keyword {
                    if kw.eq_ignore_ascii_case(head) {
                        out.push(MatchedCommand { score: 2, command: cmd.clone(), arg: rest.to_string() });
                        continue;
                    }
                }
                // Match title, pack title, or keywords when no argument split is needed
                let best = score(&cmd.title, trimmed)
                    .into_iter()
                    .chain(score(&cmd.pack_title, trimmed).map(|s| s + 8))
                    .chain(cmd.keywords.iter().filter_map(|k| score(k, trimmed)).map(|s| s + 5))
                    .min();
                if let Some(s) = best {
                    out.push(MatchedCommand { score: s + 3, command: cmd.clone(), arg: String::new() });
                }
            }
        }
        out.sort_by_key(|m| m.score);
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keyword_prefix_passes_argument_to_quicklink() {
        let reg = Registry { packs: bundled::packs() };
        let hits = reg.search("gh switchblade");
        assert!(!hits.is_empty());
        assert_eq!(hits[0].command.id(), "quicklinks:github-search");
        assert_eq!(hits[0].arg, "switchblade");
    }

    #[test]
    fn user_pack_shadows_bundled_pack_by_slug() {
        let dir = std::env::temp_dir().join(format!("pixelperch-ext-test-{}", std::process::id()));
        let pack_dir = dir.join("extensions").join("quicklinks");
        std::fs::create_dir_all(&pack_dir).unwrap();
        std::fs::write(
            pack_dir.join("switchblade.toml"),
            "schema = 1\nslug = \"quicklinks\"\ntitle = \"Custom Links\"\n\n[[commands]]\nname = \"me\"\ntitle = \"My Site\"\nkeyword = \"me\"\nurl = \"https://example.org/{arg}\"\narg = \"Path\"\n",
        )
        .unwrap();
        let reg = Registry::load(&dir);
        let hits = reg.search("me docs");
        assert_eq!(hits[0].command.id(), "quicklinks:me");
        assert!(reg.find("quicklinks:github-search").is_none(), "bundled pack was shadowed");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
