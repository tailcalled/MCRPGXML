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
//! A `when` inside a `for` member (`for s in children { when s.ready { ... } }`) is one
//! block per element of the list (known when the map is compiled): `when-2.e1.check`,
//! `when-2.e2.check`..., each a unit with the element bound to the loop variable.
//!
//! A polled check runs only while the leading conjuncts of its value that read scores hold
//! ([`poll_guard`]): a step's `active && party.has(x)` costs one condition a second while
//! the step isn't active.
//!
//! A value the runtime can't watch (an entity's field) is a warning: the block never runs.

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
                    let cond = self.value_ir(&v, Num::Bool, w.cond.span);
                    self.add_when(&at, i, &seg, Vec::new(), cond, w);
                    continue;
                };
                // `for s in children { when ... }`: one block per element.
                let Some(elems) = self.elements_of(&inst, file, &fw.iter) else {
                    self.warn(
                        fw.iter.span,
                        "a `for` member over this list isn't supported at runtime yet".into(),
                        Some("its `when` blocks never run in the compiled map (a list param of elements or `T.all` works)".into()),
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
                    let cond = self
                        .num(&lx, &w.cond)
                        .map(|c| super::ir::coerce(c, Num::Bool));
                    self.add_when(&inst, i, &format!("{seg}.e{}", k + 1), vec![e], cond, w);
                }
            }
        }
    }

    fn add_when(
        &mut self,
        inst: &Path,
        i: usize,
        seg: &str,
        elems: Vec<Path>,
        cond: Result<Ir, super::Unsup>,
        w: &ast::WhenDecl,
    ) {
        let cond = match cond {
            // Never true (`s is step && ...` for an element that isn't a step): no block.
            Ok(c) if c.as_const() == Some(0) => return,
            Ok(c) => c,
            Err(u) => {
                self.warn(
                    u.span,
                    format!(
                        "a `when` reading {} can't be watched at runtime yet",
                        u.what
                    ),
                    Some("this block never runs in the compiled map".into()),
                );
                return;
            }
        };
        let base = format!("{}/{seg}", names::fn_path(inst));
        let check = self.names.id(&format!("{base}.check"));
        let rise = self.names.id(&format!("{base}.rise"));
        self.watch(&check, std::iter::once(&cond));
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
            load.cmd(cmd::score_init(&w.last.name, &w.last.obj, 0));
        }
        for w in &whens {
            let loc = self.loc(w.span);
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
                    let mut em = Emitter::new(&names);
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
}
