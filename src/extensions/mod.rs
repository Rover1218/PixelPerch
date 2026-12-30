//! Switchblade-compatible extensions (Tier 0 `schema = 1` TOML manifests)
//! and WebAssembly plugin manifests (`schema = 2`, `plugin_abi = 1`).

pub mod bundled;
pub mod emoji;
pub mod hub;
pub mod manifest;
pub mod provider;
pub mod registry;
pub mod runner;
pub mod snap;
pub mod snippets;
pub mod ssh;
pub mod wasm;
