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
        <turn dir=\"left\" angle={30}/>\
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
        // South first (players face it: yaw 0), then 30 degrees left of south (south-east),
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
        <area length={40}><shed side=\"right\" w={12} d={14}/> <shed side=\"right\" w={12} d={14}/></area>\
        <turn dir=\"right\"/>\
        <area length={8}/>\
        <turn dir=\"right\"/>\
        <area length={40}><shed side=\"right\" w={12} d={14}/> <shed side=\"right\" w={12} d={14}/></area>\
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
            .fold((0, 0), |(a, b), r| (a.max(r.0), b.max(r.1)));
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
        assert!(sp.min.z > l.root.road[0].z);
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
