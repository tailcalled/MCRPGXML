//! Events: how handlers get started. Each event has two halves: **detection**, how the runtime
//! notices it (below, per event), and **dispatch**, who hears it: one walk for every event,
//! resolved at compile time ([`Compiler::receivers`], [`Compiler::builtin_receivers`];
//! docs/SCRIPT.md, "Events"). From the element the event fires at, it goes up through the
//! markup of the component that element is written in, running `on:event={f}` bindings on the
//! way, to that component's `on event` members, and out of the component only with `bubble
//! event;` (LANGUAGE.md §9). A custom `emit` fires at its component's placement; a built-in
//! event at the element it happened to, which is also the event of each component it is the
//! root of. An element sends a built-in event only when something listens to it
//! ([`Compiler::fired`]). Each receiver becomes a direct start.
//!
//! - **`use` / `talk`**: realize places an `interaction` entity over the element (slightly
//!   larger than its box, so the click lands on it), tagged per element. A hidden advancement
//!   (`player_interacted_with_entity` with that tag) runs `<element>.click` as the clicking
//!   player; it revokes the advancement (so it fires again) and starts the event's receivers
//!   (research rpg-runtime.md §5). A villager with trades gets no box: the
//!   advancement matches the villager itself, so its trade screen still opens. Nor does a block
//!   that answers a hand (a lever, a bell, a wooden door): the click is on the block itself
//!   ([`super::moving`]).
//! - **`start`**: once per world, on the first tick with a player online (`#started`).
//! - **Custom events**: an `emit` leaves its component and fires where the component was placed.
//! - Entity events (`hurt`, `death`, `tick`, `spawn`) and players entering or leaving an
//!   element (`enter`, `leave`) are polled: [`super::entities`].
//!
//! Handlers are started, not called: the event doesn't wait for them. A handler that can wait
//! runs each start as a call of its own (its policy, if any, decides about overlaps).

use std::collections::BTreeSet;

use super::flow::{Num, Opnd};
use super::frames;
use super::names::{self, Names};
use super::{Compiler, HandlerInfo, Interaction, MemberRef, Slot, UnitKey, Unsup};
use crate::datapack::Function;
use crate::expand::{Kind, Path};
use crate::syntax::source::Span;
use crate::version::commands as cmd;
use crate::world::Hitbox;

/// How much bigger than the element its click box is (so the box, not the block, is hit
/// first: research minecraft-tech.md §15.5).
const HITBOX_MARGIN: f32 = 0.05;

/// Whether an element is a villager with offers (`<trade>` children): it is clicked on
/// directly, without a click box, so its trade screen opens.
pub fn is_trader(n: &crate::expand::Instance) -> bool {
    matches!(&n.kind, Kind::Vanilla { id, .. } if crate::world::block::namespaced(id) == "minecraft:villager")
        && n.children
            .iter()
            .any(|c| c.kind == Kind::Native("trade".into()))
}

/// The built-in element events the runtime notices at elements in the world (a `<pickup>`'s
/// are in [`super::pickup`], an item's `use` in [`super::held`]).
pub const WORLD_EVENTS: [&str; 8] = [
    "talk", "use", "enter", "leave", "spawn", "hurt", "death", "tick",
];

/// One handler an event reaches.
#[derive(Clone, PartialEq, Debug)]
pub enum Receiver {
    /// `on:event={func}` on the element at `on`, written in the markup of the component
    /// instance at `owner`.
    Bound {
        on: Path,
        owner: Path,
        func: String,
        firing: Path,
        span: Span,
    },
    /// The `on event` member of the component instance at `inst`.
    On {
        inst: Path,
        member: MemberRef,
        firing: Path,
    },
}

/// A built-in event an element sends, and who hears it.
#[derive(Clone, PartialEq, Debug)]
pub struct Fired {
    pub event: &'static str,
    pub receivers: Vec<Receiver>,
    /// The bindings on the element itself (or on a component instance it is the root of):
    /// where to warn when the event can't be noticed there.
    pub bound: Vec<Span>,
}

impl<'a> Compiler<'a> {
    /// Starts a unit without waiting for it (an event, `on start`, a `when`): params set, then
    /// run at once, up to its first wait. A function that can wait gets a new frame (subject to
    /// its policy). `top`: the start isn't made from inside a call (a click, `on start`), so it
    /// runs the calls that became ready too (the public function of one that waits does).
    pub fn start_unit(
        &mut self,
        names: &Names,
        f: &mut Function,
        key: &UnitKey,
        args: &[(super::Holder, Opnd)],
        top: bool,
    ) {
        let Some(unit) = self.unit(key) else {
            return;
        };
        for (h, v) in args {
            let h = self.arg_holder(&unit, h);
            match v {
                Opnd::Const(c) => f.cmd(cmd::score_set(&h.name, &h.obj, *c)),
                Opnd::Score(s) => f.cmd(cmd::score_op(&h.name, &h.obj, "=", &s.name, &s.obj)),
            };
        }
        // What it starts is a chain of its own: a `restarting` call it stops doesn't stop this.
        let chain = !top && self.link.cuts;
        let st = format!("{}:rt", names.ns);
        let var = names.var_obj.clone();
        if chain {
            f.cmd(cmd::storage_append(&st, "stack", "{}"));
            f.cmd(cmd::store_in_storage(
                &st,
                "stack[-1].chain",
                &cmd::score_get("#sys.chain", &var),
            ));
            f.cmd(cmd::score_add("#sys.chains", &var, 1));
            f.cmd(cmd::score_op("#sys.chain", &var, "=", "#sys.chains", &var));
        }
        if unit.is_async && !top {
            f.cmd(cmd::call(&names.id(frames::HERE).to_string()));
            f.cmd(cmd::call(
                &names.id(&format!("{}.new", unit.path)).to_string(),
            ));
        } else {
            f.cmd(cmd::call(&unit.id.to_string()));
        }
        if chain {
            f.cmd(cmd::store_result(
                "#sys.chain",
                &var,
                &format!("data get storage {st} stack[-1].chain"),
            ));
            f.cmd(cmd::storage_remove(&st, "stack[-1]"));
        }
    }

    /// Every handler `emit event` from the component instance at `from` reaches, in order.
    pub fn receivers(&self, from: &Path, event: &str) -> Vec<Receiver> {
        self.walk(from, event, false, None)
    }

    /// Every handler built-in `event` of the element at `at` reaches, in order. `item`: the
    /// element is the root item of the item component instance `item`, used in a hand.
    pub fn builtin_receivers(&self, at: &Path, event: &str, item: Option<&Path>) -> Vec<Receiver> {
        self.walk(at, event, true, item)
    }

    /// The one way out every event takes (docs/SCRIPT.md, "Events"): from the element at
    /// `from`, up through the markup of the component it is written in, running each
    /// `on:event={f}` on the way, then that component's `on event` members; on from that
    /// component's own placement only with `bubble event;`. Nothing stops it before. `own`: a
    /// built-in event of the element at `from`, which is also the event of each component
    /// instance it is the root of, so it goes on from the outermost one's placement without
    /// `bubble`; except out of `item`, an item used in a hand.
    fn walk(&self, from: &Path, event: &str, own: bool, item: Option<&Path>) -> Vec<Receiver> {
        let mut out = Vec::new();
        let mut src = from.clone();
        let mut own = own;
        for _ in 0..super::MAX_CALL_DEPTH {
            if src == self.tree.root.path {
                break;
            }
            let Some(node) = self.tree.node(&src) else {
                break;
            };
            let owner = node.owner.clone();
            // Up through the markup of `owner`, from the element to the component.
            let mut cur = Some(src.clone());
            while let Some(p) = cur {
                if p == owner {
                    break;
                }
                if let Some(n) = self.tree.node(&p)
                    && n.owner == owner
                {
                    for b in n.handlers.iter().filter(|b| b.event == event) {
                        out.push(Receiver::Bound {
                            on: p.clone(),
                            owner: b.owner.clone(),
                            func: b.func.clone(),
                            firing: src.clone(),
                            span: b.span,
                        });
                    }
                }
                cur = self.tree.parent.get(&p).cloned();
            }
            for m in self.ons(&owner, event) {
                out.push(Receiver::On {
                    inst: owner.clone(),
                    member: m,
                    firing: src.clone(),
                });
            }
            own = own && Some(&owner) != item && self.is_root(&src);
            if !own && !self.bubbles(&owner, event) {
                break;
            }
            src = owner;
        }
        out
    }

    /// Whether the node at `p` is the root of the component instance whose markup it is in
    /// (through a reactive `{% if %}` at the root).
    pub fn is_root(&self, p: &Path) -> bool {
        let Some(owner) = self.tree.node(p).map(|n| &n.owner) else {
            return false;
        };
        let mut cur = self.tree.parent.get(p);
        while let Some(q) = cur {
            if q == owner {
                return true;
            }
            match self.tree.node(q).map(|n| &n.kind) {
                Some(Kind::Switch | Kind::Case { .. }) => cur = self.tree.parent.get(q),
                _ => return false,
            }
        }
        false
    }

    /// Whether a component instance has markup: its events are its root's.
    pub fn has_root(n: &crate::expand::Instance) -> bool {
        matches!(n.kind, Kind::Component { .. }) && n.children.iter().any(|c| c.owner == n.path)
    }

    /// The element at `at` and the component instances it is the root of, outward (up to
    /// `item`, an item component instance used in a hand): one thing in the world.
    pub fn own_chain(&self, at: &Path, item: Option<&Path>) -> Vec<Path> {
        let mut out = vec![at.clone()];
        let mut p = at.clone();
        for _ in 0..super::MAX_CALL_DEPTH {
            if Some(&p) == item || !self.is_root(&p) {
                break;
            }
            let Some(owner) = self.tree.node(&p).map(|n| n.owner.clone()) else {
                break;
            };
            out.push(owner.clone());
            p = owner;
        }
        out
    }

    /// Whether the element at `p` sends built-in `event` when an `on` member hears it, by what
    /// it is ([`crate::check::sends_unbound`]; an element of no known kind sends none).
    pub fn sends_unbound(&self, p: &Path, event: &str) -> bool {
        use crate::check::Firer;
        let Some(n) = self.tree.node(p) else {
            return false;
        };
        let env = &self.ck.env;
        let (firer, ty) = match &n.kind {
            Kind::Native(name) if name == "pickup" => (Firer::Pickup, None),
            Kind::Vanilla { registry, .. } => {
                let firer = if *registry == crate::syntax::ast::Registry::Item {
                    Firer::Item
                } else {
                    Firer::World
                };
                (
                    firer,
                    Some(env.kind_named(crate::check::registry_kind(*registry).1)),
                )
            }
            Kind::Native(name) if name != "group" => (
                Firer::World,
                env.native_comp(name).map(|c| env.comp(c).kind.clone()),
            ),
            Kind::Component { comp, .. } => (Firer::World, Some(env.comp(*comp).kind.clone())),
            _ => return false,
        };
        let ty = ty.unwrap_or(crate::check::types::Ty::Unknown);
        crate::check::sends_unbound(env, firer, &ty, event, false)
    }

    /// Built-in `event` of the element at `at`, if it sends it: when it is bound on it (or on a
    /// component instance it is the root of), or an `on event` member hears it and it sends it
    /// unbound (a member listens to every element of its component, but a place's click only
    /// where bound: [`crate::check::sends_unbound`]). Once sent, the bindings around it hear
    /// it too.
    pub fn fired(&self, at: &Path, event: &'static str) -> Option<Fired> {
        let receivers = self.builtin_receivers(at, event, None);
        let chain = self.own_chain(at, None);
        let bound: Vec<Span> = receivers
            .iter()
            .filter_map(|r| match r {
                Receiver::Bound { on, span, .. } if chain.contains(on) => Some(*span),
                _ => None,
            })
            .collect();
        let heard = receivers.iter().any(|r| matches!(r, Receiver::On { .. }));
        (!bound.is_empty() || (heard && self.sends_unbound(at, event))).then_some(Fired {
            event,
            receivers,
            bound,
        })
    }

    /// Where a receiver is written: its binding, or its member.
    pub fn receiver_span(&self, r: &Receiver, fallback: Span) -> Span {
        match r {
            Receiver::Bound { span, .. } => *span,
            Receiver::On { inst, member, .. } => {
                self.decl(inst, member).map_or(fallback, |d| d.span)
            }
        }
    }

    /// Starts every receiver of an event of the element at `element` in `f`, at the top of a
    /// click or a poll, each with the event's `values` (`own`: [`Self::receiver_call_as`]);
    /// each is a handler in the build report. A receiver the runtime can't run is a warning.
    #[allow(clippy::too_many_arguments)]
    pub fn start_receivers(
        &mut self,
        f: &mut Function,
        event: &str,
        element: &Path,
        receivers: &[Receiver],
        values: &[(Opnd, Num)],
        own: Option<Opnd>,
        fallback: Span,
    ) {
        let names = self.names.clone();
        for r in receivers {
            let span = self.receiver_span(r, fallback);
            match self.receiver_call_as(r, values, span, own.clone()) {
                Ok((key, args)) => {
                    let shown = match r {
                        Receiver::Bound { func, .. } => format!("on:{event}={{{func}}}"),
                        Receiver::On { inst, .. } => format!("on {event} of <{inst}>"),
                    };
                    f.comment(&format!("{shown}  ({})", self.loc(span)));
                    self.start_unit(&names, f, &key, &args, true);
                    if let Some(u) = self.units.get(&key) {
                        self.handlers.push(HandlerInfo {
                            event: event.to_string(),
                            element: element.clone(),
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
    }

    /// The unit a receiver runs and its params: the firing element for an element param, then
    /// the event's values in order.
    pub fn receiver_call(
        &mut self,
        r: &Receiver,
        values: &[(Opnd, Num)],
        span: Span,
    ) -> Result<(UnitKey, Vec<(super::Holder, Opnd)>), Unsup> {
        self.receiver_call_as(r, values, span, None)
    }

    /// The unit a receiver runs, and its params.
    pub fn receiver_slots(
        &mut self,
        r: &Receiver,
        span: Span,
    ) -> Result<(UnitKey, Vec<(String, Slot)>), Unsup> {
        let (inst, member, firing, at) = match r {
            Receiver::Bound {
                owner,
                func,
                firing,
                span,
                ..
            } => (
                owner.clone(),
                MemberRef::Fn(func.clone()),
                firing.clone(),
                *span,
            ),
            Receiver::On {
                inst,
                member,
                firing,
            } => (inst.clone(), member.clone(), firing.clone(), span),
        };
        let decl = self
            .decl(&inst, &member)
            .ok_or_else(|| Unsup::new(at, format!("the handler `{}`", self.src(at))))?;
        let mut elems = Vec::new();
        if let Some(p) = decl.params.first()
            && super::is_elem_param(&self.ty(decl.file, &p.ty))
        {
            elems.push(firing);
        }
        let key = self.canon(UnitKey {
            inst,
            member,
            elems,
        });
        let unit = self
            .unit(&key)
            .ok_or_else(|| Unsup::new(at, "this handler"))?;
        Ok((key, unit.params))
    }

    /// [`Self::receiver_call`]; `own_eid`: the event happened to an entity (its own `hurt`,
    /// `death`, `tick`, `spawn`), whose id this is, so an entity param of a spawner's mob gets
    /// it.
    pub fn receiver_call_as(
        &mut self,
        r: &Receiver,
        values: &[(Opnd, Num)],
        span: Span,
        own_eid: Option<Opnd>,
    ) -> Result<(UnitKey, Vec<(super::Holder, Opnd)>), Unsup> {
        let at = match r {
            Receiver::Bound { span, .. } => *span,
            Receiver::On { .. } => span,
        };
        let (key, params) = self.receiver_slots(r, span)?;
        let mut vals = values.iter();
        let mut args = Vec::new();
        for (name, slot) in &params {
            match slot {
                Slot::Elem => {}
                Slot::Ent(h) => match &own_eid {
                    Some(e) => args.push((h.clone(), e.clone())),
                    None => {
                        return Err(Unsup::new(
                            at,
                            format!(
                                "a handler param `{name}` naming one of a spawner's mobs, outside that mob's own event"
                            ),
                        ));
                    }
                },
                Slot::AnyEnt(h) => match vals.next() {
                    Some((v, _)) => args.push((h.clone(), v.clone())),
                    None => {
                        return Err(Unsup::new(
                            at,
                            format!("a handler param `{name}` the event doesn't send"),
                        ));
                    }
                },
                Slot::Var(h, num) => match vals.next() {
                    Some((v, n)) => args.push((h.clone(), v.coerce(*n, *num))),
                    None => {
                        return Err(Unsup::new(
                            at,
                            format!("a handler param `{name}` the event doesn't send"),
                        ));
                    }
                },
                Slot::Player => {
                    return Err(Unsup::new(at, "a handler param of type `Player`"));
                }
                Slot::OptVar(..) => {
                    return Err(Unsup::new(
                        at,
                        format!("a handler param `{name}` that may be none"),
                    ));
                }
                Slot::Other(t) => {
                    return Err(Unsup::new(at, format!("a handler param of type `{t}`")));
                }
            }
        }
        Ok((key, args))
    }

    /// The built-in events of elements in the world ([`WORLD_EVENTS`]), each sent where
    /// something listens ([`Self::fired`]): `use`/`talk` by click boxes and advancements, the
    /// others by the polls of [`super::entities`]; warnings for bindings on elements where
    /// they can't be noticed yet.
    pub fn element_events(&mut self) {
        let nodes: Vec<&'a crate::expand::Instance> = self.tree.nodes.values().copied().collect();
        // Only events something listens to.
        let mut listened: BTreeSet<&str> = BTreeSet::new();
        for n in &nodes {
            listened.extend(n.handlers.iter().map(|h| h.event.as_str()));
            listened.extend(n.ons.iter().map(|(e, _)| e.as_str()));
        }
        let events: Vec<&'static str> = WORLD_EVENTS
            .into_iter()
            .filter(|e| listened.contains(e))
            .collect();
        if events.is_empty() {
            return;
        }
        for n in nodes {
            // A pickup's click picks it up, and runs its `use` handlers ([`super::pickup`]).
            // A component instance with markup is its root, which sends its events.
            if super::pickup::is_pickup(n) || Self::has_root(n) {
                continue;
            }
            // An item's `use` is a right-click with it in hand ([`super::held`]), for the root
            // item of an item component only (its stacks carry the component's identity).
            if matches!(
                &n.kind,
                Kind::Vanilla {
                    registry: crate::syntax::ast::Registry::Item,
                    ..
                }
            ) {
                let root = self
                    .tree
                    .parent
                    .get(&n.path)
                    .and_then(|p| self.tree.node(p))
                    .is_some_and(|p| matches!(p.kind, Kind::Component { .. }));
                if !root {
                    for b in n.handlers.iter().filter(|h| h.event == "use") {
                        self.warn(
                            b.span,
                            "`on:use` on an item works only on an item component's root item"
                                .into(),
                            Some(
                                "write the item as a component (`component lamp() { <lantern on:use={f}/> fn f() {...} }`): its stacks are what a right-click is recognised by"
                                    .into(),
                            ),
                        );
                    }
                }
                continue;
            }
            let fired: Vec<Fired> = events
                .iter()
                .filter_map(|e| self.fired(&n.path, e))
                .collect();
            if fired.is_empty() {
                continue;
            }
            // A rider's handlers (the checker says so where it is written as a tag; this
            // catches a component's root).
            if self.is_entity(&n.path) && self.vehicle_of(&n.path).is_some() {
                for f in &fired {
                    for span in &f.bound {
                        self.warn(
                            *span,
                            format!(
                                "`on:{}` on an entity riding another isn't supported yet",
                                f.event
                            ),
                            Some(
                                "bind the event on the entity it rides; this handler never runs"
                                    .into(),
                            ),
                        );
                    }
                }
                continue;
            }
            let (clicks, polled): (Vec<Fired>, Vec<Fired>) = fired
                .into_iter()
                .partition(|f| f.event == "use" || f.event == "talk");
            self.entity_events(n, polled);
            if !clicks.is_empty() {
                self.click(n, &clicks);
            }
        }
    }

    /// `use`/`talk` of an element: a click box (or the block or villager itself) and the
    /// advancement that runs `<element>.click`, which starts their receivers.
    fn click(&mut self, n: &'a crate::expand::Instance, clicks: &[Fired]) {
        self.npc_lint(n, &clicks[0]);
        let Some((min, size)) = self.tree.own_box(&n.path) else {
            for f in clicks {
                for span in &f.bound {
                    self.warn(
                        *span,
                        format!(
                            "`on:{}` on an element that takes no place in the world isn't supported yet",
                            f.event
                        ),
                        Some("it gets no click box; this handler never runs".into()),
                    );
                }
            }
            return;
        };
        let within = self.switches.within(&n.path);
        let live = within.iter().all(|&(s, _)| self.switch_live(s));
        let initial = self.switches.shown_initially(&n.path);
        if !initial && !live {
            for f in clicks {
                for span in &f.bound {
                    self.warn(
                        *span,
                        format!(
                            "`on:{}` here never runs: this element is in a reactive `{{% if %}}` that doesn't change at runtime yet",
                            f.event
                        ),
                        Some("its `{% if %}` (or one around it) isn't followed at runtime: an earlier warning or error says why".into()),
                    );
                }
            }
            return;
        }
        // A block that answers a hand (a lever flips) is used itself, without a box over it.
        let hand = self.hand_block(&n.path);
        let elem = names::fn_path(&n.path);
        let tag = self.names.click_tag(&elem);
        let click = self.names.id(&format!("{elem}.click"));
        let adv = self.names.id(&elem);
        let mut f = Function::new();
        if hand.is_none() {
            f.comment(&format!(
                "A player right-clicked <{}> ({}); runs as that player.",
                n.tag,
                self.loc(n.span)
            ));
            f.cmd(cmd::advancement_revoke_self(&adv.to_string()));
        }
        for c in clicks {
            self.start_receivers(&mut f, c.event, &n.path, &c.receivers, &[], None, n.span);
        }
        if let Some(block) = hand {
            self.hand_clicks.push(super::moving::HandClick {
                path: n.path.clone(),
                block,
                body: f,
            });
            return;
        }
        f.cmd(cmd::return_value(1));
        self.emit_fn(click.clone(), f);
        self.top_level.push(click.clone());
        self.advancements
            .insert(adv, cmd::advancement_on_interact(&tag, &click.to_string()));
        if is_trader(n) {
            // A box over a trader would keep the trade screen from opening: the click is
            // detected on the villager itself (opening the trade screen is a successful
            // interaction, which fires the advancement [JAR `Villager.mobInteract`,
            // `ServerGamePacketListenerImpl` triggers on `InteractionResult.Success`]).
            self.self_clicks.insert(n.path.clone(), tag.clone());
            self.entity_tags
                .entry(n.path.clone())
                .or_default()
                .push(tag);
            return;
        }
        let (w, d, h) = (size.w as f32, size.d as f32, size.h as f32);
        let i = Interaction {
            path: n.path.clone(),
            tag,
            pos: [
                f64::from(min.x) + f64::from(size.w) / 2.0,
                f64::from(min.y),
                f64::from(min.z) + f64::from(size.d) / 2.0,
            ],
            hitbox: Hitbox {
                width: w.max(d) + HITBOX_MARGIN,
                height: h + HITBOX_MARGIN,
            },
            tags: if live {
                self.switch_tags(&within)
            } else {
                Vec::new()
            },
            initial,
        };
        if live && !within.is_empty() {
            self.reactive_clicks.push((within, i.clone()));
        }
        self.interactions.push(i);
    }

    /// An entity players talk to or use should say whether it can be hurt and whether it
    /// moves (a handler changes neither; user, 2026-11-29): a warning unless both `ai` and
    /// `invulnerable` are written.
    fn npc_lint(&mut self, n: &crate::expand::Instance, fired: &Fired) {
        if !self.is_entity(&n.path) {
            return;
        }
        let written = |a: &str| {
            n.attr(a)
                .is_some_and(|a| a.from == crate::expand::Provenance::Written)
        };
        let missing: Vec<&str> = ["invulnerable", "ai"]
            .into_iter()
            .filter(|a| !written(a))
            .collect();
        if missing.is_empty() {
            return;
        }
        let shown: Vec<String> = missing.iter().map(|a| format!("`{a}`")).collect();
        let handled = if fired.bound.is_empty() {
            format!("is heard by an `on {}` member", fired.event)
        } else {
            format!("has an `on:{}` handler", fired.event)
        };
        self.warn(
            n.span,
            format!(
                "`<{}>` {handled} but doesn't set {}",
                n.tag,
                shown.join(" or ")
            ),
            Some(
                "a handler doesn't change how an entity behaves: without `invulnerable={true}` players can kill it, and without `ai={false}` it can wander off from where the story needs it; write both (`ai={true}` or `invulnerable={false}` to keep vanilla behaviour on purpose)"
                    .into(),
            ),
        );
    }

    /// `on start`: every component instance's, once per world.
    pub fn start_event(&mut self) {
        let insts: Vec<Path> = self
            .tree
            .nodes
            .values()
            .filter(|n| matches!(n.kind, Kind::Component { .. }))
            .map(|n| n.path.clone())
            .collect();
        let mut f = Function::new();
        let mut any = false;
        let names = self.names.clone();
        let mut seen = BTreeSet::new();
        for p in insts {
            for m in self.ons(&p, "start") {
                // A `static on start` runs once for its component type.
                let key = self.canon(UnitKey {
                    inst: p.clone(),
                    member: m,
                    elems: Vec::new(),
                });
                if !seen.insert(key.clone()) {
                    continue;
                }
                if !any {
                    let started = names.global("started");
                    f.comment("`on start`: once per world, when the first player is online.");
                    f.cmd(cmd::score_set(&started.name, &started.obj, 1));
                    any = true;
                }
                f.comment(&format!("on start of <{p}>"));
                self.start_unit(&names, &mut f, &key, &[], true);
            }
        }
        if !any {
            return;
        }
        f.cmd(cmd::return_value(1));
        let id = names.id("sys/start");
        self.emit_fn(id.clone(), f);
        self.top_level.push(id.clone());
        let started = names.global("started");
        self.tick
            .comment("`on start` handlers, once per world (when a player is online).");
        self.tick.cmd(format!(
            "execute {} if entity @a run {}",
            cmd::not_matches(&started.name, &started.obj, "1"),
            cmd::call(&id.to_string())
        ));
    }
}
