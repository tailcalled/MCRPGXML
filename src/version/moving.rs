//! Blocks with a state of their own that players see move (docs/SCRIPT.md, "Blocks with a state of
//! their own"): the one table saying which block has which state, as a field of the language
//! (`valve.powered`, `hatch.open`), and which blocks answer a hand.
//!
//! [JAR, 26.3, read with `javap`]
//! - `LeverBlock.useWithoutItem`, `ButtonBlock.useWithoutItem`, `BellBlock.useWithoutItem` and the
//!   doors', trapdoors' and fence gates' check nothing about the player (`mayBuild` isn't asked), so
//!   they work in adventure mode. A door or trapdoor opens by hand unless its `BlockSetType` says no
//!   (`canOpenByHand`), which only iron does.
//! - A bell rings only when hit on a side it swings from (`BellBlock.isProperHit`), not from above
//!   or at its post; anywhere else the click does nothing.
//! - A fence gate opened by hand turns to open away from the player: `facing` may become the
//!   opposite one.
//! - Setting `open` or `powered` with `setblock ... strict` sticks: doors, trapdoors and gates
//!   change by themselves only when a neighbour changes **and** their `powered` differs from the
//!   signal there (`neighborChanged`), and we leave `powered` false.
//! - A lever or button flipped by hand powers the block it is attached to and its neighbours, as
//!   in any world (`updateNeighbours`): an iron door right beside one opens.

use crate::world::BlockState;

/// A state some blocks have, readable and writable in the language.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Moving {
    /// Its name in the language.
    pub field: &'static str,
    /// The vanilla state property (`true` or `false`).
    pub property: &'static str,
    /// A player's hand changes it.
    pub by_hand: bool,
    /// A hand may also turn the block round (a fence gate opens away from the player).
    pub turns: bool,
}

const POWERED: Moving = Moving {
    field: "powered",
    property: "powered",
    by_hand: true,
    turns: false,
};
const OPEN: Moving = Moving {
    field: "open",
    property: "open",
    by_hand: true,
    turns: false,
};
const IRON: Moving = Moving {
    by_hand: false,
    ..OPEN
};
const GATE: Moving = Moving {
    turns: true,
    ..OPEN
};

/// What has each field, in words, for errors.
pub const WHO: [(&str, &str); 2] = [
    ("open", "doors, trapdoors and fence gates"),
    ("powered", "a lever"),
];

/// The table. The first row whose name is the id, or (from a `_` on) its end.
const TABLE: [(&str, Option<Moving>); 8] = [
    ("lever", Some(POWERED)),
    ("iron_door", Some(IRON)),
    ("iron_trapdoor", Some(IRON)),
    ("_door", Some(OPEN)),
    ("_trapdoor", Some(OPEN)),
    ("_fence_gate", Some(GATE)),
    // Pressed or swinging for a moment: they answer a hand and have nothing to read.
    ("_button", None),
    ("bell", None),
];

fn row(id: &str) -> Option<Option<Moving>> {
    let id = id.strip_prefix("minecraft:").unwrap_or(id);
    TABLE
        .iter()
        .find(|(n, _)| id == *n || (n.starts_with('_') && id.ends_with(n)))
        .map(|(_, m)| *m)
}

/// The state block `id` has, if any.
pub fn moving(id: &str) -> Option<Moving> {
    row(id)?
}

/// Whether block `id` shows something of its own when a player uses it (a lever flips, a bell
/// swings): its `use` is the click on the block itself, not on a box over it.
pub fn answers_a_hand(id: &str) -> bool {
    row(id).is_some_and(|m| m.is_none_or(|m| m.by_hand))
}

/// How many blocks high block `id` is (a door is two).
pub fn height(id: &str) -> i32 {
    let id = id.strip_prefix("minecraft:").unwrap_or(id);
    if id.ends_with("_door") { 2 } else { 1 }
}

/// The blocks of a block element, bottom first: a door's halves.
pub fn parts(state: &BlockState) -> Vec<BlockState> {
    if height(state.id()) == 2 {
        vec![
            state.clone().with("half", "lower"),
            state.clone().with("half", "upper"),
        ]
    } else {
        vec![state.clone()]
    }
}

/// `state` facing the other way, and which way that is.
pub fn turned_round(state: &BlockState) -> (&'static str, BlockState) {
    let facing = state
        .properties()
        .iter()
        .find(|(k, _)| k == "facing")
        .map_or("north", |(_, v)| v.as_str());
    let back = match facing {
        "north" => "south",
        "south" => "north",
        "east" => "west",
        _ => "east",
    };
    (back, state.clone().with("facing", back))
}

/// The state of a block that is fixed to what is beside, under or over it (`face`: levers and
/// buttons), as placed: on the wall behind it, else on the floor, else under the ceiling. `full`
/// says whether there is a full block at an offset from it; the state's `facing` is where it
/// points, away from a wall. Any other block is as it was.
pub fn attached(state: BlockState, full: impl Fn([i32; 3]) -> bool) -> BlockState {
    let has_face = super::block_states::properties(state.id()).is_some_and(|ps| {
        ps.iter()
            .any(|(n, v)| *n == "face" && v.contains(&"ceiling"))
    });
    if !has_face || state.properties().iter().any(|(k, _)| k == "face") {
        return state;
    }
    let behind = match turned_round(&state).0 {
        "north" => [0, 0, -1],
        "south" => [0, 0, 1],
        "east" => [1, 0, 0],
        _ => [-1, 0, 0],
    };
    let face = if full(behind) {
        "wall"
    } else if full([0, -1, 0]) || !full([0, 1, 0]) {
        "floor"
    } else {
        "ceiling"
    };
    state.with("face", face)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::version::block_states::properties;
    use crate::version::registries::RegistryKind;

    #[test]
    fn every_block_in_the_table_has_the_property() {
        let mut fields = std::collections::BTreeMap::new();
        for id in RegistryKind::Block.ids() {
            let Some(m) = moving(id) else { continue };
            *fields.entry(m.field).or_insert(0) += 1;
            let ps = properties(id).unwrap_or_else(|| panic!("{id} has no states"));
            let (_, values) = ps
                .iter()
                .find(|(n, _)| *n == m.property)
                .unwrap_or_else(|| panic!("{id} has no `{}`", m.property));
            assert_eq!(values.len(), 2, "{id}");
            assert_eq!(
                height(id) == 2,
                ps.iter().any(|(n, v)| *n == "half" && v.contains(&"upper"))
            );
            assert_eq!(m.turns, id.ends_with("_fence_gate"));
        }
        assert_eq!(fields["powered"], 1);
        assert!(fields["open"] > 50, "{fields:?}");
        assert_eq!(
            WHO.map(|(f, _)| f).to_vec(),
            fields.into_keys().collect::<Vec<_>>()
        );
    }

    /// Nothing else opens: a new version's block with `open` gets a row, or a place here.
    #[test]
    fn every_block_that_opens_is_in_the_table() {
        for id in RegistryKind::Block.ids() {
            let opens = properties(id).is_some_and(|ps| ps.iter().any(|(n, _)| *n == "open"));
            // A barrel's lid follows who looks into it.
            if opens && *id != "barrel" {
                assert!(moving(id).is_some(), "{id}");
            }
        }
    }

    #[test]
    fn a_lever_is_fixed_to_the_wall_behind_it_else_to_the_floor() {
        let on = |full: &[[i32; 3]], s: &str| {
            attached(BlockState::parse(s).unwrap(), |o| full.contains(&o)).to_string()
        };
        let (wall, floor, over) = ([0, 0, 1], [0, -1, 0], [0, 1, 0]);
        assert_eq!(on(&[wall, floor], "lever"), "minecraft:lever[face=wall]");
        assert_eq!(on(&[floor, over], "lever"), "minecraft:lever[face=floor]");
        assert_eq!(on(&[over], "lever"), "minecraft:lever[face=ceiling]");
        assert_eq!(
            on(&[[-1, 0, 0], floor], "stone_button[facing=east]"),
            "minecraft:stone_button[face=wall,facing=east]"
        );
        assert_eq!(
            on(&[floor], "lever[face=wall]"),
            "minecraft:lever[face=wall]"
        );
        assert_eq!(on(&[wall], "iron_door"), "minecraft:iron_door");
    }

    #[test]
    fn who_answers_a_hand() {
        for id in [
            "lever",
            "minecraft:oak_door",
            "copper_trapdoor",
            "spruce_fence_gate",
            "stone_button",
            "bell",
        ] {
            assert!(answers_a_hand(id), "{id}");
        }
        for id in ["iron_door", "iron_trapdoor", "chest", "stone", "note_block"] {
            assert!(!answers_a_hand(id), "{id}");
        }
        assert_eq!(moving("iron_trapdoor").unwrap().field, "open");
        assert_eq!(moving("bell"), None);
    }
}
