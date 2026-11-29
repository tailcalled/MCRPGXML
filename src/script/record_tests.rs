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
    assert!(out.contains("a record type has one member: `all`"), "{out}");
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
