//! `tests/maps/script_probe.rml`, the map the smoke test runs on the real server, compiles
//! without errors or script warnings. (What its functions do is checked in the compiler's
//! interpreter by `script::tests::script_probe_runs_like_the_smoke_test_expects`; this checks
//! the file the smoke test uses is buildable.)

use std::path::Path;

use rml::check::check_path;
use rml::compile::compile;

#[test]
fn script_probe_builds_cleanly() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/maps/script_probe.rml");
    let checked = check_path(&path);
    assert_eq!(
        checked.errors(),
        0,
        "{}",
        checked.program.render_diagnostics()
    );
    let c = compile(&checked, 42).unwrap_or_else(|d| panic!("{d:?}"));
    assert!(c.diagnostics.is_empty(), "{:?}", c.diagnostics);
    // The lever (and the quest journal's right-click, from std/quests.rml).
    let placed = c
        .report
        .handlers
        .iter()
        .filter(|h| !h.element.to_string().contains("quest_journal"))
        .count();
    assert_eq!(placed, 1, "the lever");
    // It is the lever itself that is pulled: no click box.
    assert!(c.report.interactions.is_empty());
}
