//! Records (`<record>`, LANGUAGE.md §5): accepted anywhere, no space taken, and `T.all`
//! listing every record of a type in source order, iterated at runtime.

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

/// A record type `note`: placed in an area, inside an entity and inside another record.
const NOTES: &str = "component note(n: int, children: [Element] = []) {
    <record>{children}</record>
    state in_order: bool = false;
    pub fn check(k: int) { if k == n { in_order = true; } }
}
component m() {
    <map title=\"T\">
        <area length={20}>
            <lever on:use={go}/>
            <note n={1}>
                <note n={2}/>
            </note>
            <villager name=\"Ada\" ai={false} invulnerable>
                <note n={3}/>
            </villager>
        </area>
        <note n={4}/>
    </map>
    state k: int = 0;
    fn go() {
        for x in note.all {
            k += 1;
            x.check(k);
        }
    }
}
";

#[test]
fn records_go_anywhere_and_all_lists_them_in_source_order() {
    let c = build(NOTES);
    let mut s = Sim::new(&c.pack);
    s.join("alex");
    s.call("m:load", None);
    let h = &c.report.handlers[0].function;
    s.call(&h.to_string(), Some(0));
    assert_eq!(s.score("#m.k", "m.state"), Some(4));
    let in_order: Vec<i32> = s
        .scores
        .iter()
        .filter(|((h, o), _)| h.ends_with(".in_order") && o == "m.state")
        .map(|(_, v)| *v)
        .collect();
    assert_eq!(in_order, vec![1, 1, 1, 1], "{:?}", s.scores);
}

#[test]
fn a_record_type_has_only_all_and_isnt_known_at_compile_time() {
    let checked = check_str(
        "component note() { <record/> }
component m() {
    <map title=\"T\"><area><lever on:use={go}/><note/></area></map>
    fn go() { for x in note.every { } }
}",
    );
    let out = checked.program.render_diagnostics();
    assert!(
        out.contains("the record type `note` has no member `every`"),
        "{out}"
    );
    assert!(out.contains("a record type has `all`"), "{out}");
    // At compile time the map is still being expanded.
    let checked = check_str(
        "component note() { <record/> }
component m() {
    <map title=\"T\"><area>{% for x in note.all %}<lever/>{% endfor %}<note/></area></map>
}",
    );
    assert_eq!(
        checked.errors(),
        0,
        "{}",
        checked.program.render_diagnostics()
    );
    let errs = match compile(&checked, 0) {
        Ok(c) => c
            .diagnostics
            .iter()
            .filter(|d| d.severity == crate::syntax::diag::Severity::Error)
            .map(|d| d.message.clone())
            .collect::<Vec<_>>(),
        Err(d) => d.iter().map(|d| d.message.clone()).collect(),
    };
    assert!(
        errs.iter()
            .any(|e| e == "`note.all` is only known at runtime"),
        "{errs:?}"
    );
}

/// The reactive probe's `when` blocks and records, as the smoke test runs it (docs/SCRIPT.md,
/// "Testing"): `begin`, then `toggle` three times (and a fourth here).
#[test]
fn the_reactive_probe_runs_its_when_blocks() {
    let path =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/maps/reactive_probe.rml");
    let checked = crate::check::check_path(&path);
    let c = compile(&checked, 42).unwrap_or_else(|d| panic!("{d:?}"));
    let mut s = Sim::new(&c.pack);
    s.call("reactive_probe:load", None);
    let get = |s: &Sim, h: &str| s.score(h, "reactive_probe.state");
    assert_eq!(get(&s, "#reactive_probe.begun"), Some(0));
    s.call("reactive_probe:reactive_probe/begin", None);
    assert_eq!(
        get(&s, "#reactive_probe.begun"),
        Some(1),
        "quest progress is watched"
    );
    for _ in 0..3 {
        s.call("reactive_probe:reactive_probe/toggle", None);
    }
    assert_eq!(get(&s, "#reactive_probe.flipped"), Some(1));
    for p in [
        "#reactive_probe/map/area/probe_note.seen",
        "#reactive_probe/map/area/villager/probe_note.seen",
    ] {
        assert_eq!(get(&s, p), Some(1), "{p}: {:?}", s.scores);
    }
    s.call("reactive_probe:reactive_probe/toggle", None);
    assert_eq!(get(&s, "#reactive_probe.flipped"), Some(1), "still true");
}

// --- the general features std/quests.rml is built on ------------------------------------------

/// Levers as records in a panel: each pulled lever's `when` (one per element of the panel's
/// placed children, through a ref on its root), a `pub let` read from outside, `is ref`, and a
/// loop over them.
const PANEL: &str = "component pull(children: [Element] = []) {
    <record>{children}</record>
    pub state pulled: bool = false;
    pub let label: text = \"lever\";
    pub fn flip() { pulled = true; }
}
component sign() { <record/> }
component panel(children: [pull | sign] = []) {
    <record ref=\"parts\">{children}</record>
    pub state lit: int = 0;
    pub let all_on: bool = lit >= 2;
    for p in parts.children {
        when p is ref pull && p.pulled { lit += 1; }
    }
    pub fn flip_all() {
        for p in parts.children {
            if p is ref pull { p.flip(); }
        }
    }
}
component m() {
    <map title=\"T\">
        <area length={20}>
            <lever on:use={go}/>
            <panel id=\"board\"><pull ref=\"a\"/><sign/><pull ref=\"b\"/></panel>
        </area>
    </map>
    state done: bool = false;
    fn go() { #board.a.flip(); }
    pub fn rest() { #board.flip_all(); done = #board.all_on; }
}
";

#[test]
fn a_for_member_has_one_when_per_element_and_loops_over_children_are_unrolled() {
    let c = build(PANEL);
    let mut s = Sim::new(&c.pack);
    s.join("alex");
    s.call("m:load", None);
    let get = |s: &Sim, h: &str| s.score(h, "m.state");
    s.call(&c.report.handlers[0].function.to_string(), Some(0));
    assert_eq!(
        get(&s, "#m/map/area/board.lit"),
        Some(1),
        "`#board.a`'s `when` ran"
    );
    s.call("m:m/rest", Some(0));
    assert_eq!(get(&s, "#m/map/area/board.lit"), Some(2), "and `b`'s, once");
    assert_eq!(get(&s, "#m.done"), Some(1), "`#board.all_on`, a `pub let`");
    // The sign isn't a `pull`: no `when` for it. Blocks are numbered by position in the list.
    let whens: Vec<String> = c
        .pack
        .functions()
        .map(|(id, _)| id.path.clone())
        .filter(|p| p.contains("board/when") && p.ends_with(".check"))
        .collect();
    assert_eq!(
        whens,
        vec![
            "m/map/area/board/when.e1.check".to_string(),
            "m/map/area/board/when.e3.check".to_string()
        ]
    );
}

#[test]
fn a_random_player_kept_in_a_let_and_used_twice_is_tagged() {
    let c = build(
        "component m() {
    <map title=\"T\"><area length={20}><lever on:use={go}/></area></map>
    fn go() {
        party.random().tell(<text><b>\"You\"</b>\" were picked.\"</text>);
        let p = party.random();
        p.give(emerald, 2);
        p.tell(\"Again.\");
    }
}",
    );
    let lines: Vec<String> = c
        .pack
        .functions()
        .flat_map(|(_, f)| f.lines().to_vec())
        .collect();
    let want = [
        "execute as @r run tellraw @s [\"\",{\"text\":\"You\",\"bold\":true},\" were picked.\"]",
        "tag @a remove m.r.m.go.p",
        "tag @r add m.r.m.go.p",
        "execute as @a[tag=m.r.m.go.p,limit=1] run give @s[type=minecraft:player] minecraft:emerald 2",
        "execute as @a[tag=m.r.m.go.p,limit=1] run tellraw @s \"Again.\"",
    ];
    for w in want {
        assert!(lines.iter().any(|l| l == w), "{w} in {lines:#?}");
    }
    let mut s = Sim::new(&c.pack);
    s.join("alex");
    s.join("sam");
    s.call("m:load", None);
    s.call(&c.report.handlers[0].function.to_string(), Some(1));
    // The interpreter's `@r` is the first player online.
    assert_eq!(
        (
            s.count(0, "minecraft:emerald"),
            s.count(1, "minecraft:emerald")
        ),
        (2, 0)
    );
    assert!(
        s.said().iter().any(|l| l == "alex: Again."),
        "{:?}",
        s.said()
    );
    assert!(!s.said().iter().any(|l| l.starts_with("sam:")));
}

#[test]
fn text_markup_becomes_styled_text_components() {
    let c = build(
        "component m() {
    <map title=\"T\"><area length={20}><lever on:use={go}/></area></map>
    state n: int = 4;
    fn go() {
        party.say(<text><gold>\"[{n}]\"</gold>\" \"<i><hover text=\"a hint\">\"look\"</hover></i>\" \"<click url=\"https://example.org\">\"site\"</click>\" 1 < 2\"</text>);
    }
}",
    );
    let lines: Vec<String> = c
        .pack
        .functions()
        .flat_map(|(_, f)| f.lines().to_vec())
        .collect();
    let want = "tellraw @a [\"\",{\"text\":\"[\",\"color\":\"gold\"},{\"score\":{\"name\":\"#m.n\",\"objective\":\"m.state\"},\"color\":\"gold\"},{\"text\":\"]\",\"color\":\"gold\"},\" \",{\"text\":\"look\",\"italic\":true,\"hover_event\":{\"action\":\"show_text\",\"value\":\"a hint\"}},\" \",{\"text\":\"site\",\"click_event\":{\"action\":\"open_url\",\"url\":\"https://example.org\"}},\" 1 < 2\"]";
    assert!(lines.iter().any(|l| l == want), "{lines:#?}");
}

/// A function that may run either way isn't checked for looping over its markup param; run in
/// the game, that is an error (it used to be read as the elements the markup placed).
#[test]
fn looping_over_a_markup_param_at_runtime_is_an_error() {
    let src = PANEL.replace(
        "pub fn flip_all() {",
        "pub fn count() { for p in children { lit += 1; } }\n    pub fn flip_all() {",
    );
    let checked = check_str(&src);
    assert_eq!(
        checked.errors(),
        0,
        "{}",
        checked.program.render_diagnostics()
    );
    let d = match compile(&checked, 0) {
        Err(d) => d,
        Ok(_) => panic!("it compiled"),
    };
    let e: Vec<String> = d
        .iter()
        .filter(|d| d.is_error())
        .map(|d| d.render(&checked.program.sources))
        .collect();
    assert_eq!(e.len(), 1, "{e:?}");
    assert!(
        e[0].contains("`children` is markup to place, but this function runs in the game")
            && e[0].contains("for x in items.children"),
        "{}",
        e[0]
    );
}

/// `x.children` in the game: the elements placed directly in `x` (a ref, an `#id`, or a loop
/// variable), through templates and in order, without what a reactive `{% if %}` decides.
#[test]
fn children_are_the_placed_child_elements() {
    let c = build(
        "component note(n: int) { <record/> pub let value: int = n; }
component box_of(children: [note] = []) { <record ref=\"held\">{children}</record>
    pub fn sum() -> int {
        let t = 0;
        for x in held.children { if x is ref note { t = t * 10 + x.value; } }
        return t;
    }
}
component m() {
    <map title=\"T\">
        <area length={20}>
            <lever on:use={go}/>
            <box_of id=\"b\"><note n={1}/>{% for i in 2..=3 %}<note n={i}/>{% endfor %}{% if on_ %}<note n={9}/>{% endif %}</box_of>
            <record ref=\"outer\"><record><note n={4}/><note n={5}/></record><note n={6}/></record>
        </area>
    </map>
    state on_: bool = true;
    state a: int = 0;
    state b: int = 0;
    fn go() {
        a = #b.sum();
        for r in outer.children {
            if r is ref note { b = b * 10 + r.value; }
            for x in r.children { if x is ref note { b = b * 10 + x.value; } }
        }
    }
}",
    );
    let mut s = Sim::new(&c.pack);
    s.join("alex");
    s.call("m:load", None);
    s.call(&c.report.handlers[0].function.to_string(), Some(0));
    assert_eq!(s.score("#m.a", "m.state"), Some(123));
    assert_eq!(s.score("#m.b", "m.state"), Some(456));
}
