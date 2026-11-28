//! Rolling test ground: a stand-in [`Ground`] with slopes, for checking how buildings meet
//! uneven ground (tests, and `rmlc render --ground hills`) until the terrain engine exists.
//! A pure function of the column: gentle swells with a steeper ridge here and there.

use super::ground::{FLAT_SURFACE_Y, Ground};
use crate::world::{BlockBox, BlockPos, World, WorldError};

/// Hills: the surface rises and falls by a few blocks over a few dozen.
#[derive(Clone, Copy, Debug)]
pub struct Hills {
    /// Height of the swells, in blocks.
    pub amplitude: f64,
}

impl Default for Hills {
    fn default() -> Self {
        Hills { amplitude: 4.0 }
    }
}

impl Hills {
    /// The surface y at a column.
    pub fn surface(&self, x: i32, z: i32) -> i32 {
        let (x, z) = (f64::from(x), f64::from(z));
        let h = (x / 13.0).sin() * 0.6
            + (z / 9.0 + x / 31.0).cos() * 0.5
            + ((x + 2.0 * z) / 23.0).sin() * 0.4;
        FLAT_SURFACE_Y + (h * self.amplitude).round() as i32
    }
}

impl Ground for Hills {
    fn stand_y(&self, x: i32, z: i32) -> i32 {
        self.surface(x, z) + 1
    }

    fn paint(
        &self,
        world: &mut World,
        area: BlockBox,
        roads: &[Vec<BlockPos>],
        half_width: i32,
    ) -> Result<(), WorldError> {
        let stone = world.block_str("stone")?;
        let dirt = world.block_str("dirt")?;
        let grass = world.block_str("grass_block[snowy=false]")?;
        let gravel = world.block_str("gravel")?;
        let base = FLAT_SURFACE_Y - (self.amplitude.ceil() as i32) - 6;
        for z in area.min.z..=area.max.z {
            for x in area.min.x..=area.max.x {
                let top = self.surface(x, z);
                for y in base..=top {
                    let b = if y == top {
                        grass
                    } else if y >= top - 3 {
                        dirt
                    } else {
                        stone
                    };
                    world.set_block(BlockPos::new(x, y, z), b)?;
                }
            }
        }
        for road in roads {
            for p in road {
                for dz in -half_width..=half_width {
                    let (x, z) = (p.x, p.z + dz);
                    if (area.min.x..=area.max.x).contains(&x)
                        && (area.min.z..=area.max.z).contains(&z)
                    {
                        world.set_block(BlockPos::new(x, self.surface(x, z), z), gravel)?;
                    }
                }
            }
        }
        Ok(())
    }
}
