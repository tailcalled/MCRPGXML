//! Reactive sources, checked (docs/SCRIPT.md, "Reactive sources"; docs/CHECKER.md).
//!
//! A value that follows the state (a reactive `{% if %}`, a re-applied attribute, a `when`
//! value) is computed again when something it reads changes, so everything it reads must
//! announce its changes: state, inventories, an entity's `alive` and `health`, who is inside a
//! place (`party.inside(room)`), and **pure** functions of those. This pass runs once every
//! table is filled, over the values the markup and member checks collected
//! ([`super::Checker::reactive`]):
//!
//! - a read the runtime can't observe (`party.any(near: ...)`, `player.holds(x)`, an entity's
//!   `room`, `party.size()`) is an error with one wording ([`unobservable_read`]): which reads
//!   are observed, and why the others aren't, is the field table's ([`super::fields`]);
//! - a call of a user function needs a pure function: no assignment to state, no wait,
//!   dialogue or `choose`, no command or other action, no draw at random. Each function's
//!   findings ([`FnReads`], through the functions it calls) are kept in
//!   [`super::Checked::fn_reads`] for the script compiler, which computes the function's
//!   dependency set; an impure one is an error naming the offending statement ([`impure`]).
//!
//! Only reads written directly in the value are checked here; a value reaching a place
//! through a param is checked by the script compiler, with the same words.

use std::collections::{BTreeMap, BTreeSet};

use super::fields::{self, Unseen};
use super::types::{CompId, FnRef};
use super::{Checker, NameRef};
use crate::syntax::ast::{BinOp, Expr, ExprKind, Member, Stmt, StmtKind};
use crate::syntax::diag::Diagnostic;
use crate::syntax::source::{FileId, Span};

/// What every "can't observe" error says about what can be watched.
pub const REACTIVE_SOURCES_NOTE: &str = "a value that follows the state (a reactive `{% if %}`, a `when`, a re-applied attribute) is computed again when what it reads changes: state, inventories (`party.has`, `party.count`), an entity's `alive` and `health`, a lever's `powered`, whether a door is `open`, whether a container is `locked`, who is in a place (`party.inside(room)`), and pure functions of those";

/// What every "isn't pure" error says.
pub const PURE_NOTE: &str = "a function in a value that follows the state is called again whenever what it reads changes, so it may only read: no assignments to state, waits, dialogue, commands or draws at random";

/// One thing found in a function (the statement or expression, and what it does).
#[derive(Clone, PartialEq, Debug)]
pub struct Finding {
    pub span: Span,
    /// `"assigns the state `lit`"`, `` "`party.any(...)`" ``.
    pub what: String,
    /// The function it is in (it may be one the checked function calls).
    pub func: String,
}

/// What a function's body does that matters to a reactive value calling it.
#[derive(Clone, PartialEq, Debug, Default)]
pub struct FnReads {
    /// The first thing that makes it impure.
    pub impure: Option<Finding>,
    /// The first read whose changes the runtime can't observe.
    pub unobserved: Option<UnseenAt>,
}

/// A read the runtime can't observe, where it is, and the function it is in.
#[derive(Clone, PartialEq, Debug)]
pub struct UnseenAt {
    pub span: Span,
    pub unseen: Unseen,
    pub func: String,
}

/// The error for a value depending on a read the runtime can't observe (`func`: the function
/// it is in, when the value calls one): the same words from the checker and the script
/// compiler.
pub fn unobservable_read(span: Span, u: Unseen, func: Option<&str>) -> Diagnostic {
    let what = match func {
        Some(f) => format!("{} (in `{f}`)", u.what()),
        None => u.what(),
    };
    let d = unobservable(span, &what);
    match u.note() {
        Some(n) => d.note(n),
        None => d,
    }
}

/// The error for a value depending on something the runtime can't observe (in words: a read
/// the field table doesn't declare, such as a call the script compiler can't follow).
pub fn unobservable(span: Span, what: &str) -> Diagnostic {
    Diagnostic::error(
        span,
        format!("this value depends on {what}, whose changes the runtime can't observe"),
    )
    .note(REACTIVE_SOURCES_NOTE)
}

/// The error for a value calling `func`, which isn't pure (`f`: the offending statement).
pub fn impure(span: Span, func: &str, f: &Finding) -> Diagnostic {
    let inner = if f.func == func {
        String::new()
    } else {
        format!(" (in `{}`, which it calls)", f.func)
    };
    Diagnostic::error(
        span,
        format!(
            "this value calls `{func}()`, which isn't pure: it {}{inner}",
            f.what
        ),
    )
    .label(f.span, f.what.clone())
    .note(PURE_NOTE)
}

/// A function, by component and name.
type FnKey = (CompId, String);
/// Each function's findings.
type FnMemo = BTreeMap<FnKey, FnReads>;

/// A problem with one read.
enum Problem {
    /// A read the runtime can't observe, and the function it is in (when the value calls one).
    Unobserved(Span, Unseen, Option<String>),
    Impure(String, Finding),
}

impl<'a> Checker<'a> {
    /// The findings of every user function, through the functions it calls (memoised).
    pub(super) fn compute_fn_reads(&mut self) -> BTreeMap<(CompId, String), FnReads> {
        let mut memo = BTreeMap::new();
        for c in 0..self.env.comps.len() {
            let c = CompId(c as u32);
            let Some((_, members)) = self.comp_members(c) else {
                continue;
            };
            for m in members {
                if let Member::Fn(f) = m {
                    let mut visiting = BTreeSet::new();
                    self.fn_reads(c, &f.name.name, &mut memo, &mut visiting);
                }
            }
        }
        memo
    }

    fn fn_reads(
        &self,
        c: CompId,
        name: &str,
        memo: &mut BTreeMap<(CompId, String), FnReads>,
        visiting: &mut BTreeSet<(CompId, String)>,
    ) -> FnReads {
        let key = (c, name.to_string());
        if let Some(r) = memo.get(&key) {
            return r.clone();
        }
        // A call back into a function being walked adds nothing (recursion is the script
        // compiler's to reject).
        if !visiting.insert(key.clone()) {
            return FnReads::default();
        }
        let mut out = FnReads::default();
        if let Some((file, members)) = self.comp_members(c) {
            for m in members {
                if let Member::Fn(f) = m
                    && f.name.name == name
                {
                    let mut w = FnWalk {
                        file,
                        func: name,
                        memo,
                        visiting,
                        out: &mut out,
                    };
                    self.walk_stmts(&mut w, &f.body.stmts);
                }
            }
        }
        visiting.remove(&key);
        memo.insert(key, out.clone());
        out
    }

    fn walk_stmts(&self, w: &mut FnWalk<'_>, stmts: &[Stmt]) {
        for s in stmts {
            // What it does, and the statement (its first line) as written.
            let code = self.src_of(s.span);
            let code = code.lines().next().unwrap_or("").trim();
            let found = |what: &str| Finding {
                span: s.span,
                what: format!("{what}: `{code}`"),
                func: w.func.to_string(),
            };
            match &s.kind {
                StmtKind::Let { value, .. } => self.walk_fn_expr(w, value),
                StmtKind::Assign { target, value, .. } => {
                    if let Some(NameRef::State(_, n)) =
                        self.tables[w.file.0 as usize].names.get(&target.id)
                    {
                        w.impure(found(&format!("assigns the state `{n}`")));
                    }
                    if self.assigns_block(w.file, target) {
                        w.impure(found("changes a block"));
                    }
                    self.walk_fn_expr(w, value);
                }
                StmtKind::If {
                    branches,
                    else_body,
                } => {
                    for (c, b) in branches {
                        self.walk_fn_expr(w, c);
                        self.walk_stmts(w, &b.stmts);
                    }
                    if let Some(b) = else_body {
                        self.walk_stmts(w, &b.stmts);
                    }
                }
                StmtKind::While { cond, body } => {
                    self.walk_fn_expr(w, cond);
                    self.walk_stmts(w, &body.stmts);
                }
                StmtKind::For { iter, body, .. } => {
                    self.walk_fn_expr(w, iter);
                    self.walk_stmts(w, &body.stmts);
                }
                StmtKind::Return(Some(e)) => self.walk_fn_expr(w, e),
                StmtKind::Return(None) | StmtKind::Error => {}
                StmtKind::Wait(_) | StmtKind::WaitUntil(_) => w.impure(found("waits")),
                StmtKind::Say { .. } => w.impure(found("says a dialogue line")),
                StmtKind::Choose(_) => w.impure(found("asks a `choose`")),
                StmtKind::Parallel(_) => w.impure(found("runs a `parallel`")),
                StmtKind::Cutscene(_) => w.impure(found("plays a cutscene")),
                StmtKind::Fork(_) => w.impure(found("starts a call (`fork`)")),
                StmtKind::Emit { event, .. } => w.impure(found(&format!("emits `{}`", event.name))),
                StmtKind::Expr(e) => {
                    let call = match &e.kind {
                        ExprKind::Call(..) => self.tables[w.file.0 as usize].calls.get(&e.id),
                        _ => None,
                    };
                    match call.map(|i| &i.target) {
                        // A library's compile-time check: nothing at runtime.
                        Some(FnRef::Native(f))
                            if matches!(
                                self.env.native_fns[f.0 as usize].name.as_str(),
                                "error" | "warning"
                            ) =>
                        {
                            self.walk_fn_expr(w, e)
                        }
                        // A built-in as a statement does something (`party.say`, `sound`...).
                        Some(FnRef::Native(f)) => {
                            let n = &self.env.native_fns[f.0 as usize].name;
                            w.impure(found(&format!("runs `{}`", short(n))));
                        }
                        _ => self.walk_fn_expr(w, e),
                    }
                }
            }
        }
    }

    /// An expression in a function body: its reads, and draws at random (impure there).
    fn walk_fn_expr(&self, w: &mut FnWalk<'_>, e: &Expr) {
        let mut ctx = ReadCx {
            file: w.file,
            in_fn: true,
            memo: Some((&mut *w.memo, &mut *w.visiting)),
            lets: BTreeSet::new(),
            ct: BTreeMap::new(),
        };
        match self.read_problem(&mut ctx, e) {
            Some(Problem::Impure(_, mut f)) => {
                // A draw or an action written here, or found in a function it calls.
                if f.func.is_empty() {
                    f.func = w.func.to_string();
                }
                w.impure(f);
            }
            Some(Problem::Unobserved(span, unseen, func)) if w.out.unobserved.is_none() => {
                w.out.unobserved = Some(UnseenAt {
                    span,
                    unseen,
                    func: func.unwrap_or_else(|| w.func.to_string()),
                });
            }
            _ => {}
        }
    }

    /// The source text of `s`.
    pub(super) fn src_of(&self, s: Span) -> String {
        self.prog
            .sources
            .get(s.file)
            .text
            .get(s.start as usize..s.end as usize)
            .unwrap_or("")
            .to_string()
    }

    /// The first problem with what `e` reads, for a value that follows the state.
    fn read_problem(&self, cx: &mut ReadCx<'_>, e: &Expr) -> Option<Problem> {
        let file = cx.file;
        let names = &self.tables[file.0 as usize].names;
        let src = |s: Span| self.src_of(s);
        match &e.kind {
            ExprKind::Name(_) => match names.get(&e.id) {
                Some(NameRef::Let(c, n)) => self.let_problem(cx, *c, n),
                _ => None,
            },
            ExprKind::Member(b, m) => match names.get(&e.id) {
                // A field of an element (`boss.room`) the field table says can't be observed.
                Some(NameRef::Native(n)) if let Some(u) = fields::unseen_native(n) => {
                    Some(Problem::Unobserved(e.span, u, None))
                }
                Some(NameRef::Let(c, n)) => self.let_problem(cx, *c, n),
                _ => {
                    let _ = m;
                    self.read_problem(cx, b)
                }
            },
            ExprKind::Call(callee, args) => {
                let info = self.tables[file.0 as usize].calls.get(&e.id);
                match info.map(|i| &i.target) {
                    // Run when the map is compiled (no state read, arguments known): not a
                    // read at runtime at all.
                    Some(FnRef::User(c, n))
                        if !cx.in_fn && matches!(callee.kind, ExprKind::Name(_)) && {
                            let mut ct = super::CompileTime {
                                tables: &self.tables,
                                env: &self.env,
                                files: &self.prog.files,
                                memo: &mut cx.ct,
                            };
                            ct.func(*c, n) && args.iter().all(|a| ct.expr(&a.value))
                        } => {}
                    Some(FnRef::User(c, n)) => {
                        let r = match cx.memo.as_mut() {
                            Some((memo, visiting)) => self.fn_reads(*c, n, memo, visiting),
                            None => {
                                let mut memo = BTreeMap::new();
                                let mut visiting = BTreeSet::new();
                                self.fn_reads(*c, n, &mut memo, &mut visiting)
                            }
                        };
                        if let Some(f) = r.impure {
                            return Some(Problem::Impure(n.clone(), f));
                        }
                        if let Some(f) = r.unobserved {
                            return Some(Problem::Unobserved(e.span, f.unseen, Some(f.func)));
                        }
                    }
                    Some(FnRef::Native(f)) => {
                        let n = self.env.native_fns[f.0 as usize].name.as_str();
                        if n == "chance" && cx.in_fn {
                            return Some(Problem::Impure(
                                String::new(),
                                Finding {
                                    span: e.span,
                                    what: format!("draws at random each call (`{}`)", src(e.span)),
                                    func: String::new(),
                                },
                            ));
                        }
                        let unseen = fields::unseen_native(n);
                        // An action (`party.take`): impure in a function, unobservable in a
                        // value.
                        if unseen == Some(Unseen::Take) && cx.in_fn {
                            return Some(Problem::Impure(
                                String::new(),
                                Finding {
                                    span: e.span,
                                    what: format!("changes the inventories (`{}`)", src(e.span)),
                                    func: String::new(),
                                },
                            ));
                        }
                        // `party.size()` is followed for the players inside a place; of those
                        // `near` a place, the `near` is what can't be observed.
                        if unseen == Some(Unseen::PartySize) {
                            let base = match &callee.kind {
                                ExprKind::Member(base, _) => self.tables[file.0 as usize]
                                    .calls
                                    .get(&base.id)
                                    .and_then(|i| match i.target {
                                        FnRef::Native(g) => {
                                            Some(self.env.native_fns[g.0 as usize].name.as_str())
                                        }
                                        _ => None,
                                    }),
                                _ => None,
                            };
                            if !matches!(base, Some("Party.inside" | "Party.near")) {
                                return Some(Problem::Unobserved(e.span, Unseen::PartySize, None));
                            }
                        } else if let Some(u) = unseen {
                            return Some(Problem::Unobserved(e.span, u, None));
                        }
                    }
                    _ => {}
                }
                if let ExprKind::Member(base, _) = &callee.kind
                    && let Some(p) = self.read_problem(cx, base)
                {
                    return Some(p);
                }
                args.iter().find_map(|a| self.read_problem(cx, &a.value))
            }
            ExprKind::Binary(BinOp::Random, a, b) if cx.in_fn => {
                let _ = (a, b);
                Some(Problem::Impure(
                    String::new(),
                    Finding {
                        span: e.span,
                        what: format!("draws at random each call (`{}`)", src(e.span)),
                        func: String::new(),
                    },
                ))
            }
            ExprKind::Choice(_) if cx.in_fn => Some(Problem::Impure(
                String::new(),
                Finding {
                    span: e.span,
                    what: format!("draws at random each call (`{}`)", src(e.span)),
                    func: String::new(),
                },
            )),
            ExprKind::Paren(x) | ExprKind::Opt(x) | ExprKind::Unary(_, x) => {
                self.read_problem(cx, x)
            }
            ExprKind::Binary(_, a, b) => self
                .read_problem(cx, a)
                .or_else(|| self.read_problem(cx, b)),
            ExprKind::If(c, a, b) => self
                .read_problem(cx, c)
                .or_else(|| self.read_problem(cx, a))
                .or_else(|| self.read_problem(cx, b)),
            ExprKind::Range { lo, hi, .. } => self
                .read_problem(cx, lo)
                .or_else(|| self.read_problem(cx, hi)),
            ExprKind::List(xs) | ExprKind::Choice(xs) => {
                xs.iter().find_map(|x| self.read_problem(cx, x))
            }
            ExprKind::Str(s) => s.parts.iter().find_map(|p| match p {
                crate::syntax::ast::StrPart::Expr(x) => self.read_problem(cx, x),
                _ => None,
            }),
            _ => None,
        }
    }

    /// A `let` member's value, read where it is declared.
    fn let_problem(&self, cx: &mut ReadCx<'_>, c: CompId, n: &str) -> Option<Problem> {
        if !cx.lets.insert((c, n.to_string())) {
            return None;
        }
        let (file, members) = self.comp_members(c)?;
        let value = members.iter().find_map(|m| match m {
            Member::Let(l) if l.name.name == n => Some(&l.value),
            _ => None,
        })?;
        let outer = cx.file;
        let in_fn = cx.in_fn;
        cx.file = file;
        cx.in_fn = false;
        let p = self.read_problem(cx, value);
        cx.file = outer;
        cx.in_fn = in_fn;
        p
    }

    /// A value written directly in a place that follows the state: checked once every
    /// table is filled ([`Self::check_reactive_sources`]), if it reads runtime state.
    pub(super) fn watched_value(&mut self, sc: &super::expr::Scope, e: &'a Expr) {
        if self.runtime_read(sc, e).is_some() {
            self.reactive.push((sc.file, e));
        }
    }

    /// A reactive `{% if %}`'s condition in markup: watched where what it chooses is
    /// replaced or re-applied (blocks and entities, equipment, a container's contents). Among
    /// an entity's children it depends on each child (a drop is decided at the death), so it
    /// is left to the script compiler there.
    pub(super) fn follows_state(&mut self, sc: &super::expr::Scope, cond: &'a Expr) {
        if let Some((ctx, _)) = self.places.last()
            && *ctx != super::places::Ctx::Entity
            && ctx.content().is_watched()
        {
            self.watched_value(sc, cond);
        }
    }

    /// The values collected while checking that follow the state: each one's reads must be
    /// observable, and the functions it calls pure.
    pub(super) fn check_reactive_sources(&mut self) {
        let mut fn_reads = self.compute_fn_reads();
        let mut visiting = BTreeSet::new();
        let pending = std::mem::take(&mut self.reactive);
        let mut seen = BTreeSet::new();
        for (file, e) in pending {
            if !seen.insert((file, e.id)) {
                continue;
            }
            let mut cx = ReadCx {
                file,
                in_fn: false,
                memo: Some((&mut fn_reads, &mut visiting)),
                lets: BTreeSet::new(),
                ct: BTreeMap::new(),
            };
            let d = match self.read_problem(&mut cx, e) {
                Some(Problem::Unobserved(span, u, func)) => {
                    unobservable_read(span, u, func.as_deref())
                }
                Some(Problem::Impure(func, f)) => impure(e.span, &func, &f),
                None => continue,
            };
            self.error(d);
        }
        self.fn_reads = fn_reads;
    }
}

/// A built-in as written in a message: `party.say(...)`, `sound(...)`.
fn short(n: &str) -> String {
    match n.split_once('.') {
        Some((recv, m)) => format!("{}.{m}(...)", recv.to_lowercase()),
        None => format!("{n}(...)"),
    }
}

/// Reading a value: its file, whether it is in a function body (where randomness is
/// impure), the function findings so far, and the `let`s being read (against cycles).
struct ReadCx<'m> {
    file: FileId,
    in_fn: bool,
    memo: Option<(&'m mut FnMemo, &'m mut BTreeSet<FnKey>)>,
    lets: BTreeSet<(CompId, String)>,
    /// Which functions run when the map is compiled.
    ct: BTreeMap<(CompId, String), bool>,
}

/// A function body being walked.
struct FnWalk<'w> {
    file: FileId,
    func: &'w str,
    memo: &'w mut BTreeMap<(CompId, String), FnReads>,
    visiting: &'w mut BTreeSet<(CompId, String)>,
    out: &'w mut FnReads,
}

impl FnWalk<'_> {
    fn impure(&mut self, f: Finding) {
        if self.out.impure.is_none() {
            self.out.impure = Some(f);
        }
    }
}
