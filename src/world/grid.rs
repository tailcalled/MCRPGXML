//! The sparse world model: blocks and biomes stored per 16x16x16 section, created on first write.
//!
//! Block states and biomes are interned once into small integer ids ([`BlockId`], [`BiomeId`]),
//! so drawing is just storing a `u16`. Big areas go through [`World::fill`], which writes whole
//! sections or whole rows at a time. Nothing here is Minecraft-version specific except the world
//! height, which comes from `crate::version`.

use std::collections::{BTreeMap, HashMap};

use super::WorldError;
use super::block::{BlockBox, BlockPos, BlockState, ChunkPos};
use super::things::{BlockEntity, Entity};
use crate::version;

/// Blocks per section edge, and per section.
pub const SECTION_SIZE: i32 = 16;
pub const SECTION_VOLUME: usize = 4096;
/// Biomes are stored per 4x4x4 cell: 64 cells per section.
pub const BIOME_CELLS: usize = 64;

/// An interned block state. [`BlockId::AIR`] is always air.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct BlockId(pub(crate) u16);

impl BlockId {
    pub const AIR: BlockId = BlockId(0);
}

/// An interned biome id. `BiomeId(0)` is the world's default biome.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct BiomeId(pub(crate) u16);

/// 16x16x16 blocks plus 4x4x4 biome cells.
#[derive(Debug, Clone)]
pub struct Section {
    /// Indexed `y * 256 + z * 16 + x` (local coordinates), the game's own order.
    blocks: Box<[BlockId]>,
    /// Indexed `(y / 4) * 16 + (z / 4) * 4 + x / 4`.
    biomes: [BiomeId; BIOME_CELLS],
}

impl Section {
    fn new() -> Self {
        Section {
            blocks: vec![BlockId::AIR; SECTION_VOLUME].into_boxed_slice(),
            biomes: [BiomeId(0); BIOME_CELLS],
        }
    }

    /// Blocks in the game's index order (`y * 256 + z * 16 + x`).
    pub fn blocks(&self) -> &[BlockId] {
        &self.blocks
    }

    /// Biome cells in the game's index order.
    pub fn biomes(&self) -> &[BiomeId; BIOME_CELLS] {
        &self.biomes
    }

    fn block_index(lx: i32, ly: i32, lz: i32) -> usize {
        ((ly << 8) | (lz << 4) | lx) as usize
    }

    fn biome_index(lx: i32, ly: i32, lz: i32) -> usize {
        (((ly >> 2) << 4) | ((lz >> 2) << 2) | (lx >> 2)) as usize
    }
}

/// One chunk column: its sections (bottom to top, `None` = all air, default biome), block
/// entities and entities.
#[derive(Debug, Clone)]
pub struct Chunk {
    sections: Vec<Option<Box<Section>>>,
    block_entities: BTreeMap<BlockPos, BlockEntity>,
    entities: Vec<Entity>,
}

impl Chunk {
    fn new(section_count: usize) -> Self {
        Chunk {
            sections: vec![None; section_count],
            block_entities: BTreeMap::new(),
            entities: Vec::new(),
        }
    }

    /// Sections from the bottom of the world up; `None` means untouched (air, default biome).
    pub fn sections(&self) -> &[Option<Box<Section>>] {
        &self.sections
    }

    /// Block entities keyed by world position (sorted, so output order is fixed).
    pub fn block_entities(&self) -> &BTreeMap<BlockPos, BlockEntity> {
        &self.block_entities
    }

    /// Entities in the order they were added.
    pub fn entities(&self) -> &[Entity] {
        &self.entities
    }

    fn section_mut(&mut self, index: usize) -> &mut Section {
        self.sections[index].get_or_insert_with(|| Box::new(Section::new()))
    }
}

/// The whole world being drawn: chunks keyed by position plus the block/biome palettes.
#[derive(Debug, Clone)]
pub struct World {
    min_y: i32,
    height: i32,
    states: Vec<BlockState>,
    state_ids: HashMap<BlockState, BlockId>,
    biomes: Vec<String>,
    biome_ids: HashMap<String, BiomeId>,
    chunks: BTreeMap<ChunkPos, Chunk>,
}

impl World {
    /// An empty overworld (height from the version layer). `default_biome` (e.g. `plains`) is
    /// used wherever no biome is set.
    pub fn new(default_biome: &str) -> Self {
        Self::with_height(
            version::OVERWORLD_MIN_Y,
            version::OVERWORLD_HEIGHT,
            default_biome,
        )
    }

    /// An empty world with a custom vertical range (`min_y` and `height` multiples of 16).
    pub fn with_height(min_y: i32, height: i32, default_biome: &str) -> Self {
        assert!(
            min_y % SECTION_SIZE == 0 && height % SECTION_SIZE == 0 && height > 0,
            "world height must be whole sections"
        );
        let mut w = World {
            min_y,
            height,
            states: Vec::new(),
            state_ids: HashMap::new(),
            biomes: Vec::new(),
            biome_ids: HashMap::new(),
            chunks: BTreeMap::new(),
        };
        let air = w.block(&BlockState::new("air"));
        debug_assert_eq!(air, BlockId::AIR);
        w.biome(default_biome);
        w
    }

    /// Lowest block y.
    pub fn min_y(&self) -> i32 {
        self.min_y
    }

    /// One above the highest block y.
    pub fn max_y(&self) -> i32 {
        self.min_y + self.height
    }

    fn section_count(&self) -> usize {
        (self.height / SECTION_SIZE) as usize
    }

    /// Intern a block state. Panics past 65536 distinct states (vanilla has about 30000).
    pub fn block(&mut self, state: &BlockState) -> BlockId {
        if let Some(&id) = self.state_ids.get(state) {
            return id;
        }
        let id = BlockId(u16::try_from(self.states.len()).expect("more than 65536 block states"));
        self.states.push(state.clone());
        self.state_ids.insert(state.clone(), id);
        id
    }

    /// Intern a block state written as `name[key=value,...]`.
    pub fn block_str(&mut self, s: &str) -> Result<BlockId, WorldError> {
        let state = BlockState::parse(s).map_err(WorldError::BadBlockState)?;
        Ok(self.block(&state))
    }

    pub fn block_state(&self, id: BlockId) -> &BlockState {
        &self.states[usize::from(id.0)]
    }

    /// Intern a biome (a bare name gets the `minecraft:` namespace).
    pub fn biome(&mut self, name: &str) -> BiomeId {
        let name = super::block::namespaced(name);
        if let Some(&id) = self.biome_ids.get(&name) {
            return id;
        }
        let id = BiomeId(u16::try_from(self.biomes.len()).expect("more than 65536 biomes"));
        self.biomes.push(name.clone());
        self.biome_ids.insert(name, id);
        id
    }

    pub fn biome_name(&self, id: BiomeId) -> &str {
        &self.biomes[usize::from(id.0)]
    }

    fn check_y(&self, y: i32) -> Result<(), WorldError> {
        if (self.min_y..self.max_y()).contains(&y) {
            Ok(())
        } else {
            Err(WorldError::OutOfWorld {
                y,
                min_y: self.min_y,
                max_y: self.max_y(),
            })
        }
    }

    fn check_box(&self, b: &BlockBox) -> Result<(), WorldError> {
        self.check_y(b.min.y)?;
        self.check_y(b.max.y)
    }

    fn section_index(&self, y: i32) -> usize {
        ((y - self.min_y) >> 4) as usize
    }

    fn chunk_mut(&mut self, pos: ChunkPos) -> &mut Chunk {
        let n = self.section_count();
        self.chunks.entry(pos).or_insert_with(|| Chunk::new(n))
    }

    /// Set one block. Removes any block entity at that position.
    pub fn set_block(&mut self, pos: BlockPos, id: BlockId) -> Result<(), WorldError> {
        self.check_y(pos.y)?;
        let si = self.section_index(pos.y);
        let chunk = self.chunk_mut(pos.chunk());
        chunk.block_entities.remove(&pos);
        let i = Section::block_index(pos.x & 15, pos.y & 15, pos.z & 15);
        chunk.section_mut(si).blocks[i] = id;
        Ok(())
    }

    /// The block at `pos` (air outside anything written or outside the world height).
    pub fn get_block(&self, pos: BlockPos) -> BlockId {
        if self.check_y(pos.y).is_err() {
            return BlockId::AIR;
        }
        self.chunks
            .get(&pos.chunk())
            .and_then(|c| c.sections[self.section_index(pos.y)].as_ref())
            .map_or(BlockId::AIR, |s| {
                s.blocks[Section::block_index(pos.x & 15, pos.y & 15, pos.z & 15)]
            })
    }

    /// Fill a box with one block, a whole section or a whole row at a time. Removes block
    /// entities inside the box. Filling untouched sections with air allocates nothing.
    pub fn fill(&mut self, area: BlockBox, id: BlockId) -> Result<(), WorldError> {
        self.check_box(&area)?;
        let (min, max) = (area.min, area.max);
        let min_y = self.min_y;
        for cx in (min.x >> 4)..=(max.x >> 4) {
            for cz in (min.z >> 4)..=(max.z >> 4) {
                let (x0, x1) = (
                    min.x.max(cx * 16) - cx * 16,
                    max.x.min(cx * 16 + 15) - cx * 16,
                );
                let (z0, z1) = (
                    min.z.max(cz * 16) - cz * 16,
                    max.z.min(cz * 16 + 15) - cz * 16,
                );
                let chunk = self.chunk_mut(ChunkPos { x: cx, z: cz });
                for sy in ((min.y - min_y) >> 4)..=((max.y - min_y) >> 4) {
                    let base_y = min_y + sy * 16;
                    let (y0, y1) = (min.y.max(base_y) - base_y, max.y.min(base_y + 15) - base_y);
                    let si = sy as usize;
                    if id == BlockId::AIR && chunk.sections[si].is_none() {
                        continue;
                    }
                    let section = chunk.section_mut(si);
                    if (x0, x1, y0, y1, z0, z1) == (0, 15, 0, 15, 0, 15) {
                        section.blocks.fill(id);
                        continue;
                    }
                    for y in y0..=y1 {
                        for z in z0..=z1 {
                            let row = Section::block_index(0, y, z);
                            section.blocks[row + x0 as usize..=row + x1 as usize].fill(id);
                        }
                    }
                }
                if !chunk.block_entities.is_empty() {
                    chunk.block_entities.retain(|p, _| !area.contains(*p));
                }
            }
        }
        Ok(())
    }

    /// Set the biome of the 4x4x4 cell containing `pos`.
    pub fn set_biome(&mut self, pos: BlockPos, id: BiomeId) -> Result<(), WorldError> {
        self.fill_biome(BlockBox::new(pos, pos), id)
    }

    /// Set the biome of every 4x4x4 cell that overlaps `area` (biomes have 4-block resolution).
    pub fn fill_biome(&mut self, area: BlockBox, id: BiomeId) -> Result<(), WorldError> {
        self.check_box(&area)?;
        let (min, max) = (area.min, area.max);
        let min_y = self.min_y;
        for cx in (min.x >> 4)..=(max.x >> 4) {
            for cz in (min.z >> 4)..=(max.z >> 4) {
                let (x0, x1) = (
                    min.x.max(cx * 16) - cx * 16,
                    max.x.min(cx * 16 + 15) - cx * 16,
                );
                let (z0, z1) = (
                    min.z.max(cz * 16) - cz * 16,
                    max.z.min(cz * 16 + 15) - cz * 16,
                );
                let chunk = self.chunk_mut(ChunkPos { x: cx, z: cz });
                for sy in ((min.y - min_y) >> 4)..=((max.y - min_y) >> 4) {
                    let base_y = min_y + sy * 16;
                    let (y0, y1) = (min.y.max(base_y) - base_y, max.y.min(base_y + 15) - base_y);
                    let section = chunk.section_mut(sy as usize);
                    for y in (y0 >> 2)..=(y1 >> 2) {
                        for z in (z0 >> 2)..=(z1 >> 2) {
                            for x in (x0 >> 2)..=(x1 >> 2) {
                                section.biomes[Section::biome_index(x * 4, y * 4, z * 4)] = id;
                            }
                        }
                    }
                }
            }
        }
        Ok(())
    }

    /// The biome at `pos` (the default biome where none was set).
    pub fn get_biome(&self, pos: BlockPos) -> BiomeId {
        if self.check_y(pos.y).is_err() {
            return BiomeId(0);
        }
        self.chunks
            .get(&pos.chunk())
            .and_then(|c| c.sections[self.section_index(pos.y)].as_ref())
            .map_or(BiomeId(0), |s| {
                s.biomes[Section::biome_index(pos.x & 15, pos.y & 15, pos.z & 15)]
            })
    }

    /// Attach data to the block at `pos` (set the block first: [`World::set_block`] removes it).
    /// Whether the data fits the block is checked when the world is written.
    pub fn set_block_entity(&mut self, pos: BlockPos, be: BlockEntity) -> Result<(), WorldError> {
        self.check_y(pos.y)?;
        self.chunk_mut(pos.chunk()).block_entities.insert(pos, be);
        Ok(())
    }

    /// The block entity at `pos`, if one was attached.
    pub fn get_block_entity(&self, pos: BlockPos) -> Option<&BlockEntity> {
        self.chunks.get(&pos.chunk())?.block_entities.get(&pos)
    }

    /// Set a block and its block entity in one go (a chest with items, a sign with text).
    pub fn place(
        &mut self,
        pos: BlockPos,
        state: &BlockState,
        be: BlockEntity,
    ) -> Result<(), WorldError> {
        let id = self.block(state);
        self.set_block(pos, id)?;
        self.set_block_entity(pos, be)
    }

    /// Add an entity; it is stored in the chunk its position falls in.
    pub fn add_entity(&mut self, entity: Entity) -> Result<(), WorldError> {
        let pos = entity.block_pos();
        self.check_y(pos.y)?;
        self.chunk_mut(pos.chunk()).entities.push(entity);
        Ok(())
    }

    /// Every chunk that was written to, sorted by position.
    pub fn chunks(&self) -> impl Iterator<Item = (ChunkPos, &Chunk)> {
        self.chunks.iter().map(|(&p, c)| (p, c))
    }

    /// The chunk at `pos`, if anything was written there.
    pub fn chunk(&self, pos: ChunkPos) -> Option<&Chunk> {
        self.chunks.get(&pos)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn world() -> World {
        World::new("plains")
    }

    #[test]
    fn air_and_default_biome_have_id_zero() {
        let mut w = world();
        assert_eq!(w.block(&BlockState::new("minecraft:air")), BlockId::AIR);
        assert_eq!(w.biome("minecraft:plains"), BiomeId(0));
        assert_eq!(w.biome_name(BiomeId(0)), "minecraft:plains");
    }

    #[test]
    fn set_and_get_block_across_negative_chunks() {
        let mut w = world();
        let stone = w.block(&BlockState::new("stone"));
        let p = BlockPos::new(-1, w.min_y(), -17);
        w.set_block(p, stone).unwrap();
        assert_eq!(w.get_block(p), stone);
        assert_eq!(w.get_block(p.offset(1, 0, 0)), BlockId::AIR);
        assert!(w.chunk(ChunkPos { x: -1, z: -2 }).is_some());
    }

    #[test]
    fn writes_outside_the_world_height_fail() {
        let mut w = world();
        let stone = w.block(&BlockState::new("stone"));
        let top = w.max_y();
        assert!(matches!(
            w.set_block(BlockPos::new(0, top, 0), stone),
            Err(WorldError::OutOfWorld { .. })
        ));
    }

    #[test]
    fn fill_matches_per_block_writes() {
        let mut a = world();
        let mut b = world();
        let stone = a.block(&BlockState::new("stone"));
        b.block(&BlockState::new("stone"));
        let area = BlockBox::new(BlockPos::new(-5, 3, 7), BlockPos::new(20, 40, 39));
        a.fill(area, stone).unwrap();
        for x in area.min.x..=area.max.x {
            for y in area.min.y..=area.max.y {
                for z in area.min.z..=area.max.z {
                    b.set_block(BlockPos::new(x, y, z), stone).unwrap();
                }
            }
        }
        for (pos, ca) in a.chunks() {
            let cb = b.chunk(pos).unwrap();
            for (sa, sb) in ca.sections().iter().zip(cb.sections()) {
                assert_eq!(
                    sa.as_ref().map(|s| s.blocks().to_vec()),
                    sb.as_ref().map(|s| s.blocks().to_vec())
                );
            }
        }
        assert_eq!(a.chunks().count(), b.chunks().count());
    }

    #[test]
    fn fill_with_air_does_not_allocate_sections() {
        let mut w = world();
        let area = BlockBox::new(BlockPos::new(0, 0, 0), BlockPos::new(31, 31, 31));
        w.fill(area, BlockId::AIR).unwrap();
        assert!(
            w.chunks()
                .all(|(_, c)| c.sections().iter().all(Option::is_none))
        );
    }

    #[test]
    fn overwriting_a_block_drops_its_block_entity() {
        let mut w = world();
        let p = BlockPos::new(1, 64, 1);
        w.place(p, &BlockState::new("chest"), BlockEntity::container([]))
            .unwrap();
        assert_eq!(w.chunk(p.chunk()).unwrap().block_entities().len(), 1);
        let stone = w.block(&BlockState::new("stone"));
        w.fill(BlockBox::new(p, p.offset(2, 0, 0)), stone).unwrap();
        assert!(w.chunk(p.chunk()).unwrap().block_entities().is_empty());
    }

    #[test]
    fn biome_cells_are_four_blocks_wide() {
        let mut w = world();
        let desert = w.biome("desert");
        w.fill_biome(
            BlockBox::new(BlockPos::new(5, 64, 0), BlockPos::new(5, 64, 0)),
            desert,
        )
        .unwrap();
        assert_eq!(w.get_biome(BlockPos::new(4, 67, 3)), desert);
        assert_eq!(w.get_biome(BlockPos::new(7, 64, 0)), desert);
        assert_eq!(w.get_biome(BlockPos::new(8, 64, 0)), BiomeId(0));
        assert_eq!(w.get_biome(BlockPos::new(5, 68, 0)), BiomeId(0));
    }

    #[test]
    fn entities_land_in_the_chunk_of_their_position() {
        let mut w = world();
        w.add_entity(Entity::new("villager", [-0.5, 64.0, 16.5], 1))
            .unwrap();
        let c = w.chunk(ChunkPos { x: -1, z: 1 }).unwrap();
        assert_eq!(c.entities().len(), 1);
    }
}
