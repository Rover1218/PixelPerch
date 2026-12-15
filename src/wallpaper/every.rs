//! How often the wallpaper changes by itself: the times the lists offer,
//! and the wait between two pictures.

use serde::Deserialize;

/// The times between two pictures. In config.toml: "never", "1m", "10m",
/// "30m", "1h", "6h" or "1d".
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Deserialize)]
pub enum Every {
    #[serde(rename = "never")]
    Never,
    #[serde(rename = "1m")]
    Min1,
    #[serde(rename = "10m")]
    Min10,
    #[serde(rename = "30m")]
    Min30,
    #[serde(rename = "1h")]
    Hour1,
    #[serde(rename = "6h")]
    Hour6,
    #[default]
    #[serde(rename = "1d")]
    Day1,
}

impl Every {
    /// All of them, in the order the lists show them.
    pub const ALL: [Every; 7] = [Every::Never, Every::Min1, Every::Min10, Every::Min30, Every::Hour1, Every::Hour6, Every::Day1];

    /// Each one the list offers, and what its segment says ("never" is the
    /// Wallpapers tab's switch, off).
    pub const CHOICES: [(&'static str, &'static str); 6] = [
        ("1m", k!("1 min")),
        ("10m", k!("10 min")),
        ("30m", k!("30 min")),
        ("1h", k!("1 hour")),
        ("6h", k!("6 hours")),
        ("1d", k!("1 day")),
    ];

    /// Its value for `wallpapers.every`.
    pub fn name(self) -> &'static str {
        match self {
            Every::Never => "never",
            Every::Min1 => "1m",
            Every::Min10 => "10m",
            Every::Min30 => "30m",
            Every::Hour1 => "1h",
            Every::Hour6 => "6h",
            Every::Day1 => "1d",
        }
    }

    pub fn from_name(name: &str) -> Option<Every> {
        Every::ALL.into_iter().find(|e| e.name() == name)
    }

    /// The wait between two pictures, in milliseconds; 0 when never.
    pub fn millis(self) -> u64 {
        match self {
            Every::Never => 0,
            Every::Min1 => 60_000,
            Every::Min10 => 10 * 60_000,
            Every::Min30 => 30 * 60_000,
            Every::Hour1 => 60 * 60_000,
            Every::Hour6 => 6 * 60 * 60_000,
            Every::Day1 => 24 * 60 * 60_000,
        }
    }

    /// The same in whole seconds, as `kept.json` remembers it.
    pub fn secs(self) -> u64 {
        self.millis() / 1000
    }

    /// What the lists call it.
    pub fn label(self) -> &'static str {
        Self::CHOICES.iter().find(|(name, _)| *name == self.name()).map_or("", |(_, words)| words)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_time_reads_back_from_its_name() {
        for e in Every::ALL {
            assert_eq!(Every::from_name(e.name()), Some(e));
        }
        // The list offers every time but "never", which is the switch off.
        assert!(Every::CHOICES.iter().all(|(n, _)| Every::from_name(n).is_some_and(|e| e != Every::Never)));
        assert_eq!(Every::from_name("2m"), None);
        assert_eq!(Every::default(), Every::Day1);
    }

    #[test]
    fn the_times_grow_and_never_waits_for_nothing() {
        let ms: Vec<u64> = Every::ALL.iter().map(|e| e.millis()).collect();
        assert_eq!(ms[0], 0);
        assert!(ms[1..].windows(2).all(|w| w[0] < w[1]));
        assert_eq!((Every::Min1.secs(), Every::Day1.secs()), (60, 24 * 60 * 60));
    }

}
