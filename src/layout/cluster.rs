//! The `cluster` layout (`<area layout="cluster">`, the standard `<village>`): its first child
//! (the square) in the middle, the others gathered round it, a short street from it out of the
//! village's front (towards the road it sits beside, once its parent turns it), and lanes from every
//! door.
//!
//! **The street comes first**: it sets out from the middle of the square's front, bends a little and
//! runs straight on to the front; the outline cuts it where the village ends, so it runs only from the
//! gate to the square. Its whole bed (paving, border, room for what stands along it) is taken from then
//! on. Lanes wider than a path also get ways straight out of the square's other sides, as the houses
//! leave no room for them between each other. Then the buildings, biggest first: every free place is
//! scored by how near its door would be to the square (as the crow flies, not along a street), how long
//! its lane would be, and seeded jitter; the best one that a lane reaches gets the building **and its
//! lane**, so nothing placed later can stand in its way. A lane runs from the door to the square, the
//! street or another lane, whichever is cheapest (fewer turns, not along walls or beside another
//! street), so the ways through a village grow as a tree. Its bed is taken too. The ways out of the
//! square are cut back to the last lane that joins them. Then the small things, wherever there is room
//! ([`GAP`], [`SMALL_GAP`]).
//!
//! The village's outline is everything grown by a margin that wavers; the street leaves it at the
//! entrance, where `at="road_entry"`/`"road_exit"` things (a gate) stand, and an enclosure
//! (`walls="palisade"`) rings the rest. Every search is capped.

use std::cmp::Reverse;
use std::collections::BinaryHeap;

use super::spots::{self, Point, Spot};
use super::{Item, Kid, Measurer, RoadWidth, Thing, marks};
use crate::expand::Instance;
use crate::rng::Rng;
use crate::roads::RoadKind;
use crate::structure::paving::{self, Enclosure, Paving, Street};
use crate::structure::plan::Plan;
use crate::syntax::diag::Diagnostic;
use crate::world::Turn;

/// Free blocks between buildings, and a block more here and there.
pub const GAP: i32 = 2;
/// Free blocks around small things (props, entities).
pub const SMALL_GAP: i32 = 1;
/// Free blocks between the bed of a street or a lane and anything beside it.
pub const CLEAR: i32 = 1;
/// Places a lane reaches that are compared for a building, at most.
const CANDIDATES: usize = 4000;
/// Largest grid side.
const MAX_SIDE: i32 = 400;
/// Margin between the outermost thing and the enclosure.
const MARGIN: i32 = 2;
/// Its outline doesn't follow gaps between things that are narrower than about twice this.
const CLOSE: i32 = 6;

/// The spots a cluster offers: its middle (the square), and its entrance.
pub const CLUSTER: [Spot; 4] = [
    spots::spot("center", false, true, true),
    spots::spot("edge", true, false, true),
    spots::spot("road_entry", true, true, true),
    spots::spot("road_exit", true, true, true),
];

/// A cell of the grid a village is laid out on.
type Cell = (i32, i32);

/// Nothing got there.
const FAR: u32 = u32::MAX;
/// A step of a lane, and what makes it dearer: a turn, running beside a wall, running over another
/// street's bed (but to cross it).
const STEP: u32 = 10;
const TURN: u32 = 14;
const BY_WALL: u32 = 3;
const IN_BED: u32 = 30;
/// What a block along a street or lane adds to joining it there (the way on to the square).
const ALONG: u32 = 2;

/// The way round, and the index of the opposite one 2 on.
const STEPS: [Cell; 4] = [(1, 0), (0, 1), (-1, 0), (0, -1)];

/// What is where in a village that is being laid out.
struct Plot {
    side: i32,
    /// Footprints, the square's too.
    things: Vec<bool>,
    /// The square, if a lane may end at it.
    square: Vec<bool>,
    /// The first child (the square, or what stands in its place): what the others gather round.
    middle: Option<(i32, i32, i32, i32)>,
    /// Round the square, where a lane can end at it.
    rim: Vec<bool>,
    /// The beds of the street and the lanes, paving included.
    bed: Vec<bool>,
    /// On a bed: how far from the square that is, along the street and the lanes.
    way: Vec<i32>,
    /// Where a lane can end (the street's and the lanes' paving, the square's rim), and what that costs.
    net: Vec<u32>,
    /// How many footprint cells (but the square's), and how many of beds and the square, are above and
    /// left of each corner.
    walls_to: Vec<i32>,
    things_to: Vec<i32>,
    bed_to: Vec<i32>,
}

impl Plot {
    fn new(side: i32) -> Plot {
        let n = (side * side) as usize;
        let corners = ((side + 1) * (side + 1)) as usize;
        Plot {
            side,
            things: vec![false; n],
            square: vec![false; n],
            middle: None,
            rim: vec![false; n],
            bed: vec![false; n],
            way: vec![i32::MAX; n],
            net: vec![FAR; n],
            walls_to: vec![0; corners],
            things_to: vec![0; corners],
            bed_to: vec![0; corners],
        }
    }

    fn holds(&self, (x, z): Cell) -> bool {
        (0..self.side).contains(&x) && (0..self.side).contains(&z)
    }

    fn at(&self, (x, z): Cell) -> usize {
        (z * self.side + x) as usize
    }

    /// Sums up what changed.
    fn update(&mut self) {
        let w = (self.side + 1) as usize;
        for z in 0..self.side as usize {
            for x in 0..self.side as usize {
                let i = z * self.side as usize + x;
                let (a, b, c, d) = (
                    (z + 1) * w + x + 1,
                    z * w + x + 1,
                    (z + 1) * w + x,
                    z * w + x,
                );
                let wall = self.things[i] && !self.square[i];
                for (to, on) in [
                    (&mut self.walls_to, wall),
                    (&mut self.things_to, self.things[i]),
                    (&mut self.bed_to, self.bed[i]),
                ] {
                    to[a] = to[b] + to[c] - to[d] + i32::from(on);
                }
            }
        }
    }

    /// How many of those `to` sums up are in a rectangle and `gap` cells round it.
    fn count(&self, to: &[i32], (x, z, w, d): (i32, i32, i32, i32), gap: i32) -> i32 {
        let c = |v: i32| v.clamp(0, self.side);
        let (x0, z0, x1, z1) = (c(x - gap), c(z - gap), c(x + w + gap), c(z + d + gap));
        let at = |x: i32, z: i32| to[(z * (self.side + 1) + x) as usize];
        at(x1, z1) - at(x0, z1) - at(x1, z0) + at(x0, z0)
    }

    /// Whether a `w` by `d` thing fits: `gap` blocks from the others, [`CLEAR`] from every bed.
    fn fits(&self, r: (i32, i32, i32, i32), gap: i32) -> bool {
        r.0 >= 0
            && r.1 >= 0
            && r.0 + r.2 <= self.side
            && r.1 + r.3 <= self.side
            && self.count(&self.things_to, r, gap) == 0
            && self.count(&self.bed_to, r, CLEAR) == 0
    }

    fn mark(&mut self, (x, z, w, d): (i32, i32, i32, i32)) {
        for zz in z.max(0)..(z + d).min(self.side) {
            for xx in x.max(0)..(x + w).min(self.side) {
                let i = self.at((xx, zz));
                self.things[i] = true;
            }
        }
    }

    /// Takes the bed of a street, whose point `k` is `way(k)` blocks from the square.
    fn take(&mut self, s: &Street, way: impl Fn(usize) -> i32) {
        let beds = bed_cells(self.side, s);
        for (c, k, paved) in &beds {
            let i = self.at(*c);
            if self.things[i] {
                continue;
            }
            self.bed[i] = true;
            self.way[i] = self.way[i].min(way(*k));
            if *paved {
                self.net[i] = self.net[i].min(ALONG * way(*k) as u32);
            } else if s.kind == RoadKind::Street {
                // (Nothing ends at the square through what stands beside the street.)
                self.net[i] = FAR;
            }
        }
    }

    /// Lays a lane along `cells` ([`Plot::lane_to`]), the last `at_door` of them in front of its door, and takes
    /// its bed.
    fn lay(&mut self, cells: &[Cell], at_door: usize, lane: RoadWidth) -> Option<Street> {
        // Its first cell is the street's or the lane's it leaves, or beside the square.
        let (&from, own) = cells.split_first()?;
        let (base, own) = match self.way[self.at(from)] {
            i32::MAX => (0, cells),
            way => (way, own),
        };
        let n = own.len();
        // Before the door it is a path: a lane's width ends where the house's surroundings begin. One that
        // is hardly longer than that is a path all along.
        let path = at_door + (CLEAR + lane.bed) as usize;
        let wide = n.saturating_sub(path);
        let wide = if wide as i32 > 4 * lane.paved + 2 {
            wide
        } else {
            0
        };
        let width = (0..n).map(|k| if k < wide { lane } else { PATH });
        let street = Street {
            kind: RoadKind::Lane,
            width: width.collect(),
            points: own.to_vec(),
            at_door,
        };
        self.take(&street, |k| base + k as i32 + 1);
        (n > 0).then_some(street)
    }

    /// How good a place in front of a door every cell is: its distance from the square (or what stands in
    /// its place), as the crow flies, in thirds of a block. Not from the street: a village gathers round
    /// its square, it doesn't line the way in.
    fn near(&self) -> Vec<i32> {
        let n = (self.side * self.side) as usize;
        let Some((x, z, w, d)) = self.middle else {
            return vec![i32::MAX / 4; n];
        };
        let out = |v: i32, lo: i32, n: i32| f64::from((lo - v).max(v - (lo + n - 1)).max(0));
        (0..n as i32)
            .map(|i| {
                let (dx, dz) = (out(i % self.side, x, w), out(i / self.side, z, d));
                (3.0 * (dx * dx + dz * dz).sqrt()).round() as i32
            })
            .collect()
    }

    /// The cheapest ways from the network to every cell a lane's middle can go, by the direction it
    /// arrives in.
    fn lanes(&self, lane: RoadWidth) -> Lanes {
        let n = self.things.len();
        let clear = lane.bed + CLEAR;
        let here = |c: Cell| (c.0, c.1, 1, 1);
        let open: Vec<bool> = (0..n)
            .map(|i| {
                let c = (i as i32 % self.side, i as i32 / self.side);
                !self.things[i] && self.count(&self.walls_to, here(c), clear) == 0
            })
            .collect();
        let mut dist = vec![FAR; 4 * n];
        let mut prev = vec![FAR; 4 * n];
        let mut heap = BinaryHeap::new();
        for (i, &c) in self.net.iter().enumerate().filter(|(_, c)| **c != FAR) {
            // (Beside the square there has to be room for it, between the houses.)
            if self.way[i] == i32::MAX && !open[i] {
                continue;
            }
            for d in 0..4 {
                dist[4 * i + d] = c;
                heap.push(Reverse((c, (4 * i + d) as u32)));
            }
        }
        // (Every state is settled once: the loop is bounded by their number.)
        while let Some(Reverse((c, s))) = heap.pop() {
            let s = s as usize;
            if c > dist[s] {
                continue;
            }
            let (i, d) = (s / 4, s % 4);
            let (x, z) = (i as i32 % self.side, i as i32 / self.side);
            for (nd, (dx, dz)) in STEPS.iter().enumerate() {
                let q = (x + dx, z + dz);
                if !self.holds(q) || nd == (d + 2) % 4 {
                    continue;
                }
                let j = self.at(q);
                if !open[j] || self.net[j] != FAR {
                    continue;
                }
                let mut cost = c + STEP;
                if nd != d && self.net[i] == FAR {
                    cost += TURN;
                }
                if self.count(&self.walls_to, here(q), clear + 1) > 0 {
                    cost += BY_WALL;
                }
                if self.bed[j] || self.count(&self.bed_to, here(q), lane.bed + 1) > 0 {
                    cost += IN_BED;
                }
                if cost < dist[4 * j + nd] {
                    dist[4 * j + nd] = cost;
                    prev[4 * j + nd] = s as u32;
                    heap.push(Reverse((cost, (4 * j + nd) as u32)));
                }
            }
        }
        Lanes {
            side: self.side,
            dist,
            prev,
        }
    }

    /// The way from a door to the network: out of the house (`out` cells of its own footprint, then as far as
    /// it takes to be clear of it), then as the cheapest lane runs. From the network to the door, with what it costs.
    /// (`placed`: the house, if its footprint is taken already.)
    fn lane_to(
        &self,
        door: &Door,
        lanes: &Lanes,
        lane: RoadWidth,
        placed: Option<(i32, i32, i32, i32)>,
    ) -> Option<(u32, Vec<Cell>)> {
        let (sx, sz) = STEPS[door.dir];
        let mut cells = door.cells.clone();
        let last = door.edge;
        for k in 1..=lane.bed + CLEAR + 1 {
            let c = (last.0 + sx * k, last.1 + sz * k);
            let own = placed.map_or(0, |r| {
                let span = |v: i32, lo: i32, n: i32| {
                    ((v + CLEAR).min(lo + n - 1) - (v - CLEAR).max(lo) + 1).max(0)
                };
                span(c.0, r.0, r.2) * span(c.1, r.1, r.3)
            });
            let beside = self.count(&self.walls_to, (c.0, c.1, 1, 1), CLEAR) > own;
            if !self.holds(c) || self.things[self.at(c)] || beside {
                return None;
            }
            // Straight onto the street or the square.
            if self.net[self.at(c)] != FAR {
                cells.push(c);
                cells.reverse();
                return Some((self.net[self.at(c)] + STEP * k as u32, cells));
            }
            cells.push(c);
        }
        // (The way in is the other way round.)
        let end = *cells.last()?;
        let s = 4 * self.at(end) + (door.dir + 2) % 4;
        let cost = *lanes.dist.get(s)?;
        if cost == FAR {
            return None;
        }
        let mut s = lanes.prev[s];
        while s != FAR {
            let i = s as i32 / 4;
            cells.push((i % lanes.side, i / lanes.side));
            s = lanes.prev[s as usize];
        }
        cells.reverse();
        Some((cost, cells))
    }
}

/// [`Plot::lanes`].
struct Lanes {
    side: i32,
    dist: Vec<u32>,
    prev: Vec<u32>,
}

/// The cells of a street's bed (but in front of a door), each with the point it is nearest to and whether it
/// is paved; those of the paving last.
fn bed_cells(side: i32, s: &Street) -> Vec<(Cell, usize, bool)> {
    let mut out = Vec::new();
    for (k, (&(x, z), w)) in s.points.iter().zip(&s.width).enumerate() {
        if k + s.at_door >= s.points.len() {
            continue;
        }
        for dz in -w.bed..=w.bed {
            for dx in -w.bed..=w.bed {
                let c = (x + dx, z + dz);
                if in_grid(side, c.0, c.1) {
                    out.push((c, k, paving::on_paving((dx, dz), w.paved)));
                }
            }
        }
    }
    out.sort_by_key(|b| b.2);
    out
}

/// An outside door, as a lane sees it.
#[derive(Clone)]
struct Door {
    /// The cells in front of it that are its building's own, from the door out.
    cells: Vec<Cell>,
    /// The last of them (the door itself, if there are none).
    edge: Cell,
    /// The way out (an index into [`STEPS`]).
    dir: usize,
}

impl Door {
    /// Of a building placed `(x, z)` further.
    fn moved(&self, x: i32, z: i32) -> Door {
        let by = |c: &Cell| (c.0 + x, c.1 + z);
        Door {
            cells: self.cells.iter().map(by).collect(),
            edge: by(&self.edge),
            dir: self.dir,
        }
    }
}

/// Where a building or a prop could go.
struct Place {
    x: i32,
    z: i32,
    turn: Turn,
    score: i32,
}

/// Lays out a cluster's children.
pub(super) fn cluster<'t>(
    m: &mut Measurer<'_>,
    inst: &'t Instance,
    items: Vec<Item<'t>>,
) -> Item<'t> {
    let (items, at_marks) = marks::split(m, inst, items, &CLUSTER, None);
    let (gates, rest): (Vec<Item<'t>>, Vec<Item<'t>>) = items.into_iter().partition(|it| {
        matches!(
            m.placement(it, "at").as_deref(),
            Some("road_entry" | "road_exit")
        )
    });
    let enclosure = enclosure(m, inst);
    let rng = m.rng.fork_path(inst.path.segments()).fork("cluster");
    let design = m.road_design(inst);
    let (street_w, lane_w) = (design.width, design.lanes);

    // The grid: room for everything several times over.
    let area: i64 = rest
        .iter()
        .chain(&gates)
        .map(|i| {
            let gap = 2 * GAP + lane_w.bed;
            i64::from(i.size.w + gap) * i64::from(i.size.d + gap)
        })
        .sum();
    let widest = rest
        .iter()
        .map(|i| i.size.w.max(i.size.d))
        .max()
        .unwrap_or(1);
    // (What the rings round the square are reckoned for: the buildings but the first.)
    let sizes: Vec<(i32, i32)> = rest
        .iter()
        .skip(1)
        .filter(|i| has_shell(i))
        .map(|i| (i.size.w, i.size.d))
        .collect();
    let room = (area * 4) as f64;
    let side = (room.sqrt().ceil() as i32 + 2 * widest + 2 * street_w.bed + 24).min(MAX_SIDE);
    let mut plot = Plot::new(side);
    let mut kids: Vec<Kid<'t>> = Vec::new();
    let mut rest = rest.into_iter();

    // The square in the middle, and the street out of its front.
    let mut front = (side / 2, side / 2);
    let middle = rest.next().map(|sq| {
        let t = m.facing(&sq, Turn::NONE);
        let sq = sq.turned(t);
        let (w, d) = (sq.size.w, sq.size.d);
        (sq, (side / 2 - w / 2, side / 2 - d / 2, w, d))
    });
    let mut lines: Vec<Street> = Vec::new();
    let mut middle_door = None;
    if let Some((sq, (x, z, w, d))) = middle {
        plot.mark((x, z, w, d));
        plot.middle = Some((x, z, w, d));
        front = (x + w / 2, z - 1);
        let k = Kid {
            dx: x,
            dy: 0,
            dz: z,
            item: sq,
        };
        if has_shell(&k.item) {
            // (A house in its place: the street goes to its door.)
            middle_door = door_of(&k);
            if let Some(dr) = middle_door.as_ref().filter(|dr| dr.dir == AHEAD) {
                front.0 = dr.edge.0;
            }
        } else {
            rim(&mut plot, (x, z, w, d), lane_w.paved + 1);
        }
        kids.push(k);
    }
    // (`est`: about how far it runs inside the village.)
    let est = (((area as f64).sqrt() / 2.0) as i32).clamp(8, 40);
    let mut r = rng.fork("street");
    let bend = (f64::from(est) / 5.0).min(5.0) * r.range_f64(0.5, 1.0) * design.winding;
    let bend = if r.chance(0.5) { bend } else { -bend };
    let mut out = high_street(front, est, bend);
    let beyond = out.len();
    out.reverse();
    let (ahead, aside) = match middle_door {
        Some(dr) if dr.dir == AHEAD => (dr.cells, None),
        door => (Vec::new(), door),
    };
    let at_door = ahead.len();
    out.extend(ahead.iter().rev());
    lines.push(Street {
        kind: RoadKind::Street,
        width: (0..out.len())
            .map(|k| if k < beyond { street_w } else { PATH })
            .collect(),
        points: out,
        at_door,
    });
    plot.take(&lines[0], |k| (beyond - 1 - k.min(beyond - 1)) as i32);
    if let (Some(door), Some(k)) = (aside, kids.first()) {
        let rect = (k.dx, k.dz, k.item.size.w, k.item.size.d);
        // (That house faces another way, as its `facing` says: a lane goes round it.)
        plot.update();
        let way = plot.lane_to(&door, &plot.lanes(lane_w), lane_w, Some(rect));
        if let Some((_, cells)) = way {
            lines.extend(plot.lay(&cells, door.cells.len(), lane_w));
        }
    }
    // The village grows in rings round the square: the first round its rim, each further one round a ring
    // lane, which ways straight out of the square's other sides (and the street) join. All of it comes
    // before the houses, and what no lane joins is taken back once they stand ([`trim_all`]). A small
    // village has no ring lanes; one with lanes wider than a path still gets the ways out, as such a lane
    // doesn't fit between houses that gather a block or two apart.
    let (mut spokes, mut arcs) = (Vec::new(), Vec::new());
    if let Some(k) = kids.first().filter(|k| !has_shell(&k.item)) {
        let rect = (k.dx, k.dz, k.item.size.w, k.item.size.d);
        let radii = ring_radii(&sizes, (rect.2, rect.3), lane_w);
        if !radii.is_empty() || lane_w.bed > 0 {
            let mut r = rng.fork("spokes");
            let (x, z, w, d) = rect;
            let reach = radii.last().map_or(est, |&r| r.ceil() as i32 + 6);
            for dir in [0, 1, 2] {
                let (sx, sz) = STEPS[dir];
                let n = if sx != 0 { d } else { w };
                let off = n / 2 + r.range_i32(-(n / 6), n / 6);
                let start = match dir {
                    0 => (x + w, z + off),
                    1 => (x + off, z + d),
                    _ => (x - 1, z + off),
                };
                let points: Vec<Cell> = (0..reach)
                    .map(|t| (start.0 + sx * t, start.1 + sz * t))
                    .take_while(|&c| plot.holds(c))
                    .collect();
                let spoke = Street {
                    kind: RoadKind::Lane,
                    width: vec![lane_w; points.len()],
                    points,
                    at_door: 0,
                };
                plot.take(&spoke, |k| k as i32 + 1);
                spokes.push(lines.len());
                lines.push(spoke);
            }
        }
        // (The street is a way out too.)
        let mut radial = vec![0];
        radial.extend(&spokes);
        for (n, &radius) in radii.iter().enumerate() {
            let mut r = rng.fork(&format!("ring{n}"));
            let wobble: Vec<f64> = (0..8).map(|_| r.range_f64(-1.5, 1.5)).collect();
            let Some(ring) = ring(plot.side, rect, |vx, vz| radius + eased(&wobble, vx, vz)) else {
                continue;
            };
            for (from, arc) in arcs_of(plot.side, &ring, &lines, &radial, lane_w) {
                let base = match plot.way[plot.at(from)] {
                    i32::MAX => 0,
                    way => way,
                };
                plot.take(&arc, |k| base + k as i32 + 1);
                arcs.push(lines.len());
                lines.push(arc);
            }
        }
    }

    // The others: buildings first, biggest first (source order among equals), then the rest.
    let mut others: Vec<(usize, Item<'t>)> = rest.enumerate().collect();
    others.sort_by_key(|(i, it)| (!has_shell(it), Reverse(it.size.w * it.size.d), *i));
    let mut misfits = 0;
    for (_, item) in others {
        let building = has_shell(&item);
        if !building && (!spokes.is_empty() || !arcs.is_empty()) {
            trim_all(&mut plot, &mut lines, &mut spokes, &mut arcs);
        }
        let mut r = rng.fork_path(item.path.segments());
        // Uneven gaps: some neighbours close, some with a yard between.
        let gap = if building {
            // (Every third or so leaves room for a lane past it, to houses behind.)
            let passage = 2 * (lane_w.bed + CLEAR) + 1;
            if r.chance(0.35) {
                passage.max(GAP)
            } else {
                GAP + r.below(2) as i32
            }
        } else {
            SMALL_GAP
        };
        plot.update();
        let lanes = building.then(|| plot.lanes(lane_w));
        let places = places(m, &plot, &item, gap, &mut r);
        // Its door, whichever way it is turned.
        let doors = [Turn::NONE, Turn::CW, Turn::HALF, Turn::CCW].map(|t| {
            let k = Kid {
                dx: 0,
                dy: 0,
                dz: 0,
                item: item.clone().turned(t),
            };
            (t, door_of(&k))
        });
        let mut best: Option<(u32, Place, Vec<Cell>, usize)> = None;
        let mut compared = 0;
        for p in places {
            // (The further ones are no better however short their lane.)
            if compared >= CANDIDATES || best.as_ref().is_some_and(|b| b.0 <= p.score as u32) {
                break;
            }
            let door = doors.iter().find(|d| d.0 == p.turn);
            let door = door.and_then(|d| d.1.as_ref()).map(|d| d.moved(p.x, p.z));
            let (Some(lanes), Some(door)) = (&lanes, door) else {
                best = Some((0, p, Vec::new(), 0));
                break;
            };
            let Some((cost, cells)) = plot.lane_to(&door, lanes, lane_w, None) else {
                continue;
            };
            let own = cells.len() - door.cells.len();
            let (w, d) = p.turn.size(item.size.w, item.size.d);
            let rect = (p.x, p.z, w, d);
            // (Not round through where the house itself stands.)
            if cells[..own]
                .iter()
                .any(|&c| near_rect(rect, c) <= lane_w.bed + CLEAR && !straight_out(&door, c))
            {
                continue;
            }
            compared += 1;
            let score = p.score as u32 + cost * 3 / 4 / STEP;
            if best.as_ref().is_none_or(|b| score < b.0) {
                best = Some((score, p, cells, door.cells.len()));
            }
        }
        let Some((_, p, cells, at_door)) = best else {
            misfits += 1;
            continue;
        };
        let item = item.turned(p.turn);
        plot.mark((p.x, p.z, item.size.w, item.size.d));
        kids.push(Kid {
            dx: p.x,
            dy: 0,
            dz: p.z,
            item,
        });
        lines.extend(plot.lay(&cells, at_door, lane_w));
    }
    trim_all(&mut plot, &mut lines, &mut spokes, &mut arcs);
    lines.retain(|l| !l.points.is_empty());
    if misfits > 0 {
        m.diags.push(
            Diagnostic::error(
                inst.span,
                format!("{misfits} thing(s) don't fit around this cluster's square"),
            )
            .note("a cluster grows up to 400 blocks across; split it into two areas"),
        );
    }

    // The outline, with the street's way out of it.
    let hull = Hull::new(&plot, &rng, &mut lines, street_w.paved);
    let ent = hull.entrance;
    // Gates at the entrance, across the street where it crosses the enclosure.
    for g in gates {
        let t = m.facing(&g, Turn::NONE);
        let g = g.turned(t);
        let (w, d) = (g.size.w, g.size.d);
        kids.push(Kid {
            dx: ent.0 - w / 2,
            dy: 0,
            dz: ent.1 - d / 2,
            item: g,
        });
    }
    let ring = if enclosure == Enclosure::None {
        Vec::new()
    } else {
        hull.ring(street_w.paved + 1)
    };
    // Shift so the frame starts at (0, 0): the hull and a block more.
    let ((fx0, fz), (w, d)) = hull.frame();
    let shift = |(x, z): Cell| (x - fx0, z - fz);
    for k in &mut kids {
        k.dx -= fx0;
        k.dz -= fz;
    }
    for s in &mut lines {
        for p in &mut s.points {
            *p = shift(*p);
        }
    }
    let in_frame = |&(x, z): &Cell| (0..w).contains(&x) && (0..d).contains(&z);
    let streets: Vec<Cell> = paving::paved(&lines).into_keys().filter(in_frame).collect();
    let bed = (0..plot.bed.len())
        .filter(|&i| plot.bed[i])
        .map(|i| shift((i as i32 % side, i as i32 / side)))
        .filter(in_frame)
        .collect();
    let paving = Paving {
        size: (w, d),
        streets,
        lines,
        bed,
        enclosure,
        ring: ring.into_iter().map(shift).collect(),
        access: None,
        beside: 0,
        deck: false,
    };
    let entrance_local = shift(ent);
    let mut all = vec![Kid {
        dx: 0,
        dy: 0,
        dz: 0,
        item: Item::paving(inst, inst.path.child("streets"), paving),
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

/// Cuts the `spokes` (indices into `lines`) back to where the last lane joins them, and gives back the room
/// they leave.
fn trim(plot: &mut Plot, lines: &mut [Street], spokes: &[usize], skip: &[usize]) {
    for &s in spokes {
        let used = lines
            .iter()
            .enumerate()
            .filter(|(j, l)| *j != 0 && !skip.contains(j) && !l.points.is_empty())
            .filter_map(|(_, l)| {
                let q = l.points[0];
                let sp = &lines[s];
                (0..sp.points.len()).rev().find(|&k| {
                    let p = sp.points[k];
                    (p.0 - q.0).abs().max((p.1 - q.1).abs()) <= sp.width[k].bed + 1
                })
            })
            .max();
        let keep = used.map_or(0, |k| k + 1);
        let tail = Street {
            points: lines[s].points.split_off(keep),
            width: lines[s].width.split_off(keep),
            ..lines[s].clone()
        };
        let kept: std::collections::BTreeSet<Cell> = lines
            .iter()
            .flat_map(|l| bed_cells(plot.side, l))
            .map(|b| b.0)
            .collect();
        for (c, _, _) in bed_cells(plot.side, &tail) {
            let i = plot.at(c);
            if !kept.contains(&c) && plot.bed[i] {
                plot.bed[i] = false;
                plot.way[i] = i32::MAX;
                plot.net[i] = if plot.rim[i] { 0 } else { FAR };
            }
        }
    }
    plot.update();
}

/// Cuts the arcs round the rings, then the ways out of the square (which the arcs that are left join), back
/// to where the last lane joins them.
fn trim_all(plot: &mut Plot, lines: &mut [Street], spokes: &mut Vec<usize>, arcs: &mut Vec<usize>) {
    let all: Vec<usize> = spokes.iter().chain(arcs.iter()).copied().collect();
    trim(plot, lines, arcs, &all);
    trim(plot, lines, spokes, spokes);
    spokes.clear();
    arcs.clear();
}

/// Ring lanes at most.
const RINGS: usize = 6;

/// How far from the square's edge the ring lanes run (to their middle), given the buildings' sizes and the
/// square's: the first ring of houses stands round the square's rim, each next one outside a ring lane. A
/// ring holds as many as its length round makes room for. There is a ring lane before each ring but the first,
/// and one more outside the last, for those that didn't fit where they were reckoned; none if there are no
/// more than twice as many as the first ring holds.
fn ring_radii(sizes: &[(i32, i32)], (w, d): (i32, i32), lane: RoadWidth) -> Vec<f64> {
    if sizes.is_empty() {
        return Vec::new();
    }
    let n = sizes.len() as f64;
    let mut depths: Vec<i32> = sizes.iter().map(|s| s.1).collect();
    depths.sort_unstable();
    let deep = f64::from(depths[depths.len() * 3 / 4] + 1);
    let wide = sizes.iter().map(|s| f64::from(s.0)).sum::<f64>() / n + f64::from(GAP + 1);
    let half = f64::from(lane.bed + CLEAR) + 0.5;
    let mut out = Vec::new();
    // (Where the doors of a ring are: a path out from the square's rim or the lane inside it.)
    let mut front = 2.0;
    let holds = |front: f64| {
        let around = 2.0 * f64::from(w + d) + std::f64::consts::TAU * (front + deep / 2.0);
        (around / wide).floor().max(1.0)
    };
    // (Up to twice what the first ring holds, the lanes between the houses do: they find their own way out.)
    if n <= 2.0 * holds(front) {
        return out;
    }
    let mut left = n;
    for _ in 0..RINGS {
        left -= holds(front);
        let lane = front + deep + half;
        if left <= 0.0 {
            if !out.is_empty() {
                out.push(lane);
            }
            break;
        }
        out.push(lane);
        front = lane + half + 1.0;
    }
    out
}

/// A value from eight seeded ones round a circle, eased between by the angle of `(vx, vz)`. No trigonometry.
fn eased(at: &[f64], vx: i64, vz: i64) -> f64 {
    use crate::structure::{ANGLE_UNIT, pseudo_angle};
    let a = pseudo_angle(vx, vz);
    let per = ANGLE_UNIT / 2;
    let (k, t) = ((a / per) as usize % 8, a % per);
    let (v0, v1) = (at[k], at[(k + 1) % 8]);
    v0 + (v1 - v0) * t as f64 / per as f64
}

/// A closed ring of cells (4-connected, in order round) `radius(vx, vz)` blocks from the rectangle, in the
/// direction `(vx, vz)` from its middle. `None` if it leaves the grid.
fn ring(
    side: i32,
    (x, z, w, d): (i32, i32, i32, i32),
    radius: impl Fn(i64, i64) -> f64,
) -> Option<Vec<Cell>> {
    let (cx, cz) = (f64::from(2 * x + w) / 2.0, f64::from(2 * z + d) / 2.0);
    let from = |px: f64, pz: f64| {
        let ox = (f64::from(x) - px).max(px - f64::from(x + w)).max(0.0);
        let oz = (f64::from(z) - pz).max(pz - f64::from(z + d)).max(0.0);
        (ox * ox + oz * oz).sqrt()
    };
    // Rays to the points round a square, in order round.
    const L: i64 = 64;
    let rays = (0..2 * L)
        .map(|k| (L, -L + k))
        .chain((0..2 * L).map(|k| (L - k, L)))
        .chain((0..2 * L).map(|k| (-L, L - k)))
        .chain((0..2 * L).map(|k| (-L + k, -L)));
    let mut out: Vec<Cell> = Vec::new();
    for (vx, vz) in rays {
        let n = ((vx * vx + vz * vz) as f64).sqrt();
        let (ux, uz) = (vx as f64 / n, vz as f64 / n);
        let want = radius(vx, vz);
        let mut t = 0.0;
        for _ in 0..4 * side {
            if from(cx + t * ux, cz + t * uz) >= want {
                break;
            }
            t += 0.25;
        }
        let c = ((cx + t * ux).floor() as i32, (cz + t * uz).floor() as i32);
        if !in_grid(side, c.0, c.1) {
            return None;
        }
        follow(&mut out, c);
    }
    let first = *out.first()?;
    follow(&mut out, first);
    if out.len() > 1 && out.last() == Some(&first) {
        out.pop();
    }
    Some(out)
}

/// Goes on from the last cell of `path` to `c` (one step on, or two by the cell beside both), stepping back
/// rather than doubling back.
fn follow(path: &mut Vec<Cell>, c: Cell) {
    let Some(&last) = path.last() else {
        path.push(c);
        return;
    };
    let mut cells = vec![c];
    if last.0 != c.0 && last.1 != c.1 {
        cells.insert(0, (c.0, last.1));
    }
    for c in cells {
        if path.len() >= 2 && path[path.len() - 2] == c {
            path.pop();
        } else if path.last() != Some(&c) {
            path.push(c);
        }
    }
}

/// The arcs of a ring between the ways out that cross it (`radial`, indices into `lines`): each from beside
/// one of them round to beside the next, with the cell of that one's paving it sets out from.
fn arcs_of(
    side: i32,
    ring: &[Cell],
    lines: &[Street],
    radial: &[usize],
    lane: RoadWidth,
) -> Vec<(Cell, Street)> {
    use std::collections::BTreeSet;
    let n = ring.len();
    let paved = |l: usize| -> BTreeSet<Cell> {
        bed_cells(side, &lines[l])
            .into_iter()
            .filter(|b| b.2)
            .map(|b| b.0)
            .collect()
    };
    let mut cross: Vec<(usize, usize)> = radial
        .iter()
        .filter_map(|&l| {
            let on: BTreeSet<Cell> = lines[l].points.iter().copied().collect();
            ring.iter().position(|c| on.contains(c)).map(|j| (j, l))
        })
        .collect();
    cross.sort_unstable();
    let mut out = Vec::new();
    if cross.len() < 2 {
        return out;
    }
    for (k, &(a, la)) in cross.iter().enumerate() {
        let (b, lb) = cross[(k + 1) % cross.len()];
        let span = if b > a { b - a } else { b + n - a };
        let (pa, pb) = (paved(la), paved(lb));
        let mut cells: Vec<Cell> = (1..span).map(|t| ring[(a + t) % n]).collect();
        let lead = cells.iter().take_while(|c| pa.contains(c)).count();
        cells.drain(..lead);
        let tail = cells.iter().position(|c| pb.contains(c) || pa.contains(c));
        cells.truncate(tail.unwrap_or(cells.len()));
        let Some(&first) = cells.first() else {
            continue;
        };
        let from = STEPS
            .iter()
            .map(|s| (first.0 - s.0, first.1 - s.1))
            .find(|c| pa.contains(c));
        let Some(from) = from.filter(|_| cells.len() >= 2) else {
            continue;
        };
        out.push((
            from,
            Street {
                kind: RoadKind::Lane,
                width: vec![lane; cells.len()],
                points: cells,
                at_door: 0,
            },
        ));
    }
    out
}

/// The way to the village's front (an index into [`STEPS`]).
const AHEAD: usize = 3;

/// The last steps to a door: one block wide.
const PATH: RoadWidth = RoadWidth { bed: 0, paved: 0 };

/// `walls`, or what is wrong with it.
fn enclosure(m: &mut Measurer<'_>, inst: &Instance) -> Enclosure {
    let Some(w) = m.attrs.text(inst, "walls") else {
        return Enclosure::None;
    };
    Enclosure::parse(&w).unwrap_or_else(|| {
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
    })
}

/// The cells round a square a lane can end at: anywhere but `off` blocks from its corners.
fn rim(plot: &mut Plot, (x, z, w, d): (i32, i32, i32, i32), off: i32) {
    let edge = |from: i32, n: i32| {
        let off = off.min((n - 1) / 2);
        from + off..from + n - off
    };
    let sides = edge(x, w).flat_map(|a| [(a, z - 1), (a, z + d)]);
    let ends = edge(z, d).flat_map(|a| [(x - 1, a), (x + w, a)]);
    for c in sides.chain(ends) {
        if plot.holds(c) {
            let i = plot.at(c);
            plot.net[i] = 0;
            plot.rim[i] = true;
        }
    }
    for zz in z..z + d {
        for xx in x..x + w {
            if plot.holds((xx, zz)) {
                let i = plot.at((xx, zz));
                plot.square[i] = true;
            }
        }
    }
}

/// The street from in front of the square to the front of the grid (4-connected): `bend` blocks aside over
/// its first `run`, then straight on.
fn high_street((x0, z0): Cell, run: i32, bend: f64) -> Vec<Cell> {
    let mut out = vec![(x0, z0)];
    let mut x = x0;
    for t in 1..=z0 {
        // (It leaves the square straight.)
        let f = f64::from(t - 3) / f64::from((run - 4).max(1));
        let f = f.clamp(0.0, 1.0);
        let to = x0 + (bend * f * f * (3.0 - 2.0 * f)).round() as i32;
        out.push((x, z0 - t));
        while x != to {
            x += (to - x).signum();
            out.push((x, z0 - t));
        }
    }
    out
}

/// Every free place for `item`, the best first: where its front is nearest the square, give or take.
fn places(m: &Measurer<'_>, plot: &Plot, item: &Item<'_>, gap: i32, r: &mut Rng) -> Vec<Place> {
    let near = plot.near();
    let fixed = fixed_turn(m, item);
    let mut out: Vec<Place> = Vec::new();
    for z in 0..plot.side {
        for x in 0..plot.side {
            // The way it faces: the one that brings its front nearest.
            let mut best: Option<Place> = None;
            for t in [Turn::NONE, Turn::CW, Turn::HALF, Turn::CCW] {
                if fixed.is_some_and(|f| f != t) {
                    continue;
                }
                let (w, d) = t.size(item.size.w, item.size.d);
                let c = match t {
                    Turn::NONE => (x + w / 2, z - 1),
                    Turn::CW => (x + w, z + d / 2),
                    Turn::HALF => (x + w / 2, z + d),
                    _ => (x - 1, z + d / 2),
                };
                if !plot.holds(c) || !plot.fits((x, z, w, d), gap) {
                    continue;
                }
                let score = near[plot.at(c)];
                if best.as_ref().is_none_or(|b| score < b.score) {
                    best = Some(Place {
                        x,
                        z,
                        turn: t,
                        score,
                    });
                }
            }
            if let Some(p) = best {
                // In blocks, and as much at random as makes it look built, not computed.
                out.push(Place {
                    score: p.score / 3 + r.below(4) as i32,
                    ..p
                });
            }
        }
    }
    out.sort_by_key(|p| (p.score, p.z, p.x));
    out
}

/// How far a cell is from a rectangle (1: beside it).
fn near_rect((x, z, w, d): (i32, i32, i32, i32), c: Cell) -> i32 {
    let out = |v: i32, lo: i32, n: i32| (lo - v).max(v - (lo + n - 1)).max(0);
    out(c.0, x, w).max(out(c.1, z, d))
}

/// Whether a cell is straight in front of a door.
fn straight_out(door: &Door, c: Cell) -> bool {
    let (sx, sz) = STEPS[door.dir];
    let (dx, dz) = (c.0 - door.edge.0, c.1 - door.edge.1);
    dx * sz == dz * sx && dx * sx + dz * sz > 0
}

/// The outline of a village.
struct Hull {
    side: i32,
    inside: Vec<bool>,
    /// Its bounds.
    lo: Cell,
    hi: Cell,
    /// Where the street crosses it: the outermost cell of its middle that is inside.
    entrance: Cell,
}

impl Hull {
    /// Everything (buildings, the square, streets) grown by a margin that wavers round the village.
    /// The street is cut off at its front.
    fn new(plot: &Plot, rng: &Rng, lines: &mut [Street], half: i32) -> Hull {
        let side = plot.side;
        let at = |(x, z): Cell| (z * side + x) as usize;
        // The street as far as anything stands or sets out along it.
        let mut occupied = plot.things.clone();
        for s in &lines[1..] {
            for (c, _, _) in bed_cells(side, s) {
                occupied[at(c)] = true;
            }
        }
        let first = occupied
            .iter()
            .position(|o| *o)
            .map_or(side / 2, |i| i as i32 / side);
        let street = &mut lines[0];
        for (c, _, _) in bed_cells(side, street).iter().filter(|b| b.0.1 >= first) {
            occupied[at(*c)] = true;
        }
        // The margin (in thirds of a block) wavers round the village: seeded values for eight
        // sectors, eased between by angle. Integer arithmetic only.
        let mut fr = rng.fork("hull");
        let sectors: Vec<i64> = (0..8)
            .map(|_| i64::from(3 * MARGIN + 1) + i64::from(fr.range_i32(0, 9)))
            .collect();
        let (cx2, cz2) = (side, side);
        let dist = chamfer(side, &occupied);
        let margin = |x: i32, z: i32| {
            use crate::structure::{ANGLE_UNIT, pseudo_angle};
            let a = pseudo_angle(i64::from(2 * x - cx2), i64::from(2 * z - cz2));
            let per = ANGLE_UNIT / 2; // eight sectors round the circle
            let (k, t) = ((a / per) as usize % 8, a % per);
            let (v0, v1) = (sectors[k], sectors[(k + 1) % 8]);
            (v0 + (v1 - v0) * t / per) as i32
        };
        // Grown by as much again as it is then shrunk: no deep notches between two houses.
        let outside: Vec<bool> = (0..dist.len())
            .map(|i| dist[i] > 3 * CLOSE + margin(i as i32 % side, i as i32 / side))
            .collect();
        let mut inside: Vec<bool> = chamfer(side, &outside)
            .into_iter()
            .map(|d| d > 3 * CLOSE)
            .collect();
        fill_holes(side, &mut inside);
        // Where the street leaves it, its edge is straight across: a fence meets the gate.
        let k = street
            .points
            .iter()
            .position(|&c| inside[at(c)])
            .unwrap_or(0);
        let (ex, mut ez) = street.points[k];
        let window = half + 3;
        for x in (ex - window).max(0)..=(ex + window).min(side - 1) {
            let z = (0..=ez).find(|&z| inside[at((x, z))]);
            ez = ez.min(z.unwrap_or(ez));
        }
        for x in (ex - window).max(0)..=(ex + window).min(side - 1) {
            for z in ez..side {
                if inside[at((x, z))] {
                    break;
                }
                inside[at((x, z))] = true;
            }
        }
        fill_holes(side, &mut inside);
        let mut lo = (i32::MAX, i32::MAX);
        let mut hi = (i32::MIN, i32::MIN);
        for (i, _) in inside.iter().enumerate().filter(|(_, v)| **v) {
            let (x, z) = (i as i32 % side, i as i32 / side);
            (lo.0, lo.1) = (lo.0.min(x), lo.1.min(z));
            (hi.0, hi.1) = (hi.0.max(x), hi.1.max(z));
        }
        // (It starts a row outside.)
        let start = street
            .points
            .iter()
            .position(|c| c.1 >= (lo.1 - 1).max(0))
            .unwrap_or(0);
        street.points.drain(..start);
        street.width.drain(..start);
        let ex = street.points.iter().find(|c| c.1 == ez).map_or(ex, |c| c.0);
        Hull {
            side,
            inside,
            lo,
            hi,
            entrance: (ex, ez),
        }
    }

    fn has(&self, (x, z): Cell) -> bool {
        (0..self.side).contains(&x)
            && (0..self.side).contains(&z)
            && self.inside[(z * self.side + x) as usize]
    }

    /// Its edge, with a gap `gap` blocks to both sides of the entrance.
    fn ring(&self, gap: i32) -> Vec<Cell> {
        let mut ring = Vec::new();
        for z in self.lo.1..=self.hi.1 {
            for x in self.lo.0..=self.hi.0 {
                let edge = (-1..=1).any(|dz| (-1..=1).any(|dx| !self.has((x + dx, z + dz))));
                let (ex, ez) = self.entrance;
                let open = (x - ex).abs() <= gap && (z - ez).abs() <= 1;
                if self.has((x, z)) && edge && !open {
                    ring.push((x, z));
                }
            }
        }
        ring
    }

    /// Its corner and size, with a block more all round.
    fn frame(&self) -> (Cell, Cell) {
        let (x0, z0) = ((self.lo.0 - 1).max(0), (self.lo.1 - 1).max(0));
        let (x1, z1) = (
            (self.hi.0 + 1).min(self.side - 1),
            (self.hi.1 + 1).min(self.side - 1),
        );
        ((x0, z0), (x1 - x0 + 1, z1 - z0 + 1))
    }
}

/// The distance (in thirds of a block: 3 along an axis, 4 diagonally) from every cell to the
/// nearest occupied one.
fn chamfer(side: i32, occ: &[bool]) -> Vec<i32> {
    let big = i32::MAX / 4;
    chamfer_from(side, occ.iter().map(|&o| if o { 0 } else { big }).collect())
}

/// The same, from cells that start at a distance of their own.
fn chamfer_from(side: i32, mut d: Vec<i32>) -> Vec<i32> {
    let at = |x: i32, z: i32| (z * side + x) as usize;
    for z in 0..side {
        for x in 0..side {
            let mut v = d[at(x, z)];
            for (dx, dz, c) in [(-1, 0, 3), (0, -1, 3), (-1, -1, 4), (1, -1, 4)] {
                if in_grid(side, x + dx, z + dz) {
                    v = v.min(d[at(x + dx, z + dz)] + c);
                }
            }
            d[at(x, z)] = v;
        }
    }
    for z in (0..side).rev() {
        for x in (0..side).rev() {
            let mut v = d[at(x, z)];
            for (dx, dz, c) in [(1, 0, 3), (0, 1, 3), (1, 1, 4), (-1, 1, 4)] {
                if in_grid(side, x + dx, z + dz) {
                    v = v.min(d[at(x + dx, z + dz)] + c);
                }
            }
            d[at(x, z)] = v;
        }
    }
    d
}

/// Marks as inside every cell the grid's border can't reach through outside cells.
fn fill_holes(side: i32, inside: &mut [bool]) {
    let mut out = vec![false; inside.len()];
    let mut q: Vec<(i32, i32)> = Vec::new();
    for k in 0..side {
        for c in [(k, 0), (k, side - 1), (0, k), (side - 1, k)] {
            let i = (c.1 * side + c.0) as usize;
            if !inside[i] && !out[i] {
                out[i] = true;
                q.push(c);
            }
        }
    }
    while let Some((x, z)) = q.pop() {
        for (dx, dz) in [(1, 0), (-1, 0), (0, 1), (0, -1)] {
            let (nx, nz) = (x + dx, z + dz);
            if in_grid(side, nx, nz) {
                let i = (nz * side + nx) as usize;
                if !inside[i] && !out[i] {
                    out[i] = true;
                    q.push((nx, nz));
                }
            }
        }
    }
    for (i, v) in inside.iter_mut().enumerate() {
        *v = !out[i];
    }
}

fn in_grid(side: i32, x: i32, z: i32) -> bool {
    (0..side).contains(&x) && (0..side).contains(&z)
}

/// A compass `facing` that fixes an item's turn wherever it lands.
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

/// Whether an item is (or wraps) a building.
fn has_shell(item: &Item<'_>) -> bool {
    shell_of(item, (0, 0)).is_some()
}

/// The building's shell plan inside an item, its offset and its turn.
fn shell_of<'a>(item: &'a Item<'_>, o: (i32, i32)) -> Option<(&'a Plan, (i32, i32), Turn)> {
    if let Thing::Shell(p) = &item.thing {
        return Some((p, o, item.turn));
    }
    // (One in a hidden case of a reactive `{% if %}` too: it has its lane from the start.)
    item.kids
        .iter()
        .chain(item.cases.iter().flatten())
        .find_map(|k| shell_of(&k.item, (o.0 + k.dx, o.1 + k.dz)))
}

/// A building's front door, as a lane sees it: the cells from it out to the edge of what was placed.
fn door_of(k: &Kid<'_>) -> Option<Door> {
    let (plan, (ox, oz), turn) = shell_of(&k.item, (k.dx, k.dz))?;
    let d = plan.floors.first()?.doors.iter().find(|d| d.exterior)?;
    let (w0, d0) = plan.size;
    let (cx, cz) = turn.cell(d.x, d.z, w0, d0);
    let step = d.dir.turned(turn).step();
    let dir = STEPS.iter().position(|s| *s == step)?;
    let mut cells = Vec::new();
    let inside = |(x, z): Cell| {
        (k.dx..k.dx + k.item.size.w).contains(&x) && (k.dz..k.dz + k.item.size.d).contains(&z)
    };
    let door = (ox + cx, oz + cz);
    let mut c = (door.0 + step.0, door.1 + step.1);
    for _ in 0..64 {
        if !inside(c) {
            let edge = cells.last().copied().unwrap_or(door);
            return Some(Door { cells, edge, dir });
        }
        cells.push(c);
        c = (c.0 + step.0, c.1 + step.1);
    }
    None
}
