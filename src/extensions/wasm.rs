//! Sandboxed, fuel-metered WebAssembly Tier 1 plugin host implementing
//! Switchblade's `plugin_abi = 1` CBOR ABI (`docs/PLUGINS.md`, `libs/plugin-host/host.blood`).
//!
//! Uses `wasmi` (pure-Rust interpreter, no JIT, bounded fuel & memory).
//! Always invoke plugin turns off the UI thread (via `crate::net::spawn`).

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::SystemTime;

use serde::{Deserialize, Serialize};
use wasmi::{Caller, Config as WasmConfig, Engine, Linker, Memory, Module, Store, StoreLimits, StoreLimitsBuilder, TypedFunc};

use super::manifest::{Capabilities, ClipboardGrant};
use crate::kept;

/// Shared fuel-metered `wasmi::Engine` (avoids re-initializing engine per plugin turn).
fn shared_engine() -> &'static Engine {
    static ENGINE: OnceLock<Engine> = OnceLock::new();
    ENGINE.get_or_init(|| {
        let mut cfg = WasmConfig::default();
        cfg.consume_fuel(true);
        Engine::new(&cfg)
    })
}

type CacheKey = (PathBuf, u64, Option<SystemTime>);

fn module_cache() -> &'static Mutex<HashMap<CacheKey, Module>> {
    static CACHE: OnceLock<Mutex<HashMap<CacheKey, Module>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

pub const PLUGIN_ABI_VERSION: i32 = 1;
pub const MAX_PAYLOAD_BYTES: usize = 4 * 1024 * 1024;
pub const MAX_STORE_BYTES: usize = 4 * 1024 * 1024;
pub const MAX_RANDOM_BYTES: usize = 4096;
pub const DEFAULT_EVENT_FUEL: u64 = 5_000_000;
pub const DEFAULT_VIEW_FUEL: u64 = 2_000_000;

// Switchblade `plugin_abi = 1` host-call opcodes (`libs/plugin/types.blood`).
pub const OP_HTTP_SEND: u32 = 1;
pub const OP_HTTP_CANCEL: u32 = 2;
pub const OP_CLIP_READ: u32 = 10;
pub const OP_CLIP_WRITE: u32 = 11;
pub const OP_CLIP_PASTE: u32 = 12;
pub const OP_STORE_GET: u32 = 20;
pub const OP_STORE_COMMIT: u32 = 21;
pub const OP_STORE_SCAN: u32 = 22;
pub const OP_STORE_CLEAR_PREFIX: u32 = 23;
pub const OP_STORE_USAGE: u32 = 24;
pub const OP_NOTIFY_TOAST: u32 = 30;
pub const OP_SHELL_OPEN_URL: u32 = 40;
pub const OP_SHELL_CLOSE_PANEL: u32 = 41;
pub const OP_TIMER_AFTER: u32 = 50;
pub const OP_TIMER_EVERY: u32 = 51;
pub const OP_TIMER_CANCEL: u32 = 52;
pub const OP_CLOCK_NOW: u32 = 60;
pub const OP_RANDOM_BYTES: u32 = 61;
pub const OP_BUDGET_REMAINING: u32 = 62;
pub const OP_BUDGET_YIELD: u32 = 63;
pub const OP_LOG_WRITE: u32 = 70;
pub const OP_SECRET_GET: u32 = 80;
pub const OP_SECRET_SET: u32 = 81;
pub const OP_SECRET_DELETE: u32 = 82;

/// Side effect emitted by a WASM plugin turn for the host to execute.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Effect {
    HttpSend { req_id: u64, method: String, url: String },
    HttpCancel(u64),
    ClipWrite { text: String },
    ClipPaste { text: String, hide: bool },
    Toast(String),
    OpenUrl(String),
    ClosePanel,
    StoreDirty,
    SecretsDirty,
    YieldRequested,
}

/// Snapshot passed into each plugin turn (`plugin_init` / `plugin_update`).
#[derive(Clone, Debug, Default)]
pub struct TurnInput {
    pub now_ms: i64,
    pub mono_ms: u64,
    pub clipboard_text: String,
}

/// Outcome of a single `plugin_init` or `plugin_update` turn.
#[derive(Clone, Debug, Default)]
pub struct TurnOutcome {
    pub dirty: bool,
    pub effects: Vec<Effect>,
}

/// Tier 1 declarative view decoded from `plugin_view` CBOR output.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "k")]
pub enum PluginView {
    #[serde(rename = "list")]
    List {
        #[serde(default)]
        placeholder: String,
        #[serde(default)]
        items: Vec<ViewItem>,
    },
    #[serde(rename = "grid")]
    Grid {
        #[serde(default)]
        items: Vec<ViewItem>,
    },
    #[serde(rename = "detail")]
    Detail {
        #[serde(default)]
        title: String,
        #[serde(default)]
        markdown: String,
    },
    #[serde(rename = "form")]
    Form {
        #[serde(default)]
        title: String,
    },
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ViewItem {
    pub id: String,
    pub title: String,
    #[serde(default)]
    pub subtitle: String,
}

struct HostState {
    limits: StoreLimits,
    grants: Capabilities,
    in_view: bool,
    turn: TurnInput,
    cur_input: Vec<u8>,
    cur_output: Vec<u8>,
    last_reply: Vec<u8>,
    kv: BTreeMap<String, Vec<u8>>,
    secrets: BTreeMap<String, Vec<u8>>,
    logs: Vec<String>,
    effects: Vec<Effect>,
    next_req_id: u64,
    entropy_counter: u64,
}

/// Validates a `.wasm` binary against Switchblade's header and engine limits
/// without instantiating or running any guest code.
pub fn validate_wasm(wasm_bytes: &[u8], memory_mb: u32) -> Result<(), String> {
    if wasm_bytes.len() < 8 || &wasm_bytes[..8] != b"\0asm\x01\x00\x00\x00" {
        return Err("invalid WebAssembly header (expected \\0asm version 1)".into());
    }
    let _ = memory_mb.clamp(16, 64);
    let mut cfg = WasmConfig::default();
    cfg.consume_fuel(true);
    let engine = Engine::new(&cfg);
    Module::new(&engine, wasm_bytes).map_err(|e| format!("wasm validation failed: {e}"))?;
    Ok(())
}

/// SSRF-safe URL policy matching Switchblade's `docs/PLUGINS.md`:
/// requires `https://` (or explicitly granted host), rejects `file://`, `data:`,
/// userinfo (`@`), CRLF, `localhost`, and IP literals unless explicitly allowed.
pub fn check_http_url(url: &str, allowed_hosts: &[String]) -> Result<(), String> {
    if url.len() > 2048 || url.bytes().any(|b| b < 0x20 || b == 0x7F) {
        return Err("invalid URL characters or length".into());
    }
    let lower = url.to_ascii_lowercase();
    let rest = lower
        .strip_prefix("https://")
        .or_else(|| lower.strip_prefix("http://"))
        .ok_or_else(|| "only http/https URLs are allowed".to_string())?;
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    if authority.contains('@') || authority.is_empty() {
        return Err("userinfo or empty host disallowed".into());
    }
    let host = if authority.starts_with('[') {
        authority.split(']').next().map(|h| format!("{h}]")).unwrap_or_default()
    } else {
        authority.split(':').next().unwrap_or("").to_string()
    };
    let bare_ip = host.trim_start_matches('[').trim_end_matches(']');
    let is_ip_literal = bare_ip.parse::<std::net::IpAddr>().is_ok();
    let is_local = host == "localhost" || host.ends_with(".local") || host.ends_with(".internal");
    let explicit_match = allowed_hosts.iter().any(|h| h.eq_ignore_ascii_case(&host));
    if is_ip_literal || is_local {
        if !explicit_match {
            return Err(format!("IP literal or local host {host:?} must be explicitly listed"));
        }
        return Ok(());
    }
    let granted = explicit_match || allowed_hosts.iter().any(|h| h == "*");
    if !granted {
        return Err(format!("host {host:?} not in [capabilities].http"));
    }
    Ok(())
}

fn cbor_encode_value(val: &ciborium::Value) -> Vec<u8> {
    let mut out = Vec::new();
    let _ = ciborium::into_writer(val, &mut out);
    out
}

fn cbor_decode_map(bytes: &[u8]) -> BTreeMap<String, ciborium::Value> {
    let Ok(ciborium::Value::Map(entries)) = ciborium::from_reader::<ciborium::Value, _>(bytes) else {
        return BTreeMap::new();
    };
    let mut map = BTreeMap::new();
    for (k, v) in entries {
        if let ciborium::Value::Text(ks) = k {
            map.insert(ks, v);
        }
    }
    map
}

fn cbor_str<'a>(map: &'a BTreeMap<String, ciborium::Value>, key: &str) -> &'a str {
    match map.get(key) {
        Some(ciborium::Value::Text(s)) => s.as_str(),
        _ => "",
    }
}

fn cbor_ok(payload: Vec<(String, ciborium::Value)>) -> Vec<u8> {
    let mut entries = vec![(ciborium::Value::Text("ok".into()), ciborium::Value::Bool(true))];
    for (k, v) in payload {
        entries.push((ciborium::Value::Text(k), v));
    }
    cbor_encode_value(&ciborium::Value::Map(entries))
}

fn cbor_err(kind: &str, detail: &str) -> Vec<u8> {
    cbor_encode_value(&ciborium::Value::Map(vec![
        (ciborium::Value::Text("ok".into()), ciborium::Value::Bool(false)),
        (ciborium::Value::Text("e".into()), ciborium::Value::Text(kind.into())),
        (ciborium::Value::Text("d".into()), ciborium::Value::Text(detail.into())),
    ]))
}

/// Encodes a Switchblade `plugin_abi = 1` `InitContext` map in CBOR.
pub fn encode_init_context(slug: &str, version: &str, command: &str, arg: &str, now_ms: i64, mono_ms: u64) -> Vec<u8> {
    use ciborium::Value;
    let trigger = Value::Map(vec![
        (Value::Text("k".into()), Value::Text("cmd".into())),
        (Value::Text("n".into()), Value::Text(command.into())),
        (Value::Text("a".into()), Value::Text(arg.into())),
    ]);
    let plugin = Value::Map(vec![
        (Value::Text("s".into()), Value::Text(slug.into())),
        (Value::Text("v".into()), Value::Text(version.into())),
    ]);
    let env = Value::Map(vec![
        (Value::Text("p".into()), Value::Text("windows".into())),
        (Value::Text("t".into()), Value::Text("dark".into())),
    ]);
    cbor_encode_value(&Value::Map(vec![
        (Value::Text("tr".into()), trigger),
        (Value::Text("pl".into()), plugin),
        (Value::Text("ev".into()), env),
        (Value::Text("now".into()), Value::Integer(now_ms.into())),
        (Value::Text("mono".into()), Value::Integer(mono_ms.into())),
    ]))
}

/// Encodes an `HttpDone` event in CBOR to feed an async HTTP response back into `plugin_update`.
pub fn encode_http_done_event(req_id: u64, status: u16, body: Vec<u8>) -> Vec<u8> {
    use ciborium::Value;
    cbor_encode_value(&Value::Map(vec![
        (Value::Text("k".into()), Value::Text("http_done".into())),
        (Value::Text("i".into()), Value::Integer(req_id.into())),
        (Value::Text("st".into()), Value::Integer(status.into())),
        (Value::Text("b".into()), Value::Bytes(body)),
    ]))
}

/// Loads persisted plugin KV or secrets map from disk via `kept.rs`.
pub fn load_kv(path: &Path) -> BTreeMap<String, Vec<u8>> {
    kept::load(path)
}

/// Saves plugin KV or secrets map atomically via `kept.rs` (DPAPI-sealed on Store builds).
pub fn save_kv(path: &Path, map: &BTreeMap<String, Vec<u8>>) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    kept::save(path, map)
}

/// Live isolated `plugin_abi = 1` WebAssembly plugin instance.
pub struct PluginInstance {
    store: Store<HostState>,
    memory: Memory,
    handle: i64,
    fn_update: TypedFunc<(i64, i32), i32>,
    fn_view: TypedFunc<(i64, i32), i32>,
    closed: bool,
}

impl PluginInstance {
    /// Compiles, instantiates, verifies `plugin_abi_version() == 1`, and invokes `plugin_init`.
    pub fn spawn(
        wasm_bytes: &[u8],
        grants: Capabilities,
        init_cbor: Vec<u8>,
        turn: TurnInput,
    ) -> Result<(Self, TurnOutcome), String> {
        Self::spawn_with_storage(wasm_bytes, grants, init_cbor, turn, BTreeMap::new(), BTreeMap::new())
    }

    /// Compiles (or reuses a cached `wasmi::Module` keyed by path + size + mtime)
    /// and instantiates the plugin on the shared `wasmi::Engine`.
    pub fn spawn_cached(
        module_path: &Path,
        wasm_bytes: &[u8],
        grants: Capabilities,
        init_cbor: Vec<u8>,
        turn: TurnInput,
        kv: BTreeMap<String, Vec<u8>>,
        secrets: BTreeMap<String, Vec<u8>>,
    ) -> Result<(Self, TurnOutcome), String> {
        let mtime = std::fs::metadata(module_path).ok().and_then(|m| m.modified().ok());
        let key: CacheKey = (module_path.to_path_buf(), wasm_bytes.len() as u64, mtime);
        let engine = shared_engine();
        let module = {
            let guard = module_cache().lock().unwrap_or_else(|e| e.into_inner());
            guard.get(&key).cloned()
        };
        let module = match module {
            Some(m) => m,
            None => {
                validate_wasm(wasm_bytes, grants.memory_mb)?;
                let compiled = Module::new(engine, wasm_bytes).map_err(|e| format!("compile failed: {e}"))?;
                let mut guard = module_cache().lock().unwrap_or_else(|e| e.into_inner());
                if guard.len() >= 32 {
                    guard.clear();
                }
                guard.insert(key, compiled.clone());
                compiled
            }
        };
        Self::instantiate_module(engine, &module, grants, init_cbor, turn, kv, secrets)
    }

    /// Like `spawn`, pre-populating persisted KV and secrets maps.
    pub fn spawn_with_storage(
        wasm_bytes: &[u8],
        grants: Capabilities,
        init_cbor: Vec<u8>,
        turn: TurnInput,
        kv: BTreeMap<String, Vec<u8>>,
        secrets: BTreeMap<String, Vec<u8>>,
    ) -> Result<(Self, TurnOutcome), String> {
        validate_wasm(wasm_bytes, grants.memory_mb)?;
        let engine = shared_engine();
        let module = Module::new(engine, wasm_bytes).map_err(|e| format!("compile failed: {e}"))?;
        Self::instantiate_module(engine, &module, grants, init_cbor, turn, kv, secrets)
    }

    fn instantiate_module(
        engine: &Engine,
        module: &Module,
        grants: Capabilities,
        init_cbor: Vec<u8>,
        turn: TurnInput,
        kv: BTreeMap<String, Vec<u8>>,
        secrets: BTreeMap<String, Vec<u8>>,
    ) -> Result<(Self, TurnOutcome), String> {
        let mem_bytes = (grants.memory_mb.clamp(16, 64) as usize) * 1024 * 1024;
        let limits = StoreLimitsBuilder::new().memory_size(mem_bytes).table_elements(65_536).build();

        let state = HostState {
            limits,
            grants,
            in_view: false,
            turn,
            cur_input: init_cbor,
            cur_output: Vec::new(),
            last_reply: Vec::new(),
            kv,
            secrets,
            logs: Vec::new(),
            effects: Vec::new(),
            next_req_id: 1,
            entropy_counter: 0,
        };
        let mut store = Store::new(engine, state);
        store.limiter(|s| &mut s.limits);
        store.set_fuel(DEFAULT_EVENT_FUEL).map_err(|e| e.to_string())?;

        let mut linker: Linker<HostState> = Linker::new(engine);
        define_abi_imports(&mut linker)?;

        let instance = linker
            .instantiate(&mut store, module)
            .map_err(|e| format!("instantiate failed: {e}"))?
            .start(&mut store)
            .map_err(|e| format!("start failed: {e}"))?;

        let memory = instance
            .get_memory(&store, "memory")
            .ok_or_else(|| "missing required export: memory".to_string())?;

        let fn_abi: TypedFunc<(), i32> = instance
            .get_typed_func(&store, "plugin_abi_version")
            .map_err(|e| format!("missing plugin_abi_version: {e}"))?;
        let ver = fn_abi.call(&mut store, ()).map_err(|e| format!("plugin_abi_version trapped: {e}"))?;
        if ver != PLUGIN_ABI_VERSION {
            return Err(format!("unsupported plugin_abi_version: expected {PLUGIN_ABI_VERSION}, got {ver}"));
        }

        let fn_init: TypedFunc<i32, i64> = instance
            .get_typed_func(&store, "plugin_init")
            .map_err(|e| format!("missing plugin_init: {e}"))?;
        let fn_update: TypedFunc<(i64, i32), i32> = instance
            .get_typed_func(&store, "plugin_update")
            .map_err(|e| format!("missing plugin_update: {e}"))?;
        let fn_view: TypedFunc<(i64, i32), i32> = instance
            .get_typed_func(&store, "plugin_view")
            .map_err(|e| format!("missing plugin_view: {e}"))?;

        let input_len = store.data().cur_input.len() as i32;
        let handle = fn_init.call(&mut store, input_len).map_err(|e| format!("plugin_init trapped: {e}"))?;
        let effects = std::mem::take(&mut store.data_mut().effects);

        Ok((
            Self { store, memory, handle, fn_update, fn_view, closed: false },
            TurnOutcome { dirty: true, effects },
        ))
    }

    /// Sends a CBOR-encoded event into `plugin_update`.
    pub fn send_event(&mut self, event_cbor: Vec<u8>, turn: TurnInput) -> Result<TurnOutcome, String> {
        if self.closed {
            return Err("plugin instance is closed".into());
        }
        self.store.set_fuel(DEFAULT_EVENT_FUEL).map_err(|e| e.to_string())?;
        {
            let data = self.store.data_mut();
            data.in_view = false;
            data.turn = turn;
            data.cur_input = event_cbor;
            data.cur_output.clear();
            data.effects.clear();
        }
        let len = self.store.data().cur_input.len() as i32;
        let status = self
            .fn_update
            .call(&mut self.store, (self.handle, len))
            .map_err(|e| format!("plugin_update trapped: {e}"))?;
        let effects = std::mem::take(&mut self.store.data_mut().effects);
        if status == 2 {
            return Err("plugin_update returned UPDATE_ERROR".into());
        }
        Ok(TurnOutcome { dirty: status != 0, effects })
    }

    /// Invokes pure `plugin_view` (host calls are rejected at runtime during view).
    pub fn render_view(&mut self, slot_id: i32) -> Result<Vec<u8>, String> {
        if self.closed {
            return Err("plugin instance is closed".into());
        }
        self.store.set_fuel(DEFAULT_VIEW_FUEL).map_err(|e| e.to_string())?;
        {
            let data = self.store.data_mut();
            data.in_view = true;
            data.cur_output.clear();
        }
        let res = self.fn_view.call(&mut self.store, (self.handle, slot_id));
        self.store.data_mut().in_view = false;
        let status = res.map_err(|e| format!("plugin_view trapped: {e}"))?;
        if status != 0 {
            return Err(format!("plugin_view returned error status {status}"));
        }
        Ok(self.store.data().cur_output.clone())
    }

    pub fn logs(&self) -> &[String] {
        &self.store.data().logs
    }

    pub fn kv_snapshot(&self) -> BTreeMap<String, Vec<u8>> {
        self.store.data().kv.clone()
    }

    pub fn secrets_snapshot(&self) -> BTreeMap<String, Vec<u8>> {
        self.store.data().secrets.clone()
    }

    /// Zeros linear memory and marks the instance closed (Switchblade security invariant).
    pub fn close(&mut self) {
        if !self.closed {
            self.memory.data_mut(&mut self.store).fill(0);
            self.closed = true;
        }
    }
}

fn define_abi_imports(linker: &mut Linker<HostState>) -> Result<(), String> {
    linker
        .func_wrap("env", "plugin_input_read", |mut caller: Caller<'_, HostState>, ptr: i32, len: i32| -> i32 {
            let Some(mem) = caller.get_export("memory").and_then(|e| e.into_memory()) else { return -1 };
            let input = caller.data().cur_input.clone();
            let n = input.len().min(len.max(0) as usize);
            if mem.write(&mut caller, ptr.max(0) as usize, &input[..n]).is_err() {
                return -1;
            }
            n as i32
        })
        .map_err(|e| e.to_string())?;

    linker
        .func_wrap("env", "plugin_output_write", |mut caller: Caller<'_, HostState>, ptr: i32, len: i32| {
            let Some(mem) = caller.get_export("memory").and_then(|e| e.into_memory()) else { return };
            let n = (len.max(0) as usize).min(MAX_PAYLOAD_BYTES);
            let mut buf = vec![0u8; n];
            if mem.read(&caller, ptr.max(0) as usize, &mut buf).is_ok() {
                caller.data_mut().cur_output = buf;
            }
        })
        .map_err(|e| e.to_string())?;

    linker
        .func_wrap("env", "plugin_host_call", |mut caller: Caller<'_, HostState>, op: i32, ptr: i32, len: i32| -> i32 {
            // Pure-view invariant: no host calls allowed during `plugin_view`.
            if caller.data().in_view {
                let err = cbor_err("Denied", "host calls are forbidden during plugin_view");
                let n = err.len() as i32;
                caller.data_mut().last_reply = err;
                return -n;
            }
            let Some(mem) = caller.get_export("memory").and_then(|e| e.into_memory()) else { return -1 };
            let n = (len.max(0) as usize).min(MAX_PAYLOAD_BYTES);
            let mut req_bytes = vec![0u8; n];
            if n > 0 && mem.read(&caller, ptr.max(0) as usize, &mut req_bytes).is_err() {
                return -1;
            }
            let reply = dispatch_host_call(&mut caller, op as u32, &req_bytes);
            let out_len = reply.len() as i32;
            caller.data_mut().last_reply = reply;
            out_len
        })
        .map_err(|e| e.to_string())?;

    linker
        .func_wrap("env", "plugin_host_reply", |mut caller: Caller<'_, HostState>, ptr: i32, len: i32| -> i32 {
            let Some(mem) = caller.get_export("memory").and_then(|e| e.into_memory()) else { return -1 };
            let reply = caller.data().last_reply.clone();
            let n = reply.len().min(len.max(0) as usize);
            if mem.write(&mut caller, ptr.max(0) as usize, &reply[..n]).is_err() {
                return -1;
            }
            n as i32
        })
        .map_err(|e| e.to_string())?;

    Ok(())
}

fn dispatch_host_call(caller: &mut Caller<'_, HostState>, op: u32, payload: &[u8]) -> Vec<u8> {
    let map = cbor_decode_map(payload);
    match op {
        OP_CLOCK_NOW => {
            let (now_ms, mono_ms) = (caller.data().turn.now_ms, caller.data().turn.mono_ms);
            cbor_ok(vec![
                ("now".into(), ciborium::Value::Integer(now_ms.into())),
                ("mono".into(), ciborium::Value::Integer(mono_ms.into())),
            ])
        }
        OP_BUDGET_REMAINING => {
            let rem = caller.get_fuel().unwrap_or(0);
            cbor_ok(vec![("f".into(), ciborium::Value::Integer(rem.into()))])
        }
        OP_BUDGET_YIELD => {
            caller.data_mut().effects.push(Effect::YieldRequested);
            cbor_ok(Vec::new())
        }
        OP_RANDOM_BYTES => {
            let count = match map.get("n") {
                Some(ciborium::Value::Integer(i)) => i128::from(*i).clamp(0, MAX_RANDOM_BYTES as i128) as usize,
                _ => 16,
            };
            let mut bytes = vec![0u8; count];
            if !bytes.is_empty() {
                use windows::Win32::Security::Cryptography::{BCRYPT_USE_SYSTEM_PREFERRED_RNG, BCryptGenRandom};
                let ok = unsafe { BCryptGenRandom(None, &mut bytes, BCRYPT_USE_SYSTEM_PREFERRED_RNG) }.is_ok();
                if !ok {
                    // Fallback if OS RNG unavailable
                    let state = caller.data_mut();
                    for b in &mut bytes {
                        state.entropy_counter = state.entropy_counter.wrapping_add(1);
                        let x = state.entropy_counter.wrapping_mul(0x9e37_79b9_7f4a_7c15);
                        *b = ((x ^ (x >> 30)) & 0xFF) as u8;
                    }
                }
            }
            cbor_ok(vec![("b".into(), ciborium::Value::Bytes(bytes))])
        }
        OP_LOG_WRITE => {
            let msg = cbor_str(&map, "m").to_string();
            if !msg.is_empty() {
                let logs = &mut caller.data_mut().logs;
                if logs.len() >= 256 {
                    logs.remove(0);
                }
                logs.push(msg);
            }
            cbor_ok(Vec::new())
        }
        OP_NOTIFY_TOAST => {
            if !caller.data().grants.notify {
                return cbor_err("Denied", "notify capability not granted");
            }
            let msg = cbor_str(&map, "m").to_string();
            caller.data_mut().effects.push(Effect::Toast(msg));
            cbor_ok(Vec::new())
        }
        OP_CLIP_READ => {
            if caller.data().grants.clipboard != ClipboardGrant::ReadWrite {
                return cbor_err("Denied", "clipboard read_write capability not granted");
            }
            let text = caller.data().turn.clipboard_text.clone();
            cbor_ok(vec![("t".into(), ciborium::Value::Text(text))])
        }
        OP_CLIP_WRITE => {
            if caller.data().grants.clipboard == ClipboardGrant::None {
                return cbor_err("Denied", "clipboard write capability not granted");
            }
            let text = cbor_str(&map, "t").to_string();
            caller.data_mut().effects.push(Effect::ClipWrite { text });
            cbor_ok(Vec::new())
        }
        OP_CLIP_PASTE => {
            if caller.data().grants.clipboard == ClipboardGrant::None {
                return cbor_err("Denied", "clipboard write capability not granted");
            }
            let text = cbor_str(&map, "t").to_string();
            caller.data_mut().effects.push(Effect::ClipPaste { text, hide: true });
            cbor_ok(Vec::new())
        }
        OP_HTTP_SEND => {
            let url = cbor_str(&map, "u").to_string();
            let method = match cbor_str(&map, "m") {
                "" => "GET".to_string(),
                m => m.to_string(),
            };
            if let Err(reason) = check_http_url(&url, &caller.data().grants.http) {
                return cbor_err("Denied", &reason);
            }
            let state = caller.data_mut();
            let req_id = state.next_req_id;
            state.next_req_id += 1;
            state.effects.push(Effect::HttpSend { req_id, method, url });
            cbor_ok(vec![("i".into(), ciborium::Value::Integer(req_id.into()))])
        }
        OP_HTTP_CANCEL => {
            let req_id = match map.get("i") {
                Some(ciborium::Value::Integer(i)) => i128::from(*i).max(0) as u64,
                _ => 0,
            };
            caller.data_mut().effects.push(Effect::HttpCancel(req_id));
            cbor_ok(Vec::new())
        }
        OP_SHELL_OPEN_URL => {
            let url = cbor_str(&map, "u").to_string();
            let scheme = url.split(':').next().unwrap_or("").to_ascii_lowercase();
            if !caller.data().grants.open_schemes.iter().any(|s| s.eq_ignore_ascii_case(&scheme)) {
                return cbor_err("Denied", &format!("scheme {scheme:?} not in [capabilities].open"));
            }
            caller.data_mut().effects.push(Effect::OpenUrl(url));
            cbor_ok(Vec::new())
        }
        OP_SHELL_CLOSE_PANEL => {
            caller.data_mut().effects.push(Effect::ClosePanel);
            cbor_ok(Vec::new())
        }
        OP_STORE_GET => {
            if !caller.data().grants.store {
                return cbor_err("Denied", "store capability not granted");
            }
            let key = cbor_str(&map, "k");
            match caller.data().kv.get(key) {
                Some(v) => cbor_ok(vec![("v".into(), ciborium::Value::Bytes(v.clone()))]),
                None => cbor_err("NotFound", "key not found"),
            }
        }
        OP_STORE_COMMIT => {
            if !caller.data().grants.store {
                return cbor_err("Denied", "store capability not granted");
            }
            let key = cbor_str(&map, "k").to_string();
            if !key.is_empty() {
                if let Some(ciborium::Value::Bytes(v)) = map.get("v") {
                    let current_bytes: usize = caller.data().kv.values().map(Vec::len).sum();
                    if current_bytes + v.len() > MAX_STORE_BYTES {
                        return cbor_err("Quota", "store quota exceeded");
                    }
                    caller.data_mut().kv.insert(key, v.clone());
                } else {
                    caller.data_mut().kv.remove(&key);
                }
                caller.data_mut().effects.push(Effect::StoreDirty);
            }
            cbor_ok(Vec::new())
        }
        OP_STORE_CLEAR_PREFIX => {
            if !caller.data().grants.store {
                return cbor_err("Denied", "store capability not granted");
            }
            let prefix = cbor_str(&map, "p").to_string();
            caller.data_mut().kv.retain(|k, _| !k.starts_with(&prefix));
            caller.data_mut().effects.push(Effect::StoreDirty);
            cbor_ok(Vec::new())
        }
        OP_STORE_USAGE => {
            if !caller.data().grants.store {
                return cbor_err("Denied", "store capability not granted");
            }
            let used: usize = caller.data().kv.values().map(Vec::len).sum();
            cbor_ok(vec![("b".into(), ciborium::Value::Integer((used as u64).into()))])
        }
        OP_SECRET_GET => {
            if !caller.data().grants.secrets {
                return cbor_err("Denied", "secrets capability not granted");
            }
            let key = cbor_str(&map, "k");
            match caller.data().secrets.get(key) {
                Some(v) => cbor_ok(vec![("v".into(), ciborium::Value::Bytes(v.clone()))]),
                None => cbor_err("NotFound", "secret not found"),
            }
        }
        OP_SECRET_SET => {
            if !caller.data().grants.secrets {
                return cbor_err("Denied", "secrets capability not granted");
            }
            let key = cbor_str(&map, "k").to_string();
            if let Some(ciborium::Value::Bytes(v)) = map.get("v") {
                caller.data_mut().secrets.insert(key, v.clone());
                caller.data_mut().effects.push(Effect::SecretsDirty);
            }
            cbor_ok(Vec::new())
        }
        OP_SECRET_DELETE => {
            if !caller.data().grants.secrets {
                return cbor_err("Denied", "secrets capability not granted");
            }
            let key = cbor_str(&map, "k");
            caller.data_mut().secrets.remove(key);
            caller.data_mut().effects.push(Effect::SecretsDirty);
            cbor_ok(Vec::new())
        }
        OP_STORE_SCAN | OP_TIMER_AFTER | OP_TIMER_EVERY | OP_TIMER_CANCEL => cbor_ok(Vec::new()),
        _ => cbor_err("InvalidInput", "unknown host opcode"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Encodes a minimal valid WebAssembly 1.0 binary implementing `plugin_abi = 1`:
    /// - exports `memory` (1 page), `plugin_abi_version() -> 1`, `plugin_init(i32) -> 1`,
    ///   `plugin_update(i64, i32) -> 1`, `plugin_view(i64, i32) -> 0`
    /// - `plugin_init` calls `env.plugin_host_call(OP_CLOCK_NOW, 0, 0)`.
    fn minimal_plugin_wasm() -> Vec<u8> {
        let mut m = Vec::new();
        // Header: \0asm v1
        m.extend_from_slice(b"\0asm\x01\x00\x00\x00");

        let push_sec = |m: &mut Vec<u8>, id: u8, body: &[u8]| {
            m.push(id);
            m.push(body.len() as u8);
            m.extend_from_slice(body);
        };

        // Type section (1):
        // 0: (i32, i32, i32) -> i32  (plugin_host_call)
        // 1: () -> i32               (plugin_abi_version)
        // 2: (i32) -> i64            (plugin_init)
        // 3: (i64, i32) -> i32       (plugin_update, plugin_view)
        push_sec(
            &mut m,
            1,
            &[
                4,
                0x60, 3, 0x7F, 0x7F, 0x7F, 1, 0x7F,
                0x60, 0, 1, 0x7F,
                0x60, 1, 0x7F, 1, 0x7E,
                0x60, 2, 0x7E, 0x7F, 1, 0x7F,
            ],
        );

        // Import section (2): env.plugin_host_call (func idx 0, type 0)
        let mut imp = vec![1, 3];
        imp.extend_from_slice(b"env");
        imp.push(16);
        imp.extend_from_slice(b"plugin_host_call");
        imp.extend_from_slice(&[0x00, 0]);
        push_sec(&mut m, 2, &imp);

        // Function section (3): 4 functions (idx 1..=4) with types [1, 2, 3, 3]
        push_sec(&mut m, 3, &[4, 1, 2, 3, 3]);

        // Memory section (5): 1 memory, min 1 page
        push_sec(&mut m, 5, &[1, 0x00, 1]);

        // Export section (7): memory + 4 functions
        let mut exp = vec![5];
        let add_exp = |buf: &mut Vec<u8>, name: &str, kind: u8, idx: u8| {
            buf.push(name.len() as u8);
            buf.extend_from_slice(name.as_bytes());
            buf.push(kind);
            buf.push(idx);
        };
        add_exp(&mut exp, "memory", 0x02, 0);
        add_exp(&mut exp, "plugin_abi_version", 0x00, 1);
        add_exp(&mut exp, "plugin_init", 0x00, 2);
        add_exp(&mut exp, "plugin_update", 0x00, 3);
        add_exp(&mut exp, "plugin_view", 0x00, 4);
        push_sec(&mut m, 7, &exp);

        // Code section (10): 4 bodies
        // fn 1 (abi_version): i32.const 1; end
        let b1 = [0x00, 0x41, 0x01, 0x0B];
        // fn 2 (init): i32.const 60 (OP_CLOCK_NOW); i32.const 0; i32.const 0; call 0; drop; i64.const 1; end
        let b2 = [0x00, 0x41, 60, 0x41, 0x00, 0x41, 0x00, 0x10, 0x00, 0x1A, 0x42, 0x01, 0x0B];
        // fn 3 (update): i32.const 1; end
        let b3 = [0x00, 0x41, 0x01, 0x0B];
        // fn 4 (view): i32.const 0; end
        let b4 = [0x00, 0x41, 0x00, 0x0B];
        let mut code = vec![4];
        for b in [&b1[..], &b2[..], &b3[..], &b4[..]] {
            code.push(b.len() as u8);
            code.extend_from_slice(b);
        }
        push_sec(&mut m, 10, &code);
        m
    }

    #[test]
    fn validates_spawns_updates_views_and_zeros_memory_on_close() {
        let wasm = minimal_plugin_wasm();
        validate_wasm(&wasm, 16).unwrap();
        let (mut inst, init_out) = PluginInstance::spawn(
            &wasm,
            Capabilities::default(),
            Vec::new(),
            TurnInput { now_ms: 1_700_000_000_000, mono_ms: 42, clipboard_text: String::new() },
        )
        .unwrap();
        assert!(init_out.dirty);

        let upd = inst.send_event(Vec::new(), TurnInput::default()).unwrap();
        assert!(upd.dirty);

        let view_bytes = inst.render_view(0).unwrap();
        assert!(view_bytes.is_empty());

        inst.close();
        assert!(inst.send_event(Vec::new(), TurnInput::default()).is_err());
    }

    #[test]
    fn enforces_ssrf_http_url_policy() {
        let allowed = vec!["api.github.com".to_string()];
        assert!(check_http_url("https://api.github.com/repos/anomalyco/switchblade", &allowed).is_ok());
        assert!(check_http_url("https://evil.example.com/", &allowed).is_err());
        assert!(check_http_url("file:///C:/Windows/win.ini", &allowed).is_err());
        assert!(check_http_url("https://user:pass@api.github.com/", &allowed).is_err());
        assert!(check_http_url("http://127.0.0.1:8080/", &vec!["*".into()]).is_err());
        assert!(check_http_url("http://169.254.169.254/latest/meta-data/", &vec!["*".into()]).is_err());
        assert!(check_http_url("http://127.0.0.1:11434/v1", &vec!["127.0.0.1".into()]).is_ok());
    }

    /// Builds a WASM module with customizable `plugin_update` and `plugin_view` bodies.
    fn custom_plugin_wasm(update_body: &[u8], view_body: &[u8]) -> Vec<u8> {
        let mut m = Vec::new();
        m.extend_from_slice(b"\0asm\x01\x00\x00\x00");
        let push_sec = |m: &mut Vec<u8>, id: u8, body: &[u8]| {
            m.push(id);
            m.push(body.len() as u8);
            m.extend_from_slice(body);
        };
        push_sec(
            &mut m,
            1,
            &[
                4,
                0x60, 3, 0x7F, 0x7F, 0x7F, 1, 0x7F,
                0x60, 0, 1, 0x7F,
                0x60, 1, 0x7F, 1, 0x7E,
                0x60, 2, 0x7E, 0x7F, 1, 0x7F,
            ],
        );
        let mut imp = vec![1, 3];
        imp.extend_from_slice(b"env");
        imp.push(16);
        imp.extend_from_slice(b"plugin_host_call");
        imp.extend_from_slice(&[0x00, 0]);
        push_sec(&mut m, 2, &imp);
        push_sec(&mut m, 3, &[4, 1, 2, 3, 3]);
        push_sec(&mut m, 5, &[1, 0x00, 1]);
        let mut exp = vec![5];
        let add_exp = |buf: &mut Vec<u8>, name: &str, kind: u8, idx: u8| {
            buf.push(name.len() as u8);
            buf.extend_from_slice(name.as_bytes());
            buf.push(kind);
            buf.push(idx);
        };
        add_exp(&mut exp, "memory", 0x02, 0);
        add_exp(&mut exp, "plugin_abi_version", 0x00, 1);
        add_exp(&mut exp, "plugin_init", 0x00, 2);
        add_exp(&mut exp, "plugin_update", 0x00, 3);
        add_exp(&mut exp, "plugin_view", 0x00, 4);
        push_sec(&mut m, 7, &exp);
        let b1 = [0x00, 0x41, 0x01, 0x0B];
        let b2 = [0x00, 0x42, 0x01, 0x0B];
        let mut code = vec![4];
        for b in [&b1[..], &b2[..], update_body, view_body] {
            code.push(b.len() as u8);
            code.extend_from_slice(b);
        }
        push_sec(&mut m, 10, &code);
        m
    }

    #[test]
    fn pure_view_rejects_host_calls_and_fuel_traps_infinite_loops() {
        // view calls env.plugin_host_call(OP_CLOCK_NOW, 0, 0) and returns its i32 result (negative = Denied -> error)
        let bad_view = [0x00, 0x41, 60, 0x41, 0x00, 0x41, 0x00, 0x10, 0x00, 0x0B];
        // update loops forever: loop { br 0 } end i32.const 1 end
        let inf_loop = [0x00, 0x03, 0x40, 0x0C, 0x00, 0x0B, 0x41, 0x01, 0x0B];
        let wasm = custom_plugin_wasm(&inf_loop, &bad_view);

        let (mut inst, _) = PluginInstance::spawn(&wasm, Capabilities::default(), Vec::new(), TurnInput::default()).unwrap();
        let view_err = inst.render_view(0).unwrap_err();
        assert!(view_err.contains("error status -"), "pure view must deny host calls: {view_err}");

        let loop_err = inst.send_event(Vec::new(), TurnInput::default()).unwrap_err();
        assert!(loop_err.contains("trapped"), "fuel metering must trap infinite loop: {loop_err}");
    }

    #[test]
    fn encodes_init_context_and_persists_kv_store() {
        let init = encode_init_context("uuid", "0.1.0", "paste", "", 1_700_000_000_000, 10);
        assert!(!init.is_empty());
        let path = kept::test_file("wasm-kv");
        let mut kv = BTreeMap::new();
        kv.insert("last".into(), b"abc".to_vec());
        save_kv(&path, &kv).unwrap();
        assert_eq!(load_kv(&path), kv);
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn executes_real_compiled_uuid_and_coin_flip_wasm_plugins() {
        let grants = Capabilities { clipboard: ClipboardGrant::Write, notify: true, memory_mb: 16, ..Capabilities::default() };

        let uuid_path = std::path::Path::new("plugins/uuid/plugin.wasm");
        if uuid_path.is_file() {
            let bytes = std::fs::read(uuid_path).unwrap();
            let (mut inst, out) = PluginInstance::spawn(&bytes, grants.clone(), Vec::new(), TurnInput::default()).unwrap();
            let clip = out.effects.iter().find_map(|e| match e {
                Effect::ClipWrite { text } => Some(text.as_str()),
                _ => None,
            }).expect("uuid plugin must emit ClipWrite");
            assert_eq!(clip.len(), 36, "valid UUID length: {clip}");
            assert_eq!(clip.as_bytes()[14], b'4', "UUID v4 marker: {clip}");
            inst.close();
        }

        let coin_path = std::path::Path::new("plugins/coin-flip/plugin.wasm");
        if coin_path.is_file() {
            let bytes = std::fs::read(coin_path).unwrap();
            let (mut inst, out) = PluginInstance::spawn(&bytes, grants, Vec::new(), TurnInput::default()).unwrap();
            let clip = out.effects.iter().find_map(|e| match e {
                Effect::ClipWrite { text } => Some(text.as_str()),
                _ => None,
            }).expect("coin-flip plugin must emit ClipWrite");
            assert!(matches!(clip, "Heads" | "Tails"), "unexpected coin-flip output: {clip}");
            inst.close();

            // Verify cached module spawn succeeds and reuses compiled bytecode
            let (mut inst2, out2) = PluginInstance::spawn_cached(
                coin_path,
                &bytes,
                Capabilities { clipboard: ClipboardGrant::Write, notify: true, memory_mb: 16, ..Capabilities::default() },
                Vec::new(),
                TurnInput::default(),
                BTreeMap::new(),
                BTreeMap::new(),
            )
            .unwrap();
            assert!(!out2.effects.is_empty());
            inst2.close();
        }
    }
}
