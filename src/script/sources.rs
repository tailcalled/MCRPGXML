//! Reactive sources (docs/SCRIPT.md, "Reactive sources"): how a reactive value (a reactive
//! `{% if %}`, a reactive build, a re-applied value, a `when` block) notices that what it reads
//! changed.
//!
//! Every readable thing declares a [`Source`], and a reactive value watches the union of its
//! sources ([`Compiler::observe`]), found in its lowered IR:
//!
//! - **state** ([`Source::Score`]): every assignment calls the score's watchers
//!   (`stmt::Gen::watch`). The runtime announces the scores it sets itself the same way: an
//!   element's only entity dying (`#<element>.dead`, which `.alive` reads) or coming back.
//! - **inventories** ([`Source::Items`]): checked after an `inventory_changed` (`sys/poll`).
//! - **entity fields**: `x.alive` of an element's only entity is the score above; `x.health`
//!   ([`Source::Health`]) is noticed by the entity poll (`sys/ent/watch`, every 5 ticks), which
//!   calls the watchers when the health it reads differs from the last poll's.
//! - **regions** ([`Source::Region`]): which players are in an element's box
//!   (`party.inside(x)`), noticed by the region poll (`sys/regions`): its `enter` and `leave`
//!   call the watchers. Every element a reactive value reads this way gets a box in the poll.
//! - **functions**: a call of a user function is watched through its **dependency set**: the
//!   sources of everything its body reads, through the functions it calls
//!   ([`Compiler::fn_sources`]). It is called as is in the update (not inlined). It must be
//!   pure (the checker's [`crate::check::FnReads`]): no assignments to state, waits, commands
//!   or draws at random.
//!
//! Anything else (a check of the world like `party.any(near: ...)`, what a player holds, a
//! draw at random each time) can't be watched: an error with one wording
//! (`crate::check::unobservable`).

use std::collections::BTreeSet;
use std::rc::Rc;

use super::ir::{Inv, Ir, Seen};
use super::lower::{Local, Lx, RVal, opt_parts};
use super::names::Holder;
use super::text::Piece;
use super::{Compiler, Slot, UnitKey};
use crate::check::fields::Unseen;
use crate::datapack::ResourceId;
use crate::expand::{Path, Value};
use crate::syntax::ast::{self, ExprKind, StmtKind};
use crate::syntax::diag::Diagnostic;
use crate::syntax::source::Span;

/// How changes to one thing a reactive value reads are noticed.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub enum Source {
    /// A score: component state (assignments announce it), or one the runtime sets and
    /// announces itself (`#<element>.dead`).
    Score(Holder),
    /// Players' inventories: checked after any of them changed.
    Items,
    /// The health of an element's only entity: the entity poll.
    Health(Path),
    /// Which players are inside an element's box: the region poll.
    Region(Path),
}

/// A function's dependency set, or why it can't be watched.
pub type FnDeps = Result<Rc<BTreeSet<Source>>, Blocked>;

/// Why a reactive value can't be watched: an error at `span`.
#[derive(Clone, PartialEq, Debug)]
pub struct Blocked {
    pub span: Span,
    pub why: Why,
}

#[derive(Clone, PartialEq, Debug)]
pub enum Why {
    /// It depends on a read the field table says can't be observed.
    Unseen(Unseen),
    /// It depends on something whose changes the runtime can't observe (in words: a call the
    /// compiler can't follow, a value it can't lower).
    Unobserved { what: String },
    /// It calls a function that isn't pure: the function and the offending statement.
    Impure {
        func: String,
        finding: crate::check::Finding,
    },
}

impl Blocked {
    pub fn new(span: Span, what: impl Into<String>) -> Blocked {
        Blocked {
            span,
            why: Why::Unobserved { what: what.into() },
        }
    }

    /// A read the field table says can't be observed.
    pub fn unseen(span: Span, u: Unseen) -> Blocked {
        Blocked {
            span,
            why: Why::Unseen(u),
        }
    }

    /// What lowering a value found it can't follow.
    pub fn from_unsup(span: Span, u: &super::Unsup) -> Blocked {
        match u.unseen {
            Some(x) => Blocked::unseen(span, x),
            None => Blocked::new(span, u.what.clone()),
        }
    }

    /// The error (the checker's wording: `crate::check::unobservable_read`,
    /// `crate::check::impure`).
    pub fn diagnostic(&self) -> Diagnostic {
        match &self.why {
            Why::Unseen(u) => crate::check::unobservable_read(self.span, *u, None),
            Why::Unobserved { what } => crate::check::unobservable(self.span, what),
            Why::Impure { func, finding } => crate::check::impure(self.span, func, finding),
        }
    }
}

impl<'a> Compiler<'a> {
    /// The sources of a reactive value's lowered conditions and numbers (their union), or why
    /// it can't be watched.
    pub fn observe<'i>(
        &mut self,
        irs: impl IntoIterator<Item = &'i Ir>,
        span: Span,
    ) -> Result<BTreeSet<Source>, Blocked> {
        let mut out = BTreeSet::new();
        for ir in irs {
            self.collect(ir, span, &mut out)?;
        }
        Ok(out)
    }

    fn collect(&mut self, ir: &Ir, span: Span, out: &mut BTreeSet<Source>) -> Result<(), Blocked> {
        match ir {
            // A function's variables and temporaries are computed from what it reads.
            Ir::Score(h, _) if h.obj == self.names.state_obj => {
                out.insert(Source::Score(h.clone()));
            }
            Ir::Score(..) | Ir::Const(..) => {}
            Ir::Random(..) | Ir::Chance(_) => {
                return Err(Blocked::unseen(span, Unseen::DrawEachTime));
            }
            Ir::Widen(a) | Ir::Neg(a) | Ir::Not(a) => self.collect(a, span, out)?,
            Ir::Arith(_, a, b, _) | Ir::Cmp(_, a, b) | Ir::And(a, b) | Ir::Or(a, b) => {
                self.collect(a, span, out)?;
                self.collect(b, span, out)?;
            }
            Ir::If(c, a, b, _) => {
                self.collect(c, span, out)?;
                self.collect(a, span, out)?;
                self.collect(b, span, out)?;
            }
            Ir::Call(c, _) => {
                for (_, a) in &c.args {
                    self.collect(a, span, out)?;
                }
                let key = self.unit_of(&c.function);
                match key {
                    Some(k) => {
                        let deps = self.fn_sources(&k, span)?;
                        out.extend(deps.iter().cloned());
                    }
                    None => return Err(Blocked::new(span, "a call the compiler can't follow")),
                }
            }
            Ir::Inv(inv) => match &**inv {
                Inv::Count(..) => {
                    out.insert(Source::Items);
                }
                Inv::Holds(_) => return Err(Blocked::unseen(span, Unseen::Holds)),
                Inv::Take { .. } => return Err(Blocked::unseen(span, Unseen::Take)),
                Inv::Test { seen, .. } | Inv::Query { seen, .. } => match seen {
                    Seen::By(s) => {
                        out.insert(s.clone());
                    }
                    Seen::Not(u) => return Err(Blocked::unseen(span, *u)),
                },
            },
        }
        Ok(())
    }

    /// Whether the checker found nothing that a call of this function changes (and no draw).
    pub fn is_pure(&self, key: &UnitKey) -> bool {
        let (super::MemberRef::Fn(n), Some(c)) = (&key.member, self.comp_of(&key.inst)) else {
            return false;
        };
        self.ck
            .fn_reads
            .get(&(c, n.clone()))
            .is_some_and(|r| r.impure.is_none())
    }

    /// The unit whose function is `id`.
    fn unit_of(&self, id: &ResourceId) -> Option<UnitKey> {
        self.units
            .iter()
            .find(|(_, u)| &u.id == id)
            .map(|(k, _)| k.clone())
    }

    /// A function's dependency set: the sources of everything its body reads, through the
    /// functions it calls (memoised per unit). `at`: the reactive value it is called from
    /// (where an error is reported). A function that isn't pure (the checker's
    /// [`crate::check::FnReads`]) can't be watched.
    pub fn fn_sources(&mut self, key: &UnitKey, at: Span) -> FnDeps {
        if let Some(d) = self.fn_deps.get(key) {
            return d.clone().map_err(|mut b| {
                b.span = at;
                b
            });
        }
        // While it is walked (a call back into it is rejected by lowering anyway).
        self.fn_deps
            .insert(key.clone(), Ok(Rc::new(BTreeSet::new())));
        let r = self.walk_fn(key, at);
        self.fn_deps.insert(key.clone(), r.clone());
        r
    }

    fn walk_fn(&mut self, key: &UnitKey, at: Span) -> FnDeps {
        let (Some(unit), Some(decl)) = (self.unit(key), self.decl(&key.inst, &key.member)) else {
            return Err(Blocked::new(at, "a call the compiler can't follow"));
        };
        let name = match &key.member {
            super::MemberRef::Fn(n) => n.clone(),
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
        let mut scope = self.param_scope(key, &decl);
        let mut elems = key.elems.iter();
        for (pname, slot) in &unit.params {
            match slot {
                Slot::Var(h, n) => scope.push((pname.clone(), Local::Var(h.clone(), *n))),
                Slot::OptVar(h, set, n) => {
                    scope.push((pname.clone(), Local::OptVar(h.clone(), set.clone(), *n)));
                }
                Slot::Ent(h) => {
                    if let Some(e) = elems.next() {
                        scope.push((pname.clone(), Local::Ent(e.clone(), h.clone())));
                    }
                }
                Slot::AnyEnt(h) => scope.push((pname.clone(), Local::AnyEnt(h.clone()))),
                Slot::Elem => {
                    elems.next();
                }
                Slot::Player => scope.push((pname.clone(), Local::Player)),
                Slot::Other(_) => {}
            }
        }
        let mut out = BTreeSet::new();
        let mut w = Walk {
            key,
            path: unit.path.clone(),
            file: decl.file,
            scope,
            out: &mut out,
        };
        self.dep_block(&mut w, &decl.body.stmts)?;
        Ok(Rc::new(out))
    }

    fn dep_block(&mut self, w: &mut Walk<'_>, stmts: &'a [ast::Stmt]) -> Result<(), Blocked> {
        let mark = w.scope.len();
        for s in stmts {
            match &s.kind {
                StmtKind::Let { name, ty, value } => {
                    let v = self.dep_expr(w, value)?;
                    // The same kind of local as the function has ([`super::stmt`]): one that may
                    // be none keeps both sides of a `??` on it.
                    let opt = self.opt_num(w.file, ty.as_ref(), value);
                    let local = match v {
                        v if opt.is_some() && opt_parts(&v).is_some() => Local::OptVar(
                            self.names.var(&w.path, &name.name),
                            self.names.var(&w.path, &format!("{}.set", name.name)),
                            opt.unwrap_or(super::ir::Num::Int),
                        ),
                        RVal::Num(ir) | RVal::OptNum(_, ir) => {
                            Local::Var(self.names.var(&w.path, &name.name), ir.num())
                        }
                        RVal::Const(Value::None) => Local::Const(Value::None),
                        RVal::Elem(p) => Local::Elem(p),
                        RVal::Text(pieces) => {
                            Local::Text(Piece::plain(&pieces).unwrap_or_default())
                        }
                        RVal::Picked(p) => Local::Picked(p),
                        _ => Local::Var(self.names.var(&w.path, &name.name), super::ir::Num::Int),
                    };
                    w.scope.push((name.name.clone(), local));
                }
                StmtKind::Assign { value, .. } => {
                    self.dep_expr(w, value)?;
                }
                StmtKind::If {
                    branches,
                    else_body,
                } => {
                    for (c, b) in branches {
                        self.dep_expr(w, c)?;
                        self.dep_block(w, &b.stmts)?;
                    }
                    if let Some(b) = else_body {
                        self.dep_block(w, &b.stmts)?;
                    }
                }
                StmtKind::While { cond, body } => {
                    self.dep_expr(w, cond)?;
                    self.dep_block(w, &body.stmts)?;
                }
                StmtKind::For {
                    var, iter, body, ..
                } => {
                    let lx = super::lower::Lx {
                        inst: &w.key.inst,
                        file: w.file,
                        scope: &w.scope,
                        unit: None,
                    };
                    if let Some(els) = self.elements_of(&lx, iter) {
                        for p in els {
                            w.scope.push((var.name.clone(), Local::Elem(p)));
                            self.dep_block(w, &body.stmts)?;
                            w.scope.pop();
                        }
                    } else {
                        if let ExprKind::Range { lo, hi, .. } = &iter.kind {
                            self.dep_expr(w, lo)?;
                            self.dep_expr(w, hi)?;
                        }
                        let h = self.names.var(&w.path, &var.name);
                        w.scope
                            .push((var.name.clone(), Local::Var(h, super::ir::Num::Int)));
                        self.dep_block(w, &body.stmts)?;
                        w.scope.pop();
                    }
                }
                StmtKind::Return(Some(e)) | StmtKind::Expr(e) => {
                    self.dep_expr(w, e)?;
                }
                // The checker found the function pure, so nothing else is in it.
                _ => {}
            }
        }
        w.scope.truncate(mark);
        Ok(())
    }

    /// Lowers one expression of a function body and adds what it reads.
    fn dep_expr(&mut self, w: &mut Walk<'_>, e: &'a ast::Expr) -> Result<RVal, Blocked> {
        let lx = Lx {
            inst: &w.key.inst,
            file: w.file,
            scope: &w.scope,
            unit: Some(w.key),
        };
        let v = self
            .lower(&lx, e)
            .map_err(|u| Blocked::from_unsup(e.span, &u))?;
        let mut irs: Vec<Ir> = Vec::new();
        match &v {
            RVal::Num(ir) => irs.push(ir.clone()),
            RVal::OptNum(p, ir) => irs.extend([p.clone(), ir.clone()]),
            RVal::Text(pieces) => pieces_irs(pieces, &mut irs),
            _ => {}
        }
        for ir in &irs {
            self.collect(ir, e.span, w.out)?;
        }
        Ok(v)
    }

    /// Registers `update` as a watcher of every source in `sources` (docs/SCRIPT.md, "Reactive
    /// sources"): assignments and the runtime's own announcements of scores, the inventory
    /// poll (with `guard`, the leading conjuncts reading only scores, when there is one
    /// condition), the entity poll, the region poll.
    pub(super) fn watch_sources(
        &mut self,
        update: &ResourceId,
        sources: &BTreeSet<Source>,
        guard: Option<String>,
    ) {
        for s in sources {
            match s {
                Source::Score(h) => {
                    self.watchers
                        .entry(h.clone())
                        .or_default()
                        .insert(update.clone());
                }
                Source::Items => {
                    if !self.polled_switches.iter().any(|(u, _)| u == update) {
                        self.polled_switches.push((update.clone(), guard.clone()));
                    }
                }
                Source::Health(p) => {
                    self.ents.watched.insert(p.clone());
                    self.ents
                        .health_watchers
                        .entry(p.clone())
                        .or_default()
                        .insert(update.clone());
                }
                Source::Region(p) => {
                    if !self.ents.regions.contains(p) {
                        self.ents.regions.push(p.clone());
                    }
                    self.ents
                        .region_watchers
                        .entry(p.clone())
                        .or_default()
                        .insert(update.clone());
                }
            }
        }
    }

    /// A reactive value whose reads can't be lowered: the error (it can't follow them).
    pub(super) fn unwatchable(&mut self, span: Span, u: &super::Unsup) {
        self.diags.push(Blocked::from_unsup(span, u).diagnostic());
    }

    /// Lowered reactive conditions or numbers: watched by `update` through their sources, or
    /// an error saying what can't be observed. `false` on an error.
    pub(super) fn watch(&mut self, update: &ResourceId, conds: &[&Ir], span: Span) -> bool {
        match self.observe(conds.iter().copied(), span) {
            Ok(sources) => {
                let guard = match conds {
                    [c] if sources.contains(&Source::Items) => {
                        super::when::poll_guard(&self.names, c)
                    }
                    _ => None,
                };
                self.watch_sources(update, &sources, guard);
                true
            }
            Err(b) => {
                self.diags.push(b.diagnostic());
                false
            }
        }
    }
}

/// Every IR in text pieces.
fn pieces_irs(pieces: &[Piece], out: &mut Vec<Ir>) {
    for p in pieces {
        match p {
            Piece::Lit(_) => {}
            Piece::Int(ir) | Piece::Real(ir) | Piece::Word(ir, _) => out.push(ir.clone()),
            Piece::Pick(ir, alts) => {
                out.push(ir.clone());
                for a in alts {
                    pieces_irs(a, out);
                }
            }
            Piece::Styled(_, xs) => pieces_irs(xs, out),
            Piece::Hover(a, b) | Piece::Click(_, a, b) => {
                pieces_irs(a, out);
                pieces_irs(b, out);
            }
        }
    }
}

/// A function body being walked for its dependency set.
struct Walk<'w> {
    key: &'w UnitKey,
    path: String,
    file: crate::syntax::source::FileId,
    scope: Vec<(String, Local)>,
    out: &'w mut BTreeSet<Source>,
}
