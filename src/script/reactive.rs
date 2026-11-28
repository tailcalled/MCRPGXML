//! Reactive entities: the entities of a reactive `{% if %}` appear and disappear as the state
//! its conditions read changes (LANGUAGE.md §9; docs/SCRIPT.md, "Reactive entities").
//!
//! Every case of each switch is placed beforehand ([`crate::switches`]). At runtime each
//! switch with entities has two scores in `<ns>.state`: `#<switch>.shown` (the case whose
//! entities are in the world; the number of cases for "none") and `#<switch>.want` (the case
//! that should be). Every assignment to a score its conditions read (state, quest progress)
//! calls `<switch>.update`, as with quest checks ([`super::quest`]); conditions reading
//! inventories are polled with the quests. The update computes `want`; if it differs from
//! `shown`, `<switch>.apply` removes every entity tagged with the switch (`kill`) and summons
//! the entities (and click boxes) of the case now shown, each only if every switch around it
//! shows its case too.
//!
//! Entities in an unloaded chunk can't be removed and shouldn't be summoned, so the change
//! waits until every chunk the switch's entities stand in is loaded: the update marks the
//! switch pending and `<ns>:sys/reactive/retry` tries again every second while any is.
//! Entities of the initial case are drawn into the world by realize, with the same tags.

use std::collections::BTreeSet;

use super::Compiler;
use super::ir::{Emitter, Num};
use super::names;
use crate::datapack::{Function, ResourceId};
use crate::expand::Kind;
use crate::version::commands as cmd;

/// How often a pending change is retried, in ticks.
pub const RETRY_TICKS: u32 = 20;

impl<'a> Compiler<'a> {
    fn switch_path(&self, i: usize) -> String {
        names::fn_path(&self.switches.list[i].inst.path)
    }

    fn switch_update(&self, i: usize) -> ResourceId {
        self.names.id(&format!("{}.update", self.switch_path(i)))
    }

    /// The tags of an element in switches: one per switch around it.
    pub(super) fn switch_tags(&self, within: &[(usize, usize)]) -> Vec<String> {
        within
            .iter()
            .map(|&(s, _)| self.names.switch_tag(&self.switch_path(s)))
            .collect()
    }

    /// Whether switch `i` has anything the runtime changes (an entity or a click box).
    pub(super) fn switch_live(&self, i: usize) -> bool {
        !self.switches.list[i].anchors.is_empty()
    }

    /// Lowers every live switch's conditions and registers its update as a watcher of the
    /// scores they read. Runs before anything that assigns is compiled.
    pub fn reactive_watch(&mut self) {
        for i in 0..self.switches.list.len() {
            let sw = &self.switches.list[i];
            if !self.switch_live(i) {
                self.switch_conds.push(None);
                continue;
            }
            let mut conds = Vec::new();
            let mut failed = None;
            for case in &sw.cases {
                match &case.kind {
                    Kind::Case { cond: Some(v) } => match self.value_ir(v, Num::Bool, case.span) {
                        Ok(ir) => conds.push(Some(ir)),
                        Err(u) => {
                            failed = Some(u);
                            break;
                        }
                    },
                    _ => conds.push(None),
                }
            }
            if let Some(u) = failed {
                self.warn(
                    sw.inst.span,
                    format!(
                        "this reactive `{{% if %}}` reads {}, which the runtime can't watch yet",
                        u.what
                    ),
                    Some("its entities stay as the initial world has them".into()),
                );
                self.switch_conds.push(None);
                continue;
            }
            let update = self.switch_update(i);
            let mut hs = BTreeSet::new();
            let mut items = false;
            for c in conds.iter().flatten() {
                super::quest::reads(c, &mut hs);
                items |= super::quest::reads_items(c);
            }
            for h in hs {
                self.watchers.entry(h).or_default().insert(update.clone());
            }
            if items {
                self.polled_switches.push(update);
            }
            self.switch_conds.push(Some(conds));
        }
    }

    /// The update and apply functions of every live switch, the retry timer, the tags realize
    /// puts on the initial entities, and the load lines.
    pub fn reactive(&mut self) {
        let names = self.names.clone();
        // Tags on the entities the initial world has.
        let entities: Vec<_> = self
            .switches
            .entities
            .iter()
            .map(|(p, e)| (p.clone(), e.within.clone(), e.initial))
            .collect();
        for (p, within, initial) in &entities {
            if *initial {
                let tags = self.switch_tags(within);
                self.entity_tags.entry(p.clone()).or_default().extend(tags);
            }
        }
        let retry = names.id("sys/reactive/retry");
        let mut retry_f = Function::new();
        retry_f.comment("Reactive `{% if %}`s whose entities wait for their chunks to load.");
        let mut load = Function::new();
        for i in 0..self.switches.list.len() {
            let Some(conds) = self.switch_conds[i].clone() else {
                continue;
            };
            let sw = &self.switches.list[i];
            let sp = self.switch_path(i);
            let shown = names.progress(&sw.inst.path, "shown");
            let want = names.progress(&sw.inst.path, "want");
            let pending = names.progress(&sw.inst.path, "pending");
            let none = sw.cases.len() as i32;
            let loc = self.loc(sw.inst.span);

            // update
            let mut f = Function::new();
            f.comment(&format!(
                "Reactive `{{% if %}}` ({loc}): which case shows; its entities change once their chunks are loaded."
            ));
            f.cmd(cmd::score_set(&want.name, &want.obj, none));
            let mut em = Emitter::new(&names);
            for (k, c) in conds.iter().enumerate().rev() {
                let set = cmd::score_set(&want.name, &want.obj, k as i32);
                match c.as_ref().map(|c| (c.as_const(), c)) {
                    None | Some((Some(1..), _)) => {
                        f.cmd(set);
                    }
                    Some((Some(_), _)) => {}
                    Some((None, c)) => {
                        let cond = em.cond(&mut f, c);
                        f.cmd(cmd::when(&cond, &set));
                    }
                }
            }
            f.cmd(cmd::when(
                &cmd::compare(&want.name, &want.obj, "=", &shown.name, &shown.obj),
                &cmd::return_value(1),
            ));
            let apply = names.id(&format!("{sp}.apply"));
            let loaded: Vec<String> = sw.anchors.iter().map(|a| cmd::if_loaded(*a)).collect();
            f.cmd(format!(
                "execute {} run {}",
                loaded.join(" "),
                cmd::return_run(&cmd::call(&apply.to_string()))
            ));
            f.comment("Not loaded yet: try again later.");
            f.cmd(cmd::score_set(&pending.name, &pending.obj, 1));
            f.cmd(cmd::schedule_replace(&retry.to_string(), RETRY_TICKS));
            f.cmd(cmd::return_value(1));
            self.emit_fn(self.switch_update(i), f);

            // apply
            let mut f = Function::new();
            f.comment(&format!(
                "Reactive `{{% if %}}` ({loc}): the case in #want shows now."
            ));
            f.cmd(cmd::score_set(&pending.name, &pending.obj, 0));
            f.cmd(cmd::score_op(
                &shown.name,
                &shown.obj,
                "=",
                &want.name,
                &want.obj,
            ));
            // Marked dead first, so the entity polls don't take the removal for a death.
            f.cmd(cmd::tag_add(
                &format!("@e[tag={}]", names.switch_tag(&sp)),
                &names.frame_tag("dead"),
            ));
            for line in cmd::remove_tagged(&names.switch_tag(&sp)) {
                f.cmd(line);
            }
            for line in self.spawner_resets(i) {
                f.cmd(line);
            }
            for line in self.summons(i) {
                f.cmd(line);
            }
            f.cmd(cmd::return_value(1));
            self.emit_fn(apply, f);

            retry_f.cmd(format!(
                "execute {} run {}",
                cmd::matches(&pending.name, &pending.obj, "1"),
                cmd::call(&self.switch_update(i).to_string())
            ));
            let init = sw.initial.map_or(none, |k| k as i32);
            if load.is_empty() {
                load.comment("Reactive `{% if %}`s: the case shown (set on first load only), then any change.");
            }
            load.cmd(cmd::score_init(&shown.name, &shown.obj, init));
            load.cmd(cmd::call(&self.switch_update(i).to_string()));
        }
        if load.is_empty() {
            return;
        }
        retry_f.cmd(cmd::return_value(1));
        self.emit_fn(retry, retry_f);
        self.load.extend(&load);
    }

    /// The summon commands of switch `i`'s entities and click boxes (any case, nested ones
    /// too), each under the condition that every switch around it shows its case.
    fn summons(&mut self, i: usize) -> Vec<String> {
        let names = self.names.clone();
        let mut out = Vec::new();
        let guard = |c: &Compiler<'_>, within: &[(usize, usize)]| -> String {
            within
                .iter()
                .map(|&(s, k)| {
                    let h = names.progress(&c.switches.list[s].inst.path, "shown");
                    cmd::matches(&h.name, &h.obj, &k.to_string())
                })
                .collect::<Vec<_>>()
                .join(" ")
        };
        let entities: Vec<_> = self
            .switches
            .entities
            .iter()
            .filter(|(_, e)| e.within.iter().any(|&(s, _)| s == i))
            .map(|(p, e)| (p.clone(), e.clone()))
            .collect();
        for (p, e) in entities {
            let mut diags = Vec::new();
            let Some(mut ent) = crate::realize::make_entity(
                &self.initial,
                e.inst,
                e.min,
                e.turn,
                0,
                &names.ns,
                &mut diags,
            ) else {
                continue;
            };
            if !e.initial {
                self.diags.extend(diags);
            }
            ent.tags.extend(self.switch_tags(&e.within));
            if let Some(t) = self.self_clicks.get(&p) {
                ent.tags.push(t.clone());
            }
            // Pickups already taken aren't summoned again (`not_taken`); watched entities get
            // their rider back and count as alive again.
            let g = format!("{}{}", guard(self, &e.within), self.not_taken(&p));
            if self.ents.watched.contains(&p) {
                let tags = self.switch_tags(&e.within);
                ent.passengers.push(self.rider(&p, &tags));
            }
            out.push(cmd::when(&g, &cmd::summon(&ent)));
            if self.ents.watched.contains(&p) {
                // Back again: alive.
                let dead = names.progress(&p, "dead");
                out.push(cmd::when(&g, &cmd::score_reset(&dead.name, &dead.obj)));
            }
        }
        let boxes: Vec<_> = self
            .reactive_clicks
            .iter()
            .filter(|(w, _)| w.iter().any(|&(s, _)| s == i))
            .cloned()
            .collect();
        for (within, b) in boxes {
            let ent = b.entity(&names.ns, 0);
            let g = format!("{}{}", guard(self, &within), self.not_taken(&b.path));
            out.push(cmd::when(&g, &cmd::summon(&ent)));
        }
        out
    }
}
