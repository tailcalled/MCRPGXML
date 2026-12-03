//! Tests of a function's own names (docs/SCRIPT.md, "Statements and continuations"): a name
//! declared again in an inner block keeps the outer one, whatever kind of value it holds, and
//! no local shares its score with something the compiler makes.

use super::sim::Sim;
use crate::check::check_str;
use crate::compile::{Compiled, compile};
use crate::syntax::diag::Severity;

fn build(members: &str) -> Compiled {
    let src = format!(
        "component m() {{
    <map title=\"T\"><area length={{20}}/></map>
    {members}
}}
component gem() {{ <emerald name=\"Gem\"/> }}
"
    );
    let checked = check_str(&src);
    assert_eq!(
        checked.errors(),
        0,
        "{}",
        checked.program.render_diagnostics()
    );
    compile(&checked, 0).unwrap_or_else(|d| {
        panic!(
            "{}",
            d.iter()
                .map(|d| d.render(&checked.program.sources))
                .collect::<String>()
        )
    })
}

/// `members` compiled without warnings from the script compiler and loaded, one player online.
fn loaded(members: &str) -> Sim {
    let c = build(members);
    let w: Vec<&String> = c
        .diagnostics
        .iter()
        .filter(|d| d.severity == Severity::Warning)
        .map(|d| &d.message)
        .collect();
    assert!(w.is_empty(), "{w:?}");
    let mut s = Sim::new(&c.pack);
    s.join("alex");
    s.call("m:load", None);
    s
}

fn st(s: &Sim, name: &str) -> i32 {
    s.score(&format!("#m.{name}"), "m.state")
        .unwrap_or_else(|| panic!("no state `{name}`"))
}

#[test]
fn an_inner_optional_none_keeps_the_outer_local() {
    let mut s = loaded(
        "state lit: bool = true;
    state inner: int = 0;
    state a: int = 0;
    state b: int = 0;
    pub fn go() {
        let x = player?.count(gem);
        if lit { let x: int? = none; inner = x ?? 1; }
        a = x ?? 7;
    }
    // The other way round: the outer one is none.
    pub fn back() {
        let x: int? = none;
        if lit { let x = player?.count(gem); inner = x ?? 1; }
        b = x ?? 7;
    }",
    );
    s.give(0, "gem", 3);
    s.call("m:m/go", Some(0));
    assert_eq!((st(&s, "inner"), st(&s, "a")), (1, 3));
    s.call("m:m/back", Some(0));
    assert_eq!((st(&s, "inner"), st(&s, "b")), (3, 7));
}

#[test]
fn an_inner_name_keeps_a_param_of_the_same_name() {
    let mut s = loaded(
        "state lit: bool = true;
    state a: int = 0;
    state b: int = 0;
    state c: int = 0;
    pub fn go() { by_let(5); by_loop(5); by_wait(5); }
    fn by_let(x: int) { if lit { let x = 9; a += x; } a += x; }
    fn by_loop(x: int) { for x in 0..2 { b += 10; } b += x; }
    fn by_wait(x: int) { if lit { let x = 9; wait 1s; c += x; } c += x; }",
    );
    s.call("m:m/go", Some(0));
    s.run_ticks(25);
    assert_eq!((st(&s, "a"), st(&s, "b"), st(&s, "c")), (14, 25, 14));
}

#[test]
fn nested_loops_over_one_name_keep_their_counters() {
    let mut s = loaded(
        "state n: int = 0;
    state sum: int = 0;
    pub fn go() {
        for i in 0..3 {
            for i in 0..5 { n += 1; }
            let i = i * 10;
            sum += i;
        }
    }",
    );
    s.call("m:m/go", Some(0));
    assert_eq!((st(&s, "n"), st(&s, "sum")), (15, 30));
}

#[test]
fn a_local_named_like_a_temporary_keeps_its_value() {
    // Temporaries of an expression with calls are the function's own scores too.
    let mut s = loaded(
        "state a: int = 0;
    state b: int = 0;
    fn twice(x: int) -> int { return x * 2; }
    pub fn go() {
        let t0 = 100; let t1 = 200; let t2 = 300; let t3 = 400;
        a = twice(1) + twice(2) * twice(3);
        b = t0 + t1 + t2 + t3;
    }",
    );
    s.call("m:m/go", Some(0));
    assert_eq!((st(&s, "a"), st(&s, "b")), (26, 1000));
}

#[test]
fn an_inner_random_player_has_a_tag_of_its_own() {
    let c = build(
        "state lit: bool = true;
    pub fn go() {
        let p = party.random();
        if lit { let p = party.random(); p.tell(\"in\"); p.tell(\"in again\"); }
        p.tell(\"out\");
        p.tell(\"out again\");
    }",
    );
    let mut chosen: Vec<&str> = c
        .pack
        .functions()
        .flat_map(|(_, f)| f.lines())
        .filter_map(|l| l.strip_prefix("tag @r add "))
        .collect();
    chosen.sort_unstable();
    assert_eq!(chosen, ["m.r.m.go.p", "m.r.m.go.p-2"]);
}
