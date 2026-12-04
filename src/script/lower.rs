//! Lowering: source expressions (and expansion's residual values) become runtime IR
//! ([`super::ir`]), text pieces ([`super::text`]) or compile-time things (elements, sounds,
//! durations).
//!
//! Names come from the checker's tables, never re-resolved: a component's `state` is its
//! instance's score; a param or property is the value expansion computed for this instance
//! (a constant, or a residual reading state); a `ref` or `#id` is an element, known at compile
//! time; a function's element params are fixed per unit. What the runtime can't hold yet
//! (text state, lists, entity fields, `party.near`...) is an [`Unsup`], which makes the
//! statement using it a warning.

use super::ir::{self, CallIr, Inv, Ir, Num, Seen, Who};
use super::sources::Source;
use super::text::Piece;
use super::{Compiler, MemberRef, Slot, UnitKey, Unsup};
use crate::check::fields::Unseen;
use crate::check::types::{CompId, FnRef, Ty};
use crate::check::{CallInfo, Conversion, NameRef};
use crate::datapack::ResourceId;
use crate::expand::value::{Fixed, Residual, Target, Value};
use crate::expand::{Kind, Path, PropKey};
use crate::syntax::ast::{self, BinOp, Expr, ExprKind, StrPart, UnOp};
use crate::syntax::source::{FileId, Span};
use crate::version::commands::{self as cmd, ItemMatch};
use crate::version::registries::RegistryKind;

/// How deep `let` members may read each other (a guard against one reading itself).
const MAX_LET_DEPTH: u32 = 16;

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

/// The item built-ins that only read (`has`, `count`, `holds`) as IR; `None` for the others.
/// `has` is "a count of at least one", over the whole inventory (with armour, off hand,
/// crafting grid and cursor); `holds` is either hand.
pub fn item_check(name: &str, who: Who, item: &ItemMatch) -> Option<Ir> {
    let pred = cmd::item_predicate(item);
    let inv = |i: Inv| Ir::Inv(Box::new(i));
    Some(match name.rsplit('.').next().unwrap_or(name) {
        "has" => Ir::Cmp(
            ir::Cmp::Ge,
            Box::new(inv(Inv::Count(who, pred))),
            Box::new(Ir::Const(1, Num::Int)),
        ),
        "count" => inv(Inv::Count(who, pred)),
        "holds" if who == Who::Player => inv(Inv::Holds(pred)),
        _ => return None,
    })
}

/// A name in a function's scope.
#[derive(Clone, PartialEq, Debug)]
pub enum Local {
    /// An element (an element param, fixed per unit).
    Elem(Path),
    /// A number in a score (a `let`, a number param).
    Var(super::Holder, Num),
    /// Text known at compile time (a `let` of a constant string).
    Text(String),
    /// One entity of an element with many (a spawner's mob, in its handler): the element, and
    /// the score holding which one (its `<ns>.eid`).
    Ent(Path, super::Holder),
    /// Any entity or none (`by` in a `hurt` handler): the score holding its `<ns>.eid` (0:
    /// none).
    AnyEnt(super::Holder),
    /// A number that may be none (`let h = by.health;`): its value, and a bool score that is
    /// 1 while it is set.
    OptVar(super::Holder, super::Holder, Num),
    /// A `Player` param: the player the call runs as.
    Player,
    /// A player chosen at runtime (`let p = party.random();`).
    Picked(Picked),
    /// A value known when the map is compiled (a `{% for %}`'s variable inside `<text>`).
    Const(Value),
}

/// A player other than the one a call runs as: `party.random()` (LANGUAGE.md §11).
#[derive(Clone, PartialEq, Debug)]
pub enum Picked {
    /// Any one online player, chosen where it is used (`execute as @r`).
    Random,
    /// The player holding this tag (a `party.random()` kept in a `let` and used more than
    /// once: chosen once, then tagged).
    Tag(String),
}

/// What an expression lowers to.
#[derive(Clone, PartialEq, Debug)]
pub enum RVal {
    Num(Ir),
    Text(Vec<Piece>),
    /// An element, by path (compile time).
    Elem(Path),
    Party,
    Player,
    /// Anything else known at compile time: durations, ids, items, events, `none`.
    Const(Value),
    /// Players near a place (`party.near(boss, 24)`): its radius.
    Near(super::entities::Place, u32),
    /// The players inside an element's box (`party.inside(hall)`).
    Inside(Path),
    /// Spots to choose one of at runtime (`room.random_edge()`).
    Spots(Vec<[f64; 3]>),
    /// Any entity or none (an `Entity?` param): its id's score, 0 for none.
    AnyEnt(super::Holder),
    /// A number that may be none (`by.health`, `player?.holds(x)`): whether it is there (a
    /// bool), and its value when it is.
    OptNum(Ir, Ir),
    /// A player chosen at runtime (`party.random()`).
    Picked(Picked),
    /// The room a player is in now (`player.room`, `by.room`): the `execute` subcommands
    /// running as that entity, whose room id is its `<ns>.room` score (none: unset).
    RoomOf(String),
}

/// A number that may be none: whether it is there, and its value (0 for `none`). `None`: not a
/// number.
pub fn opt_parts(v: &RVal) -> Option<(Ir, Ir)> {
    Some(match v {
        RVal::Num(ir) => (Ir::bool(true), ir.clone()),
        RVal::OptNum(p, ir) => (p.clone(), ir.clone()),
        RVal::Const(Value::None) => (Ir::bool(false), Ir::Const(0, Num::Int)),
        _ => return None,
    })
}

/// The value inside any `x?` (`by` in `by?`): what lowers, while the chain or call around it
/// tests its presence.
pub fn strip_opt(e: &Expr) -> &Expr {
    match &e.kind {
        ExprKind::Opt(x) => strip_opt(x),
        _ => e,
    }
}

/// Where an expression is lowered: the component instance, the file (for the checker's
/// tables) and the function's scope.
pub struct Lx<'s> {
    pub inst: &'s Path,
    pub file: FileId,
    pub scope: &'s [(String, Local)],
    /// The unit being compiled (to reject recursive calls), if any.
    pub unit: Option<&'s UnitKey>,
}

impl Lx<'_> {
    pub fn local(&self, name: &str) -> Option<&Local> {
        self.scope
            .iter()
            .rev()
            .find(|(n, _)| n == name)
            .map(|(_, l)| l)
    }
}

impl<'a> Compiler<'a> {
    fn name_ref(&self, file: FileId, e: &Expr) -> Option<&'a NameRef> {
        let ck: &'a crate::check::Checked = self.ck;
        ck.table(file).names.get(&e.id)
    }

    /// The element an expression names, at compile time.
    pub fn elem_of(&self, lx: &Lx<'_>, e: &Expr) -> Result<Path, Unsup> {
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

    pub fn src(&self, span: Span) -> &'a str {
        let ck: &'a crate::check::Checked = self.ck;
        let f = ck.program.sources.get(span.file);
        f.text
            .get(span.start as usize..span.end as usize)
            .unwrap_or("")
    }

    /// The unit a user-function call runs, and its arguments by param index.
    pub fn user_call_key<'e>(
        &self,
        lx: &Lx<'_>,
        callee: &Expr,
        args: &'e [ast::Arg],
        info: &CallInfo,
    ) -> Result<(UnitKey, Vec<Option<&'e Expr>>), Unsup> {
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
        let mut by_param: Vec<Option<&'e Expr>> = vec![None; decl.params.len()];
        for (a, &i) in args.iter().zip(&info.args) {
            if let Some(slot) = by_param.get_mut(i) {
                *slot = Some(&a.value);
            }
        }
        let mut elems = Vec::new();
        for (p, a) in decl.params.iter().zip(&by_param) {
            if super::is_elem_param(&self.ty(decl.file, &p.ty)) {
                match a {
                    Some(a) => elems.push(self.elem_of(lx, a)?),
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
            by_param,
        ))
    }

    /// The values a unit's number params get: from the arguments, else their defaults.
    pub fn bind_args(
        &mut self,
        lx: &Lx<'_>,
        key: &UnitKey,
        by_param: &[Option<&Expr>],
        span: Span,
    ) -> Result<Vec<(super::Holder, Ir)>, Unsup> {
        let unit = self
            .unit(key)
            .ok_or_else(|| Unsup::new(span, "this call"))?;
        let decl = self
            .decl(&key.inst, &key.member)
            .ok_or_else(|| Unsup::new(span, "this call"))?;
        let mut out = Vec::new();
        for (i, (pname, slot)) in unit.params.iter().enumerate() {
            match slot {
                Slot::Elem => {}
                // The same entity the caller has (one of a spawner's mobs, in its handler).
                Slot::Ent(h) => {
                    let src =
                        by_param
                            .get(i)
                            .copied()
                            .flatten()
                            .and_then(|a| match &strip_opt(a).kind {
                                ExprKind::Name(n) => match lx.local(&n.name) {
                                    Some(Local::Ent(_, src)) => Some(src.clone()),
                                    _ => None,
                                },
                                _ => None,
                            });
                    match src {
                        Some(src) => out.push((h.clone(), Ir::Score(src, Num::Int))),
                        None => {
                            return Err(Unsup::new(
                                span,
                                format!("passing `{pname}` (one of a spawner's mobs) from here"),
                            ));
                        }
                    }
                }
                // The same entity (or none) the caller has.
                Slot::AnyEnt(h) => {
                    let src =
                        by_param
                            .get(i)
                            .copied()
                            .flatten()
                            .and_then(|a| match &strip_opt(a).kind {
                                ExprKind::Name(n) => match lx.local(&n.name) {
                                    Some(Local::AnyEnt(src)) => {
                                        Some(Ir::Score(src.clone(), Num::Int))
                                    }
                                    _ => None,
                                },
                                ExprKind::None => Some(Ir::Const(0, Num::Int)),
                                _ => None,
                            });
                    match src {
                        Some(ir) => out.push((h.clone(), ir)),
                        None => {
                            return Err(Unsup::new(
                                span,
                                format!("passing `{pname}` (an `Entity?`) from here"),
                            ));
                        }
                    }
                }
                Slot::Var(h, num) => {
                    let ir = match by_param.get(i).copied().flatten() {
                        Some(a) => self.num(lx, a)?,
                        None => match decl.params.get(i).and_then(|p| p.default.as_ref()) {
                            Some(d) => {
                                let dlx = Lx {
                                    inst: &key.inst,
                                    file: decl.file,
                                    scope: &[],
                                    unit: None,
                                };
                                self.num(&dlx, d)?
                            }
                            None => {
                                return Err(Unsup::new(
                                    span,
                                    format!("a missing argument `{pname}`"),
                                ));
                            }
                        },
                    };
                    out.push((h.clone(), ir::coerce(ir, *num)));
                }
                // One left out is none.
                Slot::OptVar(h, set, num) => {
                    let (v, at) = match by_param.get(i).copied().flatten() {
                        Some(a) => (self.lower(lx, a)?, a.span),
                        None => match decl.params.get(i).and_then(|p| p.default.as_ref()) {
                            Some(d) => {
                                let dlx = Lx {
                                    inst: &key.inst,
                                    file: decl.file,
                                    scope: &[],
                                    unit: None,
                                };
                                (self.lower(&dlx, d)?, d.span)
                            }
                            None => (RVal::Const(Value::None), span),
                        },
                    };
                    let (p, x) = opt_parts(&v)
                        .ok_or_else(|| Unsup::new(at, format!("passing `{pname}` this value")))?;
                    out.push((h.clone(), ir::coerce(x, *num)));
                    out.push((set.clone(), p));
                }
                // The call runs as the caller, so the player passed must be the one it runs
                // as: `player` (a `player?` argument made the call conditional already).
                Slot::Player => {
                    let a = by_param.get(i).copied().flatten();
                    let ok = match a {
                        Some(a) => matches!(self.lower(lx, strip_opt(a))?, RVal::Player),
                        None => false,
                    };
                    if !ok {
                        return Err(Unsup::new(
                            span,
                            format!("passing `{pname}` (a `Player`) other than `player`"),
                        ));
                    }
                }
                Slot::Other(t) => {
                    if by_param.get(i).copied().flatten().is_some() {
                        return Err(Unsup::new(span, format!("passing a `{t}` to a function")));
                    }
                }
            }
        }
        Ok(out)
    }

    /// Lowers to a runtime number. An optional one is only accepted where the checker knows
    /// it is there (narrowed), so its value is what counts.
    pub fn num(&mut self, lx: &Lx<'_>, e: &Expr) -> Result<Ir, Unsup> {
        match self.lower(lx, e)? {
            RVal::Num(ir) | RVal::OptNum(_, ir) => Ok(ir),
            _ => Err(Unsup::new(
                e.span,
                format!("`{}` as a number", self.src(e.span)),
            )),
        }
    }

    /// `e`'s value, where the checker knows an optional number is there (narrowed): the number.
    fn settled(&self, lx: &Lx<'_>, e: &Expr, v: RVal) -> RVal {
        match (v, self.ck.table(lx.file).expr_types.get(&e.id)) {
            (RVal::OptNum(_, ir), Some(t)) if !matches!(t, Ty::Opt(_)) => RVal::Num(ir),
            (v, _) => v,
        }
    }

    /// Lowers to text pieces.
    pub fn text(&mut self, lx: &Lx<'_>, e: &Expr) -> Result<Vec<Piece>, Unsup> {
        let v = self.lower(lx, e)?;
        self.rval_text(v, e.span)
    }

    /// `a | b | c` in runtime code: one alternative, drawn each time it runs (docs/SCRIPT.md,
    /// "Random choices"). Numbers (ints, reals, bools, enums) become a chain of `if`s, each
    /// level an independent `random value` (alternative `k` of `n` is taken when the first
    /// `k` levels say "not this one" and level `k` says "this one": `1/n` for every `k`).
    /// Text becomes a [`Piece::Pick`]: one draw, one command per alternative.
    fn choice(&mut self, lx: &Lx<'_>, xs: &[Expr], span: Span) -> Result<RVal, Unsup> {
        let mut vals = Vec::with_capacity(xs.len());
        for x in xs {
            let v = self.lower(lx, x)?;
            vals.push(self.settled(lx, x, v));
        }
        let n = vals.len() as i32;
        if vals.iter().all(|v| matches!(v, RVal::Num(_))) {
            let mut irs: Vec<Ir> = vals
                .into_iter()
                .map(|v| match v {
                    RVal::Num(ir) => ir,
                    _ => unreachable!(),
                })
                .collect();
            if irs.iter().any(Ir::has_call) {
                return Err(Unsup::new(span, "a function call inside a `|` choice"));
            }
            if irs.iter().any(|i| i.num() == Num::Real) {
                irs = irs.into_iter().map(ir::widen).collect();
            }
            let num = irs[0].num();
            let mut out = irs.pop().expect("a choice has alternatives");
            for (k, x) in irs.into_iter().enumerate().rev() {
                // Level `k` chooses among the `n - k` alternatives left.
                let left = n - k as i32;
                let here = ir::binary(
                    BinOp::Eq,
                    Ir::Random(0, left - 1, Num::Int),
                    Ir::Const(0, Num::Int),
                )
                .map_err(|m| Unsup::new(span, m))?;
                out = Ir::If(Box::new(here), Box::new(x), Box::new(out), num);
            }
            return Ok(RVal::Num(out));
        }
        let mut alts = Vec::with_capacity(vals.len());
        for v in vals {
            match v {
                RVal::Text(_) | RVal::Const(Value::Text(_) | Value::Rich(_)) | RVal::Num(_) => {
                    let pieces = self.rval_text(v, span)?;
                    if Piece::has_call(&pieces) {
                        return Err(Unsup::new(span, "a function call inside a `|` choice"));
                    }
                    alts.push(pieces);
                }
                _ => {
                    return Err(Unsup::new(
                        span,
                        "`|` choosing anything but numbers or text at runtime",
                    ));
                }
            }
        }
        Ok(RVal::Text(vec![Piece::Pick(
            Ir::Random(0, n - 1, Num::Int),
            alts,
        )]))
    }

    pub fn rval_text(&self, v: RVal, span: Span) -> Result<Vec<Piece>, Unsup> {
        match v {
            RVal::Text(p) => Ok(p),
            // An optional one only gets here where the checker knows it is there.
            RVal::Num(ir) | RVal::OptNum(_, ir) => Ok(vec![match ir.num() {
                Num::Enum(en) => {
                    let words = self.ck.env.enums[en.0 as usize].variants.clone();
                    match ir.as_const() {
                        Some(i) => Piece::Lit(words.get(i as usize).cloned().unwrap_or_default()),
                        None => Piece::Word(ir, words),
                    }
                }
                _ => Piece::of_num(ir),
            }]),
            RVal::Const(Value::Rich(r)) => Ok(Piece::of_rich(&r)),
            RVal::Const(v) => Ok(vec![Piece::Lit(v.to_text())]),
            _ => Err(Unsup::new(span, "this value as text")),
        }
    }

    pub fn lower(&mut self, lx: &Lx<'_>, e: &Expr) -> Result<RVal, Unsup> {
        // A member access or call that may not run (docs/CHECKER.md, "Optional values"): its
        // value is there only when what it tests is.
        let guarded = self.ck.table(lx.file).guarded.contains(&e.id);
        let present = if guarded {
            Some(self.presence(lx, e)?)
        } else {
            None
        };
        let v = match present.as_ref().and_then(Ir::as_const) {
            Some(0) => RVal::Const(Value::None),
            _ => match self.lower_inner(lx, e)? {
                RVal::Num(ir) => match present {
                    Some(p) if p.as_const().is_none() => RVal::OptNum(p, ir),
                    _ => RVal::Num(ir),
                },
                v => v,
            },
        };
        Ok(match (self.ck.table(lx.file).conversions.get(&e.id), v) {
            (Some(Conversion::IntToReal), RVal::Num(ir)) => RVal::Num(ir::widen(ir)),
            (Some(Conversion::IntToReal), RVal::OptNum(p, ir)) => RVal::OptNum(p, ir::widen(ir)),
            // A `bool?` as a condition: none is false.
            (Some(Conversion::AbsentFalse), RVal::OptNum(p, ir)) => {
                RVal::Num(Ir::And(Box::new(p), Box::new(ir)))
            }
            (Some(Conversion::AbsentFalse), RVal::Const(Value::None)) => RVal::Num(Ir::bool(false)),
            (_, v) => v,
        })
    }

    /// Whether a guarded chain runs: every value it tests is there (the `x` of each `x?`
    /// before `.` or among a call's arguments, and the optional a read reads through).
    pub fn presence(&mut self, lx: &Lx<'_>, e: &Expr) -> Result<Ir, Unsup> {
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
        tests(&ck.table(lx.file).guarded, e, &mut found);
        let mut all = Ir::bool(true);
        for x in found {
            let v = self.lower(lx, x)?;
            let p = self.rval_present(&v);
            all = ir::binary(BinOp::And, all, p).map_err(|m| Unsup::new(x.span, m))?;
        }
        Ok(all)
    }

    /// Whether a value is there, as a bool: an entity id names an entity the selector finds,
    /// `player` is a player, an optional number is set; `none` never is, anything else always.
    pub fn rval_present(&self, v: &RVal) -> Ir {
        match v {
            RVal::AnyEnt(h) => Ir::Inv(Box::new(Inv::Test {
                conds: self.ent_context(&super::entities::EntRef::Id(h.clone())),
                seen: Seen::Not(Unseen::EntityThere),
            })),
            RVal::Player => Ir::Inv(Box::new(Inv::Test {
                conds: cmd::self_is_player(),
                seen: Seen::Not(Unseen::PlayerThere),
            })),
            RVal::OptNum(p, _) => p.clone(),
            RVal::Const(Value::None) => Ir::bool(false),
            _ => Ir::bool(true),
        }
    }

    /// `a ?? b`.
    fn coalesce(&self, a: RVal, b: RVal, span: Span) -> Result<RVal, Unsup> {
        let pick = |p: Ir, x: Ir, y: Ir| -> Result<Ir, Unsup> {
            if x.has_call() || y.has_call() {
                return Err(Unsup::new(span, "a function call in a `??`"));
            }
            let (x, y) = if x.num() == Num::Real || y.num() == Num::Real {
                (ir::widen(x), ir::widen(y))
            } else {
                (x, y)
            };
            let n = x.num();
            Ok(Ir::If(Box::new(p), Box::new(x), Box::new(y), n))
        };
        match (a, b) {
            (RVal::Const(Value::None), b) => Ok(b),
            (RVal::OptNum(p, x), RVal::Num(y)) => Ok(RVal::Num(pick(p, x, y)?)),
            (RVal::OptNum(p, x), RVal::OptNum(q, y)) => Ok(RVal::OptNum(
                Ir::Or(Box::new(p.clone()), Box::new(q)),
                pick(p, x, y)?,
            )),
            (RVal::OptNum(p, x), RVal::Const(Value::None)) => Ok(RVal::OptNum(p, x)),
            // Never none here (the checker says so where the type does): the fallback is dead.
            (RVal::Num(x), RVal::Num(y) | RVal::OptNum(_, y)) if y.num() == Num::Real => {
                Ok(RVal::Num(ir::widen(x)))
            }
            (a @ (RVal::Const(_) | RVal::Num(_) | RVal::Text(_) | RVal::Elem(_)), _) => Ok(a),
            _ => Err(Unsup::new(span, "`??` on this value at runtime")),
        }
    }

    fn lower_inner(&mut self, lx: &Lx<'_>, e: &Expr) -> Result<RVal, Unsup> {
        let unsup = |what: &str| Err(Unsup::new(e.span, what.to_string()));
        match &e.kind {
            ExprKind::Int(n) => Ok(RVal::Num(Ir::Const(*n as i32, Num::Int))),
            ExprKind::Real(r) => match Fixed::parse(r) {
                Some(x) => Ok(RVal::Num(Ir::Const(x.0, Num::Real))),
                None => unsup("this number"),
            },
            ExprKind::Bool(b) => Ok(RVal::Num(Ir::bool(*b))),
            ExprKind::Duration(d) => Ok(RVal::Const(Value::Duration(d.ticks))),
            ExprKind::None => Ok(RVal::Const(Value::None)),
            ExprKind::Str(s) => self.lower_str(lx, s, e.id),
            ExprKind::Paren(x) => self.lower(lx, x),
            // Its presence is tested by the chain around it (`presence`).
            ExprKind::Opt(x) => self.lower(lx, x),
            ExprKind::Name(n) => self.lower_name(lx, e, &n.name),
            ExprKind::Id(_) => Ok(RVal::Elem(self.elem_of(lx, e)?)),
            ExprKind::Member(base, m) => self.lower_member(lx, e, base, &m.name),
            ExprKind::Call(callee, args) => self.lower_call(lx, e, callee, args),
            ExprKind::If(c, a, b) => {
                let c = self.num(lx, c)?;
                let (va, vb) = (self.lower(lx, a)?, self.lower(lx, b)?);
                let (va, vb) = (self.settled(lx, a, va), self.settled(lx, b, vb));
                match (c.as_const(), va, vb) {
                    (Some(1), va, _) => Ok(va),
                    (Some(_), _, vb) => Ok(vb),
                    (None, RVal::Num(x), RVal::Num(y)) => {
                        if x.has_call() || y.has_call() {
                            return unsup("a function call inside an `if` expression");
                        }
                        let (x, y) = if x.num() == Num::Real || y.num() == Num::Real {
                            (ir::widen(x), ir::widen(y))
                        } else {
                            (x, y)
                        };
                        let n = x.num();
                        Ok(RVal::Num(Ir::If(Box::new(c), Box::new(x), Box::new(y), n)))
                    }
                    _ => unsup("an `if` expression choosing text or elements at runtime"),
                }
            }
            ExprKind::Unary(op, x) => match (op, self.lower(lx, x)?) {
                (UnOp::Not, RVal::Num(a) | RVal::OptNum(_, a)) => Ok(RVal::Num(ir::not(a))),
                (UnOp::Neg, RVal::Num(a) | RVal::OptNum(_, a)) => Ok(RVal::Num(ir::neg(a))),
                (UnOp::Neg, RVal::Const(Value::Duration(t))) => {
                    Ok(RVal::Const(Value::Duration(-t)))
                }
                _ => unsup("this operator"),
            },
            ExprKind::Binary(BinOp::Random, a, b) => {
                let (a, b) = (self.lower(lx, a)?, self.lower(lx, b)?);
                match (a, b) {
                    (RVal::Num(x), RVal::Num(y)) => {
                        let real = x.num() == Num::Real || y.num() == Num::Real;
                        let (x, y) = if real {
                            (ir::widen(x), ir::widen(y))
                        } else {
                            (x, y)
                        };
                        match (x.as_const(), y.as_const()) {
                            (Some(lo), Some(hi)) => Ok(RVal::Num(Ir::Random(
                                lo.min(hi),
                                lo.max(hi),
                                if real { Num::Real } else { Num::Int },
                            ))),
                            _ => unsup("a random range with runtime bounds"),
                        }
                    }
                    _ => unsup("a random duration at runtime"),
                }
            }
            ExprKind::Binary(op, a, b) => {
                let va = self.lower(lx, a)?;
                // A left side known at compile time that decides `&&`/`||`: the right side
                // isn't lowered (`s is ref step && s.ready` for an element that isn't a step).
                if let (BinOp::And | BinOp::Or, RVal::Num(ir)) = (op, &va)
                    && let Some(v) = ir.as_const()
                    && (v != 0) == (*op == BinOp::Or)
                {
                    return Ok(RVal::Num(Ir::bool(v != 0)));
                }
                let vb = self.lower(lx, b)?;
                self.binary(*op, va, vb, e.span)
            }
            ExprKind::Is(x, t) => {
                // A param that may be either (`Item | ref Item`) and is markup here, or that was
                // given nothing (`ref Prop?`).
                let by_ref = matches!(t.kind, ast::TypeKind::Ref(_));
                if by_ref
                    && let Some(NameRef::Param(_, p)) = self.name_ref(lx.file, strip_opt(x))
                    && let Some(a) = self.tree.node(lx.inst).and_then(|i| i.attr(p))
                    && matches!(a.value, Value::Markup(_) | Value::None)
                {
                    return Ok(RVal::Num(Ir::bool(false)));
                }
                let p = self.elem_of(lx, strip_opt(x))?;
                // What has a path is in the world: never markup.
                if !by_ref {
                    return Ok(RVal::Num(Ir::bool(false)));
                }
                let ty = self.ck.table(lx.file).types.get(&t.id).cloned();
                Ok(RVal::Num(Ir::bool(self.is_a(&p, ty.as_ref()))))
            }
            ExprKind::Choice(xs) => self.choice(lx, xs, e.span),
            ExprKind::List(_) => unsup("a list at runtime"),
            ExprKind::Element(el) if crate::syntax::rich::is_text_element(el) => {
                Ok(RVal::Text(Piece::merge(self.text_nodes(lx, &el.children)?)))
            }
            ExprKind::Element(_) => unsup("making elements at runtime"),
            ExprKind::Range { .. } => unsup("a range here"),
            ExprKind::Size(..) => unsup("a size at runtime"),
            ExprKind::Error => unsup("this expression"),
        }
    }

    /// The content of a `<text>` element (or a style element in it) as pieces of text. Its
    /// `{% %}` blocks are decided when the map is compiled: a `{% for %}` is unrolled, a
    /// `{% pick %}` draws its branch from its shuffle bag (once per compiled function), and a
    /// `{% if %}` whose condition is known takes its branch; one reading runtime state shows
    /// the branch that holds when the text is shown (a case per branch).
    pub(super) fn text_nodes(
        &mut self,
        lx: &Lx<'_>,
        nodes: &[ast::Node],
    ) -> Result<Vec<Piece>, Unsup> {
        use crate::syntax::rich;
        let mut out = Vec::new();
        for n in nodes {
            match n {
                ast::Node::Text(s) => {
                    let v = self.lower_str(lx, s, ast::NodeId(u32::MAX))?;
                    out.extend(self.rval_text(v, s.span)?);
                }
                ast::Node::Expr(x) => {
                    let v = self.lower(lx, x)?;
                    out.extend(self.rval_text(v, x.span)?);
                }
                ast::Node::Element(c) if rich::is_text_element(c) => {
                    out.extend(self.text_nodes(lx, &c.children)?);
                }
                ast::Node::Element(c) => {
                    let inner = Piece::merge(self.text_nodes(lx, &c.children)?);
                    out.push(self.text_styled(lx, c, inner)?);
                }
                ast::Node::If(i) => out.extend(self.text_if(lx, i, 0)?),
                ast::Node::For(f) => {
                    let items = self.text_for_items(lx, f)?;
                    for item in items {
                        let mut scope = lx.scope.to_vec();
                        scope.push((f.var.name.clone(), Local::Const(item)));
                        let inner = Lx {
                            inst: lx.inst,
                            file: lx.file,
                            scope: &scope,
                            unit: lx.unit,
                        };
                        out.extend(self.text_nodes(&inner, &f.body)?);
                    }
                }
                ast::Node::Pick(p) => {
                    let weights: Vec<u32> = p.branches.iter().map(|b| b.weight).collect();
                    if weights.iter().all(|w| *w == 0) {
                        continue;
                    }
                    let chosen = self.bags.pick(lx.file, p.id, &weights);
                    out.extend(self.text_nodes(lx, &p.branches[chosen].body)?);
                }
            }
        }
        Ok(out)
    }

    /// `{% if %}` inside `<text>`, from branch `from` on: a condition known when compiled
    /// takes its branch (or goes on to the next); a runtime one shows either side as a case.
    fn text_if(&mut self, lx: &Lx<'_>, i: &ast::IfNode, from: usize) -> Result<Vec<Piece>, Unsup> {
        let Some((cond, body)) = i.branches.get(from) else {
            return match &i.else_body {
                Some(b) => self.text_nodes(lx, b),
                None => Ok(Vec::new()),
            };
        };
        let c = match self.lower(lx, cond)? {
            RVal::Num(ir) => ir,
            _ => return Err(Unsup::new(cond.span, "this condition")),
        };
        match c.as_const() {
            Some(0) => self.text_if(lx, i, from + 1),
            Some(_) => self.text_nodes(lx, body),
            None => {
                let then = Piece::merge(self.text_nodes(lx, body)?);
                let other = Piece::merge(self.text_if(lx, i, from + 1)?);
                // A `Pick` by the condition's value: 0 (false) is the first.
                Ok(vec![Piece::Pick(
                    ir::coerce(c, Num::Bool),
                    vec![other, then],
                )])
            }
        }
    }

    /// What a `{% for %}` inside `<text>` runs over: a range or list known when the map is
    /// compiled.
    fn text_for_items(&mut self, lx: &Lx<'_>, f: &ast::ForNode) -> Result<Vec<Value>, Unsup> {
        let runtime = || {
            Unsup::new(
                f.iter.span,
                "a `{% for %}` over values known only at runtime (it is unrolled when the map is compiled)",
            )
        };
        let items: Vec<Value> = match &f.iter.kind {
            ExprKind::Range { lo, hi, inclusive } => {
                let bound = |s: &mut Self, x: &Expr| match s.lower(lx, x) {
                    Ok(RVal::Num(ir)) => ir.as_const(),
                    _ => None,
                };
                let (Some(lo), Some(hi)) = (bound(self, lo), bound(self, hi)) else {
                    return Err(runtime());
                };
                let hi = if *inclusive { hi } else { hi - 1 };
                (lo..=hi).map(Value::Int).collect()
            }
            _ => match self.lower(lx, &f.iter)? {
                RVal::Const(Value::List(xs)) => xs,
                RVal::Const(Value::Range { lo, hi, inclusive }) => {
                    let hi = if inclusive { hi } else { hi - 1 };
                    (lo..=hi).map(Value::Int).collect()
                }
                _ => return Err(runtime()),
            },
        };
        if items.len() > crate::expand::interp::MAX_LOOP {
            return Err(Unsup::new(
                f.iter.span,
                format!(
                    "a `{{% for %}}` running more than {} times",
                    crate::expand::interp::MAX_LOOP
                ),
            ));
        }
        Ok(items)
    }

    /// A style element around `inner`: its style; a hover text or a click action reading
    /// runtime values wraps `inner` in a [`Piece::Hover`] or [`Piece::Click`] (a click's
    /// value may only have words: `bool`s and enums, one command per case).
    fn text_styled(
        &mut self,
        lx: &Lx<'_>,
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
                ast::AttrValue::Str(s) => self.lower_str(lx, s, a.id)?,
                ast::AttrValue::Expr(e) => self.lower(lx, e)?,
                ast::AttrValue::Flag => continue,
            };
            let pieces = Piece::merge(self.rval_text(v, a.span)?);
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

    fn binary(&mut self, op: BinOp, a: RVal, b: RVal, span: Span) -> Result<RVal, Unsup> {
        if op == BinOp::Coalesce {
            return self.coalesce(a, b, span);
        }
        let eq = matches!(op, BinOp::Eq | BinOp::Ne);
        match (a, b) {
            // `x == none` for a value that may be none: whether it is missing.
            (v @ (RVal::OptNum(..) | RVal::Player), RVal::Const(Value::None))
            | (RVal::Const(Value::None), v @ (RVal::OptNum(..) | RVal::Player))
                if eq =>
            {
                let p = self.rval_present(&v);
                Ok(RVal::Num(if op == BinOp::Ne { p } else { ir::not(p) }))
            }
            // Something that is always there.
            (RVal::Num(x), RVal::Const(Value::None)) | (RVal::Const(Value::None), RVal::Num(x))
                if eq && !x.has_call() =>
            {
                Ok(RVal::Num(Ir::bool(op == BinOp::Ne)))
            }
            (RVal::Elem(_), RVal::Const(Value::None))
            | (RVal::Const(Value::None), RVal::Elem(_))
                if eq =>
            {
                Ok(RVal::Num(Ir::bool(op == BinOp::Ne)))
            }
            // Two that may be none: equal when both are there with one value, or neither is.
            (RVal::OptNum(p, x), RVal::OptNum(q, y)) if eq => {
                let both = Ir::And(Box::new(p.clone()), Box::new(q.clone()));
                let same = ir::binary(BinOp::Eq, x, y).map_err(|m| Unsup::new(span, m))?;
                let neither = ir::not(Ir::Or(Box::new(p), Box::new(q)));
                let t = Ir::Or(
                    Box::new(Ir::And(Box::new(both), Box::new(same))),
                    Box::new(neither),
                );
                Ok(RVal::Num(if op == BinOp::Eq { t } else { ir::not(t) }))
            }
            // `by.health == 3`: equal only when it is there.
            (RVal::OptNum(p, x), RVal::Num(y)) | (RVal::Num(y), RVal::OptNum(p, x)) if eq => {
                let c = ir::binary(op, x, y).map_err(|m| Unsup::new(span, m))?;
                Ok(RVal::Num(if op == BinOp::Eq {
                    Ir::And(Box::new(p), Box::new(c))
                } else {
                    Ir::Or(Box::new(ir::not(p)), Box::new(c))
                }))
            }
            (RVal::Num(x), RVal::Num(y)) => {
                // Both sides are computed, so the right one may only call pure functions.
                if matches!(op, BinOp::And | BinOp::Or) && y.has_effect() {
                    return Err(Unsup::new(
                        span,
                        format!("a call that isn't pure on the right of `{}`", op.text()),
                    ));
                }
                ir::binary(op, x, y)
                    .map(RVal::Num)
                    .map_err(|m| Unsup::new(span, m))
            }
            (RVal::Const(x), RVal::Const(y)) => crate::expand::value::binary(op, &x, &y)
                .map(|v| match v {
                    Value::Bool(b) => RVal::Num(Ir::bool(b)),
                    v => RVal::Const(v),
                })
                .map_err(|m| Unsup::new(span, m)),
            (a @ (RVal::Text(_) | RVal::Const(Value::Text(_) | Value::Rich(_))), b)
                if op == BinOp::Add =>
            {
                let mut p = self.rval_text(a, span)?;
                p.extend(self.rval_text(b, span)?);
                Ok(RVal::Text(p))
            }
            // A player's room (docs/SCRIPT.md, "Room ids").
            (RVal::RoomOf(ctx), RVal::Elem(r)) | (RVal::Elem(r), RVal::RoomOf(ctx)) if eq => {
                let id = self.track_room(&r, span)?;
                let test = Ir::Inv(Box::new(Inv::Test {
                    conds: format!("{ctx} {}", self.room_matches(&id.to_string())),
                    seen: Seen::By(super::sources::Source::Region(r)),
                }));
                Ok(RVal::Num(if op == BinOp::Ne {
                    ir::not(test)
                } else {
                    test
                }))
            }
            (RVal::RoomOf(ctx), RVal::Const(Value::None))
            | (RVal::Const(Value::None), RVal::RoomOf(ctx))
                if eq =>
            {
                // In no room: no score (an entity that isn't there is in none either).
                self.ents.all_rooms = true;
                let some = Ir::Inv(Box::new(Inv::Test {
                    conds: format!("{ctx} {}", self.room_matches("1..")),
                    seen: Seen::Not(Unseen::InAnyRoom),
                }));
                Ok(RVal::Num(if op == BinOp::Eq {
                    ir::not(some)
                } else {
                    some
                }))
            }
            (RVal::RoomOf(a), RVal::RoomOf(b)) if eq => {
                // Two players' rooms: every room's id is kept.
                self.ents.all_rooms = true;
                let obj = self.room_obj();
                let q = |ctx: String| {
                    Ir::Inv(Box::new(Inv::Query {
                        context: ctx,
                        command: format!("scoreboard players get @s {obj}"),
                        seen: Seen::Not(Unseen::TwoRooms),
                    }))
                };
                // Both in the same room, and in one (not both in none).
                let same =
                    ir::binary(BinOp::Eq, q(a.clone()), q(b)).map_err(|m| Unsup::new(span, m))?;
                let inside = Ir::Inv(Box::new(Inv::Test {
                    conds: format!("{a} {}", self.room_matches("1..")),
                    seen: Seen::Not(Unseen::TwoRooms),
                }));
                let t = Ir::And(Box::new(same), Box::new(inside));
                Ok(RVal::Num(if op == BinOp::Ne { ir::not(t) } else { t }))
            }
            (RVal::Elem(x), RVal::Elem(y)) if matches!(op, BinOp::Eq | BinOp::Ne) => {
                Ok(RVal::Num(Ir::bool((x == y) == (op == BinOp::Eq))))
            }
            // `by == none`: no id.
            (RVal::AnyEnt(h), RVal::Const(Value::None))
            | (RVal::Const(Value::None), RVal::AnyEnt(h))
                if matches!(op, BinOp::Eq | BinOp::Ne) =>
            {
                ir::binary(op, Ir::Score(h, Num::Int), Ir::Const(0, Num::Int))
                    .map(RVal::Num)
                    .map_err(|m| Unsup::new(span, m))
            }
            // Arithmetic and order on an optional number: only where the checker knows it is
            // there, so its value is what counts.
            (RVal::OptNum(_, x), b @ (RVal::Num(_) | RVal::OptNum(..) | RVal::Text(_))) => {
                self.binary(op, RVal::Num(x), b, span)
            }
            (a @ RVal::Num(_), RVal::OptNum(_, y)) => self.binary(op, a, RVal::Num(y), span),
            _ => Err(Unsup::new(span, format!("`{}` on these values", op.text()))),
        }
    }

    fn lower_str(&mut self, lx: &Lx<'_>, s: &ast::StrLit, key: ast::NodeId) -> Result<RVal, Unsup> {
        match self.ck.table(lx.file).conversions.get(&key) {
            Some(Conversion::Enum(en, i)) => {
                return Ok(RVal::Num(Ir::Const(*i as i32, Num::Enum(*en))));
            }
            Some(Conversion::Registry(kind, _)) => {
                return Ok(RVal::Const(Value::Id {
                    kind: *kind,
                    id: s.as_plain().unwrap_or_default(),
                }));
            }
            Some(Conversion::Event(ev)) => return Ok(RVal::Const(Value::Event(ev.clone()))),
            _ => {}
        }
        let mut pieces = Vec::new();
        for p in &s.parts {
            match p {
                StrPart::Lit(t, _) => pieces.push(Piece::Lit(t.clone())),
                StrPart::Expr(x) => {
                    let v = self.lower(lx, x)?;
                    pieces.extend(self.rval_text(v, x.span)?);
                }
            }
        }
        Ok(RVal::Text(Piece::merge(pieces)))
    }

    fn lower_name(&mut self, lx: &Lx<'_>, e: &Expr, name: &str) -> Result<RVal, Unsup> {
        match self.name_ref(lx.file, e) {
            Some(NameRef::Local) => match lx.local(name) {
                Some(Local::Elem(p) | Local::Ent(p, _)) => Ok(RVal::Elem(p.clone())),
                Some(Local::Var(h, n)) => Ok(RVal::Num(Ir::Score(h.clone(), *n))),
                Some(Local::AnyEnt(h)) => Ok(RVal::AnyEnt(h.clone())),
                Some(Local::OptVar(h, set, n)) => Ok(RVal::OptNum(
                    Ir::Score(set.clone(), Num::Bool),
                    Ir::Score(h.clone(), *n),
                )),
                Some(Local::Text(t)) => Ok(RVal::Text(vec![Piece::Lit(t.clone())])),
                Some(Local::Const(v)) => {
                    let v = v.clone();
                    self.value_rval(&v, e.span)
                }
                Some(Local::Player) => Ok(RVal::Player),
                Some(Local::Picked(p)) => Ok(RVal::Picked(p.clone())),
                None => Err(Unsup::new(e.span, format!("the local `{name}`"))),
            },
            Some(NameRef::Param(_, p)) => {
                let v = self
                    .tree
                    .node(lx.inst)
                    .and_then(|i| i.attr(p))
                    .map(|a| a.value.clone());
                match v {
                    Some(v) => self.value_rval(&v, e.span),
                    None => Err(Unsup::new(e.span, format!("the param `{p}`"))),
                }
            }
            Some(NameRef::State(c, s)) => self.state_ir(lx.inst, *c, s, e.span).map(RVal::Num),
            Some(NameRef::Let(c, n)) => {
                let inst = lx.inst.clone();
                self.let_rval(&inst, *c, n, e.span)
            }
            Some(NameRef::Ref(_, r)) => self
                .tree
                .ref_node(lx.inst, r)
                .map(RVal::Elem)
                .ok_or_else(|| Unsup::new(e.span, format!("the ref `{r}` (not placed)"))),
            Some(NameRef::Property(pid)) => {
                let v = self
                    .tree
                    .node(lx.inst)
                    .and_then(|i| i.props.get(&PropKey::Decl(*pid)))
                    .map(|p| p.value.clone());
                match v {
                    Some(v) => self.value_rval(&v, e.span),
                    None => Err(Unsup::new(e.span, format!("the property `{name}`"))),
                }
            }
            Some(NameRef::Variant(en, i)) => Ok(RVal::Num(Ir::Const(*i as i32, Num::Enum(*en)))),
            Some(NameRef::Native(b)) => match b.as_str() {
                "party" => Ok(RVal::Party),
                "player" => Ok(RVal::Player),
                "here" => Ok(RVal::Elem(lx.inst.clone())),
                other => Err(Unsup::new(e.span, format!("`{other}`"))),
            },
            Some(NameRef::Id(_)) => Ok(RVal::Elem(self.elem_of(lx, e)?)),
            // The build's box: only its `set`/`fill`/`clear` calls use it (`stmt::box_stmt`).
            Some(NameRef::BuildBox(_)) => Ok(RVal::Const(Value::Native {
                func: "Box".into(),
                args: Vec::new(),
            })),
            // An attachment's shell: only to name a mark in `box.at(...)` (`stmt::box_stmt`).
            Some(NameRef::BuildShell(_)) => Err(Unsup::new(
                e.span,
                "the shell at runtime, other than in `box.at(shell.mark(...))`",
            )),
            Some(NameRef::ItemComponent(c)) => Ok(RVal::Const(Value::ItemComponent(
                self.ck.env.comp(*c).name.clone(),
            ))),
            Some(NameRef::VanillaItem(i)) => Ok(RVal::Const(Value::Id {
                kind: crate::version::registries::RegistryKind::Item,
                id: i.clone(),
            })),
            _ => Err(Unsup::new(e.span, format!("`{name}`"))),
        }
    }

    /// A component instance's state as IR.
    pub fn state_ir(&self, inst: &Path, comp: CompId, name: &str, span: Span) -> Result<Ir, Unsup> {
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
        Ok(Ir::Score(self.names.state(&at, name), num))
    }

    fn lower_member(&mut self, lx: &Lx<'_>, e: &Expr, base: &Expr, m: &str) -> Result<RVal, Unsup> {
        match self.name_ref(lx.file, e) {
            Some(NameRef::Variant(en, i)) => Ok(RVal::Num(Ir::Const(*i as i32, Num::Enum(*en)))),
            Some(NameRef::Inner(..)) => Ok(RVal::Elem(self.elem_of(lx, e)?)),
            // Another component's `pub state` or `pub let` (`#biscuit.started`).
            Some(NameRef::State(c, s)) => {
                let p = self.elem_of(lx, base)?;
                self.state_ir(&p, *c, s, e.span).map(RVal::Num)
            }
            Some(NameRef::Let(c, n)) => {
                let p = self.elem_of(lx, base)?;
                self.let_rval(&p, *c, n, e.span)
            }
            Some(NameRef::Property(pid)) => {
                let v = self
                    .tree
                    .node(lx.inst)
                    .and_then(|i| i.props.get(&PropKey::Decl(*pid)))
                    .map(|p| p.value.clone());
                match v {
                    Some(v) => self.value_rval(&v, e.span),
                    None => Err(Unsup::new(
                        e.span,
                        format!("the property `{}`", self.src(e.span)),
                    )),
                }
            }
            Some(NameRef::Native(full)) if full.starts_with("Entity.") => match m {
                "health" => {
                    let r = self.ent_ref(lx, base)?;
                    Ok(RVal::Num(self.health_ir(&r)))
                }
                "alive" => {
                    let r = self.ent_ref(lx, base)?;
                    Ok(RVal::Num(self.alive_ir(&r)))
                }
                // An entity known only at runtime (`by`): where it is now, if a player.
                "room" => match self.runtime_ent_context(lx, base) {
                    Some(ctx) => Ok(RVal::RoomOf(ctx)),
                    None => Ok(RVal::Elem(self.elem_of(lx, e)?)),
                },
                _ => Err(Unsup::new(e.span, format!("`{}`", self.src(e.span)))),
            },
            // A block's own state (`valve.on`, `hatch.open`).
            Some(NameRef::Native(full)) if crate::check::fields::is_block_state(full) => {
                let p = self.elem_of(lx, base)?;
                self.moving_ir(&p, m, e.span).map(RVal::Num)
            }
            Some(NameRef::Native(full)) if full == "Player.room" => {
                match self.lower(lx, strip_opt(base))? {
                    RVal::Player => Ok(RVal::RoomOf(format!("as {}", cmd::SELF_PLAYER))),
                    _ => Err(Unsup::new(e.span, format!("`{}`", self.src(e.span)))),
                }
            }
            _ => Err(Unsup::new(e.span, format!("`{}`", self.src(e.span)))),
        }
    }

    /// The `let` member `name` of component `comp`, read in its instance at `inst`: its
    /// value, lowered there.
    pub fn let_rval(
        &mut self,
        inst: &Path,
        comp: CompId,
        name: &str,
        span: Span,
    ) -> Result<RVal, Unsup> {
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
        let lx = Lx {
            inst,
            file: ck.env.comp(comp).file,
            scope: &[],
            unit: None,
        };
        let r = self.lower(&lx, &decl.value);
        self.let_depth -= 1;
        r
    }

    /// Whether the element at `p` is a `t` (`s is ref step`, `x is ref Region`): its component, or
    /// its kind or a subkind of it. A component's kind is its root's (a group-rooted one's
    /// the union of what its group holds, every alternative of which must be a `t`); one
    /// rooted in a placeholder is no kind in particular, only an `Element`.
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

    fn lower_call(
        &mut self,
        lx: &Lx<'_>,
        e: &Expr,
        callee: &Expr,
        args: &[ast::Arg],
    ) -> Result<RVal, Unsup> {
        let Some(info) = self.ck.table(lx.file).calls.get(&e.id).cloned() else {
            return Err(Unsup::new(e.span, "this call"));
        };
        match &info.target {
            FnRef::User(..) => {
                let (key, by_param) = self.user_call_key(lx, callee, args, &info)?;
                if let Some(me) = lx.unit
                    && self.recursive(me, &key)
                {
                    return Err(Unsup::new(e.span, "a recursive call"));
                }
                let unit = self
                    .unit(&key)
                    .ok_or_else(|| Unsup::new(e.span, "this call"))?;
                if unit.is_async {
                    return Err(Unsup::new(
                        e.span,
                        "using the result of a function that waits",
                    ));
                }
                let Some(num) = unit.ret else {
                    return Err(Unsup::new(e.span, "this call's result"));
                };
                let args = self.bind_args(lx, &key, &by_param, e.span)?;
                Ok(RVal::Num(Ir::Call(
                    Box::new(CallIr {
                        function: unit.id.clone(),
                        args,
                        ret: self.names.var(&unit.path, "ret"),
                        pure: self.is_pure(&key),
                    }),
                    num,
                )))
            }
            FnRef::Native(f) => {
                let name = self.ck.env.native_fns[f.0 as usize].name.clone();
                match name.as_str() {
                    // Known when the map is compiled; the runtime has no sines.
                    "sin" | "cos" => {
                        let d = args
                            .first()
                            .ok_or_else(|| Unsup::new(e.span, "`sin` without an argument"))?;
                        let d = ir::widen(self.num(lx, &d.value)?);
                        match d.as_const() {
                            Some(v) => Ok(RVal::Num(Ir::Const(
                                crate::expand::value::Fixed::sin_cos(
                                    crate::expand::value::Fixed(v),
                                    name == "cos",
                                )
                                .0,
                                Num::Real,
                            ))),
                            None => Err(Unsup::new(
                                e.span,
                                format!("`{name}` of a value known only at runtime"),
                            )),
                        }
                    }
                    // An offset known when the map is compiled (`particles(..., offset:)`).
                    "vec" => {
                        let mut out = Vec::new();
                        for (a, n) in args.iter().zip(["x", "y", "z"]) {
                            match ir::widen(self.num(lx, &a.value)?).as_const() {
                                Some(v) => out.push((
                                    n.to_string(),
                                    Value::Real(crate::expand::value::Fixed(v)),
                                )),
                                None => {
                                    return Err(Unsup::new(
                                        a.value.span,
                                        "an offset computed at runtime",
                                    ));
                                }
                            }
                        }
                        Ok(RVal::Const(Value::Native {
                            func: name.clone(),
                            args: out,
                        }))
                    }
                    "chance" => {
                        let p = args
                            .first()
                            .ok_or_else(|| Unsup::new(e.span, "`chance` without an argument"))?;
                        let p = ir::widen(self.num(lx, &p.value)?);
                        Ok(RVal::Num(match p.as_const() {
                            Some(v) if v <= 0 => Ir::bool(false),
                            Some(v) if v >= 100 => Ir::bool(true),
                            _ => Ir::Chance(Box::new(p)),
                        }))
                    }
                    "Party.near" => {
                        let mut by_param: Vec<Option<&Expr>> = vec![None; 2];
                        for (a, &i) in args.iter().zip(&info.args) {
                            if let Some(slot) = by_param.get_mut(i) {
                                *slot = Some(&a.value);
                            }
                        }
                        let at = by_param[0]
                            .ok_or_else(|| Unsup::new(e.span, "`party.near` without a place"))?;
                        let place = self.place_of(lx, at)?;
                        let r = match by_param[1].map(|x| self.num(lx, x)).transpose()? {
                            Some(Ir::Const(r, Num::Int)) if r > 0 => r as u32,
                            None => 16,
                            _ => {
                                return Err(Unsup::new(e.span, "a radius computed at runtime"));
                            }
                        };
                        Ok(RVal::Near(place, r))
                    }
                    "Party.any" => {
                        let mut by_param: Vec<Option<&Expr>> = vec![None; 3];
                        for (a, &i) in args.iter().zip(&info.args) {
                            if let Some(slot) = by_param.get_mut(i) {
                                *slot = Some(&a.value);
                            }
                        }
                        let at = by_param[0]
                            .ok_or_else(|| Unsup::new(e.span, "`party.any` without `near`"))?;
                        let place = self.place_of(lx, at)?;
                        let r = match by_param[1].map(|x| self.num(lx, x)).transpose()? {
                            Some(Ir::Const(r, Num::Int)) if r > 0 => r as u32,
                            _ => {
                                return Err(Unsup::new(
                                    e.span,
                                    "`party.any` without a fixed `within`",
                                ));
                            }
                        };
                        let holding = match by_param[2] {
                            Some(h) => match self.lower(lx, h)? {
                                RVal::Const(Value::None) => None,
                                RVal::Const(v) => Some(self.item_match(&v, h.span)?),
                                _ => return Err(Unsup::new(h.span, "an item chosen at runtime")),
                            },
                            None => None,
                        };
                        Ok(RVal::Num(self.any_near_ir(&place, r, holding.as_ref())))
                    }
                    "Party.size" => {
                        let ExprKind::Member(base, _) = &callee.kind else {
                            return Err(Unsup::new(e.span, "`size` without a party"));
                        };
                        let (context, sel, seen) = match self.lower(lx, base)? {
                            RVal::Party => (
                                String::new(),
                                "@a".to_string(),
                                Seen::Not(Unseen::PartySize),
                            ),
                            RVal::Near(place, r) => (
                                self.place_context(&place),
                                cmd::players_within(r),
                                Seen::Not(Unseen::PartyNear),
                            ),
                            RVal::Inside(p) => (
                                String::new(),
                                self.inside_selector(&p),
                                Seen::By(Source::Region(p)),
                            ),
                            _ => return Err(Unsup::new(base.span, "`size` of this")),
                        };
                        Ok(RVal::Num(Ir::Inv(Box::new(Inv::Query {
                            context,
                            command: cmd::count_entities(&sel),
                            seen,
                        }))))
                    }
                    // The players in an element's box (the region poll tags them).
                    "Party.inside" => {
                        let at = args
                            .first()
                            .ok_or_else(|| Unsup::new(e.span, "`party.inside` without a place"))?;
                        let p = self.elem_of(lx, &at.value)?;
                        self.inside_elem(&p, at.value.span)
                    }
                    // One online player, chosen at runtime (LANGUAGE.md §11).
                    "Party.random" => match &callee.kind {
                        ExprKind::Member(base, _)
                            if matches!(self.lower(lx, base)?, RVal::Party) =>
                        {
                            Ok(RVal::Picked(Picked::Random))
                        }
                        _ => Err(Unsup::new(e.span, "`random` of this")),
                    },
                    "Room.random_edge" => {
                        let ExprKind::Member(base, _) = &callee.kind else {
                            return Err(Unsup::new(e.span, "`random_edge` without a room"));
                        };
                        let room = self.elem_of(lx, base)?;
                        Ok(RVal::Spots(self.edge_spots(&room)))
                    }
                    n if is_item_fn(n) => {
                        let recv = match &callee.kind {
                            ExprKind::Member(base, _) => self.lower(lx, base)?,
                            _ => {
                                return Err(Unsup::new(
                                    e.span,
                                    format!("`{n}` without a receiver"),
                                ));
                            }
                        };
                        let mut by_param: Vec<Option<&Expr>> = vec![None; 2];
                        for (a, &i) in args.iter().zip(&info.args) {
                            if let Some(slot) = by_param.get_mut(i) {
                                *slot = Some(&a.value);
                            }
                        }
                        let item = by_param[0]
                            .ok_or_else(|| Unsup::new(e.span, format!("`{n}` without an item")))?;
                        let item = match self.lower(lx, item)? {
                            RVal::Const(v) => self.item_match(&v, item.span)?,
                            _ => return Err(Unsup::new(item.span, "an item chosen at runtime")),
                        };
                        let count = match by_param[1] {
                            Some(c) => Some(self.num(lx, c)?),
                            None => None,
                        };
                        let who = match recv {
                            RVal::Party => Who::Party,
                            RVal::Player => Who::Player,
                            _ => {
                                return Err(Unsup::new(
                                    callee.span,
                                    format!("`{}` on this value", self.src(callee.span)),
                                ));
                            }
                        };
                        self.item_ir(n, who, &item, count, e.span).map(RVal::Num)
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

    /// The stack a `give` gives: a vanilla item type (one), or an item component or item
    /// element built at compile time (expansion made it: [`crate::expand::Instance::script_items`]).
    /// `Ok(None)` after an error (a param of the element that is only known at runtime).
    pub fn give_stack(
        &mut self,
        inst: Path,
        item: &Expr,
    ) -> Result<Option<crate::world::ItemStack>, Unsup> {
        let built = self
            .tree
            .node(&inst)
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
        let lx = Lx {
            inst: &inst,
            file: item.span.file,
            scope: &[],
            unit: None,
        };
        match self.lower(&lx, item)? {
            RVal::Const(Value::Id {
                kind: RegistryKind::Item,
                id,
            }) => Ok(Some(crate::world::ItemStack::new(&id, 1))),
            _ => Err(Unsup::new(item.span, "giving an item chosen at runtime")),
        }
    }

    /// An item (`oswins_lantern`, `emerald`) as what checks match.
    pub fn item_match(&self, v: &Value, span: Span) -> Result<ItemMatch, Unsup> {
        match v {
            Value::ItemComponent(name) => Ok(ItemMatch::Component(name.clone())),
            Value::Id {
                kind: RegistryKind::Item,
                id,
            } => Ok(ItemMatch::Vanilla(crate::world::block::namespaced(id))),
            _ => Err(Unsup::new(span, format!("`{v}` as an item"))),
        }
    }

    /// An item built-in (`Party.has`, `Player.take`...; see [`is_item_fn`]) as IR.
    pub fn item_ir(
        &mut self,
        name: &str,
        who: Who,
        item: &ItemMatch,
        count: Option<Ir>,
        span: Span,
    ) -> Result<Ir, Unsup> {
        if let Some(ir) = item_check(name, who, item) {
            return Ok(ir);
        }
        let pred = cmd::item_predicate(item);
        let inv = |i: Inv| Ir::Inv(Box::new(i));
        Ok(match name.rsplit('.').next().unwrap_or(name) {
            "take" => {
                let n = match count {
                    None => 1,
                    Some(Ir::Const(v, Num::Int)) => v,
                    Some(_) => return Err(Unsup::new(span, "taking a count computed at runtime")),
                };
                let helper = match who {
                    Who::Party if n > 0 => Some(self.take_helper(item, &pred, n)),
                    _ => None,
                };
                inv(Inv::Take {
                    who,
                    pred,
                    n,
                    helper,
                })
            }
            _ => return Err(Unsup::new(span, format!("`{name}`"))),
        })
    }

    /// The function a party's take runs as each player (one per item and size; see
    /// [`ir::take_helper`]).
    fn take_helper(&mut self, item: &ItemMatch, pred: &str, n: i32) -> ResourceId {
        let key = match item {
            ItemMatch::Component(c) => format!("c.{}", super::names::segment(c)),
            ItemMatch::Vanilla(id) => format!(
                "v.{}",
                super::names::segment(id.strip_prefix("minecraft:").unwrap_or(id))
            ),
        };
        let mut top = 1;
        while top <= n / 2 {
            top *= 2;
        }
        let id = self.names.id(&format!("rml.take/{key}.{top}"));
        if !self.out.contains_key(&id) {
            let f = ir::take_helper(&self.names, pred, top * 2 - 1);
            self.emit_fn(id.clone(), f);
        }
        id
    }

    /// A value expansion computed (an attribute, a param, a property, a state's initial
    /// value) as a runtime value.
    pub fn value_rval(&mut self, v: &Value, span: Span) -> Result<RVal, Unsup> {
        Ok(match v {
            Value::Int(n) => RVal::Num(Ir::Const(*n, Num::Int)),
            Value::Real(x) => RVal::Num(Ir::Const(x.0, Num::Real)),
            Value::Bool(b) => RVal::Num(Ir::bool(*b)),
            Value::Enum { ty, variant } => RVal::Num(self.enum_const(ty, variant, span)?),
            Value::Text(t) => RVal::Text(vec![Piece::Lit(t.clone())]),
            Value::Rich(r) => RVal::Text(Piece::of_rich(r)),
            Value::Ref(t) => RVal::Elem(
                self.tree
                    .target(t)
                    .ok_or_else(|| Unsup::new(span, format!("`{t}` (not placed)")))?,
            ),
            Value::Runtime(r) => self.residual(r, span)?,
            Value::Unknown(t) => return Err(Unsup::new(span, format!("`{t}` (a placeholder)"))),
            Value::Markup(_) | Value::List(_) | Value::Styles(_) | Value::Range { .. } => {
                return Err(Unsup::new(span, format!("the value `{v}`")));
            }
            v => RVal::Const(v.clone()),
        })
    }

    fn enum_const(&self, ty: &str, variant: &str, span: Span) -> Result<Ir, Unsup> {
        for (i, en) in self.ck.env.enums.iter().enumerate() {
            if en.name == ty
                && let Some(k) = en.variants.iter().position(|v| v == variant)
            {
                return Ok(Ir::Const(
                    k as i32,
                    Num::Enum(crate::check::types::EnumId(i as u32)),
                ));
            }
        }
        Err(Unsup::new(span, format!("`{ty}.{variant}`")))
    }

    /// A residual (a value reading runtime state) as a runtime value.
    pub fn residual(&mut self, r: &Residual, span: Span) -> Result<RVal, Unsup> {
        let num = |s: &mut Self, r: &Residual| match s.residual(r, span)? {
            RVal::Num(ir) => Ok(ir),
            _ => Err(Unsup::new(span, format!("`{r}` as a number"))),
        };
        match r {
            Residual::Const(v) => self.value_rval(v, span),
            Residual::State { owner, name } => {
                let p = Path(owner.split('/').map(String::from).collect());
                let comp = self
                    .comp_of(&p)
                    .ok_or_else(|| Unsup::new(span, format!("the state `{name}`")))?;
                self.state_ir(&p, comp, name, span).map(RVal::Num)
            }
            Residual::Via { value, .. } => self.residual(value, span),
            // Another component's `pub state` or `pub let` (`#biscuit.started`).
            Residual::Member(base, field) => match &**base {
                Residual::Const(Value::Ref(t)) => {
                    let p = self
                        .tree
                        .target(t)
                        .ok_or_else(|| Unsup::new(span, format!("`{t}` (not placed)")))?;
                    self.member_of_elem(&p, field, span)
                }
                _ => Err(Unsup::new(span, format!("`{r}`"))),
            },
            Residual::Unary(UnOp::Not, a) => Ok(RVal::Num(ir::not(num(self, a)?))),
            Residual::Unary(UnOp::Neg, a) => Ok(RVal::Num(ir::neg(num(self, a)?))),
            Residual::Binary(op, a, b) => {
                let (a, b) = (self.residual(a, span)?, self.residual(b, span)?);
                self.binary(*op, a, b, span)
            }
            Residual::If(c, a, b) => {
                let c = num(self, c)?;
                let (x, y) = (num(self, a)?, num(self, b)?);
                Ok(RVal::Num(match c.as_const() {
                    Some(1) => x,
                    Some(_) => y,
                    None => {
                        let (x, y) = if x.num() == Num::Real || y.num() == Num::Real {
                            (ir::widen(x), ir::widen(y))
                        } else {
                            (x, y)
                        };
                        let n = x.num();
                        Ir::If(Box::new(c), Box::new(x), Box::new(y), n)
                    }
                }))
            }
            Residual::Styled(st, a) => {
                let inner = self.residual(a, span)?;
                let pieces = self.rval_text(inner, span)?;
                Ok(RVal::Text(vec![Piece::Styled(st.clone(), pieces)]))
            }
            Residual::Builtin(b) => Err(Unsup::new(span, format!("`{b}` here"))),
            Residual::Range(..) => Err(Unsup::new(span, "a range here")),
            Residual::Hovered(h, a) => {
                let h = self.residual(h, span)?;
                let hover = Piece::merge(self.rval_text(h, span)?);
                let a = self.residual(a, span)?;
                let body = Piece::merge(self.rval_text(a, span)?);
                Ok(RVal::Text(vec![Piece::Hover(hover, body)]))
            }
            Residual::Clicked(attr, v, a) => {
                let v = self.residual(v, span)?;
                let value = Piece::merge(self.rval_text(v, span)?);
                if value
                    .iter()
                    .any(|p| matches!(p, Piece::Int(_) | Piece::Real(_)))
                {
                    return Err(Unsup::new(
                        span,
                        "a number that changes at runtime in a click action",
                    ));
                }
                let a = self.residual(a, span)?;
                let body = Piece::merge(self.rval_text(a, span)?);
                Ok(RVal::Text(vec![Piece::Click(attr.clone(), value, body)]))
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
                    Residual::Builtin(b) if b == "party" => Who::Party,
                    Residual::Builtin(b) if b == "player" => Who::Player,
                    _ => return Err(Unsup::new(span, format!("`{r}`"))),
                };
                let item = match args.first() {
                    Some(Residual::Const(v)) => self.item_match(v, span)?,
                    _ => return Err(Unsup::new(span, format!("`{r}`"))),
                };
                item_check(func, who, &item).map(RVal::Num).ok_or_else(|| {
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
                && matches!(&**recv, Residual::Builtin(b) if b == "party") =>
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
                if matches!(&**recv, Residual::Builtin(b) if b == "party") {
                    return Err(Unsup::unseen(span, Unseen::PartySize));
                }
                match self.residual(recv, span)? {
                    RVal::Inside(p) => Ok(RVal::Num(Ir::Inv(Box::new(Inv::Query {
                        context: String::new(),
                        command: cmd::count_entities(&self.inside_selector(&p)),
                        seen: Seen::By(Source::Region(p)),
                    })))),
                    RVal::Near(..) => Err(Unsup::unseen(span, Unseen::PartyNear)),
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
            } => self.residual_user_call(func, recv.as_deref(), args, owner, params, span),
            // A built-in the field table says can't be observed (`party.any(...)`), or one this
            // can't lower.
            Residual::Call { func, .. } => Err(match crate::check::fields::unseen_native(func) {
                Some(u) => Unsup::unseen(span, u),
                None => Unsup::new(span, format!("`{r}`")),
            }),
        }
    }

    /// The players inside element `p`'s box (`party.inside(p)`).
    pub fn inside_elem(&mut self, p: &Path, span: Span) -> Result<RVal, Unsup> {
        if self.tree.region_box(p).is_none() {
            return Err(Unsup::new(
                span,
                "`party.inside` of an element that takes no place in the world",
            ));
        }
        self.inside_selector(p);
        Ok(RVal::Inside(p.clone()))
    }

    /// A user function called in a value expansion computed (`{% if lit_count() > 2 %}`):
    /// the function of the instance at `owner` (or of the component `recv` names), with the
    /// arguments by param index.
    fn residual_user_call(
        &mut self,
        func: &str,
        recv: Option<&Residual>,
        args: &[Residual],
        owner: &str,
        params: &[usize],
        span: Span,
    ) -> Result<RVal, Unsup> {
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
            if super::is_elem_param(&self.ty(decl.file, &p.ty)) {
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
        let mut bound = Vec::new();
        for (i, (pname, slot)) in unit.params.iter().enumerate() {
            let super::Slot::Var(h, n) = slot else {
                if matches!(slot, super::Slot::Elem) {
                    continue;
                }
                return Err(Unsup::new(
                    span,
                    format!("`{func}()`'s param `{pname}` in a value"),
                ));
            };
            let v = match by_param.get(i).copied().flatten() {
                Some(a) => match self.residual(a, span)? {
                    RVal::Num(ir) => ir,
                    _ => return Err(Unsup::new(span, format!("`{func}()`'s argument `{pname}`"))),
                },
                None => {
                    let default = decl
                        .params
                        .get(i)
                        .and_then(|p| p.default.as_ref())
                        .ok_or_else(|| {
                            Unsup::new(span, format!("`{func}()` without its param `{pname}`"))
                        })?;
                    let lx = Lx {
                        inst: &key.inst,
                        file: decl.file,
                        scope: &[],
                        unit: None,
                    };
                    self.num(&lx, default)?
                }
            };
            bound.push((h.clone(), ir::coerce(v, *n)));
        }
        Ok(RVal::Num(Ir::Call(
            Box::new(CallIr {
                function: unit.id.clone(),
                args: bound,
                ret: self.names.var(&unit.path, "ret"),
                pure: self.is_pure(&key),
            }),
            num,
        )))
    }

    /// A public member of the component instance at `p`, read from outside: its `pub
    /// state` or `pub let` `field`.
    pub fn member_of_elem(&mut self, p: &Path, field: &str, span: Span) -> Result<RVal, Unsup> {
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
            let r = super::entities::EntRef::One(e);
            match field {
                "alive" => return Ok(RVal::Num(self.alive_ir(&r))),
                "health" => return Ok(RVal::Num(self.health_ir(&r))),
                "room" => return Err(Unsup::unseen(span, Unseen::EntityRoom)),
                _ => {}
            }
        }
        if let Some(comp) = self.comp_of(p) {
            let info = self.ck.env.comp(comp);
            if info.states.contains_key(field) {
                return self.state_ir(p, comp, field, span).map(RVal::Num);
            }
            if info.lets.contains_key(field) {
                return self.let_rval(p, comp, field, span);
            }
        }
        if crate::check::fields::is_block_state(&format!("Prop.{field}")) {
            return self.moving_ir(p, field, span).map(RVal::Num);
        }
        Err(Unsup::new(span, format!("`.{field}` of this element")))
    }

    /// The element a `Target` names, for reads like `#q.step.completed`.
    pub fn target_path(&self, t: &Target) -> Option<Path> {
        self.tree.target(t)
    }
}
