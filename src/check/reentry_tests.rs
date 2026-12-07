//! Code that comes back to itself while it runs needs a policy (`check::reentry`,
//! `check::policy`; docs/proposals/script-ir.md, "Decisions").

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
    let w: Vec<String> = diags(src, Severity::Warning)
        .into_iter()
        .filter(|w| w.contains("changes nothing"))
        .collect();
    assert!(w.is_empty(), "{w:#?}");
}

const FOUR_WORDS: [&str; 4] = [
    "`exclusive fn rec`: a call while one runs is ignored",
    "`queued fn rec`: a call waits for the running one to end",
    "`restarting fn rec`: a call cancels the running one",
    "`concurrent fn rec`: every call runs at once",
];

#[test]
fn direct_recursion_needs_a_policy() {
    let src = |p: &str| {
        format!(
            "component c() -> Prop {{ <lever on:use={{go}}/> fn go() {{ rec(3); }}
    {p} fn rec(k: int) {{ if k > 0 {{ rec(k - 1); }} }} }}"
        )
    };
    let mut needles = vec![
        "`fn rec` can come back to itself while it runs, so its calls can overlap",
        "its calls can overlap: `rec` calls `rec`",
        "main.rml:2:34: calls `rec`",
    ];
    needles.extend(FOUR_WORDS);
    one_error(&src(""), &needles);
    // With one, no error, and no "changes nothing" warning (the old false warning).
    for p in ["exclusive", "queued", "restarting", "concurrent"] {
        fine(&src(p));
    }
}

#[test]
fn coming_back_through_a_when_needs_a_policy() {
    // `bump` sets `n`, which wakes the `when`, which calls `bump` again.
    let src = |p: &str| {
        format!(
            "component c() -> Prop {{ <lever on:use={{bump}}/> state n: int = 0;
    {p} fn bump() {{ n += 1; }}
    concurrent when n < 3 {{ bump(); }} }}"
        )
    };
    one_error(
        &src(""),
        &[
            "`fn bump` can come back to itself",
            "`bump` sets `n`, which wakes `when n < 3`, which calls `bump`",
            "`exclusive fn bump`",
            "`concurrent fn bump`",
        ],
    );
    fine(&src("queued"));
    // The `when` comes back to itself too: without its word it is an error of its own.
    let e = errors(
        "component c() -> Prop { <lever on:use={bump}/> state n: int = 0;
    concurrent fn bump() { n += 1; }
    when n < 3 { bump(); } }",
    );
    assert_eq!(e.len(), 1, "{e:#?}");
    assert!(e[0].contains("`when` can come back to itself"), "{}", e[0]);
    assert!(
        e[0].contains("`when n < 3` calls `bump`, which sets `n`, which wakes `when n < 3`"),
        "{}",
        e[0]
    );
}

#[test]
fn coming_back_through_an_emit_needs_a_policy() {
    // `a` calls `b` (in `valve`), which emits `turned`; the handler where the valve is placed
    // calls `a` again.
    let src = |p: &str| {
        format!(
            "component valve() -> Prop {{ <lever on:use={{a}}/>
    pub {p} fn a() {{ b(); }}
    concurrent fn b() {{ emit turned; }} }}
component works() {{ <area><valve ref=\"v\"/></area>
    concurrent on turned {{ v.a(); }} }}"
        )
    };
    one_error(
        &src(""),
        &[
            "`fn a` can come back to itself",
            "`a` calls `b`, which emits `turned`, handled by `on turned` of `works`, which calls `a`",
        ],
    );
    fine(&src("exclusive"));
    // A binding where it is placed counts too.
    let e = errors(
        "component valve() -> Prop { <lever on:use={turn}/> pub fn turn() { emit turned; } }
component works() { <area><valve ref=\"v\" on:turned={again}/></area>
    fn again(x: ref Prop) { v.turn(); } }",
    );
    assert_eq!(e.len(), 2, "{e:#?}");
    assert!(
        e[0].contains("`fn turn` can come back to itself"),
        "{}",
        e[0]
    );
    assert!(
        e[0].contains("`turn` emits `turned`, handled by `again` of `works`, which calls `turn`"),
        "{}",
        e[0]
    );
    assert!(
        e[1].contains("`fn again` can come back to itself"),
        "{}",
        e[1]
    );
    // A binding on another placement doesn't: the valve's event never passes it.
    fine(
        "component valve() -> Prop { <lever on:use={turn}/> pub fn turn() { emit turned; } }
component gauge() -> Prop { <lever on:use={tick}/> fn tick() { emit turned; } }
component works() { <area><valve ref=\"v\"/><gauge on:turned={again}/></area>
    fn again(x: ref Prop) { v.turn(); } }",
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
    one_error(
        &src(""),
        &[
            "`fn fact` can come back to itself",
            "`concurrent fn fact`: every call runs at once",
            "it has a result, so it can only be `concurrent`",
        ],
    );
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
}

#[test]
fn nothing_that_overlaps_needs_no_policy() {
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
    let w: Vec<String> = diags(
        "component c() -> Prop { <lever on:use={go}/> exclusive fn go() { party.say(\"Hi.\"); } }",
        Severity::Warning,
    )
    .into_iter()
    .filter(|w| w.contains("changes nothing"))
    .collect();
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
    let e = errors(
        "component lamp(lit: bool) -> Prop { <lever/> concurrent when lit { emit glow; } }
component row() { <area><lamp lit={shown}/></area>
    state lit_up: bool = false;
    let shown: bool = lit_up;
    concurrent on glow { light(); }
    fn light() { lit_up = true; } }",
    );
    assert_eq!(e.len(), 1, "{e:#?}");
    assert!(
        e[0].contains("`light` sets `lit_up`, which wakes `when lit` of `lamp`, which emits `glow`, handled by `on glow`, which calls `light`"),
        "{}",
        e[0]
    );
}
