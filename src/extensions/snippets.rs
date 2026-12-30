//! Snippets and text templates adapted from Switchblade (`src/snippets/`).
//! Stored in `data/snippets.json` via `kept.rs`.

use std::path::Path;

use chrono::Local;
use serde::{Deserialize, Serialize};

use crate::kept;
use crate::search::score;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Snippet {
    pub name: String,
    pub keyword: String,
    pub body: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct SnippetStore {
    pub items: Vec<Snippet>,
}

impl SnippetStore {
    pub fn load(path: &Path) -> Self {
        let store: Self = kept::load(path);
        if store.items.is_empty() && !path.exists() {
            Self::defaults()
        } else {
            store
        }
    }

    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        kept::save(path, self)
    }

    /// Starter snippets available out of the box until customized.
    pub fn defaults() -> Self {
        Self {
            items: vec![
                Snippet { name: "ISO Date".into(), keyword: ";date".into(), body: "{date}".into() },
                Snippet { name: "Local Time".into(), keyword: ";time".into(), body: "{time}".into() },
                Snippet { name: "Timestamp".into(), keyword: ";now".into(), body: "{date} {time}".into() },
                Snippet { name: "Shrug".into(), keyword: ";shrug".into(), body: r"¯\_(ツ)_/¯".into() },
            ],
        }
    }

    /// Expands `{date}`, `{time}`, `{clipboard}` placeholders in a snippet body.
    pub fn expand(body: &str, clipboard: &str) -> String {
        let now = Local::now();
        body.replace("{date}", &now.format("%Y-%m-%d").to_string())
            .replace("{time}", &now.format("%H:%M").to_string())
            .replace("{clipboard}", clipboard)
    }

    /// Matches snippets by exact keyword or fuzzy name/keyword.
    pub fn search(&self, query: &str) -> Vec<(u32, &Snippet)> {
        let q = query.trim();
        if q.is_empty() {
            return Vec::new();
        }
        let mut hits: Vec<(u32, &Snippet)> = self
            .items
            .iter()
            .filter_map(|s| {
                if s.keyword.eq_ignore_ascii_case(q) {
                    return Some((1, s));
                }
                let best = score(&s.keyword, q).into_iter().chain(score(&s.name, q).map(|v| v + 4)).min()?;
                Some((best + 3, s))
            })
            .collect();
        hits.sort_by_key(|(s, _)| *s);
        hits
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn expands_date_time_and_clipboard_tokens() {
        let out = SnippetStore::expand("On {date} at {time}: {clipboard}", "hello");
        assert!(out.starts_with("On 20"));
        assert!(out.ends_with(": hello"));
    }

    #[test]
    fn matches_exact_keyword_first() {
        let store = SnippetStore::defaults();
        let hits = store.search(";shrug");
        assert_eq!(hits[0].1.name, "Shrug");
        assert_eq!(hits[0].0, 1);
    }
}
