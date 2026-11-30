//! Pictures of a [`World`], so agents and people can *look* at generated maps (`rmlc render`).
//!
//! - [`topdown`]: the map from above, one or more pixels per column, hillshaded, with
//!   translucent water, optional chunk grid and coordinate margin;
//! - [`oblique`]: a 2:1 isometric view of one box (a building, a site);
//! - [`overlay`]: labelled points, outlines and routes drawn on top of either view;
//! - [`image`], [`font`], [`png`]: the raster, a tiny bitmap font, and our own PNG encoder.
//!
//! Block colours and rough shapes come from the version layer (`crate::version::looks`).
//! Blocks it does not know get a stable colour from their id and are counted in
//! [`Rendered::unknown`], so gaps in the colour table are visible.
//!
//! Everything is a pure function of the world and the options: the same `World` gives
//! byte-identical PNGs. Only [`write`] touches the filesystem.

pub mod font;
pub mod image;
pub mod oblique;
pub mod overlay;
pub mod png;
pub mod topdown;

use std::collections::BTreeMap;
use std::fmt;
use std::path::Path;

pub use image::{Image, Rgb};
pub use oblique::{Facing, Oblique, oblique};
pub use overlay::{Mark, Overlay, colors};
pub use topdown::{TopDown, top_down};

use crate::files::FileTree;
use crate::version::looks::{self, BlockLook};
use crate::world::{BlockBox, BlockId, BlockPos, World, WorldError};

/// One rendered view.
#[derive(Debug, Clone, PartialEq)]
pub struct Rendered {
    pub image: Image,
    /// Blocks drawn without a colour table entry: namespaced id -> how often one was drawn
    /// (columns from above, blocks in the oblique view).
    pub unknown: BTreeMap<String, u64>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum RenderError {
    /// Nothing to draw: the world (or the area) has no blocks.
    Empty,
    /// The image would be unreasonably large; use a smaller scale or area.
    TooLarge { width: u32, height: u32 },
    /// Building the demo world failed.
    World(WorldError),
}

impl fmt::Display for RenderError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            RenderError::Empty => write!(f, "nothing to render: the world has no blocks"),
            RenderError::TooLarge { width, height } => write!(
                f,
                "the image would be {width} x {height} pixels; use a smaller scale or area"
            ),
            RenderError::World(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for RenderError {}

impl From<WorldError> for RenderError {
    fn from(e: WorldError) -> Self {
        RenderError::World(e)
    }
}

/// Block looks for one world, cached per interned block id, plus the unknown-block counts.
pub(crate) struct Palette<'w> {
    world: &'w World,
    cache: Vec<Option<Option<BlockLook>>>,
    unknown: BTreeMap<String, u64>,
}

impl<'w> Palette<'w> {
    fn new(world: &'w World) -> Self {
        Palette {
            world,
            cache: Vec::new(),
            unknown: BTreeMap::new(),
        }
    }

    /// How block `id` looks (`None`: not drawn).
    fn look(&mut self, id: BlockId) -> Option<BlockLook> {
        let i = usize::from(id.0);
        if i >= self.cache.len() {
            self.cache.resize(i + 1, None);
        }
        *self.cache[i].get_or_insert_with(|| looks::look(self.world.block_state(id)))
    }

    /// Note that block `id` was drawn (counts it if the colour table does not know it).
    fn count(&mut self, id: BlockId, look: &BlockLook) {
        if !look.known {
            let name = self.world.block_state(id).id().to_string();
            *self.unknown.entry(name).or_insert(0) += 1;
        }
    }

    fn into_unknown(self) -> BTreeMap<String, u64> {
        self.unknown
    }
}

/// The smallest box holding every non-air block, or `None` for an empty world.
pub fn content_bounds(world: &World) -> Option<BlockBox> {
    let mut lo = [i32::MAX; 3];
    let mut hi = [i32::MIN; 3];
    for (cp, chunk) in world.chunks() {
        for (si, sec) in chunk.sections().iter().enumerate() {
            let Some(sec) = sec else { continue };
            let base_y = world.min_y() + 16 * si as i32;
            for (i, id) in sec.blocks().iter().enumerate() {
                if *id == BlockId::AIR {
                    continue;
                }
                let p = [
                    cp.x * 16 + (i & 15) as i32,
                    base_y + (i >> 8) as i32,
                    cp.z * 16 + ((i >> 4) & 15) as i32,
                ];
                for a in 0..3 {
                    lo[a] = lo[a].min(p[a]);
                    hi[a] = hi[a].max(p[a]);
                }
            }
        }
    }
    (lo[0] <= hi[0]).then(|| {
        BlockBox::new(
            BlockPos::new(lo[0], lo[1], lo[2]),
            BlockPos::new(hi[0], hi[1], hi[2]),
        )
    })
}

/// A set of rendered views: PNG files plus the merged unknown-block counts.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Views {
    pub files: FileTree,
    pub unknown: BTreeMap<String, u64>,
}

impl Views {
    /// Adds every view of `other`.
    pub fn extend(&mut self, other: Views) {
        for (name, bytes) in other.files.iter() {
            self.files.insert(name, bytes.to_vec());
        }
        for (k, v) in other.unknown {
            *self.unknown.entry(k).or_insert(0) += v;
        }
    }

    /// Add `r` as the PNG file `name`.
    pub fn add(&mut self, name: &str, r: Rendered) {
        self.files.insert(name, r.image.to_png());
        for (k, v) in r.unknown {
            *self.unknown.entry(k).or_insert(0) += v;
        }
    }

    /// One line per file, then the unknown blocks (if any): what `rmlc render` prints.
    pub fn summary(&self, out: &Path) -> String {
        let mut s = String::new();
        for p in self.files.paths() {
            s.push_str(&format!("wrote {}\n", out.join(p).display()));
        }
        if !self.unknown.is_empty() {
            let list: Vec<String> = self
                .unknown
                .iter()
                .map(|(k, v)| format!("{k} ({v})"))
                .collect();
            s.push_str(&format!(
                "{} block(s) not in the colour table (drawn in a colour from their id): {}\n",
                self.unknown.len(),
                list.join(", ")
            ));
        }
        s
    }
}

/// The standard views of a whole world: `top.png` (everything written, plus a border) and
/// `oblique.png` (the same box from the south-east). `rmlc render` calls this for any `World`.
pub fn standard_views(world: &World, overlays: &[Overlay]) -> Result<Views, RenderError> {
    let bounds = content_bounds(world).ok_or(RenderError::Empty)?;
    let border = BlockBox::new(bounds.min.offset(-2, 0, -2), bounds.max.offset(2, 0, 2));
    // About 1000 pixels across, between 1 and 16 pixels per block.
    let span = (border.max.x - border.min.x + 1).max(border.max.z - border.min.z + 1);
    let top = TopDown {
        area: Some(border),
        scale: (1000 / span.max(1)).clamp(1, 16) as u32,
        ..TopDown::default()
    };
    let mut views = Views::default();
    views.add("top.png", top_down(world, &top, overlays)?);
    views.add(
        "oblique.png",
        oblique(world, &Oblique::of(bounds), overlays)?,
    );
    Ok(views)
}

/// A close-up of the square of radius `r` around column `(x, z)` from all four corners
/// (`look<k>_<facing>.png`), from a little below the lowest ground there to well above it.
pub fn look_views(
    world: &World,
    k: usize,
    x: i32,
    z: i32,
    r: i32,
    cut: Option<i32>,
) -> Result<Views, RenderError> {
    let mut views = Views::default();
    // The highest and lowest tops of the columns there (sampled every other column).
    let (mut lo, mut hi) = (i32::MAX, i32::MIN);
    for cz in (z - r..=z + r).step_by(2) {
        for cx in (x - r..=x + r).step_by(2) {
            let top = (world.min_y()..world.max_y())
                .rev()
                .find(|&y| world.get_block(BlockPos::new(cx, y, cz)) != BlockId::AIR);
            if let Some(y) = top {
                lo = lo.min(y);
                hi = hi.max(y);
            }
        }
    }
    if lo > hi {
        (lo, hi) = (world.min_y(), world.min_y() + 1);
    }
    // A cut-away: everything above `cut` left out (to see inside a mountain).
    if let Some(c) = cut {
        hi = c.max(world.min_y() + 1);
        // Deep enough to show the floors of what is carved under a mountain (its tops stand
        // far above the cut).
        lo = lo.min(hi - 12);
    }
    let area = BlockBox::new(
        BlockPos::new(x - r, (lo - 4).max(world.min_y()), z - r),
        BlockPos::new(x + r, hi, z + r),
    );
    for facing in [
        Facing::SouthEast,
        Facing::SouthWest,
        Facing::NorthWest,
        Facing::NorthEast,
    ] {
        let mut o = Oblique::of(area);
        o.facing = facing;
        views.add(
            &format!("look{k}_{}.png", facing.short()),
            oblique(world, &o, &[])?,
        );
    }
    let t = TopDown {
        area: Some(area),
        scale: (720 / (2 * r + 1)).clamp(2, 16) as u32,
        grid: true,
        coords: true,
        entities: true,
    };
    views.add(&format!("look{k}_top.png"), top_down(world, &t, &[])?);
    Ok(views)
}

/// How far a site's close-up reaches past its box on each side (blocks of context).
const SITE_MARGIN: i32 = 3;

/// The box a site's close-up shows: the site and up to [`SITE_MARGIN`] blocks round it, but
/// for a building, each side stops short of the other buildings' boxes. A neighbour cut
/// through by the view's edge would leave its eaves and window sills hanging in the air
/// without the walls they belong to.
fn site_area(
    b: &BlockBox,
    floor: Option<i32>,
    sites: &[(String, BlockBox, Option<i32>)],
) -> BlockBox {
    let overlaps = |a: &BlockBox, o: &BlockBox| {
        a.min.x <= o.max.x && o.min.x <= a.max.x && a.min.z <= o.max.z && o.min.z <= a.max.z
    };
    // Other buildings (not villages, which hold this one) that this site's box doesn't touch.
    let others: Vec<&BlockBox> = sites
        .iter()
        .filter(|(_, o, f)| floor.is_some() && f.is_some() && o != b && !overlaps(b, o))
        .map(|(_, o, _)| o)
        .collect();
    // Margins: -x, +x, -z, +z.
    let mut m = [SITE_MARGIN; 4];
    let area =
        |m: &[i32; 4]| BlockBox::new(b.min.offset(-m[0], -6, -m[2]), b.max.offset(m[1], 2, m[3]));
    // Shrink a side while the view reaches into another building (each pass shrinks one
    // margin by one, so at most 4 * SITE_MARGIN passes).
    for _ in 0..4 * SITE_MARGIN {
        let a = area(&m);
        let Some(o) = others.iter().find(|o| overlaps(&a, o)) else {
            break;
        };
        // The side that reaches into it the least far is the one to pull back.
        let reach = [
            o.max.x - a.min.x + 1,
            a.max.x - o.min.x + 1,
            o.max.z - a.min.z + 1,
            a.max.z - o.min.z + 1,
        ];
        let side = (0..4)
            .filter(|&i| m[i] > 0 && reach[i] <= m[i])
            .min_by_key(|&i| reach[i]);
        match side {
            Some(i) => m[i] -= 1,
            None => break,
        }
    }
    area(&m)
}

/// Close-ups of sites (buildings, villages): an oblique view of each from the south-east
/// and one from the north-west, and for a building a plan cut away just above its ground
/// floor (to see the rooms). At most `max` sites; names are `site_<n>_<name>_<view>.png`.
pub fn site_views(
    world: &World,
    sites: &[(String, BlockBox, Option<i32>)],
    max: usize,
) -> Result<Views, RenderError> {
    let mut views = Views::default();
    for (k, (name, b, floor)) in sites.iter().take(max).enumerate() {
        let name: String = name
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
            .collect();
        let area = site_area(b, *floor, sites);
        for facing in [Facing::SouthEast, Facing::NorthWest] {
            let mut o = Oblique::of(area);
            o.facing = facing;
            o.cell = o.cell.clamp(2, 10);
            views.add(
                &format!("site_{k:02}_{name}_{}.png", facing.short()),
                oblique(world, &o, &[])?,
            );
        }
        // From above: a building cut away just over its ground floor (to see the rooms), a
        // village whole.
        let top_y = floor.map_or(area.max.y, |y| y + 1);
        let cut = BlockBox::new(
            BlockPos::new(area.min.x, area.min.y, area.min.z),
            BlockPos::new(area.max.x, top_y, area.max.z),
        );
        let span = (cut.max.x - cut.min.x + 1).max(cut.max.z - cut.min.z + 1);
        let t = TopDown {
            area: Some(cut),
            scale: (720 / span.max(1)).clamp(4, 24) as u32,
            grid: false,
            coords: false,
            entities: true,
        };
        views.add(
            &format!("site_{k:02}_{name}_plan.png"),
            top_down(world, &t, &[])?,
        );
    }
    Ok(views)
}

/// The demo world (`crate::demo`) with its layout drawn as overlays: the standard views plus
/// a close-up of the spawn area from two sides.
pub fn demo_views(seed: u64) -> Result<Views, RenderError> {
    let (world, _, _, l) = crate::demo::build(seed)?;
    let mut overlays = vec![
        Overlay::area(l.platform)
            .label("platform")
            .color(colors::WHITE),
    ];
    if let Some(desert) = desert_strip(&world, &l) {
        overlays.push(Overlay::area(desert).label("desert").color(colors::ORANGE));
    }
    overlays.extend([
        Overlay::path(vec![l.spawn, l.chest]).color(colors::CYAN),
        Overlay::point(l.spawn).label("spawn").color(colors::CYAN),
        Overlay::point(l.chest).label("chest").color(colors::YELLOW),
        Overlay::point(l.sign).label("sign").color(colors::YELLOW),
    ]);
    let mut views = standard_views(&world, &overlays)?;
    let near = BlockBox::new(l.spawn.offset(-6, -2, -6), l.spawn.offset(6, 4, 6));
    for facing in [Facing::SouthEast, Facing::NorthWest] {
        let o = Oblique {
            area: near,
            cell: 8,
            facing,
            entities: true,
            edges: true,
        };
        let name = format!("spawn_{}.png", facing.short());
        views.add(&name, oblique(&world, &o, &[])?);
    }
    Ok(views)
}

/// The platform's top layer in the desert biome, as a box: the demo writes the biome as one
/// strip from some x to the platform's east edge, so find where it starts.
fn desert_strip(world: &World, l: &crate::demo::DemoLayout) -> Option<BlockBox> {
    let desert = world.get_biome(l.desert);
    let p = l.platform;
    (p.min.x..=p.max.x)
        .find(|&x| world.get_biome(BlockPos::new(x, l.desert.y, l.desert.z)) == desert)
        .map(|x0| {
            BlockBox::new(
                BlockPos::new(x0, p.max.y, p.min.z),
                BlockPos::new(p.max.x, p.max.y, p.max.z),
            )
        })
}

/// Write rendered views into `dir` (created if needed; other files there are left alone).
pub fn write(dir: &Path, views: &Views) -> std::io::Result<()> {
    views.files.write_into(dir)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_site_close_up_stops_short_of_its_neighbours() {
        let bx = |x0, z0, x1, z1| BlockBox::new(BlockPos::new(x0, 0, z0), BlockPos::new(x1, 9, z1));
        let me = bx(10, 10, 20, 20);
        // A neighbour two blocks east, a village round both, one far away north.
        let sites = vec![
            ("village".to_string(), bx(0, 0, 40, 40), None),
            ("me".to_string(), me, Some(1)),
            ("east".to_string(), bx(23, 12, 30, 18), Some(1)),
            ("far".to_string(), bx(10, -20, 20, -10), Some(1)),
        ];
        let a = site_area(&me, Some(1), &sites);
        assert_eq!((a.min.x, a.max.x), (10 - SITE_MARGIN, 22));
        assert_eq!((a.min.z, a.max.z), (10 - SITE_MARGIN, 20 + SITE_MARGIN));
        // A village keeps its full margin.
        let v = site_area(&sites[0].1, None, &sites);
        assert_eq!(v.min.x, -SITE_MARGIN);
    }

    #[test]
    fn content_bounds_cover_exactly_the_written_blocks() {
        let mut w = World::new("plains");
        assert_eq!(content_bounds(&w), None);
        let stone = w.block_str("stone").unwrap();
        let (a, b) = (BlockPos::new(-17, 3, 5), BlockPos::new(2, 40, -30));
        w.set_block(a, stone).unwrap();
        w.set_block(b, stone).unwrap();
        assert_eq!(content_bounds(&w), Some(BlockBox::new(a, b)));
    }

    #[test]
    fn demo_views_are_valid_pngs_and_reproducible() {
        let a = demo_views(1).unwrap();
        let b = demo_views(1).unwrap();
        assert_eq!(a, b);
        let names: Vec<&str> = a.files.paths().collect();
        assert_eq!(
            names,
            ["oblique.png", "spawn_nw.png", "spawn_se.png", "top.png"]
        );
        for (_, bytes) in a.files.iter() {
            let d = png::decode(bytes);
            assert!(d.width > 50 && d.height > 50);
        }
        assert!(
            a.unknown.is_empty(),
            "demo blocks missing from the colour table: {:?}",
            a.unknown
        );
    }
}
