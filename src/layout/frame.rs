//! Headings and the road's local frame, for routes that turn (docs/LAYOUT.md, "Turns").
//!
//! A **heading** is in degrees clockwise from east, seen from above (0 east, 90 south, 180
//! west, 270 north): the same sense as [`Turn`]. Layout lays each straight stretch of road (a
//! *leg*) out as if it ran east, in its **local frame** (x along the road, z to its right),
//! then maps positions to the world. Quarter-turn headings map exactly (integers); any other
//! heading maps the *centre* of each thing, and its shape keeps to the block grid, turned by
//! the nearest quarter turn ([`Heading::quarter`]).
//!
//! Only IEEE-exact operations: sines and cosines come from a fixed polynomial ([`sin_cos`]),
//! exact at multiples of 90 degrees, so the same source gives the same blocks everywhere.

use crate::world::Turn;

/// A heading in degrees clockwise from east.
#[derive(Clone, Copy, Debug, PartialEq, PartialOrd)]
pub struct Heading(pub f64);

impl Heading {
    pub const EAST: Heading = Heading(0.0);

    /// The same direction in `[0, 360)`.
    pub fn norm(self) -> Heading {
        Heading(self.0.rem_euclid(360.0))
    }

    /// Turned by `deg` (positive: clockwise, to the right).
    pub fn turned(self, deg: f64) -> Heading {
        Heading(self.0 + deg).norm()
    }

    /// Quarter turns of the nearest grid direction (east 0, south 1, west 2, north 3).
    pub fn quarters(self) -> i32 {
        (self.norm().0 / 90.0).round() as i32 % 4
    }

    /// The quarter turn that takes the east-running local frame to the nearest grid
    /// direction: what things along the road are turned by.
    pub fn quarter(self) -> Turn {
        Turn::quarters(self.quarters())
    }

    /// How far it is off the nearest grid direction, in degrees (`-45..=45`).
    pub fn skew(self) -> f64 {
        let h = self.norm().0;
        h - (h / 90.0).round() * 90.0
    }

    /// Whether it runs along the block grid (to within a millionth of a degree).
    pub fn on_grid(self) -> bool {
        self.skew().abs() < 1e-6
    }

    /// The unit vector along it, in world (x, z).
    pub fn dir(self) -> (f64, f64) {
        let (s, c) = sin_cos(self.0);
        (c, s)
    }

    /// A local offset (`u` along the heading, `v` to its right) in world (x, z).
    pub fn to_world(self, u: f64, v: f64) -> (f64, f64) {
        let (s, c) = sin_cos(self.0);
        (u * c - v * s, u * s + v * c)
    }

    /// A world offset in the local frame (`u` along, `v` to the right).
    pub fn to_local(self, x: f64, z: f64) -> (f64, f64) {
        let (s, c) = sin_cos(self.0);
        (x * c + z * s, -x * s + z * c)
    }

    /// The Minecraft yaw of someone looking along it (yaw 0 is south, -90 east).
    pub fn yaw(self) -> f32 {
        let y = (self.norm().0 - 90.0) as f32;
        if y > 180.0 { y - 360.0 } else { y }
    }
}

/// `(sin, cos)` of an angle in degrees: exact at multiples of 90, otherwise a fixed Taylor
/// polynomial on the reduced angle (|error| < 1e-15), so the result doesn't depend on the
/// platform's maths library.
pub fn sin_cos(deg: f64) -> (f64, f64) {
    let d = deg.rem_euclid(360.0);
    // Nearest quarter, and the rest within +-45 degrees.
    let q = (d / 90.0).round();
    let r = d - q * 90.0;
    let (s, c) = if r == 0.0 {
        (0.0, 1.0)
    } else {
        let x = r * (std::f64::consts::PI / 180.0);
        let x2 = x * x;
        // Horner forms up to x^17 / x^16: plenty for |x| <= pi/4.
        let mut sn = 0.0;
        let mut cs = 0.0;
        for k in (0..9).rev() {
            let k = f64::from(k);
            sn = 1.0 - x2 * sn / ((2.0 * k + 2.0) * (2.0 * k + 3.0));
            cs = 1.0 - x2 * cs / ((2.0 * k + 1.0) * (2.0 * k + 2.0));
        }
        (x * sn, cs)
    };
    match q as i32 % 4 {
        0 => (s, c),
        1 => (c, -s),
        2 => (-s, -c),
        _ => (-c, s),
    }
}

/// The cells of a line from `a` to `b` (inclusive), each 8-connected to the next (no gaps,
/// no repeats).
pub fn cells_between(a: (i32, i32), b: (i32, i32)) -> Vec<(i32, i32)> {
    let (dx, dz) = (b.0 - a.0, b.1 - a.1);
    let n = dx.abs().max(dz.abs());
    if n == 0 {
        return vec![a];
    }
    (0..=n)
        .map(|k| {
            let t = f64::from(k) / f64::from(n);
            (
                a.0 + (f64::from(dx) * t).round() as i32,
                a.1 + (f64::from(dz) * t).round() as i32,
            )
        })
        .collect()
}

/// A chain of points (world, float) as road cells: each point's cell, joined to the one
/// before without gaps, consecutive repeats dropped.
pub fn rasterize(points: &[(f64, f64)]) -> Vec<(i32, i32)> {
    let mut out: Vec<(i32, i32)> = Vec::with_capacity(points.len());
    for &(x, z) in points {
        let c = (x.floor() as i32, z.floor() as i32);
        match out.last() {
            Some(&l) if l == c => {}
            Some(&l) => out.extend(cells_between(l, c).into_iter().skip(1)),
            None => out.push(c),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sines_are_exact_on_the_grid_and_close_elsewhere() {
        assert_eq!(sin_cos(0.0), (0.0, 1.0));
        assert_eq!(sin_cos(90.0), (1.0, -0.0));
        assert_eq!(sin_cos(180.0), (-0.0, -1.0));
        assert_eq!(sin_cos(-90.0), (-1.0, 0.0));
        for deg in [1.0, 30.0, 44.9, 45.0, 60.0, 135.0, 200.0, 333.3, -17.0] {
            let (s, c) = sin_cos(deg);
            let r = f64::to_radians(deg);
            assert!((s - r.sin()).abs() < 1e-14, "sin {deg}: {s}");
            assert!((c - r.cos()).abs() < 1e-14, "cos {deg}: {c}");
        }
    }

    #[test]
    fn headings_snap_to_the_nearest_quarter() {
        assert_eq!(Heading(0.0).quarter(), Turn::NONE);
        assert_eq!(Heading(30.0).quarter(), Turn::NONE);
        assert_eq!(Heading(50.0).quarter(), Turn::CW);
        assert_eq!(Heading(-90.0).quarter(), Turn::CCW);
        assert_eq!(Heading(350.0).quarter(), Turn::NONE);
        assert!((Heading(350.0).skew() + 10.0).abs() < 1e-9);
        assert!((Heading(100.0).skew() - 10.0).abs() < 1e-9);
        assert!(Heading(270.0).on_grid() && !Heading(1.0).on_grid());
        // Local right of an east-running road is south (+z); of a south-running one, west.
        assert_eq!(Heading(0.0).to_world(0.0, 1.0), (0.0, 1.0));
        assert_eq!(Heading(90.0).to_world(1.0, 1.0), (-1.0, 1.0));
        let (u, v) = Heading(33.0).to_local(3.0, 4.0);
        let (x, z) = Heading(33.0).to_world(u, v);
        assert!((x - 3.0).abs() < 1e-12 && (z - 4.0).abs() < 1e-12);
        assert_eq!(Heading(0.0).yaw(), -90.0);
        assert_eq!(Heading(90.0).yaw(), 0.0);
        assert_eq!(Heading(180.0).yaw(), 90.0);
        assert_eq!(Heading(270.0).yaw(), 180.0);
    }

    #[test]
    fn rasterized_lines_have_no_gaps() {
        let pts: Vec<(f64, f64)> = (0..40)
            .map(|k| Heading(37.0).to_world(f64::from(k) * 0.9, 0.0))
            .collect();
        let cells = rasterize(&pts);
        for w in cells.windows(2) {
            let (dx, dz) = (w[1].0 - w[0].0, w[1].1 - w[0].1);
            assert!(
                dx.abs() <= 1 && dz.abs() <= 1 && (dx, dz) != (0, 0),
                "{w:?}"
            );
        }
        assert_eq!(
            cells_between((0, 0), (3, -1)),
            vec![(0, 0), (1, 0), (2, -1), (3, -1)]
        );
    }
}
