//! How blocks look in the map renderer (`crate::render`): a flat colour, an opacity and a rough
//! shape (a box inside the block cell) for every block state.
//!
//! The colours are hand-made (`data/26.3/block_colors.txt`), not extracted from game textures.
//! Block families are derived by rules here instead of being listed one by one: `oak_stairs`
//! takes the colour of `oak_planks`, `red_carpet` of `red_wool`, `waxed_cut_copper` of
//! `cut_copper`, and so on. Shapes come from the id (`_slab`, `_fence`, `_door`...) and a few
//! state properties (`type` of slabs, `facing` of doors, `layers` of snow). These rules depend
//! on 26.3's block ids, which is why they live in the version layer.
//!
//! A block that neither the table nor a rule covers still gets a colour (derived from a hash of
//! its id, so it is stable) and is reported as unknown, so gaps in the table show up.

use std::sync::OnceLock;

use crate::world::BlockState;

/// A box inside one block cell, in sixteenths of a block: `min` and `max` per axis (x, y, z),
/// `0 <= min < max <= 16`. World orientation (x east, y up, z south).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct BlockShape {
    pub min: [u8; 3],
    pub max: [u8; 3],
}

impl BlockShape {
    pub const FULL: BlockShape = BlockShape::new([0, 0, 0], [16, 16, 16]);
    /// Carpets, rails, pressure plates (drawn a little thicker than in game, to be visible).
    pub const FLAT: BlockShape = BlockShape::new([0, 0, 0], [16, 2, 16]);
    /// Flowers, grass, crops, saplings: a small bush-sized box.
    pub const PLANT: BlockShape = BlockShape::new([3, 0, 3], [13, 12, 13]);
    /// Torches, lanterns, pots, heads, buttons.
    pub const SMALL: BlockShape = BlockShape::new([5, 0, 5], [11, 10, 11]);
    /// Hanging lanterns: a small box at the top of the cell.
    pub const HANGING: BlockShape = BlockShape::new([5, 6, 5], [11, 16, 11]);
    /// Fences, walls, panes, bars, rods (connections are not drawn).
    pub const POST: BlockShape = BlockShape::new([6, 0, 6], [10, 16, 10]);
    pub const SLAB_BOTTOM: BlockShape = BlockShape::new([0, 0, 0], [16, 8, 16]);
    pub const SLAB_TOP: BlockShape = BlockShape::new([0, 8, 0], [16, 16, 16]);

    pub const fn new(min: [u8; 3], max: [u8; 3]) -> Self {
        BlockShape { min, max }
    }

    /// Whether the shape fills the whole cell (only those hide their neighbours' faces).
    pub fn is_full(&self) -> bool {
        *self == Self::FULL
    }

    /// Whether the shape covers the whole 16x16 footprint (ground, for hillshading).
    pub fn covers_footprint(&self) -> bool {
        self.min[0] == 0 && self.min[2] == 0 && self.max[0] == 16 && self.max[2] == 16
    }
}

/// How one block state is drawn.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BlockLook {
    pub rgb: [u8; 3],
    /// 255 = opaque; water, glass and ice are translucent.
    pub alpha: u8,
    pub shape: BlockShape,
    /// A second box drawn with `shape`: a stair's step on its slab.
    pub part: Option<BlockShape>,
    /// False when neither the colour table nor a family rule knew the block: `rgb` is then a
    /// stable colour derived from the id.
    pub known: bool,
}

/// How a block state looks, or `None` for blocks that are never drawn (air, barriers, light).
pub fn look(state: &BlockState) -> Option<BlockLook> {
    if state.is_air() {
        return None;
    }
    let Some(id) = state.id().strip_prefix("minecraft:") else {
        return Some(unknown(state.id(), BlockShape::FULL));
    };
    let rule = rule_shape(id, state);
    let part = stair_step(id, state);
    if let Some(e) = find(id) {
        if e.flag == Some(Flag::Hidden) {
            return None;
        }
        let shape = rule
            .or_else(|| e.flag.map(Flag::shape))
            .unwrap_or(BlockShape::FULL);
        return Some(BlockLook {
            rgb: e.rgb,
            alpha: e.alpha,
            shape,
            part,
            known: true,
        });
    }
    let shape = rule.unwrap_or(BlockShape::FULL);
    match derive(id, 0) {
        Some(e) if e.flag == Some(Flag::Hidden) => None,
        Some(e) => Some(BlockLook {
            rgb: e.rgb,
            alpha: e.alpha,
            shape,
            part,
            known: true,
        }),
        None => Some(BlockLook {
            part,
            ..unknown(id, shape)
        }),
    }
}

/// A stable mid-range colour for a block the table does not know (FNV-1a of the id).
fn unknown(id: &str, shape: BlockShape) -> BlockLook {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in id.bytes() {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    let c = |shift: u32| 48 + ((h >> shift) & 0xff) as u8 % 176;
    BlockLook {
        rgb: [c(0), c(8), c(16)],
        alpha: 255,
        shape,
        part: None,
        known: false,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Flag {
    Plant,
    Small,
    Flat,
    Post,
    Hidden,
}

impl Flag {
    fn shape(self) -> BlockShape {
        match self {
            Flag::Plant => BlockShape::PLANT,
            Flag::Small => BlockShape::SMALL,
            Flag::Flat => BlockShape::FLAT,
            Flag::Post => BlockShape::POST,
            Flag::Hidden => BlockShape::FULL,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Entry {
    rgb: [u8; 3],
    alpha: u8,
    flag: Option<Flag>,
}

const TABLE_TEXT: &str = include_str!("../../data/26.3/block_colors.txt");

/// The parsed table, sorted by id. A malformed line is a bug in the data file (a test parses
/// every line), so it panics with the line.
fn table() -> &'static [(&'static str, Entry)] {
    static TABLE: OnceLock<Vec<(&'static str, Entry)>> = OnceLock::new();
    TABLE.get_or_init(|| {
        let mut rows: Vec<(&'static str, Entry)> = TABLE_TEXT
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty() && !l.starts_with('#'))
            .map(|l| parse_line(l).unwrap_or_else(|e| panic!("block_colors.txt: {e}: {l:?}")))
            .collect();
        rows.sort_by_key(|r| r.0);
        rows
    })
}

fn parse_line(line: &'static str) -> Result<(&'static str, Entry), String> {
    let mut words = line.split_whitespace();
    let id = words.next().ok_or("empty line")?;
    let hex = words
        .next()
        .and_then(|w| w.strip_prefix('#'))
        .filter(|h| h.len() == 6)
        .ok_or("expected a colour `#rrggbb` after the id")?;
    let byte = |i: usize| u8::from_str_radix(&hex[i..i + 2], 16).map_err(|e| e.to_string());
    let mut e = Entry {
        rgb: [byte(0)?, byte(2)?, byte(4)?],
        alpha: 255,
        flag: None,
    };
    for w in words {
        let flag = match w {
            "plant" => Flag::Plant,
            "small" => Flag::Small,
            "flat" => Flag::Flat,
            "post" => Flag::Post,
            "hidden" => Flag::Hidden,
            _ => {
                let a = w
                    .strip_prefix('a')
                    .and_then(|n| n.parse().ok())
                    .ok_or_else(|| format!("unknown flag `{w}`"))?;
                e.alpha = a;
                continue;
            }
        };
        if e.flag.replace(flag).is_some() {
            return Err("more than one shape flag".into());
        }
    }
    Ok((id, e))
}

fn find(id: &str) -> Option<Entry> {
    let t = table();
    t.binary_search_by_key(&id, |r| r.0).ok().map(|i| t[i].1)
}

/// Shape suffixes whose colour is the base block's: `stone_brick_stairs` -> `stone_bricks`.
/// Longest first where one is a suffix of another.
const FAMILY_SUFFIXES: [&str; 28] = [
    "_wall_hanging_sign",
    "_hanging_sign",
    "_wall_sign",
    "_sign",
    "_shelf",
    "_fence_gate",
    "_fence",
    "_pressure_plate",
    "_button",
    "_trapdoor",
    "_door",
    "_stairs",
    "_slab",
    "_wall",
    "_carpet",
    "_pane",
    "_wall_banner",
    "_banner",
    "_bed",
    "_candle_cake",
    "_candle",
    "_bars",
    "_chain",
    "_lantern",
    "_bulb",
    "_grate",
    "_golem_statue",
    "_lightning_rod",
];

/// Where a family's base block may be called: `oak` -> `oak_planks`, `brick` -> `bricks`,
/// `red` -> `red_wool`, `exposed` -> `exposed_copper`.
const BASE_FORMS: [&str; 6] = ["", "s", "_planks", "_block", "_wool", "_copper"];

/// Derived colours (see the module comment). `depth` caps the rule chain.
fn derive(id: &str, depth: u32) -> Option<Entry> {
    if depth > 4 {
        return None;
    }
    let again = |s: &str| find(s).or_else(|| derive(s, depth + 1));
    for prefix in ["waxed_", "infested_", "potted_"] {
        if let Some(rest) = id.strip_prefix(prefix) {
            return again(rest);
        }
    }
    if let Some(rest) = id.strip_prefix("stripped_") {
        for suffix in ["_log", "_wood", "_stem", "_hyphae", "_block"] {
            if let Some(base) = rest.strip_suffix(suffix) {
                return again(&format!("{base}_planks"));
            }
        }
    }
    let swaps: [(&str, &str); 12] = [
        ("_stained_glass", "_wool"),
        ("_concrete_powder", "_concrete"),
        ("_glazed_terracotta", "_concrete"),
        ("_shulker_box", "_concrete"),
        ("_wood", "_log"),
        ("_hyphae", "_stem"),
        ("_sapling", "_leaves"),
        ("_coral_wall_fan", "_coral_block"),
        ("_coral_fan", "_coral_block"),
        ("_coral", "_coral_block"),
        ("_wall_torch", "_torch"),
        ("_cauldron", "cauldron"),
    ];
    for (from, to) in swaps {
        if let Some(base) = id.strip_suffix(from) {
            let target = if to == "cauldron" {
                to.to_string()
            } else {
                format!("{base}{to}")
            };
            let mut e = again(&target)?;
            match from {
                "_stained_glass" => e.alpha = 130,
                "_concrete_powder" => e.rgb = e.rgb.map(|c| c + (255 - c) / 5),
                _ => {}
            }
            e.flag = None;
            return Some(e);
        }
    }
    for (from, to) in [("_wall_head", "_head"), ("_wall_skull", "_skull")] {
        if let Some(base) = id.strip_suffix(from) {
            return again(&format!("{base}{to}"));
        }
    }
    for suffix in FAMILY_SUFFIXES {
        if let Some(base) = id.strip_suffix(suffix) {
            for form in BASE_FORMS {
                if let Some(mut e) = again(&format!("{base}{form}")) {
                    e.flag = e.flag.filter(|f| *f == Flag::Hidden);
                    return Some(e);
                }
            }
            return None;
        }
    }
    None
}

fn prop<'a>(state: &'a BlockState, key: &str) -> Option<&'a str> {
    state
        .properties()
        .iter()
        .find(|(k, _)| k == key)
        .map(|(_, v)| v.as_str())
}

/// A box that is thin along x or z (doors, gates), from the block's `facing`.
fn panel(state: &BlockState) -> BlockShape {
    match prop(state, "facing") {
        Some("east" | "west") => BlockShape::new([6, 0, 0], [10, 16, 16]),
        _ => BlockShape::new([0, 0, 6], [16, 16, 10]),
    }
}

/// The shape implied by the id and state, if a rule covers it.
/// A stair's step: the half block standing on (or hanging under) its slab, on the side it
/// faces. Corner shapes are drawn straight.
fn stair_step(id: &str, state: &BlockState) -> Option<BlockShape> {
    if !id.ends_with("_stairs") {
        return None;
    }
    let (y0, y1) = if prop(state, "half") == Some("top") {
        (0, 8)
    } else {
        (8, 16)
    };
    let ([x0, x1], [z0, z1]) = match prop(state, "facing") {
        Some("east") => ([8, 16], [0, 16]),
        Some("west") => ([0, 8], [0, 16]),
        Some("south") => ([0, 16], [8, 16]),
        _ => ([0, 16], [0, 8]),
    };
    Some(BlockShape::new([x0, y0, z0], [x1, y1, z1]))
}

fn rule_shape(id: &str, state: &BlockState) -> Option<BlockShape> {
    let ends = |s: &[&str]| s.iter().any(|x| id.ends_with(x));
    if id.ends_with("_slab") {
        return Some(match prop(state, "type") {
            Some("top") => BlockShape::SLAB_TOP,
            Some("double") => BlockShape::FULL,
            _ => BlockShape::SLAB_BOTTOM,
        });
    }
    if id == "snow" {
        let layers: u8 = prop(state, "layers")
            .and_then(|l| l.parse().ok())
            .unwrap_or(1);
        return Some(BlockShape::new([0, 0, 0], [16, 2 * layers.clamp(1, 8), 16]));
    }
    if id.ends_with("_stairs") {
        // The slab half; the step is `stair_step`.
        return Some(if prop(state, "half") == Some("top") {
            BlockShape::SLAB_TOP
        } else {
            BlockShape::SLAB_BOTTOM
        });
    }
    if id == "jack_o_lantern" || id == "sea_lantern" {
        return Some(BlockShape::FULL);
    }
    if (id == "lantern" || id.ends_with("_lantern")) && prop(state, "hanging") == Some("true") {
        return Some(BlockShape::HANGING);
    }
    if id.starts_with("potted_") || ends(&["_torch", "_lantern", "_head", "_skull", "_button"]) {
        return Some(BlockShape::SMALL);
    }
    if ends(&["_sign", "_candle"]) {
        return Some(BlockShape::SMALL);
    }
    if ends(&["_door", "_fence_gate"]) {
        return Some(panel(state));
    }
    if ends(&["_carpet", "_pressure_plate", "_trapdoor", "_rail"]) || id == "rail" {
        return Some(BlockShape::FLAT);
    }
    if ends(&[
        "_fence", "_wall", "_pane", "_bars", "_chain", "_rod", "_banner",
    ]) {
        return Some(BlockShape::POST);
    }
    if id.ends_with("_bed") {
        return Some(BlockShape::new([0, 0, 0], [16, 9, 16]));
    }
    if id.ends_with("_candle_cake") {
        return Some(BlockShape::SLAB_BOTTOM);
    }
    if ends(&[
        "_sapling",
        "_tulip",
        "_coral",
        "_coral_fan",
        "_coral_wall_fan",
    ]) {
        return Some(BlockShape::PLANT);
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::version::registries::RegistryKind;

    fn look_of(s: &str) -> Option<BlockLook> {
        look(&BlockState::parse(s).unwrap())
    }

    fn rgb_of(id: &str) -> [u8; 3] {
        find(id).unwrap().rgb
    }

    #[test]
    fn every_table_line_parses_and_names_a_real_block() {
        let t = table();
        assert!(t.len() > 300, "table has {} rows", t.len());
        for w in t.windows(2) {
            assert_ne!(w[0].0, w[1].0, "duplicate row");
        }
        for (id, _) in t {
            assert!(
                RegistryKind::Block.contains(id),
                "`{id}` is not a 26.3 block"
            );
        }
    }

    #[test]
    fn families_take_their_base_colour() {
        let planks = rgb_of("oak_planks");
        for id in [
            "oak_stairs",
            "oak_slab",
            "oak_fence",
            "oak_door",
            "oak_wall_sign",
        ] {
            assert_eq!(look_of(id).unwrap().rgb, planks, "{id}");
        }
        assert_eq!(
            look_of("stone_brick_wall").unwrap().rgb,
            rgb_of("stone_bricks")
        );
        assert_eq!(look_of("red_carpet").unwrap().rgb, rgb_of("red_wool"));
        assert_eq!(look_of("blue_bed").unwrap().rgb, rgb_of("blue_wool"));
        assert_eq!(
            look_of("quartz_stairs").unwrap().rgb,
            rgb_of("quartz_block")
        );
        assert_eq!(
            look_of("waxed_exposed_cut_copper_stairs").unwrap().rgb,
            rgb_of("exposed_cut_copper")
        );
        assert_eq!(
            look_of("stripped_spruce_log").unwrap().rgb,
            rgb_of("spruce_planks")
        );
        assert_eq!(look_of("birch_wood").unwrap().rgb, rgb_of("birch_log"));
        let glass = look_of("lime_stained_glass_pane").unwrap();
        assert_eq!((glass.rgb, glass.alpha), (rgb_of("lime_wool"), 130));
        assert_eq!(glass.shape, BlockShape::POST);
    }

    #[test]
    fn shapes_follow_ids_and_states() {
        assert_eq!(look_of("stone").unwrap().shape, BlockShape::FULL);
        assert_eq!(look_of("poppy").unwrap().shape, BlockShape::PLANT);
        assert_eq!(look_of("oak_sapling").unwrap().shape, BlockShape::PLANT);
        assert_eq!(look_of("potted_poppy").unwrap().shape, BlockShape::SMALL);
        assert_eq!(
            look_of("lantern[hanging=false]").unwrap().shape,
            BlockShape::SMALL
        );
        assert_eq!(
            look_of("lantern[hanging=true]").unwrap().shape,
            BlockShape::HANGING
        );
        assert_eq!(look_of("jack_o_lantern").unwrap().shape, BlockShape::FULL);
        assert_eq!(
            look_of("oak_slab[type=top]").unwrap().shape,
            BlockShape::SLAB_TOP
        );
        assert_eq!(look_of("oak_slab").unwrap().shape, BlockShape::SLAB_BOTTOM);
        // Stairs: the slab half, and the step on the side they face.
        let st = look_of("bamboo_stairs[facing=east,half=bottom]").unwrap();
        assert_eq!(st.shape, BlockShape::SLAB_BOTTOM);
        assert_eq!(st.part, Some(BlockShape::new([8, 8, 0], [16, 16, 16])));
        let st = look_of("oak_stairs[facing=north,half=top]").unwrap();
        assert_eq!(st.shape, BlockShape::SLAB_TOP);
        assert_eq!(st.part, Some(BlockShape::new([0, 0, 0], [16, 8, 8])));
        assert_eq!(look_of("oak_slab").unwrap().part, None);
        assert_eq!(
            look_of("snow[layers=4]").unwrap().shape,
            BlockShape::new([0, 0, 0], [16, 8, 16])
        );
        let ns = look_of("oak_door[facing=north]").unwrap().shape;
        let ew = look_of("oak_door[facing=east]").unwrap().shape;
        assert_eq!((ns.min[2], ns.max[2]), (6, 10));
        assert_eq!((ew.min[0], ew.max[0]), (6, 10));
    }

    #[test]
    fn hidden_and_air_blocks_are_not_drawn() {
        for id in ["air", "cave_air", "barrier", "light", "structure_void"] {
            assert_eq!(look_of(id), None, "{id}");
        }
    }

    #[test]
    fn unknown_blocks_get_a_stable_colour_and_are_marked() {
        let a = look_of("cinnabar").unwrap();
        assert!(!a.known);
        assert_eq!(a, look_of("cinnabar").unwrap());
        assert_ne!(a.rgb, look_of("sulfur").unwrap().rgb);
        // Pinned so the fallback colours never change silently.
        assert_eq!(unknown("cinnabar", BlockShape::FULL).rgb, [61, 89, 101]);
        assert!(!look_of("othermod:thing").unwrap().known);
    }

    #[test]
    fn translucent_blocks_have_alpha() {
        assert!(look_of("water[level=0]").unwrap().alpha < 255);
        assert!(look_of("glass").unwrap().alpha < 255);
        assert_eq!(look_of("stone").unwrap().alpha, 255);
    }
}
