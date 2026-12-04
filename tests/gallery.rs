//! The coverage gallery (`examples/gallery/`, docs/COVERAGE.md): it checks and builds with
//! nothing reported but the warning one of its areas is there to show, on two seeds and with
//! the options only a play-tester uses. What its areas do in the game is checked on the real
//! server by the `// Smoke:` lines beside them (docs/SCRIPT.md, "Testing").

use std::path::Path;

use rml::check::{Checked, check_path};
use rml::compile::{Choices, Compiled, Options, compile_opts};
use rml::realize::DrawnKind;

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

/// Every area is there, whole (no placeholder markers), and says what it shows.
fn every_area_is_there(seed: u64, opts: &Options) {
    let c = checked("examples/gallery/map.rml");
    let m = build(&c, seed, opts);
    assert_eq!(m.diagnostics.len(), 1, "the expected warning, once");
    assert!(m.report.drawn.iter().all(|d| d.kind != DrawnKind::Marker));
    // The sign `exhibit` puts in each, first (an area may have more signposts).
    let count = |end: &str, paths: &mut dyn Iterator<Item = String>| {
        paths.filter(|p| p.ends_with(end)).count()
    };
    let exhibits = count(
        "/exhibit/area",
        &mut m.report.areas.iter().map(|a| a.0.to_string()),
    );
    let signs = count(
        "/exhibit/area/signpost",
        &mut m.report.drawn.iter().map(|d| d.path.to_string()),
    );
    assert!(exhibits > 60, "{exhibits} areas");
    assert_eq!(signs, exhibits, "a sign in every area");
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
