//! Tests of the play-test runtime fixes, run in the interpreter ([`super::sim`]): sequential
//! quest steps and `advance()`, the quest log, `choose` (dialog and chat, conditions, the
//! chooser leaving or being taken over), and pickups.

use super::sim::Sim;
use crate::check::check_str;
use crate::compile::{Choices, Compiled, Options, compile, compile_opts};
use crate::syntax::diag::Severity;

fn build_with(src: &str, choices: Choices) -> Compiled {
    let checked = check_str(src);
    assert_eq!(
        checked.errors(),
        0,
        "{}",
        checked.program.render_diagnostics()
    );
    let r = match choices {
        Choices::Chat => compile(&checked, 0),
        Choices::Dialog => compile_opts(
            &checked,
            0,
            &Options {
                choices,
                ..Options::default()
            },
        ),
    };
    match r {
        Ok(c) => c,
        Err(d) => panic!(
            "build failed:\n{}",
            d.iter()
                .map(|d| d.render(&checked.program.sources))
                .collect::<String>()
        ),
    }
}

fn build(src: &str) -> Compiled {
    build_with(src, Choices::Chat)
}

/// A map `m` with one lever (`on:use={go}`), plus `members` and extra `markup` in its area
/// (which may use std/quests.rml).
fn map(members: &str, markup: &str) -> String {
    format!(
        "import \"std/quests.rml\";
component m() {{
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

fn loaded(c: &Compiled) -> Sim {
    let mut s = Sim::new(&c.pack);
    s.join("alex");
    s.call("m:load", None);
    s
}

fn st(s: &Sim, name: &str) -> Option<i32> {
    s.score(&format!("#m.{name}"), "m.state")
}

/// Runs the handler of the first `event` binding as player `p`.
fn fire(c: &Compiled, s: &mut Sim, event: &str, p: usize) {
    let h = c
        .report
        .handlers
        .iter()
        .find(|h| h.event == event)
        .unwrap_or_else(|| panic!("a {event} handler"));
    s.call(&h.function.to_string(), Some(p));
}

fn warnings(c: &Compiled) -> Vec<String> {
    c.diagnostics
        .iter()
        .filter(|d| d.severity == Severity::Warning)
        .map(|d| d.message.clone())
        .collect()
}

/// A progress flag of the map's only quest (`step: None`) or of its `step`-th step (0-based).
fn progress(c: &Compiled, s: &Sim, step: Option<usize>, flag: &str) -> Option<i32> {
    let steps: Vec<String> = c
        .report
        .records_of("step")
        .into_iter()
        .map(|(p, _)| p)
        .collect();
    let name = match step {
        Some(i) => format!("#{}.{flag}", steps[i]),
        // The quest holds the steps in its record (`ref="parts"`): `<quest>/parts/<step>`.
        None => {
            let record = steps[0].rsplit_once('/').unwrap().0;
            format!("#{}.{flag}", record.rsplit_once('/').unwrap().0)
        }
    };
    s.score(&name, "m.state")
}

// --- quests -----------------------------------------------------------------------------------

#[test]
fn a_quest_tells_of_each_step_and_of_its_end_apart() {
    let c = build(&map(
        "state done: int = 0;
    state progress: int = 0;
    state one: int = 0;
    state both: int = 0;
    fn go() { #q.advance(); }
    fn quest_done() { done += 1; both = both * 10 + 2; }
    fn stepped() { progress += 1; both = both * 10 + 1; }
    fn first() { one += 1; }",
        "<quest id=\"q\" title=\"Q\" active on:done={quest_done} on:progress={stepped}>
            <step on:completed={first}>\"A.\"</step>
            <step>\"B.\"</step>
            <step>\"C.\"</step>
        </quest>",
    ));
    let mut s = loaded(&c);
    for (progress, done) in [(1, 0), (2, 0), (3, 1)] {
        fire(&c, &mut s, "use", 0);
        assert_eq!(
            (st(&s, "progress"), st(&s, "done"), st(&s, "one")),
            (Some(progress), Some(done), Some(1))
        );
    }
    // The last step first, then the quest.
    assert_eq!(st(&s, "both"), Some(1112));
}

#[test]
fn quest_steps_are_done_in_order_and_watched_only_while_active() {
    let c = build(&map(
        "state a: int = 0;
    state b: int = 0;
    fn go() { b = 1; }
    pub fn first() { a = 1; }",
        "<quest id=\"q\" title=\"Q\" active>
            <step ref=\"one\" done={a >= 1}>\"Do A.\"</step>
            <step ref=\"two\" done={b >= 1}>\"Do B.\"</step>
        </quest>",
    ));
    let mut s = loaded(&c);
    // `two`'s condition holds first, but `two` isn't active yet.
    fire(&c, &mut s, "use", 0);
    assert_eq!(progress(&c, &s, Some(1), "completed"), Some(0));
    assert_eq!(progress(&c, &s, Some(0), "completed"), Some(0));
    assert_eq!(progress(&c, &s, None, "completed"), Some(0));
    // Doing A completes `one`; `two` is active now and already holds; so is the quest done.
    s.call("m:m/first", Some(0));
    assert_eq!(progress(&c, &s, Some(0), "completed"), Some(1));
    assert_eq!(progress(&c, &s, Some(1), "completed"), Some(1));
    assert_eq!(progress(&c, &s, None, "completed"), Some(1));
    let said = s.said();
    let i = said.iter().position(|l| l.contains("Done: Do A.")).unwrap();
    let j = said.iter().position(|l| l.contains("Done: Do B.")).unwrap();
    assert!(i < j, "{said:?}");
    assert!(
        said.iter().any(|l| l.contains("[Q] Next: Do B.")),
        "{said:?}"
    );
}

#[test]
fn a_quest_given_up_can_be_started_again() {
    let c = build(&map(
        "state a: int = 0;
    state left: int = 0;
    fn go() { #q.abandon(); }
    pub fn begin() { #q.start(); }
    pub fn act() { a = 1; }
    pub fn next() { #q.advance(); }
    fn given_up() { left += 1; a = 0; }",
        "<quest id=\"q\" title=\"Q\" on:abandoned={given_up}>
            <step ref=\"one\" done={a >= 1}>\"Do A.\"</step>
            <step ref=\"two\">\"Two.\"</step>
        </quest>",
    ));
    let mut s = loaded(&c);
    // Not running: nothing to give up.
    fire(&c, &mut s, "use", 0);
    assert_eq!(st(&s, "left"), Some(0));
    for round in 1..=2 {
        s.call("m:m/begin", Some(0));
        assert_eq!(progress(&c, &s, Some(0), "active"), Some(1));
        s.call("m:m/act", Some(0));
        assert_eq!(progress(&c, &s, Some(0), "completed"), Some(1));
        assert_eq!(progress(&c, &s, Some(1), "active"), Some(1));
        fire(&c, &mut s, "use", 0);
        assert_eq!(st(&s, "left"), Some(round));
        assert_eq!(progress(&c, &s, None, "started"), Some(0));
        for step in [0, 1] {
            assert_eq!(progress(&c, &s, Some(step), "active"), Some(0));
            assert_eq!(progress(&c, &s, Some(step), "completed"), Some(0));
        }
    }
    assert!(s.said().iter().any(|l| l.contains("Quest given up: Q")));
    // Done, it is past giving up.
    s.call("m:m/begin", Some(0));
    s.call("m:m/act", Some(0));
    s.call("m:m/next", Some(0));
    assert_eq!(progress(&c, &s, None, "completed"), Some(1));
    fire(&c, &mut s, "use", 0);
    assert_eq!(st(&s, "left"), Some(2));
    assert_eq!(progress(&c, &s, None, "completed"), Some(1));
}

#[test]
fn advance_completes_the_active_step_and_complete_finishes_the_quest() {
    let c = build(&map(
        "fn go() { #q.advance(); }
    pub fn finish() { #q.complete(); }
    pub fn begin() { #q.start(); }
    state on_two: bool = false;
    pub fn ask() { on_two = #q.two.active; }",
        "<quest id=\"q\" title=\"Q\">
            <step ref=\"one\">\"One.\"</step>
            <step ref=\"two\">\"Two.\"</step>
            <step ref=\"three\">\"Three.\"</step>
        </quest>",
    ));
    let mut s = loaded(&c);
    // Not started: advance does nothing.
    fire(&c, &mut s, "use", 0);
    assert_eq!(progress(&c, &s, Some(0), "completed"), Some(0));
    s.call("m:m/begin", Some(0));
    s.call("m:m/ask", Some(0));
    assert_eq!(
        st(&s, "on_two"),
        Some(0),
        "step two isn't active before one"
    );
    fire(&c, &mut s, "use", 0);
    assert_eq!(progress(&c, &s, Some(0), "completed"), Some(1));
    assert_eq!(progress(&c, &s, Some(1), "completed"), Some(0));
    s.call("m:m/ask", Some(0));
    assert_eq!(st(&s, "on_two"), Some(1));
    fire(&c, &mut s, "use", 0);
    assert_eq!(progress(&c, &s, Some(1), "completed"), Some(1));
    assert_eq!(progress(&c, &s, Some(2), "completed"), Some(0));
    assert_eq!(progress(&c, &s, None, "completed"), Some(0));
    s.call("m:m/finish", Some(0));
    assert_eq!(progress(&c, &s, None, "completed"), Some(1));
    // Steps not done stay so; advancing a finished quest does nothing.
    fire(&c, &mut s, "use", 0);
    assert_eq!(progress(&c, &s, Some(2), "completed"), Some(0));
}

#[test]
fn the_quest_log_shows_running_quests_and_their_active_step() {
    let c = build(&map(
        "fn go() { #q.advance(); }
    pub fn begin() { #q.start(); }",
        "<quest id=\"q\" title=\"Find the Cat\">
            <step ref=\"find\">\"Look past the gate.\"</step>
            <step ref=\"home\">\"Tell Pip.\"</step>
        </quest>
        <quest id=\"r\" title=\"Main\" active>
            <step ref=\"walk\">\"Walk.\"</step>
        </quest>",
    ));
    // No sidebar (user, second play-test): the journal and chat are the quest UI.
    for (id, f) in c.pack.functions() {
        for l in f.lines() {
            assert!(
                !l.contains("setdisplay") && !l.contains("display name"),
                "{id}: {l}"
            );
        }
    }
    let mut s = loaded(&c);
    s.call("m:m/begin", Some(0));
    let said = s.said();
    assert!(
        said.iter()
            .any(|l| l == "alex: New quest: Find the Cat  (right-click your Quest Journal)"),
        "{said:?}"
    );
    assert!(
        said.iter()
            .any(|l| l == "alex: [Find the Cat] Next: Look past the gate.")
    );
    fire(&c, &mut s, "use", 0);
    fire(&c, &mut s, "use", 0);
    assert!(
        s.said()
            .iter()
            .any(|l| l == "alex: Quest complete: Find the Cat")
    );
    // The journal (std/quests.rml): using it shows every quest started, in chat, for that
    // player only.
    s.join("sam");
    s.call("m:item/quest_journal", Some(0));
    let shown = s.said();
    let new: Vec<&String> = shown.iter().filter(|l| l.starts_with("alex:")).collect();
    for want in [
        "alex: == Quests ==",
        "alex: Find the Cat (complete)",
        "alex:   [x] Look past the gate.",
        "alex:   [x] Tell Pip.",
        "alex: Main",
        "alex:   [ ] Walk.",
    ] {
        assert!(new.iter().any(|l| *l == want), "{want} in {new:?}");
    }
    assert!(!shown.iter().any(|l| l.starts_with("sam: == Quests")));
    // It can be used again.
    let before = s.said().len();
    s.call("m:item/quest_journal", Some(0));
    assert!(s.said().len() > before);
}

const JOURNAL_QUEST: &str = "<quest id=\"q\" title=\"Errand\" active>
            <step ref=\"a\">\"Go.\"</step>
        </quest>";

const JOURNAL: &str = "quest_journal";
const JOURNAL_SPENT: &str = "quest_journal(spent)";

#[test]
fn every_player_gets_a_bound_quest_journal_and_using_it_shows_the_log() {
    let c = build(&map("fn go() { }", JOURNAL_QUEST));
    let adv = c
        .pack
        .advancements()
        .find(|(id, _)| id.path == "item/quest_journal")
        .map(|(_, a)| a.to_string())
        .expect("the journal's advancement");
    assert!(adv.contains("minecraft:consume_item"), "{adv}");
    let mut s = loaded(&c);
    // Placing a new player (their first join) gives them one at once, bound.
    s.call("m:player/place", Some(0));
    assert_eq!(s.count(0, JOURNAL), 1);
    let gives: Vec<&String> = s.log.iter().filter(|l| l.contains("give")).collect();
    assert!(gives.is_empty(), "{gives:?}");
    let give = c
        .pack
        .functions()
        .flat_map(|(_, f)| f.lines().to_vec())
        .find(|l| {
            l.contains("run give ") && l.contains("quest_journal")
                || l.starts_with("give") && l.contains("quest_journal")
        })
        .expect("the journal's give");
    assert!(give.contains("bound:1b"), "{give}");
    assert!(give.contains("minecraft:use_remainder="), "{give}");
    // Using it: the advancement's reward shows the log; the hand holds the spent copy
    // (`use_remainder`), which the next tick makes a full journal again.
    s.inventories[0].retain(|(k, _)| k != JOURNAL);
    s.inventories[0].insert(0, (JOURNAL_SPENT.into(), 1));
    s.call("m:item/quest_journal", Some(0));
    assert!(
        s.log
            .iter()
            .any(|l| l == "alex: advancement revoke @s only m:item/quest_journal"),
        "{:?}",
        s.log
    );
    assert!(s.said().iter().any(|l| l == "alex:   [ ] Go."));
    s.run_ticks(1);
    assert_eq!(s.inventories[0][0], (JOURNAL.to_string(), 1));
    assert_eq!(s.count(0, JOURNAL_SPENT), 0);
    // Coming back (`on join`, not first) gives no second one; a new player gets theirs.
    s.set("alex", "m.left", 1);
    s.call("m:tick", None);
    assert_eq!(s.score("alex", "m.left"), None);
    assert_eq!(s.count(0, JOURNAL), 1);
    s.join("sam");
    s.call("m:player/place", Some(1));
    assert_eq!(s.count(1, JOURNAL), 1);
    // Bound items come back after a death or a drop: the wait runs each tick while any do.
    let tick: Vec<String> = c
        .pack
        .functions()
        .find(|(id, _)| id.path == "tick")
        .map(|(_, f)| f.lines().to_vec())
        .unwrap();
    assert!(
        tick.iter()
            .any(|l| l.contains("scores={m.bound=1..}") && l.ends_with("m:sys/bound/wait")),
        "{tick:?}"
    );
    s.set("alex", "m.bound", 1);
    s.call("m:tick", None);
    assert_eq!(s.score("alex", "m.bound"), None, "nothing to wait for");
}

#[test]
fn a_map_without_quests_has_no_journal() {
    let c = build(&map("fn go() { }", ""));
    assert!(
        !c.pack
            .functions()
            .any(|(id, _)| id.path.contains("journal") || id.path.starts_with("item/"))
    );
    assert!(
        !c.pack
            .advancements()
            .any(|(id, _)| id.path.contains("journal") || id.path.starts_with("item/"))
    );
}

#[test]
fn pips_quest_needs_the_cat_found_before_it_completes() {
    let c = build(
        "import \"std/quests.rml\";
component m() {
    <map title=\"T\">
        <area length={20}>
            <villager ref=\"pip\" name=\"Pip\" ai={false} on:talk={talk}>
                <quest id=\"biscuit\" title=\"Where's Biscuit?\">
                    <step ref=\"find\">\"Find the cat.\"</step>
                    <step ref=\"return_home\">\"Tell Pip.\"</step>
                </quest>
            </villager>
            <cat ref=\"cat\" name=\"Biscuit\" on:talk={found}/>
        </area>
    </map>
    fn talk() {
        if !#biscuit.started {
            #biscuit.start();
        } else if #biscuit.return_home.active {
            #biscuit.complete();
        }
    }
    fn found() {
        if !#biscuit.find.active { return; }
        #biscuit.advance();
    }
}
",
    );
    let mut s = loaded(&c);
    let pip = c
        .report
        .handlers
        .iter()
        .find(|h| h.function.to_string().ends_with("/talk"))
        .unwrap()
        .function
        .to_string();
    let cat = c
        .report
        .handlers
        .iter()
        .find(|h| h.function.to_string().ends_with("/found"))
        .unwrap()
        .function
        .to_string();
    s.call(&pip, Some(0));
    assert_eq!(progress(&c, &s, None, "started"), Some(1));
    // Talking to Pip again doesn't finish it: the cat isn't found.
    s.call(&pip, Some(0));
    s.call(&pip, Some(0));
    assert_eq!(progress(&c, &s, None, "completed"), Some(0));
    s.call(&cat, Some(0));
    assert_eq!(progress(&c, &s, Some(0), "completed"), Some(1));
    s.call(&cat, Some(0));
    assert_eq!(progress(&c, &s, Some(1), "completed"), Some(0));
    s.call(&pip, Some(0));
    assert_eq!(progress(&c, &s, None, "completed"), Some(1));
}

#[test]
fn dialogue_lines_wait_half_a_second_plus_25_characters_a_second() {
    use super::flow::stmt::read_ticks;
    assert_eq!(read_ticks(0), 10);
    assert_eq!(read_ticks(5), 14);
    assert_eq!(read_ticks(100), 90);
    assert_eq!(read_ticks(200), 160);
    assert_eq!(read_ticks(10_000), 160);
}

// --- choose -----------------------------------------------------------------------------------

const CHOOSER: &str = "state picked: int = 0;
    state after: int = 0;
    state open: bool = false;
    concurrent fn go() {
        mira: \"Well?\";
        choose {
            \"Yes.\" => { picked = 1; },
            \"Tell me more.\" if open => { picked = 2; },
            \"No.\" => {},
        }
        after += 1;
    }
    pub fn unlock() { open = true; }";

const MIRA: &str = "<villager ref=\"mira\" name=\"Mira\" ai={false}/>";

/// The dialog commands logged for player `name`.
fn dialogs<'s>(s: &'s Sim, name: &str) -> Vec<&'s String> {
    s.log
        .iter()
        .filter(|l| l.starts_with(&format!("{name}: dialog show")))
        .collect()
}

#[test]
fn choose_shows_a_dialog_to_the_chooser_and_waits_for_the_answer() {
    let c = build_with(&map(CHOOSER, MIRA), Choices::Dialog);
    assert!(warnings(&c).is_empty(), "{:?}", warnings(&c));
    let mut s = loaded(&c);
    s.join("sam");
    fire(&c, &mut s, "use", 0);
    // The line first; the dialog after it.
    assert!(dialogs(&s, "alex").is_empty());
    s.run_ticks(u64::from(super::flow::stmt::read_ticks("Well?".len())) + 1);
    let d = dialogs(&s, "alex");
    assert_eq!(d.len(), 1, "{:?}", s.log);
    let d = d[0].clone();
    assert!(d.contains("\"Yes.\"") && d.contains("\"No.\""), "{d}");
    assert!(!d.contains("Tell me more."), "a hidden option: {d}");
    assert!(
        d.contains("title:\"Mira\"") && d.contains("contents:\"Well?\""),
        "{d}"
    );
    assert!(d.contains("pause:false"), "{d}");
    assert!(dialogs(&s, "sam").is_empty(), "only the chooser sees it");
    // Waits.
    s.run_ticks(40);
    assert_eq!(st(&s, "after"), Some(0));
    // Sam can't answer for Alex (it isn't enabled for him).
    assert!(!s.trigger(1, "m.choice", 101));
    assert!(s.answer(0, "Yes."));
    s.run_ticks(1);
    assert_eq!(st(&s, "picked"), Some(1));
    assert_eq!(st(&s, "after"), Some(1));
    assert!(s.log.iter().any(|l| l == "alex: dialog clear @s"));
    assert_eq!(s.score("#sys.frames", "m.var"), Some(0), "no frame left");
}

#[test]
fn choose_honours_conditions_when_shown_and_when_answered() {
    let c = build_with(&map(CHOOSER, MIRA), Choices::Dialog);
    let mut s = loaded(&c);
    s.call("m:m/unlock", None);
    fire(&c, &mut s, "use", 0);
    s.run_ticks(40);
    let d = dialogs(&s, "alex").last().unwrap().to_string();
    assert!(d.contains("Tell me more."), "{d}");
    // The condition stops holding before the answer comes: the answer is ignored.
    s.set("#m.open", "m.state", 0);
    assert!(s.answer(0, "Tell me more."));
    s.run_ticks(2);
    assert_eq!(st(&s, "picked"), Some(0));
    assert_eq!(st(&s, "after"), Some(0), "still waiting");
    s.set("#m.open", "m.state", 1);
    assert!(s.answer(0, "Tell me more."), "asked again: enabled again");
    s.run_ticks(2);
    assert_eq!(st(&s, "picked"), Some(2));
    assert_eq!(st(&s, "after"), Some(1));
}

#[test]
fn choose_goes_on_without_a_choice_when_the_chooser_leaves() {
    let c = build_with(&map(CHOOSER, MIRA), Choices::Dialog);
    let mut s = loaded(&c);
    fire(&c, &mut s, "use", 0);
    s.run_ticks(40);
    assert_eq!(dialogs(&s, "alex").len(), 1);
    s.leave(0);
    s.run_ticks(2);
    assert_eq!(st(&s, "picked"), Some(0));
    assert_eq!(st(&s, "after"), Some(1));
    assert_eq!(s.score("#sys.frames", "m.var"), Some(0), "no frame left");
}

#[test]
fn a_newer_choose_takes_the_chooser_over() {
    let c = build(&map(CHOOSER, MIRA));
    let mut s = loaded(&c);
    fire(&c, &mut s, "use", 0);
    s.run_ticks(40);
    // Talking again while the first waits: the second choose has the player.
    fire(&c, &mut s, "use", 0);
    s.run_ticks(40);
    assert_eq!(
        st(&s, "after"),
        Some(1),
        "the first goes on without a choice"
    );
    assert!(s.answer(0, "Yes."));
    s.run_ticks(2);
    assert_eq!(st(&s, "picked"), Some(1));
    assert_eq!(st(&s, "after"), Some(2));
    assert_eq!(s.score("#sys.frames", "m.var"), Some(0));
}

#[test]
fn later_puts_the_options_in_chat_and_they_still_work() {
    let c = build_with(&map(CHOOSER, MIRA), Choices::Dialog);
    let mut s = loaded(&c);
    fire(&c, &mut s, "use", 0);
    s.run_ticks(40);
    assert!(s.answer(0, "Later"));
    s.run_ticks(2);
    let said = s.said();
    assert!(said.iter().any(|l| l == "alex:   [No.]"), "{said:?}");
    assert_eq!(st(&s, "after"), Some(0));
    assert!(s.answer(0, "No."));
    s.run_ticks(2);
    assert_eq!(st(&s, "after"), Some(1));
    assert_eq!(st(&s, "picked"), Some(0));
}

#[test]
fn choose_offers_clickable_chat_lines_by_default() {
    assert_eq!(Choices::default(), Choices::Chat);
    let c = build(&map(CHOOSER, MIRA));
    let mut s = loaded(&c);
    fire(&c, &mut s, "use", 0);
    s.run_ticks(40);
    assert!(dialogs(&s, "alex").is_empty());
    let link = s
        .log
        .iter()
        .find(|l| l.contains("[Yes.]"))
        .expect("a link")
        .clone();
    assert!(
        link.contains(
            "\"click_event\":{\"action\":\"run_command\",\"command\":\"/trigger m.choice set "
        ),
        "{link}"
    );
    assert!(!s.log.iter().any(|l| l.contains("[Tell me more.]")));
    assert!(s.answer(0, "Yes."));
    s.run_ticks(2);
    assert_eq!(st(&s, "picked"), Some(1));
}

#[test]
fn a_styled_option_label_is_a_styled_link_and_a_styled_button() {
    let chooser = "state picked: int = 0;
    concurrent fn go() {
        choose {
            <text><gold>\"Gold\"</gold>\" it is.\"</text> => { picked = 1; },
        }
    }";
    let c = build(&map(chooser, ""));
    assert!(warnings(&c).is_empty(), "{:?}", warnings(&c));
    let mut s = loaded(&c);
    fire(&c, &mut s, "use", 0);
    s.run_ticks(2);
    let link = s
        .log
        .iter()
        .find(|l| l.contains("run_command"))
        .expect("a link")
        .clone();
    assert!(
        link.contains("{\"text\":\"Gold\",\"color\":\"gold\",\"click_event\":{\"action\":\"run_command\",\"command\":\"/trigger m.choice set "),
        "{link}"
    );
    assert_eq!(
        s.render(link.split_once("tellraw @s ").unwrap().1),
        "  [Gold it is.]"
    );
    let c = build_with(&map(chooser, ""), Choices::Dialog);
    let mut s = loaded(&c);
    fire(&c, &mut s, "use", 0);
    s.run_ticks(2);
    let d = dialogs(&s, "alex");
    assert!(
        d.iter()
            .any(|l| l.contains("label:[\"\",{\"text\":\"Gold\",\"color\":\"gold\"},\" it is.\"]")),
        "{d:?}"
    );
}

#[test]
fn choose_without_a_player_goes_on_at_once() {
    let c = build(&map(
        "state after: int = 0;
    fn go() { }
    pub concurrent fn ask() {
        choose { \"A\" => { after = 5; }, }
        after += 1;
    }",
        "",
    ));
    let mut s = loaded(&c);
    s.call("m:m/ask", None);
    s.run_ticks(1);
    assert_eq!(st(&s, "after"), Some(1));
}

// --- pickups ----------------------------------------------------------------------------------

const PICKUPS: &str = "<pickup share=\"one\"><emerald count={2}/><coin/></pickup>";

fn pickup_map(members: &str) -> String {
    format!(
        "component coin() {{ <gold_nugget name=\"Coin\"/> }}
{}",
        map(
            &format!("fn go() {{ }}\n    state got: int = 0;\n    {members}"),
            &format!("<group on:pickup={{got_it}}>{PICKUPS}</group>")
        )
    )
}

#[test]
fn a_pickup_is_an_item_display_with_a_click_box() {
    let c = build(&pickup_map("fn got_it() { got += 1; }"));
    assert!(warnings(&c).is_empty(), "{:?}", warnings(&c));
    let (path, tag, _) = c
        .report
        .interactions
        .iter()
        .find(|(p, _, _)| p.ends_with("pickup"))
        .expect("a click box over the pickup")
        .clone();
    let display = c
        .world
        .chunks()
        .flat_map(|(_, ch)| ch.entities().iter())
        .find(|e| e.id == "minecraft:item_display")
        .expect("the item display");
    assert!(display.tags.contains(&tag), "{:?}", display.tags);
    let nbt = crate::nbt::Tag::Compound(crate::version::chunk::entity_nbt(display)).to_snbt();
    assert!(
        nbt.contains("item:{id:\"minecraft:emerald\",count:1}")
            && nbt.contains("item_display:\"ground\"")
            && nbt.contains("billboard:\"vertical\""),
        "{nbt}"
    );
    assert!(path.contains("pickup"));
}

#[test]
fn picking_up_gives_by_share_fires_the_event_and_happens_once() {
    let c = build(&pickup_map("fn got_it() { got += 1; }"));
    let mut s = loaded(&c);
    s.join("sam");
    let path = c
        .report
        .interactions
        .iter()
        .find(|(p, _, _)| p.ends_with("pickup"))
        .unwrap()
        .0
        .clone();
    let click = format!("m:{path}.click");
    s.call(&click, Some(1));
    // `share="one"`: everything to Sam only.
    assert_eq!(s.count(0, "minecraft:emerald"), 0);
    assert_eq!(s.count(1, "minecraft:emerald"), 2);
    assert_eq!(s.count(0, "coin"), 0);
    assert_eq!(s.count(1, "coin"), 1);
    assert_eq!(st(&s, "got"), Some(1));
    assert!(
        s.said()
            .iter()
            .any(|l| l == "sam: Picked up: emerald, Coin"),
        "{:?}",
        s.said()
    );
    // Once.
    s.call(&click, Some(0));
    assert_eq!(s.count(0, "minecraft:emerald"), 0);
    assert_eq!(st(&s, "got"), Some(1));
}

#[test]
fn a_journal_page_is_a_written_book_with_its_pages() {
    let c = build(&format!(
        "component journal(n: int, children: text) {{
    <written_book title=\"Journal, p. {{n}}\" author=\"Oswin\"><page>{{children}}</page></written_book>
}}
{}",
        map(
            "fn go() { }",
            "<pickup><journal n={2}>\"The fen was dry land once.\"</journal></pickup>"
        )
    ));
    let mut s = loaded(&c);
    let path = c
        .report
        .interactions
        .iter()
        .find(|(p, _, _)| p.ends_with("pickup"))
        .unwrap()
        .0
        .clone();
    s.call(&format!("m:{path}.click"), Some(0));
    let give = c
        .pack
        .functions()
        .flat_map(|(_, f)| f.lines())
        .find(|l| l.contains("give @a minecraft:written_book"))
        .expect("the give")
        .clone();
    assert!(
        give.contains("minecraft:written_book_content={title:\"Journal, p. 2\",author:\"Oswin\",pages:[\"The fen was dry land once.\"]}"),
        "{give}"
    );
    // A book has no use to remove: it still opens.
    assert!(!give.contains('!'), "{give}");
    assert_eq!(s.count(0, "journal"), 1);
}

#[test]
fn items_keep_their_base_behaviour_unless_switched_off() {
    let c = build(&format!(
        "component oil() {{ <honey_bottle name=\"Oil\" consumable={{false}}/> }}
component mead() {{ <honey_bottle name=\"Mead\"/> }}
{}",
        map("fn go() { party.give(oil); party.give(mead); }", "")
    ));
    let gives: Vec<&String> = c
        .pack
        .functions()
        .flat_map(|(_, f)| f.lines())
        .filter(|l| l.starts_with("give @a"))
        .collect();
    let oil = gives.iter().find(|l| l.contains("\"oil\"")).unwrap();
    let mead = gives.iter().find(|l| l.contains("\"mead\"")).unwrap();
    assert!(
        oil.contains("!minecraft:consumable,!minecraft:food,!minecraft:use_remainder"),
        "{oil}"
    );
    assert!(!mead.contains('!'), "{mead}");
}

// --- the probe map ----------------------------------------------------------------------------

#[test]
fn runtime_probe_runs_like_the_smoke_test_expects() {
    let path =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/maps/runtime_probe.rml");
    let checked = crate::check::check_path(&path);
    let c = compile(&checked, 42).unwrap_or_else(|d| panic!("{d:?}"));
    assert!(c.diagnostics.is_empty(), "{:?}", c.diagnostics);
    let mut s = Sim::new(&c.pack);
    for (_, ch) in c.world.chunks() {
        for e in ch.entities() {
            if e.tags.iter().any(|t| t.contains(".use.")) {
                s.add_entity(&e.id, &e.tags, "");
            }
        }
    }
    let ns = "runtime_probe";
    let state = |s: &Sim, h: &str| s.score(h, "runtime_probe.state");
    // As on the server's console: nobody online.
    s.call(&format!("{ns}:load"), None);
    s.call(&format!("{ns}:{ns}/ask"), None);
    s.call(&format!("{ns}:{ns}/second"), None);
    s.call(&format!("{ns}:{ns}/chore"), None);
    s.call(&format!("{ns}:{ns}/map/area/group/pickup.click"), None);
    // The second charm's own detector runs its handler with its `n`.
    s.call(&format!("{ns}:item/probe_charm-2"), None);
    // The second wick's burns that wick only.
    s.call(&format!("{ns}:item/probe_wick-2"), None);
    s.run_ticks(40);
    let wick = |n: &str| format!("#runtime_probe/map/area/chest/{n}.left");
    assert_eq!(state(&s, &wick("probe_wick")), Some(5));
    assert_eq!(state(&s, &wick("probe_wick#2")), Some(4));
    assert_eq!(state(&s, "#static/probe_charm.rubs"), Some(2));
    assert_eq!(state(&s, "#runtime_probe.asked"), Some(1));
    assert_eq!(state(&s, "#runtime_probe.chose"), Some(0));
    assert_eq!(
        state(&s, "#runtime_probe/map/errand/parts/one.completed"),
        Some(0)
    );
    assert_eq!(
        state(&s, "#runtime_probe/map/errand/parts/two.completed"),
        Some(0)
    );
    assert_eq!(
        state(&s, "#runtime_probe/map/chores/parts/a.completed"),
        Some(1)
    );
    assert_eq!(
        state(&s, "#runtime_probe/map/chores/parts/b.completed"),
        Some(0)
    );
    // What runs after an inventory change (the polled checks, thrown bound items going back)
    // runs as on the server: `execute if function` succeeds.
    assert_eq!(s.call(&format!("{ns}:sys/poll"), None), Some(1));
    assert_eq!(state(&s, "#runtime_probe.got"), Some(1));
    assert_eq!(
        state(&s, "#runtime_probe/map/area/group/pickup.taken"),
        Some(1)
    );
    let tagged = |s: &Sim, ty: &str, tag: &str| {
        (0..s.entities.len())
            .filter(|&e| s.entities[e].1 && s.kinds[e].0 == ty && s.entities[e].0.contains(tag))
            .count()
    };
    let taken = "runtime_probe.use.runtime_probe.map.area.group.pickup";
    let lying = "runtime_probe.use.runtime_probe.map.area.pickup";
    assert_eq!(tagged(&s, "minecraft:item_display", taken), 0);
    assert_eq!(tagged(&s, "minecraft:interaction", taken), 0);
    assert_eq!(tagged(&s, "minecraft:item_display", lying), 1);
    assert_eq!(s.score("#sys.frames", "runtime_probe.var"), Some(0));
    // The chest's book and oil, as the smoke test reads them.
    let chest = c
        .world
        .chunks()
        .flat_map(|(_, ch)| ch.block_entities())
        .find_map(|(_, be)| match be {
            crate::world::BlockEntity::Container { items, .. } => Some(items.clone()),
            _ => None,
        })
        .expect("the chest");
    let nbt: Vec<String> = chest
        .iter()
        .map(|(_, i)| crate::nbt::Tag::Compound(crate::version::chunk::item_nbt(i)).to_snbt())
        .collect();
    assert!(
        nbt.iter()
            .any(|n| n.contains("\"!minecraft:consumable\":{}")),
        "{nbt:?}"
    );
    assert!(
        nbt.iter()
            .any(|n| n.contains("pages:[\"The first page.\"]") && n.contains("author:\"Probe\"")),
        "{nbt:?}"
    );
}

#[test]
fn an_item_component_with_a_use_handler_runs_it_when_used() {
    let c = build(&format!(
        "component lamp() -> Item {{
    <lantern name=\"Lamp\" on:use={{lit}}/>
    fn lit() {{ player.tell(\"The lamp flares.\"); }}
}}
{}",
        map(
            "fn go() { }
    fn g() { }",
            "<chest><lamp/><emerald on:use={g}/></chest>"
        )
    ));
    // A plain item can't be recognised in hand: a warning.
    assert!(
        warnings(&c)
            .iter()
            .any(|w| w.contains("`on:use` on an item works only on an item component's root item")),
        "{:?}",
        warnings(&c)
    );
    let adv = c
        .pack
        .advancements()
        .find(|(id, _)| id.path == "item/lamp")
        .map(|(_, a)| a.to_string())
        .expect("the lamp's advancement");
    // Its stacks say which instance they are (its handler isn't `static`).
    assert!(adv.contains("{rml:{item:\\\"lamp\\\",inst:\\\""), "{adv}");
    // No click box for an item in a chest.
    assert!(
        c.report
            .interactions
            .iter()
            .all(|(p, _, _)| !p.contains("lamp"))
    );
    let mut s = loaded(&c);
    s.inventories[0].insert(0, ("lamp(spent)".into(), 1));
    s.call("m:item/lamp", Some(0));
    assert!(s.said().iter().any(|l| l == "alex: The lamp flares."));
    s.run_ticks(1);
    assert_eq!(s.inventories[0][0], ("lamp".to_string(), 1));
}

#[test]
fn bound_items_put_into_a_container_come_back_to_the_player() {
    let c = build(&map(
        "fn go() { }",
        "<chest><emerald/></chest><barrel/>
        <quest title=\"Q\" active><step>\"Go.\"</step></quest>",
    ));
    let f = |path: &str| -> Vec<String> {
        c.pack
            .functions()
            .find(|(id, _)| id.path == path)
            .map(|(_, f)| f.lines().to_vec())
            .unwrap_or_else(|| panic!("{path}"))
    };
    // An inventory change marks the player; the poll looks at the containers near them.
    assert!(f("sys/inventory").iter().any(|l| l == "tag @s add m.inv"));
    assert!(
        f("sys/bound/drops")
            .iter()
            .any(|l| l == "execute as @a[tag=m.inv] at @s run function m:sys/bound/boxes")
    );
    // One check per container block the world has (positions from the built world).
    let mut boxes: Vec<[i32; 3]> = Vec::new();
    for (_, ch) in c.world.chunks() {
        for p in ch.block_entities().keys() {
            let id = c.world.block_state(c.world.get_block(*p)).id().to_string();
            if id.ends_with("chest") || id.ends_with("barrel") {
                boxes.push([p.x, p.y, p.z]);
            }
        }
    }
    boxes.sort();
    assert_eq!(boxes.len(), 2);
    let lines = f("sys/bound/boxes");
    for b in &boxes {
        let want = format!(
            "execute positioned {} {} {} if entity @s[distance=..10] if items block ~ ~ ~ container.* *[minecraft:custom_data~{{rml:{{bound:1b}}}}] run function m:sys/bound/box",
            b[0], b[1], b[2]
        );
        assert!(lines.contains(&want), "{lines:#?}");
    }
    assert!(lines.iter().any(|l| l.contains("enderchest.*")));
    assert!(
        lines
            .iter()
            .any(|l| l.contains("player.cursor")
                && l.contains("schedule function m:sys/bound/again"))
    );
    // Each slot of a chest; the macro moves the stack into an item entity kept for them.
    assert_eq!(
        f("sys/bound/box")
            .iter()
            .filter(|l| l.contains("run function m:sys/bound/unbox {slot:"))
            .count(),
        27
    );
    let unbox = f("sys/bound/unbox");
    assert!(unbox.contains(
        &"$item replace entity @e[type=minecraft:item,tag=m.unbox,limit=1] contents from block ~ ~ ~ container.$(slot)".to_string()
    ));
    assert!(
        unbox.contains(
            &"$item replace block ~ ~ ~ container.$(slot) with minecraft:air".to_string()
        )
    );
    // A map without bound items has none of it.
    let plain = build(&map("fn go() { }", "<chest><emerald/></chest>"));
    assert!(
        !plain
            .pack
            .functions()
            .any(|(id, _)| id.path.starts_with("sys/bound/"))
    );
}
