//! Reactive sources, checked ([`super::sources`]): every source kind a value that follows the
//! state may read, the "can't observe" error, and the purity check naming the statement.

use crate::check::{Checked, check_str};

fn errors(c: &Checked) -> Vec<String> {
    c.program
        .diagnostics
        .iter()
        .filter(|d| d.is_error())
        .map(|d| d.render(&c.program.sources))
        .collect()
}

/// A map with a boss, a yard and `markup` in its area, and `members`.
fn map(members: &str, markup: &str) -> String {
    format!(
        "component m() {{
    <map title=\"T\">
        <area ref=\"yard\" length={{24}}>
            <lever on:use={{go}}/>
            <zombie ref=\"boss\" name=\"Boss\" max_health={{20}}/>
            {markup}
        </area>
    </map>
    state lit: int = 0;
    state level: real = 0.0;
    fn go() {{ lit += 1; }}
    {members}
}}
"
    )
}

fn no_errors(members: &str, markup: &str) {
    let c = check_str(&map(members, markup));
    let errs = errors(&c);
    assert!(errs.is_empty(), "unexpected errors:\n{}", errs.join("\n"));
}

/// Exactly one error, containing every needle.
fn one_error(members: &str, markup: &str, needles: &[&str]) -> String {
    let c = check_str(&map(members, markup));
    let errs = errors(&c);
    assert_eq!(
        errs.len(),
        1,
        "expected one error, got:\n{}",
        errs.join("\n")
    );
    for n in needles {
        assert!(errs[0].contains(n), "missing `{n}` in:\n{}", errs[0]);
    }
    errs[0].clone()
}

#[test]
fn every_source_kind_may_be_watched() {
    // State, inventories, an entity's fields, who is in a place, a pure function, a draw
    // compared at runtime: in a reactive `{% if %}`, a re-applied attribute and a `when`.
    for cond in [
        "lit > 2",
        "party.has(emerald)",
        "party.count(emerald) >= 3",
        "boss.alive",
        "boss.health < 10",
        "party.inside(yard).size() > 0",
        "twice() > 3",
        "chance(level)",
    ] {
        no_errors(
            "fn twice() -> int { let n = lit * 2; return n; }",
            &format!("{{% if {cond} %}}<fox/>{{% endif %}}"),
        );
        no_errors(
            "fn twice() -> int { let n = lit * 2; return n; }",
            &format!("<cat name={{if {cond} {{ \"A\" }} else {{ \"B\" }}}} ai={{false}}/>"),
        );
        no_errors(
            &format!(
                "fn twice() -> int {{ let n = lit * 2; return n; }}
    state seen: int = 0;
    when {cond} {{ seen += 1; }}"
            ),
            "",
        );
    }
}

#[test]
fn a_read_the_runtime_cant_observe_is_an_error() {
    for (cond, what) in [
        (
            "party.any(near: boss, within: 5)",
            "`party.any(near: ...)` (players moving)",
        ),
        (
            "boss.room == boss.room",
            "`.room` of an entity element (where it is now",
        ),
        (
            "party.size() > 1",
            "`party.size()` (players joining and leaving)",
        ),
    ] {
        let e = one_error(
            "",
            &format!("{{% if {cond} %}}<fox/>{{% endif %}}"),
            &[
                &format!("this value depends on {what}"),
                "whose changes the runtime can't observe",
                "note: a value that follows the state",
            ],
        );
        assert!(e.contains("main.rml:"), "{e}");
    }
    // In a `when`, and through a pure function.
    one_error(
        "state seen: int = 0;
    when player?.holds(emerald) == true { seen += 1; }",
        "",
        &["this value depends on `player.holds(...)` (switching the selected hotbar slot)"],
    );
    one_error(
        "fn near() -> bool { return party.any(near: boss, within: 5); }",
        "{% if near() %}<fox/>{% endif %}",
        &["this value depends on `party.any(near: ...)` (players moving) (in `near`)"],
    );
}

#[test]
fn an_impure_function_in_a_reactive_value_is_an_error_naming_the_statement() {
    for (body, what) in [
        (
            "lit += 1; return lit;",
            "assigns the state `lit`: `lit += 1;`",
        ),
        ("wait 1s; return lit;", "waits: `wait 1s;`"),
        (
            "party.say(\"hi\"); return lit;",
            "runs `party.say(...)`: `party.say(\"hi\");`",
        ),
        (
            "if chance(0.5) { return 1; } return lit;",
            "draws at random each call (`chance(0.5)`)",
        ),
        ("emit lit_up; return lit;", "emits `lit_up`: `emit lit_up;`"),
    ] {
        one_error(
            &format!("concurrent fn count() -> int {{ {body} }}"),
            "{% if count() > 1 %}<fox/>{% endif %}",
            &[
                &format!("this value calls `count()`, which isn't pure: it {what}"),
                "note: a function in a value that follows the state",
            ],
        );
    }
    // Through a function it calls.
    one_error(
        "concurrent fn count() -> int { return bump(); }
    fn bump() -> int { lit += 1; return lit; }",
        "{% if count() > 1 %}<fox/>{% endif %}",
        &[
            "this value calls `count()`, which isn't pure: it assigns the state `lit`: `lit += 1;` (in `bump`, which it calls)",
        ],
    );
    // In a `when`.
    one_error(
        "fn count() -> int { lit += 1; return lit; }
    state seen: int = 0;
    when count() > 3 { seen += 1; }",
        "",
        &["this value calls `count()`, which isn't pure: it assigns the state `lit`"],
    );
}

#[test]
fn functions_run_when_the_map_is_compiled_are_not_reads() {
    // No state read, arguments known: run by expansion, whatever it does with randomness.
    no_errors(
        "fn coin(p: real) -> bool { return chance(p); }",
        "{% if coin(0.5) %}<fox/>{% endif %}",
    );
    // A local assigned in a pure function is fine; so is a library's compile-time check.
    no_errors(
        "fn sum() -> int { let n = 0; n += lit; if n < 0 { error(\"negative\"); } return n; }",
        "{% if sum() > 1 %}<fox/>{% endif %}",
    );
}

#[test]
fn values_decided_at_a_moment_or_in_handlers_are_not_watched() {
    // A drop's `{% if %}` is decided at the death; runtime code reads what it likes.
    no_errors(
        "fn hello() { if party.any(near: boss, within: 5) { lit += 1; } }",
        "<husk ai={false}>{% if party.any(near: boss, within: 5) %}<drop share=\"one\"><emerald/></drop>{% endif %}</husk>",
    );
}
