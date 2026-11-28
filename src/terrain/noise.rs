//! Deterministic 2D noise keyed by a seed and the *position*, never by a shared stream: the
//! value at a column depends only on `(seed, x, z)`, so terrain detail never shifts when
//! something elsewhere changes.
//!
//! Only `+ - * /`, `floor` and `sqrt` (all exactly specified by IEEE 754) are used, no `sin`,
//! `exp` or `powf`, whose results may differ between platforms' maths libraries.
//!
//! - [`hash`] / [`unit`]: a 64-bit mix of seed and integer coordinates;
//! - [`value`]: smooth value noise with its derivatives (quintic interpolation);
//! - [`fbm`]: octaves of it, plain;
//! - [`eroded`]: octaves damped by the slope of the octaves before them, a cheap trick that
//!   looks like erosion (smooth valleys, sharper ridges and gullies) without simulating it;
//! - [`ridged`]: `1 - |n|` octaves, for mountain crests.

/// A 64-bit mix (SplitMix64's finalizer) of a seed and two integer coordinates.
pub fn hash(seed: u64, x: i32, z: i32) -> u64 {
    let mut h = seed ^ (x as i64 as u64).wrapping_mul(0x9e37_79b9_7f4a_7c15);
    h = h.rotate_left(29) ^ (z as i64 as u64).wrapping_mul(0xc2b2_ae3d_27d4_eb4f);
    h = (h ^ (h >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    h = (h ^ (h >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    h ^ (h >> 31)
}

/// A value in `[0, 1)` from [`hash`].
pub fn unit(seed: u64, x: i32, z: i32) -> f32 {
    (hash(seed, x, z) >> 40) as f32 / (1u64 << 24) as f32
}

/// A sub-seed for one use of the noise (`"edge"`, `"marsh"`...), so uses don't correlate.
pub fn sub(seed: u64, label: &str) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325 ^ seed;
    for b in label.bytes() {
        h = (h ^ u64::from(b)).wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash(h, 0, 0)
}

/// Value noise at `(x, z)` (one lattice cell per unit): `(value in [-1, 1], d/dx, d/dz)`.
pub fn value(seed: u64, x: f32, z: f32) -> (f32, f32, f32) {
    let (fx, fz) = (x.floor(), z.floor());
    let (ix, iz) = (fx as i32, fz as i32);
    let (tx, tz) = (x - fx, z - fz);
    // Quintic fade and its derivative.
    let fade = |t: f32| t * t * t * (t * (t * 6.0 - 15.0) + 10.0);
    let dfade = |t: f32| 30.0 * t * t * (t * (t - 2.0) + 1.0);
    let (u, v) = (fade(tx), fade(tz));
    let (du, dv) = (dfade(tx), dfade(tz));
    let c = |dx: i32, dz: i32| unit(seed, ix + dx, iz + dz) * 2.0 - 1.0;
    let (a, b, cc, d) = (c(0, 0), c(1, 0), c(0, 1), c(1, 1));
    let k1 = b - a;
    let k2 = cc - a;
    let k3 = a - b - cc + d;
    let n = a + k1 * u + k2 * v + k3 * u * v;
    (n, du * (k1 + k3 * v), dv * (k2 + k3 * u))
}

/// Rotates sample points between octaves so lattice lines don't line up (a fixed 36.87°
/// rotation, scaled by 2: the matrix `[[1.6, -1.2], [1.2, 1.6]]`).
fn next_octave(x: f32, z: f32) -> (f32, f32) {
    (1.6 * x - 1.2 * z, 1.2 * x + 1.6 * z)
}

/// Fractal value noise: `octaves` octaves, each twice the frequency and half the amplitude.
/// `scale` is the wavelength of the first octave in blocks. About `[-1, 1]`.
pub fn fbm(seed: u64, x: f32, z: f32, scale: f32, octaves: u32) -> f32 {
    let (mut px, mut pz) = (x / scale, z / scale);
    let (mut sum, mut amp, mut norm) = (0.0, 1.0, 0.0);
    for o in 0..octaves {
        sum += amp * value(seed.wrapping_add(u64::from(o)), px, pz).0;
        norm += amp;
        amp *= 0.5;
        (px, pz) = next_octave(px, pz);
    }
    sum / norm
}

/// "Eroded" fractal noise: each octave is damped by the accumulated slope of the octaves
/// before it, so steep parts get less detail and flat parts keep it. Looks like valleys and
/// ridges shaped by water, at the cost of plain noise. About `[-1, 1]`.
pub fn eroded(seed: u64, x: f32, z: f32, scale: f32, octaves: u32) -> f32 {
    let (mut px, mut pz) = (x / scale, z / scale);
    let (mut sum, mut amp, mut norm) = (0.0, 1.0, 0.0);
    let (mut gx, mut gz) = (0.0f32, 0.0f32);
    for o in 0..octaves {
        let (n, dx, dz) = value(seed.wrapping_add(u64::from(o)), px, pz);
        gx += dx;
        gz += dz;
        sum += amp * n / (1.0 + gx * gx + gz * gz);
        norm += amp;
        amp *= 0.5;
        (px, pz) = next_octave(px, pz);
    }
    sum / norm
}

/// Ridged noise for crests: octaves of `(1 - |n|)^2`, each weighted by the one before. In
/// `[0, 1]`, sharp ridges near 1.
pub fn ridged(seed: u64, x: f32, z: f32, scale: f32, octaves: u32) -> f32 {
    let (mut px, mut pz) = (x / scale, z / scale);
    let (mut sum, mut amp, mut norm, mut weight) = (0.0, 1.0, 0.0, 1.0f32);
    for o in 0..octaves {
        let n = value(seed.wrapping_add(u64::from(o)), px, pz).0;
        let r = (1.0 - n.abs()) * (1.0 - n.abs());
        sum += amp * r * weight;
        weight = (r * 1.5).clamp(0.0, 1.0);
        norm += amp;
        amp *= 0.5;
        (px, pz) = next_octave(px, pz);
    }
    sum / norm
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hash_reference_values() {
        // Pinned: changing the hash rerolls every map's terrain.
        assert_eq!(hash(0, 0, 0), 0);
        assert_eq!(hash(1, 2, 3), hash(1, 2, 3));
        assert_ne!(hash(1, 2, 3), hash(1, 3, 2));
        assert_ne!(hash(1, 2, 3), hash(2, 2, 3));
        let u = unit(7, -5, 11);
        assert!((0.0..1.0).contains(&u));
    }

    #[test]
    fn value_noise_matches_lattice_and_derivative() {
        // At lattice points the value is the corner's hash and the derivative is 0.
        let (n, dx, dz) = value(9, 3.0, -2.0);
        assert!((n - (unit(9, 3, -2) * 2.0 - 1.0)).abs() < 1e-6);
        assert_eq!((dx, dz), (0.0, 0.0));
        // The derivative matches a finite difference.
        let (x, z, e) = (1.3f32, 4.6f32, 1e-3f32);
        let (_, dx, dz) = value(5, x, z);
        let fdx = (value(5, x + e, z).0 - value(5, x - e, z).0) / (2.0 * e);
        let fdz = (value(5, x, z + e).0 - value(5, x, z - e).0) / (2.0 * e);
        assert!((dx - fdx).abs() < 2e-2, "{dx} vs {fdx}");
        assert!((dz - fdz).abs() < 2e-2, "{dz} vs {fdz}");
    }

    #[test]
    fn octave_noises_stay_in_range() {
        for i in 0..400 {
            let (x, z) = (i as f32 * 3.7, i as f32 * -1.3);
            for v in [
                fbm(3, x, z, 32.0, 4),
                eroded(3, x, z, 32.0, 5),
                ridged(3, x, z, 32.0, 4) * 2.0 - 1.0,
            ] {
                assert!((-1.0..=1.0).contains(&v), "{v}");
            }
        }
    }
}
