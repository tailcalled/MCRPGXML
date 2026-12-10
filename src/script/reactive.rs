//! Reactive entities and blocks: the entities of a reactive `{% if %}` appear and disappear,
//! and the blocks of reactive `{% if %}`s and reactive builds change, as the state they read
//! changes (LANGUAGE.md §9; docs/SCRIPT.md, "Reactive entities" and "Reactive blocks").
//!
//! Every case of each switch is placed beforehand ([`crate::switches`]). At runtime each
//! switch with entities has two scores in `<ns>.state`: `#<switch>.shown` (the case whose
//! entities are in the world; the number of cases for "none") and `#<switch>.want` (the case
//! that should be). Every assignment to a score its conditions read (component state)
//! calls `<switch>.update`, as with `when` checks ([`super::when`]); conditions reading
//! inventories are checked after inventory changes ([`super::poll`]). The update computes `want`; if it differs from
//! `shown`, `<switch>.apply` removes every entity tagged with the switch (`kill`) and summons
//! the entities (and click boxes) of the case now shown, each only if every switch around it
//! shows its case too.
//!
//! Entities in an unloaded chunk can't be removed and shouldn't be summoned, so the change
//! waits until every chunk the switch's entities stand in is loaded: the update marks the
//! switch pending and `<ns>:sys/reactive/retry` tries again every second while any is.
//! Entities of the initial case are drawn into the world by realize, with the same tags.
//!
//! **Blocks** change per chunk, without waiting for the others ([`swap_functions`]): a unit
//! (a switch with blocks, a reactive build) has `#<unit>.blocks`, the variant its chunks
//! should show; when `want` differs, `<unit>.place` sets it and `<unit>.blocks` runs every
//! marker of the unit (one per chunk it changes, written by realize, found only while its
//! chunk is loaded), which places its chunk's template of that variant. A chunk that isn't
//! loaded keeps its marker's old variant, and the unit stays pending for the retry.

use super::Compiler;
use super::flow::Num;
use super::flow::value::ValFn;
use super::names::{self, Names};
use super::retry::{self, Part};
use crate::datapack::{Function, ResourceId};
use crate::expand::value::{Read, Residual, Value};
use crate::expand::{Kind, Path};
use crate::swaps::Swap;
use crate::switches::Dim;
use crate::version::commands as cmd;
use crate::version::structure as st;

/// A runtime read as a value the script compiler can lower.
fn read_value(r: &Read) -> Option<Value> {
    let res = match r {
        Read::State { owner, name } => Residual::State {
            owner: owner.clone(),
            name: name.clone(),
        },
        Read::Field { of, field } => Residual::Member(
            Box::new(Residual::Const(Value::Ref(of.clone()))),
            field.clone(),
        ),
        Read::Builtin(_) | Read::Call(_) => return None,
    };
    Some(Value::Runtime(std::rc::Rc::new(res)))
}

/// The scores of a unit whose blocks change.
struct BlockScores {
    want: names::Holder,
    blocks: names::Holder,
    pending: names::Holder,
    left: names::Holder,
}

fn block_scores(names: &Names, path: &Path) -> BlockScores {
    BlockScores {
        want: names.progress(path, "want"),
        blocks: names.progress(path, "blocks"),
        pending: names.progress(path, "bpending"),
        left: names.progress(path, "left"),
    }
}

/// `<unit>.place`: the variant in `#want` is the one its chunks show from now on.
/// Then `after`: values re-applied in the blocks of the case now shown (they were drawn in
/// their initial look).
fn place_fn(names: &Names, unit: &str, b: &BlockScores, after: &[String]) -> Function {
    let mut f = Function::new();
    f.comment("Reactive blocks: the variant in #want shows from now on, chunk by chunk.");
    f.cmd(cmd::score_op(
        &b.blocks.name,
        &b.blocks.obj,
        "=",
        &b.want.name,
        &b.want.obj,
    ));
    let blocks = cmd::call(&names.id(&format!("{unit}.blocks")).to_string());
    if after.is_empty() {
        f.cmd(cmd::return_run(&blocks));
        return f;
    }
    f.cmd(blocks);
    f.comment("Containers, signs and blocks with a state of their own in the case now shown were drawn in their initial look.");
    for l in after {
        f.cmd(l.clone());
    }
    f.cmd(cmd::return_value(1));
    f
}

impl<'a> Compiler<'a> {
    fn switch_path(&self, i: usize) -> String {
        names::fn_path(&self.switches.list[i].inst.path)
    }

    fn switch_update(&self, i: usize) -> ResourceId {
        self.names.id(&format!("{}.update", self.switch_path(i)))
    }

    fn build_update(&self, j: usize) -> ResourceId {
        let p = names::fn_path(&self.switches.builds[j].path);
        self.names.id(&format!("{p}.update"))
    }

    /// The tags of an element in switches: one per switch around it.
    pub(super) fn switch_tags(&self, within: &[(usize, usize)]) -> Vec<String> {
        within
            .iter()
            .map(|&(s, _)| self.names.switch_tag(&self.switch_path(s)))
            .collect()
    }

    /// Whether switch `i` has anything the runtime changes (an entity, blocks, or a click box
    /// on one of them), or a place players can be in (an empty room: who is in it depends on
    /// whether it shows).
    pub(super) fn switch_live(&self, i: usize) -> bool {
        !self.switches.list[i].anchors.is_empty()
            || self.switches.has_blocks(i)
            || self.switches.outer_of(Dim::Switch(i)).is_some()
            || self.switches.list[i].placed.iter().any(|c| !c.is_empty())
    }

    /// Whether switch `i` has entities or click boxes: they follow `#shown`, once the chunks
    /// they stand in are loaded.
    fn switch_has_entities(&self, i: usize) -> bool {
        !self.switches.list[i].anchors.is_empty()
            || self
                .reactive_clicks
                .iter()
                .any(|(w, _)| w.iter().any(|&(s, _)| s == i))
    }

    /// When the element at `p` is there, as the reactive `{% if %}`s around it show it: while
    /// each of these scores (a switch's case) is the number beside it. A switch with entities
    /// counts by the case whose entities are there (`#shown`, as for its spawners), one
    /// without by the case its blocks show. Empty for what is always there; `None` for what never
    /// shows (a switch that can't be followed and starts with another case).
    ///
    /// For use once every click box is known ([`Self::reactive`] runs after them).
    pub(super) fn shown_cases(&self, p: &Path) -> Option<Vec<(names::Holder, usize)>> {
        let mut out = Vec::new();
        for (s, k) in self.switches.within(p) {
            let sw = &self.switches.list[s];
            if self.switch_conds[s].is_none() {
                if sw.initial != Some(k) {
                    return None;
                }
                continue;
            }
            let score = if self.switch_has_entities(s) {
                self.names.progress(&sw.inst.path, "shown")
            } else if self.switches.has_blocks(s) {
                self.case_score(s)
            } else {
                self.names.progress(&sw.inst.path, "want")
            };
            out.push((score, k));
        }
        Some(out)
    }

    fn nested_build_update(&self, b: usize) -> ResourceId {
        let p = names::fn_path(&self.switches.nested_builds[b].build.path);
        self.names.id(&format!("{p}.update"))
    }

    /// `<outer>.bupdate`: the variant of outer switch `i`'s blocks, from its case and each
    /// dimension's (`#want` of each), into `#bwant`; placed if it differs from `#blocks`.
    fn combined_update(&mut self, i: usize) {
        let names = self.names.clone();
        let sw = &self.switches.list[i];
        let sp = self.switch_path(i);
        let want = names.progress(&sw.inst.path, "want");
        let bwant = names.progress(&sw.inst.path, "bwant");
        let blocks = names.progress(&sw.inst.path, "blocks");
        let (_, weights, _) = self.switches.unit_shape(i);
        let mut f = Function::new();
        f.comment(
            "Reactive blocks of nested `{% if %}`s and builds: the variant is this switch's case plus each nested one's value times its weight.",
        );
        f.cmd(cmd::score_op(
            &bwant.name,
            &bwant.obj,
            "=",
            &want.name,
            &want.obj,
        ));
        for (d, w) in weights {
            let path = match d {
                Dim::Switch(j) => self.switches.list[j].inst.path.clone(),
                Dim::Build(b) => self.switches.nested_builds[b].build.path.clone(),
            };
            let dw = names.progress(&path, "want");
            for k in 1..self.switches.radix(d) {
                f.cmd(cmd::when(
                    &cmd::matches(&dw.name, &dw.obj, &k.to_string()),
                    &cmd::score_add(&bwant.name, &bwant.obj, (k * w) as i32),
                ));
            }
        }
        f.cmd(cmd::when(
            &cmd::not_compare(&bwant.name, &bwant.obj, "=", &blocks.name, &blocks.obj),
            &cmd::call(&names.id(&format!("{sp}.place")).to_string()),
        ));
        f.cmd(cmd::return_value(1));
        self.emit_fn(names.id(&format!("{sp}.bupdate")), f);
    }

    /// A reactive build's variant number as conditions and what each adds when it holds
    /// ([`crate::build::Variants`]: mixed radix, read 0 the lowest digit): a true/false read
    /// adds its digit's weight when true; an enum read adds `k * weight` when it is its `k`-th
    /// value (`k >= 1`).
    fn variant_conds(
        &mut self,
        reads: &[Read],
        values: &[Vec<Value>],
        span: crate::syntax::source::Span,
    ) -> Result<Vec<(ValFn, i32)>, super::Unsup> {
        let mut out = Vec::new();
        let mut weight = 1usize;
        for (r, vs) in reads.iter().zip(values) {
            let read = read_value(r).ok_or_else(|| super::Unsup::new(span, r.to_string()))?;
            if matches!(vs.first(), Some(Value::Bool(_))) {
                out.push((self.value_fn(&read, Num::Bool, span)?, weight as i32));
            } else {
                for (k, v) in vs.iter().enumerate().skip(1) {
                    let cond = Value::Runtime(std::rc::Rc::new(Residual::Binary(
                        crate::syntax::ast::BinOp::Eq,
                        Box::new(read.residual()),
                        Box::new(Residual::Const(v.clone())),
                    )));
                    out.push((self.value_fn(&cond, Num::Bool, span)?, (k * weight) as i32));
                }
            }
            weight *= vs.len().max(1);
        }
        Ok(out)
    }

    /// Lowers every live switch's conditions and every reactive build's reads, and registers
    /// their updates as watchers of the scores they read. Runs before anything that assigns
    /// is compiled.
    pub fn reactive_watch(&mut self) {
        for i in 0..self.switches.list.len() {
            let sw = &self.switches.list[i];
            if !self.switch_live(i) {
                self.switch_conds.push(None);
                continue;
            }
            let span = sw.inst.span;
            let mut conds = Vec::new();
            let mut failed = None;
            for case in &sw.cases {
                match &case.kind {
                    Kind::Case { cond: Some(v) } => match self.value_fn(v, Num::Bool, case.span) {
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
                self.unwatchable(span, &u);
                self.switch_conds.push(None);
                continue;
            }
            let update = self.switch_update(i);
            let irs: Vec<&ValFn> = conds.iter().flatten().collect();
            if !self.watch(&update, &irs, span) {
                self.switch_conds.push(None);
                continue;
            }
            self.switch_conds.push(Some(conds));
        }
        for j in 0..self.switches.builds.len() {
            let b = &self.switches.builds[j];
            let (reads, values) = (b.reads.clone(), b.values.clone());
            let span = b.inst.span;
            let conds = match self.variant_conds(&reads, &values, span) {
                Ok(c) => c,
                Err(u) => {
                    self.unwatchable(span, &u);
                    self.build_conds.push(None);
                    continue;
                }
            };
            let update = self.build_update(j);
            let irs: Vec<&ValFn> = conds.iter().map(|(c, _)| c).collect();
            if !self.watch(&update, &irs, span) {
                self.build_conds.push(None);
                continue;
            }
            self.build_conds.push(Some(conds));
        }
        for b in 0..self.switches.nested_builds.len() {
            let nb = &self.switches.nested_builds[b];
            if self.switches.outer_of(Dim::Build(b)).is_none() {
                self.nested_build_conds.push(None);
                continue;
            }
            let (reads, values) = (nb.build.reads.clone(), nb.build.values.clone());
            let span = nb.build.inst.span;
            let conds = match self.variant_conds(&reads, &values, span) {
                Ok(c) => c,
                Err(u) => {
                    self.unwatchable(span, &u);
                    self.nested_build_conds.push(None);
                    continue;
                }
            };
            let update = self.nested_build_update(b);
            let irs: Vec<&ValFn> = conds.iter().map(|(c, _)| c).collect();
            if !self.watch(&update, &irs, span) {
                self.nested_build_conds.push(None);
                continue;
            }
            self.nested_build_conds.push(Some(conds));
        }
    }

    /// The update and apply functions of every live switch and reactive build, the retry
    /// timer, the tags realize puts on the initial entities, and the load lines. The block
    /// sweeps themselves come after realize ([`swap_functions`]); stand-ins (no change) are
    /// emitted here, so every update has its `place`.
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
        let mut load = Function::new();
        // The values of nested switches and builds, set before any update reads them.
        let mut dim_inits: Vec<String> = Vec::new();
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
            let blocks = self
                .switches
                .has_blocks(i)
                .then(|| block_scores(&names, &sw.inst.path));
            // Where its entities and click boxes stand: they change once all those chunks
            // are loaded.
            let mut anchors = sw.anchors.clone();
            for (w, b) in &self.reactive_clicks {
                if w.iter().any(|&(s, _)| s == i) {
                    let p = crate::world::BlockPos::new(
                        b.pos[0].floor() as i32,
                        b.pos[1].floor() as i32,
                        b.pos[2].floor() as i32,
                    );
                    if !anchors.iter().any(|a| {
                        a.x.div_euclid(16) == p.x.div_euclid(16)
                            && a.z.div_euclid(16) == p.z.div_euclid(16)
                    }) {
                        anchors.push(p);
                    }
                }
            }
            let entities = self.switch_has_entities(i);

            // update
            let mut f = Function::new();
            f.comment(&format!(
                "Reactive `{{% if %}}` ({loc}): which case shows; its blocks change chunk by chunk, its entities once their chunks are loaded."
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
                        let cond = self.value_cond(&sp, &mut f, c, &mut base);
                        f.cmd(cmd::when(&cond, &set));
                    }
                }
            }
            let nested = self.switches.dims.contains_key(&i);
            if nested {
                f.cmd(cmd::call(&names.id(&format!("{sp}.bupdate")).to_string()));
            } else if let Some(b) = &blocks {
                f.cmd(cmd::when(
                    &cmd::not_compare(&want.name, &want.obj, "=", &b.blocks.name, &b.blocks.obj),
                    &cmd::call(&names.id(&format!("{sp}.place")).to_string()),
                ));
            }
            // A switch inside another: the outer unit's blocks follow its case too.
            if let Some(o) = self.switches.outer_of(Dim::Switch(i)) {
                let op = self.switch_path(o);
                f.cmd(cmd::call(&names.id(&format!("{op}.bupdate")).to_string()));
            }
            if entities {
                f.cmd(cmd::when(
                    &cmd::compare(&want.name, &want.obj, "=", &shown.name, &shown.obj),
                    &cmd::return_value(1),
                ));
                let apply = names.id(&format!("{sp}.apply"));
                let loaded: Vec<String> = anchors.iter().map(|a| cmd::if_loaded(*a)).collect();
                retry::when_loaded(
                    &mut f,
                    &names,
                    &loaded,
                    &cmd::call(&apply.to_string()),
                    &pending,
                );
            }
            f.cmd(cmd::return_value(1));
            self.emit_fn(self.switch_update(i), f);

            if entities {
                // apply
                let mut f = Function::new();
                f.comment(&format!(
                    "Reactive `{{% if %}}` ({loc}): the entities of the case in #want show now."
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
                for line in cmd::remove_tagged(
                    &names.switch_tag(&sp),
                    &crate::realize::rider_tag(&names.ns),
                ) {
                    f.cmd(line);
                }
                // A boss bar of a mob that goes is shown to nobody; the poll shows it again when
                // the mob is there.
                for p in self
                    .switches
                    .entities
                    .iter()
                    .filter_map(|(p, e)| e.within.iter().any(|&(s, _)| s == i).then_some(p))
                {
                    if let Some((bar, _)) = self.ents.bossbars.get(p) {
                        f.cmd(cmd::bossbar_hide(bar));
                    }
                }
                for line in self.spawner_resets(i) {
                    f.cmd(line);
                }
                for line in self.summons(i) {
                    f.cmd(line);
                }
                // The values they re-apply, in the look the state gives now.
                let mut again: Vec<String> = Vec::new();
                for (p, e) in &self.switches.entities {
                    if e.within.iter().any(|&(s, _)| s == i) {
                        again.extend(self.reapply_all(p));
                        for r in self.riders_of(p) {
                            again.extend(self.reapply_all(&r));
                        }
                    }
                }
                for l in again {
                    f.cmd(l);
                }
                f.cmd(cmd::return_value(1));
                self.emit_fn(names.id(&format!("{sp}.apply")), f);
                let line = retry::retry_line(&pending, &self.switch_update(i));
                self.add_retry_lines(Part::Reactive, [line]);
            }
            let init = sw.initial.map_or(none, |k| k as i32);
            if load.is_empty() {
                load.comment("Reactive `{% if %}`s and builds: the case or variant shown (set on first load only), then any change.");
            }
            if entities {
                load.cmd(cmd::score_init(&shown.name, &shown.obj, init));
            }
            // A dimension of an outer unit starts at its initial value, so the outer unit's
            // first update (before this one's) sees it.
            // So does the outer one, whose case says whether what is in it is there
            // (`Compiler::case_score`).
            if nested || self.switches.outer_of(Dim::Switch(i)).is_some() {
                dim_inits.push(cmd::score_init(&want.name, &want.obj, init));
            }
            if let Some(b) = &blocks {
                let after = self.sink_block_resets(i);
                if nested {
                    let (_, _, cinit) = self.switches.unit_shape(i);
                    let cb = BlockScores {
                        want: names.progress(&sw.inst.path, "bwant"),
                        ..block_scores(&names, &sw.inst.path)
                    };
                    self.combined_update(i);
                    self.block_stand_ins(&sp, &cb, &after);
                    load.cmd(cmd::score_init(&b.blocks.name, &b.blocks.obj, cinit as i32));
                } else {
                    self.block_stand_ins(&sp, b, &after);
                    load.cmd(cmd::score_init(&b.blocks.name, &b.blocks.obj, init));
                }
            }
            load.cmd(cmd::call(&self.switch_update(i).to_string()));
        }
        for j in 0..self.switches.builds.len() {
            let Some(conds) = self.build_conds[j].clone() else {
                continue;
            };
            let b = &self.switches.builds[j];
            let bp = names::fn_path(&b.path);
            let s = block_scores(&names, &b.path);
            let loc = self.loc(b.inst.span);
            let mut f = Function::new();
            f.comment(&format!(
                "Reactive build ({loc}): which variant shows (the sum of what each read adds); its blocks change chunk by chunk."
            ));
            f.cmd(cmd::score_set(&s.want.name, &s.want.obj, 0));
            let mut base = 0;
            for (c, n) in &conds {
                let add = cmd::score_add(&s.want.name, &s.want.obj, *n);
                match c.konst() {
                    Some(1..) => {
                        f.cmd(add);
                    }
                    Some(_) => {}
                    None => {
                        let cond = self.value_cond(&bp, &mut f, c, &mut base);
                        f.cmd(cmd::when(&cond, &add));
                    }
                }
            }
            f.cmd(cmd::when(
                &cmd::not_compare(
                    &s.want.name,
                    &s.want.obj,
                    "=",
                    &s.blocks.name,
                    &s.blocks.obj,
                ),
                &cmd::call(&names.id(&format!("{bp}.place")).to_string()),
            ));
            f.cmd(cmd::return_value(1));
            self.emit_fn(self.build_update(j), f);
            self.block_stand_ins(&bp, &s, &[]);
            if load.is_empty() {
                load.comment("Reactive `{% if %}`s and builds: the case or variant shown (set on first load only), then any change.");
            }
            load.cmd(cmd::score_init(
                &s.blocks.name,
                &s.blocks.obj,
                b.initial as i32,
            ));
            load.cmd(cmd::call(&self.build_update(j).to_string()));
        }
        for b in 0..self.switches.nested_builds.len() {
            let Some(conds) = self.nested_build_conds[b].clone() else {
                continue;
            };
            let Some(o) = self.switches.outer_of(Dim::Build(b)) else {
                continue;
            };
            let nb = &self.switches.nested_builds[b];
            let bp = names::fn_path(&nb.build.path);
            let want = names.progress(&nb.build.path, "want");
            let init = nb.build.initial as i32;
            let loc = self.loc(nb.build.inst.span);
            let mut f = Function::new();
            f.comment(&format!(
                "Reactive build in a reactive `{{% if %}}` ({loc}): which variant (the sum of what each read adds); the outer `{{% if %}}`'s blocks show it."
            ));
            f.cmd(cmd::score_set(&want.name, &want.obj, 0));
            let mut base = 0;
            for (c, n) in &conds {
                let add = cmd::score_add(&want.name, &want.obj, *n);
                match c.konst() {
                    Some(1..) => {
                        f.cmd(add);
                    }
                    Some(_) => {}
                    None => {
                        let cond = self.value_cond(&bp, &mut f, c, &mut base);
                        f.cmd(cmd::when(&cond, &add));
                    }
                }
            }
            let op = self.switch_path(o);
            f.cmd(cmd::return_run(&cmd::call(
                &names.id(&format!("{op}.bupdate")).to_string(),
            )));
            self.emit_fn(self.nested_build_update(b), f);
            if load.is_empty() {
                load.comment("Reactive `{% if %}`s and builds: the case or variant shown (set on first load only), then any change.");
            }
            dim_inits.push(cmd::score_init(&want.name, &want.obj, init));
            load.cmd(cmd::call(&self.nested_build_update(b).to_string()));
        }
        if !dim_inits.is_empty() {
            let mut pre = Function::new();
            pre.comment("Nested reactive `{% if %}`s and builds start at their initial values.");
            for l in dim_inits {
                pre.cmd(l);
            }
            pre.extend(&load);
            load = pre;
        }
        self.load.extend(&load);
    }

    /// A block unit's `place` and a stand-in `blocks` (nothing changes; [`swap_functions`]
    /// replaces it when the unit's variants differ), and its retry line.
    fn block_stand_ins(&mut self, unit: &str, b: &BlockScores, after: &[String]) {
        let names = self.names.clone();
        self.emit_fn(
            names.id(&format!("{unit}.place")),
            place_fn(&names, unit, b, after),
        );
        let mut f = Function::new();
        f.comment("Reactive blocks: every variant looks alike, so nothing changes.");
        f.cmd(cmd::score_set(&b.pending.name, &b.pending.obj, 0));
        f.cmd(cmd::return_value(1));
        self.emit_fn(names.id(&format!("{unit}.blocks")), f);
        let line = retry::retry_line(&b.pending, &names.id(&format!("{unit}.blocks")));
        self.add_retry_lines(Part::Reactive, [line]);
    }

    /// The summon commands of switch `i`'s entities and click boxes (any case, nested ones
    /// too), each under the condition that every switch around it shows its case.
    fn summons(&mut self, i: usize) -> Vec<String> {
        let names = self.names.clone();
        let mut out = Vec::new();
        // The entities summoned now stand on a bed, slab or carpet under them afterwards.
        let stand_tag = names.frame_tag("stand");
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
                self.initial,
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
            ent.tags.push(stand_tag.clone());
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
                // Back again: alive. Reactive values reading `.alive` hear of it if it was
                // dead (docs/SCRIPT.md, "Reactive sources").
                let dead = names.progress(&p, "dead");
                match self.watchers.get(&dead).cloned() {
                    Some(ws) => {
                        let back = names.id(&format!("{}.back", names::fn_path(&p)));
                        let mut f = Function::new();
                        f.comment(&format!("<{p}> is back: alive again."));
                        f.cmd(cmd::score_reset(&dead.name, &dead.obj));
                        Self::call_watchers(&mut f, &ws);
                        f.cmd(cmd::return_value(1));
                        self.emit_fn(back.clone(), f);
                        out.push(cmd::when(
                            &format!("{g} {}", cmd::matches(&dead.name, &dead.obj, "1")),
                            &cmd::call(&back.to_string()),
                        ));
                    }
                    None => out.push(cmd::when(&g, &cmd::score_reset(&dead.name, &dead.obj))),
                }
            }
        }
        let boxes: Vec<_> = self
            .reactive_clicks
            .iter()
            .filter(|(w, _)| w.iter().any(|&(s, _)| s == i))
            .cloned()
            .collect();
        for (within, b) in boxes {
            let mut ent = b.entity(&names.ns, 0);
            // An entity's click box stands with it.
            if self.is_entity(&b.path) {
                ent.tags.push(stand_tag.clone());
            }
            let g = format!("{}{}", guard(self, &within), self.not_taken(&b.path));
            out.push(cmd::when(&g, &cmd::summon(&ent)));
        }
        if !out.is_empty() {
            let stand = self.stand_fn();
            out.push(format!(
                "execute as @e[tag={stand_tag}] at @s run {}",
                cmd::call(&stand.to_string())
            ));
            out.push(cmd::tag_remove(&format!("@e[tag={stand_tag}]"), &stand_tag));
        }
        out
    }
}

/// The template id of result `r` of a swap in one of its pieces.
pub fn template_id(
    names: &Names,
    swap: &Swap,
    r: usize,
    piece: &crate::swaps::Piece,
) -> ResourceId {
    names.id(&format!(
        "swap/{}/{r}.{}",
        names::fn_path(&swap.path),
        piece.name()
    ))
}

/// The block sweep of every swap (after realize, which found what changes and placed the
/// markers): `<unit>.blocks` runs every marker of the unit that is loaded, `<unit>.chunk`
/// (as a marker) finds its piece, and `<unit>.<piece>` places the piece's template of the
/// variant in `#<unit>.blocks` (when every chunk the template covers is loaded) and notes it on
/// the marker. The caller passes the units the scripts change (those with an update).
pub fn swap_functions(names: &Names, swaps: &[&Swap]) -> Vec<(ResourceId, Function)> {
    let mut out = Vec::new();
    for &s in swaps {
        let unit = names::fn_path(&s.path);
        let b = block_scores(names, &s.path);
        let tag = names.swap_tag(&unit);
        let pieces = s.pieces();
        let obj = &b.blocks.obj;
        let chunk_id = names.id(&format!("{unit}.chunk"));
        // Several variants looking alike (a nested `{% if %}` whose case isn't shown): markers
        // and pieces go by the look (`#look`, the result) instead of the variant, so a change
        // between such variants places nothing.
        let mut seen = std::collections::BTreeSet::new();
        let shared = !s.result_of.iter().all(|r| seen.insert(*r));
        let (key, marker_init, choices): (names::Holder, usize, Vec<(usize, usize)>) = if shared {
            (
                names.progress(&s.path, "look"),
                s.result_of[s.initial],
                (0..s.results.len()).map(|r| (r, r)).collect(),
            )
        } else {
            (
                b.blocks.clone(),
                s.initial,
                (0..s.variants).map(|v| (v, s.result_of[v])).collect(),
            )
        };

        let mut f = Function::new();
        f.comment(&format!(
            "Reactive blocks: every loaded chunk of {unit} shows the variant in #blocks ({} blocks in {} chunks).",
            s.positions.len(),
            pieces.len()
        ));
        if shared {
            f.comment("The look of the variant in #blocks.");
            for (v, r) in s.result_of.iter().enumerate() {
                f.cmd(cmd::when(
                    &cmd::matches(&b.blocks.name, obj, &v.to_string()),
                    &cmd::score_set(&key.name, obj, *r as i32),
                ));
            }
        }
        f.cmd(cmd::score_set(&b.left.name, obj, pieces.len() as i32));
        f.cmd(cmd::when(
            &cmd::as_each(&format!("@e[type=minecraft:marker,tag={tag}]")),
            &cmd::call(&chunk_id.to_string()),
        ));
        let some_left = cmd::matches(&b.left.name, obj, "1..");
        retry::wait(&mut f, names, &b.pending, Some(&some_left));
        f.cmd(cmd::when(
            &cmd::matches(&b.left.name, obj, "..0"),
            &cmd::score_set(&b.pending.name, obj, 0),
        ));
        f.cmd(cmd::return_value(1));
        out.push((names.id(&format!("{unit}.blocks")), f));

        // As a marker: its piece, unless it shows the variant already.
        let mut f = Function::new();
        f.comment("As a marker of a chunk this unit changes (a marker seen for the first time shows the initial variant).");
        f.cmd(cmd::when(
            &cmd::unset("@s", obj),
            &cmd::score_set("@s", obj, marker_init as i32),
        ));
        let same = cmd::compare("@s", obj, "=", &key.name, obj);
        f.cmd(cmd::when(&same, &cmd::score_add(&b.left.name, obj, -1)));
        f.cmd(cmd::when(&same, &cmd::return_value(1)));
        for piece in &pieces {
            f.cmd(cmd::when(
                &format!("if entity @s[tag={tag}.{}]", piece.name()),
                &cmd::return_run(&cmd::call(
                    &names.id(&format!("{unit}.{}", piece.name())).to_string(),
                )),
            ));
        }
        f.cmd(cmd::return_value(0));
        out.push((chunk_id, f));

        for piece in &pieces {
            let mut f = Function::new();
            f.comment(&format!(
                "Reactive blocks of {unit} in chunk {} ({} blocks at {}).",
                piece.name(),
                piece.cells.len(),
                piece.min
            ));
            // `place template` needs every chunk the template box reaches loaded.
            let loaded: Vec<String> = st::other_chunks_needed(piece.min, piece.size)
                .into_iter()
                .map(cmd::if_loaded)
                .collect();
            if !loaded.is_empty() {
                f.cmd(cmd::when(
                    &loaded.join(" "),
                    &cmd::return_run(&cmd::call(
                        &names.id(&format!("{unit}.{}.go", piece.name())).to_string(),
                    )),
                ));
                f.cmd(cmd::return_value(0));
                out.push((names.id(&format!("{unit}.{}", piece.name())), f));
                f = Function::new();
                f.comment("Every chunk the template reaches is loaded.");
            }
            let mut looks_done = Vec::new();
            for &(v, r) in &choices {
                let id = template_id(names, s, r, piece);
                let place = st::place_template(&id.to_string(), piece.min);
                let is_v = cmd::matches(&key.name, obj, &v.to_string());
                // Dry blocks the template's waterlogging may fill: set again, exactly.
                let dry: Vec<usize> = piece
                    .cells
                    .iter()
                    .copied()
                    .filter(|i| s.dry[r].binary_search(i).is_ok())
                    .collect();
                if dry.is_empty() {
                    f.cmd(cmd::when(&is_v, &place));
                    continue;
                }
                let look_id = names.id(&format!("{unit}.{}.r{r}", piece.name()));
                f.cmd(cmd::when(&is_v, &cmd::call(&look_id.to_string())));
                if looks_done.contains(&r) {
                    continue;
                }
                looks_done.push(r);
                let mut g = Function::new();
                g.comment(&format!(
                    "Look {r} of {unit} in chunk {}: the template, then the {} block(s) it may have waterlogged, dry again.",
                    piece.name(),
                    dry.len()
                ));
                g.cmd(place);
                for i in dry {
                    g.cmd(st::set_strict(s.positions[i], &s.results[r][i].state));
                }
                out.push((look_id, g));
            }
            f.cmd(cmd::score_op("@s", obj, "=", &key.name, obj));
            f.cmd(cmd::score_add(&b.left.name, obj, -1));
            f.cmd(cmd::return_value(1));
            let id = if loaded.is_empty() {
                names.id(&format!("{unit}.{}", piece.name()))
            } else {
                names.id(&format!("{unit}.{}.go", piece.name()))
            };
            out.push((id, f));
        }
    }
    out
}
