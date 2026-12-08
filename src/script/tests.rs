//! Script compiler tests: small maps compiled through the whole pipeline, then run in the test
//! interpreter ([`super::sim`]) to check what the generated functions do: state, control flow,
//! waits and continuations, events, dialogue, text, quests, warnings, determinism.

use super::sim::Sim;
use crate::check::check_str;
use crate::compile::{Compiled, compile};
use crate::syntax::diag::Severity;

/// A function called between two ticks gets its first tick of waiting from the second one
/// ([`Sim::run_ticks`]): what it waits for comes this much later.
const BEGIN: u64 = 1;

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

/// The compiled map loaded in the interpreter, with the world's entities and one player online.
fn loaded(c: &Compiled) -> Sim {
    let mut s = Sim::new(&c.pack);
    for (_, ch) in c.world.chunks() {
        for e in ch.entities() {
            let data = crate::nbt::Tag::Compound(crate::version::chunk::entity_data(e)).to_snbt();
            s.add_entity(&e.id, &e.tags, &data);
        }
    }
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
    let (step, _) = &c.report.records_of("step")[0];
    let step_done = |s: &Sim| s.score(&format!("#{step}.completed"), "tiny_hollow.state");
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
    concurrent fn go() {
        n = 1;
        wait 1s;
        n = 2;
        player?.actionbar(\"done\");
    }",
        "",
    ));
    let mut s = loaded(&c);
    use_lever(&c, &mut s);
    assert_eq!(st(&s, "n"), Some(1));
    s.run_ticks(BEGIN + 19);
    assert_eq!(st(&s, "n"), Some(1));
    s.run_ticks(1);
    assert_eq!(st(&s, "n"), Some(2));
    assert!(s.said().contains(&"alex: done".to_string()), "{:?}", s.log);
    // Calls run concurrently: using the lever twice more while it runs starts two more.
    use_lever(&c, &mut s);
    assert_eq!(st(&s, "n"), Some(1));
    use_lever(&c, &mut s);
    s.run_ticks(40);
    assert_eq!(st(&s, "n"), Some(2));
    assert_eq!(s.said().iter().filter(|l| *l == "alex: done").count(), 3);
    assert_frames_gone(&s);
}

/// Every frame was removed once its call ended (markers and the frame count).
fn assert_frames_gone(s: &Sim) {
    assert_eq!(s.living("minecraft:marker").len(), 0, "frames left over");
    assert_eq!(s.score("#sys.frames", "m.var"), Some(0));
}

#[test]
fn overlapping_calls_each_keep_their_own_locals_and_params() {
    let c = build(&map(
        "state calls: int = 0;
    state log: int = 0;
    state forked: int = 0;
    concurrent fn go() {
        calls += 1;
        let mine = calls;
        wait 10t;
        log = log * 10 + mine;
    }
    concurrent fn tagged(k: int) {
        wait 5t;
        forked = forked * 10 + k;
    }
    pub fn both() {
        fork tagged(1);
        fork tagged(2);
    }",
        "",
    ));
    let mut s = loaded(&c);
    use_lever(&c, &mut s);
    s.run_ticks(BEGIN + 5);
    use_lever(&c, &mut s);
    s.run_ticks(5);
    assert_eq!(st(&s, "log"), Some(1));
    s.run_ticks(BEGIN + 5);
    assert_eq!(st(&s, "log"), Some(12));
    // Two forked calls with different arguments. `both` doesn't wait, so it runs outside any
    // frame: the calls it starts begin at the next tick's dispatcher run.
    s.call("m:m/both", Some(0));
    s.run_ticks(5);
    assert_eq!(st(&s, "forked"), Some(0));
    s.run_ticks(1);
    assert_eq!(st(&s, "forked"), Some(12));
    assert_frames_gone(&s);
}

#[test]
fn exclusive_ignores_a_call_while_one_runs() {
    let c = build(&map(
        "state n: int = 0;
    state after: int = 0;
    exclusive fn go() {
        n += 1;
        wait 10t;
        n += 10;
    }
    pub concurrent fn outer() {
        go();
        after = n;
    }",
        "",
    ));
    let mut s = loaded(&c);
    use_lever(&c, &mut s);
    use_lever(&c, &mut s);
    s.run_ticks(BEGIN + 5);
    use_lever(&c, &mut s);
    assert_eq!(st(&s, "n"), Some(1));
    // A caller of an ignored call goes on at once.
    s.call("m:m/outer", Some(0));
    assert_eq!(st(&s, "after"), Some(1));
    s.run_ticks(5);
    assert_eq!(st(&s, "n"), Some(11));
    // Once it ended, a call runs again.
    use_lever(&c, &mut s);
    s.run_ticks(BEGIN + 10);
    assert_eq!(st(&s, "n"), Some(22));
    assert_frames_gone(&s);
}

#[test]
fn a_restarting_function_may_restart_itself_while_it_runs() {
    let c = build(&map(
        "state n: int = 0;
    state m: int = 0;
    restarting fn go() {
        n += 1;
        if n < 3 {
            fork go();
        }
        wait 5t;
        m += 1;
    }",
        "",
    ));
    let mut s = loaded(&c);
    use_lever(&c, &mut s);
    // Each call cancelled itself by starting the next (which ran once it had yielded).
    assert_eq!(st(&s, "n"), Some(3));
    s.run_ticks(BEGIN + 5);
    assert_eq!(st(&s, "m"), Some(1));
    assert_frames_gone(&s);
}

#[test]
fn queued_calls_run_one_after_another_in_order() {
    let c = build(&map(
        "state log: int = 0;
    state calls: int = 0;
    queued fn go() {
        calls += 1;
        let mine = calls;
        log = log * 10 + mine;
        wait 5t;
        log = log * 10 + mine;
    }",
        "",
    ));
    let mut s = loaded(&c);
    use_lever(&c, &mut s);
    use_lever(&c, &mut s);
    use_lever(&c, &mut s);
    assert_eq!(st(&s, "log"), Some(1));
    s.run_ticks(BEGIN + 5);
    // The first ended, and the second started at once.
    assert_eq!(st(&s, "log"), Some(112));
    s.run_ticks(5);
    assert_eq!(st(&s, "log"), Some(11223));
    s.run_ticks(5);
    assert_eq!(st(&s, "log"), Some(112233));
    assert_frames_gone(&s);
}

#[test]
fn restarting_cancels_the_running_call_and_what_it_waits_for() {
    let c = build(&map(
        "state n: int = 0;
    state m: int = 0;
    state after: int = 0;
    restarting fn go() {
        n += 1;
        slow();
        n += 100;
    }
    concurrent fn slow() {
        wait 10t;
        m += 1;
    }
    pub concurrent fn outer() {
        go();
        after += 1;
    }",
        "",
    ));
    let mut s = loaded(&c);
    use_lever(&c, &mut s);
    s.run_ticks(BEGIN + 5);
    use_lever(&c, &mut s);
    assert_eq!(st(&s, "n"), Some(2));
    s.run_ticks(5);
    // The first call's `slow` was cancelled with it.
    assert_eq!(st(&s, "m"), Some(0));
    s.run_ticks(BEGIN + 5);
    assert_eq!(st(&s, "m"), Some(1));
    assert_eq!(st(&s, "n"), Some(102));
    assert_frames_gone(&s);
    // A caller waiting for a cancelled call goes on as if it had ended.
    s.call("m:m/outer", Some(0));
    s.run_ticks(2);
    use_lever(&c, &mut s);
    s.run_ticks(1);
    assert_eq!(st(&s, "after"), Some(1));
    s.run_ticks(BEGIN + 10);
    assert_eq!(st(&s, "n"), Some(204));
    assert_frames_gone(&s);
}

#[test]
fn wait_until_rechecks_on_each_calls_frame() {
    let c = build(&map(
        "state n: int = 0;
    state calls: int = 0;
    state log: int = 0;
    concurrent fn go() {
        calls += 1;
        let mine = calls;
        wait until n >= mine;
        log = log * 10 + mine;
    }",
        "",
    ));
    let mut s = loaded(&c);
    use_lever(&c, &mut s);
    use_lever(&c, &mut s);
    s.run_ticks(3);
    assert_eq!(st(&s, "log"), Some(0));
    s.set("#m.n", "m.state", 1);
    s.run_ticks(1);
    assert_eq!(st(&s, "log"), Some(1));
    s.set("#m.n", "m.state", 2);
    s.run_ticks(1);
    assert_eq!(st(&s, "log"), Some(12));
    assert_frames_gone(&s);
}

#[test]
fn a_call_goes_on_without_its_player_when_they_leave() {
    let c = build(&map(
        "state n: int = 0;
    concurrent fn go() {
        wait 10t;
        player?.actionbar(\"still here\");
        n += 1;
    }",
        "",
    ));
    let mut s = loaded(&c);
    let bob = s.join("bob");
    use_lever(&c, &mut s);
    s.call(&c.report.handlers[0].function.to_string(), Some(bob));
    s.leave(0);
    s.run_ticks(BEGIN + 10);
    assert_eq!(st(&s, "n"), Some(2));
    let said = s.said();
    assert!(said.contains(&"bob: still here".to_string()), "{said:?}");
    assert!(!said.iter().any(|l| l.starts_with("alex")), "{said:?}");
    assert_frames_gone(&s);
}

#[test]
fn parallel_runs_its_branches_together_and_goes_on_when_all_end() {
    let c = build(&map(
        "state x: int = 0;
    state y: int = 0;
    state n: int = 0;
    concurrent fn go() {
        let k = 3;
        parallel {
            a(k);
            b();
        }
        n = x + y;
    }
    concurrent fn a(by: int) {
        wait 5t;
        x += by;
    }
    concurrent fn b() {
        wait 10t;
        y += 1;
    }",
        "",
    ));
    let mut s = loaded(&c);
    use_lever(&c, &mut s);
    s.run_ticks(BEGIN + 5);
    assert_eq!((st(&s, "x"), st(&s, "n")), (Some(3), Some(0)));
    s.run_ticks(5);
    assert_eq!((st(&s, "y"), st(&s, "n")), (Some(1), Some(4)));
    assert_frames_gone(&s);
}

#[test]
fn a_parallel_branch_cant_change_the_functions_locals() {
    let c = build(&map(
        "state n: int = 0;
    concurrent fn go() {
        let k = 1;
        parallel {
            k = 2;
            wait 1t;
        }
        n = k;
    }",
        "",
    ));
    assert!(
        warnings(&c)
            .iter()
            .any(|w| w.contains("changing `k` inside `parallel`")),
        "{:?}",
        warnings(&c)
    );
    let mut s = loaded(&c);
    use_lever(&c, &mut s);
    s.run_ticks(2);
    assert_eq!(st(&s, "n"), Some(1));
}

#[test]
fn a_function_that_waits_may_call_itself() {
    let c = build(&map(
        "state n: int = 0;
    concurrent fn count(k: int) {
        if k > 0 {
            wait 1t;
            n += 1;
            count(k - 1);
            n += 10;
        }
    }
    concurrent fn go() {
        count(3);
    }",
        "",
    ));
    assert!(warnings(&c).is_empty(), "{:?}", warnings(&c));
    let mut s = loaded(&c);
    use_lever(&c, &mut s);
    s.run_ticks(BEGIN + 3);
    assert_eq!(st(&s, "n"), Some(33));
    assert_frames_gone(&s);
}

#[test]
fn calls_wait_for_waiting_functions_and_fork_does_not() {
    let c = build(&map(
        "state n: int = 0;
    state m: int = 0;
    concurrent fn slow() {
        wait 5t;
        n += 1;
    }
    concurrent fn go() {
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
    s.run_ticks(BEGIN + 5);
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
    concurrent fn go() {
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
    s.run_ticks(BEGIN + u64::from(super::flow::stmt::read_ticks("Hello there.".len())));
    assert_eq!(st(&s, "n"), Some(1));
}

#[test]
fn unsupported_statements_warn_and_are_left_out() {
    let c = build(&map(
        "state n: int = 0;
    fn go() {
        party.fade_out(1s);
        n += 2;
    }",
        "",
    ));
    let w = warnings(&c);
    assert!(
        w.iter()
            .any(|m| m.contains("`party.fade_out` isn't supported at runtime yet")),
        "{w:?}"
    );
    let mut s = loaded(&c);
    use_lever(&c, &mut s);
    assert_eq!(st(&s, "n"), Some(2));
}

#[test]
fn entering_and_leaving_an_area_runs_its_handlers_as_the_player() {
    let c = build(&map(
        "state ins: int = 0;
    state outs: int = 0;
    fn go() { }
    fn hi() { ins += 1; player.actionbar(\"Welcome.\"); }
    fn bye() { outs += 1; }",
        "<area ref=\"yard\" length={5} on:enter={hi} on:leave={bye}/>",
    ));
    assert!(warnings(&c).is_empty(), "{:?}", warnings(&c));
    let poll = all_lines(&c)
        .into_iter()
        .find(|l| l.contains(",dx=") && l.contains("tag=!m.in."))
        .expect("the region poll");
    assert!(
        poll.starts_with("execute in minecraft:overworld as @a[x="),
        "{poll}"
    );
    let mut s = loaded(&c);
    // The sim ignores positions: a player online is inside every box.
    s.run_ticks(u64::from(super::entities::REGION_TICKS));
    assert_eq!(st(&s, "ins"), Some(1));
    assert!(
        s.said().iter().any(|l| l == "alex: Welcome."),
        "{:?}",
        s.said()
    );
    // Staying inside fires nothing more.
    s.run_ticks(u64::from(super::entities::REGION_TICKS) * 3);
    assert_eq!(st(&s, "ins"), Some(1));
    assert_eq!(st(&s, "outs"), Some(0));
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
        "import \"std/quests.rml\";
component m() {
    <map title=\"T\">
        <quest id=\"q\" title=\"Q\" active>
            <step ref=\"a\" done={n >= 2}>\"Pull twice.\"</step>
        </quest>
        <area length={20}><lever on:use={go}/></area>
    </map>
    state n: int = 0;
    fn go() { n += 1; }
}
",
    );
    let mut s = loaded(&c);
    let (step, _) = &c.report.records_of("step")[0];
    let done = |s: &Sim| s.score(&format!("#{step}.completed"), "m.state");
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
        "state n: int = 0;\n    concurrent fn go() { if n < 3 { n += 1; wait 2t; } party.say(\"n {n}\"); }",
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
    concurrent fn inner() { if n > 100 { return; } wait 1t; n += 1; }
    concurrent fn go() {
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
fn functions_that_call_each_other_run_each_call_to_its_end() {
    let c = build(&map(
        "state n: int = 0;
    fn a() { n += 1; if n < 3 { b(); } }
    fn b() { a(); }
    fn go() { a(); }",
        "",
    ));
    assert!(warnings(&c).is_empty(), "{:?}", warnings(&c));
    let mut s = loaded(&c);
    use_lever(&c, &mut s);
    assert_eq!(st(&s, "n"), Some(3));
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
    // Somebody to hear what is said.
    s.join("alex");
    s.call("script_probe:load", None);
    s.call(&c.report.handlers[0].function.to_string(), None);
    s.call("script_probe:script_probe/go", None);
    let get = |s: &Sim, h: &str| s.score(h, "script_probe.state");
    assert_eq!(get(&s, "#script_probe/map/probe_room.pulls"), Some(2));
    assert_eq!(get(&s, "#script_probe.heard"), Some(2));
    assert_eq!(get(&s, "#script_probe.total"), Some(10));
    assert_eq!(get(&s, "#script_probe.x"), Some(297));
    assert_eq!(get(&s, "#script_probe.branch"), Some(2));
    assert_eq!(
        get(&s, "#script_probe/map/probe/parts/sum.completed"),
        Some(1)
    );
    assert_eq!(get(&s, "#script_probe.waited"), Some(0));
    // (`said` shows the scores as they are now: check before other functions reuse the
    // temporaries the line printed. `go` waits, so started by the server it runs as its
    // frame: "entity".)
    assert!(
        s.said().iter().any(|l| l == "entity: total 10, x 2.97"),
        "{:?}",
        s.said()
    );
    s.leave(0);
    s.run_ticks(BEGIN + 60);
    assert_eq!(get(&s, "#script_probe/map/probe_room.pulls"), Some(102));
    assert_eq!(get(&s, "#script_probe.waited"), Some(11));
    // Item checks with nobody online (the smoke test runs check_hands as Mira, which the
    // interpreter can't: it has no entities, so as the server she holds nothing).
    s.call("script_probe:script_probe/check_party", None);
    assert_eq!(get(&s, "#script_probe.seen"), Some(0));
    assert_eq!(get(&s, "#script_probe.took"), Some(0));
    s.call("script_probe:script_probe/check_hands", None);
    assert_eq!(get(&s, "#script_probe.held"), Some(2));
    // With a player carrying two gems, the step watching inventories completes.
    let p = s.join("alex");
    s.give(p, "probe_gem", 2);
    s.run_ticks(20);
    let gems = c
        .report
        .records_of("step")
        .into_iter()
        .find(|(path, _)| path.to_string().contains("gems"))
        .expect("the gems step");
    assert_eq!(get(&s, &format!("#{}.completed", gems.0)), Some(1));
    // Concurrency: `gated`, then each function twice in a row, as the smoke test does.
    s.call("script_probe:script_probe/gated", None);
    for f in ["side_by_side", "alone", "in_line", "over", "together"] {
        for _ in 0..2 {
            s.call(&format!("script_probe:script_probe/{f}"), None);
        }
    }
    s.run_ticks(BEGIN + 30);
    assert_eq!(get(&s, "#script_probe.both"), Some(12));
    assert_eq!(get(&s, "#script_probe.solo"), Some(11));
    assert_eq!(get(&s, "#script_probe.line"), Some(1212));
    assert_eq!(get(&s, "#script_probe.again"), Some(102));
    assert_eq!(get(&s, "#script_probe.gate"), Some(1));
    assert_eq!(get(&s, "#script_probe.par"), Some(222));
    assert_eq!(s.living("minecraft:marker").len(), 0, "every frame removed");
}

// --- items --------------------------------------------------------------------------------

/// An item component for the item tests: an emerald tagged `gem`.
const GEM: &str = "component gem() { <emerald name=\"Gem\"><lore>\"Shiny.\"</lore></emerald> }\n";

/// Every generated command, for checking the syntax the compiler wrote.
fn all_lines(c: &Compiled) -> Vec<String> {
    c.pack
        .functions()
        .flat_map(|(_, f)| f.lines().to_vec())
        .collect()
}

/// Runs the lever's handler as player `who` (or the server).
fn pull_as(c: &Compiled, s: &mut Sim, who: Option<usize>) {
    s.call(&c.report.handlers[0].function.to_string(), who);
}

#[test]
fn holds_checks_the_hands_and_tells_item_components_from_vanilla_items() {
    let c = build(
        &(map(
            "state n: int = 0;
    fn go() { if !player.holds(gem) { n = 1; return; } n = 2; }",
            "",
        ) + GEM),
    );
    assert!(warnings(&c).is_empty(), "{:?}", warnings(&c));
    assert!(
        all_lines(&c).iter().any(|l| l.contains(
            "unless items entity @s weapon.* *[minecraft:custom_data~{rml:{item:\"gem\"}}]"
        )),
        "{:#?}",
        all_lines(&c)
    );
    let mut s = loaded(&c);
    pull_as(&c, &mut s, Some(0));
    assert_eq!(st(&s, "n"), Some(1), "empty hands");
    s.give(0, "minecraft:emerald", 1);
    pull_as(&c, &mut s, Some(0));
    assert_eq!(st(&s, "n"), Some(1), "a plain emerald isn't a gem");
    s.inventories[0].insert(0, ("gem".into(), 1));
    pull_as(&c, &mut s, Some(0));
    assert_eq!(st(&s, "n"), Some(2));
    // As the server (no player), nobody holds anything.
    pull_as(&c, &mut s, None);
    assert_eq!(st(&s, "n"), Some(1));
}

#[test]
fn has_and_count_read_the_player_or_the_whole_party() {
    let c = build(&(map(
        "state a: int = 0;
    state b: int = 0;
    state h: bool = false;
    state v: int = 0;
    fn go() { a = player.count(gem); b = party.count(gem); h = player.has(gem); v = party.count(emerald); }",
        "",
    ) + GEM));
    assert!(warnings(&c).is_empty(), "{:?}", warnings(&c));
    let lines = all_lines(&c);
    for want in [
        "run clear @s *[minecraft:custom_data~{rml:{item:\"gem\"}}] 0",
        "run clear @a *[minecraft:custom_data~{rml:{item:\"gem\"}}] 0",
        "run clear @a minecraft:emerald 0",
    ] {
        assert!(lines.iter().any(|l| l.contains(want)), "{want}: {lines:#?}");
    }
    let mut s = loaded(&c);
    s.join("sam");
    s.give(0, "gem", 2);
    s.give(0, "minecraft:emerald", 1);
    s.give(1, "gem", 3);
    pull_as(&c, &mut s, Some(0));
    assert_eq!(
        (st(&s, "a"), st(&s, "b"), st(&s, "h"), st(&s, "v")),
        (Some(2), Some(5), Some(1), Some(1))
    );
    // Counting takes nothing.
    assert_eq!((s.count(0, "gem"), s.count(1, "gem")), (2, 3));
    // As the server: `@s` is nobody, so the player's count is 0 (the command fails).
    pull_as(&c, &mut s, None);
    assert_eq!(
        (st(&s, "a"), st(&s, "b"), st(&s, "h")),
        (Some(0), Some(5), Some(0))
    );
}

/// Items as the game sees them: a vanilla item counts item components made of it, an item
/// component counts those built on it, and `x.vanilla` only plain stacks (checks, counts, takes).
#[test]
fn items_count_as_what_they_are_built_on() {
    let c = build(
        &(map(
            "state any: int = 0;
    state jars: int = 0;
    state plain: int = 0;
    state took: bool = false;
    fn go() {
        any = party.count(honey_bottle); jars = party.count(jar); plain = party.count(honey_bottle.vanilla);
        took = player.take(jar, 2);
    }",
            "",
        ) + "component jar(name: text = \"Jar\") { <honey_bottle name={name}/> }
component best() { <jar name=\"Best\"/> }
component other() { <emerald name=\"Other\"/> }
"),
    );
    assert!(warnings(&c).is_empty(), "{:?}", warnings(&c));
    let lines = all_lines(&c);
    for want in [
        "run clear @a minecraft:honey_bottle 0",
        "run clear @a *[minecraft:custom_data~{rml:{item:\"best\"}}|minecraft:custom_data~{rml:{item:\"jar\"}}] 0",
        "run clear @a minecraft:honey_bottle[!minecraft:custom_data~{rml:{}}] 0",
    ] {
        assert!(lines.iter().any(|l| l.contains(want)), "{want}: {lines:#?}");
    }
    let mut s = loaded(&c);
    for (k, base) in [
        ("jar", "honey_bottle"),
        ("best", "honey_bottle"),
        ("other", "emerald"),
    ] {
        s.bases.insert(k.into(), format!("minecraft:{base}"));
    }
    s.give(0, "minecraft:honey_bottle", 1);
    s.give(0, "jar", 2);
    s.give(0, "best", 4);
    s.give(0, "other", 8);
    pull_as(&c, &mut s, Some(0));
    assert_eq!(
        (
            st(&s, "any"),
            st(&s, "jars"),
            st(&s, "plain"),
            st(&s, "took")
        ),
        (Some(7), Some(6), Some(1), Some(1))
    );
    // The take took two of the jars (a best one counts as a jar), nothing else.
    let jars = s.count(0, "jar") + s.count(0, "best");
    assert_eq!(
        (
            s.count(0, "minecraft:honey_bottle"),
            jars,
            s.count(0, "other")
        ),
        (1, 4, 8)
    );
}

/// `.vanilla` is a vanilla item's: on an item component it is an error.
#[test]
fn vanilla_is_only_a_vanilla_items() {
    let src = map(
        "state n: int = 0;
    fn go() { n = party.count(gem.vanilla); }",
        "",
    ) + GEM;
    let c = crate::check::check_str(&src);
    let shown = c.program.render_diagnostics();
    assert!(
        c.errors() == 1 && shown.contains("`gem` is an item component, which has no `.vanilla`"),
        "{shown}"
    );
    let c = build(&map(
        "state n: int = 0;
    fn go() { n = party.count(emerald.vanilla) + party.count(bread.vanilla); party.give(emerald.vanilla); }",
        "",
    ));
    assert!(warnings(&c).is_empty(), "{:?}", warnings(&c));
    assert!(
        all_lines(&c)
            .iter()
            .any(|l| l.contains("give @a minecraft:emerald"))
    );
}

#[test]
fn take_is_all_or_nothing_and_the_party_gives_from_everyone() {
    let c = build(
        &(map(
            "state ok: bool = false;
    state mine: bool = true;
    fn go() { ok = party.take(gem, 4); mine = player.take(gem, 3); party.take(emerald); }",
            "",
        ) + GEM),
    );
    assert!(warnings(&c).is_empty(), "{:?}", warnings(&c));
    let mut s = loaded(&c);
    s.join("sam");
    s.give(0, "gem", 2);
    s.give(1, "gem", 3);
    s.give(1, "minecraft:emerald", 2);
    // Sam pulls: he gives his 3 first, then alex the last one.
    pull_as(&c, &mut s, Some(1));
    assert_eq!(st(&s, "ok"), Some(1));
    assert_eq!((s.count(0, "gem"), s.count(1, "gem")), (1, 0));
    assert_eq!(st(&s, "mine"), Some(0), "sam has none left to take 3 of");
    assert_eq!(s.count(1, "minecraft:emerald"), 1);
    // Not enough in the party: nothing is taken.
    pull_as(&c, &mut s, Some(1));
    assert_eq!(st(&s, "ok"), Some(0));
    assert_eq!(s.count(0, "gem"), 1);
    // player.take takes exactly n when there are enough.
    s.give(0, "gem", 7);
    pull_as(&c, &mut s, Some(0));
    assert_eq!(st(&s, "ok"), Some(1), "8 gems, 4 taken");
    assert_eq!(st(&s, "mine"), Some(1), "4 left, 3 taken");
    assert_eq!(s.count(0, "gem"), 1);
}

#[test]
fn a_party_take_removes_any_split_exactly() {
    // `clear` takes a literal count, so the helper removes powers of two: check every split.
    let c = build(
        &(map(
            "state ok: bool = false;\n    fn go() { ok = party.take(gem, 13); }",
            "",
        ) + GEM),
    );
    for first in 0..=13 {
        let mut s = loaded(&c);
        s.join("sam");
        s.give(0, "gem", first);
        s.give(1, "gem", 20);
        pull_as(&c, &mut s, Some(0));
        assert_eq!(st(&s, "ok"), Some(1));
        assert_eq!(s.count(0, "gem"), 0, "alex gives all {first}");
        assert_eq!(s.count(1, "gem"), 20 - (13 - first), "sam gives the rest");
    }
}

#[test]
fn item_steps_are_polled_and_rewards_go_by_share() {
    let c = build(&format!(
        "import \"std/quests.rml\";
component m() {{
    <map title=\"T\">
        <quest id=\"q\" title=\"Q\" active>
            <step ref=\"a\" done={{party.count(gem) >= 2}}>\"Find two gems.\"</step>
            <reward share=\"each\"><gem/><emerald count={{3}}/></reward>
        </quest>
        <area length={{20}}><lever on:use={{go}}/></area>
    </map>
    fn go() {{ }}
}}
{GEM}"
    ));
    assert!(warnings(&c).is_empty(), "{:?}", warnings(&c));
    let mut s = loaded(&c);
    s.join("sam");
    let (step, _) = &c.report.records_of("step")[0];
    let done = |s: &Sim| s.score(&format!("#{step}.completed"), "m.state");
    s.give(1, "gem", 2);
    assert_eq!(
        done(&s),
        Some(0),
        "checked the tick after the inventory changed"
    );
    s.run_ticks(1);
    assert_eq!(done(&s), Some(1));
    // Everyone gets the rewards (with nobody completing it, a `share="one"` reward goes to a
    // random player: `reactive_tests`).
    assert_eq!(
        (
            s.count(0, "minecraft:emerald"),
            s.count(1, "minecraft:emerald")
        ),
        (3, 3)
    );
    assert_eq!((s.count(0, "gem"), s.count(1, "gem")), (1, 3));
    // The quest is done: later checks complete nothing again.
    s.run_ticks(40);
    assert_eq!(s.count(0, "minecraft:emerald"), 3);
}

#[test]
fn a_share_one_reward_goes_to_the_player_who_completed_the_quest() {
    let c = build(&format!(
        "import \"std/quests.rml\";
component m() {{
    <map title=\"T\">
        <quest id=\"q\" title=\"Q\" active>
            <step ref=\"a\" done={{n >= 1}}>\"Pull.\"</step>
            <reward share=\"one\"><gem count={{2}}/></reward>
        </quest>
        <area length={{20}}><lever on:use={{go}}/></area>
    </map>
    state n: int = 0;
    fn go() {{ n += 1; }}
}}
{GEM}"
    ));
    let lines = all_lines(&c);
    assert!(
        // std/quests.rml's `reward`: `player.give(item)` once it checked there is a player.
        lines.iter().any(|l| l
            == "give @s[type=minecraft:player] minecraft:emerald[minecraft:item_name=\"Gem\",minecraft:lore=[\"Shiny.\"],minecraft:custom_data={rml:{item:\"gem\"}}] 2"),
        "{lines:#?}"
    );
    // No step reads inventories: after an inventory change only thrown bound items (the
    // journal) are looked for.
    let poll: Vec<String> = c
        .pack
        .functions()
        .find(|(id, _)| id.path == "sys/poll")
        .map(|(_, f)| {
            f.lines()
                .iter()
                .filter(|l| !l.starts_with('#'))
                .cloned()
                .collect()
        })
        .unwrap();
    assert_eq!(poll, ["function m:sys/bound/drops", "return 1"]);
    let mut s = loaded(&c);
    s.join("sam");
    pull_as(&c, &mut s, Some(1));
    assert_eq!((s.count(0, "gem"), s.count(1, "gem")), (0, 2));
}

#[test]
fn a_player_param_is_the_player_the_call_runs_as() {
    // Optional values follow-up (user): a `pub fn` that needs a player takes one.
    let c = build(&format!(
        "{}{GEM}",
        map(
            "concurrent fn go() { gift(player); later(); }
    pub fn gift(p: Player) { p.give(gem, 2); }
    concurrent fn later() { wait 1s; gift(player?); }",
            ""
        )
    ));
    let mut s = loaded(&c);
    s.join("sam");
    use_lever(&c, &mut s);
    assert_eq!((s.count(0, "gem"), s.count(1, "gem")), (2, 0));
    s.run_ticks(21);
    assert_eq!(
        s.count(0, "gem"),
        4,
        "after the wait, still the same player"
    );
    // Run as the server (no player): `gift(player?)` doesn't run.
    s.call("m:m/later", None);
    s.run_ticks(21);
    assert_eq!((s.count(0, "gem"), s.count(1, "gem")), (4, 0));
}

#[test]
fn item_components_are_tagged_in_chests_and_in_hands() {
    let c = build(
        &(map(
            "fn go() { }",
            "<chest><gem count={2}/><emerald/></chest>
            <villager ai={false}><gem slot=\"mainhand\"/></villager>",
        ) + GEM),
    );
    let chest = c
        .world
        .chunks()
        .flat_map(|(_, ch)| ch.block_entities().values())
        .find_map(|b| match b {
            crate::world::BlockEntity::Container { items, .. } => Some(items.clone()),
            _ => None,
        })
        .expect("a chest");
    let tags: Vec<(Option<&str>, u8)> = chest
        .iter()
        .map(|(_, s)| (s.component.as_deref(), s.count))
        .collect();
    assert_eq!(tags, vec![(Some("gem"), 2), (None, 1)]);
    let villager = c
        .world
        .chunks()
        .flat_map(|(_, ch)| ch.entities().iter())
        .find(|e| e.id == "minecraft:villager")
        .expect("a villager");
    assert_eq!(villager.equipment.len(), 1);
    assert_eq!(villager.equipment[0].0, "mainhand");
    assert_eq!(villager.equipment[0].1.component.as_deref(), Some("gem"));
}

/// Runtime `|` (docs/SCRIPT.md, "Random choices"): drawn each time it runs, every alternative
/// reachable: a line of dialogue, text with a value in it, and numbers (an int widened next to
/// a real). A compile-time `|` (a param default) stays one pick per placed instance.
#[test]
fn runtime_choices_draw_each_time_they_run() {
    let c = build(&map(
        "state n: int = 0;
    state r: real = 0.0;
    state hits: int = 3;
    fn go() {
        party.say(\"Hello.\" | \"Back again?\" | \"You have {hits} lives.\");
        n = 10 | 20 | 30;
        r = 1 | 2.5;
    }",
        "",
    ));
    assert!(warnings(&c).is_empty(), "{:?}", warnings(&c));
    let mut s = loaded(&c);
    let mut seen = Vec::new();
    // Each roll sequence: one draw for the text, one for each number.
    for (rolls, n, r) in [
        (vec![0, 0, 0], 10, 100),
        (vec![1, 1, 1], 20, 250),
        (vec![2, 2, 0], 30, 100),
    ] {
        s.log.clear();
        s.rolls = rolls.into();
        use_lever(&c, &mut s);
        seen.extend(s.said());
        assert_eq!(st(&s, "n"), Some(n));
        assert_eq!(st(&s, "r"), Some(r));
    }
    assert_eq!(
        seen,
        [
            "alex: Hello.",
            "alex: Back again?",
            "alex: You have 3 lives."
        ]
        .map(String::from)
    );
    // One `random value` per draw: 1 for the text, 2 and 1 for the number chains.
    let go = c
        .pack
        .functions()
        .find(|(id, _)| id.to_string().ends_with("/go"))
        .map(|(_, f)| f.lines().to_vec())
        .unwrap();
    let draws: Vec<&String> = go.iter().filter(|l| l.contains("random value")).collect();
    assert_eq!(draws.len(), 3, "{go:#?}");
    assert!(draws[0].contains("random value 0..2"), "{}", draws[0]);
}

/// A `build` helper returning a block id isn't compiled for the runtime by itself (it used to
/// give a "`\"oak_log\"` as a number" warning per return, e.g. `std/places.rml`'s `log_of`).
#[test]
fn build_helpers_returning_blocks_are_not_compiled_alone() {
    let c = build(&map(
        "fn go() { }
    fn log_of(birch: bool) -> Block {
        if birch { return \"birch_log\"; }
        return \"oak_log\";
    }",
        "",
    ));
    assert!(warnings(&c).is_empty(), "{:?}", warnings(&c));
    assert!(
        c.pack
            .functions()
            .all(|(id, _)| !id.to_string().ends_with("/log_of"))
    );
}

/// A function that takes a value the game has no form for (a duration, a block, a list) is for
/// markup and `build`: it isn't compiled, and doesn't warn, by itself.
#[test]
fn helpers_taking_compile_time_values_are_not_compiled_alone() {
    let c = build(&map(
        "fn go() { }
    fn tiers(d: duration, b: Block, ns: [int]) -> int {
        return if d > 1m && ns.len() > 1 && b == \"stone\" { 2 } else { 1 };
    }",
        "<chest><bread count={tiers(90s, \"stone\", [1, 2])}/></chest>",
    ));
    assert!(warnings(&c).is_empty(), "{:?}", warnings(&c));
    assert!(
        c.pack
            .functions()
            .all(|(id, _)| !id.to_string().ends_with("/tiers"))
    );
}

#[test]
fn a_debug_build_adds_a_book_whose_lines_teleport_and_start_functions() {
    let src = r#"component lamp() -> Prop {
    <lantern/>
    state lit: bool = false;
    state late: bool = false;
    pub fn light() { lit = true; }
    pub concurrent fn later() { wait 1s; late = true; }
    pub fn dim(n: int) { lit = n > 0; }
    fn hidden() { lit = false; }
}
component m() {
    <map title="T">
        <area length={20}>
            <lamp id="lamp"/>
        </area>
    </map>
}
"#;
    let checked = check_str(src);
    assert_eq!(
        checked.errors(),
        0,
        "{}",
        checked.program.render_diagnostics()
    );
    let opts = crate::compile::Options {
        debug: true,
        ..Default::default()
    };
    let c = crate::compile::compile_opts(&checked, 0, &opts).expect("build");
    let labels: Vec<(&str, &str)> = c
        .report
        .debug
        .iter()
        .map(|e| (e.section, e.label.as_str()))
        .collect();
    // Public functions without parameters only; the area and the `#id` as teleports.
    assert_eq!(
        labels,
        [
            ("Areas", "road"),
            ("Places", "lamp"),
            ("Events", "lamp.light()"),
            ("Events", "lamp.later()"),
            ("State", "show state"),
        ]
    );
    let entry = |label: &str| {
        c.report
            .debug
            .iter()
            .find(|e| e.label == label)
            .expect(label)
            .clone()
    };
    // The book is given when a player is placed; its lines set the trigger.
    let lines = |name: &str| {
        c.pack
            .functions()
            .find(|(id, _)| id.to_string() == name)
            .unwrap_or_else(|| panic!("{name}"))
            .1
            .lines()
            .join("\n")
    };
    let book = lines("m:sys/debug/book");
    assert!(
        book.contains("give @s[type=minecraft:player] minecraft:written_book["),
        "{book}"
    );
    let light = entry("lamp.light()");
    let click = format!(
        "{{text:\"> lamp.light()\\n\",color:\"dark_blue\",click_event:{{action:\"run_command\",command:\"/trigger m.debug set {}\"}}}}",
        light.number
    );
    assert!(book.contains(&click), "{book}");
    assert!(lines("m:player/place").contains("function m:sys/debug/book"));

    let mut s = loaded(&c);
    let lamp = |s: &Sim, v: &str| s.score(&format!("#m/map/area/lamp.{v}"), "m.state");
    // The map's tick function (the interpreter runs only the frames' by itself).
    let tick = |s: &mut Sim| {
        s.call("m:tick", None);
    };
    tick(&mut s); // enables the trigger
    assert!(s.trigger(0, "m.debug", light.number));
    tick(&mut s);
    assert_eq!(lamp(&s, "lit"), Some(1));
    assert_eq!(s.score("alex", "m.debug"), Some(0));
    // A function that waits runs on its frame.
    assert!(s.trigger(0, "m.debug", entry("lamp.later()").number));
    tick(&mut s);
    s.run_ticks(5);
    assert_eq!(lamp(&s, "late"), Some(0));
    s.run_ticks(30);
    assert_eq!(lamp(&s, "late"), Some(1));
    // A teleport to the `#id`.
    let place = entry("lamp");
    let at = place.at.expect("a teleport");
    assert!(s.trigger(0, "m.debug", place.number));
    tick(&mut s);
    let tp = format!("tp @s {}", crate::version::commands::pos(at));
    assert!(s.log.iter().any(|l| l.contains(&tp)), "{tp} in {:?}", s.log);

    // Without --debug nothing of it is compiled.
    let plain = crate::compile::compile(&checked, 0).expect("build");
    assert!(plain.report.debug.is_empty());
    for (id, f) in plain.pack.functions() {
        assert!(!id.to_string().contains("debug"), "{id}");
        assert!(f.lines().iter().all(|l| !l.contains("debug")), "{id}");
    }
}

#[test]
fn particle_rings_discs_and_waves() {
    // docs/SCRIPT.md, "Particles": a ring is one command per point; a wave's later steps are
    // scheduled functions, and the handler goes on at once.
    let c = build(&map(
        "state after: int = 0;
    fn go() {
        particles(here, \"end_rod\", count: 100, ring: 12);
        particles(here, \"glow\", count: 40, spread: 0.5, disc: 4);
        particles(here, \"end_rod\", count: 80, ring: 8, wave: 8t);
        after = 1;
    }",
        "",
    ));
    let go: Vec<String> = c
        .pack
        .functions()
        .find(|(id, _)| id.to_string() == "m:m/go")
        .map(|(_, f)| f.lines().to_vec())
        .expect("go");
    let rings = go
        .iter()
        .filter(|l| l.starts_with("particle minecraft:end_rod") && l.ends_with(" 0 0 0 0 2"))
        .count();
    assert_eq!(rings, 50, "{go:#?}"); // 2π·12/1.5 points, 2 each
    assert!(
        go.iter()
            .any(|l| l.starts_with("particle minecraft:glow") && l.contains(" 0.75 0.5 0.75 0 ")),
        "{go:#?}"
    );
    // The wave: steps of 2 ticks, the first now, three scheduled.
    let scheduled: Vec<&String> = go
        .iter()
        .filter(|l| l.starts_with("schedule function"))
        .collect();
    assert_eq!(scheduled.len(), 3, "{scheduled:?}");
    assert!(scheduled.iter().all(|l| l.ends_with("t append")));
    assert!(scheduled[2].ends_with(" 8t append"), "{scheduled:?}");
    let mut s = loaded(&c);
    use_lever(&c, &mut s);
    assert_eq!(st(&s, "after"), Some(1));
    s.run_ticks(10);
    assert!(s.scheduled.is_empty());
}

#[test]
fn particle_offsets_and_sines_are_folded_when_compiled() {
    // `offset: vec(x, y, z)` moves the spot; `sin`/`cos` of known angles are constants.
    let c = build(&map(
        "state after: int = 0;
    fn go() {
        particles(here, \"glow\", count: 3);
        let up = vec(0.0, 2.0, 0.0);
        particles(here, \"glow\", count: 4, offset: up);
        particles(here, \"glow\", count: 5, offset: vec(10.0 * cos(60.0), 0.5, 10.0 * sin(-90.0)));
        after = 1;
    }",
        "",
    ));
    let go: Vec<String> = c
        .pack
        .functions()
        .find(|(id, _)| id.to_string() == "m:m/go")
        .map(|(_, f)| f.lines().to_vec())
        .expect("go");
    let pos = |n: &str| -> [f64; 3] {
        let l = go
            .iter()
            .find(|l| l.starts_with("particle minecraft:glow") && l.ends_with(&format!(" 0 {n}")))
            .unwrap_or_else(|| panic!("{n} in {go:#?}"));
        let w: Vec<f64> = l
            .split(' ')
            .skip(2)
            .take(3)
            .map(|x| x.parse().expect("num"))
            .collect();
        [w[0], w[1], w[2]]
    };
    let base = pos("3");
    assert_eq!(pos("4"), [base[0], base[1] + 2.0, base[2]]);
    assert_eq!(pos("5"), [base[0] + 5.0, base[1] + 0.5, base[2] - 10.0]);
}

#[test]
fn particle_shape_errors() {
    for (call, want) in [
        (
            "particles(here, \"glow\", ring: 3, disc: 3);",
            "both `ring:` and `disc:`",
        ),
        (
            "particles(here, \"glow\", wave: 1s);",
            "`wave:` without `ring:` or `disc:`",
        ),
        ("particles(here, \"glow\", ring: 0);", "a radius of 0"),
    ] {
        let src = map(&format!("fn go() {{ {call} }}"), "");
        let checked = check_str(&src);
        assert_eq!(
            checked.errors(),
            0,
            "{}",
            checked.program.render_diagnostics()
        );
        let errs = match compile(&checked, 0) {
            Ok(_) => panic!("{call} should fail"),
            Err(d) => d
                .iter()
                .map(|d| d.render(&checked.program.sources))
                .collect::<String>(),
        };
        assert!(errs.contains(want), "{call}: {errs}");
    }
}

/// `is` at run time: a kind tests its subkinds too (a hill is a `Region`), and a group-rooted
/// component is what its group holds (a `<yard>` of props is a `Prop`; before, its kind was
/// unknown and the test was false).
#[test]
fn runtime_is_knows_subkinds_and_group_rooted_components() {
    let src = r#"component yard() { <group><barrel/></group> }
component m() {
    <map title="T">
        <area><lever on:use={go}/><hill id="h" size={7x7} rise={3}/><yard id="y"/></area>
    </map>
    state a: int = 0; state b: int = 0; state c: int = 0; state d: int = 0;
    fn go() {
        let h: ref Element = #h;
        if h is ref Region { a = 1; }
        if h is ref Landform { b = 1; }
        let y: ref Element = #y;
        if y is ref Prop { c = 1; }
        if y is ref Region { d = 1; }
    }
}
"#;
    let c = build(src);
    let mut s = loaded(&c);
    use_lever(&c, &mut s);
    assert_eq!(
        [st(&s, "a"), st(&s, "b"), st(&s, "c"), st(&s, "d")],
        [Some(1), Some(1), Some(1), Some(0)]
    );
}
