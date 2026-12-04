//! How wide a road is (docs/LAYOUT.md, "The road's width"). A road is a centre line of blocks
//! with the same number of blocks on each side, so it is always an odd number of blocks wide.
//! It has two widths:
//!
//! - the **paved** width: which cells get road blocks, slabs and steps, how wide a bridge is,
//!   what a side path or an access road joins;
//! - the **bed**: the whole strip the terrain levels and keeps clear. What stands beside the road
//!   starts beside the bed, shoulders and tunnels are measured from it.
//!
//! The paved width is the inherited property `road.width` ([`WIDTHS`]). An area's road and the
//! map's connecting roads take it or its default; a side path, an access road and a village's
//! entrance street take it where it is set anywhere round them ([`Measurer::road_set`]), and else
//! keep the width they have always had.
//!
//! They are equal so far. The bed is at least as wide as the paving, and may be any width.

use super::{Attrs, Measurer};
use crate::expand::Instance;
use crate::expand::value::Value;
use crate::syntax::diag::Diagnostic;

/// Blocks of road on each side of the centre line of an ordinary road (3 wide).
pub const ROAD_HALF: i32 = 1;

/// The property saying how wide the road is.
pub const PROPERTY: &str = "road.width";
/// The widths it can have.
pub const WIDTHS: [i32; 4] = [1, 3, 5, 7];

/// A road's widths at one point, as blocks on each side of its centre line (`n`: `2 * n + 1`
/// blocks wide).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct RoadWidth {
    pub bed: i32,
    pub paved: i32,
}

impl Default for RoadWidth {
    /// An ordinary road, 3 wide.
    fn default() -> Self {
        RoadWidth {
            bed: ROAD_HALF,
            paved: ROAD_HALF,
        }
    }
}

impl RoadWidth {
    /// A road paved `n` blocks wide (one of [`WIDTHS`]; its bed is as wide).
    pub fn paved(n: i32) -> Option<RoadWidth> {
        WIDTHS.contains(&n).then_some(RoadWidth {
            bed: n / 2,
            paved: n / 2,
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
}

/// An access road (from the road up to a village's gate): the cells of its line, and its width.
pub type AccessRoad = (Vec<(i32, i32)>, RoadWidth);

impl Measurer<'_> {
    /// How wide the road of `inst` (an area, or a route group) is.
    pub(super) fn road_width(&self, inst: &Instance) -> RoadWidth {
        self.road_set(inst).unwrap_or_default()
    }

    /// The width set for the roads at `inst` (on it or anything round it); `None` where nobody
    /// set one, or a wrong one ([`check`] reported it).
    pub(super) fn road_set(&self, inst: &Instance) -> Option<RoadWidth> {
        let p = inst.prop(PROPERTY)?;
        p.set_at.as_ref()?;
        match self.attrs.initial.value(&p.value) {
            Value::Int(n) => RoadWidth::paved(n),
            _ => None,
        }
    }
}

/// Every `road.width` written in the map that isn't a width a road can have.
pub(super) fn check(map: &Instance, attrs: &Attrs<'_>) -> Vec<Diagnostic> {
    let mut out: Vec<Diagnostic> = Vec::new();
    for inst in map.walk() {
        for a in inst.attrs.iter().filter(|a| a.name == PROPERTY) {
            let Value::Int(n) = attrs.initial.value(&a.value) else {
                continue;
            };
            let span = a.span.unwrap_or(inst.span);
            // (Once for a component used many times, or a style put on many elements.)
            if WIDTHS.contains(&n) || out.iter().any(|d| d.span == Some(span)) {
                continue;
            }
            out.push(
                Diagnostic::error(
                    span,
                    format!("a road can't be {n} blocks wide: `{PROPERTY}` is 1, 3, 5 or 7"),
                )
                .note("a road has the same number of blocks on each side of its middle one, so its width is odd"),
            );
        }
    }
    out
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
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn w(n: i32) -> RoadWidth {
        RoadWidth { bed: n, paved: n }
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
        let a = RoadWidth { bed: 4, paved: 1 };
        let b = RoadWidth { bed: 4, paved: 2 };
        let mid: Vec<RoadWidth> = (0..=13).map(|i| between(a, b, i, 13)).collect();
        assert!(mid.iter().all(|w| w.bed == 4));
        assert_eq!((mid[0].paved, mid[13].paved), (1, 2));
    }
}
