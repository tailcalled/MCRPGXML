//! The splice: the late elements go into the tree once, after the last round, and the laid-out
//! tree is tied to the new one. Everything after it (switches, the script, realize, the report)
//! sees one tree, with the late elements as ordinary ones.

use std::cell::{Cell, OnceCell};
use std::collections::{BTreeMap, BTreeSet};

use super::Late;
use crate::expand::{Instance, Path, ROAD_SEG};
use crate::layout::{Layout, Placed, Size3, Thing};
use crate::world::{BlockPos, Turn};

/// Expanded late elements, kept while later ones are placed: [`Arena::push`] gives a reference
/// that stays good, so the laid-out copies can borrow the elements of every round.
#[derive(Debug, Default)]
pub struct Arena {
    chunk: OnceCell<Chunk>,
    used: Cell<usize>,
}

#[derive(Debug)]
struct Chunk {
    items: Box<[OnceCell<Instance>]>,
    next: OnceCell<Box<Chunk>>,
}

impl Chunk {
    fn new(size: usize) -> Chunk {
        Chunk {
            items: (0..size).map(|_| OnceCell::new()).collect(),
            next: OnceCell::new(),
        }
    }
}

impl Arena {
    pub fn push(&self, inst: Instance) -> &Instance {
        let mut i = self.used.get();
        self.used.set(i + 1);
        // Chunks double, so there are few.
        let mut chunk = self.chunk.get_or_init(|| Chunk::new(64));
        while i >= chunk.items.len() {
            i -= chunk.items.len();
            let size = chunk.items.len() * 2;
            chunk = chunk.next.get_or_init(|| Box::new(Chunk::new(size)));
        }
        chunk.items[i].get_or_init(|| inst)
    }
}

/// The tree with every late element under its placer, after the placer's own children. A road's
/// design that placed something, or has state or handlers, becomes a child of the element whose road
/// it is.
pub fn tree(root: &Instance, late: &Late<'_>) -> Instance {
    let mut by_placer: BTreeMap<&Path, Vec<&Instance>> = BTreeMap::new();
    for e in &late.elems {
        by_placer.entry(&e.placer).or_default().push(e.inst);
    }
    let mut out = root.clone();
    fn insert(n: &mut Instance, late: &mut BTreeMap<&Path, Vec<&Instance>>, live: &BTreeSet<Path>) {
        if late.is_empty() && live.is_empty() {
            return;
        }
        if let Some(r) = &n.road
            && (live.contains(&r.path) || late.keys().any(|p| p.0.starts_with(&r.path.0)))
        {
            n.children.extend(n.road.take().map(|r| *r));
        }
        if let Some(kids) = late.remove(&n.path) {
            n.children.extend(kids.into_iter().cloned());
        }
        for c in &mut n.children {
            insert(c, late, live);
        }
    }
    insert(&mut out, &mut by_placer, &late.live);
    debug_assert!(by_placer.is_empty(), "every placer is in the tree");
    out
}

/// The laid-out map with its late elements, tied to `root` ([`tree`]): each under the node of
/// its placer (in a case of a reactive `{% if %}` too), and each positioned build's blocks.
pub fn layout<'b>(old: Layout<'_>, late: Late<'_>, root: &'b Instance) -> Layout<'b> {
    let mut cx = Rebind {
        nodes: BTreeMap::new(),
        late: BTreeMap::new(),
        drawn: late.drawn,
    };
    for n in root.walk() {
        cx.nodes.entry(&n.path).or_insert(n);
    }
    for e in late.elems {
        cx.late.entry(e.placer).or_default().push(e.placed);
    }
    let mut out = Layout {
        root: cx.node(old.root),
        spawn: old.spawn,
        spawn_yaw: old.spawn_yaw,
        spawn_path: old.spawn_path,
        base_y: old.base_y,
        ground: old.ground,
        diagnostics: old.diagnostics,
    };
    debug_assert!(cx.late.is_empty() && cx.drawn.is_empty());
    if late.has_spawn {
        crate::layout::find_spawn(&mut out);
    }
    out
}

struct Rebind<'b, 'x> {
    nodes: BTreeMap<&'b Path, &'b Instance>,
    /// The late elements of each placer.
    late: BTreeMap<Path, Vec<Placed<'x>>>,
    /// Where the blocks of each positioned build are.
    drawn: BTreeMap<Path, (BlockPos, Size3)>,
}

impl<'b, 'x> Rebind<'b, 'x> {
    /// What stands along the road of the element at `path`: a node for each of its road's designs
    /// that placed something, which has no room of its own.
    fn along_road(&mut self, path: &Path) -> Vec<Placed<'b>> {
        let road = path.child(ROAD_SEG);
        let designs: Vec<Path> = self
            .late
            .range(road.clone()..)
            .take_while(|(p, _)| p.0.starts_with(&road.0))
            .filter(|(p, _)| !p.is_late())
            .map(|(p, _)| p.clone())
            .collect();
        let mut out = Vec::new();
        for d in designs {
            let things = self.late.remove(&d).unwrap_or_default();
            let children: Vec<Placed<'b>> = things.into_iter().map(|t| self.node(t)).collect();
            let fold = |f: fn(i32, i32) -> i32, of: &dyn Fn(&Placed<'b>) -> i32| {
                children.iter().map(of).reduce(f).unwrap_or(0)
            };
            let min = BlockPos::new(
                fold(i32::min, &|c| c.min.x),
                fold(i32::min, &|c| c.min.y),
                fold(i32::min, &|c| c.min.z),
            );
            let size = Size3 {
                w: fold(i32::max, &|c| c.max().x) - min.x + 1,
                h: fold(i32::max, &|c| c.max().y) - min.y + 1,
                d: fold(i32::max, &|c| c.max().z) - min.z + 1,
            };
            out.push(Placed {
                inst: self.nodes[&d],
                path: d,
                thing: Thing::Container,
                min,
                size,
                road: Vec::new(),
                reach: Vec::new(),
                turn: Turn::NONE,
                at_owner: None,
                children,
                cases: Vec::new(),
            });
        }
        out
    }

    /// The node `p` and everything below it. The first node of a path (a component's container,
    /// before the blocks of its build) takes what belongs to the path.
    fn node(&mut self, p: Placed<'x>) -> Placed<'b> {
        let inst = self.nodes[&p.inst.path];
        let (mut min, mut size, mut thing) = (p.min, p.size, p.thing);
        let mut children = Vec::with_capacity(p.children.len());
        if let Some((m, s)) = self.drawn.remove(&p.path) {
            // A build without markup kept its room as a leaf: it holds its blocks now, like one
            // with markup.
            if thing == Thing::Built {
                let top = (min.y + size.h).max(m.y + s.h);
                thing = Thing::Container;
                min.y = min.y.min(m.y);
                size.h = top - min.y;
            }
            children.push(Placed {
                inst,
                path: p.path.clone(),
                thing: Thing::Built,
                min: m,
                size: s,
                road: Vec::new(),
                reach: Vec::new(),
                turn: p.turn,
                at_owner: None,
                children: Vec::new(),
                cases: Vec::new(),
            });
        }
        let late = self.late.remove(&p.path).unwrap_or_default();
        for c in p.children.into_iter().chain(late) {
            let c = self.node(c);
            children.push(c);
        }
        if p.path == inst.path {
            children.extend(self.along_road(&p.path));
        }
        Placed {
            inst,
            path: p.path,
            thing,
            min,
            size,
            road: p.road,
            reach: p.reach,
            turn: p.turn,
            at_owner: p.at_owner,
            children,
            cases: p
                .cases
                .into_iter()
                .map(|kids| kids.into_iter().map(|k| self.node(k)).collect())
                .collect(),
        }
    }
}
