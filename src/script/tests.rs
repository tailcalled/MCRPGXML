//! Script compiler tests: small maps compiled through the whole pipeline, then run in the test
//! interpreter ([`super::sim`]) to check what the generated functions do: state, control flow,
//! waits and continuations, events, dialogue, text, quests, warnings, determinism.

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

/// A map `m` with one lever (`on:use={go}`), plus `members` and extra `markup` in its area.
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

/// The compiled map loaded in the interpreter, with one player online.
fn loaded(c: &Compiled) -> Sim {
    let mut s = Sim::new(&c.pack);
    s.join("alex");
    s.call("m:load", None);
    s
}

fn st(s: &Sim, name: &str) -> Option<i32> {
    s.score(&format!("#m.{name}"), "m.state")
}

/// Runs the lever's handler as the player.
fn use_lever(c: &Compiled, s: &mut Sim) {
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

#[test]
fn tiny_lighting_the_lamp_sets_state_says_and_completes_the_step() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("examples/tiny/map.rml");
    let checked = crate::check::check_path(&path);
    let c = compile(&checked, 0).unwrap();
    let mut s = Sim::new(&c.pack);
    s.join("alex");
    s.call("tiny_hollow:load", None);
    let lit = |s: &Sim| s.score("#tiny_hollow.lamp_lit", "tiny_hollow.state");
    let (step, _) = &c.report.steps[0];
    let step_done = |s: &Sim| s.score(&format!("#{step}.done"), "tiny_hollow.state");
    assert_eq!(lit(&s), Some(0));
    assert_eq!(step_done(&s), Some(0));
    // The click box's reward function, as the player: revokes, then runs `light()`.
    let click = format!("tiny_hollow:{}.click", c.report.interactions[0].0);
    s.call(&click, Some(0));
    assert_eq!(lit(&s), Some(1));
    assert_eq!(step_done(&s), Some(1));
    let said = s.said();
    assert!(
        said.contains(&"alex: The lamp catches.".to_string()),
        "{said:?}"
    );
    assert!(
        said.iter()
            .any(|l| l.contains("Done: Light the lamp in the garden.")),
        "{said:?}"
    );
    assert!(
        said.iter()
            .any(|l| l.contains("Quest complete: First Light")),
        "{said:?}"
    );
    assert!(
        s.log
            .iter()
            .any(|l| l.starts_with("alex: advancement revoke @s only"))
    );
    // Once: lighting again says the line again but completes nothing new.
    s.call(&click, Some(0));
    assert_eq!(
        s.said()
            .iter()
            .filter(|l| l.contains("Quest complete"))
            .count(),
        1
    );
}

#[test]
fn if_else_if_else_and_return() {
    let c = build(&map(
        "state n: int = 0;
    state r: int = 0;
    fn go() {
        if n > 2 {
            r = 1;
            return;
        } else if n == 2 {
            r = 2;
        } else {
            r = 3;
        }
        r += 10;
    }",
        "",
    ));
    for (n, want) in [(5, 1), (2, 12), (0, 13)] {
        let mut s = loaded(&c);
        s.set("#m.n", "m.state", n);
        use_lever(&c, &mut s);
        assert_eq!(st(&s, "r"), Some(want), "n = {n}");
    }
}

#[test]
fn while_and_for_loops() {
    let c = build(&map(
        "state n: int = 0;
    state k: int = 0;
    fn go() {
        let i = 0;
        while i < 5 {
            n += i;
            i += 1;
        }
        for j in 0..=3 {
            k += j * 10;
        }
    }",
        "",
    ));
    let mut s = loaded(&c);
    use_lever(&c, &mut s);
    assert_eq!(st(&s, "n"), Some(10));
    assert_eq!(st(&s, "k"), Some(60));
}

#[test]
fn wait_resumes_later_as_the_player_who_started() {
    let c = build(&map(
        "state n: int = 0;
    fn go() {
        n = 1;
        wait 1s;
        n = 2;
        player.actionbar(\"done\");
    }",
        "",
    ));
    let mut s = loaded(&c);
    use_lever(&c, &mut s);
    assert_eq!(st(&s, "n"), Some(1));
    s.run_ticks(19);
    assert_eq!(st(&s, "n"), Some(1));
    s.run_ticks(1);
    assert_eq!(st(&s, "n"), Some(2));
    assert!(s.said().contains(&"alex: done".to_string()), "{:?}", s.log);
    // While it runs, using the lever again doesn't start it twice.
    use_lever(&c, &mut s);
    assert_eq!(st(&s, "n"), Some(1));
    use_lever(&c, &mut s);
    s.run_ticks(40);
    assert_eq!(st(&s, "n"), Some(2));
    assert_eq!(s.said().iter().filter(|l| *l == "alex: done").count(), 2);
}

#[test]
fn calls_wait_for_waiting_functions_and_fork_does_not() {
    let c = build(&map(
        "state n: int = 0;
    state m: int = 0;
    fn slow() {
        wait 5t;
        n += 1;
    }
    fn go() {
        slow();
        n = n * 10;
        fork slow();
        m = n;
    }",
        "",
    ));
    let mut s = loaded(&c);
    use_lever(&c, &mut s);
    assert_eq!(st(&s, "n"), Some(0));
    s.run_ticks(5);
    // slow() finished (n = 1), then n *= 10, then fork starts slow again and goes on.
    assert_eq!(st(&s, "n"), Some(10));
    assert_eq!(st(&s, "m"), Some(10));
    s.run_ticks(5);
    assert_eq!(st(&s, "n"), Some(11));
}

#[test]
fn emit_reaches_bindings_and_bubbles_to_the_map() {
    let src = "
component shrine() -> Prop {
    <lever on:use={light}/>
    fn light() {
        emit lit(3);
    }
}
component fen() {
    <area length={20}>
        <shrine on:lit={cleanse}/>
    </area>
    state c: int = 0;
    fn cleanse(n: int) {
        c += n;
    }
    bubble lit;
}
component m() {
    <map title=\"T\">
        <fen/>
    </map>
    state hits: int = 0;
    on lit(n: int) {
        hits += n * 2;
    }
}
";
    let c = build(src);
    let mut s = Sim::new(&c.pack);
    s.join("alex");
    s.call("m:load", None);
    let h = &c.report.handlers[0];
    s.call(&h.function.to_string(), Some(0));
    let fen = c
        .report
        .areas
        .iter()
        .map(|a| a.0.clone())
        .find(|p| p.contains("fen"))
        .unwrap();
    let fen = fen.trim_end_matches("/area");
    assert_eq!(s.score(&format!("#{fen}.c"), "m.state"), Some(3));
    assert_eq!(st(&s, "hits"), Some(6));
}

#[test]
fn reals_and_text_interpolation_print_like_the_compiler() {
    let c = build(&map(
        "state x: real = 1.5;
    state n: int = 4;
    state flag: bool = false;
    fn go() {
        x = x * 2.25;
        party.say(\"x is {x}, n is {n}, on is {flag}\");
        x = 0.0 - x;
        flag = true;
        party.say(\"now {x} and {flag}\");
    }",
        "",
    ));
    let mut s = loaded(&c);
    use_lever(&c, &mut s);
    assert_eq!(st(&s, "x"), Some(-337));
    let said = s.said();
    assert!(
        said.contains(&"alex: x is 3.37, n is 4, on is false".to_string()),
        "{said:?}"
    );
    // The second line's temporaries are still in place: render it now.
    assert!(
        said.iter().any(|l| l.ends_with("now -3.37 and true")),
        "{said:?}"
    );
}

#[test]
fn dialogue_lines_go_to_players_near_the_speaker_and_wait_to_be_read() {
    let c = build(&map(
        "state n: int = 0;
    fn go() {
        mira: \"Hello there.\";
        n = 1;
    }",
        "<villager ref=\"mira\" name=\"Mira\" ai={false}/>",
    ));
    let mut s = loaded(&c);
    use_lever(&c, &mut s);
    let line = s
        .log
        .iter()
        .find(|l| l.contains("tellraw"))
        .unwrap()
        .clone();
    assert!(line.contains("distance=..32"), "{line}");
    assert!(
        s.said().iter().any(|l| l.ends_with("Mira: Hello there.")),
        "{:?}",
        s.said()
    );
    assert_eq!(st(&s, "n"), Some(0));
    s.run_ticks(u64::from(super::stmt::read_ticks("Hello there.".len())));
    assert_eq!(st(&s, "n"), Some(1));
}

#[test]
fn unsupported_statements_warn_and_are_left_out() {
    let c = build(&map(
        "state n: int = 0;
    fn go() {
        choose {
            \"Yes\" => { n = 5; },
        }
        n += 2;
    }",
        "",
    ));
    let w = warnings(&c);
    assert!(
        w.iter()
            .any(|m| m.contains("`choose` isn't supported at runtime yet")),
        "{w:?}"
    );
    let mut s = loaded(&c);
    use_lever(&c, &mut s);
    assert_eq!(st(&s, "n"), Some(2));
}

#[test]
fn enter_handlers_warn_that_they_never_run() {
    let c = build(&map(
        "fn go() { }
    fn hi() { }",
        "<area length={5} on:enter={hi}/>",
    ));
    let w = warnings(&c);
    assert!(
        w.iter()
            .any(|m| m.contains("the `enter` event isn't supported at runtime yet")),
        "{w:?}"
    );
}

#[test]
fn state_initialises_once_and_survives_reload() {
    let c = build(&map("state n: int = 7;\n    fn go() { n += 1; }", ""));
    let mut s = loaded(&c);
    assert_eq!(st(&s, "n"), Some(7));
    use_lever(&c, &mut s);
    s.call("m:load", None);
    assert_eq!(st(&s, "n"), Some(8));
}

#[test]
fn start_runs_once_when_a_player_is_online() {
    let c = build(&map(
        "state n: int = 0;\n    fn go() { }\n    on start { n += 1; }",
        "",
    ));
    let mut s = Sim::new(&c.pack);
    s.call("m:load", None);
    s.call("m:tick", None);
    assert_eq!(st(&s, "n"), Some(0), "nobody online yet");
    s.join("alex");
    s.call("m:tick", None);
    s.call("m:tick", None);
    assert_eq!(st(&s, "n"), Some(1));
}

#[test]
fn quest_steps_watch_int_state() {
    let c = build(
        "component m() {
    <map title=\"T\">
        <quest id=\"q\" title=\"Q\" active>
            <step key=\"a\" done={n >= 2}>\"Pull twice.\"</step>
        </quest>
        <area length={20}><lever on:use={go}/></area>
    </map>
    state n: int = 0;
    fn go() { n += 1; }
}
",
    );
    let mut s = loaded(&c);
    let (step, _) = &c.report.steps[0];
    let done = |s: &Sim| s.score(&format!("#{step}.done"), "m.state");
    use_lever(&c, &mut s);
    assert_eq!(done(&s), Some(0));
    use_lever(&c, &mut s);
    assert_eq!(done(&s), Some(1));
}

#[test]
fn checkpoints_move_the_respawn_point() {
    let c = build(&map("fn go() { party.checkpoint(here); }", ""));
    let mut s = loaded(&c);
    use_lever(&c, &mut s);
    assert_eq!(s.score("#checkpoint", "m.state"), Some(1));
    assert!(s.log.iter().any(|l| l.contains("spawnpoint @a")));
    // A player joining later is placed at the checkpoint.
    let place: Vec<&String> = c
        .pack
        .functions()
        .find(|(id, _)| id.to_string() == "m:player/place")
        .unwrap()
        .1
        .lines()
        .iter()
        .collect();
    assert!(
        place
            .iter()
            .any(|l| l.contains("matches 1 run spawnpoint @s")),
        "{place:?}"
    );
}

#[test]
fn compiled_functions_are_identical_across_runs() {
    let src = map(
        "state n: int = 0;\n    fn go() { if n < 3 { n += 1; wait 2t; } party.say(\"n {n}\"); }",
        "",
    );
    let a = build(&src).pack.render().unwrap();
    let b = build(&src).pack.render().unwrap();
    assert!(a == b);
}

#[test]
fn every_generated_function_ends_in_a_return_when_run_by_return_run() {
    // The interpreter asserts the invariant; run a function with every kind of piece.
    let c = build(&map(
        "state n: int = 0;
    fn inner() { if n > 100 { return; } wait 1t; n += 1; }
    fn go() {
        for i in 0..3 {
            inner();
            if i == 1 { n += 100; } else { n += 0; }
        }
        wait until n > 0;
        n += 1000;
    }",
        "",
    ));
    let mut s = loaded(&c);
    use_lever(&c, &mut s);
    s.run_ticks(10);
    // i = 0: inner +1 -> 1; i = 1: inner +1 -> 2, +100 -> 102; i = 2: inner returns early.
    assert_eq!(st(&s, "n"), Some(1102));
}

#[test]
fn recursive_calls_warn_and_are_left_out() {
    let c = build(&map(
        "state n: int = 0;
    fn a() { n += 1; if n < 3 { b(); } }
    fn b() { a(); }
    fn go() { a(); }",
        "",
    ));
    let w = warnings(&c);
    assert!(
        w.iter()
            .any(|m| m.contains("a recursive call isn't supported")),
        "{w:?}"
    );
    let mut s = loaded(&c);
    use_lever(&c, &mut s);
    assert!(st(&s, "n").unwrap() >= 1);
}

#[test]
fn emit_values_are_computed_once_before_any_handler_runs() {
    let src = "
component bell() -> Prop {
    <lever on:use={ring}/>
    state rung: int = 1;
    fn ring() {
        emit rang(rung);
    }
}
component m() {
    <map title=\"T\">
        <area length={20}>
            <bell ref=\"b\" on:rang={first}/>
        </area>
    </map>
    state got: int = 0;
    fn first(n: int) {
        got += n;
    }
    on rang(n: int) {
        got += n * 10;
    }
}
";
    let c = build(src);
    let mut s = loaded(&c);
    s.call(&c.report.handlers[0].function.to_string(), Some(0));
    assert_eq!(st(&s, "got"), Some(11));
}

#[test]
fn script_probe_runs_like_the_smoke_test_expects() {
    // The same steps and expectations as `scripts/smoke-test.sh` on the real server
    // (docs/SCRIPT.md, "Testing"): the lever's handler and `go()` run as the server.
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/maps/script_probe.rml");
    let checked = crate::check::check_path(&path);
    let c = compile(&checked, 42).unwrap();
    let mut s = Sim::new(&c.pack);
    s.call("script_probe:load", None);
    s.call(&c.report.handlers[0].function.to_string(), None);
    s.call("script_probe:script_probe/go", None);
    let get = |s: &Sim, h: &str| s.score(h, "script_probe.state");
    assert_eq!(get(&s, "#script_probe/map/probe_room.pulls"), Some(2));
    assert_eq!(get(&s, "#script_probe.heard"), Some(2));
    assert_eq!(get(&s, "#script_probe.total"), Some(10));
    assert_eq!(get(&s, "#script_probe.x"), Some(297));
    assert_eq!(get(&s, "#script_probe.branch"), Some(2));
    assert_eq!(get(&s, "#script_probe/map/probe/step.done"), Some(1));
    assert_eq!(get(&s, "#script_probe.waited"), Some(0));
    s.run_ticks(60);
    assert_eq!(get(&s, "#script_probe/map/probe_room.pulls"), Some(102));
    assert_eq!(get(&s, "#script_probe.waited"), Some(11));
    assert!(
        s.said().iter().any(|l| l == "server: total 10, x 2.97"),
        "{:?}",
        s.said()
    );
}
