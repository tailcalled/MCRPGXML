//! Optional values and flow (docs/CHECKER.md, "Optional values"): which conditions narrow
//! an optional, which blocks always leave, which statements wait (after a wait the player who
//! started a call may have left), and in which functions `player` may be none from the start.
//!
//! Everything here is syntactic plus the checker's tables, so it is cheap and deterministic.
//! Narrowing applies to plain names. Locals and a function's params can't change behind the code's
//! back, so a check on one holds until it is assigned; `player` until the next wait. A component's
//! param may follow something that changes, and its state is assigned by others, so a check on
//! one holds until the next **side effect** ([`Checker::stmt_effect`]): a wait, an assignment to
//! state, an `emit`, or a call that isn't pure. Code that runs when the map is compiled (markup, `build`) has
//! no such changes: there a param stays checked, and state never narrows.

use std::collections::{BTreeMap, BTreeSet};

use super::expr::Scope;
use super::types::{CompId, FnRef};
use super::{Checker, FileTables, FnReads, NameRef};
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

/// Every call statement of a plain name (`f();`) in `stmts`, at any depth: the calls a function waits
/// for (`fork` starts one without waiting).
pub fn call_stmts<'s>(stmts: &'s [Stmt], f: &mut dyn FnMut(&'s str, Span)) {
    for s in stmts {
        match &s.kind {
            StmtKind::Expr(e) => {
                if let ExprKind::Call(callee, _) = &e.kind
                    && let Some(n) = plain_name(callee)
                {
                    f(n, s.span);
                }
            }
            StmtKind::If {
                branches,
                else_body,
            } => {
                for b in branches.iter().map(|(_, b)| b).chain(else_body) {
                    call_stmts(&b.stmts, f);
                }
            }
            StmtKind::For { body: b, .. }
            | StmtKind::While { body: b, .. }
            | StmtKind::Parallel(b)
            | StmtKind::Cutscene(b) => call_stmts(&b.stmts, f),
            StmtKind::Choose(opts) => {
                for o in opts {
                    call_stmts(&o.body.stmts, f);
                }
            }
            _ => {}
        }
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

/// What the first pass over the scripts found ([`Checker::check_scripts`]).
#[derive(Debug)]
pub struct Effects {
    pub tables: Vec<FileTables>,
    pub fn_reads: BTreeMap<(CompId, String), FnReads>,
}

/// A side effect that ended a check.
#[derive(Clone, Copy, Debug)]
pub struct Ended {
    /// The statement or call.
    pub by: Span,
    /// It is in a loop the check was made before.
    pub in_loop: bool,
}

impl<'a> Checker<'a> {
    // ----- side effects ----------------------------------------------------------------------

    /// Whether the call `e` (not its arguments) has a side effect, as an expression: a user
    /// function that isn't pure ([`FnReads::impure`]), or taking items.
    pub(super) fn call_effect(&self, file: FileId, e: &Expr) -> bool {
        let Some(fx) = &self.effects else {
            return false;
        };
        match fx.tables[file.0 as usize]
            .calls
            .get(&e.id)
            .map(|i| &i.target)
        {
            Some(FnRef::User(c, n)) => fx
                .fn_reads
                .get(&(*c, n.clone()))
                .is_some_and(|r| r.impure.is_some()),
            Some(FnRef::Native(f)) => {
                super::fields::unseen_native(&self.env.native_fns[f.0 as usize].name)
                    == Some(super::fields::Unseen::Take)
            }
            _ => false,
        }
    }

    /// The first side effect in an expression (a call that isn't pure).
    pub(super) fn expr_effect(&self, file: FileId, e: &Expr) -> Option<Span> {
        let mut found = None;
        walk(e, &mut |x| {
            if matches!(x.kind, ExprKind::Call(..)) && found.is_none() && self.call_effect(file, x)
            {
                found = Some(x.span);
            }
        });
        found
    }

    /// The first side effect of a statement that the code after it (or a loop's next pass) can
    /// see: a wait, an assignment to state, an `emit`, a `fork`, a call that isn't pure (a built-in
    /// as a statement does something). A branch that returns has none for what follows.
    pub(super) fn stmt_effect(&self, file: FileId, s: &Stmt) -> Option<Span> {
        let fx = self.effects.as_ref()?;
        let tables = &fx.tables[file.0 as usize];
        let ex = |e: &Expr| self.expr_effect(file, e);
        match &s.kind {
            StmtKind::Let { value, .. } => ex(value),
            StmtKind::Assign { target, value, .. } => ex(value).or_else(|| {
                let state = match tables.names.get(&target.id) {
                    Some(NameRef::State(..)) => true,
                    Some(NameRef::Native(n)) => super::fields::is_block_state(n),
                    _ => false,
                };
                state.then_some(s.span)
            }),
            StmtKind::If {
                branches,
                else_body,
            } => branches
                .iter()
                .find_map(|(c, b)| ex(c).or_else(|| self.block_effect(file, b)))
                .or_else(|| else_body.as_ref().and_then(|b| self.block_effect(file, b))),
            StmtKind::While { cond, body } => ex(cond).or_else(|| self.block_effect(file, body)),
            StmtKind::For { iter, body, .. } => ex(iter).or_else(|| self.block_effect(file, body)),
            StmtKind::Parallel(b) | StmtKind::Cutscene(b) => self.block_effect(file, b),
            StmtKind::Return(_) | StmtKind::Error => None,
            StmtKind::Wait(_)
            | StmtKind::WaitUntil(_)
            | StmtKind::Say { .. }
            | StmtKind::Choose(_)
            | StmtKind::Fork(_)
            | StmtKind::Emit { .. } => Some(s.span),
            StmtKind::Expr(e) => match tables.calls.get(&e.id).map(|i| &i.target) {
                // A library's compile-time check: nothing at runtime.
                Some(FnRef::Native(f))
                    if matches!(
                        self.env.native_fns[f.0 as usize].name.as_str(),
                        "error" | "warning"
                    ) =>
                {
                    None
                }
                Some(FnRef::Native(_)) => Some(s.span),
                _ => ex(e),
            },
        }
    }

    /// The first side effect in a block that what follows it can see.
    pub(super) fn block_effect(&self, file: FileId, b: &ast::Block) -> Option<Span> {
        if exits(&b.stmts) {
            return None;
        }
        b.stmts.iter().find_map(|s| self.stmt_effect(file, s))
    }

    /// The side effect `by` happens here: checks on values that others may change no longer hold.
    pub(super) fn end_checks(&mut self, sc: &mut Scope, by: Option<Span>, in_loop: bool) {
        let Some(by) = by else { return };
        if sc.compile_time() {
            return;
        }
        for n in sc.unnarrow_followed() {
            self.ended.insert(n, Ended { by, in_loop });
        }
    }

    /// The notes for a name whose check ended: what ended it, and the copy to take instead.
    pub(super) fn ended_notes(&self, name: &str) -> Vec<String> {
        let Some(e) = self.ended.get(name) else {
            return Vec::new();
        };
        let f = self.prog.sources.get(e.by.file);
        let (line, _) = f.line_col(e.by.start as usize);
        let code = self.text_of(e.by);
        let code = code.lines().next().unwrap_or("").trim();
        let copy = if name == "m" { "k" } else { "m" };
        let by = if e.in_loop {
            format!(
                "before the loop, but the loop runs `{code}` (line {line}), so it may have changed"
            )
        } else {
            format!(
                "above, but `{code}` (line {line}) came after the check, and it may have changed since"
            )
        };
        vec![
            format!(
                "`{name}` was checked {by}: a check on a component's param or state holds until the next wait, assignment, `emit` or call that isn't pure"
            ),
            format!("keep the value instead: `let {copy} = {name};`, then check and use `{copy}`"),
        ]
    }

    // ----- what a condition proves -----------------------------------------------------------

    /// The names a condition proves present when it holds, and when it doesn't:
    /// `x != none`, `x == none`, `!`, `&&`, `||`, and a `bool?` read compared with a `bool`
    /// (`by.alive == true`, `player?.holds(x) == false`), which is only equal when its base is there. What a side
    /// effect later in the condition may have changed isn't proved.
    pub(super) fn facts(&mut self, sc: &Scope, c: &Expr) -> (Vec<String>, Vec<String>) {
        let (t, f) = self.facts_in(sc, c);
        self.follows_checks |= t.iter().chain(&f).any(|n| sc.followed(n));
        (t, f)
    }

    /// `names` that still hold after `e` ran.
    fn after<T>(&self, sc: &Scope, mut v: Vec<(String, T)>, e: &Expr) -> Vec<(String, T)> {
        if v.iter().any(|(n, _)| sc.followed(n)) && self.expr_effect(sc.file, e).is_some() {
            v.retain(|(n, _)| !sc.followed(n));
        }
        v
    }

    fn after_names(&self, sc: &Scope, v: Vec<String>, e: &Expr) -> Vec<String> {
        let v = v.into_iter().map(|n| (n, ())).collect();
        self.after(sc, v, e).into_iter().map(|(n, ())| n).collect()
    }

    fn facts_in(&self, sc: &Scope, c: &Expr) -> (Vec<String>, Vec<String>) {
        let file = sc.file;
        let none = |e: &Expr| matches!(e.kind, ExprKind::None);
        let bool_lit = |e: &Expr| matches!(e.kind, ExprKind::Bool(_));
        match &c.kind {
            ExprKind::Paren(x) => self.facts_in(sc, x),
            ExprKind::Unary(UnOp::Not, x) => {
                let (t, f) = self.facts_in(sc, x);
                (f, t)
            }
            ExprKind::Binary(BinOp::And, a, b) => {
                let mut t = self.after_names(sc, self.facts_in(sc, a).0, b);
                t.extend(self.facts_in(sc, b).0);
                (t, Vec::new())
            }
            ExprKind::Binary(BinOp::Or, a, b) => {
                let mut f = self.after_names(sc, self.facts_in(sc, a).1, b);
                f.extend(self.facts_in(sc, b).1);
                (Vec::new(), f)
            }
            ExprKind::Binary(op @ (BinOp::Eq | BinOp::Ne), a, b) if none(a) || none(b) => {
                let x = if none(a) { b } else { a };
                let names: Vec<String> = self.narrowable(sc, x).into_iter().collect();
                if *op == BinOp::Ne {
                    (names, Vec::new())
                } else {
                    (Vec::new(), names)
                }
            }
            // `x?.y == true` (or `== false`): equal to a `bool`, so the chain ran.
            ExprKind::Binary(op @ (BinOp::Eq | BinOp::Ne), a, b) if bool_lit(a) || bool_lit(b) => {
                let x = if bool_lit(a) { b } else { a };
                if !self.tables[file.0 as usize].guarded.contains(&x.id) {
                    return (Vec::new(), Vec::new());
                }
                let mut v = Vec::new();
                self.guard_names(sc, x, &mut v);
                let v = self.after_names(sc, v, c);
                if *op == BinOp::Eq {
                    (v, Vec::new())
                } else {
                    (Vec::new(), v)
                }
            }
            _ => (Vec::new(), Vec::new()),
        }
    }

    /// The element names a condition proves to be of a type when it holds: `x is T`, and
    /// both sides of `&&`.
    pub(super) fn type_facts(&mut self, sc: &Scope, c: &Expr) -> Vec<(String, super::types::Ty)> {
        let v = self.type_facts_in(sc, c);
        self.follows_checks |= v.iter().any(|(n, _)| sc.followed(n));
        v
    }

    fn type_facts_in(&self, sc: &Scope, c: &Expr) -> Vec<(String, super::types::Ty)> {
        match &c.kind {
            ExprKind::Paren(x) => self.type_facts_in(sc, x),
            ExprKind::Binary(BinOp::And, a, b) => {
                let mut v = self.after(sc, self.type_facts_in(sc, a), b);
                v.extend(self.type_facts_in(sc, b));
                v
            }
            ExprKind::Is(x, _) => {
                let ty = self.tables[sc.file.0 as usize].narrowed.get(&c.id).cloned();
                match (self.narrowable(sc, x), ty) {
                    (Some(n), Some(ty)) if !ty.is_lenient() => vec![(n, ty)],
                    _ => Vec::new(),
                }
            }
            _ => Vec::new(),
        }
    }

    /// `x` if it is a name that narrowing may apply to (a local, a param, the component's own
    /// state in code that runs in the game, or `player`).
    fn narrowable(&self, sc: &Scope, x: &Expr) -> Option<String> {
        let n = plain_name(x)?;
        let mut e = x;
        while let ExprKind::Paren(i) = &e.kind {
            e = i;
        }
        match self.tables[sc.file.0 as usize].names.get(&e.id) {
            Some(NameRef::Local | NameRef::Param(..)) => Some(n.to_string()),
            Some(NameRef::State(..)) if !sc.compile_time() => Some(n.to_string()),
            Some(NameRef::Native(b)) if b == "player" => Some(n.to_string()),
            _ => None,
        }
    }

    /// The names whose presence a guarded chain tests (`by` in `by?.alive`, `by.alive`).
    fn guard_names(&self, sc: &Scope, e: &Expr, out: &mut Vec<String>) {
        let guarded = |x: &Expr| self.tables[sc.file.0 as usize].guarded.contains(&x.id);
        match &e.kind {
            ExprKind::Member(base, _) => match &base.kind {
                ExprKind::Opt(x) => out.extend(self.narrowable(sc, x)),
                _ if guarded(base) => self.guard_names(sc, base, out),
                _ => out.extend(self.narrowable(sc, base)),
            },
            ExprKind::Call(callee, args) => {
                if guarded(callee) {
                    self.guard_names(sc, callee, out);
                }
                for a in args {
                    if let ExprKind::Opt(x) = &a.value.kind {
                        out.extend(self.narrowable(sc, x));
                    }
                }
            }
            _ => {}
        }
    }

    // ----- waiting ---------------------------------------------------------------------------

    /// Whether a statement can wait: `wait`, `wait until`, a dialogue line, `choose`, or a
    /// call statement of a user function that can (the script compiler's rule). A `parallel`
    /// waits for what is in it; `fork` and `emit` start their targets without waiting. A call
    /// not resolved yet (its function is checked later) is resolved by name when it is the
    /// component's own function.
    pub(super) fn stmt_waits(&self, c: Option<CompId>, file: FileId, s: &Stmt) -> bool {
        self.block_wait(c, file, std::slice::from_ref(s)).is_some()
    }

    /// The first statement in `stmts` that can wait; a call is followed by the statement that
    /// waits in what it calls, and so on.
    pub(super) fn block_wait(
        &self,
        c: Option<CompId>,
        file: FileId,
        stmts: &[Stmt],
    ) -> Option<Vec<Span>> {
        let mut seen = BTreeSet::new();
        stmts
            .iter()
            .find_map(|s| self.stmt_wait(c, file, s, &mut seen))
    }

    /// `seen`: functions looked into already (they don't wait, or are being looked into).
    fn stmt_wait(
        &self,
        c: Option<CompId>,
        file: FileId,
        s: &Stmt,
        seen: &mut BTreeSet<(CompId, String)>,
    ) -> Option<Vec<Span>> {
        let block = |b: &ast::Block, v: &mut BTreeSet<(CompId, String)>| {
            b.stmts.iter().find_map(|s| self.stmt_wait(c, file, s, v))
        };
        match &s.kind {
            StmtKind::Wait(_)
            | StmtKind::WaitUntil(_)
            | StmtKind::Say { .. }
            | StmtKind::Choose(_) => Some(vec![s.span]),
            StmtKind::Parallel(b) | StmtKind::Cutscene(b) => block(b, seen),
            StmtKind::If {
                branches,
                else_body,
            } => branches
                .iter()
                .map(|(_, b)| b)
                .chain(else_body)
                .find_map(|b| block(b, seen)),
            StmtKind::While { body, .. } | StmtKind::For { body, .. } => block(body, seen),
            StmtKind::Expr(e) => {
                let (cc, n) = self.callee_of(c, file, e)?;
                let mut chain = self.fn_wait(cc, &n, seen)?;
                chain.insert(0, s.span);
                Some(chain)
            }
            _ => None,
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

    fn fn_wait(
        &self,
        c: CompId,
        name: &str,
        seen: &mut BTreeSet<(CompId, String)>,
    ) -> Option<Vec<Span>> {
        if !seen.insert((c, name.to_string())) {
            return None;
        }
        let (file, members) = self.comp_members(c)?;
        members.iter().find_map(|m| match m {
            Member::Fn(f) if f.name.name == name => f
                .body
                .stmts
                .iter()
                .find_map(|s| self.stmt_wait(Some(c), file, s, seen)),
            _ => None,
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
    walk(e, &mut |x| {
        if let ExprKind::Call(callee, _) = &x.kind
            && let Some(n) = plain_name(callee)
            && ck.env.comp(c).fns.contains_key(n)
        {
            out.push(n.to_string());
        }
    });
}

/// Every expression in `e`, itself included (not those in element values), in no particular order.
pub(super) fn walk<'e>(e: &'e Expr, f: &mut dyn FnMut(&'e Expr)) {
    let mut stack = vec![e];
    while let Some(e) = stack.pop() {
        f(e);
        match &e.kind {
            ExprKind::Call(callee, args) => {
                stack.push(callee);
                stack.extend(args.iter().map(|a| &a.value));
            }
            ExprKind::Paren(x) | ExprKind::Opt(x) | ExprKind::Unary(_, x) => stack.push(x),
            ExprKind::Member(x, _) | ExprKind::Is(x, _) => stack.push(x),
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
