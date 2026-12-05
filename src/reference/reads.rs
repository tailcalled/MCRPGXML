//! Which states a watched value reads: whatever its source names, on either side of an `if`, and
//! what the params and functions in it read in turn. An assignment to one of them, and to nothing
//! else, checks the `when` again.

use std::collections::BTreeSet;

use super::{Body, Halt, Machine};
use crate::check::NameRef;
use crate::check::types::FnRef;
use crate::expand::Path;
use crate::expand::value::{Read, Target, Value};
use crate::syntax::ast::{Expr, ExprKind, Stmt, StmtKind, StrPart};

type Reads = BTreeSet<(Path, String)>;

struct Walk {
    out: Reads,
    /// Functions looked into already.
    seen: BTreeSet<(Path, String)>,
}

impl<'a> Machine<'a> {
    pub(super) fn reads_of(&self, inst: &Path, e: &'a Expr) -> Result<Reads, Halt> {
        let mut w = Walk {
            out: Reads::new(),
            seen: BTreeSet::new(),
        };
        self.walk_expr(&mut w, inst, e)?;
        Ok(w.out)
    }

    /// The element `e` names, if it names one.
    fn named(&self, inst: &Path, e: &'a Expr) -> Option<Path> {
        let t = match &e.kind {
            ExprKind::Paren(x) | ExprKind::Opt(x) => return self.named(inst, x),
            ExprKind::Id(i) => Target::Id(i.name.clone()),
            ExprKind::Name(_) => match self.ck.table(e.span.file).names.get(&e.id)? {
                NameRef::Ref(_, r) => Target::Ref {
                    owner: inst.to_string(),
                    name: r.clone(),
                },
                _ => return None,
            },
            _ => return None,
        };
        self.index.target(&t)
    }

    fn walk_expr(&self, w: &mut Walk, inst: &Path, e: &'a Expr) -> Result<(), Halt> {
        let name = self.ck.table(e.span.file).names.get(&e.id);
        match &e.kind {
            ExprKind::Name(_) => match name {
                Some(NameRef::State(_, s)) => {
                    w.out.insert((inst.clone(), s.clone()));
                }
                Some(NameRef::Param(_, p)) => {
                    let v = self.nodes.get(inst).and_then(|n| n.attr(p));
                    if let Some(Value::Runtime(r)) = v.map(|a| &a.value) {
                        for read in r.reads() {
                            match self.read_path(&read) {
                                Some(k) => w.out.insert(k),
                                None => return self.unsupported(e.span, "what this follows"),
                            };
                        }
                    }
                }
                Some(NameRef::Let(c, n)) => {
                    if let Some(l) = crate::check::let_decl(self.ck, *c, n) {
                        self.walk_expr(w, inst, &l.value)?;
                    }
                }
                _ => {}
            },
            ExprKind::Member(base, _) => match (name, self.named(inst, base)) {
                (Some(NameRef::State(_, s)), Some(p)) => {
                    w.out.insert((p, s.clone()));
                }
                (Some(NameRef::Let(c, n)), Some(p)) => {
                    if let Some(l) = crate::check::let_decl(self.ck, *c, n) {
                        self.walk_expr(w, &p, &l.value)?;
                    }
                }
                (Some(NameRef::Variant(..)), _) => {}
                _ => return self.unsupported(e.span, "watching this"),
            },
            ExprKind::Call(callee, args) => {
                for a in args {
                    self.walk_expr(w, inst, &a.value)?;
                }
                let info = self.ck.table(e.span.file).calls.get(&e.id);
                let Some(FnRef::User(comp, f)) = info.map(|i| &i.target) else {
                    return self.unsupported(e.span, "watching this");
                };
                let at = match &callee.kind {
                    ExprKind::Member(base, _) => self.named(inst, base),
                    _ => Some(inst.clone()),
                };
                let Some(at) = at else {
                    return self.unsupported(e.span, "watching this");
                };
                if w.seen.insert((at.clone(), f.clone()))
                    && let Some(s) = self.source_of(*comp, &Body::Fn(f.clone()))
                {
                    self.walk_stmts(w, &at, &s.block.stmts)?;
                }
            }
            ExprKind::Str(s) => {
                for p in &s.parts {
                    if let StrPart::Expr(x) = p {
                        self.walk_expr(w, inst, x)?;
                    }
                }
            }
            ExprKind::Paren(x) | ExprKind::Opt(x) | ExprKind::Unary(_, x) => {
                self.walk_expr(w, inst, x)?;
            }
            ExprKind::Binary(_, a, b) | ExprKind::Range { lo: a, hi: b, .. } => {
                self.walk_expr(w, inst, a)?;
                self.walk_expr(w, inst, b)?;
            }
            ExprKind::If(c, a, b) => {
                self.walk_expr(w, inst, c)?;
                self.walk_expr(w, inst, a)?;
                self.walk_expr(w, inst, b)?;
            }
            ExprKind::List(xs) | ExprKind::Choice(xs) => {
                for x in xs {
                    self.walk_expr(w, inst, x)?;
                }
            }
            _ => {}
        }
        Ok(())
    }

    fn read_path(&self, r: &Read) -> Option<(Path, String)> {
        match r {
            Read::State { owner, name } => Some((super::path(owner), name.clone())),
            Read::Field { of, field } => Some((self.index.target(of)?, field.clone())),
            _ => None,
        }
    }

    /// The statements of a function without effects.
    fn walk_stmts(&self, w: &mut Walk, inst: &Path, stmts: &'a [Stmt]) -> Result<(), Halt> {
        for s in stmts {
            match &s.kind {
                StmtKind::Let { value: e, .. }
                | StmtKind::Assign { value: e, .. }
                | StmtKind::Return(Some(e))
                | StmtKind::Expr(e) => self.walk_expr(w, inst, e)?,
                StmtKind::If {
                    branches,
                    else_body,
                } => {
                    for (c, b) in branches {
                        self.walk_expr(w, inst, c)?;
                        self.walk_stmts(w, inst, &b.stmts)?;
                    }
                    if let Some(b) = else_body {
                        self.walk_stmts(w, inst, &b.stmts)?;
                    }
                }
                StmtKind::For { iter: e, body, .. } | StmtKind::While { cond: e, body } => {
                    self.walk_expr(w, inst, e)?;
                    self.walk_stmts(w, inst, &body.stmts)?;
                }
                _ => {}
            }
        }
        Ok(())
    }
}
