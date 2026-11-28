//! A rough walker for checking barriers: where could a player get to from the spawn, moving
//! between columns, jumping one block up, falling any distance, and swimming?
//!
//! It errs on the generous side (reaching more than a real player could), so a "no escape"
//! result is trustworthy: water counts as standing on its surface, plants, signs, carpets and
//! lily pads are walked through, and only solid blocks stacked right on the ground (a forest
//! wall, a tree trunk, a rock) raise a column.

use std::collections::VecDeque;

use crate::world::{BlockPos, World};

use super::Terrain;
use super::shape::{BAND_WIDTH, NO_WATER};

/// Whether a block stops a player (counts toward a column's height).
fn solid(id: &str) -> bool {
    let id = id.trim_start_matches("minecraft:");
    !(id == "air"
        || id == "water"
        || id == "lily_pad"
        || id == "vine"
        || id == "short_grass"
        || id == "tall_grass"
        || id == "fern"
        || id == "large_fern"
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

/// The y a player's feet are at on a column: on the ground and anything solid stacked on it,
/// or on the water's surface.
fn feet(t: &Terrain, world: &World, x: i32, z: i32) -> Option<i32> {
    let s = t.shaped();
    let i = s.surface.idx(x, z)?;
    if s.water.v[i] != NO_WATER && s.deck.v[i] == NO_WATER {
        return Some(s.water.v[i] + 1);
    }
    let mut y = if s.deck.v[i] != NO_WATER {
        s.deck.v[i] + 1
    } else {
        s.surface.v[i] + 1
    };
    for _ in 0..32 {
        let b = world.block_state(world.get_block(BlockPos::new(x, y, z)));
        if !solid(b.id()) {
            break;
        }
        y += 1;
    }
    Some(y)
}

/// [`feet`], for tests that print a map.
pub fn feet_at(t: &Terrain, world: &World, x: i32, z: i32) -> Option<i32> {
    feet(t, world, x, z)
}

/// The first land column beyond the barrier band a player could reach from `start`, if any,
/// and how many columns they could reach. (Swimming out into open water beyond the band is
/// allowed: its coasts there are too high to climb out onto.)
pub fn escape(t: &Terrain, world: &World, start: (i32, i32)) -> (Option<(i32, i32)>, usize) {
    let s = t.shaped();
    let g = &s.surface;
    let n = g.v.len();
    let Some(i0) = g.idx(start.0, start.1) else {
        return (None, 0);
    };
    let height: Vec<Option<i32>> = (0..n)
        .map(|i| {
            let (x, z) = g.xz(i);
            feet(t, world, x, z)
        })
        .collect();
    let mut seen = vec![false; n];
    let mut queue = VecDeque::from([i0]);
    seen[i0] = true;
    let mut count = 0;
    while let Some(i) = queue.pop_front() {
        count += 1;
        // Swimming out into the sea is fine (it leads nowhere); landing beyond the band isn't.
        if s.strip.v[i] > s.band_start.v[i] + BAND_WIDTH && s.water.v[i] == NO_WATER {
            return (Some(g.xz(i)), count);
        }
        let Some(h) = height[i] else { continue };
        for j in g.neighbours(i) {
            if seen[j] {
                continue;
            }
            if let Some(hj) = height[j]
                && hj <= h + 1
            {
                seen[j] = true;
                queue.push_back(j);
            }
        }
    }
    (None, count)
}
