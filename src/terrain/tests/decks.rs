//! Roads that are decks (`<road_bed deck>`), the marsh under them, and the lamplighter's Mirefen: what
//! stands in the water and whether a player gets everywhere and back, walked on the blocks of the finished
//! map ([`player`]). Positions come from the terrain and the build's report.

use std::collections::BTreeSet;

use super::player::{Place, Player};
use super::*;
use crate::compile::{Compiled, compile};

/// A deck `w` wide: through a marsh, straight, round a bend and diagonally, over a lake and across
/// shallows; with or without lamps along it.
fn source(w: i32, worn: &str, every: i32) -> String {
    format!(
        r#"
import "std/places.rml";
import "std/roads.rml";
component tmap() {{
    <map title="T" road={{<road deck width={{{w}}} worn={{{worn}}}>
                              <along every={{{every}}} side="alternate"><lamppost/></along>
                          </road>}}>
        <area length={{16}}/>
        <marsh>
            <area length={{90}} biome="swamp" roughness={{0.1}}>
                <chest side="left"/>
                <turn dir="right" angle={{45}}/>
                <chest side="right"/>
                <hill rise={{2}} size={{5x5}} side="left"><barrel/></hill>
            </area>
        </marsh>
        <area length={{50}}><lake side="center" size={{22x30}} depth={{4}}/></area>
        <area length={{50}}><shallows side="center" size={{5x24}}/></area>
        <area length={{16}}/>
    </map>
}}
"#
    )
}

/// The map as the terrain shaped it, and its finished blocks.
fn both(src: &str, seed: u64) -> (Out, Compiled) {
    let c = check_str(src);
    let o = run_checked(&c, seed).unwrap_or_else(|d| panic!("seed {seed}: {d:?}"));
    let m = compile(&c, seed).unwrap_or_else(|d| panic!("seed {seed}: {d:?}"));
    (o, m)
}

fn id(w: &crate::world::World, x: i32, y: i32, z: i32) -> String {
    let s = w.block_state(w.get_block(BlockPos::new(x, y, z)));
    s.id().trim_start_matches("minecraft:").to_string()
}

/// The columns of the map's road that are decks, and their level.
fn decks(s: &Shaped) -> Vec<(i32, i32, i32)> {
    (0..s.deck.v.len())
        .filter(|&i| s.on_posts.v[i] && s.road.v[i] == 1)
        .map(|i| {
            let (x, z) = s.surface.xz(i);
            (x, s.deck.v[i], z)
        })
        .collect()
}

/// The player on the playable land of a map.
fn player(s: &Shaped, w: &crate::world::World, only: &dyn Fn(usize) -> bool) -> Player {
    let cols: Vec<(i32, i32)> = (0..s.strip.v.len())
        .filter(|&i| s.strip.v[i] <= 2.0 && only(i))
        .map(|i| s.strip.xz(i))
        .collect();
    let x = |f: fn(i32, i32) -> i32| cols.iter().map(|c| c.0).reduce(f).unwrap();
    let z = |f: fn(i32, i32) -> i32| cols.iter().map(|c| c.1).reduce(f).unwrap();
    let y = (SEA - 8, SEA + 24);
    Player::new(w, (x(i32::min), z(i32::min)), (x(i32::max), z(i32::max)), y)
}

/// How many seeds to try: `RML_SEEDS=20 cargo test --lib decks` looks further than the suite does.
fn more_seeds(usually: u64) -> u64 {
    std::env::var("RML_SEEDS").map_or(usually, |n| n.parse().expect("a number"))
}

const SEA: i32 = super::features::SEA_LEVEL;

/// Whoever can get somewhere in the water or the marsh (from `start`) can get back, and from beside a
/// deck up onto it or ashore within a short way.
fn nobody_is_stuck(o: &Out, w: &crate::world::World, p: &Player, start: Place, what: &str) {
    let s = o.terrain.shaped();
    let there = p.far(&[start], false);
    let back = p.far(&[start], true);
    let up: Vec<Place> = there
        .keys()
        .filter(|f| {
            s.deck
                .get(f.0, f.2)
                .is_some_and(|d| d != NO_WATER && 2 * d < f.1)
                || s.road.get(f.0, f.2) == Some(1)
        })
        .copied()
        .collect();
    let near = p.far(&up, true);
    let at_deck: BTreeSet<(i32, i32)> = (0..s.deck.v.len())
        .filter(|&i| s.on_posts.v[i])
        .flat_map(|i| {
            let (x, z) = s.deck.xz(i);
            (-4..=4).flat_map(move |dz| (-4..=4).map(move |dx| (x + dx, z + dz)))
        })
        .collect();
    let mut wet = 0;
    for f in there.keys() {
        let Some(i) = s.surface.idx(f.0, f.2) else {
            continue;
        };
        if s.strip.v[i] > 0.0 {
            continue;
        }
        if !back.contains_key(f) {
            // The lowest feet round it, in half blocks above the sea.
            for z in f.2 - 5..=f.2 + 5 {
                let row = (f.0 - 8..=f.0 + 8).map(|x| p.lowest(x, z).map(|q| q.1 - 2 * SEA));
                println!(
                    "{z:4} {}",
                    row.map(|q| format!("{:3}", q.unwrap_or(99)))
                        .collect::<String>()
                );
            }
        }
        assert!(
            back.contains_key(f),
            "{what}: no way back from {f:?} ({})",
            id(w, f.0, f.1.div_euclid(2) - 1, f.2)
        );
        if s.water.v[i] != NO_WATER {
            wet += 1;
            if at_deck.contains(&(f.0, f.2)) {
                let n = near.get(f).copied().unwrap_or(usize::MAX);
                assert!(n <= 30, "{what}: {n} steps from {f:?} up to the deck");
            }
        }
    }
    assert!(wet > 200, "{what}: only {wet} places in water reached");
}

/// The road can be walked from end to end over its own columns without a jump or a step down: there is a way on
/// which no block is more than half a block higher or lower than the last. On a deck that goes for every two blocks
/// beside each other, missing boards apart, and it is level but for the half blocks by which it climbs to the land. Gives how many of its
/// columns have no board.
fn walks_to_the_end(s: &Shaped, w: &crate::world::World, p: &Player, what: &str) -> usize {
    let on = |x: i32, z: i32| s.road.get(x, z) == Some(1);
    let bare = |x: i32, z: i32| {
        let y = s.deck.at(x, z) + i32::from(s.slab.at(x, z));
        s.on_posts.get(x, z) == Some(true) && id(w, x, y, z) == "air"
    };
    let feet = |x: i32, z: i32| {
        let i = s.surface.idx(x, z).unwrap();
        let half = if s.on_posts.v[i] {
            2 * s.deck.v[i] + 2 + i32::from(s.slab.v[i])
        } else {
            2 * s.surface.v[i].max(s.deck.v[i]) + 2 + i32::from(s.slab.v[i])
        };
        p.top(x, z, half, half)
    };
    let (mut gaps, mut level, mut decks) = (0, 0, 0);
    let mut start = BTreeSet::new();
    let mut smooth = BTreeSet::new();
    for i in (0..s.road.v.len()).filter(|&i| s.road.v[i] == 1) {
        let (x, z) = s.road.xz(i);
        if bare(x, z) {
            gaps += 1;
            continue;
        }
        let Some(f) = feet(x, z) else {
            // (Something stands on the road.)
            let y = s.deck.v[i];
            assert!(
                !s.on_posts.v[i],
                "{what}: no way over the deck at ({x}, {z}) y {y} half {}: {:?}",
                s.slab.v[i],
                (y - 1..=y + 4).map(|y| id(w, x, y, z)).collect::<Vec<_>>()
            );
            continue;
        };
        if (x, z) == (s.route[0].0, s.route[0].1) {
            start.insert((x, z));
        }
        for (dx, dz) in [(1, 0), (-1, 0), (0, 1), (0, -1)] {
            let q = (x + dx, z + dz);
            if !on(q.0, q.1) || bare(q.0, q.1) {
                continue;
            }
            let Some(g) = feet(q.0, q.1) else { continue };
            if (f - g).abs() <= 1 {
                smooth.insert((x, z, q.0, q.1));
            }
            // (On land, rows at two heights may meet on the inside of a bend.)
            let land = !s.on_posts.v[i] && s.on_posts.get(q.0, q.1) != Some(true);
            assert!(
                land || (f - g).abs() <= 1,
                "{what}: a step of {} at ({x}, {z}), deck {} {:?}, half {} {:?}",
                g - f,
                s.on_posts.v[i],
                s.on_posts.get(q.0, q.1),
                f - 2 * SEA,
                s.route
                    .iter()
                    .position(|r| (r.0, r.1) == (x, z))
                    .map(|k| &s.route[k - 6..k + 6]),
            );
        }
        if s.on_posts.v[i] {
            decks += 1;
            level += i32::from(s.slab.v[i]);
        }
    }
    assert!(level * 10 >= decks * 8, "{what}: {level} of {decks} level");
    // Right through to the end.
    let mut todo: Vec<(i32, i32)> = start.iter().copied().collect();
    while let Some((x, z)) = todo.pop() {
        for q in [(x + 1, z), (x - 1, z), (x, z + 1), (x, z - 1)] {
            if smooth.contains(&(x, z, q.0, q.1)) && start.insert(q) {
                todo.push(q);
            }
        }
    }
    let end = s.route[s.route.len() - 1];
    assert!(
        start.contains(&(end.0, end.1)),
        "{what}: the road stops somewhere"
    );
    gaps
}

/// Whoever is in the water beside a deck gets onto it there, with nothing to help them: from every place in the water
/// next to a board in one move, unless something is in the way (a pile, what stands there).
fn up_anywhere(s: &Shaped, w: &crate::world::World, p: &Player, what: &str) {
    let (mut up, mut all) = (0, 0);
    for (x, y, z) in decks(s) {
        for (dx, dz) in [(1, 0), (-1, 0), (0, 1), (0, -1)] {
            let (a, b) = (x + dx, z + dz);
            let Some(water) = s.water.get(a, b).filter(|&w| w != NO_WATER && w == y) else {
                continue;
            };
            if s.deck.at(a, b) != NO_WATER {
                continue;
            }
            all += 1;
            let there = p.top(a, b, 2 * water, 2 * water).map(|f| (a, f, b));
            let deck = p.top(x, z, 2 * y + 3, 2 * y + 3).map(|f| (x, f, z));
            if let (Some(from), Some(to)) = (there, deck) {
                let on = |q: &Place| *q == to;
                assert!(
                    p.far_within(&[from], &on).contains(&to),
                    "{what}: not up from {from:?} to {to:?}: {:?} {:?}",
                    (y - 1..=y + 4).map(|y| id(w, a, y, b)).collect::<Vec<_>>(),
                    (y - 1..=y + 4).map(|y| id(w, x, y, z)).collect::<Vec<_>>()
                );
                up += 1;
            }
        }
    }
    assert!(
        all > 40 && up * 10 >= all * 6,
        "{what}: up from {up} of {all}"
    );
}

#[test]
fn a_deck_crosses_the_water_at_every_width() {
    let more = more_seeds(1);
    for (w, n) in crate::layout::ROAD_WIDTHS
        .into_iter()
        .flat_map(|w| (0..more).map(move |n| (w, n)))
    {
        let seed = w as u64 + 10 * n;
        let what = format!("{w} wide, seed {seed}");
        let (o, m) = both(&source(w, "0.0", 9), seed);
        let s = o.terrain.shaped();
        let ds = decks(s);
        let kinds: BTreeSet<String> = ds
            .iter()
            .filter_map(|&(x, _, z)| s.water_kind.get(x, z))
            .map(|k| format!("{k:?}"))
            .collect();
        for k in ["Marsh", "Lake", "Sea"] {
            assert!(kinds.contains(k), "{what}: no deck over the {k}: {kinds:?}");
        }
        // It is half a block above the water but where it ramps up to a shore.
        let (mut over, mut just) = (0, 0);
        for &(x, y, z) in &ds {
            let water = s.water.get(x, z).unwrap();
            if water == NO_WATER {
                continue;
            }
            assert!(y >= water, "{what}: the deck is in the water at ({x}, {z})");
            over += 1;
            // Its boards are slabs on the water's surface.
            just += i32::from(y == water && id(&m.world, x, y + 1, z) == "oak_slab");
        }
        assert!(
            just * 10 >= over * 9,
            "{what}: {just} of {over} half a block up"
        );
        // It is ground where it starts and ends, and between areas.
        for k in (0..s.route.len())
            .filter(|&k| !s.areas.iter().any(|a| (a.along.0..=a.along.1).contains(&k)))
        {
            let (x, z, _) = s.route[k];
            assert_eq!(s.on_posts.get(x, z), Some(false), "{what}: between areas");
        }
        water_is_a_fixed_point(&o);
        o.terrain.water_is_stable().unwrap();
        no_way_out(&o);
        super::widths::walks_without_a_jump(&o, &what);
        let p = player(s, &m.world, &|_| true);
        let gaps = walks_to_the_end(s, &m.world, &p, &what);
        assert_eq!(gaps, 0, "{what}: a new one has all its boards");
        let start = p.lowest(s.route[0].0, s.route[0].1).unwrap();
        nobody_is_stuck(&o, &m.world, &p, start, &what);
        up_anywhere(s, &m.world, &p, &what);
        // The lamps stand at the deck's level beside it, on posts down to the bed.
        let lamps: Vec<BlockPos> = late(&m, "lamppost");
        let beside = |l: &BlockPos| {
            (-1..=1).any(|dz| (-1..=1).any(|dx| ds.contains(&(l.x + dx, l.y - 4, l.z + dz))))
                && s.water.get(l.x, l.z).is_some_and(|w| w != NO_WATER)
        };
        let on_water: Vec<&BlockPos> = lamps.iter().filter(|l| beside(l)).collect();
        assert!(on_water.len() >= 4, "{what}: lamps {lamps:?}");
        for l in on_water {
            let bed = s.surface.get(l.x, l.z).unwrap();
            for y in bed + 1..l.y {
                let b = id(&m.world, l.x, y, l.z);
                assert!(b.ends_with("_fence"), "{what}: {b} under the lamp at {l}");
            }
        }
    }
}

/// Where the topmost blocks are of what the roads' `<along>`s placed.
fn late(m: &Compiled, name: &str) -> Vec<BlockPos> {
    let what = format!("/late=/{name}");
    let mut out: Vec<BlockPos> = m
        .report
        .drawn
        .iter()
        .filter(|d| d.path.to_string().contains(&what))
        .map(|d| d.pos)
        .collect();
    out.dedup();
    out
}

/// Lamps along a deck change nothing of the deck, and an old one can be walked too.
#[test]
fn a_worn_deck_with_lamps_is_the_same_deck_and_can_be_walked() {
    let more = more_seeds(2);
    for seed in 1..=more {
        let (o, lit) = both(&source(3, "1.0", 8), seed);
        let (_, dark) = both(&source(3, "1.0", 100_000), seed);
        let s = o.terrain.shaped();
        for (x, y, z) in decks(s) {
            for dy in 0..=1 {
                let a = id(&lit.world, x, y + dy, z);
                assert_eq!(
                    a,
                    id(&dark.world, x, y + dy, z),
                    "at ({x}, {}, {z})",
                    y + dy
                );
            }
        }
        let what = format!("worn, seed {seed}");
        let p = player(s, &lit.world, &|_| true);
        let gaps = walks_to_the_end(s, &lit.world, &p, &what);
        let all = decks(s).len();
        assert!(
            (3..all / 20).contains(&gaps),
            "{what}: {gaps} boards missing of {all}"
        );
        let start = p.lowest(s.route[0].0, s.route[0].1).unwrap();
        nobody_is_stuck(&o, &lit.world, &p, start, &what);
    }
}

/// A marsh is as wet as it says, a block deep nearly everywhere, and right up to a deck; a road that is
/// no deck stays dry in it.
#[test]
fn a_marsh_is_as_wet_as_it_says() {
    for (wet, deck) in [(0.4, "false"), (0.75, "true"), (0.9, "true")] {
        let src = format!(
            r#"
import "std/roads.rml";
component tmap() {{
    <map title="T"><area length={{10}}/>
        <marsh wet={{{wet}}}>
            <area length={{110}} biome="swamp" roughness={{0.1}} road={{<road deck={{{deck}}}/>}}/>
        </marsh>
    </map>
}}
"#
        );
        for seed in [1, 2, 3] {
            let o = run(&src, seed).unwrap();
            let s = o.terrain.shaped();
            let along = s.areas[1].along;
            let mut n = [0.0f32; 3]; // marsh, under water, a block deep
            let mut close = [0.0f32; 2]; // beside the road, under water there
            for i in 0..s.surface.v.len() {
                let k = s.along.v[i] as usize;
                let open = s.strip.v[i] - s.band_start.v[i] < -6.0 && s.strip.v[i] <= 0.0;
                if !open || k < along.0 + 4 || k + 4 > along.1 {
                    continue;
                }
                let w = s.water.v[i];
                let (x, z) = s.surface.xz(i);
                let d = s
                    .route
                    .iter()
                    .map(|r| (r.0 - x).pow(2) + (r.1 - z).pow(2))
                    .min()
                    .unwrap();
                if s.road.v[i] == 1 {
                    assert_eq!(s.on_posts.v[i], deck == "true", "({x}, {z})");
                    continue;
                }
                if deck == "false" && d <= 64 {
                    continue;
                }
                n[0] += 1.0;
                n[1] += f32::from(u8::from(w != NO_WATER));
                n[2] += f32::from(u8::from(w == s.surface.v[i] + 1));
                if d <= 16 {
                    close[0] += 1.0;
                    close[1] += f32::from(u8::from(w != NO_WATER));
                }
            }
            let share = n[1] / n[0];
            assert!(
                (share - wet).abs() <= 0.12,
                "seed {seed}: {share} of it, not {wet}"
            );
            assert!(
                n[2] / n[1] >= 0.8,
                "seed {seed}: {} a block deep",
                n[2] / n[1]
            );
            if deck == "true" {
                assert!(
                    close[1] / close[0] >= 0.75,
                    "seed {seed}: {close:?} at the deck"
                );
            }
        }
    }
}

/// Whether one can see from `a` to `b` (block coordinates): no block in between that hides things.
fn sees(w: &crate::world::World, a: (f32, f32, f32), b: (f32, f32, f32)) -> bool {
    let d = (b.0 - a.0, b.1 - a.1, b.2 - a.2);
    let n = (4.0 * (d.0 * d.0 + d.1 * d.1 + d.2 * d.2).sqrt()) as i32;
    (1..n).all(|i| {
        let t = i as f32 / n as f32;
        let at = |p: f32, q: f32| (p + t * q).floor() as i32;
        let p = (at(a.0, d.0), at(a.1, d.1), at(a.2, d.2));
        let block = id(w, p.0, p.1, p.2);
        !walk::solid(&block) || block.ends_with("_fence")
    })
}

/// The Mirefen: the boardwalk is the only dry way; everything the quests want is reachable, the wisps
/// show the way to the islet one after the other, and the islet has water all round.
#[test]
fn the_mirefen_can_be_played() {
    let path =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("examples/lamplighter/map.rml");
    let c = crate::check::check_path(&path);
    let more = more_seeds(0);
    for seed in [42, 7].into_iter().chain(100..100 + more) {
        let what = format!("seed {seed}");
        let m = match compile(&c, seed) {
            Ok(m) => m,
            Err(_) if seed >= 100 => continue,
            Err(d) => panic!("{what}: {d:?}"),
        };
        let o = run_checked(&c, seed).unwrap();
        let w = &m.world;
        let s = o.terrain.shaped();
        let mire = s
            .areas
            .iter()
            .position(|a| a.path.to_string().contains("mirefen"))
            .unwrap();
        let along = s.areas[mire].along;
        let here = |i: usize| {
            let k = s.along.v[i] as usize;
            (along.0.saturating_sub(12)..along.1 + 4).contains(&k)
        };
        let p = player(s, w, &here);
        let r = s.route[along.0];
        let start = p.lowest(r.0, r.1).unwrap();
        nobody_is_stuck(&o, w, &p, start, &what);
        let there = p.far(&[start], false);
        // The boardwalk, right through.
        let (mut on_deck, mut paved) = (0, 0);
        for &(x, z, _) in &s.route[along.0..=along.1] {
            paved += 1;
            on_deck += i32::from(s.on_posts.get(x, z) == Some(true));
        }
        assert!(on_deck * 10 >= paved * 9, "{what}: {on_deck} of {paved}");
        // Everything the area's quests and pickups want.
        let drawn = |name: &str| -> Vec<BlockPos> {
            m.report
                .drawn
                .iter()
                .filter(|d| {
                    let p = d.path.to_string();
                    p.contains("mirefen/") && p.contains(name)
                })
                .map(|d| d.pos)
                .collect()
        };
        for (name, least) in [
            ("room/hesper/hesper", 1),
            ("glowcap_patch/patch/group/pickup", 4),
            ("nave/room/pickup", 1),
            ("sunken_cache/islet/hill/chest", 1),
            ("fen_shrine/plaza/group/lamp", 1),
        ] {
            let at = drawn(name);
            assert!(at.len() >= least, "{what}: {name}: {at:?}");
            for b in at {
                // (The lamp's head is five up its post.)
                let b = if name.ends_with("lamp") {
                    BlockPos::new(b.x, s.surface.get(b.x, b.z).unwrap() + 1, b.z)
                } else {
                    b
                };
                let ok = p.near(b, 3).iter().any(|f| there.contains_key(f));
                assert!(ok, "{what}: {name} at {b} can't be reached");
            }
        }
        // The wisps, from the boardwalk on: each shows from the last.
        let lights: Vec<BlockPos> = late(&m, "wisp");
        // (The flames, over their light.)
        let lights: Vec<BlockPos> = lights
            .into_iter()
            .filter(|l| id(w, l.x, l.y - 1, l.z) == "light")
            .collect();
        assert!(lights.len() >= 4, "{what}: wisps {lights:?}");
        let eye = |f: &Place| (f.0 as f32 + 0.5, f.1 as f32 / 2.0 + 1.62, f.2 as f32 + 0.5);
        let lamp = |l: &BlockPos| (l.x as f32 + 0.5, l.y as f32 + 0.3, l.z as f32 + 0.5);
        let far = |f: &Place, l: &BlockPos| ((f.0 - l.x).pow(2) + (f.2 - l.z).pow(2)) as f32;
        let seen = there.keys().any(|f| {
            s.on_posts.get(f.0, f.2) == Some(true)
                && far(f, &lights[0]) <= 144.0
                && sees(w, eye(f), lamp(&lights[0]))
        });
        assert!(
            seen,
            "{what}: the first wisp can't be seen from the boardwalk"
        );
        for l in lights.windows(2) {
            assert!(far(&(l[0].x, 0, l[0].z), &l[1]) <= 144.0, "{what}: {l:?}");
            let ok = there
                .keys()
                .any(|f| far(f, &l[0]) <= 4.0 && sees(w, eye(f), lamp(&l[1])));
            assert!(
                ok,
                "{what}: the wisp at {} can't be seen from {}",
                l[1], l[0]
            );
        }
        // The islet: no dry way to its chest, and the last wisp is near it.
        let chest = drawn("sunken_cache/islet/hill/chest")[0];
        let last = lights.last().unwrap();
        assert!(
            far(&(chest.x, 0, chest.z), last) <= 400.0,
            "{what}: {last} {chest}"
        );
        let mut seen = BTreeSet::from([(chest.x, chest.z)]);
        let mut todo = vec![(chest.x, chest.z)];
        while let Some((x, z)) = todo.pop() {
            assert!(seen.len() < 400, "{what}: the islet at {chest} is no islet");
            for (dx, dz) in [(1, 0), (-1, 0), (0, 1), (0, -1)] {
                let q = (x + dx, z + dz);
                if s.water.get(q.0, q.1) == Some(NO_WATER) && seen.insert(q) {
                    todo.push(q);
                }
            }
        }
    }
}
