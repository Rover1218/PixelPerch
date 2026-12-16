//! Registered window animations.
//!
//! Adding a new general animation for all window events takes two lines here:
//! 1. Create `src/animations/effects/<name>.rs` implementing `Effect`.
//! 2. Add `mod <name>;` and `&<name>::<Struct>` to `ALL` below.
//!
//! Settings chips, config parsing/validation, and every window listener pick it
//! up automatically without editing any other files.

mod aladdin;
#[allow(dead_code)]
mod fade;
pub mod raster;
#[allow(dead_code)]
mod scale;
#[allow(dead_code)]
mod slide;

use super::registry::Effect;

/// Active effects (focused on Aladdin for now; other effects kept in `effects/`
/// and ignored until polished).
pub static ALL: &[&dyn Effect] = &[&aladdin::Aladdin];
