//! The light settle: a late element stands on the ground (or a deck) as it is. Nothing is
//! levelled or dug for it, so a wide one stands at the highest ground under its feet, with
//! supports down to the lower ground, or through water to its bed. A building keeps its own
//! way of meeting a slope: its floor at the median of the ground under its walls, its plinth
//! filled down below that (`layout::building::settle`).

use std::collections::{BTreeMap, BTreeSet};

use crate::build::{Builds, Support};
use crate::expand::{Path, Value};
use crate::layout::ground::Ground;
use crate::layout::{Placed, Thing};
use crate::terrain;
use crate::version::families;
use crate::version::registries::RegistryKind;
use crate::world::{BlockPos, BlockState};

/// Moves a measured late element (at stand level 0) onto `ground`: each rigid piece of it by
/// itself, as the terrain settles sites ([`terrain::Terrain::settle`]). `builds` (the
/// element's own) gets the supports it needs. `up` is a level above the ground that things stand at on
/// a column: beside a road's deck.
pub fn settle(
    p: &mut Placed<'_>,
    builds: &mut Builds,
    ground: &dyn Ground,
    up: &dyn Fn(i32, i32) -> Option<i32>,
) {
    let paved = terrain::paved(builds);
    let mut levels: Vec<(Path, Option<Path>, i32)> = Vec::new();
    pieces(p, &paved, &mut |u| {
        levels.push((
            u.path.clone(),
            u.at_owner.clone(),
            level(u, builds, ground, up),
        ));
    });
    // Something at a mark of a build moves with it, unless that is only paving.
    let by_path: BTreeMap<Path, i32> = levels
        .iter()
        .map(|(path, owner, own)| {
            let with = owner.as_ref().filter(|o| !paved.contains(o)).and_then(|o| {
                levels
                    .iter()
                    .filter(|(q, _, _)| o.0.starts_with(&q.0))
                    .max_by_key(|(q, _, _)| q.0.len())
            });
            (path.clone(), with.map_or(*own, |w| w.2))
        })
        .collect();
    pieces_mut(p, &paved, &mut |u| {
        let dy = by_path.get(&u.path).copied().unwrap_or(0);
        terrain::shift(u, dy);
    });
    let mut supports: BTreeMap<Path, Vec<Support>> = BTreeMap::new();
    pieces(p, &paved, &mut |u| {
        for q in all_nodes(u) {
            let s = supports_of(q, builds, ground);
            if !s.is_empty() {
                supports.insert(q.path.clone(), s);
            }
        }
    });
    builds.supports.extend(supports);
    crate::layout::settle_buildings(p, ground, false);
    terrain::fit_containers(p);
}

/// The outside doors on the ground floor of the buildings in `p` (settled) that open into the
/// ground: nothing is dug for a late building, so a door on its uphill side may be buried.
pub fn buried_doors(p: &Placed<'_>, ground: &dyn Ground) -> usize {
    let mut n = 0;
    for q in all_nodes(p) {
        let Thing::Shell(plan) = &q.thing else {
            continue;
        };
        let frame = crate::world::Frame::new(q.min, q.turn, plan.size);
        for b in plan.bodies() {
            let doors = b.floors.get(b.cellars).map_or(&[][..], |f| &f.doors);
            for d in doors.iter().filter(|d| d.exterior) {
                let (dx, dz) = d.dir.step();
                let (x, z) = frame.column(d.x + dx, d.z + dz);
                n += usize::from(ground.stand_y(x, z) > q.min.y + 1);
            }
        }
    }
    n
}

/// The rigid pieces of `p`, the hidden cases of reactive `{% if %}`s that split included
/// ([`terrain::units`] and [`terrain::hidden_units`]).
fn pieces<'a, 't>(p: &'a Placed<'t>, paved: &BTreeSet<Path>, f: &mut impl FnMut(&'a Placed<'t>)) {
    if !p.thing.is_leaf() && terrain::splits(p, paved) {
        for c in p.children.iter().chain(p.cases.iter().flatten()) {
            pieces(c, paved, f);
        }
    } else if terrain::rigid(p) {
        f(p);
    }
}

fn pieces_mut(p: &mut Placed<'_>, paved: &BTreeSet<Path>, f: &mut impl FnMut(&mut Placed<'_>)) {
    if !p.thing.is_leaf() && terrain::splits(p, paved) {
        for c in p.children.iter_mut().chain(p.cases.iter_mut().flatten()) {
            pieces_mut(c, paved, f);
        }
    } else if terrain::rigid(p) {
        f(p);
    }
}

/// `p` and everything below it, every case included.
pub fn all_nodes<'a, 't>(p: &'a Placed<'t>) -> Vec<&'a Placed<'t>> {
    let mut out = vec![p];
    let mut i = 0;
    while i < out.len() {
        let q = out[i];
        out.extend(q.children.iter().chain(q.cases.iter().flatten()));
        i += 1;
    }
    out
}

/// Where a rigid piece stands: the highest ground under what it stands on (its whole footprint
/// when that isn't known), so that nothing of it is buried.
fn level(
    u: &Placed<'_>,
    builds: &Builds,
    ground: &dyn Ground,
    up: &dyn Fn(i32, i32) -> Option<i32>,
) -> i32 {
    let feet = terrain::stand_columns(u, builds).filter(|c| !c.is_empty());
    let cols = feet.unwrap_or_else(|| {
        let m = u.max();
        (u.min.z..=m.z)
            .flat_map(|z| (u.min.x..=m.x).map(move |x| (x, z)))
            .collect()
    });
    cols.iter()
        .map(|&(x, z)| up(x, z).unwrap_or_else(|| ground.stand_y(x, z)))
        .max()
        .unwrap_or_else(|| ground.stand_y(u.min.x, u.min.z))
}

/// The columns under `q` (settled) where a block at its foot hangs over lower ground or stands
/// in water, filled with that block if it can carry one (a post, a wall, a log, a full block),
/// else with a post. A `box.footing` fills its column itself.
fn supports_of(q: &Placed<'_>, builds: &Builds, ground: &dyn Ground) -> Vec<Support> {
    let mut feet: Vec<(BlockPos, BlockState)> = Vec::new();
    match (&q.thing, &q.inst.kind) {
        (Thing::Block, crate::expand::Kind::Vanilla { id, .. }) => {
            if let Ok(s) = BlockState::parse(id) {
                feet.push((q.min, crate::version::block_states::rotate(&s, q.turn)));
            }
        }
        (Thing::Built, _) => {
            let (Some(bx), Some(frame)) = (
                builds.boxes.get(&q.path),
                builds.frame(&q.path, q.min, q.turn),
            ) else {
                return Vec::new();
            };
            for (&(x, y, z), b) in &bx.blocks {
                if y != 0
                    || bx.footings.contains_key(&(x, z))
                    || bx.blocks.contains_key(&(x, -1, z))
                    || families::base(&b.block) == "air"
                {
                    continue;
                }
                if let Ok(s) = BlockState::parse(&b.block) {
                    feet.push((frame.world((x, 0, z)), frame.state(&s)));
                }
            }
        }
        _ => {}
    }
    let post = match q.inst.prop("palette.post").map(|p| &p.value) {
        Some(Value::Id {
            kind: RegistryKind::Block,
            id,
        }) => BlockState::parse(id).ok(),
        _ => None,
    };
    feet.into_iter()
        .filter_map(|(top, foot)| {
            let (x, z) = (top.x, top.z);
            let stand = ground.stand_y(x, z);
            let deck = ground.deck(x, z);
            let floor = if deck {
                stand - 1
            } else {
                ground.surface_y(x, z)
            };
            let wet = !deck && ground.water_y(x, z).is_some();
            if floor + 1 >= top.y || !(wet || stand < top.y) {
                return None;
            }
            let id = foot.id();
            let carries = id.ends_with("_fence")
                || id.ends_with("_wall")
                || families::is_log(id)
                || families::is_full_cube(id);
            let block = if carries { foot } else { post.clone()? };
            Some(Support {
                bottom: floor + 1,
                top,
                block,
            })
        })
        .collect()
}
