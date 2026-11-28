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
/// block per column ([`NO_WATER`] for none), its kind, and the top of a fall into it ([`falls`]).
pub fn fill(
    hi: &mut Grid<i32>,
    plan: &Grid<i32>,
    plan_kind: &Grid<WaterKind>,
    road: &Grid<u8>,
    deck: &Grid<i32>,
    wild: &Grid<bool>,
) -> (Grid<i32>, Grid<WaterKind>, Grid<i32>) {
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
    // Banks. A river's lower pool beside a higher one isn't banked up: the water falls into it
    // (below).
    let river = |k: WaterKind| k == WaterKind::River;
    for i in 0..n {
        let l = water.v[i];
        if l == NO_WATER {
            continue;
        }
        for j in hi.neighbours(i).collect::<Vec<_>>() {
            let falls = river(kind.v[i]) && river(kind.v[j]) && water.v[j] != NO_WATER;
            if hi.v[j] < l && (water.v[j] == NO_WATER || water.v[j] < l) && !falls {
                hi.v[j] = l;
                if water.v[j] != NO_WATER && water.v[j] <= l {
                    water.v[j] = NO_WATER;
                    kind.v[j] = WaterKind::None;
                }
            }
        }
    }
    let fall = falls(hi, &mut water, &mut kind);
    // Coasts of the scenery: nobody climbs out of the sea beyond the edge. (Rivers and lakes
    // keep natural banks there; the barrier fallback seals what a swimmer could reach.)
    for i in 0..n {
        if water.v[i] != NO_WATER || !wild.v[i] {
            continue;
        }
        let top = hi
            .neighbours(i)
            .filter(|&j| water.v[j] != NO_WATER && kind.v[j] == WaterKind::Sea)
            .map(|j| water.v[j])
            .max();
        if let Some(l) = top {
            hi.v[i] = hi.v[i].max(l + 2);
        }
    }
    (water, kind, fall)
}

/// Where a river steps down, the water falls: each column of the lower pool beside a higher
/// one gets a column of falling water (`level=8`) from its surface up to the higher pool's,
/// with flowing water (`level=1`) on top, the lip. That is exactly what the game computes
/// there (docs/research/minecraft-tech.md section 11), so no block update ever changes it:
///
/// - a lip has one source beside it (the higher pool) and water under it, so it neither
///   spreads sideways nor becomes a source;
/// - falling water stands on water, so it never spreads sideways;
/// - the one block of the fall just above the lower pool stands on a source, so it must not
///   have two sources beside it (it would become one): the higher pools' beds beside it are
///   raised to it, and a column of a one-block step may have only one higher neighbour.
///
/// Where that can't hold, the lower column is banked up instead (a ledge). Returns the top of
/// the fall per column ([`NO_WATER`] for none).
fn falls(hi: &mut Grid<i32>, water: &mut Grid<i32>, kind: &mut Grid<WaterKind>) -> Grid<i32> {
    let n = hi.v.len();
    let mut fall = hi.like(NO_WATER);
    // Banking a column can take away the higher pool of another: a few rounds settle it.
    for _ in 0..8 {
        let mut changed = false;
        for j in 0..n {
            fall.v[j] = NO_WATER;
            let wl = water.v[j];
            if wl == NO_WATER || kind.v[j] != WaterKind::River {
                continue;
            }
            let higher: Vec<usize> = hi
                .neighbours(j)
                .filter(|&i| water.v[i] != NO_WATER && water.v[i] > wl)
                .collect();
            if higher.is_empty() {
                continue;
            }
            let top = higher.iter().map(|&i| water.v[i]).max().unwrap_or(wl);
            let ones = higher.iter().filter(|&&i| water.v[i] == wl + 1).count();
            if ones >= 2 || higher.iter().any(|&i| kind.v[i] != WaterKind::River) {
                hi.v[j] = top;
                water.v[j] = NO_WATER;
                kind.v[j] = WaterKind::None;
                changed = true;
                continue;
            }
            for &i in &higher {
                if water.v[i] >= wl + 2 && hi.v[i] < wl + 1 {
                    hi.v[i] = wl + 1;
                }
            }
            fall.v[j] = top;
        }
        if !changed {
            break;
        }
    }
    fall
}

/// Whether every water column is still water: its four neighbours hold water at least as high
/// (a pool, or a fall's water above its pool), or ground at least that high. (The block below
/// is the column's own ground or water.) The falls themselves are checked block by block on
/// the world (`tests::water_is_a_fixed_point`).
pub fn is_stable(hi: &Grid<i32>, water: &Grid<i32>, fall: &Grid<i32>) -> Result<(), String> {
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
            let ok = hi.v[j] >= l
                || (water.v[j] != NO_WATER && water.v[j] >= l)
                || (fall.v[j] != NO_WATER && fall.v[j] >= l);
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
        let (water, _, fall) = fill(&mut hi, &plan, &kind, &road, &deck, &wild);
        assert_eq!(water.at(6, 5), 64);
        assert_eq!(hi.at(4, 5), 64, "the gap was banked up");
        assert_eq!(hi.at(10, 5), 64, "the lower pool's first row is a ledge");
        assert_eq!(water.at(10, 5), NO_WATER);
        assert_eq!(water.at(12, 5), 62);
        is_stable(&hi, &water, &fall).unwrap();
    }

    #[test]
    fn a_river_falls_from_pool_to_pool() {
        // A river channel at 60 with ground at 70 around: a pool at 66 upstream, 63 below it.
        let mut hi = Grid::new(0, 0, 12, 20, 70);
        let mut plan = hi.like(NO_WATER);
        let mut kind = hi.like(WaterKind::None);
        for z in 3..17 {
            for x in 4..8 {
                hi.set(x, z, 60);
                plan.set(x, z, if z < 10 { 66 } else { 63 });
                kind.set(x, z, WaterKind::River);
            }
        }
        let road = hi.like(0u8);
        let deck = hi.like(NO_WATER);
        let wild = hi.like(false);
        let (water, _, fall) = fill(&mut hi, &plan, &kind, &road, &deck, &wild);
        for x in 4..8 {
            assert_eq!(water.at(x, 10), 63, "the lower pool reaches the step");
            assert_eq!(fall.at(x, 10), 66, "water falls from the upper pool");
            assert_eq!(
                hi.at(x, 9),
                64,
                "the upper bed at the step is raised above the pool"
            );
            assert_eq!(fall.at(x, 11), NO_WATER);
        }
        is_stable(&hi, &water, &fall).unwrap();
    }
}
