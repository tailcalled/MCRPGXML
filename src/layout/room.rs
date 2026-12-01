//! The `room` layout: things at the semantic spots of a space (a room, a plaza, a square).
//!
//! `at="wall"` (and `"edge"`) stands a thing against a wall (or the space's edge), turned to
//! face into the space; `"corner"` in a corner; `"center"` as near the middle as it fits;
//! `"door"` beside the (first) door, inside; `"behind"` behind the thing before it in the
//! source (a keeper behind a counter), facing the same way; `"floor"` and things without `at`
//! anywhere free. `at` a mark of a build in the space works as everywhere ([`super::marks`]),
//! and `facing="door"` / `"center"` turn a thing towards those points ([`super::spots`]).
//!
//! Every candidate place is checked: inside the space, on free cells, and leaving the cells
//! that must stay walkable (the inside of every door, where stairs start and land) connected
//! to each other. Placement order: corners, walls, the middle, the door, then the rest, each
//! group in source order; candidates are tried in a seeded order keyed by the thing's path,
//! and the search is capped ([`MAX_TRIES`] candidates per thing). What doesn't fit is
//! returned, so the caller can grow the space or report how much is missing.

use std::collections::VecDeque;

use super::spots::{self, Point};
use super::{Item, Kid, Measurer, marks};
use crate::expand::Instance;
use crate::syntax::diag::Diagnostic;
use crate::world::Turn;

/// Most candidate places tried per thing.
pub const MAX_TRIES: usize = 600;

/// The space the room layout fills (cells `0..w` x `0..d`).
#[derive(Clone, Debug, Default)]
pub struct Space {
    pub w: i32,
    pub d: i32,
    /// Cells that aren't free floor: outside a round room, stairs, holes...
    pub blocked: Vec<(i32, i32)>,
    /// Cells that must stay free and connected to each other (door insides, stair ends).
    pub keep: Vec<(i32, i32)>,
    /// Doors: the door cell (in the wall, usually just outside the space) and the cell inside.
    pub doors: Vec<((i32, i32), (i32, i32))>,
    /// Blocks overhead `(x, y, z)` (a beam, a lintel): something taller than `y` can't stand
    /// under them.
    pub overhead: Vec<(i32, i32, i32)>,
}

impl Space {
    pub fn new(w: i32, d: i32) -> Space {
        Space {
            w,
            d,
            ..Space::default()
        }
    }
}

/// Which spot a thing asked for (its `at`).
#[derive(Clone, Copy, PartialEq, Eq, Debug, PartialOrd, Ord)]
enum Want {
    Corner,
    Wall,
    Center,
    Door,
    Behind,
    Free,
}

fn want_of(at: Option<&str>) -> Want {
    match at {
        Some("corner") => Want::Corner,
        Some("wall" | "edge") => Want::Wall,
        Some("center") => Want::Center,
        Some("door") => Want::Door,
        Some("behind") => Want::Behind,
        _ => Want::Free,
    }
}

struct Grid {
    w: i32,
    d: i32,
    taken: Vec<bool>,
}

impl Grid {
    fn idx(&self, x: i32, z: i32) -> Option<usize> {
        ((0..self.w).contains(&x) && (0..self.d).contains(&z)).then(|| (z * self.w + x) as usize)
    }
    fn free(&self, x: i32, z: i32) -> bool {
        self.idx(x, z).is_some_and(|i| !self.taken[i])
    }
    fn fits(&self, x: i32, z: i32, w: i32, d: i32) -> bool {
        (z..z + d).all(|zz| (x..x + w).all(|xx| self.free(xx, zz)))
    }
    fn mark(&mut self, x: i32, z: i32, w: i32, d: i32, v: bool) {
        for zz in z..z + d {
            for xx in x..x + w {
                if let Some(i) = self.idx(xx, zz) {
                    self.taken[i] = v;
                }
            }
        }
    }
    /// Whether every `keep` cell is free and they are all connected through free cells.
    fn keeps_connected(&self, keep: &[(i32, i32)]) -> bool {
        let Some(&first) = keep.first() else {
            return true;
        };
        if keep.iter().any(|&(x, z)| !self.free(x, z)) {
            return false;
        }
        let mut seen = vec![false; self.taken.len()];
        let mut q = VecDeque::from([first]);
        if let Some(i) = self.idx(first.0, first.1) {
            seen[i] = true;
        }
        while let Some((x, z)) = q.pop_front() {
            for (dx, dz) in [(1, 0), (-1, 0), (0, 1), (0, -1)] {
                let (nx, nz) = (x + dx, z + dz);
                if let Some(i) = self.idx(nx, nz)
                    && !self.taken[i]
                    && !seen[i]
                {
                    seen[i] = true;
                    q.push_back((nx, nz));
                }
            }
        }
        keep.iter()
            .all(|&(x, z)| self.idx(x, z).is_some_and(|i| seen[i]))
    }
}

/// Lays `items` out in `space`. Returns the placed kids (offsets inside the space) and the
/// items that didn't fit. Children `at` marks are placed afterwards by the caller.
pub(super) fn place<'t>(
    m: &mut Measurer<'_>,
    _parent: &Instance,
    space: &Space,
    items: Vec<Item<'t>>,
) -> (Vec<Kid<'t>>, Vec<Item<'t>>) {
    let mut grid = Grid {
        w: space.w.max(0),
        d: space.d.max(0),
        taken: vec![false; (space.w.max(0) * space.d.max(0)) as usize],
    };
    for &(x, z) in &space.blocked {
        grid.mark(x, z, 1, 1, true);
    }
    // What bounds the room before anything is placed (walls, a round room's curve, stairs).
    let bounds = Grid {
        w: grid.w,
        d: grid.d,
        taken: grid.taken.clone(),
    };
    // Keep cells are reserved: nothing stands on them.
    let keep = space.keep.clone();
    let mut order: Vec<(Want, usize)> = items
        .iter()
        .enumerate()
        .map(|(i, it)| (want_of(m.placement(it, "at").as_deref()), i))
        .collect();
    // `behind` goes right after the thing before it; the rest by kind, then source order.
    let group = |w: Want| match w {
        Want::Corner => 0,
        Want::Wall => 1,
        Want::Center => 2,
        Want::Door => 3,
        Want::Behind | Want::Free => 4,
    };
    order.sort_by_key(|&(w, i)| (group(w), i));
    let mut slots: Vec<Option<Item<'t>>> = items.into_iter().map(Some).collect();
    let mut kids: Vec<Kid<'t>> = Vec::new();
    let mut misfits = Vec::new();
    let mut placed_at: Vec<Option<usize>> = vec![None; slots.len()];
    let (cx2, cz2) = (space.w, space.d); // the middle, in half blocks
    for (want, i) in order {
        let Some(item) = slots[i].take() else {
            continue;
        };
        let spot_facing = spots::facing_spot(m, &item).is_some();
        // Keyed by the layout's old name, so the same seed still gives the same rooms.
        let mut r = m.rng.fork_path(item.path.segments()).fork("anchor");
        let mut cands: Vec<(i32, i32, Turn)> = Vec::new();
        let turn_for = |m: &mut Measurer<'_>, auto: Turn| {
            if spot_facing {
                Turn::NONE
            } else {
                m.facing(&item, auto)
            }
        };
        match want {
            Want::Wall | Want::Corner => {
                // Back wall first (the far side from the entrance), then the sides, then
                // the front; along each in a seeded order.
                let sides = [
                    (Turn::NONE, 0),
                    (Turn::CW, 1),
                    (Turn::CCW, 1),
                    (Turn::HALF, 2),
                ];
                let mut all: Vec<(i32, i64, i32, i32, Turn)> = Vec::new();
                for (auto, pref) in sides {
                    let t = turn_for(m, auto);
                    let (w, d) = t.size(item.size.w, item.size.d);
                    let along: Vec<(i32, i32)> = match auto.n() {
                        0 => (0..=grid.w - w).map(|x| (x, grid.d - d)).collect(),
                        2 => (0..=grid.w - w).map(|x| (x, 0)).collect(),
                        1 => (0..=grid.d - d).map(|z| (0, z)).collect(),
                        _ => (0..=grid.d - d).map(|z| (grid.w - w, z)).collect(),
                    };
                    for (x, z) in along {
                        let corner = (x == 0 || x + w == grid.w) && (z == 0 || z + d == grid.d);
                        if want == Want::Corner && !corner {
                            continue;
                        }
                        // Not right beside a door.
                        let near_door = space.doors.iter().any(|&(_, (ix, iz))| {
                            ix >= x - 1 && ix <= x + w && iz >= z - 1 && iz <= z + d
                        });
                        let jitter = r.below(1000) as i64;
                        all.push((pref + i32::from(near_door) * 3, jitter, x, z, t));
                    }
                }
                all.sort();
                cands.extend(all.into_iter().map(|(_, _, x, z, t)| (x, z, t)));
            }
            Want::Center | Want::Door | Want::Behind | Want::Free => {
                let t = match want {
                    Want::Free if is_entity(item.inst) => {
                        turn_for(m, Turn::quarters(r.range_i32(0, 3)))
                    }
                    Want::Behind => {
                        let prev = (0..i).rev().find_map(|j| placed_at[j]);
                        let base = prev.map_or(Turn::NONE, |k| kids[k].item.turn);
                        turn_for(m, base)
                    }
                    _ => turn_for(m, Turn::NONE),
                };
                let (w, d) = t.size(item.size.w, item.size.d);
                // Target (in half blocks) the candidates are sorted by distance to.
                let target: Option<(i32, i32)> = match want {
                    Want::Center => Some((cx2, cz2)),
                    Want::Door => space
                        .doors
                        .first()
                        .map(|&(_, (x, z))| (2 * x + 1, 2 * z + 1)),
                    Want::Behind => (0..i).rev().find_map(|j| placed_at[j]).map(|k| {
                        let kd = &kids[k];
                        let (fx, fz) = front(kd.item.turn);
                        let (mx, mz) = (2 * kd.dx + kd.item.size.w, 2 * kd.dz + kd.item.size.d);
                        // Just past its back: half its depth plus half ours, the other way.
                        let reach = if fx != 0 {
                            kd.item.size.w + w
                        } else {
                            kd.item.size.d + d
                        };
                        (mx - fx * reach, mz - fz * reach)
                    }),
                    _ => None,
                };
                let mut all: Vec<(i64, u64, i32, i32)> = Vec::new();
                for z in 0..=grid.d - d {
                    for x in 0..=grid.w - w {
                        let key = match target {
                            Some((tx, tz)) => {
                                let (vx, vz) =
                                    (i64::from(2 * x + w - tx), i64::from(2 * z + d - tz));
                                vx * vx + vz * vz
                            }
                            None => 0,
                        };
                        all.push((key, r.next_u64(), x, z));
                    }
                }
                all.sort();
                cands.extend(all.into_iter().map(|(_, _, x, z)| (x, z, t)));
            }
        }
        let mut done = false;
        for pass in 0..2 {
            if pass == 1 {
                // The room's straight sides had no place (a round room, or one whose walls
                // stairs take): against whatever bounds it instead.
                if done || !matches!(want, Want::Wall | Want::Corner) {
                    break;
                }
                cands = contour(
                    &bounds,
                    want == Want::Corner,
                    |auto| {
                        let t = turn_for(m, auto);
                        (t, t.size(item.size.w, item.size.d))
                    },
                    &mut r,
                );
            }
            // Clear of the beams overhead if it can be; if not, the build's beams give way to it
            // (realize leaves out a build's blocks overhead inside what is anchored in it).
            let tries = cands.iter().take(MAX_TRIES);
            for (strict, &(x, z, t)) in tries
                .clone()
                .map(|c| (true, c))
                .chain(tries.map(|c| (false, c)))
            {
                if done {
                    break;
                }
                let (w, d) = t.size(item.size.w, item.size.d);
                let top = item.y0 + item.size.h;
                let under_beam = strict
                    && space.overhead.iter().any(|&(ox, oy, oz)| {
                        oy < top && ox >= x && ox < x + w && oz >= z && oz < z + d
                    });
                if under_beam
                    || !grid.fits(x, z, w, d)
                    || keep
                        .iter()
                        .any(|&(kx, kz)| kx >= x && kx < x + w && kz >= z && kz < z + d)
                {
                    continue;
                }
                grid.mark(x, z, w, d, true);
                if !grid.keeps_connected(&keep) {
                    grid.mark(x, z, w, d, false);
                    continue;
                }
                placed_at[i] = Some(kids.len());
                kids.push(Kid {
                    dx: x,
                    dy: 0,
                    dz: z,
                    item: item.clone().turned(t),
                });
                done = true;
                break;
            }
        }
        if !done {
            misfits.push(item);
        }
    }
    (kids, misfits)
}

/// Places against whatever bounds a room (`bounds`: taken before anything was placed), for
/// things `at="wall"`/`"corner"` when the room's straight sides have no place: a footprint
/// whose back is blocked all along (the turn from `turn(auto)`: the way it would face against
/// that side), for a corner with one end blocked too; corners first, in a seeded order.
fn contour(
    bounds: &Grid,
    corner: bool,
    mut turn: impl FnMut(Turn) -> (Turn, (i32, i32)),
    r: &mut crate::rng::Rng,
) -> Vec<(i32, i32, Turn)> {
    let blocked = |x: i32, z: i32| !bounds.free(x, z);
    let mut all: Vec<(u8, u64, i32, i32, Turn)> = Vec::new();
    for auto in [Turn::NONE, Turn::CW, Turn::CCW, Turn::HALF] {
        let (t, (w, d)) = turn(auto);
        for z in 0..=bounds.d - d {
            for x in 0..=bounds.w - w {
                if !bounds.fits(x, z, w, d) {
                    continue;
                }
                // The side behind it (its front faces into the room) and its two ends.
                let row = |zz: i32| (x..x + w).all(|xx| blocked(xx, zz));
                let col = |xx: i32| (z..z + d).all(|zz| blocked(xx, zz));
                let (back, ends) = match t.n() {
                    0 => (row(z + d), [col(x - 1), col(x + w)]),
                    2 => (row(z - 1), [col(x - 1), col(x + w)]),
                    1 => (col(x - 1), [row(z - 1), row(z + d)]),
                    _ => (col(x + w), [row(z - 1), row(z + d)]),
                };
                if !back {
                    continue;
                }
                let in_corner = ends.iter().any(|&e| e);
                if corner && !in_corner {
                    continue;
                }
                all.push((u8::from(!in_corner), r.next_u64(), x, z, t));
            }
        }
    }
    all.sort();
    all.into_iter().map(|(_, _, x, z, t)| (x, z, t)).collect()
}

/// The front of something turned by `t`, as a unit step (x, z).
fn front(t: Turn) -> (i32, i32) {
    match t.n() {
        0 => (0, -1),
        1 => (1, 0),
        2 => (0, 1),
        _ => (-1, 0),
    }
}

/// An anchored space with everything the layout does around [`place`]: children at marks,
/// `facing` spots (`center`, `door`, marks), and an error for each thing that doesn't fit.
/// `owner` (a build whose footprint the space is) lets the children stand inside it.
pub(super) fn arrange<'t>(
    m: &mut Measurer<'_>,
    parent: &'t Instance,
    space: &Space,
    items: Vec<Item<'t>>,
    what: &str,
) -> (Vec<Kid<'t>>, usize) {
    let (items, at) = marks::split(m, parent, items, &spots::ROOM, None);
    let (mut kids, misfits) = place(m, parent, space, items);
    let missing = misfits.len();
    report_misfits(m, parent, space, &misfits, what);
    marks::place(
        m,
        parent,
        &mut kids,
        at,
        &spots::ROOM,
        Some((space.w, space.d)),
    );
    let mut points = vec![Point {
        name: "center".into(),
        x2: space.w,
        z2: space.d,
    }];
    if let Some(&((x, z), _)) = space.doors.first() {
        points.push(Point::cell("door", x, z));
    }
    let points = spots::points(m, &kids, points);
    spots::face(m, parent, &mut kids, &spots::ROOM, &points, None);
    (kids, missing)
}

/// One error per thing that doesn't fit, saying what room is left.
pub(super) fn report_misfits(
    m: &mut Measurer<'_>,
    parent: &Instance,
    space: &Space,
    misfits: &[Item<'_>],
    what: &str,
) {
    if misfits.is_empty() {
        return;
    }
    let need: i32 = misfits.iter().map(|i| i.size.w * i.size.d).sum();
    let names: Vec<String> = misfits
        .iter()
        .take(5)
        .map(|i| format!("`<{}>` ({} x {})", i.inst.tag, i.size.w, i.size.d))
        .collect();
    m.diags.push(
        Diagnostic::error(
            parent.span,
            format!(
                "{} thing(s) don't fit in this {what} ({} x {} blocks of floor): about {need} more blocks of floor are missing",
                misfits.len(),
                space.w,
                space.d
            ),
        )
        .note(format!("not placed: {}", names.join(", ")))
        .note(format!("give the {what} more room (a larger `size` or `weight`), or move something elsewhere")),
    );
}

/// Whether an instance is a vanilla entity (or a component wrapping one).
pub(super) fn is_entity(inst: &Instance) -> bool {
    use crate::expand::Kind;
    use crate::syntax::ast::Registry;
    match &inst.kind {
        Kind::Vanilla { registry, .. } => *registry == Registry::Entity,
        Kind::Component { .. } => inst.children.len() == 1 && is_entity(&inst.children[0]),
        _ => false,
    }
}
