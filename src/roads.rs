//! Road networks: what a road's build (`fn build(box: Box, roads: Roads)`, std/roads.rml) draws
//! (docs/LAYOUT.md, "Road styles").
//!
//! Layout says where roads run and the terrain how high; here every column of their strips (the
//! paving, and the room beside it) is given to the area whose road it is:
//!
//! - an **area's own** network: its stretch of the map's road, its half of the roads to its
//!   neighbours, and the access roads off it;
//! - a **side path's** (an `<area>` inside an area), and a **village's streets** (cells only:
//!   nobody knows yet which way a street goes).
//!
//! A column belongs to one road. Where two meet, paving goes before the strip beside another's
//! paving (a border stops where a path joins), the map's road before everything else, and the points
//! of both lines there are marked ([`Cell::clear`]), as they are at whatever stands on a road, at a
//! bridge and at a tunnel's mouth.
//!
//! [`Columns`] is the map's road and the access roads, column by column, from the ground
//! ([`Ground::roads`]: the terrain laid them) or, on a ground that lays no roads, worked out flat.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::rc::Rc;

use crate::expand::Path;
use crate::layout::ground::Ground;
use crate::layout::{Layout, Placed, Thing};
use crate::structure::Dir;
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
    /// A village's street.
    Street,
}

impl RoadKind {
    pub fn name(self) -> &'static str {
        match self {
            RoadKind::Road => "road",
            RoadKind::Access => "access",
            RoadKind::Path => "path",
            RoadKind::Street => "street",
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
    /// How far along the road the nearest thing that interrupts it is.
    pub clear: i32,
    /// How far along the road it is itself (0 in a village's streets).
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
    clear: Vec<i32>,
}

/// Nothing interrupts the road anywhere near.
const FAR: i32 = 9999;

impl Along {
    fn new(points: &[(i32, i32)], breaks: &[bool]) -> Along {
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
        let mut clear = vec![FAR; points.len()];
        let mut last = None;
        for i in 0..points.len() {
            if breaks[i] {
                last = Some(dist[i]);
            }
            clear[i] = last.map_or(FAR, |l| dist[i] - l);
        }
        last = None;
        for i in (0..points.len()).rev() {
            if breaks[i] {
                last = Some(dist[i]);
            }
            clear[i] = clear[i].min(last.map_or(FAR, |l| l - dist[i]));
        }
        Along { dist, clear }
    }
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

/// How near the paving of another road interrupts one (blocks between them).
const MEET: i32 = 2;

/// One column of paving, before the networks are put together.
struct Paved {
    /// Whose road it is.
    area: Path,
    kind: RoadKind,
    /// Its line and the nearest point of it (streets have no line).
    line: Option<(usize, usize)>,
}

/// Columns.
type Cells = BTreeSet<(i32, i32)>;

type PavedMap = BTreeMap<(i32, i32), Paved>;

/// A line of road, before the areas get their stretches.
struct Draft {
    kind: RoadKind,
    points: Vec<(i32, i32)>,
    breaks: Vec<bool>,
}

impl Draft {
    fn new(kind: RoadKind, points: Vec<(i32, i32)>) -> Draft {
        Draft {
            kind,
            breaks: vec![false; points.len()],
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

/// Everything laid out, every case of a reactive `{% if %}` included.
fn every_node<'a, 't>(p: &'a Placed<'t>, out: &mut Vec<&'a Placed<'t>>) {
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
            line: Some((c.line, c.point)),
        };
        paved.insert((c.x, c.z), p);
    }
    // Side paths and streets: the cells layout drew that aren't those roads' already.
    let mut nodes = Vec::new();
    every_node(&layout.root, &mut nodes);
    let mut drawn: Vec<(Path, i32, bool, Cells)> = Vec::new();
    let mut paths: Vec<(Path, usize)> = Vec::new();
    for p in nodes {
        let Thing::Paving(pv) = &p.thing else {
            continue;
        };
        if pv.access.is_some() {
            continue;
        }
        let frame = Frame::new(p.min, p.turn, pv.size);
        let cells: Cells = pv
            .streets
            .iter()
            .map(|&(x, z)| frame.column(x, z))
            .filter(|c| !paved.contains_key(c))
            .collect();
        let owner = &p.inst.path;
        let kind = if pv.line {
            RoadKind::Path
        } else {
            RoadKind::Street
        };
        let line = match start_of(&cells, &paved).filter(|_| pv.line) {
            Some(start) => {
                lines.push(Draft::new(kind, trace(&cells, start)));
                paths.push((owner.clone(), lines.len() - 1));
                Some(lines.len() - 1)
            }
            None => None,
        };
        for &c in &cells {
            let p = Paved {
                area: owner.clone(),
                kind,
                line: line.map(|l| (l, lines[l].nearest(c))),
            };
            paved.insert(c, p);
        }
        drawn.push((owner.clone(), pv.beside, pv.deck, cells));
    }

    // What interrupts them: each other,
    for (&(x, z), p) in &paved {
        let Some((l, k)) = p.line else { continue };
        let other = |q: &Paved| q.line.map(|q| q.0) != Some(l);
        let near = |dx: i32, dz: i32| paved.get(&(x + dx, z + dz)).is_some_and(other);
        if (-MEET..=MEET).any(|dz| (-MEET..=MEET).any(|dx| near(dx, dz))) {
            lines[l].breaks[k] = true;
        }
    }
    // ...what stands on them,
    for p in layout.leaves() {
        let m = p.max();
        for z in p.min.z..=m.z {
            for x in p.min.x..=m.x {
                if let Some((l, k)) = paved.get(&(x, z)).and_then(|p| p.line) {
                    lines[l].breaks[k] = true;
                }
            }
        }
    }
    // ...bridges and tunnel mouths.
    let mut under: BTreeSet<(usize, usize)> = BTreeSet::new();
    for c in laid.columns.iter().filter(|c| c.out == 0) {
        lines[c.line].breaks[c.point] |= c.bridge;
        if c.under {
            under.insert((c.line, c.point));
        }
    }
    for &(l, k) in &under {
        let last = lines[l].points.len().saturating_sub(1);
        let mouth =
            k > 0 && !under.contains(&(l, k - 1)) || k < last && !under.contains(&(l, k + 1));
        lines[l].breaks[k] |= mouth;
    }
    let along: Vec<Along> = lines
        .iter()
        .map(|l| Along::new(&l.points, &l.breaks))
        .collect();

    // Each area's lines: its stretch of the map's road, its access roads, or its path.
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
                    .find_map(|c| paved.get(c).filter(|p| p.line.is_some_and(|q| q.0 == l)))
                {
                    give(l, p.area.clone(), 0, n);
                }
            }
            RoadKind::Path | RoadKind::Street => {
                if let Some((owner, _)) = paths.iter().find(|p| p.1 == l) {
                    give(l, owner.clone(), 0, n);
                }
            }
        }
    }

    // The cells.
    let mut cells: BTreeMap<Path, Vec<Cell>> = BTreeMap::new();
    let mut add = |owner: &Path, kind: RoadKind, at: Option<(usize, usize)>, c: Cell| {
        let mut c = Cell { kind, ..c };
        if let Some((l, k)) = at {
            let (tx, tz) = tangent(&lines[l].points, k);
            c.dir = dir_of((tx, tz));
            let (x, z) = lines[l].points[k];
            let across = (c.at.z - z) as f32 * tx - (c.at.x - x) as f32 * tz;
            c.side = i32::from(across > 0.4) - i32::from(across < -0.4);
            c.clear = along[l].clear[k];
            c.distance = along[l].dist[k];
            c.point = k;
            c.line = local
                .get(&(l, owner.clone()))
                .copied()
                .unwrap_or(usize::MAX);
        }
        cells.entry(owner.clone()).or_default().push(c);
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
        let at = Some((c.line, c.point));
        add(&area(c.area), lines[c.line].kind, at, cell);
    }
    for (owner, beside, deck, own) in &drawn {
        // Rings round the paving: each column belongs to the paved one it was reached from.
        let mut ring: Vec<((i32, i32), (i32, i32))> = own.iter().map(|&c| (c, c)).collect();
        let on_deck = |c: (i32, i32)| *deck && ground.deck(c.0, c.1);
        let least = if *deck { DECK_SIDE } else { 0 };
        for out in 0..=(*beside).max(least) {
            for &((x, z), from) in &ring {
                let p = &paved[&from];
                // (Beside a deck: at its level. Its boards are slabs, half a block up.)
                let up = on_deck(from).then(|| ground.stand_y(from.0, from.1) - 1);
                let here = ground.stand_y(x, z) - i32::from(up.is_some() && out == 0);
                let wet = ground.water_y(x, z).is_some();
                let cell = Cell {
                    half: up.is_some(),
                    deck: up.is_some_and(|y| out == 0 || here < y || here == y && wet),
                    ..plain(BlockPos::new(x, up.unwrap_or(here).max(here), z), out)
                };
                if cell.deck || out <= *beside {
                    add(owner, p.kind, p.line, cell);
                }
            }
            let mut next = Vec::new();
            for &((x, z), from) in &ring {
                for (dx, dz) in AROUND {
                    let q = (x + dx, z + dz);
                    let dry = ground.water_y(q.0, q.1).is_none() && !ground.deck(q.0, q.1);
                    let dry = dry || on_deck(from) && !ground.deck(q.0, q.1);
                    if !paved.contains_key(&q) && dry && taken.insert(q) {
                        next.push((q, from));
                    }
                }
            }
            ring = next;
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

/// The columns round one.
const AROUND: [(i32, i32); 8] = [
    (-1, -1),
    (0, -1),
    (1, -1),
    (-1, 0),
    (1, 0),
    (-1, 1),
    (0, 1),
    (1, 1),
];

#[cfg(test)]
mod tests;
