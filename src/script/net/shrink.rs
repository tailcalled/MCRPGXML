//! Makes a failing program smaller, as long as it still fails the same way: every program one step
//! smaller goes into one map, the smallest that still fails is kept, and so on.

use super::judge::{Verdict, judge};
use super::program::*;

/// Most rounds, and most programs compiled in one round.
const ROUNDS: usize = 60;
const TRIES: usize = 80;

/// The smallest program found that fails like `p` (the same kind of verdict), and its verdict.
pub fn shrink(p: &Program, like: &Verdict) -> (Program, Verdict) {
    let mut best = (p.clone(), like.clone());
    let mut from = 0;
    for _ in 0..ROUNDS {
        let mut next = smaller(&best.0);
        let size = best.0.source("p").len() + best.0.script().len();
        next.retain(|q| q.source("p").len() + q.script().len() < size);
        next.sort_by_key(|q| q.source("p").len());
        if from >= next.len() {
            break;
        }
        let end = (from + TRIES).min(next.len());
        let verdicts = judge(&next[from..end]);
        let same = |v: &Verdict| v.kind() == like.kind();
        match verdicts.iter().position(same) {
            Some(i) => {
                best = (next[from + i].clone(), verdicts[i].clone());
                from = 0;
            }
            // The larger ones.
            None => from = end,
        }
    }
    best
}

/// Every program one step smaller.
fn smaller(p: &Program) -> Vec<Program> {
    let mut out = Vec::new();
    for i in 0..p.runs.len() {
        let mut q = p.clone();
        q.runs.remove(i);
        out.push(q);
        if p.runs[i].tick > 0 {
            let mut q = p.clone();
            q.runs[i].tick -= 1;
            out.push(q);
        }
        if p.runs[i].who.is_some() && matches!(p.runs[i].what, Act::Call(_)) {
            let mut q = p.clone();
            q.runs[i].who = None;
            out.push(q);
        }
    }
    if p.ticks > 0 {
        for ticks in [0, p.ticks / 2, p.ticks - 1] {
            out.push(Program { ticks, ..p.clone() });
        }
    }
    if p.bound.is_some() {
        out.push(Program {
            bound: None,
            ..p.clone()
        });
    }
    if let Some(c) = &p.inner {
        out.push(Program {
            inner: None,
            bound: None,
            ..p.clone()
        });
        out.extend(comp(c).into_iter().map(|c| Program {
            inner: Some(c),
            ..p.clone()
        }));
    }
    out.extend(
        comp(&p.main)
            .into_iter()
            .map(|main| Program { main, ..p.clone() }),
    );
    out
}

fn comp(c: &Comp) -> Vec<Comp> {
    let mut out = Vec::new();
    for i in 0..c.states.len() {
        let mut q = c.clone();
        q.states.remove(i);
        out.push(q);
        for v in expr(&c.states[i].2) {
            let mut q = c.clone();
            q.states[i].2 = v;
            out.push(q);
        }
    }
    for i in 0..c.codes.len() {
        let mut q = c.clone();
        q.codes.remove(i);
        out.push(q);
        for b in code(&c.codes[i]) {
            let mut q = c.clone();
            q.codes[i] = b;
            out.push(q);
        }
    }
    out
}

fn code(c: &Code) -> Vec<Code> {
    let mut out: Vec<Code> = block(&c.body)
        .into_iter()
        .map(|body| Code { body, ..c.clone() })
        .collect();
    if c.policy.is_some() {
        out.push(Code {
            policy: None,
            ..c.clone()
        });
    }
    if let Head::When { value, changes } = &c.head {
        out.extend(expr(value).into_iter().map(|value| Code {
            head: Head::When {
                value,
                changes: *changes,
            },
            ..c.clone()
        }));
    }
    out
}

fn block(b: &[Stmt]) -> Vec<Vec<Stmt>> {
    let mut out = Vec::new();
    // Halves first: a long block gets short quickly.
    if b.len() > 3 {
        out.push(b[b.len() / 2..].to_vec());
        out.push(b[..b.len() / 2].to_vec());
    }
    for i in 0..b.len() {
        let with = |new: Vec<Stmt>| {
            let mut v = b[..i].to_vec();
            v.extend(new);
            v.extend_from_slice(&b[i + 1..]);
            v
        };
        out.push(with(Vec::new()));
        // What is in it, instead of it.
        for inner in b[i].blocks() {
            if !inner.is_empty() {
                out.push(with(inner.clone()));
            }
        }
        out.extend(stmt(&b[i]).into_iter().map(|s| with(vec![s])));
    }
    out
}

fn call(c: &Call) -> Vec<Call> {
    let mut out = Vec::new();
    for i in 0..c.args.len() {
        for e in expr(&c.args[i].1) {
            let mut q = c.clone();
            q.args[i].1 = e;
            out.push(q);
        }
    }
    if c.args.len() > 1 && c.args[0].0.is_some() {
        let mut q = c.clone();
        q.args.iter_mut().for_each(|a| a.0 = None);
        q.args.reverse();
        out.push(q);
    }
    out
}

fn stmt(s: &Stmt) -> Vec<Stmt> {
    let mut out = Vec::new();
    match s {
        Stmt::Let(n, t, w, e) => {
            out.extend(expr(e).into_iter().map(|e| Stmt::Let(n.clone(), *t, *w, e)));
        }
        Stmt::Set(n, op, e) => {
            out.extend(expr(e).into_iter().map(|e| Stmt::Set(n.clone(), op, e)));
            if *op != "=" {
                out.push(Stmt::Set(n.clone(), "=", e.clone()));
            }
        }
        Stmt::Return(Some(e)) => out.extend(expr(e).into_iter().map(|e| Stmt::Return(Some(e)))),
        Stmt::Until(e) => {
            out.push(Stmt::Wait(1));
            out.extend(expr(e).into_iter().map(Stmt::Until));
        }
        Stmt::Wait(n) if *n > 1 => out.push(Stmt::Wait(1)),
        Stmt::WaitIf(bs, last) => {
            out.push(Stmt::Wait(1));
            for i in 0..bs.len() {
                if bs.len() > 1 {
                    let mut b = bs.clone();
                    b.remove(i);
                    out.push(Stmt::WaitIf(b, *last));
                }
                for e in expr(&bs[i].0) {
                    let mut b = bs.clone();
                    b[i].0 = e;
                    out.push(Stmt::WaitIf(b, *last));
                }
            }
        }
        Stmt::Call(c) => out.extend(call(c).into_iter().map(Stmt::Call)),
        Stmt::Fork(c) => {
            out.push(Stmt::Call(c.clone()));
            out.extend(call(c).into_iter().map(Stmt::Fork));
        }
        Stmt::Emit(xs) => {
            let at = |e| Stmt::Emit(vec![e]);
            out.extend(xs.iter().flat_map(expr).map(at));
        }
        Stmt::Say(all, xs) => {
            for i in 0..xs.len() {
                if xs.len() > 1 {
                    let mut v = xs.clone();
                    v.remove(i);
                    out.push(Stmt::Say(*all, v));
                }
                for e in expr(&xs[i]) {
                    let mut v = xs.clone();
                    v[i] = e;
                    out.push(Stmt::Say(*all, v));
                }
            }
        }
        Stmt::If(bs, other) => {
            if !other.is_empty() {
                out.push(Stmt::If(bs.clone(), Vec::new()));
            }
            out.extend(block(other).into_iter().map(|b| Stmt::If(bs.clone(), b)));
            for i in 0..bs.len() {
                if bs.len() > 1 {
                    let mut v = bs.clone();
                    v.remove(i);
                    out.push(Stmt::If(v, other.clone()));
                }
                for e in expr(&bs[i].0) {
                    let mut v = bs.clone();
                    v[i].0 = e;
                    out.push(Stmt::If(v, other.clone()));
                }
                for b in block(&bs[i].1) {
                    let mut v = bs.clone();
                    v[i].1 = b;
                    out.push(Stmt::If(v, other.clone()));
                }
            }
        }
        Stmt::For(v, a, b, body) => {
            let of = |a: &Expr, b: &Expr, x: &[Stmt]| {
                Stmt::For(v.clone(), a.clone(), b.clone(), x.to_vec())
            };
            out.extend(expr(a).iter().map(|a| of(a, b, body)));
            out.extend(expr(b).iter().map(|b| of(a, b, body)));
            out.extend(block(body).iter().map(|x| of(a, b, x)));
        }
        Stmt::While(v, n, c, body) => {
            let of = |n, c: &Expr, x: &[Stmt]| Stmt::While(v.clone(), n, c.clone(), x.to_vec());
            if *n > 1 {
                out.push(of(1, c, body));
            }
            out.extend(expr(c).iter().map(|c| of(*n, c, body)));
            out.extend(block(body).iter().map(|x| of(*n, c, x)));
        }
        Stmt::Parallel(b) => out.extend(block(b).into_iter().map(Stmt::Parallel)),
        Stmt::Return(None) | Stmt::Wait(_) => {}
    }
    out
}

fn expr(e: &Expr) -> Vec<Expr> {
    let mut out = Vec::new();
    let t = e.ty();
    if !matches!(e, Expr::Lit(..)) {
        out.push(t.zero());
        if t == Ty::BOOL {
            out.push(Expr::Lit("true".into(), t));
        }
        if t == Ty::INT {
            out.push(Expr::Lit("1".into(), t));
        }
    } else if t == Ty::INT && *e != t.zero() && e.text() != "1" {
        out.push(Expr::Lit("1".into(), t));
    }
    let mut part = |x: &Expr| {
        if x.ty() == t {
            out.push(x.clone());
        }
    };
    match e {
        Expr::Lit(..) | Expr::Name(..) => {}
        Expr::Un(_, x) => part(x),
        Expr::Bin(_, a, b, _) | Expr::Or(a, b) => {
            part(a);
            part(b);
        }
        Expr::If(_, a, b) => {
            part(a);
            part(b);
        }
        Expr::Pick(xs) => xs.iter().for_each(part),
        Expr::Call(c, _) => c.args.iter().for_each(|(_, x)| part(x)),
    }
    match e {
        Expr::Lit(..) | Expr::Name(..) | Expr::Pick(_) => {}
        Expr::Un(op, x) => out.extend(expr(x).into_iter().map(|x| Expr::Un(op, Box::new(x)))),
        Expr::Bin(op, a, b, t) => {
            let of =
                |a: &Expr, b: &Expr| Expr::Bin(op, Box::new(a.clone()), Box::new(b.clone()), *t);
            out.extend(expr(a).iter().map(|a| of(a, b)));
            out.extend(expr(b).iter().map(|b| of(a, b)));
        }
        Expr::Or(a, b) => {
            out.extend(
                expr(b)
                    .into_iter()
                    .map(|b| Expr::Or(a.clone(), Box::new(b))),
            );
        }
        Expr::If(c, a, b) => {
            let of = |c: &Expr, a: &Expr, b: &Expr| {
                Expr::If(
                    Box::new(c.clone()),
                    Box::new(a.clone()),
                    Box::new(b.clone()),
                )
            };
            out.extend(expr(c).iter().map(|c| of(c, a, b)));
            out.extend(expr(a).iter().map(|a| of(c, a, b)));
            out.extend(expr(b).iter().map(|b| of(c, a, b)));
        }
        Expr::Call(c, t) => out.extend(call(c).into_iter().map(|c| Expr::Call(c, *t))),
    }
    out
}
