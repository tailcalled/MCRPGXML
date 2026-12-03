//! Optional values and flow (docs/CHECKER.md, "Optional values"): which conditions narrow
//! an optional, which blocks always leave, which statements wait (after a wait the player who
//! started a call may have left), and in which functions `player` may be none from the start.
//!
//! Everything here is syntactic plus the checker's tables, so it is cheap and deterministic.
//! Narrowing applies to names that can't change behind the code's back: locals, params and
//! `player` (until the next wait). Component `state` is never narrowed.

use std::collections::{BTreeMap, BTreeSet};

use super::Checker;
use super::types::{CompId, FnRef};
use crate::syntax::ast::{self, BinOp, Expr, ExprKind, Item, Member, Stmt, StmtKind, UnOp};
use crate::syntax::source::{FileId, Span};

/// Where an expression sits, for the rules about `x?` and optional chains.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Pos {
    /// Anywhere else: `x?` is an error; a chain here is the outermost link.
    Plain,
    /// The receiver of `.` or the callee of a call: a link of a longer chain.
    Link,
    /// A call argument: `x?` makes the call conditional.
    Arg,
}

/// Why a chain link may not run.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Guard {
    /// A `?` was written in the chain (`by?.room.lock_doors()`): actions are fine.
    Explicit,
    /// Only reads of optionals (`by.room`): a read is fine, an action is an error.
    Implicit,
}

/// Built-in events whose handlers have a player: who clicked, entered, left, picked up or
/// joined.
const PLAYER_EVENTS: [&str; 6] = ["talk", "use", "enter", "leave", "pickup", "join"];

/// Why `player` may be none in a handler of `event`, or `None` when it is the player who
/// caused it. A custom event's handlers run as whoever emitted it, which the handler can't
/// know (user, optional values follow-up: no cross-component analysis), so `player` may be
/// none there too.
pub fn event_without_player(event: &str) -> Option<String> {
    if PLAYER_EVENTS.contains(&event) {
        return None;
    }
    Some(match event {
        "hurt" | "death" => {
            format!("in a `{event}` handler `player` is the attacker only when a player attacked")
        }
        "spawn" | "tick" | "start" => {
            format!("a `{event}` handler runs with no player (as the server or the entity)")
        }
        _ => format!(
            "`{event}` is a custom event: its handler runs as whoever emitted it, which may be no player"
        ),
    })
}

/// Why `player` may be none in a `pub fn` (user, optional values follow-up).
pub fn pub_fn_without_player(name: &str) -> String {
    format!(
        "`{name}` is a `pub fn`, so its caller is unknown; a function that needs a player takes one as a param (`p: Player`, called with `player` or `player?`)"
    )
}

/// Why `player` may be none in a `when` block.
pub const LET_NO_PLAYER: &str = "a `let` member is read from anywhere, with no player of its own";
pub const WHEN_NO_PLAYER: &str = "a `when` block runs when its value turns true, which may happen with no player (a timer checks inventories)";

/// The note for `player` after a wait.
pub const AFTER_WAIT: &str = "after a wait (`wait`, a dialogue line, `choose`, or a call that waits) the player who started this may have left";

/// The name an expression is, if it is a plain name (through parentheses).
pub fn plain_name(e: &Expr) -> Option<&str> {
    match &e.kind {
        ExprKind::Name(n) => Some(&n.name),
        ExprKind::Paren(x) => plain_name(x),
        _ => None,
    }
}

/// Whether a block always leaves the function: it ends in `return`, or in an `if` with an
/// `else` whose every branch does.
pub fn exits(stmts: &[Stmt]) -> bool {
    match stmts.last().map(|s| &s.kind) {
        Some(StmtKind::Return(_)) => true,
        Some(StmtKind::If {
            branches,
            else_body: Some(e),
        }) => branches.iter().all(|(_, b)| exits(&b.stmts)) && exits(&e.stmts),
        _ => false,
    }
}

/// The names `stmts` assign, at any depth (nested blocks and loops included), each with where
/// first. A variable declared inside hides an outer one of its name from there on.
pub fn assigned(stmts: &[Stmt]) -> BTreeMap<String, Span> {
    fn walk(stmts: &[Stmt], mut own: BTreeSet<String>, out: &mut BTreeMap<String, Span>) {
        for s in stmts {
            match &s.kind {
                StmtKind::Let { name, .. } => {
                    own.insert(name.name.clone());
                }
                StmtKind::Assign { target, .. } => {
                    if let Some(n) = plain_name(target)
                        && !own.contains(n)
                    {
                        out.entry(n.to_string()).or_insert(target.span);
                    }
                }
                StmtKind::If {
                    branches,
                    else_body,
                } => {
                    for b in branches.iter().map(|(_, b)| b).chain(else_body) {
                        walk(&b.stmts, own.clone(), out);
                    }
                }
                StmtKind::For { var, body, .. } => {
                    let mut own = own.clone();
                    own.insert(var.name.clone());
                    walk(&body.stmts, own, out);
                }
                StmtKind::While { body: b, .. } | StmtKind::Parallel(b) | StmtKind::Cutscene(b) => {
                    walk(&b.stmts, own.clone(), out)
                }
                StmtKind::Choose(opts) => {
                    for o in opts {
                        walk(&o.body.stmts, own.clone(), out);
                    }
                }
                StmtKind::Return(_)
                | StmtKind::Wait(_)
                | StmtKind::WaitUntil(_)
                | StmtKind::Fork(_)
                | StmtKind::Emit { .. }
                | StmtKind::Say { .. }
                | StmtKind::Expr(_)
                | StmtKind::Error => {}
            }
        }
    }
    let mut out = BTreeMap::new();
    walk(stmts, BTreeSet::new(), &mut out);
    out
}

impl<'a> Checker<'a> {
    /// The names a condition proves present when it holds, and when it doesn't:
    /// `x != none`, `x == none`, `!`, `&&`, `||`, and a `bool?` read used as a condition
    /// (`by.alive`, `player?.holds(x)`), which is only true when its base is there.
    pub(super) fn facts(&self, file: FileId, c: &Expr) -> (Vec<String>, Vec<String>) {
        let none = |e: &Expr| matches!(e.kind, ExprKind::None);
        match &c.kind {
            ExprKind::Paren(x) => self.facts(file, x),
            ExprKind::Unary(UnOp::Not, x) => {
                let (t, f) = self.facts(file, x);
                (f, t)
            }
            ExprKind::Binary(BinOp::And, a, b) => {
                let (mut t, _) = self.facts(file, a);
                t.extend(self.facts(file, b).0);
                (t, Vec::new())
            }
            ExprKind::Binary(BinOp::Or, a, b) => {
                let (_, mut f) = self.facts(file, a);
                f.extend(self.facts(file, b).1);
                (Vec::new(), f)
            }
            ExprKind::Binary(op @ (BinOp::Eq | BinOp::Ne), a, b) if none(a) || none(b) => {
                let x = if none(a) { b } else { a };
                let names: Vec<String> = self.narrowable(file, x).into_iter().collect();
                if *op == BinOp::Ne {
                    (names, Vec::new())
                } else {
                    (Vec::new(), names)
                }
            }
            _ if matches!(
                self.tables[file.0 as usize].conversions.get(&c.id),
                Some(super::Conversion::AbsentFalse)
            ) =>
            {
                let mut v = Vec::new();
                self.guard_names(file, c, &mut v);
                (v, Vec::new())
            }
            _ => (Vec::new(), Vec::new()),
        }
    }

    /// The element names a condition proves to be of a type when it holds: `x is T`, and
    /// both sides of `&&`.
    pub(super) fn type_facts(&self, file: FileId, c: &Expr) -> Vec<(String, super::types::Ty)> {
        match &c.kind {
            ExprKind::Paren(x) => self.type_facts(file, x),
            ExprKind::Binary(BinOp::And, a, b) => {
                let mut v = self.type_facts(file, a);
                v.extend(self.type_facts(file, b));
                v
            }
            ExprKind::Is(x, _) => {
                let ty = self.tables[file.0 as usize].narrowed.get(&c.id).cloned();
                match (self.narrowable(file, x), ty) {
                    (Some(n), Some(ty)) if !ty.is_lenient() => vec![(n, ty)],
                    _ => Vec::new(),
                }
            }
            _ => Vec::new(),
        }
    }

    /// `x` if it is a name that narrowing may apply to (a local, a param or `player`).
    fn narrowable(&self, file: FileId, x: &Expr) -> Option<String> {
        let n = plain_name(x)?;
        let mut e = x;
        while let ExprKind::Paren(i) = &e.kind {
            e = i;
        }
        match self.tables[file.0 as usize].names.get(&e.id) {
            Some(super::NameRef::Local | super::NameRef::Param(..)) => Some(n.to_string()),
            Some(super::NameRef::Native(b)) if b == "player" => Some(n.to_string()),
            _ => None,
        }
    }

    /// The names whose presence a guarded chain tests (`by` in `by?.alive`, `by.alive`).
    fn guard_names(&self, file: FileId, e: &Expr, out: &mut Vec<String>) {
        let guarded = |x: &Expr| self.tables[file.0 as usize].guarded.contains(&x.id);
        match &e.kind {
            ExprKind::Member(base, _) => match &base.kind {
                ExprKind::Opt(x) => out.extend(self.narrowable(file, x)),
                _ if guarded(base) => self.guard_names(file, base, out),
                _ => out.extend(self.narrowable(file, base)),
            },
            ExprKind::Call(callee, args) => {
                if guarded(callee) {
                    self.guard_names(file, callee, out);
                }
                for a in args {
                    if let ExprKind::Opt(x) = &a.value.kind {
                        out.extend(self.narrowable(file, x));
                    }
                }
            }
            _ => {}
        }
    }

    // ----- waiting ---------------------------------------------------------------------------

    /// Whether a statement can wait: `wait`, `wait until`, a dialogue line, `choose`, or a
    /// call statement of a user function that can (the script compiler's rule, as in
    /// `policy`). A call not resolved yet (its function is checked later) is resolved by name
    /// when it is the component's own function.
    pub(super) fn stmt_waits(&self, c: Option<CompId>, file: FileId, s: &Stmt) -> bool {
        let mut visiting = BTreeSet::new();
        self.stmt_waits_in(c, file, s, &mut visiting)
    }

    fn stmt_waits_in(
        &self,
        c: Option<CompId>,
        file: FileId,
        s: &Stmt,
        visiting: &mut BTreeSet<(CompId, String)>,
    ) -> bool {
        let block = |b: &ast::Block, v: &mut BTreeSet<(CompId, String)>| {
            b.stmts.iter().any(|s| self.stmt_waits_in(c, file, s, v))
        };
        match &s.kind {
            StmtKind::Wait(_)
            | StmtKind::WaitUntil(_)
            | StmtKind::Say { .. }
            | StmtKind::Choose(_) => true,
            StmtKind::Parallel(b) | StmtKind::Cutscene(b) => block(b, visiting),
            StmtKind::If {
                branches,
                else_body,
            } => {
                branches.iter().any(|(_, b)| block(b, visiting))
                    || else_body.as_ref().is_some_and(|b| block(b, visiting))
            }
            StmtKind::While { body, .. } | StmtKind::For { body, .. } => block(body, visiting),
            StmtKind::Expr(e) => match self.callee_of(c, file, e) {
                Some((cc, n)) => self.fn_waits_in(cc, &n, visiting),
                None => false,
            },
            _ => false,
        }
    }

    /// The user function a call expression calls: from the tables, else (not checked yet) the
    /// component's own function of that name.
    fn callee_of(&self, c: Option<CompId>, file: FileId, e: &Expr) -> Option<(CompId, String)> {
        let ExprKind::Call(callee, _) = &e.kind else {
            return None;
        };
        match self.tables[file.0 as usize]
            .calls
            .get(&e.id)
            .map(|i| &i.target)
        {
            Some(FnRef::User(cc, n)) => Some((*cc, n.clone())),
            Some(_) => None,
            None => {
                let n = plain_name(callee)?;
                let c = c?;
                self.env
                    .comp(c)
                    .fns
                    .contains_key(n)
                    .then(|| (c, n.to_string()))
            }
        }
    }

    fn fn_waits_in(
        &self,
        c: CompId,
        name: &str,
        visiting: &mut BTreeSet<(CompId, String)>,
    ) -> bool {
        if !visiting.insert((c, name.to_string())) {
            return false;
        }
        let Some((file, members)) = self.comp_members(c) else {
            return false;
        };
        members.iter().any(|m| match m {
            Member::Fn(f) if f.name.name == name => f
                .body
                .stmts
                .iter()
                .any(|s| self.stmt_waits_in(Some(c), file, s, visiting)),
            _ => false,
        })
    }

    pub(super) fn comp_members(&self, c: CompId) -> Option<(FileId, &'a [Member])> {
        let comp = self.env.comp(c);
        match self
            .prog
            .files
            .get(comp.file.0 as usize)?
            .items
            .get(comp.item?)?
        {
            Item::Component(ac) => Some((comp.file, &ac.members)),
            _ => None,
        }
    }

    // ----- where `player` may be none --------------------------------------------------------

    /// The functions of component `c` in which `player` may be none from the start, with why:
    /// bound to an event without a player (`on:tick={f}`), or called (or forked) from a place
    /// where it may be none: a handler without a player, or after a wait. Only calls of the
    /// component's own functions by name are followed; a `pub fn` called from elsewhere
    /// starts with its caller's player, taken as present (see CHECKER.md).
    pub(super) fn player_entries(&self, c: CompId) -> BTreeMap<String, String> {
        let mut out: BTreeMap<String, String> = BTreeMap::new();
        for h in &self.pending_handlers {
            if let FnRef::User(hc, n) = &h.func
                && *hc == c
                && let Some(why) = event_without_player(&h.event)
            {
                out.entry(n.clone()).or_insert(format!(
                    "`{n}` handles `{}` (`on:{}`): {why}",
                    h.event, h.event
                ));
            }
        }
        let Some((file, members)) = self.comp_members(c) else {
            return out;
        };
        for m in members {
            if let Member::Fn(f) = m
                && f.public
            {
                out.entry(f.name.name.clone())
                    .or_insert_with(|| pub_fn_without_player(&f.name.name));
            }
        }
        // Each round can only add functions, so the number of functions bounds the rounds.
        let fns = self.env.comp(c).fns.len();
        for _ in 0..=fns {
            let mut found: Vec<(String, String)> = Vec::new();
            let mut bodies = Vec::new();
            for m in members {
                match m {
                    Member::Fn(f) => bodies.push((
                        &f.body,
                        out.contains_key(&f.name.name),
                        format!("`fn {}`", f.name.name),
                    )),
                    Member::On(o) => bodies.push((
                        &o.body,
                        event_without_player(&o.event.name).is_some(),
                        format!("`on {}`", o.event.name),
                    )),
                    Member::When(w) => bodies.push((&w.body, true, "a `when` block".to_string())),
                    Member::For(fw) => {
                        for w in &fw.whens {
                            bodies.push((&w.body, true, "a `when` block".to_string()));
                        }
                    }
                    Member::State(_) | Member::Bubble(_) | Member::Let(_) => {}
                }
            }
            for (body, opt, what) in bodies {
                let mut calls = Vec::new();
                self.calls_by_player(c, file, &body.stmts, opt, &mut calls);
                for (n, opt) in calls {
                    if opt && !out.contains_key(&n) {
                        found.push((
                            n.clone(),
                            format!("`{n}` is called from {what}, where `player` may be none"),
                        ));
                    }
                }
            }
            if found.is_empty() {
                break;
            }
            for (n, why) in found {
                out.entry(n).or_insert(why);
            }
        }
        out
    }

    /// The component's own functions called in `stmts`, each with whether `player` may be
    /// none at the call (`opt` at the start, and from the first wait on).
    fn calls_by_player(
        &self,
        c: CompId,
        file: FileId,
        stmts: &[Stmt],
        mut opt: bool,
        out: &mut Vec<(String, bool)>,
    ) {
        for s in stmts {
            let waits = self.stmt_waits(Some(c), file, s);
            let mut exprs: Vec<&Expr> = Vec::new();
            let mut blocks: Vec<(&[Stmt], bool)> = Vec::new();
            match &s.kind {
                StmtKind::Let { value, .. } => exprs.push(value),
                StmtKind::Assign { target, value, .. } => exprs.extend([target, value]),
                StmtKind::If {
                    branches,
                    else_body,
                } => {
                    for (cond, b) in branches {
                        exprs.push(cond);
                        blocks.push((&b.stmts, opt));
                    }
                    if let Some(b) = else_body {
                        blocks.push((&b.stmts, opt));
                    }
                }
                StmtKind::For { iter, body, .. } => {
                    exprs.push(iter);
                    blocks.push((&body.stmts, opt || waits));
                }
                StmtKind::While { cond, body } => {
                    exprs.push(cond);
                    blocks.push((&body.stmts, opt || waits));
                }
                StmtKind::Return(Some(e))
                | StmtKind::Wait(e)
                | StmtKind::Fork(e)
                | StmtKind::Expr(e) => exprs.push(e),
                StmtKind::WaitUntil(e) => {
                    // Polled while it waits.
                    let mut v = Vec::new();
                    own_calls(self, c, e, &mut v);
                    out.extend(v.into_iter().map(|n| (n, true)));
                }
                StmtKind::Emit { args, .. } => {
                    exprs.extend(args.iter().flatten().map(|a| &a.value));
                }
                StmtKind::Say { line, .. } => exprs.push(line),
                StmtKind::Choose(opts) => {
                    for o in opts {
                        if let Some(cond) = &o.cond {
                            exprs.push(cond);
                        }
                        blocks.push((&o.body.stmts, true));
                    }
                }
                StmtKind::Parallel(b) | StmtKind::Cutscene(b) => blocks.push((&b.stmts, opt)),
                StmtKind::Return(None) | StmtKind::Error => {}
            }
            for e in exprs {
                let mut v = Vec::new();
                own_calls(self, c, e, &mut v);
                out.extend(v.into_iter().map(|n| (n, opt)));
            }
            for (b, o) in blocks {
                self.calls_by_player(c, file, b, o, out);
            }
            opt |= waits;
        }
    }
}

/// Calls of component `c`'s own functions by name anywhere in `e`.
fn own_calls(ck: &Checker<'_>, c: CompId, e: &Expr, out: &mut Vec<String>) {
    let mut stack = vec![e];
    while let Some(e) = stack.pop() {
        match &e.kind {
            ExprKind::Call(callee, args) => {
                if let Some(n) = plain_name(callee)
                    && ck.env.comp(c).fns.contains_key(n)
                {
                    out.push(n.to_string());
                }
                stack.push(callee);
                stack.extend(args.iter().map(|a| &a.value));
            }
            ExprKind::Paren(x) | ExprKind::Opt(x) | ExprKind::Unary(_, x) => stack.push(x),
            ExprKind::Member(x, _) => stack.push(x),
            ExprKind::Binary(_, a, b) | ExprKind::Range { lo: a, hi: b, .. } => {
                stack.extend([&**a, &**b]);
            }
            ExprKind::If(a, b, c) => stack.extend([&**a, &**b, &**c]),
            ExprKind::List(xs) | ExprKind::Choice(xs) => stack.extend(xs.iter()),
            ExprKind::Str(s) => {
                for p in &s.parts {
                    if let ast::StrPart::Expr(x) = p {
                        stack.push(x);
                    }
                }
            }
            _ => {}
        }
    }
}
