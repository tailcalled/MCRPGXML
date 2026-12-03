//! `static` members (LANGUAGE.md §5, "Static members"), run in the interpreter
//! ([`super::sim`]): one copy per map, run once whatever the number of instances, reached
//! from instances and from outside; compiled only for a component the map uses.

use super::sim::Sim;
use crate::check::check_str;
use crate::compile::{Compiled, compile};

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

const COUNTER: &str = r#"
component counter() {
    <record/>
    static state joins: int = 0;
    static state bumps: int = 0;
    static state seen: int = 0;
    pub state mine: int = 0;
    pub static let total: int = joins + bumps;

    static on join(first: bool) { joins += 1; }
    on join(first: bool) {
        mine += 1;
        bump();
    }
    static fn bump() { bumps += 1; }
    pub static fn sum() {
        seen = 0;
        for c in counter.all { seen += c.mine; }
    }
}
"#;

fn map(extra: &str, markup: &str) -> String {
    format!(
        "{COUNTER}
component m() {{
    <map title=\"T\">
        <area length={{20}}>
            <lever on:use={{go}}/>
            {markup}
        </area>
    </map>
    state got: int = 0;
    {extra}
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

fn stat(s: &Sim, name: &str) -> Option<i32> {
    s.score(&format!("#static/counter.{name}"), "m.state")
}

#[test]
fn a_static_handler_runs_once_per_event_with_several_instances() {
    let c = build(&map(
        "fn go() { #c2.sum(); got = #c1.total; }",
        "<counter id=\"c1\"/><counter id=\"c2\"/><counter/>",
    ));
    // One function for the type, none per instance.
    let fns: Vec<String> = c.pack.functions().map(|(id, _)| id.path.clone()).collect();
    assert!(fns.iter().any(|f| f == "static/counter/on.join"), "{fns:?}");
    assert!(fns.iter().any(|f| f == "static/counter/bump"), "{fns:?}");
    assert!(
        !fns.iter()
            .any(|f| f.ends_with("/bump") && !f.starts_with("static/")),
        "{fns:?}"
    );
    let mut s = loaded(&c);
    assert_eq!(stat(&s, "joins"), Some(0));
    s.call("m:player/place", Some(0));
    // The static handler once; each instance's own handler once, each calling the one
    // static `bump`.
    assert_eq!(stat(&s, "joins"), Some(1));
    assert_eq!(stat(&s, "bumps"), Some(3));
    let mine: Vec<Option<i32>> = s
        .scores_matching(".mine", "m.state")
        .into_iter()
        .map(|(_, v)| Some(v))
        .collect();
    assert_eq!(mine, vec![Some(1); 3]);
    // A second player: once more.
    s.join("sam");
    s.call("m:player/place", Some(1));
    assert_eq!(stat(&s, "joins"), Some(2));
    assert_eq!(stat(&s, "bumps"), Some(6));
    // Reached through an instance from outside: `#c2.sum()` runs over every counter;
    // `#c1.total` is the type's.
    let go = c
        .report
        .handlers
        .iter()
        .find(|h| h.event == "use")
        .expect("the lever");
    s.call(&go.function.to_string(), Some(0));
    assert_eq!(stat(&s, "seen"), Some(6));
    assert_eq!(s.score("#m.got", "m.state"), Some(8));
    // `/reload` keeps static state.
    s.call("m:load", None);
    assert_eq!(stat(&s, "joins"), Some(2));
}

#[test]
fn pub_static_members_are_reached_through_the_type_name() {
    let c = build(
        &map(
            "fn go() { counter.sum(); got = counter.total + counter.seen_pub; }",
            "<counter/><counter/>",
        )
        .replace(
            "static state seen: int = 0;",
            "static state seen: int = 0;\n    pub static state seen_pub: int = 100;",
        ),
    );
    let mut s = loaded(&c);
    s.call("m:player/place", Some(0));
    let go = c
        .report
        .handlers
        .iter()
        .find(|h| h.event == "use")
        .expect("the lever");
    s.call(&go.function.to_string(), Some(0));
    // Two instances' `mine` (1 each); `total` is joins (1) + bumps (2); `seen_pub` 100.
    assert_eq!(stat(&s, "seen"), Some(2));
    assert_eq!(s.score("#m.got", "m.state"), Some(103));
    // The call goes to the one static function.
    let go_fn: Vec<String> = c
        .pack
        .functions()
        .find(|(id, _)| id.to_string() == go.function.to_string())
        .map(|(_, f)| f.lines().to_vec())
        .unwrap();
    assert!(
        go_fn.iter().any(|l| l.contains("m:static/counter/sum")),
        "{go_fn:?}"
    );
}

#[test]
fn static_members_of_an_unused_component_are_not_compiled() {
    let c = build(&map("fn go() { }", ""));
    assert!(
        !c.pack
            .functions()
            .any(|(id, _)| id.path.starts_with("static/"))
    );
    let load: Vec<String> = c
        .pack
        .functions()
        .find(|(id, _)| id.path == "load")
        .map(|(_, f)| f.lines().to_vec())
        .unwrap();
    assert!(!load.iter().any(|l| l.contains("static/")), "{load:?}");
}

#[test]
fn several_quests_give_one_journal_per_player() {
    let c = build(
        "import \"std/quests.rml\";
component m() {
    <map title=\"T\">
        <area length={20}>
            <quest id=\"a\" title=\"A\" active><step>\"One.\"</step></quest>
            <quest id=\"b\" title=\"B\"><step>\"Two.\"</step></quest>
            <quest id=\"c\" title=\"C\"><step>\"Three.\"</step></quest>
        </area>
    </map>
}
",
    );
    let mut s = Sim::new(&c.pack);
    s.join("alex");
    s.call("m:load", None);
    s.call("m:player/place", Some(0));
    assert_eq!(s.count(0, "quest_journal"), 1);
    assert!(
        c.pack
            .functions()
            .any(|(id, _)| id.path == "static/quest/on.join")
    );
}

const CHARMS: &str = r#"
component charm(n: int) {
    <emerald name="Charm" on:use={speak}/>
    static state total: int = 0;
    fn speak() { total += n; }
}
component badge(n: int) {
    <emerald name="Badge" on:use={tap}/>
    static state taps: int = 0;
    static fn tap() { taps += 1; }
}
component m() {
    <map title="T"><area length={20}>
        <chest><charm n={1}/><charm n={2}/><charm n={1} count={3}/><badge n={1}/><badge n={2}/></chest>
    </area></map>
}
"#;

#[test]
fn each_distinct_instance_of_a_usable_item_runs_its_own_handler() {
    let c = build(CHARMS);
    let advs: Vec<String> = c
        .pack
        .advancements()
        .map(|(id, a)| format!("{} {a}", id.path))
        .filter(|a| a.starts_with("item/"))
        .collect();
    // Two charms with different params, one per distinct instance (the third has the first's
    // params); one badge for its type (its handler is static).
    let paths: Vec<&str> = advs.iter().map(|a| a.split(' ').next().unwrap()).collect();
    assert_eq!(paths, vec!["item/badge", "item/charm", "item/charm-2"]);
    assert!(!advs[0].contains("inst:"), "{}", advs[0]);
    assert!(advs[1].contains("inst:"), "{}", advs[1]);
    // The chest's stacks: charms say which instance they are, and the equal ones agree.
    let chest = c
        .world
        .chunks()
        .flat_map(|(_, ch)| ch.block_entities().values())
        .find_map(|b| match b {
            crate::world::BlockEntity::Container { items, .. } => Some(items.clone()),
            _ => None,
        })
        .expect("a chest");
    let ids: Vec<Option<String>> = chest.iter().map(|(_, s)| s.instance.clone()).collect();
    assert!(ids[0].is_some() && ids[1].is_some() && ids[0] != ids[1]);
    assert_eq!(ids[0], ids[2]);
    assert_eq!(ids[3], None);
    assert!(advs[1].contains(ids[0].as_deref().unwrap()), "{}", advs[1]);
    // Using each runs that instance's handler with its own `n`; a badge runs its static one.
    let mut s = Sim::new(&c.pack);
    s.join("alex");
    s.call("m:load", None);
    s.call("m:item/charm", Some(0));
    s.call("m:item/charm-2", Some(0));
    s.call("m:item/charm-2", Some(0));
    assert_eq!(s.score("#static/charm.total", "m.state"), Some(5));
    s.call("m:item/badge", Some(0));
    assert_eq!(s.score("#static/badge.taps", "m.state"), Some(1));
    // The restore swaps each spent copy for its own instance's stack.
    let restore: Vec<String> = c
        .pack
        .functions()
        .find(|(id, _)| id.path == "sys/items/restore_player")
        .map(|(_, f)| f.lines().to_vec())
        .unwrap();
    let id2 = ids[1].as_deref().unwrap();
    assert!(
        restore
            .iter()
            .any(|l| l.contains(&format!("inst:\"{id2}\",spent:1b"))
                && l.contains(&format!("inst:\"{id2}\"}}"))),
        "{restore:?}"
    );
}

#[test]
fn a_static_when_runs_once_for_the_type() {
    // Three counters; the type's `when` watches a static state and runs its block once
    // when it turns true, not once per instance.
    let c = build(&map(
        "fn go() { counter.sum(); }",
        "<counter/><counter/><counter/>",
    )
    .replace(
        "static state seen: int = 0;",
        "static state seen: int = 0;\n    static state rang: int = 0;\n    static when seen >= 3 { rang += 1; }",
    ));
    let fns: Vec<String> = c.pack.functions().map(|(id, _)| id.path.clone()).collect();
    let whens: Vec<&String> = fns.iter().filter(|f| f.contains("/when")).collect();
    assert!(
        whens.iter().all(|f| f.starts_with("static/counter/")),
        "{whens:?}"
    );
    assert!(
        fns.iter().any(|f| f == "static/counter/when.check"),
        "{fns:?}"
    );
    let mut s = loaded(&c);
    s.call("m:player/place", Some(0));
    assert_eq!(stat(&s, "rang"), Some(0));
    let go = c
        .report
        .handlers
        .iter()
        .find(|h| h.event == "use")
        .expect("the lever");
    s.call(&go.function.to_string(), Some(0));
    assert_eq!(stat(&s, "seen"), Some(3));
    assert_eq!(stat(&s, "rang"), Some(1));
    // `sum` sets `seen` to 0 before counting: false, then true again, so once more.
    s.call(&go.function.to_string(), Some(0));
    assert_eq!(stat(&s, "rang"), Some(2));
}

#[test]
fn a_usable_item_id_includes_the_properties_it_reads() {
    // Equal params; `bless` differs between the two areas (the charm's handler reads it),
    // `gloom` differs too but the charm never reads it.
    let c = build(
        r#"
inherit property bless: int = 1;
inherit property gloom: real = 0.0;
component charm(n: int) {
    <emerald name="Charm" on:use={speak}/>
    static state total: int = 0;
    fn speak() { total += n * bless; }
}
component m() {
    <map title="T">
        <area length={20}><chest><charm n={1}/><charm n={1} gloom={0.5}/></chest></area>
        <area length={20} bless={10}><chest><charm n={1}/></chest></area>
    </map>
}
"#,
    );
    let mut ids: Vec<Option<String>> = c
        .world
        .chunks()
        .flat_map(|(_, ch)| ch.block_entities().values())
        .filter_map(|b| match b {
            crate::world::BlockEntity::Container { items, .. } => Some(
                items
                    .iter()
                    .map(|(_, s)| s.instance.clone())
                    .collect::<Vec<_>>(),
            ),
            _ => None,
        })
        .flatten()
        .collect();
    assert_eq!(ids.len(), 3, "{ids:?}");
    ids.sort();
    ids.dedup();
    // Same params and same `bless` share an id (a different `gloom` doesn't matter);
    // a different `bless` gets its own.
    assert_eq!(ids.len(), 2, "{ids:?}");
    let advs: Vec<String> = c
        .pack
        .advancements()
        .map(|(id, _)| id.path.clone())
        .filter(|a| a.starts_with("item/"))
        .collect();
    assert_eq!(advs, vec!["item/charm", "item/charm-2"]);
    // Each runs its handler with its own `bless`.
    let mut s = Sim::new(&c.pack);
    s.join("alex");
    s.call("m:load", None);
    s.call("m:item/charm", Some(0));
    s.call("m:item/charm-2", Some(0));
    assert_eq!(s.score("#static/charm.total", "m.state"), Some(11));
}
