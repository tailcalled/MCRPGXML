//! A structure's local frame placed in the world: the one mapping from local positions (a
//! build's box, a building's plan, a village's paving) to world blocks, turned and shifted as
//! layout placed the structure. Realize draws through it, the terrain and layout read
//! footprints through it, and runtime `box.set` compiles through its [`Frame::affine`] form.

use super::{BlockPos, BlockState, Turn};

/// Local positions to world blocks: a `w` by `d` footprint (local x and z, from `lo`) turned
/// by `turn` in place, its min corner at `min` (local y `lo.1` at `min.y`).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Frame {
    pub min: BlockPos,
    pub turn: Turn,
    /// The footprint's min corner in local coordinates.
    pub lo: (i32, i32, i32),
    /// The footprint's size along local x and z (before turning).
    pub w: i32,
    pub d: i32,
}

impl Frame {
    /// A `w` by `d` footprint whose local min corner is the origin (a plan, a paving).
    pub fn new(min: BlockPos, turn: Turn, (w, d): (i32, i32)) -> Frame {
        Frame {
            min,
            turn,
            lo: (0, 0, 0),
            w,
            d,
        }
    }

    /// The local box from `lo` to `hi` (inclusive; a build's extent).
    pub fn of_extent(min: BlockPos, turn: Turn, lo: (i32, i32, i32), hi: (i32, i32, i32)) -> Frame {
        Frame {
            min,
            turn,
            lo,
            w: hi.0 - lo.0 + 1,
            d: hi.2 - lo.2 + 1,
        }
    }

    /// The world block of local position `(x, y, z)`. Exact for every local position, inside
    /// the footprint or not (the mapping is a turn and a shift).
    pub fn world(&self, (x, y, z): (i32, i32, i32)) -> BlockPos {
        let (cx, cz) = self.turn.cell(x - self.lo.0, z - self.lo.2, self.w, self.d);
        self.min.offset(cx, y - self.lo.1, cz)
    }

    /// The world column `(x, z)` of a local column.
    pub fn column(&self, x: i32, z: i32) -> (i32, i32) {
        let p = self.world((x, self.lo.1, z));
        (p.x, p.z)
    }

    /// A block state as it stands in the world: turned with the frame (`facing`, `axis`, ...).
    pub fn state(&self, s: &BlockState) -> BlockState {
        crate::version::block_states::rotate(s, self.turn)
    }

    /// The mapping as affine coefficients: world x = `kx + ax * x + bx * z`, world z =
    /// `kz + az * x + bz * z`, world y = `ky + y` (each of `ax`/`bx` and `az`/`bz` has exactly
    /// one of 1 or -1). For coordinates computed at runtime.
    pub fn affine(&self) -> Affine {
        let o = self.world((0, 0, 0));
        let ex = self.world((1, 0, 0));
        let ez = self.world((0, 0, 1));
        Affine {
            k: [o.x, o.y, o.z],
            ax: ex.x - o.x,
            bx: ez.x - o.x,
            az: ex.z - o.z,
            bz: ez.z - o.z,
        }
    }
}

/// [`Frame::affine`].
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Affine {
    pub k: [i32; 3],
    pub ax: i32,
    pub bx: i32,
    pub az: i32,
    pub bz: i32,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_frames_affine_form_matches_its_mapping() {
        // A 3 x 2 extent from (-1, 0, -1), at (10, 64, 20): the turns by hand for the
        // extent's (lo) corner and the local origin, then every cell through `affine`.
        let frame =
            |turn| Frame::of_extent(BlockPos::new(10, 64, 20), turn, (-1, 0, -1), (1, 5, 0));
        let want = [
            (Turn::NONE, (10, 20), (11, 21)),
            (Turn::CW, (11, 20), (10, 21)),
            (Turn::HALF, (12, 21), (11, 20)),
            (Turn::CCW, (10, 22), (11, 21)),
        ];
        for (turn, lo, origin) in want {
            let f = frame(turn);
            let p = f.world((-1, 0, -1));
            assert_eq!((p.x, p.z), lo, "{turn:?}: the extent's corner");
            let o = f.world((0, 0, 0));
            assert_eq!((o.x, o.z), origin, "{turn:?}: the local origin");
            assert_eq!(f.column(0, 0), origin);
            let a = f.affine();
            for x in -3..5 {
                for z in -3..5 {
                    for y in [-2, 0, 3] {
                        let w = f.world((x, y, z));
                        assert_eq!(
                            (w.x, w.y, w.z),
                            (
                                a.k[0] + a.ax * x + a.bx * z,
                                a.k[1] + y,
                                a.k[2] + a.az * x + a.bz * z
                            ),
                            "{turn:?} at {x},{y},{z}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn a_plan_frame_is_turn_cell_from_its_corner() {
        // `Frame::new` is the hand-written `min + turn.cell(x, z, w, d)` it replaced.
        for turn in [Turn::NONE, Turn::CW, Turn::HALF, Turn::CCW] {
            let f = Frame::new(BlockPos::new(-5, 70, 9), turn, (4, 3));
            for x in 0..4 {
                for z in 0..3 {
                    let (cx, cz) = turn.cell(x, z, 4, 3);
                    assert_eq!(f.world((x, 2, z)), BlockPos::new(-5 + cx, 72, 9 + cz));
                }
            }
        }
    }
}
