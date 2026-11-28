//! Named spots: an area's `road_entry` / `road_exit`, `facing` a spot, built-in names that
//! the parent doesn't offer, and reserved mark names. Positions come from the layout under
//! test (CLAUDE.md rule 7).

use super::turn_tests::{HUT, block_at, errors, node, with_world};
use super::*;
use crate::check::check_str;

/// A 3 x 2 build (not square, so it never turns a quarter in place).
const KIOSK: &str = "component kiosk() -> Prop { fn build(box: Box) {\n\
    for x in 0..3 { for z in 0..2 { box.set(x, 0, z, \"oak_planks\"); } }\n\
} }\n";

/// The unit step (x, z) a placed thing's front points along.
fn front(t: Turn) -> (i32, i32) {
    match t.dir("north") {
        "north" => (0, -1),
        "east" => (1, 0),
        "south" => (0, 1),
        _ => (-1, 0),
    }
}

#[test]
fn road_entry_and_road_exit_are_the_ends_of_an_areas_road() {
    for len in ["", " length={60}"] {
        let src = format!(
            "{KIOSK}component m() {{ <map title=\"t\"><area{len}>\
             <kiosk side=\"left\"/><kiosk at=\"road_exit\"/><kiosk side=\"right\"/>\
             <kiosk at=\"road_entry\"/><kiosk at=\"road_exit\" side=\"right\"/>\
             </area></map> }}"
        );
        with_world(&src, 0, |l, _, _| {
            assert!(errors(l).is_empty(), "{:?}", errors(l));
            let area = l.route_areas()[0];
            let road_z = area.road[0].z;
            let (entry, exit, exit_right) = (
                node(l, "area/kiosk#4"),
                node(l, "area/kiosk#2"),
                node(l, "area/kiosk#5"),
            );
            let others = [node(l, "area/kiosk"), node(l, "area/kiosk#3")];
            // Across the road (it spans it, turned to face whoever arrives), unless `side`.
            for k in [entry, exit] {
                assert_eq!(k.turn, Turn::CCW, "{}", k.path);
                assert!((k.min.z..=k.max().z).contains(&road_z), "{}", k.path);
            }
            assert!(exit_right.min.z > road_z, "`side` still picks the lane");
            // The entry comes first, the exits last, at the very end of the area.
            for o in others {
                assert!(entry.max().x < o.min.x, "entry before {}", o.path);
                assert!(exit.min.x > o.max().x, "exit after {}", o.path);
            }
            assert!(exit_right.min.x > exit.max().x, "exits keep their order");
            assert!(area.max().x - exit_right.max().x <= 2, "{len}");
            assert!(entry.min.x - area.min.x <= 2);
        });
    }
}

#[test]
fn facing_a_spot_turns_toward_it() {
    let src = format!(
        "{HUT}component m() {{ <map title=\"t\"><area>\
         <villager side=\"left\" facing=\"road_exit\"/>\
         <chest side=\"right\" facing=\"road_entry\"/>\
         <hut side=\"left\"/><villager side=\"right\" facing=\"porch\"/>\
         <group layout=\"grid\" side=\"right\"><stone/><stone/><stone/><barrel facing=\"center\"/><stone/><stone/></group>\
         </area></map> }}"
    );
    with_world(&src, 0, |l, r, _| {
        assert!(errors(l).is_empty(), "{:?}", errors(l));
        // Towards the east end of the road: front east.
        let v = node(l, "area/villager");
        assert_eq!(v.turn, Turn::CW);
        let yaw = r
            .world
            .chunks()
            .flat_map(|(_, c)| c.entities())
            .find(|e| e.pos[0].floor() as i32 == v.min.x && e.pos[2].floor() as i32 == v.min.z)
            .map(|e| e.yaw)
            .expect("villager drawn");
        assert_eq!(yaw, Turn::CW.yaw());
        // Towards the west end (and the road, which is nearer): a chest's front is its
        // `facing`.
        let c = node(l, "area/chest");
        let (fx, fz) = front(c.turn);
        let entry = l.route_areas()[0].road[0];
        assert!(fx * (entry.x - c.min.x) + fz * (entry.z - c.min.z) > 0);
        let want = match c.turn.dir("north") {
            "north" => "minecraft:chest".to_string(),
            d => format!("minecraft:chest[facing={d}]"),
        };
        assert_eq!(block_at(r, c.min), want);
        // Towards a mark of a sibling build.
        let built = l
            .root
            .walk()
            .into_iter()
            .find(|p| p.thing == Thing::Built)
            .unwrap();
        let porch = r.marks[&(built.path.clone(), "porch".to_string())];
        let v2 = node(l, "area/villager#2");
        let (fx, fz) = front(v2.turn);
        assert!(
            fx * (porch.x - v2.min.x) + fz * (porch.z - v2.min.z) > 0,
            "faces the porch: {:?} from {:?}",
            porch,
            v2.min
        );
        // Towards the middle of its group.
        let g = node(l, "area/group");
        let b = node(l, "group/barrel");
        let (fx, fz) = front(b.turn);
        let (cx2, cz2) = (g.min.x + g.max().x + 1, g.min.z + g.max().z + 1);
        let (bx2, bz2) = (2 * b.min.x + 1, 2 * b.min.z + 1);
        assert!(
            fx * (cx2 - bx2) + fz * (cz2 - bz2) > 0,
            "faces the group's middle"
        );
    });
}

#[test]
fn unknown_and_unusable_spots_say_what_is_offered() {
    // `facing` an unknown spot: an error listing the directions and the spots here.
    let src = format!(
        "{HUT}component m() {{ <map title=\"t\"><area><hut side=\"left\"/><stone facing=\"altar\"/></area></map> }}"
    );
    with_world(&src, 0, |l, _, _| {
        let d = l
            .diagnostics
            .iter()
            .find(|d| d.message.contains("no spot `altar` here for `facing`"))
            .expect("an error");
        assert!(d.is_error());
        let notes = format!("{:?}", d.notes);
        for want in [
            "`road`",
            "`west`",
            "`center`",
            "`road_exit`",
            "`porch`",
            "`hearth`",
        ] {
            assert!(notes.contains(want), "{want}: {notes}");
        }
    });
    // `edge` is a stretch, not a point; `wall` isn't a spot of an area: warnings.
    let src = "component m() { <map title=\"t\"><area><stone facing=\"edge\"/><chest at=\"wall\"/></area></map> }";
    with_world(src, 0, |l, _, _| {
        assert!(errors(l).is_empty(), "{:?}", errors(l));
        let msgs: Vec<&str> = l.diagnostics.iter().map(|d| d.message.as_str()).collect();
        assert!(
            msgs.iter()
                .any(|m| m.contains("`edge` is a stretch of `area`, not a point")),
            "{msgs:?}"
        );
        let wall = l
            .diagnostics
            .iter()
            .find(|d| d.message.contains("`area` has no spot `wall`"))
            .expect("a warning");
        let notes = format!("{:?}", wall.notes);
        assert!(
            notes.contains("`road_exit`") && notes.contains("`anchor` layout"),
            "{notes}"
        );
        node(l, "area/chest");
    });
    // Unknown marks list the built-in spots too.
    let src = format!(
        "{HUT}component m() {{ <map title=\"t\"><area><hut/><villager at=\"bed\"/></area></map> }}"
    );
    with_world(&src, 0, |l, _, _| {
        let d = l
            .diagnostics
            .iter()
            .find(|d| d.message.contains("no spot `bed`"))
            .expect("an error");
        let notes = format!("{:?}", d.notes);
        assert!(notes.contains("`center`"), "{notes}");
    });
}

#[test]
fn placeholders_warn_once_about_the_spots_named_inside() {
    let src = "component m() { <map title=\"t\"><area>\
               <plaza><stone at=\"center\"/><bench at=\"edge\" facing=\"center\"/><stone at=\"edge\"/></plaza>\
               <plaza><stone at=\"center\"/></plaza>\
               </area></map> }";
    with_world(src, 0, |l, _, _| {
        assert!(errors(l).is_empty(), "{:?}", errors(l));
        let w: Vec<&Diagnostic> = l
            .diagnostics
            .iter()
            .filter(|d| d.message.contains("`plaza` is a placeholder"))
            .collect();
        assert_eq!(w.len(), 1, "{w:?}");
        assert!(
            w[0].message.contains("`center`, `edge`"),
            "{}",
            w[0].message
        );
        node(l, "plaza/bench/marker");
    });
}

#[test]
fn marks_cant_use_reserved_spot_names() {
    let src = "component k() -> Prop { fn build(box: Box) { box.set(0, 0, 0, \"stone\"); box.mark(\"center\", 0, 1, 0); } }\n\
               component m() { <map title=\"t\"><area><k/></area></map> }";
    let checked = check_str(src);
    assert_eq!(checked.errors(), 0);
    let exp = crate::expand::expand_map(&checked, 0);
    let root = exp.root.expect("map");
    let initial = Initial::new(&root);
    let builds = crate::build::run(&checked, exp.bags, &root, &initial);
    let errs: Vec<&Diagnostic> = builds.diagnostics.iter().filter(|d| d.is_error()).collect();
    assert_eq!(errs.len(), 1, "{errs:?}");
    assert!(
        errs[0]
            .message
            .contains("`center` is a reserved spot name: a mark can't use it"),
        "{}",
        errs[0].message
    );
    let notes = format!("{:?}", errs[0].notes);
    assert!(
        notes.contains("`center`, `edge`, `corner`, `road_entry`, `road_exit`, `wall`"),
        "{notes}"
    );
}

#[test]
fn marks_cant_use_facing_directions() {
    for dir in crate::layout::spots::DIRECTIONS {
        let src = format!(
            "component k() -> Prop {{ fn build(box: Box) {{ box.set(0, 0, 0, \"stone\"); box.mark(\"{dir}\", 0, 1, 0); }} }}\n\
             component m() {{ <map title=\"t\"><area><k/></area></map> }}"
        );
        let checked = check_str(&src);
        assert_eq!(checked.errors(), 0);
        let exp = crate::expand::expand_map(&checked, 0);
        let root = exp.root.expect("map");
        let initial = Initial::new(&root);
        let builds = crate::build::run(&checked, exp.bags, &root, &initial);
        let errs: Vec<&Diagnostic> = builds.diagnostics.iter().filter(|d| d.is_error()).collect();
        assert_eq!(errs.len(), 1, "{dir}: {errs:?}");
        assert!(
            errs[0].message.contains(&format!(
                "`{dir}` is a `facing` direction: a mark can't use it"
            )),
            "{}",
            errs[0].message
        );
        let notes = format!("{:?}", errs[0].notes);
        assert!(
            notes.contains("`road`, `away`, `north`, `east`, `south`, `west`"),
            "{notes}"
        );
    }
}
