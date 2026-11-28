//! Seeded, path-keyed pseudo-random numbers (layout draws from these directly; compile-time
//! random expressions draw from shuffle bags seeded through them, `crate::expand::bags`).
//!
//! A stream is keyed by the *path* of the element that draws from it:
//!
//! ```
//! # use rml::rng::Rng;
//! let mut r = Rng::new(42).fork("map").fork("emberwick").fork("cottage#3");
//! let roof_height = r.range_i32(3, 6);
//! # assert!((3..=6).contains(&roof_height));
//! ```
//!
//! A fork depends only on the parent's *key* and the label, never on how many numbers the parent
//! has already drawn. Adding, removing or editing one element therefore leaves the numbers of every
//! unrelated element unchanged. Within one stream, draws are SplitMix64 (Steele, Lea and Flood,
//! 2014): tiny, fast, and fully specified here, unlike `rand::StdRng`, whose algorithm may change
//! between versions. **Changing anything in this file rerolls every map**; the reference vectors
//! in the tests pin it.
//!
//! Convention for labels: element name or `name#index` for the n-th sibling, one fork per tree
//! level (so `fork("a").fork("b")` and `fork("a/b")` are different streams on purpose).

/// SplitMix64's increment (the 64-bit golden ratio).
const GOLDEN: u64 = 0x9e37_79b9_7f4a_7c15;

/// SplitMix64's output mix (a bijection on u64).
fn mix64(mut z: u64) -> u64 {
    z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    z ^ (z >> 31)
}

/// 64-bit FNV-1a over the label's UTF-8 bytes.
fn fnv1a(label: &str) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in label.bytes() {
        h = (h ^ u64::from(b)).wrapping_mul(0x0000_0100_0000_01b3);
    }
    h
}

/// A random stream identified by a key (from the seed and the fork path).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rng {
    /// Identifies this stream; forks derive from it. Never changes when drawing.
    key: u64,
    /// SplitMix64 state; starts at `key` and advances by [`GOLDEN`] per draw.
    state: u64,
}

impl Rng {
    /// The root stream for a map seed. Its draws are plain SplitMix64 seeded with `seed`.
    pub fn new(seed: u64) -> Self {
        Rng {
            key: seed,
            state: seed,
        }
    }

    /// An independent child stream named `label`. Pure: does not advance `self`.
    pub fn fork(&self, label: &str) -> Rng {
        let key = mix64(self.key ^ mix64(fnv1a(label)));
        Rng { key, state: key }
    }

    /// Fork once per path segment: `fork_path(["a", "b"])` == `fork("a").fork("b")`.
    pub fn fork_path<'a>(&self, segments: impl IntoIterator<Item = &'a str>) -> Rng {
        segments.into_iter().fold(self.clone(), |r, s| r.fork(s))
    }

    /// This stream's key (stable identity, e.g. for logging or deriving ids).
    pub fn key(&self) -> u64 {
        self.key
    }

    pub fn next_u64(&mut self) -> u64 {
        self.state = self.state.wrapping_add(GOLDEN);
        mix64(self.state)
    }

    pub fn next_u32(&mut self) -> u32 {
        (self.next_u64() >> 32) as u32
    }

    /// Uniform in `0..n` (`n > 0`). Multiply-shift: no retry loop, bias below n / 2^64.
    pub fn below(&mut self, n: u64) -> u64 {
        assert!(n > 0, "Rng::below(0)");
        ((u128::from(self.next_u64()) * u128::from(n)) >> 64) as u64
    }

    /// Uniform in the inclusive range `lo..=hi` (`lo <= hi`).
    pub fn range_i32(&mut self, lo: i32, hi: i32) -> i32 {
        assert!(lo <= hi, "Rng::range_i32({lo}, {hi})");
        let span = (i64::from(hi) - i64::from(lo) + 1) as u64;
        (i64::from(lo) + self.below(span) as i64) as i32
    }

    /// Uniform in `[0, 1)` with 53 bits of precision.
    pub fn next_f64(&mut self) -> f64 {
        (self.next_u64() >> 11) as f64 * (1.0 / (1u64 << 53) as f64)
    }

    /// Uniform in `[lo, hi)`.
    pub fn range_f64(&mut self, lo: f64, hi: f64) -> f64 {
        lo + (hi - lo) * self.next_f64()
    }

    /// True with probability `p` (`p <= 0` never, `p >= 1` always).
    pub fn chance(&mut self, p: f64) -> bool {
        self.next_f64() < p
    }

    /// A uniformly chosen element, or `None` for an empty slice.
    pub fn pick<'a, T>(&mut self, items: &'a [T]) -> Option<&'a T> {
        if items.is_empty() {
            None
        } else {
            Some(&items[self.below(items.len() as u64) as usize])
        }
    }

    /// Index chosen with probability proportional to `weights[i]` (negative counts as 0).
    /// `None` if no weight is positive.
    pub fn weighted_index(&mut self, weights: &[f64]) -> Option<usize> {
        let total: f64 = weights.iter().map(|w| w.max(0.0)).sum();
        if total <= 0.0 {
            return None;
        }
        let mut x = self.next_f64() * total;
        let mut last = None;
        for (i, w) in weights.iter().enumerate() {
            let w = w.max(0.0);
            if w > 0.0 {
                if x < w {
                    return Some(i);
                }
                x -= w;
                last = Some(i);
            }
        }
        last // only reached through float rounding
    }

    /// Fisher-Yates shuffle.
    pub fn shuffle<T>(&mut self, items: &mut [T]) {
        for i in (1..items.len()).rev() {
            let j = self.below(i as u64 + 1) as usize;
            items.swap(i, j);
        }
    }

    /// A random (version 4, RFC 4122 variant) UUID as a 128-bit number, e.g. for entities.
    pub fn uuid(&mut self) -> u128 {
        let hi = self.next_u64();
        let lo = self.next_u64();
        let v = (u128::from(hi) << 64) | u128::from(lo);
        (v & !(0xf << 76) & !(0x3 << 62)) | (0x4 << 76) | (0x2 << 62)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn root_stream_is_plain_splitmix64() {
        // Published SplitMix64 reference outputs for seed 0 and seed 1234567.
        let mut r = Rng::new(0);
        assert_eq!(r.next_u64(), 0xe220_a839_7b1d_cdaf);
        assert_eq!(r.next_u64(), 0x6e78_9e6a_a1b9_65f4);
        assert_eq!(r.next_u64(), 0x06c4_5d18_8009_454f);
        let mut r = Rng::new(1_234_567);
        assert_eq!(r.next_u64(), 6_457_827_717_110_365_317);
        assert_eq!(r.next_u64(), 3_203_168_211_198_807_973);
        assert_eq!(r.next_u64(), 9_817_491_932_198_370_423);
    }

    #[test]
    fn fork_reference_vectors() {
        // Pinned; also reproduced by an independent Python implementation of the same spec.
        let r = Rng::new(42).fork("map").fork("emberwick").fork("cottage#3");
        assert_eq!(r.key(), 0xd8a2_de20_9fdf_7720);
        let mut r = r;
        assert_eq!(r.next_u64(), 0x95be_b737_b703_8d27);
        assert_eq!(Rng::new(0).fork("").key(), 0x8932_c885_a3fe_960e);
    }

    #[test]
    fn forks_ignore_how_much_the_parent_drew() {
        let a = Rng::new(7);
        let mut b = Rng::new(7);
        for _ in 0..10 {
            b.next_u64();
        }
        assert_eq!(a.fork("x"), b.fork("x"));
    }

    #[test]
    fn forks_with_different_labels_or_order_differ() {
        let r = Rng::new(7);
        assert_ne!(r.fork("a").key(), r.fork("b").key());
        assert_ne!(r.fork("a").fork("b").key(), r.fork("b").fork("a").key());
        assert_ne!(r.fork("ab").fork("c").key(), r.fork("a").fork("bc").key());
        assert_ne!(r.fork("a").key(), r.key());
        assert_eq!(r.fork_path(["a", "b"]), r.fork("a").fork("b"));
    }

    #[test]
    fn range_value_is_stable_per_path() {
        let roll = |seed| Rng::new(seed).fork("map").fork("tower#1").range_i32(1, 100);
        assert_eq!(roll(1), roll(1));
        let values: Vec<i32> = (0..20).map(roll).collect();
        assert!(
            values.iter().any(|&v| v != values[0]),
            "seed changes the roll"
        );
    }

    #[test]
    fn ranges_stay_in_bounds() {
        let mut r = Rng::new(3);
        for _ in 0..1000 {
            let v = r.range_i32(-2, 2);
            assert!((-2..=2).contains(&v));
            let f = r.next_f64();
            assert!((0.0..1.0).contains(&f));
        }
        assert_eq!(r.range_i32(i32::MIN, i32::MIN), i32::MIN);
        // The full i32 range does not overflow.
        r.range_i32(i32::MIN, i32::MAX);
    }

    #[test]
    fn weighted_index_skips_zero_weights() {
        let mut r = Rng::new(9);
        for _ in 0..200 {
            assert_eq!(r.weighted_index(&[0.0, 1.0, 0.0]), Some(1));
        }
        assert_eq!(r.weighted_index(&[0.0, -1.0]), None);
        assert_eq!(r.pick::<u8>(&[]), None);
    }

    #[test]
    fn uuid_has_version_4_bits() {
        let u = Rng::new(1).uuid();
        assert_eq!((u >> 76) & 0xf, 4);
        assert_eq!((u >> 62) & 0x3, 2);
    }

    #[test]
    fn shuffle_is_a_permutation() {
        let mut v: Vec<u32> = (0..50).collect();
        Rng::new(5).shuffle(&mut v);
        let mut sorted = v.clone();
        sorted.sort();
        assert_eq!(sorted, (0..50).collect::<Vec<_>>());
        assert_ne!(v, sorted);
    }
}
