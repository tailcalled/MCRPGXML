//! Underground: the local 3D pass of docs/proposals/terrain.md (§3.6). Volumes are carved on
//! top of the heightfield, and the heightfield makes room for them.
//!
//! An `<area underground>` (`features::Underground`) runs its road inside the mountain between
//! two mouths. This module plans what is carved there, per column one span of air above a
//! floor (everything underground is at about the road's level):
//!
//! - the **tunnel** along the road: 5 to 7 wide (more beside wider paving and border) and 4 to
//!   6 high, its sides and corners ragged by noise (a vault, not a box);
//! - a **room** for everything standing along it (`SiteIn::room`): its footprint, up to its
//!   highest block. A building's walls meet the rock; a `cave="worked"` site gets dressed walls
//!   (`palette.wall`) and vault (`palette.stone`); others hewn rock, a little larger than the
//!   footprint, its ceiling lumpy;
//! - **side passages**: an area inside the underground area (the hall's side chambers) is a
//!   passage along its own road, joined to what it leads off by a straight passage.
//!
//! The mountain over it ([`mountain`]) is the far mountains' kind, its foot line through each
//! mouth's plane, and its height covers every carved column with at least [`COVER`] blocks of
//! rock. Painting carves the air, dresses the walls and lays the
//! road on the tunnel's floor (`paint.rs`).

use crate::expand::Value;
use crate::layout::{Attrs, Placed, ROAD_HALF, Reach, Thing};

use super::features::{SideRoad, Underground};
use super::grid::{Grid, lerp, smoothstep};
use super::noise;
use super::shape::{NO_WATER, RoadDist};

/// Solid blocks at least over every carved space (the surface is at least this far above
/// the highest air).
pub const COVER: i32 = 4;
/// The half-width of an ordinary road's tunnel beside the centre line (before noise); a road
/// whose paving and border (its kerb, `RoadWidth::kerb`) is wider gets as much wider a tunnel.
/// Not its bed: the bed's verge is room for what stands along the road, and nothing does
/// inside a mountain (v8 carved round the bed, and the lamps' verge made the Lamplighter's
/// tunnel 9 wide, past the hall's doorway frame).
const TUNNEL_HALF: i32 = 2;
/// The longest side passage joining a side area to what it leads off.
const MAX_PASSAGE: i32 = 120;
/// The land off the road this far before and after each mouth (route points) counts as the
/// mountain's foot: past the playable strip there, the barrier stands (`shape::barriers`).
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

    // How many blocks wider than an ordinary road's the paving and its border are on each side,
    // and each column's distance from the border's outer edge.
    let kerb_wider = |k: usize| widths.get(k).map_or(0, |r| r.width.kerb - ROAD_HALF);
    let from_kerb = |i: usize, k: usize| -> f32 {
        let beyond_paving = widths
            .get(k)
            .map_or(0, |r| (r.width.kerb - r.width.paved).max(0));
        (main.paved.v[i] - beyond_paving as f32).max(0.0)
    };

    // The tunnel along the road: a ragged vault, carved across the road from each point of
    // the stretch (each column from the point nearest it, at its distance from the road's
    // paving and border).
    let reach = TUNNEL_HALF + 1;
    for u in unders {
        let (a, b) = (u.k_in.min(n - 1), u.k_out.min(n - 1));
        let xs = route[a..=b].iter().map(|r| r.0);
        let zs = route[a..=b].iter().map(|r| r.1);
        let (x0, x1) = (xs.clone().min().unwrap_or(0), xs.max().unwrap_or(0));
        let (z0, z1) = (zs.clone().min().unwrap_or(0), zs.max().unwrap_or(0));
        let most = reach + (a..=b).map(kerb_wider).max().unwrap_or(0).max(0);
        for z in z0 - most..=z1 + most {
            for x in x0 - most..=x1 + most {
                let Some(i) = dr.idx(x, z) else { continue };
                let k = near.v[i];
                if k < a as i32 || k > b as i32 {
                    continue;
                }
                let off = from_kerb(i, k as usize).round() as i32;
                if off > reach {
                    continue;
                }
                let half = route[k as usize].2;
                let floor = half.div_euclid(2);
                let slab = half.rem_euclid(2) == 1;
                let (fx, fz) = (x as f32, z as f32);
                let w = TUNNEL_HALF + i32::from(noise::fbm(k_wall, fx, fz, 6.0, 2) > 0.2);
                if off > w {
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
    // nearest what it leads off straight to it (along the grid direction nearest the way
    // there), then along the path. What it leads off is the road, or a site standing on it
    // (the hall's side chambers lead off the hall): then the passage joins that site's room,
    // round its corner where the path starts beyond its end, never the tunnel past it (a
    // chamber longer than the hall had its passage reach the road beyond the hall's grate).
    for u in unders {
        for side in &u.side_roads {
            let road = &side.cells;
            let Some((mx, mz, legs)) = passage_legs(side, route, &k_at, &|x, z| dr.get(x, z))
            else {
                continue;
            };
            let floor = surface_at(mx, mz);
            // Its cells, three wide across the way each leg runs: a leg of a known length
            // (round a corner) to its end, the last on until it meets carved space (not its
            // own); carved only if it does.
            let mut cells: Vec<(i32, i32, bool)> = Vec::new();
            let (mut x, mut z) = (mx, mz);
            let mut met = false;
            for &(sx, sz, len) in &legs {
                let (px, pz) = (sz.abs(), sx.abs());
                let across =
                    |x: i32, z: i32| (-1..=1).map(move |o| (x + px * o, z + pz * o, o != 0));
                let own = |cells: &[(i32, i32, bool)], x: i32, z: i32| {
                    cells.iter().any(|c| (c.0, c.1) == (x, z))
                };
                cells.extend(across(x, z));
                let mut end = len.unwrap_or(0);
                for step in 1..=len.unwrap_or(MAX_PASSAGE) {
                    let (ax, az) = (x + sx * step, z + sz * step);
                    if across(ax, az).any(|(cx, cz, _)| {
                        !own(&cells, cx, cz) && caves.cells.get(cx, cz).is_none_or(|c| c.carved())
                    }) {
                        met = true;
                        break;
                    }
                    cells.extend(across(ax, az));
                    end = step;
                }
                if met {
                    break;
                }
                (x, z) = (x + sx * end, z + sz * end);
            }
            for &(cx, cz, side) in cells.iter().filter(|_| met) {
                let t = floor + 4 - i32::from(side && noise::unit(k_roof, cx, cz) < 0.4);
                let c = Cell {
                    floor,
                    top: t,
                    style: 0,
                    road: false,
                    slab: false,
                };
                carve(&mut caves.cells, cx, cz, c, false);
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
            .flat_map(|u| {
                u.side_roads
                    .iter()
                    .flat_map(|r| &r.cells)
                    .map(|&(x, z)| (x, z, 0))
            })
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

/// One leg of a side passage: a grid direction, and how far it runs (`None`: on until it
/// meets carved space).
type Leg = (i32, i32, Option<i32>);

/// A side passage's way from its path to what it leads off (`plan`): the path's cell it
/// starts from and its legs. To the road: from the path's cell nearest it, straight. To a site
/// standing on the road: from the cell nearest its footprint, straight where the path is
/// abreast of it, else first along the road (beside the site, on the path's side of it) into
/// its span, then across into it.
fn passage_legs(
    side: &SideRoad,
    route: &[(i32, i32, i32)],
    k_at: &dyn Fn(i32, i32) -> usize,
    dr: &dyn Fn(i32, i32) -> Option<f32>,
) -> Option<(i32, i32, Vec<Leg>)> {
    if side.leads_off.is_empty() {
        let &(mx, mz) = side.cells.iter().min_by_key(|&&(x, z)| {
            let d = dr(x, z).unwrap_or(f32::MAX);
            ((d * 16.0) as i64, x, z)
        })?;
        let (rx, rz, _) = route[k_at(mx, mz)];
        let (dx, dz) = (rx - mx, rz - mz);
        let (sx, sz) = if dz.abs() >= dx.abs() {
            (0, dz.signum())
        } else {
            (dx.signum(), 0)
        };
        return ((sx, sz) != (0, 0)).then(|| (mx, mz, vec![(sx, sz, None)]));
    }
    let gap = |v: i32, lo: i32, hi: i32| (lo - v).max(v - hi).max(0);
    let (&(mx, mz), &(lo, hi)) = side
        .cells
        .iter()
        .flat_map(|c| side.leads_off.iter().map(move |f| (c, f)))
        .min_by_key(|&(&(x, z), &(lo, hi))| {
            let (gx, gz) = (gap(x, lo.0, hi.0), gap(z, lo.1, hi.1));
            (gx.max(gz), gx + gz, x, z)
        })?;
    let (dx, dz) = (mx.clamp(lo.0, hi.0) - mx, mz.clamp(lo.1, hi.1) - mz);
    let legs = if dx == 0 || dz == 0 {
        vec![(dx.signum(), dz.signum(), None)]
    } else if grid_step(route, k_at(mx, mz)).0 != 0 {
        // Round the corner, along the road first.
        vec![(dx.signum(), 0, Some(dx.abs())), (0, dz.signum(), None)]
    } else {
        vec![(0, dz.signum(), Some(dz.abs())), (dx.signum(), 0, None)]
    };
    // (Standing on it already: nothing to carve.)
    Some((
        mx,
        mz,
        legs.into_iter().filter(|l| (l.0, l.1) != (0, 0)).collect(),
    ))
}

/// What the mountain over an underground area needs from `shape` besides the carved space.
pub struct Ground<'a> {
    /// Each column's distance from the road's bed.
    pub dr: &'a Grid<f32>,
    /// How far along the route each column is (`shape::RouteFrame::along`).
    pub along: &'a Grid<f32>,
    /// The road: (x, z, surface in half blocks).
    pub route: &'a [(i32, i32, i32)],
    /// The land's own level at each column (the near land with its detail), which the
    /// mountain stands on.
    pub land: &'a Grid<f32>,
    /// The map's mountains above the land at a column, `e` blocks past their foot
    /// (`shape::mountain`): the far mountains' kind.
    pub rise: &'a dyn Fn(usize, f32) -> f32,
    /// How much of their height the mountains keep at a column by the sea (`shape`'s coast
    /// factor: none at the shore, all of it inland).
    pub coast: &'a dyn Fn(usize) -> f32,
    /// How far each column is past the seam of the map's edge (the playable strip's band
    /// start): where the edge's own mountains stand at that distance into their profile.
    pub edge_e: &'a Grid<f32>,
    /// The far terrain's detail a column lacks (the land by the road gets less of it): what
    /// the mountain adds, so its foot has the same broken ground and rock as the far
    /// mountains.
    pub detail: &'a Grid<f32>,
    /// Each column's distance from what layout placed (sites, paths) and from the road's
    /// paving: the rock the cover needs never stands on them (a portal's forecourt, the road).
    pub placed: &'a Grid<f32>,
    pub paved: &'a Grid<f32>,
}

/// The foot line is pinned this far (blocks) in front of each portal's front face (the face of
/// its first row inside), so the portal is set into the rock (O.1: on the line itself it stood
/// a block out, under a ridge).
const FOOT_AHEAD: f32 = 2.0;
/// The foot line is pinned through the portal's plane where it crosses the road and wanders
/// freely from this far (blocks from the mouth): fully pinned within the first, free past the
/// second, blending over the stretch between.
const PIN: (f32, f32) = (8.0, 56.0);
/// The most the foot line wanders from the mouths' planes (spurs and bays).
const WANDER: f32 = 28.0;
/// Away from the mouths, carved space keeps this far behind the foot line (so a bay of the
/// foot never opens a side chamber).
const BEHIND: f32 = 6.0;
/// The mountain fades into the scenery this far from the road.
const FADE: (f32, f32) = (60.0, 110.0);
/// The steepest slope of the far mountains, in blocks per block: the climb over 4 blocks
/// behind a cliffs edge is at most 12 in 999 places of 1000 (`terrain_report`, "far
/// mountains", the Lamplighter at seeds 0, 7 and 42: 12, 10 and 8).
const STEEPEST: f32 = 3.0;
/// How steeply the far mountains' foot climbs at most (`shape::mountain`: foothills of up to
/// 9 over a smoothstep of 24 blocks, 1.5 × 9 / 24, and the start of the rise).
const FOOT_SLOPE: f32 = 0.75;

/// A tunnel mouth, as the mountain's foot sees it.
struct Mouth {
    /// Where the foot line crosses the road (`FOOT_AHEAD` in front of the face of the first
    /// route point inside), and which way is into the mountain (+1: along the route).
    plane: f32,
    dir: f32,
    /// The first route point inside, and the way into the mountain there (the road's
    /// direction, snapped to the grid, as the portal is built square to it).
    x: i32,
    z: i32,
    into: (i32, i32),
}

/// The mountain over each underground stretch (docs/proposals/tunnel-mouths.md, "Revision
/// after the trial" and "Second revision"): the far mountains' kind (`ground.rise`: the
/// foothills, the rise, the crests; their full detail; rock where steep, as painting does
/// everywhere), its foot line across the land at each mouth, and where the edge's own range
/// stands further into its profile, the range going on across the stretch (the tunnel cuts
/// through it). Over the stretch it keeps its full height by the sea. Layout fixed the mouths;
/// the mountain follows them: its foot line's wander is pinned to zero [`FOOT_AHEAD`] in front
/// of each portal's face where it crosses the road, blending to free over [`PIN`], so the
/// portal is set into the rock, the road meets the foot at the land's level and nothing is
/// cut. **Cover** over
/// every carved column is a condition on the mountain's height: where its own height falls
/// short over carved space (above all by the mouths, where the mountain has only just begun),
/// the mountain rises faster there, at most [`STEEPEST`] blocks per block away from the
/// carved space it covers, until there is rock enough over it (`COVER`, and a block): the far
/// mountains' steepest slope, not a shape of its own. That rock never stands on what
/// layout placed before a mouth (the portal's forecourt) or on the road: over the opening it
/// stands straight up from the portal for what the slope doesn't cover, and to either side it
/// falls away to the land.
pub fn mountain(caves: &Caves, h: &mut Grid<f32>, g: &Ground<'_>, seed: u64) {
    if caves.stretches_k.is_empty() || g.route.is_empty() {
        return;
    }
    let last = g.route.len() - 1;
    let key = noise::sub(seed, "mountain-foot");
    let mouth = |k: usize, dir: f32| -> Mouth {
        let k = k.min(last);
        let (x, z, _) = g.route[k];
        let (sx, sz) = grid_step(g.route, k);
        let d = dir as i32;
        Mouth {
            plane: k as f32 - (0.5 + FOOT_AHEAD) * dir,
            dir,
            x,
            z,
            into: (sx * d, sz * d),
        }
    };
    let mouths: Vec<(Mouth, Mouth)> = caves
        .stretches_k
        .iter()
        .map(|&(a, b)| (mouth(a, 1.0), mouth(b, -1.0)))
        .collect();
    let carved = Grid {
        x0: h.x0,
        z0: h.z0,
        w: h.w,
        d: h.d,
        v: caves.cells.v.iter().map(Cell::carved).collect(),
    };
    let to_carved = super::grid::distance(&carved);
    // How far behind the mountain's foot line a column is (`e`, blocks; negative in front),
    // and how far into the far mountains' profile that puts it: by the road its foot rises
    // faster (at their steepest, `STEEPEST` / `FOOT_SLOPE` times as fast) until it has made up
    // the head start v8's foot had there (`MOUNTAIN_LEAD` blocks before the mouth), then on at
    // the ordinary rate; away from the road (over `PIN`) the ordinary foot.
    let foot = |i: usize| -> Option<Foot> {
        let a = g.along.v[i];
        let (into, m) = mouths
            .iter()
            .map(|(m_in, m_out)| {
                let into_in = (a - m_in.plane) * m_in.dir;
                let into_out = (a - m_out.plane) * m_out.dir;
                if into_in <= into_out {
                    (into_in, m_in)
                } else {
                    (into_out, m_out)
                }
            })
            .max_by(|p, q| p.0.total_cmp(&q.0))?;
        if into < -(8.0 + WANDER) {
            return None;
        }
        let (x, z) = g.land.xz(i);
        let (fx, fz) = (x as f32, z as f32);
        let d = ((x - m.x) as f32).hypot((z - m.z) as f32);
        let pin = smoothstep(PIN.0, PIN.1, d);
        // Near the mouth, behind the portal's own plane (square to the road there, though the
        // road may bend away from it outside), easing into the route's frame further off.
        let plane = ((x - m.x) * m.into.0 + (z - m.z) * m.into.1) as f32 + 0.5 + FOOT_AHEAD;
        let into = lerp(plane, into, pin);
        // Over the stretch (and its mouths) the mountain keeps its full height, easing down by
        // the sea like the others only beyond it.
        let inside = 1.0 - smoothstep(PIN.0, PIN.1, -into);
        // Spurs and bays, larger far from the road (v4's foot ran straight across the land).
        let spurs = 4.0 + 18.0 * smoothstep(8.0, 45.0, g.dr.v[i]);
        let wander = (6.0 * noise::fbm(key ^ 9, fx, fz, 40.0, 2)
            + spurs * noise::fbm(key ^ 11, fx, fz, 28.0, 2))
        .clamp(-WANDER, WANDER);
        let e = into + pin * wander;
        // Carved space keeps behind the line (a smooth maximum: no crease where it bends),
        // as far as the line is free to wander.
        let keep = smooth_max(e, BEHIND - to_carved.v[i], 3.0);
        let e = lerp(e, keep, pin);
        let by_road = 1.0 - smoothstep(PIN.0, PIN.1, g.dr.v[i]);
        let faster = (STEEPEST / FOOT_SLOPE - 1.0) * e.max(0.0);
        let p = e + by_road * faster.min(MOUNTAIN_LEAD as f32);
        // The tunnel cuts through the edge's range: behind the foot, where the edge's own
        // mountains stand further into their profile, they go on across the stretch (O.3; in
        // front of it they stand as the land was shaped).
        let p = lerp(p, p.max(g.edge_e.v[i]), smoothstep(0.0, 8.0, e));
        Some(Foot { e, p, inside })
    };
    // The mountain's own height (`e` behind its foot, `p` into the mountains' profile, `m`
    // how much over the stretch). It stands on the land as shaped in front of its foot and on
    // the land's own level behind it (over the stretch the land has no target of its own),
    // blending over the foot, so there is no step where it begins; it has the far terrain's
    // full detail (O.4); by the sea it keeps its height over the stretch and eases down like
    // the others beyond it (O.2; v4's exit stood beside a low shore).
    let shaped = h.v.clone();
    let own = |i: usize, f: Foot| -> f32 {
        let on = smoothstep(-4.0, 4.0, f.e);
        let base = lerp(shaped[i], g.land.v[i], on);
        base + lerp((g.coast)(i), 1.0, f.inside) * (g.rise)(i, f.p) + on * g.detail.v[i]
    };
    // Cover: the mountain's shortfall over carved space, and from there the least it must
    // rise elsewhere to meet it no more steeply than `STEEPEST` (a chamfer sweep; only behind
    // the foot line).
    const NONE: f32 = -1.0e9;
    let es: Vec<Option<Foot>> = (0..h.v.len()).map(foot).collect();
    let mut lift = h.like(NONE);
    for (i, c) in caves.cells.v.iter().enumerate() {
        if let (true, Some(f)) = (c.carved(), es[i]) {
            lift.v[i] = (c.top + COVER + 1) as f32 - own(i, f);
        }
    }
    let (w, d) = (lift.w as i32, lift.d as i32);
    let (step, diag) = (STEEPEST, STEEPEST * std::f32::consts::SQRT_2);
    // (Behind the foot line; and in front of it too beside a mouth, so the rock over an
    // opening falls away to the land at that slope round the portal instead of standing as a
    // wall at the foot line (O.5), but never over what layout placed there or the road.)
    let clear = |i: usize| g.placed.v[i].min(g.paved.v[i] - super::shape::ROAD_HALF) > 1.0;
    let behind = |i: usize| es[i].is_some_and(|f| f.e >= 0.0 || clear(i));
    for _ in 0..2 {
        for z in 0..d {
            for x in 0..w {
                let i = (z * w + x) as usize;
                if !behind(i) {
                    continue;
                }
                let mut v = lift.v[i];
                for (dx, dz, c) in [(-1, 0, step), (0, -1, step), (-1, -1, diag), (1, -1, diag)] {
                    let (nx, nz) = (x + dx, z + dz);
                    if nx >= 0 && nx < w && nz >= 0 {
                        v = v.max(lift.v[(nz * w + nx) as usize] - c);
                    }
                }
                lift.v[i] = v;
            }
        }
        for z in (0..d).rev() {
            for x in (0..w).rev() {
                let i = (z * w + x) as usize;
                if !behind(i) {
                    continue;
                }
                let mut v = lift.v[i];
                for (dx, dz, c) in [(1, 0, step), (0, 1, step), (1, 1, diag), (-1, 1, diag)] {
                    let (nx, nz) = (x + dx, z + dz);
                    if nx >= 0 && nx < w && nz < d {
                        v = v.max(lift.v[(nz * w + nx) as usize] - c);
                    }
                }
                lift.v[i] = v;
            }
        }
    }
    for (i, f) in es.iter().enumerate() {
        let Some(f) = *f else { continue };
        let mut t = own(i, f);
        if behind(i) && lift.v[i] > 0.0 {
            // Broken, not a level top (it only ever adds to the cover).
            let (x, z) = h.xz(i);
            let rough = noise::fbm(key ^ 21, x as f32, z as f32, 3.0, 2) * 0.5 + 0.5;
            t += lift.v[i] + 2.0 * rough * smoothstep(0.0, 2.0, lift.v[i]);
        }
        let fade = 1.0 - smoothstep(FADE.0, FADE.1, g.dr.v[i]);
        if t > h.v[i] && fade > 0.0 {
            h.v[i] = lerp(h.v[i], t, fade);
        }
    }
}

/// Where a column stands against the mountain's foot (`mountain`).
#[derive(Clone, Copy)]
struct Foot {
    /// Blocks behind the foot line (negative in front).
    e: f32,
    /// How far into the mountains' profile that puts it.
    p: f32,
    /// How much it is over the stretch (1) rather than beyond it (0).
    inside: f32,
}

/// A smooth maximum of `a` and `b`, blending over `k`.
fn smooth_max(a: f32, b: f32, k: f32) -> f32 {
    let diff = (a - b).abs();
    a.max(b)
        + if diff < k {
            (k - diff) * (k - diff) / (4.0 * k)
        } else {
            0.0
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

#[cfg(test)]
mod tests {
    use super::*;

    /// A road running east along z = 0 and a side path from (33, -15) away from it, north.
    fn legs(leads_off: Vec<((i32, i32), (i32, i32))>) -> (i32, i32, Vec<Leg>) {
        let route: Vec<(i32, i32, i32)> = (0..60).map(|x| (x, 0, 130)).collect();
        let side = SideRoad {
            cells: (15..25).map(|d| (33, -d)).collect(),
            leads_off,
        };
        passage_legs(&side, &route, &|x, _| x.clamp(0, 59) as usize, &|_, z| {
            Some(z.abs() as f32)
        })
        .expect("a way")
    }

    #[test]
    fn a_side_passage_joins_what_it_leads_off_round_its_corner() {
        // Off the road: straight to it from the path's nearest cell.
        assert_eq!(legs(Vec::new()), (33, -15, vec![(0, 1, None)]));
        // Off a hall standing on the road (x 10 to 30) that the path starts beyond: first
        // along the road into the hall's span, then across into the hall, never straight on
        // to the road past its end (where the hall's grate doesn't reach).
        let (x, z, l) = legs(vec![((10, -10), (30, 10))]);
        assert_eq!((x, z), (33, -15));
        assert_eq!(l, vec![(-1, 0, Some(3)), (0, 1, None)]);
        // Abreast of it: straight across.
        let (_, _, l) = legs(vec![((20, -10), (40, 10))]);
        assert_eq!(l, vec![(0, 1, None)]);
    }
}
