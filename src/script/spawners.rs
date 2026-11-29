//! Spawners (docs/SCRIPT.md, "Spawners"): a `<spawner>` is a zone layout placed (a few cells
//! of floor, [`crate::layout::SPAWNER_ZONE`]) where the datapack makes its mobs, not the
//! vanilla spawner block.
//!
//! Every [`SPAWNER_TICKS`] ticks `sys/spawners` checks each spawner whose chunk is loaded (and,
//! with `trigger="near"`, that a player is within `radius`): its mobs that strayed beyond
//! `leash` are brought back; the first time, `count` of each mob template appear on its cells;
//! later, with `respawn={40s}`, one more appears `respawn` after the spawner noticed one
//! missing, until there are `count` again. Without `respawn`, the dead stay dead.
//!
//! The mobs carry `<ns>.sp.<spawner>` and the tags of the reactive `{% if %}`s around the
//! spawner, so a switch that stops showing it removes them; the spawner then runs only while
//! its case shows (its checks are guarded by the switches' `#shown`), and starts afresh when
//! it shows again ([`Compiler::spawner_resets`]).
//!
//! `spawn_near(at, <x/>)` makes the mobs of an element right away, near `at`
//! ([`Compiler::spawn_near`]).

use super::entities::Place;
use super::ir::{Emitter, Ir, Num};
use super::names;
use super::{Compiler, Unsup};
use crate::datapack::Function;
use crate::expand::{Instance, Kind, Value};
use crate::syntax::ast::Registry;
use crate::syntax::source::Span;
use crate::version::commands as cmd;

/// How often spawners are checked, in ticks.
pub const SPAWNER_TICKS: u32 = 20;
/// The radius of `trigger="near"` without a `radius`.
pub const NEAR_RADIUS: i32 = 8;
/// The most mobs one spawner (or one `spawn_near`) makes at a time.
pub const MAX_BATCH: i32 = 16;

/// The entity templates of an element: its entity descendants, not looking inside entities.
pub fn templates(n: &Instance) -> Vec<&Instance> {
    let mut out = Vec::new();
    fn walk<'n>(n: &'n Instance, out: &mut Vec<&'n Instance>) {
        for c in &n.children {
            match &c.kind {
                Kind::Vanilla {
                    registry: Registry::Entity,
                    ..
                } => out.push(c),
                _ => walk(c, out),
            }
        }
    }
    walk(n, &mut out);
    out
}

impl<'a> Compiler<'a> {
    /// Every laid-out spawner's checks, and the timer running them.
    pub fn spawners(&mut self) {
        let nodes: Vec<&'a Instance> = self
            .tree
            .nodes
            .values()
            .copied()
            .filter(|n| n.kind == Kind::Native("spawner".into()))
            .collect();
        let mut poll = Function::new();
        for n in nodes {
            // Laid out (spawners in elements a script spawns aren't: `spawn_near` makes those).
            let Some(&(min, size)) = self.tree.boxes.get(&n.path) else {
                continue;
            };
            let within = self.switches.within(&n.path);
            let live = within.iter().all(|&(s, _)| self.switch_conds[s].is_some());
            if !live && !self.switches.shown_initially(&n.path) {
                continue;
            }
            let guard: Vec<String> = if live {
                within
                    .iter()
                    .map(|&(s, k)| {
                        let h = self
                            .names
                            .progress(&self.switches.list[s].inst.path, "shown");
                        cmd::matches(&h.name, &h.obj, &k.to_string())
                    })
                    .collect()
            } else {
                Vec::new()
            };
            let cells: Vec<[f64; 3]> = (0..size.d)
                .flat_map(|z| (0..size.w).map(move |x| (x, z)))
                .map(|(x, z)| {
                    [
                        f64::from(min.x + x) + 0.5,
                        f64::from(min.y),
                        f64::from(min.z + z) + 0.5,
                    ]
                })
                .collect();
            let centre = [
                f64::from(min.x) + f64::from(size.w) / 2.0,
                f64::from(min.y),
                f64::from(min.z) + f64::from(size.d) / 2.0,
            ];
            let Some(check) = self.spawner_fns(n, &cells, centre) else {
                continue;
            };
            let attr = |k: &str| n.attr(k).map(|a| self.initial.value(&a.value));
            let near =
                matches!(attr("trigger"), Some(Value::Enum { variant, .. }) if variant == "near");
            let radius = match attr("radius") {
                Some(Value::Int(r)) if r > 0 => r,
                _ => NEAR_RADIUS,
            };
            let mut conds = guard;
            conds.push(cmd::if_loaded(crate::world::BlockPos::new(
                min.x, min.y, min.z,
            )));
            if near {
                conds.push(format!(
                    "positioned {} if entity {}",
                    cmd::pos(centre),
                    cmd::players_within(radius as u32)
                ));
            }
            poll.cmd(format!(
                "execute {} run {}",
                conds.join(" "),
                cmd::call(&check.to_string())
            ));
            if live && !within.is_empty() {
                let sweep = self.spawner_sweep(n);
                for &(s, k) in &within {
                    let h = self
                        .names
                        .progress(&self.switches.list[s].inst.path, "shown");
                    poll.cmd(format!(
                        "execute {} if entity @e[tag={},limit=1] run {}",
                        cmd::not_matches(&h.name, &h.obj, &k.to_string()),
                        self.spawner_tag(&n.path),
                        cmd::call(&sweep.to_string())
                    ));
                }
            }
        }
        if poll.is_empty() {
            return;
        }
        let id = self.names.id("sys/spawners");
        let mut f = Function::new();
        f.comment(&format!(
            "Every {SPAWNER_TICKS} ticks: each spawner whose chunk is loaded (and whose players are near)."
        ));
        f.extend(&poll);
        f.cmd(cmd::schedule_replace(&id.to_string(), SPAWNER_TICKS));
        f.cmd(cmd::return_value(1));
        self.emit_fn(id.clone(), f);
        self.load
            .comment("Spawners (docs/SCRIPT.md, \"Spawners\").");
        self.load
            .cmd(cmd::schedule_replace(&id.to_string(), SPAWNER_TICKS));
    }

    /// `<spawner>.sweep`: removes the spawner's mobs, out of sight, as a switch's `apply`
    /// does. `sys/spawners` runs it while a switch around the spawner hides it: the switch's
    /// change removes only the mobs that are loaded then, and one standing in a chunk whose
    /// entities weren't loaded (a mob that wandered or was chased off, or a neighbouring chunk
    /// still loading as the players come back) would otherwise outlive its spawner.
    fn spawner_sweep(&mut self, n: &Instance) -> crate::datapack::ResourceId {
        let sp = names::fn_path(&n.path);
        let tag = self.spawner_tag(&n.path);
        let id = self.names.id(&format!("{sp}.sweep"));
        let mut f = Function::new();
        f.comment(&format!(
            "<spawner> ({}) hidden by its `{{% if %}}`: its mobs left behind go too.",
            self.loc(n.span)
        ));
        f.cmd(cmd::tag_add(
            &format!("@e[tag={tag}]"),
            &self.names.frame_tag("dead"),
        ));
        for line in cmd::remove_tagged(&tag) {
            f.cmd(line);
        }
        f.cmd(cmd::return_value(1));
        self.emit_fn(id.clone(), f);
        id
    }

    /// `<spawner>.check`, `.fill` and `.one`; `None` for a spawner without mobs.
    fn spawner_fns(
        &mut self,
        n: &'a Instance,
        cells: &[[f64; 3]],
        centre: [f64; 3],
    ) -> Option<crate::datapack::ResourceId> {
        let temps = templates(n);
        if temps.is_empty() {
            self.warn(
                n.span,
                "this `<spawner>` has no mob to spawn".into(),
                Some(
                    "put the entity it makes inside it: `<spawner count={3}><zombie/></spawner>`"
                        .into(),
                ),
            );
            return None;
        }
        let sp = names::fn_path(&n.path);
        let tag = self.spawner_tag(&n.path);
        let dead = self.names.frame_tag("dead");
        let mine = format!("@e[tag={tag},tag=!{dead}]");
        let st = |c: &Compiler<'_>, f: &str| c.names.progress(&n.path, f);
        let (done, count_h, next, k) = (
            st(self, "done"),
            st(self, "n"),
            st(self, "next"),
            st(self, "k"),
        );
        let respawn = n.attr("respawn").map(|a| self.initial.value(&a.value));
        let leash = n.attr("leash").map(|a| self.initial.value(&a.value));
        let count = match n.attr("count").map(|a| a.value.clone()) {
            Some(v) => match self.value_ir(&self.initial_or_runtime(&v), Num::Int, n.span) {
                Ok(ir) => ir,
                Err(u) => {
                    self.unsupported(&u);
                    Ir::Const(1, Num::Int)
                }
            },
            None => Ir::Const(1, Num::Int),
        };
        let respawn = match respawn {
            Some(Value::Duration(t)) if t > 0 => Some(t),
            _ => None,
        };
        let leash = match leash {
            Some(Value::Int(l)) if l > 0 => Some(l),
            _ => None,
        };

        // `.one`: one of each template, on the next cell.
        let one = self.names.id(&format!("{sp}.one"));
        let mut f = Function::new();
        f.comment(&format!(
            "<spawner> ({}): one more of each mob, on its next cell.",
            self.loc(n.span)
        ));
        f.cmd(cmd::score_add(&k.name, &k.obj, 1));
        f.cmd(cmd::when(
            &cmd::matches(&k.name, &k.obj, &format!("{}..", cells.len())),
            &cmd::score_set(&k.name, &k.obj, 0),
        ));
        for t in &temps {
            let summon = self.summon_id(&t.path);
            for (i, c) in cells.iter().enumerate() {
                f.cmd(format!(
                    "execute {} {} positioned {} run {}",
                    cmd::matches(&k.name, &k.obj, &i.to_string()),
                    cmd::IN_OVERWORLD,
                    cmd::pos(*c),
                    cmd::call(&summon.to_string())
                ));
            }
        }
        f.cmd(cmd::return_value(1));
        self.emit_fn(one.clone(), f);

        // `.fill`: the first batch.
        let fill = self.names.id(&format!("{sp}.fill"));
        let mut f = Function::new();
        f.comment("The first time: `count` of each mob.");
        f.cmd(cmd::score_set(&done.name, &done.obj, 1));
        self.repeat(
            &mut f,
            &format!("{sp}.fill"),
            &count,
            &one.to_string(),
            n.span,
        );
        f.cmd(cmd::return_value(1));
        self.emit_fn(fill.clone(), f);

        // `.check`
        let check = self.names.id(&format!("{sp}.check"));
        let mut f = Function::new();
        f.comment(&format!(
            "<spawner> ({}): its mobs, and whether more are due.",
            self.loc(n.span)
        ));
        if let Some(l) = leash {
            f.comment(&format!(
                "`leash`: mobs more than {l} blocks away come back."
            ));
            f.cmd(format!(
                "execute as {mine} unless entity @s[x={},y={},z={},distance=..{l}] run {}",
                cmd::num(centre[0]),
                cmd::num(centre[1]),
                cmd::num(centre[2]),
                cmd::tp("@s", centre)
            ));
        }
        f.cmd(format!(
            "execute store result score {} {} if entity {mine}",
            count_h.name, count_h.obj
        ));
        f.cmd(cmd::when(
            &cmd::not_matches(&done.name, &done.obj, "1"),
            &cmd::return_run(&cmd::call(&fill.to_string())),
        ));
        if let Some(r) = respawn {
            f.comment(&format!(
                "`respawn`: one more {r} ticks after one went missing."
            ));
            let mut em = Emitter::new(&self.names);
            let want = em.eval(&mut f, &count);
            let full = match want {
                super::ir::Opnd::Const(c) => {
                    cmd::matches(&count_h.name, &count_h.obj, &format!("{c}.."))
                }
                super::ir::Opnd::Score(h) => {
                    cmd::compare(&count_h.name, &count_h.obj, ">=", &h.name, &h.obj)
                }
            };
            f.cmd(cmd::when(
                &full,
                &cmd::return_run(&cmd::score_reset(&next.name, &next.obj)),
            ));
            let clock = self.names.sys("clock");
            let due = self.names.sys("due");
            f.cmd(cmd::store_result(&clock.name, &clock.obj, &cmd::gametime()));
            f.cmd(cmd::score_op(
                &due.name,
                &due.obj,
                "=",
                &clock.name,
                &clock.obj,
            ));
            f.cmd(cmd::score_add(
                &due.name,
                &due.obj,
                i32::try_from(r).unwrap_or(i32::MAX),
            ));
            f.cmd(cmd::when(
                &cmd::unset(&next.name, &next.obj),
                &cmd::score_op(&next.name, &next.obj, "=", &due.name, &due.obj),
            ));
            f.cmd(cmd::when(
                &cmd::compare(&clock.name, &clock.obj, ">=", &next.name, &next.obj),
                &cmd::score_reset(&next.name, &next.obj),
            ));
            f.cmd(cmd::when(
                &cmd::unset(&next.name, &next.obj),
                &cmd::call(&one.to_string()),
            ));
        }
        f.cmd(cmd::return_value(1));
        self.emit_fn(check.clone(), f);
        Some(check)
    }

    /// A value as the initial world has it, unless it reads runtime state (then as is).
    fn initial_or_runtime(&self, v: &Value) -> Value {
        if v.is_runtime() {
            v.clone()
        } else {
            self.initial.value(v)
        }
    }

    /// Runs `function` `count` times (at most [`MAX_BATCH`]): unrolled for a constant, else a
    /// counting loop `<base>.rep`.
    fn repeat(&mut self, f: &mut Function, base: &str, count: &Ir, function: &str, span: Span) {
        if let Some(c) = count.as_const() {
            if c > MAX_BATCH {
                self.warn(
                    span,
                    format!("at most {MAX_BATCH} mobs appear at once; this asks for {c}"),
                    None,
                );
            }
            for _ in 0..c.clamp(0, MAX_BATCH) {
                f.cmd(cmd::call(function));
            }
            return;
        }
        let h = self.names.var(base, "rep");
        let mut em = Emitter::new(&self.names);
        em.store(f, count, &h);
        f.cmd(cmd::when(
            &cmd::matches(&h.name, &h.obj, &format!("{}..", MAX_BATCH + 1)),
            &cmd::score_set(&h.name, &h.obj, MAX_BATCH),
        ));
        let rep = self.names.id(&format!("{base}.rep"));
        let mut g = Function::new();
        g.comment("One more, while the count lasts.");
        g.cmd(cmd::when(
            &cmd::matches(&h.name, &h.obj, "..0"),
            &cmd::return_value(0),
        ));
        g.cmd(cmd::score_add(&h.name, &h.obj, -1));
        g.cmd(cmd::call(function));
        g.cmd(cmd::return_run(&cmd::call(&rep.to_string())));
        self.emit_fn(rep.clone(), g);
        f.cmd(cmd::call(&rep.to_string()));
    }

    /// What a switch's `apply` does to the spawners in it before it changes: they start afresh
    /// when their case shows again.
    pub fn spawner_resets(&self, switch: usize) -> Vec<String> {
        let mut out = Vec::new();
        for (p, (_, within)) in &self.switches.spawners {
            if within.iter().any(|&(s, _)| s == switch) {
                for f in ["done", "next", "k"] {
                    let h = self.names.progress(p, f);
                    out.push(cmd::score_reset(&h.name, &h.obj));
                }
            }
        }
        out
    }

    /// `spawn_near(at, <x/>)`: the mobs of the element `built` (expansion made it, in the
    /// calling instance's scope) appear where `at` is: for each spawner in it, `count` of each
    /// of its mobs; else each entity in it. A reactive `{% if %}` in it is decided now.
    pub fn spawn_near(
        &mut self,
        names_base: &str,
        f: &mut Function,
        at: &Place,
        built: &'a Instance,
        span: Span,
    ) -> Result<(), Unsup> {
        let mut jobs: Vec<(Vec<Ir>, Ir, &'a Instance)> = Vec::new();
        self.spawn_jobs(built, &mut Vec::new(), &mut jobs)?;
        if jobs.is_empty() {
            return Err(Unsup::new(
                span,
                "`spawn_near` of something without entities",
            ));
        }
        for (i, (conds, count, t)) in jobs.into_iter().enumerate() {
            let summon = self.summon_id(&t.path);
            // The summon, where `at` is.
            let here = self.names.id(&format!("{names_base}.near{}", i + 1));
            let mut g = Function::new();
            g.comment(&format!("spawn_near: a <{}> where `at` is.", t.tag));
            g.cmd(self.at_place(at, &cmd::call(&summon.to_string())));
            g.cmd(cmd::return_value(1));
            self.emit_fn(here.clone(), g);
            let mut body = Function::new();
            let base = format!("{names_base}.near{}", i + 1);
            self.repeat(&mut body, &base, &count, &here.to_string(), span);
            if conds.is_empty() {
                f.extend(&body);
                continue;
            }
            // Under the reactive conditions around it.
            let gate = self.names.id(&format!("{base}.if"));
            let mut g = Function::new();
            g.comment("spawn_near: only while the element's reactive `{% if %}` shows it.");
            g.extend(&body);
            g.cmd(cmd::return_value(1));
            self.emit_fn(gate.clone(), g);
            let mut em = Emitter::new(&self.names);
            let all = conds
                .into_iter()
                .reduce(|a, b| Ir::And(Box::new(a), Box::new(b)))
                .unwrap_or(Ir::bool(true));
            let c = em.cond(f, &all);
            f.cmd(cmd::when(&c, &cmd::call(&gate.to_string())));
        }
        Ok(())
    }

    /// The (conditions, count, template) of each mob kind in a spawned element.
    fn spawn_jobs(
        &mut self,
        n: &'a Instance,
        conds: &mut Vec<Ir>,
        out: &mut Vec<(Vec<Ir>, Ir, &'a Instance)>,
    ) -> Result<(), Unsup> {
        match &n.kind {
            Kind::Switch => {
                // Each case under "it holds, and none before it did".
                let mut before: Vec<Ir> = Vec::new();
                for case in &n.children {
                    let c = match &case.kind {
                        Kind::Case { cond: Some(v) } => {
                            Some(self.value_ir(v, Num::Bool, case.span)?)
                        }
                        _ => None,
                    };
                    let mark = conds.len();
                    conds.extend(before.iter().map(|b| super::ir::not(b.clone())));
                    if let Some(c) = &c {
                        conds.push(c.clone());
                    }
                    self.spawn_jobs(case, conds, out)?;
                    conds.truncate(mark);
                    if let Some(c) = c {
                        before.push(c);
                    }
                }
                Ok(())
            }
            Kind::Native(k) if k == "spawner" => {
                let count = match n.attr("count").map(|a| a.value.clone()) {
                    Some(v) => self.value_ir(&v, Num::Int, n.span)?,
                    None => Ir::Const(1, Num::Int),
                };
                for t in templates(n) {
                    out.push((conds.clone(), count.clone(), t));
                }
                Ok(())
            }
            Kind::Vanilla {
                registry: Registry::Entity,
                ..
            } => {
                let count = match n.attr("count").map(|a| a.value.clone()) {
                    Some(v) => self.value_ir(&v, Num::Int, n.span)?,
                    None => Ir::Const(1, Num::Int),
                };
                out.push((conds.clone(), count, n));
                Ok(())
            }
            _ => {
                for c in &n.children {
                    self.spawn_jobs(c, conds, out)?;
                }
                Ok(())
            }
        }
    }
}
