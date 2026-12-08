//! Roads that layout draws as cells: a village's street and lanes, with its enclosure
//! (`layout::village`), side paths and access roads (`layout::route`, `layout::landform`). Their
//! blocks are their design's, drawn with all roads ([`crate::roads`]); here is the enclosure: a
//! palisade, fence or wall rings the village on the real ground, with a gap where its street leaves.

use std::collections::{BTreeMap, BTreeSet};

use super::{Blocks, Style, spot_rng};
use crate::layout::RoadWidth;
use crate::rng::Rng;
use crate::roads::RoadKind;
use crate::version::families;

/// What rings a village.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Enclosure {
    None,
    /// Upright logs of the frame wood, two or three high.
    Palisade,
    /// The palette's fence.
    Fence,
    /// A wall of the palette's stone.
    Wall,
}

impl Enclosure {
    pub const NAMES: [&'static str; 4] = ["open", "palisade", "fence", "wall"];

    pub fn parse(s: &str) -> Option<Enclosure> {
        Some(match s {
            "open" | "none" => Enclosure::None,
            "palisade" => Enclosure::Palisade,
            "fence" => Enclosure::Fence,
            "wall" => Enclosure::Wall,
            _ => return None,
        })
    }
}

/// A column.
pub type Cell = (i32, i32);

/// A village's street or one of its lanes: its line, with a width at every point.
#[derive(Clone, PartialEq, Debug)]
pub struct Street {
    pub kind: RoadKind,
    /// The centre line, 4-connected: the street from outside the gate to the square, a lane from where
    /// it leaves another (or the square) to a door.
    pub points: Vec<Cell>,
    pub width: Vec<RoadWidth>,
    /// The points at its end that lie in front of a door, inside the building's footprint.
    pub at_door: usize,
}

/// Roads (a village's, or one path) and an enclosure, in the frame of what they belong to.
#[derive(Clone, PartialEq, Debug)]
pub struct Paving {
    pub size: (i32, i32),
    /// The paved cells (of an access road: its line).
    pub streets: Vec<Cell>,
    /// A village's street, then its lanes. A path has none: its cells give its line.
    pub lines: Vec<Street>,
    /// The columns kept free for a village's street and lanes, beyond their paving.
    pub bed: BTreeSet<Cell>,
    pub enclosure: Enclosure,
    /// The enclosure's cells (gaps left out), in order around it.
    pub ring: Vec<Cell>,
    /// An access road (terrain v7: from the road to a village's gate): the terrain
    /// lays it as a road, with the road's slope rules. `streets` is its line.
    pub access: Option<RoadWidth>,
    /// Columns beside a path's cells that belong to it too (its border, what stands beside it).
    pub beside: i32,
    /// Over water it is a deck (`<road_bed deck>`).
    pub deck: bool,
}

/// Columns of a road's strip: where a column was reached from (a paved one), and how many columns
/// beside the paving it is.
pub type Ring = (Cell, Cell, i32);

impl Paving {
    /// A path of `streets` cells in a `size` footprint: no enclosure (side paths, access
    /// roads), with `beside` columns on each side of them.
    pub fn path(
        size: (i32, i32),
        streets: Vec<Cell>,
        access: Option<RoadWidth>,
        beside: i32,
    ) -> Paving {
        Paving {
            beside,
            size,
            streets,
            lines: Vec::new(),
            bed: BTreeSet::new(),
            enclosure: Enclosure::None,
            ring: Vec::new(),
            access,
            deck: false,
        }
    }

    /// The same, as a deck where it meets water (or not).
    pub fn decked(self, deck: bool) -> Paving {
        Paving { deck, ..self }
    }

    /// It is a village's street and lanes.
    pub fn is_village(&self) -> bool {
        !self.lines.is_empty()
    }
}

/// Whether a column `(dx, dz)` from a point of a line is on its paving, `n` blocks of it on each side: within half
/// a block of its edge.
pub fn on_paving((dx, dz): Cell, n: i32) -> bool {
    4 * (dx * dx + dz * dz) <= (2 * n + 1) * (2 * n + 1)
}

/// The paved columns of a village's street and lanes: each its line's, the first that has it, and
/// the nearest point of it.
pub fn paved(lines: &[Street]) -> BTreeMap<Cell, (usize, usize)> {
    let mut out: BTreeMap<Cell, (usize, usize)> = BTreeMap::new();
    for (l, s) in lines.iter().enumerate() {
        let mut mine: BTreeMap<Cell, (i32, usize)> = BTreeMap::new();
        for (k, (&(x, z), w)) in s.points.iter().zip(&s.width).enumerate() {
            let n = w.paved;
            for dz in -n..=n {
                for dx in -n..=n {
                    let d = dx * dx + dz * dz;
                    let c = (x + dx, z + dz);
                    if on_paving((dx, dz), n)
                        && !out.contains_key(&c)
                        && mine.get(&c).is_none_or(|m| d < m.0)
                    {
                        mine.insert(c, (d, k));
                    }
                }
            }
        }
        out.extend(mine.into_iter().map(|(c, (_, k))| (c, (l, k))));
    }
    out
}

/// The columns round `paved`, ring by ring: `beside(c)` of them beside the paved column `c`, and only
/// those `free` lets it have (asked once it reaches them: from which paved column, and which).
pub fn rings(
    paved: impl IntoIterator<Item = Cell>,
    beside: impl Fn(Cell) -> i32,
    mut free: impl FnMut(Cell, Cell) -> bool,
) -> Vec<Ring> {
    let mut ring: Vec<(Cell, Cell)> = paved.into_iter().map(|c| (c, c)).collect();
    let mut out = Vec::new();
    let mut n = 0;
    while !ring.is_empty() {
        out.extend(ring.iter().map(|&(c, from)| (c, from, n)));
        n += 1;
        let mut next = Vec::new();
        for &((x, z), from) in &ring {
            if beside(from) < n {
                continue;
            }
            for (dx, dz) in AROUND {
                let q = (x + dx, z + dz);
                if free(from, q) {
                    next.push((q, from));
                }
            }
        }
        ring = next;
    }
    out
}

/// The columns round one.
const AROUND: [Cell; 8] = [
    (-1, -1),
    (0, -1),
    (1, -1),
    (-1, 0),
    (1, 0),
    (-1, 1),
    (0, 1),
    (1, 1),
];

/// Draws the enclosure; `ground(x, z)` is the ground's stand level at a column, relative to the
/// village's.
pub fn draw_ring(p: &Paving, style: &Style, ground: &dyn Fn(i32, i32) -> i32, key: &Rng) -> Blocks {
    let mut b = Blocks::default();
    let ekey = key.fork("enclosure");
    let log = super::with_axis(
        &families::wood_form(&style.frame, "log").unwrap_or_else(|| style.frame.clone()),
        "y",
    );
    let wall = families::wall_of(&style.stone).unwrap_or_else(|| "cobblestone_wall".into());
    for &(x, z) in &p.ring {
        let g = ground(x, z);
        let mut r = spot_rng(&ekey, (x, 0, z), "e");
        let (block, h) = match p.enclosure {
            Enclosure::None => continue,
            Enclosure::Palisade => (log.clone(), 2 + i32::from(r.chance(0.5))),
            Enclosure::Fence => (style.post.clone(), 1),
            Enclosure::Wall => (wall.clone(), 1 + i32::from(r.chance(0.3))),
        };
        // A gap now and then where the enclosure has rotted or fallen.
        if r.chance(style.wear * 0.4) {
            continue;
        }
        for y in g..g + h {
            b.set((x, y, z), block.clone());
        }
    }
    b.finish();
    b
}
