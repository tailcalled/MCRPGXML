//! Expressions, and the values expansion computed ("residuals"), become ops of the block being
//! built (one front door for both, with two thin readers: [`Src`]).
//!
//! Strictly left to right: each name is read where it is reached (a [`Op::Load`] there), each call
//! made there, so `x += f()` is `x = x + f()` and a text shows each value as it is when reached.
//! `&&`, `||`, `??`, `if` and `|` compute only the side they need: a side whose ops have no effect
//! is computed as it stands (both sides, combined by one op), one with effects (a call, a take, a
//! draw) gets blocks of its own.
//!
//! Names come from the checker's tables, never re-resolved: a component's `state` is its
//! instance's score; a param or property is the value expansion computed for this instance (a
//! constant, or a residual reading state); a `ref` or `#id` is an element, known when compiled; a
//! function's element params are fixed per unit. What the runtime can't hold yet (text state,
//! lists...) is an [`Unsup`], which makes the statement using it a warning.
//!
//! Numbers compute exactly what the compile-time evaluator does (`crate::expand::value::binary`):
//! constants fold with its own operators, an `int` meeting a `real` is widened (×100, wrapping),
//! and the printer's recipes are the contract of docs/EXPANSION.md, "Numbers".

use super::text::Piece;
use super::{Arg, Arith, Cmp, End, Fb, Local, Num, Op, Picked, Reg, Seen, Who};
use crate::check::fields::Unseen;
use crate::check::types::{CompId, FnRef, Ty};
use crate::check::{CallInfo, Conversion, NameRef};
use crate::datapack::ResourceId;
use crate::expand::value::{self, Fixed, Residual, Target, Value};
use crate::expand::{Kind, Path, PropKey};
use crate::script::entities::{Alive, EntRef, Place};
use crate::script::names::Holder;
use crate::script::sources::Source;
use crate::script::{Compiler, MemberRef, Slot, UnitKey, Unsup};
use crate::syntax::ast::{self, BinOp, Expr, ExprKind, StrPart, UnOp};
use crate::syntax::source::{FileId, Span};
use crate::version::commands::{self as cmd, ItemMatch};
use crate::version::registries::RegistryKind;

/// A call's arguments as written: the param each fills, and the expression.
pub type Written<'e> = Vec<(usize, &'e Expr)>;

/// How deep `let` members may read each other (a guard against one reading itself).
const MAX_LET_DEPTH: u32 = 16;

/// What an expression lowers to.
#[derive(Clone, PartialEq, Debug)]
pub enum V {
    Num(Arg, Num),
    Text(Vec<Piece>),
    /// An element, by path (compile time).
    Elem(Path),
    Party,
    Player,
    /// Anything else known at compile time: durations, ids, items, events, `none`.
    Const(Value),
    /// Players near a place (`party.near(boss, 24)`): its radius.
    Near(Place, u32),
    /// The players inside an element's box (`party.inside(hall)`).
    Inside(Path),
    /// Spots to choose one of at runtime (`room.random_edge()`).
    Spots(Vec<[f64; 3]>),
    /// Any entity or none (an `Entity?` param): its id's score, 0 for none.
    AnyEnt(Holder),
    /// A number that may be none: whether it is there (a bool), and its value when it is.
    Opt(Arg, Arg, Num),
    /// A player chosen at runtime (`party.random()`).
    Picked(Picked),
    /// The room a player is in now (`player.room`, `by.room`): the `execute` subcommands running
    /// as that entity, whose room id is its `<ns>.room` score (none: unset).
    RoomOf(String),
}

impl V {
    pub fn bool(b: bool) -> V {
        V::Num(Arg::Const(i32::from(b)), Num::Bool)
    }

    pub fn konst(&self) -> Option<i32> {
        match self {
            V::Num(Arg::Const(c), _) => Some(*c),
            _ => None,
        }
    }
}

/// What is lowered: source, or a value expansion computed.
#[derive(Clone, Copy)]
pub enum Src<'e> {
    Expr(&'e Expr),
    Res(&'e Residual, Span),
}

/// The item built-ins (LANGUAGE.md §11): checks and takes on players' inventories.
pub fn is_item_fn(name: &str) -> bool {
    matches!(
        name,
        "Party.has"
            | "Party.count"
            | "Party.take"
            | "Player.has"
            | "Player.holds"
            | "Player.count"
            | "Player.take"
    )
}

/// The value inside any `x?` (`by` in `by?`): what lowers, while the chain or call around it
/// tests its presence.
pub fn strip_opt(e: &Expr) -> &Expr {
    match &e.kind {
        ExprKind::Opt(x) => strip_opt(x),
        _ => e,
    }
}

/// `true` if a `execute` condition only tests (no `as`, `at`...): it may be fused into the
/// command that uses it, which then still runs as and where it did.
pub fn plain_test(conds: &str) -> bool {
    let words: Vec<&str> = conds.split_whitespace().collect();
    let first = words.first().copied();
    matches!(first, Some("if" | "unless"))
        && !words.iter().any(|w| {
            matches!(
                *w,
                "as" | "at"
                    | "positioned"
                    | "on"
                    | "in"
                    | "store"
                    | "rotated"
                    | "facing"
                    | "align"
                    | "anchored"
                    | "summon"
            )
        })
}

/// A constant's value for folding with the evaluator.
fn const_value(c: i32, n: Num) -> Option<Value> {
    match n {
        Num::Int => Some(Value::Int(c)),
        Num::Real => Some(Value::Real(Fixed(c))),
        Num::Bool => Some(Value::Bool(c != 0)),
        Num::Enum(_) => None,
    }
}

fn from_value(v: &Value) -> Option<(i32, Num)> {
    match v {
        Value::Int(n) => Some((*n, Num::Int)),
        Value::Real(x) => Some((x.0, Num::Real)),
        Value::Bool(b) => Some((i32::from(*b), Num::Bool)),
        _ => None,
    }
}

// --- arithmetic --------------------------------------------------------------------------------

impl Fb {
    /// A new register computed by `op` (given the register).
    pub fn emit(&mut self, num: Num, op: impl FnOnce(Reg) -> Op) -> Arg {
        let r = self.reg(num);
        self.op(op(r));
        Arg::Reg(r)
    }

    /// `int` to `real` (×100, wrapping like the evaluator's widening); others unchanged.
    pub fn widen(&mut self, a: Arg, n: Num) -> Arg {
        if n != Num::Int {
            return a;
        }
        match a {
            Arg::Const(c) => Arg::Const(c.wrapping_mul(100)),
            a => self.emit(Num::Real, |r| Op::Math(r, Arith::Mul, a, Arg::Const(100))),
        }
    }

    /// `a` as a place of kind `to` holds it (`int` widens to `real`).
    pub fn coerce(&mut self, a: Arg, n: Num, to: Num) -> Arg {
        if to == Num::Real { self.widen(a, n) } else { a }
    }

    pub fn not(&mut self, a: Arg) -> Arg {
        match a {
            Arg::Const(c) => Arg::Const(i32::from(c == 0)),
            a => self.emit(Num::Bool, |r| Op::Not(r, a)),
        }
    }

    pub fn neg(&mut self, a: Arg, n: Num) -> Arg {
        match a {
            Arg::Const(c) => Arg::Const(c.wrapping_neg()),
            a => self.emit(n, |r| Op::Math(r, Arith::Sub, Arg::Const(0), a)),
        }
    }

    pub fn cmp(&mut self, c: Cmp, a: Arg, b: Arg) -> Arg {
        if let (Arg::Const(x), Arg::Const(y)) = (a, b) {
            return Arg::Const(i32::from(c.holds(x, y)));
        }
        self.emit(Num::Bool, |r| Op::Cmp(r, c, a, b))
    }

    /// `x c y` for an int `x` and a real `y` (hundredths), exactly as the evaluator compares them
    /// (`x * 100` without wrapping): with `y = 100q + r`, `0 <= r < 100`, `100x < y` is
    /// `x < q + (r > 0)` and `100x <= y` is `x <= q` (`q + 1` can't overflow).
    pub fn cmp_int_real(&mut self, c: Cmp, x: Arg, y: Arg) -> Arg {
        if let Arg::Const(k) = x {
            // A known int: `100k` either fits (compare the hundredths) or is beyond every real.
            return match k.checked_mul(100) {
                Some(h) => self.cmp(c, Arg::Const(h), y),
                None => Arg::Const(i32::from(c.holds(k.signum(), 0))),
            };
        }
        let (q, r) = match y {
            Arg::Const(v) => {
                let v = i64::from(v);
                (
                    Arg::Const(v.div_euclid(100) as i32),
                    Arg::Const(v.rem_euclid(100) as i32),
                )
            }
            y => {
                let q = self.emit(Num::Int, |t| Op::Math(t, Arith::Div, y, Arg::Const(100)));
                let h = self.emit(Num::Int, |t| Op::Math(t, Arith::Mul, q, Arg::Const(100)));
                let r = self.emit(Num::Int, |t| Op::Math(t, Arith::Sub, y, h));
                (q, r)
            }
        };
        match c {
            Cmp::Le | Cmp::Gt => self.cmp(c, x, q),
            Cmp::Lt | Cmp::Ge => {
                let up = match (q, r) {
                    (Arg::Const(q), Arg::Const(r)) => Arg::Const(q + i32::from(r > 0)),
                    (q, r) => {
                        let pos = self.cmp(Cmp::Gt, r, Arg::Const(0));
                        self.emit(Num::Int, |t| Op::Math(t, Arith::Add, q, pos))
                    }
                };
                self.cmp(c, x, up)
            }
            Cmp::Eq | Cmp::Ne => {
                let whole = self.cmp(Cmp::Eq, r, Arg::Const(0));
                let same = self.cmp(Cmp::Eq, x, q);
                let eq = self.and(whole, same);
                if c == Cmp::Eq { eq } else { self.not(eq) }
            }
        }
    }

    pub fn and(&mut self, a: Arg, b: Arg) -> Arg {
        match (a, b) {
            (Arg::Const(0), _) | (_, Arg::Const(0)) => Arg::Const(0),
            (Arg::Const(_), x) | (x, Arg::Const(_)) => x,
            _ => self.emit(Num::Bool, |r| Op::And(r, a, b)),
        }
    }

    pub fn or(&mut self, a: Arg, b: Arg) -> Arg {
        match (a, b) {
            (Arg::Const(c), _) | (_, Arg::Const(c)) if c != 0 => Arg::Const(1),
            (Arg::Const(_), x) | (x, Arg::Const(_)) => x,
            _ => self.emit(Num::Bool, |r| Op::Or(r, a, b)),
        }
    }

    pub fn select(&mut self, c: Arg, x: Arg, y: Arg, n: Num) -> Arg {
        match c {
            Arg::Const(0) => y,
            Arg::Const(_) => x,
            _ if x == y => x,
            _ => self.emit(n, |r| Op::Select(r, c, x, y)),
        }
    }

    /// `a op b` (not `&&`, `||`, `??`) with the evaluator's typing.
    pub fn binary(
        &mut self,
        op: BinOp,
        a: (Arg, Num),
        b: (Arg, Num),
    ) -> Result<(Arg, Num), String> {
        use BinOp::*;
        let ((x, na), (y, nb)) = (a, b);
        if let (Arg::Const(cx), Arg::Const(cy)) = (x, y)
            && let (Some(vx), Some(vy)) = (const_value(cx, na), const_value(cy, nb))
        {
            {
                let zero = matches!(vy, Value::Int(0) | Value::Real(Fixed(0)));
                if matches!(op, Div | Rem) && zero {
                    // A known division by zero: the runtime leaves the left side (widened when
                    // the result is a real).
                    let real = na == Num::Real || nb == Num::Real;
                    return Ok(if real {
                        (self.widen(x, na), Num::Real)
                    } else {
                        (x, na)
                    });
                }
                if let Ok(v) = value::binary(op, &vx, &vy)
                    && let Some((c, n)) = from_value(&v)
                {
                    return Ok((Arg::Const(c), n));
                }
            }
        }
        match op {
            Eq | Ne | Lt | Le | Gt | Ge => {
                let c = match op {
                    Eq => Cmp::Eq,
                    Ne => Cmp::Ne,
                    Lt => Cmp::Lt,
                    Le => Cmp::Le,
                    Gt => Cmp::Gt,
                    _ => Cmp::Ge,
                };
                // As the checker types them: `<`, `>`, `<=`, `>=` widen the int side (×100,
                // wrapping); `==` and `!=` compare an int with a real exactly (the evaluator's
                // own comparison).
                let ordering = !matches!(c, Cmp::Eq | Cmp::Ne);
                match (na, nb) {
                    (Num::Int, Num::Real) if !ordering => {
                        Ok((self.cmp_int_real(c, x, y), Num::Bool))
                    }
                    (Num::Real, Num::Int) if !ordering => {
                        Ok((self.cmp_int_real(c.flip(), y, x), Num::Bool))
                    }
                    (Num::Int, Num::Real) | (Num::Real, Num::Int) => {
                        let (x, y) = (self.widen(x, na), self.widen(y, nb));
                        Ok((self.cmp(c, x, y), Num::Bool))
                    }
                    _ => Ok((self.cmp(c, x, y), Num::Bool)),
                }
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
                if (na, nb) == (Num::Int, Num::Int) {
                    return Ok((self.emit(Num::Int, |r| Op::Math(r, ar, x, y)), Num::Int));
                }
                if op == Rem {
                    return Err("`%` on reals isn't defined (use ints)".into());
                }
                // `real * int` and `real / int` with a known int that widens without wrapping are
                // exact on the hundredths directly.
                let small = |c: i32| c.checked_mul(100).is_some();
                match (na, nb, y, x) {
                    (Num::Real, Num::Int, Arg::Const(c), _)
                        if matches!(op, Mul | Div) && small(c) =>
                    {
                        return Ok((self.emit(Num::Real, |r| Op::Math(r, ar, x, y)), Num::Real));
                    }
                    (Num::Int, Num::Real, _, Arg::Const(c)) if op == Mul && small(c) => {
                        return Ok((
                            self.emit(Num::Real, |r| Op::Math(r, Arith::Mul, y, x)),
                            Num::Real,
                        ));
                    }
                    _ => {}
                }
                let (x, y) = (self.widen(x, na), self.widen(y, nb));
                let ar = match ar {
                    Arith::Mul => Arith::RealMul,
                    Arith::Div => Arith::RealDiv,
                    a => a,
                };
                Ok((self.emit(Num::Real, |r| Op::Math(r, ar, x, y)), Num::Real))
            }
            _ => Err(format!("`{}` can't run at runtime yet", op.text())),
        }
    }
}

// --- lowering ----------------------------------------------------------------------------------

impl<'a> Compiler<'a> {
    pub fn name_ref(&self, file: FileId, e: &Expr) -> Option<&'a NameRef> {
        let ck: &'a crate::check::Checked = self.ck;
        ck.table(file).names.get(&e.id)
    }

    pub fn src(&self, span: Span) -> &'a str {
        let ck: &'a crate::check::Checked = self.ck;
        let f = ck.program.sources.get(span.file);
        f.text
            .get(span.start as usize..span.end as usize)
            .unwrap_or("")
    }

    /// The element an expression names, at compile time.
    pub fn elem_of(&self, lx: &super::Lx<'_>, e: &Expr) -> Result<Path, Unsup> {
        let not = || Unsup::new(e.span, format!("`{}` as an element", self.src(e.span)));
        match &e.kind {
            ExprKind::Paren(x) | ExprKind::Opt(x) => self.elem_of(lx, x),
            ExprKind::Name(n) => match self.name_ref(lx.file, e) {
                Some(NameRef::Local) => match lx.local(&n.name) {
                    Some(Local::Elem(p) | Local::Ent(p, _)) => Ok(p.clone()),
                    _ => Err(not()),
                },
                Some(NameRef::Ref(_, r)) => self.tree.ref_node(lx.inst, r).ok_or_else(not),
                Some(NameRef::Native(b)) if b == "here" => Ok(lx.inst.clone()),
                // A component type before a `pub static` member (`note.tally()`): its static
                // members live at its static path, which its first instance stands in for.
                Some(NameRef::Type(c)) => {
                    let at = crate::expand::static_path(self.ck, *c);
                    if self.tree.node(&at).is_some() {
                        Ok(at)
                    } else {
                        Err(Unsup::new(
                            e.span,
                            format!(
                                "`{}`'s static members: the map places no `{0}`, so they aren't compiled",
                                n.name
                            ),
                        ))
                    }
                }
                Some(NameRef::Param(_, p)) => self.param_elem(lx.inst, p).ok_or_else(not),
                _ => Err(not()),
            },
            ExprKind::Id(i) => self.tree.id(&i.name).ok_or_else(not),
            ExprKind::Member(base, m) => match self.name_ref(lx.file, e) {
                Some(NameRef::Inner(..)) => {
                    let q = self.elem_of(lx, base)?;
                    self.tree.inner(&q, &m.name).ok_or_else(not)
                }
                // The room an entity was placed in.
                Some(NameRef::Native(f)) if f == "Entity.room" => {
                    let x = self.elem_of(lx, base)?;
                    self.room_of(&x).ok_or_else(not)
                }
                _ => Err(not()),
            },
            _ => Err(not()),
        }
    }

    /// The element the param `name` of component instance `inst` was given.
    pub fn param_elem(&self, inst: &Path, name: &str) -> Option<Path> {
        match &self.tree.node(inst)?.attr(name)?.value {
            Value::Ref(t) => self.tree.target(t),
            _ => None,
        }
    }

    /// Runs `f` with the builder lowering in another instance and file, with an empty scope (a
    /// `let` member read elsewhere, a param's default), and puts the builder back.
    fn elsewhere<T>(
        &mut self,
        b: &mut Fb,
        inst: &Path,
        file: FileId,
        f: impl FnOnce(&mut Self, &mut Fb) -> T,
    ) -> T {
        let inst = std::mem::replace(&mut b.inst, inst.clone());
        let file = std::mem::replace(&mut b.file, file);
        let scope = std::mem::take(&mut b.scope);
        let r = f(self, b);
        b.inst = inst;
        b.file = file;
        b.scope = scope;
        r
    }

    /// The unit a user-function call runs, and its arguments as written: the param each fills,
    /// and the expression.
    pub fn user_call_key<'e>(
        &self,
        lx: &super::Lx<'_>,
        callee: &Expr,
        args: &'e [ast::Arg],
        info: &CallInfo,
    ) -> Result<(UnitKey, Written<'e>), Unsup> {
        let FnRef::User(comp, name) = &info.target else {
            return Err(Unsup::new(callee.span, "this call"));
        };
        let inst = match &callee.kind {
            ExprKind::Name(_) => lx.inst.clone(),
            ExprKind::Member(base, _) => {
                let p = self.elem_of(lx, base)?;
                // The ref names the component's placement (the component node).
                if self.comp_of(&p) == Some(*comp) {
                    p
                } else {
                    return Err(Unsup::new(
                        callee.span,
                        format!("calling `{}` on this element", self.src(callee.span)),
                    ));
                }
            }
            _ => return Err(Unsup::new(callee.span, "this call")),
        };
        if self.comp_of(&inst) != Some(*comp) {
            return Err(Unsup::new(callee.span, "this call"));
        }
        let member = MemberRef::Fn(name.clone());
        let decl = self
            .decl(&inst, &member)
            .ok_or_else(|| Unsup::new(callee.span, "this call"))?;
        let written: Vec<(usize, &'e Expr)> = args
            .iter()
            .zip(&info.args)
            .map(|(a, &i)| (i, &a.value))
            .collect();
        let mut elems = Vec::new();
        for (i, p) in decl.params.iter().enumerate() {
            if crate::script::is_elem_param(&self.ty(decl.file, &p.ty)) {
                match written.iter().find(|(j, _)| *j == i) {
                    Some((_, a)) => elems.push(self.elem_of(lx, a)?),
                    None => {
                        return Err(Unsup::new(
                            callee.span,
                            format!("a default for the element param `{}`", p.name.name),
                        ));
                    }
                }
            }
        }
        Ok((
            self.canon(UnitKey {
                inst,
                member,
                elems,
            }),
            written,
        ))
    }

    /// The values a unit's number params get: the arguments in the order they are written, then
    /// the defaults of those left out (computed in the callee's component).
    pub fn bind_args(
        &mut self,
        b: &mut Fb,
        key: &UnitKey,
        written: &[(usize, &Expr)],
        span: Span,
    ) -> Result<Vec<(Holder, Arg)>, Unsup> {
        let unit = self
            .unit(key)
            .ok_or_else(|| Unsup::new(span, "this call"))?;
        let decl = self
            .decl(&key.inst, &key.member)
            .ok_or_else(|| Unsup::new(span, "this call"))?;
        // What each param gets: a value, or `None` for those passed by name (entities).
        let mut got: Vec<Option<Vec<(Holder, Arg)>>> = vec![None; unit.params.len()];
        let mut order: Vec<usize> = written.iter().map(|(i, _)| *i).collect();
        let rest: Vec<usize> = (0..unit.params.len())
            .filter(|i| !order.contains(i))
            .collect();
        order.extend(rest);
        for i in order {
            let Some((pname, slot)) = unit.params.get(i) else {
                continue;
            };
            let arg = written.iter().find(|(j, _)| *j == i).map(|(_, e)| *e);
            let default = decl.params.get(i).and_then(|p| p.default.as_ref());
            let v: Vec<(Holder, Arg)> = match slot {
                Slot::Elem => Vec::new(),
                // The same entity the caller has (one of a spawner's mobs, in its handler).
                Slot::Ent(h) => {
                    let src = arg.and_then(|a| match &strip_opt(a).kind {
                        ExprKind::Name(n) => match b.local(&n.name) {
                            Some(Local::Ent(_, src)) => Some(src.clone()),
                            _ => None,
                        },
                        _ => None,
                    });
                    let Some(src) = src else {
                        return Err(Unsup::new(
                            span,
                            format!("passing `{pname}` (one of a spawner's mobs) from here"),
                        ));
                    };
                    let r = b.emit(Num::Int, |r| Op::Load(r, src));
                    vec![(h.clone(), r)]
                }
                // The same entity (or none) the caller has.
                Slot::AnyEnt(h) => {
                    let src = arg.and_then(|a| match &strip_opt(a).kind {
                        ExprKind::Name(n) => match b.local(&n.name) {
                            Some(Local::AnyEnt(src)) => Some(Some(src.clone())),
                            _ => None,
                        },
                        ExprKind::None => Some(None),
                        _ => None,
                    });
                    let v = match src {
                        Some(Some(src)) => b.emit(Num::Int, |r| Op::Load(r, src)),
                        Some(None) => Arg::Const(0),
                        None => {
                            return Err(Unsup::new(
                                span,
                                format!("passing `{pname}` (an `Entity?`) from here"),
                            ));
                        }
                    };
                    vec![(h.clone(), v)]
                }
                Slot::Var(h, num) => {
                    let (a, n) = match (arg, default) {
                        (Some(a), _) => self.num(b, a)?,
                        (None, Some(d)) => {
                            let (inst, file) = (key.inst.clone(), decl.file);
                            self.elsewhere(b, &inst, file, |c, b| c.num(b, d))?
                        }
                        (None, None) => {
                            return Err(Unsup::new(span, format!("a missing argument `{pname}`")));
                        }
                    };
                    vec![(h.clone(), b.coerce(a, n, *num))]
                }
                // One left out is none.
                Slot::OptVar(h, set, num) => {
                    let (v, at) = match (arg, default) {
                        (Some(a), _) => (self.lower(b, a)?, a.span),
                        (None, Some(d)) => {
                            let (inst, file) = (key.inst.clone(), decl.file);
                            (
                                self.elsewhere(b, &inst, file, |c, b| c.lower(b, d))?,
                                d.span,
                            )
                        }
                        (None, None) => (V::Const(Value::None), span),
                    };
                    let (p, x, n) = opt_parts(&v)
                        .ok_or_else(|| Unsup::new(at, format!("passing `{pname}` this value")))?;
                    let x = b.coerce(x, n, *num);
                    vec![(h.clone(), x), (set.clone(), p)]
                }
                // The call runs as the caller, so the player passed must be the one it runs as:
                // `player` (a `player?` argument made the call conditional already).
                Slot::Player => {
                    let ok = match arg {
                        Some(a) => matches!(self.lower(b, strip_opt(a))?, V::Player),
                        None => false,
                    };
                    if !ok {
                        return Err(Unsup::new(
                            span,
                            format!("passing `{pname}` (a `Player`) other than `player`"),
                        ));
                    }
                    Vec::new()
                }
                Slot::Other(t) => {
                    if arg.is_some() {
                        return Err(Unsup::new(span, format!("passing a `{t}` to a function")));
                    }
                    Vec::new()
                }
            };
            got[i] = Some(v);
        }
        Ok(got.into_iter().flatten().flatten().collect())
    }

    /// Lowers to a runtime number. An optional one is only accepted where the checker knows it
    /// is there (narrowed), so its value is what counts.
    pub fn num(&mut self, b: &mut Fb, e: &Expr) -> Result<(Arg, Num), Unsup> {
        match self.lower(b, e)? {
            V::Num(a, n) | V::Opt(_, a, n) => Ok((a, n)),
            _ => Err(Unsup::new(
                e.span,
                format!("`{}` as a number", self.src(e.span)),
            )),
        }
    }

    /// Lowers to a bool.
    pub fn cond(&mut self, b: &mut Fb, e: &Expr) -> Result<Arg, Unsup> {
        Ok(self.num(b, e)?.0)
    }

    /// Lowers to text pieces.
    pub fn text(&mut self, b: &mut Fb, e: &Expr) -> Result<Vec<Piece>, Unsup> {
        let v = self.lower(b, e)?;
        self.v_text(v, e.span)
    }

    /// `e`'s value, where the checker knows an optional number is there (narrowed): the number.
    fn settled(&self, file: FileId, e: &Expr, v: V) -> V {
        match (v, self.ck.table(file).expr_types.get(&e.id)) {
            (V::Opt(_, a, n), Some(t)) if !matches!(t, Ty::Opt(_)) => V::Num(a, n),
            (v, _) => v,
        }
    }

    pub fn lower_src(&mut self, b: &mut Fb, s: Src<'_>) -> Result<V, Unsup> {
        match s {
            Src::Expr(e) => {
                let v = self.lower(b, e)?;
                Ok(self.settled(b.file, e, v))
            }
            Src::Res(r, span) => self.residual(b, r, span),
        }
    }

    pub fn v_text(&self, v: V, span: Span) -> Result<Vec<Piece>, Unsup> {
        match v {
            V::Text(p) => Ok(p),
            // An optional one only gets here where the checker knows it is there.
            V::Num(a, n) | V::Opt(_, a, n) => Ok(vec![match n {
                Num::Enum(en) => {
                    let words = self.ck.env.enums[en.0 as usize].variants.clone();
                    match a {
                        Arg::Const(i) => {
                            Piece::Lit(words.get(i as usize).cloned().unwrap_or_default())
                        }
                        a => Piece::Word(a, words),
                    }
                }
                n => Piece::of_num(a, n),
            }]),
            V::Const(Value::Rich(r)) => Ok(Piece::of_rich(&r)),
            V::Const(v) => Ok(vec![Piece::Lit(v.to_text())]),
            _ => Err(Unsup::new(span, "this value as text")),
        }
    }

    pub fn lower(&mut self, b: &mut Fb, e: &Expr) -> Result<V, Unsup> {
        // A member access or call that may not run (docs/CHECKER.md, "Optional values"): its
        // value is there only when what it tests is.
        let guarded = self.ck.table(b.file).guarded.contains(&e.id);
        let present = if guarded {
            Some(self.presence(b, e)?)
        } else {
            None
        };
        let v = match present {
            Some(Arg::Const(0)) => V::Const(Value::None),
            _ => match self.lower_inner(b, e)? {
                V::Num(a, n) => match present {
                    Some(p @ Arg::Reg(_)) => V::Opt(p, a, n),
                    _ => V::Num(a, n),
                },
                v => v,
            },
        };
        Ok(match (self.ck.table(b.file).conversions.get(&e.id), v) {
            (Some(Conversion::IntToReal), V::Num(a, n)) => V::Num(b.widen(a, n), Num::Real),
            (Some(Conversion::IntToReal), V::Opt(p, a, n)) => V::Opt(p, b.widen(a, n), Num::Real),
            (_, v) => v,
        })
    }

    /// Whether a guarded chain runs: every value it tests is there (the `x` of each `x?` before
    /// `.` or among a call's arguments, and the optional a read reads through).
    pub fn presence(&mut self, b: &mut Fb, e: &Expr) -> Result<Arg, Unsup> {
        fn tests<'e>(
            guarded: &std::collections::BTreeSet<ast::NodeId>,
            e: &'e Expr,
            out: &mut Vec<&'e Expr>,
        ) {
            match &e.kind {
                ExprKind::Member(base, _) => match &base.kind {
                    ExprKind::Opt(x) => out.push(x),
                    _ if guarded.contains(&base.id) => tests(guarded, base, out),
                    _ => out.push(base),
                },
                ExprKind::Call(callee, args) => {
                    if guarded.contains(&callee.id) {
                        tests(guarded, callee, out);
                    }
                    for a in args {
                        if let ExprKind::Opt(x) = &a.value.kind {
                            out.push(x);
                        }
                    }
                }
                _ => {}
            }
        }
        let ck: &'a crate::check::Checked = self.ck;
        let mut found = Vec::new();
        tests(&ck.table(b.file).guarded, e, &mut found);
        let mut all = Arg::Const(1);
        for x in found {
            let v = self.lower(b, x)?;
            let p = self.v_present(b, &v);
            all = b.and(all, p);
        }
        Ok(all)
    }

    /// Whether a value is there, as a bool: an entity id names an entity the selector finds,
    /// `player` is a player, an optional number is set; `none` never is, anything else always.
    pub fn v_present(&self, b: &mut Fb, v: &V) -> Arg {
        match v {
            V::AnyEnt(h) => {
                let conds = self.ent_context(&EntRef::Id(h.clone()));
                b.emit(Num::Bool, |r| {
                    Op::Test(r, conds, Seen::Not(Unseen::EntityThere))
                })
            }
            V::Player => b.emit(Num::Bool, |r| {
                Op::Test(r, cmd::self_is_player(), Seen::Not(Unseen::PlayerThere))
            }),
            V::Opt(p, ..) => *p,
            V::Const(Value::None) => Arg::Const(0),
            _ => Arg::Const(1),
        }
    }

    fn lower_inner(&mut self, b: &mut Fb, e: &Expr) -> Result<V, Unsup> {
        let unsup = |what: &str| Err(Unsup::new(e.span, what.to_string()));
        match &e.kind {
            ExprKind::Int(n) => Ok(V::Num(Arg::Const(*n as i32), Num::Int)),
            ExprKind::Real(r) => match Fixed::parse(r) {
                Some(x) => Ok(V::Num(Arg::Const(x.0), Num::Real)),
                None => unsup("this number"),
            },
            ExprKind::Bool(v) => Ok(V::bool(*v)),
            ExprKind::Duration(d) => Ok(V::Const(Value::Duration(d.ticks))),
            ExprKind::None => Ok(V::Const(Value::None)),
            ExprKind::Str(s) => self.lower_str(b, s, e.id),
            ExprKind::Paren(x) => self.lower(b, x),
            // Its presence is tested by the chain around it (`presence`).
            ExprKind::Opt(x) => self.lower(b, x),
            ExprKind::Name(n) => self.lower_name(b, e, &n.name),
            ExprKind::Id(_) => Ok(V::Elem(self.elem_of(&b.lx(), e)?)),
            ExprKind::Member(base, m) => self.lower_member(b, e, base, &m.name),
            ExprKind::Call(callee, args) => self.lower_call(b, e, callee, args),
            ExprKind::If(c, x, y) => {
                let c = self.cond(b, c)?;
                self.if_value(b, c, Src::Expr(x), Src::Expr(y), e.span)
            }
            ExprKind::Unary(op, x) => match (op, self.lower(b, x)?) {
                (UnOp::Not, V::Num(a, _) | V::Opt(_, a, _)) => Ok(V::Num(b.not(a), Num::Bool)),
                (UnOp::Neg, V::Num(a, n) | V::Opt(_, a, n)) => Ok(V::Num(b.neg(a, n), n)),
                (UnOp::Neg, V::Const(Value::Duration(t))) => Ok(V::Const(Value::Duration(-t))),
                _ => unsup("this operator"),
            },
            ExprKind::Binary(BinOp::Random, x, y) => {
                let (vx, vy) = (self.lower(b, x)?, self.lower(b, y)?);
                match (vx, vy) {
                    (V::Num(x, nx), V::Num(y, ny)) => {
                        let real = nx == Num::Real || ny == Num::Real;
                        let n = if real { Num::Real } else { Num::Int };
                        let (x, y) = if real {
                            (b.widen(x, nx), b.widen(y, ny))
                        } else {
                            (x, y)
                        };
                        match (x, y) {
                            (Arg::Const(lo), Arg::Const(hi)) => Ok(V::Num(draw(b, lo, hi, n), n)),
                            _ => unsup("a random range with runtime bounds"),
                        }
                    }
                    _ => unsup("a random duration at runtime"),
                }
            }
            ExprKind::Binary(op, x, y) => {
                self.binary_src(b, *op, Src::Expr(x), Src::Expr(y), e.span)
            }
            ExprKind::Is(x, t) => {
                // A param that may be either (`Item | ref Item`) and is markup here, or that was
                // given nothing (`ref Prop?`).
                let by_ref = matches!(t.kind, ast::TypeKind::Ref(_));
                if by_ref
                    && let Some(NameRef::Param(_, p)) = self.name_ref(b.file, strip_opt(x))
                    && let Some(a) = self.tree.node(&b.inst).and_then(|i| i.attr(p))
                    && matches!(a.value, Value::Markup(_) | Value::None)
                {
                    return Ok(V::bool(false));
                }
                let p = self.elem_of(&b.lx(), strip_opt(x))?;
                // What has a path is in the world: never markup.
                if !by_ref {
                    return Ok(V::bool(false));
                }
                let ty = self.ck.table(b.file).types.get(&t.id).cloned();
                Ok(V::bool(self.is_a(&p, ty.as_ref())))
            }
            ExprKind::Choice(xs) => self.choice(b, xs, e.span),
            ExprKind::List(_) => unsup("a list at runtime"),
            ExprKind::Element(el) if crate::syntax::rich::is_text_element(el) => {
                Ok(V::Text(Piece::merge(self.text_nodes(b, &el.children)?)))
            }
            ExprKind::Element(_) => unsup("making elements at runtime"),
            ExprKind::Range { .. } => unsup("a range here"),
            ExprKind::Size(..) => unsup("a size at runtime"),
            ExprKind::Error => unsup("this expression"),
        }
    }

    /// `a op b`, lazily for `&&`, `||` and `??`.
    pub fn binary_src(
        &mut self,
        b: &mut Fb,
        op: BinOp,
        x: Src<'_>,
        y: Src<'_>,
        span: Span,
    ) -> Result<V, Unsup> {
        let vx = self.lower_src(b, x)?;
        match op {
            BinOp::And | BinOp::Or => {
                let a = match vx {
                    V::Num(a, Num::Bool) => a,
                    V::Opt(p, a, Num::Bool) => b.and(p, a),
                    V::Const(Value::Bool(v)) => Arg::Const(i32::from(v)),
                    _ => return Err(Unsup::new(span, format!("`{}` needs two bools", op.text()))),
                };
                self.logic(b, op == BinOp::And, a, y, span)
            }
            BinOp::Coalesce => self.coalesce(b, vx, y, span),
            _ => {
                let vy = self.lower_src(b, y)?;
                self.binary(b, op, vx, vy, span)
            }
        }
    }

    /// `a && y` / `a || y`: `y` only when it is needed.
    fn logic(&mut self, b: &mut Fb, and: bool, a: Arg, y: Src<'_>, span: Span) -> Result<V, Unsup> {
        let decided = match a {
            Arg::Const(c) => (c != 0) != and,
            _ => false,
        };
        // A left side known when compiled that decides it: the right side isn't lowered (`s is
        // ref step && s.ready` for an element that isn't a step).
        if decided {
            return Ok(V::bool(!and));
        }
        let as_bool = |_: &mut Self, b: &mut Fb, v: V| -> Result<Arg, Unsup> {
            match v {
                V::Num(a, _) => Ok(a),
                V::Opt(p, a, _) => Ok(b.and(p, a)),
                V::Const(Value::Bool(v)) => Ok(Arg::Const(i32::from(v))),
                _ => Err(Unsup::new(
                    span,
                    format!("`{}` on these values", if and { "&&" } else { "||" }),
                )),
            }
        };
        if let Arg::Const(_) = a {
            // `true && y` is y, `false || y` is y.
            let v = self.lower_src(b, y)?;
            return Ok(V::Num(as_bool(self, b, v)?, Num::Bool));
        }
        let m = b.mark();
        let vy = self.lower_src(b, y)?;
        if b.quiet_since(m) {
            let y = as_bool(self, b, vy)?;
            let r = if and { b.and(a, y) } else { b.or(a, y) };
            return Ok(V::Num(r, Num::Bool));
        }
        b.rollback(m);
        let r = b.reg(Num::Bool);
        b.op(Op::Set(r, a));
        let (rhs, join) = (b.new_block(), b.new_block());
        let end = if and {
            End::Branch(a, rhs, join)
        } else {
            End::Branch(a, join, rhs)
        };
        b.end_to(end, rhs);
        let vy = self.lower_src(b, y)?;
        let y = as_bool(self, b, vy)?;
        b.op(Op::Set(r, y));
        b.jump_to(join);
        Ok(V::Num(Arg::Reg(r), Num::Bool))
    }

    /// `a ?? y`: `y` only when `a` is none.
    fn coalesce(&mut self, b: &mut Fb, a: V, y: Src<'_>, span: Span) -> Result<V, Unsup> {
        let (p, x, nx) = match a {
            V::Const(Value::None) => return self.lower_src(b, y),
            V::Opt(p, x, n) => (p, x, n),
            // Never none here (the checker says so where the type does): the fallback is dead,
            // but its type may widen the result.
            V::Num(x, n) => {
                let m = b.mark();
                let vy = self.lower_src(b, y)?;
                b.rollback(m);
                let real = matches!(vy, V::Num(_, Num::Real) | V::Opt(_, _, Num::Real));
                return Ok(if real {
                    V::Num(b.widen(x, n), Num::Real)
                } else {
                    V::Num(x, n)
                });
            }
            a @ (V::Const(_) | V::Text(_) | V::Elem(_)) => return Ok(a),
            _ => return Err(Unsup::new(span, "`??` on this value at runtime")),
        };
        if p == Arg::Const(1) {
            return Ok(V::Num(x, nx));
        }
        let m = b.mark();
        let vy = self.lower_src(b, y)?;
        if b.quiet_since(m) {
            return match vy {
                V::Num(y, ny) => {
                    let n = if nx == Num::Real || ny == Num::Real {
                        Num::Real
                    } else {
                        nx
                    };
                    let (x, y) = (b.coerce(x, nx, n), b.coerce(y, ny, n));
                    Ok(V::Num(b.select(p, x, y, n), n))
                }
                V::Opt(q, y, ny) => {
                    let n = if nx == Num::Real || ny == Num::Real {
                        Num::Real
                    } else {
                        nx
                    };
                    let (x, y) = (b.coerce(x, nx, n), b.coerce(y, ny, n));
                    let v = b.select(p, x, y, n);
                    Ok(V::Opt(b.or(p, q), v, n))
                }
                V::Const(Value::None) => Ok(V::Opt(p, x, nx)),
                _ => Err(Unsup::new(span, "`??` on this value at runtime")),
            };
        }
        b.rollback(m);
        // The fallback has effects: computed only when `a` is none.
        let (other, join) = (b.new_block(), b.new_block());
        let from = b.cur;
        b.end_to(End::Branch(p, join, other), other);
        let vy = self.lower_src(b, y)?;
        let (yv, yp, ny) = match vy {
            V::Num(y, ny) => (y, Arg::Const(1), ny),
            V::Opt(q, y, ny) => (y, q, ny),
            _ => return Err(Unsup::new(span, "`??` on this value at runtime")),
        };
        let n = if nx == Num::Real || ny == Num::Real {
            Num::Real
        } else {
            nx
        };
        let (r, rp) = (b.reg(n), b.reg(Num::Bool));
        let yv = b.coerce(yv, ny, n);
        b.op(Op::Set(r, yv));
        b.op(Op::Set(rp, yp));
        let y_end = b.cur;
        b.jump_to(join);
        // The value when `a` is there: set before the branch.
        let here = b.cur;
        b.cur = from;
        let xv = b.coerce(x, nx, n);
        let blk = &mut b.f.blocks[from];
        let end = blk.end.take();
        blk.ops.push((Op::Set(r, xv), b.at));
        blk.ops.push((Op::Set(rp, Arg::Const(1)), b.at));
        b.f.blocks[from].end = end;
        b.cur = here;
        let _ = y_end;
        Ok(if yp == Arg::Const(1) {
            V::Num(Arg::Reg(r), n)
        } else {
            V::Opt(Arg::Reg(rp), Arg::Reg(r), n)
        })
    }

    /// `if c { x } else { y }` as a value: only one side is computed.
    pub fn if_value(
        &mut self,
        b: &mut Fb,
        c: Arg,
        x: Src<'_>,
        y: Src<'_>,
        span: Span,
    ) -> Result<V, Unsup> {
        match c {
            Arg::Const(0) => return self.lower_src(b, y),
            Arg::Const(_) => return self.lower_src(b, x),
            _ => {}
        }
        let unsup = || Unsup::new(span, "an `if` expression choosing elements at runtime");
        let m = b.mark();
        let vx = self.lower_src(b, x)?;
        let vy = self.lower_src(b, y)?;
        if b.quiet_since(m) {
            return self.join_values(b, c, vx, vy, span).ok_or_else(unsup);
        }
        b.rollback(m);
        let (tb, eb, join) = (b.new_block(), b.new_block(), b.new_block());
        b.end_to(End::Branch(c, tb, eb), tb);
        let vx = self.lower_src(b, x)?;
        let xend = b.cur;
        b.cur = eb;
        let vy = self.lower_src(b, y)?;
        let yend = b.cur;
        // Text needs no register: each side's parts are computed on its side, and the text
        // shows the one whose side ran.
        if let (Ok(px), Ok(py)) = (self.v_text_opt(&vx), self.v_text_opt(&vy)) {
            for blk in [xend, yend] {
                b.cur = blk;
                b.end_to(End::Jump(join), join);
            }
            return Ok(V::Text(vec![Piece::Pick(c, vec![py, px])]));
        }
        let parts = |v: &V| match v {
            V::Num(a, n) => Some((Arg::Const(1), *a, *n)),
            V::Opt(p, a, n) => Some((*p, *a, *n)),
            V::Const(Value::None) => Some((Arg::Const(0), Arg::Const(0), Num::Int)),
            _ => None,
        };
        let (Some((px, ax, nx)), Some((py, ay, ny))) = (parts(&vx), parts(&vy)) else {
            return Err(unsup());
        };
        let none_x = matches!(vx, V::Const(Value::None));
        let none_y = matches!(vy, V::Const(Value::None));
        let n = match (none_x, none_y) {
            (true, _) => ny,
            (_, true) => nx,
            _ if nx == Num::Real || ny == Num::Real => Num::Real,
            _ => nx,
        };
        let opt = px != Arg::Const(1) || py != Arg::Const(1);
        let r = b.reg(n);
        let rp = opt.then(|| b.reg(Num::Bool));
        for (blk, a, an, p) in [(xend, ax, nx, px), (yend, ay, ny, py)] {
            b.cur = blk;
            let a = b.coerce(a, an, n);
            b.op(Op::Set(r, a));
            if let Some(rp) = rp {
                b.op(Op::Set(rp, p));
            }
            b.end_to(End::Jump(join), join);
        }
        Ok(match rp {
            Some(rp) => V::Opt(Arg::Reg(rp), Arg::Reg(r), n),
            None => V::Num(Arg::Reg(r), n),
        })
    }

    /// Text pieces of a value that is text (not a number).
    fn v_text_opt(&self, v: &V) -> Result<Vec<Piece>, ()> {
        match v {
            V::Text(p) => Ok(p.clone()),
            V::Const(Value::Text(_) | Value::Rich(_)) => self
                .v_text(
                    v.clone(),
                    Span {
                        file: FileId(0),
                        start: 0,
                        end: 0,
                    },
                )
                .map_err(|_| ()),
            _ => Err(()),
        }
    }

    /// Two values computed on both sides, one chosen by `c`.
    fn join_values(&mut self, b: &mut Fb, c: Arg, vx: V, vy: V, span: Span) -> Option<V> {
        if let (Ok(px), Ok(py)) = (self.v_text_opt(&vx), self.v_text_opt(&vy)) {
            return Some(V::Text(vec![Piece::Pick(c, vec![py, px])]));
        }
        let _ = span;
        let parts = |v: &V| match v {
            V::Num(a, n) => Some((Arg::Const(1), *a, *n)),
            V::Opt(p, a, n) => Some((*p, *a, *n)),
            V::Const(Value::None) => Some((Arg::Const(0), Arg::Const(0), Num::Int)),
            _ => None,
        };
        let ((px, ax, nx), (py, ay, ny)) = (parts(&vx)?, parts(&vy)?);
        let n = match (&vx, &vy) {
            (V::Const(Value::None), _) => ny,
            (_, V::Const(Value::None)) => nx,
            _ if nx == Num::Real || ny == Num::Real => Num::Real,
            _ => nx,
        };
        let (ax, ay) = (b.coerce(ax, nx, n), b.coerce(ay, ny, n));
        let v = b.select(c, ax, ay, n);
        if px == Arg::Const(1) && py == Arg::Const(1) {
            return Some(V::Num(v, n));
        }
        let p = b.select(c, px, py, Num::Bool);
        Some(V::Opt(p, v, n))
    }

    /// `a | b | c` in runtime code: one alternative, drawn each time it runs (docs/SCRIPT.md,
    /// "Random choices"): one draw among them; only the one drawn is computed.
    fn choice(&mut self, b: &mut Fb, xs: &[Expr], span: Span) -> Result<V, Unsup> {
        let n = xs.len() as i32;
        let k = draw(b, 0, n - 1, Num::Int);
        let m = b.mark();
        let mut vals = Vec::with_capacity(xs.len());
        for x in xs {
            let v = self.lower(b, x)?;
            vals.push(self.settled(b.file, x, v));
        }
        if !b.quiet_since(m) {
            b.rollback(m);
            return self.choice_lazy(b, k, xs, span);
        }
        if vals.iter().all(|v| matches!(v, V::Num(..))) {
            let real = vals.iter().any(|v| matches!(v, V::Num(_, Num::Real)));
            let mut args: Vec<(Arg, Num)> = vals
                .into_iter()
                .map(|v| match v {
                    V::Num(a, n) => (a, n),
                    _ => unreachable!(),
                })
                .collect();
            if real {
                for a in &mut args {
                    *a = (b.widen(a.0, a.1), Num::Real);
                }
            }
            let num = args[0].1;
            let mut out = args.pop().expect("a choice has alternatives").0;
            for (i, (x, _)) in args.into_iter().enumerate().rev() {
                let here = b.cmp(Cmp::Eq, k, Arg::Const(i as i32));
                out = b.select(here, x, out, num);
            }
            return Ok(V::Num(out, num));
        }
        let mut alts = Vec::with_capacity(vals.len());
        for v in vals {
            match v {
                V::Text(_) | V::Const(Value::Text(_) | Value::Rich(_)) | V::Num(..) => {
                    alts.push(self.v_text(v, span)?);
                }
                _ => {
                    return Err(Unsup::new(
                        span,
                        "`|` choosing anything but numbers or text at runtime",
                    ));
                }
            }
        }
        Ok(V::Text(vec![Piece::Pick(k, alts)]))
    }

    /// A `|` whose alternatives have effects: the one drawn, in a block of its own.
    fn choice_lazy(&mut self, b: &mut Fb, k: Arg, xs: &[Expr], span: Span) -> Result<V, Unsup> {
        let join = b.new_block();
        let mut ends = Vec::new();
        for (i, x) in xs.iter().enumerate() {
            let last = i + 1 == xs.len();
            let here = if last {
                b.cur
            } else {
                let c = b.cmp(Cmp::Eq, k, Arg::Const(i as i32));
                let (tb, nb) = (b.new_block(), b.new_block());
                b.end_to(End::Branch(c, tb, nb), tb);
                let v = self.lower(b, x)?;
                ends.push((b.cur, self.settled(b.file, x, v)));
                b.cur = nb;
                continue;
            };
            let _ = here;
            let v = self.lower(b, x)?;
            ends.push((b.cur, self.settled(b.file, x, v)));
        }
        let texts: Option<Vec<Vec<Piece>>> =
            ends.iter().map(|(_, v)| self.v_text_opt(v).ok()).collect();
        if let Some(texts) = texts {
            for (blk, _) in &ends {
                b.cur = *blk;
                b.end_to(End::Jump(join), join);
            }
            return Ok(V::Text(vec![Piece::Pick(k, texts)]));
        }
        let nums: Option<Vec<(Arg, Num)>> = ends
            .iter()
            .map(|(_, v)| match v {
                V::Num(a, n) => Some((*a, *n)),
                _ => None,
            })
            .collect();
        let Some(nums) = nums else {
            return Err(Unsup::new(
                span,
                "`|` choosing anything but numbers or text at runtime",
            ));
        };
        let n = if nums.iter().any(|(_, n)| *n == Num::Real) {
            Num::Real
        } else {
            nums[0].1
        };
        let r = b.reg(n);
        for ((blk, _), (a, an)) in ends.iter().zip(nums) {
            b.cur = *blk;
            let a = b.coerce(a, an, n);
            b.op(Op::Set(r, a));
            b.end_to(End::Jump(join), join);
        }
        Ok(V::Num(Arg::Reg(r), n))
    }

    /// The content of a `<text>` element (or a style element in it) as pieces of text. Its
    /// `{% %}` blocks are decided when the map is compiled: a `{% for %}` is unrolled, a `{% pick
    /// %}` draws its branch from its shuffle bag (once per compiled function), and a `{% if %}`
    /// whose condition is known takes its branch; one reading runtime state shows the branch
    /// that holds when the text is shown (a case per branch).
    pub fn text_nodes(&mut self, b: &mut Fb, nodes: &[ast::Node]) -> Result<Vec<Piece>, Unsup> {
        use crate::syntax::rich;
        let mut out = Vec::new();
        for n in nodes {
            match n {
                ast::Node::Text(s) => {
                    let v = self.lower_str(b, s, ast::NodeId(u32::MAX))?;
                    out.extend(self.v_text(v, s.span)?);
                }
                ast::Node::Expr(x) => {
                    let v = self.lower(b, x)?;
                    out.extend(self.v_text(v, x.span)?);
                }
                ast::Node::Element(c) if rich::is_text_element(c) => {
                    out.extend(self.text_nodes(b, &c.children)?);
                }
                ast::Node::Element(c) => {
                    let inner = Piece::merge(self.text_nodes(b, &c.children)?);
                    out.push(self.text_styled(b, c, inner)?);
                }
                ast::Node::If(i) => out.extend(self.text_if(b, i, 0)?),
                ast::Node::For(f) => {
                    let items = self.text_for_items(b, f)?;
                    for item in items {
                        b.scope.push((f.var.name.clone(), Local::Const(item)));
                        let r = self.text_nodes(b, &f.body);
                        b.scope.pop();
                        out.extend(r?);
                    }
                }
                ast::Node::Pick(p) => {
                    let weights: Vec<u32> = p.branches.iter().map(|x| x.weight).collect();
                    if weights.iter().all(|w| *w == 0) {
                        continue;
                    }
                    let chosen = self.bags.pick(b.file, p.id, &weights);
                    out.extend(self.text_nodes(b, &p.branches[chosen].body)?);
                }
            }
        }
        Ok(out)
    }

    /// `{% if %}` inside `<text>`, from branch `from` on: a condition known when compiled takes
    /// its branch (or goes on to the next); a runtime one shows either side as a case.
    fn text_if(&mut self, b: &mut Fb, i: &ast::IfNode, from: usize) -> Result<Vec<Piece>, Unsup> {
        let Some((cond, body)) = i.branches.get(from) else {
            return match &i.else_body {
                Some(x) => self.text_nodes(b, x),
                None => Ok(Vec::new()),
            };
        };
        let c = match self.lower(b, cond)? {
            V::Num(a, _) => a,
            _ => return Err(Unsup::new(cond.span, "this condition")),
        };
        match c {
            Arg::Const(0) => self.text_if(b, i, from + 1),
            Arg::Const(_) => self.text_nodes(b, body),
            c => {
                let then = Piece::merge(self.text_nodes(b, body)?);
                let other = Piece::merge(self.text_if(b, i, from + 1)?);
                // A `Pick` by the condition's value: 0 (false) is the first.
                Ok(vec![Piece::Pick(c, vec![other, then])])
            }
        }
    }

    /// What a `{% for %}` inside `<text>` runs over: a range or list known when the map is
    /// compiled.
    fn text_for_items(&mut self, b: &mut Fb, f: &ast::ForNode) -> Result<Vec<Value>, Unsup> {
        let runtime = || {
            Unsup::new(
                f.iter.span,
                "a `{% for %}` over values known only at runtime (it is unrolled when the map is compiled)",
            )
        };
        let items: Vec<Value> = match &f.iter.kind {
            ExprKind::Range { lo, hi, inclusive } => {
                let (Ok((Arg::Const(lo), _)), Ok((Arg::Const(hi), _))) =
                    (self.num(b, lo), self.num(b, hi))
                else {
                    return Err(runtime());
                };
                let hi = if *inclusive { hi } else { hi - 1 };
                (lo..=hi).map(Value::Int).collect()
            }
            _ => match self.lower(b, &f.iter)? {
                V::Const(Value::List(xs)) => xs,
                V::Const(Value::Range { lo, hi, inclusive }) => {
                    let hi = if inclusive { hi } else { hi - 1 };
                    (lo..=hi).map(Value::Int).collect()
                }
                _ => return Err(runtime()),
            },
        };
        if items.len() > crate::limits::get(crate::limits::LOOP) {
            return Err(Unsup::new(
                f.iter.span,
                format!(
                    "a `{{% for %}}` running more than {} times",
                    crate::limits::get(crate::limits::LOOP)
                ),
            ));
        }
        Ok(items)
    }

    /// A style element around `inner`: its style; a hover text or a click action reading
    /// runtime values wraps `inner` in a [`Piece::Hover`] or [`Piece::Click`] (a click's value
    /// may only have words: `bool`s and enums, one command per case).
    fn text_styled(
        &mut self,
        b: &mut Fb,
        c: &ast::Element,
        inner: Vec<Piece>,
    ) -> Result<Piece, Unsup> {
        use crate::syntax::rich::{Click, Style};
        let tag = c.name.text();
        let mut st = Style::of_tag(&tag);
        let mut live: Option<(String, Vec<Piece>)> = None;
        for a in &c.attrs {
            let name = a.name.text();
            let v = match &a.value {
                ast::AttrValue::Str(s) => self.lower_str(b, s, a.id)?,
                ast::AttrValue::Expr(e) => self.lower(b, e)?,
                ast::AttrValue::Flag => continue,
            };
            let pieces = Piece::merge(self.v_text(v, a.span)?);
            if tag == "hover" {
                match Piece::rich(&pieces) {
                    Some(r) => st.hover = Some(r),
                    None => live = Some((name, pieces)),
                }
            } else if let Some(t) = Piece::plain(&pieces) {
                st.click = Click::new(&name, t);
            } else if pieces
                .iter()
                .any(|p| matches!(p, Piece::Int(_) | Piece::Real(_)))
            {
                return Err(Unsup::new(
                    a.span,
                    "a number that changes at runtime in a click action",
                ));
            } else {
                live = Some((name, pieces));
            }
        }
        let body = match live {
            None => inner,
            Some((_, v)) if tag == "hover" => vec![Piece::Hover(v, inner)],
            Some((name, v)) => vec![Piece::Click(name, v, inner)],
        };
        Ok(Piece::Styled(st, body))
    }

    /// `a op b` on lowered values (not `&&`, `||`, `??`).
    pub fn binary(&mut self, b: &mut Fb, op: BinOp, x: V, y: V, span: Span) -> Result<V, Unsup> {
        let eq = matches!(op, BinOp::Eq | BinOp::Ne);
        let bin = |b: &mut Fb, x: (Arg, Num), y: (Arg, Num)| {
            b.binary(op, x, y)
                .map(|(a, n)| V::Num(a, n))
                .map_err(|m| Unsup::new(span, m))
        };
        match (x, y) {
            // `x == none` for a value that may be none: whether it is missing.
            (v @ (V::Opt(..) | V::Player), V::Const(Value::None))
            | (V::Const(Value::None), v @ (V::Opt(..) | V::Player))
                if eq =>
            {
                let p = self.v_present(b, &v);
                Ok(V::Num(
                    if op == BinOp::Ne { p } else { b.not(p) },
                    Num::Bool,
                ))
            }
            // Something that is always there.
            (V::Num(..), V::Const(Value::None)) | (V::Const(Value::None), V::Num(..)) if eq => {
                Ok(V::bool(op == BinOp::Ne))
            }
            (V::Elem(_), V::Const(Value::None)) | (V::Const(Value::None), V::Elem(_)) if eq => {
                Ok(V::bool(op == BinOp::Ne))
            }
            // Two that may be none: equal when both are there with one value, or neither is.
            (V::Opt(p, x, nx), V::Opt(q, y, ny)) if eq => {
                let both = b.and(p, q);
                let same = match bin(b, (x, nx), (y, ny))? {
                    V::Num(a, _) => a,
                    _ => unreachable!(),
                };
                let same = if op == BinOp::Ne { b.not(same) } else { same };
                let either = b.or(p, q);
                let neither = b.not(either);
                let bs = b.and(both, same);
                let t = b.or(bs, neither);
                Ok(V::Num(
                    if op == BinOp::Ne { b.not(t) } else { t },
                    Num::Bool,
                ))
            }
            // `by.health == 3`: equal only when it is there.
            (V::Opt(p, x, nx), V::Num(y, ny)) | (V::Num(y, ny), V::Opt(p, x, nx)) if eq => {
                let c = match bin(b, (x, nx), (y, ny))? {
                    V::Num(a, _) => a,
                    _ => unreachable!(),
                };
                Ok(V::Num(
                    if op == BinOp::Eq {
                        b.and(p, c)
                    } else {
                        let np = b.not(p);
                        b.or(np, c)
                    },
                    Num::Bool,
                ))
            }
            (V::Num(x, nx), V::Num(y, ny)) => {
                // Enums compare by index; the checker made sure they are the same enum.
                if let (Num::Enum(_), Num::Enum(_)) = (nx, ny) {
                    if !eq {
                        return Err(Unsup::new(span, format!("`{}` on enums", op.text())));
                    }
                    let c = b.cmp(if op == BinOp::Eq { Cmp::Eq } else { Cmp::Ne }, x, y);
                    return Ok(V::Num(c, Num::Bool));
                }
                if nx == Num::Bool && ny == Num::Bool && eq {
                    let c = b.cmp(if op == BinOp::Eq { Cmp::Eq } else { Cmp::Ne }, x, y);
                    return Ok(V::Num(c, Num::Bool));
                }
                bin(b, (x, nx), (y, ny))
            }
            (V::Const(x), V::Const(y)) => value::binary(op, &x, &y)
                .map(|v| match v {
                    Value::Bool(v) => V::bool(v),
                    v => V::Const(v),
                })
                .map_err(|m| Unsup::new(span, m)),
            (x @ (V::Text(_) | V::Const(Value::Text(_) | Value::Rich(_))), y)
                if op == BinOp::Add =>
            {
                let mut p = self.v_text(x, span)?;
                p.extend(self.v_text(y, span)?);
                Ok(V::Text(p))
            }
            // A player's room (docs/SCRIPT.md, "Room ids").
            (V::RoomOf(ctx), V::Elem(r)) | (V::Elem(r), V::RoomOf(ctx)) if eq => {
                let id = self.track_room(&r, span)?;
                let conds = format!("{ctx} {}", self.room_matches(&id.to_string()));
                let t = b.emit(Num::Bool, |x| {
                    Op::Test(x, conds, Seen::By(Source::Region(r)))
                });
                Ok(V::Num(
                    if op == BinOp::Ne { b.not(t) } else { t },
                    Num::Bool,
                ))
            }
            (V::RoomOf(ctx), V::Const(Value::None)) | (V::Const(Value::None), V::RoomOf(ctx))
                if eq =>
            {
                // In no room: no score (an entity that isn't there is in none either).
                self.ents.all_rooms = true;
                let conds = format!("{ctx} {}", self.room_matches("1.."));
                let some = b.emit(Num::Bool, |x| {
                    Op::Test(x, conds, Seen::Not(Unseen::InAnyRoom))
                });
                Ok(V::Num(
                    if op == BinOp::Eq { b.not(some) } else { some },
                    Num::Bool,
                ))
            }
            (V::RoomOf(x), V::RoomOf(y)) if eq => {
                // Two players' rooms: every room's id is kept.
                self.ents.all_rooms = true;
                let obj = self.room_obj();
                let q = |b: &mut Fb, ctx: String| {
                    let command = format!("scoreboard players get @s {obj}");
                    b.emit(Num::Int, |r| {
                        Op::Query(r, ctx, command, Seen::Not(Unseen::TwoRooms))
                    })
                };
                let (qa, qb) = (q(b, x.clone()), q(b, y));
                let same = b.cmp(Cmp::Eq, qa, qb);
                let conds = format!("{x} {}", self.room_matches("1.."));
                let inside = b.emit(Num::Bool, |r| {
                    Op::Test(r, conds, Seen::Not(Unseen::TwoRooms))
                });
                let t = b.and(same, inside);
                Ok(V::Num(
                    if op == BinOp::Ne { b.not(t) } else { t },
                    Num::Bool,
                ))
            }
            (V::Elem(x), V::Elem(y)) if eq => Ok(V::bool((x == y) == (op == BinOp::Eq))),
            // `by == none`: no id.
            (V::AnyEnt(h), V::Const(Value::None)) | (V::Const(Value::None), V::AnyEnt(h)) if eq => {
                let id = b.emit(Num::Int, |r| Op::Load(r, h));
                let c = b.cmp(
                    if op == BinOp::Eq { Cmp::Eq } else { Cmp::Ne },
                    id,
                    Arg::Const(0),
                );
                Ok(V::Num(c, Num::Bool))
            }
            // Arithmetic and order on an optional number: only where the checker knows it is
            // there, so its value is what counts.
            (V::Opt(_, x, nx), y @ (V::Num(..) | V::Opt(..) | V::Text(_))) => {
                self.binary(b, op, V::Num(x, nx), y, span)
            }
            (x @ V::Num(..), V::Opt(_, y, ny)) => self.binary(b, op, x, V::Num(y, ny), span),
            _ => Err(Unsup::new(span, format!("`{}` on these values", op.text()))),
        }
    }

    fn lower_str(&mut self, b: &mut Fb, s: &ast::StrLit, key: ast::NodeId) -> Result<V, Unsup> {
        match self.ck.table(b.file).conversions.get(&key) {
            Some(Conversion::Enum(en, i)) => {
                return Ok(V::Num(Arg::Const(*i as i32), Num::Enum(*en)));
            }
            Some(Conversion::Registry(kind, _)) => {
                return Ok(V::Const(Value::Id {
                    kind: *kind,
                    id: s.as_plain().unwrap_or_default(),
                }));
            }
            Some(Conversion::Event(ev)) => return Ok(V::Const(Value::Event(ev.clone()))),
            _ => {}
        }
        let mut pieces = Vec::new();
        for p in &s.parts {
            match p {
                StrPart::Lit(t, _) => pieces.push(Piece::Lit(t.clone())),
                StrPart::Expr(x) => {
                    let v = self.lower(b, x)?;
                    pieces.extend(self.v_text(v, x.span)?);
                }
            }
        }
        Ok(V::Text(Piece::merge(pieces)))
    }

    fn lower_name(&mut self, b: &mut Fb, e: &Expr, name: &str) -> Result<V, Unsup> {
        match self.name_ref(b.file, e) {
            Some(NameRef::Local) => match b.local(name).cloned() {
                Some(Local::Elem(p) | Local::Ent(p, _)) => Ok(V::Elem(p)),
                Some(Local::Var(r)) => Ok(V::Num(Arg::Reg(r), b.f.regs[r].num)),
                Some(Local::AnyEnt(h)) => Ok(V::AnyEnt(h)),
                Some(Local::Opt(r, set)) => Ok(V::Opt(Arg::Reg(set), Arg::Reg(r), b.f.regs[r].num)),
                Some(Local::Text(t)) => Ok(V::Text(vec![Piece::Lit(t)])),
                Some(Local::Const(v)) => self.value_v(b, &v, e.span),
                Some(Local::Player) => Ok(V::Player),
                Some(Local::Picked(p)) => Ok(V::Picked(p)),
                None => Err(Unsup::new(e.span, format!("the local `{name}`"))),
            },
            Some(NameRef::Param(_, p)) => {
                let v = self
                    .tree
                    .node(&b.inst)
                    .and_then(|i| i.attr(p))
                    .map(|a| a.value.clone());
                match v {
                    Some(v) => self.value_v(b, &v, e.span),
                    None => Err(Unsup::new(e.span, format!("the param `{p}`"))),
                }
            }
            Some(NameRef::State(c, s)) => {
                let (h, n) = self.state_holder(&b.inst, *c, s, e.span)?;
                Ok(V::Num(b.emit(n, |r| Op::Load(r, h)), n))
            }
            Some(NameRef::Let(c, n)) => {
                let inst = b.inst.clone();
                self.let_v(b, &inst, *c, n, e.span)
            }
            Some(NameRef::Ref(_, r)) => self
                .tree
                .ref_node(&b.inst, r)
                .map(V::Elem)
                .ok_or_else(|| Unsup::new(e.span, format!("the ref `{r}` (not placed)"))),
            Some(NameRef::Property(pid)) => {
                let v = self
                    .tree
                    .node(&b.inst)
                    .and_then(|i| i.props.get(&PropKey::Decl(*pid)))
                    .map(|p| p.value.clone());
                match v {
                    Some(v) => self.value_v(b, &v, e.span),
                    None => Err(Unsup::new(e.span, format!("the property `{name}`"))),
                }
            }
            Some(NameRef::Variant(en, i)) => Ok(V::Num(Arg::Const(*i as i32), Num::Enum(*en))),
            Some(NameRef::Native(n)) => match n.as_str() {
                "party" => Ok(V::Party),
                "player" => Ok(V::Player),
                "here" => Ok(V::Elem(b.inst.clone())),
                other => Err(Unsup::new(e.span, format!("`{other}`"))),
            },
            Some(NameRef::Id(_)) => Ok(V::Elem(self.elem_of(&b.lx(), e)?)),
            // The build's box: only its `set`/`fill`/`clear` calls use it ([`super::boxes`]).
            Some(NameRef::BuildBox(_)) => Ok(V::Const(Value::Native {
                func: "Box".into(),
                args: Vec::new(),
            })),
            // An attachment's shell: only to name a mark in `box.at(...)`.
            Some(NameRef::BuildShell(_)) => Err(Unsup::new(
                e.span,
                "the shell at runtime, other than in `box.at(shell.mark(...))`",
            )),
            Some(NameRef::ItemComponent(c)) => Ok(V::Const(Value::ItemComponent(
                self.ck.env.comp(*c).name.clone(),
            ))),
            Some(NameRef::VanillaItem(i)) => Ok(V::Const(Value::Id {
                kind: RegistryKind::Item,
                id: i.clone(),
            })),
            _ => Err(Unsup::new(e.span, format!("`{name}`"))),
        }
    }

    /// A component instance's state: its score and kind.
    pub fn state_holder(
        &self,
        inst: &Path,
        comp: CompId,
        name: &str,
        span: Span,
    ) -> Result<(Holder, Num), Unsup> {
        let info = self
            .ck
            .env
            .comp(comp)
            .states
            .get(name)
            .ok_or_else(|| Unsup::new(span, format!("the state `{name}`")))?;
        let num = Self::num_of(&info.ty).ok_or_else(|| {
            Unsup::new(
                span,
                format!("state of type `{}`", self.ck.env.show(&info.ty)),
            )
        })?;
        // A `static state` has one score for the component type (LANGUAGE.md §5).
        let at = if info.is_static {
            crate::expand::static_path(self.ck, comp)
        } else {
            inst.clone()
        };
        Ok((self.names.state(&at, name), num))
    }

    fn lower_member(&mut self, b: &mut Fb, e: &Expr, base: &Expr, m: &str) -> Result<V, Unsup> {
        match self.name_ref(b.file, e) {
            Some(NameRef::Variant(en, i)) => Ok(V::Num(Arg::Const(*i as i32), Num::Enum(*en))),
            Some(NameRef::Inner(..)) => Ok(V::Elem(self.elem_of(&b.lx(), e)?)),
            // A vanilla item without an item component's tag (`honey_bottle.vanilla`).
            Some(NameRef::Native(n)) if n == "ItemType.vanilla" => match self.lower(b, base)? {
                V::Const(v) => match v.vanilla_item() {
                    Ok(x) => Ok(V::Const(x)),
                    // (A param given an item component: the checker sees only its type.)
                    Err(m) => {
                        self.diags
                            .push(crate::syntax::diag::Diagnostic::error(e.span, m));
                        Ok(V::Const(v))
                    }
                },
                _ => Err(Unsup::new(
                    e.span,
                    "`.vanilla` of an item chosen at runtime",
                )),
            },
            // Another component's `pub state` or `pub let` (`#biscuit.started`).
            Some(NameRef::State(c, s)) => {
                let p = self.elem_of(&b.lx(), base)?;
                let (h, n) = self.state_holder(&p, *c, s, e.span)?;
                Ok(V::Num(b.emit(n, |r| Op::Load(r, h)), n))
            }
            Some(NameRef::Let(c, n)) => {
                let p = self.elem_of(&b.lx(), base)?;
                self.let_v(b, &p, *c, n, e.span)
            }
            Some(NameRef::Property(pid)) => {
                let v = self
                    .tree
                    .node(&b.inst)
                    .and_then(|i| i.props.get(&PropKey::Decl(*pid)))
                    .map(|p| p.value.clone());
                match v {
                    Some(v) => self.value_v(b, &v, e.span),
                    None => Err(Unsup::new(
                        e.span,
                        format!("the property `{}`", self.src(e.span)),
                    )),
                }
            }
            Some(NameRef::Native(full)) if full.starts_with("Entity.") => match m {
                "health" => {
                    let r = self.ent_ref(&b.lx(), base)?;
                    Ok(V::Num(self.health_v(b, &r), Num::Int))
                }
                "alive" => {
                    let r = self.ent_ref(&b.lx(), base)?;
                    Ok(V::Num(self.alive_v(b, &r), Num::Bool))
                }
                // An entity known only at runtime (`by`): where it is now, if a player.
                "room" => match self.runtime_ent_context(&b.lx(), base) {
                    Some(ctx) => Ok(V::RoomOf(ctx)),
                    None => Ok(V::Elem(self.elem_of(&b.lx(), e)?)),
                },
                _ => Err(Unsup::new(e.span, format!("`{}`", self.src(e.span)))),
            },
            // A block's own state (`valve.powered`, `hatch.open`).
            Some(NameRef::Native(full)) if crate::check::fields::is_block_field(full) => {
                let p = self.elem_of(&b.lx(), base)?;
                let h = self.block_field_score(&p, m, e.span)?;
                Ok(V::Num(b.emit(Num::Bool, |r| Op::Load(r, h)), Num::Bool))
            }
            Some(NameRef::Native(full)) if full == "Player.room" => {
                match self.lower(b, strip_opt(base))? {
                    V::Player => Ok(V::RoomOf(format!("as {}", cmd::SELF_PLAYER))),
                    _ => Err(Unsup::new(e.span, format!("`{}`", self.src(e.span)))),
                }
            }
            _ => Err(Unsup::new(e.span, format!("`{}`", self.src(e.span)))),
        }
    }

    /// An entity's health, read now.
    pub fn health_v(&self, b: &mut Fb, r: &EntRef) -> Arg {
        let (ctx, command, seen) = self.health_query(r);
        b.emit(Num::Int, |x| Op::Query(x, ctx, command, seen))
    }

    /// Whether an entity is alive, read now.
    pub fn alive_v(&mut self, b: &mut Fb, r: &EntRef) -> Arg {
        match self.alive_read(r) {
            Alive::Dead(h) => {
                let dead = b.emit(Num::Bool, |x| Op::Load(x, h));
                b.not(dead)
            }
            Alive::Test(conds, seen) => b.emit(Num::Bool, |x| Op::Test(x, conds, seen)),
        }
    }

    /// The `let` member `name` of component `comp`, read in its instance at `inst`: its value,
    /// lowered there.
    pub fn let_v(
        &mut self,
        b: &mut Fb,
        inst: &Path,
        comp: CompId,
        name: &str,
        span: Span,
    ) -> Result<V, Unsup> {
        let ck: &'a crate::check::Checked = self.ck;
        let decl = crate::check::let_decl(ck, comp, name)
            .ok_or_else(|| Unsup::new(span, format!("the `let` `{name}`")))?;
        if self.let_depth >= MAX_LET_DEPTH {
            return Err(Unsup::new(
                span,
                format!("the `let` `{name}`, which reads itself"),
            ));
        }
        self.let_depth += 1;
        let file = ck.env.comp(comp).file;
        let r = self.elsewhere(b, inst, file, |c, b| c.lower(b, &decl.value));
        self.let_depth -= 1;
        r
    }

    /// Whether the element at `p` is a `t` (`s is ref step`, `x is ref Region`): its component, or
    /// its kind or a subkind of it. A component's kind is its root's (a group-rooted one's the
    /// union of what its group holds, every alternative of which must be a `t`); one rooted in a
    /// placeholder is no kind in particular, only an `Element`.
    pub fn is_a(&self, p: &Path, t: Option<&Ty>) -> bool {
        let Some(Ty::Elem(et)) = t else {
            return false;
        };
        if let Some(c) = et.comp {
            return self.comp_of(p) == Some(c);
        }
        if et.kind == crate::check::types::KindId::ELEMENT {
            return true;
        }
        let env = &self.ck.env;
        let kind = match self.tree.node(p).map(|n| &n.kind) {
            Some(Kind::Component { comp, .. }) => Some(env.comp(*comp).kind.clone()),
            Some(Kind::Vanilla { registry, .. }) => {
                Some(env.comp(env.vanilla_sig(*registry)).kind.clone())
            }
            Some(Kind::Native(n)) => env.native_comp(n).map(|c| env.comp(c).kind.clone()),
            _ => None,
        };
        let want = Ty::kind(et.kind);
        matches!(kind, Some(k) if !k.is_lenient() && env.fits(&k, &want))
    }

    /// A call of a user function in an expression: a call that runs to its end, its result in a
    /// register of its own.
    fn user_value_call(
        &mut self,
        b: &mut Fb,
        key: UnitKey,
        written: &[(usize, &Expr)],
        span: Span,
    ) -> Result<V, Unsup> {
        let unit = self
            .unit(&key)
            .ok_or_else(|| Unsup::new(span, "this call"))?;
        if unit.is_async {
            return Err(Unsup::new(
                span,
                "using the result of a function that waits",
            ));
        }
        let Some(num) = unit.ret else {
            return Err(Unsup::new(span, "this call's result"));
        };
        let args = self.bind_args(b, &key, written, span)?;
        let r = b.reg(num);
        let ret = self.names.var(&unit.path, "ret");
        b.op(Op::Call {
            key,
            func: unit.id.clone(),
            args,
            ret: Some((r, ret)),
        });
        Ok(V::Num(Arg::Reg(r), num))
    }

    fn lower_call(
        &mut self,
        b: &mut Fb,
        e: &Expr,
        callee: &Expr,
        args: &[ast::Arg],
    ) -> Result<V, Unsup> {
        let Some(info) = self.ck.table(b.file).calls.get(&e.id).cloned() else {
            return Err(Unsup::new(e.span, "this call"));
        };
        let by_param = |n: usize| {
            let mut out: Vec<Option<&Expr>> = vec![None; n];
            for (a, &i) in args.iter().zip(&info.args) {
                if let Some(slot) = out.get_mut(i) {
                    *slot = Some(&a.value);
                }
            }
            out
        };
        match &info.target {
            FnRef::User(..) => {
                let (key, written) = self.user_call_key(&b.lx(), callee, args, &info)?;
                self.user_value_call(b, key, &written, e.span)
            }
            FnRef::Native(f) => {
                let name = self.ck.env.native_fns[f.0 as usize].name.clone();
                match name.as_str() {
                    // Known when the map is compiled; the runtime has no sines.
                    "sin" | "cos" => {
                        let d = args
                            .first()
                            .ok_or_else(|| Unsup::new(e.span, "`sin` without an argument"))?;
                        let (a, n) = self.num(b, &d.value)?;
                        match b.widen(a, n) {
                            Arg::Const(v) => Ok(V::Num(
                                Arg::Const(Fixed::sin_cos(Fixed(v), name == "cos").0),
                                Num::Real,
                            )),
                            _ => Err(Unsup::new(
                                e.span,
                                format!("`{name}` of a value known only at runtime"),
                            )),
                        }
                    }
                    // An offset known when the map is compiled (`particles(..., offset:)`).
                    "vec" => {
                        let mut out = Vec::new();
                        for (a, n) in args.iter().zip(["x", "y", "z"]) {
                            let (x, xn) = self.num(b, &a.value)?;
                            match b.widen(x, xn) {
                                Arg::Const(v) => out.push((n.to_string(), Value::Real(Fixed(v)))),
                                _ => {
                                    return Err(Unsup::new(
                                        a.value.span,
                                        "an offset computed at runtime",
                                    ));
                                }
                            }
                        }
                        Ok(V::Const(Value::Native {
                            func: name.clone(),
                            args: out,
                        }))
                    }
                    "chance" => {
                        let p = args
                            .first()
                            .ok_or_else(|| Unsup::new(e.span, "`chance` without an argument"))?;
                        let (a, n) = self.num(b, &p.value)?;
                        let p = b.widen(a, n);
                        Ok(V::Num(
                            match p {
                                Arg::Const(v) if v <= 0 => Arg::Const(0),
                                Arg::Const(v) if v >= 100 => Arg::Const(1),
                                p => b.emit(Num::Bool, |r| Op::Chance(r, p)),
                            },
                            Num::Bool,
                        ))
                    }
                    "Party.near" => {
                        let bp = by_param(2);
                        let at = bp[0]
                            .ok_or_else(|| Unsup::new(e.span, "`party.near` without a place"))?;
                        let place = self.place_of(&b.lx(), at)?;
                        let r = match bp[1].map(|x| self.num(b, x)).transpose()? {
                            Some((Arg::Const(r), Num::Int)) if r > 0 => r as u32,
                            None => 16,
                            _ => {
                                return Err(Unsup::new(e.span, "a radius computed at runtime"));
                            }
                        };
                        Ok(V::Near(place, r))
                    }
                    "Party.any" => {
                        let bp = by_param(3);
                        let at = bp[0]
                            .ok_or_else(|| Unsup::new(e.span, "`party.any` without `near`"))?;
                        let place = self.place_of(&b.lx(), at)?;
                        let r = match bp[1].map(|x| self.num(b, x)).transpose()? {
                            Some((Arg::Const(r), Num::Int)) if r > 0 => r as u32,
                            _ => {
                                return Err(Unsup::new(
                                    e.span,
                                    "`party.any` without a fixed `within`",
                                ));
                            }
                        };
                        let holding = match bp[2] {
                            Some(h) => match self.lower(b, h)? {
                                V::Const(Value::None) => None,
                                V::Const(v) => Some(self.item_match(&v, h.span)?),
                                _ => return Err(Unsup::new(h.span, "an item chosen at runtime")),
                            },
                            None => None,
                        };
                        let (conds, seen) = self.any_near(&place, r, holding.as_ref());
                        Ok(V::Num(
                            b.emit(Num::Bool, |x| Op::Test(x, conds, seen)),
                            Num::Bool,
                        ))
                    }
                    "Party.size" => {
                        let ExprKind::Member(base, _) = &callee.kind else {
                            return Err(Unsup::new(e.span, "`size` without a party"));
                        };
                        let (context, sel, seen) = match self.lower(b, base)? {
                            V::Party => (
                                String::new(),
                                "@a".to_string(),
                                Seen::Not(Unseen::PartySize),
                            ),
                            V::Near(place, r) => (
                                self.place_context(&place),
                                cmd::players_within(r),
                                Seen::Not(Unseen::PartyNear),
                            ),
                            V::Inside(p) => (
                                String::new(),
                                self.inside_selector(&p),
                                Seen::By(Source::Region(p)),
                            ),
                            _ => return Err(Unsup::new(base.span, "`size` of this")),
                        };
                        let command = cmd::count_entities(&sel);
                        Ok(V::Num(
                            b.emit(Num::Int, |r| Op::Query(r, context, command, seen)),
                            Num::Int,
                        ))
                    }
                    // The players in an element's box (the region poll tags them).
                    "Party.inside" => {
                        let at = args
                            .first()
                            .ok_or_else(|| Unsup::new(e.span, "`party.inside` without a place"))?;
                        let p = self.elem_of(&b.lx(), &at.value)?;
                        self.inside_elem(&p, at.value.span)
                    }
                    // One online player, chosen at runtime (LANGUAGE.md §11).
                    "Party.random" => match &callee.kind {
                        ExprKind::Member(base, _) if matches!(self.lower(b, base)?, V::Party) => {
                            Ok(V::Picked(Picked::Random))
                        }
                        _ => Err(Unsup::new(e.span, "`random` of this")),
                    },
                    "Room.random_edge" => {
                        let ExprKind::Member(base, _) = &callee.kind else {
                            return Err(Unsup::new(e.span, "`random_edge` without a room"));
                        };
                        let room = self.elem_of(&b.lx(), base)?;
                        Ok(V::Spots(self.edge_spots(&room)))
                    }
                    n if is_item_fn(n) => {
                        let recv = match &callee.kind {
                            ExprKind::Member(base, _) => self.lower(b, base)?,
                            _ => {
                                return Err(Unsup::new(
                                    e.span,
                                    format!("`{n}` without a receiver"),
                                ));
                            }
                        };
                        let bp = by_param(2);
                        let item = bp[0]
                            .ok_or_else(|| Unsup::new(e.span, format!("`{n}` without an item")))?;
                        let item = match self.lower(b, item)? {
                            V::Const(v) => self.item_match(&v, item.span)?,
                            _ => return Err(Unsup::new(item.span, "an item chosen at runtime")),
                        };
                        let count = match bp[1] {
                            Some(c) => Some(self.num(b, c)?.0),
                            None => None,
                        };
                        let who = match recv {
                            V::Party => Who::Party,
                            V::Player => Who::Player,
                            _ => {
                                return Err(Unsup::new(
                                    callee.span,
                                    format!("`{}` on this value", self.src(callee.span)),
                                ));
                            }
                        };
                        self.item_v(b, n, who, &item, count, e.span)
                    }
                    _ => Err(Unsup::new(
                        e.span,
                        format!("`{}` in an expression", self.src(callee.span)),
                    )),
                }
            }
            FnRef::Unknown => Err(Unsup::new(e.span, "a placeholder's function")),
        }
    }

    /// An item (`oswins_lantern`, `emerald`) as what checks match.
    /// An item component counts the ones built on it too; a vanilla item, every stack of it
    /// (item components' stacks made of it too), unless it is `x.vanilla` (docs/SCRIPT.md, "Items").
    pub fn item_match(&self, v: &Value, span: Span) -> Result<ItemMatch, Unsup> {
        let namespaced = crate::world::block::namespaced;
        match v {
            Value::ItemComponent(name) => {
                let mut family = self.ck.item_family(name);
                if family.is_empty() {
                    family.push(name.clone());
                }
                Ok(ItemMatch::Component(family))
            }
            Value::Id {
                kind: RegistryKind::Item,
                id,
            } => Ok(ItemMatch::Item(namespaced(id))),
            Value::VanillaItem(id) => Ok(ItemMatch::Vanilla(namespaced(id))),
            _ => Err(Unsup::new(span, format!("`{v}` as an item"))),
        }
    }

    /// An item check that only reads (`has`, `count`, `holds`); `None` for the others. `has` is
    /// "a count of at least one", over the whole inventory (with armour, off hand, crafting grid
    /// and cursor); `holds` is either hand.
    pub fn item_check(b: &mut Fb, name: &str, who: Who, item: &ItemMatch) -> Option<Arg> {
        let pred = cmd::item_predicate(item);
        let items = || Seen::By(Source::Items);
        Some(match name.rsplit('.').next().unwrap_or(name) {
            "has" => {
                let command = cmd::count_items(who.selector(), &pred);
                let n = b.emit(Num::Int, |r| Op::Query(r, String::new(), command, items()));
                b.cmp(Cmp::Ge, n, Arg::Const(1))
            }
            "count" => {
                let command = cmd::count_items(who.selector(), &pred);
                b.emit(Num::Int, |r| Op::Query(r, String::new(), command, items()))
            }
            "holds" if who == Who::Player => {
                let conds = cmd::holds_item(&pred);
                b.emit(Num::Bool, |r| Op::Test(r, conds, Seen::Not(Unseen::Holds)))
            }
            _ => return None,
        })
    }

    /// An item built-in (`Party.has`, `Player.take`...; see [`is_item_fn`]).
    pub fn item_v(
        &mut self,
        b: &mut Fb,
        name: &str,
        who: Who,
        item: &ItemMatch,
        count: Option<Arg>,
        span: Span,
    ) -> Result<V, Unsup> {
        if let Some(a) = Self::item_check(b, name, who, item) {
            let n = if name.ends_with(".count") {
                Num::Int
            } else {
                Num::Bool
            };
            return Ok(V::Num(a, n));
        }
        let pred = cmd::item_predicate(item);
        match name.rsplit('.').next().unwrap_or(name) {
            "take" => {
                let n = match count {
                    None => 1,
                    Some(Arg::Const(v)) => v,
                    Some(_) => return Err(Unsup::new(span, "taking a count computed at runtime")),
                };
                if n <= 0 {
                    return Ok(V::bool(true));
                }
                let helper = match who {
                    Who::Party => Some(self.take_helper(item, &pred, n)),
                    Who::Player => None,
                };
                let out = b.reg(Num::Bool);
                b.op(Op::Take {
                    out,
                    who,
                    pred,
                    n,
                    helper,
                });
                Ok(V::Num(Arg::Reg(out), Num::Bool))
            }
            _ => Err(Unsup::new(span, format!("`{name}`"))),
        }
    }

    /// The function a party's take runs as each player (one per item and size; see
    /// [`super::take_helper`]).
    fn take_helper(&mut self, item: &ItemMatch, pred: &str, n: i32) -> ResourceId {
        let key = match item {
            ItemMatch::Component(c) => format!("c.{}", crate::script::names::segment(&c.join("-"))),
            ItemMatch::Item(id) => format!(
                "i.{}",
                crate::script::names::segment(id.strip_prefix("minecraft:").unwrap_or(id))
            ),
            ItemMatch::Vanilla(id) => format!(
                "v.{}",
                crate::script::names::segment(id.strip_prefix("minecraft:").unwrap_or(id))
            ),
        };
        let mut top = 1;
        while top <= n / 2 {
            top *= 2;
        }
        let id = self.names.id(&format!("rml.take/{key}.{top}"));
        if !self.out.contains_key(&id) {
            let f = super::take_helper(&self.names, pred, top * 2 - 1);
            self.emit_fn(id.clone(), f);
        }
        id
    }

    /// A value expansion computed (an attribute, a param, a property, a state's initial value).
    pub fn value_v(&mut self, b: &mut Fb, v: &Value, span: Span) -> Result<V, Unsup> {
        Ok(match v {
            Value::Int(n) => V::Num(Arg::Const(*n), Num::Int),
            Value::Real(x) => V::Num(Arg::Const(x.0), Num::Real),
            Value::Bool(x) => V::bool(*x),
            Value::Enum { ty, variant } => {
                let (c, n) = self.enum_const(ty, variant, span)?;
                V::Num(Arg::Const(c), n)
            }
            Value::Text(t) => V::Text(vec![Piece::Lit(t.clone())]),
            Value::Rich(r) => V::Text(Piece::of_rich(r)),
            Value::Ref(t) => V::Elem(
                self.tree
                    .target(t)
                    .ok_or_else(|| Unsup::new(span, format!("`{t}` (not placed)")))?,
            ),
            Value::Runtime(r) => self.residual(b, r, span)?,
            Value::Unknown(t) => return Err(Unsup::new(span, format!("`{t}` (a placeholder)"))),
            Value::Markup(_) | Value::List(_) | Value::Styles(_) | Value::Range { .. } => {
                return Err(Unsup::new(span, format!("the value `{v}`")));
            }
            v => V::Const(v.clone()),
        })
    }

    fn enum_const(&self, ty: &str, variant: &str, span: Span) -> Result<(i32, Num), Unsup> {
        for (i, en) in self.ck.env.enums.iter().enumerate() {
            if en.name == ty
                && let Some(k) = en.variants.iter().position(|v| v == variant)
            {
                return Ok((k as i32, Num::Enum(crate::check::types::EnumId(i as u32))));
            }
        }
        Err(Unsup::new(span, format!("`{ty}.{variant}`")))
    }

    /// A residual (a value reading runtime state).
    pub fn residual(&mut self, b: &mut Fb, r: &Residual, span: Span) -> Result<V, Unsup> {
        let num = |c: &mut Self, b: &mut Fb, r: &Residual| match c.residual(b, r, span)? {
            V::Num(a, n) => Ok((a, n)),
            _ => Err(Unsup::new(span, format!("`{r}` as a number"))),
        };
        match r {
            Residual::Const(v) => self.value_v(b, v, span),
            Residual::State { owner, name } => {
                let p = Path(owner.split('/').map(String::from).collect());
                let comp = self
                    .comp_of(&p)
                    .ok_or_else(|| Unsup::new(span, format!("the state `{name}`")))?;
                let (h, n) = self.state_holder(&p, comp, name, span)?;
                Ok(V::Num(b.emit(n, |x| Op::Load(x, h)), n))
            }
            Residual::Via { value, .. } => self.residual(b, value, span),
            // Another component's `pub state` or `pub let` (`#biscuit.started`).
            Residual::Member(base, field) => match &**base {
                Residual::Const(Value::Ref(t)) => {
                    let p = self
                        .tree
                        .target(t)
                        .ok_or_else(|| Unsup::new(span, format!("`{t}` (not placed)")))?;
                    self.member_of_elem(b, &p, field, span)
                }
                _ => Err(Unsup::new(span, format!("`{r}`"))),
            },
            Residual::Unary(UnOp::Not, a) => {
                let (a, _) = num(self, b, a)?;
                Ok(V::Num(b.not(a), Num::Bool))
            }
            Residual::Unary(UnOp::Neg, a) => {
                let (a, n) = num(self, b, a)?;
                Ok(V::Num(b.neg(a, n), n))
            }
            Residual::Binary(op, x, y) => {
                self.binary_src(b, *op, Src::Res(x, span), Src::Res(y, span), span)
            }
            Residual::If(c, x, y) => {
                let (c, _) = num(self, b, c)?;
                self.if_value(b, c, Src::Res(x, span), Src::Res(y, span), span)
            }
            Residual::Styled(st, a) => {
                let inner = self.residual(b, a, span)?;
                let pieces = self.v_text(inner, span)?;
                Ok(V::Text(vec![Piece::Styled(st.clone(), pieces)]))
            }
            Residual::Builtin(x) => Err(Unsup::new(span, format!("`{x}` here"))),
            Residual::Range(..) => Err(Unsup::new(span, "a range here")),
            Residual::Hovered(h, a) => {
                let h = self.residual(b, h, span)?;
                let hover = Piece::merge(self.v_text(h, span)?);
                let a = self.residual(b, a, span)?;
                let body = Piece::merge(self.v_text(a, span)?);
                Ok(V::Text(vec![Piece::Hover(hover, body)]))
            }
            Residual::Clicked(attr, v, a) => {
                let v = self.residual(b, v, span)?;
                let value = Piece::merge(self.v_text(v, span)?);
                if value
                    .iter()
                    .any(|p| matches!(p, Piece::Int(_) | Piece::Real(_)))
                {
                    return Err(Unsup::new(
                        span,
                        "a number that changes at runtime in a click action",
                    ));
                }
                let a = self.residual(b, a, span)?;
                let body = Piece::merge(self.v_text(a, span)?);
                Ok(V::Text(vec![Piece::Click(attr.clone(), value, body)]))
            }
            // `party.has(x)` in an attribute (a quest step's `done`).
            Residual::Call {
                func,
                recv: Some(recv),
                args,
                owner: None,
                ..
            } if is_item_fn(func) => {
                let who = match &**recv {
                    Residual::Builtin(x) if x == "party" => Who::Party,
                    Residual::Builtin(x) if x == "player" => Who::Player,
                    _ => return Err(Unsup::new(span, format!("`{r}`"))),
                };
                let item = match args.first() {
                    Some(Residual::Const(v)) => self.item_match(v, span)?,
                    _ => return Err(Unsup::new(span, format!("`{r}`"))),
                };
                let n = if func.ends_with(".count") {
                    Num::Int
                } else {
                    Num::Bool
                };
                Self::item_check(b, func, who, &item)
                    .map(|a| V::Num(a, n))
                    .ok_or_else(|| {
                        // `take`: an action, which a value can't follow (the field table).
                        match crate::check::fields::unseen_native(func) {
                            Some(u) => Unsup::unseen(span, u),
                            None => Unsup::new(span, format!("`{r}` in an attribute")),
                        }
                    })
            }
            // `party.inside(x)`, and its `size()`.
            Residual::Call {
                func,
                recv: Some(recv),
                args,
                ..
            } if func == "Party.inside"
                && matches!(&**recv, Residual::Builtin(x) if x == "party") =>
            {
                match args.first() {
                    Some(Residual::Const(Value::Ref(t))) => {
                        let p = self
                            .tree
                            .target(t)
                            .ok_or_else(|| Unsup::new(span, format!("`{t}` (not placed)")))?;
                        self.inside_elem(&p, span)
                    }
                    _ => Err(Unsup::new(span, format!("`{r}`"))),
                }
            }
            Residual::Call {
                func,
                recv: Some(recv),
                ..
            } if func == "Party.size" => {
                // Everyone online: the field table's reason (docs/SCRIPT.md, "Fields"); those
                // `near` a place: the `near`'s, from lowering it.
                if matches!(&**recv, Residual::Builtin(x) if x == "party") {
                    return Err(Unsup::unseen(span, Unseen::PartySize));
                }
                match self.residual(b, recv, span)? {
                    V::Inside(p) => {
                        let command = cmd::count_entities(&self.inside_selector(&p));
                        let seen = Seen::By(Source::Region(p));
                        Ok(V::Num(
                            b.emit(Num::Int, |x| Op::Query(x, String::new(), command, seen)),
                            Num::Int,
                        ))
                    }
                    V::Near(..) => Err(Unsup::unseen(span, Unseen::PartyNear)),
                    _ => Err(Unsup::new(span, format!("`{r}`"))),
                }
            }
            // A component's own function (or one of another placed component): called as is.
            Residual::Call {
                func,
                recv,
                args,
                owner: Some(owner),
                params,
            } => self.residual_user_call(b, func, recv.as_deref(), args, owner, params, span),
            // A built-in the field table says can't be observed (`party.any(...)`), or one this
            // can't lower.
            Residual::Call { func, .. } => Err(match crate::check::fields::unseen_native(func) {
                Some(u) => Unsup::unseen(span, u),
                None => Unsup::new(span, format!("`{r}`")),
            }),
        }
    }

    /// The players inside element `p`'s box (`party.inside(p)`).
    pub fn inside_elem(&mut self, p: &Path, span: Span) -> Result<V, Unsup> {
        if self.tree.region_box(p).is_none() {
            return Err(Unsup::new(
                span,
                "`party.inside` of an element that takes no place in the world",
            ));
        }
        self.inside_selector(p);
        Ok(V::Inside(p.clone()))
    }

    /// A user function called in a value expansion computed (`{% if lit_count() > 2 %}`): the
    /// function of the instance at `owner` (or of the component `recv` names), the arguments by
    /// param index.
    #[allow(clippy::too_many_arguments)]
    fn residual_user_call(
        &mut self,
        b: &mut Fb,
        func: &str,
        recv: Option<&Residual>,
        args: &[Residual],
        owner: &str,
        params: &[usize],
        span: Span,
    ) -> Result<V, Unsup> {
        let inst = match recv {
            None => Path(owner.split('/').map(String::from).collect()),
            Some(Residual::Const(Value::Ref(t))) => self
                .tree
                .target(t)
                .ok_or_else(|| Unsup::new(span, format!("`{t}` (not placed)")))?,
            Some(_) => return Err(Unsup::new(span, format!("calling `{func}` on this"))),
        };
        let member = MemberRef::Fn(func.to_string());
        let decl = self.decl(&inst, &member).ok_or_else(|| {
            Unsup::new(span, format!("`{func}()` (not a function of this element)"))
        })?;
        let mut by_param: Vec<Option<&Residual>> = vec![None; decl.params.len()];
        for (a, &i) in args.iter().zip(params) {
            if let Some(slot) = by_param.get_mut(i) {
                *slot = Some(a);
            }
        }
        let mut elems = Vec::new();
        for (p, a) in decl.params.iter().zip(&by_param) {
            if crate::script::is_elem_param(&self.ty(decl.file, &p.ty)) {
                match a {
                    Some(Residual::Const(Value::Ref(t))) => elems.push(
                        self.tree
                            .target(t)
                            .ok_or_else(|| Unsup::new(span, format!("`{t}` (not placed)")))?,
                    ),
                    _ => {
                        return Err(Unsup::new(
                            span,
                            format!("`{func}()` without its element param `{}`", p.name.name),
                        ));
                    }
                }
            }
        }
        let key = self.canon(UnitKey {
            inst,
            member,
            elems,
        });
        let unit = self
            .unit(&key)
            .ok_or_else(|| Unsup::new(span, format!("`{func}()`")))?;
        if unit.is_async {
            return Err(Unsup::new(
                span,
                format!("the result of `{func}()`, which waits"),
            ));
        }
        let Some(num) = unit.ret else {
            return Err(Unsup::new(
                span,
                format!("`{func}()`, which returns nothing"),
            ));
        };
        // The arguments in the order they were written, then the defaults.
        let mut vals: Vec<Option<Arg>> = vec![None; unit.params.len()];
        let mut order: Vec<usize> = params.to_vec();
        order.extend((0..unit.params.len()).filter(|i| !params.contains(i)));
        for i in order {
            let Some((pname, slot)) = unit.params.get(i) else {
                continue;
            };
            let Slot::Var(_, n) = slot else {
                if matches!(slot, Slot::Elem) {
                    continue;
                }
                return Err(Unsup::new(
                    span,
                    format!("`{func}()`'s param `{pname}` in a value"),
                ));
            };
            let (a, an) = match by_param.get(i).copied().flatten() {
                Some(a) => match self.residual(b, a, span)? {
                    V::Num(a, n) => (a, n),
                    _ => {
                        return Err(Unsup::new(span, format!("`{func}()`'s argument `{pname}`")));
                    }
                },
                None => {
                    let default = decl
                        .params
                        .get(i)
                        .and_then(|p| p.default.as_ref())
                        .ok_or_else(|| {
                            Unsup::new(span, format!("`{func}()` without its param `{pname}`"))
                        })?;
                    let (inst, file) = (key.inst.clone(), decl.file);
                    self.elsewhere(b, &inst, file, |c, b| c.num(b, default))?
                }
            };
            vals[i] = Some(b.coerce(a, an, *n));
        }
        let mut bound = Vec::new();
        for ((_, slot), v) in unit.params.iter().zip(vals) {
            if let (Slot::Var(h, _), Some(v)) = (slot, v) {
                bound.push((h.clone(), v));
            }
        }
        let r = b.reg(num);
        let ret = self.names.var(&unit.path, "ret");
        b.op(Op::Call {
            key,
            func: unit.id.clone(),
            args: bound,
            ret: Some((r, ret)),
        });
        Ok(V::Num(Arg::Reg(r), num))
    }

    /// A public member of the component instance at `p`, read from outside: its `pub state` or
    /// `pub let` `field`, or an entity's field, or a block's own state.
    pub fn member_of_elem(
        &mut self,
        b: &mut Fb,
        p: &Path,
        field: &str,
        span: Span,
    ) -> Result<V, Unsup> {
        // An entity's fields (`boss.alive`, `boss.health`): docs/SCRIPT.md, "Reactive sources".
        if let Some(e) = self.entity_of(p) {
            let shown = || {
                self.tree
                    .node(p)
                    .map_or_else(|| p.to_string(), |n| format!("<{}>", n.tag))
            };
            if self.is_template(&e) {
                // `alive` and `health` of one of many can't be observed (the field table);
                // anything else of it isn't a field at all.
                return Err(
                    match crate::check::fields::field(crate::check::fields::Owner::Entity, field)
                        .filter(|f| f.native.is_some())
                    {
                        Some(f) if f.name == "room" => Unsup::unseen(span, Unseen::EntityRoom),
                        Some(f) => Unsup::unseen(span, Unseen::OneOfMany(f.name)),
                        None => Unsup::new(
                            span,
                            format!("`.{field}` of {} (one of a spawner's many mobs)", shown()),
                        ),
                    },
                );
            }
            let r = EntRef::One(e);
            match field {
                "alive" => return Ok(V::Num(self.alive_v(b, &r), Num::Bool)),
                "health" => return Ok(V::Num(self.health_v(b, &r), Num::Int)),
                "room" => return Err(Unsup::unseen(span, Unseen::EntityRoom)),
                _ => {}
            }
        }
        if let Some(comp) = self.comp_of(p) {
            let info = self.ck.env.comp(comp);
            if info.states.contains_key(field) {
                let (h, n) = self.state_holder(p, comp, field, span)?;
                return Ok(V::Num(b.emit(n, |x| Op::Load(x, h)), n));
            }
            if info.lets.contains_key(field) {
                return self.let_v(b, p, comp, field, span);
            }
        }
        if crate::check::fields::is_block_field(&format!("Prop.{field}")) {
            let h = self.block_field_score(p, field, span)?;
            return Ok(V::Num(b.emit(Num::Bool, |x| Op::Load(x, h)), Num::Bool));
        }
        Err(Unsup::new(span, format!("`.{field}` of this element")))
    }

    /// The element a `Target` names, for reads like `#q.step.completed`.
    pub fn target_path(&self, t: &Target) -> Option<Path> {
        self.tree.target(t)
    }

    /// The stack a `give` gives: a vanilla item type (one), or an item component or item element
    /// built at compile time (expansion made it: [`crate::expand::Instance::script_items`]).
    /// `Ok(None)` after an error (a param of the element that is only known at runtime).
    pub fn give_stack(
        &mut self,
        b: &mut Fb,
        item: &Expr,
    ) -> Result<Option<crate::world::ItemStack>, Unsup> {
        let built = self
            .tree
            .node(&b.inst)
            .and_then(|n| n.script_items.iter().find(|(id, _)| *id == item.id))
            .map(|(_, i)| i);
        if let Some(built) = built {
            let mut bad = false;
            for n in built.walk() {
                for a in &n.attrs {
                    let why = match &a.value {
                        v if v.is_runtime() => "depends on runtime state",
                        Value::Unknown(_) => {
                            "isn't known at compile time (a `let` or a function's param)"
                        }
                        _ => continue,
                    };
                    bad = true;
                    self.diags.push(
                        crate::syntax::diag::Diagnostic::error(
                            a.span.unwrap_or(n.span),
                            format!(
                                "an item given by a script is built at compile time, but its `{}` {why}",
                                a.name
                            ),
                        )
                        .note("give it a value known when the map is compiled: a literal, or a param of this component"),
                    );
                }
            }
            if bad {
                return Ok(None);
            }
            return crate::items::stack(self.initial, built)
                .map(Some)
                .ok_or_else(|| Unsup::new(item.span, "giving this"));
        }
        let m = b.mark();
        let scope = std::mem::take(&mut b.scope);
        let v = self.lower(b, item);
        b.scope = scope;
        b.rollback(m);
        match v? {
            V::Const(
                Value::Id {
                    kind: RegistryKind::Item,
                    id,
                }
                | Value::VanillaItem(id),
            ) => Ok(Some(crate::world::ItemStack::new(&id, 1))),
            _ => Err(Unsup::new(item.span, "giving an item chosen at runtime")),
        }
    }
}

/// A draw in `lo..=hi`; one value is no draw (the game has none of one value).
pub fn draw(b: &mut Fb, lo: i32, hi: i32, n: Num) -> Arg {
    let (lo, hi) = (lo.min(hi), lo.max(hi));
    if lo == hi {
        return Arg::Const(lo);
    }
    b.emit(n, |r| Op::Draw(r, lo, hi))
}

/// A number that may be none: whether it is there, and its value (0 for `none`). `None`: not a
/// number.
pub fn opt_parts(v: &V) -> Option<(Arg, Arg, Num)> {
    Some(match v {
        V::Num(a, n) => (Arg::Const(1), *a, *n),
        V::Opt(p, a, n) => (*p, *a, *n),
        V::Const(Value::None) => (Arg::Const(0), Arg::Const(0), Num::Int),
        _ => return None,
    })
}
