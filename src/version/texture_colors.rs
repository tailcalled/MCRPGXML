//! Generates the renderer's colour table (`data/26.3/block_colors.txt`, read by [`super::looks`])
//! from the game's own textures, read in place from the user's client jar
//! (`~/.minecraft/versions/26.3/26.3.jar`; nothing is downloaded or copied into the repo).
//! `rmlc gen-colors` runs it.
//!
//! For every block: its blockstate file (`assets/minecraft/blockstates/<id>.json`) names a
//! model for its first variant (or the first part of a multipart, a fence's post); the model
//! and its parents give the elements (boxes) and textures. The colour is the average of the
//! texture on the top face of the highest element (the top where it differs from the sides: a
//! log's rings, grass), else any face, else the model's `particle` texture (blocks the game
//! draws as entities: chests, signs). Faces the game tints by biome are multiplied by a
//! plains-like tint. The shape flag comes from the elements' bounding box (a flat layer, a
//! post, a small box, or crossed planes for a plant).
//!
//! Averaging: a cutout texture (pixels fully opaque or fully clear: leaves, flowers) averages
//! its opaque pixels and is drawn opaque; a translucent one (partly clear pixels, or a model
//! that forces translucency: glass, ice, stained glass) is averaged weighted by alpha, and its
//! alpha is the texture's mean alpha. [`OVERRIDES`] lists the few blocks where that misleads,
//! each with its reason.

use std::collections::BTreeMap;

use crate::render::png;
use crate::zip::Zip;

/// The client jar, relative to the home folder.
pub const CLIENT_JAR: &str = ".minecraft/versions/26.3/26.3.jar";

/// Hand overrides: `(id, line after the id, why)`. These replace whatever the textures give.
pub const OVERRIDES: &[(&str, &str, &str)] = &[
    // Invisible in game.
    ("barrier", "#000000 hidden", "invisible"),
    ("light", "#000000 hidden", "invisible"),
    ("structure_void", "#000000 hidden", "invisible"),
    (
        "moving_piston",
        "#000000 hidden",
        "a piston's moving part: never seen on its own",
    ),
    // Biome-tinted: the game multiplies a grey texture by the biome's colour, and the plain
    // product looks darker than the game shows it in daylight; a plains-like colour as seen.
    ("grass_block", "#77a548", "biome-tinted grass"),
    ("short_grass", "#6b9a43 plant", "biome-tinted grass"),
    ("tall_grass", "#6b9a43 plant", "biome-tinted grass"),
    ("fern", "#5e8a3c plant", "biome-tinted grass"),
    ("large_fern", "#5e8a3c plant", "biome-tinted grass"),
    ("bush", "#5d8f35 plant", "biome-tinted grass"),
    ("sugar_cane", "#95c165 plant", "biome-tinted grass"),
    ("oak_leaves", "#4f8a2a", "biome-tinted foliage"),
    ("jungle_leaves", "#3f8a1c", "biome-tinted foliage"),
    ("acacia_leaves", "#5a8a24", "biome-tinted foliage"),
    ("dark_oak_leaves", "#3e7020", "biome-tinted foliage"),
    ("mangrove_leaves", "#5c8a28", "biome-tinted foliage"),
    ("birch_leaves", "#5d7d3a", "tinted foliage (fixed colour)"),
    ("spruce_leaves", "#3d5d3d", "tinted foliage (fixed colour)"),
    ("vine", "#3f6a1c flat", "biome-tinted foliage"),
    (
        "leaf_litter",
        "#9b6f36 flat",
        "tinted by the biome's dry foliage colour",
    ),
    ("lily_pad", "#208030 flat", "tinted (fixed colour)"),
    // Its petals are a separate face the top doesn't show.
    ("sunflower", "#f2c51a plant", "the flower is a side face"),
    // The model has no faces to tint (only a particle texture); the plains water colour.
    (
        "water",
        "#3f76e4 a150",
        "biome-tinted, drawn by the fluid renderer",
    ),
    ("bubble_column", "#3f76e4 a150", "water with bubbles"),
    // Mob heads are drawn by an entity renderer: no model elements to measure.
    ("skeleton_skull", "#c8c8c8 small", "entity-rendered head"),
    (
        "wither_skeleton_skull",
        "#2a2a2a small",
        "entity-rendered head",
    ),
    ("zombie_head", "#4a7a3a small", "entity-rendered head"),
    ("creeper_head", "#5ea64e small", "entity-rendered head"),
    ("player_head", "#6b4b33 small", "entity-rendered head"),
    ("piglin_head", "#e3a092 small", "entity-rendered head"),
    ("dragon_head", "#1c1c1c small", "entity-rendered head"),
    // The bell itself is drawn by an entity renderer; its model is only the frame.
    ("bell", "#c9a533 small", "entity-rendered bell"),
    // Redstone dust is tinted by its power level; unpowered.
    ("redstone_wire", "#4b0000 flat", "tinted by power"),
];

/// Shape overrides: `(id, flag or "" for a full block, why)`, where a model's boxes mislead.
pub const SHAPES: &[(&str, &str, &str)] = &[
    ("brown_mushroom_block", "", "a full block made of six faces"),
    ("red_mushroom_block", "", "a full block made of six faces"),
    ("mushroom_stem", "", "a full block made of six faces"),
    ("repeater", "flat", "a slab with torches on it"),
    ("comparator", "flat", "a slab with torches on it"),
    ("daylight_detector", "flat", "a low slab"),
];

/// Blocks the game draws with an entity renderer whose model's particle texture misleads
/// (a bed's is oak planks): left to the family rules in `looks.rs` (a bed takes its wool's
/// colour, a shulker box its concrete's), so they are not written.
const ENTITY_FAMILIES: &[&str] = &[
    "_bed",
    "_banner",
    "_wall_banner",
    "_shulker_box",
    "_wall_head",
    "_wall_skull",
];

/// The tint the game multiplies a tinted face by, for a block in plains (or the fixed colour
/// of birch and spruce leaves and lily pads); `None` for blocks the game doesn't tint (a
/// model may mark faces `tintindex` that only some blocks using it are tinted on: cherry and
/// azalea leaves keep their texture's colours).
fn tint(id: &str) -> Option<[u32; 3]> {
    let hex = match id {
        "birch_leaves" => 0x80a755,
        "spruce_leaves" => 0x619961,
        "lily_pad" => 0x208030,
        "water_cauldron" => 0x3f76e4,
        "oak_leaves" | "jungle_leaves" | "acacia_leaves" | "dark_oak_leaves"
        | "mangrove_leaves" | "vine" => 0x77ab2f,
        "grass_block"
        | "short_grass"
        | "tall_grass"
        | "fern"
        | "large_fern"
        | "potted_fern"
        | "sugar_cane"
        | "bush"
        | "melon_stem"
        | "pumpkin_stem"
        | "attached_melon_stem"
        | "attached_pumpkin_stem" => 0x91bd59,
        _ => return None,
    };
    Some([(hex >> 16) & 0xff, (hex >> 8) & 0xff, hex & 0xff])
}

/// Generates the colour table's text for `blocks` (ids without `minecraft:`) from the jar's
/// bytes. Blocks with no texture to read are left out (the renderer derives or reports them).
pub fn generate(jar: &[u8], blocks: &[&str]) -> Result<String, String> {
    let zip = Zip::open(jar)?;
    let mut out = String::from(HEADER);
    out.push('\n');
    let overrides: BTreeMap<&str, (&str, &str)> = OVERRIDES
        .iter()
        .map(|&(id, line, why)| (id, (line, why)))
        .collect();
    let mut models = Models {
        zip: &zip,
        cache: BTreeMap::new(),
    };
    let mut textures: BTreeMap<String, Option<Avg>> = BTreeMap::new();
    // (Keyed by texture and the part of it a face shows.)
    for &id in blocks {
        if let Some((line, why)) = overrides.get(id) {
            out.push_str(&format!("{id:<32} {line}   # hand: {why}\n"));
            continue;
        }
        if ENTITY_FAMILIES.iter().any(|s| id.ends_with(s)) {
            continue;
        }
        let Some(mut look) = block_look(&mut models, id) else {
            continue;
        };
        if let Some(&(_, f, _)) = SHAPES.iter().find(|(s, _, _)| *s == id) {
            look.flag = (!f.is_empty()).then_some(f);
        }
        let plant = look.flag == Some("plant");
        let key = format!("{} {:?} {plant}", look.texture, look.region);
        let avg = textures
            .entry(key)
            .or_insert_with(|| {
                // (A region with nothing in it, a small bud's top half: the whole texture.)
                texture_avg(&zip, &look.texture, look.region, plant)
                    .or_else(|| texture_avg(&zip, &look.texture, [0, 0, 16, 16], plant))
            })
            .clone();
        let Some(avg) = avg else { continue };
        let mut rgb = avg.rgb;
        if let Some(t) = tint(id).filter(|_| look.tinted) {
            rgb = [0, 1, 2].map(|i| rgb[i] * t[i] / 255);
        }
        let alpha = if look.translucent || avg.translucent {
            avg.alpha
        } else {
            255
        };
        let mut line = format!(
            "{id:<32} #{:02x}{:02x}{:02x}",
            rgb[0].min(255),
            rgb[1].min(255),
            rgb[2].min(255)
        );
        if alpha < 250 {
            line.push_str(&format!(" a{}", alpha.max(20)));
        }
        if let Some(f) = look.flag {
            line.push(' ');
            line.push_str(f);
        }
        out.push_str(&line);
        out.push('\n');
    }
    Ok(out)
}

const HEADER: &str = "\
# Block colours for the map renderer (`rmlc render`), GENERATED from the game's textures by
# `rmlc gen-colors` (src/version/texture_colors.rs): each block's top-face texture (from its
# blockstate and model JSON in the client jar, ~/.minecraft/versions/26.3/26.3.jar, read in
# place), averaged (alpha-weighted where translucent; a flower's petals rather than its
# stem). The shape flag comes from the model's boxes. Lines marked `# hand:` are the hand
# overrides (`OVERRIDES` there, with the reason: biome-tinted grass and leaves, water, glass
# kept see-through, entity-drawn heads). Don't edit by hand: change the generator or its
# overrides and run `cargo run -- gen-colors` again (it reads the jar in under a second).
# A test checks every id is a 26.3 block.
#
# Format: `id #rrggbb [flag...]`. Flags:
#   a<N>    alpha 0-255 (translucent: water, glass, ice)
#   plant   drawn as a small bush-shaped box (flowers, grass, crops)
#   small   drawn as a small box (torches, lanterns, pots, heads)
#   flat    drawn as a thin layer (carpets, rails, petals)
#   post    drawn as a thin vertical post (fences, bars, rods)
#   hidden  never drawn (barriers, light blocks)
# Blocks not listed take a colour by the family rules in src/version/looks.rs (beds their
# wool, shulker boxes their concrete...), else a stable colour from the id (reported).
";

/// What a block's model says about its look.
struct Look {
    /// The texture's path in the jar (`assets/minecraft/textures/block/stone.png`).
    texture: String,
    /// The part of it the face shows (`uv`, in sixteenths of its first frame).
    region: [u8; 4],
    tinted: bool,
    translucent: bool,
    flag: Option<&'static str>,
}

/// A model with its parents folded in.
#[derive(Clone, Default)]
struct Model {
    textures: BTreeMap<String, Json>,
    elements: Option<Vec<Json>>,
}

struct Models<'z, 'a> {
    zip: &'z Zip<'a>,
    cache: BTreeMap<String, Option<Model>>,
}

impl Models<'_, '_> {
    /// A model by name (`minecraft:block/oak_stairs`, `block/stairs`), its parents' textures
    /// and elements folded in (the child's win). At most 16 parents deep.
    fn get(&mut self, name: &str) -> Option<Model> {
        let name = name.trim_start_matches("minecraft:").to_string();
        if let Some(m) = self.cache.get(&name) {
            return m.clone();
        }
        let mut chain: Vec<Json> = Vec::new();
        let mut at = name.clone();
        for _ in 0..16 {
            if at.starts_with("builtin/") {
                break;
            }
            let path = format!("assets/minecraft/models/{at}.json");
            let Some(Ok(bytes)) = self.zip.read(&path) else {
                break;
            };
            let Some(j) = Json::parse(&String::from_utf8_lossy(&bytes)) else {
                break;
            };
            let parent = j.get("parent").and_then(Json::str).map(str::to_string);
            chain.push(j);
            match parent {
                Some(p) => at = p.trim_start_matches("minecraft:").to_string(),
                None => break,
            }
        }
        let model = (!chain.is_empty()).then(|| {
            let mut m = Model::default();
            // Parents first, so the child overrides.
            for j in chain.iter().rev() {
                if let Some(Json::Obj(t)) = j.get("textures") {
                    for (k, v) in t {
                        m.textures.insert(k.clone(), v.clone());
                    }
                }
                if let Some(Json::Arr(e)) = j.get("elements") {
                    m.elements = Some(e.clone());
                }
            }
            m
        });
        self.cache.insert(name, model.clone());
        model
    }
}

/// The model a block is looked at by (and whether its shape can be read from it): the first
/// variant, but the upper half of a two-block plant (its flower) and the oldest stage of a
/// crop (a ripe field); of a multipart, the part always drawn (a fence's post), else the
/// first part (a vine's face, a petal patch).
fn first_model(states: &Json) -> Option<(String, bool)> {
    let pick = |v: &Json| -> Option<String> {
        let m = match v {
            Json::Arr(a) => a.first()?,
            other => other,
        };
        m.get("model").and_then(Json::str).map(str::to_string)
    };
    if let Some(Json::Obj(vs)) = states.get("variants") {
        let upper = vs.iter().find(|(k, _)| k.contains("half=upper"));
        let aged = vs.iter().rev().find(|(k, _)| k.contains("age="));
        let v = upper.or(aged).or(vs.first())?;
        return pick(&v.1).map(|m| (m, true));
    }
    if let Some(Json::Arr(parts)) = states.get("multipart") {
        let part = parts
            .iter()
            .find(|p| p.get("when").is_none())
            .or(parts.first())?;
        return pick(part.get("apply")?).map(|m| (m, true));
    }
    None
}

fn block_look(models: &mut Models<'_, '_>, id: &str) -> Option<Look> {
    let bytes = models
        .zip
        .read(&format!("assets/minecraft/blockstates/{id}.json"))?
        .ok()?;
    let states = Json::parse(&String::from_utf8_lossy(&bytes))?;
    let (name, shaped) = first_model(&states)?;
    let model = models.get(&name)?;
    // A texture variable (`#top`) to its sprite, and whether it forces translucency.
    let textures = &model.textures;
    let resolve = |v: &Json| resolve_texture(textures, v);
    fn resolve_texture<'m>(
        textures: &'m BTreeMap<String, Json>,
        mut v: &'m Json,
    ) -> Option<(String, bool)> {
        for _ in 0..16 {
            let (s, translucent) = match v {
                Json::Str(s) => (s.as_str(), false),
                Json::Obj(_) => (
                    v.get("sprite").and_then(Json::str)?,
                    v.get("force_translucent")
                        .is_some_and(|b| *b == Json::Bool(true)),
                ),
                _ => return None,
            };
            // (A face may name a variable without the `#`: the heavy core's `"all"`.)
            match s
                .strip_prefix('#')
                .or(textures.contains_key(s).then_some(s))
            {
                Some(var) => v = textures.get(var)?,
                None => return Some((s.to_string(), translucent)),
            }
        }
        None
    }
    let elements = model.elements.clone().unwrap_or_default();
    // The top face seen most from above (the biggest, then the highest: a repeater's base,
    // not its torches), else any face of the first element with one.
    let mut face: Option<(&Json, (i64, i64))> = None;
    for e in &elements {
        let at = |k: &str, i: usize| {
            e.get(k)
                .and_then(|t| t.index(i))
                .and_then(Json::num)
                .unwrap_or(0.0)
        };
        let area = ((at("to", 0) - at("from", 0)) * (at("to", 2) - at("from", 2))).abs();
        let rank = ((area * 16.0) as i64, (at("to", 1) * 16.0) as i64);
        if let Some(up) = e.get("faces").and_then(|f| f.get("up"))
            && face.is_none_or(|(_, r)| rank > r)
        {
            face = Some((up, rank));
        }
    }
    let face = face.map(|f| f.0).or_else(|| {
        elements.iter().find_map(|e| match e.get("faces") {
            Some(Json::Obj(fs)) => fs.first().map(|f| &f.1),
            _ => None,
        })
    });
    let flag = shaped.then(|| shape_flag(&elements)).flatten();
    let mut region = [0u8, 0, 16, 16];
    let (sprite, translucent, tinted) = match face {
        Some(f) => {
            let tex = f.get("texture")?;
            let (s, t) = resolve(tex)?;
            // The part of the texture the face shows (a torch's top is its flame).
            if let Some(uv) = f.get("uv") {
                let c = |i: usize| {
                    uv.index(i)
                        .and_then(Json::num)
                        .unwrap_or(0.0)
                        .clamp(0.0, 16.0)
                };
                let (u0, v0, u1, v1) = (
                    c(0).min(c(2)),
                    c(1).min(c(3)),
                    c(0).max(c(2)),
                    c(1).max(c(3)),
                );
                if u1 - u0 >= 1.0 && v1 - v0 >= 1.0 {
                    region = [u0 as u8, v0 as u8, u1.ceil() as u8, v1.ceil() as u8];
                }
            }
            (s, t, f.get("tintindex").is_some())
        }
        None => {
            let (s, t) = resolve(model.textures.get("particle")?)?;
            (s, t, false)
        }
    };
    // Seen from above, a plant shows its top: a flower's petals, not its stem.
    if flag == Some("plant") && region == [0, 0, 16, 16] {
        region = [0, 0, 16, 8];
    }
    let sprite = sprite.trim_start_matches("minecraft:");
    Some(Look {
        texture: format!("assets/minecraft/textures/{sprite}.png"),
        region,
        tinted,
        translucent,
        flag,
    })
}

/// The renderer's rough shape from a model's boxes: crossed planes (a plant), a thin layer,
/// a thin post, a small box, or nothing (a full block, or one the renderer shapes by its id:
/// slabs, stairs, doors).
fn shape_flag(elements: &[Json]) -> Option<&'static str> {
    if elements.is_empty() {
        return None;
    }
    let mut lo = [16.0f64; 3];
    let mut hi = [0.0f64; 3];
    // Upright planes, thin across x and across z (crossed: a plant; one way: a ladder).
    let (mut thin_x, mut thin_z, mut planes) = (false, false, 0);
    for e in elements {
        let (Some(a), Some(b)) = (e.get("from"), e.get("to")) else {
            continue;
        };
        let mut thin = [false; 3];
        for i in 0..3 {
            let (p, q) = (
                a.index(i).and_then(Json::num).unwrap_or(0.0),
                b.index(i).and_then(Json::num).unwrap_or(16.0),
            );
            lo[i] = lo[i].min(p.min(q));
            hi[i] = hi[i].max(p.max(q));
            thin[i] = (q - p).abs() < 0.01;
        }
        // (A plane turned 45 degrees is thin across one axis before its rotation.)
        thin_x |= thin[0];
        thin_z |= thin[2];
        planes += usize::from(thin[0] || thin[2]);
    }
    let (w, h, d) = (hi[0] - lo[0], hi[1] - lo[1], hi[2] - lo[2]);
    let crossed = planes == elements.len() && (thin_x && thin_z || elements.len() >= 2);
    if crossed && h > 4.0 {
        return Some(if w <= 6.0 && d <= 6.0 {
            "post"
        } else {
            "plant"
        });
    }
    if h <= 3.0 || (planes == elements.len() && !crossed) {
        return Some("flat");
    }
    if w <= 6.0 && d <= 6.0 && h >= 14.0 {
        return Some("post");
    }
    if w <= 12.0 && d <= 12.0 && h <= 12.0 {
        return Some("small");
    }
    None
}

/// A texture's average colour.
#[derive(Clone)]
struct Avg {
    rgb: [u32; 3],
    alpha: u32,
    /// Some pixels are partly clear (not just cut out).
    translucent: bool,
}

/// The average of the part `region` (sixteenths of a frame) of a texture, over every frame of
/// an animated one (frames are stacked downwards, each as tall as the texture is wide).
/// For a plant, the colour of its flower where it has one: the pixels that aren't leaf
/// green, if there are enough of them to show.
fn texture_avg(zip: &Zip<'_>, path: &str, region: [u8; 4], plant: bool) -> Option<Avg> {
    let bytes = zip.read(path)?.ok()?;
    let img = png::decode_rgba(&bytes).ok()?;
    let (w, h) = (img.width as usize, img.height as usize);
    let frame = w.min(h).max(1);
    let px = |e: u8| (usize::from(e) * w).div_ceil(16);
    let (x0, y0) = (
        (usize::from(region[0]) * w) / 16,
        (usize::from(region[1]) * frame) / 16,
    );
    let (x1, y1) = (
        px(region[2]).max(x0 + 1).min(w),
        ((usize::from(region[3]) * frame).div_ceil(16))
            .max(y0 + 1)
            .min(frame),
    );
    let pixels: Vec<[u8; 4]> = (0..h / frame)
        .flat_map(|f| (y0..y1).map(move |y| f * frame + y))
        .flat_map(|y| (x0..x1).map(move |x| (x, y)))
        .map(|(x, y)| img.pixels[y * w + x])
        .collect();
    let leafy = |p: &[u8; 4]| {
        let (r, g, b) = (i32::from(p[0]), i32::from(p[1]), i32::from(p[2]));
        g > r + 6 && g > b + 20
    };
    let opaque = pixels.iter().filter(|p| p[3] >= 128).count();
    let bloom = pixels.iter().filter(|p| p[3] >= 128 && !leafy(p)).count();
    let pixels: Vec<[u8; 4]> = if plant && bloom * 3 >= opaque && bloom > 0 && bloom < opaque {
        pixels
            .into_iter()
            .filter(|p| p[3] < 128 || !leafy(p))
            .collect()
    } else {
        pixels
    };
    let n = pixels.len() as u64;
    let partial = pixels.iter().filter(|p| p[3] > 8 && p[3] < 247).count() as u64;
    let translucent = partial * 10 > n;
    let (mut sum, mut weight, mut alpha) = ([0u64; 3], 0u64, 0u64);
    for p in &pixels {
        let a = u64::from(p[3]);
        alpha += a;
        // Cutout: only the opaque pixels; translucent: weighted by alpha.
        let w = if translucent {
            a
        } else if a >= 128 {
            1
        } else {
            0
        };
        for i in 0..3 {
            sum[i] += u64::from(p[i]) * w;
        }
        weight += w;
    }
    if weight == 0 {
        return None;
    }
    Some(Avg {
        rgb: sum.map(|s| ((s + weight / 2) / weight) as u32),
        alpha: ((alpha + n / 2) / n.max(1)) as u32,
        translucent,
    })
}

/// A JSON value (the jar's model files are small and well-formed; this reads what they use).
#[derive(Clone, Debug, PartialEq)]
enum Json {
    Null,
    Bool(bool),
    Num(f64),
    Str(String),
    Arr(Vec<Json>),
    /// Keys in file order (a blockstate's first variant is the first written).
    Obj(Vec<(String, Json)>),
}

impl Json {
    fn parse(s: &str) -> Option<Json> {
        let mut p = JsonParser {
            s: s.as_bytes(),
            i: 0,
        };
        let v = p.value(0)?;
        p.ws();
        (p.i == p.s.len()).then_some(v)
    }

    fn get(&self, key: &str) -> Option<&Json> {
        match self {
            Json::Obj(kv) => kv.iter().find(|(k, _)| k == key).map(|(_, v)| v),
            _ => None,
        }
    }

    fn index(&self, i: usize) -> Option<&Json> {
        match self {
            Json::Arr(a) => a.get(i),
            _ => None,
        }
    }

    fn str(&self) -> Option<&str> {
        match self {
            Json::Str(s) => Some(s),
            _ => None,
        }
    }

    fn num(&self) -> Option<f64> {
        match self {
            Json::Num(n) => Some(*n),
            _ => None,
        }
    }
}

struct JsonParser<'s> {
    s: &'s [u8],
    i: usize,
}

impl JsonParser<'_> {
    fn ws(&mut self) {
        while self.i < self.s.len() && self.s[self.i].is_ascii_whitespace() {
            self.i += 1;
        }
    }

    fn eat(&mut self, c: u8) -> bool {
        self.ws();
        if self.s.get(self.i) == Some(&c) {
            self.i += 1;
            true
        } else {
            false
        }
    }

    /// One value; `depth` caps nesting.
    fn value(&mut self, depth: usize) -> Option<Json> {
        if depth > 64 {
            return None;
        }
        self.ws();
        match *self.s.get(self.i)? {
            b'{' => {
                self.i += 1;
                let mut kv = Vec::new();
                if self.eat(b'}') {
                    return Some(Json::Obj(kv));
                }
                loop {
                    self.ws();
                    let Json::Str(k) = self.string()? else {
                        return None;
                    };
                    if !self.eat(b':') {
                        return None;
                    }
                    kv.push((k, self.value(depth + 1)?));
                    if self.eat(b'}') {
                        return Some(Json::Obj(kv));
                    }
                    if !self.eat(b',') {
                        return None;
                    }
                }
            }
            b'[' => {
                self.i += 1;
                let mut a = Vec::new();
                if self.eat(b']') {
                    return Some(Json::Arr(a));
                }
                loop {
                    a.push(self.value(depth + 1)?);
                    if self.eat(b']') {
                        return Some(Json::Arr(a));
                    }
                    if !self.eat(b',') {
                        return None;
                    }
                }
            }
            b'"' => self.string(),
            b't' => self.word("true", Json::Bool(true)),
            b'f' => self.word("false", Json::Bool(false)),
            b'n' => self.word("null", Json::Null),
            _ => {
                let start = self.i;
                while self.i < self.s.len()
                    && matches!(
                        self.s[self.i],
                        b'-' | b'+' | b'.' | b'e' | b'E' | b'0'..=b'9'
                    )
                {
                    self.i += 1;
                }
                std::str::from_utf8(&self.s[start..self.i])
                    .ok()?
                    .parse()
                    .ok()
                    .map(Json::Num)
            }
        }
    }

    fn word(&mut self, w: &str, v: Json) -> Option<Json> {
        if self.s[self.i..].starts_with(w.as_bytes()) {
            self.i += w.len();
            Some(v)
        } else {
            None
        }
    }

    fn string(&mut self) -> Option<Json> {
        if self.s.get(self.i) != Some(&b'"') {
            return None;
        }
        self.i += 1;
        let mut out = Vec::new();
        loop {
            let c = *self.s.get(self.i)?;
            self.i += 1;
            match c {
                b'"' => return String::from_utf8(out).ok().map(Json::Str),
                b'\\' => {
                    let e = *self.s.get(self.i)?;
                    self.i += 1;
                    match e {
                        b'n' => out.push(b'\n'),
                        b't' => out.push(b'\t'),
                        b'r' => out.push(b'\r'),
                        b'b' => out.push(8),
                        b'f' => out.push(12),
                        b'u' => {
                            let hex = std::str::from_utf8(self.s.get(self.i..self.i + 4)?).ok()?;
                            self.i += 4;
                            let ch = char::from_u32(u32::from_str_radix(hex, 16).ok()?)
                                .unwrap_or('\u{fffd}');
                            let mut buf = [0u8; 4];
                            out.extend_from_slice(ch.encode_utf8(&mut buf).as_bytes());
                        }
                        other => out.push(other),
                    }
                }
                _ => out.push(c),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn json_reads_models() {
        let j = Json::parse(
            r##"{ "parent": "block/cube", "textures": {"up": "#end", "all": {"sprite": "x", "force_translucent": true}},
                 "elements": [{"from": [0, 0, 0], "to": [16, 8.5, 16]}], "n": null, "s": "a\"bA" }"##,
        )
        .unwrap();
        assert_eq!(j.get("parent").and_then(Json::str), Some("block/cube"));
        let e = j.get("elements").unwrap().index(0).unwrap();
        assert_eq!(e.get("to").unwrap().index(1).and_then(Json::num), Some(8.5));
        assert_eq!(j.get("s").and_then(Json::str), Some("a\"bA"));
        assert!(Json::parse("{\"a\": 1,}").is_none());
    }

    #[test]
    fn shapes_from_boxes() {
        let el = |a: [f64; 3], b: [f64; 3]| {
            Json::Obj(vec![
                (
                    "from".into(),
                    Json::Arr(a.iter().map(|&v| Json::Num(v)).collect()),
                ),
                (
                    "to".into(),
                    Json::Arr(b.iter().map(|&v| Json::Num(v)).collect()),
                ),
            ])
        };
        assert_eq!(shape_flag(&[el([0.0; 3], [16.0; 3])]), None);
        assert_eq!(shape_flag(&[el([0.0; 3], [16.0, 1.0, 16.0])]), Some("flat"));
        assert_eq!(
            shape_flag(&[el([6.0, 0.0, 6.0], [10.0, 16.0, 10.0])]),
            Some("post")
        );
        assert_eq!(
            shape_flag(&[el([7.0, 0.0, 7.0], [9.0, 10.0, 9.0])]),
            Some("small")
        );
        let cross = [
            el([0.8, 0.0, 8.0], [15.2, 16.0, 8.0]),
            el([8.0, 0.0, 0.8], [8.0, 16.0, 15.2]),
        ];
        assert_eq!(shape_flag(&cross), Some("plant"));
    }

    #[test]
    fn every_override_is_a_block() {
        use crate::version::registries::RegistryKind;
        for (id, _, _) in OVERRIDES {
            assert!(RegistryKind::Block.contains(id), "{id}");
        }
    }
}
