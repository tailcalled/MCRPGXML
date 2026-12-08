//! Shaping the heightfield: background solve, landforms, detail, the route, sites, barriers.
//!
//! In order (docs/TERRAIN.md has the reasoning):
//!
//! 1. the route's height profile for the base land: from the landforms that hold the road at
//!    a water level only ([`super::profile`]);
//! 2. **background targets**, composited in priority order (terrain v6): the **near land**
//!    everywhere (the road's level, a valley rise, its own relief), then past the **seam**
//!    (the band's start) the **far terrain** on top of it: the edge's mountains, forest hills or
//!    sea floor, blending with the near land only at the seam; the sea, wetlands, the route
//!    corridor; plus a weak pull everywhere toward the route's level nearby;
//! 3. the **membrane solve** through them ([`super::solve`]) at a quarter resolution, so land
//!    between and beyond features blends smoothly; where a target is strong it is kept exactly;
//! 4. **landforms** blended in locally (plateaus, peaks, pillars, ridges, basins, wetland
//!    pools), each with its own falloff beyond its footprint; hills and mountains measure the
//!    land round their footprint and rise from it;
//! 5. **detail**: eroded-looking noise scaled by the areas' `roughness`, none near the road;
//! 6. **rivers** carved, the **route** laid exactly (graded in half blocks), **sites** given a
//!    soft local level, the route laid again;
//! 7. the **forest band** where the edge is forest, **sea stacks** cut off by water and
//!    reached by a bridge;
//! 8. **water** ([`super::water`]), then **invisible barriers** wherever a player could
//!    still walk or swim out past the edge.

use std::collections::BTreeMap;

use crate::expand::Path;
use crate::syntax::diag::Diagnostic;

use super::features::{AreaInfo, Edge, Form, LAND, Landform, SEA_LEVEL, Skeleton};
use super::grid::{self, Grid, lerp, smoothstep};
use super::noise;
use super::{Contact, SiteGround, SiteIn};
use crate::layout::{AccessRoad, Reach, RoadWidth};

/// Scenery beyond the playable strip, in blocks (the proposal's 64 to 128).
pub const MARGIN: i32 = 80;
/// The near land's pull (its target's weight, 0..1): firm, so the land keeps its own shape
/// rather than stretching between the road and the far terrain.
const NEAR_WEIGHT: f32 = 0.85;
/// Near and far terrain blend over this many blocks either side of the seam.
const SEAM: f32 = 3.0;
/// How far past the seam the mountains' rise starts (`mountain`): before it only foothills.
const MOUNTAIN_FOOT: f32 = 10.0;
/// Where the barrier band starts, beyond the playable strip (plus up to `BAND_WOBBLE`).
pub const BAND_START: f32 = 6.0;
const BAND_WOBBLE: f32 = 14.0;
/// The road's own reach: the playable strip is at least this far either side of it.
const ROAD_REACH: f32 = 9.0;
/// The playable strip reaches at most this far either side of the road (besides the room
/// around what stands there).
const MAX_REACH: f32 = 32.0;
/// The road keeps the level it has inside a mountain this far out of each mouth.
const MOUTH_LEVEL: usize = 12;
/// Over this many route points away from where something holds the road at a level, the
/// land's own relief comes in under it (terrain v9: [`free_road`]).
const FREE_EASE: f32 = 16.0;
/// The barrier band's width.
pub const BAND_WIDTH: f32 = 7.0;
/// Past the end of the map's road the playable strip runs on only this far (and up to
/// `END_WANDER` further), rounding off to its width beside the road...
const END_REACH: f32 = 5.0;
const END_WANDER: f32 = 4.0;
/// ...and the band starts this much sooner there (a share of its usual start).
const END_BAND: f32 = 0.4;
/// The road's last points over which its end's rules come in.
const END_EASE: f32 = 16.0;
/// Blocks of road on each side of the centre line of an ordinary road (3 wide). Where the road
/// is wider or narrower, distances from it are measured as if it were an ordinary one
/// ([`RoadDist`]), so everything that keeps a distance from the road follows its width.
pub const ROAD_HALF: f32 = crate::layout::ROAD_HALF as f32;
/// Shoulders beside the road ease from its level to the land over this many blocks.
const SHOULDER: f32 = 5.0;
/// ...and over up to this many where the land is far above or below the road (a block and a
/// half per block of difference), so a road climbing a hill's flank isn't a stone dyke.
const SHOULDER_MAX: f32 = 12.0;
/// Solve resolution: one cell per `CELL` x `CELL` blocks.
const CELL: usize = 4;
/// Pull toward the local route level everywhere (per solve cell); its reach is about
/// `CELL / sqrt(SCREEN)` blocks.
const SCREEN: f32 = 0.01;
/// Pull of a full-strength target (per solve cell).
const STRONG: f32 = 50.0;
/// Free room around every site before the edge may start (so the land between a site and
/// the mountains stays gentle).
const SITE_ROOM: i32 = 9;
/// ...and beside an access road's edges.
const ACCESS_ROOM: i32 = 4;
/// How far past the band's start (the seam between near and far terrain) the invisible
/// barrier stands, per edge (`[cliffs, forest, sea]`): at the seam (nothing reachable lies in
/// far terrain), a block into the treeline, out in the water.
pub const RING: [f32; 3] = [0.0, 1.0, 5.0];
/// Invisible barriers rise this far above the highest place a player could stand nearby.
const BARRIER_HEADROOM: i32 = 4;
/// Water between a sea stack and the headland its bridge starts from, at least.
pub const STACK_GAP: i32 = 8;
/// A sea stack's default height above the sea (`Form::Pillar`'s).
pub const STACK_HEIGHT: i32 = 20;

/// The water between a sea stack `height` above the sea and the road's headland (terrain
/// v8): its bridge climbs from the road (about [`LAND`]) to the stack's top a block per row at
/// most, so a tall stack stands further out: the climb (its height less the land's 3) plus a
/// row, since its rounded rim stands a little inside its footprint (v8 reserved its height less
/// 5 and relied on steps cut into the rim, which a narrow stack has no room for).
pub fn stack_gap(height: i32) -> i32 {
    STACK_GAP.max(height - 2)
}
/// How far a wetland around a whole area spreads beyond the area's footprint.
const WETLAND_SPREAD: f32 = 22.0;
/// No water level marker.
pub const NO_WATER: i32 = i32::MIN;
/// The playable strip keeps this far from the line midway between two stretches of road that
/// came back toward each other (the ridge between them).
const RIDGE_CLEAR: f32 = 5.0;

/// Where each column is relative to the route (which may turn any way): the nearest route
/// point's tangent, the side of the road, how far along it, and the ridges between stretches
/// that came back toward each other.
pub struct RouteFrame {
    /// Unit tangent per route point (over a few points either way).
    pub tangent: Vec<(f32, f32)>,
    /// Signed distance from the road: negative on its left (looking along it).
    pub lat: Grid<f32>,
    /// How far along the route a column is (a route index): the nearest point's near the
    /// road, smoothed further out so it doesn't jump where the nearest point does (from one
    /// bend, or one stretch, to another).
    pub along: Grid<f32>,
    /// The line midway between two stretches of road heading opposite ways (or far apart
    /// along the route): neighbouring columns whose nearest points are far apart along it.
    pub ridge: Grid<bool>,
    /// The road's last point and the direction it ends in (over its last `END_EASE` points).
    end: (f32, f32),
    end_dir: (f32, f32),
}

impl RouteFrame {
    /// Where a column is past the end of the road: how far ahead of it (in the direction it
    /// ends in; `None` if not past it) and how far to its right.
    fn past_end(&self, x: i32, z: i32) -> Option<(f32, f32)> {
        let (dx, dz) = (x as f32 - self.end.0, z as f32 - self.end.1);
        let (tx, tz) = self.end_dir;
        let ahead = dx * tx + dz * tz;
        (ahead > 0.0).then_some((ahead, tx * dz - tz * dx))
    }

    pub fn new(route: &[(i32, i32, i32)], dr: &Grid<f32>, near: &Grid<i32>) -> RouteFrame {
        let n = route.len();
        let tangent: Vec<(f32, f32)> = (0..n)
            .map(|k| {
                let a = route[k.saturating_sub(4)];
                let b = route[(k + 4).min(n - 1)];
                let (dx, dz) = ((b.0 - a.0) as f32, (b.1 - a.1) as f32);
                let l = (dx * dx + dz * dz).sqrt();
                if l < 1e-6 {
                    (1.0, 0.0)
                } else {
                    (dx / l, dz / l)
                }
            })
            .collect();
        let mut lat = dr.like(0.0f32);
        let mut raw = dr.like(0.0f32);
        for i in 0..dr.v.len() {
            let k = near.v[i];
            if k < 0 {
                continue;
            }
            let (x, z) = dr.xz(i);
            let (rx, rz, _) = route[k as usize];
            let (tx, tz) = tangent[k as usize];
            let cross = tx * (z - rz) as f32 - tz * (x - rx) as f32;
            lat.v[i] = if cross < 0.0 { -dr.v[i] } else { dr.v[i] };
            raw.v[i] = k as f32;
        }
        // Two scales: a little smoothing near the road, much more far from it (where the
        // nearest point may jump from one stretch to another far along the route).
        let near_b = grid::blur(&grid::blur(&grid::blur(&raw, 8), 8), 8);
        let far_b = grid::blur(&grid::blur(&grid::blur(&raw, 24), 24), 24);
        let mut along = raw.clone();
        for i in 0..along.v.len() {
            let a = lerp(raw.v[i], near_b.v[i], smoothstep(4.0, 24.0, dr.v[i]));
            along.v[i] = lerp(a, far_b.v[i], smoothstep(24.0, 72.0, dr.v[i]));
        }
        let mut ridge = dr.like(false);
        for i in 0..dr.v.len() {
            let a = near.v[i];
            if a < 0 {
                continue;
            }
            for j in dr.neighbours(i) {
                let b = near.v[j];
                if b < 0 {
                    continue;
                }
                let gap = (a - b).unsigned_abs() as usize;
                if gap < 30 {
                    continue;
                }
                let (ta, tb) = (tangent[a as usize], tangent[b as usize]);
                if ta.0 * tb.0 + ta.1 * tb.1 < -0.5 || gap > 200 {
                    ridge.v[i] = true;
                }
            }
        }
        let last = |back: usize| {
            let p = route.get((n - 1).saturating_sub(back));
            p.map_or((0.0, 0.0), |p| (p.0 as f32, p.1 as f32))
        };
        let end = if n == 0 { (0.0, 0.0) } else { last(0) };
        let from = if n == 0 { end } else { last(END_EASE as usize) };
        let (dx, dz) = (end.0 - from.0, end.1 - from.1);
        let l = (dx * dx + dz * dz).sqrt();
        RouteFrame {
            tangent,
            lat,
            along,
            ridge,
            end,
            end_dir: if l < 1e-6 {
                (1.0, 0.0)
            } else {
                (dx / l, dz / l)
            },
        }
    }
}

/// How far every column is from a road, as if it were an ordinary one (3 wide): the distance
/// from its centre line less the blocks by which the road is wider than that on each side at
/// the column's nearest point (more where it is narrower). So whatever the road's width, its own
/// columns are within `ROAD_HALF + 0.5` and its outer ones at `ROAD_HALF`.
pub struct RoadDist {
    /// From its bed (what the terrain levels and keeps clear): for everything that only needs to
    /// know where the road is.
    pub bed: Grid<f32>,
    /// From its paving: for the road's own blocks.
    pub paved: Grid<f32>,
    /// The nearest point of its centre line (an index), or -1.
    pub near: Grid<i32>,
}

impl RoadDist {
    /// Of the road whose centre cells are labelled with their index, `width(k)` wide at point k.
    pub fn new(labels: &Grid<i32>, width: impl Fn(usize) -> RoadWidth) -> RoadDist {
        let (dist, near) = grid::distance_labelled(labels);
        let n = labels.v.iter().max().map_or(0, |&k| (k + 1) as usize);
        let from = |half: fn(RoadWidth) -> i32| {
            let mut out = dist.clone();
            for (v, &k) in out.v.iter_mut().zip(&near.v) {
                if k >= 0 {
                    *v = (*v - (half(width(k as usize)) as f32 - ROAD_HALF)).max(0.0);
                }
            }
            trim(&mut out, &near, n, &|k| half(width(k)));
            out
        };
        RoadDist {
            bed: from(|w| w.bed),
            paved: from(|w| w.paved),
            near,
        }
    }
}

/// Where a road changes width (`half(k)` blocks on each side at point k of `n`), one column alone may
/// stick out of its edge or be missing from it, as the points' columns meet at an angle: puts
/// those right. `dist` is the road's distances ([`RoadDist`]).
fn trim(dist: &mut Grid<f32>, near: &Grid<i32>, n: usize, half: &dyn Fn(usize) -> i32) {
    const REACH: usize = 4;
    let edge = ROAD_HALF + 0.5;
    let before = dist.clone();
    for (i, v) in dist.v.iter_mut().enumerate() {
        let k = near.v[i];
        if k < 0 || before.v[i] > ROAD_HALF + 3.0 {
            continue;
        }
        let k = k as usize;
        let here = half(k);
        let changes = (k.saturating_sub(REACH)..(k + REACH + 1).min(n)).any(|j| half(j) != here);
        if !changes {
            continue;
        }
        let on = before
            .neighbours(i)
            .filter(|&j| before.v[j] <= edge)
            .count();
        if before.v[i] <= edge && on <= 1 && here > 0 {
            *v = ROAD_HALF + 1.0;
        } else if before.v[i] > edge && on >= 3 {
            *v = ROAD_HALF;
        }
    }
}

/// The area a column belongs to along the route, the next one, and the blend toward it.
pub type AreaBlend = (u8, u8, f32);

/// What kind of water a column holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WaterKind {
    None,
    Sea,
    Lake,
    Marsh,
    River,
}

/// The shaped terrain: everything painting and layout need, per column.
#[derive(Clone, Debug)]
pub struct Shaped {
    /// The top solid block (the ground's surface).
    pub surface: Grid<i32>,
    /// The surface before sites were levelled.
    pub natural: Grid<i32>,
    /// The land before the road was laid (for measuring how far the road departs from it
    /// and how much earth it moves).
    pub land: Grid<i32>,
    /// The top water block, or [`NO_WATER`].
    pub water: Grid<i32>,
    /// Where a river steps down: the top of the fall into this column (falling water above its
    /// pool, flowing water on top), or [`NO_WATER`].
    pub fall: Grid<i32>,
    pub water_kind: Grid<WaterKind>,
    /// The road: 0 none, 1 road (painted), 2 shoulder.
    pub road: Grid<u8>,
    /// Road columns with a bottom slab on top of the surface (a half step).
    pub slab: Grid<bool>,
    /// Bridge deck y (on road columns over a river, a sea stack's bridge), or [`NO_WATER`].
    pub deck: Grid<i32>,
    /// The map's road and the access roads, column by column, for what draws them
    /// ([`crate::roads`]).
    pub roads: crate::roads::Columns,
    /// The villages' streets and lanes: their centre lines with their surface in half blocks; and the columns
    /// of their strips that are half a block higher than their ground ([`super::streets`]).
    pub streets: Vec<Vec<(i32, i32, i32)>>,
    pub half_steps: std::collections::BTreeSet<(i32, i32)>,
    /// The decks the road's build draws: its own bridges. (The terrain draws a sea stack's.)
    pub own_bridge: Grid<bool>,
    /// The columns of roads that are decks (`<road_bed deck>`), side paths' too: their build draws them.
    pub on_posts: Grid<bool>,
    /// How a deck block is shaped where a bridge climbs ([`STEP_FLAT`], [`STEP_SLAB`]: a
    /// bottom slab on it, or a stair: [`STEP_SOUTH`] and the others).
    pub deck_step: Grid<u8>,
    /// The top of the forest barrier on a column of the band, or [`NO_WATER`].
    pub wall: Grid<i32>,
    /// Distance from the playable strip (0 inside).
    pub strip: Grid<f32>,
    /// Where the barrier band starts for this column.
    pub band_start: Grid<f32>,
    /// Index into `areas` of the nearest area along the route, and the next one with a blend
    /// weight toward it (0..1).
    pub area_blend: Grid<(u8, u8, f32)>,
    /// How much a column's surroundings are edged by each kind (`[cliffs, forest, sea]`,
    /// summing to 1); the edge there is the largest.
    pub edges: Grid<[f32; 3]>,
    /// The top of an invisible barrier column (from the ground up), or [`NO_WATER`].
    pub barrier: Grid<i32>,
    /// The top of a bridge support (from the ground up to under the deck), or [`NO_WATER`].
    pub posts: Grid<i32>,
    /// The underside of a bridge's arch (masonry from there up to under the deck, air
    /// below), or [`NO_WATER`].
    pub arch: Grid<i32>,
    /// What is carved underground (tunnels, rooms, side passages).
    pub caves: super::cave::Caves,
    /// Blocks of rock standing over the heightfield: a cliff's lip jutting out, the rubble at
    /// its foot, the rock over a sea stack's notch: `(x, y, z)`.
    pub overhang: Vec<(i32, i32, i32)>,
    /// How far each column stands in front of a cliff's line (`cliff.rs`: the crags, the
    /// mountain over an underground stretch; from 1.5 behind it, over its rim, to its face's
    /// reach), or `f32::MAX`: not on a cliff's face.
    pub cliffs: Grid<f32>,
    /// Site footprints (vegetation keeps off them).
    pub occupied: Grid<bool>,
    /// Tidal flats (shallows): sand and mud a block under the water or just breaking it,
    /// seagrass.
    pub flats: Grid<bool>,
    pub areas: Vec<AreaInfo>,
    pub sites: BTreeMap<Path, SiteGround>,
    /// The route: (x, z, surface in half blocks).
    pub route: Vec<(i32, i32, i32)>,
    /// Columns over a mountain's stretch of road, its foot included (past the playable strip:
    /// the way through is the tunnel).
    pub mountain: Grid<bool>,
    /// How far along the route each column is (a route index; `RouteFrame::along`).
    pub along: Grid<f32>,
    /// Access roads (terrain v7): their centre lines from the road to the far end (a
    /// village's gate), with the surface in half blocks, as `route`.
    pub access: Vec<Vec<(i32, i32, i32)>>,
    /// Each hill's and mountain's top: the columns inside its outline.
    pub outlines: BTreeMap<Path, Vec<(i32, i32)>>,
    pub seed: u64,
}

/// Shapes the terrain for a skeleton and the sites standing on it.
pub fn shape(sk: &Skeleton, sites: &[SiteIn], seed: u64) -> Result<Shaped, Vec<Diagnostic>> {
    // The base land's road: from the landforms that hold it at a water level (a marsh, the
    // sea, shallows) but not from those standing up out of the land (a hill, a mountain, a sea
    // stack), which are added on top of the base land below (terrain v6).
    let absolute: Vec<Landform> = sk
        .landforms
        .iter()
        .filter(|l| !matches!(l.form, Form::Plateau | Form::Peak | Form::Pillar))
        .cloned()
        .collect();
    // Where the road is a deck: over water it stands on posts, and the water runs on under it.
    let deck_k: Vec<bool> = sk.reach.iter().map(|r| r.deck).collect();
    let half = super::profile::profile(&sk.route, &absolute, None, &deck_k, &[])?;
    let ((ex0, ez0), (ex1, ez1)) = sk.extent;
    let (x0, z0) = (ex0 - MARGIN, ez0 - MARGIN);
    let w = (ex1 - ex0 + 1 + 2 * MARGIN) as usize;
    let d = (ez1 - ez0 + 1 + 2 * MARGIN) as usize;
    let base: Grid<f32> = Grid::new(x0, z0, w, d, LAND as f32);

    // --- The route: centre cells labelled with their index, distance and nearest point.
    let mut labels = base.like(-1i32);
    let mut route: Vec<(i32, i32, i32)> = sk
        .route
        .iter()
        .zip(&half)
        .map(|(&(x, z), &h)| (x, z, h))
        .collect();
    for (k, &(x, z, _)) in route.iter().enumerate() {
        labels.set(x, z, k as i32);
        // Join diagonal steps (the corner between), as the painted road does.
        if k > 0 {
            let (px, pz, _) = route[k - 1];
            if px != x && pz != z {
                labels.set(x, pz, k as i32);
            }
        }
    }
    let width_at = |k: usize| sk.reach.get(k).copied().unwrap_or_default().width;
    let main = RoadDist::new(&labels, width_at);
    let (dr, near) = (&main.bed, &main.near);
    // Where each column is along the route and to which side (`RouteFrame`).
    let rf = RouteFrame::new(&route, dr, near);
    // Road inside a mountain (an underground area): the land over it isn't the road's.
    let under_k: Vec<bool> = (0..route.len())
        .map(|k| sk.undergrounds.iter().any(|u| u.holds_k(k)))
        .collect();
    let near_k = |x: i32, z: i32| -> Option<usize> {
        near.get(x, z).filter(|&k| k >= 0).map(|k| k as usize)
    };
    let under_at = |i: usize| -> bool { near.v[i] >= 0 && under_k[near.v[i] as usize] };
    // Where the road is level (what stands on it, where an access road leaves it), and how
    // free it is elsewhere to follow the land's own relief, per route point (terrain v9).
    let level_k = level_stretches(&route, sites, &sk.access, &main);
    let free_k = free_road(&sk.route, &sk.landforms, &deck_k, &under_k);
    let free_at = |i: usize| -> f32 {
        let k = near.v[i];
        if k < 0 { 0.0 } else { free_k[k as usize] }
    };
    let route_surf = |i: usize| -> f32 {
        let k = near.v[i];
        if k < 0 {
            LAND as f32
        } else {
            (route[k as usize].2 / 2) as f32
        }
    };
    // The ambient land level: the road's level without its local climbs (a lower envelope,
    // smoothed), so a hill the road climbs over still stands above the land around it.
    let ambient = ambient_levels(&route);
    // Away from the road the level comes from the road's stretch abreast (by x), averaged
    // over a window as wide as the distance, not from the nearest road point: far from a
    // winding road the nearest point jumps from one bend to another along lines across the
    // land, and the land stepped there (play-test of v4: seams of 1 to 3 blocks of bare
    // rock either side of the road at Emberwick).
    let mut prefix = vec![0.0f64; ambient.len() + 1];
    for (k, a) in ambient.iter().enumerate() {
        prefix[k + 1] = prefix[k] + f64::from(*a);
    }
    let abreast = |i: usize, dr: f32| -> Option<f32> {
        let n = ambient.len() as i32;
        if n == 0 {
            return None;
        }
        let k = (rf.along.v[i].round() as i32).clamp(0, n - 1);
        let r = (0.8 * dr).round() as i32;
        let (lo, hi) = ((k - r).max(0), (k + r).min(n - 1));
        let sum = prefix[hi as usize + 1] - prefix[lo as usize];
        Some((sum / f64::from(hi - lo + 1)) as f32)
    };
    let k_valley = noise::sub(seed, "valley");
    let mut reference: Vec<f32> = (0..w * d)
        .map(|i| {
            let k = near.v[i];
            let a = if k < 0 {
                LAND as f32
            } else {
                let at = ambient[k as usize];
                abreast(i, dr.v[i]).map_or(at, |far| lerp(at, far, smoothstep(4.0, 24.0, dr.v[i])))
            };
            // The land rises gently away from the road, as in a valley.
            let (x, z) = base.xz(i);
            let slope = 0.12 + 0.1 * noise::fbm(k_valley, x as f32, z as f32, 80.0, 2);
            a + slope * (dr.v[i] - 10.0).max(0.0)
        })
        .collect();

    // --- The playable strip: room either side of the road, about as wide as the area but
    // opening into bays and narrowing between them, plus whatever stands beside the road.
    let (area_blend, edges) = blend_by_route(
        &base,
        &sk.areas,
        dr,
        &rf.along,
        route.len(),
        noise::sub(seed, "borders"),
    );
    let k_reach = noise::sub(seed, "reach");
    // How much the rules for the road's end hold at a column (0..1): past it, where its last
    // points are the nearest road. Not round a hill, a lake or the like (they keep their room)
    // nor where the road ends inside a mountain.
    let free_forms: Vec<&Landform> = sk
        .landforms
        .iter()
        .filter(|l| matches!(l.form, Form::Plateau | Form::Peak | Form::Basin) && !l.wraps_area)
        .collect();
    let n_route = route.len() as f32;
    let at_end = |i: usize| -> f32 {
        let k = near.v[i];
        if k < 0 || under_k.last() == Some(&true) {
            return 0.0;
        }
        let late = ((k as f32 - (n_route - 1.0 - END_EASE)) / END_EASE).clamp(0.0, 1.0);
        let (x, z) = base.xz(i);
        if late <= 0.0 || free_forms.iter().any(|l| rect_sd(l, x, z) <= 4.0) {
            return 0.0;
        }
        late
    };
    let mut inside = base.like(false);
    for (i, v) in inside.v.iter_mut().enumerate() {
        let (a, _, _) = area_blend.v[i];
        let k = near.v[i];
        // As wide as the area on this side of the road (at most `MAX_REACH`: a wide area is
        // wide for what stands in it, which keeps its own room below); an underground area's
        // ends are only the road (its width is inside the mountain).
        let half = sk.areas.get(a as usize).map_or(ROAD_REACH, |a| {
            if sk.undergrounds.iter().any(|u| u.path == a.path) {
                ROAD_REACH
            } else {
                // Its own room abreast (on a connecting road: at the area's nearest end).
                let k = (k.max(0) as usize).clamp(a.along.0, a.along.1);
                let r = sk.reach.get(k).copied().unwrap_or_default();
                let side = if rf.lat.v[i] < 0.0 { r.left } else { r.right };
                (side as f32).min(MAX_REACH)
            }
        });
        let (x, z) = base.xz(i);
        let n = noise::fbm(k_reach, x as f32, z as f32, 70.0, 3) * 0.5 + 0.5;
        let in_mountain = k >= 0 && under_k[k as usize];
        let reach = ROAD_REACH.max(half * (0.5 + 0.7 * n));
        // Past the road's end the land ends soon: half an oval, as wide as the strip beside
        // the road.
        let off = match rf.past_end(x, z) {
            Some((ahead, lat)) => {
                let wander = noise::fbm(k_reach ^ 1, x as f32, z as f32, 14.0, 2) * 0.5 + 0.5;
                let ahead = ahead * reach / (END_REACH + END_WANDER * wander);
                let oval = (lat * lat + ahead * ahead).sqrt();
                lerp(dr.v[i], oval.max(dr.v[i]), at_end(i))
            }
            None => dr.v[i],
        };
        if off <= reach && !in_mountain {
            *v = true;
        }
    }
    // ...and whatever stands beside it (not what stands inside a mountain).
    for st in sites.iter().filter(|s| s.room.is_none()) {
        // At the foot of a mountain over an underground area (a tunnel mouth), only a little:
        // beyond is the mountain, not room to wander up its flank.
        let lead = super::cave::MOUNTAIN_LEAD as usize;
        let at_mountain =
            near_k((st.min.0 + st.max.0) / 2, (st.min.1 + st.max.1) / 2).is_some_and(|k| {
                sk.undergrounds
                    .iter()
                    .any(|u| k + lead >= u.k_in && k <= u.k_out + lead)
            });
        let pad = if st.single || at_mountain {
            3
        } else {
            SITE_ROOM
        };
        for z in st.min.1 - pad..=st.max.1 + pad {
            for x in st.min.0 - pad..=st.max.0 + pad {
                if !near_k(x, z).is_some_and(|k| under_k[k]) {
                    inside.set(x, z, true);
                }
            }
        }
    }
    // ...and the access roads, which wind across their hillsides (the barrier would cross one
    // that swings out past the hill's own room).
    for (cells, road) in &sk.access {
        let room = road.bed + ACCESS_ROOM;
        for &(cx, cz) in cells {
            for z in cz - room..=cz + room {
                for x in cx - room..=cx + room {
                    if !near_k(x, z).is_some_and(|k| under_k[k]) {
                        inside.set(x, z, true);
                    }
                }
            }
        }
    }
    // ...and the side paths through a marsh, whose water would end at the treeline.
    let marshes: Vec<&Landform> = sk
        .landforms
        .iter()
        .filter(|l| l.form == Form::Wetland && l.wraps_area)
        .collect();
    for &(cx, cz) in &sk.paths {
        if marshes.iter().any(|l| rect_sd(l, cx, cz) <= 0.0) {
            for z in cz - SITE_ROOM..=cz + SITE_ROOM {
                for x in cx - SITE_ROOM..=cx + SITE_ROOM {
                    inside.set(x, z, true);
                }
            }
        }
    }
    // Between two stretches of road that came back toward each other (a switchback, a loop),
    // a ridge: the playable strip stops short of the line midway between them, and the band
    // (mountains, forest, barrier) starts before it.
    let to_ridge = grid::distance(&rf.ridge);
    for (i, v) in inside.v.iter_mut().enumerate() {
        if to_ridge.v[i] < RIDGE_CLEAR && dr.v[i] > ROAD_HALF + 2.0 {
            *v = false;
        }
    }
    for st in sites.iter().filter(|s| s.room.is_none()) {
        for z in st.min.1 - 1..=st.max.1 + 1 {
            for x in st.min.0 - 1..=st.max.0 + 1 {
                inside.set(x, z, true);
            }
        }
    }
    let strip = grid::distance(&inside);
    let k_band = noise::sub(seed, "band");
    let mut band_start = base.like(0.0f32);
    for i in 0..w * d {
        let (x, z) = base.xz(i);
        let n = noise::fbm(k_band, x as f32, z as f32, 50.0, 3) * 0.5 + 0.5;
        band_start.v[i] = BAND_START + BAND_WOBBLE * n;
        if let Some((ahead, lat)) = rf.past_end(x, z) {
            let dead = smoothstep(0.0, 1.0, ahead / (ahead * ahead + lat * lat).sqrt());
            band_start.v[i] *= lerp(1.0, END_BAND, dead * at_end(i));
        }
    }

    // By a ridge between two stretches: the band starts so its barrier ring is on the ridge.
    for i in 0..w * d {
        let r = to_ridge.v[i];
        if r < 40.0 {
            let cap = (strip.v[i] + r - RING[0] - 1.0).max(1.0);
            band_start.v[i] = band_start.v[i].min(cap);
        }
    }

    // --- Areas along the route, for ambience (roughness, edge, biome).
    let rough = |i: usize| -> f32 {
        let (a, b, t) = area_blend.v[i];
        lerp(
            sk.areas.get(a as usize).map_or(0.3, |a| a.roughness),
            sk.areas.get(b as usize).map_or(0.3, |a| a.roughness),
            t,
        )
    };
    let edge_at = |i: usize| -> Edge { edge_of(&edges.v[i]) };

    // --- Background targets, alpha-composited (later wins where it is strong).
    let mut tgt = base.like(0.0f32);
    let mut wgt = base.like(0.0f32);
    let over = |tgt: &mut Grid<f32>, wgt: &mut Grid<f32>, i: usize, t: f32, a: f32| {
        if a <= 0.0 {
            return;
        }
        tgt.v[i] = if wgt.v[i] <= 0.0 {
            t
        } else {
            lerp(tgt.v[i], t, a)
        };
        wgt.v[i] += a * (1.0 - wgt.v[i]);
    };
    let seas: Vec<&Landform> = sk
        .landforms
        .iter()
        .filter(|l| l.form == Form::Sea)
        .collect();
    let mut sea_side = base.like(f32::MIN);
    for lf in &seas {
        for i in 0..w * d {
            let (x, z) = base.xz(i);
            let s = sea_distance(lf, &rf, i, x, z, route.len());
            if s > sea_side.v[i] {
                sea_side.v[i] = s;
            }
        }
    }
    // How far each column is from the sea (the sea beside a shore, or beyond a sea edge):
    // mountains ease down toward it instead of standing in it.
    let mut wet_target = base.like(false);
    for i in 0..w * d {
        let sea_edge = edges.v[i][Edge::Sea.index()] >= 0.5 && strip.v[i] > band_start.v[i] - 2.0;
        wet_target.v[i] = sea_side.v[i] > 0.0 || sea_edge;
    }
    let to_sea = grid::distance(&wet_target);
    // The land comes down to the water: near the sea the valley's sides sink toward a low
    // shore (rocks and shelves, not a cut-off slope).
    let k_shore = noise::sub(seed, "shore");
    for (i, r) in reference.iter_mut().enumerate() {
        let (x, z) = base.xz(i);
        let wander = 6.0 * noise::fbm(k_shore, x as f32, z as f32, 30.0, 2);
        let low = SEA_LEVEL as f32 + 1.5;
        if *r > low {
            *r = lerp(low, *r, smoothstep(0.0, 30.0, to_sea.v[i] + wander));
        }
    }
    let k_mtn = noise::sub(seed, "mountains");
    let k_hill = noise::sub(seed, "hills");
    let k_near = noise::sub(seed, "near");
    // The near land, everywhere (beyond the seam it is what the far terrain stands on): the
    // base level with the near land's own character (`near_relief`). Calm by the road only
    // where something holds the road at a level; elsewhere the relief runs on under the road
    // (terrain v9: v6 to v8 calmed it everywhere, so the road had no relief to follow).
    let near_land: Vec<f32> = reference
        .iter()
        .enumerate()
        .map(|(i, &r)| {
            let (x, z) = base.xz(i);
            let calm = smoothstep(3.0, 14.0, dr.v[i]).max(free_at(i));
            let shore = smoothstep(2.0, 20.0, to_sea.v[i]);
            r + calm * shore * (0.5 + rough(i)) * near_relief(k_near, x as f32, z as f32)
        })
        .collect();
    // How far each column stands in front of a cliff's line (the crags, the mountain over an
    // underground stretch), on its face and rim: its lip and rubble come last.
    let mut cliffs = base.like(f32::MAX);
    for (i, &r) in near_land.iter().enumerate() {
        let (x, z) = base.xz(i);
        let (fx, fz) = (x as f32, z as f32);
        let ds = strip.v[i];
        let d0 = band_start.v[i];
        // Near terrain: a real target everywhere (not a flat floor: the land has its own
        // relief), except over a mountain's stretch of road.
        if !under_at(i) {
            over(&mut tgt, &mut wgt, i, r, NEAR_WEIGHT);
        }
        // Far terrain past the seam, measured from the near land there: behind cliffs,
        // mountains; behind a forest, wooded hills; beyond a sea edge, the sea floor. They
        // blend where areas' edges differ; near and far blend only at the seam.
        let e = ds - d0;
        let [c, f, sw] = edges.v[i];
        let (mut t, mut a) = (0.0, 0.0);
        let coast = coast_factor(to_sea.v[i], fx, fz, k_hill);
        let seam = smoothstep(-SEAM, SEAM, e);
        if c > 0.0 {
            t += c * (r + coast * mountain(e, fx, fz, k_mtn, k_hill));
            a += c * seam;
            // On a crag's face (its lip and rubble, below).
            let (_, s, high) = crag(e, fx, fz, k_mtn);
            if c >= 0.5 && coast * high > 2.0 && s > -1.5 && s < CRAG_FRONT {
                cliffs.v[i] = s;
            }
        }
        if f > 0.0 {
            let body = noise::eroded(k_hill, fx, fz, 70.0, 4) * 0.5 + 0.5;
            t += f * (r + 1.0 + smoothstep(4.0, 60.0, e) * (6.0 + 16.0 * body));
            a += f * seam;
        }
        if sw > 0.0 {
            t += sw * (SEA_LEVEL as f32 - 2.0 - (0.35 * e.max(0.0)).min(9.0));
            a += sw * smoothstep(-9.0, 2.0, e);
        }
        over(&mut tgt, &mut wgt, i, t, a);
    }
    for i in 0..w * d {
        let s = sea_side.v[i];
        if s > -10.0 {
            let t = SEA_LEVEL as f32 - 1.0 - (1.0 + 0.3 * s.max(0.0)).min(10.0);
            over(&mut tgt, &mut wgt, i, t, smoothstep(-3.0, 4.0, s));
        }
    }
    let k_pool = noise::sub(seed, "pools");
    for lf in sk.landforms.iter().filter(|l| l.form == Form::Wetland) {
        let spread = if lf.wraps_area { WETLAND_SPREAD } else { 0.0 };
        // Its edge eases over a width that grows with how far the land beyond stands above
        // (or below) it (`ease_width`), so the far terrain rises from it, never a wall.
        let level = lf.top as f32;
        for_near(
            &base,
            lf,
            16 + spread as i32 + EASE_MAX as i32,
            |i, x, z| {
                let sd = rect_sd(lf, x, z) - spread;
                let width = ease_width(16.0, tgt.v[i] - level);
                let a = 1.0 - smoothstep(0.0, width, sd);
                over(&mut tgt, &mut wgt, i, level, a);
            },
        );
    }
    // The road's corridor: at the first pass's level where something holds the road there,
    // with the near land's relief on top where it is free (the second pass follows it).
    for i in (0..w * d).filter(|&i| !under_at(i)) {
        let a = 1.0 - smoothstep(3.0, 14.0, dr.v[i]);
        let relief = near_land[i] - reference[i];
        over(
            &mut tgt,
            &mut wgt,
            i,
            route_surf(i) + free_at(i) * relief,
            a,
        );
    }

    // --- The solve, at a quarter resolution.
    let (cw, cd) = (w.div_ceil(CELL), d.div_ceil(CELL));
    let mut ca = Grid::new(0, 0, cw, cd, 0.0f32);
    let mut ct = Grid::new(0, 0, cw, cd, 0.0f32);
    for cz in 0..cd {
        for cx in 0..cw {
            let (mut sw, mut swt, mut sr, mut n) = (0.0f32, 0.0f32, 0.0f32, 0.0f32);
            for z in cz * CELL..((cz + 1) * CELL).min(d) {
                for x in cx * CELL..((cx + 1) * CELL).min(w) {
                    let i = z * w + x;
                    sw += wgt.v[i];
                    swt += wgt.v[i] * tgt.v[i];
                    sr += reference[i];
                    n += 1.0;
                }
            }
            let a = STRONG * sw / n;
            let j = cz * cw + cx;
            ca.v[j] = a + SCREEN;
            ct.v[j] = (STRONG * swt / n + SCREEN * sr / n) / (a + SCREEN);
        }
    }
    let solved = super::solve::membrane(&ca, &ct);
    let mut h = base.clone();
    for i in 0..w * d {
        let (x, z) = ((i % w) as f32, (i / w) as f32);
        let b = solved.sample((x + 0.5) / CELL as f32 - 0.5, (z + 0.5) / CELL as f32 - 0.5);
        let a = wgt.v[i];
        h.v[i] = lerp(b, tgt.v[i], a * a);
    }

    // --- Landforms, blended in locally.
    // Shallows keep clear of what stands beside them (anything not on shallows).
    let shallows: Vec<&Landform> = sk
        .landforms
        .iter()
        .filter(|l| l.form == Form::Flats)
        .collect();
    let mut standing = base.like(false);
    if !shallows.is_empty() {
        for s in sites.iter().filter(|s| {
            s.room.is_none() && !shallows.iter().any(|l| s.path.0.starts_with(&l.path.0))
        }) {
            for z in s.min.1..=s.max.1 {
                for x in s.min.0..=s.max.0 {
                    standing.set(x, z, true);
                }
            }
        }
    }
    let dry = grid::distance(&standing);
    // What stands on stilts in a marsh stands in its water.
    let mut on_stilts = base.like(false);
    for s in sites.iter().filter(|s| s.contact == Contact::Stilts) {
        for z in s.min.1..=s.max.1 {
            for x in s.min.0..=s.max.0 {
                on_stilts.set(x, z, true);
            }
        }
    }
    let stilts = grid::distance(&on_stilts);
    let decked = |i: usize| near.v[i] >= 0 && deck_k.get(near.v[i] as usize) == Some(&true);
    let flats_frame = FlatsAt {
        decked: &decked,
        dr,
        rf: &rf,
        strip: &strip,
        band_start: &band_start,
        edges: &edges,
        dry: &dry,
    };
    let mut plan = base.like(NO_WATER); // the water level each column is meant to have
    let mut plan_kind = base.like(WaterKind::None);
    let mut tops = base.like(0.0f32); // how much a column is a landform's top (less detail)
    for i in 0..w * d {
        let sea_edge = edges.v[i][Edge::Sea.index()] >= 0.5 && strip.v[i] > band_start.v[i] - 8.0;
        if sea_side.v[i] > 0.0 || sea_edge {
            plan.v[i] = SEA_LEVEL;
            plan_kind.v[i] = WaterKind::Sea;
        }
    }
    // The landforms whose height is absolute first (a marsh, shallows, a sea stack, a ridge),
    // then hills and mountains, which rise from the base land around them (terrain v6): each
    // measures the land round its footprint (the median of a ring of near land, not the sea),
    // in tree order, so one standing on another measures from the other's top; its top is
    // that plus its rise. Lakes last (they sink into whatever is there).
    let mut forms: Vec<Landform> = sk.landforms.clone();
    let mut order: Vec<usize> = (0..forms.len()).collect();
    order.sort_by_key(|&j| {
        let l = &forms[j];
        let stage = if l.form == Form::Basin {
            2
        } else {
            usize::from(l.form.relative())
        };
        // (Relative ones keep tree order.)
        let top = if stage == 1 { 0 } else { l.top };
        (stage, top, if stage == 1 { j } else { 0 }, l.min)
    });
    // A lake's water sits two below the road beside it: the road as the landforms want it
    // (hills included), worked out once they are measured.
    let mut lake_road: Option<Vec<(i32, i32, i32)>> = None;
    let mut outlines: BTreeMap<Path, Vec<(i32, i32)>> = BTreeMap::new();
    for j in order {
        if forms[j].form == Form::Basin && lake_road.is_none() {
            let half1 = super::profile::profile(&sk.route, &forms, None, &deck_k, &[])?;
            lake_road = Some(
                route
                    .iter()
                    .zip(&half1)
                    .map(|(&(x, z, _), &h)| (x, z, h))
                    .collect(),
            );
        }
        if forms[j].form.relative() {
            let rise = forms[j].top - LAND;
            let around = ring_median(&h, &forms[j], |i| {
                strip.v[i] < band_start.v[i]
                    && sea_side.v[i] <= 0.0
                    && plan_kind.v[i] != WaterKind::Sea
            });
            // One in a marsh rises from its water.
            let (cx, cz) = forms[j].centre();
            let around = match base.idx(cx as i32, cz as i32) {
                Some(i) if plan_kind.v[i] == WaterKind::Marsh => around.max(plan.v[i] as f32),
                _ => around,
            };
            forms[j].top = around.round() as i32 + rise;
            raise(&mut h, &mut tops, &forms[j], around, &base);
            // Its top's outline (the columns inside it), for tests and reports.
            let lf = &forms[j];
            let mut cells = Vec::new();
            for_near(&base, lf, lf.skirt, |_, x, z| {
                if top_sd(lf, x, z) <= 0.0 {
                    cells.push((x, z));
                }
            });
            outlines.insert(lf.path.clone(), cells);
            continue;
        }
        let lf = &forms[j];
        match lf.form {
            Form::Plateau | Form::Peak | Form::Pillar => {
                let (cx, cz) = lf.centre();
                let around = base
                    .idx(cx as i32, cz as i32)
                    .map_or(LAND as f32, |i| reference[i]);
                raise(&mut h, &mut tops, lf, around, &base)
            }
            Form::Ridge => ridge(&mut h, lf, &rf, &sk.reach, &reference, &base),
            Form::Wetland => {
                let hills: Vec<&Landform> = sk
                    .landforms
                    .iter()
                    .filter(|l| l.form.relative() && !l.wraps_area)
                    .collect();
                let at = MarshAt {
                    strip: &strip,
                    band_start: &band_start,
                    dr,
                    decked: &decked,
                    stilts: &stilts,
                    hills: &hills,
                };
                wetland(&mut h, &mut plan, &mut plan_kind, lf, &base, k_pool, &at)
            }
            Form::Basin => {
                let road = lake_road.as_deref().unwrap_or(&route);
                let under = super::profile::crossed(&sk.route, lf)
                    .is_some_and(|(a, b)| deck_k[a..=b].contains(&true));
                let level = basin(
                    &mut h,
                    &mut plan,
                    &mut plan_kind,
                    lf,
                    road,
                    near,
                    &base,
                    under,
                );
                forms[j].top = level;
            }
            Form::Flats => flats(
                &mut h,
                &mut plan,
                &mut plan_kind,
                &mut tops,
                lf,
                &flats_frame,
                &base,
            ),
            Form::Sea | Form::Channel => {}
        }
    }

    // --- Detail: eroded-looking noise, scaled by roughness, little on tops or by a held road.
    let mut detailed = base.like(0.0f32);
    let k_detail = noise::sub(seed, "detail");
    let k_fine = noise::sub(seed, "fine");
    for i in 0..w * d {
        let (x, z) = base.xz(i);
        let (fx, fz) = (x as f32, z as f32);
        let near_road = if under_at(i) {
            1.0
        } else {
            // (Calm by the road where something holds it at a level.)
            0.25 + 0.75 * smoothstep(3.0, 14.0, dr.v[i]).max(free_at(i))
        };
        let wild = smoothstep(band_start.v[i], band_start.v[i] + 30.0, strip.v[i]);
        let wet = if plan.v[i] != NO_WATER && plan_kind.v[i] != WaterKind::Sea {
            0.2
        } else {
            1.0
        };
        let amp = (0.8 + 3.5 * rough(i)) * near_road * (1.0 - tops.v[i]) * wet + 5.0 * wild;
        let n =
            noise::eroded(k_detail, fx, fz, 56.0, 5) + 0.25 * noise::fbm(k_fine, fx, fz, 9.0, 2);
        h.v[i] += amp * n;
        // (The mountain over an underground stretch stands on the land with this detail.)
        detailed.v[i] = amp * n;
    }
    for (d, l) in detailed.v.iter_mut().zip(&near_land) {
        *d += l;
    }

    // --- River valleys (the road then dips to its bridges).
    let courses: Vec<(&Landform, Course)> = sk
        .landforms
        .iter()
        .filter(|l| l.form == Form::Channel)
        .filter_map(|lf| {
            river_course(lf, &route, &sk.reach, &rf, near, &strip, &band_start, &base)
                .map(|c| (lf, c))
        })
        .collect();
    for (lf, c) in &courses {
        river_valley(&mut h, lf, c);
    }

    // --- The road again, now following the shaped land where nothing else is asked of it.
    let along: Vec<f32> = route
        .iter()
        .enumerate()
        .map(|(k, &(x, z, _))| {
            // Across the road (its normal), a block past its edges.
            let (tx, tz) = rf.tangent[k];
            let w = width_at(k).bed + 1;
            let s: f32 = (-w..=w)
                .map(|o| h.sample(x as f32 - tz * o as f32, z as f32 + tx * o as f32))
                .sum();
            s / (2 * w + 1) as f32
        })
        .collect();
    let mut along = smooth_line(&along, 5);
    // Inside a mountain the road is level where something stands on it (a gallery, the hall,
    // a shrine: rigid pieces) and through its mouths, and slopes gently in the natural cave
    // between them, from the land's level at one mouth to the land's level at the other (v4
    // kept one level all through; play-test: natural stretches of cave slope).
    let mut k = 0;
    while k < along.len() {
        if !under_k[k] {
            k += 1;
            continue;
        }
        let a = k;
        while k < along.len() && under_k[k] {
            k += 1;
        }
        // Through its mouths: what stands at a mouth (a portal, its forecourt) is level with
        // the road through it, so the road climbs before it, not under it.
        let (a, b) = (
            a.saturating_sub(MOUTH_LEVEL),
            (k + MOUTH_LEVEL).min(along.len()),
        );
        let floor = SEA_LEVEL as f32 + 2.0;
        let before = along[a.saturating_sub(1)].max(floor).round();
        let after = along[b.min(along.len() - 1)].max(floor).round();
        // What stands on the road (not beside it, like the hall's side chambers): the run of
        // road through its footprint (grown by a block), as indices into this stretch.
        let pieces: Vec<(i32, i32)> = sites
            .iter()
            .filter(|st| st.room.is_some())
            .filter_map(|st| {
                let on = |k: &usize| {
                    let (x, z, _) = route[*k];
                    (st.min.0 - 1..=st.max.0 + 1).contains(&x)
                        && (st.min.1 - 1..=st.max.1 + 1).contains(&z)
                };
                let first = (a..b).find(on)?;
                let last = (a..b).rev().find(on)?;
                (first > a && last + 1 < b).then_some(((first - a) as i32, (last - a) as i32))
            })
            .collect();
        let levels = underground_levels(&route[a..b], before, after, &pieces, seed);
        along[a..b].copy_from_slice(&levels);
    }
    // Where it crosses a river, the road keeps high enough for a block of air between the
    // deck and water at the sea's level (a river meeting the sea can't run lower).
    for (lf, _) in &courses {
        let (a, b) = (lf.along.0.saturating_sub(8), lf.along.1 + 8);
        for (k, v) in along.iter_mut().enumerate() {
            if (a..=b).contains(&k) {
                *v = v.max(SEA_LEVEL as f32 + 2.0);
            }
        }
    }
    let half2 = super::profile::profile(&sk.route, &forms, Some(&along), &deck_k, &level_k)?;
    for (r, &hh) in route.iter_mut().zip(&half2) {
        r.2 = hh;
    }
    // Where it is at a deck's level: boards right up to the shore's, over dry ground too.
    let levels = super::profile::deck_levels(&sk.route, &forms, &deck_k, true);
    let held: Vec<bool> = levels
        .iter()
        .zip(&half2)
        .map(|(l, h)| *l == Some(*h))
        .collect();

    // --- Rivers.
    let mut deck = base.like(NO_WATER);
    let mut on_posts = base.like(false); // the road's own decks, not its bridges over rivers
    let mut channel = base.like(NO_WATER); // river water level per channel column
    for (lf, c) in &courses {
        let near_sea = (c.za..=c.zb).any(|z| {
            let (x, zz) = c.xz(c.at(z), z);
            h.idx(x, zz)
                .is_some_and(|i| sea_side.v[i] > 0.0 || plan_kind.v[i] == WaterKind::Sea)
        });
        river(&mut h, &mut channel, lf, c, &route, &sk.reach, near_sea);
    }
    for i in 0..w * d {
        if channel.v[i] != NO_WATER {
            plan.v[i] = channel.v[i];
            plan_kind.v[i] = WaterKind::River;
        }
    }

    // --- Underground: what is carved inside the mountains.
    let rooms: Vec<super::cave::Site<'_>> = sites
        .iter()
        .filter_map(|s| {
            s.room.as_ref().map(|room| super::cave::Site {
                min: s.min,
                max: s.max,
                room,
            })
        })
        .collect();
    let caves = super::cave::plan(
        &base,
        &sk.undergrounds,
        &rooms,
        &route,
        &sk.reach,
        &main,
        seed,
    );

    let land: Grid<i32> = Grid {
        x0,
        z0,
        w,
        d,
        v: h.v.iter().map(|v| v.round() as i32).collect(),
    };
    // --- The route, exactly.
    let mut road = base.like(0u8);
    let mut slab = base.like(false);
    lay_road(
        &mut h,
        &mut road,
        &mut slab,
        &mut deck,
        &channel,
        &main,
        &route,
        &under_k,
        None,
        None,
        Some(Decks {
            at: &decked,
            held: &held,
            plan: &plan,
            plan_kind: &plan_kind,
            on_posts: &mut on_posts,
        }),
    );
    // --- Access roads (a hill's, up to its village's gate), on the land as it is now.
    let (access, widths): (Vec<_>, Vec<RoadWidth>) = access_routes(&sk.access, &h, &route, &main)
        .into_iter()
        .unzip();
    let access_dist: Vec<RoadDist> = access
        .iter()
        .zip(&widths)
        .map(|(a, &width)| {
            let mut labels = base.like(-1i32);
            for (k, &(x, z, _)) in a.iter().enumerate() {
                labels.set(x, z, k as i32);
            }
            RoadDist::new(&labels, |_| width)
        })
        .collect();
    let main_road = road.clone();
    for (a, dist) in access.iter().zip(&access_dist) {
        let flat = vec![false; a.len()];
        lay_road(
            &mut h,
            &mut road,
            &mut slab,
            &mut deck,
            &channel,
            dist,
            a,
            &flat,
            None,
            Some(&main_road),
            None,
        );
    }

    // --- Sites: each gets a level that disturbs least, blended in softly.
    let mut hi: Grid<i32> = Grid {
        x0,
        z0,
        w,
        d,
        v: h.v.iter().map(|v| v.round() as i32).collect(),
    };
    let natural = hi.clone();
    let mut occupied = base.like(false);
    let surface_sites: Vec<SiteIn> = sites.iter().filter(|s| s.room.is_none()).cloned().collect();
    let mut site_grounds = level_sites(
        &mut h,
        &hi,
        &plan,
        &road,
        &deck,
        &channel,
        &mut occupied,
        &surface_sites,
        seed,
        &|i| plan_kind.v[i] == WaterKind::Marsh,
    );
    // Paths (streets, side paths) are kept clear like the sites: plants and trees keep off.
    for &(x, z) in sk.paths.iter().chain(&sk.verges) {
        if let Some(i) = occupied.idx(x, z) {
            occupied.v[i] = true;
        }
    }
    // What stands inside a mountain stands on its carved floor.
    for s in sites.iter().filter(|s| s.room.is_some()) {
        let c = (s.min.0 + s.max.0) / 2;
        let c = (c, (s.min.1 + s.max.1) / 2);
        let floor = caves
            .cells
            .get(c.0, c.1)
            .filter(|c| c.carved())
            .map_or_else(
                || near_k(c.0, c.1).map_or(LAND, |k| route[k].2.div_euclid(2)),
                |c| c.floor,
            );
        site_grounds.insert(
            s.path.clone(),
            SiteGround {
                floor_y: floor + 1,
                min: s.min,
                max: s.max,
                natural_min: floor,
                natural_max: floor,
                wet: false,
            },
        );
    }
    // The mountain over it, ending in a cliff along its foot.
    let rise = |i: usize, e: f32| -> f32 {
        let (x, z) = base.xz(i);
        let (fx, fz) = (x as f32, z as f32);
        coast_factor(to_sea.v[i], fx, fz, k_hill) * mountain_body(e, fx, fz, k_mtn, k_hill)
    };
    let ground = super::cave::Ground {
        dr,
        paved: &main.paved,
        along: &rf.along,
        route: &route,
        land: &detailed,
        rise: &rise,
        placed: &grid::distance(&occupied),
    };
    super::cave::mountain(&caves, &mut h, &ground, &mut cliffs, seed);
    lay_road(
        &mut h,
        &mut road,
        &mut slab,
        &mut deck,
        &channel,
        &main,
        &route,
        &under_k,
        Some(&occupied),
        None,
        Some(Decks {
            at: &decked,
            held: &held,
            plan: &plan,
            plan_kind: &plan_kind,
            on_posts: &mut on_posts,
        }),
    );
    for (a, dist) in access.iter().zip(&access_dist) {
        let flat = vec![false; a.len()];
        lay_road(
            &mut h,
            &mut road,
            &mut slab,
            &mut deck,
            &channel,
            dist,
            a,
            &flat,
            Some(&occupied),
            Some(&main_road),
            None,
        );
    }
    for (i, v) in hi.v.iter_mut().enumerate() {
        *v = h.v[i].round() as i32;
    }
    // Under what a site stands on the ground (its blocks' foot, `SiteIn::stands`) the ground
    // is exactly its level; elsewhere in its footprint (a forecourt's paving, the air under
    // an arch) it may be lower but never pokes up into it (terrain v8: v6 levelled the whole
    // footprint of a small prop or a portal exactly, a flat pad). Not where a mountain stands
    // over carved space: a tunnel mouth's back is set into the cliff.
    for s in surface_sites
        .iter()
        .filter(|s| !s.single && s.contact == Contact::Level)
        .filter(|s| {
            let on_road = (s.min.1..=s.max.1)
                .any(|z| (s.min.0..=s.max.0).any(|x| road.get(x, z).is_some_and(|r| r == 1)));
            !eased(s, on_road)
        })
    {
        let Some(sg) = site_grounds.get(&s.path) else {
            continue;
        };
        let stands: Option<std::collections::BTreeSet<(i32, i32)>> =
            s.stands.as_ref().map(|v| v.iter().copied().collect());
        for z in sg.min.1..=sg.max.1 {
            for x in sg.min.0..=sg.max.0 {
                if let Some(i) = hi.idx(x, z)
                    && road.v[i] == 0
                    && channel.v[i] == NO_WATER
                    && !under_at(i)
                {
                    if stands.as_ref().is_none_or(|st| st.contains(&(x, z))) {
                        hi.v[i] = sg.floor_y - 1;
                    } else {
                        hi.v[i] = hi.v[i].min(sg.floor_y - 1);
                    }
                }
            }
        }
    }
    super::cave::enforce(&caves, &mut hi);
    // Over shallows only the road itself stays up: beside it the water comes right to the
    // causeway's stones (what stands there builds them down to the bed).
    let mut flats_at = base.like(false);
    for lf in sk.landforms.iter().filter(|l| l.form == Form::Flats) {
        for_near(&base, lf, FLATS_SPAN, |i, x, z| {
            let held = road.v[i] == 1 || dr.v[i] <= ROAD_HALF + 0.5;
            if held && !decked(i)
                || road.v[i] == 1 && deck.v[i] == NO_WATER
                || flats_out(lf, &flats_frame, i, x, z) > 0.0
            {
                return;
            }
            // (Where the sea beside them is deeper already, its own floor.)
            let bed = flats_bed(lf, x, z).round() as i32;
            flats_at.v[i] |= hi.v[i] >= bed;
            hi.v[i] = hi.v[i].min(bed);
            plan.v[i] = plan.v[i].max(SEA_LEVEL);
            plan_kind.v[i] = WaterKind::Sea;
        });
    }

    // (The road's own bridges: a sea stack's isn't the road.)
    let own_bridge = Grid {
        x0,
        z0,
        w,
        d,
        v: (0..w * d)
            .map(|i| deck.v[i] != NO_WATER && !on_posts.v[i])
            .collect(),
    };
    // --- Sea stacks stand apart: water between them and the headland, a bridge across.
    let mut posts = base.like(NO_WATER);
    let mut arch = base.like(NO_WATER);
    let mut deck_step = base.like(STEP_FLAT);
    let mut overhang = Vec::new();
    for lf in sk.landforms.iter().filter(|l| l.form == Form::Pillar) {
        stack(
            &mut hi,
            &mut plan,
            &mut plan_kind,
            &mut road,
            &mut deck,
            &mut deck_step,
            &mut posts,
            &mut arch,
            &mut overhang,
            lf,
            &route,
            &sk.reach,
            &rf,
            dr,
            &occupied,
        );
    }

    // --- Cliffs (the crags, the mountain over an underground stretch): here and there the
    // rim juts out over the face, and fallen blocks lie about the foot (`cliff`; a sea
    // stack has its own, above).
    let (k_lip, k_rubble) = (
        noise::sub(seed, "cliff-lip"),
        noise::sub(seed, "cliff-rubble"),
    );
    for i in 0..w * d {
        let s = cliffs.v[i];
        if s == f32::MAX
            || road.v[i] != 0
            || occupied.v[i]
            || deck.v[i] != NO_WATER
            || plan.v[i] != NO_WATER
            || caves.cells.v[i].carved()
        {
            continue;
        }
        let (x, z) = base.xz(i);
        let h0 = hi.v[i];
        let rim = hi.neighbours(i).map(|j| hi.v[j]).max().unwrap_or(h0);
        super::cliff::lip(k_lip, x, z, s, h0, rim, &mut overhang);
        // (On the ground before the face, not against it.)
        if let Some(r) = super::cliff::rubble(k_rubble, x, z, s)
            && rim <= h0 + 1
        {
            overhang.push((x, h0 + 1, z));
            if r == 2 {
                overhang.push((x, h0 + 2, z));
            }
        }
    }

    // --- The forest band: a thicket too high to climb.
    let mut inner = base.like(f32::MIN);
    for i in 0..w * d {
        if strip.v[i] < band_start.v[i] {
            inner.v[i] = hi.v[i] as f32;
        }
    }
    let behind = grid::max_filter(&inner, 5);
    let k_cliff = noise::sub(seed, "cliff");
    let mut wall = base.like(NO_WATER);
    for i in 0..w * d {
        let (ds, d0) = (strip.v[i], band_start.v[i]);
        if ds < d0 || ds > d0 + BAND_WIDTH || behind.v[i] == f32::MIN {
            continue;
        }
        let wet = plan.v[i] != NO_WATER && hi.v[i] < plan.v[i];
        if edge_at(i) == Edge::Forest && !wet {
            // Forest: undergrowth and trunks from the ground to well above anything walkable
            // behind it (at least 4 blocks, and 3 above the land within reach).
            let (x, z) = base.xz(i);
            let n = noise::fbm(k_cliff ^ 1, x as f32, z as f32, 6.0, 2) * 0.5 + 0.5;
            let top = (hi.v[i] + 4).max(behind.v[i].round() as i32 + 4) + (n * 3.5) as i32;
            wall.v[i] = top;
        }
    }

    // --- Side paths that are decks: level with the main one, half a block above the water.
    for i in sk.decked.iter().filter_map(|&(x, z)| base.idx(x, z)) {
        let water = plan.v[i] != NO_WATER && plan_kind.v[i] != WaterKind::River;
        if !water || road.v[i] == 1 || deck.v[i] != NO_WATER {
            continue;
        }
        hi.v[i] = hi.v[i].min(plan.v[i]);
        deck.v[i] = plan.v[i];
        slab.v[i] = true;
        on_posts.v[i] = true;
    }
    for i in (0..w * d).filter(|&i| on_posts.v[i] && slab.v[i]) {
        deck_step.v[i] = STEP_SLAB;
    }

    // Beside a deck the shore is level with the water, so that one can get ashore there whatever stands in
    // the water beside the boards (a lamp between two banks).
    if on_posts.v.contains(&true) {
        let to_deck = grid::distance(&on_posts);
        let wet = |i: usize| {
            plan.v[i] != NO_WATER && plan_kind.v[i] != WaterKind::River && deck.v[i] == NO_WATER
        };
        let beach: Vec<usize> = (0..w * d)
            .filter(|&i| to_deck.v[i] <= BEACH && wet(i) && hi.v[i] < plan.v[i])
            .filter(|&i| {
                hi.neighbours(i)
                    .any(|j| deck.v[j] == NO_WATER && hi.v[j] > plan.v[i])
            })
            .collect();
        for i in beach {
            hi.v[i] = plan.v[i];
        }
    }

    // --- Water.
    let (mut water, mut water_kind, mut fall) =
        super::water::fill(&mut hi, &plan, &plan_kind, &road, &deck);
    // Nobody is stuck in a marsh, nor in water that a deck crosses.
    free_the_stuck(&mut hi, &mut water, &mut water_kind, &deck, &road, &|i| {
        let wet = match plan_kind.v[i] {
            WaterKind::Marsh => true,
            WaterKind::Lake | WaterKind::Sea => decked(i),
            WaterKind::River | WaterKind::None => false,
        };
        wet && strip.v[i] <= 0.0 && !occupied.v[i]
    });

    // Columns over a mountain's stretch of road (its foot included).
    let mut mountain = base.like(false);
    for (i, m) in mountain.v.iter_mut().enumerate() {
        *m = near.v[i] >= 0 && caves.mountain_k(near.v[i] as usize);
    }
    // --- Invisible barriers wherever a player could still get out.
    let barrier = barriers(
        &hi,
        &water,
        &deck,
        &road,
        &slab,
        &wall,
        &posts,
        &strip,
        &band_start,
        &edges,
        &route,
        &caves,
        &mountain,
    );
    for (i, &b) in barrier.v.iter().enumerate() {
        if b != NO_WATER || posts.v[i] != NO_WATER {
            water.v[i] = NO_WATER;
            water_kind.v[i] = WaterKind::None;
            fall.v[i] = NO_WATER;
        }
    }

    let mut shaped = Shaped {
        roads: Default::default(),
        streets: Vec::new(),
        half_steps: Default::default(),
        own_bridge,
        on_posts,
        surface: hi,
        natural,
        land,
        water,
        fall,
        water_kind,
        road,
        slab,
        deck,
        deck_step,
        wall,
        strip,
        band_start,
        area_blend,
        edges,
        barrier,
        posts,
        arch,
        caves,
        overhang,
        cliffs,
        occupied,
        flats: flats_at,
        areas: sk.areas.clone(),
        sites: site_grounds,
        route,
        mountain,
        along: rf.along,
        access,
        outlines,
        seed,
    };
    let dists: Vec<&RoadDist> = std::iter::once(&main).chain(&access_dist).collect();
    let widths = |line: usize, k: usize| match line.checked_sub(1) {
        None => width_at(k),
        Some(a) => widths[a],
    };
    let areas: Vec<(usize, usize)> = sk.areas.iter().map(|a| a.along).collect();
    shaped.roads = road_columns(
        &shaped,
        &dists,
        &widths,
        &|k| deck_k.get(k) == Some(&true),
        &areas,
    );
    Ok(shaped)
}

/// Gives every spot in the water and the marsh (the columns `of`) a way back to the road, for a player who
/// steps up a block at most: where the ground beside is too high to climb, a hole among hummocks or a lake's bank,
/// the column at its foot is raised, a block a round.
fn free_the_stuck(
    hi: &mut Grid<i32>,
    water: &mut Grid<i32>,
    kind: &mut Grid<WaterKind>,
    deck: &Grid<i32>,
    road: &Grid<u8>,
    of: &dyn Fn(usize) -> bool,
) {
    let n = hi.v.len();
    if !(0..n).any(of) {
        return;
    }
    for _ in 0..FREE_ROUNDS {
        // Where a player's feet are: wading on the bed, or afloat in deeper water. (A deck half a block
        // higher than this is no higher for who climbs out of the water.)
        let feet: Vec<i32> = (0..n)
            .map(|i| deck.v[i].max(hi.v[i]).max(water.v[i].saturating_sub(1)) + 1)
            .collect();
        // Backwards from the road: a step up is a block at most, a step down any.
        let mut free: Vec<bool> = (0..n).map(|i| road.v[i] == 1).collect();
        let mut queue: std::collections::VecDeque<usize> = (0..n).filter(|&i| free[i]).collect();
        while let Some(i) = queue.pop_front() {
            for j in hi.neighbours(i) {
                if !free[j] && feet[i] <= feet[j] + 1 {
                    free[j] = true;
                    queue.push_back(j);
                }
            }
        }
        // Where the way out is too high to climb, the last column before it becomes ground (a beach).
        let stuck = |i: usize| !free[i] && of(i) && deck.v[i] == NO_WATER;
        let shore: Vec<usize> = (0..n)
            .filter(|&i| stuck(i) && hi.neighbours(i).any(|j| free[j] && deck.v[j] == NO_WATER))
            .collect();
        if shore.is_empty() {
            return;
        }
        for i in shore {
            hi.v[i] = feet[i];
            if water.v[i] != NO_WATER && water.v[i] <= hi.v[i] {
                water.v[i] = NO_WATER;
                kind.v[i] = WaterKind::None;
            }
        }
    }
}

/// How near a deck its water's shore is level with the water.
const BEACH: f32 = 6.0;

/// See [`free_the_stuck`].
const FREE_ROUNDS: usize = 8;

/// Every column of the strips of the map's road (`dists[0]`) and the access roads ([`Shaped::access`]):
/// the paving, and beside it as far as the bed goes.
fn road_columns(
    s: &Shaped,
    dists: &[&RoadDist],
    width: &dyn Fn(usize, usize) -> RoadWidth,
    decked: &dyn Fn(usize) -> bool,
    areas: &[(usize, usize)],
) -> crate::roads::Columns {
    use crate::roads::{Column, Columns, DECK_SIDE, out_of};
    let points = |r: &[(i32, i32, i32)]| r.iter().map(|&(x, z, _)| (x, z)).collect();
    let mut out = Columns {
        columns: Vec::new(),
        lines: std::iter::once(&s.route)
            .chain(&s.access)
            .map(|r| points(r))
            .collect(),
        areas: areas.to_vec(),
    };
    let g = &s.surface;
    for i in 0..g.v.len() {
        // The map's road first; where access roads cross, the last one laid.
        let at = |line: usize| {
            let k = usize::try_from(dists[line].near.v[i]).ok()?;
            Some((line, k, out_of(dists[line].paved.v[i])))
        };
        let on = std::iter::once(0)
            .chain((1..dists.len()).rev())
            .filter_map(at)
            .find(|r| r.2 == 0);
        let Some((line, point, beside)) = on.or_else(|| {
            (0..dists.len()).filter_map(at).find(|&(l, k, o)| {
                let least = if l == 0 && decked(k) { DECK_SIDE } else { 0 };
                o <= width(l, k).beside().max(least) || o == 1 && s.own_bridge.v[i]
            })
        }) else {
            continue;
        };
        let (x, z) = g.xz(i);
        let bridge = s.own_bridge.v[i];
        let half = match line.checked_sub(1) {
            None => s.route[point].2,
            Some(a) => s.access[a][point].2,
        };
        let cave = s.caves.at(i);
        let under = s.caves.under_k(point) && line == 0;
        // Beside a deck the land is lower than it, or under water.
        let deck = if beside == 0 {
            s.on_posts.v[i]
        } else {
            line == 0
                && decked(point)
                && !bridge
                && s.deck.v[i] == NO_WATER
                && s.surface.v[i] < half.div_euclid(2)
                && s.barrier.v[i] == NO_WATER
                && s.wall.v[i] == NO_WATER
        };
        let wide = beside <= width(line, point).beside();
        let there = if deck {
            true
        } else if under {
            // On the tunnel's floor.
            cave.is_some_and(|c| {
                c.road || beside > 0 && c.style == 0 && c.floor == half.div_euclid(2)
            })
        } else if beside == 0 {
            s.road.v[i] == 1 && (bridge || s.deck.v[i] == NO_WATER)
        } else {
            bridge && beside == 1
                || wide
                    && s.deck.v[i] == NO_WATER
                    && s.road.v[i] != 1
                    && s.water.v[i] == NO_WATER
                    && s.barrier.v[i] == NO_WATER
                    && s.wall.v[i] == NO_WATER
        };
        if there {
            out.columns.push(Column {
                x,
                z,
                line,
                point,
                out: beside,
                half: match cave {
                    Some(c) if under && beside == 0 => c.slab,
                    _ => !bridge && half % 2 != 0,
                },
                bridge,
                deck: deck.then_some(half.div_euclid(2)),
                under,
                // (The two areas' paving mixes where they meet; what is beside it changes over at
                // once.)
                area: if beside == 0 || line > 0 {
                    usize::from(super::paint::road_area(s, i))
                } else {
                    crate::roads::area_at(areas, point)
                },
            });
        }
    }
    out
}

/// Mountains above the near land, `e` blocks past the seam (terrain v6): rolling foothills
/// (3 to 9 blocks) over the first twenty blocks, then a rise that is gentle at the foot and
/// steepens toward the crests (concave, as worn mountainsides are; v1 to v5 rose at once and
/// eased off higher up, a wall at the foot), ridged crests up to 60 above, over 80 blocks.
/// The rise starts `MOUNTAIN_FOOT` blocks past the seam (v8 started it at the seam, so under
/// a high crest the foothills and the rise climbed together, 8 or 9 blocks in 6 over long
/// stretches). Past the foothills, crags (`crag`) break the slope here and there. Rock shows
/// only where it's steep. The cliffs edge and the mountain over an underground area both use
/// it.
fn mountain(e: f32, fx: f32, fz: f32, k_mtn: u64, k_hill: u64) -> f32 {
    mountain_body(e, fx, fz, k_mtn, k_hill) + crag(e, fx, fz, k_mtn).0
}

/// A mountain without its crags: what rises behind the cliff at the foot of the mountain over
/// an underground stretch (that cliff takes the crags' place there).
fn mountain_body(e: f32, fx: f32, fz: f32, k_mtn: u64, k_hill: u64) -> f32 {
    let crest = noise::ridged(k_mtn, fx, fz, 90.0, 4);
    let body = noise::eroded(k_hill, fx, fz, 50.0, 4) * 0.5 + 0.5;
    let foot = smoothstep(-4.0, 20.0, e) * (3.0 + 6.0 * body);
    let u = ((e - MOUNTAIN_FOOT).max(0.0) / 80.0).min(1.0);
    let rise = 0.6 * u * u * (3.0 - 2.0 * u) + 0.4 * u;
    foot + rise * (16.0 + 44.0 * crest)
}

/// The tallest crag (by noise along the mountainside, none in stretches between).
const CRAG_HIGH: f32 = 12.0;
/// How far in front of its line a crag's face and talus may reach (a face of `CRAG_HIGH` at
/// its gentlest, 1.5 blocks per block, and its talus).
const CRAG_FRONT: f32 = 14.0;
/// How far a crag's line wanders either way.
const CRAG_WANDER: f32 = 6.0;
/// Where the mountains' crags stand, past the seam: beyond the foothills' twenty blocks by
/// the face's whole reach and the line's wander, so the foothills and the seam keep their
/// slope (v7: the near land rises into the far terrain without a wall).
const CRAG_AT: f32 = 20.0 + CRAG_FRONT + CRAG_WANDER;

/// A crag on a mountainside `e` blocks past the seam: the map's one cliff (`cliff::height`)
/// across the slope, everything behind it standing its height higher; its height varies along
/// it by noise, none at all in stretches (the slope runs on unbroken there). Its added height,
/// how far in front of its line the column is, and its height there.
fn crag(e: f32, fx: f32, fz: f32, k_mtn: u64) -> (f32, f32, f32) {
    let line = CRAG_AT + CRAG_WANDER * noise::fbm(k_mtn ^ 21, fx, fz, 40.0, 2);
    let high = CRAG_HIGH * smoothstep(-0.1, 0.4, noise::fbm(k_mtn ^ 23, fx, fz, 70.0, 2));
    let s = line - e;
    if high < 0.5 {
        return (0.0, s, 0.0);
    }
    let added = super::cliff::height(k_mtn ^ 25, high, 0.0, s, fx as i32, fz as i32, 0.0).max(0.0);
    (added, s, high)
}

/// The near land's own character, in blocks around its base level (terrain v6): rolling
/// ground, the odd low knoll or hollow, and benches where the land shelves for a while.
fn near_relief(k: u64, fx: f32, fz: f32) -> f32 {
    let roll = 2.0 * noise::fbm(k, fx, fz, 52.0, 3);
    let n = noise::fbm(k ^ 1, fx, fz, 30.0, 2);
    let knoll = 4.0 * smoothstep(0.3, 0.7, n) - 2.5 * smoothstep(0.35, 0.75, -n);
    // Benches: a long, gentle swell flattened at a few levels.
    let b = 3.0 * noise::fbm(k ^ 2, fx, fz, 90.0, 2);
    let bench = (b.floor() + smoothstep(0.55, 1.0, b - b.floor())) - b;
    roll + knoll + 1.5 * bench
}

/// The road's levels through an underground stretch (`route`, its mouths' level stretches
/// included at both ends): level at `before` through the first mouth and at `after` through
/// the last, level over each piece standing on it (`pieces`: ranges of indices into `route`; pieces less than
/// [`CAVE_JOIN`] apart share a level), and sloping in between, at most a block in
/// [`CAVE_SLOPE`]. The pieces' levels go from `before` to `after` in proportion to the
/// natural cave before them, as far as the slope allows.
fn underground_levels(
    route: &[(i32, i32, i32)],
    before: f32,
    after: f32,
    pieces: &[(i32, i32)],
    seed: u64,
) -> Vec<f32> {
    let n = route.len();
    if n == 0 {
        return Vec::new();
    }
    let m = MOUTH_LEVEL as i32;
    // Level spans along the road (indices), joined where they nearly touch.
    let mut spans: Vec<(i32, i32)> = vec![(0, m - 1)];
    let mut ps: Vec<(i32, i32)> = pieces
        .iter()
        .map(|&(lo, hi)| (lo.max(0), hi.min(n as i32 - 1)))
        .collect();
    ps.sort();
    ps.push((n as i32 - m, n as i32 - 1));
    for p in ps {
        let last = spans.last_mut().unwrap();
        if p.0 <= last.1 + CAVE_JOIN {
            last.1 = last.1.max(p.1);
        } else {
            spans.push(p);
        }
    }
    // Each span's level: by the cave before it, from `before` to `after`, then kept within
    // the slope of each gap (forward, then back from the far end).
    let gaps: Vec<i32> = spans.windows(2).map(|w| w[1].0 - w[0].1).collect();
    let total: i32 = gaps.iter().sum::<i32>().max(1);
    let mut lv: Vec<f32> = Vec::with_capacity(spans.len());
    let mut run = 0;
    for (j, _) in spans.iter().enumerate() {
        if j > 0 {
            run += gaps[j - 1];
        }
        lv.push((before + (after - before) * run as f32 / total as f32).round());
    }
    let last = lv.len() - 1;
    lv[0] = before;
    lv[last] = after;
    let step = |g: i32| (g as f32 / CAVE_SLOPE).floor();
    for j in 1..=last {
        let d = step(gaps[j - 1]);
        lv[j] = lv[j].clamp(lv[j - 1] - d, lv[j - 1] + d);
    }
    for j in (0..last).rev() {
        let d = step(gaps[j]);
        lv[j] = lv[j].clamp(lv[j + 1] - d, lv[j + 1] + d);
    }
    let mut out = vec![0.0; n];
    for (j, &(lo, hi)) in spans.iter().enumerate() {
        for v in &mut out[lo as usize..=hi as usize] {
            *v = lv[j];
        }
        if j > 0 {
            let plo = spans[j - 1].1;
            let g = (lo - plo) as f32;
            // A long stretch of cave doesn't run straight: it rises over a hump or dips
            // through a hollow on the way (up to 3 blocks), as far as the slope allows.
            let room = ((g as i32) as f32 / CAVE_SLOPE - (lv[j] - lv[j - 1]).abs()) / 2.0;
            let hump = (g / 16.0).floor().min(3.0).min(room.floor()).max(0.0);
            let up = noise::hash(seed ^ 0xc4e, route[plo as usize].0, j as i32).is_multiple_of(2);
            let hump = if up { hump } else { -hump };
            for k in plo + 1..lo {
                let t = (k - plo) as f32 / g;
                let bow = 4.0 * t * (1.0 - t);
                out[k as usize] = lv[j - 1] + (lv[j] - lv[j - 1]) * t + hump * bow;
            }
        }
    }
    out
}

/// A blend toward a level eases over at least this many blocks per block of height it
/// changes, so the land between keeps a slope you could walk (about 1 in 2 at its steepest),
/// never a bank or a wall...
const EASE_PER_BLOCK: f32 = 3.0;
/// ...and over at most this many blocks.
const EASE_MAX: f32 = 60.0;

/// The width to blend a change of `diff` blocks over (at least `min`).
fn ease_width(min: f32, diff: f32) -> f32 {
    (EASE_PER_BLOCK * diff.abs()).clamp(min, EASE_MAX.max(min))
}

/// Pieces on an underground road closer than this (blocks) share one level.
const CAVE_JOIN: i32 = 4;
/// The steepest a natural stretch of underground road slopes: a block in this many.
const CAVE_SLOPE: f32 = 4.0;

/// How much of a mountain's height stands at `to_sea` blocks from the sea: none at the shore
/// (low ground, rocks and shelves there), all of it about fifty blocks inland, the line
/// wandering so the coast isn't a contour.
fn coast_factor(to_sea: f32, fx: f32, fz: f32, k_hill: u64) -> f32 {
    let wander = 10.0 * noise::fbm(k_hill ^ 3, fx, fz, 45.0, 2);
    let u = smoothstep(2.0, 55.0, to_sea + wander);
    // Concave: the slope is gentlest near the water.
    u * u * (0.4 + 0.6 * u)
}

/// The stretches of road that are level (route indices, inclusive; terrain v9): through what
/// stands on it (a gate, a portal: a site its centre line crosses, grown by a block) and where an
/// access road leaves it (the road's points nearest the access road's cells on it, and two more
/// either way), so neither stands on a step. Each reaches a point past them, so the slab below
/// a step beside them falls outside.
fn level_stretches(
    route: &[(i32, i32, i32)],
    sites: &[SiteIn],
    access: &[AccessRoad],
    main: &RoadDist,
) -> Vec<(usize, usize)> {
    let n = route.len();
    let mut out = Vec::new();
    for s in sites.iter().filter(|s| s.room.is_none()) {
        let on = |&(x, z, _): &(i32, i32, i32)| {
            (s.min.0 - 1..=s.max.0 + 1).contains(&x) && (s.min.1 - 1..=s.max.1 + 1).contains(&z)
        };
        if let (Some(a), Some(b)) = (route.iter().position(on), route.iter().rposition(on)) {
            out.push((a.saturating_sub(1), (b + 1).min(n - 1)));
        }
    }
    for (cells, _) in access {
        let ks: Vec<usize> = cells
            .iter()
            .filter(|&&(x, z)| main.paved.get(x, z).is_some_and(|d| d <= ROAD_HALF + 0.5))
            .filter_map(|&(x, z)| main.near.get(x, z).filter(|&k| k >= 0))
            .map(|k| k as usize)
            .collect();
        if let (Some(&a), Some(&b)) = (ks.iter().min(), ks.iter().max()) {
            out.push((a.saturating_sub(3), (b + 3).min(n - 1)));
        }
    }
    out.sort_unstable();
    out
}

/// How free the road is to follow the land's own relief, per route point (0..1; terrain v9).
/// It is held (0) where a landform holds it at a level (`profile::held`: a crossed hill's or
/// mountain's top, shallows, a marsh's or a shore's water level, a deck and its shore), through
/// a mountain and its mouths' level stretches; free (1) [`FREE_EASE`] points away from all
/// of them. (A level stretch, [`level_stretches`], isn't held: the profile keeps the road level
/// through it at the ground's mean, and the land's relief runs on round it.)
fn free_road(
    route: &[(i32, i32)],
    landforms: &[Landform],
    deck: &[bool],
    under: &[bool],
) -> Vec<f32> {
    let n = route.len();
    let mut held = super::profile::held(route, landforms, deck);
    for (k, _) in under.iter().enumerate().filter(|(_, u)| **u) {
        for h in held
            .iter_mut()
            .take((k + MOUTH_LEVEL + 1).min(n))
            .skip(k.saturating_sub(MOUTH_LEVEL))
        {
            *h = true;
        }
    }
    gaps(&held)
        .iter()
        .map(|&g| smoothstep(2.0, FREE_EASE, g))
        .collect()
}

/// Per point, how many points away the nearest `true` one is (`f32::MAX` if none is).
fn gaps(held: &[bool]) -> Vec<f32> {
    let n = held.len();
    let mut gap = vec![f32::MAX; n];
    let mut last = None;
    for k in 0..n {
        if held[k] {
            last = Some(k);
        }
        if let Some(j) = last {
            gap[k] = (k - j) as f32;
        }
    }
    last = None;
    for k in (0..n).rev() {
        if held[k] {
            last = Some(k);
        }
        if let Some(j) = last {
            gap[k] = gap[k].min((j - k) as f32);
        }
    }
    gap
}

/// The ambient land level per route point: a lower envelope of the road's surface over about
/// a hundred blocks, smoothed, never below the sea.
fn ambient_levels(route: &[(i32, i32, i32)]) -> Vec<f32> {
    const REACH: usize = 48;
    const SMOOTH: usize = 32;
    let n = route.len();
    let surf: Vec<f32> = route.iter().map(|r| (r.2 / 2) as f32).collect();
    let env: Vec<f32> = (0..n)
        .map(|i| {
            surf[i.saturating_sub(REACH)..=(i + REACH).min(n.saturating_sub(1))]
                .iter()
                .copied()
                .fold(f32::MAX, f32::min)
        })
        .collect();
    (0..n)
        .map(|i| {
            let (lo, hi) = (i.saturating_sub(SMOOTH), (i + SMOOTH).min(n - 1));
            let avg = env[lo..=hi].iter().sum::<f32>() / (hi - lo + 1) as f32;
            avg.min(surf[i]).max(SEA_LEVEL as f32 + 1.0)
        })
        .collect()
}

/// For each column: the area it belongs to along the route (by how far along the route it is),
/// the next one, and how far it is toward the next (0 inside an area, ramping across the road
/// between two).
fn blend_by_route(
    base: &Grid<f32>,
    areas: &[AreaInfo],
    dr: &Grid<f32>,
    along: &Grid<f32>,
    n: usize,
    key: u64,
) -> (Grid<AreaBlend>, Grid<[f32; 3]>) {
    let mut out = base.like((0u8, 0u8, 0.0f32));
    if areas.is_empty() || n == 0 {
        let mut e = [0.0; 3];
        e[Edge::Forest.index()] = 1.0;
        return (out, base.like(e));
    }
    let mut order: Vec<usize> = (0..areas.len()).collect();
    order.sort_by_key(|&i| areas[i].along.0);
    let per_k: Vec<(u8, u8, f32)> = (0..n)
        .map(|k| {
            let mut res = (order[0] as u8, order[0] as u8, 0.0);
            for (j, &a) in order.iter().enumerate() {
                let ar = &areas[a];
                if k < ar.along.0 {
                    if j > 0 {
                        let p = order[j - 1];
                        let (e, s) = (areas[p].along.1, ar.along.0);
                        let t = ((k as f32 - e as f32) / (s as f32 - e as f32).max(1.0))
                            .clamp(0.0, 1.0);
                        res = (p as u8, a as u8, t);
                    }
                    break;
                }
                res = (a as u8, a as u8, 0.0);
            }
            res
        })
        .collect();
    // How much each point along the route is edged by each kind, eased over the borders (for
    // the scenery's shape, which blends; the barrier itself is one kind or another).
    let edge_k: Vec<[f32; 3]> = per_k
        .iter()
        .map(|&(a, b, t)| {
            let mut e = [0.0f32; 3];
            e[areas[a as usize].edge.index()] += 1.0 - t;
            e[areas[b as usize].edge.index()] += t;
            e
        })
        .collect();
    const EASE: usize = 24;
    let edge_k: Vec<[f32; 3]> = (0..n)
        .map(|k| {
            let (lo, hi) = (k.saturating_sub(EASE), (k + EASE).min(n - 1));
            let mut e = [0.0f32; 3];
            for v in &edge_k[lo..=hi] {
                for c in 0..3 {
                    e[c] += v[c];
                }
            }
            e.map(|v| v / (hi - lo + 1) as f32)
        })
        .collect();
    // Away from the road the borders between areas wander (by up to `WANDER` blocks), so
    // biomes and edges don't change along straight lines across the road.
    // The farther from the road, the more they wander.
    const WANDER: f32 = 44.0;
    let mut edges = base.like([0.0f32; 3]);
    for (i, v) in out.v.iter_mut().enumerate() {
        let (x, z) = base.xz(i);
        let away = smoothstep(8.0, 40.0, dr.v[i]);
        let reach = WANDER + 0.8 * (dr.v[i] - 40.0).max(0.0);
        let shift = reach * away * noise::fbm(key, x as f32, z as f32, 56.0, 3);
        let k = (along.v[i] + shift).round().clamp(0.0, (n - 1) as f32) as usize;
        *v = per_k[k];
        edges.v[i] = edge_k[k];
    }
    (out, edges)
}

/// The edge with the most weight (ties: cliffs, then forest, then sea).
pub fn edge_of(w: &[f32; 3]) -> Edge {
    let mut best = Edge::Cliffs;
    for e in Edge::ALL {
        if w[e.index()] > w[best.index()] {
            best = e;
        }
    }
    best
}

/// A moving average of radius `r` (the window shrinks at the ends).
pub(super) fn smooth_line(v: &[f32], r: usize) -> Vec<f32> {
    let n = v.len();
    (0..n)
        .map(|i| {
            let (lo, hi) = (i.saturating_sub(r), (i + r).min(n.saturating_sub(1)));
            v[lo..=hi].iter().sum::<f32>() / (hi - lo + 1) as f32
        })
        .collect()
}

/// Invisible barriers (`minecraft:barrier`): a flood from the spawn over the columns a player
/// could reach (stepping up a block, dropping any distance, swimming on the surface); every
/// reached column past the barrier ring for its edge ([`RING`]) gets a barrier column high
/// above anything a player could stand on nearby, and the flood stops there. Where the land
/// itself is too steep or the forest too high, nothing reaches the ring and no barrier is
/// needed.
#[allow(clippy::too_many_arguments)]
fn barriers(
    hi: &Grid<i32>,
    water: &Grid<i32>,
    deck: &Grid<i32>,
    road: &Grid<u8>,
    slab: &Grid<bool>,
    wall: &Grid<i32>,
    posts: &Grid<i32>,
    strip: &Grid<f32>,
    band_start: &Grid<f32>,
    edges: &Grid<[f32; 3]>,
    route: &[(i32, i32, i32)],
    caves: &super::cave::Caves,
    mountain: &Grid<bool>,
) -> Grid<i32> {
    let n = hi.v.len();
    let feet: Vec<i32> = (0..n)
        .map(|i| {
            if let Some(c) = caves.at(i) {
                // Underground: on the carved floor.
                c.feet()
            } else if deck.v[i] != NO_WATER {
                deck.v[i] + 1
            } else if water.v[i] != NO_WATER {
                water.v[i] + 1
            } else if wall.v[i] != NO_WATER {
                wall.v[i] + 1
            } else if posts.v[i] != NO_WATER {
                posts.v[i] + 1
            } else {
                hi.v[i] + 1 + i32::from(road.v[i] == 1 && slab.v[i])
            }
        })
        .collect();
    let mut out = hi.like(NO_WATER);
    let Some(start) = route.first().and_then(|&(x, z, _)| hi.idx(x, z)) else {
        return out;
    };
    let mut seen = vec![false; n];
    let mut ring = Vec::new();
    let mut queue = std::collections::VecDeque::from([start]);
    seen[start] = true;
    while let Some(i) = queue.pop_front() {
        let edge = edge_of(&edges.v[i]);
        // Past the ring: dry land gets a barrier; water leads on (its far coasts are too
        // high to climb out onto, `water.rs`).
        // Over road inside a mountain, the land is the mountain's: past its foot is past the
        // ring (the carved floor is the way through).
        let over_tunnel = mountain.v[i] && strip.v[i] >= 1.0;
        if (strip.v[i] >= band_start.v[i] + RING[edge.index()] || over_tunnel)
            && water.v[i] == NO_WATER
            && caves.at(i).is_none()
        {
            ring.push(i);
            continue;
        }
        for j in hi.neighbours(i) {
            if !seen[j] && feet[j] <= feet[i] + 1 {
                seen[j] = true;
                queue.push_back(j);
            }
        }
    }
    for i in ring {
        let (x, z) = hi.xz(i);
        let mut top = feet[i];
        for dz in -3..=3 {
            for dx in -3..=3 {
                if let Some(j) = hi.idx(x + dx, z + dz) {
                    top = top.max(feet[j]);
                }
            }
        }
        out.v[i] = top - 1 + BARRIER_HEADROOM;
    }
    out
}

/// A sea stack stands apart from the land: the ground between it and the road (beyond the
/// road's edge) drops into water, and a bridge spans the gap from the road to the top,
/// climbing from the road's level ([`bridge_climb`]), with rails and supports (palette
/// blocks; see `paint`). The stack's lip
/// juts out here and there over the water. The bridge runs straight across the road (the
/// road's direction there snapped to the block grid): in local `(a, b)`, `a` along the road
/// and `b` across it.
#[allow(clippy::too_many_arguments)]
fn stack(
    hi: &mut Grid<i32>,
    plan: &mut Grid<i32>,
    plan_kind: &mut Grid<WaterKind>,
    road: &mut Grid<u8>,
    deck: &mut Grid<i32>,
    deck_step: &mut Grid<u8>,
    posts: &mut Grid<i32>,
    arch: &mut Grid<i32>,
    overhang: &mut Vec<(i32, i32, i32)>,
    lf: &Landform,
    route: &[(i32, i32, i32)],
    reach: &[Reach],
    rf: &RouteFrame,
    dr: &Grid<f32>,
    occupied: &Grid<bool>,
) {
    if route.is_empty() {
        return;
    }
    let (cx, cz) = lf.centre();
    let Some(ci) = hi.idx(cx.round() as i32, cz.round() as i32) else {
        return;
    };
    // The road's direction abreast of it.
    let k = ((lf.along.0 + lf.along.1) / 2).min(route.len() - 1);
    let (tx, tz) = rf.tangent[k];
    let along_x = tx.abs() >= tz.abs();
    // Local frame: `a` along the road, `b` across it.
    let to_world = |a: i32, b: i32| -> (i32, i32) { if along_x { (a, b) } else { (b, a) } };
    let (ca, cb) = if along_x { (cx, cz) } else { (cz, cx) };
    // The route point level with the stack's middle (where the bridge leaves), else the
    // middle of its stretch.
    let a_of_route = |r: &(i32, i32, i32)| if along_x { r.0 } else { r.1 };
    let (lo, hi_k) = (
        lf.along.0.min(route.len() - 1),
        lf.along.1.min(route.len() - 1),
    );
    let k = (lo..=hi_k)
        .min_by_key(|&j| ((a_of_route(&route[j]) - ca.round() as i32).abs(), j))
        .unwrap_or(k);
    let (rx, rz, half) = route[k];
    let rb = if along_x { rz } else { rx };
    let sign = if cb >= rb as f32 { 1 } else { -1 };
    let stack_side = rf.lat.v[ci] >= 0.0;
    let road_y = half.div_euclid(2);
    // The first row beside the road.
    let beside = reach.get(k).copied().unwrap_or_default().width.bed + 1;
    let top = lf.top;
    // Only by the sea (sea planned near it).
    const NEAR: i32 = 16;
    let wet = (lf.min.1 - NEAR..=lf.max.1 + NEAR).any(|z| {
        (lf.min.0 - NEAR..=lf.max.0 + NEAR).any(|x| {
            plan.idx(x, z)
                .is_some_and(|i| plan.v[i] != NO_WATER && plan_kind.v[i] == WaterKind::Sea)
        })
    });
    if !wet {
        return;
    }
    // On the stack's side of the road.
    let side = |x: i32, z: i32| -> bool {
        dr.idx(x, z)
            .is_some_and(|i| (rf.lat.v[i] >= 0.0) == stack_side && dr.v[i] > 0.5)
    };
    let b_of = |x: i32, z: i32| if along_x { z } else { x };
    let a_of = |x: i32, z: i32| if along_x { x } else { z };
    let sd = |x: i32, z: i32| pillar_sd(lf, x, z);
    let span = stack_gap(top - SEA_LEVEL);
    let gap = span as f32;
    let floor = SEA_LEVEL - 3;
    let reach = span + 3;
    for z in lf.min.1 - reach..=lf.max.1 + reach {
        for x in lf.min.0 - reach..=lf.max.0 + reach {
            let Some(i) = hi.idx(x, z) else { continue };
            let s = sd(x, z);
            // The strait between the road and the stack, round the half of the stack facing
            // the road.
            let facing = (sign as f32) * (b_of(x, z) as f32 - cb) < -1.0;
            if s <= 0.3 || s > gap + 1.0 || !side(x, z) {
                continue;
            }
            // Down to the water: steep from the road's shoulder, a sheer face at the stack.
            let off = dr.v[i];
            if off < ROAD_HALF + 2.5 {
                continue;
            }
            let t = smoothstep(ROAD_HALF + 2.5, ROAD_HALF + 5.0, off);
            // Round its other half only land that reaches out to it is cut away (a point of the
            // shore, the beach beside it): down to the sea floor, easing off outward into the
            // shore. Its own face and the sea floor there stay as they are.
            if !facing {
                let face = pillar_face(lf, top as f32, s, x, z);
                // (Which reaches out over about half the strait at most.)
                let talus = 0.55 * gap;
                let own = s < talus && hi.v[i] as f32 <= face + 0.5;
                if occupied.v[i] || hi.v[i] < SEA_LEVEL || own {
                    continue;
                }
                let ease = smoothstep(gap - 4.0, gap + 1.0, s + wobble(lf, x, z, 1.5));
                let foot =
                    lerp(face, floor as f32, smoothstep(talus - 2.0, talus, s)).max(floor as f32);
                let cut = lerp(foot, hi.v[i] as f32, ease);
                hi.v[i] = hi.v[i].min(lerp(hi.v[i] as f32, cut, t).round() as i32);
                if hi.v[i] < SEA_LEVEL {
                    plan.v[i] = SEA_LEVEL;
                    plan_kind.v[i] = WaterKind::Sea;
                }
                continue;
            }
            // The stack keeps its own face on this side too (ledges, broken rock, a talus),
            // not a sheer cut along the strait.
            // (A strait stays open: past a few blocks out the face gives way to the floor.)
            let own = lerp(
                pillar_face(lf, top as f32, s, x, z).min(top as f32 - 1.0),
                floor as f32,
                smoothstep(0.5, 2.5, s),
            );
            let target = lerp(hi.v[i] as f32, (floor as f32).max(own), t).round() as i32;
            if target < hi.v[i] {
                hi.v[i] = target;
            }
            if hi.v[i] < SEA_LEVEL {
                plan.v[i] = SEA_LEVEL;
                plan_kind.v[i] = WaterKind::Sea;
            }
        }
    }
    // Nobody climbs it: under its rim the face drops at least `RIM` blocks at once, all the way
    // round, however its ledges and broken rock step down to the water below that.
    if top - RIM > SEA_LEVEL {
        for z in lf.min.1 - reach..=lf.max.1 + reach {
            for x in lf.min.0 - reach..=lf.max.0 + reach {
                if let Some(i) = hi.idx(x, z)
                    && (top - RIM + 1..top - 1).contains(&hi.v[i])
                    && sd(x, z) <= RIM_REACH
                    && road.v[i] == 0
                    && !occupied.v[i]
                {
                    hi.v[i] = top - RIM;
                }
            }
        }
    }
    let ba = ca.round() as i32;
    // The lip: here and there a block or two juts out over the face.
    let k_lip = noise::sub(lf.key, "lip");
    for z in lf.min.1 - 4..=lf.max.1 + 4 {
        for x in lf.min.0 - 4..=lf.max.0 + 4 {
            if let Some(h) = hi.get(x, z) {
                super::cliff::lip(k_lip, x, z, sd(x, z), h, top, overhang);
            }
        }
    }
    // Undercut: in stretches along the waterline the sea has cut a notch under the face.
    let k_cut = noise::sub(lf.key, "undercut");
    // Rubble: fallen rock in the water around the foot, a few blocks breaking the surface.
    let k_rub = noise::sub(lf.key, "rubble");
    let before = hi.clone();
    let under_bridge = |x: i32, z: i32| (a_of(x, z) - ba).abs() <= 3 && side(x, z);
    for z in lf.min.1 - 7..=lf.max.1 + 7 {
        for x in lf.min.0 - 7..=lf.max.0 + 7 {
            let Some(i) = hi.idx(x, z) else { continue };
            let s = sd(x, z);
            let h0 = hi.v[i];
            if under_bridge(x, z) {
                continue;
            }
            // Only the outermost face, where the sea washes against it.
            let washed = before.neighbours(i).any(|j| before.v[j] < SEA_LEVEL);
            let cut = noise::fbm(k_cut, x as f32, z as f32, 7.0, 2) > -0.3;
            if s > -0.5 && washed && cut && h0 >= SEA_LEVEL + 5 && h0 < top - 1 {
                for y in SEA_LEVEL + 3..=h0 {
                    overhang.push((x, y, z));
                }
                hi.v[i] = SEA_LEVEL - 1;
                plan.v[i] = SEA_LEVEL;
                plan_kind.v[i] = WaterKind::Sea;
            } else if let Some(r) = super::cliff::rubble(k_rub, x, z, s)
                && h0 < SEA_LEVEL
            {
                // (In the water: some of it breaks the surface.)
                hi.v[i] = SEA_LEVEL - 1 + r;
                if hi.v[i] < SEA_LEVEL {
                    plan.v[i] = SEA_LEVEL;
                    plan_kind.v[i] = WaterKind::Sea;
                }
            }
        }
    }
    // Deeper in, where the notch is: a lower notch a block further under (the sea has worn
    // it back), so the face leans out over the water, wider above than at the waterline.
    let notched = hi.clone();
    for z in lf.min.1 - 7..=lf.max.1 + 7 {
        for x in lf.min.0 - 7..=lf.max.0 + 7 {
            let Some(i) = hi.idx(x, z) else { continue };
            let h0 = notched.v[i];
            if under_bridge(x, z) {
                continue;
            }
            let beside = notched
                .neighbours(i)
                .any(|j| notched.v[j] < SEA_LEVEL && before.v[j] >= SEA_LEVEL + 5);
            if beside
                && h0 >= SEA_LEVEL + 5
                && sd(x, z) > -3.0
                && noise::fbm(k_cut ^ 1, x as f32, z as f32, 5.0, 2) > -0.1
            {
                for y in SEA_LEVEL + 2..=h0 {
                    overhang.push((x, y, z));
                }
                hi.v[i] = SEA_LEVEL - 1;
                plan.v[i] = SEA_LEVEL;
                plan_kind.v[i] = WaterKind::Sea;
            }
        }
    }
    // The bridge: straight out from the road to the stack's top, climbing from the road's
    // level (terrain v8: the road keeps to the land abreast of the stack; v7 ran it at the
    // stack's top along the whole stretch, up to 7 blocks above Gull's Tooth's land).
    let (lb0, lb1) = if along_x {
        (lf.min.1, lf.max.1)
    } else {
        (lf.min.0, lf.max.0)
    };
    // (Past the road's own cells: where it bends there they reach further out, and a first row
    // on them would be a step left out of the climb.)
    let b_from = (beside..beside + 4)
        .map(|o| rb + sign * o)
        .find(|&b| {
            (-1..=1).all(|da| {
                let (x, z) = to_world(ba + da, b);
                road.get(x, z) != Some(1)
            })
        })
        .unwrap_or(rb + sign * beside);
    let mut b_to = b_from;
    for step in 0..(lb1 - lb0 + 2 * reach) {
        let b = b_from + sign * step;
        let (x, z) = to_world(ba, b);
        if sd(x, z) <= -0.5 && hi.get(x, z).is_some_and(|h| h >= top - 1) {
            break;
        }
        b_to = b;
    }
    let rows = (b_to - b_from).abs() + 1;
    // Each row's deck (row j at `b_from + sign * j`), and steps cut into the stack's rim past
    // the bridge when it is too short for the climb (a few, short of what stands on top).
    let into = (1..=MAX_CUT_STEPS)
        .take_while(|&s| {
            (-1..=1).all(|da| {
                let (x, z) = to_world(ba + da, b_to + sign * s);
                occupied.get(x, z) != Some(true)
            })
        })
        .count() as i32;
    let climb = bridge_climb(road_y, top, rows, into.min((lb1 - lb0 - 3).max(0)));
    let (za, zb) = (b_from.min(b_to), b_from.max(b_to));
    let deck_at = |b: i32| -> Option<i32> {
        let j = (b - b_from) * sign;
        usize::try_from(j)
            .ok()
            .and_then(|j| climb.get(j))
            .map(|c| c.0)
    };
    // Facing up the steps (toward the stack), as a stair's `facing`.
    let up = match (along_x, sign > 0) {
        (true, true) => STEP_SOUTH,
        (true, false) => STEP_NORTH,
        (false, true) => STEP_EAST,
        (false, false) => STEP_WEST,
    };
    // The open span (where the ground under the deck falls away) is carried on an arch
    // springing from the rock on both sides: a single round arch, its crown a block under the
    // deck (a rampant arch where the deck climbs), standing on short piers where the rock at
    // its ends is lower still.
    let low = |b: i32| -> i32 {
        (-2..=2)
            .filter_map(|da| {
                let (x, z) = to_world(ba + da, b);
                hi.get(x, z)
            })
            .min()
            .unwrap_or(top)
    };
    let open: Vec<i32> = (za..=zb)
        .filter(|&b| deck_at(b).is_some_and(|y| low(b) < y - 2))
        .collect();
    let (sa, sb) = (
        open.first().copied().unwrap_or(za),
        open.last().copied().unwrap_or(za),
    );
    let len = (sb - sa + 1).max(1) as f32;
    // Each half of the arch drops as far below the deck as its end allows (its foot above
    // the water): where the deck climbs, the half by the stack is the deeper.
    let rise_at = |b: i32| {
        let y = deck_at(b).unwrap_or(road_y);
        (len / 2.0).min((y - SEA_LEVEL - 3) as f32).max(1.0)
    };
    let (rise_a, rise_b) = (rise_at(sa), rise_at(sb));
    for (j, &(deck_y, step)) in climb.iter().enumerate() {
        let b = b_from + sign * j as i32;
        let cut = j as i32 >= rows;
        for da in -2..=2 {
            let (x, z) = to_world(ba + da, b);
            let Some(i) = hi.idx(x, z) else { continue };
            if road.v[i] == 1 && deck.v[i] == NO_WATER {
                continue; // the road itself
            }
            let lane = da.abs() <= 1;
            let step = if step == STEP_STAIR { up } else { step };
            if cut {
                // Steps cut into the stack's top: the rock either side stands as their walls.
                if lane && hi.v[i] >= deck_y {
                    hi.v[i] = deck_y - 1;
                    deck.v[i] = deck_y;
                    deck_step.v[i] = step;
                    road.v[i] = 1;
                }
                continue;
            }
            if lane {
                // The deck's lane: ground standing higher (the headland's edge) is cut down to
                // it.
                hi.v[i] = hi.v[i].min(deck_y - 1);
                road.v[i] = 1;
                deck_step.v[i] = step;
            } else if hi.v[i] > deck_y {
                continue; // the rock stands as the rail
            } else {
                hi.v[i] = hi.v[i].min(deck_y - 1);
            }
            deck.v[i] = deck_y;
            if hi.v[i] >= deck_y - 1 {
                continue;
            }
            if !open.is_empty() && (sa..=sb).contains(&b) {
                let t = (b - sa) as f32 / (len - 1.0).max(1.0) * 2.0 - 1.0;
                let rise = if t < 0.0 { rise_a } else { rise_b };
                let sag = rise * (1.0 - (1.0 - t * t).max(0.0).sqrt());
                let under = (((deck_y - 2) as f32 - sag).floor() as i32).min(deck_y - 1);
                if hi.v[i] >= under - 1 {
                    posts.v[i] = deck_y - 1; // the rock meets the arch: fill it solid
                } else {
                    // The arch, its feet against the rock faces at either end.
                    arch.v[i] = under;
                }
            } else {
                // Beside the span, the deck rests on the rock: fill under it.
                posts.v[i] = deck_y - 1;
            }
        }
    }
}

/// How far a sea stack's face drops at once under its rim, and how far out from its outline its
/// face may stand that high.
const RIM: i32 = 3;
const RIM_REACH: f32 = 4.0;
/// The most steps a sea stack's bridge cuts into its rim.
const MAX_CUT_STEPS: i32 = 4;

/// A bridge row's deck is a full block.
pub const STEP_FLAT: u8 = 0;
/// A half step: a bottom slab on the deck block (on a road's deck: a slab, and nothing under it).
pub const STEP_SLAB: u8 = 1;
/// A stair, climbing toward +z, -z, +x or -x (the deck block is the stair).
pub const STEP_SOUTH: u8 = 2;
pub const STEP_NORTH: u8 = 3;
pub const STEP_EAST: u8 = 4;
pub const STEP_WEST: u8 = 5;
/// A stair in [`bridge_climb`]'s plan (the bridge turns it toward the stack).
const STEP_STAIR: u8 = STEP_SOUTH;

/// A sea stack's bridge, row by row from the road out (terrain v8): each row's deck block y
/// and its step ([`STEP_FLAT`], [`STEP_SLAB`] or a stair). It climbs from `road` (the road's
/// surface) to `top` (the stack's) over `rows` rows: in half steps (a slab on every other
/// row) where it has two rows per block of climb, the road's own way of climbing; else a
/// stair on each row that climbs (a stepped bridge). Where even a stair per row isn't enough,
/// the steps go on past the bridge cut into the stack's top (up to `into` more rows: the
/// entries past `rows`). Its last row is level with the top.
fn bridge_climb(road: i32, top: i32, rows: i32, into: i32) -> Vec<(i32, u8)> {
    let rows = rows.max(1);
    let rise = top - road;
    if rise <= 0 {
        // A stack no higher than the road: a level bridge at the road's level.
        return vec![(road, STEP_FLAT); rows as usize];
    }
    if 2 * rise <= rows {
        // Half steps: row j (from 1) at `rise * j / rows` blocks, rounded to halves.
        return (1..=rows)
            .map(|j| {
                let half = 2 * road + (2 * rise * j + rows / 2) / rows;
                let step = if half % 2 == 1 { STEP_SLAB } else { STEP_FLAT };
                (half.div_euclid(2), step)
            })
            .collect();
    }
    let total = rows + (rise - rows).clamp(0, into.max(0));
    let mut out = Vec::with_capacity(total as usize);
    let mut prev = road;
    for j in 1..=total {
        // A block per row at most, the last row at the top.
        let y = if total >= rise {
            road + (rise * j + total / 2) / total
        } else {
            road + j
        }
        .min(top);
        out.push((y, if y > prev { STEP_STAIR } else { STEP_FLAT }));
        prev = y;
    }
    out
}

/// The median height of the land in a ring 4 to 14 blocks round a landform's footprint, over
/// the columns `keep` accepts (all of them if it accepts none).
fn ring_median(h: &Grid<f32>, lf: &Landform, keep: impl Fn(usize) -> bool) -> f32 {
    let (mut kept, mut all) = (Vec::new(), Vec::new());
    for z in lf.min.1 - 14..=lf.max.1 + 14 {
        for x in lf.min.0 - 14..=lf.max.0 + 14 {
            let d = (lf.min.0 - x)
                .max(x - lf.max.0)
                .max(lf.min.1 - z)
                .max(z - lf.max.1);
            let Some(i) = h.idx(x, z) else { continue };
            if d < 4 {
                continue;
            }
            all.push(h.v[i]);
            if keep(i) {
                kept.push(h.v[i]);
            }
        }
    }
    let v = if kept.is_empty() { &mut all } else { &mut kept };
    if v.is_empty() {
        return LAND as f32;
    }
    v.sort_by(f32::total_cmp);
    v[v.len() / 2]
}

/// Calls `f(index, x, z)` for every column within `reach` of a landform's footprint.
fn for_near(base: &Grid<f32>, lf: &Landform, reach: i32, mut f: impl FnMut(usize, i32, i32)) {
    for z in lf.min.1 - reach..=lf.max.1 + reach {
        for x in lf.min.0 - reach..=lf.max.0 + reach {
            if let Some(i) = base.idx(x, z) {
                f(i, x, z);
            }
        }
    }
}

/// Signed distance from a landform's footprint with rounded corners (negative inside).
fn rect_sd(lf: &Landform, x: i32, z: i32) -> f32 {
    let (fx, fz) = (x as f32, z as f32);
    let (x0, z0) = (lf.min.0 as f32, lf.min.1 as f32);
    let (x1, z1) = (lf.max.0 as f32, lf.max.1 as f32);
    // Round the corners by a quarter of the shorter side.
    let r = ((x1 - x0).min(z1 - z0) / 4.0).clamp(0.0, 8.0);
    let (cx, cz) = ((x0 + x1) / 2.0, (z0 + z1) / 2.0);
    let (hx, hz) = ((x1 - x0) / 2.0 - r + 0.5, (z1 - z0) / 2.0 - r + 0.5);
    let (qx, qz) = ((fx - cx).abs() - hx, (fz - cz).abs() - hz);
    let outside = (qx.max(0.0) * qx.max(0.0) + qz.max(0.0) * qz.max(0.0)).sqrt();
    outside + qx.max(qz).min(0.0) - r
}

/// A hill's or a mountain's outline (signed distance, negative inside): shaped from what
/// stands on it (`features::outline`), else its footprint rounded (with a skirt, much
/// rounder: a hill of a `size` is an oval, not a rounded box); broken by noise at two scales
/// so no stretch of its edge is straight.
fn top_sd(lf: &Landform, x: i32, z: i32) -> f32 {
    if lf.wraps_area {
        return rect_sd(lf, x, z) + wobble(lf, x, z, 4.0);
    }
    if lf.skirt == 0 {
        return rect_sd(lf, x, z) + wobble(lf, x, z, 2.5);
    }
    let base = match &lf.outline {
        Some(g) => g.get(x, z).unwrap_or_else(|| rect_sd(lf, x, z)),
        None => {
            let (fx, fz) = (x as f32, z as f32);
            let (cx, cz) = lf.centre();
            let (ax, az) = (
                (lf.max.0 - lf.min.0) as f32 / 2.0 + 0.5,
                (lf.max.1 - lf.min.1) as f32 / 2.0 + 0.5,
            );
            // A superellipse between an oval and a box (exponent 3).
            let (ex, ez) = (((fx - cx) / ax).abs(), ((fz - cz) / az).abs());
            let r = (ex * ex * ex + ez * ez * ez).cbrt();
            (r - 1.0) * ax.min(az)
        }
    };
    base + wobble(lf, x, z, 2.5) + 1.2 * noise::fbm(lf.key ^ 31, x as f32, z as f32, 6.0, 2)
}

/// A pillar's outline: a rounded blob broken by noise into bays, buttresses and spurs at two
/// scales (so no side is straight and no two stacks alike), leaning outward so the footprint's
/// middle is always on top.
fn pillar_sd(lf: &Landform, x: i32, z: i32) -> f32 {
    let (cx, cz) = lf.centre();
    let (ax, az) = (
        (lf.max.0 - lf.min.0) as f32 / 2.0 + 0.5,
        (lf.max.1 - lf.min.1) as f32 / 2.0 + 0.5,
    );
    let (ex, ez) = ((x as f32 - cx) / ax, (z as f32 - cz) / az);
    let (ex2, ez2) = (ex * ex, ez * ez);
    // Between a circle and a square, varying around it.
    let round = (ex2 + ez2).sqrt();
    let square = (ex2 * ex2 + ez2 * ez2).sqrt().sqrt();
    let m = 0.5 + 0.5 * noise::fbm(lf.key ^ 23, x as f32, z as f32, 9.0, 1);
    let r = lerp(round, square, m);
    let (fx, fz) = (x as f32, z as f32);
    let n = 2.6 * noise::fbm(lf.key ^ 11, fx, fz, 9.0, 2)
        + 1.0 * noise::fbm(lf.key ^ 29, fx, fz, 3.5, 2);
    (r - 1.0) * ax.min(az) + n - 1.4
}

/// A pillar's face `sd` blocks outside its outline, under its rim at `top`: the map's one
/// cliff (`cliff::height`) over the sea.
fn pillar_face(lf: &Landform, top: f32, sd: f32, x: i32, z: i32) -> f32 {
    super::cliff::height(lf.key, top, SEA_LEVEL as f32, sd, x, z, 0.0)
}

/// A landform's outline wobble at a column: a low-frequency offset in blocks.
fn wobble(lf: &Landform, x: i32, z: i32, amp: f32) -> f32 {
    amp * noise::fbm(lf.key, x as f32, z as f32, 14.0, 2)
}

/// Plateaus, peaks and pillars: the top at `lf.top` over the footprint, falling off beyond.
fn raise(h: &mut Grid<f32>, tops: &mut Grid<f32>, lf: &Landform, around: f32, base: &Grid<f32>) {
    let rise = (lf.top as f32 - around.min(lf.top as f32)).max(0.0);
    let reach = match lf.form {
        // Inside the room layout left for it (terrain v7), less the outline's wobble.
        Form::Plateau | Form::Peak if lf.skirt > 0 => (lf.skirt as f32 - 2.0).max(3.0),
        Form::Plateau => (2.4 * rise).clamp(8.0, 40.0),
        Form::Peak => (1.6 * rise + 6.0).clamp(10.0, 70.0),
        _ => 10.0,
    };
    for_near(base, lf, reach.ceil() as i32 + 4, |i, x, z| {
        let sd = if lf.form == Form::Pillar {
            pillar_sd(lf, x, z)
        } else {
            top_sd(lf, x, z)
        };
        let t = (sd / reach).clamp(0.0, 1.0);
        let (fx, fz) = (x as f32, z as f32);
        let f = match lf.form {
            Form::Plateau => 1.0 - smoothstep(0.0, 1.0, t),
            Form::Peak => (1.0 - t) * (1.0 - t),
            // A pillar: its faces are worked out below.
            _ => 1.0,
        };
        if f <= 0.0 {
            return;
        }
        // A plateau's top isn't a table: it swells gently toward the middle and rolls a
        // little; a pillar's rim crumbles.
        let top = match lf.form {
            Form::Plateau if sd < 0.0 => {
                let small = ((lf.max.0 - lf.min.0).min(lf.max.1 - lf.min.1) as f32).max(1.0);
                // (Less on a hill fitted into its skirt: the swell steepens the slope.)
                let most = if lf.skirt > 0 { 2.0 } else { 4.0 };
                let swell = (0.06 * small).min(most) * smoothstep(0.0, small / 2.0, -sd);
                let roll = 1.3 * noise::fbm(lf.key ^ 3, fx, fz, 22.0, 2);
                lf.top as f32 + swell + roll * smoothstep(0.0, 6.0, -sd)
            }
            Form::Pillar if sd > -2.0 => lf.top as f32 - super::cliff::crumble(lf.key, x, z, sd),
            _ => lf.top as f32,
        };
        if lf.form == Form::Pillar && sd > 0.0 {
            h.v[i] = h.v[i].max(pillar_face(lf, top, sd, x, z));
            return;
        }
        // A hill or a mountain never pulls higher ground down (v5's absolute top dug a pit
        // into land that was higher).
        let v = lerp(h.v[i], top, f);
        h.v[i] = if top >= h.v[i] || lf.form.relative() {
            v.max(h.v[i])
        } else {
            v
        };
        if sd <= 0.0 {
            tops.v[i] = tops.v[i].max(1.0 - smoothstep(-3.0, 0.0, sd));
        }
    });
}

/// A ridge along its area's side, beyond the lanes: its crest follows the road at the area's
/// width on that side plus a margin, over the area's stretch of road, fading out past its
/// ends.
fn ridge(
    h: &mut Grid<f32>,
    lf: &Landform,
    rf: &RouteFrame,
    reach: &[Reach],
    reference: &[f32],
    base: &Grid<f32>,
) {
    let sign = lf.toward.sign() as f32;
    let (a, b) = (lf.along.0 as f32, lf.along.1 as f32);
    let len = b - a;
    let mid = (a + b) / 2.0;
    let fade = 30.0;
    // The area's room on that side (at its middle).
    let side = reach
        .get(lf.along.0 / 2 + lf.along.1 / 2)
        .map_or((lf.max.1 - lf.min.1) as f32 / 2.0, |r| {
            (if sign < 0.0 { r.left } else { r.right }) as f32
        });
    for (i, &around) in reference.iter().enumerate() {
        let k = rf.along.v[i];
        if k < a - fade || k > b + fade {
            continue;
        }
        let (x, z) = base.xz(i);
        let crest = sign * (side + 14.0 + 6.0 * noise::fbm(lf.key, k, 0.0, 40.0, 2));
        let top = lf.top as f32 + 4.0 * noise::ridged(lf.key, x as f32, z as f32, 30.0, 3);
        let rise = (top - around).max(4.0);
        let reach = 0.9 * rise + 10.0;
        let across = (rf.lat.v[i] - crest).abs();
        let along = 1.0 - smoothstep(len / 2.0, len / 2.0 + fade, (k - mid).abs());
        let f = (1.0 - smoothstep(0.0, reach, across)) * along;
        if f > 0.0 {
            h.v[i] = h.v[i].max(lerp(h.v[i], top, f));
        }
    }
}

/// How far a column is into the sea (positive) or inland (negative), for a sea landform: past
/// a shoreline running beside the road on the sea's side, curving away into the sea before and
/// after its stretch of road.
fn sea_distance(lf: &Landform, rf: &RouteFrame, i: usize, x: i32, z: i32, n: usize) -> f32 {
    let sign = lf.toward.sign() as f32;
    let shore = |k: f32| -> f32 { ROAD_HALF + 10.0 + 5.0 * noise::fbm(lf.key, k, 0.0, 30.0, 2) };
    let (a, b) = (lf.along.0 as f32, lf.along.1 as f32);
    let k = rf.along.v[i];
    let mut lat = rf.lat.v[i];
    // Coves and points along the coast.
    let far = lat.abs();
    // Past the end of the road the shoreline runs on the way the road was going (which side of
    // it a column is on changes there at once, from far on one side to far on the other).
    if rf.along.v[i] >= (n as f32 - 1.0) - END_EASE
        && let Some((_, right)) = rf.past_end(x, z)
    {
        let t = (rf.along.v[i] - (n as f32 - 1.0 - END_EASE)) / END_EASE;
        lat = lerp(lat, right, t.clamp(0.0, 1.0));
    }
    let wiggle = (12.0 + 0.4 * far.min(60.0)) * noise::fbm(lf.key ^ 1, x as f32, z as f32, 40.0, 3);
    let s = if k < a && lf.along.0 > 0 {
        // Before the area: the shore curves away into the sea.
        let dk = a - k;
        sign * lat - shore(a) - dk * dk / 40.0
    } else if k > b && lf.along.1 + 1 < n {
        let dk = k - b;
        sign * lat - shore(b) - dk * dk / 40.0
    } else {
        sign * lat - shore(k.clamp(a, b).round())
    };
    // Coves never reach the road.
    s + wiggle * smoothstep(5.0, 12.0, far)
}

/// What a marsh's shape goes by: the edge of the playable land, the road and the hills in it.
struct MarshAt<'a> {
    strip: &'a Grid<f32>,
    band_start: &'a Grid<f32>,
    dr: &'a Grid<f32>,
    /// Whether the road abreast is a deck (the marsh is wet right up to it).
    decked: &'a dyn Fn(usize) -> bool,
    /// The distance from what stands on stilts (there is water round it too).
    stilts: &'a Grid<f32>,
    /// The hills that may stand in it: each has water all round.
    hills: &'a [&'a Landform],
}

/// The water round a hill in a marsh, beyond its foot.
const MOAT: f32 = 4.0;
/// Near a deck there are fewer hummocks: hardly any within the first distance, as many as elsewhere
/// beyond the second.
const OPEN_WATER: (f32, f32) = (2.0, 7.0);
/// How much of a marsh's water is deeper than a block, in pools that keep away from a deck.
const POOLS: f32 = 0.12;

/// A wetland: water a block deep, with the odd deeper pool, over `wet` of it, and hummocks between, a
/// block or two above its level. A road that isn't a deck is laid through it as anywhere, dry.
fn wetland(
    h: &mut Grid<f32>,
    plan: &mut Grid<i32>,
    plan_kind: &mut Grid<WaterKind>,
    lf: &Landform,
    base: &Grid<f32>,
    k_pool: u64,
    at: &MarshAt<'_>,
) {
    let level = lf.top as f32;
    // Around a whole area the marsh spreads well beyond it, into the land on either side.
    let (spread, wob) = if lf.wraps_area {
        (WETLAND_SPREAD, 10.0)
    } else {
        (0.0, 4.0)
    };
    let deck_at = |i: usize| (at.decked)(i).then_some(at.dr.v[i]);
    // Hummocks of a dozen blocks or two, gathered in some stretches, with open water between.
    let lumps = |i: usize, x: i32, z: i32| {
        let (fx, fz) = (x as f32, z as f32);
        let open = |d: f32| 1.0 - smoothstep(OPEN_WATER.0, OPEN_WATER.1, d);
        let near = deck_at(i).map_or(0.0, open);
        noise::fbm(k_pool, fx, fz, 17.0, 2)
            + 0.14 * noise::fbm(k_pool ^ 1, fx, fz, 5.0, 2)
            + 0.2 * noise::fbm(k_pool ^ 2, fx, fz, 46.0, 2)
            - 0.45 * near
            - 0.9 * open(at.stilts.v[i])
    };
    // Toward the edge of the playable land the marsh dries out: the ground rises a little
    // above the water, soft and wooded, and no pool reaches into the treeline (where its
    // water would be a way out, or a cliff to stop one).
    let drying = |i: usize| smoothstep(-5.5, -1.5, at.strip.v[i] - at.band_start.v[i]);
    let outline = |x: i32, z: i32| rect_sd(lf, x, z) - spread + wobble(lf, x, z, wob);
    // How high the lumps are where the water ends, and where the deeper pools begin.
    let mut all = Vec::new();
    for_near(base, lf, spread as i32, |i, x, z| {
        if at.strip.v[i] <= 0.0 && drying(i) < 0.5 && outline(x, z) <= 0.0 {
            all.push(lumps(i, x, z));
        }
    });
    all.sort_by(f32::total_cmp);
    let share = |q: f32| {
        let i = (q * all.len() as f32) as usize;
        all.get(i.min(all.len().saturating_sub(1)))
            .copied()
            .unwrap_or(0.0)
    };
    let shore = if lf.wet >= 1.0 {
        f32::MAX
    } else {
        share(lf.wet)
    };
    let deep = share(lf.wet * POOLS);
    for_near(
        base,
        lf,
        8 + spread as i32 + wob as i32 + EASE_MAX as i32,
        |i, x, z| {
            let sd = outline(x, z);
            let n = lumps(i, x, z);
            let dry = drying(i);
            let moat = at
                .hills
                .iter()
                .any(|l| top_sd(l, x, z) <= l.skirt as f32 - 2.0 + MOAT);
            let ground = if moat {
                level - 1.0
            } else if n < shore {
                let pool = n < deep
                    && at.stilts.v[i] > OPEN_WATER.1
                    && deck_at(i).is_none_or(|d| d > OPEN_WATER.1);
                level - if pool { 2.0 } else { 1.0 }
            } else {
                level + (3.4 * (n - shore)).min(1.9)
            };
            let bank = level + 1.3 + 1.2 * noise::fbm(k_pool, x as f32, z as f32, 11.0, 3).abs();
            let ground = if moat {
                ground
            } else {
                lerp(ground, bank, dry)
            };
            // Its edge eases into the land beyond over a width that grows with the climb: the
            // hills past the seam may stand 20 above the marsh (a foot slope, not a bank; it was
            // 10 blocks whatever the climb, a straight bare stone bank along the marsh's side).
            let width = ease_width(10.0, h.v[i] - ground);
            let f = 1.0 - smoothstep(-4.0, width - 4.0, sd);
            if f <= 0.0 {
                return;
            }
            h.v[i] = lerp(h.v[i], ground, f);
            if sd <= 2.0 && (dry < 0.5 || moat) {
                plan.v[i] = plan.v[i].max(lf.top);
                plan_kind.v[i] = WaterKind::Marsh;
            }
        },
    );
}

/// A basin beside the road: a bowl whose water sits two blocks below the road; a block below where the
/// road runs over it on a deck (`under`); in a marsh, at the marsh's level. Gives its water's level.
#[allow(clippy::too_many_arguments)]
fn basin(
    h: &mut Grid<f32>,
    plan: &mut Grid<i32>,
    plan_kind: &mut Grid<WaterKind>,
    lf: &Landform,
    route: &[(i32, i32, i32)],
    near: &Grid<i32>,
    base: &Grid<f32>,
    under: bool,
) -> i32 {
    let (cx, cz) = lf.centre();
    let marsh = base
        .idx(cx.round() as i32, cz.round() as i32)
        .filter(|&i| plan_kind.v[i] == WaterKind::Marsh)
        .map(|i| plan.v[i]);
    let road = near
        .get(cx.round() as i32, cz.round() as i32)
        .filter(|&k| k >= 0)
        .and_then(|k| route.get(k as usize))
        .map_or(LAND, |r| r.2 / 2);
    let level = marsh.unwrap_or(if under { road - 1 } else { road - 2 });
    let depth = lf.depth as f32;
    let half = ((lf.max.0 - lf.min.0).min(lf.max.1 - lf.min.1) as f32 / 2.0).max(2.0);
    // An oval with a wandering shore, not the footprint's rectangle.
    let (cx, cz) = lf.centre();
    let (ax, az) = (
        (lf.max.0 - lf.min.0) as f32 / 2.0 + 0.5,
        (lf.max.1 - lf.min.1) as f32 / 2.0 + 0.5,
    );
    let small = ax.min(az);
    for_near(base, lf, 9, |i, x, z| {
        let (ex, ez) = ((x as f32 - cx) / ax, (z as f32 - cz) / az);
        let sd = ((ex * ex + ez * ez).sqrt() - 1.0) * small + wobble(lf, x, z, 0.3 * small);
        if sd <= 0.0 {
            let bowl = smoothstep(0.0, half.min(2.0 + 2.0 * depth), -sd);
            h.v[i] = level as f32 - 1.0 - (depth - 1.0) * bowl;
            if lf.water {
                plan.v[i] = plan.v[i].max(level);
                plan_kind.v[i] = WaterKind::Lake;
            }
        } else if marsh.is_none() || plan_kind.v[i] != WaterKind::Marsh {
            // (A pool in a marsh has no rim: the marsh goes on.)
            let f = 1.0 - smoothstep(0.0, 8.0, sd);
            h.v[i] = lerp(h.v[i], level as f32 + 1.0, f);
        }
    });
    level
}

/// Shallows round the road (tidal flats): along the landform's stretch of road, the land on
/// both sides sinks to `depth` under the sea's surface, with sandbars breaking it here and
/// there, and the sea is planned over it; the road (laid later, a block above the water)
/// runs across on its own embankment, its shoulders falling away into the water. The flats
/// round off past the stretch's ends and fade out into the land at the edge of the playable
/// strip, or round what stands beside them.
fn flats(
    h: &mut Grid<f32>,
    plan: &mut Grid<i32>,
    plan_kind: &mut Grid<WaterKind>,
    tops: &mut Grid<f32>,
    lf: &Landform,
    at: &FlatsAt<'_>,
    base: &Grid<f32>,
) {
    for_near(base, lf, FLATS_SPAN, |i, x, z| {
        let out = flats_out(lf, at, i, x, z);
        if out > 8.0 {
            return;
        }
        let f = 1.0 - smoothstep(0.0, 8.0, out);
        let bed = flats_bed(lf, x, z);
        // Round the road they are a shelf over the deeper sea; further out they only cut land
        // down to them, never raise a sea floor that is deeper already (a straight-edged
        // bank under the water).
        let shelf = if h.v[i] < bed {
            1.0 - smoothstep(FLATS_REACH - 4.0, FLATS_REACH + 8.0, at.dr.v[i])
        } else {
            1.0
        };
        let was = h.v[i];
        h.v[i] = lerp(was, bed, f * shelf);
        if out > 0.0 {
            // Their shore: land eases down to the water's level, not under it.
            h.v[i] = h.v[i].max(was.min(SEA_LEVEL as f32 + 0.5));
        }
        tops.v[i] = tops.v[i].max(f);
        if out <= 0.0 && (at.dr.v[i] > ROAD_HALF + 2.0 || (at.decked)(i)) {
            plan.v[i] = plan.v[i].max(SEA_LEVEL);
            plan_kind.v[i] = WaterKind::Sea;
        }
    });
}

/// How far from the road the flats are a shelf over deeper water (a sea beside them).
const FLATS_REACH: f32 = 16.0;
/// The water ends this far short of where the band (the treeline, the cliffs' foot, the
/// sea's edge) begins, so the band stands on dry ground.
const FLATS_SHORE: f32 = 3.0;
/// How far past the band's start the flats run where the edge is the sea (into its water).
const FLATS_SEA: f32 = 14.0;
/// Free ground the flats leave round what stands beside them (not on them).
const FLATS_DRY: f32 = 4.0;
/// How far from its footprint a shallows' columns are looked at: the widest playable strip,
/// the band's start and the fade beyond.
const FLATS_SPAN: i32 = 80;

/// What the flats' outline is measured against: the road, the edge of the playable land, and
/// what stands beside them.
struct FlatsAt<'a> {
    /// Whether the road abreast is a deck (the water goes on under it).
    decked: &'a dyn Fn(usize) -> bool,
    dr: &'a Grid<f32>,
    rf: &'a RouteFrame,
    strip: &'a Grid<f32>,
    band_start: &'a Grid<f32>,
    edges: &'a Grid<[f32; 3]>,
    /// Distance from the nearest site that isn't on shallows.
    dry: &'a Grid<f32>,
}

/// How far a column is outside a shallows' flats (negative inside). Across the road they
/// reach out to the near terrain on both sides, like a river: to the edge of the playable
/// land, a little short of the band. Along it they keep to their own stretch, rounding off
/// past its ends. They keep clear of what stands beside them, and the outline wobbles.
fn flats_out(lf: &Landform, at: &FlatsAt<'_>, i: usize, x: i32, z: i32) -> f32 {
    // Past its stretch of road (along the route).
    let k = at.rf.along.v[i];
    let (a, b) = (lf.along.0 as f32, lf.along.1 as f32);
    let past = (a - k).max(k - b).max(0.0).round();
    let wob = wobble(lf, x, z, 4.0);
    // Where the edge is the sea they run on into it instead (no strip of land between).
    let sea = at.edges.v[i][Edge::Sea.index()];
    let edge = at.strip.v[i] - at.band_start.v[i] + FLATS_SHORE - 0.5 * wob - FLATS_SEA * sea;
    let across = edge + 0.6 * past;
    // Further from the road the ends wander: a ragged shore with bays and points, not a cut
    // straight across the map.
    let (fx, fz) = (x as f32, z as f32);
    let n = noise::fbm(noise::sub(lf.key, "bays"), fx, fz, 26.0, 2);
    // (-2 to 14 blocks past the end, with no plateau at either: it never eats into their own
    // stretch.)
    let bays = 6.0 + 8.0 * (3.0 * n / (1.0 + (3.0 * n).abs()));
    let along = past - 6.0 - wob - bays * smoothstep(4.0, 20.0, at.dr.v[i]);
    let dry = FLATS_DRY - at.dry.v[i];
    across.max(along).max(dry)
}

/// The bed of the flats at a column: `depth` under the sea's surface, with sandbars (a few
/// breaking the surface).
fn flats_bed(lf: &Landform, x: i32, z: i32) -> f32 {
    let floor = (SEA_LEVEL - lf.depth.max(1)) as f32;
    let bar = 2.6 * (noise::fbm(lf.key, x as f32, z as f32, 9.0, 2) - 0.2);
    floor + bar.max(-0.5)
}

/// A river's course: its centre `a` (along the road's axis) for each `b` (across it) from
/// `za` to `zb`, crossing the road at `rz`. The road's direction where it crosses, snapped to
/// the block grid, decides the axes: on a road running east or west, `a` is x and `b` is z
/// (the river runs north-south); otherwise the other way round.
pub struct Course {
    za: i32,
    zb: i32,
    centre: Vec<i32>,
    rz: i32,
    /// `a` is z and `b` is x.
    swap: bool,
    /// The route point where it crosses.
    k: usize,
}

impl Course {
    fn at(&self, z: i32) -> i32 {
        self.centre[(z - self.za).clamp(0, self.zb - self.za) as usize]
    }

    /// World (x, z) of local `(a, b)`.
    fn xz(&self, a: i32, b: i32) -> (i32, i32) {
        if self.swap { (b, a) } else { (a, b) }
    }
}

/// How far past the band's start a river runs on into the scenery (a gorge in the mountains,
/// a stream into the woods).
const RIVER_RUN: f32 = 64.0;

/// A river's course: straight across the road (so its bridge is square), meandering more
/// and more away from it, from far in the scenery on one side to the other.
#[allow(clippy::too_many_arguments)]
fn river_course(
    lf: &Landform,
    route: &[(i32, i32, i32)],
    reach: &[Reach],
    rf: &RouteFrame,
    near: &Grid<i32>,
    strip: &Grid<f32>,
    band_start: &Grid<f32>,
    base: &Grid<f32>,
) -> Option<Course> {
    let (fx, fz) = lf.centre();
    let k = near
        .get(fx.round() as i32, fz.round() as i32)
        .filter(|&k| k >= 0)
        .map_or((lf.along.0 + lf.along.1) / 2, |k| k as usize)
        .min(route.len().checked_sub(1)?);
    let (tx, tz) = rf.tangent[k];
    let swap = tx.abs() < tz.abs();
    let (ca, rz) = if swap {
        (fz.round() as i32, route[k].0)
    } else {
        (fx.round() as i32, route[k].1)
    };
    // (As far as its bridge reaches.)
    let wider = (reach.get(k).copied().unwrap_or_default().width.paved as f32 - ROAD_HALF).max(0.0);
    let centre = |z: i32| -> i32 {
        let away = ((z - rz).abs() as f32 - wider).max(0.0);
        let amp = 24.0 * smoothstep(6.0, 50.0, away);
        ca + (amp * noise::fbm(lf.key, 0.0, z as f32, 34.0, 3)).round() as i32
    };
    let xz = |a: i32, b: i32| if swap { (b, a) } else { (a, b) };
    let inside = |z: i32| -> bool {
        let (x, zz) = xz(centre(z), z);
        base.idx(x, zz)
            .is_some_and(|i| strip.v[i] < band_start.v[i] + RIVER_RUN)
    };
    let span = if swap { base.w } else { base.d };
    let (mut za, mut zb) = (rz, rz);
    for _ in 0..span {
        if !inside(za - 1) {
            break;
        }
        za -= 1;
    }
    for _ in 0..span {
        if !inside(zb + 1) {
            break;
        }
        zb += 1;
    }
    if zb - za < 4 {
        return None;
    }
    // Smooth the bends into a continuous line (no jumps of more than a block per row).
    let mut c: Vec<i32> = (za..=zb).map(centre).collect();
    for j in 1..c.len() {
        c[j] = c[j].clamp(c[j - 1] - 1, c[j - 1] + 1);
    }
    Some(Course {
        za,
        zb,
        centre: c,
        rz,
        swap,
        k,
    })
}

/// The river's valley: the land along its course comes down toward a floor that only falls
/// downstream, with gentle sides, so the river reads as cut into the land rather than laid on
/// it. Run before the road's second profile, so the road dips to the bridge.
fn river_valley(h: &mut Grid<f32>, lf: &Landform, course: &Course) {
    let half_w = lf.width / 2;
    let n = (course.zb - course.za + 1) as usize;
    let along: Vec<f32> = (course.za..=course.zb)
        .map(|z| {
            let (x, zz) = course.xz(course.at(z), z);
            h.sample(x as f32, zz as f32)
        })
        .collect();
    let along = smooth_line(&along, 6);
    // Downstream is toward the lower end; the floor never rises downstream.
    let south = along[n - 1] <= along[0];
    let mut floor = along.clone();
    let mut cur = f32::MAX;
    let order: Vec<usize> = if south {
        (0..n).collect()
    } else {
        (0..n).rev().collect()
    };
    for &j in &order {
        cur = cur.min(along[j] - 1.0);
        floor[j] = cur.max(SEA_LEVEL as f32 + 1.0);
    }
    // Sides about one in two (steeper or gentler as the noise goes), as wide as the cut needs:
    // a valley, never a trench.
    let reach = half_w + 40;
    for (j, z) in (course.za..=course.zb).enumerate() {
        let c = course.at(z);
        for a in c - reach..=c + reach {
            let (x, zz) = course.xz(a, z);
            let Some(i) = h.idx(x, zz) else { continue };
            let off = (a - c).abs() as f32 - half_w as f32 - 1.0;
            let n = noise::fbm(lf.key ^ 21, x as f32, zz as f32, 24.0, 2);
            let slope = 0.45 + 0.2 * n;
            // Toward the course's ends the valley narrows and rises until it pinches out (no
            // cut-off edge across it), as if the stream came from further in the hills.
            let closing = (24.0 - (z - course.za).min(course.zb - z) as f32).max(0.0);
            let off = off + 1.5 * closing;
            let v = floor[j]
                + 0.5 * closing
                + 0.15 * off.clamp(0.0, 4.0)
                + slope * (off - 4.0).max(0.0);
            h.v[i] = h.v[i].min(v);
        }
    }
}

/// A river crossing the road: a meandering channel along its course, its water stepping down
/// in pools toward the lower end, under a bridge at the road.
fn river(
    h: &mut Grid<f32>,
    channel: &mut Grid<i32>,
    lf: &Landform,
    course: &Course,
    route: &[(i32, i32, i32)],
    reach: &[Reach],
    near_sea: bool,
) {
    let Some(&(_, _, road_half)) = route.get(course.k) else {
        return;
    };
    let road_surf = road_half / 2;
    let paved = reach.get(course.k).copied().unwrap_or_default().width.paved;
    let wider = (paved - crate::layout::ROAD_HALF).max(0);
    let (za, zb, rz) = (course.za, course.zb, course.rz);
    let half_w = lf.width / 2;
    // Bank height along it, then the water level: never rising downstream, a block below the
    // banks, and low enough to pass under the road.
    let bank: Vec<f32> = (za..=zb)
        .map(|z| {
            let c = course.at(z);
            (c - half_w - 1..=c + half_w + 1)
                .filter_map(|a| {
                    let (x, zz) = course.xz(a, z);
                    h.idx(x, zz).map(|i| h.v[i])
                })
                .fold(f32::MAX, f32::min)
        })
        .collect();
    let downstream_south = bank.last() <= bank.first();
    let order: Vec<usize> = if downstream_south {
        (0..bank.len()).collect()
    } else {
        (0..bank.len()).rev().collect()
    };
    let cross = (rz - za) as usize;
    // Where it meets the sea it is at the sea's level; elsewhere it may run a little below it
    // (it never joins the sea).
    let lowest = if near_sea { SEA_LEVEL } else { SEA_LEVEL - 4 };
    let mut level = vec![0i32; bank.len()];
    let mut cur = i32::MAX;
    for &j in &order {
        let mut l = (bank[j].floor() as i32 - 1).min(cur);
        // Under the bridge, a block of air between the water and the deck.
        if (j as i32 - cross as i32).abs() <= half_w + 4 + wider {
            l = l.min(road_surf - 2);
        }
        l = l.max(lowest);
        cur = l;
        level[j] = l;
    }
    for (j, z) in (za..=zb).enumerate() {
        // The water ends (sinks away) a little before the valley closes up downstream.
        let to_end = if downstream_south { zb - z } else { z - za };
        if to_end < 24 {
            continue;
        }
        let c = course.at(z);
        let l = level[j];
        for a in c - half_w - BANK..=c + half_w + BANK {
            let (x, zz) = course.xz(a, z);
            let Some(i) = h.idx(x, zz) else { continue };
            let off = (a - c).abs();
            if off <= half_w {
                let edge = smoothstep(0.0, half_w as f32 + 0.5, off as f32);
                h.v[i] = h.v[i].min(l as f32 - lf.depth as f32 + (lf.depth as f32 - 1.0) * edge);
                channel.v[i] = l;
            } else {
                // Soft banks: at least the water's level (so it stays put), and low enough
                // beside it to climb out, rising into the valley's sides.
                let up = l as f32 + 0.6 + 0.8 * (off - half_w - 1) as f32;
                h.v[i] = h.v[i].min(up).max(l as f32);
            }
        }
    }
}

/// How far beside a river's channel its banks are shaped.
const BANK: i32 = 4;

/// What [`lay_road`] needs to know of a road that is a deck where it meets water.
struct Decks<'a> {
    /// Whether the road abreast of a column is a deck.
    at: &'a dyn Fn(usize) -> bool,
    /// Whether it is at a deck's level ([`super::profile::deck_levels`]), per route point.
    held: &'a [bool],
    /// The water a column is meant to have.
    plan: &'a Grid<i32>,
    plan_kind: &'a Grid<WaterKind>,
    /// The road's columns that are decks.
    on_posts: &'a mut Grid<bool>,
}

impl Decks<'_> {
    /// Whether the road, its surface at `half` half blocks, is a deck over a column: there is meant to be
    /// water under it (a river has a bridge).
    fn over_water(&self, i: usize, half: i32) -> bool {
        let w = self.plan.v[i];
        w != NO_WATER && self.plan_kind.v[i] != WaterKind::River && half > 2 * w && (self.at)(i)
    }
}

/// Lays the road exactly: its bed at the profile's level (the paving with a slab on half
/// steps), a deck over river columns, and shoulders easing into the land beside the bed.
#[allow(clippy::too_many_arguments)]
fn lay_road(
    h: &mut Grid<f32>,
    road: &mut Grid<u8>,
    slab: &mut Grid<bool>,
    deck: &mut Grid<i32>,
    channel: &Grid<i32>,
    at: &RoadDist,
    route: &[(i32, i32, i32)],
    under: &[bool],
    keep: Option<&Grid<bool>>,
    other: Option<&Grid<u8>>,
    mut decks: Option<Decks<'_>>,
) {
    for i in 0..h.v.len() {
        let k = at.near.v[i];
        let (dist, paved) = (at.bed.v[i], at.paved.v[i]);
        // (An access road leaves the main road's own columns alone.)
        if other.is_some_and(|o| o.v[i] == 1) {
            continue;
        }
        // Inside a mountain the road runs in its tunnel (`cave`), not on the land.
        if k < 0 || dist > ROAD_HALF + 1.0 + SHOULDER_MAX || under[k as usize] {
            continue;
        }
        let half = route[k as usize].2;
        let surf = (half / 2) as f32;
        if paved <= ROAD_HALF + 0.5 {
            road.v[i] = 1;
            slab.v[i] = half % 2 != 0;
        } else if road.v[i] == 0 && dist <= ROAD_HALF + 1.0 + SHOULDER {
            road.v[i] = 2;
        }
        if channel.v[i] != NO_WATER {
            // A bridge: the river keeps its bed (beside the road too, so the water runs on
            // under the deck); the deck is the road's surface.
            if paved <= ROAD_HALF + 1.5 {
                deck.v[i] = half / 2;
                slab.v[i] = false;
            }
            continue;
        }
        if let Some(dk) = &mut decks
            && (dk.over_water(i, half) || dk.held[k as usize] && paved <= ROAD_HALF + 0.5)
        {
            // A deck: the water and its bed run on under it, no higher than the water beside it
            // (what stands there needs the room).
            if paved <= ROAD_HALF + 0.5 {
                deck.v[i] = half.div_euclid(2);
                dk.on_posts.v[i] = true;
            }
            if road.v[i] == 2 {
                road.v[i] = 0;
            }
            if dk.plan.v[i] == NO_WATER {
                h.v[i] = surf; // (its boards lie on the shore)
            } else if dist <= ROAD_HALF + 1.0 {
                h.v[i] = h.v[i].min(dk.plan.v[i] as f32);
            }
            continue;
        }
        if dist <= ROAD_HALF + 1.0 {
            h.v[i] = surf;
        } else if keep.is_some_and(|g| g.v[i]) {
            // (Laid again after the sites: their footprints keep their level.)
        } else {
            // An access road (laid beside `other`, the main road) climbs across a hillside:
            // its cutting's banks lie back further (a sunken lane, not a gully).
            let per = if other.is_some() { 2.6 } else { 1.5 };
            let wide = (per * (h.v[i] - surf).abs()).clamp(
                SHOULDER,
                SHOULDER_MAX + 4.0 * f32::from(u8::from(other.is_some())),
            );
            let t = smoothstep(ROAD_HALF + 1.0, ROAD_HALF + 1.0 + wide, dist);
            h.v[i] = lerp(surf, h.v[i], t);
        }
    }
}

/// An access road's centre line, from the road to its far end: (x, z, surface in half blocks);
/// and its width.
type AccessLine = (Vec<(i32, i32, i32)>, RoadWidth);

/// The access roads' centre lines with their surfaces (terrain v7): each from its cell
/// nearest the road along its cells to the far end (a village's gate), graded under the
/// road's slope limit ([`super::profile::grade`]) between the road's level where it leaves
/// it and the land's at its far end, following the land between (cutting into a hillside,
/// banked up below). Each with its width.
fn access_routes(
    access: &[AccessRoad],
    h: &Grid<f32>,
    route: &[(i32, i32, i32)],
    main: &RoadDist,
) -> Vec<AccessLine> {
    // It joins the road's paving.
    let (dr, near) = (&main.paved, &main.near);
    use std::collections::BTreeSet;
    let mut out = Vec::new();
    for (cells, road) in access {
        let set: BTreeSet<(i32, i32)> = cells
            .iter()
            .copied()
            .filter(|&(x, z)| h.idx(x, z).is_some())
            .collect();
        let dist_of = |c: &(i32, i32)| dr.get(c.0, c.1).unwrap_or(f32::MAX);
        let Some(&start) = set
            .iter()
            .min_by(|a, b| dist_of(a).total_cmp(&dist_of(b)).then(a.cmp(b)))
        else {
            continue;
        };
        let line = crate::roads::trace(&set, start);
        if line.len() < 2 {
            continue;
        }
        // On the road it is the road's level; at its far end the land's; between, the land
        // along it (averaged a little across).
        let on_road = |&(x, z): &(i32, i32)| dr.get(x, z).is_some_and(|d| d <= ROAD_HALF + 0.5);
        let road_level = |&(x, z): &(i32, i32)| {
            near.get(x, z)
                .filter(|&k| k >= 0)
                .map_or(LAND as f32, |k| route[k as usize].2.div_euclid(2) as f32)
        };
        let n = line.len();
        let wish: Vec<f32> = line
            .iter()
            .map(|c| {
                if on_road(c) {
                    road_level(c)
                } else {
                    h.get(c.0, c.1).unwrap_or(LAND as f32)
                }
            })
            .collect();
        let mut wish = smooth_line(&wish, 2);
        let mut fixed = vec![false; n];
        for (i, c) in line.iter().enumerate() {
            if on_road(c) {
                fixed[i] = true;
                wish[i] = road_level(c);
            }
        }
        fixed[n - 1] = true;
        let end = line[n - 1];
        wish[n - 1] = h.get(end.0, end.1).unwrap_or(LAND as f32).round();
        // Where it leaves the road (the cells beside the road are off its centre line).
        if !fixed[0] {
            fixed[0] = true;
            wish[0] = road_level(&line[0]);
        }
        let mut half = super::profile::grade(&wish, &fixed);
        // It leaves the road level with it, if there is room for that (a step up onto it would have to be
        // on the road).
        if let Some(last) = line.iter().rposition(on_road)
            && last + 2 < n
        {
            fixed[last + 1] = true;
            wish[last + 1] = wish[last];
            let level = super::profile::grade(&wish, &fixed);
            if level.windows(4).all(|w| (w[3] - w[0]).abs() <= 2) {
                half = level;
            }
        }
        let line = line
            .iter()
            .zip(&half)
            .map(|(&(x, z), &hh)| (x, z, hh))
            .collect();
        out.push((line, *road));
    }
    out
}

/// Whether the ground under a prop or stand-in is only eased toward its level, not levelled:
/// one wider than [`EASED_AREA`] columns beside the road (a thicket, a patch, an orchard: what
/// stands on it finds its feet on the ground as it is). Smaller ones, and anything on the road
/// (a gate, a portal), are levelled.
fn eased(s: &SiteIn, on_road: bool) -> bool {
    s.contact == Contact::Level
        && !s.single
        && !on_road
        && (s.max.0 - s.min.0 + 1) * (s.max.1 - s.min.1 + 1) > EASED_AREA
}

/// See [`eased`].
const EASED_AREA: i32 = 36;

/// Gives each site a ground level and blends the land to it softly: the level that disturbs
/// least (the median of the ground under it), never under water; a rounded, noisy outline a
/// little beyond the footprint; a smooth falloff, longer where the level differs more.
#[allow(clippy::too_many_arguments)]
pub(super) fn level_sites(
    h: &mut Grid<f32>,
    hi: &Grid<i32>,
    plan: &Grid<i32>,
    road: &Grid<u8>,
    deck: &Grid<i32>,
    channel: &Grid<i32>,
    occupied: &mut Grid<bool>,
    sites: &[SiteIn],
    seed: u64,
    marsh: &dyn Fn(usize) -> bool,
) -> BTreeMap<Path, SiteGround> {
    let mut out = BTreeMap::new();
    // The strongest pull on each column, and toward which level.
    let mut pull = h.like((0.0f32, 0.0f32));
    for s in sites {
        let mut under: Vec<i32> = Vec::new();
        let mut on_road: Vec<i32> = Vec::new();
        let mut wet = NO_WATER;
        for z in s.min.1..=s.max.1 {
            for x in s.min.0..=s.max.0 {
                if let Some(i) = hi.idx(x, z) {
                    under.push(hi.v[i]);
                    if road.v[i] == 1 {
                        on_road.push(hi.v[i].max(deck.v[i]));
                    }
                    wet = wet.max(plan.v[i]);
                    occupied.v[i] = true;
                }
            }
        }
        if under.is_empty() {
            continue;
        }
        under.sort_unstable();
        let (lo, top) = (under[0], under[under.len() - 1]);
        // Something standing on the road (a gate, a portal) is level with it.
        on_road.sort_unstable();
        let median = match on_road.get(on_road.len() / 2) {
            Some(&r) if !matches!(s.contact, Contact::Building | Contact::Stilts) => r,
            _ => under[under.len() / 2],
        };
        // A build on footings stands at the upper quartile (its footings reach down the rest
        // of the slope); everything else, buildings too, at the median (a building digs in:
        // `dig`).
        let pick = if s.contact == Contact::Footed && on_road.is_empty() {
            under[under.len() * 3 / 4]
        } else {
            median
        };
        let floor = if wet != NO_WATER { pick.max(wet) } else { pick };
        out.insert(
            s.path.clone(),
            SiteGround {
                floor_y: floor + 1,
                min: s.min,
                max: s.max,
                natural_min: lo,
                natural_max: top,
                wet: wet != NO_WATER && lo < wet,
            },
        );
        // A building meets the ground as it is (its foundation, its steps): nothing moves.
        // So does a build standing on footings.
        let meets = matches!(
            s.contact,
            Contact::Building | Contact::Footed | Contact::Stilts
        );
        if (s.single && floor == median)
            || (meets && wet == NO_WATER)
            || s.contact == Contact::Stilts
        {
            continue;
        }
        // Paving is eased toward its level, never flattened: it follows the ground gently; so
        // is the ground under a wide prop or stand-in beside the road (terrain v6: v5
        // levelled each exactly, a flat rectangle in the land).
        let soft = s.contact == Contact::Paved || eased(s, !on_road.is_empty());
        let strength = if soft { 0.55 } else { 1.0 };
        // A prop or a portal whose foot is known is levelled round what it stands on the
        // ground, not round its whole footprint (terrain v8: a portal's forecourt paves the
        // ground as it is; only the portal's row is level).
        let feet = s
            .stands
            .as_ref()
            .filter(|_| !soft && s.contact == Contact::Level && !s.single);
        if feet.is_some_and(Vec::is_empty) {
            continue;
        }
        let key = noise::sub(seed, &s.path.to_string());
        let spread = (top - lo).max((floor - lo).abs()) as f32;
        let fall = (1.5 * spread).clamp(3.0, 10.0);
        // A building in a marsh stands on a hummock of its own: here the water comes up to the walls, there
        // the land goes on.
        let middle = ((s.min.0 + s.max.0) / 2, (s.min.1 + s.max.1) / 2);
        let hummock =
            if s.contact == Contact::Building && hi.idx(middle.0, middle.1).is_some_and(marsh) {
                5.0
            } else {
                0.0
            };
        let (fx0, fz0, fx1, fz1) = (
            s.min.0 as f32,
            s.min.1 as f32,
            s.max.0 as f32,
            s.max.1 as f32,
        );
        let reach = (fall + 4.0 + hummock) as i32;
        for z in s.min.1 - reach..=s.max.1 + reach {
            for x in s.min.0 - reach..=s.max.0 + reach {
                let Some(i) = h.idx(x, z) else { continue };
                if road.v[i] == 1 || channel.v[i] != NO_WATER {
                    continue;
                }
                let (px, pz) = (x as f32, z as f32);
                let r = match feet {
                    Some(f) => f
                        .iter()
                        .map(|&(a, b)| {
                            let (dx, dz) = ((a - x) as f32, (b - z) as f32);
                            dx * dx + dz * dz
                        })
                        .fold(f32::MAX, f32::min)
                        .sqrt(),
                    None => {
                        let dx = (fx0 - px).max(px - fx1).max(0.0);
                        let dz = (fz0 - pz).max(pz - fz1).max(0.0);
                        (dx * dx + dz * dz).sqrt()
                    }
                };
                // Exactly level just around the footprint (a rounded, noisy outline half a
                // block to two blocks out); beyond, the pull eases off quickly and never
                // fully flattens.
                let core = 0.5 + 0.75 * (noise::fbm(key, px, pz, 6.0, 2) + 1.0);
                let (core, fall) = if hummock > 0.0 && r > 0.0 {
                    let n = noise::fbm(key ^ 1, px, pz, 9.0, 2);
                    (core - 1.0 + hummock * (0.3 + 1.8 * n), 1.5)
                } else {
                    (core, fall)
                };
                let m = strength
                    * (1.0 - smoothstep(core, core + fall, r))
                    * if r <= core { 1.0 } else { 0.8 };
                if m > pull.v[i].0 {
                    pull.v[i] = (m, floor as f32);
                }
            }
        }
    }
    for (i, &(m, f)) in pull.v.iter().enumerate() {
        if m > 0.0 {
            h.v[i] = lerp(h.v[i], f, m);
        }
    }
    out
}

/// The route's z at x, for a route running east (one point per x), clamped to its ends
/// (tests on such maps).
#[cfg(test)]
pub fn route_z_full(route: &[(i32, i32, i32)], x: i32) -> i32 {
    match route.first() {
        None => 0,
        Some(&(x0, _, _)) => route[(x - x0).clamp(0, route.len() as i32 - 1) as usize].1,
    }
}
