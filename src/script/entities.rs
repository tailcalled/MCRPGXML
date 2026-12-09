//! Entities at runtime (docs/SCRIPT.md, "Entities"): how scripts name them, their events, and
//! what is polled to notice those events.
//!
//! - **Naming.** Every entity element's entities carry `<ns>.e.<element path>`
//!   ([`super::names::entity_tag`]). An element with one entity (an NPC, a boss) is
//!   `@e[tag=...,limit=1]`; one with many (a spawner's mob, [`Compiler::is_template`]) is
//!   named inside its own handlers only, by the id in its `<ns>.eid` score ([`EntRef::Many`]).
//!   Commands on an entity run `as` it, `at` it: `execute as <entity> at @s run ...`.
//! - **`hurt` and `death`** are noticed by a poll every [`WATCH_TICKS`] ticks
//!   (`sys/ent/watch`, scheduled): it reads each watched entity's health (`<ns>.hp`, in
//!   hundredths), and a drop since last time is `hurt`, none left is `death` (a dying mob is
//!   still there for 20 ticks, so the poll can't miss it). The handlers run as the entity.
//! - **`tick`**: every `tick={1s}` per element, as each of its entities (`sys/ent/tick<n>`).
//! - **`spawn`**: when the runtime makes the entity (a spawner, `spawn_near`), right after.
//! - **`enter` / `leave`**: players stepping into or out of an element's box, checked every
//!   [`REGION_TICKS`] ticks (`sys/regions`); a player inside carries `<ns>.in.<element>`. The
//!   handlers run as that player. Nobody is in an element while a reactive `{% if %}` hides it.
//! - **Boss bars** (`bossbar="red"`): `/bossbar`, shown to players within [`BOSSBAR_RADIUS`]
//!   blocks while the mob is awake, tracking its health.
//!
//! Spawners are in [`super::spawners`].

use std::collections::{BTreeMap, BTreeSet};

use super::events::Receiver;
use super::flow::{Local, Lx};
use super::flow::{Num, Opnd, Seen};
use super::names::{self, Holder};
use super::sources::Source;
use super::{Compiler, HandlerInfo, Unsup};
use crate::datapack::{Function, ResourceId};
use crate::expand::{HandlerBinding, Instance, Kind, Path, Value};
use crate::syntax::ast::{Expr, ExprKind, Registry};
use crate::version::commands as cmd;
use crate::world::BlockPos;

/// How often the health of watched entities is read (`hurt`, `death`, boss bars), in ticks.
/// A mob can be hurt at most once in 10 ticks (its invulnerability after a hit), and a dying
/// one stays for 20.
pub const WATCH_TICKS: u32 = 5;
/// How often players are checked against the boxes of elements with `enter`/`leave`.
pub const REGION_TICKS: u32 = 10;
/// How often entities waiting to be set up (`speed`) are looked for.
pub const INIT_TICKS: u32 = 20;
/// How often riders are checked for a vehicle that died or is gone (docs/SCRIPT.md, "Riders").
pub const RIDER_TICKS: u32 = 10;
/// Players within this many blocks of a boss see its bar.
pub const BOSSBAR_RADIUS: u32 = 48;

/// Element events the runtime fires for entities.
pub const ENTITY_EVENTS: [&str; 4] = ["hurt", "death", "tick", "spawn"];
/// Element events fired by players moving.
pub const REGION_EVENTS: [&str; 2] = ["enter", "leave"];

/// How `x.alive` is read: a score the runtime keeps (`#<element>.dead`), or a check of the world.
pub enum Alive {
    Dead(Holder),
    Test(String, Seen),
}

/// How a script names an entity at runtime.
#[derive(Clone, PartialEq, Debug)]
pub enum EntRef {
    /// The element's only entity.
    One(Path),
    /// One of the entities of an element with many (a spawner's mob): the one whose
    /// `<ns>.eid` is in the holder.
    Many(Path, Holder),
    /// Any entity the runtime gave an id (`by`, the attacker in `hurt`/`death`): the one
    /// whose `<ns>.eid` is in the holder (0: none, which names nothing).
    Id(Holder),
}

impl EntRef {
    /// The element whose entity this is (none for [`EntRef::Id`]).
    pub fn path(&self) -> Option<&Path> {
        match self {
            EntRef::One(p) | EntRef::Many(p, _) => Some(p),
            EntRef::Id(_) => None,
        }
    }
}

/// Where something happens: a fixed spot, or where an entity is now.
#[derive(Clone, PartialEq, Debug)]
pub enum Place {
    Fixed([f64; 3]),
    Ent(EntRef),
}

/// What the entity runtime collects while units compile, and builds at the end.
#[derive(Default, Debug)]
pub struct EntState {
    /// Entity elements whose health is polled (`hurt`, `death`, a boss bar, `.alive`).
    pub watched: BTreeSet<Path>,
    /// The `on:hurt` / `on:death` / ... dispatch of each element, by (element, event).
    pub dispatch: BTreeMap<(Path, String), ResourceId>,
    /// Elements with `on:tick`, by period in ticks.
    pub ticking: BTreeMap<u32, Vec<Path>>,
    /// Templates the runtime summons (a spawner's mobs, `spawn_near`): their `.summon`.
    pub summoned: BTreeSet<Path>,
    /// Elements needing setup when an entity of theirs appears (`speed`).
    pub init: BTreeSet<Path>,
    /// Elements with boss bars: (bar id, colour).
    pub bossbars: BTreeMap<Path, (String, String)>,
    /// Elements whose boxes the region poll checks: those with `enter`/`leave` bindings, and
    /// those a reactive value reads (`party.inside(x)`).
    pub regions: Vec<Path>,
    /// Reactive values reading an element's health: called by the entity poll when it changes
    /// (docs/SCRIPT.md, "Reactive sources").
    pub health_watchers: BTreeMap<Path, BTreeSet<ResourceId>>,
    /// Reactive values reading which players are in an element's box: called on enter and
    /// leave.
    pub region_watchers: BTreeMap<Path, BTreeSet<ResourceId>>,
    /// Rooms whose id a player's `<ns>.room` score takes on entering (a script compares a
    /// player's room with them): docs/SCRIPT.md, "Room ids".
    pub rooms: BTreeSet<Path>,
    /// Every room keeps players' room scores (two players' rooms compared, or `== none`).
    pub all_rooms: bool,
}

impl<'a> Compiler<'a> {
    // --- what an element is -------------------------------------------------------------------

    /// Whether the node at `p` is a vanilla entity.
    pub fn is_entity(&self, p: &Path) -> bool {
        matches!(
            self.tree.node(p).map(|n| &n.kind),
            Some(Kind::Vanilla {
                registry: Registry::Entity,
                ..
            })
        )
    }

    /// Whether the entity element at `p` is written with the `invisibility` effect (the client
    /// then hides its name tag [CLIENT JAR `LivingEntityRenderer.shouldShowName`]).
    pub fn invisible(&self, p: &Path) -> bool {
        let Some(Value::List(fx)) = self
            .tree
            .node(p)
            .and_then(|n| n.attr("effects"))
            .map(|a| &a.value)
        else {
            return false;
        };
        fx.iter()
            .filter_map(crate::realize::mob_effect)
            .any(|m| m.id == "minecraft:invisibility")
    }

    /// The entity element the entity element at `p` rides (docs/SCRIPT.md, "Riders"), if any.
    pub fn vehicle_of(&self, p: &Path) -> Option<Path> {
        self.tree.parent_where(p, |n| {
            matches!(
                n.kind,
                Kind::Vanilla {
                    registry: Registry::Entity,
                    ..
                }
            )
        })
    }

    /// The entity element that is placed, or made, for the entity element at `p`: the one at
    /// the bottom of what it rides, or itself.
    pub fn mount_of(&self, p: &Path) -> Path {
        let mut at = p.clone();
        while let Some(v) = self.vehicle_of(&at) {
            at = v;
        }
        at
    }

    /// The riders of entity element `p`, every level (for the runtime summoning it).
    pub fn riders_of(&self, p: &Path) -> Vec<Path> {
        let Some(n) = self.tree.node(p) else {
            return Vec::new();
        };
        let mut out = Vec::new();
        for r in crate::realize::riders(self.initial, n) {
            out.push(r.path.clone());
            out.extend(self.riders_of(&r.path));
        }
        out
    }

    /// Whether the entity element at `p` has many entities at runtime: a spawner's mob, or one
    /// a script spawns (`spawn_near`).
    pub fn is_template(&self, p: &Path) -> bool {
        self.is_entity(p)
            && (self
                .tree
                .parent_where(p, |n| n.kind == Kind::Native("spawner".into()))
                .is_some()
                || (1..p.0.len()).any(|i| super::tree::is_spawned(&Path(p.0[..i].to_vec()))))
    }

    /// The entity element `p` names: itself, or the entity a component placement is (its
    /// first entity, for `boss.wake()` written as `warden.boss`...).
    pub fn entity_of(&self, p: &Path) -> Option<Path> {
        if self.is_entity(p) {
            return Some(p.clone());
        }
        let n = self.tree.node(p)?;
        if !matches!(n.kind, Kind::Component { .. }) {
            return None;
        }
        n.walk()
            .into_iter()
            .find(|c| {
                matches!(
                    c.kind,
                    Kind::Vanilla {
                        registry: Registry::Entity,
                        ..
                    }
                )
            })
            .map(|c| c.path.clone())
    }

    /// `@s`'s entity id (in a dispatch running as the entity).
    pub fn eid_of_self(&self) -> Opnd {
        Opnd::Score(Holder {
            name: "@s".into(),
            obj: self.names.frame_obj("eid"),
        })
    }

    fn tag_of(&self, p: &Path) -> String {
        names::entity_tag(&self.names.ns, p)
    }

    /// The `execute` part selecting the entity (`as ...`, with a test for one of many). A
    /// selector doesn't find a dying mob, so a watched element's entities are reached through
    /// their riders (`on vehicle`), which still works while it dies: its `death` handlers play
    /// their effects where it fell.
    pub fn ent_context(&self, r: &EntRef) -> String {
        let eid = self.names.frame_obj("eid");
        let watched = r.path().is_some_and(|p| self.ents.watched.contains(p));
        match (r, watched) {
            (EntRef::Id(h), _) => format!(
                "as @e[tag={}] if score @s {eid} = {} {}",
                self.names.frame_tag("known"),
                h.name,
                h.obj
            ),
            (EntRef::One(p), false) => format!("as @e[tag={},limit=1]", self.tag_of(p)),
            (EntRef::One(p), true) => format!(
                "as @e[type=minecraft:marker,tag={},limit=1] on vehicle",
                self.watch_tag(p)
            ),
            (EntRef::Many(p, h), false) => format!(
                "as @e[tag={}] if score @s {eid} = {} {}",
                self.tag_of(p),
                h.name,
                h.obj
            ),
            (EntRef::Many(p, h), true) => format!(
                "as @e[type=minecraft:marker,tag={}] if score @s {eid} = {} {} on vehicle",
                self.watch_tag(p),
                h.name,
                h.obj
            ),
        }
    }

    /// `command` run as the entity, at its position.
    pub fn ent_run(&self, r: &EntRef, command: &str) -> String {
        format!("execute {} at @s run {command}", self.ent_context(r))
    }

    /// `command` run where `place` is (as whoever runs it).
    pub fn at_place(&self, place: &Place, command: &str) -> String {
        match place {
            Place::Fixed(p) => format!("execute positioned {} run {command}", cmd::pos(*p)),
            Place::Ent(r) => format!("execute {} at @s run {command}", self.ent_context(r)),
        }
    }

    /// `execute` subcommands that run where `place` is.
    pub fn place_context(&self, place: &Place) -> String {
        match place {
            Place::Fixed(p) => format!("positioned {}", cmd::pos(*p)),
            Place::Ent(e) => format!("{} at @s", self.ent_context(e)),
        }
    }

    /// The entity an expression names at runtime.
    pub fn ent_ref(&self, lx: &Lx<'_>, e: &Expr) -> Result<EntRef, Unsup> {
        let e = super::flow::expr::strip_opt(e);
        if let ExprKind::Name(n) = &e.kind {
            match lx
                .scope
                .iter()
                .rev()
                .find(|(x, _)| x == &n.name)
                .map(|(_, l)| l)
            {
                Some(Local::Ent(p, h)) => return Ok(EntRef::Many(p.clone(), h.clone())),
                Some(Local::AnyEnt(h)) => return Ok(EntRef::Id(h.clone())),
                _ => {}
            }
        }
        let p = self.elem_of(lx, e)?;
        let p = self
            .entity_of(&p)
            .ok_or_else(|| Unsup::new(e.span, format!("`{}` as an entity", self.src(e.span))))?;
        if self.is_template(&p) {
            return Err(Unsup::new(
                e.span,
                format!(
                    "`{}` (a spawner's mob) outside its own handlers",
                    self.src(e.span)
                ),
            ));
        }
        Ok(EntRef::One(p))
    }

    /// The entity an argument names when only the game knows which one it is: an attacker, one of
    /// a spawner's mobs. (An element placed in the map is an element, with a place of its own.)
    pub fn found_at_runtime(&self, lx: &Lx<'_>, e: &Expr) -> Option<EntRef> {
        self.ent_ref(lx, e)
            .ok()
            .filter(|r| !matches!(r, EntRef::One(_)))
    }

    /// Where an expression is: an entity's live position, else the element's spot.
    pub fn place_of(&self, lx: &Lx<'_>, e: &Expr) -> Result<Place, Unsup> {
        if let Ok(r) = self.ent_ref(lx, e) {
            return Ok(Place::Ent(r));
        }
        let p = self.elem_of(lx, e)?;
        Ok(Place::Fixed(self.tree.center(&p)))
    }

    /// Where an entity sent to the element `p` stands (feet level):
    /// - an entity: its spot;
    /// - something with rooms (a room, a floor, a building, a house component): a free cell on
    ///   the floor of its lowest rooms, nearest their middle; with none free, just inside the
    ///   building's front door;
    /// - something in a room (a prop): the free cell of that room nearest it;
    /// - anything else (an area, a prop outside): the road beside it (big things are solid).
    pub fn stand_spot(&self, p: &Path) -> [f64; 3] {
        let at = |b: BlockPos| [f64::from(b.x) + 0.5, f64::from(b.y), f64::from(b.z) + 0.5];
        if self.is_entity(p)
            && let Some((min, s)) = self.tree.own_box(p)
        {
            return [
                f64::from(min.x) + f64::from(s.w) / 2.0,
                f64::from(min.y),
                f64::from(min.z) + f64::from(s.d) / 2.0,
            ];
        }
        let mut rooms = self.tree.rooms_under(p);
        let mut near = None;
        if rooms.is_empty()
            && let Some(r) = self
                .tree
                .parent_where(p, |n| n.kind == Kind::Native("room".into()))
        {
            near = Some(self.tree.center(p));
            rooms = vec![r];
        }
        if !rooms.is_empty() {
            let near = near.unwrap_or_else(|| self.rooms_middle(&rooms));
            if let Some(b) = self.tree.free_spot(&rooms, near) {
                return at(b);
            }
            if let Some(b) = self.tree.door_spot(&rooms[0]) {
                return at(b);
            }
        }
        at(self.tree.road_spot(p))
    }

    /// The middle of the lowest of `rooms` together (a building's ground floor).
    fn rooms_middle(&self, rooms: &[Path]) -> [f64; 3] {
        let boxes: Vec<(BlockPos, crate::layout::Size3)> =
            rooms.iter().filter_map(|r| self.tree.own_box(r)).collect();
        let low = boxes.iter().map(|(m, _)| m.y).min().unwrap_or(0);
        let low: Vec<_> = boxes.iter().filter(|(m, _)| m.y == low).collect();
        let x0 = low.iter().map(|(m, _)| m.x).min().unwrap_or(0);
        let z0 = low.iter().map(|(m, _)| m.z).min().unwrap_or(0);
        let x1 = low.iter().map(|(m, s)| m.x + s.w).max().unwrap_or(0);
        let z1 = low.iter().map(|(m, s)| m.z + s.d).max().unwrap_or(0);
        [
            f64::from(x0 + x1) / 2.0,
            f64::from(low.first().map_or(0, |(m, _)| m.y)),
            f64::from(z0 + z1) / 2.0,
        ]
    }

    /// The room (or floor) an element is in.
    pub fn room_of(&self, p: &Path) -> Option<Path> {
        self.tree.parent_where(
            p,
            |n| matches!(&n.kind, Kind::Native(k) if k == "room" || k == "floor"),
        )
    }

    /// Spots along the inside of a room's edge (a block in from its walls), in a fixed order.
    pub fn edge_spots(&self, room: &Path) -> Vec<[f64; 3]> {
        let Some((min, s)) = self.tree.own_box(room) else {
            return Vec::new();
        };
        let (x0, x1) = (min.x + 1, min.x + s.w - 2);
        let (z0, z1) = (min.z + 1, min.z + s.d - 2);
        if x1 < x0 || z1 < z0 {
            return vec![self.stand_spot(room)];
        }
        let (xm, zm) = ((x0 + x1) / 2, (z0 + z1) / 2);
        let mut out: Vec<[f64; 3]> = Vec::new();
        for (x, z) in [
            (x0, z0),
            (xm, z0),
            (x1, z0),
            (x1, zm),
            (x1, z1),
            (xm, z1),
            (x0, z1),
            (x0, zm),
        ] {
            let p = [f64::from(x) + 0.5, f64::from(min.y), f64::from(z) + 0.5];
            if !out.contains(&p) {
                out.push(p);
            }
        }
        out
    }

    // --- fields -------------------------------------------------------------------------------

    /// `x.health`: its health now, rounded down (0 when it isn't there).
    /// `x.health`: the query (its `execute` context and command) and how a change is noticed.
    pub fn health_query(&self, r: &EntRef) -> (String, String, Seen) {
        let seen = match r {
            // The entity poll reads it every few ticks and announces a change.
            EntRef::One(p) => Seen::By(Source::Health(p.clone())),
            EntRef::Many(..) | EntRef::Id(_) => {
                Seen::Not(crate::check::fields::Unseen::OneOfMany("health"))
            }
        };
        (self.ent_context(r), cmd::health(), seen)
    }

    /// `x.alive`: an element's only entity hasn't died (a score the death poll sets, so it
    /// holds while the entity's chunk is unloaded); one of many is there and not dying.
    pub fn alive_read(&mut self, r: &EntRef) -> Alive {
        match r {
            EntRef::One(p) => {
                self.ents.watched.insert(p.clone());
                Alive::Dead(self.names.progress(p, "dead"))
            }
            EntRef::Many(..) | EntRef::Id(_) => Alive::Test(
                format!(
                    "{} unless entity @s[tag={}]",
                    self.ent_context(r),
                    self.names.frame_tag("dead")
                ),
                Seen::Not(crate::check::fields::Unseen::OneOfMany("alive")),
            ),
        }
    }

    // --- events -------------------------------------------------------------------------------

    /// Registers an element's entity and region events (from `element_events`): the dispatch
    /// functions that start the handlers. `false` for an event this module doesn't handle.
    pub fn entity_events(&mut self, n: &'a Instance) -> Vec<HandlerBinding> {
        // A rider's handlers (the checker says so where it is written as a tag; this catches
        // a component's root).
        if self.is_entity(&n.path) && self.vehicle_of(&n.path).is_some() {
            for b in &n.handlers {
                self.warn(
                    b.span,
                    format!(
                        "`on:{}` on an entity riding another isn't supported yet",
                        b.event
                    ),
                    Some("bind the event on the entity it rides; this handler never runs".into()),
                );
            }
            return Vec::new();
        }
        let mut rest = Vec::new();
        let mut by_event: BTreeMap<String, Vec<HandlerBinding>> = BTreeMap::new();
        for b in &n.handlers {
            if ENTITY_EVENTS.contains(&b.event.as_str())
                || REGION_EVENTS.contains(&b.event.as_str())
            {
                by_event.entry(b.event.clone()).or_default().push(b.clone());
            } else {
                rest.push(b.clone());
            }
        }
        for (event, bs) in by_event {
            let is_entity_event = ENTITY_EVENTS.contains(&event.as_str());
            if is_entity_event && !self.is_entity(&n.path) {
                for b in &bs {
                    self.warn(
                        b.span,
                        format!("`on:{event}` is an event of entities; this element isn't one"),
                        Some("this handler never runs (`enter`/`leave` are for rooms, floors and areas)".into()),
                    );
                }
                continue;
            }
            if !is_entity_event && self.tree.own_box(&n.path).is_none() {
                for b in &bs {
                    self.warn(
                        b.span,
                        format!("`on:{event}` on an element that takes no place in the world"),
                        Some("this handler never runs".into()),
                    );
                }
                continue;
            }
            let id = self.dispatch_fn(n, &event, &bs, is_entity_event);
            self.ents
                .dispatch
                .insert((n.path.clone(), event.clone()), id);
            match event.as_str() {
                "hurt" | "death" => {
                    self.ents.watched.insert(n.path.clone());
                }
                "tick" => {
                    let period = match n.attr("tick").map(|a| self.initial.value(&a.value)) {
                        Some(Value::Duration(t)) if t > 0 => u32::try_from(t).unwrap_or(u32::MAX),
                        _ => {
                            self.warn(
                                bs[0].span,
                                "`on:tick` without a `tick={...}` period: it runs every second"
                                    .into(),
                                Some("write how often, e.g. `tick={2s}`".into()),
                            );
                            20
                        }
                    };
                    self.ents
                        .ticking
                        .entry(period)
                        .or_default()
                        .push(n.path.clone());
                }
                "enter" | "leave" if !self.ents.regions.contains(&n.path) => {
                    self.ents.regions.push(n.path.clone());
                }
                _ => {}
            }
        }
        rest
    }

    /// `<element>.on.<event>`: starts every handler bound to the event, as the entity (entity
    /// events) or the player (region events) running it.
    fn dispatch_fn(
        &mut self,
        n: &Instance,
        event: &str,
        bs: &[HandlerBinding],
        entity_event: bool,
    ) -> ResourceId {
        let elem = names::fn_path(&n.path);
        let id = self.names.id(&format!("{elem}.on.{event}"));
        let mut f = Function::new();
        let attacked = event == "hurt" || event == "death";
        f.comment(&format!(
            "`{event}` of <{}> ({}): runs as the {}.",
            n.tag,
            self.loc(n.span),
            if attacked {
                "attacker if it is a player, else the entity (`sys/ent/attacker` set `by`)"
            } else if entity_event {
                "entity"
            } else {
                "player"
            }
        ));
        // What the handlers may take after the element (check::events::builtin_values).
        let (own, values) = if attacked {
            let mut v = vec![(Opnd::Score(self.names.sys("by")), Num::Int)];
            if event == "hurt" {
                v.push((Opnd::Score(self.names.sys("hp_lost")), Num::Real));
            }
            (Some(Opnd::Score(self.names.sys("ent_eid"))), v)
        } else if entity_event {
            (Some(self.eid_of_self()), Vec::new())
        } else {
            (None, Vec::new())
        };
        let names = self.names.clone();
        for b in bs {
            let r = Receiver::Bound {
                owner: b.owner.clone(),
                func: b.func.clone(),
                firing: n.path.clone(),
                span: b.span,
            };
            match self.receiver_call_as(&r, &values, b.span, own.clone()) {
                Ok((key, args)) => {
                    f.comment(&format!(
                        "on:{event}={{{}}}  ({})",
                        b.func,
                        self.loc(b.span)
                    ));
                    self.start_unit(&names, &mut f, &key, &args, true);
                    if let Some(u) = self.units.get(&key) {
                        self.handlers.push(HandlerInfo {
                            event: event.to_string(),
                            element: n.path.clone(),
                            function: u.id.clone(),
                        });
                    }
                }
                Err(u) => self.warn(
                    u.span,
                    format!("{} isn't supported as a handler at runtime yet", u.what),
                    Some("this handler never runs in the compiled map".into()),
                ),
            }
        }
        f.cmd(cmd::return_value(1));
        self.emit_fn(id.clone(), f);
        self.top_level.push(id.clone());
        id
    }

    /// The boss bars and speed setups of every entity element (before units compile, so
    /// `wake()` knows the bars).
    pub fn entity_setup(&mut self) {
        let nodes: Vec<&'a Instance> = self.tree.nodes.values().copied().collect();
        for n in nodes {
            if !self.is_entity(&n.path) {
                continue;
            }
            let bossbar = n.attr("bossbar").map(|a| self.initial.value(&a.value));
            let speed = n.attr("speed").map(|a| self.initial.value(&a.value));
            if let Some(Value::Enum {
                variant: colour, ..
            }) = bossbar
            {
                let colour = if cmd::BOSSBAR_COLOURS.contains(&colour.as_str()) {
                    colour
                } else {
                    let span = n.attr("bossbar").and_then(|a| a.span).unwrap_or(n.span);
                    self.warn(
                        span,
                        format!("`{colour}` isn't a boss bar colour; this one is white"),
                        Some(format!("colours: {}", cmd::BOSSBAR_COLOURS.join(", "))),
                    );
                    "white".into()
                };
                let id = self.names.id(&names::fn_path(&n.path)).to_string();
                self.ents.bossbars.insert(n.path.clone(), (id, colour));
                self.ents.watched.insert(n.path.clone());
            }
            if matches!(speed, Some(Value::Real(_) | Value::Int(_))) {
                self.ents.init.insert(n.path.clone());
            }
        }
    }

    // --- methods ------------------------------------------------------------------------------

    /// `x.wake()`: AI on and hurtable (unless written `ai={false}`, `invulnerable`), its boss
    /// bar shown.
    /// The boss bar of the element an entity is, if it has one.
    pub fn bossbar_of(&self, r: &EntRef) -> Option<String> {
        r.path()
            .and_then(|p| self.ents.bossbars.get(p))
            .map(|(id, _)| id.clone())
    }

    pub fn wake_cmds(&self, r: &EntRef) -> Vec<String> {
        let n = r.path().and_then(|p| self.tree.node(p));
        let flag = |a: &str| {
            n.and_then(|n| n.attr(a))
                .map(|a| self.initial.value(&a.value))
        };
        let no_ai = flag("ai") == Some(Value::Bool(false));
        let invulnerable = flag("invulnerable") == Some(Value::Bool(true));
        let mut out = vec![self.ent_run(r, &cmd::wake_self(no_ai, invulnerable))];
        // A reactive `ai` or `invulnerable`: as the markup gives it now (docs/SCRIPT.md,
        // "Entity settings").
        let mut runs: Vec<String> = Vec::new();
        for field in ["ai", "invulnerable"] {
            if let Some(run) = r.path().and_then(|p| self.reapply_field(p, field))
                && !runs.contains(&run)
            {
                out.push(self.ent_run(r, &run));
                runs.push(run);
            }
        }
        if let Some((id, _)) = r.path().and_then(|p| self.ents.bossbars.get(p)) {
            out.push(cmd::bossbar_set(id, "visible", "true"));
        }
        out
    }

    /// `sys/stand`: as an entity the runtime just summoned or teleported, where it is: onto a
    /// bed, slab or carpet under it, as realize stands the initial world's entities
    /// ([`cmd::stand_lines`]).
    pub fn stand_fn(&mut self) -> ResourceId {
        let id = self.names.id("sys/stand");
        if !self.out.contains_key(&id) {
            let mut f = Function::new();
            f.comment("As an entity the runtime just placed: onto a bed, slab or carpet in its cell or under it.");
            for l in cmd::stand_lines() {
                f.cmd(l);
            }
            self.emit_fn(id.clone(), f);
        }
        id
    }

    /// The click box over an entity, as a selector.
    fn click_box(&self, r: &EntRef) -> Option<String> {
        let EntRef::One(p) = r else {
            return None;
        };
        let i = self.interactions.iter().find(|i| &i.path == p)?;
        Some(format!("@e[type=minecraft:interaction,tag={}]", i.tag))
    }

    /// `x.teleport_to(e)` for an entity found at runtime: to where it is now, with `x`'s click box.
    pub fn teleport_to_ent(&self, r: &EntRef, at: &EntRef) -> Vec<String> {
        let at = format!("execute {} at @s", self.ent_context(at));
        let mut v = vec![format!("{at} {} run tp @s ~ ~ ~", self.ent_context(r))];
        if let Some(b) = self.click_box(r) {
            v.push(format!("{at} as {b} run tp @s ~ ~ ~"));
        }
        v
    }

    /// `x.teleport_to(...)` to one of `spots` (random among several), with its click box.
    pub fn teleport_cmds(&mut self, r: &EntRef, spots: &[[f64; 3]]) -> Vec<String> {
        let click = self.click_box(r);
        let stand = cmd::call(&self.stand_fn().to_string());
        let one = |c: &Compiler<'_>, at: [f64; 3]| {
            let mut v = vec![c.ent_run(r, &cmd::tp("@s", at)), c.ent_run(r, &stand)];
            if let Some(b) = &click {
                v.push(cmd::tp(b, at));
                v.push(format!("execute as {b} at @s run {stand}"));
            }
            v
        };
        match spots {
            [] => Vec::new(),
            [at] => one(self, *at),
            many => {
                let t = self.names.sys("pick");
                let mut out = vec![cmd::store_result(
                    &t.name,
                    &t.obj,
                    &cmd::random_value(0, many.len() as i32 - 1),
                )];
                for (i, at) in many.iter().enumerate() {
                    let cond = cmd::matches(&t.name, &t.obj, &i.to_string());
                    for c in one(self, *at) {
                        out.push(cmd::when(&cond, &c));
                    }
                }
                out
            }
        }
    }

    // --- the runtime, after every unit is compiled -------------------------------------------

    /// The polls, per-element watch/death/born/init functions, boss bars and their load lines.
    pub fn entity_runtime(&mut self) {
        self.riders_poll();
        let names = self.names.clone();
        let mut load = Function::new();
        let any = !self.ents.watched.is_empty()
            || !self.ents.ticking.is_empty()
            || !self.ents.summoned.is_empty()
            || !self.ents.regions.is_empty()
            || !self.ents.rooms.is_empty()
            || self.ents.all_rooms
            || !self.ents.init.is_empty()
            || !self.roaming().is_empty();
        if !any {
            return;
        }
        load.comment("Entities (docs/SCRIPT.md, \"Entities\"): ids, health, polls.");
        for o in ["eid", "hp"] {
            load.cmd(cmd::objective_add(&names.frame_obj(o)));
        }
        if self.ents.all_rooms {
            let root = self.tree.root.path.clone();
            self.ents.rooms.extend(self.tree.rooms_under(&root));
        }
        if !self.ents.rooms.is_empty() {
            load.cmd(cmd::objective_add(&self.room_obj()));
            for p in self.ents.rooms.clone() {
                if !self.ents.regions.contains(&p) {
                    self.ents.regions.push(p);
                }
            }
        }
        self.watch_poll(&mut load);
        self.tick_polls();
        self.init_poll();
        self.region_poll();
        self.follow_poll();
        for p in self.ents.summoned.clone() {
            self.born_fn(&p);
        }
        self.load.extend(&load);
    }

    /// `sys/ent/riders`: an entity written riding another (tag [`crate::realize::rider_tag`])
    /// goes when its vehicle has died or is gone: a name over a mob goes with it. A dismounted
    /// rider stays in the world, and a dying mob keeps its riders until it is removed.
    fn riders_poll(&mut self) {
        let any = self
            .tree
            .nodes
            .keys()
            .any(|p| self.is_entity(p) && self.vehicle_of(p).is_some());
        if !any {
            return;
        }
        let id = self.names.id("sys/ent/rider");
        let mut f = Function::new();
        f.comment("As a rider: it stays while it rides something that hasn't died.");
        f.cmd(format!(
            "execute on vehicle {} run {}",
            cmd::unless_dead_self(),
            cmd::return_value(1)
        ));
        f.cmd(cmd::kill_self());
        f.cmd(cmd::return_value(0));
        self.emit_fn(id.clone(), f);
        let mut poll = Function::new();
        poll.comment(&format!(
            "Every {RIDER_TICKS} ticks: riders whose vehicle died or is gone go too."
        ));
        poll.cmd(format!(
            "execute as @e[tag={}] run {}",
            crate::realize::rider_tag(&self.names.ns),
            cmd::call(&id.to_string())
        ));
        self.timer("sys/ent/riders", RIDER_TICKS, poll);
    }

    /// A periodic job ([`super::timers`]) from a function: its comment lines say what it
    /// does, and each command is one entry.
    fn timer(&mut self, path: &str, every: u32, f: Function) {
        let mut what = Vec::new();
        let mut entries = Vec::new();
        for l in f.lines() {
            if let Some(c) = l.strip_prefix('#') {
                what.push(c.trim_start().to_string());
            } else if !l.is_empty() {
                entries.push(vec![l.clone()]);
            }
        }
        self.add_timer(path, every, &what.join("\n"), entries);
    }

    /// `sys/ent/watch`: every watched entity's health, as `hurt`, `death` and boss bars.
    fn watch_poll(&mut self, load: &mut Function) {
        if self.ents.watched.is_empty() {
            return;
        }
        let mut poll = Function::new();
        poll.comment(&format!(
            "Every {WATCH_TICKS} ticks: each watched entity's health (hurt, death, boss bars)."
        ));
        for (p, (id, colour)) in self.ents.bossbars.clone() {
            let n = self.tree.node(&p);
            let name = n
                .and_then(|n| n.attr("name"))
                .map(|a| self.initial.value(&a.value));
            let name = match name.as_ref().and_then(Value::rich) {
                Some(r) => r,
                None => vec![crate::syntax::rich::Rich::Text(
                    n.map(|n| n.tag.clone()).unwrap_or_default(),
                )],
            };
            let t = self.names.sys("bar");
            load.cmd(format!(
                "execute store success score {} {} run {}",
                t.name,
                t.obj,
                cmd::bossbar_add(&id, &cmd::rich_component(&name))
            ));
            let dormant = matches!(
                n.and_then(|n| n.attr("dormant"))
                    .map(|a| self.initial.value(&a.value)),
                Some(Value::Bool(true))
            );
            if dormant {
                load.cmd(cmd::when(
                    &cmd::matches(&t.name, &t.obj, "1"),
                    &cmd::bossbar_set(&id, "visible", "false"),
                ));
            }
            load.cmd(cmd::bossbar_set(&id, "color", &colour));
            if let Some(Value::Int(h)) = n
                .and_then(|n| n.attr("max_health"))
                .map(|a| self.initial.value(&a.value))
            {
                load.cmd(cmd::bossbar_set(&id, "max", &(h.max(1) * 100).to_string()));
            }
        }
        for p in self.ents.watched.clone() {
            let w = self.watch_fn(&p);
            // As each rider: its mob (alive or dying), else it is left over.
            let ride = self.names.id(&format!("{}.ride", names::fn_path(&p)));
            let mut g = Function::new();
            g.comment(&format!(
                "As the rider of a <{p}>: watch its mob; a rider without one goes."
            ));
            g.cmd(format!(
                "execute on vehicle at @s run {}",
                cmd::return_run(&cmd::call(&w.to_string()))
            ));
            g.cmd(cmd::kill_self());
            g.cmd(cmd::return_value(0));
            self.emit_fn(ride.clone(), g);
            poll.cmd(format!(
                "execute as @e[type=minecraft:marker,tag={}] run {}",
                self.watch_tag(&p),
                cmd::call(&ride.to_string())
            ));
        }
        self.timer("sys/ent/watch", WATCH_TICKS, poll);
    }

    /// `<element>.watch`, as one of its entities: hurt, boss bar, death.
    fn watch_fn(&mut self, p: &Path) -> ResourceId {
        let elem = names::fn_path(p);
        let id = self.names.id(&format!("{elem}.watch"));
        let hp = self.names.frame_obj("hp");
        let now = self.names.sys("hp");
        let mut f = Function::new();
        f.comment(&format!(
            "<{p}>: its health now (hundredths), against the last poll's."
        ));
        f.cmd(cmd::when(
            &format!("if entity @s[tag={}]", self.names.frame_tag("dead")),
            &cmd::return_value(0),
        ));
        f.cmd(cmd::store_result(
            &now.name,
            &now.obj,
            &cmd::health_hundredths(),
        ));
        let bar = self.ents.bossbars.get(p).cloned();
        if let Some((bar, _)) = &bar {
            f.comment("First seen: the boss bar's full value.");
            f.cmd(format!(
                "execute {} {} run scoreboard players get {} {}",
                cmd::unset("@s", &hp),
                cmd::store_bossbar(bar, "max"),
                now.name,
                now.obj
            ));
        }
        if let Some(ws) = self.ents.health_watchers.get(p).cloned() {
            // Reactive values reading its health (docs/SCRIPT.md, "Reactive sources"): when it
            // differs from the last poll's, or is seen for the first time.
            let changed = self.names.id(&format!("{elem}.health"));
            let mut g = Function::new();
            g.comment(&format!(
                "<{p}>'s health changed: what reads it is computed again."
            ));
            Self::call_watchers(&mut g, &ws);
            g.cmd(cmd::return_value(1));
            self.emit_fn(changed.clone(), g);
            f.cmd(cmd::when(
                &cmd::not_compare("@s", &hp, "=", &now.name, &now.obj),
                &cmd::call(&changed.to_string()),
            ));
        }
        f.cmd(cmd::when(
            &cmd::unset("@s", &hp),
            &cmd::score_op("@s", &hp, "=", &now.name, &now.obj),
        ));
        if let Some(d) = self.ents.dispatch.get(&(p.clone(), "hurt".into())).cloned() {
            let hurt = self.names.id(&format!("{elem}.hurt"));
            let lost = self.names.sys("hp_lost");
            let mut g = Function::new();
            g.comment(&format!(
                "<{p}> lost health: how much (`amount`), who did it (`by`), then `hurt`."
            ));
            g.cmd(cmd::score_op(&lost.name, &lost.obj, "=", "@s", &hp));
            g.cmd(cmd::score_op(
                &lost.name, &lost.obj, "-=", &now.name, &now.obj,
            ));
            for line in self.as_attacker(&d) {
                g.cmd(line);
            }
            g.cmd(cmd::return_value(1));
            self.emit_fn(hurt.clone(), g);
            f.cmd(cmd::when(
                &cmd::compare(&now.name, &now.obj, "<", "@s", &hp),
                &cmd::call(&hurt.to_string()),
            ));
        }
        f.cmd(cmd::score_op("@s", &hp, "=", &now.name, &now.obj));
        if let Some((bar, _)) = &bar {
            f.cmd(format!(
                "execute {} run scoreboard players get {} {}",
                cmd::store_bossbar(bar, "value"),
                now.name,
                now.obj
            ));
            f.cmd(cmd::bossbar_set(
                bar,
                "players",
                &cmd::players_within(BOSSBAR_RADIUS),
            ));
        }
        let died = self.died_fn(p);
        f.cmd(cmd::when(
            &cmd::matches(&now.name, &now.obj, "..0"),
            &cmd::call(&died.to_string()),
        ));
        f.cmd(cmd::return_value(1));
        self.emit_fn(id.clone(), f);
        id
    }

    /// As an entity that was hurt: who attacked it (`by`; `sys/ent/attacker`), then `dispatch`
    /// as the attacker if it is a player (so `player` is them), else as the entity.
    fn as_attacker(&mut self, dispatch: &ResourceId) -> Vec<String> {
        let attacker = self.attacker_fn();
        let is_player = self.names.sys("by_player");
        vec![
            cmd::call(&attacker.to_string()),
            format!(
                "execute {} on attacker run {}",
                cmd::matches(&is_player.name, &is_player.obj, "1"),
                cmd::call(&dispatch.to_string())
            ),
            cmd::when(
                &cmd::not_matches(&is_player.name, &is_player.obj, "1"),
                &cmd::call(&dispatch.to_string()),
            ),
        ]
    }

    /// `sys/ent/attacker`, as an entity that was hurt: its own id into `#sys.ent_eid`, and its
    /// attacker's (`execute on attacker`: the last mob or player that hurt it, for a while
    /// after) into `#sys.by`, 0 for none; `#sys.by_player` says whether that is a player. The
    /// attacker gets an id if it has none, and the tag `<ns>.known` that `by` is found by.
    fn attacker_fn(&mut self) -> ResourceId {
        let id = self.names.id("sys/ent/attacker");
        if self.out.contains_key(&id) {
            return id;
        }
        let eid = self.names.frame_obj("eid");
        let (by, by_player, own, eids) = (
            self.names.sys("by"),
            self.names.sys("by_player"),
            self.names.sys("ent_eid"),
            self.names.sys("eids"),
        );
        let mut f = Function::new();
        f.comment("As an entity that was hurt: its id, and who attacked it (`by`; 0: nobody).");
        f.cmd(cmd::score_set(&by.name, &by.obj, 0));
        f.cmd(cmd::score_set(&by_player.name, &by_player.obj, 0));
        f.cmd(cmd::score_op(&own.name, &own.obj, "=", "@s", &eid));
        let mark = self.names.id("sys/ent/attacker_id");
        f.cmd(format!(
            "execute on attacker run {}",
            cmd::call(&mark.to_string())
        ));
        f.cmd(cmd::return_value(1));
        self.emit_fn(id.clone(), f);
        let mut g = Function::new();
        g.comment("As the attacker: an id if it has none, the tag `by` is found by.");
        g.cmd(cmd::when(
            &cmd::unset("@s", &eid),
            &cmd::score_add(&eids.name, &eids.obj, 1),
        ));
        g.cmd(cmd::when(
            &cmd::unset("@s", &eid),
            &cmd::score_op("@s", &eid, "=", &eids.name, &eids.obj),
        ));
        g.cmd(cmd::tag_add("@s", &self.names.frame_tag("known")));
        g.cmd(cmd::score_op(&by.name, &by.obj, "=", "@s", &eid));
        g.cmd(cmd::when(
            &format!("if entity {}", cmd::SELF_PLAYER),
            &cmd::score_set(&by_player.name, &by_player.obj, 1),
        ));
        g.cmd(cmd::return_value(1));
        self.emit_fn(mark, g);
        id
    }

    /// `<element>.died`, as one of its entities when its health runs out: marked dead, its
    /// boss bar hidden, its drops, then the `death` handlers.
    fn died_fn(&mut self, p: &Path) -> ResourceId {
        let elem = names::fn_path(p);
        let id = self.names.id(&format!("{elem}.died"));
        let mut f = Function::new();
        f.comment(&format!("<{p}> died."));
        f.cmd(cmd::tag_add("@s", &self.names.frame_tag("dead")));
        if !self.is_template(p) {
            let h = self.names.progress(p, "dead");
            f.cmd(cmd::score_set(&h.name, &h.obj, 1));
            // Reactive values reading `.alive` (docs/SCRIPT.md, "Reactive sources").
            if let Some(ws) = self.watchers.get(&h) {
                Self::call_watchers(&mut f, ws);
            }
        }
        if let Some((bar, _)) = self.ents.bossbars.get(p) {
            f.cmd(cmd::bossbar_set(bar, "visible", "false"));
        }
        self.drops(p, &mut f);
        if let Some(d) = self
            .ents
            .dispatch
            .get(&(p.clone(), "death".into()))
            .cloned()
        {
            for line in self.as_attacker(&d) {
                f.cmd(line);
            }
        }
        f.cmd(cmd::return_value(1));
        self.emit_fn(id.clone(), f);
        id
    }

    /// The element's `<drop>`s, as the dying entity: each item with its `chance`; `share="each"`
    /// drops one per player within 32 blocks that only they can pick up,
    /// `share="one"` a single one.
    ///
    /// Reactive `{% if %}`s around and in the drops are decided at the death: the look the
    /// state gives then (`script::sinks`), each look's drops under its number.
    fn drops(&mut self, p: &Path, f: &mut Function) {
        let Some(n) = self.tree.node(p) else {
            return;
        };
        let looks = self.drop_looks(n).unwrap_or_else(super::sinks::Looks::one);
        let at = self.names.progress(p, "dlook");
        if looks.varies() {
            f.comment("Which drops: decided now.");
            self.emit_look(f, &looks, &at);
        }
        let mut k = 0;
        for look in 0..looks.count {
            let init = self.initial_of(&looks, look);
            let lines = self.drops_in(p, n, &init, &mut k);
            for l in lines {
                if looks.varies() {
                    f.cmd(cmd::when(
                        &cmd::matches(&at.name, &at.obj, &look.to_string()),
                        &l,
                    ));
                } else {
                    f.cmd(l);
                }
            }
        }
    }

    /// The drops of entity `n` (element `p`) as `init` has them; `k` numbers their functions.
    fn drops_in(
        &mut self,
        p: &Path,
        n: &Instance,
        init: &crate::reactive::Initial,
        k: &mut usize,
    ) -> Vec<String> {
        let tag = self.names.frame_tag("drop");
        let mut out = Vec::new();
        for d in init.children(n) {
            if d.kind != Kind::Native("drop".into()) {
                continue;
            }
            let chance = match d.attr("chance").map(|a| init.value(&a.value)) {
                Some(Value::Real(x)) => x.0,
                Some(Value::Int(i)) => i.saturating_mul(100),
                _ => 100,
            };
            if chance <= 0 {
                continue;
            }
            let one = matches!(
                d.attr("share").map(|a| init.value(&a.value)),
                Some(Value::Enum { variant, .. }) if variant == "one"
            );
            for item in init.children(d) {
                let Some(stack) = crate::items::stack(init, item) else {
                    continue;
                };
                *k += 1;
                let summon = cmd::summon_item_here(&stack, &tag);
                let lines: Vec<String> = if one {
                    vec![summon, cmd::tag_remove(&format!("@e[tag={tag}]"), &tag)]
                } else {
                    // One per player near, owned by them.
                    let fid = self.names.id(&format!("{}.drop{k}", names::fn_path(p)));
                    let mut g = Function::new();
                    g.comment(&format!(
                        "A drop of <{p}> for this player (where the mob died)."
                    ));
                    g.cmd(summon);
                    g.cmd(cmd::item_owner_self(&format!(
                        "@e[type=minecraft:item,tag={tag},distance=..2,limit=1]"
                    )));
                    g.cmd(cmd::tag_remove(&format!("@e[tag={tag}]"), &tag));
                    g.cmd(cmd::return_value(1));
                    self.emit_fn(fid.clone(), g);
                    vec![format!(
                        "execute as {} run {}",
                        cmd::players_within(32),
                        cmd::call(&fid.to_string())
                    )]
                };
                if chance >= 100 {
                    out.extend(lines);
                } else {
                    let r = self.names.sys("roll");
                    out.push(cmd::store_result(
                        &r.name,
                        &r.obj,
                        &cmd::random_value(0, 99),
                    ));
                    let cond = cmd::matches(&r.name, &r.obj, &format!("..{}", chance - 1));
                    out.extend(lines.iter().map(|l| cmd::when(&cond, l)));
                }
            }
        }
        out
    }

    /// `sys/ent/tick<n>`: `on:tick` of every element with period `n`, as each of its entities.
    fn tick_polls(&mut self) {
        let dead = self.names.frame_tag("dead");
        for (period, elems) in self.ents.ticking.clone() {
            let mut f = Function::new();
            f.comment(&format!(
                "Every {period} ticks: `on:tick` of these elements."
            ));
            for p in elems {
                if let Some(d) = self.ents.dispatch.get(&(p.clone(), "tick".into())) {
                    f.cmd(format!(
                        "execute as @e[tag={},tag=!{dead}] at @s run {}",
                        self.tag_of(&p),
                        cmd::call(&d.to_string())
                    ));
                }
            }
            self.timer(&format!("sys/ent/tick{period}"), period, f);
        }
    }

    /// `sys/ent/init`: sets up entities of the initial world (and reactive ones) that wait
    /// for it (tag `<ns>.init`); spawned ones are set up as they are born.
    fn init_poll(&mut self) {
        if self.ents.init.is_empty() {
            return;
        }
        let init = crate::realize::init_tag(&self.names.ns);
        let mut f = Function::new();
        f.comment(&format!(
            "Every {INIT_TICKS} ticks: entities waiting to be set up."
        ));
        for p in self.ents.init.clone() {
            let id = self.init_fn(&p);
            f.cmd(format!(
                "execute as @e[tag={init},tag={}] run {}",
                self.tag_of(&p),
                cmd::call(&id.to_string())
            ));
        }
        self.timer("sys/ent/init", INIT_TICKS, f);
    }

    /// `<element>.init`, as one of its entities: its speed.
    fn init_fn(&mut self, p: &Path) -> ResourceId {
        let id = self.names.id(&format!("{}.init", names::fn_path(p)));
        if self.out.contains_key(&id) {
            return id;
        }
        let mut f = Function::new();
        f.comment(&format!("<{p}>: set up as it first appears."));
        f.cmd(cmd::tag_remove(
            "@s",
            &crate::realize::init_tag(&self.names.ns),
        ));
        let speed = self
            .tree
            .node(p)
            .and_then(|n| n.attr("speed"))
            .map(|a| self.initial.value(&a.value));
        let factor = match speed {
            Some(Value::Real(x)) => Some(x.0),
            Some(Value::Int(i)) => Some(i.saturating_mul(100)),
            _ => None,
        };
        if let Some(run) = self.reapply_field(p, "speed") {
            // A reactive speed: as the state gives it now.
            f.cmd(run);
        } else if let Some(x) = factor {
            let m = self.names.id("speed").to_string();
            f.cmd(cmd::speed_self(&m, x));
        }
        f.cmd(cmd::return_value(1));
        self.emit_fn(id.clone(), f);
        id
    }

    /// `<template>.summon` (where the command runs: a new entity of the template, born at once)
    /// and `<template>.born` (as it: id, setup, `spawn` handlers).
    pub fn summon_id(&mut self, p: &Path) -> ResourceId {
        self.ents.summoned.insert(p.clone());
        self.names.id(&format!("{}.summon", names::fn_path(p)))
    }

    fn born_fn(&mut self, p: &Path) {
        let Some(n) = self.tree.node(p) else {
            return;
        };
        let elem = names::fn_path(p);
        let fresh = self.names.frame_tag("fresh");
        let mut diags = Vec::new();
        let Some(mut e) = crate::realize::make_entity(
            self.initial,
            n,
            BlockPos::new(0, 0, 0),
            crate::world::Turn::NONE,
            0,
            &self.names.ns,
            &mut diags,
        ) else {
            return;
        };
        self.diags.extend(diags);
        e.tags.push(self.names.frame_tag("mob"));
        e.tags.push(fresh.clone());
        // A spawner's mobs carry its tag, and the tags of the reactive `{% if %}`s around it
        // (so they go when it does).
        if let Some(sp) = self
            .tree
            .parent_where(p, |n| n.kind == Kind::Native("spawner".into()))
        {
            e.tags.push(self.spawner_tag(&sp));
            let within = self.switches.within(&sp);
            e.tags.extend(self.switch_tags(&within));
        }
        // Made by `spawn_near` under a reactive `{% if %}` case: its tag, so it goes with it.
        let spawned = self.spawned_tags(p);
        e.tags.extend(spawned.iter().cloned());
        if self.ents.watched.contains(p) {
            let within = self
                .tree
                .parent_where(p, |n| n.kind == Kind::Native("spawner".into()))
                .map(|sp| self.switches.within(&sp))
                .unwrap_or_default();
            let mut tags = self.switch_tags(&within);
            tags.extend(spawned);
            e.passengers.push(self.rider(p, &tags));
        }
        let born = self.names.id(&format!("{elem}.born"));
        let mut f = Function::new();
        f.comment(&format!(
            "A new <{}> ({}) where this runs.",
            n.tag,
            self.loc(n.span)
        ));
        f.cmd(cmd::summon_here(&e));
        f.cmd(format!(
            "execute as @e[tag={fresh},distance=..1,limit=1] run {}",
            cmd::call(&born.to_string())
        ));
        f.cmd(cmd::return_value(1));
        self.emit_fn(self.names.id(&format!("{elem}.summon")), f);

        let mut f = Function::new();
        f.comment(&format!(
            "As a new <{}>: its id, its setup, its `spawn` handlers.",
            n.tag
        ));
        f.cmd(cmd::tag_remove("@s", &fresh));
        let stand = self.stand_fn();
        f.cmd(format!(
            "execute at @s run {}",
            cmd::call(&stand.to_string())
        ));
        let eids = self.names.sys("eids");
        f.cmd(cmd::score_add(&eids.name, &eids.obj, 1));
        f.cmd(cmd::score_op(
            "@s",
            &self.names.frame_obj("eid"),
            "=",
            &eids.name,
            &eids.obj,
        ));
        if self.ents.watched.contains(p) {
            f.cmd(format!(
                "execute on passengers run {}",
                cmd::score_op(
                    "@s",
                    &self.names.frame_obj("eid"),
                    "=",
                    &eids.name,
                    &eids.obj
                )
            ));
        }
        if self.ents.init.contains(p) {
            let id = self.init_fn(p);
            f.cmd(cmd::call(&id.to_string()));
        }
        // Its re-applied values (name, data, equipment) in the look the state gives now.
        if let Some(l) = self.reapply_self(p) {
            f.cmd(l);
        }
        // And its riders'.
        for l in self.reapply_riders(p) {
            f.cmd(l);
        }
        if let Some(d) = self.ents.dispatch.get(&(p.clone(), "spawn".into())) {
            f.cmd(format!("execute at @s run {}", cmd::call(&d.to_string())));
        }
        f.cmd(cmd::return_value(1));
        self.emit_fn(born, f);
    }

    /// The tag on the marker riding each watched entity: `<ns>.watch.<element path>`. A
    /// selector doesn't find a dying mob (its health is 0), but its rider is still there and
    /// `execute on vehicle` reaches it [SERVER], so the poll goes through the riders.
    pub fn watch_tag(&self, p: &Path) -> String {
        format!(
            "{}.watch.{}",
            self.names.ns,
            names::fn_path(p).replace('/', ".")
        )
    }

    /// The marker riding a watched entity of element `p` (`more`: the tags of the reactive
    /// `{% if %}`s around it, so it goes with its mob).
    pub fn rider(&self, p: &Path, more: &[String]) -> crate::world::Entity {
        let mut m = crate::world::Entity::new("marker", [0.0; 3], 0)
            .tagged(&self.names.ns)
            .tagged(&self.watch_tag(p));
        m.tags.extend(more.iter().cloned());
        m
    }

    /// The tag on a spawner's mobs: `<ns>.sp.<spawner path>`.
    pub fn spawner_tag(&self, sp: &Path) -> String {
        format!(
            "{}.sp.{}",
            self.names.ns,
            names::fn_path(sp).replace('/', ".")
        )
    }

    /// Click boxes of entities that move about by themselves (not `ai={false}`; a dormant one
    /// once woken): (box tag, entity element).
    fn roaming(&self) -> Vec<(String, Path)> {
        self.interactions
            .iter()
            .filter(|i| {
                self.tree.node(&i.path).is_some_and(|n| {
                    self.is_entity(&n.path)
                        && n.attr("ai").map(|a| self.initial.value(&a.value))
                            != Some(Value::Bool(false))
                })
            })
            .map(|i| (i.tag.clone(), i.path.clone()))
            .collect()
    }

    /// `sys/ent/follow`: the click boxes of roaming entities go where they are.
    fn follow_poll(&mut self) {
        let roaming = self.roaming();
        if roaming.is_empty() {
            return;
        }
        let mut f = Function::new();
        f.comment(&format!(
            "Every {REGION_TICKS} ticks: click boxes follow the entities that roam."
        ));
        for (tag, p) in roaming {
            f.cmd(format!(
                "execute as @e[type=minecraft:interaction,tag={tag}] at @e[tag={},limit=1] run tp @s ~ ~ ~",
                self.tag_of(&p)
            ));
        }
        self.timer("sys/ent/follow", REGION_TICKS, f);
    }

    /// `sys/regions`: players stepping into or out of the boxes of elements with `enter` /
    /// `leave` handlers. Nobody is in an element a reactive `{% if %}` hides
    /// ([`Compiler::shown_cases`]): players in it leave when its case goes, and enter when it
    /// comes back around them.
    fn region_poll(&mut self) {
        if self.ents.regions.is_empty() {
            return;
        }
        let mut entries = Vec::new();
        for p in self.ents.regions.clone() {
            let Some((min, s)) = self.tree.region_box(&p) else {
                continue;
            };
            // Hidden for good (its `{% if %}` can't be followed: an error said so).
            let Some(cases) = self.shown_cases(&p) else {
                continue;
            };
            let elem = names::fn_path(&p);
            let inside = self.inside_tag(&p);
            let lo = [min.x, min.y, min.z];
            let size = [s.w, s.h, s.d];
            let names = self.names.clone();
            let side = |c: &mut Compiler<'_>, what: &str, add: bool| {
                let id = names.id(&format!("{elem}.{what}"));
                let mut g = Function::new();
                g.comment(&format!("A player {what}s <{p}>; runs as them."));
                g.cmd(if add {
                    cmd::tag_add("@s", &inside)
                } else {
                    cmd::tag_remove("@s", &inside)
                });
                // The player's room id (docs/SCRIPT.md, "Room ids"): set on entering, cleared
                // on leaving unless they already entered another.
                if c.ents.rooms.contains(&p)
                    && let Some(id) = c.tree.room_id(&p)
                {
                    let obj = c.room_obj();
                    g.cmd(if add {
                        cmd::score_set("@s", &obj, id)
                    } else {
                        cmd::when(
                            &cmd::matches("@s", &obj, &id.to_string()),
                            &cmd::score_reset("@s", &obj),
                        )
                    });
                }
                // Reactive values reading who is inside (`party.inside(x)`), then handlers.
                if let Some(ws) = c.ents.region_watchers.get(&p) {
                    Self::call_watchers(&mut g, ws);
                }
                if let Some(d) = c.ents.dispatch.get(&(p.clone(), what.to_string())) {
                    g.cmd(cmd::call(&d.to_string()));
                }
                g.cmd(cmd::return_value(1));
                c.emit_fn(id.clone(), g);
                id
            };
            let enter = side(self, "enter", true);
            let leave = side(self, "leave", false);
            let shown: String = cases
                .iter()
                .map(|(h, k)| format!("{} ", cmd::matches(&h.name, &h.obj, &k.to_string())))
                .collect();
            let mut lines = vec![
                format!(
                    "execute {shown}{} as {} run {}",
                    cmd::IN_OVERWORLD,
                    cmd::players_in_box(lo, size, &format!(",tag=!{inside}")),
                    cmd::call(&enter.to_string())
                ),
                format!(
                    "execute {} as @a[tag={inside}] unless entity @s[{}] run {}",
                    cmd::IN_OVERWORLD,
                    box_args(lo, size),
                    cmd::call(&leave.to_string())
                ),
            ];
            // Hidden: everyone in it leaves (whoever left already lost the tag).
            for (h, k) in &cases {
                lines.push(format!(
                    "execute {} as @a[tag={inside}] run {}",
                    cmd::not_matches(&h.name, &h.obj, &k.to_string()),
                    cmd::call(&leave.to_string())
                ));
            }
            entries.push(lines);
        }
        self.add_timer(
            "sys/regions",
            REGION_TICKS,
            &format!(
                "Every {REGION_TICKS} ticks: players entering or leaving elements with `enter`/`leave` (or that reactive values read)."
            ),
            entries,
        );
    }
}

/// `x=..,y=..,z=..,dx=..,dy=..,dz=..` for a block box (see [`cmd::players_in_box`]).
fn box_args(min: [i32; 3], size: [i32; 3]) -> String {
    let sel = cmd::players_in_box(min, size, "");
    sel.trim_start_matches("@a[")
        .trim_end_matches(']')
        .to_string()
}

impl Compiler<'_> {
    /// `party.any(near: x, within: r, holding: item)`: a player within `r` blocks of `x` (holding
    /// the item in either hand).
    pub fn any_near(
        &self,
        place: &Place,
        r: u32,
        holding: Option<&cmd::ItemMatch>,
    ) -> (String, Seen) {
        let at = self.place_context(place);
        let test = match holding {
            None => format!("{at} if entity {}", cmd::players_within(r)),
            Some(item) => format!(
                "{at} as {} {}",
                cmd::players_within(r),
                cmd::holds_item(&cmd::item_predicate(item))
            ),
        };
        (test, Seen::Not(crate::check::fields::Unseen::PartyAny))
    }

    /// The objective holding the id of the room each player is in (docs/SCRIPT.md, "Room ids").
    pub fn room_obj(&self) -> String {
        self.names.frame_obj("room")
    }

    /// `if score @s <ns>.room matches <range>`.
    pub fn room_matches(&self, range: &str) -> String {
        format!("if score @s {} matches {range}", self.room_obj())
    }

    /// A player's room compared with room `r`: `r`'s id, and the region poll keeps players'
    /// room scores for it from now on.
    pub fn track_room(
        &mut self,
        r: &Path,
        span: crate::syntax::source::Span,
    ) -> Result<i32, Unsup> {
        let room = if self.tree.room_id(r).is_some() {
            r.clone()
        } else {
            match self.tree.rooms_under(r).as_slice() {
                [one] => one.clone(),
                _ => {
                    return Err(Unsup::new(
                        span,
                        "a player's room compared with something that isn't one room",
                    ));
                }
            }
        };
        let id = self.tree.room_id(&room).expect("a room");
        self.ents.rooms.insert(room);
        Ok(id)
    }

    /// The `execute` subcommands running as an entity known only at runtime (`by`, a param
    /// taking any entity), or `None` for anything else.
    pub fn runtime_ent_context(&self, lx: &Lx<'_>, e: &Expr) -> Option<String> {
        let e = super::flow::expr::strip_opt(e);
        let ExprKind::Name(n) = &e.kind else {
            return None;
        };
        match lx.local(&n.name) {
            Some(Local::AnyEnt(h)) => Some(self.ent_context(&EntRef::Id(h.clone()))),
            _ => None,
        }
    }

    /// The tag on players inside element `p`'s box (`sys/regions`).
    pub fn inside_tag(&self, p: &Path) -> String {
        format!(
            "{}.in.{}",
            self.names.ns,
            names::fn_path(p).replace('/', ".")
        )
    }

    /// `party.inside(x)`: the players in `x`'s box, as a selector; the region poll checks the
    /// box from now on.
    pub fn inside_selector(&mut self, p: &Path) -> String {
        if !self.ents.regions.contains(p) {
            self.ents.regions.push(p.clone());
        }
        format!("@a[tag={}]", self.inside_tag(p))
    }

    /// Calls each of `watchers` (reactive values reading something that just changed).
    pub(super) fn call_watchers<'w>(
        f: &mut Function,
        watchers: impl IntoIterator<Item = &'w ResourceId>,
    ) {
        for w in watchers {
            f.cmd(cmd::call(&w.to_string()));
        }
    }
}
