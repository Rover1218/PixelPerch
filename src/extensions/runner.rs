//! Safe execution engine for Tier 0 extension commands (`url`, `argv`, `prompt`).
//!
//! AI `prompt` commands explicitly support **zero-credit / local OpenAI-compatible**
//! endpoints (Ollama `127.0.0.1:11434`, LM Studio `127.0.0.1:1234`, llama.cpp,
//! OpenCode) without requiring paid API keys.

use std::os::windows::process::CommandExt;
use std::process::{Command as ProcessCommand, Stdio};
use std::time::{Duration, Instant};

use crate::net::url_encode;

const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const MAX_OUTPUT_BYTES: usize = 64 * 1024;
const DEFAULT_TIMEOUT_MS: u64 = 15_000;

/// Allowed URL schemes for Tier 0 `url` commands (blocks `javascript:`, `file:`, etc.).
const SAFE_URL_SCHEMES: [&str; 6] = ["https://", "http://", "mailto:", "ms-settings:", "vscode://", "obsidian://"];

/// Context values available for placeholder expansion.
#[derive(Clone, Debug, Default)]
pub struct ExpandCtx<'a> {
    pub arg_name: &'a str,
    pub arg: &'a str,
    pub optional: bool,
    pub clipboard: &'a str,
    pub selection: &'a str,
}

/// Expands RFC-3986 percent-encoded placeholders in a `url` template and validates its scheme.
pub fn expand_url(template: &str, ctx: &ExpandCtx<'_>) -> Result<String, String> {
    let mut out = template.to_string();
    let encoded_arg = url_encode(ctx.arg);
    let encoded_clip = url_encode(ctx.clipboard);
    let encoded_sel = url_encode(ctx.selection);

    out = out.replace("{arg}", &encoded_arg);
    out = out.replace("{query}", &encoded_arg);
    if !ctx.arg_name.is_empty() {
        out = out.replace(&format!("{{{}}}", ctx.arg_name), &encoded_arg);
    }
    out = out.replace("{clipboard}", &encoded_clip);
    out = out.replace("{selection}", &encoded_sel);

    let lower = out.to_ascii_lowercase();
    if !SAFE_URL_SCHEMES.iter().any(|s| lower.starts_with(s)) {
        return Err(format!("disallowed URL scheme in {out:?}"));
    }
    Ok(out)
}

/// Expands `argv` directly (never through a shell).
/// Matches Switchblade semantics: an empty optional standalone `{arg}` / `{<name>}`
/// drops that element AND a directly preceding `--flag`.
pub fn expand_argv(argv: &[String], ctx: &ExpandCtx<'_>) -> Vec<String> {
    let named_tok = if ctx.arg_name.is_empty() { String::new() } else { format!("{{{}}}", ctx.arg_name) };
    let mut out: Vec<String> = Vec::with_capacity(argv.len());
    for elem in argv {
        let is_standalone_arg = elem == "{arg}" || elem == "{query}" || (!named_tok.is_empty() && elem == &named_tok);
        if is_standalone_arg && ctx.optional && ctx.arg.trim().is_empty() {
            if out.last().is_some_and(|prev| prev.starts_with('-')) {
                out.pop();
            }
            continue;
        }
        let mut s = elem.replace("{arg}", ctx.arg).replace("{query}", ctx.arg);
        if !named_tok.is_empty() {
            s = s.replace(&named_tok, ctx.arg);
        }
        s = s.replace("{clipboard}", ctx.clipboard).replace("{selection}", ctx.selection);
        out.push(s);
    }
    out
}

/// Runs a direct executable without invoking `cmd.exe` or a shell, enforcing a timeout and output cap.
pub fn run_argv(argv: &[String], timeout_ms: u64) -> Result<String, String> {
    let (program, args) = argv.split_first().ok_or_else(|| "empty argv".to_string())?;
    let mut child = ProcessCommand::new(program)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
        .map_err(|e| format!("failed to spawn {program:?}: {e}"))?;

    let deadline = Instant::now() + Duration::from_millis(timeout_ms.max(100));
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                let output = child.wait_with_output().map_err(|e| format!("read output failed: {e}"))?;
                let mut bytes = output.stdout;
                if bytes.is_empty() {
                    bytes = output.stderr;
                }
                bytes.truncate(MAX_OUTPUT_BYTES);
                let text = String::from_utf8_lossy(&bytes).trim().to_string();
                if status.success() {
                    return Ok(text);
                }
                return Err(format!("{program} exited with {}: {text}", status.code().unwrap_or(-1)));
            }
            Ok(None) => {
                if Instant::now() >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(format!("{program} timed out after {timeout_ms}ms"));
                }
                std::thread::sleep(Duration::from_millis(15));
            }
            Err(e) => return Err(format!("wait failed: {e}")),
        }
    }
}

/// Configuration for AI `prompt` commands. Defaults to local zero-credit Ollama.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AiEndpoint {
    pub base_url: String,
    pub model: String,
    pub api_key: Option<String>,
}

impl AiEndpoint {
    /// Resolves AI endpoint from environment, defaulting to local zero-credit Ollama
    /// (`http://127.0.0.1:11434/v1`) so agents and users without API credits work out of the box.
    pub fn from_env() -> Self {
        let base_url = std::env::var("PIXELPERCH_AI_BASE_URL")
            .or_else(|_| std::env::var("OPENAI_BASE_URL"))
            .unwrap_or_else(|_| "http://127.0.0.1:11434/v1".into());
        let model = std::env::var("PIXELPERCH_AI_MODEL")
            .or_else(|_| std::env::var("OLLAMA_MODEL"))
            .unwrap_or_else(|_| "qwen2.5:3b".into());
        let api_key = std::env::var("PIXELPERCH_AI_API_KEY")
            .or_else(|_| std::env::var("OPENAI_API_KEY"))
            .ok()
            .filter(|k| !k.trim().is_empty());
        Self { base_url, model, api_key }
    }

    pub fn is_local_zero_credit(&self) -> bool {
        let low = self.base_url.to_ascii_lowercase();
        low.starts_with("http://127.0.0.1") || low.starts_with("http://localhost") || low.starts_with("http://[::1]")
    }
}

/// Expands a prompt template using argument, selection, or clipboard fallback.
pub fn expand_prompt(template: &str, ctx: &ExpandCtx<'_>) -> String {
    let effective = if !ctx.arg.trim().is_empty() {
        ctx.arg
    } else if !ctx.selection.trim().is_empty() {
        ctx.selection
    } else {
        ctx.clipboard
    };
    template
        .replace("{arg}", effective)
        .replace("{query}", effective)
        .replace("{selection}", effective)
        .replace("{clipboard}", ctx.clipboard)
}

/// Executes an AI prompt against a local zero-credit or remote OpenAI-compatible `/chat/completions` endpoint.
pub fn run_ai_prompt(prompt: &str, ep: &AiEndpoint) -> Result<String, String> {
    if !ep.is_local_zero_credit() && ep.api_key.is_none() {
        return Err("Remote AI endpoint requires PIXELPERCH_AI_API_KEY (or use local Ollama at http://127.0.0.1:11434/v1 for zero-credit mode)".into());
    }
    let url = format!("{}/chat/completions", ep.base_url.trim_end_matches('/'));
    let body = serde_json::json!({
        "model": ep.model,
        "messages": [{"role": "user", "content": prompt}],
        "temperature": 0.2
    });
    let payload = serde_json::to_string(&body).map_err(|e| e.to_string())?;
    let mut args = vec![
        "curl.exe".to_string(),
        "-sS".into(),
        "--max-time".into(),
        "12".into(),
        "-H".into(),
        "Content-Type: application/json".into(),
    ];
    if let Some(key) = &ep.api_key {
        args.push("-H".into());
        args.push(format!("Authorization: Bearer {key}"));
    }
    args.push("-d".into());
    args.push(payload);
    args.push(url);

    let raw = run_argv(&args, DEFAULT_TIMEOUT_MS)?;
    let parsed: serde_json::Value = serde_json::from_str(&raw).map_err(|e| format!("AI response is not valid JSON: {e}"))?;
    if let Some(content) = parsed["choices"][0]["message"]["content"].as_str() {
        return Ok(content.trim().to_string());
    }
    if let Some(err) = parsed["error"]["message"].as_str() {
        return Err(format!("AI endpoint error: {err}"));
    }
    Err("AI endpoint returned no message content".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn expands_url_and_blocks_unsafe_schemes() {
        let ctx = ExpandCtx { arg_name: "q", arg: "hello world & more", optional: false, clipboard: "clip", selection: "" };
        let url = expand_url("https://example.com/?q={q}&c={clipboard}", &ctx).unwrap();
        assert_eq!(url, "https://example.com/?q=hello%20world%20%26%20more&c=clip");
        assert!(expand_url("javascript:alert(1)", &ctx).is_err());
        assert!(expand_url("file:///C:/Windows/win.ini", &ctx).is_err());
    }

    #[test]
    fn expands_argv_and_drops_preceding_flag_for_empty_optional_arg() {
        let argv = vec!["hex".into(), "meetings".into(), "record".into(), "--title".into(), "{title}".into()];
        let empty = ExpandCtx { arg_name: "title", arg: "", optional: true, clipboard: "", selection: "" };
        assert_eq!(expand_argv(&argv, &empty), vec!["hex", "meetings", "record"]);

        let filled = ExpandCtx { arg_name: "title", arg: "Standup", optional: true, clipboard: "", selection: "" };
        assert_eq!(expand_argv(&argv, &filled), vec!["hex", "meetings", "record", "--title", "Standup"]);
    }

    #[test]
    fn ai_endpoint_defaults_to_local_zero_credit_ollama() {
        let ep = AiEndpoint { base_url: "http://127.0.0.1:11434/v1".into(), model: "qwen2.5:3b".into(), api_key: None };
        assert!(ep.is_local_zero_credit());
        let remote = AiEndpoint { base_url: "https://api.openai.com/v1".into(), model: "gpt-4o-mini".into(), api_key: None };
        assert!(!remote.is_local_zero_credit());
        assert!(run_ai_prompt("hi", &remote).is_err());
    }
}
