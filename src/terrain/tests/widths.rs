//! Roads of every width (`road.width`): what is laid in blocks, and the walkability checks for
//! ordinary roads on narrower and wider ones. Widths come from the layout result.

use super::*;
use crate::layout::RoadWidth;

/// A road `w` wide: level, over a hill, round turns and diagonally, over a river, across
/// shallows.
fn tour(w: i32) -> String {
    format!(
        r#"
import "std/landforms.rml";
component tmap() {{
    <map title="T" road.width={{{w}}}>
        <hill rise={{4}}><area length={{36}}><chest side="left"/></area></hill>
        <turn dir="left" angle={{40}}/>
        <area length={{70}}><chest side="right"/><turn dir="right" angle={{80}}/></area>
        <turn dir="left" angle={{40}}/>
        <area length={{30}}><river/></area>
        <area length={{50}} edge="sea"><causeway length={{26}}/></area>
        <area length={{24}}><chest side="left"/></area>
    </map>
}}
"#
    )
}

/// How far road columns run on from `(x, z)` both ways along `(dx, dz)`, itself included.
fn run_of(s: &shape::Shaped, (x, z): (i32, i32), (dx, dz): (i32, i32)) -> i32 {
    let one = |sign: i32| {
        (1..60)
            .take_while(|o| s.road.get(x + sign * o * dx, z + sign * o * dz) == Some(1))
            .count() as i32
    };
    1 + one(1) + one(-1)
}

/// The road's width in blocks across it at `(x, z)`, whichever way it runs: the least it runs on
/// in any of the eight directions (a column further along a diagonal is 1.4 blocks on).
fn width_at(s: &shape::Shaped, c: (i32, i32)) -> f32 {
    let diagonal = std::f32::consts::SQRT_2;
    [
        ((1, 0), 1.0),
        ((0, 1), 1.0),
        ((1, 1), diagonal),
        ((1, -1), diagonal),
    ]
    .map(|(d, len)| run_of(s, c, d) as f32 * len)
    .into_iter()
    .fold(f32::MAX, f32::min)
}

/// Where a player's feet are on a road column, in half blocks.
fn feet(s: &shape::Shaped, i: usize) -> i32 {
    if s.deck.v[i] != NO_WATER {
        2 * s.deck.v[i] + i32::from(s.slab.v[i])
    } else {
        2 * s.surface.v[i] + i32::from(s.slab.v[i])
    }
}

/// The road can be walked from one end to the other without a jump (no step higher than half a
/// block, but onto a river's bridge, whose deck has no half steps). Elsewhere over its width a step
/// is at most a block, and full steps are rare (on the inside of a bend, where rows meet).
pub(super) fn walks_without_a_jump(o: &Out, what: &str) {
    let s = o.terrain.shaped();
    let on_road = |i: &usize| s.road.v[*i] == 1;
    let (mut pairs, mut high) = (0, 0);
    for i in (0..s.road.v.len()).filter(on_road) {
        for j in s.road.neighbours(i).filter(on_road) {
            let step = (feet(s, i) - feet(s, j)).abs();
            assert!(
                step <= 2,
                "{what}: a step of {step} / 2 at {:?}",
                s.road.xz(i)
            );
            pairs += 1;
            high += usize::from(step == 2);
        }
    }
    assert!(
        high * 100 <= pairs * 3,
        "{what}: {high} of {pairs} steps are a block high"
    );
    let at = |k: usize| {
        s.road
            .idx(s.route[k].0, s.route[k].1)
            .expect("in the world")
    };
    let (start, end) = (at(0), at(s.route.len() - 1));
    let mut seen = vec![false; s.road.v.len()];
    seen[start] = true;
    let mut todo = vec![start];
    while let Some(i) = todo.pop() {
        for j in s.road.neighbours(i).filter(on_road) {
            let bridge = (s.deck.v[i] == NO_WATER) != (s.deck.v[j] == NO_WATER);
            if !seen[j] && (feet(s, i) - feet(s, j)).abs() <= 1 + i32::from(bridge) {
                seen[j] = true;
                todo.push(j);
            }
        }
    }
    assert!(
        seen[end],
        "{what}: the road can't be walked without jumping"
    );
}

/// No notch in the road's edges where it changes width (at `steps`): no column missing from it
/// with road on three sides, and none sticking out of it with road on one side only.
fn no_notches(o: &Out, steps: &[usize], what: &str) {
    let s = o.terrain.shaped();
    let near = |(x, z): (i32, i32)| {
        steps.iter().any(|&k| {
            let (a, b, _) = s.route[k];
            (a - x).abs().max((b - z).abs()) <= 6
        })
    };
    for i in (0..s.road.v.len()).filter(|&i| near(s.road.xz(i))) {
        let n = s.road.neighbours(i).filter(|&j| s.road.v[j] == 1).count();
        let paved = s.road.v[i] == 1;
        let (x, z) = s.road.xz(i);
        let row = |dz: i32| -> String {
            let at = |dx: i32| {
                if s.road.get(x + dx, z + dz) == Some(1) {
                    '#'
                } else {
                    '.'
                }
            };
            (-9..=9).map(at).chain(['\n']).collect()
        };
        assert!(
            if paved { n >= 2 } else { n <= 2 },
            "{what}: the road's edge has a notch at ({x}, {z}):\n{}",
            (-9..=9).map(row).collect::<String>()
        );
    }
}

#[test]
fn a_road_is_as_wide_in_blocks_as_it_says_everywhere() {
    for w in crate::layout::ROAD_WIDTHS {
        for seed in [1, 2] {
            let what = format!("{w} wide, seed {seed}");
            let o = run(&tour(w), seed).unwrap_or_else(|d| panic!("{what}: {d:?}"));
            let s = o.terrain.shaped();
            let width = RoadWidth::paved(w).expect("a width");
            assert!(o.widths.iter().all(|x| *x == width), "{what}");
            // On the grid exactly; at an angle it is a staircase, whose steps add up to two blocks.
            let (mut straight, mut askew) = (0, 0);
            let n = s.route.len();
            let pad = w as usize + 2;
            for k in pad..n - pad {
                let (x, z, _) = s.route[k];
                let around = &s.route[k - pad..=k + pad];
                if around.iter().all(|r| r.1 == z) || around.iter().all(|r| r.0 == x) {
                    let across = if around[0].1 == z { (0, 1) } else { (1, 0) };
                    assert_eq!(run_of(s, (x, z), across), w, "{what}: at ({x}, {z})");
                    straight += 1;
                } else {
                    let got = width_at(s, (x, z));
                    assert!(
                        (-1.0..=2.1).contains(&(got - w as f32)),
                        "{what}: {got} wide at ({x}, {z})"
                    );
                    askew += 1;
                }
            }
            assert!(straight > 10 && askew > 60, "{what}: {straight}, {askew}");
            // The bridge: its deck the road's width, a rail on each side.
            let k = (0..n)
                .find(|&k| s.deck.at(s.route[k].0, s.route[k].1) != NO_WATER)
                .expect("a bridge");
            let (x, z, _) = s.route[k + 1];
            let deck = |o: i32| s.deck.at(x, z + o) != NO_WATER;
            assert!(
                (-w / 2 - 1..=w / 2 + 1).all(deck) && !deck(w / 2 + 2) && !deck(-w / 2 - 2),
                "{what}: the bridge's deck at ({x}, {z})"
            );
            // The causeway's stones reach a block past the road.
            let (path, _, at) = o
                .leaves
                .iter()
                .find(|l| l.0.ends_with("causeway_bed"))
                .expect("a causeway");
            let rz = s.route.iter().find(|r| r.0 == at.x + 5).expect("road").1;
            assert!(at.z < rz - w / 2, "{what}: {path} at {at:?}, road at {rz}");
            walks_without_a_jump(&o, &what);
            // Walked from the spawn to its end, and nowhere else.
            let &(ex, ez, _) = s.route.last().expect("a road");
            assert!(
                walk::reaches(&o.terrain, &o.world, (o.spawn.x, o.spawn.z), (ex, ez)),
                "{what}: the road can't be walked to its end"
            );
            no_way_out(&o);
        }
    }
}

#[test]
fn the_road_changes_width_between_areas_a_block_at_a_time() {
    let src = r#"
component tmap() {
    <map title="T">
        <area length={30} road.width={7}><chest side="left"/></area>
        <area length={30} road.width={1}><chest side="left"/></area>
        <turn dir="right" angle={30}/>
        <area length={30} road.width={5}><chest side="left"/></area>
        <turn align="nearest"/>
        <area length={30}><chest side="left"/></area>
    </map>
}
"#;
    for seed in 0..4 {
        let what = format!("seed {seed}");
        let o = run(src, seed).unwrap_or_else(|d| panic!("{d:?}"));
        let s = o.terrain.shaped();
        let at: Vec<i32> = o.widths.iter().map(|w| 2 * w.paved + 1).collect();
        // Each area has its own; between them every step is a block on each side, and at least
        // three points after the one before.
        for (a, want) in s.areas.iter().zip([7, 1, 5, 3]) {
            assert!(at[a.along.0..=a.along.1].iter().all(|w| *w == want));
        }
        let steps: Vec<usize> = (1..at.len()).filter(|&k| at[k] != at[k - 1]).collect();
        assert_eq!(steps.len(), 3 + 2 + 1, "{what}: {at:?}");
        assert!(steps.iter().all(|&k| (at[k] - at[k - 1]).abs() == 2));
        assert!(
            steps.windows(2).all(|p| p[1] - p[0] >= 3),
            "{what}: {steps:?}"
        );
        for p in s.areas.windows(2) {
            let between = |k: &&usize| (p[0].along.1 + 1..p[1].along.0).contains(k);
            assert!(steps.iter().filter(between).count() > 0, "{what}");
        }
        // In blocks, as wide as it says at the points between the steps.
        for k in 4..at.len() - 4 {
            if at[k - 2..=k + 2].iter().all(|w| *w == at[k]) {
                let (x, z, _) = s.route[k];
                let got = width_at(s, (x, z));
                assert!(
                    (-1.0..=2.1).contains(&(got - at[k] as f32)),
                    "{what}: {got} wide at ({x}, {z}), not {}",
                    at[k]
                );
            }
        }
        walks_without_a_jump(&o, &what);
        no_notches(&o, &steps, &what);
    }
}

#[test]
fn a_tunnel_follows_the_road_s_width() {
    for w in [1, 5, 7] {
        let src =
            underground_source("cliffs").replace("<map ", &format!("<map road.width={{{w}}} "));
        let o = run(&src, 1).unwrap_or_else(|d| panic!("{w} wide: {d:?}"));
        underground_holds(&o);
        // The road on its floor, and room on both sides of it.
        let s = o.terrain.shaped();
        let cell = |x: i32, z: i32| s.caves.cells.at(x, z);
        let mut seen = 0;
        for &(k_in, k_out) in &s.caves.stretches_k {
            for k in k_in + 6..k_out - 6 {
                let (x, z, _) = s.route[k];
                let level = s.route[k - 5..=k + 5].iter().all(|r| r.1 == z);
                let all = (-w / 2..=w / 2).all(|o| cell(x, z + o).road);
                if !level || !cell(x, z).road {
                    continue;
                }
                assert!(all, "{w} wide: the road in the tunnel at ({x}, {z})");
                assert!(
                    [-w / 2 - 1, w / 2 + 1]
                        .iter()
                        .all(|o| cell(x, z + o).carved()),
                    "{w} wide: no room beside the road at ({x}, {z})"
                );
                seen += 1;
            }
        }
        assert!(seen > 0, "{w} wide: no level tunnel to look at");
    }
}

#[test]
fn an_access_road_and_its_gate_take_the_width_that_is_set() {
    let src = |set: &str| {
        format!(
            r#"
import "std/places.rml";
import "std/buildings.rml";
component tmap() {{
    <map title="T" {set}>
        <area length={{90}}>
            <hill rise={{6}} side="left">
                <village walls="palisade">
                    <square size={{9x9}}><well at="center"/></square>
                    <cottage/>
                    <gate at="road_exit"/>
                </village>
            </hill>
        </area>
    </map>
}}
"#
        )
    };
    for (set, w) in [
        ("", 3),
        ("road.width={1}", 1),
        ("road.width={5}", 5),
        ("road.width={7}", 7),
    ] {
        for seed in [1, 2] {
            let what = format!("{set:?}, seed {seed}");
            let o = run(&src(set), seed).unwrap_or_else(|d| panic!("{what}: {d:?}"));
            access_roads_are_walkable(&o);
            let s = o.terrain.shaped();
            // As wide as it says where it runs straight enough (its bends are sharp).
            let a = &s.access[0];
            let got = a[a.len() / 5..4 * a.len() / 5]
                .iter()
                .map(|&(x, z, _)| width_at(s, (x, z)).floor() as i32)
                .min()
                .expect("a road");
            assert!((w..=w + 1).contains(&got), "{what}: {got} wide");
            // The gate: an opening as wide as the street between its posts.
            let gate = s
                .sites
                .iter()
                .find(|(p, _)| p.to_string().ends_with("/gate"))
                .expect("a gate")
                .1;
            let c = ((gate.min.0 + gate.max.0) / 2, (gate.min.1 + gate.max.1) / 2);
            assert!(
                walk::reaches(&o.terrain, &o.world, (o.spawn.x, o.spawn.z), c),
                "{what}: the gate at {c:?} can't be walked to"
            );
            let span = (gate.max.0 - gate.min.0).max(gate.max.1 - gate.min.1) + 1;
            assert_eq!(span, w + 4, "{what}: the gate with its posts and braces");
        }
    }
}
