//! An index over the expanded tree and its layout, for the script compiler: nodes by path,
//! parents, `ref`s and `#id`s, and where each placed node is in the world.
//!
//! Positions come from the layout (the initial world). A node that layout didn't place (a
//! quest, a component around non-spatial things) takes its nearest placed ancestor's box.

use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;

use crate::expand::value::Target;
use crate::expand::{Instance, Kind, Path};
use crate::layout::{Layout, Size3, Thing};
use crate::structure::plan::Plan;
use crate::version::{OVERWORLD_HEIGHT, OVERWORLD_MIN_Y};
use crate::world::{BlockPos, Turn};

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
    /// Buildings' shells (`<building>/shell`): min corner, turn and plan (stairs, doors).
    pub shells: BTreeMap<Path, (BlockPos, Turn, Rc<Plan>)>,
    pub spawn: BlockPos,
    /// Each component type with `static` members, at its static path
    /// ([`crate::expand::static_path`]): its first instance (path order), which stands in
    /// for the type where an instance is needed (its component, the items its scripts give).
    /// [`Tree::node`] finds these too; they aren't in `nodes`.
    pub statics: BTreeMap<Path, &'t Instance>,
    /// Every placed build (in the initial world or in a case of a reactive `{% if %}`): how
    /// its local box maps to the world, for `box.set` in runtime code (`super::boxes`).
    pub frames: BTreeMap<Path, crate::build::BuildFrame>,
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
            shells: BTreeMap::new(),
            spawn: layout.spawn,
            statics: BTreeMap::new(),
            frames: BTreeMap::new(),
        };
        t.index(root, None);
        // Elements scripts spawn (`spawn_near(at, <x/>)`, built under `<instance>/spawn`): their
        // entities' handlers and functions run like any other's.
        // Items scripts give that are used by right-click: their functions run too
        // (`super::held`).
        let spawned: Vec<(&'t Instance, Path)> = t
            .nodes
            .values()
            .flat_map(|n| {
                n.script_items
                    .iter()
                    .filter(|(_, i)| is_spawned(&i.path) || crate::items::is_usable(i))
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
            if let Thing::Shell(plan) = &p.thing {
                t.shells
                    .entry(p.path.clone())
                    .or_insert((p.min, p.turn, plan.clone()));
            }
        }
        t
    }

    /// Notes the frame of every build placed under `p`, the cases of reactive `{% if %}`s
    /// included (the first placement of a path wins).
    pub fn add_frames(&mut self, p: &crate::layout::Placed<'_>, builds: &crate::build::Builds) {
        if p.thing == Thing::Built
            && let Some(f) = builds.frame(&p.path, p.min, p.turn)
        {
            self.frames.entry(p.path.clone()).or_insert(f);
        }
        for c in p.children.iter().chain(p.cases.iter().flatten()) {
            self.add_frames(c, builds);
        }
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
        self.nodes.get(p).or_else(|| self.statics.get(p)).copied()
    }

    /// The node a value names (`#id`, a `ref`, `#id.ref`).
    pub fn target(&self, t: &Target) -> Option<Path> {
        match t {
            Target::Id(id) => self.ids.get(id).cloned(),
            Target::Ref { owner, name } => {
                let owner = Path(owner.split('/').map(String::from).collect());
                self.refs.get(&(owner, name.clone()))?.first().cloned()
            }
            Target::Inner { of, name } => self.inner(&self.target(of)?, name),
        }
    }

    /// The `ref` `name` written in the markup of the instance at `owner`.
    pub fn ref_node(&self, owner: &Path, name: &str) -> Option<Path> {
        self.refs
            .get(&(owner.clone(), name.to_string()))?
            .first()
            .cloned()
    }

    /// The element with `ref="name"` that the author of `of` wrote inside its markup
    /// (`#biscuit.find`): below `of`, written by `of`'s owner.
    pub fn inner(&self, of: &Path, name: &str) -> Option<Path> {
        let owner = &self.node(of)?.owner;
        self.refs
            .get(&(owner.clone(), name.to_string()))?
            .iter()
            .find(|p| p.0.starts_with(&of.0) && p.0.len() > of.0.len())
            .cloned()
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

    /// The box players are "in" for `enter`/`leave`. Outdoors (not in a building): the whole
    /// column over the element's footprint (user, 2026-11-30). In a building: the element's
    /// own box, at least the full story from where it stands (a floor or a room is laid out
    /// only as tall as what is in it, and a player on the top stairs, jumping, or flying above
    /// the furniture would be outside that).
    pub fn region_box(&self, p: &Path) -> Option<(BlockPos, Size3)> {
        let (min, s) = self.own_box(p)?;
        let Some((_, _, plan)) = self.shell_of(p) else {
            // Outdoors: the whole column over its footprint, from the world's bottom to its
            // build limit (a player flying or standing on a roof above an area is in it).
            return Some((
                BlockPos::new(min.x, OVERWORLD_MIN_Y, min.z),
                Size3 {
                    h: OVERWORLD_HEIGHT,
                    ..s
                },
            ));
        };
        Some((
            min,
            Size3 {
                h: s.h.max(plan.story),
                ..s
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

    /// A room's id (docs/SCRIPT.md, "Room ids"): 1 + its index among the map's rooms in
    /// tree order; `None` if `p` isn't a room with a box.
    pub fn room_id(&self, p: &Path) -> Option<i32> {
        let n = self.nodes.get(p)?;
        if n.kind != Kind::Native("room".into()) || !self.boxes.contains_key(p) {
            return None;
        }
        let i = self
            .nodes
            .range(..p.clone())
            .filter(|(q, n)| n.kind == Kind::Native("room".into()) && self.boxes.contains_key(q))
            .count();
        Some(i as i32 + 1)
    }

    /// The rooms (native `<room>`s with a box) at or under `p`, in tree order.
    pub fn rooms_under(&self, p: &Path) -> Vec<Path> {
        self.nodes
            .range(p.clone()..)
            .take_while(|(q, _)| q.0.starts_with(&p.0))
            .filter(|(q, n)| n.kind == Kind::Native("room".into()) && self.boxes.contains_key(q))
            .map(|(q, _)| q.clone())
            .collect()
    }

    /// The path of the shell of the building a node is in (or is).
    pub fn shell_path(&self, p: &Path) -> Option<Path> {
        let mut cur = Some(p.clone());
        while let Some(c) = cur {
            let sh = c.child("shell");
            if self.shells.contains_key(&sh) {
                return Some(sh);
            }
            cur = self.parent.get(&c).cloned();
        }
        None
    }

    /// The shell of the building a node is in (or is): its plan, placement and floor 0's
    /// stand level.
    fn shell_of(&self, p: &Path) -> Option<&(BlockPos, Turn, Rc<Plan>)> {
        let mut cur = Some(p.clone());
        while let Some(c) = cur {
            if let Some(s) = self.shells.get(&c.child("shell")) {
                return Some(s);
            }
            cur = self.parent.get(&c).cloned();
        }
        None
    }

    /// World cells of a building that are no floor to stand on: stairs (their steps, and the
    /// holes above them) and what lies outside the walls' outline (a round tower's corners).
    fn shell_blocked(&self, shell: &(BlockPos, Turn, Rc<Plan>)) -> BTreeSet<(i32, i32)> {
        let (min, turn, plan) = shell;
        let (w, d) = plan.size;
        let world = |x: i32, z: i32| {
            let (cx, cz) = turn.cell(x, z, w, d);
            (min.x + cx, min.z + cz)
        };
        let mut out = BTreeSet::new();
        for x in 0..w {
            for z in 0..d {
                if !plan.is_inside(x, z) {
                    out.insert(world(x, z));
                }
            }
        }
        for s in &plan.stairs {
            for &(x, z) in s.steps.iter().chain(s.holes(plan.story).iter()) {
                out.insert(world(x, z));
            }
        }
        out
    }

    /// A free cell to stand on in `rooms` (feet level, the cell's corner), nearest `near` (then
    /// the smallest x, z): on the room's floor, not under a placed thing (a prop, a block, an
    /// entity, a marker) at feet or head height, not on stairs. Only the lowest of the rooms
    /// count (a building's ground floor). `None` when every cell is taken.
    pub fn free_spot(&self, rooms: &[Path], near: [f64; 3]) -> Option<BlockPos> {
        let boxed: Vec<(&Path, BlockPos, Size3)> = rooms
            .iter()
            .filter_map(|r| self.boxes.get(r).map(|(m, s)| (r, *m, *s)))
            .collect();
        let low = boxed.iter().map(|(_, m, _)| m.y).min()?;
        let mut best: Option<((i64, i32, i32), BlockPos)> = None;
        for (room, min, s) in boxed.iter().filter(|(_, m, _)| m.y == low) {
            let blocked = self
                .shell_of(room)
                .map(|sh| self.shell_blocked(sh))
                .unwrap_or_default();
            let (x1, z1) = (min.x + s.w - 1, min.z + s.d - 1);
            // Things standing in this room's space at feet or head height.
            let things: Vec<(BlockPos, BlockPos)> = self
                .leaves
                .iter()
                .filter(|(_, t)| !matches!(t, Thing::Shell(_) | Thing::Zone | Thing::Paving(_)))
                .filter_map(|(q, _)| self.boxes.get(q))
                .map(|(m, s)| (*m, m.offset(s.w - 1, s.h - 1, s.d - 1)))
                .filter(|(lo, hi)| {
                    lo.x <= x1
                        && hi.x >= min.x
                        && lo.z <= z1
                        && hi.z >= min.z
                        && lo.y <= min.y + 1
                        && hi.y >= min.y
                })
                .collect();
            for x in min.x..=x1 {
                for z in min.z..=z1 {
                    if blocked.contains(&(x, z))
                        || things.iter().any(|(lo, hi)| {
                            (lo.x..=hi.x).contains(&x) && (lo.z..=hi.z).contains(&z)
                        })
                    {
                        continue;
                    }
                    let (dx, dz) = (f64::from(x) + 0.5 - near[0], f64::from(z) + 0.5 - near[2]);
                    // Squared distance in hundredths of a block, to compare exactly.
                    let key = (((dx * dx + dz * dz) * 100.0).round() as i64, x, z);
                    if best.is_none_or(|(k, _)| key < k) {
                        best = Some((key, BlockPos::new(x, min.y, z)));
                    }
                }
            }
        }
        best.map(|(_, b)| b)
    }

    /// The cell just inside a building's front door, on its ground floor (layout keeps it
    /// free), if `p` is or is in a building with an outside door.
    pub fn door_spot(&self, p: &Path) -> Option<BlockPos> {
        let (min, turn, plan) = self.shell_of(p)?;
        let door = plan.floors.first()?.doors.iter().find(|d| d.exterior)?;
        let (sx, sz) = door.dir.step();
        let (w, d) = plan.size;
        let (cx, cz) = turn.cell(door.x - sx, door.z - sz, w, d);
        let (x, z) = (min.x + cx, min.z + cz);
        // Feet level: the ground-floor room that holds the cell, else the shell's stand level.
        let y = self
            .boxes
            .iter()
            .filter(|(q, _)| {
                self.node(q)
                    .is_some_and(|n| n.kind == Kind::Native("room".into()))
            })
            .filter(|(_, (m, s))| (m.x..m.x + s.w).contains(&x) && (m.z..m.z + s.d).contains(&z))
            .map(|(_, (m, _))| m.y)
            .min()
            .unwrap_or(min.y + 1 + plan.lift);
        Some(BlockPos::new(x, y, z))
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
