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
//! A `length` longer than they need is spread out ([`spread`]): weighted things grow into it,
//! else it makes the gaps between them even.
//!
//! **Facing**: everything is written facing forward (front at -z) and turned to face the road:
//! the left side (north) a half turn, the right side (south) not at all, `center` and
//! `across` a quarter turn anticlockwise (front west, towards whoever arrives along the road,
//! so an `across` gate spans the road). Loose props face the road from whichever side they
//! landed on. `facing` overrides it (a direction, or a spot to look at: `center`,
//! `road_entry`, `road_exit`, a mark); children at a mark (`at="hearth"`) face the way the
//! marking prop does.

use super::canvas::{self, Canvas};
use super::frame::Heading;
use super::pack::{GAP, MAX_GROW, Occupancy, bounds_of};
use super::spots::{self, Point};
use super::{AccessRoad, Item, Kid, Measurer, Reach, RoadWidth, Side, Size3, Thing, marks};
use crate::expand::Instance;
use crate::syntax::diag::Diagnostic;
use crate::world::Turn;

/// Free blocks between consecutive things along the road.
const ALONG_GAP: i32 = 2;
/// Free blocks at the start and end of an area's stretch.
const END_MARGIN: i32 = 2;
/// Free blocks between the side lanes and the area's long edges.
const SIDE_MARGIN: i32 = 2;
/// Smallest half-width (road centre to edge, for an ordinary road) and length of an area.
const MIN_HALF: i32 = 6;
const MIN_LEN: i32 = 8;
/// Connecting road between two areas of the map: a random length in this range.
const CONNECT: (i32, i32) = (12, 24);
/// Largest sideways jog of the road from one area to the next (and at most `MAX_TURN` /
/// 1.5 of the connector's length, so it turns no sharper than the roads in areas).
const JOG: i32 = 14;

/// Smallest and largest radius of a turn's curve.
const ARC_MIN: f64 = 6.0;
const ARC_MAX: f64 = 48.0;
/// Free land the terrain needs between two stretches of road that come back near each other
/// (for a ridge or a band of scenery, and its barrier): the self-intersection check's margin.
pub const TERRAIN_GAP: i32 = 10;
/// How far from a leg's end (along the road) things count for the room a turn's curve needs.
const NEAR_TURN: i32 = 20;

/// Whether an item is a `<turn>`.
pub(super) fn is_turn(item: &Item<'_>) -> bool {
    matches!(&item.inst.kind, crate::expand::Kind::Native(n) if n == "turn")
}

/// How far a `<turn>` turns (degrees, positive: right), from heading `h`: `dir` and `angle`
/// (90 if left out), a signed `angle` alone (negative: left), or `align` (to the block grid: `nearest`, or the next grid direction to
/// the `left` or `right`; nothing when already on the grid).
pub(super) fn turn_delta(m: &Measurer<'_>, inst: &Instance, h: Heading) -> f64 {
    if let Some(a) = m.attrs.text(inst, "align") {
        if h.on_grid() {
            return 0.0;
        }
        let q = h.norm().0 / 90.0;
        let target = match a.as_str() {
            "left" => q.floor(),
            "right" => q.ceil(),
            _ => q.round(),
        };
        return target * 90.0 - h.norm().0;
    }
    let angle = f64::from(m.attrs.int(inst, "angle").unwrap_or(90));
    match m.attrs.text(inst, "dir").as_deref() {
        Some("left") => -angle,
        Some("right") => angle,
        // A signed angle without `dir` (user, 2026-12-07).
        _ => angle,
    }
}

/// The radius of a turn's curve between two stretches whose things reach `a` and `b` blocks
/// beside the road on the inside of the turn near it: wide enough that they don't run into
/// each other at the corner (and, turning back, that the two stretches stay apart). A road
/// with a bed wider than an ordinary one's (by `extra` on each side) keeps its inner edge as far
/// from the curve's middle.
fn arc_radius(delta: f64, a: i32, b: i32, extra: i32) -> f64 {
    let (a, b) = (a.max(extra), b.max(extra));
    let mut r = f64::from(a.min(b)) + 2.0;
    if delta.abs() > 100.0 {
        r = r.max(f64::from(a + b + TERRAIN_GAP) / 2.0 + 1.0);
    }
    r.min(ARC_MAX).max(ARC_MIN + f64::from(extra))
}

/// How far a leg's things reach beside its road on one side (`left`: local -z), within
/// [`NEAR_TURN`] of its end (`at_end`) or its start.
fn side_depth(item: &Item<'_>, left: bool, at_end: bool) -> i32 {
    let len = item.size.w;
    let road_at = |x: i32| -> i32 {
        item.road
            .get(x.clamp(0, (item.road.len() as i32 - 1).max(0)) as usize)
            .map_or(item.size.d / 2, |c| c.1)
    };
    item.kids
        .iter()
        .filter(|k| !matches!(k.item.thing, Thing::Paving(_)))
        .filter(|k| {
            if at_end {
                k.dx + k.item.size.w > len - NEAR_TURN
            } else {
                k.dx < NEAR_TURN
            }
        })
        .filter_map(|k| {
            let rz = road_at(k.dx + k.item.size.w / 2);
            let (z0, z1) = (k.dz, k.dz + k.item.size.d - 1);
            if left {
                (z0 < rz).then_some(rz - z0)
            } else {
                (z1 > rz).then_some(z1 - rz)
            }
        })
        .max()
        .unwrap_or(0)
}

/// An `<area>` (or a `<group layout="route">`) with its children, its road starting at world
/// heading `heading`. Without turns, and heading east, it is one leg ([`leg`]). With turns
/// (`<turn>` between its children), each stretch between them is a leg laid out running east,
/// then the legs are put down at their headings, joined by curves (`Canvas`). Things
/// `at="road_entry"` go in the first leg and `at="road_exit"` in the last. `length` is the
/// whole road's: the last leg grows to make it up, and a road that needs more is an error.
pub(super) fn area<'t>(
    m: &mut Measurer<'_>,
    inst: &'t Instance,
    kids: Vec<Item<'t>>,
    heading: Heading,
) -> Item<'t> {
    let fixed_len = m.attrs.int(inst, "length").filter(|n| *n > 0);
    let width = m.road_width(inst);
    let mut legs: Vec<Vec<Item<'t>>> = vec![Vec::new()];
    let mut turns: Vec<&'t Instance> = Vec::new();
    for k in kids {
        if is_turn(&k) {
            turns.push(k.inst);
            legs.push(Vec::new());
        } else {
            legs.last_mut().expect("a leg").push(k);
        }
    }
    if turns.is_empty() && heading.on_grid() && heading.quarters() == 0 {
        m.exit_heading = Some(heading);
        let mut spec = LegSpec {
            fixed_len,
            width,
            key: String::new(),
            alternate: 0,
            skew: 0.0,
            even: None,
            slots: Vec::new(),
        };
        return leg(m, inst, legs.pop().expect("a leg"), &mut spec);
    }
    // Things at the road's ends go to the first and last legs.
    let n = legs.len();
    if n > 1 {
        for i in 0..n {
            let (ends, rest): (Vec<_>, Vec<_>) =
                std::mem::take(&mut legs[i]).into_iter().partition(|k| {
                    let at = m.placement(k, "at");
                    (i > 0 && at.as_deref() == Some("road_entry"))
                        || (i + 1 < n && at.as_deref() == Some("road_exit"))
                });
            legs[i] = rest;
            for k in ends {
                if m.placement(&k, "at").as_deref() == Some("road_entry") {
                    legs[0].insert(0, k);
                } else {
                    legs[n - 1].push(k);
                }
            }
        }
    }
    let mut headings = vec![heading];
    let mut deltas = Vec::with_capacity(turns.len());
    for t in &turns {
        let h = *headings.last().expect("a heading");
        let d = turn_delta(m, t, h);
        deltas.push(d);
        headings.push(h.turned(d));
    }
    m.exit_heading = headings.last().copied();
    // Each leg running east, in its own frame.
    let lay = |m: &mut Measurer<'_>, i: usize, kids: Vec<Item<'t>>, fixed, even, alternate| {
        let before = std::mem::replace(&mut m.frame, headings[i].quarter());
        let mut spec = LegSpec {
            fixed_len: fixed,
            width,
            key: if i == 0 {
                String::new()
            } else {
                format!("#{i}")
            },
            alternate,
            skew: headings[i].skew(),
            even,
            slots: Vec::new(),
        };
        let it = leg(m, inst, kids, &mut spec);
        m.frame = before;
        (it, spec)
    };
    let mut items: Vec<Item<'t>> = Vec::with_capacity(n);
    let mut slots: Vec<Vec<i32>> = Vec::with_capacity(n);
    let mut alternate = 0;
    let saved = m.checkpoint();
    let all = legs.clone();
    for (i, kids) in legs.into_iter().enumerate() {
        let (item, spec) = lay(m, i, kids, None, None, alternate);
        alternate = spec.alternate;
        slots.push(spec.slots);
        items.push(item);
    }
    let radii_of = |items: &[Item<'_>]| -> Vec<f64> {
        (0..n - 1)
            .map(|i| {
                let left = deltas[i] < 0.0;
                let a = side_depth(&items[i], left, true);
                let b = side_depth(&items[i + 1], left, false);
                arc_radius(deltas[i], a, b, width.extra())
            })
            .collect()
    };
    let mut radii = radii_of(&items);
    // `length` is the whole road's: the spare length is shared out among the legs by the
    // weights of their things, and each leg spreads its share along its road; without weights
    // it makes the gaps between things even over the whole road, turns included.
    if let Some(want) = fixed_len {
        let curves: Vec<f64> = radii
            .iter()
            .zip(&deltas)
            .map(|(r, d)| r * d.abs() * std::f64::consts::PI / 180.0 + 1.0)
            .collect();
        let arcs: f64 = curves.iter().sum();
        let have = items.iter().map(|i| i.size.w).sum::<i32>() + arcs.round() as i32;
        if have < want {
            let weights: Vec<i64> = all
                .iter()
                .map(|kids| {
                    kids.iter()
                        .filter_map(|k| m.placement_int(k, "weight"))
                        .filter(|w| *w > 0)
                        .map(i64::from)
                        .sum()
                })
                .collect();
            let weighted = weights.iter().any(|w| *w > 0);
            let (grown, even): (Vec<i32>, Vec<Option<Vec<i32>>>) = if weighted {
                (split(want - have, &weights), vec![None; n])
            } else {
                let pinned = |at: &str, kids: &[Item<'_>]| {
                    kids.iter()
                        .any(|k| m.placement(k, "at").as_deref() == Some(at))
                };
                let ends = (
                    pinned("road_entry", &all[0]),
                    pinned("road_exit", &all[n - 1]),
                );
                let curves: Vec<i32> = curves.iter().map(|c| c.round() as i32).collect();
                let even = even_gaps(&slots, &curves, ends, want - have);
                let grown = even.iter().map(|e| e.iter().sum()).collect();
                (grown, even.into_iter().map(Some).collect())
            };
            m.rewind(saved);
            let natural: Vec<i32> = items.iter().map(|i| i.size.w).collect();
            items.clear();
            alternate = 0;
            for ((i, kids), even) in all.into_iter().enumerate().zip(even) {
                let fixed = Some(natural[i] + grown[i]);
                let (item, spec) = lay(m, i, kids, fixed, even, alternate);
                alternate = spec.alternate;
                items.push(item);
            }
            // Things may stand nearer a turn now: its curve keeps clear of them.
            radii = radii_of(&items);
        } else if have > want {
            let stand_in = items.iter().any(|i| i.stand_in);
            let report = if stand_in {
                Diagnostic::warning
            } else {
                Diagnostic::error
            };
            m.diags.push(
                report(
                    inst.span,
                    format!(
                        "this area's road needs {have} blocks of length with its turns, but `length` is {want}: {} missing",
                        have - want
                    ),
                )
                .note("make `length` larger, leave it out (the area then fits its contents), or move something to the other side"),
            );
        }
    }
    // Put the legs down at their headings, joined by curves.
    let mut cv = Canvas::default();
    let mut marks: Vec<super::TurnMark> = Vec::new();
    let mut pen: Option<canvas::Pen> = None;
    for (i, item) in items.into_iter().enumerate() {
        let start = match pen {
            None => (0.5, 0.5),
            Some(p) => {
                marks.push((
                    cv.road.len().saturating_sub(1),
                    turns[i - 1].span,
                    deltas[i - 1],
                ));
                let ((x, z), h) = cv.arc(p, deltas[i - 1], radii[i - 1]);
                let (dx, dz) = h.dir();
                (x + dx, z + dz)
            }
        };
        pen = Some(cv.put_leg(item, start, headings[i]));
    }
    let (_, reach) = cv.finish(true);
    m.turn_marks.insert(inst.path.clone(), marks);
    let (w, d) = cv.extent();
    let kids = std::mem::take(&mut cv.kids);
    let (s, y0) = bounds_of(&kids);
    let road = std::mem::take(&mut cv.road);
    Item {
        inst,
        path: inst.path.clone(),
        thing: Thing::Area,
        size: Size3 { w, h: s.h, d },
        y0: if kids.is_empty() { 0 } else { y0 },
        stand_in: kids.iter().any(|k| k.item.stand_in),
        kids,
        road_z: Some(road.first().map_or(d / 2, |c| c.1)),
        road,
        reach,
        turn: Turn::NONE,
        loose: false,
        at_owner: None,
        defaults: Vec::new(),
        cases: Vec::new(),
    }
}

/// How one stretch of an area's road (a leg, between turns) is laid out.
struct LegSpec {
    /// Its length, if fixed.
    fixed_len: Option<i32>,
    /// How wide its road is.
    width: RoadWidth,
    /// Appended to the area's random keys (empty for the first leg, so an area without turns
    /// draws as it always did).
    key: String,
    /// Unsided containers alternate left and right, on from the leg before.
    alternate: i32,
    /// How far off the block grid the leg runs (degrees): its things are padded to the room
    /// their turned shapes need (`canvas::padded`).
    skew: f64,
    /// For a leg of a turned area: the blocks to add before, between and after its groups of
    /// things ([`even_gaps`]), worked out for the whole road. Otherwise the leg works them out.
    even: Option<Vec<i32>>,
    /// Out: the free blocks before, between and after the groups of things it laid out,
    /// without those at `road_entry` and `road_exit`.
    slots: Vec<i32>,
}

/// `total` shared out in proportion to `shares` (whole blocks, summing to `total`).
fn split(total: i32, shares: &[i64]) -> Vec<i32> {
    let sum: i64 = shares.iter().sum();
    if sum <= 0 {
        return vec![0; shares.len()];
    }
    let mut acc = 0i64;
    let mut prev = 0i32;
    shares
        .iter()
        .map(|s| {
            acc += s;
            let upto = ((i64::from(total) * acc + sum / 2) / sum) as i32;
            let part = upto - prev;
            prev = upto;
            part
        })
        .collect()
}

/// Things abreast of each other (on opposite sides, overlapping along the road) move along it
/// as one *group*: the groups among the things `range.0..range.1`, as index ranges.
fn groups_of(
    along: &[(Side, Item<'_>)],
    xs: &[i32],
    (from, to): (usize, usize),
) -> Vec<(usize, usize)> {
    let mut groups: Vec<(usize, usize)> = Vec::new();
    let mut end_x = i32::MIN;
    for i in from..to {
        match groups.last_mut() {
            Some(g) if xs[i] < end_x => g.1 = i + 1,
            _ => groups.push((i, i + 1)),
        }
        end_x = end_x.max(xs[i] + along[i].1.size.w);
    }
    groups
}

/// The free blocks before, between and after the groups among the things `range.0..range.1`,
/// on a road `len` long: from the end of what is at `road_entry` (else the road's start) to
/// the start of what is at `road_exit` (else its end).
fn free_slots(
    along: &[(Side, Item<'_>)],
    xs: &[i32],
    (from, to): (usize, usize),
    len: i32,
) -> Vec<i32> {
    let end = |a: usize, b: usize| (a..b).map(|i| xs[i] + along[i].1.size.w).max();
    let mut at = end(0, from).unwrap_or(0);
    let mut out = Vec::new();
    for (a, b) in groups_of(along, xs, (from, to)) {
        out.push(xs[a] - at);
        at = end(a, b).unwrap_or(at);
    }
    out.push((to..xs.len()).map(|i| xs[i]).min().unwrap_or(len) - at);
    out
}

/// How a road's `spare` length makes the gaps **between** its groups of things even
/// (flexbox's `space-between`): per leg, the blocks to add to each of its `slots`
/// ([`free_slots`]). A gap may span turns: the last slot of a leg, the curve (`curves`) and the
/// first slot of the next are one gap. There is none before the first group or after the last
/// (`ends`: whether things are at `road_entry` and `road_exit`, which are then the first and
/// last groups); a single group stands in the middle of the road.
fn even_gaps(slots: &[Vec<i32>], curves: &[i32], ends: (bool, bool), spare: i32) -> Vec<Vec<i32>> {
    // The gaps: how long each is and the slots it is made of.
    let mut gaps: Vec<(i32, Vec<(usize, usize)>)> = Vec::new();
    for (l, leg) in slots.iter().enumerate() {
        for (j, &free) in leg.iter().enumerate() {
            match gaps.last_mut() {
                Some(g) if l > 0 && j == 0 => {
                    g.0 += curves[l - 1] + free;
                    g.1.push((l, j));
                }
                _ => gaps.push((free, vec![(l, j)])),
            }
        }
    }
    let groups = gaps.len() - 1 + usize::from(ends.0) + usize::from(ends.1);
    if groups > 1 {
        if !ends.1 {
            gaps.pop();
        }
        if !ends.0 {
            gaps.remove(0);
        }
    }
    // Fill the shorter ones up to one level (one past a turn may be longer already).
    gaps.sort_by_key(|g| g.0);
    let sum = |n: usize| gaps[..n].iter().map(|g| g.0).sum::<i32>();
    let filled = (1..=gaps.len())
        .rev()
        .find(|&n| sum(n) + spare >= gaps[n - 1].0 * n as i32)
        .unwrap_or(1);
    let levels = split(sum(filled) + spare, &vec![1; filled]);
    let mut out: Vec<Vec<i32>> = slots.iter().map(|l| vec![0; l.len()]).collect();
    let mut left = spare;
    for (k, ((free, parts), level)) in gaps.iter().zip(levels).enumerate() {
        let add = if k + 1 == filled {
            left
        } else {
            (level - free).clamp(0, left)
        };
        left -= add;
        for (&(l, j), n) in parts.iter().zip(split(add, &vec![1; parts.len()])) {
            out[l][j] = n;
        }
    }
    out
}

/// Shares out an area's `spare` length among the groups of things along its road
/// ([`groups_of`]) between `range.0` and `range.1` (those at `road_entry` and `road_exit` keep
/// to the ends).
///
/// With weights (`weight`, as rooms share a floor), each group's stretch of road grows in
/// proportion to its largest weight: a stretchable thing (a landform, a placeholder's room, a
/// plain container) grows to fill it, anything else stands in its middle. Without weights
/// the spare length makes the gaps between the groups even ([`even_gaps`]; `even` if they were
/// worked out already, for a road with turns).
fn spread(
    m: &Measurer<'_>,
    along: &mut [(Side, Item<'_>)],
    lane_x: &mut [i32],
    range: (usize, usize),
    (needed, spare): (i32, i32),
    even: Option<Vec<i32>>,
) {
    let (from, to) = range;
    if from >= to || spare <= 0 {
        return;
    }
    let groups = groups_of(along, lane_x, range);
    let weight = |item: &Item<'_>| m.placement_int(item, "weight").filter(|w| *w > 0);
    let group_w: Vec<i64> = groups
        .iter()
        .map(|&(a, b)| {
            (a..b)
                .filter_map(|i| weight(&along[i].1))
                .max()
                .map_or(0, i64::from)
        })
        .collect();
    let mut offset = 0;
    if group_w.iter().any(|w| *w > 0) {
        let grow = split(spare, &group_w);
        for (g, &(a, b)) in groups.iter().enumerate() {
            for i in a..b {
                lane_x[i] += offset;
                let stretched = weight(&along[i].1).is_some() && stretch(&mut along[i].1, grow[g]);
                if !stretched {
                    lane_x[i] += grow[g] / 2;
                }
            }
            offset += grow[g];
        }
        // Things after the groups (at `road_exit`) are placed from the area's end.
        return;
    }
    let even = even.unwrap_or_else(|| {
        let slots = [free_slots(along, lane_x, range, needed)];
        even_gaps(&slots, &[], (from > 0, to < along.len()), spare).remove(0)
    });
    for (&(a, b), add) in groups.iter().zip(even) {
        offset += add;
        for x in &mut lane_x[a..b] {
            *x += offset;
        }
    }
}

/// Grows a thing `dw` blocks along the road, if its footprint isn't fixed by what it is: a
/// container (a landform, a group, a component around one) or a placeholder's room. A
/// wrapper as wide as its only child grows it too; other children keep to the middle.
fn stretch(item: &mut Item<'_>, dw: i32) -> bool {
    let stretchy = matches!(item.thing, Thing::Container | Thing::Reserved { .. })
        && item.cases.is_empty()
        && item.road.is_empty();
    if !stretchy || dw <= 0 {
        return stretchy;
    }
    let old = item.size.w;
    item.size.w += dw;
    // (A padded thing on a road off the grid grows with the room it is padded to.)
    let wrapper = canvas::is_pad(item)
        || matches!(item.kids.as_slice(), [k] if k.dx == 0 && k.item.size.w == old);
    if !(wrapper && stretch(&mut item.kids[0].item, dw)) {
        for k in &mut item.kids {
            k.dx += dw / 2;
        }
    }
    true
}

/// One stretch of an area's road, laid out running east (x along the road).
fn leg<'t>(
    m: &mut Measurer<'_>,
    inst: &'t Instance,
    kids: Vec<Item<'t>>,
    spec: &mut LegSpec,
) -> Item<'t> {
    let fixed_len = spec.fixed_len;
    let skew = spec.skew;
    let road = spec.width;
    // Underground (inside an `<area underground>`), things go on the road: the tunnel runs
    // through them. A side area's things go on its own side, away from what it leads off.
    let under = m.underground;
    let own_side = m.attrs.text(inst, "side").and_then(|s| Side::parse(&s));
    let on_road = match own_side {
        Some(s @ (Side::Left | Side::Right)) => s,
        _ => Side::Center,
    };
    let (kids, at_marks) = marks::split(m, inst, kids, &spots::ROUTE, None);
    let kids: Vec<Item<'t>> = if skew.abs() < 1e-6 {
        kids
    } else {
        kids.into_iter().map(|k| canvas::padded(k, skew)).collect()
    };
    // Sort the children into lanes, anchors and scatter, keeping their order. Things at the
    // road's ends go along it too, first (`road_entry`) or last (`road_exit`).
    let mut along: Vec<(Side, Item<'t>)> = Vec::new();
    let mut entry: Vec<(Side, Item<'t>)> = Vec::new();
    let mut exit: Vec<(Side, Item<'t>)> = Vec::new();
    let mut anchored: Vec<(String, Item<'t>)> = Vec::new();
    let mut loose: Vec<Item<'t>> = Vec::new();
    let mut alternate = spec.alternate;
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

    spec.alternate = alternate;
    let n_exit = exit.len();
    let n_entry = entry.len();
    let mut along: Vec<(Side, Item<'t>)> = entry.into_iter().chain(along).chain(exit).collect();
    let first_exit = along.len() - n_exit;

    // Width: the deepest side lane decides.
    let depth = |s: &[Side]| {
        along
            .iter()
            .filter(|(side, _)| s.contains(side))
            .map(|(_, i)| i.size.d + stack_gap(m, i))
            .max()
            .unwrap_or(0)
    };
    let (dl, dr, dc) = (
        depth(&[Side::Left]),
        depth(&[Side::Right]),
        depth(&[Side::Center, Side::Across]),
    );
    // Each side as wide as its own deepest lane (the other side's land is scenery).
    let side_half = |d: i32| {
        let h = (MIN_HALF + road.extra())
            .max(road.bed + 1 + d + SIDE_MARGIN)
            .max((dc + 1) / 2 + SIDE_MARGIN);
        if under {
            // Things beside the road stand beyond what is on it (a hall's side chambers).
            h.max((dc + 1) / 2 + ALONG_GAP + d + SIDE_MARGIN)
        } else {
            h
        }
    };
    let mut half = (side_half(dl), side_half(dr));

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
            let usable = (half.0 + half.1 + 1 - (2 * road.bed + 3) - 2).max(1);
            let area: i32 = anchored
                .iter()
                .map(|(_, i)| i)
                .chain(&loose)
                .map(|i| (i.size.w + GAP) * (i.size.d + GAP))
                .sum();
            needed.max((2 * area + usable - 1) / usable).max(MIN_LEN)
        }
    };
    // A `length` longer than the things along the road need: weighted things grow into it,
    // or it makes the gaps between them even.
    if fixed_len.is_some() && len > needed {
        spread(
            m,
            &mut along,
            &mut lane_x,
            (n_entry, first_exit),
            (needed, len - needed),
            spec.even.take(),
        );
    }
    // Anchors and scatter, growing the area until they fit (capped).
    let mut free_items: Vec<(Option<String>, Item<'t>)> = anchored
        .into_iter()
        .map(|(a, i)| (Some(a), i))
        .chain(loose.into_iter().map(|i| (None, i)))
        .collect();
    let mut spots: Vec<(i32, i32)> = Vec::new();
    let key = spec.key.clone();
    let mut geo = geometry(
        m, inst, &key, &along, &lane_x, first_exit, needed, len, half, road.bed, under,
    );
    for round in 0..=MAX_GROW {
        geo = geometry(
            m, inst, &key, &along, &lane_x, first_exit, needed, len, half, road.bed, under,
        );
        let width = geo.width;
        let mut occ = Occupancy::new(len, width);
        for (x, &z) in geo.road.iter().enumerate() {
            occ.mark(x as i32, z - road.bed, 1, 2 * road.bed + 1);
        }
        for (i, (_, item)) in along.iter().enumerate() {
            let (x, z, w, d) = (geo.xs[i], geo.zs[i], item.size.w, item.size.d);
            occ.mark(x, z, w, d);
            // A village's way to the road is kept free.
            if let Some(e) = super::landform::entrance(item, (x, z)) {
                let rz = geo.road[e.at.0.clamp(0, len - 1) as usize];
                occ.mark(x, z.min(rz), w, (z + d - rz).max(rz - z));
            }
        }
        spots.clear();
        for (at, item) in &free_items {
            let mut r = m
                .rng
                .fork_path(item.path.segments())
                .fork(&format!("area#{round}{key}"));
            let (w, d) = (item.size.w, item.size.d);
            let spot = match at.as_deref() {
                Some("center") => {
                    let rz = geo.road[(len / 2) as usize];
                    occ.nearest_spot(len / 2 - w / 2, rz + road.bed + 2, w, d, GAP)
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
            let usable = (width - (2 * road.bed + 3)).max(1);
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
            half = (half.0 + 2, half.1 + 2);
        } else {
            len += (len / 4).max(4);
        }
    }

    spec.slots = free_slots(&along, &geo.xs, (n_entry, first_exit), len);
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
    join_side_paths(m, &mut kids, &road_at, road.paved, (len, width));
    join_access_roads(m, &mut kids, &road_at, road.paved, (len, width));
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
    let deck = m.road_design(inst).deck;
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
        reach: geo
            .road
            .iter()
            .map(|&z| Reach {
                left: z,
                right: width - 1 - z,
                width: road,
                deck,
            })
            .collect(),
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
        cases: Vec::new(),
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
/// Underground everything stands on the path (a passage runs through it). The path is one or two
/// blocks wide, unevenly, or as wide as `road.width` where that is set. `length` is the
/// least length of the path. The path's cells are the item's `road` (so it turns with it);
/// the parent joins it to its own road and draws it ([`join_side_paths`]).
pub(super) fn side_path<'t>(
    m: &mut Measurer<'_>,
    inst: &'t Instance,
    kids: Vec<Item<'t>>,
) -> Item<'t> {
    let under = m.underground;
    let design = m.road_design(inst);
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
        ctrl.push((at, rng.range_f64(-PATH_SWING, PATH_SWING) * design.winding));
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
    // How far it reaches to either side of its centre line: to higher x only here and there,
    // unless its width is set.
    let set = m.road_set(inst).map(|w| w.paved);
    let (lower, upper) = set.map_or((0, 1), |h| (h, h));
    let (lower, upper) = (lower + design.width.beside(), upper + design.width.beside());
    // Each thing's corner, relative to the path's start.
    let mut corners = Vec::with_capacity(n);
    for (i, (side, item)) in placed.iter().enumerate() {
        let (w, d) = (item.size.w, item.size.d);
        let z0 = zs[i];
        let span = (z0..z0 + d).map(x_at);
        let x = match side {
            -1 => span.min().unwrap_or(0) - lower - PATH_GAP - w,
            1 => span.max().unwrap_or(0) + upper + PATH_GAP + 1,
            _ => x_at(z0) - w / 2,
        };
        corners.push((x, z0));
    }
    // The path's cells: the centre line, joined where it steps sideways, and a second
    // block beside it here and there, so it isn't a ruled line; or its whole width, if set.
    let mut cells: Vec<(i32, i32)> = Vec::new();
    for zz in 0..=path_end {
        let x = x_at(zz);
        if zz > 0 && x_at(zz - 1) != x {
            cells.push((x_at(zz - 1), zz));
        }
        cells.push((x, zz));
        let odd = rng.chance(0.45);
        match set {
            Some(h) => cells.extend((1..=h).flat_map(|o| [(x - o, zz), (x + o, zz)])),
            None if odd => cells.push((x + 1, zz)),
            None => {}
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
        reach: Vec::new(),
        turn: Turn::NONE,
        loose: false,
        at_owner: None,
        defaults: Vec::new(),
        cases: Vec::new(),
    }
}

/// Joins the side paths among an area's children (`kids`, placed) to its road (`road_at`,
/// `paved` blocks on each side):
/// from each path's cell nearest the road straight across to it, and draws the path and the
/// join on the ground, in the side path's palette (a [`Thing::Paving`] in the area).
/// Underground the tunnel's carving makes the passage instead.
fn join_side_paths<'t>(
    m: &Measurer<'_>,
    kids: &mut Vec<Kid<'t>>,
    road_at: &dyn Fn(i32) -> i32,
    paved: i32,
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
        // As wide as the path, if that is set: from the middle of its end.
        let h = m.road_set(sp).map_or(0, |w| w.paved);
        let sx = if h == 0 {
            sx
        } else {
            let end = cells.iter().filter(|c| c.1 == sz).map(|c| c.0);
            (sx + end.max().unwrap_or(sx)) / 2
        };
        let dir = (rz - sz).signum();
        let mut z = sz;
        for _ in 0..width.max(1) {
            if (z - rz).abs() <= paved {
                break;
            }
            streets.extend((-h..=h).map(|o| (sx + o, z)));
            z += dir;
        }
        streets.retain(|&(x, z)| (0..len).contains(&x) && (0..width).contains(&z));
        streets.sort_unstable();
        streets.dedup();
        pavings.push(Kid {
            dx: 0,
            dy: 0,
            dz: 0,
            item: Item::paving(
                sp,
                sp.path.child("path"),
                crate::structure::paving::Paving::path(
                    (len, width),
                    streets,
                    None,
                    m.road_width(sp).beside(),
                )
                .decked(m.road_design(sp).deck),
            ),
        });
    }
    kids.extend(pavings);
}

/// Cells of an access road from its foot back to about the middle of its last bend.
const LAST_BEND: usize = 12;

/// Joins the access roads among an area's children (a hill's, from its village's gate down
/// its front skirt: `landform::items`) to its road: each is taken out of its landform, carried
/// on from its lower end to the road, curving back along it (in front of its landform, where
/// nothing else stands), and laid in the area as one
/// [`Paving`](crate::structure::paving::Paving) marked `access` (the terrain lays it as a road). A village
/// that stands right beside the road is joined to it the same way, from its gate on.
fn join_access_roads<'t>(
    m: &Measurer<'_>,
    kids: &mut Vec<Kid<'t>>,
    road_at: &dyn Fn(i32) -> i32,
    paved: i32,
    (len, width): (i32, i32),
) {
    /// Takes the access pavings out of `item` (at `o` in the area's frame): their cells in
    /// the area's frame and the landform they belong to.
    fn take<'t>(
        item: &mut Item<'t>,
        o: (i32, i32),
        out: &mut Vec<(AccessRoad, &'t Instance)>,
        depth: usize,
    ) {
        if depth > 64 {
            return;
        }
        let mut keep = Vec::with_capacity(item.kids.len());
        for mut k in std::mem::take(&mut item.kids) {
            if let Thing::Paving(pv) = &k.item.thing
                && let Some(road) = pv.access
            {
                let frame = crate::world::Frame::new(
                    crate::world::BlockPos::new(o.0 + k.dx, 0, o.1 + k.dz),
                    k.item.turn,
                    pv.size,
                );
                let cells = pv
                    .streets
                    .iter()
                    .map(|&(x, z)| frame.column(x, z))
                    .collect();
                out.push(((cells, road), k.item.inst));
                continue;
            }
            take(&mut k.item, (o.0 + k.dx, o.1 + k.dz), out, depth + 1);
            keep.push(k);
        }
        item.kids = keep;
        // A reactive `{% if %}`'s hidden cases: the terrain lays the road once, whichever
        // case shows, so a village that appears later is joined to the road from the start.
        for case in &mut item.cases {
            for k in case.iter_mut() {
                take(&mut k.item, (o.0 + k.dx, o.1 + k.dz), out, depth + 1);
            }
        }
    }
    let mut found = Vec::new();
    for k in kids.iter_mut() {
        // (Not into nested areas: a side path joins its own.)
        if k.item.thing == Thing::Area {
            continue;
        }
        let mut taken = Vec::new();
        take(&mut k.item, (k.dx, k.dz), &mut taken, 0);
        let front = (k.dx + 2, k.dx + k.item.size.w - 3);
        if taken.is_empty()
            && !m.underground
            && let Some(e) = super::landform::entrance(&k.item, (k.dx, k.dz))
            && e.out.0 == 0
            && (road_at(e.at.0) - e.at.1) * e.out.1 > 0
        {
            // (From where its street ends, a few blocks straight on.)
            let road = m.road_width(e.inst);
            let room = (road_at(e.at.0) - e.at.1).abs() - paved;
            let cells = (road.paved..=(road.paved + 3).min(room).max(road.paved))
                .map(|j| (e.at.0, e.at.1 + e.out.1 * j));
            taken.push(((cells.collect(), road), e.inst));
        }
        found.extend(taken.into_iter().map(|(a, i)| (a, i, front)));
    }
    for ((mut cells, road), inst, front) in found {
        // From the end nearest the road across to it, turning along it more and more.
        let Some(&(sx, sz)) = cells
            .iter()
            .min_by_key(|&&(x, z)| ((z - road_at(x)).abs(), x, z))
        else {
            continue;
        };
        let dir = (road_at(sx) - sz).signum();
        let across = (road_at(sx) - sz).abs();
        let mut r = m.rng.fork_path(inst.path.segments()).fork("access join");
        // Bending back from the way it came down the slope (its last bend), so it goes on
        // winding.
        let (came, _) = cells[cells.len().saturating_sub(LAST_BEND)];
        // What it did past that point (down to its landform's foot, where that is further from the
        // road) leads nowhere: the terrain would take its end for the gate if that is nearer.
        if let Some(at) = cells.iter().position(|c| *c == (sx, sz)) {
            cells.truncate(at + 1);
        }
        let side = match (came - sx).signum() {
            0 if r.chance(0.5) => 1.0,
            0 => -1.0,
            s => f64::from(s),
        };
        let swing = side * f64::from(across) * r.range_f64(0.4, 0.8);
        let mut x = sx;
        for j in 1..=width.max(1) {
            let z = sz + dir * j;
            // (It is at the road where the road is at its x, not where it set out for.)
            if dir == 0 || (z - road_at(x)) * dir > 0 {
                break;
            }
            cells.push((x, z));
            let t = f64::from(j) / f64::from(across.max(1));
            let to = (f64::from(sx) + swing * t * t).round() as i32;
            let to = to.clamp(front.0.min(sx), front.1.max(sx));
            while x != to && (z - road_at(x)) * dir < 0 {
                x += (to - x).signum();
                cells.push((x, z));
            }
        }
        cells.push((x, road_at(x)));
        cells.retain(|&(x, z)| (0..len).contains(&x) && (0..width).contains(&z));
        cells.sort_unstable();
        cells.dedup();
        kids.push(Kid {
            dx: 0,
            dy: 0,
            dz: 0,
            item: Item::paving(
                inst,
                inst.path.child("access"),
                crate::structure::paving::Paving::path(
                    (len, width),
                    cells,
                    Some(road),
                    road.beside(),
                ),
            ),
        });
    }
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

/// The water a sea stack stands across from the road (its bridge's span: wider for a taller
/// stack, whose bridge climbs from the road to its top), or 0 for anything else.
fn stack_gap(m: &Measurer<'_>, item: &Item<'_>) -> i32 {
    let mut it = item;
    for _ in 0..64 {
        if matches!(&it.inst.kind, crate::expand::Kind::Native(n) if n == "sea_stack") {
            let height = m
                .attrs
                .int(it.inst, "height")
                .unwrap_or(crate::terrain::shape::STACK_HEIGHT);
            return crate::terrain::shape::stack_gap(height);
        }
        match it.kids.as_slice() {
            [k] => it = &k.item,
            _ => return 0,
        }
    }
    0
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
    // Compass directions are the world's (undo a turned stretch's frame).
    Turn::facing(&m.placement(item, "facing")?).map(|t| t.then(m.frame.inverse()))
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
/// where the road swings away from it. `half` is the room on the left and right of the road,
/// `bed` the blocks of its bed on each side of its centre line.
#[allow(clippy::too_many_arguments)]
fn geometry(
    m: &Measurer<'_>,
    inst: &Instance,
    key: &str,
    along: &[(Side, Item<'_>)],
    lane_x: &[i32],
    first_exit: usize,
    needed: i32,
    len: i32,
    half: (i32, i32),
    bed: i32,
    under: bool,
) -> Geo {
    // The things at `road_exit` move to the very end of the area.
    let xs: Vec<i32> = lane_x
        .iter()
        .enumerate()
        .map(|(i, &x)| x + if i >= first_exit { len - needed } else { 0 })
        .collect();
    let (base, road) = bend(m, inst, key, along, &xs, len, under);
    let lo = base.iter().chain(&road).copied().min().unwrap_or(0);
    let hi = base.iter().chain(&road).copied().max().unwrap_or(0);
    let shift = half.0 - lo;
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
            let z = road[(x + item.size.w / 2).clamp(0, len - 1) as usize] - on_road_row(item);
            (x, x + item.size.w - 1, z, z + item.size.d - 1)
        })
        .collect();
    let zs = along
        .iter()
        .zip(&xs)
        .map(|((side, item), &x)| {
            let (w, d) = (item.size.w, item.size.d);
            // A sea stack stands apart, across a gap its bridge spans: all round its side
            // facing the road, so the road is measured that far past its ends too (where the
            // road slants, it came within a few blocks of the stack's corner just past them,
            // and the stack stood joined to the road by its own foot).
            let gap = stack_gap(m, item);
            let reach = if gap > 0 { gap + bed } else { 0 };
            // Clear of both the lane line and the road itself.
            let (bl, bh) = span(&base, x - reach, w + 2 * reach);
            let (rl, rh) = span(&road, x - reach, w + 2 * reach);
            let beside = on_road.iter().filter(|&&(a, b, _, _)| a < x + w && b >= x);
            shift
                + match side {
                    Side::Left => beside
                        .map(|&(_, _, z0, _)| z0 - ALONG_GAP - d)
                        .fold(bl.min(rl) - bed - 1 - d - gap, i32::min),
                    Side::Right => beside
                        .map(|&(_, _, _, z1)| z1 + ALONG_GAP + 1)
                        .fold(bh.max(rh) + bed + 2 + gap, i32::max),
                    Side::Center | Side::Across => {
                        road[(x + w / 2).clamp(0, len - 1) as usize] - on_road_row(item)
                    }
                }
        })
        .collect();
    Geo {
        road: road.iter().map(|z| z + shift).collect(),
        xs,
        zs,
        width: half.0 + half.1 + 1 + hi - lo,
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
    key: &str,
    along: &[(Side, Item<'_>)],
    xs: &[i32],
    len: i32,
    under: bool,
) -> (Vec<i32>, Vec<i32>) {
    let n = len.max(1) as usize;
    let mut r = m
        .rng
        .fork_path(inst.path.segments())
        .fork(&format!("bend{key}"));
    // A `<group layout="route">` stands on its parent's road, which runs straight under it:
    // its own road is that road, so it runs straight too (it bent on its own, and what stood
    // on it, the lamplighter's hall, stood off the road's middle by up to a few blocks, past
    // its doorways' frame).
    let group = matches!(&inst.kind, crate::expand::Kind::Native(n) if n == "group");
    let winding = if group {
        0.0
    } else {
        m.road_design(inst).winding
    };
    let amp = (f64::from(len) / 8.0).min(SWING) * r.range_f64(0.6, 1.0) * winding;
    let spacing = r.range_f64(28.0, 46.0);
    let trend = r.range_f64(-0.12, 0.12) * winding;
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
        let a = a * winding;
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

/// One child of the map's route: an area (with the heading its road leaves at), or a turn.
enum Entry<'t> {
    Item(Box<Item<'t>>, Heading),
    Turn(f64, &'t Instance),
}

/// The map's children in route order, each area measured knowing the heading the route has
/// where it starts (`Measurer::route_heading`), through `contents` groups and components rooted
/// in one.
fn route_entries<'t>(
    m: &mut Measurer<'_>,
    inst: &'t Instance,
    heading: &mut Heading,
    out: &mut Vec<Entry<'t>>,
) {
    for c in &inst.children {
        if is_contents_group(m, c) || m.contents_root(c) {
            route_entries(m, c, heading, out);
            continue;
        }
        m.route_heading = *heading;
        m.exit_heading = None;
        m.turn_ok = true;
        let items = m.items(c);
        m.turn_ok = false;
        m.route_heading = Heading::EAST;
        for it in items {
            if is_turn(&it) {
                let d = turn_delta(m, it.inst, *heading);
                *heading = heading.turned(d);
                out.push(Entry::Turn(d, it.inst));
            } else {
                let exit = m.exit_heading.take().unwrap_or(*heading);
                *heading = exit;
                out.push(Entry::Item(Box::new(it), exit));
            }
        }
    }
}

/// The `<map>`: its children along one road, starting east. Areas follow each other, joined
/// by connecting roads of 12 to 24 blocks that jog sideways (leaning back toward the line the
/// stretch started on); at a `<turn>` the connector curves round instead. A turn before the
/// first area sets the heading the road starts at. Ends with the self-intersection check.
pub(super) fn map<'t>(m: &mut Measurer<'_>, inst: &'t Instance) -> Item<'t> {
    let mut heading = Heading::EAST;
    let mut entries = Vec::new();
    route_entries(m, inst, &mut heading, &mut entries);
    // Turns before the first area: the road starts that way.
    let mut start_heading = Heading::EAST;
    for e in &entries {
        match e {
            Entry::Turn(d, _) => start_heading = start_heading.turned(*d),
            Entry::Item(..) => break,
        }
    }
    let mut cv = Canvas::default();
    let mut marks: Vec<super::TurnMark> = Vec::new();
    let mut pen: Option<canvas::Pen> = None;
    // The line the current stretch started on (the jog leans back toward it).
    let mut line: (f64, f64) = (0.5, 0.5);
    let mut pending: Vec<(f64, &'t Instance)> = Vec::new();
    let mut prev_reach = Reach::default();
    for e in entries {
        let (item, exit) = match e {
            Entry::Turn(d, t) => {
                if pen.is_some() {
                    pending.push((d, t));
                }
                continue;
            }
            Entry::Item(item, exit) => (*item, exit),
        };
        let mut r = m.rng.fork_path(item.path.segments()).fork("route");
        let cell = match pen {
            None => (0, 0),
            Some(p) => {
                let conn = r.range_i32(CONNECT.0, CONNECT.1);
                let delta: f64 = pending.iter().map(|(d, _)| d).sum();
                let ((px, pz), ph) = p;
                let next = if pending.is_empty() || delta == 0.0 {
                    // A random jog, leaning back toward the line the stretch started on so it
                    // doesn't drift ever further one way.
                    let (_, lat) = ph.to_local(px - line.0, pz - line.1);
                    let z = lat.round() as i32;
                    let most = JOG.min((f64::from(conn) * MAX_TURN / 1.5) as i32);
                    let jog = (r.range_i32(-JOG, JOG) - z / 3).clamp(-most, most);
                    // The connector eases from one road to the next (smoothstep).
                    let ease = |k: i32| {
                        let t = f64::from(k) / f64::from(conn + 1);
                        t * t * (3.0 - 2.0 * t) * f64::from(jog)
                    };
                    cv.straight(p, conn, &ease);
                    cv.offset_cell(((px, pz), ph), conn + 1, f64::from(jog))
                } else {
                    let _ = r.range_i32(-JOG, JOG);
                    for (d, t) in &pending {
                        marks.push((cv.road.len().saturating_sub(1), t.span, *d));
                    }
                    let inside = |r: Reach| if delta < 0.0 { r.left } else { r.right };
                    let next_reach = item_reach(&item).first().copied().unwrap_or_default();
                    let radius = arc_radius(
                        delta,
                        inside(prev_reach),
                        inside(next_reach),
                        prev_reach.width.extra().max(next_reach.width.extra()),
                    );
                    let lead = conn / 2;
                    let p = cv.straight(p, lead, &|_| 0.0);
                    let p = cv.arc(p, delta, radius);
                    let p = cv.straight(p, conn - lead, &|_| 0.0);
                    let ((x, z), nh) = p;
                    line = (x, z);
                    cv.offset_cell(((x, z), nh), 1, 0.0)
                };
                pending.clear();
                next
            }
        };
        prev_reach = item_reach(&item).last().copied().unwrap_or_default();
        // Turns inside the area: where they are along the map's road.
        let base = cv.road.len();
        let inner = area_turns(m, &item);
        let turned = !inner.is_empty();
        pen = Some(cv.put_item(item, cell, exit));
        marks.extend(inner.into_iter().map(|(k, s, d)| (base + k, s, d)));
        if let Some(((x, z), _)) = pen
            && turned
        {
            // The area turned: the next stretch starts from its end.
            line = (x, z);
        }
    }
    for (_, t) in &pending {
        m.warn_once(
            Diagnostic::warning(t.span, "this `<turn>` turns nothing: no area follows it")
                .note("a turn in a map goes between two areas (or before the first, to start the road that way)"),
        );
    }
    let (_, reach) = cv.finish(false);
    let kids = std::mem::take(&mut cv.kids);
    let road = std::mem::take(&mut cv.road);
    let (size, y0) = bounds_of(&kids);
    let w = road.iter().map(|p| p.0 + 1).max().unwrap_or(1).max(size.w);
    let d = road.iter().map(|p| p.1 + 1).max().unwrap_or(1).max(size.d);
    let item = Item {
        inst,
        path: inst.path.clone(),
        thing: Thing::Area,
        size: Size3 { w, d, ..size },
        y0,
        stand_in: kids.iter().any(|k| k.item.stand_in),
        kids,
        road_z: None,
        road,
        reach,
        turn: Turn::NONE,
        loose: false,
        at_owner: None,
        defaults: Vec::new(),
        cases: Vec::new(),
    };
    m.start_heading = start_heading;
    if !marks.is_empty() {
        super::crossing::check(m, &item, &marks);
    }
    item
}

/// A `<group>` whose children join its parent's layout.
fn is_contents_group(m: &Measurer<'_>, c: &Instance) -> bool {
    matches!(&c.kind, crate::expand::Kind::Native(n) if n == "group")
        && m.attrs.text(c, "layout").is_none_or(|l| l == "contents")
}

/// The turns inside an area (through wrappers): road index and span.
fn area_turns(m: &Measurer<'_>, item: &Item<'_>) -> Vec<super::TurnMark> {
    let mut it = item;
    for _ in 0..64 {
        if let Some(t) = m.turn_marks.get(&it.path)
            && it.thing == Thing::Area
        {
            return t.clone();
        }
        match it.kids.as_slice() {
            [k] => it = &k.item,
            _ => break,
        }
    }
    Vec::new()
}

/// The width of an item's road and the room beside it (looking through wrappers), per cell.
pub(super) fn item_reach(item: &Item<'_>) -> Vec<Reach> {
    if !item.road.is_empty() {
        return item.reach.clone();
    }
    match item.kids.as_slice() {
        [k] => item_reach(&k.item),
        _ => Vec::new(),
    }
}

/// The row of an item standing on the road that the road runs along: its own road's at its
/// middle, if it has one running along it (a `<group layout="route">`: what stands on that
/// road is on the parent's), else its middle row.
fn on_road_row(item: &Item<'_>) -> i32 {
    let mid = item.size.w / 2;
    let mut rows: Vec<i32> = item_road(item)
        .into_iter()
        .filter(|&(x, z)| x == mid && (0..item.size.d).contains(&z))
        .map(|(_, z)| z)
        .collect();
    rows.sort_unstable();
    rows.get(rows.len() / 2).copied().unwrap_or(item.size.d / 2)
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
