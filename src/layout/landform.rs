//! Laying out landforms (the native terrain features, `crate::terrain::features`).
//!
//! A landform is a container: its children stand on its top. It is measured like a packed
//! container plus a margin of [`MARGIN`] blocks all round (so nothing stands at the very edge
//! of the top), and at least its `size`. A landform around an area (`<wetland><area>`) adds
//! nothing: it is the area's wrapper, and the map lays the area out along its route as usual.
//! Childless ones: area-wide landforms (`sea`, `wetland`, `ridge`) take no space (they shape
//! the area they are in); a `channel` (a river) is a thin strip laid across the road; the others
//! take their `size` beside the road.

use super::{Item, Kid, Measurer, Size3, Thing, pack, route};
use crate::expand::Instance;
use crate::terrain::features::{self, Form};

/// Blocks of top around a landform's children.
pub const MARGIN: i32 = 2;
/// Banks on each side of a river's water, along the road.
pub const BANKS: i32 = 2;

/// The items a landform contributes to its parent's layout.
pub(super) fn items<'t>(m: &mut Measurer<'_>, inst: &'t Instance, form: Form) -> Vec<Item<'t>> {
    let kids = m.children_items(inst);
    let size = m.attrs.size(inst);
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
            w: w.max(1),
            h: 1,
            d: d.max(1),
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
    // Children on its top: packed, with a margin, at least `size`.
    let packed = m.two_pass(inst, kids, |m, kids| m.arrange(inst, "pack", kids));
    let mut kids = packed.kids;
    let (mut s, y0) = pack::bounds_of(&kids);
    let (want_w, want_d) = size.unwrap_or((0, 0));
    let (gw, gd) = (
        (want_w - s.w - 2 * MARGIN).max(0),
        (want_d - s.d - 2 * MARGIN).max(0),
    );
    for k in &mut kids {
        k.dx += MARGIN + gw / 2;
        k.dz += MARGIN + gd / 2;
    }
    s.w += 2 * MARGIN + gw;
    s.d += 2 * MARGIN + gd;
    let mut item = Item::container(inst, Thing::Container, kids);
    item.size = Size3 {
        w: s.w,
        h: s.h,
        d: s.d,
    };
    item.y0 = y0;
    vec![item]
}

/// Whether a native element is a landform.
pub fn form(native: &str) -> Option<Form> {
    features::form(native)
}
