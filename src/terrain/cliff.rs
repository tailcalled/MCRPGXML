//! One cliff for the whole map (docs/TERRAIN.md, "Cliffs"; docs/proposals/tunnel-mouths.md):
//! the crags of the `cliffs` edge's mountains, the foot of the mountain over an underground
//! area (the tunnel mouths are holes in it) and a sea stack's faces all come from these
//! functions, so a cliff looks the same wherever it stands. Each caller gives the cliff's line
//! (how far a column is in front of it), its rim and the level at its foot: the height is a
//! parameter, nothing else.
//!
//! - **The face** ([`height`]): from the rim it drops steeply (here sheer, there a steep slope
//!   of broken rock: 1.5 to 11.5 blocks per block by noise), sticking at **ledges** every 3 to
//!   6 blocks, and flares into a **talus** at the foot (as high as 2.5 to 5 blocks over the foot
//!   at the face, falling 1.6 per block outward; less under a low cliff). `sheer` (0 to 1)
//!   makes it sheer and drops the talus: where layout fixed something at the foot (a tunnel's
//!   portal stands in the face itself).
//! - **The rim crumbles** ([`crumble`]): it breaks down a little, here and there.
//! - **The lip** ([`lip`]): here and there a block or two of the rim juts out over the face.
//! - **Rubble** ([`rubble`]): fallen blocks scattered round the foot, thinning outward.
//! - **Rock where steep** is painting's own rule (`paint.rs`): every steep column is rock.
//!
//! What only one kind of cliff does is its caller's: the sea cuts a notch along a stack's
//! waterline (the sea's work, not the cliff's), and rubble lies in the water there.

use super::grid::{lerp, smoothstep};
use super::noise;

/// Where the cliff is sheerest, its face drops this many blocks per block.
const SHEER: f32 = 11.5;

/// The cliff's height `s` blocks out from its line (`s <= 0`: behind it, the rim at `top`),
/// over ground at `base` at its foot. `key` seeds its noise (the face's steepness and ledges
/// vary along it); `sheer` (0..1) forces a sheer face without a talus. The talus runs on down
/// below `base` (into the sea round a stack): a caller on land keeps the larger of this and
/// the ground.
pub fn height(key: u64, top: f32, base: f32, s: f32, x: i32, z: i32, sheer: f32) -> f32 {
    if s <= 0.0 {
        return top;
    }
    let (fx, fz) = (x as f32, z as f32);
    let n = noise::fbm(key ^ 13, fx, fz, 6.0, 2) * 0.5 + 0.5;
    let steep = lerp(1.5 + 10.0 * n * n, SHEER, sheer);
    let terrace = noise::fbm(key ^ 17, fx, fz, 9.0, 2).max(0.0);
    let drop = s * steep;
    // Ledges: the drop sticks at a few heights for a while.
    let step = 3.0 + 3.0 * terrace;
    let k = (drop / step).floor();
    let ledged = k * step + (drop - k * step).min(step * (1.0 - terrace));
    let face = top - ledged;
    // The talus: fallen rock piled against the foot (a low cliff sheds less).
    let pile = (2.5 + 2.5 * n) * smoothstep(0.0, 10.0, top - base) * (1.0 - sheer);
    let foot = base + pile - 1.6 * s;
    face.max(foot).min(top)
}

/// How far the rim has crumbled `s` blocks from the cliff's line (up to 2.5 blocks, at and
/// just in front of the line, none a block behind it).
pub fn crumble(key: u64, x: i32, z: i32, s: f32) -> f32 {
    let n = noise::fbm(key ^ 5, x as f32, z as f32, 4.0, 2).max(0.0);
    2.5 * n * smoothstep(-0.9, 0.5, s)
}

/// The lip: a column just in front of the cliff's line (`s` out, 0.3 to 1.3), whose ground
/// at `h` lies more than 3 below the rim at `rim`, here and there gets the rim's top block
/// jutting out over it, sometimes the one under it too. Pushes the blocks onto `out`.
pub fn lip(key: u64, x: i32, z: i32, s: f32, h: i32, rim: i32, out: &mut Vec<(i32, i32, i32)>) {
    if !(0.3..=1.3).contains(&s) || h >= rim - 3 {
        return;
    }
    if noise::unit(key, x, z) < 0.3 {
        out.push((x, rim, z));
        if noise::unit(key ^ 1, x, z) < 0.4 {
            out.push((x, rim - 1, z));
        }
    }
}

/// Rubble: whether a fallen block lies at a column `s` out from the cliff's line (thinning
/// out to 7 blocks), and how big it is (0 to 2: a single block to a small heap).
pub fn rubble(key: u64, x: i32, z: i32, s: f32) -> Option<i32> {
    (s > 1.0 && noise::unit(key, x, z) < 0.16 * (1.0 - s / 7.0))
        .then(|| (noise::hash(key, x, z) % 3) as i32)
}
