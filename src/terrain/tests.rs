//! Terrain tests: properties of a small map with every landform (the route's gradient, stable
//! water, things standing on the ground, landform tops, no way out past the barrier),
//! determinism, the gradient error, how sites are levelled (soft, rounded, not a rectangle),
//! and how far an edit reaches. Positions come from the layout and terrain under test.

use super::grid::Grid;
use super::shape::{NO_WATER, WaterKind};
use super::*;
use crate::build::Builds;
use crate::check::check_str;
use crate::layout::ground::FlatGround;
use crate::world::BlockId;

mod decks;
mod player;
mod streets;
mod widths;

/// A map with a hill holding things (its top `plateau` above the sea), a lake, a marsh area, a
/// river with a forest edge, and a coast with a sea stack.
fn source(pillar: i32, plateau: i32) -> String {
    let rise = plateau - 3;
    format!(
        r#"
component tmap() {{
    <map title="T" edge="cliffs">
        <area length={{70}} biome="meadow">
            <hill rise={{{rise}}}>
                <chest/>
                <villager/>
            </hill>
            <lake size={{12x8}}/>
        </area>
        <marsh>
            <area length={{60}} biome="swamp">
                <chest side="left"/>
            </area>
        </marsh>
        <area length={{50}} edge="forest" biome="forest">
            <river/>
        </area>
        <shore sea="right">
            <area length={{90}} biome="stony_shore">
                <chest side="left"/>
                <sea_stack height={{{pillar}}} side="right"><chest/></sea_stack>
            </area>
        </shore>
    </map>
}}
"#
    )
}

/// A landform's path and footprint (x/z).
type Form = (String, (i32, i32), (i32, i32));
/// A building: path, wall columns, floor stand y, door fronts (x/z).
type Shell = (String, Vec<(i32, i32)>, i32, Vec<(i32, i32)>);

struct Out {
    terrain: Terrain,
    /// How wide the road is at each route point (as laid out).
    widths: Vec<crate::layout::RoadWidth>,
    world: crate::world::World,
    spawn: BlockPos,
    /// Leaves: path, kind, min corner.
    leaves: Vec<(String, Thing, BlockPos)>,
    /// Landforms: path, footprint min/max (x/z).
    forms: Vec<Form>,
    /// Buildings: path, the columns under their walls (x/z), the y their floor stands at,
    /// the column in front of each outside door of the ground floor.
    shells: Vec<Shell>,
    /// Paths of the things placed `at="slope"` on a landform's flank.
    slope_kids: Vec<String>,
    /// Each rigid piece's foot (`SiteIn::stands`), by path.
    stands: std::collections::BTreeMap<String, Vec<(i32, i32)>>,
    /// Buildings in the hidden cases of reactive `{% if %}`s, as `shells`.
    hidden_shells: Vec<Shell>,
}

fn run(src: &str, seed: u64) -> Result<Out, Vec<Diagnostic>> {
    run_checked(&check_str(src), seed)
}

fn run_checked(checked: &crate::check::Checked, seed: u64) -> Result<Out, Vec<Diagnostic>> {
    assert_eq!(
        checked.errors(),
        0,
        "{}",
        checked.program.render_diagnostics()
    );
    let mut exp = crate::expand::expand_map(checked, seed);
    assert_eq!(exp.errors(), 0, "{:?}", exp.diagnostics);
    let root = exp.root.expect("map");
    let mut initial = Initial::new(&root);
    let mut builds: Builds = crate::build::run(checked, &mut exp.builder, &root, &initial);
    let mut layout =
        crate::layout::layout(&root, &builds, &initial, &FlatGround, seed).expect("a map");
    assert_eq!(layout.errors(), 0, "{:?}", layout.diagnostics);
    let mut terrain = build(&layout, &builds, &initial, seed)?;
    terrain.settle(&mut layout);
    // (The roads' builds run in the late phase.)
    {
        let cx = crate::late::Cx {
            checked,
            ground: &terrain,
            seed,
        };
        let arena = crate::late::Arena::default();
        let (late, _) = crate::late::run(
            &cx,
            exp.builder,
            &root,
            &mut initial,
            &mut builds,
            &layout,
            &arena,
        );
        assert!(late.diagnostics.is_empty(), "{:?}", late.diagnostics);
    }
    let r = crate::realize::realize(&layout, &builds, &initial, &terrain, "m", "t", seed);
    assert!(
        r.diagnostics.iter().all(|d| !d.is_error()),
        "{:?}",
        r.diagnostics
    );
    let leaves = layout
        .leaves()
        .into_iter()
        .map(|p| (p.path.to_string(), p.thing.clone(), p.min))
        .collect();
    let forms = layout
        .root
        .walk()
        .into_iter()
        .filter(|p| matches!(&p.inst.kind, Kind::Native(n) if features::form(n).is_some()))
        .map(|p| {
            let m = p.max();
            (p.path.to_string(), (p.min.x, p.min.z), (m.x, m.z))
        })
        .collect();
    let shells = layout
        .leaves()
        .into_iter()
        .filter_map(|p| match &p.thing {
            Thing::Shell(plan) => Some((
                p.path.to_string(),
                body_cells(p, plan),
                p.min.y + 1,
                door_fronts(p, plan),
            )),
            _ => None,
        })
        .collect();
    // Buildings in the hidden cases of reactive `{% if %}`s.
    fn hidden<'a, 't>(p: &'a Placed<'t>, inside: bool, out: &mut Vec<&'a Placed<'t>>) {
        if inside && matches!(p.thing, Thing::Shell(_)) {
            out.push(p);
        }
        for c in &p.children {
            hidden(c, inside, out);
        }
        for c in p.cases.iter().flatten() {
            hidden(c, true, out);
        }
    }
    let mut hidden_nodes = Vec::new();
    hidden(&layout.root, false, &mut hidden_nodes);
    let hidden_shells = hidden_nodes
        .into_iter()
        .filter_map(|p| match &p.thing {
            Thing::Shell(plan) => Some((
                p.path.to_string(),
                body_cells(p, plan),
                p.min.y + 1,
                door_fronts(p, plan),
            )),
            _ => None,
        })
        .collect();
    let stands = units(&layout.root, &Default::default())
        .into_iter()
        .filter_map(|u| Some((u.path.to_string(), stand_columns(u, &builds)?)))
        .collect();
    let slope_kids = layout
        .root
        .walk()
        .into_iter()
        .filter(|p| {
            matches!(
                p.inst.attr("at").map(|a| &a.value),
                Some(crate::expand::Value::Text(t)) if t == "slope"
            )
        })
        .map(|p| p.path.to_string())
        .collect();
    let widths = layout.root.reach.iter().map(|r| r.width).collect();
    Ok(Out {
        widths,
        terrain,
        world: r.world,
        spawn: layout.spawn,
        leaves,
        forms,
        shells,
        slope_kids,
        stands,
        hidden_shells,
    })
}

/// The world columns in front of a building's ground-floor outside doors.
fn door_fronts(
    p: &crate::layout::Placed<'_>,
    plan: &crate::structure::plan::Plan,
) -> Vec<(i32, i32)> {
    let (w0, d0) = plan.size;
    let mut out = Vec::new();
    for b in plan.bodies() {
        if let Some(fp) = b.floors.get(b.cellars) {
            for d in fp.doors.iter().filter(|d| d.exterior) {
                let (dx, dz) = d.dir.step();
                let (cx, cz) = p.turn.cell(d.x + dx, d.z + dz, w0, d0);
                out.push((p.min.x + cx, p.min.z + cz));
            }
        }
    }
    out
}

/// The world columns under a building's walls (its bodies, wings included).
fn body_cells(
    p: &crate::layout::Placed<'_>,
    plan: &crate::structure::plan::Plan,
) -> Vec<(i32, i32)> {
    let (w0, d0) = plan.size;
    plan.bodies()
        .iter()
        .flat_map(|b| {
            b.body
                .cells()
                .filter(|&(x, z)| b.in_body(x, z))
                .collect::<Vec<_>>()
        })
        .map(|(x, z)| {
            let (cx, cz) = p.turn.cell(x, z, w0, d0);
            (p.min.x + cx, p.min.z + cz)
        })
        .collect()
}

fn sample() -> Out {
    run(&source(18, 12), 3).unwrap_or_else(|d| panic!("{d:?}"))
}

#[test]
fn every_unit_gets_its_own_shift_by_path() {
    // `settle` resolves a shift per rigid piece ([`units`]) and `apply_shifts` walks the tree
    // again to move them: the two must pair each piece with its own shift (audit #11). Give
    // every piece a different shift and check each moved by exactly its own.
    let checked = check_str(&source(18, 12));
    let mut exp = crate::expand::expand_map(&checked, 3);
    let root = exp.root.expect("map");
    let initial = Initial::new(&root);
    let builds: Builds = crate::build::run(&checked, &mut exp.builder, &root, &initial);
    let mut layout =
        crate::layout::layout(&root, &builds, &initial, &FlatGround, 3).expect("a map");
    let terrain = build(&layout, &builds, &initial, 3).expect("terrain");
    let before: Vec<(Path, i32)> = units(&layout.root, &terrain.paved)
        .iter()
        .map(|u| (u.path.clone(), u.min.y))
        .collect();
    assert!(
        before.len() > 3,
        "a map with pieces to move: {}",
        before.len()
    );
    let shifts: BTreeMap<Path, i32> = before
        .iter()
        .enumerate()
        .map(|(i, (p, _))| (p.clone(), i as i32 + 1))
        .collect();
    assert_eq!(shifts.len(), before.len(), "pieces have distinct paths");
    let moved = apply_shifts(&mut layout.root, &shifts, &terrain.paved);
    assert_eq!(
        moved,
        before.iter().map(|(p, _)| p.clone()).collect::<Vec<_>>(),
        "every piece found, none left over"
    );
    for (p, y) in &before {
        let now = layout.root.find(p).expect("still there").min.y;
        assert_eq!(now - y, shifts[p], "{p}");
    }
}

fn id_at(w: &crate::world::World, p: BlockPos) -> String {
    w.block_state(w.get_block(p)).id().to_string()
}

#[test]
fn the_road_never_climbs_faster_than_the_limit() {
    let o = sample();
    let route = &o.terrain.shaped().route;
    assert!(route.len() > 200);
    for w in route.windows(2) {
        assert!((w[1].2 - w[0].2).abs() <= 1, "a jump in the road: {w:?}");
    }
    for i in 0..route.len() {
        for j in i + 1..route.len().min(i + 60) {
            let rise = (route[j].2 - route[i].2).abs() as f32 / 2.0;
            let allowed = (j - i) as f32 / profile::RUN as f32 + 1.0;
            assert!(rise <= allowed, "{i}..{j}: {rise} > {allowed}");
        }
    }
    // The road on the ground: its blocks are the road's surface.
    let g = &o.terrain.shaped().surface;
    let deck = &o.terrain.shaped().deck;
    for &(x, z, h) in route {
        if deck.at(x, z) == NO_WATER {
            assert_eq!(g.at(x, z), h / 2, "road column ({x}, {z})");
        } else {
            assert_eq!(deck.at(x, z), h / 2, "bridge at ({x}, {z})");
        }
    }
}

#[test]
fn water_never_spills() {
    let o = sample();
    o.terrain.water_is_stable().unwrap();
    let s = o.terrain.shaped();
    let kinds = |k: WaterKind| s.water_kind.v.iter().filter(|&&w| w == k).count();
    assert!(kinds(WaterKind::Sea) > 1000, "a sea");
    assert!(kinds(WaterKind::Marsh) > 20, "marsh pools");
    assert!(kinds(WaterKind::River) > 20, "a river");
    assert!(kinds(WaterKind::Lake) > 10, "a lake");
    assert!(s.deck.v.iter().any(|&d| d != NO_WATER), "a bridge");
    // In the world: every water block is held on four sides and below.
    let w = &o.world;
    let mut checked = 0;
    for i in 0..s.water.v.len() {
        let top = s.water.v[i];
        if top == NO_WATER {
            continue;
        }
        let (x, z) = s.water.xz(i);
        for y in s.surface.v[i] + 1..=top {
            let p = BlockPos::new(x, y, z);
            let id = id_at(w, p);
            let dead = id.ends_with("_log") || id == "minecraft:mangrove_roots";
            if s.water_kind.v[i] == WaterKind::Marsh && dead {
                continue; // (Dead wood in a marsh.)
            }
            assert_eq!(id, "minecraft:water", "water at {p:?}");
            for q in [
                p.offset(1, 0, 0),
                p.offset(-1, 0, 0),
                p.offset(0, 0, 1),
                p.offset(0, 0, -1),
                p.offset(0, -1, 0),
            ] {
                assert_ne!(
                    w.get_block(q),
                    BlockId::AIR,
                    "water at {p:?} spills into {q:?}"
                );
            }
            checked += 1;
        }
    }
    assert!(checked > 1000);
}

#[test]
fn things_stand_on_the_ground_and_on_landform_tops() {
    let o = sample();
    let w = &o.world;
    for (path, thing, min) in &o.leaves {
        let below = id_at(w, min.offset(0, -1, 0));
        assert!(
            below != "minecraft:air" && below != "minecraft:water",
            "{path} ({thing:?}) at {min:?} stands on {below}"
        );
    }
    // The plateau's chest is on its top: 9 above the land round it.
    let chest = o
        .leaves
        .iter()
        .find(|(p, _, _)| p.contains("hill") && p.ends_with("chest"))
        .expect("the plateau's chest");
    let (_, lo, hi) = o.forms.iter().find(|f| f.0.ends_with("hill")).unwrap();
    let ground = &o.terrain.shaped().surface;
    let mut ring: Vec<i32> = (lo.1 - 14..=hi.1 + 14)
        .flat_map(|z| (lo.0 - 14..=hi.0 + 14).map(move |x| (x, z)))
        .filter(|&(x, z)| {
            let out = (lo.0 - x).max(x - hi.0).max(lo.1 - z).max(z - hi.1);
            (4..=14).contains(&out) && o.terrain.shaped().water.get(x, z) == Some(NO_WATER)
        })
        .filter_map(|(x, z)| ground.get(x, z))
        .collect();
    ring.sort_unstable();
    let around = ring[ring.len() / 2];
    // (It stands on the top's block, and the top swells a little toward the middle.)
    assert!(
        (around + 9 + 1..=around + 9 + 3).contains(&chest.2.y),
        "the hill's chest stands at {}, the land round the hill at {around}",
        chest.2.y
    );
    // The road beside the hill stays on the land (terrain v7: v6 ran it at the hill's top).
    let (_, lo, hi) = o.forms.iter().find(|f| f.0.ends_with("hill")).unwrap();
    let route = &o.terrain.shaped().route;
    for &(x, _, h) in route.iter().filter(|r| (lo.0..=hi.0).contains(&r.0)) {
        assert!(h / 2 <= SEA_LEVEL + 12 - 5, "road at x {x} at y {}", h / 2);
    }
    // The pillar's chest too.
    let chest = o
        .leaves
        .iter()
        .find(|(p, _, _)| p.contains("sea_stack") && p.ends_with("chest"))
        .expect("the pillar's chest");
    assert_eq!(chest.2.y, SEA_LEVEL + 18 + 1);
}

#[test]
fn nobody_walks_out_past_the_barrier() {
    for seed in 0..4 {
        no_way_out(&run(&source(18, 12), seed).unwrap());
    }
}

#[test]
fn the_lamplighter_map_has_no_way_out_and_still_water() {
    let path =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("examples/lamplighter/map.rml");
    lamplighter_holds(&crate::check::check_path(&path), 0);
}

/// The Lamplighter's checks over many seeds (terrain changes are swept before merging):
/// `RML_SEEDS=0-19,42 cargo test --lib lamplighter_seed_sweep -- --ignored --nocapture`
/// (default 0 to 19 and 42).
#[test]
#[ignore]
fn lamplighter_seed_sweep() {
    let path =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("examples/lamplighter/map.rml");
    let checked = crate::check::check_path(&path);
    let spec = std::env::var("RML_SEEDS").unwrap_or_else(|_| "0-19,42".into());
    let mut failed = Vec::new();
    for part in spec.split(',') {
        let (a, b) = part.split_once('-').unwrap_or((part, part));
        let (a, b): (u64, u64) = (a.trim().parse().unwrap(), b.trim().parse().unwrap());
        for seed in a..=b {
            match std::panic::catch_unwind(|| lamplighter_holds(&checked, seed)) {
                Ok(()) => eprintln!("seed {seed}: holds"),
                Err(e) => {
                    let why = e
                        .downcast_ref::<String>()
                        .cloned()
                        .or_else(|| e.downcast_ref::<&str>().map(|s| s.to_string()))
                        .unwrap_or_default();
                    eprintln!("seed {seed}: FAILS: {}", why.replace('\n', " "));
                    failed.push(seed);
                }
            }
        }
    }
    assert!(
        failed.is_empty(),
        "the Lamplighter fails at seeds {failed:?}"
    );
}

fn lamplighter_holds(checked: &crate::check::Checked, seed: u64) {
    let o = run_checked(checked, seed).unwrap();
    o.terrain.water_is_stable().unwrap();
    water_is_a_fixed_point(&o);
    nothing_freezes(&o);
    no_way_out(&o);
    // The Underdelve is underground.
    underground_holds(&o);
    village_keeps_its_ground(&o);
    causeway_holds(&o);
    side_chambers_have_corridors(&o);
    cave_road_slopes(&o);
    no_seams(&o);
    no_walls(&o);
    logs_inside_crowns(&o);
    hills_stand_out(&o, 8);
    the_road_keeps_to_the_land_beside_hills(&o);
    skirts_are_kept_clear(&o);
    the_access_road_climbs_to_the_gate(&o);
    access_roads_wind(&o);
    hills_are_shaped_by_what_stands_on_them(&o);
    stacks_are_reached_only_by_their_bridges(&o);
}

/// Shallows span the map like a river (user, 2026-12-02): across the road they reach the edge
/// of the near terrain on both sides, whatever the edge is (a thin strip of land ran beside
/// Gull's Tooth's causeway); along it they keep their own length. Their water holds still and
/// keeps off the treeline and off what stands beside them, and nobody gets out over it.
#[test]
fn shallows_reach_the_near_terrain_on_both_sides() {
    for (edge, seed) in [("forest", 1), ("cliffs", 2), ("sea", 3)] {
        let src = format!(
            r#"
component tmap() {{
    <map title="T" edge="{edge}">
        <area length={{60}}><chest side="left"/></area>
        <area length={{90}}>
            <shallows side="center" size={{5x34}}/>
            <chest side="right"/>
        </area>
        <area length={{30}}><chest side="left"/></area>
    </map>
}}
"#
        );
        let o = run(&src, seed).unwrap_or_else(|d| panic!("{d:?}"));
        let s = o.terrain.shaped();
        let (_, lo, hi) = o
            .forms
            .iter()
            .find(|f| f.0.ends_with("shallows"))
            .expect("the shallows");
        // The stretch of road they are abreast of (the route runs east).
        let on = |r: &(i32, i32, i32)| (lo.0..=hi.0).contains(&r.0);
        let a = s.route.iter().position(on).expect("road on them") as f32;
        let b = s.route.iter().rposition(on).expect("road on them") as f32;
        assert!(b - a >= 30.0, "{edge}: a stretch of {}", b - a);
        let inner = (a + 10.0)..=(b - 10.0);
        let mut reached = [0usize; 2];
        for i in 0..s.surface.v.len() {
            let (x, z) = s.surface.xz(i);
            let k = s.along.v[i];
            let centre = s.route[(k.round() as usize).min(s.route.len() - 1)];
            let off = z - centre.1;
            if s.flats.v[i] {
                // Along the road they keep their length (and wander a little).
                assert!(
                    k >= a - 26.0 && k <= b + 26.0,
                    "{edge}: flats at ({x}, {z}), far along the road from the shallows"
                );
                assert!(
                    !s.occupied.v[i],
                    "{edge}: what stands at ({x}, {z}) is in the flats"
                );
            }
            // Right beside the road the water comes up to it all along: no sandbar there (one
            // ran 15 blocks along the Lamplighter's causeway at some seeds).
            if inner.contains(&k) && (3..=4).contains(&off.abs()) {
                assert!(
                    s.water.v[i] != NO_WATER,
                    "{edge}: ({x}, {z}) is dry, {off} from the road over the shallows"
                );
            }
            // Inside their stretch, from the road's shoulder out to the near terrain's edge.
            let e = s.strip.v[i] - s.band_start.v[i];
            if inner.contains(&k) && off.abs() > 4 && e < -6.0 {
                assert!(
                    s.flats.v[i],
                    "{edge}: ({x}, {z}) is dry land beside the shallows, {off} from the road"
                );
                reached[usize::from(off > 0)] += 1;
            }
            // By the sea they run on into it.
            if edge == "sea" && inner.contains(&k) && off.abs() > 4 && e < 12.0 {
                assert!(
                    s.flats.v[i] || s.water.v[i] != NO_WATER,
                    "({x}, {z}): land between the flats and the sea"
                );
            }
            // The treeline stands on dry ground.
            if edge == "forest" && s.wall.v[i] != NO_WATER {
                assert!(
                    s.water.v[i] == NO_WATER,
                    "a tree in the water at ({x}, {z}): e {e}, flats {}, water {}, ground {}",
                    s.flats.v[i],
                    s.water.v[i],
                    s.surface.v[i]
                );
            }
        }
        assert!(
            reached.iter().all(|&n| n > 60),
            "{edge}: flats on both sides of the road: {reached:?}"
        );
        o.terrain.water_is_stable().unwrap();
        water_is_a_fixed_point(&o);
        no_way_out(&o);
    }
}

/// Near and far terrain meet at the seam (terrain v6): the near land keeps its own gentle
/// relief right up to it (no even ramp from the road to the mountains: v5's flat floor and
/// the experiment's single hillside), and the mountains rise past it.
#[test]
fn far_terrain_rises_past_the_seam() {
    let o = sample();
    let s = o.terrain.shaped();
    let g = &s.surface;
    let cliffs = |i: usize| super::shape::edge_of(&s.edges.v[i]) == features::Edge::Cliffs;
    let (mut inner, mut seam, mut beyond, mut steps) =
        (Vec::new(), Vec::new(), Vec::new(), Vec::new());
    for i in 0..g.v.len() {
        if !cliffs(i) || s.water.v[i] != NO_WATER || s.road.v[i] != 0 || s.mountain.v[i] {
            continue;
        }
        let e = s.strip.v[i] - s.band_start.v[i];
        let (x, z) = g.xz(i);
        if (-14.0..-6.0).contains(&e) {
            inner.push(g.v[i]);
            for (dx, dz) in [(4, 0), (0, 4)] {
                if let Some(j) = g.idx(x + dx, z + dz)
                    && s.strip.v[j] - s.band_start.v[j] < -6.0
                {
                    steps.push((g.v[j] - g.v[i]).abs());
                }
            }
        } else if (-2.0..2.0).contains(&e) {
            seam.push(g.v[i]);
        } else if (30.0..40.0).contains(&e) {
            beyond.push(g.v[i]);
        }
    }
    let med = |mut v: Vec<i32>| {
        v.sort_unstable();
        v[v.len() / 2]
    };
    steps.sort_unstable();
    // (The steepest tenth is landforms' flanks: the hill, the lake, the river's valley.)
    let p75 = steps[steps.len() * 3 / 4];
    let (a, b, c) = (med(inner), med(seam), med(beyond));
    eprintln!(
        "near land {a}, at the seam {b}, 30 to 40 past it {c}; near rise over 4 blocks p75 {p75}"
    );
    // The near land is gentle: no even ramp up to the mountains across it.
    assert!(p75 <= 1, "the near land climbs {p75} in 4 blocks (p75)");
    assert!(b - a <= 4, "the land climbs {} toward the seam", b - a);
    // Past the seam, the mountains.
    assert!(
        c - b >= 8,
        "30 to 40 past the seam the land stands only {} higher",
        c - b
    );
}

/// Buildings on a slope (`examples/slope`) dig in (terrain v6): each stands at the median of
/// the ground under its walls, a foundation shows on the low side, and on the high side the
/// ground is cut back to the floor: nothing stands above the floor slab against its walls, and
/// the way out of every door leads to the road.
#[test]
fn buildings_dig_into_a_slope() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("examples/slope/map.rml");
    let o = run_checked(&crate::check::check_path(&path), 42).unwrap();
    // The houses stand on the hill's flank on purpose (`at="slope"`); the cottage across the
    // road keeps off it.
    assert!(o.slope_kids.len() >= 3, "{:?}", o.slope_kids);
    skirts_are_kept_clear(&o);
    let s = o.terrain.shaped();
    let road = s.route[s.route.len() / 2];
    let mut sloped = 0;
    for (p, cells, stand, doors) in &o.shells {
        let slab = stand - 1;
        let mut nat: Vec<i32> = cells.iter().map(|&(x, z)| s.natural.at(x, z)).collect();
        nat.sort_unstable();
        let (lo, hi) = (nat[0], nat[nat.len() - 1]);
        let (q1, q3) = (nat[nat.len() / 4], nat[nat.len() * 3 / 4]);
        eprintln!(
            "{p}: natural {lo}..{hi} (quartiles {q1}..{q3}), slab {slab}: plinth {} cut {}",
            slab - lo,
            hi - slab
        );
        if hi - lo >= 3 {
            sloped += 1;
        }
        assert!(
            (q1..=q3).contains(&slab),
            "{p}: the floor slab {slab} isn't at the middle of the ground under it ({q1}..{q3})"
        );
        // Against the walls the ground is never above the floor slab.
        let set: std::collections::BTreeSet<(i32, i32)> = cells.iter().copied().collect();
        for &(x, z) in cells {
            for (dx, dz) in [(1, 0), (-1, 0), (0, 1), (0, -1)] {
                let c = (x + dx, z + dz);
                if !set.contains(&c) {
                    let g = s.surface.at(c.0, c.1);
                    assert!(
                        g <= slab,
                        "{p}: the ground at {c:?} stands {} over the floor slab",
                        g - slab
                    );
                }
            }
        }
        for &d in doors {
            assert!(
                walk::reaches(&o.terrain, &o.world, (road.0, road.1), d),
                "{p}: the door at {d:?} can't be walked to from the road"
            );
        }
    }
    assert!(sloped >= 2, "only {sloped} buildings stand on a slope");
}

/// No generated walls: no ridge one or two columns wide standing two or more above both
/// sides (a wall along a land edge), and no shore column standing two or more above the
/// water beside it with lower land behind it (a wall round the water). Barriers are invisible
/// blocks only (play-test of v4: a 2-high stone wall round the water near Gull's Tooth, from
/// raising the scenery's coasts). The world's raised rim aside.
fn no_walls(o: &Out) {
    let s = o.terrain.shaped();
    let g = &s.surface;
    let rim = 8;
    let h = |x: i32, z: i32| g.get(x, z).unwrap();
    let wet = |x: i32, z: i32| s.water.get(x, z).is_some_and(|w| w != shape::NO_WATER);
    let (mut shore, mut walled, mut ridges) = (0usize, Vec::new(), Vec::new());
    for z in g.z0 + rim..g.z0 + g.d as i32 - rim {
        for x in g.x0 + rim..g.x0 + g.w as i32 - rim {
            if wet(x, z) || s.road.get(x, z) != Some(0) || s.occupied.get(x, z) == Some(true) {
                continue;
            }
            let c = h(x, z);
            for (dx, dz) in [(1, 0), (-1, 0), (0, 1), (0, -1)] {
                if wet(x + dx, z + dz) {
                    shore += 1;
                    let level = s.water.get(x + dx, z + dz).unwrap();
                    let (bx, bz) = (x - dx, z - dz);
                    if c >= level + 2 && !wet(bx, bz) && h(bx, bz) < c {
                        walled.push((x, z));
                    }
                }
            }
            // One or two wide, two above both sides (not on the rough mountain over an
            // underground stretch, nor on a sea stack's ledged faces).
            let stack = o.forms.iter().any(|(p, lo, hi)| {
                p.ends_with("/sea_stack")
                    && (lo.0 - 12..=hi.0 + 12).contains(&x)
                    && (lo.1 - 12..=hi.1 + 12).contains(&z)
            });
            if s.mountain.get(x, z) == Some(true) || stack {
                continue;
            }
            for (dx, dz) in [(1, 0), (0, 1)] {
                for width in 1..=2 {
                    let after = (x + dx * width, z + dz * width);
                    let top = (0..width).map(|k| h(x + dx * k, z + dz * k)).min().unwrap();
                    if top >= h(x - dx, z - dz) + 2 && top >= h(after.0, after.1) + 2 {
                        ridges.push((x, z));
                    }
                }
            }
        }
    }
    eprintln!(
        "walls: {} of {shore} shore columns stand 2 over the water with lower land behind, {} ridge columns",
        walled.len(),
        ridges.len()
    );
    assert!(
        walled.len() * 50 <= shore,
        "{} of {shore} shore columns wall the water in, e.g. {:?}",
        walled.len(),
        &walled[..walled.len().min(8)]
    );
    assert!(
        ridges.len() <= 20,
        "{} columns are walls (a narrow ridge two above both sides), e.g. {:?}",
        ridges.len(),
        &ridges[..ridges.len().min(8)]
    );
}

/// No seams in the land: no straight line of 2+ block steps in otherwise gentle land (a
/// step much steeper than the land either side of it) (play-test of v4: across the road either side of Emberwick, steps of 1 to 3 blocks of
/// bare rock where the land's level came from the nearest road point, which jumps from one
/// bend of a winding road to another far from it). Counted per line across x and along z;
/// the mountains over underground stretches (their mouths' cliffs) and the world's raised rim
/// aside.
fn no_seams(o: &Out) {
    let s = o.terrain.shaped();
    let g = &s.surface;
    let rim = 8;
    let (x0, x1) = (g.x0 + rim, g.x0 + g.w as i32 - 1 - rim);
    let (z0, z1) = (g.z0 + rim, g.z0 + g.d as i32 - 1 - rim);
    let h = |x: i32, z: i32| g.get(x, z).unwrap();
    let dry = |x: i32, z: i32| {
        s.water.get(x, z) == Some(shape::NO_WATER)
            && s.water.get(x + 1, z) == Some(shape::NO_WATER)
            && s.water.get(x, z + 1) == Some(shape::NO_WATER)
    };
    // A step of 2 or more between a and b, much steeper than the land either side of it.
    let seam = |o: i32, a: i32, b: i32, c: i32| {
        let step = (b - a).abs();
        step >= 2 && 2 * step - (a - o).abs() - (c - b).abs() >= 3
    };
    let mut worst = (0, String::new());
    let mountain = |x: i32, z: i32| s.mountain.get(x, z) == Some(true);
    for x in x0..x1 {
        let n = (z0 + 1..z1)
            .filter(|&z| {
                !mountain(x, z)
                    && !mountain(x + 1, z)
                    && dry(x, z)
                    && seam(h(x - 1, z), h(x, z), h(x + 1, z), h(x + 2, z))
                    && (h(x, z + 1) - h(x, z - 1)).abs() <= 1
            })
            .count();
        if n > worst.0 {
            worst = (n, format!("across x {x}|{}", x + 1));
        }
    }
    for z in z0..z1 {
        let xs: Vec<i32> = (x0 + 1..x1)
            .filter(|&x| {
                !mountain(x, z)
                    && dry(x, z)
                    && seam(h(x, z - 1), h(x, z), h(x, z + 1), h(x, z + 2))
                    && (h(x + 1, z) - h(x - 1, z)).abs() <= 1
            })
            .collect();
        if xs.len() > worst.0 {
            worst = (xs.len(), format!("along z {z}|{} (x {xs:?})", z + 1));
        }
    }
    eprintln!("the worst seam: {} columns {}", worst.0, worst.1);
    assert!(
        worst.0 <= 20,
        "a seam: {} columns step 2 or more {} where the land along it is smooth",
        worst.0,
        worst.1
    );
}

/// The Underdelve's road slopes in its natural stretches of cave and is level where something
/// stands on it (the hall, the shrine): play-test of v4, where it kept one level all through.
fn cave_road_slopes(o: &Out) {
    let s = o.terrain.shaped();
    let &(a, b) = s.caves.stretches_k.first().expect("the Underdelve");
    let inside: Vec<i32> = s.route[a..=b].iter().map(|r| r.2).collect();
    let (lo, hi) = (inside.iter().min().unwrap(), inside.iter().max().unwrap());
    assert!(
        hi - lo >= 4,
        "the road inside keeps within {} half blocks",
        hi - lo
    );
    for end in ["/hall_floor", "/delve_shrine"] {
        let (_, g) = s
            .sites
            .iter()
            .find(|(p, _)| p.to_string().contains(end) && (a..=b).contains(&p_k(p, s)))
            .unwrap_or_else(|| panic!("{end} inside"));
        let under: Vec<i32> = s
            .route
            .iter()
            .filter(|r| {
                (g.min.0..=g.max.0).contains(&r.0) && (g.min.1 - 1..=g.max.1 + 1).contains(&r.1)
            })
            .map(|r| r.2)
            .collect();
        assert!(
            under.iter().all(|&v| v == under[0]),
            "the road under {end} isn't level: {under:?}"
        );
    }
}

/// The route point nearest a site's middle.
fn p_k(p: &Path, s: &shape::Shaped) -> usize {
    let g = &s.sites[p];
    nearest_k(s, (g.min.0 + g.max.0) / 2, (g.min.1 + g.max.1) / 2)
}

/// The route point nearest a column.
fn nearest_k(s: &shape::Shaped, x: i32, z: i32) -> usize {
    (0..s.route.len())
        .min_by_key(|&k| {
            let (rx, rz, _) = s.route[k];
            ((rx - x).pow(2) + (rz - z).pow(2), k)
        })
        .unwrap_or(0)
}

/// The Underdelve's side chambers stand at the ends of their side paths: the walk from the
/// hall to each goes along a corridor of carved rock at least 7 blocks long (play-test of v4:
/// the chambers stood right against the hall), never a shortcut.
fn side_chambers_have_corridors(o: &Out) {
    let s = o.terrain.shaped();
    let caves = &s.caves;
    let find = |name: &str| -> Vec<&SiteGround> {
        s.sites
            .iter()
            .filter(|(p, _)| p.to_string().contains(name))
            .map(|(_, g)| g)
            .collect()
    };
    let hall = find("/hall_floor");
    assert_eq!(hall.len(), 1, "the hall's floor");
    let hall = hall[0];
    let mut chambers: Vec<&SiteGround> = find("/valve_chamber");
    chambers.extend(find("/foreman_office"));
    // A chamber may be several sites (the building, its contents): one footprint per chamber.
    chambers.retain(|g| g.max.0 - g.min.0 >= 6 && g.max.1 - g.min.1 >= 6);
    chambers.sort_by_key(|g| (g.min, g.max));
    chambers.dedup_by_key(|g| (g.min, g.max));
    assert!(
        chambers.len() >= 4,
        "four side chambers, found {}",
        chambers.len()
    );
    // Carved distance from the hall (a flood over carved columns, 4-connected).
    let mut dist = caves.cells.like(i32::MAX);
    let mut queue = std::collections::VecDeque::new();
    for z in hall.min.1..=hall.max.1 {
        for x in hall.min.0..=hall.max.0 {
            if let Some(i) = dist.idx(x, z) {
                dist.v[i] = 0;
                queue.push_back((x, z));
            }
        }
    }
    let mut guard = 0;
    while let Some((x, z)) = queue.pop_front() {
        guard += 1;
        assert!(guard < 10_000_000, "flood guard");
        let d = dist.get(x, z).unwrap();
        for (nx, nz) in [(x + 1, z), (x - 1, z), (x, z + 1), (x, z - 1)] {
            let Some(j) = dist.idx(nx, nz) else { continue };
            if dist.v[j] == i32::MAX && caves.cells.v[j].carved() {
                dist.v[j] = d + 1;
                queue.push_back((nx, nz));
            }
        }
    }
    for g in chambers {
        let near = (g.min.1..=g.max.1)
            .flat_map(|z| (g.min.0..=g.max.0).map(move |x| (x, z)))
            .filter_map(|(x, z)| dist.get(x, z))
            .min()
            .unwrap();
        eprintln!(
            "chamber at {:?}: {near} blocks of corridor from the hall",
            g.min
        );
        assert!(
            (7..i32::MAX).contains(&near),
            "the chamber at {:?} .. {:?} is {near} blocks from the hall, not at the end of a corridor",
            g.min,
            g.max
        );
    }
}

/// Gull's Tooth's causeway: the road runs on it a block over the water, walkable (no step
/// over a block), with shallow water on both sides (still: the map's water is checked
/// block by block above).
fn causeway_holds(o: &Out) {
    let s = o.terrain.shaped();
    let (_, lo, hi) = o
        .forms
        .iter()
        .find(|f| f.0.ends_with("/shallows"))
        .expect("the causeway's shallows");
    let mut prev: Option<i32> = None;
    let mut wet_sides = 0;
    for &(x, z, _) in s
        .route
        .iter()
        .filter(|r| (lo.0 + 2..=hi.0 - 2).contains(&r.0))
    {
        let feet = walk::feet_at(&o.terrain, &o.world, x, z).expect("a place on the causeway");
        // A block over the sea (a slab where the road starts to climb off it).
        assert!(
            (SEA_LEVEL + 2..=SEA_LEVEL + 3).contains(&feet),
            "the causeway at ({x}, {z}) stands at {feet}, not a block over the sea"
        );
        if let Some(p) = prev {
            assert!((feet - p).abs() <= 1, "a step on the causeway at x {x}");
        }
        prev = Some(feet);
        let wet = |dz: i32| s.water.get(x, z + dz).is_some_and(|w| w != shape::NO_WATER);
        // Water within a few blocks of the road on each side (a sandbar may break the
        // surface right beside it).
        let side = |sign: i32| (2..=6).any(|d| wet(sign * d));
        wet_sides += usize::from(side(-1) && side(1));
    }
    let len = (hi.0 - lo.0 - 3) as usize;
    assert!(
        wet_sides * 4 >= len * 3,
        "water on both sides along {wet_sides} of {len} blocks"
    );
    // Tidal flats: most of the water over them a block deep (wadeable, the bed showing), and
    // a few sandbars breaking the surface (play-test of v4: 3 deep, read as open sea).
    let (mut deep1, mut wet, mut bars, mut grass) = (0, 0, 0, 0);
    for (i, _) in s.flats.v.iter().enumerate().filter(|(_, f)| **f) {
        let (x, z) = s.flats.xz(i);
        if s.water.v[i] == shape::NO_WATER {
            bars += usize::from(s.surface.v[i] <= SEA_LEVEL + 1 && s.road.v[i] == 0);
            continue;
        }
        wet += 1;
        deep1 += usize::from(s.water.v[i] - s.surface.v[i] == 1);
        grass +=
            usize::from(id_at(&o.world, BlockPos::new(x, s.water.v[i], z)).ends_with("seagrass"));
    }
    eprintln!(
        "flats: {deep1} of {wet} wet columns a block deep, {bars} sandbar columns, {grass} with seagrass"
    );
    assert!(
        deep1 * 4 >= wet * 3,
        "{deep1} of {wet} flats columns are a block deep"
    );
    assert!(
        bars > 10 && bars * 5 < wet,
        "{bars} sandbar columns on {wet} of water"
    );
    assert!(grass * 10 > wet, "seagrass on {grass} of {wet} columns");
}

/// Emberwick's village: buildings meet the ground as it is (no pads), the square is paved
/// ground eased toward its level, never a platform; the land around isn't raised.
fn village_keeps_its_ground(o: &Out) {
    let s = o.terrain.shaped();
    let sites: Vec<(&Path, &SiteGround)> = s
        .sites
        .iter()
        .filter(|(p, _)| p.to_string().contains("village"))
        .collect();
    assert!(sites.len() > 5, "the village's sites");
    let x0 = sites.iter().map(|(_, g)| g.min.0).min().unwrap() - 6;
    let z0 = sites.iter().map(|(_, g)| g.min.1).min().unwrap() - 6;
    let x1 = sites.iter().map(|(_, g)| g.max.0).max().unwrap() + 6;
    let z1 = sites.iter().map(|(_, g)| g.max.1).max().unwrap() + 6;
    let (mut changed, mut total, mut raise, mut cut, mut sum) = (0, 0, 0, 0, 0);
    for z in z0..=z1 {
        for x in x0..=x1 {
            let i = s.surface.idx(x, z).unwrap();
            if s.road.v[i] != 0 {
                continue;
            }
            let dh = s.surface.v[i] - s.natural.v[i];
            total += 1;
            if dh != 0 {
                changed += 1;
                sum += dh.abs();
            }
            raise = raise.max(dh);
            cut = cut.max(-dh);
        }
    }
    eprintln!(
        "village ground: {changed} of {total} columns changed (sum {sum}), max raise {raise}, max cut {cut}"
    );
    assert!(
        raise <= 1,
        "the village's ground is raised {raise} blocks somewhere"
    );
    assert!(changed * 5 <= total, "{changed} of {total} columns changed");
}

/// A map with an underground area between two plain ones: an entrance on the road, a worked
/// room on it with side areas (a building and a chest) off it, and a gallery.
fn underground_source(edge: &str) -> String {
    format!(
        r#"
component mouth() -> Prop {{
    fn build(box: Box) {{
        for x in -4..5 {{
            for z in 0..5 {{
                box.set(x, -1, z, "gravel");
            }}
        }}
    }}
}}
component vault() -> Prop {{
    fn build(box: Box) {{
        for x in 0..13 {{
            for z in 0..11 {{
                box.set(x, -1, z, "polished_andesite");
            }}
        }}
        for y in 0..8 {{
            box.set(3, y, 3, "stone_bricks");
            box.set(9, y, 7, "stone_bricks");
        }}
    }}
}}
component gallery() -> Prop {{
    fn build(box: Box) {{
        for x in 0..5 {{
            for z in 0..12 {{
                box.set(x, -1, z, "gravel");
            }}
        }}
        box.set(0, 3, 4, "oak_planks");
    }}
}}
component tmap() {{
    <map title="T" edge="{edge}">
        <area length={{40}} biome="meadow">
            <chest side="left"/>
        </area>
        <area underground length={{90}} biome="meadow" palette.wall="stone_bricks">
            <mouth/>
            <group layout="route">
                <vault side="center" cave="worked"/>
                <area side="left">
                    <building size={{7x7}} story={{4}} walls="stone">
                        <floor><room door="street"><chest/></room></floor>
                        <roof kind="flat"/>
                    </building>
                </area>
                <area side="right">
                    <chest/>
                </area>
            </group>
            <gallery/>
        </area>
        <area length={{40}} biome="meadow">
            <chest side="left"/>
        </area>
    </map>
}}
"#
    )
}

fn underground(seed: u64) -> Out {
    run(&underground_source("cliffs"), seed).unwrap_or_else(|d| panic!("{d:?}"))
}

/// Everything carved is enclosed, covered and walkable (docs/TERRAIN.md, "Underground"):
/// - a walker inside steps out of the carved space only at the mouths;
/// - over every carved column the surface is at least `COVER` blocks above the air, and those
///   top `COVER` blocks are solid (no hole to the sky);
/// - the road through the mountain has room to walk on every column and climbs at most a
///   block per step, and a walker from the spawn gets through it to the road beyond.
fn underground_holds(o: &Out) {
    let s = o.terrain.shaped();
    let caves = &s.caves;
    assert!(!caves.stretches_k.is_empty(), "an underground stretch");
    let solid = |p: BlockPos| {
        let id = id_at(&o.world, p);
        id != "minecraft:air" && id != "minecraft:water"
    };
    for (i, c) in caves.cells.v.iter().enumerate() {
        if !c.carved() {
            continue;
        }
        let (x, z) = caves.cells.xz(i);
        let top = s.surface.v[i];
        assert!(
            top >= c.top + cave::COVER,
            "({x}, {z}): only {} blocks over the carved air (top {}, surface {top})",
            top - c.top,
            c.top
        );
        // A continuous crust: the top `COVER` blocks are solid (what a structure leaves open
        // below them, an arch at a mouth, is part of the carved space).
        for y in top + 1 - cave::COVER..=top {
            assert!(
                solid(BlockPos::new(x, y, z)),
                "({x}, {y}, {z}): a hole over the carved space (air top {}, surface {top}): {}",
                c.top,
                id_at(&o.world, BlockPos::new(x, y, z))
            );
        }
    }
    for &(k_in, k_out) in &caves.stretches_k {
        // Enclosed: from the middle of the road inside, the only ways out are at the mouths.
        // (The nearest point to the middle with nothing standing on it: inside what stands
        // there, the lowest place to stand is up on the mountain.)
        let mid = (k_in + k_out) / 2;
        let (mx, mz, _) = (0..=(k_out - k_in))
            .flat_map(|d| [mid + d, mid.saturating_sub(d)])
            .filter(|&k| (k_in..=k_out).contains(&k))
            .map(|k| s.route[k])
            .find(|&(x, z, _)| {
                let y = o.terrain.stand_y(x, z);
                (y..y + 2).all(|y| !walk::solid(&id_at(&o.world, BlockPos::new(x, y, z))))
            })
            .expect("a free point on the road inside");
        let exits = walk::cave_exits(&o.terrain, &o.world, (mx, mz));
        assert!(!exits.is_empty(), "the way out through the mouths");
        for &(x, y, z) in &exits {
            let k = nearest_k(s, x, z);
            assert!(
                k <= k_in + 1 || k + 1 >= k_out,
                "a way out of the carved space at ({x}, {y}, {z}) (road point {k}), between the mouths at {k_in} and {k_out}"
            );
        }
        // Walkable: no step over a block, and headroom on the road in the tunnel (in rooms
        // what stands there may be on the line: the walk below goes round it).
        let mut prev: Option<i32> = None;
        for &(x, z, _) in &s.route[k_in..=k_out] {
            // On the carved floor (a room's floor is level, the road may climb a little).
            let feet = o.terrain.stand_y(x, z);
            let cell = caves.cells.get(x, z).expect("in the grid");
            assert!(cell.carved(), "({x}, {z}): the road inside isn't carved");
            assert_eq!(feet, cell.feet(), "({x}, {z})");
            let tunnel = caves.cells.get(x, z).is_some_and(|c| c.road);
            for y in (feet..feet + 2).filter(|_| tunnel) {
                let id = id_at(&o.world, BlockPos::new(x, y, z));
                assert!(
                    !walk::solid(&id) || id.ends_with("_slab"),
                    "({x}, {y}, {z}): {id} in the way on the road through the mountain"
                );
            }
            if let Some(p) = prev {
                assert!(
                    (feet - p).abs() <= 1,
                    "a step of {} at ({x}, {z})",
                    feet - p
                );
            }
            prev = Some(feet);
        }
    }
    // Through it: the walk from the spawn reaches the road past the last mouth.
    let (way, _) = walk::escape(&o.terrain, &o.world, (o.spawn.x, o.spawn.z), true);
    assert!(way.is_none(), "no way out of the map");
    // Nobody climbs onto the mountain over what is carved.
    let over = walk::over_caves(&o.terrain, &o.world, (o.spawn.x, o.spawn.z));
    assert!(
        over.is_empty(),
        "{} places on the mountain over carved space can be walked to, e.g. {:?}",
        over.len(),
        &over[..over.len().min(5)]
    );
    let last = caves.stretches_k.iter().map(|s| s.1).max().unwrap();
    let past = s.route.get(last + 6).expect("road beyond");
    // A grate (iron bars: the lamplighter's sluice grate while the hall is flooded) closes
    // the way completely; with it gone (drained) the way is open. (Play-test of v4: the grate
    // stood in the hall and you could walk round it.)
    let bars: Vec<BlockPos> = caves
        .cells
        .v
        .iter()
        .enumerate()
        .filter(|(_, c)| c.carved())
        .flat_map(|(i, c)| {
            let (x, z) = caves.cells.xz(i);
            (c.floor..=c.top + 1).map(move |y| BlockPos::new(x, y, z))
        })
        .filter(|&p| id_at(&o.world, p) == "minecraft:iron_bars")
        .collect();
    let reach = |w: &crate::world::World| {
        walk::reaches(&o.terrain, w, (o.spawn.x, o.spawn.z), (past.0, past.1))
    };
    let mut open = o.world.clone();
    let air = open.block(&crate::world::BlockState::parse("air").unwrap());
    for &p in &bars {
        open.set_block(p, air).unwrap();
    }
    if !bars.is_empty()
        && let Some(way) = walk::way_to(
            &o.terrain,
            &o.world,
            (o.spawn.x, o.spawn.z),
            (past.0, past.1),
        )
    {
        // Where the way goes into and out of the carved space.
        let carved =
            |&(x, _, z): &(i32, i32, i32)| caves.cells.get(x, z).is_some_and(|c| c.carved());
        let turns: Vec<_> = way
            .windows(2)
            .filter(|w| carved(&w[0]) != carved(&w[1]))
            .map(|w| (w[1], if carved(&w[1]) { "in" } else { "out" }))
            .collect();
        panic!(
            "the grate is shut, but the road beyond the mountain can be walked to: {} steps, \
             into and out of the carved space at {turns:?}",
            way.len(),
        );
    }
    assert!(
        reach(&open),
        "the road beyond the mountain can be walked to from the spawn (the grate open)"
    );
    for &(k_in, k_out) in &caves.stretches_k {
        // Through each mouth the road's height changes by at most a block per step (the
        // play-test found a block down, two up and one up at a mouth: what stood at the mouth
        // had a level of its own).
        let n = s.route.len();
        let near_mouth =
            |k: usize| k + 16 >= k_in && k <= k_in + 4 || k + 4 >= k_out && k <= k_out + 16;
        let mut prev: Option<(usize, i32)> = None;
        for k in (0..n).filter(|&k| near_mouth(k)) {
            let (x, z, _) = s.route[k];
            // (Over what stands on the road, a shrine, the road isn't walked.)
            let on = id_at(&o.world, BlockPos::new(x, o.terrain.stand_y(x, z), z));
            if walk::solid(&on) {
                prev = None;
                continue;
            }
            let feet = walk::feet_at(&o.terrain, &o.world, x, z).expect("a place on the road");
            if let Some((pk, p)) = prev
                && pk + 1 == k
            {
                assert!(
                    (feet - p).abs() <= 1,
                    "the road steps {} at ({x}, {z}) by a mouth",
                    feet - p
                );
            }
            prev = Some((k, feet));
        }
        // Everything standing inside can be walked to from the road (the side chambers off
        // the hall: their passages are carved).
        let (mx, mz, _) = s.route[(k_in + k_out) / 2];
        for sg in s.sites.values() {
            let c = ((sg.min.0 + sg.max.0) / 2, (sg.min.1 + sg.max.1) / 2);
            if !(k_in..=k_out).contains(&nearest_k(s, c.0, c.1))
                || !caves.cells.get(c.0, c.1).is_some_and(|c| c.carved())
            {
                continue;
            }
            assert!(
                walk::reaches(&o.terrain, &open, (mx, mz), c),
                "can't walk from the road inside to what stands at {c:?} ({:?} .. {:?})",
                sg.min,
                sg.max
            );
        }
    }
    no_climbing_the_mountains(o);
    mouths_in_rock(o);
}

/// Terrain v7: a hill beside the road sets no level for it (v6 ran the road at Emberwick's
/// hilltop beside it, a strip of land pulled up with a hole between hill and road): along
/// the stretch abreast of every hill the road is within 2 blocks of the land as it was
/// before the road, and well below the hill's top.
fn the_road_keeps_to_the_land_beside_hills(o: &Out) {
    let s = o.terrain.shaped();
    let mut seen = 0;
    for (p, cells) in &s.outlines {
        let top = {
            let mut v: Vec<i32> = cells
                .iter()
                .filter_map(|&(x, z)| s.surface.get(x, z))
                .collect();
            v.sort_unstable();
            v.get(v.len() / 2).copied().unwrap_or(0)
        };
        let near = |x: i32, z: i32| {
            cells
                .iter()
                .any(|&(cx, cz)| (cx - x).abs() <= 45 && (cz - z).abs() <= 45)
        };
        // (Only hills that stand well above the road: an islet in a marsh is a hummock.)
        let lowest = s
            .route
            .iter()
            .filter(|r| near(r.0, r.1))
            .map(|r| r.2 / 2)
            .min()
            .unwrap_or(top);
        if top - lowest < 6 {
            continue;
        }
        for &(x, z, h) in s.route.iter().filter(|r| near(r.0, r.1)) {
            if cells.contains(&(x, z)) {
                continue; // (the road crosses it: it may run at its top)
            }
            seen += 1;
            let land = s.land.at(x, z);
            assert!(
                (h / 2 - land).abs() <= 2,
                "beside the hill {p} the road at ({x}, {z}) is at y {} on land at {land}",
                h / 2
            );
            assert!(
                h / 2 <= top - 4,
                "beside the hill {p} the road at ({x}, {z}) climbs to y {} (its top: {top})",
                h / 2
            );
        }
    }
    assert!(seen > 0, "no road beside a hill");
}

/// Terrain v7: a hill's skirt (its slope) is part of its footprint for what stands beside
/// it: no site that isn't the hill's own stands within its laid-out box (its top and skirt),
/// so nothing lands on its flank by accident (the arrival and the thicket did at
/// Emberwick). What the hill holds `at="slope"` stands on the flank: in the box, off the top.
fn skirts_are_kept_clear(o: &Out) {
    let s = o.terrain.shaped();
    let mut seen = 0;
    for (p, lo, hi) in &o.forms {
        let Some(cells) = s
            .outlines
            .iter()
            .find(|(q, _)| q.to_string() == *p)
            .map(|(_, c)| c)
        else {
            continue;
        };
        seen += 1;
        for (q, sg) in &s.sites {
            let q = q.to_string();
            let overlaps =
                sg.min.0 <= hi.0 && sg.max.0 >= lo.0 && sg.min.1 <= hi.1 && sg.max.1 >= lo.1;
            if q.starts_with(&format!("{p}/")) {
                continue;
            }
            assert!(
                !overlaps,
                "{q} ({:?}..{:?}) stands on the skirt of the hill {p} ({lo:?}..{hi:?})",
                sg.min, sg.max
            );
        }
        // The hill's own things at `at="slope"`: off its top.
        for (q, _, min) in o
            .leaves
            .iter()
            .filter(|l| l.0.starts_with(&format!("{p}/")))
        {
            let on_slope = o
                .slope_kids
                .iter()
                .any(|k| q.starts_with(&format!("{k}/")) || q == k);
            if on_slope {
                assert!(
                    !cells.contains(&(min.x, min.z)),
                    "{q} is at `slope` but stands on the hill's top"
                );
            }
        }
    }
    assert!(seen > 0, "no hill");
}

/// Villages on low and tall hills, on either side of the road and beside a road off the grid:
/// every access road winds up its hill and stays walkable (user, 2026-12-02: the path up
/// Emberwick's hill was a straight line).
#[test]
fn access_roads_wind_up_their_hills() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/maps/access_probe.rml");
    let checked = crate::check::check_path(&path);
    for seed in 0..3 {
        let o = run_checked(&checked, seed).unwrap_or_else(|d| panic!("{d:?}"));
        let s = o.terrain.shaped();
        assert_eq!(s.access.len(), 3, "an access road per hill");
        access_roads_are_walkable(&o);
        access_roads_wind(&o);
        // Each gets to the top of its own hill, and a player can walk it there.
        for (hill, top) in &s.outlines {
            let ends = s.access.iter().map(|a| a[a.len() - 1]);
            let (d, end) = ends
                .map(|e| {
                    let d = top
                        .iter()
                        .map(|c| (c.0 - e.0).abs().max((c.1 - e.1).abs()))
                        .min()
                        .expect("a top");
                    (d, (e.0, e.1))
                })
                .min()
                .expect("access roads");
            assert!(d <= 4, "seed {seed}: no access road up to {hill} ({d} off)");
            assert!(
                walk::reaches(&o.terrain, &o.world, (o.spawn.x, o.spawn.z), end),
                "seed {seed}: can't walk up to {hill} at {end:?}"
            );
        }
    }
}

/// No access road is a straight line: it swings at least 4 blocks off the line between its
/// ends.
fn access_roads_wind(o: &Out) {
    for a in &o.terrain.shaped().access {
        let (p, q) = (a[0], a[a.len() - 1]);
        let (dx, dz) = (f64::from(q.0 - p.0), f64::from(q.1 - p.1));
        let off = a
            .iter()
            .map(|c| (dx * f64::from(c.1 - p.1) - dz * f64::from(c.0 - p.0)).abs() / dx.hypot(dz))
            .fold(0.0, f64::max);
        assert!(
            off >= 4.0,
            "the access road from ({}, {}) to ({}, {}) keeps within {off:.1} of a straight line",
            p.0,
            p.1,
            q.0,
            q.1
        );
    }
}

/// Terrain v7: a village on a hill beside the road is reached by an access road from the
/// road to its gate, walkable under the road's slope rules: a step of at most a half block
/// (a slab) from one cell to the next, at most a block of climb in any 3 cells, from the
/// road's level where it leaves the road to the gate's.
fn access_roads_are_walkable(o: &Out) {
    let s = o.terrain.shaped();
    assert!(!s.access.is_empty(), "no access road");
    for a in &s.access {
        let first = a[0];
        let (k, width) = s
            .route
            .iter()
            .zip(&o.widths)
            .min_by_key(|(r, _)| (r.0 - first.0).abs() + (r.1 - first.1).abs())
            .expect("a road");
        assert!(
            (k.0 - first.0).abs() + (k.1 - first.1).abs() <= 1 + width.paved,
            "the access road starts at ({}, {}), off the road",
            first.0,
            first.1
        );
        assert_eq!(
            first.2 / 2,
            k.2 / 2,
            "the access road leaves the road at its level"
        );
        for w in a.windows(2) {
            assert!(
                (w[1].2 - w[0].2).abs() <= 1,
                "a step too high on the access road: {w:?}"
            );
        }
        for k in 3..a.len() {
            assert!(
                (a[k].2 - a[k - 3].2).abs() <= 2,
                "the access road climbs more than a block in 3 at ({}, {}): {:?}",
                a[k].0,
                a[k].1,
                &a[k.saturating_sub(8)..(k + 6).min(a.len())]
            );
        }
        // Painted: every cell of it is road at its level, a slab where it is half a step.
        for &(x, z, h) in a {
            let i = s.surface.idx(x, z).expect("in the world");
            assert_eq!(s.road.v[i], 1, "({x}, {z}) of the access road isn't road");
            assert_eq!(s.surface.v[i], h / 2, "({x}, {z}) of the access road");
            assert_eq!(s.slab.v[i], h % 2 != 0, "({x}, {z}): slab");
        }
    }
}

/// ...and it ends at the village's gate, level with it.
fn the_access_road_climbs_to_the_gate(o: &Out) {
    access_roads_are_walkable(o);
    let s = o.terrain.shaped();
    for a in &s.access {
        let last = a[a.len() - 1];
        let (gp, gate) = s
            .sites
            .iter()
            .filter(|(p, _)| p.to_string().contains("/gate"))
            .min_by_key(|(_, g)| {
                (g.min.0 - last.0).max(last.0 - g.max.0).max(0)
                    + (g.min.1 - last.1).max(last.1 - g.max.1).max(0)
            })
            .expect("a gate");
        let off = (gate.min.0 - last.0).max(last.0 - gate.max.0).max(0)
            + (gate.min.1 - last.1).max(last.1 - gate.max.1).max(0);
        assert!(off <= 3, "the access road ends {off} blocks from {gp}");
        assert!(
            (gate.floor_y - 1 - last.2 / 2).abs() <= 1,
            "the gate {gp} stands at {} and the access road ends at {}",
            gate.floor_y - 1,
            last.2 / 2
        );
    }
}

/// Terrain v7: a hill's top is shaped from what stands on it (the union of their footprints,
/// grown and smoothed), not its laid-out rectangle: it covers clearly less than its bounding
/// rectangle, and the rectangle's corners are off it.
fn hills_are_shaped_by_what_stands_on_them(o: &Out) {
    let s = o.terrain.shaped();
    let mut seen = 0;
    for (p, cells) in &s.outlines {
        if cells.len() < 200 {
            continue;
        }
        seen += 1;
        let x0 = cells.iter().map(|c| c.0).min().unwrap();
        let x1 = cells.iter().map(|c| c.0).max().unwrap();
        let z0 = cells.iter().map(|c| c.1).min().unwrap();
        let z1 = cells.iter().map(|c| c.1).max().unwrap();
        let rect = ((x1 - x0 + 1) * (z1 - z0 + 1)) as usize;
        assert!(
            cells.len() * 100 <= rect * 88,
            "the hill {p}'s top covers {} of its {rect}-column rectangle",
            cells.len()
        );
        let corners = [(x0, z0), (x1, z0), (x0, z1), (x1, z1)]
            .iter()
            .filter(|c| cells.contains(c))
            .count();
        assert!(
            corners <= 1,
            "the hill {p}'s top fills {corners} corners of its rectangle"
        );
    }
    assert!(seen > 0, "no large hill");
}

/// Each mouth sits at the mountain's own foot (docs/proposals/tunnel-mouths.md; play-test of
/// v4: the portals stood next to the mountain, not in it; v5 to v8 set them in a recess between
/// wings standing out of the mountain):
/// - over the opening (the carved columns 2 rows in, within 2 of the road's middle) the rock
///   stands at least the opening plus `COVER`, and 4 rows in, 9 to 12 blocks either side of the
///   road, at least 4 above the road (the mountain runs on along the flank either way);
/// - the road reaches the cliff's foot at the land's level: over the 8 points before the mouth
///   it is within 2 of the land as it was before the road;
/// - with no cutting and nothing standing out on the approach: 6 to 10 points out (past the
///   cliff's foot: its talus and the ragged face reach some 5 blocks out), nothing in the 6
///   columns past the road's paving either side stands more than 2 above both the land as it
///   was and the road.
fn mouths_in_rock(o: &Out) {
    let s = o.terrain.shaped();
    let n = s.route.len() as i32;
    for &(a, b) in &s.caves.stretches_k {
        for (km, dir) in [(a, 1), (b, -1)] {
            let (xm, zm, half) = s.route[km];
            let floor = half.div_euclid(2);
            // The mouth's frame (the road's direction there, snapped to the grid).
            let (sx, sz) = cave::grid_step(&s.route, km);
            let (ix, iz) = (sx * dir, sz * dir);
            let (px, pz) = (-iz, ix);
            let mut over = 0;
            for l in -2..=2 {
                let (x, z) = (xm + 2 * ix + l * px, zm + 2 * iz + l * pz);
                let i = s.surface.idx(x, z).unwrap();
                let c = s.caves.cells.v[i];
                if !c.carved() {
                    continue;
                }
                over += 1;
                let opening = c.top;
                assert!(
                    s.surface.v[i] >= opening + cave::COVER,
                    "the rock over the mouth at ({xm}, {zm}) stands {} above the road, the opening {}",
                    s.surface.v[i] - floor,
                    opening - floor
                );
            }
            assert!(over > 0, "no opening 2 rows into the mouth at ({xm}, {zm})");
            let (xi, zi, _) = s.route[(km as i32 + 4 * dir).clamp(0, n - 1) as usize];
            for side in [-1, 1] {
                let rock = (9..=12)
                    .map(|l| {
                        s.surface
                            .get(xi + side * l * px, zi + side * l * pz)
                            .unwrap()
                    })
                    .max()
                    .unwrap();
                assert!(
                    rock >= floor + 4,
                    "beside the mouth at ({xm}, {zm}) (side {side}) the cliff stands only {} above the road",
                    rock - floor
                );
            }
            for d in 1..=10 {
                let k = km as i32 - d * dir;
                if !(0..n).contains(&k) {
                    break;
                }
                let (x, z, h) = s.route[k as usize];
                let road = h.div_euclid(2);
                let land = s.land.get(x, z).unwrap();
                assert!(
                    d > 8 || (road - land).abs() <= 2,
                    "{d} before the mouth at ({xm}, {zm}) the road is at {road}, the land at {land}"
                );
                if d < 6 {
                    continue;
                }
                for side in [-1, 1] {
                    // The 6 columns past the road's paving.
                    let past = (1..=20)
                        .map(|l| (x + side * l * px, z + side * l * pz))
                        .skip_while(|&(x, z)| s.road.get(x, z) == Some(1))
                        .take(6);
                    for (x, z) in past {
                        let i = s.surface.idx(x, z).unwrap();
                        let y = s.surface.v[i];
                        assert!(
                            y <= s.land.v[i].max(road) + 2,
                            "({x}, {z}), {d} before the mouth at ({xm}, {zm}): the ground \
                             stands at {y}, the land was at {} and the road is at {road}",
                            s.land.v[i]
                        );
                    }
                }
            }
        }
    }
}

#[test]
fn an_underground_area_is_enclosed_covered_and_walkable() {
    for seed in [1, 7] {
        let o = underground(seed);
        underground_holds(&o);
        // The rooms, side areas and the building were carved for.
        let s = o.terrain.shaped();
        let carved = s.caves.cells.v.iter().filter(|c| c.carved()).count();
        assert!(carved > 400, "only {carved} columns carved");
        assert!(
            s.caves.cells.v.iter().any(|c| c.style > 0),
            "the worked room is dressed"
        );
        for (path, thing, at) in &o.leaves {
            if matches!(thing, Thing::Block) && path.contains("/area#2/") {
                // Blocks in the underground area stand on the carved floor.
                assert!(
                    s.caves.is_air(at.x, at.y, at.z),
                    "{path} at {at:?} isn't in carved space"
                );
            }
        }
    }
}

/// An underground area that turns (terrain v8): east into the mountain past a worked vault,
/// a right turn, south past a gallery with a side chamber, out through an exit portal. Its
/// portals pave their forecourts (`box.pave`) and stand a dressed face on the ground.
const UNDERGROUND_TURN: &str = r#"
component mouth(exit: bool = false) -> Prop {
    fn build(box: Box) {
        let face = if exit { 1 } else { 4 };
        let court = if exit { 2 } else { 0 };
        for x in -4..5 {
            for z in court..court + 4 {
                box.pave(x, z, "gravel");
            }
        }
        for x in -4..5 {
            for y in 0..7 {
                if x < -2 || x > 2 || y > 4 {
                    box.set(x, y, face, "stone_bricks");
                }
            }
        }
    }
}
component vault() -> Prop {
    fn build(box: Box) {
        for x in 0..11 {
            for z in 0..9 {
                box.set(x, -1, z, "polished_andesite");
            }
        }
        for y in 0..6 {
            box.set(2, y, 2, "stone_bricks");
            box.set(8, y, 6, "stone_bricks");
        }
    }
}
component gallery() -> Prop {
    fn build(box: Box) {
        for x in 0..5 {
            for z in 0..12 {
                box.set(x, -1, z, "gravel");
            }
        }
        box.set(0, 3, 4, "oak_planks");
    }
}
component tmap() {
    <map title="T" edge="cliffs">
        <area length={40} biome="meadow">
            <chest side="left"/>
        </area>
        <area underground length={110} biome="meadow" palette.wall="stone_bricks">
            <mouth/>
            <vault side="center" cave="worked"/>
            <turn dir="right"/>
            <gallery side="center"/>
            <area side="left">
                <chest/>
            </area>
            <mouth exit at="road_exit"/>
        </area>
        <area length={40} biome="meadow">
            <chest side="left"/>
        </area>
    </map>
}
"#;

/// Terrain v8: an underground area that turns is carved along its road's frame: enclosed,
/// covered and walkable like one running east, its mouths set in rock, no flats round them,
/// and the road inside turns (it heads east at one mouth and south at the other).
#[test]
fn an_underground_area_turns() {
    let o = run(UNDERGROUND_TURN, 3).unwrap_or_else(|d| panic!("{d:?}"));
    let s = o.terrain.shaped();
    let &(a, b) = s.caves.stretches_k.first().expect("an underground stretch");
    let (sa, sb) = (cave::grid_step(&s.route, a), cave::grid_step(&s.route, b));
    assert_eq!((sa, sb), ((1, 0), (0, 1)), "east in, south out");
    underground_holds(&o);
    // Everything in the area stands in carved space (the side chamber's chest too).
    for (path, thing, at) in &o.leaves {
        if matches!(thing, Thing::Block) && path.contains("/area#2/") {
            assert!(
                s.caves.is_air(at.x, at.y, at.z),
                "{path} at {at:?} isn't in carved space"
            );
        }
    }
    // The entrance's portal levels only its own row: its forecourt is paving on the ground
    // (the site's foot is the portal's face, not its whole footprint).
    let mouth = s
        .sites
        .iter()
        .find(|(p, _)| p.to_string().ends_with("area#2/mouth"))
        .map(|(_, g)| *g)
        .expect("the entrance");
    let foot = mouth_feet(&o);
    let span = |v: &[(i32, i32)], f: fn(&(i32, i32)) -> i32| {
        v.iter().map(f).max().unwrap() - v.iter().map(f).min().unwrap() + 1
    };
    assert!(!foot.is_empty(), "the portal stands on the ground");
    assert!(
        span(&foot, |c| c.0).min(span(&foot, |c| c.1)) == 1,
        "the portal's foot is one row: {foot:?} in {:?}..{:?}",
        mouth.min,
        mouth.max
    );
}

/// The columns the underground-turn map's entrance stands on the ground (`SiteIn::stands`).
fn mouth_feet(o: &Out) -> Vec<(i32, i32)> {
    o.stands
        .iter()
        .find(|(p, _)| p.ends_with("area#2/mouth"))
        .map(|(_, v)| v.clone())
        .unwrap_or_default()
}

#[test]
fn a_tunnels_supports_keep_clear_of_what_stands_in_it() {
    // A gallery with a beam over every other row and a shrine too deep to fit between them:
    // the beams give way where it stands (and none of its blocks are beam).
    let src = r#"
component shrine() -> Prop {
    fn build(box: Box) {
        for x in 0..5 { for z in 0..5 { for y in 0..6 { box.set(x, y, z, "stone_bricks"); } } }
    }
}
component gallery(children: [Prop | Entity] = []) {
    <group layout="room">{children}</group>
    fn build(box: Box) {
        for z in 0..14 {
            for x in 0..9 { box.set(x, -1, z, "gravel"); }
            if z % 2 == 0 {
                box.set(0, 0, z, "spruce_log");
                box.set(8, 0, z, "spruce_log");
                for x in 0..9 { box.set(x, 4, z, "spruce_planks"); }
            }
        }
    }
}
component tmap() {
    <map title="T" edge="forest">
        <area length={40} underground>
            <gallery><shrine/></gallery>
        </area>
        <area length={30}>
            <chest side="left"/>
        </area>
    </map>
}
"#;
    let o = run(src, 1).unwrap_or_else(|d| panic!("{d:?}"));
    let (_, _, at) = o
        .leaves
        .iter()
        .find(|(p, _, _)| p.ends_with("/shrine"))
        .expect("the shrine");
    let mut stone = 0;
    for x in at.x..at.x + 5 {
        for z in at.z..at.z + 5 {
            for y in at.y..at.y + 6 {
                let id = id_at(&o.world, BlockPos::new(x, y, z));
                assert_ne!(
                    id, "minecraft:spruce_planks",
                    "a beam through the shrine at ({x}, {y}, {z})"
                );
                stone += usize::from(id == "minecraft:stone_bricks");
            }
        }
    }
    assert_eq!(stone, 150, "the shrine stands whole");
    underground_holds(&o);
}

#[test]
fn an_underground_area_is_deterministic() {
    let a = underground(3);
    let b = underground(3);
    assert!(a.terrain.shaped().caves.cells == b.terrain.shaped().caves.cells);
    assert!(a.terrain.shaped().surface == b.terrain.shaped().surface);
    let files = |o: &Out| {
        let level = crate::world::LevelSettings::adventure("t", 0, o.spawn);
        let packs: [crate::datapack::Datapack; 0] = [];
        crate::world::render(&o.world, &level, &packs, "w").unwrap()
    };
    assert!(files(&a) == files(&b), "same sources and seed, same bytes");
}

#[test]
fn a_forest_map_makes_room_for_an_underground_area() {
    // No mountains beyond the edge: the mountain over the tunnel is raised for it alone.
    underground_holds(&run(&underground_source("forest"), 2).unwrap_or_else(|d| panic!("{d:?}")));
}

/// Nothing reachable lies in far terrain (terrain v6: the barrier is the seam between the near
/// land and the mountains, forest and sea beyond): no dry place a player can walk to from the
/// spawn (outside the carved space) is past the seam, nor on the mountain over a tunnel. (The
/// play-test of the underground work found ways up the mountain around a tunnel mouth and
/// near the treeline; v5 measured "more than 12 above the road" instead.)
fn no_climbing_the_mountains(o: &Out) {
    let s = o.terrain.shaped();
    let far = |i: usize, y: i32| -> bool {
        let over_tunnel = s.mountain.v[i] && s.strip.v[i] >= 1.0;
        let past = s.strip.v[i] >= s.band_start.v[i] || over_tunnel;
        past && s.water.v[i] == NO_WATER && s.caves.at(i).is_none_or(|c| y > c.top)
    };
    let up = walk::reached(&o.terrain, &o.world, (o.spawn.x, o.spawn.z), far);
    assert!(
        up.is_empty(),
        "{} places in far terrain a player can walk to, e.g. {:?}",
        up.len(),
        up.iter()
            .take(8)
            .map(|&(x, y, z)| {
                let i = s.surface.idx(x, z).unwrap();
                format!(
                    "({x},{y},{z}) g{} strip{:.1} band{:.1} bar{} wall{} cave{}",
                    s.surface.v[i],
                    s.strip.v[i],
                    s.band_start.v[i],
                    s.barrier.v[i],
                    s.wall.v[i],
                    s.caves.at(i).is_some()
                )
            })
            .collect::<Vec<_>>()
    );
}

/// Each hill stands about its `rise` above the near land around it (terrain v6: measured from
/// the base land round its footprint; v5's absolute top stood 1 above Emberwick's land).
fn hills_stand_out(o: &Out, rise: i32) {
    let s = o.terrain.shaped();
    let g = &s.surface;
    let near = |i: usize| s.strip.v[i] < s.band_start.v[i] && s.water.v[i] == NO_WATER;
    let median = |mut v: Vec<i32>| {
        v.sort_unstable();
        v[v.len() / 2]
    };
    let mut seen = 0;
    for (p, cells) in &s.outlines {
        // (Its top: the bounding box of its outline.)
        let lo = (
            cells.iter().map(|c| c.0).min().unwrap_or(0),
            cells.iter().map(|c| c.1).min().unwrap_or(0),
        );
        let hi = (
            cells.iter().map(|c| c.0).max().unwrap_or(0),
            cells.iter().map(|c| c.1).max().unwrap_or(0),
        );
        // (An islet in a marsh is a hummock.)
        let marsh = cells.iter().any(|&(x, z)| {
            [(-8, 0), (8, 0), (0, -8), (0, 8)]
                .iter()
                .any(|d| s.water_kind.get(x + d.0, z + d.1) == Some(WaterKind::Marsh))
        });
        if hi.0 - lo.0 < 8 || hi.1 - lo.1 < 8 || marsh {
            continue;
        }
        seen += 1;
        let top: Vec<i32> = cells.iter().filter_map(|&(x, z)| g.get(x, z)).collect();
        let mut ring = Vec::new();
        for z in lo.1 - 30..=hi.1 + 30 {
            for x in lo.0 - 30..=hi.0 + 30 {
                let Some(i) = g.idx(x, z) else { continue };
                let d = (lo.0 - x).max(x - hi.0).max(lo.1 - z).max(z - hi.1);
                if (15..30).contains(&d) && near(i) {
                    ring.push(g.v[i]);
                }
            }
        }
        let (t, r) = (median(top), median(ring));
        eprintln!("hill {p}: top {t}, the land 15 to 30 out {r}");
        assert!(
            t - r >= rise - 2,
            "the hill {p} stands only {} above the land around it (rise {rise})",
            t - r
        );
    }
    assert!(seen > 0, "no hill");
}

fn no_way_out(o: &Out) {
    let (out, reached) = walk::escape(&o.terrain, &o.world, (o.spawn.x, o.spawn.z), true);
    if let Some(way) = out {
        let &(x, _, z) = way.last().unwrap();
        let s = o.terrain.shaped();
        // The last steps, with what the terrain planned there: (x, feet, z), ground, how far
        // into the band, forest top, barrier top.
        let tail: Vec<String> = way
            .iter()
            .rev()
            .take(30)
            .rev()
            .map(|&(x, y, z)| {
                let i = s.surface.idx(x, z).unwrap();
                format!(
                    "({x},{y},{z}) g{} e{:.1} w{} b{}",
                    s.surface.v[i],
                    s.strip.v[i] - s.band_start.v[i],
                    s.wall.v[i],
                    s.barrier.v[i]
                )
            })
            .collect();
        let mut map = String::new();
        for zz in z - 6..=z + 6 {
            for xx in x - 8..=x + 8 {
                let i = s.surface.idx(xx, zz).unwrap();
                let f = walk::feet_at(&o.terrain, &o.world, xx, zz).unwrap_or(0);
                let band = s.strip.v[i] - s.band_start.v[i];
                // What stands there: a barrier, a forest wall, water.
                let what = if s.barrier.v[i] != shape::NO_WATER {
                    'B'
                } else if s.wall.v[i] != shape::NO_WATER {
                    'W'
                } else if s.water.v[i] != shape::NO_WATER {
                    '~'
                } else {
                    ' '
                };
                map.push_str(&format!(
                    "{f:4}{}{what}",
                    if band > 0.0 {
                        if band > shape::BAND_WIDTH { '#' } else { '+' }
                    } else {
                        ' '
                    }
                ));
            }
            map.push('\n');
        }
        panic!("a way out at ({x}, {z}) after {reached} columns:\n{map}\nthe way: {tail:?}");
    }
    // The road itself is all walkable from the spawn.
    let s = o.terrain.shaped();
    assert!(
        reached > s.route.len() * 5,
        "reached only {reached} columns"
    );
}

#[test]
fn biomes_follow_the_areas() {
    let o = sample();
    let w = &o.world;
    let s = o.terrain.shaped();
    let at = |x: i32, z: i32| {
        let y = s.surface.at(x, z) + 1;
        w.biome_name(w.get_biome(BlockPos::new(x, y, z)))
            .to_string()
    };
    let r = &s.route;
    assert_eq!(at(r[5].0, r[5].1), "minecraft:meadow");
    let marsh = o.forms.iter().find(|f| f.0.ends_with("marsh")).unwrap();
    let mx = (marsh.1.0 + marsh.2.0) / 2;
    let rz = r.iter().find(|p| p.0 == mx).unwrap().1;
    assert_eq!(at(mx, rz), "minecraft:swamp");
    let last = r.last().unwrap();
    assert_eq!(at(last.0 - 3, last.1), "minecraft:stony_shore");
}

/// The road between two areas is each area's `palette.path` for its half: the first area's
/// block up to the middle of the connecting road, the second's after it.
#[test]
fn each_area_paves_its_half_of_the_road_between() {
    let src = r#"component m() { <map title="T">
        <area length={30} palette.path="cobblestone"><chest/></area>
        <area length={30} palette.path="mud_bricks"><chest/></area>
    </map> }"#;
    let o = run(src, 1).unwrap_or_else(|d| panic!("{d:?}"));
    let s = o.terrain.shaped();
    let w = &o.world;
    // The route's points on the ground (not slabs), with their blend toward the next area.
    let mut seen = Vec::new();
    for &(x, z, _) in &s.route {
        let Some(i) = s.surface.idx(x, z) else {
            continue;
        };
        if s.road.v[i] != 1 || s.slab.v[i] {
            continue;
        }
        let (a, b, t) = s.area_blend.v[i];
        let id = id_at(w, BlockPos::new(x, s.surface.v[i], z));
        let want = if a == b || t < 0.35 {
            ["minecraft:cobblestone", "minecraft:mud_bricks"][a as usize]
        } else if t > 0.65 {
            ["minecraft:cobblestone", "minecraft:mud_bricks"][b as usize]
        } else {
            continue;
        };
        assert_eq!(id, want, "road at ({x}, {z}), blend {:?}", (a, b, t));
        if a != b {
            seen.push(t > 0.5);
        }
    }
    assert!(
        seen.contains(&false) && seen.contains(&true),
        "both halves of the connecting road: {seen:?}"
    );
}

#[test]
fn terrain_is_deterministic_and_seeded() {
    let a = sample();
    let b = sample();
    assert!(a.terrain.shaped().surface == b.terrain.shaped().surface);
    assert!(a.terrain.shaped().water == b.terrain.shaped().water);
    let files = |o: &Out| {
        let level = crate::world::LevelSettings::adventure("t", 0, o.spawn);
        let packs: [crate::datapack::Datapack; 0] = [];
        crate::world::render(&o.world, &level, &packs, "w").unwrap()
    };
    assert!(files(&a) == files(&b), "same sources and seed, same bytes");
    let c = run(&source(18, 12), 4).unwrap();
    assert!(
        a.terrain.shaped().surface != c.terrain.shaped().surface,
        "the seed matters"
    );
}

#[test]
fn a_climb_too_steep_is_an_error_saying_what_is_missing() {
    let src = r#"
component tmap() {
    <map title="T">
        <hill rise={4}><area length={20}><chest/></area></hill>
        <hill rise={40}><area length={20}><chest/></area></hill>
    </map>
}
"#;
    let e = run(src, 0).err().expect("too steep");
    assert!(e[0].message.contains("too steep"), "{}", e[0].message);
    assert!(e[0].notes.iter().any(|n| n.contains("more blocks of road")));
}

/// Levels one site (a small prop: 6 x 6) on a sloping synthetic heightfield.
fn level_on_slope(seed: u64) -> (Grid<f32>, Grid<f32>, SiteGround, SiteIn) {
    level_on_slope_sized(seed, (26, 21), (31, 26), None)
}

fn level_on_slope_sized(
    seed: u64,
    min: (i32, i32),
    max: (i32, i32),
    stands: Option<Vec<(i32, i32)>>,
) -> (Grid<f32>, Grid<f32>, SiteGround, SiteIn) {
    let (w, d) = (60usize, 50usize);
    let mut h = Grid::new(0, 0, w, d, 0.0f32);
    for i in 0..w * d {
        let (x, z) = h.xz(i);
        h.v[i] = 70.0 + 0.6 * x as f32 + 0.1 * z as f32;
    }
    let before = h.clone();
    let hi = Grid {
        v: h.v.iter().map(|v| v.round() as i32).collect(),
        ..h.like(0)
    };
    let site = SiteIn {
        path: Path(vec!["s".into()]),
        min,
        max,
        single: false,
        room: None,
        contact: Contact::Level,
        stands,
    };
    let mut occ = h.like(false);
    let (plan, road, channel) = (h.like(NO_WATER), h.like(0u8), h.like(NO_WATER));
    let sg = shape::level_sites(
        &mut h,
        &hi,
        &plan,
        &road,
        &channel,
        &channel,
        &mut occ,
        std::slice::from_ref(&site),
        seed,
        &|_| false,
    );
    (before, h, sg[&site.path], site)
}

/// A wide stand-in beside the road (a thicket, a patch) isn't levelled flat (terrain v6): the
/// ground under it is only eased toward its level, so it still follows the slope.
#[test]
fn a_wide_stand_in_is_eased_not_levelled() {
    let (before, after, sg, site) = level_on_slope_sized(5, (20, 18), (35, 29), None);
    let flat = (sg.floor_y - 1) as f32;
    let (mut level, mut n, mut moved) = (0, 0, 0.0f32);
    for z in site.min.1..=site.max.1 {
        for x in site.min.0..=site.max.0 {
            n += 1;
            if (after.at(x, z) - flat).abs() < 0.5 {
                level += 1;
            }
            moved = moved.max((after.at(x, z) - before.at(x, z)).abs());
        }
    }
    assert!(level * 2 < n, "{level} of {n} columns levelled flat");
    // Eased: at its far ends the ground came part of the way toward the level.
    assert!(moved > 1.0, "the ground wasn't eased at all");
}

/// Terrain v8: a prop whose foot is known (a portal: a row of stones on the ground, its
/// forecourt paving) is levelled round what it stands on the ground, not over its whole
/// footprint: by its foot the ground is level, but the far side of its footprint still
/// follows the slope (v6 levelled every small prop's footprint flat).
#[test]
fn a_prop_is_levelled_under_its_foot_not_its_footprint() {
    let (min, max) = ((26, 21), (31, 26));
    let row: Vec<(i32, i32)> = (min.0..=max.0).map(|x| (x, min.1)).collect();
    let (before, after, sg, _) = level_on_slope_sized(11, min, max, Some(row.clone()));
    let flat = (sg.floor_y - 1) as f32;
    for &(x, z) in &row {
        assert!(
            (after.at(x, z) - flat).abs() < 0.5,
            "({x}, {z}) under its foot"
        );
    }
    // Across the footprint from its foot the ground keeps some of its slope along x.
    let far: Vec<f32> = (min.0..=max.0).map(|x| after.at(x, max.1)).collect();
    let spread =
        far.iter().copied().fold(f32::MIN, f32::max) - far.iter().copied().fold(f32::MAX, f32::min);
    assert!(spread >= 1.0, "the far row was levelled flat: {far:?}");
    // ...and changed less than it would have under the old rule.
    let (_, whole, _, _) = level_on_slope_sized(11, min, max, None);
    let moved = |g: &Grid<f32>| -> f32 {
        (min.0..=max.0)
            .map(|x| (g.at(x, max.1) - before.at(x, max.1)).abs())
            .sum()
    };
    assert!(
        moved(&after) < moved(&whole),
        "the footprint was levelled as before"
    );
}

#[test]
fn a_site_gets_a_soft_rounded_level_not_a_rectangular_pad() {
    let (before, after, sg, site) = level_on_slope(11);
    // The level that disturbs least: the median of the ground under it.
    assert!(sg.natural_min < sg.floor_y - 1 && sg.floor_y - 1 < sg.natural_max);
    // Inside the footprint the ground is (nearly) at that level.
    for z in site.min.1..=site.max.1 {
        for x in site.min.0..=site.max.0 {
            assert!((after.at(x, z) - (sg.floor_y - 1) as f32).abs() < 0.5);
        }
    }
    // Around it, the land eases back: no step steeper than the natural slope allows, at any
    // distance (no sheer cut or wall at the outline).
    let flat = (sg.floor_y - 1) as f32;
    for z in site.min.1 - 12..=site.max.1 + 12 {
        for x in site.min.0 - 12..=site.max.0 + 12 {
            for (dx, dz) in [(1, 0), (0, 1)] {
                let step = (after.at(x + dx, z + dz) - after.at(x, z)).abs();
                assert!(step <= 2.0, "a {step}-block step at ({x}, {z})");
            }
        }
    }
    // Not a rectangle: at a given distance outside the footprint, some columns are levelled
    // and some aren't (the outline is rounded and noisy, and the falloff is gradual).
    let mut partial = 0;
    for r in 1..=8 {
        let ring: Vec<(i32, i32)> = (site.min.1 - r..=site.max.1 + r)
            .flat_map(|z| (site.min.0 - r..=site.max.0 + r).map(move |x| (x, z)))
            .filter(|&(x, z)| {
                let dx = (site.min.0 - x).max(x - site.max.0);
                let dz = (site.min.1 - z).max(z - site.max.1);
                dx.max(dz) == r
            })
            .collect();
        let level = ring
            .iter()
            .filter(|&&(x, z)| (after.at(x, z) - flat).abs() < 0.5)
            .count() as f32
            / ring.len() as f32;
        if level > 0.05 && level < 0.95 {
            partial += 1;
        }
    }
    assert!(partial >= 2, "the levelled outline looks like a rectangle");
    // Far away, the land is untouched.
    assert_eq!(after.at(2, 2), before.at(2, 2));
    assert_eq!(after.at(58, 48), before.at(58, 48));
}

#[test]
fn an_edit_far_away_leaves_this_end_alone() {
    // Changing the pillar at the far end of the route changes the road's climb toward it, so
    // the land changes back to the last landform the road must meet (the plateau); beyond
    // that it stays put, apart from rare one-block roundings where the global solve shifts by
    // a hair.
    let a = run(&source(18, 12), 3).unwrap();
    let b = run(&source(24, 12), 3).unwrap();
    let (_, lo, hi) = a
        .forms
        .iter()
        .find(|f| f.0.ends_with("hill"))
        .unwrap()
        .clone();
    let (sa, sb) = (&a.terrain.shaped().surface, &b.terrain.shaped().surface);
    let (mut total, mut changed) = (0, 0);
    for z in lo.1 - 30..=hi.1 + 30 {
        for x in sa.x0..=hi.0 {
            total += 1;
            if sa.at(x, z) != sb.at(x, z) {
                changed += 1;
            }
        }
    }
    assert!(
        changed * 100 <= total,
        "{changed} of {total} columns changed near the plateau"
    );
}

#[test]
fn the_route_winds_without_crossing_itself() {
    let o = sample();
    let route = &o.terrain.shaped().route;
    for w in route.windows(2) {
        assert_eq!(w[1].0, w[0].0 + 1, "one road point per x, eastwards");
        assert!((w[1].1 - w[0].1).abs() <= 1, "no sharp kinks: {w:?}");
    }
    // It bends: over every 80 blocks of road its z changes, and it turns both ways.
    for chunk in route.chunks(80).filter(|c| c.len() == 80) {
        let lo = chunk.iter().map(|r| r.1).min().unwrap();
        let hi = chunk.iter().map(|r| r.1).max().unwrap();
        assert!(hi - lo >= 3, "a straight stretch of 80 blocks: {lo}..{hi}");
    }
    let signs: Vec<i32> = route
        .windows(2)
        .map(|w| (w[1].1 - w[0].1).signum())
        .filter(|&s| s != 0)
        .collect();
    let turns = signs.windows(2).filter(|s| s[0] != s[1]).count();
    assert!(
        turns >= 3,
        "the road should bend back and forth, turned {turns} times"
    );
}

#[test]
fn slabs_mark_only_the_steps_of_the_road() {
    let o = sample();
    let route = &o.terrain.shaped().route;
    let y: Vec<i32> = route.iter().map(|r| r.2 / 2).collect();
    for (k, r) in route.iter().enumerate() {
        let step = (k + 1 < y.len() && y[k + 1] > y[k]) || (k > 0 && y[k - 1] > y[k]);
        assert_eq!(
            r.2 % 2 != 0,
            step,
            "slab at route point {k} ({}, {})",
            r.0,
            r.1
        );
    }
    // Neighbouring standing heights never differ by a full block (no jumps).
    for w in route.windows(2) {
        assert!((w[1].2 - w[0].2).abs() <= 1, "{w:?}");
    }
}

#[test]
fn a_sea_stack_stands_in_water_and_a_bridge_reaches_it() {
    let o = sample();
    let s = o.terrain.shaped();
    let (_, lo, hi) = o.forms.iter().find(|f| f.0.ends_with("sea_stack")).unwrap();
    // Between the road and the stack, along the bridge: a deck, over water.
    let cx = (lo.0 + hi.0) / 2;
    let rz = s.route.iter().find(|r| r.0 == cx).unwrap().1;
    let (mut deck, mut wet) = (0, 0);
    for z in rz + 2..lo.1 {
        if s.deck.get(cx, z).is_some_and(|d| d != shape::NO_WATER) {
            deck += 1;
        }
        if s.water.get(cx, z).is_some_and(|w| w != shape::NO_WATER) {
            wet += 1;
        }
    }
    assert!(deck >= 4, "a bridge of {deck} blocks");
    assert!(wet >= 2, "only {wet} blocks of water under the bridge");
    // Terrain v8: the road abreast of the stack keeps to the land (v7 ran it at the stack's
    // top, up to 15 above the land here)...
    for &(x, z, h) in s.route.iter().filter(|r| (lo.0..=hi.0).contains(&r.0)) {
        let land = s.land.get(x, z).unwrap();
        assert!(
            (h / 2 - land).abs() <= 1,
            "the road at ({x}, {z}) at y {} on land at {land}",
            h / 2
        );
    }
    // ...and the bridge climbs from it to the stack's top, never more than a block a row,
    // a stair on each row that climbs a block.
    let top = SEA_LEVEL + 18;
    let feet: Vec<(i32, i32, String)> = (rz + 2..=hi.1)
        .filter_map(|z| {
            let i = s.deck.idx(cx, z)?;
            (s.deck.v[i] != NO_WATER).then(|| {
                let y = s.deck.v[i];
                // (A half step: a slab on the deck block.)
                let over = id_at(&o.world, BlockPos::new(cx, y + 1, z));
                let id = if over.ends_with("_slab") {
                    over
                } else {
                    id_at(&o.world, BlockPos::new(cx, y, z))
                };
                (z, y, id)
            })
        })
        .collect();
    let road_y = s.route.iter().find(|r| r.0 == cx).unwrap().2 / 2;
    assert!(feet[0].1 <= road_y + 1, "the bridge starts at {feet:?}");
    assert_eq!(
        feet.last().unwrap().1,
        top,
        "the bridge ends at the top: {feet:?}"
    );
    for w in feet.windows(2) {
        let climb = w[1].1 - w[0].1;
        assert!((0..=1).contains(&climb), "{w:?}");
        if climb == 1 && !w[0].2.ends_with("_slab") {
            assert!(w[1].2.ends_with("_stairs"), "a step without a stair: {w:?}");
        }
    }
    // The stack keeps its full height (round the bridge's steps).
    let highest = (lo.1..=hi.1)
        .flat_map(|z| (lo.0..=hi.0).map(move |x| (x, z)))
        .map(|(x, z)| s.surface.at(x, z))
        .max()
        .unwrap();
    assert_eq!(highest, top);
    // Its faces step and slope down: plenty of ground partway between the sea and the top
    // around it, not a box standing in the water.
    let partway = (lo.1 - 8..=hi.1 + 8)
        .flat_map(|z| (lo.0 - 8..=hi.0 + 8).map(move |x| (x, z)))
        .filter(|&(x, z)| {
            let h = s.surface.at(x, z);
            h > SEA_LEVEL + 3 && h < SEA_LEVEL + 15
        })
        .count();
    assert!(partway > 60, "only {partway} columns of broken face");
    // The bridge's rails join along it: every rail is joined to the rail or the deck beside
    // it along the bridge (where the deck climbs a block, the next row's deck block stands
    // beside the rail).
    let mut joined = 0;
    for i in 0..s.deck.v.len() {
        let (x, z) = s.deck.xz(i);
        if s.deck.v[i] == NO_WATER || s.road.v[i] == 1 {
            continue;
        }
        let y = s.deck.v[i] + 1;
        let at = |z: i32| id_at(&o.world, BlockPos::new(x, y, z));
        if !at(z).ends_with("_fence") {
            continue;
        }
        let st = o
            .world
            .block_state(o.world.get_block(BlockPos::new(x, y, z)));
        let prop = |k: &str| {
            st.properties()
                .iter()
                .find(|(n, _)| n == k)
                .map(|(_, v)| v.clone())
        };
        for (dz, side) in [(-1, "north"), (1, "south")] {
            let n = at(z + dz);
            if n.ends_with("_fence") || n.ends_with("_planks") {
                assert_eq!(
                    prop(side).as_deref(),
                    Some("true"),
                    "rail at ({x}, {y}, {z}) beside {n} to the {side}"
                );
                joined += 1;
            }
        }
    }
    assert!(joined >= 4, "{joined} joined rails");
}

#[test]
fn sea_forest_and_cliff_edges_keep_players_in() {
    let src = r#"
component tmap() {
    <map title="T" edge="sea">
        <area length={60} biome="beach"><chest side="left"/></area>
        <area length={60} biome="forest" edge="forest"><chest side="right"/></area>
        <area length={60} biome="meadow" edge="cliffs"><chest side="left"/></area>
    </map>
}
"#;
    for seed in 0..3 {
        let o = run(src, seed).unwrap();
        no_way_out(&o);
        no_walls(&o);
        no_seams(&o);
        o.terrain.water_is_stable().unwrap();
        let s = o.terrain.shaped();
        // Beyond the sea edge's band, the land is under the sea.
        let (x, z, _) = s.route[20];
        let off = (1..120)
            .map(|d| z - d)
            .find(|&zz| s.strip.get(x, zz).is_some_and(|d| d > 30.0))
            .unwrap();
        assert!(
            s.water.get(x, off).is_some_and(|w| w != shape::NO_WATER),
            "no sea beyond the sea edge at ({x}, {off})"
        );
    }
}

/// The treeline's trunks stand bare under their crowns, but never show on a crown's outside:
/// no log beside air with leaves beside it at the same height, or under air with leaves round
/// it (play-test of v4: logs on the outermost layer of leaves).
fn logs_inside_crowns(o: &Out) {
    let s = o.terrain.shaped();
    let (mut logs, mut shown) = (0, Vec::new());
    for i in 0..s.wall.v.len() {
        if s.wall.v[i] == shape::NO_WATER {
            continue;
        }
        let (x, z) = s.surface.xz(i);
        let g = s.surface.v[i];
        // (Above its foot: a trunk stands on the ground among the undergrowth.)
        for y in g + 2..s.wall.v[i] + 16 {
            let p = BlockPos::new(x, y, z);
            if !id_at(&o.world, p).ends_with("_log") {
                continue;
            }
            logs += 1;
            let around: Vec<String> = [(1, 0, 0), (-1, 0, 0), (0, 0, 1), (0, 0, -1), (0, 1, 0)]
                .iter()
                .map(|&(dx, dy, dz)| id_at(&o.world, p.offset(dx, dy, dz)))
                .collect();
            let air = around.iter().any(|id| id == "minecraft:air");
            let leaves = around[..4].iter().any(|id| id.ends_with("_leaves"));
            if air && leaves {
                shown.push(((x, y, z), around));
            }
        }
    }
    eprintln!(
        "treeline: {} of {logs} logs show on a crown's outside",
        shown.len()
    );
    // (A tree of the forest behind may grow against the treeline: one in a few hundred.)
    assert!(
        shown.len() * 200 <= logs,
        "{} of {logs} treeline logs show on a crown's outside, e.g. {:?}",
        shown.len(),
        &shown[..shown.len().min(6)]
    );
}

#[test]
fn a_build_on_footings_meets_the_ground_as_it_is() {
    // A well (every column on a `box.footing`, as std's) on rough ground: nothing is levelled under it,
    // and its footings reach down to the ground (play-test of v3/v4: props levelled their
    // footprint exactly).
    let src = r#"
component well() -> Prop {
    fn build(box: Box) {
        for x in 0..3 { for z in 0..3 {
            box.set(x, 0, z, "cobblestone");
            box.footing(x, -1, z, "cobblestone");
        } }
    }
}
component tmap() {
    <map title="T" edge="forest">
        <area length={50} roughness={1.0}><well side="left"/><well side="right"/></area>
    </map>
}
"#;
    let o = run(src, 4).unwrap_or_else(|d| panic!("{d:?}"));
    let s = o.terrain.shaped();
    let mut n = 0;
    for (p, g) in s
        .sites
        .iter()
        .filter(|(p, _)| p.to_string().contains("/well"))
    {
        n += 1;
        for z in g.min.1..=g.max.1 {
            for x in g.min.0..=g.max.0 {
                let i = s.surface.idx(x, z).unwrap();
                assert_eq!(
                    s.surface.v[i], s.natural.v[i],
                    "{p}: levelled at ({x}, {z})"
                );
                // Solid from the footing down to the ground.
                for y in s.surface.v[i] + 1..g.floor_y - 1 {
                    let id = id_at(&o.world, BlockPos::new(x, y, z));
                    assert!(
                        walk::solid(&id),
                        "{p}: a gap under it at ({x}, {y}, {z}): {id}"
                    );
                }
            }
        }
    }
    assert_eq!(n, 2, "two wells");
}

#[test]
fn a_forest_treeline_alone_keeps_a_player_in() {
    // Every edge forest: the treeline (trunks three apart, leaves down to one block above the
    // ground) must hold a 1.8-block player without any invisible barrier.
    let src = r#"
component tmap() {
    <map title="T" edge="forest">
        <area length={60} biome="forest"><chest side="left"/></area>
        <area length={60} biome="plains" roughness={0.6}><chest side="right"/></area>
    </map>
}
"#;
    for seed in 0..3 {
        let o = run(src, seed).unwrap();
        let (out, reached) = walk::escape(&o.terrain, &o.world, (o.spawn.x, o.spawn.z), false);
        assert!(
            out.is_none(),
            "seed {seed}: through the treeline: {:?}",
            out.map(|w| w.into_iter().rev().take(12).collect::<Vec<_>>())
        );
        assert!(reached > o.terrain.shaped().route.len() * 5);
        // The treeline is trees: trunks, and leaves whose lowest block is one above the ground.
        let s = o.terrain.shaped();
        let (mut trunks, mut low) = (0, 0);
        for i in 0..s.wall.v.len() {
            if s.wall.v[i] == shape::NO_WATER {
                continue;
            }
            let (x, z) = s.surface.xz(i);
            let g = s.surface.v[i];
            let at = |y| id_at(&o.world, BlockPos::new(x, y, z));
            if at(g + 1).ends_with("_log") {
                trunks += 1;
            } else if at(g + 1) == "minecraft:air" && at(g + 2).ends_with("_leaves") {
                low += 1;
            }
        }
        assert!(
            trunks > 20 && trunks * 20 > low,
            "{trunks} trunks, {low} low leaves"
        );
        logs_inside_crowns(&o);
        assert!(low > 200, "{low} columns of leaves one above the ground");
        // Separate crowns, not a hedge: between the crowns the canopy dips well under the
        // crowns around it (sky between the trees).
        let top_leaf = |x: i32, z: i32| -> Option<i32> {
            let i = s.surface.idx(x, z)?;
            if s.wall.v[i] == shape::NO_WATER {
                return None;
            }
            let g = s.surface.v[i];
            (g + 1..g + 30)
                .rev()
                .find(|&y| id_at(&o.world, BlockPos::new(x, y, z)).ends_with("_leaves"))
        };
        let (mut gaps, mut cols) = (0, 0);
        for i in (0..s.wall.v.len()).step_by(3) {
            let (x, z) = s.surface.xz(i);
            let Some(t) = top_leaf(x, z) else { continue };
            let around = (-3..=3)
                .flat_map(|dz| (-3..=3).map(move |dx| (dx, dz)))
                .filter_map(|(dx, dz)| top_leaf(x + dx, z + dz))
                .max()
                .unwrap_or(t);
            cols += 1;
            gaps += usize::from(around - t >= 2);
        }
        assert!(
            gaps * 4 > cols,
            "seed {seed}: the canopy is a hedge: only {gaps} of {cols} columns dip between crowns"
        );
    }
}

/// A water block as the game sees it: (a source, its amount 1..=8, falling).
fn fluid(w: &crate::world::World, p: BlockPos) -> Option<(bool, i32, bool)> {
    let st = w.block_state(w.get_block(p));
    if st.id() != "minecraft:water" {
        return None;
    }
    let level: i32 = st
        .properties()
        .iter()
        .find(|(k, _)| k == "level")
        .and_then(|(_, v)| v.parse().ok())
        .unwrap_or(0);
    Some(match level {
        0 => (true, 8, false),
        8.. => (false, 8, true),
        l => (false, 8 - l, false),
    })
}

/// Whether flowing water could move into this block (air or a plant it washes away; not one
/// that holds water itself, seagrass).
fn floodable(w: &crate::world::World, p: BlockPos) -> bool {
    let id = id_at(w, p);
    !walk::solid(&id) && id != "minecraft:water" && id != "minecraft:seagrass"
}

/// Every water block in `o`'s world is already what the game's fluid rules compute
/// (docs/research/minecraft-tech.md section 11): sources never spill, falls keep their shape,
/// flowing water neither spreads nor turns into a source. Returns how many falling or flowing
/// blocks it checked.
fn water_is_a_fixed_point(o: &Out) -> usize {
    let s = o.terrain.shaped();
    let w = &o.world;
    let n4 = [(1, 0), (-1, 0), (0, 1), (0, -1)];
    let mut moving = 0;
    for i in 0..s.surface.v.len() {
        if s.water.v[i] == NO_WATER {
            continue;
        }
        let (x, z) = s.surface.xz(i);
        let top = s.water.v[i].max(s.fall.v[i]) + 1;
        for y in s.surface.v[i] + 1..=top {
            let p = BlockPos::new(x, y, z);
            let Some((source, amount, falling)) = fluid(w, p) else {
                continue;
            };
            let below = p.offset(0, -1, 0);
            assert!(
                !floodable(w, below),
                "water at {p:?} would fall into {below:?}"
            );
            if source {
                for (dx, dz) in n4 {
                    let q = p.offset(dx, 0, dz);
                    assert!(!floodable(w, q), "source at {p:?} spills into {q:?}");
                }
                continue;
            }
            moving += 1;
            let (mut best, mut sources) = (0, 0);
            for (dx, dz) in n4 {
                if let Some((src, a, _)) = fluid(w, p.offset(dx, 0, dz)) {
                    best = best.max(a);
                    sources += i32::from(src);
                }
            }
            let below_fluid = fluid(w, below);
            let holds = below_fluid.is_none_or(|f| f.0);
            assert!(
                !(sources >= 2 && holds),
                "flowing water at {p:?} would become a source"
            );
            let want = if fluid(w, p.offset(0, 1, 0)).is_some() {
                (8, true)
            } else {
                (best - 1, false)
            };
            assert_eq!((amount, falling), want, "water at {p:?} isn't settled");
            // It spreads sideways only over solid ground (water under it is a hole).
            if below_fluid.is_none() && amount > 1 {
                for (dx, dz) in n4 {
                    let q = p.offset(dx, 0, dz);
                    assert!(!floodable(w, q), "water at {p:?} spreads into {q:?}");
                }
            }
        }
    }
    moving
}

#[test]
fn rivers_fall_and_all_water_is_a_fixed_point() {
    for seed in 0..3 {
        let o = run(&source(18, 12), seed).unwrap();
        let moving = water_is_a_fixed_point(&o);
        let s = o.terrain.shaped();
        let falls = s.fall.v.iter().filter(|&&f| f != NO_WATER).count();
        assert!(
            falls > 3 && moving > 3,
            "seed {seed}: {falls} falls, {moving} moving blocks"
        );
    }
}

/// No water block (and no ground players walk on) sits where the game would freeze it or let
/// snow settle: checked against the 26.3 biome temperatures on the world's own biomes.
fn nothing_freezes(o: &Out) {
    use crate::version::climate;
    let s = o.terrain.shaped();
    let w = &o.world;
    for i in 0..s.surface.v.len() {
        let (x, z) = s.surface.xz(i);
        let top = s.water.v[i].max(s.fall.v[i]);
        if top != NO_WATER {
            let p = BlockPos::new(x, top, z);
            let b = w.biome_name(w.get_biome(p));
            assert!(
                !climate::may_freeze(b, top),
                "water at {p:?} freezes in {b}"
            );
        } else if s.strip.v[i] < s.band_start.v[i] {
            let p = BlockPos::new(x, s.surface.v[i] + 1, z);
            let b = w.biome_name(w.get_biome(p));
            assert!(!climate::may_freeze(b, p.y), "snow settles at {p:?} in {b}");
        }
    }
}

#[test]
fn no_water_freezes_and_no_snow_where_players_walk() {
    // A cold coast, a snowy area and a river in a taiga.
    let src = r#"
component tmap() {
    <map title="T" edge="cliffs">
        <area length={60} biome="snowy_taiga"><river/></area>
        <shore sea="right">
            <area length={70} biome="stony_shore"><chest side="left"/></area>
        </shore>
    </map>
}
"#;
    let o = run(src, 1).unwrap();
    nothing_freezes(&o);
    nothing_freezes(&sample());
}

#[test]
fn water_runs_under_every_river_bridge_and_every_stretch_has_a_way_out() {
    for seed in 0..3 {
        let o = run(&source(18, 12), seed).unwrap();
        let s = o.terrain.shaped();
        let (_, lo, hi) = o.forms.iter().find(|f| f.0.ends_with("river")).unwrap();
        // Every deck column over the river has water under it, a block of air between, and
        // the river goes on beyond the bridge on both sides.
        let mut decks = 0;
        for i in 0..s.deck.v.len() {
            let (x, z) = s.deck.xz(i);
            if s.deck.v[i] == NO_WATER || x < lo.0 - 8 || x > hi.0 + 8 {
                continue;
            }
            decks += 1;
            assert!(
                s.water.v[i] != NO_WATER && s.water.v[i] <= s.deck.v[i] - 2,
                "seed {seed}: deck at ({x}, {z}) y {} over water {} (ground {})",
                s.deck.v[i],
                s.water.v[i],
                s.surface.v[i]
            );
        }
        assert!(decks >= 6, "seed {seed}: a bridge of {decks} columns");
        let rz = s.route.iter().find(|r| r.0 == (lo.0 + hi.0) / 2).unwrap().1;
        for dz in [-5, 5] {
            let wet = (lo.0 - 10..=hi.0 + 10)
                .any(|x| s.water.get(x, rz + dz).is_some_and(|w| w != NO_WATER));
            assert!(wet, "seed {seed}: no river {dz} from the road");
        }
        // Every stretch of river a player can get to (connected water at one level, some of
        // it in the playable strip) has a bank to step out onto: dry ground at most one block
        // above the water's surface.
        let g = &s.surface;
        let mut seen = vec![false; g.v.len()];
        let mut stretches = 0;
        for i0 in 0..g.v.len() {
            if seen[i0] || s.water_kind.v[i0] != WaterKind::River || s.deck.v[i0] != NO_WATER {
                continue;
            }
            let l = s.water.v[i0];
            let (mut out, mut size, mut playable) = (false, 0, false);
            let mut stack = vec![i0];
            seen[i0] = true;
            while let Some(i) = stack.pop() {
                size += 1;
                playable |= s.strip.v[i] < s.band_start.v[i];
                for j in g.neighbours(i) {
                    if s.water.v[j] == l && s.water_kind.v[j] == WaterKind::River {
                        if !seen[j] {
                            seen[j] = true;
                            stack.push(j);
                        }
                    } else if s.water.v[j] == NO_WATER
                        && s.deck.v[j] == NO_WATER
                        && s.barrier.v[j] == NO_WATER
                        && g.v[j] <= l + 1
                    {
                        out = true;
                    }
                }
            }
            if !playable {
                continue;
            }
            stretches += 1;
            let (x, z) = g.xz(i0);
            assert!(
                out,
                "seed {seed}: no way out of the stretch at ({x}, {z}), {size} columns, level {l}"
            );
        }
        assert!(stretches >= 1, "seed {seed}: {stretches} stretches");
    }
}

#[test]
fn a_village_stands_on_the_ground_building_by_building() {
    // A village layout (as the standard `<village>` is) is split into its pieces for grounding: each finds
    // its own level, so the land under a village isn't levelled into one flat table.
    let src = r#"
component village(children: [Area | Building | Prop | Entity] = []) {
    <area layout="village">{children}</area>
}
component tmap() {
    <map title="T">
        <area length={80} biome="meadow" roughness={0.8}>
            <village>
                <chest/>
                <barrel/>
                <hay_block/>
            </village>
        </area>
    </map>
}
"#;
    let o = run(src, 2).unwrap();
    let s = o.terrain.shaped();
    let in_village: Vec<_> = s
        .sites
        .keys()
        .filter(|p| p.to_string().contains("village/"))
        .collect();
    assert!(
        in_village.len() >= 3,
        "the village's pieces aren't grounded one by one: {:?}",
        s.sites.keys().map(|p| p.to_string()).collect::<Vec<_>>()
    );
}

/// Terrain v8: the terrain is shaped once, for whichever case of a reactive `{% if %}` shows,
/// so the hidden cases of one that splits (a group of sites) get sites, their buildings are
/// dug in, and a village in a hidden case on a hill gets its access road joined to the road.
#[test]
fn hidden_cases_get_sites_digs_and_access_roads() {
    let src = r#"
import "std/buildings.rml";
import "std/places.rml";
component tmap() {
    <map title="T">
        <area length={90} biome="meadow" roughness={0.8}>
            <lever side="left" on:use={go}/>
            {% if built %}
            <group>
                <cottage/>
                <stone_bricks/>
            </group>
            {% else %}
            <group>
                <cobweb/>
                <stone/>
            </group>
            {% endif %}
            <hill rise={6}>
                {% if built %}
                <village><cottage/><cottage/></village>
                {% else %}
                <chest/>
                {% endif %}
            </hill>
        </area>
    </map>
    state built: bool = false;
    fn go() { built = !built; }
}
"#;
    let o = run(src, 4).unwrap_or_else(|d| panic!("{d:?}"));
    let s = o.terrain.shaped();
    assert!(
        o.hidden_shells.len() >= 3,
        "three hidden cottages: {:?}",
        o.hidden_shells.iter().map(|h| &h.0).collect::<Vec<_>>()
    );
    for (path, cells, stand, _) in &o.hidden_shells {
        // A site of its own (its piece: the building), and the ground cut back under its
        // walls to its floor slab.
        assert!(
            s.sites.keys().any(|p| path.starts_with(&p.to_string())),
            "no site for {path}"
        );
        let slab = stand - 1;
        for &(x, z) in cells {
            let g = s.surface.get(x, z).unwrap();
            assert!(
                g <= slab,
                "{path}: ground at ({x}, {z}) is {g}, over its floor slab {slab}"
            );
        }
    }
    assert_eq!(s.access.len(), 1, "the hidden village's access road");
}

/// The turns example (`examples/turns`): the terrain follows a road that turns off the grid and
/// comes back in a switchback: still water, no way out, no seams or walls, nobody up the
/// mountains, and land that isn't playable (a ridge or a band of scenery) between the
/// village's road and the stretch running back beside it.
#[test]
fn the_turns_map_follows_its_route() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("examples/turns/map.rml");
    let o = run_checked(&crate::check::check_path(&path), 0).unwrap();
    o.terrain.water_is_stable().unwrap();
    no_way_out(&o);
    no_seams(&o);
    no_walls(&o);
    no_climbing_the_mountains(&o);
    let s = o.terrain.shaped();
    // The village's road runs north and the last stretch back south beside it: midway
    // between them (abreast of the village's middle) the land is past the playable strip.
    let road: Vec<(i32, i32)> = s.route.iter().map(|r| (r.0, r.1)).collect();
    let n = road.len();
    let heading = |k: usize| {
        let (a, b) = (road[k.saturating_sub(5)], road[(k + 5).min(n - 1)]);
        (b.0 - a.0, b.1 - a.1)
    };
    // A northbound point near the middle of the route, and the nearest southbound one.
    let north: Vec<usize> = (0..n).filter(|&k| heading(k).1 <= -8).collect();
    let south: Vec<usize> = (0..n).filter(|&k| heading(k).1 >= 8).collect();
    let kn = north[north.len() / 2];
    let ks = *south
        .iter()
        .min_by_key(|&&k| (road[k].0 - road[kn].0).abs() + (road[k].1 - road[kn].1).abs())
        .expect("a southbound stretch");
    let (a, b) = (road[kn], road[ks]);
    assert!(b.0 - a.0 >= 20, "the stretches run apart: {a:?} {b:?}");
    let mid = ((a.0 + b.0) / 2, (a.1 + b.1) / 2);
    let between = (-2..=2).any(|d| {
        let i = s.strip.idx(mid.0 + d, mid.1).unwrap();
        s.strip.v[i] > 0.0 || s.wall.v[i] != shape::NO_WATER || s.barrier.v[i] != shape::NO_WATER
    });
    assert!(between, "nothing but playable land between {a:?} and {b:?}");
}

/// Numbers for looking at a map's terrain (docs/TERRAIN.md, v6): heights per area in the near
/// land, each hill's prominence over the land around it, the steepest sustained slopes, each
/// building's plinth and cut, the road's and the side paths' steps.
/// `RML_REPORT=examples/lamplighter/map.rml cargo test --release terrain_report -- --ignored --nocapture`
#[test]
#[ignore]
fn terrain_report() {
    let map = std::env::var("RML_REPORT").unwrap_or_else(|_| "examples/lamplighter/map.rml".into());
    let seed: u64 = std::env::var("RML_SEED")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(42);
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(&map);
    let o = run_checked(&crate::check::check_path(&path), seed).unwrap();
    report(&o);
}

fn pct(v: &mut [i32]) -> String {
    if v.is_empty() {
        return "none".into();
    }
    v.sort_unstable();
    let n = v.len();
    let p = |q: f32| v[((n - 1) as f32 * q) as usize];
    format!(
        "n {n} min {} p10 {} med {} p90 {} max {} (p10..p90 {})",
        v[0],
        p(0.1),
        p(0.5),
        p(0.9),
        v[n - 1],
        p(0.9) - p(0.1)
    )
}

fn report(o: &Out) {
    let s = o.terrain.shaped();
    // `RML_PROBE=x0,z0,x1,z1`: grids of the surface, the land before the road and sites
    // (`land`), and the near/far split, for finding what shapes a spot.
    if let Ok(v) = std::env::var("RML_PROBE") {
        let c: Vec<i32> = v.split(',').filter_map(|t| t.trim().parse().ok()).collect();
        if let [x0, z0, x1, z1] = c[..] {
            for (name, g) in [("surface", &s.surface), ("land", &s.land)] {
                eprintln!("{name} x {x0}..{x1}");
                for z in z0..=z1 {
                    let row: Vec<String> = (x0..=x1)
                        .map(|x| {
                            g.get(x, z)
                                .map_or("--".into(), |v| format!("{:2}", v % 100))
                        })
                        .collect();
                    eprintln!("z {z:4}: {}", row.join(" "));
                }
            }
            eprintln!("near(.) far(#) road(r) water(~)");
            for z in z0..=z1 {
                let row: String = (x0..=x1)
                    .map(|x| match s.surface.idx(x, z) {
                        None => ' ',
                        Some(i) if s.road.v[i] == 1 => 'r',
                        Some(i) if s.water.v[i] != NO_WATER => '~',
                        Some(i) if s.strip.v[i] < s.band_start.v[i] => '.',
                        Some(_) => '#',
                    })
                    .collect();
                eprintln!("z {z:4}: {row}");
            }
        }
    }
    // `RML_NEAR=x,z`: the sites within 24 blocks of a column (finding what levels a spot).
    if let Ok(v) = std::env::var("RML_NEAR") {
        let c: Vec<i32> = v.split(',').filter_map(|t| t.trim().parse().ok()).collect();
        if let [x, z] = c[..] {
            for (p, sg) in &s.sites {
                let dx = (sg.min.0 - x).max(x - sg.max.0).max(0);
                let dz = (sg.min.1 - z).max(z - sg.max.1).max(0);
                if dx.max(dz) <= 24 {
                    eprintln!(
                        "site {p}: {:?}..{:?} floor {} natural {}..{}",
                        sg.min, sg.max, sg.floor_y, sg.natural_min, sg.natural_max
                    );
                }
            }
        }
    }
    // Each tunnel mouth: its route point, the road's level there and its way into the mountain
    // (for `rmlc render --look`).
    for &(a, b) in &s.caves.stretches_k {
        for (km, dir) in [(a, 1), (b, -1)] {
            let (x, z, half) = s.route[km];
            let (sx, sz) = cave::grid_step(&s.route, km);
            eprintln!(
                "mouth k {km} at ({x}, {z}) road y {} into the mountain ({}, {})",
                half.div_euclid(2),
                sx * dir,
                sz * dir
            );
        }
    }
    // How steep the far mountains are (behind a cliffs edge, 10 blocks past the seam or more):
    // the climb over 4 blocks along x or z, in blocks.
    {
        let g = &s.surface;
        let mut climbs = Vec::new();
        for i in 0..g.v.len() {
            let (x, z) = g.xz(i);
            let far = |j: usize| {
                s.edges.v[j][features::Edge::Cliffs.index()] > 0.5
                    && s.strip.v[j] - s.band_start.v[j] > 10.0
                    && s.water.v[j] == NO_WATER
                    && !s.mountain.v[j]
            };
            if !far(i) {
                continue;
            }
            for (dx, dz) in [(4, 0), (0, 4)] {
                if let Some(j) = g.idx(x + dx, z + dz).filter(|&j| far(j)) {
                    climbs.push((g.v[j] - g.v[i]).abs());
                }
            }
        }
        eprintln!("far mountains: climb over 4 blocks {}", pct(&mut climbs));
        let q = |p: f32| {
            climbs
                .get(((climbs.len().max(1) - 1) as f32 * p) as usize)
                .copied()
                .unwrap_or(0)
        };
        eprintln!("  p95 {} p99 {} p99.9 {}", q(0.95), q(0.99), q(0.999));
    }
    let g = &s.surface;
    let near = |i: usize| s.strip.v[i] < s.band_start.v[i];
    for a in &s.areas {
        let mut play = Vec::new();
        let mut slopes = Vec::new();
        let mut worst = (0, (0, 0));
        for z in a.min.1..=a.max.1 {
            for x in a.min.0..=a.max.0 {
                let Some(i) = g.idx(x, z) else { continue };
                if !near(i) || s.water.v[i] != NO_WATER {
                    continue;
                }
                play.push(g.v[i]);
                for (dx, dz) in [(8, 0), (0, 8)] {
                    if let Some(j) = g.idx(x + dx, z + dz)
                        && near(j)
                        && s.road.v[i] == 0
                        && s.road.v[j] == 0
                    {
                        let d = (g.v[j] - g.v[i]).abs();
                        slopes.push(d);
                        if d > worst.0 {
                            worst = (d, (x, z));
                        }
                    }
                }
            }
        }
        eprintln!("area {}: near heights {}", a.path, pct(&mut play));
        // How far the road departs from the land before it was laid, and the earth it moves
        // (road and shoulders).
        let mut dep = Vec::new();
        for k in a.along.0..=a.along.1.min(s.route.len().saturating_sub(1)) {
            let (x, z, hh) = s.route[k];
            if let Some(l) = s.land.get(x, z) {
                dep.push((hh / 2 - l).abs());
            }
        }
        let mut earth = 0i64;
        for z in a.min.1..=a.max.1 {
            for x in a.min.0..=a.max.0 {
                if let Some(i) = g.idx(x, z)
                    && s.road.v[i] != 0
                {
                    earth += i64::from((g.v[i] - s.land.v[i]).abs());
                }
            }
        }
        eprintln!(
            "  road vs land: {}; earthwork (road and shoulders) {earth} blocks",
            pct(&mut dep)
        );
        eprintln!(
            "  rise over 8 blocks (near, off road): {}; steepest at {:?}",
            pct(&mut slopes),
            worst.1
        );
    }
    for (p, cells) in &s.outlines {
        let mut top: Vec<i32> = cells.iter().filter_map(|&(x, z)| g.get(x, z)).collect();
        let lo = (
            cells.iter().map(|c| c.0).min().unwrap_or(0),
            cells.iter().map(|c| c.1).min().unwrap_or(0),
        );
        let hi = (
            cells.iter().map(|c| c.0).max().unwrap_or(0),
            cells.iter().map(|c| c.1).max().unwrap_or(0),
        );
        let tops = pct(&mut top.clone());
        top.sort_unstable();
        let top_med = top.get(top.len() / 2).copied().unwrap_or(0);
        for (r0, r1) in [(5, 15), (15, 30)] {
            let mut ring = Vec::new();
            for z in lo.1 - r1..=hi.1 + r1 {
                for x in lo.0 - r1..=hi.0 + r1 {
                    let dx = (lo.0 - x).max(x - hi.0).max(0);
                    let dz = (lo.1 - z).max(z - hi.1).max(0);
                    let d = dx.max(dz);
                    if d >= r0
                        && d < r1
                        && let Some(i) = g.idx(x, z)
                        && s.water.v[i] == NO_WATER
                        && near(i)
                    {
                        ring.push(g.v[i]);
                    }
                }
            }
            ring.sort_unstable();
            let med = ring.get(ring.len() / 2).copied().unwrap_or(0);
            eprintln!(
                "hill {p}: top {tops}; near ring {r0}..{r1} median {med}: prominence {}",
                top_med - med
            );
        }
    }
    for (p, cells, stand, _) in &o.shells {
        let slab = stand - 1;
        let nat: Vec<i32> = cells
            .iter()
            .filter_map(|&(x, z)| s.natural.get(x, z))
            .collect();
        let (lo, hi) = (
            nat.iter().copied().min().unwrap_or(slab),
            nat.iter().copied().max().unwrap_or(slab),
        );
        // The ground against the walls (just outside them), above the floor.
        let set: std::collections::BTreeSet<(i32, i32)> = cells.iter().copied().collect();
        let mut against = i32::MIN;
        for &(x, z) in cells {
            for (dx, dz) in [(1, 0), (-1, 0), (0, 1), (0, -1)] {
                if !set.contains(&(x + dx, z + dz))
                    && let Some(v) = g.get(x + dx, z + dz)
                {
                    against = against.max(v - slab);
                }
            }
        }
        eprintln!(
            "building {p}: plinth {} cut {} (natural {lo}..{hi}, floor slab {slab}); ground against walls up to {against}",
            slab - lo,
            hi - slab
        );
    }
    for (p, cells) in &s.outlines {
        let (x0, x1) = (
            cells.iter().map(|c| c.0).min(),
            cells.iter().map(|c| c.0).max(),
        );
        let (z0, z1) = (
            cells.iter().map(|c| c.1).min(),
            cells.iter().map(|c| c.1).max(),
        );
        if let (Some(x0), Some(x1), Some(z0), Some(z1)) = (x0, x1, z0, z1) {
            let rect = (x1 - x0 + 1) * (z1 - z0 + 1);
            eprintln!(
                "outline {p}: {} columns, its bounding rectangle {}x{} = {rect} ({}%)",
                cells.len(),
                x1 - x0 + 1,
                z1 - z0 + 1,
                100 * cells.len() as i32 / rect.max(1)
            );
        }
    }
    for a in &s.access {
        let mut steep = 0;
        let mut worst3 = 0;
        for k in 1..a.len() {
            steep = steep.max((a[k].2 - a[k - 1].2).abs());
        }
        for k in 3..a.len() {
            worst3 = worst3.max((a[k].2 - a[k - 3].2).abs());
        }
        let (f, l) = (a[0], a[a.len() - 1]);
        eprintln!(
            "access road from ({}, {}) at y {} to ({}, {}) at y {}: {} points, steepest step {} half-blocks, most over 3 points {} half-blocks",
            f.0,
            f.1,
            f.2 / 2,
            l.0,
            l.1,
            l.2 / 2,
            a.len(),
            steep,
            worst3
        );
    }
    let mut worst = 0;
    for k in 1..s.route.len() {
        worst = worst.max((s.route[k].2 - s.route[k - 1].2).abs());
    }
    eprintln!("road: steepest step {worst} half-blocks per block");
    let in_site = |x: i32, z: i32| {
        s.sites
            .values()
            .any(|sg| (sg.min.0..=sg.max.0).contains(&x) && (sg.min.1..=sg.max.1).contains(&z))
    };
    let path_at = |x: i32, z: i32| {
        g.idx(x, z)
            .is_some_and(|i| s.occupied.v[i] && s.road.v[i] == 0)
            && !in_site(x, z)
    };
    let mut steps: std::collections::BTreeMap<i32, usize> = Default::default();
    for z in g.z0..g.z0 + g.d as i32 {
        for x in g.x0..g.x0 + g.w as i32 {
            if !path_at(x, z) {
                continue;
            }
            for (dx, dz) in [(1, 0), (0, 1)] {
                if path_at(x + dx, z + dz) {
                    let d = (g.get(x, z).unwrap() - g.get(x + dx, z + dz).unwrap()).abs();
                    *steps.entry(d).or_default() += 1;
                }
            }
        }
    }
    eprintln!("paths and streets: steps (size: count) {steps:?}");
    for &(a, b) in &s.caves.stretches_k {
        let (p, q) = (s.route[a], s.route[b.min(s.route.len() - 1)]);
        eprintln!(
            "mouths: in at ({}, {}) y {}, out at ({}, {}) y {}",
            p.0,
            p.1,
            p.2 / 2,
            q.0,
            q.1,
            q.2 / 2
        );
    }
    // Climbing bridges (a sea stack's): the deck columns with steps, their extent and levels.
    let stepped: Vec<(i32, i32, i32)> = (0..s.deck.v.len())
        .filter(|&i| s.deck.v[i] != NO_WATER && s.deck_step.v[i] != shape::STEP_FLAT)
        .map(|i| {
            let (x, z) = s.deck.xz(i);
            (x, s.deck.v[i], z)
        })
        .collect();
    if !stepped.is_empty() {
        let lo = |f: fn(&(i32, i32, i32)) -> i32| stepped.iter().map(f).min().unwrap_or(0);
        let hi = |f: fn(&(i32, i32, i32)) -> i32| stepped.iter().map(f).max().unwrap_or(0);
        eprintln!(
            "bridge steps: {} columns, x {}..{} z {}..{}, deck y {}..{}",
            stepped.len(),
            lo(|p| p.0),
            hi(|p| p.0),
            lo(|p| p.2),
            hi(|p| p.2),
            lo(|p| p.1),
            hi(|p| p.1)
        );
    }
}

/// How the land rises from the near land into the far terrain (the seam and the foot of the
/// mountains, hills or sea floor past it): for every dry column from 6 blocks inside the seam
/// to 12 past it where mountains stand (they steepen toward their crests beyond their foot,
/// as v6 meant) or 40 past it otherwise, the rise over the next `SEAM_RUN` blocks outward (away from the playable
/// strip). Returns the steep columns (rising or falling more than `SEAM_RISE` over the run)
/// grouped into connected stretches, largest first, and the number of columns measured.
fn seam_walls(o: &Out) -> (Vec<Vec<(i32, i32)>>, usize) {
    const SEAM_RUN: f32 = 6.0;
    const SEAM_RISE: i32 = 8;
    let s = o.terrain.shaped();
    let g = &s.surface;
    let dry = |x: i32, z: i32| s.water.get(x, z) == Some(shape::NO_WATER);
    let mut steep = g.like(false);
    let mut measured = 0;
    for i in 0..g.v.len() {
        let (x, z) = g.xz(i);
        let e = s.strip.v[i] - s.band_start.v[i];
        // Mountains steepen toward their crests past their foot; forest hills and the sea
        // floor never do.
        let reach = if s.edges.v[i][features::Edge::Cliffs.index()] > 0.2 {
            12.0
        } else {
            40.0
        };
        if !(-6.0..=reach).contains(&e)
            || !dry(x, z)
            || s.road.v[i] != 0
            || s.occupied.v[i]
            || s.mountain.v[i]
        {
            continue;
        }
        let sd = |x: i32, z: i32| s.strip.get(x, z);
        let (Some(a), Some(b), Some(c), Some(d)) =
            (sd(x + 1, z), sd(x - 1, z), sd(x, z + 1), sd(x, z - 1))
        else {
            continue;
        };
        let (gx, gz) = (a - b, c - d);
        let len = (gx * gx + gz * gz).sqrt();
        if len < 0.5 {
            continue; // a ridge or a corner of the distance field: no clear outward
        }
        let q = (
            x + (gx / len * SEAM_RUN).round() as i32,
            z + (gz / len * SEAM_RUN).round() as i32,
        );
        let Some(hq) = g.get(q.0, q.1) else { continue };
        if !dry(q.0, q.1) {
            continue;
        }
        measured += 1;
        if (hq - g.v[i]).abs() > SEAM_RISE {
            steep.v[i] = true;
        }
    }
    // Connected stretches of steep columns.
    let mut seen = g.like(false);
    let mut runs = Vec::new();
    for i in 0..g.v.len() {
        if !steep.v[i] || seen.v[i] {
            continue;
        }
        let mut run = Vec::new();
        let mut stack = vec![i];
        seen.v[i] = true;
        while let Some(j) = stack.pop() {
            run.push(g.xz(j));
            for k in g.neighbours(j) {
                if steep.v[k] && !seen.v[k] {
                    seen.v[k] = true;
                    stack.push(k);
                }
            }
        }
        runs.push(run);
    }
    runs.sort_by_key(|r| std::cmp::Reverse(r.len()));
    (runs, measured)
}

/// The near land rises into the far terrain in a slope, never a wall (the user's play-test
/// of v7: north of the road in the Mirefen, the marsh's spread levelled the land 30 blocks
/// past the seam and the forest hills stood 20 above it, a straight bare stone bank 120
/// blocks long). No stretch of more than 20 columns climbs more than 8 blocks in 6, from the
/// seam to the foot of the mountains or 40 blocks into forest hills and the sea floor, on the
/// lamplighter and the landforms at two seeds each.
#[test]
fn the_far_terrain_rises_from_the_seam_without_walls() {
    for map in ["examples/lamplighter/map.rml", "examples/landforms/map.rml"] {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(map);
        let checked = crate::check::check_path(&path);
        for seed in [0, 42] {
            let o = run_checked(&checked, seed).unwrap();
            let (runs, measured) = seam_walls(&o);
            assert!(
                measured > 10_000,
                "{map} seed {seed}: only {measured} columns measured"
            );
            let worst = runs.first().map_or(0, |r| r.len());
            eprintln!(
                "{map} seed {seed}: the longest steep stretch past the seam: {worst} columns"
            );
            if let Some(r) = runs.first() {
                assert!(
                    r.len() <= 20,
                    "{map} seed {seed}: a wall past the seam, {} columns climbing more than 8 in 6, from {:?} to {:?}",
                    r.len(),
                    r.iter().min().unwrap(),
                    r.iter().max().unwrap()
                );
            }
        }
    }
}

/// A sea stack is reached by its bridge only: no dry ground joins it to the road, and nobody
/// swimming up to its foot, or stepping onto it from anywhere but the bridge, gets to its top.
/// Checked with the walker on the real blocks, for every sea stack of the map.
fn stacks_are_reached_only_by_their_bridges(o: &Out) {
    let s = o.terrain.shaped();
    let g = &s.surface;
    for (path, lo, hi) in o.forms.iter().filter(|f| f.0.ends_with("/sea_stack")) {
        let (cx, cz) = ((lo.0 + hi.0) / 2, (lo.1 + hi.1) / 2);
        let mid = g.idx(cx, cz).unwrap();
        let top = g.v[mid];
        // From the road abreast of it (a map's locked doors may be in the way from the spawn).
        let start = s
            .route
            .iter()
            .map(|&(x, z, _)| (x, z))
            .min_by_key(|&(x, z)| (x - cx).pow(2) + (z - cz).pow(2))
            .expect("a road");
        let around = |i: usize, r: i32| {
            let (x, z) = g.xz(i);
            (lo.0 - r..=hi.0 + r).contains(&x) && (lo.1 - r..=hi.1 + r).contains(&z)
        };
        let bridge = |i: usize| s.deck.v[i] != NO_WATER && around(i, 40);
        let on_top = |i: usize, y: i32| around(i, 0) && y >= top && !bridge(i);
        // Walking and swimming, but not over the bridge; nor onto the part of it that is up in
        // the air already.
        let foot = (0..g.v.len())
            .filter(|&i| bridge(i))
            .map(|i| s.deck.v[i])
            .min()
            .expect("a bridge");
        let up = |i: usize, y: i32| on_top(i, y) || (bridge(i) && y > foot + 3);
        let climbed: Vec<(i32, i32, i32)> =
            walk::reached(&o.terrain, &o.world, start, |i, y| bridge(i) || up(i, y))
                .into_iter()
                .filter(|&(x, y, z)| up(g.idx(x, z).unwrap(), y))
                .collect();
        assert!(
            climbed.is_empty(),
            "{path} (top {top}) climbed without its bridge, at {:?}",
            &climbed[..climbed.len().min(5)]
        );
        // On dry ground: from the stack, however steep, never to the road.
        let mut seen = vec![false; g.v.len()];
        let mut queue = vec![mid];
        seen[mid] = true;
        while let Some(i) = queue.pop() {
            assert!(
                s.road.v[i] != 1,
                "{path}: dry ground all the way from the stack to the road at {:?}",
                g.xz(i)
            );
            for j in g.neighbours(i) {
                if !seen[j] && s.water.v[j] == NO_WATER && !bridge(j) {
                    seen[j] = true;
                    queue.push(j);
                }
            }
        }
        // ...and its bridge does reach it.
        let over: usize = walk::reached(&o.terrain, &o.world, start, on_top).len();
        assert!(over > 0, "{path}: the bridge doesn't reach the stack's top");
    }
}

#[test]
fn a_sea_stack_is_reached_only_by_its_bridge() {
    let src = r#"
component tmap() {
    <map title="T" edge="sea">
        <shore sea="right">
            <area length={60} biome="stony_shore" roughness={0.6}>
                <sea_stack height={10} side="right" size={14x14}><chest/></sea_stack>
            </area>
        </shore>
    </map>
}
"#;
    // (Seeds where the shore ran out to the stack, or its face could be climbed, before the
    // strait went all round it and its rim stood sheer.)
    for seed in [0, 1, 8, 9, 11, 19] {
        stacks_are_reached_only_by_their_bridges(&run(src, seed).unwrap());
    }
}

#[test]
fn the_land_ends_soon_after_the_road() {
    // Past the end of the map's road there is only a little walkable land, whatever the edge
    // and however wide the last area is; its end isn't a straight line.
    for (edge, seeds) in [("sea", 0..4), ("cliffs", 0..3), ("forest", 0..3)] {
        let src = format!(
            "component tmap() {{ <map title=\"T\" edge=\"{edge}\">\
             <area length={{60}} biome=\"meadow\"><group side=\"left\" layout=\"stack\" size={{8x30}}><chest/></group>\
             <chest side=\"right\"/></area></map> }}"
        );
        for seed in seeds {
            let o = run(&src, seed).unwrap();
            no_way_out(&o);
            let s = o.terrain.shaped();
            let n = s.route.len();
            let (end, from) = (s.route[n - 1], s.route[n - 17]);
            let (tx, tz) = ((end.0 - from.0) as f32, (end.1 - from.1) as f32);
            let l = (tx * tx + tz * tz).sqrt();
            let dry = walk::reached(&o.terrain, &o.world, (o.spawn.x, o.spawn.z), |i, _| {
                s.water.v[i] != NO_WATER || {
                    let (x, z) = s.surface.xz(i);
                    ((x - end.0) as f32 * tx + (z - end.1) as f32 * tz) / l > 24.0
                }
            });
            let far = dry
                .iter()
                .filter(|&&(x, _, z)| s.water.get(x, z) == Some(NO_WATER))
                .count();
            assert_eq!(far, 0, "{edge}, seed {seed}: land runs on past the road");
            // How far ahead the playable strip reaches, across the road's end.
            let reach: Vec<i32> = (-16..=16)
                .step_by(8)
                .map(|w| {
                    let at = |a: i32| {
                        let (a, w) = (a as f32, w as f32);
                        let x = end.0 as f32 + (a * tx - w * tz) / l;
                        let z = end.1 as f32 + (a * tz + w * tx) / l;
                        s.strip.get(x.round() as i32, z.round() as i32)
                    };
                    (0..60)
                        .find(|&a| at(a).is_none_or(|d| d > 0.0))
                        .unwrap_or(60)
                })
                .collect();
            assert!(reach[2] >= 4, "{edge}, seed {seed}: {reach:?}");
            assert!(
                reach.iter().all(|&r| r <= 14),
                "{edge}, seed {seed}: {reach:?}"
            );
            assert!(
                reach.iter().any(|&r| r != reach[0]),
                "{edge}, seed {seed}: the land ends in a straight line: {reach:?}"
            );
        }
    }
}

/// The tunnel is as wide as the road's paving and border (and a little more), not its bed, so a
/// room that frames its doorways from `road.width` and `road.border` (as the Lamplighter's hall
/// does) shuts it with bars in the far one; and the paving reaches the door uncut. v8 carved the
/// tunnel round the bed, which the road lamps' verge (`road.thing`) widened though nothing
/// stands along a road inside a mountain: 9 wide, round the hall's frame for 7 (seed 0 of the
/// Lamplighter with a longer Emberwick). Two roads: 3 wide with lamps, and 7 wide with a border.
#[test]
fn a_tunnel_meets_a_dressed_room_by_its_doorways() {
    let src = |road: &str| {
        format!(
            r#"
component sluice() -> Prop {{
    fn build(box: Box) {{
        let w = 21;
        let d = 11;
        let c = w / 2;
        for x in 0..w {{
            for z in 0..d {{
                box.set(x, -1, z, "polished_andesite");
            }}
        }}
        // A doorway at each end as wide as the paving and border, framed out to two blocks
        // past them (as far as the tunnel reaches) and 8 high; bars in the far one.
        let kerb = road.width / 2 + (if road.border == none {{ 0 }} else {{ 1 }});
        let frame = kerb + 2;
        for x in c - frame..c + frame + 1 {{
            for y in 0..8 {{
                let open = x >= c - kerb && x <= c + kerb && y < 5;
                for z in [0, d - 1] {{
                    if !open {{
                        box.set(x, y, z, "stone_bricks");
                    }} else if z == d - 1 {{
                        box.set(x, y, z, "iron_bars");
                    }}
                }}
            }}
        }}
    }}
}}
component tmap() {{
    <map title="T" edge="cliffs">
        <area length={{40}} biome="meadow">
            <chest side="left"/>
        </area>
        <area underground length={{70}} biome="meadow" palette.wall="stone_bricks" {road}>
            <sluice side="center" cave="worked"/>
        </area>
        <area length={{40}} biome="meadow">
            <chest side="left"/>
        </area>
    </map>
}}
"#
        )
    };
    let roads = [
        ("road.width={3} road.thing={<chest/>} road.every={6}", 1),
        ("road.width={7} road.border=\"stone_bricks\"", 3),
    ];
    for (road, paved) in roads {
        for seed in 0..3 {
            let o = run(&src(road), seed).unwrap_or_else(|d| panic!("{road}: {d:?}"));
            let s = o.terrain.shaped();
            let &(k_in, k_out) = s.caves.stretches_k.first().expect("an underground stretch");
            // The paving is carved across its whole width, from a few points inside each mouth
            // (where the stretch's first and last points' neighbours outside take over).
            for k in k_in + 4..k_out - 3 {
                let (x, z, _) = s.route[k];
                let (sx, sz) = cave::grid_step(&s.route, k);
                for o2 in -paved..=paved {
                    let (cx, cz) = (x - sz * o2, z + sx * o2);
                    assert!(
                        s.caves.cells.get(cx, cz).is_some_and(|c| c.carved()),
                        "{road}, seed {seed}: the paving is cut at ({cx}, {cz}) (road point {k})"
                    );
                }
            }
            let past = s.route.get(k_out + 6).expect("road beyond");
            if let Some(way) = walk::way_to(
                &o.terrain,
                &o.world,
                (o.spawn.x, o.spawn.z),
                (past.0, past.1),
            ) {
                let bars: Vec<(i32, i32, i32)> = way
                    .iter()
                    .copied()
                    .filter(|&(x, y, z)| {
                        (y - 1..=y + 2).any(|yy| {
                            (-1..=1).any(|dz| {
                                (-1..=1).any(|dx| {
                                    id_at(&o.world, BlockPos::new(x + dx, yy, z + dz))
                                        == "minecraft:iron_bars"
                                })
                            })
                        })
                    })
                    .collect();
                panic!(
                    "{road}, seed {seed}: the way on goes round the barred doorway, past {bars:?}"
                );
            }
        }
    }
}

/// Where the areas' edges differ, mountains meet forest hills without a wall, also far from
/// the road where the border between them wanders. The wall was the mountains' foot: their
/// foothills and their rise climbed together from the seam, 9 in 6 (seeds 2, 7 and 9 here; the
/// Lamplighter at seed 42 with a longer Emberwick, behind its village and north of it), until
/// the rise started past the foothills (`shape::MOUNTAIN_FOOT`).
#[test]
fn far_terrain_kinds_blend_where_edges_change() {
    let src = r#"
component tmap() {
    <map title="T">
        <area length={90} biome="meadow" edge="cliffs"><chest side="left"/></area>
        <area length={90} biome="forest" edge="forest"><chest side="right"/></area>
        <area length={90} biome="meadow" edge="cliffs"><chest side="left"/></area>
    </map>
}
"#;
    let mut walls = Vec::new();
    for seed in 0..10 {
        let o = run(src, seed).unwrap_or_else(|d| panic!("{d:?}"));
        let (runs, _) = seam_walls(&o);
        if let Some(r) = runs.first().filter(|r| r.len() > 20) {
            walls.push(format!(
                "seed {seed}: {} columns from {:?} to {:?}",
                r.len(),
                r.iter().min().unwrap(),
                r.iter().max().unwrap()
            ));
        }
    }
    assert!(walls.is_empty(), "walls past the seam: {walls:?}");
}

/// Terrain v9: in a plain area (nothing holds the road at a level) the road follows the land's
/// own relief: it changes height at least half as often as the land a little way beside it
/// (10 blocks either side, smoothed along the road as the road's wish is), and it stays within
/// two blocks of the land under it (no embankment, no trench). v6 to v8 pinned the land by
/// the road to one level, so the road ran dead flat through rolling land.
#[test]
fn the_road_follows_the_relief_of_a_plain_area() {
    let src = r#"component m() { <map title="T" edge="forest">
        <area length={240} biome="plains"><chest side="left"/></area>
    </map> }"#;
    let (mut road_changes, mut land_changes, mut points) = (0, 0, 0);
    for seed in 0..3 {
        let o = run(src, seed).unwrap_or_else(|d| panic!("{d:?}"));
        let s = o.terrain.shaped();
        let a = &s.areas[0];
        // Away from the road's ends (where the land closes round it).
        let (k0, k1) = (a.along.0 + 24, a.along.1.saturating_sub(24));
        assert!(k1 > k0 + 100, "a long plain stretch: {k0}..{k1}");
        let n = s.route.len();
        let beside: Vec<f32> = (k0..=k1)
            .map(|k| {
                let (p, q) = (s.route[k.saturating_sub(3)], s.route[(k + 3).min(n - 1)]);
                let (tx, tz) = ((q.0 - p.0) as f32, (q.1 - p.1) as f32);
                let len = (tx * tx + tz * tz).sqrt().max(1.0);
                let (x, z) = (s.route[k].0 as f32, s.route[k].1 as f32);
                let side = |o: f32| {
                    s.land.at(
                        (x - tz / len * o).round() as i32,
                        (z + tx / len * o).round() as i32,
                    ) as f32
                };
                (side(10.0) + side(-10.0)) / 2.0
            })
            .collect();
        let land: Vec<i32> = shape::smooth_line(&beside, 5)
            .iter()
            .map(|v| v.round() as i32)
            .collect();
        let road: Vec<i32> = (k0..=k1).map(|k| s.route[k].2 / 2).collect();
        let changes = |v: &[i32]| v.windows(2).filter(|w| w[0] != w[1]).count();
        road_changes += changes(&road);
        land_changes += changes(&land);
        points += k1 - k0;
        for k in k0..=k1 {
            let (x, z, h) = s.route[k];
            let l = s.land.at(x, z);
            assert!(
                (h / 2 - l).abs() <= 2,
                "seed {seed}: the road at ({x}, {z}) is at y {} on land at {l}",
                h / 2
            );
        }
    }
    let per100 = |c: usize| 100.0 * c as f32 / points as f32;
    eprintln!(
        "per 100 blocks: road {:.1}, land beside it {:.1}",
        per100(road_changes),
        per100(land_changes)
    );
    assert!(land_changes > 0, "the land beside the road has relief");
    assert!(
        2 * road_changes >= land_changes,
        "the road changes height {:.1} times per 100 blocks, the land beside it {:.1}",
        per100(road_changes),
        per100(land_changes)
    );
}
