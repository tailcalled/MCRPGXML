//! Road styles (docs/LAYOUT.md, "Road styles"): the networks road builds draw, what std's `<road>`
//! makes of them, and the errors. Positions come from the networks and reports under test.

use std::collections::BTreeMap;

use super::*;
use crate::check::{Checked, check_str};
use crate::compile::{Compiled, compile};
use crate::layout::ground::Ground;
use crate::reactive::Initial;
use crate::world::BlockPos;

const PROPS: &str = r#"
import "std/roads.rml";

component post() -> Prop {
    fn build(box: Box) { for y in 0..3 { box.set(0, y, 0, "oak_fence"); } }
}
component lamp() {
    <group on:use={toggle}><lamp_head lit={lit}/></group>
    pub state lit: bool = true;
    fn toggle() { lit = !lit; }
}
component lamp_head(lit: bool) -> Prop {
    fn build(box: Box) { box.set(0, 0, 0, if lit { "glowstone" } else { "coal_block" }); }
}
component arch() -> Prop {
    fn build(box: Box) {
        for x in 0..5 { box.set(x, 3, 0, "oak_planks"); }
        for y in 0..3 { box.set(0, y, 0, "oak_log"); box.set(4, y, 0, "oak_log"); }
    }
}
"#;

fn checked(src: &str) -> Checked {
    let c = check_str(&format!("{PROPS}{src}"));
    assert_eq!(c.errors(), 0, "{}", c.program.render_diagnostics());
    c
}

fn map(areas: &str) -> String {
    format!("component m() {{ <map title=\"T\">{areas}</map> }}")
}

fn built(src: &str, seed: u64) -> Compiled {
    let c = checked(src);
    match compile(&c, seed) {
        Ok(m) => {
            assert!(m.diagnostics.is_empty(), "{:?}", m.diagnostics);
            m
        }
        Err(d) => panic!("{d:?}"),
    }
}

/// The messages `rmlc check` gives, or else `rmlc build`.
fn errors(src: &str) -> Vec<(String, String)> {
    let c = check_str(&format!("{PROPS}{src}"));
    let ds = match c.errors() {
        0 => compile(&c, 0).expect_err("an error"),
        _ => c.program.diagnostics.clone(),
    };
    let text = |d: &crate::syntax::diag::Diagnostic| {
        d.span.map_or(String::new(), |s| {
            let t = &c.program.sources.get(s.file).text;
            t[s.start as usize..s.end as usize].to_string()
        })
    };
    ds.iter()
        .filter(|d| d.is_error())
        .map(|d| (d.message.clone(), text(d)))
        .collect()
}

/// The networks of a map on its real terrain, by the last name in their path.
fn on_terrain<R>(
    src: &str,
    seed: u64,
    f: impl FnOnce(&BTreeMap<Path, Rc<Network>>, &dyn Ground) -> R,
) -> R {
    let c = checked(src);
    let mut exp = crate::expand::expand_map(&c, seed);
    assert_eq!(exp.errors(), 0, "{:?}", exp.diagnostics);
    let root = exp.root.take().expect("a map");
    let initial = Initial::new(&root);
    let builds = crate::build::run(&c, &mut exp.builder, &root, &initial);
    let flat = crate::layout::ground::FlatGround;
    let mut attach = crate::build::attachment_builder(&c, exp.builder, &initial);
    let mut l = crate::layout::layout_with(&root, &builds, &initial, &flat, seed, &mut attach)
        .expect("a map");
    assert_eq!(l.errors(), 0, "{:?}", l.diagnostics);
    let mut t = crate::terrain::build(&l, &builds, &initial, seed).expect("terrain");
    t.settle(&mut l);
    f(&networks(&l, &t), &t)
}

/// What `<along>` placed, in order along the road: the distance and the column of each.
fn placed(m: &Compiled, name: &str) -> Vec<BlockPos> {
    let what = format!("/late=/{name}");
    m.report
        .drawn
        .iter()
        .filter(|d| {
            let p = d.path.to_string();
            p.contains(&what) && p.contains("/road=/")
        })
        .map(|d| d.pos)
        .collect()
}

fn block(m: &Compiled, p: BlockPos) -> String {
    let s = m.world.block_state(m.world.get_block(p));
    s.id().trim_start_matches("minecraft:").to_string()
}

const BEND: &str = r#"<area length={70} biome="plains">
    <chest side="left"/><turn dir="right" angle={50}/><chest side="left"/>
    <area side="right" length={16}><chest/></area>
</area>"#;

/// Every area has the roads that are its own, and each column of them is one road's.
#[test]
fn every_column_belongs_to_one_road() {
    let areas = format!("{BEND}<area length={{30}}><chest/></area>");
    let src = map(&format!("<group road.border=\"stone\">{areas}</group>"));
    on_terrain(&src, 3, |nets, _| {
        let names: Vec<String> = nets.keys().map(|p| p.to_string()).collect();
        assert_eq!(names.len(), 3, "two areas and a side path: {names:?}");
        let mut seen = BTreeMap::new();
        for (p, n) in nets {
            for c in &n.cells {
                let before = seen.insert((c.at.x, c.at.z), p);
                assert_eq!(before, None, "{} has two roads", c.at);
            }
            let kinds: Vec<RoadKind> = n.lines.iter().map(|l| l.kind).collect();
            let side = p.to_string().ends_with("area/area");
            let kind = if side { RoadKind::Path } else { RoadKind::Road };
            assert_eq!(kinds, [kind], "{p}");
        }
        // The map's road counts on from one area to the next.
        let ends = |n: &Network| (n.lines[0].start(), n.lines[0].end());
        let roads: Vec<_> = nets
            .iter()
            .filter(|(p, _)| !p.to_string().ends_with("area/area"))
            .map(|(_, n)| ends(n))
            .collect();
        assert_eq!(roads[0].0, 0);
        assert!((roads[1].0 - roads[0].1).abs() <= 2, "{roads:?}");
    });
}

/// Abreast of every block of road, on both sides, is a column beside its paving: on a straight, on a
/// curve and off the block grid. Only at another road there may be none.
#[test]
fn the_strip_has_no_gaps() {
    for seed in 0..4 {
        let src = map(&format!(
            "<group road.border=\"stone\" road.thing={{<post/>}}>{BEND}</group>"
        ));
        on_terrain(&src, seed, |nets, _| {
            let n = nets.values().next().expect("the area's road");
            let l = &n.lines[0];
            for d in l.start()..=l.end() {
                let mid = n.at(0, d, 0, 0).map(|i| &n.cells[i]);
                let mid = mid.expect("the middle: there is no other area");
                assert_eq!(mid.out, 0);
                for (side, out) in [(-1, 1), (1, 1), (-1, 2), (1, 2)] {
                    let Some(i) = n.at(0, d, side, out) else {
                        assert!(
                            mid.clear <= 4,
                            "seed {seed}: none {out} out at {d}, side {side}"
                        );
                        continue;
                    };
                    let c = &n.cells[i];
                    assert_eq!(c.out, out);
                    // On the side it was asked for, and near.
                    let (tx, tz) = l.tangent(l.dist.partition_point(|e| *e < d));
                    let (x, z) = ((c.at.x - mid.at.x) as f32, (c.at.z - mid.at.z) as f32);
                    assert!(
                        (tx * z - tz * x) * side as f32 > 0.0,
                        "the other side at {d}"
                    );
                    assert!(x.hypot(z) < 6.0, "{} is far from {}", c.at, mid.at);
                }
            }
        });
    }
}

/// A road's distances say where it is interrupted: at a side path, at what stands on it, and at a
/// bridge.
#[test]
fn interruptions_are_marked() {
    let src = map(r#"<area length={40}><arch side="across"/></area>
           <area length={50}><area side="left" length={12}><chest/></area></area>
           <area length={50}><river/></area>"#);
    on_terrain(&src, 1, |nets, ground| {
        let nets: Vec<&Network> = nets
            .iter()
            .filter(|(p, _)| !p.to_string().contains("area#2/area"))
            .map(|(_, n)| &**n)
            .collect();
        assert_eq!(nets.len(), 3);
        for (i, n) in nets.iter().enumerate() {
            let l = &n.lines[0];
            // (Where two areas meet, some of the middle is the other's.)
            let clear = |d: i32| n.at(0, d, 0, 0).map_or(FAR, |i| n.cells[i].clear);
            let zero: Vec<i32> = (l.start()..=l.end()).filter(|&d| clear(d) == 0).collect();
            assert!(!zero.is_empty(), "area {i}");
            let (a, b) = (zero[0], zero[zero.len() - 1]);
            assert!(b - a < 20, "area {i}: {zero:?}");
            // It grows by a block a block away from it.
            assert!((clear(a - 5) - 5).abs() <= 1 && (clear(b + 5) - 5).abs() <= 1);
        }
        let bridge: Vec<&Cell> = nets[2].cells.iter().filter(|c| c.bridge).collect();
        assert!(bridge.iter().any(|c| c.out == 1), "its rails");
        for c in bridge {
            assert!(ground.deck(c.at.x, c.at.z) && !c.half);
        }
    });
}

/// The road nobody styled: `palette.path` and nothing beside it, a slab where it is half a block
/// higher.
#[test]
fn the_default_is_the_plain_road() {
    let src = map(r#"<group palette.path="gravel"><area><chest/></area>
           <hill rise={6}><area length={40}><chest/></area></hill></group>"#);
    let m = built(&src, 2);
    let mut slabs = 0;
    on_terrain(&src, 2, |nets, _| {
        let cells = || nets.values().flat_map(|n| &n.cells);
        assert!(cells().all(|c| c.out == 0 && !c.bridge));
        for c in cells() {
            assert_eq!(block(&m, c.at.offset(0, -1, 0)), "gravel");
            let on = block(&m, c.at);
            assert_eq!(on == "andesite_slab", c.half, "{on} at {}", c.at);
            slabs += usize::from(c.half);
        }
    });
    assert!(slabs > 0, "it climbs");
    assert_eq!(m.report.late, 0);
}

/// A landform written directly in the map has the road past it, like an area.
#[test]
fn a_landform_in_the_map_has_a_road() {
    let src = map("<area><chest/></area><hill palette.path=\"gold_block\"><chest/></hill>");
    let m = built(&src, 0);
    on_terrain(&src, 0, |nets, _| {
        let hill = nets.iter().find(|(p, _)| p.to_string().ends_with("hill"));
        let cells = &hill.expect("a road past the hill").1.cells;
        assert!(cells.len() > 10);
        for c in cells {
            assert_eq!(block(&m, c.at.offset(0, -1, 0)), "gold_block");
        }
    });
}

/// `road.*` on every kind of road: the paving, a border right round it that stops where another road
/// joins, and as many odd blocks as asked for.
#[test]
fn a_border_and_a_mix_on_every_road() {
    let src = map(&format!(
        r#"<group road.border="bricks" road.mix={{["andesite"]}} road.mix_share={{0.3}}
                  palette.path="stone">{BEND}</group>"#
    ));
    let m = built(&src, 1);
    on_terrain(&src, 1, |nets, _| {
        assert_eq!(nets.len(), 2, "the road and a side path");
        for (p, n) in nets {
            let (mut odd, mut paved) = (0, 0);
            for c in &n.cells {
                let b = block(&m, c.at.offset(0, -1, 0));
                match c.out {
                    0 => {
                        paved += 1;
                        odd += usize::from(b == "andesite");
                        assert!(b == "stone" || b == "andesite", "{p}: {b}");
                    }
                    1 => assert_eq!(b, "bricks", "{p}: at {}", c.at),
                    _ => panic!("{p}: nothing asked for a wider strip"),
                }
            }
            let share = odd as f64 / f64::from(paved);
            assert!((0.12..0.5).contains(&share), "{p}: {share}");
        }
    });
}

/// Things along a road: evenly spaced by the distance along it, across areas, on both sides, beside the
/// border, and not near a side path.
#[test]
fn things_stand_evenly_across_areas() {
    let src = map(&format!(
        r#"<group road={{<road width={{3}} border="bricks"><along every={{9}}><post/></along></road>}}>
               {BEND}<area length={{40}}><chest/></area>
           </group>"#
    ));
    let m = built(&src, 5);
    let posts = placed(&m, "post");
    on_terrain(&src, 5, |nets, _| {
        let mut roads = 0;
        let mut at: BTreeMap<i32, usize> = BTreeMap::new();
        for (p, n) in nets {
            for (l, line) in n.lines.iter().enumerate() {
                for d in line.start()..line.end() {
                    for side in [-1, 1] {
                        let Some(i) = n.at(l, d, side, 2) else {
                            continue;
                        };
                        let c = &n.cells[i];
                        let here = posts.iter().any(|q| (q.x, q.z) == (c.at.x, c.at.z));
                        if line.kind == RoadKind::Road && d % 9 == 4 {
                            assert_eq!(here, c.clear >= 4, "{p}: at {d} ({} clear)", c.clear);
                            *at.entry(d).or_default() += usize::from(here);
                        }
                    }
                }
                roads += usize::from(line.kind == RoadKind::Road);
            }
        }
        assert_eq!(roads, 2);
        assert!(
            at.values().filter(|n| **n == 2).count() > 8,
            "both sides: {at:?}"
        );
        assert!(
            at.values().any(|n| *n == 0),
            "none where the path joins: {at:?}"
        );
    });
}

/// A road with things along it is still a road, in every area and between them (what was placed along it
/// moves its design into the tree).
#[test]
fn a_road_with_things_along_it_is_still_drawn() {
    let areas = |road: &str| {
        map(&format!(
            r#"<area length={{40}} palette.path="bricks" {road}><chest side="left"/></area>
               <hill rise={{4}}><area length={{40}} palette.path="bricks" {road}><chest side="left"/></area></hill>"#
        ))
    };
    let bricks = |src: &str| {
        let m = built(src, 3);
        on_terrain(src, 3, |nets, _| {
            let mut n = Vec::new();
            for net in nets.values() {
                let paved = net.cells.iter().filter(|c| c.out == 0);
                n.push(
                    paved
                        .filter(|c| block(&m, c.at.offset(0, -1, 0)) == "bricks")
                        .count(),
                );
            }
            n
        })
    };
    let plain = bricks(&areas(""));
    assert!(plain.iter().all(|n| *n > 60), "{plain:?}");
    assert_eq!(
        bricks(&areas("road.thing={<post/>} road.every={10}")),
        plain
    );
}

/// A village on a hill and one beside the road, `road` on the area round them.
fn villages(road: &str) -> String {
    let homes = r#"<square size={11x11}/><gate at="road_exit"/>
        {% for i in 0..14 %}<cottage size={7x7}/>{% endfor %}"#;
    format!(
        r#"import "std/places.rml"; import "std/buildings.rml"; import "std/landforms.rml";
        component m() {{ <map title="T"><area biome="plains" palette.path="bricks" {road}>
            <village side="left" road.lanes={{3}}>{homes}</village>
            <hill rise={{6}} side="right"><village walls="fence">{homes}</village></hill>
            <area side="left" length={{18}}><chest/></area>
        </area></map> }}"#
    )
}

/// Every kind of road is there with things along it: the map's road, the ways up to villages and to their
/// gates, side paths, streets and lanes are all drawn by one design, from one list of columns.
#[test]
fn every_kind_of_road_is_drawn_with_things_along_it() {
    let along = r#"road={<road width={3} border="gold_block" lane_border="iron_block">
        <along every={9}><post/></along><along every={5} lanes side="left"><lamp/></along></road>}"#;
    for (road, things) in [("", false), (along, true)] {
        let src = villages(road);
        let m = built(&src, 6);
        assert_eq!(!placed(&m, "post").is_empty(), things);
        assert_eq!(!placed(&m, "lamp").is_empty(), things);
        on_terrain(&src, 6, |nets, _| {
            let mut paving: BTreeMap<&str, usize> = BTreeMap::new();
            let mut border: BTreeMap<&str, usize> = BTreeMap::new();
            for c in nets.values().flat_map(|n| &n.cells) {
                let b = block(&m, c.at.offset(0, -1, 0));
                let on = block(&m, c.at);
                // (The last of a lane are the house's steps.)
                let steps = c.kind == RoadKind::Lane && b == "cobblestone";
                if c.out == 0 {
                    assert!(
                        b == "bricks" || b == "gravel" || steps,
                        "{:?}: {b} at {}",
                        c.kind,
                        c.at
                    );
                    // (The house fills up the half step right before its door, or its steps stand there.)
                    if c.half && !(c.kind == RoadKind::Lane && (on == "bricks" || steps)) {
                        assert!(on.ends_with("slab"), "{c:?}: {on}");
                    }
                    *paving.entry(c.kind.name()).or_default() += 1;
                } else if c.out == 1 {
                    let want = if c.kind == RoadKind::Lane {
                        "iron_block"
                    } else {
                        "gold_block"
                    };
                    assert_eq!(b, want, "{:?} at {}: {c:?}", c.kind, c.at);
                    *border.entry(c.kind.name()).or_default() += 1;
                }
            }
            let kinds = ["access", "lane", "path", "road", "street"];
            assert_eq!(paving.keys().copied().collect::<Vec<_>>(), kinds);
            assert!(paving.values().all(|n| *n > 20), "{paving:?}");
            assert_eq!(border.len(), if things { 5 } else { 0 }, "{border:?}");
        });
    }
}

/// Lamps along a village's street: at even distances along it, on both sides, but not where a path to
/// a door sets out on that side, at its ends or at the gate; and none along the lanes.
#[test]
fn street_lamps_stand_evenly_and_out_of_the_way() {
    let mut all = 0;
    for seed in 0..4 {
        let src = villages("road.thing={<post/>} road.every={8} road.border=\"bricks\"");
        let m = built(&src, seed);
        let posts = placed(&m, "post");
        on_terrain(&src, seed, |nets, _| {
            let mut streets = 0;
            for n in nets.values() {
                let lane_cells: Vec<BlockPos> = n
                    .cells
                    .iter()
                    .filter(|c| c.kind == RoadKind::Lane && c.out == 0)
                    .map(|c| c.at)
                    .collect();
                let stands = |c: &Cell| posts.iter().any(|q| (q.x, q.z) == (c.at.x, c.at.z));
                for (l, line) in n.lines.iter().enumerate() {
                    if line.kind == RoadKind::Lane {
                        let mine = n.cells.iter().filter(|c| c.line == l);
                        assert!(mine.clone().all(|c| c.out == 0), "lanes have no border");
                        assert!(!mine.clone().any(stands), "a lamp on a lane");
                        continue;
                    }
                    if line.kind != RoadKind::Street {
                        continue;
                    }
                    streets += 1;
                    assert_eq!(line.start(), 0);
                    for d in line.start()..line.end() {
                        for side in [-1, 1] {
                            let Some(i) = n.at(l, d, side, 2) else {
                                continue;
                            };
                            let c = &n.cells[i];
                            if d % 8 == 4 {
                                assert_eq!(stands(c), c.clear >= 2, "seed {seed}: at {d}, {c:?}");
                            }
                            if stands(c) {
                                all += 1;
                                let gap = lane_cells
                                    .iter()
                                    .map(|q| (q.x - c.at.x).abs().max((q.z - c.at.z).abs()))
                                    .min();
                                assert!(gap >= Some(1), "seed {seed}: in the way at {}", c.at);
                            }
                        }
                    }
                }
            }
            assert_eq!(streets, 2);
        });
    }
    assert!(all >= 20, "{all} lamps in 8 villages");
}

/// A path to a door interrupts only its own side of the street.
#[test]
fn a_lane_interrupts_its_own_side() {
    let src = villages("road.border=\"bricks\"");
    let mut one_sided = 0;
    on_terrain(&src, 2, |nets, _| {
        for n in nets.values() {
            for (l, line) in n.lines.iter().enumerate() {
                for d in line.start()..line.end() {
                    let clear = |side| n.at(l, d, side, 1).map(|i| n.cells[i].clear);
                    let (Some(a), Some(b)) = (clear(-1), clear(1)) else {
                        continue;
                    };
                    if line.kind == RoadKind::Street {
                        one_sided += usize::from(a != b);
                    }
                }
            }
        }
    });
    assert!(one_sided > 5, "{one_sided}");
}

/// `side`, `first` and several children: they take turns.
#[test]
fn things_take_turns() {
    let count = |along: &str| {
        let src = map(&format!(
            "<area length={{80}} road={{<road><along {along}</along></road>}}><chest/></area>"
        ));
        let m = built(&src, 0);
        (placed(&m, "post").len(), placed(&m, "arch").len())
    };
    let (both, _) = count("every={8}><post/>");
    let (left, _) = count("every={8} side=\"left\"><post/>");
    let (turns, _) = count("every={8} side=\"alternate\"><post/>");
    assert!(
        left >= 8 && both == 2 * left && turns.abs_diff(left) <= 1,
        "{both} {left} {turns}"
    );
    let (posts, arches) = count("every={8} room={5} side=\"left\"><post/><arch/>");
    assert!(
        posts.abs_diff(arches) <= 1 && posts + arches >= left - 1,
        "{posts} {arches}"
    );
}

/// What stands along a road is an element like any other: state, handlers, reactive blocks.
#[test]
fn lamps_along_a_road_are_lit_and_put_out() {
    let src = map(r#"<area length={40} road.thing={<lamp/>} road.every={12}><chest/></area>"#);
    let m = built(&src, 0);
    let lamps = placed(&m, "lamp");
    assert!(lamps.len() >= 4, "{lamps:?}");
    let uses = m.report.handlers.iter().filter(|h| h.event == "use");
    assert_eq!(uses.count(), lamps.len());
    assert_eq!(m.report.swaps.len(), lamps.len());
    assert!(lamps.iter().all(|p| block(&m, *p) == "glowstone"));
}

/// A road of one's own draws what it likes, and a style can hold it. A side path without a road of its
/// own has the one of the area.
#[test]
fn a_road_of_ones_own() {
    let src = format!(
        r#"component rails() {{
            <road_bed width={{3}} road.width={{1}}/>
            fn build(box: Box, roads: Roads) {{
                for c in roads.cells {{
                    box.at(c).set(0, -1, 0, if c.out == 0 {{ "gold_block" }} else {{ "iron_block" }});
                }}
            }}
        }}
        style railway {{ road: <rails/> }}
        {}"#,
        map(&format!("<group style={{railway}}>{BEND}</group>"))
    );
    let m = built(&src, 0);
    on_terrain(&src, 0, |nets, _| {
        assert_eq!(nets.len(), 2);
        for n in nets.values() {
            for c in &n.cells {
                let b = block(&m, c.at.offset(0, -1, 0));
                assert_eq!(
                    b,
                    if c.out == 0 {
                        "gold_block"
                    } else {
                        "iron_block"
                    }
                );
            }
            assert!(n.cells.iter().any(|c| c.out == 1));
        }
    });
}

/// `road` is a property and so is `road.width`: the whole dotted name comes first.
#[test]
fn dotted_names_come_before_members() {
    let c = check_str(
        "component a(w: int = road.width, n: int = (road.mix ?? []).len()) { <area road={road} length={w * 10 + n}/> }",
    );
    assert_eq!(c.errors(), 0, "{}", c.program.render_diagnostics());
    let c = check_str("component a(w: int = road.widht) { <area length={w}/> }");
    let d = c.program.render_diagnostics();
    assert!(
        d.contains("unknown property `road.widht`") && d.contains("did you mean `road.width`?"),
        "{d}"
    );
}

#[test]
fn errors_say_where_and_what() {
    let one = |src: &str, message: &str, at: &str| {
        let all = errors(src);
        let [(m, t)] = all.as_slice() else {
            panic!("one error: {all:?}");
        };
        assert!(m.contains(message), "{m}");
        assert_eq!(t, at, "{m}");
    };
    one(
        &map("<area road.lanes={2}/>"),
        "a lane can't be 2 blocks wide: `road.lanes` is 1, 3, 5 or 7",
        "2",
    );
    // `rmlc check` sees a plain number; what is worked out waits for `rmlc build`.
    one(
        &map("<area road.width={4}/>"),
        "a road can't be 4 blocks wide: `road.width` is 1, 3, 5 or 7",
        "4",
    );
    one(
        &map("<area road.width={2 + 2}/>"),
        "a road can't be 4 blocks wide",
        "2 + 2",
    );
    let two = |road: &str| map(&format!("<group road={{{road}}}><area/><area/></group>"));
    one(
        &two("<road width={6}/>"),
        "a road can't be 6 blocks wide",
        "6",
    );
    one(
        &two("<road><along every={0}><post/></along></road>"),
        "things can't stand every 0 blocks along a road",
        "0",
    );
    one(
        &two("<road_bed width={4}/>"),
        "a road's bed can't be 4 blocks wide: an odd number from 1 to 31",
        "4",
    );
    let own = |body: &str| {
        format!(
            "component r(lit: bool = true) {{ <road_bed width={{3}}/>
                fn build(box: Box, roads: Roads) {{ for c in roads.cells {{ {body} }} }} }}\n{}",
            two("<r/>")
        )
    };
    one(
        &own("box.set(0, 0, 0, \"stone\");"),
        "a road has no box of its own to draw in",
        "box.set(0, 0, 0, \"stone\")",
    );
    one(
        &own("box.at(c).fill(0, 0, 0, 1, 1, 1, \"stone\");"),
        "a road's build can't use `box.fill`",
        "box.at(c).fill(0, 0, 0, 1, 1, 1, \"stone\")",
    );
    one(
        &own("place(<post/>, at: vec(0, 0, 0));"),
        "a road has no box of its own to place things in",
        "vec(0, 0, 0)",
    );
    // The road is drawn once.
    let state = "state wet: bool = false;";
    one(
        &format!(
            "component r(wet: bool) {{ <road_bed width={{3}}/>
                fn build(box: Box, roads: Roads) {{
                    for c in roads.cells {{ box.at(c).set(0, -1, 0, if wet {{ \"mud\" }} else {{ \"dirt\" }}); }} }} }}
            component m() {{ <map title=\"T\"><area road={{<r wet={{wet}}/>}}/></map> {state} }}"
        ),
        "the blocks `<r>` draws follow the state, but a road is drawn once",
        "r",
    );
    one(
        &format!(
            "component m() {{ <map title=\"T\"><area road={{if wet {{<road/>}} else {{<road width={{1}}/>}}}}/></map> {state} }}"
        ),
        "the `road` here depends on the state, but a road is drawn once",
        "area",
    );
}
