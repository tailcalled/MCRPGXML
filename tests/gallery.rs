//! The coverage gallery (`examples/gallery/`, docs/COVERAGE.md): it checks and builds with
//! nothing reported but the warning one of its areas is there to show, on two seeds and with
//! the options only a play-tester uses. What its areas do in the game is checked on the real
//! server by the `// Smoke:` lines beside them (docs/SCRIPT.md, "Testing").

use std::collections::BTreeSet;
use std::path::Path;

use rml::check::{Checked, check_path};
use rml::compile::{Choices, Compiled, Options, compile_opts};
use rml::expand::{Instance, Kind, Value, expand_map};
use rml::realize::DrawnKind;
use rml::structure::shell::{SIGN_LINES, wrap_sign};

/// `library_checks`' own warning: a library reporting where the user wrote a value.
const EXPECTED_WARNING: &str = "a flagpole this tall sways in the wind";

fn checked(rel: &str) -> Checked {
    let c = check_path(&Path::new(env!("CARGO_MANIFEST_DIR")).join(rel));
    let shown = c.program.render_diagnostics();
    assert_eq!((c.errors(), c.warnings()), (0, 0), "{shown}");
    c
}

fn build(c: &Checked, seed: u64, opts: &Options) -> Compiled {
    let render = |d: &[rml::syntax::diag::Diagnostic]| -> String {
        d.iter().map(|d| d.render(&c.program.sources)).collect()
    };
    let out = compile_opts(c, seed, opts).unwrap_or_else(|d| panic!("{}", render(&d)));
    let other: Vec<_> = out
        .diagnostics
        .iter()
        .filter(|d| d.message != EXPECTED_WARNING)
        .cloned()
        .collect();
    assert!(other.is_empty(), "seed {seed}: {}", render(&other));
    out
}

#[test]
fn the_gallery_builds() {
    every_area_is_there(0, &Options::default());
}

/// Another seed, and the options that only add to the datapack: the debug book and dialog
/// screens.
#[test]
fn the_gallery_builds_on_another_seed_with_debug_and_dialogs() {
    let debug = Options {
        choices: Choices::Dialog,
        debug: true,
    };
    every_area_is_there(7, &debug);
}

/// Every area is there, whole (no placeholder markers), and has a board.
fn every_area_is_there(seed: u64, opts: &Options) {
    let c = checked("examples/gallery/map.rml");
    let m = build(&c, seed, opts);
    assert_eq!(m.diagnostics.len(), 1, "the expected warning, once");
    assert!(m.report.drawn.iter().all(|d| d.kind != DrawnKind::Marker));
    let boards = m
        .report
        .drawn
        .iter()
        .filter(|d| d.path.to_string().ends_with("/exhibit/area/placard"))
        .count();
    assert!(boards > 70, "{boards} exhibits");
}

/// What a visitor is told: every exhibit names the file it is really written in, its texts fit the
/// board's columns, and whatever one can pull or press says what it does.
#[test]
fn every_exhibit_explains_itself() {
    let c = checked("examples/gallery/map.rml");
    let exp = expand_map(&c, 0);
    let mut exhibits = Vec::new();
    let mut wrong = Vec::new();
    walk(exp.root.as_ref().unwrap(), false, &mut |i, labelled| {
        if is(i, "exhibit") {
            let source = &c.program.sources.get(i.span.file).path;
            let written_in = source.file_name().unwrap().to_string_lossy().to_string();
            if param(i, "file") != written_in {
                wrong.push(format!("{}: is in {written_in}", param(i, "title")));
            }
            exhibits.push(param(i, "title"));
            // (Signs of a column, at most: the board is three high, and the name leaves two.)
            for (text, signs) in [("title", 1), ("shows", 3), ("todo", 3)] {
                let lines = wrap_sign(&param(i, text)).len();
                if lines > signs * SIGN_LINES {
                    wrong.push(format!(
                        "{}: `{text}` takes {lines} lines",
                        param(i, "title")
                    ));
                }
            }
        }
        if is(i, "labelled") && wrap_sign(&param(i, "text")).len() > SIGN_LINES {
            wrong.push(format!("doesn't fit its sign: {}", param(i, "text")));
        }
        let control = i.tag == "lever" || i.tag.ends_with("_button");
        if control && !labelled {
            wrong.push(format!("{}: a {} without a label", i.path, i.tag));
        }
    });
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    let names: BTreeSet<_> = exhibits.iter().collect();
    assert_eq!(names.len(), exhibits.len(), "two exhibits of one name");
}

fn is(i: &Instance, component: &str) -> bool {
    matches!(&i.kind, Kind::Component { name, .. } if name == component)
}

fn param(i: &Instance, name: &str) -> String {
    match &i.attr(name).unwrap_or_else(|| panic!("{name}")).value {
        Value::Text(t) => t.clone(),
        Value::Rich(r) => rml::syntax::rich::plain(r),
        other => panic!("{name}: {other:?}"),
    }
}

/// Every element, and whether it stands in a `<labelled>` (or in a room, as furniture does).
fn walk(i: &Instance, labelled: bool, f: &mut dyn FnMut(&Instance, bool)) {
    f(i, labelled);
    let inside = labelled || is(i, "labelled") || i.tag == "room";
    for c in &i.children {
        walk(c, inside, f);
    }
}

/// Roads 7, 1 and 5 wide past everything that follows `road.width` (what comes out is tested in
/// `terrain/tests/widths.rs`).
#[test]
fn the_road_probe_builds() {
    road_map("tests/maps/road_probe.rml");
}

/// Borders, and things along the road, past everything a road meets (what comes out is tested in
/// `src/roads/tests.rs`).
#[test]
fn the_road_styles_probe_builds() {
    road_map("tests/maps/road_styles_probe.rml");
}

fn road_map(rel: &str) {
    let c = check_path(&Path::new(env!("CARGO_MANIFEST_DIR")).join(rel));
    assert_eq!(c.errors(), 0, "{}", c.program.render_diagnostics());
    for seed in [0, 7] {
        let m = compile_opts(&c, seed, &Options::default()).unwrap_or_else(|d| panic!("{d:?}"));
        assert!(m.diagnostics.is_empty(), "{:?}", m.diagnostics);
    }
}

/// The areas that need a road heading elsewhere, in a map of their own.
#[test]
fn the_southward_gallery_builds() {
    let c = checked("tests/maps/gallery_south.rml");
    let m = compile_opts(&c, 0, &Options::default()).unwrap_or_else(|d| panic!("{d:?}"));
    assert!(m.diagnostics.is_empty(), "{:?}", m.diagnostics);
}
