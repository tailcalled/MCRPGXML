//! Buildings: the `stack` of a `<building>`'s floors, the `split` of each floor into its
//! rooms, the stairs between floors, and the `anchor` layout of each room's furniture
//! (docs/STRUCTURES.md).
//!
//! A `<building>` is measured whole, because its parts depend on each other: the footprint
//! (its `size`, or one that fits its rooms) is the same on every floor; each floor is split
//! into its rooms by `weight` (alternating cuts across the longer side, interior walls one
//! block thick, a door in every cut so all rooms connect); rooms that ask for `door="street"`
//! (or `"yard"`) get an outside door on the front (or back) wall, and the ground floor always
//! has one; a flight of stairs along the walls of one room (turning at its corners, a spiral
//! in a round tower), or a ladder, leads up to every floor; then each room's furniture is
//! anchored ([`super::anchor`]) around what must stay free (door insides, stair ends).
//! Without a `size`, a building that can't fit its rooms grows (at most [`MAX_GROW`] times).
//!
//! The result is a [`Plan`] (drawn at realize by `structure::shell`) as the building's first
//! leaf, `Thing::Shell`, and the floors and rooms as containers holding the furniture.
//! Everything is written facing forward: the entrance is on the front (-z) wall.
//!
//! **Ground contact**: [`settle`] runs after placement, and puts each building's floor at the
//! level that disturbs the ground least (the upper quartile of the ground under it: some
//! foundation shows on the low side rather than cutting into the high side).

use std::collections::BTreeSet;
use std::rc::Rc;

use super::anchor::{self, Space};
use super::ground::Ground;
use super::{Item, Kid, Measurer, Placed, Size3, Thing};
use crate::expand::value::Value;
use crate::expand::{Instance, Kind, Path};
use crate::rng::Rng;
use crate::structure::Dir;
use crate::structure::brush::RoofShape;
use crate::structure::plan::{Door, FloorPlan, Foundation, Plan, Rect, Shape, Stair, StairKind};
use crate::syntax::diag::Diagnostic;
use crate::world::{BlockPos, Turn};

/// Cells in front of the front eaves, for steps down to the ground.
pub const APRON: i32 = 2;
/// The smallest room side (inside its walls).
pub const MIN_ROOM: i32 = 2;
/// How often a building without a `size` grows to fit its rooms.
pub const MAX_GROW: usize = 5;
/// Default floor-to-floor height.
pub const STORY: i32 = 4;

/// A room as written: its wrappers (components around the `<room>`), weight, door wish, and
/// its furniture measured.
struct RoomSrc<'t> {
    chain: Vec<&'t Instance>,
    room: Option<&'t Instance>,
    weight: i32,
    door: Option<String>,
    items: Vec<Item<'t>>,
}

struct FloorSrc<'t> {
    chain: Vec<&'t Instance>,
    floor: Option<&'t Instance>,
    rooms: Vec<RoomSrc<'t>>,
    open_sides: bool,
    gallery: bool,
}

/// The building's settings, from its attributes.
#[derive(Clone)]
struct Spec {
    size: Option<(i32, i32)>,
    roof: RoofShape,
    shape: Shape,
    story: i32,
    stairs: String,
    foundation: Foundation,
    lift: i32,
    chimney: bool,
    lean_to: bool,
    sign: Option<String>,
    overhang: i32,
}

fn attr_bool(m: &Measurer<'_>, inst: &Instance, name: &str) -> Option<bool> {
    match m.attrs.value(inst, name)? {
        Value::Bool(b) => Some(b),
        _ => None,
    }
}

/// The instances of kind `target` (`floor`, `room`) among `inst`'s children, looking through
/// components, contents groups and the initial case of reactive `{% if %}`s: each with the
/// wrappers around it (outermost first).
fn collect<'t>(
    m: &Measurer<'_>,
    inst: &'t Instance,
    target: &str,
    chain: &[&'t Instance],
    out: &mut Vec<(Vec<&'t Instance>, &'t Instance)>,
    other: &mut Vec<&'t Instance>,
) {
    for c in m.initial().children(inst) {
        match &c.kind {
            Kind::Native(n) if n == target => out.push((chain.to_vec(), c)),
            Kind::Native(n) if n == "group" => collect(m, c, target, chain, out, other),
            Kind::Component { build: false, .. } => {
                let mut ch = chain.to_vec();
                ch.push(c);
                collect(m, c, target, &ch, out, other);
            }
            Kind::Text(_) | Kind::Case { .. } => {}
            Kind::Native(n) if super::NON_SPATIAL.contains(&n.as_str()) => {}
            _ => other.push(c),
        }
    }
}

/// Measures a `<building>`.
pub(super) fn measure<'t>(m: &mut Measurer<'_>, inst: &'t Instance) -> Item<'t> {
    let text = |m: &Measurer<'_>, n: &str| m.attrs.text(inst, n);
    let spec = Spec {
        size: m.attrs.size(inst),
        roof: text(m, "roof")
            .and_then(|r| RoofShape::parse(&r))
            .unwrap_or(RoofShape::Gable),
        shape: match text(m, "shape").as_deref() {
            Some("round") => Shape::Round,
            _ => Shape::Rect,
        },
        story: m.attrs.int(inst, "story").unwrap_or(STORY).clamp(3, 8),
        stairs: text(m, "stairs").unwrap_or_else(|| "auto".into()),
        foundation: match text(m, "foundation").as_deref() {
            Some("plinth") => Foundation::Plinth,
            Some("stilts") => Foundation::Stilts,
            _ => Foundation::Auto,
        },
        lift: m.attrs.int(inst, "lift").unwrap_or(0).clamp(0, 16),
        chimney: attr_bool(m, inst, "chimney").unwrap_or(false),
        lean_to: attr_bool(m, inst, "lean_to").unwrap_or(false),
        sign: text(m, "sign"),
        overhang: m.attrs.int(inst, "overhang").unwrap_or(1).clamp(0, 2),
    };
    // Floors and rooms.
    let mut found = Vec::new();
    let mut other = Vec::new();
    collect(m, inst, "floor", &[], &mut found, &mut other);
    for o in other {
        m.warn_once(
            Diagnostic::warning(
                o.span,
                format!(
                    "`<{}>` isn't a floor: a building holds only `<floor>`s, so it is left out",
                    o.tag
                ),
            )
            .note("put things in a `<room>` of a `<floor>`"),
        );
    }
    let mut floors: Vec<FloorSrc<'t>> = Vec::new();
    for (chain, f) in found {
        let mut rooms_found = Vec::new();
        let mut other = Vec::new();
        collect(m, f, "room", &[], &mut rooms_found, &mut other);
        for o in other {
            m.warn_once(
                Diagnostic::warning(
                    o.span,
                    format!(
                        "`<{}>` isn't a room: a floor holds only `<room>`s, so it is left out",
                        o.tag
                    ),
                )
                .note("put it inside one of the floor's rooms"),
            );
        }
        let rooms = rooms_found
            .into_iter()
            .map(|(chain, r)| {
                let weight = m
                    .attrs
                    .int(r, "weight")
                    .or_else(|| chain.iter().rev().find_map(|c| m.attrs.int(c, "weight")))
                    .unwrap_or(1)
                    .clamp(1, 100);
                let door = m.attrs.text(r, "door");
                let items = m.children_items(r);
                RoomSrc {
                    chain,
                    room: Some(r),
                    weight,
                    door,
                    items,
                }
            })
            .collect();
        floors.push(FloorSrc {
            chain,
            floor: Some(f),
            rooms,
            open_sides: attr_bool(m, f, "open_sides").unwrap_or(false),
            gallery: attr_bool(m, f, "gallery").unwrap_or(false),
        });
    }
    if floors.is_empty() {
        floors.push(FloorSrc {
            chain: Vec::new(),
            floor: None,
            rooms: Vec::new(),
            open_sides: false,
            gallery: false,
        });
    }
    for f in &mut floors {
        if f.rooms.is_empty() {
            f.rooms.push(RoomSrc {
                chain: Vec::new(),
                room: None,
                weight: 1,
                door: None,
                items: Vec::new(),
            });
        }
    }

    let radius = m.attrs.int(inst, "radius").filter(|r| *r > 0);
    let (mut bw, mut bd) = match (spec.size, radius) {
        (_, Some(r)) => (2 * r.clamp(2, 24) + 1, 2 * r.clamp(2, 24) + 1),
        (Some((w, d)), None) => (w.max(5), d.max(5)),
        (None, None) => auto_size(&spec, &floors),
    };
    if spec.shape == Shape::Round {
        let s = bw.max(bd) | 1;
        (bw, bd) = (s, s);
    }
    let rng = m.rng.fork_path(inst.path.segments()).fork("building");
    let mut attempt = 0;
    loop {
        let diags = m.diags.len();
        match lay_out(m, inst, &spec, &floors, bw, bd, &rng) {
            Ok(item) => return item,
            Err(e) => {
                let (item, why) = *e;
                if spec.size.is_some() || radius.is_some() || attempt >= MAX_GROW {
                    if let Some(why) = why {
                        m.diags.push(why);
                    }
                    return item;
                }
                m.diags.truncate(diags);
                attempt += 1;
                // Grow along the shorter side first, keeping it square-ish.
                if spec.shape == Shape::Round {
                    bw += 2;
                    bd += 2;
                } else if bw <= bd {
                    bw += 2;
                } else {
                    bd += 2;
                }
            }
        }
    }
}

/// A footprint that fits the rooms' furniture with room to walk.
fn auto_size(spec: &Spec, floors: &[FloorSrc<'_>]) -> (i32, i32) {
    let area = floors
        .iter()
        .map(|f| {
            f.rooms
                .iter()
                .map(|r| {
                    let need: i32 = r
                        .items
                        .iter()
                        .map(|i| (i.size.w + 1) * (i.size.d + 1))
                        .sum();
                    (need * 3 / 2 + 4).max(9) + 3
                })
                .sum::<i32>()
        })
        .max()
        .unwrap_or(9);
    let mut w = (f64::from(area) * 1.3).sqrt().ceil() as i32;
    let mut d = (area + w - 1) / w;
    if floors.len() > 1 {
        // Room for a flight of stairs along a wall.
        w = w.max(spec.story + 1);
        d = d.max(4);
    }
    w = w.max(4);
    d = d.max(3);
    (w + 2, d + 2)
}

type Attempt<'t> = Result<Item<'t>, Box<(Item<'t>, Option<Diagnostic>)>>;

/// One attempt at laying the building out with a body `bw` x `bd` (walls included).
#[allow(clippy::too_many_arguments)]
fn lay_out<'t>(
    m: &mut Measurer<'_>,
    inst: &'t Instance,
    spec: &Spec,
    floors: &[FloorSrc<'t>],
    bw: i32,
    bd: i32,
    rng: &Rng,
) -> Attempt<'t> {
    let gallery = floors.iter().any(|f| f.gallery);
    let ring = spec.overhang.max(i32::from(gallery)).max(1);
    let front = ring + APRON;
    // A lean-to takes three more blocks on one side (east or west, by the building's path).
    let lean_to = (spec.lean_to && spec.shape == Shape::Rect).then(|| {
        if rng.fork("lean_to").chance(0.5) {
            Dir::East
        } else {
            Dir::West
        }
    });
    let (extra_w, extra_e) = match lean_to {
        Some(Dir::West) => (3, 0),
        Some(_) => (0, 3),
        None => (0, 0),
    };
    let size = (bw + 2 * ring + extra_w + extra_e, bd + front + ring + 1);
    let body = Rect::new(
        ring + extra_w,
        front,
        ring + extra_w + bw - 1,
        front + bd - 1,
    );
    let mut plan = Plan {
        size,
        body,
        shape: spec.shape,
        story: spec.story,
        floors: Vec::new(),
        stairs: Vec::new(),
        roof: spec.roof,
        overhang: spec.overhang,
        foundation: spec.foundation,
        lift: spec.lift,
        chimney: spec.chimney,
        lean_to,
        sign: spec.sign.clone(),
        key: rng.key(),
    };
    let inner = Rect::new(body.x0 + 1, body.z0 + 1, body.x1 - 1, body.z1 - 1);
    let mut problem: Option<Diagnostic> = None;
    // Split every floor.
    for (i, f) in floors.iter().enumerate() {
        let reqs: Vec<(i32, i32)> = f
            .rooms
            .iter()
            .map(|r| {
                let pref = match r.door.as_deref() {
                    Some("street" | "front") => -1,
                    Some("yard" | "back") => 1,
                    _ => 0,
                };
                (r.weight, pref)
            })
            .collect();
        let mut r = rng.fork(&format!("split{i}"));
        let Some((rects, walls)) = split(inner, &reqs, &mut r) else {
            problem = Some(
                Diagnostic::error(
                    f.floor.map_or(inst.span, |fl| fl.span),
                    format!(
                        "this floor's {} rooms don't fit in the building ({} x {} blocks inside the walls): each needs at least {MIN_ROOM} x {MIN_ROOM}",
                        f.rooms.len(),
                        inner.w(),
                        inner.d()
                    ),
                )
                .note("give the building a larger `size`, or fewer rooms on this floor"),
            );
            break;
        };
        let mut fp = FloorPlan {
            rooms: rects,
            walls: walls.iter().flat_map(|w| w.cells.iter().copied()).collect(),
            doors: Vec::new(),
            open_sides: f.open_sides,
            gallery: f.gallery,
        };
        // A door through every cut, where it has a room on both sides.
        for w in &walls {
            let mid = w.cells.len() as i32 / 2;
            let mut cands: Vec<(i64, (i32, i32))> = w
                .cells
                .iter()
                .enumerate()
                .filter(|&(_, &(x, z))| {
                    let (dx, dz) = w.across.step();
                    room_at(&plan, &fp, x + dx, z + dz).is_some()
                        && room_at(&plan, &fp, x - dx, z - dz).is_some()
                })
                .map(|(k, &c)| {
                    (
                        (k as i32 - mid).abs() as i64 * 1000 + r.below(900) as i64,
                        c,
                    )
                })
                .collect();
            cands.sort();
            match cands.first() {
                Some(&(_, (x, z))) => fp.doors.push(Door {
                    x,
                    z,
                    dir: w.across,
                    exterior: false,
                }),
                None => {
                    problem = Some(Diagnostic::error(
                        f.floor.map_or(inst.span, |fl| fl.span),
                        "two rooms of this floor can't be joined by a door: the building is too small for its rooms",
                    ));
                }
            }
        }
        // Outside doors: rooms that ask, and always one on the ground floor.
        let mut want: Vec<(usize, Dir)> = Vec::new();
        for (k, rm) in f.rooms.iter().enumerate() {
            let side = match rm.door.as_deref() {
                Some("street" | "front") => Some(Dir::North),
                Some("yard" | "back") => Some(Dir::South),
                Some("side" | "left") => Some(Dir::West),
                Some("right") => Some(Dir::East),
                Some(other) => {
                    if let Some(room) = rm.room {
                        m.warn_once(
                            Diagnostic::warning(
                                room.span,
                                format!("`door=\"{other}\"`: a room's outside door is `street` (front), `yard` (back), `left` or `right`"),
                            )
                            .note("it gets no outside door"),
                        );
                    }
                    None
                }
                None => None,
            };
            if let Some(side) = side
                && (i == 0 || f.gallery)
            {
                want.push((k, side));
            }
        }
        if (i == 0 && !want.iter().any(|(_, d)| *d == Dir::North)) || (f.gallery && want.is_empty())
        {
            // The front room with the most floor gets the entrance.
            let best = fp
                .rooms
                .iter()
                .enumerate()
                .filter(|(_, rc)| {
                    outer_door_cell(&plan, rc, Dir::North, &mut rng.fork("probe")).is_some()
                })
                .max_by_key(|(k, rc)| (rc.w() * rc.d(), -(*k as i32)))
                .map(|(k, _)| k);
            if let Some(k) = best {
                want.insert(0, (k, Dir::North));
            }
        }
        for (k, side) in want {
            let mut dr = rng.fork(&format!("door{i}.{k}"));
            match outer_door_cell(&plan, &fp.rooms[k], side, &mut dr) {
                Some((x, z)) => fp.doors.push(Door {
                    x,
                    z,
                    dir: side,
                    exterior: true,
                }),
                None => {
                    if let Some(room) = f.rooms[k].room {
                        m.warn_once(Diagnostic::warning(
                            room.span,
                            format!("this room doesn't touch the building's {} wall, so it gets no outside door there", side.name()),
                        ));
                    }
                }
            }
        }
        plan.floors.push(fp);
    }
    if plan.floors.len() < floors.len() {
        return Err(Box::new((shell_only(inst, plan), problem)));
    }
    if let Some(p) = problem {
        return Err(Box::new((shell_only(inst, plan), Some(p))));
    }
    // Stairs, one floor to the next.
    let mut reserved: Vec<BTreeSet<(i32, i32)>> = vec![BTreeSet::new(); plan.floors.len()];
    let mut keeps: Vec<BTreeSet<(i32, i32)>> = vec![BTreeSet::new(); plan.floors.len()];
    for (i, fp) in plan.floors.iter().enumerate() {
        for d in &fp.doors {
            let (dx, dz) = d.dir.step();
            for s in [1, -1] {
                let (x, z) = (d.x + s * dx, d.z + s * dz);
                if plan.is_inside(x, z) {
                    keeps[i].insert((x, z));
                }
            }
        }
    }
    for i in 0..plan.floors.len().saturating_sub(1) {
        let mut r = rng.fork(&format!("stairs{i}"));
        match stairs(&plan, i, &spec.stairs, &reserved, &keeps, &mut r) {
            Some(st) => {
                reserved[i].insert(st.approach);
                keeps[i].insert(st.approach);
                for &c in &st.steps {
                    reserved[i].insert(c);
                    reserved[i + 1].insert(c);
                }
                reserved[i + 1].insert(st.landing);
                keeps[i + 1].insert(st.landing);
                plan.stairs.push(st);
            }
            None => {
                let span = floors[i + 1].floor.map_or(inst.span, |f| f.span);
                return Err(Box::new((
                    shell_only(inst, plan),
                    Some(
                        Diagnostic::error(
                            span,
                            format!("there is no room for stairs up to this floor (floor {} of the building)", i + 2),
                        )
                        .note("stairs need a room on both floors with a free run along a wall; give the building a larger `size`, or `stairs=\"ladder\"`"),
                    ),
                )));
            }
        }
    }
    // Furniture in every room.
    let s = plan.story;
    let mut floor_items: Vec<Kid<'t>> = Vec::new();
    let mut missing = 0;
    for (i, (f, fp)) in floors.iter().zip(&plan.floors).enumerate() {
        let mut room_kids: Vec<Kid<'t>> = Vec::new();
        for (rs, rect) in f.rooms.iter().zip(&fp.rooms) {
            let mut space = Space::new(rect.w(), rect.d());
            for (x, z) in rect.cells() {
                let (lx, lz) = (x - rect.x0, z - rect.z0);
                if !plan.is_inside(x, z)
                    || (reserved[i].contains(&(x, z)) && !keeps[i].contains(&(x, z)))
                {
                    space.blocked.push((lx, lz));
                }
                if keeps[i].contains(&(x, z)) {
                    space.keep.push((lx, lz));
                }
            }
            for d in &fp.doors {
                let (dx, dz) = d.dir.step();
                for sgn in [1, -1] {
                    let (ix, iz) = (d.x + sgn * dx, d.z + sgn * dz);
                    if rect.contains(ix, iz) {
                        space
                            .doors
                            .push(((d.x - rect.x0, d.z - rect.z0), (ix - rect.x0, iz - rect.z0)));
                    }
                }
            }
            let Some(room) = rs.room else {
                continue;
            };
            let items = rs.items.clone();
            let (kids, miss) = m.two_pass(room, items, |m, items| {
                anchor::arrange(m, room, &space, items, "room")
            });
            missing += miss;
            let mut item = Item::container(room, Thing::Container, kids);
            item.size = Size3 {
                w: rect.w(),
                h: s - 1,
                d: rect.d(),
            };
            item.y0 = 0;
            let item = wrap(&rs.chain, item);
            room_kids.push(Kid {
                dx: rect.x0,
                dy: 0,
                dz: rect.z0,
                item,
            });
        }
        let Some(floor) = f.floor else {
            continue;
        };
        let mut item = Item::container(floor, Thing::Container, room_kids);
        item.size = Size3 {
            w: size.0,
            h: s,
            d: size.1,
        };
        item.y0 = 0;
        let mut item = wrap(&f.chain, item);
        item.at_owner = Some(inst.path.child("shell"));
        floor_items.push(Kid {
            dx: 0,
            dy: i as i32 * s,
            dz: 0,
            item,
        });
    }
    let item = assemble(inst, plan, floor_items);
    if missing > 0 {
        // The rooms reported what doesn't fit; a building without a `size` grows instead.
        return Err(Box::new((item, None)));
    }
    Ok(item)
}

/// Wraps `item` in the component instances around it (innermost last in `chain`).
fn wrap<'t>(chain: &[&'t Instance], item: Item<'t>) -> Item<'t> {
    chain.iter().rev().fold(item, |inner, &c| {
        let size = inner.size;
        let y0 = inner.y0;
        let mut w = Item::container(
            c,
            Thing::Container,
            vec![Kid {
                dx: 0,
                dy: 0,
                dz: 0,
                item: inner,
            }],
        );
        w.size = size;
        w.y0 = y0;
        w
    })
}

/// The building item: its shell first, then its floors.
fn assemble<'t>(inst: &'t Instance, plan: Plan, floors: Vec<Kid<'t>>) -> Item<'t> {
    let n = plan.floors.len().max(1) as i32;
    let roof_h = match plan.roof {
        RoofShape::None => 0,
        RoofShape::Flat => 2,
        _ => plan.body.w().min(plan.body.d()) / 2 + 3,
    };
    let h = n * plan.story + roof_h + 1;
    let (w, d) = plan.size;
    let shell = Item {
        inst,
        path: inst.path.child("shell"),
        thing: Thing::Shell(Rc::new(plan)),
        size: Size3 { w, h, d },
        y0: -1,
        kids: Vec::new(),
        road_z: None,
        road: Vec::new(),
        stand_in: false,
        turn: Turn::NONE,
        loose: false,
        at_owner: None,
    };
    let mut kids = vec![Kid {
        dx: 0,
        dy: 0,
        dz: 0,
        item: shell,
    }];
    kids.extend(floors);
    let mut item = Item::container(inst, Thing::Container, kids);
    item.size = Size3 { w, h, d };
    item.y0 = -1;
    item
}

/// A building that couldn't be laid out: just its shell (so the error has something to show).
fn shell_only<'t>(inst: &'t Instance, plan: Plan) -> Item<'t> {
    assemble(inst, plan, Vec::new())
}

/// The room (index) of a floor cell, if it is a room's floor (not a wall).
fn room_at(plan: &Plan, fp: &FloorPlan, x: i32, z: i32) -> Option<usize> {
    if !plan.is_inside(x, z) {
        return None;
    }
    fp.rooms.iter().position(|r| r.contains(x, z))
}

/// A cell of the outer wall on `side` of the room, for an outside door: near the room's
/// middle, with the room's floor just inside it.
fn outer_door_cell(plan: &Plan, room: &Rect, side: Dir, r: &mut Rng) -> Option<(i32, i32)> {
    let (dx, dz) = side.step();
    let mut cands: Vec<(i64, (i32, i32))> = Vec::new();
    for (x, z) in room.cells() {
        if !plan.is_inside(x, z) {
            continue;
        }
        let (wx, wz) = (x + dx, z + dz);
        if !plan.is_outer_wall(wx, wz) {
            continue;
        }
        // Not at a corner of the outline: both neighbours along the wall are wall too.
        let (ax, az) = side.cw().step();
        if !plan.is_outer_wall(wx + ax, wz + az) || !plan.is_outer_wall(wx - ax, wz - az) {
            continue;
        }
        let (mx2, mz2) = (room.x0 + room.x1, room.z0 + room.z1);
        let off = if dx == 0 {
            (2 * x - mx2).abs()
        } else {
            (2 * z - mz2).abs()
        };
        cands.push((i64::from(off) * 1000 + r.below(1500) as i64, (wx, wz)));
    }
    cands.sort();
    cands.first().map(|&(_, c)| c)
}

/// An interior wall made by one cut: its cells and the direction across it.
struct Cut {
    cells: Vec<(i32, i32)>,
    across: Dir,
}

/// Splits `r` among rooms `(weight, preference)` (preference -1: front, 1: back): cuts
/// across the longer side, sizes by weight (with a block of jitter), rooms that want the
/// street towards the front. `None` if a room would be smaller than [`MIN_ROOM`].
fn split(r: Rect, reqs: &[(i32, i32)], rng: &mut Rng) -> Option<(Vec<Rect>, Vec<Cut>)> {
    let mut rects = vec![None; reqs.len()];
    let mut cuts = Vec::new();
    let idx: Vec<usize> = (0..reqs.len()).collect();
    split_rec(r, &idx, reqs, rng, &mut rects, &mut cuts, 0)?;
    Some((
        rects
            .into_iter()
            .map(|r| r.expect("every room placed"))
            .collect(),
        cuts,
    ))
}

fn split_rec(
    r: Rect,
    idx: &[usize],
    reqs: &[(i32, i32)],
    rng: &mut Rng,
    rects: &mut [Option<Rect>],
    cuts: &mut Vec<Cut>,
    depth: usize,
) -> Option<()> {
    if r.w() < MIN_ROOM || r.d() < MIN_ROOM || depth > 16 {
        return None;
    }
    if idx.len() == 1 {
        rects[idx[0]] = Some(r);
        return Some(());
    }
    // Cut across the longer side; a cut across z separates front from back.
    let cut_x = r.w() >= r.d();
    let mut order = idx.to_vec();
    if !cut_x {
        order.sort_by_key(|&i| reqs[i].1);
    } else {
        // Across x: rooms keep their order, but street rooms both touch the front anyway.
    }
    let total: i32 = order.iter().map(|&i| reqs[i].0).sum();
    let mut best = (i32::MAX, 1);
    let mut acc = 0;
    for k in 1..order.len() {
        acc += reqs[order[k - 1]].0;
        let diff = (2 * acc - total).abs();
        if diff < best.0 {
            best = (diff, k);
        }
    }
    let k = best.1;
    let left: i32 = order[..k].iter().map(|&i| reqs[i].0).sum();
    let len = if cut_x { r.w() } else { r.d() };
    let avail = len - 1;
    let lo = MIN_ROOM;
    let hi = avail - MIN_ROOM;
    if hi < lo {
        // Too narrow to cut this way: try the other way.
        let alt = if cut_x { r.d() } else { r.w() };
        if alt - 1 - MIN_ROOM < MIN_ROOM {
            return None;
        }
        return split_rec_axis(
            r, &order, k, left, total, !cut_x, reqs, rng, rects, cuts, depth,
        );
    }
    split_rec_axis(
        r, &order, k, left, total, cut_x, reqs, rng, rects, cuts, depth,
    )
}

#[allow(clippy::too_many_arguments)]
fn split_rec_axis(
    r: Rect,
    order: &[usize],
    k: usize,
    left: i32,
    total: i32,
    cut_x: bool,
    reqs: &[(i32, i32)],
    rng: &mut Rng,
    rects: &mut [Option<Rect>],
    cuts: &mut Vec<Cut>,
    depth: usize,
) -> Option<()> {
    let len = if cut_x { r.w() } else { r.d() };
    let avail = len - 1;
    let (lo, hi) = (MIN_ROOM, avail - MIN_ROOM);
    if hi < lo {
        return None;
    }
    let mut a = ((f64::from(avail) * f64::from(left)) / f64::from(total.max(1))).round() as i32;
    a += rng.range_i32(-1, 1);
    let a = a.clamp(lo, hi);
    let (ra, rb, cut) = if cut_x {
        let x = r.x0 + a;
        (
            Rect::new(r.x0, r.z0, x - 1, r.z1),
            Rect::new(x + 1, r.z0, r.x1, r.z1),
            Cut {
                cells: (r.z0..=r.z1).map(|z| (x, z)).collect(),
                across: Dir::East,
            },
        )
    } else {
        let z = r.z0 + a;
        (
            Rect::new(r.x0, r.z0, r.x1, z - 1),
            Rect::new(r.x0, z + 1, r.x1, r.z1),
            Cut {
                cells: (r.x0..=r.x1).map(|x| (x, z)).collect(),
                across: Dir::South,
            },
        )
    };
    cuts.push(cut);
    split_rec(ra, &order[..k], reqs, rng, rects, cuts, depth + 1)?;
    split_rec(rb, &order[k..], reqs, rng, rects, cuts, depth + 1)
}

/// The cells of a room along its walls, in order around it (a loop, each next to the one
/// before), for stairs that follow the walls.
fn wall_ring(plan: &Plan, room: &Rect) -> Vec<(i32, i32)> {
    let cells: BTreeSet<(i32, i32)> = room
        .cells()
        .filter(|&(x, z)| plan.is_inside(x, z))
        .collect();
    let inside = |x: i32, z: i32| cells.contains(&(x, z));
    let mut edge: Vec<(i32, i32)> = cells
        .iter()
        .copied()
        .filter(|&(x, z)| {
            Dir::ALL.iter().any(|d| {
                let (dx, dz) = d.step();
                !inside(x + dx, z + dz)
            })
        })
        .collect();
    let (cx2, cz2) = (room.x0 + room.x1, room.z0 + room.z1);
    edge.sort_by(|&(ax, az), &(bx, bz)| {
        let ang = |x: i32, z: i32| f64::from(2 * z - cz2).atan2(f64::from(2 * x - cx2));
        ang(ax, az)
            .partial_cmp(&ang(bx, bz))
            .unwrap_or(std::cmp::Ordering::Equal)
            .then((ax, az).cmp(&(bx, bz)))
    });
    // Join diagonal steps through a cell of the room.
    let mut out: Vec<(i32, i32)> = Vec::new();
    for i in 0..edge.len() {
        let a = edge[i];
        let b = edge[(i + 1) % edge.len()];
        out.push(a);
        if (a.0 - b.0).abs() == 1 && (a.1 - b.1).abs() == 1 {
            if inside(b.0, a.1) && !edge.contains(&(b.0, a.1)) {
                out.push((b.0, a.1));
            } else if inside(a.0, b.1) && !edge.contains(&(a.0, b.1)) {
                out.push((a.0, b.1));
            }
        }
    }
    out
}

/// The way up from floor `i`: a flight along a room's walls (or a ladder), on cells free on
/// both floors.
fn stairs(
    plan: &Plan,
    i: usize,
    kind: &str,
    reserved: &[BTreeSet<(i32, i32)>],
    keeps: &[BTreeSet<(i32, i32)>],
    r: &mut Rng,
) -> Option<Stair> {
    let s = plan.story as usize;
    let (lower, upper) = (&plan.floors[i], &plan.floors[i + 1]);
    let free_low = |c: (i32, i32)| !reserved[i].contains(&c);
    let free_up = |c: (i32, i32)| !reserved[i + 1].contains(&c);
    let ladder_only = kind == "ladder";
    let mut best: Option<(i64, Stair)> = None;
    if !ladder_only {
        for (ri, room) in lower.rooms.iter().enumerate() {
            let ring = wall_ring(plan, room);
            let n = ring.len();
            if n < s + 2 {
                continue;
            }
            for start in 0..n {
                for dir in [1i64, -1] {
                    let at = |k: usize| {
                        ring[((start as i64 + dir * k as i64).rem_euclid(n as i64)) as usize]
                    };
                    let path: Vec<(i32, i32)> = (0..s + 2).map(at).collect();
                    let distinct: BTreeSet<_> = path.iter().collect();
                    if distinct.len() != path.len()
                        || path
                            .windows(2)
                            .any(|w| (w[0].0 - w[1].0).abs() + (w[0].1 - w[1].1).abs() != 1)
                    {
                        continue;
                    }
                    let (approach, steps, landing) = (path[0], &path[1..=s], path[s + 1]);
                    let low_ok = path[..=s]
                        .iter()
                        .all(|&c| room_at(plan, lower, c.0, c.1) == Some(ri) && free_low(c))
                        && steps.iter().all(|c| !keeps[i].contains(c));
                    let up_room = room_at(plan, upper, landing.0, landing.1);
                    let up_ok = up_room.is_some()
                        && path[1..]
                            .iter()
                            .all(|&c| room_at(plan, upper, c.0, c.1) == up_room && free_up(c))
                        && steps.iter().all(|c| !keeps[i + 1].contains(c));
                    if !low_ok || !up_ok {
                        continue;
                    }
                    // Prefer flights against the outer walls, towards the back, away from doors.
                    let outer = steps
                        .iter()
                        .filter(|&&(x, z)| {
                            Dir::ALL.iter().any(|d| {
                                let (dx, dz) = d.step();
                                plan.is_outer_wall(x + dx, z + dz)
                            })
                        })
                        .count() as i64;
                    let back: i64 = steps.iter().map(|c| i64::from(c.1)).sum();
                    let score = -outer * 100 - back * 3 + r.below(40) as i64;
                    if best.as_ref().is_none_or(|(b, _)| score < *b) {
                        best = Some((
                            score,
                            Stair {
                                from: i,
                                kind: StairKind::Flight,
                                approach,
                                steps: steps.to_vec(),
                                landing,
                                wall: Dir::North,
                            },
                        ));
                    }
                }
            }
        }
    }
    if best.is_none() {
        // A ladder on an outer wall.
        for (ri, room) in lower.rooms.iter().enumerate() {
            for c in room.cells() {
                if room_at(plan, lower, c.0, c.1) != Some(ri) || !free_low(c) || !free_up(c) {
                    continue;
                }
                let Some(up) = room_at(plan, upper, c.0, c.1) else {
                    continue;
                };
                for wall in Dir::ALL {
                    let (dx, dz) = wall.step();
                    if !plan.is_outer_wall(c.0 + dx, c.1 + dz) {
                        continue;
                    }
                    let a = (c.0 - dx, c.1 - dz);
                    if room_at(plan, lower, a.0, a.1) != Some(ri)
                        || room_at(plan, upper, a.0, a.1) != Some(up)
                        || !free_low(a)
                        || !free_up(a)
                        || keeps[i].contains(&c)
                        || keeps[i + 1].contains(&c)
                    {
                        continue;
                    }
                    let score = -i64::from(c.1) * 3 + r.below(40) as i64;
                    if best.as_ref().is_none_or(|(b, _)| score < *b) {
                        best = Some((
                            score,
                            Stair {
                                from: i,
                                kind: StairKind::Ladder,
                                approach: a,
                                steps: vec![c],
                                landing: a,
                                wall,
                            },
                        ));
                    }
                }
            }
        }
    }
    best.map(|(_, s)| s)
}

/// Puts every building's floor at the level that disturbs the ground least: the upper
/// quartile of the ground under its walls (so a little foundation shows on the low side
/// instead of digging into the high side), plus its `lift`; on `stilts`, above the highest
/// ground under it. Moves the building and everything in it.
pub(super) fn settle(p: &mut Placed<'_>, ground: &dyn Ground) {
    let shell = p.children.iter().find_map(|c| match &c.thing {
        Thing::Shell(plan) => Some((plan.clone(), c.min, c.turn)),
        _ => None,
    });
    if let Some((plan, min, turn)) = shell {
        let (w0, d0) = plan.size;
        let mut hs: Vec<i32> = plan
            .body
            .cells()
            .filter(|&(x, z)| plan.in_body(x, z))
            .map(|(x, z)| {
                let (cx, cz) = turn.cell(x, z, w0, d0);
                ground.stand_y(min.x + cx, min.z + cz)
            })
            .collect();
        hs.sort_unstable();
        if hs.is_empty() {
            return;
        }
        let q3 = hs[(hs.len() * 3) / 4];
        let level = match plan.foundation {
            Foundation::Stilts => hs[hs.len() - 1] + plan.lift.max(1),
            // One above the ground: a course of plinth shows all round, and a step at the door.
            _ => q3 + 1 + plan.lift,
        };
        let delta = level - (min.y + 1);
        if delta != 0 {
            shift(p, delta);
        }
        return;
    }
    for c in &mut p.children {
        settle(c, ground);
    }
}

fn shift(p: &mut Placed<'_>, dy: i32) {
    p.min = BlockPos::new(p.min.x, p.min.y + dy, p.min.z);
    for c in &mut p.children {
        shift(c, dy);
    }
}

/// The path of a building's shell leaf.
pub fn shell_path(building: &Path) -> Path {
    building.child("shell")
}
