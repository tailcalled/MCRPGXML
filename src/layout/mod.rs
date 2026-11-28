//! Layout v0: where everything in the initial world goes (docs/LAYOUT.md).
//!
//! Two passes, as LANGUAGE.md §8 describes. **Measure** (bottom-up) turns each spatial
//! instance into an [`Item`]: its footprint, and its children's offsets inside it, computed by
//! the container's layout. **Place** (top-down) turns offsets into world positions
//! ([`Placed`]). Leaves are vanilla blocks (1x1x1), entities (1x2x1), `build` props (the
//! bounding box of their blocks) and markers for placeholder components.
//!
//! Layouts: `route` for `<map>` (areas one after another along a gently winding road that
//! never crosses itself, because it always advances east) and `<area>` (children in order
//! along the road, by `side`; loose props anchored by `at` or scattered); `contents` (children
//! join the parent's layout; `<group>`'s and `<pick>`'s default); `scatter`, `grid`, `stack`.
//! Layouts not implemented yet (`anchor`, `split`, `cluster`, `overlay`) pack their children in
//! rows, with one warning per layout. Placeholders pack their children too, next to a marker.
//!
//! Everything random is keyed by tree path; every search has a hard cap; things that don't fit
//! are errors saying how much is missing. The ground is behind [`ground::Ground`] (a flat
//! stand-in for now). Only the initial state is laid out ([`Initial`], the reactive seam).

pub mod ground;
pub mod pack;
mod route;

pub use route::ROAD_HALF;

#[cfg(test)]
mod tests;

use std::collections::BTreeMap;

use crate::build::Builds;
use crate::expand::value::Value;
use crate::expand::{Instance, Kind, Path};
use crate::reactive::Initial;
use crate::rng::Rng;
use crate::syntax::ast::Registry;
use crate::syntax::diag::Diagnostic;
use crate::syntax::source::Span;
use crate::world::BlockPos;

use ground::Ground;

/// Extents: `w` along x, `h` up, `d` along z.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Size3 {
    pub w: i32,
    pub h: i32,
    pub d: i32,
}

/// What a placed node is, for realize.
#[derive(Clone, PartialEq, Debug)]
pub enum Thing {
    /// A vanilla block (its instance says which, and holds any items).
    Block,
    /// A `build` prop: its blocks are in [`Builds`] under the path.
    Built,
    /// A vanilla entity.
    Entity,
    /// A marker for something not implemented: a placeholder component, or a native element
    /// layout can't build yet (`spawner`, `pickup`). Drawn as a coloured block with a sign.
    Marker { name: String, lines: Vec<String> },
    /// The reserved footprint of a placeholder component that has children or a `size`
    /// (realize outlines it in the marker's colour).
    Reserved { name: String },
    /// A container that draws nothing itself (a component instance, a group, a room...).
    Container,
    /// An `<area>` or the `<map>`: it has a road.
    Area,
}

impl Thing {
    pub fn is_leaf(&self) -> bool {
        matches!(
            self,
            Thing::Block | Thing::Built | Thing::Entity | Thing::Marker { .. }
        )
    }
}

/// A measured node: footprint plus children at offsets (relative to its min corner in x/z,
/// and to its stand level in y).
#[derive(Debug)]
pub struct Item<'t> {
    pub inst: &'t Instance,
    pub path: Path,
    pub thing: Thing,
    pub size: Size3,
    /// The lowest block relative to stand level (negative if it digs in).
    pub y0: i32,
    pub kids: Vec<Kid<'t>>,
    /// The z (local) of the road through it: areas have one, wrappers pass their child's on.
    pub road_z: Option<i32>,
    /// The road's centre line (local x, z), for areas and the map.
    pub road: Vec<(i32, i32)>,
    /// Its size is (partly) a stand-in: it holds a placeholder component, whose real size is
    /// unknown until the component is defined. Misfits involving it are warnings.
    pub stand_in: bool,
}

#[derive(Debug)]
pub struct Kid<'t> {
    pub dx: i32,
    pub dy: i32,
    pub dz: i32,
    pub item: Item<'t>,
}

impl<'t> Item<'t> {
    fn leaf(inst: &'t Instance, path: Path, thing: Thing, size: Size3, y0: i32) -> Item<'t> {
        Item {
            inst,
            path,
            stand_in: matches!(thing, Thing::Marker { .. }),
            thing,
            size,
            y0,
            kids: Vec::new(),
            road_z: None,
            road: Vec::new(),
        }
    }

    fn container(inst: &'t Instance, thing: Thing, kids: Vec<Kid<'t>>) -> Item<'t> {
        let (size, y0) = pack::bounds_of(&kids);
        Item {
            inst,
            path: inst.path.clone(),
            thing,
            size,
            y0,
            stand_in: kids.iter().any(|k| k.item.stand_in),
            kids,
            road_z: None,
            road: Vec::new(),
        }
    }
}

/// A node with its world position.
#[derive(Debug)]
pub struct Placed<'t> {
    pub inst: &'t Instance,
    pub path: Path,
    pub thing: Thing,
    /// The min corner; `y` is the lowest block.
    pub min: BlockPos,
    pub size: Size3,
    /// For areas and the map: the road's centre line at stand level.
    pub road: Vec<BlockPos>,
    pub children: Vec<Placed<'t>>,
}

impl<'t> Placed<'t> {
    /// The max corner (inclusive).
    pub fn max(&self) -> BlockPos {
        self.min
            .offset(self.size.w - 1, self.size.h - 1, self.size.d - 1)
    }

    /// This node and everything below it, depth first.
    pub fn walk(&self) -> Vec<&Placed<'t>> {
        let mut out = vec![self];
        for c in &self.children {
            out.extend(c.walk());
        }
        out
    }

    /// The placed node for an instance path (the first, for a path with a marker child).
    pub fn find(&self, path: &Path) -> Option<&Placed<'t>> {
        self.walk().into_iter().find(|p| &p.path == path)
    }

    pub fn contains_xz(&self, x: i32, z: i32) -> bool {
        let m = self.max();
        (self.min.x..=m.x).contains(&x) && (self.min.z..=m.z).contains(&z)
    }
}

/// The result of layout.
#[derive(Debug)]
pub struct Layout<'t> {
    /// The map, placed.
    pub root: Placed<'t>,
    /// Where players appear: on the road at the start of the route (feet position).
    pub spawn: BlockPos,
    /// Facing along the route (degrees; -90 = east).
    pub spawn_yaw: f32,
    /// The ground to paint: everything placed plus a margin (x/z; y is the stand level).
    pub ground: (BlockPos, BlockPos),
    pub diagnostics: Vec<Diagnostic>,
}

impl<'t> Layout<'t> {
    pub fn errors(&self) -> usize {
        self.diagnostics.iter().filter(|d| d.is_error()).count()
    }

    /// Every leaf (block, built prop, entity, marker), in tree order.
    pub fn leaves(&self) -> Vec<&Placed<'t>> {
        self.root
            .walk()
            .into_iter()
            .filter(|p| p.thing.is_leaf())
            .collect()
    }

    /// The map's direct areas, in route order.
    pub fn route_areas(&self) -> Vec<&Placed<'t>> {
        self.root
            .children
            .iter()
            .map(|c| {
                let mut n = c;
                while n.thing != Thing::Area && n.children.len() == 1 {
                    n = &n.children[0];
                }
                n
            })
            .collect()
    }
}

/// Side of the road, for children of a route.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Side {
    Left,
    Right,
    Center,
    Across,
}

/// Reads placement attributes (with initial values for runtime ones).
pub(crate) struct Attrs<'c> {
    pub initial: &'c Initial,
}

impl Attrs<'_> {
    pub fn value(&self, inst: &Instance, name: &str) -> Option<Value> {
        inst.attr(name).map(|a| self.initial.value(&a.value))
    }

    pub fn int(&self, inst: &Instance, name: &str) -> Option<i32> {
        match self.value(inst, name)? {
            Value::Int(n) => Some(n),
            _ => None,
        }
    }

    pub fn text(&self, inst: &Instance, name: &str) -> Option<String> {
        match self.value(inst, name)? {
            Value::Text(t) => Some(t),
            Value::Enum { variant, .. } => Some(variant),
            _ => None,
        }
    }

    pub fn size(&self, inst: &Instance) -> Option<(i32, i32)> {
        match self.value(inst, "size")? {
            Value::Size(w, d) => Some((w, d)),
            _ => None,
        }
    }

    pub fn side(&self, inst: &Instance) -> Option<Side> {
        match self.text(inst, "side")?.as_str() {
            "left" => Some(Side::Left),
            "right" => Some(Side::Right),
            "center" => Some(Side::Center),
            "across" => Some(Side::Across),
            _ => None,
        }
    }
}

/// Measures the expanded tree.
pub(crate) struct Measurer<'c> {
    pub attrs: Attrs<'c>,
    pub builds: &'c Builds,
    /// The layout stream; forked by tree path for every draw.
    pub rng: Rng,
    pub diags: Vec<Diagnostic>,
    /// Layouts packed in rows instead (not implemented yet): name -> (count, first span).
    fallbacks: BTreeMap<String, (usize, Span)>,
}

/// Elements that take no space (LANGUAGE.md §8: "Non-spatial elements take no space").
const NON_SPATIAL: [&str; 7] = ["quest", "step", "reward", "drop", "trade", "lore", "page"];

impl<'c> Measurer<'c> {
    fn initial(&self) -> &'c Initial {
        self.attrs.initial
    }

    /// The items `inst` contributes to its parent's layout: none (non-spatial), one, or
    /// several (a `contents` element's children).
    pub fn items<'t>(&mut self, inst: &'t Instance) -> Vec<Item<'t>> {
        match &inst.kind {
            Kind::Text(_) | Kind::Test(_) | Kind::Switch | Kind::Case { .. } => {
                // Switches never reach here (`Initial::children` resolves them); a test root
                // is laid out by its child.
                self.children_items(inst)
            }
            Kind::Vanilla { registry, .. } => match registry {
                Registry::Item => Vec::new(),
                Registry::Entity => vec![Item::leaf(
                    inst,
                    inst.path.clone(),
                    Thing::Entity,
                    Size3 { w: 1, h: 2, d: 1 },
                    0,
                )],
                Registry::Block => vec![Item::leaf(
                    inst,
                    inst.path.clone(),
                    Thing::Block,
                    Size3 { w: 1, h: 1, d: 1 },
                    0,
                )],
            },
            Kind::Native(n) if NON_SPATIAL.contains(&n.as_str()) => Vec::new(),
            Kind::Native(n) if n == "pick" => self.children_items(inst),
            Kind::Native(n) if n == "spawner" || n == "pickup" => {
                let lines = inst
                    .children
                    .iter()
                    .filter_map(|c| match &c.kind {
                        Kind::Vanilla { id, .. } => Some(id.clone()),
                        Kind::Component { name, .. } | Kind::Placeholder(name) => {
                            Some(name.clone())
                        }
                        _ => None,
                    })
                    .collect();
                vec![self.marker(inst, n, lines)]
            }
            Kind::Native(n) if n == "area" || n == "map" => {
                let kids = self.children_items(inst);
                vec![route::area(self, inst, kids)]
            }
            Kind::Native(n) => {
                let default = match n.as_str() {
                    "group" => "contents",
                    "room" => "anchor",
                    "floor" => "split",
                    _ => "pack",
                };
                let layout = self
                    .attrs
                    .text(inst, "layout")
                    .unwrap_or_else(|| default.to_string());
                if layout == "contents" {
                    return self.children_items(inst);
                }
                let kids = self.children_items(inst);
                if kids.is_empty() {
                    return Vec::new();
                }
                vec![self.arrange(inst, &layout, kids)]
            }
            Kind::Component { build: true, .. } => {
                let bx = self.builds.boxes.get(&inst.path);
                let (size, y0) = match bx.and_then(|b| b.bounds()) {
                    Some((lo, hi)) => (
                        Size3 {
                            w: hi.0 - lo.0 + 1,
                            h: hi.1 - lo.1 + 1,
                            d: hi.2 - lo.2 + 1,
                        },
                        lo.1,
                    ),
                    None => (Size3 { w: 1, h: 1, d: 1 }, 0),
                };
                vec![Item::leaf(inst, inst.path.clone(), Thing::Built, size, y0)]
            }
            Kind::Component { .. } => {
                let mut kids = self.children_items(inst);
                match kids.len() {
                    0 => Vec::new(),
                    1 => {
                        // The component is the item (its placement attributes are on it);
                        // its root element is the only thing inside.
                        let child = kids.remove(0);
                        let road_z = child.road_z;
                        let mut item = Item::container(
                            inst,
                            Thing::Container,
                            vec![Kid {
                                dx: 0,
                                dy: 0,
                                dz: 0,
                                item: child,
                            }],
                        );
                        item.road_z = road_z;
                        vec![item]
                    }
                    _ => vec![Item::container(inst, Thing::Container, pack::pack(kids))],
                }
            }
            Kind::Placeholder(name) => {
                let lines: Vec<String> = inst
                    .children
                    .iter()
                    .filter_map(|c| match &c.kind {
                        Kind::Text(v) => Some(self.initial().value(v).to_text()),
                        _ => None,
                    })
                    .collect();
                let kids = self.children_items(inst);
                let size = self.attrs.size(inst);
                let length = self.attrs.int(inst, "length");
                if kids.is_empty() && size.is_none() && length.is_none() {
                    return vec![self.marker(inst, name, lines)];
                }
                let mut all = vec![self.marker(inst, name, lines)];
                all.extend(kids);
                let packed = pack::pack(all);
                // A one-block margin, where realize draws the outline.
                let mut kids: Vec<Kid<'t>> = packed
                    .into_iter()
                    .map(|k| Kid {
                        dx: k.dx + 1,
                        dz: k.dz + 1,
                        ..k
                    })
                    .collect();
                let (mut s, y0) = pack::bounds_of(&kids);
                s.w += 1;
                s.d += 1;
                let (want_w, want_d) = (
                    length.or(size.map(|s| s.0)).unwrap_or(0),
                    size.map_or(0, |s| s.1),
                );
                // Centre the contents in a larger requested footprint.
                let (gw, gd) = ((want_w - s.w).max(0), (want_d - s.d).max(0));
                for k in &mut kids {
                    k.dx += gw / 2;
                    k.dz += gd / 2;
                }
                s.w += gw;
                s.d += gd;
                vec![Item {
                    inst,
                    path: inst.path.clone(),
                    thing: Thing::Reserved { name: name.clone() },
                    size: Size3 {
                        w: s.w,
                        h: s.h,
                        d: s.d,
                    },
                    y0,
                    kids,
                    road_z: None,
                    road: Vec::new(),
                    stand_in: true,
                }]
            }
        }
    }

    /// The items of `inst`'s children (in the initial world), in order.
    pub fn children_items<'t>(&mut self, inst: &'t Instance) -> Vec<Item<'t>> {
        let initial = self.initial();
        let mut out = Vec::new();
        for c in initial.children(inst) {
            out.extend(self.items(c));
        }
        out
    }

    fn marker<'t>(&self, inst: &'t Instance, name: &str, lines: Vec<String>) -> Item<'t> {
        Item::leaf(
            inst,
            inst.path.child("marker"),
            Thing::Marker {
                name: name.to_string(),
                lines,
            },
            Size3 { w: 1, h: 2, d: 1 },
            0,
        )
    }

    /// A container with a non-route layout.
    fn arrange<'t>(&mut self, inst: &'t Instance, layout: &str, kids: Vec<Item<'t>>) -> Item<'t> {
        let rng = self.rng.fork_path(inst.path.segments());
        let placed = match layout {
            "grid" => {
                let spacing = self.attrs.int(inst, "spacing").unwrap_or(1);
                let jitter = self.attrs.int(inst, "jitter").unwrap_or(0);
                pack::grid(kids, spacing, jitter, &self.rng)
            }
            "stack" => pack::stack(kids),
            "scatter" => match pack::scatter(kids, &rng) {
                Ok(k) => k,
                Err(items) => {
                    self.diags.push(
                        Diagnostic::error(
                            inst.span,
                            format!(
                                "the {} children of this `scatter` don't fit even after it grew {} times",
                                items.len(),
                                pack::MAX_GROW
                            ),
                        )
                        .note("they are packed in rows instead"),
                    );
                    pack::pack(items)
                }
            },
            "pack" => pack::pack(kids),
            other => {
                let e = self
                    .fallbacks
                    .entry(other.to_string())
                    .or_insert((0, inst.span));
                e.0 += 1;
                pack::pack(kids)
            }
        };
        Item::container(inst, Thing::Container, placed)
    }

    fn finish(&mut self) {
        for (name, (n, span)) in std::mem::take(&mut self.fallbacks) {
            self.diags.push(
                Diagnostic::warning(
                    span,
                    format!("layout `{name}` isn't implemented yet: its children are packed in rows ({n} container(s))"),
                )
                .note("layout v0 implements `route`, `contents`, `scatter`, `grid` and `stack` (docs/LAYOUT.md)"),
            );
        }
    }
}

/// Turns measured offsets into world positions.
fn place<'t>(item: Item<'t>, x: i32, stand_y: i32, z: i32) -> Placed<'t> {
    Placed {
        inst: item.inst,
        path: item.path,
        thing: item.thing,
        min: BlockPos::new(x, stand_y + item.y0, z),
        size: item.size,
        road: item
            .road
            .iter()
            .map(|&(rx, rz)| BlockPos::new(x + rx, stand_y, z + rz))
            .collect(),
        children: item
            .kids
            .into_iter()
            .map(|k| place(k.item, x + k.dx, stand_y + k.dy, z + k.dz))
            .collect(),
    }
}

/// The `<map>` node under the root (through the map component's instance node).
pub fn find_map(root: &Instance) -> Option<&Instance> {
    let mut n = root;
    for _ in 0..64 {
        if n.kind == Kind::Native("map".into()) {
            return Some(n);
        }
        n = n.children.first()?;
    }
    None
}

/// Lays out the initial world of the map under `root`.
pub fn layout<'t>(
    root: &'t Instance,
    builds: &Builds,
    initial: &Initial,
    ground: &dyn Ground,
    seed: u64,
) -> Result<Layout<'t>, Diagnostic> {
    let Some(map) = find_map(root) else {
        return Err(
            Diagnostic::error(root.span, "there is no `<map>` to lay out here").note(
                "`rmlc build` builds the map: the component whose outermost element is `<map>`",
            ),
        );
    };
    let mut m = Measurer {
        attrs: Attrs { initial },
        builds,
        rng: Rng::new(seed).fork("layout"),
        diags: Vec::new(),
        fallbacks: BTreeMap::new(),
    };
    let kids = m.children_items(map);
    let item = route::map(&mut m, map, kids);
    m.finish();
    let placed = place(item, 0, ground.stand_y(0, 0), 0);
    let start = placed
        .road
        .first()
        .copied()
        .unwrap_or(BlockPos::new(0, ground.stand_y(0, 0), 0));
    let spawn = BlockPos::new(start.x, ground.stand_y(start.x, start.z), start.z);
    let (lo, hi) = (placed.min, placed.max());
    let g = ground::EDGE_MARGIN;
    let mut out = Layout {
        ground: (
            BlockPos::new(lo.x - g, spawn.y, lo.z - g),
            BlockPos::new(hi.x + g, spawn.y, hi.z + g),
        ),
        root: placed,
        spawn,
        spawn_yaw: -90.0,
        diagnostics: m.diags,
    };
    check_overlaps(&mut out);
    Ok(out)
}

/// A guard: leaves must never overlap (layouts place them apart by construction).
fn check_overlaps(l: &mut Layout<'_>) {
    let mut leaves: Vec<(BlockPos, BlockPos, &Placed<'_>)> = l
        .leaves()
        .into_iter()
        .map(|p| (p.min, p.max(), p))
        .collect();
    leaves.sort_by_key(|(a, _, _)| (a.x, a.z, a.y));
    let mut found = Vec::new();
    for i in 0..leaves.len() {
        let (a0, a1, pa) = leaves[i];
        for &(b0, b1, pb) in &leaves[i + 1..] {
            if b0.x > a1.x {
                break;
            }
            let apart = b0.z > a1.z || b1.z < a0.z || b0.y > a1.y || b1.y < a0.y;
            if !apart && found.len() < 20 {
                found.push(
                    Diagnostic::error(
                        pb.inst.span,
                        format!("layout bug: `{}` overlaps `{}`", pb.path, pa.path),
                    )
                    .note("please report this: layouts are meant to keep things apart"),
                );
            }
        }
    }
    l.diagnostics.extend(found);
}
