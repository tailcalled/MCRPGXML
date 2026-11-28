//! Draws a building's [`Plan`] over the real ground: the building's shell. Realize places the
//! furniture (the rooms' contents) afterwards, inside it.
//!
//! In order (each step its own rng fork, keyed by the building's path, so tuning one never
//! reshuffles another):
//! 1. **ground contact**: a stone foundation down to the ground under every column, so it
//!    steps down a slope and shows as a plinth on the low side; on steep or wet ground (or
//!    when asked) frame posts instead (stilts). The floor level itself was chosen by layout
//!    (`layout::building::settle`) to disturb the ground least.
//! 2. **walls and floors**: frame posts at the corners, frame beams at every floor line,
//!    infill walls, interior walls, slabs with holes where stairs come up; interiors cleared.
//! 3. **openings**: doors (exterior and interior), windows at irregular spacing on every
//!    outer face (never beside a door, behind a ladder or where an inner wall meets), sills.
//! 4. **stairs** between floors (flights along the walls, or ladders).
//! 5. **roof** with its overhang, gable walls up to it, a small gable window, tie beams.
//! 6. **details**: chimney, gallery, sign by the door, steps down from each door to the
//!    ground, vines by `moss`.
//! 7. stair corner shapes and fence/pane joins ([`Blocks::finish`]).

use std::collections::{BTreeMap, BTreeSet};

use super::brush::{self, RoofShape, stairs, stairs_top};
use super::plan::{Foundation, Plan, Shape, StairKind};
use super::{Blocks, Dir, Pos, Style, spot_rng, with_axis};
use crate::rng::Rng;
use crate::version::families;

/// Potted flowers for window boxes.
const FLOWERS: [&str; 5] = [
    "potted_poppy",
    "potted_dandelion",
    "potted_red_tulip",
    "potted_azure_bluet",
    "potted_cornflower",
];

/// Ground slope (blocks of height difference under the body) above which `auto` stands the
/// building on stilts instead of a solid foundation.
pub const STEEP: i32 = 5;
/// Most steps down from a door to the ground.
pub const MAX_STEPS: i32 = 6;

/// The drawn shell: blocks, and the text of any signs among them.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Drawn {
    pub blocks: Blocks,
    pub signs: Vec<(Pos, Vec<String>)>,
}

/// Whether the plan stands on stilts over this ground (`ground` gives the stand level of the
/// ground at a column, relative to the building's floor).
pub fn on_stilts(plan: &Plan, ground: &dyn Fn(i32, i32) -> i32) -> bool {
    match plan.foundation {
        Foundation::Stilts => true,
        Foundation::Plinth => false,
        Foundation::Auto => {
            if plan.lift > 0 {
                return true;
            }
            let hs: Vec<i32> = plan
                .body
                .cells()
                .filter(|&(x, z)| plan.in_body(x, z))
                .map(|(x, z)| ground(x, z))
                .collect();
            let (lo, hi) = (
                hs.iter().copied().min().unwrap_or(0),
                hs.iter().copied().max().unwrap_or(0),
            );
            hi - lo > STEEP
        }
    }
}

/// Draws the shell of `plan`, in its own frame (y 0 = the ground floor's stand level).
/// `ground(x, z)` is the ground's stand level at a column of the footprint, relative to
/// that floor (negative: the ground is lower).
pub fn draw(plan: &Plan, style: &Style, ground: &dyn Fn(i32, i32) -> i32, key: &Rng) -> Drawn {
    let mut out = Drawn::default();
    let b = &mut out.blocks;
    let s = plan.story.max(3);
    let n = plan.floors.len().max(1);
    let top = n as i32 * s - 1;
    let body = plan.body;
    let stilts = on_stilts(plan, ground);
    let cells: Vec<(i32, i32)> = body.cells().filter(|&(x, z)| plan.in_body(x, z)).collect();
    let outer: BTreeSet<(i32, i32)> = cells
        .iter()
        .copied()
        .filter(|&(x, z)| plan.is_outer_wall(x, z))
        .collect();
    let is_corner = |x: i32, z: i32| {
        plan.shape == Shape::Rect
            && (x == body.x0 || x == body.x1)
            && (z == body.z0 || z == body.z1)
    };
    // The direction out of the building from an outer wall cell (the first open side).
    let out_dir = |x: i32, z: i32| {
        Dir::ALL.into_iter().find(|d| {
            let (dx, dz) = d.step();
            !plan.in_body(x + dx, z + dz)
        })
    };
    // Which way a beam on an outer wall cell runs (along the wall).
    let along = |x: i32, z: i32| match out_dir(x, z) {
        Some(Dir::North | Dir::South) => "x",
        _ => "z",
    };
    let frame_up = Style::upright(&style.frame);
    let wkey = key.fork("walls");
    // The building's character, so a street of them isn't a row of copies: plain walls, a
    // ground floor (or base) of stone, or timber framing with posts every few blocks.
    let mut ck = key.fork("character");
    let character = ck.below(100);
    let stone_low = character < 35 && style.wall != style.stone;
    let timber = (35..65).contains(&character) && style.frame != style.wall;
    let bay = 3 + ck.below(2) as usize;

    // 1. Ground contact.
    let fkey = key.fork("foundation");
    let mut ring_i = 0;
    let ring: Vec<(i32, i32)> = ring_order(plan, &outer);
    let ring_pos: BTreeMap<(i32, i32), usize> =
        ring.iter().enumerate().map(|(i, &c)| (c, i)).collect();
    let posts: BTreeSet<(i32, i32)> = ring
        .iter()
        .enumerate()
        .filter(|&(i, &(x, z))| is_corner(x, z) || i % 3 == 0)
        .map(|(_, c)| *c)
        .collect();
    for &(x, z) in &cells {
        let g = ground(x, z);
        let wall = outer.contains(&(x, z));
        if stilts {
            if wall && posts.contains(&(x, z)) {
                for y in (g - 1)..=-2 {
                    b.set((x, y, z), frame_up.clone());
                }
            }
        } else {
            for y in (g - 1)..=-2 {
                let e = if y >= g - 1 { 1.0 } else { 0.6 };
                let mut r = spot_rng(&fkey, (x, y, z), "f");
                let bl = style
                    .weather(&style.stone, e, false, &mut r)
                    .unwrap_or_else(|| style.stone.clone());
                b.set((x, y, z), bl);
            }
        }
        // The ground floor's slab: a stone plinth course under the walls, or a beam on stilts.
        let slab = if !wall {
            style.floor.clone()
        } else if stilts {
            with_axis(&style.frame, along(x, z))
        } else {
            let mut r = spot_rng(&fkey, (x, -1, z), "p");
            style
                .weather(&style.stone, 1.0, false, &mut r)
                .unwrap_or_else(|| style.stone.clone())
        };
        b.set((x, -1, z), slab);
        ring_i += 1;
    }
    let _ = ring_i;

    // 2. Walls, floors and interiors.
    let holes: BTreeMap<usize, BTreeSet<(i32, i32)>> = plan
        .stairs
        .iter()
        .map(|st| (st.from + 1, st.holes().into_iter().collect()))
        .fold(BTreeMap::new(), |mut m, (f, h): (usize, BTreeSet<_>)| {
            m.entry(f).or_insert_with(BTreeSet::new).extend(h);
            m
        });
    for i in 0..n {
        let fp = plan.floors.get(i).cloned().unwrap_or_default();
        let y0 = i as i32 * s;
        let inner_walls: BTreeSet<(i32, i32)> = fp.walls.iter().copied().collect();
        let no_holes = BTreeSet::new();
        let hole = holes.get(&i).unwrap_or(&no_holes);
        for &(x, z) in &cells {
            let wall = outer.contains(&(x, z));
            if i > 0 {
                // The slab between floors: a frame beam around the outside, floor inside.
                let bl = if wall {
                    with_axis(&style.frame, along(x, z))
                } else if hole.contains(&(x, z)) {
                    "air".to_string()
                } else {
                    style.floor.clone()
                };
                b.set((x, y0 - 1, z), bl);
            }
            for y in y0..y0 + s - 1 {
                let p = (x, y, z);
                if wall {
                    if is_corner(x, z) {
                        b.set(p, frame_up.clone());
                    } else if fp.open_sides {
                        if posts.contains(&(x, z)) {
                            b.set(p, frame_up.clone());
                        } else if y == y0 {
                            b.set(p, style.post.clone());
                        } else {
                            b.set(p, "air");
                        }
                    } else if timber && ring_pos.get(&(x, z)).is_some_and(|k| k % bay == 0) {
                        b.set(p, frame_up.clone());
                    } else {
                        let stone = stone_low && i == 0 && (n > 1 || y <= 1);
                        let (block, e) = if stone {
                            (&style.stone, if y == 0 { 1.0 } else { 0.6 })
                        } else {
                            (&style.wall, if i == 0 && y == 0 { 1.0 } else { 0.35 })
                        };
                        let mut r = spot_rng(&wkey, p, "w");
                        match style.weather(block, e, y > 1, &mut r) {
                            Some(bl) => b.set(p, bl),
                            None => b.set(p, "air"),
                        }
                    }
                } else if inner_walls.contains(&(x, z)) {
                    b.set(p, style.wall.clone());
                } else {
                    b.set(p, "air");
                }
            }
        }
    }
    // The top plate: beams on the walls, tie beams across a pitched roof's attic.
    let ridge_x = body.w() >= body.d();
    for &(x, z) in &cells {
        let p = (x, top, z);
        if outer.contains(&(x, z)) {
            let bl = if is_corner(x, z) {
                frame_up.clone()
            } else {
                with_axis(&style.frame, along(x, z))
            };
            b.set(p, bl);
        } else if plan.roof == RoofShape::Flat || plan.roof == RoofShape::None {
            b.set(p, style.floor.clone());
        } else {
            let tie = if ridge_x {
                (x - body.x0) % 3 == 0
            } else {
                (z - body.z0) % 3 == 0
            };
            if tie && plan.shape == Shape::Rect {
                b.set(p, with_axis(&style.frame, if ridge_x { "z" } else { "x" }));
            } else {
                b.set(p, "air");
            }
        }
    }

    // 3. Openings: doors, then windows.
    let mut no_window: BTreeSet<(i32, i32, usize)> = BTreeSet::new();
    let dkey = key.fork("doors");
    for (i, fp) in plan.floors.iter().enumerate() {
        let y0 = i as i32 * s;
        for d in &fp.doors {
            let mut r = spot_rng(&dkey, (d.x, y0, d.z), "hinge");
            let hinge = if r.chance(0.5) { "left" } else { "right" };
            let facing = if d.exterior { d.dir.opposite() } else { d.dir };
            brush::door(b, (d.x, y0, d.z), facing, &style.door, hinge);
            if d.exterior {
                // A lintel over an outside door.
                b.set(
                    (d.x, y0 + 2, d.z),
                    with_axis(&style.trim, d.dir.cw().axis()),
                );
            }
            for k in -1..=1 {
                let (cx, cz) = d.dir.cw().step();
                no_window.insert((d.x + k * cx, d.z + k * cz, i));
            }
        }
    }
    // Where a ladder or flight leans on a wall, or an inner wall meets the outer one.
    for st in &plan.stairs {
        for &(x, z) in st.steps.iter().chain([&st.approach, &st.landing]) {
            for d in Dir::ALL {
                let (dx, dz) = d.step();
                no_window.insert((x + dx, z + dz, st.from));
                no_window.insert((x + dx, z + dz, st.from + 1));
            }
        }
    }
    for (i, fp) in plan.floors.iter().enumerate() {
        for &(x, z) in &fp.walls {
            for d in Dir::ALL {
                let (dx, dz) = d.step();
                no_window.insert((x + dx, z + dz, i));
            }
        }
    }
    let chimney = plan
        .chimney
        .then(|| chimney_cell(plan, &outer, &no_window, key))
        .flatten();
    if let Some((cx, cz)) = chimney {
        for i in 0..n {
            no_window.insert((cx, cz, i));
        }
    }
    let sign_cell = plan.sign.as_ref().and_then(|_| {
        let d = plan.floors.first()?.doors.iter().find(|d| d.exterior)?;
        let (sx, sz) = d.dir.cw().step();
        let (wx, wz) = (d.x + sx, d.z + sz);
        if !outer.contains(&(wx, wz)) || is_corner(wx, wz) {
            return None;
        }
        Some((wx, wz, d.dir))
    });
    if let Some((x, z, _)) = sign_cell {
        no_window.insert((x, z, 0));
    }
    let gkey = key.fork("windows");
    for i in 0..n {
        let fp = plan.floors.get(i).cloned().unwrap_or_default();
        if fp.open_sides {
            continue;
        }
        let y0 = i as i32 * s;
        let rows: Vec<i32> = if s >= 5 {
            vec![y0 + 1, y0 + 2]
        } else {
            vec![y0 + 1]
        };
        let mut last: BTreeMap<Dir, i32> = BTreeMap::new();
        for &(x, z) in &ring {
            if is_corner(x, z) || no_window.contains(&(x, z, i)) {
                continue;
            }
            let Some(d) = out_dir(x, z) else { continue };
            let pos_along = if d.axis() == "z" { x } else { z };
            let gap = last.get(&d).map_or(9, |&p| (pos_along - p).abs());
            let mut r = spot_rng(&gkey, (x, y0, z), "win");
            let want = gap >= 2 && r.chance(if gap >= 4 { 0.7 } else { 0.35 });
            if !want {
                continue;
            }
            last.insert(d, pos_along);
            let broken = r.chance(style.wear * 0.6);
            for &y in &rows {
                b.set(
                    (x, y, z),
                    if broken {
                        "air".into()
                    } else {
                        style.glass.clone()
                    },
                );
            }
            // A sill under some of them, outside.
            let (dx, dz) = d.step();
            if r.chance(0.5) && !plan.in_body(x + dx, z + dz) {
                let sill =
                    families::stairs_of(&style.trim).unwrap_or_else(|| style.floor_stairs.clone());
                b.set_if_empty((x + dx, y0, z + dz), stairs_top(&sill, d.opposite()));
                // Flowers in some, where people still live.
                if style.wear < 0.4 && r.chance(0.4) {
                    let f = FLOWERS[r.below(FLOWERS.len() as u64) as usize];
                    b.set_if_empty((x + dx, rows[0], z + dz), f);
                }
            }
        }
    }

    // 4. Stairs.
    for st in &plan.stairs {
        let y0 = st.from as i32 * s;
        match st.kind {
            StairKind::Ladder => {
                let (x, z) = st.steps[0];
                for y in y0..y0 + s {
                    b.set(
                        (x, y, z),
                        format!("ladder[facing={}]", st.wall.opposite().name()),
                    );
                }
            }
            StairKind::Flight => {
                for (j, &(x, z)) in st.steps.iter().enumerate() {
                    let next = st.steps.get(j + 1).copied().unwrap_or(st.landing);
                    let dir = Dir::of_step(next.0 - x, next.1 - z).unwrap_or(Dir::North);
                    let y = y0 + j as i32;
                    for yy in y0..y {
                        b.set((x, yy, z), style.floor.clone());
                    }
                    b.set((x, y, z), stairs(&style.floor_stairs, dir));
                    for yy in y + 1..(y + 3).min(y0 + s - 1) {
                        b.set((x, yy, z), "air");
                    }
                }
            }
        }
    }

    // 5. Roof.
    let ov = if plan.roof.overhangs() {
        plan.overhang.max(0)
    } else {
        0
    };
    let eaves = body.grow(ov);
    let base = if plan.roof == RoofShape::Flat {
        top + 1
    } else {
        top + 1 - ov
    };
    let rkey = key.fork("roof");
    let heights = match plan.roof {
        RoofShape::Cone if plan.shape == Shape::Rect => brush::roof(
            b,
            RoofShape::Hip,
            (eaves.x0, eaves.z0),
            (eaves.x1, eaves.z1),
            base,
            None,
            style,
            &rkey,
        ),
        r => brush::roof(
            b,
            r,
            (eaves.x0, eaves.z0),
            (eaves.x1, eaves.z1),
            base,
            Some(ridge_x),
            style,
            &rkey,
        ),
    };
    // Gable walls up to the roof, and the attic cleared under it.
    for &(x, z) in &cells {
        let Some(&h) = heights.get(&(x, z)) else {
            continue;
        };
        for y in top + 1..h {
            if outer.contains(&(x, z)) {
                let p = (x, y, z);
                let mut r = spot_rng(&wkey, p, "g");
                if let Some(bl) = style.weather(&style.wall, 0.3, true, &mut r) {
                    b.set(p, bl);
                }
            } else {
                b.set_if_empty((x, y, z), "air");
            }
        }
    }
    // A small window high in each gable.
    if plan.roof == RoofShape::Gable && plan.shape == Shape::Rect {
        let mid = if ridge_x {
            [
                (body.x0, (body.z0 + body.z1) / 2),
                (body.x1, (body.z0 + body.z1) / 2),
            ]
        } else {
            [
                ((body.x0 + body.x1) / 2, body.z0),
                ((body.x0 + body.x1) / 2, body.z1),
            ]
        };
        for (x, z) in mid {
            if heights.get(&(x, z)).is_some_and(|&h| h >= top + 4) {
                b.set((x, top + 2, z), style.glass.clone());
            }
        }
    }

    // 6. Details.
    if let Some((x, z)) = chimney {
        let h = heights
            .get(&(x, z))
            .copied()
            .unwrap_or(top + 1)
            .max(top + 1);
        for y in -1..=h + 1 {
            b.set((x, y, z), style.stone.clone());
        }
        b.set((x, h + 2, z), style.stone_slab.clone());
    }
    for (i, fp) in plan.floors.iter().enumerate() {
        if !fp.gallery {
            continue;
        }
        let y0 = i as i32 * s;
        let ring_out = body.grow(1);
        for (x, z) in ring_out.cells() {
            if plan.in_body(x, z) {
                continue;
            }
            let next_to_body = Dir::ALL.iter().any(|d| {
                let (dx, dz) = d.step();
                plan.in_body(x + dx, z + dz)
            }) || (plan.shape == Shape::Round
                && [(1, 1), (1, -1), (-1, 1), (-1, -1)]
                    .iter()
                    .any(|(dx, dz)| plan.in_body(x + dx, z + dz)));
            if !next_to_body {
                continue;
            }
            b.set((x, y0 - 1, z), style.floor.clone());
            b.set((x, y0, z), style.post.clone());
        }
    }
    if let (Some(text), Some((x, z, d))) = (&plan.sign, sign_cell) {
        let (dx, dz) = d.step();
        let p = (x + dx, 1, z + dz);
        let sign =
            families::wood_form(&style.door, "wall_sign").unwrap_or_else(|| "oak_wall_sign".into());
        b.set(p, format!("{sign}[facing={}]", d.name()));
        out.signs.push((p, sign_lines(text)));
    }
    // Steps from every outside door down (or a path up) to the ground.
    let skey = key.fork("steps");
    for d in plan
        .floors
        .first()
        .map(|f| f.doors.as_slice())
        .unwrap_or(&[])
    {
        if !d.exterior {
            continue;
        }
        let (dx, dz) = d.dir.step();
        if stilts {
            // A landing, and a ladder down its outer face.
            let (lx, lz) = (d.x + dx, d.z + dz);
            let (ax, az) = (d.x + 2 * dx, d.z + 2 * dz);
            if !in_footprint(plan, ax, az) {
                continue;
            }
            let gl = ground(lx, lz).min(ground(ax, az));
            for y in (gl - 1)..=-2 {
                b.set((lx, y, lz), frame_up.clone());
            }
            b.set((lx, -1, lz), style.floor.clone());
            for y in gl.min(-1)..=-1 {
                b.set((ax, y, az), format!("ladder[facing={}]", d.dir.name()));
            }
            continue;
        }
        for j in 1..=MAX_STEPS {
            let (x, z) = (d.x + j * dx, d.z + j * dz);
            if !in_footprint(plan, x, z) {
                break;
            }
            let g = ground(x, z);
            let level = 1 - j;
            if g >= level {
                // The ground is here: a path into the door, dug in if the ground is higher.
                for y in level..g {
                    b.set((x, y, z), "air");
                }
                let mut r = spot_rng(&skey, (x, level, z), "path");
                if j == 1 || r.chance(0.6) {
                    b.set((x, level - 1, z), style.path.clone());
                }
                break;
            }
            b.set(
                (x, level - 1, z),
                stairs(&style.stone_stairs, d.dir.opposite()),
            );
            for y in (g - 1)..level - 1 {
                b.set((x, y, z), style.stone.clone());
            }
        }
    }
    // A little roof over an outside door that no eave shelters.
    for d in plan
        .floors
        .first()
        .map(|f| f.doors.as_slice())
        .unwrap_or(&[])
    {
        if !d.exterior || stilts {
            continue;
        }
        let (dx, dz) = d.dir.step();
        let (ox, oz) = (d.x + dx, d.z + dz);
        if b.get((ox, 3, oz)).is_some() || b.get((ox, 4, oz)).is_some() {
            continue;
        }
        let (ax, az) = d.dir.cw().step();
        for k in -1..=1 {
            b.set_if_empty(
                (ox + k * ax, 3, oz + k * az),
                stairs(&style.roof, d.dir.opposite()),
            );
        }
    }
    if let Some(side) = plan.lean_to {
        lean_to(b, plan, style, side, ground, &frame_up, key);
    }
    if style.moss > 0.0 {
        let vkey = key.fork("vines");
        for &(x, z) in &ring {
            let Some(d) = out_dir(x, z) else { continue };
            let mut r = spot_rng(&vkey, (x, 0, z), "vine");
            if !r.chance(style.moss * 0.3) {
                continue;
            }
            let (dx, dz) = d.step();
            let (vx, vz) = (x + dx, z + dz);
            if plan
                .floors
                .iter()
                .any(|f| f.doors.iter().any(|dd| (dd.x, dd.z) == (x, z)))
            {
                continue;
            }
            let len = r.range_i32(2, top.max(3));
            for y in (top - len).max(0)..top {
                b.set_if_empty((vx, y, vz), format!("vine[{}=true]", d.opposite().name()));
            }
        }
    }
    b.finish();
    out
}

/// A lean-to shed against the `side` wall, three blocks deep: open at the front, a stack of
/// logs inside, its roof sloping down and away from the house under the main eave.
fn lean_to(
    b: &mut Blocks,
    plan: &Plan,
    style: &Style,
    side: Dir,
    ground: &dyn Fn(i32, i32) -> i32,
    post: &str,
    key: &Rng,
) {
    let body = plan.body;
    let (x_wall, sx) = match side {
        Dir::East => (body.x1, 1),
        _ => (body.x0, -1),
    };
    let (z0, z1) = (body.z0 + 1, body.z1 - 1);
    if z1 - z0 < 2 {
        return;
    }
    let log = with_axis(
        &families::wood_form(&style.frame, "log").unwrap_or_else(|| style.frame.clone()),
        "z",
    );
    let mut r = key.fork("lean_to");
    for k in 1..=3 {
        let x = x_wall + sx * k;
        let roof_y = 4 - k;
        for z in z0..=z1 {
            let g = ground(x, z);
            for y in (g - 1)..=-2 {
                b.set((x, y, z), style.stone.clone());
            }
            b.set((x, -1, z), style.path.clone());
            for y in 0..roof_y {
                b.set((x, y, z), "air");
            }
            let back = z == z1;
            let corner = k == 3 && (z == z0 || z == z1);
            if corner {
                for y in 0..roof_y {
                    b.set((x, y, z), post);
                }
            } else if back || k == 3 {
                for y in 0..roof_y {
                    b.set((x, y, z), style.wall.clone());
                }
            } else if z > (z0 + z1) / 2 && k < 3 && r.chance(0.85) {
                // The woodpile.
                for y in 0..(roof_y - 1).max(1) {
                    b.set((x, y, z), log.clone());
                }
            }
        }
        // The roof, one row past each end, under whatever the house's eave already covers.
        let facing = side.opposite();
        for z in z0 - 1..=z1 + 1 {
            b.set_if_empty((x, roof_y, z), stairs(&style.roof, facing));
        }
    }
}

/// Whether a cell is within the plan's footprint.
fn in_footprint(plan: &Plan, x: i32, z: i32) -> bool {
    (0..plan.size.0).contains(&x) && (0..plan.size.1).contains(&z)
}

/// The outer wall cells in order around the building (clockwise from the north-west), so
/// posts and windows can be spaced along them.
fn ring_order(plan: &Plan, outer: &BTreeSet<(i32, i32)>) -> Vec<(i32, i32)> {
    let b = plan.body;
    let (cx2, cz2) = (b.x0 + b.x1, b.z0 + b.z1);
    let mut cells: Vec<(i32, i32)> = outer.iter().copied().collect();
    // By angle around the middle, starting north-west, clockwise.
    cells.sort_by(|&(ax, az), &(bx, bz)| {
        let ang = |x: i32, z: i32| {
            let (vx, vz) = (f64::from(2 * x - cx2), f64::from(2 * z - cz2));
            let a = vz.atan2(vx); // clockwise in screen terms (z down)
            (a + std::f64::consts::PI * 1.75).rem_euclid(std::f64::consts::TAU)
        };
        ang(ax, az)
            .partial_cmp(&ang(bx, bz))
            .unwrap_or(std::cmp::Ordering::Equal)
            .then((ax, az).cmp(&(bx, bz)))
    });
    cells
}

/// A chimney cell: on the back or a side wall, away from corners, doors and stairs.
fn chimney_cell(
    plan: &Plan,
    outer: &BTreeSet<(i32, i32)>,
    no_window: &BTreeSet<(i32, i32, usize)>,
    key: &Rng,
) -> Option<(i32, i32)> {
    let b = plan.body;
    let mut cands: Vec<(i32, i32)> = outer
        .iter()
        .copied()
        .filter(|&(x, z)| {
            z > b.z0 && x > b.x0 && x < b.x1 && !(z == b.z1 && (x == b.x0 || x == b.x1))
        })
        .filter(|&(x, z)| (0..plan.floors.len().max(1)).all(|i| !no_window.contains(&(x, z, i))))
        .collect();
    cands.sort();
    if cands.is_empty() {
        return None;
    }
    let mut r = key.fork("chimney");
    let i = r.below(cands.len() as u64) as usize;
    Some(cands[i])
}

/// A sign's text in lines of at most 15 characters (4 lines).
pub fn sign_lines(text: &str) -> Vec<String> {
    let mut lines: Vec<String> = Vec::new();
    for word in text.split_whitespace() {
        match lines.last_mut() {
            Some(l) if l.len() + 1 + word.len() <= 15 => {
                l.push(' ');
                l.push_str(word);
            }
            _ => lines.push(word.to_string()),
        }
    }
    lines.truncate(4);
    lines
}
