//! `when` blocks (LANGUAGE.md §9; docs/SCRIPT.md, "`when` blocks"): `when value { ... }` in
//! a component runs its block each time `value` turns true.
//!
//! The value is lowered in its component instance (a param reads what expansion computed
//! for it, usually a residual reading state), and watched like a reactive `{% if %}`: every
//! assignment to a score it reads calls `<instance>/when.check` (`when-2.check` for the
//! second block...), and a value reading inventories is checked after inventory changes
//! instead ([`super::poll`]). The check remembers the last value in
//! `#<instance>.when` (in `<ns>.state`): if the value holds and didn't before, `.rise` sets
//! it and starts the block (a unit like a handler, `<instance>/when`); if it doesn't hold,
//! it clears it. On load the remembered value is set only if it has none yet (so `/reload`
//! doesn't run a block again), then every check runs once: a value that holds on the first
//! load counts as turning true.
//!
//! A `when` inside a `for` member (`for s in parts.children { when s.ready { ... } }`) is one
//! block per element of the list (known when the map is compiled): `when-2.e1.check`,
//! `when-2.e2.check`..., each a unit with the element bound to the loop variable.
//!
//! A polled check runs only while the leading conjuncts of its value that read scores hold
//! ([`poll_guard`]): a step's `active && party.has(x)` costs one condition a second while
//! the step isn't active.
//!
//! The value is watched through its sources (docs/SCRIPT.md, "Reactive sources": state,
//! inventories, entity fields, regions, pure functions); one the runtime can't observe is an
//! error.
//!
//! **`when value changes { ... }`** runs its block each time the value changes at all. The
//! check computes the value and compares it with the remembered one (the value itself, a
//! score: a number, true/false as 0/1, an enum's variant index); if they differ it remembers
//! the new one and starts the block (no `.rise`). On the first load the remembered value is
//! the value's **initial** one (what the initial world shows, [`crate::reactive::Initial`]),
//! then the check runs: the block runs on load only if the value already differs from it. A
//! value with no initial value (a function call, a `for` member's) starts from what it is at
//! the first load, so it doesn't run then.

use super::ir::{Emitter, Ir, Num};
use super::names::{self, Holder};
use super::{Compiler, MemberRef, UnitKey};
use crate::datapack::{Function, ResourceId};
use crate::expand::{Kind, Path};
use crate::syntax::ast;
use crate::syntax::source::Span;
use crate::version::commands as cmd;

/// One `when` block of one component instance (for one element, inside a `for` member).
pub struct When {
    pub key: UnitKey,
    /// The remembered value.
    pub last: Holder,
    pub check: ResourceId,
    pub rise: ResourceId,
    pub cond: Ir,
    /// `when value changes`: the block runs on every change; `Some(init)` is the value's
    /// initial value when it has one (else the value at the first load counts as it).
    pub changes: Option<Option<i32>>,
    pub span: Span,
}

/// The name of the n-th (0-based) `when` block of a component: `when`, `when-2`...
pub fn segment(n: usize) -> String {
    if n == 0 {
        "when".into()
    } else {
        format!("when-{}", n + 1)
    }
}

/// The leading conjuncts of `c` (`a && b && ...`) that read only scores: a polled check
/// runs only while they hold (`execute if <guard> run ...`), which costs one condition
/// instead of the whole check while, say, a quest step isn't active.
pub fn poll_guard(names: &names::Names, c: &Ir) -> Option<String> {
    fn conjuncts<'i>(c: &'i Ir, out: &mut Vec<&'i Ir>) {
        match c {
            Ir::And(a, b) => {
                conjuncts(a, out);
                conjuncts(b, out);
            }
            c => out.push(c),
        }
    }
    let mut cs = Vec::new();
    conjuncts(c, &mut cs);
    let mut parts = Vec::new();
    for x in cs {
        if super::poll::reads_items(x) || x.has_call() {
            break;
        }
        let mut f = Function::new();
        let mut em = Emitter::new(names);
        let cond = em.cond(&mut f, x);
        if !f.is_empty() {
            break;
        }
        parts.push(cond);
    }
    (!parts.is_empty()).then(|| parts.join(" "))
}

impl<'a> Compiler<'a> {
    /// Lowers every `when` value of every component instance (one per element for a `when`
    /// in a `for` member) and registers its check as a watcher of what it reads. Runs
    /// before anything that assigns is compiled.
    pub fn whens(&mut self) {
        let insts: Vec<(Path, crate::check::types::CompId)> = self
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
            let file = self.ck.env.comp(comp).file;
            // Plain `when`s were evaluated by expansion, in order (`Instance::whens`).
            let mut plain = 0;
            for (i, (w, each)) in ast::whens(members).into_iter().enumerate() {
                let seg = segment(i);
                let Some(fw) = each else {
                    // A `static when` once for the type, at its static path, with the value
                    // expansion computed at its first instance (it reads nothing of it).
                    let at = if w.static_kw.is_some() {
                        let at = crate::expand::static_path(self.ck, comp);
                        if self.tree.statics.get(&at).map(|n| &n.path) != Some(&inst) {
                            plain += 1;
                            continue;
                        }
                        at
                    } else {
                        inst.clone()
                    };
                    let Some(v) = self
                        .tree
                        .node(&inst)
                        .and_then(|n| n.whens.get(plain))
                        .cloned()
                    else {
                        plain += 1;
                        continue;
                    };
                    plain += 1;
                    if w.changes.is_some() {
                        let span = w.cond.span;
                        let cond = match self.value_rval(&v, span) {
                            Ok(super::lower::RVal::Num(ir)) => Ok(ir),
                            Ok(_) => Err(super::Unsup::new(span, format!("the value `{v}`"))),
                            Err(u) => Err(u),
                        };
                        // Its initial value, as the initial world shows it.
                        let init = cond.as_ref().ok().and_then(|ir| {
                            let iv = v.residual().eval(&|r| self.initial.lookup(r))?;
                            self.value_ir(&iv, ir.num(), span).ok()?.as_const()
                        });
                        self.add_when(&at, i, &seg, Vec::new(), cond, w, Some(init));
                    } else {
                        let cond = self.value_ir(&v, Num::Bool, w.cond.span);
                        self.add_when(&at, i, &seg, Vec::new(), cond, w, None);
                    }
                    continue;
                };
                // `for s in parts.children { when ... }`: one block per element.
                let lx0 = super::lower::Lx {
                    inst: &inst,
                    file,
                    scope: &[],
                    unit: None,
                };
                let Some(elems) = self.elements_of(&lx0, &fw.iter) else {
                    self.warn(
                        fw.iter.span,
                        "a `for` member over this list isn't supported at runtime yet".into(),
                        Some("its `when` blocks never run in the compiled map (an element's `children` or `T.all` works)".into()),
                    );
                    continue;
                };
                for (k, e) in elems.into_iter().enumerate() {
                    let scope = vec![(fw.var.name.clone(), super::lower::Local::Elem(e.clone()))];
                    let lx = super::lower::Lx {
                        inst: &inst,
                        file,
                        scope: &scope,
                        unit: None,
                    };
                    let cond = self.num(&lx, &w.cond);
                    let (cond, changes) = match w.changes {
                        Some(_) => (cond, Some(None)),
                        None => (cond.map(|c| super::ir::coerce(c, Num::Bool)), None),
                    };
                    let seg = format!("{seg}.e{}", k + 1);
                    self.add_when(&inst, i, &seg, vec![e], cond, w, changes);
                }
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn add_when(
        &mut self,
        inst: &Path,
        i: usize,
        seg: &str,
        elems: Vec<Path>,
        cond: Result<Ir, super::Unsup>,
        w: &ast::WhenDecl,
        changes: Option<Option<i32>>,
    ) {
        let cond = match cond {
            // Never true (`s is ref step && ...` for an element that isn't a step): no block.
            Ok(c) if c.as_const() == Some(0) && changes.is_none() => return,
            // A `changes` value known when compiled never changes.
            Ok(c) if c.as_const().is_some() && changes.is_some() => return,
            Ok(c) => c,
            Err(u) => {
                self.unwatchable(w.cond.span, &u);
                return;
            }
        };
        let base = format!("{}/{seg}", names::fn_path(inst));
        let check = self.names.id(&format!("{base}.check"));
        let rise = self.names.id(&format!("{base}.rise"));
        if !self.watch(&check, &[&cond], w.cond.span) {
            return;
        }
        self.when_list.push(When {
            key: UnitKey {
                inst: inst.clone(),
                member: MemberRef::When(i),
                elems,
            },
            last: self.names.progress(inst, seg),
            check,
            rise,
            cond,
            changes,
            span: w.kw,
        });
    }

    /// The check and rise functions of every `when` block, and the load lines (the
    /// remembered values, then every check once). After the state initialisation.
    pub fn when_functions(&mut self) {
        let whens = std::mem::take(&mut self.when_list);
        if whens.is_empty() {
            return;
        }
        let names = self.names.clone();
        let mut load = Function::new();
        load.comment("`when` blocks (docs/SCRIPT.md): the last value of each (first load only), then each check once.");
        for w in &whens {
            match w.changes {
                None => {
                    load.cmd(cmd::score_init(&w.last.name, &w.last.obj, 0));
                }
                Some(Some(init)) => {
                    load.cmd(cmd::score_init(&w.last.name, &w.last.obj, init));
                }
                // No initial value: what it is at the first load.
                Some(None) => {
                    let mut em = Emitter::new(&names).calling(&w.check.path, [&w.cond]);
                    let v = em.eval(&mut load, &w.cond);
                    let line = match v {
                        super::ir::Opnd::Const(c) => cmd::score_set(&w.last.name, &w.last.obj, c),
                        super::ir::Opnd::Score(t) => {
                            cmd::score_op(&w.last.name, &w.last.obj, "=", &t.name, &t.obj)
                        }
                    };
                    load.cmd(cmd::when(&cmd::unset(&w.last.name, &w.last.obj), &line));
                }
            }
        }
        for w in &whens {
            let loc = self.loc(w.span);
            if w.changes.is_some() {
                self.changes_check(&names, w, &loc);
                load.cmd(cmd::call(&w.check.to_string()));
                continue;
            }
            let rise = w.rise.clone();

            // check
            let mut f = Function::new();
            f.comment(&format!(
                "`when` ({loc}): called when what it reads changes; runs the block when the value turns true."
            ));
            match w.cond.as_const() {
                Some(0) => {}
                Some(_) => {
                    f.cmd(cmd::return_run(&cmd::call(&rise.to_string())));
                }
                None => {
                    let mut em = Emitter::new(&names).calling(&w.check.path, [&w.cond]);
                    let c = em.cond(&mut f, &w.cond);
                    f.cmd(cmd::when(
                        &c,
                        &cmd::return_run(&cmd::call(&rise.to_string())),
                    ));
                }
            }
            f.cmd(cmd::score_set(&w.last.name, &w.last.obj, 0));
            f.cmd(cmd::return_value(1));
            self.emit_fn(w.check.clone(), f);

            // rise
            let mut f = Function::new();
            f.comment(&format!(
                "`when` ({loc}): the value holds; the block runs if it didn't before."
            ));
            f.cmd(cmd::when(
                &cmd::matches(&w.last.name, &w.last.obj, "1"),
                &cmd::return_value(1),
            ));
            f.cmd(cmd::score_set(&w.last.name, &w.last.obj, 1));
            self.start_unit(&names, &mut f, &w.key, &[], false);
            f.cmd(cmd::return_value(1));
            self.emit_fn(rise, f);

            load.cmd(cmd::call(&w.check.to_string()));
        }
        self.load.extend(&load);
    }

    /// The check of a `when value changes`: computes the value, and if it differs from the
    /// remembered one, remembers it and starts the block.
    fn changes_check(&mut self, names: &names::Names, w: &When, loc: &str) {
        let mut f = Function::new();
        f.comment(&format!(
            "`when ... changes` ({loc}): called when what it reads changes; runs the block when the value differs from the last one."
        ));
        let mut em = Emitter::new(names).calling(&w.check.path, [&w.cond]);
        let now = match em.eval(&mut f, &w.cond) {
            super::ir::Opnd::Score(h) => h,
            super::ir::Opnd::Const(c) => {
                let t = em.temp();
                f.cmd(cmd::score_set(&t.name, &t.obj, c));
                t
            }
        };
        let (l, o) = (&w.last.name, &w.last.obj);
        f.cmd(cmd::when(
            &cmd::compare(l, o, "=", &now.name, &now.obj),
            &cmd::return_value(0),
        ));
        f.cmd(cmd::score_op(l, o, "=", &now.name, &now.obj));
        self.start_unit(names, &mut f, &w.key, &[], false);
        f.cmd(cmd::return_value(1));
        self.emit_fn(w.check.clone(), f);
    }
}
