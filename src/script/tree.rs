//! An index over the expanded tree and its layout, for the script compiler: nodes by path,
//! parents, `ref`s and `#id`s, and where each placed node is in the world.
//!
//! Positions come from the layout (the initial world). A node that layout didn't place (a
//! quest, a component around non-spatial things) takes its nearest placed ancestor's box.

use std::collections::BTreeMap;

use crate::expand::value::Target;
use crate::expand::{Instance, Kind, Path};
use crate::layout::{Layout, Size3, Thing};
use crate::world::BlockPos;

pub struct Tree<'t> {
    pub root: &'t Instance,
    /// Every node by path (the first one, if a path repeats).
    pub nodes: BTreeMap<Path, &'t Instance>,
    pub parent: BTreeMap<Path, Path>,
    /// `(owner instance, ref name)` -> the nodes with that ref (one, unless inside a
    /// reactive `{% if %}` with the same ref in several branches).
    pub refs: BTreeMap<(Path, String), Vec<Path>>,
    pub ids: BTreeMap<String, Path>,
    /// Placed nodes: min corner and size.
    pub boxes: BTreeMap<Path, (BlockPos, Size3)>,
    /// Areas (and the map) with their road's centre line (feet level).
    pub roads: BTreeMap<Path, Vec<BlockPos>>,
    /// Whether layout placed the node as a leaf (block, build, entity, marker).
    pub leaves: BTreeMap<Path, Thing>,
    pub spawn: BlockPos,
}

impl<'t> Tree<'t> {
    pub fn new(root: &'t Instance, layout: &Layout<'_>) -> Tree<'t> {
        let mut t = Tree {
            root,
            nodes: BTreeMap::new(),
            parent: BTreeMap::new(),
            refs: BTreeMap::new(),
            ids: BTreeMap::new(),
            boxes: BTreeMap::new(),
            roads: BTreeMap::new(),
            leaves: BTreeMap::new(),
            spawn: layout.spawn,
        };
        t.index(root, None);
        // Elements scripts spawn (`spawn_near(at, <x/>)`, built under `<instance>/spawn`): their
        // entities' handlers and functions run like any other's.
        let spawned: Vec<(&'t Instance, Path)> = t
            .nodes
            .values()
            .flat_map(|n| {
                n.script_items
                    .iter()
                    .filter(|(_, i)| is_spawned(&i.path))
                    .map(|(_, i)| (i, n.path.clone()))
            })
            .collect();
        for (i, parent) in spawned {
            t.index(i, Some(&parent));
        }
        for p in layout.root.walk() {
            t.boxes.entry(p.path.clone()).or_insert((p.min, p.size));
            if !p.road.is_empty() {
                t.roads.entry(p.path.clone()).or_insert(p.road.clone());
            }
            if p.thing.is_leaf() {
                t.leaves.entry(p.path.clone()).or_insert(p.thing.clone());
            }
        }
        t
    }

    fn index(&mut self, n: &'t Instance, parent: Option<&Path>) {
        if self.nodes.contains_key(&n.path) {
            return;
        }
        self.nodes.insert(n.path.clone(), n);
        if let Some(p) = parent {
            self.parent.insert(n.path.clone(), p.clone());
        }
        if let Some(r) = &n.ref_name {
            self.refs
                .entry((n.owner.clone(), r.clone()))
                .or_default()
                .push(n.path.clone());
        }
        if let Some(id) = &n.id {
            self.ids.entry(id.clone()).or_insert(n.path.clone());
        }
        for c in &n.children {
            self.index(c, Some(&n.path));
        }
    }

    pub fn node(&self, p: &Path) -> Option<&'t Instance> {
        self.nodes.get(p).copied()
    }

    /// The node a value names (`#id`, a `ref`, a quest step).
    pub fn target(&self, t: &Target) -> Option<Path> {
        match t {
            Target::Id(id) => self.ids.get(id).cloned(),
            Target::Ref { owner, name } => {
                let owner = Path(owner.split('/').map(String::from).collect());
                self.refs.get(&(owner, name.clone()))?.first().cloned()
            }
            Target::Step { quest, key } => self.step(&self.target(quest)?, key),
        }
    }

    /// The `ref` `name` written in the markup of the instance at `owner`.
    pub fn ref_node(&self, owner: &Path, name: &str) -> Option<Path> {
        self.refs
            .get(&(owner.clone(), name.to_string()))?
            .first()
            .cloned()
    }

    /// The step with `key` of the quest at `quest`.
    pub fn step(&self, quest: &Path, key: &str) -> Option<Path> {
        let q = self.node(quest)?;
        q.walk()
            .into_iter()
            .find(|n| {
                n.kind == Kind::Native("step".into())
                    && matches!(n.attr("key").map(|a| &a.value), Some(crate::expand::Value::Text(k)) if k == key)
            })
            .map(|n| n.path.clone())
    }

    /// The steps of the quest at `quest`, in source order (the order they are done in).
    pub fn steps(&self, quest: &Path) -> Vec<Path> {
        self.node(quest)
            .map(|q| {
                q.walk()
                    .into_iter()
                    .filter(|n| n.kind == Kind::Native("step".into()))
                    .map(|n| n.path.clone())
                    .collect()
            })
            .unwrap_or_default()
    }

    /// The nearest ancestor of `p` (not `p` itself) that `pred` accepts.
    pub fn parent_where(&self, p: &Path, pred: impl Fn(&Instance) -> bool) -> Option<Path> {
        let mut cur = self.parent.get(p).cloned();
        while let Some(c) = cur {
            if self.node(&c).is_some_and(&pred) {
                return Some(c);
            }
            cur = self.parent.get(&c).cloned();
        }
        None
    }

    /// The box layout gave the node, or else the union of its placed descendants' (a
    /// placeholder is placed as a marker at `<path>/marker`).
    pub fn own_box(&self, p: &Path) -> Option<(BlockPos, Size3)> {
        if let Some(b) = self.boxes.get(p) {
            return Some(*b);
        }
        let mut lo: Option<BlockPos> = None;
        let mut hi: Option<BlockPos> = None;
        for (q, (min, s)) in self.boxes.range(p.clone()..) {
            if !q.0.starts_with(&p.0) {
                break;
            }
            let max = min.offset(s.w - 1, s.h - 1, s.d - 1);
            lo = Some(lo.map_or(*min, |l| {
                BlockPos::new(l.x.min(min.x), l.y.min(min.y), l.z.min(min.z))
            }));
            hi = Some(hi.map_or(max, |h| {
                BlockPos::new(h.x.max(max.x), h.y.max(max.y), h.z.max(max.z))
            }));
        }
        let (lo, hi) = (lo?, hi?);
        Some((
            lo,
            Size3 {
                w: hi.x - lo.x + 1,
                h: hi.y - lo.y + 1,
                d: hi.z - lo.z + 1,
            },
        ))
    }

    /// The node's box, or its nearest placed ancestor's.
    pub fn bbox(&self, p: &Path) -> Option<(BlockPos, Size3)> {
        let mut cur = Some(p.clone());
        while let Some(c) = cur {
            if let Some(b) = self.own_box(&c) {
                return Some(b);
            }
            cur = self.parent.get(&c).cloned();
        }
        None
    }

    /// The middle of the node's box (the map's root: the spawn).
    pub fn center(&self, p: &Path) -> [f64; 3] {
        if p == &self.root.path {
            return feet(self.spawn);
        }
        match self.bbox(p) {
            Some((min, s)) => [
                f64::from(min.x) + f64::from(s.w) / 2.0,
                f64::from(min.y) + f64::from(s.h) / 2.0,
                f64::from(min.z) + f64::from(s.d) / 2.0,
            ],
            None => feet(self.spawn),
        }
    }

    /// A spot on the road near the node, where players can stand: the closest point of the
    /// nearest enclosing area's road (the spawn if none).
    pub fn road_spot(&self, p: &Path) -> BlockPos {
        let c = self.center(p);
        let mut cur = Some(p.clone());
        while let Some(at) = cur {
            if let Some(road) = self.roads.get(&at) {
                let d = |b: &BlockPos| {
                    let (dx, dz) = (f64::from(b.x) + 0.5 - c[0], f64::from(b.z) + 0.5 - c[2]);
                    dx * dx + dz * dz
                };
                let mut best: Option<&BlockPos> = None;
                for b in road {
                    if best.is_none_or(|x| d(b) < d(x)) {
                        best = Some(b);
                    }
                }
                if let Some(b) = best {
                    return *b;
                }
            }
            cur = self.parent.get(&at).cloned();
        }
        self.spawn
    }
}

/// Whether `p` is the root of an element a script spawns (`<instance>/spawn/<element>`).
pub fn is_spawned(p: &Path) -> bool {
    p.0.len() >= 2 && p.0[p.0.len() - 2] == "spawn"
}

/// The middle of a block at feet level.
fn feet(b: BlockPos) -> [f64; 3] {
    [f64::from(b.x) + 0.5, f64::from(b.y), f64::from(b.z) + 0.5]
}
