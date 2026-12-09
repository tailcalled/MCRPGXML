//! Block families: how Minecraft names the variants of one material (`oak_planks` ->
//! `oak_stairs`, `oak_slab`, `oak_door`; `stone_bricks` -> `mossy_stone_bricks`,
//! `cracked_stone_bricks`). The structure builders (`crate::structure`) ask for a palette
//! role's stairs, slab or worn variant through these, never by spelling block ids.
//!
//! Every function answers only with an id that is in the 26.4 block registry
//! (`data/26.4/blocks.txt`), or `None`; callers fall back to the block they had. The naming
//! rules are Minecraft's (checked against the registry by the tests below), so they live in
//! the version layer.

use super::registries::RegistryKind;

/// The wood types (a `<wood>_planks` block exists for each).
pub const WOODS: [&str; 12] = [
    "oak", "spruce", "birch", "jungle", "acacia", "dark_oak", "mangrove", "cherry", "pale_oak",
    "bamboo", "crimson", "warped",
];

fn block(id: String) -> Option<String> {
    RegistryKind::Block.contains(&id).then_some(id)
}

/// The bare id: without `minecraft:` and any `[state]`.
pub fn base(id: &str) -> &str {
    RegistryKind::Block.base_id(id)
}

/// The sixteen dye colours, the longest names first (so `light_gray` isn't read as `gray`).
const DYES: [&str; 16] = [
    "light_blue",
    "light_gray",
    "magenta",
    "orange",
    "yellow",
    "purple",
    "white",
    "black",
    "brown",
    "green",
    "lime",
    "pink",
    "gray",
    "cyan",
    "blue",
    "red",
];

/// `block` (with any state) in the dye colour `color`: its colour prefix replaced, or added
/// (`candle` -> `red_candle`). Unchanged if no such block exists.
pub fn dyed(block: &str, color: &str) -> String {
    let id = block.strip_prefix("minecraft:").unwrap_or(block);
    let (name, state) = id.split_at(id.find('[').unwrap_or(id.len()));
    let plain = DYES
        .iter()
        .find_map(|d| name.strip_prefix(&format!("{d}_")))
        .unwrap_or(name);
    let made = format!("{color}_{plain}");
    if RegistryKind::Block.contains(&made) {
        format!("{made}{state}")
    } else {
        id.to_string()
    }
}

/// The material a block is a form of, with the form's suffix removed: `oak_stairs` -> `oak`,
/// `stone_brick_slab` -> `stone_brick`, `stone_bricks` -> `stone_brick`, `oak_planks` -> `oak`.
fn stem(id: &str) -> &str {
    let id = base(id);
    for suffix in [
        "_stairs",
        "_slab",
        "_wall",
        "_planks",
        "_fence_gate",
        "_fence",
        "_bricks",
        "_tiles",
    ] {
        if let Some(s) = id.strip_suffix(suffix) {
            return match suffix {
                "_bricks" | "_tiles" => &id[..id.len() - 1],
                _ => s,
            };
        }
    }
    id
}

/// The stairs of a block's material: `oak_planks` -> `oak_stairs`, `cobblestone` ->
/// `cobblestone_stairs`, `stone_bricks` -> `stone_brick_stairs`, `mud_bricks` ->
/// `mud_brick_stairs`; stairs themselves are returned as they are.
pub fn stairs_of(id: &str) -> Option<String> {
    let b = base(id);
    if b.ends_with("_stairs") {
        return block(b.to_string());
    }
    let s = stem(b);
    block(format!("{s}_stairs"))
        .or_else(|| block(format!("{}_stairs", b.trim_end_matches("_block"))))
        .or_else(|| wood_of(b).and_then(|w| block(format!("{w}_stairs"))))
}

/// The slab of a block's material (`oak_stairs` -> `oak_slab`, `deepslate_tiles` ->
/// `deepslate_tile_slab`).
pub fn slab_of(id: &str) -> Option<String> {
    let b = base(id);
    if b.ends_with("_slab") {
        return block(b.to_string());
    }
    let s = stem(b);
    block(format!("{s}_slab"))
        .or_else(|| block(format!("{}_slab", b.trim_end_matches("_block"))))
        .or_else(|| wood_of(b).and_then(|w| block(format!("{w}_slab"))))
}

/// The full block of a stairs' or slab's material: `oak_stairs` -> `oak_planks`,
/// `stone_brick_stairs` -> `stone_bricks`, `cobblestone_slab` -> `cobblestone`,
/// `deepslate_tile_stairs` -> `deepslate_tiles`, `quartz_stairs` -> `quartz_block`.
pub fn full_of(id: &str) -> Option<String> {
    let b = base(id);
    let Some(s) = b
        .strip_suffix("_stairs")
        .or_else(|| b.strip_suffix("_slab"))
        .or_else(|| b.strip_suffix("_wall"))
    else {
        return block(b.to_string());
    };
    block(format!("{s}_planks"))
        .or_else(|| block(format!("{s}s")))
        .or_else(|| block(s.to_string()))
        .or_else(|| block(format!("{s}_block")))
}

/// The slab that looks like a ground block the game has none of: gravel's is andesite's, soil's is
/// mud brick's, sand's is sandstone's.
pub fn slab_like(id: &str) -> Option<&'static str> {
    Some(match base(id) {
        "gravel" | "andesite" => "andesite_slab",
        "dirt_path" | "dirt" | "coarse_dirt" | "grass_block" | "rooted_dirt" | "mud" | "podzol"
        | "mycelium" | "moss_block" | "clay" | "farmland" | "soul_soil" => "mud_brick_slab",
        "sand" | "suspicious_sand" => "sandstone_slab",
        "red_sand" => "red_sandstone_slab",
        _ => return None,
    })
}

/// The wall (`cobblestone_wall`) of a block's material.
pub fn wall_of(id: &str) -> Option<String> {
    let s = stem(base(id));
    block(format!("{s}_wall"))
}

/// The wood type a wooden block is made of: `spruce_planks`, `stripped_spruce_log`,
/// `spruce_fence` -> `spruce`.
pub fn wood_of(id: &str) -> Option<&'static str> {
    let b = base(id);
    let b = b.strip_prefix("stripped_").unwrap_or(b);
    // Longest first, so `dark_oak_planks` isn't read as `oak`.
    let mut woods = WOODS;
    woods.sort_by_key(|w| std::cmp::Reverse(w.len()));
    woods.into_iter().find(|w| {
        b.strip_prefix(w)
            .is_some_and(|rest| rest.is_empty() || rest.starts_with('_'))
    })
}

/// A wooden form (`door`, `trapdoor`, `fence`, `fence_gate`, `pressure_plate`, `button`,
/// `sign`, `wall_sign`, `hanging_sign`, `slab`, `stairs`, `planks`, `log`) of a block's wood.
pub fn wood_form(id: &str, form: &str) -> Option<String> {
    let w = wood_of(id)?;
    match form {
        "log" => block(format!("{w}_log"))
            .or_else(|| block(format!("{w}_stem")))
            .or_else(|| block(format!("{w}_block"))),
        _ => block(format!("{w}_{form}")),
    }
}

/// A wood's trunk and leaves, as trees use them ([`wood_forms`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WoodForms {
    /// `birch_log`, `crimson_stem`, `bamboo_block`.
    pub log: String,
    /// `birch_leaves[persistent=true]` (placed leaves that never decay), `nether_wart_block`
    /// and `warped_wart_block` for the nether's stems.
    pub leaves: String,
}

/// The trunk and leaves of a wood named as in [`WOODS`] (`birch`); oak's for a name that
/// isn't a wood, and oak leaves for bamboo (which has none).
pub fn wood_forms(wood: &str) -> WoodForms {
    let planks = format!("{wood}_planks");
    let log = wood_form(&planks, "log").unwrap_or_else(|| "oak_log".into());
    let leaves = block(format!("{wood}_leaves"))
        .map(|l| format!("{l}[persistent=true]"))
        .or_else(|| match wood {
            "crimson" => block("nether_wart_block".into()),
            "warped" => block("warped_wart_block".into()),
            _ => None,
        })
        .unwrap_or_else(|| "oak_leaves[persistent=true]".into());
    WoodForms { log, leaves }
}

/// Whether a block is a tree's trunk as a pillar: a log, stem, wood or hyphae (stripped or
/// not), or a bamboo block.
pub fn is_log(id: &str) -> bool {
    has_axis(id) && wood_of(id).is_some()
}

/// The mossy variant (`cobblestone` -> `mossy_cobblestone`, `stone_brick_stairs` ->
/// `mossy_stone_brick_stairs`).
pub fn mossy_of(id: &str) -> Option<String> {
    let b = base(id);
    if b.starts_with("mossy_") {
        return None;
    }
    block(format!("mossy_{b}"))
}

/// A dressed (cut, smoother) stone to set off a rough one, for quoins and string courses:
/// rubble becomes bricks (`cobblestone` -> `stone_bricks`, `cobbled_deepslate` ->
/// `deepslate_bricks`), bricks and raw stone become polished (`stone_bricks` ->
/// `polished_andesite`, `granite` -> `polished_granite`), sandstone becomes cut. `None` when
/// the block has no such partner (wood, `bricks`...).
pub fn dressed_of(id: &str) -> Option<String> {
    let b = base(id);
    let mapped = match b {
        "cobblestone" | "stone" => "stone_bricks",
        "mossy_cobblestone" => "mossy_stone_bricks",
        "stone_bricks" | "mossy_stone_bricks" | "cracked_stone_bricks" => "polished_andesite",
        "cobbled_deepslate" | "deepslate" => "deepslate_bricks",
        "deepslate_bricks" | "deepslate_tiles" => "polished_deepslate",
        "blackstone" => "polished_blackstone_bricks",
        "polished_blackstone_bricks" => "polished_blackstone",
        "sandstone" => "cut_sandstone",
        "red_sandstone" => "cut_red_sandstone",
        "tuff" => "tuff_bricks",
        "tuff_bricks" => "polished_tuff",
        "mud_bricks" => "packed_mud",
        _ => return block(format!("polished_{b}")),
    };
    block(mapped.to_string())
}

/// The odd blocks mixed into a wall of a masonry block, with their weights: the cracked,
/// mossy and carved variants of its family, or a stone of a near colour among rubble
/// (`stone_bricks` -> cracked, mossy, chiselled stone bricks). Empty for blocks that have
/// none (wood, `bricks`...), so mixing never changes them. Full blocks only.
pub fn masonry_mix(id: &str) -> &'static [(&'static str, u32)] {
    match base(id) {
        "cobblestone" => &[("mossy_cobblestone", 3), ("andesite", 1), ("stone", 1)],
        "mossy_cobblestone" => &[("cobblestone", 3), ("andesite", 1)],
        "stone" => &[("cobblestone", 2), ("andesite", 2)],
        "stone_bricks" => &[
            ("cracked_stone_bricks", 4),
            ("mossy_stone_bricks", 2),
            ("chiseled_stone_bricks", 1),
        ],
        "mossy_stone_bricks" => &[("stone_bricks", 3), ("cracked_stone_bricks", 1)],
        "cobbled_deepslate" => &[("deepslate", 2), ("tuff", 1)],
        "deepslate_bricks" => &[
            ("cracked_deepslate_bricks", 4),
            ("deepslate_tiles", 1),
            ("polished_deepslate", 1),
        ],
        "deepslate_tiles" => &[("cracked_deepslate_tiles", 4), ("deepslate_bricks", 1)],
        "polished_blackstone_bricks" => &[
            ("cracked_polished_blackstone_bricks", 4),
            ("chiseled_polished_blackstone", 1),
        ],
        "blackstone" => &[("polished_blackstone", 1), ("basalt", 1)],
        "sandstone" => &[
            ("cut_sandstone", 2),
            ("smooth_sandstone", 1),
            ("chiseled_sandstone", 1),
        ],
        "red_sandstone" => &[
            ("cut_red_sandstone", 2),
            ("smooth_red_sandstone", 1),
            ("chiseled_red_sandstone", 1),
        ],
        "tuff_bricks" => &[
            ("chiseled_tuff_bricks", 2),
            ("polished_tuff", 1),
            ("tuff", 1),
        ],
        "tuff" => &[("tuff_bricks", 1), ("andesite", 1)],
        "mud_bricks" => &[("packed_mud", 1)],
        "nether_bricks" => &[("cracked_nether_bricks", 3), ("chiseled_nether_bricks", 1)],
        "end_stone_bricks" => &[("end_stone", 1)],
        "andesite" => &[("stone", 1), ("cobblestone", 1)],
        _ => &[],
    }
}

/// The cracked variant (`stone_bricks` -> `cracked_stone_bricks`, `deepslate_tiles` ->
/// `cracked_deepslate_tiles`).
pub fn cracked_of(id: &str) -> Option<String> {
    let b = base(id);
    if b.starts_with("cracked_") {
        return None;
    }
    block(format!("cracked_{b}"))
}

/// For a block that changes by itself over time, the waxed block that looks the same and
/// doesn't: unwaxed copper that isn't fully oxidized (`copper_bulb` -> `waxed_copper_bulb`,
/// `exposed_cut_copper_stairs` -> `waxed_exposed_cut_copper_stairs`). Random ticks age such a
/// block one step (copper -> exposed -> weathered -> oxidized), keeping its other properties,
/// in any ticking chunk: at the default `random_tick_speed` of 3, about once in 20 to 30
/// minutes per block with no other copper near it, also in a forceloaded chunk with no player
/// [JAR: `ChangeOverTimeBlock`; SERVER: docs/research/minecraft-tech.md §31]. Every
/// such block has a `waxed_` twin in the registry, and the fully oxidized ones don't age.
pub fn unweathering_of(id: &str) -> Option<String> {
    let b = base(id);
    if b.starts_with("waxed_") || b.starts_with("oxidized_") {
        return None;
    }
    block(format!("waxed_{b}"))
}

/// Whether a block is a stairs block (it has `facing`, `half` and `shape`).
pub fn is_stairs(id: &str) -> bool {
    base(id).ends_with("_stairs")
}

/// Whether a block is a log-like pillar (it has `axis`): logs, stems, wood, pillars, basalt.
pub fn has_axis(id: &str) -> bool {
    super::block_states::properties(base(id)).is_some_and(|p| p.iter().any(|(k, _)| *k == "axis"))
}

/// Whether a block is a pane or bars-like connector (`glass_pane`, `iron_bars`), a fence or
/// a wall: thin blocks that join their neighbours by the four side properties.
pub fn is_connector(id: &str) -> bool {
    let b = base(id);
    b.ends_with("_pane")
        || b == "iron_bars"
        || b.ends_with("_fence")
        || b.ends_with("_wall")
        || b.ends_with("_bars")
}

/// Whether a block is (roughly) a full solid cube that fences, walls and panes join:
/// not air, a partial block, a plant or a fixture. A heuristic by name; good enough for
/// joining the thin blocks the builders place.
pub fn is_full_cube(id: &str) -> bool {
    const PARTIAL: [&str; 40] = [
        "air",
        "_stairs",
        "_slab",
        "_fence",
        "_wall",
        "_pane",
        "_bars",
        "door",
        "_sign",
        "torch",
        "lantern",
        "carpet",
        "button",
        "pressure_plate",
        "ladder",
        "vine",
        "rail",
        "candle",
        "_bed",
        "chain",
        "banner",
        "lever",
        "_head",
        "skull",
        "flower_pot",
        "campfire",
        "anvil",
        "bell",
        "lectern",
        "cauldron",
        "brewing_stand",
        "enchanting_table",
        "chest",
        "_sapling",
        "flower",
        "short_grass",
        "fern",
        "lichen",
        "rod",
        "water",
    ];
    let b = base(id);
    !b.is_empty() && !PARTIAL.iter().any(|p| b.contains(p))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn copper_that_ages_has_a_waxed_twin() {
        assert_eq!(
            unweathering_of("copper_bulb").as_deref(),
            Some("waxed_copper_bulb")
        );
        assert_eq!(
            unweathering_of("minecraft:copper_bulb[lit=true]").as_deref(),
            Some("waxed_copper_bulb")
        );
        assert_eq!(
            unweathering_of("exposed_cut_copper_stairs").as_deref(),
            Some("waxed_exposed_cut_copper_stairs")
        );
        assert_eq!(
            unweathering_of("copper_block").as_deref(),
            Some("waxed_copper_block")
        );
        assert_eq!(
            unweathering_of("lightning_rod").as_deref(),
            Some("waxed_lightning_rod")
        );
        // Already waxed, fully oxidized (doesn't age further), or not copper.
        assert_eq!(unweathering_of("waxed_copper_bulb"), None);
        assert_eq!(unweathering_of("oxidized_copper_bulb"), None);
        assert_eq!(unweathering_of("stone"), None);
        assert_eq!(unweathering_of("lantern"), None);
    }

    #[test]
    fn forms_of_common_materials() {
        assert_eq!(stairs_of("oak_planks").as_deref(), Some("oak_stairs"));
        assert_eq!(stairs_of("spruce_planks").as_deref(), Some("spruce_stairs"));
        assert_eq!(
            stairs_of("cobblestone").as_deref(),
            Some("cobblestone_stairs")
        );
        assert_eq!(
            stairs_of("stone_bricks").as_deref(),
            Some("stone_brick_stairs")
        );
        assert_eq!(stairs_of("mud_bricks").as_deref(), Some("mud_brick_stairs"));
        assert_eq!(slab_of("oak_stairs").as_deref(), Some("oak_slab"));
        assert_eq!(
            slab_of("deepslate_tile_stairs").as_deref(),
            Some("deepslate_tile_slab")
        );
        assert_eq!(full_of("oak_stairs").as_deref(), Some("oak_planks"));
        assert_eq!(
            full_of("dark_oak_stairs").as_deref(),
            Some("dark_oak_planks")
        );
        assert_eq!(
            full_of("stone_brick_stairs").as_deref(),
            Some("stone_bricks")
        );
        assert_eq!(
            full_of("cobblestone_stairs").as_deref(),
            Some("cobblestone")
        );
        assert_eq!(
            full_of("deepslate_tile_stairs").as_deref(),
            Some("deepslate_tiles")
        );
        assert_eq!(full_of("mud_brick_stairs").as_deref(), Some("mud_bricks"));
        assert_eq!(
            full_of("red_nether_brick_stairs").as_deref(),
            Some("red_nether_bricks")
        );
        assert_eq!(full_of("quartz_stairs").as_deref(), Some("quartz_block"));
        assert_eq!(wall_of("cobblestone").as_deref(), Some("cobblestone_wall"));
        assert_eq!(wall_of("stone_bricks").as_deref(), Some("stone_brick_wall"));
    }

    #[test]
    fn trunks_and_leaves_of_every_wood() {
        let f = super::wood_forms("birch");
        assert_eq!(f.log, "birch_log");
        assert_eq!(f.leaves, "birch_leaves[persistent=true]");
        assert_eq!(super::wood_forms("pale_oak").log, "pale_oak_log");
        assert_eq!(super::wood_forms("crimson").log, "crimson_stem");
        assert_eq!(super::wood_forms("crimson").leaves, "nether_wart_block");
        assert_eq!(super::wood_forms("warped").leaves, "warped_wart_block");
        assert_eq!(super::wood_forms("bamboo").log, "bamboo_block");
        assert_eq!(
            super::wood_forms("bamboo").leaves,
            "oak_leaves[persistent=true]"
        );
        for w in WOODS {
            let f = super::wood_forms(w);
            assert!(is_log(&f.log), "{w}: {}", f.log);
            assert!(RegistryKind::Block.contains(base(&f.leaves)), "{w}");
        }
        assert!(is_log("stripped_spruce_wood[axis=x]"));
        assert!(is_log("warped_hyphae"));
        assert!(!is_log("oak_planks"));
        assert!(!is_log("quartz_pillar"));
        assert!(!is_log("oak_log_stairs"));
        // The prelude's `enum Wood` names exactly these woods.
        let p = crate::check::PRELUDE;
        let start = p.find("enum Wood {").expect("in the prelude") + "enum Wood {".len();
        let body = &p[start..start + p[start..].find('}').expect("closed")];
        let mut declared: Vec<&str> = body.split(',').map(str::trim).collect();
        declared.sort_unstable();
        let mut woods = WOODS;
        woods.sort_unstable();
        assert_eq!(declared, woods);
    }

    #[test]
    fn wood_forms() {
        assert_eq!(wood_of("dark_oak_planks"), Some("dark_oak"));
        assert_eq!(wood_of("stripped_oak_log"), Some("oak"));
        assert_eq!(wood_of("mangrove_fence"), Some("mangrove"));
        assert_eq!(wood_of("cobblestone"), None);
        assert_eq!(
            wood_form("spruce_planks", "door").as_deref(),
            Some("spruce_door")
        );
        assert_eq!(
            wood_form("crimson_planks", "log").as_deref(),
            Some("crimson_stem")
        );
        // Every wood has the forms the builders use.
        for w in WOODS {
            for form in [
                "door", "trapdoor", "fence", "slab", "stairs", "planks", "log",
            ] {
                assert!(
                    wood_form(&format!("{w}_planks"), form).is_some(),
                    "{w} {form}"
                );
            }
        }
    }

    /// Every block a masonry mix names is a real block, and a mix never changes a family
    /// it doesn't know.
    #[test]
    fn masonry_mixes_are_blocks() {
        let known = [
            "cobblestone",
            "mossy_cobblestone",
            "stone",
            "stone_bricks",
            "mossy_stone_bricks",
            "cobbled_deepslate",
            "deepslate_bricks",
            "deepslate_tiles",
            "polished_blackstone_bricks",
            "blackstone",
            "sandstone",
            "red_sandstone",
            "tuff_bricks",
            "tuff",
            "mud_bricks",
            "nether_bricks",
            "end_stone_bricks",
            "andesite",
        ];
        for k in known {
            assert!(!masonry_mix(k).is_empty(), "{k}");
            for (v, w) in masonry_mix(k) {
                assert!(RegistryKind::Block.contains(v), "{k}: {v}");
                assert!(*w > 0);
            }
        }
        assert!(masonry_mix("oak_planks").is_empty());
        assert!(masonry_mix("bricks").is_empty());
    }

    #[test]
    fn worn_variants() {
        assert_eq!(
            mossy_of("cobblestone").as_deref(),
            Some("mossy_cobblestone")
        );
        assert_eq!(
            mossy_of("stone_brick_stairs").as_deref(),
            Some("mossy_stone_brick_stairs")
        );
        assert_eq!(mossy_of("oak_planks"), None);
        assert_eq!(
            cracked_of("stone_bricks").as_deref(),
            Some("cracked_stone_bricks")
        );
        assert_eq!(
            cracked_of("deepslate_tiles").as_deref(),
            Some("cracked_deepslate_tiles")
        );
        assert_eq!(cracked_of("cobblestone"), None);
        assert!(is_stairs("minecraft:oak_stairs[facing=north]"));
        assert!(has_axis("oak_log"));
        assert!(!has_axis("oak_planks"));
        assert!(is_full_cube("stone_bricks"));
        assert!(is_full_cube("grass_block"));
        assert!(!is_full_cube("oak_fence"));
        assert!(!is_full_cube("short_grass"));
    }
}
