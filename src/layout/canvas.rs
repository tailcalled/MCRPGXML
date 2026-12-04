//! Putting stretches of road together (docs/LAYOUT.md, "Turns").
//!
//! A route that turns is laid out a stretch (a *leg*) at a time, each as if it ran east, in
//! its own local frame (`route::leg`); a [`Canvas`] then puts each leg down at its heading,
//! joined to the one before by a curve ([`Canvas::arc`]) or a connecting road. Positions are
//! mapped to the world; shapes keep to the block grid, turned by the nearest quarter turn
//! (`frame::Heading::quarter`). On the grid (east, south, west, north) everything maps
//! exactly. Off it, each thing's *centre* is mapped, and the leg was laid out with every thing
//! padded to the room its turned shape needs ([`padded`]), so neighbours never overlap.

use std::rc::Rc;

use super::frame::{self, Heading};
use super::{Item, Kid, Reach, Size3, Thing, width};
use crate::structure::paving::Paving;
use crate::world::Turn;

/// The last path segment of a padding wrapper ([`padded`]).
pub const PAD: &str = "~pad";

/// An item in a wrapper as large as the room its shape needs once the road it stands by is
/// `skew` degrees off the grid: turned by the nearest quarter turn, its corners swing out by
/// up to `w sin + d cos`. The wrapper shares the item's instance (so its placement attributes
/// read through) and is taken off again by [`Canvas::put_leg`].
pub fn padded(item: Item<'_>, skew: f64) -> Item<'_> {
    let (s, c) = frame::sin_cos(skew);
    let (s, c) = (s.abs(), c.abs());
    let (w, d) = (f64::from(item.size.w), f64::from(item.size.d));
    let pw = ((w * c + d * s) - 1e-9).ceil().max(w) as i32;
    let pd = ((w * s + d * c) - 1e-9).ceil().max(d) as i32;
    let (ox, oz) = ((pw - item.size.w) / 2, (pd - item.size.d) / 2);
    Item {
        inst: item.inst,
        path: item.path.child(PAD),
        thing: Thing::Container,
        size: Size3 {
            w: pw,
            h: item.size.h,
            d: pd,
        },
        y0: item.y0,
        road_z: None,
        road: Vec::new(),
        reach: Vec::new(),
        stand_in: item.stand_in,
        turn: Turn::NONE,
        loose: item.loose,
        at_owner: None,
        defaults: item.defaults.clone(),
        cases: Vec::new(),
        kids: vec![Kid {
            dx: ox,
            dy: 0,
            dz: oz,
            item,
        }],
    }
}

/// An access road off the grid runs with its landform for this many rows from the gate (the
/// way through the enclosure and a little beyond).
const GATE_ROWS: i32 = 6;

/// Whether an item is a padding wrapper.
pub fn is_pad(item: &Item<'_>) -> bool {
    item.path.0.last().is_some_and(|s| s == PAD)
}

/// Stretches of road and what stands along them, put together in world orientation (x east,
/// z south). Offsets may be negative until [`Canvas::finish`].
#[derive(Default)]
pub struct Canvas<'t> {
    pub kids: Vec<Kid<'t>>,
    /// The road's cells, in order, each next to the one before.
    pub road: Vec<(i32, i32)>,
    /// The road's width and the room beside it at each road cell; `None` on curves and joins
    /// (filled in by [`Canvas::finish`] between the known ones).
    reach: Vec<Option<Reach>>,
    /// Corners of each leg's room (the footprint covers them).
    corners: Vec<(i32, i32)>,
}

/// Where a kid of a leg went: its path, local corner and world corner.
type Spot = (crate::expand::Path, (i32, i32), (i32, i32));

/// A point on the road and the heading there: the centre of the last road cell put down.
pub type Pen = ((f64, f64), Heading);

impl<'t> Canvas<'t> {
    /// Adds road cells, joined to the road so far without gaps.
    fn push_road(&mut self, cells: &[(i32, i32)], reach: &[Option<Reach>]) {
        for (k, &c) in cells.iter().enumerate() {
            let r = reach.get(k).copied().flatten();
            match self.road.last() {
                Some(&l) if l == c => {
                    if r.is_some() {
                        *self.reach.last_mut().expect("a cell") = r;
                    }
                }
                Some(&l) => {
                    let between = frame::cells_between(l, c);
                    let n = between.len();
                    for (j, b) in between.into_iter().enumerate().skip(1) {
                        self.road.push(b);
                        self.reach.push(if j + 1 == n { r } else { None });
                    }
                }
                None => {
                    self.road.push(c);
                    self.reach.push(r);
                }
            }
        }
    }

    /// Road along float points (a curve, a connector), without room of its own.
    pub fn road_through(&mut self, points: &[(f64, f64)]) {
        let cells = frame::rasterize(points);
        self.push_road(&cells, &[]);
    }

    /// A leg laid out running east (`item`: an area's stretch, its road one cell per x from
    /// x = 0), put down at heading `h` with its first road cell's centre at `start`. Returns
    /// the pen at its last road cell.
    pub fn put_leg(&mut self, item: Item<'t>, start: (f64, f64), h: Heading) -> Pen {
        let q = h.quarter();
        let Some(&(_, rz0)) = item.road.first() else {
            return (start, h);
        };
        // Local corner coordinates: the first road cell's centre is the origin.
        let (ox, oz) = (0.5, f64::from(rz0) + 0.5);
        let map = |x: f64, z: f64| -> (f64, f64) {
            let (wx, wz) = h.to_world(x - ox, z - oz);
            (start.0 + wx, start.1 + wz)
        };
        let corner = |cx: f64, cz: f64, w: i32, d: i32| -> (i32, i32) {
            let (tw, td) = q.size(w, d);
            let (x, z) = map(cx, cz);
            (
                (x - f64::from(tw) / 2.0).round() as i32,
                (z - f64::from(td) / 2.0).round() as i32,
            )
        };
        let (len, width) = (item.size.w, item.size.d);
        for (x, z) in [(0, 0), (len, 0), (0, width), (len, width)] {
            let (wx, wz) = map(f64::from(x), f64::from(z));
            self.corners.push((wx.round() as i32, wz.round() as i32));
        }
        // Where each kid went, by path (for things at a sibling's mark).
        let mut placed: Vec<Spot> = Vec::new();
        let mut later: Vec<Kid<'t>> = Vec::new();
        let mut access: Vec<Kid<'t>> = Vec::new();
        for k in item.kids {
            if let Thing::Paving(pv) = &k.item.thing {
                if pv.access.is_some() && !h.on_grid() {
                    access.push(k);
                } else {
                    self.put_paving(&k, pv, &map);
                }
                continue;
            }
            if k.item.at_owner.is_some() {
                later.push(k);
                continue;
            }
            // A padding wrapper: its item, at its own centre.
            let (k, cx, cz) = if is_pad(&k.item) && k.item.kids.len() == 1 {
                let mut it = k.item;
                let inner = it.kids.remove(0);
                let (dx, dz) = (k.dx + inner.dx, k.dz + inner.dz);
                let (w, d) = (inner.item.size.w, inner.item.size.d);
                (
                    Kid {
                        dx,
                        dy: k.dy + inner.dy,
                        dz,
                        item: inner.item,
                    },
                    f64::from(dx) + f64::from(w) / 2.0,
                    f64::from(dz) + f64::from(d) / 2.0,
                )
            } else {
                let (w, d) = (k.item.size.w, k.item.size.d);
                let (cx, cz) = (
                    f64::from(k.dx) + f64::from(w) / 2.0,
                    f64::from(k.dz) + f64::from(d) / 2.0,
                );
                (k, cx, cz)
            };
            let (w, d) = (k.item.size.w, k.item.size.d);
            let (wx, wz) = corner(cx, cz, w, d);
            placed.push((k.item.path.clone(), (k.dx, k.dz), (wx, wz)));
            self.kids.push(Kid {
                dx: wx,
                dy: k.dy,
                dz: wz,
                item: k.item.turned(q),
            });
        }
        // Off the grid a landform keeps to the block grid while the road to it runs askew, so
        // an access road eases from the one to the other: at the village's gate it goes where
        // the landform went, at the road where the road did.
        for k in access {
            let Thing::Paving(pv) = &k.item.thing else {
                continue;
            };
            let owner = placed
                .iter()
                .filter(|(p, _, _)| k.item.inst.path.0.starts_with(&p.0))
                .max_by_key(|(p, _, _)| p.0.len())
                .and_then(|(p, local, world)| {
                    let it = self.kids.iter().find(|o| o.item.path == *p)?;
                    let size = q.inverse().size(it.item.size.w, it.item.size.d);
                    Some((*local, *world, size))
                });
            let Some((local, world, (ow, od))) = owner else {
                self.put_paving(&k, pv, &map);
                continue;
            };
            let frame = crate::world::Frame::new(
                crate::world::BlockPos::new(k.dx, 0, k.dz),
                k.item.turn,
                pv.size,
            );
            let zs = || pv.streets.iter().map(|&(x, z)| frame.column(x, z).1);
            let (lo, hi) = (zs().min().unwrap_or(0), zs().max().unwrap_or(0));
            // The gate's end is the one on the landform's side.
            let (gate, road) = if 2 * local.1 + od > lo + hi {
                (hi, lo)
            } else {
                (lo, hi)
            };
            let ease = f64::from(((gate - road).abs() - GATE_ROWS).max(1));
            let blend = |x: f64, z: f64| -> (f64, f64) {
                let (cx, cz) = (x.floor() as i32 - local.0, z.floor() as i32 - local.1);
                let (nx, nz) = q.cell(cx, cz, ow, od);
                let there = (f64::from(world.0 + nx) + 0.5, f64::from(world.1 + nz) + 0.5);
                let here = map(x, z);
                let t = ((z - 0.5 - f64::from(road)).abs() / ease).clamp(0.0, 1.0);
                let t = t * t * (3.0 - 2.0 * t);
                (
                    here.0 + (there.0 - here.0) * t,
                    here.1 + (there.1 - here.1) * t,
                )
            };
            self.put_paving(&k, pv, &blend);
        }
        // Things at a mark of a sibling build move with it exactly (a quarter turn about its
        // corner); anything else at its own centre.
        for k in later {
            let owner = k.item.at_owner.clone().expect("at a mark");
            let (w, d) = (k.item.size.w, k.item.size.d);
            let at = match placed.iter().find(|(p, _, _)| *p == owner) {
                Some((_, local, world)) => {
                    let ow = self
                        .kids
                        .iter()
                        .find(|o| o.item.path == owner)
                        .map(|o| q.inverse().size(o.item.size.w, o.item.size.d))
                        .unwrap_or((w, d));
                    let (rx, rz) = (k.dx - local.0, k.dz - local.1);
                    if (0..ow.0).contains(&rx) && (0..ow.1).contains(&rz) {
                        let (nx, nz, _, _) = q.rect(rx, rz, w, d, ow.0, ow.1);
                        (world.0 + nx, world.1 + nz)
                    } else {
                        let c = (
                            f64::from(k.dx) + f64::from(w) / 2.0,
                            f64::from(k.dz) + f64::from(d) / 2.0,
                        );
                        corner(c.0, c.1, w, d)
                    }
                }
                None => corner(
                    f64::from(k.dx) + f64::from(w) / 2.0,
                    f64::from(k.dz) + f64::from(d) / 2.0,
                    w,
                    d,
                ),
            };
            self.kids.push(Kid {
                dx: at.0,
                dy: k.dy,
                dz: at.1,
                item: k.item.turned(q),
            });
        }
        // The road: each cell's centre mapped, joined without gaps.
        let points: Vec<(f64, f64)> = item
            .road
            .iter()
            .map(|&(x, z)| map(f64::from(x) + 0.5, f64::from(z) + 0.5))
            .collect();
        let mut cells: Vec<(i32, i32)> = Vec::with_capacity(points.len());
        let mut reach: Vec<Option<Reach>> = Vec::with_capacity(points.len());
        for (k, p) in points.iter().enumerate() {
            let c = (p.0.floor() as i32, p.1.floor() as i32);
            if cells.last() != Some(&c) {
                cells.push(c);
                reach.push(item.reach.get(k).copied());
            }
        }
        self.push_road(&cells, &reach);
        let last = *points.last().expect("a road");
        (last, h)
    }

    /// A leg's side-path paving: its cells mapped one by one (exact on the grid), joined side
    /// to side.
    fn put_paving(&mut self, k: &Kid<'t>, pv: &Rc<Paving>, map: &dyn Fn(f64, f64) -> (f64, f64)) {
        let frame = crate::world::Frame::new(
            crate::world::BlockPos::new(k.dx, 0, k.dz),
            k.item.turn,
            pv.size,
        );
        let to_world = |x: i32, z: i32| -> (i32, i32) {
            let (lx, lz) = frame.column(x, z);
            let (wx, wz) = map(f64::from(lx) + 0.5, f64::from(lz) + 0.5);
            (wx.floor() as i32, wz.floor() as i32)
        };
        let set: std::collections::BTreeSet<(i32, i32)> = pv.streets.iter().copied().collect();
        let mut cells: Vec<(i32, i32)> = Vec::new();
        for &(x, z) in &set {
            let c = to_world(x, z);
            cells.push(c);
            // Off the grid, two cells side by side may land corner to corner, or a block apart:
            // fill in between (an access road's cells are walked side by side).
            for n in [(x + 1, z), (x, z + 1)] {
                if set.contains(&n) {
                    for w in frame::cells_between(c, to_world(n.0, n.1)).windows(2) {
                        cells.push((w[0].0, w[1].1));
                        cells.push(w[1]);
                    }
                }
            }
        }
        cells.sort_unstable();
        cells.dedup();
        let (Some(x0), Some(z0)) = (
            cells.iter().map(|c| c.0).min(),
            cells.iter().map(|c| c.1).min(),
        ) else {
            return;
        };
        let x1 = cells.iter().map(|c| c.0).max().unwrap_or(x0);
        let z1 = cells.iter().map(|c| c.1).max().unwrap_or(z0);
        let size = (x1 - x0 + 1, z1 - z0 + 1);
        let streets = cells.iter().map(|&(x, z)| (x - x0, z - z0)).collect();
        let mut item = k.item.clone();
        item.thing = Thing::Paving(Rc::new(Paving {
            enclosure: pv.enclosure,
            line: pv.line,
            ..Paving::path(size, streets, pv.access, pv.beside)
        }));
        item.size.w = size.0;
        item.size.d = size.1;
        item.turn = Turn::NONE;
        self.kids.push(Kid {
            dx: x0,
            dy: k.dy,
            dz: z0,
            item,
        });
    }

    /// An item already in world orientation (an area at the map's level), with its first road
    /// cell at `cell`. Returns the pen at its last road cell.
    pub fn put_item(&mut self, item: Item<'t>, cell: (i32, i32), h: Heading) -> Pen {
        let road = super::route::item_road(&item);
        let (rx, rz) = road.first().copied().unwrap_or((0, item.size.d / 2));
        let (dx, dz) = (cell.0 - rx, cell.1 - rz);
        let reach = super::route::item_reach(&item);
        let cells: Vec<(i32, i32)> = if road.is_empty() {
            (0..item.size.w).map(|i| (cell.0 + i, cell.1)).collect()
        } else {
            road.iter().map(|&(x, z)| (x + dx, z + dz)).collect()
        };
        let reach: Vec<Option<Reach>> = (0..cells.len()).map(|i| reach.get(i).copied()).collect();
        self.push_road(&cells, &reach);
        let last = *cells.last().unwrap_or(&cell);
        self.kids.push(Kid {
            dx,
            dy: 0,
            dz,
            item,
        });
        ((f64::from(last.0) + 0.5, f64::from(last.1) + 0.5), h)
    }

    /// A curve from the pen, turning `delta` degrees (positive: right) on a circle of radius
    /// `r`. Returns the pen at its end.
    pub fn arc(&mut self, pen: Pen, delta: f64, r: f64) -> Pen {
        let ((px, pz), h) = pen;
        let sign = if delta >= 0.0 { 1.0 } else { -1.0 };
        let (cx, cz) = {
            let (x, z) = h.to_world(0.0, sign * r);
            (px + x, pz + z)
        };
        let len = r * delta.abs() * std::f64::consts::PI / 180.0;
        let n = ((len * 2.0).ceil() as usize).max(2);
        let mut pts = Vec::with_capacity(n + 1);
        for k in 1..=n {
            let t = delta * k as f64 / n as f64;
            let ht = h.turned(t);
            let (x, z) = ht.to_world(0.0, -sign * r);
            pts.push((cx + x, cz + z));
        }
        self.road_through(&pts);
        let end = *pts.last().expect("points");
        (end, h.turned(delta))
    }

    /// A straight stretch of `len` blocks from the pen, `lateral(k)` blocks to the right of
    /// the line at step k (a connector's sideways jog). Returns the pen at its end. On the
    /// grid each cell is the pen's cell plus the offset, rounded (exactly as the route always
    /// laid its connectors).
    pub fn straight(&mut self, pen: Pen, len: i32, lateral: &dyn Fn(i32) -> f64) -> Pen {
        let ((px, pz), h) = pen;
        if h.on_grid() {
            let (bx, bz) = (px.floor(), pz.floor());
            let cells: Vec<(i32, i32)> = (1..=len)
                .map(|k| {
                    let (x, z) = h.to_world(f64::from(k), lateral(k));
                    ((bx + x).round() as i32, (bz + z).round() as i32)
                })
                .collect();
            self.push_road(&cells, &[]);
            return match cells.last() {
                Some(&(x, z)) => ((f64::from(x) + 0.5, f64::from(z) + 0.5), h),
                None => pen,
            };
        }
        let pts: Vec<(f64, f64)> = (1..=len)
            .map(|k| {
                let (x, z) = h.to_world(f64::from(k), lateral(k));
                (px + x, pz + z)
            })
            .collect();
        self.road_through(&pts);
        (pts.last().copied().unwrap_or((px, pz)), h)
    }

    /// The cell `along` blocks ahead of the pen and `lateral` to its right (exact on the
    /// grid).
    pub fn offset_cell(&self, pen: Pen, along: i32, lateral: f64) -> (i32, i32) {
        let ((px, pz), h) = pen;
        let (x, z) = h.to_world(f64::from(along), lateral);
        if h.on_grid() {
            (
                (px.floor() + x).round() as i32,
                (pz.floor() + z).round() as i32,
            )
        } else {
            ((px + x).floor() as i32, (pz + z).floor() as i32)
        }
    }

    /// Shifts everything so the footprint's min corner is at (0, 0): the offset applied, and
    /// the road's width and the room beside it at every road cell ([`fill_reach`]). `one_area`: the
    /// gaps are curves within one area, not the roads between two.
    pub fn finish(&mut self, one_area: bool) -> ((i32, i32), Vec<Reach>) {
        let xs = self
            .kids
            .iter()
            .map(|k| k.dx)
            .chain(self.road.iter().map(|c| c.0))
            .chain(self.corners.iter().map(|c| c.0));
        let zs = self
            .kids
            .iter()
            .map(|k| k.dz)
            .chain(self.road.iter().map(|c| c.1))
            .chain(self.corners.iter().map(|c| c.1));
        let (mx, mz) = (xs.min().unwrap_or(0), zs.min().unwrap_or(0));
        for k in &mut self.kids {
            k.dx -= mx;
            k.dz -= mz;
        }
        for c in self.road.iter_mut().chain(self.corners.iter_mut()) {
            c.0 -= mx;
            c.1 -= mz;
        }
        ((-mx, -mz), fill_reach(&self.reach, one_area))
    }

    /// The footprint (after [`Canvas::finish`]): width and depth.
    pub fn extent(&self) -> (i32, i32) {
        let w = self
            .kids
            .iter()
            .map(|k| k.dx + k.item.size.w)
            .chain(self.road.iter().map(|c| c.0 + 1))
            .chain(self.corners.iter().map(|c| c.0))
            .max()
            .unwrap_or(1);
        let d = self
            .kids
            .iter()
            .map(|k| k.dz + k.item.size.d)
            .chain(self.road.iter().map(|c| c.1 + 1))
            .chain(self.corners.iter().map(|c| c.1))
            .max()
            .unwrap_or(1);
        (w.max(1), d.max(1))
    }
}

/// A road's width and room with gaps: between the known values the room is linear and the width
/// changes in the middle ([`width::between`]); the ends keep the nearest. Between two decks of `one_area`
/// the road is a deck too; between two areas it is always ground.
pub fn fill_reach(r: &[Option<Reach>], one_area: bool) -> Vec<Reach> {
    let known: Vec<(usize, Reach)> = r
        .iter()
        .enumerate()
        .filter_map(|(i, v)| v.map(|v| (i, v)))
        .collect();
    if known.is_empty() {
        return vec![Reach::default(); r.len()];
    }
    let mut out = Vec::with_capacity(r.len());
    let mut j = 0;
    for i in 0..r.len() {
        while j + 1 < known.len() && known[j + 1].0 <= i {
            j += 1;
        }
        let (a, va) = known[j];
        let v = if i <= a || j + 1 == known.len() {
            va
        } else {
            let (b, vb) = known[j + 1];
            let t = (i - a) as f64 / (b - a) as f64;
            let lerp = |p: i32, q: i32| (f64::from(p) + t * f64::from(q - p)).round() as i32;
            Reach {
                left: lerp(va.left, vb.left),
                right: lerp(va.right, vb.right),
                width: width::between(va.width, vb.width, i - a, b - a),
                deck: if i == b {
                    vb.deck
                } else {
                    one_area && va.deck && vb.deck
                },
            }
        };
        out.push(v);
    }
    out
}
