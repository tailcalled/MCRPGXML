//! Laying out landforms (the native terrain features, `crate::terrain::features`).
//!
//! A landform is a container: its children stand on its top. It is measured like a packed
//! container plus a margin of [`MARGIN`] blocks all round (so nothing stands at the very edge
//! of the top), and at least its `size`. A landform around an area (`<marsh><area>`) adds
//! nothing: it is the area's wrapper, and the map lays the area out along its route as usual.
//! Childless ones: area-wide landforms (`shore`, `marsh`, `ridge`) take no space (they shape
//! the area they are in); a `river` is a thin strip laid across the road; the others
//! take their `size` beside the road.
//!
//! **Skirts** (terrain v7): a hill's or a mountain's slope takes room beyond its top
//! ([`features::skirt`]), and that room is part of its footprint, so what stands beside it
//! (a sibling along the road) never lands on its flank by accident. A child placed there on
//! purpose says `at="slope"`: it stands in the skirt, on the natural slope, facing downhill.
//! A hill holding a cluster (a village) gets an **access road** from the cluster's entrance
//! down its front skirt (toward the road): a [`Paving`] marked `access`, which the area joins
//! to its road (`route::join_access_roads`) and the terrain lays as a road with the road's
//! slope rules.

use super::pack::Occupancy;
use super::{Item, Kid, Measurer, Size3, Thing, pack, route};
use crate::expand::Instance;
use crate::rng::Rng;
use crate::structure::paving::Paving;
use crate::terrain::features::{self, Form};
use crate::world::Turn;

/// Blocks of top around a landform's children.
pub const MARGIN: i32 = 2;
/// Banks on each side of a river's water, along the road.
pub const BANKS: i32 = 2;
/// Blocks of road per block of climb on an access road (the main road's limit).
const RUN: i32 = crate::terrain::profile::RUN;
/// Free blocks beside an access road's edge (nothing on the slope stands on it).
const ACCESS_CLEAR: i32 = 2;

/// Whether a native element offers `at="slope"` (it has a skirt).
pub fn has_slope(native: &str) -> bool {
    form(native).is_some_and(|f| matches!(f, Form::Plateau | Form::Peak))
}

/// How far a landform rises above the land round it, as written (a hill's `rise`, a
/// mountain's `height` less the ordinary land's 3 above the sea).
fn nominal_rise(m: &Measurer<'_>, inst: &Instance, form: Form) -> i32 {
    match form {
        Form::Plateau => m.attrs.int(inst, "rise").unwrap_or(10),
        Form::Peak => {
            m.attrs.int(inst, "height").unwrap_or(40) - (features::LAND - features::SEA_LEVEL)
        }
        _ => 0,
    }
}

/// The items a landform contributes to its parent's layout.
pub(super) fn items<'t>(m: &mut Measurer<'_>, inst: &'t Instance, form: Form) -> Vec<Item<'t>> {
    let kids = m.children_items(inst);
    let size = m.attrs.size(inst);
    let skirt = features::skirt(form, nominal_rise(m, inst, form));
    if kids.is_empty() {
        if form.area_wide() {
            return Vec::new();
        }
        let (w, d) = if form == Form::Channel {
            // Written across (along z), so turning it to cross the road gives its width in x.
            let width = m.attrs.int(inst, "width").unwrap_or(5).clamp(1, 32);
            (1, width + 2 * BANKS)
        } else {
            size.unwrap_or(form.default_size())
        };
        let mut item = Item::container(inst, Thing::Container, Vec::new());
        item.size = Size3 {
            w: w.max(1) + 2 * skirt,
            h: 1,
            d: d.max(1) + 2 * skirt,
        };
        item.y0 = 0;
        return vec![item];
    }
    // Around an area: a pure wrapper.
    if let [only] = kids.as_slice()
        && !route::item_road(only).is_empty()
    {
        let road_z = only.road_z;
        let mut item = Item::container(
            inst,
            Thing::Container,
            vec![Kid {
                dx: 0,
                dy: 0,
                dz: 0,
                item: kids.into_iter().next().expect("one"),
            }],
        );
        item.road_z = road_z;
        return vec![item];
    }
    // On the flank (`at="slope"`), placed in the skirt below; the rest on the top.
    let (slope, top): (Vec<Item<'t>>, Vec<Item<'t>>) = if skirt > 0 {
        kids.into_iter()
            .partition(|k| m.placement(k, "at").as_deref() == Some("slope"))
    } else {
        (Vec::new(), kids)
    };
    // Children on its top: packed, with a margin, at least `size`.
    let (mut kids, mut s, y0) = if top.is_empty() {
        let (w, d) = size.unwrap_or(form.default_size());
        (Vec::new(), Size3 { w, h: 1, d }, 0)
    } else {
        let packed = m.two_pass(inst, top, |m, kids| m.arrange(inst, "pack", kids));
        let kids = packed.kids;
        let (s, y0) = pack::bounds_of(&kids);
        (kids, s, y0)
    };
    let (want_w, want_d) = size.unwrap_or((0, 0));
    let pad = if kids.is_empty() { 0 } else { MARGIN };
    let (gw, gd) = (
        (want_w - s.w - 2 * pad).max(0),
        (want_d - s.d - 2 * pad).max(0),
    );
    for k in &mut kids {
        k.dx += pad + gw / 2 + skirt;
        k.dz += pad + gd / 2 + skirt;
    }
    s.w += 2 * pad + gw;
    s.d += 2 * pad + gd;
    let (tw, td) = (s.w, s.d);
    let (w, d) = (tw + 2 * skirt, td + 2 * skirt);
    // The access road: from a cluster's entrance on the top down the front skirt.
    let road = m.road_width(inst);
    let gate = kids.iter().find_map(|k| entrance(&k.item, (k.dx, k.dz)));
    let access = gate.map(|e| {
        let mut rng = m.rng.fork_path(inst.path.segments()).fork("access");
        // (Its end reaches the village's street, which goes on from there.)
        let at = (e.at.0, e.at.1 - road.paved);
        access_road(&mut rng, at, w, nominal_rise(m, inst, form), road.bed)
    });
    // The flank: what stands there on purpose, round the top, clear of the access road.
    let mut occ = Occupancy::new(w, d);
    occ.mark(skirt, skirt, tw, td);
    if let Some(cells) = &access {
        for &(x, z) in cells {
            let clear = road.bed + ACCESS_CLEAR;
            occ.mark(x - clear, z - clear, 2 * clear + 1, 2 * clear + 1);
        }
    }
    let mut rng = m.rng.fork_path(inst.path.segments()).fork("slope");
    let mid = (skirt * 2 / 5).max(1);
    for item in slope {
        // Somewhere round the top, halfway down the slope: a side picked at random, a place
        // along it at random (the front, toward the road, a little more often).
        let side = [0, 0, 1, 2, 3][rng.below(5) as usize];
        let t = rng.range_i32(0, 1000);
        let along = |len: i32| (len * t / 1000).max(0);
        let (tx, tz, auto) = match side {
            0 => (skirt + along(tw), skirt - mid, Turn::NONE),
            1 => (skirt - mid, skirt + along(td), Turn::CCW),
            2 => (skirt + tw - 1 + mid, skirt + along(td), Turn::CW),
            _ => (skirt + along(tw), skirt + td - 1 + mid, Turn::HALF),
        };
        let turn = m.facing(&item, auto);
        let item = item.turned(turn);
        let (iw, id) = (item.size.w, item.size.d);
        let Some((x, z)) = occ.nearest_spot(tx - iw / 2, tz - id / 2, iw, id, 1) else {
            m.diags.push(
                crate::syntax::diag::Diagnostic::error(
                    item.inst.span,
                    format!("`at=\"slope\"`: no room left on the slope of this `{}`", inst.tag),
                )
                .note("give it a larger `rise` (its slope grows with it) or fewer things on its flank"),
            );
            continue;
        };
        occ.mark(x, z, iw, id);
        kids.push(Kid {
            dx: x,
            dy: 0,
            dz: z,
            item,
        });
    }
    if let Some(cells) = access {
        kids.push(Kid {
            dx: 0,
            dy: 0,
            dz: 0,
            item: Item::paving(
                inst,
                inst.path.child("access"),
                Paving::path((w, d), cells, Some(road), road.beside()),
            ),
        });
    }
    let mut item = Item::container(inst, Thing::Container, kids);
    item.size = Size3 {
        w,
        h: item.size.h.max(s.h),
        d,
    };
    item.y0 = item.y0.min(y0);
    vec![item]
}

/// Where a village is entered.
pub(super) struct Entrance<'t> {
    /// Where its street starts, at its front edge.
    pub at: (i32, i32),
    /// The way out of it.
    pub out: (i32, i32),
    /// The cluster.
    pub inst: &'t Instance,
}

/// Where the first cluster in an item at `o` is entered.
pub(super) fn entrance<'t>(item: &Item<'t>, o: (i32, i32)) -> Option<Entrance<'t>> {
    fn walk<'t>(item: &Item<'t>, o: (i32, i32), out: &mut Option<Entrance<'t>>) {
        if out.is_some() {
            return;
        }
        if let Thing::Paving(pv) = &item.thing
            && let Some(street) = pv.lines.first()
        {
            let frame = crate::world::Frame::new(
                crate::world::BlockPos::new(o.0, 0, o.1),
                item.turn,
                pv.size,
            );
            let Some(&(x, z)) = street.points.first() else {
                return;
            };
            let at = frame.column(x, z);
            let ahead = frame.column(x, z - 1);
            *out = Some(Entrance {
                at,
                out: (ahead.0 - at.0, ahead.1 - at.1),
                inst: item.inst,
            });
            return;
        }
        // (A reactive `{% if %}`'s hidden cases too: the terrain is laid once, so a village
        // that appears later is reached by its access road from the start.)
        for k in item.kids.iter().chain(item.cases.iter().flatten()) {
            walk(&k.item, (o.0 + k.dx, o.1 + k.dz), out);
        }
    }
    let mut out = None;
    walk(item, o, &mut out);
    out
}

/// The access road's cells, from the gate down to the landform's front edge (z = 0), in order
/// and 4-connected: a few blocks straight out of the gate, then winding down the skirt, across
/// the slope one way and back the other (bends every ten rows or so, keyed by the landform's
/// path), `bed` blocks of road bed on each side of them. The bends are as wide as the climb needs ([`RUN`] blocks of road per block, and a
/// third more to spare, so the road can follow the slope instead of cutting into it); where
/// they would double back too sharply for that, the whole road slants across the slope too.
fn access_road(rng: &mut Rng, gate: (i32, i32), w: i32, rise: i32, bed: i32) -> Vec<(i32, i32)> {
    let (gx, gz) = gate;
    let out = 3.min(gz);
    // For the rise and the top's swell.
    let need = ((RUN + 1) * (rise + 2) + 2) as usize;
    let rows = gz - out;
    let edge = EDGE_ROOM + f64::from(bed);
    let bends = match (rows + BEND_ROWS / 2) / BEND_ROWS {
        // (A short slope still has one each way.)
        0 | 1 if rows >= BEND_ROWS => 2,
        n => n,
    };
    // Each bend's reach, as a share of the widest (never the same twice), by turns left and
    // right; the last point, at the foot, is nearer the middle.
    let first = if rng.chance(0.5) { 1.0 } else { -1.0 };
    let swings: Vec<f64> = (1..=bends)
        .map(|i| {
            let side = if i % 2 == 1 { first } else { -first };
            let reach = rng.range_f64(0.65, 1.0);
            side * if i == bends && bends > 1 {
                0.5 * reach
            } else {
                reach
            }
        })
        .collect();
    // Slanting, it drifts toward the side with more room.
    let drift = if gx < w / 2 { 1.0 } else { -1.0 };
    let line = |swing: f64, slant: f64| -> Vec<(i32, i32)> {
        let at = |i: usize| -> f64 {
            let t = i as f64 / swings.len().max(1) as f64;
            let bend = if i == 0 { 0.0 } else { swings[i - 1] };
            (f64::from(gx) + bend * swing + drift * slant * t)
                .clamp(edge, (f64::from(w - 1) - edge).max(edge))
        };
        let mut cells: Vec<(i32, i32)> = (gz - out..=gz).rev().map(|z| (gx, z)).collect();
        let mut x = gx;
        for s in 1..=rows {
            let z = gz - out - s;
            let t = f64::from(s) * swings.len() as f64 / f64::from(rows);
            let i = (t as usize).min(swings.len().saturating_sub(1));
            let f = t - i as f64;
            let to = if swings.is_empty() {
                gx
            } else {
                let ease = f * f * (3.0 - 2.0 * f);
                (at(i) + (at(i + 1) - at(i)) * ease).round() as i32
            };
            cells.push((x, z));
            while x != to {
                x += (to - x).signum();
                cells.push((x, z));
            }
        }
        cells
    };
    // The widest bends that are still bends (across at most about two blocks per row).
    let widest = 0.6 * f64::from(BEND_ROWS);
    let mut best = line(MIN_SWING, 0.0);
    for k in 1..=64 {
        if best.len() >= need {
            break;
        }
        let swing = (MIN_SWING + 0.5 * f64::from(k)).min(widest);
        let slant = (MIN_SWING + 0.5 * f64::from(k) - widest).max(0.0) * 2.0;
        best = line(swing, slant);
    }
    best
}

/// Rows of slope per bend of an access road, about.
const BEND_ROWS: i32 = 10;
/// The least an access road's bends swing to either side.
const MIN_SWING: f64 = 6.0;
/// An access road's edge keeps this far from its landform's sides.
const EDGE_ROOM: f64 = 2.0;

/// Whether a native element is a landform.
pub fn form(native: &str) -> Option<Form> {
    features::form(native)
}
