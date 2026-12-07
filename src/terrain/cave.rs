//! Underground: the local 3D pass of docs/proposals/terrain.md (§3.6). Volumes are carved on
//! top of the heightfield, and the heightfield makes room for them.
//!
//! An `<area underground>` (`features::Underground`) runs its road inside the mountain between
//! two mouths. This module plans what is carved there, per column one span of air above a
//! floor (everything underground is at about the road's level):
//!
//! - the **tunnel** along the road: 5 to 7 wide and 4 to 6 high, its sides and corners
//!   ragged by noise (a vault, not a box);
//! - a **room** for everything standing along it (`SiteIn::room`): its footprint, up to its
//!   highest block. A building's walls meet the rock; a `cave="worked"` site gets dressed walls
//!   (`palette.wall`) and vault (`palette.stone`); others hewn rock, a little larger than the
//!   footprint, its ceiling lumpy;
//! - **side passages**: an area inside the underground area (the hall's side chambers) is a
//!   passage along its own road, joined to what it leads off by a straight passage.
//!
//! The land above must cover it all ([`cover`]): the mountain is raised over every carved
//! column to at least [`COVER`] blocks above its air, rising from the carved space in a steep,
//! rough cone that blends into the mountains around, and notched for the road outside each
//! mouth (a cutting that leads to the opening in the cliff). Painting carves the air, dresses
//! the walls and lays the road on the tunnel's floor (`paint.rs`).

use crate::expand::Value;
use crate::layout::{Attrs, Placed, ROAD_HALF, Reach, Thing};

use super::features::Underground;
use super::grid::{Grid, lerp, smoothstep};
use super::noise;
use super::shape::{NO_WATER, RoadDist};

/// Solid blocks at least over every carved space (the surface is at least this far above
/// the highest air).
pub const COVER: i32 = 4;
/// The half-width of an ordinary road's tunnel beside the centre line (before noise); a wider
/// bed's is as much wider.
const TUNNEL_HALF: i32 = 2;
/// Where the tunnel meets a dressed room or a building, it is at most this far from the road's
/// centre line on either side (7 wide), whatever the bed: their own doorways are framed for a
/// passage that wide, and a wider one would run round the frame.
pub const DOOR_HALF: i32 = 3;
/// How far from such a room's footprint the tunnel keeps to [`DOOR_HALF`].
const DOOR_LEAD: i32 = 2;
/// How steeply the land falls away from what must cover a carved space (blocks per block).
const CONE: f32 = 2.2;
/// Extra height of the cone over the minimum cover (noise takes some of it away).
const CONE_EXTRA: f32 = 4.0;
/// The cutting before a mouth: its walls rise this steeply beside the road.
const CUT: f32 = 1.1;
/// Beside a mouth the cutting's sides stand this much higher (the face the portal is set in).
const FACE: f32 = 9.0;
/// The longest side passage joining a side area to what it leads off.
const MAX_PASSAGE: i32 = 120;
/// The mountain over an underground stretch starts this far before each mouth, along the
/// road (`shape`'s mountain target; the road climbs into it in a cutting).
pub const MOUNTAIN_LEAD: i32 = 16;
/// The farthest a building inside a mountain may stand from its road's centre line and still
/// get a forecourt carved to it (further beside a wider bed).
const FORECOURT: i32 = 10;

/// What a site standing underground needs carved.
#[derive(Clone, Debug)]
pub struct Room {
    /// Blocks above the stand level its highest block reaches.
    pub top: i32,
    /// Dressed walls: `(wall, ceiling)` blocks (`palette.wall`, `palette.stone`), for a site
    /// whose inherited `cave` is `worked`; else hewn rock.
    pub worked: Option<(String, String)>,
    /// A building: the rock meets its walls (nothing is carved around it).
    pub building: bool,
}

impl Room {
    pub(crate) fn of(p: &Placed<'_>, attrs: &Attrs<'_>, top: i32) -> Room {
        let prop = |name: &str| p.inst.prop(name).map(|v| attrs.initial.value(&v.value));
        let text = |v: Option<Value>| match v {
            Some(Value::Id { id, .. } | Value::Text(id)) => Some(id),
            Some(Value::Enum { variant, .. }) => Some(variant),
            _ => None,
        };
        let worked = (text(prop("cave")).as_deref() == Some("worked")).then(|| {
            (
                text(prop("palette.wall")).unwrap_or_else(|| "stone_bricks".into()),
                text(prop("palette.stone")).unwrap_or_else(|| "stone_bricks".into()),
            )
        });
        fn shell(p: &Placed<'_>, depth: u32) -> bool {
            matches!(p.thing, Thing::Shell(_))
                || (depth < 3 && p.children.iter().any(|c| shell(c, depth + 1)))
        }
        Room {
            top: top.max(2),
            worked,
            building: shell(p, 0),
        }
    }
}

/// One carved column: air from `floor + 1` to `top`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Cell {
    /// The solid block under the air (players stand on it), or [`NO_WATER`]: not carved.
    pub floor: i32,
    /// The highest block of air.
    pub top: i32,
    /// 0: hewn rock; `k + 1`: dressed with [`Caves::styles`]`[k]`.
    pub style: u8,
    /// The road runs here (painted on the floor, with a slab on a half step).
    pub road: bool,
    pub slab: bool,
}

impl Cell {
    pub const NONE: Cell = Cell {
        floor: NO_WATER,
        top: NO_WATER,
        style: 0,
        road: false,
        slab: false,
    };

    pub fn carved(&self) -> bool {
        self.floor != NO_WATER
    }

    /// Where a player's feet are on this floor.
    pub fn feet(&self) -> i32 {
        self.floor + 1 + i32::from(self.slab)
    }
}

/// Everything carved underground in a map.
#[derive(Clone, Debug)]
pub struct Caves {
    pub cells: Grid<Cell>,
    /// Dressed walls: `(wall, ceiling)` blocks.
    pub styles: Vec<(String, String)>,
    /// Each underground stretch of road, as route indices: `(k_in, k_out)` (its mouths).
    pub stretches_k: Vec<(usize, usize)>,
}

impl Caves {
    /// None carved (a map without underground areas).
    pub fn none<T: Copy>(like: &Grid<T>) -> Caves {
        Caves {
            cells: like.like(Cell::NONE),
            styles: Vec::new(),
            stretches_k: Vec::new(),
        }
    }

    /// The carved column at `i`, if any.
    pub fn at(&self, i: usize) -> Option<Cell> {
        Some(self.cells.v[i]).filter(Cell::carved)
    }

    /// Whether route point k runs inside a mountain.
    pub fn under_k(&self, k: usize) -> bool {
        self.stretches_k.iter().any(|&(a, b)| (a..=b).contains(&k))
    }

    /// Whether route point k is under a mountain over an underground stretch, its foot
    /// included ([`MOUNTAIN_LEAD`] points before each mouth).
    pub fn mountain_k(&self, k: usize) -> bool {
        let lead = MOUNTAIN_LEAD as usize;
        self.stretches_k
            .iter()
            .any(|&(a, b)| k + lead >= a && k <= b + lead)
    }

    /// Whether a block is carved air.
    pub fn is_air(&self, x: i32, y: i32, z: i32) -> bool {
        self.cells
            .get(x, z)
            .is_some_and(|c| c.carved() && y > c.floor && y <= c.top)
    }
}

/// A site's footprint and room, as the plan needs it.
pub struct Site<'a> {
    pub min: (i32, i32),
    pub max: (i32, i32),
    pub room: &'a Room,
}

/// The road's frame at a point: the unit step along it, snapped to the block grid (an
/// underground road may run any way since terrain v8; what is carved square to it is carved
/// square to the grid direction nearest it, as a river's course and a sea stack's bridge).
pub fn grid_step(route: &[(i32, i32, i32)], k: usize) -> (i32, i32) {
    let n = route.len();
    let (a, b) = (route[k.saturating_sub(4)], route[(k + 4).min(n - 1)]);
    let (dx, dz) = (b.0 - a.0, b.1 - a.1);
    if dx.abs() >= dz.abs() {
        (if dx < 0 { -1 } else { 1 }, 0)
    } else {
        (0, dz.signum())
    }
}

/// Plans the carved spaces. `route` is the road: (x, z, surface in half blocks), `widths` how
/// wide it is at each point, `main` each column's distance from it.
pub fn plan<T: Copy>(
    like: &Grid<T>,
    unders: &[Underground],
    sites: &[Site<'_>],
    route: &[(i32, i32, i32)],
    widths: &[Reach],
    main: &RoadDist,
    seed: u64,
) -> Caves {
    let (near, dr) = (&main.near, &main.bed);
    let mut caves = Caves::none(like);
    if unders.is_empty() || route.is_empty() {
        return caves;
    }
    caves.stretches_k = unders.iter().map(|u| (u.k_in, u.k_out)).collect();
    let n = route.len();
    // The route point nearest a column (the road abreast of it, whichever way it runs), and
    // the road's surface there.
    let k_at = |x: i32, z: i32| -> usize {
        near.get(x, z)
            .filter(|&k| k >= 0)
            .map_or(0, |k| (k as usize).min(n - 1))
    };
    // How many blocks wider than an ordinary road's the bed is on each side.
    let wider = |k: usize| widths.get(k).map_or(0, |r| r.width.bed - ROAD_HALF);
    let surface_at = |x: i32, z: i32| -> i32 { route[k_at(x, z)].2.div_euclid(2) };
    // Whether a column is between the mouths of some stretch (abreast of its road there).
    let inside = |x: i32, z: i32| -> bool {
        let k = k_at(x, z);
        unders.iter().any(|u| u.holds_k(k))
    };
    let k_wall = noise::sub(seed, "cave-wall");
    let k_roof = noise::sub(seed, "cave-roof");
    let carve = |cells: &mut Grid<Cell>, x: i32, z: i32, c: Cell, over: bool| {
        if let Some(i) = cells.idx(x, z) {
            let old = cells.v[i];
            if !old.carved() || over {
                let top = if old.carved() && old.floor == c.floor {
                    old.top.max(c.top)
                } else {
                    c.top
                };
                cells.v[i] = Cell { top, ..c };
            } else if old.floor == c.floor && c.top > old.top {
                cells.v[i].top = c.top;
            }
        }
    };

    // Whether a column is next to a dressed room or a building (whose own walls frame the
    // doorways the tunnel comes in by).
    let framed: Vec<((i32, i32), (i32, i32))> = sites
        .iter()
        .filter(|s| s.room.worked.is_some() || s.room.building)
        .map(|s| (s.min, s.max))
        .collect();
    let at_door = |x: i32, z: i32| {
        framed.iter().any(|&(lo, hi)| {
            (lo.0 - DOOR_LEAD..=hi.0 + DOOR_LEAD).contains(&x)
                && (lo.1 - DOOR_LEAD..=hi.1 + DOOR_LEAD).contains(&z)
        })
    };

    // The tunnel along the road: a ragged vault, carved across the road from each point of
    // the stretch (each column from the point nearest it, at its distance from the road).
    // Next to a dressed room or a building it is no wider than their doorways ([`DOOR_HALF`]).
    let reach = TUNNEL_HALF + 1;
    for u in unders {
        let (a, b) = (u.k_in.min(n - 1), u.k_out.min(n - 1));
        let xs = route[a..=b].iter().map(|r| r.0);
        let zs = route[a..=b].iter().map(|r| r.1);
        let (x0, x1) = (xs.clone().min().unwrap_or(0), xs.max().unwrap_or(0));
        let (z0, z1) = (zs.clone().min().unwrap_or(0), zs.max().unwrap_or(0));
        let most = reach + (a..=b).map(wider).max().unwrap_or(0).max(0);
        for z in z0 - most..=z1 + most {
            for x in x0 - most..=x1 + most {
                let Some(i) = dr.idx(x, z) else { continue };
                let k = near.v[i];
                if k < a as i32 || k > b as i32 {
                    continue;
                }
                let off = dr.v[i].round() as i32;
                if off > reach {
                    continue;
                }
                let half = route[k as usize].2;
                let floor = half.div_euclid(2);
                let slab = half.rem_euclid(2) == 1;
                let (fx, fz) = (x as f32, z as f32);
                let w = TUNNEL_HALF + i32::from(noise::fbm(k_wall, fx, fz, 6.0, 2) > 0.2);
                if off > w || (off + wider(k as usize).max(0) > DOOR_HALF && at_door(x, z)) {
                    continue;
                }
                let r = noise::fbm(k_roof, fx, fz, 5.0, 2);
                let mut height = 5 + i32::from(r > 0.25);
                if off == w {
                    height -= 2;
                } else if off == w - 1 {
                    height -= 1;
                }
                let road = main.paved.v[i].round() as i32 <= ROAD_HALF;
                let c = Cell {
                    floor,
                    top: floor + height.max(3) + i32::from(slab),
                    style: 0,
                    road,
                    slab: slab && road,
                };
                carve(&mut caves.cells, x, z, c, false);
            }
        }
    }

    // Rooms for what stands along it.
    for s in sites {
        let floor = surface_at((s.min.0 + s.max.0) / 2, (s.min.1 + s.max.1) / 2);
        let top = floor + 1 + s.room.top;
        let style = match &s.room.worked {
            Some(st) => {
                let k = match caves.styles.iter().position(|o| o == st) {
                    Some(k) => k,
                    None => {
                        caves.styles.push(st.clone());
                        caves.styles.len() - 1
                    }
                };
                (k + 1).min(255) as u8
            }
            None => 0,
        };
        let rough = style == 0 && !s.room.building;
        let pad = i32::from(rough);
        for z in s.min.1 - pad..=s.max.1 + pad {
            for x in s.min.0 - pad..=s.max.0 + pad {
                // Not out past a mouth: an exit portal's forecourt is in the open (v7 roofed
                // it over with the mountain's cover).
                if !inside(x, z) {
                    continue;
                }
                let ring = x < s.min.0 || x > s.max.0 || z < s.min.1 || z > s.max.1;
                let (fx, fz) = (x as f32, z as f32);
                let mut t = top;
                if rough {
                    if ring && noise::fbm(k_wall, fx, fz, 4.0, 2) < 0.0 {
                        continue;
                    }
                    if ring {
                        t -= 1;
                    } else if noise::fbm(k_roof, fx, fz, 4.0, 2) > 0.2 {
                        t += 1;
                    }
                }
                let c = Cell {
                    floor,
                    top: t,
                    style,
                    road: false,
                    slab: false,
                };
                carve(&mut caves.cells, x, z, c, true);
            }
        }
    }

    // Side passages: from where each side path (an area inside the underground one) comes
    // nearest the route straight to what it leads off (along the grid direction nearest the
    // way to the road), then along the path.
    for u in unders {
        for road in &u.side_roads {
            let Some(&(mx, mz)) = road.iter().min_by_key(|&&(x, z)| {
                let d = dr.get(x, z).unwrap_or(f32::MAX);
                ((d * 16.0) as i64, x, z)
            }) else {
                continue;
            };
            let floor = surface_at(mx, mz);
            let (rx, rz, _) = route[k_at(mx, mz)];
            let (ddx, ddz) = (rx - mx, rz - mz);
            let (sx, sz) = if ddz.abs() >= ddx.abs() {
                (0, ddz.signum())
            } else {
                (ddx.signum(), 0)
            };
            // Three wide across the way it runs.
            let (px, pz) = (sz.abs(), sx.abs());
            let passage = |cells: &Grid<Cell>, s: i32| -> bool {
                (-1..=1).all(|o| {
                    let (x, z) = (mx + sx * s + px * o, mz + sz * s + pz * o);
                    cells.get(x, z).is_some_and(|c| !c.carved())
                })
            };
            let mut end = None;
            if (sx, sz) != (0, 0) {
                for step in 1..=MAX_PASSAGE {
                    if !passage(&caves.cells, step) {
                        end = Some(step);
                        break;
                    }
                }
            }
            if let Some(end) = end {
                for s in 0..end {
                    for o in -1..=1 {
                        let (x, z) = (mx + sx * s + px * o, mz + sz * s + pz * o);
                        let t = floor + 4 - i32::from(o != 0 && noise::unit(k_roof, x, z) < 0.4);
                        let c = Cell {
                            floor,
                            top: t,
                            style: 0,
                            road: false,
                            slab: false,
                        };
                        carve(&mut caves.cells, x, z, c, false);
                    }
                }
            }
            // Three wide whichever way the path winds.
            for &(x, z) in road {
                for (dx, dz) in (-1..=1).flat_map(|dx| (-1..=1).map(move |dz| (dx, dz))) {
                    let edge = dx != 0 || dz != 0;
                    let t =
                        floor + 4 - i32::from(edge && noise::unit(k_roof, x + dx, z + dz) < 0.4);
                    let c = Cell {
                        floor,
                        top: t,
                        style: 0,
                        road: false,
                        slab: false,
                    };
                    carve(&mut caves.cells, x + dx, z + dz, c, false);
                }
            }
        }
    }
    // What stands beside a road inside the mountain (a side chamber, a chest) gets the rock
    // between it and the road's passage carved, so its door opens onto the way: from its
    // side facing the nearest road point straight across (along x or z).
    for s in sites {
        let roads = unders
            .iter()
            .flat_map(|u| u.side_roads.iter().flatten().map(|&(x, z)| (x, z, 0)))
            .chain(unders.iter().flat_map(|u| {
                let (a, b) = (u.along.0, u.along.1.min(n - 1));
                (a.min(b)..=b).map(|k| (route[k].0, route[k].1, wider(k)))
            }));
        // (across z or x, the gap: positive past the far side)
        let mut best: Option<(bool, i32)> = None;
        for (x, z, wider) in roads {
            let gap_of = |v: i32, lo: i32, hi: i32| {
                if v > hi {
                    Some(v - hi)
                } else if v < lo {
                    Some(v - lo)
                } else {
                    None
                }
            };
            let in_x = (s.min.0..=s.max.0).contains(&x);
            let in_z = (s.min.1..=s.max.1).contains(&z);
            let found = match (in_x, in_z) {
                (true, false) => gap_of(z, s.min.1, s.max.1).map(|g| (true, g)),
                (false, true) => gap_of(x, s.min.0, s.max.0).map(|g| (false, g)),
                _ => None,
            };
            if let Some((across_z, gap)) = found
                && gap.abs() <= FORECOURT + wider
                && best.is_none_or(|(_, b)| gap.abs() < b.abs())
            {
                best = Some((across_z, gap));
            }
        }
        let Some((across_z, gap)) = best else {
            continue;
        };
        let floor = surface_at((s.min.0 + s.max.0) / 2, (s.min.1 + s.max.1) / 2);
        let (lo, hi) = if across_z {
            (s.min.1, s.max.1)
        } else {
            (s.min.0, s.max.0)
        };
        let (a0, a1) = if gap > 0 {
            (hi + 1, hi + gap)
        } else {
            (lo + gap, lo - 1)
        };
        let (b0, b1) = if across_z {
            (s.min.0, s.max.0)
        } else {
            (s.min.1, s.max.1)
        };
        for a in a0..=a1 {
            for b in b0..=b1 {
                let (x, z) = if across_z { (b, a) } else { (a, b) };
                let t = floor + 4 - i32::from(noise::unit(k_roof, x, z) < 0.3);
                let c = Cell {
                    floor,
                    top: t,
                    style: 0,
                    road: false,
                    slab: false,
                };
                carve(&mut caves.cells, x, z, c, false);
            }
        }
    }
    caves
}

/// Raises the land over everything carved so at least [`COVER`] blocks of rock stay above it:
/// a cone from every carved column (its air's top plus the cover and a margin) falling away
/// at [`CONE`] blocks per block, roughened by noise, notched for the road outside the mouths
/// (a cutting at [`CUT`]), and blended into the land with a smooth maximum. `near` and `dr`
/// are each column's nearest route point and distance to the road.
pub fn cover(
    caves: &Caves,
    h: &mut Grid<f32>,
    near: &Grid<i32>,
    dr: &Grid<f32>,
    route: &[(i32, i32, i32)],
    seed: u64,
) {
    if caves.stretches_k.is_empty() {
        return;
    }
    const NONE: f32 = -1.0e9;
    let mut need = h.like(NONE);
    for (i, c) in caves.cells.v.iter().enumerate() {
        if c.carved() {
            need.v[i] = (c.top + COVER) as f32 + CONE_EXTRA;
        }
    }
    // A chamfer sweep: every column gets the highest cone over it.
    let (w, d) = (need.w as i32, need.d as i32);
    let diag = CONE * std::f32::consts::SQRT_2;
    for _ in 0..2 {
        for z in 0..d {
            for x in 0..w {
                let i = (z * w + x) as usize;
                let mut v = need.v[i];
                for (dx, dz, c) in [(-1, 0, CONE), (0, -1, CONE), (-1, -1, diag), (1, -1, diag)] {
                    let (nx, nz) = (x + dx, z + dz);
                    if nx >= 0 && nx < w && nz >= 0 {
                        v = v.max(need.v[(nz * w + nx) as usize] - c);
                    }
                }
                need.v[i] = v;
            }
        }
        for z in (0..d).rev() {
            for x in (0..w).rev() {
                let i = (z * w + x) as usize;
                let mut v = need.v[i];
                for (dx, dz, c) in [(1, 0, CONE), (0, 1, CONE), (1, 1, diag), (-1, 1, diag)] {
                    let (nx, nz) = (x + dx, z + dz);
                    if nx >= 0 && nx < w && nz < d {
                        v = v.max(need.v[(nz * w + nx) as usize] - c);
                    }
                }
                need.v[i] = v;
            }
        }
    }
    let k_rough = noise::sub(seed, "cave-cover");
    for i in 0..h.v.len() {
        let mut n = need.v[i];
        if n <= NONE / 2.0 {
            continue;
        }
        let carved = caves.cells.v[i].carved();
        // Outside the mouths the road runs in a cutting.
        let k = near.v[i];
        if !carved && k >= 0 {
            let (_, _, half) = route[k as usize];
            let k = k as usize;
            if !caves.under_k(k) {
                let floor = half.div_euclid(2) as f32;
                // Near the mouth the cutting's sides close in round the portal, so it is set
                // into a rock face instead of standing out of a notch.
                let to_mouth = caves
                    .stretches_k
                    .iter()
                    .map(|&(a, b)| (a as i32 - k as i32).max(k as i32 - b as i32))
                    .min()
                    .unwrap_or(i32::MAX) as f32;
                let face =
                    FACE * (1.0 - smoothstep(1.0, 8.0, to_mouth)) * smoothstep(4.5, 6.5, dr.v[i]);
                n = n.min(floor + face + CUT * (dr.v[i] - 2.5).max(0.0));
            }
        }
        let (x, z) = h.xz(i);
        // Rough, and never flat over what is carved (a level top would show the rooms'
        // outlines from outside).
        let rough = noise::eroded(k_rough, x as f32, z as f32, 22.0, 3);
        let fine = noise::fbm(k_rough ^ 1, x as f32, z as f32, 7.0, 2);
        n += if carved {
            CONE_EXTRA * (0.5 * rough + 0.25 * fine).max(-0.9)
        } else {
            3.0 * rough + 1.5 * fine
        };
        // A smooth maximum (blending over a few blocks where they meet).
        let a = h.v[i];
        let k = 4.0;
        let diff = (a - n).abs();
        let m = a.max(n)
            + if diff < k {
                (k - diff) * (k - diff) / (4.0 * k)
            } else {
                0.0
            };
        h.v[i] = if n > a - k { m } else { a };
    }
    mouth_faces(caves, h, route, dr, seed);
}

/// How high the rock face over a mouth stands above the road (the portal is 7 high).
const FACE_HEIGHT: f32 = 14.0;
/// How far either side of a mouth the mountain's slope comes forward (the mouth sits in a
/// recess pushed back into the mountain's face).
const WINGS: f32 = 12.0;

/// The mountain wraps round and over each mouth (play-test of v4: the portals stood next to
/// the mountain, not in it): a rock face over the portal, `FACE_HEIGHT` above the road and
/// climbing on behind it, and wings either side coming forward by up to `WINGS` blocks, so the
/// portal is set at the back of a recess in the mountain's face; the forecourt in front (5
/// either side of the road) stays open. It fades out 16 to 32 blocks to the sides into the
/// mountain around, whatever that is (by the sea, mountains ease down; their mouths don't).
fn mouth_faces(
    caves: &Caves,
    h: &mut Grid<f32>,
    route: &[(i32, i32, i32)],
    dr: &Grid<f32>,
    seed: u64,
) {
    if route.is_empty() {
        return;
    }
    let k = noise::sub(seed, "cave-face");
    let last = route.len() - 1;
    for &(ka, kb) in &caves.stretches_k {
        let (ka, kb) = (ka.min(last), kb.min(last));
        // Each mouth in the road's frame there (snapped to the grid: the road may run any
        // way): `dx` into the mountain, `l` across.
        for (km, dir) in [(ka, 1), (kb, -1)] {
            let (xm, zm, half) = route[km];
            let floor = half.div_euclid(2) as f32;
            let (sx, sz) = grid_step(route, km);
            let (ix, iz) = (sx * dir, sz * dir);
            let (px, pz) = (-iz, ix);
            for l in -36..=36 {
                // (Behind it only as far as the stretch goes: not out past the other mouth.)
                for dx in -(WINGS as i32) - 3..=40.min((kb - ka) as i32) {
                    let (x, z) = (xm + ix * dx + px * l, zm + iz * dx + pz * l);
                    let Some(i) = h.idx(x, z) else { continue };
                    let (fx, fz) = (x as f32, z as f32);
                    // Across from the road (which may wind away from the mouth's line).
                    let lateral = dr.v[i];
                    let n = noise::fbm(k, fx, fz, 9.0, 2);
                    // The face line, in blocks behind the portal's plane: the wings come
                    // forward, ragged.
                    let wing = smoothstep(5.0, 11.0, lateral);
                    let face = -(WINGS + 2.0 * n) * wing;
                    let s = dx as f32 - face;
                    if s < -1.0 {
                        continue;
                    }
                    let rough = 2.5 * noise::fbm(k ^ 1, fx, fz, 5.0, 2);
                    // Sheer only round the portal; to the sides the wings are the mountain's
                    // own slope coming forward, rising a block or so per block (v5's wings
                    // were sheer from their front: a cliff standing out from the mountain).
                    let sheer =
                        (FACE_HEIGHT + rough) * smoothstep(-1.0, 1.5, s) + 0.8 * s.clamp(0.0, 16.0);
                    let slope = (1.1 + 0.3 * n + 0.2 * rough) * s.max(0.0);
                    let rise = lerp(sheer, slope.min(sheer), wing);
                    let fade = 1.0 - smoothstep(16.0, 32.0, lateral + 5.0 * n);
                    // Fading toward the land as it is, not toward the road's level (v6 eased
                    // to `floor`: everything lower within 36 blocks of a mouth was raised to
                    // the road's level, a flat shelf over the low shore south of the exit).
                    if fade <= 0.0 {
                        continue;
                    }
                    let t = lerp(h.v[i], floor + rise, fade);
                    h.v[i] = h.v[i].max(t);
                }
            }
        }
    }
}

/// Makes sure every carved column has [`COVER`] blocks over its air (after rounding).
pub fn enforce(caves: &Caves, hi: &mut Grid<i32>) {
    for (i, c) in caves.cells.v.iter().enumerate() {
        if c.carved() {
            hi.v[i] = hi.v[i].max(c.top + COVER);
        }
    }
}
