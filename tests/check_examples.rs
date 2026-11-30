//! `rmlc check` on the lamplighter map and on each of its test files: zero errors, and the
//! warnings are exactly the expected placeholders (standard components and properties nobody
//! has defined yet) and uses of built-in params that aren't implemented yet
//! (`check::not_yet`). A new warning shows up here in review; when the standard library
//! defines one of these, or the compiler implements it, remove it from its list.

use std::collections::BTreeSet;
use std::path::Path;

use rml::check::{check_path, placeholder_names};

const EXPECTED_PLACEHOLDERS: &[&str] = &[
    "property broken",
    "property cobwebs",
    "property flowers",
    "property half_buried",
    "property jitter",
    "property light",
    "property path",
    "property time",
    "property trees",
    "property weather",
];

/// Built-in params the lamplighter writes that aren't implemented yet (BACKLOG, "Locked and
/// looted containers").
const EXPECTED_NOT_YET: &[&str] = &["locked", "loot"];

/// The params of "`x` isn't implemented yet" warnings.
fn not_yet_names(checked: &rml::check::Checked) -> Vec<String> {
    checked
        .program
        .diagnostics
        .iter()
        .filter(|d| !d.is_error())
        .filter_map(|d| {
            d.message
                .strip_suffix("` isn't implemented yet; it has no effect")
                .and_then(|m| m.strip_prefix('`'))
                .map(str::to_string)
        })
        .collect()
}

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
    let mut seen_not_yet: BTreeSet<String> = BTreeSet::new();
    for root in &roots {
        let checked = check_path(root);
        assert_eq!(
            checked.errors(),
            0,
            "{}:\n{}",
            root.display(),
            checked.program.render_diagnostics()
        );
        // Every warning is a placeholder warning or an unimplemented param.
        let names = placeholder_names(&checked);
        let not_yet = not_yet_names(&checked);
        assert_eq!(
            names.len() + not_yet.len(),
            checked.warnings(),
            "{}",
            checked.program.render_diagnostics()
        );
        seen.extend(names);
        seen_not_yet.extend(not_yet);
    }
    let expected_not_yet: BTreeSet<String> =
        EXPECTED_NOT_YET.iter().map(|s| s.to_string()).collect();
    assert_eq!(
        seen_not_yet, expected_not_yet,
        "unimplemented params written"
    );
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
