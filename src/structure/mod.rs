//! Structures: the native building helpers behind the standard library (docs/STRUCTURES.md).
//!
//! Everything here works in a **local frame**, written facing forward (front at -z) like a
//! `build` box, and produces plain block strings into a [`Blocks`] map. Realize turns and
//! places them like `build` output; the `Box` API's helpers (`box.fill`, `box.wall`,
//! `box.roof`, `box.door`) write into a build box through the same brushes.
//!
//! - [`Style`]: the palette roles (`palette.wall`, `palette.roof`...) and the `wear`/`moss`
//!   of the element being built, resolved to blocks; every brush reads it, never block ids;
//! - [`brush`]: fills, wall runs, roofs (gable, hip, shed, flat with parapet, cone), doors;
//! - [`plan`]: a building's plan, decided by layout (`layout::building`): footprint, floors,
//!   rooms, interior walls, doors, stairs, roof;
//! - [`shell`]: draws a plan over the real ground (foundations, plinths or stilts, walls,
//!   frame, windows, floors, stairs, roof, chimney, steps at the doors);
//! - [`paving`]: a village's streets and its enclosure (`layout::village`).
//!
//! All randomness is a [`Rng`] keyed by the element's tree path and the block's position, so
//! the same source and seed give the same blocks, and editing one building leaves the others.

pub mod brush;
pub mod paving;
pub mod plan;
pub mod shell;

use std::collections::BTreeMap;

use crate::rng::Rng;
use crate::version::families;
use crate::world::BlockState;

/// A local block position `(x, y, z)`.
pub type Pos = (i32, i32, i32);

/// A horizontal direction in the local frame (north is -z, the forward side).
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug, Hash)]
pub enum Dir {
    North,
    East,
    South,
    West,
}

impl Dir {
    pub const ALL: [Dir; 4] = [Dir::North, Dir::East, Dir::South, Dir::West];

    /// The unit step `(dx, dz)`.
    pub fn step(self) -> (i32, i32) {
        match self {
            Dir::North => (0, -1),
            Dir::East => (1, 0),
            Dir::South => (0, 1),
            Dir::West => (-1, 0),
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Dir::North => "north",
            Dir::East => "east",
            Dir::South => "south",
            Dir::West => "west",
        }
    }

    pub fn parse(s: &str) -> Option<Dir> {
        Dir::ALL.into_iter().find(|d| d.name() == s)
    }

    pub fn opposite(self) -> Dir {
        self.cw().cw()
    }

    /// Turned by `t` (clockwise seen from above, as [`crate::world::Turn`] turns things).
    pub fn turned(self, t: crate::world::Turn) -> Dir {
        (0..t.n()).fold(self, |d, _| d.cw())
    }

    /// Clockwise seen from above.
    pub fn cw(self) -> Dir {
        match self {
            Dir::North => Dir::East,
            Dir::East => Dir::South,
            Dir::South => Dir::West,
            Dir::West => Dir::North,
        }
    }

    pub fn ccw(self) -> Dir {
        self.cw().cw().cw()
    }

    /// The direction of a step, if it is a unit step.
    pub fn of_step(dx: i32, dz: i32) -> Option<Dir> {
        Dir::ALL.into_iter().find(|d| d.step() == (dx, dz))
    }

    /// `x` or `z`: the axis a step in this direction moves along.
    pub fn axis(self) -> &'static str {
        match self {
            Dir::North | Dir::South => "z",
            Dir::East | Dir::West => "x",
        }
    }
}

/// Blocks by local position, as block-state strings (`oak_stairs[facing=east]`). `air` is
/// written explicitly where something must be cleared (inside a building on a hillside).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Blocks {
    pub map: BTreeMap<Pos, String>,
}

impl Blocks {
    pub fn set(&mut self, p: Pos, block: impl Into<String>) {
        self.map.insert(p, block.into());
    }

    /// Sets the block only where nothing has been written yet.
    pub fn set_if_empty(&mut self, p: Pos, block: impl Into<String>) {
        self.map.entry(p).or_insert_with(|| block.into());
    }

    pub fn get(&self, p: Pos) -> Option<&str> {
        self.map.get(&p).map(String::as_str)
    }

    /// Whether something solid is written there (not air, not nothing).
    pub fn solid(&self, p: Pos) -> bool {
        self.get(p).is_some_and(|b| families::base(b) != "air")
    }

    pub fn remove(&mut self, p: Pos) {
        self.map.remove(&p);
    }

    /// The bounding box of the non-air blocks.
    pub fn bounds(&self) -> Option<(Pos, Pos)> {
        let mut it = self
            .map
            .iter()
            .filter(|(_, b)| families::base(b) != "air")
            .map(|(p, _)| *p);
        let first = it.next()?;
        Some(it.fold((first, first), |(lo, hi), (x, y, z)| {
            (
                (lo.0.min(x), lo.1.min(y), lo.2.min(z)),
                (hi.0.max(x), hi.1.max(y), hi.2.max(z)),
            )
        }))
    }

    /// Computes the states the game would compute on a block update but doesn't on load:
    /// stair shapes (corners of roofs) and the sides fences, walls, panes and bars join. Only
    /// properties the block was written without are filled in.
    pub fn finish(&mut self) {
        let keys: Vec<Pos> = self.map.keys().copied().collect();
        let mut out: Vec<(Pos, String)> = Vec::new();
        for p in keys {
            let b = &self.map[&p];
            if families::is_stairs(b) && !b.contains("shape=") {
                if let Some(s) = self.stair_shape(p) {
                    out.push((p, s));
                }
            } else if families::is_connector(b) && !b.contains("north=") {
                out.push((p, self.connect(p)));
            }
        }
        for (p, s) in out {
            self.map.insert(p, s);
        }
    }

    fn state(&self, p: Pos) -> Option<BlockState> {
        BlockState::parse(self.get(p)?).ok()
    }

    /// The shape of the stairs at `p`, computed like `StairBlock.getStairsShape`.
    fn stair_shape(&self, p: Pos) -> Option<String> {
        let s = self.state(p)?;
        let prop = |s: &BlockState, k: &str| {
            s.properties()
                .iter()
                .find(|(n, _)| n == k)
                .map(|(_, v)| v.clone())
        };
        let facing = Dir::parse(&prop(&s, "facing").unwrap_or_else(|| "north".into()))?;
        let half = prop(&s, "half").unwrap_or_else(|| "bottom".into());
        let stairs_at = |q: Pos| -> Option<(Dir, String)> {
            let n = self.state(q)?;
            if !families::is_stairs(n.id()) {
                return None;
            }
            let f = Dir::parse(&prop(&n, "facing").unwrap_or_else(|| "north".into()))?;
            Some((f, prop(&n, "half").unwrap_or_else(|| "bottom".into())))
        };
        let rel = |d: Dir| {
            let (dx, dz) = d.step();
            (p.0 + dx, p.1, p.2 + dz)
        };
        // Whether the neighbour on side `d` isn't stairs with our facing and half.
        let can_take = |d: Dir| stairs_at(rel(d)).is_none_or(|(f, h)| f != facing || h != half);
        let mut shape = "straight";
        if let Some((bf, bh)) = stairs_at(rel(facing))
            && bh == half
            && bf.axis() != facing.axis()
            && can_take(bf.opposite())
        {
            shape = if bf == facing.ccw() {
                "outer_left"
            } else {
                "outer_right"
            };
        } else if let Some((ff, fh)) = stairs_at(rel(facing.opposite()))
            && fh == half
            && ff.axis() != facing.axis()
            && can_take(ff)
        {
            shape = if ff == facing.ccw() {
                "inner_left"
            } else {
                "inner_right"
            };
        }
        Some(format!("{}", s.with("shape", shape)))
    }

    /// A fence, wall, pane or bars block joined to its neighbours.
    fn connect(&self, p: Pos) -> String {
        let b = self.get(p).unwrap_or_default().to_string();
        let id = families::base(&b).to_string();
        let wall = id.ends_with("_wall");
        let fence = id.ends_with("_fence");
        let mut s = BlockState::parse(&b).unwrap_or_else(|_| BlockState::new(&id));
        let mut sides = [false; 4];
        for (i, d) in Dir::ALL.into_iter().enumerate() {
            let (dx, dz) = d.step();
            let Some(n) = self.get((p.0 + dx, p.1, p.2 + dz)) else {
                continue;
            };
            let nid = families::base(n);
            sides[i] = if families::is_connector(nid) {
                // Fences join fences (wooden with wooden), walls and panes join each other.
                let nf = nid.ends_with("_fence");
                if fence || nf {
                    fence && nf && (id == "nether_brick_fence") == (nid == "nether_brick_fence")
                } else {
                    true
                }
            } else {
                families::is_full_cube(nid) || (fence && nid.ends_with("_fence_gate"))
            };
        }
        for (i, d) in Dir::ALL.into_iter().enumerate() {
            let v = match (wall, sides[i]) {
                (true, true) => "low",
                (true, false) => "none",
                (false, on) => {
                    if on {
                        "true"
                    } else {
                        "false"
                    }
                }
            };
            s = s.with(d.name(), v);
        }
        if wall {
            let straight = (sides[0] && sides[2] && !sides[1] && !sides[3])
                || (sides[1] && sides[3] && !sides[0] && !sides[2]);
            s = s.with("up", if straight { "false" } else { "true" });
        }
        format!("{s}")
            .strip_prefix("minecraft:")
            .unwrap_or_default()
            .to_string()
    }
}

/// The palette roles and weathering of the element being built, resolved to blocks.
#[derive(Clone, Debug, PartialEq)]
pub struct Style {
    pub wall: String,
    pub frame: String,
    /// The roof's stairs, and its slab and full block.
    pub roof: String,
    pub roof_slab: String,
    pub roof_full: String,
    pub stone: String,
    pub stone_stairs: String,
    pub stone_slab: String,
    /// A dressed stone setting off `stone` (quoins, string courses), or `stone` itself.
    pub quoin: String,
    pub floor: String,
    pub floor_stairs: String,
    pub trim: String,
    pub post: String,
    pub glass: String,
    pub path: String,
    pub door: String,
    pub trapdoor: String,
    /// Lintels over the outside doors (the `lintel` property; off by default).
    pub lintel: bool,
    /// `wear` and `moss`, 0..1.
    pub wear: f64,
    pub moss: f64,
    /// `stone_mix`, 0..1: the share of masonry blocks swapped for an odd variant of their
    /// family (cracked, mossy, carved: `families::masonry_mix`), however new the place is.
    pub mix: f64,
}

/// The palette roles a [`Style`] reads. Their defaults are the prelude's
/// ([`crate::check::prelude_text_default`]).
pub const ROLES: [&str; 9] = [
    "palette.wall",
    "palette.roof",
    "palette.post",
    "palette.frame",
    "palette.stone",
    "palette.floor",
    "palette.trim",
    "palette.glass",
    "palette.path",
];

impl Default for Style {
    fn default() -> Self {
        Style::from_lookup(|_| None, 0.0, 0.0)
    }
}

impl Style {
    /// A style from a lookup of the palette roles by property name (`palette.wall`); roles it
    /// doesn't know take the prelude's defaults.
    pub fn from_lookup(look: impl Fn(&str) -> Option<String>, wear: f64, moss: f64) -> Style {
        let role = |name: &str| {
            let default = crate::check::prelude_text_default(name).unwrap_or("stone");
            look(name)
                .filter(|b| crate::version::registries::RegistryKind::Block.contains(b))
                .unwrap_or_else(|| default.to_string())
        };
        let wall = role("palette.wall");
        let roof = role("palette.roof");
        let roof = families::stairs_of(&roof).unwrap_or_else(|| "oak_stairs".into());
        let stone = role("palette.stone");
        let floor = role("palette.floor");
        let trim = role("palette.trim");
        let frame = role("palette.frame");
        // Doors and trapdoors in the wood of the walls, else of the trim, frame or floor.
        let wood_form = |form: &str| {
            [&wall, &trim, &frame, &floor]
                .iter()
                .find_map(|b| families::wood_form(b, form))
                .unwrap_or_else(|| format!("spruce_{form}"))
        };
        Style {
            roof_slab: families::slab_of(&roof).unwrap_or_else(|| "oak_slab".into()),
            roof_full: families::full_of(&roof).unwrap_or_else(|| "oak_planks".into()),
            stone_stairs: families::stairs_of(&stone)
                .unwrap_or_else(|| "cobblestone_stairs".into()),
            stone_slab: families::slab_of(&stone).unwrap_or_else(|| "cobblestone_slab".into()),
            quoin: families::dressed_of(&stone).unwrap_or_else(|| stone.clone()),
            floor_stairs: families::stairs_of(&floor)
                .or_else(|| families::stairs_of(&trim))
                .unwrap_or_else(|| "oak_stairs".into()),
            door: wood_form("door"),
            trapdoor: wood_form("trapdoor"),
            wall,
            frame,
            roof,
            stone,
            floor,
            trim,
            post: role("palette.post"),
            glass: role("palette.glass"),
            path: role("palette.path"),
            lintel: false,
            wear: wear.clamp(0.0, 1.0),
            moss: moss.clamp(0.0, 1.0),
            mix: 0.0,
        }
    }

    /// A pillar block standing up (`oak_log[axis=y]`), or the block itself if it has no axis.
    pub fn upright(block: &str) -> String {
        with_axis(block, "y")
    }

    /// The weathered form of `block` at a spot `exposure` (0..1) exposed: mossy or cracked
    /// variants by `moss` and `wear`, or `None` (broken away) for a badly worn spot when
    /// `breakable`. `r` is keyed by the spot.
    pub fn weather(
        &self,
        block: &str,
        exposure: f64,
        breakable: bool,
        r: &mut Rng,
    ) -> Option<String> {
        let e = exposure.clamp(0.0, 1.0);
        if breakable && self.wear > 0.5 && r.chance((self.wear - 0.5) * 0.9 * e) {
            return None;
        }
        let (base, state) = match block.find('[') {
            Some(i) => (&block[..i], &block[i..]),
            None => (block, ""),
        };
        if self.moss > 0.0
            && r.chance(self.moss * 0.7 * e)
            && let Some(m) = families::mossy_of(base)
        {
            return Some(format!("{m}{state}"));
        }
        if self.wear > 0.0
            && r.chance(self.wear * 0.6 * e)
            && let Some(c) = families::cracked_of(base)
        {
            return Some(format!("{c}{state}"));
        }
        Some(self.mixed(block, r))
    }

    /// `block`, or now and then (`mix`) an odd block of its masonry family: a cracked,
    /// mossy or carved one, so a stone wall isn't one flat texture. Only full blocks (no
    /// state) of a family `families::masonry_mix` knows; anything else is returned as is.
    pub fn mixed(&self, block: &str, r: &mut Rng) -> String {
        if self.mix <= 0.0 || block.contains('[') {
            return block.to_string();
        }
        let kinds = families::masonry_mix(block);
        if kinds.is_empty() || !r.chance(self.mix) {
            return block.to_string();
        }
        let total: u32 = kinds.iter().map(|k| k.1).sum();
        let mut pick = r.below(u64::from(total)) as u32;
        for (v, w) in kinds {
            if pick < *w {
                return (*v).to_string();
            }
            pick -= w;
        }
        block.to_string()
    }
}

/// The style of an element: its palette roles and `wear`/`moss`, with runtime values at
/// their initial state (`value` resolves them).
pub fn style_of(
    inst: &crate::expand::Instance,
    value: &dyn Fn(&crate::expand::value::Value) -> crate::expand::value::Value,
) -> Style {
    use crate::expand::value::Value;
    let get = |name: &str| inst.prop(name).map(|p| value(&p.value));
    let real = |name: &str| match get(name) {
        Some(Value::Real(f)) => f64::from(f.0) / 100.0,
        Some(Value::Int(n)) => f64::from(n),
        _ => 0.0,
    };
    Style {
        lintel: matches!(get("lintel"), Some(Value::Bool(true))),
        mix: real("stone_mix").clamp(0.0, 1.0),
        ..Style::from_lookup(
            |n| match get(n)? {
                Value::Id { id, .. } | Value::Text(id) => Some(id),
                _ => None,
            },
            real("wear"),
            real("moss"),
        )
    }
}

/// `block` with `axis` set, if it is a pillar; unchanged otherwise.
pub fn with_axis(block: &str, axis: &str) -> String {
    if families::has_axis(block) && !block.contains('[') {
        format!("{block}[axis={axis}]")
    } else {
        block.to_string()
    }
}

/// A stand-in for the angle of `(vx, vz)` (east is 0, then clockwise as seen from above:
/// south, west, north), in `0..4 * ANGLE_UNIT`, increasing with the true angle. Integer
/// arithmetic only (the "diamond angle"), so sorting by it is the same on every platform.
pub fn pseudo_angle(vx: i64, vz: i64) -> i64 {
    if vx == 0 && vz == 0 {
        return 0;
    }
    let u = ANGLE_UNIT;
    match (vx >= 0, vz >= 0) {
        (true, true) if vx > 0 || vz == 0 => u * vz / (vx + vz),
        (_, true) => u + u * (-vx) / (-vx + vz),
        (false, false) => 2 * u + u * (-vz) / (-vx - vz),
        _ => 3 * u + u * vx / (vx - vz),
    }
}

/// [`pseudo_angle`]'s quarter turn.
pub const ANGLE_UNIT: i64 = 1 << 20;

/// An rng for one spot of one structure: `key` (from the element's path) and the position.
pub fn spot_rng(key: &Rng, p: Pos, what: &str) -> Rng {
    key.fork(&format!("{what}@{},{},{}", p.0, p.1, p.2))
}

#[cfg(test)]
mod tests;
