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
//! join the parent's layout; `<group>`'s default); `scatter`, `grid`, `stack`; `room`
//! ([`room`]: things at a space's walls, corners, door); `cluster` ([`cluster`]); `building`
//! and `floor` (the building generator, [`building`]). A layout not implemented for its
//! element packs its children in rows, with one warning per layout. Placeholders pack their
//! children too, next to a marker.
//!
//! Everything is written facing forward (front at -z); parents turn their children in quarter
//! turns ([`Item::turned`], [`Turn`]) to face the road or the parent's front, unless `facing`
//! says otherwise. `at="hearth"` places a child at a `box.mark` of a build in its parent
//! ([`marks`]); `at` and `facing` also name the built-in spots a layout offers
//! (`road_exit`, `center`: [`spots`]). A reactive `{% if %}` reserves its largest case, a reactive build the union of
//! its variants (docs/LAYOUT.md).
//!
//! Everything random is keyed by tree path; every search has a hard cap; things that don't fit
//! are errors saying how much is missing. Landforms (`<sea_stack>`, `<marsh>`...) are containers
//! whose children stand on their top ([`landform`]). Layout is 2D: everything is placed at one
//! stand level, and the terrain (`crate::terrain`) later moves each site to its ground. The
//! ground is behind [`ground::Ground`]. Only the initial state is placed ([`Initial`], the
//! reactive seam).

pub mod building;
mod canvas;
mod cluster;
mod crossing;
pub mod frame;
pub mod ground;
pub mod hills;
pub mod landform;
mod marks;
pub mod pack;
mod room;
mod route;
pub mod spots;
mod unread;
mod width;

pub use width::{AccessRoad, ROAD_HALF, Reach, RoadWidth, WIDTHS as ROAD_WIDTHS};
pub(crate) use width::{
    LANES as ROAD_LANES, PROPERTY as ROAD_WIDTH, width_error as road_width_error,
};

#[cfg(test)]
mod route_tests;
#[cfg(test)]
mod spot_tests;
#[cfg(test)]
mod structure_tests;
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

/// The floor a `<spawner>` reserves: its mobs appear on these cells (one, like an entity's:
/// a spawner fits wherever a mob does, and its mobs spread out by themselves).
pub const SPAWNER_ZONE: Size3 = Size3 { w: 1, h: 2, d: 1 };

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
    /// layout can't build yet (`spawner`). Drawn as a coloured block with a sign.
    Marker { name: String, lines: Vec<String> },
    /// The reserved footprint of a placeholder component that has children or a `size`
    /// (realize outlines it in the marker's colour).
    Reserved { name: String },
    /// A container that draws nothing itself (a component instance, a group, a room...).
    Container,
    /// An `<area>` or the `<map>`: it has a road.
    Area,
    /// A building's shell (foundation, walls, floors, stairs, roof), drawn at realize from
    /// its plan by `structure::shell`. The building's first leaf; its floors and rooms
    /// stand inside it.
    Shell(std::rc::Rc<crate::structure::plan::Plan>),
    /// A cluster's streets and enclosure, drawn on the ground (`structure::paving`). Not a
    /// leaf: things stand on it.
    Paving(std::rc::Rc<crate::structure::paving::Paving>),
    /// Room kept free where the runtime makes things (a `<spawner>`'s mobs appear on its
    /// cells). A leaf that draws nothing.
    Zone,
}

impl Thing {
    pub fn is_leaf(&self) -> bool {
        matches!(
            self,
            Thing::Block
                | Thing::Built
                | Thing::Entity
                | Thing::Marker { .. }
                | Thing::Shell(_)
                | Thing::Zone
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
    /// The road's centre line (local x, z), for areas and the map: cells in order along it,
    /// each next to the one before (8-connected).
    pub road: Vec<(i32, i32)>,
    /// For each road cell: how wide the road is there and the room beside it. Empty for side
    /// paths.
    pub reach: Vec<Reach>,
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
    /// The `contents` groups it came out of (innermost first), and components whose root is
    /// such a group: their placement attributes are its defaults (`<group
    /// at="behind">{children}</group>`: docs/LAYOUT.md, question 6).
    pub defaults: Vec<&'t Instance>,
    /// For a reactive `{% if %}` (a `Switch`): every case's children, measured with the rest
    /// of the map (attachments, facing and all) and packed in rows in the same frame as
    /// `kids`, one entry per case in order. The initial case's entry is empty: its children
    /// are `kids`. Empty for anything else.
    pub cases: Vec<Vec<Kid<'t>>>,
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
            defaults: Vec::new(),
            cases: Vec::new(),
            thing,
            size,
            y0,
            kids: Vec::new(),
            road_z: None,
            road: Vec::new(),
            reach: Vec::new(),
        }
    }

    /// A paving (streets, a side path, an access road) of `inst` at `path`: its footprint
    /// the paving's, three high, one into the ground.
    fn paving(
        inst: &'t Instance,
        path: Path,
        paving: crate::structure::paving::Paving,
    ) -> Item<'t> {
        let (w, d) = paving.size;
        Item::leaf(
            inst,
            path,
            Thing::Paving(std::rc::Rc::new(paving)),
            Size3 { w, h: 3, d },
            -1,
        )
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
            reach: Vec::new(),
            turn: Turn::NONE,
            loose: false,
            at_owner: None,
            defaults: Vec::new(),
            cases: Vec::new(),
        }
    }

    /// Whether layout may turn it: anything except an area or what wraps one (an area's road
    /// always runs east, along the route). A side path (`route::side_path`) turns: it heads
    /// away from the road it leads off.
    pub fn can_turn(&self) -> bool {
        self.road_z.is_none()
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
        // Every case of a reactive `{% if %}` turns with the room it was packed in.
        for k in self.kids.iter_mut().chain(self.cases.iter_mut().flatten()) {
            let (dx, dz, _, _) = t.rect(k.dx, k.dz, k.item.size.w, k.item.size.d, w, d);
            (k.dx, k.dz) = (dx, dz);
            k.item.turn_by(t);
        }
        // A side path's road turns with it.
        for c in &mut self.road {
            *c = t.cell(c.0, c.1, w, d);
        }
        (self.size.w, self.size.d) = t.size(w, d);
        self.turn = self.turn.then(t);
    }
}

/// A node with its world position.
#[derive(Clone, Debug)]
pub struct Placed<'t> {
    pub inst: &'t Instance,
    pub path: Path,
    pub thing: Thing,
    /// The min corner; `y` is the lowest block.
    pub min: BlockPos,
    pub size: Size3,
    /// For areas and the map: the road's centre line at stand level.
    pub road: Vec<BlockPos>,
    /// For each road cell: how wide the road is there and the room beside it ([`Item::reach`]).
    pub reach: Vec<Reach>,
    /// Its turn from "forward" in the world (front at -z = north when `Turn::NONE`).
    pub turn: Turn,
    /// Placed at a mark of this `build` prop (see [`Item::at_owner`]).
    pub at_owner: Option<Path>,
    pub children: Vec<Placed<'t>>,
    /// For a reactive `{% if %}`: every case's children placed in its room ([`Item::cases`]:
    /// the initial case's entry is empty, its children are `children`). Not part of the
    /// initial world: [`Placed::walk`] doesn't go into them; [`switch_cases`] reads them.
    pub cases: Vec<Vec<Placed<'t>>>,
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
    /// Where players appear (feet position): the `<spawn/>`, or the start of the road.
    pub spawn: BlockPos,
    /// Which way they face (Minecraft yaw: -90 = east): the `<spawn/>`'s front, or along the
    /// road.
    pub spawn_yaw: f32,
    /// The `<spawn/>` element's node, if the map has one.
    pub spawn_path: Option<Path>,
    /// The level layout placed everything at (before the terrain moves it).
    pub base_y: i32,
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

    /// Whose road the map's is abreast of each of [`Layout::route_areas`]: the area, or the landform
    /// (a component's, perhaps) written directly in the map; what has a road of its own
    /// ([`Instance::road`]).
    pub fn route_roads(&self) -> Vec<Option<&Path>> {
        self.root
            .laid_out()
            .map(|c| {
                let mut n = c;
                while !n.inst.has_road() {
                    let Some(only) = n.only_child() else { break };
                    n = only;
                }
                // (A landform round an area: the area's.)
                let mut m = n;
                while m.thing != Thing::Area {
                    let Some(only) = m.only_child() else { break };
                    m = only;
                }
                let n = if m.thing == Thing::Area { m } else { n };
                n.inst.has_road().then_some(&n.inst.path)
            })
            .collect()
    }

    /// The map's direct areas, in route order.
    pub fn route_areas(&self) -> Vec<&Placed<'t>> {
        self.root
            .laid_out()
            .map(|c| {
                let mut n = c;
                while n.thing != Thing::Area {
                    let Some(only) = n.only_child() else { break };
                    n = only;
                }
                n
            })
            .collect()
    }
}

impl<'t> Placed<'t> {
    /// The children layout gave it: without what the late phase put in since (late elements, and
    /// what stands along its road), so that a walk by them is the same before and after it.
    fn laid_out(&self) -> impl Iterator<Item = &Placed<'t>> {
        self.children
            .iter()
            .filter(|c| !c.path.is_late() && !c.path.is_road_design())
    }

    /// Its child, if layout gave it exactly one.
    fn only_child(&self) -> Option<&Placed<'t>> {
        let mut kids = self.laid_out();
        let first = kids.next()?;
        kids.next().is_none().then_some(first)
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
    /// The placement attributes read so far (where each was written), for [`unread`].
    read: std::cell::RefCell<std::collections::BTreeSet<(u32, u32)>>,
}

impl<'c> Attrs<'c> {
    pub fn new(initial: &'c Initial) -> Attrs<'c> {
        Attrs {
            initial,
            read: Default::default(),
        }
    }

    pub fn value(&self, inst: &Instance, name: &str) -> Option<Value> {
        let a = inst.attr(name)?;
        if unread::is_placement(inst, a)
            && let Some(s) = a.span
        {
            self.read.borrow_mut().insert((s.file.0, s.start));
        }
        Some(self.initial.value(&a.value))
    }

    /// Whether the attribute written at `span` was read, for any element it was written on.
    fn was_read(&self, span: Span) -> bool {
        self.read.borrow().contains(&(span.file.0, span.start))
    }

    pub fn int(&self, inst: &Instance, name: &str) -> Option<i32> {
        match self.value(inst, name)? {
            Value::Int(n) => Some(n),
            _ => None,
        }
    }

    pub fn real(&self, inst: &Instance, name: &str) -> Option<f64> {
        match self.value(inst, name)? {
            Value::Real(r) => Some(f64::from(r.0) / 100.0),
            Value::Int(n) => Some(f64::from(n)),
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
    /// Runs an attachment's `build` at a mark of a building's shell (docs/STRUCTURES.md,
    /// "Attachments"); without it (some tests), attachments build nothing.
    pub(super) attach: Option<&'c mut (dyn AttachBuild + 'c)>,
    /// Inside `<stilts height=...>`: the buildings stand on posts this high.
    pub(super) stilts: Option<i32>,
    /// Inside an `<area underground>`: its areas lay their things on the road (a tunnel runs
    /// through them), side areas on their own side.
    pub(super) underground: bool,
    /// Inside an `<area>` (or a `<group layout="route">`): an `<area>` here is a side path
    /// off it ([`route::side_path`]).
    pub(super) in_area: bool,
    /// The world heading of the map's route where the next area starts (set by the map for
    /// each of its children; an area takes it for its first stretch).
    pub(super) route_heading: frame::Heading,
    /// The heading an area's road leaves it at (after its own turns), for the map.
    pub(super) exit_heading: Option<frame::Heading>,
    /// While laying out a stretch of road that runs other than east: the quarter turn from its
    /// local frame to the world (compass `facing`s are in the world).
    pub(super) frame: Turn,
    /// Whether a `<turn>` here turns a route (directly in a map, an area or a route group, or
    /// in a `contents` group in one).
    pub(super) turn_ok: bool,
    /// Where each area's turns are ([`TurnMark`]).
    pub(super) turn_marks: BTreeMap<Path, Vec<TurnMark>>,
    /// The heading the map's road starts at (players face it without a `<spawn/>`).
    pub(super) start_heading: frame::Heading,
}

/// A turn of a route: the road index where its curve starts, the `<turn>`'s span, and how far
/// it turns (degrees, positive: right).
pub(super) type TurnMark = (usize, Span, f64);

/// Runs attachments' builds against their building's shell, for layout
/// ([`crate::build::attachment_builder`]).
pub trait AttachBuild {
    /// Runs the build of attachment `inst` against `shell` (`dry`: only for its claims,
    /// before the shell has windows; it leaves the bags as they were).
    fn run(
        &mut self,
        inst: &Instance,
        shell: &std::rc::Rc<crate::expand::interp::ShellCx>,
        dry: bool,
    ) -> crate::build::BuildJob;
    /// The shuffle bags (and what else runs change) as they are now, to undo a building's
    /// failed layout attempt.
    fn save(&self) -> crate::build::AttachState;
    /// Back to a state from [`AttachBuild::save`].
    fn restore(&mut self, s: crate::build::AttachState);
}

/// What a layout attempt may leave behind that a retry must undo ([`Measurer::checkpoint`]).
pub(super) struct Checkpoint {
    diags: usize,
    fallbacks: BTreeMap<String, (usize, Span)>,
    placeholder_spots: BTreeMap<String, (Vec<String>, Span)>,
    warned: std::collections::BTreeSet<(Option<(u32, u32)>, String)>,
}

/// The placement attributes a `contents` group passes on to its children as defaults.
const PLACEMENT: [&str; 3] = ["at", "side", "facing"];

/// Adds `from`'s placement attributes (a `contents` group's, or a component's rooted in one)
/// to the defaults of the items that came out of it, after any inner ones.
fn add_defaults<'t>(items: &mut [Item<'t>], from: &'t Instance) {
    if PLACEMENT.iter().any(|a| from.attr(a).is_some()) {
        for i in items {
            i.defaults.push(from);
        }
    }
}

/// Elements that take no space (LANGUAGE.md §8: "Non-spatial elements take no space").
pub(super) const NON_SPATIAL: [&str; 5] = ["drop", "trade", "lore", "page", "record"];

impl<'c> Measurer<'c> {
    pub(super) fn new(initial: &'c Initial, builds: &'c Builds, rng: Rng) -> Measurer<'c> {
        Measurer {
            attrs: Attrs::new(initial),
            builds,
            rng,
            diags: Vec::new(),
            fallbacks: BTreeMap::new(),
            placeholder_spots: BTreeMap::new(),
            warned: Default::default(),
            decided: Vec::new(),
            keep: BTreeMap::new(),
            second_pass: true,
            attach: None,
            stilts: None,
            underground: false,
            in_area: false,
            route_heading: frame::Heading::EAST,
            exit_heading: None,
            frame: Turn::NONE,
            turn_ok: false,
            turn_marks: BTreeMap::new(),
            start_heading: frame::Heading::EAST,
        }
    }

    fn initial(&self) -> &'c Initial {
        self.attrs.initial
    }

    /// The diagnostics given so far (and which were), to drop what a layout attempt that is
    /// thrown away gave ([`Measurer::rewind`]).
    pub(super) fn checkpoint(&self) -> Checkpoint {
        Checkpoint {
            diags: self.diags.len(),
            fallbacks: self.fallbacks.clone(),
            placeholder_spots: self.placeholder_spots.clone(),
            warned: self.warned.clone(),
        }
    }

    /// Back to `c`: the diagnostics given since are dropped, and forgotten as given, so the
    /// kept attempt reports them again.
    pub(super) fn rewind(&mut self, c: Checkpoint) {
        self.diags.truncate(c.diags);
        self.fallbacks = c.fallbacks;
        self.placeholder_spots = c.placeholder_spots;
        self.warned = c.warned;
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
        // A `<turn>` turns the route it is directly in (through `contents` groups).
        let contents = matches!(&inst.kind, Kind::Native(n)
            if self.attrs.text(inst, "layout").unwrap_or_else(|| spots::default_layout(n).to_string()) == "contents");
        let ok = self.turn_ok;
        if !contents {
            self.turn_ok = false;
        }
        let out = self.items_of(inst, ok);
        self.turn_ok = ok;
        out
    }

    fn items_of<'t>(&mut self, inst: &'t Instance, turn_ok: bool) -> Vec<Item<'t>> {
        match &inst.kind {
            Kind::Switch => self.switch(inst),
            Kind::Text(_) | Kind::Test(_) | Kind::Case { .. } => {
                // A test root is laid out by its child.
                self.children_items(inst)
            }
            Kind::Vanilla { registry, id, .. } => match registry {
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
                    // A door is two blocks high.
                    Size3 {
                        w: 1,
                        h: crate::version::moving::height(id),
                        d: 1,
                    },
                    0,
                )],
            },
            Kind::Native(n) if NON_SPATIAL.contains(&n.as_str()) => Vec::new(),
            // A turn of the route: no space of its own (the route reads it).
            Kind::Native(n) if n == "turn" => {
                if turn_ok {
                    vec![Item::leaf(
                        inst,
                        inst.path.clone(),
                        Thing::Container,
                        Size3 { w: 0, h: 0, d: 0 },
                        0,
                    )]
                } else {
                    self.warn_once(
                        Diagnostic::warning(inst.span, "this `<turn>` turns nothing: it isn't in a route")
                            .note("a `<turn>` goes between the areas of a `<map>`, or between the things along an `<area>`'s road (or a `<group layout=\"route\">`'s); a side path doesn't turn"),
                    );
                    Vec::new()
                }
            }
            // Where the players start: a spot on the ground, turned like anything else.
            Kind::Native(n) if n == "spawn" => {
                let mut it = Item::leaf(
                    inst,
                    inst.path.clone(),
                    Thing::Zone,
                    Size3 { w: 1, h: 2, d: 1 },
                    0,
                );
                // Like a prop: beside the road with a `side`, else at a free spot.
                it.loose = true;
                vec![it]
            }
            // A pickup is an item lying in the block it stands in: an entity (an item display
            // with a click box; `realize::make_entity`).
            Kind::Native(n) if n == "pickup" => vec![Item::leaf(
                inst,
                inst.path.clone(),
                Thing::Entity,
                Size3 { w: 1, h: 1, d: 1 },
                0,
            )],
            // A spawner is a zone where its mobs appear at runtime (`crate::script`, "Spawners"
            // in docs/SCRIPT.md): it reserves a little floor and draws nothing; its entity
            // children are templates, not placed.
            Kind::Native(n) if n == "spawner" => vec![Item::leaf(
                inst,
                inst.path.clone(),
                Thing::Zone,
                SPAWNER_ZONE,
                0,
            )],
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
            Kind::Native(n) if landform::form(n).is_some() => match landform::form(n) {
                Some(form) => landform::items(self, inst, form),
                None => Vec::new(),
            },
            Kind::Native(n)
                if n == "area" && self.attrs.text(inst, "layout").as_deref() == Some("cluster") =>
            {
                let kids = self.children_items(inst);
                vec![self.two_pass(inst, kids, |m, kids| cluster::cluster(m, inst, kids))]
            }
            Kind::Native(n) if n == "building" => vec![building::measure(self, inst)],
            Kind::Native(n) if n == "stilts" => {
                // The buildings inside stand on posts (`building::measure` reads it).
                let h = self.attrs.int(inst, "height").unwrap_or(3);
                let before = self.stilts.replace(h);
                let kids = self.children_items(inst);
                self.stilts = before;
                if kids.is_empty() {
                    return Vec::new();
                }
                let kids = self.two_pass(inst, kids, |m, kids| m.packed(inst, None, kids));
                vec![Item::container(inst, Thing::Container, kids)]
            }
            Kind::Native(n) if n == "area" || n == "map" => {
                // An area inside another area (or a site along a route) is a side path off
                // it (`route::side_path`).
                let side = self.in_area && n == "area";
                let (before, before_in) = (self.underground, self.in_area);
                // The map's heading where this area starts (nested ones are in their own frame).
                let heading = std::mem::replace(&mut self.route_heading, frame::Heading::EAST);
                self.underground |= route::is_underground(self, inst);
                self.in_area = n == "area";
                self.turn_ok = !side;
                let kids = self.children_items(inst);
                let item = if side {
                    self.two_pass(inst, kids, |m, kids| route::side_path(m, inst, kids))
                } else {
                    self.two_pass(inst, kids, |m, kids| route::area(m, inst, kids, heading))
                };
                (self.underground, self.in_area) = (before, before_in);
                vec![item]
            }
            Kind::Native(n) => {
                let layout = self
                    .attrs
                    .text(inst, "layout")
                    .unwrap_or_else(|| spots::default_layout(n).to_string());
                if layout == "contents" {
                    // Its placement attributes are its children's defaults.
                    let mut items = self.children_items(inst);
                    add_defaults(&mut items, inst);
                    return items;
                }
                let before_in = self.in_area;
                self.in_area |= layout == "route";
                self.turn_ok = layout == "route";
                let kids = self.children_items(inst);
                self.in_area = before_in;
                if kids.is_empty() {
                    return Vec::new();
                }
                if layout == "route" {
                    // Its children along a road of its own, as in an area.
                    return vec![self.two_pass(inst, kids, |m, kids| {
                        route::area(m, inst, kids, frame::Heading::EAST)
                    })];
                }
                vec![self.two_pass(inst, kids, |m, kids| m.arrange(inst, &layout, kids))]
            }
            Kind::Component {
                attachment: true, ..
            } => {
                // In a building, the building reads its attachments itself.
                self.warn_once(
                    Diagnostic::warning(
                        inst.span,
                        format!(
                            "`<{}>` is an attachment (its build takes the shell), but it isn't in a `<building>`, so it is left out",
                            inst.tag
                        ),
                    )
                    .note("an attachment must be inside a `<building>`: directly in it, or in a `<floor>`, `<roof>` or `<wing>` of it (not in a `<room>`), where it is built at the shell's marks (docs/STRUCTURES.md, \"Attachments\")"),
                );
                vec![]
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
                // A build with markup `<group layout="room">`: its children are anchored
                // in the build's footprint (a plaza, a square). One `at` a mark of the build
                // is a space of its own there (a cart's bed), laid out below. With
                // `layout="overlay"` each child gets the whole footprint.
                let g_layout = match inst.children.as_slice() {
                    [g] if g.kind == Kind::Native("group".into()) => self.attrs.text(g, "layout"),
                    _ => None,
                };
                if let [g] = inst.children.as_slice()
                    && matches!(g_layout.as_deref(), Some("room" | "overlay"))
                    && g.attr("at").is_none()
                {
                    if g_layout.as_deref() == Some("overlay") {
                        return vec![self.overlaid_build(inst, built, g)];
                    }
                    let kids = self.children_items(g);
                    return vec![self.room_build(inst, built, kids)];
                }
                // With `<group layout="stack">`: its children on top of the build (a
                // pedestal, a table).
                if let [g] = inst.children.as_slice()
                    && g.kind == Kind::Native("group".into())
                    && self.attrs.text(g, "layout").as_deref() == Some("stack")
                {
                    let mut kids = vec![Kid {
                        dx: 0,
                        dy: 0,
                        dz: 0,
                        item: built.clone(),
                    }];
                    let mut y = built.y0 + built.size.h;
                    for k in self.children_items(g) {
                        let t = self.facing(&k, Turn::NONE);
                        let mut k = k.turned(t);
                        k.at_owner = Some(inst.path.clone());
                        let (w, d) = (k.size.w, k.size.d);
                        let dy = y - k.y0;
                        y += k.size.h;
                        kids.push(Kid {
                            dx: (built.size.w - w) / 2,
                            dy,
                            dz: (built.size.d - d) / 2,
                            item: k,
                        });
                    }
                    return vec![Item::container(inst, Thing::Container, kids)];
                }
                // A build with markup: its children stand at its marks (`at="hearth"`),
                // behind it (`at="behind"`), or beside it.
                let kids = self.children_items(inst);
                if kids.is_empty() {
                    return vec![built];
                }
                let (behind, kids): (Vec<_>, Vec<_>) = kids
                    .into_iter()
                    .partition(|k| self.placement(k, "at").as_deref() == Some("behind"));
                let mut kids = self.two_pass(inst, kids, |m, kids| {
                    m.packed(inst, Some(built.clone()), kids)
                });
                self.place_behind(&mut kids, behind);
                vec![Item::container(inst, Thing::Container, kids)]
            }
            Kind::Component { .. } => {
                let mut kids = self.children_items(inst);
                match kids.len() {
                    // A positioned build with nothing in its markup: its room is the fixed space
                    // it declares (`<group layout="room" size={20x3}/>`), else one block. What
                    // it draws there comes later (`crate::late`).
                    0 if matches!(
                        inst.kind,
                        Kind::Component {
                            positioned: true,
                            ..
                        }
                    ) =>
                    {
                        let (w, d) = match inst.children.as_slice() {
                            [g] => self.attrs.size(g).unwrap_or((1, 1)),
                            _ => (1, 1),
                        };
                        vec![Item::leaf(
                            inst,
                            inst.path.clone(),
                            Thing::Built,
                            Size3 {
                                w: w.max(1),
                                h: 1,
                                d: d.max(1),
                            },
                            0,
                        )]
                    }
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
                    // Rooted in a `contents` group: as transparent as its root, its children
                    // join the parent's layout, the component's placement attributes their
                    // defaults (after the group's).
                    _ if self.contents_root(inst) => {
                        add_defaults(&mut kids, inst);
                        kids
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
                    reach: Vec::new(),
                    stand_in: true,
                    turn: Turn::NONE,
                    loose: false,
                    at_owner: None,
                    defaults: Vec::new(),
                    cases: Vec::new(),
                }]
            }
        }
    }

    /// Whether a component's root element is a `contents` group (its children join the
    /// parent's layout).
    pub(crate) fn contents_root(&self, inst: &Instance) -> bool {
        match inst.children.as_slice() {
            [root] => match &root.kind {
                Kind::Native(n) => {
                    self.attrs
                        .text(root, "layout")
                        .unwrap_or_else(|| spots::default_layout(n).to_string())
                        == "contents"
                }
                _ => false,
            },
            _ => false,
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
    /// later fits. It holds the initial case as its children and every other case in
    /// [`Item::cases`], measured here with the rest of the map, so each case looks the same
    /// whether the initial world or a swap template draws it.
    fn switch<'t>(&mut self, sw: &'t Instance) -> Vec<Item<'t>> {
        let initial = self.initial().case(sw);
        let mut init_kids: Vec<Kid<'t>> = Vec::new();
        let mut cases: Vec<Vec<Kid<'t>>> = Vec::new();
        let (mut w, mut d, mut lo, mut hi) = (0, 0, i32::MAX, i32::MIN);
        let (mut any, mut loose, mut stand_in) = (false, true, false);
        for case in &sw.children {
            let items = self.children_items(case);
            if items.is_empty() {
                cases.push(Vec::new());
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
                cases.push(Vec::new());
            } else {
                cases.push(kids);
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
        item.cases = cases;
        vec![item]
    }

    /// A placement attribute (`side`, `at`, `facing`) of an item as text. A component (or a
    /// reactive `{% if %}`) with one child is that child's wrapper, so the attribute may sit
    /// on the child too: `<witch at="hearth">` as a component's root element.
    pub fn placement(&self, item: &Item<'_>, name: &str) -> Option<String> {
        self.placement_with(item, |inst| self.attrs.text(inst, name))
    }

    /// [`Measurer::placement`] for a whole number (`weight`).
    pub fn placement_int(&self, item: &Item<'_>, name: &str) -> Option<i32> {
        self.placement_with(item, |inst| self.attrs.int(inst, name))
    }

    fn placement_with<T>(
        &self,
        item: &Item<'_>,
        get: impl Fn(&Instance) -> Option<T>,
    ) -> Option<T> {
        let mut it = item;
        for _ in 0..64 {
            if let Some(t) = get(it.inst) {
                return Some(t);
            }
            match it.kids.as_slice() {
                [k] if matches!(it.inst.kind, Kind::Component { .. } | Kind::Switch) => {
                    it = &k.item
                }
                _ => break,
            }
        }
        // The `contents` group it came out of sets defaults.
        item.defaults.iter().find_map(|g| get(g))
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
            // A compass direction is the world's: undo the frame of a turned stretch of road.
            dir => Turn::facing(dir).map_or(auto, |t| t.then(self.frame.inverse())),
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
        let saved = self.checkpoint();
        self.decided.clear();
        let first = lay(self, items.clone());
        let decided = std::mem::take(&mut self.decided);
        if !decided.iter().any(|d| d.extra.swaps_axes()) {
            return first;
        }
        drop(first);
        self.rewind(saved);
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

    /// A component with `fn build` whose markup is `<group layout="room">`: its children
    /// anchored in the build's footprint (cells the build fills where things stand, its two
    /// lowest courses, are taken; a beam or a roof overhead takes nothing).
    fn room_build<'t>(
        &mut self,
        inst: &'t Instance,
        built: Item<'t>,
        items: Vec<Item<'t>>,
    ) -> Item<'t> {
        let (w, d) = (built.size.w, built.size.d);
        let mut space = room::Space::new(w, d);
        if let (Some(bx), Some((lo, _))) = (
            self.builds.boxes.get(&inst.path),
            self.builds.extent(&inst.path),
        ) {
            for (&(x, y, z), b) in &bx.blocks {
                if crate::version::families::base(&b.block) == "air" {
                    continue;
                }
                if (0..=1).contains(&y) {
                    space.blocked.push((x - lo.0, z - lo.2));
                } else if y >= 2 {
                    // A beam overhead: only what is low enough stands under it.
                    space.overhead.push((x - lo.0, y, z - lo.2));
                }
            }
        }
        let path = inst.path.clone();
        let mut kids = self.two_pass(inst, items, |m, items| {
            room::arrange(m, inst, &space, items, inst.tag.as_str()).0
        });
        for k in &mut kids {
            k.item.at_owner = Some(path.clone());
        }
        kids.insert(
            0,
            Kid {
                dx: 0,
                dy: 0,
                dz: 0,
                item: built,
            },
        );
        let mut item = Item::container(inst, Thing::Container, kids);
        item.size.w = item.size.w.max(w);
        item.size.d = item.size.d.max(d);
        item
    }

    /// A build whose markup is `<group layout="overlay">` (`<fenced layout="overlay">`, which
    /// passes its `layout` on): every child shares the build's whole footprint, laid
    /// out in order, each avoiding what the earlier ones placed (docs/LAYOUT.md, question 5).
    /// A child `<group>` lays its own children out over the space by its layout (`grid`: an
    /// even spread of cells, each thing near its cell's middle, `jitter` blocks off it;
    /// anything else: random free spots); any other child goes at a random free spot. What
    /// doesn't fit is an error.
    fn overlaid_build<'t>(
        &mut self,
        inst: &'t Instance,
        built: Item<'t>,
        g: &'t Instance,
    ) -> Item<'t> {
        let (w, d) = (built.size.w, built.size.d);
        let mut occ = pack::Occupancy::new(w, d);
        if let (Some(bx), Some((lo, _))) = (
            self.builds.boxes.get(&inst.path),
            self.builds.extent(&inst.path),
        ) {
            for (&(x, y, z), b) in &bx.blocks {
                if (0..=1).contains(&y) && crate::version::families::base(&b.block) != "air" {
                    occ.mark(x - lo.0, z - lo.2, 1, 1);
                }
            }
        }
        let mut kids = vec![Kid {
            dx: 0,
            dy: 0,
            dz: 0,
            item: built,
        }];
        let mut misfits: Vec<Item<'t>> = Vec::new();
        let children: Vec<&'t Instance> = g.children.iter().collect();
        for c in children {
            let group = matches!(&c.kind, Kind::Native(n) if n == "group");
            let layout = if group {
                self.attrs.text(c, "layout").unwrap_or_default()
            } else {
                String::new()
            };
            let items = if group {
                self.children_items(c)
            } else {
                self.items(c)
            };
            let mut rng = self.rng.fork_path(c.path.segments()).fork("overlay");
            let n = items.len() as i32;
            // A grid's cells over the whole space (inside a one-block margin).
            let cols = if layout == "grid" && n > 0 {
                ((f64::from(n) * f64::from(w) / f64::from(d.max(1)))
                    .sqrt()
                    .ceil() as i32)
                    .clamp(1, n)
            } else {
                1
            };
            let rows = (n + cols - 1) / cols.max(1);
            // Balance the rows (6 in 4 columns would be 4 + 2; 3 + 3 reads as a grid).
            let cols = (n + rows.max(1) - 1) / rows.max(1);
            let jitter = self.attrs.int(c, "jitter").unwrap_or(0).max(0);
            for (i, item) in items.into_iter().enumerate() {
                let (iw, id) = (item.size.w, item.size.d);
                let spot = if layout == "grid" {
                    let (col, row) = (i as i32 % cols, i as i32 / cols);
                    // A shorter last row spreads over the whole width too.
                    let in_row = cols.min(n - row * cols).max(1);
                    let cx =
                        1 + (2 * col + 1) * (w - 2) / (2 * in_row) + rng.range_i32(-jitter, jitter);
                    let cz = 1
                        + (2 * row + 1) * (d - 2) / (2 * rows.max(1))
                        + rng.range_i32(-jitter, jitter);
                    occ.nearest_spot(cx - iw / 2, cz - id / 2, iw, id, pack::GAP)
                        .or_else(|| occ.nearest_spot(cx - iw / 2, cz - id / 2, iw, id, 0))
                } else {
                    occ.random_spot(&mut rng, iw, id, pack::GAP)
                        .or_else(|| occ.random_spot(&mut rng, iw, id, 0))
                };
                match spot {
                    Some((x, z)) => {
                        occ.mark(x, z, iw, id);
                        let mut item = item;
                        item.at_owner = Some(inst.path.clone());
                        kids.push(Kid {
                            dx: x,
                            dy: 0,
                            dz: z,
                            item,
                        });
                    }
                    None => misfits.push(item),
                }
            }
        }
        let space = room::Space::new(w, d);
        room::report_misfits(self, inst, &space, &misfits, inst.tag.as_str());
        let mut item = Item::container(inst, Thing::Container, kids);
        item.size.w = item.size.w.max(w);
        item.size.d = item.size.d.max(d);
        item
    }

    /// Things `at="behind"` a component's own build: just behind its back (+z), facing the
    /// same way, centred; things packed beyond move back to make room.
    fn place_behind<'t>(&mut self, kids: &mut Vec<Kid<'t>>, behind: Vec<Item<'t>>) {
        let Some(first) = kids.first() else {
            return;
        };
        let (bx, bw, bd) = (first.dx, first.item.size.w, first.dz + first.item.size.d);
        let mut z = bd;
        for item in behind {
            let t = self.facing(&item, Turn::NONE);
            let item = item.turned(t);
            let (w, d) = (item.size.w, item.size.d);
            for k in kids.iter_mut().skip(1) {
                if k.dz >= z {
                    k.dz += d;
                }
            }
            kids.push(Kid {
                dx: bx + (bw - w) / 2,
                dy: 0,
                dz: z,
                item,
            });
            z += d;
        }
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
            "room" if self.attrs.size(inst).is_some() => {
                // A fixed space (a cart's bed): what doesn't fit is an error, never growth.
                let (w, d) = self.attrs.size(inst).unwrap_or((1, 1));
                let space = room::Space::new(w.max(1), d.max(1));
                let (placed, misfits) = room::place(self, inst, &space, kids);
                room::report_misfits(self, inst, &space, &misfits, "group");
                placed
            }
            "room" => {
                // A space just big enough: a square-ish floor that grows until all fit.
                let area: i32 = kids.iter().map(|k| (k.size.w + 1) * (k.size.d + 1)).sum();
                let mut side = ((f64::from(area) * 1.5).sqrt().ceil() as i32).max(
                    kids.iter()
                        .map(|k| k.size.w.max(k.size.d))
                        .max()
                        .unwrap_or(1),
                );
                let mut out = Vec::new();
                for round in 0..=pack::MAX_GROW {
                    let space = room::Space::new(side, side);
                    let (placed, misfits) = room::place(self, inst, &space, kids.clone());
                    if misfits.is_empty() || round == pack::MAX_GROW {
                        room::report_misfits(self, inst, &space, &misfits, "group");
                        out = placed;
                        break;
                    }
                    side += (side / 4).max(2);
                }
                out
            }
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
        let mut item = Item::container(inst, Thing::Container, placed);
        if layout == "room"
            && let Some((w, d)) = self.attrs.size(inst)
        {
            // A fixed space is the footprint, even where nothing stands.
            item.size.w = item.size.w.max(w);
            item.size.d = item.size.d.max(d);
        }
        item
    }

    fn finish(&mut self) {
        for (name, (n, span)) in std::mem::take(&mut self.fallbacks) {
            self.diags.push(
                Diagnostic::warning(
                    span,
                    format!("layout `{name}` isn't implemented yet: its children are packed in rows ({n} container(s))"),
                )
                .note("layout implements `route`, `cluster` (areas), `room`, `contents`, `scatter`, `grid` and `stack`; `building` and `floor` only on their own elements (docs/LAYOUT.md)"),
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
        reach: item.reach,
        children: item
            .kids
            .into_iter()
            .map(|k| place(k.item, x + k.dx, stand_y + k.dy, z + k.dz))
            .collect(),
        cases: item
            .cases
            .into_iter()
            .map(|kids| {
                kids.into_iter()
                    .map(|k| place(k.item, x + k.dx, stand_y + k.dy, z + k.dz))
                    .collect()
            })
            .collect(),
    }
}

/// Every case of a reactive `{% if %}` placed where layout reserved room for it: `placed` is
/// the `Switch` node in a laid-out tree, and the result has one entry per case of
/// `placed.inst`, in order, with its children placed in the world. The cases are the ones
/// the main layout measured ([`Measurer::switch`]: attachments built, children faced,
/// packed in rows in the reserved footprint, turned with it) and settled on the ground with
/// the rest of the map, so a case looks the same in a swap template as in the initial world.
/// The initial case is the layout's own children.
pub fn switch_cases<'t>(
    placed: &Placed<'t>,
    initial: &Initial,
) -> Vec<(&'t Instance, Vec<Placed<'t>>)> {
    let sw = placed.inst;
    let shown = initial.case(sw);
    sw.children
        .iter()
        .enumerate()
        .map(|(k, case)| {
            let kids = if shown.is_some_and(|c| std::ptr::eq(c, case)) {
                placed.children.clone()
            } else {
                placed.cases.get(k).cloned().unwrap_or_default()
            };
            (case, kids)
        })
        .collect()
}

/// A late element (`crate::late`), measured by itself: at stand level 0, its min corner at
/// (0, 0), turned as it will be in the world.
pub struct Late<'t> {
    pub placed: Placed<'t>,
    /// The column that goes where it was asked for: the middle of its own box (a `build`'s
    /// (0, 0), else the middle of its footprint).
    pub anchor: (i32, i32),
}

/// Measures one late element (`None`: it takes no space) with the same code as everything
/// else; `stilts` is the height of the `<stilts>` around its placer. Several things (a
/// `contents` group) are packed in rows. `builds` need hold only its own.
#[allow(clippy::too_many_arguments)]
pub fn late<'t, 'c>(
    inst: &'t Instance,
    builds: &'c Builds,
    initial: &'c Initial,
    seed: u64,
    stilts: Option<i32>,
    turn: Turn,
    attach: &'c mut (dyn AttachBuild + 'c),
) -> (Option<Late<'t>>, Vec<Diagnostic>) {
    let mut m = Measurer::new(initial, builds, Rng::new(seed).fork("layout"));
    m.attach = Some(attach);
    m.stilts = stilts;
    let mut items = m.items(inst);
    let item = match items.len() {
        0 => None,
        1 => items.pop(),
        _ => {
            let kids = m.two_pass(inst, items, |m, items| m.packed(inst, None, items));
            Some(Item::container(inst, Thing::Container, kids))
        }
    };
    m.finish();
    let late = item.map(|item| {
        let placed = place(item.turned(turn), 0, 0, 0);
        let anchor = anchor(&placed, builds);
        Late { placed, anchor }
    });
    (late, m.diags)
}

/// The column of a placed thing that is the middle of its own box: (0, 0) of its `build`,
/// through the components around it, else the middle of its footprint.
fn anchor(p: &Placed<'_>, builds: &Builds) -> (i32, i32) {
    let mut q = p;
    for _ in 0..64 {
        if q.thing == Thing::Built
            && let Some(f) = builds.frame(&q.path, q.min, q.turn)
        {
            return f.column(0, 0);
        }
        match q.children.first() {
            // A build with markup: its blocks are the first child.
            Some(b) if b.path == q.path => q = b,
            Some(c) if q.children.len() == 1 && matches!(q.inst.kind, Kind::Component { .. }) => {
                q = c
            }
            _ => break,
        }
    }
    middle(p)
}

/// The column in the middle of a placed thing's footprint: cell `(w / 2, d / 2)` of its
/// unturned footprint, as local (0, 0) of a build centred on it.
pub fn middle(p: &Placed<'_>) -> (i32, i32) {
    box_frame(p, p.min.y).column(0, 0)
}

/// The local box of a placed thing without blocks of its own: its whole footprint, (0, 0, 0)
/// in the middle at world level `y0` (a positioned build's box).
pub fn box_frame(p: &Placed<'_>, y0: i32) -> crate::world::Frame {
    let (w, d) = p.turn.size(p.size.w, p.size.d);
    let lo = (-(w / 2), 0, -(d / 2));
    let hi = (lo.0 + w - 1, 0, lo.2 + d - 1);
    crate::world::Frame::of_extent(BlockPos::new(p.min.x, y0, p.min.z), p.turn, lo, hi)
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
) -> Result<Layout<'t>, Box<Diagnostic>> {
    layout_passes(root, builds, initial, ground, seed, true, None)
}

/// [`layout`], building the attachments of buildings at their marks with `attach` (see
/// [`crate::build::attachment_builder`]).
pub fn layout_with<'t, 'c>(
    root: &'t Instance,
    builds: &'c Builds,
    initial: &'c Initial,
    ground: &dyn Ground,
    seed: u64,
    attach: &'c mut (dyn AttachBuild + 'c),
) -> Result<Layout<'t>, Box<Diagnostic>> {
    layout_passes(root, builds, initial, ground, seed, true, Some(attach))
}

/// [`layout`], with the second pass for spot-facing children on or off.
fn layout_passes<'t, 'c>(
    root: &'t Instance,
    builds: &'c Builds,
    initial: &'c Initial,
    ground: &dyn Ground,
    seed: u64,
    second_pass: bool,
    attach: Option<&'c mut (dyn AttachBuild + 'c)>,
) -> Result<Layout<'t>, Box<Diagnostic>> {
    let Some(map) = find_map(root) else {
        return Err(Box::new(
            Diagnostic::error(root.span, "there is no `<map>` to lay out here").note(
                "`rmlc build` builds the map: the component whose outermost element is `<map>`",
            ),
        ));
    };
    let mut m = Measurer::new(initial, builds, Rng::new(seed).fork("layout"));
    m.second_pass = second_pass;
    m.attach = attach;
    m.diags = width::check(map, &m.attrs);
    let item = route::map(&mut m, map);
    m.finish();
    unread::check(&mut m, map);
    let base_y = ground.stand_y(0, 0);
    let placed = place(item, 0, base_y, 0);
    let start = placed
        .road
        .first()
        .copied()
        .unwrap_or(BlockPos::new(0, base_y, 0));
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
        spawn_yaw: m.start_heading.yaw(),
        spawn_path: None,
        base_y,
        diagnostics: m.diags,
    };
    building::settle(&mut out.root, ground, true);
    find_spawn(&mut out);
    // Two stretches of road running into each other are reported by the route's own check.
    if !out
        .diagnostics
        .iter()
        .any(|d| d.is_error() && d.files.is_some())
    {
        check_overlaps(&mut out);
    }
    Ok(out)
}

/// The map's `<spawn/>` (at most one: more is an error naming them): the players start on it,
/// facing its front.
pub(crate) fn find_spawn(l: &mut Layout<'_>) {
    let spawns: Vec<(BlockPos, Turn, Path, Span)> = l
        .root
        .walk()
        .into_iter()
        .filter(|p| p.inst.kind == Kind::Native("spawn".into()))
        .map(|p| (p.min, p.turn, p.path.clone(), p.inst.span))
        .collect();
    if let [(pos, turn, path, _)] = spawns.as_slice() {
        l.spawn = *pos;
        l.spawn_yaw = turn.yaw();
        l.spawn_path = Some(path.clone());
    } else if spawns.len() > 1 {
        let mut d = Diagnostic::error(
            spawns[1].3,
            format!(
                "a map has one player spawn, but {} `<spawn/>`s are placed",
                spawns.len()
            ),
        );
        for (_, _, path, span) in spawns.iter().take(3) {
            d = d.label(*span, format!("`<spawn/>` at {path}"));
        }
        l.diagnostics.push(d.note(
            "a component holding a `<spawn/>` is placed more than once (or in a loop): keep the `<spawn/>` where the players should start",
        ));
    }
}

/// Puts every building's floor where it meets `ground` (the median of the ground under its
/// walls; `building::settle`): run again once the real ground is known (the terrain then
/// digs each building in, `terrain::dig`; `dug` is false for a late building, which the ground
/// is not cut for: `crate::late`).
pub fn settle_buildings(root: &mut Placed<'_>, ground: &dyn Ground, dug: bool) {
    building::settle(root, ground, dug);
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
