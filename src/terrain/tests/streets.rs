//! Villages' streets and lanes (docs/STRUCTURES.md, "`village`: villages"; docs/LAYOUT.md, "Road styles"),
//! from the layout to the finished blocks: their beds are kept free, every door can be walked to, they are
//! level across and climb like roads. Positions come from the layout and the terrain under test.

use std::collections::{BTreeMap, BTreeSet};

use super::features::SEA_LEVEL;
use super::player::Player;
use super::*;
use crate::roads::RoadKind;
use crate::structure::paving::{self, Paving};
use crate::world::Frame;

/// A village beside the road and one on a hill, with `set` on both.
fn source(set: &str) -> String {
    format!(
        r#"
import "std/buildings.rml";
import "std/places.rml";
import "std/roads.rml";
import "std/landforms.rml";
component homes() {{
    <group>
        <square size={{11x11}}><well at="center"/></square>
        <tavern name="T"/><smithy/><house/>
        {{% for i in 0..5 %}}<cottage/>{{% endfor %}}
        <stall/><hay_block/><tree/>
        <gate at="road_exit"/>
    </group>
}}
component tmap() {{
    <map title="T">
        <area biome="plains"><village side="left" walls="palisade" {set}><homes/></village></area>
        <area biome="plains"><hill rise={{7}} side="right"><village walls="fence" {set}><homes/></village></hill></area>
    </map>
}}
"#
    )
}

/// What each test goes through: widths, borders, things along the street and the lanes.
const SETS: [&str; 5] = [
    "",
    "road.width={1}",
    "road.width={5} road.border=\"bricks\" road.thing={<lamppost/>} road.every={9}",
    "road.width={7} road.lanes={5} road.border=\"bricks\"",
    "road={<road lanes={3} border=\"stone_bricks\" lane_border=\"mossy_cobblestone\">\
     <along every={12}><lamppost/></along><along every={9} side=\"left\" lanes><bench/></along></road>}",
];

/// What stands in a village: its path, its corners, whether it is a building.
type Standing = (String, (i32, i32), (i32, i32), bool);

/// A village of a laid-out map.
struct Village {
    paving: std::rc::Rc<Paving>,
    frame: Frame,
    /// The footprints of what stands in it: path, corners, whether it is a building.
    things: Vec<Standing>,
}

/// The villages of a map, as laid out.
fn villages(src: &str, seed: u64) -> Vec<Village> {
    let checked = check_str(src);
    assert_eq!(
        checked.errors(),
        0,
        "{}",
        checked.program.render_diagnostics()
    );
    let mut exp = crate::expand::expand_map(&checked, seed);
    let root = exp.root.take().expect("a map");
    let initial = Initial::new(&root);
    let builds = crate::build::run(&checked, &mut exp.builder, &root, &initial);
    let mut attach = crate::build::attachment_builder(&checked, exp.builder, &initial);
    let l = crate::layout::layout_with(&root, &builds, &initial, &FlatGround, seed, &mut attach)
        .expect("a map");
    assert_eq!(l.errors(), 0, "seed {seed}: {:?}", l.diagnostics);
    let mut out = Vec::new();
    for p in l.root.walk() {
        let Thing::Paving(pv) = &p.thing else {
            continue;
        };
        if !pv.is_village() {
            continue;
        }
        let village = l.root.find(&p.inst.path).expect("the village");
        // (The pieces it packed: each is one footprint.)
        let things = units(village, &Default::default())
            .into_iter()
            .map(|u| {
                let m = u.max();
                let lo = (u.min.x, u.min.z);
                (u.path.to_string(), lo, (m.x, m.z), has_shell(u, &|_| true))
            })
            .collect();
        out.push(Village {
            paving: pv.clone(),
            frame: Frame::new(p.min, p.turn, pv.size),
            things,
        });
    }
    out
}

/// How far a column is from a footprint (0: in it).
fn away(c: (i32, i32), lo: (i32, i32), hi: (i32, i32)) -> i32 {
    let dx = (lo.0 - c.0).max(c.0 - hi.0).max(0);
    let dz = (lo.1 - c.1).max(c.1 - hi.1).max(0);
    dx.max(dz)
}

/// No building, prop or fence stands on a street's or a lane's bed or right beside it: not only its paving,
/// but its border and the room for what stands along it are kept free, and a block more.
#[test]
fn beds_are_kept_clear() {
    for (i, set) in SETS.iter().enumerate() {
        for seed in 0..5 {
            let what = format!("{set:?}, seed {seed}");
            let all = villages(&source(set), seed + 10 * i as u64);
            assert_eq!(all.len(), 2, "{what}");
            for v in all {
                // In front of the doors, and the last step to each building.
                let doors: BTreeSet<(i32, i32)> = v
                    .paving
                    .lines
                    .iter()
                    .flat_map(|l| l.points.iter().rev().take(l.at_door + 1))
                    .map(|c| v.frame.column(c.0, c.1))
                    .collect();
                let street = &v.paving.lines[0];
                assert_eq!(street.kind, RoadKind::Street, "{what}");
                let beds = &v.paving.bed;
                assert!(v.paving.streets.len() > 40, "{what}");
                for (path, lo, hi, _) in &v.things {
                    // (The square is where they lead, and the gate stands on the street.)
                    if path.contains("/square") || path.contains("/gate") {
                        continue;
                    }
                    for c in beds {
                        let c = v.frame.column(c.0, c.1);
                        assert!(
                            away(c, *lo, *hi) >= 2 || doors.contains(&c),
                            "{what}: {path} stands at the bed at {c:?}"
                        );
                    }
                }
                for l in &v.paving.lines {
                    // Every bed is as wide as its design asks, up to the house's own door path.
                    for (&(x, z), w) in l.points.iter().zip(&l.width) {
                        for (dx, dz) in [(w.bed, 0), (-w.bed, 0), (0, w.bed), (0, -w.bed)] {
                            let c = (x + dx, z + dz);
                            let at = v.frame.column(c.0, c.1);
                            let square = v.things.iter().any(|(p, lo, hi, _)| {
                                p.contains("/square") && away(at, *lo, *hi) == 0
                            });
                            let inside = (0..v.paving.size.0).contains(&c.0)
                                && (0..v.paving.size.1).contains(&c.1);
                            assert!(
                                beds.contains(&c) || doors.contains(&at) || square || !inside,
                                "{what}: {c:?} isn't kept for the road"
                            );
                        }
                    }
                }
                // The enclosure stands off it, but for the way out.
                let gate = v.paving.ring.iter().filter(|c| beds.contains(c)).count();
                assert!(gate <= 2 * 13, "{what}: {gate} of the fence on the beds");
            }
        }
    }
}

/// The street is one line from the edge to the square and every building has a lane to its door, which
/// leaves the street, the square or another lane: one network. (The ways out of the square and round its
/// rings end where the last lane leaves them.)
#[test]
fn every_building_has_a_lane_in_one_network() {
    for (i, set) in SETS.iter().enumerate() {
        for seed in 20..24 {
            for v in villages(&source(set), seed + 10 * i as u64) {
                let what = format!("{set:?}, seed {seed}");
                let buildings = v.things.iter().filter(|t| t.3).count();
                let lanes = v.paving.lines.iter().skip(1).filter(|l| l.at_door > 0);
                assert_eq!(lanes.count(), buildings, "{what}");
                let paved = paving::paved(&v.paving.lines);
                let (lo, hi) = v
                    .things
                    .iter()
                    .find(|t| t.0.contains("/square"))
                    .map(|t| (t.1, t.2))
                    .expect("a square");
                for (l, s) in v.paving.lines.iter().enumerate() {
                    for w in s.points.windows(2) {
                        let d = (w[0].0 - w[1].0).abs() + (w[0].1 - w[1].1).abs();
                        assert_eq!(d, 1, "{what}: a gap in a line at {:?}", w[0]);
                    }
                    if l == 0 {
                        continue;
                    }
                    let (x, z) = s.points[0];
                    let at = v.frame.column(x, z);
                    let joins = [(1, 0), (-1, 0), (0, 1), (0, -1)]
                        .iter()
                        .any(|(dx, dz)| paved.get(&(x + dx, z + dz)).is_some_and(|p| p.0 < l));
                    assert!(
                        joins || away(at, lo, hi) == 1,
                        "{what}: lane {l} sets out from nowhere at {at:?}"
                    );
                    if s.at_door == 0 {
                        // A way out of the square or round a ring: another lane leaves its end.
                        let end = *s.points.last().unwrap();
                        let w = s.width.last().unwrap().bed + 1;
                        let used = v.paving.lines.iter().enumerate().any(|(j, o)| {
                            j > l
                                && (o.points[0].0 - end.0)
                                    .abs()
                                    .max((o.points[0].1 - end.1).abs())
                                    <= w
                        });
                        assert!(used, "{what}: way {l} leads nowhere");
                    }
                }
            }
        }
    }
}

/// A big village (thirty buildings, `tests/maps/big_village.rml` is one to look at) grows round its square in
/// rings: about as wide as deep, with houses on every side of the square, near and far, and lanes that branch.
#[test]
fn a_big_village_grows_in_rings() {
    let src = r#"
import "std/buildings.rml";
import "std/places.rml";
component tmap() {
    <map title="T"><area biome="plains"><village side="left">
        <square size={17x15}/>
        <tavern/><smithy/><farmhouse/><farmhouse/>
        {% for i in 0..6 %}<house/>{% endfor %}
        {% for i in 0..18 %}<cottage/>{% endfor %}
        <gate at="road_exit"/>
    </village></area></map>
}
"#;
    for seed in 0..2 {
        let v = &villages(src, seed)[0];
        let (w, d) = v.paving.size;
        assert!(
            w * 4 <= d * 5 && d * 4 <= w * 5,
            "seed {seed}: {w} x {d}, not round"
        );
        let (lo, hi) = v
            .things
            .iter()
            .find(|t| t.0.contains("/square"))
            .map(|t| (t.1, t.2))
            .expect("a square");
        let centre = |t: &Standing| ((t.1.0 + t.2.0) / 2, (t.1.1 + t.2.1) / 2);
        let buildings: Vec<_> = v.things.iter().filter(|t| t.3).collect();
        assert_eq!(buildings.len(), 28, "seed {seed}");
        // Every side of the square, and near it as well as far out.
        let sides = [
            buildings.iter().filter(|t| centre(t).0 < lo.0).count(),
            buildings.iter().filter(|t| centre(t).0 > hi.0).count(),
            buildings.iter().filter(|t| centre(t).1 < lo.1).count(),
            buildings.iter().filter(|t| centre(t).1 > hi.1).count(),
        ];
        assert!(sides.iter().all(|n| *n >= 5), "seed {seed}: {sides:?}");
        // (Blocks between a footprint and the square.)
        let far: Vec<i32> = buildings
            .iter()
            .map(|t| {
                (lo.0 - t.2.0)
                    .max(t.1.0 - hi.0)
                    .max(lo.1 - t.2.1)
                    .max(t.1.1 - hi.1)
            })
            .collect();
        let near = far.iter().filter(|f| **f <= 5).count();
        let out = far.iter().filter(|f| **f >= 15).count();
        assert!(
            near >= 4 && out >= 4,
            "seed {seed}: {near} near, {out} far out of {far:?}"
        );
        // The lanes grow as a tree: many leave another lane (along the rings and the ways out), not the square.
        let paved = paving::paved(&v.paving.lines);
        let branches = (1..v.paving.lines.len())
            .filter(|&l| {
                let (x, z) = v.paving.lines[l].points[0];
                [(1, 0), (-1, 0), (0, 1), (0, -1)].iter().any(|(dx, dz)| {
                    paved
                        .get(&(x + dx, z + dz))
                        .is_some_and(|p| p.0 > 0 && p.0 < l)
                })
            })
            .count();
        assert!(branches >= 8, "seed {seed}: {branches} lanes leave another");
    }
}

/// A village gathers round its square: the street from the gate is short, and a good share of the houses stand
/// beyond the square, seen from the gate (a village that lined its street would have none there).
///
/// How far the square lies is a draw: over many seeds the street runs 0.32 to 0.55 of the village's depth
/// with the default road, 0.38 to 0.64 with wide ones (their beds and the gaps for wide lanes stretch the
/// same plan). So "about half" is said of the villages of each road style together (their median), and of
/// every one only that the street never runs two thirds of the way in.
#[test]
fn houses_gather_round_the_square() {
    for (i, set) in SETS.iter().enumerate() {
        // (Gate to square, as a share of the village's depth, in thousandths.)
        let mut runs: Vec<(i32, String)> = Vec::new();
        for seed in 30..33 {
            for v in villages(&source(set), seed + 10 * i as u64) {
                let what = format!("{set:?}, seed {seed}");
                let street = &v.paving.lines[0];
                let (a, b) = (street.points[0], *street.points.last().unwrap());
                let (deep, run) = (v.paving.size.1, (b.1 - a.1).abs());
                assert!(
                    run * 3 < deep * 2,
                    "{what}: a street {run} long in {:?}",
                    v.paving.size
                );
                runs.push((run * 1000 / deep, what.clone()));
                let (a, b) = (v.frame.column(a.0, a.1), v.frame.column(b.0, b.1));
                let ahead = (b.0 - a.0, b.1 - a.1);
                let buildings: Vec<_> = v.things.iter().filter(|t| t.3).collect();
                let beyond = buildings
                    .iter()
                    .filter(|t| {
                        let c = ((t.1.0 + t.2.0) / 2 - b.0, (t.1.1 + t.2.1) / 2 - b.1);
                        c.0 * ahead.0 + c.1 * ahead.1 > 0
                    })
                    .count();
                assert!(
                    beyond * 4 >= buildings.len(),
                    "{what}: {beyond} of {} beyond the square",
                    buildings.len()
                );
            }
        }
        // About half the village (less what it bends aside), for most of them.
        runs.sort();
        let median = runs[runs.len() / 2].0;
        assert!(
            median <= 600,
            "{set:?}: the square lies {runs:?} thousandths in"
        );
    }
}

/// From the gate every door is reached on foot and back again, on the finished blocks, by a player who only steps
/// and jumps one block: on level ground and on a hill, with streets of every width.
#[test]
fn every_door_is_reached_from_the_gate() {
    for (i, set) in SETS.iter().enumerate() {
        for seed in 0..2 {
            let what = format!("{set:?}, seed {seed}");
            let o = run(&source(set), seed + 3 * i as u64).unwrap_or_else(|d| panic!("{d:?}"));
            let s = o.terrain.shaped();
            let gates: Vec<_> = s
                .sites
                .iter()
                .filter(|(p, _)| p.to_string().ends_with("/gate"))
                .map(|(p, g)| {
                    (
                        p.to_string(),
                        ((g.min.0 + g.max.0) / 2, (g.min.1 + g.max.1) / 2),
                    )
                })
                .collect();
            assert_eq!(gates.len(), 2, "{what}");
            for (gate, at) in gates {
                let village = gate.trim_end_matches("/gate").to_string();
                let doors: Vec<(String, (i32, i32), i32)> = o
                    .shells
                    .iter()
                    .filter(|b| b.0.starts_with(&village))
                    .map(|b| (b.0.clone(), b.3[0], b.2))
                    .collect();
                assert_eq!(doors.len(), 8, "{what}: {village}");
                let xs = || doors.iter().map(|d| d.1.0).chain([at.0]);
                let zs = || doors.iter().map(|d| d.1.1).chain([at.1]);
                let min = (xs().min().unwrap() - 6, zs().min().unwrap() - 6);
                let max = (xs().max().unwrap() + 6, zs().max().unwrap() + 6);
                let player = Player::new(&o.world, min, max, (SEA_LEVEL - 4, SEA_LEVEL + 40));
                let y = s.surface.at(at.0, at.1) + 1;
                let start = player.near(BlockPos::new(at.0, y, at.1), 1);
                assert!(!start.is_empty(), "{what}: nobody can stand in {gate}");
                let there = player.far(&start, false);
                let back = player.far(&start, true);
                for (path, (x, z), floor) in doors {
                    let front = player.near(BlockPos::new(x, floor, z), 1);
                    assert!(
                        front
                            .iter()
                            .any(|p| there.contains_key(p) && back.contains_key(p)),
                        "{what}: the door of {path} at ({x}, {z}) can't be walked to"
                    );
                }
            }
        }
    }
}

/// Streets and lanes are laid like roads: level across the whole strip, never more than half a block from one point to
/// the next but where a lane is too short to climb gently, a slab on every half step, and no road where a
/// building stands.
#[test]
fn streets_are_level_across_and_climb_by_halves() {
    let mut climbs = 0;
    for (i, set) in SETS.iter().enumerate() {
        for seed in 5..7 {
            let what = format!("{set:?}, seed {seed}");
            let o = run(&source(set), seed + 3 * i as u64).unwrap_or_else(|d| panic!("{d:?}"));
            let s = o.terrain.shaped();
            assert!(s.streets.len() >= 18, "{what}: {}", s.streets.len());
            let (mut steps, mut high) = (0, 0);
            for line in &s.streets {
                for w in line.windows(2) {
                    let d = (w[0].2 - w[1].2).abs();
                    steps += usize::from(d > 0);
                    high += usize::from(d > 1);
                }
            }
            climbs += steps;
            assert!(high * 4 <= steps.max(8), "{what}: {high} of {steps} steps");
            let levels: BTreeMap<(i32, i32), i32> = s
                .streets
                .iter()
                .flatten()
                .map(|&(x, z, h)| ((x, z), h))
                .collect();
            let mut slabs = 0;
            for (&(x, z), &h) in &levels {
                let i = s.surface.idx(x, z).unwrap();
                if s.road.v[i] != 1 || s.access.iter().flatten().any(|a| (a.0, a.1) == (x, z)) {
                    continue;
                }
                let got = 2 * s.surface.v[i] + i32::from(s.slab.v[i]);
                if got == h {
                    slabs += h % 2;
                }
            }
            assert!(slabs > 0, "{what}: no half step at all");
        }
    }
    assert!(climbs > 20, "{climbs}");
}

/// A house in the place of the square has the street to its door, or a lane round to it if it faces another
/// way; a house that only appears later has its lane from the start.
#[test]
fn unusual_villages_have_their_lanes() {
    let map = |first: &str, other: &str| {
        format!(
            r#"import "std/buildings.rml"; import "std/places.rml";
            component tmap() {{ <map title="T"><area biome="plains">
                <lever side="right" on:use={{go}}/>
                <village side="left">{first}<cottage/>{other}</village>
            </area></map> state built: bool = false; fn go() {{ built = !built; }} }}"#
        )
    };
    let later = "{% if built %}<cottage/>{% else %}<campfire/>{% endif %}";
    for (first, other, lanes) in [
        ("<cottage/>", "", 1),
        ("<cottage facing=\"south\"/>", "", 2),
        ("<square/>", later, 2),
        ("<lantern/>", "<hay_block/>", 1),
    ] {
        for seed in 0..3 {
            let src = map(first, other);
            let v = &villages(&src, seed)[0];
            let got = v.paving.lines.len() - 1;
            assert_eq!(got, lanes, "{first} {other}, seed {seed}");
            let o = run(&src, seed).unwrap_or_else(|d| panic!("{first} {other}: {d:?}"));
            o.terrain.water_is_stable().unwrap();
        }
    }
}

/// A village that stands beside the road is joined to it: from its gate, over one level road.
#[test]
fn the_street_meets_the_road() {
    for seed in 0..4 {
        let o = run(&source("road.width={5}"), seed).unwrap_or_else(|d| panic!("{d:?}"));
        let s = o.terrain.shaped();
        assert_eq!(s.access.len(), 2, "one to each village");
        for a in &s.access {
            assert!(
                a.windows(2).all(|w| (w[0].2 - w[1].2).abs() <= 1),
                "seed {seed}: {a:?}"
            );
            let end = a.last().expect("a road");
            let near = s.streets.iter().any(|l| {
                let f = l[0];
                (f.0 - end.0).abs() + (f.1 - end.1).abs() <= 3 && (f.2 - end.2).abs() <= 1
            });
            assert!(near, "seed {seed}: no street goes on from {end:?}");
        }
    }
}
