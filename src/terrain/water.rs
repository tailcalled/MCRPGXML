//! Water that stays put.
//!
//! Minecraft water only moves when a block update reaches it (docs/research/minecraft-tech.md
//! §11), so water written straight into chunks stays as written until something nearby
//! changes; then any source next to air spills. The rule here is the research note's "still
//! water": **all water is sources, and every water block's four neighbours and the block below
//! are water or solid**. Then no update can ever change anything.
//!
//! 1. Every column planned as water (sea, lake, marsh pool, river) whose ground is below the
//!    plan's level holds water up to it.
//! 2. The sea floods every low column connected to it (an inlet, a drowned valley).
//! 3. Banks: where a water column borders a column whose ground is lower and which holds no
//!    water as high (dry land below the level, or a lower body: a river step, a marsh pool
//!    beside the sea), that neighbour's ground is raised to the level. A river's steps become
//!    rock ledges (weirs) this way. Raising ground only ever removes water, so one pass in a
//!    fixed order settles everything.
//! 4. The world's rim is raised so no water touches the end of the written world, and the
//!    coasts of the scenery (beyond `wild`) are made too high to climb out of the water onto,
//!    so nobody swims round the edge. (Invisible barriers can't stand in water: barrier
//!    blocks can't be waterlogged, so they would leave a seam in the surface.)

use super::features::SEA_LEVEL;
use super::grid::Grid;
use super::noise;
use super::shape::{NO_WATER, WaterKind};

/// Columns from the world's edge that form its rim.
const RIM: i32 = 4;

/// Fills water into the shaped ground (raising banks where needed). Returns the top water
/// block per column ([`NO_WATER`] for none) and its kind.
pub fn fill(
    hi: &mut Grid<i32>,
    plan: &Grid<i32>,
    plan_kind: &Grid<WaterKind>,
    road: &Grid<u8>,
    deck: &Grid<i32>,
    wild: &Grid<bool>,
) -> (Grid<i32>, Grid<WaterKind>) {
    // Road columns stay dry, except under a bridge.
    let dry = |i: usize| road.v[i] == 1 && deck.v[i] == NO_WATER;
    let n = hi.v.len();
    let (w, d) = (hi.w, hi.d);
    // The rim: no water may touch the end of the written world.
    let k_rim = noise::sub(u64::from(hi.w as u32) ^ 0x5249_4d00, "rim");
    for i in 0..n {
        let (x, z) = (i % w, i / w);
        let edge = x.min(z).min(w - 1 - x).min(d - 1 - z) as i32;
        if edge < RIM {
            let (wx, wz) = hi.xz(i);
            let bump = (noise::fbm(k_rim, wx as f32, wz as f32, 12.0, 2) * 4.0).round() as i32;
            hi.v[i] = hi.v[i].max(SEA_LEVEL + 10 + bump + 2 * (RIM - edge));
        }
    }
    let mut water = hi.like(NO_WATER);
    let mut kind = hi.like(WaterKind::None);
    for i in 0..n {
        if plan.v[i] != NO_WATER && hi.v[i] < plan.v[i] && !dry(i) {
            water.v[i] = plan.v[i];
            kind.v[i] = plan_kind.v[i];
        }
    }
    // The sea floods low land connected to it (a breadth-first fill; each column once).
    let mut queue: std::collections::VecDeque<usize> =
        (0..n).filter(|&i| kind.v[i] == WaterKind::Sea).collect();
    let mut guard = 0usize;
    while let Some(i) = queue.pop_front() {
        guard += 1;
        if guard > 4 * n {
            break;
        }
        for j in hi.neighbours(i).collect::<Vec<_>>() {
            if water.v[j] == NO_WATER && hi.v[j] < SEA_LEVEL && !dry(j) {
                water.v[j] = SEA_LEVEL;
                kind.v[j] = WaterKind::Sea;
                queue.push_back(j);
            }
        }
    }
    // Banks.
    for i in 0..n {
        let l = water.v[i];
        if l == NO_WATER {
            continue;
        }
        for j in hi.neighbours(i).collect::<Vec<_>>() {
            if hi.v[j] < l && (water.v[j] == NO_WATER || water.v[j] < l) {
                hi.v[j] = l;
                if water.v[j] != NO_WATER && water.v[j] <= l {
                    water.v[j] = NO_WATER;
                    kind.v[j] = WaterKind::None;
                }
            }
        }
    }
    // Coasts of the scenery: nobody climbs out of the water beyond the edge.
    for i in 0..n {
        if water.v[i] != NO_WATER || !wild.v[i] {
            continue;
        }
        let top = hi
            .neighbours(i)
            .filter(|&j| water.v[j] != NO_WATER)
            .map(|j| water.v[j])
            .max();
        if let Some(l) = top {
            hi.v[i] = hi.v[i].max(l + 2);
        }
    }
    (water, kind)
}

/// Whether every water column is still water: its four neighbours hold water at least as high,
/// or ground at least that high. (The block below is the column's own ground or water.)
pub fn is_stable(hi: &Grid<i32>, water: &Grid<i32>) -> Result<(), String> {
    for i in 0..hi.v.len() {
        let l = water.v[i];
        if l == NO_WATER {
            continue;
        }
        if hi.v[i] >= l {
            return Err(format!(
                "column {:?}: water at {l} inside the ground",
                hi.xz(i)
            ));
        }
        let (x, z) = (i % hi.w, i / hi.w);
        if x == 0 || z == 0 || x + 1 == hi.w || z + 1 == hi.d {
            return Err(format!("column {:?}: water at the world's edge", hi.xz(i)));
        }
        for j in hi.neighbours(i) {
            let ok = hi.v[j] >= l || (water.v[j] != NO_WATER && water.v[j] >= l);
            if !ok {
                return Err(format!(
                    "column {:?}: water at {l} spills into {:?} (ground {}, water {})",
                    hi.xz(i),
                    hi.xz(j),
                    hi.v[j],
                    water.v[j]
                ));
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn banks_hold_a_lake_and_steps_become_ledges() {
        // A trough at 60 with ground at 70 around; a lake planned at 64 on its west half and
        // a lower pool at 62 on its east half.
        let mut hi = Grid::new(0, 0, 20, 12, 70);
        let mut plan = hi.like(NO_WATER);
        let mut kind = hi.like(WaterKind::None);
        for z in 4..8 {
            for x in 5..15 {
                hi.set(x, z, 60);
                plan.set(x, z, if x < 10 { 64 } else { 62 });
                kind.set(x, z, WaterKind::Lake);
            }
        }
        // A gap in the west bank, lower than the lake.
        hi.set(4, 5, 61);
        let road = hi.like(0u8);
        let deck = hi.like(NO_WATER);
        let wild = hi.like(false);
        let (water, _) = fill(&mut hi, &plan, &kind, &road, &deck, &wild);
        assert_eq!(water.at(6, 5), 64);
        assert_eq!(hi.at(4, 5), 64, "the gap was banked up");
        assert_eq!(hi.at(10, 5), 64, "the lower pool's first row is a ledge");
        assert_eq!(water.at(10, 5), NO_WATER);
        assert_eq!(water.at(12, 5), 62);
        is_stable(&hi, &water).unwrap();
    }
}
