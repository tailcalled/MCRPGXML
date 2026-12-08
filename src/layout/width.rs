//! How wide a road is (docs/LAYOUT.md, "The road's width"). A road is a centre line of blocks
//! with the same number of blocks on each side, so it is always an odd number of blocks wide.
//! It has two widths:
//!
//! - the **paved** width: which cells get road blocks, slabs and steps, how wide a bridge is,
//!   what a side path or an access road joins;
//! - the **bed**: the whole strip the terrain levels and keeps clear. What stands beside the road
//!   starts beside the bed, shoulders are measured from it;
//! - the **kerb**: the paving and its border, without the verge's room for what stands along the
//!   road. Inside a mountain nothing stands along it (`<along>` places nothing there), so a
//!   tunnel is carved round the kerb, not the bed.
//!
//! Both come from the road's design, the instance of the inherited `road` every element with a road
//! has ([`Instance::road`]): the bed is its `<road_bed>`'s `width` and the widest `<verge>` in it,
//! the paving is the inherited property `road.width` ([`WIDTHS`]) as it is at the `<road_bed>`. An
//! area's road and the map's connecting roads take it or its default; a side path, an access road
//! and a village's street take it where it is set anywhere round them
//! ([`Measurer::road_set`]), and else keep the width they have always had, with the same room
//! beside it ([`RoadWidth::beside`]). A village's lanes have a width of their own (`road.lanes`, or what
//! follows from its street: [`lane_of`]).

use super::{Attrs, Measurer};
use crate::expand::value::Value;
use crate::expand::{Instance, Kind};
use crate::syntax::diag::Diagnostic;
use crate::syntax::source::Span;

/// Blocks of road on each side of the centre line of an ordinary road (3 wide).
pub const ROAD_HALF: i32 = 1;

/// The native element a road's design is rooted in.
const BED: &str = "road_bed";

/// The property saying how wide the road is.
pub const PROPERTY: &str = "road.width";
/// The property saying how wide a village's lanes are, the ways from its main street to the doors.
pub const LANES: &str = "road.lanes";
/// The widths a road can have.
pub const WIDTHS: [i32; 4] = [1, 3, 5, 7];

/// A road's widths at one point, as blocks on each side of its centre line (`n`: `2 * n + 1`
/// blocks wide).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct RoadWidth {
    pub bed: i32,
    pub paved: i32,
    /// The paving and its border (at least `paved`, at most `bed`).
    pub kerb: i32,
}

impl Default for RoadWidth {
    /// An ordinary road, 3 wide.
    fn default() -> Self {
        RoadWidth {
            bed: ROAD_HALF,
            paved: ROAD_HALF,
            kerb: ROAD_HALF,
        }
    }
}

/// What a road's design asks of layout and the terrain.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct RoadDesign {
    pub width: RoadWidth,
    /// Of a village's lanes: `road.lanes`, or about half the main street ([`lane_of`]).
    pub lanes: RoadWidth,
    /// How much the road winds (1: as usual, 0: straight).
    pub winding: f64,
    /// Its width was set for this road, and isn't only the default.
    pub set: bool,
    /// Over water it is a deck: the water runs on under it (`<road_bed deck>`).
    pub deck: bool,
}

/// The paving of a lane off a street with `street` blocks of paving on each side of its middle, where
/// `road.lanes` doesn't say: about half as wide (3 wide for 5 and 7, else 1).
pub fn lane_of(street: i32) -> i32 {
    street / 2
}

impl RoadWidth {
    /// The columns of the bed beside the paving, on each side.
    pub fn beside(self) -> i32 {
        (self.bed - self.paved).max(0)
    }

    /// A road paved `n` blocks wide (one of [`WIDTHS`]; its bed is as wide).
    pub fn paved(n: i32) -> Option<RoadWidth> {
        WIDTHS.contains(&n).then_some(RoadWidth {
            bed: n / 2,
            paved: n / 2,
            kerb: n / 2,
        })
    }

    /// How many blocks wider than an ordinary road's the bed is on each side (0 for a narrower
    /// one).
    pub fn extra(self) -> i32 {
        (self.bed - ROAD_HALF).max(0)
    }
}

/// How wide the road is at one of its cells, and the room beside it.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct Reach {
    /// The blocks from the centre line to the area's edge on the road's left and right, for the
    /// terrain's playable strip.
    pub left: i32,
    pub right: i32,
    pub width: RoadWidth,
    /// The road is a deck here where it meets water. (The road between two areas never is.)
    pub deck: bool,
}

/// An access road (from the road up to a village's gate): the cells of its line, and its width.
pub type AccessRoad = (Vec<(i32, i32)>, RoadWidth);

impl Measurer<'_> {
    /// `road.width` (or `road.lanes`) as it is at an element.
    fn width_at(&self, inst: &Instance, property: &str) -> Option<i32> {
        match inst
            .prop(property)
            .map(|p| self.attrs.initial.value(&p.value))
        {
            Some(Value::Int(n)) => Some(n),
            _ => None,
        }
    }

    /// What the road of `inst` (an area, a route group, a landform's access road) is like.
    pub(super) fn road_design(&self, inst: &Instance) -> RoadDesign {
        let here = self.width_at(inst, PROPERTY);
        let own = here.and_then(RoadWidth::paved);
        let lanes = |at: &Instance, street: RoadWidth| {
            let set = self.width_at(at, LANES).and_then(RoadWidth::paved);
            set.unwrap_or_else(|| {
                let n = lane_of(street.paved);
                RoadWidth {
                    bed: n,
                    paved: n,
                    kerb: n,
                }
            })
        };
        let width = own.unwrap_or_default();
        let mut d = RoadDesign {
            width,
            lanes: lanes(inst, width),
            winding: 1.0,
            set: own.is_some() && inst.prop(PROPERTY).is_some_and(|p| p.set_at.is_some()),
            deck: false,
        };
        let Some(road) = &inst.road else {
            return d;
        };
        let nodes = road.walk();
        let native = |n: &&&Instance, name: &str| matches!(&n.kind, Kind::Native(k) if k == name);
        let Some(bed) = nodes.iter().find(|n| native(n, BED)) else {
            return d;
        };
        // (Its design may give the road another width than `road.width` says round it.)
        let drawn = self.width_at(bed, PROPERTY).filter(|w| Some(*w) != here);
        if let Some(w) = drawn.and_then(RoadWidth::paved) {
            d.width = w;
            d.set = true;
        }
        d.lanes = lanes(bed, d.width);
        let yes =
            |n: &Instance, name: &str| matches!(self.attrs.value(n, name), Some(Value::Bool(true)));
        // (The kerb: the bed's own strip, the paving and its border; the bed adds the verge.)
        let kerb = |width: &str| self.attrs.int(bed, width).unwrap_or(1) / 2;
        let strip = |width: &str, of_lanes: bool| {
            let verge = nodes
                .iter()
                .filter(|n| native(n, "verge") && yes(n, "lanes") == of_lanes)
                .filter_map(|n| self.attrs.int(n, "width"))
                .max()
                .unwrap_or(0);
            kerb(width) + verge.max(0)
        };
        d.width.bed = d.width.paved.max(strip("width", false));
        d.width.kerb = d.width.paved.max(kerb("width")).min(d.width.bed);
        d.lanes.bed = d.lanes.paved.max(strip("lane_width", true));
        d.lanes.kerb = d.lanes.paved.max(kerb("lane_width")).min(d.lanes.bed);
        if let Some(w) = self.attrs.real(bed, "winding") {
            d.winding = w.clamp(0.0, 1.0);
        }
        d.deck = yes(bed, "deck");
        d
    }

    /// How wide the road of `inst` is.
    pub(super) fn road_width(&self, inst: &Instance) -> RoadWidth {
        self.road_design(inst).width
    }

    /// The width set for the roads at `inst` (on it or anything round it, or by its design); `None`
    /// where nobody set one, or a wrong one ([`check`] reported it).
    pub(super) fn road_set(&self, inst: &Instance) -> Option<RoadWidth> {
        let d = self.road_design(inst);
        d.set.then_some(d.width)
    }
}

/// A `road.width` or a `road.lanes` no road can have.
pub(crate) fn width_error(property: &str, n: i64, span: Span) -> Diagnostic {
    let what = if property == LANES { "lane" } else { "road" };
    Diagnostic::error(
        span,
        format!("a {what} can't be {n} blocks wide: `{property}` is 1, 3, 5 or 7"),
    )
    .note(
        "a road has the same number of blocks on each side of its middle one, so its width is odd",
    )
}

/// Every `road.width` and `road.lanes` written in the map that isn't a width a road can have.
pub(super) fn check(map: &Instance, attrs: &Attrs<'_>) -> Vec<Diagnostic> {
    let mut out: Vec<Diagnostic> = Vec::new();
    let nodes = map.walk();
    let roads: Vec<&Instance> = nodes.iter().filter_map(|n| n.road.as_deref()).collect();
    let in_roads: Vec<(&Instance, &Instance)> = roads
        .iter()
        .flat_map(|r| r.walk().into_iter().map(|n| (n, *r)))
        .collect();
    // (What a design only reads of the property is wrong where that was set.)
    let round = |r: &Instance, name: &str, n: i32| {
        let p = r.prop(name).map(|p| attrs.initial.value(&p.value));
        p == Some(Value::Int(n)) && written_width(r, name, n).is_none()
    };
    let all = nodes.iter().map(|n| (*n, None));
    for (inst, road) in all.chain(in_roads.iter().map(|&(n, r)| (n, Some(r)))) {
        for a in inst
            .attrs
            .iter()
            .filter(|a| a.name == PROPERTY || a.name == LANES)
        {
            let Value::Int(n) = attrs.initial.value(&a.value) else {
                continue;
            };
            let span = a.span.unwrap_or(inst.span);
            // (A road's design passes its `width` on: the error is where it was written.)
            let span = road
                .and_then(|r| written_width(r, &a.name, n))
                .unwrap_or(span);
            // (Once for a component used many times, or a style put on many elements.)
            if road.is_some_and(|r| round(r, &a.name, n))
                || WIDTHS.contains(&n)
                || out.iter().any(|d| d.span == Some(span))
            {
                continue;
            }
            out.push(width_error(&a.name, i64::from(n), span));
        }
    }
    if !out.is_empty() {
        return out;
    }
    for (inst, _) in in_roads {
        if let Some(d) = check_bed(inst, attrs)
            && !out.iter().any(|o| o.span == d.span)
        {
            out.push(d);
        }
    }
    out
}

/// Where in a road's design a component was given the width `n` for the property `name`, outermost
/// first.
fn written_width(road: &Instance, name: &str, n: i32) -> Option<Span> {
    let param = if name == LANES { "lanes" } else { "width" };
    let given = |a: &&crate::expand::Attr| {
        a.name == param && a.value == Value::Int(n) && a.from == crate::expand::Provenance::Written
    };
    road.walk()
        .into_iter()
        .filter(|i| matches!(i.kind, Kind::Component { .. }))
        .find_map(|i| i.attrs.iter().find(given)?.span)
}

/// The widest strip a `<road_bed>` may ask for, and the widest `<verge>`.
const MOST_BED: i32 = 31;
const MOST_VERGE: i32 = 12;

/// A `<road_bed>` or a `<verge>` of a width it can't have.
fn check_bed(inst: &Instance, attrs: &Attrs<'_>) -> Option<Diagnostic> {
    let Kind::Native(n) = &inst.kind else {
        return None;
    };
    let wrong = |w: i32| !(1..=MOST_BED).contains(&w) || w % 2 == 0;
    let lane = attrs.int(inst, "lane_width").filter(|w| wrong(*w));
    let name = if lane.is_some() {
        "lane_width"
    } else {
        "width"
    };
    let w = lane.or_else(|| attrs.int(inst, "width"));
    let span = inst.attr(name).and_then(|a| a.span).unwrap_or(inst.span);
    match (n.as_str(), w?) {
        (BED, w) if wrong(w) => Some(
            Diagnostic::error(
                span,
                format!("a road's bed can't be {w} blocks wide: an odd number from 1 to {MOST_BED}"),
            )
            .note("it is the whole strip the terrain levels, with as much on each side of the road's middle; room for what stands beside the road is a `<verge>` in it"),
        ),
        ("verge", w) if !(0..=MOST_VERGE).contains(&w) => Some(Diagnostic::error(
            span,
            format!("a road's verge can't be {w} blocks wide: 0 to {MOST_VERGE} on each side"),
        )),
        _ => None,
    }
}

/// Where a road gets wider or narrower it does so by a block on each side at a time, with this
/// many cells of road between the steps (fewer where the stretch is too short for it).
const WIDEN_RUN: i32 = 4;

/// The road between two stretches of widths `a` and `b`, at cell `i` of the `n` from the last
/// cell of the first to the first of the second: it changes in the middle, in even steps.
pub fn between(a: RoadWidth, b: RoadWidth, i: usize, n: usize) -> RoadWidth {
    let step = |a: i32, b: i32| -> i32 {
        let steps = (b - a).abs();
        if steps == 0 {
            return a;
        }
        let (i, n) = (i as i32, n as i32);
        let run = WIDEN_RUN.min(n / steps).max(1);
        // The steps are at `first`, `first + run`...
        let first = (n - run * (steps - 1) + 1) / 2;
        let done = if i < first { 0 } else { (i - first) / run + 1 };
        a + (b - a).signum() * done.min(steps)
    };
    RoadWidth {
        bed: step(a.bed, b.bed),
        paved: step(a.paved, b.paved),
        kerb: step(a.kerb, b.kerb),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn w(n: i32) -> RoadWidth {
        RoadWidth {
            bed: n,
            paved: n,
            kerb: n,
        }
    }

    #[test]
    fn a_road_widens_a_block_at_a_time_in_the_middle() {
        let line = |a, b, n: usize| -> Vec<i32> {
            (0..=n).map(|i| between(w(a), w(b), i, n).bed).collect()
        };
        assert_eq!(line(0, 3, 13), [0, 0, 0, 1, 1, 1, 1, 2, 2, 2, 2, 3, 3, 3]);
        assert_eq!(line(3, 0, 13), [3, 3, 3, 2, 2, 2, 2, 1, 1, 1, 1, 0, 0, 0]);
        assert_eq!(line(1, 2, 13), [1, 1, 1, 1, 1, 1, 1, 2, 2, 2, 2, 2, 2, 2]);
        assert_eq!(line(1, 1, 3), [1, 1, 1, 1]);
        // Too short for the whole run: evenly, as far as it goes.
        assert_eq!(line(0, 3, 6), [0, 1, 1, 2, 2, 3, 3]);
    }

    #[test]
    fn bed_and_paving_change_on_their_own() {
        let a = RoadWidth {
            bed: 4,
            paved: 1,
            kerb: 1,
        };
        let b = RoadWidth {
            bed: 4,
            paved: 2,
            kerb: 2,
        };
        let mid: Vec<RoadWidth> = (0..=13).map(|i| between(a, b, i, 13)).collect();
        assert!(mid.iter().all(|w| w.bed == 4));
        assert_eq!((mid[0].paved, mid[13].paved), (1, 2));
    }
}
