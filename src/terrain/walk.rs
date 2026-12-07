//! A walker over the real blocks: where could a player get to from the spawn, moving between
//! columns, jumping one block up, falling any distance, and swimming?
//!
//! It reads the blocks in three dimensions and knows the player's size: a player is 1.8 blocks
//! tall, so it needs two free blocks to stand in, and a third above to jump a block up (its
//! head rises into it). Leaves, logs, fences and barriers stop it, so a one-block gap under a
//! tree's lowest leaves can't be passed. Otherwise it errs on the generous side (reaching more
//! than a real player could), so a "no escape" result is trustworthy: water counts as standing
//! on its surface (and swimming up through it), plants, signs, carpets and lily pads are walked
//! through, and a fence counts as a full block, not the block and a half it really is.
//!
//! Two uses: [`escape`] checks a finished world (tests), and [`seal`] is the barrier fallback:
//! after painting, it floods from the spawn and puts invisible barriers on every column past
//! the edge's ring that a player could still reach (over tree crowns, up a gentle slope), so
//! what the land and the trees don't stop, the barriers do.

use std::collections::VecDeque;

use crate::world::{BlockId, BlockPos, World, WorldError};

use super::Terrain;
use super::features::Edge;
use super::shape::{BAND_WIDTH, NO_WATER, Shaped, edge_of};

/// How far above a column's ground (or water) the walker looks for places to stand.
const REACH_UP: i32 = 40;
/// How far past the band's start a player may get before a barrier stops them, per edge
/// (`[cliffs, forest, sea]`; see `shape::RING`).
const SEAL_RING: [f32; 3] = super::shape::RING;
/// Barriers rise this far above the highest place a player stands next to them.
const SEAL_HEADROOM: i32 = 3;

/// Whether a block stops a player (a wooden door or a gate opens by hand; an iron door
/// needs a key or a switch).
pub fn solid(id: &str) -> bool {
    let id = id.trim_start_matches("minecraft:");
    !(id == "air"
        || (id.ends_with("_door") && id != "iron_door")
        || id.ends_with("_fence_gate")
        || id.ends_with("_pressure_plate")
        || id == "water"
        || id == "lily_pad"
        || id == "vine"
        || id == "glow_lichen"
        || id == "rail"
        || id.ends_with("_rail")
        || id == "short_grass"
        || id == "tall_grass"
        || id == "fern"
        || id == "large_fern"
        || id == "sugar_cane"
        || id == "firefly_bush"
        || id.ends_with("_carpet")
        || id.ends_with("sign")
        || id.ends_with("torch")
        || id.ends_with("lantern")
        || id.ends_with("_banner")
        || matches!(
            id,
            "dandelion" | "poppy" | "azure_bluet" | "oxeye_daisy" | "cornflower" | "blue_orchid"
        ))
}

/// What a block is to the walker, cached per block id: (stops a player, is water, is a
/// barrier).
struct Kinds {
    cache: Vec<Option<(bool, bool, bool)>>,
}

impl Kinds {
    fn new() -> Kinds {
        Kinds { cache: Vec::new() }
    }

    fn of(&mut self, world: &World, b: BlockId) -> (bool, bool, bool) {
        let k = b.0 as usize;
        if k >= self.cache.len() {
            self.cache.resize(k + 1, None);
        }
        *self.cache[k].get_or_insert_with(|| {
            let id = world.block_state(b).id();
            (
                solid(id),
                id == "minecraft:water",
                id == "minecraft:barrier",
            )
        })
    }
}

/// One column as the walker sees it: from `y0` (its ground) up, which blocks stop a player,
/// and where water is (a player swims anywhere in it and may stand on its surface).
struct Column {
    y0: i32,
    solid: Vec<bool>,
    water: Vec<bool>,
}

impl Column {
    fn read(s: &Shaped, world: &World, kinds: &mut Kinds, i: usize, barriers: bool) -> Column {
        let (x, z) = s.surface.xz(i);
        let top = s.surface.v[i].max(s.water.v[i]).max(s.deck.v[i]) + REACH_UP;
        // Underground, from the carved floor up (the mountain's surface is above).
        let y0 = match s.caves.at(i) {
            Some(c) => c.floor.min(s.surface.v[i]),
            None => s.surface.v[i],
        };
        let n = (top - y0 + 1) as usize;
        let mut solid_v = Vec::with_capacity(n);
        let mut water_v = Vec::with_capacity(n);
        for y in y0..=top {
            let (sol, wat, bar) = kinds.of(world, world.get_block(BlockPos::new(x, y, z)));
            solid_v.push(y == y0 || (sol && (barriers || !bar)));
            water_v.push(wat);
        }
        Column {
            y0,
            solid: solid_v,
            water: water_v,
        }
    }

    fn free(&self, y: i32) -> bool {
        let k = y - self.y0;
        k < 0 || !self.solid.get(k as usize).copied().unwrap_or(false)
    }

    fn wet(&self, y: i32) -> bool {
        let k = y - self.y0;
        k >= 0 && self.water.get(k as usize).copied().unwrap_or(false)
    }

    /// Feet positions a player can occupy: two free blocks with ground or water under the
    /// feet.
    fn stands(&self) -> Vec<i32> {
        let n = self.solid.len() as i32;
        (1..n - 1)
            .map(|k| self.y0 + k)
            .filter(|&y| {
                let k = (y - self.y0) as usize;
                (self.solid[k - 1] || self.water[k - 1]) && self.free(y) && self.free(y + 1)
            })
            .collect()
    }
}

/// The result of a flood over the places a player can stand.
struct Flood {
    stands: Vec<Vec<i32>>,
    /// Where each place was reached from (`usize::MAX` for the start or not reached).
    from: Vec<Vec<(usize, usize)>>,
    /// Places where the flood stopped (the `stop` rule held), in the order reached.
    stops: Vec<(usize, usize)>,
    /// The highest place reached on each column, or `i32::MIN`.
    high: Vec<i32>,
    /// Columns reached.
    count: usize,
}

impl Flood {
    /// The way from the start to `end` (a place reached), feet positions from the start.
    fn way(&self, s: &Shaped, end: (usize, usize)) -> Way {
        let mut way = Vec::new();
        let mut at = end;
        for _ in 0..s.surface.v.len() {
            let (x, z) = s.surface.xz(at.0);
            way.push((x, self.stands[at.0][at.1], z));
            at = self.from[at.0][at.1];
            if at.0 == usize::MAX {
                break;
            }
        }
        way.reverse();
        way
    }
}

/// Floods from the lowest place to stand at `start` over every place a player could reach,
/// not going on from a column where `stop` holds (it is recorded in `stops`; with
/// `first_only` the flood ends there).
fn flood(
    s: &Shaped,
    world: &World,
    start: (i32, i32),
    barriers: bool,
    stop: impl Fn(usize, i32) -> bool,
    first_only: bool,
) -> Flood {
    let g = &s.surface;
    let n = g.v.len();
    let mut kinds = Kinds::new();
    // Land well past the band can't be walked to without crossing the band first (where the
    // flood stops), so only the strip, the band, a margin and the water are read.
    let cols: Vec<Column> = (0..n)
        .map(|i| {
            let near = s.strip.v[i] <= s.band_start.v[i] + BAND_WIDTH + 3.0;
            if near || s.water.v[i] != NO_WATER || s.caves.at(i).is_some() {
                Column::read(s, world, &mut kinds, i, barriers)
            } else {
                // A column of ground only, nowhere to stand: the flood never enters it.
                Column {
                    y0: s.surface.v[i],
                    solid: vec![true; 2],
                    water: vec![false; 2],
                }
            }
        })
        .collect();
    let stands: Vec<Vec<i32>> = cols.iter().map(Column::stands).collect();
    let mut seen: Vec<Vec<bool>> = stands.iter().map(|v| vec![false; v.len()]).collect();
    let mut from: Vec<Vec<(usize, usize)>> = stands
        .iter()
        .map(|v| vec![(usize::MAX, 0); v.len()])
        .collect();
    let mut high = vec![i32::MIN; n];
    let mut stops = Vec::new();
    let mut count = 0;
    let mut queue = VecDeque::new();
    if let Some(i0) = g.idx(start.0, start.1)
        && !stands[i0].is_empty()
    {
        seen[i0][0] = true;
        queue.push_back((i0, 0usize));
    }
    while let Some((i, k)) = queue.pop_front() {
        let y = stands[i][k];
        if high[i] == i32::MIN {
            count += 1;
        }
        high[i] = high[i].max(y);
        if stop(i, y) {
            stops.push((i, k));
            if first_only {
                break;
            }
            continue;
        }
        let a = &cols[i];
        // Up and down the same column: falling through free blocks, swimming up through water.
        for (k2, &y2) in stands[i].iter().enumerate() {
            let ok = if y2 < y {
                (y2..y).all(|yy| a.free(yy))
            } else {
                (y..y2).all(|yy| a.wet(yy))
            };
            if !seen[i][k2] && ok {
                seen[i][k2] = true;
                from[i][k2] = (i, k);
                queue.push_back((i, k2));
            }
        }
        for j in g.neighbours(i) {
            let b = &cols[j];
            for (kj, &y2) in stands[j].iter().enumerate() {
                if seen[j][kj] || y2 > y + 1 {
                    continue;
                }
                let ok = if y2 == y + 1 {
                    // A jump: head room above the start, then step over.
                    a.free(y + 2) && b.free(y2) && b.free(y2 + 1)
                } else {
                    // Walking level or dropping: the body passes through the neighbour at the
                    // start's height, then falls.
                    (y2..=y + 1).all(|yy| b.free(yy))
                };
                if ok {
                    seen[j][kj] = true;
                    from[j][kj] = (i, k);
                    queue.push_back((j, kj));
                }
            }
        }
    }
    Flood {
        stands,
        from,
        stops,
        high,
        count,
    }
}

/// The y a player's feet are at on a column's lowest place to stand (for printing maps).
pub fn feet_at(t: &Terrain, world: &World, x: i32, z: i32) -> Option<i32> {
    let s = t.shaped();
    let i = s.surface.idx(x, z)?;
    if s.water.v[i] != NO_WATER && s.deck.v[i] == NO_WATER {
        return Some(s.water.v[i] + 1);
    }
    Column::read(s, world, &mut Kinds::new(), i, true)
        .stands()
        .first()
        .copied()
}

/// Whether a place (feet at `y` on column `i`) is land past the band (where nobody may get
/// to). Swimming out into open water beyond the band is allowed: its coasts there are too high
/// to climb out onto. Underground, the carved space is part of the way (only the mountain
/// over it is beyond).
fn beyond(s: &Shaped, i: usize, y: i32) -> bool {
    s.strip.v[i] > s.band_start.v[i] + BAND_WIDTH
        && s.water.v[i] == NO_WATER
        && s.caves.at(i).is_none_or(|c| y > c.top)
}

/// A way a player walks: feet positions `(x, y, z)`.
pub type Way = Vec<(i32, i32, i32)>;

/// The way to the first land column beyond the barrier band a player could reach from
/// `start` (feet positions `(x, y, z)`, from the start), if any, and how many columns they
/// could reach. With `barriers` false, barrier blocks are walked through (to check what the
/// land and the trees hold by themselves).
pub fn escape(
    t: &Terrain,
    world: &World,
    start: (i32, i32),
    barriers: bool,
) -> (Option<Way>, usize) {
    let s = t.shaped();
    let f = flood(s, world, start, barriers, |i, y| beyond(s, i, y), true);
    let way = f.stops.first().map(|&end| f.way(s, end));
    (way, f.count)
}

/// Whether a player could walk from `start` to some place on column `to`.
pub fn reaches(t: &Terrain, world: &World, start: (i32, i32), to: (i32, i32)) -> bool {
    way_to(t, world, start, to).is_some()
}

/// The way a player could walk from `start` to some place on column `to`, if any.
pub fn way_to(t: &Terrain, world: &World, start: (i32, i32), to: (i32, i32)) -> Option<Way> {
    let s = t.shaped();
    let target = s.surface.idx(to.0, to.1)?;
    let f = flood(s, world, start, true, |i, _| i == target, true);
    f.stops.first().map(|&end| f.way(s, end))
}

/// Every place (feet `(x, y, z)`) a player could walk to from `start` where `stop(i, feet)`
/// holds (the flood doesn't go on from there).
pub fn reached(
    t: &Terrain,
    world: &World,
    start: (i32, i32),
    stop: impl Fn(usize, i32) -> bool,
) -> Vec<(i32, i32, i32)> {
    let s = t.shaped();
    let f = flood(s, world, start, true, stop, false);
    f.stops
        .iter()
        .map(|&(i, k)| {
            let (x, z) = s.surface.xz(i);
            (x, f.stands[i][k], z)
        })
        .collect()
}

/// Places on the ground over carved space (on the mountain over a tunnel) that a player could
/// walk to from `start` (feet positions).
pub fn over_caves(t: &Terrain, world: &World, start: (i32, i32)) -> Vec<(i32, i32, i32)> {
    let s = t.shaped();
    let over = |i: usize, y: i32| s.caves.at(i).is_some_and(|c| y > c.top + 1);
    let f = flood(s, world, start, true, over, false);
    f.stops
        .iter()
        .map(|&(i, k)| {
            let (x, z) = s.surface.xz(i);
            (x, f.stands[i][k], z)
        })
        .collect()
}

/// Where a player inside carved space (underground, from `start`) could step out of it:
/// every place to stand outside the carved air reached directly from inside, as feet
/// positions `(x, y, z)`. For an enclosed underground area these are only at its mouths.
pub fn cave_exits(t: &Terrain, world: &World, start: (i32, i32)) -> Vec<(i32, i32, i32)> {
    let s = t.shaped();
    let outside = |i: usize, y: i32| !s.caves.at(i).is_some_and(|c| y > c.floor && y <= c.top);
    let f = flood(s, world, start, true, outside, false);
    f.stops
        .iter()
        .map(|&(i, k)| {
            let (x, z) = s.surface.xz(i);
            (x, f.stands[i][k], z)
        })
        .collect()
}

/// The barrier fallback, on the painted world: every dry column past the ring for its edge
/// that a player could still reach from `start` gets invisible barriers from the ground to
/// above anything a player stands on next to it. Returns how many columns it sealed.
pub fn seal(s: &Shaped, world: &mut World, start: (i32, i32)) -> Result<usize, WorldError> {
    let ring = |i: usize, y: i32| -> bool {
        let e: Edge = edge_of(&s.edges.v[i]);
        let cave = s.caves.at(i);
        if cave.is_some_and(|c| y <= c.top) {
            return false;
        }
        // Over road inside a mountain (on the mountain, not in its tunnel): past its foot.
        let over_tunnel = s.mountain.v[i] && (cave.is_some() || s.strip.v[i] >= 1.0);
        (s.strip.v[i] >= s.band_start.v[i] + SEAL_RING[e.index()] || over_tunnel)
            && s.water.v[i] == NO_WATER
    };
    let f = flood(s, world, start, true, ring, false);
    let g = &s.surface;
    let barrier = world.block_str("barrier")?;
    let mut kinds = Kinds::new();
    let mut cols: Vec<usize> = f.stops.iter().map(|&(i, _)| i).collect();
    cols.sort_unstable();
    cols.dedup();
    for &i in &cols {
        let (x, z) = g.xz(i);
        let mut top = f.high[i];
        for dz in -1..=1 {
            for dx in -1..=1 {
                if let Some(j) = g.idx(x + dx, z + dz) {
                    top = top.max(f.high[j]);
                }
            }
        }
        for y in g.v[i] + 1..=top + SEAL_HEADROOM {
            let p = BlockPos::new(x, y, z);
            let (sol, wat, _) = kinds.of(world, world.get_block(p));
            if !sol && !wat {
                world.set_block(p, barrier)?;
            }
        }
    }
    Ok(cols.len())
}
