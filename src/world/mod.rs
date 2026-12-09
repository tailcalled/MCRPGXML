//! The world back end: a sparse, version-neutral world model that the layout stage draws into,
//! and [`render`], which turns it (plus settings and datapacks) into a world folder.
//!
//! - [`block`]: block states and coordinates;
//! - [`grid`]: the [`World`] (sections of interned block/biome ids, block entities, entities);
//! - [`things`]: block entity, item and entity descriptions;
//! - [`level`]: world-wide settings (spawn, game mode, game rules);
//! - [`region`]: the Anvil region container;
//! - [`turn`]: quarter turns (layout's rotations) and the "forward" convention.
//!
//! The NBT schemas of the target version live in `crate::version`.

pub mod block;
pub mod frame;
pub mod grid;
pub mod level;
pub mod region;
pub mod things;
pub mod turn;

use std::collections::BTreeMap;
use std::fmt;

pub use block::{BlockBox, BlockPos, BlockState, ChunkPos};
pub use frame::{Affine, Frame};
pub use grid::{BiomeId, BlockId, World};
pub use level::{Difficulty, GameMode, GameRuleValue, LevelSettings};
pub use things::{
    BlockEntity, Book, Entity, Hitbox, ItemStack, MobEffect, MobTraits, Offer, SignSide, TextLook,
    VillagerLook,
};
pub use turn::Turn;

use crate::compress;
use crate::datapack::{Datapack, DatapackError};
use crate::files::FileTree;
use crate::nbt::{self, Compound, NbtError};
use crate::version;

/// Problems while building or writing a world. These are compiler-internal: the layout stage
/// is responsible for turning them into source-level diagnostics.
#[derive(Debug, Clone, PartialEq)]
pub enum WorldError {
    /// A block or entity outside the world's height.
    OutOfWorld {
        y: i32,
        min_y: i32,
        max_y: i32,
    },
    BadBlockState(String),
    /// Block entity data on a block that cannot hold it (e.g. items on stone).
    BlockEntityMismatch {
        pos: BlockPos,
        block: String,
        kind: &'static str,
    },
    SlotOutOfRange {
        pos: BlockPos,
        block: String,
        slot: u8,
        slots: u8,
    },
    ChunkTooLarge {
        chunk: ChunkPos,
        bytes: usize,
    },
    DuplicatePack(String),
    Nbt(NbtError),
    Datapack(DatapackError),
}

impl fmt::Display for WorldError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            WorldError::OutOfWorld { y, min_y, max_y } => write!(
                f,
                "y = {y} is outside the world (blocks may be placed at y {min_y} to {})",
                max_y - 1
            ),
            WorldError::BadBlockState(e) => write!(f, "{e}"),
            WorldError::BlockEntityMismatch { pos, block, kind } => write!(
                f,
                "{kind} data at {pos} sits on {block}, which cannot hold it (containers need a chest, barrel, shulker box, hopper, dispenser or dropper; signs need a sign block)"
            ),
            WorldError::SlotOutOfRange {
                pos,
                block,
                slot,
                slots,
            } => write!(
                f,
                "item in slot {slot} of the {block} at {pos}, which has slots 0 to {}",
                slots - 1
            ),
            WorldError::ChunkTooLarge { chunk, bytes } => write!(
                f,
                "chunk {},{} compresses to {bytes} bytes, more than a region file can hold (1 MiB)",
                chunk.x, chunk.z
            ),
            WorldError::DuplicatePack(name) => {
                write!(f, "two datapacks use the folder name `{name}`")
            }
            WorldError::Nbt(e) => write!(f, "{e}"),
            WorldError::Datapack(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for WorldError {}

impl From<NbtError> for WorldError {
    fn from(e: NbtError) -> Self {
        WorldError::Nbt(e)
    }
}

impl From<DatapackError> for WorldError {
    fn from(e: DatapackError) -> Self {
        WorldError::Datapack(e)
    }
}

fn gz_nbt(root: &Compound) -> Result<Vec<u8>, WorldError> {
    Ok(compress::gzip(&nbt::encode("", root)?))
}

/// Region files for one kind of chunk data, `region file name -> bytes`.
fn regions(chunks: BTreeMap<ChunkPos, Vec<u8>>) -> Result<BTreeMap<String, Vec<u8>>, WorldError> {
    let mut by_region: BTreeMap<(i32, i32), BTreeMap<usize, Vec<u8>>> = BTreeMap::new();
    let mut positions: BTreeMap<((i32, i32), usize), ChunkPos> = BTreeMap::new();
    for (pos, bytes) in chunks {
        by_region
            .entry(pos.region())
            .or_default()
            .insert(pos.region_index(), bytes);
        positions.insert((pos.region(), pos.region_index()), pos);
    }
    let mut out = BTreeMap::new();
    for ((rx, rz), chunks) in by_region {
        let file = region::build(&chunks).map_err(|e| WorldError::ChunkTooLarge {
            chunk: positions[&((rx, rz), e.index)],
            bytes: e.bytes,
        })?;
        out.insert(version::region_file_name(rx, rz), file);
    }
    Ok(out)
}

/// Build the complete world folder: `level.dat`, the `data/minecraft/*.dat` files we own,
/// region and entity files for every chunk written to, each datapack under `datapacks/`, and a
/// recommended `server.properties` for dedicated servers (as an `.example` the game ignores).
/// `folder_name` is the name the world folder will have; the server finds the world by it.
///
/// Pure and deterministic: the same inputs give byte-identical files.
pub fn render(
    world: &World,
    level: &LevelSettings,
    packs: &[Datapack],
    folder_name: &str,
) -> Result<FileTree, WorldError> {
    let mut files = FileTree::new();
    files.insert(
        version::server::SERVER_PROPERTIES_EXAMPLE_FILE,
        version::server::server_properties(level, folder_name),
    );

    let mut pack_ids = Vec::new();
    for pack in packs {
        if packs.iter().filter(|p| p.dir_name == pack.dir_name).count() > 1 {
            return Err(WorldError::DuplicatePack(pack.dir_name.clone()));
        }
        files.mount(
            &format!("{}/{}", version::DATAPACKS_DIR, pack.dir_name),
            pack.render()?,
        );
        pack_ids.push(pack.pack_id());
    }

    files.insert(
        version::LEVEL_DAT_FILE,
        gz_nbt(&version::level::level_dat(level, &pack_ids))?,
    );
    files.insert(
        version::WORLD_GEN_SETTINGS_FILE,
        gz_nbt(&version::level::world_gen_settings(level.seed))?,
    );
    files.insert(
        version::GAME_RULES_FILE,
        gz_nbt(&version::level::game_rules(level))?,
    );

    let mut block_chunks = BTreeMap::new();
    let mut entity_chunks = BTreeMap::new();
    for (pos, chunk) in world.chunks() {
        let c = version::chunk::chunk_nbt(world, pos, chunk)?;
        block_chunks.insert(pos, nbt::encode("", &c)?);
        if !chunk.entities().is_empty() {
            let e = version::chunk::entity_chunk_nbt(pos, chunk.entities());
            entity_chunks.insert(pos, nbt::encode("", &e)?);
        }
    }
    for (name, bytes) in regions(block_chunks)? {
        files.insert(&format!("{}/{name}", version::OVERWORLD_REGION_DIR), bytes);
    }
    for (name, bytes) in regions(entity_chunks)? {
        files.insert(
            &format!("{}/{name}", version::OVERWORLD_ENTITIES_DIR),
            bytes,
        );
    }
    Ok(files)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn render_writes_regions_per_32_chunks() {
        let mut w = World::new("plains");
        let stone = w.block(&BlockState::new("stone"));
        // Chunks -1 and 0 on x fall in regions -1 and 0.
        w.set_block(BlockPos::new(-1, 0, 0), stone).unwrap();
        w.set_block(BlockPos::new(0, 0, 0), stone).unwrap();
        w.add_entity(Entity::new("pig", [0.5, 1.0, 0.5], 7))
            .unwrap();
        let level = LevelSettings::adventure("t", 0, BlockPos::new(0, 1, 0));
        let files = render(&w, &level, &[Datapack::new("p", "")], "w").unwrap();
        let paths: Vec<&str> = files.paths().collect();
        assert_eq!(
            paths,
            [
                "data/minecraft/game_rules.dat",
                "data/minecraft/world_gen_settings.dat",
                "datapacks/p/pack.mcmeta",
                "dimensions/minecraft/overworld/entities/r.0.0.mca",
                "dimensions/minecraft/overworld/region/r.-1.0.mca",
                "dimensions/minecraft/overworld/region/r.0.0.mca",
                "level.dat",
                "server.properties.example",
            ]
        );
        // r.-1.0 holds chunk (-1, 0) at index 31.
        let r = files
            .get("dimensions/minecraft/overworld/region/r.-1.0.mca")
            .unwrap();
        assert_eq!(&r[31 * 4..31 * 4 + 4], &[0, 0, 2, 1]);
    }

    #[test]
    fn duplicate_pack_folders_are_rejected() {
        let w = World::new("plains");
        let level = LevelSettings::adventure("t", 0, BlockPos::new(0, 1, 0));
        let packs = [Datapack::new("p", ""), Datapack::new("p", "")];
        assert!(matches!(
            render(&w, &level, &packs, "w"),
            Err(WorldError::DuplicatePack(_))
        ));
    }
}
