//! Buildings dig into slopes (terrain v6, docs/TERRAIN.md "Ground contact").
//!
//! A building settles at the median of the ground under its walls
//! (`layout::building::settle`), so on a slope its uphill side stands below the ground. The
//! terrain is cut back there: under the walls and over a margin of one to three blocks round
//! them (rounded, noisy) the ground is at most the floor slab's level, so walls, windows and
//! doors stand clear; beyond the margin the cut rises again one block per block (a short
//! bank, painted as rock where it is steep). Each outside door on the ground floor gets a
//! path cut down to it through any bank in front of it, three wide, climbing a block in two.
//! The natural ground (`Shaped::natural`) is left as it was.

use super::grid::Grid;
use super::noise;
use super::shape::{NO_WATER, Shaped};
use crate::layout::{Placed, Thing};
use crate::structure::plan::{Foundation, Plan};

/// How far beyond the cut margin a bank may reach (bounds the work per building).
const BANK_REACH: i32 = 12;
/// How far out from a door its path is cut.
const PATH_REACH: i32 = 14;

/// One building to dig in: its wall columns, its doors (cell and way out, world x/z) and the
/// y of its floor slab.
struct Dig {
    cells: Vec<(i32, i32)>,
    doors: Vec<((i32, i32), (i32, i32))>,
    slab: i32,
}

/// Cuts the ground round every building of a settled layout (not on stilts, not underground).
pub fn dig_in(s: &mut Shaped, root: &Placed<'_>) {
    let mut digs = Vec::new();
    collect(root, &mut digs);
    for d in &digs {
        cut(s, d);
    }
}

fn collect(p: &Placed<'_>, out: &mut Vec<Dig>) {
    if let Thing::Shell(plan) = &p.thing {
        if plan.foundation != Foundation::Stilts {
            out.push(of(p, plan));
        }
        return;
    }
    // (A reactive `{% if %}`'s hidden cases too: the ground is cut once, for whichever case
    // shows.)
    for c in p.children.iter().chain(p.cases.iter().flatten()) {
        collect(c, out);
    }
}

fn of(p: &Placed<'_>, plan: &Plan) -> Dig {
    let (w0, d0) = plan.size;
    let at = |x: i32, z: i32| {
        let (cx, cz) = p.turn.cell(x, z, w0, d0);
        (p.min.x + cx, p.min.z + cz)
    };
    let mut cells = Vec::new();
    let mut doors = Vec::new();
    for b in plan.bodies() {
        cells.extend(
            b.body
                .cells()
                .filter(|&(x, z)| b.in_body(x, z))
                .map(|(x, z)| at(x, z)),
        );
        if let Some(fp) = b.floors.get(b.cellars) {
            for dr in fp.doors.iter().filter(|d| d.exterior) {
                let (dx, dz) = dr.dir.step();
                let here = at(dr.x, dr.z);
                let out = at(dr.x + dx, dr.z + dz);
                doors.push((here, (out.0 - here.0, out.1 - here.1)));
            }
        }
    }
    // The slab is one under where the building stands (`p.min.y + 1`).
    Dig {
        cells,
        doors,
        slab: p.min.y,
    }
}

/// Whether the terrain may lower a column (not the road, water, a bridge, a barrier or
/// carved space).
fn cuttable(s: &Shaped, i: usize) -> bool {
    s.road.v[i] != 1
        && s.water.v[i] == NO_WATER
        && s.deck.v[i] == NO_WATER
        && s.barrier.v[i] == NO_WATER
        && s.posts.v[i] == NO_WATER
        && s.caves.at(i).is_none()
}

fn cut(s: &mut Shaped, d: &Dig) {
    if d.cells.is_empty() {
        return;
    }
    // Underground (on a carved floor): nothing to dig.
    if d.cells
        .iter()
        .any(|&(x, z)| s.surface.idx(x, z).is_some_and(|i| s.caves.at(i).is_some()))
    {
        return;
    }
    let (x0, x1) = minmax(d.cells.iter().map(|c| c.0));
    let (z0, z1) = minmax(d.cells.iter().map(|c| c.1));
    let r = 3 + BANK_REACH;
    // Distance from the walls, over the box round them.
    let (w, dd) = (
        (x1 - x0 + 1 + 2 * r) as usize,
        (z1 - z0 + 1 + 2 * r) as usize,
    );
    let mut inside = Grid::new(x0 - r, z0 - r, w, dd, false);
    for &(x, z) in &d.cells {
        inside.set(x, z, true);
    }
    let dist = super::grid::distance(&inside);
    let key = noise::sub(s.seed, "dig");
    let mut caps: Vec<(i32, i32, i32)> = Vec::new();
    for (j, &dv) in dist.v.iter().enumerate() {
        let (x, z) = dist.xz(j);
        // A margin of one to three blocks, varying round the building.
        let margin = 2.0 + 1.0 * noise::fbm(key, x as f32, z as f32, 7.0, 2);
        let cap = if dv <= margin {
            d.slab
        } else {
            d.slab + (dv - margin).round() as i32
        };
        caps.push((x, z, cap));
    }
    // A path down to each door through the bank in front of it.
    for &((dx0, dz0), (ox, oz)) in &d.doors {
        for t in 1..=PATH_REACH {
            for side in -1..=1 {
                let (x, z) = (dx0 + ox * t - oz * side, dz0 + oz * t + ox * side);
                caps.push((x, z, d.slab + (t - 1) / 2));
            }
        }
    }
    for (x, z, cap) in caps {
        let Some(i) = s.surface.idx(x, z) else {
            continue;
        };
        if s.surface.v[i] > cap && cuttable(s, i) {
            s.surface.v[i] = cap;
        }
    }
}

fn minmax(it: impl Iterator<Item = i32>) -> (i32, i32) {
    it.fold((i32::MAX, i32::MIN), |(a, b), v| (a.min(v), b.max(v)))
}
