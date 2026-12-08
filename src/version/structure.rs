//! Structure templates (`data/<ns>/structure/<path>.nbt`) and `/place template`, for blocks
//! that change at runtime (docs/SCRIPT.md, "Reactive blocks"; minecraft-tech.md §6, §24).
//!
//! A template is `{DataVersion, size, palette, blocks, entities}` [JAR, vanilla `igloo/top.nbt`].
//! `place template` sets exactly the blocks listed, air included; positions not listed are
//! left as they are [JAR `StructureTemplate.placeInWorld` iterates the block list only, and the
//! command sets no bounding box, so nothing is clipped]. So a template that lists only what
//! changed is a diff.

use crate::nbt::{Compound, Tag};
use crate::world::{BlockEntity, BlockPos, BlockState, WorldError};

use super::DATA_VERSION;
use super::chunk::{block_entity_nbt, state_tag};

/// One block of a template: its position relative to the template's origin, its state and
/// its block entity.
pub struct TemplateBlock<'a> {
    pub pos: [i32; 3],
    pub state: &'a BlockState,
    pub entity: Option<&'a BlockEntity>,
}

/// The root compound of a template of `size` holding `blocks` (no entities). The palette is
/// in first-use order. `origin` is where the template will be placed (block entity data is
/// checked against the block at each position, as in chunks).
pub fn template(
    size: [i32; 3],
    origin: BlockPos,
    blocks: &[TemplateBlock<'_>],
) -> Result<Compound, WorldError> {
    let mut palette: Vec<&BlockState> = Vec::new();
    let mut list = Vec::with_capacity(blocks.len());
    for b in blocks {
        let i = match palette.iter().position(|s| *s == b.state) {
            Some(i) => i,
            None => {
                palette.push(b.state);
                palette.len() - 1
            }
        };
        let mut c = Compound::new()
            .with("pos", ints(&b.pos))
            .with("state", i as i32);
        if let Some(be) = b.entity {
            let at = origin.offset(b.pos[0], b.pos[1], b.pos[2]);
            c.insert(
                "nbt",
                template_entity(block_entity_nbt(at, b.state.id(), be)?),
            );
        }
        list.push(c.into());
    }
    Ok(Compound::new()
        .with("DataVersion", DATA_VERSION)
        .with("size", ints(&size))
        .with(
            "palette",
            Tag::List(palette.iter().map(|s| state_tag(s)).collect()),
        )
        .with("blocks", Tag::List(list))
        .with("entities", Tag::List(Vec::new())))
}

/// A list of ints (`pos` and `size` are lists, not int arrays) [JAR].
fn ints(v: &[i32; 3]) -> Tag {
    Tag::List(v.iter().map(|&x| Tag::Int(x)).collect())
}

/// Block entity data as a template holds it: without its position (the game sets it where the
/// template is placed) [JAR: templates store `saveWithId`, which has no `x`/`y`/`z`].
fn template_entity(c: Compound) -> Compound {
    let mut out = Compound::new();
    for (k, v) in c.iter() {
        if !matches!(k, "x" | "y" | "z" | "keepPacked") {
            out.insert(k, v.clone());
        }
    }
    out
}

/// `place template <id> <x y z> none none 1 0 strict`: no rotation or mirror, every block,
/// and `strict`, which sets blocks without block or shape updates (flags `2 | 816` and no
/// neighbour updates afterwards, instead of flags 2 followed by updates) [JAR
/// `PlaceCommand.placeTemplate`, `StructureTemplate.placeInWorld`]. So water next to a
/// changed block never starts to flow, and the changed blocks keep exactly the states the
/// compiler drew, as in the initial world. Light is still updated [JAR
/// `LevelChunk.setBlockState` checks light whatever the flags]. The command applies no block
/// limit (`max_block_modifications` is for `fill` and `clone`) [JAR].
pub fn place_template(id: &str, at: BlockPos) -> String {
    format!(
        "place template {id} {} {} {} none none 1 0 strict",
        at.x, at.y, at.z
    )
}

/// The offsets `place template` looks at for water beside a block it placed dry: above and
/// the four sides, not below [JAR `StructureTemplate.placeInWorld`, `Direction.UP, NORTH,
/// EAST, SOUTH, WEST`].
pub const WATER_FROM: [[i32; 3]; 5] = [[0, 1, 0], [0, 0, -1], [1, 0, 0], [0, 0, 1], [-1, 0, 0]];

/// Whether `place template` may leave `state`, placed at `at`, waterlogged although the
/// template says it isn't: the command's waterlogging (`LiquidSettings.APPLY_WATERLOGGING`,
/// which the command can't turn off) fills a waterloggable block when a water source stood at
/// its position just before (the block it replaces held water), or, after every block is set,
/// when a source beside it ([`WATER_FROM`]) that the template didn't place is there [JAR
/// `StructureTemplate.placeInWorld`: `getFluidState(pos)` read before `setBlock`, then
/// `LiquidBlockContainer.placeLiquid`; the second pass over the non-source positions]. `wet`
/// says whether a position may hold a water source at that moment. Nothing to fear for a block
/// that can't hold water or is meant to (`waterlogged=true`).
pub fn may_waterlog(state: &BlockState, at: BlockPos, wet: &dyn Fn(BlockPos) -> bool) -> bool {
    use super::block_states::{can_hold_water, holds_water};
    can_hold_water(state)
        && !holds_water(state)
        && (wet(at) || WATER_FROM.iter().any(|d| wet(at.offset(d[0], d[1], d[2]))))
}

/// `setblock <x y z> <state> strict`: exactly `state` (`waterlogged=false` spelled out where the
/// block has it), without block or shape updates (flags `2 | 816`, no neighbour update) and
/// without the waterlogging `place template` applies [JAR `SetBlockCommand.setBlock` with
/// `strict`: `BlockInput.place`, which sets the state as given]. Setting the same block keeps
/// its block entity. Fails (harmlessly) when the block is already exactly that.
pub fn set_strict(at: BlockPos, state: &BlockState) -> String {
    let s = if super::block_states::can_hold_water(state)
        && !state.properties().iter().any(|(k, _)| k == "waterlogged")
    {
        state.clone().with("waterlogged", "false")
    } else {
        state.clone()
    };
    format!("setblock {} {} {} {s} strict", at.x, at.y, at.z)
}

/// The chunks `place template` needs loaded for a template of `size` at `at`, other than the
/// one holding `at`: every chunk from the one holding `at` to the one holding `at + size` (one
/// past the far corner) [JAR `PlaceCommand.checkLoaded(ChunkPos(pos), ChunkPos(pos.offset(size)))`],
/// as one block position each (the chunk's lowest corner, at `at.y`).
pub fn other_chunks_needed(at: BlockPos, size: [i32; 3]) -> Vec<BlockPos> {
    let (c0x, c0z) = (at.x.div_euclid(16), at.z.div_euclid(16));
    let (c1x, c1z) = (
        (at.x + size[0]).div_euclid(16),
        (at.z + size[2]).div_euclid(16),
    );
    let mut out = Vec::new();
    for cx in c0x..=c1x {
        for cz in c0z..=c1z {
            if (cx, cz) != (c0x, c0z) {
                out.push(BlockPos::new(cx * 16, at.y, cz * 16));
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_template_lists_its_blocks_with_a_palette() {
        let lantern = BlockState::parse("lantern[hanging=false]").unwrap();
        let air = BlockState::new("air");
        let blocks = [
            TemplateBlock {
                pos: [0, 0, 0],
                state: &lantern,
                entity: None,
            },
            TemplateBlock {
                pos: [1, 2, 0],
                state: &air,
                entity: None,
            },
            TemplateBlock {
                pos: [1, 0, 0],
                state: &lantern,
                entity: None,
            },
        ];
        let t = template([2, 3, 1], BlockPos::new(0, 64, 0), &blocks).unwrap();
        assert_eq!(
            Tag::Compound(t).to_snbt(),
            format!(
                "{{DataVersion:{DATA_VERSION},size:[2,3,1],\
             palette:[{{id:\"minecraft:lantern\",properties:{{hanging:\"false\"}}}},{{id:\"minecraft:air\"}}],\
             blocks:[{{pos:[0,0,0],state:0}},{{pos:[1,2,0],state:1}},{{pos:[1,0,0],state:0}}],\
             entities:[]}}"
            )
        );
    }

    #[test]
    fn block_entities_lose_their_position() {
        let sign = BlockState::new("oak_sign");
        let be = BlockEntity::sign(["Hi"]);
        let blocks = [TemplateBlock {
            pos: [0, 0, 0],
            state: &sign,
            entity: Some(&be),
        }];
        let t = template([1, 1, 1], BlockPos::new(5, 70, 5), &blocks).unwrap();
        let s = Tag::Compound(t).to_snbt();
        assert!(s.contains("nbt:{id:\"minecraft:sign\""), "{s}");
        assert!(!s.contains("x:5"), "{s}");
        assert!(!s.contains("keepPacked"), "{s}");
    }

    #[test]
    fn dry_waterloggable_blocks_beside_or_after_water_may_be_filled() {
        let stairs = BlockState::parse("stone_brick_stairs[facing=west]").unwrap();
        let wet_stairs = stairs.clone().with("waterlogged", "true");
        let at = BlockPos::new(3, 60, 4);
        let none = |_: BlockPos| false;
        let here = |p: BlockPos| p == at;
        let above = |p: BlockPos| p == at.offset(0, 1, 0);
        let below = |p: BlockPos| p == at.offset(0, -1, 0);
        let west = |p: BlockPos| p == at.offset(-1, 0, 0);
        assert!(!may_waterlog(&stairs, at, &none));
        assert!(may_waterlog(&stairs, at, &here));
        assert!(may_waterlog(&stairs, at, &above));
        assert!(may_waterlog(&stairs, at, &west));
        // Water below isn't looked at.
        assert!(!may_waterlog(&stairs, at, &below));
        // Meant to be wet, or can't hold water: nothing to fix.
        assert!(!may_waterlog(&wet_stairs, at, &here));
        assert!(!may_waterlog(&BlockState::new("air"), at, &here));
        assert!(!may_waterlog(&BlockState::new("stone"), at, &here));
        assert_eq!(
            set_strict(at, &stairs),
            "setblock 3 60 4 minecraft:stone_brick_stairs[facing=west,waterlogged=false] strict"
        );
        assert_eq!(
            set_strict(at, &BlockState::new("stone")),
            "setblock 3 60 4 minecraft:stone strict"
        );
    }

    #[test]
    fn place_needs_the_chunks_up_to_one_past_the_far_corner() {
        // Inside one chunk: only it.
        assert!(other_chunks_needed(BlockPos::new(2, 70, 3), [4, 2, 4]).is_empty());
        // Reaching the chunk's last column: the next chunk too.
        assert_eq!(
            other_chunks_needed(BlockPos::new(-16, 70, 0), [16, 1, 1]),
            [BlockPos::new(0, 70, 0)]
        );
        // Both ways: three more.
        assert_eq!(
            other_chunks_needed(BlockPos::new(8, 70, 8), [8, 1, 8]).len(),
            3
        );
        assert_eq!(
            place_template("m:swap/a", BlockPos::new(1, -2, 3)),
            "place template m:swap/a 1 -2 3 none none 1 0 strict"
        );
    }
}
