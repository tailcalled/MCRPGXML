//! Events: how handlers get started.
//!
//! - **`use` / `talk`**: realize places an `interaction` entity over the element (slightly
//!   larger than its box, so the click lands on it), tagged per element. A hidden advancement
//!   (`player_interacted_with_entity` with that tag) runs `<element>.click` as the clicking
//!   player; it revokes the advancement (so it fires again) and starts every handler bound
//!   to the element (research rpg-runtime.md §5). A villager with trades gets no box: the
//!   advancement matches the villager itself, so its trade screen still opens. Nor does a block
//!   that answers a hand (a lever, a bell, a wooden door): the click is on the block itself
//!   ([`super::moving`]).
//! - **`start`**: once per world, on the first tick with a player online (`#started`).
//! - **Custom events** are resolved here at compile time (expansion knows the whole tree): an
//!   `emit` leaves its component, arrives where the component was placed and bubbles through
//!   the markup of the component that placed it, running `on:event={f}` bindings on the way;
//!   that component's `on event` members catch it; with `bubble event;` it goes on from that
//!   component's own placement (LANGUAGE.md §9). Each receiver becomes a direct call.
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

/// One handler an event reaches.
#[derive(Clone, PartialEq, Debug)]
pub enum Receiver {
    /// `on:event={func}` written in the markup of the component instance at `owner`.
    Bound {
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
        let mut out = Vec::new();
        let mut src = from.clone();
        for _ in 0..super::MAX_CALL_DEPTH {
            if src == self.tree.root.path {
                break;
            }
            let Some(node) = self.tree.node(&src) else {
                break;
            };
            let owner = node.owner.clone();
            // Up through the markup of `owner`, from the placement to the component.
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
            if !self.bubbles(&owner, event) {
                break;
            }
            src = owner;
        }
        out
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

    /// `use`/`talk` bindings: click boxes, advancements and dispatch functions; warnings for
    /// the built-in events that don't run yet.
    pub fn element_events(&mut self) {
        let nodes: Vec<&'a crate::expand::Instance> = self.tree.nodes.values().copied().collect();
        for n in nodes {
            // A pickup's click picks it up, and runs its `use` handlers ([`super::pickup`]).
            if n.handlers.is_empty() || super::pickup::is_pickup(n) {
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
            // The same for an item component that another one wraps.
            let parent = self.tree.parent.get(&n.path);
            if parent
                .and_then(|p| self.tree.node(p))
                .and_then(crate::items::chain)
                .is_some_and(|c| c[1].path == n.path)
            {
                continue;
            }
            let mut clicks = Vec::new();
            for b in self.entity_events(n) {
                if b.event == "use" || b.event == "talk" {
                    clicks.push(b);
                }
            }
            if clicks.is_empty() {
                continue;
            }
            self.npc_lint(n, &clicks[0]);
            let Some((min, size)) = self.tree.own_box(&n.path) else {
                for b in &clicks {
                    self.warn(
                        b.span,
                        format!(
                            "`on:{}` on an element that takes no place in the world isn't supported yet",
                            b.event
                        ),
                        Some("it gets no click box; this handler never runs".into()),
                    );
                }
                continue;
            };
            let within = self.switches.within(&n.path);
            let live = within.iter().all(|&(s, _)| self.switch_live(s));
            let initial = self.switches.shown_initially(&n.path);
            if !initial && !live {
                for b in &clicks {
                    self.warn(
                        b.span,
                        format!(
                            "`on:{}` here never runs: this element is in a reactive `{{% if %}}` that doesn't change at runtime yet",
                            b.event
                        ),
                        Some("its `{% if %}` (or one around it) isn't followed at runtime: an earlier warning or error says why".into()),
                    );
                }
                continue;
            }
            // A block that answers a hand (a lever flips) is used itself, without a box over it.
            let hand = self.hand_block(&n.path);
            let elem = names::fn_path(&n.path);
            let tag = self.names.click_tag(&elem);
            let click = self.names.id(&format!("{elem}.click"));
            let adv = self.names.id(&elem);
            let mut f = Function::new();
            f.comment(&format!(
                "A player right-clicked <{}> ({}); runs as that player.",
                n.tag,
                self.loc(n.span)
            ));
            if hand.is_none() {
                f.cmd(cmd::advancement_revoke_self(&adv.to_string()));
            } else {
                f = Function::new();
            }
            let names = self.names.clone();
            for b in &clicks {
                let r = Receiver::Bound {
                    owner: b.owner.clone(),
                    func: b.func.clone(),
                    firing: n.path.clone(),
                    span: b.span,
                };
                match self.receiver_call(&r, &[], b.span) {
                    Ok((key, args)) => {
                        f.comment(&format!(
                            "on:{}={{{}}}  ({})",
                            b.event,
                            b.func,
                            self.loc(b.span)
                        ));
                        self.start_unit(&names, &mut f, &key, &args, true);
                        if let Some(u) = self.units.get(&key) {
                            self.handlers.push(HandlerInfo {
                                event: b.event.clone(),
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
            if let Some(block) = hand {
                self.hand_clicks.push(super::moving::HandClick {
                    path: n.path.clone(),
                    block,
                    body: f,
                });
                continue;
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
                continue;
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
    }

    /// An entity players talk to or use should say whether it can be hurt and whether it
    /// moves (a handler changes neither; user, 2026-11-29): a warning unless both `ai` and
    /// `invulnerable` are written.
    fn npc_lint(&mut self, n: &crate::expand::Instance, b: &crate::expand::HandlerBinding) {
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
        self.warn(
            n.span,
            format!(
                "`<{}>` has an `on:{}` handler but doesn't set {}",
                n.tag,
                b.event,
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
