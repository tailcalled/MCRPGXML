//! Which user functions run when the map is compiled (docs/EXPANSION.md, Q7): one that reads
//! no state, no runtime value and calls only such functions and the compile-time built-ins
//! runs at compile time when its arguments are known. Expansion runs them; the checker
//! needs the same rule to know which calls in a value that follows the state happen at
//! runtime (docs/SCRIPT.md, "Reactive sources").

use std::collections::BTreeMap;

use super::types::{CompId, FnRef};
use super::{Env, FileTables, NameRef};
use crate::syntax::ast::{self, Block, Expr, ExprKind, Item, Member, StmtKind, StrPart};

/// Built-ins a compile-time function may call.
pub const COMPILE_TIME_NATIVES: [&str; 14] = [
    "chance",
    "effect",
    "List.len",
    "stairs",
    "slab",
    "wall_of",
    "log_of",
    "leaves_of",
    "dyed",
    "error",
    "warning",
    "sin",
    "cos",
    "vec",
];

/// The rule over the checked tables, memoised in `memo`.
pub struct CompileTime<'a, 'm> {
    pub tables: &'a [FileTables],
    pub env: &'a Env,
    pub files: &'a [ast::File],
    pub memo: &'m mut BTreeMap<(CompId, String), bool>,
}

impl<'a> CompileTime<'a, '_> {
    fn fn_decl(&self, c: CompId, name: &str) -> Option<&'a ast::FnDecl> {
        let info = self.env.comp(c);
        let Some(Item::Component(decl)) = info
            .item
            .and_then(|i| self.files.get(info.file.0 as usize)?.items.get(i))
        else {
            return None;
        };
        decl.members.iter().find_map(|m| match m {
            Member::Fn(f) if f.name.name == name => Some(f),
            _ => None,
        })
    }

    /// Whether `fn name` of component `c` can run at compile time. A function on a call
    /// cycle counts as compile-time while its cycle is checked (the call depth cap stops
    /// endless recursion).
    pub fn func(&mut self, c: CompId, name: &str) -> bool {
        let key = (c, name.to_string());
        if let Some(v) = self.memo.get(&key) {
            return *v;
        }
        self.memo.insert(key.clone(), true);
        let ok = match self.fn_decl(c, name) {
            Some(f) => {
                let takes_box =
                    self.env.comp(c).fns.get(name).is_some_and(|u| {
                        u.sig.params.iter().any(|p| self.env.show(&p.ty) == "Box")
                    });
                !takes_box
                    && f.params
                        .iter()
                        .all(|p| p.default.as_ref().is_none_or(|d| self.expr(d)))
                    && self.block(&f.body)
            }
            None => false,
        };
        self.memo.insert(key, ok);
        ok
    }

    fn block(&mut self, b: &'a Block) -> bool {
        b.stmts.iter().all(|s| self.stmt(s))
    }

    fn stmt(&mut self, s: &'a ast::Stmt) -> bool {
        match &s.kind {
            StmtKind::Let { value, .. } => self.expr(value),
            StmtKind::Assign { target, value, .. } => {
                matches!(
                    self.tables[target.span.file.0 as usize]
                        .names
                        .get(&target.id),
                    Some(NameRef::Local)
                ) && self.expr(value)
            }
            StmtKind::If {
                branches,
                else_body,
            } => {
                branches.iter().all(|(c, b)| self.expr(c) && self.block(b))
                    && else_body.as_ref().is_none_or(|b| self.block(b))
            }
            StmtKind::For { iter, body, .. } => self.expr(iter) && self.block(body),
            StmtKind::While { cond, body } => self.expr(cond) && self.block(body),
            StmtKind::Return(e) => e.as_ref().is_none_or(|e| self.expr(e)),
            StmtKind::Expr(e) => self.expr(e),
            _ => false,
        }
    }

    /// Whether `e` can be computed when the map is compiled (given known locals and params).
    pub fn expr(&mut self, e: &'a Expr) -> bool {
        let names = &self.tables[e.span.file.0 as usize].names;
        match &e.kind {
            ExprKind::Int(_)
            | ExprKind::Real(_)
            | ExprKind::Duration(_)
            | ExprKind::Size(..)
            | ExprKind::Bool(_)
            | ExprKind::None
            | ExprKind::Id(_) => true,
            ExprKind::Str(s) => s.parts.iter().all(|p| match p {
                StrPart::Expr(x) => self.expr(x),
                _ => true,
            }),
            ExprKind::Name(_) => !matches!(
                names.get(&e.id),
                Some(
                    NameRef::State(..)
                        | NameRef::Native(_)
                        | NameRef::Placeholder
                        | NameRef::BuildBox(_)
                        | NameRef::BuildShell(_)
                )
            ),
            ExprKind::Member(base, _) => {
                !matches!(
                    names.get(&e.id),
                    Some(
                        NameRef::State(..)
                            | NameRef::Let(..)
                            | NameRef::Native(_)
                            | NameRef::Ref(..)
                            | NameRef::Inner(..)
                    )
                ) && self.expr(base)
            }
            // Decided when the map is compiled for an element value or a child a build reads.
            ExprKind::Is(x, _) => self.expr(x),
            ExprKind::List(xs) | ExprKind::Choice(xs) => xs.iter().all(|x| self.expr(x)),
            ExprKind::Paren(x) | ExprKind::Opt(x) | ExprKind::Unary(_, x) => self.expr(x),
            ExprKind::Binary(_, a, b) | ExprKind::Range { lo: a, hi: b, .. } => {
                self.expr(a) && self.expr(b)
            }
            ExprKind::If(c, a, b) => self.expr(c) && self.expr(a) && self.expr(b),
            ExprKind::Call(callee, args) => {
                if !args.iter().all(|a| self.expr(&a.value)) {
                    return false;
                }
                if let ExprKind::Member(base, _) = &callee.kind
                    && !self.expr(base)
                {
                    return false;
                }
                match self.tables[e.span.file.0 as usize]
                    .calls
                    .get(&e.id)
                    .map(|i| i.target.clone())
                {
                    Some(FnRef::Native(f)) => {
                        let name = &self.env.native_fns[f.0 as usize].name;
                        COMPILE_TIME_NATIVES.contains(&name.as_str())
                    }
                    Some(FnRef::User(c, n)) => {
                        matches!(callee.kind, ExprKind::Name(_)) && self.func(c, &n)
                    }
                    _ => false,
                }
            }
            ExprKind::Element(_) | ExprKind::Error => false,
        }
    }
}
