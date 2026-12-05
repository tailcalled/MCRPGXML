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

use std::collections::BTreeSet;

use super::flow::Num;
use super::flow::value::ValFn;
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
    pub cond: ValFn,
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
                    let mut named = BTreeSet::new();
                    self.named_reads(&inst, file, &[], &w.cond, &mut named, 0);
                    if w.changes.is_some() {
                        let span = w.cond.span;
                        let cond = self.value_fn_any(&v, span);
                        // Its initial value, as the initial world shows it.
                        let init = cond.as_ref().ok().and_then(|c| {
                            let num = c.num;
                            let iv = v.residual().eval(&|r| self.initial.lookup(r))?;
                            self.value_fn(&iv, num, span).ok()?.konst()
                        });
                        self.add_when(&at, i, &seg, Vec::new(), cond, w, Some(init), named);
                    } else {
                        let cond = self.value_fn(&v, Num::Bool, w.cond.span);
                        self.add_when(&at, i, &seg, Vec::new(), cond, w, None, named);
                    }
                    continue;
                };
                // `for s in parts.children { when ... }`: one block per element.
                let lx0 = super::flow::Lx {
                    inst: &inst,
                    file,
                    scope: &[],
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
                    let scope = vec![(fw.var.name.clone(), super::flow::Local::Elem(e.clone()))];
                    let (num, changes) = match w.changes {
                        Some(_) => (None, Some(None)),
                        None => (Some(Num::Bool), None),
                    };
                    let mut named = BTreeSet::new();
                    self.named_reads(&inst, file, &scope, &w.cond, &mut named, 0);
                    let cond = self.expr_fn(&inst, file, scope, &w.cond, num);
                    let seg = format!("{seg}.e{}", k + 1);
                    self.add_when(&inst, i, &seg, vec![e], cond, w, changes, named);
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
        cond: Result<ValFn, super::Unsup>,
        w: &ast::WhenDecl,
        changes: Option<Option<i32>>,
        named: BTreeSet<Holder>,
    ) {
        let cond = match cond {
            // Never true (`s is ref step && ...` for an element that isn't a step): no block.
            Ok(c) if c.konst() == Some(0) && changes.is_none() => return,
            // A `changes` value known when compiled never changes.
            Ok(c) if c.konst().is_some() && changes.is_some() => return,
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
        // It reads every state its value names, on both sides of an `if` too (docs/proposals/
        // script-ir.md, "Rulings"): what expansion decided away still wakes it.
        let mut sources: BTreeSet<Holder> = named;
        if let Ok(s) = self.value_sources(&cond, w.cond.span) {
            for x in s {
                if let super::sources::Source::Score(h) = x {
                    sources.insert(h);
                }
            }
        }
        for h in &sources {
            let ws = self.watchers.entry(h.clone()).or_default();
            if !ws.contains(&check) {
                ws.push(check.clone());
            }
        }
        let key = UnitKey {
            inst: inst.clone(),
            member: MemberRef::When(i),
            elems,
        };
        // A store to what it reads wakes its block in place ([`super::flow::link`]).
        for h in sources {
            let ws = self.when_watch.entry(h).or_default();
            if !ws.contains(&key) {
                ws.push(key.clone());
            }
        }
        self.unit(&key);
        self.when_list.push(When {
            key,
            last: self.names.progress(inst, seg),
            check,
            rise,
            cond,
            changes,
            span: w.kw,
        });
    }

    /// The states a `when` value names in its source (its own, other components' `pub state`, what
    /// its params, `let`s and pure functions read), whichever side of an `if` they are on.
    #[allow(clippy::too_many_arguments)]
    fn named_reads(
        &mut self,
        inst: &Path,
        file: crate::syntax::source::FileId,
        scope: &[(String, super::flow::Local)],
        e: &ast::Expr,
        out: &mut BTreeSet<Holder>,
        depth: u32,
    ) {
        use crate::check::NameRef;
        use crate::syntax::ast::{ExprKind, StrPart};
        if depth > 16 {
            return;
        }
        let name = self.ck.table(file).names.get(&e.id).cloned();
        let lx = super::flow::Lx { inst, file, scope };
        match &e.kind {
            ExprKind::Name(_) => match name {
                Some(NameRef::State(c, s)) => {
                    if let Ok((h, _)) = self.state_holder(inst, c, &s, e.span) {
                        out.insert(h);
                    }
                }
                Some(NameRef::Param(_, p)) => {
                    let v = self
                        .tree
                        .node(inst)
                        .and_then(|n| n.attr(&p))
                        .map(|a| a.value.clone());
                    if let Some(v @ crate::expand::Value::Runtime(_)) = v
                        && let Ok(f) = self.value_fn_any(&v, e.span)
                        && let Ok(s) = self.value_sources(&f, e.span)
                    {
                        for x in s {
                            if let super::sources::Source::Score(h) = x {
                                out.insert(h);
                            }
                        }
                    }
                }
                Some(NameRef::Let(c, n)) => {
                    if let Some(l) = crate::check::let_decl(self.ck, c, &n) {
                        let f = self.ck.env.comp(c).file;
                        self.named_reads(inst, f, &[], &l.value, out, depth + 1);
                    }
                }
                _ => {}
            },
            ExprKind::Member(base, _) => match (name, self.elem_of(&lx, base)) {
                (Some(NameRef::State(c, s)), Ok(p)) => {
                    if let Ok((h, _)) = self.state_holder(&p, c, &s, e.span) {
                        out.insert(h);
                    }
                }
                (Some(NameRef::Let(c, n)), Ok(p)) => {
                    if let Some(l) = crate::check::let_decl(self.ck, c, &n) {
                        let f = self.ck.env.comp(c).file;
                        self.named_reads(&p, f, &[], &l.value, out, depth + 1);
                    }
                }
                _ => self.named_reads(inst, file, scope, base, out, depth + 1),
            },
            ExprKind::Call(callee, args) => {
                for a in args {
                    self.named_reads(inst, file, scope, &a.value, out, depth + 1);
                }
                if let Some(info) = self.ck.table(file).calls.get(&e.id).cloned()
                    && let Ok((key, _)) = self.user_call_key(&lx, callee, args, &info)
                    && let Ok(deps) = self.fn_sources(&key, e.span)
                {
                    for x in deps.iter() {
                        if let super::sources::Source::Score(h) = x {
                            out.insert(h.clone());
                        }
                    }
                }
            }
            ExprKind::Str(s) => {
                for p in &s.parts {
                    if let StrPart::Expr(x) = p {
                        self.named_reads(inst, file, scope, x, out, depth + 1);
                    }
                }
            }
            ExprKind::Paren(x) | ExprKind::Opt(x) | ExprKind::Unary(_, x) | ExprKind::Is(x, _) => {
                self.named_reads(inst, file, scope, x, out, depth + 1);
            }
            ExprKind::Binary(_, a, b) | ExprKind::Range { lo: a, hi: b, .. } => {
                self.named_reads(inst, file, scope, a, out, depth + 1);
                self.named_reads(inst, file, scope, b, out, depth + 1);
            }
            ExprKind::If(c, a, b) => {
                for x in [c, a, b] {
                    self.named_reads(inst, file, scope, x, out, depth + 1);
                }
            }
            ExprKind::List(xs) | ExprKind::Choice(xs) => {
                for x in xs {
                    self.named_reads(inst, file, scope, x, out, depth + 1);
                }
            }
            _ => {}
        }
    }

    /// The check and rise functions of every `when` block, and the load lines (the
    /// remembered values, then every check once), run on load once the world is there
    /// ([`Compiler::boot`]). After the state initialisation.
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
                // No initial value: what it is at the first load (computed in a function of its
                // own, only then).
                Some(None) => {
                    let path = format!("{}.init", w.check.path);
                    let mut g = Function::new();
                    g.comment("`when ... changes`: the value at the first load.");
                    let mut base = 0;
                    self.value_store(&path, &mut g, &w.cond, &w.last, &mut base);
                    g.cmd(cmd::return_value(1));
                    let id = names.id(&path);
                    self.emit_fn(id.clone(), g);
                    load.cmd(cmd::when(
                        &cmd::unset(&w.last.name, &w.last.obj),
                        &cmd::call(&id.to_string()),
                    ));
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
            match w.cond.konst() {
                Some(0) => {}
                Some(_) => {
                    f.cmd(cmd::return_run(&cmd::call(&rise.to_string())));
                }
                None => {
                    let mut base = 0;
                    let c = self.value_cond(&w.check.path, &mut f, &w.cond, &mut base);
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
        // Run once the world is there: a block may start a call that waits (docs/SCRIPT.md,
        // "The first load").
        self.boot.extend(&load);
    }

    /// The check of a `when value changes`: computes the value, and if it differs from the
    /// remembered one, remembers it and starts the block.
    fn changes_check(&mut self, names: &names::Names, w: &When, loc: &str) {
        let mut f = Function::new();
        f.comment(&format!(
            "`when ... changes` ({loc}): called when what it reads changes; runs the block when the value differs from the last one."
        ));
        let now = names.var(&w.check.path, "now");
        let mut base = 0;
        self.value_store(&w.check.path, &mut f, &w.cond, &now, &mut base);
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
