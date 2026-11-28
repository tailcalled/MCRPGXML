//! The ground everything stands on. For now a **flat stand-in**: one height, grass, a gravel
//! road along the route, and a low wall around the edge so nobody walks off into the void.
//!
//! The terrain engine (docs/proposals/terrain.md) will replace [`FlatGround`] behind the
//! [`Ground`] trait: layout asks it where things stand, realize asks it to paint itself.

use crate::world::{BlockBox, BlockPos, World, WorldError};

/// The surface y of the flat stand-in ground (the grass layer). Things stand one above it.
pub const FLAT_SURFACE_Y: i32 = 64;

/// Blocks of open ground between the outermost thing and the edge wall.
pub const EDGE_MARGIN: i32 = 8;

/// What layout and realize need from the ground.
pub trait Ground {
    /// The y where something placed at column `(x, z)` stands (one above the surface).
    fn stand_y(&self, x: i32, z: i32) -> i32;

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
