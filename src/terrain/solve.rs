//! The smooth background surface: a screened membrane through weighted targets.
//!
//! Minimises `sum_i a_i (h_i - t_i)^2 + sum_edges (h_i - h_j)^2` over a grid: every cell is
//! pulled toward its target `t_i` with strength `a_i` and toward its four neighbours with
//! strength 1. Where features speak (`a` large) the surface follows them; between and beyond
//! them it interpolates smoothly ("diffusion"). A small `a` everywhere (the *screen*) pulls
//! untouched land toward a local reference level, so a feature's influence fades over a
//! bounded distance (about `1 / sqrt(a)` cells) instead of reaching across the whole map.
//!
//! Solved by cascadic multigrid: the targets are averaged down a pyramid of half-resolution
//! grids, the coarsest is relaxed to convergence, and each finer level starts from the coarser
//! solution (bilinear) and is relaxed a fixed number of Gauss-Seidel sweeps. Every loop has a
//! fixed count, so the cost is bounded and the result deterministic.

use super::grid::Grid;

/// Sweeps on the coarsest level and on each finer one.
const COARSE_SWEEPS: usize = 400;
const FINE_SWEEPS: usize = 40;
/// Stop shrinking below this many cells along the shorter side.
const COARSEST: usize = 4;
/// Over-relaxation factor (1 = plain Gauss-Seidel).
const OMEGA: f32 = 1.5;

/// Solves the membrane for strengths `a` and targets `t` (same extent).
pub fn membrane(a: &Grid<f32>, t: &Grid<f32>) -> Grid<f32> {
    debug_assert_eq!((a.w, a.d), (t.w, t.d));
    // The pyramid: level 0 is the input. Data strength adds up over the merged area (the
    // membrane term is scale-invariant in 2D, the data term is per area).
    let mut levels: Vec<(Grid<f32>, Grid<f32>)> = vec![(a.clone(), t.clone())];
    for _ in 0..16 {
        let (la, lt) = levels.last().expect("level 0");
        if la.w.min(la.d) / 2 < COARSEST {
            break;
        }
        levels.push(halve(la, lt));
    }
    // The coarsest level starts from the strength-weighted mean target.
    let (ca, ct) = levels.last().expect("level 0");
    let (sa, sat) =
        ca.v.iter()
            .zip(&ct.v)
            .fold((0.0f64, 0.0f64), |(s, st), (&a, &t)| {
                (s + f64::from(a), st + f64::from(a) * f64::from(t))
            });
    let mean = if sa > 0.0 { (sat / sa) as f32 } else { 0.0 };
    let mut h = ca.like(mean);
    relax(&mut h, ca, ct, COARSE_SWEEPS);
    for k in (0..levels.len() - 1).rev() {
        let (fa, ft) = &levels[k];
        h = upsample(&h, fa.w, fa.d);
        relax(&mut h, fa, ft, FINE_SWEEPS);
    }
    Grid {
        x0: a.x0,
        z0: a.z0,
        ..h
    }
}

/// Gauss-Seidel sweeps with over-relaxation, in a fixed order.
fn relax(h: &mut Grid<f32>, a: &Grid<f32>, t: &Grid<f32>, sweeps: usize) {
    let (w, d) = (h.w, h.d);
    for _ in 0..sweeps {
        for z in 0..d {
            for x in 0..w {
                let i = z * w + x;
                let (mut sum, mut n) = (a.v[i] * t.v[i], a.v[i]);
                if x > 0 {
                    sum += h.v[i - 1];
                    n += 1.0;
                }
                if x + 1 < w {
                    sum += h.v[i + 1];
                    n += 1.0;
                }
                if z > 0 {
                    sum += h.v[i - w];
                    n += 1.0;
                }
                if z + 1 < d {
                    sum += h.v[i + w];
                    n += 1.0;
                }
                if n > 0.0 {
                    let gs = sum / n;
                    h.v[i] += OMEGA * (gs - h.v[i]);
                }
            }
        }
    }
}

/// Half resolution: strengths add up, targets are strength-weighted means.
fn halve(a: &Grid<f32>, t: &Grid<f32>) -> (Grid<f32>, Grid<f32>) {
    let (w2, d2) = (a.w.div_ceil(2), a.d.div_ceil(2));
    let mut na = Grid::new(0, 0, w2, d2, 0.0f32);
    let mut nt = Grid::new(0, 0, w2, d2, 0.0f32);
    for z in 0..d2 {
        for x in 0..w2 {
            let (mut s, mut st, mut tt, mut c) = (0.0, 0.0, 0.0, 0.0);
            for (dx, dz) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                let (fx, fz) = (2 * x + dx, 2 * z + dz);
                if fx < a.w && fz < a.d {
                    let i = fz * a.w + fx;
                    s += a.v[i];
                    st += a.v[i] * t.v[i];
                    tt += t.v[i];
                    c += 1.0;
                }
            }
            let j = z * w2 + x;
            na.v[j] = s;
            nt.v[j] = if s > 1e-12 { st / s } else { tt / c };
        }
    }
    (na, nt)
}

/// Bilinear upsampling of a half-resolution grid to `w` x `d`.
fn upsample(h: &Grid<f32>, w: usize, d: usize) -> Grid<f32> {
    let mut out = Grid::new(0, 0, w, d, 0.0f32);
    for z in 0..d {
        for x in 0..w {
            // Fine cell centre in coarse cell units.
            let fx = ((x as f32 + 0.5) / 2.0 - 0.5).clamp(0.0, (h.w - 1) as f32);
            let fz = ((z as f32 + 0.5) / 2.0 - 0.5).clamp(0.0, (h.d - 1) as f32);
            out.v[z * w + x] = h.sample(fx, fz);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn follows_strong_targets_and_interpolates_between() {
        // Two strong walls at 10 and 30, nothing between: the membrane is a straight ramp.
        let (w, d) = (41, 6);
        let mut a = Grid::new(0, 0, w, d, 0.0f32);
        let mut t = Grid::new(0, 0, w, d, 0.0f32);
        for z in 0..d as i32 {
            a.set(0, z, 1000.0);
            t.set(0, z, 10.0);
            a.set(40, z, 1000.0);
            t.set(40, z, 30.0);
        }
        let h = membrane(&a, &t);
        assert!((h.at(0, 2) - 10.0).abs() < 0.1);
        assert!((h.at(40, 2) - 30.0).abs() < 0.1);
        assert!((h.at(20, 2) - 20.0).abs() < 0.5, "{}", h.at(20, 2));
        assert!((h.at(10, 3) - 15.0).abs() < 0.5, "{}", h.at(10, 3));
    }

    #[test]
    fn the_screen_bounds_a_features_reach() {
        // A bump of 20 in the middle of land screened toward 0: far away it has faded.
        let (w, d) = (128, 128);
        let mut a = Grid::new(0, 0, w, d, 0.01f32);
        let mut t = Grid::new(0, 0, w, d, 0.0f32);
        for z in 60..68 {
            for x in 60..68 {
                a.set(x, z, 1000.0);
                t.set(x, z, 20.0);
            }
        }
        let h = membrane(&a, &t);
        assert!(h.at(64, 64) > 19.5);
        assert!(h.at(64, 75) > 5.0, "{}", h.at(64, 75));
        assert!(h.at(64, 125) < 1.0, "{}", h.at(64, 125));
        assert!(h.at(2, 2) < 0.5);
    }
}
