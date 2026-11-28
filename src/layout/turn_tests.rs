//! Rotation, marks (`at="hearth"`) and reactive footprints, through layout and realize.
//! Positions come from the layout under test (CLAUDE.md rule 7); the expected block states of
//! turned builds are written out by hand.

use super::ground::FlatGround;
use super::*;
use crate::check::check_str;
use crate::realize::Realized;
use crate::syntax::diag::Severity;

/// Runs the whole pipeline on a one-file program and hands the layout and world to `f`.
pub(super) fn with_world(src: &str, seed: u64, f: impl FnOnce(&Layout<'_>, &Realized, &Builds)) {
    let checked = check_str(src);
    assert_eq!(
        checked.errors(),
        0,
        "{}",
        checked.program.render_diagnostics()
    );
    let exp = crate::expand::expand_map(&checked, seed);
    assert_eq!(exp.errors(), 0, "{:?}", exp.diagnostics);
    let root = exp.root.expect("map");
    let initial = Initial::new(&root);
    let builds = crate::build::run(&checked, exp.bags, &root, &initial);
    assert_eq!(builds.errors(), 0, "{:?}", builds.diagnostics);
    let l = layout(&root, &builds, &initial, &FlatGround, seed).expect("a map");
    let r = crate::realize::realize(&l, &builds, &initial, &FlatGround, "m", "t", seed);
    f(&l, &r, &builds)
}

pub(super) fn node<'a, 't>(l: &'a Layout<'t>, suffix: &str) -> &'a Placed<'t> {
    l.root
        .walk()
        .into_iter()
        .find(|p| p.path.to_string().ends_with(suffix))
        .unwrap_or_else(|| panic!("no node ending in {suffix}"))
}

pub(super) fn block_at(r: &Realized, p: BlockPos) -> String {
    r.world.block_state(r.world.get_block(p)).to_string()
}

pub(super) fn errors(l: &Layout<'_>) -> Vec<String> {
    l.diagnostics
        .iter()
        .filter(|d| d.severity == Severity::Error)
        .map(|d| d.message.clone())
        .collect()
}

/// A 3 x 2 build with states that turn, written facing forward (front at -z), and a mark.
const KIOSK: &str = "component kiosk() -> Prop { fn build(box: Box) {\n\
    box.set(0, 0, 0, \"oak_stairs[facing=north,half=bottom,shape=straight]\");\n\
    box.set(2, 0, 0, \"oak_log[axis=x]\");\n\
    box.set(2, 0, 1, \"chest\");\n\
    box.set(0, 0, 1, \"oak_fence[north=true]\");\n\
    box.mark(\"seat\", 1, 0, 1);\n\
} }\n";

/// The kiosk's blocks (x, z within its footprint) turned by hand.
fn kiosk_by_hand(t: Turn) -> Vec<((i32, i32), &'static str)> {
    match t.n() {
        0 => vec![
            (
                (0, 0),
                "minecraft:oak_stairs[facing=north,half=bottom,shape=straight]",
            ),
            ((2, 0), "minecraft:oak_log[axis=x]"),
            ((2, 1), "minecraft:chest"),
            ((0, 1), "minecraft:oak_fence[north=true]"),
        ],
        // Front south: everything mirrored through the centre; east/west swap too.
        2 => vec![
            (
                (2, 1),
                "minecraft:oak_stairs[facing=south,half=bottom,shape=straight]",
            ),
            ((0, 1), "minecraft:oak_log[axis=x]"),
            ((0, 0), "minecraft:chest[facing=south]"),
            ((2, 0), "minecraft:oak_fence[north=false,south=true]"),
        ],
        // Front west (2 wide, 3 deep): the front-left corner (north-west) is now south-west.
        3 => vec![
            (
                (0, 2),
                "minecraft:oak_stairs[facing=west,half=bottom,shape=straight]",
            ),
            ((0, 0), "minecraft:oak_log[axis=z]"),
            ((1, 0), "minecraft:chest[facing=west]"),
            ((1, 2), "minecraft:oak_fence[north=false,west=true]"),
        ],
        // Front east.
        _ => vec![
            (
                (1, 0),
                "minecraft:oak_stairs[facing=east,half=bottom,shape=straight]",
            ),
            ((1, 2), "minecraft:oak_log[axis=z]"),
            ((0, 2), "minecraft:chest[facing=east]"),
            ((0, 0), "minecraft:oak_fence[east=true,north=false]"),
        ],
    }
}

#[test]
fn builds_turn_to_face_the_road_states_and_marks_included() {
    let src = format!(
        "{KIOSK}component m() {{ <map title=\"t\"><area>\
         <kiosk side=\"right\"/><kiosk side=\"left\"/><kiosk side=\"center\"/>\
         <kiosk side=\"right\" facing=\"east\"/>\
         </area></map> }}"
    );
    with_world(&src, 0, |l, r, _| {
        assert!(errors(l).is_empty(), "{:?}", errors(l));
        let cases = [
            ("area/kiosk", Turn::NONE),
            ("area/kiosk#2", Turn::HALF),
            ("area/kiosk#3", Turn::CCW),
            ("area/kiosk#4", Turn::CW),
        ];
        for (suffix, turn) in cases {
            let p = node(l, suffix);
            assert_eq!(p.turn, turn, "{suffix}");
            assert_eq!((p.size.w, p.size.d), turn.size(3, 2), "{suffix}");
            for ((x, z), want) in kiosk_by_hand(turn) {
                assert_eq!(
                    block_at(r, p.min.offset(x, 0, z)),
                    want,
                    "{suffix} at {x},{z}"
                );
            }
            // The mark turns with the blocks: (1, 1) of the 3 x 2 box.
            let (mx, mz) = turn.cell(1, 1, 3, 2);
            assert_eq!(
                r.marks.get(&(p.path.clone(), "seat".to_string())),
                Some(&p.min.offset(mx, 0, mz)),
                "{suffix}"
            );
        }
    });
}

#[test]
fn loose_props_face_the_road_and_entities_turn_their_heads() {
    let src = "component m() { <map title=\"t\"><area>\
               <chest/><barrel/><furnace/><chest/><villager side=\"left\"/><villager side=\"right\"/>\
               </area></map> }";
    for seed in 0..4 {
        with_world(src, seed, |l, r, _| {
            let road_z = l.root.road[0].z;
            for suffix in ["area/chest", "area/furnace", "area/chest#2"] {
                let p = node(l, suffix);
                let want = if p.min.z < road_z { "south" } else { "north" };
                let b = block_at(r, p.min);
                assert!(
                    b.contains(&format!("facing={want}"))
                        || (want == "north" && !b.contains("facing")),
                    "{suffix}: {b}"
                );
            }
            let yaw = |suffix: &str| {
                let p = node(l, suffix);
                r.world
                    .chunks()
                    .flat_map(|(_, c)| c.entities())
                    .find(|e| {
                        e.pos[0].floor() as i32 == p.min.x && e.pos[2].floor() as i32 == p.min.z
                    })
                    .map(|e| e.yaw)
                    .expect("entity drawn")
            };
            assert_eq!(yaw("area/villager"), 0.0, "north of the road: looks south");
            assert_eq!(
                yaw("area/villager#2"),
                180.0,
                "south of the road: looks north"
            );
        });
    }
}

/// Everything about an item tree that a turn changes.
fn shape(i: &Item<'_>, out: &mut Vec<(String, i32, i32, i32, i32, Turn)>) {
    out.push((i.path.to_string(), 0, 0, i.size.w, i.size.d, i.turn));
    for k in &i.kids {
        let mut sub = Vec::new();
        shape(&k.item, &mut sub);
        sub[0].1 = k.dx;
        sub[0].2 = k.dz;
        out.extend(sub);
    }
}

#[test]
fn four_quarter_turns_are_the_identity_for_a_laid_out_tree() {
    let src = format!(
        "{KIOSK}component m() {{ <map title=\"t\"><area>\
         <group layout=\"grid\" side=\"left\"><kiosk/><stone/><kiosk/><hay_block/><villager/></group>\
         </area></map> }}"
    );
    let checked = check_str(&src);
    let exp = crate::expand::expand_map(&checked, 0);
    let root = exp.root.expect("map");
    let initial = Initial::new(&root);
    let builds = crate::build::run(&checked, exp.bags, &root, &initial);
    let mut m = Measurer {
        attrs: Attrs { initial: &initial },
        builds: &builds,
        rng: Rng::new(0),
        diags: Vec::new(),
        fallbacks: BTreeMap::new(),
        placeholder_spots: BTreeMap::new(),
        warned: Default::default(),
    };
    let group = root
        .walk()
        .into_iter()
        .find(|n| n.kind == Kind::Native("group".into()))
        .unwrap();
    let item = m.items(group).remove(0);
    let mut before = Vec::new();
    shape(&item, &mut before);
    let mut once = Vec::new();
    let item = item.turned(Turn::CW);
    shape(&item, &mut once);
    assert_ne!(before, once, "one turn changes the tree");
    let item = item.turned(Turn::CW).turned(Turn::CW).turned(Turn::CW);
    let mut after = Vec::new();
    shape(&item, &mut after);
    assert_eq!(before, after);
}

pub(super) const HUT: &str = "component hut(children: [Prop | Entity] = []) {\n\
    <group>{children}</group>\n\
    fn build(box: Box) {\n\
        for x in 0..5 { for z in 0..4 { box.set(x, 0, z, \"oak_planks\"); } }\n\
        box.set(1, 1, 3, \"furnace\");\n\
        box.mark(\"hearth\", 1, 1, 2);\n\
        box.mark(\"porch\", 2, 1, 0);\n\
    }\n\
}\n";

#[test]
fn at_names_a_mark_of_the_parent_after_rotation() {
    let src = format!(
        "{HUT}component m() {{ <map title=\"t\"><area>\
         <hut side=\"left\"><villager at=\"hearth\"/></hut>\
         <hut side=\"right\"><villager at=\"hearth\"/><stone/></hut>\
         </area></map> }}"
    );
    with_world(&src, 0, |l, r, _| {
        assert!(errors(l).is_empty(), "{:?}", errors(l));
        for (hut, villager, turn) in [
            ("area/hut", "area/hut/group/villager", Turn::HALF),
            ("area/hut#2", "area/hut#2/group/villager", Turn::NONE),
        ] {
            let built = l
                .root
                .walk()
                .into_iter()
                .find(|p| p.path.to_string().ends_with(hut) && p.thing == Thing::Built)
                .expect("the hut's blocks");
            assert_eq!(built.turn, turn);
            let hearth = r.marks[&(built.path.clone(), "hearth".to_string())];
            let v = node(l, villager);
            assert_eq!(v.min, hearth, "{villager} stands at the hearth");
            assert_eq!(v.at_owner.as_ref(), Some(&built.path));
            let e = r
                .world
                .chunks()
                .flat_map(|(_, c)| c.entities())
                .find(|e| e.pos[0].floor() as i32 == v.min.x && e.pos[2].floor() as i32 == v.min.z)
                .expect("villager drawn");
            assert_eq!(e.yaw, turn.yaw(), "faces the way the hut does");
            // The furnace behind the hearth turned with the hut.
            let f = block_at(
                r,
                hearth.offset(0, 0, if turn == Turn::NONE { 1 } else { -1 }),
            );
            assert!(f.starts_with("minecraft:furnace"), "{f}");
        }
        // The loose stone in the second hut is beside it, not inside.
        let stone = node(l, "hut#2/group/stone");
        let built = l
            .root
            .walk()
            .into_iter()
            .find(|p| p.path.to_string().ends_with("hut#2") && p.thing == Thing::Built)
            .unwrap();
        assert!(!built.contains_xz(stone.min.x, stone.min.z));
    });
}

#[test]
fn at_names_a_mark_of_a_sibling_prop() {
    let src = format!(
        "{HUT}component m() {{ <map title=\"t\"><area>\
         <hut side=\"left\"/><villager at=\"porch\"/>\
         </area></map> }}"
    );
    with_world(&src, 0, |l, r, _| {
        assert!(errors(l).is_empty(), "{:?}", errors(l));
        let built = l
            .root
            .walk()
            .into_iter()
            .find(|p| p.thing == Thing::Built)
            .unwrap();
        let porch = r.marks[&(built.path.clone(), "porch".to_string())];
        assert_eq!(node(l, "area/villager").min, porch);
    });
}

#[test]
fn unknown_marks_are_errors_listing_the_offered_ones() {
    let src = format!(
        "{HUT}component m() {{ <map title=\"t\"><area>\
         <hut><villager at=\"bed\"/></hut>\
         </area></map> }}"
    );
    with_world(&src, 0, |l, _, _| {
        let d = l
            .diagnostics
            .iter()
            .find(|d| d.message.contains("no spot `bed`"))
            .expect("an error");
        assert!(d.is_error());
        let notes = format!("{:?}", d.notes);
        assert!(
            notes.contains("`porch`") && notes.contains("`hearth`"),
            "{notes}"
        );
    });
    // Inside a placeholder: a warning, and the villager is still placed.
    let src = "component m() { <map title=\"t\"><area><cottage><villager at=\"bed\"/></cottage></area></map> }";
    with_world(src, 0, |l, _, _| {
        assert!(errors(l).is_empty(), "{:?}", errors(l));
        assert!(
            l.diagnostics
                .iter()
                .any(|d| d.message.contains("placeholder"))
        );
        node(l, "cottage/villager");
    });
}

#[test]
fn reactive_ifs_reserve_their_largest_case() {
    // Initially lit: one lantern; unlit, a 3 x 3 grid of stones. The space is the grid's.
    let src = "component m() { <map title=\"t\"><area>\
               {% if lit %}<lantern/>{% else %}\
               <group layout=\"grid\" spacing={0}><stone/><stone/><stone/><stone/><stone/><stone/><stone/><stone/><stone/></group>\
               {% endif %}\
               <hay_block/><hay_block/><hay_block/><hay_block/><cobweb/><chest/>\
               </area></map> state lit: bool = true; }";
    for seed in 0..4 {
        with_world(src, seed, |l, r, _| {
            assert!(errors(l).is_empty(), "{:?}", errors(l));
            let sw = l
                .root
                .walk()
                .into_iter()
                .find(|p| matches!(p.inst.kind, Kind::Switch))
                .expect("the reactive if is one node");
            assert_eq!(
                (sw.size.w, sw.size.d),
                (3, 3),
                "the larger case's footprint"
            );
            let lantern = node(l, "lantern");
            assert!(sw.contains_xz(lantern.min.x, lantern.min.z));
            assert_eq!(block_at(r, lantern.min), "minecraft:lantern");
            // Nothing else stands in the reserved space.
            for leaf in l.leaves() {
                if leaf.path.to_string().ends_with("lantern") {
                    continue;
                }
                let m = leaf.max();
                let apart = m.x < sw.min.x
                    || leaf.min.x > sw.max().x
                    || m.z < sw.min.z
                    || leaf.min.z > sw.max().z;
                assert!(apart, "{} is in the reserved space", leaf.path);
            }
        });
    }
}

#[test]
fn reactive_builds_reserve_every_variant() {
    let src = "component lamp(big: bool = false) -> Prop { fn build(box: Box) {\
               box.set(0, 0, 0, \"stone\");\
               if big { box.set(2, 0, 0, \"stone\"); box.set(0, 0, 3, \"stone\"); box.set(0, 4, 0, \"lantern\"); }\
               } }\n\
               component m() { <map title=\"t\"><area><lamp big={grand}/></area></map> state grand: bool = false; }";
    with_world(src, 0, |l, r, b| {
        assert!(errors(l).is_empty(), "{:?}", errors(l));
        let p = node(l, "area/lamp");
        assert_eq!(
            (p.size.w, p.size.h, p.size.d),
            (3, 5, 4),
            "room for the big variant"
        );
        assert_eq!(
            b.boxes[&p.path].blocks.len(),
            1,
            "the initial variant is drawn"
        );
        // The one block drawn sits where the small variant has it in the reserved box.
        let corner = if p.turn == Turn::NONE {
            p.min
        } else {
            p.min.offset(p.size.w - 1, 0, p.size.d - 1)
        };
        assert_eq!(block_at(r, corner), "minecraft:stone");
    });
}
