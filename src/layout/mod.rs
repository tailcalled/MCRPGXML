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
//! join the parent's layout; `<group>`'s default); `scatter`, `grid`, `stack`.
//! Layouts not implemented yet (`anchor`, `split`, `cluster`, `overlay`) pack their children in
//! rows, with one warning per layout. Placeholders pack their children too, next to a marker.
//!
//! Everything is written facing forward (front at -z); parents turn their children in quarter
//! turns ([`Item::turned`], [`Turn`]) to face the road or the parent's front, unless `facing`
//! says otherwise. `at="hearth"` places a child at a `box.mark` of a build in its parent
//! ([`marks`]); `at` and `facing` also name the built-in spots a layout offers
//! (`road_exit`, `center`: [`spots`]). A reactive `{% if %}` reserves its largest case, a reactive build the union of
//! its variants (docs/LAYOUT.md).
//!
//! Everything random is keyed by tree path; every search has a hard cap; things that don't fit
//! are errors saying how much is missing. The ground is behind [`ground::Ground`] (a flat
//! stand-in for now). Only the initial state is placed ([`Initial`], the reactive seam).

pub mod ground;
mod marks;
pub mod pack;
mod route;
pub mod spots;

pub use route::ROAD_HALF;

#[cfg(test)]
mod spot_tests;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod turn_tests;

use std::collections::BTreeMap;

use crate::build::Builds;
use crate::expand::value::Value;
use crate::expand::{Instance, Kind, Path};
use crate::reactive::Initial;
use crate::rng::Rng;
use crate::syntax::ast::Registry;
use crate::syntax::diag::Diagnostic;
use crate::syntax::source::Span;
use crate::world::{BlockPos, Turn};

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
#[derive(Clone, Debug)]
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
    /// How far it is turned from "forward" (front at -z), relative to the frame it was
    /// measured in; [`Item::turned`] composes turns down the whole subtree.
    pub turn: Turn,
    /// A loose prop (a block, `build` prop or entity, or a reactive `{% if %}` of them): an
    /// area scatters it instead of lining it up along the road.
    pub loose: bool,
    /// Placed at a `box.mark` of this `build` prop (`at="hearth"`): it may stand inside the
    /// prop's footprint.
    pub at_owner: Option<Path>,
}

#[derive(Clone, Debug)]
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
            loose: matches!(thing, Thing::Block | Thing::Built | Thing::Entity),
            turn: Turn::NONE,
            at_owner: None,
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
            turn: Turn::NONE,
            loose: false,
            at_owner: None,
        }
    }

    /// Whether layout may turn it: anything except an area or what wraps one (an area's road
    /// always runs east, along the route).
    pub fn can_turn(&self) -> bool {
        self.road_z.is_none() && route::item_road(self).is_empty()
    }

    /// The item turned by `t` in its own footprint: the footprint (w and d swap on odd
    /// turns), every child's offset, and every child, recursively. Leaves keep the composed
    /// turn, which realize applies to block states, `build` boxes, marks and entity yaw.
    pub fn turned(mut self, t: Turn) -> Item<'t> {
        self.turn_by(t);
        self
    }

    /// [`Item::turned`], in place.
    pub fn turn_by(&mut self, t: Turn) {
        if t == Turn::NONE {
            return;
        }
        let (w, d) = (self.size.w, self.size.d);
        self.kids = std::mem::take(&mut self.kids)
            .into_iter()
            .map(|k| {
                let (dx, dz, _, _) = t.rect(k.dx, k.dz, k.item.size.w, k.item.size.d, w, d);
                Kid {
                    dx,
                    dy: k.dy,
                    dz,
                    item: k.item.turned(t),
                }
            })
            .collect();
        (self.size.w, self.size.d) = t.size(w, d);
        self.turn = self.turn.then(t);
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
    /// Its turn from "forward" in the world (front at -z = north when `Turn::NONE`).
    pub turn: Turn,
    /// Placed at a mark of this `build` prop (see [`Item::at_owner`]).
    pub at_owner: Option<Path>,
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

impl Side {
    pub fn parse(s: &str) -> Option<Side> {
        match s {
            "left" => Some(Side::Left),
            "right" => Some(Side::Right),
            "center" => Some(Side::Center),
            "across" => Some(Side::Across),
            _ => None,
        }
    }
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
    /// Built-in spots named inside placeholders: placeholder -> (spots, first span).
    placeholder_spots: BTreeMap<String, (Vec<String>, Span)>,
    /// Warnings already given (source offset and message): a component used many times
    /// warns once.
    warned: std::collections::BTreeSet<(Option<(u32, u32)>, String)>,
    /// The turns [`spots::face`] chose in a container's first pass ([`Measurer::two_pass`]).
    pub(super) decided: Vec<spots::Decided>,
    /// In a container's second pass: the turn each spot-facing child keeps (by path).
    pub(super) keep: BTreeMap<Path, Turn>,
    /// Whether [`Measurer::two_pass`] may take its second pass (off only in a test that
    /// checks the examples don't need one).
    pub(super) second_pass: bool,
}

/// Elements that take no space (LANGUAGE.md §8: "Non-spatial elements take no space").
const NON_SPATIAL: [&str; 7] = ["quest", "step", "reward", "drop", "trade", "lore", "page"];

impl<'c> Measurer<'c> {
    pub(super) fn new(initial: &'c Initial, builds: &'c Builds, rng: Rng) -> Measurer<'c> {
        Measurer {
            attrs: Attrs { initial },
            builds,
            rng,
            diags: Vec::new(),
            fallbacks: BTreeMap::new(),
            placeholder_spots: BTreeMap::new(),
            warned: Default::default(),
            decided: Vec::new(),
            keep: BTreeMap::new(),
            second_pass: true,
        }
    }

    fn initial(&self) -> &'c Initial {
        self.attrs.initial
    }

    /// Reports a warning once per source position and message.
    pub fn warn_once(&mut self, d: Diagnostic) {
        if self
            .warned
            .insert((d.span.map(|s| (s.file.0, s.start)), d.message.clone()))
        {
            self.diags.push(d);
        }
    }

    /// The items `inst` contributes to its parent's layout: none (non-spatial), one, or
    /// several (a `contents` element's children).
    pub fn items<'t>(&mut self, inst: &'t Instance) -> Vec<Item<'t>> {
        match &inst.kind {
            Kind::Switch => self.switch(inst),
            Kind::Text(_) | Kind::Test(_) | Kind::Case { .. } => {
                // A test root is laid out by its child.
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
                vec![self.two_pass(inst, kids, |m, kids| route::area(m, inst, kids))]
            }
            Kind::Native(n) => {
                let layout = self
                    .attrs
                    .text(inst, "layout")
                    .unwrap_or_else(|| spots::default_layout(n).to_string());
                if layout == "contents" {
                    return self.children_items(inst);
                }
                let kids = self.children_items(inst);
                if kids.is_empty() {
                    return Vec::new();
                }
                vec![self.two_pass(inst, kids, |m, kids| m.arrange(inst, &layout, kids))]
            }
            Kind::Component { build: true, .. } => {
                let (size, y0) = match self.builds.extent(&inst.path) {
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
                let built = Item::leaf(inst, inst.path.clone(), Thing::Built, size, y0);
                // A build with markup: its children stand at its marks (`at="hearth"`) or
                // beside it.
                let kids = self.children_items(inst);
                if kids.is_empty() {
                    return vec![built];
                }
                let kids = self.two_pass(inst, kids, |m, kids| {
                    m.packed(inst, Some(built.clone()), kids)
                });
                vec![Item::container(inst, Thing::Container, kids)]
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
                    _ => {
                        let kids = self.two_pass(inst, kids, |m, kids| m.packed(inst, None, kids));
                        vec![Item::container(inst, Thing::Container, kids)]
                    }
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
                // A placeholder has no spots: `at="hearth"` inside it is placed loosely, and
                // `facing="center"` keeps the automatic direction (warnings).
                let (kids, at) = marks::split(self, inst, kids, &spots::NONE, Some(name));
                debug_assert!(at.is_empty());
                let mut all = vec![self.marker(inst, name, lines)];
                for k in kids {
                    let t = self.facing(&k, Turn::NONE);
                    all.push(k.turned(t));
                }
                let mut packed = pack::pack(all);
                spots::face(self, inst, &mut packed, &[], &[], Some(name));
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
                    turn: Turn::NONE,
                    loose: false,
                    at_owner: None,
                }]
            }
        }
    }

    /// The items of `inst`'s children, in order. A reactive `{% if %}` (a `Switch`) is one
    /// item holding its initial case, sized for its largest case ([`Measurer::switch`]).
    pub fn children_items<'t>(&mut self, inst: &'t Instance) -> Vec<Item<'t>> {
        let mut out = Vec::new();
        for c in &inst.children {
            out.extend(self.items(c));
        }
        out
    }

    /// A reactive `{% if %}`: every case is measured (packed in rows), and the item reserves
    /// the largest width, depth and height of them all, so whichever case the state picks
    /// later fits. It holds the initial case (the only one realize draws for now).
    fn switch<'t>(&mut self, sw: &'t Instance) -> Vec<Item<'t>> {
        let initial = self.initial().case(sw);
        let mut init_kids: Vec<Kid<'t>> = Vec::new();
        let (mut w, mut d, mut lo, mut hi) = (0, 0, i32::MAX, i32::MIN);
        let (mut any, mut loose, mut stand_in) = (false, true, false);
        for case in &sw.children {
            let items = self.children_items(case);
            if items.is_empty() {
                continue;
            }
            any = true;
            loose &= items.iter().all(|i| i.loose);
            stand_in |= items.iter().any(|i| i.stand_in);
            let kids = pack::pack(items);
            let (s, y0) = pack::bounds_of(&kids);
            (w, d, lo, hi) = (w.max(s.w), d.max(s.d), lo.min(y0), hi.max(y0 + s.h));
            if initial.is_some_and(|c| std::ptr::eq(c, case)) {
                init_kids = kids;
            }
        }
        if !any {
            return Vec::new();
        }
        let road_z = match init_kids.as_slice() {
            [k] => k.item.road_z,
            _ => None,
        };
        let mut item = Item::container(sw, Thing::Container, init_kids);
        item.size = Size3 { w, h: hi - lo, d };
        item.y0 = lo;
        item.loose = loose;
        item.stand_in = stand_in;
        item.road_z = road_z;
        vec![item]
    }

    /// A placement attribute (`side`, `at`, `facing`) of an item as text. A component (or a
    /// reactive `{% if %}`) with one child is that child's wrapper, so the attribute may sit
    /// on the child too: `<witch at="hearth">` as a component's root element.
    pub fn placement(&self, item: &Item<'_>, name: &str) -> Option<String> {
        let mut it = item;
        for _ in 0..64 {
            if let Some(t) = self.attrs.text(it.inst, name) {
                return Some(t);
            }
            match it.kids.as_slice() {
                [k] if matches!(it.inst.kind, Kind::Component { .. } | Kind::Switch) => {
                    it = &k.item
                }
                _ => return None,
            }
        }
        None
    }

    /// The turn an item gets: `auto` (facing the road, or the parent's front), unless
    /// `facing` overrides it. Compass directions are in the parent's frame, which for an
    /// area's children is the world (areas never turn). A `facing` that names a spot
    /// (`facing="center"`) gets `auto` here; [`spots::face`] turns it once it is placed.
    pub fn facing(&mut self, item: &Item<'_>, auto: Turn) -> Turn {
        if !item.can_turn() {
            return Turn::NONE;
        }
        let Some(f) = self.placement(item, "facing") else {
            return auto;
        };
        match f.as_str() {
            "road" => auto,
            "away" => auto.then(Turn::HALF),
            dir => Turn::facing(dir).unwrap_or(auto),
        }
    }

    /// Lays out `parent`'s children with `lay`, in two passes when one that isn't square
    /// faces a spot (docs/LAYOUT.md, "Named spots"). Its quarter turn toward the spot would
    /// change its footprint, so the first pass (unrotated footprints) only decides the turns
    /// ([`spots::face`] records them in `decided`); the second lays out again with those
    /// children turned beforehand, and `face` keeps the decided turns (`keep`). The first
    /// pass's diagnostics are dropped (the second gives them again). Every other container
    /// is laid out once; so is this one when no decided turn changes a footprint.
    fn two_pass<'t, T>(
        &mut self,
        parent: &Instance,
        items: Vec<Item<'t>>,
        mut lay: impl FnMut(&mut Self, Vec<Item<'t>>) -> T,
    ) -> T {
        let needs = items.iter().any(|i| {
            !std::ptr::eq(i.inst, parent)
                && i.can_turn()
                && i.size.w != i.size.d
                && spots::facing_spot(self, i).is_some()
        });
        if !needs || !self.second_pass {
            let out = lay(self, items);
            self.decided.clear();
            return out;
        }
        let saved = (
            self.diags.len(),
            self.fallbacks.clone(),
            self.placeholder_spots.clone(),
            self.warned.clone(),
        );
        self.decided.clear();
        let first = lay(self, items.clone());
        let decided = std::mem::take(&mut self.decided);
        if !decided.iter().any(|d| d.extra.swaps_axes()) {
            return first;
        }
        drop(first);
        self.diags.truncate(saved.0);
        (self.fallbacks, self.placeholder_spots, self.warned) = (saved.1, saved.2, saved.3);
        let items = items
            .into_iter()
            .map(|i| match decided.iter().find(|d| d.path == i.path) {
                Some(d) => i.turned(d.extra),
                None => i,
            })
            .collect();
        self.keep = decided.into_iter().map(|d| (d.path, d.turn)).collect();
        let out = lay(self, items);
        self.keep.clear();
        self.decided.clear();
        out
    }

    /// Children packed in rows (each facing the parent's front, or its `facing`), plus any
    /// placed at a mark (`at="hearth"`) of a `build` among them.
    /// `first` (a component's own build) goes first and is never placed at a mark itself.
    fn packed<'t>(
        &mut self,
        inst: &'t Instance,
        first: Option<Item<'t>>,
        items: Vec<Item<'t>>,
    ) -> Vec<Kid<'t>> {
        let (items, at) = marks::split(self, inst, items, &spots::MIDDLE, None);
        let mut turned: Vec<Item<'t>> = first.into_iter().collect();
        for k in items {
            let t = self.facing(&k, Turn::NONE);
            turned.push(k.turned(t));
        }
        let mut kids = pack::pack(turned);
        marks::place(self, inst, &mut kids, at, &spots::MIDDLE, None);
        let points = spots::points(self, &kids, vec![spots::middle(&kids)]);
        spots::face(self, inst, &mut kids, &spots::MIDDLE, &points, None);
        kids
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

    /// A container with a non-route layout. Its children face its front (or their
    /// `facing`); children with `at` naming a mark go to that mark afterwards.
    fn arrange<'t>(&mut self, inst: &'t Instance, layout: &str, kids: Vec<Item<'t>>) -> Item<'t> {
        let offered = spots::offered(inst, layout);
        let (items, at) = marks::split(self, inst, kids, offered, None);
        let mut kids = Vec::with_capacity(items.len());
        for k in items {
            let t = self.facing(&k, Turn::NONE);
            kids.push(k.turned(t));
        }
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
        let mut placed = placed;
        marks::place(self, inst, &mut placed, at, offered, None);
        let points = spots::points(self, &placed, vec![spots::middle(&placed)]);
        spots::face(self, inst, &mut placed, offered, &points, None);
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
        for (name, (used, span)) in std::mem::take(&mut self.placeholder_spots) {
            self.diags.push(
                Diagnostic::warning(
                    span,
                    format!(
                        "`{name}` is a placeholder (not defined yet), so it offers no spots: its children at (or facing) {} use the automatic place and direction",
                        spots::list(used.iter().map(String::as_str))
                    ),
                )
                .note(format!("define `{name}` with a layout that offers them (an `<area>` has `center`, `edge`, `corner`, `road_entry`, `road_exit`)")),
            );
        }
    }

    /// Notes a built-in spot named inside a placeholder (one warning per placeholder, at
    /// the end).
    pub(super) fn placeholder_spot(&mut self, placeholder: &str, spot: &str, span: Span) {
        let e = self
            .placeholder_spots
            .entry(placeholder.to_string())
            .or_insert((Vec::new(), span));
        if !e.0.iter().any(|s| s == spot) {
            e.0.push(spot.to_string());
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
        turn: item.turn,
        at_owner: item.at_owner,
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

/// Every case of a reactive `{% if %}` placed where layout reserved room for it: `placed` is
/// the `Switch` node in a laid-out tree, and the result has one entry per case of
/// `placed.inst`, in order, with its children placed in the world as [`Measurer::switch`]
/// lays out the initial one (packed in rows inside the reserved footprint, turned with it).
/// For the initial case this gives the same positions as the layout itself (tested), so the
/// reactive runtime (`crate::switches`) can summon any case's entities where they belong.
/// `seed` is the layout's seed (draws are keyed by tree path, so measuring again draws alike).
pub fn switch_cases<'t>(
    placed: &Placed<'t>,
    builds: &Builds,
    initial: &Initial,
    seed: u64,
) -> Vec<(&'t Instance, Vec<Placed<'t>>)> {
    let sw = placed.inst;
    let mut m = Measurer::new(initial, builds, Rng::new(seed).fork("layout"));
    let mut cases = Vec::new();
    let (mut w, mut d, mut lo, mut hi) = (0, 0, i32::MAX, i32::MIN);
    for case in &sw.children {
        let items = m.children_items(case);
        if !items.is_empty() {
            let kids = pack::pack(items);
            let (s, y0) = pack::bounds_of(&kids);
            (w, d, lo, hi) = (w.max(s.w), d.max(s.d), lo.min(y0), hi.max(y0 + s.h));
            cases.push((case, kids));
        } else {
            cases.push((case, Vec::new()));
        }
    }
    if lo == i32::MAX {
        return cases.into_iter().map(|(c, _)| (c, Vec::new())).collect();
    }
    cases
        .into_iter()
        .map(|(case, kids)| {
            let mut item = Item::container(sw, Thing::Container, kids);
            item.size = Size3 { w, h: hi - lo, d };
            item.y0 = lo;
            let item = item.turned(placed.turn);
            let p = place(item, placed.min.x, placed.min.y - lo, placed.min.z);
            (case, p.children)
        })
        .collect()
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
    layout_passes(root, builds, initial, ground, seed, true)
}

/// [`layout`], with the second pass for spot-facing children on or off.
fn layout_passes<'t>(
    root: &'t Instance,
    builds: &Builds,
    initial: &Initial,
    ground: &dyn Ground,
    seed: u64,
    second_pass: bool,
) -> Result<Layout<'t>, Diagnostic> {
    let Some(map) = find_map(root) else {
        return Err(
            Diagnostic::error(root.span, "there is no `<map>` to lay out here").note(
                "`rmlc build` builds the map: the component whose outermost element is `<map>`",
            ),
        );
    };
    let mut m = Measurer::new(initial, builds, Rng::new(seed).fork("layout"));
    m.second_pass = second_pass;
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

/// A guard: leaves must never overlap (layouts place them apart by construction), except
/// that something placed at a prop's mark may stand inside that prop.
fn check_overlaps(l: &mut Layout<'_>) {
    /// Leaves with the `build` props whose marks they (or an ancestor) stand at.
    fn collect<'a, 't>(
        p: &'a Placed<'t>,
        owners: &mut Vec<&'a Path>,
        out: &mut Vec<(&'a Placed<'t>, Vec<&'a Path>)>,
    ) {
        let pushed = p.at_owner.as_ref().map(|o| owners.push(o)).is_some();
        if p.thing.is_leaf() {
            out.push((p, owners.clone()));
        }
        for c in &p.children {
            collect(c, owners, out);
        }
        if pushed {
            owners.pop();
        }
    }
    let mut all = Vec::new();
    collect(&l.root, &mut Vec::new(), &mut all);
    let mut leaves: Vec<(BlockPos, BlockPos, &Placed<'_>, Vec<&Path>)> = all
        .into_iter()
        .map(|(p, o)| (p.min, p.max(), p, o))
        .collect();
    leaves.sort_by_key(|(a, _, _, _)| (a.x, a.z, a.y));
    let mut found = Vec::new();
    for i in 0..leaves.len() {
        let (a0, a1, pa, oa) = &leaves[i];
        for (b0, b1, pb, ob) in &leaves[i + 1..] {
            if b0.x > a1.x {
                break;
            }
            let apart = b0.z > a1.z || b1.z < a0.z || b0.y > a1.y || b1.y < a0.y;
            let inside = oa.contains(&&pb.path) || ob.contains(&&pa.path);
            if !apart && !inside && found.len() < 20 {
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
