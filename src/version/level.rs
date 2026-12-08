//! `level.dat`, `world_gen_settings.dat` and `game_rules.dat` (26.4).
//!
//! Shapes are from research section 5 and files saved by the 26.3 server. Wall-clock fields
//! (`Time`, `LastPlayed`) are 0 so output is deterministic.

use crate::nbt::{Compound, Tag};
use crate::world::level::{Difficulty, GameMode, GameRuleValue, LevelSettings};

use super::{ANVIL_VERSION, BUILTIN_DISABLED_PACKS, DATA_VERSION, MC_VERSION, VANILLA_PACK};

fn game_type(m: GameMode) -> i32 {
    match m {
        GameMode::Survival => 0,
        GameMode::Creative => 1,
        GameMode::Adventure => 2,
        GameMode::Spectator => 3,
    }
}

fn difficulty_name(d: Difficulty) -> &'static str {
    match d {
        Difficulty::Peaceful => "peaceful",
        Difficulty::Easy => "easy",
        Difficulty::Normal => "normal",
        Difficulty::Hard => "hard",
    }
}

/// `level.dat` root: `{Data: {...}}`. `packs` are the world datapack ids to enable
/// (`file/<dir>`, see [`super::world_pack_id`]).
///
/// `initialized:1b` skips the game's first-time setup (which would choose its own spawn).
/// A dedicated server overrides the difficulty with its `server.properties`.
pub fn level_dat(settings: &LevelSettings, packs: &[String]) -> Compound {
    let version = Compound::new()
        .with("Id", DATA_VERSION)
        .with("Name", MC_VERSION)
        .with("Series", "main")
        .with("Snapshot", false);
    let difficulty = Compound::new()
        .with("difficulty", difficulty_name(settings.difficulty))
        .with("hardcore", false)
        .with("locked", false);
    let mut enabled = vec![VANILLA_PACK.to_string()];
    enabled.extend(packs.iter().cloned());
    let data_packs = Compound::new()
        .with("Enabled", Tag::strings(&enabled))
        .with("Disabled", Tag::strings(BUILTIN_DISABLED_PACKS));
    let s = settings.spawn;
    let spawn = Compound::new()
        .with("dimension", "minecraft:overworld")
        .with("pos", Tag::IntArray(vec![s.x, s.y, s.z]))
        .with("yaw", settings.spawn_yaw)
        .with("pitch", 0.0f32);
    let data = Compound::new()
        .with("DataVersion", DATA_VERSION)
        .with("Version", version)
        .with("version", ANVIL_VERSION)
        .with("version_history", Tag::List(vec![Tag::Int(DATA_VERSION)]))
        .with("LevelName", settings.name.as_str())
        .with("GameType", game_type(settings.game_mode))
        .with("allowCommands", settings.allow_commands)
        .with("difficulty_settings", difficulty)
        .with("DataPacks", data_packs)
        .with("spawn", spawn)
        .with("initialized", true)
        .with("WasModded", false)
        .with("Time", 0i64)
        .with("LastPlayed", 0i64);
    Compound::new().with("Data", data)
}

/// The SavedData envelope used by files under `data/`: `{data: {...}, DataVersion}`.
fn saved_data(data: Compound) -> Compound {
    Compound::new()
        .with("data", data)
        .with("DataVersion", DATA_VERSION)
}

/// `world_gen_settings.dat`: the seed plus dimension generators [SERVER].
///
/// The overworld is a *void* flat world: one layer of air, biome `the_void`, no features (the
/// void biome's start platform is a feature) and no structures. Every chunk we do not write
/// therefore stays empty: no seams, nothing vanilla spilling into the map. The nether and the
/// end stay vanilla.
pub fn world_gen_settings(seed: u64) -> Compound {
    let air_layer = Compound::new()
        .with("block", "minecraft:air")
        .with("height", 1i32);
    let void_overworld = Compound::new().with("type", "minecraft:flat").with(
        "settings",
        Compound::new()
            .with("biome", "minecraft:the_void")
            .with("features", false)
            .with("lakes", false)
            .with("layers", Tag::List(vec![air_layer.into()]))
            .with("structure_overrides", Tag::List(vec![])),
    );
    let dimension = |ty: &str, generator: Compound| {
        Compound::new()
            .with("type", ty)
            .with("generator", generator)
    };
    let noise = |settings: &str, biome_source: Compound| {
        Compound::new()
            .with("type", "minecraft:noise")
            .with("biome_source", biome_source)
            .with("settings", settings)
    };
    let nether = noise(
        "minecraft:nether",
        Compound::new()
            .with("type", "minecraft:multi_noise")
            .with("preset", "minecraft:nether"),
    );
    let end = noise(
        "minecraft:end",
        Compound::new().with("type", "minecraft:the_end"),
    );
    let dimensions = Compound::new()
        .with(
            "minecraft:overworld",
            dimension("minecraft:overworld", void_overworld),
        )
        .with(
            "minecraft:the_nether",
            dimension("minecraft:the_nether", nether),
        )
        .with("minecraft:the_end", dimension("minecraft:the_end", end));
    saved_data(
        Compound::new()
            // Minecraft seeds are signed 64-bit; keep the bits.
            .with("seed", seed as i64)
            .with("generate_structures", false)
            .with("bonus_chest", false)
            .with("dimensions", dimensions),
    )
}

/// `game_rules.dat`: `{data: {"minecraft:<rule>": value}, DataVersion}`. The server writes
/// every rule; rules we leave out keep their defaults.
pub fn game_rules(settings: &LevelSettings) -> Compound {
    let mut data = Compound::new();
    for (name, value) in &settings.game_rules {
        let key = crate::world::block::namespaced(name);
        match *value {
            GameRuleValue::Bool(b) => data.insert(&key, b),
            GameRuleValue::Int(i) => data.insert(&key, i),
        }
    }
    saved_data(data)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::world::BlockPos;

    #[test]
    fn level_dat_has_the_fields_the_game_reads() {
        let s = LevelSettings::adventure("Demo", 1, BlockPos::new(1, 65, -2));
        let root = level_dat(&s, &["file/demo".to_string()]);
        let Some(Tag::Compound(data)) = root.get("Data") else {
            panic!()
        };
        assert_eq!(data.get("GameType"), Some(&Tag::Int(2)));
        assert_eq!(data.get("initialized"), Some(&Tag::Byte(1)));
        let snbt = Tag::from(data.clone()).to_snbt();
        assert!(
            snbt.contains(r#"Enabled:["vanilla","file/demo"]"#),
            "{snbt}"
        );
        assert!(snbt.contains(r#"pos:[I;1,65,-2]"#), "{snbt}");
    }

    #[test]
    fn negative_seeds_keep_their_bits() {
        let c = world_gen_settings(u64::MAX);
        let Some(Tag::Compound(d)) = c.get("data") else {
            panic!()
        };
        assert_eq!(d.get("seed"), Some(&Tag::Long(-1)));
    }

    #[test]
    fn game_rules_are_namespaced() {
        let s = LevelSettings::adventure("Demo", 1, BlockPos::new(0, 0, 0));
        let snbt = Tag::from(game_rules(&s)).to_snbt();
        assert!(snbt.contains(r#""minecraft:advance_time":0b"#), "{snbt}");
        assert!(snbt.contains(r#""minecraft:fire_spread_radius_around_player":0"#));
        assert!(snbt.contains(r#""minecraft:spawn_mobs":0b"#), "{snbt}");
        assert!(snbt.ends_with(&format!("DataVersion:{DATA_VERSION}}}")));
    }
}
