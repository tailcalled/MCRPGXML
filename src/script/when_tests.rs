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
    when n == 1 { wait 1s; after = 1; }",
        "",
    ));
    let mut s = loaded(&c);
    pull(&c, &mut s);
    assert_eq!(st(&s, "after"), Some(0));
    s.run_ticks(25);
    assert_eq!(st(&s, "after"), Some(1));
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
            "this value depends on `party.any(near: cat, within: 5)` (players moving), whose changes the runtime can't observe"
        ]
    );
}
