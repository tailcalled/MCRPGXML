//! The call graph between units, before any of them is compiled: which functions can wait,
//! and which calls would recurse.
//!
//! A unit *can wait* if its body has a `wait`, `wait until`, dialogue line or a `parallel`
//! holding one, or calls (as a statement) a unit that can wait. Then it is compiled in pieces,
//! and its callers wait for it, so they can wait too. Calls inside expressions can't wait (using a waiting function's
//! result is rejected where it is compiled). `fork` and `emit` start their targets without
//! waiting, so they don't count.
//!
//! Recursion of units that never wait isn't supported at runtime (their variables are one score
//! each), so such a call that can lead back to its caller is rejected where it is compiled. A
//! unit that waits runs each call on a frame of its own, so it may recurse.

use std::collections::BTreeSet;
use std::rc::Rc;

use super::lower::{Local, Lx};
use super::{Compiler, UnitKey};
use crate::check::types::FnRef;
use crate::expand::Path;
use crate::syntax::ast::{self, Expr, ExprKind, StmtKind, StrPart};
use crate::syntax::source::FileId;

/// What a unit's body does that matters to other units.
#[derive(Debug, Default)]
pub struct Body {
    /// It waits itself.
    pub waits: bool,
    /// The units it calls: `true` for a call statement (the caller waits for it).
    pub calls: Vec<(UnitKey, bool)>,
}

impl<'a> Compiler<'a> {
    /// The calls and waits of a unit's body (memoised).
    pub fn body(&mut self, key: &UnitKey) -> Rc<Body> {
        if let Some(b) = self.bodies.get(key) {
            return b.clone();
        }
        let mut body = Body::default();
        if let Some(decl) = self.decl(&key.inst, &key.member) {
            let mut scope = self.param_scope(key, &decl);
            self.walk_block(
                &key.inst,
                decl.file,
                &mut scope,
                &decl.body.stmts,
                &mut body,
            );
        }
        let b = Rc::new(body);
        self.bodies.insert(key.clone(), b.clone());
        b
    }

    /// Whether a unit can wait: a fixpoint over every unit it can reach, so calls that go
    /// round in a circle get the same answer whichever is asked first.
    pub fn is_async(&mut self, key: &UnitKey) -> bool {
        if let Some(a) = self.asyncness.get(key) {
            return *a;
        }
        let mut reach: Vec<UnitKey> = Vec::new();
        let mut seen = BTreeSet::new();
        let mut stack = vec![key.clone()];
        while let Some(k) = stack.pop() {
            if self.asyncness.contains_key(&k) || !seen.insert(k.clone()) {
                continue;
            }
            for (c, _) in &self.body(&k).calls {
                stack.push(c.clone());
            }
            reach.push(k);
        }
        let mut a: std::collections::BTreeMap<UnitKey, bool> = reach
            .iter()
            .map(|k| (k.clone(), self.body(k).waits))
            .collect();
        loop {
            let mut changed = false;
            for k in &reach {
                if a[k] {
                    continue;
                }
                let waits = self.body(k).calls.iter().any(|(c, stmt)| {
                    *stmt
                        && a.get(c)
                            .copied()
                            .or_else(|| self.asyncness.get(c).copied())
                            .unwrap_or(false)
                });
                if waits {
                    a.insert(k.clone(), true);
                    changed = true;
                }
            }
            if !changed {
                break;
            }
        }
        self.asyncness.extend(a);
        self.asyncness.get(key).copied().unwrap_or(false)
    }

    /// Whether `caller` calling `callee` recurses: `callee` is `caller` or calls it, directly
    /// or through others.
    pub fn recursive(&mut self, caller: &UnitKey, callee: &UnitKey) -> bool {
        let mut seen = BTreeSet::new();
        let mut stack = vec![callee.clone()];
        while let Some(k) = stack.pop() {
            if &k == caller {
                return true;
            }
            if !seen.insert(k.clone()) {
                continue;
            }
            for (c, _) in &self.body(&k).calls {
                stack.push(c.clone());
            }
        }
        false
    }

    fn walk_block(
        &mut self,
        inst: &Path,
        file: FileId,
        scope: &mut Vec<(String, Local)>,
        stmts: &'a [ast::Stmt],
        out: &mut Body,
    ) {
        let mark = scope.len();
        for s in stmts {
            match &s.kind {
                StmtKind::Let { name, value, .. } => {
                    self.walk_expr(inst, file, scope, value, out);
                    let lx = Lx {
                        inst,
                        file,
                        scope,
                        unit: None,
                    };
                    if let Ok(p) = self.elem_of(&lx, value) {
                        scope.push((name.name.clone(), Local::Elem(p)));
                    }
                }
                StmtKind::Assign { value, .. } => self.walk_expr(inst, file, scope, value, out),
                StmtKind::If {
                    branches,
                    else_body,
                } => {
                    for (c, b) in branches {
                        self.walk_expr(inst, file, scope, c, out);
                        self.walk_block(inst, file, scope, &b.stmts, out);
                    }
                    if let Some(b) = else_body {
                        self.walk_block(inst, file, scope, &b.stmts, out);
                    }
                }
                StmtKind::While { cond, body } => {
                    self.walk_expr(inst, file, scope, cond, out);
                    self.walk_block(inst, file, scope, &body.stmts, out);
                }
                StmtKind::For { iter, body, .. } => {
                    self.walk_expr(inst, file, scope, iter, out);
                    self.walk_block(inst, file, scope, &body.stmts, out);
                }
                StmtKind::Return(Some(e)) => self.walk_expr(inst, file, scope, e, out),
                StmtKind::Wait(e) | StmtKind::WaitUntil(e) => {
                    out.waits = true;
                    self.walk_expr(inst, file, scope, e, out);
                }
                StmtKind::Say { line, .. } => {
                    out.waits = true;
                    self.walk_expr(inst, file, scope, line, out);
                }
                StmtKind::Expr(e) => {
                    // A call statement: the caller waits for it.
                    if let ExprKind::Call(callee, args) = &e.kind {
                        if let Some(k) = self.call_key(inst, file, scope, e, callee, args) {
                            out.calls.push((k, true));
                        }
                        for a in args {
                            self.walk_expr(inst, file, scope, &a.value, out);
                        }
                    } else {
                        self.walk_expr(inst, file, scope, e, out);
                    }
                }
                StmtKind::Emit { args, .. } => {
                    for a in args.iter().flatten() {
                        self.walk_expr(inst, file, scope, &a.value, out);
                    }
                }
                // Each statement of a `parallel` is a branch the function waits for.
                StmtKind::Parallel(b) => self.walk_block(inst, file, scope, &b.stmts, out),
                // `choose` waits for the choice, then runs one option's body.
                StmtKind::Choose(opts) => {
                    out.waits = true;
                    for o in opts {
                        if let Some(c) = &o.cond {
                            self.walk_expr(inst, file, scope, c, out);
                        }
                        self.walk_block(inst, file, scope, &o.body.stmts, out);
                    }
                }
                // `fork` starts without waiting; the rest is left out of the compiled map.
                _ => {}
            }
        }
        scope.truncate(mark);
    }

    fn call_key(
        &self,
        inst: &Path,
        file: FileId,
        scope: &[(String, Local)],
        e: &Expr,
        callee: &Expr,
        args: &[ast::Arg],
    ) -> Option<UnitKey> {
        let info = self.ck.table(file).calls.get(&e.id)?;
        if !matches!(info.target, FnRef::User(..)) {
            return None;
        }
        let lx = Lx {
            inst,
            file,
            scope,
            unit: None,
        };
        self.user_call_key(&lx, callee, args, info)
            .ok()
            .map(|(k, _)| k)
    }

    /// Calls inside an expression (they can't wait, but they can recurse).
    fn walk_expr(
        &mut self,
        inst: &Path,
        file: FileId,
        scope: &[(String, Local)],
        e: &Expr,
        out: &mut Body,
    ) {
        let mut sub: Vec<&Expr> = Vec::new();
        match &e.kind {
            ExprKind::Call(callee, args) => {
                if let Some(k) = self.call_key(inst, file, scope, e, callee, args) {
                    out.calls.push((k, false));
                }
                sub.push(callee);
                sub.extend(args.iter().map(|a| &a.value));
            }
            ExprKind::Str(s) => {
                for p in &s.parts {
                    if let StrPart::Expr(x) = p {
                        sub.push(x);
                    }
                }
            }
            ExprKind::Paren(x)
            | ExprKind::Opt(x)
            | ExprKind::Unary(_, x)
            | ExprKind::Member(x, _) => sub.push(x),
            ExprKind::Binary(_, a, b) => sub.extend([&**a, &**b]),
            ExprKind::If(c, a, b) => sub.extend([&**c, &**a, &**b]),
            ExprKind::Range { lo, hi, .. } => sub.extend([&**lo, &**hi]),
            ExprKind::List(xs) | ExprKind::Choice(xs) => sub.extend(xs.iter()),
            _ => {}
        }
        for x in sub {
            self.walk_expr(inst, file, scope, x, out);
        }
    }
}
