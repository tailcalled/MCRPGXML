//! Fog that follows the state (docs/SCRIPT.md, "Fog"): an `<area>` whose `fog` or `dark` reads
//! runtime state repaints its biomes with `fillbiome` when the value's step changes
//! (`crate::fog` plans the biomes and the pieces; the place is a re-apply sink,
//! `check::places::Reapply::Fog`).
//!
//! - `<area>.fog.follow` watches what the values read. It computes each value (a `real`, in
//!   hundredths), rounds it to its step as `crate::fog::step` does, and if either step changed,
//!   notes them (`#<area>.fog.f`, `.d`, and in storage `<ns>:fog` for the macros), counts up the
//!   area's generation (`.gen`) and starts the repaint the next tick.
//! - `<area>.fog.step` repaints a few chunks a tick ([`CHUNKS_PER_TICK`]; one `fillbiome` costs
//!   the server about 6 ms a chunk, experiments/fog G.5): every piece (the area's part of one
//!   chunk) whose generation (`.p<i>`) isn't the area's, in order, while its chunk is loaded. If
//!   it ran out of chunks for this tick it runs again the next; if pieces are left whose chunks
//!   aren't loaded, the retry runs it again every second ([`super::retry`]). A change while a
//!   repaint runs counts the generation up again, so every piece painted with the older steps
//!   is painted again: the later change wins.
//! - `<area>.fog.p<i>` paints one piece: the base biome where both steps are 0, else the
//!   steps' biome (`<area>.fog.p<i>.set`, a macro with the steps from storage), each box only
//!   where its biome is of the base's family (`replace #<ns>:fog/<base>`).
//!
//! The pieces are known once realize has drawn the ground, so the step and piece functions and
//! `<area>.fog.init` (the first load: the steps of the initial world, every piece painted with
//! them) are written after it ([`functions`]).

use std::collections::BTreeMap;

use super::Compiler;
use super::flow::Num;
use super::flow::value::ValFn;
use super::names::{self, Holder, Names};
use super::retry::{self, Part};
use crate::datapack::{Function, ResourceId};
use crate::expand::Path;
use crate::fog::{self as plan, Level, Planned, STEPS};
use crate::version::commands as cmd;

/// Chunks repainted a tick: about 12 ms of server time (experiments/fog, G.5c: 2 a tick kept the
/// worst tick near 31 ms).
pub const CHUNKS_PER_TICK: i32 = 2;

/// An area whose fog follows the state.
#[derive(Clone, Debug)]
pub struct FogSink {
    pub path: Path,
    pub initial: (u8, u8),
}

/// The functions and scores of one area.
struct Fns {
    follow: ResourceId,
    step: ResourceId,
    init: ResourceId,
    f: Holder,
    d: Holder,
    clear: Holder,
    generation: Holder,
    pending: Holder,
    budget: Holder,
}

fn fns(names: &Names, p: &Path) -> Fns {
    let id = |what: &str| names.id(&format!("{}.fog.{what}", names::fn_path(p)));
    let h = |what: &str| names.progress(p, &format!("fog.{what}"));
    Fns {
        follow: id("follow"),
        step: id("step"),
        init: id("init"),
        f: h("f"),
        d: h("d"),
        clear: h("clear"),
        generation: h("gen"),
        pending: h("pending"),
        budget: h("budget"),
    }
}

fn piece_score(names: &Names, p: &Path, i: usize) -> Holder {
    names.progress(p, &format!("fog.p{i}"))
}

fn piece_fn(names: &Names, p: &Path, i: usize, what: &str) -> ResourceId {
    names.id(&format!("{}.fog.p{i}{what}", names::fn_path(p)))
}

fn storage(names: &Names) -> String {
    format!("{}:fog", names.ns)
}

/// The storage path of an area's steps (macro arguments `f` and `d`).
fn key(p: &Path) -> String {
    format!("\"{}\"", names::fn_path(p))
}

impl Compiler<'_> {
    /// Lowers the values of every area whose fog follows the state and watches what they read.
    /// Before anything assigning is compiled.
    pub fn fog_watch(&mut self) {
        for a in self.fog_areas.clone() {
            if !a.reactive() {
                continue;
            }
            let mut irs: Vec<Option<ValFn>> = Vec::new();
            let mut ok = true;
            for l in [&a.fog, &a.dark] {
                match l {
                    Level::Fixed(_) => irs.push(None),
                    Level::Follows { value, span, .. } => {
                        match self.value_fn(value, Num::Real, *span) {
                            Ok(ir) => irs.push(Some(ir)),
                            Err(u) => {
                                self.unwatchable(*span, &u);
                                ok = false;
                            }
                        }
                    }
                }
            }
            if !ok {
                continue;
            }
            let follow = fns(&self.names, &a.path).follow;
            let watched: Vec<&ValFn> = irs.iter().flatten().collect();
            if self.watch(&follow, &watched, a.span) {
                self.fog_values.insert(a.path.clone(), (a.clone(), irs));
            }
        }
    }

    /// Each followed area's `follow`, its load lines and its retry line. After everything that
    /// reads or assigns is compiled.
    pub fn fog_runtime(&mut self) {
        let names = self.names.clone();
        let st = storage(&names);
        let mut load = Function::new();
        for (p, (a, irs)) in self.fog_values.clone() {
            let s = fns(&names, &p);
            let host = names::fn_path(&p);
            let mut f = Function::new();
            f.comment(&format!(
                "The fog of the area {p} follows the state: if a step changed, it is repainted (docs/SCRIPT.md, \"Fog\")."
            ));
            let mut base = 0;
            let mut now = Vec::new();
            for (what, level, ir) in [("f", &a.fog, &irs[0]), ("d", &a.dark, &irs[1])] {
                let n = names.progress(&p, &format!("fog.n{what}"));
                match (level, ir) {
                    (Level::Follows { .. }, Some(ir)) => {
                        let h = names.progress(&p, &format!("fog.h{what}"));
                        self.value_store(&host, &mut f, ir, &h, &mut base);
                        for k in 0..=STEPS {
                            let range = match plan::step_range(k) {
                                (None, Some(hi)) => format!("..{hi}"),
                                (Some(lo), None) => format!("{lo}.."),
                                (Some(lo), Some(hi)) => format!("{lo}..{hi}"),
                                (None, None) => continue,
                            };
                            f.cmd(cmd::when(
                                &cmd::matches(&h.name, &h.obj, &range),
                                &cmd::score_set(&n.name, &n.obj, i32::from(k)),
                            ));
                        }
                    }
                    // Known when compiled.
                    _ => {
                        f.cmd(cmd::score_set(&n.name, &n.obj, i32::from(level.initial())));
                    }
                }
                now.push(n);
            }
            f.cmd(format!(
                "execute {} {} run {}",
                cmd::compare(&now[0].name, &now[0].obj, "=", &s.f.name, &s.f.obj),
                cmd::compare(&now[1].name, &now[1].obj, "=", &s.d.name, &s.d.obj),
                cmd::return_value(0)
            ));
            for (h, n) in [(&s.f, &now[0]), (&s.d, &now[1])] {
                f.cmd(cmd::score_op(&h.name, &h.obj, "=", &n.name, &n.obj));
            }
            note_steps(&mut f, &s, &st, &p);
            f.cmd(cmd::score_add(&s.generation.name, &s.generation.obj, 1));
            f.cmd(cmd::schedule_replace(&s.step.to_string(), 1));
            f.cmd(cmd::return_value(1));
            self.emit_fn(s.follow.clone(), f);
            if load.is_empty() {
                load.comment("Fog that follows the state: the steps the world was built with, then as the state says (docs/SCRIPT.md, \"Fog\").");
            }
            load.cmd(cmd::call(&s.init.to_string()));
            load.cmd(cmd::call(&s.follow.to_string()));
            self.add_retry_lines(Part::Fog, [retry::retry_line(&s.pending, &s.step)]);
            self.fog_sinks.push(FogSink {
                path: p.clone(),
                initial: a.initial(),
            });
        }
        self.load.extend(&load);
    }
}

/// Writes the steps where the macros read them, and whether both are 0 (the base biome).
fn note_steps(f: &mut Function, s: &Fns, st: &str, p: &Path) {
    for (h, field) in [(&s.f, "f"), (&s.d, "d")] {
        f.cmd(cmd::store_in_storage(
            st,
            &format!("{}.{field}", key(p)),
            &cmd::score_get(&h.name, &h.obj),
        ));
    }
    f.cmd(cmd::score_set(&s.clear.name, &s.clear.obj, 0));
    f.cmd(format!(
        "execute {} {} run {}",
        cmd::matches(&s.f.name, &s.f.obj, "0"),
        cmd::matches(&s.d.name, &s.d.obj, "0"),
        cmd::score_set(&s.clear.name, &s.clear.obj, 1)
    ));
}

/// After realize: each followed area's `init`, `step` and piece functions, from the plan.
pub fn functions(
    names: &Names,
    sinks: &[FogSink],
    planned: &[Planned],
) -> Vec<(ResourceId, Function)> {
    let st = storage(names);
    let by_path: BTreeMap<&Path, &Planned> = planned.iter().map(|a| (&a.path, a)).collect();
    let mut out = Vec::new();
    for sink in sinks {
        let Some(a) = by_path.get(&sink.path) else {
            continue;
        };
        let p = &sink.path;
        let s = fns(names, p);

        // init: the first load (and every load after: only what has no value yet).
        let mut f = Function::new();
        f.comment(&format!(
            "The fog of {p} as the world was built (steps {} and {}): on the first load; then a repaint left unfinished goes on.",
            a.initial.0, a.initial.1
        ));
        f.cmd(cmd::score_init(&s.generation.name, &s.generation.obj, 0));
        f.cmd(cmd::score_init(&s.f.name, &s.f.obj, i32::from(a.initial.0)));
        f.cmd(cmd::score_init(&s.d.name, &s.d.obj, i32::from(a.initial.1)));
        for i in 0..a.pieces.len() {
            let h = piece_score(names, p, i);
            f.cmd(cmd::score_init(&h.name, &h.obj, 0));
        }
        note_steps(&mut f, &s, &st, p);
        f.cmd(cmd::schedule_replace(&s.step.to_string(), 1));
        out.push((s.init.clone(), f));

        // step: a few chunks a tick, in order, those loaded.
        let mut f = Function::new();
        f.comment(&format!(
            "Repaints the fog of {p}: up to {CHUNKS_PER_TICK} chunks a tick, each whose fog isn't the latest (#{}.fog.gen), once loaded.",
            p
        ));
        f.cmd(cmd::score_set(
            &s.budget.name,
            &s.budget.obj,
            CHUNKS_PER_TICK,
        ));
        f.cmd(cmd::score_set(&s.pending.name, &s.pending.obj, 0));
        for (i, piece) in a.pieces.iter().enumerate() {
            let h = piece_score(names, p, i);
            let stale =
                cmd::not_compare(&h.name, &h.obj, "=", &s.generation.name, &s.generation.obj);
            f.cmd(format!(
                "execute {stale} {} {} run {}",
                cmd::matches(&s.budget.name, &s.budget.obj, "1.."),
                cmd::if_loaded(piece.at),
                cmd::call(&piece_fn(names, p, i, "").to_string())
            ));
            f.cmd(format!(
                "execute {stale} {} run {}",
                cmd::unless_loaded(piece.at),
                cmd::score_set(&s.pending.name, &s.pending.obj, 1)
            ));
        }
        f.comment("Out of chunks for this tick: the rest the next.");
        f.cmd(cmd::when(
            &cmd::matches(&s.budget.name, &s.budget.obj, "..0"),
            &cmd::return_run(&cmd::schedule_replace(&s.step.to_string(), 1)),
        ));
        retry::wait(
            &mut f,
            names,
            &s.pending,
            Some(&cmd::matches(&s.pending.name, &s.pending.obj, "1")),
        );
        f.cmd(cmd::return_value(0));
        out.push((s.step.clone(), f));

        // The pieces.
        for (i, piece) in a.pieces.iter().enumerate() {
            let h = piece_score(names, p, i);
            let mut f = Function::new();
            f.comment(&format!(
                "The fog of {p} in chunk {} {}: as the steps say.",
                piece.chunk.0, piece.chunk.1
            ));
            f.cmd(cmd::when(
                &cmd::matches(&s.clear.name, &s.clear.obj, "1"),
                &cmd::call(&piece_fn(names, p, i, ".base").to_string()),
            ));
            f.cmd(cmd::when(
                &cmd::matches(&s.clear.name, &s.clear.obj, "0"),
                &cmd::call_with_storage(&piece_fn(names, p, i, ".set").to_string(), &st, &key(p)),
            ));
            f.cmd(cmd::score_op(
                &h.name,
                &h.obj,
                "=",
                &s.generation.name,
                &s.generation.obj,
            ));
            f.cmd(cmd::score_add(&s.budget.name, &s.budget.obj, -1));
            out.push((piece_fn(names, p, i, ""), f));

            let mut base = Function::new();
            base.comment("Clear: the base biomes.");
            let mut set = Function::new();
            set.comment("The biomes of the steps $(f) (fog) and $(d) (dark), a macro.");
            for (lo, hi) in &piece.boxes {
                for b in &piece.bases {
                    let family = plan::family_tag(&names.ns, b);
                    base.cmd(cmd::fillbiome(*lo, *hi, b, &family));
                    let biome = format!("{}:fog/{}/f$(f)_d$(d)", names.ns, short(b));
                    set.cmd(cmd::macro_line(&cmd::fillbiome(*lo, *hi, &biome, &family)));
                }
            }
            out.push((piece_fn(names, p, i, ".base"), base));
            out.push((piece_fn(names, p, i, ".set"), set));
        }
    }
    out
}

fn short(base: &str) -> &str {
    base.strip_prefix("minecraft:").unwrap_or(base)
}
