//! SSH host discovery from `~/.ssh/config` adapted from Switchblade (`src/ssh/ssh_hosts.blood`).

use std::path::{Path, PathBuf};

use crate::search::score;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SshHost {
    pub alias: String,
    pub hostname: Option<String>,
    pub user: Option<String>,
}

/// Default path to the user's `~/.ssh/config`.
pub fn default_config_path() -> Option<PathBuf> {
    std::env::var_os("USERPROFILE").map(|h| PathBuf::from(h).join(".ssh").join("config"))
}

/// Parses concrete `Host` entries from an OpenSSH config file (skipping wildcards `*`/`?`/`!`).
pub fn parse_config(text: &str) -> Vec<SshHost> {
    let mut hosts: Vec<SshHost> = Vec::new();
    let mut active_indices: Vec<usize> = Vec::new();

    for raw_line in text.lines() {
        let line = raw_line.split('#').next().unwrap_or("").trim();
        if line.is_empty() {
            continue;
        }
        let mut parts = line.split_whitespace();
        let Some(key) = parts.next() else { continue };
        if key.eq_ignore_ascii_case("Host") {
            active_indices.clear();
            for pat in parts {
                if pat.contains('*') || pat.contains('?') || pat.starts_with('!') {
                    continue;
                }
                if let Some(pos) = hosts.iter().position(|h| h.alias.eq_ignore_ascii_case(pat)) {
                    active_indices.push(pos);
                } else {
                    hosts.push(SshHost { alias: pat.to_string(), hostname: None, user: None });
                    active_indices.push(hosts.len() - 1);
                }
            }
        } else if key.eq_ignore_ascii_case("HostName") {
            if let Some(val) = parts.next() {
                for &idx in &active_indices {
                    hosts[idx].hostname = Some(val.to_string());
                }
            }
        } else if key.eq_ignore_ascii_case("User") {
            if let Some(val) = parts.next() {
                for &idx in &active_indices {
                    hosts[idx].user = Some(val.to_string());
                }
            }
        }
    }
    hosts
}

/// Loads SSH hosts from `path` (returns empty vector if absent/unreadable).
pub fn load_hosts(path: &Path) -> Vec<SshHost> {
    std::fs::read_to_string(path).map(|s| parse_config(&s)).unwrap_or_default()
}

/// Matches SSH hosts when the query starts with `ssh ` or matches an alias.
pub fn search<'a>(hosts: &'a [SshHost], query: &str) -> Vec<(u32, &'a SshHost)> {
    let trimmed = query.trim();
    if trimmed.is_empty() {
        return Vec::new();
    }
    let (prefix_ssh, needle) = if let Some(rest) = trimmed.strip_prefix("ssh ").or_else(|| trimmed.strip_prefix("SSH ")) {
        (true, rest.trim())
    } else if trimmed.eq_ignore_ascii_case("ssh") {
        (true, "")
    } else {
        (false, trimmed)
    };

    let mut out = Vec::new();
    for h in hosts {
        if prefix_ssh && needle.is_empty() {
            out.push((4, h));
            continue;
        }
        let s = score(&h.alias, needle)
            .into_iter()
            .chain(h.hostname.as_deref().and_then(|hn| score(hn, needle)).map(|v| v + 6))
            .min();
        if let Some(v) = s {
            out.push((if prefix_ssh { v + 2 } else { v + 12 }, h));
        }
    }
    out.sort_by_key(|(s, _)| *s);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_ssh_config_and_skips_wildcards() {
        let cfg = r#"
# Comment
Host *
    ServerAliveInterval 60

Host nas prod-web
    HostName 10.0.0.5
    User alberto

Host devbox
    HostName dev.example.local
"#;
        let hosts = parse_config(cfg);
        assert_eq!(hosts.len(), 3);
        assert_eq!(hosts[0].alias, "nas");
        assert_eq!(hosts[0].hostname.as_deref(), Some("10.0.0.5"));
        assert_eq!(hosts[0].user.as_deref(), Some("alberto"));
        assert_eq!(hosts[2].alias, "devbox");
    }

    #[test]
    fn ssh_prefix_ranks_hosts_at_top() {
        let hosts = parse_config("Host nas\n  HostName 192.168.1.10\n");
        let hits = search(&hosts, "ssh nas");
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].1.alias, "nas");
        assert!(hits[0].0 < 10);
    }
}
