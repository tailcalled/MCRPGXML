//! Buildings and villages: rooms fit their floors and don't overlap, doors join every room,
//! the ground floor has an entrance, stairs reach every floor, furniture stays in its room,
//! every building of a village is reachable from its streets, and buildings meet sloping
//! ground (foundations down to it, steps at the doors). Positions always come from the layout
//! under test (CLAUDE.md rule 7).

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use super::ground::FlatGround;
use super::hills::Hills;
use super::*;
use crate::structure::plan::{Plan, Rect, StairKind};

/// Checks a one-file program that may import the standard library.
fn check_with_std(src: &str) -> crate::check::Checked {
    let mut read = |p: &std::path::Path| {
        if p == std::path::Path::new("main.rml") {
            Ok(src.to_string())
        } else {
            std::fs::read_to_string(p)
        }
    };
    let checked = crate::check::check(crate::syntax::load_with(
        std::path::Path::new("main.rml"),
        &mut read,
    ));
    assert_eq!(
        checked.errors(),
        0,
        "{}",
        checked.program.render_diagnostics()
    );
    checked
}

const STD: &str =
    "import \"std/buildings.rml\";\nimport \"std/rooms.rml\";\nimport \"std/places.rml\";\n";

/// Lays out `src` (with the standard library) on `ground`; calls `f` with the layout.
fn with_layout(src: &str, seed: u64, ground: &dyn Ground, f: impl FnOnce(&Layout<'_>)) {
    let checked = check_with_std(&format!("{STD}{src}"));
    let exp = crate::expand::expand_map(&checked, seed);
    assert_eq!(exp.errors(), 0, "{:?}", exp.diagnostics);
    let root = exp.root.expect("a map");
    let initial = Initial::new(&root);
    let builds = crate::build::run(&checked, exp.bags, &root, &initial);
    assert_eq!(builds.errors(), 0, "{:?}", builds.diagnostics);
    let mut late = crate::build::attachment_builder(&checked, &builds, &initial);
    let l = layout_with(&root, &builds, &initial, ground, seed, &mut late).expect("a map");
    let errors: Vec<String> = l
        .diagnostics
        .iter()
        .filter(|d| d.is_error())
        .map(|d| d.message.clone())
        .collect();
    assert!(errors.is_empty(), "{errors:?}");
    f(&l);
}

/// Every building's plan, with its shell's placed node.
fn shells<'a, 't>(l: &'a Layout<'t>) -> Vec<(&'a Placed<'t>, &'a Plan)> {
    l.root
        .walk()
        .into_iter()
        .filter_map(|p| match &p.thing {
            Thing::Shell(plan) => Some((p, plan.as_ref())),
            _ => None,
        })
        .collect()
}

fn disjoint(a: &Rect, b: &Rect) -> bool {
    a.x1 < b.x0 || b.x1 < a.x0 || a.z1 < b.z0 || b.z1 < a.z0
}

/// Checks a plan's floors: rooms inside the walls and apart, every room reachable from the
/// entrance through doors (ground floor) or from the stairs (upper floors), and a flight or
/// ladder up to every floor, standing in rooms on both.
fn check_plan(plan: &Plan) {
    assert!(!plan.floors.is_empty());
    for (i, fp) in plan.floors.iter().enumerate() {
        for (k, r) in fp.rooms.iter().enumerate() {
            for (x, z) in r.cells() {
                // (A round tower's rooms are cut from its square: their corners are wall.)
                if plan.shape == crate::structure::plan::Shape::Rect {
                    assert!(
                        !plan.is_outer_wall(x, z),
                        "room {k} of floor {i} runs into the walls"
                    );
                }
            }
            for r2 in &fp.rooms[k + 1..] {
                assert!(disjoint(r, r2), "rooms overlap on floor {i}");
            }
            for &(x, z) in &fp.walls {
                assert!(
                    !r.contains(x, z),
                    "an inner wall runs through room {k} of floor {i}"
                );
            }
        }
        // Rooms joined by doors.
        let room_of = |x: i32, z: i32| {
            fp.rooms
                .iter()
                .position(|r| r.contains(x, z) && plan.is_inside(x, z))
        };
        let mut adj: BTreeMap<usize, BTreeSet<usize>> = BTreeMap::new();
        for d in fp.doors.iter().filter(|d| !d.exterior) {
            let (dx, dz) = d.dir.step();
            let a = room_of(d.x + dx, d.z + dz).expect("a room on one side of the door");
            let b = room_of(d.x - dx, d.z - dz).expect("a room on the other side");
            adj.entry(a).or_default().insert(b);
            adj.entry(b).or_default().insert(a);
        }
        let mut seen = BTreeSet::from([0usize]);
        let mut q = VecDeque::from([0usize]);
        while let Some(r) = q.pop_front() {
            for &n in adj.get(&r).into_iter().flatten() {
                if seen.insert(n) {
                    q.push_back(n);
                }
            }
        }
        assert_eq!(
            seen.len(),
            fp.rooms.len(),
            "floor {i}: rooms not all joined by doors"
        );
        if i == 0 {
            let ext: Vec<_> = fp.doors.iter().filter(|d| d.exterior).collect();
            assert!(!ext.is_empty(), "the ground floor has an entrance");
            for d in ext {
                assert!(
                    plan.is_outer_wall(d.x, d.z),
                    "an outside door in the outer wall"
                );
                let (dx, dz) = d.dir.step();
                assert!(!plan.in_body(d.x + dx, d.z + dz), "it opens outwards");
                assert!(room_of(d.x - dx, d.z - dz).is_some(), "into a room");
            }
        }
    }
    // Stairs to every floor.
    assert_eq!(plan.stairs.len(), plan.floors.len() - 1);
    for (i, st) in plan.stairs.iter().enumerate() {
        assert_eq!(st.from, i);
        let (lo, hi) = (&plan.floors[i], &plan.floors[i + 1]);
        let in_room = |fp: &crate::structure::plan::FloorPlan, c: (i32, i32)| {
            plan.is_inside(c.0, c.1) && fp.rooms.iter().any(|r| r.contains(c.0, c.1))
        };
        assert!(in_room(lo, st.approach) && in_room(hi, st.landing));
        for &c in &st.steps {
            assert!(in_room(lo, c), "stairs stand in a room");
        }
        for c in st.holes(plan.story) {
            assert!(in_room(hi, c), "the hole above the stairs is in a room");
        }
        if st.kind == StairKind::Flight {
            let rises = st.rises();
            assert_eq!(
                rises.last().map(|r| r.0),
                Some(plan.story),
                "one step per block of height"
            );
            assert!(rises[0].1.is_some(), "the flight starts with a step");
            let path: Vec<(i32, i32)> = std::iter::once(st.approach)
                .chain(st.steps.iter().copied())
                .chain(std::iter::once(st.landing))
                .collect();
            for w in path.windows(2) {
                assert_eq!(
                    (w[0].0 - w[1].0).abs() + (w[0].1 - w[1].1).abs(),
                    1,
                    "each step next to the last"
                );
            }
        }
    }
}

const TOWN: &str = "component m() { <map title=\"t\"><area>\
    <house/>\
    <cottage residents={2}/>\
    <tavern/>\
    <tower radius={4} floors={4}/>\
    <building><floor><room door=\"street\" weight={3}/><storeroom door=\"yard\"/><study/></floor>\
    <floor><bedroom/><bedroom/><bedroom/></floor><floor><room/></floor></building>\
    </area></map> }";

#[test]
fn rooms_doors_and_stairs_are_sound() {
    for seed in [0, 7, 42] {
        with_layout(TOWN, seed, &FlatGround, |l| {
            let s = shells(l);
            assert_eq!(s.len(), 5, "five buildings");
            for (_, plan) in s {
                check_plan(plan);
            }
        });
    }
}

#[test]
fn furniture_stays_in_its_room_and_nothing_overlaps() {
    with_layout(TOWN, 3, &FlatGround, |l| {
        // Layout's own overlap check found nothing (no errors); and every leaf in a room
        // is inside that room's box.
        for p in l.root.walk() {
            if p.inst.kind != crate::expand::Kind::Native("room".into()) {
                continue;
            }
            let (lo, hi) = (p.min, p.max());
            for c in p.walk().into_iter().skip(1).filter(|c| c.thing.is_leaf()) {
                let (a, b) = (c.min, c.max());
                assert!(
                    a.x >= lo.x && a.z >= lo.z && b.x <= hi.x && b.z <= hi.z,
                    "{} sticks out of its room {}",
                    c.path,
                    p.path
                );
            }
        }
    });
}

#[test]
fn marks_in_rooms_take_named_things() {
    let src = "component m() { <map title=\"t\"><area>\
        <cottage><villager name=\"Pip\" baby ai={false} at=\"bed\"/></cottage>\
        <smithy><villager name=\"Bram\" ai={false} at=\"anvil\"/></smithy>\
        </area></map> }";
    with_layout(src, 1, &FlatGround, |l| {
        for (name, owner) in [("Pip", "bed"), ("Bram", "anvil_stand")] {
            let who = l
                .root
                .walk()
                .into_iter()
                .find(|p| {
                    matches!(p.inst.attr("name").map(|a| &a.value), Some(Value::Text(t)) if t == name)
                })
                .expect("placed");
            let o = who.at_owner.as_ref().expect("at a mark");
            assert!(o.to_string().contains(owner), "{name} stands at {o}");
        }
    });
}

#[test]
fn buildings_are_deterministic_and_keyed_by_path() {
    let run = |src: &str, seed| {
        let mut out = Vec::new();
        with_layout(src, seed, &FlatGround, |l| {
            out = shells(l)
                .iter()
                .map(|(p, plan)| (p.path.to_string(), p.min, (*plan).clone()))
                .collect();
        });
        out
    };
    assert_eq!(run(TOWN, 5), run(TOWN, 5));
    assert_ne!(run(TOWN, 5), run(TOWN, 6));
}

const VILLAGE: &str = "component m() { <map title=\"t\"><area>\
    <village walls=\"palisade\">\
    <square><well at=\"center\"/></square>\
    <tavern/><smithy/>\
    {% for i in 0..5 %}<cottage/>{% endfor %}\
    <gate at=\"road_exit\"/>\
    </village></area></map> }";

#[test]
fn every_village_building_is_reachable_from_its_streets() {
    for seed in [0, 9] {
        with_layout(VILLAGE, seed, &FlatGround, |l| {
            let (paving_node, paving) = l
                .root
                .walk()
                .into_iter()
                .find_map(|p| match &p.thing {
                    Thing::Paving(pv) => Some((p, pv.clone())),
                    _ => None,
                })
                .expect("streets");
            // Street cells in the world.
            let (w0, d0) = paving.size;
            let streets: BTreeSet<(i32, i32)> = paving
                .streets
                .iter()
                .map(|&(x, z)| {
                    let (cx, cz) = paving_node.turn.cell(x, z, w0, d0);
                    (paving_node.min.x + cx, paving_node.min.z + cz)
                })
                .collect();
            // With the square's paving (the first thing after the streets), one network.
            let square = paving_node_square(l);
            let streets: BTreeSet<(i32, i32)> = streets.into_iter().chain(square).collect();
            let start = *streets.iter().next().expect("some streets");
            let mut seen = BTreeSet::from([start]);
            let mut q = VecDeque::from([start]);
            while let Some((x, z)) = q.pop_front() {
                for (dx, dz) in [(1, 0), (-1, 0), (0, 1), (0, -1)] {
                    let n = (x + dx, z + dz);
                    if streets.contains(&n) && seen.insert(n) {
                        q.push_back(n);
                    }
                }
            }
            let lost: Vec<_> = streets.difference(&seen).collect();
            assert!(
                lost.is_empty(),
                "the streets are one network; apart: {lost:?}, square {:?}",
                (paving_node_square(l).first(), paving_node_square(l).last())
            );
            // Every building's entrance: the cell in front of its door's steps meets a street.
            let s = shells(l);
            assert_eq!(s.len(), 7);
            for (p, plan) in s {
                let d = plan.floors[0].doors.iter().find(|d| d.exterior).unwrap();
                let (w0, d0) = plan.size;
                let (dx, dz) = d.dir.step();
                // Walk out of the footprint from the door; the first cell outside it.
                let (mut x, mut z) = (d.x, d.z);
                while (0..w0).contains(&x) && (0..d0).contains(&z) {
                    x += dx;
                    z += dz;
                }
                let (cx, cz) = p.turn.cell(x.clamp(0, w0 - 1), z.clamp(0, d0 - 1), w0, d0);
                let edge = (p.min.x + cx, p.min.z + cz);
                let near =
                    (-2..=2).any(|a| (-2..=2).any(|b| streets.contains(&(edge.0 + a, edge.1 + b))));
                assert!(near, "{} has no street at its door", p.path);
            }
        });
    }
}

/// The cells of the cluster's square (its first child after the streets).
fn paving_node_square(l: &Layout<'_>) -> Vec<(i32, i32)> {
    let cluster = l
        .root
        .walk()
        .into_iter()
        .find(|p| {
            p.children
                .first()
                .is_some_and(|c| matches!(c.thing, Thing::Paving(_)))
        })
        .expect("a cluster");
    let sq = &cluster.children[1];
    let (a, b) = (sq.min, sq.max());
    (a.x..=b.x)
        .flat_map(|x| (a.z..=b.z).map(move |z| (x, z)))
        .collect()
}

/// The ground under a placed building, relative to its floor, in its own frame.
fn local_ground<'a>(
    p: &'a Placed<'_>,
    plan: &'a Plan,
    g: &'a dyn Ground,
) -> impl Fn(i32, i32) -> i32 + 'a {
    let (w0, d0) = plan.size;
    move |x, z| {
        let (cx, cz) = p.turn.cell(x, z, w0, d0);
        g.stand_y(p.min.x + cx, p.min.z + cz) - (p.min.y + 1)
    }
}

#[test]
fn buildings_meet_sloping_ground() {
    let hills = Hills { amplitude: 5.0 };
    let checked = check_with_std(&format!("{STD}{TOWN}"));
    for seed in [1, 2] {
        let c = crate::compile::compile_with(&checked, seed, &hills).expect("builds");
        let w = &c.world;
        let air = |p: BlockPos| w.block_state(w.get_block(p)).is_air();
        for site in c.report.sites.iter().filter(|s| s.floor_y.is_some()) {
            let floor = site.floor_y.unwrap();
            // The floor sits at or above the ground under most of it (the upper quartile),
            // one block up: a plinth shows, nothing digs in deeply.
            let mut below = 0;
            let mut cols = 0;
            for x in site.min.x + 2..site.max.x - 1 {
                for z in site.min.z + 3..site.max.z - 2 {
                    let g = hills.stand_y(x, z);
                    cols += 1;
                    if g > floor {
                        below += 1;
                    }
                }
            }
            assert!(
                below * 3 <= cols,
                "{}: the floor is under the ground at {below} of {cols} columns",
                site.name
            );
        }
        // Under every building's floor slab, down to the ground: no gaps (a solid foundation),
        // except on stilts.
        with_layout(TOWN, seed, &hills, |l| {
            for (p, plan) in shells(l) {
                let stand = p.min.y + 1;
                let (w0, d0) = plan.size;
                if crate::structure::shell::on_stilts(plan, &local_ground(p, plan, &hills)) {
                    continue;
                }
                for (x, z) in plan.body.cells().filter(|&(x, z)| plan.is_outer_wall(x, z)) {
                    let (cx, cz) = p.turn.cell(x, z, w0, d0);
                    let (wx, wz) = (p.min.x + cx, p.min.z + cz);
                    let g = hills.surface(wx, wz);
                    for y in g..stand - 1 {
                        assert!(
                            !air(BlockPos::new(wx, y, wz)),
                            "{}: a gap under the wall at {wx} {y} {wz}",
                            p.path
                        );
                    }
                }
            }
        });
    }
}

#[test]
fn doors_have_a_way_down_to_the_ground() {
    let hills = Hills { amplitude: 5.0 };
    let checked = check_with_std(&format!("{STD}{TOWN}"));
    let c = crate::compile::compile_with(&checked, 4, &hills).expect("builds");
    let w = &c.world;
    let solid =
        |x: i32, y: i32, z: i32| !w.block_state(w.get_block(BlockPos::new(x, y, z))).is_air();
    with_layout(TOWN, 4, &hills, |l| {
        for (p, plan) in shells(l) {
            let stand = p.min.y + 1;
            let (w0, d0) = plan.size;
            if crate::structure::shell::on_stilts(plan, &local_ground(p, plan, &hills)) {
                continue; // a ladder down from the landing
            }
            for d in plan.floors[0].doors.iter().filter(|d| d.exterior) {
                // Walking out: each cell is at most one block lower than the last (steps), until
                // the ground.
                let (dx, dz) = d.dir.step();
                let mut level = stand;
                for j in 1..=crate::structure::shell::MAX_STEPS {
                    let (x, z) = (d.x + j * dx, d.z + j * dz);
                    if !(0..w0).contains(&x) || !(0..d0).contains(&z) {
                        break;
                    }
                    let (cx, cz) = p.turn.cell(x, z, w0, d0);
                    let (wx, wz) = (p.min.x + cx, p.min.z + cz);
                    // The top solid block at or below the level we're at.
                    let top = (level - 8..=level)
                        .rev()
                        .find(|&y| solid(wx, y, wz))
                        .unwrap_or(level - 9);
                    assert!(
                        top >= level - 2,
                        "{}: a drop of {} outside its door",
                        p.path,
                        level - 1 - top
                    );
                    assert!(
                        !solid(wx, top + 1, wz) && !solid(wx, top + 2, wz) || top + 1 > level,
                        "headroom"
                    );
                    level = top + 1;
                    if level <= hills.stand_y(wx, wz) {
                        break;
                    }
                }
            }
        }
    });
}

/// Walks every flight of stairs (and climbs every ladder) of a drawn building: straight onto
/// the first step, each step entered from its low front, landings level with the step before,
/// two blocks of headroom all the way, and straight off the last step onto the floor above.
fn walk_stairs(plan: &Plan, b: &crate::structure::Blocks, what: &str) {
    use crate::structure::Dir;
    use crate::version::families;
    let solid = |p: (i32, i32, i32)| b.solid(p) && !b.get(p).is_some_and(|s| s.contains("door"));
    let prop = |s: &str, k: &str| -> Option<String> {
        let i = s.find(&format!("{k}="))?;
        Some(s[i + k.len() + 1..].split([',', ']']).next()?.to_string())
    };
    for body in plan.bodies() {
        for st in &body.stairs {
            let y0 = body.level_y(st.from);
            let up = body.level_y(st.from + 1);
            let at = format!(
                "{what}: the stairs from level {} at {:?}",
                st.from, st.approach
            );
            if st.kind == StairKind::Ladder {
                let (x, z) = st.steps[0];
                for y in y0..up {
                    assert!(
                        b.get((x, y, z)).is_some_and(|s| s.starts_with("ladder")),
                        "{at}: a ladder at {y}"
                    );
                }
                continue;
            }
            let (ax, az) = st.approach;
            assert!(solid((ax, y0 - 1, az)), "{at}: floor under the approach");
            for y in y0..y0 + 2 {
                assert!(!solid((ax, y, az)), "{at}: headroom at the approach");
            }
            let mut prev = st.approach;
            let mut surface = 0;
            for (&c, (h, dir)) in st.steps.iter().zip(st.rises()) {
                let m = Dir::of_step(c.0 - prev.0, c.1 - prev.1).expect("next to the last");
                let y = y0 + h - 1;
                match dir {
                    Some(d) => {
                        assert_eq!(h, surface + 1, "{at}: a step rises one block");
                        let s = b.get((c.0, y, c.1)).unwrap_or("nothing");
                        assert!(families::is_stairs(s), "{at}: stairs at {c:?}, found {s}");
                        assert_eq!(d, m, "{at}: the step at {c:?} is entered from its front");
                        assert_eq!(
                            prop(s, "facing").as_deref(),
                            Some(m.name()),
                            "{at}: the step at {c:?} faces the way up ({s})"
                        );
                        assert_ne!(
                            prop(s, "half").as_deref(),
                            Some("top"),
                            "{at}: right side up"
                        );
                    }
                    None => {
                        assert_eq!(h, surface, "{at}: a landing is level with the step before");
                        assert!(solid((c.0, y, c.1)), "{at}: the landing at {c:?} is solid");
                    }
                }
                for yy in y + 1..y + 3 {
                    assert!(!solid((c.0, yy, c.1)), "{at}: headroom over {c:?} at {yy}");
                }
                surface = h;
                prev = c;
            }
            assert_eq!(y0 + surface, up, "{at}: the flight reaches the floor above");
            let last = *st.steps.last().unwrap();
            let (lx, lz) = st.landing;
            let m = Dir::of_step(lx - last.0, lz - last.1).expect("next to the last step");
            let s = b.get((last.0, up - 1, last.1)).unwrap_or("nothing");
            assert_eq!(
                prop(s, "facing").as_deref(),
                Some(m.name()),
                "{at}: straight off the top"
            );
            assert!(solid((lx, up - 1, lz)), "{at}: floor at the top");
            for y in up..up + 2 {
                assert!(!solid((lx, y, lz)), "{at}: headroom at the top");
            }
        }
    }
}

/// Every stair of every building in a layout, walked on its drawn shell (flat ground).
fn walk_all(l: &Layout<'_>, initial: &Initial, seed: u64) -> usize {
    let mut n = 0;
    for (p, plan) in shells(l) {
        let style = crate::structure::style_of(p.inst, &|v| initial.value(v));
        let key = crate::rng::Rng::new(seed).fork_path(p.path.segments());
        let d = crate::structure::shell::draw(plan, &style, &|_, _| -1, &key);
        walk_stairs(plan, &d.blocks, &p.path.to_string());
        n += plan.bodies().iter().map(|b| b.stairs.len()).sum::<usize>();
    }
    n
}

/// Lays out an example map (on flat ground) and walks every stair of every building in it.
fn walk_example(path: &str, seed: u64) -> usize {
    let checked = crate::check::check_path(std::path::Path::new(path));
    assert_eq!(checked.errors(), 0, "{path}");
    let exp = crate::expand::expand_map(&checked, seed);
    let root = exp.root.expect("a map");
    let initial = Initial::new(&root);
    let builds = crate::build::run(&checked, exp.bags, &root, &initial);
    let mut late = crate::build::attachment_builder(&checked, &builds, &initial);
    let l = layout_with(&root, &builds, &initial, &FlatGround, seed, &mut late).expect("a map");
    walk_all(&l, &initial, seed)
}

#[test]
fn every_stair_in_every_example_building_is_walkable() {
    let mut n = 0;
    for seed in [0, 1] {
        for ex in ["village", "lamplighter"] {
            n += walk_example(
                &format!("{}/examples/{ex}/map.rml", env!("CARGO_MANIFEST_DIR")),
                seed,
            );
        }
    }
    assert!(n > 10, "only {n} stairs walked");
}

#[test]
fn every_stair_in_the_test_town_is_walkable() {
    for seed in [0, 7, 42] {
        let checked = check_with_std(&format!("{STD}{TOWN}"));
        let exp = crate::expand::expand_map(&checked, seed);
        let root = exp.root.expect("a map");
        let initial = Initial::new(&root);
        let builds = crate::build::run(&checked, exp.bags, &root, &initial);
        let mut late = crate::build::attachment_builder(&checked, &builds, &initial);
        let l = layout_with(&root, &builds, &initial, &FlatGround, seed, &mut late).unwrap();
        walk_all(&l, &initial, seed);
    }
}
