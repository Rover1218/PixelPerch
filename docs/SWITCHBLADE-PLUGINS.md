# Switchblade Extensions & Plugins in PixelPerch

This fork integrates Switchblade's missing capabilities into PixelPerch across three layers while preserving PixelPerch's single-exe Rust architecture:

## 1. Tier 0 Extensions (`schema = 1`, `switchblade.toml`)

- **Discovery**:
  - `<data_dir>\extensions\<slug>\switchblade.toml` (or `manifest.toml`)
  - `<data_dir>\providers.d\*.toml`
  - Compiled-in starter packs (`src/extensions/bundled.rs`): `ai`, `quicklinks` (`gh`, `rs`, `tr`, `wiki`, `def`), plus CLI-gated `speedtest`, `hex`, `deadbolt`. User packs with the same `slug` shadow bundled packs.
- **Execution (`src/extensions/runner.rs`)**:
  - `url`: RFC-3986 percent-encoding for `{arg}`, `{query}`, `{<arg_name>}`, `{clipboard}`, `{selection}` with strict scheme allowlist (`https://`, `http://`, `mailto:`, `ms-settings:`, `vscode://`, `obsidian://`).
  - `argv`: direct process spawn (`CREATE_NO_WINDOW`, never `cmd.exe`), timeout-capped, dropping standalone empty optional `{arg}` and preceding `--flag`.
  - `prompt` (**Zero-credit / Local AI ready**): defaults to local Ollama at `http://127.0.0.1:11434/v1` (`PIXELPERCH_AI_MODEL=qwen2.5:3b`) with **no API key required** on loopback (`127.0.0.1` / `localhost` / `[::1]`). Override with `PIXELPERCH_AI_BASE_URL`, `PIXELPERCH_AI_MODEL`, and optional `PIXELPERCH_AI_API_KEY`.

## 2. Native Rust Upgrades (from Switchblade built-ins)

- **Natural Calculator & Converters (`src/search/calc.rs`)**:
  - Percentages: `20% off 150`, `15% of 200`, `10% plus 50`
  - Units: temperature (`72 F to C`, `100 C to F`, `300 K to C`), length (`km`, `mi`, `m`, `cm`, `mm`, `in`, `ft`, `yd`), mass (`kg`, `lb`, `g`, `oz`, `mg`), data (`B`, `KB`, `MB`, `GB`, `TB`)
  - Timezones: `3pm pst in est`, `14:00 utc in cet`
  - Colors: `#ff5500` -> `rgb(255, 85, 0) · hsl(20°, 100%, 50%)`
- **Snippets (`src/extensions/snippets.rs`)**: stored in `<data_dir>\snippets.json` via `kept.rs`; expands `{date}`, `{time}`, `{clipboard}` (defaults: `;date`, `;time`, `;now`, `;shrug`).
- **SSH Hosts (`src/extensions/ssh.rs`)**: parses `%USERPROFILE%\.ssh\config` (skipping wildcards) and exposes `ssh <alias>` in Search.
- **Emoji Search (`src/extensions/emoji.rs`)**: curated searchable catalog triggered via `:keyword` (e.g. `:fire`) or `emoji <word>` in Search (copies glyph on Enter).
- **Window Snapping (`src/extensions/snap.rs`)**: Win32 `SetWindowPos` snapping (halves, quarters, center, maximize) on the active monitor work area via `snap <left|right|top|bottom|center|max|...>` in Search.
- **Clipboard Paste Deck (`src/clipboard/deck.rs`)**: FIFO/LIFO multi-item queue + `join_together` / `take_together`, accessible via `deck push <text>`, `deck`, `deck pop`, `deck together`, `deck clear` in Search.
- **Screen OCR (`src/tools/ocr.rs`)**: WinRT `Windows.Media.Ocr` (`OcrEngine::TryCreateFromUserProfileLanguages`), zero external binaries, triggered via `ocr` / `screen ocr` in Search.

## 3. Tier 1 WebAssembly Plugins (`schema = 2`, `plugin_abi = 1`)

- Implemented in `src/extensions/wasm.rs` using `wasmi` (pure-Rust fuel-metered interpreter, no JIT) + `ciborium` (CBOR).
- **ABI**: `env` imports (`plugin_input_read`, `plugin_output_write`, `plugin_host_call`, `plugin_host_reply`) and exports (`memory`, `plugin_abi_version`, `plugin_init`, `plugin_update`, `plugin_view`).
- **Security & Persistence**: bounded linear memory (16–64 MiB), per-turn fuel budgets (`5M` event / `2M` view, verified by infinite-loop trap test), pure-view guard (verified to reject host calls during `plugin_view`), SSRF-safe HTTP host policy (`check_http_url`), persisted KV & secrets (`data/plugins/<slug>/{kv,secrets}.json` via `kept.rs`), async HTTP round-trip (`HttpDone` -> `plugin_update`), and linear memory zeroing on `close()`.
- **Threading**: always spawned on `crate::net::spawn`, never on the UI thread.

## 4. Architecture (SSOT + OOP) & Optimizations

- **SSOT**: `Target::glyph()`, `Target::is_ephemeral()`, and `Target::shows_raw_detail()` in `src/search/mod.rs` are the single source of truth across island Search, dock Search, Recent, and Start.
- **OOP**: `SearchProvider` trait (`src/extensions/provider.rs`) + `ExtensionHub` facade (`src/extensions/hub.rs`) encapsulate all 7 providers (`ManifestProvider`, `SnippetProvider`, `SshProvider`, `EmojiProvider`, `SnapProvider`, `OcrProvider`, `PasteDeckProvider`) with mtime-based lazy reload.
- **Optimizations**: shared `OnceLock<wasmi::Engine>` + `(path, size, mtime)` compiled `wasmi::Module` cache; zero-subprocess pure-Rust HTTP/1.1 `TcpStream` client for local zero-credit AI; DWM invisible frame compensation (`DWMWA_EXTENDED_FRAME_BOUNDS`) in `snap.rs`; horizontal dock alignment (`[taskbar] align = "left" | "center" | "right"`).
- **Oracles**: live Win32 `CreateWindowExW` + `GetMonitorInfoW` oracle for `snap`, ephemeral local `TcpListener` HTTP oracle for zero-credit AI, and `chrono-tz` differential oracle for timezone conversions.

## 5. Lessons & Runbook for Zero-Credit / Local Agents

1. **Always use `scripts/verify-all.ps1` or `scripts/dev-cargo.ps1`** instead of raw `cargo`:
   ```powershell
   powershell -NoProfile -ExecutionPolicy Bypass -File scripts\verify-all.ps1
   powershell -NoProfile -ExecutionPolicy Bypass -File scripts\verify-all.ps1 -Release
   ```
   It auto-configures `PATH` (Cargo, MSVC `link.exe`, `rc.exe`), `LIB`/`INCLUDE` (full VS `vcvars64` or user-space `G:\DevCache\xwin\splat`), and silences `LNK4099` PDB warnings so logs stay short and low-token.
2. **`windows 0.101` API pitfalls**:
   - `SoftwareBitmap::CreateCopyFromBuffer(&buf, BitmapPixelFormat::Bgra8, w, h)` takes 4 arguments (there is no `CreateCopyFromBufferWithAlpha` in `windows 0.101`).
   - `windows_core::HSTRING` does **not** implement `std::fmt::Display`; use `.to_string_lossy()`.
3. **Extending `search::Target`**:
   - Always update all four exhaustive match sites: `src/search/mod.rs`, `src/search/panel.rs`, `src/search/recent.rs`, and `src/taskbar/launcher/draw.rs`.
