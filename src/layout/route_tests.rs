//! Turns, any-angle roads, the self-intersection check, independent widths and the spawn
//! (docs/LAYOUT.md, "Turns", "The spawn"). Positions come from the layout under test
//! (CLAUDE.md rule 7).

use super::frame::Heading;
use super::ground::FlatGround;
use super::*;
use crate::check::check_str;

/// A tall post and a wide shed: build props with real footprints (no std needed).
const PROPS: &str = "component post() -> Prop { fn build(box: Box) { \
    for y in 0..3 { box.set(0, y, 0, \"oak_fence\"); } } }\n\
    component shed(w: int = 6, d: int = 4) -> Prop { fn build(box: Box) { \
    for x in 0..w { for z in 0..d { box.set(x, 0, z, \"oak_planks\"); } } \
    box.set(0, 1, 0, \"oak_log\"); } }\n";

/// Lays out a one-file map (no errors expected unless `errors` is true) and hands it to `f`.
fn with_layout(src: &str, errors: bool, f: impl FnOnce(&Layout<'_>)) {
    let checked = check_str(&format!("{PROPS}{src}"));
    assert_eq!(
        checked.errors(),
        0,
        "{}",
        checked.program.render_diagnostics()
    );
    let mut exp = crate::expand::expand_map(&checked, 0);
    assert_eq!(exp.errors(), 0, "{:?}", exp.diagnostics);
    let root = exp.root.expect("map");
    let initial = Initial::new(&root);
    let builds = crate::build::run(&checked, &mut exp.builder, &root, &initial);
    let l = layout(&root, &builds, &initial, &FlatGround, 0).expect("a map");
    if !errors {
        let msgs: Vec<String> = l
            .diagnostics
            .iter()
            .filter(|d| d.is_error())
            .map(|d| d.message.clone())
            .collect();
        assert!(msgs.is_empty(), "{msgs:?}");
    }
    f(&l)
}

/// The road's general direction over `n` cells from index `k` (unit-ish (dx, dz)).
fn direction(road: &[BlockPos], k: usize, n: usize) -> (f64, f64) {
    let (a, b) = (road[k], road[(k + n).min(road.len() - 1)]);
    let (dx, dz) = (f64::from(b.x - a.x), f64::from(b.z - a.z));
    let l = dx.hypot(dz);
    (dx / l, dz / l)
}

fn assert_connected(road: &[BlockPos]) {
    for w in road.windows(2) {
        let (dx, dz) = (w[1].x - w[0].x, w[1].z - w[0].z);
        assert!(
            dx.abs() <= 1 && dz.abs() <= 1 && (dx, dz) != (0, 0),
            "road cells {:?} -> {:?}",
            w[0],
            w[1]
        );
    }
}

#[test]
fn a_turn_between_areas_changes_the_heading_with_a_curve() {
    let src = "component m() { <map title=\"t\">\
        <area length={30}><post side=\"left\"/></area>\
        <turn dir=\"left\"/>\
        <area length={30}><post side=\"right\"/></area>\
        </map> }";
    with_layout(src, false, |l| {
        let road = &l.root.road;
        assert_connected(road);
        let areas = l.route_areas();
        let (a, b) = (areas[0], areas[1]);
        // The first area's road runs east; the second's north (a left turn).
        let k0 = road
            .iter()
            .position(|p| *p == a.road[0])
            .expect("in the map road");
        let k1 = road
            .iter()
            .position(|p| *p == b.road[0])
            .expect("in the map road");
        let (dx, dz) = direction(road, k0, 20);
        assert!(dx > 0.9 && dz.abs() < 0.4, "east: {dx} {dz}");
        let (dx, dz) = direction(road, k1, 20);
        assert!(dz < -0.9 && dx.abs() < 0.4, "north: {dx} {dz}");
        // A curve between, not a corner: no step turns more than 90 degrees, and the
        // connector holds several diagonal steps.
        let diag = road[k0..k1]
            .windows(2)
            .filter(|w| w[0].x != w[1].x && w[0].z != w[1].z)
            .count();
        assert!(diag >= 3, "{diag} diagonal steps");
        // The post on the second area's right is east of its road (heading north).
        let post = b
            .walk()
            .into_iter()
            .find(|p| p.path.to_string().ends_with("area#2/post"))
            .expect("post");
        let rx = b.road[0].x;
        assert!(post.min.x > rx, "right of a northbound road is east");
        // Players face along the road where it starts.
        assert_eq!(l.spawn_yaw, -90.0);
        assert_eq!(l.spawn, road[0]);
    });
}

#[test]
fn a_turn_first_starts_the_road_that_way_and_align_snaps_to_the_grid() {
    let src = "component m() { <map title=\"t\">\
        <turn dir=\"right\"/>\
        <area length={20}/>\
        <turn angle={-30}/>\
        <area length={30}/>\
        <turn align=\"nearest\"/>\
        <area length={30}/>\
        <turn align=\"left\"/>\
        <area length={30}/>\
        </map> }";
    with_layout(src, false, |l| {
        let road = &l.root.road;
        assert_connected(road);
        let areas = l.route_areas();
        let dir = |i: usize| {
            let k = road
                .iter()
                .position(|p| *p == areas[i].road[0])
                .expect("in the map road");
            direction(road, k, areas[i].road.len() - 1)
        };
        // South first (players face it: yaw 0), then 30 degrees left of south (south-east: a
        // signed angle needs no `dir`),
        // then back onto the grid (south), and `align` on the grid does nothing.
        assert_eq!(l.spawn_yaw, 0.0);
        let (dx, dz) = dir(0);
        assert!(dz > 0.95, "south: {dx} {dz}");
        let (dx, dz) = dir(1);
        assert!(dx > 0.3 && dz > 0.7, "south-east: {dx} {dz}");
        let (dx, dz) = dir(2);
        assert!(dz > 0.95 && dx.abs() < 0.3, "south again: {dx} {dz}");
        let (dx, dz) = dir(3);
        assert!(dz > 0.95 && dx.abs() < 0.3, "still south: {dx} {dz}");
    });
}

#[test]
fn an_any_angle_road_keeps_things_on_the_grid_beside_it_and_apart() {
    let src = "component m() { <map title=\"t\">\
        <area length={10}/>\
        <turn dir=\"right\" angle={40}/>\
        <area>\
          <shed side=\"left\"/> <shed side=\"right\" w={9} d={5}/> <shed side=\"left\" w={4} d={8}/>\
          <post side=\"right\"/> <shed side=\"right\"/> <post/> <chest/> <barrel/>\
        </area>\
        </map> }";
    with_layout(src, false, |l| {
        // (No overlap errors: checked by `with_layout`.)
        let road = &l.root.road;
        assert_connected(road);
        let area = l.route_areas()[1];
        let dist = |p: &Placed<'_>| -> i32 {
            road.iter()
                .map(|c| {
                    let dx = (p.min.x - c.x).max(c.x - p.max().x).max(0);
                    let dz = (p.min.z - c.z).max(c.z - p.max().z).max(0);
                    dx.max(dz)
                })
                .min()
                .unwrap_or(0)
        };
        let sheds: Vec<&Placed<'_>> = area
            .children
            .iter()
            .filter(|c| c.path.to_string().contains("shed"))
            .collect();
        assert_eq!(sheds.len(), 4);
        for s in sheds {
            // Beside the road, near it, never on it; turned by whole quarter turns (a shed is
            // `Built`, its turn a `Turn`) and the right size.
            let d = dist(s);
            assert!((1..=4).contains(&d), "{} is {d} from the road", s.path);
            assert!(
                s.size.w == 6 || s.size.w == 4 || s.size.w == 9 || s.size.w == 5 || s.size.w == 8
            );
        }
    });
}

#[test]
fn turns_inside_an_area_bend_its_own_road() {
    let src = "component m() { <map title=\"t\">\
        <area><shed side=\"left\"/> <turn dir=\"right\"/> <shed side=\"left\"/></area>\
        </map> }";
    with_layout(src, false, |l| {
        let road = &l.route_areas()[0].road;
        assert_connected(road);
        let (dx, _) = direction(road, 0, 8);
        let (_, dz) = direction(road, road.len() - 9, 8);
        assert!(dx > 0.9, "starts east");
        assert!(dz > 0.9, "ends south");
    });
}

#[test]
fn a_route_that_runs_into_itself_is_an_error_with_a_picture() {
    // East with sheds on the right, a short stretch south, then back west with sheds on its
    // right (north): they meet.
    let src = "component m() { <map title=\"t\">\
        <area length={30}><shed side=\"right\" w={12} d={14}/> <shed side=\"right\" w={12} d={14}/></area>\
        <turn dir=\"right\"/>\
        <area length={8}/>\
        <turn dir=\"right\"/>\
        <area length={30}><shed side=\"right\" w={12} d={14}/> <shed side=\"right\" w={12} d={14}/></area>\
        </map> }";
    with_layout(src, true, |l| {
        let errs: Vec<&Diagnostic> = l.diagnostics.iter().filter(|d| d.is_error()).collect();
        assert!(!errs.is_empty(), "the route runs into itself");
        let d = errs[0];
        assert!(
            d.message.starts_with("the route runs into itself"),
            "{}",
            d.message
        );
        assert!(d.message.contains("`<shed>`"), "{}", d.message);
        // Both elements and the turn to change are pointed at.
        assert!(d.labels.len() >= 3, "{:?}", d.labels);
        assert!(d.labels.iter().any(|(_, t)| t == "this turn"));
        assert!(
            d.notes
                .iter()
                .any(|n| n.contains("block(s) longer") && n.contains("turn the other way")),
            "{:?}",
            d.notes
        );
        let (name, png) = &d.files.as_ref().expect("a picture")[0];
        assert_eq!(name, "self_intersection.png");
        assert_eq!(&png[..8], &crate::render::png::SIGNATURE);
        // No "layout bug" overlap report on top of it.
        assert!(
            !l.diagnostics
                .iter()
                .any(|d| d.message.contains("layout bug"))
        );
    });
}

#[test]
fn the_two_sides_of_an_area_are_as_wide_as_their_own_things() {
    let src = "component m() { <map title=\"t\">\
        <area length={40}><shed side=\"left\" w={10} d={30}/></area>\
        </map> }";
    with_layout(src, false, |l| {
        let area = l.route_areas()[0];
        let (left, right) = area
            .reach
            .iter()
            .fold((0, 0), |(a, b), r| (a.max(r.left), b.max(r.right)));
        assert!(left >= 30, "the left side holds the shed: {left}");
        assert!(
            right < 20,
            "the right side is only as wide as it needs: {right}"
        );
        assert!(area.size.d < 60, "{}", area.size.d);
    });
}

#[test]
fn a_spawn_is_where_the_players_start_facing_its_front() {
    let src = "component m() { <map title=\"t\">\
        <area length={30}><post side=\"left\"/><spawn side=\"right\"/></area>\
        </map> }";
    with_layout(src, false, |l| {
        let sp = l
            .root
            .walk()
            .into_iter()
            .find(|p| p.inst.kind == Kind::Native("spawn".into()))
            .expect("the spawn");
        assert_eq!(l.spawn, sp.min);
        // Beside the road on the right (south), facing it (north: yaw 180).
        let abreast = l
            .root
            .road
            .iter()
            .find(|p| p.x == sp.min.x)
            .expect("the road passes the spawn");
        assert!(sp.min.z > abreast.z);
        assert_eq!(l.spawn_yaw, 180.0);
        assert!(l.spawn_path.is_some());
    });
}

#[test]
fn a_component_with_a_spawn_placed_twice_is_an_error() {
    let src = "component stone_spawn() { <group><stone/><spawn/></group> }\n\
        component m() { <map title=\"t\"><area length={30}><stone_spawn/></area></map> }";
    // Placed once: fine.
    with_layout(src, false, |_| {});
    let twice = "component stone_spawn() { <group><stone/><spawn/></group> }\n\
        component m() { <map title=\"t\"><area length={30}><stone_spawn/><stone_spawn/></area></map> }";
    let checked = check_str(&format!("{PROPS}{twice}"));
    let errs: Vec<String> = checked
        .program
        .diagnostics
        .iter()
        .filter(|d| d.is_error())
        .map(|d| d.message.clone())
        .collect();
    assert_eq!(errs.len(), 1, "{errs:?}");
    assert!(errs[0].contains("one player spawn"), "{}", errs[0]);
}

#[test]
fn an_underground_area_turns_like_any_other() {
    // Terrain v8: the tunnel is carved along the road's frame, so an underground area may
    // follow a turn and turn inside (v7: an error).
    let src = "component m() { <map title=\"t\">\
        <area length={20}/>\
        <turn dir=\"left\"/>\
        <area underground length={50}><stone side=\"center\"/><turn dir=\"right\"/><stone side=\"center\"/></area>\
        </map> }";
    with_layout(src, true, |l| {
        assert!(
            l.diagnostics.iter().all(|d| !d.is_error()),
            "{:?}",
            l.diagnostics
        );
    });
}

#[test]
fn heading_maths_is_exact_on_the_grid() {
    // A south-running leg maps a local offset exactly (no rounding drift).
    assert_eq!(Heading(90.0).to_world(3.0, 2.0), (-2.0, 3.0));
    assert_eq!(Heading(180.0).to_world(3.0, 2.0), (-3.0, -2.0));
}

/// The placed things with tag `tag`, in route order (west to east on a road heading east).
fn by_tag<'a, 't>(l: &'a Layout<'t>, tag: &str) -> Vec<&'a Placed<'t>> {
    let mut v: Vec<&Placed<'t>> = l
        .root
        .walk()
        .into_iter()
        .filter(|p| p.inst.tag == tag)
        .collect();
    v.sort_by_key(|p| p.min.x);
    v
}

/// The free blocks before, between and after `things` along the area's road heading east.
fn gaps_along(area: &Placed<'_>, things: &[&Placed<'_>]) -> Vec<i32> {
    let mut gaps = Vec::new();
    let mut at = area.min.x;
    for t in things {
        gaps.push(t.min.x - at);
        at = t.max().x + 1;
    }
    gaps.push(area.max().x + 1 - at);
    gaps
}

#[test]
fn spare_length_goes_between_things() {
    // Things in an area far longer than they need: even gaps between them, none before the
    // first or after the last (only the usual margin); the same in the map's only, first,
    // middle and last areas.
    let area =
        "<area length={90}><shed side=\"left\"/><shed side=\"left\"/><shed side=\"left\"/></area>";
    let src = format!("component m() {{ <map title=\"t\">{area}{area}{area}</map> }}");
    with_layout(&src, false, |l| {
        let sheds = by_tag(l, "shed");
        assert_eq!(sheds.len(), 9);
        for (a, area) in l.route_areas().iter().enumerate() {
            let g = gaps_along(area, &sheds[3 * a..3 * a + 3]);
            assert_eq!((g[0], g[3]), (2, 2), "gaps at the area's ends: {g:?}");
            assert!((g[1] - g[2]).abs() <= 1, "uneven gaps {g:?}");
            assert!(g[1] > 10, "the spare length wasn't spread: gaps {g:?}");
        }
    });
}

#[test]
fn a_single_thing_stands_in_the_middle_of_a_long_area() {
    let src =
        "component m() { <map title=\"t\"><area length={91}><shed side=\"left\"/></area></map> }";
    with_layout(src, false, |l| {
        let g = gaps_along(l.route_areas()[0], &by_tag(l, "shed"));
        assert!((g[0] - g[1]).abs() <= 1, "off the middle: {g:?}");
    });
}

#[test]
fn things_at_the_road_s_ends_are_the_outer_groups() {
    // One at the entry, one at the exit, one between: it stands halfway between them. With
    // only the entry taken, the other thing ends the road.
    let src = |exit: &str| {
        format!(
            "component m() {{ <map title=\"t\"><area length={{90}}>\
             <shed side=\"left\"/><shed at=\"road_entry\" side=\"left\"/>{exit}</area></map> }}"
        )
    };
    with_layout(&src("<shed at=\"road_exit\" side=\"left\"/>"), false, |l| {
        let g = gaps_along(l.route_areas()[0], &by_tag(l, "shed"));
        assert_eq!((g[0], g[3]), (2, 2), "{g:?}");
        assert!((g[1] - g[2]).abs() <= 1 && g[1] > 10, "{g:?}");
    });
    with_layout(&src(""), false, |l| {
        let g = gaps_along(l.route_areas()[0], &by_tag(l, "shed"));
        assert_eq!((g[0], g[2]), (2, 2), "{g:?}");
    });
}

#[test]
fn weighted_things_grow_along_the_road_in_proportion() {
    // Three hills on one side: weights 1 and 3 share the spare length, the unweighted one
    // keeps its size (it is the natural size of all three).
    let src = "component m() { <map title=\"t\">\
        <area length={120}>\
        <hill side=\"left\" rise={2} weight={1}><post/></hill>\
        <hill side=\"left\" rise={2}><post/></hill>\
        <hill side=\"left\" rise={2} weight={3}><post/></hill>\
        </area>\
        <area length={20}/>\
        </map> }";
    with_layout(src, false, |l| {
        let hills = by_tag(l, "hill");
        assert_eq!(hills.len(), 3);
        let natural = hills[1].size.w;
        let (g1, g3) = (hills[0].size.w - natural, hills[2].size.w - natural);
        assert!(g1 > 0, "the weighted hill didn't grow");
        assert!((g3 - 3 * g1).abs() <= 2, "growth {g1} and {g3} not 1:3");
        assert_eq!(hills[0].size.d, hills[1].size.d, "only along the road");
        // The weighted ones took all the spare length: only the usual gaps are left.
        let area = l.route_areas()[0];
        let used: i32 = hills.iter().map(|h| h.size.w).sum::<i32>() + 2 * 2 + 2 * 2;
        assert_eq!(used, area.size.w, "the area is {} long", area.size.w);
    });
}

#[test]
fn gaps_are_even_over_the_whole_road_of_a_turned_area() {
    // Four sheds, one before a turn and three after it (and the other way round): the gap
    // over the turn is as long as the others, and nothing is free at the road's ends.
    let shed = "<shed side=\"left\"/>";
    for (before, after) in [(1, 3), (3, 1), (2, 2)] {
        let src = format!(
            "component m() {{ <map title=\"t\"><area length={{200}}>{}<turn dir=\"right\"/>{}</area></map> }}",
            shed.repeat(before),
            shed.repeat(after)
        );
        with_layout(&src, false, |l| {
            let area = l.route_areas()[0];
            assert_connected(&area.road);
            let len = area.road.len() as i32;
            assert!((len - 200).abs() <= 10, "the road is {len} long");
            // Where along the road each shed's middle is.
            let mut at: Vec<i32> = by_tag(l, "shed")
                .iter()
                .map(|p| {
                    let (x, z) = (p.min.x + p.size.w / 2, p.min.z + p.size.d / 2);
                    (0..area.road.len())
                        .min_by_key(|&k| {
                            let r = area.road[k];
                            (r.x - x).pow(2) + (r.z - z).pow(2)
                        })
                        .unwrap() as i32
                })
                .collect();
            at.sort_unstable();
            let steps: Vec<i32> = at.windows(2).map(|w| w[1] - w[0]).collect();
            let (lo, hi) = (*steps.iter().min().unwrap(), *steps.iter().max().unwrap());
            // (The road's cells cut the curve's corners, and it winds.)
            assert!(hi - lo <= 12, "{before} + {after}: uneven steps {steps:?}");
            assert!(lo > 40, "{before} + {after}: {steps:?}");
            assert!(at[0] < 12 && len - at[3] < 12, "free ends: {at:?} of {len}");
        });
    }
}

#[test]
fn a_width_a_road_cant_have_is_an_error_saying_which_it_can() {
    for n in [-3, 0, 2, 4, 9] {
        let src = format!(
            "style s {{ road.width: {n} + 0 }}\n\
             component m() {{ <map title=\"t\">\
             <area style={{s}}><post/></area><area style={{s}}><post/></area></map> }}"
        );
        with_layout(&src, true, |l| {
            let errors: Vec<&Diagnostic> = l.diagnostics.iter().filter(|d| d.is_error()).collect();
            assert_eq!(errors.len(), 1, "once, where it is written: {errors:?}");
            assert_eq!(
                errors[0].message,
                format!("a road can't be {n} blocks wide: `road.width` is 1, 3, 5 or 7")
            );
            assert!(errors[0].notes[0].contains("odd"), "{:?}", errors[0].notes);
        });
    }
}

#[test]
fn what_stands_beside_a_road_starts_beside_its_edge() {
    for (w, half) in [(1, 0), (3, 1), (5, 2), (7, 3)] {
        let src = format!(
            "component m() {{ <map title=\"t\" road.width={{{w}}}><area>\
             <shed side=\"left\"/><shed side=\"right\"/><post/><post/><post at=\"center\"/>\
             </area></map> }}"
        );
        with_layout(&src, false, |l| {
            let area = l.route_areas()[0];
            assert!(area.reach.iter().all(|r| r.width.paved == half));
            for p in l.leaves() {
                let m = p.max();
                let off = area
                    .road
                    .iter()
                    .map(|c| {
                        let dx = (p.min.x - c.x).max(c.x - m.x).max(0);
                        let dz = (p.min.z - c.z).max(c.z - m.z).max(0);
                        dx.max(dz)
                    })
                    .min()
                    .expect("a road");
                assert!(off > half, "{w} wide: {} is {off} from its middle", p.path);
            }
        });
    }
}

/// Side paths keep their own width (one or two blocks, unevenly) where nobody sets one, and
/// take `road.width` where it is set on them or on anything round them.
#[test]
fn a_side_path_takes_the_width_set_for_it() {
    let map = |area: &str, side: &str| {
        format!(
            "component m() {{ <map title=\"t\"><area length={{40}} {area}>\
             <area side=\"left\" length={{18}} {side}><post/><post/><chest/></area>\
             </area></map> }}"
        )
    };
    // How many cells wide the path is, row by row, and the main road's paving beside its middle.
    let rows = |src: &str| -> (Vec<usize>, i32) {
        let mut out = Vec::new();
        let mut main = 0;
        with_layout(src, false, |l| {
            main = l.route_areas()[0].reach[0].width.paved;
            let p = *by_tag(l, "area").last().expect("the side path");
            let mut by_z: BTreeMap<i32, std::collections::BTreeSet<i32>> = BTreeMap::new();
            for c in &p.road {
                by_z.entry(c.z).or_default().insert(c.x);
            }
            out = by_z.values().map(|x| x.len()).collect();
            // Nothing beside it stands on it.
            for post in by_tag(l, "post") {
                assert!(p.road.iter().all(|c| !post.contains_xz(c.x, c.z)));
            }
            // Joined to the road over its whole width.
            let paving = p.path.child("path");
            let pv = l.root.walk().into_iter().find(|q| q.path == paving);
            let Some(Thing::Paving(pv)) = pv.map(|q| &q.thing) else {
                panic!("a paving")
            };
            let end = pv.streets.iter().map(|c| c.1).max().expect("cells");
            let wide = pv.streets.iter().filter(|c| c.1 == end).count();
            assert!(wide >= out.iter().copied().min().unwrap_or(1), "{wide}");
        });
        (out, main)
    };
    let (own, main) = rows(&map("", ""));
    assert_eq!(main, 1);
    assert!(own.iter().all(|n| (1..=3).contains(n)) && own.contains(&1) && own.contains(&2));
    for (area, side, want, main_want) in [
        ("", "road.width={1}", 1, 1),
        ("", "road.width={5}", 5, 1),
        ("road.width={5}", "", 5, 2),
        ("road.width={7}", "road.width={3}", 3, 3),
    ] {
        let (got, main) = rows(&map(area, side));
        assert_eq!(main, main_want, "{area:?} {side:?}");
        // (A block more where it steps sideways.)
        assert!(
            got.iter().all(|n| *n == want || *n == want + 1),
            "{area:?} {side:?}: {got:?}"
        );
    }
}
