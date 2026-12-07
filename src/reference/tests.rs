//! What the reference says about hand-written programs whose meaning can be read off.

use super::*;
use crate::check::check_str;

/// A map `m` with these members.
fn map(members: &str) -> Checked {
    let ck = check_str(&format!(
        "component m() {{ <map title=\"T\"><area length={{20}}/></map> {members} }}"
    ));
    assert_eq!(ck.errors(), 0, "{}", ck.program.render_diagnostics());
    ck
}

/// Runs `play` on the loaded map, with Alex (0) and Bo (1) in the game.
fn play<T>(members: &str, play: impl FnOnce(&mut Machine<'_>) -> T) -> T {
    let ck = map(members);
    let ex = crate::expand::expand_map(&ck, 0);
    let mut m = Machine::new(&ck, ex.root.as_ref().unwrap(), &ex.initial.index);
    m.join("alex");
    m.join("bo");
    m.load().unwrap();
    play(&mut m)
}

fn int(m: &Machine<'_>, name: &str) -> i32 {
    match m.state("m", name) {
        Some(Value::Int(n)) => *n,
        v => panic!("{name}: {v:?}"),
    }
}

/// Calls `go` as Alex, lets `ticks` pass, and gives the state `t`.
fn t_after(members: &str, ticks: u64) -> i32 {
    play(members, |m| {
        m.call("m", "go", Some(0)).unwrap();
        for _ in 0..ticks {
            m.tick().unwrap();
        }
        assert!(m.idle());
        int(m, "t")
    })
}

#[test]
fn values_are_read_left_to_right_when_they_are_reached() {
    let bump = "state t: int = 0; state n: int = 5; fn bump() -> int { n += 10; return n; }";
    let t = |body: &str| t_after(&format!("{bump} pub fn go() {{ {body} }}"), 0);
    assert_eq!(t("t = n * 100 + bump();"), 515);
    assert_eq!(t("t = bump() * 100 + n;"), 1515);
    assert_eq!(t("n += bump(); t = n;"), 20);
    assert_eq!(t("n = n + bump(); t = n;"), 20);
    assert_eq!(t("if n == 5 || bump() == 15 { t = n; }"), 5);
    assert_eq!(t("if n == 6 && bump() == 15 { } t = n;"), 5);
    assert_eq!(
        t("let x: int? = 3; let y = x ?? bump(); t = y * 10 + n;"),
        35
    );
    assert_eq!(
        t("let y = if n > 7 { bump() } else { 1 }; t = y * 10 + n;"),
        15
    );
}

#[test]
fn text_shows_each_value_when_it_is_reached() {
    let said = play(
        "state n: int = 1; fn bump() -> int { n += 1; return n; }
         pub fn go() { party.say(\"{n} {bump()} {n} {1.5 * 0.5} {n == 2}\"); player?.tell(\"hi\"); }",
        |m| {
            m.call("m", "go", Some(1)).unwrap();
            m.chat()
        },
    );
    let line = "1 2 2 0.75 true".to_string();
    assert_eq!(said, [(0, line.clone()), (1, line), (1, "hi".into())]);
}

#[test]
fn recursion_keeps_its_own_locals_and_a_shadowed_name_is_another() {
    let fact = "state t: int = 0;
        concurrent fn fact(n: int) -> int { if n < 2 { return 1; } return fact(n - 1) * n; }
        pub fn go() { let x = fact(5); if x > 1 { let x = 1; t = x; } t += x; }";
    assert_eq!(t_after(fact, 0), 121);
}

/// `f` comes back to itself through a `when`: once, from the middle of the first call.
fn re_entry(policy: &str) -> i32 {
    t_after(
        &format!(
            "state t: int = 0; state hits: int = 0;
             {policy} fn f(k: int) {{ t = t * 10 + k; hits += 1; t = t * 10 + k; }}
             concurrent when hits == 1 {{ f(2); t = t * 10 + 7; }}
             pub fn go() {{ f(1); t = t * 10 + 9; }}"
        ),
        0,
    )
}

#[test]
fn a_function_that_comes_back_to_itself_follows_its_policy() {
    assert_eq!(re_entry("concurrent"), 122719);
    assert_eq!(re_entry("exclusive"), 1719);
    // The second call runs when the first has ended, before its caller goes on.
    assert_eq!(re_entry("queued"), 171229);
    // The first call stops where it is; the `when` block goes on, nobody waited for it.
    assert_eq!(re_entry("restarting"), 12279);
}

#[test]
fn restarting_stops_everything_the_call_waits_for() {
    let t = t_after(
        "state t: int = 0; state n: int = 0;
         restarting fn f() { n += 1; if n == 1 { t = t * 10 + g() + 4; } t = t * 10 + 5; }
         concurrent fn g() -> int { f(); t = t * 10 + 6; return 1; }
         pub fn go() { f(); t = t * 10 + 9; }",
        0,
    );
    assert_eq!(t, 59);
}

#[test]
fn every_when_that_reads_a_state_is_checked_in_source_order() {
    let t = t_after(
        "state t: int = 0; state n: int = 0; state other: int = 0;
         when n > 1 { t = t * 10 + 1; }
         when n changes { t = t * 10 + 2; }
         when n * 2 > 2 { t = t * 10 + 3; }
         when other changes { t = t * 10 + 4; }
         pub fn go() { n = 1; n = 1; n = 2; n = 3; n = 0; n = 2; }",
        0,
    );
    assert_eq!(t, 212_322_123);
}

#[test]
fn calls_that_wait_run_beside_each_other() {
    // Each call has its own local; a started call runs at once, up to its first wait.
    let t = t_after(
        "state t: int = 0;
         concurrent fn slow(k: int) { let mine = k; t = t * 10 + mine; wait 2t; t = t * 10 + mine; }
         pub concurrent fn go() { fork slow(1); t = t * 10 + 7; slow(2); t = t * 10 + 8; }",
        5,
    );
    assert_eq!(t, 172128);
    let t = t_after(
        "state t: int = 0; state open: bool = false;
         concurrent fn slow(k: int) { wait until open; t = t * 10 + k; }
         concurrent fn opens() { wait 3t; open = true; }
         pub concurrent fn go() { parallel { slow(1); opens(); slow(2); } t = t * 10 + 9; }",
        9,
    );
    assert_eq!(
        t, 219,
        "the second looks again in the tick it opens, the first in the next"
    );
}

/// Two calls of a function that waits, the second while the first runs; then 20 ticks.
fn overlap(policy: &str) -> i32 {
    play(
        &format!(
            "state t: int = 0; state k: int = 0;
             {policy} fn f(n: int) {{ t = t * 10 + n; wait 3t; t = t * 10 + n; }}
             pub concurrent fn go() {{ k += 1; let mine = k; f(mine); t = t * 10 + mine + 4; }}"
        ),
        |m| {
            m.call("m", "go", Some(0)).unwrap();
            m.tick().unwrap();
            m.call("m", "go", None).unwrap();
            for _ in 0..20 {
                m.tick().unwrap();
            }
            assert!(m.idle());
            int(m, "t")
        },
    )
}

#[test]
fn overlapping_calls_follow_their_policy() {
    assert_eq!(overlap("concurrent"), 121526);
    assert_eq!(overlap("exclusive"), 1615);
    assert_eq!(overlap("queued"), 115226);
    // The new call runs at once, in place of the old one; the old one's caller goes on after.
    assert_eq!(overlap("restarting"), 12526);
}

#[test]
fn an_event_reaches_bindings_then_handlers_and_bubbles() {
    let ck = check_str(
        "component inner() { <record/> pub fn go() { emit hit(3); } }
         component outer() { <record><inner ref=\"i\" on:hit={bound}/></record>
             pub state t: int = 0;
             fn bound(n: int) { t = t * 10 + n; }
             on hit(n: int) { t = t * 10 + n + 1; }
             on hit(n: int) { t = t * 10 + n + 2; }
             bubble hit;
             pub fn go() { i.go(); } }
         component m() { <map title=\"T\"><area length={20}/><outer ref=\"o\" on:hit={top}/></map>
             state t: int = 0; fn top(n: int) { t = n; } }",
    );
    assert_eq!(ck.errors(), 0, "{}", ck.program.render_diagnostics());
    let ex = crate::expand::expand_map(&ck, 0);
    let root = ex.root.as_ref().unwrap();
    let mut m = Machine::new(&ck, root, &ex.initial.index);
    m.load().unwrap();
    let outer = root.walk().into_iter().find(|n| n.tag == "outer").unwrap();
    let outer = outer.path.to_string();
    m.call(&outer, "go", None).unwrap();
    assert_eq!(m.state(&outer, "t"), Some(&Value::Int(345)));
    assert_eq!(m.state("m", "t"), Some(&Value::Int(3)));
}

#[test]
fn rolls_are_all_low_or_all_high() {
    let src = "state t: int = 0;
        pub fn go() { t = (2~5) * 10 + (7 | 8 | 9); if chance(0.5) { t = -t; } }";
    let go = |rolls| {
        play(src, |m| {
            m.rolls = rolls;
            m.call("m", "go", None).unwrap();
            int(m, "t")
        })
    };
    assert_eq!((go(Rolls::Low), go(Rolls::High)), (-27, 59));
}

// --- questions --------------------------------------------------------------------------------

fn ticks(m: &mut Machine<'_>, n: u64) {
    for _ in 0..n {
        m.tick().unwrap();
    }
}

/// What player `p` was told, without the "Choose:" lines.
fn told(m: &Machine<'_>, p: usize) -> Vec<String> {
    let mut v: Vec<String> = m
        .chat()
        .into_iter()
        .filter(|(to, _)| *to == p)
        .map(|(_, t)| t)
        .collect();
    v.retain(|t| t != "Choose:");
    v
}

const TALK: &str = "state t: int = 0;
    pub exclusive fn talk() {
        choose { \"Yes\" => t = 1, \"No\" => t = 2, }
        player?.tell(\"thanks\");
    }";

#[test]
fn the_second_player_is_shown_the_open_question_and_may_answer_it() {
    play(TALK, |m| {
        m.call("m", "talk", Some(0)).unwrap();
        assert!(!m.answer(1, "No"), "Bo wasn't asked");
        ticks(m, 2);
        m.call("m", "talk", Some(1)).unwrap();
        assert_eq!(told(m, 1), ["  [Yes]", "  [No]"]);
        // Asked again at once, nobody sees it twice; after a second they do.
        m.call("m", "talk", Some(1)).unwrap();
        assert_eq!(told(m, 1).len(), 2);
        ticks(m, AGAIN);
        m.call("m", "talk", Some(1)).unwrap();
        assert_eq!(told(m, 1).len(), 4);
        assert!(m.answer(1, "No") && m.answer(0, "Yes"));
        ticks(m, 1);
        assert_eq!(int(m, "t"), 2, "the first answer counts");
        assert_eq!(told(m, 0), ["  [Yes]", "  [No]", "bo: No"]);
        assert_eq!(told(m, 1)[4..], ["bo: No", "thanks"]);
        assert!(m.idle());
    });
}

#[test]
fn a_question_stays_open_while_anyone_who_was_shown_it_is_there() {
    play(TALK, |m| {
        m.call("m", "talk", Some(0)).unwrap();
        m.call("m", "talk", Some(1)).unwrap();
        m.leave(0);
        ticks(m, 5);
        assert!(!m.idle() && m.answer(1, "Yes"));
        ticks(m, 1);
        assert_eq!(int(m, "t"), 1);
        // The only one asked leaves: nothing is chosen.
        m.call("m", "talk", Some(1)).unwrap();
        m.leave(1);
        ticks(m, 2);
        assert!(m.idle());
        assert_eq!(int(m, "t"), 1);
    });
}

#[test]
fn every_open_question_of_a_locking_call_is_shown_again() {
    // One in a function a branch waits for, one in the other branch (started first, so it goes
    // on first).
    let src = "state a: int = 0; state b: int = 0;
        concurrent fn ask() { choose { \"Left\" => a = 1, \"Right\" => a = 2, } player?.tell(\"ask\"); }
        pub exclusive fn talk() {
            parallel { ask(); choose { \"Up\" => b = 1, \"Down\" => b = 2, } }
            player?.tell(\"talk\");
        }";
    play(src, |m| {
        m.call("m", "talk", Some(0)).unwrap();
        ticks(m, 1);
        m.call("m", "talk", Some(1)).unwrap();
        assert_eq!(told(m, 1), ["  [Left]", "  [Right]", "  [Up]", "  [Down]"]);
        assert!(m.answer(1, "Right") && m.answer(0, "Up"));
        ticks(m, 1);
        assert_eq!((int(m, "a"), int(m, "b")), (2, 1));
        // `player` is who answered where the question stands; the function around it keeps its own.
        assert_eq!(told(m, 1)[4..], ["alex: Up", "bo: Right", "ask"]);
        assert_eq!(told(m, 0).last().unwrap(), "talk");
    });
}

#[test]
fn queued_calls_wait_their_turn_and_concurrent_ones_lock_nothing() {
    play(&TALK.replace("exclusive", "queued"), |m| {
        m.call("m", "talk", Some(0)).unwrap();
        m.call("m", "talk", Some(1)).unwrap();
        assert_eq!(told(m, 1).len(), 2);
        assert!(m.answer(1, "Yes"));
        ticks(m, 2);
        // Bo's own call asks him now.
        assert_eq!(told(m, 1)[2..], ["bo: Yes", "thanks", "  [Yes]", "  [No]"]);
    });
    play(&TALK.replace("exclusive", "restarting"), |m| {
        m.call("m", "talk", Some(0)).unwrap();
        m.call("m", "talk", Some(1)).unwrap();
        assert!(!m.answer(0, "Yes"), "Alex's question is gone");
        assert!(m.answer(1, "Yes"));
    });
}
