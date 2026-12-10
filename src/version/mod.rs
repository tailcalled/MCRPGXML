//! The version layer: **every** Minecraft-version-specific number, name and schema.
//!
//! Target: Minecraft Java Edition 26.4. Retargeting another version should only touch this
//! module (and its tests). Sources for every value are in `docs/research/minecraft-tech.md`;
//! tags there: [JAR] read from the jar, [SERVER] confirmed on the dedicated server (each says
//! which version it was checked on; facts checked on 26.3 were rechecked for 26.4 where 26.4 changed).
//!
//! - this file: version numbers, folder and file names, pack.mcmeta, game rule names;
//! - [`biomes`]: fog biomes (an area's `fog` and `dark`), copies of a vanilla biome's settings;
//! - [`block_states`]: every block's state properties, and how a quarter turn changes them;
//! - [`chunk`]: how the version-neutral world model becomes chunk / entity-chunk NBT;
//! - [`commands`]: the command, text-component and advancement syntax the script compiler emits;
//! - [`level`]: `level.dat`, `world_gen_settings.dat`, `game_rules.dat`;
//! - [`looks`]: block colours and rough shapes for the map renderer (`crate::render`);
//! - [`texture_colors`]: generates looks' colour table from the client jar's textures;
//! - [`loot`]: loot tables (one stack each, for reactive containers);
//! - [`moving`]: blocks with a state of their own (levers, doors) and those that answer a hand;
//! - [`server`]: the recommended `server.properties` for dedicated servers;
//! - [`structure`]: structure templates (`.nbt`) and the `place template` command;
//! - [`registries`]: the vanilla block, item, entity, sound, particle, effect and biome ids.

/// `include_str!` of a file in this version's generated data folder (`data/26.4/`, the same as
/// [`DATA_DIR`], which a test checks; `scripts/gen-registries.sh` and `rmlc gen-colors` write it).
/// The one place in the code that names the folder of the data files compiled in.
macro_rules! version_data {
    ($file:literal) => {
        include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/data/26.4/", $file))
    };
}

pub mod biomes;
pub mod block_states;
pub mod chunk;
pub mod climate;
pub mod commands;
pub mod families;
pub mod level;
pub mod looks;
pub mod loot;
pub mod moving;
pub mod registries;
pub mod server;
pub mod structure;
pub mod text_style;
pub mod texture_colors;

/// Human-readable target version.
pub const MC_VERSION: &str = "26.4";

/// The generated data folder (relative to the repository root) that [`version_data!`] reads.
pub const DATA_DIR: &str = "data/26.4";

/// The renderer's colour table, which `rmlc gen-colors` writes ([`texture_colors`]).
pub const BLOCK_COLORS_FILE: &str = "data/26.4/block_colors.txt";

/// `DataVersion` stamped on level.dat, SavedData files and every chunk [JAR `version.json`].
pub const DATA_VERSION: i32 = 5136;

/// Anvil marker in level.dat `version` [JAR].
pub const ANVIL_VERSION: i32 = 19133;

/// Data pack format range for pack.mcmeta (26.4 = format 129.0) [JAR `version.json`, SERVER]. Since
/// 1.21.9 `min_format`/`max_format` replace `pack_format`; an int `max_format` means any minor of 129.
pub const PACK_MIN_FORMAT: u32 = 129;
pub const PACK_MAX_FORMAT: u32 = 129;

/// Overworld vertical extent (dimension type `minecraft:overworld`).
pub const OVERWORLD_MIN_Y: i32 = -64;
pub const OVERWORLD_HEIGHT: i32 = 384;

// --- World folder layout (26.1 restructure) [WIKI, SERVER] -----------------------------------

pub const LEVEL_DAT_FILE: &str = "level.dat";
/// Seed and dimension generators (moved out of level.dat in 26.1). Without it the game falls
/// back to vanilla terrain with a random seed for every chunk we did not write.
pub const WORLD_GEN_SETTINGS_FILE: &str = "data/minecraft/world_gen_settings.dat";
/// Game rules (moved out of level.dat in 26.1).
pub const GAME_RULES_FILE: &str = "data/minecraft/game_rules.dat";
/// Overworld block chunks (`r.X.Z.mca`). Was `region/` before 26.1.
pub const OVERWORLD_REGION_DIR: &str = "dimensions/minecraft/overworld/region";
/// Overworld entity chunks (`r.X.Z.mca`), separate from blocks since 1.17.
pub const OVERWORLD_ENTITIES_DIR: &str = "dimensions/minecraft/overworld/entities";
/// World-local datapacks, enabled automatically on load.
pub const DATAPACKS_DIR: &str = "datapacks";

/// Region file name for region `(rx, rz)`.
pub fn region_file_name(rx: i32, rz: i32) -> String {
    format!("r.{rx}.{rz}.mca")
}

// --- Datapack layout [WIKI, SERVER] ----------------------------------------------------------

pub const PACK_MCMETA_FILE: &str = "pack.mcmeta";
/// Folder names inside `data/<namespace>/` (singular since 1.21).
pub const FUNCTION_DIR: &str = "function";
pub const FUNCTION_EXT: &str = "mcfunction";
pub const FUNCTION_TAG_DIR: &str = "tags/function";
/// Advancements (event hooks). A reloadable resource, not a dynamic registry: no
/// "experimental settings" warning (research section 2).
pub const ADVANCEMENT_DIR: &str = "advancement";
/// Structure templates (`.nbt`, gzipped), placeable with `/place template`. Not a dynamic
/// registry, so it does not trigger the "experimental settings" warning (research section 2).
pub const STRUCTURE_DIR: &str = "structure";
/// Loot tables (`loot insert`; a reloadable resource, not a dynamic registry) [JAR
/// `Registries.LOOT_TABLE` folder `loot_table`].
pub const LOOT_TABLE_DIR: &str = "loot_table";
/// Function tags the game runs on (re)load and every tick.
pub const LOAD_TAG: (&str, &str) = ("minecraft", "load");
pub const TICK_TAG: (&str, &str) = ("minecraft", "tick");

/// How the game names a pack in `<world>/datapacks/<dir>` (in level.dat and `/datapack list`).
pub fn world_pack_id(dir_name: &str) -> String {
    format!("file/{dir_name}")
}

/// The built-in pack every world enables.
pub const VANILLA_PACK: &str = "vanilla";

/// Built-in packs that need experimental features; a new 26.4 world lists them as disabled
/// [SERVER], and so do we.
pub const BUILTIN_DISABLED_PACKS: [&str; 3] = [
    "minecart_improvements",
    "redstone_experiments",
    "trade_rebalance",
];

/// `pack.mcmeta` contents for a data pack of this version.
pub fn pack_mcmeta(description: &str) -> String {
    format!(
        "{{\n  \"pack\": {{\n    \"description\": {},\n    \"min_format\": {PACK_MIN_FORMAT},\n    \"max_format\": {PACK_MAX_FORMAT}\n  }}\n}}\n",
        json_string(description)
    )
}

/// A JSON string literal (quoted, escaped).
pub fn json_string(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

// --- Game rules ------------------------------------------------------------------------------

/// Game rule names (snake_case since 1.21.11) [JAR `GameRules`, SERVER].
pub mod rules {
    /// Day/night cycle (was `doDaylightCycle`).
    pub const ADVANCE_TIME: &str = "advance_time";
    /// Weather changes (was `doWeatherCycle`).
    pub const ADVANCE_WEATHER: &str = "advance_weather";
    pub const MOB_GRIEFING: &str = "mob_griefing";
    /// Natural mob spawning (was `doMobSpawning`) [JAR `GameRules.SPAWN_MOBS`, read by
    /// `ServerChunkCache` before it runs the natural spawner]. Off in adventure maps: only the
    /// map's own spawners make mobs. `/summon` and the map's scripts are not affected.
    pub const SPAWN_MOBS: &str = "spawn_mobs";
    pub const SPAWN_PHANTOMS: &str = "spawn_phantoms";
    pub const SPAWN_PATROLS: &str = "spawn_patrols";
    pub const SPAWN_WANDERING_TRADERS: &str = "spawn_wandering_traders";
    /// Integer: how far from the world spawn a joining or respawning player may be placed
    /// (default 10). Adventure maps want 0: players appear exactly where the map says.
    pub const RESPAWN_RADIUS: &str = "respawn_radius";
    /// Integer; 0 = fire never spreads (research section 5).
    pub const FIRE_SPREAD_RADIUS: &str = "fire_spread_radius_around_player";
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pack_mcmeta_uses_the_format_range() {
        assert_eq!(
            pack_mcmeta("Demo \"pack\""),
            format!(
                "{{\n  \"pack\": {{\n    \"description\": \"Demo \\\"pack\\\"\",\n    \"min_format\": {PACK_MIN_FORMAT},\n    \"max_format\": {PACK_MAX_FORMAT}\n  }}\n}}\n"
            )
        );
    }

    #[test]
    fn data_files_are_this_versions() {
        assert_eq!(DATA_DIR, format!("data/{MC_VERSION}"));
        assert_eq!(BLOCK_COLORS_FILE, format!("{DATA_DIR}/block_colors.txt"));
        let root = env!("CARGO_MANIFEST_DIR");
        let on_disk = std::fs::read_to_string(format!("{root}/{DATA_DIR}/biomes.txt")).unwrap();
        assert_eq!(version_data!("biomes.txt"), on_disk);
    }

    #[test]
    fn json_strings_escape_control_characters() {
        assert_eq!(json_string("a\u{1}b\\"), "\"a\\u0001b\\\\\"");
    }
}
