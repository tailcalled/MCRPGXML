//! An RGB raster with the few drawing operations the views and overlays need: blended pixels,
//! rectangles, thick lines and outlined text. Coordinates are `i32`; anything outside the image
//! is clipped silently. All arithmetic is integer, so the same calls give the same pixels.

use super::font;
use super::png;

pub type Rgb = [u8; 3];

/// `c` scaled by `f / 256` (clamped to 255).
pub fn shade(c: Rgb, f: u32) -> Rgb {
    c.map(|v| (u32::from(v) * f / 256).min(255) as u8)
}

/// `src` over `dst` with opacity `alpha` (0-255), rounded.
pub fn mix(dst: Rgb, src: Rgb, alpha: u8) -> Rgb {
    let a = u32::from(alpha);
    let mut out = [0u8; 3];
    for i in 0..3 {
        out[i] = ((u32::from(src[i]) * a + u32::from(dst[i]) * (255 - a) + 127) / 255) as u8;
    }
    out
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Image {
    width: u32,
    height: u32,
    pixels: Vec<Rgb>,
}

impl Image {
    /// A `width` x `height` image filled with `bg` (both sides at least 1).
    pub fn new(width: u32, height: u32, bg: Rgb) -> Self {
        let (width, height) = (width.max(1), height.max(1));
        Image {
            width,
            height,
            pixels: vec![bg; width as usize * height as usize],
        }
    }

    pub fn width(&self) -> u32 {
        self.width
    }

    pub fn height(&self) -> u32 {
        self.height
    }

    fn index(&self, x: i32, y: i32) -> Option<usize> {
        (x >= 0 && y >= 0 && (x as u32) < self.width && (y as u32) < self.height)
            .then(|| y as usize * self.width as usize + x as usize)
    }

    /// The pixel at `(x, y)`, or `None` outside the image.
    pub fn get(&self, x: i32, y: i32) -> Option<Rgb> {
        self.index(x, y).map(|i| self.pixels[i])
    }

    pub fn set(&mut self, x: i32, y: i32, c: Rgb) {
        if let Some(i) = self.index(x, y) {
            self.pixels[i] = c;
        }
    }

    /// Draw `c` over the pixel with opacity `alpha`.
    pub fn blend(&mut self, x: i32, y: i32, c: Rgb, alpha: u8) {
        if let Some(i) = self.index(x, y) {
            self.pixels[i] = if alpha == 255 {
                c
            } else {
                mix(self.pixels[i], c, alpha)
            };
        }
    }

    pub fn fill_rect(&mut self, x: i32, y: i32, w: i32, h: i32, c: Rgb, alpha: u8) {
        for yy in y.max(0)..(y + h).min(self.height as i32) {
            for xx in x.max(0)..(x + w).min(self.width as i32) {
                self.blend(xx, yy, c, alpha);
            }
        }
    }

    /// A rectangle outline `t` pixels thick, inside the rectangle.
    pub fn outline_rect(&mut self, x: i32, y: i32, w: i32, h: i32, t: i32, c: Rgb) {
        let t = t.max(1).min(w).min(h);
        self.fill_rect(x, y, w, t, c, 255);
        self.fill_rect(x, y + h - t, w, t, c, 255);
        self.fill_rect(x, y, t, h, c, 255);
        self.fill_rect(x + w - t, y, t, h, c, 255);
    }

    /// A line from `a` to `b` drawn with a square brush `t` pixels wide (Bresenham).
    pub fn line(&mut self, a: (i32, i32), b: (i32, i32), t: i32, c: Rgb) {
        let t = t.max(1);
        let off = (t - 1) / 2;
        let (mut x, mut y) = a;
        let (dx, dy) = ((b.0 - x).abs(), -(b.1 - y).abs());
        let (sx, sy) = ((b.0 - x).signum(), (b.1 - y).signum());
        let mut err = dx + dy;
        // Bresenham visits max(dx, dy) + 1 points; the cap is a hard guard.
        for _ in 0..=(dx.max(-dy) + 1) {
            self.fill_rect(x - off, y - off, t, t, c, 255);
            if (x, y) == b {
                break;
            }
            let e2 = 2 * err;
            if e2 >= dy {
                err += dy;
                x += sx;
            }
            if e2 <= dx {
                err += dx;
                y += sy;
            }
        }
    }

    /// Draw `text` with its top-left corner at `(x, y)`, each font pixel `scale` x `scale`
    /// image pixels, with a one-font-pixel `halo` around the letters for legibility.
    pub fn text(&mut self, x: i32, y: i32, text: &str, scale: i32, c: Rgb, halo: Option<Rgb>) {
        let s = scale.max(1);
        let draw = |img: &mut Image, dx: i32, dy: i32, col: Rgb| {
            for (n, ch) in text.chars().enumerate() {
                let gx = x + n as i32 * font::ADVANCE * s;
                for (row, bits) in font::glyph(ch).iter().enumerate() {
                    for col_i in 0..font::GLYPH_W {
                        if bits >> (font::GLYPH_W - 1 - col_i) & 1 == 1 {
                            img.fill_rect(
                                gx + col_i * s + dx,
                                y + row as i32 * s + dy,
                                s,
                                s,
                                col,
                                255,
                            );
                        }
                    }
                }
            }
        };
        if let Some(h) = halo {
            for (dx, dy) in [
                (-1, -1),
                (0, -1),
                (1, -1),
                (-1, 0),
                (1, 0),
                (-1, 1),
                (0, 1),
                (1, 1),
            ] {
                draw(self, dx * s, dy * s, h);
            }
        }
        draw(self, 0, 0, c);
    }

    /// Row-major RGB bytes.
    pub fn rgb_bytes(&self) -> Vec<u8> {
        self.pixels.iter().flatten().copied().collect()
    }

    pub fn to_png(&self) -> Vec<u8> {
        png::encode_rgb(self.width, self.height, &self.rgb_bytes())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mix_and_shade_round_as_expected() {
        assert_eq!(mix([0, 0, 0], [255, 255, 255], 128), [128, 128, 128]);
        assert_eq!(mix([10, 20, 30], [200, 100, 0], 255), [200, 100, 0]);
        assert_eq!(mix([10, 20, 30], [200, 100, 0], 0), [10, 20, 30]);
        assert_eq!(shade([100, 200, 255], 128), [50, 100, 127]);
        assert_eq!(shade([200, 200, 200], 512), [255, 255, 255]);
    }

    #[test]
    fn drawing_clips_at_the_edges() {
        let mut img = Image::new(4, 3, [0, 0, 0]);
        img.fill_rect(-5, -5, 100, 100, [9, 9, 9], 255);
        assert!(img.pixels.iter().all(|p| *p == [9, 9, 9]));
        img.set(-1, 0, [1, 1, 1]);
        img.line((-10, 1), (10, 1), 1, [5, 5, 5]);
        assert_eq!(img.get(0, 1), Some([5, 5, 5]));
        assert_eq!(img.get(3, 1), Some([5, 5, 5]));
        assert_eq!(img.get(4, 1), None);
    }

    #[test]
    fn line_reaches_both_ends() {
        let mut img = Image::new(10, 10, [0, 0, 0]);
        img.line((1, 2), (8, 7), 1, [255, 0, 0]);
        assert_eq!(img.get(1, 2), Some([255, 0, 0]));
        assert_eq!(img.get(8, 7), Some([255, 0, 0]));
    }

    #[test]
    fn text_draws_glyph_pixels() {
        let mut img = Image::new(12, 9, [0, 0, 0]);
        img.text(1, 1, "I", 1, [255, 255, 255], Some([1, 1, 1]));
        // `I`: top row 01110, so its middle column is lit and its corners are not.
        assert_eq!(img.get(1 + 2, 1), Some([255, 255, 255]));
        assert_eq!(img.get(1, 1), Some([1, 1, 1]), "halo next to the letter");
        assert_eq!(img.get(11, 8), Some([0, 0, 0]));
    }
}
