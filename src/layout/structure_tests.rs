//! Buildings and villages: rooms fit their floors and don't overlap, doors join every room,
//! the ground floor has an entrance, stairs reach every floor, furniture stays in its room,
//! every building of a village is reachable from its streets, and buildings meet sloping
//! ground (foundations down to it, steps at the doors). Positions always come from the layout
//! under test (CLAUDE.md rule 7).

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use super::ground::FlatGround;
use super::hills::Hills;
use super::*;
use crate::structure::Dir;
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
    let mut exp = crate::expand::expand_map(&checked, seed);
    assert_eq!(exp.errors(), 0, "{:?}", exp.diagnostics);
    let root = exp.root.expect("a map");
    let initial = Initial::new(&root);
    let builds = crate::build::run(&checked, &mut exp.builder, &root, &initial);
    assert_eq!(builds.errors(), 0, "{:?}", builds.diagnostics);
    let mut attach = crate::build::attachment_builder(&checked, exp.builder, &initial);
    let l = layout_with(&root, &builds, &initial, ground, seed, &mut attach).expect("a map");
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
/// ladder up to every floor, standing in rooms on both ([`check_stairs`]).
fn check_plan(plan: &Plan) {
    check_rooms(plan);
    check_stairs(plan);
}

/// [`check_plan`] without the stairs (a building with `stairs="none"`).
fn check_rooms(plan: &Plan) {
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
        // (A door through a wall shared with a wing has its other side in the other body.)
        let shared = |d: &&crate::structure::plan::Door| {
            let (dx, dz) = d.dir.step();
            !plan.is_inside(d.x + dx, d.z + dz) || !plan.is_inside(d.x - dx, d.z - dz)
        };
        for d in fp.doors.iter().filter(|d| !d.exterior && !shared(d)) {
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
        if i == plan.cellars && plan.wings.iter().all(|w| w.body.z0 >= plan.body.z0) {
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
}

/// A flight or ladder up to every floor (and the attic), standing in rooms on both.
fn check_stairs(plan: &Plan) {
    let levels = plan.floors.len() + usize::from(plan.attic.is_some());
    assert_eq!(plan.stairs.len(), levels - 1);
    for (i, st) in plan.stairs.iter().enumerate() {
        assert_eq!(st.from, i);
        let (lo, hi) = (plan.level(i).unwrap(), plan.level(i + 1).unwrap());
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
        if st.kind != StairKind::Ladder {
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
            // No street runs along the enclosure: a street cell beside the ring (within a
            // block) is only at the entrance, where the street crosses it (user, 2026-12-01).
            let ring: BTreeSet<(i32, i32)> = paving.ring.iter().copied().collect();
            let beside = |&(x, z): &(i32, i32)| {
                (-1..=1).any(|a| (-1..=1).any(|b| ring.contains(&(x + a, z + b))))
            };
            let along: Vec<&(i32, i32)> = paving.streets.iter().filter(|c| beside(c)).collect();
            if let Some(&&first) = along.first() {
                let spread = along
                    .iter()
                    .map(|&&(x, z)| (x - first.0).abs().max((z - first.1).abs()))
                    .max()
                    .unwrap_or(0);
                assert!(
                    spread <= 6,
                    "seed {seed}: streets run beside the palisade away from the entrance: {along:?}"
                );
            }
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

/// The cells of the village's square (its first child after the streets).
fn paving_node_square(l: &Layout<'_>) -> Vec<(i32, i32)> {
    let village = l
        .root
        .walk()
        .into_iter()
        .find(|p| {
            p.children
                .first()
                .is_some_and(|c| matches!(c.thing, Thing::Paving(_)))
        })
        .expect("a village");
    let sq = &village.children[1];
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
            // The floor sits at the median of the ground under it (terrain v6): it digs in on
            // the high side (the terrain cuts that back), a plinth shows on the low side.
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
                below * 2 <= cols + cols / 8,
                "{}: the floor is under the ground at {below} of {cols} columns",
                site.name
            );
        }
        // Under every building's floor slab, down to the ground: no gaps (a solid foundation),
        // except on stilts.
        with_layout(TOWN, seed, &hills, |l| {
            for (p, plan) in shells(l) {
                // Nothing of it floats on the slope either (attachments' footings included).
                let style = crate::structure::style_of(p.inst, &|v| v.clone());
                let key = crate::rng::Rng::new(seed).fork_path(p.path.segments());
                let g = local_ground(p, plan, &hills);
                let d = crate::structure::shell::draw(plan, &style, &g, &key);
                nothing_floats(&d.blocks, &g, &p.path.to_string());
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
            // Three blocks over the approach: the first step steps up from it.
            for y in y0..y0 + 3 {
                assert!(!solid((ax, y, az)), "{at}: headroom at the approach");
            }
            let mut prev = st.approach;
            let mut surface = 0;
            let rises = st.rises();
            for (k, (&c, &(h, dir))) in st.steps.iter().zip(&rises).enumerate() {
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
                // Two free blocks over every step and landing, a third where the next cell
                // steps up (the head rises before the feet move on).
                let up_next = rises.get(k + 1).is_some_and(|r| r.1.is_some());
                for yy in y + 1..y + if up_next { 4 } else { 3 } {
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

/// Checks that nothing of a drawn building (its shell, wings and attachments) floats: every
/// block is joined, through other blocks of the building, to one standing on the
/// ground (`ground(x, z)`: the stand level, so a block at or below it rests on the ground).
fn nothing_floats(b: &crate::structure::Blocks, ground: &dyn Fn(i32, i32) -> i32, what: &str) {
    let mut seen: BTreeSet<(i32, i32, i32)> = BTreeSet::new();
    let mut queue: VecDeque<(i32, i32, i32)> = VecDeque::new();
    for &p in b.map.keys().filter(|p| b.solid(**p)) {
        if p.1 <= ground(p.0, p.2) {
            seen.insert(p);
            queue.push_back(p);
        }
    }
    // Faces and edges: a roof's courses of stairs climb diagonally, each stair's tall half
    // against the course above (they touch along an edge; corners alone don't count).
    let mut steps = Vec::new();
    for dx in -1i32..=1 {
        for dy in -1i32..=1 {
            for dz in -1i32..=1 {
                let n = dx.abs() + dy.abs() + dz.abs();
                if n == 1 || n == 2 {
                    steps.push((dx, dy, dz));
                }
            }
        }
    }
    while let Some((x, y, z)) = queue.pop_front() {
        for &(dx, dy, dz) in &steps {
            let q = (x + dx, y + dy, z + dz);
            if b.solid(q) && seen.insert(q) {
                queue.push_back(q);
            }
        }
    }
    let floating: Vec<String> = b
        .map
        .iter()
        .filter(|(p, _)| b.solid(**p) && !seen.contains(*p))
        .map(|(p, bl)| format!("{bl} at {p:?}"))
        .collect();
    assert!(
        floating.is_empty(),
        "{what}: {} blocks float: {:?}",
        floating.len(),
        &floating[..floating.len().min(12)]
    );
}

/// Checks that no wall shows through a roof: drawn with a roof of its own material (and no
/// weathering), every column under a body's roof (the main building's or a wing's, outside
/// the other bodies and the attachments, which may pass through it) is roof from the roof's
/// underside up, with nothing over it but another body's eaves.
fn no_wall_shows_through_roofs(plan: &Plan, key: &crate::rng::Rng, what: &str) {
    use crate::structure::brush::RoofShape;
    let style = crate::structure::Style::from_lookup(
        |n| (n == "palette.roof").then(|| "warped_stairs".to_string()),
        0.0,
        0.0,
    );
    let d = crate::structure::shell::draw(plan, &style, &|_, _| -1, key);
    let b = &d.blocks;
    let bodies = plan.bodies();
    let attached: BTreeSet<(i32, i32)> = bodies
        .iter()
        .flat_map(|body| body.attached.iter())
        .flat_map(|a| a.blocks().map(|((x, _, z), _)| (*x, *z)))
        .collect();
    // (Vines hang on a tower's face over the roof beside it.)
    let hangs = |bl: &str| bl.contains("vine") || bl.contains("lichen");
    let roofing = |bl: &str| bl.trim_start_matches("minecraft:").starts_with("warped_");
    let mut columns: BTreeMap<(i32, i32), Vec<(i32, &str)>> = BTreeMap::new();
    for (&(x, y, z), bl) in &b.map {
        if b.solid((x, y, z)) && !hangs(bl) {
            columns.entry((x, z)).or_default().push((y, bl));
        }
    }
    for (i, body) in bodies.iter().enumerate() {
        if matches!(body.roof, RoofShape::Flat | RoofShape::None) {
            continue;
        }
        for (&(x, z), &(bottom, top)) in &crate::structure::shell::roof_spans(body) {
            let other = bodies
                .iter()
                .enumerate()
                .any(|(k, o)| k != i && o.in_body(x, z));
            if !body.in_body(x, z) || other || attached.contains(&(x, z)) {
                continue;
            }
            for &(y, bl) in columns.get(&(x, z)).into_iter().flatten() {
                assert!(
                    y < bottom || roofing(bl),
                    "{what}: body {i} {:?}: `{bl}` at {:?} shows through its roof ({bottom}..={top})",
                    body.body,
                    (x, y, z),
                );
            }
        }
    }
}

/// Every building in a layout, drawn on flat ground: every stair walked, nothing floating.
fn walk_all(l: &Layout<'_>, initial: &Initial, seed: u64) -> usize {
    let mut n = 0;
    for (p, plan) in shells(l) {
        let style = crate::structure::style_of(p.inst, &|v| initial.value(v));
        let key = crate::rng::Rng::new(seed).fork_path(p.path.segments());
        let d = crate::structure::shell::draw(plan, &style, &|_, _| -1, &key);
        walk_stairs(plan, &d.blocks, &p.path.to_string());
        nothing_floats(&d.blocks, &|_, _| -1, &p.path.to_string());
        no_wall_shows_through_roofs(plan, &key, &p.path.to_string());
        wall_stairs_are_railed(plan, &d.blocks, &p.path.to_string());
        n += plan.bodies().iter().map(|b| b.stairs.len()).sum::<usize>();
    }
    n
}

/// Lays out an example map (on flat ground) and walks every stair of every building in it.
fn walk_example(path: &str, seed: u64) -> usize {
    let checked = crate::check::check_path(std::path::Path::new(path));
    assert_eq!(checked.errors(), 0, "{path}");
    let mut exp = crate::expand::expand_map(&checked, seed);
    let root = exp.root.expect("a map");
    let initial = Initial::new(&root);
    let builds = crate::build::run(&checked, &mut exp.builder, &root, &initial);
    let mut attach = crate::build::attachment_builder(&checked, exp.builder, &initial);
    let l = layout_with(&root, &builds, &initial, &FlatGround, seed, &mut attach).expect("a map");
    walk_all(&l, &initial, seed)
}

#[test]
fn every_stair_in_every_example_building_is_walkable_and_nothing_floats() {
    let mut n = 0;
    for seed in [0, 1] {
        for ex in ["village", "lamplighter", "landforms", "tiny", "turns"] {
            n += walk_example(
                &format!("{}/examples/{ex}/map.rml", env!("CARGO_MANIFEST_DIR")),
                seed,
            );
        }
    }
    assert!(n > 10, "only {n} stairs walked");
}

#[test]
fn every_stair_in_the_test_town_is_walkable_and_nothing_floats() {
    for (seed, town) in [(0, TOWN), (7, TOWN), (42, TOWN), (0, V2), (3, V2)] {
        let checked = check_with_std(&format!("{STD}{town}"));
        let mut exp = crate::expand::expand_map(&checked, seed);
        let root = exp.root.expect("a map");
        let initial = Initial::new(&root);
        let builds = crate::build::run(&checked, &mut exp.builder, &root, &initial);
        let mut attach = crate::build::attachment_builder(&checked, exp.builder, &initial);
        let l = layout_with(&root, &builds, &initial, &FlatGround, seed, &mut attach).unwrap();
        walk_all(&l, &initial, seed);
    }
}

/// No wall shows through any roof: every roof kind over even and odd widths and depths,
/// one and two floors, tall stories (a chapel's), every overhang, a wing and a round tower.
#[test]
fn no_wall_shows_through_any_roof() {
    let sizes = ["5x5", "6x5", "7x6", "8x7", "9x8", "10x7", "11x9", "9x14"];
    let kinds = ["gable", "steep", "hip", "shed", "cone", "flat", "open"];
    let mut src = String::from("component m() { <map title=\"t\"><area>");
    for (i, kind) in kinds.iter().enumerate() {
        for (j, size) in sizes.iter().enumerate() {
            let story = [4, 5, 7][(i + j) % 3];
            let floors = 1 + (i + j) % 2;
            let overhang = (i + 2 * j) % 3;
            src += &format!("<building size={{{size}}} story={{{story}}}>");
            for _ in 0..floors {
                src += "<floor><room door=\"street\"/></floor>";
            }
            if j % 3 == 0 {
                src += &format!(
                    "<wing side=\"back\" size={{5x5}}><floor><room/></floor>\
                     <roof kind=\"{kind}\"/></wing>"
                );
            }
            src += &format!("<roof kind=\"{kind}\" overhang={{{overhang}}}/></building>");
        }
    }
    src += "<tower/><chapel/></area></map> }";
    with_layout(&src, 0, &FlatGround, |l| {
        let mut n = 0;
        for (p, plan) in shells(l) {
            let key = crate::rng::Rng::new(0).fork_path(p.path.segments());
            no_wall_shows_through_roofs(plan, &key, &p.path.to_string());
            n += 1;
        }
        assert!(n >= kinds.len() * sizes.len(), "only {n} buildings");
    });
}

/// Round towers, small to large, climb by a spiral round a newel on every floor (never a
/// ladder), walkable, nothing floating; `stairs="none"` still gets none.
#[test]
fn round_towers_wind_a_spiral_round_a_newel() {
    let mut src = String::from("component m() { <map title=\"t\"><area>");
    for r in 3..=6 {
        src += &format!("<tower radius={{{r}}} floors={{3}} stairs=\"spiral\"/>");
    }
    src += "<tower radius={4} stairs=\"none\"/></area></map> }";
    for seed in [0, 1] {
        with_layout(&src, seed, &FlatGround, |l| {
            let towers = shells(l);
            assert_eq!(towers.len(), 5);
            for (p, plan) in &towers[..4] {
                check_plan(plan);
                assert!(
                    plan.stairs.iter().all(|s| s.kind == StairKind::Spiral),
                    "{}: {:?}",
                    p.path,
                    plan.stairs
                );
                // Each spiral goes on from the landing of the one below.
                for w in plan.stairs.windows(2) {
                    assert_eq!(w[1].approach, w[0].landing);
                }
                let key = crate::rng::Rng::new(seed).fork_path(p.path.segments());
                let d = crate::structure::shell::draw(plan, &Default::default(), &|_, _| -1, &key);
                walk_stairs(plan, &d.blocks, &p.path.to_string());
                nothing_floats(&d.blocks, &|_, _| -1, &p.path.to_string());
                wells_are_railed(plan, &d.blocks, &p.path.to_string());
            }
            assert!(towers[4].1.stairs.is_empty());
        });
    }
}

/// A round tower whose upper floors are split into two rooms across the middle (the
/// lighthouse's) still climbs by a spiral on every floor, its newel moved into one room;
/// every floor's well is railed.
#[test]
fn split_round_towers_keep_their_spiral() {
    let mut src = String::from("component m() { <map title=\"t\"><area>");
    for r in [5, 6] {
        src += &format!(
            "<tower radius={{{r}}} stairs=\"spiral\"><floor><room door=\"street\"/></floor>\
             <floor><storeroom/><room/></floor><floor><bedroom/><room/></floor>\
             <floor><study/><room/></floor></tower>"
        );
    }
    src += "</area></map> }";
    for seed in [0, 1, 2] {
        with_layout(&src, seed, &FlatGround, |l| {
            for (p, plan) in shells(l) {
                check_plan(plan);
                assert!(
                    plan.stairs.iter().all(|s| s.kind == StairKind::Spiral),
                    "{}: {:?}",
                    p.path,
                    plan.stairs.iter().map(|s| s.kind).collect::<Vec<_>>()
                );
                for w in plan.stairs.windows(2) {
                    assert_eq!(w[1].approach, w[0].landing);
                    assert_eq!(w[1].newel, w[0].newel);
                }
                let key = crate::rng::Rng::new(seed).fork_path(p.path.segments());
                let d = crate::structure::shell::draw(plan, &Default::default(), &|_, _| -1, &key);
                walk_stairs(plan, &d.blocks, &p.path.to_string());
                nothing_floats(&d.blocks, &|_, _| -1, &p.path.to_string());
                wells_are_railed(plan, &d.blocks, &p.path.to_string());
            }
        });
    }
}

/// Nobody walks off a floor into a spiral's well: no cell round the newel open two or more
/// blocks down (at the floor above each spiral) is beside a cell someone stands on there
/// (its floor, or a step one up).
fn wells_are_railed(plan: &Plan, b: &crate::structure::Blocks, what: &str) {
    use crate::structure::Dir;
    for body in plan.bodies() {
        for st in body.stairs.iter().filter(|s| s.kind == StairKind::Spiral) {
            let newel = st.newel.expect("a spiral has a newel");
            let y0 = body.level_y(st.from + 1);
            let solid = |x: i32, y: i32, z: i32| b.solid((x, y, z));
            for (x, z) in newel.grow(1).cells() {
                if newel.contains(x, z) {
                    continue;
                }
                let pit = (y0 - 2..y0 + 2).all(|y| !solid(x, y, z));
                if !pit {
                    continue;
                }
                for d in Dir::ALL {
                    let (dx, dz) = d.step();
                    let (nx, nz) = (x + dx, z + dz);
                    // On a block (not a fence: nobody stands on a rail), two free above.
                    let floor = |y: i32| {
                        solid(nx, y, nz)
                            && !crate::version::families::is_connector(
                                b.get((nx, y, nz)).unwrap_or("air"),
                            )
                    };
                    let stands =
                        |f: i32| floor(f - 1) && !solid(nx, f, nz) && !solid(nx, f + 1, nz);
                    assert!(
                        !(stands(y0) || stands(y0 + 1)),
                        "{what}: the well at {:?} (level {}) is open beside {:?}",
                        (x, z),
                        st.from + 1,
                        (nx, nz)
                    );
                }
            }
        }
    }
}

/// Big round towers (and any that ask for `stairs="wall"`) climb by a spiral up the inside of
/// the outer wall: every flight along the wall, each going on round from the landing below
/// (or a cell or three past it), walkable, railed along its open side and round its hole,
/// nothing floating; `auto` keeps the newel for small towers.
#[test]
fn big_towers_climb_by_a_spiral_up_the_wall() {
    let src = "component m() { <map title=\"t\"><area>\
        <tower radius={5} floors={4} stairs=\"wall\"/>\
        <tower radius={6} floors={3}/>\
        <tower radius={4} floors={3}/>\
        <tower radius={5} stairs=\"wall\"><floor><room door=\"street\"/></floor>\
        <floor><storeroom/></floor><floor><bedroom/></floor><floor><study/></floor></tower>\
        </area></map> }";
    for seed in [0, 1, 2] {
        with_layout(src, seed, &FlatGround, |l| {
            let towers = shells(l);
            assert_eq!(towers.len(), 4);
            for (k, (p, plan)) in towers.iter().enumerate() {
                check_plan(plan);
                let want = if k == 2 {
                    StairKind::Spiral
                } else {
                    StairKind::Wall
                };
                assert!(
                    plan.stairs.iter().all(|s| s.kind == want),
                    "{}: {:?}",
                    p.path,
                    plan.stairs.iter().map(|s| s.kind).collect::<Vec<_>>()
                );
                if want != StairKind::Wall {
                    continue;
                }
                for st in &plan.stairs {
                    for &(x, z) in &st.steps {
                        // (Where the wall curves, a step meets it at a corner.)
                        assert!(
                            (-1..=1)
                                .any(|dx| (-1..=1).any(|dz| plan.is_outer_wall(x + dx, z + dz))),
                            "{}: a step at {:?} away from the wall",
                            p.path,
                            (x, z)
                        );
                    }
                }
                for w in plan.stairs.windows(2) {
                    let (a, b) = (w[0].landing, w[1].approach);
                    assert!(
                        (a.0 - b.0).abs() + (a.1 - b.1).abs() <= 4,
                        "{}: the flight up from level {} starts by the landing",
                        p.path,
                        w[1].from
                    );
                }
                let key = crate::rng::Rng::new(seed).fork_path(p.path.segments());
                let d = crate::structure::shell::draw(plan, &Default::default(), &|_, _| -1, &key);
                walk_stairs(plan, &d.blocks, &p.path.to_string());
                nothing_floats(&d.blocks, &|_, _| -1, &p.path.to_string());
                wall_stairs_are_railed(plan, &d.blocks, &p.path.to_string());
            }
        });
    }
}

/// Nobody walks off a wall spiral: beside every step and landing (on the room's side), either
/// something blocks the way at the walker's feet (a fence, a wall, the floor above) or there
/// is something to stand on at most a block down; and on the floor above, no cell of the hole
/// open two or more blocks down is beside a cell someone stands on.
fn wall_stairs_are_railed(plan: &Plan, b: &crate::structure::Blocks, what: &str) {
    use crate::structure::Dir;
    let stand_on = |x: i32, y: i32, z: i32| {
        b.solid((x, y, z))
            && !crate::version::families::is_connector(b.get((x, y, z)).unwrap_or("air"))
    };
    for body in plan.bodies() {
        for st in body.stairs.iter().filter(|s| s.kind == StairKind::Wall) {
            let y0 = body.level_y(st.from);
            let own: BTreeSet<(i32, i32)> = std::iter::once(st.approach)
                .chain(st.steps.iter().copied())
                .chain(std::iter::once(st.landing))
                .collect();
            for (&c, &(h, _)) in st.steps.iter().zip(&st.rises()) {
                let y = y0 + h;
                for d in Dir::ALL {
                    let (dx, dz) = d.step();
                    let q = (c.0 + dx, c.1 + dz);
                    if own.contains(&q) || !body.is_inside(q.0, q.1) {
                        continue;
                    }
                    let blocked = b.solid((q.0, y, q.1));
                    let low = stand_on(q.0, y - 1, q.1) || stand_on(q.0, y - 2, q.1);
                    assert!(
                        blocked || low,
                        "{what}: the step at {c:?} (level {}, {h} up) is open beside {q:?}",
                        st.from
                    );
                }
            }
            // Round the hole on the floor above.
            let y1 = body.level_y(st.from + 1);
            for c in st.holes(body.story) {
                let pit = (y1 - 2..y1 + 2).all(|y| !b.solid((c.0, y, c.1)));
                if !pit {
                    continue;
                }
                for d in Dir::ALL {
                    let (dx, dz) = d.step();
                    let (nx, nz) = (c.0 + dx, c.1 + dz);
                    let stands = |f: i32| {
                        stand_on(nx, f - 1, nz)
                            && !b.solid((nx, f, nz))
                            && !b.solid((nx, f + 1, nz))
                    };
                    assert!(
                        !(stands(y1) || stands(y1 + 1)),
                        "{what}: the hole at {c:?} (level {}) is open beside {:?}",
                        st.from + 1,
                        (nx, nz)
                    );
                }
            }
        }
    }
}

const V2: &str = "component m() { <map title=\"t\"><area>\
    <chapel/>\
    <farmhouse/>\
    <stilt_hut/>\
    <building size={9x7}><floor><room door=\"street\"/></floor>\
    <window_sill at=\"window\" odds={1.0}/><chimney at=\"ridge\"/><woodshed at=\"side_wall\"/></building>\
    <tavern/>\
    </area></map> }";

/// The plan of the first building made by component `name`.
fn plan_of<'a>(l: &'a Layout<'_>, name: &str) -> &'a Plan {
    shells(l)
        .into_iter()
        .find(|(p, _)| p.path.to_string().contains(name))
        .map(|(_, plan)| plan)
        .unwrap_or_else(|| panic!("no {name}"))
}

#[test]
fn wings_share_a_wall_and_a_door() {
    for seed in [0, 3] {
        with_layout(V2, seed, &FlatGround, |l| {
            let chapel = plan_of(l, "chapel");
            assert_eq!(chapel.wings.len(), 1, "the tower");
            let tower = &chapel.wings[0];
            // `stairs="none"`: real floors under its own roof, but no way up.
            check_rooms(tower);
            assert!(tower.stairs.is_empty(), "the tower isn't climbable");
            assert!(tower.floors.len() >= 3);
            // Centred on the nave's front wall exactly (its width made the wall's parity).
            assert_eq!(
                tower.body.x0 + tower.body.x1,
                chapel.body.x0 + chapel.body.x1,
                "the tower is centred"
            );
            // The tower stands in front, sharing the nave's front wall, and is the way in.
            assert!(tower.body.z0 < chapel.body.z0);
            let shared: Vec<_> = chapel.floors[0]
                .doors
                .iter()
                .filter(|d| !d.exterior)
                .filter(|d| tower.in_body(d.x, d.z))
                .collect();
            assert_eq!(shared.len(), 1, "one door through the shared wall");
            assert!(tower.floors[0].doors.contains(shared[0]));
            assert!(!chapel.floors[0].doors.iter().any(|d| d.exterior));
            assert!(tower.floors[0].doors.iter().any(|d| d.exterior));
            // The farmhouse's kitchen wing at the back.
            let farm = plan_of(l, "farmhouse");
            assert_eq!(farm.wings.len(), 1);
            assert!(farm.wings[0].body.z1 > farm.body.z1, "behind");
            assert_eq!(farm.wings[0].shared, Some(Dir::North));
        });
    }
}

#[test]
fn cellars_attics_and_stilts() {
    with_layout(V2, 1, &FlatGround, |l| {
        let farm = plan_of(l, "farmhouse");
        check_plan(farm);
        assert_eq!(farm.cellars, 1);
        assert!(farm.floor_y(0) < 0, "the cellar is below the ground floor");
        assert_eq!(farm.floor_y(1), 0);
        let attic = farm.attic.as_ref().expect("an attic");
        assert_eq!(attic.rooms.len(), 1);
        // Stairs from the cellar up, and from the ground floor into the attic.
        assert_eq!(farm.stairs.len(), 2);
        assert_eq!(farm.level_y(farm.stairs[1].from + 1), farm.wall_top() + 1);
        let hut = plan_of(l, "stilt_hut");
        assert_eq!(hut.foundation, crate::structure::plan::Foundation::Stilts);
        assert_eq!(hut.lift, 3);
    });
}

/// The woodshed (user play-test): flush against a side wall, open towards the building's
/// front (-z) and closed at the back, whichever side it is on, and no window on the ground
/// floor's wall behind it (it claims that stretch before the shell plans its windows).
#[test]
fn a_woodshed_is_flush_faces_the_front_and_claims_its_wall() {
    let src = "component m() { <map title=\"t\"><area>\
        <building size={9x7}><floor><room door=\"street\"/></floor><roof/>\
        <window_sill odds={1.0}/><woodshed/></building>\
        <building size={10x8}><floor><room door=\"street\"/></floor><roof/>\
        <window_sill odds={1.0}/><woodshed/></building>\
        </area></map> }";
    let mut sides = BTreeSet::new();
    for seed in 0..6 {
        with_layout(src, seed, &FlatGround, |l| {
            for (_, plan) in shells(l) {
                let shed = &plan.attached[1];
                let b = plan.body;
                let west = shed.blocks().any(|((x, _, _), _)| *x < b.x0);
                sides.insert(west);
                let next_to_wall = if west { b.x0 - 1 } else { b.x1 + 1 };
                let row: BTreeMap<i32, &str> = shed
                    .blocks()
                    .filter(|((x, y, _), _)| *x == next_to_wall && *y == 1)
                    .map(|((_, _, z), bl)| (*z, bl.as_str()))
                    .collect();
                assert!(row.len() >= 3, "flush against the wall: {row:?}");
                let (front, back) = (
                    row.first_key_value().unwrap(),
                    row.last_key_value().unwrap(),
                );
                assert_eq!(*front.1, "air", "open at the front end: {row:?}");
                assert_ne!(*back.1, "air", "closed at the back end: {row:?}");
                let wall_x = if west { b.x0 } else { b.x1 };
                assert!(
                    !plan.windows.iter().any(|w| w.floor == plan.cellars
                        && w.x == wall_x
                        && (*front.0..=*back.0).contains(&w.z)),
                    "no window behind the woodshed"
                );
            }
        });
    }
    assert_eq!(sides.len(), 2, "woodsheds on both sides were checked");
}

#[test]
fn attachments_stand_at_every_mark() {
    with_layout(V2, 2, &FlatGround, |l| {
        let (_, plan) = shells(l)
            .into_iter()
            .find(|(p, _)| p.path.to_string().ends_with("area/building/shell"))
            .expect("the plain building");
        // A sill under every window (odds 1), a chimney, a woodshed: one attachment each.
        assert_eq!(plan.attached.len(), 3);
        let sills = plan.attached[0]
            .blocks()
            .filter(|(_, b)| b.contains("half=top"))
            .count();
        assert!(!plan.windows.is_empty());
        assert_eq!(sills, plan.windows.len(), "one sill per window");
        for w in &plan.windows {
            let (dx, dz) = w.dir.step();
            let at = (w.x + dx, plan.floor_y(w.floor), w.z + dz);
            assert!(
                plan.attached
                    .iter()
                    .any(|a| a.blocks().any(|(p, _)| *p == at)),
                "a sill outside the window at {at:?}"
            );
        }
        let roof = crate::structure::shell::roof_heights(plan);
        let top = roof.values().max().copied().unwrap();
        assert!(
            plan.attached.iter().any(|a| a
                .blocks()
                .any(|((_, y, _), b)| *y > top && b.contains("cobble"))),
            "a chimney above the roof"
        );
        // The ridge chimney passes through the roof: drawn, its stone takes the ridge's
        // block and the stack runs on unbroken from inside the roof to over the ridge.
        let d = crate::structure::shell::draw(
            plan,
            &Default::default(),
            &|_, _| -1,
            &crate::rng::Rng::new(7),
        );
        let (cx, cz) = plan
            .attached
            .iter()
            .flat_map(|a| a.blocks())
            .find(|((_, y, _), b)| *y > top && b.contains("cobble"))
            .map(|((x, _, z), _)| (*x, *z))
            .unwrap();
        let h = roof[&(cx, cz)];
        for y in h..=h + 2 {
            assert!(
                d.blocks
                    .get((cx, y, cz))
                    .is_some_and(|b| b.contains("cobble")),
                "the stack at {:?}: {:?}",
                (cx, y, cz),
                d.blocks.get((cx, y, cz))
            );
        }
        assert!(
            plan.attached.iter().any(|a| !a.bx.footings.is_empty()),
            "a woodshed on footings"
        );
        // Everything inside the footprint.
        for a in &plan.attached {
            for ((x, _, z), _) in a.blocks() {
                assert!((0..plan.size.0).contains(x) && (0..plan.size.1).contains(z));
            }
        }
        // The tavern's chimney at a gable end: outside the walls, against a gable end (the
        // ridge runs towards it), from the ground floor up past the ridge, on footings.
        let tavern = plan_of(l, "tavern");
        let top = crate::structure::shell::roof_heights(tavern)
            .values()
            .max()
            .copied()
            .unwrap();
        let b = tavern.body;
        let stack = tavern
            .attached
            .iter()
            .find(|a| a.blocks().any(|((_, y, _), _)| *y > top))
            .expect("a chimney over the ridge");
        assert!(
            !stack.bx.footings.is_empty(),
            "the stack stands on the ground"
        );
        assert!(stack.blocks().any(|((_, y, _), _)| *y == 0));
        for ((x, _, z), _) in stack.blocks() {
            assert!(!tavern.in_body(*x, *z), "the stack is outside the walls");
            if tavern.ridge_x() {
                assert!(*x < b.x0 || *x > b.x1, "against a gable end");
            } else {
                assert!(*z < b.z0 || *z > b.z1, "against a gable end");
            }
        }
    });
}

#[test]
fn a_balcony_gets_a_door_onto_it() {
    let src = "component m() { <map title=\"t\"><area>\
        <building size={9x7}><floor><room door=\"street\"/></floor>\
        <floor><room/><balcony at=\"door\" width={3}/></floor></building>\
        </area></map> }";
    with_layout(src, 1, &FlatGround, |l| {
        let (p, plan) = shells(l).into_iter().next().expect("the building");
        let up = plan.cellars + 1;
        let doors: Vec<_> = plan.floors[up]
            .doors
            .iter()
            .filter(|d| d.exterior)
            .collect();
        assert_eq!(doors.len(), 1, "one door onto the balcony");
        let d = doors[0];
        assert_eq!(d.dir, Dir::North, "at the front");
        // The balcony's floor in front of the door, level with the floor inside.
        let (dx, dz) = d.dir.step();
        let at = (d.x + dx, plan.floor_y(up) - 1, d.z + dz);
        assert!(
            plan.attached
                .iter()
                .any(|a| a.blocks().any(|(q, _)| *q == at)),
            "a balcony floor at {at:?}"
        );
        let style = crate::structure::style_of(p.inst, &|v| v.clone());
        let key = crate::rng::Rng::new(1).fork_path(p.path.segments());
        let drawn = crate::structure::shell::draw(plan, &style, &|_, _| -1, &key);
        assert!(drawn.blocks.solid(at));
        // The doorway onto it is open: no rail across it.
        assert!(!drawn.blocks.solid((at.0, at.1 + 1, at.2)));
        nothing_floats(&drawn.blocks, &|_, _| -1, "balcony");
    });
}

#[test]
fn a_counter_keeps_its_keeper_behind_it() {
    let src = "component m() { <map title=\"t\"><area>\
        <building size={9x7}><floor><room door=\"street\">\
        <counter at=\"wall\"><villager name=\"Keeper\" ai={false}/></counter>\
        </room></floor></building></area></map> }";
    for seed in [0, 1, 2] {
        with_layout(src, seed, &FlatGround, |l| {
            let counter = l
                .root
                .walk()
                .into_iter()
                .find(|p| p.path.to_string().ends_with("counter"))
                .expect("the counter");
            let keeper = counter
                .walk()
                .into_iter()
                .find(|p| p.thing == Thing::Entity)
                .expect("its keeper");
            let built = counter
                .walk()
                .into_iter()
                .find(|p| p.thing == Thing::Built)
                .expect("its build");
            // Behind is +z turned with the counter: the keeper is on the far side from its
            // front, never level with it.
            let back = crate::world::Turn::quarters(built.turn.n()).dir("south");
            let (kx, kz, bx, bz) = (keeper.min.x, keeper.min.z, built.min.x, built.min.z);
            let ok = match back {
                "south" => kz > bz,
                "north" => kz < bz,
                "east" => kx > bx,
                _ => kx < bx,
            };
            assert!(ok, "the keeper stands behind the counter ({back})");
        });
    }
}

#[test]
fn corner_towers_and_wings_into_a_room() {
    let src = "component m() { <map title=\"t\"><area>\
        <building size={13x9}>\
        <floor><kitchen/><room door=\"street\" weight={2}/><storeroom/></floor>\
        <wing corner=\"front_left\" size={6x6} story={5}>\
        <floor><room door=\"street\"/></floor><floor><room/></floor><roof kind=\"cone\"/></wing>\
        <wing to=\"kitchen\" size={6x7}><floor><room/></floor></wing>\
        </building></area></map> }";
    for seed in [0, 4] {
        with_layout(src, seed, &FlatGround, |l| {
            let (_, plan) = shells(l).into_iter().next().expect("the building");
            assert_eq!(plan.wings.len(), 2);
            let (tower, side) = (&plan.wings[0], &plan.wings[1]);
            // The corner tower shares the left wall and projects past the front.
            assert_eq!(tower.body.x1, plan.body.x0);
            assert!(tower.body.z0 < plan.body.z0 && tower.body.z1 > plan.body.z0);
            assert_eq!(tower.shared, Some(Dir::East));
            check_plan(tower);
            // The side wing opens into the kitchen (the floor's first room, as written).
            let kitchen = plan.floors[0].rooms[0];
            let door = plan.floors[0]
                .doors
                .iter()
                .find(|d| !d.exterior && side.in_body(d.x, d.z))
                .expect("a door into the side wing");
            let (dx, dz) = door.dir.step();
            assert!(
                kitchen.contains(door.x - dx, door.z - dz),
                "into the kitchen"
            );
        });
    }
}

/// `<floor jetty>` (user, 2026-12-01): a free-standing building oversails every outside wall
/// by a block from the jettied floor up, with brackets under the corners of the walls below;
/// one with a wing jetties every side but the wing's.
#[test]
fn a_jetty_oversails_every_free_wall_with_brackets() {
    let src = "component m() { <map title=\"t\"><area>\
        <building size={10x8} walls=\"timber\" ref=\"free\">\
        <floor><room door=\"street\"/></floor><floor jetty><room/></floor><roof/></building>\
        <building size={10x8} ref=\"winged\">\
        <floor><room door=\"street\"/></floor><floor jetty><room/></floor><roof/>\
        <wing side=\"right\" size={6x6}><floor><room/></floor></wing></building>\
        </area></map> }";
    for seed in [0, 5] {
        let checked = check_with_std(&format!("{STD}{src}"));
        let mut exp = crate::expand::expand_map(&checked, seed);
        let root = exp.root.expect("a map");
        let initial = Initial::new(&root);
        let builds = crate::build::run(&checked, &mut exp.builder, &root, &initial);
        let mut attach = crate::build::attachment_builder(&checked, exp.builder, &initial);
        let l = layout_with(&root, &builds, &initial, &FlatGround, seed, &mut attach).unwrap();
        let found = shells(&l);
        assert_eq!(found.len(), 2);
        for (p, plan) in found {
            let path = p.path.to_string();
            let j = plan.jetty_from().expect("a jettied floor");
            assert_eq!(j, plan.cellars + 1);
            let mut sides = plan.jetty_sides().to_vec();
            sides.sort();
            let want: Vec<Dir> = if path.contains("/free/") {
                Dir::ALL.to_vec()
            } else {
                vec![Dir::North, Dir::South, Dir::West]
            };
            let mut want = want;
            want.sort();
            assert_eq!(sides, want, "{path}");
            let style = crate::structure::style_of(p.inst, &|v| initial.value(v));
            let key = crate::rng::Rng::new(seed).fork_path(p.path.segments());
            let d = crate::structure::shell::draw(plan, &style, &|_, _| -1, &key);
            let b = &d.blocks;
            let body = plan.body;
            let jr = plan.jettied();
            let solid = |x: i32, y: i32, z: i32| b.get((x, y, z)).is_some_and(|bl| bl != "air");
            let y_low = plan.floor_y(plan.cellars) + 1;
            let y_up = plan.floor_y(j) + 1;
            let ylo = plan.floor_y(j) - 1;
            for &side in &sides {
                let (ox, oz) = side.step();
                // Every cell of the jettied wall stands a block out from the wall below, with
                // nothing beyond it.
                let (lo, hi, at, body_edge) = match side {
                    Dir::North => (jr.x0, jr.x1, jr.z0, body.z0),
                    Dir::South => (jr.x0, jr.x1, jr.z1, body.z1),
                    Dir::West => (jr.z0, jr.z1, jr.x0, body.x0),
                    Dir::East => (jr.z0, jr.z1, jr.x1, body.x1),
                };
                assert_eq!(at, body_edge + ox + oz, "{path} {side:?}");
                let cell = |t: i32, out: i32| match side {
                    Dir::North | Dir::South => (t, at + out),
                    _ => (at + out, t),
                };
                for t in lo..=hi {
                    let (x, z) = cell(t, 0);
                    assert!(
                        solid(x, y_up, z),
                        "{path} {side:?}: no wall at ({x}, {y_up}, {z})"
                    );
                    let (x, z) = cell(t, ox + oz);
                    assert!(
                        !solid(x, y_up, z),
                        "{path} {side:?}: something beyond the wall at ({x}, {y_up}, {z})"
                    );
                }
                // Below the jetty the wall is the body's: under the jettied wall is open.
                let (x, z) = cell((lo + hi) / 2, 0);
                assert!(
                    !solid(x, y_low, z),
                    "{path} {side:?}: the ground floor oversails too"
                );
                // Brackets under both corners of the wall below, facing it.
                let corners = match side {
                    Dir::North => [(body.x0, body.z0), (body.x1, body.z0)],
                    Dir::South => [(body.x0, body.z1), (body.x1, body.z1)],
                    Dir::West => [(body.x0, body.z0), (body.x0, body.z1)],
                    Dir::East => [(body.x1, body.z0), (body.x1, body.z1)],
                };
                let facing = format!("facing={}", side.opposite().name());
                for (cx, cz) in corners {
                    let at = (cx + ox, ylo - 1, cz + oz);
                    let bl = b.get(at).unwrap_or("nothing");
                    assert!(
                        bl.contains("stairs") && bl.contains(&facing) && bl.contains("half=top"),
                        "{path} {side:?}: no bracket at {at:?}: {bl}"
                    );
                }
            }
            // The eaves cover the jettied outline.
            let eaves = plan.eaves();
            assert!(
                eaves.x0 <= jr.x0 && eaves.z0 <= jr.z0 && eaves.x1 >= jr.x1 && eaves.z1 >= jr.z1,
                "{path}: eaves {eaves:?}, jetty {jr:?}"
            );
        }
        walk_all(&l, &initial, seed);
    }
}

/// A house of a fixed size (it can't grow when its furniture doesn't fit) splits its two
/// upper bedrooms so each is wide enough for its bed, whatever the seed: the weight split's
/// jitter once left one 2 blocks wide, too narrow for a bed with its nightstand
/// (`tests/maps/jetty_probe.rml`, seed 1: its houses, at the same tree paths, are copied
/// here). The split itself is tested in `building::split_tests`.
#[test]
fn fixed_size_houses_fit_their_bedrooms_on_every_seed() {
    let src = "component jetty_probe() { <map title=\"Jetty probe\"><area length={60}>\
        <house jetty={true} chimney={false} roof=\"gable\" size={10x8}/>\
        <house jetty={true} chimney={true} roof=\"hip\" size={10x8}/>\
        </area></map> }";
    for seed in 0..8 {
        // Fails on any room's misfit.
        with_layout(src, seed, &FlatGround, |l| {
            let found = shells(l);
            assert_eq!(found.len(), 2);
            for (_, plan) in found {
                assert_eq!(plan.floors[plan.cellars + 1].rooms.len(), 2);
            }
        });
    }
}

/// An attachment's error raised in a building's failed layout attempt is still reported when
/// the kept attempt raises it again (the retry drops the failed attempt's diagnostics, and
/// must forget that they were given).
#[test]
fn an_attachment_error_in_a_retried_building_is_reported() {
    let kit = "<barrel/>".repeat(30);
    let src = format!(
        "component bad(n: int = 0) -> Prop {{ fn build(box: Box, shell: Shell) {{ \
         for d in shell.marks(\"door\") {{ box.at(d).set(0, n, 0, \"stone\"); }} }} }}\n\
         component m() {{ <map title=\"t\"><area>\
         <building size={{6x6}}><bad n={{count}}/><floor><room door=\"street\">{kit}</room></floor><roof/></building>\
         </area></map> state count: int = 2; }}"
    );
    // The checker already says so (user, 2026-12-07); the layout must still report it once
    // for what the checker can't see, which this test is about.
    let main = format!("{STD}{src}");
    let mut read = |p: &std::path::Path| {
        if p == std::path::Path::new("main.rml") {
            Ok(main.clone())
        } else {
            std::fs::read_to_string(p)
        }
    };
    let checked = crate::check::check(crate::syntax::load_with(
        std::path::Path::new("main.rml"),
        &mut read,
    ));
    for d in checked.program.diagnostics.iter().filter(|d| d.is_error()) {
        assert!(d.message.contains("`build` reads `n`"), "{d:?}");
    }
    let mut exp = crate::expand::expand_map(&checked, 0);
    let root = exp.root.expect("a map");
    let initial = Initial::new(&root);
    let builds = crate::build::run(&checked, &mut exp.builder, &root, &initial);
    let mut attach = crate::build::attachment_builder(&checked, exp.builder, &initial);
    let l = layout_with(&root, &builds, &initial, &FlatGround, 0, &mut attach).unwrap();
    let errors: Vec<&str> = l
        .diagnostics
        .iter()
        .filter(|d| d.is_error())
        .map(|d| d.message.as_str())
        .collect();
    // The room is too full for its fixed size: the first attempt (flights of stairs) fails
    // after the attachments ran, the second (ladders) is kept, with the same complaint.
    assert!(
        errors.iter().any(|e| e.contains("don't fit in this room")),
        "{errors:?}"
    );
    let bad: Vec<&&str> = errors
        .iter()
        .filter(|e| e.contains("`build` reads `n`"))
        .collect();
    assert_eq!(bad.len(), 1, "{errors:?}");
}

/// The build stage leaves attachments to layout (no run without the shell), and one outside a
/// building (or in a room of one) is left out with a warning saying where it goes.
#[test]
fn attachments_run_only_in_their_building() {
    let src = "component m() { <map title=\"t\"><area>\
        <window_sill/>\
        <building><door_hood/><floor><room door=\"street\"><chimney/></room></floor><roof/></building>\
        </area></map> }";
    let checked = check_with_std(&format!("{STD}{src}"));
    let mut exp = crate::expand::expand_map(&checked, 0);
    let root = exp.root.expect("a map");
    let initial = Initial::new(&root);
    let builds = crate::build::run(&checked, &mut exp.builder, &root, &initial);
    assert!(builds.boxes.is_empty(), "{:?}", builds.boxes.keys());
    with_layout(src, 0, &FlatGround, |l| {
        let warned: Vec<&str> = l
            .diagnostics
            .iter()
            .filter(|d| d.message.contains("isn't in a `<building>`"))
            .map(|d| d.message.as_str())
            .collect();
        assert_eq!(warned.len(), 2, "{:?}", l.diagnostics);
        assert!(warned[0].starts_with("`<window_sill>` is an attachment"));
        assert!(warned[1].starts_with("`<chimney>` is an attachment"));
        // The one in the building is built: its door gets a hood.
        let (_, plan) = shells(l)[0];
        assert!(!plan.attached.is_empty());
    });
}

/// Lays out `src` (with the standard library) on flat ground with its attachments built: the
/// layout's diagnostics and the attachments' variants (by path).
fn attach_layout(src: &str) -> (Vec<Diagnostic>, BTreeMap<Path, crate::build::Variants>) {
    let checked = check_with_std(&format!("{STD}{src}"));
    let mut exp = crate::expand::expand_map(&checked, 0);
    let root = exp.root.expect("a map");
    let initial = Initial::new(&root);
    let builds = crate::build::run(&checked, &mut exp.builder, &root, &initial);
    assert_eq!(builds.errors(), 0, "{:?}", builds.diagnostics);
    let mut attach = crate::build::attachment_builder(&checked, exp.builder, &initial);
    let l = layout_with(&root, &builds, &initial, &FlatGround, 0, &mut attach).unwrap();
    let diags = l.diagnostics.clone();
    drop(l);
    (diags, attach.variants().clone())
}

fn error_messages(diags: &[Diagnostic]) -> Vec<&str> {
    diags
        .iter()
        .filter(|d| d.is_error())
        .map(|d| d.message.as_str())
        .collect()
}

/// A building whose one attachment is `att` (its component given in `comp`), with `state`.
fn one_attachment(comp: &str, att: &str, state: &str) -> String {
    format!(
        "{comp}\ncomponent m() {{ <map title=\"t\"><area>\
         <building>{att}<floor><room door=\"street\"/></floor><roof/></building>\
         </area></map> {state} }}"
    )
}

/// An attachment that reads runtime true/false state runs in every look: its variants are kept
/// by its path and become its looks in the plan (no error: realize draws them).
#[test]
fn a_reactive_attachment_is_measured_in_every_look() {
    let (diags, variants) = attach_layout(&one_attachment(
        "component lamp_post(lit: bool = false) -> Prop { fn build(box: Box, shell: Shell) { \
         let b = box.at(shell.mark(\"door\")); \
         b.set(1, 0, 0, if lit { \"glowstone\" } else { \"stone\" }); } }",
        "<lamp_post lit={burning}/>",
        "state burning: bool = false;",
    ));
    let errors = error_messages(&diags);
    assert!(errors.is_empty(), "{errors:?}");
    assert_eq!(variants.len(), 1, "{variants:?}");
    let (path, v) = variants.iter().next().unwrap();
    assert!(path.to_string().ends_with("/lamp_post"), "{path}");
    assert_eq!(v.boxes.len(), 2);
    assert_eq!(v.initial, 0);
    let block = |k: usize| -> Vec<&str> {
        v.boxes[k]
            .blocks
            .values()
            .map(|b| b.block.as_str())
            .collect()
    };
    assert_eq!(block(0), ["stone"]);
    assert_eq!(block(1), ["glowstone"]);
}

/// Claims that differ between an attachment's looks are an error (the windows are planned
/// once).
#[test]
fn an_attachments_claims_must_not_depend_on_the_state() {
    let (diags, _) = attach_layout(&one_attachment(
        "component awning(wide: bool = false) -> Prop { fn build(box: Box, shell: Shell) { \
         let d = shell.mark(\"door\"); \
         if wide { shell.claim(d, -2, 2); } else { shell.claim(d, 0, 0); } } }",
        "<awning wide={open}/>",
        "state open: bool = false;",
    ));
    let errors = error_messages(&diags);
    assert!(
        errors
            .iter()
            .any(|e| e.contains("`<awning>` claims different stretches of wall")),
        "{errors:?}"
    );
}

/// The draw check runs for attachments as for builds: a draw only in one look is an error.
#[test]
fn an_attachment_that_draws_differently_in_a_look_fails_the_draw_check() {
    let (diags, _) = attach_layout(&one_attachment(
        "component lamp_post(lit: bool = false) -> Prop { fn build(box: Box, shell: Shell) { \
         let b = box.at(shell.mark(\"door\")); \
         if lit && chance(0.5) { b.set(1, 0, 0, \"glowstone\"); } } }",
        "<lamp_post lit={burning}/>",
        "state burning: bool = false;",
    ));
    let errors = error_messages(&diags);
    assert!(
        errors
            .iter()
            .any(|e| e.contains("draws differ between looks of this reactive build")),
        "{errors:?}"
    );
}

/// A runtime number an attachment keeps up to date itself (a `when <value> changes` block that
/// writes its box) is read at its initial value, as in a build: no "`build` reads" error.
#[test]
fn an_attachment_reads_a_kept_value_at_its_initial_value() {
    let comp = "component sign_post(n: int = 0) -> Prop { \
         fn build(box: Box, shell: Shell) { \
         let b = box.at(shell.mark(\"door\")); \
         for i in 0..n { b.set(1, i, 0, \"oak_fence\"); } } \
         when n changes { box.set(0, 0, 0, \"stone\"); } }";
    let src = one_attachment(comp, "<sign_post n={count}/>", "state count: int = 2;");
    let checked = check_with_std(&format!("{STD}{src}"));
    let mut exp = crate::expand::expand_map(&checked, 0);
    let root = exp.root.expect("a map");
    let initial = Initial::new(&root);
    let builds = crate::build::run(&checked, &mut exp.builder, &root, &initial);
    let mut attach = crate::build::attachment_builder(&checked, exp.builder, &initial);
    let l = layout_with(&root, &builds, &initial, &FlatGround, 0, &mut attach).unwrap();
    let errors = error_messages(&l.diagnostics);
    assert!(errors.is_empty(), "{errors:?}");
    // Two fence posts: `n` at its initial value.
    let (_, plan) = shells(&l)[0];
    let fences = plan
        .attached
        .iter()
        .flat_map(|a| a.blocks())
        .filter(|(_, b)| b.starts_with("oak_fence"))
        .count();
    assert_eq!(fences, 2);
}

/// An attachment that only carries runtime state (an inherited property it doesn't use) looks
/// the same in every state: no error.
#[test]
fn an_attachment_carrying_unused_state_is_fine() {
    let src = "inherit property murk: real = 0.0;\n\
         component lamp_post() -> Prop { fn build(box: Box, shell: Shell) { \
         box.at(shell.mark(\"door\")).set(1, 0, 0, \"stone\"); } }\n\
         component m() { <map title=\"t\"><area murk={if burning { 1.0 } else { 0.0 }}>\
         <building><lamp_post/><floor><room door=\"street\"/></floor><roof/></building>\
         </area></map> state burning: bool = false; }";
    let (diags, variants) = attach_layout(src);
    let errors = error_messages(&diags);
    assert!(errors.is_empty(), "{errors:?}");
    // It was measured in both states all the same.
    assert_eq!(variants.values().map(|v| v.boxes.len()).sum::<usize>(), 2);
}

/// An attachment's whole output reaches the world (attachments step 4): its marks (in the
/// report, at the block it marked), its `Drawn` record (its top block), its `box.pave` on the
/// ground's own top block, and markup placed `at=` its mark warns (placed as if without).
#[test]
fn an_attachments_marks_paves_and_drawn_record_reach_the_world() {
    let comp = "component porch() -> Prop { fn build(box: Box, shell: Shell) { \
         let b = box.at(shell.mark(\"door\")); \
         b.set(2, 0, 0, \"oak_fence\"); b.set(2, 1, 0, \"lantern\"); \
         b.pave(2, 0, \"gravel\"); b.mark(\"post\", 2, 0, 0); } }";
    let src = format!(
        "{comp}\ncomponent m() {{ <map title=\"t\"><area>\
         <building><porch/><floor><room door=\"street\"/></floor><roof/></building>\
         <chest at=\"post\"/></area></map> }}"
    );
    let checked = check_with_std(&format!("{STD}{src}"));
    let c = crate::compile::compile_with(&checked, 1, &FlatGround).expect("builds");
    let w = &c.world;
    let at = |p: BlockPos| w.block_state(w.get_block(p)).to_string();
    let (_, post) = c
        .report
        .marks
        .iter()
        .find(|(n, _)| n.ends_with("/porch:post"))
        .unwrap_or_else(|| panic!("the porch's mark: {:?}", c.report.marks));
    assert!(
        at(*post).starts_with("minecraft:oak_fence"),
        "the mark is the fence"
    );
    let lantern = post.offset(0, 1, 0);
    assert!(at(lantern).starts_with("minecraft:lantern"));
    let drawn = c
        .report
        .drawn
        .iter()
        .find(|d| d.path.to_string().ends_with("/porch"))
        .expect("a Drawn record for the porch");
    assert_eq!(drawn.kind, crate::realize::DrawnKind::Built);
    assert_eq!(drawn.pos, lantern, "its top block");
    assert!(drawn.id.ends_with("lantern"));
    // The pave replaces the ground's top block under the fence (flat ground: y 64).
    let surface = crate::layout::ground::FLAT_SURFACE_Y;
    assert_eq!(
        at(BlockPos::new(post.x, surface, post.z)),
        "minecraft:gravel"
    );
    let warned: Vec<&str> = c
        .diagnostics
        .iter()
        .filter(|d| !d.is_error())
        .map(|d| d.message.as_str())
        .collect();
    assert!(
        warned
            .iter()
            .any(|m| m.contains("names a mark of the attachment")),
        "{warned:?}"
    );
}

/// A block an attachment's build places that isn't a real block is an error at the call that
/// placed it, not at the building.
#[test]
fn an_attachments_bad_block_is_reported_where_it_was_placed() {
    let comp = "component porch() -> Prop { fn build(box: Box, shell: Shell) { \
         let b = box.at(shell.mark(\"door\")); \
         b.set(2, 0, 0, \"oak_fence\"); b.set(2, 1, 0, \"lantern[hanging=true\"); } }";
    let src = format!(
        "{comp}\ncomponent m() {{ <map title=\"t\"><area>\
         <building><porch/><floor><room door=\"street\"/></floor><roof/></building>\
         </area></map> }}"
    );
    let checked = check_with_std(&format!("{STD}{src}"));
    let Err(diags) = crate::compile::compile_with(&checked, 1, &FlatGround) else {
        panic!("a bad block state is an error");
    };
    let errors: Vec<&Diagnostic> = diags.iter().filter(|d| d.is_error()).collect();
    assert_eq!(errors.len(), 1, "{errors:?}");
    let sp = errors[0].span.expect("a span");
    let text = &checked.program.sources.get(sp.file).text[sp.start as usize..sp.end as usize];
    assert!(text.contains("lantern[hanging=true"), "{text:?}");
}
