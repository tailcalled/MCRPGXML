//! The top-down map: `scale` x `scale` pixels per block column, north up, east right.
//!
//! Each column is coloured by what is visible from above: blocks are composited front to back
//! until an opaque one is reached, so water and glass show what is under them, and small
//! blocks (flowers, torches) only partly cover the block below. Hillshading compares a column's
//! ground height with its north and west neighbours (lit from the north-west), so slopes and
//! steps read in 3D. Columns nothing was written to are drawn in the background colour.

use super::image::{Image, Rgb, shade};
use super::overlay::{self, Overlay, Projector, Style};
use super::{Palette, RenderError, Rendered, content_bounds};
use crate::world::grid::{SECTION_SIZE, Section};
use crate::world::{BlockBox, BlockId, ChunkPos, World};

pub const BACKGROUND: Rgb = [24, 26, 30];
const MARGIN_BG: Rgb = [14, 15, 18];
const GRID: Rgb = [0, 0, 0];
const GRID_ALPHA: u8 = 70;
const AXIS_TEXT: Rgb = [200, 200, 200];
/// Images larger than this many pixels are refused (a hint that the scale is wrong).
const MAX_PIXELS: u64 = 64 << 20;

/// Options for [`top_down`].
#[derive(Debug, Clone, PartialEq)]
pub struct TopDown {
    /// The columns to draw and the height range to look at (lower `max.y` to cut away roofs).
    /// `None`: everything that was written.
    pub area: Option<BlockBox>,
    /// Pixels per block, at least 1.
    pub scale: u32,
    /// Dark lines on chunk borders (every 16 blocks).
    pub grid: bool,
    /// Block coordinates of the grid lines in a margin along the top (x) and left (z).
    pub coords: bool,
    /// Mark entities (and label named ones).
    pub entities: bool,
}

impl Default for TopDown {
    fn default() -> Self {
        TopDown {
            area: None,
            scale: 4,
            grid: true,
            coords: true,
            entities: true,
        }
    }
}

/// What one column looks like from above.
#[derive(Debug, Clone, Copy)]
struct Column {
    rgb: Rgb,
    /// Height of the ground (first block covering the whole footprint) in sixteenths of a block.
    ground: Option<i32>,
}

/// Stop compositing a column after this many translucent layers (a hard cap; deep water is
/// opaque long before).
const MAX_LAYERS: usize = 64;
/// Opacity of blocks that do not cover their whole footprint (plants, posts, torches).
const PARTIAL_COVER: u32 = 150;

/// Render the top-down map with `overlays` drawn on top.
pub fn top_down(
    world: &World,
    opts: &TopDown,
    overlays: &[Overlay],
) -> Result<Rendered, RenderError> {
    let area = match opts.area {
        Some(a) => a,
        None => content_bounds(world).ok_or(RenderError::Empty)?,
    };
    let s = opts.scale.max(1) as i32;
    let (x0, z0) = (area.min.x, area.min.z);
    let (w, d) = (area.max.x - x0 + 1, area.max.z - z0 + 1);
    let text_scale = if s >= 4 { 2 } else { 1 };
    let label_w = |v: i32| super::font::text_width(&v.to_string(), text_scale);
    let (ml, mt) = if opts.coords {
        let widest = label_w(area.min.z).max(label_w(area.max.z));
        (widest + 6, super::font::GLYPH_H * text_scale + 6)
    } else {
        (0, 0)
    };
    let (iw, ih) = (ml + w * s, mt + d * s);
    if u64::from(iw as u32) * u64::from(ih as u32) > MAX_PIXELS {
        return Err(RenderError::TooLarge {
            width: iw as u32,
            height: ih as u32,
        });
    }

    let mut palette = Palette::new(world);
    let mut cols: Vec<Option<Column>> = vec![None; (w * d) as usize];
    let y_lo = area.min.y.max(world.min_y());
    let y_hi = area.max.y.min(world.max_y() - 1);
    for cx in (area.min.x >> 4)..=(area.max.x >> 4) {
        for cz in (area.min.z >> 4)..=(area.max.z >> 4) {
            let Some(chunk) = world.chunk(ChunkPos { x: cx, z: cz }) else {
                continue;
            };
            let sections = chunk.sections();
            for x in (cx * 16).max(area.min.x)..=(cx * 16 + 15).min(area.max.x) {
                for z in (cz * 16).max(area.min.z)..=(cz * 16 + 15).min(area.max.z) {
                    let blocks = ColumnIter {
                        sections,
                        min_y: world.min_y(),
                        lx: x & 15,
                        lz: z & 15,
                        y: y_hi,
                        y_lo,
                    };
                    cols[((z - z0) * w + (x - x0)) as usize] = column(&mut palette, blocks);
                }
            }
        }
    }

    let mut img = Image::new(iw as u32, ih as u32, BACKGROUND);
    img.fill_rect(0, 0, iw, mt, MARGIN_BG, 255);
    img.fill_rect(0, 0, ml, ih, MARGIN_BG, 255);
    let ground = |x: i32, z: i32| -> Option<i32> {
        if x < 0 || z < 0 || x >= w || z >= d {
            return None;
        }
        cols[(z * w + x) as usize].and_then(|c| c.ground)
    };
    for z in 0..d {
        for x in 0..w {
            let Some(c) = cols[(z * w + x) as usize] else {
                continue;
            };
            let mut rgb = c.rgb;
            if let Some(h) = c.ground {
                let slope =
                    ground(x, z - 1).map_or(0, |n| h - n) + ground(x - 1, z).map_or(0, |n| h - n);
                rgb = shade(rgb, (256 + (slope * 2).clamp(-72, 72)) as u32);
            }
            img.fill_rect(ml + x * s, mt + z * s, s, s, rgb, 255);
        }
    }

    if opts.grid {
        for x in area.min.x..=area.max.x + 1 {
            if x.rem_euclid(SECTION_SIZE) == 0 {
                img.fill_rect(ml + (x - x0) * s, mt, 1, d * s, GRID, GRID_ALPHA);
            }
        }
        for z in area.min.z..=area.max.z + 1 {
            if z.rem_euclid(SECTION_SIZE) == 0 {
                img.fill_rect(ml, mt + (z - z0) * s, w * s, 1, GRID, GRID_ALPHA);
            }
        }
    }
    if opts.coords {
        // Label every 16th line, or every 32nd... when the labels would not fit.
        let widest = label_w(area.min.x)
            .max(label_w(area.max.x))
            .max(label_w(area.max.z));
        let mut step = 16;
        while step * s < widest + 6 && step < 1 << 20 {
            step *= 2;
        }
        for x in area.min.x..=area.max.x {
            if x.rem_euclid(step) == 0 {
                let px = ml + (x - x0) * s;
                let t = x.to_string();
                if px + 2 + super::font::text_width(&t, text_scale) > iw {
                    continue;
                }
                img.text(px + 2, 3, &t, text_scale, AXIS_TEXT, None);
                img.fill_rect(px, 0, 1, mt, AXIS_TEXT, 120);
            }
        }
        for z in area.min.z..=area.max.z {
            if z.rem_euclid(step) == 0 {
                let py = mt + (z - z0) * s;
                if py + 2 + super::font::GLYPH_H * text_scale > ih {
                    continue;
                }
                let t = z.to_string();
                let tx = ml - 3 - super::font::text_width(&t, text_scale);
                img.text(tx, py + 2, &t, text_scale, AXIS_TEXT, None);
                img.fill_rect(0, py, ml, 1, AXIS_TEXT, 120);
            }
        }
        img.text(3, 3, "N", text_scale, AXIS_TEXT, None);
    }

    let proj = TopProjector { ml, mt, x0, z0, s };
    let style = Style {
        line: (s / 3).clamp(1, 4),
        dot: (s / 2 + 1).clamp(2, 6),
        text_scale,
    };
    let mut marks = Vec::new();
    if opts.entities {
        marks = overlay::entity_overlays(world, Some(&area));
    }
    marks.extend_from_slice(overlays);
    overlay::draw(&mut img, &proj, style, &marks);
    Ok(Rendered {
        image: img,
        unknown: palette.into_unknown(),
    })
}

/// Composite one column front to back. `None` if nothing is drawn there.
fn column(palette: &mut Palette, blocks: impl Iterator<Item = (i32, BlockId)>) -> Option<Column> {
    // Accumulated colour (times 255) and remaining transmittance (0-255).
    let mut acc = [0u32; 3];
    let mut trans = 255u32;
    let mut ground = None;
    let mut layers = 0;
    let mut any = false;
    for (y, id) in blocks {
        let Some(look) = palette.look(id) else {
            continue;
        };
        palette.count(id, &look);
        any = true;
        let full = look.shape.covers_footprint();
        if full && ground.is_none() {
            ground = Some(y * 16 + i32::from(look.shape.max[1]));
        }
        let mut alpha = u32::from(look.alpha);
        if !full {
            alpha = alpha * PARTIAL_COVER / 255;
        }
        let contrib = trans * alpha / 255;
        for (a, c) in acc.iter_mut().zip(look.rgb) {
            *a += u32::from(c) * contrib;
        }
        trans = trans * (255 - alpha) / 255;
        layers += 1;
        if trans == 0 || layers >= MAX_LAYERS {
            break;
        }
    }
    if !any {
        return None;
    }
    let mut rgb = [0u8; 3];
    for i in 0..3 {
        rgb[i] = ((acc[i] + u32::from(BACKGROUND[i]) * trans) / 255).min(255) as u8;
    }
    Some(Column { rgb, ground })
}

/// The blocks of one column from `y` down to `y_lo`, skipping untouched sections.
struct ColumnIter<'a> {
    sections: &'a [Option<Box<Section>>],
    min_y: i32,
    lx: i32,
    lz: i32,
    y: i32,
    y_lo: i32,
}

impl Iterator for ColumnIter<'_> {
    type Item = (i32, BlockId);

    fn next(&mut self) -> Option<(i32, BlockId)> {
        while self.y >= self.y_lo {
            let y = self.y;
            let si = ((y - self.min_y) >> 4) as usize;
            match self.sections.get(si).and_then(|s| s.as_deref()) {
                None => {
                    // Jump to the top of the section below.
                    self.y = self.min_y + si as i32 * SECTION_SIZE - 1;
                }
                Some(sec) => {
                    self.y -= 1;
                    let i = (((y & 15) << 8) | (self.lz << 4) | self.lx) as usize;
                    let id = sec.blocks()[i];
                    if id != BlockId::AIR {
                        return Some((y, id));
                    }
                }
            }
        }
        None
    }
}

struct TopProjector {
    ml: i32,
    mt: i32,
    x0: i32,
    z0: i32,
    s: i32,
}

impl TopProjector {
    fn px(&self, x: f64, z: f64) -> (i32, i32) {
        let s = f64::from(self.s);
        (
            self.ml + ((x - f64::from(self.x0)) * s).floor() as i32,
            self.mt + ((z - f64::from(self.z0)) * s).floor() as i32,
        )
    }
}

impl Projector for TopProjector {
    fn project(&self, p: [f64; 3]) -> (i32, i32) {
        self.px(p[0], p[2])
    }

    fn box_edges(&self, b: &BlockBox) -> Vec<((i32, i32), (i32, i32))> {
        let (x0, y0) = self.px(f64::from(b.min.x), f64::from(b.min.z));
        let (x1, y1) = self.px(f64::from(b.max.x + 1), f64::from(b.max.z + 1));
        let (x1, y1) = (x1 - 1, y1 - 1);
        vec![
            ((x0, y0), (x1, y0)),
            ((x1, y0), (x1, y1)),
            ((x1, y1), (x0, y1)),
            ((x0, y1), (x0, y0)),
        ]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render::image::mix;
    use crate::render::overlay::colors;
    use crate::version::looks;
    use crate::world::{BlockPos, BlockState};

    fn look(s: &str) -> looks::BlockLook {
        looks::look(&BlockState::parse(s).unwrap()).unwrap()
    }

    fn plain(scale: u32, area: Option<BlockBox>) -> TopDown {
        TopDown {
            area,
            scale,
            grid: false,
            coords: false,
            entities: false,
        }
    }

    /// A flat 4x4 stone floor at `y`.
    fn floor(y: i32) -> (World, BlockBox) {
        let mut w = World::new("plains");
        let stone = w.block_str("stone").unwrap();
        let b = BlockBox::new(BlockPos::new(0, y, 0), BlockPos::new(3, y, 3));
        w.fill(b, stone).unwrap();
        (w, b)
    }

    #[test]
    fn flat_ground_has_its_table_colour() {
        let (w, b) = floor(10);
        let r = top_down(&w, &plain(2, None), &[]).unwrap();
        assert_eq!((r.image.width(), r.image.height()), (8, 8));
        // Interior pixels have neighbours at the same height: no shading.
        assert_eq!(r.image.get(3, 3), Some(look("stone").rgb));
        assert!(r.unknown.is_empty());
        let _ = b;
    }

    #[test]
    fn water_is_translucent_over_the_ground() {
        let (mut w, b) = floor(10);
        let water = w.block_str("water").unwrap();
        w.fill(
            BlockBox::new(b.min.offset(0, 1, 0), b.max.offset(0, 1, 0)),
            water,
        )
        .unwrap();
        let r = top_down(&w, &plain(1, None), &[]).unwrap();
        let px = r.image.get(1, 1).unwrap();
        let (wl, sl) = (look("water"), look("stone"));
        assert_ne!(px, wl.rgb);
        assert_ne!(px, sl.rgb);
        // Exactly one water layer over stone.
        let expected = mix(sl.rgb, wl.rgb, wl.alpha);
        for i in 0..3 {
            assert!(
                (i32::from(px[i]) - i32::from(expected[i])).abs() <= 1,
                "{px:?} vs {expected:?}"
            );
        }
    }

    #[test]
    fn step_edge_facing_the_light_is_brighter() {
        let (mut w, b) = floor(10);
        let stone = w.block_str("stone").unwrap();
        // A one-block step up on the east half.
        let step = BlockBox::new(BlockPos::new(2, 11, b.min.z), BlockPos::new(3, 11, b.max.z));
        w.fill(step, stone).unwrap();
        let r = top_down(
            &w,
            &plain(1, Some(BlockBox::new(b.min, b.max.offset(0, 1, 0)))),
            &[],
        )
        .unwrap();
        let flat = r.image.get(1, 2).unwrap();
        let edge = r.image.get(2, 2).unwrap();
        assert!(edge[0] > flat[0], "the step's west edge faces the light");
    }

    #[test]
    fn cut_away_area_shows_what_is_below() {
        let (mut w, b) = floor(10);
        let planks = w.block_str("oak_planks").unwrap();
        w.fill(
            BlockBox::new(b.min.offset(0, 4, 0), b.max.offset(0, 4, 0)),
            planks,
        )
        .unwrap();
        let roof = top_down(&w, &plain(1, None), &[]).unwrap();
        assert_eq!(roof.image.get(1, 1), Some(look("oak_planks").rgb));
        let cut = BlockBox::new(b.min, b.max.offset(0, 3, 0));
        let inside = top_down(&w, &plain(1, Some(cut)), &[]).unwrap();
        assert_eq!(inside.image.get(1, 1), Some(look("stone").rgb));
    }

    #[test]
    fn unknown_blocks_are_counted() {
        let (mut w, b) = floor(10);
        // (Every 26.3 block is in the generated table: a made-up one.)
        let odd = w.block_str("frobnite").unwrap();
        w.set_block(b.min.offset(0, 1, 0), odd).unwrap();
        let r = top_down(&w, &plain(1, None), &[]).unwrap();
        assert_eq!(r.unknown.get("minecraft:frobnite"), Some(&1));
    }

    #[test]
    fn overlays_are_drawn_where_their_blocks_are() {
        let (w, b) = floor(10);
        let p = b.min.offset(2, 0, 1);
        let opts = plain(8, None);
        let r = top_down(&w, &opts, &[Overlay::point(p).color(colors::RED)]).unwrap();
        let s = opts.scale as i32;
        let (cx, cy) = ((p.x - b.min.x) * s + s / 2, (p.z - b.min.z) * s + s / 2);
        assert_eq!(r.image.get(cx, cy), Some(colors::RED));
        let r2 = top_down(&w, &opts, &[Overlay::area(b).color(colors::CYAN)]).unwrap();
        assert_eq!(r2.image.get(0, 0), Some(colors::CYAN));
    }

    #[test]
    fn empty_world_is_an_error() {
        let w = World::new("plains");
        assert_eq!(
            top_down(&w, &TopDown::default(), &[]).unwrap_err(),
            RenderError::Empty
        );
    }

    #[test]
    fn same_world_gives_identical_png_bytes() {
        let (w, _) = floor(10);
        let a = top_down(&w, &TopDown::default(), &[])
            .unwrap()
            .image
            .to_png();
        let b = top_down(&w, &TopDown::default(), &[])
            .unwrap()
            .image
            .to_png();
        assert_eq!(a, b);
    }
}
