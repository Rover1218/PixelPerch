//! Built-in cross-platform Tier 0 starter packs adapted from Switchblade
//! (`src/extensions/ext_bundled.blood`). User packs with the same `slug`
//! cleanly shadow these defaults.

use std::path::Path;

use super::manifest::{self, Pack};

const AI_BUNDLED_TOML: &str = r#"
schema = 1
slug = "ai"
title = "AI Commands"
subtitle = "Rewrite or explain text using local (zero-credit) or configured OpenAI-compatible AI"

[[commands]]
name = "fix-spelling-grammar"
title = "Fix Grammar"
subtitle = "Correct text using local or configured AI"
keyword = "fix"
keywords = ["ai", "spelling", "grammar", "typo", "proofread", "correct"]
mode = "result"
input = "clipboard"
prompt = """
Fix the spelling and grammar of the text below. Keep its meaning, tone, language and formatting. Reply with only the corrected text: no explanations, no quotes.

{arg}"""

[[commands.arguments]]
name = "arg"
placeholder = "Text (defaults to clipboard)"
optional = true

[[commands]]
name = "make-shorter"
title = "Make Shorter"
subtitle = "Rewrite text more concisely"
keyword = "shorten"
keywords = ["ai", "shorter", "concise", "condense", "rewrite"]
mode = "result"
input = "clipboard"
prompt = """
Rewrite the text below so it is shorter and more concise. Keep its meaning, tone and language. Reply with only the rewritten text: no explanations, no quotes.

{arg}"""

[[commands.arguments]]
name = "arg"
placeholder = "Text (defaults to clipboard)"
optional = true

[[commands]]
name = "explain"
title = "Explain Text"
subtitle = "Explain text in plain words"
keyword = "explain"
keywords = ["ai", "meaning", "understand", "describe"]
mode = "result"
input = "clipboard"
prompt = """
Explain the text below in plain words. Be concise.

{arg}"""

[[commands.arguments]]
name = "arg"
placeholder = "Text (defaults to clipboard)"
optional = true
"#;

const QUICKLINKS_BUNDLED_TOML: &str = r#"
schema = 1
slug = "quicklinks"
title = "Quicklinks"
subtitle = "Search GitHub, MDN, Rust docs, Wikipedia and Google Translate"

[[commands]]
name = "github-search"
title = "Search GitHub"
subtitle = "Search repositories and code on GitHub"
keyword = "gh"
keywords = ["github", "repo", "code"]
url = "https://github.com/search?q={arg}"
arg = "GitHub query"

[[commands]]
name = "rust-docs"
title = "Search Rust Docs"
subtitle = "Search docs.rs crates and symbols"
keyword = "rs"
keywords = ["rust", "cargo", "crate", "docs"]
url = "https://docs.rs/releases/search?query={arg}"
arg = "Crate or symbol"

[[commands]]
name = "translate"
title = "Translate"
subtitle = "Open Google Translate for query or clipboard"
keyword = "tr"
keywords = ["translate", "traduttore", "language"]
url = "https://translate.google.com/?sl=auto&tl=en&text={arg}"

[[commands.arguments]]
name = "arg"
placeholder = "Text to translate"
optional = true

[[commands]]
name = "wikipedia"
title = "Search Wikipedia"
subtitle = "Look up an article on Wikipedia"
keyword = "wiki"
keywords = ["wikipedia", "encyclopedia", "lookup"]
url = "https://en.wikipedia.org/wiki/Special:Search?search={arg}"
arg = "Article"

[[commands]]
name = "define"
title = "Define Word"
subtitle = "Look up definition on Wiktionary"
keyword = "def"
keywords = ["dictionary", "define", "meaning", "dizionario"]
url = "https://en.wiktionary.org/wiki/{arg}"
arg = "Word"
"#;

const SPEEDTEST_BUNDLED_TOML: &str = r#"
schema = 1
slug = "speedtest"
title = "Speedtest"
subtitle = "Measure network download, upload & latency"

[capabilities]
exec = true

[[commands]]
name = "run"
title = "Run Speedtest"
subtitle = "Measure download, upload & latency via speedtest CLI"
keyword = "speedtest"
keywords = ["speed", "bandwidth", "latency", "ping", "mbps", "network"]
argv = ["speedtest", "--format=human-readable"]
"#;

const HEX_BUNDLED_TOML: &str = r#"
schema = 1
slug = "hex"
title = "Hex"
subtitle = "Voice dictation, meeting recording & transcripts"

[capabilities]
exec = true
clipboard_write = true

[[commands]]
name = "toggle-dictation"
title = "Toggle Dictation"
subtitle = "Start or stop voice dictation"
keyword = "dictate"
keywords = ["hex", "voice", "speech", "microphone", "dictation"]
argv = ["hex", "dictation", "toggle"]

[[commands]]
name = "record-meeting"
title = "Record Meeting"
subtitle = "Record microphone and system audio"
keyword = "rec"
keywords = ["hex", "meeting", "transcribe", "call", "audio"]
argv = ["hex", "meetings", "record", "--title", "{title}"]

[[commands.arguments]]
name = "title"
placeholder = "Meeting title (optional)"
optional = true
"#;

const DEADBOLT_BUNDLED_TOML: &str = r#"
schema = 1
slug = "deadbolt"
title = "Deadbolt"
subtitle = "Local-first password vault lock & status controls"

[capabilities]
exec = true
sensitive = true

[[commands]]
name = "lock"
title = "Lock Vault"
subtitle = "Lock all open vaults immediately"
keyword = "dblock"
keywords = ["deadbolt", "vault", "lock", "password", "security"]
argv = ["deadbolt", "lock"]

[[commands]]
name = "status"
title = "Vault Status"
subtitle = "Check the daemon and vault lock state"
keyword = "dbstat"
keywords = ["deadbolt", "vault", "status", "security"]
argv = ["deadbolt", "status"]
"#;

/// True when `bin` resolves on `PATH` (checking `.exe` / `.cmd` / `.bat` on Windows).
pub fn has_cli(bin: &str) -> bool {
    let Some(path_var) = std::env::var_os("PATH") else { return false };
    for dir in std::env::split_paths(&path_var) {
        for ext in ["", ".exe", ".cmd", ".bat"] {
            let candidate = dir.join(format!("{bin}{ext}"));
            if Path::new(&candidate).is_file() {
                return true;
            }
        }
    }
    false
}

/// Loads all compiled-in starter packs available on this machine.
pub fn packs() -> Vec<Pack> {
    let mut out = Vec::new();
    for (toml_str, cli_gate) in [
        (AI_BUNDLED_TOML, None),
        (QUICKLINKS_BUNDLED_TOML, None),
        (SPEEDTEST_BUNDLED_TOML, Some("speedtest")),
        (HEX_BUNDLED_TOML, Some("hex")),
        (DEADBOLT_BUNDLED_TOML, Some("deadbolt")),
    ] {
        if cli_gate.is_some_and(|bin| !has_cli(bin)) {
            continue;
        }
        if let Ok(pack) = manifest::parse(toml_str, None) {
            out.push(pack);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_bundled_manifests_parse_cleanly() {
        for (name, raw) in [
            ("ai", AI_BUNDLED_TOML),
            ("quicklinks", QUICKLINKS_BUNDLED_TOML),
            ("speedtest", SPEEDTEST_BUNDLED_TOML),
            ("hex", HEX_BUNDLED_TOML),
            ("deadbolt", DEADBOLT_BUNDLED_TOML),
        ] {
            let pack = manifest::parse(raw, None).unwrap_or_else(|e| panic!("{name}: {e}"));
            assert!(!pack.commands.is_empty(), "{name}");
        }
    }
}
