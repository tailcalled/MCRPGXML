//! The terrain engine (v1): real landscape under the laid-out map (docs/TERRAIN.md; the design
//! is docs/proposals/terrain.md).
//!
//! Layout places everything in 2D first. Then:
//!
//! 1. [`features`]: the terrain skeleton is read from the laid-out tree: landforms (native
//!    elements with kind `Landform`: `plateau`, `peak`, `pillar`, `basin`, `wetland`, `sea`,
//!    `ridge`, `channel`; `std/landforms.rml` wraps them as `hill`, `sea_stack`, `marsh`...),
//!    the areas' ambience (`biome`, `roughness`, `edge`, `palette.path`) and the route;
//! 2. [`profile`]: the route's height from the landforms along it, with a gradient check;
//! 3. [`shape`]: a membrane solve ([`solve`]) through the features' targets, landforms blended
//!    in locally, eroded-looking noise ([`noise`]), rivers, the route laid exactly, each site's
//!    soft level, barriers, and water ([`water`]);
//! 4. [`Terrain::settle`] moves every site to the level the ground chose for it;
//! 5. [`paint`] writes rock, soil, water, the road, biomes, plants and trees.
//!
//! Everything random is keyed by the seed and a position or a tree path, never a shared stream;
//! every loop is bounded. The result implements [`Ground`].

pub mod cave;
pub mod cliff;
pub mod dig;
pub mod features;
pub mod grid;
pub mod noise;
pub mod paint;
pub mod profile;
pub mod shape;
pub mod solve;
pub mod streets;
pub mod walk;
pub mod water;

#[cfg(test)]
mod tests;

use std::collections::{BTreeMap, BTreeSet};

use crate::build::Builds;
use crate::expand::{Kind, Path};
use crate::layout::ground::{Ground, SiteGround};
use crate::layout::{Attrs, Layout, Placed, Thing};
use crate::reactive::Initial;
use crate::structure::plan::{Foundation, Plan};
use crate::syntax::diag::Diagnostic;
use crate::world::{BlockBox, BlockPos, World, WorldError};

pub use features::{LAND, SEA_LEVEL};
use shape::{NO_WATER, Shaped};

/// A rectangle of columns: its low and high corner (x, z), inclusive.
pub type Columns = ((i32, i32), (i32, i32));

/// A site as the terrain sees it: one rigid piece of the laid-out tree.
#[derive(Clone, Debug)]
pub struct SiteIn {
    pub path: Path,
    pub min: (i32, i32),
    pub max: (i32, i32),
    /// One column (a block, an entity, a marker): it stands on whatever is there.
    pub single: bool,
    /// Underground (inside an `<area underground>`'s mountain): the space carved for it.
    pub room: Option<cave::Room>,
    /// How it meets the ground.
    pub contact: Contact,
    /// The columns where it stands something on the ground (a block at its foot, not
    /// `box.pave` paving and not air), if known (terrain v8): a prop or a portal levels the
    /// ground exactly only under these, and elsewhere in its footprint only keeps it from
    /// poking up into it. `None`: the whole footprint (it has no build: a reactive
    /// `{% if %}` whose cases differ, a stand-in).
    pub stands: Option<Vec<(i32, i32)>>,
}

/// How a site meets the ground (docs/TERRAIN.md, "Ground contact").
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Contact {
    /// The ground is levelled softly under it (a prop, a well, a stand-in).
    Level,
    /// A building: the ground stays as it is, and the building meets it (its plinth steps
    /// down the slope, steps lead from its doors; `layout::building::settle`).
    Building,
    /// A building on stilts: the same, and over water too (other buildings get an islet there).
    Stilts,
    /// Paving (`box.pave`: a square, a plaza): the ground under it is only eased, and the
    /// paving follows it.
    Paved,
    /// A build with a `box.footing` under every column (a well, a causeway): the ground stays
    /// as it is and the footings reach down to it; it stands at the upper quartile of the
    /// ground under it (on the road, at the road's level).
    Footed,
}

/// The shaped terrain of one map.
#[derive(Clone, Debug)]
pub struct Terrain {
    shaped: Shaped,
    /// The builds that are nothing but paving (`box.pave`), by path: they follow the ground,
    /// and what is anchored on them finds its own ground.
    paved: BTreeSet<Path>,
}

/// Builds the terrain for a laid-out map. `Err` holds the route's gradient errors.
pub fn build(
    layout: &Layout<'_>,
    builds: &Builds,
    initial: &Initial,
    seed: u64,
) -> Result<Terrain, Vec<Diagnostic>> {
    let attrs = Attrs::new(initial);
    let seed = noise::sub(seed, "terrain");
    let skeleton = features::skeleton(layout, &attrs, seed);
    let base = layout.base_y;
    let paved = paved(builds);
    // Builds that meet the ground themselves: every column they stand on has a
    // `box.footing` down to the ground (their level isn't forced on the land).
    let footed: BTreeSet<Path> = builds
        .boxes
        .iter()
        .filter(|(_, bx)| {
            !bx.footings.is_empty()
                && bx.paves.is_empty()
                && bx
                    .blocks
                    .keys()
                    .all(|p| bx.footings.contains_key(&(p.0, p.2)))
        })
        .map(|(p, _)| p.clone())
        .collect();
    // (The hidden cases of a reactive `{% if %}` that splits get sites too: the ground is
    // shaped once, for whichever case shows.)
    let sites: Vec<SiteIn> = units(&layout.root, &paved)
        .into_iter()
        .chain(hidden_units(&layout.root, &paved))
        .map(|p| {
            let m = p.max();
            let room = skeleton
                .undergrounds
                .iter()
                .find(|u| {
                    p.path.0.starts_with(&u.path.0)
                        && u.holds(&skeleton.route, (p.min.x, p.min.z), (m.x, m.z))
                })
                .map(|_| cave::Room::of(p, &attrs, m.y - base));
            SiteIn {
                path: p.path.clone(),
                min: (p.min.x, p.min.z),
                max: (m.x, m.z),
                single: p.size.w <= 1 && p.size.d <= 1,
                room,
                contact: if paved.contains(&p.path) && p.thing == Thing::Built {
                    Contact::Paved
                } else if has_shell(p, &|s| s.foundation == Foundation::Stilts) {
                    Contact::Stilts
                } else if has_shell(p, &|_| true) {
                    Contact::Building
                } else if footed.contains(&p.path) && p.thing == Thing::Built {
                    Contact::Footed
                } else {
                    Contact::Level
                },
                stands: stand_columns(p, builds),
            }
        })
        .collect();
    let shaped = shape::shape(&skeleton, &sites, seed)?;
    Ok(Terrain { shaped, paved })
}

/// The builds that are nothing but paving (`box.pave`).
pub(crate) fn paved(builds: &Builds) -> BTreeSet<Path> {
    builds
        .boxes
        .iter()
        .filter(|(_, bx)| !bx.paves.is_empty() && bx.blocks.keys().all(|p| bx.paves.contains(p)))
        .map(|(p, _)| p.clone())
        .collect()
}

/// The columns where a rigid piece stands something on the ground ([`SiteIn::stands`]): the
/// foot (build-local y 0, or y -1 if it isn't paving) of each of its builds' blocks, and its
/// blocks and markers. `None` when that isn't known (a reactive `{% if %}` in it: its cases
/// stand on different columns).
pub(crate) fn stand_columns(p: &Placed<'_>, builds: &Builds) -> Option<Vec<(i32, i32)>> {
    let mut out = std::collections::BTreeSet::new();
    for q in p.walk() {
        if q.inst.kind == Kind::Switch || !q.cases.is_empty() {
            return None;
        }
        match &q.thing {
            Thing::Block | Thing::Marker { .. } => {
                let m = q.max();
                for z in q.min.z..=m.z {
                    for x in q.min.x..=m.x {
                        out.insert((x, z));
                    }
                }
            }
            Thing::Built => {
                let (Some(bx), Some(frame)) = (
                    builds.boxes.get(&q.path),
                    builds.frame(&q.path, q.min, q.turn),
                ) else {
                    continue;
                };
                for (&(x, y, z), b) in &bx.blocks {
                    let foot = y == 0 || (y == -1 && !bx.paves.contains(&(x, y, z)));
                    let id = b.block.split('[').next().unwrap_or(&b.block);
                    let air = matches!(
                        id.trim_start_matches("minecraft:"),
                        "air" | "cave_air" | "void_air"
                    );
                    if foot && !air {
                        out.insert(frame.column(x, z));
                    }
                }
            }
            _ => {}
        }
    }
    Some(out.into_iter().collect())
}

/// Whether a piece holds a building's shell like `what` (it meets the ground by itself).
fn has_shell(p: &Placed<'_>, what: &dyn Fn(&Plan) -> bool) -> bool {
    matches!(&p.thing, Thing::Shell(s) if what(s)) || p.children.iter().any(|c| has_shell(c, what))
}

/// Whether a placed node is split into its children for grounding (each child finds its own
/// ground), rather than standing as one rigid piece: areas, landforms, placeholders (their
/// contents are stand-ins), groups and spread-out layouts (`scatter`, `grid`, `cluster`), and
/// component wrappers around one of those.
pub(crate) fn splits(p: &Placed<'_>, paved: &BTreeSet<Path>) -> bool {
    // Paving with things anchored on it (a square): the paving follows the ground and each
    // thing on it finds its own.
    if p.thing == Thing::Container
        && p.children
            .first()
            .is_some_and(|c| c.thing == Thing::Built && c.path == p.path)
        && paved.contains(&p.path)
    {
        return true;
    }
    match &p.thing {
        // A cluster's paving holds its buildings: each stands on its own ground.
        Thing::Area | Thing::Reserved { .. } | Thing::Paving(_) => true,
        Thing::Container => match &p.inst.kind {
            Kind::Native(n) => {
                features::form(n).is_some()
                    || n == "group"
                    || matches!(
                        p.inst.attr("layout").map(|a| &a.value),
                        Some(crate::expand::Value::Text(t)
                            | crate::expand::Value::Enum { variant: t, .. })
                            if ["scatter", "grid", "cluster"].contains(&t.as_str())
                    )
            }
            Kind::Component { .. } | Kind::Switch | Kind::Case { .. } => {
                matches!(p.children.as_slice(), [c] if c.path != p.path && (splits(c, paved) || c.thing == Thing::Area))
            }
            _ => false,
        },
        _ => false,
    }
}

/// Whether a node that doesn't split moves as one piece: a leaf, a container with something
/// in it, or a reactive `{% if %}` whose initial case is empty (its other cases appear in its
/// room at runtime, so the room must stand on the ground too).
pub(crate) fn rigid(p: &Placed<'_>) -> bool {
    p.thing.is_leaf() || !p.children.is_empty() || p.inst.kind == Kind::Switch
}

/// The rigid pieces of a placed tree, in tree order.
pub fn units<'a, 't>(p: &'a Placed<'t>, paved: &BTreeSet<Path>) -> Vec<&'a Placed<'t>> {
    let mut out = Vec::new();
    fn walk<'a, 't>(p: &'a Placed<'t>, paved: &BTreeSet<Path>, out: &mut Vec<&'a Placed<'t>>) {
        if !p.thing.is_leaf() && splits(p, paved) {
            for c in &p.children {
                walk(c, paved, out);
            }
        } else if rigid(p) {
            out.push(p);
        }
    }
    walk(p, paved, &mut out);
    out
}

/// The rigid pieces of the hidden cases of reactive `{% if %}`s that split (an area, a group
/// of sites: [`settle_hidden_cases`]), in tree order. They aren't [`units`] (the initial
/// world doesn't show them), but the terrain gives them sites too: it is shaped once, for
/// whichever case shows, and a hidden case's pieces settle at their sites' levels.
pub fn hidden_units<'a, 't>(p: &'a Placed<'t>, paved: &BTreeSet<Path>) -> Vec<&'a Placed<'t>> {
    let mut out = Vec::new();
    fn walk<'a, 't>(p: &'a Placed<'t>, paved: &BTreeSet<Path>, out: &mut Vec<&'a Placed<'t>>) {
        if p.thing.is_leaf() || !splits(p, paved) {
            return;
        }
        for c in &p.children {
            walk(c, paved, out);
        }
        for c in p.cases.iter().flatten() {
            out.extend(units(c, paved));
        }
    }
    walk(p, paved, &mut out);
    out
}

impl Terrain {
    /// Moves every site of the layout to the ground level chosen for it, and the roads, the
    /// spawn and the ground's extent with it. Layout placed everything at one stand level;
    /// each rigid piece moves as a whole, and something standing at a mark of a `build`
    /// (`at="hearth"`) moves with that build.
    pub fn settle(&mut self, layout: &mut Layout<'_>) {
        let base = layout.base_y;
        // Each unit's shift, by path.
        let mut shifts: Vec<(Path, i32)> = Vec::new();
        for u in units(&layout.root, &self.paved) {
            let to = match self.shaped.sites.get(&u.path) {
                Some(sg) => sg.floor_y,
                None => self.stand_y(u.min.x, u.min.z),
            };
            shifts.push((u.path.clone(), to - base));
        }
        let owner_shift = |owner: &Path| -> Option<i32> {
            shifts
                .iter()
                .filter(|(p, _)| owner.0.starts_with(&p.0))
                .max_by_key(|(p, _)| p.0.len())
                .map(|(_, s)| *s)
        };
        // Something at a mark of a build moves with it; what stands on paving finds its own
        // ground.
        let resolved: BTreeMap<Path, i32> = units(&layout.root, &self.paved)
            .iter()
            .zip(&shifts)
            .map(|(u, (_, s))| {
                let s = u
                    .at_owner
                    .as_ref()
                    .filter(|o| !self.paved.contains(o))
                    .and_then(&owner_shift)
                    .unwrap_or(*s);
                (u.path.clone(), s)
            })
            .collect();
        let moved = apply_shifts(&mut layout.root, &resolved, &self.paved);
        debug_assert!(
            moved.len() == resolved.len() && moved.iter().all(|p| resolved.contains_key(p)),
            "every terrain unit moves once, found by its path"
        );
        settle_hidden_cases(self, &mut layout.root, &self.paved, base);
        // Buildings meet the real ground themselves (the median of the ground under their
        // walls, a plinth stepping down the slope); the terrain then cuts the high side back
        // to their floors (`dig`).
        crate::layout::settle_buildings(&mut layout.root, self, true);
        dig::dig_in(&mut self.shaped, &layout.root);
        // Then villages' streets and lanes, which lead to the doors as they are now.
        streets::lay(&mut self.shaped, &layout.root);
        fit_containers(&mut layout.root);
        // Roads at their graded level.
        fn roads(p: &mut Placed<'_>, t: &Terrain) {
            for q in &mut p.road {
                q.y = t.stand_y(q.x, q.z);
            }
            for c in p.children.iter_mut().chain(p.cases.iter_mut().flatten()) {
                roads(c, t);
            }
        }
        roads(&mut layout.root, self);
        // The spawn: on its `<spawn/>` (moved with its site), or at the road's start.
        let spawn_node = layout
            .spawn_path
            .as_ref()
            .and_then(|p| layout.root.find(p))
            .map(|p| p.min);
        layout.spawn = match spawn_node {
            Some(p) => p,
            None => {
                let start = layout.root.road.first().copied().unwrap_or(layout.spawn);
                BlockPos::new(start.x, self.stand_y(start.x, start.z), start.z)
            }
        };
        let g = &self.shaped.surface;
        let (x1, z1) = g.xz(g.v.len() - 1);
        layout.ground = (
            BlockPos::new(g.x0, layout.spawn.y, g.z0),
            BlockPos::new(x1, layout.spawn.y, z1),
        );
    }

    /// The water check of docs/research/minecraft-tech.md §11: every water column is held by
    /// water or ground at least as high on all four sides.
    pub fn water_is_stable(&self) -> Result<(), String> {
        // Barrier columns and bridge supports stand from the ground up: they hold water too.
        let s = &self.shaped;
        let mut ground = s.surface.clone();
        for (i, g) in ground.v.iter_mut().enumerate() {
            *g = (*g).max(s.barrier.v[i]).max(s.posts.v[i]);
        }
        water::is_stable(&ground, &s.water, &s.fall)
    }

    /// Late elements take these footprints: nothing grows there.
    pub fn occupy(&mut self, boxes: &[Columns]) {
        let g = &mut self.shaped.occupied;
        for &((x0, z0), (x1, z1)) in boxes {
            for z in z0..=z1 {
                for x in x0..=x1 {
                    if let Some(i) = g.idx(x, z) {
                        g.v[i] = true;
                    }
                }
            }
        }
    }

    /// The carved floor at a column underground (things there stand on it, not on the
    /// mountain over it).
    fn cave_floor(&self, x: i32, z: i32) -> Option<i32> {
        self.shaped
            .caves
            .cells
            .get(x, z)
            .filter(|c| c.carved())
            .map(|c| c.floor)
    }

    /// The shaped fields (for tests and renders).
    pub fn shaped(&self) -> &Shaped {
        &self.shaped
    }

    /// The world box the terrain covers (x/z; y from the lowest surface to the highest).
    pub fn extent(&self) -> BlockBox {
        let g = &self.shaped.surface;
        let (x1, z1) = g.xz(g.v.len() - 1);
        let lo = g.v.iter().copied().min().unwrap_or(SEA_LEVEL);
        let hi = g.v.iter().copied().max().unwrap_or(SEA_LEVEL);
        BlockBox::new(BlockPos::new(g.x0, lo, g.z0), BlockPos::new(x1, hi, z1))
    }
}

/// Shifts each unit's subtree by its resolved shift, found by the unit's path (not by its
/// place in [`units`]' order, so the two walks can't silently pair the wrong pieces). Returns
/// the paths of the units it moved, in tree order: each a key of `shifts`, once.
fn apply_shifts(
    root: &mut Placed<'_>,
    shifts: &BTreeMap<Path, i32>,
    paved: &BTreeSet<Path>,
) -> Vec<Path> {
    fn apply(
        p: &mut Placed<'_>,
        shifts: &BTreeMap<Path, i32>,
        paved: &BTreeSet<Path>,
        moved: &mut Vec<Path>,
    ) {
        if !p.thing.is_leaf() && splits(p, paved) {
            for c in &mut p.children {
                apply(c, shifts, paved, moved);
            }
        } else if rigid(p) {
            let s = shifts.get(&p.path).copied().unwrap_or(0);
            moved.push(p.path.clone());
            shift(p, s);
        }
    }
    let mut moved = Vec::new();
    apply(root, shifts, paved, &mut moved);
    moved
}

/// Moves a subtree up or down, the hidden cases of reactive `{% if %}`s in it included.
pub(crate) fn shift(p: &mut Placed<'_>, dy: i32) {
    p.min.y += dy;
    for q in &mut p.road {
        q.y += dy;
    }
    for c in p.children.iter_mut().chain(p.cases.iter_mut().flatten()) {
        shift(c, dy);
    }
}

/// The hidden cases of a reactive `{% if %}` that splits (its one child splits: an area, a
/// group of sites) aren't terrain units, so [`apply`] doesn't move them: each of their rigid
/// pieces stands on the ground under its corner, as a unit without a site does. (A switch
/// that moves as one piece takes its cases along in [`shift`].)
fn settle_hidden_cases(t: &Terrain, p: &mut Placed<'_>, paved: &BTreeSet<Path>, base: i32) {
    if p.thing.is_leaf() || !splits(p, paved) {
        return;
    }
    for c in &mut p.children {
        settle_hidden_cases(t, c, paved, base);
    }
    for c in p.cases.iter_mut().flatten() {
        settle_free(t, c, paved, base);
    }
}

/// [`apply`] for the pieces of hidden cases: each rigid piece moves to its site's level
/// ([`hidden_units`]), or to the ground at its corner (a piece of a hidden case nested in another).
fn settle_free(t: &Terrain, p: &mut Placed<'_>, paved: &BTreeSet<Path>, base: i32) {
    if !p.thing.is_leaf() && splits(p, paved) {
        for c in p.children.iter_mut().chain(p.cases.iter_mut().flatten()) {
            settle_free(t, c, paved, base);
        }
    } else if rigid(p) {
        let to = match t.shaped.sites.get(&p.path) {
            Some(sg) => sg.floor_y,
            None => t.stand_y(p.min.x, p.min.z),
        };
        let s = to - base;
        shift(p, s);
    }
}

/// Containers span their children again after the children moved.
pub(crate) fn fit_containers(p: &mut Placed<'_>) {
    for c in p.children.iter_mut().chain(p.cases.iter_mut().flatten()) {
        fit_containers(c);
    }
    if p.thing.is_leaf() || p.children.is_empty() {
        return;
    }
    let lo = p.children.iter().map(|c| c.min.y).min().unwrap_or(p.min.y);
    let hi = p
        .children
        .iter()
        .map(|c| c.max().y)
        .max()
        .unwrap_or(p.max().y);
    p.min.y = lo;
    p.size.h = hi - lo + 1;
}

impl Ground for Terrain {
    fn stand_y(&self, x: i32, z: i32) -> i32 {
        let s = &self.shaped;
        let i = match s.surface.idx(x, z) {
            Some(i) => i,
            None => return s.surface.at(x, z) + 1,
        };
        if let Some(c) = s.caves.at(i) {
            return c.feet();
        }
        if s.deck.v[i] != NO_WATER {
            return s.deck.v[i] + 1 + i32::from(s.deck_step.v[i] == shape::STEP_SLAB);
        }
        if s.water.v[i] != NO_WATER {
            return s.water.v[i] + 1;
        }
        s.surface.v[i]
            + if s.road.v[i] == 1 && s.slab.v[i] {
                2
            } else {
                1
            }
    }

    fn surface_y(&self, x: i32, z: i32) -> i32 {
        match self.cave_floor(x, z) {
            Some(f) => f,
            None => self.shaped.surface.at(x, z),
        }
    }

    fn natural_y(&self, x: i32, z: i32) -> i32 {
        match self.cave_floor(x, z) {
            Some(f) => f,
            None => self.shaped.natural.at(x, z),
        }
    }

    fn water_y(&self, x: i32, z: i32) -> Option<i32> {
        self.shaped.water.get(x, z).filter(|&w| w != NO_WATER)
    }

    fn deck(&self, x: i32, z: i32) -> bool {
        self.shaped.deck.get(x, z).is_some_and(|d| d != NO_WATER)
    }

    fn half_step(&self, x: i32, z: i32) -> bool {
        self.shaped.half_steps.contains(&(x, z))
    }

    fn site(&self, path: &Path) -> Option<SiteGround> {
        self.shaped.sites.get(path).copied()
    }

    fn paints_biomes(&self) -> bool {
        true
    }

    fn roads(&self) -> Option<&crate::roads::Columns> {
        Some(&self.shaped.roads)
    }

    fn paint(
        &self,
        world: &mut World,
        _area: BlockBox,
        roads: &crate::layout::ground::RoadBlocks,
    ) -> Result<(), WorldError> {
        paint::paint(&self.shaped, world, roads)?;
        paint::biomes(&self.shaped, world)
    }
}
