//! The ground everything stands on, behind the [`Ground`] trait: layout and structures ask it
//! where things stand, realize asks it to paint itself.
//!
//! The real ground is the terrain engine (`crate::terrain::Terrain`, docs/TERRAIN.md), built
//! from the laid-out tree. [`FlatGround`] is the stand-in tests use: one height, grass, a gravel
//! road along the route, and a low wall around the edge so nobody walks off into the void.

use crate::expand::Path;
use crate::world::{BlockBox, BlockPos, World, WorldError};

/// The surface y of the flat stand-in ground (the grass layer). Things stand one above it.
pub const FLAT_SURFACE_Y: i32 = 64;

/// Blocks of open ground between the outermost thing and the edge wall.
pub const EDGE_MARGIN: i32 = 8;

/// The deepest a `box.footing` reaches below its top.
pub const FOOTING_DEPTH: i32 = 48;

/// Fills a `box.footing`'s column under a block at height `top`: from the ground's top solid
/// block `surface` ([`Ground::surface_y`]: under water, the bed), which it replaces, up to just
/// below `top`; at most [`FOOTING_DEPTH`] blocks. `set(y)` writes one block, over whatever is
/// there (the last write wins: a building's attachment's footing punches through the shell's
/// blocks too; user, 2026-12-02). The one rule for builds' footings (realize) and buildings'
/// attachments' (`structure::shell`).
pub fn fill_footing(top: i32, surface: i32, mut set: impl FnMut(i32)) {
    for y in surface.max(top - FOOTING_DEPTH)..top {
        set(y);
    }
}

/// What the ground did for one site (a building, a prop, anything laid out as one rigid
/// piece): the level it chose and what the natural ground under it was like, so a structure
/// can meet the real ground (foundations stepping down a slope, stilts over water, a retaining
/// wall where it cuts in). docs/proposals/terrain.md, "Ground contact".
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SiteGround {
    /// The y the site's floor stands at (one above the ground level chosen for it). Inside the
    /// footprint the ground's surface is exactly `floor_y - 1`; around it, the land blends
    /// back to its natural height from a rounded, noisy outline.
    pub floor_y: i32,
    /// The footprint (x, z, inclusive).
    pub min: (i32, i32),
    pub max: (i32, i32),
    /// The lowest and highest natural surface under the footprint before levelling: how far
    /// a foundation must step down, or how much the site cut into a slope.
    pub natural_min: i32,
    pub natural_max: i32,
    /// Water was meant to be under part of it (a marsh, the sea): stilts look right here.
    pub wet: bool,
}

/// What layout, realize and structures need from the ground.
pub trait Ground {
    /// The y where something placed at column `(x, z)` stands (one above the surface; on
    /// water, one above the water; on a bridge, one above its deck).
    fn stand_y(&self, x: i32, z: i32) -> i32;

    /// The top solid block of the ground at a column (after sites were levelled).
    fn surface_y(&self, x: i32, z: i32) -> i32 {
        self.stand_y(x, z) - 1
    }

    /// The surface before any site levelled it: what was there naturally.
    fn natural_y(&self, x: i32, z: i32) -> i32 {
        self.surface_y(x, z)
    }

    /// The top water block at a column, if it holds water.
    fn water_y(&self, _x: i32, _z: i32) -> Option<i32> {
        None
    }

    /// Whether things at a column stand on a deck (a bridge) the ground draws.
    fn deck(&self, _x: i32, _z: i32) -> bool {
        false
    }

    /// What the ground did for the site laid out at `path` (`None`: the ground knows no such
    /// site, e.g. the flat stand-in, where every floor is at [`Ground::stand_y`]).
    fn site(&self, _path: &Path) -> Option<SiteGround> {
        None
    }

    /// Whether [`Ground::paint`] writes biomes itself (realize then leaves them alone).
    fn paints_biomes(&self) -> bool {
        false
    }

    /// Whether [`Ground::paint`] lays access roads (a [`Paving`] marked `access`) itself, as
    /// roads; realize then leaves them alone.
    ///
    /// [`Paving`]: crate::structure::paving::Paving
    fn paints_roads(&self) -> bool {
        false
    }

    /// Paints the ground over `area` (x/z; y ignored) and each road (centre points, one per
    /// step along it, at stand level), `half_width` blocks to each side of the centre.
    fn paint(
        &self,
        world: &mut World,
        area: BlockBox,
        roads: &[Vec<BlockPos>],
        half_width: i32,
    ) -> Result<(), WorldError>;
}

/// Flat ground at [`FLAT_SURFACE_Y`]: grass on three layers of dirt on stone, a gravel road,
/// and a two-block stone brick wall around the edge.
#[derive(Clone, Copy, Debug, Default)]
pub struct FlatGround;

impl Ground for FlatGround {
    fn stand_y(&self, _x: i32, _z: i32) -> i32 {
        FLAT_SURFACE_Y + 1
    }

    fn paint(
        &self,
        world: &mut World,
        area: BlockBox,
        roads: &[Vec<BlockPos>],
        half_width: i32,
    ) -> Result<(), WorldError> {
        let top = FLAT_SURFACE_Y;
        let (x0, z0, x1, z1) = (area.min.x, area.min.z, area.max.x, area.max.z);
        let at = |y| (BlockPos::new(x0, y, z0), BlockPos::new(x1, y, z1));
        let stone = world.block_str("stone")?;
        let dirt = world.block_str("dirt")?;
        let grass = world.block_str("grass_block[snowy=false]")?;
        let gravel = world.block_str("gravel")?;
        let wall = world.block_str("stone_bricks")?;
        world.fill(BlockBox::new(at(top - 4).0, at(top - 4).1), stone)?;
        world.fill(BlockBox::new(at(top - 3).0, at(top - 1).1), dirt)?;
        world.fill(BlockBox::new(at(top).0, at(top).1), grass)?;
        // Each road: a band around each centre point, joined across steps in z.
        for road in roads {
            let mut prev: Option<BlockPos> = None;
            for p in road {
                let (lo, hi) = match prev {
                    Some(q) if (p.x - q.x).abs() <= 1 => (q.z.min(p.z), q.z.max(p.z)),
                    _ => (p.z, p.z),
                };
                let a = BlockPos::new(p.x, top, (lo - half_width).max(z0));
                let b = BlockPos::new(p.x, top, (hi + half_width).min(z1));
                if (x0..=x1).contains(&p.x) && a.z <= b.z {
                    world.fill(BlockBox::new(a, b), gravel)?;
                }
                prev = Some(*p);
            }
        }
        // The edge wall.
        for (a, b) in [
            ((x0, z0), (x1, z0)),
            ((x0, z1), (x1, z1)),
            ((x0, z0), (x0, z1)),
            ((x1, z0), (x1, z1)),
        ] {
            world.fill(
                BlockBox::new(
                    BlockPos::new(a.0, top + 1, a.1),
                    BlockPos::new(b.0, top + 2, b.1),
                ),
                wall,
            )?;
        }
        Ok(())
    }
}
