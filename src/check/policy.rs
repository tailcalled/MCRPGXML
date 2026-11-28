//! Concurrency policies (`exclusive fn`, `queued fn`, `restarting fn`, also on `on` handlers):
//! they only change how overlapping calls of a function that *waits* behave (LANGUAGE.md §10),
//! so a policy on a function that can't wait changes nothing and is a warning.
//!
//! "Can wait" is the same rule the script compiler uses (docs/SCRIPT.md): the body has a
//! `wait`, `wait until`, dialogue line or `choose`, or a `parallel` or `cutscene` holding
//! one, or calls (as a statement) a user function that can wait. `fork` and `emit` start
//! their targets without waiting, so they don't count. Per component, not per instance: a
//! function waits the same way wherever its component is placed.

use std::collections::{BTreeMap, BTreeSet};

use super::Checker;
use super::types::{CompId, FnRef};
use crate::syntax::ast::{self, ExprKind, Item, Member, Stmt, StmtKind};
use crate::syntax::diag::Diagnostic;
use crate::syntax::source::FileId;

impl<'a> Checker<'a> {
    pub(super) fn check_policies(&mut self) {
        let mut memo: BTreeMap<(CompId, String), bool> = BTreeMap::new();
        for c in self.user_comps() {
            let Some((file, members)) = self.members_of(c) else {
                continue;
            };
            for m in members {
                let (policy, body, what) = match m {
                    Member::Fn(f) => (f.policy, &f.body, format!("`fn {}`", f.name.name)),
                    Member::On(o) => (o.policy, &o.body, format!("`on {}`", o.event.name)),
                    _ => continue,
                };
                let Some((p, span)) = policy else {
                    continue;
                };
                let mut visiting = BTreeSet::new();
                if !self.block_waits(file, &body.stmts, &mut memo, &mut visiting) {
                    self.diags.push(
                        Diagnostic::warning(
                            span,
                            format!("`{}` changes nothing here: {what} never waits", p.word()),
                        )
                        .note("a policy only matters for a function that waits (`wait`, `wait until`, a dialogue line, or a call of a function that waits), so its calls can overlap; remove it"),
                    );
                }
            }
        }
    }

    fn members_of(&self, c: CompId) -> Option<(FileId, &'a [Member])> {
        let comp = self.env.comp(c);
        let file = comp.file;
        match self
            .prog
            .files
            .get(file.0 as usize)?
            .items
            .get(comp.item?)?
        {
            Item::Component(ac) => Some((file, &ac.members)),
            _ => None,
        }
    }

    /// Whether the function `name` of component `c` can wait (memoised; a cycle doesn't).
    fn fn_waits(
        &self,
        c: CompId,
        name: &str,
        memo: &mut BTreeMap<(CompId, String), bool>,
        visiting: &mut BTreeSet<(CompId, String)>,
    ) -> bool {
        let key = (c, name.to_string());
        if let Some(w) = memo.get(&key) {
            return *w;
        }
        if !visiting.insert(key.clone()) {
            return false;
        }
        let w = self.members_of(c).is_some_and(|(file, ms)| {
            ms.iter().any(|m| match m {
                Member::Fn(f) if f.name.name == name => {
                    self.block_waits(file, &f.body.stmts, memo, visiting)
                }
                _ => false,
            })
        });
        visiting.remove(&key);
        if visiting.is_empty() {
            memo.insert(key, w);
        }
        w
    }

    fn block_waits(
        &self,
        file: FileId,
        stmts: &[Stmt],
        memo: &mut BTreeMap<(CompId, String), bool>,
        visiting: &mut BTreeSet<(CompId, String)>,
    ) -> bool {
        stmts.iter().any(|s| match &s.kind {
            StmtKind::Wait(_)
            | StmtKind::WaitUntil(_)
            | StmtKind::Say { .. }
            | StmtKind::Choose(_) => true,
            StmtKind::Parallel(b) | StmtKind::Cutscene(b) => {
                self.block_waits(file, &b.stmts, memo, visiting)
            }
            StmtKind::If {
                branches,
                else_body,
            } => {
                branches
                    .iter()
                    .any(|(_, b)| self.block_waits(file, &b.stmts, memo, visiting))
                    || else_body
                        .as_ref()
                        .is_some_and(|b| self.block_waits(file, &b.stmts, memo, visiting))
            }
            StmtKind::While { body, .. } | StmtKind::For { body, .. } => {
                self.block_waits(file, &body.stmts, memo, visiting)
            }
            StmtKind::Expr(e) => self.call_waits(file, e, memo, visiting),
            _ => false,
        })
    }

    fn call_waits(
        &self,
        file: FileId,
        e: &ast::Expr,
        memo: &mut BTreeMap<(CompId, String), bool>,
        visiting: &mut BTreeSet<(CompId, String)>,
    ) -> bool {
        if !matches!(e.kind, ExprKind::Call(..)) {
            return false;
        }
        match self.tables[file.0 as usize]
            .calls
            .get(&e.id)
            .map(|i| &i.target)
        {
            Some(FnRef::User(callee, name)) => self.fn_waits(*callee, name, memo, visiting),
            _ => false,
        }
    }
}
