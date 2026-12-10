//! Realize: the placed initial world becomes blocks, block entities and entities in a
//! [`World`], plus the level settings and the map's datapack.
//!
//! Drawn, in this order: the ground and roads ([`Ground`]), each area's biome, the outline of
//! every placeholder that reserves space, then the leaves: vanilla blocks (containers get
//! their item children, signs a waxed empty sign), `build` output, entities (with the items
//! their `slot="mainhand"`... children name), and a marker for
//! every placeholder component (a coloured wool block with a sign naming it, so it can be
//! found in-game and in renders).
//!
//! Everything is drawn turned the way layout turned it ([`Placed::turn`]): block states
//! (`facing`, `axis`, `rotation`... via [`crate::version::block_states::rotate`]), `build`
//! boxes and their marks, entity yaw, and marker signs.
//!
//! Only the initial state is drawn into the world (entities of other reactive cases are
//! summoned at runtime: [`crate::switches`], [`make_entity`]). **Reactive blocks**: each unit
//! whose blocks change at runtime (an outermost reactive `{% if %}` with blocks, a reactive
//! build outside every `{% if %}`: [`crate::switches::Switches`]) is drawn in every variant
//! right where the initial one went, recording the blocks each touches, and put back; what
//! differs becomes a [`Swap`] ([`crate::swaps`]), and a marker entity in each chunk it changes
//! lets the runtime apply it there once the chunk is loaded (docs/SCRIPT.md, "Reactive
//! blocks"). The datapack gets the load, tick and player-placing functions here;
//! the runtime scripts (`crate::script`) are added to it afterwards, and the click boxes they
//! need (interaction entities over elements with `use`/`talk` handlers) are placed here.

use std::collections::{BTreeMap, BTreeSet};

use crate::build::Builds;
use crate::datapack::{Datapack, Function, ResourceId};
use crate::expand::value::Value;
use crate::expand::{Instance, Kind, Path};
use crate::layout::ground::Ground;
use crate::layout::{Layout, Placed, Thing};
use crate::reactive::Initial;
use crate::rng::Rng;
use crate::script::Interaction;
use crate::swaps::{Cell, Drawn as DrawnCells, Swap, Unit};
use crate::switches::Switches;
use crate::syntax::diag::Diagnostic;
use crate::version::block_states::rotate;
use crate::version::chunk::block_entity_slots;
use crate::version::moving;
use crate::world::{
    BlockBox, BlockEntity, BlockPos, BlockState, Entity, Frame, ItemStack, LevelSettings, Offer,
    SignSide, VillagerLook, World, WorldError,
};

/// The colours markers cycle through (wool and carpet ids are `<colour>_wool`, `<colour>_carpet`).
const COLOURS: [&str; 16] = [
    "white",
    "orange",
    "magenta",
    "light_blue",
    "yellow",
    "lime",
    "pink",
    "gray",
    "light_gray",
    "cyan",
    "purple",
    "blue",
    "brown",
    "green",
    "red",
    "black",
];

/// The entity params (prelude `vanilla entity`) that are equipment slots.
pub const EQUIPMENT_SLOTS: [&str; 6] = ["head", "chest", "legs", "feet", "mainhand", "offhand"];

/// The marker colour of a placeholder: fixed per component name, so every `<cottage>` matches.
pub fn marker_colour(name: &str) -> &'static str {
    let i = Rng::new(0)
        .fork("marker")
        .fork(name)
        .below(COLOURS.len() as u64) as usize;
    COLOURS[i]
}

/// One thing realize drew, for reports and tests.
#[derive(Clone, PartialEq, Debug)]
pub struct Drawn {
    pub path: Path,
    pub kind: DrawnKind,
    /// A representative block position (a marker's sign, a build's topmost block...).
    pub pos: BlockPos,
    /// The block or entity id there (namespaced).
    pub id: String,
    /// The block with its state, as turned (`minecraft:chest[facing=south]`); the id for an
    /// entity.
    pub state: String,
    /// The first line of a marker's sign.
    pub line: Option<String>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum DrawnKind {
    Block,
    Chest,
    Built,
    /// A building's shell: many blocks, no single block id (not a smoke-test block check).
    Shell,
    Entity,
    Marker,
}

/// Everything realize produced.
#[derive(Debug)]
pub struct Realized {
    pub world: World,
    pub level: LevelSettings,
    pub pack: Datapack,
    pub namespace: String,
    pub drawn: Vec<Drawn>,
    /// Marks from `build` (`box.mark`), in world coordinates: (instance path, name) -> position.
    pub marks: BTreeMap<(Path, String), BlockPos>,
    /// The blocks reactive units change at runtime, in tree order (empty ones left out).
    pub swaps: Vec<Swap>,
    /// Where each building's own sign (`<building sign=...>`) went, by the building's path
    /// (a sign that follows the state is rewritten there; docs/SCRIPT.md, "Re-applied values
    /// at runtime").
    pub signs: BTreeMap<Path, BlockPos>,
    /// Every block with a state of its own (`version::moving`) as drawn, hidden cases included.
    pub moving: BTreeMap<Path, BlockState>,
    pub diagnostics: Vec<Diagnostic>,
}

impl Realized {
    pub fn errors(&self) -> usize {
        self.diagnostics.iter().filter(|d| d.is_error()).count()
    }
}

/// The datapack namespace for a map component name: lowercase `[a-z0-9_]`.
pub fn namespace(name: &str) -> String {
    let s: String = name
        .chars()
        .map(|c| {
            let c = c.to_ascii_lowercase();
            if c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect();
    if s.is_empty() { "map".into() } else { s }
}

/// For every `build` with things anchored in it (`<group layout="room">`: a tunnel's
/// frames round what stands in it), the boxes of those things, by the build's path.
fn anchored_in_builds(root: &Placed<'_>) -> BTreeMap<Path, Vec<(BlockPos, BlockPos)>> {
    let mut out: BTreeMap<Path, Vec<(BlockPos, BlockPos)>> = BTreeMap::new();
    for p in root.walk() {
        for b in p.children.iter().filter(|c| c.thing == Thing::Built) {
            for c in p
                .children
                .iter()
                .filter(|c| c.at_owner.as_ref() == Some(&b.path))
            {
                out.entry(b.path.clone())
                    .or_default()
                    .push((c.min, c.max()));
            }
        }
    }
    out
}

struct Realizer<'c> {
    world: World,
    ground: &'c dyn Ground,
    initial: &'c Initial,
    builds: &'c Builds,
    rng: Rng,
    ns: String,
    drawn: Vec<Drawn>,
    marks: BTreeMap<(Path, String), BlockPos>,
    diags: Vec<Diagnostic>,
    /// What stands anchored in each `build` (by the build's path): boxes its own blocks
    /// overhead give way to.
    clear: BTreeMap<Path, Vec<(BlockPos, BlockPos)>>,
    /// The map element (for errors about generated things).
    root_span: crate::syntax::source::Span,
    /// Extra tags on the entities of elements, by path (from the scripts).
    entity_tags: &'c BTreeMap<Path, Vec<String>>,
    /// Entities riding the entities of elements, by path (from the scripts).
    riders: &'c BTreeMap<Path, Entity>,
    switches: &'c Switches<'c>,
    /// While drawing a reactive unit: every position written, with what was there before.
    rec: Option<BTreeMap<BlockPos, Cell>>,
    /// Drawing a variant that isn't in the initial world: no entities, nothing reported.
    variant: bool,
    /// What each reactive unit drew: unit, its path and span, its initial variant, its cells.
    units: Vec<(Unit, Path, crate::syntax::source::Span, usize, DrawnCells)>,
    /// How far each entity drawn so far was moved up or down to stand on what is under it
    /// (a bed, a slab): its click box moves with it.
    lifts: BTreeMap<Path, f64>,
    /// Where each building's own sign (`<building sign=...>`) went.
    signs: BTreeMap<Path, BlockPos>,
    /// [`Realized::moving`].
    moving: BTreeMap<Path, BlockState>,
    /// While a switch's unit draws one combination: the look of each reactive attachment in
    /// it (by path), for the shells it draws.
    attach_looks: BTreeMap<Path, usize>,
}

/// Draws the laid-out initial world. `name` is the map component's name (the namespace) and
/// `title` the map's title.
pub fn realize(
    layout: &Layout<'_>,
    builds: &Builds,
    initial: &Initial,
    ground: &dyn Ground,
    name: &str,
    title: &str,
    seed: u64,
) -> Realized {
    realize_with(
        layout,
        builds,
        initial,
        ground,
        name,
        title,
        seed,
        &[],
        &BTreeMap::new(),
        &BTreeMap::new(),
        &Switches::default(),
    )
}

/// [`realize`], also placing the scripts' click boxes (interaction entities), adding the tags
/// they find elements' entities by (`entity_tags`, by element path) and their riders.
#[allow(clippy::too_many_arguments)]
pub fn realize_with(
    layout: &Layout<'_>,
    builds: &Builds,
    initial: &Initial,
    ground: &dyn Ground,
    name: &str,
    title: &str,
    seed: u64,
    interactions: &[Interaction],
    entity_tags: &BTreeMap<Path, Vec<String>>,
    riders: &BTreeMap<Path, Entity>,
    switches: &Switches<'_>,
) -> Realized {
    let map = layout.root.inst;
    let biome = prop_id(map, "biome").unwrap_or_else(|| "plains".into());
    let mut r = Realizer {
        world: World::new(&biome),
        ground,
        initial,
        builds,
        rng: Rng::new(seed).fork("realize"),
        ns: namespace(name),
        drawn: Vec::new(),
        marks: BTreeMap::new(),
        diags: Vec::new(),
        clear: anchored_in_builds(&layout.root),
        root_span: map.span,
        entity_tags,
        riders,
        switches,
        rec: None,
        variant: false,
        units: Vec::new(),
        lifts: BTreeMap::new(),
        signs: BTreeMap::new(),
        moving: BTreeMap::new(),
        attach_looks: BTreeMap::new(),
    };
    let (lo, hi) = layout.ground;
    // The reactive units, by the path of their node. Their outlines, paths and streets are drawn with
    // their other blocks, so the unit's recording sees them.
    let units = unit_paths(switches);
    let in_unit = |path: &Path| {
        units.iter().any(|(u, k)| match k {
            Unit::Switch(_) => path.0.starts_with(&u.0),
            Unit::Build(_) => path == u,
        })
    };
    // Every other road is drawn with the ground.
    let roads: Vec<(BlockPos, BlockState)> = builds
        .roads
        .iter()
        .filter(|(of, _)| !in_unit(of))
        .flat_map(|(_, blocks)| blocks)
        .cloned()
        .collect();
    if let Err(e) = ground.paint(&mut r.world, BlockBox::new(lo, hi), &roads) {
        r.world_error(map, &e);
    }
    let nodes = layout.root.walk();
    // Late elements after everything else, over what they override: but one in a reactive
    // `{% if %}`, or inside another, is drawn with it.
    let late = |p: &Placed<'_>| {
        p.path.is_late()
            && !switches.blocks.iter().any(|&i| {
                let sw = &switches.list[i].inst.path;
                !sw.is_late() && p.path.0.starts_with(&sw.0)
            })
    };
    let (late, nodes): (Vec<_>, Vec<_>) = nodes.into_iter().partition(|p| late(p));
    let nodes: Vec<&Placed<'_>> = nodes.into_iter().chain(late).collect();
    for p in &nodes {
        if p.thing == Thing::Area && !std::ptr::eq(*p, &layout.root) && !ground.paints_biomes() {
            r.biome(p);
        }
    }
    for p in &nodes {
        if !in_unit(&p.path) {
            r.ground_work(p);
        }
    }
    let mut open: Option<(Unit, &Placed<'_>)> = None;
    let mut later: Vec<&Placed<'_>> = Vec::new();
    for p in &nodes {
        if let Some((u, up)) = open
            && !p.path.0.starts_with(&up.path.0)
        {
            r.finish_unit(u, up);
            open = None;
        }
        if open.is_none()
            && let Some(&u) = units.get(&p.path)
        {
            r.rec = Some(BTreeMap::new());
            open = Some((u, *p));
        }
        if open.is_some() {
            r.ground_work(p);
        }
        // Entities last, so each stands on whatever was drawn under it (a bed a sibling draws).
        if p.thing == Thing::Entity {
            later.push(*p);
        } else {
            r.leaf(p);
        }
        // A build is only its own blocks: what is placed inside it (a lamp on a plaza) is
        // drawn after it, maybe as a unit of its own.
        if let Some((u @ Unit::Build(_), up)) = open
            && std::ptr::eq(up, *p)
        {
            r.finish_unit(u, up);
            open = None;
        }
    }
    if let Some((u, up)) = open {
        r.finish_unit(u, up);
    }
    for p in later {
        r.leaf(p);
    }
    for i in interactions {
        r.interaction(i);
    }
    let swaps = r.swaps();

    let mut level = LevelSettings::adventure(title, seed, layout.spawn);
    level.spawn_yaw = layout.spawn_yaw;
    // `<map difficulty=...>` (the server's `server.properties` repeats it: `version::server`).
    level.difficulty = match map.attr("difficulty").map(|a| initial.value(&a.value)) {
        Some(Value::Enum { variant, .. }) => match variant.as_str() {
            "peaceful" => crate::world::Difficulty::Peaceful,
            "easy" => crate::world::Difficulty::Easy,
            "hard" => crate::world::Difficulty::Hard,
            _ => crate::world::Difficulty::Normal,
        },
        _ => crate::world::Difficulty::Normal,
    };
    let pack = match datapack(&r.ns, title, layout.spawn, layout.spawn_yaw) {
        Ok(p) => p,
        Err(e) => {
            r.world_error(map, &e);
            Datapack::new(&r.ns, title)
        }
    };
    Realized {
        world: r.world,
        level,
        pack,
        namespace: r.ns,
        drawn: r.drawn,
        marks: r.marks,
        swaps,
        signs: r.signs,
        moving: r.moving,
        diagnostics: r.diags,
    }
}

/// The node path of every reactive unit (switch or build) whose blocks change at runtime.
fn unit_paths(switches: &Switches<'_>) -> BTreeMap<Path, Unit> {
    let mut out = BTreeMap::new();
    for &i in &switches.blocks {
        out.insert(switches.list[i].inst.path.clone(), Unit::Switch(i));
    }
    for (j, b) in switches.builds.iter().enumerate() {
        out.insert(b.path.clone(), Unit::Build(j));
    }
    out
}

/// The scoreboard objective the load function writes, and the fake player it sets to 1.
pub fn loaded_objective(ns: &str) -> String {
    format!("{ns}.state")
}
pub const LOADED_HOLDER: &str = "#loaded";

/// The tag a player gets once the datapack has placed them at the map's spawn.
pub fn placed_tag(ns: &str) -> String {
    format!("{ns}.placed")
}

fn datapack(ns: &str, title: &str, spawn: BlockPos, yaw: f32) -> Result<Datapack, WorldError> {
    let mut pack = Datapack::new(ns, &format!("{title} (compiled by rmlc)"));
    let mut load = Function::new();
    load.comment("Runs when the world loads and on /reload (#minecraft:load).")
        .comment("Marks the map as loaded; the runtime scripts' setup follows.")
        .cmd(format!(
            "scoreboard objectives add {} dummy",
            loaded_objective(ns)
        ))
        .cmd(format!(
            "scoreboard players set {LOADED_HOLDER} {} 1",
            loaded_objective(ns)
        ));
    let id = ResourceId::new(ns, "load")?;
    pack.add_function(id.clone(), load);
    pack.on_load(id);

    // Placing players. On first join a 26.3 server recomputes the world spawn's height from
    // data that isn't loaded yet, which in our void world puts the player at the bottom of the
    // void. So the datapack places every new player itself, in the same tick: a personal
    // spawn point (used exactly, also for respawns) and a teleport there.
    let tag = placed_tag(ns);
    let place_id = ResourceId::new(ns, "player/place")?;
    let mut place = Function::new();
    place
        .comment("A player the map hasn't placed yet: put them at the map's spawn, and make it")
        .comment("their respawn point (a personal spawn point is used exactly, without a height search).")
        .cmd(format!("spawnpoint @s {} {} {}", spawn.x, spawn.y, spawn.z))
        .cmd(format!(
            "tp @s {}.5 {} {}.5 {} 0",
            spawn.x, spawn.y, spawn.z, yaw
        ))
        .cmd(format!("tag @s add {tag}"));
    pack.add_function(place_id.clone(), place);
    let tick_id = ResourceId::new(ns, "tick")?;
    let mut tick = Function::new();
    tick.comment("Runs every tick (#minecraft:tick). Cheap: one selector over online players.")
        .cmd(format!("execute as @a[tag=!{tag}] run function {place_id}"));
    pack.add_function(tick_id.clone(), tick);
    pack.on_tick(tick_id);
    Ok(pack)
}

/// A registry id set as a property (`biome`), if it is one.
fn prop_id(inst: &Instance, name: &str) -> Option<String> {
    match &inst.prop(name)?.value {
        Value::Id { id, .. } | Value::Text(id) => Some(id.clone()),
        _ => None,
    }
}

impl Realizer<'_> {
    fn world_error(&mut self, inst: &Instance, e: &WorldError) {
        self.diags.push(
            Diagnostic::error(inst.span, format!("can't write this to the world: {e}"))
                .note(format!("at {}", inst.path)),
        );
    }

    fn biome(&mut self, p: &Placed<'_>) {
        let Some(b) = prop_id(p.inst, "biome") else {
            return;
        };
        let id = self.world.biome(&b);
        let (lo, hi) = (p.min, p.max());
        let area = BlockBox::new(
            BlockPos::new(lo.x, lo.y.min(hi.y) - 16, lo.z),
            BlockPos::new(hi.x, hi.y.max(lo.y) + 16, hi.z),
        );
        if let Err(e) = self.world.fill_biome(area, id) {
            self.world_error(p.inst, &e);
        }
    }

    /// What is drawn on the ground before the leaves: placeholder outlines, a village's enclosure, and the
    /// roads in a reactive unit.
    fn ground_work(&mut self, p: &Placed<'_>) {
        match &p.thing {
            Thing::Reserved { name } => self.outline(p, name),
            Thing::Paving(pv) => {
                if self.rec.is_some() && pv.access.is_none() {
                    self.roads(p);
                }
                self.enclosure(p, pv);
            }
            _ => {}
        }
    }

    /// A carpet ring around a placeholder's reserved footprint, on the ground.
    fn outline(&mut self, p: &Placed<'_>, name: &str) {
        let Ok(carpet) = self
            .world
            .block_str(&format!("{}_carpet", marker_colour(name)))
        else {
            return;
        };
        let (lo, hi) = (p.min, p.max());
        let mut ring = Vec::new();
        for x in lo.x..=hi.x {
            for z in [lo.z, hi.z] {
                ring.push((x, z));
            }
        }
        for z in lo.z..=hi.z {
            for x in [lo.x, hi.x] {
                ring.push((x, z));
            }
        }
        for (x, z) in ring {
            let pos = BlockPos::new(x, self.ground.stand_y(x, z), z);
            self.touch(pos);
            let _ = self.world.set_block(pos, carpet);
        }
    }

    // --- reactive units ----------------------------------------------------------------------

    /// The block and block entity at `pos`.
    fn cell(&self, pos: BlockPos) -> Cell {
        Cell {
            state: self.world.block_state(self.world.get_block(pos)).clone(),
            entity: self.world.get_block_entity(pos).cloned(),
        }
    }

    /// Writes a cell back.
    fn put(&mut self, pos: BlockPos, c: &Cell) {
        let id = self.world.block(&c.state);
        let _ = self.world.set_block(pos, id);
        if let Some(be) = &c.entity {
            let _ = self.world.set_block_entity(pos, be.clone());
        }
    }

    /// Before writing at `pos`: while a unit is drawn, remember what was there first.
    fn touch(&mut self, pos: BlockPos) {
        if self.rec.as_ref().is_some_and(|r| !r.contains_key(&pos)) {
            let c = self.cell(pos);
            if let Some(r) = &mut self.rec {
                r.insert(pos, c);
            }
        }
    }

    /// A unit has been drawn in its initial variant: draws every other variant in its place,
    /// keeps the cells, and puts the initial world back.
    fn finish_unit(&mut self, unit: Unit, up: &Placed<'_>) {
        let under = self.rec.take().unwrap_or_default();
        let init: BTreeMap<BlockPos, Cell> = under.keys().map(|&p| (p, self.cell(p))).collect();
        let (switches, builds) = (self.switches, self.builds);
        let (n, initial) = match unit {
            Unit::Switch(i) => {
                let (n, _, init) = switches.unit_shape(i);
                (n, init)
            }
            Unit::Build(_) => match builds.variants.get(&up.path) {
                Some(v) => (v.boxes.len(), v.initial),
                None => (1, 0),
            },
        };
        let mut variants: Vec<Option<BTreeMap<BlockPos, Cell>>> = vec![None; n];
        let mut extra: BTreeMap<BlockPos, Cell> = BTreeMap::new();
        for (v, slot) in variants.iter_mut().enumerate() {
            if v == initial {
                continue;
            }
            if let Unit::Build(_) = unit
                && let Some(vs) = builds.variants.get(&up.path)
                && vs.boxes[v] == vs.boxes[initial]
            {
                continue;
            }
            for (p, c) in &under {
                self.put(*p, c);
            }
            self.rec = Some(BTreeMap::new());
            let (drawn, marks, diags) = (self.drawn.len(), self.marks.clone(), self.diags.len());
            self.variant = true;
            match unit {
                Unit::Switch(i) => {
                    // Variant `v`: the outer case is its lowest digit, then each dimension's
                    // value (a nested switch's case, a nested build's variant).
                    let (_, weights, _) = switches.unit_shape(i);
                    let radix = switches.list[i].cases.len() + 1;
                    let mut cases: BTreeMap<Path, usize> = BTreeMap::new();
                    let mut looks: BTreeMap<Path, usize> = BTreeMap::new();
                    for (d, w) in &weights {
                        let digit = (v / w) % switches.radix(*d);
                        match *d {
                            crate::switches::Dim::Switch(j) => {
                                cases.insert(switches.list[j].inst.path.clone(), digit);
                            }
                            crate::switches::Dim::Build(b) => {
                                looks.insert(switches.nested_builds[b].build.path.clone(), digit);
                            }
                        }
                    }
                    // Case `v % radix`'s children (none for "no case holds").
                    self.attach_looks = looks.clone();
                    if let Some(kids) = switches.list[i].placed.get(v % radix) {
                        for kid in kids {
                            self.draw_combination(kid, &cases, &looks);
                        }
                    }
                    self.attach_looks.clear();
                }
                Unit::Build(_) => {
                    if let Some(vs) = builds.variants.get(&up.path) {
                        self.built_box(up, &vs.boxes[v]);
                    }
                }
            }
            self.variant = false;
            self.drawn.truncate(drawn);
            self.marks = marks;
            if let Unit::Build(_) = unit {
                // The initial run already reported anything wrong with the build.
                self.diags.truncate(diags);
            }
            let under_v = self.rec.take().unwrap_or_default();
            let cells: BTreeMap<BlockPos, Cell> = under
                .keys()
                .chain(under_v.keys())
                .map(|&p| (p, self.cell(p)))
                .collect();
            for (p, c) in &under_v {
                self.put(*p, c);
                if !under.contains_key(p) {
                    extra.entry(*p).or_insert_with(|| c.clone());
                }
            }
            for (p, c) in &init {
                self.put(*p, c);
            }
            *slot = Some(cells);
        }
        let mut base = init;
        for (p, c) in extra {
            base.entry(p).or_insert(c);
        }
        self.units.push((
            unit,
            up.path.clone(),
            up.inst.span,
            initial,
            DrawnCells { base, variants },
        ));
    }

    /// One variant of a unit's subtree: a nested switch in `cases` draws that case (its
    /// placed children in its reserved room), a reactive build in `looks` that variant;
    /// everything else as layout placed it.
    fn draw_combination(
        &mut self,
        q: &Placed<'_>,
        cases: &BTreeMap<Path, usize>,
        looks: &BTreeMap<Path, usize>,
    ) {
        let switches = self.switches;
        let builds = self.builds;
        if q.inst.kind == crate::expand::Kind::Switch
            && q.path == q.inst.path
            && let Some(&k) = cases.get(&q.path)
            && let Some(sw) = switches.list.iter().find(|s| s.inst.path == q.path)
        {
            self.ground_work(q);
            self.leaf(q);
            if let Some(kids) = sw.placed.get(k) {
                for kid in kids {
                    self.draw_combination(kid, cases, looks);
                }
            }
            return;
        }
        self.ground_work(q);
        match (looks.get(&q.path), builds.variants.get(&q.path)) {
            (Some(&v), Some(vs)) if q.thing == Thing::Built => self.built_box(q, &vs.boxes[v]),
            _ => self.leaf(q),
        }
        for c in &q.children {
            self.draw_combination(c, cases, looks);
        }
    }

    /// The swaps of every unit, once everything is drawn: a position something drawn later
    /// covered isn't the unit's any more. Each changed chunk gets a marker entity, which the
    /// runtime finds once the chunk is loaded.
    fn swaps(&mut self) -> Vec<Swap> {
        let names = crate::script::names::Names::new(&self.ns);
        let mut out = Vec::new();
        for (unit, path, span, initial, mut d) in std::mem::take(&mut self.units) {
            let covered: Vec<BlockPos> = d
                .base
                .iter()
                .filter(|(p, c)| self.cell(**p) != **c)
                .map(|(p, _)| *p)
                .collect();
            for p in covered {
                d.base.remove(&p);
                for v in d.variants.iter_mut().flatten() {
                    v.remove(&p);
                }
            }
            let w = &self.world;
            let water_at = |p: BlockPos| {
                crate::version::block_states::holds_water(w.block_state(w.get_block(p)))
            };
            let s = crate::swaps::diff(unit, path, span, initial, &d, &water_at);
            if s.is_empty() {
                continue;
            }
            let tag = names.swap_tag(&crate::script::names::fn_path(&s.path));
            for piece in s.pieces() {
                let mut rng = self.rng.fork_path(s.path.segments()).fork(&piece.name());
                let at = [
                    f64::from(piece.min.x) + 0.5,
                    f64::from(piece.min.y),
                    f64::from(piece.min.z) + 0.5,
                ];
                let m = Entity::new("marker", at, rng.uuid())
                    .tagged(&self.ns)
                    .tagged(&tag)
                    .tagged(&format!("{tag}.{}", piece.name()));
                if let Err(e) = self.world.add_entity(m) {
                    self.diags.push(Diagnostic::error(
                        span,
                        format!("can't place the marker of a reactive change: {e}"),
                    ));
                }
            }
            out.push(s);
        }
        out
    }

    fn leaf(&mut self, p: &Placed<'_>) {
        match &p.thing {
            Thing::Block => self.vanilla_block(p),
            Thing::Built => self.built(p),
            Thing::Entity if self.variant => {}
            Thing::Entity => self.entity(p),
            Thing::Marker { name, lines } => self.marker(p, name, lines),
            Thing::Shell(plan) => self.shell(p, plan),
            Thing::Reserved { .. }
            | Thing::Container
            | Thing::Area
            | Thing::Paving(_)
            | Thing::Zone => {}
        }
    }

    /// The text of the sign at `pos` (placed already): the same on both sides, waxed.
    fn put_sign(&mut self, inst: &Instance, pos: BlockPos, side: SignSide) {
        let be = BlockEntity::Sign {
            front: side.clone(),
            back: side,
            waxed: true,
        };
        self.touch(pos);
        if let Err(e) = self.world.set_block_entity(pos, be) {
            self.world_error(inst, &e);
        }
    }

    /// Sets a block, attaching an empty block entity where the block needs one.
    fn set(&mut self, inst: &Instance, pos: BlockPos, state: &BlockState) {
        self.touch(pos);
        let res = match block_entity_slots(state.id()) {
            Some(0) => self.world.place(
                pos,
                state,
                BlockEntity::Sign {
                    front: SignSide::default(),
                    back: SignSide::default(),
                    waxed: true,
                },
            ),
            Some(_) => self.world.place(pos, state, BlockEntity::container([])),
            None if crate::version::chunk::plain_block_entity(state.id()).is_some() => {
                self.world.place(pos, state, BlockEntity::Plain)
            }
            None => {
                let id = self.world.block(state);
                self.world.set_block(pos, id)
            }
        };
        if let Err(e) = res {
            self.world_error(inst, &e);
        }
    }

    fn vanilla_block(&mut self, p: &Placed<'_>) {
        let Kind::Vanilla { id, .. } = &p.inst.kind else {
            return;
        };
        self.supports(p);
        let state = match BlockState::parse(id) {
            Ok(s) => rotate(&s, p.turn),
            Err(e) => {
                self.diags.push(Diagnostic::error(p.inst.span, e));
                return;
            }
        };
        let state = moving::attached(state, |[x, y, z]| {
            let b = self.world.get_block(p.min.offset(x, y, z));
            crate::version::families::is_full_cube(self.world.block_state(b).id())
        });
        // `powered`, `open` (as the initial state gives it, when it follows the state).
        let state = match moving::moving(state.id()) {
            Some(m) => {
                let on = p.inst.attr(m.field).map(|a| self.initial.value(&a.value))
                    == Some(crate::expand::Value::Bool(true));
                let state = state.with(m.property, if on { "true" } else { "false" });
                self.moving.insert(p.path.clone(), state.clone());
                state
            }
            None => state,
        };
        // Items of elements that come and go or change with the state carry their source
        // (docs/SCRIPT.md, "Containers"); the rest stack as usual.
        let tracked: Vec<Path> = crate::script::sinks::container_plan(self.initial, p.inst)
            .map(|plan| plan.elems.into_iter().map(|e| e.path).collect())
            .unwrap_or_default();
        let items: Vec<ItemStack> = self
            .initial
            .children(p.inst)
            .into_iter()
            .filter_map(|c| {
                let mut s = self.item_stack(c)?;
                if tracked.contains(&c.path) {
                    s.source = Some(crate::script::sinks::source_of(&c.path));
                }
                Some(s)
            })
            .collect();
        for (i, part) in moving::parts(&state).iter().enumerate() {
            self.set(p.inst, p.min.offset(0, i as i32, 0), part);
        }
        let mut kind = DrawnKind::Block;
        match block_entity_slots(state.id()) {
            Some(slots) if slots > 0 => {
                kind = DrawnKind::Chest;
                if items.len() > usize::from(slots) {
                    self.diags.push(Diagnostic::error(
                        p.inst.span,
                        format!(
                            "{} items don't fit in a `{id}`: it has {slots} slots",
                            items.len()
                        ),
                    ));
                }
                let mut be = BlockEntity::container(items.into_iter().take(usize::from(slots)));
                // `locked` (as the initial state gives it, when it follows the state).
                if let BlockEntity::Container { locked, .. } = &mut be {
                    *locked = p.inst.attr("locked").map(|a| self.initial.value(&a.value))
                        == Some(crate::expand::Value::Bool(true));
                }
                if let Err(e) = self.world.set_block_entity(p.min, be) {
                    self.world_error(p.inst, &e);
                }
            }
            _ if !items.is_empty() => self.diags.push(Diagnostic::warning(
                p.inst.span,
                format!(
                    "a `{id}` can't hold items; the {} item(s) inside it are left out",
                    items.len()
                ),
            )),
            _ => {}
        }
        self.drawn.push(Drawn {
            path: p.path.clone(),
            kind,
            pos: p.min,
            id: state.id().to_string(),
            state: state.to_string(),
            line: None,
        });
    }

    /// An item child of a container or an entity: a vanilla item, or an item component (its
    /// root item with the component's `count`, tagged with its name; see `crate::items`).
    fn item_stack(&self, inst: &Instance) -> Option<ItemStack> {
        crate::items::stack(self.initial, inst)
    }

    /// What holds up a late element where the ground is lower, or under water
    /// ([`crate::build::Support`]).
    fn supports(&mut self, p: &Placed<'_>) {
        let builds = self.builds;
        for s in builds.supports.get(&p.path).into_iter().flatten() {
            let water = self.ground.water_y(s.top.x, s.top.z);
            let wet = crate::version::block_states::can_hold_water(&s.block)
                .then(|| s.block.clone().with("waterlogged", "true"));
            for y in s.bottom.max(s.top.y - crate::layout::ground::FOOTING_DEPTH)..s.top.y {
                let state = match &wet {
                    Some(b) if water.is_some_and(|w| y <= w) => b,
                    _ => &s.block,
                };
                self.set(p.inst, BlockPos::new(s.top.x, y, s.top.z), state);
            }
        }
    }

    fn built(&mut self, p: &Placed<'_>) {
        let builds = self.builds;
        if let Some(bx) = builds.boxes.get(&p.path) {
            self.built_box(p, bx);
        }
    }

    /// A build's blocks (one variant of them), placed and turned as layout put the build.
    fn built_box(&mut self, p: &Placed<'_>, bx: &crate::expand::interp::BuildBox) {
        // The reserved extent (all reactive variants) is the footprint layout placed.
        let Some(frame) = self.builds.frame(&p.path, p.min, p.turn) else {
            return;
        };
        // (In every variant: they are the same in all.)
        self.supports(p);
        let at = |pos: (i32, i32, i32)| frame.world(pos);
        let mut top: Option<(BlockPos, BlockState)> = None;
        let clear = self.clear.get(&p.path).cloned().unwrap_or_default();
        for (&pos, b) in &bx.blocks {
            match BlockState::parse(&b.block) {
                Ok(state) => {
                    let state = frame.state(&state);
                    let mut w = at(pos);
                    // `box.pave`: the ground's own top block, wherever the ground is.
                    if bx.paves.contains(&pos) {
                        if self.ground.water_y(w.x, w.z).is_some() {
                            continue;
                        }
                        w.y = self.ground.surface_y(w.x, w.z);
                    }
                    // Overhead (a beam, a lintel), the build gives way to what stands in it.
                    if pos.1 >= 2
                        && clear.iter().any(|(a, c)| {
                            (a.x..=c.x).contains(&w.x)
                                && (a.y..=c.y).contains(&w.y)
                                && (a.z..=c.z).contains(&w.z)
                        })
                    {
                        continue;
                    }
                    self.set(p.inst, w, &state);
                    if top.as_ref().is_none_or(|(t, _)| w.y > t.y) {
                        top = Some((w, state));
                    }
                }
                Err(e) => self.diags.push(Diagnostic::error(b.span, e)),
            }
        }
        // `box.footing`: down to the ground (at most a few dozen blocks).
        for (&(x, z), (y, block)) in &bx.footings {
            let Ok(state) = BlockState::parse(block) else {
                continue;
            };
            let state = frame.state(&state);
            let top = at((x, *y, z));
            // Down to the ground itself (through water, to its bed).
            let surface = self.ground.surface_y(top.x, top.z);
            crate::layout::ground::fill_footing(top.y, surface, |yy| {
                self.set(p.inst, BlockPos::new(top.x, yy, top.z), &state)
            });
        }
        for (name, &pos) in &bx.marks {
            self.marks.insert((p.path.clone(), name.clone()), at(pos));
        }
        for (&pos, lines) in &bx.signs {
            self.put_sign(p.inst, at(pos), SignSide::rich_lines(lines));
        }
        if let Some((pos, state)) = top {
            self.drawn.push(Drawn {
                path: p.path.clone(),
                kind: DrawnKind::Built,
                pos,
                id: state.id().to_string(),
                state: state.to_string(),
                line: None,
            });
        }
    }

    /// A structure's own frame: its `size` footprint (unturned) turned and placed as layout
    /// placed `p`, local y 0 at `stand`.
    fn local_frame(p: &Placed<'_>, size: (i32, i32), stand: i32) -> Frame {
        Frame::new(BlockPos::new(p.min.x, stand, p.min.z), p.turn, size)
    }

    /// Blocks drawn in a structure's own frame, turned and placed like `build` output.
    fn draw_local(&mut self, p: &Placed<'_>, frame: &Frame, blocks: &crate::structure::Blocks) {
        for (&pos, b) in &blocks.map {
            match BlockState::parse(b) {
                Ok(state) => self.set(p.inst, frame.world(pos), &frame.state(&state)),
                Err(e) => self.diags.push(Diagnostic::error(p.inst.span, e)),
            }
        }
    }

    /// The ground's stand level at a local column of a structure's frame, relative to its y 0.
    fn local_ground(&self, frame: Frame) -> impl Fn(i32, i32) -> i32 + '_ {
        let ground = self.ground;
        move |x, z| {
            let (wx, wz) = frame.column(x, z);
            ground.stand_y(wx, wz) - frame.min.y
        }
    }

    /// The ground's top solid block (under water, the bed) at a local column of a structure's
    /// frame, relative to its y 0.
    fn local_surface(&self, frame: Frame) -> impl Fn(i32, i32) -> i32 + '_ {
        let ground = self.ground;
        move |x, z| {
            let (wx, wz) = frame.column(x, z);
            ground.surface_y(wx, wz) - frame.min.y
        }
    }

    /// A building's shell (`structure::shell`), over the real ground, each attachment in its
    /// look: the one a switch's unit is drawing ([`Realizer::attach_looks`]), else its initial
    /// one. A reactive attachment outside every switch is a unit of its own
    /// ([`Realizer::attachment_units`]).
    fn shell(&mut self, p: &Placed<'_>, plan: &crate::structure::plan::Plan) {
        use crate::structure::plan::Attached;
        let style = crate::structure::style_of(p.inst, &|v| self.initial.value(v));
        let stand = p.min.y + 1;
        let frame = Self::local_frame(p, plan.size, stand);
        let key = self.rng.fork_path(p.path.segments());
        if p.path.is_late() {
            self.clear_inside(p, &frame, plan);
        }
        let chosen = self.attach_looks.clone();
        let pick = |a: &Attached| chosen.get(&a.path).copied();
        let attached: Vec<&Attached> = plan
            .bodies()
            .into_iter()
            .flat_map(|b| &b.attached)
            .collect();
        let (drawn, looks) = {
            let g = self.local_ground(frame);
            let s = self.local_surface(frame);
            let drawn = crate::structure::shell::draw_looks(plan, &style, (&g, &s), &key, &pick);
            // Each reactive attachment that is a unit of its own: the shell drawn again in
            // each of its other looks, every other attachment in its initial one.
            let mut looks = Vec::new();
            if !self.variant && self.rec.is_none() {
                for a in &attached {
                    let (Some(vs), Some(j)) = (
                        &a.looks,
                        self.switches.builds.iter().position(|b| b.path == a.path),
                    ) else {
                        continue;
                    };
                    let each: Vec<Option<crate::structure::shell::Drawn>> = (0..vs.boxes.len())
                        .map(|v| {
                            (v != vs.initial && vs.boxes[v] != a.bx).then(|| {
                                crate::structure::shell::draw_looks(
                                    plan,
                                    &style,
                                    (&g, &s),
                                    &key,
                                    &|b: &Attached| {
                                        if b.path == a.path { Some(v) } else { pick(b) }
                                    },
                                )
                            })
                        })
                        .collect();
                    looks.push((j, vs.initial, each));
                }
            }
            (drawn, looks)
        };
        // An attachment's blocks that aren't real blocks are reported where its build placed
        // them (then left out), not at the building.
        let mut bad: BTreeSet<crate::structure::Pos> = BTreeSet::new();
        for a in &attached {
            let bx = a.look(pick(a));
            let mut said = BTreeSet::new();
            for (pos, b) in &bx.blocks {
                if let Err(e) = BlockState::parse(&b.block) {
                    if !self.variant && said.insert(b.block.clone()) {
                        self.diags.push(Diagnostic::error(b.span, e));
                    }
                    bad.insert(*pos);
                }
            }
            for (&(x, z), (top, block)) in &bx.footings {
                if BlockState::parse(block).is_err() {
                    bad.extend(
                        (top - crate::layout::ground::FOOTING_DEPTH..*top).map(|y| (x, y, z)),
                    );
                }
            }
        }
        // Where the attachment units' looks differ from the initial shell, and what was there
        // before the shell (where a look has nothing, the ground shows).
        let cells = attachment_cells(&drawn, &looks, &bad);
        let before: BTreeMap<crate::structure::Pos, Cell> = cells
            .iter()
            .flat_map(|per| per.iter().flatten().flatten())
            .map(|&q| (q, self.cell(frame.world(q))))
            .collect();
        let mut blocks = drawn.blocks.clone();
        blocks.map.retain(|p, _| !bad.contains(p));
        self.draw_local(p, &frame, &blocks);
        // Each attachment: its `box.pave` on the ground, its marks, its `Drawn` record.
        for (a, (path, cells)) in attached.iter().zip(&drawn.attached) {
            debug_assert_eq!(&a.path, path);
            let bx = a.look(pick(a));
            for &pos in &bx.paves {
                let Some(b) = bx.blocks.get(&pos) else {
                    continue;
                };
                let Ok(state) = BlockState::parse(&b.block) else {
                    continue;
                };
                let mut w = frame.world(pos);
                if self.ground.water_y(w.x, w.z).is_some() {
                    continue;
                }
                w.y = self.ground.surface_y(w.x, w.z);
                // Not into the shell's own blocks (its foundation, its steps).
                if drawn.blocks.get((pos.0, w.y - stand, pos.2)).is_some() {
                    continue;
                }
                self.set(p.inst, w, &frame.state(&state));
            }
            for (name, &pos) in &bx.marks {
                self.marks
                    .insert((a.path.clone(), name.clone()), frame.world(pos));
            }
            let top = cells
                .iter()
                .filter(|c| !bad.contains(c))
                .max_by_key(|&&(x, y, z)| (y, x, z));
            if let Some(&c) = top {
                let pos = frame.world(c);
                let state = self.world.block_state(self.world.get_block(pos)).clone();
                self.drawn.push(Drawn {
                    path: a.path.clone(),
                    kind: DrawnKind::Built,
                    pos,
                    id: state.id().to_string(),
                    state: state.to_string(),
                    line: None,
                });
            }
        }
        self.attachment_units(p, frame, &looks, &cells, &before);
        let own_sign = plan
            .sign
            .as_ref()
            .map(|t| crate::structure::shell::sign_lines_rich(t));
        for (local, lines) in &drawn.signs {
            let pos = frame.world(*local);
            if !self.variant && own_sign.as_ref() == Some(lines) {
                self.signs.entry(p.inst.path.clone()).or_insert(pos);
            }
            self.put_sign(p.inst, pos, SignSide::rich_lines(lines));
        }
        let top = drawn.blocks.bounds().map_or(p.min, |(_, hi)| {
            BlockPos::new(p.min.x, stand + hi.1, p.min.z)
        });
        self.drawn.push(Drawn {
            path: p.path.clone(),
            kind: DrawnKind::Shell,
            pos: top,
            id: "minecraft:building".into(),
            state: format!("building {}x{}", plan.body.w(), plan.body.d()),
            line: None,
        });
    }

    /// A late building isn't dug in: the ground stays as it is round it, but inside its walls
    /// nothing of it stands above the floor.
    fn clear_inside(&mut self, p: &Placed<'_>, frame: &Frame, plan: &crate::structure::plan::Plan) {
        let Ok(air) = BlockState::parse("air") else {
            return;
        };
        for b in plan.bodies() {
            for (x, z) in b.body.cells().filter(|&(x, z)| b.in_body(x, z)) {
                let (wx, wz) = frame.column(x, z);
                let top = self.ground.surface_y(wx, wz);
                let water = self.ground.water_y(wx, wz).unwrap_or(top);
                for y in frame.min.y..=top.max(water) {
                    self.set(p.inst, BlockPos::new(wx, y, wz), &air);
                }
            }
        }
    }

    /// The units of a shell's reactive attachments outside every switch (docs/STRUCTURES.md,
    /// "Attachments"): for each, in each look that differs, the cells `cells` found, drawn
    /// into the world, kept, and put back ([`crate::swaps::Drawn`]). `looks` holds each unit's
    /// index in [`Switches::builds`], its initial look and the shell drawn in each look;
    /// `before` what was there before the shell.
    #[allow(clippy::type_complexity)]
    fn attachment_units(
        &mut self,
        p: &Placed<'_>,
        frame: Frame,
        looks: &[(usize, usize, Vec<Option<crate::structure::shell::Drawn>>)],
        cells: &[Vec<Option<BTreeSet<crate::structure::Pos>>>],
        before: &BTreeMap<crate::structure::Pos, Cell>,
    ) {
        for ((j, initial, each), per) in looks.iter().zip(cells) {
            let all: BTreeSet<crate::structure::Pos> =
                per.iter().flatten().flatten().copied().collect();
            if all.is_empty() {
                continue;
            }
            let base: BTreeMap<BlockPos, Cell> = all
                .iter()
                .map(|&q| {
                    let w = frame.world(q);
                    (w, self.cell(w))
                })
                .collect();
            let mut variants: Vec<Option<BTreeMap<BlockPos, Cell>>> = vec![None; each.len()];
            for (v, (look, mine)) in each.iter().zip(per).enumerate() {
                let (Some(look), Some(mine)) = (look, mine) else {
                    continue;
                };
                self.variant = true;
                for &q in mine {
                    let w = frame.world(q);
                    match look.blocks.get(q).map(BlockState::parse) {
                        Some(Ok(state)) => self.set(p.inst, w, &frame.state(&state)),
                        Some(Err(_)) => {}
                        None => {
                            if let Some(c) = before.get(&q) {
                                self.put(w, c);
                            }
                        }
                    }
                }
                for (local, lines) in &look.signs {
                    if mine.contains(local) {
                        self.put_sign(p.inst, frame.world(*local), SignSide::rich_lines(lines));
                    }
                }
                self.variant = false;
                variants[v] = Some(
                    mine.iter()
                        .map(|&q| {
                            let w = frame.world(q);
                            (w, self.cell(w))
                        })
                        .collect(),
                );
                for (w, c) in &base {
                    self.put(*w, c);
                }
            }
            let b = &self.switches.builds[*j];
            self.units.push((
                Unit::Build(*j),
                b.path.clone(),
                b.inst.span,
                *initial,
                DrawnCells { base, variants },
            ));
        }
    }

    /// The roads of an element in a reactive unit, as their design's build drew them.
    fn roads(&mut self, p: &Placed<'_>) {
        let builds = self.builds;
        for (pos, state) in builds.roads.get(&p.inst.path).into_iter().flatten() {
            self.set(p.inst, *pos, state);
        }
    }

    /// What rings a village, on the ground as it is.
    fn enclosure(&mut self, p: &Placed<'_>, pv: &crate::structure::paving::Paving) {
        let style = crate::structure::style_of(p.inst, &|v| self.initial.value(v));
        let frame = Self::local_frame(p, pv.size, p.min.y + 1);
        let key = self.rng.fork_path(p.path.segments());
        let blocks = {
            let g = self.local_ground(frame);
            crate::structure::paving::draw_ring(pv, &style, &g, &key)
        };
        self.draw_local(p, &frame, &blocks);
    }

    fn entity(&mut self, p: &Placed<'_>) {
        let mut r = self.rng.fork_path(p.path.segments());
        let Some(mut e) = make_entity(
            self.initial,
            p.inst,
            p.min,
            p.turn,
            r.uuid(),
            &self.ns,
            &mut self.diags,
        ) else {
            return;
        };
        let lift = self.stand_lift(p.min);
        if lift != 0.0 {
            e.pos[1] += lift;
            self.lifts.insert(p.path.clone(), lift);
        }
        // Tags the scripts find it by: the reactive `{% if %}`s it is in, a click tag.
        if let Some(tags) = self.entity_tags.get(&p.path) {
            e.tags.extend(tags.iter().cloned());
        }
        if let Some(rider) = self.riders.get(&p.path) {
            e.passengers.push(rider.clone());
        }
        let id = e.id.clone();
        if let Err(err) = self.world.add_entity(e) {
            self.world_error(p.inst, &err);
        }
        self.drawn.push(Drawn {
            path: p.path.clone(),
            kind: DrawnKind::Entity,
            pos: p.min,
            state: id.clone(),
            id,
            line: None,
        });
    }

    /// How far an entity whose feet are in the block `at` moves to stand on what is there: up
    /// onto a low block in its own cell, or down onto one under an empty cell (a villager `at`
    /// a bed's mark stands on the bed, 9/16 up, not on the air above it). 0 otherwise.
    fn stand_lift(&self, at: BlockPos) -> f64 {
        let state = |p: BlockPos| self.world.block_state(self.world.get_block(p)).clone();
        let here = state(at);
        if let Some(h) = crate::version::block_states::stand_height(&here) {
            return h;
        }
        if !here.is_air() {
            return 0.0;
        }
        crate::version::block_states::stand_height(&state(at.offset(0, -1, 0)))
            .map_or(0.0, |h| h - 1.0)
    }

    /// A click box over an element with `use`/`talk` handlers (see `crate::script`), if the
    /// element is in the initial world.
    fn interaction(&mut self, i: &Interaction) {
        if !i.initial {
            return;
        }
        let mut r = self.rng.fork_path(i.path.segments()).fork("interaction");
        let mut e = i.entity(&self.ns, r.uuid());
        if let Some(lift) = self.lifts.get(&i.path) {
            e.pos[1] += lift;
        }
        if let Err(err) = self.world.add_entity(e) {
            self.diags.push(Diagnostic::error(
                self.root_span,
                format!("can't place the click box of {}: {err}", i.path),
            ));
        }
    }

    fn marker(&mut self, p: &Placed<'_>, name: &str, text: &[String]) {
        let colour = marker_colour(name);
        let wool = BlockState::new(&format!("{colour}_wool"));
        self.set(p.inst, p.min, &wool);
        let lines = sign_lines(name, text);
        let side = SignSide::lines(&lines);
        let sign_pos = p.min.offset(0, 1, 0);
        let sign = rotate(&BlockState::new("oak_sign"), p.turn);
        self.touch(sign_pos);
        let res = self.world.place(
            sign_pos,
            &sign,
            BlockEntity::Sign {
                front: side.clone(),
                back: side,
                waxed: true,
            },
        );
        if let Err(e) = res {
            self.world_error(p.inst, &e);
        }
        self.drawn.push(Drawn {
            path: p.path.clone(),
            kind: DrawnKind::Marker,
            pos: sign_pos,
            id: "minecraft:oak_sign".into(),
            state: sign.to_string(),
            line: lines.first().cloned(),
        });
    }
}

/// The entity an entity element is, standing in the block `min` turned by `turn`: its name,
/// `ai`, `silent`, worn and held items (children with `slot="mainhand"`...) and a trader's
/// offers (`<trade>` children). Tagged with the namespace. Used for the initial world and for
/// entities the runtime summons (`crate::script`, reactive `{% if %}`s), so both are alike.
/// `None` if `inst` isn't a vanilla entity.
pub fn make_entity(
    initial: &Initial,
    inst: &Instance,
    min: BlockPos,
    turn: crate::world::Turn,
    uuid: u128,
    ns: &str,
    diags: &mut Vec<Diagnostic>,
) -> Option<Entity> {
    if inst.kind == Kind::Native("pickup".into()) {
        return pickup_entity(initial, inst, min, uuid, ns);
    }
    let Kind::Vanilla { id, .. } = &inst.kind else {
        return None;
    };
    let attr = |n: &str| inst.attr(n).map(|a| initial.value(&a.value));
    let pos = [
        f64::from(min.x) + 0.5,
        f64::from(min.y),
        f64::from(min.z) + 0.5,
    ];
    let mut e = Entity::new(id, pos, uuid)
        .tagged(ns)
        .tagged(&crate::script::names::entity_tag(ns, &inst.path));
    e.yaw = turn.yaw();
    if let Some(name) = attr("name").and_then(|v| v.rich()) {
        e = e.named_rich(name);
    }
    let flag = |n: &str| matches!(attr(n), Some(Value::Bool(true)));
    // Only what is written (docs/SCRIPT.md, "Entities"; user, 2026-11-29): `ai={false}` stands
    // still, `invulnerable` can't be hurt. A handler changes neither (the compiler warns about
    // an NPC without both written).
    e.no_ai = matches!(attr("ai"), Some(Value::Bool(false)));
    e.invulnerable = flag("invulnerable");
    // A dormant mob waits without AI, unhurt, until a script wakes it (`wake()`).
    if flag("dormant") {
        e.no_ai = true;
        e.invulnerable = true;
    }
    if flag("silent") {
        e.silent = true;
    }
    e.persistent = true;
    for c in initial.children(inst) {
        if c.kind == Kind::Native("trade".into()) {
            if let Some(o) = offer(initial, c, diags) {
                e.offers.push(o);
            }
            continue;
        }
        // Worn and held items: children with `slot="mainhand"` and the like.
        let Some(slot) = c.slot_in(inst) else {
            continue;
        };
        if !EQUIPMENT_SLOTS.contains(&slot) {
            continue;
        }
        if let Some(stack) = slot_stack(initial, c) {
            e.equipment.push((slot.to_string(), stack));
        }
    }
    mob_traits(&mut e, inst, &attr, ns, diags);
    if !e.offers.is_empty() && e.id == "minecraft:villager" {
        e.villager = Some(villager_look(inst, &attr, diags));
    }
    if e.id == TEXT_DISPLAY {
        e.text = Some(text_look(&attr));
        // A display's size is its transformation's, not a living entity's attribute.
        e.mob.scale = None;
        // Standing on its own, its text starts about at eye height (a rider is where its
        // vehicle puts it).
        e.pos[1] += TEXT_LIFT;
    }
    // Entities among its children ride it (docs/SCRIPT.md, "Riders").
    for c in riders(initial, inst) {
        if let Some(mut r) = make_entity(initial, c, min, turn, 0, ns, diags) {
            // The checker says so of a vanilla tag; this catches a component's use.
            if r.id != TEXT_DISPLAY {
                diags.push(
                    Diagnostic::error(c.span, format!("not yet: `<{}>` riding an entity", c.tag))
                        .note("an entity among an entity's children rides it; only a `<text_display>` can yet"),
                );
                continue;
            }
            r.tags.push(rider_tag(ns));
            e.passengers.push(r);
        }
    }
    Some(e)
}

/// The id of a text display entity (`<text_display>`).
pub const TEXT_DISPLAY: &str = "minecraft:text_display";

/// How high above the floor of its block a text display standing on its own is: the bottom of
/// its text (the text goes up from there [UNVERIFIED in game]), a little under a player's eyes.
const TEXT_LIFT: f64 = 1.5;

/// Whether `inst` is a vanilla entity element.
pub fn is_entity_elem(inst: &Instance) -> bool {
    matches!(
        inst.kind,
        Kind::Vanilla {
            registry: crate::syntax::ast::Registry::Entity,
            ..
        }
    )
}

/// The entity elements riding entity element `inst` in the initial world: its entity
/// children, and the entities that uses of components among them are.
pub fn riders<'t>(initial: &Initial, inst: &'t Instance) -> Vec<&'t Instance> {
    let mut out = Vec::new();
    for c in initial.children(inst) {
        if is_entity_elem(c) {
            out.push(c);
        } else if matches!(c.kind, Kind::Component { .. }) {
            out.extend(riders(initial, c));
        }
    }
    out
}

/// The tag on an entity written riding another (an entity element's entity child): the
/// runtime removes it with its vehicle when it removes that (a reactive `{% if %}`, a spawner's
/// sweep); a vehicle that dies leaves it standing (docs/SCRIPT.md, "Riders").
pub fn rider_tag(ns: &str) -> String {
    format!("{ns}.rider")
}

/// What a `<text_display>` shows: its text-display params (prelude `vanilla entity`).
fn text_look(attr: &dyn Fn(&str) -> Option<Value>) -> crate::world::TextLook {
    let flag = |n: &str, d: bool| match attr(n) {
        Some(Value::Bool(b)) => b,
        _ => d,
    };
    let billboard = match attr("billboard") {
        Some(Value::Enum { variant, .. }) => variant,
        _ => "center".to_string(),
    };
    let scale = match attr("scale") {
        Some(Value::Real(x)) => Some(f64::from(x.0) / 100.0),
        Some(Value::Int(n)) => Some(f64::from(n)),
        _ => None,
    }
    .filter(|s| *s > 0.0 && *s != 1.0);
    crate::world::TextLook {
        text: attr("text").and_then(|v| v.rich()).unwrap_or_default(),
        billboard,
        background: flag("background", true),
        see_through: flag("see_through", false),
        shown: flag("shown", true),
        scale,
    }
}

/// The stack a child filling an equipment slot gives: an item, or the first item in a
/// `<group slot="...">` (how a reactive `{% if %}` chooses equipment:
/// `<group slot="mainhand">{% if alarm %}<iron_sword/>{% else %}<stick/>{% endif %}</group>`).
fn slot_stack(initial: &Initial, c: &Instance) -> Option<ItemStack> {
    if c.kind == Kind::Native("group".into()) {
        return initial
            .children(c)
            .into_iter()
            .find_map(|g| slot_stack(initial, g));
    }
    crate::items::stack(initial, c)
}

/// How high above its block's floor a pickup's item floats (a dropped item hovers about as
/// much).
const PICKUP_LIFT: f64 = 0.25;

/// The items a `<pickup>` gives (its item children's stacks), in order.
pub fn pickup_items<'i>(initial: &Initial, inst: &'i Instance) -> Vec<(&'i Instance, ItemStack)> {
    initial
        .children(inst)
        .into_iter()
        .filter_map(|c| crate::items::stack(initial, c).map(|s| (c, s)))
        .collect()
}

/// A `<pickup>`: an `item_display` showing its first item (or the `look` block's item) lying
/// on the ground in the block `min`. A player takes it by right-clicking it: the script
/// compiler puts a click box over it (docs/SCRIPT.md, "Pickups").
fn pickup_entity(
    initial: &Initial,
    inst: &Instance,
    min: BlockPos,
    uuid: u128,
    ns: &str,
) -> Option<Entity> {
    use crate::version::registries::RegistryKind;
    let shown = match inst.attr("look").map(|a| initial.value(&a.value)) {
        // A block shown by its item (a block without one shows the pickup's item).
        Some(Value::Id { id, .. })
            if RegistryKind::Item.contains(RegistryKind::Block.base_id(&id)) =>
        {
            ItemStack::new(RegistryKind::Block.base_id(&id), 1)
        }
        _ => {
            let (_, mut s) = pickup_items(initial, inst).into_iter().next()?;
            s.count = 1;
            s
        }
    };
    let pos = [
        f64::from(min.x) + 0.5,
        f64::from(min.y) + PICKUP_LIFT,
        f64::from(min.z) + 0.5,
    ];
    let mut e = Entity::new("item_display", pos, uuid).tagged(ns);
    e.display = Some(shown);
    e.persistent = true;
    Some(e)
}

/// The tag on an entity whose element needs setting up by the runtime when it first appears
/// (`speed` is a change of the mob's own speed, made with `/attribute`).
pub fn init_tag(ns: &str) -> String {
    format!("{ns}.init")
}

/// The loot table a mob with `<drop>`s drops instead of its own: one the datapack doesn't have,
/// so nothing (the game gives a missing loot table as the empty one, without a warning [JAR
/// `ReloadableServerRegistries.Holder.getLootTable`]). The drops are made by the runtime.
pub fn no_loot(ns: &str) -> String {
    format!("{ns}:no_loot")
}

/// Health, size, knockback, effects, pose and look of an entity element (prelude `vanilla
/// entity` params).
fn mob_traits(
    e: &mut Entity,
    inst: &Instance,
    attr: &dyn Fn(&str) -> Option<Value>,
    ns: &str,
    diags: &mut Vec<Diagnostic>,
) {
    let real = |v: Option<Value>| match v {
        Some(Value::Real(x)) => Some(f64::from(x.0) / 100.0),
        Some(Value::Int(n)) => Some(f64::from(n)),
        _ => None,
    };
    if let Some(Value::Int(h)) = attr("max_health")
        && h > 0
    {
        e.mob.max_health = Some(h as f32);
    }
    e.mob.scale = real(attr("scale")).filter(|s| *s > 0.0);
    e.mob.knockback_resistance = real(attr("knockback_resistance")).map(|k| k.clamp(0.0, 1.0));
    if let Some(Value::List(fx)) = attr("effects") {
        for v in fx {
            if let Some(m) = mob_effect(&v) {
                e.mob.effects.push(m);
            }
        }
    }
    e.mob.sitting = matches!(attr("sitting"), Some(Value::Bool(true)));
    e.mob.baby = matches!(attr("baby"), Some(Value::Bool(true)));
    if let Some(Value::Text(v) | Value::Id { id: v, .. }) = attr("variant") {
        e.mob.variant = Some(v);
    }
    // A `<drop>` among its children (in any case of a reactive `{% if %}`: drops are decided
    // at the death).
    fn has_drop(n: &Instance) -> bool {
        n.children.iter().any(|c| match &c.kind {
            Kind::Native(k) => k == "drop",
            Kind::Switch | Kind::Case { .. } => has_drop(c),
            _ => false,
        })
    }
    if has_drop(inst) {
        e.mob.death_loot = Some(no_loot(ns));
    }
    if real(attr("speed")).is_some() {
        e.tags.push(init_tag(ns));
    }
    if matches!(attr("burns_in_daylight"), Some(Value::Bool(false)))
        && !e.equipment.iter().any(|(s, _)| s == "head")
    {
        diags.push(
            Diagnostic::warning(
                inst.span,
                "not yet: `burns_in_daylight={false}` on a mob with nothing on its head",
            )
            .note("anything worn on the head keeps an undead mob from burning; give it a `slot=\"head\"` item"),
        );
    }
}

/// An `effect(...)` value as a mob effect (`level` 0 is the game's level I).
pub fn mob_effect(v: &Value) -> Option<crate::world::MobEffect> {
    let Value::Native { func, args } = v else {
        return None;
    };
    if func != "effect" {
        return None;
    }
    let arg = |n: &str| args.iter().find(|(k, _)| k == n).map(|(_, v)| v);
    let id = match arg("id")? {
        Value::Id { id, .. } | Value::Text(id) => crate::world::block::namespaced(id),
        _ => return None,
    };
    let amplifier = match arg("level") {
        Some(Value::Int(n)) => *n,
        _ => 0,
    };
    let ticks = match arg("duration") {
        Some(Value::Duration(t)) => Some(i32::try_from(*t).unwrap_or(i32::MAX)),
        _ => None,
    };
    let hidden = matches!(arg("hidden"), Some(Value::Bool(true)));
    Some(crate::world::MobEffect {
        id,
        amplifier,
        ticks,
        hidden,
    })
}

/// One `<trade>`: its `cost`, `cost2` and `result` items (slot children; expansion places the
/// attribute form as them).
fn offer(initial: &Initial, trade: &Instance, diags: &mut Vec<Diagnostic>) -> Option<Offer> {
    let mut cost = Vec::new();
    let mut cost2 = None;
    let mut result = None;
    for c in initial.children(trade) {
        let Some(stack) = crate::items::stack(initial, c) else {
            continue;
        };
        match c.slot_in(trade) {
            Some("cost") => cost.push(stack),
            Some("cost2") => cost2 = Some(stack),
            Some("result") => result = Some(stack),
            _ => {}
        }
    }
    match (cost.into_iter().next(), result) {
        (Some(cost), Some(result)) => Some(Offer {
            cost,
            cost2,
            result,
        }),
        _ => {
            diags.push(Diagnostic::warning(
                trade.span,
                "this `<trade>` needs a `cost` and a `result` item (`<trade cost={<emerald/>} result={<bread/>}/>`); it is left out",
            ));
            None
        }
    }
}

/// A trading villager's type and profession: its `profession` (a 26.3 profession id), its
/// type from its `biome` property where that names a villager type, else `plains`.
fn villager_look(
    inst: &Instance,
    attr: &dyn Fn(&str) -> Option<Value>,
    diags: &mut Vec<Diagnostic>,
) -> VillagerLook {
    use crate::version::chunk::{VILLAGER_PROFESSIONS, VILLAGER_TYPES};
    let profession = match attr("profession") {
        Some(Value::Enum { variant: p, .. }) if VILLAGER_PROFESSIONS.contains(&p.as_str()) => p,
        Some(Value::Enum { variant: p, .. }) => {
            diags.push(
                Diagnostic::warning(
                    inst.span,
                    format!("`{p}` isn't a villager profession; this villager has none"),
                )
                .note(format!("professions: {}", VILLAGER_PROFESSIONS.join(", "))),
            );
            "none".into()
        }
        _ => "none".into(),
    };
    let kind = match prop_id(inst, "biome") {
        Some(b) if VILLAGER_TYPES.contains(&b.as_str()) => b,
        _ => "plains".into(),
    };
    VillagerLook { kind, profession }
}

/// A marker's sign: the component name in angle brackets, then its text, wrapped by the
/// sign's pixel width as every sign is ([`crate::structure::shell::wrap_sign`]), at most
/// [`SIGN_LINES`](crate::structure::shell::SIGN_LINES) lines.
pub fn sign_lines(name: &str, text: &[String]) -> Vec<String> {
    use crate::structure::shell::{SIGN_LINES, wrap_sign};
    let mut lines = wrap_sign(&format!("<{name}>"));
    for t in text {
        lines.extend(wrap_sign(t));
    }
    lines.truncate(SIGN_LINES);
    lines
}

/// Where each attachment unit's looks differ from the shell as drawn (`drawn`), in the
/// building's frame: per unit, per look (`None` for the initial look and looks drawn alike).
/// A cell is one unit's only: the first unit (in drawing order) that changes it keeps it, so
/// two touching reactive attachments don't fight over a join between them (each sees the
/// other in its initial look; docs/STRUCTURES.md, "Attachments"). Cells of blocks that aren't
/// real blocks (`bad`) are left out.
#[allow(clippy::type_complexity)]
fn attachment_cells(
    drawn: &crate::structure::shell::Drawn,
    looks: &[(usize, usize, Vec<Option<crate::structure::shell::Drawn>>)],
    bad: &BTreeSet<crate::structure::Pos>,
) -> Vec<Vec<Option<BTreeSet<crate::structure::Pos>>>> {
    let mut taken: BTreeSet<crate::structure::Pos> = BTreeSet::new();
    let mut out = Vec::new();
    for (_, _, each) in looks {
        let mut mine: BTreeSet<crate::structure::Pos> = BTreeSet::new();
        let per: Vec<Option<BTreeSet<crate::structure::Pos>>> = each
            .iter()
            .map(|look| {
                let look = look.as_ref()?;
                let cells: BTreeSet<crate::structure::Pos> = drawn
                    .blocks
                    .map
                    .keys()
                    .chain(look.blocks.map.keys())
                    .filter(|q| drawn.blocks.get(**q) != look.blocks.get(**q))
                    .filter(|q| !taken.contains(*q) && !bad.contains(*q))
                    .copied()
                    .collect();
                mine.extend(cells.iter().copied());
                Some(cells)
            })
            .collect();
        taken.extend(mine);
        out.push(per);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sign_lines_wrap_names_and_text() {
        use crate::structure::shell::{SIGN_WIDTH, text_width};
        assert_eq!(sign_lines("well", &[]), ["<well>"]);
        // A name wider than a line is cut where the line is full.
        let long_name = sign_lines("drowned_lurkers_of_the_mere", &[]);
        assert!(long_name.len() > 1, "{long_name:?}");
        assert_eq!(long_name.concat(), "<drowned_lurkers_of_the_mere>");
        assert_eq!(
            sign_lines("milestone", &["Mirefen, 2 leagues".into()]),
            ["<milestone>", "Mirefen, 2", "leagues"]
        );
        let long = sign_lines(
            "x",
            &["a b c d e f g h i j k l m n o p q r s t u v w x y z aa bb cc dd ee ff".into()],
        );
        assert_eq!(long.len(), 4);
        assert!(long.iter().all(|l| text_width(l) <= SIGN_WIDTH));
    }

    #[test]
    fn marker_colours_are_fixed_per_name() {
        assert_eq!(marker_colour("cottage"), marker_colour("cottage"));
        let distinct: std::collections::BTreeSet<&str> =
            ["well", "cottage", "tavern", "gate", "smithy"]
                .iter()
                .map(|n| marker_colour(n))
                .collect();
        assert!(distinct.len() > 1);
    }

    #[test]
    fn namespaces_are_lowercase_ids() {
        assert_eq!(namespace("tiny_hollow"), "tiny_hollow");
        assert_eq!(namespace("Big-Map"), "big_map");
    }

    /// `<map difficulty=...>` is the world's difficulty (normal when not written).
    #[test]
    fn the_map_sets_the_difficulty() {
        let level = |attr: &str| {
            let src =
                format!("component m() {{ <map title=\"t\"{attr}><area><chest/></area></map> }}");
            let ck = crate::check::check_str(&src);
            assert_eq!(ck.errors(), 0);
            let c = crate::compile::compile_flat(&ck, 0).unwrap_or_else(|d| panic!("{d:?}"));
            c.level.difficulty
        };
        assert_eq!(level(""), crate::world::Difficulty::Normal);
        assert_eq!(
            level(" difficulty=\"hard\""),
            crate::world::Difficulty::Hard
        );
        assert_eq!(
            level(" difficulty=\"peaceful\""),
            crate::world::Difficulty::Peaceful
        );
    }
}
