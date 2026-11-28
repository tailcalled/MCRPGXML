//! Quarter turns about the vertical axis, the only rotations layout uses.
//!
//! A [`Turn`] is a number of 90° turns **clockwise seen from above** (north → east → south →
//! west), the same sense as Minecraft's `Rotation.CLOCKWISE_90`. Everything written "facing
//! forward" has its front on its **-z (north) side**; turning it by `t` makes its front face
//! `t.dir("north")`.
//!
//! Block-state rotation (which property means what) is version-specific and lives in
//! `crate::version::block_states`; this file only has the geometry.

/// Quarter turns clockwise seen from above, `0..4`.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug, Default)]
pub struct Turn(u8);

/// The horizontal directions in clockwise order, starting at north (the forward direction).
pub const DIRECTIONS: [&str; 4] = ["north", "east", "south", "west"];

impl Turn {
    pub const NONE: Turn = Turn(0);
    pub const CW: Turn = Turn(1);
    pub const HALF: Turn = Turn(2);
    pub const CCW: Turn = Turn(3);

    /// `n` quarter turns clockwise (any integer; reduced mod 4).
    pub fn quarters(n: i32) -> Turn {
        Turn(n.rem_euclid(4) as u8)
    }

    /// The turn that makes a forward-facing (north) front face `dir` (`north`, `east`,
    /// `south`, `west`), if it is a horizontal direction.
    pub fn facing(dir: &str) -> Option<Turn> {
        DIRECTIONS
            .iter()
            .position(|d| *d == dir)
            .map(|i| Turn(i as u8))
    }

    /// Number of quarter turns, `0..4`.
    pub fn n(self) -> i32 {
        i32::from(self.0)
    }

    /// This turn followed by `other`.
    pub fn then(self, other: Turn) -> Turn {
        Turn::quarters(self.n() + other.n())
    }

    pub fn inverse(self) -> Turn {
        Turn::quarters(-self.n())
    }

    /// Whether x and z extents swap.
    pub fn swaps_axes(self) -> bool {
        self.0 % 2 == 1
    }

    /// A horizontal direction turned; anything else (`up`, `down`, unknown) unchanged.
    pub fn dir(self, d: &str) -> &str {
        match DIRECTIONS.iter().position(|x| *x == d) {
            Some(i) => DIRECTIONS[(i + self.0 as usize) % 4],
            None => d,
        }
    }

    /// A footprint `w` (x) by `d` (z), turned.
    pub fn size(self, w: i32, d: i32) -> (i32, i32) {
        if self.swaps_axes() { (d, w) } else { (w, d) }
    }

    /// A cell `(x, z)` of a `w` by `d` footprint (its min corner at 0, 0), turned in place:
    /// where it lands in the turned footprint (of size [`Turn::size`]).
    pub fn cell(self, x: i32, z: i32, w: i32, d: i32) -> (i32, i32) {
        match self.0 {
            0 => (x, z),
            // North (-z) becomes east (+x): the cell at small z lands at large x.
            1 => (d - 1 - z, x),
            2 => (w - 1 - x, d - 1 - z),
            _ => (z, w - 1 - x),
        }
    }

    /// A rectangle at `(x, z)`, `rw` by `rd`, inside a `w` by `d` footprint, turned: its new
    /// min corner and size.
    pub fn rect(self, x: i32, z: i32, rw: i32, rd: i32, w: i32, d: i32) -> (i32, i32, i32, i32) {
        let (ax, az) = self.cell(x, z, w, d);
        let (bx, bz) = self.cell(x + rw - 1, z + rd - 1, w, d);
        let (nw, nd) = self.size(rw, rd);
        (ax.min(bx), az.min(bz), nw, nd)
    }

    /// An entity's yaw for something facing forward (north, yaw 180), turned. Minecraft yaw:
    /// 0 = south, 90 = west, 180 = north, -90 = east.
    pub fn yaw(self) -> f32 {
        match self.0 {
            0 => 180.0,
            1 => -90.0,
            2 => 0.0,
            _ => 90.0,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn directions_turn_clockwise() {
        assert_eq!(Turn::CW.dir("north"), "east");
        assert_eq!(Turn::CW.dir("west"), "north");
        assert_eq!(Turn::HALF.dir("east"), "west");
        assert_eq!(Turn::CCW.dir("north"), "west");
        assert_eq!(Turn::CW.dir("up"), "up");
        assert_eq!(Turn::facing("south"), Some(Turn::HALF));
        assert_eq!(Turn::facing("up"), None);
    }

    #[test]
    fn four_quarter_turns_are_the_identity() {
        let (w, d) = (5, 3);
        for x in 0..w {
            for z in 0..d {
                let (mut cx, mut cz, mut cw, mut cd) = (x, z, w, d);
                for _ in 0..4 {
                    (cx, cz) = Turn::CW.cell(cx, cz, cw, cd);
                    (cw, cd) = Turn::CW.size(cw, cd);
                    assert!((0..cw).contains(&cx) && (0..cd).contains(&cz));
                }
                assert_eq!((cx, cz, cw, cd), (x, z, w, d));
            }
        }
        assert_eq!(Turn::CW.then(Turn::CCW), Turn::NONE);
        assert_eq!(Turn::CCW.inverse(), Turn::CW);
    }

    #[test]
    fn a_cell_turns_like_its_direction() {
        // The middle of the north edge of a 3x3 footprint ends up on the east edge.
        assert_eq!(Turn::CW.cell(1, 0, 3, 3), (2, 1));
        assert_eq!(Turn::HALF.cell(1, 0, 3, 3), (1, 2));
        assert_eq!(Turn::CCW.cell(1, 0, 3, 3), (0, 1));
        // A rectangle along the north edge of a 4x2 footprint, turned once.
        assert_eq!(Turn::CW.rect(0, 0, 4, 1, 4, 2), (1, 0, 1, 4));
    }

    #[test]
    fn yaw_follows_the_front() {
        assert_eq!(Turn::NONE.yaw(), 180.0);
        assert_eq!(Turn::CW.yaw(), -90.0, "front east");
    }
}
