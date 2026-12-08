//! Random programs. They are small (the caps are below) and weighted towards combinations: calls
//! with effects inside every operator, names that shadow each other, assignments to what a `when`
//! watches, functions that come back to themselves, values that live across waits, calls that
//! overlap.
//!
//! Every program ends: a function that can come back to itself (through calls, `fork`, a `when` or
//! an `emit`) starts by taking one unit of `fuel` and leaves when there is none.
//!
//! A few aren't programs: the checker rejects `x != none` where an `if` has settled that already.
//!
//! Left out: `choose` (hand-written tests), `static` members, entities, items, the `box`.

use std::collections::{BTreeMap, BTreeSet};

use super::program::*;
use crate::rng::Rng;

/// Most statements in one function, `when` or handler, the ones in blocks included.
const STATEMENTS: i32 = 10;
/// How deep blocks and expressions nest.
const DEPTH: usize = 3;

const POLICIES: [&str; 4] = ["concurrent", "exclusive", "queued", "restarting"];

/// A function that can be called.
#[derive(Clone)]
struct Sig {
    name: String,
    params: Vec<(String, Ty)>,
    ret: Option<Ty>,
    waits: bool,
    /// Only reads (may stand in a `when` value).
    pure: bool,
}

struct Gen {
    r: Rng,
    /// What can be named here, the innermost last: whether it can be assigned.
    scope: Vec<(String, Ty, bool)>,
    sigs: Vec<Sig>,
    /// The function being written: may it wait; what it returns.
    waits: bool,
    ret: Option<Ty>,
    left: i32,
    /// In `parallel`: locals below this can't be assigned.
    branch: Option<usize>,
    emits: bool,
    /// Nothing with an effect (a `when` value).
    quiet: bool,
    loops: usize,
}

/// Program number `n` of the stream `seed`.
pub fn program(seed: u64, n: u64) -> Program {
    let mut g = Gen {
        r: Rng::new(seed).fork(&format!("program {n}")),
        scope: Vec::new(),
        sigs: Vec::new(),
        waits: false,
        ret: None,
        left: 0,
        branch: None,
        emits: false,
        quiet: false,
        loops: 0,
    };
    g.program()
}

impl Gen {
    fn one_in(&mut self, n: u64) -> bool {
        self.r.below(n) == 0
    }

    fn of<T: Clone>(&mut self, xs: &[T]) -> T {
        self.r.pick(xs).unwrap().clone()
    }

    fn ty(&mut self) -> Ty {
        let b = self.of(&[
            Base::Int,
            Base::Int,
            Base::Int,
            Base::Bool,
            Base::Real,
            Base::Mood,
        ]);
        Ty::of(b)
    }

    // --- the program --------------------------------------------------------------------------

    fn program(&mut self) -> Program {
        let mut p = Program {
            ticks: TICKS,
            ..Program::default()
        };
        // Whether anything in it waits at all.
        let waits = !self.one_in(3);
        if self.one_in(4) {
            let w = waits && self.one_in(2);
            let mut c = self.comp(w, true);
            // It does emit.
            let f = c.codes.iter_mut().find(|c| c.name() == Some("f")).unwrap();
            let k = self.literal(Ty::INT);
            f.body.insert(0, Stmt::Emit(vec![k]));
            guard(&mut c, &BTreeSet::new());
            p.inner = Some(c);
        }
        // From outside: the inner component's functions and states through its ref.
        let mut outer = Vec::new();
        if let Some(c) = &p.inner {
            for s in std::mem::take(&mut self.sigs) {
                outer.push(Sig {
                    name: format!("c.{}", s.name),
                    ..s
                });
            }
            self.scope = c
                .states
                .iter()
                .map(|(n, t, _)| (format!("c.{n}"), *t, false))
                .collect();
        } else {
            self.scope.clear();
        }
        self.sigs = outer;
        let inner = p.inner.is_some();
        p.main = self.comp(waits, false);
        if inner {
            // Who hears `ping`: a bound function that takes a number, a handler, or both.
            let takes_int = |c: &&Code| {
                c.params.len() == 1
                    && c.params[0].1 == Ty::INT
                    && c.name().is_some_and(|n| n != "mark")
            };
            let f = p.main.codes.iter().find(takes_int);
            p.bound = f.and_then(|c| c.name()).map(String::from);
            if p.bound.is_none() || self.one_in(2) {
                let w = waits && self.one_in(3);
                let on = self.code(Head::On, vec![("n".into(), Ty::INT)], w);
                p.main.codes.push(on);
            }
        }
        let mut from_inner = BTreeSet::new();
        if inner {
            from_inner.insert("on ping".to_string());
            from_inner.extend(p.bound.clone());
        }
        guard(&mut p.main, &from_inner);
        // The inner component's code can come back to itself through `main` (it emits, or sets what a `when` there
        // watches, and `main` calls it again). It needs no policy for that (none is `concurrent`), but some get one
        // that can't wait for a call of itself, so that `restarting` is tried there too.
        if let Some(c) = &mut p.inner {
            for code in c.codes.iter_mut().filter(|c| c.policy.is_none()) {
                let ret = matches!(&code.head, Head::Fn { ret: Some(_), .. });
                code.policy = match self.r.below(3) {
                    0 => None,
                    1 => Some("concurrent"),
                    _ if ret => Some("concurrent"),
                    _ => Some("restarting"),
                };
            }
        }
        self.runs(&mut p);
        p
    }

    /// One component: its states, `mark`, some functions and `when`s, and `go` if it is the main
    /// one. The scope and functions it starts from are what is there already.
    fn comp(&mut self, waits: bool, inner: bool) -> Comp {
        let mut c = Comp::default();
        c.states.push(("t".into(), Ty::INT, Ty::INT.zero()));
        let fuel = self.r.range_i32(3, 7);
        c.states
            .push(("fuel".into(), Ty::INT, Expr::Lit(fuel.to_string(), Ty::INT)));
        let names = ["p", "q", "w"];
        for n in names.iter().take(self.r.range_i32(1, 3) as usize) {
            let t = self.ty();
            let v = self.literal(t);
            c.states.push((n.to_string(), t, v));
        }
        for (n, t, _) in &c.states {
            let own = !matches!(n.as_str(), "t" | "fuel");
            self.scope.push((n.clone(), *t, own));
        }
        self.emits = inner;
        c.codes.push(mark());
        self.sigs.push(Sig {
            name: "mark".into(),
            params: vec![("k".into(), Ty::INT)],
            ret: Some(Ty::INT),
            waits: false,
            pure: false,
        });
        // A function that only reads, for `when` values and everything else.
        if self.one_in(2) {
            let t = self.ty();
            let params = vec![("k".to_string(), Ty::INT)];
            self.quiet = true;
            self.scope.push(("k".into(), Ty::INT, false));
            let e = self.expr(t, 2);
            self.scope.pop();
            self.quiet = false;
            c.codes.push(Code {
                head: Head::Fn {
                    name: "calc".into(),
                    ret: Some(t),
                },
                policy: None,
                params: params.clone(),
                body: vec![Stmt::Return(Some(e))],
            });
            self.sigs.push(Sig {
                name: "calc".into(),
                params,
                ret: Some(t),
                waits: false,
                pure: true,
            });
        }
        // The signatures first, so functions can call each other and themselves.
        let mut todo = Vec::new();
        let count = self.r.range_i32(1, if inner { 2 } else { 3 }) as usize;
        for name in ["f", "g", "h"].iter().take(count) {
            let waits = waits && self.one_in(2);
            let mut params = Vec::new();
            for n in ["a", "b"].iter().take(self.r.range_i32(0, 2) as usize) {
                let t = self.ty();
                let t = if self.one_in(5) { t.optional() } else { t };
                params.push((n.to_string(), t));
            }
            let ret = (!waits && !self.one_in(3)).then(|| self.ty());
            let s = Sig {
                name: name.to_string(),
                params,
                ret,
                waits,
                pure: false,
            };
            self.sigs.push(s.clone());
            todo.push(s);
        }
        for s in todo {
            let head = Head::Fn {
                name: s.name.clone(),
                ret: s.ret,
            };
            let code = self.code(head, s.params.clone(), s.waits);
            c.codes.push(code);
        }
        for _ in 0..self.r.below(3) {
            let changes = self.one_in(2);
            let t = match changes {
                true => self.ty(),
                false => Ty::BOOL,
            };
            self.quiet = true;
            let mut value = self.expr(t, 2);
            self.quiet = false;
            // It has to read something that changes.
            if !reads_state(&value, &c) {
                let states: Vec<_> = c.states[2..].to_vec();
                let (n, t, _) = self.of(&states);
                let x = Expr::Name(n, t);
                value = match changes {
                    true => x,
                    false => {
                        let other = self.literal(t);
                        Expr::Bin("!=", Box::new(x), Box::new(other), Ty::BOOL)
                    }
                };
            }
            let w = waits && self.one_in(3);
            let code = self.code(Head::When { value, changes }, Vec::new(), w);
            c.codes.push(code);
        }
        if !inner {
            let head = Head::Fn {
                name: "go".into(),
                ret: None,
            };
            // Started from outside, what a function starts begins at once only if it waits itself.
            let code = self.code(head, Vec::new(), waits);
            c.codes.push(code);
        }
        c
    }

    fn code(&mut self, head: Head, params: Vec<(String, Ty)>, waits: bool) -> Code {
        let mark = self.scope.len();
        for (n, t) in &params {
            self.scope.push((n.clone(), *t, false));
        }
        self.waits = waits;
        self.ret = match &head {
            Head::Fn { ret, .. } => *ret,
            _ => None,
        };
        let go = matches!(&head, Head::Fn { name, .. } if name == "go");
        self.left = if go {
            STATEMENTS
        } else {
            self.r.range_i32(2, STATEMENTS / 2)
        };
        let mut body = self.block(0);
        if waits && !waits_itself(&body) {
            let at = self.r.below(body.len() as u64 + 1) as usize;
            let end = matches!(body.last(), Some(Stmt::Return(_)));
            let at = at.min(body.len() - usize::from(end));
            let n = self.r.range_i32(1, 4) as u32;
            body.insert(at, Stmt::Wait(n));
        }
        if let Some(t) = self.ret
            && !matches!(body.last(), Some(Stmt::Return(_)))
        {
            let e = self.expr(t, 2);
            body.push(Stmt::Return(Some(e)));
        }
        self.scope.truncate(mark);
        let policy = waits.then(|| self.of(&POLICIES));
        Code {
            head,
            policy,
            params,
            body,
        }
    }

    /// Who calls `go` (and perhaps `f`), when; perhaps somebody leaves.
    fn runs(&mut self, p: &mut Program) {
        let mut tick = 0;
        for i in 0..self.r.range_i32(1, 3) {
            let who = self.of(&[Some(0), Some(1), None]);
            let no_params = |c: &&Code| c.params.is_empty() && c.name().is_some_and(|n| n != "go");
            let other = p.main.codes.iter().find(no_params).and_then(|c| c.name());
            let what = match other {
                Some(f) if i > 0 && self.one_in(3) => {
                    // As for `go`: only one that waits, if anything does.
                    let any = p
                        .comps()
                        .flat_map(|c| &c.codes)
                        .any(|c| waits_itself(&c.body));
                    let f_waits = p
                        .main
                        .codes
                        .iter()
                        .any(|c| c.name() == Some(f) && waits_itself(&c.body));
                    if any && !f_waits { "go" } else { f }
                }
                _ => "go",
            };
            p.runs.push(Run {
                tick,
                who,
                what: Act::Call(what.into()),
            });
            tick += self.r.below(4);
        }
        if self.one_in(6) {
            let who = Some(self.r.below(2) as usize);
            p.runs.push(Run {
                tick: tick + self.r.below(3),
                who,
                what: Act::Leave,
            });
        }
    }

    // --- statements ---------------------------------------------------------------------------

    fn block(&mut self, depth: usize) -> Vec<Stmt> {
        let mark = self.scope.len();
        let mut out = Vec::new();
        let most = if depth == 0 { STATEMENTS } else { 3 };
        for _ in 0..self.r.range_i32(1, most) {
            if self.left <= 0 {
                break;
            }
            self.left -= 1;
            let s = self.stmt(depth);
            let ends = matches!(s, Stmt::Return(_));
            out.push(s);
            if ends {
                break;
            }
        }
        // (A function's own block goes on after this: `code`.)
        if depth > 0 {
            self.scope.truncate(mark);
        }
        if out.is_empty() {
            out.push(self.mark_stmt());
        }
        out
    }

    fn mark_stmt(&mut self) -> Stmt {
        let k = self.r.range_i32(1, 9);
        Stmt::Call(Call {
            f: "mark".into(),
            args: vec![(None, Expr::Lit(k.to_string(), Ty::INT))],
        })
    }

    fn stmt(&mut self, depth: usize) -> Stmt {
        let waits = self.waits && self.branch.is_none();
        for _ in 0..8 {
            let k = self.r.below(24);
            match k {
                0..=3 => {
                    let t = self.ty();
                    let written = self.one_in(2);
                    let t = if written && self.one_in(3) {
                        t.optional()
                    } else {
                        t
                    };
                    let e = self.expr(t, DEPTH);
                    // Few names, so they shadow each other (and params and states).
                    let n = self.of(&["a", "b", "x", "p"]).to_string();
                    self.scope.push((n.clone(), t, true));
                    return Stmt::Let(n, t, written, e);
                }
                4..=9 => {
                    if let Some(s) = self.assign() {
                        return s;
                    }
                }
                10..=12 if depth < DEPTH => {
                    let mut bs = Vec::new();
                    for _ in 0..self.r.range_i32(1, 2) {
                        let c = self.expr(Ty::BOOL, DEPTH);
                        bs.push((c, self.block(depth + 1)));
                    }
                    let other = match self.one_in(2) {
                        true => self.block(depth + 1),
                        false => Vec::new(),
                    };
                    return Stmt::If(bs, other);
                }
                13 if depth < DEPTH => {
                    let lo = self.small();
                    let hi = self.small();
                    let v = self.of(&["i", "a"]).to_string();
                    self.scope.push((v.clone(), Ty::INT, false));
                    let body = self.block(depth + 1);
                    self.scope.pop();
                    return Stmt::For(v, lo, hi, body);
                }
                14 if depth < DEPTH => {
                    self.loops += 1;
                    let v = format!("n{}", self.loops);
                    let turns = self.r.range_i32(1, 4);
                    // (Its counter stays in scope but is never assigned elsewhere.)
                    self.scope.push((v.clone(), Ty::INT, false));
                    let c = self.expr(Ty::BOOL, 2);
                    let body = self.block(depth + 1);
                    return Stmt::While(v, turns, c, body);
                }
                15 if depth > 0 && self.branch.is_none() => {
                    let e = self.ret.map(|t| self.expr(t, 2));
                    return Stmt::Return(e);
                }
                16 | 17 => {
                    // A function that waits, if it may be waited for; else any other.
                    let w = waits && self.one_in(2);
                    if let Some(c) = self.call(None, w, DEPTH) {
                        return Stmt::Call(c);
                    }
                }
                18 => {
                    let w = self.waits_anywhere() && !self.one_in(3);
                    if let Some(c) = self.call(None, w, 2) {
                        return Stmt::Fork(c);
                    }
                }
                19 if self.emits => return Stmt::Emit(vec![self.expr(Ty::INT, 2)]),
                20 => {
                    let mut xs = Vec::new();
                    for _ in 0..self.r.range_i32(1, 2) {
                        let t = self.ty();
                        xs.push(self.expr(t, 1));
                    }
                    return Stmt::Say(self.one_in(2), xs);
                }
                21 if waits && depth == 0 && self.one_in(2) => {
                    let outer = self.branch.replace(self.scope.len());
                    let mut b = Vec::new();
                    for _ in 0..self.r.range_i32(2, 3) {
                        let w = self.waits_anywhere() && !self.one_in(3);
                        if let Some(c) = self.call(None, w, 1) {
                            b.push(Stmt::Call(c));
                        }
                    }
                    self.branch = outer;
                    if b.len() > 1 {
                        return Stmt::Parallel(b);
                    }
                }
                22 | 23 if waits => {
                    return match self.r.below(4) {
                        0 => Stmt::Until(self.expr(Ty::BOOL, 2)),
                        1 => {
                            let mut bs = Vec::new();
                            for n in 1..=self.r.range_i32(1, 2) as u32 {
                                bs.push((self.expr(Ty::BOOL, 2), n));
                            }
                            Stmt::WaitIf(bs, 4)
                        }
                        _ => Stmt::Wait(self.r.range_i32(1, 4) as u32),
                    };
                }
                _ => {}
            }
        }
        self.mark_stmt()
    }

    fn waits_anywhere(&self) -> bool {
        self.sigs.iter().any(|s| s.waits)
    }

    /// A small number, for a loop's bound.
    fn small(&mut self) -> Expr {
        let n = Expr::Lit(self.r.range_i32(0, 3).to_string(), Ty::INT);
        if self.one_in(3) {
            let e = self.expr(Ty::INT, 1);
            let four = Expr::Lit("4".into(), Ty::INT);
            return Expr::Bin("%", Box::new(e), Box::new(four), Ty::INT);
        }
        n
    }

    fn assign(&mut self) -> Option<Stmt> {
        let mark = self.branch.unwrap_or(0);
        // The innermost of each name, if it can be assigned (a branch can't change locals).
        let mut seen = BTreeSet::new();
        let mut can = Vec::new();
        for (i, (n, t, ok)) in self.scope.iter().enumerate().rev() {
            if seen.insert(n.clone()) && *ok && (i >= mark || matches!(n.as_str(), "q" | "w")) {
                can.push((n.clone(), *t));
            }
        }
        if can.is_empty() {
            return None;
        }
        let (n, t) = self.of(&can);
        let number = matches!(t.base, Base::Int | Base::Real) && !t.opt;
        let op = if number {
            self.of(&["=", "+=", "+=", "-="])
        } else {
            "="
        };
        Some(Stmt::Set(n, op, self.expr(t, DEPTH)))
    }

    // --- expressions --------------------------------------------------------------------------

    /// A call of a function giving `ret` (`None`: any), waiting or not.
    fn call(&mut self, ret: Option<Ty>, waits: bool, depth: usize) -> Option<Call> {
        let quiet = self.quiet;
        let can: Vec<Sig> = self
            .sigs
            .iter()
            .filter(|s| s.waits == waits && (ret.is_none() || s.ret == ret) && (!quiet || s.pure))
            .cloned()
            .collect();
        if can.is_empty() {
            return None;
        }
        let s = self.of(&can);
        let mut args: Vec<(Option<String>, Expr)> = Vec::new();
        for (_, t) in &s.params {
            let e = self.expr(*t, depth.saturating_sub(1));
            args.push((None, e));
        }
        if args.len() == 2 && self.one_in(4) {
            // Named, the second first: they are computed as written.
            for (a, (n, _)) in args.iter_mut().zip(&s.params) {
                a.0 = Some(n.clone());
            }
            args.reverse();
        }
        Some(Call { f: s.name, args })
    }

    fn literal(&mut self, t: Ty) -> Expr {
        if t.opt && self.one_in(2) {
            return t.zero();
        }
        let s = match t.base {
            Base::Int => {
                if self.one_in(12) {
                    self.of(&["2147483647", "46341", "-65536", "100000"])
                        .to_string()
                } else {
                    self.r.range_i32(-4, 12).to_string()
                }
            }
            Base::Real => self
                .of(&[
                    "0.5", "1.25", "-2.75", "0.01", "3.0", "-0.4", "463.5", "12.34",
                ])
                .to_string(),
            Base::Bool => self.of(&["true", "false"]).to_string(),
            Base::Mood => format!("Mood.{}", self.of(&MOODS)),
        };
        // `-3` as a literal: in parentheses, so it never meets another operator.
        let s = if s.starts_with('-') {
            format!("({s})")
        } else {
            s
        };
        Expr::Lit(s, t)
    }

    fn expr(&mut self, t: Ty, depth: usize) -> Expr {
        if depth > 0 {
            for _ in 0..3 {
                if let Some(e) = self.compound(t, depth) {
                    return e;
                }
            }
        }
        self.leaf(t)
    }

    /// A name or a literal.
    fn leaf(&mut self, t: Ty) -> Expr {
        let mut seen = BTreeSet::new();
        let mut can = Vec::new();
        for (n, x, _) in self.scope.iter().rev() {
            let fits = *x == t || (t.opt && !x.opt && x.base == t.base);
            // (Nobody reads the fuel: it would only make programs end sooner.)
            if seen.insert(n.clone()) && fits && !n.ends_with("fuel") {
                can.push(Expr::Name(n.clone(), t));
            }
        }
        if !can.is_empty() && !self.one_in(4) {
            return self.of(&can);
        }
        self.literal(t)
    }

    fn compound(&mut self, t: Ty, depth: usize) -> Option<Expr> {
        let d = depth - 1;
        // Calls with effects, everywhere.
        if !t.opt && self.one_in(4) {
            if t == Ty::INT && !self.quiet && self.one_in(2) {
                let e = self.leaf(Ty::INT);
                let mark = Call {
                    f: "mark".into(),
                    args: vec![(None, e)],
                };
                return Some(Expr::Call(mark, t));
            }
            return Some(Expr::Call(self.call(Some(t), false, d)?, t));
        }
        if t.opt {
            if self.one_in(2) {
                return None;
            }
            let c = self.expr(Ty::BOOL, d);
            let (a, b) = (self.leaf(t), self.expr(t, d));
            // Both sides `none` has no type of its own.
            let none = |e: &Expr| matches!(e, Expr::Lit(s, _) if s == "none");
            return (!none(&a) && !none(&b))
                .then(|| Expr::If(Box::new(c), Box::new(a), Box::new(b)));
        }
        Some(match self.r.below(10) {
            0 => {
                let c = self.expr(Ty::BOOL, d);
                let (a, b) = (self.expr(t, d), self.expr(t, d));
                Expr::If(Box::new(c), Box::new(a), Box::new(b))
            }
            1 => {
                // A value that may be none: a local or param.
                let opts: Vec<Expr> = self.options(t.base);
                if opts.is_empty() {
                    return None;
                }
                let a = self.of(&opts);
                Expr::Or(Box::new(a), Box::new(self.expr(t, d)))
            }
            2 if !self.quiet && self.one_in(2) => {
                let n = self.r.range_i32(2, 3);
                if t == Ty::INT && self.one_in(2) {
                    // Sometimes a range of one number.
                    let lo = self.r.range_i32(-2, 3);
                    let hi = lo + self.r.range_i32(0, 3);
                    let lit = |n: i32| {
                        let s = if n < 0 {
                            format!("({n})")
                        } else {
                            n.to_string()
                        };
                        Box::new(Expr::Lit(s, Ty::INT))
                    };
                    return Some(Expr::Bin("~", lit(lo), lit(hi), t));
                }
                Expr::Pick((0..n).map(|_| self.literal(t)).collect())
            }
            _ => match t.base {
                Base::Int => {
                    let op = self.of(&["+", "-", "*", "/", "%", "+", "-"]);
                    let (a, b) = (self.expr(t, d), self.expr(t, d));
                    if self.one_in(8) {
                        return Some(Expr::Un("-", Box::new(a)));
                    }
                    Expr::Bin(op, Box::new(a), Box::new(b), t)
                }
                Base::Real => {
                    let op = self.of(&["+", "-", "*", "/"]);
                    let (a, b) = (self.expr(t, d), self.number(d));
                    let (a, b) = if self.one_in(2) { (a, b) } else { (b, a) };
                    Expr::Bin(op, Box::new(a), Box::new(b), t)
                }
                Base::Mood => return None,
                Base::Bool => self.test(d),
            },
        })
    }

    fn number(&mut self, depth: usize) -> Expr {
        let t = self.of(&[Ty::INT, Ty::REAL]);
        self.expr(t, depth)
    }

    /// The optional names of this kind.
    fn options(&self, b: Base) -> Vec<Expr> {
        let mut seen = BTreeSet::new();
        let mut out = Vec::new();
        for (n, x, _) in self.scope.iter().rev() {
            if seen.insert(n.clone()) && *x == Ty::of(b).optional() {
                out.push(Expr::Name(n.clone(), *x));
            }
        }
        out
    }

    fn test(&mut self, d: usize) -> Expr {
        let bin = |op, a, b| Expr::Bin(op, Box::new(a), Box::new(b), Ty::BOOL);
        match self.r.below(8) {
            0 | 1 => {
                let (a, b) = (self.expr(Ty::BOOL, d), self.expr(Ty::BOOL, d));
                bin(self.of(&["&&", "||"]), a, b)
            }
            2 => Expr::Un("!", Box::new(self.expr(Ty::BOOL, d))),
            3 => {
                let t = self.of(&[Ty::BOOL, Ty::MOOD]);
                let (a, b) = (self.expr(t, d), self.expr(t, d));
                bin(self.of(&["==", "!="]), a, b)
            }
            4 => {
                let b = self.of(&[Base::Int, Base::Bool, Base::Real]);
                let opts = self.options(b);
                if opts.is_empty() {
                    return self.leaf(Ty::BOOL);
                }
                let a = self.of(&opts);
                let none = Ty::of(b).optional().zero();
                let other = if self.one_in(2) {
                    none
                } else {
                    self.expr(Ty::of(b), d)
                };
                bin(self.of(&["==", "!="]), a, other)
            }
            _ => {
                let (a, b) = (self.number(d), self.number(d));
                bin(self.of(&["<", "<=", ">", ">=", "==", "!="]), a, b)
            }
        }
    }
}

/// `fn mark(k: int) -> int { t = t * 31 + k; return k; }`
fn mark() -> Code {
    let t = Expr::Name("t".into(), Ty::INT);
    let k = Expr::Name("k".into(), Ty::INT);
    let by = Expr::Lit("31".into(), Ty::INT);
    let bin = |op, a, b| Expr::Bin(op, Box::new(a), Box::new(b), Ty::INT);
    Code {
        head: Head::Fn {
            name: "mark".into(),
            ret: Some(Ty::INT),
        },
        policy: None,
        params: vec![("k".into(), Ty::INT)],
        body: vec![
            Stmt::Set("t".into(), "=", bin("+", bin("*", t, by), k.clone())),
            Stmt::Return(Some(k)),
        ],
    }
}

/// Whether it waits by a statement of its own.
pub fn waits_itself(body: &[Stmt]) -> bool {
    let mut w = false;
    body.iter().for_each(|s| {
        s.walk(&mut |s| w |= matches!(s, Stmt::Wait(_) | Stmt::WaitIf(..) | Stmt::Until(_)));
    });
    w
}

fn names_in(e: &Expr, out: &mut BTreeSet<String>) {
    e.walk(&mut |x| match x {
        Expr::Name(n, _) => {
            out.insert(n.clone());
        }
        Expr::Call(c, _) => {
            out.insert(format!("{}()", c.f));
        }
        _ => {}
    });
}

/// Whether a `when` value reads one of the component's own states (`calc` counts).
fn reads_state(e: &Expr, c: &Comp) -> bool {
    let mut n = BTreeSet::new();
    names_in(e, &mut n);
    c.states.iter().any(|(s, ..)| n.contains(s) && s != "t")
}

/// Finds the code that can come back to itself while it runs (`again`: what the inner component
/// may run), and has it take fuel. What never waits may have no policy there (it runs
/// `concurrent`) or any of the four, so that the runtime is tried with each; one with a result
/// can only be `concurrent`.
fn guard(c: &mut Comp, again: &BTreeSet<String>) {
    let key = |i: usize, code: &Code| match &code.head {
        Head::Fn { name, .. } => name.clone(),
        Head::On => "on ping".into(),
        Head::When { .. } => format!("when {i}"),
    };
    let keys: Vec<String> = c.codes.iter().enumerate().map(|(i, x)| key(i, x)).collect();
    // What each `when` reads, through `calc` too.
    let mut calc = BTreeSet::new();
    if let Some(f) = c.codes.iter().find(|f| f.name() == Some("calc")) {
        f.body
            .iter()
            .for_each(|s| s.exprs().iter().for_each(|e| names_in(e, &mut calc)));
    }
    let mut watch: Vec<(String, BTreeSet<String>)> = Vec::new();
    for (i, code) in c.codes.iter().enumerate() {
        if let Head::When { value, .. } = &code.head {
            let mut r = BTreeSet::new();
            names_in(value, &mut r);
            if r.contains("calc()") {
                r.extend(calc.clone());
            }
            watch.push((keys[i].clone(), r));
        }
    }
    let mut edges: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for (i, code) in c.codes.iter().enumerate() {
        let out = edges.entry(keys[i].clone()).or_default();
        let mut called = BTreeSet::new();
        for s in &code.body {
            s.walk(&mut |s| {
                s.exprs().iter().for_each(|e| names_in(e, &mut called));
                match s {
                    Stmt::Call(c) | Stmt::Fork(c) => {
                        called.insert(format!("{}()", c.f));
                    }
                    Stmt::Set(n, ..) => {
                        out.extend(
                            watch
                                .iter()
                                .filter(|w| w.1.contains(n))
                                .map(|w| w.0.clone()),
                        );
                    }
                    _ => {}
                }
            });
        }
        for f in called.iter().filter_map(|n| n.strip_suffix("()")) {
            match f.strip_prefix("c.") {
                // It may emit, and change what is watched here.
                Some(_) => {
                    out.extend(again.iter().cloned());
                    let seen = watch
                        .iter()
                        .filter(|w| w.1.iter().any(|n| n.starts_with("c.")));
                    out.extend(seen.map(|w| w.0.clone()));
                }
                None => {
                    out.insert(f.to_string());
                }
            }
        }
    }
    let comes_back = |k: &String| {
        let mut seen = BTreeSet::new();
        let mut todo: Vec<&String> = edges[k].iter().collect();
        while let Some(x) = todo.pop() {
            if x == k {
                return true;
            }
            if seen.insert(x) {
                todo.extend(edges.get(x).into_iter().flatten());
            }
        }
        false
    };
    let back: Vec<bool> = keys.iter().map(comes_back).collect();
    for (i, code) in c.codes.iter_mut().enumerate() {
        if !back[i] {
            continue;
        }
        if matches!(code.name(), Some("mark" | "calc")) {
            code.policy = Some("concurrent");
            continue;
        }
        let ret = match &code.head {
            Head::Fn { ret, .. } => *ret,
            _ => None,
        };
        if code.policy.is_none() {
            let n = code.body.len() + i;
            code.policy = match (n % 5, ret) {
                (4, _) => None,
                (_, Some(_)) => Some("concurrent"),
                (k, None) => Some(POLICIES[k]),
            };
        } else if matches!(code.policy, Some("exclusive" | "queued")) {
            // One that waits for a call of itself can't be either.
            code.policy = Some("concurrent");
        }
        let fuel = Expr::Name("fuel".into(), Ty::INT);
        let lit = |n: &str| Expr::Lit(n.into(), Ty::INT);
        let empty = Expr::Bin("<=", Box::new(fuel), Box::new(lit("0")), Ty::BOOL);
        let leave = Stmt::Return(ret.map(Ty::zero));
        code.body
            .insert(0, Stmt::If(vec![(empty, vec![leave])], Vec::new()));
        code.body
            .insert(1, Stmt::Set("fuel".into(), "-=", lit("1")));
    }
}
