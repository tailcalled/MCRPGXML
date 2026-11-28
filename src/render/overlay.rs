//! Overlays: labelled marks that callers draw on top of a view, in world coordinates, e.g. a
//! site's footprint and name, a route, the spawn point. Layout uses them to show where things
//! went. Each view projects them its own way (see [`Projector`]).

use super::font;
use super::image::{Image, Rgb};
use crate::world::{BlockBox, BlockPos, World};

/// Colours that read well on terrain.
pub mod colors {
    use super::Rgb;
    pub const RED: Rgb = [235, 64, 52];
    pub const YELLOW: Rgb = [250, 214, 60];
    pub const CYAN: Rgb = [60, 220, 230];
    pub const MAGENTA: Rgb = [235, 80, 220];
    pub const WHITE: Rgb = [245, 245, 245];
    pub const ORANGE: Rgb = [250, 150, 40];
}

/// What an overlay marks.
#[derive(Debug, Clone, PartialEq)]
pub enum Mark {
    /// One block (drawn as a dot at its centre).
    Point(BlockPos),
    /// A box of blocks (drawn as its outline: the footprint from above, the edges obliquely).
    Area(BlockBox),
    /// A route through block centres.
    Path(Vec<BlockPos>),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Overlay {
    pub mark: Mark,
    pub label: Option<String>,
    pub color: Rgb,
}

impl Overlay {
    pub fn point(p: BlockPos) -> Self {
        Self::new(Mark::Point(p))
    }

    pub fn area(b: BlockBox) -> Self {
        Self::new(Mark::Area(b))
    }

    pub fn path(points: Vec<BlockPos>) -> Self {
        Self::new(Mark::Path(points))
    }

    fn new(mark: Mark) -> Self {
        Overlay {
            mark,
            label: None,
            color: colors::YELLOW,
        }
    }

    /// Builder: a text label next to the mark.
    pub fn label(mut self, text: &str) -> Self {
        self.label = Some(text.to_string());
        self
    }

    /// Builder: the mark's colour.
    pub fn color(mut self, c: Rgb) -> Self {
        self.color = c;
        self
    }
}

/// A point marker for every entity in `area` (all of them when `None`), labelled with its
/// custom name if it has one.
pub fn entity_overlays(world: &World, area: Option<&BlockBox>) -> Vec<Overlay> {
    let mut out = Vec::new();
    for (_, chunk) in world.chunks() {
        for e in chunk.entities() {
            let p = e.block_pos();
            if area.is_none_or(|a| a.contains(p)) {
                let mut o = Overlay::point(p).color(colors::MAGENTA);
                o.label = e.custom_name.clone();
                out.push(o);
            }
        }
    }
    out
}

/// How a view maps world positions to image pixels.
pub(super) trait Projector {
    /// The pixel of the world point `p` (block coordinates, fractional).
    fn project(&self, p: [f64; 3]) -> (i32, i32);
    /// The outline segments of a box of blocks.
    fn box_edges(&self, b: &BlockBox) -> Vec<((i32, i32), (i32, i32))>;
}

/// Line and marker sizes, from the view's pixels per block.
#[derive(Debug, Clone, Copy)]
pub(super) struct Style {
    pub line: i32,
    pub dot: i32,
    pub text_scale: i32,
}

const HALO: Rgb = [16, 16, 20];

fn centre(p: BlockPos) -> [f64; 3] {
    [
        f64::from(p.x) + 0.5,
        f64::from(p.y) + 0.5,
        f64::from(p.z) + 0.5,
    ]
}

/// Draw `overlays` in order (later ones on top), then their labels. A label that would cover
/// a point marker or an earlier label is moved up or down by a line or a few (a small fixed
/// number of tries).
pub(super) fn draw(img: &mut Image, proj: &dyn Projector, style: Style, overlays: &[Overlay]) {
    let mut placed: Vec<Rect> = Vec::new();
    let mut labels = Vec::new();
    for o in overlays {
        let anchor = match &o.mark {
            Mark::Point(p) => {
                let (x, y) = proj.project(centre(*p));
                let r = style.dot;
                img.fill_rect(x - r - 1, y - r - 1, 2 * r + 3, 2 * r + 3, HALO, 255);
                img.fill_rect(x - r, y - r, 2 * r + 1, 2 * r + 1, o.color, 255);
                placed.push(Rect {
                    x: x - r - 1,
                    y: y - r - 1,
                    w: 2 * r + 3,
                    h: 2 * r + 3,
                });
                Some((x + r + 3, y - font::GLYPH_H * style.text_scale / 2))
            }
            Mark::Area(b) => {
                let edges = proj.box_edges(b);
                for &(a, z) in &edges {
                    img.line(a, z, style.line + 2, HALO);
                }
                for &(a, z) in &edges {
                    img.line(a, z, style.line, o.color);
                }
                edges
                    .iter()
                    .flat_map(|&(a, z)| [a, z])
                    .min_by_key(|&(x, y)| (y, x))
                    .map(|(x, y)| (x + style.line + 2, y + style.line + 2))
            }
            Mark::Path(points) => {
                let px: Vec<(i32, i32)> = points.iter().map(|p| proj.project(centre(*p))).collect();
                for w in px.windows(2) {
                    img.line(w[0], w[1], style.line + 2, HALO);
                }
                for w in px.windows(2) {
                    img.line(w[0], w[1], style.line, o.color);
                }
                for &(x, y) in &px {
                    let r = style.line;
                    img.fill_rect(x - r, y - r, 2 * r + 1, 2 * r + 1, o.color, 255);
                }
                px.first()
                    .map(|&(x, y)| (x + style.line + 3, y + style.line + 3))
            }
        };
        if let (Some(text), Some(at)) = (&o.label, anchor) {
            labels.push((text, at, o.color));
        }
    }
    for (text, (x, y), color) in labels {
        {
            let ts = style.text_scale;
            let (w, h) = (
                font::text_width(text, ts) + 2 * ts,
                (font::GLYPH_H + 3) * ts,
            );
            let free = |dy: i32| {
                let r = Rect {
                    x: x - ts,
                    y: y + dy - ts,
                    w,
                    h,
                };
                (!placed.iter().any(|p| p.overlaps(&r))).then_some(r)
            };
            let (dy, rect) = [0, 1, -1, 2, -2, 3, -3]
                .iter()
                .find_map(|n| free(n * h).map(|r| (n * h, r)))
                .unwrap_or((
                    0,
                    Rect {
                        x: x - ts,
                        y: y - ts,
                        w,
                        h,
                    },
                ));
            placed.push(rect);
            img.text(x, y + dy, text, ts, color, Some(HALO));
        }
    }
}

#[derive(Debug, Clone, Copy)]
struct Rect {
    x: i32,
    y: i32,
    w: i32,
    h: i32,
}

impl Rect {
    fn overlaps(&self, o: &Rect) -> bool {
        self.x < o.x + o.w && o.x < self.x + self.w && self.y < o.y + o.h && o.y < self.y + self.h
    }
}
