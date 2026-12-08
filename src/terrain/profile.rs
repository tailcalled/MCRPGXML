//! The route's height profile, derived from the landforms along it (the proposal's option b).
//!
//! Layout placed the route in 2D. Each landform the road runs over (a hill or a mountain it
//! crosses, shallows) is a **hard** requirement: along that stretch the road runs at its top.
//! A hill or a mountain *beside* the road sets nothing (terrain v7: the road kept to the top
//! of Emberwick's hill beside it, pulling a strip of land up with a hole between hill and
//! road); what stands on it is reached by its slope or an access road. Nor does a sea stack
//! (terrain v8): its bridge climbs from the road to its top (`shape::stack`). Landforms that
//! hold a whole area at a water level (a wetland, a shore) are **soft**: the road keeps to
//! their level where it can, and leaves it where it must climb to a hard one. Elsewhere the
//! road eases between them.
//!
//! The road never climbs more than one block per [`RUN`] blocks: two hard requirements too close
//! for their difference in height are an error saying how much road is missing.
//!
//! The profile is computed twice: first from the landforms alone (it shapes the valley the
//! road runs along), then again with the shaped land as the wish everywhere nothing else is
//! asked for, so the road follows the ground instead of cutting through it (where nothing holds
//! the road, the shaped land carries the near land's relief under it: [`held`] and
//! `shape::free_road`, terrain v9). The result is in
//! whole blocks plus a **slab row** at each step: the one row of road just below a one-block
//! step gets a bottom slab, so the road never needs a jump and slabs never run along it. A deck is
//! the exception: it is slabs all along, half a block above the water's level ([`deck_levels`]).

use crate::syntax::diag::Diagnostic;

use super::features::{Form, LAND, Landform, SEA_LEVEL};

/// Blocks of road per block of climb, at most (a gradient of 1 in 3).
pub const RUN: i32 = 3;
/// Moving-average radius that rounds the corners of the profile.
const SMOOTH: usize = 4;

/// How far past a lake's footprint the road keeps the level of the deck across it.
const SHORE: usize = 4;

/// One requirement on a stretch of road: route indices `from..=to`, a surface level.
#[derive(Clone, Debug)]
struct Need {
    from: usize,
    to: usize,
    level: f32,
    hard: bool,
    form: Form,
    span: crate::syntax::source::Span,
}

/// The road's surface, per route point, in half blocks (`2 * y`; odd values have a bottom slab
/// on the block below). `ground`, if given, is the land's height along the road, wished for
/// wherever no landform asks for a level. Where the road is a `deck` (per point; may be shorter) it
/// wants to be at its [`deck_levels`]. Over each stretch in `level` (route indices, inclusive) it
/// is level, at the ground's mean there as far as the landforms' levels allow (a junction, a gate
/// standing on the road; not where a landform already holds it). `Err` holds gradient errors.
pub fn profile(
    route: &[(i32, i32)],
    landforms: &[Landform],
    ground: Option<&[f32]>,
    deck: &[bool],
    level: &[(usize, usize)],
) -> Result<Vec<i32>, Vec<Diagnostic>> {
    let n = route.len();
    if n == 0 {
        return Ok(Vec::new());
    }
    let needs = needs(route, landforms, ground.is_some(), deck);
    let g = 1.0 / RUN as f32;

    // Hard requirements, in route order: check the climb between each pair of neighbours.
    let mut hard: Vec<&Need> = needs.iter().filter(|r| r.hard).collect();
    hard.sort_by_key(|r| (r.from, r.to));
    let mut errors = Vec::new();
    for pair in hard.windows(2) {
        let (a, b) = (pair[0], pair[1]);
        let rise = (b.level - a.level).abs();
        let gap = b.from.saturating_sub(a.to) as f32;
        if rise > 0.0 && rise > gap * g + 1e-3 {
            let need = (rise * RUN as f32).ceil() as i32;
            let msg = if b.from <= a.to {
                format!(
                    "the road can't run at two heights at once: beside this {} it must be at y {}, \
                     but beside the {} it overlaps it must be at y {}",
                    describe(b.form),
                    b.level as i32 + 1,
                    describe(a.form),
                    a.level as i32 + 1
                )
            } else {
                format!(
                    "the road is too steep here: it must climb {} blocks to reach this {} but has only \
                     {} blocks of road since the {} before it (at most 1 block of climb per {RUN} of road)",
                    rise as i32,
                    describe(b.form),
                    gap as i32,
                    describe(a.form),
                )
            };
            errors.push(
                Diagnostic::error(b.span, msg)
                    .note(format!(
                        "about {} more blocks of road are needed: make the area longer (`length`), \
                         put more between them, or bring their heights closer",
                        (need - gap as i32).max(1)
                    ))
                    .note("explicit stairs aren't available yet"),
            );
        }
    }
    if !errors.is_empty() {
        return Err(errors);
    }

    // What each point would like: soft and hard levels where given (hard wins), linear
    // between given points, ordinary land before the first and after the last.
    let mut want: Vec<Option<f32>> = vec![None; n];
    let mut fixed = vec![false; n];
    for r in needs.iter().filter(|r| !r.hard) {
        for (k, w) in want.iter_mut().enumerate().take(r.to + 1).skip(r.from) {
            let over = r.form == Form::Wetland && deck.get(k) == Some(&true);
            let level = r.level + f32::from(u8::from(over));
            *w = Some(w.map_or(level, |v: f32| v.min(level)));
        }
    }
    for r in &hard {
        for i in r.from..=r.to {
            want[i] = Some(match (want[i], fixed[i]) {
                (Some(v), true) => v.max(r.level),
                _ => r.level,
            });
            fixed[i] = true;
        }
    }
    let mut filled: Vec<f32> = match ground {
        // Soft levels hold over their stretch; elsewhere the land's own height.
        Some(g) => want
            .iter()
            .enumerate()
            .map(|(i, w)| w.unwrap_or(g[i.min(g.len().saturating_sub(1))]))
            .collect(),
        None => fill_gaps(&want, LAND as f32),
    };
    // Level stretches: whole blocks, within reach of what is fixed already.
    for &(a, b) in level {
        let b = b.min(n - 1);
        if a > b || fixed[a..=b].contains(&true) {
            continue;
        }
        let (lower, upper) = envelope(&filled, &fixed, g);
        let lo = lower[a..=b].iter().copied().fold(f32::MIN, f32::max).ceil();
        let hi = upper[a..=b]
            .iter()
            .copied()
            .fold(f32::MAX, f32::min)
            .floor();
        if lo > hi {
            continue;
        }
        let mean = filled[a..=b].iter().sum::<f32>() / (b + 1 - a) as f32;
        let v = mean.round().clamp(lo, hi);
        filled[a..=b].fill(v);
        fixed[a..=b].fill(true);
    }

    // Keep within reach of every hard point (an envelope of slope g around them), then take
    // the largest function of slope at most g below that: hard points stay exact (the
    // envelope guarantees it), everything else may only come down.
    let (lower, upper) = envelope(&filled, &fixed, g);
    let clamped: Vec<f32> = filled
        .iter()
        .enumerate()
        .map(|(i, &v)| v.clamp(lower[i], upper[i]))
        .collect();
    // Following the ground, cut bumps and fill dips by halves (the road neither digs in nor
    // rides on a dyke); from the landforms alone, keep below (the valley floor).
    let limited = if ground.is_some() {
        let below = lipschitz_below(&clamped, g);
        let above = lipschitz_above(&clamped, g);
        below
            .iter()
            .zip(&above)
            .map(|(a, b)| (a + b) / 2.0)
            .collect()
    } else {
        lipschitz_below(&clamped, g)
    };
    // Round the corners (an average of a slope-limited function keeps the limit), then put
    // the hard stretches back exactly.
    let mut smooth = moving_average(&limited, SMOOTH);
    for i in 0..n {
        if fixed[i] {
            smooth[i] = filled[i];
        }
    }
    // Whole blocks; neighbours differ by at most one block. (A deck is half a block above the water,
    // not a whole one: worked out as a whole one like any road, and lowered at the end.)
    let mut y: Vec<i32> = smooth
        .iter()
        .map(|v| (v.round() as i32).max(SEA_LEVEL + 1))
        .collect();
    for i in 1..n {
        y[i] = y[i].clamp(y[i - 1] - 1, y[i - 1] + 1);
    }
    for i in (0..n - 1).rev() {
        if !fixed[i] {
            y[i] = y[i].clamp(y[i + 1] - 1, y[i + 1] + 1);
        }
    }
    // A slab on the row just below each step, uphill or down.
    let step = |i: usize| (i + 1 < n && y[i + 1] > y[i]) || (i > 0 && y[i - 1] > y[i]);
    let decks = deck_levels(route, landforms, deck, ground.is_some());
    Ok((0..n)
        .map(|i| {
            // (Not beside a step up from here, whose slab would be a whole block higher.)
            let near = i.saturating_sub(1)..=(i + 1).min(n - 1);
            let clear = near.into_iter().all(|j| !step(j) || y[j] < y[i]);
            match decks[i] {
                Some(d) if clear && 2 * y[i] == d + 1 => d,
                _ => 2 * y[i] + i32::from(step(i)),
            }
        })
        .collect())
}

/// Per route point, whether a landform holds the road at a level there (a hard or a soft need: a
/// crossed hill's or mountain's top, shallows, a marsh's or a shore's water level, a deck over a lake
/// and its shore). Elsewhere the road is free to follow the land's own relief (terrain v9).
pub fn held(route: &[(i32, i32)], landforms: &[Landform], deck: &[bool]) -> Vec<bool> {
    let mut out = vec![false; route.len()];
    for r in needs(route, landforms, true, deck) {
        for h in out.iter_mut().take(r.to + 1).skip(r.from) {
            *h = true;
        }
    }
    out
}

/// What the landforms ask of the road (see [`profile`]); a lake's level counts only if it is `known`.
fn needs(route: &[(i32, i32)], landforms: &[Landform], known: bool, deck: &[bool]) -> Vec<Need> {
    let n = route.len();
    if n == 0 {
        return Vec::new();
    }
    let index = |k: usize| k.min(n - 1);
    let mut needs: Vec<Need> = Vec::new();
    for lf in landforms {
        // A hill, a mountain or a sea stack beside the road (not holding its area) asks
        // nothing of it unless the road crosses its top (a sea stack's bridge climbs).
        let along = match lf.form {
            Form::Plateau | Form::Peak | Form::Pillar if !lf.wraps_area => match crossed(route, lf)
            {
                Some(r) => r,
                None => continue,
            },
            Form::Basin => match over_basin(route, lf, deck) {
                Some(r) => r,
                None => continue,
            },
            _ => lf.along,
        };
        let (hard, level) = match lf.form {
            f if f.carries_road() => (true, lf.top as f32),
            Form::Wetland if lf.wraps_area => (false, lf.top as f32),
            Form::Basin if lf.water && known => (false, lf.top as f32 + 1.0),
            Form::Sea if lf.wraps_area => (false, LAND as f32),
            _ => continue,
        };
        // (Shallows hold the road low only on what they carry, not their margin: their
        // stretch, `along`, is abreast of that.)
        needs.push(Need {
            from: index(along.0),
            to: index(along.1),
            level,
            hard,
            form: lf.form,
            span: lf.span,
        });
    }
    needs
}

/// The route points at which a basin holds the road: where it crosses the basin on a deck, and its shore.
fn over_basin(route: &[(i32, i32)], lf: &Landform, deck: &[bool]) -> Option<(usize, usize)> {
    let (a, b) = crossed(route, lf)?;
    let on_deck = deck.iter().skip(a).take(b + 1 - a).any(|&d| d);
    // (Its shore wanders a little beyond its footprint.)
    on_deck.then(|| (a.saturating_sub(SHORE), b + SHORE))
}

/// Per route point, the surface of a deck there in half blocks, where the road is a `deck` and water is
/// meant to be under it: half a block above the water's topmost block, so that its boards are bottom slabs
/// resting on the water. That is as high as somebody in the water can climb without help: a swimmer who
/// pushes against an edge is lifted to between 1.59 and 1.89 blocks above the bottom of the topmost block of
/// water (`terrain/tests/player.rs` works it out from the game's rules), so onto 1.5, never onto 2.
/// A lake's level counts only if it is `known`.
pub fn deck_levels(
    route: &[(i32, i32)],
    landforms: &[Landform],
    deck: &[bool],
    known: bool,
) -> Vec<Option<i32>> {
    let mut out = vec![None; route.len()];
    for lf in landforms {
        let (water, along) = match lf.form {
            Form::Wetland if lf.wraps_area => (lf.top, Some(lf.along)),
            Form::Basin if lf.water && known => (lf.top, over_basin(route, lf, deck)),
            Form::Flats => (SEA_LEVEL, Some(lf.along)),
            _ => continue,
        };
        let Some((a, b)) = along else { continue };
        for (o, _) in out
            .iter_mut()
            .zip(deck)
            .take(b + 1)
            .skip(a)
            .filter(|(_, d)| **d)
        {
            *o = Some(2 * water + 1);
        }
    }
    out
}

/// An access road's surface per point, in half blocks as [`profile`] gives it (odd: a bottom
/// slab on the step's lower row): it follows `wish` (the land along it) under the road's
/// slope limit, cutting bumps and filling dips by halves, exactly at the `fixed` points (its
/// junction with the road and the gate). Where its ends are too close for their difference
/// in height it climbs as steeply as whole steps allow, a block per block at most.
pub fn grade(wish: &[f32], fixed: &[bool]) -> Vec<i32> {
    let n = wish.len();
    if n == 0 {
        return Vec::new();
    }
    let g = 1.0 / RUN as f32;
    let (lower, upper) = envelope(wish, fixed, g);
    let clamped: Vec<f32> = wish
        .iter()
        .enumerate()
        .map(|(i, &v)| {
            if lower[i] > upper[i] {
                // Too short for the climb: halfway between the bounds.
                (lower[i] + upper[i]) / 2.0
            } else {
                v.clamp(lower[i], upper[i])
            }
        })
        .collect();
    let below = lipschitz_below(&clamped, g);
    let above = lipschitz_above(&clamped, g);
    let mut v: Vec<f32> = below
        .iter()
        .zip(&above)
        .map(|(a, b)| (a + b) / 2.0)
        .collect();
    for i in 0..n {
        if fixed[i] {
            v[i] = wish[i];
        }
    }
    let mut y: Vec<i32> = v.iter().map(|v| v.round() as i32).collect();
    // Neighbours differ by a block at most, walking in from both ends.
    for i in 1..n {
        if !fixed[i] {
            y[i] = y[i].clamp(y[i - 1] - 1, y[i - 1] + 1);
        }
    }
    for i in (0..n - 1).rev() {
        if !fixed[i] {
            y[i] = y[i].clamp(y[i + 1] - 1, y[i + 1] + 1);
        }
    }
    (0..n)
        .map(|i| {
            let step = (i + 1 < n && y[i + 1] > y[i]) || (i > 0 && y[i - 1] > y[i]);
            2 * y[i] + i32::from(step)
        })
        .collect()
}

/// The stretch of route over a landform's top (its footprint), if the road crosses it.
pub fn crossed(route: &[(i32, i32)], lf: &Landform) -> Option<(usize, usize)> {
    let inside = |&(x, z): &(i32, i32)| {
        (lf.min.0..=lf.max.0).contains(&x) && (lf.min.1..=lf.max.1).contains(&z)
    };
    let first = route.iter().position(inside)?;
    let last = route.iter().rposition(inside)?;
    Some((first, last))
}

fn describe(f: Form) -> &'static str {
    match f {
        Form::Plateau => "hill",
        Form::Peak => "mountain",
        Form::Pillar => "sea stack",
        Form::Basin => "lake",
        Form::Wetland => "marsh",
        Form::Sea => "shore",
        Form::Ridge => "ridge",
        Form::Channel => "river",
        Form::Flats => "shallows",
    }
}

/// Linear interpolation over the gaps between given values; `default` before the first and
/// after the last.
fn fill_gaps(want: &[Option<f32>], default: f32) -> Vec<f32> {
    let n = want.len();
    let given: Vec<usize> = (0..n).filter(|&i| want[i].is_some()).collect();
    if given.is_empty() {
        return vec![default; n];
    }
    // Before the first and after the last given point the road would like ordinary land
    // (the slope limit then decides how soon it starts climbing).
    let mut out = vec![default; n];
    for pair in given.windows(2) {
        let (a, b) = (pair[0], pair[1]);
        let (va, vb) = (want[a].expect("given"), want[b].expect("given"));
        for (i, o) in out.iter_mut().enumerate().take(b + 1).skip(a) {
            let t = (i - a) as f32 / (b - a).max(1) as f32;
            *o = va + (vb - va) * t;
        }
    }
    out
}

/// The band every point must stay in to reach every fixed point at slope `g`.
fn envelope(v: &[f32], fixed: &[bool], g: f32) -> (Vec<f32>, Vec<f32>) {
    let n = v.len();
    let mut lower = vec![f32::MIN; n];
    let mut upper = vec![f32::MAX; n];
    // Forward and backward sweeps carry the nearest constraints at slope g.
    let (mut lo, mut hi) = (f32::MIN, f32::MAX);
    for i in 0..n {
        lo -= g;
        hi += g;
        if fixed[i] {
            lo = lo.max(v[i]);
            hi = hi.min(v[i]);
        }
        lower[i] = lower[i].max(lo);
        upper[i] = upper[i].min(hi);
    }
    let (mut lo, mut hi) = (f32::MIN, f32::MAX);
    for i in (0..n).rev() {
        lo -= g;
        hi += g;
        if fixed[i] {
            lo = lo.max(v[i]);
            hi = hi.min(v[i]);
        }
        lower[i] = lower[i].max(lo);
        upper[i] = upper[i].min(hi);
    }
    (lower, upper)
}

/// The largest function with slope at most `g` that stays at or below `v`.
fn lipschitz_below(v: &[f32], g: f32) -> Vec<f32> {
    let mut out = v.to_vec();
    for i in 1..out.len() {
        out[i] = out[i].min(out[i - 1] + g);
    }
    for i in (0..out.len().saturating_sub(1)).rev() {
        out[i] = out[i].min(out[i + 1] + g);
    }
    out
}

/// The smallest function with slope at most `g` that stays at or above `v`.
fn lipschitz_above(v: &[f32], g: f32) -> Vec<f32> {
    let mut out = v.to_vec();
    for i in 1..out.len() {
        out[i] = out[i].max(out[i - 1] - g);
    }
    for i in (0..out.len().saturating_sub(1)).rev() {
        out[i] = out[i].max(out[i + 1] - g);
    }
    out
}

fn moving_average(v: &[f32], r: usize) -> Vec<f32> {
    let n = v.len();
    (0..n)
        .map(|i| {
            let lo = i.saturating_sub(r);
            let hi = (i + r).min(n - 1);
            // Mirror the window at the ends so they keep their level.
            let k = (i - lo).min(hi - i);
            let (lo, hi) = (i - k, i + k);
            v[lo..=hi].iter().sum::<f32>() / (hi - lo + 1) as f32
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::expand::Path;
    use crate::syntax::source::Span;
    use crate::terrain::features::Toward;

    fn lf(form: Form, x0: i32, x1: i32, top: i32) -> Landform {
        Landform {
            form,
            path: Path::default(),
            span: Span {
                file: crate::syntax::FileId(0),
                start: 0,
                end: 0,
            },
            // Across the road (z = 10), so the road crosses it.
            min: (x0, 8),
            max: (x1, 12),
            wraps_area: matches!(form, Form::Wetland | Form::Sea),
            top,
            depth: 3,
            water: true,
            toward: Toward::Right,
            width: 5,
            key: 0,
            // The test routes run east from x = 0, one point per x.
            along: (x0.max(0) as usize, x1.max(0) as usize),
            skirt: 0,
            outline: None,
            wet: 0.5,
        }
    }

    fn route(n: i32) -> Vec<(i32, i32)> {
        (0..n).map(|x| (x, 10)).collect()
    }

    /// The climb over any stretch is within the limit (in half blocks, with rounding slack).
    fn check_grade(p: &[i32]) {
        for w in p.windows(2) {
            assert!((w[1] - w[0]).abs() <= 1, "{w:?}");
        }
        for i in 0..p.len() {
            for j in i + 1..p.len().min(i + 40) {
                let rise = (p[j] - p[i]).abs() as f32 / 2.0;
                assert!(
                    rise <= (j - i) as f32 / RUN as f32 + 1.0,
                    "{i}..{j}: {rise}"
                );
            }
        }
    }

    #[test]
    fn the_road_runs_at_the_top_of_a_hill_beside_it() {
        let r = route(200);
        let p = profile(&r, &[lf(Form::Plateau, 100, 130, 75)], None, &[], &[]).unwrap();
        assert_eq!(p[110], 150);
        assert_eq!(p[100], 150);
        assert_eq!(p[130], 150);
        // Far from it, the road is back on ordinary land.
        assert_eq!(p[0], 2 * LAND);
        assert_eq!(p[199], 2 * LAND);
        check_grade(&p);
    }

    #[test]
    fn soft_levels_yield_to_climbs() {
        let r = route(300);
        let hill = lf(Form::Plateau, 200, 220, 85);
        let marsh = lf(Form::Wetland, 0, 220, SEA_LEVEL + 1);
        let p = profile(&r, &[hill, marsh], None, &[], &[]).unwrap();
        assert_eq!(
            p[10],
            2 * (SEA_LEVEL + 1),
            "the marsh's level far from the hill"
        );
        assert_eq!(p[210], 170, "the hill's top beside it");
        check_grade(&p);
    }

    #[test]
    fn too_steep_is_an_error_saying_how_much_is_missing() {
        let r = route(200);
        let a = lf(Form::Plateau, 10, 20, 70);
        let b = lf(Form::Pillar, 30, 40, 90);
        let e = profile(&r, &[a, b], None, &[], &[]).unwrap_err();
        assert_eq!(e.len(), 1);
        assert!(e[0].message.contains("too steep"), "{}", e[0].message);
        assert!(e[0].message.contains("climb 20 blocks"), "{}", e[0].message);
        // 20 blocks of climb need 60 of road; 10 are there.
        assert!(
            e[0].notes.iter().any(|n| n.contains("about 50 more")),
            "{:?}",
            e[0].notes
        );
    }

    /// Terrain v7: a hill beside the road (its top clear of the route) sets nothing: the
    /// road stays on ordinary land past it.
    #[test]
    fn a_hill_beside_the_road_sets_no_level() {
        let r = route(200);
        let mut hill = lf(Form::Plateau, 100, 130, 75);
        hill.min.1 = 14;
        hill.max.1 = 30;
        let p = profile(&r, std::slice::from_ref(&hill), None, &[], &[]).unwrap();
        assert!(p.iter().all(|&h| h == 2 * LAND), "{p:?}");
        // Crossing it, the road runs at its top.
        hill.min.1 = 0;
        let p = profile(&r, &[hill], None, &[], &[]).unwrap();
        assert_eq!(p[110], 150);
    }

    #[test]
    fn nothing_beside_the_road_is_ordinary_land() {
        let p = profile(&route(50), &[], None, &[], &[]).unwrap();
        assert!(p.iter().all(|&h| h == 2 * LAND));
    }
}
