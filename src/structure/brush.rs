//! Brushes: the low-level shapes buildings and `build` props are made of. Each writes into a
//! [`Blocks`] map in the local frame, reads its blocks from a [`Style`] (or is given one),
//! and weathers by the style's `wear` and `moss` with an rng keyed by position.

use std::collections::BTreeMap;

use super::{Blocks, Dir, Style, spot_rng, with_axis};
use crate::rng::Rng;

/// A roof shape.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum RoofShape {
    /// Two slopes meeting at a ridge along the longer side, with gable walls at the ends.
    Gable,
    /// A gable twice as steep: two blocks up for every one in (chapels, tall houses).
    Steep,
    /// Four slopes (a pyramid on a square).
    Hip,
    /// One slope, rising from the front to the back.
    Shed,
    /// A flat deck with a crenellated parapet.
    Flat,
    /// A cone, for round towers.
    Cone,
    /// A steep pyramid: what a `cone` roof is on a square body (a spire).
    Spire,
    /// No roof (an open top).
    None,
}

impl RoofShape {
    pub const NAMES: [&'static str; 7] = ["gable", "steep", "hip", "shed", "flat", "cone", "open"];

    pub fn parse(s: &str) -> Option<RoofShape> {
        Some(match s {
            "gable" => RoofShape::Gable,
            "steep" => RoofShape::Steep,
            "hip" => RoofShape::Hip,
            "shed" => RoofShape::Shed,
            "flat" => RoofShape::Flat,
            "cone" => RoofShape::Cone,
            "open" | "none" => RoofShape::None,
            _ => return None,
        })
    }

    /// Whether the roof sits over the walls' overhang (pitched roofs do; flat and none don't).
    pub fn overhangs(self) -> bool {
        matches!(
            self,
            RoofShape::Gable
                | RoofShape::Steep
                | RoofShape::Hip
                | RoofShape::Shed
                | RoofShape::Cone
                | RoofShape::Spire
        )
    }
}

/// A stairs block facing `f` (ascending towards `f`), right side up.
pub fn stairs(block: &str, f: Dir) -> String {
    format!("{block}[facing={},half=bottom]", f.name())
}

/// A stairs block facing `f`, upside down (for eaves and sills).
pub fn stairs_top(block: &str, f: Dir) -> String {
    format!("{block}[facing={},half=top]", f.name())
}

/// Fills the box between two corners (inclusive) with `block`. With `weather`, each block is
/// weathered by the style (more at the bottom row, where walls meet the ground).
#[allow(clippy::too_many_arguments)]
pub fn fill(
    b: &mut Blocks,
    from: (i32, i32, i32),
    to: (i32, i32, i32),
    block: &str,
    style: &Style,
    key: &Rng,
    weather: bool,
) {
    let (x0, x1) = (from.0.min(to.0), from.0.max(to.0));
    let (y0, y1) = (from.1.min(to.1), from.1.max(to.1));
    let (z0, z1) = (from.2.min(to.2), from.2.max(to.2));
    for y in y0..=y1 {
        for z in z0..=z1 {
            for x in x0..=x1 {
                let p = (x, y, z);
                if !weather {
                    b.set(p, block);
                    continue;
                }
                let e = if y == y0 { 1.0 } else { 0.5 };
                let mut r = spot_rng(key, p, "fill");
                match style.weather(block, e, y > y0 + 1, &mut r) {
                    Some(w) => b.set(p, w),
                    None => b.remove(p),
                }
            }
        }
    }
}

/// A wall run from `(x0, z0)` to `(x1, z1)` (a straight line along x or z; a rectangle if
/// both differ), `height` blocks up from `y`, weathered. Pillar blocks (logs) lie along the
/// run.
#[allow(clippy::too_many_arguments)]
pub fn wall(
    b: &mut Blocks,
    (x0, z0): (i32, i32),
    (x1, z1): (i32, i32),
    y: i32,
    height: i32,
    block: &str,
    style: &Style,
    key: &Rng,
) {
    let along = if x0 != x1 && z0 == z1 { "x" } else { "z" };
    let block = if height <= 1 {
        with_axis(block, along)
    } else {
        block.to_string()
    };
    fill(
        b,
        (x0, y, z0),
        (x1, y + height.max(1) - 1, z1),
        &block,
        style,
        key,
        true,
    );
}

/// A two-block door at `(x, y, z)` (its lower half), facing `f` (a door "facing north" opens
/// from the south side; written facing out of a building it sits flush with the wall's face).
pub fn door(b: &mut Blocks, (x, y, z): (i32, i32, i32), f: Dir, block: &str, hinge: &str) {
    let f = f.name();
    b.set(
        (x, y, z),
        format!("{block}[facing={f},half=lower,hinge={hinge},open=false]"),
    );
    b.set(
        (x, y + 1, z),
        format!("{block}[facing={f},half=upper,hinge={hinge},open=false]"),
    );
}

/// A roof over the rectangle `(x0, z0)`..=`(x1, z1)` (the eaves included), its lowest course
/// at `base`. `ridge_x`: a gable's ridge runs along x (else along z); `None` picks the longer
/// side. Returns the height of the roof's block over every column it covers (for gable walls
/// and chimneys).
#[allow(clippy::too_many_arguments)]
pub fn roof(
    b: &mut Blocks,
    shape: RoofShape,
    lo: (i32, i32),
    hi: (i32, i32),
    base: i32,
    ridge_x: Option<bool>,
    style: &Style,
    key: &Rng,
) -> BTreeMap<(i32, i32), i32> {
    roof_spans(b, shape, lo, hi, base, ridge_x, style, key)
        .into_iter()
        .map(|(c, (_, top))| (c, top))
        .collect()
}

/// [`roof`], returning the roof's span over every column it covers: its lowest and highest
/// block (a steep roof's courses are two blocks deep). Walls under a roof stop below the
/// lowest, so they never show through it.
#[allow(clippy::too_many_arguments)]
pub fn roof_spans(
    b: &mut Blocks,
    shape: RoofShape,
    (x0, z0): (i32, i32),
    (x1, z1): (i32, i32),
    base: i32,
    ridge_x: Option<bool>,
    style: &Style,
    key: &Rng,
) -> BTreeMap<(i32, i32), (i32, i32)> {
    let mut top: BTreeMap<(i32, i32), (i32, i32)> = BTreeMap::new();
    let (w, d) = (x1 - x0 + 1, z1 - z0 + 1);
    let ridge_x = ridge_x.unwrap_or(w >= d);
    let mut put = |b: &mut Blocks, x: i32, y: i32, z: i32, block: String, eave: bool| {
        let span = top.entry((x, z)).or_insert((y, y));
        *span = (span.0.min(y), span.1.max(y));
        let mut r = spot_rng(key, (x, y, z), "roof");
        // Eaves and edges weather more; the ridge holds longest.
        let e = if eave { 0.9 } else { 0.5 };
        if let Some(bl) = style.weather(&block, e, !eave, &mut r) {
            b.set((x, y, z), bl);
        }
    };
    match shape {
        RoofShape::None => {}
        RoofShape::Gable => {
            for z in z0..=z1 {
                for x in x0..=x1 {
                    // Distance from the two eaves, across the ridge.
                    let (lo, hi, v) = if ridge_x {
                        (z - z0, z1 - z, z)
                    } else {
                        (x - x0, x1 - x, x)
                    };
                    let _ = v;
                    let k = lo.min(hi);
                    let y = base + k;
                    let block = if lo == hi {
                        style.roof_full.clone()
                    } else if lo < hi {
                        stairs(&style.roof, if ridge_x { Dir::South } else { Dir::East })
                    } else {
                        stairs(&style.roof, if ridge_x { Dir::North } else { Dir::West })
                    };
                    put(b, x, y, z, block, k == 0);
                }
            }
        }
        RoofShape::Steep => {
            for z in z0..=z1 {
                for x in x0..=x1 {
                    let (lo, hi) = if ridge_x {
                        (z - z0, z1 - z)
                    } else {
                        (x - x0, x1 - x)
                    };
                    let k = lo.min(hi);
                    let y = base + 2 * k;
                    if lo == hi {
                        for yy in (y - 1).max(base)..=y {
                            put(b, x, yy, z, style.roof_full.clone(), false);
                        }
                        continue;
                    }
                    let f = match (lo < hi, ridge_x) {
                        (true, true) => Dir::South,
                        (false, true) => Dir::North,
                        (true, false) => Dir::East,
                        (false, false) => Dir::West,
                    };
                    if k > 0 {
                        put(b, x, y - 1, z, style.roof_full.clone(), false);
                    }
                    put(b, x, y, z, stairs(&style.roof, f), k == 0);
                }
            }
        }
        RoofShape::Hip | RoofShape::Spire => {
            let step = if shape == RoofShape::Spire { 2 } else { 1 };
            for z in z0..=z1 {
                for x in x0..=x1 {
                    let (dn, ds, dw, de) = (z - z0, z1 - z, x - x0, x1 - x);
                    let k = dn.min(ds).min(dw).min(de);
                    let ridge = (dn == ds && dn == k) || (dw == de && dw == k);
                    let block = if ridge {
                        style.roof_full.clone()
                    } else if dn == k {
                        stairs(&style.roof, Dir::South)
                    } else if ds == k {
                        stairs(&style.roof, Dir::North)
                    } else if dw == k {
                        stairs(&style.roof, Dir::East)
                    } else {
                        stairs(&style.roof, Dir::West)
                    };
                    let y = base + step * k;
                    if step == 2 && k > 0 {
                        put(b, x, y - 1, z, style.roof_full.clone(), false);
                    }
                    put(b, x, y, z, block, k == 0);
                }
            }
        }
        RoofShape::Shed => {
            // Gentle: one step up every row, from the front (low) to the back.
            for z in z0..=z1 {
                for x in x0..=x1 {
                    let k = z - z0;
                    put(
                        b,
                        x,
                        base + k,
                        z,
                        stairs(&style.roof, Dir::South),
                        k == 0 || z == z1 || x == x0 || x == x1,
                    );
                }
            }
        }
        RoofShape::Flat => {
            // A deck one course up, a parapet ring with merlons on every other block.
            for z in z0..=z1 {
                for x in x0..=x1 {
                    let edge = x == x0 || x == x1 || z == z0 || z == z1;
                    if edge {
                        put(b, x, base, z, style.stone.clone(), true);
                        if (x + z) % 2 == 0 {
                            put(b, x, base + 1, z, style.stone.clone(), true);
                        }
                    } else {
                        put(b, x, base, z, style.stone_slab.clone(), false);
                    }
                }
            }
        }
        RoofShape::Cone => {
            // Rings stepping in by one block per course; in half blocks around the middle.
            let (cx2, cz2) = (x0 + x1, z0 + z1);
            let r2 = (x1 - x0).min(z1 - z0) + 1; // the diameter, in half-block units of radius
            for z in z0..=z1 {
                for x in x0..=x1 {
                    let (vx, vz) = (2 * x - cx2, 2 * z - cz2);
                    let dist = f64::from(vx * vx + vz * vz).sqrt();
                    if dist > f64::from(r2) + 0.5 {
                        continue;
                    }
                    let k = ((f64::from(r2) - dist) / 2.0).floor() as i32;
                    let block = if vx == 0 && vz == 0 || (vx.abs() <= 1 && vz.abs() <= 1) {
                        style.roof_full.clone()
                    } else if vx.abs() > vz.abs() {
                        stairs(&style.roof, if vx < 0 { Dir::East } else { Dir::West })
                    } else {
                        stairs(&style.roof, if vz < 0 { Dir::South } else { Dir::North })
                    };
                    put(b, x, base + k, z, block, k == 0);
                }
            }
        }
    }
    top
}
