//! Draws a building's [`Plan`] over the real ground: the building's shell. Realize places the
//! furniture (the rooms' contents) afterwards, inside it.
//!
//! Each body (the main one, then each wing) is drawn in order (each step its own rng fork,
//! keyed by the building's path, so tuning one never reshuffles another):
//! 1. **ground contact**: a stone foundation down to the ground (through water, to its bed)
//!    under every column, so it
//!    steps down a slope and shows as a plinth on the low side; on steep or wet ground (or
//!    in `<stilts>`) frame posts instead. The floor level itself was chosen by layout
//!    (`layout::building::settle`) to disturb the ground least.
//! 2. **walls and floors**: frame posts at the corners, frame beams at every floor line,
//!    infill walls (by the `walls` look), interior walls, slabs with holes where stairs come
//!    up; cellars of stone below the ground; interiors cleared.
//! 3. **openings**: doors (exterior and interior), and the windows layout chose (by the
//!    `windows` look).
//! 4. **stairs** between floors (flights along the walls with landings where they turn, or
//!    ladders), up into the attic too.
//! 5. **roof** with its overhang, gable walls up to it, a small gable window, tie beams (or
//!    the attic's floor and its rooms' walls).
//! 6. **details**: the sign by the door, steps down from each door to the ground, vines by
//!    `moss`.
//!
//! A wing is drawn over the main body where they meet only at the shared wall (and above the
//! main roof), so neither carves into the other. Then the **attachments** (window sills, a
//! woodshed, a gallery...: RML components at the shell's marks, built by layout) go wherever
//! the shell left nothing (their footings down to the ground through anything), and finally
//! stair corner shapes and fence/pane joins ([`Blocks::finish`]).

use std::collections::{BTreeMap, BTreeSet};

use super::brush::{self, RoofShape, stairs, stairs_top};
use super::plan::{Attached, Foundation, Plan, Rect, Shape, StairKind, WallLook, WindowLook};
use super::{Blocks, Dir, Pos, Style, spot_rng, with_axis};
use crate::rng::Rng;
use crate::version::families;

/// Ground slope (blocks of height difference under the body) above which `auto` stands the
/// building on stilts instead of a solid foundation.
pub const STEEP: i32 = 5;
/// Most steps down from a door to the ground.
pub const MAX_STEPS: i32 = 6;

/// The drawn shell: blocks, and the text of any signs among them.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Drawn {
    pub blocks: Blocks,
    pub signs: Vec<(Pos, Vec<Vec<crate::syntax::rich::Rich>>)>,
    /// The cells the roof covers (its blocks, from its underside up): over the walls, an
    /// attachment may take them (a chimney passing through the roof).
    pub roof: BTreeSet<Pos>,
    /// Each attachment (in drawing order: per body, as in the plan) and the cells its blocks
    /// survived in: where the shell left room, an earlier attachment didn't, and no later
    /// footing went through.
    pub attached: Vec<(crate::expand::Path, BTreeSet<Pos>)>,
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
            if plan.cellars > 0 {
                return false;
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

/// The height of the roof's block over every column it covers, as [`draw`] draws it.
pub fn roof_heights(plan: &Plan) -> BTreeMap<(i32, i32), i32> {
    roof_spans(plan)
        .into_iter()
        .map(|(c, (_, top))| (c, top))
        .collect()
}

/// The lowest and highest block of the roof over every column it covers, as [`draw`] draws it.
pub fn roof_spans(plan: &Plan) -> BTreeMap<(i32, i32), (i32, i32)> {
    let mut scratch = Blocks::default();
    draw_roof(&mut scratch, plan, &Style::default(), &Rng::new(0))
}

fn draw_roof(
    b: &mut Blocks,
    plan: &Plan,
    style: &Style,
    key: &Rng,
) -> BTreeMap<(i32, i32), (i32, i32)> {
    let eaves = plan.eaves();
    let base = plan.roof_base();
    match plan.roof {
        RoofShape::Cone if plan.shape == Shape::Rect => brush::roof_spans(
            b,
            RoofShape::Spire,
            (eaves.x0, eaves.z0),
            (eaves.x1, eaves.z1),
            base,
            None,
            style,
            key,
        ),
        r => brush::roof_spans(
            b,
            r,
            (eaves.x0, eaves.z0),
            (eaves.x1, eaves.z1),
            base,
            Some(plan.ridge_x()),
            style,
            key,
        ),
    }
}

/// Moves the outside walls of floor `j` and every floor above a block out on each of the plan's
/// jetty sides (a jetty), one side after another, so each corner moves out on both of its
/// sides: each block of the wall's row from `j`'s slab to the top plate goes one out. The
/// slab's beam stays on the wall below too (the jetty stands on it); behind the new wall the
/// floors and the top plate run on, the other walls and inner walls reach it, and the rooms
/// gain the strip. Under each post of the new walls, and at the corners of the walls below, a
/// bracket: an upside-down stair against the wall below (not over a window or a door).
fn jetty(b: &mut Blocks, plan: &Plan, style: &Style, j: usize, top: i32) {
    let sides: Vec<Dir> = Dir::ALL
        .into_iter()
        .filter(|d| plan.jetty_sides().contains(d))
        .collect();
    let mut ext = plan.body;
    for &d in &sides {
        jetty_side(b, plan, style, j, top, d, ext);
        ext = ext.grow_side(d, 1);
    }
    let ylo = plan.floor_y(j) - 1;
    let body = plan.body;
    for &d in &sides {
        let row = edge(body, d);
        let (ox, oz) = d.step();
        let bracket = stairs_top(&style.floor_stairs, d.opposite());
        for (k, &(x, z)) in row.iter().enumerate() {
            let end = k == 0 || k + 1 == row.len();
            let (nx, nz) = (x + ox, z + oz);
            let post = b.get((nx, ylo + 1, nz)).is_some_and(families::is_log);
            let wall_below = b.get((x, ylo - 1, z)).is_some_and(|bl| {
                !bl.contains("glass")
                    && !bl.contains("pane")
                    && !bl.contains("door")
                    && !bl.contains("stairs")
                    && bl != "air"
            });
            if (end || post) && wall_below && b.get((nx, ylo - 1, nz)).is_none() {
                b.set((nx, ylo - 1, nz), bracket.clone());
            }
        }
    }
}

/// The cells of `r`'s edge on side `d`, in order along it.
fn edge(r: Rect, d: Dir) -> Vec<(i32, i32)> {
    match d {
        Dir::North => (r.x0..=r.x1).map(|x| (x, r.z0)).collect(),
        Dir::South => (r.x0..=r.x1).map(|x| (x, r.z1)).collect(),
        Dir::West => (r.z0..=r.z1).map(|z| (r.x0, z)).collect(),
        Dir::East => (r.z0..=r.z1).map(|z| (r.x1, z)).collect(),
    }
}

/// One side of [`jetty`]: the wall on side `d` of the outline `ext` (the body, grown by the
/// sides already moved) moves a block out.
fn jetty_side(b: &mut Blocks, plan: &Plan, style: &Style, j: usize, top: i32, d: Dir, ext: Rect) {
    let ylo = plan.floor_y(j) - 1;
    let n = plan.floors.len();
    let slabs: BTreeSet<i32> = (j + 1..n).map(|i| plan.floor_y(i) - 1).collect();
    // The floor a height belongs to.
    let floor_at = |y: i32| (j..n).rev().find(|&i| plan.floor_y(i) - 1 <= y);
    let movable = |bl: &str| !bl.contains("door");
    // Blocks that hang on the wall from inside (a ladder, a wall torch): the wall stays.
    let hangs = |bl: &str| {
        [
            "ladder",
            "wall_torch",
            "wall_sign",
            "wall_banner",
            "button",
            "lever",
        ]
        .iter()
        .any(|k| bl.contains(k))
    };
    let (ox, oz) = d.step();
    let row = edge(ext, d);
    for (k, &(x, z)) in row.iter().enumerate() {
        let end = k == 0 || k + 1 == row.len();
        for y in ylo..=top {
            let from = (x, y, z);
            let Some(bl) = b.get(from).map(str::to_string) else {
                continue;
            };
            b.set((x + ox, y, z + oz), bl.clone());
            if y == ylo {
                continue;
            }
            let inward = (x - ox, z - oz);
            let behind = b.get((inward.0, y, inward.1)).map(str::to_string);
            let inner_wall = floor_at(y)
                .and_then(|i| plan.floors.get(i))
                .is_some_and(|fp| fp.walls.contains(&inward));
            let fill = if slabs.contains(&y) && !end {
                style.floor.clone()
            } else if end || inner_wall {
                match behind {
                    Some(bl) if movable(&bl) && !bl.contains("glass") && !bl.contains("pane") => bl,
                    _ => style.wall.clone(),
                }
            } else if behind.as_deref().is_some_and(hangs) {
                style.wall.clone()
            } else if y == top {
                match behind {
                    _ if plan.attic.is_some() => style.floor.clone(),
                    // A tie beam across the top plate reaches the new wall.
                    Some(bl) if families::is_log(&bl) => bl,
                    _ => "air".to_string(),
                }
            } else {
                "air".to_string()
            };
            b.set(from, fill);
        }
    }
}

/// The wall cell beside the first outside door where the building's sign hangs, and the
/// way out.
pub fn sign_cell(plan: &Plan) -> Option<(i32, i32, Dir)> {
    plan.sign.as_ref()?;
    let d = plan
        .floors
        .get(plan.cellars)?
        .doors
        .iter()
        .find(|d| d.exterior)?;
    let (sx, sz) = d.dir.cw().step();
    let (wx, wz) = (d.x + sx, d.z + sz);
    let corner = plan.shape == Shape::Rect
        && (wx == plan.body.x0 || wx == plan.body.x1)
        && (wz == plan.body.z0 || wz == plan.body.z1);
    if !plan.is_outer_wall(wx, wz) || corner {
        return None;
    }
    Some((wx, wz, d.dir))
}

/// Draws the shell of `plan` (and its wings and attachments), in its own frame (y 0 = the
/// ground floor's stand level). `ground(x, z)` is the ground's stand level at a column of
/// the footprint, relative to that floor (negative: the ground is lower). On dry ground the
/// ground's top solid block is one below it; see [`draw_over`] for ground under water.
pub fn draw(plan: &Plan, style: &Style, ground: &dyn Fn(i32, i32) -> i32, key: &Rng) -> Drawn {
    draw_over(plan, style, ground, &|x, z| ground(x, z) - 1, key)
}

/// [`draw`] where the ground's top solid block `surface(x, z)` (relative like `ground`; under
/// water, the bed) need not be just below the stand level: the foundation, stilts, the
/// steps' supports and attachments' footings reach down to it, as builds' footings do
/// (`layout::ground::fill_footing`).
pub fn draw_over(
    plan: &Plan,
    style: &Style,
    ground: &dyn Fn(i32, i32) -> i32,
    surface: &dyn Fn(i32, i32) -> i32,
    key: &Rng,
) -> Drawn {
    draw_looks(plan, style, (ground, surface), key, &|_| None)
}

/// [`draw_over`] with each attachment in the look `look` picks for it (an index into its
/// looks, [`Attached::look`]; `None` the initial one): realize draws a reactive attachment's
/// every look this way, the others in their initial one.
#[allow(clippy::type_complexity)]
pub fn draw_looks(
    plan: &Plan,
    style: &Style,
    (ground, surface): (&dyn Fn(i32, i32) -> i32, &dyn Fn(i32, i32) -> i32),
    key: &Rng,
    look: &dyn Fn(&Attached) -> Option<usize>,
) -> Drawn {
    let stilts = on_stilts(plan, ground);
    let mut out = draw_body(plan, style, (ground, surface), key, stilts);
    for (i, wing) in plan.wings.iter().enumerate() {
        let w = draw_body(
            wing,
            style,
            (ground, surface),
            &key.fork(&format!("wing{i}")),
            stilts,
        );
        let top = wing.wall_top();
        for (p, b) in w.blocks.map {
            let (x, y, z) = p;
            let keep = if plan.is_inside(x, z) {
                // Inside the main body only above its roof (a tower's roof over it).
                out.blocks.get(p).is_none()
            } else if plan.in_body(x, z) {
                // The shared wall: the wing's walls and doors, and above them only where
                // the main body has nothing.
                y <= top || !out.blocks.solid(p)
            } else {
                true
            };
            if keep {
                out.blocks.set(p, b);
                if w.roof.contains(&p) {
                    out.roof.insert(p);
                } else {
                    out.roof.remove(&p);
                }
            }
        }
        out.signs.extend(w.signs);
    }
    // The attachments, wherever the shell left nothing, and through the roof over the walls
    // (a ridge chimney); never through the walls, nor the eaves.
    let bodies = plan.bodies();
    let in_any = |x: i32, z: i32| bodies.iter().any(|b| b.in_body(x, z));
    // Which attachment wrote each cell last (an index into `out.attached`).
    let mut owner: BTreeMap<Pos, usize> = BTreeMap::new();
    for body in &bodies {
        for a in &body.attached {
            let i = out.attached.len();
            out.attached.push((a.path.clone(), BTreeSet::new()));
            let bx = a.look(look(a));
            for (p, b) in &bx.blocks {
                // `box.pave` follows the ground: realize lays it.
                if bx.paves.contains(p) {
                    continue;
                }
                let free = match out.blocks.get(*p) {
                    None => true,
                    // The first attachment wins.
                    Some(_) if owner.contains_key(p) => false,
                    Some(_) if out.roof.contains(p) && in_any(p.0, p.2) => true,
                    Some(b) => families::base(b) == "air" && !in_any(p.0, p.2),
                };
                if free {
                    out.blocks.set(*p, b.block.clone());
                    owner.insert(*p, i);
                }
            }
            for (&(x, z), (top, block)) in &bx.footings {
                // Unlike the rest of an attachment, a footing punches through the shell's
                // blocks, as a build's footing does (the last write wins).
                crate::layout::ground::fill_footing(*top, surface(x, z), |y| {
                    out.blocks.set((x, y, z), block.clone());
                    owner.insert((x, y, z), i);
                });
            }
            out.signs
                .extend(bx.signs.iter().map(|(p, l)| (*p, l.clone())));
        }
    }
    for (p, i) in owner {
        out.attached[i].1.insert(p);
    }
    out.blocks.finish();
    out
}

/// The lowest block of a column standing on the ground at local column `(x, z)`: the
/// ground's top solid block (under water, the bed: a foundation, a stilt or a step's support
/// reaches it, as a build's footing does), at most [`FOOTING_DEPTH`] below the block under
/// the stand level `g`.
///
/// [`FOOTING_DEPTH`]: crate::layout::ground::FOOTING_DEPTH
fn foot(g: i32, surface: i32) -> i32 {
    surface.clamp(g - 1 - crate::layout::ground::FOOTING_DEPTH, g - 1)
}

/// One body: the main building or a wing. `ground` gives the stand level at a column,
/// `surface` the ground's top solid block (see [`draw_over`]).
#[allow(clippy::type_complexity)]
fn draw_body(
    plan: &Plan,
    style: &Style,
    (ground, surface): (&dyn Fn(i32, i32) -> i32, &dyn Fn(i32, i32) -> i32),
    key: &Rng,
    stilts: bool,
) -> Drawn {
    let mut out = Drawn::default();
    let b = &mut out.blocks;
    let s = plan.story.max(3);
    let n = plan.floors.len().max(1);
    let cellars = plan.cellars.min(n - 1);
    let top = plan.wall_top();
    let body = plan.body;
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
    let (stone_low, timber, all_stone) = match plan.walls {
        WallLook::Auto => (
            character < 35 && style.wall != style.stone,
            (35..65).contains(&character) && style.frame != style.wall,
            false,
        ),
        WallLook::Plain => (false, false, false),
        WallLook::Timber => (false, style.frame != style.wall, false),
        WallLook::StoneBase => (style.wall != style.stone, false, false),
        WallLook::Stone => (false, false, true),
    };
    let bay = 3 + ck.below(2) as usize;
    // A stone building is stone to its corners and beams: dressed stone, quoins at the
    // corners and a string course at every floor line and under the eaves.
    let corner_post = if all_stone {
        style.quoin.clone()
    } else {
        frame_up.clone()
    };
    let beam = |axis: &str| {
        if all_stone {
            style.quoin.clone()
        } else {
            with_axis(&style.frame, axis)
        }
    };
    // Long-and-short quoins: beside each corner, the dressed stone reaches one block further
    // along one face on even courses and along the other on odd ones.
    let quoin_tail = |x: i32, z: i32, y: i32| {
        let along_x = y.rem_euclid(2) == 0;
        let (dx, dz) = if along_x { (1, 0) } else { (0, 1) };
        all_stone && (is_corner(x - dx, z - dz) || is_corner(x + dx, z + dz))
    };
    let ring: Vec<(i32, i32)> = ring_order(plan, &outer);
    let ring_pos: BTreeMap<(i32, i32), usize> =
        ring.iter().enumerate().map(|(i, &c)| (c, i)).collect();
    let posts: BTreeSet<(i32, i32)> = ring
        .iter()
        .enumerate()
        .filter(|&(i, &(x, z))| is_corner(x, z) || i % 3 == 0)
        .map(|(_, c)| *c)
        .collect();
    let weathered = |block: &str, p: Pos, e: f64, holes: bool, k: &Rng, what: &str| {
        let mut r = spot_rng(k, p, what);
        style.weather(block, e, holes, &mut r)
    };

    // 1. Ground contact.
    let fkey = key.fork("foundation");
    for &(x, z) in &cells {
        let g = ground(x, z);
        let low = foot(g, surface(x, z));
        let wall = outer.contains(&(x, z));
        if stilts {
            if wall && posts.contains(&(x, z)) {
                for y in low..=-2 {
                    b.set((x, y, z), frame_up.clone());
                }
            }
        } else {
            for y in low..=-2 {
                let e = if y >= g - 1 { 1.0 } else { 0.6 };
                let bl = weathered(&style.stone, (x, y, z), e, false, &fkey, "f")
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
            weathered(&style.stone, (x, -1, z), 1.0, false, &fkey, "p")
                .unwrap_or_else(|| style.stone.clone())
        };
        b.set((x, -1, z), slab);
    }

    // 2. Walls, floors and interiors.
    let mut holes: BTreeMap<usize, BTreeSet<(i32, i32)>> = BTreeMap::new();
    for st in &plan.stairs {
        holes
            .entry(st.from + 1)
            .or_default()
            .extend(st.holes(plan.story));
    }
    let no_holes = BTreeSet::new();
    for i in 0..n {
        let fp = plan.floors.get(i).cloned().unwrap_or_default();
        let y0 = plan.floor_y(i);
        let below = i < cellars;
        let inner_walls: BTreeSet<(i32, i32)> = fp.walls.iter().copied().collect();
        let hole = holes.get(&i).unwrap_or(&no_holes);
        for &(x, z) in &cells {
            let wall = outer.contains(&(x, z));
            if i > 0 {
                // The slab under this floor: a frame beam around the outside (stone below
                // the ground and over a cellar's walls), floor inside.
                let p = (x, y0 - 1, z);
                let bl = if wall {
                    if i <= cellars {
                        weathered(&style.stone, p, 0.6, false, &fkey, "c")
                            .unwrap_or_else(|| style.stone.clone())
                    } else {
                        beam(along(x, z))
                    }
                } else if hole.contains(&(x, z)) {
                    "air".to_string()
                } else {
                    style.floor.clone()
                };
                b.set(p, bl);
            } else if cellars > 0 {
                // The deepest cellar's floor.
                b.set((x, y0 - 1, z), style.stone.clone());
            }
            for y in y0..y0 + s - 1 {
                let p = (x, y, z);
                if wall {
                    if below {
                        let bl = weathered(&style.stone, p, 0.4, false, &wkey, "c")
                            .unwrap_or_else(|| style.stone.clone());
                        b.set(p, bl);
                    } else if is_corner(x, z) || (!fp.open_sides && quoin_tail(x, z, y)) {
                        let bl = if all_stone {
                            weathered(&corner_post, p, 0.4, false, &wkey, "q")
                                .unwrap_or_else(|| corner_post.clone())
                        } else {
                            corner_post.clone()
                        };
                        b.set(p, bl);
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
                        let ground_floor = i == cellars;
                        let stone = all_stone || (stone_low && ground_floor && (n > 1 || y <= 1));
                        let (block, e) = if stone {
                            (&style.stone, if y == 0 { 1.0 } else { 0.6 })
                        } else {
                            (&style.wall, if ground_floor && y == 0 { 1.0 } else { 0.35 })
                        };
                        match weathered(block, p, e, y > 1, &wkey, "w") {
                            Some(bl) => b.set(p, bl),
                            None => b.set(p, "air"),
                        }
                    }
                } else if inner_walls.contains(&(x, z)) {
                    b.set(p, if below { &style.stone } else { &style.wall }.clone());
                } else {
                    b.set(p, "air");
                }
            }
        }
    }
    // The top plate: beams on the walls; inside, the attic's floor, or tie beams across a
    // pitched roof's open attic.
    let ridge_x = plan.ridge_x();
    let attic_holes = holes.get(&plan.floors.len()).unwrap_or(&no_holes);
    for &(x, z) in &cells {
        let p = (x, top, z);
        if outer.contains(&(x, z)) {
            let bl = if is_corner(x, z) {
                corner_post.clone()
            } else {
                beam(along(x, z))
            };
            b.set(p, bl);
        } else if plan.roof == RoofShape::Flat || plan.roof == RoofShape::None {
            b.set(p, style.floor.clone());
        } else if plan.attic.is_some() {
            if attic_holes.contains(&(x, z)) {
                b.set(p, "air");
            } else {
                b.set(p, style.floor.clone());
            }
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
    let dkey = key.fork("doors");
    let levels: Vec<(usize, i32)> = (0..=plan.floors.len())
        .filter(|&i| plan.level(i).is_some())
        .map(|i| (i, plan.level_y(i)))
        .collect();
    for &(i, y0) in &levels {
        let Some(fp) = plan.level(i) else { continue };
        for d in &fp.doors {
            let mut r = spot_rng(&dkey, (d.x, y0, d.z), "hinge");
            let hinge = if r.chance(0.5) { "left" } else { "right" };
            let facing = if d.exterior { d.dir.opposite() } else { d.dir };
            brush::door(b, (d.x, y0, d.z), facing, &style.door, hinge);
        }
    }
    let gkey = key.fork("windows");
    for w in &plan.windows {
        let y0 = plan.floor_y(w.floor);
        let mut r = spot_rng(&gkey, (w.x, y0, w.z), "win");
        let broken = r.chance(style.wear * 0.6);
        let pane = |broken: bool| {
            if broken {
                "air".to_string()
            } else {
                style.glass.clone()
            }
        };
        match plan.window_look {
            WindowLook::Plain | WindowLook::Slit => {
                let rows = if s >= 5 && plan.window_look == WindowLook::Plain {
                    2
                } else {
                    1
                };
                for y in y0 + 1..=y0 + rows {
                    b.set((w.x, y, w.z), pane(broken));
                }
            }
            WindowLook::Arched => {
                // A lancet up to just under the beam, its head pointed by two upside-down
                // stairs either side.
                let head = (y0 + s - 3).max(y0 + 2);
                for y in y0 + 1..=head {
                    b.set((w.x, y, w.z), pane(broken));
                }
                let a = w.dir.cw();
                for side in [a, a.opposite()] {
                    let (sx, sz) = side.step();
                    let q = (w.x + sx, head, w.z + sz);
                    if b.get(q)
                        .is_some_and(|bl| !families::is_log(bl) && !bl.contains("door"))
                        && outer.contains(&(q.0, q.2))
                    {
                        let st = families::stairs_of(&style.stone)
                            .unwrap_or_else(|| style.stone_stairs.clone());
                        b.set(q, stairs_top(&st, side.opposite()));
                    }
                }
            }
        }
    }

    // Lintels over the outside doors, where the style asks for them (`lintel`): a beam of
    // the frame across the door and a block either side, or in a stone wall a course of its
    // dressed stone, so it reads as part of the wall. Corners and windows keep their blocks.
    if style.lintel {
        let window_cells: BTreeSet<(i32, i32, i32)> = plan
            .windows
            .iter()
            .flat_map(|w| {
                let y0 = plan.floor_y(w.floor);
                (y0 + 1..y0 + s).map(move |y| (w.x, y, w.z))
            })
            .collect();
        for &(i, y0) in &levels {
            let Some(fp) = plan.level(i) else { continue };
            for d in fp.doors.iter().filter(|d| d.exterior) {
                let (ax, az) = d.dir.cw().step();
                for k in -1..=1 {
                    let (x, z) = (d.x + k * ax, d.z + k * az);
                    let p = (x, y0 + 2, z);
                    if !outer.contains(&(x, z)) || is_corner(x, z) || window_cells.contains(&p) {
                        continue;
                    }
                    let Some(here) = b.get(p) else { continue };
                    let stone = families::base(here) == families::base(&style.stone)
                        || families::base(here) == families::base(&style.quoin);
                    let lintel = if stone {
                        style.quoin.clone()
                    } else {
                        with_axis(&style.frame, d.dir.cw().axis())
                    };
                    b.set(p, lintel);
                }
            }
        }
    }

    // 4. Stairs.
    for st in &plan.stairs {
        let y0 = plan.level_y(st.from);
        let ceiling = plan.level_y(st.from + 1) - 1;
        match st.kind {
            StairKind::Ladder => {
                let (x, z) = st.steps[0];
                for y in y0..=ceiling {
                    b.set(
                        (x, y, z),
                        format!("ladder[facing={}]", st.wall.opposite().name()),
                    );
                }
            }
            StairKind::Flight => {
                for (&(x, z), (h, dir)) in st.steps.iter().zip(st.rises()) {
                    let y = y0 + h - 1;
                    for yy in y0..y {
                        b.set((x, yy, z), style.floor.clone());
                    }
                    match dir {
                        Some(d) => b.set((x, y, z), stairs(&style.floor_stairs, d)),
                        None if h > 0 => b.set((x, y, z), style.floor.clone()),
                        None => {}
                    }
                    for yy in y + 1..(y + 3).min(ceiling) {
                        b.set((x, yy, z), "air");
                    }
                }
            }
            StairKind::Spiral | StairKind::Wall => {
                // A spiral's newel, through the floor above; the steps and landings on it
                // (or, up the wall, on the wall), nothing under them.
                if st.kind == StairKind::Spiral {
                    for (x, z) in st.newel.unwrap_or_else(|| plan.newel()).cells() {
                        for y in y0..=ceiling {
                            b.set((x, y, z), frame_up.clone());
                        }
                    }
                }
                for (&(x, z), (h, dir)) in st.steps.iter().zip(st.rises()) {
                    let y = y0 + h - 1;
                    match dir {
                        Some(d) => b.set((x, y, z), stairs(&style.floor_stairs, d)),
                        None => b.set((x, y, z), style.floor.clone()),
                    }
                    for yy in y + 1..(y + 3).min(ceiling) {
                        b.set((x, yy, z), "air");
                    }
                }
            }
        }
    }

    // The railing round each spiral's well on the floor above, and along a wall spiral's
    // open side.
    for st in &plan.stairs {
        let y = plan.level_y(st.from + 1);
        for &(x, z) in &st.rail {
            b.set((x, y, z), style.post.clone());
        }
        let y0 = plan.level_y(st.from);
        for &(x, dy, z) in &st.posts {
            b.set((x, y0 + dy, z), style.post.clone());
        }
    }

    // A jetty: from its floor up, the front wall stands a block out over the wall below.
    if let Some(j) = plan.jetty_from().filter(|&j| j > cellars && j < n) {
        jetty(b, plan, style, j, top);
    }

    // 5. Roof.
    let rkey = key.fork("roof");
    let spans = draw_roof(b, plan, style, &rkey);
    for (&(x, z), &(lo, hi)) in &spans {
        out.roof.extend((lo..=hi).map(|y| (x, y, z)));
    }
    let heights: BTreeMap<(i32, i32), i32> = spans.iter().map(|(&c, &(_, t))| (c, t)).collect();
    // Gable walls up to the underside of the roof (never into it: a steep roof's courses are
    // two deep), and the attic cleared under it. Over a jetty the outline under the roof is
    // the jettied one: a block out on each jettied side.
    let (mut roof_cells, mut roof_outer) = (cells.clone(), outer.clone());
    if plan.jetty_from().is_some_and(|j| j > cellars && j < n) {
        let jr = plan.jettied();
        roof_cells = jr.cells().collect();
        roof_outer = Dir::ALL.into_iter().flat_map(|d| edge(jr, d)).collect();
    }
    for &(x, z) in &roof_cells {
        let Some(&(h, _)) = spans.get(&(x, z)) else {
            continue;
        };
        for y in top + 1..h {
            if roof_outer.contains(&(x, z)) {
                let p = (x, y, z);
                let block = if all_stone { &style.stone } else { &style.wall };
                if let Some(bl) = weathered(block, p, 0.3, true, &wkey, "g") {
                    b.set(p, bl);
                }
            } else {
                b.set_if_empty((x, y, z), "air");
            }
        }
    }
    // The attic's rooms: inner walls up to the roof, and their doors.
    if let Some(at) = &plan.attic {
        let y0 = top + 1;
        for &(x, z) in &at.walls {
            let h = spans.get(&(x, z)).map_or(y0 + 2, |s| s.0);
            for y in y0..h {
                b.set((x, y, z), style.wall.clone());
            }
        }
        for d in &at.doors {
            let mut r = spot_rng(&dkey, (d.x, y0, d.z), "hinge");
            let hinge = if r.chance(0.5) { "left" } else { "right" };
            brush::door(b, (d.x, y0, d.z), d.dir, &style.door, hinge);
        }
    }
    // A small window high in each gable.
    if matches!(plan.roof, RoofShape::Gable | RoofShape::Steep) && plan.shape == Shape::Rect {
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
        for (i, (x, z)) in mid.into_iter().enumerate() {
            let shared = plan.shared.is_some_and(|sd| {
                let (dx, dz) = sd.step();
                !plan.in_body(x + dx, z + dz)
            });
            if shared {
                continue;
            }
            let _ = i;
            if heights.get(&(x, z)).is_some_and(|&h| h >= top + 4) {
                b.set((x, top + 2, z), style.glass.clone());
            }
        }
    }

    // 6. Details.
    if let (Some(text), Some((x, z, d))) = (&plan.sign, sign_cell(plan)) {
        let (dx, dz) = d.step();
        let p = (x + dx, 1, z + dz);
        let sign =
            families::wood_form(&style.door, "wall_sign").unwrap_or_else(|| "oak_wall_sign".into());
        b.set(p, format!("{sign}[facing={}]", d.name()));
        out.signs.push((p, sign_lines_rich(text)));
    }
    // Steps from every outside door down (or a path up) to the ground.
    let skey = key.fork("steps");
    let ground_doors = plan
        .floors
        .get(cellars)
        .map(|f| f.doors.as_slice())
        .unwrap_or(&[]);
    for d in ground_doors {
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
            for y in foot(gl, surface(lx, lz))..=-2 {
                b.set((lx, y, lz), frame_up.clone());
            }
            b.set((lx, -1, lz), style.floor.clone());
            // (Through water to its bed: one climbs out of it.)
            for y in (surface(ax, az) + 1).clamp(gl - 4, gl).min(-1)..=-1 {
                let wet = if y < gl { ",waterlogged=true" } else { "" };
                b.set((ax, y, az), format!("ladder[facing={}{wet}]", d.dir.name()));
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
            for y in foot(g, surface(x, z))..level - 1 {
                b.set((x, y, z), style.stone.clone());
            }
        }
    }
    if style.moss > 0.0 {
        let vkey = key.fork("vines");
        let doors: BTreeSet<(i32, i32)> = plan
            .floors
            .iter()
            .flat_map(|f| f.doors.iter().map(|d| (d.x, d.z)))
            .collect();
        for &(x, z) in &ring {
            let Some(d) = out_dir(x, z) else { continue };
            let mut r = spot_rng(&vkey, (x, 0, z), "vine");
            if !r.chance(style.moss * 0.3) || doors.contains(&(x, z)) {
                continue;
            }
            let (dx, dz) = d.step();
            let (vx, vz) = (x + dx, z + dz);
            let len = r.range_i32(2, top.max(3));
            for y in (top - len).max(0)..top {
                b.set_if_empty((vx, y, vz), format!("vine[{}=true]", d.opposite().name()));
            }
        }
    }
    out
}

/// Whether a cell is within the plan's footprint.
fn in_footprint(plan: &Plan, x: i32, z: i32) -> bool {
    (0..plan.size.0).contains(&x) && (0..plan.size.1).contains(&z)
}

/// The outer wall cells in order around the building (clockwise from the north-west), so
/// posts and windows can be spaced along them.
pub fn ring_order(plan: &Plan, outer: &BTreeSet<(i32, i32)>) -> Vec<(i32, i32)> {
    let b = plan.body;
    let (cx2, cz2) = (b.x0 + b.x1, b.z0 + b.z1);
    let mut cells: Vec<(i32, i32)> = outer.iter().copied().collect();
    // By angle around the middle, starting north-west, clockwise.
    let ang = |x: i32, z: i32| {
        let a = super::pseudo_angle(i64::from(2 * x - cx2), i64::from(2 * z - cz2));
        // Start at the north-west (half way from west to north).
        (a + super::ANGLE_UNIT / 2).rem_euclid(4 * super::ANGLE_UNIT)
    };
    cells.sort_by_key(|&(x, z)| (ang(x, z), x, z));
    cells
}

/// The width of a line of sign text in the game's font, in pixels (each glyph with its
/// one-pixel gap; the default font's narrow letters are narrower).
pub fn text_width(s: &str) -> i32 {
    s.chars()
        .map(|c| match c {
            '!' | '\'' | ',' | '.' | ':' | ';' | 'i' | '|' => 2,
            '`' | 'l' => 3,
            ' ' | '"' | '(' | ')' | '*' | 'I' | '[' | ']' | 't' | '{' | '}' => 4,
            '<' | '>' | 'f' | 'k' => 5,
            '@' | '~' => 7,
            _ => 6,
        })
        .sum()
}

/// How wide a sign's line may be, in pixels.
pub const SIGN_WIDTH: i32 = 90;
/// Lines on one side of a sign.
pub const SIGN_LINES: usize = 4;

/// A sign's text broken into lines that fit its width (as many lines as it takes: a sign
/// shows the first [`SIGN_LINES`]; `box.sign` continues a longer text on more signs).
pub fn wrap_sign(text: &str) -> Vec<String> {
    let mut lines: Vec<String> = Vec::new();
    for word in text.split_whitespace() {
        let mut word = word.to_string();
        // A word longer than a line is broken across lines.
        while text_width(&word) > SIGN_WIDTH {
            let mut cut = String::new();
            for c in word.chars() {
                if text_width(&format!("{cut}{c}")) > SIGN_WIDTH {
                    break;
                }
                cut.push(c);
            }
            word = word[cut.len()..].to_string();
            lines.push(cut);
        }
        match lines.last_mut() {
            Some(l) if text_width(l) + text_width(" ") + text_width(&word) <= SIGN_WIDTH => {
                l.push(' ');
                l.push_str(&word);
            }
            _ => lines.push(word),
        }
    }
    lines
}

/// Styled sign text in lines that fit a sign (at most [`SIGN_LINES`]), keeping its styles.
pub fn sign_lines_rich(text: &[crate::syntax::rich::Rich]) -> Vec<Vec<crate::syntax::rich::Rich>> {
    let lines = sign_lines(&crate::syntax::rich::plain(text));
    crate::syntax::rich::restyle(&lines, text)
}

/// A sign's text in lines that fit it (at most [`SIGN_LINES`]).
pub fn sign_lines(text: &str) -> Vec<String> {
    let mut lines = wrap_sign(text);
    lines.truncate(SIGN_LINES);
    lines
}
