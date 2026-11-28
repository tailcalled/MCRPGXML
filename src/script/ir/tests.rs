//! The commands computing runtime expressions give exactly what the compile-time evaluator
//! (`expand::value::binary`) gives, on edge values and many random ones, run in the test
//! interpreter (`script::sim`) with the server's scoreboard semantics.

use super::*;
use crate::datapack::{Datapack, Function, ResourceId};
use crate::expand::value::{self, Fixed, Value};
use crate::rng::Rng;
use crate::script::names::{Holder, Names};
use crate::script::sim::Sim;
use crate::syntax::ast::BinOp;

const EDGES: [i32; 22] = [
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

fn holder(n: &Names, name: &str) -> Holder {
    Holder {
        name: name.into(),
        obj: n.var_obj.clone(),
    }
}

/// Compiles `ir` into a function storing the result in `#r` and returns a sim for it.
fn compiled(ir: &Ir) -> (Sim, Names) {
    let names = Names::new("t");
    let mut f = Function::new();
    let mut e = Emitter::new(&names);
    e.store(&mut f, ir, &holder(&names, "#r"));
    f.cmd("return 1");
    let mut pack = Datapack::new("t", "");
    pack.add_function(ResourceId::parse("t:f").unwrap(), f);
    (Sim::new(&pack), names)
}

fn to_value(v: i32, n: Num) -> Value {
    match n {
        Num::Int => Value::Int(v),
        Num::Real => Value::Real(Fixed(v)),
        _ => Value::Bool(v != 0),
    }
}

fn from_value(v: &Value) -> i32 {
    match v {
        Value::Int(n) => *n,
        Value::Real(x) => x.0,
        Value::Bool(b) => i32::from(*b),
        v => panic!("{v:?}"),
    }
}

/// What the evaluator says `x op y` is at runtime (division by zero gives `x`).
fn expected(op: BinOp, x: &Value, y: &Value) -> Option<i32> {
    let zero = matches!(y, Value::Int(0) | Value::Real(Fixed(0)));
    if matches!(op, BinOp::Div | BinOp::Rem) && zero {
        return Some(match (x, y) {
            // An int widened to real by the operation: the result is that real.
            (Value::Int(a), Value::Real(_)) => a.wrapping_mul(100),
            _ => from_value(x),
        });
    }
    value::binary(op, x, y).ok().map(|v| from_value(&v))
}

/// Runs `x op y` for every pair, with `x` and `y` in scores, and compares with the evaluator.
fn check(op: BinOp, nx: Num, ny: Num, xs: &[i32], ys: &[i32]) {
    let names = Names::new("t");
    let ir = binary(
        op,
        Ir::Score(holder(&names, "#x"), nx),
        Ir::Score(holder(&names, "#y"), ny),
    )
    .unwrap();
    let (mut sim, names) = compiled(&ir);
    let mut checked = 0;
    for &x in xs {
        for &y in ys {
            let (vx, vy) = (to_value(x, nx), to_value(y, ny));
            let Some(want) = expected(op, &vx, &vy) else {
                continue;
            };
            sim.set("#x", &names.var_obj, x);
            sim.set("#y", &names.var_obj, y);
            sim.call("t:f", None);
            let got = sim.score("#r", &names.var_obj).unwrap();
            assert_eq!(got, want, "{vx} {} {vy} ({nx:?}, {ny:?})", op.text());
            checked += 1;
        }
    }
    assert!(checked > 100, "only {checked} cases");
}

#[test]
fn int_arithmetic_matches_the_evaluator() {
    let v = values(1, 60);
    for op in [BinOp::Add, BinOp::Sub, BinOp::Mul, BinOp::Div, BinOp::Rem] {
        check(op, Num::Int, Num::Int, &v, &v);
    }
}

#[test]
fn real_arithmetic_matches_the_evaluator() {
    let v = values(2, 60);
    for op in [BinOp::Add, BinOp::Sub, BinOp::Mul] {
        check(op, Num::Real, Num::Real, &v, &v);
    }
    // real / real: exact while the divisor is at most 214748.36 (docs/EXPANSION.md).
    let small: Vec<i32> = v
        .iter()
        .copied()
        .filter(|y| y.unsigned_abs() <= 21_474_836)
        .collect();
    check(BinOp::Div, Num::Real, Num::Real, &v, &small);
}

#[test]
fn real_times_real_matches_the_split_contract_on_many_pairs() {
    // The contract's own reference (real_mul_32) on 3 000 random pairs, through the commands.
    let names = Names::new("t");
    let ir = binary(
        BinOp::Mul,
        Ir::Score(holder(&names, "#x"), Num::Real),
        Ir::Score(holder(&names, "#y"), Num::Real),
    )
    .unwrap();
    let (mut sim, names) = compiled(&ir);
    let mut r = Rng::new(9);
    for _ in 0..3000 {
        let (x, y) = (r.next_u32() as i32, r.next_u32() as i32);
        sim.set("#x", &names.var_obj, x);
        sim.set("#y", &names.var_obj, y);
        sim.call("t:f", None);
        assert_eq!(
            sim.score("#r", &names.var_obj),
            Some(value::real_mul_32(x, y))
        );
    }
}

#[test]
fn mixed_int_and_real_widen_exactly() {
    let v = values(3, 40);
    for op in [BinOp::Add, BinOp::Sub, BinOp::Mul, BinOp::Div] {
        check(op, Num::Real, Num::Int, &v, &v);
    }
    let small: Vec<i32> = v
        .iter()
        .copied()
        .filter(|y| y.unsigned_abs() <= 21_474_836)
        .collect();
    let ints: Vec<i32> = v
        .iter()
        .copied()
        .filter(|x| x.unsigned_abs() < 20_000_000)
        .collect();
    for op in [BinOp::Add, BinOp::Sub, BinOp::Mul] {
        check(op, Num::Int, Num::Real, &ints, &v);
    }
    check(BinOp::Div, Num::Int, Num::Real, &ints, &small);
}

#[test]
fn comparisons_match_the_evaluator() {
    let v = values(4, 30);
    for op in [
        BinOp::Eq,
        BinOp::Ne,
        BinOp::Lt,
        BinOp::Le,
        BinOp::Gt,
        BinOp::Ge,
    ] {
        check(op, Num::Int, Num::Int, &v, &v);
        let small: Vec<i32> = v
            .iter()
            .copied()
            .filter(|x| x.unsigned_abs() < 20_000_000)
            .collect();
        check(op, Num::Real, Num::Int, &v, &small);
    }
}

#[test]
fn comparisons_with_constants_use_ranges() {
    let names = Names::new("t");
    for c in [i32::MIN, -5, 0, 5, i32::MAX] {
        for op in [
            BinOp::Lt,
            BinOp::Le,
            BinOp::Gt,
            BinOp::Ge,
            BinOp::Eq,
            BinOp::Ne,
        ] {
            let ir = binary(
                op,
                Ir::Score(holder(&names, "#x"), Num::Int),
                Ir::Const(c, Num::Int),
            )
            .unwrap();
            let (mut sim, names) = compiled(&ir);
            for x in [i32::MIN, -6, -5, -4, 0, 4, 5, 6, i32::MAX] {
                sim.set("#x", &names.var_obj, x);
                sim.call("t:f", None);
                let want = expected(op, &Value::Int(x), &Value::Int(c)).unwrap();
                assert_eq!(
                    sim.score("#r", &names.var_obj),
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
    let names = Names::new("t");
    let a = || Ir::Score(holder(&names, "#x"), Num::Bool);
    let b = || Ir::Score(holder(&names, "#y"), Num::Bool);
    for (op, f) in [
        (BinOp::And, (|p, q| p && q) as fn(bool, bool) -> bool),
        (BinOp::Or, |p, q| p || q),
    ] {
        let ir = binary(op, a(), not(b())).unwrap();
        let (mut sim, names) = compiled(&ir);
        for (p, q) in [(false, false), (false, true), (true, false), (true, true)] {
            sim.set("#x", &names.var_obj, i32::from(p));
            sim.set("#y", &names.var_obj, i32::from(q));
            sim.call("t:f", None);
            assert_eq!(sim.score("#r", &names.var_obj), Some(i32::from(f(p, !q))));
        }
    }
    // Negation wraps like the evaluator.
    let (mut sim, names) = compiled(&neg(Ir::Score(holder(&names, "#x"), Num::Int)));
    for x in [0, 5, -5, i32::MIN, i32::MAX] {
        sim.set("#x", &names.var_obj, x);
        sim.call("t:f", None);
        assert_eq!(sim.score("#r", &names.var_obj), Some(x.wrapping_neg()));
    }
}

#[test]
fn constants_fold_with_the_evaluators_operators() {
    let r = |s: &str| Ir::Const(Fixed::parse(s).unwrap().0, Num::Real);
    assert_eq!(binary(BinOp::Mul, r("0.33"), r("0.5")), Ok(r("0.16")));
    assert_eq!(binary(BinOp::Mul, r("-0.33"), r("0.5")), Ok(r("-0.17")));
    assert_eq!(
        binary(BinOp::Add, r("0.3"), Ir::Const(1, Num::Int)),
        Ok(r("1.3"))
    );
    // A known division by zero leaves the left operand, as the scoreboard does.
    assert_eq!(
        binary(BinOp::Div, Ir::Const(7, Num::Int), Ir::Const(0, Num::Int)),
        Ok(Ir::Const(7, Num::Int))
    );
    assert!(binary(BinOp::Rem, r("1.0"), r("0.3")).is_err());
}
