//! Single Source of Truth (SSOT) facade (`ExtensionHub`) that owns all
//! `SearchProvider` instances and dispatches execution for extension,
//! snippet, SSH, and quick-action targets.

use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, Mutex, OnceLock};

use windows::Win32::Foundation::HWND;

use crate::clipboard::watch::{Payload, write};
use crate::config::data_dir;
use crate::controls::system;
use crate::log;
use crate::search::{Found, Target};

/// Per-plugin-slug lock serializing concurrent runs so KV/secrets persistence never races.
fn plugin_lock(slug: &str) -> Arc<Mutex<()>> {
    static LOCKS: OnceLock<Mutex<HashMap<String, Arc<Mutex<()>>>>> = OnceLock::new();
    let map = LOCKS.get_or_init(|| Mutex::new(HashMap::new()));
    let mut guard = map.lock().unwrap_or_else(|e| e.into_inner());
    guard.entry(slug.to_string()).or_insert_with(|| Arc::new(Mutex::new(()))).clone()
}

#[derive(Default)]
struct WasmEffectState {
    kv_dirty: bool,
    sec_dirty: bool,
    http_jobs: Vec<(u64, String)>,
}

/// Single Source of Truth (SSOT) effect dispatcher used for both `plugin_init` and `plugin_update`.
fn apply_wasm_effects(id: &str, effects: Vec<Effect>, state: &mut WasmEffectState) {
    for eff in effects {
        match eff {
            Effect::ClipWrite { text } | Effect::ClipPaste { text, .. } => {
                let _ = write(HWND::default(), Payload::Text(&text), false);
            }
            Effect::OpenUrl(u) => system::open(&u),
            Effect::Toast(m) => log::debug(&format!("wasm toast ({id}): {m}")),
            Effect::StoreDirty => state.kv_dirty = true,
            Effect::SecretsDirty => state.sec_dirty = true,
            Effect::HttpSend { req_id, url, .. } => state.http_jobs.push((req_id, url)),
            _ => {}
        }
    }
}

use super::manifest::CommandTarget;
use super::provider::{
    EmojiProvider, ManifestProvider, OcrProvider, PasteDeckProvider, SearchProvider, SnapProvider,
    SnippetProvider, SshProvider,
};
use super::runner::{AiEndpoint, ExpandCtx, expand_argv, expand_prompt, expand_url, run_ai_prompt, run_argv};
use super::snap;
use super::snippets::SnippetStore;
use super::wasm::{self, Effect, PluginInstance, TurnInput};

/// Unified OOP coordinator for all Switchblade-derived providers and actions.
#[derive(Default)]
pub struct ExtensionHub {
    manifests: ManifestProvider,
    snippets: SnippetProvider,
    ssh: SshProvider,
    emoji: EmojiProvider,
    snap: SnapProvider,
    ocr: OcrProvider,
    deck: PasteDeckProvider,
}

impl ExtensionHub {
    /// Lazily reloads disk-backed providers (only re-parses when file/dir mtime changed).
    pub fn reload(&mut self, dir: &Path) {
        self.manifests.reload(dir);
        self.snippets.reload(dir);
        self.ssh.reload(dir);
    }

    /// Queries every registered `SearchProvider` and returns merged, score-sorted `Found` rows.
    pub fn search(&self, query: &str) -> Vec<Found> {
        let q = query.trim();
        if q.is_empty() {
            return Vec::new();
        }
        let providers: [&dyn SearchProvider; 7] = [
            &self.manifests,
            &self.snippets,
            &self.ssh,
            &self.emoji,
            &self.snap,
            &self.ocr,
            &self.deck,
        ];
        let mut scored: Vec<(u32, Found)> = Vec::new();
        for p in providers {
            scored.extend(p.search(q));
        }
        scored.sort_by_key(|(s, _)| *s);
        scored.into_iter().map(|(_, f)| f).collect()
    }

    /// Executes any hub-owned `Target`; returns `None` if `target` belongs to core Search.
    pub fn execute(&mut self, target: &Target, hwnd: HWND) -> Option<bool> {
        match target {
            Target::Snippet(body) => {
                let expanded = SnippetStore::expand(body, "");
                Some(write(hwnd, Payload::Text(&expanded), false).is_ok())
            }
            Target::Ssh(alias) => {
                let alias = alias.clone();
                crate::net::spawn("ssh-launch", move || {
                    let _ = std::process::Command::new("wt.exe")
                        .args(["ssh", &alias])
                        .spawn()
                        .or_else(|_| std::process::Command::new("cmd.exe").args(["/C", "start", "ssh", &alias]).spawn());
                });
                Some(true)
            }
            Target::Extension { id, arg } => Some(self.run_extension(id, arg, hwnd)),
            Target::QuickAction(action) => Some(self.run_quick_action(action, hwnd)),
            _ => None,
        }
    }

    fn run_extension(&self, id: &str, arg: &str, _hwnd: HWND) -> bool {
        let Some(cmd) = self.manifests.registry.find(id).cloned() else { return false };
        let arg_name = cmd.arg.as_ref().map_or("arg", |a| a.name.as_str()).to_string();
        let optional = cmd.arg.as_ref().is_none_or(|a| a.optional);
        let arg_owned = arg.to_string();

        match cmd.target {
            CommandTarget::Url(template) => {
                let ectx = ExpandCtx { arg_name: &arg_name, arg: &arg_owned, optional, clipboard: "", selection: "" };
                match expand_url(&template, &ectx) {
                    Ok(url) => {
                        system::open(&url);
                        true
                    }
                    Err(e) => {
                        log::debug(&format!("extension url error ({id}): {e}"));
                        false
                    }
                }
            }
            CommandTarget::Argv(argv) => {
                let id_owned = id.to_string();
                crate::net::spawn("ext-argv", move || {
                    let ectx = ExpandCtx { arg_name: &arg_name, arg: &arg_owned, optional, clipboard: "", selection: "" };
                    let expanded = expand_argv(&argv, &ectx);
                    match run_argv(&expanded, 15_000) {
                        Ok(out) if !out.is_empty() => {
                            let _ = write(HWND::default(), Payload::Text(&out), false);
                        }
                        Ok(_) => {}
                        Err(e) => log::debug(&format!("extension argv error ({id_owned}): {e}")),
                    }
                });
                true
            }
            CommandTarget::Prompt { template, .. } => {
                let id_owned = id.to_string();
                crate::net::spawn("ext-ai", move || {
                    let ectx = ExpandCtx { arg_name: &arg_name, arg: &arg_owned, optional, clipboard: "", selection: "" };
                    let prompt = expand_prompt(&template, &ectx);
                    let ep = AiEndpoint::from_env();
                    match run_ai_prompt(&prompt, &ep) {
                        Ok(reply) if !reply.is_empty() => {
                            let _ = write(HWND::default(), Payload::Text(&reply), false);
                        }
                        Ok(_) => {}
                        Err(e) => log::debug(&format!("extension ai prompt error ({id_owned}): {e}")),
                    }
                });
                true
            }
            CommandTarget::Wasm { module_path, .. } => {
                let id_owned = id.to_string();
                let slug = cmd.pack_slug.clone();
                let cmd_name = cmd.name.clone();
                let (grants, version) = self
                    .manifests
                    .registry
                    .packs
                    .iter()
                    .find(|p| p.slug == cmd.pack_slug)
                    .map(|p| (p.capabilities.clone(), p.version.clone()))
                    .unwrap_or_default();
                let plugin_dir = data_dir().join("plugins").join(&slug);
                crate::net::spawn("ext-wasm", move || {
                    let lock = plugin_lock(&slug);
                    let _serial = lock.lock().unwrap_or_else(|e| e.into_inner());
                    let Ok(bytes) = std::fs::read(&module_path) else {
                        log::debug(&format!("wasm module missing ({id_owned}): {}", module_path.display()));
                        return;
                    };
                    let kv_path = plugin_dir.join("kv.json");
                    let sec_path = plugin_dir.join("secrets.json");
                    let kv = wasm::load_kv(&kv_path);
                    let secrets = wasm::load_kv(&sec_path);
                    let now_ms = std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .map_or(0, |d| d.as_millis() as i64);
                    let init_cbor = wasm::encode_init_context(&slug, &version, &cmd_name, &arg_owned, now_ms, 0);
                    let turn = TurnInput { now_ms, mono_ms: 0, clipboard_text: String::new() };
                    match PluginInstance::spawn_cached(&module_path, &bytes, grants, init_cbor, turn, kv, secrets) {
                        Ok((mut inst, outcome)) => {
                            let mut eff_state = WasmEffectState::default();
                            apply_wasm_effects(&id_owned, outcome.effects, &mut eff_state);
                            if !eff_state.http_jobs.is_empty() {
                                let jobs = std::mem::take(&mut eff_state.http_jobs);
                                if let Ok(net) = crate::net::Net::new() {
                                    for (req_id, url) in jobs {
                                        let (status, body) = match net.bytes_up_to(&url, 4 * 1024 * 1024) {
                                            Ok(Some(b)) => (200u16, b),
                                            Ok(None) => (502u16, Vec::new()),
                                            Err(_) => (0u16, Vec::new()),
                                        };
                                        let ev = wasm::encode_http_done_event(req_id, status, body);
                                        if let Ok(upd) = inst.send_event(ev, TurnInput::default()) {
                                            apply_wasm_effects(&id_owned, upd.effects, &mut eff_state);
                                        }
                                    }
                                }
                            }
                            if eff_state.kv_dirty {
                                let _ = wasm::save_kv(&kv_path, &inst.kv_snapshot());
                            }
                            if eff_state.sec_dirty {
                                let _ = wasm::save_kv(&sec_path, &inst.secrets_snapshot());
                            }
                            inst.close();
                        }
                        Err(e) => log::debug(&format!("wasm plugin error ({id_owned}): {e}")),
                    }
                });
                true
            }
        }
    }

    fn run_quick_action(&mut self, action: &str, hwnd: HWND) -> bool {
        if let Some(id) = action.strip_prefix("snap:") {
            if let Some(spec) = snap::SNAPS.iter().find(|s| s.id == id) {
                return snap::snap_foreground(spec.kind, hwnd);
            }
            return false;
        }
        if action == "ocr:screen" {
            crate::net::spawn("screen-ocr", move || {
                let rect = crate::tools::capture::whole();
                match crate::tools::ocr::recognize_rect(rect) {
                    Ok(text) if !text.is_empty() => {
                        let _ = write(HWND::default(), Payload::Text(&text), false);
                    }
                    Ok(_) => log::debug("screen OCR found no text"),
                    Err(e) => log::debug(&format!("screen OCR failed: {e}")),
                }
            });
            return true;
        }
        if let Some(text) = action.strip_prefix("deck:push:") {
            self.deck.deck.push(text);
            return true;
        }
        match action {
            "deck:pop" => self.deck.deck.pop_next().is_some_and(|next| write(hwnd, Payload::Text(&next), false).is_ok()),
            "deck:together" => {
                let joined = self.deck.deck.take_together("\n");
                !joined.is_empty() && write(hwnd, Payload::Text(&joined), false).is_ok()
            }
            "deck:clear" => {
                self.deck.deck.clear();
                true
            }
            _ => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hub_dispatches_across_all_providers_without_duplicating_logic() {
        let mut hub = ExtensionHub::default();
        hub.reload(&std::env::temp_dir().join("pixelperch-nonexistent-hub-dir"));
        assert!(hub.search(":fire").iter().any(|f| f.detail == "Emoji"));
        assert!(hub.search("snap left").iter().any(|f| f.detail == "Window Snap"));
        assert!(hub.search("ocr").iter().any(|f| f.detail == "Tools · OCR"));
        assert!(hub.search("deck push hello").iter().any(|f| f.name.contains("hello")));
        assert!(hub.search("gh rust").iter().any(|f| matches!(f.target, Target::Extension { .. })));
    }
}
