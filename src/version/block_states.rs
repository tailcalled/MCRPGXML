//! The block-state properties of 26.3 blocks, and how a quarter turn changes them.
//!
//! `data/26.3/block_states.txt` comes from Mojang's data generator (`blocks.json` report, via
//! `scripts/gen-registries.sh`) [JAR]: every block that has properties, each property with its
//! values, the default first. It is compiled in.
//!
//! [`rotate`] turns a state the way vanilla's `BlockState.rotate` does for the 26.3 blocks
//! (structure blocks and jigsaws rotate templates the same way). The rules are keyed by
//! property name, and every value they produce is checked against the block's listed values,
//! so a rule can never write a state the block doesn't have:
//!
//! - `facing` (horizontal values), `vertical_direction` untouched;
//! - `axis`: `x` and `z` swap on odd turns;
//! - `rotation` (signs, banners, skulls: 16 steps, clockwise): +4 per quarter turn;
//! - `north`/`east`/`south`/`west` (fences, walls, panes, vines, redstone, lichen...): permuted;
//! - `orientation` (jigsaw, crafter: `<front>_<top>`): both parts turned;
//! - `shape` of rails (`north_south`, `ascending_east`, `south_west`...): turned; the stair
//!   `shape` (`inner_left`...) is relative to `facing` and stays.
//!
//! Everything else (`half`, `hinge`, `type`, `part`, `face`, `attachment`, `side_chain`...) is
//! relative to the block's own facing and stays as it is. `tests::every_directional_property_has_a_rule`
//! fails if a new version adds a property with direction values that no rule covers.

use std::collections::BTreeMap;
use std::sync::OnceLock;

use crate::world::{BlockState, Turn, turn::DIRECTIONS};

/// One block's properties: name and values (the default first), in the generator's order.
pub type Properties = Vec<(&'static str, Vec<&'static str>)>;

fn table() -> &'static BTreeMap<&'static str, Properties> {
    static TABLE: OnceLock<BTreeMap<&'static str, Properties>> = OnceLock::new();
    TABLE.get_or_init(|| {
        include_str!("../../data/26.3/block_states.txt")
            .lines()
            .filter(|l| !l.is_empty() && !l.starts_with('#'))
            .filter_map(|l| {
                let mut parts = l.split(' ');
                let id = parts.next()?;
                let props = parts
                    .filter_map(|p| {
                        let (k, v) = p.split_once('=')?;
                        Some((k, v.split(',').collect()))
                    })
                    .collect();
                Some((id, props))
            })
            .collect()
    })
}

/// The properties of a block (with or without `minecraft:`); `None` for a block without any
/// (or an unknown one).
pub fn properties(id: &str) -> Option<&'static Properties> {
    table().get(id.strip_prefix("minecraft:").unwrap_or(id))
}

/// The properties a quarter turn can change.
const TURNING: [&str; 8] = [
    "facing",
    "axis",
    "rotation",
    "north",
    "east",
    "south",
    "west",
    "orientation",
];

fn turns(name: &str, values: &[&str]) -> bool {
    TURNING.contains(&name) || (name == "shape" && values.contains(&"north_south"))
}

/// One property's value turned (before checking it against the block's values).
fn turn_value(name: &str, value: &str, t: Turn) -> String {
    match name {
        "facing" => t.dir(value).to_string(),
        "axis" if t.swaps_axes() => match value {
            "x" => "z".into(),
            "z" => "x".into(),
            v => v.into(),
        },
        "rotation" => match value.parse::<i32>() {
            Ok(n) => (n + 4 * t.n()).rem_euclid(16).to_string(),
            Err(_) => value.into(),
        },
        "orientation" => match value.split_once('_') {
            Some((a, b)) => format!("{}_{}", t.dir(a), t.dir(b)),
            None => value.into(),
        },
        "shape" => rail_shape(value, t),
        _ => value.into(),
    }
}

/// A rail shape turned: `north_south` and `east_west` swap, `ascending_<d>` follows `d`, and
/// a curve's two ends turn (written north/south first, as the game names them).
fn rail_shape(value: &str, t: Turn) -> String {
    if let Some(d) = value.strip_prefix("ascending_") {
        return format!("ascending_{}", t.dir(d));
    }
    let Some((a, b)) = value.split_once('_') else {
        return value.into();
    };
    let (a, b) = (t.dir(a), t.dir(b));
    match (a, b) {
        ("east" | "west", "north" | "south") | ("south", "north") | ("west", "east") => {
            format!("{b}_{a}")
        }
        _ => format!("{a}_{b}"),
    }
}

/// `state` turned by `t`: every direction-valued property changes as the block turns.
/// Properties left out of `state` that a turn changes (a bare `chest` faces its default,
/// north) are filled in from the default, so the turned block really faces the new way.
/// Blocks without such properties come back unchanged.
pub fn rotate(state: &BlockState, t: Turn) -> BlockState {
    if t == Turn::NONE {
        return state.clone();
    }
    let Some(props) = properties(state.id()) else {
        return state.clone();
    };
    let explicit = |name: &str| {
        state
            .properties()
            .iter()
            .find(|(k, _)| k == name)
            .map(|(_, v)| v.as_str())
    };
    let mut out = state.clone();
    // The four sides permute among themselves: read them all before writing any.
    let mut writes: Vec<(String, String)> = Vec::new();
    for (name, values) in props {
        if !turns(name, values) {
            continue;
        }
        let given = explicit(name);
        let current = given.unwrap_or(values[0]);
        let new = if let Some(i) = DIRECTIONS.iter().position(|d| d == name) {
            // The value that ends up on side `name` comes from the side that turns onto it.
            let from = DIRECTIONS[(i + 4 - t.n() as usize) % 4];
            explicit(from)
                .or_else(|| default_of(props, from))
                .unwrap_or(current)
                .to_string()
        } else {
            turn_value(name, current, t)
        };
        if !values.contains(&new.as_str()) {
            // Not a state this block has (e.g. a rule meeting an odd block): leave it.
            continue;
        }
        if given.is_some() || new != current {
            writes.push((name.to_string(), new));
        }
    }
    for (k, v) in writes {
        out = out.with(&k, &v);
    }
    out
}

/// Where something standing on `state` stands, in blocks above the block's bottom, for the
/// blocks lower than a full block that the compiler puts things on: beds 9/16 (`BedBlock`:
/// `Block.column(16, 3, 9)` and the legs), bottom slabs 1/2 (`SlabBlock.SHAPE_BOTTOM`), wool
/// carpets 1/16 (`CarpetBlock.SHAPE`) [JAR]. `None` for every other block (full, or not
/// listed: an entity there keeps its place).
pub fn stand_height(state: &BlockState) -> Option<f64> {
    let id = state.id().strip_prefix("minecraft:").unwrap_or(state.id());
    let prop = |k: &str| {
        state
            .properties()
            .iter()
            .find(|(n, _)| n == k)
            .map(|(_, v)| v.as_str())
    };
    if id.ends_with("_bed") {
        Some(9.0 / 16.0)
    } else if id.ends_with("_slab") && prop("type").unwrap_or("bottom") == "bottom" {
        Some(0.5)
    } else if id.ends_with("_carpet") && !id.contains("moss") {
        Some(1.0 / 16.0)
    } else {
        None
    }
}

/// `state` with every property the block has, those left out at their defaults (a bare
/// `stone_brick_stairs` is `...[facing=north,half=bottom,shape=straight,waterlogged=false]`),
/// so an `if block` test checks the whole state. Unknown properties stay as given.
pub fn full(state: &BlockState) -> BlockState {
    let Some(props) = properties(state.id()) else {
        return state.clone();
    };
    let mut out = state.clone();
    for (name, values) in props {
        if !state.properties().iter().any(|(k, _)| k == name) {
            out = out.with(name, values[0]);
        }
    }
    out
}

fn property<'s>(state: &'s BlockState, name: &str) -> Option<&'s str> {
    state
        .properties()
        .iter()
        .find(|(k, _)| k == name)
        .map(|(_, v)| v.as_str())
}

/// Whether a block can hold water: it has a `waterlogged` property (stairs, slabs, fences,
/// walls, bars, chests, signs, lanterns...; vanilla's `SimpleWaterloggedBlock`, a
/// `LiquidBlockContainer`) [JAR].
pub fn can_hold_water(state: &BlockState) -> bool {
    properties(state.id()).is_some_and(|p| p.iter().any(|(k, _)| *k == "waterlogged"))
}

/// Whether the block's fluid is a water *source* (`FluidState.isSource`): still water
/// (`water[level=0]`), a waterlogged block, a bubble column, and the water plants (kelp,
/// seagrass), which always stand in a source [JAR `getFluidState` of `LiquidBlock`,
/// `SimpleWaterloggedBlock`, `BubbleColumnBlock`, `KelpBlock`/`KelpPlantBlock`,
/// `SeagrassBlock`/`TallSeagrassBlock`]. Flowing water isn't a source.
pub fn holds_water(state: &BlockState) -> bool {
    match state.id().strip_prefix("minecraft:").unwrap_or(state.id()) {
        "water" => property(state, "level").unwrap_or("0") == "0",
        "bubble_column" | "kelp" | "kelp_plant" | "seagrass" | "tall_seagrass" => true,
        _ => property(state, "waterlogged") == Some("true"),
    }
}

fn default_of(props: &Properties, name: &str) -> Option<&'static str> {
    props.iter().find(|(k, _)| *k == name).map(|(_, v)| v[0])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rot(s: &str, n: i32) -> String {
        rotate(&BlockState::parse(s).unwrap(), Turn::quarters(n)).to_string()
    }

    #[test]
    fn full_states_and_water() {
        let p = |s: &str| BlockState::parse(s).unwrap();
        assert_eq!(
            full(&p("stone_brick_stairs[facing=west]")).to_string(),
            "minecraft:stone_brick_stairs[facing=west,half=bottom,shape=straight,waterlogged=false]"
        );
        assert_eq!(full(&p("stone")).to_string(), "minecraft:stone");
        assert!(can_hold_water(&p("oak_fence")));
        assert!(!can_hold_water(&p("stone")) && !can_hold_water(&p("water")));
        assert!(holds_water(&p("water")) && holds_water(&p("water[level=0]")));
        assert!(
            !holds_water(&p("water[level=3]")),
            "flowing water isn't a source"
        );
        assert!(holds_water(&p("oak_fence[waterlogged=true]")));
        assert!(!holds_water(&p("oak_fence")) && !holds_water(&p("air")));
        assert!(holds_water(&p("kelp")) && holds_water(&p("bubble_column")));
    }

    #[test]
    fn the_data_lists_states_with_defaults_first() {
        let chest = properties("chest").expect("chest has states");
        let facing = chest.iter().find(|(k, _)| *k == "facing").unwrap();
        assert_eq!(facing.1[0], "north");
        assert_eq!(facing.1.len(), 4);
        assert!(properties("stone").is_none());
        // Every listed id is a block.
        for id in table().keys() {
            assert!(
                super::super::registries::RegistryKind::Block.contains(id),
                "{id}"
            );
        }
    }

    #[test]
    fn things_stand_on_beds_slabs_and_carpets() {
        let h = |s: &str| stand_height(&BlockState::parse(s).unwrap());
        assert_eq!(h("red_bed[facing=south,part=foot]"), Some(0.5625));
        assert_eq!(h("oak_slab[type=bottom]"), Some(0.5));
        assert_eq!(h("oak_slab"), Some(0.5), "bottom is the default");
        assert_eq!(h("oak_slab[type=top]"), None);
        assert_eq!(h("oak_slab[type=double]"), None);
        assert_eq!(h("white_carpet"), Some(0.0625));
        assert_eq!(h("moss_carpet"), None);
        assert_eq!(h("stone"), None);
    }

    #[test]
    fn hand_rotated_references() {
        assert_eq!(
            rot("oak_stairs[facing=north,half=top,shape=inner_left]", 1),
            "minecraft:oak_stairs[facing=east,half=top,shape=inner_left]"
        );
        assert_eq!(rot("oak_log[axis=x]", 1), "minecraft:oak_log[axis=z]");
        assert_eq!(rot("oak_log[axis=y]", 1), "minecraft:oak_log[axis=y]");
        assert_eq!(rot("oak_log", 1), "minecraft:oak_log", "default y stays");
        assert_eq!(
            rot("chest", 2),
            "minecraft:chest[facing=south]",
            "a bare chest faces its default, north"
        );
        assert_eq!(
            rot("oak_sign[rotation=14]", 1),
            "minecraft:oak_sign[rotation=2]"
        );
        assert_eq!(
            rot("white_banner[rotation=0]", 3),
            "minecraft:white_banner[rotation=12]"
        );
        assert_eq!(
            rot("oak_door[facing=west,half=upper,hinge=left]", 1),
            "minecraft:oak_door[facing=north,half=upper,hinge=left]"
        );
        assert_eq!(
            rot("oak_fence[north=true,east=false]", 1),
            "minecraft:oak_fence[east=true,north=false]"
        );
        assert_eq!(
            rot("cobblestone_wall[north=tall,west=low]", 1),
            "minecraft:cobblestone_wall[east=tall,north=low,west=none]"
        );
        assert_eq!(
            rot("rail[shape=north_south]", 1),
            "minecraft:rail[shape=east_west]"
        );
        assert_eq!(
            rot("rail[shape=south_east]", 1),
            "minecraft:rail[shape=south_west]"
        );
        assert_eq!(
            rot("rail[shape=north_east]", 1),
            "minecraft:rail[shape=south_east]"
        );
        assert_eq!(
            rot("rail[shape=ascending_north]", 3),
            "minecraft:rail[shape=ascending_west]"
        );
        assert_eq!(
            rot("powered_rail[shape=north_south]", 1),
            "minecraft:powered_rail[shape=east_west]"
        );
        assert_eq!(
            rot("jigsaw[orientation=north_up]", 1),
            "minecraft:jigsaw[orientation=east_up]"
        );
        assert_eq!(
            rot("hopper[facing=down]", 1),
            "minecraft:hopper[facing=down]"
        );
        assert_eq!(rot("stone", 1), "minecraft:stone");
    }

    #[test]
    fn four_quarter_turns_are_the_identity_for_every_state() {
        // Every block with turning properties, each turning property at each of its values.
        for (id, props) in table() {
            for (name, values) in props {
                if !turns(name, values) {
                    continue;
                }
                for v in values {
                    let s = BlockState::new(id).with(name, v);
                    let mut r = s.clone();
                    for _ in 0..4 {
                        r = rotate(&r, Turn::CW);
                    }
                    // Turning may fill in defaults of other sides; compare what was given.
                    let back = r
                        .properties()
                        .iter()
                        .find(|(k, _)| k == name)
                        .map(|(_, v)| v.clone());
                    assert_eq!(back.as_deref(), Some(*v), "{s} -> {r}");
                    assert_eq!(
                        rotate(&rotate(&s, Turn::CW), Turn::CCW)
                            .properties()
                            .iter()
                            .find(|(k, _)| k == name)
                            .map(|(_, v)| v.as_str()),
                        Some(*v)
                    );
                }
            }
        }
    }

    #[test]
    fn every_directional_property_has_a_rule() {
        // A property whose values name horizontal directions or axes must be one the rules
        // know, or turned blocks would keep a stale direction.
        let directional =
            |v: &&str| DIRECTIONS.iter().any(|d| v.contains(d)) || *v == "x" || *v == "z";
        for (id, props) in table() {
            for (name, values) in props {
                if values.iter().any(directional) {
                    assert!(
                        turns(name, values),
                        "{id}: property `{name}` ({}) names directions but no rotation rule covers it",
                        values.join(",")
                    );
                }
            }
        }
    }
}
