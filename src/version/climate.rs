//! Biome temperatures (26.3), from the vanilla data pack (`data/26.3/biome_temperatures.txt`,
//! written by `scripts/gen-registries.sh`).
//!
//! The game freezes water into ice, and lets snow fall and settle, wherever a biome's
//! temperature at a block is below [`FREEZING`]. Above y [`COOL_FROM`] the temperature drops by
//! [`COOL_PER_BLOCK`] per block (plus a little noise worth up to about 8 blocks), and a biome
//! with the `frozen` modifier (`frozen_ocean`) freezes in patches whatever its temperature.

use std::sync::OnceLock;

/// Below this, water freezes and snow falls.
pub const FREEZING: f32 = 0.15;
/// Above this y the temperature drops with height.
pub const COOL_FROM: i32 = 80;
/// The drop per block above [`COOL_FROM`] (`0.05 / 40`).
pub const COOL_PER_BLOCK: f32 = 0.05 / 40.0;
/// The height noise's reach, in blocks: a margin for checks.
pub const COOL_NOISE: i32 = 8;

fn table() -> &'static [(&'static str, f32, bool)] {
    static T: OnceLock<Vec<(&'static str, f32, bool)>> = OnceLock::new();
    T.get_or_init(|| {
        include_str!("../../data/26.3/biome_temperatures.txt")
            .lines()
            .filter_map(|l| {
                let mut w = l.split_whitespace();
                let name = w.next()?;
                let t = w.next()?.parse().ok()?;
                Some((name, t, w.next() == Some("frozen")))
            })
            .collect()
    })
}

/// A biome's base temperature and whether it has the `frozen` modifier.
pub fn temperature(biome: &str) -> Option<(f32, bool)> {
    let b = biome.strip_prefix("minecraft:").unwrap_or(biome);
    table()
        .binary_search_by(|e| e.0.cmp(b))
        .ok()
        .map(|k| (table()[k].1, table()[k].2))
}

/// A biome's temperature at `y`, at its coldest (the height noise's margin included), or
/// `None` for an unknown biome or one that freezes in patches anyway (`frozen`).
pub fn coldest(biome: &str, y: i32) -> Option<f32> {
    match temperature(biome) {
        None | Some((_, true)) => None,
        Some((t, false)) => {
            let above = (y + COOL_NOISE - COOL_FROM).max(0);
            Some(t - above as f32 * COOL_PER_BLOCK)
        }
    }
}

/// Whether water at `y` in `biome` could ever freeze (or snow settle there). Unknown biomes
/// count as cold.
pub fn may_freeze(biome: &str, y: i32) -> bool {
    coldest(biome, y).is_none_or(|t| t < FREEZING)
}

/// Whether `biome` is well clear of freezing at `y` (at least 0.3: water goes there, so
/// leave a margin for anything the rules above don't capture).
pub fn mild(biome: &str, y: i32) -> bool {
    coldest(biome, y).is_some_and(|t| t >= 0.3)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn temperatures_from_the_data_pack() {
        assert_eq!(temperature("plains"), Some((0.8, false)));
        assert_eq!(temperature("minecraft:frozen_ocean"), Some((0.0, true)));
        assert!(may_freeze("snowy_taiga", 63));
        assert!(!may_freeze("ocean", 63));
        assert!(mild("ocean", 63) && !mild("stony_shore", 63));
        assert!(!may_freeze("stony_shore", 63));
        assert!(may_freeze("stony_shore", 130), "cold up high");
        assert!(may_freeze("no_such_biome", 63));
    }
}
