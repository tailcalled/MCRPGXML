//! Road networks: what a road's build (`fn build(box: Box, roads: Roads)`, std/roads.rml) draws
//! (docs/LAYOUT.md, "Road styles").
//!
//! Layout says where roads run and the terrain how high; here every column of their strips (the
//! paving, and the room beside it) is given to the area whose road it is:
//!
//! - an **area's own** network: its stretch of the map's road, its half of the roads to its
//!   neighbours, and the access roads off it;
//! - a **side path's** (an `<area>` inside an area);
//! - a **village's**: its street and its lanes.
//!
//! Each is lines (points one after another, with a direction, a distance and a width) and the columns
//! round them. Lines meet at **junctions**: a column belongs to one road; paving goes before the strip
//! beside another's paving (a border stops where a path joins), the map's road before everything else,
//! a street before its lanes; and the points of both lines there are marked ([`Cell::clear`]), as they
//! are at whatever stands on a road, at a bridge and at a tunnel's mouth.
//!
//! Layout says which columns a side path and a village's roads have. The map's road and the access roads
//! ([`Columns`]) come from the ground ([`Ground::roads`]: the terrain laid them, levelling the land for
//! their whole width) or, on a ground that lays no roads, are worked out flat. From there on all roads
//! are one thing: [`networks`] gives every column to its area, the area's design draws them
//! (`crate::late`), and the blocks are put on the ground with it ([`Ground::paint`]).

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::rc::Rc;

use crate::expand::Path;
use crate::layout::ground::Ground;
use crate::layout::{Layout, Placed, Thing};
use crate::structure::Dir;
use crate::structure::paving::{self, Paving};
use crate::terrain::grid::Grid;
use crate::terrain::shape::RoadDist;
use crate::world::{BlockPos, Frame};

/// What a road is (the prelude's `RoadKind`).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum RoadKind {
    /// The map's road, in an area.
    Road,
    /// Up a hill, to a village's gate.
    Access,
    /// A side path.
    Path,
    /// A village's street, from its gate to its square.
    Street,
    /// The way from a village's street or its square to a door.
    Lane,
}

impl RoadKind {
    pub fn name(self) -> &'static str {
        match self {
            RoadKind::Road => "road",
            RoadKind::Access => "access",
            RoadKind::Path => "path",
            RoadKind::Street => "street",
            RoadKind::Lane => "lane",
        }
    }
}

/// One column of a road's strip.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Cell {
    /// The block standing on it; the block under that is the ground's (or a bridge's deck).
    pub at: BlockPos,
    /// The way the road goes here, to the nearest quarter turn.
    pub dir: Dir,
    pub kind: RoadKind,
    /// 0 on the paving, else the how many-th column beside it.
    pub out: i32,
    /// Which side of the road's middle it is on, looking along it: -1 left, 1 right, 0 the middle.
    pub side: i32,
    /// Paving, and the next column isn't.
    pub edge: bool,
    /// The road is half a block higher here (it climbs).
    pub half: bool,
    /// Over a river: there is no ground.
    pub bridge: bool,
    /// The road is a deck here: there is nothing under it, or (beside it) at its level.
    pub deck: bool,
    /// The block under `at` is water.
    pub water: bool,
    /// Inside a mountain.
    pub under: bool,
    /// How far along the road the nearest thing that interrupts it is. (Beside the paving: on its side.)
    pub clear: i32,
    /// How far along the road it is itself.
    pub distance: i32,
    /// Its line in the network, and the nearest point of it.
    line: usize,
    point: usize,
}

impl Cell {
    /// As a mark of a building's shell: `box.at(spot)`, its front the way the road goes.
    pub fn mark(&self) -> crate::expand::interp::ShellMark {
        crate::expand::interp::ShellMark {
            name: String::new(),
            floor: None,
            origin: (self.at.x, self.at.y, self.at.z),
            dir: self.dir,
            cx: Default::default(),
            side: "front",
            toward_front: 0,
        }
    }

    /// The turn of what faces the way the road goes.
    pub fn turn(&self) -> crate::world::Turn {
        crate::world::Turn::facing(self.dir.name()).unwrap_or_default()
    }
}

/// A line of road: its points, one block after another.
#[derive(Clone, PartialEq, Debug)]
pub struct Line {
    pub kind: RoadKind,
    points: Vec<(i32, i32)>,
    /// How far along the road each is, in whole blocks.
    dist: Vec<i32>,
}

impl Line {
    pub fn start(&self) -> i32 {
        self.dist.first().copied().unwrap_or(0)
    }

    pub fn end(&self) -> i32 {
        self.dist.last().copied().unwrap_or(0)
    }

    /// The direction of the road at a point (over a few blocks round it), as a unit vector.
    fn tangent(&self, i: usize) -> (f32, f32) {
        tangent(&self.points, i)
    }
}

/// The most blocks of paving on one side of a road's middle.
const MOST_HALF: i32 = 4;

/// How many points either side of one its direction is taken from.
const TANGENT: usize = 4;

fn tangent(points: &[(i32, i32)], i: usize) -> (f32, f32) {
    let a = points[i.saturating_sub(TANGENT)];
    let b = points[(i + TANGENT).min(points.len() - 1)];
    let (x, z) = ((b.0 - a.0) as f32, (b.1 - a.1) as f32);
    let n = (x * x + z * z).sqrt();
    if n > 0.0 { (x / n, z / n) } else { (1.0, 0.0) }
}

fn dir_of((x, z): (f32, f32)) -> Dir {
    match (x.abs() >= z.abs(), x >= 0.0, z >= 0.0) {
        (true, true, _) => Dir::East,
        (true, false, _) => Dir::West,
        (_, _, true) => Dir::South,
        _ => Dir::North,
    }
}

/// How far along a line each of its points is, and where they are interrupted.
struct Along {
    dist: Vec<i32>,
    /// On its left and on its right.
    clear: [Vec<i32>; 2],
}

/// Nothing interrupts the road anywhere near.
const FAR: i32 = 9999;

impl Along {
    fn new(points: &[(i32, i32)], breaks: &[Breaks]) -> Along {
        let mut dist = Vec::with_capacity(points.len());
        let mut sum = 0.0f32;
        for (i, p) in points.iter().enumerate() {
            if i > 0 {
                let q = points[i - 1];
                let (x, z) = ((p.0 - q.0) as f32, (p.1 - q.1) as f32);
                sum += (x * x + z * z).sqrt();
            }
            dist.push(sum.round() as i32);
        }
        let clear = [0, 1].map(|side| {
            let mut clear = vec![FAR; points.len()];
            let mut last = None;
            for i in 0..points.len() {
                if breaks[i][side] {
                    last = Some(dist[i]);
                }
                clear[i] = last.map_or(FAR, |l| dist[i] - l);
            }
            last = None;
            for i in (0..points.len()).rev() {
                if breaks[i][side] {
                    last = Some(dist[i]);
                }
                clear[i] = clear[i].min(last.map_or(FAR, |l| l - dist[i]));
            }
            clear
        });
        Along { dist, clear }
    }
}

/// Whether a point of a road is interrupted on its left and on its right.
type Breaks = [bool; 2];

/// Which side of a line going `(tx, tz)` a column `by` from it is on: 0 left, 1 right, none on the line.
fn side_of((tx, tz): (f32, f32), by: (i32, i32)) -> Option<usize> {
    let s = tx * by.1 as f32 - tz * by.0 as f32;
    (s.abs() > 1e-3).then_some(usize::from(s > 0.0))
}

/// The roads of one area.
#[derive(Clone, PartialEq, Debug, Default)]
pub struct Network {
    pub cells: Vec<Cell>,
    pub lines: Vec<Line>,
    by_column: BTreeMap<(i32, i32), usize>,
}

impl Network {
    /// The level things stand at on a column beside a deck.
    pub fn beside_deck(&self, x: i32, z: i32) -> Option<i32> {
        let c = &self.cells[*self.by_column.get(&(x, z))?];
        (c.deck && c.out > 0).then_some(c.at.y)
    }

    /// The cell abreast of `distance` along line `line`: the middle of the road (`side` 0), or
    /// the `out`-th column beside the paving on its left (-1) or right (1). Not one of another
    /// road's, nor where the strip has none.
    pub fn at(&self, line: usize, distance: i32, side: i32, out: i32) -> Option<usize> {
        let l = self.lines.get(line)?;
        let i = l.dist.partition_point(|d| *d < distance);
        let &(x, z) = l.points.get(i)?;
        if side == 0 {
            return self.by_column.get(&(x, z)).copied();
        }
        // Straight across.
        let (tx, tz) = l.tangent(i);
        let (nx, nz) = (-tz * side as f32, tx * side as f32);
        let there = |col: (i32, i32)| {
            let i = *self.by_column.get(&col)?;
            let c = &self.cells[i];
            (c.line == line && c.out == out).then_some(i)
        };
        let reach = MOST_HALF + 2 * out.max(0) + 2;
        let found = (1..=2 * reach).find_map(|step| {
            let t = step as f32 / 2.0;
            there((
                (x as f32 + nx * t).round() as i32,
                (z as f32 + nz * t).round() as i32,
            ))
        });
        // (Off the grid the way across may step over a column's corner: then the one most abreast.)
        found.or_else(|| {
            let abreast = |&(dx, dz): &(i32, i32)| {
                let (dx, dz) = (dx as f32, dz as f32);
                let (along, across) = (dx * tx + dz * tz, dx * nx + dz * nz);
                (across > 0.0 && along.abs() <= 1.0).then_some((along.abs() * 100.0) as i32)
            };
            (-reach..=reach)
                .flat_map(|dz| (-reach..=reach).map(move |dx| (dx, dz)))
                .filter_map(|d| Some((abreast(&d)?, there((x + d.0, z + d.1))?)))
                .min()
                .map(|(_, i)| i)
        })
    }
}

/// One column of the map's road or of an access road.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Column {
    pub x: i32,
    pub z: i32,
    /// 0 the map's road, `n` the n-th access road, and the nearest point of its line.
    pub line: usize,
    pub point: usize,
    pub out: i32,
    pub half: bool,
    pub bridge: bool,
    /// On a deck, or beside one over water or lower ground: the deck's level.
    pub deck: Option<i32>,
    pub under: bool,
    /// The area whose road it is ([`Layout::route_roads`]).
    pub area: usize,
}

/// The map's road and the access roads off it, laid on the ground.
#[derive(Clone, PartialEq, Debug, Default)]
pub struct Columns {
    pub columns: Vec<Column>,
    /// The map's road first, then the access roads, each from the road on.
    pub lines: Vec<Vec<(i32, i32)>>,
    /// The areas' own stretches of the map's road (its points, inclusive).
    pub areas: Vec<(usize, usize)>,
}

/// How many columns beside a road's paving a column is (0: on it), by its distance from the paving
/// as the terrain measures it ([`RoadDist`]: as if the road were 3 wide).
pub fn out_of(paved: f32) -> i32 {
    ((paved - 1.5).ceil() as i32).max(0)
}

/// Whose road a point of the map's is, by the areas' stretches of it (`along`): its own, and of a
/// road between two areas each has half.
pub fn area_at(along: &[(usize, usize)], k: usize) -> usize {
    let next = along.iter().position(|a| k <= a.1);
    match next {
        None => along.len().saturating_sub(1),
        Some(0) => 0,
        Some(i) if k >= along[i].0 => i,
        Some(i) => {
            let (a, b) = (along[i - 1].1, along[i].0);
            if 2 * (k - a) >= b - a { i } else { i - 1 }
        }
    }
}

/// The order of the cells of a road in which it runs, from `start` to the end farthest from it: the
/// longest of the shortest ways through them (4-connected).
pub fn trace(cells: &BTreeSet<(i32, i32)>, start: (i32, i32)) -> Vec<(i32, i32)> {
    let mut prev: BTreeMap<(i32, i32), (i32, i32)> = BTreeMap::new();
    let mut steps: BTreeMap<(i32, i32), usize> = BTreeMap::new();
    steps.insert(start, 0);
    let mut queue = VecDeque::from([start]);
    while let Some(c) = queue.pop_front() {
        let n = steps[&c];
        for (dx, dz) in [(1, 0), (-1, 0), (0, 1), (0, -1)] {
            let q = (c.0 + dx, c.1 + dz);
            if cells.contains(&q) && !steps.contains_key(&q) {
                steps.insert(q, n + 1);
                prev.insert(q, c);
                queue.push_back(q);
            }
        }
    }
    let end = steps
        .iter()
        .max_by(|a, b| a.1.cmp(b.1).then(b.0.cmp(a.0)))
        .map_or(start, |(c, _)| *c);
    let mut line = vec![end];
    let mut c = end;
    while let Some(&p) = prev.get(&c) {
        line.push(p);
        c = p;
    }
    line.reverse();
    line
}

/// The columns of the roads of a ground that lays none (flat test ground): the same strips, at its
/// level.
fn flat(layout: &Layout<'_>) -> Columns {
    let (lo, hi) = layout.ground;
    let size = |a: i32, b: i32| (b - a + 1).max(1) as usize;
    let mut labels = Grid::new(lo.x, lo.z, size(lo.x, hi.x), size(lo.z, hi.z), -1i32);
    let route: Vec<(i32, i32)> = layout.root.road.iter().map(|p| (p.x, p.z)).collect();
    for (k, &(x, z)) in route.iter().enumerate() {
        labels.set(x, z, k as i32);
        if k > 0 && route[k - 1].0 != x && route[k - 1].1 != z {
            labels.set(x, route[k - 1].1, k as i32);
        }
    }
    let width = |k: usize| layout.root.reach.get(k).copied().unwrap_or_default().width;
    let main = RoadDist::new(&labels, width);
    let along: Vec<(usize, usize)> = layout
        .route_areas()
        .into_iter()
        .map(|a| crate::terrain::features::road_range(&route, a))
        .collect();
    let mut out = Columns {
        columns: Vec::new(),
        lines: vec![route],
        areas: along,
    };
    for (i, &k) in main.near.v.iter().enumerate() {
        if k < 0 {
            continue;
        }
        let k = k as usize;
        let beside = out_of(main.paved.v[i]);
        if beside <= width(k).beside() {
            let (x, z) = labels.xz(i);
            out.columns.push(Column {
                x,
                z,
                line: 0,
                point: k,
                out: beside,
                half: false,
                bridge: false,
                deck: None,
                under: false,
                area: area_at(&out.areas, k),
            });
        }
    }
    out
}

/// The columns beside a deck that belong to it, at least, whatever its bed: for piles, and steps up
/// from the water.
pub const DECK_SIDE: i32 = 3;

/// How near the paving of another road interrupts one (blocks between them), and a lane's a street.
const MEET: i32 = 2;
const LANE_MEETS: i32 = 1;

/// One column of paving, before the networks are put together.
struct Paved {
    /// Whose road it is.
    area: Path,
    kind: RoadKind,
    /// Its line and the nearest point of it.
    line: (usize, usize),
}

/// Columns.
type Cells = BTreeSet<(i32, i32)>;

type PavedMap = BTreeMap<(i32, i32), Paved>;

/// A line of road, before the areas get their stretches.
struct Draft {
    kind: RoadKind,
    points: Vec<(i32, i32)>,
    breaks: Vec<Breaks>,
}

impl Draft {
    fn new(kind: RoadKind, points: Vec<(i32, i32)>) -> Draft {
        let mut breaks = vec![[false; 2]; points.len()];
        // (A village's street and lanes don't go on at their ends.)
        if matches!(kind, RoadKind::Street | RoadKind::Lane) {
            for end in [0, points.len().saturating_sub(1)] {
                if let Some(b) = breaks.get_mut(end) {
                    *b = [true; 2];
                }
            }
        }
        Draft {
            kind,
            breaks,
            points,
        }
    }

    /// The point nearest a column.
    fn nearest(&self, (x, z): (i32, i32)) -> usize {
        let d = |p: &(i32, i32)| (p.0 - x).pow(2) + (p.1 - z).pow(2);
        let points = self.points.iter().enumerate();
        points.min_by_key(|(_, p)| d(p)).map_or(0, |(i, _)| i)
    }
}

/// The strip of a side path, or of a village's street and lanes, as layout drew it.
struct Strip {
    /// Whose it is.
    owner: Path,
    /// Its paving that isn't another road's: each column's line and the nearest point of it.
    paved: BTreeMap<(i32, i32), (usize, usize)>,
    /// How many columns beside the paving belong to it, by line and point (a side path's line: everywhere).
    beside: BTreeMap<usize, Vec<i32>>,
    /// Those that were kept for it (a village's), in the world.
    bed: Option<Cells>,
    /// Over water it is a deck.
    deck: bool,
}

/// The roads in a paving (not an access road's: the ground lays those): their lines, added to `lines`, and
/// their strip.
fn strip(p: &Placed<'_>, pv: &Paving, paved: &PavedMap, lines: &mut Vec<Draft>) -> Strip {
    let frame = Frame::new(p.min, p.turn, pv.size);
    let world = |c: &(i32, i32)| frame.column(c.0, c.1);
    let first = lines.len();
    let mut out = Strip {
        owner: p.inst.path.clone(),
        paved: BTreeMap::new(),
        beside: BTreeMap::new(),
        bed: None,
        deck: pv.deck,
    };
    if pv.is_village() {
        for (i, s) in pv.lines.iter().enumerate() {
            lines.push(Draft::new(s.kind, s.points.iter().map(world).collect()));
            let beside = s.width.iter().map(|w| w.beside()).collect();
            out.beside.insert(first + i, beside);
        }
        out.bed = Some(pv.bed.iter().map(world).collect());
        for (c, (l, k)) in paving::paved(&pv.lines) {
            out.paved.insert(world(&c), (first + l, k));
        }
        out.paved.retain(|c, _| !paved.contains_key(c));
        return out;
    }
    let mut cells: Cells = pv.streets.iter().map(world).collect();
    cells.retain(|c| !paved.contains_key(c));
    if let Some(start) = start_of(&cells, paved) {
        let line = Draft::new(RoadKind::Path, trace(&cells, start));
        let at = |c: &(i32, i32)| (*c, (first, line.nearest(*c)));
        out.paved = cells.iter().map(at).collect();
        out.beside.insert(first, vec![pv.beside; line.points.len()]);
        lines.push(line);
    }
    out
}

/// Everything laid out, every case of a reactive `{% if %}` included.
pub fn every_node<'a, 't>(p: &'a Placed<'t>, out: &mut Vec<&'a Placed<'t>>) {
    out.push(p);
    for c in p.children.iter().chain(p.cases.iter().flatten()) {
        every_node(c, out);
    }
}

/// Where a side path sets out: its cell nearest another road's paving.
fn start_of(cells: &Cells, paved: &PavedMap) -> Option<(i32, i32)> {
    (1..=2 * MEET)
        .find_map(|r| {
            cells.iter().copied().find(|&(x, z)| {
                (-r..=r).any(|dz| (-r..=r).any(|dx| paved.contains_key(&(x + dx, z + dz))))
            })
        })
        .or_else(|| cells.first().copied())
}

/// Every area's network, by the path of the element whose road it is.
pub fn networks(layout: &Layout<'_>, ground: &dyn Ground) -> BTreeMap<Path, Rc<Network>> {
    let areas: Vec<Path> = layout
        .route_roads()
        .into_iter()
        .map(|p| p.cloned().unwrap_or_default())
        .collect();
    let worked_out;
    let laid = match ground.roads() {
        Some(c) => c,
        None => {
            worked_out = flat(layout);
            &worked_out
        }
    };
    let area = |i: usize| areas.get(i).or(areas.last()).cloned().unwrap_or_default();

    // The map's road and the access roads.
    let mut lines: Vec<Draft> = laid
        .lines
        .iter()
        .enumerate()
        .map(|(i, points)| {
            let kind = if i == 0 {
                RoadKind::Road
            } else {
                RoadKind::Access
            };
            Draft::new(kind, points.clone())
        })
        .collect();
    let mut paved = PavedMap::new();
    for c in laid.columns.iter().filter(|c| c.out == 0) {
        let p = Paved {
            area: area(c.area),
            kind: lines[c.line].kind,
            line: (c.line, c.point),
        };
        paved.insert((c.x, c.z), p);
    }
    // Side paths and villages' roads: what layout drew that isn't those roads' already.
    let mut nodes = Vec::new();
    every_node(&layout.root, &mut nodes);
    let mut strips: Vec<Strip> = Vec::new();
    for p in nodes {
        let Thing::Paving(pv) = &p.thing else {
            continue;
        };
        if pv.access.is_some() {
            continue;
        }
        let s = strip(p, pv, &paved, &mut lines);
        for (&c, &line) in &s.paved {
            let p = Paved {
                area: s.owner.clone(),
                kind: lines[line.0].kind,
                line,
            };
            paved.insert(c, p);
        }
        strips.push(s);
    }

    // What interrupts them: each other,
    for (&(x, z), p) in &paved {
        let (l, k) = p.line;
        let along = tangent(&lines[l].points, k);
        let (px, pz) = lines[l].points[k];
        for dz in -MEET..=MEET {
            for dx in -MEET..=MEET {
                let Some(q) = paved.get(&(x + dx, z + dz)).filter(|q| q.line.0 != l) else {
                    continue;
                };
                // (A lane to a door only interrupts its own side of a street.)
                if q.kind != RoadKind::Lane || p.kind == RoadKind::Lane {
                    lines[l].breaks[k] = [true; 2];
                } else if dx.abs().max(dz.abs()) <= LANE_MEETS {
                    match side_of(along, (x + dx - px, z + dz - pz)) {
                        Some(side) => lines[l].breaks[k][side] = true,
                        None => lines[l].breaks[k] = [true; 2],
                    }
                }
            }
        }
    }
    // ...what stands on them,
    for p in layout.leaves() {
        let m = p.max();
        for z in p.min.z..=m.z {
            for x in p.min.x..=m.x {
                if let Some(p) = paved.get(&(x, z)) {
                    lines[p.line.0].breaks[p.line.1] = [true; 2];
                }
            }
        }
    }
    // ...bridges and tunnel mouths.
    let mut under: BTreeSet<(usize, usize)> = BTreeSet::new();
    for c in laid.columns.iter().filter(|c| c.out == 0) {
        if c.bridge {
            lines[c.line].breaks[c.point] = [true; 2];
        }
        if c.under {
            under.insert((c.line, c.point));
        }
    }
    for &(l, k) in &under {
        let last = lines[l].points.len().saturating_sub(1);
        let mouth =
            k > 0 && !under.contains(&(l, k - 1)) || k < last && !under.contains(&(l, k + 1));
        if mouth {
            lines[l].breaks[k] = [true; 2];
        }
    }
    let along: Vec<Along> = lines
        .iter()
        .map(|l| Along::new(&l.points, &l.breaks))
        .collect();

    // Each area's lines: its stretch of the map's road, its access roads, or its path, its streets.
    let mut out: BTreeMap<Path, Network> = BTreeMap::new();
    let mut local: BTreeMap<(usize, Path), usize> = BTreeMap::new();
    let mut give = |l: usize, owner: Path, a: usize, b: usize| {
        if a >= b {
            return;
        }
        let net = out.entry(owner.clone()).or_default();
        local.insert((l, owner), net.lines.len());
        net.lines.push(Line {
            kind: lines[l].kind,
            points: lines[l].points[a..b].to_vec(),
            dist: along[l].dist[a..b].to_vec(),
        });
    };
    for (l, line) in lines.iter().enumerate() {
        let n = line.points.len();
        match line.kind {
            RoadKind::Road => {
                for i in 0..areas.len() {
                    let mine = |k: &usize| area_at(&laid.areas, *k) == i;
                    let a = (0..n).find(mine).unwrap_or(0);
                    let b = (0..n).rev().find(mine).map_or(0, |k| k + 1);
                    give(l, area(i), a, b);
                }
            }
            // (The area it leaves: its first columns are the road's own.)
            RoadKind::Access => {
                if let Some(p) = line
                    .points
                    .iter()
                    .find_map(|c| paved.get(c).filter(|p| p.line.0 == l))
                {
                    give(l, p.area.clone(), 0, n);
                }
            }
            RoadKind::Path | RoadKind::Street | RoadKind::Lane => {
                if let Some(s) = strips.iter().find(|s| s.beside.contains_key(&l)) {
                    give(l, s.owner.clone(), 0, n);
                }
            }
        }
    }

    // The cells.
    let mut cells: BTreeMap<Path, Vec<Cell>> = BTreeMap::new();
    let mut add = |owner: &Path, (l, k): (usize, usize), c: Cell| {
        let (points, sides) = (&lines[l].points, &along[l].clear);
        let way = tangent(points, k);
        let by = (c.at.x - points[k].0, c.at.z - points[k].1);
        let clear = match side_of(way, by).filter(|_| c.out > 0) {
            Some(side) => sides[side][k],
            None => sides[0][k].min(sides[1][k]),
        };
        // (The same measure as `side_of`, with a margin: a column on a bend is in the middle.)
        let across = by.1 as f32 * way.0 - by.0 as f32 * way.1;
        let line = local.get(&(l, owner.clone())).copied();
        cells.entry(owner.clone()).or_default().push(Cell {
            kind: lines[l].kind,
            dir: dir_of(way),
            side: i32::from(across > 0.4) - i32::from(across < -0.4),
            clear,
            distance: along[l].dist[k],
            point: k,
            line: line.unwrap_or(usize::MAX),
            ..c
        });
    };
    let plain = |at: BlockPos, out: i32| Cell {
        at,
        dir: Dir::North,
        kind: RoadKind::Street,
        out,
        side: 0,
        edge: out == 0
            && [(1, 0), (-1, 0), (0, 1), (0, -1)]
                .iter()
                .any(|(dx, dz)| !paved.contains_key(&(at.x + dx, at.z + dz))),
        half: false,
        bridge: false,
        deck: false,
        water: ground.water_y(at.x, at.z) == Some(at.y - 1),
        under: false,
        clear: 0,
        distance: 0,
        line: usize::MAX,
        point: 0,
    };
    let mut taken: BTreeSet<(i32, i32)> = BTreeSet::new();
    for c in &laid.columns {
        if c.out > 0 && (paved.contains_key(&(c.x, c.z)) || !taken.insert((c.x, c.z))) {
            continue;
        }
        let y = match c.deck {
            Some(y) => y + 1,
            None if c.bridge => ground.stand_y(c.x, c.z),
            None => ground.surface_y(c.x, c.z) + 1,
        };
        let cell = Cell {
            half: c.half,
            bridge: c.bridge,
            deck: c.deck.is_some(),
            under: c.under,
            ..plain(BlockPos::new(c.x, y, c.z), c.out)
        };
        add(&area(c.area), (c.line, c.point), cell);
    }
    for s in &strips {
        let on_deck = |c: (i32, i32)| s.deck && ground.deck(c.0, c.1);
        let least = if s.deck { DECK_SIDE } else { 0 };
        let beside = |c: (i32, i32)| {
            let (l, k) = s.paved[&c];
            s.beside[&l][k]
        };
        let free = |from, q: (i32, i32)| {
            let dry = ground.water_y(q.0, q.1).is_none() && !ground.deck(q.0, q.1);
            let dry = dry || on_deck(from) && !ground.deck(q.0, q.1);
            let kept = s.bed.as_ref().is_none_or(|b| b.contains(&q));
            kept && !paved.contains_key(&q) && dry && taken.insert(q)
        };
        let strip = paving::rings(s.paved.keys().copied(), |c| beside(c).max(least), free);
        for ((x, z), from, out) in strip {
            // (Beside a deck: at its level. Its boards are slabs, half a block up.)
            let up = on_deck(from).then(|| ground.stand_y(from.0, from.1) - 1);
            let (half, here) = match up {
                Some(_) => (true, ground.stand_y(x, z) - i32::from(out == 0)),
                None if ground.half_step(x, z) => (true, ground.surface_y(x, z) + 1),
                None => (false, ground.stand_y(x, z)),
            };
            let wet = ground.water_y(x, z).is_some();
            let cell = Cell {
                half,
                deck: up.is_some_and(|y| out == 0 || here < y || here == y && wet),
                ..plain(BlockPos::new(x, up.unwrap_or(here).max(here), z), out)
            };
            if cell.deck || out <= beside(from) {
                add(&s.owner, s.paved[&from], cell);
            }
        }
    }
    for (owner, mut cells) in cells {
        // Along the road, from the middle out.
        cells.sort_by_key(|c| (c.line, c.point, c.out, c.at.x, c.at.z));
        let net = out.entry(owner).or_default();
        for c in cells {
            net.by_column.insert((c.at.x, c.at.z), net.cells.len());
            net.cells.push(c);
        }
    }
    out.into_iter().map(|(p, n)| (p, Rc::new(n))).collect()
}

#[cfg(test)]
mod tests;
