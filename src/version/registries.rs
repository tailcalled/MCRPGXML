//! The vanilla registry ids of 26.3: blocks, items, entity types, sounds, particles, mob
//! effects and biomes, without the `minecraft:` prefix.
//!
//! The lists in `data/26.3/*.txt` (one id per line, sorted bytewise) come from Mojang's data
//! generator in the local server jar (`scripts/gen-registries.sh`, [JAR]); they are compiled in,
//! so the checker needs no files at run time. Block states (`lantern[hanging=true]`) are not
//! checked here: only the block id before `[` (the state properties are in
//! [`super::block_states`], for turning blocks).

use std::sync::OnceLock;

/// One registry the checker validates ids against.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub enum RegistryKind {
    Block,
    Item,
    Entity,
    Sound,
    Particle,
    Effect,
    Biome,
}

impl RegistryKind {
    pub const ALL: [RegistryKind; 7] = [
        RegistryKind::Block,
        RegistryKind::Item,
        RegistryKind::Entity,
        RegistryKind::Sound,
        RegistryKind::Particle,
        RegistryKind::Effect,
        RegistryKind::Biome,
    ];

    /// What a person calls one entry: "block", "sound"...
    pub fn noun(self) -> &'static str {
        match self {
            RegistryKind::Block => "block",
            RegistryKind::Item => "item",
            RegistryKind::Entity => "entity type",
            RegistryKind::Sound => "sound",
            RegistryKind::Particle => "particle",
            RegistryKind::Effect => "effect",
            RegistryKind::Biome => "biome",
        }
    }

    fn data(self) -> &'static str {
        match self {
            RegistryKind::Block => include_str!("../../data/26.3/blocks.txt"),
            RegistryKind::Item => include_str!("../../data/26.3/items.txt"),
            RegistryKind::Entity => include_str!("../../data/26.3/entities.txt"),
            RegistryKind::Sound => include_str!("../../data/26.3/sounds.txt"),
            RegistryKind::Particle => include_str!("../../data/26.3/particles.txt"),
            RegistryKind::Effect => include_str!("../../data/26.3/effects.txt"),
            RegistryKind::Biome => include_str!("../../data/26.3/biomes.txt"),
        }
    }

    /// All ids of this registry, sorted bytewise.
    pub fn ids(self) -> &'static [&'static str] {
        static LISTS: [OnceLock<Vec<&'static str>>; 7] = [const { OnceLock::new() }; 7];
        LISTS[self as usize].get_or_init(|| self.data().lines().filter(|l| !l.is_empty()).collect())
    }

    /// Whether `id` (with or without `minecraft:`) is in this registry. For blocks, a state
    /// suffix (`[hanging=true]`) is ignored.
    pub fn contains(self, id: &str) -> bool {
        let id = Self::base_id(self, id);
        self.ids().binary_search(&id).is_ok()
    }

    /// The bare id: without `minecraft:` and, for blocks, without a `[state]` suffix.
    pub fn base_id(self, id: &str) -> &str {
        let id = id.strip_prefix("minecraft:").unwrap_or(id);
        if self == RegistryKind::Block {
            id.split('[').next().unwrap_or(id)
        } else {
            id
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lists_are_sorted_and_nonempty() {
        for r in RegistryKind::ALL {
            let ids = r.ids();
            assert!(ids.len() > 30, "{r:?}: {}", ids.len());
            assert!(ids.windows(2).all(|w| w[0] < w[1]), "{r:?} not sorted");
        }
    }

    #[test]
    fn known_ids_resolve() {
        assert!(RegistryKind::Block.contains("soul_lantern"));
        assert!(RegistryKind::Block.contains("lantern[hanging=true]"));
        assert!(RegistryKind::Block.contains("minecraft:chest"));
        assert!(!RegistryKind::Block.contains("emerald"));
        assert!(RegistryKind::Item.contains("emerald"));
        assert!(RegistryKind::Entity.contains("wither_skeleton"));
        assert!(RegistryKind::Sound.contains("block.bell.use"));
        assert!(RegistryKind::Particle.contains("end_rod"));
        assert!(RegistryKind::Effect.contains("darkness"));
        assert!(RegistryKind::Biome.contains("stony_shore"));
        assert!(!RegistryKind::Biome.contains("lava_lake"));
    }
}
