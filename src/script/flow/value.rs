//! Values computed from state for the runtime machinery (docs/proposals/script-ir.md, section
//! 5): a reactive `{% if %}`'s cases, a re-applied value, a `when` value, a reactive `locked`, a
//! state's initial value. Each is a small function without params returning a number
//! ([`ValFn`]), built by one helper from what expansion computed (or, for a `when` in a `for`
//! member, from the source); what it watches is what it reads ([`Compiler::value_sources`]).

use std::collections::BTreeSet;

use super::expr::V;
use super::print::{Mode, Res};
use super::{Arg, Cmp, End, Fb, Func, Local, Num, Op, Seen};
use crate::datapack::Function;
use crate::expand::{Path, Value};
use crate::script::names::Holder;
use crate::script::sources::{Blocked, Source, Why};
use crate::script::{Compiler, UnitKey, Unsup};
use crate::syntax::ast::Expr;
use crate::syntax::source::{FileId, Span};
use crate::version::commands as cmd;

/// A value computed from state: a function without params returning a number.
#[derive(Clone, Debug)]
pub struct ValFn {
    pub func: Func,
    pub num: Num,
}

impl ValFn {
    /// Its value, when it is known when the map is compiled.
    pub fn konst(&self) -> Option<i32> {
        let e = &self.func.blocks[self.func.entry];
        match (
            &e.end,
            e.ops.iter().all(|(op, _)| matches!(op, Op::Comment(_))),
        ) {
            (Some(End::Return(Some(Arg::Const(c)))), true) => Some(*c),
            _ => None,
        }
    }

    /// The value known when compiled.
    pub fn of(c: i32, num: Num) -> ValFn {
        let mut func = Func::new("", "", false, Some(num));
        func.blocks[0].end = Some(End::Return(Some(Arg::Const(c))));
        ValFn { func, num }
    }
}

impl<'a> Compiler<'a> {
    fn value_builder(&self, inst: &Path, file: FileId, span: Span) -> Fb {
        Fb::new(
            Func::new("", "a value", false, None),
            inst,
            file,
            None,
            span,
        )
    }

    fn finish_value(b: Fb, v: Arg, num: Num) -> ValFn {
        let mut b = b;
        b.end(End::Return(Some(v)));
        let mut func = b.finish();
        func.ret = Some(num);
        ValFn { func, num }
    }

    /// A value expansion computed (an attribute, a `when` value, a state's initial value), as a
    /// number of kind `num` (an `int` widens to a `real`).
    pub fn value_fn(&mut self, v: &Value, num: Num, span: Span) -> Result<ValFn, Unsup> {
        let inst = self.tree.root.path.clone();
        let mut b = self.value_builder(&inst, span.file, span);
        match self.value_v(&mut b, v, span)? {
            V::Num(a, n) => {
                let a = b.coerce(a, n, num);
                Ok(Self::finish_value(b, a, num))
            }
            _ => Err(Unsup::new(span, format!("the value `{v}`"))),
        }
    }

    /// The same, keeping its own kind (a `when ... changes`).
    pub fn value_fn_any(&mut self, v: &Value, span: Span) -> Result<ValFn, Unsup> {
        let inst = self.tree.root.path.clone();
        let mut b = self.value_builder(&inst, span.file, span);
        match self.value_v(&mut b, v, span)? {
            V::Num(a, n) => Ok(Self::finish_value(b, a, n)),
            _ => Err(Unsup::new(span, format!("the value `{v}`"))),
        }
    }

    /// An expression lowered in the instance at `inst` with `scope` (a `when` in a `for` member,
    /// its loop variable bound to the element); `num`: coerced to it.
    pub fn expr_fn(
        &mut self,
        inst: &Path,
        file: FileId,
        scope: Vec<(String, Local)>,
        e: &Expr,
        num: Option<Num>,
    ) -> Result<ValFn, Unsup> {
        let mut b = self.value_builder(inst, file, e.span);
        b.scope = scope;
        let (a, n) = self.num(&mut b, e)?;
        let (a, n) = match num {
            Some(to) => (b.coerce(a, n, to), to),
            None => (a, n),
        };
        Ok(Self::finish_value(b, a, n))
    }

    /// Whether all of `conds` hold (`(true, v)`: `v` doesn't), as one bool.
    pub fn conds_fn(&mut self, conds: &[(bool, &Value)], span: Span) -> Result<ValFn, Unsup> {
        let inst = self.tree.root.path.clone();
        let mut b = self.value_builder(&inst, span.file, span);
        let mut all = Arg::Const(1);
        for (neg, v) in conds {
            let a = match self.value_v(&mut b, v, span)? {
                V::Num(a, _) => a,
                _ => return Err(Unsup::new(span, format!("the value `{v}`"))),
            };
            let a = if *neg { b.not(a) } else { a };
            all = b.and(all, a);
        }
        Ok(Self::finish_value(b, all, Num::Bool))
    }

    /// Writes the commands computing `v` into `f` (a function of the runtime, named `host`):
    /// where the result is. A value of several blocks (one side of a `&&` calls a function) is
    /// a function of its own, `<host>.v<n>`, its result in `#<host>.v<n>`.
    pub fn value_into(&mut self, host: &str, f: &mut Function, v: &ValFn, base: &mut usize) -> Res {
        if let Some(c) = v.konst() {
            return Res::Const(c);
        }
        let n = self.value_count.entry(host.to_string()).or_insert(0);
        *n += 1;
        let entry = self.names.id(&format!("{host}.v{n}"));
        let out = self.names.var(host, &format!("v{n}"));
        let p = self.print(
            &v.func,
            Mode::Value {
                out: out.clone(),
                entry: entry.clone(),
            },
            base,
        );
        for (id, g) in p.fns {
            self.emit_fn(id, g);
        }
        match p.inline {
            Some((g, res)) => {
                f.extend(&g);
                res
            }
            None => {
                f.cmd(cmd::call(&entry.to_string()));
                Res::Score(out)
            }
        }
    }

    /// The condition "`v` holds", after its commands in `f`.
    pub fn value_cond(
        &mut self,
        host: &str,
        f: &mut Function,
        v: &ValFn,
        base: &mut usize,
    ) -> String {
        let var = self.names.var_obj.clone();
        self.value_into(host, f, v, base).cond(&var)
    }

    /// `dst = v`, after its commands in `f`.
    pub fn value_store(
        &mut self,
        host: &str,
        f: &mut Function,
        v: &ValFn,
        dst: &Holder,
        base: &mut usize,
    ) {
        match self.value_into(host, f, v, base) {
            Res::Const(c) => {
                f.cmd(cmd::score_set(&dst.name, &dst.obj, c));
            }
            Res::Score(h) => {
                if &h != dst {
                    f.cmd(cmd::score_op(&dst.name, &dst.obj, "=", &h.name, &h.obj));
                }
            }
            Res::Cond(c) => store_cond(f, dst, &c),
        }
    }

    /// What a value reads, as the sources a reactive value watches (docs/SCRIPT.md, "Reactive
    /// sources"), or why it can't be watched.
    pub fn value_sources(&mut self, v: &ValFn, span: Span) -> Result<BTreeSet<Source>, Blocked> {
        let mut out = BTreeSet::new();
        self.func_sources(&v.func, span, &mut out)?;
        Ok(out)
    }

    /// The sources of what a function reads, through the functions it calls.
    pub fn func_sources(
        &mut self,
        f: &Func,
        span: Span,
        out: &mut BTreeSet<Source>,
    ) -> Result<(), Blocked> {
        for (b, blk) in f.blocks.iter().enumerate() {
            if !f.reachable()[b] {
                continue;
            }
            for (op, _) in &blk.ops {
                match op {
                    // A function's variables are computed from what it reads.
                    Op::Load(_, h) if h.obj == self.names.state_obj => {
                        out.insert(Source::Score(h.clone()));
                    }
                    Op::Draw(..) | Op::Chance(..) => {
                        return Err(Blocked::unseen(
                            span,
                            crate::check::fields::Unseen::DrawEachTime,
                        ));
                    }
                    Op::Take { .. } => {
                        return Err(Blocked::unseen(span, crate::check::fields::Unseen::Take));
                    }
                    Op::Test(_, _, seen) | Op::Query(_, _, _, seen) => match seen {
                        Seen::By(s) => {
                            out.insert(s.clone());
                        }
                        Seen::Not(u) => return Err(Blocked::unseen(span, *u)),
                    },
                    Op::Call { key, .. } => {
                        let deps = self.fn_sources(key, span)?;
                        out.extend(deps.iter().cloned());
                    }
                    Op::Start { .. } | Op::Store(..) | Op::Run(..) => {
                        return Err(Blocked::new(span, "something with effects"));
                    }
                    _ => {}
                }
            }
        }
        Ok(())
    }

    /// A function's dependency set: the sources of everything its body reads, through the
    /// functions it calls (memoised per unit). `at`: the reactive value it is called from (where
    /// an error is reported). A function that isn't pure (the checker's
    /// [`crate::check::FnReads`]) can't be watched.
    pub fn fn_sources(&mut self, key: &UnitKey, at: Span) -> crate::script::sources::FnDeps {
        if let Some(d) = self.fn_deps.get(key) {
            return d.clone().map_err(|mut b| {
                b.span = at;
                b
            });
        }
        // While it is walked (it may call itself).
        self.fn_deps
            .insert(key.clone(), Ok(std::rc::Rc::new(BTreeSet::new())));
        let r = self.walk_fn(key, at);
        self.fn_deps.insert(key.clone(), r.clone());
        r
    }

    fn walk_fn(&mut self, key: &UnitKey, at: Span) -> crate::script::sources::FnDeps {
        let Some(decl) = self.decl(&key.inst, &key.member) else {
            return Err(Blocked::new(at, "a call the compiler can't follow"));
        };
        let name = match &key.member {
            crate::script::MemberRef::Fn(n) => n.clone(),
            _ => String::new(),
        };
        if let Some(f) = self
            .ck
            .fn_reads
            .get(&(decl.comp, name.clone()))
            .and_then(|r| r.impure.clone())
        {
            return Err(Blocked {
                span: at,
                why: Why::Impure {
                    func: name,
                    finding: f,
                },
            });
        }
        self.unit(key);
        let Some(f) = self.build_unit(key) else {
            return Err(Blocked::new(at, "a call the compiler can't follow"));
        };
        let mut out = BTreeSet::new();
        self.func_sources(&f, at, &mut out)?;
        Ok(std::rc::Rc::new(out))
    }

    /// Whether a value reads inventories (it is checked after inventory changes).
    pub fn reads_items(&mut self, v: &ValFn) -> bool {
        self.value_sources(
            v,
            Span {
                file: crate::syntax::source::FileId(0),
                start: 0,
                end: 0,
            },
        )
        .is_ok_and(|s| s.contains(&Source::Items))
    }

    /// The leading conjuncts of a value (`a && b && ...`) that read only scores: a polled check
    /// runs only while they hold (`execute if <guard> run ...`), which costs one condition
    /// instead of the whole check while, say, a quest step isn't active.
    pub fn poll_guard(&self, v: &ValFn) -> Option<String> {
        let f = &v.func;
        let ops = &f.blocks[f.entry].ops;
        let top = match &f.blocks[f.entry].end {
            Some(End::Return(Some(a))) => *a,
            Some(End::Branch(c, ..)) => *c,
            _ => return None,
        };
        let mut ls = Vec::new();
        leaves(ops, top, &mut ls);
        let mut parts = Vec::new();
        for l in ls {
            match scores(ops, l) {
                Some(s) => parts.push(s),
                None => break,
            }
        }
        (!parts.is_empty()).then(|| parts.join(" "))
    }
}

/// The op that writes `r` in `ops`.
fn def_of(ops: &[(Op, Span)], r: super::Reg) -> Option<&Op> {
    ops.iter()
        .find(|(op, _)| Func::def(op) == Some(r))
        .map(|(o, _)| o)
}

/// The operands of a value's `&&`s, left to right.
fn leaves(ops: &[(Op, Span)], a: Arg, out: &mut Vec<Arg>) {
    if let Arg::Reg(r) = a
        && let Some(Op::And(_, x, y)) = def_of(ops, r)
    {
        leaves(ops, *x, out);
        leaves(ops, *y, out);
    } else {
        out.push(a);
    }
}

/// A condition on scores only, as `execute` subcommands.
fn scores(ops: &[(Op, Span)], a: Arg) -> Option<String> {
    let Arg::Reg(r) = a else {
        return None;
    };
    let load = |x: super::Reg| match def_of(ops, x) {
        Some(Op::Load(_, h)) => Some(h.clone()),
        _ => None,
    };
    match def_of(ops, r)? {
        Op::Load(_, h) => Some(cmd::matches(&h.name, &h.obj, "1")),
        Op::Not(_, Arg::Reg(x)) => load(*x).map(|h| cmd::not_matches(&h.name, &h.obj, "1")),
        Op::Cmp(_, c, Arg::Reg(x), Arg::Const(k)) => {
            let h = load(*x)?;
            let range = match c {
                Cmp::Eq | Cmp::Ne => Some(k.to_string()),
                Cmp::Lt => k.checked_sub(1).map(|v| format!("..{v}")),
                Cmp::Le => Some(format!("..{k}")),
                Cmp::Gt => k.checked_add(1).map(|v| format!("{v}..")),
                Cmp::Ge => Some(format!("{k}..")),
            }?;
            Some(if *c == Cmp::Ne {
                cmd::not_matches(&h.name, &h.obj, &range)
            } else {
                cmd::matches(&h.name, &h.obj, &range)
            })
        }
        _ => None,
    }
}

/// `dst = 1 if cond holds, else 0` (a chain of tests can't be stored directly: a failing first
/// one would store nothing at all).
pub fn store_cond(f: &mut Function, d: &Holder, cond: &str) {
    let single = cond.matches(" if ").count() == 0
        && cond.matches(" unless ").count() == 0
        && super::expr::plain_test(cond);
    if single {
        f.cmd(cmd::store_success(&d.name, &d.obj, cond));
    } else {
        f.cmd(cmd::score_set(&d.name, &d.obj, 0));
        f.cmd(format!(
            "execute {cond} run {}",
            cmd::score_set(&d.name, &d.obj, 1)
        ));
    }
}
