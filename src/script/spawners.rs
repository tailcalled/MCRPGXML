//! Spawners (docs/SCRIPT.md, "Spawners"): a `<spawner>` is a zone layout placed (a few cells
//! of floor, [`crate::layout::SPAWNER_ZONE`]) where the datapack makes its mobs, not the
//! vanilla spawner block.
//!
//! Every [`SPAWNER_TICKS`] ticks `sys/spawners` checks each spawner whose chunk is loaded (and,
//! with `trigger="near"`, that a player is within `radius`): its mobs that strayed beyond
//! `leash` are brought back; the first time, one mob appears for each of its *slots* (each
//! entity element in it is one slot: several are written out or made with `{% for %}`); later,
//! with `respawn={40s}`, a slot whose mob is gone gets a new one `respawn` after the spawner
//! noticed, the same element (its own compile-time picks). Without `respawn`, the dead stay
//! dead.
//!
//! The mobs carry `<ns>.sp.<spawner>` and the tags of the reactive `{% if %}`s around the
//! spawner, so a switch that stops showing it removes them; the spawner then runs only while
//! its case shows (its checks are guarded by the switches' `#shown`), and starts afresh when
//! it shows again ([`Compiler::spawner_resets`]). While it is hidden, its mobs that were in
//! unloaded chunks when the switch changed are swept away as they load ([`Compiler::spawners`]).
//!
//! `spawn_near(at, <x/>)` makes the mobs of an element right away, near `at`
//! ([`Compiler::spawn_near`]).

use super::entities::Place;
use super::flow::Num;
use super::flow::value::ValFn;
use super::names;
use super::{Compiler, Unsup};
use crate::datapack::Function;
use crate::expand::{Instance, Kind, Path, Value};
use crate::syntax::ast::Registry;
use crate::syntax::source::Span;
use crate::version::commands as cmd;

/// How often spawners are checked, in ticks.
pub const SPAWNER_TICKS: u32 = 20;
/// The radius of `trigger="near"` without a `radius`.
pub const NEAR_RADIUS: i32 = 8;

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
        // One entry per spawner: its check, and its sweeps.
        let mut entries: Vec<Vec<String>> = Vec::new();
        for n in nodes {
            let mut poll: Vec<String> = Vec::new();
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
            poll.push(format!(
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
                    poll.push(format!(
                        "execute {} if entity @e[tag={},limit=1] run {}",
                        cmd::not_matches(&h.name, &h.obj, &k.to_string()),
                        self.spawner_tag(&n.path),
                        cmd::call(&sweep.to_string())
                    ));
                }
            }
            entries.push(poll);
        }
        if entries.is_empty() {
            return;
        }
        self.add_timer(
            "sys/spawners",
            SPAWNER_TICKS,
            &format!(
                "Every {SPAWNER_TICKS} ticks: each spawner whose chunk is loaded (and whose players are near)."
            ),
            entries,
        );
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
        for line in cmd::remove_tagged(&tag, &crate::realize::rider_tag(&self.names.ns)) {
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
        // Each slot's entity in each look (a reactive `{% if %}` in the spawner is decided at
        // each spawn): slot `i` is the `i`-th entity of the look the state gives then.
        let (looks, slots) = match self.spawner_slots(n) {
            Some(s) => s,
            None => (
                super::sinks::Looks::one(),
                templates(n).into_iter().map(|t| vec![Some(t)]).collect(),
            ),
        };
        if slots.is_empty() {
            self.warn(
                n.span,
                "this `<spawner>` has no mob to spawn".into(),
                Some(
                    "put the entities it makes inside it, one per mob: `<spawner><zombie/><zombie/></spawner>`"
                        .into(),
                ),
            );
            return None;
        }
        let max_batch = crate::limits::get(crate::limits::SPAWN_BATCH);
        if slots.len() > max_batch {
            self.warn(
                n.span,
                format!(
                    "this `<spawner>` makes {} mobs at once; at most {max_batch} is the budget",
                    slots.len()
                ),
                Some(crate::limits::note(crate::limits::SPAWN_BATCH)),
            );
        }
        let sp = names::fn_path(&n.path);
        let tag = self.spawner_tag(&n.path);
        let dead = self.names.frame_tag("dead");
        let mine = format!("@e[tag={tag},tag=!{dead}]");
        let (done, alive) = (
            self.names.progress(&n.path, "done"),
            self.names.progress(&n.path, "n"),
        );
        let respawn = match n.attr("respawn").map(|a| self.initial.value(&a.value)) {
            Some(Value::Duration(t)) if t > 0 => Some(t),
            _ => None,
        };
        let leash = match n.attr("leash").map(|a| self.initial.value(&a.value)) {
            Some(Value::Int(l)) if l > 0 => Some(l),
            _ => None,
        };
        // Slot `i`'s mob: summoned on cell `i` (round the cells), carrying the slot's own
        // element tag; with several looks, the look's entity (in `#<spawner>.slook`, computed
        // just before).
        let at = self.names.progress(&n.path, "slook");
        let summon_slot = |c: &mut Compiler<'a>, i: usize, ts: &[Option<&'a Instance>]| {
            let mut out = Vec::new();
            for (look, t) in ts.iter().enumerate() {
                let Some(t) = t else { continue };
                let summon = c.summon_id(&t.path);
                let line = format!(
                    "execute {} positioned {} run {}",
                    cmd::IN_OVERWORLD,
                    cmd::pos(cells[i % cells.len()]),
                    cmd::call(&summon.to_string())
                );
                out.push(if ts.len() > 1 {
                    cmd::when(&cmd::matches(&at.name, &at.obj, &look.to_string()), &line)
                } else {
                    line
                });
            }
            out
        };

        // `.fill`: the first time, every slot's mob.
        let fill = self.names.id(&format!("{sp}.fill"));
        let mut f = Function::new();
        f.comment(&format!(
            "<spawner> ({}), the first time: one mob in each of its {} slots.",
            self.loc(n.span),
            slots.len()
        ));
        f.cmd(cmd::score_set(&done.name, &done.obj, 1));
        if looks.varies() {
            f.comment("Which mobs: decided now.");
            self.emit_look(&mut f, &looks, &at);
        }
        for (i, ts) in slots.iter().enumerate() {
            for line in summon_slot(self, i, ts) {
                f.cmd(line);
            }
        }
        f.cmd(cmd::return_value(1));
        self.emit_fn(fill.clone(), f);

        // `.check`
        let check = self.names.id(&format!("{sp}.check"));
        let mut f = Function::new();
        f.comment(&format!(
            "<spawner> ({}): its mobs, and whether one is due again.",
            self.loc(n.span)
        ));
        if let Some(l) = leash {
            f.comment(&format!(
                "`leash`: mobs more than {l} blocks away come back."
            ));
            let back = self.names.id(&format!("{sp}.leash"));
            let stand = self.stand_fn();
            let mut g = Function::new();
            g.comment(
                "A mob of the spawner that strayed: back to its middle, standing on what is there.",
            );
            g.cmd(cmd::tp("@s", centre));
            g.cmd(format!(
                "execute at @s run {}",
                cmd::call(&stand.to_string())
            ));
            g.cmd(cmd::return_value(1));
            self.emit_fn(back.clone(), g);
            f.cmd(format!(
                "execute as {mine} unless entity @s[x={},y={},z={},distance=..{l}] run {}",
                cmd::num(centre[0]),
                cmd::num(centre[1]),
                cmd::num(centre[2]),
                cmd::call(&back.to_string())
            ));
        }
        f.cmd(format!(
            "execute store result score {} {} if entity {mine}",
            alive.name, alive.obj
        ));
        f.cmd(cmd::when(
            &cmd::not_matches(&done.name, &done.obj, "1"),
            &cmd::return_run(&cmd::call(&fill.to_string())),
        ));
        if let Some(r) = respawn {
            f.comment(&format!(
                "`respawn`: a slot whose mob is gone gets a new one {r} ticks after the spawner noticed."
            ));
            f.cmd(cmd::when(
                &cmd::matches(&alive.name, &alive.obj, &format!("{}..", slots.len())),
                &cmd::return_value(1),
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
            for (i, ts) in slots.iter().enumerate() {
                let alts: Vec<&Instance> = ts.iter().flatten().copied().collect();
                let Some(t) = alts.first() else {
                    continue;
                };
                let next = self.names.progress(&t.path, "next");
                let slot = self.names.id(&format!("{sp}.slot{}", i + 1));
                let mut g = Function::new();
                g.comment(&format!(
                    "Slot {} of <spawner> ({}) has no mob: one more when it is due.",
                    i + 1,
                    self.loc(n.span)
                ));
                g.cmd(cmd::when(
                    &cmd::unset(&next.name, &next.obj),
                    &cmd::score_op(&next.name, &next.obj, "=", &due.name, &due.obj),
                ));
                g.cmd(cmd::when(
                    &cmd::compare(&clock.name, &clock.obj, "<", &next.name, &next.obj),
                    &cmd::return_value(0),
                ));
                g.cmd(cmd::score_reset(&next.name, &next.obj));
                if looks.varies() {
                    self.emit_look(&mut g, &looks, &at);
                }
                for line in summon_slot(self, i, ts) {
                    g.cmd(line);
                }
                g.cmd(cmd::return_value(1));
                self.emit_fn(slot.clone(), g);
                // Empty while none of its entities (in any look) is alive.
                let mut empty: Vec<String> = Vec::new();
                for a in &alts {
                    let c = format!(
                        "unless entity @e[tag={},tag={tag},tag=!{dead},limit=1]",
                        crate::script::names::entity_tag(&self.names.ns, &a.path)
                    );
                    if !empty.contains(&c) {
                        empty.push(c);
                    }
                }
                f.cmd(format!(
                    "execute {} run {}",
                    empty.join(" "),
                    cmd::call(&slot.to_string())
                ));
            }
        }
        f.cmd(cmd::return_value(1));
        self.emit_fn(check.clone(), f);
        Some(check)
    }

    /// What a switch's `apply` does to the spawners in it before it changes: they start afresh
    /// when their case shows again.
    pub fn spawner_resets(&self, switch: usize) -> Vec<String> {
        let mut out = Vec::new();
        for (p, (_, within)) in &self.switches.spawners {
            if within.iter().any(|&(s, _)| s == switch) {
                let h = self.names.progress(p, "done");
                out.push(cmd::score_reset(&h.name, &h.obj));
                for t in self.tree.node(p).map(templates).unwrap_or_default() {
                    let h = self.names.progress(&t.path, "next");
                    out.push(cmd::score_reset(&h.name, &h.obj));
                }
            }
        }
        out
    }

    /// `spawn_near(at, <x/>)`: the mobs of the element `built` (expansion made it, in the
    /// calling instance's scope) appear where `at` is: one in each slot of each spawner in it,
    /// else each entity in it. A reactive `{% if %}` in it is decided now.
    pub fn spawn_near(
        &mut self,
        names_base: &str,
        f: &mut Function,
        at: &Place,
        built: &'a Instance,
        span: Span,
    ) -> Result<(), Unsup> {
        let mut jobs: Vec<(Vec<(bool, Value)>, &'a Instance)> = Vec::new();
        self.spawn_jobs(built, &mut Vec::new(), &mut jobs)?;
        if jobs.is_empty() {
            return Err(Unsup::new(
                span,
                "`spawn_near` of something without entities",
            ));
        }
        let max_batch = crate::limits::get(crate::limits::SPAWN_BATCH);
        if jobs.len() > max_batch {
            self.warn(
                span,
                format!(
                    "this makes up to {} mobs at once; at most {max_batch} is the budget",
                    jobs.len()
                ),
                Some(crate::limits::note(crate::limits::SPAWN_BATCH)),
            );
        }
        for (i, (conds, t)) in jobs.into_iter().enumerate() {
            let summon = self.summon_id(&t.path);
            let here = self.at_place(at, &cmd::call(&summon.to_string()));
            if conds.is_empty() {
                f.cmd(here);
                continue;
            }
            // Under the reactive conditions around it.
            let gate = self.names.id(&format!("{names_base}.near{}", i + 1));
            let mut g = Function::new();
            g.comment(&format!(
                "spawn_near: a <{}>, only while the element's reactive `{{% if %}}` shows it.",
                t.tag
            ));
            g.cmd(here);
            g.cmd(cmd::return_value(1));
            self.emit_fn(gate.clone(), g);
            let refs: Vec<(bool, &Value)> = conds.iter().map(|(n, v)| (*n, v)).collect();
            let all = self.conds_fn(&refs, span)?;
            let mut base = 0;
            let c = self.value_cond(&format!("{names_base}.near{}", i + 1), f, &all, &mut base);
            f.cmd(cmd::when(&c, &cmd::call(&gate.to_string())));
        }
        Ok(())
    }

    /// The (conditions, entity) of each mob a spawned element makes: each slot of its
    /// spawners, each entity outside them.
    fn spawn_jobs(
        &mut self,
        n: &'a Instance,
        conds: &mut Vec<(bool, Value)>,
        out: &mut Vec<(Vec<(bool, Value)>, &'a Instance)>,
    ) -> Result<(), Unsup> {
        match &n.kind {
            Kind::Switch => {
                // Each case under "it holds, and none before it did".
                let mut before: Vec<Value> = Vec::new();
                for case in &n.children {
                    let c = match &case.kind {
                        Kind::Case { cond: Some(v) } => {
                            // Checked here: an error now rather than at the call.
                            self.value_fn(v, Num::Bool, case.span)?;
                            Some(v.clone())
                        }
                        _ => None,
                    };
                    let mark = conds.len();
                    conds.extend(before.iter().map(|b| (true, b.clone())));
                    if let Some(c) = &c {
                        conds.push((false, c.clone()));
                    }
                    self.spawn_jobs(case, conds, out)?;
                    conds.truncate(mark);
                    if let Some(c) = c {
                        before.push(c);
                    }
                }
                Ok(())
            }
            // A spawner's slots are its entities, each under the reactive `{% if %}`s around it
            // (decided now), like any other entity in the element.
            Kind::Vanilla {
                registry: Registry::Entity,
                ..
            } => {
                out.push((conds.clone(), n));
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

/// Mobs `spawn_near` made under a reactive `{% if %}` in the spawned element go when the case
/// they were made under stops holding (docs/SCRIPT.md, "Spawners"): each such switch has a
/// watcher of what its conditions read (`<switch>.spawned`, like a switch's `update`), which
/// works out the case that holds now (`#<switch>.want`) and removes the mobs of every other
/// case (tagged `<ns>.case.<switch>.c<k>`). Mobs in chunks that weren't loaded then are swept
/// as they load (`sys/spawned`, every [`SPAWNER_TICKS`] ticks, as hidden spawners are).
impl Compiler<'_> {
    /// Finds the reactive `{% if %}`s in spawned elements and watches their conditions.
    /// Runs before anything assigning is compiled.
    pub fn spawned_watch(&mut self) {
        let roots: Vec<Path> = self
            .tree
            .nodes
            .keys()
            .filter(|p| super::tree::is_spawned(p))
            .cloned()
            .collect();
        let mut switches: Vec<&Instance> = Vec::new();
        fn walk<'n>(n: &'n Instance, out: &mut Vec<&'n Instance>) {
            if let Kind::Vanilla {
                registry: Registry::Entity,
                ..
            } = &n.kind
            {
                return;
            }
            if n.kind == Kind::Switch {
                out.push(n);
            }
            for c in &n.children {
                walk(c, out);
            }
        }
        for r in &roots {
            if let Some(n) = self.tree.node(r) {
                walk(n, &mut switches);
            }
        }
        for sw in switches {
            let mut conds = Vec::new();
            let mut ok = true;
            for case in &sw.children {
                match &case.kind {
                    Kind::Case { cond: Some(v) } => match self.value_fn(v, Num::Bool, case.span) {
                        Ok(ir) => conds.push(Some(ir)),
                        Err(_) => {
                            ok = false;
                            break;
                        }
                    },
                    _ => conds.push(None),
                }
            }
            if !ok {
                continue;
            }
            let irs: Vec<&ValFn> = conds.iter().flatten().collect();
            // Only conditions that can be followed: anything else (a draw at random) is
            // decided at the call, and its mobs stay.
            let mut sources = std::collections::BTreeSet::new();
            let mut followed = true;
            for v in &irs {
                match self.value_sources(v, sw.span) {
                    Ok(s) => sources.extend(s),
                    Err(_) => followed = false,
                }
            }
            if !followed {
                continue;
            }
            if sources.is_empty() {
                continue;
            }
            let update = self.spawned_update(&sw.path);
            let guard = match irs.as_slice() {
                [c] if sources.contains(&super::sources::Source::Items) => self.poll_guard(c),
                _ => None,
            };
            self.watch_sources(&update, &sources, guard);
            self.spawned_switches.insert(sw.path.clone(), conds);
        }
    }

    fn spawned_update(&self, sw: &Path) -> crate::datapack::ResourceId {
        self.names.id(&format!("{}.spawned", names::fn_path(sw)))
    }

    /// The tag on the mobs `spawn_near` made under case `k` of the spawned switch `sw`.
    pub fn spawned_case_tag(&self, sw: &Path, k: usize) -> String {
        format!("{}.c{k}", self.names.switch_tag(&names::fn_path(sw)))
    }

    /// The tags of an entity element `p` in spawned switches: one for each case around it.
    pub fn spawned_tags(&self, p: &Path) -> Vec<String> {
        let mut out = Vec::new();
        for i in 1..p.0.len() {
            let sw = Path(p.0[..i].to_vec());
            let Some(conds) = self.spawned_switches.get(&sw) else {
                continue;
            };
            let case = Path(p.0[..=i].to_vec());
            let k = self
                .tree
                .node(&sw)
                .and_then(|n| n.children.iter().position(|c| c.path == case));
            if let Some(k) = k.filter(|k| *k < conds.len()) {
                out.push(self.spawned_case_tag(&sw, k));
            }
        }
        out
    }

    /// Each spawned switch's watcher and sweep, its first run on load, and the sweep timer.
    pub fn spawned_sweeps(&mut self) {
        let names = self.names.clone();
        let dead = names.frame_tag("dead");
        let mut entries: Vec<Vec<String>> = Vec::new();
        for (sw, conds) in self.spawned_switches.clone() {
            let fp = names::fn_path(&sw);
            let want = names.progress(&sw, "want");
            let none = conds.len() as i32;
            let loc = self
                .tree
                .node(&sw)
                .map(|n| self.loc(n.span))
                .unwrap_or_default();
            // Removing the mobs of a case that doesn't hold, when there are any.
            let mut lines = Vec::new();
            for k in 0..conds.len() {
                let tag = self.spawned_case_tag(&sw, k);
                let gone = names.id(&format!("{fp}.gone{k}"));
                let mut g = Function::new();
                g.comment(&format!(
                    "Mobs spawn_near made under case {} of the `{{% if %}}` ({loc}), which no longer holds.",
                    k + 1
                ));
                g.cmd(cmd::tag_add(&format!("@e[tag={tag}]"), &dead));
                for l in cmd::remove_tagged(&tag, &crate::realize::rider_tag(&self.names.ns)) {
                    g.cmd(l);
                }
                g.cmd(cmd::return_value(1));
                self.emit_fn(gone.clone(), g);
                lines.push(format!(
                    "execute {} if entity @e[tag={tag},limit=1] run {}",
                    cmd::not_matches(&want.name, &want.obj, &k.to_string()),
                    cmd::call(&gone.to_string())
                ));
            }
            let mut f = Function::new();
            f.comment(&format!(
                "The `{{% if %}}` ({loc}) in an element scripts spawn: which case holds now; the mobs made under the others go."
            ));
            f.cmd(cmd::score_set(&want.name, &want.obj, none));
            let mut base = 0;
            for (k, c) in conds.iter().enumerate().rev() {
                let set = cmd::score_set(&want.name, &want.obj, k as i32);
                match c.as_ref().map(|c| (c.konst(), c)) {
                    None | Some((Some(1..), _)) => {
                        f.cmd(set);
                    }
                    Some((Some(_), _)) => {}
                    Some((None, c)) => {
                        let cond = self.value_cond(&fp, &mut f, c, &mut base);
                        f.cmd(cmd::when(&cond, &set));
                    }
                }
            }
            for l in &lines {
                f.cmd(l.clone());
            }
            f.cmd(cmd::return_value(1));
            let update = self.spawned_update(&sw);
            self.emit_fn(update.clone(), f);
            self.load.cmd(cmd::call(&update.to_string()));
            entries.push(lines);
        }
        self.add_timer(
            "sys/spawned",
            SPAWNER_TICKS,
            &format!(
                "Every {SPAWNER_TICKS} ticks: mobs spawn_near made under an `{{% if %}}` case that no longer holds, found once their chunks load."
            ),
            entries,
        );
    }
}
