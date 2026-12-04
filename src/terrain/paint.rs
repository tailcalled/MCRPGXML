//! Painting the shaped terrain into the world: rock and soil by fields, water, the road,
//! biomes, plants and trees, and the forest barrier.
//!
//! Surface materials come from fields, not from areas: steep columns are rock (a mix of stone,
//! andesite and tuff), columns near water are sand or gravel (mud in a marsh), high ground is
//! stone and then snow, and everything else is the biome's soil: grass on dirt, with patches.
//! Biomes are written per 4x4 column cell, blended between areas along the route with a
//! dithered, blotchy edge.
//!
//! Plants and trees keep off the road and site footprints but grow right up to them. Where an
//! area's `edge` is forest, the barrier band is undergrowth and trunks too high to climb (no
//! column lower than four blocks above the ground), and the scenery behind it is dense forest.

use crate::version::registries::RegistryKind;
use crate::version::{climate, families};
use crate::world::{BlockBox, BlockId, BlockPos, World, WorldError};

use super::features::{Edge, SEA_LEVEL};
use super::grid::{Grid, smoothstep};
use super::noise;
use super::shape::{BAND_WIDTH, NO_WATER, Shaped, WaterKind};

/// Leaves never decay (no log within reach is needed).
const LEAVES: [&str; 4] = ["oak", "birch", "spruce", "dark_oak"];

/// Interned blocks used while painting.
struct Blocks {
    stone: BlockId,
    andesite: BlockId,
    tuff: BlockId,
    dirt: BlockId,
    coarse: BlockId,
    grass: BlockId,
    podzol: BlockId,
    sand: BlockId,
    sandstone: BlockId,
    gravel: BlockId,
    mud: BlockId,
    clay: BlockId,
    moss: BlockId,
    snow: BlockId,
    water: BlockId,
    falling: BlockId,
    lip: BlockId,
    planks: BlockId,
    fence: BlockId,
    short_grass: BlockId,
    fern: BlockId,
    lily: BlockId,
    reed: BlockId,
    fireflies: BlockId,
    /// Roots standing in water, and a dead trunk (upright, along x, along z).
    roots: BlockId,
    dead: [BlockId; 3],
    seagrass: BlockId,
    flowers: Vec<BlockId>,
    logs: Vec<BlockId>,
    leaves: Vec<BlockId>,
    vines: [BlockId; 4],
}

impl Blocks {
    fn new(world: &mut World) -> Result<Blocks, WorldError> {
        let mut b = |s: &str| world.block_str(s);
        Ok(Blocks {
            stone: b("stone")?,
            andesite: b("andesite")?,
            tuff: b("tuff")?,
            dirt: b("dirt")?,
            coarse: b("coarse_dirt")?,
            grass: b("grass_block[snowy=false]")?,
            podzol: b("podzol[snowy=false]")?,
            sand: b("sand")?,
            sandstone: b("sandstone")?,
            gravel: b("gravel")?,
            mud: b("mud")?,
            clay: b("clay")?,
            moss: b("moss_block")?,
            snow: b("snow_block")?,
            water: b("water[level=0]")?,
            falling: b("water[level=8]")?,
            lip: b("water[level=1]")?,
            planks: b("spruce_planks")?,
            fence: b("spruce_fence")?,
            short_grass: b("short_grass")?,
            fern: b("fern")?,
            lily: b("lily_pad")?,
            reed: b("sugar_cane")?,
            fireflies: b("firefly_bush")?,
            roots: b("mangrove_roots[waterlogged=true]")?,
            dead: [
                b("dark_oak_log[axis=y]")?,
                b("dark_oak_log[axis=x]")?,
                b("dark_oak_log[axis=z]")?,
            ],
            seagrass: b("seagrass")?,
            flowers: [
                "dandelion",
                "poppy",
                "azure_bluet",
                "oxeye_daisy",
                "cornflower",
            ]
            .iter()
            .map(|f| b(f))
            .collect::<Result<_, _>>()?,
            logs: LEAVES
                .iter()
                .map(|t| b(&format!("{t}_log[axis=y]")))
                .collect::<Result<_, _>>()?,
            leaves: LEAVES
                .iter()
                .map(|t| b(&format!("{t}_leaves[persistent=true]")))
                .collect::<Result<_, _>>()?,
            vines: [
                b("vine[north=true]")?,
                b("vine[south=true]")?,
                b("vine[east=true]")?,
                b("vine[west=true]")?,
            ],
        })
    }
}

/// The kind of tree a biome grows (an index into [`LEAVES`]), and how densely (trees per
/// 4x4 cell), inside the playable strip.
fn trees_of(biome: &str) -> (usize, f32) {
    match biome {
        "swamp" | "mangrove_swamp" => (0, 0.10),
        "forest" | "flower_forest" => (1, 0.30),
        "dark_forest" => (3, 0.40),
        "taiga" | "snowy_taiga" | "old_growth_spruce_taiga" | "grove" => (2, 0.25),
        "meadow" => (1, 0.03),
        "plains" | "sunflower_plains" => (0, 0.05),
        "stony_shore" | "beach" | "desert" | "badlands" | "stony_peaks" => (0, 0.0),
        _ => (0, 0.06),
    }
}

/// How far (as a fraction of the connecting road) the switch between two areas' roads
/// is dithered round the middle.
const ROAD_DITHER: f32 = 0.2;

/// Whose road a road column is (an index into `areas`): its own area's; on the
/// connecting road between two areas, each area's for its half, the switch at the middle
/// dithered over a few blocks.
pub fn road_area(s: &Shaped, i: usize) -> u8 {
    let (x, z) = s.surface.xz(i);
    road_half(s.area_blend.v[i], s.seed, x, z)
}

/// [`road_area`] for a column at `(x, z)` with its blend (`a`, `b`, `t`: `t` from 0 at the
/// end of `a` to 1 at the start of `b`).
fn road_half((a, b, t): (u8, u8, f32), seed: u64, x: i32, z: i32) -> u8 {
    if a == b {
        return a;
    }
    let jitter = (noise::unit(noise::sub(seed, "road_half"), x, z) - 0.5) * ROAD_DITHER;
    if t + jitter >= 0.5 { b } else { a }
}

/// The biome a column gets: its area's, blended toward the next one along the route.
pub fn biome_at(s: &Shaped, i: usize) -> &str {
    let (a, b, t) = s.area_blend.v[i];
    let (x, z) = s.surface.xz(i);
    let n = noise::fbm(noise::sub(s.seed, "biome"), x as f32, z as f32, 20.0, 2) * 0.3;
    let pick = if t + n > 0.5 { b } else { a };
    let base = s
        .areas
        .get(pick as usize)
        .map_or("plains", |a| a.biome.as_str());
    if s.water_kind.v[i] == WaterKind::Sea && s.strip.v[i] > s.band_start.v[i] {
        "ocean"
    } else {
        base
    }
}

fn edge_of(s: &Shaped, i: usize) -> Edge {
    super::shape::edge_of(&s.edges.v[i])
}

/// How steep the land is around a column, smoothed over a 5x5 square: the height range
/// there over its width (about the gradient, in blocks per block).
pub fn steepness(surface: &Grid<i32>, x: i32, z: i32) -> f32 {
    let (mut lo, mut hi) = (i32::MAX, i32::MIN);
    for dz in [-2, 0, 2] {
        for dx in [-2, 0, 2] {
            let h = surface.at(x + dx, z + dz);
            lo = lo.min(h);
            hi = hi.max(h);
        }
    }
    (hi - lo) as f32 / 4.0
}

/// The steepest drop or rise to a neighbour, in blocks.
pub fn slope(surface: &Grid<i32>, i: usize) -> i32 {
    let h = surface.v[i];
    surface
        .neighbours(i)
        .map(|j| (surface.v[j] - h).abs())
        .max()
        .unwrap_or(0)
}

/// The `kind` (`slab`, `stairs`) of a full block (`spruce_planks` -> `spruce_slab`,
/// `stone_bricks` -> `stone_brick_stairs`), if the game has one: `version::families`' rule,
/// then a plain guess at the name (`bricks` -> `brick_slab`).
fn shaped_like(block: &str, kind: &str) -> Option<String> {
    let id = families::base(block);
    let known = match kind {
        "slab" => families::slab_of(id),
        "stairs" => families::stairs_of(id),
        _ => None,
    };
    if known.is_some() {
        return known;
    }
    let candidates = [
        format!("{id}_{kind}"),
        format!("{}_{kind}", id.trim_end_matches('s')),
        format!("{}_{kind}", id.trim_end_matches("_planks")),
    ];
    candidates
        .into_iter()
        .find(|c| RegistryKind::Block.contains(c))
}

/// Paints the terrain into `world`, with the blocks its roads are drawn with (`roads`,
/// [`crate::roads`]): on the finished ground, before plants and the barrier fallback.
pub fn paint(
    s: &Shaped,
    world: &mut World,
    roads: &crate::layout::ground::RoadBlocks,
) -> Result<(), WorldError> {
    let b = Blocks::new(world)?;
    let g = &s.surface;
    let (w, d) = (g.w, g.d);
    let lowest = g.v.iter().copied().min().unwrap_or(SEA_LEVEL);
    let floor = (lowest - 6).max(world.min_y());
    let k = |label: &str| noise::sub(s.seed, label);
    let (k_rock, k_patch, k_plant, k_tree) = (k("rock"), k("patch"), k("plant"), k("tree"));

    // Rock under everything, a chunk-sized box at a time.
    let cw = w.div_ceil(16);
    let mut chunk_low = vec![i32::MAX; cw * d.div_ceil(16)];
    for cz in (0..d).step_by(16) {
        for cx in (0..w).step_by(16) {
            let mut low = i32::MAX;
            for z in cz..(cz + 16).min(d) {
                for x in cx..(cx + 16).min(w) {
                    low = low.min(g.v[z * w + x]);
                }
            }
            chunk_low[(cz / 16) * cw + cx / 16] = low - 4;
            let (x0, z0) = g.xz(cz * w + cx);
            let (x1, z1) = g.xz(((cz + 16).min(d) - 1) * w + (cx + 16).min(w) - 1);
            if low - 4 >= floor {
                world.fill(
                    BlockBox::new(BlockPos::new(x0, floor, z0), BlockPos::new(x1, low - 4, z1)),
                    b.stone,
                )?;
            }
        }
    }

    // Bridges to sea stacks, per area: deck, rails, supports (palette roles).
    let bridge_blocks: Vec<(BlockId, BlockId, BlockId)> = s
        .areas
        .iter()
        .map(|a| {
            let mut get = |id: &str, or: BlockId| world.block_str(id).unwrap_or(or);
            (
                get(&a.deck_block, b.planks),
                get(&a.rail_block, b.fence),
                get(&a.support_block, b.planks),
            )
        })
        .collect();
    let bridge_of = |i: usize| {
        let (a, _, _) = s.area_blend.v[i];
        bridge_blocks
            .get(a as usize)
            .copied()
            .unwrap_or((b.planks, b.fence, b.planks))
    };
    // A climbing bridge's steps, per area: the deck's slab and its stairs facing south,
    // north, east and west (the deck block itself where it has no such shapes).
    let step_blocks: Vec<[BlockId; 5]> = s
        .areas
        .iter()
        .zip(&bridge_blocks)
        .map(|(a, &(deck, _, _))| {
            let mut get = |kind: &str, props: &str| match shaped_like(&a.deck_block, kind) {
                Some(id) => world.block_str(&format!("{id}{props}")).unwrap_or(deck),
                None => deck,
            };
            [
                get("slab", "[type=bottom]"),
                get("stairs", "[facing=south,half=bottom]"),
                get("stairs", "[facing=north,half=bottom]"),
                get("stairs", "[facing=east,half=bottom]"),
                get("stairs", "[facing=west,half=bottom]"),
            ]
        })
        .collect();
    let step_of = |i: usize, step: u8| -> Option<BlockId> {
        let (a, _, _) = s.area_blend.v[i];
        let k = usize::from(step).checked_sub(1)?;
        step_blocks.get(a as usize).and_then(|v| v.get(k)).copied()
    };
    let barrier = world.block_str("barrier")?;

    for i in 0..w * d {
        let (x, z) = g.xz(i);
        let (fx, fz) = (x as f32, z as f32);
        let top = g.v[i];
        let water = s.water.v[i];
        let kind = s.water_kind.v[i];
        let st = slope(g, i);
        let steep = steepness(g, x, z);
        let biome = biome_at(s, i);
        let rockn = noise::fbm(k_rock, fx, fz, 7.0, 2);
        let patch = noise::fbm(k_patch, fx, fz, 9.0, 3);
        let near_water = if water == NO_WATER {
            let mut best = NO_WATER;
            for dz in -2..=2 {
                for dx in -2..=2 {
                    if let Some(j) = s.water.idx(x + dx, z + dz) {
                        best = best.max(s.water.v[j]);
                    }
                }
            }
            best
        } else {
            NO_WATER
        };
        let rock = if rockn > 0.35 {
            b.tuff
        } else if rockn < -0.3 {
            b.andesite
        } else {
            b.stone
        };
        let (surface, under) = if water != NO_WATER {
            let bed = match kind {
                WaterKind::Marsh => {
                    if patch > 0.0 {
                        b.mud
                    } else {
                        b.clay
                    }
                }
                WaterKind::River => {
                    if patch > 0.2 {
                        b.sand
                    } else {
                        b.gravel
                    }
                }
                // Tidal flats on a stony shore: gravel like the shore round them (v5's sand
                // stood out against it), with stones and clay.
                _ if s.flats.v[i] && biome == "stony_shore" => {
                    if patch > 0.5 {
                        b.clay
                    } else if patch < -0.45 {
                        b.stone
                    } else {
                        b.gravel
                    }
                }
                // Tidal flats: sand with patches of mud and clay, so the bed shows through
                // the one block of water.
                _ if s.flats.v[i] => {
                    if patch > 0.4 {
                        b.mud
                    } else if patch < -0.5 {
                        b.clay
                    } else {
                        b.sand
                    }
                }
                _ if biome == "stony_shore" => {
                    if patch > -0.2 {
                        b.gravel
                    } else {
                        b.stone
                    }
                }
                _ => {
                    if patch > 0.45 {
                        b.gravel
                    } else {
                        b.sand
                    }
                }
            };
            (bed, if bed == b.sand { b.sandstone } else { b.dirt })
        } else if (st >= 3 || steep + 0.3 * patch > 1.3)
            && !(near_water != NO_WATER
                && top <= near_water + 2
                && near_kind(s, x, z) != WaterKind::Sea)
        {
            // Rock where the land is steep; but the banks of rivers, lakes and pools stay soft
            // (their beds below make them look steep).

            (rock, rock)
        } else if s.flats.v[i] && top <= SEA_LEVEL + 1 {
            // A bar breaking the flats' surface: wet sand and mud (shingle on a stony shore).
            if biome == "stony_shore" {
                (if patch > 0.3 { b.stone } else { b.gravel }, b.stone)
            } else {
                (if patch > 0.25 { b.mud } else { b.sand }, b.sandstone)
            }
        } else if top > SEA_LEVEL + 70 {
            (b.snow, b.stone)
        } else if top > SEA_LEVEL + 52 {
            (rock, rock)
        } else if near_water != NO_WATER && top <= near_water + 2 {
            match biome {
                "swamp" | "mangrove_swamp" => (
                    if patch > 0.3 {
                        b.mud
                    } else if patch < -0.4 {
                        b.moss
                    } else {
                        b.grass
                    },
                    b.dirt,
                ),
                "stony_shore" => (if patch > 0.0 { b.gravel } else { b.stone }, b.stone),
                _ if near_kind(s, x, z) == WaterKind::River => {
                    let bank = if patch > 0.35 {
                        b.gravel
                    } else if patch < -0.35 {
                        b.coarse
                    } else {
                        b.grass
                    };
                    (bank, b.dirt)
                }
                _ if near_kind(s, x, z) == WaterKind::Marsh => {
                    (if patch > 0.2 { b.mud } else { b.grass }, b.dirt)
                }
                _ => (b.sand, b.sandstone),
            }
        } else {
            match biome {
                "stony_shore" | "stony_peaks" => {
                    if patch > 0.35 {
                        (b.gravel, b.stone)
                    } else if patch > 0.1 {
                        (rock, rock)
                    } else if patch > -0.05 {
                        (b.coarse, b.dirt)
                    } else {
                        (b.grass, b.dirt)
                    }
                }
                "desert" | "beach" => (b.sand, b.sandstone),
                "swamp" | "mangrove_swamp" => {
                    if patch > 0.45 {
                        (b.mud, b.dirt)
                    } else if patch < -0.5 {
                        (b.moss, b.dirt)
                    } else {
                        (b.grass, b.dirt)
                    }
                }
                _ if steep + 0.3 * patch > 0.95 => (b.coarse, b.dirt),
                _ if edge_of(s, i) == Edge::Forest
                    && s.strip.v[i] > s.band_start.v[i]
                    && patch > 0.1 =>
                {
                    (b.podzol, b.dirt)
                }
                _ => {
                    if patch > 0.6 {
                        (b.coarse, b.dirt)
                    } else {
                        (b.grass, b.dirt)
                    }
                }
            }
        };
        // Under a road, soil: whatever it is paved with.
        let on_road = s.road.v[i] == 1 && s.deck.v[i] == NO_WATER;
        let under = if on_road { b.dirt } else { under };
        // The column: rock, then three layers of subsoil, then the surface.
        let low = chunk_low[((i / w) / 16) * cw + (i % w) / 16];
        if low < top - 4 {
            world.fill(
                BlockBox::new(BlockPos::new(x, low + 1, z), BlockPos::new(x, top - 4, z)),
                b.stone,
            )?;
        }
        world.fill(
            BlockBox::new(
                BlockPos::new(x, (top - 3).max(floor), z),
                BlockPos::new(x, top - 1, z),
            ),
            under,
        )?;
        world.set_block(BlockPos::new(x, top, z), surface)?;
        if water != NO_WATER && water > top {
            world.fill(
                BlockBox::new(BlockPos::new(x, top + 1, z), BlockPos::new(x, water, z)),
                b.water,
            )?;
            // A fall from the higher pool beside: falling water, flowing water on top.
            let f = s.fall.v[i];
            if f != NO_WATER && f > water {
                if f - 1 > water {
                    world.fill(
                        BlockBox::new(BlockPos::new(x, water + 1, z), BlockPos::new(x, f - 1, z)),
                        b.falling,
                    )?;
                }
                world.set_block(BlockPos::new(x, f, z), b.lip)?;
            }
        }
        if s.deck.v[i] != NO_WATER && !s.own_bridge.v[i] && !s.on_posts.v[i] {
            let y = s.deck.v[i];
            let (deck, rail, _) = bridge_of(i);
            match s.deck_step.v[i] {
                super::shape::STEP_FLAT => world.set_block(BlockPos::new(x, y, z), deck)?,
                super::shape::STEP_SLAB => {
                    world.set_block(BlockPos::new(x, y, z), deck)?;
                    let slab = step_of(i, super::shape::STEP_SLAB).unwrap_or(deck);
                    world.set_block(BlockPos::new(x, y + 1, z), slab)?;
                }
                st => {
                    let stair = step_of(i, st).unwrap_or(deck);
                    world.set_block(BlockPos::new(x, y, z), stair)?;
                }
            }
            if s.road.v[i] != 1 {
                world.set_block(BlockPos::new(x, y + 1, z), rail)?;
            }
        }
        if s.arch.v[i] != NO_WATER && s.deck.v[i] != NO_WATER && s.arch.v[i] < s.deck.v[i] {
            let (_, _, support) = bridge_of(i);
            world.fill(
                BlockBox::new(
                    BlockPos::new(x, s.arch.v[i], z),
                    BlockPos::new(x, s.deck.v[i] - 1, z),
                ),
                support,
            )?;
        }
        if s.posts.v[i] != NO_WATER && s.posts.v[i] > top {
            let (_, _, support) = bridge_of(i);
            world.fill(
                BlockBox::new(
                    BlockPos::new(x, top + 1, z),
                    BlockPos::new(x, s.posts.v[i], z),
                ),
                support,
            )?;
        }
        if s.barrier.v[i] != NO_WATER && s.barrier.v[i] > top {
            world.fill(
                BlockBox::new(
                    BlockPos::new(x, top + 1, z),
                    BlockPos::new(x, s.barrier.v[i], z),
                ),
                barrier,
            )?;
        }
    }
    // Underground: tunnels, rooms and passages carved out of the mountain.
    carve(s, world, &b)?;
    // The roads; what they have of fences and walls joins the blocks beside it.
    for (p, state) in roads {
        let id = world.block(state);
        world.set_block(*p, id)?;
    }
    for (p, _) in roads {
        join(world, *p)?;
    }
    // Bridge rails join each other and the solid blocks beside them.
    for i in 0..w * d {
        if s.deck.v[i] != NO_WATER && s.road.v[i] != 1 && !s.own_bridge.v[i] && !s.on_posts.v[i] {
            let (x, z) = g.xz(i);
            join(world, BlockPos::new(x, s.deck.v[i] + 1, z))?;
        }
    }
    // Rock jutting out from under a sea stack's lip.
    for &(x, y, z) in &s.overhang {
        if world.get_block(BlockPos::new(x, y, z)) == BlockId::AIR {
            world.set_block(BlockPos::new(x, y, z), b.stone)?;
        }
    }

    // Plants, trees, and the forest barrier.
    let mut trees: Vec<(i32, i32, usize, u64)> = Vec::new();
    for i in 0..w * d {
        let (x, z) = g.xz(i);
        let top = g.v[i];
        let ds = s.strip.v[i];
        let d0 = s.band_start.v[i];
        let land = s.water.v[i] == NO_WATER && s.road.v[i] == 0 && s.deck.v[i] == NO_WATER;
        // Seagrass on the flats, where the water is a block deep (it holds water itself).
        if s.flats.v[i]
            && s.water.v[i] == top + 1
            && s.fall.v[i] == NO_WATER
            && world.get_block(BlockPos::new(x, top + 1, z)) == b.water
            && noise::fbm(k_plant ^ 0x5ea, x as f32, z as f32, 5.0, 2) > 0.15
            && noise::unit(k_plant, x, z) < 0.6
        {
            world.set_block(BlockPos::new(x, top + 1, z), b.seagrass)?;
            continue;
        }
        if s.water.v[i] != NO_WATER && s.water_kind.v[i] == WaterKind::Marsh {
            marsh_water(s, world, &b, i, k_plant)?;
            continue;
        }
        if !land || s.occupied.v[i] || s.barrier.v[i] != NO_WATER {
            continue;
        }
        let forest_edge = edge_of(s, i) == Edge::Forest;
        if s.wall.v[i] != NO_WATER {
            forest_wall(world, &b, s, x, top, s.wall.v[i], z)?;
            continue;
        }
        // Trees: one candidate per 4x4 cell, jittered.
        if (x - g.x0) % 4 == 0 && (z - g.z0) % 4 == 0 {
            let h = noise::hash(k_tree, x, z);
            let (jx, jz) = ((h & 3) as i32, ((h >> 2) & 3) as i32);
            let (tx, tz) = (x + jx, z + jz);
            if let Some(t) = g.idx(tx, tz) {
                let biome = biome_at(s, t);
                let (kind, mut p) = trees_of(biome);
                let wild = s.strip.v[t] > s.band_start.v[t] + BAND_WIDTH;
                let mut kind = kind;
                if wild {
                    if edge_of(s, t) == Edge::Forest {
                        p = 0.6;
                        kind = if noise::unit(k_tree ^ 1, tx, tz) < 0.3 {
                            3
                        } else {
                            kind.max(1)
                        };
                    } else {
                        p = if g.v[t] < SEA_LEVEL + 50 { 0.12 } else { 0.0 };
                        kind = 2;
                    }
                }
                // Trees stand in groves and clumps, with clearings between.
                let grove = smoothstep(
                    -0.35,
                    0.35,
                    noise::fbm(k_tree ^ 4, tx as f32, tz as f32, 40.0, 3),
                );
                let p = p * (0.15 + 1.7 * grove);
                if noise::unit(k_tree ^ 2, tx, tz) < p && tree_spot_ok(s, t, tx, tz) {
                    trees.push((tx, tz, kind, h));
                }
            }
        }
        // Ground cover.
        let biome = biome_at(s, i);
        let soil = world.get_block(BlockPos::new(x, top, z));
        let boggy = soil == b.mud && near_kind(s, x, z) == WaterKind::Marsh;
        if soil != b.grass && soil != b.podzol && soil != b.moss && !boggy {
            continue;
        }
        let u = noise::unit(k_plant, x, z);
        // Flowers grow in drifts, grass in patches.
        let drift = smoothstep(
            0.15,
            0.55,
            noise::fbm(k_plant ^ 5, x as f32, z as f32, 14.0, 2),
        );
        let tufts = 0.4
            + 0.6
                * smoothstep(
                    -0.4,
                    0.4,
                    noise::fbm(k_plant ^ 6, x as f32, z as f32, 8.0, 2),
                );
        let (grass, flowers) = match biome {
            "meadow" => (0.3, 0.12),
            "swamp" | "mangrove_swamp" => (0.3, 0.0),
            "forest" | "dark_forest" | "taiga" => (0.25, 0.02),
            _ => (0.2, 0.05),
        };
        let (grass, flowers) = (grass * tufts, flowers * drift);
        let above = BlockPos::new(x, top + 1, z);
        // Reeds along a marsh's water, and here and there a bush with fireflies.
        if near_kind(s, x, z) == WaterKind::Marsh {
            let shore = g.neighbours(i).any(|j| s.water.v[j] == top);
            let reeds = noise::fbm(k_plant ^ 7, x as f32, z as f32, 7.0, 2) > -0.05;
            if shore && reeds && noise::unit(k_plant ^ 8, x, z) < 0.5 {
                for y in 1..=1 + (noise::hash(k_plant ^ 9, x, z) % 5 / 2) as i32 {
                    world.set_block(BlockPos::new(x, top + y, z), b.reed)?;
                }
                continue;
            }
            if noise::unit(k_plant ^ 10, x, z) < 0.03 {
                world.set_block(above, b.fireflies)?;
                continue;
            }
        }
        if u < flowers {
            let f = b.flowers[(noise::hash(k_plant ^ 3, x, z) % b.flowers.len() as u64) as usize];
            world.set_block(above, f)?;
        } else if u < flowers + grass {
            let plant = if biome.contains("taiga") || (ds > d0 && forest_edge && u < 0.12) {
                b.fern
            } else {
                b.short_grass
            };
            world.set_block(above, plant)?;
        }
    }
    for (x, z, kind, h) in trees {
        let Some(i) = g.idx(x, z) else { continue };
        let swamp = matches!(biome_at(s, i), "swamp" | "mangrove_swamp");
        tree(world, &b, x, g.v[i], z, kind, h, swamp)?;
    }
    // The barrier fallback: wherever a player could still get past the edge (over tree
    // crowns, up a gentle slope), invisible barriers.
    if let Some(&(x, z, _)) = s.route.first() {
        super::walk::seal(s, world, (x, z))?;
    }
    Ok(())
}

/// What stands in a column of a marsh's water: rafts of lily pads, and dead wood sticking out where
/// the water is a block deep: stumps, roots, fallen trunks, now and then a bare snag. None in the way of a
/// deck, a path or what stands in the marsh.
fn marsh_water(
    s: &Shaped,
    world: &mut World,
    b: &Blocks,
    i: usize,
    k: u64,
) -> Result<(), WorldError> {
    let (x, z) = s.surface.xz(i);
    let wy = s.water.v[i];
    let at = |dx: i32, y: i32, dz: i32| BlockPos::new(x + dx, y, z + dz);
    let raft = noise::fbm(k ^ 11, x as f32, z as f32, 6.0, 2) > 0.22;
    let u = noise::unit(k, x, z);
    let kept = |dx: i32, dz: i32, room: i32| {
        (-room..=room).any(|ez| {
            (-room..=room).any(|ex| {
                let j = s.surface.idx(x + dx + ex, z + dz + ez);
                j.is_none_or(|j| s.occupied.v[j] || s.deck.v[j] != NO_WATER || s.road.v[j] == 1)
            })
        })
    };
    let shallow = |world: &World, dx: i32, dz: i32| {
        s.surface
            .idx(x + dx, z + dz)
            .is_some_and(|j| s.water.v[j] == wy && s.surface.v[j] == wy - 1)
            && world.get_block(at(dx, wy, dz)) == b.water
    };
    let wood = noise::unit(k ^ 12, x, z);
    // More of it in some corners of the marsh than in others.
    let drift = 0.3 + 1.6 * smoothstep(-0.3, 0.4, noise::fbm(k ^ 13, x as f32, z as f32, 30.0, 2));
    let h = noise::hash(k ^ 14, x, z);
    if wood < 0.022 * drift && s.strip.v[i] <= 0.0 && shallow(world, 0, 0) && !kept(0, 0, 2) {
        let kind = wood / (0.022 * drift);
        if kind < 0.35 {
            // A stump.
            for y in 0..=(h % 2) as i32 {
                world.set_block(at(0, wy + y, 0), b.dead[0])?;
            }
        } else if kind < 0.6 {
            world.set_block(at(0, wy, 0), b.roots)?;
            let (dx, dz) = [(1, 0), (0, 1), (-1, 0), (0, -1)][(h >> 4) as usize % 4];
            if shallow(world, dx, dz) && !kept(dx, dz, 1) {
                world.set_block(at(dx, wy, dz), b.roots)?;
            }
        } else if kind < 0.9 {
            // A fallen trunk, lying on the bed.
            let (dx, dz, axis) = if h & 4 == 0 { (1, 0, 1) } else { (0, 1, 2) };
            let len = 3 + (h >> 6) as i32 % 3;
            if (0..len).all(|n| shallow(world, n * dx, n * dz) && !kept(n * dx, n * dz, 1)) {
                for n in 0..len {
                    world.set_block(at(n * dx, wy, n * dz), b.dead[axis])?;
                }
            }
        } else {
            // A snag: a bare trunk with the stub of a branch.
            let top = 4 + (h >> 8) as i32 % 3;
            for y in 0..top {
                world.set_block(at(0, wy + y, 0), b.dead[0])?;
            }
            let (dx, dz, axis) =
                [(1, 0, 1), (0, 1, 2), (-1, 0, 1), (0, -1, 2)][(h >> 12) as usize % 4];
            world.set_block(at(dx, wy + top - 2, dz), b.dead[axis])?;
        }
    } else if u < (if raft { 0.3 } else { 0.015 })
        && world.get_block(at(0, wy + 1, 0)) == BlockId::AIR
        && world.get_block(at(0, wy, 0)) == b.water
        // (A side path's deck and its steps are drawn later.)
        && (s.road.v[i] == 1 || !near_path_deck(s, x, z))
    {
        world.set_block(at(0, wy + 1, 0), b.lily)?;
    }
    Ok(())
}

/// Whether a column is at a side path's deck.
fn near_path_deck(s: &Shaped, x: i32, z: i32) -> bool {
    (-2..=2).any(|dz| {
        (-2..=2).any(|dx| {
            let j = s.surface.idx(x + dx, z + dz);
            j.is_some_and(|j| s.on_posts.v[j] && s.road.v[j] != 1)
        })
    })
}

/// Carves what is underground (`cave.rs`): air over each carved floor, hewn walls and vault in a mix of stones with glow
/// lichen here and there, and dressed walls (`palette.wall`) and vault (`palette.stone`) where
/// a site asked for them. The rock just over the air is stone (no subsoil in a ceiling).
fn carve(s: &Shaped, world: &mut World, b: &Blocks) -> Result<(), WorldError> {
    let caves = &s.caves;
    if caves.stretches_k.is_empty() {
        return Ok(());
    }
    let g = &caves.cells;
    let mut styles = Vec::new();
    for (wall, ceiling) in &caves.styles {
        let w = world.block_str(wall).unwrap_or(b.stone);
        let c = world.block_str(ceiling).unwrap_or(w);
        styles.push((w, c));
    }
    let cobble = world.block_str("cobblestone")?;
    let mossy = world.block_str("mossy_cobblestone")?;
    let rocks = [
        b.stone, b.stone, b.stone, b.andesite, b.andesite, b.tuff, cobble, mossy,
    ];
    // Lichen on the face toward each neighbour: north, south, west, east.
    let lichen = [
        world.block_str("glow_lichen[north=true]")?,
        world.block_str("glow_lichen[south=true]")?,
        world.block_str("glow_lichen[west=true]")?,
        world.block_str("glow_lichen[east=true]")?,
    ];
    let k = noise::sub(s.seed, "cave-paint");
    let hash3 = |salt: u64, x: i32, y: i32, z: i32| -> u64 {
        noise::hash(
            k ^ salt ^ (y as i64 as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15),
            x,
            z,
        )
    };
    let rock_at = |x: i32, y: i32, z: i32| rocks[(hash3(1, x, y, z) % rocks.len() as u64) as usize];
    // Air and floors.
    for i in 0..g.v.len() {
        let c = g.v[i];
        if !c.carved() {
            continue;
        }
        let (x, z) = g.xz(i);
        for y in c.top + 1..(c.top + 4).min(s.surface.v[i]) {
            world.set_block(BlockPos::new(x, y, z), b.stone)?;
        }
        world.fill(
            BlockBox::new(BlockPos::new(x, c.floor + 1, z), BlockPos::new(x, c.top, z)),
            BlockId::AIR,
        )?;
        let floor = if c.style > 0 {
            styles[c.style as usize - 1].1
        } else {
            match hash3(2, x, c.floor, z) % 6 {
                0 | 1 => b.gravel,
                2 => cobble,
                _ => rock_at(x, c.floor, z),
            }
        };
        world.set_block(BlockPos::new(x, c.floor, z), floor)?;
    }
    // Walls and vaults.
    for i in 0..g.v.len() {
        let c = g.v[i];
        if !c.carved() {
            continue;
        }
        let (x, z) = g.xz(i);
        let dressed = (c.style > 0).then(|| styles[c.style as usize - 1]);
        for (dir, (dx, dz)) in [(0, -1), (0, 1), (-1, 0), (1, 0)].into_iter().enumerate() {
            let (nx, nz) = (x + dx, z + dz);
            let n = g.get(nx, nz).unwrap_or(super::cave::Cell::NONE);
            for y in c.floor + 1..=c.top {
                if n.carved() && y > n.floor && y <= n.top {
                    continue;
                }
                let p = BlockPos::new(nx, y, nz);
                // Only rock is dressed: open air at a mouth stays open.
                if !rock(world, p) {
                    continue;
                }
                match dressed {
                    Some((wall, _)) => world.set_block(p, wall)?,
                    None => {
                        world.set_block(p, rock_at(nx, y, nz))?;
                        if y > c.floor + 1 && hash3(3, x * 4 + dir as i32, y, z) % 40 == 0 {
                            world.set_block(BlockPos::new(x, y, z), lichen[dir])?;
                        }
                    }
                }
            }
        }
        let over = BlockPos::new(x, c.top + 1, z);
        if !rock(world, over) {
            continue;
        }
        match dressed {
            Some((_, ceiling)) => world.set_block(over, ceiling)?,
            None => world.set_block(over, rock_at(x, c.top + 1, z))?,
        }
    }
    Ok(())
}

/// Whether a block is solid ground (not air, water or a plant).
fn rock(world: &World, p: BlockPos) -> bool {
    let b = world.get_block(p);
    b != BlockId::AIR
        && super::walk::solid(world.block_state(b).id())
        && !world.block_state(b).id().ends_with("water")
}

fn near_kind(s: &Shaped, x: i32, z: i32) -> WaterKind {
    for dz in -2..=2 {
        for dx in -2..=2 {
            if let Some(j) = s.water_kind.idx(x + dx, z + dz)
                && s.water_kind.v[j] != WaterKind::None
            {
                return s.water_kind.v[j];
            }
        }
    }
    WaterKind::None
}

/// A tree needs dry, gentle ground with nothing placed or paved within reach of its crown.
fn tree_spot_ok(s: &Shaped, i: usize, x: i32, z: i32) -> bool {
    if s.water.v[i] != NO_WATER || slope(&s.surface, i) > 1 {
        return false;
    }
    for dz in -3..=3 {
        for dx in -3..=3 {
            if let Some(j) = s.surface.idx(x + dx, z + dz) {
                if s.occupied.v[j]
                    || s.road.v[j] != 0
                    || s.deck.v[j] != NO_WATER
                    || s.barrier.v[j] != NO_WATER
                {
                    return false;
                }
                let ds = s.strip.v[j];
                // Off the band, and well clear of it in front: crowns near it would be a way
                // up onto the treeline's canopy.
                if ds >= s.band_start.v[j] - 4.0 && ds <= s.band_start.v[j] + BAND_WIDTH + 1.0 {
                    return false;
                }
            }
        }
    }
    true
}

/// A round-crowned tree: a trunk of 4 to 6 logs and a blob of leaves (vines in swamps).
#[allow(clippy::too_many_arguments)]
fn tree(
    world: &mut World,
    b: &Blocks,
    x: i32,
    ground: i32,
    z: i32,
    kind: usize,
    h: u64,
    swamp: bool,
) -> Result<(), WorldError> {
    let height = 4 + ((h >> 8) % 3) as i32 + if kind == 3 { 1 } else { 0 };
    let top = ground + height;
    for y in ground + 1..=top {
        world.set_block(BlockPos::new(x, y, z), b.logs[kind])?;
    }
    let leaf = b.leaves[kind];
    let layers: [(i32, i32); 4] = [(-2, 2), (-1, 2), (0, 1), (1, 1)];
    for (k, &(dy, r)) in layers.iter().enumerate() {
        let y = top + dy;
        for dz in -r..=r {
            for dx in -r..=r {
                let corner = dx.abs() == r && dz.abs() == r;
                let bit = (h >> (16 + ((k as i32 * 25 + (dz + 2) * 5 + dx + 2) % 40))) & 1;
                if corner && (r == 1 || bit == 0) {
                    continue;
                }
                let p = BlockPos::new(x + dx, y, z + dz);
                if world.get_block(p) == BlockId::AIR {
                    world.set_block(p, leaf)?;
                }
                // Vines hang from the outer leaves of swamp trees.
                if swamp && dy == -2 && (dx.abs() == r || dz.abs() == r) && bit == 1 {
                    let (ox, oz, v) = if dx.abs() == r {
                        (dx.signum(), 0, if dx > 0 { b.vines[3] } else { b.vines[2] })
                    } else {
                        (0, dz.signum(), if dz > 0 { b.vines[0] } else { b.vines[1] })
                    };
                    let len = 1 + ((h >> (k * 3 + 5)) % 3) as i32;
                    for dl in 0..len {
                        let q = BlockPos::new(x + dx + ox, y - dl, z + dz + oz);
                        if world.get_block(q) != BlockId::AIR || q.y <= ground + 1 {
                            break;
                        }
                        world.set_block(q, v)?;
                    }
                }
            }
        }
    }
    Ok(())
}

/// The forest edge at one column: part of a treeline of separate trees that still keeps
/// players in. Low down it is dense: undergrowth and low boughs from two blocks above the
/// ground to the **understorey** top, so the only gap is a block high (a player is 1.8
/// tall), and that top is at least two above anything walkable nearby (nobody climbs onto
/// it). Above it each tree has its own crown: trunks about four blocks apart (one per 4x4
/// cell, jittered), oak, dark oak, birch and spruce of different heights, round domes and
/// cones with sky between them, so from the meadow it reads as a row of trees, not a hedge.
fn forest_wall(
    world: &mut World,
    b: &Blocks,
    s: &Shaped,
    x: i32,
    ground: i32,
    top: i32,
    z: i32,
) -> Result<(), WorldError> {
    debug_assert!(top != NO_WATER);
    let Some(here) = treeline_column(s, x, z) else {
        return Ok(());
    };
    let kind = here.trunk.map_or_else(
        || {
            let k = noise::sub(s.seed, "forest_wall");
            [0, 3, 1, 0][(noise::hash(k ^ 9, x, z) % 4) as usize]
        },
        |(kd, _)| kd,
    );
    let leaf = b.leaves[kind];
    for &(lo, hi) in &here.spans {
        if hi >= lo {
            world.fill(
                BlockBox::new(BlockPos::new(x, lo, z), BlockPos::new(x, hi, z)),
                leaf,
            )?;
        }
    }
    if let Some((kd, t)) = here.trunk {
        // The trunk, from the ground to two under its crown's top: the crown is drawn round
        // it (its top over the trunk, its boughs on all four sides down to the
        // understorey), so the trunk sits inside the leaves (v5 swapped exposed logs for
        // leaves instead).
        for y in ground + 1..=t - 2 {
            world.set_block(BlockPos::new(x, y, z), b.logs[kd])?;
        }
    }
    Ok(())
}

/// One column of the treeline: its leaf spans (the understorey and the crowns over it) and,
/// if a tree stands here, its kind and crown top.
struct TreelineColumn {
    spans: Vec<(i32, i32)>,
    trunk: Option<(usize, i32)>,
}

fn treeline_column(s: &Shaped, x: i32, z: i32) -> Option<TreelineColumn> {
    let k = noise::sub(s.seed, "forest_wall");
    let under = |x: i32, z: i32| -> Option<(i32, i32)> {
        let i = s.surface.idx(x, z)?;
        let t = s.wall.v[i];
        if t == NO_WATER {
            return None;
        }
        let g = s.surface.v[i];
        // Low at the front (boughs three blocks up), rising behind to two under the planned
        // top (which is four above anything walkable within reach).
        let front = smoothstep(0.0, 3.5, s.strip.v[i] - s.band_start.v[i]);
        let full = (t - 2 - g).max(3) as f32;
        let bump = i32::from(noise::unit(k ^ 5, x, z) < 0.3);
        Some((g, g + (3.0 + front * (full - 3.0)).round() as i32 + bump))
    };
    // (A column painting leaves out: water, the road, a site, a barrier.)
    let blocked = |x: i32, z: i32| -> bool {
        s.surface.idx(x, z).is_none_or(|i| {
            s.water.v[i] != NO_WATER
                || s.road.v[i] != 0
                || s.deck.v[i] != NO_WATER
                || s.occupied.v[i]
                || s.barrier.v[i] != NO_WATER
        })
    };
    if blocked(x, z) {
        return None;
    }
    let (ground, u) = under(x, z)?;
    // The trees whose crowns might reach this column: trunk, species, crown top.
    let (cx, cz) = (x.div_euclid(4), z.div_euclid(4));
    let mut spans: Vec<(i32, i32)> = vec![(ground + 2, u)];
    let mut trunk: Option<(usize, i32)> = None;
    for dz in -1..=1 {
        for dx in -1..=1 {
            let h = noise::hash(k, cx + dx, cz + dz);
            // A tree stands only where its crown can close round its trunk: the four columns
            // beside it are treeline too. The first of a few spots in its cell that allows it.
            let ok = |tx: i32, tz: i32| {
                under(tx, tz).is_some()
                    && [(1, 0), (-1, 0), (0, 1), (0, -1)].iter().all(|&(ax, az)| {
                        !blocked(tx + ax, tz + az) && under(tx + ax, tz + az).is_some()
                    })
            };
            let Some((tx, tz)) = (0..4)
                .map(|r| {
                    let j = h.rotate_right(8 * r);
                    (
                        (cx + dx) * 4 + (j % 4) as i32,
                        (cz + dz) * 4 + ((j >> 3) % 4) as i32,
                    )
                })
                .find(|&(tx, tz)| ok(tx, tz))
            else {
                continue;
            };
            let Some((tg, tu)) = under(tx, tz) else {
                continue;
            };
            // Oak, dark oak, birch, spruce.
            let kind = [0, 0, 0, 3, 3, 1, 1, 2][((h >> 6) % 8) as usize];
            let tall = ((h >> 10) % 4) as i32
                + match kind {
                    1 => 2,
                    2 => 3,
                    _ => 0,
                };
            let t = tu + 2 + tall;
            let (ddx, ddz) = (x - tx, z - tz);
            let d2 = ddx * ddx + ddz * ddz;
            if d2 == 0 {
                // The crown's top over the trunk.
                trunk = Some((kind, t));
                spans.push((t - 1, t));
                continue;
            }
            if d2 == 1 {
                // Boughs beside the trunk, from the understorey up into the crown.
                spans.push((tg + 2, t - 2));
            }
            let jag = ((h >> (14 + (ddx + 3 + 7 * (ddz + 3)) as u64 % 40)) & 1) as i32;
            match kind {
                // Spruce: a cone down to the understorey.
                2 => {
                    let d = (d2 as f32).sqrt();
                    if d <= 2.9 {
                        spans.push((tu.max(tg + 2), t - (1.6 * d).round() as i32));
                    }
                }
                // Birch: a narrow, tall crown.
                1 => {
                    if d2 <= 2 {
                        spans.push((t - 4, t - i32::from(d2 == 2) - jag));
                    } else if d2 <= 5 && jag == 0 {
                        spans.push((t - 3, t - 2));
                    }
                }
                // Dark oak: broad and flat.
                3 => {
                    if d2 <= 8 + jag {
                        spans.push((t - 2, t - i32::from(d2 > 4)));
                    }
                }
                // Oak: a round dome.
                _ => {
                    if d2 <= 5 + jag {
                        spans.push((t - 3, t - i32::from(d2 > 1) - i32::from(d2 > 4)));
                    }
                }
            }
        }
    }
    Some(TreelineColumn { spans, trunk })
}

/// Sets a fence, wall or pane to join its neighbours: like thin blocks join each other
/// (wooden fences only wooden fences), and all of them join full blocks.
fn join(world: &mut World, p: BlockPos) -> Result<(), WorldError> {
    let state = world.block_state(world.get_block(p)).clone();
    let id = families::base(state.id()).to_string();
    if !families::is_connector(&id) {
        return Ok(());
    }
    let (wall, fence) = (id.ends_with("_wall"), id.ends_with("_fence"));
    let mut out = state;
    let mut sides = [false; 4];
    for (k, (dx, dz, _)) in SIDES.iter().enumerate() {
        let n = world.block_state(world.get_block(p.offset(*dx, 0, *dz)));
        let nid = families::base(n.id());
        sides[k] = if families::is_connector(nid) {
            let nf = nid.ends_with("_fence");
            if fence || nf {
                fence && nf && (id == "nether_brick_fence") == (nid == "nether_brick_fence")
            } else {
                true
            }
        } else {
            families::is_full_cube(nid)
        };
    }
    for (k, (_, _, name)) in SIDES.iter().enumerate() {
        let v = match (wall, sides[k]) {
            (true, true) => "low",
            (true, false) => "none",
            (false, true) => "true",
            (false, false) => "false",
        };
        out = out.with(name, v);
    }
    if wall {
        let straight = (sides[0] && sides[1] && !sides[2] && !sides[3])
            || (sides[2] && sides[3] && !sides[0] && !sides[1]);
        out = out.with("up", if straight { "false" } else { "true" });
    }
    let b = world.block_str(&out.to_string())?;
    world.set_block(p, b)
}

/// The four sides: offset and the block state property naming it.
const SIDES: [(i32, i32, &str); 4] = [
    (0, -1, "north"),
    (0, 1, "south"),
    (1, 0, "east"),
    (-1, 0, "west"),
];

/// Writes biomes per 4x4 column cell (the game's biome resolution), from the cell's middle
/// column, over the height range around the ground and water there.
pub fn biomes(s: &Shaped, world: &mut World) -> Result<(), WorldError> {
    let g = &s.surface;
    let (w, d) = (g.w, g.d);
    // Cells aligned to the world's 4-block biome grid.
    let (bx0, bz0) = (g.x0.div_euclid(4) * 4, g.z0.div_euclid(4) * 4);
    let (x1, z1) = g.xz(w * d - 1);
    for cz in (bz0..=z1).step_by(4) {
        for cx in (bx0..=x1).step_by(4) {
            let (mut lo, mut hi) = (i32::MAX, i32::MIN);
            // The highest water in the cell and its kind; whether any of it is playable.
            let (mut wet, mut sea, mut playable) = (NO_WATER, false, false);
            for z in cz..cz + 4 {
                for x in cx..cx + 4 {
                    if let Some(i) = g.idx(x, z) {
                        lo = lo.min(g.v[i]);
                        hi = hi.max(g.v[i]).max(s.water.v[i]).max(s.fall.v[i]);
                        wet = wet.max(s.water.v[i]).max(s.fall.v[i]);
                        sea |= s.water_kind.v[i] == WaterKind::Sea;
                        playable |= s.strip.v[i] < s.band_start.v[i];
                    }
                }
            }
            if lo == i32::MAX {
                continue;
            }
            let Some(i) = g.idx((cx + 2).clamp(g.x0, x1), (cz + 2).clamp(g.z0, z1)) else {
                continue;
            };
            // Water never freezes and snow never settles where players go: a cold biome there
            // gives way to a mild one (the sea's, a river's, or plains).
            let mut name = biome_at(s, i);
            if wet != NO_WATER && !climate::mild(name, wet) {
                name = if sea { "ocean" } else { "river" };
            } else if playable && climate::may_freeze(name, hi + 2) {
                name = "plains";
            }
            let id = world.biome(name);
            let y0 = (lo - 8).max(world.min_y());
            let y1 = (hi + 24).min(world.max_y() - 1);
            world.fill_biome(
                BlockBox::new(BlockPos::new(cx, y0, cz), BlockPos::new(cx + 3, y1, cz + 3)),
                id,
            )?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{road_half, shaped_like};

    /// A bridge's steps are its deck's own.
    #[test]
    fn steps_match_their_block() {
        assert_eq!(
            shaped_like("dark_oak_log", "slab").as_deref(),
            Some("dark_oak_slab")
        );
        assert_eq!(
            shaped_like("bricks", "stairs").as_deref(),
            Some("brick_stairs")
        );
        assert_eq!(shaped_like("dirt", "stairs"), None);
    }

    /// The connecting road between two areas: each area's block for its half, switching at
    /// the middle (dithered only within `ROAD_DITHER` of it); inside an area, its own.
    #[test]
    fn each_area_paves_its_half_of_the_connecting_road() {
        for x in -20..20 {
            for z in -3..3 {
                assert_eq!(road_half((2, 2, 0.0), 7, x, z), 2);
                assert_eq!(road_half((0, 1, 0.0), 7, x, z), 0);
                assert_eq!(road_half((0, 1, 0.35), 7, x, z), 0);
                assert_eq!(road_half((0, 1, 0.65), 7, x, z), 1);
                assert_eq!(road_half((0, 1, 1.0), 7, x, z), 1);
            }
        }
        // At the middle both show, column by column, the same way each time.
        let mid: Vec<u8> = (0..64).map(|x| road_half((0, 1, 0.5), 7, x, 0)).collect();
        assert!(mid.contains(&0) && mid.contains(&1), "{mid:?}");
        let again: Vec<u8> = (0..64).map(|x| road_half((0, 1, 0.5), 7, x, 0)).collect();
        assert_eq!(mid, again);
    }
}
