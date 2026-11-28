//! Expansion of the examples: `examples/tiny` against a golden `rmlc explain` output, and the
//! lamplighter map (expands without errors; undefined standard components stay placeholders).
//!
//! To update the golden file deliberately: `UPDATE_GOLDEN=1 cargo test --test expand_examples`.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use rml::check::{check_path, placeholder_names};
use rml::expand::{Kind, expand_map, explain};

fn example(rel: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join(rel)
}

fn explain_tiny(seed: u64) -> String {
    let checked = check_path(&example("examples/tiny/map.rml"));
    assert_eq!(
        checked.errors(),
        0,
        "{}",
        checked.program.render_diagnostics()
    );
    assert_eq!(
        checked.warnings(),
        0,
        "{}",
        checked.program.render_diagnostics()
    );
    let exp = expand_map(&checked, seed);
    assert_eq!(exp.errors(), 0, "{:?}", exp.diagnostics);
    assert!(exp.placeholders.is_empty(), "{:?}", exp.placeholders);
    explain::explain(
        &exp,
        &checked.program.sources,
        &explain::Options::all("map.rml"),
    )
    .expect("explain")
}

#[test]
fn tiny_explain_matches_golden() {
    let out = explain_tiny(0);
    let golden = example("tests/golden/tiny_explain.txt");
    if std::env::var_os("UPDATE_GOLDEN").is_some() {
        std::fs::write(&golden, &out).expect("write golden");
    }
    let want = std::fs::read_to_string(&golden).expect("golden file (UPDATE_GOLDEN=1 writes it)");
    assert!(
        out == want,
        "explain output changed; if intended, run with UPDATE_GOLDEN=1\n--- got ---\n{out}"
    );
}

#[test]
fn default_explain_is_small_and_its_hints_work() {
    // A small map prints whole by default.
    let checked = check_path(&example("examples/tiny/map.rml"));
    let exp = expand_map(&checked, 0);
    let opts = |q| explain::Options {
        query: q,
        depth: Some(explain::DEFAULT_DEPTH),
        file: "map.rml",
    };
    let out = explain::explain(&exp, &checked.program.sources, &opts(None)).expect("explain");
    assert_eq!(out, explain_tiny(0));

    // A big one is cut to a few levels, and each cut names a path that explains it.
    let checked = check_path(&example("examples/lamplighter/map.rml"));
    let exp = expand_map(&checked, 0);
    let out = explain::explain(&exp, &checked.program.sources, &opts(None)).expect("explain");
    let all = explain::explain(
        &exp,
        &checked.program.sources,
        &explain::Options::all("map.rml"),
    )
    .expect("explain");
    assert!(
        out.lines().count() < 300 && all.lines().count() > 2 * out.lines().count(),
        "{} of {} lines",
        out.lines().count(),
        all.lines().count()
    );
    let hints: Vec<&str> = out
        .lines()
        .filter_map(|l| l.split_once("rmlc explain map.rml ").map(|(_, p)| p))
        .collect();
    assert!(hints.len() > 10, "{out}");
    for p in hints {
        let more = explain::explain(&exp, &checked.program.sources, &opts(Some(p)))
            .unwrap_or_else(|e| panic!("{p}: {e}"));
        assert!(more.starts_with('<'), "{p}: {more}");
    }
}

#[test]
fn tiny_is_deterministic_and_seeded() {
    assert_eq!(explain_tiny(3), explain_tiny(3));
    let differs = (1..6).any(|s| explain_tiny(s) != explain_tiny(0));
    assert!(differs, "the seed changes some pick");
}

#[test]
fn lamplighter_expands_with_placeholders_reported() {
    let checked = check_path(&example("examples/lamplighter/map.rml"));
    assert_eq!(
        checked.errors(),
        0,
        "{}",
        checked.program.render_diagnostics()
    );
    let exp = expand_map(&checked, 0);
    assert_eq!(exp.errors(), 0, "{:?}", exp.diagnostics);
    let root = exp.root.as_ref().expect("root");
    assert_eq!(root.path.to_string(), "last_lamplighter");

    // Every placeholder left in the tree is one the checker warned about.
    let warned: BTreeSet<String> = placeholder_names(&checked)
        .into_iter()
        .filter_map(|n| {
            n.strip_prefix("component <")?
                .strip_suffix('>')
                .map(String::from)
        })
        .collect();
    assert!(!exp.placeholders.is_empty());
    for name in exp.placeholders.keys() {
        assert!(
            warned.contains(name),
            "`{name}` is a placeholder but wasn't warned"
        );
    }

    // Some structure: three wayshrines, each lamp column reactive on its shrine's state.
    let nodes = root.walk();
    let shrines: Vec<_> = nodes
        .iter()
        .filter(|n| matches!(&n.kind, Kind::Component { name, .. } if name == "wayshrine"))
        .collect();
    assert_eq!(shrines.len(), 3);
    for s in shrines {
        let lamp = s
            .walk()
            .into_iter()
            .find(|n| n.ref_name.as_deref() == Some("lamp"))
            .expect("lamp column");
        let lit = &lamp.attr("lit").expect("lit").value;
        let rml::expand::Value::Runtime(r) = lit else {
            panic!("lit is reactive: {lit}");
        };
        assert_eq!(
            r.reads(),
            vec![rml::expand::value::Read::State {
                owner: s.path.to_string(),
                name: "burning".into()
            }]
        );
    }
    // Murk shades under a reactive gloom become switches.
    assert!(nodes.iter().any(|n| n.kind == Kind::Switch));
}

#[test]
fn lamplighter_test_worlds_expand() {
    let dir = example("examples/lamplighter/tests");
    let mut files: Vec<PathBuf> = std::fs::read_dir(&dir)
        .expect("tests dir")
        .map(|e| e.expect("entry").path())
        .filter(|p| p.extension().is_some_and(|e| e == "rml"))
        .collect();
    files.sort();
    let mut n = 0;
    for f in files {
        let checked = check_path(&f);
        assert_eq!(
            checked.errors(),
            0,
            "{}",
            checked.program.render_diagnostics()
        );
        for t in &checked.env.tests {
            let comp = checked.env.comp(*t);
            if comp.file.0 != 0 {
                continue; // a test of an imported file
            }
            let exp = rml::expand::expand_test(&checked, &comp.name, 0);
            assert_eq!(exp.errors(), 0, "{}: {:?}", comp.name, exp.diagnostics);
            assert!(exp.root.is_some(), "{}", comp.name);
            n += 1;
        }
    }
    assert!(n >= 5, "found {n} tests");
}
