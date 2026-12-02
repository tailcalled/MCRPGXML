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

use std::rc::Rc;

use super::pack::Occupancy;
use super::{Item, Kid, Measurer, Size3, Thing, pack, route};
use crate::expand::Instance;
use crate::structure::paving::{Enclosure, Paving};
use crate::terrain::features::{self, Form};
use crate::world::Turn;

/// Blocks of top around a landform's children.
pub const MARGIN: i32 = 2;
/// Banks on each side of a river's water, along the road.
pub const BANKS: i32 = 2;
/// Blocks of road per block of climb on an access road (the main road's limit).
const RUN: i32 = crate::terrain::profile::RUN;
/// Free blocks either side of an access road (nothing on the slope stands on it).
const ACCESS_CLEAR: i32 = 3;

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
    let access =
        entrance(&kids).map(|gate| access_road(gate, (w, d), skirt, nominal_rise(m, inst, form)));
    // The flank: what stands there on purpose, round the top, clear of the access road.
    let mut occ = Occupancy::new(w, d);
    occ.mark(skirt, skirt, tw, td);
    if let Some(cells) = &access {
        for &(x, z) in cells {
            occ.mark(
                x - ACCESS_CLEAR,
                z - ACCESS_CLEAR,
                2 * ACCESS_CLEAR + 1,
                2 * ACCESS_CLEAR + 1,
            );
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
            item: Item {
                inst,
                path: inst.path.child("access"),
                thing: Thing::Paving(Rc::new(Paving {
                    size: (w, d),
                    streets: cells,
                    enclosure: Enclosure::None,
                    ring: Vec::new(),
                    access: true,
                })),
                size: Size3 { w, h: 3, d },
                y0: -1,
                kids: Vec::new(),
                road_z: None,
                road: Vec::new(),
                reach: Vec::new(),
                stand_in: false,
                turn: Turn::NONE,
                loose: false,
                at_owner: None,
                defaults: Vec::new(),
                cases: Vec::new(),
            },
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

/// Where a cluster among `kids` (on a landform's top) is entered: the middle of its streets'
/// front row (the entrance street runs out to the cluster's front edge, toward the road).
fn entrance(kids: &[Kid<'_>]) -> Option<(i32, i32)> {
    fn walk(item: &Item<'_>, o: (i32, i32), out: &mut Option<(i32, i32)>) {
        if out.is_some() {
            return;
        }
        // (A cluster's streets: the only paving on a landform's top.)
        if let Thing::Paving(pv) = &item.thing
            && !pv.access
        {
            let frame = crate::world::Frame::new(
                crate::world::BlockPos::new(o.0, 0, o.1),
                item.turn,
                pv.size,
            );
            let cells: Vec<(i32, i32)> = pv
                .streets
                .iter()
                .map(|&(x, z)| frame.column(x, z))
                .collect();
            let Some(front) = cells.iter().map(|c| c.1).min() else {
                return;
            };
            let mut xs: Vec<i32> = cells.iter().filter(|c| c.1 == front).map(|c| c.0).collect();
            xs.sort_unstable();
            *out = Some((xs[xs.len() / 2], front));
            return;
        }
        // (A reactive `{% if %}`'s hidden cases too: the terrain is laid once, so a village
        // that appears later is reached by its access road from the start.)
        for k in item.kids.iter().chain(item.cases.iter().flatten()) {
            walk(&k.item, (o.0 + k.dx, o.1 + k.dz), out);
        }
    }
    let mut out = None;
    for k in kids {
        walk(&k.item, (k.dx, k.dz), &mut out);
    }
    out
}

/// The access road's cells, from the gate down to the landform's front edge (z = 0), in
/// order: a few blocks straight out of the gate, then on down the skirt, slanting across it
/// where going straight down would be steeper than the road's limit (a block of climb per
/// [`RUN`] of road, for about the rise and the top's swell).
fn access_road(gate: (i32, i32), (w, _d): (i32, i32), _skirt: i32, rise: i32) -> Vec<(i32, i32)> {
    let (gx, gz) = gate;
    let straight_out = 3.min(gz);
    // Climb to the main road: the rise and a little more for the top's swell; the road
    // passes a few blocks beyond the front edge.
    // (A third more than the limit needs, so it can follow the slope partly instead of
    // cutting straight into it.)
    let need = (RUN + 1) * (rise + 2) + 2;
    let down = gz - straight_out + 3;
    // (Steps along a slant count across and along: the terrain grades it cell by cell.)
    let off = (need - down).max(0);
    // Slant toward the side with more room.
    let ex = if gx < w / 2 { gx + off } else { gx - off }.clamp(2, (w - 3).max(2));
    let mut cells = Vec::new();
    for z in (gz - straight_out..=gz).rev() {
        cells.push((gx, z));
    }
    let (x0, z0) = (gx, gz - straight_out);
    let steps = (z0.abs()).max((ex - x0).abs()).max(1);
    for s in 1..=steps {
        let x = x0 + ((ex - x0) * s + steps.signum() * steps / 2) / steps;
        let z = z0 + (0 - z0) * s / steps;
        let last = *cells.last().expect("one");
        if last != (x, z) {
            // 4-connected: a diagonal step fills its corner.
            if last.0 != x && last.1 != z {
                cells.push((x, last.1));
            }
            cells.push((x, z));
        }
    }
    cells
}

/// Whether a native element is a landform.
pub fn form(native: &str) -> Option<Form> {
    features::form(native)
}
