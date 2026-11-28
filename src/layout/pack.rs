//! Container layouts that don't follow a route: `pack` (rows; the stand-in for layouts not
//! implemented yet), `grid`, `scatter` and `stack`, plus the occupancy grid that scatter and the
//! area layout use to find free spots.
//!
//! All of them place children without overlaps by construction. Every search has a hard cap
//! ([`SCATTER_TRIES`], [`MAX_GROW`]); the full scans are bounded by the grid size.

use super::{Item, Kid, Size3};
use crate::rng::Rng;

/// Random tries per item before scatter falls back to scanning for any free spot.
pub const SCATTER_TRIES: usize = 100;
/// How many times a scatter container grows when its children don't fit.
pub const MAX_GROW: usize = 8;
/// Gap between packed children.
pub const GAP: i32 = 1;

/// Which cells of a rectangle are taken (x along, z across).
pub struct Occupancy {
    pub w: i32,
    pub d: i32,
    cells: Vec<bool>,
}

impl Occupancy {
    pub fn new(w: i32, d: i32) -> Occupancy {
        Occupancy {
            w: w.max(0),
            d: d.max(0),
            cells: vec![false; (w.max(0) * d.max(0)) as usize],
        }
    }

    fn taken(&self, x: i32, z: i32) -> bool {
        x < 0 || z < 0 || x >= self.w || z >= self.d || self.cells[(z * self.w + x) as usize]
    }

    /// Marks the rectangle at `(x, z)` (clipped to the grid).
    pub fn mark(&mut self, x: i32, z: i32, w: i32, d: i32) {
        for zz in z.max(0)..(z + d).min(self.d) {
            for xx in x.max(0)..(x + w).min(self.w) {
                self.cells[(zz * self.w + xx) as usize] = true;
            }
        }
    }

    /// Whether a `w`x`d` rectangle fits at `(x, z)` inside the grid, with `gap` free cells
    /// around it (the gap may run off the grid's edge).
    pub fn fits(&self, x: i32, z: i32, w: i32, d: i32, gap: i32) -> bool {
        if x < 0 || z < 0 || x + w > self.w || z + d > self.d {
            return false;
        }
        for zz in (z - gap).max(0)..(z + d + gap).min(self.d) {
            for xx in (x - gap).max(0)..(x + w + gap).min(self.w) {
                if self.taken(xx, zz) {
                    return false;
                }
            }
        }
        true
    }

    /// A random free spot (up to [`SCATTER_TRIES`] tries), else the free spot nearest to a
    /// random point (a bounded scan of the whole grid).
    pub fn random_spot(&self, rng: &mut Rng, w: i32, d: i32, gap: i32) -> Option<(i32, i32)> {
        if w > self.w || d > self.d {
            return None;
        }
        for _ in 0..SCATTER_TRIES {
            let x = rng.range_i32(0, self.w - w);
            let z = rng.range_i32(0, self.d - d);
            if self.fits(x, z, w, d, gap) {
                return Some((x, z));
            }
        }
        let tx = rng.range_i32(0, self.w - w);
        let tz = rng.range_i32(0, self.d - d);
        self.nearest_spot(tx, tz, w, d, gap)
    }

    /// The free spot whose corner is nearest to `(tx, tz)` (ties: smallest z, then x).
    pub fn nearest_spot(&self, tx: i32, tz: i32, w: i32, d: i32, gap: i32) -> Option<(i32, i32)> {
        let mut best: Option<(i64, i32, i32)> = None;
        for z in 0..=(self.d - d) {
            for x in 0..=(self.w - w) {
                let dist = i64::from(x - tx).pow(2) + i64::from(z - tz).pow(2);
                if best.is_some_and(|(b, _, _)| b <= dist) {
                    continue;
                }
                if self.fits(x, z, w, d, gap) {
                    best = Some((dist, x, z));
                }
            }
        }
        best.map(|(_, x, z)| (x, z))
    }
}

/// The size of a container holding `kids` (offsets relative to its min corner and stand
/// level), and the lowest y relative to stand level.
pub fn bounds_of(kids: &[Kid<'_>]) -> (Size3, i32) {
    if kids.is_empty() {
        return (Size3 { w: 1, h: 1, d: 1 }, 0);
    }
    let (mut w, mut d, mut lo, mut hi) = (0, 0, i32::MAX, i32::MIN);
    for k in kids {
        w = w.max(k.dx + k.item.size.w);
        d = d.max(k.dz + k.item.size.d);
        lo = lo.min(k.dy + k.item.y0);
        hi = hi.max(k.dy + k.item.y0 + k.item.size.h);
    }
    (Size3 { w, h: hi - lo, d }, lo)
}

/// Rows, in order, wrapping at about the square root of the total area.
pub fn pack(items: Vec<Item<'_>>) -> Vec<Kid<'_>> {
    let total: i64 = items
        .iter()
        .map(|i| i64::from(i.size.w + GAP) * i64::from(i.size.d + GAP))
        .sum();
    let widest = items.iter().map(|i| i.size.w).max().unwrap_or(1);
    let target = widest.max((total as f64).sqrt().ceil() as i32);
    let (mut x, mut z, mut row_d) = (0, 0, 0);
    let mut kids = Vec::with_capacity(items.len());
    for item in items {
        if x > 0 && x + item.size.w > target {
            z += row_d + GAP;
            x = 0;
            row_d = 0;
        }
        row_d = row_d.max(item.size.d);
        let w = item.size.w;
        kids.push(Kid {
            dx: x,
            dy: 0,
            dz: z,
            item,
        });
        x += w + GAP;
    }
    kids
}

/// A grid of equal cells (`spacing` free blocks between cells), each child centred in its
/// cell and moved by up to `jitter` blocks, keyed by its path.
pub fn grid<'t>(items: Vec<Item<'t>>, spacing: i32, jitter: i32, rng: &Rng) -> Vec<Kid<'t>> {
    let n = items.len().max(1);
    let cols = (n as f64).sqrt().ceil() as usize;
    let cw = items.iter().map(|i| i.size.w).max().unwrap_or(1) + spacing.max(0);
    let cd = items.iter().map(|i| i.size.d).max().unwrap_or(1) + spacing.max(0);
    items
        .into_iter()
        .enumerate()
        .map(|(i, item)| {
            let (col, row) = ((i % cols) as i32, (i / cols) as i32);
            let (fx, fz) = (cw - item.size.w, cd - item.size.d);
            let mut r = rng.fork_path(item.path.segments()).fork("grid");
            let j = jitter.max(0);
            let jx = if j > 0 { r.range_i32(-j, j) } else { 0 };
            let jz = if j > 0 { r.range_i32(-j, j) } else { 0 };
            Kid {
                dx: col * cw + (fx / 2 + jx).clamp(0, fx),
                dy: 0,
                dz: row * cd + (fz / 2 + jz).clamp(0, fz),
                item,
            }
        })
        .collect()
}

/// On top of each other, in order, centred on the widest.
pub fn stack(items: Vec<Item<'_>>) -> Vec<Kid<'_>> {
    let w = items.iter().map(|i| i.size.w).max().unwrap_or(1);
    let d = items.iter().map(|i| i.size.d).max().unwrap_or(1);
    let mut y = 0;
    items
        .into_iter()
        .map(|item| {
            let dy = y - item.y0;
            y += item.size.h;
            Kid {
                dx: (w - item.size.w) / 2,
                dy,
                dz: (d - item.size.d) / 2,
                item,
            }
        })
        .collect()
}

/// Randomly, with a free block between children, in a square that grows until they fit.
/// `Err` gives the items back when even the last size was too small.
pub fn scatter<'t>(items: Vec<Item<'t>>, rng: &Rng) -> Result<Vec<Kid<'t>>, Vec<Item<'t>>> {
    let area: i64 = items
        .iter()
        .map(|i| i64::from(i.size.w + GAP) * i64::from(i.size.d + GAP))
        .sum();
    let widest = items
        .iter()
        .map(|i| i.size.w.max(i.size.d))
        .max()
        .unwrap_or(1);
    let mut side = widest.max(((3 * area) as f64).sqrt().ceil() as i32);
    for round in 0..MAX_GROW {
        let mut occ = Occupancy::new(side, side);
        let mut spots = Vec::with_capacity(items.len());
        for item in &items {
            let mut r = rng
                .fork_path(item.path.segments())
                .fork(&format!("scatter#{round}"));
            match occ.random_spot(&mut r, item.size.w, item.size.d, GAP) {
                Some((x, z)) => {
                    occ.mark(x, z, item.size.w, item.size.d);
                    spots.push((x, z));
                }
                None => break,
            }
        }
        if spots.len() == items.len() {
            return Ok(items
                .into_iter()
                .zip(spots)
                .map(|(item, (dx, dz))| Kid {
                    dx,
                    dy: 0,
                    dz,
                    item,
                })
                .collect());
        }
        side += (side / 4).max(2);
    }
    Err(items)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn occupancy_respects_gaps_and_edges() {
        let mut o = Occupancy::new(10, 5);
        o.mark(4, 2, 2, 1);
        assert!(!o.fits(3, 2, 1, 1, 1), "touching needs a gap");
        assert!(o.fits(2, 2, 1, 1, 1));
        assert!(!o.fits(9, 0, 2, 1, 0), "off the edge");
        assert_eq!(o.nearest_spot(4, 2, 1, 1, 1), Some((4, 0)));
    }

    #[test]
    fn nearest_spot_scans_everything() {
        let mut o = Occupancy::new(4, 4);
        o.mark(0, 0, 4, 3);
        assert_eq!(o.nearest_spot(0, 0, 2, 1, 0), Some((0, 3)));
        assert_eq!(o.nearest_spot(0, 0, 2, 2, 0), None);
    }
}
