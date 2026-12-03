//! The splice: the late elements go into the tree once, after the last round, and the laid-out
//! tree is tied to the new one. Everything after it (switches, the script, realize, the report)
//! sees one tree, with the late elements as ordinary ones.

use std::cell::{Cell, OnceCell};
use std::collections::BTreeMap;

use super::{Elem, Late};
use crate::expand::{Instance, Path};
use crate::layout::{Layout, Placed, Size3, Thing};
use crate::world::BlockPos;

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

/// The tree with every late element under its placer, after the placer's own children.
pub fn tree(root: &Instance, elems: &[Elem<'_>]) -> Instance {
    let mut by_placer: BTreeMap<&Path, Vec<&Instance>> = BTreeMap::new();
    for e in elems {
        by_placer.entry(&e.placer).or_default().push(e.inst);
    }
    let mut out = root.clone();
    fn insert(n: &mut Instance, late: &mut BTreeMap<&Path, Vec<&Instance>>) {
        if late.is_empty() {
            return;
        }
        if let Some(kids) = late.remove(&n.path) {
            n.children.extend(kids.into_iter().cloned());
        }
        for c in &mut n.children {
            insert(c, late);
        }
    }
    insert(&mut out, &mut by_placer);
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
