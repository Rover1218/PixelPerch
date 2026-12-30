//! Parser and validator for Switchblade `switchblade.toml` manifests
//! (`schema = 1` Tier 0 extensions and `schema = 2` Tier 1 WASM plugins).

use std::path::PathBuf;

use serde::Deserialize;

/// Clipboard access grant for a plugin or extension.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ClipboardGrant {
    #[default]
    None,
    Write,
    ReadWrite,
}

/// Capabilities requested by a manifest (`[capabilities]`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Capabilities {
    pub exec: bool,
    pub clipboard: ClipboardGrant,
    pub http: Vec<String>,
    pub store: bool,
    pub secrets: bool,
    pub notify: bool,
    pub open_schemes: Vec<String>,
    pub selection: bool,
    pub sensitive: bool,
    pub memory_mb: u32,
}

/// Argument specification for a Tier 0 command (`arg = "..."` or `[[commands.arguments]]`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommandArg {
    pub name: String,
    pub placeholder: String,
    pub optional: bool,
}

/// Execution target for a command.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CommandTarget {
    Url(String),
    Argv(Vec<String>),
    Prompt { template: String, input: String, mode: String },
    Wasm { module_path: PathBuf, mode: String },
}

/// A validated command contributed by a pack/plugin.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Command {
    pub pack_slug: String,
    pub pack_title: String,
    pub name: String,
    pub title: String,
    pub subtitle: String,
    pub keyword: Option<String>,
    pub keywords: Vec<String>,
    pub arg: Option<CommandArg>,
    pub target: CommandTarget,
}

impl Command {
    /// Stable identifier `<slug>:<name>`.
    pub fn id(&self) -> String {
        format!("{}:{}", self.pack_slug, self.name)
    }
}

/// A validated extension pack (`schema = 1`) or WASM plugin (`schema = 2`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Pack {
    pub schema: u32,
    pub slug: String,
    pub title: String,
    pub subtitle: String,
    pub version: String,
    pub plugin_abi: Option<u32>,
    pub capabilities: Capabilities,
    pub commands: Vec<Command>,
    pub root_dir: Option<PathBuf>,
}

#[derive(Debug, Deserialize)]
struct RawManifest {
    schema: u32,
    slug: String,
    title: String,
    #[serde(default)]
    subtitle: String,
    #[serde(default)]
    version: String,
    #[serde(default)]
    plugin_abi: Option<u32>,
    #[serde(default)]
    wasm: Option<String>,
    #[serde(default)]
    capabilities: RawCapabilities,
    #[serde(default)]
    commands: Vec<RawCommand>,
}

#[derive(Debug, Default, Deserialize)]
struct RawCapabilities {
    #[serde(default)]
    exec: bool,
    #[serde(default)]
    clipboard_write: bool,
    #[serde(default)]
    clipboard: Option<String>,
    #[serde(default)]
    http: Vec<String>,
    #[serde(default)]
    store: bool,
    #[serde(default)]
    secrets: bool,
    #[serde(default)]
    notify: bool,
    #[serde(default)]
    open: Vec<String>,
    #[serde(default)]
    selection: bool,
    #[serde(default)]
    sensitive: bool,
    #[serde(default)]
    memory_mb: Option<u32>,
}

#[derive(Debug, Deserialize)]
struct RawCommand {
    name: String,
    title: String,
    #[serde(default)]
    subtitle: String,
    #[serde(default)]
    keyword: Option<String>,
    #[serde(default)]
    keywords: Vec<String>,
    #[serde(default)]
    mode: Option<String>,
    #[serde(default)]
    input: Option<String>,
    #[serde(default)]
    arg: Option<String>,
    #[serde(default)]
    arguments: Vec<RawArgument>,
    #[serde(default)]
    url: Option<String>,
    #[serde(default)]
    argv: Option<Vec<String>>,
    #[serde(default)]
    prompt: Option<String>,
    #[serde(default)]
    applescript: Option<String>,
}

#[derive(Debug, Deserialize)]
struct RawArgument {
    name: String,
    #[serde(default)]
    placeholder: String,
    #[serde(default)]
    optional: bool,
}

/// Validates `[a-z0-9][a-z0-9_-]*` as required by Switchblade manifests.
pub fn valid_slug(s: &str) -> bool {
    let mut chars = s.chars();
    let Some(first) = chars.next() else { return false };
    (first.is_ascii_lowercase() || first.is_ascii_digit())
        && chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '_' | '-'))
}

/// Parses and validates a `switchblade.toml` string.
pub fn parse(toml_str: &str, root_dir: Option<PathBuf>) -> Result<Pack, String> {
    let raw: RawManifest = toml::from_str(toml_str).map_err(|e| format!("manifest parse error: {e}"))?;
    if !matches!(raw.schema, 1 | 2) {
        return Err(format!("unsupported manifest schema: {}", raw.schema));
    }
    if !valid_slug(&raw.slug) {
        return Err(format!("invalid slug {:?}: expected [a-z0-9][a-z0-9_-]*", raw.slug));
    }
    if raw.title.trim().is_empty() {
        return Err("manifest title must not be empty".into());
    }
    if raw.schema == 2 && raw.plugin_abi != Some(1) {
        return Err(format!("schema = 2 requires plugin_abi = 1, got {:?}", raw.plugin_abi));
    }

    let clipboard = match raw.capabilities.clipboard.as_deref() {
        Some("read_write") => ClipboardGrant::ReadWrite,
        Some("write") => ClipboardGrant::Write,
        Some("none") | None if raw.capabilities.clipboard_write => ClipboardGrant::Write,
        Some("none") | None => ClipboardGrant::None,
        Some(other) => return Err(format!("unknown clipboard capability: {other:?}")),
    };

    let capabilities = Capabilities {
        exec: raw.capabilities.exec,
        clipboard,
        http: raw.capabilities.http,
        store: raw.capabilities.store,
        secrets: raw.capabilities.secrets,
        notify: raw.capabilities.notify,
        open_schemes: raw.capabilities.open,
        selection: raw.capabilities.selection,
        sensitive: raw.capabilities.sensitive,
        memory_mb: raw.capabilities.memory_mb.unwrap_or(16).clamp(16, 64),
    };

    let wasm_path = if raw.schema == 2 {
        let rel = raw.wasm.as_deref().unwrap_or("plugin.wasm");
        Some(root_dir.as_ref().map_or_else(|| PathBuf::from(rel), |d| d.join(rel)))
    } else {
        None
    };

    let mut commands = Vec::with_capacity(raw.commands.len());
    for c in raw.commands {
        if !valid_slug(&c.name) {
            return Err(format!("invalid command name {:?} in pack {}", c.name, raw.slug));
        }
        // Skip macOS-only applescript commands cleanly on Windows instead of failing the pack.
        if c.applescript.is_some() && c.url.is_none() && c.argv.is_none() && c.prompt.is_none() && raw.schema == 1 {
            continue;
        }
        let arg = if let Some(first) = c.arguments.into_iter().next() {
            Some(CommandArg { name: first.name, placeholder: first.placeholder, optional: first.optional })
        } else {
            c.arg.map(|placeholder| CommandArg { name: "arg".into(), placeholder, optional: false })
        };

        let target = if raw.schema == 2 {
            CommandTarget::Wasm {
                module_path: wasm_path.clone().unwrap_or_else(|| PathBuf::from("plugin.wasm")),
                mode: c.mode.unwrap_or_else(|| "view".into()),
            }
        } else {
            let count = usize::from(c.url.is_some()) + usize::from(c.argv.is_some()) + usize::from(c.prompt.is_some());
            if count != 1 {
                return Err(format!("command {}:{} must specify exactly one of url, argv, or prompt", raw.slug, c.name));
            }
            if let Some(url) = c.url {
                CommandTarget::Url(url)
            } else if let Some(argv) = c.argv {
                if argv.is_empty() {
                    return Err(format!("command {}:{} has empty argv", raw.slug, c.name));
                }
                CommandTarget::Argv(argv)
            } else if let Some(prompt) = c.prompt {
                CommandTarget::Prompt {
                    template: prompt,
                    input: c.input.unwrap_or_else(|| "clipboard".into()),
                    mode: c.mode.unwrap_or_else(|| "result".into()),
                }
            } else {
                unreachable!()
            }
        };

        commands.push(Command {
            pack_slug: raw.slug.clone(),
            pack_title: raw.title.clone(),
            name: c.name,
            title: c.title,
            subtitle: c.subtitle,
            keyword: c.keyword,
            keywords: c.keywords,
            arg,
            target,
        });
    }

    Ok(Pack {
        schema: raw.schema,
        slug: raw.slug,
        title: raw.title,
        subtitle: raw.subtitle,
        version: raw.version,
        plugin_abi: raw.plugin_abi,
        capabilities,
        commands,
        root_dir,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_tier0_url_and_argv_commands() {
        let toml = r#"
schema = 1
slug = "demo-pack"
title = "Demo Pack"

[[commands]]
name = "open-site"
title = "Open Demo Site"
url = "https://example.com/?q={arg}"
arg = "Search query"

[[commands]]
name = "ping-host"
title = "Ping Host"
argv = ["ping", "-n", "1", "{host}"]

[[commands.arguments]]
name = "host"
placeholder = "Hostname"
optional = false
"#;
        let pack = parse(toml, None).unwrap();
        assert_eq!(pack.slug, "demo-pack");
        assert_eq!(pack.commands.len(), 2);
        assert_eq!(pack.commands[0].arg.as_ref().unwrap().name, "arg");
        assert_eq!(pack.commands[1].arg.as_ref().unwrap().name, "host");
    }

    #[test]
    fn parses_schema2_wasm_manifest_and_validates_abi() {
        let toml = r#"
schema = 2
plugin_abi = 1
slug = "uuid"
title = "UUID"
version = "0.1.0"

[capabilities]
clipboard = "write"
notify = true
memory_mb = 32

[[commands]]
name = "paste"
title = "Paste UUID"
mode = "no-view"
"#;
        let pack = parse(toml, Some(PathBuf::from("C:\\ext\\uuid"))).unwrap();
        assert_eq!(pack.schema, 2);
        assert_eq!(pack.capabilities.clipboard, ClipboardGrant::Write);
        assert_eq!(pack.capabilities.memory_mb, 32);
        assert!(matches!(pack.commands[0].target, CommandTarget::Wasm { .. }));
    }

    #[test]
    fn rejects_invalid_slug_and_bad_schema() {
        assert!(!valid_slug(""));
        assert!(!valid_slug("Upper"));
        assert!(!valid_slug("-bad"));
        assert!(valid_slug("good-slug_1"));
        let bad = "schema = 9\nslug = \"x\"\ntitle = \"X\"";
        assert!(parse(bad, None).is_err());
    }
}
