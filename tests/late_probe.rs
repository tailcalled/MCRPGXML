//! The late probe (docs/proposals/late-placement.md §8; docs/ARCHITECTURE.md): every stage after
//! the late phase must handle what it placed like anything else.
//!
//! Each example map is built twice with one area more at its end, whose build places (or not)
//! a fixture with everything a stage may care about: state, an `#id`, handlers, a reactive
//! build, a reactive `{% if %}` with an entity, a record, a building with a room, a static
//! state. With it, every stage's output must hold the fixture's parts. And everything the map
//! had without it must be as it was: the world outside the added area, every function but for
//! lines added, the report's lists but for entries at the end.
//!
//! A new stage that keeps a table of its own adds an assertion here.

use std::path::Path;

use rml::check::{Checked, check};
use rml::compile::{Compiled, compile};
use rml::expand::LATE_SEG;
use rml::syntax::loader::load_with;

/// The area added at the end of the map; `N`: how many fixtures its build places.
const AREA: &str = r#"
    <area length={40} edge="cliffs"><late_probe_placer n={N} side="left"/></area>
</map>"#;

const FIXTURE: &str = r#"
component late_probe_placer(n: int) -> Prop {
    <group layout="room" size={24x24}/>
    fn build(box: Box, ground: Ground) {
        for i in 0..n { place(<late_probe_fixture id="late_probe"/>, vec(0, 0, 0), blocked: "error"); }
    }
}
component late_probe_note() -> Record { <record/> pub state read: bool = false; pub fn find() { read = true; } }
component late_probe_fixture() {
    <group layout="grid">
        <late_probe_lamp lit={lit} on:use={light}/>
        <villager name="Probe" ai={false} invulnerable={true} on:talk={light}/>
        <group layout="stack">{% if lit %}<pig ai={false} invulnerable={true}/><stone/>{% else %}<glass/>{% endif %}</group>
        <chest><bread/></chest>
        <late_probe_note ref="found"/>
        <building walls="plain" size={5x5}>
            <floor><room on:enter={light}/></floor>
            <roof kind="flat"/>
        </building>
    </group>
    pub state lit: bool = false;
    static state times: int = 0;
    pub fn light() { lit = true; times += 1; found.find(); }
}
component late_probe_lamp(lit: bool) -> Prop {
    fn build(box: Box) {
        box.set(0, 0, 0, "oak_fence");
        box.set(0, 1, 0, if lit { "glowstone" } else { "stone" });
        box.mark("top", 0, 1, 0);
    }
}
"#;

fn with_probe(rel: &str, n: i32) -> Checked {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join(rel);
    let mut first = true;
    let program = load_with(&root, &mut |p: &Path| {
        let text = std::fs::read_to_string(p)?;
        if !std::mem::take(&mut first) {
            return Ok(text);
        }
        let (a, b) = text
            .rsplit_once("</map>")
            .expect("the root file has the map");
        let area = AREA.replace("{N}", &format!("{{{n}}}"));
        Ok(format!("{a}{area}{b}\n{FIXTURE}"))
    });
    let c = check(program);
    assert_eq!(c.errors(), 0, "{}", c.program.render_diagnostics());
    c
}

fn build(rel: &str, n: i32) -> Compiled {
    let c = with_probe(rel, n);
    match compile(&c, 0) {
        Ok(x) => x,
        Err(d) => panic!(
            "{rel}: {}",
            d.iter()
                .map(|d| d.render(&c.program.sources))
                .collect::<String>()
        ),
    }
}

/// `late` is `base` with more at its end, or (`among`: a map that places things late itself) among the
/// late ones there.
fn only_appends<T: PartialEq + std::fmt::Debug>(what: &str, base: &[T], late: &[T], among: bool) {
    assert!(late.len() > base.len(), "{what}: the late ones are missing");
    let mut rest = late.iter();
    for (i, x) in base.iter().enumerate() {
        if among {
            assert!(rest.any(|y| y == x), "{what}: {x:?} is gone, or moved");
        } else {
            assert_eq!(*x, late[i], "{what}: the originals come first, unchanged");
        }
    }
}

fn probe(rel: &str) {
    let base = build(rel, 0);
    let late = build(rel, 1);
    let (b, l) = (&base.report, &late.report);
    assert_eq!((l.late, &l.dropped), (b.late + 1, &b.dropped), "{rel}");
    let among = b.late > 0;
    let at = format!("late_probe_placer/{LATE_SEG}/late_probe");
    let inside = |p: &str| p.contains(&at);

    // Realize: each thing is drawn, with its id and where the report says.
    only_appends("drawn", &b.drawn, &l.drawn, among);
    for end in ["late_probe_lamp", "villager", "chest", "glass", "shell"] {
        let d = l
            .drawn
            .iter()
            .find(|d| inside(&d.path.to_string()) && d.path.to_string().ends_with(end))
            .unwrap_or_else(|| panic!("{rel}: `{end}` isn't drawn"));
        if !d.id.contains("villager") && end != "shell" {
            let there = late.world.block_state(late.world.get_block(d.pos));
            assert_eq!(there.to_string(), d.state, "{rel}: {end}");
        }
    }
    // The report: ids, marks, sites, records, handlers, click boxes.
    let id = l.ids.iter().find(|(id, ..)| id == "late_probe");
    let (_, lo, hi) = id.unwrap_or_else(|| panic!("{rel}: no box for the id"));
    assert!(lo.x < hi.x && lo.z < hi.z, "{rel}: its box spans it");
    only_appends("ids", &b.ids, &l.ids, among);
    only_appends("marks", &b.marks, &l.marks, among);
    only_appends("sites", &b.sites, &l.sites, among);
    only_appends("records", &b.records, &l.records, among);
    only_appends("interactions", &b.interactions, &l.interactions, among);
    let handlers = |c: &Compiled| -> Vec<String> {
        c.report
            .handlers
            .iter()
            .map(|h| format!("{} {} {}", h.event, h.element, h.function))
            .collect()
    };
    only_appends("handlers", &handlers(&base), &handlers(&late), among);
    let events: Vec<&str> = l
        .handlers
        .iter()
        .filter(|h| inside(&h.element.to_string()))
        .map(|h| h.event.as_str())
        .collect();
    for e in ["use", "talk", "enter"] {
        assert!(events.contains(&e), "{rel}: `on:{e}` in {events:?}");
    }
    // Builds and switches: the reactive build and the `{% if %}` change at runtime.
    only_appends("swaps", &b.swaps, &l.swaps, among);
    for kind in ["build", "if"] {
        assert!(
            l.swaps.iter().any(|s| s.kind == kind && inside(&s.path)),
            "{rel}: no reactive {kind}"
        );
    }
    // The scripts: its functions, its state's holders, the entity its hidden case summons.
    let lines = |c: &Compiled| -> Vec<String> {
        c.pack
            .functions()
            .flat_map(|(_, f)| f.lines().to_vec())
            .collect()
    };
    let all = lines(&late);
    let has = |words: &[&str]| all.iter().any(|l| words.iter().all(|w| l.contains(w)));
    assert!(
        has(&["late_probe.lit", "scoreboard players set"]),
        "{rel}: state"
    );
    assert!(
        has(&["static/late_probe_fixture.times"]),
        "{rel}: static state"
    );
    assert!(
        has(&["late_probe/grid"]) || has(&["late_probe/group"]),
        "{rel}"
    );
    assert!(has(&["summon", "pig"]), "{rel}: the hidden case's entity");
    assert!(has(&["found.read"]), "{rel}: the record's state");
    let f = late.pack.functions().any(|(id, _)| {
        let id = id.to_string();
        id.contains("late-/late_probe/light")
    });
    assert!(f, "{rel}: its function");

    // What was there before is as it was. (But for which tick a poll runs at: polls are spread
    // over the ticks by how many there are, regions over a few functions.)
    let line = |l: &str| match l.contains(" modulo ") || l.contains("#sys.tphase") {
        true => l.replace(|c: char| c.is_ascii_digit(), ""),
        false => l.to_string(),
    };
    for (id, f) in base.pack.functions() {
        if id.to_string().contains(":sys/regions/") {
            for x in f.lines().iter().filter(|x| x.starts_with("execute")) {
                assert!(all.contains(x), "{rel}: {id} lost or changed `{x}`");
            }
            continue;
        }
        let (_, g) = late
            .pack
            .functions()
            .find(|(j, _)| *j == id)
            .unwrap_or_else(|| panic!("{rel}: {id} is gone"));
        let mut rest = g.lines().iter();
        for x in f.lines() {
            assert!(
                rest.any(|y| line(y) == line(x)),
                "{rel}: {id} lost or changed `{x}`; now:\n{}",
                g.lines().join("\n")
            );
        }
    }
    let area = b.areas.last().expect("the added area");
    for (pos, chunk) in base.world.chunks() {
        let x = pos.x * 16 + 15;
        if x >= area.1.x {
            continue;
        }
        let other = late.world.chunk(pos).expect("the same chunks");
        for (a, b) in chunk.sections().iter().zip(other.sections()) {
            let same = match (a, b) {
                (Some(a), Some(b)) => a.blocks() == b.blocks(),
                (a, b) => a.is_none() && b.is_none(),
            };
            assert!(same, "{rel}: chunk {pos:?} changed");
        }
    }
}

#[test]
fn every_stage_handles_late_elements_in_the_tiny_map() {
    probe("examples/tiny/map.rml");
}

#[test]
fn every_stage_handles_late_elements_in_every_example() {
    for m in [
        "village",
        "slope",
        "turns",
        "landforms",
        "lamplighter",
        "gallery",
    ] {
        probe(&format!("examples/{m}/map.rml"));
    }
}
