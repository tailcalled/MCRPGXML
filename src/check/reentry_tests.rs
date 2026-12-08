//! Code that comes back to itself while it runs needs no policy unless it waits (no word means
//! `concurrent`); one with a result can only be `concurrent` (`check::reentry`, `check::policy`;
//! docs/proposals/script-ir.md, "Decisions").

use super::check_str;
use crate::syntax::diag::Severity;

/// Every error and warning of `src`, rendered (message, notes and labels).
fn diags(src: &str, severity: Severity) -> Vec<String> {
    let c = check_str(src);
    c.program
        .diagnostics
        .iter()
        .filter(|d| d.severity == severity)
        .map(|d| d.render(&c.program.sources))
        .collect()
}

fn errors(src: &str) -> Vec<String> {
    diags(src, Severity::Error)
}

/// The "changes nothing" warnings of `src`.
fn nothing_warnings(src: &str) -> Vec<String> {
    diags(src, Severity::Warning)
        .into_iter()
        .filter(|w| w.contains("changes nothing"))
        .collect()
}

/// The one error of `src`, which says every needle.
fn one_error(src: &str, needles: &[&str]) {
    let e = errors(src);
    assert_eq!(e.len(), 1, "{e:#?}");
    for n in needles {
        assert!(e[0].contains(n), "no {n:?} in\n{}", e[0]);
    }
}

/// `src` has no errors and no policy warnings.
fn fine(src: &str) {
    let e = errors(src);
    assert!(e.is_empty(), "{e:#?}");
    let w = nothing_warnings(src);
    assert!(w.is_empty(), "{w:#?}");
}

#[test]
fn direct_recursion_needs_no_policy() {
    let src = |p: &str| {
        format!(
            "component c() -> Prop {{ <lever on:use={{go}}/> fn go() {{ rec(3); }}
    {p} fn rec(k: int) {{ if k > 0 {{ rec(k - 1); }} }} }}"
        )
    };
    // No word: it runs `concurrent`. With one: no "changes nothing" warning (it does change
    // what the inner call does).
    for p in ["", "exclusive", "queued", "restarting", "concurrent"] {
        fine(&src(p));
    }
}

#[test]
fn a_one_shot_when_needs_no_policy() {
    // It comes back to itself through its own store to `done`, and never waits.
    fine(
        "component c() -> Prop { <lever on:use={go}/> state n: int = 0; state done: bool = false;
    fn go() { n += 1; }
    when n >= 3 && !done { done = true; party.say(\"Three.\"); } }",
    );
}

#[test]
fn waiting_code_without_a_policy_is_still_an_error() {
    // Recursion doesn't excuse it: `rec` waits, so it needs its word.
    one_error(
        "component c() -> Prop { <lever on:use={go}/> concurrent fn go() { rec(3); }
    fn rec(k: int) { wait 1s; if k > 0 { rec(k - 1); } } }",
        &[
            "`fn rec` can wait, so it may be started again while it runs",
            "it waits here",
            "`exclusive fn rec`: a call while one runs is ignored",
            "`concurrent fn rec`: every call runs at once",
        ],
    );
    // A `when` that waits, too.
    one_error(
        "component c() -> Prop { <lever on:use={go}/> state n: int = 0;
    fn go() { n += 1; }
    when n >= 3 { wait 1s; party.say(\"Three.\"); } }",
        &["`when` can wait"],
    );
}

#[test]
fn coming_back_through_a_when_needs_no_policy() {
    // `bump` sets `n`, which wakes the `when`, which calls `bump` again.
    for p in ["", "queued", "concurrent"] {
        fine(&format!(
            "component c() -> Prop {{ <lever on:use={{go}}/> state n: int = 0;
    fn go() {{ bump(); }}
    {p} fn bump() {{ n += 1; }}
    when n < 3 {{ bump(); }} }}"
        ));
    }
    // With a result it can only be `concurrent`: the error names the chain.
    one_error(
        "component c() -> Prop { <lever on:use={go}/> state n: int = 0;
    fn go() { let k: int = bump(); }
    exclusive fn bump() -> int { n += 1; return n; }
    when n < 3 { let k: int = bump(); } }",
        &[
            "`fn bump` comes back to itself while it runs and has a result, so it can only be `concurrent`",
            "`bump` sets `n`, which wakes `when n < 3`, which calls `bump`",
        ],
    );
}

#[test]
fn coming_back_through_an_emit_needs_no_policy() {
    // `a` calls `b` (in `valve`), which emits `turned`; the handler where the valve is placed
    // calls `a` again.
    let src = |p: &str, result: bool| {
        let (ret, give, take) = if result {
            (" -> int", " return 1;", "let k: int = ")
        } else {
            ("", "", "")
        };
        format!(
            "component valve() -> Prop {{ <lever on:use={{go}}/>
    fn go() {{ {take}a(); }}
    pub {p} fn a(){ret} {{ b();{give} }}
    fn b() {{ emit turned; }} }}
component works() {{ <area><valve ref=\"v\"/></area>
    on turned {{ {take}v.a(); }} }}"
        )
    };
    fine(&src("", false));
    fine(&src("exclusive", false));
    fine(&src("", true));
    one_error(
        &src("restarting", true),
        &[
            "`fn a` comes back to itself while it runs and has a result",
            "`a` calls `b`, which emits `turned`, handled by `on turned` of `works`, which calls `a`",
            "`restarting` would ignore, delay or stop the inner call",
        ],
    );
    // A binding where it is placed counts too.
    one_error(
        "component valve() -> Prop { <lever on:use={go}/> fn go() { let k: int = turn(); }
    pub exclusive fn turn() -> int { emit turned; return 1; } }
component works() { <area><valve ref=\"v\" on:turned={again}/></area>
    fn again(x: ref Prop) { let k: int = v.turn(); } }",
        &["`turn` emits `turned`, handled by `again` of `works`, which calls `turn`"],
    );
    // A binding on another placement doesn't: the valve's event never passes it, so a policy
    // on `turn` changes nothing.
    let w = nothing_warnings(
        "component valve() -> Prop { <lever on:use={turn}/> pub exclusive fn turn() { emit turned; } }
component gauge() -> Prop { <lever on:use={tick}/> fn tick() { emit turned; } }
component works() { <area><valve ref=\"v\"/><gauge on:turned={again}/></area>
    fn again(x: ref Prop) { v.turn(); } }",
    );
    assert_eq!(w.len(), 1, "{w:#?}");
    assert!(
        w[0].contains("`fn turn` never waits and never comes back to itself"),
        "{}",
        w[0]
    );
}

#[test]
fn a_function_with_a_result_that_comes_back_can_only_be_concurrent() {
    let src = |p: &str| {
        format!(
            "component c() -> Prop {{ <lever on:use={{go}}/> state n: int = 0;
    fn go() {{ n = fact(4); }}
    {p} fn fact(k: int) -> int {{ if k < 2 {{ return 1; }} return k * fact(k - 1); }} }}"
        )
    };
    for p in ["exclusive", "queued", "restarting"] {
        one_error(
            &src(p),
            &[
                "`fn fact` comes back to itself while it runs and has a result, so it can only be `concurrent`",
                "`fact` calls `fact`",
                &format!("`{p}` would ignore, delay or stop the inner call"),
            ],
        );
    }
    fine(&src("concurrent"));
    fine(&src(""));
}

#[test]
fn code_that_neither_waits_nor_comes_back_needs_no_policy() {
    // Calls that never come back, a store nothing watches, a `when` that doesn't call back,
    // an emit whose handler doesn't call back.
    fine(
        "component valve() -> Prop { <lever on:use={turn}/> state n: int = 0;
    fn turn() { step(); emit turned; }
    fn step() { n += 1; }
    when n > 2 { done(); }
    fn done() { party.say(\"Done.\"); } }
component works() { <area><valve/></area> state m: int = 0; on turned { m += 1; } }",
    );
    // And a policy there is a warning that says why it changes nothing.
    let w = nothing_warnings(
        "component c() -> Prop { <lever on:use={go}/> exclusive fn go() { party.say(\"Hi.\"); } }",
    );
    assert_eq!(w.len(), 1, "{w:#?}");
    assert!(
        w[0].contains(
            "`exclusive` changes nothing here: `fn go` never waits and never comes back to itself"
        ),
        "{}",
        w[0]
    );
}

#[test]
fn a_when_reached_through_a_let_and_a_param_counts() {
    // `lamp`'s `when` reads its param `lit`, given `row`'s state through a `let`; it emits
    // `glow`, whose handler in `row` calls `light`, which sets that state again.
    one_error(
        "component lamp(lit: bool) -> Prop { <lever/> when lit { emit glow; } }
component row() { <area><lamp lit={shown}/></area>
    state lit_up: bool = false;
    let shown: bool = lit_up;
    on glow { let k: bool = light(); }
    queued fn light() -> bool { lit_up = true; return true; } }",
        &[
            "`light` sets `lit_up`, which wakes `when lit` of `lamp`, which emits `glow`, handled by `on glow`, which calls `light`",
        ],
    );
}
