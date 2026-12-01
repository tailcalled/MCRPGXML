//! Particle shapes (docs/SCRIPT.md, "Particles"): `particles(at, id, ring: r)` draws a
//! horizontal ring of radius `r` round the spot, `disc: r` a filled disc, and `wave: t` grows
//! either from nothing to full size over `t`. Pure geometry: where each point goes and how many
//! particles it gets; the commands are written by the caller (`stmt.rs`).
//!
//! The particle command has no ring shape, so a shape is one command per point. Points are
//! capped ([`RING_POINTS`], [`DISC_POINTS`]) and spaced about [`SPACING`] blocks apart; a
//! disc too big for its points spreads each point's particles over the gap.

use std::f64::consts::PI;

/// About how far apart a shape's points are, in blocks.
pub const SPACING: f64 = 1.5;
/// The most points on one ring.
pub const RING_POINTS: usize = 64;
/// The most points in one disc.
pub const DISC_POINTS: usize = 128;
/// A wave draws its shape again every this many ticks, growing.
pub const WAVE_STEP_TICKS: u32 = 2;
/// The most steps in a wave.
pub const WAVE_STEPS: u32 = 20;
/// The largest radius a shape may have (the particle command's view distance is 32 blocks
/// for normal particles [UNVERIFIED on 26.3]; further than that nobody sees it anyway).
pub const MAX_RADIUS: f64 = 48.0;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Shape {
    /// The vanilla burst: `count` particles in a box `spread` round the spot.
    Burst,
    Ring(f64),
    Disc(f64),
}

impl Shape {
    pub fn radius(self) -> f64 {
        match self {
            Shape::Burst => 0.0,
            Shape::Ring(r) | Shape::Disc(r) => r,
        }
    }

    /// The same shape at another radius.
    pub fn with_radius(self, r: f64) -> Shape {
        match self {
            Shape::Burst => Shape::Burst,
            Shape::Ring(_) => Shape::Ring(r),
            Shape::Disc(_) => Shape::Disc(r),
        }
    }
}

/// One command's worth of particles: the offset from the spot (x, z), the spread on each
/// axis, and how many.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Point {
    pub dx: f64,
    pub dz: f64,
    pub delta: [f64; 3],
    pub count: i32,
}

/// Rounds to hundredths, so the numbers written are short and the same on every platform.
pub fn r2(v: f64) -> f64 {
    let v = (v * 100.0).round() / 100.0;
    if v == 0.0 { 0.0 } else { v }
}

fn ring_points(r: f64, max: usize, spacing: f64) -> usize {
    ((2.0 * PI * r / spacing).round() as usize).clamp(6, max)
}

/// The points of `shape` with `count` particles in all (at least one per point), `spread`
/// the author's spread on each axis.
pub fn points(shape: Shape, count: i32, spread: f64) -> Vec<Point> {
    let spread = spread.max(0.0);
    let mut out: Vec<(f64, f64, f64)> = Vec::new(); // dx, dz, horizontal fill
    match shape {
        Shape::Burst => {
            return vec![Point {
                dx: 0.0,
                dz: 0.0,
                delta: [spread; 3],
                count: count.max(0),
            }];
        }
        Shape::Ring(r) => {
            let n = ring_points(r, RING_POINTS, SPACING);
            for k in 0..n {
                let a = 2.0 * PI * k as f64 / n as f64;
                out.push((r * a.cos(), r * a.sin(), 0.0));
            }
        }
        Shape::Disc(r) => {
            // Rings `s` apart, `s` chosen so the disc has about DISC_POINTS points at most.
            let s = SPACING.max(r * (PI / DISC_POINTS as f64).sqrt());
            out.push((0.0, 0.0, s / 2.0));
            let rings = (r / s).round().max(1.0) as usize;
            for j in 1..=rings {
                let rj = r * j as f64 / rings as f64;
                let n = ring_points(rj, RING_POINTS, s);
                for k in 0..n {
                    // Each ring turned by half a step from the last, so the points don't line up.
                    let a = 2.0 * PI * (k as f64 + 0.5 * (j % 2) as f64) / n as f64;
                    out.push((rj * a.cos(), rj * a.sin(), s / 2.0));
                }
            }
        }
    }
    let per = (count.max(1) as usize).div_ceil(out.len()).max(1) as i32;
    out.into_iter()
        .map(|(dx, dz, fill)| {
            let h = r2(spread.max(fill));
            Point {
                dx: r2(dx),
                dz: r2(dz),
                delta: [h, r2(spread), h],
                count: per,
            }
        })
        .collect()
}

/// A wave of `shape` over `ticks`: (tick, the shape at that step, its particle count), from
/// small to full size. `count` is the full-size shape's; smaller steps get fewer, keeping the
/// density (a ring's count grows with its radius, a disc's with its area).
pub fn wave(shape: Shape, count: i32, ticks: u32) -> Vec<(u32, Shape, i32)> {
    let n = (ticks / WAVE_STEP_TICKS).clamp(1, WAVE_STEPS);
    let full = shape.radius();
    (1..=n)
        .map(|k| {
            let f = f64::from(k) / f64::from(n);
            let t = if n == 1 {
                0
            } else {
                ((f64::from(ticks) * f64::from(k - 1) / f64::from(n - 1)).round()) as u32
            };
            let scale = match shape {
                Shape::Disc(_) => f * f,
                _ => f,
            };
            let c = ((f64::from(count) * scale).round() as i32).max(1);
            (t, shape.with_radius(r2(full * f)), c)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_ring_has_points_on_its_circle_one_and_a_half_blocks_apart() {
        let p = points(Shape::Ring(12.0), 100, 0.0);
        // 2π·12 / 1.5 = 50.3: 50 points, 2 particles each (100 / 50).
        assert_eq!(p.len(), 50);
        assert!(p.iter().all(|q| q.count == 2));
        assert_eq!((p[0].dx, p[0].dz), (12.0, 0.0));
        assert!(p.iter().all(|q| ((q.dx.hypot(q.dz)) - 12.0).abs() < 0.01));
        // A small ring has at least 6 points; a big one at most 64.
        assert_eq!(points(Shape::Ring(0.5), 1, 0.0).len(), 6);
        assert_eq!(points(Shape::Ring(40.0), 1, 0.0).len(), RING_POINTS);
    }

    #[test]
    fn a_disc_fills_its_area_within_the_point_cap() {
        let p = points(Shape::Disc(6.0), 200, 0.5);
        assert!(p.len() <= DISC_POINTS + RING_POINTS, "{}", p.len());
        assert_eq!((p[0].dx, p[0].dz), (0.0, 0.0));
        // Spacing 1.5: 4 rings, the outermost at the radius.
        let far = p.iter().map(|q| q.dx.hypot(q.dz)).fold(0.0, f64::max);
        assert!((far - 6.0).abs() < 0.01, "{far}");
        // The vertical spread is the author's; horizontally each point fills half the gap.
        assert_eq!(p[0].delta, [0.75, 0.5, 0.75]);
        // A big disc spaces its rings wider and keeps the cap.
        let big = points(Shape::Disc(24.0), 1, 0.0);
        assert!(big.len() <= 200, "{}", big.len());
    }

    #[test]
    fn a_wave_grows_to_full_size_over_its_time() {
        let w = wave(Shape::Ring(24.0), 600, 16);
        // Every 2 ticks: 8 steps, the first now and the last at 16 ticks.
        assert_eq!(w.len(), 8);
        assert_eq!(w[0], (0, Shape::Ring(3.0), 75));
        assert_eq!(w[7], (16, Shape::Ring(24.0), 600));
        let d = wave(Shape::Disc(10.0), 400, 4);
        assert_eq!(
            d,
            vec![(0, Shape::Disc(5.0), 100), (4, Shape::Disc(10.0), 400)]
        );
        // A wave shorter than a step is one full-size shape.
        assert_eq!(
            wave(Shape::Ring(5.0), 10, 1),
            vec![(0, Shape::Ring(5.0), 10)]
        );
    }

    #[test]
    fn a_burst_is_one_point() {
        let p = points(Shape::Burst, 30, 2.0);
        assert_eq!(
            p,
            vec![Point {
                dx: 0.0,
                dz: 0.0,
                delta: [2.0; 3],
                count: 30
            }]
        );
    }
}
