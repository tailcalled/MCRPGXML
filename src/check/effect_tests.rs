//! A check on a value that others may change (a component's param or state) holds until the next
//! side effect (docs/CHECKER.md, "Optional values"; `flow`).

use super::check_str;

/// `m` with an optional param `n`, an optional state `s`, a param that is one of two records, and
/// `go` with `body`; functions with and without side effects to call.
fn src(body: &str) -> String {
    format!(
        "component m() {{
    <map title=\"T\"><area>
        <gauge n={{3}} r={{one}}/>
        <one ref=\"one\"/><two/>
    </area></map>
}}
component one() {{ <record/> pub fn hi() {{ }} }}
component two() {{ <record/> pub fn ho() {{ }} }}
component gauge(n: int?, r: ref one | ref two) {{
    <block:lever/>
    state s: int? = none;
    state y: int = 0;
    state c: bool = false;
    pub concurrent fn go(f: int?) {{ let l: int? = f; let k = 0; {body} }}
    pub fn double(k: int) -> int {{ return twice(k) + y; }}
    fn bump() -> int {{ y += 1; return y; }}
    fn bump_deep() -> int {{ return 1 + bump(); }}
    concurrent fn pause() {{ wait 1s; }}
    // Declared after `go`, so its body is checked later.
    fn twice(k: int) -> int {{ let t = k; t = t * 2; return t; }}
}}"
    )
}

fn errors(body: &str) -> Vec<String> {
    let c = check_str(&src(body));
    c.program
        .diagnostics
        .iter()
        .filter(|d| d.is_error())
        .map(|d| d.render(&c.program.sources))
        .collect()
}

/// A side effect after the check, and how it reads in the error (`LOOP`: as one in a loop).
const EFFECTS: &[(&str, &str)] = &[
    ("wait 2s;", "wait 2s;"),
    ("wait until c;", "wait until c;"),
    ("y = 1;", "y = 1;"),
    ("emit rang;", "emit rang;"),
    ("\"Voice\": \"Hi.\";", "\"Voice\": \"Hi.\";"),
    ("party.say(\"Hi.\");", "party.say(\"Hi.\");"),
    ("bump();", "bump()"),
    ("k = bump_deep();", "bump_deep()"),
    ("pause();", "pause()"),
    ("fork pause();", "pause()"),
    ("if c { y = 2; }", "y = 2;"),
    ("if c { k = 1; } else if bump() > 2 { k = 2; }", "bump()"),
    ("for i in 0..2 { k += bump(); }", "LOOP"),
    ("parallel { pause(); }", "pause()"),
    (
        "choose { \"A\" => { k = 1; }, }",
        "choose { \"A\" => { k = 1; }, }",
    ),
];

#[test]
fn a_side_effect_ends_a_check_on_a_param_or_state() {
    for (effect, shown) in EFFECTS {
        for x in ["n", "s"] {
            for body in [
                format!("if {x} != none {{ {effect} k = {x} + 1; }}"),
                format!("if {x} == none {{ return; }} {effect} k = {x} + 1;"),
            ] {
                let e = errors(&body);
                assert_eq!(e.len(), 1, "{body}\n{e:#?}");
                let shown = match *shown {
                    "LOOP" => format!(
                        "`{x}` was checked before the loop, but the loop runs `bump()` (line 14)"
                    ),
                    shown => format!(
                        "`{x}` was checked above, but `{shown}` (line 14) came after the check"
                    ),
                };
                for want in [
                    "can't combine `int?` and `int`".to_string(),
                    shown,
                    format!("`let m = {x};`"),
                ] {
                    assert!(e[0].contains(&want), "{body}\nno {want:?} in\n{}", e[0]);
                }
            }
        }
        // Locals and the function's own params are copies.
        for x in ["l", "f"] {
            let e = errors(&format!("if {x} != none {{ {effect} k = {x} + 1; }}"));
            assert!(e.is_empty(), "{x}, {effect}: {e:#?}");
        }
        // So is what the error suggests.
        let e = errors(&format!(
            "let m = s; if m != none {{ {effect} k = m + 1; }}"
        ));
        assert!(e.is_empty(), "{effect}: {e:#?}");
    }
}

#[test]
fn a_check_holds_while_nothing_has_a_side_effect() {
    for x in ["n", "s"] {
        for body in [
            "if X != none { k = X + 1; }",
            "if X == none { return; } k = X + 1;",
            "if X == none { y = 1; return; } k = X + 1;",
            "if X != none && X > 2 { k = X; }",
            "if X == none || X > 2 { return; } k = X;",
            // Pure calls (through functions checked later), locals, reads, random draws.
            "if X != none { k = double(X); k = twice(k); let z = X; z += 1; k = X + z; }",
            "if X != none { let r = 1~6; if chance(0.5) { k = X + r; } }",
            "if X != none { if player?.has(emerald) == true { k = X; } }",
            "if X != none { for i in 0..3 { k += X; } k = X; }",
            // The value that is assigned is computed before the assignment.
            "if X != none { y = X + 1; }",
            "if X != none { k = X + bump(); }",
            // Checked again after it, or in the loop.
            "if X != none { wait 1s; if X != none { k = X; } }",
            "if X != none { y = 1; k = X ?? 0; }",
            "while X != none { k = X; wait 1s; }",
            "for i in 0..2 { if X != none { k = X; wait 1s; } }",
            // In the branch that doesn't go on, or in another one.
            "if X == none { wait 1s; return; } k = X;",
            "if X != none { if c { y = 1; return; } k = X; }",
            "if X != none { if c { y = 1; } else { k = X; } }",
        ] {
            let body = body.replace('X', x);
            let e = errors(&body);
            assert!(e.is_empty(), "{body}\n{e:#?}");
        }
    }
    // The state itself: what is assigned isn't known, its value is computed first.
    assert!(errors("if s != none { s = s + 1; }").is_empty());
    assert_eq!(errors("if s != none { s = none; k = s; }").len(), 1);
}

#[test]
fn a_side_effect_inside_an_expression_or_a_condition_ends_it_there() {
    for body in [
        "if n != none && bump() > 1 && n > 2 { k = 1; }",
        "if n != none { k = bump() + n; }",
        "if n != none && bump() > 1 { k = n; }",
        "if n == none || bump() > 1 { return; } k = n;",
        "if n != none { while bump() > 1 { k = n; } }",
        "if n != none { while k < 2 { k += n; wait 1s; } }",
        "if n != none { wait until n > 2; }",
        "if n != none { for i in 0..2 { if c { y = n; } } }",
    ] {
        let e = errors(body);
        assert_eq!(e.len(), 1, "{body}\n{e:#?}");
    }
    // In a loop the check was made before.
    let e = errors("if n != none { while k < 2 { k += n; wait 1s; } }");
    assert!(
        e[0].contains("`n` was checked before the loop, but the loop runs `wait 1s;` (line 14)"),
        "{}",
        e[0]
    );
    // But a check after the effect in the same condition holds.
    assert!(errors("if bump() > 1 && n != none { k = n; }").is_empty());
}

#[test]
fn what_an_element_is_ends_the_same_way() {
    assert!(errors("if r is ref one { r.hi(); }").is_empty());
    let e = errors("if r is ref one { y = 1; r.hi(); }");
    assert_eq!(e.len(), 1, "{e:#?}");
    assert!(
        e[0].contains("`r` was checked above, but `y = 1;` (line 14)")
            && e[0].contains("let m = r;"),
        "{}",
        e[0]
    );
    assert!(errors("let m = r; if m is ref one { y = 1; m.hi(); }").is_empty());
}

/// Templating and `build` run when the map is compiled: nothing changes in between.
#[test]
fn compile_time_code_keeps_its_checks() {
    let c = check_str(
        "component m() { <map title=\"T\"><area><post h={3}/></area></map> }
component post(h: int?) -> Prop {
    fn build(box: Box) {
        if h != none {
            box.set(0, 0, 0, \"stone\");
            box.set(0, h, 0, \"stone\");
            cap(box);
            for y in 0..h { box.set(1, y, 0, \"stone\"); box.set(2, h - y, 0, \"stone\"); }
        }
    }
    fn cap(box: Box) {
        if h == none { return; }
        box.set(0, h + 1, 0, \"stone\");
        box.set(0, h + 2, 0, \"stone\");
    }
}",
    );
    assert_eq!(c.errors(), 0, "{}", c.program.render_diagnostics());
}
