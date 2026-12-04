//! A village's streets and enclosure (`layout::cluster`) and side paths, as cells. The streets and
//! paths are drawn by their road's build ([`crate::roads`]); here is the enclosure: a palisade,
//! fence or wall rings the village on the real ground, with a gap where its street leaves.

use super::{Blocks, Style, spot_rng};
use crate::layout::RoadWidth;
use crate::rng::Rng;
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

/// Streets and an enclosure, in the cluster's own frame.
#[derive(Clone, PartialEq, Debug)]
pub struct Paving {
    pub size: (i32, i32),
    /// Street cells (the main street first).
    pub streets: Vec<(i32, i32)>,
    pub enclosure: Enclosure,
    /// The enclosure's cells (gaps left out), in order around it.
    pub ring: Vec<(i32, i32)>,
    /// An access road (terrain v7: from the road up a hill to a village's gate): the terrain
    /// lays it as a road, with the road's slope rules, and it is drawn with the road. `streets` is
    /// its line.
    pub access: Option<RoadWidth>,
    /// It is one line (a side path), not a village's streets.
    pub line: bool,
    /// Columns beside the cells that belong to the road too (its border, what stands beside it).
    pub beside: i32,
    /// Over water it is a deck (`<road_bed deck>`).
    pub deck: bool,
}

impl Paving {
    /// A path of `streets` cells in a `size` footprint: no enclosure (side paths, access
    /// roads), with `beside` columns on each side of them.
    pub fn path(
        size: (i32, i32),
        streets: Vec<(i32, i32)>,
        access: Option<RoadWidth>,
        beside: i32,
    ) -> Paving {
        Paving {
            line: access.is_none(),
            beside,
            size,
            streets,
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
}

/// Draws the enclosure; `ground(x, z)` is the ground's stand level at a column, relative to the
/// cluster's.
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
