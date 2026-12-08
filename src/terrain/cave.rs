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
//! The mountain over it ([`mountain`]) ends in the map's cliff (`cliff.rs`) along its whole
//! foot line, the mouths holes in that cliff, and its height covers every carved column with
//! at least [`COVER`] blocks of rock. Painting carves the air, dresses the walls and lays the
//! road on the tunnel's floor (`paint.rs`).

use crate::expand::Value;
use crate::layout::{Attrs, Placed, ROAD_HALF, Reach, Thing};

use super::features::Underground;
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

/// What the mountain over an underground area needs from `shape` besides the carved space.
pub struct Ground<'a> {
    /// Each column's distance from the road's bed, and from its paving.
    pub dr: &'a Grid<f32>,
    pub paved: &'a Grid<f32>,
    /// How far along the route each column is (`shape::RouteFrame::along`).
    pub along: &'a Grid<f32>,
    /// The road: (x, z, surface in half blocks).
    pub route: &'a [(i32, i32, i32)],
    /// The land's own level at each column (the near land with its detail), which the
    /// mountain and its cliff stand on.
    pub land: &'a Grid<f32>,
    /// The map's mountains above the land at a column, `e` blocks behind their foot
    /// (`shape::mountain`, eased by the sea).
    pub rise: &'a dyn Fn(usize, f32) -> f32,
    /// Each column's distance from what layout placed (sites, paths): the cliff's face is
    /// sheer and bare beside them and beside the road (a portal stands in it).
    pub placed: &'a Grid<f32>,
}

/// The foot line is pinned through the portal's plane where it crosses the road and wanders
/// freely from this far (blocks from the mouth): fully pinned within the first, free past the
/// second, blending over the stretch between.
const PIN: (f32, f32) = (8.0, 56.0);
/// The cliff's height above the land away from the mouths: from `CLIFF_LOW`, up to
/// `CLIFF_SPAN` more by noise.
const CLIFF_LOW: f32 = 6.0;
const CLIFF_SPAN: f32 = 10.0;
/// How far the face and its talus may stand out in front of the foot line.
const FRONT: f32 = 24.0;
/// The most the foot line wanders from the mouths' planes (spurs and bays).
const WANDER: f32 = 28.0;
/// How sheer the face is held at a mouth (`cliff::height`'s `sheer`: 0.3 makes the gentlest
/// face drop 4.5 blocks per block), easing to free with the foot line's pin.
const MOUTH_STEEP: f32 = 0.3;
/// How far the face's line wanders either way at small scale (its plan is ragged).
const RAGGED: f32 = 2.0;
/// Away from the mouths, carved space keeps this far behind the foot line (so a bay of the
/// cliff never opens a side chamber).
const BEHIND: f32 = 6.0;
/// The mountain fades into the scenery this far from the road.
const FADE: (f32, f32) = (60.0, 110.0);

/// A tunnel mouth, as the mountain's foot sees it.
struct Mouth {
    /// Where the portal's plane is along the route (between the last route point outside and
    /// the first inside), and which way is into the mountain (+1: along the route).
    plane: f32,
    dir: f32,
    /// The first route point inside, and the way into the mountain there (the road's
    /// direction, snapped to the grid, as the portal is built square to it).
    x: i32,
    z: i32,
    into: (i32, i32),
}

/// The mountain over each underground stretch, ending in the map's cliff (`cliff::height`)
/// along its whole foot line (docs/proposals/tunnel-mouths.md): the same mountains as beyond
/// a cliffs edge (`ground.rise`, the foothills and the rise, without their crags: this cliff
/// takes their place) standing on a cliff 6 to 16 high by noise, its foot line
/// across the land at each mouth. Layout fixed the mouths; the cliff follows them: its foot
/// line's wander is pinned to zero through each portal's plane where it crosses the road,
/// blending to free over [`PIN`]; beside the road and what layout placed (the portal and its
/// forecourt) its face is sheer and bare, elsewhere ragged. **Cover** over every carved
/// column is a condition on the mountain's height: where its own height falls short over
/// carved space, the opening at a mouth included, the mountain is lifted there in a broad
/// swell (a square of 33 blocks' largest shortfall, averaged over 17: never less than the
/// shortfall over carved space), so the cliff over a mouth stands at least the opening plus
/// [`COVER`] high and eases back to its own height either side. Columns on its face
/// and rim get their distance out in `cliffs` (for its lip and rubble, `shape`).
pub fn mountain(
    caves: &Caves,
    h: &mut Grid<f32>,
    g: &Ground<'_>,
    cliffs: &mut Grid<f32>,
    seed: u64,
) {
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
            plane: k as f32 - 0.5 * dir,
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
    // Where a column is against the mountain's foot: how far behind its line (`e`, blocks;
    // negative in front), and how sheer and bare its face is there (1 beside the road and
    // what layout placed).
    let foot = |i: usize| -> Option<(f32, f32)> {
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
        if into < -(FRONT + WANDER) {
            return None;
        }
        let (x, z) = g.land.xz(i);
        let (fx, fz) = (x as f32, z as f32);
        let d = ((x - m.x) as f32).hypot((z - m.z) as f32);
        let pin = smoothstep(PIN.0, PIN.1, d);
        // Near the mouth, behind the portal's own plane (square to the road there, though the
        // road may bend away from it outside), easing into the route's frame further off.
        let plane = ((x - m.x) * m.into.0 + (z - m.z) * m.into.1) as f32 + 0.5;
        let into = lerp(plane, into, pin);
        // Spurs and bays, larger far from the road (v4's foot ran straight across the land).
        let spurs = 4.0 + 18.0 * smoothstep(8.0, 45.0, g.dr.v[i]);
        // (Two octaves: a third drew thin tongues of rock, a talus without a face.)
        let wander = (6.0 * noise::fbm(key ^ 9, fx, fz, 40.0, 2)
            + spurs * noise::fbm(key ^ 11, fx, fz, 28.0, 2))
        .clamp(-WANDER, WANDER);
        // Beside the road and what layout placed the face is sheer and bare, and its plan
        // follows the line; elsewhere its plan is ragged.
        let clear = g.placed.v[i].min(g.paved.v[i] - super::shape::ROAD_HALF);
        let bare = 1.0 - smoothstep(0.5, 3.0, clear);
        let ragged = RAGGED * noise::fbm(key ^ 15, fx, fz, 6.0, 2) * (1.0 - bare);
        let e = into + pin * wander + ragged;
        // Carved space keeps behind the line (a smooth maximum: no crease where it bends),
        // as far as the line is free to wander.
        let keep = smooth_max(e, BEHIND - to_carved.v[i], 3.0);
        // Its steepness is held up near the mouth too, at least 4.5 blocks per block (a face
        // sloping out 8 blocks either side of the portal would stand over the approach, the
        // portal in a recess again), free with the line.
        Some((lerp(e, keep, pin), bare.max(MOUTH_STEEP * (1.0 - pin))))
    };
    // The mountain's own height (its cliff's rim and what rises behind it), before the
    // mouths hold it up.
    let own = |i: usize, e: f32| -> f32 {
        let (x, z) = g.land.xz(i);
        let (fx, fz) = (x as f32, z as f32);
        let n = noise::fbm(key ^ 3, fx, fz, 60.0, 2) * 0.5 + 0.5;
        // Broken ground on top (knolls and hollows), not a table.
        let rugged = 2.5 * noise::eroded(key ^ 5, fx, fz, 18.0, 3)
            + 1.2 * noise::fbm(key ^ 6, fx, fz, 6.0, 2);
        g.land.v[i] + CLIFF_LOW + CLIFF_SPAN * n + rugged + (g.rise)(i, e.max(0.0))
            - super::cliff::crumble(key, x, z, -e)
    };
    // Cover: the shortfall of the mountain's own height over carved space, spread into a
    // broad swell.
    let mut short = h.like(0.0f32);
    for (i, c) in caves.cells.v.iter().enumerate() {
        if let (true, Some((e, _))) = (c.carved(), foot(i)) {
            short.v[i] = ((c.top + COVER + 1) as f32 - own(i, e)).max(0.0);
        }
    }
    let lift = super::grid::blur(&super::grid::max_filter(&short, 16), 8);
    for i in 0..h.v.len() {
        let Some((e, sheer)) = foot(i) else { continue };
        let s = -e;
        if s > FRONT {
            continue;
        }
        let top = own(i, e) + lift.v[i];
        let (x, z) = h.xz(i);
        let base = h.v[i];
        let t = super::cliff::height(key, top, base, s, x, z, sheer);
        let fade = 1.0 - smoothstep(FADE.0, FADE.1, g.dr.v[i]);
        if t > base && fade > 0.0 {
            h.v[i] = lerp(base, t, fade);
            // (Not where it is sheer and bare.)
            if s > -1.5 && sheer < 0.5 && top - base > 2.0 {
                cliffs.v[i] = cliffs.v[i].min(s);
            }
        }
    }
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
