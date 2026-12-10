//! Layout tests: properties (no overlaps, route order, sides, the road never crossing itself,
//! fitting errors), determinism, and stability when one element is edited. Positions always
//! come from the layout under test, never from constants (CLAUDE.md rule 7).

use super::ground::FlatGround;
use super::*;
use crate::check::check_str;
use crate::syntax::diag::Severity;

/// One placed node, owned (so tests can compare layouts of different sources).
#[derive(Clone, PartialEq, Debug)]
struct Spot {
    path: String,
    thing: Thing,
    min: BlockPos,
    max: BlockPos,
}

struct Laid {
    spots: Vec<Spot>,
    /// The map's road and each route area's (path, min, max, road z).
    road: Vec<BlockPos>,
    areas: Vec<(String, BlockPos, BlockPos)>,
    spawn: BlockPos,
    diags: Vec<Diagnostic>,
}

impl Laid {
    fn spot(&self, suffix: &str) -> &Spot {
        self.spots
            .iter()
            .find(|s| s.path.ends_with(suffix))
            .unwrap_or_else(|| panic!("no node ending in {suffix}: {:#?}", self.spots))
    }

    fn leaves(&self) -> Vec<&Spot> {
        self.spots.iter().filter(|s| s.thing.is_leaf()).collect()
    }

    fn errors(&self) -> Vec<String> {
        self.diags
            .iter()
            .filter(|d| d.severity == Severity::Error)
            .map(|d| d.message.clone())
            .collect()
    }
}

fn lay(src: &str, seed: u64) -> Laid {
    let checked = check_str(src);
    assert_eq!(
        checked.errors(),
        0,
        "{}",
        checked.program.render_diagnostics()
    );
    let mut exp = crate::expand::expand_map(&checked, seed);
    assert_eq!(exp.errors(), 0, "{:?}", exp.diagnostics);
    let root = exp.root.expect("map");
    let initial = Initial::new(&root);
    let builds = crate::build::run(&checked, &mut exp.builder, &root, &initial);
    assert_eq!(builds.errors(), 0, "{:?}", builds.diagnostics);
    let l = layout(&root, &builds, &initial, &FlatGround, seed).expect("a map");
    Laid {
        spots: l
            .root
            .walk()
            .into_iter()
            .map(|p| Spot {
                path: p.path.to_string(),
                thing: p.thing.clone(),
                min: p.min,
                max: p.max(),
            })
            .collect(),
        road: l.root.road.clone(),
        areas: l
            .route_areas()
            .into_iter()
            .map(|a| (a.path.to_string(), a.min, a.max()))
            .collect(),
        spawn: l.spawn,
        diags: l.diagnostics,
    }
}

fn overlaps(a: &Spot, b: &Spot) -> bool {
    a.min.x <= b.max.x
        && b.min.x <= a.max.x
        && a.min.z <= b.max.z
        && b.min.z <= a.max.z
        && a.min.y <= b.max.y
        && b.min.y <= a.max.y
}

fn assert_no_overlaps(l: &Laid) {
    let leaves = l.leaves();
    for (i, a) in leaves.iter().enumerate() {
        for b in &leaves[i + 1..] {
            assert!(!overlaps(a, b), "{} overlaps {}", a.path, b.path);
        }
    }
}

const POST: &str = "component post(h: int = 2~4) -> Prop { fn build(box: Box) { \
    for y in 0..h { box.set(0, y, 0, \"oak_fence\"); } box.set(0, h, 0, \"lantern\"); } }\n";

/// A map of two areas: one with sided things and scattered props, one with a build prop.
fn two_areas(extra: &str) -> String {
    format!(
        "{POST}component m() {{ <map title=\"t\">\n\
         <area>\n\
           <post side=\"left\"/> <hay_block side=\"right\"/> <post side=\"left\"/> <stone side=\"center\"/>\n\
           <chest/> <barrel/> <hay_block/> <cobweb/> {extra}\n\
         </area>\n\
         <area length={{20}}> <post/> <group layout=\"grid\"> <stone/> <stone/> <stone/> <stone/> </group> </area>\n\
         </map> }}"
    )
}

#[test]
fn nothing_overlaps_and_everything_is_inside_its_area() {
    for seed in 0..4 {
        let l = lay(&two_areas(""), seed);
        assert!(l.errors().is_empty(), "{:?}", l.errors());
        assert_no_overlaps(&l);
        for leaf in l.leaves() {
            let area = l
                .areas
                .iter()
                .find(|(p, _, _)| leaf.path.starts_with(&format!("{p}/")))
                .expect("every leaf is in an area");
            assert!(
                leaf.min.x >= area.1.x && leaf.max.x <= area.2.x,
                "{}",
                leaf.path
            );
            assert!(
                leaf.min.z >= area.1.z && leaf.max.z <= area.2.z,
                "{}",
                leaf.path
            );
        }
    }
}

#[test]
fn areas_follow_the_route_in_order_and_the_road_never_crosses_itself() {
    let l = lay(&two_areas(""), 0);
    let (a, b) = (&l.areas[0], &l.areas[1]);
    assert!(a.2.x < b.1.x, "the second area starts after the first ends");
    assert_eq!(
        b.2.x - b.1.x + 1,
        20,
        "`length` is the area's extent along the road"
    );
    // The road advances one column at a time, eastwards: it can't cross itself.
    for w in l.road.windows(2) {
        assert_eq!(w[1].x, w[0].x + 1, "{:?}", w);
    }
    assert_eq!(l.spawn, l.road[0], "spawn is at the start of the route");
}

#[test]
fn sided_children_keep_their_order_and_sides() {
    let l = lay(&two_areas(""), 0);
    let area = &l.areas[0];
    let road_z = l
        .road
        .iter()
        .find(|p| p.x == area.1.x)
        .expect("road through the area")
        .z;
    let (p1, hay, p2, stone) = (
        l.spot("area/post"),
        l.spot("area/hay_block"),
        l.spot("area/post#2"),
        l.spot("area/stone"),
    );
    assert!(
        p1.max.z < road_z - ROAD_HALF && p2.max.z < road_z - ROAD_HALF,
        "left is north of the road"
    );
    assert!(hay.min.z > road_z + ROAD_HALF, "right is south of the road");
    assert!(
        stone.min.z <= road_z && stone.max.z >= road_z,
        "center is on the road"
    );
    // Source order is route order.
    assert!(p1.min.x <= hay.min.x && hay.min.x <= p2.min.x && p2.min.x <= stone.min.x);
    assert!(p1.max.x < p2.min.x, "same side: one after the other");
}

#[test]
fn scattered_props_stay_off_the_road() {
    for seed in 0..4 {
        let l = lay(&two_areas(""), seed);
        for name in [
            "area/chest",
            "area/barrel",
            "area/hay_block#2",
            "area/cobweb",
        ] {
            let s = l.spot(name);
            let road_z = l.road.iter().find(|p| p.x == s.min.x).unwrap().z;
            assert!(
                s.max.z < road_z - ROAD_HALF || s.min.z > road_z + ROAD_HALF,
                "{name} at {:?} is on the road (z {road_z})",
                s.min
            );
        }
    }
}

#[test]
fn build_props_are_measured_from_their_blocks() {
    let l = lay(&two_areas(""), 0);
    let post = l.spot("area#2/post");
    assert_eq!(post.thing, Thing::Built);
    let h = post.max.y - post.min.y; // fence blocks 0..h, lantern at h
    assert!((2..=4).contains(&h), "height {h}");
    assert_eq!(
        (post.min.x, post.min.z),
        (post.max.x, post.max.z),
        "one column"
    );
    assert_eq!(post.min.y, l.spawn.y, "stands on the ground");
}

#[test]
fn layout_is_deterministic_and_seeded() {
    let a = lay(&two_areas(""), 5);
    let b = lay(&two_areas(""), 5);
    assert_eq!(a.spots, b.spots);
    let differs = (6..10).any(|s| lay(&two_areas(""), s).spots != a.spots);
    assert!(differs, "the seed moves something");
}

#[test]
fn editing_one_element_leaves_the_others_in_place() {
    // Same size, different block: nothing else moves (draws are keyed by path, not order).
    let a = lay(&two_areas("<oak_log/>"), 3);
    let b = lay(&two_areas("<birch_log/>"), 3);
    let others = |l: &Laid| {
        l.spots
            .iter()
            .filter(|s| !s.path.ends_with("oak_log") && !s.path.ends_with("birch_log"))
            .cloned()
            .collect::<Vec<_>>()
    };
    assert_eq!(others(&a), others(&b));
}

#[test]
fn too_short_areas_say_how_much_is_missing() {
    let src = "component m() { <map title=\"t\"><area length={6}>\
               <hay_block side=\"left\"/><hay_block side=\"left\"/><hay_block side=\"left\"/>\
               </area></map> }";
    let l = lay(src, 0);
    let e = l.errors();
    assert_eq!(e.len(), 1, "{e:?}");
    // Margins 2 + 2, three blocks with gaps of 2: 11 blocks.
    assert!(
        e[0].contains("need 11 blocks") && e[0].contains("5 missing"),
        "{}",
        e[0]
    );
    assert_no_overlaps(&l);
}

#[test]
fn placeholders_are_markers_and_their_misfits_are_warnings() {
    let src = "component m() { <map title=\"t\"><area length={6}>\
               <well side=\"left\"/><tower side=\"left\"><stone/><stone/></tower><milestone side=\"left\">\"East\"</milestone>\
               </area></map> }";
    let checked = check_str(src);
    assert_eq!(
        checked.errors(),
        0,
        "{}",
        checked.program.render_diagnostics()
    );
    let l = lay(src, 0);
    assert!(l.errors().is_empty(), "{:?}", l.errors());
    assert!(l.diags.iter().any(|d| d.message.contains("missing")));
    let well = l.spot("area/well/marker");
    assert_eq!(
        well.thing,
        Thing::Marker {
            name: "well".into(),
            lines: vec![]
        }
    );
    let tower = l.spot("area/tower");
    assert_eq!(
        tower.thing,
        Thing::Reserved {
            name: "tower".into()
        }
    );
    let inside = l.spot("tower/stone");
    assert!(
        inside.min.x > tower.min.x && inside.max.x < tower.max.x,
        "inside, off the outline"
    );
    match &l.spot("milestone/marker").thing {
        Thing::Marker { lines, .. } => assert_eq!(lines, &["East".to_string()]),
        t => panic!("{t:?}"),
    }
    assert_no_overlaps(&l);
}

#[test]
fn reactive_ifs_lay_out_their_initial_case() {
    let src = "component m() { <map title=\"t\"><area>\
               {% if lit %}<lantern/>{% else %}<soul_lantern/>{% endif %}\
               </area></map> state lit: bool = false; }";
    let l = lay(src, 0);
    assert!(l.spots.iter().any(|s| s.path.ends_with("soul_lantern")));
    assert!(!l.spots.iter().any(|s| s.path.ends_with("/lantern")));
}

#[test]
fn grid_and_stack_groups() {
    let src = "component m() { <map title=\"t\"><area>\
               <group layout=\"grid\" side=\"right\"><stone/><stone/><stone/><stone/><stone/></group>\
               <group layout=\"stack\" side=\"left\"><stone/><dirt/><sand/></group>\
               </area></map> }";
    let l = lay(src, 0);
    assert_no_overlaps(&l);
    let (a, b, c) = (
        l.spot("group#2/stone"),
        l.spot("group#2/dirt"),
        l.spot("group#2/sand"),
    );
    assert_eq!((b.min.x, b.min.z, b.min.y), (a.min.x, a.min.z, a.min.y + 1));
    assert_eq!(c.min.y, a.min.y + 2);
    // A 3-column grid (on the right, so not turned): the fourth stone starts the second row.
    let (g1, g4) = (l.spot("group/stone"), l.spot("group/stone#4"));
    assert_eq!(g1.min.x, g4.min.x);
    assert!(g4.min.z > g1.min.z);
}

/// An `<area>` inside an area is a side path (docs/LAYOUT.md, "Side paths"): a winding path
/// heading away from the road on its side, joined to the road, its things beside it and the
/// last one at its end.
#[test]
fn an_area_inside_an_area_is_a_side_path_away_from_the_road() {
    let src = format!(
        "{POST}component m() {{ <map title=\"t\"><area length={{60}}>\
         <area side=\"left\" length={{18}}><post/><post/><chest/></area>\
         <area side=\"right\" length={{12}}><barrel/></area>\
         </area></map> }}"
    );
    for seed in 0..4 {
        let checked = check_str(&src);
        let mut exp = crate::expand::expand_map(&checked, seed);
        let root = exp.root.expect("map");
        let initial = Initial::new(&root);
        let builds = crate::build::run(&checked, &mut exp.builder, &root, &initial);
        let l = layout(&root, &builds, &initial, &FlatGround, seed).expect("a map");
        assert!(l.diagnostics.iter().all(|d| d.severity != Severity::Error));
        let all = l.root.walk();
        let main = all
            .iter()
            .find(|p| p.path.to_string().ends_with("map/area"))
            .expect("the area");
        let road_z = |x: i32| main.road.iter().find(|q| q.x == x).map(|q| q.z);
        for (side, last) in [("map/area/area", "chest"), ("map/area/area#2", "barrel")] {
            let sp = all
                .iter()
                .find(|p| p.path.to_string().ends_with(side))
                .expect("the side area");
            assert!(!sp.road.is_empty());
            // It heads away from the road: on its side, ever further from it.
            let off = |q: &BlockPos| road_z(q.x).map_or(0, |z| q.z - z);
            let north = side.ends_with("area/area");
            let far = sp.road.iter().map(|q| off(q).abs()).max().unwrap();
            let near = sp.road.iter().map(|q| off(q).abs()).min().unwrap();
            assert!(far >= near + 5, "{side}: from {near} to {far} off the road");
            assert!(
                sp.road.iter().all(|q| (off(q) < 0) == north),
                "{side}: on its side"
            );
            // Joined: the drawn path reaches the road.
            let paving = all
                .iter()
                .find(|p| p.path == sp.path.child("path"))
                .expect("its path is drawn");
            let Thing::Paving(pv) = &paving.thing else {
                panic!("a paving")
            };
            assert!(
                pv.streets.iter().any(|&(x, z)| {
                    let (wx, wz) = (paving.min.x + x, paving.min.z + z);
                    road_z(wx).is_some_and(|rz| (wz - rz).abs() == ROAD_HALF + 1)
                }),
                "{side}: the path meets the road"
            );
            // The last thing stands at its far end.
            let end = all
                .iter()
                .find(|p| p.path.to_string().ends_with(&format!("{side}/{last}")))
                .expect("the last thing");
            let tip = sp.road.iter().max_by_key(|q| off(q).abs()).unwrap();
            let d = (end.min.x - tip.x).abs() + (end.min.z - tip.z).abs();
            assert!(
                d <= 3,
                "{side}: the {last} is at the end of the path ({d} away)"
            );
        }
    }
}

/// An overlay grid balances its rows: six things on a wide plot are 3 + 3, not 4 + 2 (user
/// play-test: the dead orchard), and a shorter last row still spreads over the whole width.
#[test]
fn an_overlay_grid_balances_its_rows() {
    let plot = "component plot(layout: Layout = Layout.room, children: [Prop] = []) {\
                <group layout={layout}>{children}</group>\
                fn build(box: Box) { for x in 0..34 { box.set(x, 0, 0, \"oak_fence\"); \
                box.set(x, 0, 17, \"oak_fence\"); } } }";
    for (n, want) in [(6, [3, 3].as_slice()), (5, [3, 2].as_slice())] {
        let stones = "<stone/>".repeat(n);
        let src = format!(
            "{plot}component m() {{ <map title=\"t\"><area>\
             <plot layout=\"overlay\" side=\"right\"><group layout=\"grid\">{stones}</group></plot>\
             </area></map> }}"
        );
        let l = lay(&src, 0);
        let mut zs: Vec<i32> = l
            .spots
            .iter()
            .filter(|s| s.path.to_string().contains("plot/group/group/stone"))
            .map(|s| s.min.z)
            .collect();
        assert_eq!(
            zs.len(),
            n,
            "{:?}",
            l.spots
                .iter()
                .map(|s| s.path.to_string())
                .collect::<Vec<_>>()
        );
        zs.sort();
        let mut rows: Vec<usize> = Vec::new();
        let mut last = i32::MIN;
        for z in zs {
            if z > last + 2 {
                rows.push(0);
            }
            *rows.last_mut().unwrap() += 1;
            last = z;
        }
        assert_eq!(rows, want, "{n} things");
    }
}

#[test]
fn a_component_rooted_in_a_contents_group_spills_into_its_parent() {
    // `pair` is a group of two posts: they join the area's road one after the other, on the
    // side the component says (its placement attributes are their defaults), instead of being
    // packed into one container.
    let src = format!(
        "{POST}component pair() {{ <group> <post/> <post/> </group> }}\n\
         component m() {{ <map title=\"t\"> <area length={{40}}> <pair side=\"right\"/> </area> </map> }}"
    );
    let l = lay(&src, 0);
    assert!(l.errors().is_empty(), "{:?}", l.errors());
    assert!(
        !l.spots.iter().any(|s| s.path.ends_with("area/pair")),
        "the component leaves no container of its own"
    );
    let (a, b) = (l.spot("pair/group/post"), l.spot("pair/group/post#2"));
    let road_z = |x: i32| l.road.iter().find(|p| p.x == x).expect("road").z;
    for p in [a, b] {
        assert!(
            p.min.z > road_z(p.min.x) + ROAD_HALF,
            "{} is right of the road",
            p.path
        );
    }
    assert!(a.max.x < b.min.x, "one after the other along the road");
}

#[test]
fn a_sea_stack_stands_its_gap_from_the_road_all_round() {
    // The strait between a sea stack and the road is its bridge's span wide on every side
    // facing the road, also where the road slants past its corners (the Lamplighter at seeds
    // 2 and 15: the road came within a few blocks of the stack just past its end, and the
    // stack's foot joined it to the road).
    let src = "component m() { <map title=\"t\" edge=\"sea\"> <shore sea=\"right\"> \
        <area length={90}> <sea_stack height={10} side=\"right\" size={14x14}/> </area> \
        </shore> </map> }";
    let gap = crate::terrain::shape::stack_gap(10);
    for seed in 0..12 {
        let l = lay(src, seed);
        assert!(l.errors().is_empty(), "{:?}", l.errors());
        let st = l.spot("area/sea_stack");
        for p in &l.road {
            let dx = (st.min.x - p.x).max(p.x - st.max.x).max(0);
            let dz = (st.min.z - p.z).max(p.z - st.max.z).max(0);
            assert!(
                dx.max(dz) > gap,
                "seed {seed}: the road at ({}, {}) is {} from the stack ({:?} .. {:?}), its gap {gap}",
                p.x,
                p.z,
                dx.max(dz),
                st.min,
                st.max
            );
        }
    }
}

#[test]
fn what_stands_on_a_route_group_stands_on_the_road() {
    // A `<group layout="route">` on the road (the lamplighter's hall: its floor on the road,
    // side areas beside it) runs its own road straight along its parent's: the floor's middle
    // row is the road's, however deep the side areas on either side are (its own road bent,
    // and the floor stood up to a few blocks off the road, past its doorways' frame).
    let src = "component floor() -> Prop { fn build(box: Box) { \
        for x in 0..13 { for z in 0..15 { box.set(x, -1, z, \"stone\"); } } } }\n\
        component shed(w: int = 6, d: int = 4) -> Prop { fn build(box: Box) { \
        for x in 0..w { for z in 0..d { box.set(x, 0, z, \"oak_planks\"); } } } }\n\
        component m() { <map title=\"t\"> <area underground length={70}> \
        <group layout=\"route\"> <floor/> \
        <area side=\"left\"><shed w={11} d={9}/></area> \
        <area side=\"left\"><shed w={9} d={7}/></area> \
        <area side=\"right\"><shed w={5} d={3}/></area> \
        </group> </area> </map> }";
    for seed in 0..8 {
        let l = lay(src, seed);
        assert!(l.errors().is_empty(), "{:?}", l.errors());
        let f = l.spot("group/floor");
        let mid = (f.min.z + f.max.z) / 2;
        for x in f.min.x..=f.max.x {
            let on: Vec<i32> = l.road.iter().filter(|p| p.x == x).map(|p| p.z).collect();
            assert!(
                on.iter().all(|&z| z == mid),
                "seed {seed}: the road at x {x} runs at z {on:?}, the floor's middle is {mid}"
            );
        }
    }
}
