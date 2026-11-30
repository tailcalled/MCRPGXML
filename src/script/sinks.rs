//! Re-applied and decided values at runtime (docs/SCRIPT.md, "Where reactive `{% if %}`
//! works": "Re-applied values at runtime", "Decided at runtime"; the sinks themselves are in
//! `crate::check::places`).
//!
//! A place written into the world that follows the state chooses between *looks*: each
//! combination of the outcomes of its decisions (reactive `{% if %}`s, `if` choices, runtime
//! `bool`s; [`crate::reactive::Decisions`]). Every look is computed at compile time with the
//! same code as the initial world (`realize::make_entity`, `items::stack`, the sign's lines),
//! the choices taken as given ([`crate::reactive::Initial::forced`]); at runtime the look the
//! state gives is computed from the decisions' conditions ([`Compiler::emit_look`]).
//!
//! **Re-applied targets** (an entity element's name, data and equipment; a container's
//! contents; a building's sign) keep `#<path>.rwant` and `#<path>.rshown`. `<path>.rupdate` is
//! a watcher of every score the decisions read (called by assignments, or after inventory
//! changes): it computes `rwant` and, when it differs from `rshown`, runs `<path>.rapply`.
//! `rapply` writes the look into every loaded target (an entity notes the look it shows in
//! `<ns>.look`); unless every anchor chunk of the target is loaded it marks the target pending
//! and `sys/reactive/retry` runs `rapply` again every second until they are, so a target in an
//! unloaded chunk catches up as soon as it loads. Nothing runs per tick.
//!
//! **Decided values** (a drop, a pickup's items, a spawner's slot) compute the look where they
//! happen (the death, the click, the spawn) and run that look's commands.

use std::collections::BTreeMap;

use super::Compiler;
use super::ir::{Emitter, Ir, Num};
use super::names::{self, Holder};
use crate::datapack::Function;
use crate::expand::{Instance, Kind, Path, Role};
use crate::reactive::{Decisions, Initial, MAX_COMBOS};
use crate::syntax::ast::Registry;
use crate::syntax::rich::Rich;
use crate::syntax::source::Span;
use crate::version::chunk::ReapplyKeys;
use crate::version::commands as cmd;
use crate::world::{BlockPos, Entity, ItemStack};

/// The decisions of one place, lowered: every look's number, and each decision's conditions
/// as IR.
#[derive(Clone, Debug)]
pub struct Looks {
    pub decisions: Decisions,
    /// Per decision, its conditions in order.
    pub conds: Vec<Vec<Ir>>,
    /// How many looks.
    pub count: usize,
    /// The look of the initial world.
    pub initial: usize,
}

impl Looks {
    /// The only look of a place that decides nothing.
    pub fn one() -> Looks {
        Looks {
            decisions: Decisions::default(),
            conds: Vec::new(),
            count: 1,
            initial: 0,
        }
    }

    /// Whether it has more than one look.
    pub fn varies(&self) -> bool {
        self.count > 1
    }
}

/// What a re-applied target is.
#[derive(Clone, Debug)]
enum Written {
    /// An entity element: the commands of each look (as the entity).
    Entity(Vec<Vec<String>>),
    /// A container at a position: its items in each look.
    Container(BlockPos, Vec<Vec<ItemStack>>),
    /// A building's sign: its lines in each look (the position comes after realize).
    Sign(Vec<Vec<Vec<Rich>>>),
}

/// One re-applied target.
#[derive(Clone, Debug)]
pub struct Target {
    path: Path,
    span: Span,
    looks: Looks,
    kind: Written,
    /// Chunks the target is in: it is pending until all are loaded.
    anchors: Vec<BlockPos>,
    /// The reactive `{% if %}`s around it (a block target is written only while the outermost
    /// shows its case).
    within: Vec<(usize, usize)>,
}

/// A sign that follows the state, for after realize ([`sign_functions`]).
#[derive(Clone, Debug)]
pub struct SignSink {
    pub path: Path,
    /// Its lines in each look.
    pub lines: Vec<Vec<Vec<Rich>>>,
    /// The `execute` condition its writes run under (the reactive `{% if %}` around its
    /// building shows its case), or empty.
    pub guard: String,
}

/// The entity's own params that are re-applied.
fn entity_attr(name: &str) -> bool {
    name == "name" || crate::check::places::ENTITY_DATA.contains(&name)
}

fn is_entity(n: &Instance) -> bool {
    matches!(
        n.kind,
        Kind::Vanilla {
            registry: Registry::Entity,
            ..
        }
    )
}

fn is_item(n: &Instance) -> bool {
    matches!(
        n.kind,
        Kind::Vanilla {
            registry: Registry::Item,
            ..
        }
    )
}

/// An item's own params (not a component's: those flow into its markup).
fn item_param(n: &Instance, name: &str) -> bool {
    is_item(n) && n.attr(name).is_some_and(|a| a.role == Role::Param)
}

/// The children of an entity that are its equipment (a `slot` item or a `<group slot>`), or
/// parts of it.
fn not_drop_or_trade(c: &Instance) -> bool {
    !matches!(&c.kind, Kind::Native(k) if k == "drop" || k == "trade")
}

/// What an entity's drops depend on: everything but its equipment and trades.
fn drop_part(c: &Instance) -> bool {
    c.slot.is_none() && !matches!(&c.kind, Kind::Native(k) if k == "trade")
}

/// The entities a spawner makes in one look, in order (not looking inside entities).
fn slot_entities<'i>(init: &Initial, n: &'i Instance, out: &mut Vec<&'i Instance>) {
    for c in init.children(n) {
        if is_entity(c) {
            out.push(c);
        } else {
            slot_entities(init, c, out);
        }
    }
}

impl<'a> Compiler<'a> {
    /// Lowers the decisions `d` of a place (`what`, for messages): `None` (with a warning or
    /// an error) when the runtime can't compute them, a single look when there are none.
    pub(super) fn looks(&mut self, d: Decisions, span: Span, what: &str) -> Option<Looks> {
        if d.is_empty() {
            return Some(Looks::one());
        }
        let count = d.combos();
        if count > MAX_COMBOS {
            self.diags
                .push(crate::check::places::too_many(what, span, count));
            return None;
        }
        let mut conds = Vec::new();
        for dec in &d.list {
            let mut cs = Vec::new();
            for c in &dec.conds {
                match self.value_ir(c, Num::Bool, span) {
                    Ok(ir) => cs.push(ir),
                    Err(u) => {
                        self.warn(
                            span,
                            format!("{what} reads {}, which the runtime can't watch yet", u.what),
                            Some("it keeps the look the initial state gives it".into()),
                        );
                        return None;
                    }
                }
            }
            conds.push(cs);
        }
        let initial = d.initial(&self.initial);
        Some(Looks {
            decisions: d,
            conds,
            count,
            initial,
        })
    }

    /// Commands computing the look the state gives now into `into`.
    pub(super) fn emit_look(&self, f: &mut Function, looks: &Looks, into: &Holder) {
        f.cmd(cmd::score_set(&into.name, &into.obj, 0));
        let mut em = Emitter::new(&self.names);
        let radices = looks.decisions.radices();
        for (i, (conds, radix)) in looks.conds.iter().zip(radices).enumerate() {
            let d = self.names.sys(&format!("look{i}"));
            f.cmd(cmd::score_set(&d.name, &d.obj, conds.len() as i32));
            for (k, c) in conds.iter().enumerate().rev() {
                let set = cmd::score_set(&d.name, &d.obj, k as i32);
                match c.as_const() {
                    Some(1..) => {
                        f.cmd(set);
                    }
                    Some(_) => {}
                    None => {
                        let cond = em.cond(f, c);
                        f.cmd(cmd::when(&cond, &set));
                    }
                }
            }
            for k in 1..=conds.len() {
                f.cmd(cmd::when(
                    &cmd::matches(&d.name, &d.obj, &k.to_string()),
                    &cmd::score_add(&into.name, &into.obj, (k * radix) as i32),
                ));
            }
        }
    }

    /// The initial state with the choices of look `look` taken as given.
    fn look_initial(&self, looks: &Looks, look: usize) -> Initial {
        if looks.varies() {
            self.initial.forced(&looks.decisions, look)
        } else {
            self.initial.clone()
        }
    }

    // --- finding the targets (before anything that assigns is compiled) ---------------------

    /// Finds every re-applied target (entities, containers, signs) whose value follows the
    /// state and registers its update as a watcher of what it reads.
    pub fn sinks_watch(&mut self) {
        let nodes: Vec<&'a Instance> = self.tree.nodes.values().copied().collect();
        for n in nodes {
            match &n.kind {
                Kind::Vanilla {
                    registry: Registry::Entity,
                    ..
                } => self.entity_target(n),
                Kind::Vanilla {
                    registry: Registry::Block,
                    id,
                } if crate::world::BlockState::parse(id).is_ok_and(|s| {
                    crate::version::chunk::block_entity_slots(s.id()).is_some_and(|n| n > 0)
                }) =>
                {
                    self.container_target(n)
                }
                Kind::Native(k) if k == "building" => self.sign_target(n),
                _ => {}
            }
        }
        for i in 0..self.sink_targets.len() {
            let t = self.sink_targets[i].clone();
            let update = self
                .names
                .id(&format!("{}.rupdate", names::fn_path(&t.path)));
            let conds: Vec<Ir> = t.looks.conds.iter().flatten().cloned().collect();
            self.watch(&update, conds.iter());
            if !t.anchors.is_empty() || matches!(t.kind, Written::Sign(_)) {
                let pending = self.names.progress(&t.path, "rpending");
                let apply = self
                    .names
                    .id(&format!("{}.rapply", names::fn_path(&t.path)));
                self.sink_retry.push(format!(
                    "execute {} run {}",
                    cmd::matches(&pending.name, &pending.obj, "1"),
                    cmd::call(&apply.to_string())
                ));
            }
        }
    }

    fn entity_target(&mut self, n: &'a Instance) {
        let mut d = Decisions::default();
        let collected = d.collect(n, &self.initial, &not_drop_or_trade, &|m, a| {
            if std::ptr::eq(m, n) {
                entity_attr(a) && m.attr(a).is_some_and(|x| x.role == Role::Param)
            } else {
                item_param(m, a)
            }
        });
        if collected.is_err() || d.is_empty() {
            return;
        }
        let what = format!("`<{}>`", n.tag);
        let Some(looks) = self.looks(d, n.span, &what) else {
            return;
        };
        let mut ents: Vec<Entity> = Vec::new();
        for look in 0..looks.count {
            let init = self.look_initial(&looks, look);
            let mut diags = Vec::new();
            let Some(e) = crate::realize::make_entity(
                &init,
                n,
                BlockPos::new(0, 0, 0),
                crate::world::Turn::NONE,
                0,
                &self.names.ns,
                &mut diags,
            ) else {
                return;
            };
            ents.push(e);
        }
        let cmds = entity_look_commands(&ents);
        if cmds.iter().all(Vec::is_empty) {
            return;
        }
        // Where its entities are: its own cell, or its spawner's (none for one a script
        // spawns: those are written only where loaded).
        let anchor = if self.is_template(&n.path) {
            self.tree
                .parent_where(&n.path, |m| m.kind == Kind::Native("spawner".into()))
                .and_then(|sp| self.tree.own_box(&sp))
                .map(|(min, _)| min)
        } else {
            self.tree.own_box(&n.path).map(|(min, _)| min)
        };
        let within = self.switches.within(&n.path);
        self.reapplied.insert(n.path.clone());
        self.sink_targets.push(Target {
            path: n.path.clone(),
            span: n.span,
            looks,
            kind: Written::Entity(cmds),
            anchors: anchor.into_iter().collect(),
            within,
        });
    }

    fn container_target(&mut self, n: &'a Instance) {
        let mut d = Decisions::default();
        if d.collect(n, &self.initial, &|_| true, &item_param).is_err() || d.is_empty() {
            return;
        }
        let Some((min, _)) = self.tree.own_box(&n.path) else {
            return;
        };
        let what = format!("`<{}>`", n.tag);
        let Some(looks) = self.looks(d, n.span, &what) else {
            return;
        };
        let items: Vec<Vec<ItemStack>> = (0..looks.count)
            .map(|look| {
                let init = self.look_initial(&looks, look);
                init.children(n)
                    .into_iter()
                    .filter_map(|c| crate::items::stack(&init, c))
                    .collect()
            })
            .collect();
        if items.iter().all(|x| *x == items[0]) {
            return;
        }
        self.sink_targets.push(Target {
            path: n.path.clone(),
            span: n.span,
            looks,
            kind: Written::Container(min, items),
            anchors: vec![min],
            within: self.switches.within(&n.path),
        });
    }

    fn sign_target(&mut self, n: &'a Instance) {
        let Some(a) = n.attr("sign") else {
            return;
        };
        if !a.value.is_runtime() {
            return;
        }
        let mut d = Decisions::default();
        if d.value(&a.value, &self.initial).is_err() || d.is_empty() {
            return;
        }
        let span = a.span.unwrap_or(n.span);
        let Some(looks) = self.looks(d, span, "a building's `sign`") else {
            return;
        };
        let lines: Vec<Vec<Vec<Rich>>> = (0..looks.count)
            .map(|look| {
                let init = self.look_initial(&looks, look);
                let v = init.value(&a.value);
                let text = v.rich().unwrap_or_else(|| vec![Rich::Text(v.to_text())]);
                crate::structure::shell::sign_lines_rich(&text)
            })
            .collect();
        self.sink_targets.push(Target {
            path: n.path.clone(),
            span,
            looks,
            kind: Written::Sign(lines),
            anchors: Vec::new(),
            within: self.switches.within(&n.path),
        });
    }

    // --- the functions -----------------------------------------------------------------------

    /// Every target's update and apply functions and load lines; blocks in a reactive `{% if %}`
    /// are written again when its case comes back ([`Compiler::sink_block_resets`]).
    pub fn sinks(&mut self) {
        if self.sink_targets.is_empty() {
            return;
        }
        let names = self.names.clone();
        let mut load = Function::new();
        load.comment("Values re-applied when the state they read changes (docs/SCRIPT.md, \"Re-applied values at runtime\"): the look shown (set on first load only), then any change.");
        if self
            .sink_targets
            .iter()
            .any(|t| matches!(t.kind, Written::Entity(_)))
        {
            load.cmd(cmd::objective_add(&names.frame_obj("look")));
        }
        let retry = names.id(super::reactive::RETRY);
        for t in self.sink_targets.clone() {
            let tp = names::fn_path(&t.path);
            let want = names.progress(&t.path, "rwant");
            let shown = names.progress(&t.path, "rshown");
            let pending = names.progress(&t.path, "rpending");
            let apply = names.id(&format!("{tp}.rapply"));
            let loc = self.loc(t.span);

            let mut f = Function::new();
            f.comment(&format!(
                "Re-applied ({loc}): the look the state gives; written when it changes."
            ));
            self.emit_look(&mut f, &t.looks, &want);
            f.cmd(cmd::when(
                &cmd::compare(&want.name, &want.obj, "=", &shown.name, &shown.obj),
                &cmd::return_value(1),
            ));
            f.cmd(cmd::score_op(
                &shown.name,
                &shown.obj,
                "=",
                &want.name,
                &want.obj,
            ));
            f.cmd(cmd::return_run(&cmd::call(&apply.to_string())));
            self.emit_fn(names.id(&format!("{tp}.rupdate")), f);

            // Not yet loaded: try again later.
            let wait = |f: &mut Function| {
                f.comment("Not loaded yet: try again later.");
                f.cmd(cmd::score_set(&pending.name, &pending.obj, 1));
                f.cmd(cmd::schedule_replace(
                    &retry.to_string(),
                    super::reactive::RETRY_TICKS,
                ));
                f.cmd(cmd::return_value(0));
            };
            let loaded: Vec<String> = t.anchors.iter().map(|a| cmd::if_loaded(*a)).collect();
            match &t.kind {
                Written::Entity(cmds) => {
                    let one = names.id(&format!("{tp}.rone"));
                    let look = names.frame_obj("look");
                    let mut f = Function::new();
                    f.comment(&format!(
                        "Re-applied ({loc}): every loaded <{}> shows the look in #rwant.",
                        t.path.0.last().map_or("", String::as_str)
                    ));
                    f.cmd(format!(
                        "execute as @e[tag={}] unless score @s {look} = {} {} run {}",
                        names::entity_tag(&names.ns, &t.path),
                        want.name,
                        want.obj,
                        cmd::call(&one.to_string())
                    ));
                    if !loaded.is_empty() {
                        f.cmd(format!(
                            "execute {} run {}",
                            loaded.join(" "),
                            cmd::return_run(&cmd::score_set(&pending.name, &pending.obj, 0))
                        ));
                        wait(&mut f);
                    } else {
                        f.cmd(cmd::return_value(1));
                    }
                    self.emit_fn(apply, f);

                    let mut f = Function::new();
                    f.comment(&format!(
                        "As an entity of <{}> ({loc}): the look in #rwant.",
                        t.path.0.last().map_or("", String::as_str)
                    ));
                    for (k, lines) in cmds.iter().enumerate() {
                        let is_k = cmd::matches(&want.name, &want.obj, &k.to_string());
                        for l in lines {
                            f.cmd(cmd::when(&is_k, l));
                        }
                    }
                    f.cmd(cmd::score_op("@s", &look, "=", &want.name, &want.obj));
                    f.cmd(cmd::return_value(1));
                    self.emit_fn(one, f);
                }
                Written::Container(at, items) => {
                    let one = names.id(&format!("{tp}.rone"));
                    let mut f = Function::new();
                    f.comment(&format!(
                        "Re-applied ({loc}): the container's contents in the look in #rwant, once its chunk is loaded."
                    ));
                    f.cmd(format!(
                        "execute {} run {}",
                        loaded.join(" "),
                        cmd::return_run(&cmd::call(&one.to_string()))
                    ));
                    wait(&mut f);
                    self.emit_fn(apply, f);

                    let guard = self.block_guard(&t.within);
                    let mut f = Function::new();
                    f.comment(&format!(
                        "The contents of the container at {} {} {} in the look in #rwant.",
                        at.x, at.y, at.z
                    ));
                    f.cmd(cmd::score_set(&pending.name, &pending.obj, 0));
                    for (k, list) in items.iter().enumerate() {
                        let cond = format!(
                            "{}{}",
                            guard,
                            cmd::matches(&want.name, &want.obj, &k.to_string())
                        );
                        f.cmd(cmd::when(&cond, &cmd::set_container(*at, list)));
                    }
                    f.cmd(cmd::return_value(1));
                    self.emit_fn(one, f);
                }
                Written::Sign(lines) => {
                    // Written after realize, which knows where the sign went; until then (and
                    // for a building without a drawn sign) nothing.
                    let mut f = Function::new();
                    f.comment("Re-applied sign: where it went is known after realize.");
                    f.cmd(cmd::score_set(&pending.name, &pending.obj, 0));
                    f.cmd(cmd::return_value(1));
                    self.emit_fn(apply, f);
                    let guard = self.block_guard(&t.within);
                    self.signs.push(SignSink {
                        path: t.path.clone(),
                        lines: lines.clone(),
                        guard,
                    });
                }
            }
            load.cmd(cmd::score_init(
                &shown.name,
                &shown.obj,
                t.looks.initial as i32,
            ));
            load.cmd(cmd::call(&names.id(&format!("{tp}.rupdate")).to_string()));
        }
        self.load.extend(&load);
    }

    /// `execute` conditions (ending in a space) under which a block target is written: the
    /// outermost reactive `{% if %}` around it shows its case (its blocks are there).
    fn block_guard(&self, within: &[(usize, usize)]) -> String {
        match within.first() {
            Some(&(s, k)) if self.switches.has_blocks(s) => {
                let b = self
                    .names
                    .progress(&self.switches.list[s].inst.path, "blocks");
                format!("{} ", cmd::matches(&b.name, &b.obj, &k.to_string()))
            }
            _ => String::new(),
        }
    }

    /// What switch `s`'s blocks function runs after placing a case: the block targets in that
    /// case show the initial look again (the case's blocks were drawn so), then the look the
    /// state gives.
    pub(super) fn sink_block_resets(&self, s: usize) -> Vec<String> {
        let mut out = Vec::new();
        for t in &self.sink_targets {
            if matches!(t.kind, Written::Entity(_)) {
                continue;
            }
            let Some(&(outer, k)) = t.within.first() else {
                continue;
            };
            if outer != s {
                continue;
            }
            let b = self
                .names
                .progress(&self.switches.list[s].inst.path, "blocks");
            let shown = self.names.progress(&t.path, "rshown");
            let update = self
                .names
                .id(&format!("{}.rupdate", names::fn_path(&t.path)));
            let is_k = cmd::matches(&b.name, &b.obj, &k.to_string());
            out.push(cmd::when(
                &is_k,
                &cmd::score_set(&shown.name, &shown.obj, t.looks.initial as i32),
            ));
            out.push(cmd::when(&is_k, &cmd::call(&update.to_string())));
        }
        out
    }

    /// The command re-applying an element's entities made just now (as them: `@s`), if the
    /// element has re-applied values.
    pub(super) fn reapply_self(&self, p: &Path) -> Option<String> {
        if !self.reapplied.contains(p) {
            return None;
        }
        let one = self.names.id(&format!("{}.rone", names::fn_path(p)));
        Some(cmd::call(&one.to_string()))
    }

    /// The command re-applying every loaded entity of element `p` that doesn't show the look
    /// (after a reactive `{% if %}` summoned them).
    pub(super) fn reapply_all(&self, p: &Path) -> Option<String> {
        if !self.reapplied.contains(p) {
            return None;
        }
        let want = self.names.progress(p, "rwant");
        let one = self.names.id(&format!("{}.rone", names::fn_path(p)));
        Some(format!(
            "execute as @e[tag={}] unless score @s {} = {} {} run {}",
            names::entity_tag(&self.names.ns, p),
            self.names.frame_obj("look"),
            want.name,
            want.obj,
            cmd::call(&one.to_string())
        ))
    }

    // --- decided at runtime ------------------------------------------------------------------

    /// The looks of what an entity drops (its `<drop>`s and the reactive `{% if %}`s around
    /// and in them): one per combination.
    pub(super) fn drop_looks(&mut self, n: &Instance) -> Option<Looks> {
        let mut d = Decisions::default();
        d.collect(n, &self.initial, &drop_part, &item_param).ok()?;
        self.looks(d, n.span, &format!("the drops of `<{}>`", n.tag))
    }

    /// The looks of a pickup's items.
    pub(super) fn pickup_looks(&mut self, n: &Instance) -> Option<Looks> {
        let mut d = Decisions::default();
        d.collect(n, &self.initial, &|_| true, &item_param).ok()?;
        self.looks(d, n.span, "a `<pickup>`'s items")
    }

    /// A spawner's slots: per slot, the entity it makes in each look (none where that look has
    /// fewer), with the looks.
    pub(super) fn spawner_slots(
        &mut self,
        n: &'a Instance,
    ) -> Option<(Looks, Vec<Vec<Option<&'a Instance>>>)> {
        let mut d = Decisions::default();
        d.collect(n, &self.initial, &|c| !is_entity(c), &|_, _| false)
            .ok()?;
        let looks = self.looks(d, n.span, "a `<spawner>`'s slots")?;
        let per_look: Vec<Vec<&'a Instance>> = (0..looks.count)
            .map(|look| {
                let init = self.look_initial(&looks, look);
                let mut out = Vec::new();
                slot_entities(&init, n, &mut out);
                out
            })
            .collect();
        let slots = per_look.iter().map(Vec::len).max().unwrap_or(0);
        let table = (0..slots)
            .map(|j| per_look.iter().map(|l| l.get(j).copied()).collect())
            .collect();
        Some((looks, table))
    }

    /// `initial` with the choices of look `look` taken as given (for decided values).
    pub(super) fn initial_of(&self, looks: &Looks, look: usize) -> Initial {
        self.look_initial(looks, look)
    }
}

/// The commands writing each look of an entity (as it), for what differs between its looks:
/// its name, its re-applied data, its equipment slots.
fn entity_look_commands(ents: &[Entity]) -> Vec<Vec<String>> {
    let first = &ents[0];
    let differs = |f: &dyn Fn(&Entity) -> String| ents.iter().any(|e| f(e) != f(first));
    let name = differs(&|e| format!("{:?}", e.custom_name));
    let keys = ReapplyKeys {
        silent: differs(&|e| e.silent.to_string()),
        sitting: differs(&|e| e.mob.sitting.to_string()),
        baby: differs(&|e| e.mob.baby.to_string()),
        variant: differs(&|e| format!("{:?}", e.mob.variant)),
    };
    let slot_of = |e: &Entity, s: &str| -> Option<ItemStack> {
        e.equipment
            .iter()
            .find(|(k, _)| k == s)
            .map(|(_, i)| i.clone())
    };
    let mut slots: Vec<String> = Vec::new();
    for e in ents {
        for (s, _) in &e.equipment {
            if !slots.contains(s) {
                slots.push(s.clone());
            }
        }
    }
    let slots: Vec<String> = slots
        .into_iter()
        .filter(|s| ents.iter().any(|e| slot_of(e, s) != slot_of(first, s)))
        .collect();
    let mut out = Vec::new();
    for e in ents {
        let mut lines = Vec::new();
        let mut data = crate::version::chunk::reapply_data(e, keys);
        if name && let Some(n) = &e.custom_name {
            for (k, v) in crate::version::chunk::name_data(n).iter() {
                data.insert(k, v.clone());
            }
        }
        if !slots.is_empty() && e.mob_like() {
            let s: Vec<&str> = slots.iter().map(String::as_str).collect();
            for (k, v) in crate::version::chunk::no_drop_chances(&s).iter() {
                data.insert(k, v.clone());
            }
        }
        if name && e.custom_name.is_none() {
            lines.push(cmd::remove_name_self());
        }
        if !data.is_empty() {
            lines.push(cmd::merge_self(data));
        }
        for s in &slots {
            lines.push(cmd::replace_equipment_self(s, slot_of(e, s).as_ref()));
        }
        out.push(lines);
    }
    out
}

/// After realize: each re-applied sign's `rapply` (once its chunk is loaded) and `rone`
/// (writing the look in `#rwant`), where realize drew it. A building without a drawn sign
/// keeps the stand-in (nothing).
pub fn sign_functions(
    names: &names::Names,
    signs: &[SignSink],
    at: &BTreeMap<Path, BlockPos>,
) -> Vec<(crate::datapack::ResourceId, Function)> {
    let mut out = Vec::new();
    let retry = names.id(super::reactive::RETRY);
    for s in signs {
        let Some(&pos) = at.get(&s.path) else {
            continue;
        };
        let tp = names::fn_path(&s.path);
        let want = names.progress(&s.path, "rwant");
        let pending = names.progress(&s.path, "rpending");
        let one = names.id(&format!("{tp}.rone"));
        let mut f = Function::new();
        f.comment("Re-applied sign: the look in #rwant, once its chunk is loaded.");
        f.cmd(format!(
            "execute {} run {}",
            cmd::if_loaded(pos),
            cmd::return_run(&cmd::call(&one.to_string()))
        ));
        f.comment("Not loaded yet: try again later.");
        f.cmd(cmd::score_set(&pending.name, &pending.obj, 1));
        f.cmd(cmd::schedule_replace(
            &retry.to_string(),
            super::reactive::RETRY_TICKS,
        ));
        f.cmd(cmd::return_value(0));
        out.push((names.id(&format!("{tp}.rapply")), f));

        let mut f = Function::new();
        f.comment(&format!(
            "The sign at {} {} {} in the look in #rwant.",
            pos.x, pos.y, pos.z
        ));
        f.cmd(cmd::score_set(&pending.name, &pending.obj, 0));
        for (k, lines) in s.lines.iter().enumerate() {
            let cond = format!(
                "{}{}",
                s.guard,
                cmd::matches(&want.name, &want.obj, &k.to_string())
            );
            f.cmd(cmd::when(&cond, &cmd::set_sign(pos, lines)));
        }
        f.cmd(cmd::return_value(1));
        out.push((one, f));
    }
    out
}
