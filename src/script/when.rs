//! `when` blocks (LANGUAGE.md §9; docs/SCRIPT.md, "`when` blocks"): `when value { ... }` in
//! a component runs its block each time `value` turns true.
//!
//! The value is lowered in its component instance (a param reads what expansion computed
//! for it, usually a residual reading state), and watched like a reactive `{% if %}`: every
//! assignment to a score it reads calls `<instance>/when.check` (`when-2.check` for the
//! second block...), and a value reading inventories is checked by the poll timer once a
//! second instead ([`super::quest::POLL_TICKS`]). The check remembers the last value in
//! `#<instance>.when` (in `<ns>.state`): if the value holds and didn't before, `.rise` sets
//! it and starts the block (a unit like a handler, `<instance>/when`); if it doesn't hold,
//! it clears it. On load the remembered value is set only if it has none yet (so `/reload`
//! doesn't run a block again), then every check runs once: a value that holds on the first
//! load counts as turning true.
//!
//! A value the runtime can't watch (an entity's field) is a warning: the block never runs.

use super::ir::{Emitter, Ir, Num};
use super::names::{self, Holder};
use super::{Compiler, MemberRef, UnitKey};
use crate::datapack::{Function, ResourceId};
use crate::expand::{Kind, Path};
use crate::syntax::ast::Member;
use crate::syntax::source::Span;
use crate::version::commands as cmd;

/// One `when` block of one component instance.
pub struct When {
    pub key: UnitKey,
    /// The remembered value.
    pub last: Holder,
    pub check: ResourceId,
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

impl<'a> Compiler<'a> {
    /// Lowers every `when` value of every component instance and registers its check as a
    /// watcher of what it reads. Runs before anything that assigns is compiled.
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
            let whens: Vec<&'a crate::syntax::ast::WhenDecl> = members
                .iter()
                .filter_map(|m| match m {
                    Member::When(w) => Some(w),
                    _ => None,
                })
                .collect();
            for (i, w) in whens.into_iter().enumerate() {
                let Some(v) = self.tree.node(&inst).and_then(|n| n.whens.get(i)).cloned() else {
                    continue;
                };
                let cond = match self.value_ir(&v, Num::Bool, w.cond.span) {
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
                        continue;
                    }
                };
                let seg = segment(i);
                let check = self
                    .names
                    .id(&format!("{}/{seg}.check", names::fn_path(&inst)));
                self.watch(&check, std::iter::once(&cond));
                self.when_list.push(When {
                    key: UnitKey {
                        inst: inst.clone(),
                        member: MemberRef::When(i),
                        elems: Vec::new(),
                    },
                    last: self.names.progress(&inst, &seg),
                    check,
                    cond,
                    span: w.kw,
                });
            }
        }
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
            let path = names::fn_path(&w.key.inst);
            let MemberRef::When(i) = w.key.member else {
                continue;
            };
            let rise = names.id(&format!("{path}/{}.rise", segment(i)));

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
