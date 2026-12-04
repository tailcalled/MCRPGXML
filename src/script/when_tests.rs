//! `when` blocks ([`super::when`]), run in the interpreter: a block runs each time its value
//! turns true, through assignments, reactive params and the inventory poll.

use super::sim::Sim;
use crate::check::check_str;
use crate::compile::{Compiled, compile};
use crate::syntax::diag::Severity;

fn build(src: &str) -> Compiled {
    let checked = check_str(src);
    assert_eq!(
        checked.errors(),
        0,
        "{}",
        checked.program.render_diagnostics()
    );
    match compile(&checked, 0) {
        Ok(c) => c,
        Err(d) => panic!(
            "build failed:\n{}",
            d.iter()
                .map(|d| d.render(&checked.program.sources))
                .collect::<String>()
        ),
    }
}

fn loaded(c: &Compiled) -> Sim {
    let mut s = Sim::new(&c.pack);
    s.join("alex");
    s.call("m:load", None);
    s
}

fn st(s: &Sim, name: &str) -> Option<i32> {
    s.score(&format!("#m.{name}"), "m.state")
}

fn pull(c: &Compiled, s: &mut Sim) {
    let h = c
        .report
        .handlers
        .iter()
        .find(|h| h.event == "use")
        .expect("a use handler");
    s.call(&h.function.to_string(), Some(0));
}

fn warnings(c: &Compiled) -> Vec<String> {
    c.diagnostics
        .iter()
        .filter(|d| d.severity == Severity::Warning)
        .map(|d| d.message.clone())
        .collect()
}

const GEM: &str = "component gem() { <emerald name=\"Gem\"><lore>\"Shiny.\"</lore></emerald> }\n";

/// A map `m` with one lever (`on:use={go}`), `members` and extra `markup` in its area.
fn map(members: &str, markup: &str) -> String {
    format!(
        "component m() {{
    <map title=\"T\">
        <area length={{20}}>
            <lever on:use={{go}}/>
            {markup}
        </area>
    </map>
    {members}
}}
"
    )
}

#[test]
fn a_when_block_runs_each_time_its_value_turns_true() {
    let c = build(&map(
        "state n: int = 0;
    state opened: int = 0;
    fn go() { n += 1; }
    pub fn reset() { n = 0; }
    when n >= 3 { opened += 1; }",
        "",
    ));
    assert!(warnings(&c).is_empty(), "{:?}", warnings(&c));
    let mut s = loaded(&c);
    pull(&c, &mut s);
    pull(&c, &mut s);
    assert_eq!(st(&s, "opened"), Some(0));
    pull(&c, &mut s);
    assert_eq!(st(&s, "opened"), Some(1), "turned true");
    pull(&c, &mut s);
    assert_eq!(
        st(&s, "opened"),
        Some(1),
        "still true: it doesn't run again"
    );
    s.call("m:m/reset", None);
    for _ in 0..3 {
        pull(&c, &mut s);
    }
    assert_eq!(st(&s, "opened"), Some(2), "false, then true again");
    // `/reload` keeps what it remembered: the block doesn't run again.
    s.call("m:load", None);
    assert_eq!(st(&s, "opened"), Some(2));
}

#[test]
fn a_value_that_holds_on_the_first_load_turns_true_then() {
    let c = build(&map(
        "state ready: bool = true;
    state ran: int = 0;
    fn go() { }
    when ready { ran += 1; }",
        "",
    ));
    let mut s = loaded(&c);
    assert_eq!(st(&s, "ran"), Some(1));
    s.call("m:load", None);
    assert_eq!(st(&s, "ran"), Some(1));
}

#[test]
fn a_component_reacts_to_its_reactive_param() {
    // A gate that opens once two levers are pulled: `open` reads the map's state.
    let c = build(
        &(map(
            "state pulled: int = 0;
    fn go() { pulled += 1; }",
            "<gate open={pulled >= 2}/>",
        ) + "component gate(open: bool) {
    <block:oak_fence_gate/>
    state opened: bool = false;
    when open { opened = true; party.say(\"The gate swings open.\"); }
}
"),
    );
    let mut s = loaded(&c);
    let opened = |s: &Sim| {
        s.scores
            .iter()
            .find(|((h, o), _)| h.ends_with("/gate.opened") && o == "m.state")
            .map(|(_, v)| *v)
    };
    pull(&c, &mut s);
    assert_eq!(opened(&s), Some(0));
    pull(&c, &mut s);
    assert_eq!(opened(&s), Some(1));
    assert!(s.said().iter().any(|l| l.contains("The gate swings open.")));
}

#[test]
fn a_when_reading_inventories_is_polled() {
    let c = build(&format!(
        "{}{GEM}",
        map(
            "state got: int = 0;
    fn go() { }
    when party.has(gem) { got += 1; }",
            ""
        )
    ));
    let mut s = loaded(&c);
    s.give(0, "gem", 1);
    assert_eq!(
        st(&s, "got"),
        Some(0),
        "checked the tick after the inventory changed"
    );
    s.run_ticks(1);
    assert_eq!(st(&s, "got"), Some(1));
    s.run_ticks(40);
    assert_eq!(st(&s, "got"), Some(1));
}

#[test]
fn a_when_block_may_wait() {
    let c = build(&map(
        "state n: int = 0;
    state after: int = 0;
    fn go() { n = 1; }
    concurrent when n == 1 { wait 1s; after = 1; }",
        "",
    ));
    let mut s = loaded(&c);
    pull(&c, &mut s);
    assert_eq!(st(&s, "after"), Some(0));
    s.run_ticks(25);
    assert_eq!(st(&s, "after"), Some(1));
}

#[test]
fn a_when_that_waits_does_what_its_policy_says() {
    let c = build(&map(
        "state n: int = 0;
    state solo: int = 0;
    state line: int = 0;
    fn go() { n = 1; n = 0; n = 1; n = 0; }
    exclusive when n == 1 { solo += 1; wait 1s; solo += 10; }
    queued when n == 1 { line = line * 10 + 1; wait 5t; line = line * 10 + 2; }",
        "",
    ));
    let mut s = loaded(&c);
    pull(&c, &mut s);
    s.run_ticks(25);
    assert_eq!(st(&s, "solo"), Some(11));
    assert_eq!(st(&s, "line"), Some(1212));
}

#[test]
fn each_element_of_a_for_member_has_its_own_when_to_wait_in() {
    let c = build(
        &(map(
            "state sum: int = 0;
    fn go() { for q in note.all { q.mark(); } }
    for q in note.all { exclusive when q.read { wait 1s; sum += 1; } }",
            "<note/><note/>",
        ) + "component note() { <record/> pub state read: bool = false; pub fn mark() { read = true; } }"),
    );
    let mut s = loaded(&c);
    pull(&c, &mut s);
    s.run_ticks(25);
    assert_eq!(st(&s, "sum"), Some(2));
}

#[test]
fn a_when_the_runtime_cant_observe_is_an_error() {
    let checked = check_str(&map(
        "fn go() { }
    state seen: int = 0;
    when party.any(near: cat, within: 5) { seen = 1; }",
        "<cat ref=\"cat\" ai={false} invulnerable/>",
    ));
    let errs: Vec<String> = checked
        .program
        .diagnostics
        .iter()
        .filter(|d| d.is_error())
        .map(|d| d.message.clone())
        .collect();
    assert_eq!(
        errs,
        [
            "this value depends on `party.any(near: ...)` (players moving), whose changes the runtime can't observe"
        ]
    );
}

// ----- `when value changes` ---------------------------------------------------------------

#[test]
fn a_when_changes_runs_on_each_change_and_only_then() {
    let c = build(&map(
        "state n: int = 0;
    state other: int = 0;
    state ran: int = 0;
    state seen: int = -1;
    fn go() { n += 1; }
    pub fn same() { n = n; }
    pub fn unrelated() { other += 1; }
    // Read twice: one assignment is still one change.
    when n * 2 + n changes { ran += 1; seen = n; }",
        "",
    ));
    assert!(warnings(&c).is_empty(), "{:?}", warnings(&c));
    let mut s = loaded(&c);
    assert_eq!(
        st(&s, "ran"),
        Some(0),
        "not on load: the value is its initial one"
    );
    pull(&c, &mut s);
    assert_eq!((st(&s, "ran"), st(&s, "seen")), (Some(1), Some(1)));
    pull(&c, &mut s);
    assert_eq!(
        (st(&s, "ran"), st(&s, "seen")),
        (Some(2), Some(2)),
        "each change"
    );
    s.call("m:m/same", None);
    assert_eq!(st(&s, "ran"), Some(2), "assigned, but the same value");
    s.call("m:m/unrelated", None);
    assert_eq!(st(&s, "ran"), Some(2), "something it doesn't read");
    // `/reload` remembers the last value.
    s.call("m:load", None);
    assert_eq!(st(&s, "ran"), Some(2));
}

#[test]
fn a_when_changes_runs_on_load_if_the_value_differs_from_its_initial_one() {
    let c = build(&map(
        "state n: int = 0;
    state ran: int = 0;
    fn go() { }
    when n changes { ran += 1; }",
        "",
    ));
    // A world whose `n` is already 4 before the pack first loads (its last value unset).
    let mut s = Sim::new(&c.pack);
    s.join("alex");
    s.set("#m.n", "m.state", 4);
    s.call("m:load", None);
    assert_eq!(st(&s, "ran"), Some(1));
    s.call("m:load", None);
    assert_eq!(st(&s, "ran"), Some(1));
}

#[test]
fn a_when_changes_watches_true_false_enum_and_real_values() {
    let c = build(&format!(
        "enum Mood {{ calm, grim, glad }}\n{}",
        map(
            "state lit: bool = false;
    state mood: Mood = Mood.calm;
    state level: real = 0.5;
    state a: int = 0;
    state b: int = 0;
    state d: int = 0;
    fn go() { lit = !lit; }
    pub fn grim() { mood = Mood.grim; }
    pub fn raise() { level += 0.25; }
    when lit changes { a += 1; }
    when mood changes { b += 1; }
    when level changes { d += 1; }",
            "",
        )
    ));
    let mut s = loaded(&c);
    pull(&c, &mut s);
    pull(&c, &mut s);
    assert_eq!(st(&s, "a"), Some(2), "turning true and turning false");
    s.call("m:m/grim", None);
    s.call("m:m/grim", None);
    assert_eq!(st(&s, "b"), Some(1));
    s.call("m:m/raise", None);
    assert_eq!(st(&s, "d"), Some(1));
}

#[test]
fn a_static_when_changes_runs_once_for_the_type() {
    let c = build(
        &(map("fn go() { counter.bump(); }", "<counter/><counter/>")
            + "component counter() {
    <block:stone/>
    static state total: int = 0;
    static state changed: int = 0;
    pub static fn bump() { total += 1; }
    static when total changes { changed += 1; }
}
"),
    );
    let mut s = loaded(&c);
    pull(&c, &mut s);
    pull(&c, &mut s);
    assert_eq!(
        s.score("#static/counter.changed", "m.state"),
        Some(2),
        "once per change, not once per instance"
    );
}

#[test]
fn a_when_changes_on_something_unobservable_or_not_a_score_is_an_error() {
    let errs = |members: &str| -> Vec<String> {
        check_str(&map(members, ""))
            .program
            .diagnostics
            .iter()
            .filter(|d| d.is_error())
            .map(|d| d.message.clone())
            .collect()
    };
    let e = errs(
        "fn go() { }
    when party.size() changes { }",
    );
    assert_eq!(e.len(), 1, "{e:?}");
    assert!(
        e[0].starts_with("this value depends on `party.size()`")
            && e[0].ends_with("whose changes the runtime can't observe"),
        "{e:?}"
    );
    assert_eq!(
        errs(
            "fn go() { }
    let t: text = \"a\";
    when t changes { }"
        ),
        ["`when ... changes` watches a number, a true/false or an enum value, found `text`"]
    );
}
