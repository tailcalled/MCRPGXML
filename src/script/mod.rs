//! The runtime script compiler: component state, event handlers and the functions they call
//! become mcfunction in the map's datapack (LANGUAGE.md §9–§11; the runtime model is in
//! docs/SCRIPT.md).
//!
//! Input: the checked program, the expanded tree and its layout (positions for sounds,
//! particles, dialogue and click boxes). Output: a [`Script`] (functions, advancements, lines
//! for the load/tick functions, interaction entities for realize to place). Pure: the same
//! sources and seed give the same bytes.
//!
//! - **State** (`int`, `real`, `bool`, enums) is one score per component instance
//!   ([`names`]), initialised on load only if it has no value yet.
//! - **Functions** are compiled per component instance (each has its own state), and per
//!   element argument when a function takes the element that fired its event. A *unit* is
//!   one such compiled function ([`UnitKey`]).
//! - **Events**: `use`/`talk` through an interaction entity over the element and a hidden
//!   advancement whose reward runs as the clicking player ([`events`]); `start` once per
//!   world; custom events (`emit`, `bubble`, `on:x`, `on x`) resolved statically into calls;
//!   entity events (`hurt`, `death`, `tick`, `spawn`) and players entering or leaving an
//!   element (`enter`, `leave`) through polls ([`entities`]).
//! - **Spawners** ([`spawners`]): zones where the datapack makes mobs, checked once a second.
//! - **Functions and values** ([`flow`]) go through an intermediate representation: blocks of
//!   ops, built from the source left to right, analysed (liveness, the call graph) and printed
//!   as functions chained by `return run function`. A wait ends a piece; each call of a
//!   function that waits runs on a frame of its own ([`frames`]: a marker entity holding its
//!   variables, player and resume point).
//! - **Players and their items** ([`held`]): the `join` event, items used by right-click,
//!   bound items; what reads inventories is checked after inventory changes ([`poll`]).
//! - **Items**: `player.holds/has/count/take`, `party.has/count/take` lower to `execute if
//!   items` and `clear` with a predicate on the item component tag (`crate::items`).
//!
//! Anything not supported yet is a warning at the source, and the statement is left out:
//! never a silent miscompile.

#[cfg(test)]
mod box_tests;
mod boxes;
mod calls;
mod debug;
#[cfg(test)]
mod dispatch_tests;
#[cfg(test)]
mod door_tests;
pub mod doors;
mod entities;
#[cfg(test)]
mod entity_tests;
pub mod events;
pub mod flow;
pub mod fog;
#[cfg(test)]
mod fog_tests;
pub mod frames;
pub mod held;
#[cfg(test)]
mod instance_tests;
#[cfg(test)]
mod local_tests;
mod locks;
pub mod moving;
#[cfg(test)]
mod moving_tests;
pub mod names;
#[cfg(test)]
mod net;
mod particles;
mod pickup;
mod poll;
pub mod reactive;
#[cfg(test)]
mod reactive_tests;
#[cfg(test)]
mod record_tests;
pub mod retry;
#[cfg(test)]
mod runtime_tests;
#[cfg(test)]
mod sim;
#[cfg(test)]
mod sink_tests;
pub mod sinks;
#[cfg(test)]
mod source_tests;
pub mod sources;
mod spawners;
#[cfg(test)]
mod static_tests;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod text_tests;
#[cfg(test)]
mod timer_tests;
pub mod timers;
mod tree;
pub mod when;
#[cfg(test)]
mod when_tests;

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use crate::check::Checked;
use crate::check::types::{CompId, Ty};
use crate::datapack::{Datapack, Function, ResourceId};
use crate::expand::{Instance, Kind, Path};
use crate::layout::Layout;
use crate::syntax::ast::{self, Item, Member};
use crate::syntax::diag::Diagnostic;
use crate::syntax::source::{FileId, Span};
use crate::world::Hitbox;

pub use debug::DebugEntry;
use flow::Num;
use flow::value::ValFn;
use names::{Holder, Names};

/// An interaction entity realize places over an element with `use`/`talk` handlers.
#[derive(Clone, PartialEq, Debug)]
pub struct Interaction {
    pub path: Path,
    pub tag: String,
    /// Feet position (the box rises from here, centred horizontally).
    pub pos: [f64; 3],
    pub hitbox: Hitbox,
    /// More tags: the reactive `{% if %}`s the element is in (see [`reactive`]).
    pub tags: Vec<String>,
    /// Whether the element is in the initial world (realize places the box); otherwise the
    /// runtime summons it with the element.
    pub initial: bool,
}

impl Interaction {
    /// The interaction entity (tagged with the namespace, its click tag and `tags`).
    pub fn entity(&self, ns: &str, uuid: u128) -> crate::world::Entity {
        let mut e = crate::world::Entity::new("interaction", self.pos, uuid)
            .tagged(ns)
            .tagged(&self.tag);
        e.tags.extend(self.tags.iter().cloned());
        e.hitbox = Some(self.hitbox);
        e.persistent = true;
        e
    }
}

/// One event binding the compiled map responds to, for the build report.
#[derive(Clone, PartialEq, Debug)]
pub struct HandlerInfo {
    pub event: String,
    pub element: Path,
    /// The function the event runs.
    pub function: ResourceId,
}

/// What the script compiler produced.
#[derive(Debug, Default)]
pub struct Script {
    pub functions: BTreeMap<ResourceId, Function>,
    pub advancements: BTreeMap<ResourceId, String>,
    /// Loot tables (JSON): the stacks reactive containers insert ([`sinks`]).
    pub loot_tables: BTreeMap<ResourceId, String>,
    /// Appended to the map's load function.
    pub load: Function,
    /// Appended to the map's tick function.
    pub tick: Function,
    /// Appended to the function that places a newly joined player (checkpoints).
    pub place: Function,
    pub interactions: Vec<Interaction>,
    /// Tags realize adds to elements' own entities, by path: the reactive `{% if %}`s an
    /// entity is in, the click tag of a trading villager.
    pub entity_tags: BTreeMap<Path, Vec<String>>,
    /// Entities realize gives a rider (the marker the health poll goes through, see
    /// [`entities`]), by element path.
    pub riders: BTreeMap<Path, crate::world::Entity>,
    pub handlers: Vec<HandlerInfo>,
    /// Every record in the map: its type (the component) and path, in tree order.
    pub records: Vec<(String, Path)>,
    /// The map has bound items: after realize, [`held::bound_containers`] adds the functions
    /// that take them back out of containers.
    pub bound: bool,
    /// Signs that follow the state: after realize, [`sinks::sign_functions`] writes them where
    /// realize drew them.
    pub signs: Vec<sinks::SignSink>,
    /// Blocks with a state of their own the scripts know: after realize, [`moving::set_functions`]
    /// writes their blocks.
    pub moving: Vec<moving::MovingBlock>,
    /// Doorways scripts lock: after realize, [`doors::door_functions`] writes their looks.
    pub doors: Vec<doors::DoorSink>,
    /// Areas whose fog follows the state: after realize, [`fog::functions`] writes their repaint.
    pub fog: Vec<fog::FogSink>,
    pub state_objective: String,
    pub var_objective: String,
    /// The debug book's lines (`rmlc build --debug`; empty otherwise).
    pub debug: Vec<DebugEntry>,
    pub diagnostics: Vec<Diagnostic>,
}

impl Script {
    /// Adds everything to the map's datapack (whose load, tick and place functions exist).
    pub fn install(
        &self,
        pack: &mut Datapack,
        load: ResourceId,
        tick: ResourceId,
        place: ResourceId,
    ) {
        for (id, f) in &self.functions {
            pack.add_function(id.clone(), f.clone());
        }
        for (id, a) in &self.advancements {
            pack.add_advancement(id.clone(), a.clone());
        }
        for (id, t) in &self.loot_tables {
            pack.add_loot_table(id.clone(), t.clone());
        }
        pack.function_mut(load).extend(&self.load);
        pack.function_mut(tick).extend(&self.tick);
        if !self.place.is_empty() {
            pack.function_mut(place).extend(&self.place);
        }
    }
}

/// Compiles the runtime scripts of an expanded, laid-out map, with every case of its reactive
/// `{% if %}`s placed (`switches`). `ns` is the datapack namespace.
#[allow(clippy::too_many_arguments)]
pub fn compile<'a>(
    checked: &'a Checked,
    root: &'a Instance,
    initial: &'a crate::reactive::Initial,
    layout: &Layout<'_>,
    switches: &'a crate::switches::Switches<'a>,
    builds: &crate::build::Builds,
    ns: &str,
    opts: &crate::compile::Options,
    bags: crate::expand::Bags,
    fog: &[crate::fog::FogArea],
) -> Script {
    let mut c = Compiler::new(checked, root, initial, layout, switches, builds, ns, bags);
    c.fog_areas = fog.to_vec();
    c.choices = opts.choices;
    if opts.debug {
        let title = match layout.root.inst.attr("title").map(|a| &a.value) {
            Some(crate::expand::Value::Text(t)) => t.clone(),
            _ => ns.to_string(),
        };
        let areas = layout
            .route_areas()
            .into_iter()
            .map(|a| a.path.clone())
            .collect();
        c.debug = Some((title, areas));
    }
    c.run();
    c.finish()
}

/// Which member of a component a unit compiles.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub enum MemberRef {
    /// `fn name`.
    Fn(String),
    /// The n-th `on event { }` (n counts members with that event).
    On(String, usize),
    /// The n-th `when value { }` block.
    When(usize),
}

/// One compiled function: a member of one component instance, with the elements it was
/// given for its element params.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub struct UnitKey {
    pub inst: Path,
    pub member: MemberRef,
    pub elems: Vec<Path>,
}

/// A param of a unit.
#[derive(Clone, PartialEq, Debug)]
pub enum Slot {
    /// An element, fixed per unit (see [`UnitKey::elems`]).
    Elem,
    /// Any entity, or none (`by: Entity?`, a value of `hurt` and `death`): its `<ns>.eid` in a
    /// score, 0 for none.
    AnyEnt(Holder),
    /// An element with many entities (a spawner's mob): fixed per unit, and which of its
    /// entities is in a score (its `<ns>.eid`), passed like a number.
    Ent(Holder),
    /// A number in a score.
    Var(Holder, Num),
    /// A number that may be none (`n: int?`): its value, and a bool score that is 1 while it is
    /// set.
    OptVar(Holder, Holder, Num),
    /// A player (`p: Player`): the player the call runs as, so the argument must be `player`
    /// (or `player?`, which makes the call conditional).
    Player,
    /// A type the runtime can't hold yet (text, lists...): using it is a warning.
    Other(String),
}

#[derive(Clone, Debug)]
pub struct Unit {
    /// The function: for one that waits, the one that starts a call (see [`frames`]).
    pub id: ResourceId,
    /// The function path (for its variables' holders).
    pub path: String,
    pub is_async: bool,
    /// The policy as written (`concurrent` too), for functions that come back to themselves.
    pub declared: Option<ast::Policy>,
    pub params: Vec<(String, Slot)>,
    pub ret: Option<Num>,
    /// What overlapping calls do; `None`: they run side by side (`concurrent`), or the unit never
    /// waits or runs once.
    pub policy: Option<ast::Policy>,
    /// The function path without the per-element suffix: a policy holds per function of an
    /// instance, whichever elements its calls were given.
    pub scope: String,
    /// The source, for comments: "fn light (map.rml:87)".
    pub what: String,
    /// What the frame runtime needs, filled when the unit is compiled (units that wait).
    pub frame: frames::UnitFrame,
}

/// A member's source.
#[derive(Clone, Copy)]
pub struct Decl<'a> {
    pub comp: CompId,
    pub file: FileId,
    pub params: &'a [ast::Param],
    pub body: &'a ast::Block,
    pub ret: Option<&'a ast::Type>,
    pub policy: Option<ast::Policy>,
    pub span: Span,
    /// The loop variable of a `when` inside a `for` member: bound to the unit's element.
    pub each: Option<&'a str>,
}

/// Something the runtime can't do yet.
#[derive(Clone, PartialEq, Debug)]
pub struct Unsup {
    pub span: Span,
    pub what: String,
    /// It is a read whose changes the runtime can't observe (the field table's reason): a
    /// reactive value reading it says so in the checker's words.
    pub unseen: Option<crate::check::fields::Unseen>,
    /// It is a mistake in the source, not a gap in the compiler: `what` is the whole error
    /// (for what the checker can't see, e.g. through a `ref Prop` param).
    pub wrong: bool,
}

impl Unsup {
    pub fn new(span: Span, what: impl Into<String>) -> Unsup {
        Unsup {
            span,
            what: what.into(),
            unseen: None,
            wrong: false,
        }
    }

    /// A mistake in the source the checker couldn't see: an error saying `msg`.
    pub fn wrong(span: Span, msg: impl Into<String>) -> Unsup {
        Unsup {
            wrong: true,
            ..Unsup::new(span, msg)
        }
    }

    /// A read the runtime can't observe (`what`: in words, for runtime code that can't lower it).
    pub fn unseen(span: Span, u: crate::check::fields::Unseen) -> Unsup {
        Unsup {
            span,
            what: u.what(),
            unseen: Some(u),
            wrong: false,
        }
    }
}

/// How far an event may bubble (a guard; trees are never this deep).
const MAX_CALL_DEPTH: usize = 64;

pub struct Compiler<'a> {
    pub ck: &'a Checked,
    pub tree: tree::Tree<'a>,
    pub names: Names,
    pub out: BTreeMap<ResourceId, Function>,
    pub advancements: BTreeMap<ResourceId, String>,
    pub diags: Vec<Diagnostic>,
    warned: BTreeSet<(u32, u32, u32, String)>,
    pub units: BTreeMap<UnitKey, Unit>,
    /// Specializations per (instance, member), to number their function names.
    spec_count: BTreeMap<(Path, MemberRef), usize>,
    queue: VecDeque<UnitKey>,
    /// Whether each unit can wait (see [`calls`]).
    asyncness: BTreeMap<UnitKey, bool>,
    /// Each unit, built ([`flow`]).
    pub funcs: BTreeMap<UnitKey, std::rc::Rc<flow::Func>>,
    /// The call graph, once every unit is built ([`flow::link`]).
    pub link: flow::link::Link,
    /// The `when` blocks a store to each state wakes (in place).
    pub when_watch: BTreeMap<Holder, Vec<UnitKey>>,
    /// Values printed into each runtime function so far (`<host>.v<n>`).
    pub value_count: BTreeMap<String, usize>,
    /// Every `choose`: its function, the block it waits at, the block showing it.
    pub question_shows: Vec<(String, flow::Blk, flow::Blk)>,
    /// Put before the rest of the load function (objectives the rest needs).
    pub load_first: Function,
    /// What each unit's body calls (see [`calls`]).
    bodies: BTreeMap<UnitKey, std::rc::Rc<calls::Body>>,
    /// Each pure function's dependency set, or why it can't be watched ([`sources`]).
    fn_deps: BTreeMap<UnitKey, sources::FnDeps>,
    /// Checks and updates to call when a holder is assigned (`when` blocks, reactive
    /// `{% if %}`s), in the order they were registered (tree order, then source order).
    pub watchers: BTreeMap<Holder, Vec<ResourceId>>,
    /// The initial world (reward stacks are read from it).
    pub initial: &'a crate::reactive::Initial,
    /// Checkpoint positions (index + 1 is the `#checkpoint` value).
    pub checkpoints: Vec<[i32; 3]>,
    pub load: Function,
    /// What the load starts (the `when` checks, the inventory poll, the timers): run on load
    /// once the world is there ([`Self::first_load`]; docs/SCRIPT.md, "The first load").
    pub boot: Function,
    /// The frames' block, once the frame runtime exists: [`Self::boot`] waits for its chunk.
    pub boot_at: Option<[i32; 3]>,
    pub tick: Function,
    /// Run as a newly joined player once they are placed (before the checkpoint).
    pub place: Function,
    pub interactions: Vec<Interaction>,
    pub entity_tags: BTreeMap<Path, Vec<String>>,
    pub handlers: Vec<HandlerInfo>,
    /// The `when` blocks, lowered ([`when`]).
    pub when_list: Vec<when::When>,
    /// Every case of each reactive `{% if %}`, placed ([`reactive`]).
    pub switches: &'a crate::switches::Switches<'a>,
    /// Per switch: its cases' conditions as IR (`None` for an `else`), or `None` when the
    /// runtime can't watch them (an error was reported).
    pub switch_conds: Vec<Option<Vec<Option<ValFn>>>>,
    /// Reactive `{% if %}`s inside elements scripts spawn (`spawn_near`), by path: each
    /// case's condition. Their mobs go when the case they were made under stops holding
    /// ([`spawners`]).
    pub spawned_switches: BTreeMap<Path, Vec<Option<ValFn>>>,
    /// Containers whose lock changes at runtime, with their block ([`locks`]).
    pub locks: BTreeMap<Path, crate::world::BlockPos>,
    /// Containers with a reactive `locked`: its condition.
    pub lock_watch: Vec<(Path, ValFn)>,
    /// Blocks with a state of their own that something reads, writes or gives a value, and the
    /// values given ([`moving`]).
    pub moving: BTreeMap<Path, moving::MovingBlock>,
    pub moving_values: BTreeMap<Path, ValFn>,
    /// `use` handlers of blocks that answer a hand: no click box ([`moving`]).
    pub hand_clicks: Vec<moving::HandClick>,
    /// Doorways `lock_doors()`/`unlock_doors()` change, in the order first met ([`doors`]).
    pub doors: Vec<doors::DoorSink>,
    /// The areas with fog or darkness ([`crate::fog::areas`]).
    pub fog_areas: Vec<crate::fog::FogArea>,
    /// Those whose fog follows the state, with their values as IR (`None`: a fixed one) ([`fog`]).
    pub fog_values: BTreeMap<Path, (crate::fog::FogArea, Vec<Option<ValFn>>)>,
    /// What [`fog::functions`] writes after realize.
    pub fog_sinks: Vec<fog::FogSink>,
    /// Per reactive build ([`crate::switches::Switches::builds`]): its reads as IR, or `None`
    /// when the runtime can't watch them (an error was reported).
    pub build_conds: Vec<Option<Vec<(ValFn, i32)>>>,
    /// The same for each build inside a switch ([`crate::switches::Switches::nested_builds`]).
    pub nested_build_conds: Vec<Option<Vec<(ValFn, i32)>>>,
    /// Updates of switches (and `when` checks) whose conditions read inventories, checked after
    /// inventory changes ([`poll`]).
    pub polled_switches: Vec<(ResourceId, Option<String>)>,
    /// Elements clicked on directly (a trading villager): the click tag on their own entity.
    pub self_clicks: BTreeMap<Path, String>,
    /// Click boxes of elements in reactive `{% if %}`s, with the switches around them: they
    /// are summoned and removed with the case.
    pub reactive_clicks: Vec<(Vec<(usize, usize)>, Interaction)>,
    /// Where frames (calls of functions that wait) live: the spawn block, whose chunk the
    /// load function keeps loaded ([`frames`]).
    pub frame_at: [f64; 3],
    /// Functions run from outside any frame (click dispatch, `on start`): they run the calls
    /// they started at their end ([`frames`]).
    pub top_level: Vec<ResourceId>,
    /// How `choose` offers its options ([`choose`]).
    pub choices: crate::compile::Choices,
    /// `choose` statements compiled so far (each gets a number for its answers).
    pub chooses: i32,
    /// Entity events, boss bars and what the entity runtime builds at the end ([`entities`]).
    pub ents: entities::EntState,
    /// How deep `let` members are being lowered (see [`lower`]).
    pub let_depth: u32,
    /// The tag on players whose inventory changed, while bound items may have gone into a
    /// container ([`held`]); `None` in a map without bound items.
    pub bound_tag: Option<String>,
    /// The map's shuffle bags, which `{% pick %}`s inside `<text>` in runtime code draw from
    /// (one draw per compiled function).
    pub bags: crate::expand::Bags,
    /// Values re-applied when the state they read changes ([`sinks`]).
    pub sink_targets: Vec<sinks::Target>,
    /// Lines `sys/reactive/retry` runs, by part ([`retry`]).
    pub retry_lines: BTreeMap<retry::Part, Vec<String>>,
    /// Whether some runtime code writes a build's box (`box.set`...; [`boxes`]).
    pub box_used: bool,
    /// Periodic jobs, placed and emitted at the end ([`timers`]).
    pub timer_jobs: Vec<timers::Job>,
    /// Entity elements with re-applied values, each field group's writer (each new entity of
    /// one is written at once).
    pub reapplied: BTreeMap<Path, Vec<sinks::EntityGroup>>,
    /// Signs that follow the state, written after realize ([`sinks::sign_functions`]).
    pub signs: Vec<sinks::SignSink>,
    /// Loot tables reactive containers insert ([`sinks`]).
    pub loot_tables: BTreeMap<ResourceId, String>,
    /// `rmlc build --debug`: the map's title and route areas, for the debug book ([`debug`]).
    pub debug: Option<(String, Vec<Path>)>,
    /// The debug book's lines, once compiled.
    pub debug_entries: Vec<DebugEntry>,
}

/// Whether a function's param of type `t` is an element, known when the map is compiled (the
/// function is compiled per element): an element type or a union of them.
fn is_elem_param(t: &Ty) -> bool {
    matches!(t, Ty::Elem(_) | Ty::Union(_)) && crate::check::types::is_elements(t)
}

impl<'a> Compiler<'a> {
    #[allow(clippy::too_many_arguments)]
    fn new(
        ck: &'a Checked,
        root: &'a Instance,
        initial: &'a crate::reactive::Initial,
        layout: &Layout<'_>,
        switches: &'a crate::switches::Switches<'a>,
        builds: &crate::build::Builds,
        ns: &str,
        bags: crate::expand::Bags,
    ) -> Compiler<'a> {
        let mut tree = tree::Tree::new(root, &initial.index, layout);
        tree.add_frames(&layout.root, builds);
        for (p, b) in &switches.boxes {
            tree.boxes.entry(p.clone()).or_insert(*b);
        }
        // Component types with `static` members: their first instance stands in for them (one
        // placed late only if there is no other).
        let mut firsts: Vec<(Path, &'a Instance)> = tree
            .nodes
            .values()
            .filter_map(|n| match &n.kind {
                Kind::Component { comp, .. } if has_static(ck, *comp) => {
                    Some((crate::expand::static_path(ck, *comp), *n))
                }
                _ => None,
            })
            .collect();
        firsts.sort_by_key(|(_, n)| n.path.is_late());
        for (p, n) in firsts {
            tree.statics.entry(p).or_insert(n);
        }
        Compiler {
            ck,
            tree,
            names: Names::new(ns),
            out: BTreeMap::new(),
            advancements: BTreeMap::new(),
            diags: Vec::new(),
            warned: BTreeSet::new(),
            units: BTreeMap::new(),
            spec_count: BTreeMap::new(),
            queue: VecDeque::new(),
            asyncness: BTreeMap::new(),
            funcs: BTreeMap::new(),
            link: flow::link::Link::default(),
            when_watch: BTreeMap::new(),
            value_count: BTreeMap::new(),
            question_shows: Vec::new(),
            load_first: Function::new(),
            bodies: BTreeMap::new(),
            watchers: BTreeMap::new(),
            fn_deps: BTreeMap::new(),
            checkpoints: Vec::new(),
            initial,
            load: Function::new(),
            boot: Function::new(),
            boot_at: None,
            tick: Function::new(),
            place: Function::new(),
            interactions: Vec::new(),
            entity_tags: BTreeMap::new(),
            handlers: Vec::new(),
            when_list: Vec::new(),
            switches,
            switch_conds: Vec::new(),
            spawned_switches: BTreeMap::new(),
            locks: BTreeMap::new(),
            lock_watch: Vec::new(),
            moving: BTreeMap::new(),
            moving_values: BTreeMap::new(),
            hand_clicks: Vec::new(),
            doors: Vec::new(),
            fog_areas: Vec::new(),
            fog_values: BTreeMap::new(),
            fog_sinks: Vec::new(),
            build_conds: Vec::new(),
            nested_build_conds: Vec::new(),
            polled_switches: Vec::new(),
            self_clicks: BTreeMap::new(),
            reactive_clicks: Vec::new(),
            frame_at: [
                f64::from(layout.spawn.x) + 0.5,
                f64::from(layout.spawn.y),
                f64::from(layout.spawn.z) + 0.5,
            ],
            top_level: Vec::new(),
            choices: crate::compile::Choices::Chat,
            chooses: 0,
            ents: entities::EntState::default(),
            let_depth: 0,
            bound_tag: None,
            bags,
            sink_targets: Vec::new(),
            retry_lines: BTreeMap::new(),
            box_used: false,
            timer_jobs: Vec::new(),
            reapplied: BTreeMap::new(),
            signs: Vec::new(),
            loot_tables: BTreeMap::new(),
            debug: None,
            debug_entries: Vec::new(),
        }
    }

    fn run(&mut self) {
        self.load
            .comment("Runtime scripts (docs/SCRIPT.md): function variables and temporaries.");
        self.load
            .cmd(crate::version::commands::objective_add(&self.names.var_obj));
        // What reactive `{% if %}`s and `when` blocks read: assignments call
        // their updates and checks, so these come before anything assigning is compiled.
        // Boss bars first: a re-applied `max_health` sets its bar's maximum.
        self.entity_setup();
        self.reactive_watch();
        self.spawned_watch();
        self.locks_watch();
        self.moving_watch();
        self.fog_watch();
        self.sinks_watch();
        self.whens();
        self.states();
        self.moving_states();
        self.element_events();
        self.pickups();
        self.start_event();
        self.item_uses();
        self.reactive();
        self.sinks();
        let thrown = self.bound_items();
        let poll = self.poll_timer(thrown.as_ref());
        self.join_event(poll.as_ref());
        self.every_function();
        while let Some(k) = self.queue.pop_front() {
            self.build_unit(&k);
        }
        if let Some((title, areas)) = self.debug.take() {
            self.debug_book(&title, &areas);
        }
        self.spawners();
        self.spawned_sweeps();
        self.entity_runtime();
        while let Some(k) = self.queue.pop_front() {
            self.build_unit(&k);
        }
        // Every unit is built: the call graph, then the functions.
        self.link();
        self.when_functions();
        if !self.queue.is_empty() {
            while let Some(k) = self.queue.pop_front() {
                self.build_unit(&k);
            }
            self.link();
        }
        self.print_units();
        self.question_runtime();
        // (Before the math helpers: a fog value may divide reals.)
        self.fog_runtime();
        if self.value_count.contains_key("#math") {
            for (id, f) in flow::print::math_helpers(&self.names) {
                self.emit_fn(id, f);
            }
        }
        if self.link.cuts {
            let v = self.names.var_obj.clone();
            self.load_first.comment(
                "Chains (calls that a `restarting` function's new call may stop): numbered.",
            );
            for h in ["#sys.chain", "#sys.chains", "#sys.cut", "#sys.cutchain"] {
                self.load_first
                    .cmd(crate::version::commands::score_init(h, &v, 0));
            }
            // Cuts nest (a call cut while the one below it is being cut): a stack of them.
            let st = format!("{}:rt", self.names.ns);
            let c = crate::version::commands::store_in_storage;
            let get = crate::version::commands::score_get;
            let mut set = Function::new();
            set.comment("A running call stops there and then: every function of its chain (#sys.ncutchain) returns at once; the cut it was inside of waits.");
            set.cmd(crate::version::commands::storage_append(&st, "cuts", "{}"));
            set.cmd(c(&st, "cuts[-1].c", &get("#sys.cut", &v)));
            set.cmd(c(&st, "cuts[-1].ch", &get("#sys.cutchain", &v)));
            set.cmd(crate::version::commands::score_op(
                "#sys.cut",
                &v,
                "=",
                "#sys.ncut",
                &v,
            ));
            set.cmd(crate::version::commands::score_op(
                "#sys.cutchain",
                &v,
                "=",
                "#sys.ncutchain",
                &v,
            ));
            set.cmd(crate::version::commands::return_value(1));
            self.emit_fn(self.names.id("sys/cut/set"), set);
            let mut end = Function::new();
            end.comment("The cut call has stopped: the cut it was inside of goes on.");
            end.cmd(crate::version::commands::store_result(
                "#sys.cut",
                &v,
                &format!("data get storage {st} cuts[-1].c"),
            ));
            end.cmd(crate::version::commands::store_result(
                "#sys.cutchain",
                &v,
                &format!("data get storage {st} cuts[-1].ch"),
            ));
            end.cmd(crate::version::commands::storage_remove(&st, "cuts[-1]"));
            end.cmd(crate::version::commands::return_value(1));
            self.emit_fn(self.names.id("sys/cut/end"), end);
        }
        self.frames();
        self.lock_runtime();
        self.moving_runtime();
        self.box_runtime();
        self.door_runtime();
        self.retry_job();
        self.timers();
        self.first_load();
    }

    fn finish(mut self) -> Script {
        let mut load = std::mem::take(&mut self.load_first);
        load.extend(&self.load);
        self.load = load;
        let records = self.records();
        let mut place = std::mem::take(&mut self.place);
        if !self.checkpoints.is_empty() {
            place.comment("The party's last checkpoint (party.checkpoint), if one was reached.");
            let cp = self.names.global("checkpoint");
            for (i, p) in self.checkpoints.iter().enumerate() {
                let cond =
                    crate::version::commands::matches(&cp.name, &cp.obj, &(i + 1).to_string());
                place.cmd(crate::version::commands::when(
                    &cond,
                    &crate::version::commands::spawnpoint("@s", *p),
                ));
                place.cmd(crate::version::commands::when(
                    &cond,
                    &crate::version::commands::teleport("@s", *p, 0.0),
                ));
            }
        }
        let riders = self
            .ents
            .watched
            .iter()
            .filter(|p| !self.is_template(p))
            .map(|p| {
                let within = self.switches.within(p);
                (p.clone(), self.rider(p, &self.switch_tags(&within)))
            })
            .collect();
        Script {
            functions: self.out,
            advancements: self.advancements,
            loot_tables: std::mem::take(&mut self.loot_tables),
            load: self.load,
            tick: self.tick,
            place,
            interactions: self.interactions,
            entity_tags: self.entity_tags,
            riders,
            handlers: self.handlers,
            records,
            bound: self.bound_tag.is_some(),
            signs: std::mem::take(&mut self.signs),
            doors: std::mem::take(&mut self.doors),
            fog: std::mem::take(&mut self.fog_sinks),
            moving: std::mem::take(&mut self.moving).into_values().collect(),
            state_objective: self.names.state_obj.clone(),
            var_objective: self.names.var_obj.clone(),
            debug: std::mem::take(&mut self.debug_entries),
            diagnostics: self.diags,
        }
    }

    // --- diagnostics --------------------------------------------------------------------------

    /// Warns once per source place and message (a function compiled for many instances warns
    /// once).
    pub fn warn(&mut self, span: Span, msg: String, note: Option<String>) {
        if !self
            .warned
            .insert((span.file.0, span.start, span.end, msg.clone()))
        {
            return;
        }
        let mut d = Diagnostic::warning(span, msg);
        if let Some(n) = note {
            d = d.note(n);
        }
        self.diags.push(d);
    }

    /// "not supported at runtime yet" for something a statement needs: the statement is left
    /// out.
    pub fn unsupported(&mut self, u: &Unsup) {
        if u.wrong {
            self.diags.push(Diagnostic::error(u.span, u.what.clone()));
            return;
        }
        self.warn(
            u.span,
            format!("{} isn't supported at runtime yet", u.what),
            Some("this statement is left out of the compiled map (docs/SCRIPT.md lists what is supported)".into()),
        );
    }

    /// `map.rml:12`, for comments.
    pub fn loc(&self, span: Span) -> String {
        crate::expand::explain::location(&self.ck.program.sources, span)
    }

    pub fn emit_fn(&mut self, id: ResourceId, f: Function) {
        if self.out.contains_key(&id) {
            self.diags.push(Diagnostic::warning(
                self.tree.root.span,
                format!("internal: two generated functions are both named `{id}`; the second replaces the first"),
            ));
        }
        self.out.insert(id, f);
    }

    // --- sources ------------------------------------------------------------------------------

    /// The component of a component instance.
    pub fn comp_of(&self, inst: &Path) -> Option<CompId> {
        match &self.tree.node(inst)?.kind {
            Kind::Component { comp, .. } => Some(*comp),
            _ => None,
        }
    }

    fn members(&self, comp: CompId) -> Option<&'a [Member]> {
        self.ck.members(comp)
    }

    /// The source of a member.
    pub fn decl(&self, inst: &Path, m: &MemberRef) -> Option<Decl<'a>> {
        let comp = self.comp_of(inst)?;
        let file = self.ck.env.comp(comp).file;
        let members = self.members(comp)?;
        match m {
            MemberRef::Fn(name) => members.iter().find_map(|mem| match mem {
                Member::Fn(f) if &f.name.name == name => Some(Decl {
                    comp,
                    file,
                    params: &f.params,
                    body: &f.body,
                    ret: f.ret.as_ref(),
                    policy: f.policy.map(|(p, _)| p),
                    span: f.name.span,
                    each: None,
                }),
                _ => None,
            }),
            MemberRef::On(ev, n) => members
                .iter()
                .filter_map(|mem| match mem {
                    Member::On(o) if &o.event.name == ev => Some(o),
                    _ => None,
                })
                .nth(*n)
                .map(|o| Decl {
                    comp,
                    file,
                    params: &o.params,
                    body: &o.body,
                    ret: None,
                    policy: o.policy.map(|(p, _)| p),
                    span: o.event.span,
                    each: None,
                }),
            MemberRef::When(n) => ast::whens(members).get(*n).map(|(w, each)| Decl {
                comp,
                file,
                params: &[],
                body: &w.body,
                ret: None,
                policy: w.policy.map(|(p, _)| p),
                span: w.kw,
                each: each.map(|f| f.var.name.as_str()),
            }),
        }
    }

    /// Every record of the record type `c` (a component rooted in `<record>`) in the map, in
    /// source order; one written once but placed several times (a `{% for %}`) in path order;
    /// the ones placed late last.
    pub fn records_of(&self, c: CompId) -> Vec<Path> {
        let mut rs: Vec<&Instance> = self
            .tree
            .nodes
            .values()
            .copied()
            .filter(|n| matches!(&n.kind, Kind::Component { comp, .. } if *comp == c))
            .collect();
        // Stable: the nodes come in path order.
        rs.sort_by_key(|n| (n.path.is_late(), n.span.file.0, n.span.start));
        rs.into_iter().map(|n| n.path.clone()).collect()
    }

    /// The elements a list known at compile time holds, for a loop over it in runtime code
    /// (unrolled): every record of a type (`quest.all`), or the elements placed in an element
    /// (`steps.children`: its direct children, without text and what sits under a reactive
    /// `{% if %}`). `None` for any other list.
    pub fn elements_of(&self, lx: &flow::Lx<'_>, iter: &ast::Expr) -> Option<Vec<Path>> {
        match self.ck.table(lx.file).names.get(&iter.id)? {
            crate::check::NameRef::RecordsAll(c) => Some(self.records_of(*c)),
            crate::check::NameRef::Native(n) if n == "Element.children" => {
                let ast::ExprKind::Member(base, _) = &iter.kind else {
                    return None;
                };
                let p = self.elem_of(lx, base).ok()?;
                let n = self.tree.node(&p)?;
                Some(n.placed_children().map(|c| c.path.clone()).collect())
            }
            _ => None,
        }
    }

    /// Every record (an instance of a component rooted in `<record>`) with its type, in
    /// tree order: for the build report.
    fn records(&self) -> Vec<(String, Path)> {
        self.tree
            .root
            .walk()
            .into_iter()
            .filter_map(|n| match &n.kind {
                Kind::Component { comp, name, .. }
                    if self.ck.env.is_kind(&self.ck.env.comp(*comp).kind, "Record") =>
                {
                    Some((name.clone(), n.path.clone()))
                }
                _ => None,
            })
            .collect()
    }

    /// The `on event` members of a component instance.
    pub fn ons(&self, inst: &Path, event: &str) -> Vec<MemberRef> {
        let Some(comp) = self.comp_of(inst) else {
            return Vec::new();
        };
        let n = self
            .members(comp)
            .map(|ms| {
                ms.iter()
                    .filter(|m| matches!(m, Member::On(o) if o.event.name == event))
                    .count()
            })
            .unwrap_or(0);
        (0..n)
            .map(|i| MemberRef::On(event.to_string(), i))
            .collect()
    }

    /// Whether the component of `inst` has `bubble event;`.
    pub fn bubbles(&self, inst: &Path, event: &str) -> bool {
        self.comp_of(inst)
            .is_some_and(|c| self.ck.env.comp(c).bubbles.iter().any(|(e, _)| e == event))
    }

    /// A type annotation, as the checker resolved it.
    pub fn ty(&self, file: FileId, t: &ast::Type) -> Ty {
        self.ck
            .table(file)
            .types
            .get(&t.id)
            .cloned()
            .unwrap_or(Ty::Error)
    }

    /// How the runtime holds a value of type `t`.
    pub fn num_of(t: &Ty) -> Option<Num> {
        match t {
            Ty::Int => Some(Num::Int),
            Ty::Real => Some(Num::Real),
            Ty::Bool => Some(Num::Bool),
            Ty::Enum(e) => Some(Num::Enum(*e)),
            _ => None,
        }
    }

    /// How the runtime holds the number in a local that may be none, by its type: the one
    /// written (`let x: int? = 5;`), else its value's. `None`: not an optional number.
    pub fn opt_num(&self, file: FileId, ty: Option<&ast::Type>, value: &ast::Expr) -> Option<Num> {
        let t = match ty {
            Some(t) => self.ty(file, t),
            None => self.ck.table(file).expr_types.get(&value.id)?.clone(),
        };
        match t {
            Ty::Opt(t) => Self::num_of(&t),
            _ => None,
        }
    }

    // --- units --------------------------------------------------------------------------------

    /// Whether member `m` of component `comp` is `static` (LANGUAGE.md §5).
    pub fn is_static_member(&self, comp: CompId, m: &MemberRef) -> bool {
        let Some(members) = self.members(comp) else {
            return false;
        };
        match m {
            MemberRef::Fn(name) => members.iter().any(
                |x| matches!(x, Member::Fn(f) if &f.name.name == name && f.static_kw.is_some()),
            ),
            MemberRef::On(ev, n) => members
                .iter()
                .filter_map(|x| match x {
                    Member::On(o) if &o.event.name == ev => Some(o),
                    _ => None,
                })
                .nth(*n)
                .is_some_and(|o| o.static_kw.is_some()),
            MemberRef::When(n) => ast::whens(members)
                .get(*n)
                .is_some_and(|(w, _)| w.static_kw.is_some()),
        }
    }

    /// `key` with a static member's instance replaced by its component type's
    /// ([`crate::expand::static_path`]): a static member is one unit per map, whichever
    /// instance it was reached through.
    pub fn canon(&self, key: UnitKey) -> UnitKey {
        match self.comp_of(&key.inst) {
            Some(c) if self.is_static_member(c, &key.member) => {
                let at = crate::expand::static_path(self.ck, c);
                UnitKey { inst: at, ..key }
            }
            _ => key,
        }
    }

    /// The unit for `key`, registering (and queueing) it the first time.
    pub fn unit(&mut self, key: &UnitKey) -> Option<Unit> {
        if let Some(u) = self.units.get(key) {
            return Some(u.clone());
        }
        let decl = self.decl(&key.inst, &key.member)?;
        let base = format!(
            "{}/{}",
            names::fn_path(&key.inst),
            match &key.member {
                MemberRef::Fn(n) => names::segment(n),
                MemberRef::On(ev, 0) => format!("on.{}", names::segment(ev)),
                MemberRef::On(ev, i) => format!("on.{}-{}", names::segment(ev), i + 1),
                MemberRef::When(i) => when::segment(*i),
            }
        );
        let n = self
            .spec_count
            .entry((key.inst.clone(), key.member.clone()))
            .or_insert(0);
        *n += 1;
        let path = if *n == 1 {
            base.clone()
        } else {
            format!("{base}-{n}")
        };
        // The `when`s of a `for` member are a block per element, not one called with each.
        let scope = match key.member {
            MemberRef::When(_) => path.clone(),
            _ => base,
        };
        let is_async = self.is_async(key);
        let mut params = Vec::new();
        let mut elems = key.elems.iter();
        for p in decl.params {
            let t = self.ty(decl.file, &p.ty);
            let slot = match (&t, Self::num_of(&t)) {
                (t, _) if is_elem_param(t) => match elems.next() {
                    Some(e) if self.is_template(e) => {
                        Slot::Ent(self.names.var(&path, &format!("{}.eid", p.name.name)))
                    }
                    _ => Slot::Elem,
                },
                (_, Some(num)) => Slot::Var(self.names.var(&path, &p.name.name), num),
                (Ty::Opt(inner), _) if Self::num_of(inner).is_some() => Slot::OptVar(
                    self.names.var(&path, &p.name.name),
                    self.names.var(&path, &format!("{}.set", p.name.name)),
                    Self::num_of(inner).unwrap_or(Num::Int),
                ),
                (Ty::Opt(inner), _) if matches!(**inner, Ty::Elem(_)) => {
                    Slot::AnyEnt(self.names.var(&path, &format!("{}.eid", p.name.name)))
                }
                (Ty::Opaque(_), _) if self.ck.env.show(&t) == "Player" => Slot::Player,
                _ => Slot::Other(self.ck.env.show(&t)),
            };
            params.push((p.name.name.clone(), slot));
        }
        let ret = decl.ret.and_then(|t| Self::num_of(&self.ty(decl.file, t)));
        let what = match &key.member {
            MemberRef::Fn(n) => format!("fn {n}"),
            MemberRef::On(ev, _) => format!("on {ev}"),
            MemberRef::When(_) => "when".to_string(),
        };
        let u = Unit {
            id: self.names.id(&path),
            path,
            is_async,
            declared: decl.policy,
            params,
            ret,
            policy: decl
                .policy
                .filter(|p| is_async && *p != ast::Policy::Concurrent),
            scope,
            what: format!("{what} ({})", self.loc(decl.span)),
            frame: frames::UnitFrame::default(),
        };
        self.units.insert(key.clone(), u.clone());
        self.queue.push_back(key.clone());
        Some(u)
    }

    /// The arguments of a call of `unit`, retargeted for a function that waits: into the
    /// holders its new frame copies them from (see [`names::Names::arg`]).
    pub fn pass_args(&self, unit: &Unit, args: &[(Holder, flow::Arg)]) -> Vec<(Holder, flow::Arg)> {
        args.iter()
            .map(|(h, a)| (self.arg_holder(unit, h), *a))
            .collect()
    }

    /// Where an argument for the param score `h` goes: the param itself, or for a function
    /// that waits the score its new frame copies it from ([`names::Names::arg`]).
    pub fn arg_holder(&self, unit: &Unit, h: &Holder) -> Holder {
        if !unit.is_async {
            return h.clone();
        }
        let name = unit.params.iter().find_map(|(n, s)| match s {
            Slot::Var(p, _) | Slot::Ent(p) | Slot::AnyEnt(p) | Slot::OptVar(p, ..) if p == h => {
                Some(n.clone())
            }
            Slot::OptVar(_, set, _) if set == h => Some(format!("{n}.set")),
            _ => None,
        });
        match name {
            Some(n) => self.names.arg(&unit.path, &n),
            None => h.clone(),
        }
    }

    /// The compile-time part of a unit's scope: its element params.
    pub fn param_scope(&self, key: &UnitKey, decl: &Decl<'a>) -> Vec<(String, flow::Local)> {
        let mut out = Vec::new();
        let mut elems = key.elems.iter();
        if let Some(var) = decl.each
            && let Some(e) = elems.next()
        {
            out.push((var.to_string(), flow::Local::Elem(e.clone())));
        }
        for p in decl.params {
            if is_elem_param(&self.ty(decl.file, &p.ty))
                && let Some(e) = elems.next()
            {
                out.push((p.name.name.clone(), flow::Local::Elem(e.clone())));
            }
        }
        out
    }

    /// Every function of every component instance is compiled, even if no event reaches it,
    /// so `<ns>:<instance>/<fn>` can always be run by hand (`/function`, tests, the smoke
    /// test). Functions taking an element are compiled per element, when something calls them.
    fn every_function(&mut self) {
        let insts: Vec<(Path, CompId)> = self
            .tree
            .nodes
            .values()
            .filter_map(|n| match &n.kind {
                Kind::Component { comp, .. } => Some((n.path.clone(), *comp)),
                _ => None,
            })
            .collect();
        for (inst, comp) in insts {
            let Some(members) = self.members(comp) else {
                continue;
            };
            let mut ons: BTreeMap<String, usize> = BTreeMap::new();
            for m in members {
                let member = match m {
                    Member::Fn(f) if f.name.name != "build" => MemberRef::Fn(f.name.name.clone()),
                    Member::On(o) => {
                        let n = ons.entry(o.event.name.clone()).or_insert(0);
                        *n += 1;
                        MemberRef::On(o.event.name.clone(), *n - 1)
                    }
                    _ => continue,
                };
                let Some(decl) = self.decl(&inst, &member) else {
                    continue;
                };
                let takes_elem = decl
                    .params
                    .iter()
                    .any(|p| is_elem_param(&self.ty(decl.file, &p.ty)));
                // A helper of `build` or markup returning a block id (`fn log_of(w: Wood) ->
                // Block`), or taking a value the game has no form for (`fn tiers(d: duration)
                // -> int`), has no runtime meaning by itself: compiled (and warned about) only
                // if runtime code calls it.
                let build_helper = decl
                    .ret
                    .as_ref()
                    .is_some_and(|t| matches!(self.ty(decl.file, t), Ty::Id(_)))
                    || decl.params.iter().any(|p| {
                        matches!(
                            self.ty(decl.file, &p.ty),
                            Ty::Id(_) | Ty::Duration | Ty::Size | Ty::List(_)
                        )
                    });
                if !takes_elem && !build_helper {
                    let key = self.canon(UnitKey {
                        inst: inst.clone(),
                        member,
                        elems: Vec::new(),
                    });
                    self.unit(&key);
                }
            }
        }
    }

    /// Every component instance's state, initialised on load.
    fn states(&mut self) {
        let nodes: Vec<&'a Instance> = self.tree.nodes.values().copied().collect();
        let mut load = Function::new();
        let mut any = false;
        let mut init_count = 1;
        // A `static state` once per component type (every instance carries it).
        let mut statics: BTreeSet<(Path, String)> = BTreeSet::new();
        for n in nodes {
            let Kind::Component { comp, .. } = &n.kind else {
                continue;
            };
            for s in &n.states {
                if let Some(at) = &s.static_at
                    && !statics.insert((at.clone(), s.name.clone()))
                {
                    continue;
                }
                let Some(info) = self.ck.env.comp(*comp).states.get(&s.name) else {
                    continue;
                };
                let span = info.span;
                let Some(num) = Self::num_of(&info.ty) else {
                    self.warn(
                        span,
                        format!(
                            "state of type `{}` isn't supported at runtime yet",
                            self.ck.env.show(&info.ty)
                        ),
                        Some("runtime state can be int, real, bool or an enum; assignments to it are left out".into()),
                    );
                    continue;
                };
                let h = self
                    .names
                    .state(s.static_at.as_ref().unwrap_or(&n.path), &s.name);
                if !any {
                    load.comment(
                        "Component state: set on first load only, so /reload keeps the game going.",
                    );
                    any = true;
                }
                load.comment(&format!("state {} ({})", s.name, self.loc(span)));
                match self.value_fn(&s.init, num, span) {
                    Ok(v) => match v.konst() {
                        Some(c) => {
                            load.cmd(crate::version::commands::score_init(&h.name, &h.obj, c));
                        }
                        None => {
                            // Computed only if it has no value yet (in a function of its own,
                            // which keeps what it computed over the calls in it).
                            let path = format!("sys/init/{}", init_count);
                            init_count += 1;
                            let mut g = Function::new();
                            g.comment(&format!(
                                "The initial value of state {} ({}).",
                                s.name,
                                self.loc(span)
                            ));
                            let mut base = 0;
                            self.value_store(&path, &mut g, &v, &h, &mut base);
                            g.cmd(crate::version::commands::return_value(1));
                            let id = self.names.id(&path);
                            self.emit_fn(id.clone(), g);
                            load.cmd(crate::version::commands::when(
                                &crate::version::commands::unset(&h.name, &h.obj),
                                &crate::version::commands::call(&id.to_string()),
                            ));
                        }
                    },
                    Err(u) => self.unsupported(&u),
                }
            }
        }
        self.load.extend(&load);
    }

    /// Prints every built unit (after the call graph is known: [`flow::link`]).
    fn print_units(&mut self) {
        let keys: Vec<UnitKey> = self.funcs.keys().cloned().collect();
        for key in keys {
            let Some(f) = self.funcs.get(&key).cloned() else {
                continue;
            };
            let wrapped = self.policy_wrapper(&key);
            let mut base = 0;
            let p = self.print(
                &f,
                flow::print::Mode::Unit {
                    key: key.clone(),
                    wrapped,
                },
                &mut base,
            );
            for (id, g) in p.fns {
                self.emit_fn(id, g);
            }
            if let Some(u) = self.units.get_mut(&key) {
                u.frame = p.frame;
                u.frame.chooses = f.pinned.iter().any(|r| {
                    matches!(&f.regs[*r].kind, flow::RegKind::Fixed(h) if h.name.ends_with(".#fid"))
                });
            }
        }
    }
}

/// Whether the user component `c` has any `static` member.
fn has_static(ck: &Checked, c: CompId) -> bool {
    let comp = ck.env.comp(c);
    let Some(item) = comp.item else {
        return false;
    };
    match ck
        .program
        .files
        .get(comp.file.0 as usize)
        .and_then(|f| f.items.get(item))
    {
        Some(Item::Component(ac)) => ac.members.iter().any(|m| m.static_kw().is_some()),
        _ => false,
    }
}
