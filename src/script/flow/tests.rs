//! The commands computing runtime expressions give exactly what the compile-time evaluator
//! (`expand::value::binary`) gives, on edge values and many random ones: a small map is compiled
//! through the whole pipeline (`r = x op y;`) and run in the test interpreter (`script::sim`)
//! with the server's scoreboard semantics.

use crate::check::check_str;
use crate::compile::compile;
use crate::expand::value::{self, Fixed, Value};
use crate::rng::Rng;
use crate::script::sim::Sim;
use crate::syntax::ast::BinOp;

const EDGES: [i32; 24] = [
    0,
    1,
    -1,
    2,
    -2,
    7,
    -7,
    99,
    100,
    -100,
    101,
    -101,
    12_345,
    -12_345,
    46_300,
    -46_300,
    21_474_836,
    -21_474_836,
    40_000_050,
    -40_000_050,
    i32::MAX,
    i32::MIN,
    i32::MAX - 1,
    i32::MIN + 1,
];

fn values(seed: u64, n: usize) -> Vec<i32> {
    let mut r = Rng::new(seed);
    let mut v: Vec<i32> = EDGES.to_vec();
    for i in 0..n {
        // Mix small, medium and full-range values.
        let x = match i % 3 {
            0 => r.range_i32(-1000, 1000),
            1 => r.range_i32(-5_000_000, 5_000_000),
            _ => r.next_u32() as i32,
        };
        v.push(x);
    }
    v
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum T {
    Int,
    Real,
    Bool,
}

impl T {
    fn name(self) -> &'static str {
        match self {
            T::Int => "int",
            T::Real => "real",
            T::Bool => "bool",
        }
    }

    fn zero(self) -> &'static str {
        match self {
            T::Int => "0",
            T::Real => "0.0",
            T::Bool => "false",
        }
    }

    fn value(self, v: i32) -> Value {
        match self {
            T::Int => Value::Int(v),
            T::Real => Value::Real(Fixed(v)),
            T::Bool => Value::Bool(v != 0),
        }
    }
}

/// A map whose `go` computes `r = <expr>` from the states `x` and `y`.
fn sim_for(tx: T, ty: T, tr: T, expr: &str) -> Sim {
    let src = format!(
        "component m() {{ <map title=\"T\"><area length={{20}}/></map>
           state x: {} = {}; state y: {} = {}; state r: {} = {};
           pub fn go() {{ r = {expr}; }} }}",
        tx.name(),
        tx.zero(),
        ty.name(),
        ty.zero(),
        tr.name(),
        tr.zero()
    );
    let ck = check_str(&src);
    assert_eq!(ck.errors(), 0, "{}", ck.program.render_diagnostics());
    let c = compile(&ck, 0).unwrap_or_else(|_| panic!("{src}"));
    let mut s = Sim::new(&c.pack);
    s.call("m:load", None);
    s
}

fn from_value(v: &Value) -> i32 {
    match v {
        Value::Int(n) => *n,
        Value::Real(x) => x.0,
        Value::Bool(b) => i32::from(*b),
        v => panic!("{v:?}"),
    }
}

/// What the evaluator says `x op y` is at runtime (division by zero gives `x`, widened).
fn expected(op: BinOp, x: &Value, y: &Value) -> Option<i32> {
    let zero = matches!(y, Value::Int(0) | Value::Real(Fixed(0)));
    if matches!(op, BinOp::Div | BinOp::Rem) && zero {
        return Some(match (x, y) {
            (Value::Int(a), Value::Real(_)) => a.wrapping_mul(100),
            _ => from_value(x),
        });
    }
    // An int next to a real is widened first, wrapping (the checker's `IntToReal`).
    let widen = |v: &Value| match v {
        Value::Int(n) => Value::Real(Fixed(n.wrapping_mul(100))),
        v => v.clone(),
    };
    let real = matches!(x, Value::Real(_)) || matches!(y, Value::Real(_));
    let (x, y) = if real {
        (widen(x), widen(y))
    } else {
        (x.clone(), y.clone())
    };
    value::binary(op, &x, &y).ok().map(|v| from_value(&v))
}

/// Runs `x op y` for every pair and compares with the evaluator.
fn check(op: BinOp, tx: T, ty: T, xs: &[i32], ys: &[i32]) {
    let result = match op {
        BinOp::Eq | BinOp::Ne | BinOp::Lt | BinOp::Le | BinOp::Gt | BinOp::Ge => T::Bool,
        _ if tx == T::Real || ty == T::Real => T::Real,
        _ => T::Int,
    };
    let mut sim = sim_for(tx, ty, result, &format!("x {} y", op.text()));
    let mut checked = 0;
    for &x in xs {
        for &y in ys {
            let (vx, vy) = (tx.value(x), ty.value(y));
            let Some(want) = expected(op, &vx, &vy) else {
                continue;
            };
            sim.set("#m.x", "m.state", x);
            sim.set("#m.y", "m.state", y);
            sim.call("m:m/go", None);
            let got = sim.score("#m.r", "m.state").unwrap();
            assert_eq!(got, want, "{vx} {} {vy} ({tx:?}, {ty:?})", op.text());
            checked += 1;
        }
    }
    assert!(checked > 100, "only {checked} cases");
}

#[test]
fn int_arithmetic_matches_the_evaluator() {
    let v = values(1, 24);
    for op in [BinOp::Add, BinOp::Sub, BinOp::Mul, BinOp::Div, BinOp::Rem] {
        check(op, T::Int, T::Int, &v, &v);
    }
}

#[test]
fn real_arithmetic_matches_the_evaluator() {
    let v = values(2, 14);
    // `real / real` too, for any divisor (two long-division digits: bug 14).
    for op in [BinOp::Add, BinOp::Sub, BinOp::Mul, BinOp::Div] {
        check(op, T::Real, T::Real, &v, &v);
    }
}

#[test]
fn real_times_real_matches_the_split_contract_on_many_pairs() {
    let mut sim = sim_for(T::Real, T::Real, T::Real, "x * y");
    let mut r = Rng::new(9);
    for _ in 0..600 {
        let (x, y) = (r.next_u32() as i32, r.next_u32() as i32);
        sim.set("#m.x", "m.state", x);
        sim.set("#m.y", "m.state", y);
        sim.call("m:m/go", None);
        assert_eq!(sim.score("#m.r", "m.state"), Some(value::real_mul_32(x, y)));
    }
}

#[test]
fn mixed_int_and_real_widen_exactly() {
    // Also beyond 21 474 836, where widening wraps (bug 15).
    let v = values(3, 12);
    for op in [BinOp::Add, BinOp::Sub, BinOp::Mul, BinOp::Div] {
        check(op, T::Real, T::Int, &v, &v);
        check(op, T::Int, T::Real, &v, &v);
    }
}

#[test]
fn comparisons_match_the_evaluator() {
    let v = values(4, 16);
    for op in [
        BinOp::Eq,
        BinOp::Ne,
        BinOp::Lt,
        BinOp::Le,
        BinOp::Gt,
        BinOp::Ge,
    ] {
        check(op, T::Int, T::Int, &v, &v);
        let small: Vec<i32> = v
            .iter()
            .copied()
            .filter(|x| x.unsigned_abs() < 20_000_000)
            .collect();
        check(op, T::Real, T::Int, &v, &small);
    }
}

#[test]
fn comparisons_with_constants_use_ranges() {
    for c in [i32::MIN, -5, 0, 5, i32::MAX] {
        for op in [
            BinOp::Lt,
            BinOp::Le,
            BinOp::Gt,
            BinOp::Ge,
            BinOp::Eq,
            BinOp::Ne,
        ] {
            // `i32::MIN` can't be written as a literal: `(-2147483647 - 1)` folds to it.
            let lit = if c == i32::MIN {
                "(-2147483647 - 1)".to_string()
            } else {
                c.to_string()
            };
            let mut sim = sim_for(T::Int, T::Int, T::Bool, &format!("x {} {lit}", op.text()));
            for x in [i32::MIN, -6, -5, -4, 0, 4, 5, 6, i32::MAX] {
                sim.set("#m.x", "m.state", x);
                sim.call("m:m/go", None);
                let want = expected(op, &Value::Int(x), &Value::Int(c)).unwrap();
                assert_eq!(
                    sim.score("#m.r", "m.state"),
                    Some(want),
                    "{x} {} {c}",
                    op.text()
                );
            }
        }
    }
}

#[test]
fn logic_and_negation() {
    for (op, f) in [
        ("&&", (|p, q| p && q) as fn(bool, bool) -> bool),
        ("||", |p, q| p || q),
    ] {
        let mut sim = sim_for(T::Bool, T::Bool, T::Bool, &format!("x {op} !y"));
        for (p, q) in [(false, false), (false, true), (true, false), (true, true)] {
            sim.set("#m.x", "m.state", i32::from(p));
            sim.set("#m.y", "m.state", i32::from(q));
            // What it held before doesn't matter (bug 9).
            sim.set("#m.r", "m.state", 1);
            sim.call("m:m/go", None);
            assert_eq!(sim.score("#m.r", "m.state"), Some(i32::from(f(p, !q))));
        }
    }
    // Negation wraps like the evaluator.
    let mut sim = sim_for(T::Int, T::Int, T::Int, "-x");
    for x in [0, 5, -5, i32::MIN, i32::MAX] {
        sim.set("#m.x", "m.state", x);
        sim.call("m:m/go", None);
        assert_eq!(sim.score("#m.r", "m.state"), Some(x.wrapping_neg()));
    }
}

#[test]
fn constants_fold_with_the_evaluators_operators() {
    let folded = |e: &str| {
        let mut sim = sim_for(T::Real, T::Real, T::Real, e);
        sim.call("m:m/go", None);
        sim.score("#m.r", "m.state")
    };
    assert_eq!(folded("0.33 * 0.5"), Some(16));
    assert_eq!(folded("-0.33 * 0.5"), Some(-17));
    assert_eq!(folded("0.3 + 1"), Some(130));
}
