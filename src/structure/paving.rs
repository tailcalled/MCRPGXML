//! A village's streets and enclosure (`layout::cluster`), drawn on the real ground: street
//! cells replace the ground's surface (with a little variety), and a palisade, fence or wall
//! rings the village with a gap where its street leaves.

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
    /// lays it as a road, with the road's slope rules, slabs and paving; realize draws it
    /// only on ground that doesn't paint roads. `streets` is its line.
    pub access: Option<RoadWidth>,
}

impl Paving {
    /// A path of `streets` cells in a `size` footprint: no enclosure (side paths, access
    /// roads).
    pub fn path(size: (i32, i32), streets: Vec<(i32, i32)>, access: Option<RoadWidth>) -> Paving {
        Paving {
            size,
            streets,
            enclosure: Enclosure::None,
            ring: Vec::new(),
            access,
        }
    }
}

/// Draws the paving; `ground(x, z)` is the ground's stand level at a column, relative to the
/// cluster's.
pub fn draw(p: &Paving, style: &Style, ground: &dyn Fn(i32, i32) -> i32, key: &Rng) -> Blocks {
    let mut b = Blocks::default();
    let skey = key.fork("streets");
    // A little variety in the surface: the path block, with patches of its neighbours.
    let base = families::base(&style.path).to_string();
    let mix: &[&str] = match base.as_str() {
        "dirt_path" => &["coarse_dirt", "gravel"],
        "gravel" => &["cobblestone", "coarse_dirt"],
        "packed_mud" | "mud" => &["mud", "moss_block", "coarse_dirt"],
        _ => &["gravel"],
    };
    for &(x, z) in &p.streets {
        let g = ground(x, z);
        let mut r = spot_rng(&skey, (x, 0, z), "s");
        let bl = if r.chance(0.18) {
            mix[r.below(mix.len() as u64) as usize].to_string()
        } else {
            style.path.clone()
        };
        b.set((x, g - 1, z), bl);
        b.set((x, g, z), "air");
        b.set((x, g + 1, z), "air");
    }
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
