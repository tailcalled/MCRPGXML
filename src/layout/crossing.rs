//! The self-intersection check (docs/LAYOUT.md, "Turns"): a route that turns may run into
//! itself. After the map is laid out, the road's corridor (in short chunks) and everything
//! standing along it are compared pairwise, each with the stretch of road it belongs to:
//!
//! - two things that **overlap** (from different stretches: the inside of a turn, a loop);
//! - a thing standing on **another stretch's road**;
//! - two pieces less than [`TERRAIN_GAP`] apart whose stretches of road **came back** toward
//!   each other (the road turned at least 135 degrees between them, or more than
//!   [`FAR_ALONG`] blocks of road lie between them): the land between two stretches of road
//!   needs room for a ridge or a band of scenery and its barrier.
//!
//! Each problem is an error naming both elements (labels at their source), its size, which
//! turn to change and by how much, with a top-down picture of every footprint (the problem in
//! red) attached as `self_intersection.png`.

use super::route::TERRAIN_GAP;
use super::{Item, Measurer, Thing, TurnMark};
use crate::render::image::{Image, Rgb};
use crate::syntax::diag::Diagnostic;
use crate::syntax::source::Span;

/// Road cells per corridor chunk.
const CHUNK: usize = 2;
/// Two pieces this far apart along the road count as having come back to each other however
/// little the road turned between them.
const FAR_ALONG: usize = 120;
/// At most this many problems are reported (the picture shows them all).
const MAX_REPORTS: usize = 3;

/// One footprint: a rectangle (inclusive, map coordinates) and the road indices abreast of
/// it.
#[derive(Clone, Debug)]
struct Shape {
    x0: i32,
    z0: i32,
    x1: i32,
    z1: i32,
    s0: usize,
    s1: usize,
    /// For a chunk of the road: how far it reaches beyond its cells, along the road too.
    pad: usize,
    /// A thing along the road (`Some`: its tag, path and span), or a chunk of the road.
    thing: Option<(String, String, Span)>,
}

/// A problem between two shapes (indices), with its size: the overlap (`w x d`), or the
/// free blocks between them.
struct Problem {
    a: usize,
    b: usize,
    overlap: Option<(i32, i32)>,
    gap: f64,
    /// Blocks more separation needed.
    need: i32,
}

/// Runs the check on the laid-out map (`marks`: its turns along its road).
pub(super) fn check(m: &mut Measurer<'_>, map: &Item<'_>, marks: &[TurnMark]) {
    let road = &map.road;
    if road.is_empty() {
        return;
    }
    let mut shapes: Vec<Shape> = Vec::new();
    for k in &map.kids {
        // The area inside the wrappers, and where it sits.
        let (mut it, mut ox, mut oz) = (&k.item, k.dx, k.dz);
        for _ in 0..64 {
            if it.thing == Thing::Area {
                break;
            }
            match it.kids.as_slice() {
                [c] => {
                    ox += c.dx;
                    oz += c.dz;
                    it = &c.item;
                }
                _ => break,
            }
        }
        let things: Vec<(i32, i32, &Item<'_>)> = if it.thing == Thing::Area {
            it.kids
                .iter()
                .map(|c| (ox + c.dx, oz + c.dz, &c.item))
                .collect()
        } else {
            vec![(k.dx, k.dz, &k.item)]
        };
        for (x, z, t) in things {
            if matches!(t.thing, Thing::Paving(_)) || t.size.w <= 0 || t.size.d <= 0 {
                continue;
            }
            let (x1, z1) = (x + t.size.w - 1, z + t.size.d - 1);
            let (s0, s1) = abreast(road, x, z, x1, z1);
            shapes.push(Shape {
                x0: x,
                z0: z,
                x1,
                z1,
                s0,
                s1,
                pad: 0,
                thing: Some((t.inst.tag.clone(), t.path.to_string(), t.inst.span)),
            });
        }
    }
    for (j, chunk) in road.chunks(CHUNK).enumerate() {
        let s0 = j * CHUNK;
        let pad = (s0..s0 + chunk.len())
            .map(|k| bed_at(map, k) + 1)
            .max()
            .unwrap_or(1);
        shapes.push(Shape {
            x0: chunk.iter().map(|c| c.0).min().unwrap_or(0) - pad,
            z0: chunk.iter().map(|c| c.1).min().unwrap_or(0) - pad,
            x1: chunk.iter().map(|c| c.0).max().unwrap_or(0) + pad,
            z1: chunk.iter().map(|c| c.1).max().unwrap_or(0) + pad,
            s0,
            s1: s0 + chunk.len() - 1,
            pad: pad as usize,
            thing: None,
        });
    }
    let turning = |a: usize, b: usize| -> f64 {
        let (a, b) = (a.min(b), a.max(b));
        marks
            .iter()
            .filter(|t| t.0 >= a && t.0 < b)
            .map(|t| t.2.abs())
            .sum()
    };
    let mut problems: Vec<Problem> = Vec::new();
    for a in 0..shapes.len() {
        for b in a + 1..shapes.len() {
            let (p, q) = (&shapes[a], &shapes[b]);
            // Overlap extents, or free blocks between.
            let ox = p.x1.min(q.x1) - p.x0.max(q.x0) + 1;
            let oz = p.z1.min(q.z1) - p.z0.max(q.z0) + 1;
            let along = if p.s1 < q.s0 {
                q.s0 - p.s1
            } else {
                p.s0.saturating_sub(q.s1)
            };
            let (lo, hi) = if p.s0 <= q.s0 {
                (p.s1, q.s0)
            } else {
                (q.s1, p.s0)
            };
            let back = along > 6 && (turning(lo, hi) >= 135.0 || along > FAR_ALONG);
            if ox > 0 && oz > 0 {
                let things = p.thing.is_some() && q.thing.is_some();
                // (A wide road's chunk reaches further along its own stretch, too; off the block grid
                // the road leaves a thing on it behind more slowly.)
                let own = 2.max((2 * p.pad.max(q.pad)).saturating_sub(2));
                let on_road = (p.thing.is_some() != q.thing.is_some()) && along > own;
                if things || on_road || back {
                    let want = if back { TERRAIN_GAP } else { 2 };
                    problems.push(Problem {
                        a,
                        b,
                        overlap: Some((ox, oz)),
                        gap: 0.0,
                        need: ox.min(oz) + want,
                    });
                }
                continue;
            }
            let gap = f64::from((-ox).max(0)).hypot(f64::from((-oz).max(0)));
            if back && gap < f64::from(TERRAIN_GAP) {
                problems.push(Problem {
                    a,
                    b,
                    overlap: None,
                    gap,
                    need: (f64::from(TERRAIN_GAP) - gap).ceil() as i32,
                });
            }
        }
    }
    if problems.is_empty() {
        return;
    }
    // One report per pair of things (or thing and road); the worst first.
    problems.sort_by_key(|p| std::cmp::Reverse(p.need));
    let picture = draw(map, &shapes, &problems, marks);
    let mut seen: Vec<(String, String)> = Vec::new();
    let mut reported = 0;
    for pr in &problems {
        let (p, q) = (&shapes[pr.a], &shapes[pr.b]);
        let name = |s: &Shape| match &s.thing {
            Some((tag, path, _)) => (format!("`<{tag}>`"), path.clone()),
            None => ("the road".to_string(), format!("road@{}", s.s0 / 20)),
        };
        let ((na, pa), (nb, pb)) = (name(p), name(q));
        let key = if pa <= pb {
            (pa.clone(), pb.clone())
        } else {
            (pb.clone(), pa.clone())
        };
        if seen.contains(&key) {
            continue;
        }
        seen.push(key);
        if reported == MAX_REPORTS {
            break;
        }
        reported += 1;
        // The later of the two along the road is where the error points.
        let (first, second, nf, ns) = if p.s0 <= q.s0 {
            (p, q, &na, &nb)
        } else {
            (q, p, &nb, &na)
        };
        let what = match pr.overlap {
            Some((w, d)) => format!("{nf} and {ns} overlap by {w} x {d} blocks"),
            None => format!(
                "{nf} and {ns} are {} block(s) apart; two stretches of road need {TERRAIN_GAP} blocks of land between them",
                pr.gap.floor() as i32
            ),
        };
        let span = second
            .thing
            .as_ref()
            .map(|t| t.2)
            .or(first.thing.as_ref().map(|t| t.2))
            .unwrap_or(m_span(map));
        let mut d = Diagnostic::error(span, format!("the route runs into itself: {what}"));
        for s in [first, second] {
            if let Some((tag, path, sp)) = &s.thing {
                d = d.label(*sp, format!("`<{tag}>` ({path})"));
            }
        }
        // The turn just before the later piece (between the two).
        let turn = marks
            .iter()
            .rfind(|t| t.0 >= first.s1.min(second.s0) && t.0 <= second.s0)
            .or_else(|| marks.iter().rfind(|t| t.0 <= second.s0));
        match turn {
            Some(t) => {
                d = d.label(t.1, "this turn").note(format!(
                    "make the road before this turn {} block(s) longer (a longer area, or more along it), or turn the other way",
                    pr.need
                ));
            }
            None => {
                d = d.note(format!(
                    "the road needs {} more block(s) between them: make the area before them longer",
                    pr.need
                ));
            }
        }
        d = d
            .note("a top-down picture of every footprint, the problem in red, is written to the output folder: `self_intersection.png`")
            .file("self_intersection.png", picture.to_png());
        m.diags.push(d);
    }
}

/// The blocks of the road's bed on each side of the map's road cell `k`.
fn bed_at(map: &Item<'_>, k: usize) -> i32 {
    map.reach.get(k).copied().unwrap_or_default().width.bed
}

fn m_span(map: &Item<'_>) -> Span {
    map.inst.span
}

/// The road indices abreast of a rectangle: every road cell within a block or two of its
/// nearest distance (so a thing beside one stretch isn't counted as beside another that only
/// passes behind it).
fn abreast(road: &[(i32, i32)], x0: i32, z0: i32, x1: i32, z1: i32) -> (usize, usize) {
    let dist = |c: &(i32, i32)| -> i32 {
        let dx = (x0 - c.0).max(c.0 - x1).max(0);
        let dz = (z0 - c.1).max(c.1 - z1).max(0);
        dx.max(dz)
    };
    let near = road.iter().map(dist).min().unwrap_or(0);
    let mut lo = usize::MAX;
    let mut hi = 0;
    for (i, c) in road.iter().enumerate() {
        if dist(c) <= near + 2 {
            lo = lo.min(i);
            hi = hi.max(i);
        }
    }
    // Only the stretch around the nearest point (not a far one at the same distance).
    let k = road.iter().position(|c| dist(c) == near).unwrap_or(0);
    let mut a = k;
    while a > lo && dist(&road[a - 1]) <= near + 2 + 12 {
        a -= 1;
    }
    let mut b = k;
    while b < hi && dist(&road[b + 1]) <= near + 2 + 12 {
        b += 1;
    }
    (a, b)
}

/// The picture: the road (tan), everything along it (grey), turns (blue), the problems' two
/// pieces (orange) and where they meet or come too close (red).
fn draw(map: &Item<'_>, shapes: &[Shape], problems: &[Problem], marks: &[TurnMark]) -> Image {
    const BG: Rgb = [28, 30, 34];
    const ROAD: Rgb = [196, 170, 120];
    const THING: Rgb = [150, 156, 166];
    const EDGE: Rgb = [90, 96, 106];
    const PIECE: Rgb = [250, 150, 40];
    const RED: Rgb = [235, 50, 40];
    const TURN: Rgb = [80, 150, 250];
    let (w, d) = (map.size.w.max(1), map.size.d.max(1));
    let margin = 8;
    let sc = match w.max(d) {
        0..=250 => 4,
        251..=600 => 3,
        601..=1200 => 2,
        _ => 1,
    };
    let mut img = Image::new(
        ((w + 2 * margin) * sc) as u32,
        ((d + 2 * margin) * sc) as u32,
        BG,
    );
    let px = |x: i32| (x + margin) * sc;
    for (k, &(x, z)) in map.road.iter().enumerate() {
        let half = bed_at(map, k);
        img.fill_rect(
            px(x - half),
            px(z - half),
            (2 * half + 1) * sc,
            (2 * half + 1) * sc,
            ROAD,
            255,
        );
    }
    let rect = |img: &mut Image, s: &Shape, fill: Rgb, alpha: u8| {
        let (ww, dd) = ((s.x1 - s.x0 + 1) * sc, (s.z1 - s.z0 + 1) * sc);
        img.fill_rect(px(s.x0), px(s.z0), ww, dd, fill, alpha);
        img.outline_rect(px(s.x0), px(s.z0), ww, dd, 1, EDGE);
    };
    for s in shapes.iter().filter(|s| s.thing.is_some()) {
        rect(&mut img, s, THING, 255);
    }
    for t in marks {
        if let Some(&(x, z)) = map.road.get(t.0) {
            img.fill_rect(px(x - 2), px(z - 2), 5 * sc, 5 * sc, TURN, 255);
        }
    }
    for p in problems {
        for i in [p.a, p.b] {
            let s = &shapes[i];
            if s.thing.is_some() {
                rect(&mut img, s, PIECE, 255);
            } else {
                img.outline_rect(
                    px(s.x0),
                    px(s.z0),
                    (s.x1 - s.x0 + 1) * sc,
                    (s.z1 - s.z0 + 1) * sc,
                    sc.max(1),
                    PIECE,
                );
            }
        }
    }
    for p in problems {
        let (a, b) = (&shapes[p.a], &shapes[p.b]);
        // The overlap, or the strip of too-narrow land between them.
        let (mut x0, mut x1) = (a.x0.max(b.x0), a.x1.min(b.x1));
        let (mut z0, mut z1) = (a.z0.max(b.z0), a.z1.min(b.z1));
        if x0 > x1 {
            (x0, x1) = (x1 + 1, x0 - 1);
            if x0 > x1 {
                (x0, x1) = (x1, x0);
            }
        }
        if z0 > z1 {
            (z0, z1) = (z1 + 1, z0 - 1);
            if z0 > z1 {
                (z0, z1) = (z1, z0);
            }
        }
        img.fill_rect(
            px(x0),
            px(z0),
            (x1 - x0 + 1).max(1) * sc,
            (z1 - z0 + 1).max(1) * sc,
            RED,
            220,
        );
    }
    // Names of the pieces in trouble.
    for p in problems.iter().take(MAX_REPORTS) {
        for i in [p.a, p.b] {
            if let Some((tag, _, _)) = &shapes[i].thing {
                let s = &shapes[i];
                img.text(px(s.x0), px(s.z0) - 9, tag, 1, [255, 255, 255], Some(BG));
            }
        }
    }
    img
}
