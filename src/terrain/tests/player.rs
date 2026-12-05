//! A careful player for tests, on the real blocks: unlike [`super::walk`], which errs towards reaching
//! too much, this one errs towards too little, so "can get there" and "can get back" hold in the game. It
//! steps and jumps one block up (a fence is one and a half), falls any height, needs the room for its body (1.8),
//! wades on the bed, floats at the surface of deeper water, gets out of either onto what is half a block
//! above the surface's block at most ([`out_of_water`] works that out), and climbs ladders.
//!
//! Heights are in half blocks.

use std::collections::VecDeque;

use crate::terrain::walk;
use crate::world::{BlockPos, World};

/// Places to stand: a column and the feet there, in half blocks.
pub type Place = (i32, i32, i32);

pub struct Player {
    min: (i32, i32),
    size: (i32, i32),
    y0: i32,
    high: i32,
    /// Per column and half block from `y0`: it stops a body.
    full: Vec<bool>,
    /// Per column: where feet can be, and which of them are on a ladder.
    feet: Vec<Vec<(i32, bool)>>,
    /// Per column and block from `y0`: it holds water.
    wet: Vec<bool>,
}

/// What a block takes up of its cell, in half blocks from its bottom.
fn shape(world: &World, p: BlockPos) -> (i32, i32) {
    let s = world.block_state(world.get_block(p));
    let id = s.id().trim_start_matches("minecraft:");
    let is = |k: &str, v: &str| s.properties().iter().any(|(a, b)| a == k && b == v);
    let soft = [
        "dead_bush",
        "seagrass",
        "ladder",
        "cobweb",
        "blue_orchid",
        "lily_of_the_valley",
        "light",
        "brown_mushroom",
        "red_mushroom",
    ];
    if !walk::solid(id) || soft.contains(&id) || id.starts_with("potted_") {
        (0, 0)
    } else if id.ends_with("_fence") || id.ends_with("_wall") {
        (0, 3)
    } else if id.ends_with("_slab") && is("type", "top") {
        (1, 2)
    } else if id.ends_with("_slab") && !is("type", "double")
        || id.ends_with("_bed")
        || id.ends_with("campfire")
    {
        (0, 1)
    } else {
        (0, 2)
    }
}

impl Player {
    /// The land between two corners, from `y0` up to `y1`.
    pub fn new(world: &World, min: (i32, i32), max: (i32, i32), (y0, y1): (i32, i32)) -> Player {
        let size = (max.0 - min.0 + 1, max.1 - min.1 + 1);
        let high = 2 * (y1 - y0);
        let n = (size.0 * size.1) as usize;
        let mut p = Player {
            min,
            size,
            y0,
            high,
            full: vec![false; n * high as usize],
            feet: vec![Vec::new(); n],
            wet: vec![false; n * (y1 - y0) as usize],
        };
        for i in 0..n {
            let (x, z) = p.xz(i);
            let id = |y: i32| {
                let b = world.block_state(world.get_block(BlockPos::new(x, y, z)));
                b.id().trim_start_matches("minecraft:").to_string()
            };
            for y in y0..y1 {
                // (Seagrass is water with something in it.)
                p.wet[i * (y1 - y0) as usize + (y - y0) as usize] =
                    matches!(id(y).as_str(), "water" | "seagrass");
                let (a, b) = shape(world, BlockPos::new(x, y, z));
                for h in a..b {
                    let k = 2 * (y - y0) + h;
                    if k < high {
                        p.full[i * high as usize + k as usize] = true;
                    }
                }
            }
            for k in 1..high - 4 {
                let f = 2 * y0 + k;
                let y = f.div_euclid(2);
                let ladder = f % 2 == 0 && id(y) == "ladder";
                // Afloat: the surface's block is water, and so is the one below.
                let afloat =
                    f % 2 == 0 && id(y) == "water" && id(y + 1) != "water" && id(y - 1) == "water";
                if (p.is_full(i, f - 1) || ladder || afloat) && p.fits(i, f) {
                    p.feet[i].push((f, ladder));
                }
            }
        }
        p
    }

    fn xz(&self, i: usize) -> (i32, i32) {
        let i = i as i32;
        (self.min.0 + i % self.size.0, self.min.1 + i / self.size.0)
    }

    fn idx(&self, x: i32, z: i32) -> Option<usize> {
        let (a, b) = (x - self.min.0, z - self.min.1);
        let inside = (0..self.size.0).contains(&a) && (0..self.size.1).contains(&b);
        inside.then_some((b * self.size.0 + a) as usize)
    }

    fn is_full(&self, i: usize, f: i32) -> bool {
        let k = f - 2 * self.y0;
        k < 0 || k < self.high && self.full[i * self.high as usize + k as usize]
    }

    /// Room for a body with its feet at `f`.
    fn fits(&self, i: usize, f: i32) -> bool {
        (f..f + 4).all(|h| !self.is_full(i, h))
    }

    /// The lowest place to stand on a column.
    pub fn lowest(&self, x: i32, z: i32) -> Option<Place> {
        let i = self.idx(x, z)?;
        self.feet[i].first().map(|f| (x, f.0, z))
    }

    /// The places within `r` columns and a block and a half up or down of a block.
    pub fn near(&self, p: BlockPos, r: i32) -> Vec<Place> {
        let mut out = Vec::new();
        for z in p.z - r..=p.z + r {
            for x in p.x - r..=p.x + r {
                let Some(i) = self.idx(x, z) else { continue };
                let close = self.feet[i].iter().filter(|f| (f.0 - 2 * p.y).abs() <= 3);
                out.extend(close.map(|f| (x, f.0, z)));
            }
        }
        out
    }

    /// Whether feet at `f` on a column are at the bottom of the topmost block of water.
    fn in_water(&self, i: usize, f: i32) -> bool {
        let wet = |y: i32| self.wet[i * self.high as usize / 2 + (y - self.y0) as usize];
        f % 2 == 0 && wet(f.div_euclid(2)) && !wet(f.div_euclid(2) + 1)
    }

    /// How high the ground is on a column, for feet from `lo` to `hi`.
    pub fn top(&self, x: i32, z: i32, lo: i32, hi: i32) -> Option<i32> {
        let i = self.idx(x, z)?;
        let mut there = self.feet[i].iter().map(|f| f.0);
        there.rfind(|f| (lo..=hi).contains(f))
    }

    /// Where a player at `(i, f)` can go in one move.
    fn moves(&self, i: usize, (f, ladder): (i32, bool)) -> Vec<(usize, i32)> {
        let (x, z) = self.xz(i);
        let mut out = Vec::new();
        for &(g, l) in &self.feet[i] {
            let swims = (f.min(g).div_euclid(2)..=f.max(g).div_euclid(2))
                .all(|y| self.wet[i * self.high as usize / 2 + (y - self.y0) as usize]);
            if g != f && (swims || (ladder || l) && (g - f).abs() <= 2) {
                out.push((i, g));
            }
        }
        for (dx, dz) in [(1, 0), (-1, 0), (0, 1), (0, -1)] {
            let Some(j) = self.idx(x + dx, z + dz) else {
                continue;
            };
            for &(g, _) in &self.feet[j] {
                let up = g.max(f);
                let way = |k: usize, from: i32| (from..up + 4).all(|h| !self.is_full(k, h));
                // (At the water's surface, or wading a block below it.)
                let high = if self.in_water(i, f) { 3 } else { 2 };
                if g <= f + high && way(i, f) && way(j, g) {
                    out.push((j, g));
                }
            }
        }
        out
    }

    /// Every place, in an order, with the moves between them, forwards or `back`.
    fn graph(&self, back: bool) -> (Vec<Place>, Vec<Vec<usize>>) {
        let mut at = std::collections::BTreeMap::new();
        let mut places = Vec::new();
        for (i, fs) in self.feet.iter().enumerate() {
            let (x, z) = self.xz(i);
            for &(f, _) in fs {
                at.insert((i, f), places.len());
                places.push((x, f, z));
            }
        }
        let mut next = vec![Vec::new(); places.len()];
        for (i, fs) in self.feet.iter().enumerate() {
            for &f in fs {
                let a = at[&(i, f.0)];
                for to in self.moves(i, f) {
                    let b = at[&to];
                    if back {
                        next[b].push(a);
                    } else {
                        next[a].push(b);
                    }
                }
            }
        }
        (places, next)
    }

    /// The places reached from `from` over places where `on` holds only.
    pub fn far_within(
        &self,
        from: &[Place],
        on: &dyn Fn(&Place) -> bool,
    ) -> std::collections::BTreeSet<Place> {
        let mut seen: std::collections::BTreeSet<Place> = from.iter().copied().collect();
        let mut todo: Vec<Place> = from.to_vec();
        while let Some((x, f, z)) = todo.pop() {
            let Some(i) = self.idx(x, z) else { continue };
            let ladder = self.feet[i].contains(&(f, true));
            for (j, g) in self.moves(i, (f, ladder)) {
                let (a, b) = self.xz(j);
                let q = (a, g, b);
                if on(&q) && seen.insert(q) {
                    todo.push(q);
                }
            }
        }
        seen
    }

    /// How many moves every place is from the nearest of `from` (or, `back`, how many it takes to get
    /// from it to one of them).
    pub fn far(&self, from: &[Place], back: bool) -> std::collections::BTreeMap<Place, usize> {
        let from: std::collections::BTreeSet<&Place> = from.iter().collect();
        let (places, next) = self.graph(back);
        let mut dist = vec![usize::MAX; places.len()];
        let mut queue = VecDeque::new();
        for (a, p) in places.iter().enumerate() {
            if from.contains(p) {
                dist[a] = 0;
                queue.push_back(a);
            }
        }
        while let Some(a) = queue.pop_front() {
            for &b in &next[a] {
                if dist[b] == usize::MAX {
                    dist[b] = dist[a] + 1;
                    queue.push_back(b);
                }
            }
        }
        places
            .into_iter()
            .zip(dist)
            .filter(|(_, d)| *d != usize::MAX)
            .collect()
    }
}

/// Whether somebody in water gets onto something `top` blocks above the bottom of the water's topmost
/// block, by pushing against it with the jump key held: the game's own movement, tick by tick (26.3's
/// `LivingEntity.travelInWater`, `jumpInLiquid`, `jumpOutOfFluid`). `depth` is how deep the water is, `gap`
/// how far away they set out, `y` how high their feet are then and `vy` how fast they rise.
pub fn out_of_water(top: f64, depth: i32, gap: f64, y: f64, vy: f64) -> bool {
    const SURFACE: f64 = 8.0 / 9.0;
    let bed = f64::from(1 - depth);
    let (mut x, mut y, mut vx, mut vy) = (-gap, y.max(bed), 0.0f64, vy);
    let mut on_ground = y <= bed;
    for _ in 0..200 {
        let deep = SURFACE - y;
        if deep > 0.4 || deep > 0.0 && !on_ground {
            vy += 0.04;
        } else if on_ground {
            vy = 0.42;
        }
        vx += 0.02 * 0.98;
        let was = y;
        y = (y + vy).max(bed);
        on_ground = vy < 0.0 && y <= bed;
        // Against it, or above it and over its edge.
        let against = x + vx > 0.0 && y < top;
        if !against && x + vx > 0.0 {
            return true;
        }
        if on_ground && against && top - y <= 0.6 {
            return true;
        }
        x = if against { 0.0 } else { x + vx };
        if against {
            vx = 0.0;
        }
        if on_ground {
            vy = 0.0;
        }
        if deep > 0.0 {
            vx *= 0.8;
            vy = vy * 0.8 - 0.005;
            // Where there is no water 0.6 further up, the edge pushes them out.
            if against && was + 0.6 + vy >= 1.0 {
                vy = 0.3;
            }
        } else {
            vx *= 0.91;
            vy = (vy - 0.08) * 0.98;
        }
    }
    false
}

#[test]
fn one_gets_out_of_the_water_half_a_block_up_and_no_higher() {
    for depth in 1..5 {
        for gap in 0..20 {
            for from in 0..20 {
                let (gap, y) = (f64::from(gap) * 0.05, f64::from(from) * 0.05);
                for vy in [-0.3, -0.1, 0.0, 0.1, 0.2] {
                    let onto = |top: f64| out_of_water(top, depth, gap, y, vy);
                    let what = format!("{depth} deep, {gap} away, feet at {y}, rising {vy}");
                    assert!(onto(1.0) && onto(1.5), "{what}");
                    assert!(!onto(2.0), "{what}");
                }
            }
        }
    }
}
