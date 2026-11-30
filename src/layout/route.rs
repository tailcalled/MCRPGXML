//! The `route` layout: the map's areas along one winding road, and each area's children along
//! its stretch of it.
//!
//! **The map** places its children one after another eastwards (+x), joined by short
//! connecting roads. Each area's road is shifted north or south from the previous one by a
//! random jog (keyed by the area's path), and the connector eases between the two. The road
//! always advances east, so it can never cross itself.
//!
//! **An area** is a rectangle `length` (x, along the road) by a width (z) that fits its
//! children; the road runs along its middle. Its children are, in order:
//! - **along the road**: children with `side` (`left` is north of the road, since the route
//!   heads east; `right` south; `center` and `across` on it), and unsided children that
//!   are containers (sites, placeholders, nested areas), alternating left and right. Each
//!   starts no earlier than the one before, so source order is route order;
//!   Things `at="road_entry"` come first and things `at="road_exit"` last, at the very end
//!   of the area (both across the road, unless they say `side`);
//! - **anchored**: loose props (blocks, `build` props, entities) with `at="center"`,
//!   `"edge"` or `"corner"`, at the free spot nearest that place;
//! - **scattered**: the other loose props, at random free spots off the road.
//!
//! Without `length`, the area grows until everything fits; with it, the width grows instead,
//! and things along the road that need more length are an error saying how much is missing.
//!
//! **Facing**: everything is written facing forward (front at -z) and turned to face the road:
//! the left side (north) a half turn, the right side (south) not at all, `center` and
//! `across` a quarter turn anticlockwise (front west, towards whoever arrives along the road,
//! so an `across` gate spans the road). Loose props face the road from whichever side they
//! landed on. `facing` overrides it (a direction, or a spot to look at: `center`,
//! `road_entry`, `road_exit`, a mark); children at a mark (`at="hearth"`) face the way the
//! marking prop does.

use super::pack::{GAP, MAX_GROW, Occupancy, bounds_of};
use super::spots::{self, Point};
use super::{Item, Kid, Measurer, Side, Size3, Thing, marks};
use crate::expand::Instance;
use crate::syntax::diag::Diagnostic;
use crate::world::Turn;

/// Blocks of road on each side of its centre line (the road is 3 wide).
pub const ROAD_HALF: i32 = 1;
/// Free blocks between consecutive things along the road.
const ALONG_GAP: i32 = 2;
/// Free blocks at the start and end of an area's stretch.
const END_MARGIN: i32 = 2;
/// Free blocks between the side lanes and the area's long edges.
const SIDE_MARGIN: i32 = 2;
/// Smallest half-width (road centre to edge) and length of an area.
const MIN_HALF: i32 = 6;
const MIN_LEN: i32 = 8;
/// Connecting road between two areas of the map: a random length in this range.
const CONNECT: (i32, i32) = (12, 24);
/// Largest sideways jog of the road from one area to the next (and at most `MAX_TURN` /
/// 1.5 of the connector's length, so it turns no sharper than the roads in areas).
const JOG: i32 = 14;

/// An `<area>` (or a nested map) with its children.
pub(super) fn area<'t>(m: &mut Measurer<'_>, inst: &'t Instance, kids: Vec<Item<'t>>) -> Item<'t> {
    let fixed_len = m.attrs.int(inst, "length").filter(|n| *n > 0);
    // Underground (inside an `<area underground>`), things go on the road: the tunnel runs
    // through them. A side area's things go on its own side, away from what it leads off.
    let under = m.underground;
    let own_side = m.attrs.text(inst, "side").and_then(|s| Side::parse(&s));
    let on_road = match own_side {
        Some(s @ (Side::Left | Side::Right)) => s,
        _ => Side::Center,
    };
    let (kids, at_marks) = marks::split(m, inst, kids, &spots::ROUTE, None);
    // Sort the children into lanes, anchors and scatter, keeping their order. Things at the
    // road's ends go along it too, first (`road_entry`) or last (`road_exit`).
    let mut along: Vec<(Side, Item<'t>)> = Vec::new();
    let mut entry: Vec<(Side, Item<'t>)> = Vec::new();
    let mut exit: Vec<(Side, Item<'t>)> = Vec::new();
    let mut anchored: Vec<(String, Item<'t>)> = Vec::new();
    let mut loose: Vec<Item<'t>> = Vec::new();
    let mut alternate = 0;
    for k in kids {
        let at = m.placement(&k, "at");
        let end = at
            .as_deref()
            .filter(|a| ["road_entry", "road_exit"].contains(a))
            .map(str::to_string);
        let side = m.placement(&k, "side").and_then(|s| Side::parse(&s));
        let side = match side {
            Some(s) => Some(s),
            None if end.is_some() => Some(Side::Across),
            // A river crosses the road.
            None if is_crossing(&k) => Some(Side::Across),
            // Underground everything goes along the road (the rock beside it is solid).
            None if under && at.is_none() => Some(on_road),
            None if !k.loose => {
                let s = if alternate % 2 == 0 {
                    Side::Left
                } else {
                    Side::Right
                };
                alternate += 1;
                Some(s)
            }
            None => None,
        };
        // Loose props with a compass `facing` turn now (it may change their footprint);
        // the others once they know which side of the road they landed on.
        let k = match (side, fixed_facing(m, &k)) {
            (Some(s), _) => {
                let auto = match s {
                    Side::Left => Turn::HALF,
                    Side::Right => Turn::NONE,
                    Side::Center | Side::Across => Turn::CCW,
                };
                let t = m.facing(&k, auto);
                k.turned(t)
            }
            (None, Some(t)) => k.turned(t),
            (None, None) => k,
        };
        match side {
            Some(s) => match end.as_deref() {
                Some("road_entry") => entry.push((s, k)),
                Some(_) => exit.push((s, k)),
                None => along.push((s, k)),
            },
            None => match at {
                Some(at) if ["center", "edge", "corner"].contains(&at.as_str()) => {
                    anchored.push((at, k))
                }
                _ => loose.push(k),
            },
        }
    }

    let n_exit = exit.len();
    let along: Vec<(Side, Item<'t>)> = entry.into_iter().chain(along).chain(exit).collect();
    let first_exit = along.len() - n_exit;

    // Width: the deepest side lane decides.
    let depth = |s: &[Side]| {
        along
            .iter()
            .filter(|(side, _)| s.contains(side))
            .map(|(_, i)| {
                i.size.d
                    + if is_native(i, "sea_stack") {
                        crate::terrain::shape::STACK_GAP
                    } else {
                        0
                    }
            })
            .max()
            .unwrap_or(0)
    };
    let (dl, dr, dc) = (
        depth(&[Side::Left]),
        depth(&[Side::Right]),
        depth(&[Side::Center, Side::Across]),
    );
    let mut half = MIN_HALF
        .max(ROAD_HALF + 1 + dl.max(dr) + SIDE_MARGIN)
        .max((dc + 1) / 2 + SIDE_MARGIN);
    if under {
        // Things beside the road stand beyond what is on it (a hall's side chambers).
        half = half.max((dc + 1) / 2 + ALONG_GAP + dl.max(dr) + SIDE_MARGIN);
    }

    // Along the road: x positions per lane (left, centre, right), in order.
    let mut cursor = [END_MARGIN; 3];
    let mut prev_start = END_MARGIN;
    let mut lane_x = Vec::with_capacity(along.len());
    for (side, item) in &along {
        let lanes: &[usize] = match side {
            Side::Left => &[0],
            Side::Right => &[2],
            // Underground, things beside the road stand beside what is on it.
            Side::Center if under => &[1],
            Side::Center | Side::Across => &[0, 1, 2],
        };
        let start = lanes
            .iter()
            .map(|&l| cursor[l])
            .max()
            .unwrap_or(END_MARGIN)
            .max(prev_start);
        for &l in lanes {
            cursor[l] = start + item.size.w + ALONG_GAP;
        }
        prev_start = start;
        lane_x.push(start);
    }
    let needed = cursor.iter().copied().max().unwrap_or(END_MARGIN) - ALONG_GAP + END_MARGIN;
    let needed = if along.is_empty() { 0 } else { needed };
    let mut len = match fixed_len {
        Some(l) if l < needed => {
            // A placeholder's footprint is a stand-in, so its misfit isn't the author's error.
            let stand_in = along.iter().any(|(_, i)| i.stand_in);
            let report = if stand_in {
                Diagnostic::warning
            } else {
                Diagnostic::error
            };
            let mut d = report(
                    inst.span,
                    format!(
                        "{} thing(s) along this area's road need {needed} blocks of length, but `length` is {l}: {} missing",
                        along.len(),
                        needed - l
                    ),
                )
                .note("make `length` larger, leave it out (the area then fits its contents), or move something to the other side");
            if stand_in {
                d = d.note("it holds placeholder components, whose sizes are stand-ins: the area was made longer for now");
            }
            m.diags.push(d);
            needed
        }
        Some(l) => l,
        None => {
            let usable = (2 * half + 1 - (2 * ROAD_HALF + 3) - 2).max(1);
            let area: i32 = anchored
                .iter()
                .map(|(_, i)| i)
                .chain(&loose)
                .map(|i| (i.size.w + GAP) * (i.size.d + GAP))
                .sum();
            needed.max((2 * area + usable - 1) / usable).max(MIN_LEN)
        }
    };
    // Anchors and scatter, growing the area until they fit (capped).
    let mut free_items: Vec<(Option<String>, Item<'t>)> = anchored
        .into_iter()
        .map(|(a, i)| (Some(a), i))
        .chain(loose.into_iter().map(|i| (None, i)))
        .collect();
    let mut spots: Vec<(i32, i32)> = Vec::new();
    let mut geo = geometry(
        m, inst, &along, &lane_x, first_exit, needed, len, half, under,
    );
    for round in 0..=MAX_GROW {
        geo = geometry(
            m, inst, &along, &lane_x, first_exit, needed, len, half, under,
        );
        let width = geo.width;
        let mut occ = Occupancy::new(len, width);
        for (x, &z) in geo.road.iter().enumerate() {
            occ.mark(x as i32, z - ROAD_HALF, 1, 2 * ROAD_HALF + 1);
        }
        for (i, (_, item)) in along.iter().enumerate() {
            occ.mark(geo.xs[i], geo.zs[i], item.size.w, item.size.d);
        }
        spots.clear();
        for (at, item) in &free_items {
            let mut r = m
                .rng
                .fork_path(item.path.segments())
                .fork(&format!("area#{round}"));
            let (w, d) = (item.size.w, item.size.d);
            let spot = match at.as_deref() {
                Some("center") => {
                    let rz = geo.road[(len / 2) as usize];
                    occ.nearest_spot(len / 2 - w / 2, rz + ROAD_HALF + 2, w, d, GAP)
                }
                Some("edge") => {
                    let x = r.range_i32(0, (len - w).max(0));
                    let z = if r.chance(0.5) { 0 } else { width - d };
                    occ.nearest_spot(x, z, w, d, GAP)
                }
                Some(_) => {
                    let x = if r.chance(0.5) { 0 } else { len - w };
                    let z = if r.chance(0.5) { 0 } else { width - d };
                    occ.nearest_spot(x, z, w, d, GAP)
                }
                None => occ.random_spot(&mut r, w, d, GAP),
            };
            match spot {
                Some((x, z)) => {
                    occ.mark(x, z, w, d);
                    spots.push((x, z));
                }
                None => break,
            }
        }
        if spots.len() == free_items.len() {
            break;
        }
        if round == MAX_GROW {
            let rest = &free_items[spots.len()..];
            let area: i32 = rest
                .iter()
                .map(|(_, i)| (i.size.w + GAP) * (i.size.d + GAP))
                .sum();
            let usable = (width - (2 * ROAD_HALF + 3)).max(1);
            let names: Vec<String> = rest
                .iter()
                .take(5)
                .map(|(_, i)| i.path.to_string())
                .collect();
            m.diags.push(
                Diagnostic::error(
                    inst.span,
                    format!(
                        "{} loose thing(s) don't fit in this area ({len} x {width} blocks): about {} more blocks of length are missing",
                        rest.len(),
                        (area + usable - 1) / usable
                    ),
                )
                .note(format!("not placed: {}", names.join(", ")))
                .note("give the area a larger `length`, or put the things in a `<group layout=\"scatter\">`"),
            );
            free_items.truncate(spots.len());
            break;
        }
        if fixed_len.is_some() {
            half += 2;
        } else {
            len += (len / 4).max(4);
        }
    }

    let width = geo.width;
    let road_at = |x: i32| geo.road[x.clamp(0, len - 1) as usize];
    let mut kids: Vec<Kid<'t>> = Vec::new();
    for (i, (_, item)) in along.into_iter().enumerate() {
        let (x, z) = (geo.xs[i], geo.zs[i]);
        kids.push(Kid {
            dx: x,
            dy: 0,
            dz: z,
            item,
        });
    }
    for ((_, item), (x, z)) in free_items.into_iter().zip(spots) {
        let item = if fixed_facing(m, &item).is_some() {
            item
        } else {
            // Face the road: things north of it turn round.
            let auto = if z + item.size.d / 2 < road_at(x + item.size.w / 2) {
                Turn::HALF
            } else {
                Turn::NONE
            };
            let t = m.facing(&item, auto);
            item.turned(t)
        };
        kids.push(Kid {
            dx: x,
            dy: 0,
            dz: z,
            item,
        });
    }
    join_side_paths(m, &mut kids, &road_at, (len, width));
    marks::place(
        m,
        inst,
        &mut kids,
        at_marks,
        &spots::ROUTE,
        Some((len, width)),
    );
    let builtin = vec![
        Point {
            name: "center".into(),
            x2: len,
            z2: width,
        },
        Point::cell("road_entry", 0, road_at(0)),
        Point::cell("road_exit", len - 1, road_at(len - 1)),
    ];
    let points = spots::points(m, &kids, builtin);
    spots::face(m, inst, &mut kids, &spots::ROUTE, &points, None);
    let (s, y0) = bounds_of(&kids);
    Item {
        inst,
        path: inst.path.clone(),
        thing: Thing::Area,
        size: Size3 {
            w: len,
            h: s.h,
            d: width,
        },
        y0: if kids.is_empty() { 0 } else { y0 },
        stand_in: kids.iter().any(|k| k.item.stand_in),
        kids,
        road_z: Some(road_at(0)),
        road: geo
            .road
            .iter()
            .enumerate()
            .map(|(x, &z)| (x as i32, z))
            .collect(),
        turn: Turn::NONE,
        loose: false,
        at_owner: None,
        defaults: Vec::new(),
    }
}

/// Blocks of path before the first thing along a side path.
const LEAD: i32 = 5;
/// Free blocks between a side path and the things beside it.
const PATH_GAP: i32 = 1;
/// The largest sideways swing of a side path.
const PATH_SWING: f64 = 5.0;

/// An `<area>` inside another area (or inside a site along a route): a **side path**, a
/// short winding path heading away from the road it leads off, with its children along it
/// (docs/LAYOUT.md, "Side paths"). Written facing forward like everything else: the path
/// starts at the front edge (z = 0, which the parent turns to face its road) and winds on
/// towards +z. The last child stands at its end (where it leads); the ones before it stand
/// beside it, alternating sides and facing it, unless they say `side` (`center`: on it).
/// Underground everything stands on the path (a passage runs through it). `length` is the
/// least length of the path. The path's cells are the item's `road` (so it turns with it);
/// the parent joins it to its own road and draws it ([`join_side_paths`]).
pub(super) fn side_path<'t>(
    m: &mut Measurer<'_>,
    inst: &'t Instance,
    kids: Vec<Item<'t>>,
) -> Item<'t> {
    let under = m.underground;
    let (kids, at_marks) = marks::split(m, inst, kids, &spots::MIDDLE, None);
    let mut rng = m.rng.fork_path(inst.path.segments()).fork("side path");
    let n = kids.len();
    // Where each thing goes: -1 left of the path (lower x), 1 right, 0 on it; the last at
    // its end.
    let mut next = if rng.chance(0.5) { -1 } else { 1 };
    let mut placed: Vec<(i32, Item<'t>)> = Vec::with_capacity(n);
    for (i, k) in kids.into_iter().enumerate() {
        let side = match m.placement(&k, "side").as_deref() {
            Some("left") => -1,
            Some("right") => 1,
            Some("center" | "across") => 0,
            _ if under || i + 1 == n => 0,
            _ => {
                next = -next;
                -next
            }
        };
        // Facing the path: from its left a quarter turn clockwise (front east), from its
        // right anticlockwise; on it, back towards the road it leads off.
        let auto = match side {
            -1 => Turn::CW,
            1 => Turn::CCW,
            _ => Turn::NONE,
        };
        let t = m.facing(&k, auto);
        placed.push((side, k.turned(t)));
    }
    // Along the path (z): each thing beside it after the one before; on it, the path runs
    // through it; the last thing ends it.
    let mut z = LEAD;
    let mut zs = Vec::with_capacity(n);
    for (i, (side, item)) in placed.iter().enumerate() {
        zs.push(z);
        let end = i + 1 == n && *side == 0;
        z += item.size.d + if end { 0 } else { ALONG_GAP };
    }
    let want = m.attrs.int(inst, "length").unwrap_or(0).max(0);
    let mut len = z.max(want).max(LEAD + 2);
    // The last thing on the path: the path ends at it (a longer `length` pushes it on).
    if let Some((0, item)) = placed.last() {
        let i = placed.len() - 1;
        let shift = len - (zs[i] + item.size.d);
        zs[i] += shift.max(0);
        len = len.max(zs[i] + 1);
    }
    let path_end = match placed.last() {
        Some((0, _)) => zs[placed.len() - 1],
        _ => len,
    };
    // The path's centre line: a meander through control points every 6 to 10 blocks,
    // turning at most one block sideways per block along.
    let mut ctrl = Vec::new();
    let mut at = 0;
    while at <= path_end + 12 {
        ctrl.push((at, rng.range_f64(-PATH_SWING, PATH_SWING)));
        at += rng.range_i32(6, 10);
    }
    ctrl[0].1 = 0.0;
    let mut xs: Vec<i32> = Vec::with_capacity(path_end.max(1) as usize + 1);
    let mut k = 0;
    for zz in 0..=path_end {
        while k + 2 < ctrl.len() && ctrl[k + 1].0 <= zz {
            k += 1;
        }
        let ((z0, a), (z1, b)) = (ctrl[k], ctrl[k + 1]);
        let f = (f64::from(zz - z0) / f64::from((z1 - z0).max(1))).clamp(0.0, 1.0);
        let s = f * f * (3.0 - 2.0 * f);
        let mut x = (a + (b - a) * s).round() as i32;
        if let Some(&p) = xs.last() {
            x = x.clamp(p - 1, p + 1);
        }
        xs.push(x);
    }
    let x_at = |zz: i32| xs[zz.clamp(0, path_end) as usize];
    // Each thing's corner, relative to the path's start.
    let mut corners = Vec::with_capacity(n);
    for (i, (side, item)) in placed.iter().enumerate() {
        let (w, d) = (item.size.w, item.size.d);
        let z0 = zs[i];
        let span = (z0..z0 + d).map(x_at);
        let x = match side {
            -1 => span.min().unwrap_or(0) - PATH_GAP - w,
            1 => span.max().unwrap_or(0) + 1 + PATH_GAP + 1,
            _ => x_at(z0) - w / 2,
        };
        corners.push((x, z0));
    }
    // The path's cells: the centre line, joined where it steps sideways, and a second
    // block beside it here and there, so it isn't a ruled line.
    let mut cells: Vec<(i32, i32)> = Vec::new();
    for zz in 0..=path_end {
        let x = x_at(zz);
        if zz > 0 && x_at(zz - 1) != x {
            cells.push((x_at(zz - 1), zz));
        }
        cells.push((x, zz));
        if rng.chance(0.45) {
            cells.push((x + 1, zz));
        }
    }
    // Into the footprint: a block of margin round everything.
    let lo = cells
        .iter()
        .map(|c| c.0)
        .chain(corners.iter().map(|c| c.0))
        .min()
        .unwrap_or(0)
        - 1;
    let mut out: Vec<Kid<'t>> = Vec::with_capacity(n);
    for ((_, item), (x, z)) in placed.into_iter().zip(corners) {
        out.push(Kid {
            dx: x - lo,
            dy: 0,
            dz: z,
            item,
        });
    }
    let before = out.first().map(|k| (k.dx, k.dz));
    marks::place(m, inst, &mut out, at_marks, &spots::MIDDLE, None);
    // Placing things at marks may shift everything (none at a negative offset): the path too.
    let (sx, sz) = match (before, out.first()) {
        (Some((x, z)), Some(k)) => (k.dx - x, k.dz - z),
        _ => (0, 0),
    };
    let road: Vec<(i32, i32)> = cells.iter().map(|&(x, z)| (x - lo + sx, z + sz)).collect();
    let points = spots::points(m, &out, vec![spots::middle(&out)]);
    spots::face(m, inst, &mut out, &spots::MIDDLE, &points, None);
    let (s, y0) = bounds_of(&out);
    let w = road
        .iter()
        .map(|c| c.0 + 2)
        .chain(out.iter().map(|k| k.dx + k.item.size.w + 1))
        .max()
        .unwrap_or(1)
        .max(s.w);
    let d = road
        .iter()
        .map(|c| c.1 + 1)
        .chain(out.iter().map(|k| k.dz + k.item.size.d))
        .max()
        .unwrap_or(1)
        .max(s.d);
    Item {
        inst,
        path: inst.path.clone(),
        thing: Thing::Area,
        size: Size3 { w, h: s.h, d },
        y0: if out.is_empty() { 0 } else { y0 },
        stand_in: out.iter().any(|k| k.item.stand_in),
        kids: out,
        road_z: None,
        road,
        turn: Turn::NONE,
        loose: false,
        at_owner: None,
        defaults: Vec::new(),
    }
}

/// Joins the side paths among an area's children (`kids`, placed) to its road (`road_at`):
/// from each path's cell nearest the road straight across to it, and draws the path and the
/// join on the ground, in the side path's palette (a [`Thing::Paving`] in the area).
/// Underground the tunnel's carving makes the passage instead.
fn join_side_paths<'t>(
    m: &Measurer<'_>,
    kids: &mut Vec<Kid<'t>>,
    road_at: &dyn Fn(i32) -> i32,
    (len, width): (i32, i32),
) {
    let mut pavings = Vec::new();
    for k in kids.iter() {
        let Some(sp) = side_path_of(&k.item) else {
            continue;
        };
        if m.underground {
            continue;
        }
        let cells: Vec<(i32, i32)> = item_road(&k.item)
            .into_iter()
            .map(|(x, z)| (x + k.dx, z + k.dz))
            .collect();
        let Some(&(sx, sz)) = cells
            .iter()
            .min_by_key(|&&(x, z)| ((z - road_at(x)).abs(), x, z))
        else {
            continue;
        };
        let mut streets = cells.clone();
        let rz = road_at(sx);
        let dir = (rz - sz).signum();
        let mut z = sz;
        for _ in 0..width.max(1) {
            if (z - rz).abs() <= ROAD_HALF {
                break;
            }
            streets.push((sx, z));
            z += dir;
        }
        streets.retain(|&(x, z)| (0..len).contains(&x) && (0..width).contains(&z));
        streets.sort_unstable();
        streets.dedup();
        pavings.push(Kid {
            dx: 0,
            dy: 0,
            dz: 0,
            item: Item {
                inst: sp,
                path: sp.path.child("path"),
                thing: Thing::Paving(std::rc::Rc::new(crate::structure::paving::Paving {
                    size: (len, width),
                    streets,
                    enclosure: crate::structure::paving::Enclosure::None,
                    ring: Vec::new(),
                })),
                size: Size3 {
                    w: len,
                    h: 3,
                    d: width,
                },
                y0: -1,
                kids: Vec::new(),
                road_z: None,
                road: Vec::new(),
                stand_in: false,
                turn: Turn::NONE,
                loose: false,
                at_owner: None,
                defaults: Vec::new(),
            },
        });
    }
    kids.extend(pavings);
}

/// The side path an item is (looking through wrappers): its `<area>` instance.
fn side_path_of<'t>(item: &Item<'t>) -> Option<&'t Instance> {
    let mut it = item;
    for _ in 0..64 {
        if it.thing == Thing::Area && it.road_z.is_none() && !it.road.is_empty() {
            return Some(it.inst);
        }
        match it.kids.as_slice() {
            [k] => it = &k.item,
            _ => return None,
        }
    }
    None
}

/// Whether an area is `underground` (its road runs through a tunnel in the mountain).
pub(super) fn is_underground(m: &Measurer<'_>, inst: &Instance) -> bool {
    matches!(
        m.attrs.value(inst, "underground"),
        Some(crate::expand::Value::Bool(true))
    )
}

/// A `<river>` (through a component wrapper or not): it lies across the road.
fn is_crossing(item: &Item<'_>) -> bool {
    is_native(item, "river")
}

/// Whether an item is the native element `name`, through single-child component wrappers.
fn is_native(item: &Item<'_>, name: &str) -> bool {
    let mut it = item;
    for _ in 0..64 {
        if matches!(&it.inst.kind, crate::expand::Kind::Native(n) if n == name) {
            return true;
        }
        match it.kids.as_slice() {
            [k] => it = &k.item,
            _ => return false,
        }
    }
    false
}

/// A compass `facing` (fixed whatever side the item lands on), if it has one it can use.
fn fixed_facing(m: &Measurer<'_>, item: &Item<'_>) -> Option<Turn> {
    if !item.can_turn() {
        return None;
    }
    Turn::facing(&m.placement(item, "facing")?)
}

/// Where an area's road and the things along it go, once its length is known.
struct Geo {
    /// The road's centre z per x.
    road: Vec<i32>,
    /// Position of each thing along the road.
    xs: Vec<i32>,
    zs: Vec<i32>,
    width: i32,
}

/// Lays out an area's winding road and the lanes beside it. The road bends (see [`bend`]);
/// a thing beside it keeps clear of it over its whole length, and a big one gets more room
/// where the road swings away from it. `half` is the room either side of the road.
#[allow(clippy::too_many_arguments)]
fn geometry(
    m: &Measurer<'_>,
    inst: &Instance,
    along: &[(Side, Item<'_>)],
    lane_x: &[i32],
    first_exit: usize,
    needed: i32,
    len: i32,
    half: i32,
    under: bool,
) -> Geo {
    // The things at `road_exit` move to the very end of the area.
    let xs: Vec<i32> = lane_x
        .iter()
        .enumerate()
        .map(|(i, &x)| x + if i >= first_exit { len - needed } else { 0 })
        .collect();
    let (base, road) = bend(m, inst, along, &xs, len, under);
    let lo = base.iter().chain(&road).copied().min().unwrap_or(0);
    let hi = base.iter().chain(&road).copied().max().unwrap_or(0);
    let shift = half - lo;
    let span = |c: &[i32], x: i32, w: i32| -> (i32, i32) {
        let a = x.clamp(0, len - 1) as usize;
        let b = (x + w - 1).clamp(0, len - 1) as usize;
        let s = &c[a.min(b)..=b];
        (
            s.iter().copied().min().unwrap_or(0),
            s.iter().copied().max().unwrap_or(0),
        )
    };
    // What stands on the road, underground: things beside it stand clear of that too.
    let on_road: Vec<(i32, i32, i32, i32)> = along
        .iter()
        .zip(&xs)
        .filter(|((side, _), _)| under && *side == Side::Center)
        .map(|((_, item), &x)| {
            let z = road[(x + item.size.w / 2).clamp(0, len - 1) as usize] - item.size.d / 2;
            (x, x + item.size.w - 1, z, z + item.size.d - 1)
        })
        .collect();
    let zs = along
        .iter()
        .zip(&xs)
        .map(|((side, item), &x)| {
            let (w, d) = (item.size.w, item.size.d);
            // Clear of both the lane line and the road itself.
            let (bl, bh) = span(&base, x, w);
            let (rl, rh) = span(&road, x, w);
            // A sea stack stands apart, across a gap its bridge spans.
            let gap = if is_native(item, "sea_stack") {
                crate::terrain::shape::STACK_GAP
            } else {
                0
            };
            let beside = on_road.iter().filter(|&&(a, b, _, _)| a < x + w && b >= x);
            shift
                + match side {
                    Side::Left => beside
                        .map(|&(_, _, z0, _)| z0 - ALONG_GAP - d)
                        .fold(bl.min(rl) - ROAD_HALF - 1 - d - gap, i32::min),
                    Side::Right => beside
                        .map(|&(_, _, _, z1)| z1 + ALONG_GAP + 1)
                        .fold(bh.max(rh) + ROAD_HALF + 2 + gap, i32::max),
                    Side::Center | Side::Across => {
                        road[(x + w / 2).clamp(0, len - 1) as usize] - d / 2
                    }
                }
        })
        .collect();
    Geo {
        road: road.iter().map(|z| z + shift).collect(),
        xs,
        zs,
        width: 2 * half + 1 + hi - lo,
    }
}

/// Largest change of the road's z per block along it (a bit over 30 degrees).
const MAX_TURN: f64 = 0.6;
/// The largest sideways swing of a road inside an area.
const SWING: f64 = 13.0;

/// An area's road, bending: an S-curve through control points on alternating sides (keyed by
/// the area's path), a slight drift in heading, and wider swings away from big things beside
/// it (the road bends around a hill or a village). Under things on the road (`center`,
/// `across`: a gate, a bridge) it runs straight, except underground, where everything is on
/// it (it winds on through halls and galleries). Returns the lane line the things beside it
/// follow and the road itself, as z offsets per x.
fn bend(
    m: &Measurer<'_>,
    inst: &Instance,
    along: &[(Side, Item<'_>)],
    xs: &[i32],
    len: i32,
    under: bool,
) -> (Vec<i32>, Vec<i32>) {
    let n = len.max(1) as usize;
    let mut r = m.rng.fork_path(inst.path.segments()).fork("bend");
    let amp = (f64::from(len) / 8.0).min(SWING) * r.range_f64(0.6, 1.0);
    let spacing = r.range_f64(28.0, 46.0);
    let trend = r.range_f64(-0.12, 0.12);
    let mut sign = if r.chance(0.5) { 1.0 } else { -1.0 };
    let ctrl: Vec<f64> = (0..n / 20 + 3)
        .map(|_| {
            sign = -sign;
            sign * amp * r.range_f64(0.35, 1.0)
        })
        .collect();
    let phase = r.range_f64(0.0, 1.0);
    let mut base: Vec<f64> = (0..n)
        .map(|x| {
            let t = x as f64 / spacing + phase;
            let k = (t.floor() as usize).min(ctrl.len() - 2);
            let f = (t - k as f64).clamp(0.0, 1.0);
            let s = f * f * (3.0 - 2.0 * f);
            ctrl[k] + (ctrl[k + 1] - ctrl[k]) * s + trend * (x as f64 - n as f64 / 2.0)
        })
        .collect();
    // Swings away from big things beside the road, unless something on the other side is
    // in the way.
    let mut road = base.clone();
    const RAMP: f64 = 14.0;
    for (i, ((side, item), &x)) in along.iter().zip(xs).enumerate() {
        let push = match side {
            Side::Left => 1.0,
            Side::Right => -1.0,
            _ => continue,
        };
        let a = (f64::from(item.size.d) / 5.0).min(6.0);
        if a < 1.5 {
            continue;
        }
        let (x0, x1) = (f64::from(x), f64::from(x + item.size.w - 1));
        let blocked = along.iter().zip(xs).enumerate().any(|(j, ((s, o), &ox))| {
            j != i
                && *s != *side
                && f64::from(ox) <= x1 + RAMP
                && f64::from(ox + o.size.w - 1) >= x0 - RAMP
        });
        if blocked {
            continue;
        }
        for (xx, v) in road.iter_mut().enumerate() {
            let xf = xx as f64;
            let out = (x0 - xf).max(xf - x1).max(0.0);
            let f = 1.0 - (out / RAMP).min(1.0);
            *v += push * a * f * f * (3.0 - 2.0 * f);
        }
    }
    // Straight under things on the road.
    let mut pinned = vec![false; n];
    // Underground one thing on the road follows another: each straight stretch stays within
    // a turn's reach of the one before, so the road never jumps between them.
    let mut before: Option<(i32, f64, f64)> = None;
    for ((side, item), &x) in along.iter().zip(xs) {
        if !matches!(side, Side::Center | Side::Across) {
            continue;
        }
        let mid = (x + item.size.w / 2).clamp(0, len - 1) as usize;
        let (mut vb, mut vr) = (base[mid], road[mid]);
        let (lo, hi) = ((x - 3).max(0), (x + item.size.w + 2).min(len - 1));
        if under && let Some((end, pb, pr)) = before {
            let room = MAX_TURN * f64::from((lo - end).max(0));
            vb = vb.clamp(pb - room, pb + room);
            vr = vr.clamp(pr - room, pr + room);
        }
        before = Some((hi, vb, vr));
        for xx in lo..=hi {
            let k = xx as usize;
            base[k] = vb;
            road[k] = vr;
            pinned[k] = true;
        }
    }
    let limit = |v: &mut Vec<f64>| {
        for i in 1..n {
            if !pinned[i] {
                v[i] = v[i].clamp(v[i - 1] - MAX_TURN, v[i - 1] + MAX_TURN);
            }
        }
        for i in (0..n.saturating_sub(1)).rev() {
            if !pinned[i] {
                v[i] = v[i].clamp(v[i + 1] - MAX_TURN, v[i + 1] + MAX_TURN);
            }
        }
    };
    limit(&mut base);
    limit(&mut road);
    let round = |v: Vec<f64>| -> Vec<i32> { v.into_iter().map(|z| z.round() as i32).collect() };
    (round(base), round(road))
}

/// The `<map>`: its children along one road, eastwards.
pub(super) fn map<'t>(m: &mut Measurer<'_>, inst: &'t Instance, kids: Vec<Item<'t>>) -> Item<'t> {
    let mut placed: Vec<Kid<'t>> = Vec::with_capacity(kids.len());
    let mut road: Vec<(i32, i32)> = Vec::new();
    let mut prev: Option<(i32, i32)> = None; // (last x, road z)
    for item in kids {
        let mut r = m.rng.fork_path(item.path.segments()).fork("route");
        let own = item_road(&item);
        let rz = own
            .first()
            .map(|p| p.1)
            .or(item.road_z)
            .unwrap_or(item.size.d / 2);
        let (x, zc) = match prev {
            None => (0, 0),
            Some((end, z)) => {
                let conn = r.range_i32(CONNECT.0, CONNECT.1);
                // A random jog, leaning back toward where the route started so it doesn't
                // drift ever further one way.
                let most = JOG.min((f64::from(conn) * MAX_TURN / 1.5) as i32);
                let jog = (r.range_i32(-JOG, JOG) - z / 3).clamp(-most, most);
                let zc = z + jog;
                // The connector eases from one road to the next (smoothstep).
                for k in 1..=conn {
                    let t = f64::from(k) / f64::from(conn + 1);
                    let s = t * t * (3.0 - 2.0 * t);
                    let zz = f64::from(z) + s * f64::from(zc - z);
                    road.push((end + k, zz.round() as i32));
                }
                (end + conn + 1, zc)
            }
        };
        let dz = zc - rz;
        let last = own.last().map_or(zc, |p| dz + p.1);
        if own.is_empty() {
            road.extend((0..item.size.w).map(|i| (x + i, zc)));
        } else {
            road.extend(own.into_iter().map(|(a, b)| (x + a, dz + b)));
        }
        prev = Some((x + item.size.w - 1, last));
        placed.push(Kid {
            dx: x,
            dy: 0,
            dz,
            item,
        });
    }
    // Shift so the map's min corner is at z = 0.
    let min_z = placed
        .iter()
        .map(|k| k.dz)
        .chain(road.iter().map(|p| p.1))
        .min()
        .unwrap_or(0);
    for k in &mut placed {
        k.dz -= min_z;
    }
    for p in &mut road {
        p.1 -= min_z;
    }
    let (size, y0) = bounds_of(&placed);
    let d = road.iter().map(|p| p.1 + 1).max().unwrap_or(1).max(size.d);
    Item {
        inst,
        path: inst.path.clone(),
        thing: Thing::Area,
        size: Size3 { d, ..size },
        y0,
        stand_in: placed.iter().any(|k| k.item.stand_in),
        kids: placed,
        road_z: None,
        road,
        turn: Turn::NONE,
        loose: false,
        at_owner: None,
        defaults: Vec::new(),
    }
}

/// The road of an item, looking through wrappers (a component around an area).
pub(super) fn item_road(item: &Item<'_>) -> Vec<(i32, i32)> {
    if !item.road.is_empty() {
        return item.road.clone();
    }
    match item.kids.as_slice() {
        [k] => item_road(&k.item)
            .into_iter()
            .map(|(x, z)| (x + k.dx, z + k.dz))
            .collect(),
        _ => Vec::new(),
    }
}
