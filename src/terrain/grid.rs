//! A 2D grid of per-column values over the terrain's extent, in world block coordinates, and
//! the few field operations the engine needs (distance transform, max filter, smoothing).

/// Values per column over `w` x `d` columns whose min corner is world `(x0, z0)`.
#[derive(Clone, Debug, PartialEq)]
pub struct Grid<T> {
    pub x0: i32,
    pub z0: i32,
    pub w: usize,
    pub d: usize,
    pub v: Vec<T>,
}

impl<T: Copy> Grid<T> {
    pub fn new(x0: i32, z0: i32, w: usize, d: usize, fill: T) -> Grid<T> {
        Grid {
            x0,
            z0,
            w,
            d,
            v: vec![fill; w * d],
        }
    }

    /// The same extent, filled with `fill`.
    pub fn like<U: Copy>(&self, fill: U) -> Grid<U> {
        Grid::new(self.x0, self.z0, self.w, self.d, fill)
    }

    /// Index of world column `(x, z)`, if it is inside.
    pub fn idx(&self, x: i32, z: i32) -> Option<usize> {
        let (i, j) = (x - self.x0, z - self.z0);
        (i >= 0 && j >= 0 && (i as usize) < self.w && (j as usize) < self.d)
            .then(|| j as usize * self.w + i as usize)
    }

    /// World column of index `i`.
    pub fn xz(&self, i: usize) -> (i32, i32) {
        (self.x0 + (i % self.w) as i32, self.z0 + (i / self.w) as i32)
    }

    /// The value at world `(x, z)`, clamped to the nearest column inside.
    pub fn at(&self, x: i32, z: i32) -> T {
        let i = (x - self.x0).clamp(0, self.w as i32 - 1) as usize;
        let j = (z - self.z0).clamp(0, self.d as i32 - 1) as usize;
        self.v[j * self.w + i]
    }

    pub fn get(&self, x: i32, z: i32) -> Option<T> {
        self.idx(x, z).map(|i| self.v[i])
    }

    pub fn set(&mut self, x: i32, z: i32, val: T) {
        if let Some(i) = self.idx(x, z) {
            self.v[i] = val;
        }
    }

    /// The four horizontal neighbours of index `i` that are inside.
    pub fn neighbours(&self, i: usize) -> impl Iterator<Item = usize> + use<T> {
        let (w, d) = (self.w, self.d);
        let (x, z) = (i % w, i / w);
        let n = [
            (x > 0).then(|| i - 1),
            (x + 1 < w).then(|| i + 1),
            (z > 0).then(|| i - w),
            (z + 1 < d).then(|| i + w),
        ];
        n.into_iter().flatten()
    }
}

impl Grid<f32> {
    /// Bilinear sample at fractional world coordinates (clamped at the edges).
    pub fn sample(&self, x: f32, z: f32) -> f32 {
        let fx = (x - self.x0 as f32).clamp(0.0, (self.w - 1) as f32);
        let fz = (z - self.z0 as f32).clamp(0.0, (self.d - 1) as f32);
        let (i, j) = (fx.floor() as usize, fz.floor() as usize);
        let (i1, j1) = ((i + 1).min(self.w - 1), (j + 1).min(self.d - 1));
        let (tx, tz) = (fx - i as f32, fz - j as f32);
        let a = self.v[j * self.w + i] * (1.0 - tx) + self.v[j * self.w + i1] * tx;
        let b = self.v[j1 * self.w + i] * (1.0 - tx) + self.v[j1 * self.w + i1] * tx;
        a * (1.0 - tz) + b * tz
    }
}

/// Distance (in blocks, approximately Euclidean: a 3x3 chamfer with weights 1 and sqrt 2) from
/// every column to the nearest column where `inside` is true; 0 inside. Two passes, no loops
/// beyond the grid.
pub fn distance(inside: &Grid<bool>) -> Grid<f32> {
    const BIG: f32 = 1.0e9;
    const DIAG: f32 = std::f32::consts::SQRT_2;
    let (w, d) = (inside.w, inside.d);
    let mut g = inside.like(BIG);
    for (i, v) in g.v.iter_mut().enumerate() {
        if inside.v[i] {
            *v = 0.0;
        }
    }
    for z in 0..d {
        for x in 0..w {
            let i = z * w + x;
            let mut best = g.v[i];
            if x > 0 {
                best = best.min(g.v[i - 1] + 1.0);
            }
            if z > 0 {
                best = best.min(g.v[i - w] + 1.0);
                if x > 0 {
                    best = best.min(g.v[i - w - 1] + DIAG);
                }
                if x + 1 < w {
                    best = best.min(g.v[i - w + 1] + DIAG);
                }
            }
            g.v[i] = best;
        }
    }
    for z in (0..d).rev() {
        for x in (0..w).rev() {
            let i = z * w + x;
            let mut best = g.v[i];
            if x + 1 < w {
                best = best.min(g.v[i + 1] + 1.0);
            }
            if z + 1 < d {
                best = best.min(g.v[i + w] + 1.0);
                if x + 1 < w {
                    best = best.min(g.v[i + w + 1] + DIAG);
                }
                if x > 0 {
                    best = best.min(g.v[i + w - 1] + DIAG);
                }
            }
            g.v[i] = best;
        }
    }
    g
}

/// [`distance`], also giving each column the label of the source it is nearest to (`labels`:
/// `>= 0` at sources, `-1` elsewhere). Columns no source reaches keep `-1`.
pub fn distance_labelled(labels: &Grid<i32>) -> (Grid<f32>, Grid<i32>) {
    const BIG: f32 = 1.0e9;
    const DIAG: f32 = std::f32::consts::SQRT_2;
    let (w, d) = (labels.w, labels.d);
    let mut g = labels.like(BIG);
    let mut lab = labels.clone();
    for (i, v) in g.v.iter_mut().enumerate() {
        if labels.v[i] >= 0 {
            *v = 0.0;
        }
    }
    let relax = |g: &mut Grid<f32>, lab: &mut Grid<i32>, i: usize, j: usize, c: f32| {
        if g.v[j] + c < g.v[i] {
            g.v[i] = g.v[j] + c;
            lab.v[i] = lab.v[j];
        }
    };
    for z in 0..d {
        for x in 0..w {
            let i = z * w + x;
            if x > 0 {
                relax(&mut g, &mut lab, i, i - 1, 1.0);
            }
            if z > 0 {
                relax(&mut g, &mut lab, i, i - w, 1.0);
                if x > 0 {
                    relax(&mut g, &mut lab, i, i - w - 1, DIAG);
                }
                if x + 1 < w {
                    relax(&mut g, &mut lab, i, i - w + 1, DIAG);
                }
            }
        }
    }
    for z in (0..d).rev() {
        for x in (0..w).rev() {
            let i = z * w + x;
            if x + 1 < w {
                relax(&mut g, &mut lab, i, i + 1, 1.0);
            }
            if z + 1 < d {
                relax(&mut g, &mut lab, i, i + w, 1.0);
                if x + 1 < w {
                    relax(&mut g, &mut lab, i, i + w + 1, DIAG);
                }
                if x > 0 {
                    relax(&mut g, &mut lab, i, i + w - 1, DIAG);
                }
            }
        }
    }
    (g, lab)
}

/// A separable box blur of radius `r` (a `(2r+1)`-wide average), clamped at the edges.
pub fn blur(g: &Grid<f32>, r: usize) -> Grid<f32> {
    if r == 0 {
        return g.clone();
    }
    let (w, d) = (g.w, g.d);
    let mut tmp = g.clone();
    let n = (2 * r + 1) as f32;
    for z in 0..d {
        let row = &g.v[z * w..(z + 1) * w];
        let at = |x: isize| row[x.clamp(0, w as isize - 1) as usize];
        let mut sum: f32 = (-(r as isize)..=r as isize).map(at).sum();
        for x in 0..w {
            tmp.v[z * w + x] = sum / n;
            sum += at(x as isize + r as isize + 1) - at(x as isize - r as isize);
        }
    }
    let mut out = tmp.clone();
    for x in 0..w {
        let at = |z: isize| tmp.v[z.clamp(0, d as isize - 1) as usize * w + x];
        let mut sum: f32 = (-(r as isize)..=r as isize).map(at).sum();
        for z in 0..d {
            out.v[z * w + x] = sum / n;
            sum += at(z as isize + r as isize + 1) - at(z as isize - r as isize);
        }
    }
    out
}

/// The largest value within a square of radius `r` around each column (separable).
pub fn max_filter(g: &Grid<f32>, r: usize) -> Grid<f32> {
    let (w, d) = (g.w, g.d);
    let mut tmp = g.clone();
    for z in 0..d {
        for x in 0..w {
            let lo = x.saturating_sub(r);
            let hi = (x + r).min(w - 1);
            tmp.v[z * w + x] = g.v[z * w + lo..=z * w + hi]
                .iter()
                .copied()
                .fold(f32::MIN, f32::max);
        }
    }
    let mut out = tmp.clone();
    for x in 0..w {
        for z in 0..d {
            let lo = z.saturating_sub(r);
            let hi = (z + r).min(d - 1);
            out.v[z * w + x] = (lo..=hi)
                .map(|zz| tmp.v[zz * w + x])
                .fold(f32::MIN, f32::max);
        }
    }
    out
}

/// `0` below `a`, `1` above `b`, a smooth S-curve between (`a < b`; `a == b` is a step).
pub fn smoothstep(a: f32, b: f32, x: f32) -> f32 {
    if b <= a {
        return if x < a { 0.0 } else { 1.0 };
    }
    let t = ((x - a) / (b - a)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

pub fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn distance_is_zero_inside_and_grows_outside() {
        let mut m = Grid::new(10, 20, 9, 9, false);
        m.set(14, 24, true);
        let g = distance(&m);
        assert_eq!(g.at(14, 24), 0.0);
        assert_eq!(g.at(15, 24), 1.0);
        assert_eq!(g.at(14, 27), 3.0);
        assert!((g.at(15, 25) - std::f32::consts::SQRT_2).abs() < 1e-6);
        // Chamfer: (3, 4) away is 1 + 3 * sqrt 2 = 5.24 (Euclidean 5).
        assert!((g.at(17, 28) - 5.2426).abs() < 1e-3);
    }

    #[test]
    fn blur_keeps_constants_and_averages_steps() {
        let mut g = Grid::new(0, 0, 8, 3, 2.0);
        assert_eq!(blur(&g, 2).v, g.v);
        g.set(4, 1, 7.0);
        let b = blur(&g, 1);
        // 3x3 average around the spike: 2 + 5/9.
        assert!((b.at(4, 1) - (2.0 + 5.0 / 9.0)).abs() < 1e-5);
        assert!((b.at(0, 0) - 2.0).abs() < 1e-6);
    }

    #[test]
    fn max_filter_spreads_peaks() {
        let mut g = Grid::new(0, 0, 7, 7, 0.0);
        g.set(3, 3, 5.0);
        let m = max_filter(&g, 2);
        assert_eq!(m.at(1, 5), 5.0);
        assert_eq!(m.at(0, 3), 0.0);
    }

    #[test]
    fn smoothstep_reference_values() {
        assert_eq!(smoothstep(0.0, 2.0, -1.0), 0.0);
        assert_eq!(smoothstep(0.0, 2.0, 1.0), 0.5);
        assert_eq!(smoothstep(0.0, 2.0, 3.0), 1.0);
        assert!((smoothstep(0.0, 4.0, 1.0) - 0.15625).abs() < 1e-6);
    }
}
