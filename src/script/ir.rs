//! Runtime expressions: a small IR of scoreboard values, and the commands that compute it.
//!
//! Every runtime number is an `i32` score: `int` as is, `real` as hundredths (two-decimal
//! fixed point), `bool` as 0/1, an enum as its variant index. The operators compute exactly
//! what the compile-time evaluator does (`crate::expand::value::binary`), because the
//! language promises the same results at compile time and at runtime (docs/EXPANSION.md,
//! "Numbers"):
//!
//! - `+ - *` wrap at 32 bits; `/` floors and `%` is a floor modulo (scoreboard `/=`, `%=`);
//!   dividing by zero leaves the left operand (the scoreboard command fails), so every
//!   operation computes into a temporary that holds the left operand first.
//! - `int` meeting `real` is widened (×100). `real * int` and `real / int` multiply or
//!   divide the hundredths directly (exact).
//! - `real * real` follows the split contract: `x = 100·xw + xf`, `y = 100·yw + yf`, then
//!   `x·yw + xw·yf + floor(xf·yf / 100)` ([`crate::expand::value::real_mul_32`]).
//! - `real / real` is `100·q + floor(100·r / y)` with `q = x / y`, `r = x % y`; by zero it
//!   is `x`, like the evaluator's runtime rule.
//!
//! Constants fold with the evaluator's own operators, so folding can't disagree either.
//! `&&`, `||` and `if` evaluate both sides (only operands without side effects are lowered to
//! them, pure calls included for `&&` and `||`; see `lower.rs`).

use super::names::{Holder, Names};
use crate::check::types::EnumId;
use crate::datapack::{Function, ResourceId};
use crate::expand::value::{self, Fixed, Value};
use crate::syntax::ast::BinOp;
use crate::version::commands as cmd;

/// What a runtime number means.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Num {
    Int,
    /// Hundredths.
    Real,
    Bool,
    Enum(EnumId),
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Arith {
    Add,
    Sub,
    /// int * int, or real * int (hundredths times a plain int).
    Mul,
    /// int / int, or real / int.
    Div,
    Rem,
    /// real * real (the split contract).
    RealMul,
    /// real / real (the quotient-remainder contract).
    RealDiv,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Cmp {
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
}

/// A call of a user function that returns a value, made while computing an expression.
#[derive(Clone, PartialEq, Debug)]
pub struct CallIr {
    pub function: ResourceId,
    /// Param holders and the values they get.
    pub args: Vec<(Holder, Ir)>,
    pub ret: Holder,
    /// The function is pure (the checker's `FnReads`): calling it when the result isn't needed
    /// changes nothing.
    pub pure: bool,
}

/// Whose inventory an item check or change means (LANGUAGE.md §11).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Who {
    /// The player who caused the event (`@s`; nobody when the function runs as the server).
    Player,
    /// Every online player together.
    Party,
}

impl Who {
    fn selector(self) -> &'static str {
        match self {
            Who::Player => cmd::SELF,
            Who::Party => cmd::ALL_PLAYERS,
        }
    }
}

/// An item check or change on players' inventories (docs/SCRIPT.md, "Items"). `pred` is an
/// item predicate ([`cmd::item_predicate`]).
#[derive(Clone, PartialEq, Debug)]
pub enum Inv {
    /// How many matching items `who` carry, anywhere in their inventories (an int; the
    /// party's is the total).
    Count(Who, String),
    /// Whether the player holds a matching item in either hand (a bool).
    Holds(String),
    /// Takes `n` matching items, all or nothing; whether it took them (a bool). The party's
    /// take runs `helper` as the player who caused the event, then as each player in turn,
    /// each giving what they can until `n` are taken.
    Take {
        who: Who,
        pred: String,
        n: i32,
        helper: Option<ResourceId>,
    },
    /// Whether `execute <conditions> run ...` runs at least once (a bool): a check of the world
    /// (`if entity @e[...]`, `at <entity> as @a[distance=..10] if items ...`). The conditions
    /// may change the executor, so they are run on their own into a temporary. `seen`: how a
    /// reactive value reading it notices a change.
    Test { conds: String, seen: Seen },
    /// The result of `command` run under `execute <context>` (an int; 0 when the context finds
    /// nothing): `as <entity> run data get entity @s Health`.
    Query {
        context: String,
        command: String,
        seen: Seen,
    },
}

/// How a reactive value (docs/SCRIPT.md, "Reactive sources") notices that a check of the
/// world changed: through a source the runtime announces, or not at all (why, from the field
/// table: the checker's words).
#[derive(Clone, PartialEq, Debug)]
pub enum Seen {
    By(super::sources::Source),
    Not(crate::check::fields::Unseen),
}

/// Score holders the party's take hands to its helper: how many are still to take, and how
/// many this player gives. (`.` can't be in a function path or a name, so a holder with two
/// dots can't collide with a generated one.)
pub fn take_holders(names: &Names) -> (Holder, Holder) {
    (
        Holder {
            name: "#rml.take.rem".into(),
            obj: names.var_obj.clone(),
        },
        Holder {
            name: "#rml.take.got".into(),
            obj: names.var_obj.clone(),
        },
    )
}

/// The body of a party take's helper: run as one player, it takes `min(rem, what they carry)`
/// of `pred` and lowers `rem` by that. `clear` takes a literal count, so the amount is removed
/// in powers of two (`n` is the most a take asks for).
pub fn take_helper(names: &Names, pred: &str, n: i32) -> Function {
    let (rem, got) = take_holders(names);
    let mut f = Function::new();
    f.comment("party.take: take what this player can of what is still to take.");
    f.cmd(cmd::when(
        &cmd::matches(&rem.name, &rem.obj, "..0"),
        &cmd::return_value(0),
    ));
    f.cmd(cmd::store_result(
        &got.name,
        &got.obj,
        &cmd::count_items(cmd::SELF, pred),
    ));
    f.cmd(cmd::score_op(&got.name, &got.obj, "<", &rem.name, &rem.obj));
    f.cmd(cmd::score_op(
        &rem.name, &rem.obj, "-=", &got.name, &got.obj,
    ));
    let mut p = 1;
    while p <= n / 2 {
        p *= 2;
    }
    while p >= 1 {
        let at_least = cmd::matches(&got.name, &got.obj, &format!("{p}.."));
        f.cmd(cmd::when(&at_least, &cmd::clear_items(cmd::SELF, pred, p)));
        f.cmd(cmd::when(
            &at_least,
            &cmd::score_add(&got.name, &got.obj, -p),
        ));
        p /= 2;
    }
    f.cmd(cmd::return_value(1));
    f
}

#[derive(Clone, PartialEq, Debug)]
pub enum Ir {
    Const(i32, Num),
    Score(Holder, Num),
    /// An int as a real (×100).
    Widen(Box<Ir>),
    Neg(Box<Ir>),
    Not(Box<Ir>),
    Arith(Arith, Box<Ir>, Box<Ir>, Num),
    Cmp(Cmp, Box<Ir>, Box<Ir>),
    And(Box<Ir>, Box<Ir>),
    Or(Box<Ir>, Box<Ir>),
    If(Box<Ir>, Box<Ir>, Box<Ir>, Num),
    /// A uniform draw in `lo..=hi` (in the kind's units: hundredths for reals).
    Random(i32, i32, Num),
    /// `chance(p)`, `p` in hundredths.
    Chance(Box<Ir>),
    Call(Box<CallIr>, Num),
    /// An item check or change.
    Inv(Box<Inv>),
}

impl Ir {
    pub fn num(&self) -> Num {
        match self {
            Ir::Inv(i) => match **i {
                Inv::Count(..) | Inv::Query { .. } => Num::Int,
                _ => Num::Bool,
            },
            Ir::Const(_, n) | Ir::Score(_, n) | Ir::Random(_, _, n) | Ir::Call(_, n) => *n,
            Ir::Widen(_) => Num::Real,
            Ir::Neg(a) => a.num(),
            Ir::Not(_) | Ir::Cmp(..) | Ir::And(..) | Ir::Or(..) | Ir::Chance(_) => Num::Bool,
            Ir::Arith(_, _, _, n) | Ir::If(_, _, _, n) => *n,
        }
    }

    pub fn bool(b: bool) -> Ir {
        Ir::Const(i32::from(b), Num::Bool)
    }

    pub fn as_const(&self) -> Option<i32> {
        match self {
            Ir::Const(v, _) => Some(*v),
            _ => None,
        }
    }

    /// Whether computing it calls a user function or changes something (`party.take`), so
    /// it must run exactly where and when the source says.
    pub fn has_call(&self) -> bool {
        match self {
            Ir::Call(..) => true,
            Ir::Inv(i) => matches!(**i, Inv::Take { .. }),
            Ir::Const(..) | Ir::Score(..) | Ir::Random(..) => false,
            Ir::Widen(a) | Ir::Neg(a) | Ir::Not(a) | Ir::Chance(a) => a.has_call(),
            Ir::Arith(_, a, b, _) | Ir::Cmp(_, a, b) | Ir::And(a, b) | Ir::Or(a, b) => {
                a.has_call() || b.has_call()
            }
            Ir::If(c, a, b, _) => c.has_call() || a.has_call() || b.has_call(),
        }
    }

    /// Whether computing it does something besides: it calls a function that isn't pure, or takes
    /// items. Such a part may run only where the source says it runs.
    pub fn has_effect(&self) -> bool {
        match self {
            Ir::Call(c, _) => !c.pure || c.args.iter().any(|(_, a)| a.has_effect()),
            Ir::Inv(i) => matches!(**i, Inv::Take { .. }),
            Ir::Const(..) | Ir::Score(..) | Ir::Random(..) => false,
            Ir::Widen(a) | Ir::Neg(a) | Ir::Not(a) | Ir::Chance(a) => a.has_effect(),
            Ir::Arith(_, a, b, _) | Ir::Cmp(_, a, b) | Ir::And(a, b) | Ir::Or(a, b) => {
                a.has_effect() || b.has_effect()
            }
            Ir::If(c, a, b, _) => c.has_effect() || a.has_effect() || b.has_effect(),
        }
    }

    /// As a compile-time value (for folding with the evaluator's operators).
    fn value(&self) -> Option<Value> {
        match self {
            Ir::Const(v, Num::Int) => Some(Value::Int(*v)),
            Ir::Const(v, Num::Real) => Some(Value::Real(Fixed(*v))),
            Ir::Const(v, Num::Bool) => Some(Value::Bool(*v != 0)),
            _ => None,
        }
    }
}

fn from_value(v: &Value) -> Option<Ir> {
    match v {
        Value::Int(n) => Some(Ir::Const(*n, Num::Int)),
        Value::Real(x) => Some(Ir::Const(x.0, Num::Real)),
        Value::Bool(b) => Some(Ir::bool(*b)),
        _ => None,
    }
}

/// `int` to `real` where needed; anything else unchanged.
pub fn widen(a: Ir) -> Ir {
    match a {
        Ir::Const(v, Num::Int) => Ir::Const(v.wrapping_mul(100), Num::Real),
        a if a.num() == Num::Int => Ir::Widen(Box::new(a)),
        a => a,
    }
}

/// Converts `a` to the kind a target holds (`int` widens to `real`, as the checker allows).
pub fn coerce(a: Ir, to: Num) -> Ir {
    if to == Num::Real && a.num() == Num::Int {
        widen(a)
    } else {
        a
    }
}

/// `a op b` with the evaluator's typing: ints, reals (with int widening), bools and enums.
/// `Err` says why it can't run (e.g. `%` on reals, which the evaluator doesn't define).
pub fn binary(op: BinOp, a: Ir, b: Ir) -> Result<Ir, String> {
    use BinOp::*;
    if let (Some(x), Some(y)) = (a.value(), b.value())
        && op != Random
    {
        let zero = matches!(y, Value::Int(0) | Value::Real(Fixed(0)));
        if matches!(op, Div | Rem) && zero {
            // A known division by zero: the runtime leaves the left operand (widened when
            // the result is a real).
            return Ok(if b.num() == Num::Real { widen(a) } else { a });
        }
        if let Ok(v) = value::binary(op, &x, &y)
            && let Some(ir) = from_value(&v)
        {
            return Ok(ir);
        }
    }
    let (na, nb) = (a.num(), b.num());
    match op {
        And | Or => {
            if na != Num::Bool || nb != Num::Bool {
                return Err(format!("`{}` needs two bools", op.text()));
            }
            if let Some(x) = a.as_const() {
                // `true && b` is b, `false || b` is b, the others are decided.
                return Ok(if (x != 0) == (op == And) { b } else { a });
            }
            Ok(if op == And {
                Ir::And(Box::new(a), Box::new(b))
            } else {
                Ir::Or(Box::new(a), Box::new(b))
            })
        }
        Eq | Ne | Lt | Le | Gt | Ge => {
            let c = match op {
                Eq => Cmp::Eq,
                Ne => Cmp::Ne,
                Lt => Cmp::Lt,
                Le => Cmp::Le,
                Gt => Cmp::Gt,
                _ => Cmp::Ge,
            };
            let (a, b) = if na == Num::Real || nb == Num::Real {
                (widen(a), widen(b))
            } else {
                (a, b)
            };
            Ok(Ir::Cmp(c, Box::new(a), Box::new(b)))
        }
        Add | Sub | Mul | Div | Rem => {
            let num_ok = |n: Num| matches!(n, Num::Int | Num::Real);
            if !num_ok(na) || !num_ok(nb) {
                return Err(format!("`{}` needs numbers", op.text()));
            }
            let ar = match op {
                Add => Arith::Add,
                Sub => Arith::Sub,
                Mul => Arith::Mul,
                Div => Arith::Div,
                _ => Arith::Rem,
            };
            match (na, nb) {
                (Num::Int, Num::Int) => Ok(Ir::Arith(ar, Box::new(a), Box::new(b), Num::Int)),
                _ if op == Rem => Err("`%` on reals isn't defined (use ints)".into()),
                (Num::Real, Num::Int) if matches!(op, Mul | Div) => {
                    Ok(Ir::Arith(ar, Box::new(a), Box::new(b), Num::Real))
                }
                (Num::Int, Num::Real) if op == Mul => {
                    Ok(Ir::Arith(ar, Box::new(b), Box::new(a), Num::Real))
                }
                _ => {
                    let ar = match ar {
                        Arith::Mul => Arith::RealMul,
                        Arith::Div => Arith::RealDiv,
                        x => x,
                    };
                    Ok(Ir::Arith(
                        ar,
                        Box::new(widen(a)),
                        Box::new(widen(b)),
                        Num::Real,
                    ))
                }
            }
        }
        _ => Err(format!("`{}` can't run at runtime yet", op.text())),
    }
}

pub fn not(a: Ir) -> Ir {
    match a {
        Ir::Const(v, Num::Bool) => Ir::bool(v == 0),
        Ir::Not(x) => *x,
        a => Ir::Not(Box::new(a)),
    }
}

pub fn neg(a: Ir) -> Ir {
    match a {
        Ir::Const(v, n) => Ir::Const(v.wrapping_neg(), n),
        a => Ir::Neg(Box::new(a)),
    }
}

/// An operand: a literal or a score.
#[derive(Clone, PartialEq, Debug)]
pub enum Opnd {
    Const(i32),
    Score(Holder),
}

/// Emits the commands computing IR, into temporaries `#t<n>` (or the function's own when
/// [`Emitter::scope`] is set: values that must survive a call inside the expression).
pub struct Emitter<'n> {
    pub names: &'n Names,
    pub scope: Option<String>,
    next: usize,
}

impl<'n> Emitter<'n> {
    pub fn new(names: &'n Names) -> Emitter<'n> {
        Emitter {
            names,
            scope: None,
            next: 0,
        }
    }

    /// Temporaries of its own (`#<scope>.t<n>`) when what it computes calls a user function,
    /// whose body may use the shared ones (a pure function in a reactive value).
    pub fn calling<'i>(mut self, scope: &str, irs: impl IntoIterator<Item = &'i Ir>) -> Self {
        if irs.into_iter().any(Ir::has_call) {
            self.scope = Some(scope.to_string());
        }
        self
    }

    /// A fresh temporary.
    pub fn temp(&mut self) -> Holder {
        let h = self.names.temp(self.scope.as_deref(), self.next);
        self.next += 1;
        h
    }

    fn set(&self, f: &mut Function, h: &Holder, v: i32) {
        f.cmd(cmd::score_set(&h.name, &h.obj, v));
    }

    fn copy(&self, f: &mut Function, dst: &Holder, src: &Holder) {
        if dst != src {
            f.cmd(cmd::score_op(&dst.name, &dst.obj, "=", &src.name, &src.obj));
        }
    }

    fn op(&self, f: &mut Function, dst: &Holder, op: &str, src: &Holder) {
        f.cmd(cmd::score_op(&dst.name, &dst.obj, op, &src.name, &src.obj));
    }

    /// A score holding `o` (a temporary for a literal).
    fn score(&mut self, f: &mut Function, o: Opnd) -> Holder {
        match o {
            Opnd::Score(h) => h,
            Opnd::Const(v) => {
                let t = self.temp();
                self.set(f, &t, v);
                t
            }
        }
    }

    /// A temporary holding `v`.
    fn constant(&mut self, f: &mut Function, v: i32) -> Holder {
        self.score(f, Opnd::Const(v))
    }

    /// Computes `ir` into `dst`.
    pub fn store(&mut self, f: &mut Function, ir: &Ir, dst: &Holder) {
        match self.eval(f, ir) {
            Opnd::Const(v) => self.set(f, dst, v),
            Opnd::Score(h) => self.copy(f, dst, &h),
        }
    }

    /// `dst += v` (or `-=`), wrapping like the evaluator's `+`/`-`.
    pub fn add_to(&mut self, f: &mut Function, dst: &Holder, v: &Ir, sub: bool) {
        match self.eval(f, v) {
            Opnd::Const(c) if sub && c == i32::MIN => {
                // -MIN wraps to MIN: subtracting it adds it.
                f.cmd(cmd::score_add(&dst.name, &dst.obj, i32::MAX));
                f.cmd(cmd::score_add(&dst.name, &dst.obj, 1));
            }
            Opnd::Const(c) => {
                f.cmd(cmd::score_add(
                    &dst.name,
                    &dst.obj,
                    if sub { -c } else { c },
                ));
            }
            Opnd::Score(h) => self.op(f, dst, if sub { "-=" } else { "+=" }, &h),
        }
    }

    /// A score (or literal) holding the value of `ir`.
    pub fn eval(&mut self, f: &mut Function, ir: &Ir) -> Opnd {
        match ir {
            Ir::Const(v, _) => Opnd::Const(*v),
            Ir::Score(h, _) => Opnd::Score(h.clone()),
            Ir::Widen(a) => {
                let t = self.fresh(f, a);
                let c = self.constant(f, 100);
                self.op(f, &t, "*=", &c);
                Opnd::Score(t)
            }
            Ir::Neg(a) => {
                let x = self.eval(f, a);
                let x = self.score(f, x);
                let t = self.temp();
                self.set(f, &t, 0);
                self.op(f, &t, "-=", &x);
                Opnd::Score(t)
            }
            Ir::Arith(op, a, b, _) => Opnd::Score(self.arith(f, *op, a, b)),
            Ir::Not(_) | Ir::Cmp(..) | Ir::And(..) | Ir::Or(..) | Ir::Chance(_) => {
                let cond = self.cond(f, ir);
                let t = self.temp();
                f.cmd(cmd::store_success(&t.name, &t.obj, &cond));
                Opnd::Score(t)
            }
            Ir::If(c, a, b, _) => {
                let cond = self.cond(f, c);
                let (va, vb) = (self.eval(f, a), self.eval(f, b));
                let t = self.temp();
                match vb {
                    Opnd::Const(v) => self.set(f, &t, v),
                    Opnd::Score(h) => self.copy(f, &t, &h),
                }
                let then = match va {
                    Opnd::Const(v) => cmd::score_set(&t.name, &t.obj, v),
                    Opnd::Score(h) => cmd::score_op(&t.name, &t.obj, "=", &h.name, &h.obj),
                };
                f.cmd(cmd::when(&cond, &then));
                Opnd::Score(t)
            }
            Ir::Random(lo, hi, _) => {
                let t = self.temp();
                f.cmd(cmd::store_result(
                    &t.name,
                    &t.obj,
                    &cmd::random_value(*lo, *hi),
                ));
                Opnd::Score(t)
            }
            Ir::Call(call, _) => {
                self.call(f, call);
                Opnd::Score(call.ret.clone())
            }
            Ir::Inv(inv) => self.inv(f, inv),
        }
    }

    /// An item check or change (see [`Inv`]).
    fn inv(&mut self, f: &mut Function, inv: &Inv) -> Opnd {
        match inv {
            Inv::Count(who, pred) => {
                let t = self.temp();
                f.cmd(cmd::store_result(
                    &t.name,
                    &t.obj,
                    &cmd::count_items(who.selector(), pred),
                ));
                Opnd::Score(t)
            }
            Inv::Holds(pred) => {
                let t = self.temp();
                f.cmd(cmd::store_success(&t.name, &t.obj, &cmd::holds_item(pred)));
                Opnd::Score(t)
            }
            Inv::Test { conds, .. } => {
                let t = self.temp();
                self.set(f, &t, 0);
                f.cmd(format!(
                    "execute {conds} run {}",
                    cmd::score_set(&t.name, &t.obj, 1)
                ));
                Opnd::Score(t)
            }
            Inv::Query {
                context, command, ..
            } => {
                let t = self.temp();
                self.set(f, &t, 0);
                let ctx = if context.is_empty() {
                    String::new()
                } else {
                    format!("{context} ")
                };
                f.cmd(format!(
                    "execute {ctx}store result score {} {} run {command}",
                    t.name, t.obj
                ));
                Opnd::Score(t)
            }
            Inv::Take { n, .. } if *n <= 0 => Opnd::Const(1),
            Inv::Take {
                who,
                pred,
                n,
                helper,
            } => {
                // All or nothing: count first, take only if there are enough.
                let have = self.temp();
                f.cmd(cmd::store_result(
                    &have.name,
                    &have.obj,
                    &cmd::count_items(who.selector(), pred),
                ));
                let ok = self.temp();
                f.cmd(cmd::store_success(
                    &ok.name,
                    &ok.obj,
                    &cmd::matches(&have.name, &have.obj, &format!("{n}..")),
                ));
                let if_ok = cmd::matches(&ok.name, &ok.obj, "1");
                match (who, helper) {
                    (Who::Party, Some(h)) => {
                        let (rem, _) = take_holders(self.names);
                        f.cmd(cmd::when(&if_ok, &cmd::score_set(&rem.name, &rem.obj, *n)));
                        let run = cmd::call(&h.to_string());
                        // The player who caused the event gives first, then everyone in turn.
                        for sel in [cmd::SELF_PLAYER, cmd::ALL_PLAYERS] {
                            f.cmd(cmd::when(&format!("{if_ok} {}", cmd::as_each(sel)), &run));
                        }
                    }
                    _ => {
                        f.cmd(cmd::when(&if_ok, &cmd::clear_items(cmd::SELF, pred, *n)));
                    }
                }
                Opnd::Score(ok)
            }
        }
    }

    /// Calls a user function: every argument computed first, then copied into the params.
    pub fn call(&mut self, f: &mut Function, call: &CallIr) {
        self.set_args(f, &call.args, None);
        f.cmd(cmd::call(&call.function.to_string()));
    }

    /// Computes arguments, then copies them into the callee's params (each copy under
    /// `guard`, an `execute` condition, when given).
    pub fn set_args(&mut self, f: &mut Function, args: &[(Holder, Ir)], guard: Option<&str>) {
        let vals: Vec<Opnd> = args
            .iter()
            .enumerate()
            .map(|(i, (_, ir))| {
                let call_after = args[i + 1..].iter().any(|(_, later)| later.has_call());
                self.eval_before(f, ir, call_after)
            })
            .collect();
        for ((h, _), v) in args.iter().zip(vals) {
            let line = match v {
                Opnd::Const(c) => cmd::score_set(&h.name, &h.obj, c),
                Opnd::Score(s) => {
                    if &s == h {
                        continue;
                    }
                    cmd::score_op(&h.name, &h.obj, "=", &s.name, &s.obj)
                }
            };
            match guard {
                Some(g) => f.cmd(cmd::when(g, &line)),
                None => f.cmd(line),
            };
        }
    }

    /// [`Emitter::eval`], kept while another value is computed: when that one makes a call
    /// (`call_after`), a score the call may write (a function's result, which a second call of
    /// it replaces, or a state) is copied first.
    fn eval_before(&mut self, f: &mut Function, a: &Ir, call_after: bool) -> Opnd {
        match a {
            Ir::Call(..) | Ir::Score(..) if call_after => Opnd::Score(self.fresh(f, a)),
            _ => self.eval(f, a),
        }
    }

    /// A temporary holding `a` (always a fresh one, safe to change).
    pub fn fresh(&mut self, f: &mut Function, a: &Ir) -> Holder {
        let v = self.eval(f, a);
        let t = self.temp();
        match v {
            Opnd::Const(c) => self.set(f, &t, c),
            Opnd::Score(h) => self.copy(f, &t, &h),
        }
        t
    }

    fn arith(&mut self, f: &mut Function, op: Arith, a: &Ir, b: &Ir) -> Holder {
        match op {
            Arith::Add | Arith::Sub => {
                let t = self.fresh(f, a);
                match self.eval(f, b) {
                    Opnd::Const(c) => {
                        let c = if op == Arith::Sub {
                            c.wrapping_neg()
                        } else {
                            c
                        };
                        // `add`/`remove` wrap like `+=`; i32::MIN negated stays itself, which
                        // `remove 2147483648` handles.
                        if op == Arith::Sub && c == i32::MIN {
                            f.cmd(cmd::score_add(&t.name, &t.obj, i32::MAX));
                            f.cmd(cmd::score_add(&t.name, &t.obj, 1));
                        } else {
                            f.cmd(cmd::score_add(&t.name, &t.obj, c));
                        }
                    }
                    Opnd::Score(h) => {
                        self.op(f, &t, if op == Arith::Add { "+=" } else { "-=" }, &h)
                    }
                }
                t
            }
            Arith::Mul | Arith::Div | Arith::Rem => {
                let t = self.fresh(f, a);
                let y = self.eval(f, b);
                let y = self.score(f, y);
                let o = match op {
                    Arith::Mul => "*=",
                    Arith::Div => "/=",
                    _ => "%=",
                };
                self.op(f, &t, o, &y);
                t
            }
            Arith::RealMul => {
                // docs/EXPANSION.md "Numbers": x·yw + xw·yf + floor(xf·yf / 100).
                let x = self.eval(f, a);
                let x = self.score(f, x);
                let y = self.eval(f, b);
                let y = self.score(f, y);
                let c100 = self.constant(f, 100);
                let split = |e: &mut Self, f: &mut Function, v: &Holder| {
                    let w = e.temp();
                    e.copy(f, &w, v);
                    e.op(f, &w, "/=", &c100);
                    let fr = e.temp();
                    e.copy(f, &fr, v);
                    e.op(f, &fr, "%=", &c100);
                    (w, fr)
                };
                let (xw, xf) = split(self, f, &x);
                let (yw, yf) = split(self, f, &y);
                let t = self.temp();
                self.copy(f, &t, &x);
                self.op(f, &t, "*=", &yw);
                self.op(f, &xw, "*=", &yf);
                self.op(f, &xf, "*=", &yf);
                self.op(f, &xf, "/=", &c100);
                self.op(f, &t, "+=", &xw);
                self.op(f, &t, "+=", &xf);
                t
            }
            Arith::RealDiv => {
                // 100·(x / y) + floor(100·(x % y) / y); by zero: x.
                let x = self.eval(f, a);
                let x = self.score(f, x);
                let y = self.eval(f, b);
                let y = self.score(f, y);
                let c100 = self.constant(f, 100);
                let q = self.temp();
                self.copy(f, &q, &x);
                self.op(f, &q, "/=", &y);
                let r = self.temp();
                self.copy(f, &r, &x);
                self.op(f, &r, "%=", &y);
                self.op(f, &r, "*=", &c100);
                self.op(f, &r, "/=", &y);
                self.op(f, &q, "*=", &c100);
                self.op(f, &q, "+=", &r);
                f.cmd(cmd::when(
                    &cmd::matches(&y.name, &y.obj, "0"),
                    &cmd::score_op(&q.name, &q.obj, "=", &x.name, &x.obj),
                ));
                q
            }
        }
    }

    /// An `execute` condition (`if score ...`, possibly several) that holds iff `ir` is true.
    pub fn cond(&mut self, f: &mut Function, ir: &Ir) -> String {
        match ir {
            Ir::Const(v, _) => {
                // Constant conditions are decided by the caller; keep a valid condition.
                let t = self.constant(f, *v);
                cmd::matches(&t.name, &t.obj, "1")
            }
            Ir::Score(h, _) => cmd::matches(&h.name, &h.obj, "1"),
            Ir::Not(a) => match &**a {
                Ir::Score(h, _) => cmd::not_matches(&h.name, &h.obj, "1"),
                Ir::Inv(i) if matches!(**i, Inv::Holds(_)) => {
                    self.cond(f, a).replacen("if ", "unless ", 1)
                }
                a => {
                    let c = self.cond(f, a);
                    let t = self.temp();
                    f.cmd(cmd::store_success(&t.name, &t.obj, &c));
                    cmd::matches(&t.name, &t.obj, "0")
                }
            },
            Ir::Cmp(op, a, b) => {
                let x = self.eval_before(f, a, b.has_call());
                let y = self.eval(f, b);
                self.compare(f, *op, x, y)
            }
            Ir::And(a, b) => {
                let mut ca = self.cond(f, a);
                if b.has_call() {
                    // A call may write the scores `ca` reads (the result of a function both
                    // sides call), so it is decided before.
                    let t = self.temp();
                    f.cmd(cmd::store_success(&t.name, &t.obj, &ca));
                    ca = cmd::matches(&t.name, &t.obj, "1");
                }
                let cb = self.cond(f, b);
                format!("{ca} {cb}")
            }
            Ir::Or(a, b) => {
                let t = self.temp();
                self.set(f, &t, 0);
                let ca = self.cond(f, a);
                f.cmd(cmd::when(&ca, &cmd::score_set(&t.name, &t.obj, 1)));
                let cb = self.cond(f, b);
                f.cmd(cmd::when(&cb, &cmd::score_set(&t.name, &t.obj, 1)));
                cmd::matches(&t.name, &t.obj, "1")
            }
            Ir::Chance(p) => {
                let r = self.temp();
                f.cmd(cmd::store_result(
                    &r.name,
                    &r.obj,
                    &cmd::random_value(0, 99),
                ));
                let pv = self.eval(f, p);
                self.compare(f, Cmp::Lt, Opnd::Score(r), pv)
            }
            Ir::Inv(inv) => match &**inv {
                Inv::Holds(pred) => cmd::holds_item(pred),
                _ => self.is_one(f, ir),
            },
            other => self.is_one(f, other),
        }
    }

    /// The condition "`ir` computes to 1".
    fn is_one(&mut self, f: &mut Function, ir: &Ir) -> String {
        let v = self.eval(f, ir);
        let h = self.score(f, v);
        cmd::matches(&h.name, &h.obj, "1")
    }

    fn compare(&mut self, f: &mut Function, op: Cmp, x: Opnd, y: Opnd) -> String {
        match (x, y) {
            (Opnd::Score(h), Opnd::Const(c)) => range_cond(self, f, &h, op, c),
            (Opnd::Const(c), Opnd::Score(h)) => {
                let flipped = match op {
                    Cmp::Lt => Cmp::Gt,
                    Cmp::Le => Cmp::Ge,
                    Cmp::Gt => Cmp::Lt,
                    Cmp::Ge => Cmp::Le,
                    o => o,
                };
                range_cond(self, f, &h, flipped, c)
            }
            (x, y) => {
                let a = self.score(f, x);
                let b = self.score(f, y);
                let (neg, sym) = match op {
                    Cmp::Eq => (false, "="),
                    Cmp::Ne => (true, "="),
                    Cmp::Lt => (false, "<"),
                    Cmp::Le => (false, "<="),
                    Cmp::Gt => (false, ">"),
                    Cmp::Ge => (false, ">="),
                };
                let c = cmd::compare(&a.name, &a.obj, sym, &b.name, &b.obj);
                if neg {
                    c.replacen("if ", "unless ", 1)
                } else {
                    c
                }
            }
        }
    }
}

/// `h op c` as a `matches` range.
fn range_cond(e: &mut Emitter<'_>, f: &mut Function, h: &Holder, op: Cmp, c: i32) -> String {
    let range = match op {
        Cmp::Eq | Cmp::Ne => Some(c.to_string()),
        Cmp::Lt => c.checked_sub(1).map(|v| format!("..{v}")),
        Cmp::Le => Some(format!("..{c}")),
        Cmp::Gt => c.checked_add(1).map(|v| format!("{v}..")),
        Cmp::Ge => Some(format!("{c}..")),
    };
    match range {
        Some(r) if op == Cmp::Ne => cmd::not_matches(&h.name, &h.obj, &r),
        Some(r) => cmd::matches(&h.name, &h.obj, &r),
        // `< i32::MIN` or `> i32::MAX`: never true.
        None => {
            let t = e.temp();
            f.cmd(cmd::score_set(&t.name, &t.obj, 0));
            cmd::matches(&t.name, &t.obj, "1")
        }
    }
}

#[cfg(test)]
mod tests;
