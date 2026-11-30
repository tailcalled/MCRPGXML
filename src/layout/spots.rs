//! Named spots: the places `at=` and `facing=` name (docs/LAYOUT.md, "Named spots").
//!
//! A spot is either a `box.mark` of a `build` in the parent ([`super::marks`]), or a **built-in
//! spot** that the parent's layout offers itself, declared here per layout and native element:
//! an area's `center`, `edge`, `corner`, `road_entry` and `road_exit`, the middle of any other
//! container (`facing="center"`), and the `room` layout's `wall`, `door`... Every built-in
//! name is reserved: `box.mark` can't use one.
//!
//! `facing` takes a spot that is a point (a mark, `center`, `road_entry`, `road_exit`) and
//! turns the thing, once it is placed, to look at it ([`face`]).

use super::{Kid, Measurer, marks};
use crate::expand::{Instance, Kind};
use crate::syntax::diag::Diagnostic;
use crate::world::Turn;

/// A spot a layout offers its children.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Spot {
    pub name: &'static str,
    /// `at` can stand something there.
    pub at: bool,
    /// It is a point, so `facing` can look at it.
    pub point: bool,
    /// Layout handles it (a spot that isn't handled is ignored quietly).
    pub done: bool,
}

pub(super) const fn spot(name: &'static str, at: bool, point: bool, done: bool) -> Spot {
    Spot {
        name,
        at,
        point,
        done,
    }
}

/// An area (the `route` layout): its middle beside the road, a random place on a long edge,
/// a corner, and the two ends of its road (across the road unless the thing says `side`).
pub const ROUTE: [Spot; 5] = [
    spot("center", true, true, true),
    spot("edge", true, false, true),
    spot("corner", true, false, true),
    spot("road_entry", true, true, true),
    spot("road_exit", true, true, true),
];

/// The `room` layout (a `<room>`'s default, `layout/room.rs`): against a wall, in a corner,
/// in the middle, by the door, behind the thing before it, anywhere on the floor.
pub const ROOM: [Spot; 7] = [
    spot("center", true, true, true),
    spot("edge", true, false, true),
    spot("corner", true, false, true),
    spot("wall", true, false, true),
    spot("floor", true, false, true),
    spot("door", true, true, true),
    spot("behind", true, false, true),
];

/// A hill or a mountain with things on it (`layout/landform.rs`): its top's middle, to face,
/// and its flank (`slope`: a child placed deliberately on the natural slope round the top,
/// a shrine halfway up, trees on the hillside; terrain v7).
pub const LANDFORM: [Spot; 2] = [
    spot("center", false, true, true),
    spot("slope", true, false, true),
];

/// Any other container (`pack`, `grid`, `stack`, `scatter`, a component's children): its
/// middle, to face.
pub const MIDDLE: [Spot; 1] = [spot("center", false, true, true)];

/// The `<map>` offers nothing: its children are areas, placed along the route in order.
pub const NONE: [Spot; 0] = [];

/// The words `facing` reads as directions before spots.
pub const DIRECTIONS: [&str; 6] = ["road", "away", "north", "east", "south", "west"];

/// A native element's default layout (docs/LANGUAGE.md §8 and docs/LAYOUT.md list them; a
/// test reads both tables against this). `pack` (rows) is what everything else does: it isn't
/// a name `layout=` takes.
pub fn default_layout(native: &str) -> &'static str {
    match native {
        "area" | "map" => "route",
        "group" => "contents",
        "room" => "room",
        "floor" | "roof" => "floor",
        "building" | "wing" => "building",
        _ => "pack",
    }
}

/// The built-in spots an element offers its children, given its layout. A placeholder has
/// none (it isn't defined yet); a `contents` element's children join its parent's layout.
pub fn offered(inst: &Instance, layout: &str) -> &'static [Spot] {
    match &inst.kind {
        Kind::Native(n) if n == "map" => &NONE,
        Kind::Native(n) if n == "area" && layout == "cluster" => &super::cluster::CLUSTER,
        Kind::Native(n) if n == "area" => &ROUTE,
        Kind::Placeholder(_) => &NONE,
        Kind::Native(n) if super::landform::has_slope(n) => &LANDFORM,
        _ => match layout {
            "route" => &ROUTE,
            "room" => &ROOM,
            _ => &MIDDLE,
        },
    }
}

/// Every built-in spot name, in table order: reserved, so no `box.mark` can shadow one.
pub fn reserved() -> Vec<&'static str> {
    let mut out: Vec<&'static str> = Vec::new();
    for s in ROUTE.iter().chain(&ROOM).chain(&LANDFORM).chain(&MIDDLE) {
        if !out.contains(&s.name) {
            out.push(s.name);
        }
    }
    out
}

pub fn is_reserved(name: &str) -> bool {
    reserved().contains(&name)
}

/// The names a `box.mark` can't use: every built-in spot, and the [`DIRECTIONS`] `facing`
/// reads before spots (`facing="north"` could never reach a mark called `north`).
pub fn reserved_mark_names() -> Vec<&'static str> {
    let mut out = reserved();
    out.extend(DIRECTIONS);
    out
}

/// Which layouts offer the built-in spot `name` to `at`, for messages ("an `<area>`, the
/// `room` layout").
pub fn offered_by_layouts(name: &str) -> String {
    let mut out = Vec::new();
    if ROUTE.iter().any(|s| s.at && s.name == name) {
        out.push("an `<area>`");
    }
    if ROOM.iter().any(|s| s.at && s.name == name) {
        out.push("the `room` layout, a `<room>`'s default");
    }
    if LANDFORM.iter().any(|s| s.at && s.name == name) {
        out.push("a `<hill>` or a `<mountain>` (its flank)");
    }
    if out.is_empty() {
        out.push("none: it is only for `facing`");
    }
    out.join(", or ")
}

/// Names as "`a`, `b`, `c`".
pub fn list<'a>(names: impl IntoIterator<Item = &'a str>) -> String {
    names
        .into_iter()
        .map(|n| format!("`{n}`"))
        .collect::<Vec<_>>()
        .join(", ")
}

/// The spot a `facing` names, if it isn't a direction (`road`, `away`, compass).
pub(super) fn facing_spot(m: &Measurer<'_>, item: &super::Item<'_>) -> Option<String> {
    m.placement(item, "facing")
        .filter(|f| !DIRECTIONS.contains(&f.as_str()))
}

/// A point spot in the container's frame, in half blocks (a cell's middle is `2x + 1`).
pub struct Point {
    pub name: String,
    pub x2: i32,
    pub z2: i32,
}

impl Point {
    /// The middle of the cell (x, z).
    pub fn cell(name: &str, x: i32, z: i32) -> Point {
        Point {
            name: name.to_string(),
            x2: 2 * x + 1,
            z2: 2 * z + 1,
        }
    }
}

/// The middle of `kids` (their bounding box), in half blocks.
pub fn middle(kids: &[Kid<'_>]) -> Point {
    let x0 = kids.iter().map(|k| k.dx).min().unwrap_or(0);
    let z0 = kids.iter().map(|k| k.dz).min().unwrap_or(0);
    let x1 = kids.iter().map(|k| k.dx + k.item.size.w).max().unwrap_or(0);
    let z1 = kids.iter().map(|k| k.dz + k.item.size.d).max().unwrap_or(0);
    Point {
        name: "center".into(),
        x2: x0 + x1,
        z2: z0 + z1,
    }
}

/// The front of something turned by `t`, as a unit step (x, z): north is -z.
fn front(t: Turn) -> (i32, i32) {
    match t.n() {
        0 => (0, -1),
        1 => (1, 0),
        2 => (0, 1),
        _ => (-1, 0),
    }
}

/// The extra turn that makes an item (already turned by `now`, its middle at (`cx2`, `cz2`)
/// in half blocks) face the point (`tx2`, `tz2`) best: the quarter turn whose front points
/// most toward it. With `quarter` false only half turns are allowed (for a thing whose
/// footprint must not change). Ties keep the current direction. `None` when the point is
/// its own middle.
pub fn toward(now: Turn, c: (i32, i32), t: (i32, i32), quarter: bool) -> Option<Turn> {
    let (vx, vz) = (t.0 - c.0, t.1 - c.1);
    if (vx, vz) == (0, 0) {
        return None;
    }
    let mut best: Option<(i32, Turn)> = None;
    for r in [Turn::NONE, Turn::CW, Turn::HALF, Turn::CCW] {
        if r.swaps_axes() && !quarter {
            continue;
        }
        let (fx, fz) = front(now.then(r));
        let score = fx * vx + fz * vz;
        if best.is_none_or(|(s, _)| score > s) {
            best = Some((score, r));
        }
    }
    best.map(|(_, r)| r)
}

/// A turn [`face`] chose in a container's first pass: the child, the extra turn it made, and
/// the child's turn after it (kept in the second pass, `Measurer::two_pass`).
#[derive(Clone, Debug)]
pub struct Decided {
    pub path: crate::expand::Path,
    pub extra: Turn,
    pub turn: Turn,
}

/// Turns the `kids` whose `facing` names a spot to look at it, after they are placed. A turn
/// is turned in place: in a container's first pass a quarter turn of a thing that isn't
/// square may overlap its neighbours, so it is recorded (`Measurer::decided`) and the
/// container is laid out again with it turned beforehand; in that second pass the recorded
/// turn is kept (`Measurer::keep`), so only a half turn (or none) is left to make here.
/// `points` are the parent's point spots (its built-in ones and its marks, in that order);
/// `spots` the built-in spots it offers. In a placeholder (`placeholder` is its name) it is a
/// warning and the automatic direction stays.
pub(super) fn face(
    m: &mut Measurer<'_>,
    parent: &Instance,
    kids: &mut [Kid<'_>],
    spots: &[Spot],
    points: &[Point],
    placeholder: Option<&str>,
) {
    for k in kids.iter_mut() {
        // A placeholder's own marker carries the placeholder's attributes: not a child.
        if !k.item.can_turn() || std::ptr::eq(k.item.inst, parent) {
            continue;
        }
        let Some(name) = facing_spot(m, &k.item) else {
            continue;
        };
        if let Some(p) = placeholder {
            // A built-in spot: one warning per placeholder at the end.
            if is_reserved(&name) {
                m.placeholder_spot(p, &name, parent.span);
                continue;
            }
            m.warn_once(
                Diagnostic::warning(
                    k.item.inst.span,
                    format!(
                        "`facing=\"{name}\"`: `{p}` is a placeholder (not defined yet), so it has no spots to face; the automatic direction is used"
                    ),
                )
                .note(format!("define `{p}`, or give a direction: {}", list(DIRECTIONS))),
            );
            continue;
        }
        if let Some(pt) = points.iter().find(|p| p.name == name) {
            let (w, d) = (k.item.size.w, k.item.size.d);
            let c = (2 * k.dx + w, 2 * k.dz + d);
            let square = w == d;
            if let Some(&want) = m.keep.get(&k.item.path) {
                // The second pass: the turn decided in the first. Only if what is left would
                // change the footprint (the thing's own layout turned it differently this
                // time, e.g. at a mark of a build that faces a spot too) is it decided again,
                // in half turns.
                let r = k.item.turn.inverse().then(want);
                let r = if r.swaps_axes() && !square {
                    toward(k.item.turn, c, (pt.x2, pt.z2), false)
                } else {
                    Some(r)
                };
                if let Some(r) = r {
                    k.item.turn_by(r);
                }
                continue;
            }
            if let Some(r) = toward(k.item.turn, c, (pt.x2, pt.z2), true) {
                k.item.turn_by(r);
                m.decided.push(Decided {
                    path: k.item.path.clone(),
                    extra: r,
                    turn: k.item.turn,
                });
            }
            continue;
        }
        match spots.iter().find(|s| s.name == name) {
            // Not implemented (the `room` layout): the automatic direction, quietly.
            Some(s) if !s.done => {}
            Some(_) => m.warn_once(
                Diagnostic::warning(
                    k.item.inst.span,
                    format!(
                        "`facing=\"{name}\"`: `{name}` is a stretch of `{}`, not a point to face; the automatic direction is used",
                        parent.tag
                    ),
                )
                .note(facing_note(spots, points)),
            ),
            None => m.diags.push(
                Diagnostic::error(
                    k.item.inst.span,
                    format!("there is no spot `{name}` here for `facing` to face"),
                )
                .note(facing_note(spots, points)),
            ),
        }
    }
}

/// "`facing` takes ..." for messages.
fn facing_note(spots: &[Spot], points: &[Point]) -> String {
    let mut names: Vec<&str> = spots.iter().filter(|s| s.point).map(|s| s.name).collect();
    for p in points {
        if !names.contains(&p.name.as_str()) {
            names.push(&p.name);
        }
    }
    let spots = if names.is_empty() {
        String::new()
    } else {
        format!(", or a spot here to face: {}", list(names))
    };
    format!("`facing` takes a direction, {}{spots}", list(DIRECTIONS))
}

/// The point spots of a container laid out by `kids`: its built-in ones, then the marks of
/// the builds among the kids.
pub(super) fn points(m: &Measurer<'_>, kids: &[Kid<'_>], builtin: Vec<Point>) -> Vec<Point> {
    let mut out = builtin;
    out.extend(marks::points(m, kids));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reserved_names_are_every_built_in_spot() {
        assert_eq!(
            reserved(),
            [
                "center",
                "edge",
                "corner",
                "road_entry",
                "road_exit",
                "wall",
                "floor",
                "door",
                "behind",
                "slope"
            ]
        );
        assert!(is_reserved("road_exit"));
        assert!(!is_reserved("hearth"));
    }

    #[test]
    fn toward_turns_to_the_point() {
        // A 1x1 thing at (0, 0) facing north, the point due east: a quarter turn clockwise.
        assert_eq!(toward(Turn::NONE, (1, 1), (9, 1), true), Some(Turn::CW));
        // Due south: half round; due north: no turn.
        assert_eq!(toward(Turn::NONE, (1, 1), (1, 9), true), Some(Turn::HALF));
        assert_eq!(toward(Turn::NONE, (1, 1), (1, -9), true), Some(Turn::NONE));
        // Already facing east (turned CW), point west: half round.
        assert_eq!(toward(Turn::CW, (1, 1), (-9, 1), true), Some(Turn::HALF));
        // A 3x1 thing turns a quarter too (layout makes room for it in a second pass): the
        // point east of it (and a bit south) is faced east.
        assert_eq!(toward(Turn::NONE, (3, 1), (20, 3), true), Some(Turn::CW));
        // Only half turns: it is best faced south.
        assert_eq!(toward(Turn::NONE, (3, 1), (20, 3), false), Some(Turn::HALF));
        // Its own middle: nothing to face.
        assert_eq!(toward(Turn::NONE, (1, 1), (1, 1), true), None);
    }
}
