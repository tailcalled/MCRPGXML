//! `rmlc build` on the examples: `examples/tiny` builds byte-identically twice and its report
//! matches the world; the lamplighter map builds without errors, its village and buildings
//! from the standard library; the village example builds byte-identically, every building
//! drawn, without warnings.
//! Positions come from the build report, never from constants.

use std::path::{Path, PathBuf};

use rml::check::check_path;
use rml::compile::{Compiled, compile};
use rml::realize::DrawnKind;

fn example(rel: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join(rel)
}

fn build(rel: &str, seed: u64) -> Compiled {
    let checked = check_path(&example(rel));
    assert_eq!(
        checked.errors(),
        0,
        "{}",
        checked.program.render_diagnostics()
    );
    match compile(&checked, seed) {
        Ok(c) => c,
        Err(d) => panic!(
            "build failed:\n{}",
            d.iter()
                .map(|d| d.render(&checked.program.sources))
                .collect::<String>()
        ),
    }
}

#[test]
fn tiny_builds_identically_twice() {
    let a = build("examples/tiny/map.rml", 0).files("world").unwrap();
    let b = build("examples/tiny/map.rml", 0).files("world").unwrap();
    assert!(a == b, "same seed, same bytes");
    let c = build("examples/tiny/map.rml", 1).files("world").unwrap();
    assert!(a != c, "the seed changes the world");
}

#[test]
fn tiny_report_matches_the_world() {
    let c = build("examples/tiny/map.rml", 0);
    // Nothing is reported.
    let msgs: Vec<&str> = c.diagnostics.iter().map(|d| d.message.as_str()).collect();
    assert!(msgs.is_empty(), "{:?}", c.diagnostics);
    let r = &c.report;
    // Two units change blocks at runtime (docs/SCRIPT.md, "Reactive blocks"): the garden's
    // gloom-dependent cobweb goes, and the lamp post's soul lantern becomes a lantern.
    let swaps: Vec<(&str, usize, Vec<String>)> = r
        .swaps
        .iter()
        .map(|s| {
            let (p, st) = s.probe.clone().unwrap();
            assert_eq!(c.world.block_state(c.world.get_block(p)).to_string(), st[0]);
            (s.kind, s.blocks, st)
        })
        .collect();
    assert_eq!(
        swaps,
        [
            (
                "if",
                1,
                vec!["minecraft:cobweb".into(), "minecraft:air".into()]
            ),
            (
                "build",
                1,
                vec!["minecraft:soul_lantern".into(), "minecraft:lantern".into()]
            ),
        ]
    );
    let w = &c.world;
    let id = |p| w.block_state(w.get_block(p)).id().to_string();
    // The road is `palette.path` (dirt path by default), with a slab where it climbs half a block.
    let floor = id(r.floor);
    assert!(
        floor == "minecraft:dirt_path" || floor.ends_with("_slab"),
        "spawn is on the road: {floor}"
    );
    assert_eq!(id(r.spawn), "minecraft:air");
    assert_eq!(c.level.spawn, r.spawn);
    assert_eq!(r.areas.len(), 2, "garden and crossroads");
    for d in &r.drawn {
        assert_eq!(id(d.pos), d.id, "{}", d.path);
        if d.kind != DrawnKind::Entity {
            assert_eq!(
                w.block_state(w.get_block(d.pos)).to_string(),
                d.state,
                "{}",
                d.path
            );
        }
    }
    // The chest is turned to face the road (it is written facing forward, north).
    let chest = r.drawn.iter().find(|d| d.kind == DrawnKind::Chest).unwrap();
    let road_z = r.spawn.z;
    let want = if chest.pos.z < road_z {
        "south"
    } else {
        "north"
    };
    assert!(
        chest.state == format!("minecraft:chest[facing={want}]")
            || (want == "north" && chest.state == "minecraft:chest"),
        "{}",
        chest.state
    );
    // Two lamp posts (build), unlit at first (the reactive seam: initial state).
    let posts: Vec<_> = r
        .drawn
        .iter()
        .filter(|d| d.kind == DrawnKind::Built)
        .collect();
    assert_eq!(posts.len(), 2);
    assert!(posts.iter().all(|d| d.id == "minecraft:soul_lantern"));
    assert!(r.drawn.iter().all(|d| d.kind != DrawnKind::Marker));
}

#[test]
fn village_example_builds_every_building_reproducibly() {
    let a = build("examples/village/map.rml", 3);
    assert!(
        a.diagnostics.is_empty(),
        "{:?}",
        a.diagnostics.iter().map(|d| &d.message).collect::<Vec<_>>()
    );
    let buildings = a
        .report
        .drawn
        .iter()
        .filter(|d| d.id == "minecraft:building")
        .count();
    assert_eq!(
        buildings, 10,
        "tavern, smithy, house, farmhouse, 4 cottages, tower, chapel"
    );
    assert!(
        a.report.drawn.iter().all(|d| d.kind != DrawnKind::Marker),
        "no placeholders left"
    );
    let b = build("examples/village/map.rml", 3);
    assert_eq!(a.files("w").unwrap(), b.files("w").unwrap());
}

#[test]
fn lamplighter_builds_with_its_buildings() {
    let c = build("examples/lamplighter/map.rml", 0);
    let r = &c.report;
    let count = |k| r.drawn.iter().filter(|d| d.kind == k).count();
    let markers = count(DrawnKind::Marker);
    // The standard library and the lamplighter library define every element (structures v2):
    // no placeholder markers are left.
    let buildings = r
        .drawn
        .iter()
        .filter(|d| d.id == "minecraft:building")
        .count();
    assert!(buildings >= 10, "{buildings} buildings");
    assert_eq!(markers, 0, "no placeholder markers left");
    assert!(count(DrawnKind::Entity) > 0, "the villagers");
    assert_eq!(r.areas.len(), 5);
    for w in r.areas.windows(2) {
        assert!(w[0].2.x < w[1].1.x, "areas in route order");
    }
}

#[test]
fn an_undefined_component_is_a_marker_with_a_sign() {
    // Unfinished features are tolerated: a component nobody defined yet is drawn as a marker,
    // and its sign names the component.
    let c = build("tests/maps/placeholder.rml", 0);
    let w = &c.world;
    let m = c
        .report
        .drawn
        .iter()
        .find(|d| d.kind == DrawnKind::Marker)
        .expect("a marker for <wishing_well>");
    assert_eq!(w.block_state(w.get_block(m.pos)).id(), "minecraft:oak_sign");
    assert!(
        m.line.as_deref().unwrap_or("").contains("WELL")
            || m.line.as_deref().unwrap_or("").contains("well"),
        "{:?}",
        m.line
    );
}

#[test]
fn players_are_placed_exactly_at_the_spawn() {
    // A 26.3 server recomputes the world spawn's height on first join and, in our void world,
    // drops the player into the void. The datapack places every new player itself, at the spawn
    // the layout chose, and makes it their respawn point; and the respawn radius is 0.
    let c = build("examples/tiny/map.rml", 42);
    let s = c.report.spawn;
    let ns = &c.report.namespace;
    let files = c.files("world").unwrap();
    let path = files
        .paths()
        .find(|p| p.ends_with(&format!("data/{ns}/function/player/place.mcfunction")))
        .expect("a player/place function")
        .to_string();
    let place = String::from_utf8(files.get(&path).unwrap().to_vec()).unwrap();
    assert!(
        place.contains(&format!("spawnpoint @s {} {} {}", s.x, s.y, s.z)),
        "{place}"
    );
    assert!(
        place.contains(&format!("tp @s {}.5 {} {}.5", s.x, s.y, s.z)),
        "{place}"
    );
    let tick = files
        .paths()
        .find(|p| p.ends_with(&format!("data/{ns}/function/tick.mcfunction")))
        .expect("a tick function");
    let tick = String::from_utf8(files.get(tick).unwrap().to_vec()).unwrap();
    assert!(
        tick.contains(&format!("run function {ns}:player/place")),
        "{tick}"
    );
    assert!(
        c.level
            .game_rules
            .iter()
            .any(|(k, v)| k == "respawn_radius" && format!("{v:?}").contains('0')),
        "{:?}",
        c.level.game_rules
    );
}

/// The datapack `examples/tiny` compiles to: every function and advancement except
/// `player/place` (it holds the spawn's coordinates, which come from layout), concatenated.
/// To update deliberately: `UPDATE_GOLDEN=1 cargo test --test build_examples`.
#[test]
fn tiny_datapack_matches_golden() {
    let c = build("examples/tiny/map.rml", 0);
    let files = c.pack.render().unwrap();
    let mut out = String::new();
    for p in files.paths() {
        let script = p.ends_with(".mcfunction") || p.contains("/advancement/");
        if !script || p.ends_with("player/place.mcfunction") {
            continue;
        }
        out.push_str(&format!("=== {p}\n"));
        out.push_str(std::str::from_utf8(files.get(p).unwrap()).unwrap());
    }
    let golden = example("tests/golden/tiny_datapack.txt");
    if std::env::var_os("UPDATE_GOLDEN").is_some() {
        std::fs::write(&golden, &out).expect("write golden");
    }
    let want = std::fs::read_to_string(&golden).expect("golden file (UPDATE_GOLDEN=1 writes it)");
    assert!(
        out == want,
        "the compiled datapack changed; if intended, run with UPDATE_GOLDEN=1\n--- got ---\n{out}"
    );
}
