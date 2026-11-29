//! The oblique view: a 2:1 isometric picture of one box of the world (a building, a site),
//! for checking how a built thing looks.
//!
//! The camera looks down along the diagonal from one corner of the box ([`Facing`]); a block
//! cell is a hexagon `4 * cell` pixels wide and tall, its top face lit, its two side faces
//! darker. Blocks are drawn as boxes (their rough [`BlockShape`]) in flat colours.
//!
//! Drawing order: with the camera on the `(+1, +1, +1)` diagonal of the rotated box, cells with
//! the same `x + y + z` project to a perfect hexagonal tiling (no overlaps), and a cell can only
//! hide cells with a smaller sum. Painting by increasing sum is therefore exact, also for the
//! smaller boxes inside cells. Faces against an opaque full neighbour are skipped (they would
//! be painted over anyway), and so are faces between two cells of the same translucent block
//! (so a pond is one sheet of water, not a stack of cubes).
//!
//! Each box's pixels are computed once per shape by casting a ray through every pixel centre
//! (the "sprite"), which is exact for any box and needs no polygon code.

use std::collections::BTreeMap;

use super::image::{Image, Rgb, shade};
use super::overlay::{self, Overlay, Projector, Style};
use super::{Palette, RenderError, Rendered};
use crate::version::looks::{BlockLook, BlockShape};
use crate::world::{BlockBox, BlockId, BlockPos, World};

pub const BACKGROUND: Rgb = [40, 44, 52];
const MAX_PIXELS: u64 = 64 << 20;

/// Where the camera stands, looking at the box from above that corner.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Facing {
    #[default]
    SouthEast,
    SouthWest,
    NorthWest,
    NorthEast,
}

impl Facing {
    pub const ALL: [Facing; 4] = [
        Facing::SouthEast,
        Facing::SouthWest,
        Facing::NorthWest,
        Facing::NorthEast,
    ];

    /// `se`, `sw`, `nw`, `ne` (for file names and the CLI).
    pub fn short(self) -> &'static str {
        match self {
            Facing::SouthEast => "se",
            Facing::SouthWest => "sw",
            Facing::NorthWest => "nw",
            Facing::NorthEast => "ne",
        }
    }
}

/// Options for [`oblique`].
#[derive(Debug, Clone, PartialEq)]
pub struct Oblique {
    pub area: BlockBox,
    /// A block cell is `4 * cell` pixels wide; at least 1.
    pub cell: u32,
    pub facing: Facing,
    /// Mark entities (and label named ones).
    pub entities: bool,
    /// Darken the edges of every face (makes single blocks countable).
    pub edges: bool,
}

impl Oblique {
    /// A view of `area` from the south-east, with a cell size that makes the image about
    /// 1200 pixels wide (between 1 and 8).
    pub fn of(area: BlockBox) -> Self {
        let span = (area.max.x - area.min.x + 1) + (area.max.z - area.min.z + 1);
        Oblique {
            area,
            cell: (1200 / (2 * span.max(1))).clamp(1, 8) as u32,
            facing: Facing::SouthEast,
            entities: true,
            edges: true,
        }
    }
}

/// Which face of a box a sprite pixel shows (in the rotated frame the camera sees +x, +y, +z).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Face {
    /// +y
    Top,
    /// +z: the lower-left face.
    Left,
    /// +x: the lower-right face.
    Right,
}

/// The pixels of one box shape, relative to the projection of its cell's corner.
#[derive(Debug, Clone)]
struct Sprite {
    pixels: Vec<(i32, i32, Face, bool)>,
}

/// The box rotated into the camera frame, cell coordinates in sixteenths.
fn rotate_shape(s: BlockShape, f: Facing) -> BlockShape {
    let [x0, y0, z0] = s.min;
    let [x1, y1, z1] = s.max;
    let (lx, lz) = match f {
        Facing::SouthEast => ((x0, x1), (z0, z1)),
        Facing::SouthWest => ((z0, z1), (16 - x1, 16 - x0)),
        Facing::NorthWest => ((16 - x1, 16 - x0), (16 - z1, 16 - z0)),
        Facing::NorthEast => ((16 - z1, 16 - z0), (x0, x1)),
    };
    BlockShape::new([lx.0, y0, lz.0], [lx.1, y1, lz.1])
}

/// Cast a ray along the view diagonal through every pixel centre of a cell's hexagon and keep
/// the face of `shapes` (one box, or a stair's two) nearest the camera.
fn sprite(shapes: &[BlockShape], k: i32) -> Sprite {
    let size = 4 * k;
    let mut faces: Vec<Option<Face>> = vec![None; (size * size) as usize];
    for py in 0..size {
        for px in 0..size {
            // Screen offset from the projection of the cell's (0, 0, 0) corner.
            let sx = f64::from(px - 2 * k) + 0.5;
            let sy = f64::from(py - 2 * k) + 0.5;
            // sx = 2k (x - z), sy = k (x + z) - 2k y; the ray is p + t (1, 1, 1).
            let (a, b) = (sx / f64::from(2 * k), sy / f64::from(k));
            let p = [(a + b) / 2.0, 0.0, (b - a) / 2.0];
            let mut best: Option<(f64, Face)> = None;
            for shape in shapes {
                let lo = shape.min.map(|v| f64::from(v) / 16.0);
                let hi = shape.max.map(|v| f64::from(v) / 16.0);
                let enter = (0..3).map(|i| lo[i] - p[i]).fold(f64::MIN, f64::max);
                let exits = [hi[0] - p[0], hi[1] - p[1], hi[2] - p[2]];
                let exit = exits.iter().copied().fold(f64::MAX, f64::min);
                if exit > enter && best.is_none_or(|(t, _)| exit > t) {
                    // The camera is at t = +inf, so the visible point is where the ray leaves
                    // the box: the smallest exit, on the + face of that axis.
                    let face = if exits[1] <= exits[0] && exits[1] <= exits[2] {
                        Face::Top
                    } else if exits[2] <= exits[0] {
                        Face::Left
                    } else {
                        Face::Right
                    };
                    best = Some((exit, face));
                }
            }
            if let Some((_, face)) = best {
                faces[(py * size + px) as usize] = Some(face);
            }
        }
    }
    let at = |x: i32, y: i32| {
        if x < 0 || y < 0 || x >= size || y >= size {
            None
        } else {
            faces[(y * size + x) as usize]
        }
    };
    let mut pixels = Vec::new();
    for py in 0..size {
        for px in 0..size {
            if let Some(f) = at(px, py) {
                let edge = [(-1, 0), (1, 0), (0, -1), (0, 1)]
                    .iter()
                    .any(|(dx, dy)| at(px + dx, py + dy) != Some(f));
                pixels.push((px - 2 * k, py - 2 * k, f, edge));
            }
        }
    }
    Sprite { pixels }
}

/// The camera frame of one view: rotation, extents and screen placement.
struct Frame {
    area: BlockBox,
    facing: Facing,
    /// Extents in the rotated frame (x', y, z').
    lx: i32,
    ly: i32,
    lz: i32,
    k: i32,
    ox: i32,
    oy: i32,
}

impl Frame {
    fn new(area: BlockBox, facing: Facing, k: i32, margin: i32) -> Self {
        let wx = area.max.x - area.min.x + 1;
        let wz = area.max.z - area.min.z + 1;
        let (lx, lz) = match facing {
            Facing::SouthEast | Facing::NorthWest => (wx, wz),
            Facing::SouthWest | Facing::NorthEast => (wz, wx),
        };
        let ly = area.max.y - area.min.y + 1;
        Frame {
            area,
            facing,
            lx,
            ly,
            lz,
            k,
            ox: margin + 2 * k * lz,
            oy: margin + 2 * k * ly,
        }
    }

    fn size(&self, margin: i32) -> (i32, i32) {
        let span = self.lx + self.lz;
        (
            2 * margin + 2 * self.k * span,
            2 * margin + self.k * span + 2 * self.k * self.ly,
        )
    }

    /// The world block of rotated cell `(x, y, z)`.
    fn world(&self, x: i32, y: i32, z: i32) -> BlockPos {
        let (wx, wz) = (
            self.area.max.x - self.area.min.x + 1,
            self.area.max.z - self.area.min.z + 1,
        );
        let (dx, dz) = match self.facing {
            Facing::SouthEast => (x, z),
            Facing::SouthWest => (wx - 1 - z, x),
            Facing::NorthWest => (wx - 1 - x, wz - 1 - z),
            Facing::NorthEast => (z, wz - 1 - x),
        };
        BlockPos::new(
            self.area.min.x + dx,
            self.area.min.y + y,
            self.area.min.z + dz,
        )
    }

    /// A world point (fractional block coordinates) in the rotated frame.
    fn local(&self, p: [f64; 3]) -> [f64; 3] {
        let (wx, wz) = (
            f64::from(self.area.max.x - self.area.min.x + 1),
            f64::from(self.area.max.z - self.area.min.z + 1),
        );
        let (dx, dy, dz) = (
            p[0] - f64::from(self.area.min.x),
            p[1] - f64::from(self.area.min.y),
            p[2] - f64::from(self.area.min.z),
        );
        let (x, z) = match self.facing {
            Facing::SouthEast => (dx, dz),
            Facing::SouthWest => (dz, wx - dx),
            Facing::NorthWest => (wx - dx, wz - dz),
            Facing::NorthEast => (wz - dz, dx),
        };
        [x, dy, z]
    }

    /// Screen position of a rotated-frame point.
    fn screen(&self, l: [f64; 3]) -> (i32, i32) {
        let k = f64::from(self.k);
        (
            self.ox + (2.0 * k * (l[0] - l[2])).round() as i32,
            self.oy + (k * (l[0] + l[2]) - 2.0 * k * l[1]).round() as i32,
        )
    }
}

impl Projector for Frame {
    fn project(&self, p: [f64; 3]) -> (i32, i32) {
        self.screen(self.local(p))
    }

    fn box_edges(&self, b: &BlockBox) -> Vec<((i32, i32), (i32, i32))> {
        let lo = [f64::from(b.min.x), f64::from(b.min.y), f64::from(b.min.z)];
        let hi = [
            f64::from(b.max.x + 1),
            f64::from(b.max.y + 1),
            f64::from(b.max.z + 1),
        ];
        let corner = |i: usize| {
            [
                if i & 1 == 0 { lo[0] } else { hi[0] },
                if i & 2 == 0 { lo[1] } else { hi[1] },
                if i & 4 == 0 { lo[2] } else { hi[2] },
            ]
        };
        let mut edges = Vec::new();
        for i in 0..8 {
            for bit in [1, 2, 4] {
                if i & bit == 0 {
                    edges.push((self.project(corner(i)), self.project(corner(i | bit))));
                }
            }
        }
        edges
    }
}

/// Face brightness (out of 256) in the camera frame: light from the upper left.
fn face_light(f: Face) -> u32 {
    match f {
        Face::Top => 256,
        Face::Left => 208,
        Face::Right => 168,
    }
}

/// Render the oblique view of `opts.area` with `overlays` drawn on top.
pub fn oblique(
    world: &World,
    opts: &Oblique,
    overlays: &[Overlay],
) -> Result<Rendered, RenderError> {
    let k = opts.cell.max(1) as i32;
    let margin = 4 * k + 8;
    let frame = Frame::new(opts.area, opts.facing, k, margin);
    let (iw, ih) = frame.size(margin);
    if u64::from(iw as u32) * u64::from(ih as u32) > MAX_PIXELS {
        return Err(RenderError::TooLarge {
            width: iw as u32,
            height: ih as u32,
        });
    }
    let mut img = Image::new(iw as u32, ih as u32, BACKGROUND);
    let mut palette = Palette::new(world);
    let mut sprites: BTreeMap<(BlockShape, Option<BlockShape>), Sprite> = BTreeMap::new();
    let (lx, ly, lz) = (frame.lx, frame.ly, frame.lz);
    let inside = |x: i32, y: i32, z: i32| x < lx && y < ly && z < lz;

    for sum in 0..(lx + ly + lz - 2) {
        for y in 0..ly.min(sum + 1) {
            for x in 0..lx.min(sum - y + 1) {
                let z = sum - y - x;
                if z >= lz {
                    continue;
                }
                let id = world.get_block(frame.world(x, y, z));
                if id == BlockId::AIR {
                    continue;
                }
                let Some(look) = palette.look(id) else {
                    continue;
                };
                // Which of the three camera-facing faces may show.
                let mut show = [true; 3]; // Top, Left (+z), Right (+x)
                if look.shape.is_full() {
                    let neighbours = [(x, y + 1, z), (x, y, z + 1), (x + 1, y, z)];
                    for (i, &(nx, ny, nz)) in neighbours.iter().enumerate() {
                        if inside(nx, ny, nz) {
                            let nid = world.get_block(frame.world(nx, ny, nz));
                            show[i] = !hides(&mut palette, nid, id, &look);
                        }
                    }
                    if !show.iter().any(|s| *s) {
                        continue;
                    }
                }
                palette.count(id, &look);
                let shape = rotate_shape(look.shape, opts.facing);
                let part = look.part.map(|p| rotate_shape(p, opts.facing));
                let sprite = sprites.entry((shape, part)).or_insert_with(|| {
                    let mut shapes = vec![shape];
                    shapes.extend(part);
                    sprite(&shapes, k)
                });
                let (cx, cy) = frame.screen([f64::from(x), f64::from(y), f64::from(z)]);
                for &(dx, dy, face, edge) in &sprite.pixels {
                    let fi = match face {
                        Face::Top => 0,
                        Face::Left => 1,
                        Face::Right => 2,
                    };
                    if !show[fi] {
                        continue;
                    }
                    let mut light = face_light(face);
                    if edge && opts.edges {
                        light = light * 220 / 256;
                    }
                    img.blend(cx + dx, cy + dy, shade(look.rgb, light), look.alpha);
                }
            }
        }
    }

    let style = Style {
        line: (k / 2).clamp(1, 3),
        dot: k.clamp(2, 5),
        text_scale: if k >= 3 { 2 } else { 1 },
    };
    let mut marks = Vec::new();
    if opts.entities {
        marks = overlay::entity_overlays(world, Some(&opts.area));
    }
    marks.extend_from_slice(overlays);
    overlay::draw(&mut img, &frame, style, &marks);
    Ok(Rendered {
        image: img,
        unknown: palette.into_unknown(),
    })
}

/// Whether neighbour `nid` hides the face of block `id` that touches it.
fn hides(palette: &mut Palette, nid: BlockId, id: BlockId, look: &BlockLook) -> bool {
    if nid == BlockId::AIR {
        return false;
    }
    match palette.look(nid) {
        Some(n) => (n.shape.is_full() && n.alpha == 255) || (nid == id && look.alpha < 255),
        None => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::version::looks;
    use crate::world::BlockState;

    fn rgb(s: &str) -> Rgb {
        looks::look(&BlockState::parse(s).unwrap()).unwrap().rgb
    }

    fn opts(area: BlockBox, cell: u32, facing: Facing) -> Oblique {
        Oblique {
            area,
            cell,
            facing,
            entities: false,
            edges: false,
        }
    }

    #[test]
    fn full_cube_sprite_is_a_hexagon_of_three_faces() {
        let k = 4;
        let s = sprite(&[BlockShape::FULL], k);
        let count = |f: Face| s.pixels.iter().filter(|p| p.2 == f).count();
        // The top rhombus and the two side parallelograms each cover 4k^2 pixels.
        let n = (4 * k * k) as usize;
        assert_eq!(
            (count(Face::Top), count(Face::Left), count(Face::Right)),
            (n, n, n)
        );
        // The top face is above the side faces; left is left of right.
        let mean = |f: Face, i: usize| {
            let v: Vec<i32> = s
                .pixels
                .iter()
                .filter(|p| p.2 == f)
                .map(|p| if i == 0 { p.0 } else { p.1 })
                .collect();
            v.iter().sum::<i32>() / v.len() as i32
        };
        assert!(mean(Face::Top, 1) < mean(Face::Left, 1));
        assert!(mean(Face::Left, 0) < mean(Face::Right, 0));
    }

    #[test]
    fn smaller_shapes_cover_fewer_pixels() {
        let full = sprite(&[BlockShape::FULL], 3).pixels.len();
        let slab = sprite(&[BlockShape::SLAB_BOTTOM], 3).pixels.len();
        let plant = sprite(&[BlockShape::PLANT], 3).pixels.len();
        assert!(full > slab && slab > plant && plant > 0);
    }

    #[test]
    fn a_single_block_shows_its_colour_on_top_and_darker_sides() {
        let mut w = World::new("plains");
        let p = BlockPos::new(3, 5, 7);
        let id = w.block_str("gold_block").unwrap();
        w.set_block(p, id).unwrap();
        let o = opts(BlockBox::new(p, p), 4, Facing::SouthEast);
        let r = oblique(&w, &o, &[]).unwrap();
        let frame = Frame::new(o.area, o.facing, 4, 4 * 4 + 8);
        // Centre of the top face, and points inside the left and right faces.
        let top = frame.screen([0.5, 1.0, 0.5]);
        let left = frame.screen([0.3, 0.5, 1.0]);
        let right = frame.screen([1.0, 0.5, 0.3]);
        let gold = rgb("gold_block");
        assert_eq!(r.image.get(top.0, top.1), Some(gold));
        assert_eq!(r.image.get(left.0, left.1), Some(shade(gold, 208)));
        assert_eq!(r.image.get(right.0, right.1), Some(shade(gold, 168)));
    }

    #[test]
    fn every_rotation_draws_blocks_where_it_projects_them() {
        let mut w = World::new("plains");
        let stone = w.block_str("stone").unwrap();
        let gold = w.block_str("gold_block").unwrap();
        let area = BlockBox::new(BlockPos::new(0, 0, 0), BlockPos::new(4, 2, 1));
        w.fill(BlockBox::new(area.min, area.max.offset(0, -2, 0)), stone)
            .unwrap();
        // One marker block on the east end, on top of the floor.
        let g = BlockPos::new(area.max.x, area.min.y + 1, area.min.z);
        w.set_block(g, gold).unwrap();
        let k = 3;
        let mut images = Vec::new();
        for f in Facing::ALL {
            let img = oblique(&w, &opts(area, k as u32, f), &[]).unwrap().image;
            let frame = Frame::new(area, f, k, 4 * k + 8);
            let top = [
                f64::from(g.x) + 0.5,
                f64::from(g.y) + 1.0,
                f64::from(g.z) + 0.5,
            ];
            let (x, y) = frame.project(top);
            assert_eq!(img.get(x, y), Some(rgb("gold_block")), "{f:?}");
            images.push(img);
        }
        assert_eq!(
            images[0].width(),
            images[1].width(),
            "same span from every side"
        );
        assert_ne!(images[0], images[2], "opposite sides look different");
        // Frame::world and Frame::local agree for every rotation.
        for f in Facing::ALL {
            let fr = Frame::new(area, f, 2, 0);
            for (x, y, z) in [(0, 0, 0), (1, 2, 0), (fr.lx - 1, 0, fr.lz - 1)] {
                let wp = fr.world(x, y, z);
                let c = [
                    f64::from(wp.x) + 0.5,
                    f64::from(wp.y) + 0.5,
                    f64::from(wp.z) + 0.5,
                ];
                let l = fr.local(c);
                assert_eq!(
                    l,
                    [f64::from(x) + 0.5, f64::from(y) + 0.5, f64::from(z) + 0.5],
                    "{f:?}"
                );
            }
        }
    }

    #[test]
    fn same_world_gives_identical_png_bytes() {
        let mut w = World::new("plains");
        let id = w.block_str("oak_planks").unwrap();
        let area = BlockBox::new(BlockPos::new(0, 0, 0), BlockPos::new(3, 3, 3));
        w.fill(area, id).unwrap();
        let a = oblique(&w, &Oblique::of(area), &[]).unwrap().image.to_png();
        let b = oblique(&w, &Oblique::of(area), &[]).unwrap().image.to_png();
        assert_eq!(a, b);
    }
}
