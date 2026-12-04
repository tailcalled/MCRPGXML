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
    pub concurrent fn go() { by_let(5); by_loop(5); by_wait(5); }
    fn by_let(x: int) { if lit { let x = 9; a += x; } a += x; }
    fn by_loop(x: int) { for x in 0..2 { b += 10; } b += x; }
    concurrent fn by_wait(x: int) { if lit { let x = 9; wait 1s; c += x; } c += x; }",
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

#[test]
fn an_optional_local_given_a_plain_number_works_like_any_optional() {
    let mut s = loaded(
        "state n: int = 5;
    state a: int = 0;
    state b: int = 0;
    state there: bool = false;
    state gone: bool = false;
    state five: bool = false;
    state after: int = 0;
    state back: int = 0;
    state narrow: int = 0;
    pub fn go() {
        let x: int? = n;
        a = x ?? 7;
        let k: int? = 4;
        b = k ?? 7;
        there = x != none;
        five = x == 5;
        if x != none { narrow = x * 2 + 1; }
        x = none;
        gone = x == none;
        after = x ?? 7;
        x = n + 1;
        back = x ?? 7;
    }",
    );
    s.call("m:m/go", Some(0));
    assert_eq!((st(&s, "a"), st(&s, "b")), (5, 4));
    assert_eq!((st(&s, "there"), st(&s, "five")), (1, 1));
    assert_eq!(st(&s, "narrow"), 11);
    assert_eq!((st(&s, "gone"), st(&s, "after")), (1, 7));
    assert_eq!(st(&s, "back"), 6);
}

#[test]
fn an_optional_local_is_assigned_from_optionals_and_kept_over_a_wait() {
    let mut s = loaded(
        "state a: int = 0;
    state b: int = 0;
    state c: int = 0;
    state gone: bool = false;
    state same: bool = false;
    pub concurrent fn go() {
        let x: int? = none;
        let y: int? = 5;
        // Reads what it writes.
        x = x ?? y;
        a = x ?? 7;
        same = x == y;
        wait 1s;
        b = x ?? 7;
        x = none;
        wait 1s;
        gone = x == none;
        // Both are none, then one is.
        y = none;
        if x == y { c += 1; }
        x = 5;
        if x == y { c += 10; }
        if x != y { c += 100; }
    }",
    );
    s.call("m:m/go", Some(0));
    assert_eq!((st(&s, "a"), st(&s, "same")), (5, 1));
    s.run_ticks(21);
    assert_eq!((st(&s, "b"), st(&s, "gone")), (5, 0));
    s.run_ticks(21);
    assert_eq!((st(&s, "gone"), st(&s, "c")), (1, 101));
}

#[test]
fn optional_reals_widen_and_bools_keep_their_presence() {
    let mut s = loaded(
        "state r: real = 0.0;
    state q: real = 0.0;
    state w: real = 0.0;
    state b: bool = false;
    state c: bool = false;
    pub fn go() {
        let x: real? = 2;
        r = x ?? 0.5;
        x = 3;
        q = x ?? 0.5;
        let i: int? = 4;
        w = i ?? 0.5;
        let t: bool? = none;
        b = t ?? true;
        // The value written is the old presence.
        t = false;
        t = t != none;
        c = t ?? false;
    }",
    );
    s.call("m:m/go", Some(0));
    assert_eq!((st(&s, "r"), st(&s, "q"), st(&s, "w")), (200, 300, 400));
    assert_eq!((st(&s, "b"), st(&s, "c")), (1, 1));
}

#[test]
fn an_optional_number_is_passed_on() {
    let mut s = loaded(
        "state n: int = 5;
    state a: int = 0;
    state b: int = 0;
    state c: int = 0;
    state d: int = 0;
    state e: int = 0;
    fn plain(v: int) { a += v; }
    fn maybe(v: int?) { b = b * 10 + (v ?? 9); }
    fn value(v: int?) -> int { return v ?? 9; }
    concurrent fn later(v: int?) { wait 1s; c = c * 10 + (v ?? 9); }
    fn shadows(v: int?, go: bool) { if go { let v: int? = none; e += v ?? 1; } e += v ?? 100; }
    pub concurrent fn go() {
        let x: int? = n;
        let y: int? = none;
        plain(x?); plain(y?); plain(x ?? 1);
        maybe(x); maybe(y); maybe(none); maybe(3);
        d = value(x) * 10 + value(y);
        shadows(x, true);
        later(x); later(y);
    }",
    );
    s.call("m:m/go", Some(0));
    assert_eq!((st(&s, "a"), st(&s, "b")), (10, 5993));
    assert_eq!((st(&s, "d"), st(&s, "e")), (59, 6));
    s.run_ticks(45);
    assert_eq!(st(&s, "c"), 59);
}

#[test]
fn a_narrowed_optional_is_a_number_everywhere() {
    let mut s = loaded(
        "state n: int = 5;
    state lit: bool = true;
    state a: int = 0;
    state b: int = 0;
    state c: int = 0;
    state big: bool = false;
    pub fn go() {
        let x: int? = n;
        if x == none { return; }
        a = -x;
        b = if lit { x } else { 0 };
        big = x > 4 && 10 - x >= x;
        let y = x;
        y += 1;
        c = y;
        player?.tell(\"x is {x}\");
    }",
    );
    s.call("m:m/go", Some(0));
    assert_eq!((st(&s, "a"), st(&s, "b"), st(&s, "c")), (-5, 5, 6));
    assert_eq!(st(&s, "big"), 1);
    assert!(
        s.said().iter().any(|l| l == "alex: x is 5"),
        "{:?}",
        s.said()
    );
}

#[test]
fn a_value_reading_an_optional_local_follows_both_sides() {
    // What `shown()` reads is found by walking it: the fallback's state is one of them.
    let mut s = loaded(
        "state n: int = 5;
    state d: int = 1;
    state seen: int = 0;
    fn shown() -> int { let x: int? = n; if n == 0 { x = none; } return x ?? d; }
    when shown() changes { seen = shown(); }
    pub fn clear() { n = 0; }
    pub fn other() { d = 8; }",
    );
    s.run_ticks(2);
    s.call("m:m/clear", Some(0));
    s.run_ticks(2);
    assert_eq!(st(&s, "seen"), 1);
    s.call("m:m/other", Some(0));
    s.run_ticks(2);
    assert_eq!(st(&s, "seen"), 8);
}

#[test]
fn an_optional_checked_by_a_loop_s_condition_is_assigned_from_itself() {
    let mut s = loaded(
        "state sum: int = 0;
    state left: int = 0;
    pub fn go() {
        let x: int? = 1;
        while x != none {
            sum += x;
            if x >= 4 { x = none; } else { x = x + 1; }
        }
        left = x ?? 100;
    }",
    );
    s.call("m:m/go", None);
    assert_eq!((st(&s, "sum"), st(&s, "left")), (10, 100));
}

#[test]
fn two_calls_of_one_function_keep_their_results_apart() {
    // Both results are in the same score, so the first must be copied before the second call.
    let mut s = loaded(
        "state a: int = 0;
    state b: bool = true;
    state c: bool = false;
    state n: int = 1;
    state d: int = 0;
    fn twice(x: int) -> int { return x * 2; }
    fn bump() -> int { n += 10; return n; }
    fn pair(x: int, y: int) { a = x * 100 + y; }
    pub fn go() {
        pair(twice(1), twice(2));
        b = twice(1) == twice(2);
        c = twice(1) < twice(2);
        // A state read before the call that changes it.
        if n < bump() { d = 1; }
        player?.tell(\"{twice(3)} {twice(4)}\");
    }",
    );
    s.call("m:m/go", Some(0));
    assert_eq!(st(&s, "a"), 204);
    assert_eq!((st(&s, "b"), st(&s, "c"), st(&s, "d")), (0, 1, 1));
    assert!(s.said().iter().any(|l| l == "alex: 6 8"), "{:?}", s.said());
}

/// What the checker accepts of a param that follows the state (docs/CHECKER.md, "Until a side
/// effect"): the value now while nothing has changed it, the copy after that.
#[test]
fn a_checked_param_that_changes_is_read_now_and_its_copy_stays() {
    let c = check_str(
        "component m() {
    <map title=\"T\"><area length={20}><gauge ref=\"g\" n={level}/></area></map>
    state level: int = 5;
    pub concurrent fn go() { g.read(); level = 1; }
}
component gauge(n: int?) {
    <block:lever/>
    pub state now: int = 0;
    pub state later: int = 0;
    pub concurrent fn read() {
        if n != none && n > 2 { now = n * 10; }
        let m = n;
        if m != none { wait 1s; later = m; }
    }
}",
    );
    assert_eq!(c.errors(), 0, "{}", c.program.render_diagnostics());
    let c = compile(&c, 0).unwrap_or_else(|d| panic!("{d:?}"));
    assert!(c.diagnostics.is_empty(), "{:?}", c.diagnostics);
    let mut s = Sim::new(&c.pack);
    s.join("alex");
    s.call("m:load", None);
    s.call("m:m/go", Some(0));
    s.run_ticks(25);
    let g = |s: &Sim, n: &str| s.score(&format!("#m/map/area/g.{n}"), "m.state");
    assert_eq!(
        (st(&s, "level"), g(&s, "now"), g(&s, "later")),
        (1, Some(50), Some(5))
    );
}

/// State that may be none is checked like any optional, but the runtime can't hold it yet: what
/// reads it is left out with a warning, the rest runs.
#[test]
fn an_optional_state_is_left_out_with_a_warning() {
    let c = build(
        "state t: int? = none;
    state y: int = 0;
    state done: int = 0;
    pub fn go() {
        if t != none { y = t + 1; } else { y = 7; }
        done += 1;
    }",
    );
    let w: Vec<&String> = c.diagnostics.iter().map(|d| &d.message).collect();
    assert!(
        w.iter()
            .any(|m| m.contains("isn't supported at runtime yet")),
        "{w:?}"
    );
    let mut s = Sim::new(&c.pack);
    s.join("alex");
    s.call("m:load", None);
    s.call("m:m/go", Some(0));
    assert_eq!((st(&s, "y"), st(&s, "done")), (0, 1), "{w:?}");
}
