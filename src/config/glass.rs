//! `[glass]`: how the see-through themes' glass looks, on the island, the
//! dock and their menus. As it comes, the glass is Windows' own blur under
//! the theme's colour, with nothing added.

use serde::Deserialize;

/// How the glass's edge catches the light.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum Rim {
    #[default]
    None,
    /// A fine line, brightest at the top left, and a breath of light above.
    Sheen,
    /// A line that fades from the top down.
    Gradient,
    /// The sheen's line with a soft glow along it.
    Halo,
}

#[derive(Clone, Copy, PartialEq, Debug, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct GlassCfg {
    pub rim: Rim,
    /// Blur on top of Windows' own, in pixels.
    pub blur: f32,
    /// How strong the colours behind are, in percent; 100 leaves them.
    pub vibrancy: f32,
    /// How bright the rim is, in percent.
    pub edge_light: f32,
    /// How much a bright window behind is dimmed (or a dark one lifted, behind
    /// a light theme), in percent.
    pub readability: f32,
    /// The rim lights up near the pointer.
    pub pointer: bool,
    /// Fine grain on the glass, in percent.
    pub noise: f32,
}

pub const BLUR_MAX: f32 = 36.0;
pub const VIBRANCY_MIN: f32 = 80.0;
pub const VIBRANCY_MAX: f32 = 200.0;

impl Default for GlassCfg {
    fn default() -> Self {
        Self { rim: Rim::None, blur: 0.0, vibrancy: 100.0, edge_light: 88.0, readability: 0.0, pointer: true, noise: 0.0 }
    }
}

impl GlassCfg {
    /// Every key as it comes, for Settings' Restore button.
    pub const AS_IT_COMES: [(&str, &str); 7] =
        [("rim", "\"none\""), ("blur", "0"), ("vibrancy", "100"), ("edge_light", "88"), ("readability", "0"), ("pointer", "true"), ("noise", "0")];

    /// The same with every number inside its bounds.
    pub fn bounded(self) -> Self {
        let percent = |v: f32| v.clamp(0.0, 100.0);
        Self {
            blur: self.blur.clamp(0.0, BLUR_MAX),
            vibrancy: self.vibrancy.clamp(VIBRANCY_MIN, VIBRANCY_MAX),
            edge_light: percent(self.edge_light),
            readability: percent(self.readability),
            noise: percent(self.noise),
            ..self
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{Backdrop, Config, parse};

    #[test]
    fn every_theme_carries_the_glass() {
        assert_eq!(parse("").unwrap().active_theme().glass, GlassCfg::default());
        let c = parse("theme = \"ocean\"\n[glass]\nrim = \"halo\"\nblur = 16\n[themes.mine]\ntint = \"#10203080\"").unwrap();
        assert_eq!((c.active_theme().glass.rim, c.active_theme().glass.blur), (Rim::Halo, 16.0));
        assert!(c.themes.values().all(|t| t.glass == c.glass));
        assert_eq!(c.themes["mine"].backdrop, Backdrop::Glass);
    }

    #[test]
    fn numbers_out_of_bounds_are_brought_back() {
        let g = parse("[glass]\nblur = 500\nvibrancy = 0\nnoise = -3\nreadability = 101").unwrap().glass;
        assert_eq!((g.blur, g.vibrancy, g.noise, g.readability), (BLUR_MAX, VIBRANCY_MIN, 0.0, 100.0));
    }

    #[test]
    fn restore_writes_the_glass_as_it_comes() {
        let other = "[glass]\nrim = \"sheen\"\nblur = 9\nvibrancy = 150\nedge_light = 10\nreadability = 50\npointer = false\nnoise = 20\n";
        assert_ne!(parse(other).unwrap().glass, GlassCfg::default());
        let text = GlassCfg::AS_IT_COMES.iter().fold(other.to_string(), |t, (k, v)| crate::settings::edit::set_value(&t, "glass", k, v));
        assert_eq!(parse(&text).unwrap(), Config::default());
    }
}
