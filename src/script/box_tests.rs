//! `box` at runtime (docs/SCRIPT.md, "`box` at runtime"), run in the test interpreter
//! ([`super::sim`]): a handler extending a bridge by a runtime number of blocks, turned builds
//! writing the cells (and turned states) realize drew them with, a write waiting for its chunk,
//! the build-read error suppressed only for a read a `when ... changes` block writing the box
//! watches, and the errors for what can't be written at runtime.

use super::sim::Sim;
use crate::check::check_str;
use crate::compile::{Compiled, compile};
use crate::world::BlockPos;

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

/// The error messages of a build that must fail.
fn build_errors(src: &str) -> Vec<String> {
    let checked = check_str(src);
    assert_eq!(
        checked.errors(),
        0,
        "{}",
        checked.program.render_diagnostics()
    );
    match compile(&checked, 0) {
        Ok(_) => panic!("the build should fail"),
        Err(d) => d
            .iter()
            .filter(|d| d.is_error())
            .map(|d| d.message.clone())
            .collect(),
    }
}

fn loaded(c: &Compiled) -> Sim {
    let mut s = Sim::new(&c.pack);
    s.join("alex");
    s.call(&format!("{}:load", c.report.namespace), None);
    s
}

/// Where the build report put mark `name` of the element whose path ends in `suffix`.
fn mark(c: &Compiled, suffix: &str, name: &str) -> BlockPos {
    let key = format!("{suffix}:{name}");
    c.report
        .marks
        .iter()
        .find(|(k, _)| k.ends_with(&key))
        .unwrap_or_else(|| panic!("no mark {key}"))
        .1
}

fn world_block(c: &Compiled, p: BlockPos) -> String {
    c.world.block_state(c.world.get_block(p)).to_string()
}

fn key(p: BlockPos) -> (i32, i32, i32) {
    (p.x, p.y, p.z)
}

/// A bridge as long as a runtime number (`span`, 2 at first), drawn at its initial length;
/// `go` adds `more` (3) to `span` and the bridge's `when length changes` lays the planks past
/// what is built; `cap` puts stone on the third cell.
const BRIDGE: &str = "component bridge(length: int = 1) -> Prop {
    state built: int = length;
    fn build(box: Box) {
        for i in 0..length { box.set(0, 0, i, \"oak_planks\"); }
        box.mark(\"p0\", 0, 0, 0); box.mark(\"p1\", 0, 0, 1); box.mark(\"p2\", 0, 0, 2);
        box.mark(\"p3\", 0, 0, 3); box.mark(\"p4\", 0, 0, 4); box.mark(\"p5\", 0, 0, 5);
    }
    when length changes {
        while built < length {
            box.set(0, 0, built, \"oak_planks\");
            built += 1;
        }
    }
    pub fn cap() { box.set(0, 0, 2, \"stone\"); }
}
component m() {
    <map title=\"M\">
        <area length={20}>
            <lever on:use={go}/>
            <bridge ref=\"b\" length={span}/>
        </area>
    </map>
    state span: int = 2;
    state more: int = 3;
    fn go() { span += more; }
    pub fn cap() { b.cap(); }
}
";

#[test]
fn a_handler_extends_a_bridge_by_a_runtime_number_of_blocks() {
    let c = build(BRIDGE);
    let p: Vec<BlockPos> = (0..6).map(|i| mark(&c, "/b", &format!("p{i}"))).collect();
    // The build drew the initial length (2): its runtime `length` read at its initial value
    // (the `when length changes` block keeps the blocks up to date).
    assert_eq!(world_block(&c, p[0]), "minecraft:oak_planks");
    assert_eq!(world_block(&c, p[1]), "minecraft:oak_planks");
    assert_ne!(world_block(&c, p[2]), "minecraft:oak_planks");
    let mut s = loaded(&c);
    assert!(s.blocks.is_empty(), "nothing is written on load");
    s.call("m:m/go", None);
    // Three more planks, after the two drawn, in the cells the build's own marks name.
    let want: std::collections::BTreeMap<_, _> = p[2..5]
        .iter()
        .map(|q| (key(*q), "minecraft:oak_planks".to_string()))
        .collect();
    assert_eq!(s.blocks, want);
    assert!(
        s.storage.get("m:box", "q").is_some_and(|q| q.number() == 0),
        "nothing waits"
    );
}

/// KIOSK from `layout::turn_tests`: blocks whose states turn; `redo` writes the same blocks at
/// runtime.
const KIOSK: &str = "component kiosk() -> Prop {
    fn build(box: Box) {
        box.set(0, 0, 0, \"oak_stairs[facing=north,half=bottom,shape=straight]\");
        box.set(2, 0, 0, \"oak_log[axis=x]\");
        box.set(2, 0, 1, \"chest\");
        box.set(0, 0, 1, \"oak_fence[north=true]\");
    }
    pub fn redo() {
        box.set(0, 0, 0, \"oak_stairs[facing=north,half=bottom,shape=straight]\");
        box.set(2, 0, 0, \"oak_log[axis=x]\");
        box.set(2, 0, 1, \"chest\");
        box.set(0, 0, 1, \"oak_fence[north=true]\");
    }
}
component m() {
    <map title=\"M\"><area>
        <kiosk side=\"right\"/><kiosk side=\"left\"/><kiosk side=\"center\"/>
        <kiosk side=\"right\" facing=\"east\"/>
    </area></map>
}
";

#[test]
fn turned_builds_write_the_cells_and_states_realize_drew() {
    let c = build(KIOSK);
    let mut s = loaded(&c);
    for k in ["kiosk", "kiosk-2", "kiosk-3", "kiosk-4"] {
        s.blocks.clear();
        s.call(&format!("m:m/map/area/{k}/redo"), None);
        assert_eq!(s.blocks.len(), 4, "{k}");
        for (&(x, y, z), b) in &s.blocks {
            assert_eq!(
                &world_block(&c, BlockPos::new(x, y, z)),
                b,
                "{k} at {x} {y} {z}"
            );
        }
    }
    // The four kiosks really are turned four ways: their stairs face four ways.
    let mut facings = std::collections::BTreeSet::new();
    for k in ["kiosk", "kiosk-2", "kiosk-3", "kiosk-4"] {
        s.blocks.clear();
        s.call(&format!("m:m/map/area/{k}/redo"), None);
        let stairs = s.blocks.values().find(|b| b.contains("stairs")).unwrap();
        facings.insert(stairs.clone());
    }
    assert_eq!(facings.len(), 4, "{facings:?}");
}

#[test]
fn a_write_whose_chunk_isnt_loaded_waits_and_keeps_its_order() {
    let c = build(BRIDGE);
    let p: Vec<BlockPos> = (0..6).map(|i| mark(&c, "/b", &format!("p{i}"))).collect();
    let mut s = loaded(&c);
    let chunks: std::collections::BTreeSet<(i32, i32)> = p
        .iter()
        .map(|q| (q.x.div_euclid(16), q.z.div_euclid(16)))
        .collect();
    s.unloaded_chunks = chunks;
    s.call("m:m/go", None);
    s.call("m:m/cap", None);
    assert!(s.blocks.is_empty());
    let queue = |s: &Sim| s.storage.get("m:box", "q").map_or(0, |q| q.number());
    assert_eq!(queue(&s), 4, "three planks and the cap wait");
    s.run_ticks(45);
    assert!(s.blocks.is_empty(), "still not loaded");
    assert_eq!(queue(&s), 4);
    s.unloaded_chunks.clear();
    s.run_ticks(25);
    assert_eq!(queue(&s), 0);
    // The cap came after the first plank, so it stands where that plank went.
    assert_eq!(
        s.blocks.get(&key(p[2])).map(String::as_str),
        Some("minecraft:stone")
    );
    assert_eq!(
        s.blocks.get(&key(p[4])).map(String::as_str),
        Some("minecraft:oak_planks")
    );
    // Nothing armed any more: more ticks write nothing again.
    s.blocks.clear();
    s.run_ticks(60);
    assert!(s.blocks.is_empty());
}

#[test]
fn the_build_read_error_is_suppressed_only_by_a_when_changes_on_that_value_writing_the_box() {
    let body = "while built < length {
            box.set(0, 0, built, \"oak_planks\");
            built += 1;
        }";
    let read_error = |src: &str| {
        // The checker finds the plainest cases itself (user, 2026-12-07); the build stage,
        // which this test is about, must still find every one.
        let checked = check_str(src);
        for d in checked.program.diagnostics.iter().filter(|d| d.is_error()) {
            assert!(d.message.contains("`build` reads `length`"), "{d:?}");
        }
        let errs: Vec<String> = match compile(&checked, 0) {
            Ok(_) => panic!("the build should fail"),
            Err(d) => d
                .iter()
                .filter(|d| d.is_error())
                .map(|d| d.message.clone())
                .collect(),
        };
        assert!(
            errs.iter().any(|e| e.contains("`build` reads `0..length`")),
            "{errs:?}"
        );
    };
    // Without a box write in the `when length changes`, a build reading a runtime number is
    // an error, even though `cap` (a function no `when` calls) writes the box.
    read_error(&BRIDGE.replace(body, "built = length;"));
    // A `when` turning true (not `changes`) doesn't count.
    read_error(&BRIDGE.replace("when length changes {", "when length > 3 {"));
    // A `when ... changes` watching another value doesn't count: the build reads `length`
    // (the state `span`), the block watches `other` (the state `more`).
    read_error(
        &BRIDGE
            .replace(
                "component bridge(length: int = 1)",
                "component bridge(length: int = 1, other: int = 0)",
            )
            .replace("when length changes {", "when other changes {")
            .replace("length={span}", "length={span} other={more}"),
    );
    // With it, the build draws the initial value (above) and there is no error.
    let c = build(BRIDGE);
    assert!(c.diagnostics.iter().all(|d| !d.is_error()));
    // A `fill` in a function the block calls counts too.
    // (The bridge's `cap`, not the map's.)
    let fill = BRIDGE.replace(body, "fill_to(length);").replacen(
        "pub fn cap()",
        "fn fill_to(n: int) { box.fill(0, 0, built, 0, 0, n - 1, \"oak_planks\"); built = n; }
    pub fn cap()",
        1,
    );
    let c = build(&fill);
    let mut s = loaded(&c);
    s.call("m:m/go", None);
    let p: Vec<BlockPos> = (0..6).map(|i| mark(&c, "/b", &format!("p{i}"))).collect();
    for q in &p[2..5] {
        assert_eq!(
            s.blocks.get(&key(*q)).map(String::as_str),
            Some("minecraft:oak_planks")
        );
    }
    assert_eq!(s.blocks.get(&key(p[5])), None);
}

#[test]
fn a_param_passed_through_a_wrapper_is_watched_in_the_component_that_builds() {
    // `walkway` passes its own `n` on; the bridge's `when length changes` still watches the
    // map's `span`, and the wrapper needs no `when` of its own.
    let src = BRIDGE
        .replace("<bridge ref=\"b\" length={span}/>", "<walkway n={span}/>")
        .replace("pub fn cap() { b.cap(); }", "")
        + "component walkway(n: int = 1) -> Prop { <bridge length={n}/> }\n";
    let c = build(&src);
    let p: Vec<BlockPos> = (0..6)
        .map(|i| mark(&c, "/bridge", &format!("p{i}")))
        .collect();
    assert_ne!(world_block(&c, p[2]), "minecraft:oak_planks");
    let mut s = loaded(&c);
    s.call("m:m/go", None);
    for q in &p[2..5] {
        assert_eq!(
            s.blocks.get(&key(*q)).map(String::as_str),
            Some("minecraft:oak_planks")
        );
    }
}

#[test]
fn what_runtime_code_cant_write_is_an_error() {
    let src = |body: &str| {
        format!(
            "component gate() -> Prop {{
                state shut: bool = true;
                state n: int = 1;
                fn build(box: Box) {{ box.set(0, 0, 0, \"oak_fence\"); }}
                pub fn open() {{ {body} }}
            }}
            component m() {{
                <map title=\"M\"><area><gate ref=\"g\"/></area></map>
                pub fn go() {{ g.open(); }}
            }}"
        )
    };
    let errs = build_errors(&src(
        "box.set(0, 0, 0, if shut { \"oak_fence\" } else { \"air\" });",
    ));
    assert!(
        errs.iter()
            .any(|e| e.contains("must be known when the map is compiled")),
        "{errs:?}"
    );
    let errs = build_errors(&src("box.wall(0, 0, 2, 0, 0, 2, \"stone\");"));
    assert!(
        errs.iter()
            .any(|e| e.contains("`box.wall` runs only in `build`")),
        "{errs:?}"
    );
    let errs = build_errors(&src("box.fill(0, 0, 0, 40, 40, 40, \"air\");"));
    assert!(
        errs.iter()
            .any(|e| e.contains("`box.fill` of 68921 blocks")),
        "{errs:?}"
    );
    // A computed coordinate is fine.
    build(&src("box.set(0, n, 0, \"air\");"));
}

/// An attachment (a build taking the shell) at a building's door: `redo` writes, at runtime,
/// the blocks its build drew, through `box.at(shell.mark("door"))` and its own box (the
/// building's frame); `when n changes` keeps a lantern post as tall as `n` (a kept read: drawn
/// at its initial value). Two buildings, turned two ways.
const PORCH: &str = "component porch(n: int = 0) -> Prop {
    fn build(box: Box, shell: Shell) {
        let b = box.at(shell.mark(\"door\"));
        b.set(2, 0, 0, \"oak_log[axis=x]\");
        b.set(2, 1, 0, \"oak_stairs[facing=north,half=bottom,shape=straight]\");
        for i in 0..n { b.set(-2, i, 0, \"oak_fence\"); }
        b.mark(\"log\", 2, 0, 0);
        b.mark(\"p0\", -2, 0, 0); b.mark(\"p1\", -2, 1, 0); b.mark(\"p2\", -2, 2, 0);
    }
    when n changes { box.at(shell.mark(\"door\")).set(-2, n - 1, 0, \"gold_block\"); }
    pub fn redo() {
        box.at(shell.mark(\"door\")).set(2, 0, 0, \"oak_log[axis=x]\");
        box.at(shell.mark(\"door\")).set(2, 1, 0, \"oak_stairs[facing=north,half=bottom,shape=straight]\");
        box.at(shell.mark(\"no_such_mark\")).set(0, 0, 0, \"stone\");
        box.at(none).set(0, 0, 0, \"stone\");
    }
}
component m() {
    <map title=\"M\"><area length={40}>
        <lever on:use={go}/>
        <building side=\"left\"><porch ref=\"a\" n={posts}/><floor><room door=\"street\"/></floor><roof/></building>
        <building side=\"right\"><porch ref=\"b\" n={posts}/><floor><room door=\"street\"/></floor><roof/></building>
    </area></map>
    state posts: int = 1;
    fn go() { posts += 1; }
    pub fn redo() { a.redo(); b.redo(); }
}
";

#[test]
fn an_attachment_writes_through_its_marks_at_runtime() {
    let c = build(PORCH);
    assert!(c.diagnostics.is_empty(), "{:?}", c.diagnostics);
    let mut s = loaded(&c);
    // `redo` writes exactly the blocks (and turned states) realize drew, in each building;
    // a mark the building lacks, and `none`, write nothing.
    let mut stairs = std::collections::BTreeSet::new();
    s.call("m:m/redo", None);
    assert_eq!(s.blocks.len(), 4, "{:?}", s.blocks);
    for (&(x, y, z), b) in &s.blocks {
        assert_eq!(
            &world_block(&c, BlockPos::new(x, y, z)),
            b,
            "at {x} {y} {z}"
        );
        if b.contains("stairs") {
            stairs.insert(b.clone());
        }
    }
    let marked: Vec<BlockPos> = c
        .report
        .marks
        .iter()
        .filter(|(k, _)| k.ends_with(":log"))
        .map(|(_, p)| *p)
        .collect();
    assert_eq!(marked.len(), 2);
    assert_eq!(stairs.len(), 2, "the buildings face two ways: {stairs:?}");
    for p in &marked {
        assert!(s.blocks.contains_key(&key(*p)), "the log at its mark");
    }
    // `n` was drawn at its initial value (1); each change lays gold at the new top.
    s.blocks.clear();
    for suffix in ["/a", "/b"] {
        assert!(world_block(&c, mark(&c, suffix, "p0")).starts_with("minecraft:oak_fence"));
        assert_eq!(world_block(&c, mark(&c, suffix, "p1")), "minecraft:air");
    }
    s.call("m:m/go", None);
    let want: std::collections::BTreeMap<_, _> = ["/a", "/b"]
        .iter()
        .map(|sfx| (key(mark(&c, sfx, "p1")), "minecraft:gold_block".to_string()))
        .collect();
    assert_eq!(s.blocks, want);
}

#[test]
fn a_mark_chosen_at_runtime_is_an_error() {
    let src = PORCH.replacen(
        "pub fn redo() {",
        "pub fn pick(name: text) { box.at(shell.mark(name)).set(0, 0, 0, \"stone\"); }\n    pub fn redo() {",
        1,
    ).replace("pub fn redo() { a.redo(); b.redo(); }", "pub fn redo() { a.redo(); b.redo(); a.pick(\"door\"); }");
    let errors = build_errors(&src);
    assert!(
        errors
            .iter()
            .any(|e| e.contains("`box.at` takes `shell.mark(name)` with a name known")),
        "{errors:?}"
    );
}

#[test]
fn a_build_call_over_too_many_blocks_is_an_error_before_it_makes_them() {
    let errors = |body: &str| {
        build_errors(&format!(
            "component prop() -> Prop {{ fn build(box: Box) {{ {body} }} }}
            component m() {{ <map title=\"M\"><area><prop/></area></map> }}"
        ))
    };
    // The message counts the whole call: known without placing a block. (The largest call would
    // be 135 million blocks; these are small enough to survive without the check.)
    assert_eq!(
        errors("box.fill(60, 0, -59, -59, 119, 60, \"stone\");"),
        ["`box.fill` of 1728000 blocks, but a `build` places at most 200000"]
    );
    assert_eq!(
        errors("box.wall(0, 0, 99, 99, -5, 200, \"stone\");"),
        ["`box.wall` of 2000000 blocks, but a `build` places at most 200000"]
    );
    // Calls that are small enough each still count together.
    assert_eq!(
        errors(
            "box.fill(0, 0, 0, 99, 9, 99, \"stone\"); box.fill(0, 10, 0, 99, 20, 99, \"stone\");"
        ),
        ["`build` placed more than 200000 blocks"]
    );
}

#[test]
fn a_claim_reaches_no_further_than_the_build_box() {
    let src = |to: &str| {
        PORCH.replacen(
            "let b = box.at(shell.mark(\"door\"));",
            &format!(
                "let b = box.at(shell.mark(\"door\")); shell.claim(shell.mark(\"door\"), 0, {to});"
            ),
            1,
        )
    };
    build(&src("2"));
    let e = build_errors(&src("100000"));
    assert!(
        e.iter()
            .all(|e| e == "box coordinate 100000 is outside the build box"),
        "{e:?}"
    );
}
