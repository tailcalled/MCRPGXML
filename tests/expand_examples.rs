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
    // The only warnings: the cache's `locked` and `loot`, not implemented yet
    // (`check::not_yet`).
    let not_yet = checked
        .program
        .diagnostics
        .iter()
        .filter(|d| {
            d.message
                .ends_with("isn't implemented yet; it has no effect")
        })
        .count();
    assert_eq!(
        (checked.warnings(), not_yet),
        (2, 2),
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
        outline: false,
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
    // Collapsed subtrees each get a hint (landform wrappers around areas mean fewer of them).
    assert!(hints.len() >= 8, "{out}");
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
    // (Every component the map uses is defined now: none are left.)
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

#[test]
fn out_and_outline_cover_the_whole_tree_and_their_paths_work() {
    let checked = check_path(&example("examples/lamplighter/map.rml"));
    let exp = expand_map(&checked, 0);
    let sources = &checked.program.sources;
    let all = explain::Options::all("map.rml");

    // `--out` writes what `--depth all` prints (`main` gives it `depth: None`), and the
    // summary counts that file's lines and every node.
    let full = explain::explain(&exp, sources, &all).expect("explain");
    let nodes = exp.root.as_ref().expect("root").walk().len();
    let said = explain::out_summary(&exp, &all, &full, "tree.txt").expect("summary");
    assert!(
        said.starts_with(&format!(
            "wrote the tree to tree.txt: {} lines, {nodes} nodes\n",
            full.lines().count()
        )),
        "{said}"
    );
    assert!(!full.contains("… "), "nothing is cut");

    // The outline: one line per node, no attribute, state or handler lines, nothing cut.
    let outline_opts = explain::Options {
        outline: true,
        ..all.clone()
    };
    let outline = explain::explain(&exp, sources, &outline_opts).expect("outline");
    assert_eq!(outline.lines().count(), nodes, "{outline}");
    for l in outline.lines() {
        let (head, notes) = l.split_once("  // ").unwrap_or_else(|| panic!("{l}"));
        let head = head.trim_start();
        assert!(
            !head.starts_with("on:") && !head.starts_with("state "),
            "{l}"
        );
        if head.starts_with('<') {
            assert!(!head.contains(" = "), "{l}");
        }
        assert!(
            notes.split(" · ").count() >= 3,
            "path · file:line · kind: {l}"
        );
    }

    // Every element path in the outline explains back to a subtree starting at that node.
    let paths: Vec<&str> = outline
        .lines()
        .filter(|l| l.trim_start().starts_with('<'))
        .filter_map(|l| l.split_once("  // ")?.1.split(" · ").next())
        .collect();
    assert!(paths.len() > 100);
    for p in paths.iter().step_by(7) {
        let one = explain::Options {
            query: Some(p),
            depth: Some(0),
            file: "map.rml",
            outline: false,
        };
        let sub = explain::explain(&exp, sources, &one).unwrap_or_else(|e| panic!("{p}: {e}"));
        let first = sub.lines().next().unwrap_or("");
        let notes = first.split_once("  // ").map_or("", |(_, n)| n);
        assert!(notes.split(" · ").any(|s| s == *p), "{p}: {first}");
    }

    // With the default limits the outline is cut like the default view.
    let cut = explain::Options {
        depth: Some(explain::DEFAULT_DEPTH),
        ..outline_opts
    };
    let short = explain::explain(&exp, sources, &cut).expect("outline");
    assert!(short.lines().count() < nodes, "{short}");
    assert!(short.contains(" --outline\n"), "{short}");
}

/// The lamplighter's economy, for one player (chests are shared, so a party splits what they
/// hold; quest and shrine rewards are given to each player):
///
/// | Where | Emeralds |
/// |---|---|
/// | Emberwick: Biscuit's reward (each), Oswin's chest | 3 + 2 = 5 |
/// | Bram: iron sword, shield | -2, -1 |
/// | Nell: bread, 3 for 1 emerald | 2 left: 6 bread (on top of the 6 in Oswin's chest) |
/// | Along the road: the cart, the sunken cache, the tunnel mouth, the shipwreck | +1 each |
/// | Lit wayshrines (Mirefen, Underdelve; each player), Hesper's lens (each) | +2 each |
///
/// Nothing in Emberwick costs glowcaps (they grow in the Mirefen, past it), so no trade
/// needs walking back.
#[test]
fn lamplighter_economy_adds_up() {
    use rml::expand::{Instance, Value};
    let checked = check_path(&example("examples/lamplighter/map.rml"));
    let exp = expand_map(&checked, 0);
    let root = exp.root.as_ref().expect("root");
    let is = |n: &Instance, id: &str| matches!(&n.kind, Kind::Vanilla { id: i, .. } if i == id);
    let count = |n: &Instance| match n.attr("count").map(|a| &a.value) {
        Some(Value::Int(c)) => *c,
        _ => 1,
    };
    let comp =
        |n: &Instance, name: &str| matches!(&n.kind, Kind::Component { name: c, .. } if c == name);
    // Emeralds inside nodes of one kind under `under`.
    let emeralds_in = |under: &Instance, holder: &dyn Fn(&Instance) -> bool| -> i32 {
        under
            .walk()
            .into_iter()
            .filter(|h| holder(h))
            .flat_map(|h| h.walk())
            .filter(|e| is(e, "emerald"))
            .map(count)
            .sum()
    };
    let nodes = root.walk();
    let emberwick = nodes
        .iter()
        .find(|n| comp(n, "emberwick"))
        .expect("emberwick");
    let chest = |n: &Instance| is(n, "chest");
    let reward_each = |n: &Instance| {
        comp(n, "reward")
            && matches!(n.attr("share").map(|a| a.value.to_string()).as_deref(), Some(s) if s.contains("each"))
    };
    let income = emeralds_in(emberwick, &chest) + emeralds_in(emberwick, &reward_each);
    assert_eq!(income, 5);

    // The trades: (villager, cost item, cost, result item, result count).
    let mut trades = Vec::new();
    for v in emberwick.walk().into_iter().filter(|n| is(n, "villager")) {
        let name = v
            .attr("name")
            .map(|a| a.value.to_string())
            .unwrap_or_default();
        for t in v
            .children
            .iter()
            .filter(|t| t.kind == Kind::Native("trade".into()))
        {
            let slot = |s: &str| t.children.iter().find(|c| c.slot.as_deref() == Some(s));
            let (Some(c), Some(r)) = (slot("cost"), slot("result")) else {
                continue;
            };
            let id = |n: &Instance| match &n.kind {
                Kind::Vanilla { id, .. } => id.clone(),
                Kind::Component { name, .. } => name.clone(),
                _ => String::new(),
            };
            trades.push((name.clone(), id(c), count(c), id(r), count(r)));
        }
    }
    let price = |item: &str| {
        trades
            .iter()
            .find(|t| t.3 == item && t.1 == "emerald")
            .unwrap_or_else(|| panic!("nobody sells {item}: {trades:?}"))
    };
    let (sword, shield, bread) = (price("iron_sword"), price("shield"), price("bread"));
    assert!(bread.0.contains("Nell"), "{bread:?}");
    assert_eq!(bread.4 / bread.2, 3, "about 3 bread for an emerald");
    let left = income - sword.2 - shield.2;
    assert!(
        left * bread.4 / bread.2 >= 6,
        "sword and shield leave {left} emeralds for food"
    );
    assert!(
        trades.iter().all(|t| t.1 != "glowcap"),
        "glowcaps grow past Emberwick: {trades:?}"
    );

    // A few emeralds lie along the road after Emberwick (in chests), and each relit shrine
    // and Hesper's lens pay a little.
    let all_chests = emeralds_in(root, &chest) - emeralds_in(emberwick, &chest);
    assert_eq!(all_chests, 4);
    let lens = nodes.iter().find(|n| comp(n, "hesper")).expect("hesper");
    assert_eq!(emeralds_in(lens, &reward_each), 2);
}
