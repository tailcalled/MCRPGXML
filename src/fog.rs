//! Fog and darkness of an area (docs/SCRIPT.md, "Fog"; docs/proposals/fog.md): `<area fog={...}
//! dark={...}>`, each 0 (clear) to 1 (heaviest), a constant or a value that follows the state.
//!
//! The game draws fog where the biome says so, so each value is rounded to one of a few
//! **steps** ([`STEPS`], [`step`]), and every (base biome, fog step, dark step) the map can reach
//! is a biome of the map's datapack (`version::biomes`: the base's settings, its fog and sky
//! set). After realize, [`paint`] finds the cells each area owns, writes the initial step's
//! biomes into the world and plans the runtime's repaint: per chunk, the boxes to `fillbiome`
//! and the base biomes found there ([`Piece`]). The runtime half is `script::fog`.
//!
//! - **Which cells**: an area owns the 4x4 biome columns its box overlaps; an area inside it owns
//!   its own (the innermost wins; of two that touch, the later one in the tree). Vertically, per
//!   chunk, from [`BELOW`] blocks under the lowest ground to [`ABOVE`] over the highest place
//!   anything stands, which covers where players walk and climb (the client averages the biomes
//!   within about 8 blocks of the camera, up and down too).
//! - **Without `fog` or `dark` anywhere** (or only at step 0) nothing is planned: no biomes, no
//!   tags, no change to the world.

use std::collections::{BTreeMap, BTreeSet};

use crate::expand::{Instance, Kind, Path, Value};
use crate::layout::ground::Ground;
use crate::layout::{Layout, Thing};
use crate::reactive::Initial;
use crate::syntax::diag::Diagnostic;
use crate::syntax::source::Span;
use crate::version::commands::FILLBIOME_LIMIT;
use crate::world::{BlockPos, World};

/// How many steps above clear a `fog` or `dark` value is rounded to. Eight: the experiment's
/// light fog to its heavy one in steps of about a fifth less distance each, which the client's
/// blending (about 20 blocks) makes hard to tell apart one from the next as it rolls in, while
/// the biomes a map needs stay few (one per base biome and pair of steps that can happen: at most
/// 80, for an area whose fog and dark both compute with a runtime number).
pub const STEPS: u8 = 8;

/// Blocks of fog below an area's lowest ground.
pub const BELOW: i32 = 8;
/// Blocks of fog above the highest place anything stands in an area.
pub const ABOVE: i32 = 32;

/// The step of a value in hundredths (a `real`): clamped to 0..1, then rounded to the nearest
/// of `0, 1/STEPS, ... 1` (halves up). The runtime computes the same ([`step_range`]).
pub fn step(hundredths: i32) -> u8 {
    let s = hundredths.clamp(0, 100);
    ((s * i32::from(STEPS) + 50) / 100) as u8
}

/// The values (hundredths) that round to step `k`: `(lowest, highest)`, open at the ends (`None`
/// below step 0's highest and above the last step's lowest), for `execute if score ... matches`.
pub fn step_range(k: u8) -> (Option<i32>, Option<i32>) {
    let hs: Vec<i32> = (0..=100).filter(|&h| step(h) == k).collect();
    let lo = (k > 0).then(|| hs.first().copied()).flatten();
    let hi = (k < STEPS).then(|| hs.last().copied()).flatten();
    (lo, hi)
}

/// One of an area's two values.
#[derive(Clone, Debug)]
pub enum Level {
    /// Known when the map is compiled: its step.
    Fixed(u8),
    /// Follows the state: the value, where it is written, its step in the initial world, and
    /// every step it can be at ([`reachable_steps`]).
    Follows {
        value: Value,
        span: Span,
        initial: u8,
        steps: Vec<u8>,
    },
}

impl Level {
    pub fn initial(&self) -> u8 {
        match self {
            Level::Fixed(k) => *k,
            Level::Follows { initial, .. } => *initial,
        }
    }

    /// Every step it can be at.
    fn reachable(&self) -> Vec<u8> {
        match self {
            Level::Fixed(k) => vec![*k],
            Level::Follows { steps, .. } => steps.clone(),
        }
    }
}

/// An area with fog or darkness.
#[derive(Clone, Debug)]
pub struct FogArea {
    pub path: Path,
    pub span: Span,
    pub fog: Level,
    pub dark: Level,
    /// Its box (x and z count).
    pub min: BlockPos,
    pub max: BlockPos,
    /// Every (fog, dark) pair of steps it can show ([`pairs`]).
    pairs: Vec<(u8, u8)>,
}

impl FogArea {
    pub fn initial(&self) -> (u8, u8) {
        (self.fog.initial(), self.dark.initial())
    }

    /// Whether either value follows the state.
    pub fn reactive(&self) -> bool {
        matches!(self.fog, Level::Follows { .. }) || matches!(self.dark, Level::Follows { .. })
    }

    /// Every (fog, dark) pair of steps it can show.
    fn reachable(&self) -> &[(u8, u8)] {
        &self.pairs
    }
}

/// Every (fog, dark) pair of steps an area can show: where both values only choose between values
/// known when compiled, the pairs their combinations give together (`fog` and `dark` reading the
/// same `cleansed` make two pairs, not four); else every pair of each one's steps.
fn pairs(fog: &Level, dark: &Level, initial: &Initial) -> Vec<(u8, u8)> {
    let mut d = crate::reactive::Decisions::default();
    let mut decided = true;
    for l in [fog, dark] {
        if let Level::Follows { value, .. } = l {
            decided &= d.value(value, initial).is_ok();
        }
    }
    let at = |l: &Level, init: &Initial| match l {
        Level::Fixed(k) => Some(*k),
        Level::Follows { value, .. } => hundredths(&init.value(value)).map(step),
    };
    if decided && d.numbers.is_empty() && d.combos() <= crate::reactive::MAX_COMBOS {
        let mut out = BTreeSet::new();
        for combo in 0..d.combos() {
            let forced = initial.forced(&d, combo);
            match (at(fog, &forced), at(dark, &forced)) {
                (Some(f), Some(k)) => {
                    out.insert((f, k));
                }
                _ => {
                    out.clear();
                    break;
                }
            }
        }
        if !out.is_empty() {
            return out.into_iter().collect();
        }
    }
    let mut out = Vec::new();
    for f in fog.reachable() {
        for k in dark.reachable() {
            out.push((f, k));
        }
    }
    out
}

/// The areas of the initial world with fog or darkness (a value that follows the state, or a
/// constant above step 0), in tree order; errors for constants outside 0..1.
pub fn areas(layout: &Layout<'_>, initial: &Initial) -> (Vec<FogArea>, Vec<Diagnostic>) {
    let mut out = Vec::new();
    let mut diags = Vec::new();
    for p in layout.root.walk() {
        if p.thing != Thing::Area || p.inst.kind != Kind::Native("area".into()) {
            continue;
        }
        let fog = level(p.inst, "fog", initial, &mut diags);
        let dark = level(p.inst, "dark", initial, &mut diags);
        if matches!((&fog, &dark), (Level::Fixed(0), Level::Fixed(0))) {
            continue;
        }
        let pairs = pairs(&fog, &dark, initial);
        out.push(FogArea {
            path: p.path.clone(),
            span: p.inst.span,
            fog,
            dark,
            min: p.min,
            max: p.max(),
            pairs,
        });
    }
    (out, diags)
}

/// The steps a value that follows the state can be at: where it only chooses between values known
/// when compiled (`if cleansed { 0.0 } else { 0.75 }`, at most [`crate::reactive::MAX_COMBOS`]
/// combinations of choices), the steps of those values; else (it computes with a runtime number,
/// `murk / 8.0`) every step. Only these get biomes.
fn reachable_steps(v: &Value, initial: &Initial) -> Vec<u8> {
    let mut d = crate::reactive::Decisions::default();
    let all = || (0..=STEPS).collect();
    if d.value(v, initial).is_err()
        || !d.numbers.is_empty()
        || d.combos() > crate::reactive::MAX_COMBOS
    {
        return all();
    }
    let mut steps = BTreeSet::new();
    for combo in 0..d.combos() {
        match hundredths(&initial.forced(&d, combo).value(v)) {
            Some(h) => {
                steps.insert(step(h));
            }
            None => return all(),
        }
    }
    steps.into_iter().collect()
}

/// A value in hundredths, if it is a number.
fn hundredths(v: &Value) -> Option<i32> {
    match v {
        Value::Real(r) => Some(r.0),
        Value::Int(n) => Some(n.wrapping_mul(100)),
        _ => None,
    }
}

fn level(inst: &Instance, name: &str, initial: &Initial, diags: &mut Vec<Diagnostic>) -> Level {
    let Some(a) = inst.attr(name) else {
        return Level::Fixed(0);
    };
    let span = a.span.unwrap_or(inst.span);
    match &a.value {
        Value::Runtime(_) => Level::Follows {
            value: a.value.clone(),
            span,
            initial: hundredths(&initial.value(&a.value)).map_or(0, step),
            steps: reachable_steps(&a.value, initial),
        },
        v => {
            let h = hundredths(v).unwrap_or(0);
            if !(0..=100).contains(&h) {
                diags.push(
                    Diagnostic::error(
                        span,
                        format!(
                            "`<area>`'s `{name}` is {}; it goes from 0.0 (clear) to 1.0 (the heaviest)",
                            Value::Real(crate::expand::value::Fixed(h))
                        ),
                    )
                    .note("a value that follows the state is kept within 0..1 as it changes; a constant must be within it"),
                );
            }
            Level::Fixed(step(h))
        }
    }
}

/// The biome of `base` (`minecraft:swamp`) at steps `(fog, dark)`: the base itself at (0, 0), else
/// the map's `<ns>:fog/<base>/f<fog>_d<dark>`.
pub fn variant(ns: &str, base: &str, (f, d): (u8, u8)) -> String {
    if (f, d) == (0, 0) {
        return base.to_string();
    }
    format!("{ns}:fog/{}/f{f}_d{d}", short(base))
}

/// The tag of every biome a cell of `base` can be: `#<ns>:fog/<base>`.
pub fn family_tag(ns: &str, base: &str) -> String {
    format!("#{ns}:fog/{}", short(base))
}

fn short(base: &str) -> &str {
    base.strip_prefix("minecraft:").unwrap_or(base)
}

/// The part of an area in one chunk: what the runtime repaints at once.
#[derive(Clone, Debug, PartialEq)]
pub struct Piece {
    /// The chunk (x, z), and a block in it for `if loaded`.
    pub chunk: (i32, i32),
    pub at: BlockPos,
    /// Boxes (corners inclusive) covering the area's cells in this chunk, each within
    /// [`FILLBIOME_LIMIT`].
    pub boxes: Vec<(BlockPos, BlockPos)>,
    /// The base biomes found in them, sorted.
    pub bases: Vec<String>,
}

/// An area's fog, planned.
#[derive(Clone, Debug)]
pub struct Planned {
    pub path: Path,
    pub initial: (u8, u8),
    pub reactive: bool,
    /// West to east, then north to south.
    pub pieces: Vec<Piece>,
    /// A block in one of its cells (the middle one, if it owns it) and that cell's base biome:
    /// what the smoke test checks.
    pub sample: Option<(BlockPos, String)>,
}

/// Every area's fog, and the biomes the map needs.
#[derive(Clone, Debug, Default)]
pub struct Plan {
    pub areas: Vec<Planned>,
    /// Per base biome, every pair of steps above (0, 0) a cell of it can show.
    pub variants: BTreeMap<String, BTreeSet<(u8, u8)>>,
}

impl Plan {
    /// Whether the map defines biomes (registry content).
    pub fn defines_biomes(&self) -> bool {
        self.variants.values().any(|v| !v.is_empty())
    }

    /// The biome files (id, JSON) and tags (id, values) of the map's datapack, sorted.
    #[allow(clippy::type_complexity)]
    pub fn biomes(&self, ns: &str) -> (Vec<(String, String)>, Vec<(String, Vec<String>)>) {
        let mut files = Vec::new();
        let mut tags = Vec::new();
        for (base, steps) in &self.variants {
            if steps.is_empty() {
                continue;
            }
            let mut values = vec![base.clone()];
            for &(f, d) in steps {
                let id = variant(ns, base, (f, d));
                if let Some(json) = crate::version::biomes::fog_biome(base, f, d) {
                    files.push((id.clone(), json));
                }
                values.push(id);
            }
            tags.push((family_tag(ns, base)[1..].to_string(), values));
        }
        (files, tags)
    }
}

/// A 4x4 biome column.
type Cell = (i32, i32);

/// Paints every fog area's initial steps into `world` (its biomes as the ground painted them are
/// the bases) and plans the runtime's repaint. Errors for a base biome rmlc doesn't know.
pub fn paint(
    world: &mut World,
    ground: &dyn Ground,
    areas: &[FogArea],
    ns: &str,
) -> (Plan, Vec<Diagnostic>) {
    let mut plan = Plan::default();
    let mut diags = Vec::new();
    // Who owns each cell: the last area in tree order whose box overlaps it (an inner area comes
    // after the one around it).
    let mut owner: BTreeMap<Cell, usize> = BTreeMap::new();
    for (i, a) in areas.iter().enumerate() {
        for cx in a.min.x.div_euclid(4)..=a.max.x.div_euclid(4) {
            for cz in a.min.z.div_euclid(4)..=a.max.z.div_euclid(4) {
                owner.insert((cx, cz), i);
            }
        }
    }
    let (min_y, max_y) = (world.min_y(), world.max_y() - 1);
    // Base biomes whose settings rmlc has.
    let mut known: BTreeSet<String> = BTreeSet::new();
    for (i, a) in areas.iter().enumerate() {
        // Its cells, by chunk (BTreeMap: west to east, then north to south).
        let mut chunks: BTreeMap<(i32, i32), BTreeSet<Cell>> = BTreeMap::new();
        for (&c, &o) in &owner {
            if o == i {
                chunks
                    .entry((c.0.div_euclid(4), c.1.div_euclid(4)))
                    .or_default()
                    .insert(c);
            }
        }
        let reach = a.reachable();
        let initial = a.initial();
        // (Read before this area's cells are painted.)
        let sample = sample(a, &owner, i, ground)
            .map(|p| (p, world.biome_name(world.get_biome(p)).to_string()));
        let mut pieces = Vec::new();
        for (&chunk, cells) in &chunks {
            // Its height: from below the lowest ground to above the highest stand.
            let mut lo = a.min.y - BELOW;
            let mut hi = a.min.y + ABOVE;
            for &(cx, cz) in cells {
                let (x, z) = (cx * 4 + 2, cz * 4 + 2);
                lo = lo.min(ground.surface_y(x, z) - BELOW);
                hi = hi.max(ground.stand_y(x, z) + ABOVE);
            }
            let lo = (lo.div_euclid(4) * 4).max(min_y);
            let hi = (hi.div_euclid(4) * 4 + 3).min(max_y);
            if lo > hi {
                continue;
            }
            // The bases, and the initial steps painted.
            let mut bases = BTreeSet::new();
            for &(cx, cz) in cells {
                for cy in lo.div_euclid(4)..=hi.div_euclid(4) {
                    let at = BlockPos::new(cx * 4, cy * 4, cz * 4);
                    let base = world.biome_name(world.get_biome(at)).to_string();
                    if !known.contains(&base) {
                        if crate::version::biomes::fog_biome(&base, 1, 1).is_none() {
                            diags.push(
                                Diagnostic::error(
                                    a.span,
                                    format!("can't make a fog biome from the biome `{base}` here: only vanilla biomes have their settings in rmlc"),
                                )
                                .note(format!("at {}", a.path)),
                            );
                            return (Plan::default(), diags);
                        }
                        known.insert(base.clone());
                    }
                    if initial != (0, 0) {
                        let id = world.biome(&variant(ns, &base, initial));
                        if let Err(e) = world.set_biome(at, id) {
                            diags.push(Diagnostic::error(
                                a.span,
                                format!("can't write this area's fog to the world: {e}"),
                            ));
                        }
                    }
                    bases.insert(base);
                }
            }
            for b in &bases {
                plan.variants
                    .entry(b.clone())
                    .or_default()
                    .extend(reach.iter().copied().filter(|&s| s != (0, 0)));
            }
            pieces.push(Piece {
                chunk,
                at: BlockPos::new(chunk.0 * 16, lo, chunk.1 * 16),
                boxes: boxes(cells, lo, hi),
                bases: bases.into_iter().collect(),
            });
        }
        plan.areas.push(Planned {
            path: a.path.clone(),
            initial,
            reactive: a.reactive(),
            pieces,
            sample,
        });
    }
    (plan, diags)
}

/// A block of a cell `area` owns at its ground: the middle of its box if it owns that cell, else
/// its first cell.
fn sample(
    a: &FogArea,
    owner: &BTreeMap<Cell, usize>,
    i: usize,
    ground: &dyn Ground,
) -> Option<BlockPos> {
    let mid = (
        (a.min.x + a.max.x).div_euclid(2),
        (a.min.z + a.max.z).div_euclid(2),
    );
    let cell = (mid.0.div_euclid(4), mid.1.div_euclid(4));
    let (x, z) = if owner.get(&cell) == Some(&i) {
        mid
    } else {
        let (&(cx, cz), _) = owner.iter().find(|(_, o)| **o == i)?;
        (cx * 4 + 2, cz * 4 + 2)
    };
    Some(BlockPos::new(x, ground.stand_y(x, z), z))
}

/// Boxes covering `cells` (all in one chunk) from `lo` to `hi`: rectangles of cells, each cut
/// into slabs within [`FILLBIOME_LIMIT`] blocks.
fn boxes(cells: &BTreeSet<Cell>, lo: i32, hi: i32) -> Vec<(BlockPos, BlockPos)> {
    let mut left: BTreeSet<Cell> = cells.clone();
    let mut out = Vec::new();
    // In order of z, then x: the first cell left starts a rectangle, as wide as the run of cells
    // from it and as deep as rows below it have that whole run.
    let order = |c: &Cell| (c.1, c.0);
    while let Some(&start) = left.iter().min_by_key(|c| order(c)) {
        let mut w = 1;
        while left.contains(&(start.0 + w, start.1)) {
            w += 1;
        }
        let mut d = 1;
        while (0..w).all(|k| left.contains(&(start.0 + k, start.1 + d))) {
            d += 1;
        }
        for dz in 0..d {
            for k in 0..w {
                left.remove(&(start.0 + k, start.1 + dz));
            }
        }
        let area = i64::from(w * 4) * i64::from(d * 4);
        let slab = ((FILLBIOME_LIMIT / area) as i32 / 4 * 4).max(4);
        let mut y = lo;
        while y <= hi {
            let top = (y + slab - 1).min(hi);
            out.push((
                BlockPos::new(start.0 * 4, y, start.1 * 4),
                BlockPos::new((start.0 + w) * 4 - 1, top, (start.1 + d) * 4 - 1),
            ));
            y = top + 1;
        }
    }
    out
}

/// The note `rmlc build` prints for a map that defines biomes.
pub const NOTE: &str = "this map defines biomes (for fog), so singleplayer shows an experimental-settings warning when opening it";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn values_round_to_eight_steps() {
        let got: Vec<u8> = [-50, 0, 6, 7, 12, 13, 50, 56, 81, 93, 94, 100, 250]
            .iter()
            .map(|&h| step(h))
            .collect();
        assert_eq!(got, [0, 0, 0, 1, 1, 1, 4, 4, 6, 7, 8, 8, 8]);
        // The ranges the runtime matches give the same steps.
        assert_eq!(step_range(0), (None, Some(6)));
        assert_eq!(step_range(1), (Some(7), Some(18)));
        assert_eq!(step_range(4), (Some(44), Some(56)));
        assert_eq!(step_range(8), (Some(94), None));
        for h in -10..=110 {
            let k = step(h);
            let (lo, hi) = step_range(k);
            assert!(
                lo.is_none_or(|l| h >= l) && hi.is_none_or(|u| h <= u),
                "{h}"
            );
        }
    }

    #[test]
    fn variants_name_the_base_and_steps() {
        assert_eq!(variant("m", "minecraft:swamp", (0, 0)), "minecraft:swamp");
        assert_eq!(variant("m", "minecraft:swamp", (3, 0)), "m:fog/swamp/f3_d0");
        assert_eq!(family_tag("m", "minecraft:swamp"), "#m:fog/swamp");
    }

    fn cells(list: &[(i32, i32)]) -> BTreeSet<Cell> {
        list.iter().copied().collect()
    }

    #[test]
    fn boxes_cover_the_cells_within_the_limit() {
        // A whole chunk, 160 blocks high: two slabs (16 x 16 x 128 is the limit).
        let all: Vec<Cell> = (0..4).flat_map(|x| (0..4).map(move |z| (x, z))).collect();
        let b = boxes(&cells(&all), 60, 219);
        assert_eq!(
            b,
            [
                (BlockPos::new(0, 60, 0), BlockPos::new(15, 187, 15)),
                (BlockPos::new(0, 188, 0), BlockPos::new(15, 219, 15)),
            ]
        );
        // An L of cells: a row and a column under its first cell.
        let b = boxes(&cells(&[(4, 8), (5, 8), (4, 9)]), 0, 3);
        assert_eq!(
            b,
            [
                (BlockPos::new(16, 0, 32), BlockPos::new(23, 3, 35)),
                (BlockPos::new(16, 0, 36), BlockPos::new(19, 3, 39)),
            ]
        );
        for (lo, hi) in boxes(&cells(&all), -64, 319) {
            let v = i64::from(hi.x - lo.x + 1)
                * i64::from(hi.y - lo.y + 1)
                * i64::from(hi.z - lo.z + 1);
            assert!(v <= FILLBIOME_LIMIT, "{v}");
        }
    }
}
