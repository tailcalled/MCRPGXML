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
const CONNECT: (i32, i32) = (6, 12);
/// Largest sideways jog of the road from one area to the next.
const JOG: i32 = 10;

/// An `<area>` (or a nested map) with its children.
pub(super) fn area<'t>(m: &mut Measurer<'_>, inst: &'t Instance, kids: Vec<Item<'t>>) -> Item<'t> {
    let fixed_len = m.attrs.int(inst, "length").filter(|n| *n > 0);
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
            .map(|(_, i)| i.size.d)
            .max()
            .unwrap_or(0)
    };
    let (dl, dr, dc) = (
        depth(&[Side::Left]),
        depth(&[Side::Right]),
        depth(&[Side::Center, Side::Across]),
    );
    let half = MIN_HALF
        .max(ROAD_HALF + 1 + dl.max(dr) + SIDE_MARGIN)
        .max((dc + 1) / 2 + SIDE_MARGIN);

    // Along the road: x positions per lane (left, centre, right), in order.
    let mut cursor = [END_MARGIN; 3];
    let mut prev_start = END_MARGIN;
    let mut lane_x = Vec::with_capacity(along.len());
    for (side, item) in &along {
        let lanes: &[usize] = match side {
            Side::Left => &[0],
            Side::Right => &[2],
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
    let mut half = half;

    // Anchors and scatter, growing the area until they fit (capped).
    let mut free_items: Vec<(Option<String>, Item<'t>)> = anchored
        .into_iter()
        .map(|(a, i)| (Some(a), i))
        .chain(loose.into_iter().map(|i| (None, i)))
        .collect();
    let mut spots: Vec<(i32, i32)> = Vec::new();
    for round in 0..=MAX_GROW {
        let width = 2 * half + 1;
        let mut occ = Occupancy::new(len, width);
        occ.mark(0, half - ROAD_HALF, len, 2 * ROAD_HALF + 1);
        for (i, ((side, item), &x)) in along.iter().zip(&lane_x).enumerate() {
            let z = lane_z(*side, half, item.size.d);
            let x = x + if i >= first_exit { len - needed } else { 0 };
            occ.mark(x, z, item.size.w, item.size.d);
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
                    occ.nearest_spot(len / 2 - w / 2, half + ROAD_HALF + 2, w, d, GAP)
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

    let width = 2 * half + 1;
    let mut kids: Vec<Kid<'t>> = Vec::new();
    for (i, ((side, item), x)) in along.into_iter().zip(lane_x).enumerate() {
        let z = lane_z(side, half, item.size.d);
        // The things at `road_exit` move to the very end of the area.
        let x = x + if i >= first_exit { len - needed } else { 0 };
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
            let auto = if z + item.size.d / 2 < half {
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
        Point::cell("road_entry", 0, half),
        Point::cell("road_exit", len - 1, half),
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
        road_z: Some(half),
        road: (0..len).map(|x| (x, half)).collect(),
        turn: Turn::NONE,
        loose: false,
        at_owner: None,
    }
}

/// A `<channel>` (a river, through a component wrapper or not): it lies across the road.
fn is_crossing(item: &Item<'_>) -> bool {
    let mut it = item;
    for _ in 0..64 {
        if it.inst.kind == crate::expand::Kind::Native("channel".into()) {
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

/// The z of a thing `d` deep in a lane, in an area whose road centre is at `half`.
fn lane_z(side: Side, half: i32, d: i32) -> i32 {
    match side {
        Side::Left => half - ROAD_HALF - 1 - d,
        Side::Right => half + ROAD_HALF + 2,
        Side::Center | Side::Across => half - d / 2,
    }
}

/// The `<map>`: its children along one road, eastwards.
pub(super) fn map<'t>(m: &mut Measurer<'_>, inst: &'t Instance, kids: Vec<Item<'t>>) -> Item<'t> {
    let mut placed: Vec<Kid<'t>> = Vec::with_capacity(kids.len());
    let mut road: Vec<(i32, i32)> = Vec::new();
    let mut prev: Option<(i32, i32)> = None; // (last x, road z)
    for item in kids {
        let mut r = m.rng.fork_path(item.path.segments()).fork("route");
        let rz = item.road_z.unwrap_or(item.size.d / 2);
        let (x, zc) = match prev {
            None => (0, 0),
            Some((end, z)) => {
                let conn = r.range_i32(CONNECT.0, CONNECT.1);
                let zc = z + r.range_i32(-JOG, JOG);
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
        let own = item_road(&item);
        if own.is_empty() {
            road.extend((0..item.size.w).map(|i| (x + i, zc)));
        } else {
            road.extend(own.into_iter().map(|(a, b)| (x + a, dz + b)));
        }
        prev = Some((x + item.size.w - 1, zc));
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
