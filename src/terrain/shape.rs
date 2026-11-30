//! Shaping the heightfield: background solve, landforms, detail, the route, sites, barriers.
//!
//! In order (docs/TERRAIN.md has the reasoning):
//!
//! 1. the route's height profile from the landforms along it ([`super::profile`]);
//! 2. **background targets**, composited in priority order: the edge's mountains or forest
//!    hills beyond the playable strip, the sea, wetlands, the route corridor; plus a weak pull
//!    everywhere toward the route's level nearby;
//! 3. the **membrane solve** through them ([`super::solve`]) at a quarter resolution, so land
//!    between and beyond features blends smoothly; where a target is strong it is kept exactly;
//! 4. **landforms** blended in locally (plateaus, peaks, pillars, ridges, basins, wetland
//!    pools), each with its own falloff beyond its footprint;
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

/// Scenery beyond the playable strip, in blocks (the proposal's 64 to 128).
pub const MARGIN: i32 = 80;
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
/// The barrier band's width.
pub const BAND_WIDTH: f32 = 7.0;
/// Blocks of road on each side of the centre line (the road is 3 wide).
pub const ROAD_HALF: f32 = 1.0;
/// Shoulders beside the road ease from its level to the land over this many blocks.
const SHOULDER: f32 = 5.0;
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
/// How far past the band's start the invisible barrier stands, per edge (`[cliffs, forest,
/// sea]`): partway up the foot of the mountains, at the forest's front, out in the water.
const RING: [f32; 3] = [4.0, 1.0, 5.0];
/// Invisible barriers rise this far above the highest place a player could stand nearby.
const BARRIER_HEADROOM: i32 = 4;
/// Water between a sea stack and the headland its bridge starts from.
pub const STACK_GAP: i32 = 8;
/// How far a wetland around a whole area spreads beyond the area's footprint.
const WETLAND_SPREAD: f32 = 22.0;
/// No water level marker.
pub const NO_WATER: i32 = i32::MIN;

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
    /// Bridge deck y (on road columns over a river), or [`NO_WATER`].
    pub deck: Grid<i32>,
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
    /// Loose rock jutting out from under a sea stack's lip (an undercut look): `(x, y, z)`.
    pub overhang: Vec<(i32, i32, i32)>,
    /// Site footprints (vegetation keeps off them).
    pub occupied: Grid<bool>,
    /// Tidal flats (shallows): sand and mud a block under the water or just breaking it,
    /// seagrass.
    pub flats: Grid<bool>,
    pub areas: Vec<AreaInfo>,
    pub sites: BTreeMap<Path, SiteGround>,
    /// The route: (x, z, surface in half blocks).
    pub route: Vec<(i32, i32, i32)>,
    pub seed: u64,
}

/// Shapes the terrain for a skeleton and the sites standing on it.
pub fn shape(sk: &Skeleton, sites: &[SiteIn], seed: u64) -> Result<Shaped, Vec<Diagnostic>> {
    let half = super::profile::profile(&sk.route, &sk.landforms, None)?;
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
        // Join steps in z, as the painted road does.
        let pz = if k > 0 && (route[k - 1].0 - x).abs() <= 1 {
            route[k - 1].1
        } else {
            z
        };
        for zz in pz.min(z)..=pz.max(z) {
            labels.set(x, zz, k as i32);
        }
    }
    let (dr, near) = grid::distance_labelled(&labels);
    // Road inside a mountain (an underground area): the land over it isn't the road's.
    let under_k: Vec<bool> = route
        .iter()
        .map(|r| sk.undergrounds.iter().any(|u| u.holds_x(r.0)))
        .collect();
    let under_at = |i: usize| -> bool { near.v[i] >= 0 && under_k[near.v[i] as usize] };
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
    let abreast = |x: i32, dr: f32| -> Option<f32> {
        let n = ambient.len() as i32;
        let first = route.first()?.0;
        let k = (x - first).clamp(0, n - 1);
        let r = (0.8 * dr).round() as i32;
        let (lo, hi) = ((k - r).max(0), (k + r).min(n - 1));
        let sum = prefix[hi as usize + 1] - prefix[lo as usize];
        Some((sum / f64::from(hi - lo + 1)) as f32)
    };
    let k_valley = noise::sub(seed, "valley");
    let mut reference: Vec<f32> = (0..w * d)
        .map(|i| {
            let k = near.v[i];
            let (x, _) = base.xz(i);
            let a = if k < 0 {
                LAND as f32
            } else {
                let at = ambient[k as usize];
                abreast(x, dr.v[i]).map_or(at, |far| lerp(at, far, smoothstep(4.0, 24.0, dr.v[i])))
            };
            // The land rises gently away from the road, as in a valley.
            let (x, z) = base.xz(i);
            let slope = 0.12 + 0.1 * noise::fbm(k_valley, x as f32, z as f32, 80.0, 2);
            a + slope * (dr.v[i] - 10.0).max(0.0)
        })
        .collect();

    // --- The playable strip: room either side of the road, about as wide as the area but
    // opening into bays and narrowing between them, plus whatever stands beside the road.
    let (area_blend, edges) = blend_by_x(&base, &sk.areas, &dr, noise::sub(seed, "borders"));
    let k_reach = noise::sub(seed, "reach");
    let mut inside = base.like(false);
    for (i, v) in inside.v.iter_mut().enumerate() {
        let (a, _, _) = area_blend.v[i];
        // As wide as the area (at most `MAX_REACH`: a wide area is wide for what stands in
        // it, which keeps its own room below); an underground area's ends are only the road
        // (its width is inside the mountain).
        let half = sk.areas.get(a as usize).map_or(ROAD_REACH, |a| {
            if sk.undergrounds.iter().any(|u| u.path == a.path) {
                ROAD_REACH
            } else {
                ((a.max.1 - a.min.1) as f32 / 2.0).min(MAX_REACH)
            }
        });
        let (x, z) = base.xz(i);
        let n = noise::fbm(k_reach, x as f32, z as f32, 70.0, 3) * 0.5 + 0.5;
        let in_mountain = sk.undergrounds.iter().any(|u| u.holds_x(x));
        if dr.v[i] <= ROAD_REACH.max(half * (0.5 + 0.7 * n)) && !in_mountain {
            *v = true;
        }
    }
    // ...and whatever stands beside it (not what stands inside a mountain).
    for st in sites.iter().filter(|s| s.room.is_none()) {
        // At the foot of a mountain over an underground area (a tunnel mouth), only a little:
        // beyond is the mountain, not room to wander up its flank.
        let lead = super::cave::MOUNTAIN_LEAD;
        let at_mountain = sk
            .undergrounds
            .iter()
            .any(|u| st.max.0 >= u.x_in - lead && st.min.0 <= u.x_out + lead);
        let pad = if st.single || at_mountain {
            3
        } else {
            SITE_ROOM
        };
        for z in st.min.1 - pad..=st.max.1 + pad {
            for x in st.min.0 - pad..=st.max.0 + pad {
                if !sk.undergrounds.iter().any(|u| u.holds_x(x)) {
                    inside.set(x, z, true);
                }
            }
        }
    }
    let strip = grid::distance(&inside);
    // The room that is needed (the road's reach, and room round what stands beside it), as
    // opposed to the area's width, which is only room to wander: spurs of the mountains may
    // come down into that.
    let mut needed = base.like(false);
    for (i, v) in needed.v.iter_mut().enumerate() {
        *v = dr.v[i] <= ROAD_REACH;
    }
    for st in sites.iter().filter(|s| s.room.is_none()) {
        let pad = if st.single { 3 } else { SITE_ROOM };
        for z in st.min.1 - pad..=st.max.1 + pad {
            for x in st.min.0 - pad..=st.max.0 + pad {
                needed.set(x, z, true);
            }
        }
    }
    let to_needed = grid::distance(&needed);
    let k_band = noise::sub(seed, "band");
    let mut band_start = base.like(0.0f32);
    for i in 0..w * d {
        let (x, z) = base.xz(i);
        let n = noise::fbm(k_band, x as f32, z as f32, 50.0, 3) * 0.5 + 0.5;
        band_start.v[i] = BAND_START + BAND_WOBBLE * n;
    }

    // Spurs: ridges running down from the mountains into the land in front of them, and bays
    // between them where the meadow runs back into the mountains, so the mountains flow round
    // a wide valley instead of standing round its edge like the wall of a cut-out (play-test
    // of v4, Emberwick): where the band (and the mountains' foot) starts moves forward on a
    // spur and back in a bay. Never into the room that is needed (the road's reach, room
    // round what stands beside it).
    let k_spur = noise::sub(seed, "spurs");
    for i in 0..w * d {
        let c = edges.v[i][Edge::Cliffs.index()];
        if c <= 0.0 {
            continue;
        }
        let (x, z) = base.xz(i);
        let (fx, fz) = (x as f32, z as f32);
        // Rounded lobes (a ridged noise's sharp crests made knife-edged spurs).
        let sp = smoothstep(-0.1, 0.6, noise::fbm(k_spur, fx, fz, 55.0, 2));
        let room = smoothstep(6.0, 18.0, to_needed.v[i]);
        let reach = 10.0 + 16.0 * (noise::fbm(k_spur ^ 1, fx, fz, 60.0, 2) * 0.5 + 0.5);
        band_start.v[i] -= c * (reach * sp - 6.0 * (1.0 - sp)) * room;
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
        let last = sk.route.last().map_or(lf.max.0, |p| p.0);
        let first = sk.route.first().map_or(lf.min.0, |p| p.0);
        for i in 0..w * d {
            let (x, z) = base.xz(i);
            let s = sea_distance(lf, &sk.route, x, z, first, last);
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
    for (i, &r) in reference.iter().enumerate() {
        let (x, z) = base.xz(i);
        let (fx, fz) = (x as f32, z as f32);
        let ds = strip.v[i];
        let d0 = band_start.v[i];
        // Behind cliffs, mountains rising at once, gentler further up; behind a forest, wooded
        // hills; beyond a sea edge, the sea floor. They blend where areas' edges differ.
        let [c, f, sw] = edges.v[i];
        let (mut t, mut a) = (0.0, 0.0);
        let coast = coast_factor(to_sea.v[i], fx, fz, k_hill);
        if c > 0.0 {
            t += c * (r + coast * mountain(ds - d0, fx, fz, k_mtn, k_hill));
            a += c * smoothstep(d0 - 7.0, d0 + 3.0, ds);
        }
        if f > 0.0 {
            let body = noise::eroded(k_hill, fx, fz, 70.0, 4) * 0.5 + 0.5;
            t += f * (r + 1.0 + smoothstep(d0 + 4.0, d0 + 60.0, ds) * (6.0 + 16.0 * body));
            a += f * 0.7 * smoothstep(d0, d0 + 25.0, ds);
        }
        if sw > 0.0 {
            let e = (ds - d0).max(0.0);
            t += sw * (SEA_LEVEL as f32 - 2.0 - (0.35 * e).min(9.0));
            a += sw * smoothstep(d0 - 9.0, d0 + 2.0, ds);
        }
        over(&mut tgt, &mut wgt, i, t, a);
        // Over road inside a mountain (an underground area), the mountain itself: the same
        // ridged crests as the mountains beyond the edge, rising from both mouths.
        // How far into the mountain (along the road) a column is; the mouths wobble a little.
        let into = sk
            .undergrounds
            .iter()
            .map(|u| (x - u.x_in).min(u.x_out - x))
            .max()
            .map_or(-100.0, |e| {
                e as f32 + 4.0 * noise::fbm(k_mtn ^ 7, fx, fz, 18.0, 2)
            });
        // The same mountains as beyond a cliffs edge, their foot `MOUNTAIN_LEAD` blocks
        // before each mouth (the road climbs into it in a cutting; `cave::cover`).
        // Away from the road its foot wanders far (spurs and bays: v4's ran straight across
        // the land, a plain wall); by the road it keeps to the mouths.
        let spurs = 4.0 + 18.0 * smoothstep(8.0, 45.0, dr.v[i]);
        let e = into
            + super::cave::MOUNTAIN_LEAD as f32
            + 6.0 * noise::fbm(k_mtn ^ 9, fx, fz, 40.0, 2)
            + spurs * noise::fbm(k_mtn ^ 11, fx, fz, 28.0, 3);
        if e > -8.0 {
            // Rising over twice the distance the edge's mountains do (v4's rose at once from
            // a straight foot: a plain, sheer wall at the entry), in ledges.
            let m = ledged(mountain(0.6 * e, fx, fz, k_mtn, k_hill), fx, fz, k_mtn);
            let t = r + coast * m;
            // It fades out far from the road (into the scenery beyond it).
            let near_road = 1.0 - smoothstep(60.0, 110.0, dr.v[i]);
            over(
                &mut tgt,
                &mut wgt,
                i,
                t,
                smoothstep(-8.0, 10.0, e) * near_road,
            );
        }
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
        for_near(&base, lf, 16 + spread as i32, |i, x, z| {
            let sd = rect_sd(lf, x, z) - spread;
            let a = 1.0 - smoothstep(0.0, 16.0, sd);
            over(&mut tgt, &mut wgt, i, lf.top as f32, a);
        });
    }
    for i in (0..w * d).filter(|&i| !under_at(i)) {
        let a = 1.0 - smoothstep(3.0, 14.0, dr.v[i]);
        over(&mut tgt, &mut wgt, i, route_surf(i), a);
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
    let mut ordered: Vec<&Landform> = sk.landforms.iter().collect();
    ordered.sort_by_key(|l| (l.form == Form::Basin, l.top, l.min));
    for lf in ordered {
        match lf.form {
            Form::Plateau | Form::Peak | Form::Pillar => {
                raise(&mut h, &mut tops, lf, &reference, &base)
            }
            Form::Ridge => ridge(&mut h, lf, &sk.route, &reference, &base),
            Form::Wetland => {
                let edge = (&strip, &band_start);
                wetland(&mut h, &mut plan, &mut plan_kind, lf, &base, k_pool, edge)
            }
            Form::Basin => basin(&mut h, &mut plan, &mut plan_kind, lf, &route, &base),
            Form::Flats => flats(&mut h, &mut plan, &mut plan_kind, &mut tops, lf, &dr, &base),
            Form::Sea | Form::Channel => {}
        }
    }

    // --- Detail: eroded-looking noise, scaled by roughness, none near the road or on tops.
    let k_detail = noise::sub(seed, "detail");
    let k_fine = noise::sub(seed, "fine");
    for i in 0..w * d {
        let (x, z) = base.xz(i);
        let (fx, fz) = (x as f32, z as f32);
        let near_road = if under_at(i) {
            1.0
        } else {
            0.25 + 0.75 * smoothstep(3.0, 14.0, dr.v[i])
        };
        let wild = smoothstep(band_start.v[i], band_start.v[i] + 30.0, strip.v[i]);
        let wet = if plan.v[i] != NO_WATER && plan_kind.v[i] != WaterKind::Sea {
            0.2
        } else {
            1.0
        };
        let amp = (1.5 + 7.0 * rough(i)) * near_road * (1.0 - tops.v[i]) * wet + 5.0 * wild;
        let n =
            noise::eroded(k_detail, fx, fz, 56.0, 5) + 0.25 * noise::fbm(k_fine, fx, fz, 9.0, 2);
        h.v[i] += amp * n;
    }

    // --- River valleys (the road then dips to its bridges).
    let courses: Vec<(&Landform, Course)> = sk
        .landforms
        .iter()
        .filter(|l| l.form == Form::Channel)
        .filter_map(|lf| river_course(lf, &route, &strip, &band_start, &base).map(|c| (lf, c)))
        .collect();
    for (lf, c) in &courses {
        river_valley(&mut h, lf, c);
    }

    // --- The road again, now following the shaped land where nothing else is asked of it.
    let along: Vec<f32> = route
        .iter()
        .map(|&(x, z, _)| {
            let s: f32 = (-2..=2).map(|o| h.sample(x as f32, (z + o) as f32)).sum();
            s / 5.0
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
        let pieces: Vec<(i32, i32)> = sites
            .iter()
            .filter(|st| st.room.is_some())
            .filter_map(|st| {
                // Standing on the road (not beside it, like the hall's side chambers).
                let c = (st.min.0 + st.max.0) / 2;
                let rk = route.iter().position(|r| r.0 == c)?;
                let on = (st.min.1 - 1..=st.max.1 + 1).contains(&route[rk].1);
                (on && rk > a && rk < b).then_some((st.min.0, st.max.0))
            })
            .collect();
        let levels = underground_levels(&route[a..b], before, after, &pieces, seed);
        along[a..b].copy_from_slice(&levels);
    }
    // Where it crosses a river, the road keeps high enough for a block of air between the
    // deck and water at the sea's level (a river meeting the sea can't run lower).
    for (lf, _) in &courses {
        let (a, b) = (lf.min.0 - 8, lf.max.0 + 8);
        for (k, r) in route.iter().enumerate() {
            if (a..=b).contains(&r.0) {
                along[k] = along[k].max(SEA_LEVEL as f32 + 2.0);
            }
        }
    }
    let half2 = super::profile::profile(&sk.route, &sk.landforms, Some(&along))?;
    for (r, &hh) in route.iter_mut().zip(&half2) {
        r.2 = hh;
    }

    // --- Rivers.
    let mut deck = base.like(NO_WATER);
    let mut channel = base.like(NO_WATER); // river water level per channel column
    for (lf, c) in &courses {
        let near_sea = (c.za..=c.zb).any(|z| {
            h.idx(c.at(z), z)
                .is_some_and(|i| sea_side.v[i] > 0.0 || plan_kind.v[i] == WaterKind::Sea)
        });
        river(&mut h, &mut channel, lf, c, &route, near_sea);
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
    let caves = super::cave::plan(&base, &sk.undergrounds, &rooms, &route, seed);

    // --- The route, exactly.
    let mut road = base.like(0u8);
    let mut slab = base.like(false);
    lay_road(
        &mut h, &mut road, &mut slab, &mut deck, &channel, &dr, &near, &route, &under_k,
    );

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
        &channel,
        &mut occupied,
        &surface_sites,
        seed,
    );
    // Paths (streets, side paths) are kept clear like the sites: plants and trees keep off.
    for &(x, z) in &sk.paths {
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
            .map_or_else(|| route_surf_x(&route, c.0), |c| c.floor);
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
    // The mountain over it, with room to spare.
    super::cave::cover(&caves, &mut h, &near, &dr, &route, seed);
    lay_road(
        &mut h, &mut road, &mut slab, &mut deck, &channel, &dr, &near, &route, &under_k,
    );
    for (i, v) in hi.v.iter_mut().enumerate() {
        *v = h.v[i].round() as i32;
    }
    // Inside a site's footprint the ground is exactly its level (not where a mountain stands
    // over carved space: a tunnel mouth's back is set into the cliff).
    for sg in surface_sites
        .iter()
        .filter(|s| !s.single && s.contact == Contact::Level)
        .filter_map(|s| site_grounds.get(&s.path))
    {
        for z in sg.min.1..=sg.max.1 {
            for x in sg.min.0..=sg.max.0 {
                if let Some(i) = hi.idx(x, z)
                    && road.v[i] == 0
                    && channel.v[i] == NO_WATER
                    && !caves.under_x(x)
                {
                    hi.v[i] = sg.floor_y - 1;
                }
            }
        }
    }
    super::cave::enforce(&caves, &mut hi);
    // Over shallows only the road itself stays up: beside it the water comes right to the
    // causeway's stones (what stands there builds them down to the bed).
    let mut flats_at = base.like(false);
    for lf in sk.landforms.iter().filter(|l| l.form == Form::Flats) {
        for_near(&base, lf, 26, |i, x, z| {
            if road.v[i] == 1 || flats_out(lf, &dr, i, x, z) > 0.0 {
                return;
            }
            flats_at.v[i] = true;
            hi.v[i] = hi.v[i].min(flats_bed(lf, x, z).round() as i32);
            plan.v[i] = plan.v[i].max(SEA_LEVEL);
            plan_kind.v[i] = WaterKind::Sea;
        });
    }

    // --- Sea stacks stand apart: water between them and the headland, a bridge across.
    let mut posts = base.like(NO_WATER);
    let mut arch = base.like(NO_WATER);
    let mut overhang = Vec::new();
    for lf in sk.landforms.iter().filter(|l| l.form == Form::Pillar) {
        stack(
            &mut hi,
            &mut plan,
            &mut plan_kind,
            &mut road,
            &mut deck,
            &mut posts,
            &mut arch,
            &mut overhang,
            lf,
            &route,
            &dr,
        );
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

    // --- Water.
    let (mut water, mut water_kind, mut fall) =
        super::water::fill(&mut hi, &plan, &plan_kind, &road, &deck);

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
    );
    for (i, &b) in barrier.v.iter().enumerate() {
        if b != NO_WATER || posts.v[i] != NO_WATER {
            water.v[i] = NO_WATER;
            water_kind.v[i] = WaterKind::None;
            fall.v[i] = NO_WATER;
        }
    }

    Ok(Shaped {
        surface: hi,
        natural,
        water,
        fall,
        water_kind,
        road,
        slab,
        deck,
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
        occupied,
        flats: flats_at,
        areas: sk.areas.clone(),
        sites: site_grounds,
        route,
        seed,
    })
}

/// v1's mountains above the land's level, `e` blocks past where they start: rising at once
/// and gentler further up (`1 - (1 - u)²` over 70 blocks, ridged crests up to 60), eased in
/// over the first ten to twenty blocks through rolling foothills (3 to 9 blocks), so meadow
/// runs into hills and hills into mountains with no seam. Rock shows only where it's steep.
/// The cliffs edge and the mountain over an underground area both use it.
fn mountain(e: f32, fx: f32, fz: f32, k_mtn: u64, k_hill: u64) -> f32 {
    let crest = noise::ridged(k_mtn, fx, fz, 90.0, 4);
    let body = noise::eroded(k_hill, fx, fz, 50.0, 4) * 0.5 + 0.5;
    let foot = smoothstep(-5.0, 12.0, e) * (3.0 + 6.0 * body);
    let u = (e.max(0.0) / 70.0).min(1.0);
    let rise = smoothstep(-4.0, 18.0, e) * (1.0 - (1.0 - u) * (1.0 - u));
    foot + rise * (16.0 + 44.0 * crest)
}

/// The road's levels through an underground stretch (`route`, its mouths' level stretches
/// included at both ends): level at `before` through the first mouth and at `after` through
/// the last, level over each piece standing on it (`pieces`: x ranges; pieces less than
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
    let x0 = route[0].0;
    let m = MOUTH_LEVEL as i32;
    // Level spans along the road (indices), joined where they nearly touch.
    let mut spans: Vec<(i32, i32)> = vec![(0, m - 1)];
    let mut ps: Vec<(i32, i32)> = pieces
        .iter()
        .map(|&(lo, hi)| ((lo - x0 - 1).max(0), (hi - x0 + 1).min(n as i32 - 1)))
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

/// Pieces on an underground road closer than this (blocks) share one level.
const CAVE_JOIN: i32 = 4;
/// The steepest a natural stretch of underground road slopes: a block in this many.
const CAVE_SLOPE: f32 = 4.0;

/// A mountainside in ledges: its height `v` (above the land) gathered into steps 4 to 6
/// blocks apart, steep between and shelving on top (where grass and scree settle), more so
/// higher up; never on the foothills.
fn ledged(v: f32, fx: f32, fz: f32, k: u64) -> f32 {
    let l = 5.0 + 1.0 * noise::fbm(k ^ 21, fx, fz, 40.0, 2);
    let q = v / l + 0.5 * noise::fbm(k ^ 23, fx, fz, 25.0, 2);
    let stepped = (q.floor() + smoothstep(0.5, 1.0, q - q.floor())) * l;
    let shift = stepped - (v / l) * l + (v / l - q) * l;
    lerp(v, v + shift, 0.6 * smoothstep(6.0, 14.0, v))
}

/// How much of a mountain's height stands at `to_sea` blocks from the sea: none at the shore
/// (low ground, rocks and shelves there), all of it about fifty blocks inland, the line
/// wandering so the coast isn't a contour.
fn coast_factor(to_sea: f32, fx: f32, fz: f32, k_hill: u64) -> f32 {
    let wander = 10.0 * noise::fbm(k_hill ^ 3, fx, fz, 45.0, 2);
    let u = smoothstep(2.0, 55.0, to_sea + wander);
    // Concave: the slope is gentlest near the water.
    u * u * (0.4 + 0.6 * u)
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

/// The road's surface y at column x (the nearest route point by x).
fn route_surf_x(route: &[(i32, i32, i32)], x: i32) -> i32 {
    let Some(first) = route.first() else {
        return LAND;
    };
    let k = (x - first.0).clamp(0, route.len() as i32 - 1) as usize;
    route[k].2.div_euclid(2)
}

/// For each column: the area it belongs to along the route (by x), the next one, and how far
/// it is toward the next (0 inside an area, ramping across the road between two).
fn blend_by_x(
    base: &Grid<f32>,
    areas: &[AreaInfo],
    dr: &Grid<f32>,
    key: u64,
) -> (Grid<AreaBlend>, Grid<[f32; 3]>) {
    let mut out = base.like((0u8, 0u8, 0.0f32));
    if areas.is_empty() {
        let mut e = [0.0; 3];
        e[Edge::Forest.index()] = 1.0;
        return (out, base.like(e));
    }
    let mut order: Vec<usize> = (0..areas.len()).collect();
    order.sort_by_key(|&i| areas[i].min.0);
    let per_x: Vec<(u8, u8, f32)> = (0..base.w as i32)
        .map(|i| {
            let x = base.x0 + i;
            let mut res = (order[0] as u8, order[0] as u8, 0.0);
            for (k, &a) in order.iter().enumerate() {
                let ar = &areas[a];
                if x < ar.min.0 {
                    if k > 0 {
                        let p = order[k - 1];
                        let (e, s) = (areas[p].max.0, ar.min.0);
                        let t = ((x - e) as f32 / (s - e).max(1) as f32).clamp(0.0, 1.0);
                        res = (p as u8, a as u8, t);
                    }
                    break;
                }
                res = (a as u8, a as u8, 0.0);
            }
            res
        })
        .collect();
    // How much each x is edged by each kind, eased over the borders (for the scenery's
    // shape, which blends; the barrier itself is one kind or another).
    let edge_x: Vec<[f32; 3]> = per_x
        .iter()
        .map(|&(a, b, t)| {
            let mut e = [0.0f32; 3];
            e[areas[a as usize].edge.index()] += 1.0 - t;
            e[areas[b as usize].edge.index()] += t;
            e
        })
        .collect();
    const EASE: usize = 24;
    let n = edge_x.len();
    let edge_x: Vec<[f32; 3]> = (0..n)
        .map(|k| {
            let (lo, hi) = (k.saturating_sub(EASE), (k + EASE).min(n - 1));
            let mut e = [0.0f32; 3];
            for v in &edge_x[lo..=hi] {
                for c in 0..3 {
                    e[c] += v[c];
                }
            }
            e.map(|v| v / (hi - lo + 1) as f32)
        })
        .collect();
    // Away from the road the borders between areas wander (by up to `WANDER` blocks), so
    // biomes and edges don't change along straight north-south lines.
    // The farther from the road, the more they wander.
    const WANDER: f32 = 44.0;
    let mut edges = base.like([0.0f32; 3]);
    for (i, v) in out.v.iter_mut().enumerate() {
        let (x, z) = base.xz(i);
        let away = smoothstep(8.0, 40.0, dr.v[i]);
        let reach = WANDER + 0.8 * (dr.v[i] - 40.0).max(0.0);
        let shift = reach * away * noise::fbm(key, x as f32, z as f32, 56.0, 3);
        let k = ((i % base.w) as i32 + shift.round() as i32).clamp(0, base.w as i32 - 1) as usize;
        *v = per_x[k];
        edges.v[i] = edge_x[k];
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
fn smooth_line(v: &[f32], r: usize) -> Vec<f32> {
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
        let over_tunnel = caves.mountain_x(hi.xz(i).0) && strip.v[i] >= 1.0;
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
/// road's edge) drops into water, and a bridge spans the gap from the road to the top, at
/// the road's level, with rails and supports (palette blocks; see `paint`). The stack's lip
/// juts out here and there over the water.
#[allow(clippy::too_many_arguments)]
fn stack(
    hi: &mut Grid<i32>,
    plan: &mut Grid<i32>,
    plan_kind: &mut Grid<WaterKind>,
    road: &mut Grid<u8>,
    deck: &mut Grid<i32>,
    posts: &mut Grid<i32>,
    arch: &mut Grid<i32>,
    overhang: &mut Vec<(i32, i32, i32)>,
    lf: &Landform,
    route: &[(i32, i32, i32)],
    dr: &Grid<f32>,
) {
    let Some(&(rx0, _, _)) = route.first() else {
        return;
    };
    let (cx, cz) = lf.centre();
    let k = (cx.round() as i32 - rx0).clamp(0, route.len() as i32 - 1) as usize;
    let (_, rz, half) = route[k];
    let sign = if cz >= rz as f32 { 1 } else { -1 };
    let road_y = half / 2;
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
    let side = |x: i32, z: i32| -> bool {
        let rzx = route_z_full(route, x);
        sign * (z - rzx) > 0
    };
    let sd = |x: i32, z: i32| pillar_sd(lf, x, z);
    let gap = STACK_GAP as f32;
    let floor = SEA_LEVEL - 3;
    let reach = STACK_GAP + 3;
    for z in lf.min.1 - reach..=lf.max.1 + reach {
        for x in lf.min.0 - reach..=lf.max.0 + reach {
            let Some(i) = hi.idx(x, z) else { continue };
            let s = sd(x, z);
            // Only the strait between the road and the stack (the half of the stack facing
            // the road); its other faces are its own.
            let facing = (sign as f32) * (z as f32 - cz) < -1.0;
            if s <= 0.3 || s > gap + 1.0 || !side(x, z) || !facing {
                continue;
            }
            // Down to the water: steep from the road's shoulder, a sheer face at the stack.
            let off = dr.v[i];
            if off < ROAD_HALF + 2.5 {
                continue;
            }
            let t = smoothstep(ROAD_HALF + 2.5, ROAD_HALF + 5.0, off);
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
    let bx = cx.round() as i32;
    // The lip: here and there a block or two juts out over the face.
    let k_lip = noise::sub(lf.key, "lip");
    for z in lf.min.1 - 4..=lf.max.1 + 4 {
        for x in lf.min.0 - 4..=lf.max.0 + 4 {
            let s = sd(x, z);
            if !(0.3..=1.3).contains(&s) || hi.get(x, z).is_none_or(|h| h >= top - 3) {
                continue;
            }
            if noise::unit(k_lip, x, z) < 0.3 {
                overhang.push((x, top, z));
                if noise::unit(k_lip ^ 1, x, z) < 0.4 {
                    overhang.push((x, top - 1, z));
                }
            }
        }
    }
    // Undercut: in stretches along the waterline the sea has cut a notch under the face.
    let k_cut = noise::sub(lf.key, "undercut");
    // Rubble: fallen rock in the water around the foot, a few blocks breaking the surface.
    let k_rub = noise::sub(lf.key, "rubble");
    let before = hi.clone();
    for z in lf.min.1 - 7..=lf.max.1 + 7 {
        for x in lf.min.0 - 7..=lf.max.0 + 7 {
            let Some(i) = hi.idx(x, z) else { continue };
            let s = sd(x, z);
            let h0 = hi.v[i];
            if (x - bx).abs() <= 3 && side(x, z) {
                continue; // under the bridge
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
            } else if s > 1.0 && h0 < SEA_LEVEL && noise::unit(k_rub, x, z) < 0.16 * (1.0 - s / 7.0)
            {
                hi.v[i] = SEA_LEVEL - 1 + (noise::hash(k_rub, x, z) % 3) as i32;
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
            if (x - bx).abs() <= 3 && side(x, z) {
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
    // The bridge: straight out from the road to the stack's top, at the road's level.
    let z_from = rz + sign * 2;
    let mut z_to = z_from;
    for step in 0..(lf.max.1 - lf.min.1 + 2 * reach) {
        let z = z_from + sign * step;
        if sd(bx, z) <= -0.5 && hi.get(bx, z).is_some_and(|h| h >= top - 1) {
            break;
        }
        z_to = z;
    }
    let deck_y = road_y.max(top);
    let (za, zb) = (z_from.min(z_to), z_from.max(z_to));
    // The open span (where the ground under the deck falls away) is carried on an arch
    // springing from the rock on both sides: a single round arch, its crown one block under
    // the deck, standing on short piers where the rock at its ends is lower still.
    let low = |z: i32| -> i32 {
        (-2..=2)
            .filter_map(|dx| hi.get(bx + dx, z))
            .min()
            .unwrap_or(deck_y)
    };
    let open: Vec<i32> = (za..=zb).filter(|&z| low(z) < deck_y - 2).collect();
    let (sa, sb) = (
        open.first().copied().unwrap_or(za),
        open.last().copied().unwrap_or(za),
    );
    let len = (sb - sa + 1).max(1) as f32;
    let rise = (len / 2.0).min((deck_y - SEA_LEVEL - 3) as f32).max(1.0);
    let spring = (deck_y - 2) as f32 - rise;
    for z in za..=zb {
        for dx in -2..=2 {
            let x = bx + dx;
            let Some(i) = hi.idx(x, z) else { continue };
            if road.v[i] == 1 && deck.v[i] == NO_WATER {
                continue; // the road itself
            }
            if hi.v[i] >= deck_y {
                continue; // on solid ground already
            }
            deck.v[i] = deck_y;
            if dx.abs() <= 1 {
                road.v[i] = 1;
            }
            if hi.v[i] >= deck_y - 1 {
                continue;
            }
            if !open.is_empty() && (sa..=sb).contains(&z) {
                let t = (z - sa) as f32 / (len - 1.0).max(1.0) * 2.0 - 1.0;
                let under = (spring + rise * (1.0 - t * t).max(0.0).sqrt()).floor() as i32;
                let under = under.min(deck_y - 1);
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

/// A pillar's face `sd` blocks outside its outline, under its rim at `top`: here sheer, there
/// stepping down in ledges, there a steep slope of broken rock; flaring into a talus at the
/// foot.
fn pillar_face(lf: &Landform, top: f32, sd: f32, x: i32, z: i32) -> f32 {
    let (fx, fz) = (x as f32, z as f32);
    let n = noise::fbm(lf.key ^ 13, fx, fz, 6.0, 2) * 0.5 + 0.5;
    let steep = 1.5 + 10.0 * n * n;
    let terrace = noise::fbm(lf.key ^ 17, fx, fz, 9.0, 2).max(0.0);
    let drop = sd * steep;
    // Ledges: the drop sticks at a few heights for a while.
    let step = 3.0 + 3.0 * terrace;
    let k = (drop / step).floor();
    let ledged = k * step + (drop - k * step).min(step * (1.0 - terrace));
    let face = top - ledged;
    let foot = SEA_LEVEL as f32 + 2.5 - 1.6 * sd + 2.5 * n;
    face.max(foot).min(top)
}

/// A landform's outline wobble at a column: a low-frequency offset in blocks.
fn wobble(lf: &Landform, x: i32, z: i32, amp: f32) -> f32 {
    amp * noise::fbm(lf.key, x as f32, z as f32, 14.0, 2)
}

/// Plateaus, peaks and pillars: the top at `lf.top` over the footprint, falling off beyond.
fn raise(
    h: &mut Grid<f32>,
    tops: &mut Grid<f32>,
    lf: &Landform,
    reference: &[f32],
    base: &Grid<f32>,
) {
    let (cx, cz) = lf.centre();
    let around = base
        .idx(cx as i32, cz as i32)
        .map_or(LAND as f32, |i| reference[i])
        .min(lf.top as f32);
    let rise = (lf.top as f32 - around).max(0.0);
    let reach = match lf.form {
        Form::Plateau => (2.4 * rise).clamp(8.0, 40.0),
        Form::Peak => (1.6 * rise + 6.0).clamp(10.0, 70.0),
        _ => 10.0,
    };
    for_near(base, lf, reach.ceil() as i32 + 4, |i, x, z| {
        let sd = if lf.form == Form::Pillar {
            pillar_sd(lf, x, z)
        } else {
            rect_sd(lf, x, z) + wobble(lf, x, z, if lf.wraps_area { 4.0 } else { 2.5 })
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
                let swell = (0.06 * small).min(4.0) * smoothstep(0.0, small / 2.0, -sd);
                let roll = 1.3 * noise::fbm(lf.key ^ 3, fx, fz, 22.0, 2);
                lf.top as f32 + swell + roll * smoothstep(0.0, 6.0, -sd)
            }
            Form::Pillar if sd > -2.0 => {
                let n = noise::fbm(lf.key ^ 5, fx, fz, 4.0, 2).max(0.0);
                lf.top as f32 - 2.5 * n * smoothstep(-0.9, 0.5, sd)
            }
            _ => lf.top as f32,
        };
        if lf.form == Form::Pillar && sd > 0.0 {
            h.v[i] = h.v[i].max(pillar_face(lf, top, sd, x, z));
            return;
        }
        // Never dig a landform's slope into higher ground around it.
        let v = lerp(h.v[i], top, f);
        h.v[i] = if top >= h.v[i] { v.max(h.v[i]) } else { v };
        if sd <= 0.0 {
            tops.v[i] = tops.v[i].max(1.0 - smoothstep(-3.0, 0.0, sd));
        }
    });
}

/// A ridge along its area's side, beyond the lanes.
fn ridge(
    h: &mut Grid<f32>,
    lf: &Landform,
    route: &[(i32, i32)],
    reference: &[f32],
    base: &Grid<f32>,
) {
    let sign = lf.toward.sign() as f32;
    let width = (lf.max.1 - lf.min.1) as f32;
    let len = (lf.max.0 - lf.min.0) as f32;
    let fade = 30.0;
    for z in base.z0..base.z0 + base.d as i32 {
        for x in lf.min.0 - fade as i32..=lf.max.0 + fade as i32 {
            let Some(i) = base.idx(x, z) else { continue };
            let rz = route_z(route, x) as f32;
            let crest =
                rz + sign * (width / 2.0 + 14.0 + 6.0 * noise::fbm(lf.key, x as f32, 0.0, 40.0, 2));
            let top = lf.top as f32 + 4.0 * noise::ridged(lf.key, x as f32, z as f32, 30.0, 3);
            let rise = (top - reference[i]).max(4.0);
            let reach = 0.9 * rise + 10.0;
            let across = (z as f32 - crest).abs();
            let mid = (lf.min.0 + lf.max.0) as f32 / 2.0;
            let along = 1.0 - smoothstep(len / 2.0, len / 2.0 + fade, (x as f32 - mid).abs());
            let f = (1.0 - smoothstep(0.0, reach, across)) * along;
            if f > 0.0 {
                h.v[i] = h.v[i].max(lerp(h.v[i], top, f));
            }
        }
    }
}

/// The route's z at x (clamped to its ends).
pub fn route_z(route: &[(i32, i32)], x: i32) -> i32 {
    match route.first() {
        None => 0,
        Some(&(x0, _)) => route[(x - x0).clamp(0, route.len() as i32 - 1) as usize].1,
    }
}

/// The route's z at x, from the full route (clamped to its ends).
pub fn route_z_full(route: &[(i32, i32, i32)], x: i32) -> i32 {
    match route.first() {
        None => 0,
        Some(&(x0, _, _)) => route[(x - x0).clamp(0, route.len() as i32 - 1) as usize].1,
    }
}

/// How far a column is into the sea (positive) or inland (negative), for a sea landform.
fn sea_distance(lf: &Landform, route: &[(i32, i32)], x: i32, z: i32, first: i32, last: i32) -> f32 {
    let sign = lf.toward.sign() as f32;
    let shore = |x: i32| -> f32 {
        let rz = route_z(route, x) as f32;
        rz + sign * (ROAD_HALF + 10.0 + 5.0 * noise::fbm(lf.key, x as f32, 0.0, 30.0, 2))
    };
    let (a, b) = (lf.min.0, lf.max.0);
    // Coves and points along the coast.
    let far = (z - route_z(route, x)).abs() as f32;
    let wiggle = (12.0 + 0.4 * far.min(60.0)) * noise::fbm(lf.key ^ 1, x as f32, z as f32, 40.0, 3);
    let s = if x < a && a > first {
        // Before the area: the shore curves away into the sea.
        let dx = (a - x) as f32;
        sign * (z as f32 - shore(a)) - dx * dx / 40.0
    } else if x > b && b < last {
        let dx = (x - b) as f32;
        sign * (z as f32 - shore(b)) - dx * dx / 40.0
    } else {
        sign * (z as f32 - shore(x.clamp(a, b)))
    };
    // Coves never reach the road.
    let from_road = (z - route_z(route, x)).abs() as f32;
    s + wiggle * smoothstep(5.0, 12.0, from_road)
}

/// A wetland: ground at its water level with pools below it and hummocks above.
fn wetland(
    h: &mut Grid<f32>,
    plan: &mut Grid<i32>,
    plan_kind: &mut Grid<WaterKind>,
    lf: &Landform,
    base: &Grid<f32>,
    k_pool: u64,
    (strip, band_start): (&Grid<f32>, &Grid<f32>),
) {
    let level = lf.top as f32;
    // Around a whole area the marsh spreads well beyond it, into the land on either side.
    let (spread, wob) = if lf.wraps_area {
        (22.0, 10.0)
    } else {
        (0.0, 4.0)
    };
    for_near(base, lf, 8 + spread as i32 + wob as i32, |i, x, z| {
        let sd = rect_sd(lf, x, z) - spread + wobble(lf, x, z, wob);
        let f = 1.0 - smoothstep(-4.0, 6.0, sd);
        if f <= 0.0 {
            return;
        }
        let n = noise::fbm(k_pool, x as f32, z as f32, 11.0, 3);
        // Toward the edge of the playable land the marsh dries out: the ground rises a little
        // above the water, soft and wooded, and no pool reaches into the treeline (where its
        // water would be a way out, or a cliff to stop one).
        let dry = smoothstep(-9.0, -3.0, strip.v[i] - band_start.v[i]);
        let ground = lerp(level - 0.2 + 2.2 * n, level + 1.3 + 1.2 * n.abs(), dry);
        h.v[i] = lerp(h.v[i], ground, f);
        if sd <= 2.0 && dry < 0.5 {
            plan.v[i] = plan.v[i].max(lf.top);
            plan_kind.v[i] = WaterKind::Marsh;
        }
    });
}

/// A basin beside the road: a bowl whose water sits two blocks below the road.
fn basin(
    h: &mut Grid<f32>,
    plan: &mut Grid<i32>,
    plan_kind: &mut Grid<WaterKind>,
    lf: &Landform,
    route: &[(i32, i32, i32)],
    base: &Grid<f32>,
) {
    let road_x = lf.centre().0;
    let road = route
        .first()
        .map(|&(x0, _, _)| {
            let k = (road_x as i32 - x0).clamp(0, route.len() as i32 - 1) as usize;
            route[k].2 / 2
        })
        .unwrap_or(LAND);
    let level = road - 2;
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
        } else {
            let f = 1.0 - smoothstep(0.0, 8.0, sd);
            h.v[i] = lerp(h.v[i], level as f32 + 1.0, f);
        }
    });
}

/// Shallows round the road (tidal flats): along the landform's stretch of road, the land on
/// both sides sinks to `depth` under the sea's surface, with sandbars breaking it here and
/// there, and the sea is planned over it; the road (laid later, a block above the water)
/// runs across on its own embankment, its shoulders falling away into the water. The flats
/// round off past the stretch's ends and fade out into the land away from the road.
#[allow(clippy::too_many_arguments)]
fn flats(
    h: &mut Grid<f32>,
    plan: &mut Grid<i32>,
    plan_kind: &mut Grid<WaterKind>,
    tops: &mut Grid<f32>,
    lf: &Landform,
    dr: &Grid<f32>,
    base: &Grid<f32>,
) {
    for_near(base, lf, FLATS_REACH as i32 + 8, |i, x, z| {
        let out = flats_out(lf, dr, i, x, z);
        if out > 8.0 {
            return;
        }
        let f = 1.0 - smoothstep(0.0, 8.0, out);
        h.v[i] = lerp(h.v[i], flats_bed(lf, x, z), f);
        tops.v[i] = tops.v[i].max(f);
        if out <= 0.0 && dr.v[i] > ROAD_HALF + 2.0 {
            plan.v[i] = plan.v[i].max(SEA_LEVEL);
            plan_kind.v[i] = WaterKind::Sea;
        }
    });
}

/// How far the flats reach from the road.
const FLATS_REACH: f32 = 16.0;

/// How far a column is outside a shallows' flats (negative inside): out from the road, and
/// past the stretch's ends, where they round off; the outline wobbles.
fn flats_out(lf: &Landform, dr: &Grid<f32>, i: usize, x: i32, z: i32) -> f32 {
    let past = ((lf.min.0 - x).max(x - lf.max.0)).max(0) as f32;
    let wob = wobble(lf, x, z, 4.0);
    let across = dr.v[i] - (FLATS_REACH + wob - 0.6 * past);
    let along = past - 6.0 - wob;
    across.max(along)
}

/// The bed of the flats at a column: `depth` under the sea's surface, with sandbars (a few
/// breaking the surface).
fn flats_bed(lf: &Landform, x: i32, z: i32) -> f32 {
    let floor = (SEA_LEVEL - lf.depth.max(1)) as f32;
    let bar = 2.6 * (noise::fbm(lf.key, x as f32, z as f32, 9.0, 2) - 0.2);
    floor + bar.max(-0.5)
}

/// A river's course: its centre x for each z from `za` to `zb`, crossing the road at `rz`.
pub struct Course {
    za: i32,
    zb: i32,
    centre: Vec<i32>,
    rz: i32,
}

impl Course {
    fn at(&self, z: i32) -> i32 {
        self.centre[(z - self.za).clamp(0, self.zb - self.za) as usize]
    }
}

/// How far past the band's start a river runs on into the scenery (a gorge in the mountains,
/// a stream into the woods).
const RIVER_RUN: f32 = 64.0;

/// A river's course: straight across the road (so its bridge is square), meandering more
/// and more away from it, from far in the scenery on one side to the other.
fn river_course(
    lf: &Landform,
    route: &[(i32, i32, i32)],
    strip: &Grid<f32>,
    band_start: &Grid<f32>,
    base: &Grid<f32>,
) -> Option<Course> {
    let cx = lf.centre().0.round() as i32;
    let rz = route_z_full(route, cx);
    let centre = |z: i32| -> i32 {
        let away = (z - rz).abs() as f32;
        let amp = 24.0 * smoothstep(6.0, 50.0, away);
        cx + (amp * noise::fbm(lf.key, 0.0, z as f32, 34.0, 3)).round() as i32
    };
    let inside = |z: i32| -> bool {
        base.idx(centre(z), z)
            .is_some_and(|i| strip.v[i] < band_start.v[i] + RIVER_RUN)
    };
    let (mut za, mut zb) = (rz, rz);
    for _ in 0..base.d {
        if !inside(za - 1) {
            break;
        }
        za -= 1;
    }
    for _ in 0..base.d {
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
    for k in 1..c.len() {
        c[k] = c[k].clamp(c[k - 1] - 1, c[k - 1] + 1);
    }
    Some(Course {
        za,
        zb,
        centre: c,
        rz,
    })
}

/// The river's valley: the land along its course comes down toward a floor that only falls
/// downstream, with gentle sides, so the river reads as cut into the land rather than laid on
/// it. Run before the road's second profile, so the road dips to the bridge.
fn river_valley(h: &mut Grid<f32>, lf: &Landform, course: &Course) {
    let half_w = lf.width / 2;
    let n = (course.zb - course.za + 1) as usize;
    let along: Vec<f32> = (course.za..=course.zb)
        .map(|z| h.sample(course.at(z) as f32, z as f32))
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
        for x in c - reach..=c + reach {
            let Some(i) = h.idx(x, z) else { continue };
            let off = (x - c).abs() as f32 - half_w as f32 - 1.0;
            let n = noise::fbm(lf.key ^ 21, x as f32, z as f32, 24.0, 2);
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
    near_sea: bool,
) {
    let cx = lf.centre().0.round() as i32;
    let road_surf = match route.first() {
        Some(&(x0, _, _)) => route[(cx - x0).clamp(0, route.len() as i32 - 1) as usize].2 / 2,
        None => return,
    };
    let (za, zb, rz) = (course.za, course.zb, course.rz);
    let half_w = lf.width / 2;
    // Bank height along it, then the water level: never rising downstream, a block below the
    // banks, and low enough to pass under the road.
    let bank: Vec<f32> = (za..=zb)
        .map(|z| {
            let c = course.at(z);
            (c - half_w - 1..=c + half_w + 1)
                .filter_map(|x| h.idx(x, z).map(|i| h.v[i]))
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
        if (j as i32 - cross as i32).abs() <= half_w + 4 {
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
        for x in c - half_w - BANK..=c + half_w + BANK {
            let Some(i) = h.idx(x, z) else { continue };
            let off = (x - c).abs();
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

/// Lays the road exactly: its columns at the profile's level (with a slab on half steps), a
/// deck over river columns, and shoulders easing into the land beside it.
#[allow(clippy::too_many_arguments)]
fn lay_road(
    h: &mut Grid<f32>,
    road: &mut Grid<u8>,
    slab: &mut Grid<bool>,
    deck: &mut Grid<i32>,
    channel: &Grid<i32>,
    dr: &Grid<f32>,
    near: &Grid<i32>,
    route: &[(i32, i32, i32)],
    under: &[bool],
) {
    for i in 0..h.v.len() {
        let k = near.v[i];
        let dist = dr.v[i];
        // Inside a mountain the road runs in its tunnel (`cave`), not on the land.
        if k < 0 || dist > ROAD_HALF + 1.0 + SHOULDER || under[k as usize] {
            continue;
        }
        let half = route[k as usize].2;
        let surf = (half / 2) as f32;
        if dist <= ROAD_HALF + 0.5 {
            road.v[i] = 1;
            slab.v[i] = half % 2 != 0;
        } else if road.v[i] == 0 {
            road.v[i] = 2;
        }
        if channel.v[i] != NO_WATER {
            // A bridge: the river keeps its bed (beside the road too, so the water runs on
            // under the deck); the deck is the road's surface.
            if dist <= ROAD_HALF + 1.5 {
                deck.v[i] = half / 2;
                slab.v[i] = false;
            }
            continue;
        }
        if dist <= ROAD_HALF + 1.0 {
            h.v[i] = surf;
        } else {
            let t = smoothstep(ROAD_HALF + 1.0, ROAD_HALF + 1.0 + SHOULDER, dist);
            h.v[i] = lerp(surf, h.v[i], t);
        }
    }
}

/// Gives each site a ground level and blends the land to it softly: the level that disturbs
/// least (the median of the ground under it), never under water; a rounded, noisy outline a
/// little beyond the footprint; a smooth falloff, longer where the level differs more.
#[allow(clippy::too_many_arguments)]
pub(super) fn level_sites(
    h: &mut Grid<f32>,
    hi: &Grid<i32>,
    plan: &Grid<i32>,
    road: &Grid<u8>,
    channel: &Grid<i32>,
    occupied: &mut Grid<bool>,
    sites: &[SiteIn],
    seed: u64,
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
                        on_road.push(hi.v[i]);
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
            Some(&r) if s.contact != Contact::Building => r,
            _ => under[under.len() / 2],
        };
        // A building stands at the upper quartile (its plinth steps down the rest of the
        // slope); everything else at the median.
        let pick = if s.contact == Contact::Building
            || (s.contact == Contact::Footed && on_road.is_empty())
        {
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
        let meets = matches!(s.contact, Contact::Building | Contact::Footed);
        if (s.single && floor == median) || (meets && wet == NO_WATER) {
            continue;
        }
        // Paving is eased toward its level, never flattened: it follows the ground gently.
        let strength = if s.contact == Contact::Paved {
            0.55
        } else {
            1.0
        };
        let key = noise::sub(seed, &s.path.to_string());
        let spread = (top - lo).max((floor - lo).abs()) as f32;
        let fall = (1.5 * spread).clamp(3.0, 10.0);
        let (fx0, fz0, fx1, fz1) = (
            s.min.0 as f32,
            s.min.1 as f32,
            s.max.0 as f32,
            s.max.1 as f32,
        );
        let reach = (fall + 4.0) as i32;
        for z in s.min.1 - reach..=s.max.1 + reach {
            for x in s.min.0 - reach..=s.max.0 + reach {
                let Some(i) = h.idx(x, z) else { continue };
                if road.v[i] == 1 || channel.v[i] != NO_WATER {
                    continue;
                }
                let (px, pz) = (x as f32, z as f32);
                let dx = (fx0 - px).max(px - fx1).max(0.0);
                let dz = (fz0 - pz).max(pz - fz1).max(0.0);
                let r = (dx * dx + dz * dz).sqrt();
                // Exactly level just around the footprint (a rounded, noisy outline half a
                // block to two blocks out); beyond, the pull eases off quickly and never
                // fully flattens.
                let core = 0.5 + 0.75 * (noise::fbm(key, px, pz, 6.0, 2) + 1.0);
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
