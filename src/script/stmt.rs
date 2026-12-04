//! Statements: one unit (a function of one component instance) becomes mcfunction, in
//! continuation-passing style.
//!
//! Every generated function ends in an explicit `return`, so `return run function X` always
//! returns X's result and ends the caller there. Control flow uses that:
//!
//! - `if c { A } else { B }; REST`: `REST` becomes a function `J` (unless it is empty); each
//!   branch is a function ending in a jump to `J`, run by `execute if <c> run return run
//!   function <branch>`; the `else` follows inline. Conditions after the first are only
//!   evaluated when the earlier ones failed.
//! - `while c { BODY }; REST`: a loop function testing `c`, running `BODY` (which jumps back to
//!   the loop) or else `REST`. `for i in a..b` is a `while` over a counter.
//! - A function that can wait runs each call on a *frame* of its own ([`super::frames`]). A
//!   piece that stops (`wait`, `wait until`, a dialogue line, a call of a function that
//!   waits, `parallel`) *yields*: it sets `#sys.status` (what it waits for), `#sys.pc` (the
//!   numbered resume point `REST` continues from) and returns; the frame runtime saves the
//!   call's variables on its frame and resumes it there later, as the player who started it.
//! - `wait d; REST`: yields for `d` ticks. `wait until c; REST`: checks `c` at once, then
//!   yields to a check that runs every tick. Dialogue lines wait for their read time.
//! - Calling a function that waits: yields, and the runtime starts the callee on a frame of
//!   its own whose caller is this one; this frame resumes at `REST` when the callee ends.
//! - `parallel { a; b; }`: each statement is a branch on a frame of its own (with a copy of
//!   the function's variables); the function resumes when every branch has ended.
//! - `fork` and `emit` start calls of functions that wait without waiting
//!   for them: the new frame first runs once the current piece has yielded (same tick).

use std::collections::BTreeMap;

use super::entities::{EntRef, Place};
use super::frames::{self, UnitFrame};
use super::ir::{self, Emitter, Ir, Num};
use super::lower::{Local, Lx, RVal, opt_parts};
use super::names::Names;
use super::particles::{self, Shape};
use super::text::{self, Piece};
use super::{Compiler, Decl, Slot, Unit, UnitKey, Unsup};
use crate::check::NameRef;
use crate::check::types::{FnRef, Ty};
use crate::datapack::{Function, ResourceId};
use crate::expand::Value;
use crate::syntax::ast::{self, AssignOp, Block, Expr, ExprKind, Speaker, Stmt, StmtKind};
use crate::syntax::diag::Diagnostic;
use crate::version::commands::{self as cmd, TextPart, TitleKind};
use crate::version::registries::RegistryKind;

/// Players within this many blocks of a speaker read their lines.
pub const SPEECH_RADIUS: u32 = 32;

/// How long a dialogue line waits, in ticks: half a second plus 4/5 of a tick per character
/// (25 characters a second), at most eight seconds. A 100-character line waits 4.5 s.
/// (Before the first play-test: 1 s plus a tick per character, at most 10 s.)
pub fn read_ticks(chars: usize) -> u32 {
    let chars = u32::try_from(chars).unwrap_or(u32::MAX);
    (10u32.saturating_add(chars.saturating_mul(4) / 5)).min(160)
}

/// Where a block goes when it falls off its end.
#[derive(Clone, PartialEq, Debug)]
pub enum Cont {
    /// The end of the function.
    Finish,
    /// Jump to this function.
    Jump(ResourceId),
}

/// The lowering context of a [`Gen`], borrowing only its fields (so `self.c` stays free).
macro_rules! lx {
    ($g:expr) => {
        Lx {
            inst: &$g.key.inst,
            file: $g.decl.file,
            scope: &$g.scope,
            unit: Some(&$g.key),
        }
    };
}

struct Gen<'g, 'a> {
    c: &'g mut Compiler<'a>,
    key: UnitKey,
    unit: Unit,
    decl: Decl<'a>,
    names: Names,
    scope: Vec<(String, Local)>,
    blocks: Vec<(ResourceId, Function)>,
    counters: BTreeMap<&'static str, usize>,
    /// How many names of each local are taken ([`Gen::local_name`]).
    lets: BTreeMap<String, usize>,
    /// Resume points, calls, `parallel`s and saved variables (units that wait).
    fr: UnitFrame,
    /// Inside a `parallel` branch: the scope length where the branch starts (locals below it
    /// belong to the function, and a branch only has a copy of them).
    par_mark: Option<usize>,
    /// The last dialogue line compiled (speaker, and its text if it is plain): a `choose`
    /// after it shows it as its dialog's title and body.
    last_line: Option<(String, Option<String>)>,
}

#[path = "choose.rs"]
mod choose;

#[path = "box_stmt.rs"]
mod box_stmt;

impl<'a> Compiler<'a> {
    /// Compiles one unit (and queues the units it calls).
    pub fn compile_unit(&mut self, key: &UnitKey) {
        let (Some(unit), Some(decl)) = (
            self.units.get(key).cloned(),
            self.decl(&key.inst, &key.member),
        ) else {
            return;
        };
        let mut scope = self.param_scope(key, &decl);
        let mut fr = UnitFrame::default();
        let mut elems = key.elems.iter();
        // A param's score has its name, so a local of that name is the second.
        let mut lets = BTreeMap::new();
        for (name, slot) in &unit.params {
            match slot {
                Slot::Var(h, n) => {
                    lets.insert(name.clone(), 1);
                    scope.push((name.clone(), Local::Var(h.clone(), *n)));
                    fr.regs.push(h.clone());
                }
                Slot::OptVar(h, set, n) => {
                    lets.insert(name.clone(), 1);
                    scope.push((name.clone(), Local::OptVar(h.clone(), set.clone(), *n)));
                    fr.regs.extend([h.clone(), set.clone()]);
                }
                Slot::Ent(h) => {
                    if let Some(e) = elems.next() {
                        scope.push((name.clone(), Local::Ent(e.clone(), h.clone())));
                    }
                    fr.regs.push(h.clone());
                }
                Slot::AnyEnt(h) => {
                    scope.push((name.clone(), Local::AnyEnt(h.clone())));
                    fr.regs.push(h.clone());
                }
                Slot::Elem => {
                    elems.next();
                }
                Slot::Player => scope.push((name.clone(), Local::Player)),
                Slot::Other(_) => {}
            }
        }
        let names = self.names.clone();
        // A function that waits: the body is the first piece of a call (resume point 1);
        // `unit.id` starts a call ([`super::frames`]).
        let body_id = if unit.is_async {
            let id = names.id(&format!("{}.begin", unit.path));
            fr.pcs.push((1, id.clone()));
            id
        } else {
            unit.id.clone()
        };
        let mut g = Gen {
            c: self,
            key: key.clone(),
            unit: unit.clone(),
            decl,
            names,
            scope,
            blocks: Vec::new(),
            counters: BTreeMap::new(),
            lets,
            fr,
            par_mark: None,
            last_line: None,
        };
        let mut f = Function::new();
        f.comment(&format!("{} of <{}>", unit.what, key.inst));
        if !key.elems.is_empty() {
            let e: Vec<String> = key.elems.iter().map(|p| p.to_string()).collect();
            f.comment(&format!("with element(s): {}", e.join(", ")));
        }
        if unit.is_async {
            f.comment("Can wait: the first piece of a call, run on its frame as the player who started it.");
        }
        g.block(&decl.body.stmts, &mut f, &Cont::Finish);
        let blocks = std::mem::take(&mut g.blocks);
        let fr = std::mem::take(&mut g.fr);
        if unit.is_async {
            let mut end = Function::new();
            end.comment(&format!("{}: the call ends.", unit.what));
            end.cmd(cmd::score_set(
                &self.names.sys("status").name,
                &self.names.var_obj,
                frames::FINISHED,
            ));
            end.cmd(cmd::return_value(1));
            let end_id = self.names.id(&format!("{}.end", unit.path));
            self.emit_fn(end_id, end);
        }
        self.emit_fn(body_id, f);
        for (id, b) in blocks {
            self.emit_fn(id, b);
        }
        if let Some(u) = self.units.get_mut(key) {
            u.frame = fr;
        }
    }
}

impl<'g, 'a> Gen<'g, 'a> {
    fn new_block(&mut self, kind: &'static str) -> ResourceId {
        let n = self.counters.entry(kind).or_insert(0);
        *n += 1;
        self.names.id(&format!("{}.{kind}{n}", self.unit.path))
    }

    /// A new resume point running `piece` (pc 1 is the body).
    fn new_pc(&mut self, piece: &ResourceId) -> i32 {
        let pc = self.fr.pcs.len() as i32 + 1;
        self.fr.pcs.push((pc, piece.clone()));
        pc
    }

    /// Ends this piece, telling the frame runtime what the call waits for: `status`, the
    /// resume point `pc` and (for a sleep) `ticks`.
    fn yield_(&self, f: &mut Function, status: i32, pc: Option<i32>, ticks: Option<u32>) {
        let obj = &self.names.var_obj;
        if let Some(pc) = pc {
            f.cmd(cmd::score_set(&self.names.sys("pc").name, obj, pc));
        }
        if let Some(t) = ticks {
            let t = i32::try_from(t).unwrap_or(i32::MAX);
            f.cmd(cmd::score_set(&self.names.sys("ticks").name, obj, t));
        }
        f.cmd(cmd::score_set(&self.names.sys("status").name, obj, status));
        f.cmd(cmd::return_value(1));
    }

    /// A function variable whose value must outlive a yield: saved on the frame.
    fn reg(&mut self, h: &super::Holder) {
        if self.unit.is_async && !self.fr.regs.contains(h) {
            self.fr.regs.push(h.clone());
        }
    }

    fn emitter(&self, uses_call: bool) -> Emitter<'_> {
        let mut e = Emitter::new(&self.names);
        if uses_call {
            e.scope = Some(self.unit.path.clone());
        }
        e
    }

    /// The function a continuation names.
    fn target(&self, k: &Cont) -> ResourceId {
        match k {
            Cont::Jump(id) => id.clone(),
            Cont::Finish => self.names.id(&format!("{}.end", self.unit.path)),
        }
    }

    /// Ends a block: jump to `k`, or finish the function.
    fn cont(&self, f: &mut Function, k: &Cont) {
        match k {
            Cont::Finish if !self.unit.is_async => {
                f.cmd(cmd::return_value(1));
            }
            k => {
                f.cmd(cmd::return_run(&cmd::call(&self.target(k).to_string())));
            }
        }
    }

    /// `REST` as a continuation: `k` itself when there is nothing left.
    fn rest_cont(&mut self, rest: &'a [Stmt], k: &Cont, why: &str) -> Cont {
        if rest.is_empty() {
            return k.clone();
        }
        let id = self.new_block("k");
        let mut f = Function::new();
        f.comment(&format!("{} continues here ({why}).", self.unit.what));
        self.block(rest, &mut f, k);
        self.blocks.push((id.clone(), f));
        Cont::Jump(id)
    }

    /// Leaves a statement out: a warning at the source, and a comment in the output.
    fn skip(&mut self, f: &mut Function, u: &Unsup) {
        f.comment(&format!(
            "(left out: {} isn't supported at runtime yet)",
            u.what
        ));
        self.c.unsupported(u);
    }

    /// A comment naming the statement: its first source line and location.
    fn note(&self, f: &mut Function, s: &Stmt) {
        let src = self.c.src(s.span);
        let first = src.lines().next().unwrap_or("").trim();
        let mut shown: String = first.chars().take(80).collect();
        if first.chars().count() > 80 || src.lines().nth(1).is_some() {
            shown.push_str(" ...");
        }
        f.comment(&format!("{shown}  ({})", self.c.loc(s.span)));
    }

    fn block(&mut self, stmts: &'a [Stmt], f: &mut Function, k: &Cont) {
        let mark = self.scope.len();
        self.block_inner(stmts, f, k);
        self.scope.truncate(mark);
    }

    fn block_inner(&mut self, stmts: &'a [Stmt], f: &mut Function, k: &Cont) {
        for (i, s) in stmts.iter().enumerate() {
            let rest = &stmts[i + 1..];
            if !matches!(s.kind, StmtKind::Error) {
                self.note(f, s);
            }
            match &s.kind {
                StmtKind::Let { name, ty, value } => {
                    self.let_(&name.name, ty.as_ref(), value, f);
                }
                StmtKind::Assign { target, op, value } => self.assign(target, *op, value, f),
                StmtKind::Expr(e) => {
                    if self.call_stmt(e, rest, f, k) {
                        return;
                    }
                }
                StmtKind::If {
                    branches,
                    else_body,
                } => {
                    if self.if_(branches, else_body.as_ref(), rest, f, k) {
                        return;
                    }
                }
                StmtKind::While { cond, body } => {
                    if self.while_(cond, body, rest, f, k) {
                        return;
                    }
                }
                StmtKind::For {
                    var, iter, body, ..
                } => {
                    if self.for_(&var.name, iter, body, rest, f, k) {
                        return;
                    }
                }
                // It would only end the branch, not the function.
                StmtKind::Return(_) if self.par_mark.is_some() => {
                    self.skip(f, &Unsup::new(s.span, "`return` inside `parallel`"));
                }
                StmtKind::Return(v) => {
                    self.ret(v.as_ref(), f);
                    return;
                }
                StmtKind::Wait(d) => {
                    if self.wait(d, rest, f, k) {
                        return;
                    }
                }
                StmtKind::WaitUntil(c) => {
                    if self.wait_until(c, rest, f, k) {
                        return;
                    }
                }
                StmtKind::Say { speaker, line } => {
                    if self.say(s, speaker, line, rest, f, k) {
                        return;
                    }
                }
                StmtKind::Emit { event, args } => self.emit(s, &event.name, args.as_deref(), f),
                StmtKind::Fork(e) => self.fork(e, f),
                StmtKind::Choose(opts) => {
                    if self.choose(s, opts, rest, f, k) {
                        return;
                    }
                }
                StmtKind::Parallel(b) => {
                    if self.parallel(b, rest, f, k) {
                        return;
                    }
                }
                StmtKind::Cutscene(_) => self.skip(f, &Unsup::new(s.span, "`cutscene`")),
                StmtKind::Error => {}
            }
        }
        self.cont(f, k);
    }

    // --- simple statements --------------------------------------------------------------------

    /// The name of a new local's score or tag: `x`, then `x-2`... for further locals (and loop
    /// variables) called `x`, so one declared in an inner block never writes over an outer one.
    /// Everything that keeps a local at runtime takes its name from here.
    fn local_name(&mut self, name: &str) -> String {
        let n = self.lets.entry(name.to_string()).or_insert(0);
        *n += 1;
        if *n == 1 {
            name.to_string()
        } else {
            format!("{name}-{n}")
        }
    }

    fn let_(&mut self, name: &str, ty: Option<&'a ast::Type>, value: &'a Expr, f: &mut Function) {
        let v = self.c.lower(&lx!(self), value);
        // A number that may be none: its value and whether it is set. The type decides, not this
        // value: `let x: int? = 5;` may be assigned `none` later.
        if let Some(num) = self.c.opt_num(self.decl.file, ty, value)
            && let Some((present, ir)) = v.as_ref().ok().and_then(opt_parts)
        {
            let var = self.local_name(name);
            let h = self.names.var(&self.unit.path, &var);
            let set = self.names.var(&self.unit.path, &format!("{var}.set"));
            self.reg(&h);
            self.reg(&set);
            self.store_opt(f, present, ir::coerce(ir, num), &h, &set);
            self.scope
                .push((name.to_string(), Local::OptVar(h, set, num)));
            return;
        }
        match v {
            Ok(RVal::Num(ir) | RVal::OptNum(_, ir)) => {
                let var = self.local_name(name);
                let h = self.names.var(&self.unit.path, &var);
                self.reg(&h);
                let num = ir.num();
                let mut e = self.emitter(ir.has_call());
                e.store(f, &ir, &h);
                self.scope.push((name.to_string(), Local::Var(h, num)));
            }
            // `let s: text? = none;`: never there.
            Ok(RVal::Const(Value::None)) => {
                self.scope
                    .push((name.to_string(), Local::Const(Value::None)));
            }
            Ok(RVal::Elem(p)) => self.scope.push((name.to_string(), Local::Elem(p))),
            // `let o = vec(0.0, 2.0, 0.0);`: known when the map is compiled.
            Ok(RVal::Const(v @ Value::Native { .. })) => {
                self.scope.push((name.to_string(), Local::Const(v)));
            }
            // `let p = party.random();`: chosen once; tagged if it is used more than once.
            Ok(RVal::Picked(pk)) => {
                let local = match pk {
                    super::lower::Picked::Random if self.used_again(name, value) => {
                        let var = self.local_name(name);
                        let tag = format!(
                            "{}.r.{}.{var}",
                            self.names.ns,
                            self.unit.path.replace('/', "."),
                        );
                        f.cmd(cmd::tag_remove(cmd::ALL_PLAYERS, &tag));
                        f.cmd(cmd::tag_add(cmd::RANDOM_PLAYER, &tag));
                        super::lower::Picked::Tag(tag)
                    }
                    pk => pk,
                };
                self.scope.push((name.to_string(), Local::Picked(local)));
            }
            Ok(RVal::Text(pieces)) if Piece::plain(&pieces).is_some() => {
                let t = Piece::plain(&pieces).unwrap_or_default();
                self.scope.push((name.to_string(), Local::Text(t)));
            }
            Ok(_) => self.skip(
                f,
                &Unsup::new(value.span, "a local holding this kind of value"),
            ),
            Err(u) => self.skip(f, &u),
        }
    }

    /// Whether the local `name` (bound to `value`) may be used more than once after it: the
    /// word occurs more than once in the rest of the function's source. Over-counting (a
    /// comment, a string) only makes a `let` of `party.random()` tag its player.
    fn used_again(&self, name: &str, value: &Expr) -> bool {
        let body = self.decl.body.span;
        let src = self.c.src(crate::syntax::source::Span {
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

    /// The commands of `g` (compiled for the player a call runs as), run as the chosen player
    /// `pk`: one command as `@r` directly; more under a tag, so they all reach the same player.
    fn as_picked(&mut self, pk: &super::lower::Picked, g: &Function, f: &mut Function) {
        use super::lower::Picked;
        let cmds: Vec<&String> = g
            .lines()
            .iter()
            .filter(|l| !l.is_empty() && !l.starts_with('#'))
            .collect();
        let tag = match pk {
            Picked::Random if cmds.len() <= 1 => {
                for c in cmds {
                    f.cmd(format!("execute as {} run {c}", cmd::RANDOM_PLAYER));
                }
                return;
            }
            Picked::Random => {
                let tag = format!("{}.r.{}", self.names.ns, self.unit.path.replace('/', "."));
                f.cmd(cmd::tag_remove(cmd::ALL_PLAYERS, &tag));
                f.cmd(cmd::tag_add(cmd::RANDOM_PLAYER, &tag));
                Some(tag)
            }
            Picked::Tag(t) => {
                let sel = format!("@a[tag={t},limit=1]");
                for c in cmds {
                    f.cmd(format!("execute as {sel} run {c}"));
                }
                return;
            }
        };
        if let Some(t) = tag {
            let sel = format!("@a[tag={t},limit=1]");
            for c in cmds {
                f.cmd(format!("execute as {sel} run {c}"));
            }
            f.cmd(cmd::tag_remove(cmd::ALL_PLAYERS, &t));
        }
    }

    /// Writes an optional number: whether it is set, and its value if it can be.
    fn store_opt(
        &self,
        f: &mut Function,
        present: Ir,
        value: Ir,
        h: &super::Holder,
        set: &super::Holder,
    ) {
        let mut em = self.emitter(value.has_call() || present.has_call());
        if present.as_const() == Some(0) {
            em.store(f, &present, set);
            return;
        }
        // Both are computed before either is written: `x = y ?? x` reads what it writes.
        em.set_args(f, &[(h.clone(), value), (set.clone(), present)], None);
    }

    /// The score an assignment writes, and the score that says it is set for a local that may be
    /// none.
    fn target_holder(
        &mut self,
        target: &Expr,
    ) -> Result<(super::Holder, Num, Option<super::Holder>), Unsup> {
        let not = || {
            Unsup::new(
                target.span,
                format!("assigning to `{}`", self.c.src(target.span)),
            )
        };
        // A block's own state (`valve.on = false;`).
        if let ExprKind::Member(base, m) = &target.kind
            && let Some(NameRef::Native(full)) =
                self.c.ck.table(self.decl.file).names.get(&target.id)
            && crate::check::fields::is_block_state(full)
        {
            let p = self.c.elem_of(&lx!(self), base)?;
            let h = self.c.moving_score(&p, &m.name, target.span)?;
            return Ok((h, Num::Bool, None));
        }
        let ExprKind::Name(n) = &target.kind else {
            return Err(not());
        };
        match self.c.ck.table(self.decl.file).names.get(&target.id) {
            Some(NameRef::State(c, s)) => {
                match self.c.state_ir(&self.key.inst, *c, s, target.span)? {
                    Ir::Score(h, num) => Ok((h, num, None)),
                    _ => Err(not()),
                }
            }
            Some(NameRef::Local) => match self.scope.iter().rposition(|(x, _)| x == &n.name) {
                // A `parallel` branch has its own copy of the function's variables, so a
                // change would be lost when it ends.
                Some(i) if self.par_mark.is_some_and(|m| i < m) => Err(Unsup::new(
                    target.span,
                    format!(
                        "changing `{}` inside `parallel` (it was declared outside it)",
                        n.name
                    ),
                )),
                Some(i) => match &self.scope[i].1 {
                    Local::Var(h, num) => Ok((h.clone(), *num, None)),
                    Local::OptVar(h, set, num) => Ok((h.clone(), *num, Some(set.clone()))),
                    _ => Err(not()),
                },
                None => Err(not()),
            },
            _ => Err(not()),
        }
    }

    fn assign(&mut self, target: &'a Expr, op: AssignOp, value: &'a Expr, f: &mut Function) {
        let r = (|| {
            let (h, num, set) = self.target_holder(target)?;
            if let Some(set) = set {
                let v = self.c.lower(&lx!(self), value)?;
                // The checker allows only `=` on an optional.
                let (true, Some((p, x))) = (op == AssignOp::Set, opt_parts(&v)) else {
                    return Err(Unsup::new(
                        value.span,
                        "this value for a number that may be none",
                    ));
                };
                return Ok((h, ir::coerce(x, num), Some((set, p))));
            }
            let v = self.c.num(&lx!(self), value)?;
            if op != AssignOp::Set {
                // Typed like `x = x + v` (the same rules and wrapping)...
                let bop = if op == AssignOp::Add {
                    ast::BinOp::Add
                } else {
                    ast::BinOp::Sub
                };
                ir::binary(bop, Ir::Score(h.clone(), num), v.clone())
                    .map_err(|m| Unsup::new(value.span, m))?;
            }
            Ok((h, ir::coerce(v, num), None))
        })();
        match r {
            Ok((h, v, Some((set, p)))) => self.store_opt(f, p, v, &h, &set),
            Ok((h, v, None)) => {
                let mut e = self.emitter(v.has_call());
                match op {
                    AssignOp::Set => e.store(f, &v, &h),
                    // ...but computed in place: `scoreboard players add` or `+=`.
                    AssignOp::Add | AssignOp::Sub => e.add_to(f, &h, &v, op == AssignOp::Sub),
                }
                self.watch(&h, f);
            }
            Err(u) => self.skip(f, &u),
        }
    }

    /// After a state changes: re-check what watches it (reactive `{% if %}`s, `when` blocks).
    fn watch(&self, h: &super::Holder, f: &mut Function) {
        if let Some(checks) = self.c.watchers.get(h) {
            for id in checks {
                f.cmd(cmd::call(&id.to_string()));
            }
        }
    }

    fn ret(&mut self, v: Option<&'a Expr>, f: &mut Function) {
        if let Some(e) = v {
            match (self.c.num(&lx!(self), e), self.unit.ret) {
                (Ok(ir), Some(num)) => {
                    let h = self.names.var(&self.unit.path, "ret");
                    let ir = ir::coerce(ir, num);
                    let mut em = self.emitter(ir.has_call());
                    em.store(f, &ir, &h);
                }
                (Ok(_), None) => {}
                (Err(u), _) => self.skip(f, &u),
            }
        }
        self.cont(f, &Cont::Finish);
    }

    // --- calls --------------------------------------------------------------------------------

    /// A call statement. `true` if it split the block (a call of a function that waits).
    fn call_stmt(&mut self, e: &'a Expr, rest: &'a [Stmt], f: &mut Function, k: &Cont) -> bool {
        if self.c.ck.table(self.decl.file).guarded.contains(&e.id) {
            return self.guarded_stmt(e, rest, f, k);
        }
        self.call_stmt_inner(e, rest, f, k)
    }

    /// `by?.effect(...)`, `heal(by?, 4)`: the call runs only when what it tests is there
    /// (docs/SCRIPT.md, "Optional values"), like an `if` around it.
    fn guarded_stmt(&mut self, e: &'a Expr, rest: &'a [Stmt], f: &mut Function, k: &Cont) -> bool {
        let present = match self.c.presence(&lx!(self), e) {
            Ok(p) => p,
            Err(u) => {
                self.skip(f, &u);
                return false;
            }
        };
        match present.as_const() {
            Some(0) => {
                f.comment("(skipped: what it needs is never there)");
                return false;
            }
            Some(_) => return self.call_stmt_inner(e, rest, f, k),
            None => {}
        }
        let kr = self.rest_cont(rest, k, "after the `?` call");
        let bid = self.new_block("opt");
        let mut fb = Function::new();
        fb.comment(&format!(
            "{}: a call that needs something there.",
            self.unit.what
        ));
        if !self.call_stmt_inner(e, &[], &mut fb, &kr) {
            self.cont(&mut fb, &kr);
        }
        self.blocks.push((bid.clone(), fb));
        let mut em = self.emitter(present.has_call());
        let c = em.cond(f, &present);
        f.cmd(cmd::when(
            &c,
            &cmd::return_run(&cmd::call(&bid.to_string())),
        ));
        self.cont(f, &kr);
        true
    }

    fn call_stmt_inner(
        &mut self,
        e: &'a Expr,
        rest: &'a [Stmt],
        f: &mut Function,
        k: &Cont,
    ) -> bool {
        let ExprKind::Call(callee, args) = &e.kind else {
            return false;
        };
        let Some(info) = self.c.ck.table(self.decl.file).calls.get(&e.id).cloned() else {
            // The checker couldn't resolve it (a member of a placeholder): never drop it silently.
            let shown = format!("`{}`", self.c.src(callee.span));
            self.skip(f, &Unsup::new(callee.span, shown));
            return false;
        };
        match &info.target {
            FnRef::User(..) => {
                let r = (|| {
                    let lx = lx!(self);
                    let (key, by_param) = self.c.user_call_key(&lx, callee, args, &info)?;
                    // A call of a function that waits gets a frame of its own, so it may
                    // lead back here; one that doesn't wait has one score per variable.
                    if !self.c.is_async(&key) && self.c.recursive(&self.key, &key) {
                        return Err(Unsup::new(e.span, "a recursive call"));
                    }
                    let args = self.c.bind_args(&lx!(self), &key, &by_param, e.span)?;
                    let unit = self
                        .c
                        .unit(&key)
                        .ok_or_else(|| Unsup::new(e.span, "this call"))?;
                    Ok((key, unit, args))
                })();
                let (key, unit, args) = match r {
                    Ok(x) => x,
                    Err(u) => {
                        self.skip(f, &u);
                        return false;
                    }
                };
                let has_call = args.iter().any(|(_, a)| a.has_call());
                if !unit.is_async {
                    let mut em = self.emitter(has_call);
                    em.set_args(f, &args, None);
                    f.cmd(cmd::call(&unit.id.to_string()));
                    return false;
                }
                if !self.unit.is_async {
                    // The analysis didn't see this call wait (it couldn't resolve it); never
                    // compile a wait into a function that isn't split for it.
                    self.skip(
                        f,
                        &Unsup::new(e.span, "calling a function that waits from here"),
                    );
                    return false;
                }
                // The callee can wait: it runs on a frame of its own, and the rest of this
                // function resumes when it ends.
                let kr = self.rest_cont(rest, k, &format!("after {} ends", unit.what));
                let resume = self.target(&kr);
                let pc = self.new_pc(&resume);
                self.fr.calls.push((pc, key));
                let args = self.c.pass_args(&unit, &args);
                let mut em = self.emitter(has_call);
                em.set_args(f, &args, None);
                self.yield_(f, frames::CALL, Some(pc), None);
                true
            }
            FnRef::Native(id) => {
                let name = self.c.ck.env.native_fns[id.0 as usize].name.clone();
                let mut by_param: Vec<Option<&'a Expr>> = vec![None; 8];
                for (a, &i) in args.iter().zip(&info.args) {
                    if i < by_param.len() {
                        by_param[i] = Some(&a.value);
                    }
                }
                let recv = match &callee.kind {
                    // A box (`box`, `box.at(mark)`): `box_stmt` reads it from the source.
                    ExprKind::Member(..) if name.starts_with("Box.") => None,
                    ExprKind::Member(base, _) => match self.c.lower(&lx!(self), base) {
                        Ok(v) => Some(v),
                        Err(u) => {
                            self.skip(f, &u);
                            return false;
                        }
                    },
                    _ => None,
                };
                // A player chosen at runtime (`party.random()`): the call runs as them.
                if let Some(RVal::Picked(pk)) = &recv {
                    let pk = pk.clone();
                    if !name.starts_with("Player.") {
                        self.skip(
                            f,
                            &Unsup::new(e.span, format!("`{name}` on a chosen player")),
                        );
                        return false;
                    }
                    let mut g = Function::new();
                    match self.native(&name, Some(RVal::Player), &by_param, e, &mut g) {
                        Ok(()) => self.as_picked(&pk, &g, f),
                        Err(u) => self.skip(f, &u),
                    }
                    return false;
                }
                if let Err(u) = self.native(&name, recv, &by_param, e, f) {
                    self.skip(f, &u);
                }
                false
            }
            FnRef::Unknown => {
                self.skip(f, &Unsup::new(e.span, "a placeholder's function"));
                false
            }
        }
    }

    /// `fork f(args);`: start it without waiting.
    fn fork(&mut self, e: &'a Expr, f: &mut Function) {
        let r = (|| {
            let ExprKind::Call(callee, args) = &e.kind else {
                return Err(Unsup::new(e.span, "`fork` of something other than a call"));
            };
            let info = self
                .c
                .ck
                .table(self.decl.file)
                .calls
                .get(&e.id)
                .cloned()
                .ok_or_else(|| Unsup::new(e.span, "this call"))?;
            let lx = lx!(self);
            let (key, by_param) = self.c.user_call_key(&lx, callee, args, &info)?;
            let args = self.c.bind_args(&lx!(self), &key, &by_param, e.span)?;
            Ok((key, args))
        })();
        match r {
            Ok((key, args)) => {
                let names = self.names.clone();
                self.c.start_unit(&names, f, &key, &args, false);
            }
            Err(u) => self.skip(f, &u),
        }
    }

    /// `emit name(args);`: every handler the event reaches, started without waiting.
    fn emit(&mut self, s: &'a Stmt, event: &str, args: Option<&'a [ast::Arg]>, f: &mut Function) {
        let mut vals = Vec::new();
        for a in args.unwrap_or(&[]) {
            match self.c.num(&lx!(self), &a.value) {
                Ok(v) => vals.push(v),
                Err(u) => {
                    self.skip(f, &u);
                    return;
                }
            }
        }
        let receivers = self.c.receivers(&self.key.inst, event);
        if receivers.is_empty() {
            f.comment(&format!("(nothing handles `{event}` here)"));
            return;
        }
        // The values are computed once, before any handler runs (a handler may change what
        // they read), into this function's own scores.
        if receivers.len() > 1 || vals.iter().any(Ir::has_call) {
            let mut em = self.emitter(vals.iter().any(Ir::has_call));
            for (i, v) in vals.iter_mut().enumerate() {
                if v.as_const().is_none() {
                    let h = self
                        .names
                        .var(&self.unit.path, &format!("{event}.{}", i + 1));
                    em.store(f, v, &h);
                    *v = Ir::Score(h, v.num());
                }
            }
        }
        for r in receivers {
            let names = self.names.clone();
            match self.c.receiver_call(&r, &vals, s.span) {
                Ok((key, args)) => self.c.start_unit(&names, f, &key, &args, false),
                Err(u) => self.skip(f, &u),
            }
        }
    }

    // --- control flow -------------------------------------------------------------------------

    fn if_(
        &mut self,
        branches: &'a [(Expr, Block)],
        else_body: Option<&'a Block>,
        rest: &'a [Stmt],
        f: &mut Function,
        k: &Cont,
    ) -> bool {
        let mut conds = Vec::new();
        for (c, _) in branches {
            match self.c.num(&lx!(self), c) {
                Ok(ir) => conds.push(ir),
                Err(u) => {
                    self.skip(f, &u);
                    return false;
                }
            }
        }
        // Constant conditions decide at compile time.
        let mut live: Vec<(Ir, &'a Block)> = Vec::new();
        let mut otherwise = else_body;
        for (ir, (_, b)) in conds.into_iter().zip(branches) {
            match ir.as_const() {
                Some(0) => {}
                Some(_) => {
                    otherwise = Some(b);
                    break;
                }
                None => live.push((ir, b)),
            }
        }
        // `if x == none { return; }` with an `x` that is none: the rest never runs, and isn't
        // compiled (there is no `x` to do it with).
        if live.is_empty()
            && self.par_mark.is_none()
            && let Some(b) = otherwise
            && crate::check::exits(&b.stmts)
        {
            self.block(&b.stmts, f, k);
            return true;
        }
        let kr = self.rest_cont(rest, k, "after the `if`");
        for (ir, b) in live {
            let bid = self.new_block("if");
            let mut fb = Function::new();
            fb.comment(&format!("{}: a branch of an `if`.", self.unit.what));
            self.block(&b.stmts, &mut fb, &kr);
            self.blocks.push((bid.clone(), fb));
            let mut em = self.emitter(ir.has_call());
            let c = em.cond(f, &ir);
            f.cmd(cmd::when(
                &c,
                &cmd::return_run(&cmd::call(&bid.to_string())),
            ));
        }
        match otherwise {
            Some(b) => self.block(&b.stmts, f, &kr),
            None => self.cont(f, &kr),
        }
        true
    }

    fn while_(
        &mut self,
        cond: &'a Expr,
        body: &'a Block,
        rest: &'a [Stmt],
        f: &mut Function,
        k: &Cont,
    ) -> bool {
        let c = match self.c.num(&lx!(self), cond) {
            Ok(c) => c,
            Err(u) => {
                self.skip(f, &u);
                return false;
            }
        };
        if c.as_const() == Some(0) {
            return false;
        }
        let lid = self.new_block("loop");
        let mut fl = Function::new();
        fl.comment(&format!(
            "{}: a `while` loop (runs the body, which comes back here).",
            self.unit.what
        ));
        let bid = self.new_block("body");
        let mut fb = Function::new();
        self.block(&body.stmts, &mut fb, &Cont::Jump(lid.clone()));
        self.blocks.push((bid.clone(), fb));
        if c.as_const().is_some() {
            fl.cmd(cmd::return_run(&cmd::call(&bid.to_string())));
        } else {
            let mut em = self.emitter(c.has_call());
            let cs = em.cond(&mut fl, &c);
            fl.cmd(cmd::when(
                &cs,
                &cmd::return_run(&cmd::call(&bid.to_string())),
            ));
            self.block(rest, &mut fl, k);
        }
        self.blocks.push((lid.clone(), fl));
        f.cmd(cmd::return_run(&cmd::call(&lid.to_string())));
        true
    }

    fn for_(
        &mut self,
        var: &str,
        iter: &'a Expr,
        body: &'a Block,
        rest: &'a [Stmt],
        f: &mut Function,
        k: &Cont,
    ) -> bool {
        // Every record of a type (`for q in quest.all`), or the elements placed in an element
        // (`for s in steps.children`): known at compile time, so the loop is unrolled, one
        // block per element, in order, then the rest.
        if let Some(records) = self.c.elements_of(&lx!(self), iter) {
            let after = self.new_block("next");
            let mut fa = Function::new();
            self.block(rest, &mut fa, k);
            self.blocks.push((after.clone(), fa));
            let mut next = after;
            for p in records.iter().rev() {
                let bid = self.new_block("body");
                let mut fb = Function::new();
                fb.comment(&format!(
                    "{}: `for {var} in {}` at {p}.",
                    self.unit.what,
                    self.c.src(iter.span)
                ));
                self.scope.push((var.to_string(), Local::Elem(p.clone())));
                self.block(&body.stmts, &mut fb, &Cont::Jump(next));
                self.scope.pop();
                self.blocks.push((bid.clone(), fb));
                next = bid;
            }
            f.cmd(cmd::return_run(&cmd::call(&next.to_string())));
            return true;
        }
        let ExprKind::Range { lo, hi, inclusive } = &iter.kind else {
            // A markup param (`for s in children` in a function that runs in the game): no
            // longer read as what its markup placed (docs/proposals/blueprints-and-refs.md).
            if let Some(crate::check::NameRef::Param(c, p)) =
                self.c.ck.table(self.decl.file).names.get(&iter.id)
                && let Some(Ty::List(t)) = self.c.ck.env.comp(*c).param(p).map(|p| &p.ty)
                && crate::check::types::refs_of(t) == Some(false)
            {
                self.c.diags.push(
                    crate::syntax::diag::Diagnostic::error(
                        iter.span,
                        format!("`{p}` is markup to place, but this function runs in the game, where it works on elements in the world"),
                    )
                    .note(format!("put a `ref` on the element it is placed into and loop over that element's children: `<group ref=\"items\">{{{p}}}</group>`, then `for x in items.children`")),
                );
                return false;
            }
            self.skip(f, &Unsup::new(iter.span, "a `for` loop over a list"));
            return false;
        };
        let (lo, hi) = match (self.c.num(&lx!(self), lo), self.c.num(&lx!(self), hi)) {
            (Ok(a), Ok(b)) => (a, b),
            (Err(u), _) | (_, Err(u)) => {
                self.skip(f, &u);
                return false;
            }
        };
        let vname = self.local_name(var);
        let v = self.names.var(&self.unit.path, &vname);
        let end = self.names.var(&self.unit.path, &format!("{vname}.end"));
        self.reg(&v);
        self.reg(&end);
        let mut em = self.emitter(lo.has_call() || hi.has_call());
        em.store(f, &lo, &v);
        em.store(f, &hi, &end);
        let lid = self.new_block("loop");
        let sid = self.new_block("next");
        let bid = self.new_block("body");
        let mut fb = Function::new();
        self.scope
            .push((var.to_string(), Local::Var(v.clone(), Num::Int)));
        self.block(&body.stmts, &mut fb, &Cont::Jump(sid.clone()));
        self.scope.pop();
        self.blocks.push((bid.clone(), fb));
        let mut fs = Function::new();
        fs.cmd(cmd::score_add(&v.name, &v.obj, 1));
        fs.cmd(cmd::return_run(&cmd::call(&lid.to_string())));
        self.blocks.push((sid, fs));
        let mut fl = Function::new();
        fl.comment(&format!("{}: a `for` loop over `{var}`.", self.unit.what));
        let op = if *inclusive { "<=" } else { "<" };
        fl.cmd(cmd::when(
            &cmd::compare(&v.name, &v.obj, op, &end.name, &end.obj),
            &cmd::return_run(&cmd::call(&bid.to_string())),
        ));
        self.block(rest, &mut fl, k);
        self.blocks.push((lid.clone(), fl));
        f.cmd(cmd::return_run(&cmd::call(&lid.to_string())));
        true
    }

    // --- waiting ------------------------------------------------------------------------------

    /// A duration known at compile time, in ticks.
    fn ticks(&mut self, d: &'a Expr) -> Result<i64, Unsup> {
        match self.c.lower(&lx!(self), d)? {
            RVal::Const(Value::Duration(t)) => Ok(t),
            _ => Err(Unsup::new(d.span, "a duration computed at runtime")),
        }
    }

    /// Yields for `ticks` ticks; the call resumes at `REST`.
    fn schedule_rest(
        &mut self,
        ticks: u32,
        rest: &'a [Stmt],
        f: &mut Function,
        k: &Cont,
        why: &str,
    ) {
        let kr = self.rest_cont(rest, k, why);
        let resume = self.target(&kr);
        let pc = self.new_pc(&resume);
        self.fr.sleeps = true;
        self.yield_(f, frames::SLEEP, Some(pc), Some(ticks));
    }

    fn wait(&mut self, d: &'a Expr, rest: &'a [Stmt], f: &mut Function, k: &Cont) -> bool {
        if let ExprKind::If(..) = &d.kind
            && self.ticks(d).is_err()
        {
            return self.wait_if(d, rest, f, k);
        }
        match self.ticks(d) {
            Ok(t) if t <= 0 => false,
            Ok(t) => {
                let t = u32::try_from(t).unwrap_or(u32::MAX);
                self.schedule_rest(
                    t,
                    rest,
                    f,
                    k,
                    &format!("after `wait {}`", self.c.src(d.span)),
                );
                true
            }
            Err(u) => {
                self.skip(f, &u);
                false
            }
        }
    }

    /// `wait if c { 8s } else { 15s };`: the duration chosen at runtime among durations known
    /// at compile time (an `else if` chain too).
    fn wait_if(&mut self, d: &'a Expr, rest: &'a [Stmt], f: &mut Function, k: &Cont) -> bool {
        let mut arms: Vec<(Option<Ir>, i64)> = Vec::new();
        let mut cur = d;
        let r: Result<(), Unsup> = loop {
            match &cur.kind {
                ExprKind::If(c, a, b) => {
                    let c = match self.c.num(&lx!(self), c) {
                        Ok(c) => c,
                        Err(u) => break Err(u),
                    };
                    match self.ticks(a) {
                        Ok(t) => arms.push((Some(c), t)),
                        Err(u) => break Err(u),
                    }
                    cur = b;
                }
                ExprKind::Paren(x) => cur = x,
                _ => match self.ticks(cur) {
                    Ok(t) => {
                        arms.push((None, t));
                        break Ok(());
                    }
                    Err(u) => break Err(u),
                },
            }
        };
        if let Err(u) = r {
            self.skip(f, &u);
            return false;
        }
        let kr = self.rest_cont(rest, k, &format!("after `wait {}`", self.c.src(d.span)));
        let resume = self.target(&kr);
        let pc = self.new_pc(&resume);
        self.fr.sleeps = true;
        // The last arm first, then each earlier one that holds overrides it (as the chain reads).
        let ticks = self.names.sys("ticks");
        let mut em = self.emitter(
            arms.iter()
                .any(|(c, _)| c.as_ref().is_some_and(Ir::has_call)),
        );
        for (c, t) in arms.iter().rev() {
            let t = i32::try_from((*t).max(1)).unwrap_or(i32::MAX);
            let set = cmd::score_set(&ticks.name, &self.names.var_obj, t);
            match c {
                None => f.cmd(set),
                Some(c) => {
                    let cs = em.cond(f, c);
                    f.cmd(cmd::when(&cs, &set))
                }
            };
        }
        self.yield_(f, frames::SLEEP, Some(pc), None);
        true
    }

    fn wait_until(&mut self, c: &'a Expr, rest: &'a [Stmt], f: &mut Function, k: &Cont) -> bool {
        let cond = match self.c.num(&lx!(self), c) {
            Ok(x) => x,
            Err(u) => {
                self.skip(f, &u);
                return false;
            }
        };
        if cond.as_const() == Some(1) {
            return false;
        }
        let kr = self.rest_cont(rest, k, "once the `wait until` holds");
        let resume = self.target(&kr);
        // Checked at once; if it doesn't hold, the call yields to a check that runs every
        // tick on its frame (and yields again, keeping its saved variables, until it holds).
        let mut em = self.emitter(cond.has_call());
        let cs = em.cond(f, &cond);
        f.cmd(cmd::when(
            &cs,
            &cmd::return_run(&cmd::call(&resume.to_string())),
        ));
        let pid = self.new_block("until");
        let pc = self.new_pc(&pid);
        self.fr.sleeps = true;
        self.fr.polls = true;
        self.yield_(f, frames::SLEEP, Some(pc), Some(1));
        let mut fp = Function::new();
        fp.comment(&format!(
            "{}: `wait until {}`, checked every tick.",
            self.unit.what,
            self.c.src(c.span)
        ));
        let mut em = self.emitter(cond.has_call());
        let cs = em.cond(&mut fp, &cond);
        fp.cmd(cmd::when(
            &cs,
            &cmd::return_run(&cmd::call(&resume.to_string())),
        ));
        self.yield_(&mut fp, frames::RETRY, None, None);
        self.blocks.push((pid, fp));
        true
    }

    /// `parallel { a; b; }`: each statement runs on a frame of its own, with a copy of the
    /// function's variables; the function goes on once every branch has ended. When nothing in
    /// it waits (the function can't), running them one after another is the same thing.
    fn parallel(&mut self, b: &'a Block, rest: &'a [Stmt], f: &mut Function, k: &Cont) -> bool {
        let kr = self.rest_cont(rest, k, "once every branch of the `parallel` has ended");
        if !self.unit.is_async || b.stmts.is_empty() {
            self.block(&b.stmts, f, &kr);
            return true;
        }
        let resume = self.target(&kr);
        let pc = self.new_pc(&resume);
        let outer = self.par_mark.replace(self.scope.len());
        let mut branches = Vec::new();
        for s in &b.stmts {
            let bid = self.new_block("branch");
            let mut fb = Function::new();
            fb.comment(&format!(
                "{}: a branch of a `parallel` ({}), on a frame of its own.",
                self.unit.what,
                self.c.loc(s.span)
            ));
            self.block(std::slice::from_ref(s), &mut fb, &Cont::Finish);
            self.blocks.push((bid.clone(), fb));
            branches.push(self.new_pc(&bid));
        }
        self.par_mark = outer;
        self.fr.pars.push((pc, branches));
        self.yield_(f, frames::PARALLEL, Some(pc), None);
        true
    }

    /// `speaker: "line";`: the line in chat to everyone near the speaker, then a pause to read.
    fn say(
        &mut self,
        s: &'a Stmt,
        speaker: &'a Speaker,
        line: &'a Expr,
        rest: &'a [Stmt],
        f: &mut Function,
        k: &Cont,
    ) -> bool {
        let r = (|| {
            let (name, at) = match speaker {
                Speaker::Ref(id) => {
                    // A local, else a param of the component, else a ref (as the checker looks).
                    let p = match self.scope.iter().rev().find(|(n, _)| n == &id.name) {
                        Some((_, Local::Elem(p) | Local::Ent(p, _))) => Some(p.clone()),
                        Some(_) => None,
                        None => self
                            .c
                            .param_elem(&self.key.inst, &id.name)
                            .or_else(|| self.c.tree.ref_node(&self.key.inst, &id.name)),
                    }
                    .ok_or_else(|| Unsup::new(id.span, format!("the speaker `{}`", id.name)))?;
                    (self.speaker_name(&p, &id.name), p)
                }
                Speaker::Id(id) => {
                    let p = self.c.tree.id(&id.name).ok_or_else(|| {
                        Unsup::new(id.span, format!("the speaker `#{}`", id.name))
                    })?;
                    (self.speaker_name(&p, &id.name), p)
                }
                Speaker::Name(sl) => {
                    let n = sl
                        .as_plain()
                        .ok_or_else(|| Unsup::new(sl.span, "a speaker name with `{...}` in it"))?;
                    (n, self.key.inst.clone())
                }
            };
            let pieces = self.c.text(&lx!(self), line)?;
            Ok((name, at, pieces))
        })();
        let (name, at, pieces) = match r {
            Ok(x) => x,
            Err(u) => {
                self.skip(f, &u);
                return false;
            }
        };
        self.last_line = Some((name.clone(), Piece::plain(&pieces)));
        // An entity speaks from where it is now; anything else from its place.
        let ent = match speaker {
            Speaker::Ref(id) => match self.scope.iter().rev().find(|(n, _)| n == &id.name) {
                Some((_, Local::Ent(p, h))) => Some(EntRef::Many(p.clone(), h.clone())),
                _ => self
                    .c
                    .entity_of(&at)
                    .filter(|p| !self.c.is_template(p))
                    .map(EntRef::One),
            },
            Speaker::Id(_) => self
                .c
                .entity_of(&at)
                .filter(|p| !self.c.is_template(p))
                .map(EntRef::One),
            Speaker::Name(_) => None,
        };
        let (wrap, targets) = match &ent {
            Some(r) => (
                Some(format!("execute {} at @s run ", self.c.ent_context(r))),
                cmd::players_within(SPEECH_RADIUS),
            ),
            None => (
                None,
                cmd::players_near(self.c.tree.center(&at), SPEECH_RADIUS),
            ),
        };
        let mut em = self.emitter(Piece::has_call(&pieces));
        let prefix = [TextPart::colored(&name, "gold"), TextPart::plain(": ")];
        let tell = |c: &str| match &wrap {
            Some(w) => format!("{w}{}", cmd::tellraw(&targets, c)),
            None => cmd::tellraw(&targets, c),
        };
        if !text::emit(&mut em, f, &prefix, &pieces, &tell) {
            self.skip(
                f,
                &Unsup::new(line.span, "text with this many runtime cases"),
            );
            return false;
        }
        let chars: usize = pieces
            .iter()
            .map(|p| match p {
                Piece::Lit(t) => t.chars().count(),
                _ => 3,
            })
            .sum();
        self.schedule_rest(
            read_ticks(chars),
            rest,
            f,
            k,
            &format!("after {name}'s line at {}", self.c.loc(s.span)),
        );
        true
    }

    /// What a speaker is called: its `name` attribute, else that of the entity it is a component
    /// around, else its ref, id or param.
    fn speaker_name(&self, p: &crate::expand::Path, fallback: &str) -> String {
        let name = |p: &crate::expand::Path| {
            let n = self.c.tree.node(p)?;
            match &n.attr("name")?.value {
                Value::Text(t) => Some(t.clone()),
                _ => None,
            }
        };
        match name(p).or_else(|| name(&self.c.entity_of(p)?)) {
            Some(t) => t,
            None => fallback.to_string(),
        }
    }

    // --- built-in functions -------------------------------------------------------------------

    fn native(
        &mut self,
        name: &str,
        recv: Option<RVal>,
        args: &[Option<&'a Expr>],
        call: &'a Expr,
        f: &mut Function,
    ) -> Result<(), Unsup> {
        let span = call.span;
        let arg = |i: usize| args.get(i).copied().flatten();
        let need = |i: usize, what: &str| {
            arg(i).ok_or_else(|| Unsup::new(span, format!("`{name}` without its {what}")))
        };
        // `party.near(x, r)` as the receiver: players near a place.
        // `party.inside(x)`: the players in its box.
        let (wrap, party) = match &recv {
            Some(RVal::Near(place, r)) => self.near_targets(place, *r),
            Some(RVal::Inside(p)) => (String::new(), self.c.inside_selector(p)),
            _ => (String::new(), cmd::ALL_PLAYERS.to_string()),
        };
        let wrapped = |c: String| format!("{wrap}{c}");
        if matches!(recv, Some(RVal::Near(..) | RVal::Inside(..)))
            && !matches!(name, "Party.say" | "Party.title" | "Party.effect")
        {
            return Err(Unsup::new(span, format!("`{name}` on a group of players")));
        }
        if let Some(r) = self.entity_method(name, call)? {
            return self.entity_call(name, &r, args, call, f);
        }
        if name.starts_with("Box.") {
            return self.box_call(name, args, call, f);
        }
        match name {
            "Prop.lock" | "Prop.unlock" => {
                let base = match &call.kind {
                    ExprKind::Call(callee, _) => match &callee.kind {
                        ExprKind::Member(base, _) => Some(base),
                        _ => None,
                    },
                    _ => None,
                }
                .ok_or_else(|| Unsup::new(span, format!("`{name}` without its container")))?;
                let p = self.c.elem_of(&lx!(self), base)?;
                for c in self.c.lock_cmds(&p, name == "Prop.lock", span)? {
                    f.cmd(c);
                }
                Ok(())
            }
            "Room.lock_doors"
            | "Room.unlock_doors"
            | "Floor.lock_doors"
            | "Floor.unlock_doors"
            | "Building.lock_doors"
            | "Building.unlock_doors" => {
                let base = match &call.kind {
                    ExprKind::Call(callee, _) => match &callee.kind {
                        ExprKind::Member(base, _) => Some(base),
                        _ => None,
                    },
                    _ => None,
                }
                .ok_or_else(|| Unsup::new(span, format!("`{name}` without its place")))?;
                let p = self.c.elem_of(&lx!(self), base)?;
                for c in self
                    .c
                    .lock_doors_cmds(&p, name.ends_with(".lock_doors"), span)?
                {
                    f.cmd(c);
                }
                Ok(())
            }
            "Party.effect" => {
                let (id, ticks, amp) = self.effect_args(args, span)?;
                f.cmd(wrapped(cmd::effect_give(&party, &id, ticks, amp, false)));
                Ok(())
            }
            "spawn_near" => {
                let at = self.c.place_of(&lx!(self), need(0, "place")?)?;
                let what = need(1, "element")?;
                let built = self
                    .c
                    .tree
                    .node(&self.key.inst)
                    .and_then(|n| n.script_items.iter().find(|(id, _)| *id == what.id))
                    .map(|(_, i)| i)
                    .ok_or_else(|| {
                        Unsup::new(
                            what.span,
                            "spawning this (write an element: `<murk_shade/>`)",
                        )
                    })?;
                let n = self.counters.entry("spawn").or_insert(0);
                *n += 1;
                let base = format!("{}.spawn{n}", self.unit.path);
                self.c.spawn_near(&base, f, &at, built, span)
            }
            "Party.say" | "Player.actionbar" | "Player.tell" => {
                let pieces = self.c.text(&lx!(self), need(0, "text")?)?;
                let mut em = self.emitter(Piece::has_call(&pieces));
                let ok = if name == "Party.say" {
                    text::emit(&mut em, f, &[], &pieces, &|c| {
                        wrapped(cmd::tellraw(&party, c))
                    })
                } else if name == "Player.tell" {
                    text::emit(&mut em, f, &[], &pieces, &|c| cmd::tellraw(cmd::SELF, c))
                } else {
                    text::emit(&mut em, f, &[], &pieces, &|c| {
                        cmd::title(cmd::SELF, TitleKind::Actionbar, c)
                    })
                };
                ok.then_some(())
                    .ok_or_else(|| Unsup::new(span, "text with this many runtime cases"))
            }
            "Party.title" => {
                let title = self.c.text(&lx!(self), need(0, "title")?)?;
                let sub = match arg(1) {
                    Some(e) => self.c.text(&lx!(self), e)?,
                    None => vec![Piece::Lit(String::new())],
                };
                let mut em = self.emitter(Piece::has_call(&title) || Piece::has_call(&sub));
                let ok = text::emit(&mut em, f, &[], &sub, &|c| {
                    wrapped(cmd::title(&party, TitleKind::Subtitle, c))
                }) && text::emit(&mut em, f, &[], &title, &|c| {
                    wrapped(cmd::title(&party, TitleKind::Title, c))
                });
                ok.then_some(())
                    .ok_or_else(|| Unsup::new(span, "text with this many runtime cases"))
            }
            "sound" => {
                let at = self.c.place_of(&lx!(self), need(0, "place")?)?;
                let id = self.registry_id(need(1, "sound")?, RegistryKind::Sound)?;
                let volume = self.const_real(arg(2), 1.0)?;
                let pitch = self.const_real(arg(3), 1.0)?;
                f.cmd(match &at {
                    Place::Fixed(p) => cmd::playsound(&id, cmd::ALL_PLAYERS, *p, volume, pitch),
                    Place::Ent(r) => self.c.ent_run(
                        r,
                        &cmd::playsound_here(&id, cmd::ALL_PLAYERS, volume, pitch),
                    ),
                });
                Ok(())
            }
            "particles" => {
                let at = self.c.place_of(&lx!(self), need(0, "place")?)?;
                let pe = need(1, "particle")?;
                let id = self.registry_id(pe, RegistryKind::Particle)?;
                if crate::version::commands::particle_needs_options(&id) {
                    return Err(Unsup::new(
                        pe.span,
                        format!("the particle `{id}` (it needs options)"),
                    ));
                }
                let count = match arg(2) {
                    Some(e) => self.const_int(e)?,
                    None => 1,
                };
                let spread = self.const_real(arg(3), 0.0)?;
                let ring = self.opt_real(arg(4))?;
                let disc = self.opt_real(arg(5))?;
                let shape = match (ring, disc) {
                    (None, None) => Shape::Burst,
                    (Some((r, _)), None) => Shape::Ring(r),
                    (None, Some((d, _))) => Shape::Disc(d),
                    (Some(_), Some((_, e))) => {
                        self.c.diags.push(
                            Diagnostic::error(e.span, "`particles` takes both `ring:` and `disc:`")
                                .note("one shape at a time: a ring, or a filled disc"),
                        );
                        return Ok(());
                    }
                };
                for (r, e) in [ring, disc].into_iter().flatten() {
                    if !(r > 0.0 && r <= particles::MAX_RADIUS) {
                        self.c.diags.push(
                            Diagnostic::error(e.span, format!("a particle shape with a radius of {r}"))
                                .note(format!(
                                    "a ring or disc is more than 0 and at most {} blocks across from its middle",
                                    particles::MAX_RADIUS
                                )),
                        );
                        return Ok(());
                    }
                }
                let steps = match arg(6) {
                    None => vec![(0, shape, count)],
                    Some(w) => {
                        if shape == Shape::Burst {
                            self.c.diags.push(
                                Diagnostic::error(w.span, "`particles` takes `wave:` without `ring:` or `disc:`")
                                    .note("a wave grows a ring or a disc: `particles(lamp, \"end_rod\", ring: 24, wave: 16t)`"),
                            );
                            return Ok(());
                        }
                        if let Place::Ent(r) = &at
                            && !matches!(r, EntRef::One(_))
                        {
                            return Err(Unsup::new(
                                w.span,
                                "a wave round an entity known only at runtime (its steps run later, as the server)",
                            ));
                        }
                        let t = u32::try_from(self.ticks(w)?.max(0)).unwrap_or(0);
                        particles::wave(shape, count, t)
                    }
                };
                let [ox, oy, oz] = self.offset(arg(7))?;
                for (t, shape, count) in steps {
                    let mut lines = Vec::new();
                    for p in particles::points(shape, count, spread) {
                        lines.push(match &at {
                            Place::Fixed(c) => cmd::particle_at(
                                &id,
                                &cmd::pos([
                                    particles::r2(c[0] + ox + p.dx),
                                    particles::r2(c[1] + oy),
                                    particles::r2(c[2] + oz + p.dz),
                                ]),
                                p.delta,
                                0.0,
                                p.count,
                            ),
                            // Around the middle of the entity.
                            Place::Ent(r) => self.c.ent_run(
                                r,
                                &cmd::particle_at(
                                    &id,
                                    &format!(
                                        "~{} ~{} ~{}",
                                        rel(particles::r2(ox + p.dx)),
                                        rel(particles::r2(1.0 + oy)),
                                        rel(particles::r2(oz + p.dz))
                                    ),
                                    p.delta,
                                    0.0,
                                    p.count,
                                ),
                            ),
                        });
                    }
                    if t == 0 {
                        for l in lines {
                            f.cmd(l);
                        }
                    } else {
                        // A later step of a wave: its own function, scheduled (the call goes on).
                        let id = self.new_block("wave");
                        let mut g = Function::new();
                        g.comment(&format!("A step of a particle wave, {t} ticks in."));
                        for l in lines {
                            g.cmd(l);
                        }
                        self.blocks.push((id.clone(), g));
                        f.cmd(cmd::schedule_append(&id.to_string(), t));
                    }
                }
                Ok(())
            }
            "command" => {
                let pieces = self.c.text(&lx!(self), need(0, "command")?)?;
                let line = Piece::plain(&pieces)
                    .ok_or_else(|| Unsup::new(span, "`command` with `{...}` in it"))?;
                let line = line.trim().trim_start_matches('/').to_string();
                if line.is_empty() || line.contains('\n') {
                    return Err(Unsup::new(span, "an empty or multi-line `command`"));
                }
                f.cmd(line);
                Ok(())
            }
            "Party.checkpoint" => {
                let at = self.c.elem_of(&lx!(self), need(0, "place")?)?;
                let spot = self.c.tree.road_spot(&at);
                let p = [spot.x, spot.y, spot.z];
                let i = match self.c.checkpoints.iter().position(|q| *q == p) {
                    Some(i) => i,
                    None => {
                        self.c.checkpoints.push(p);
                        self.c.checkpoints.len() - 1
                    }
                };
                let cp = self.names.global("checkpoint");
                f.cmd(cmd::score_set(&cp.name, &cp.obj, i as i32 + 1));
                f.cmd(cmd::spawnpoint(cmd::ALL_PLAYERS, p));
                Ok(())
            }
            "Party.give" | "Player.give" => {
                let item = need(0, "item")?;
                // An item element placed in a record (`for item in items.children`): its stack.
                let elem = match &item.kind {
                    ExprKind::Name(_) => match self.c.lower(&lx!(self), item) {
                        Ok(RVal::Elem(p)) => Some(p),
                        _ => None,
                    },
                    _ => None,
                };
                let stack = match elem {
                    Some(p) => {
                        let node = self.c.tree.node(&p);
                        let st = node.and_then(|n| crate::items::stack(self.c.initial, n));
                        Some(st.ok_or_else(|| Unsup::new(item.span, "giving this element"))?)
                    }
                    None => self.c.give_stack(self.key.inst.clone(), item)?,
                };
                let Some(stack) = stack else {
                    return Ok(());
                };
                let n = match arg(1) {
                    Some(e) => self.const_int(e)?,
                    None => 1,
                };
                if n <= 0 {
                    return Ok(());
                }
                let total = u32::from(stack.count).saturating_mul(n as u32);
                let who = if name == "Party.give" {
                    cmd::ALL_PLAYERS
                } else {
                    cmd::SELF_PLAYER
                };
                f.cmd(cmd::give(who, &stack, total));
                Ok(())
            }
            // `party.take(glowcap, 5);`: the take, its result unused.
            n if super::lower::is_item_fn(n) => {
                let ir = self.c.num(&lx!(self), call)?;
                let mut em = self.emitter(ir.has_call());
                em.eval(f, &ir);
                Ok(())
            }
            other => {
                let shown = match &call.kind {
                    ExprKind::Call(c, _) => self.c.src(c.span).to_string(),
                    _ => other.to_string(),
                };
                Err(Unsup::new(span, format!("`{shown}`")))
            }
        }
    }

    /// The `execute` prefix and selector of `party.near(place, r)`.
    fn near_targets(&self, place: &Place, r: u32) -> (String, String) {
        match place {
            Place::Fixed(p) => (String::new(), cmd::players_near(*p, r)),
            Place::Ent(e) => (
                format!("execute {} at @s run ", self.c.ent_context(e)),
                cmd::players_within(r),
            ),
        }
    }

    /// The entity an entity method (`boss.wake()`) is called on, if `name` is one.
    fn entity_method(&self, name: &str, call: &'a Expr) -> Result<Option<EntRef>, Unsup> {
        if !name.starts_with("Entity.") {
            return Ok(None);
        }
        let ExprKind::Call(callee, _) = &call.kind else {
            return Ok(None);
        };
        let ExprKind::Member(base, _) = &callee.kind else {
            return Ok(None);
        };
        self.c.ent_ref(&lx!(self), base).map(Some)
    }

    /// `effect(id, level:, duration:)`'s arguments: the effect id, ticks (`None`: for ever)
    /// and amplifier.
    fn effect_args(
        &mut self,
        args: &[Option<&'a Expr>],
        span: crate::syntax::source::Span,
    ) -> Result<(String, Option<i64>, i32), Unsup> {
        let id_e = args
            .first()
            .copied()
            .flatten()
            .ok_or_else(|| Unsup::new(span, "an effect without its id"))?;
        let id = self.registry_id(id_e, RegistryKind::Effect)?;
        let amp = match args.get(1).copied().flatten() {
            Some(e) => self.const_int(e)?,
            None => 0,
        };
        let ticks = match args.get(2).copied().flatten() {
            Some(e) => match self.c.lower(&lx!(self), e)? {
                RVal::Const(Value::Duration(t)) => Some(t),
                RVal::Const(Value::None) => None,
                _ => return Err(Unsup::new(e.span, "a duration computed at runtime")),
            },
            None => None,
        };
        Ok((id, ticks, amp))
    }

    /// An entity method on `r`.
    fn entity_call(
        &mut self,
        name: &str,
        r: &EntRef,
        args: &[Option<&'a Expr>],
        call: &'a Expr,
        f: &mut Function,
    ) -> Result<(), Unsup> {
        let span = call.span;
        let arg = |i: usize| args.get(i).copied().flatten();
        let need = |i: usize, what: &str| {
            arg(i).ok_or_else(|| Unsup::new(span, format!("`{name}` without its {what}")))
        };
        match name {
            "Entity.wake" => {
                for c in self.c.wake_cmds(r) {
                    f.cmd(c);
                }
                Ok(())
            }
            "Entity.effect" => {
                let (id, ticks, amp) = self.effect_args(args, span)?;
                f.cmd(
                    self.c
                        .ent_run(r, &cmd::effect_give("@s", &id, ticks, amp, false)),
                );
                Ok(())
            }
            "Entity.set_max_health" => {
                let hp = self.c.num(&lx!(self), need(0, "health")?)?;
                let h = self.names.sys("max_health");
                let has_call = hp.has_call();
                let mut em = self.emitter(has_call);
                em.store(f, &hp, &h);
                // The attribute's range; 0 health would kill it.
                let (lo, hi) = cmd::MAX_HEALTH_RANGE;
                f.cmd(cmd::when(
                    &cmd::matches(&h.name, &h.obj, &format!("..{}", lo - 1)),
                    &cmd::score_set(&h.name, &h.obj, lo),
                ));
                f.cmd(cmd::when(
                    &cmd::matches(&h.name, &h.obj, &format!("{}..", hi + 1)),
                    &cmd::score_set(&h.name, &h.obj, hi),
                ));
                let ctx = self.c.ent_context(r);
                for store in [cmd::store_max_health_self(), cmd::store_health_self()] {
                    f.cmd(format!(
                        "execute {ctx} {store} run scoreboard players get {} {}",
                        h.name, h.obj
                    ));
                }
                // Its boss bar counts hundredths of the new maximum.
                if let Some(bar) = self.c.bossbar_of(r) {
                    let h100 = self.names.sys("max_health100");
                    let ir = Ir::Arith(
                        ir::Arith::Mul,
                        Box::new(Ir::Score(h.clone(), Num::Int)),
                        Box::new(Ir::Const(100, Num::Int)),
                        Num::Int,
                    );
                    let mut em = self.emitter(false);
                    em.store(f, &ir, &h100);
                    f.cmd(format!(
                        "execute {} run scoreboard players get {} {}",
                        cmd::store_bossbar(&bar, "max"),
                        h100.name,
                        h100.obj
                    ));
                    f.cmd(format!(
                        "execute {} run scoreboard players get {} {}",
                        cmd::store_bossbar(&bar, "value"),
                        h100.name,
                        h100.obj
                    ));
                }
                Ok(())
            }
            "Entity.show_name" => {
                if let EntRef::One(p) | EntRef::Many(p, _) = r
                    && self.c.invisible(p)
                {
                    self.c.warn(
                        span,
                        "this mob is invisible, so its name never shows".into(),
                        Some(
                            "the game hides the name tag of an invisible mob; drop the \
                             `invisibility` effect to show it"
                                .into(),
                        ),
                    );
                }
                let pieces = self.c.text(&lx!(self), need(0, "name")?)?;
                let t = Piece::rich(&pieces)
                    .ok_or_else(|| Unsup::new(span, "a name with runtime values in it"))?;
                f.cmd(self.c.ent_run(r, &cmd::show_name_self(&t)));
                Ok(())
            }
            "Entity.teleport_to" | "Entity.walk_to" => {
                let to = need(0, "destination")?;
                // Something only known in the game (the attacker, one of a spawner's mobs): where it
                // is now.
                if let Some(at) = self.c.found_at_runtime(&lx!(self), to) {
                    if name == "Entity.walk_to" {
                        self.walks_at_once(span);
                    }
                    for c in self.c.teleport_to_ent(r, &at) {
                        f.cmd(c);
                    }
                    return Ok(());
                }
                let spots = match self.c.lower(&lx!(self), to)? {
                    RVal::Spots(s) => s,
                    RVal::Elem(p) => vec![self.c.stand_spot(&p)],
                    _ => return Err(Unsup::new(to.span, "this destination")),
                };
                if name == "Entity.walk_to" {
                    self.walks_at_once(span);
                }
                for c in self.c.teleport_cmds(r, &spots) {
                    f.cmd(c);
                }
                Ok(())
            }
            "Entity.look_at" => {
                let to = need(0, "place")?;
                if let Some(at) = self.c.found_at_runtime(&lx!(self), to) {
                    f.cmd(format!(
                        "execute {} at @s {} run {}",
                        self.c.ent_context(&at),
                        self.c.ent_context(r),
                        cmd::FACE_HERE
                    ));
                    return Ok(());
                }
                let p = self.c.elem_of(&lx!(self), to)?;
                let mut at = self.c.tree.center(&p);
                at[1] += 1.0;
                f.cmd(self.c.ent_run(r, &cmd::face(at)));
                Ok(())
            }
            _ => {
                let shown = match &call.kind {
                    ExprKind::Call(c, _) => self.c.src(c.span),
                    _ => name,
                };
                Err(Unsup::new(span, format!("`{shown}`")))
            }
        }
    }

    fn walks_at_once(&mut self, span: crate::syntax::source::Span) {
        self.c.warn(
            span,
            "not yet: `walk_to` moves the entity there at once (like `teleport_to`)".into(),
            Some("walking along a path isn't built yet".into()),
        );
    }

    fn registry_id(&mut self, e: &'a Expr, kind: RegistryKind) -> Result<String, Unsup> {
        match self.c.lower(&lx!(self), e)? {
            RVal::Const(Value::Id { kind: k, id }) if k == kind => Ok(if id.contains(':') {
                id
            } else {
                format!("minecraft:{id}")
            }),
            _ => Err(Unsup::new(e.span, "an id computed at runtime")),
        }
    }

    /// An optional real known when compiled (`ring: 12`): its value and expression, or `None`
    /// when left out or `none`.
    fn opt_real(&mut self, e: Option<&'a Expr>) -> Result<Option<(f64, &'a Expr)>, Unsup> {
        let Some(e) = e else {
            return Ok(None);
        };
        if matches!(self.c.lower(&lx!(self), e)?, RVal::Const(Value::None)) {
            return Ok(None);
        }
        Ok(Some((self.const_real(Some(e), 0.0)?, e)))
    }

    /// An `offset: vec(x, y, z)` argument in blocks (none: no offset).
    fn offset(&mut self, e: Option<&'a Expr>) -> Result<[f64; 3], Unsup> {
        let Some(e) = e else {
            return Ok([0.0; 3]);
        };
        match self.c.lower(&lx!(self), e)? {
            RVal::Const(Value::None) => Ok([0.0; 3]),
            RVal::Const(Value::Native { func, args }) if func == "vec" => {
                let mut out = [0.0; 3];
                for (o, (_, v)) in out.iter_mut().zip(&args) {
                    if let Value::Real(r) = v {
                        *o = f64::from(r.0) / 100.0;
                    }
                }
                Ok(out)
            }
            _ => Err(Unsup::new(e.span, "an offset computed at runtime")),
        }
    }

    fn const_real(&mut self, e: Option<&'a Expr>, default: f64) -> Result<f64, Unsup> {
        let Some(e) = e else {
            return Ok(default);
        };
        match self.c.num(&lx!(self), e)? {
            ir @ Ir::Const(..) => {
                let v = ir::widen(ir).as_const().unwrap_or(0);
                Ok(f64::from(v) / 100.0)
            }
            _ => Err(Unsup::new(
                e.span,
                "a volume, pitch or spread computed at runtime",
            )),
        }
    }

    fn const_int(&mut self, e: &'a Expr) -> Result<i32, Unsup> {
        match self.c.num(&lx!(self), e)? {
            Ir::Const(v, Num::Int) => Ok(v),
            _ => Err(Unsup::new(e.span, "a count computed at runtime")),
        }
    }
}

/// A relative coordinate's offset (`~` alone for none).
fn rel(v: f64) -> String {
    if v == 0.0 { String::new() } else { cmd::num(v) }
}
