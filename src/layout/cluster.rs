//! The `cluster` layout (`<area layout="cluster">`, the standard `<village>`): its first child
//! (the square) in the middle, the others packed around it biggest first, each turned to face
//! the square, with generated streets from every door to the square and one out of the
//! village's front (towards the road it sits beside, once its parent turns it).
//!
//! Placement: candidate places in order of distance from the square, the first few that fit
//! (with [`GAP`] free blocks around buildings, so streets can pass) are scored with seeded
//! jitter, so villages aren't grids. Streets: a cheapest path (fewer turns, away from walls,
//! along streets already laid) from each building's door to the network, nearest buildings
//! first, so the streets grow as a tree; then one from the network to the front edge (the
//! entrance, where `at="road_entry"`/`"road_exit"` things like a gate stand). An enclosure
//! (`walls="palisade"`) rings everything with a gap at the entrance. Every search is capped.

use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet, BinaryHeap};
use std::rc::Rc;

use super::pack::Occupancy;
use super::spots::{self, Point, Spot};
use super::{Item, Kid, Measurer, Size3, Thing, marks};
use crate::expand::Instance;
use crate::structure::Dir;
use crate::structure::paving::{Enclosure, Paving};
use crate::structure::plan::Plan;
use crate::syntax::diag::Diagnostic;
use crate::world::Turn;

/// Free blocks around a building (room for a street).
pub const GAP: i32 = 2;
/// Free blocks around small things (props, entities).
pub const SMALL_GAP: i32 = 1;
/// Valid places scored per thing (the rest are farther from the square).
const CANDIDATES: usize = 10;
/// Largest grid side.
const MAX_SIDE: i32 = 400;
/// Margin between the outermost thing and the enclosure.
const MARGIN: i32 = 2;

/// The spots a cluster offers: its middle (the square), and its entrance.
pub const CLUSTER: [Spot; 4] = [
    spots::spot("center", false, true, true),
    spots::spot("edge", true, false, true),
    spots::spot("road_entry", true, true, true),
    spots::spot("road_exit", true, true, true),
];

/// Lays out a cluster's children.
pub(super) fn cluster<'t>(
    m: &mut Measurer<'_>,
    inst: &'t Instance,
    items: Vec<Item<'t>>,
) -> Item<'t> {
    let (items, at_marks) = marks::split(m, inst, items, &CLUSTER, None);
    let mut gates: Vec<Item<'t>> = Vec::new();
    let mut rest: Vec<Item<'t>> = Vec::new();
    for it in items {
        match m.placement(&it, "at").as_deref() {
            Some("road_entry" | "road_exit") => gates.push(it),
            _ => rest.push(it),
        }
    }
    let enclosure = m
        .attrs
        .text(inst, "walls")
        .map(|w| match Enclosure::parse(&w) {
            Some(e) => e,
            None => {
                m.warn_once(
                    Diagnostic::warning(
                        inst.span,
                        format!("`walls=\"{w}\"` isn't an enclosure; the village is left open"),
                    )
                    .note(format!(
                        "`walls` is one of {}",
                        spots::list(Enclosure::NAMES)
                    )),
                );
                Enclosure::None
            }
        })
        .unwrap_or(Enclosure::None);
    let rng = m.rng.fork_path(inst.path.segments()).fork("cluster");

    // The grid: room for everything several times over.
    let area: i64 = rest
        .iter()
        .chain(&gates)
        .map(|i| i64::from(i.size.w + 2 * GAP) * i64::from(i.size.d + 2 * GAP))
        .sum();
    let widest = rest
        .iter()
        .map(|i| i.size.w.max(i.size.d))
        .max()
        .unwrap_or(1);
    let side = ((((area * 3) as f64).sqrt().ceil() as i32) + 2 * widest + 16).min(MAX_SIDE);
    let mut occ = Occupancy::new(side, side);
    let mut kids: Vec<Kid<'t>> = Vec::new();
    let mut is_building: Vec<bool> = Vec::new();
    let mut rest = rest.into_iter();
    // The square in the middle.
    let (scx2, scz2, square_rect) = match rest.next() {
        Some(sq) => {
            let t = m.facing(&sq, Turn::NONE);
            let sq = sq.turned(t);
            let (x, z) = (side / 2 - sq.size.w / 2, side / 2 - sq.size.d / 2);
            occ.mark(x, z, sq.size.w, sq.size.d);
            let rect = (x, z, sq.size.w, sq.size.d);
            kids.push(Kid {
                dx: x,
                dy: 0,
                dz: z,
                item: sq,
            });
            is_building.push(false);
            (2 * x + rect.2, 2 * z + rect.3, Some(rect))
        }
        None => (side, side, None),
    };
    // The others, biggest first (source order among equals).
    let mut others: Vec<(usize, Item<'t>)> = rest.enumerate().collect();
    others.sort_by_key(|(i, it)| (Reverse(it.size.w * it.size.d), *i));
    // Candidate corners in order of distance from the square's middle.
    let mut order: Vec<(i64, i32, i32)> = Vec::with_capacity((side * side) as usize);
    for z in 0..side {
        for x in 0..side {
            let (vx, vz) = (i64::from(2 * x - scx2), i64::from(2 * z - scz2));
            order.push((vx * vx + vz * vz, x, z));
        }
    }
    order.sort_unstable();
    let mut misfits = Vec::new();
    for (_, item) in others {
        let building = has_shell(&item);
        let gap = if building { GAP } else { SMALL_GAP };
        let mut r = rng.fork_path(item.path.segments());
        let fixed = fixed_turn(m, &item);
        let mut found: Vec<(i64, i32, i32, Turn)> = Vec::new();
        for &(dist, x, z) in &order {
            for t in [Turn::NONE, Turn::CW, Turn::HALF, Turn::CCW] {
                let (w, d) = t.size(item.size.w, item.size.d);
                // Its middle, and the turn that faces the square from there.
                let (cx2, cz2) = (2 * x + w, 2 * z + d);
                let want = face_square(cx2 - scx2, cz2 - scz2);
                let want = fixed.unwrap_or(want);
                if t != want || !occ.fits(x, z, w, d, gap) {
                    continue;
                }
                found.push((dist, x, z, t));
            }
            if found.len() >= CANDIDATES {
                break;
            }
        }
        // Mostly the nearest, sometimes a little farther: hand-made, not a grid.
        let pick = found
            .iter()
            .enumerate()
            .map(|(k, &(dist, x, z, t))| {
                (
                    dist + r.below(1 + dist as u64 / 3 + 8) as i64 + k as i64,
                    x,
                    z,
                    t,
                )
            })
            .min();
        match pick {
            Some((_, x, z, t)) => {
                let item = item.turned(t);
                occ.mark(x, z, item.size.w, item.size.d);
                kids.push(Kid {
                    dx: x,
                    dy: 0,
                    dz: z,
                    item,
                });
                is_building.push(building);
            }
            None => misfits.push(item),
        }
    }
    if !misfits.is_empty() {
        m.diags.push(
            Diagnostic::error(
                inst.span,
                format!(
                    "{} thing(s) don't fit around this cluster's square",
                    misfits.len()
                ),
            )
            .note("a cluster grows up to 400 blocks across; split it into two areas"),
        );
    }

    // Streets: from every door to the network, nearest first.
    let mut taken = vec![false; (side * side) as usize];
    for k in &kids {
        for z in k.dz..k.dz + k.item.size.d {
            for x in k.dx..k.dx + k.item.size.w {
                if (0..side).contains(&x) && (0..side).contains(&z) {
                    taken[(z * side + x) as usize] = true;
                }
            }
        }
    }
    let mut net: BTreeSet<(i32, i32)> = BTreeSet::new();
    if let Some((x, z, w, d)) = square_rect {
        // The square's rim: streets join it anywhere.
        for zz in z - 1..=z + d {
            for xx in x - 1..=x + w {
                let rim = zz == z - 1 || zz == z + d || xx == x - 1 || xx == x + w;
                if rim && in_grid(side, xx, zz) && !taken[(zz * side + xx) as usize] {
                    net.insert((xx, zz));
                }
            }
        }
    }
    let mut doors: Vec<(i64, usize, (i32, i32))> = Vec::new();
    for (i, k) in kids.iter().enumerate() {
        if !is_building[i] {
            continue;
        }
        if let Some(t) = door_target(k) {
            let (vx, vz) = (i64::from(2 * t.0 - scx2), i64::from(2 * t.1 - scz2));
            doors.push((vx * vx + vz * vz, i, t));
        }
    }
    doors.sort();
    let mut streets: Vec<(i32, i32)> = Vec::new();
    let mut street_set: BTreeSet<(i32, i32)> = BTreeSet::new();
    for (_, _, target) in &doors {
        if net.is_empty() {
            net.insert(*target);
            continue;
        }
        if let Some(path) = cheapest(side, &taken, &street_set, &net, |c| c == *target) {
            for c in path {
                if street_set.insert(c) {
                    streets.push(c);
                }
                net.insert(c);
            }
        }
    }
    // The bounding box of everything, and the entrance street out of its front.
    let (mut x0, mut z0, mut x1, mut z1) = (i32::MAX, i32::MAX, i32::MIN, i32::MIN);
    for k in &kids {
        x0 = x0.min(k.dx);
        z0 = z0.min(k.dz);
        x1 = x1.max(k.dx + k.item.size.w - 1);
        z1 = z1.max(k.dz + k.item.size.d - 1);
    }
    for &(x, z) in &streets {
        x0 = x0.min(x);
        z0 = z0.min(z);
        x1 = x1.max(x);
        z1 = z1.max(z);
    }
    if kids.is_empty() {
        (x0, z0, x1, z1) = (side / 2, side / 2, side / 2, side / 2);
    }
    let gate_d = gates
        .iter()
        .map(|g| g.size.d.min(g.size.w))
        .max()
        .unwrap_or(1);
    let fz = (z0 - MARGIN - 1).max(0); // the frame's front row (the enclosure line)
    let mut entrance: Option<(i32, i32)> = None;
    if !net.is_empty() {
        let main = cheapest(side, &taken, &street_set, &net, |c| {
            c.1 == fz && c.0 > x0 && c.0 < x1
        });
        if let Some(path) = main {
            entrance = path.last().copied();
            for &c in &path {
                if street_set.insert(c) {
                    streets.push(c);
                }
            }
            // The main street is wider.
            for &(x, z) in &path {
                for (dx, dz) in [(1, 0), (-1, 0)] {
                    let c = (x + dx, z + dz);
                    if in_grid(side, c.0, c.1)
                        && !taken[(c.1 * side + c.0) as usize]
                        && street_set.insert(c)
                    {
                        streets.push(c);
                    }
                }
            }
        }
    }
    let _ = gate_d;
    // Spurs a block wider on one side, here and there.
    let mut wide = Vec::new();
    for (k, &(x, z)) in streets.iter().enumerate() {
        let mut r = rng.fork(&format!("wide{k}"));
        if r.chance(0.35) {
            let (dx, dz) = [(1, 0), (0, 1), (-1, 0), (0, -1)][r.below(4) as usize];
            let c = (x + dx, z + dz);
            if in_grid(side, c.0, c.1)
                && !taken[(c.1 * side + c.0) as usize]
                && !street_set.contains(&c)
            {
                wide.push(c);
            }
        }
    }
    for c in wide {
        if street_set.insert(c) {
            streets.push(c);
        }
    }
    // Gates at the entrance, across the street.
    let ent = entrance.unwrap_or(((x0 + x1) / 2, fz));
    for g in gates {
        let t = m.facing(&g, Turn::NONE);
        let g = g.turned(t);
        let (w, d) = (g.size.w, g.size.d);
        let (x, z) = (ent.0 - w / 2, fz.max(0));
        kids.push(Kid {
            dx: x,
            dy: 0,
            dz: z - (d - 1).max(0) / 2,
            item: g,
        });
        is_building.push(false);
    }
    // The frame: everything plus a margin, the enclosure on its edge.
    let fx0 = (x0 - MARGIN - 1).max(0);
    let fx1 = (x1 + MARGIN + 1).min(side - 1);
    let fz1 = (z1 + MARGIN + 1).min(side - 1);
    let mut ring: Vec<(i32, i32)> = Vec::new();
    if enclosure != Enclosure::None {
        let gap_half = 2;
        let mut push = |x: i32, z: i32| {
            let at_gate = z == fz && (x - ent.0).abs() <= gap_half;
            let on_street = street_set.contains(&(x, z));
            if !at_gate && !on_street && !taken[(z * side + x) as usize] {
                ring.push((x, z));
            }
        };
        for x in fx0..=fx1 {
            push(x, fz);
        }
        for z in fz + 1..=fz1 {
            push(fx1, z);
        }
        for x in (fx0..fx1).rev() {
            push(x, fz1);
        }
        for z in (fz + 1..fz1).rev() {
            push(fx0, z);
        }
    }
    // Shift so the frame starts at (0, 0).
    let (w, d) = (fx1 - fx0 + 1, fz1 - fz + 1);
    let shift = |(x, z): (i32, i32)| (x - fx0, z - fz);
    for k in &mut kids {
        k.dx -= fx0;
        k.dz -= fz;
    }
    let paving = Paving {
        size: (w, d),
        streets: streets
            .iter()
            .map(|&c| shift(c))
            .filter(|&(x, z)| (0..w).contains(&x) && (0..d).contains(&z))
            .collect(),
        enclosure,
        ring: ring.into_iter().map(shift).collect(),
    };
    let entrance_local = shift(ent);
    let mut all = vec![Kid {
        dx: 0,
        dy: 0,
        dz: 0,
        item: Item {
            inst,
            path: inst.path.child("streets"),
            thing: Thing::Paving(Rc::new(paving)),
            size: Size3 { w, h: 3, d },
            y0: -1,
            kids: Vec::new(),
            road_z: None,
            road: Vec::new(),
            stand_in: false,
            turn: Turn::NONE,
            loose: false,
            at_owner: None,
        },
    }];
    all.extend(kids);
    marks::place(m, inst, &mut all, at_marks, &CLUSTER, Some((w, d)));
    let mut builtin = vec![Point::cell(
        "road_entry",
        entrance_local.0,
        entrance_local.1,
    )];
    builtin.push(Point::cell("road_exit", entrance_local.0, entrance_local.1));
    if let Some(sq) = all.get(1) {
        builtin.insert(
            0,
            Point {
                name: "center".into(),
                x2: 2 * sq.dx + sq.item.size.w,
                z2: 2 * sq.dz + sq.item.size.d,
            },
        );
    }
    let points = spots::points(m, &all, builtin);
    spots::face(m, inst, &mut all, &CLUSTER, &points, None);
    let mut item = Item::container(inst, Thing::Container, all);
    item.size.w = item.size.w.max(w);
    item.size.d = item.size.d.max(d);
    item
}

fn in_grid(side: i32, x: i32, z: i32) -> bool {
    (0..side).contains(&x) && (0..side).contains(&z)
}

/// A compass `facing` that fixes an item's turn whatever side of the square it lands on.
fn fixed_turn(m: &Measurer<'_>, item: &Item<'_>) -> Option<Turn> {
    if !item.can_turn() {
        return Some(Turn::NONE);
    }
    let f = m.placement(item, "facing")?;
    match f.as_str() {
        "away" | "road" => None,
        dir => Turn::facing(dir),
    }
}

/// The turn whose front faces back along `(vx, vz)` (from the square to the thing).
fn face_square(vx: i32, vz: i32) -> Turn {
    if vx.abs() > vz.abs() {
        if vx > 0 { Turn::CCW } else { Turn::CW }
    } else if vz > 0 {
        Turn::NONE
    } else {
        Turn::HALF
    }
}

/// Whether an item is (or wraps) a building.
fn has_shell(item: &Item<'_>) -> bool {
    shell_of(item, (0, 0)).is_some()
}

/// The building's shell plan inside an item, its offset and its turn.
fn shell_of<'a>(item: &'a Item<'_>, o: (i32, i32)) -> Option<(&'a Plan, (i32, i32), Turn)> {
    if let Thing::Shell(p) = &item.thing {
        return Some((p, o, item.turn));
    }
    item.kids
        .iter()
        .find_map(|k| shell_of(&k.item, (o.0 + k.dx, o.1 + k.dz)))
}

/// The cell just outside a building's footprint in front of its entrance (the street's end).
fn door_target(k: &Kid<'_>) -> Option<(i32, i32)> {
    let (plan, (ox, oz), turn) = shell_of(&k.item, (k.dx, k.dz))?;
    let d = plan.floors.first()?.doors.iter().find(|d| d.exterior)?;
    let (w0, d0) = plan.size;
    let (cx, cz) = turn.cell(d.x, d.z, w0, d0);
    let dir = turn_dir(d.dir, turn);
    let (sx, sz) = dir.step();
    let (fw, fd) = turn.size(w0, d0);
    let (mut x, mut z) = (cx, cz);
    for _ in 0..64 {
        if !(0..fw).contains(&x) || !(0..fd).contains(&z) {
            return Some((ox + x, oz + z));
        }
        x += sx;
        z += sz;
    }
    None
}

/// A direction turned by `t`.
fn turn_dir(d: Dir, t: Turn) -> Dir {
    (0..t.n()).fold(d, |d, _| d.cw())
}

/// The cheapest street from the network `from` to a cell where `goal` holds: a step costs 1,
/// a turn 3, a cell beside a building 2 more, an existing street little. `None` if there is
/// no way (bounded by the grid).
fn cheapest(
    side: i32,
    taken: &[bool],
    streets: &BTreeSet<(i32, i32)>,
    from: &BTreeSet<(i32, i32)>,
    goal: impl Fn((i32, i32)) -> bool,
) -> Option<Vec<(i32, i32)>> {
    let idx = |x: i32, z: i32, d: usize| ((z * side + x) as usize) * 4 + d;
    let n = (side * side) as usize * 4;
    let mut dist = vec![u32::MAX; n];
    let mut prev: BTreeMap<usize, usize> = BTreeMap::new();
    let mut heap = BinaryHeap::new();
    for &(x, z) in from {
        if !in_grid(side, x, z) {
            continue;
        }
        for d in 0..4 {
            let i = idx(x, z, d);
            dist[i] = 0;
            heap.push(Reverse((0u32, i)));
        }
    }
    let near_wall = |x: i32, z: i32| {
        [(1, 0), (-1, 0), (0, 1), (0, -1)].iter().any(|(dx, dz)| {
            in_grid(side, x + dx, z + dz) && taken[((z + dz) * side + x + dx) as usize]
        })
    };
    let steps = [(1, 0), (0, 1), (-1, 0), (0, -1)];
    let mut found = None;
    let mut pops = 0usize;
    while let Some(Reverse((c, i))) = heap.pop() {
        pops += 1;
        if pops > n * 2 {
            break;
        }
        if c > dist[i] {
            continue;
        }
        let cell = i / 4;
        let (x, z) = ((cell as i32) % side, (cell as i32) / side);
        let d = i % 4;
        if goal((x, z)) && !from.contains(&(x, z)) {
            found = Some(i);
            break;
        }
        for (nd, (dx, dz)) in steps.iter().enumerate() {
            let (nx, nz) = (x + dx, z + dz);
            if !in_grid(side, nx, nz) || taken[(nz * side + nx) as usize] {
                continue;
            }
            let mut cost = if streets.contains(&(nx, nz)) { 1 } else { 4 };
            if nd != d {
                cost += 6;
            }
            if near_wall(nx, nz) {
                cost += 4;
            }
            let j = idx(nx, nz, nd);
            let nc = c + cost;
            if nc < dist[j] {
                dist[j] = nc;
                prev.insert(j, i);
                heap.push(Reverse((nc, j)));
            }
        }
    }
    let mut i = found?;
    let mut path = Vec::new();
    for _ in 0..n {
        let cell = i / 4;
        let c = ((cell as i32) % side, (cell as i32) / side);
        if from.contains(&c) {
            break;
        }
        path.push(c);
        match prev.get(&i) {
            Some(&p) => i = p,
            None => break,
        }
    }
    path.reverse();
    Some(path)
}
