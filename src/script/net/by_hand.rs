//! Tests the kept programs can't hold, because they need a world around them (an entity, a
//! spawner, a dialog screen): the remaining bugs of docs/proposals/script-ir.md, section 1.2.

use super::once_rewritten;
use super::poison::Poison;
use crate::check::check_str;
use crate::compile::{Choices, Options, compile_opts};
use crate::script::sim::Sim;

/// The map `m` with `markup` in its area and `members`, loaded with poison (a first load, a tick
/// later), Alex online.
fn loaded(markup: &str, members: &str, choices: Choices) -> Sim {
    let ck = check_str(&format!(
        "component m() {{ <map title=\"T\"><area length={{20}}>{markup}</area></map> {members} }}"
    ));
    assert_eq!(ck.errors(), 0, "{}", ck.program.render_diagnostics());
    let opts = Options {
        choices,
        ..Options::default()
    };
    let c = compile_opts(&ck, 0, &opts).expect("the map compiles");
    let ex = crate::expand::expand_map(&ck, 0);
    let mut s = Sim::new(&c.pack);
    s.poison = Some(Poison::new(&ck, ex.root.as_ref().unwrap(), 0));
    s.join("alex");
    // A first load, then a tick: the world is there and what the load starts has run.
    s.first_load("m:load", 1);
    s.run_ticks(1);
    s
}

fn st(s: &Sim, name: &str) -> Option<i32> {
    s.score(&format!("#m.{name}"), "m.state")
}

/// Bug 4: an initial value that calls a function while a temporary holds its left side.
#[test]
fn initial_values_keep_what_they_computed_over_a_call() {
    once_rewritten("initial values over a call", || {
        let s = loaded(
            "",
            "state a: int = 5;
             state b: int = a * 2 + twice(a * 3) * (a + 1);
             fn twice(n: int) -> int { let m = n * 2 + 0 * (n + 1); return m; }",
            Choices::Chat,
        );
        assert_eq!(st(&s, "b"), Some(5 * 2 + 30 * 6));
    });
}

/// Bug 7: a `choose` in a branch shows the line said before the `if` as its dialog's title, not
/// one that comes after it.
#[test]
fn a_dialog_is_titled_by_the_line_before_it() {
    once_rewritten("the dialog's title", || {
        let mut s = loaded(
            "<villager ref=\"ann\" name=\"Ann\" ai={false} invulnerable={true}/><villager ref=\"tom\" name=\"Tom\" ai={false} invulnerable={true}/>",
            "state picked: int = 0;
             state asks: bool = true;
             pub exclusive fn go() {
                 ann: \"Before.\";
                 if asks { choose { \"Yes\" => picked = 1, \"No\" => picked = 2, } }
                 tom: \"After.\";
             }",
            Choices::Dialog,
        );
        s.call("m:m/go", Some(0));
        s.run_ticks(60);
        let shown = s.log.iter().find(|l| l.contains("dialog show"));
        let shown = shown.expect("a dialog");
        assert!(
            shown.contains("Ann") && shown.contains("Before."),
            "{shown}"
        );
        assert!(
            !shown.contains("Tom") && !shown.contains("After."),
            "{shown}"
        );
    });
}

/// Bug 8, under the ruling "starts run in place" (docs/proposals/script-ir.md, "Rulings"): a
/// `spawn` handler that waits, set off in the middle of a piece, runs at once up to its first wait,
/// like everything a piece starts; then the piece goes on with what it had (`mine`), and the
/// handler later goes on by itself.
#[test]
fn a_spawn_handler_runs_at_once_up_to_its_first_wait() {
    once_rewritten("a spawn handler that waits", || {
        let mut s = loaded(
            "<lever ref=\"here_\"/>",
            "state t: int = 0;
             concurrent fn born(z: ref Entity) { t = t * 10 + 2; wait 1t; t = t * 10 + 4; }
             concurrent fn other(k: int) { t = t * 10 + k; }
             pub concurrent fn go() {
                 let mine = 1;
                 spawn_near(here_, <zombie on:spawn={born}/>);
                 t = t * 10 + mine;
                 wait 5t;
                 t = t * 10 + 5;
             }"
            .replace("concurrent fn other(k: int) { t = t * 10 + k; }", "")
            .as_str(),
            Choices::Chat,
        );
        s.call("m:m/go", Some(0));
        s.run_ticks(10);
        assert_eq!(st(&s, "t"), Some(2145));
    });
}

/// Bug 4 again, in a spawner's conditions, and bug 6 with an inventory: what isn't needed isn't
/// taken.
#[test]
fn a_second_condition_takes_nothing_when_the_first_holds() {
    once_rewritten("`wait if` with a take", || {
        let mut s = loaded(
            "",
            "state first: bool = true;
             state t: int = 0;
             pub concurrent fn go() {
                 wait if first { 1t } else if party.take(emerald) { 2t } else { 3t };
                 t += 1;
             }",
            Choices::Chat,
        );
        s.give(0, "minecraft:emerald", 3);
        s.call("m:m/go", Some(0));
        s.run_ticks(5);
        assert_eq!((st(&s, "t"), s.count(0, "minecraft:emerald")), (Some(1), 3));
    });
}
