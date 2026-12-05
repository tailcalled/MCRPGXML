//! Statements, and how calls run beside each other.
//!
//! Calls **overlap** when a function is called while a call of it runs: because it waits, or
//! because it comes back to itself (recursion, or through a `when` or an `emit`). Its policy says
//! what happens (LANGUAGE.md §10):
//!
//! | | a function that can wait | one that never waits |
//! |---|---|---|
//! | `concurrent` (or none) | a call of its own | a call of its own |
//! | `exclusive` | ignored, its caller goes on | ignored, its caller goes on |
//! | `queued` | runs when the running one ends; its caller waits | runs when the running one ends, before that one's caller goes on; its own caller goes on at once |
//! | `restarting` | the running one is cancelled with everything it waits for, whoever waited for it goes on; a call cancelled while a piece of it runs stops there and then | the running one stops there and then, with everything it waits for, and the new one runs in its place |
//!
//! "Everything it waits for" are the calls it made; what it only *started* (`emit`, `fork`, a
//! `when`) isn't waited for and goes on.

use std::collections::BTreeMap;

use super::choose::Question;
use super::eval::Cx;
use super::{Body, Halt, Machine, Source, Unit, fit};
use crate::check::NameRef;
use crate::check::types::{CompId, FnRef, Ty};
use crate::expand::Path;
use crate::expand::value::{self, Target, Value};
use crate::syntax::ast::{self, AssignOp, BinOp, Expr, ExprKind, Policy, Speaker, Stmt, StmtKind};
use crate::syntax::source::Span;

/// A call about to be made: the values its params get, in order.
#[derive(Clone)]
pub(super) struct Start {
    pub unit: Unit,
    pub args: Vec<Value>,
    pub player: Option<usize>,
    /// The call that waits for it (a call, not a start).
    pub waiter: Option<u32>,
}

/// One call that hasn't ended.
pub(super) struct Call<'a> {
    pub unit: Unit,
    pub policy: Option<Policy>,
    ret: Option<Ty>,
    /// The player it runs as (the one who caused it, or who answered its last question).
    pub player: Option<usize>,
    /// The call waiting for this one.
    pub waiter: Option<u32>,
    pub locals: Vec<(String, Value)>,
    /// Where it is: the innermost block last.
    place: Vec<At<'a>>,
    /// A branch of a `parallel`: the locals below this belong to the function.
    branch: Option<usize>,
    /// How many calls it waits for.
    join: usize,
    /// When it goes on by itself.
    pub due: Option<u64>,
    /// `wait until`.
    until: Option<&'a Expr>,
    /// `choose`.
    pub question: Option<Question<'a>>,
    /// In a `queued` function's line.
    in_line: bool,
    /// A call of a function that never waits, stopped where it is.
    cancelled: bool,
    /// A call that can wait, cancelled while a piece of it runs: it stops there.
    doomed: bool,
    value: Option<Value>,
}

/// A place in the source a call has got to.
enum At<'a> {
    Block {
        stmts: &'a [Stmt],
        next: usize,
        /// How many locals there were before it.
        mark: usize,
    },
    While {
        cond: &'a Expr,
        body: &'a ast::Block,
    },
    For {
        var: &'a str,
        /// What is left, last first.
        left: Vec<Value>,
        body: &'a ast::Block,
    },
}

/// What a statement did to the call.
enum Flow {
    On,
    /// The call waits (for a time, a condition, an answer or other calls).
    Wait,
    End,
}

impl<'a> Machine<'a> {
    // --- can it wait? -------------------------------------------------------------------------

    /// Whether a function can wait: it has a `wait`, `wait until`, dialogue line or `choose`, or
    /// a call statement of one that can.
    pub(super) fn can_wait(&mut self, comp: CompId, body: &Body) -> bool {
        let key = (comp, body.clone());
        if let Some(w) = self.waits.get(&key) {
            return *w;
        }
        // Every function its call statements reach.
        let mut own: BTreeMap<(CompId, Body), bool> = BTreeMap::new();
        let mut calls = Vec::new();
        let mut todo = vec![key.clone()];
        while let Some(k) = todo.pop() {
            if own.contains_key(&k) {
                continue;
            }
            let mut found = (false, Vec::new());
            if let Some(s) = self.source_of(k.0, &k.1) {
                self.waits_in(&s.block.stmts, &mut found);
            }
            own.insert(k.clone(), found.0);
            for c in found.1 {
                calls.push((k.clone(), c.clone()));
                todo.push(c);
            }
        }
        loop {
            let before = own.values().filter(|w| **w).count();
            for (from, to) in &calls {
                if own[to] {
                    own.insert(from.clone(), true);
                }
            }
            if own.values().filter(|w| **w).count() == before {
                break;
            }
        }
        let w = own[&key];
        self.waits.extend(own);
        w
    }

    fn waits_in(&self, stmts: &[Stmt], out: &mut (bool, Vec<(CompId, Body)>)) {
        for s in stmts {
            match &s.kind {
                StmtKind::Wait(_)
                | StmtKind::WaitUntil(_)
                | StmtKind::Say { .. }
                | StmtKind::Choose(_) => out.0 = true,
                StmtKind::Parallel(b)
                | StmtKind::While { body: b, .. }
                | StmtKind::For { body: b, .. } => self.waits_in(&b.stmts, out),
                StmtKind::If {
                    branches,
                    else_body,
                } => {
                    for b in branches.iter().map(|(_, b)| b).chain(else_body) {
                        self.waits_in(&b.stmts, out);
                    }
                }
                StmtKind::Expr(e) => {
                    let info = self.ck.table(e.span.file).calls.get(&e.id);
                    if let Some(FnRef::User(c, n)) = info.map(|i| &i.target) {
                        out.1.push((*c, Body::Fn(n.clone())));
                    }
                }
                _ => {}
            }
        }
    }

    fn source(&self, unit: &Unit) -> Option<(CompId, Source<'a>)> {
        let comp = self.comp(&unit.inst)?;
        Some((comp, self.source_of(comp, &unit.body)?))
    }

    // --- starting calls -----------------------------------------------------------------------

    /// Makes a call, following its function's policy. A function that never waits has run when
    /// this returns; its result, if it has one.
    pub(super) fn start(&mut self, s: Start) -> Result<Option<Value>, Halt> {
        self.step()?;
        let Some((comp, src)) = self.source(&s.unit) else {
            let what = format!("no function {:?} in {}", s.unit.body, s.unit.inst);
            return Err(Halt::Unsupported(self.root.span, what));
        };
        if self.can_wait(comp, &s.unit.body) {
            self.start_waiting(s, src)?;
            return Ok(None);
        }
        let running: Vec<u32> = self
            .stack
            .iter()
            .copied()
            .filter(|id| {
                self.calls
                    .get(id)
                    .is_some_and(|c| c.unit == s.unit && !c.cancelled && !c.doomed)
            })
            .collect();
        if !running.is_empty() {
            match src.policy {
                Some(Policy::Exclusive) => return Ok(None),
                Some(Policy::Queued) => {
                    self.line.entry(s.unit.clone()).or_default().push_back(s);
                    return Ok(None);
                }
                Some(Policy::Restarting) => {
                    for id in running {
                        self.cancel_running(id);
                    }
                }
                Some(Policy::Concurrent) | None => {}
            }
        }
        let unit = s.unit.clone();
        let v = self.run_now(s, src)?;
        // Those that queued up meanwhile, oldest first.
        while let Some(next) = self.line.get_mut(&unit).and_then(|l| l.pop_front()) {
            if self.stack.iter().any(|id| {
                self.calls
                    .get(id)
                    .is_some_and(|c| c.unit == unit && !c.cancelled && !c.doomed)
            }) {
                // An outer call is still running: it is that one's line.
                self.line.entry(unit.clone()).or_default().push_front(next);
                break;
            }
            self.step()?;
            self.run_now(next, src)?;
        }
        Ok(v)
    }

    /// Runs a call of a function that never waits, to its end.
    fn run_now(&mut self, s: Start, src: Source<'a>) -> Result<Option<Value>, Halt> {
        if self.stack.len() >= self.limits.depth {
            return Err(Halt::Depth);
        }
        let id = self.new_call(s, src);
        self.stack.push(id);
        let r = self.run(id);
        self.stack.pop();
        let call = self.calls.remove(&id);
        match r {
            Err(Halt::Cancelled) if call.as_ref().is_some_and(|c| c.cancelled || c.doomed) => {
                Ok(None)
            }
            Err(h) => Err(h),
            Ok(_) => match call {
                Some(c) if c.value.is_none() && c.ret.is_some() && !c.cancelled && !c.doomed => {
                    self.unsupported(src.block.span, "a function that ends without its result")
                }
                c => Ok(c.and_then(|c| c.value)),
            },
        }
    }

    /// A call of a function that never waits stops where it is, with the calls it waits for.
    fn cancel_running(&mut self, id: u32) {
        let mut stopped = vec![id];
        for &inner in &self.stack {
            if let Some(c) = self.calls.get(&inner)
                && c.waiter.is_some_and(|w| stopped.contains(&w))
            {
                stopped.push(inner);
            }
        }
        for id in stopped {
            if let Some(c) = self.calls.get_mut(&id) {
                c.cancelled = true;
            }
        }
    }

    /// Stops evaluating if the call being run was cancelled by what it just did (a call that
    /// can wait stops at once too: docs/proposals/script-ir.md, "Rulings").
    fn still(&self, id: u32) -> Result<(), Halt> {
        match self.calls.get(&id) {
            Some(c) if c.cancelled || c.doomed => Err(Halt::Cancelled),
            _ => Ok(()),
        }
    }

    fn new_call(&mut self, s: Start, src: Source<'a>) -> u32 {
        self.made += 1;
        let mut args = s.args.into_iter();
        let locals = src
            .params
            .iter()
            .map(|p| {
                let v = args.next().unwrap_or(Value::None);
                let v = match self.type_of(&p.ty) {
                    Some(t) => fit(v, &t),
                    None => v,
                };
                (p.name.name.clone(), v)
            })
            .collect();
        let call = Call {
            policy: src.policy,
            ret: src.ret.and_then(|t| self.type_of(t)),
            player: s.player,
            waiter: s.waiter,
            locals,
            place: vec![At::Block {
                stmts: &src.block.stmts,
                next: 0,
                mark: 0,
            }],
            branch: None,
            join: 0,
            due: None,
            until: None,
            question: None,
            in_line: false,
            cancelled: false,
            doomed: false,
            value: None,
            unit: s.unit,
        };
        self.calls.insert(self.made, call);
        self.made
    }

    /// The calls of `unit` that haven't ended and aren't `parallel` branches.
    fn calls_of(&self, unit: &Unit) -> Vec<u32> {
        self.calls
            .iter()
            .filter(|(_, c)| c.unit == *unit && c.branch.is_none() && !c.doomed)
            .map(|(id, _)| *id)
            .collect()
    }

    /// A call of a function that can wait: it runs at once, up to its first wait (a `queued` one
    /// waits its turn instead).
    fn start_waiting(&mut self, s: Start, src: Source<'a>) -> Result<(), Halt> {
        let running = self.calls_of(&s.unit);
        let mut in_line = false;
        if !running.is_empty() {
            let locks = matches!(src.policy, Some(Policy::Exclusive | Policy::Queued));
            if locks && let Some(p) = self.present(s.player) {
                for id in &running {
                    self.ask_again(*id, p)?;
                }
            }
            match src.policy {
                Some(Policy::Exclusive) => {
                    self.joined(s.waiter);
                    return Ok(());
                }
                Some(Policy::Queued) => in_line = true,
                Some(Policy::Restarting) => {
                    for id in running {
                        let waiter = self.calls.get(&id).and_then(|c| c.waiter);
                        self.cancel(id);
                        self.joined(waiter);
                    }
                }
                Some(Policy::Concurrent) | None => {}
            }
        }
        let id = self.new_call(s, src);
        if in_line {
            self.calls.get_mut(&id).unwrap().in_line = true;
            return Ok(());
        }
        self.resume(id)
    }

    /// Ends a call that can wait, and the calls it waits for. One whose piece is running stops
    /// there and then.
    fn cancel(&mut self, id: u32) {
        let inner: Vec<u32> = self
            .calls
            .iter()
            .filter(|(_, c)| c.waiter == Some(id))
            .map(|(i, _)| *i)
            .collect();
        self.ready.remove(&id);
        let Some(c) = self.calls.get_mut(&id) else {
            return;
        };
        let (unit, locked) = (
            c.unit.clone(),
            c.policy == Some(Policy::Queued) && !c.in_line,
        );
        if self.stack.contains(&id) {
            c.doomed = true;
            c.waiter = None;
            c.policy = None;
        } else {
            self.calls.remove(&id);
        }
        for i in inner {
            self.cancel(i);
        }
        if locked {
            self.next_in_line(&unit);
        }
    }

    fn next_in_line(&mut self, unit: &Unit) {
        let next = self
            .calls_of(unit)
            .into_iter()
            .find(|id| self.calls[id].in_line);
        if let Some(id) = next {
            self.calls.get_mut(&id).unwrap().in_line = false;
            self.ready.insert(id);
        }
    }

    /// One of the calls `waiter` waits for has ended.
    fn joined(&mut self, waiter: Option<u32>) {
        let Some(w) = waiter else { return };
        if let Some(c) = self.calls.get_mut(&w) {
            c.join = c.join.saturating_sub(1);
            if c.join == 0 {
                self.ready.insert(w);
            }
        }
    }

    /// Runs the calls that can go on at once, the one started first each time.
    pub(super) fn drain(&mut self) -> Result<(), Halt> {
        while let Some(id) = self.ready.first().copied() {
            self.resume(id)?;
        }
        Ok(())
    }

    /// The next piece of a call that can wait.
    pub(super) fn resume(&mut self, id: u32) -> Result<(), Halt> {
        self.step()?;
        self.ready.remove(&id);
        self.stack.push(id);
        let r = self.piece(id);
        self.stack.pop();
        let ended = match r {
            // Cancelled while its piece ran: it stops here.
            Err(Halt::Cancelled) if self.calls.get(&id).is_none_or(|c| c.doomed) => true,
            r => r?,
        };
        let Some(c) = self.calls.get(&id) else {
            return Ok(());
        };
        if c.doomed {
            // A call it waited for may have let it go on meanwhile: it doesn't any more.
            self.calls.remove(&id);
            self.ready.remove(&id);
        } else if ended {
            let (unit, waiter, queued) =
                (c.unit.clone(), c.waiter, c.policy == Some(Policy::Queued));
            self.calls.remove(&id);
            self.joined(waiter);
            if queued {
                self.next_in_line(&unit);
            }
        }
        Ok(())
    }

    /// Whether the call has ended.
    fn piece(&mut self, id: u32) -> Result<bool, Halt> {
        let c = self.calls.get_mut(&id).unwrap();
        c.due = None;
        if let Some(cond) = c.until {
            if !self.holds(id, cond)? {
                self.calls.get_mut(&id).unwrap().due = Some(self.now + 1);
                return Ok(false);
            }
            self.calls.get_mut(&id).unwrap().until = None;
        }
        if self.calls[&id].question.is_some() {
            match self.answered(id)? {
                None => {
                    self.calls.get_mut(&id).unwrap().due = Some(self.now + 1);
                    return Ok(false);
                }
                Some(Some(body)) => self.enter(id, &body.stmts),
                Some(None) => {}
            }
        }
        self.run(id)
    }

    /// Runs a call until it ends (`true`) or waits.
    fn run(&mut self, id: u32) -> Result<bool, Halt> {
        loop {
            let c = self.calls.get_mut(&id).unwrap();
            let Some(at) = c.place.last_mut() else {
                return Ok(true);
            };
            let stmt = match at {
                At::Block { stmts, next, mark } => {
                    let stmts: &'a [Stmt] = stmts;
                    if let Some(s) = stmts.get(*next) {
                        *next += 1;
                        s
                    } else {
                        c.locals.truncate(*mark);
                        c.place.pop();
                        continue;
                    }
                }
                At::While { cond, body } => {
                    let (cond, body): (&'a Expr, &'a ast::Block) = (cond, body);
                    self.step()?;
                    if self.holds(id, cond)? {
                        self.enter(id, &body.stmts);
                    } else {
                        self.calls.get_mut(&id).unwrap().place.pop();
                    }
                    continue;
                }
                At::For { var, left, body } => {
                    let (var, body): (&'a str, &'a ast::Block) = (var, body);
                    match left.pop() {
                        Some(v) => {
                            self.enter(id, &body.stmts);
                            let c = self.calls.get_mut(&id).unwrap();
                            c.locals.push((var.to_string(), v));
                        }
                        None => {
                            c.place.pop();
                        }
                    }
                    self.step()?;
                    continue;
                }
            };
            self.step()?;
            match self.stmt(id, stmt)? {
                Flow::On => {}
                Flow::Wait => return Ok(false),
                Flow::End => return Ok(true),
            }
            self.still(id)?;
        }
    }

    fn enter(&mut self, id: u32, stmts: &'a [Stmt]) {
        let c = self.calls.get_mut(&id).unwrap();
        let mark = c.locals.len();
        c.place.push(At::Block {
            stmts,
            next: 0,
            mark,
        });
    }

    fn cx(&self, id: u32) -> Cx {
        Cx {
            inst: self.calls[&id].unit.inst.clone(),
            call: Some(id),
        }
    }

    fn value(&mut self, id: u32, e: &'a Expr) -> Result<Value, Halt> {
        let cx = self.cx(id);
        let v = self.eval(&cx, e)?;
        Ok(v)
    }

    pub(super) fn holds(&mut self, id: u32, e: &'a Expr) -> Result<bool, Halt> {
        Ok(self.value(id, e)? == Value::Bool(true))
    }

    // --- statements ---------------------------------------------------------------------------

    fn stmt(&mut self, id: u32, s: &'a Stmt) -> Result<Flow, Halt> {
        match &s.kind {
            StmtKind::Let { name, ty, value } => {
                let mut v = self.value(id, value)?;
                if let Some(t) = ty.as_ref().and_then(|t| self.type_of(t)) {
                    v = fit(v, &t);
                }
                let c = self.calls.get_mut(&id).unwrap();
                c.locals.push((name.name.clone(), v));
            }
            StmtKind::Assign { target, op, value } => self.assign(id, target, *op, value)?,
            StmtKind::If {
                branches,
                else_body,
            } => {
                for (c, b) in branches {
                    if self.holds(id, c)? {
                        self.enter(id, &b.stmts);
                        return Ok(Flow::On);
                    }
                }
                if let Some(b) = else_body {
                    self.enter(id, &b.stmts);
                }
            }
            StmtKind::While { cond, body } => {
                let c = self.calls.get_mut(&id).unwrap();
                c.place.push(At::While { cond, body });
            }
            StmtKind::For {
                var, iter, body, ..
            } => {
                let mut left = match self.value(id, iter)? {
                    Value::Range { lo, hi, inclusive } => {
                        let end = i64::from(hi) + i64::from(inclusive);
                        let n = (end - i64::from(lo)).max(0);
                        if n > self.limits.steps as i64 {
                            return Err(Halt::Steps);
                        }
                        (0..n as i32).map(|i| Value::Int(lo + i)).collect()
                    }
                    Value::List(xs) => xs,
                    _ => return self.unsupported(iter.span, "a loop over this"),
                };
                left.reverse();
                let c = self.calls.get_mut(&id).unwrap();
                c.place.push(At::For {
                    var: &var.name,
                    left,
                    body,
                });
            }
            StmtKind::Return(v) => {
                if self.calls[&id].branch.is_some() {
                    return self.unsupported(s.span, "`return` inside `parallel`");
                }
                let mut v = match v {
                    Some(e) => Some(self.value(id, e)?),
                    None => None,
                };
                let c = self.calls.get_mut(&id).unwrap();
                if let (Some(x), Some(t)) = (v.take(), &c.ret) {
                    v = Some(fit(x, t));
                }
                c.value = v;
                return Ok(Flow::End);
            }
            StmtKind::Wait(d) => match self.value(id, d)? {
                Value::Duration(t) if t <= 0 => {}
                Value::Duration(t) => return Ok(self.sleep(id, t as u64)),
                _ => return self.unsupported(d.span, "this duration"),
            },
            StmtKind::WaitUntil(cond) => {
                if !self.holds(id, cond)? {
                    self.calls.get_mut(&id).unwrap().until = Some(cond);
                    return Ok(self.sleep(id, 1));
                }
            }
            StmtKind::Fork(e) => {
                let ExprKind::Call(callee, args) = &e.kind else {
                    return self.unsupported(e.span, "`fork` of this");
                };
                let cx = self.cx(id);
                if let Some(start) = self.user_call(&cx, e, callee, args)? {
                    self.start(Start {
                        waiter: None,
                        ..start
                    })?;
                }
            }
            StmtKind::Emit { event, args } => {
                let mut vals = Vec::new();
                for a in args.iter().flatten() {
                    vals.push(self.value(id, &a.value)?);
                }
                let (inst, player) = (self.calls[&id].unit.inst.clone(), self.player(id));
                for (unit, args) in self.receivers(&inst, &event.name, &vals)? {
                    self.start(Start {
                        unit,
                        args,
                        player,
                        waiter: None,
                    })?;
                }
            }
            StmtKind::Expr(e) => return self.call_stmt(id, e),
            StmtKind::Parallel(b) => {
                let unit = self.calls[&id].unit.clone();
                let waits = match self.comp(&unit.inst) {
                    Some(c) => self.can_wait(c, &unit.body),
                    None => true,
                };
                if !waits {
                    // Nothing in it waits: one after the other.
                    self.enter(id, &b.stmts);
                } else if self.calls[&id].doomed {
                    return Ok(Flow::End);
                } else if !b.stmts.is_empty() {
                    self.branches(id, &b.stmts);
                    return Ok(Flow::Wait);
                }
            }
            StmtKind::Say { speaker, line } => {
                let name = match speaker {
                    Speaker::Name(n) => n.as_plain().unwrap_or_default(),
                    Speaker::Ref(r) | Speaker::Id(r) => {
                        return self.unsupported(r.span, "a speaker that is an element");
                    }
                };
                let cx = self.cx(id);
                let text = self.eval(&cx, line)?.to_text();
                self.chat_all(&format!("{name}: {text}"));
                return Ok(self.sleep(id, reading_time(line)));
            }
            StmtKind::Choose(options) => {
                if self.ask(id, options)? {
                    return Ok(self.sleep(id, 1));
                }
            }
            StmtKind::Cutscene(_) | StmtKind::Error => {
                return self.unsupported(s.span, "this statement");
            }
        }
        Ok(Flow::On)
    }

    fn sleep(&mut self, id: u32, ticks: u64) -> Flow {
        self.calls.get_mut(&id).unwrap().due = Some(self.now + ticks);
        Flow::Wait
    }

    /// The player a call runs as, while they are in the game.
    pub(super) fn player(&self, id: u32) -> Option<usize> {
        self.present(self.calls.get(&id).and_then(|c| c.player))
    }

    pub(super) fn unsupported<T>(&self, at: Span, what: &str) -> Result<T, Halt> {
        let src = self.text_of(at).lines().next().unwrap_or("");
        Err(Halt::Unsupported(at, format!("{what}: `{src}`")))
    }

    /// The branches of a `parallel`: a call each, with a copy of the locals.
    fn branches(&mut self, id: u32, stmts: &'a [Stmt]) {
        for s in stmts {
            let c = &self.calls[&id];
            let mark = c.locals.len();
            let branch = Call {
                unit: c.unit.clone(),
                policy: None,
                ret: None,
                player: c.player,
                waiter: Some(id),
                locals: c.locals.clone(),
                place: vec![At::Block {
                    stmts: std::slice::from_ref(s),
                    next: 0,
                    mark,
                }],
                branch: Some(mark),
                join: 0,
                due: None,
                until: None,
                question: None,
                in_line: false,
                cancelled: false,
                doomed: false,
                value: None,
            };
            self.made += 1;
            self.calls.insert(self.made, branch);
            self.ready.insert(self.made);
        }
        self.calls.get_mut(&id).unwrap().join = stmts.len();
    }

    fn call_stmt(&mut self, id: u32, e: &'a Expr) -> Result<Flow, Halt> {
        let cx = self.cx(id);
        let info = self.ck.table(e.span.file).calls.get(&e.id);
        if let ExprKind::Call(callee, args) = &e.kind
            && let Some(FnRef::User(comp, name)) = info.map(|i| &i.target)
        {
            let waits = self.can_wait(*comp, &Body::Fn(name.clone()));
            if let Some(start) = self.user_call(&cx, e, callee, args)? {
                if waits {
                    if self.calls[&id].doomed {
                        return Ok(Flow::End);
                    }
                    self.calls.get_mut(&id).unwrap().join = 1;
                    self.start(start)?;
                    return Ok(Flow::Wait);
                }
                self.start(start)?;
            }
            return Ok(Flow::On);
        }
        self.eval(&cx, e)?;
        Ok(Flow::On)
    }

    /// A call of a user function, its arguments computed in the order they are written; `None`
    /// if it doesn't run (an `x?` that is none).
    pub(super) fn user_call(
        &mut self,
        cx: &Cx,
        e: &'a Expr,
        callee: &'a Expr,
        args: &'a [ast::Arg],
    ) -> Result<Option<Start>, Halt> {
        let ck = self.ck;
        let Some(info) = ck.table(e.span.file).calls.get(&e.id) else {
            return self.unsupported(e.span, "this call");
        };
        let FnRef::User(comp, name) = &info.target else {
            return self.unsupported(e.span, "this call");
        };
        let inst = match &callee.kind {
            ExprKind::Name(_) => cx.inst.clone(),
            ExprKind::Member(base, _) => match self.eval(cx, base)? {
                Value::None => return Ok(None),
                v => match self.element(&v) {
                    Some(p) => p,
                    None => return self.unsupported(callee.span, "a call on this"),
                },
            },
            _ => return self.unsupported(callee.span, "this call"),
        };
        let body = Body::Fn(name.clone());
        let Some(src) = self.source_of(*comp, &body) else {
            return self.unsupported(callee.span, "this call");
        };
        let mut vals: Vec<Option<Value>> = vec![None; src.params.len()];
        for (a, &i) in args.iter().zip(&info.args) {
            let v = match &a.value.kind {
                ExprKind::Opt(x) => match self.eval(cx, x)? {
                    Value::None => return Ok(None),
                    v => v,
                },
                _ => self.eval(cx, &a.value)?,
            };
            vals[i] = Some(v);
        }
        let mut out = Vec::new();
        for (p, v) in src.params.iter().zip(vals) {
            out.push(match (v, &p.default) {
                (Some(v), _) => v,
                // A default is computed in the component the function belongs to.
                (None, Some(d)) => self.eval(
                    &Cx {
                        inst: inst.clone(),
                        call: None,
                    },
                    d,
                )?,
                (None, None) => Value::None,
            });
        }
        Ok(Some(Start {
            unit: Unit { inst, body },
            args: out,
            player: cx.call.and_then(|c| self.player(c)),
            waiter: cx.call,
        }))
    }

    /// Stops the evaluation that made a call if the call it is in was cancelled meanwhile.
    pub(super) fn after_call(&self, cx: &Cx) -> Result<(), Halt> {
        cx.call.map_or(Ok(()), |id| self.still(id))
    }

    // --- assignments and what watches them ----------------------------------------------------

    fn assign(
        &mut self,
        id: u32,
        target: &'a Expr,
        op: AssignOp,
        value: &'a Expr,
    ) -> Result<(), Halt> {
        let ck = self.ck;
        let ExprKind::Name(n) = &target.kind else {
            return self.unsupported(target.span, "assigning to this");
        };
        let before = match op {
            AssignOp::Set => None,
            _ => Some(self.value(id, target)?),
        };
        let mut v = self.value(id, value)?;
        if let Some(b) = before {
            let op = if op == AssignOp::Add {
                BinOp::Add
            } else {
                BinOp::Sub
            };
            v = value::binary(op, &b, &v).map_err(|m| Halt::Unsupported(value.span, m))?;
        }
        let ty = ck.table(target.span.file).expr_types.get(&target.id);
        if let Some(t) = ty {
            v = fit(v, t);
        }
        match ck.table(target.span.file).names.get(&target.id) {
            Some(NameRef::Local) => {
                let c = self.calls.get_mut(&id).unwrap();
                let Some(i) = c.locals.iter().rposition(|(x, _)| *x == n.name) else {
                    return self.unsupported(target.span, "assigning to this");
                };
                if c.branch.is_some_and(|m| i < m) {
                    return self.unsupported(
                        target.span,
                        "changing a local of the function inside `parallel`",
                    );
                }
                c.locals[i].1 = v;
                Ok(())
            }
            Some(NameRef::State(_, s)) => {
                let inst = self.calls[&id].unit.inst.clone();
                let by = self.player(id);
                self.set_state((inst, s.clone()), v, by)
            }
            _ => self.unsupported(target.span, "assigning to this"),
        }
    }

    /// Changes a state, then checks the `when`s that read it, one after the other.
    fn set_state(&mut self, key: (Path, String), v: Value, by: Option<usize>) -> Result<(), Halt> {
        let watched: Vec<usize> = (0..self.watches.len())
            .filter(|i| self.watches[*i].reads.contains(&key))
            .collect();
        self.states.insert(key, v);
        for i in watched {
            self.check(i, by)?;
        }
        Ok(())
    }

    /// The value of `when` block `i`, now.
    pub(super) fn watched(&mut self, i: usize) -> Result<Value, Halt> {
        let w = &self.watches[i];
        let (inst, cond, changes) = (w.unit.inst.clone(), &w.decl.cond, w.decl.changes.is_some());
        let v = self.eval(&Cx { inst, call: None }, cond)?;
        Ok(match v {
            Value::None if !changes => Value::Bool(false),
            v => v,
        })
    }

    /// Computes the value of `when` block `i` again, and starts the block if it turned true (or
    /// changed). The new value is remembered before the block starts.
    pub(super) fn check(&mut self, i: usize, by: Option<usize>) -> Result<(), Halt> {
        self.step()?;
        let v = self.watched(i)?;
        let w = &mut self.watches[i];
        let runs = v != w.last && (w.decl.changes.is_some() || v == Value::Bool(true));
        w.last = v;
        if runs {
            let unit = w.unit.clone();
            self.start(Start {
                unit,
                args: Vec::new(),
                player: by,
                waiter: None,
            })?;
        }
        Ok(())
    }

    // --- events -------------------------------------------------------------------------------

    /// `on start` of every instance, as the server.
    pub(super) fn start_event(&mut self) -> Result<(), Halt> {
        for n in self.root.walk() {
            for unit in self.handlers(&n.path, "start") {
                self.start(Start {
                    unit,
                    args: Vec::new(),
                    player: None,
                    waiter: None,
                })?;
            }
        }
        Ok(())
    }

    /// The `on event` members of the instance at `p`.
    fn handlers(&self, p: &Path, event: &str) -> Vec<Unit> {
        let Some(members) = self.comp(p).and_then(|c| self.ck.members(c)) else {
            return Vec::new();
        };
        let n = members
            .iter()
            .filter(|m| matches!(m, ast::Member::On(o) if o.event.name == event))
            .count();
        (0..n)
            .map(|i| Unit {
                inst: p.clone(),
                body: Body::On(event.into(), i),
            })
            .collect()
    }

    /// Who hears `emit event(vals)` from the instance `from`, and with what: the event arrives
    /// where the instance was placed and goes outward through the markup of the component that
    /// placed it (`on:event={f}`), then to that component's `on event`; with `bubble event;` it
    /// goes on from that component's own place.
    fn receivers(
        &self,
        from: &Path,
        event: &str,
        vals: &[Value],
    ) -> Result<Vec<(Unit, Vec<Value>)>, Halt> {
        let mut out = Vec::new();
        let mut at = from.clone();
        while let Some(n) = self.nodes.get(&at) {
            let owner = n.owner.clone();
            if owner == at {
                break;
            }
            let mut units = Vec::new();
            let mut cur = Some(&at);
            while let Some(p) = cur.filter(|p| **p != owner) {
                if let Some(n) = self.nodes.get(p).filter(|n| n.owner == owner) {
                    units.extend(
                        n.handlers
                            .iter()
                            .filter(|b| b.event == event)
                            .map(|b| Unit {
                                inst: b.owner.clone(),
                                body: Body::Fn(b.func.clone()),
                            }),
                    );
                }
                cur = self.parent.get(p);
            }
            units.extend(self.handlers(&owner, event));
            for u in units {
                let args = self.handler_args(&u, &at, vals);
                out.push((u, args));
            }
            let bubbles = self
                .comp(&owner)
                .is_some_and(|c| self.ck.env.comp(c).bubbles.iter().any(|(e, _)| e == event));
            if !bubbles {
                break;
            }
            at = owner;
        }
        Ok(out)
    }

    /// What a handler gets: the element the event comes from, if its first param takes an
    /// element, then the event's values in order.
    fn handler_args(&self, u: &Unit, at: &Path, vals: &[Value]) -> Vec<Value> {
        let first = self
            .source(u)
            .and_then(|(_, s)| s.params.first())
            .and_then(|p| self.type_of(&p.ty));
        let elem = matches!(first, Some(Ty::Elem(_)));
        elem.then(|| Value::Ref(Target::Placed(at.to_string())))
            .into_iter()
            .chain(vals.iter().cloned())
            .collect()
    }
}

/// How long a spoken line stays: half a second and 4/5 of a tick per character, at most eight
/// seconds (docs/SCRIPT.md); a value in it counts as three characters.
fn reading_time(line: &Expr) -> u64 {
    let chars: usize = match &line.kind {
        ExprKind::Str(s) => s
            .parts
            .iter()
            .map(|p| match p {
                ast::StrPart::Lit(t, _) => t.chars().count(),
                ast::StrPart::Expr(_) => 3,
            })
            .sum(),
        _ => 3,
    };
    (10 + chars as u64 * 4 / 5).min(160)
}
