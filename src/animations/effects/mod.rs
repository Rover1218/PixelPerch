//! Registered window animations.
pub mod raster;

use super::registry::Effect;

/// Active effects.
pub static ALL: &[&dyn Effect] = &[];
