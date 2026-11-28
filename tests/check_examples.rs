//! `rmlc check` on the lamplighter map and on each of its test files: zero errors, and the
//! warnings are exactly the expected placeholders (standard components and properties nobody
//! has defined yet). A new warning shows up here in review; when the standard library defines
//! one of these, remove it from the list.

use std::collections::BTreeSet;
use std::path::Path;

use rml::check::{check_path, placeholder_names};

const EXPECTED_PLACEHOLDERS: &[&str] = &[
    "component <arrival>",
    "component <beach>",
    "component <beacon_lamp>",
    "component <bedroom>",
    "component <bench>",
    "component <candle_cluster>",
    "component <causeway>",
    "component <chamber>",
    "component <cottage>",
    "component <counter>",
    "component <desk>",
    "component <door>",
    "component <fenced>",
    "component <gate>",
    "component <hall>",
    "component <house>",
    "component <islet>",
    "component <milestone>",
    "component <minecart_track>",
    "component <notice>",
    "component <notice_board>",
    "component <patch>",
    "component <pedestal>",
    "component <pipe_run>",
    "component <plaque>",
    "component <plaza>",
    "component <pool>",
    "component <ruined_chapel>",
    "component <shelf>",
    "component <shipwreck>",
    "component <signpost>",
    "component <smithy>",
    "component <spawn_point>",
    "component <square>",
    "component <stilt_hut>",
    "component <storeroom>",
    "component <study>",
    "component <tavern>",
    "component <thicket>",
    "component <tower>",
    "component <tree>",
    "component <tunnel>",
    "component <tunnel_mouth>",
    "component <valve_wheel>",
    "component <village>",
    "component <well>",
    "component <wisp_trail>",
    "component <wrecked_cart>",
    "property broken",
    "property cobwebs",
    "property edge",
    "property flowers",
    "property gallery",
    "property half_buried",
    "property jitter",
    "property light",
    "property open_sides",
    "property path",
    "property relief",
    "property spacing",
    "property time",
    "property trees",
    "property underground",
    "property water",
    "property weather",
];

#[test]
fn lamplighter_checks_without_errors() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("examples/lamplighter");
    let mut roots = vec![dir.join("map.rml")];
    let mut tests: Vec<_> = std::fs::read_dir(dir.join("tests"))
        .expect("tests dir")
        .map(|e| e.expect("entry").path())
        .filter(|p| p.extension().is_some_and(|e| e == "rml"))
        .collect();
    tests.sort();
    assert!(!tests.is_empty());
    roots.extend(tests);

    let mut seen: BTreeSet<String> = BTreeSet::new();
    for root in &roots {
        let checked = check_path(root);
        assert_eq!(
            checked.errors(),
            0,
            "{}:\n{}",
            root.display(),
            checked.program.render_diagnostics()
        );
        // Every warning is a placeholder warning.
        let names = placeholder_names(&checked);
        assert_eq!(
            names.len(),
            checked.warnings(),
            "{}",
            checked.program.render_diagnostics()
        );
        seen.extend(names);
    }
    let expected: BTreeSet<String> = EXPECTED_PLACEHOLDERS
        .iter()
        .map(|s| s.to_string())
        .collect();
    let new: Vec<&String> = seen.difference(&expected).collect();
    let gone: Vec<&String> = expected.difference(&seen).collect();
    assert!(
        new.is_empty() && gone.is_empty(),
        "placeholder warnings changed.\nnew: {new:?}\nno longer warned: {gone:?}"
    );
}

#[test]
fn checking_twice_gives_identical_diagnostics() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("examples/lamplighter/map.rml");
    let a = check_path(&root).program.render_diagnostics();
    let b = check_path(&root).program.render_diagnostics();
    assert_eq!(a, b);
}
