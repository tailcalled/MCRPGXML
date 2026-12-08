//! Statements: one unit (a function of one component instance) becomes a [`Func`].
//!
//! - `if`, `while`, `for` become blocks and branches; conditions after the first are computed only
//!   when the earlier ones failed, as in the source. A `for` over elements known when compiled is
//!   unrolled.
//! - A function that can wait ([`crate::script::calls`]) runs each call on a frame of its own
//!   ([`crate::script::frames`]); a wait ends a block with [`End::Wait`] and the block it goes on
//!   at: `wait`, `wait if`, `wait until` (checked at once, then every tick), a dialogue line (its
//!   reading time), a call of a function that waits, `parallel`, `choose`.
//! - `fork`, `emit` and the events start calls ([`Op::Start`]) that run at once, up to their first
//!   wait; the call that started them goes on after.
//! - A statement the runtime can't do yet is a warning, and left out: what was built for it is
//!   taken back.

use super::expr::{V, opt_parts};
use super::text::Piece;
use super::{Arg, Cmp, End, Fb, Func, Local, Num, Op, Picked, Wake};
use crate::check::NameRef;
use crate::check::types::{FnRef, Ty};
use crate::expand::Value;
use crate::script::entities::EntRef;
use crate::script::{Compiler, Slot, UnitKey, Unsup};
use crate::syntax::ast::{self, AssignOp, Block, Expr, ExprKind, Speaker, Stmt, StmtKind};
use crate::syntax::diag::Diagnostic;
use crate::version::commands::{self as cmd, TextPart};

/// Players within this many blocks of a speaker read their lines.
pub const SPEECH_RADIUS: u32 = 32;

/// How long a dialogue line waits, in ticks: half a second plus 4/5 of a tick per character (25
/// characters a second), at most eight seconds. A 100-character line waits 4.5 s.
pub fn read_ticks(chars: usize) -> u32 {
    let chars = u32::try_from(chars).unwrap_or(u32::MAX);
    (10u32.saturating_add(chars.saturating_mul(4) / 5)).min(160)
}

type R = Result<(), Unsup>;

impl<'a> Compiler<'a> {
    /// Builds a unit's function (once).
    pub fn build_unit(&mut self, key: &UnitKey) -> Option<std::rc::Rc<Func>> {
        if let Some(f) = self.funcs.get(key) {
            return Some(f.clone());
        }
        let unit = self.units.get(key).cloned()?;
        let decl = self.decl(&key.inst, &key.member)?;
        let what = format!("{} of <{}>", unit.what, key.inst);
        let mut func = Func::new(&unit.path, &what, unit.is_async, unit.ret);
        if !key.elems.is_empty() {
            let e: Vec<String> = key.elems.iter().map(|p| p.to_string()).collect();
            func.what = format!("{what} with element(s): {}", e.join(", "));
        }
        let mut b = Fb::new(func, &key.inst, decl.file, Some(key.clone()), decl.span);
        b.scope = self.param_scope(key, &decl);
        let mut elems = key.elems.iter();
        for (name, slot) in &unit.params {
            match slot {
                Slot::Var(h, n) => {
                    b.lets.insert(name.clone(), 1);
                    let r = b.fixed_reg(h.clone(), *n, false);
                    b.scope.push((name.clone(), Local::Var(r)));
                }
                Slot::OptVar(h, set, n) => {
                    b.lets.insert(name.clone(), 1);
                    let r = b.fixed_reg(h.clone(), *n, false);
                    let s = b.fixed_reg(set.clone(), Num::Bool, false);
                    b.scope.push((name.clone(), Local::Opt(r, s)));
                }
                Slot::Ent(h) => {
                    b.fixed_reg(h.clone(), Num::Int, true);
                    if let Some(e) = elems.next() {
                        b.scope
                            .push((name.clone(), Local::Ent(e.clone(), h.clone())));
                    }
                }
                Slot::AnyEnt(h) => {
                    b.fixed_reg(h.clone(), Num::Int, true);
                    b.scope.push((name.clone(), Local::AnyEnt(h.clone())));
                }
                Slot::Elem => {
                    elems.next();
                }
                Slot::Player => b.scope.push((name.clone(), Local::Player)),
                Slot::Other(_) => {}
            }
        }
        // A `restarting` function that never waits keeps its call's number (`#<fn>.#me`) over
        // whatever it runs ([`super::policy`]).
        if unit.declared == Some(ast::Policy::Restarting) && !unit.is_async {
            b.fixed_reg(self.names.var(&unit.path, "#me"), Num::Int, true);
        }
        let mut reached = vec![true];
        self.stmts(&mut b, &decl.body.stmts, &mut reached);
        b.end(End::Return(None));
        let f = std::rc::Rc::new(b.finish());
        self.funcs.insert(key.clone(), f.clone());
        Some(f)
    }

    /// A list of statements in its own scope.
    pub(super) fn stmts(&mut self, b: &mut Fb, stmts: &[Stmt], reached: &mut Vec<bool>) {
        let mark = b.scope.len();
        for s in stmts {
            // After a `return` (or an `if` all of whose branches return) nothing runs: the rest
            // isn't compiled.
            if !self.reached(b) {
                break;
            }
            let m = b.mark();
            b.at = s.span;
            if !matches!(s.kind, StmtKind::Error) {
                let src = self.src(s.span);
                let first = src.lines().next().unwrap_or("").trim();
                let mut shown: String = first.chars().take(80).collect();
                if first.chars().count() > 80 || src.lines().nth(1).is_some() {
                    shown.push_str(" ...");
                }
                b.op(Op::Comment(format!("{shown}  ({})", self.loc(s.span))));
            }
            let m2 = b.mark();
            if let Err(u) = self.stmt(b, s, reached) {
                b.rollback(m2);
                let _ = m;
                b.op(Op::Comment(format!(
                    "(left out: {} isn't supported at runtime yet)",
                    u.what
                )));
                self.unsupported(&u);
            }
        }
        b.scope.truncate(mark);
        let _ = reached;
    }

    /// Whether the block being built can be reached (something jumps to it).
    fn reached(&self, b: &Fb) -> bool {
        b.f.reachable()[b.cur]
    }

    fn stmt(&mut self, b: &mut Fb, s: &Stmt, reached: &mut Vec<bool>) -> R {
        match &s.kind {
            StmtKind::Let { name, ty, value } => self.let_(b, &name.name, ty.as_ref(), value),
            StmtKind::Assign { target, op, value } => self.assign(b, target, *op, value),
            StmtKind::Expr(e) => self.call_stmt(b, e),
            StmtKind::If {
                branches,
                else_body,
            } => self.if_(b, branches, else_body.as_ref(), reached),
            StmtKind::While { cond, body } => self.while_(b, cond, body, reached),
            StmtKind::For {
                var, iter, body, ..
            } => self.for_(b, &var.name, iter, body, reached),
            // It would only end the branch, not the function.
            StmtKind::Return(_) if b.par_mark.is_some() => {
                Err(Unsup::new(s.span, "`return` inside `parallel`"))
            }
            StmtKind::Return(v) => self.ret(b, v.as_ref()),
            StmtKind::Wait(d) => self.wait(b, d),
            StmtKind::WaitUntil(c) => self.wait_until(b, c),
            StmtKind::Say { speaker, line } => self.say(b, s, speaker, line),
            StmtKind::Emit { event, args } => self.emit(b, s, &event.name, args.as_deref()),
            StmtKind::Fork(e) => self.fork(b, e),
            StmtKind::Choose(opts) => self.choose(b, s, opts, reached),
            StmtKind::Parallel(x) => self.parallel(b, x, reached),
            StmtKind::Cutscene(_) => Err(Unsup::new(s.span, "`cutscene`")),
            StmtKind::Error => Ok(()),
        }
    }

    fn let_(&mut self, b: &mut Fb, name: &str, ty: Option<&ast::Type>, value: &Expr) -> R {
        let v = self.lower(b, value)?;
        // A number that may be none: its value and whether it is set. The type decides, not this
        // value: `let x: int? = 5;` may be assigned `none` later.
        if let Some(num) = self.opt_num(b.file, ty, value)
            && let Some((p, x, n)) = opt_parts(&v)
        {
            let x = b.coerce(x, n, num);
            let r = b.local_reg(name, num);
            let set_name = format!("{}.set", crate::script::names::segment(name));
            let _ = set_name;
            let s = {
                let n = match &b.f.regs[r].kind {
                    super::RegKind::Local(n) => format!("{n}.set"),
                    _ => format!("{name}.set"),
                };
                b.f.regs.push(super::RegInfo {
                    num: Num::Bool,
                    kind: super::RegKind::Local(n),
                });
                b.f.regs.len() - 1
            };
            // Both are computed before either is written.
            b.op(Op::Set(r, x));
            b.op(Op::Set(s, p));
            b.scope.push((name.to_string(), Local::Opt(r, s)));
            return Ok(());
        }
        match v {
            V::Num(a, n) | V::Opt(_, a, n) => {
                let n = match ty.map(|t| self.ty(b.file, t)) {
                    Some(t) => Self::num_of(&t).unwrap_or(n),
                    None => n,
                };
                let a = b.coerce(a, b.num_of(a, n), n);
                let r = b.local_reg(name, n);
                b.op(Op::Set(r, a));
                b.scope.push((name.to_string(), Local::Var(r)));
            }
            // `let s: text? = none;`: never there.
            V::Const(Value::None) => {
                b.scope.push((name.to_string(), Local::Const(Value::None)));
            }
            V::Elem(p) => b.scope.push((name.to_string(), Local::Elem(p))),
            // `let o = vec(0.0, 2.0, 0.0);`: known when the map is compiled.
            V::Const(v @ Value::Native { .. }) => {
                b.scope.push((name.to_string(), Local::Const(v)));
            }
            // `let p = party.random();`: chosen once; tagged if it is used more than once.
            V::Picked(pk) => {
                let local = match pk {
                    Picked::Random if self.used_again(b, name, value) => {
                        let var = b.local_name(name);
                        let tag =
                            format!("{}.r.{}.{var}", self.names.ns, b.f.path.replace('/', "."),);
                        b.op(Op::Run(
                            vec![
                                vec![super::Part::Lit(cmd::tag_remove(cmd::ALL_PLAYERS, &tag))],
                                vec![super::Part::Lit(cmd::tag_add(cmd::RANDOM_PLAYER, &tag))],
                            ],
                            false,
                        ));
                        Picked::Tag(tag)
                    }
                    pk => pk,
                };
                b.scope.push((name.to_string(), Local::Picked(local)));
            }
            V::Text(pieces) if Piece::plain(&pieces).is_some() => {
                let t = Piece::plain(&pieces).unwrap_or_default();
                b.scope.push((name.to_string(), Local::Text(t)));
            }
            _ => {
                return Err(Unsup::new(value.span, "a local holding this kind of value"));
            }
        }
        Ok(())
    }

    /// Whether the local `name` (bound to `value`) may be used more than once after it: the word
    /// occurs more than once in the rest of the function's source. Over-counting (a comment, a
    /// string) only makes a `let` of `party.random()` tag its player.
    fn used_again(&self, b: &Fb, name: &str, value: &Expr) -> bool {
        let Some(decl) = b.unit.as_ref().and_then(|k| self.decl(&k.inst, &k.member)) else {
            return true;
        };
        let body = decl.body.span;
        let src = self.src(crate::syntax::source::Span {
            file: body.file,
            start: value.span.end,
            end: body.end,
        });
        let word = |c: char| c.is_ascii_alphanumeric() || c == '_';
        let mut n = 0;
        for (i, _) in src.match_indices(name) {
            let before = src[..i].chars().next_back();
            let after = src[i + name.len()..].chars().next();
            if !before.is_some_and(word) && !after.is_some_and(word) {
                n += 1;
            }
        }
        n > 1
    }

    fn assign(&mut self, b: &mut Fb, target: &Expr, op: AssignOp, value: &Expr) -> R {
        let not = || {
            Unsup::new(
                target.span,
                format!("assigning to `{}`", self.src(target.span)),
            )
        };
        // What is written: a state (or a block's own state), or a local.
        enum To {
            Cell(crate::script::names::Holder, Num),
            Var(super::Reg),
            Opt(super::Reg, super::Reg),
        }
        let to = 'to: {
            // A block's own state (`valve.powered = false;`).
            if let ExprKind::Member(base, m) = &target.kind
                && let Some(NameRef::Native(full)) = self.ck.table(b.file).names.get(&target.id)
                && crate::check::fields::is_block_field(full)
            {
                let p = self.elem_of(&b.lx(), base)?;
                let h = self.block_field_score(&p, &m.name, target.span)?;
                break 'to To::Cell(h, Num::Bool);
            }
            let ExprKind::Name(n) = &target.kind else {
                return Err(not());
            };
            match self.ck.table(b.file).names.get(&target.id) {
                Some(NameRef::State(c, s)) => {
                    let (h, n) = self.state_holder(&b.inst, *c, s, target.span)?;
                    To::Cell(h, n)
                }
                Some(NameRef::Local) => match b.scope.iter().rposition(|(x, _)| x == &n.name) {
                    // A `parallel` branch has its own copy of the function's variables, so a
                    // change would be lost when it ends.
                    Some(i) if b.par_mark.is_some_and(|m| i < m) => {
                        return Err(Unsup::new(
                            target.span,
                            format!(
                                "changing `{}` inside `parallel` (it was declared outside it)",
                                n.name
                            ),
                        ));
                    }
                    Some(i) => match &b.scope[i].1 {
                        Local::Var(r) => To::Var(*r),
                        Local::Opt(r, s) => To::Opt(*r, *s),
                        _ => return Err(not()),
                    },
                    None => return Err(not()),
                },
                _ => return Err(not()),
            }
        };
        if let To::Opt(r, s) = to {
            // The checker allows only `=` on an optional.
            let v = self.lower(b, value)?;
            let (true, Some((p, x, n))) = (op == AssignOp::Set, opt_parts(&v)) else {
                return Err(Unsup::new(
                    value.span,
                    "this value for a number that may be none",
                ));
            };
            let num = b.f.regs[r].num;
            let x = b.coerce(x, n, num);
            // Both are computed before either is written: `x = y ?? x` reads what it writes.
            if p != Arg::Const(0) {
                b.op(Op::Set(r, x));
            }
            b.op(Op::Set(s, p));
            return Ok(());
        }
        // `x += v` is exactly `x = x + v`: `x` is read first.
        let num = match &to {
            To::Cell(_, n) => *n,
            To::Var(r) => b.f.regs[*r].num,
            To::Opt(..) => unreachable!(),
        };
        let old = match (&to, op) {
            (_, AssignOp::Set) => None,
            (To::Cell(h, n), _) => {
                let h = h.clone();
                Some(b.emit(*n, |r| Op::Load(r, h)))
            }
            (To::Var(r), _) => Some(Arg::Reg(*r)),
            (To::Opt(..), _) => unreachable!(),
        };
        let (v, vn) = self.num(b, value)?;
        let v = match old {
            None => b.coerce(v, vn, num),
            Some(o) => {
                let bop = if op == AssignOp::Add {
                    ast::BinOp::Add
                } else {
                    ast::BinOp::Sub
                };
                // A local's old value must be read before the value is computed: copy it if the
                // value could change it (it can't: only this function writes its locals, and a
                // call has scores of its own).
                let (x, xn) = b
                    .binary(bop, (o, num), (v, vn))
                    .map_err(|m| Unsup::new(value.span, m))?;
                b.coerce(x, xn, num)
            }
        };
        match to {
            To::Cell(h, _) => b.op(Op::Store(h, v)),
            To::Var(r) => {
                // Computed straight into the local when its last op made the value.
                if let Arg::Reg(t) = v
                    && retarget(b, t, r)
                {
                    return Ok(());
                }
                b.op(Op::Set(r, v));
            }
            To::Opt(..) => unreachable!(),
        }
        Ok(())
    }

    fn ret(&mut self, b: &mut Fb, v: Option<&Expr>) -> R {
        let mut out = None;
        if let Some(e) = v {
            let (a, n) = self.num(b, e)?;
            if let Some(num) = b.f.ret {
                out = Some(b.coerce(a, n, num));
            }
        }
        b.end(End::Return(out));
        Ok(())
    }

    // --- calls ----------------------------------------------------------------------------------

    /// A call statement.
    fn call_stmt(&mut self, b: &mut Fb, e: &Expr) -> R {
        if self.ck.table(b.file).guarded.contains(&e.id) {
            // `by?.effect(...)`, `heal(by?, 4)`: the call runs only when what it tests is there
            // (docs/SCRIPT.md, "Optional values"), like an `if` around it.
            let present = self.presence(b, e)?;
            match present {
                Arg::Const(0) => {
                    b.op(Op::Comment(
                        "(skipped: what it needs is never there)".into(),
                    ));
                    return Ok(());
                }
                Arg::Const(_) => return self.call_inner(b, e),
                p => {
                    let (call, after) = (b.new_block(), b.new_block());
                    b.end_to(End::Branch(p, call, after), call);
                    self.call_inner(b, e)?;
                    b.jump_to(after);
                    return Ok(());
                }
            }
        }
        self.call_inner(b, e)
    }

    fn call_inner(&mut self, b: &mut Fb, e: &Expr) -> R {
        let ExprKind::Call(callee, args) = &e.kind else {
            // A bare value: computed for its effects.
            self.lower(b, e)?;
            return Ok(());
        };
        let Some(info) = self.ck.table(b.file).calls.get(&e.id).cloned() else {
            // The checker couldn't resolve it (a member of a placeholder): never drop it silently.
            return Err(Unsup::new(
                callee.span,
                format!("`{}`", self.src(callee.span)),
            ));
        };
        match &info.target {
            FnRef::User(..) => {
                let (key, written) = self.user_call_key(&b.lx(), callee, args, &info)?;
                let unit = self
                    .unit(&key)
                    .ok_or_else(|| Unsup::new(e.span, "this call"))?;
                let a = self.bind_args(b, &key, &written, e.span)?;
                if !unit.is_async {
                    b.op(Op::Call {
                        key,
                        func: unit.id.clone(),
                        args: a,
                        ret: None,
                    });
                    return Ok(());
                }
                if !b.f.waits {
                    // The analysis didn't see this call wait (it couldn't resolve it); never
                    // compile a wait into a function that isn't split for it.
                    return Err(Unsup::new(
                        e.span,
                        "calling a function that waits from here",
                    ));
                }
                // The callee runs on a frame of its own, and the rest of this function goes on
                // when it ends.
                let args = self.pass_args(&unit, &a);
                let next = b.new_block();
                b.end_to(End::Wait(Wake::Call { key, args }, next), next);
                Ok(())
            }
            FnRef::Native(id) => {
                let name = self.ck.env.native_fns[id.0 as usize].name.clone();
                self.native_stmt(b, &name, e, callee, args, &info)
            }
            FnRef::Unknown => Err(Unsup::new(e.span, "a placeholder's function")),
        }
    }

    /// `fork f(args);`: start it without waiting.
    fn fork(&mut self, b: &mut Fb, e: &Expr) -> R {
        let ExprKind::Call(callee, args) = &e.kind else {
            return Err(Unsup::new(e.span, "`fork` of something other than a call"));
        };
        let info = self
            .ck
            .table(b.file)
            .calls
            .get(&e.id)
            .cloned()
            .ok_or_else(|| Unsup::new(e.span, "this call"))?;
        let (key, written) = self.user_call_key(&b.lx(), callee, args, &info)?;
        let a = self.bind_args(b, &key, &written, e.span)?;
        self.start_op(b, key, a);
        Ok(())
    }

    /// A start of `key` with these arguments (set in its params, or in its `.arg` scores for a
    /// function that waits).
    pub fn start_op(
        &mut self,
        b: &mut Fb,
        key: UnitKey,
        args: Vec<(crate::script::names::Holder, Arg)>,
    ) {
        let Some(unit) = self.unit(&key) else {
            return;
        };
        let args = self.pass_args(&unit, &args);
        b.op(Op::Start {
            key,
            func: unit.id.clone(),
            args,
            waits: unit.is_async,
        });
    }

    /// `emit name(args);`: every handler the event reaches, started without waiting. The values
    /// are computed once, before any handler runs.
    fn emit(&mut self, b: &mut Fb, s: &Stmt, event: &str, args: Option<&[ast::Arg]>) -> R {
        let mut vals = Vec::new();
        for a in args.unwrap_or(&[]) {
            vals.push(self.num(b, &a.value)?);
        }
        let receivers = self.receivers(&b.inst, event);
        if receivers.is_empty() {
            b.op(Op::Comment(format!("(nothing handles `{event}` here)")));
            return Ok(());
        }
        for r in receivers {
            let (key, args) = self.receiver_args(b, &r, &vals, s.span)?;
            self.start_op(b, key, args);
        }
        Ok(())
    }

    // --- control flow ---------------------------------------------------------------------------

    fn if_(
        &mut self,
        b: &mut Fb,
        branches: &[(Expr, Block)],
        else_body: Option<&Block>,
        reached: &mut Vec<bool>,
    ) -> R {
        let join = b.new_block();
        let mut otherwise = else_body;
        for (c, body) in branches {
            let c = self.cond(b, c)?;
            match c {
                Arg::Const(0) => continue,
                Arg::Const(_) => {
                    otherwise = Some(body);
                    break;
                }
                c => {
                    let (tb, nb) = (b.new_block(), b.new_block());
                    b.end_to(End::Branch(c, tb, nb), tb);
                    self.stmts(b, &body.stmts, reached);
                    b.end_to(End::Jump(join), nb);
                }
            }
        }
        if let Some(x) = otherwise {
            self.stmts(b, &x.stmts, reached);
        }
        b.jump_to(join);
        Ok(())
    }

    fn while_(&mut self, b: &mut Fb, cond: &Expr, body: &Block, reached: &mut Vec<bool>) -> R {
        let head = b.new_block();
        b.jump_to(head);
        let c = self.cond(b, cond)?;
        let (body_b, exit) = (b.new_block(), b.new_block());
        match c {
            Arg::Const(0) => {
                b.jump_to(exit);
                return Ok(());
            }
            Arg::Const(_) => b.jump_to(body_b),
            c => b.end_to(End::Branch(c, body_b, exit), body_b),
        }
        self.stmts(b, &body.stmts, reached);
        b.end_to(End::Jump(head), exit);
        Ok(())
    }

    fn for_(
        &mut self,
        b: &mut Fb,
        var: &str,
        iter: &Expr,
        body: &Block,
        reached: &mut Vec<bool>,
    ) -> R {
        // Every record of a type (`for q in quest.all`), or the elements placed in an element
        // (`for s in steps.children`): known when compiled, so the loop is unrolled.
        if let Some(records) = self.elements_of(&b.lx(), iter) {
            for p in records {
                b.op(Op::Comment(format!(
                    "`for {var} in {}` at {p}.",
                    self.src(iter.span)
                )));
                b.scope.push((var.to_string(), Local::Elem(p)));
                self.stmts(b, &body.stmts, reached);
                b.scope.pop();
            }
            return Ok(());
        }
        let ExprKind::Range { lo, hi, inclusive } = &iter.kind else {
            // A markup param (`for s in children` in a function that runs in the game).
            if let Some(NameRef::Param(c, p)) = self.ck.table(b.file).names.get(&iter.id)
                && let Some(Ty::List(t)) = self.ck.env.comp(*c).param(p).map(|p| &p.ty)
                && crate::check::types::refs_of(t) == Some(false)
            {
                self.diags.push(
                    Diagnostic::error(
                        iter.span,
                        format!("`{p}` is markup to place, but this function runs in the game, where it works on elements in the world"),
                    )
                    .note(format!("put a `ref` on the element it is placed into and loop over that element's children: `<group ref=\"items\">{{{p}}}</group>`, then `for x in items.children`")),
                );
                return Ok(());
            }
            return Err(Unsup::new(iter.span, "a `for` loop over a list"));
        };
        // The bounds are computed once, the low one first.
        let (l, ln) = self.num(b, lo)?;
        let (h, hn) = self.num(b, hi)?;
        let (l, h) = (b.coerce(l, ln, Num::Int), b.coerce(h, hn, Num::Int));
        let v = b.local_reg(var, Num::Int);
        let end_name = match &b.f.regs[v].kind {
            super::RegKind::Local(n) => format!("{n}.end"),
            _ => format!("{var}.end"),
        };
        b.f.regs.push(super::RegInfo {
            num: Num::Int,
            kind: super::RegKind::Local(end_name),
        });
        let end = b.f.regs.len() - 1;
        b.op(Op::Set(v, l));
        b.op(Op::Set(end, h));
        let head = b.new_block();
        b.jump_to(head);
        let c = b.cmp(
            if *inclusive { Cmp::Le } else { Cmp::Lt },
            Arg::Reg(v),
            Arg::Reg(end),
        );
        let (body_b, exit) = (b.new_block(), b.new_block());
        b.end_to(End::Branch(c, body_b, exit), body_b);
        b.scope.push((var.to_string(), Local::Var(v)));
        self.stmts(b, &body.stmts, reached);
        b.scope.pop();
        b.op(Op::Math(v, super::Arith::Add, Arg::Reg(v), Arg::Const(1)));
        b.end_to(End::Jump(head), exit);
        Ok(())
    }

    // --- waiting --------------------------------------------------------------------------------

    fn need_wait(&self, b: &Fb, span: crate::syntax::source::Span, what: &str) -> R {
        if b.f.waits {
            Ok(())
        } else {
            Err(Unsup::new(span, format!("{what} here")))
        }
    }

    /// A duration known when compiled, in ticks.
    fn ticks(&mut self, b: &mut Fb, d: &Expr) -> Result<i64, Unsup> {
        match self.lower(b, d)? {
            V::Const(Value::Duration(t)) => Ok(t),
            _ => Err(Unsup::new(d.span, "a duration computed at runtime")),
        }
    }

    fn sleep(b: &mut Fb, ticks: Arg) {
        let next = b.new_block();
        b.end_to(End::Wait(Wake::Ticks(ticks), next), next);
    }

    fn wait(&mut self, b: &mut Fb, d: &Expr) -> R {
        if let ExprKind::If(..) = &d.kind {
            let m = b.mark();
            if self.ticks(b, d).is_err() {
                b.rollback(m);
                return self.wait_if(b, d);
            }
            b.rollback(m);
        }
        let t = self.ticks(b, d)?;
        if t <= 0 {
            return Ok(());
        }
        self.need_wait(b, d.span, "`wait`")?;
        Self::sleep(b, Arg::Const(i32::try_from(t).unwrap_or(i32::MAX)));
        Ok(())
    }

    /// `wait if c { 8s } else { 15s };`: the duration chosen at runtime among durations known
    /// when compiled; each condition computed only when the ones before it failed.
    fn wait_if(&mut self, b: &mut Fb, d: &Expr) -> R {
        self.need_wait(b, d.span, "`wait`")?;
        let t = b.reg(Num::Int);
        let join = b.new_block();
        let mut cur = d;
        loop {
            match &cur.kind {
                ExprKind::If(c, x, y) => {
                    let c = self.cond(b, c)?;
                    let tx = i32::try_from(self.ticks(b, x)?.max(1)).unwrap_or(i32::MAX);
                    let (tb, nb) = (b.new_block(), b.new_block());
                    b.end_to(End::Branch(c, tb, nb), tb);
                    b.op(Op::Set(t, Arg::Const(tx)));
                    b.end_to(End::Jump(join), nb);
                    cur = y;
                }
                ExprKind::Paren(x) => cur = x,
                _ => {
                    let tx = i32::try_from(self.ticks(b, cur)?.max(1)).unwrap_or(i32::MAX);
                    b.op(Op::Set(t, Arg::Const(tx)));
                    b.jump_to(join);
                    break;
                }
            }
        }
        Self::sleep(b, Arg::Reg(t));
        Ok(())
    }

    /// `wait until c;`: checked at once; if it doesn't hold, the call checks again every tick
    /// on its frame (keeping what it saved) until it does.
    fn wait_until(&mut self, b: &mut Fb, c: &Expr) -> R {
        let m = b.mark();
        let first = self.cond(b, c)?;
        if first == Arg::Const(1) {
            return Ok(());
        }
        b.rollback(m);
        self.need_wait(b, c.span, "`wait until`")?;
        let first = self.cond(b, c)?;
        let (wait, poll, after) = (b.new_block(), b.new_block(), b.new_block());
        b.end_to(End::Branch(first, after, wait), wait);
        b.end_to(End::Wait(Wake::Ticks(Arg::Const(1)), poll), poll);
        b.op(Op::Comment(format!(
            "`wait until {}`, checked every tick.",
            self.src(c.span)
        )));
        let again = self.cond(b, c)?;
        let retry = b.new_block();
        b.end_to(End::Branch(again, after, retry), retry);
        b.end_to(End::Wait(Wake::Retry, poll), after);
        Ok(())
    }

    /// `parallel { a; b; }`: each statement runs on a frame of its own, with a copy of the
    /// function's variables; the function goes on once every branch has ended. When nothing in
    /// it waits (the function can't), running them one after another is the same thing.
    fn parallel(&mut self, b: &mut Fb, x: &Block, reached: &mut Vec<bool>) -> R {
        if !b.f.waits || x.stmts.is_empty() {
            self.stmts(b, &x.stmts, reached);
            return Ok(());
        }
        let next = b.new_block();
        let from = b.cur;
        let outer = b.par_mark.replace(b.scope.len());
        let branches: Vec<_> = x.stmts.iter().map(|_| b.new_block()).collect();
        b.f.blocks[from].end = Some(End::Wait(Wake::Parallel(branches.clone()), next));
        for (s, bb) in x.stmts.iter().zip(&branches) {
            b.cur = *bb;
            b.op(Op::Comment(format!(
                "a branch of a `parallel` ({}), on a frame of its own.",
                self.loc(s.span)
            )));
            self.stmts(b, std::slice::from_ref(s), reached);
            b.end(End::Return(None));
        }
        b.par_mark = outer;
        b.cur = next;
        Ok(())
    }

    /// `speaker: "line";`: the line in chat to everyone near the speaker, then a pause to read.
    fn say(&mut self, b: &mut Fb, s: &Stmt, speaker: &Speaker, line: &Expr) -> R {
        let (name, at) = match speaker {
            Speaker::Ref(id) => {
                // A local, else a param of the component, else a ref (as the checker looks).
                let p = match b.scope.iter().rev().find(|(n, _)| n == &id.name) {
                    Some((_, Local::Elem(p) | Local::Ent(p, _))) => Some(p.clone()),
                    Some(_) => None,
                    None => self
                        .param_elem(&b.inst, &id.name)
                        .or_else(|| self.tree.ref_node(&b.inst, &id.name)),
                }
                .ok_or_else(|| Unsup::new(id.span, format!("the speaker `{}`", id.name)))?;
                (self.speaker_name(&p, &id.name), p)
            }
            Speaker::Id(id) => {
                let p = self
                    .tree
                    .id(&id.name)
                    .ok_or_else(|| Unsup::new(id.span, format!("the speaker `#{}`", id.name)))?;
                (self.speaker_name(&p, &id.name), p)
            }
            Speaker::Name(sl) => {
                let n = sl
                    .as_plain()
                    .ok_or_else(|| Unsup::new(sl.span, "a speaker name with `{...}` in it"))?;
                (n, b.inst.clone())
            }
        };
        self.need_wait(b, s.span, "a dialogue line")?;
        let pieces = self.text(b, line)?;
        if !super::text::fits(&pieces) {
            return Err(Unsup::new(line.span, "text with this many runtime cases"));
        }
        b.last_line = Some((name.clone(), Piece::plain(&pieces)));
        // An entity speaks from where it is now; anything else from its place.
        let ent = match speaker {
            Speaker::Ref(id) => match b.scope.iter().rev().find(|(n, _)| n == &id.name) {
                Some((_, Local::Ent(p, h))) => Some(EntRef::Many(p.clone(), h.clone())),
                _ => self
                    .entity_of(&at)
                    .filter(|p| !self.is_template(p))
                    .map(EntRef::One),
            },
            Speaker::Id(_) => self
                .entity_of(&at)
                .filter(|p| !self.is_template(p))
                .map(EntRef::One),
            Speaker::Name(_) => None,
        };
        let template = match &ent {
            Some(r) => format!(
                "execute {} at @s run {}",
                self.ent_context(r),
                cmd::tellraw(&cmd::players_within(SPEECH_RADIUS), "\u{0}")
            ),
            None => cmd::tellraw(
                &cmd::players_near(self.tree.center(&at), SPEECH_RADIUS),
                "\u{0}",
            ),
        };
        let chars: usize = pieces
            .iter()
            .map(|p| match p {
                Piece::Lit(t) => t.chars().count(),
                _ => 3,
            })
            .sum();
        b.op(Op::Text {
            template,
            prefix: vec![TextPart::colored(&name, "gold"), TextPart::plain(": ")],
            pieces,
        });
        Self::sleep(b, Arg::Const(read_ticks(chars) as i32));
        Ok(())
    }

    /// What a speaker is called: its `name` attribute, else that of the entity it is a component
    /// around, else its ref, id or param.
    fn speaker_name(&self, p: &crate::expand::Path, fallback: &str) -> String {
        let name = |p: &crate::expand::Path| {
            let n = self.tree.node(p)?;
            match &n.attr("name")?.value {
                Value::Text(t) => Some(t.clone()),
                _ => None,
            }
        };
        match name(p).or_else(|| name(&self.entity_of(p)?)) {
            Some(t) => t,
            None => fallback.to_string(),
        }
    }

    /// The arguments of an event's handler: the firing element for an element param, then the
    /// event's values in order.
    pub fn receiver_args(
        &mut self,
        b: &mut Fb,
        r: &crate::script::events::Receiver,
        values: &[(Arg, Num)],
        span: crate::syntax::source::Span,
    ) -> Result<(UnitKey, Vec<(crate::script::names::Holder, Arg)>), Unsup> {
        let (key, slots) = self.receiver_slots(r, span)?;
        let mut vals = values.iter();
        let mut args = Vec::new();
        for (name, slot) in slots {
            match slot {
                Slot::Elem => {}
                Slot::Var(h, num) => match vals.next() {
                    Some((a, n)) => args.push((h, b.coerce(*a, *n, num))),
                    None => {
                        return Err(Unsup::new(
                            span,
                            format!("a handler param `{name}` the event doesn't send"),
                        ));
                    }
                },
                Slot::Ent(_) => {
                    return Err(Unsup::new(
                        span,
                        format!(
                            "a handler param `{name}` naming one of a spawner's mobs, outside that mob's own event"
                        ),
                    ));
                }
                Slot::AnyEnt(_) => {
                    return Err(Unsup::new(
                        span,
                        format!("a handler param `{name}` that is an entity, from `emit`"),
                    ));
                }
                Slot::Player => return Err(Unsup::new(span, "a handler param of type `Player`")),
                Slot::OptVar(..) => {
                    return Err(Unsup::new(
                        span,
                        format!("a handler param `{name}` that may be none"),
                    ));
                }
                Slot::Other(t) => {
                    return Err(Unsup::new(span, format!("a handler param of type `{t}`")));
                }
            }
        }
        Ok((key, args))
    }
}

/// Makes the last op of the block, which writes `t` (a temporary nothing else read), write `r`
/// instead: `x = a + b` computes into `x`.
fn retarget(b: &mut Fb, t: super::Reg, r: super::Reg) -> bool {
    if !matches!(b.f.regs[t].kind, super::RegKind::Temp) || b.f.regs[t].num != b.f.regs[r].num {
        return false;
    }
    let Some((op, _)) = b.f.blocks[b.cur].ops.last_mut() else {
        return false;
    };
    // The op may read `r` itself (`x = x + 1`): fine, it reads before it writes.
    match op {
        Op::Math(d, ..) | Op::Not(d, _) | Op::Cmp(d, ..) | Op::Load(d, _) | Op::Draw(d, ..) => {
            *d == t && {
                *d = r;
                true
            }
        }
        _ => false,
    }
}
