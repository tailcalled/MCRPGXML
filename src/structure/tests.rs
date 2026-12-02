//! Brushes, block-state fix-ups, styles and the shell, with hand-worked reference values.

use super::brush::{self, RoofShape};
use super::plan::{Attached, Door, FloorPlan, Foundation, Plan, Rect, Shape, WallLook, WindowLook};
use super::*;
use crate::version::registries::RegistryKind;

fn key() -> Rng {
    Rng::new(1).fork("test")
}

/// An attachment of `block`s at `cells`, with footings (`(x, z)`, top y) of it.
fn attached(cells: &[(i32, i32, i32)], footings: &[((i32, i32), i32)], block: &str) -> Attached {
    let mut bx = crate::expand::interp::BuildBox::default();
    let span = crate::syntax::source::Span::new(crate::syntax::source::FileId(0), 0, 0);
    for &p in cells {
        bx.blocks.insert(
            p,
            crate::expand::interp::BoxBlock {
                block: block.into(),
                span,
            },
        );
    }
    for &(c, top) in footings {
        bx.footings.insert(c, (top, block.into()));
    }
    Attached {
        path: crate::expand::Path::default().child("attachment"),
        bx,
        shell: Default::default(),
        looks: None,
    }
}

/// Every block in `b` is a real 26.3 block with valid state syntax.
fn all_real(b: &Blocks) {
    for (p, s) in &b.map {
        let st = BlockState::parse(s).unwrap_or_else(|e| panic!("{p:?}: {e}"));
        assert!(
            RegistryKind::Block.contains(st.id()),
            "{p:?}: `{s}` isn't a block"
        );
        if let Some(props) = crate::version::block_states::properties(st.id()) {
            for (k, v) in st.properties() {
                let ok = props
                    .iter()
                    .any(|(n, vals)| n == k && vals.contains(&v.as_str()));
                assert!(ok, "{p:?}: `{s}` has no `{k}={v}`");
            }
        }
    }
}

#[test]
fn stair_corners_take_the_games_shapes() {
    // An L of stairs: (0, 0) faces south, the one south of it faces east. Seen from (0, 0),
    // the stairs "behind" it (in its facing) face its counter-clockwise turn: outer_left
    // (StairBlock.getStairsShape).
    let mut b = Blocks::default();
    b.set((0, 0, 0), "oak_stairs[facing=south,half=bottom]");
    b.set((0, 0, 1), "oak_stairs[facing=east,half=bottom]");
    b.set(
        (5, 0, 0),
        "oak_stairs[facing=north,half=bottom,shape=inner_left]",
    );
    b.finish();
    assert_eq!(
        b.get((0, 0, 0)),
        Some("minecraft:oak_stairs[facing=south,half=bottom,shape=outer_left]")
    );
    // Its neighbour has no stairs before or behind it (east, west): straight.
    assert_eq!(
        b.get((0, 0, 1)),
        Some("minecraft:oak_stairs[facing=east,half=bottom,shape=straight]")
    );
    // A shape written explicitly stays.
    assert_eq!(
        b.get((5, 0, 0)),
        Some("oak_stairs[facing=north,half=bottom,shape=inner_left]")
    );
}

#[test]
fn panes_and_fences_join_their_neighbours() {
    let mut b = Blocks::default();
    b.set((0, 0, 0), "stone_bricks");
    b.set((1, 0, 0), "glass_pane");
    b.set((2, 0, 0), "stone_bricks");
    b.set((0, 0, 5), "oak_fence");
    b.set((1, 0, 5), "oak_fence");
    b.set((2, 0, 5), "oak_fence_gate[facing=north]");
    b.set((0, 0, 9), "cobblestone_wall");
    b.set((0, 0, 10), "cobblestone_wall");
    b.finish();
    assert_eq!(
        b.get((1, 0, 0)),
        Some("glass_pane[east=true,north=false,south=false,west=true]")
    );
    assert_eq!(
        b.get((0, 0, 5)),
        Some("oak_fence[east=true,north=false,south=false,west=false]")
    );
    assert_eq!(
        b.get((1, 0, 5)),
        Some("oak_fence[east=true,north=false,south=false,west=true]")
    );
    assert_eq!(
        b.get((0, 0, 9)),
        Some("cobblestone_wall[east=none,north=none,south=low,up=true,west=none]")
    );
    all_real(&b);
}

#[test]
fn roofs_rise_to_a_ridge_over_the_middle() {
    let s = Style::default();
    // A gable 7 wide (x) and 5 deep: the ridge along x, 2 courses up, at z = 2.
    let mut b = Blocks::default();
    let h = brush::roof(
        &mut b,
        RoofShape::Gable,
        (0, 0),
        (6, 4),
        10,
        None,
        &s,
        &key(),
    );
    assert_eq!(h.len(), 35);
    for x in 0..7 {
        assert_eq!(
            (0..5).map(|z| h[&(x, z)]).collect::<Vec<_>>(),
            [10, 11, 12, 11, 10]
        );
    }
    assert_eq!(
        b.get((3, 10, 0)),
        Some("oak_stairs[facing=south,half=bottom]")
    );
    assert_eq!(b.get((3, 12, 2)), Some("oak_planks"));
    // A hip on a square is a pyramid; on a 7 x 5, a short ridge.
    let mut b = Blocks::default();
    let h = brush::roof(&mut b, RoofShape::Hip, (0, 0), (6, 4), 0, None, &s, &key());
    assert_eq!(h[&(0, 0)], 0);
    assert_eq!(h[&(3, 2)], 2);
    assert_eq!(h[&(1, 2)], 1);
    b.finish();
    assert!(
        b.get((0, 0, 0)).is_some_and(|s| s.contains("outer_")),
        "{:?}",
        b.get((0, 0, 0))
    );
    // A cone covers a disk: corners of its square are left out.
    let mut b = Blocks::default();
    let h = brush::roof(&mut b, RoofShape::Cone, (0, 0), (8, 8), 0, None, &s, &key());
    assert!(!h.contains_key(&(0, 0)));
    assert!(h.contains_key(&(4, 0)) && h[&(4, 4)] > h[&(4, 0)]);
    all_real(&b);
}

#[test]
fn styles_derive_forms_from_the_palette() {
    let s = Style::from_lookup(
        |n| match n {
            "palette.roof" => Some("deepslate_tile_stairs".into()),
            "palette.wall" => Some("spruce_planks".into()),
            "palette.stone" => Some("stone_bricks".into()),
            _ => None,
        },
        0.0,
        0.0,
    );
    assert_eq!(s.roof_slab, "deepslate_tile_slab");
    assert_eq!(s.roof_full, "deepslate_tiles");
    assert_eq!(s.stone_stairs, "stone_brick_stairs");
    assert_eq!(s.door, "spruce_door");
    assert_eq!(s.floor, "oak_planks");
    assert_eq!(s.quoin, "polished_andesite");
    assert_eq!(Style::default().quoin, "stone_bricks");
    // A roof given as a full block gets its stairs.
    let s = Style::from_lookup(
        |n| (n == "palette.roof").then(|| "mud_bricks".into()),
        0.0,
        0.0,
    );
    assert_eq!(s.roof, "mud_brick_stairs");
}

#[test]
fn weathering_follows_wear_and_moss() {
    let fresh = Style::default();
    let mut r = key();
    for _ in 0..50 {
        assert_eq!(
            fresh.weather("cobblestone", 1.0, true, &mut r).as_deref(),
            Some("cobblestone")
        );
    }
    let old = Style {
        wear: 0.9,
        moss: 0.9,
        ..Style::default()
    };
    let mut seen = std::collections::BTreeSet::new();
    let mut r = key();
    for _ in 0..200 {
        seen.insert(old.weather("stone_bricks", 1.0, true, &mut r));
    }
    assert!(seen.contains(&Some("mossy_stone_bricks".into())));
    assert!(seen.contains(&Some("cracked_stone_bricks".into())));
    assert!(seen.contains(&None), "badly worn spots break away");
    // Deterministic for a key.
    let a: Vec<_> = (0..20)
        .map(|i| {
            old.weather(
                "stone_bricks",
                1.0,
                true,
                &mut spot_rng(&key(), (i, 0, 0), "w"),
            )
        })
        .collect();
    let b: Vec<_> = (0..20)
        .map(|i| {
            old.weather(
                "stone_bricks",
                1.0,
                true,
                &mut spot_rng(&key(), (i, 0, 0), "w"),
            )
        })
        .collect();
    assert_eq!(a, b);
}

/// A two-room cottage plan, 9 x 7, door at the front.
fn cottage() -> Plan {
    let body = Rect::new(1, 3, 9, 9);
    Plan {
        size: (11, 12),
        body,
        shape: Shape::Rect,
        story: 4,
        floors: vec![FloorPlan {
            rooms: vec![Rect::new(2, 4, 4, 8), Rect::new(6, 4, 8, 8)],
            walls: (4..=8).map(|z| (5, z)).collect(),
            doors: vec![
                Door {
                    x: 3,
                    z: 3,
                    dir: Dir::North,
                    exterior: true,
                },
                Door {
                    x: 5,
                    z: 6,
                    dir: Dir::East,
                    exterior: false,
                },
            ],
            open_sides: false,
            jetty: Vec::new(),
        }],
        cellars: 0,
        stairs: Vec::new(),
        roof: RoofShape::Gable,
        attic: None,
        overhang: 1,
        foundation: Foundation::Auto,
        lift: 0,
        walls: WallLook::Auto,
        window_look: WindowLook::Plain,
        windows: Vec::new(),
        sign: Some(crate::world::things::plain_text("The Bell")),
        shared: None,
        wings: Vec::new(),
        attached: Vec::new(),
        key: 7,
    }
}

#[test]
fn stone_walls_get_long_and_short_quoins() {
    let plan = Plan {
        walls: WallLook::Stone,
        ..cottage()
    };
    let s = Style::default();
    let d = shell::draw(&plan, &s, &|_, _| -1, &key());
    let b = &d.blocks;
    let at = |x, y, z| b.get((x, y, z)).unwrap_or("");
    let body = plan.body;
    for y in 0..3 {
        // The corner, and one more along the front on even courses, along the side on odd.
        assert_eq!(at(body.x0, y, body.z0), s.quoin, "corner at {y}");
        let (front, side) = (at(body.x0 + 1, y, body.z0), at(body.x0, y, body.z0 + 1));
        if y % 2 == 0 {
            assert_eq!(front, s.quoin, "course {y}");
            assert_ne!(side, s.quoin, "course {y}");
        } else {
            assert_ne!(front, s.quoin, "course {y}");
            assert_eq!(side, s.quoin, "course {y}");
        }
    }
    // Plain stone between the corners.
    assert_eq!(at(body.x0 + 4, 1, body.z1), s.stone);
}

#[test]
fn lintels_only_where_the_style_asks_and_of_the_walls_own_stuff() {
    // The cottage's front door is at (3, 3), facing north: the wall runs along x.
    let over = |plan: &Plan, s: &Style, dx: i32| {
        let d = shell::draw(plan, s, &|_, _| -1, &key());
        d.blocks.get((3 + dx, 2, 3)).unwrap_or("").to_string()
    };
    // By default nothing marks the door: the wall goes on over it in its own stuff.
    let plain = Plan {
        walls: WallLook::Plain,
        ..cottage()
    };
    let s = Style::default();
    assert!(
        !over(&plain, &s, 0).contains(&s.trim),
        "{}",
        over(&plain, &s, 0)
    );
    assert!(
        !over(&plain, &s, 0).contains(&s.frame),
        "{}",
        over(&plain, &s, 0)
    );
    // Asked for: a beam of the frame across the door and a block either side.
    let s = Style {
        lintel: true,
        ..Style::default()
    };
    for dx in -1..=1 {
        assert_eq!(over(&plain, &s, dx), format!("{}[axis=x]", s.frame), "{dx}");
    }
    // In a stone wall, its dressed stone.
    let stone = Plan {
        walls: WallLook::Stone,
        ..cottage()
    };
    for dx in -1..=1 {
        assert_eq!(over(&stone, &s, dx), s.quoin, "{dx}");
    }
}

#[test]
fn the_shell_stands_on_the_ground_with_its_doors_and_roof() {
    let plan = Plan {
        size: (11, 12),
        ..cottage()
    };
    let s = Style::default();
    // Ground two blocks below the floor in front, level with it at the back.
    let ground = |_x: i32, z: i32| if z < 6 { -2 } else { 0 };
    let d = shell::draw(&plan, &s, &ground, &key());
    all_real(&d.blocks);
    let b = &d.blocks;
    // The doors: two halves each.
    assert!(
        b.get((3, 0, 3))
            .is_some_and(|s| s.starts_with("oak_door") && s.contains("half=lower"))
    );
    assert!(b.get((3, 1, 3)).is_some_and(|s| s.contains("half=upper")));
    assert!(b.get((5, 0, 6)).is_some_and(|s| s.starts_with("oak_door")));
    // The foundation reaches the ground at the front (surface at -3) under the walls.
    for x in 1..=9 {
        for y in -3..=-1 {
            assert!(b.solid((x, y, 3)), "a gap under the front wall at {x} {y}");
        }
    }
    // Steps down from the door to the ground: stairs at -1 and -2 in front, then the ground.
    assert!(
        b.get((3, -1, 2))
            .is_some_and(|s| s.contains("_stairs") && s.contains("facing=south"))
    );
    assert!(b.get((3, -2, 1)).is_some_and(|s| s.contains("_stairs")));
    // The interior is cleared, and a roof over everything, eaves outside the walls.
    assert_eq!(b.get((3, 1, 5)), Some("air"));
    for x in 0..=10 {
        for z in 2..=10 {
            assert!(
                (0..20).any(|y| b.get((x, y, z)).is_some_and(|s| s.contains("stairs")
                    || s.contains("planks")
                    || s.contains("cobble"))),
                "no roof over {x} {z}"
            );
        }
    }
    // The sign by the door, with its text.
    assert_eq!(d.signs.len(), 1);
    assert_eq!(d.signs[0].1, [crate::world::things::plain_text("The Bell")]);
    // Deterministic.
    assert_eq!(d, shell::draw(&plan, &s, &ground, &key()));
}

#[test]
fn attachments_fill_only_where_the_shell_left_nothing_and_stilts() {
    let s = Style::default();
    // An attachment against the east wall: a post in the wall itself (the shell wins), and a
    // column outside it with a footing down to the ground.
    let plan = Plan {
        size: (14, 12),
        attached: vec![attached(
            &[(9, 0, 6), (10, 1, 6)],
            &[((10, 6), 1)],
            "gold_block",
        )],
        ..cottage()
    };
    let d = shell::draw(&plan, &s, &|_, _| -3, &key());
    all_real(&d.blocks);
    assert_ne!(
        d.blocks.get((9, 0, 6)),
        Some("gold_block"),
        "the shell wins"
    );
    for y in -4..=1 {
        assert_eq!(
            d.blocks.get((10, y, 6)),
            Some("gold_block"),
            "the footing at {y}"
        );
    }
    // On stilts: posts down to the ground, open between them.
    let plan = Plan {
        foundation: Foundation::Stilts,
        size: (11, 12),
        ..cottage()
    };
    let d = shell::draw(&plan, &s, &|_, _| -4, &key());
    assert!(
        d.blocks.get((1, -4, 3)).is_some_and(|s| s.contains("_log")),
        "a corner post"
    );
    assert!(!d.blocks.solid((5, -3, 6)), "open under the middle");
    // A ladder down from the landing in front of the door.
    assert!((-4..=-1).any(|y| {
        d.blocks
            .get((3, y, 1))
            .is_some_and(|s| s.starts_with("ladder"))
    }));
}

#[test]
fn foundations_and_stilts_reach_through_water_to_the_bed() {
    // The stand level 3 below the floor (the water's surface + 1), the bed 6 below.
    let s = Style::default();
    let plinth = Plan {
        foundation: Foundation::Plinth,
        ..cottage()
    };
    let d = shell::draw_over(&plinth, &s, &|_, _| -3, &|_, _| -6, &key());
    all_real(&d.blocks);
    for y in -6..=-2 {
        assert!(d.blocks.solid((5, y, 6)), "the foundation at {y}");
    }
    assert_eq!(d.blocks.get((5, -7, 6)), None, "not under the bed");
    // The stone under the front steps too (the door at (3, 3) faces north).
    assert!(d.blocks.solid((3, -6, 2)), "a step's support");
    let stilts = Plan {
        foundation: Foundation::Stilts,
        ..cottage()
    };
    let d = shell::draw_over(&stilts, &s, &|_, _| -3, &|_, _| -6, &key());
    all_real(&d.blocks);
    for y in -6..=-2 {
        assert!(
            d.blocks.get((1, y, 3)).is_some_and(|b| b.contains("_log")),
            "a corner post at {y}"
        );
    }
    assert_eq!(d.blocks.get((1, -7, 3)), None, "not under the bed");
    assert!(
        d.blocks.get((3, -6, 2)).is_some_and(|b| b.contains("_log")),
        "the landing's post"
    );
    // On dry ground (`draw`) nothing changes: the bed is the block under the stand level.
    let d = shell::draw(&stilts, &s, &|_, _| -3, &key());
    assert!(d.blocks.get((1, -4, 3)).is_some_and(|b| b.contains("_log")));
    assert_eq!(d.blocks.get((1, -5, 3)), None);
    // A bed far below stops at the deepest a footing goes.
    let d = shell::draw_over(&plinth, &s, &|_, _| -3, &|_, _| -500, &key());
    let deepest = crate::layout::ground::FOOTING_DEPTH;
    assert!(d.blocks.solid((5, -4 - deepest, 6)));
    assert_eq!(d.blocks.get((5, -5 - deepest, 6)), None);
}

#[test]
fn attachment_footings_reach_through_water_to_the_bed() {
    // The ground stands 3 below the floor (water's surface + 1) and its top solid block, the
    // bed, is 6 below: the footing reaches the bed, as a build's `box.footing` does
    // (audit #1), punching through the shell's own blocks (the wall at x 9) as a build's does.
    let plan = Plan {
        size: (14, 12),
        attached: vec![attached(
            &[(10, 1, 6)],
            &[((10, 6), 1), ((9, 6), 1)],
            "gold_block",
        )],
        ..cottage()
    };
    let s = Style::default();
    let d = shell::draw_over(&plan, &s, &|_, _| -3, &|_, _| -6, &key());
    for y in -6..=0 {
        assert_eq!(
            d.blocks.get((10, y, 6)),
            Some("gold_block"),
            "the footing at {y}"
        );
    }
    assert_ne!(
        d.blocks.get((10, -7, 6)),
        Some("gold_block"),
        "not under the bed"
    );
    assert_eq!(
        d.blocks.get((9, 0, 6)),
        Some("gold_block"),
        "the footing punches through the shell"
    );
    // Dry ground (`draw`): the bed is the block under the stand level.
    let d = shell::draw(&plan, &s, &|_, _| -3, &key());
    assert_eq!(d.blocks.get((10, -4, 6)), Some("gold_block"));
    assert_ne!(d.blocks.get((10, -5, 6)), Some("gold_block"));
}

#[test]
fn footings_fill_from_the_surface_down_at_most_their_depth() {
    use crate::layout::ground::{FOOTING_DEPTH, fill_footing};
    let mut ys = Vec::new();
    fill_footing(5, 1, |y| ys.push(y));
    assert_eq!(ys, [1, 2, 3, 4]);
    let mut n = 0;
    fill_footing(100, -100, |_| n += 1);
    assert_eq!(n, FOOTING_DEPTH);
}

#[test]
fn box_set_forms_and_facings() {
    use crate::expand::interp::shaped;
    assert_eq!(
        shaped("spruce_planks", Some("west"), Some("stairs")).unwrap(),
        "spruce_stairs[facing=west]"
    );
    assert_eq!(
        shaped("cobblestone", None, Some("top_slab")).unwrap(),
        "cobblestone_slab[type=top]"
    );
    assert_eq!(
        shaped("oak_log", Some("x"), None).unwrap(),
        "oak_log[axis=x]"
    );
    assert_eq!(
        shaped("cobblestone", None, Some("door")).unwrap(),
        "oak_door"
    );
    // A block without that orientation stays as it is.
    assert_eq!(shaped("stone", Some("y"), None).unwrap(), "stone");
    assert!(shaped("stone", Some("sideways"), None).is_err());
    assert!(shaped("stone", None, Some("chair")).is_err());
}

#[test]
fn pseudo_angles_go_round_clockwise() {
    let u = ANGLE_UNIT;
    let pts = [
        (5, 0),
        (5, 5),
        (0, 5),
        (-5, 5),
        (-5, 0),
        (-5, -5),
        (0, -5),
        (5, -5),
    ];
    let a: Vec<i64> = pts.iter().map(|&(x, z)| pseudo_angle(x, z)).collect();
    assert_eq!(
        a,
        [0, u / 2, u, 3 * u / 2, 2 * u, 5 * u / 2, 3 * u, 7 * u / 2]
    );
    assert!(a.windows(2).all(|w| w[0] < w[1]));
}

#[test]
fn sign_text_wraps_to_the_sign_and_loses_nothing() {
    use super::shell::{SIGN_WIDTH, sign_lines, text_width, wrap_sign};
    // The notice that lost "road." in the play-test.
    let text = "MISSING: Lamplighter O. Hale. Last seen on the east road.";
    let lines = wrap_sign(text);
    assert!(
        lines.iter().all(|l| text_width(l) <= SIGN_WIDTH),
        "{lines:?}"
    );
    assert_eq!(lines.join(" "), text, "every word kept, in order");
    assert!(lines.len() <= 4, "narrow letters fit more: {lines:?}");
    // A word longer than a line is broken; a long text is cut at four lines on one sign.
    let long = "Supercalifragilisticexpialidocious";
    assert!(wrap_sign(long).iter().all(|l| text_width(l) <= SIGN_WIDTH));
    assert_eq!(wrap_sign(long).concat(), long);
    assert_eq!(sign_lines(&"word ".repeat(40)).len(), 4);
}

#[test]
fn dyed_blocks_change_colour_and_keep_their_state() {
    use crate::version::families::dyed;
    assert_eq!(
        dyed("red_bed[facing=south,part=foot]", "light_blue"),
        "light_blue_bed[facing=south,part=foot]"
    );
    assert_eq!(
        dyed("candle[candles=2,lit=true]", "red"),
        "red_candle[candles=2,lit=true]"
    );
    assert_eq!(dyed("light_gray_wool", "gray"), "gray_wool");
    // Not a dyed block: as it is.
    assert_eq!(dyed("stone", "red"), "stone");
}

#[test]
fn a_dir_turns_like_a_turn() {
    use crate::world::Turn;
    assert_eq!(Dir::North.turned(Turn::NONE), Dir::North);
    assert_eq!(Dir::North.turned(Turn::CW), Dir::East);
    assert_eq!(Dir::East.turned(Turn::HALF), Dir::West);
    assert_eq!(Dir::North.turned(Turn::CCW), Dir::West);
    // The same sense as `Turn::cell`: a step in a turned footprint lands where the turned
    // direction's step does.
    for t in [Turn::NONE, Turn::CW, Turn::HALF, Turn::CCW] {
        for d in Dir::ALL {
            let (sx, sz) = d.step();
            let (ax, az) = t.cell(5, 5, 11, 11);
            let (bx, bz) = t.cell(5 + sx, 5 + sz, 11, 11);
            assert_eq!((bx - ax, bz - az), d.turned(t).step(), "{d:?} {t:?}");
        }
    }
}
