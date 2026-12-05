//! Villages' streets and lanes, laid on the finished ground like roads (docs/TERRAIN.md, "Streets").
//!
//! They come last, when the buildings stand and their doors are dug free ([`super::dig`]): a lane has to
//! end at a door as it is. Each is graded along the ground under it ([`super::profile::grade`], the slope
//! rules of every road: a step at a time, a slab before it), from what it leaves at that one's level to the
//! ground at its other end. Its whole strip is levelled, paving and what is beside it, and the land
//! right next to it banked so that it doesn't stand up over it or fall away from it. What something
//! stands on stays as it is.

use std::collections::{BTreeMap, BTreeSet};

use super::shape::{NO_WATER, Shaped, WaterKind, smooth_line};
use crate::layout::{Placed, Thing};
use crate::structure::paving::{self, Paving};
use crate::world::Frame;

type Cell = (i32, i32);

/// How far beside a strip the land is banked, and the blocks it may stand over it or under it there per
/// block away.
const BANK: i32 = 4;

/// Lays the streets and lanes of every village of a settled layout.
pub fn lay(s: &mut Shaped, root: &Placed<'_>) {
    let mut nodes = Vec::new();
    crate::roads::every_node(root, &mut nodes);
    let visible = root.walk();
    for p in &nodes {
        if let Thing::Paving(pv) = &p.thing
            && pv.is_village()
        {
            village(s, p, pv, &nodes, &visible);
        }
    }
}

/// The ground at a column, or the water over it.
fn top(s: &Shaped, (x, z): Cell) -> Option<i32> {
    let i = s.surface.idx(x, z)?;
    Some(s.surface.v[i].max(s.water.v[i]))
}

/// Whether a street may be laid over a column: not over another road, a bridge, a barrier or carved space.
fn free(s: &Shaped, i: usize) -> bool {
    s.road.v[i] != 1
        && s.deck.v[i] == NO_WATER
        && s.barrier.v[i] == NO_WATER
        && s.posts.v[i] == NO_WATER
        && s.caves.at(i).is_none()
}

fn village(
    s: &mut Shaped,
    p: &Placed<'_>,
    pv: &Paving,
    nodes: &[&Placed<'_>],
    visible: &[&Placed<'_>],
) {
    let frame = Frame::new(p.min, p.turn, pv.size);
    let world = |c: &Cell| frame.column(c.0, c.1);
    let paved: BTreeMap<Cell, (usize, usize)> = paving::paved(&pv.lines)
        .into_iter()
        .map(|(c, at)| (world(&c), at))
        .collect();
    let lines: Vec<Vec<Cell>> = pv
        .lines
        .iter()
        .map(|l| l.points.iter().map(world).collect())
        .collect();
    // What stands on a street (a gate) stands at a level of its own by now.
    let gate = |c: Cell| {
        nodes.iter().find_map(|n| {
            let m = n.max();
            let over = (n.min.x..=m.x).contains(&c.0) && (n.min.z..=m.z).contains(&c.1);
            (over && n.thing.is_leaf()).then_some(n)?;
            s.sites.get(&n.path).map(|g| g.floor_y - 1)
        })
    };
    let mut levels: Vec<Vec<i32>> = Vec::new();
    for (l, (line, points)) in pv.lines.iter().zip(&lines).enumerate() {
        let n = points.len();
        let Some(ground) = points
            .iter()
            .map(|&c| top(s, c).map(|y| y as f32))
            .collect::<Option<Vec<f32>>>()
        else {
            levels.push(Vec::new());
            continue;
        };
        let mut wish = smooth_line(&ground, 2);
        let mut fixed = vec![false; n];
        let mut fix = |k: usize, y: i32| {
            fixed[k] = true;
            wish[k] = y as f32;
        };
        // In front of a door it is the ground as it is.
        let own = n - line.at_door.min(n);
        for (k, &g) in ground.iter().enumerate().skip(own) {
            fix(k, g as i32);
        }
        fix(n - 1, ground[n - 1] as i32);
        // Where it starts: level with the road it leaves.
        let beside = [(1, 0), (0, 1), (-1, 0), (0, -1)];
        let from = |(x, z): Cell| {
            beside.iter().find_map(|(dx, dz)| {
                let c = (x + dx, z + dz);
                if let Some(&(q, k)) = paved.get(&c).filter(|at| at.0 < l) {
                    return levels[q].get(k).map(|h: &i32| h.div_euclid(2));
                }
                let i = s.surface.idx(c.0, c.1)?;
                (s.road.v[i] == 1).then(|| s.surface.v[i])
            })
        };
        fix(0, from(points[0]).unwrap_or(ground[0] as i32));
        for (k, &c) in points[..own].iter().enumerate() {
            if let Some(y) = gate(c) {
                fix(k, y);
            }
        }
        levels.push(super::profile::grade(&wish, &fixed));
    }

    // The strips: the paving, and what is beside it.
    let free_bed: BTreeSet<Cell> = pv.bed.iter().map(world).collect();
    let mut seen: BTreeSet<Cell> = paved.keys().copied().collect();
    let strip = paving::rings(
        paved.keys().copied(),
        |c| {
            let (l, k) = paved[&c];
            pv.lines[l].width[k].beside()
        },
        |_, q| free_bed.contains(&q) && seen.insert(q),
    );
    // (A village that isn't there yet, in a case of a reactive `{% if %}`: what stands in its place stays.)
    let cluster = &p.inst.path.0;
    let others: Vec<&&Placed<'_>> = visible
        .iter()
        .filter(|n| n.thing.is_leaf() && !n.path.0.starts_with(cluster))
        .collect();
    let taken = |(x, z): Cell| {
        others.iter().any(|n| {
            let m = n.max();
            (n.min.x..=m.x).contains(&x) && (n.min.z..=m.z).contains(&z)
        })
    };
    let mut laid: BTreeMap<Cell, i32> = BTreeMap::new();
    for (c, from, out) in strip {
        let (l, k) = paved[&from];
        let Some(&half) = levels[l].get(k) else {
            continue;
        };
        let Some(i) = s.surface.idx(c.0, c.1).filter(|&i| free(s, i) && !taken(c)) else {
            continue;
        };
        // (Over water it is a dam.)
        let y = half.div_euclid(2).max(s.water.v[i]);
        s.surface.v[i] = y;
        s.water.v[i] = NO_WATER;
        s.water_kind.v[i] = WaterKind::None;
        if half % 2 != 0 {
            s.half_steps.insert(c);
        }
        if out == 0 {
            s.road.v[i] = 1;
            s.slab.v[i] = half % 2 != 0;
        }
        laid.insert(c, y);
    }
    bank(s, &laid);
    for (points, levels) in lines.iter().zip(levels) {
        let at = points.iter().zip(levels);
        s.streets.push(at.map(|(&(x, z), h)| (x, z, h)).collect());
    }
}

/// Banks the land beside what was `laid`: a block up or down per block away at most.
fn bank(s: &mut Shaped, laid: &BTreeMap<Cell, i32>) {
    let mut caps: BTreeMap<Cell, (i32, i32)> = BTreeMap::new();
    for (&(x, z), &y) in laid {
        for dz in -BANK..=BANK {
            for dx in -BANK..=BANK {
                let c = (x + dx, z + dz);
                let d = dx.abs().max(dz.abs());
                if laid.contains_key(&c) {
                    continue;
                }
                let e = caps.entry(c).or_insert((i32::MIN, i32::MAX));
                e.0 = e.0.max(y - d);
                e.1 = e.1.min(y + d);
            }
        }
    }
    for ((x, z), (lo, hi)) in caps {
        let Some(i) = s.surface.idx(x, z) else {
            continue;
        };
        if s.occupied.v[i] || !free(s, i) || s.water.v[i] != NO_WATER {
            continue;
        }
        // (Never down to water beside it, and where two strips disagree, as it was.)
        if lo <= hi {
            let y = s.surface.v[i].clamp(lo, hi);
            let wet = s.surface.neighbours(i).any(|j| s.water.v[j] > y);
            if !wet {
                s.surface.v[i] = y;
            }
        }
    }
}
