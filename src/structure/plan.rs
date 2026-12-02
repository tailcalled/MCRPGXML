//! A building's plan: everything layout decided about it (`layout::building`), in its own
//! frame (written facing forward: the front, with the entrance, is the -z side), and nothing
//! about blocks. [`super::shell`] draws it.
//!
//! Vertical frame: y 0 is the ground floor's **stand level** (where people's feet are); the
//! ground floor's slab is y -1. Floor `i` (counted from the deepest cellar) stands at
//! [`Plan::floor_y`]: cellars below 0, the ground floor at 0, each floor above `story` higher.
//!
//! A building with wings is one plan per body, all in the same frame: the main body's plan
//! holds its wings' ([`Plan::wings`]), each sharing a wall with it ([`Plan::shared`]).

use super::Dir;
use super::brush::RoofShape;
use crate::expand::interp::BuildBox;

/// A rectangle of cells, inclusive.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Rect {
    pub x0: i32,
    pub z0: i32,
    pub x1: i32,
    pub z1: i32,
}

impl Rect {
    pub fn new(x0: i32, z0: i32, x1: i32, z1: i32) -> Rect {
        Rect { x0, z0, x1, z1 }
    }
    pub fn w(&self) -> i32 {
        self.x1 - self.x0 + 1
    }
    pub fn d(&self) -> i32 {
        self.z1 - self.z0 + 1
    }
    pub fn contains(&self, x: i32, z: i32) -> bool {
        (self.x0..=self.x1).contains(&x) && (self.z0..=self.z1).contains(&z)
    }
    pub fn grow(&self, n: i32) -> Rect {
        Rect::new(self.x0 - n, self.z0 - n, self.x1 + n, self.z1 + n)
    }
    pub fn cells(&self) -> impl Iterator<Item = (i32, i32)> + '_ {
        (self.z0..=self.z1).flat_map(move |z| (self.x0..=self.x1).map(move |x| (x, z)))
    }
    pub fn shift(&self, dx: i32, dz: i32) -> Rect {
        Rect::new(self.x0 + dx, self.z0 + dz, self.x1 + dx, self.z1 + dz)
    }
    /// The smallest rectangle holding both.
    pub fn union(&self, o: &Rect) -> Rect {
        Rect::new(
            self.x0.min(o.x0),
            self.z0.min(o.z0),
            self.x1.max(o.x1),
            self.z1.max(o.z1),
        )
    }
    /// The rectangle grown by `n` on side `d` only.
    pub fn grow_side(&self, d: Dir, n: i32) -> Rect {
        let mut r = *self;
        match d {
            Dir::North => r.z0 -= n,
            Dir::South => r.z1 += n,
            Dir::West => r.x0 -= n,
            Dir::East => r.x1 += n,
        }
        r
    }
}

/// The ground plan's outline.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Shape {
    Rect,
    /// A round tower: the cells within the circle inscribed in the body.
    Round,
}

/// How the building meets the ground (docs/proposals/terrain.md, "Ground contact").
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Foundation {
    /// A stone plinth on gentle ground, stilts where it is steep.
    Auto,
    /// Always a solid plinth, stepping down the slope.
    Plinth,
    /// Always on posts (wet or steep ground): `<stilts>`.
    Stilts,
}

/// What the outer walls are made of (`<building walls=...>`).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum WallLook {
    /// Picked per building from its path: plain, a stone ground floor (or base), or timber.
    Auto,
    Plain,
    /// Timber framing: frame posts every few blocks.
    Timber,
    /// All of the palette's stone.
    Stone,
    /// A stone ground floor (or base course) under the palette's walls.
    StoneBase,
}

impl WallLook {
    pub fn parse(s: &str) -> Option<WallLook> {
        Some(match s {
            "auto" => WallLook::Auto,
            "plain" => WallLook::Plain,
            "timber" => WallLook::Timber,
            "stone" => WallLook::Stone,
            "stone_base" => WallLook::StoneBase,
            _ => return None,
        })
    }
}

/// The windows' shape (`<building windows=...>`).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum WindowLook {
    /// A pane or two high, at irregular spacing.
    Plain,
    /// Tall lancets under a pointed head, evenly spaced (chapels).
    Arched,
    /// Narrow slits, few (towers, keeps).
    Slit,
}

impl WindowLook {
    pub fn parse(s: &str) -> Option<WindowLook> {
        Some(match s {
            "plain" => WindowLook::Plain,
            "arched" => WindowLook::Arched,
            "slit" => WindowLook::Slit,
            _ => return None,
        })
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum StairKind {
    /// Stairs along the walls of a room, landings at the corners (round a round tower).
    Flight,
    /// A ladder against a wall.
    Ladder,
    /// A spiral round a newel post in the middle of a round tower ([`Plan::newel`]): steps
    /// and landings as in a flight, but winding round over itself, every step resting on the
    /// newel and the one before (nothing under it), and the next floor's spiral going on
    /// from its landing.
    Spiral,
    /// A spiral up the inside of the outer wall (a lighthouse's): steps and landings along
    /// the wall, each floor's flight going on round from the landing below, the middle of
    /// every floor left to its rooms. The steps rest on the wall; their open side is railed
    /// (`Stair::posts`).
    Wall,
}

/// The way up from floor `from` to the one above (`from + 1`; for the top floor, the attic).
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Stair {
    pub from: usize,
    pub kind: StairKind,
    /// The cell you step on it from (floor `from`); the first step is straight ahead.
    pub approach: (i32, i32),
    /// The cells of the flight in order. A cell where the flight turns is a landing (a full
    /// block level with the step before); every other cell is a step one block up. A flight
    /// has `story` steps (a ladder: its one cell).
    pub steps: Vec<(i32, i32)>,
    /// The cell you step off onto (floor `from + 1`), straight ahead of the last step.
    pub landing: (i32, i32),
    /// A ladder's wall side (it hangs on the wall that way).
    pub wall: Dir,
    /// A spiral's newel post: the cells it winds round (the middle of the body, or as near
    /// it as its ring fits in one room on every floor).
    pub newel: Option<Rect>,
    /// The railing round the stairwell on the floor above (`from + 1`): fence cells at its
    /// stand level, so nobody walks off its floor into the open well (layout decides them,
    /// `layout::building::rails`).
    pub rail: Vec<(i32, i32)>,
    /// A wall spiral's railing along its open side: fence blocks `(x, dy, z)`, `dy` above
    /// floor `from`'s stand level, beside every step and landing two or more blocks above the
    /// floor (layout decides them, `layout::building::wall_posts`).
    pub posts: Vec<(i32, i32, i32)>,
}

impl Stair {
    /// Whether cell `k` of the flight is a landing (the flight turns there).
    pub fn is_landing(&self, k: usize) -> bool {
        if self.kind == StairKind::Ladder {
            return false;
        }
        let prev = if k == 0 {
            self.approach
        } else {
            self.steps[k - 1]
        };
        let next = self.steps.get(k + 1).copied().unwrap_or(self.landing);
        let c = self.steps[k];
        (c.0 - prev.0, c.1 - prev.1) != (next.0 - c.0, next.1 - c.1)
    }

    /// The height of each cell's walking surface above the lower floor's stand level, and
    /// the direction a step faces (None for a landing).
    pub fn rises(&self) -> Vec<(i32, Option<Dir>)> {
        let mut h = 0;
        let mut out = Vec::with_capacity(self.steps.len());
        for (k, &c) in self.steps.iter().enumerate() {
            if self.is_landing(k) {
                out.push((h, None));
            } else {
                h += 1;
                let next = self.steps.get(k + 1).copied().unwrap_or(self.landing);
                out.push((h, Dir::of_step(next.0 - c.0, next.1 - c.1)));
            }
        }
        out
    }

    /// The cells of the floor above that are open: there people's heads would reach the
    /// slab (`story` is the floor-to-floor height; the last step stands in the slab itself).
    /// Someone standing on a cell needs two free blocks over its surface, and a third where
    /// the next cell steps up (stepping up lifts the head before the feet move on), so the
    /// floor above opens over every cell whose headroom reaches its slab.
    pub fn holes(&self, story: i32) -> Vec<(i32, i32)> {
        match self.kind {
            StairKind::Ladder => self.steps.clone(),
            StairKind::Flight | StairKind::Spiral | StairKind::Wall => {
                let rises = self.rises();
                let mut out = Vec::new();
                // The approach (surface 0) steps up onto the first step.
                if 3 >= story {
                    out.push(self.approach);
                }
                for (k, &c) in self.steps.iter().enumerate() {
                    let h = rises[k].0;
                    let up_next = rises.get(k + 1).is_some_and(|r| r.1.is_some());
                    let need = if up_next { 3 } else { 2 };
                    if h < story && h + need >= story {
                        out.push(c);
                    }
                }
                out
            }
        }
    }
}

/// A door: interior (between two rooms) or exterior (to the street or the yard).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Door {
    pub x: i32,
    pub z: i32,
    /// For an exterior door, the way out; for an interior one, either way across the wall.
    pub dir: Dir,
    pub exterior: bool,
}

/// A window, decided by layout so attachments can stand at it.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Window {
    /// The wall cell.
    pub x: i32,
    pub z: i32,
    pub floor: usize,
    /// Out of the building.
    pub dir: Dir,
}

/// One floor of the plan.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct FloorPlan {
    /// Each room's floor area (inside the walls).
    pub rooms: Vec<Rect>,
    /// Interior wall cells.
    pub walls: Vec<(i32, i32)>,
    pub doors: Vec<Door>,
    /// Walls left open (posts and a rail): a lamp room.
    pub open_sides: bool,
    /// The sides whose outside wall oversails the wall below by a block (a jetty; so does
    /// every floor above it, on the same sides): the wall stands on the ends of the floor
    /// beams. Empty: no jetty.
    pub jetty: Vec<Dir>,
}

/// A sign's text: its lines, each styled text.
pub type SignLines = Vec<Vec<crate::syntax::rich::Rich>>;

/// One attachment of a building (docs/STRUCTURES.md, "Attachments"): what its `build` made,
/// already in the building's frame. The shell draws it after itself, only where it left
/// nothing.
#[derive(Clone, PartialEq, Debug)]
pub struct Attached {
    /// The attachment's element: its marks, its `Drawn` record and its runtime `box` go by it.
    pub path: crate::expand::Path,
    /// Its whole output in the initial state: blocks (with their source spans), footings,
    /// signs, `box.pave` columns and `box.mark`s (its claims were used before the windows).
    pub bx: BuildBox,
    /// The marks it was built against (and the key of `shell.mark`'s pick): runtime code
    /// naming `box.at(shell.mark(...))` finds the same mark.
    pub shell: std::rc::Rc<crate::expand::interp::ShellCx>,
    /// A reactive attachment's every look (docs/SCRIPT.md, "Reactive blocks"): its box in
    /// each combination of the runtime true/false and enum values it reads, the initial one
    /// equal to `bx`. `None` when it looks the same in every state.
    pub looks: Option<crate::build::Variants>,
}

impl Attached {
    /// Its blocks (initial look) in the building's frame.
    pub fn blocks(&self) -> impl Iterator<Item = (&(i32, i32, i32), &String)> {
        self.bx.blocks.iter().map(|(p, b)| (p, &b.block))
    }

    /// Every box it has (the initial one and every look), to move or edit them all.
    pub fn boxes_mut(&mut self) -> impl Iterator<Item = &mut BuildBox> {
        std::iter::once(&mut self.bx).chain(self.looks.iter_mut().flat_map(|v| &mut v.boxes))
    }

    /// Every box it has, as [`Attached::boxes_mut`].
    pub fn boxes(&self) -> impl Iterator<Item = &BuildBox> {
        std::iter::once(&self.bx).chain(self.looks.iter().flat_map(|v| &v.boxes))
    }

    /// Its box in look `v` (the initial one for `None` or a look it doesn't have).
    pub fn look(&self, v: Option<usize>) -> &BuildBox {
        match (v, &self.looks) {
            (Some(v), Some(vs)) if v < vs.boxes.len() => &vs.boxes[v],
            _ => &self.bx,
        }
    }
}

/// The building's plan (or one wing's).
#[derive(Clone, PartialEq, Debug)]
pub struct Plan {
    /// The whole footprint (bodies, eaves, attachments and the front steps), `w` x `d`.
    pub size: (i32, i32),
    /// The walls' outer rectangle (for a round tower, the circle's bounding square).
    pub body: Rect,
    pub shape: Shape,
    /// Floor-to-floor height: the slab plus `story - 1` blocks of room.
    pub story: i32,
    /// Floors from the deepest cellar up.
    pub floors: Vec<FloorPlan>,
    /// How many of `floors` are cellars (below the ground floor).
    pub cellars: usize,
    pub stairs: Vec<Stair>,
    pub roof: RoofShape,
    /// Rooms under the roof, on the top plate.
    pub attic: Option<FloorPlan>,
    pub overhang: i32,
    pub foundation: Foundation,
    /// Extra height above the ground (on stilts).
    pub lift: i32,
    pub walls: WallLook,
    pub window_look: WindowLook,
    pub windows: Vec<Window>,
    pub sign: Option<Vec<crate::syntax::rich::Rich>>,
    /// A wing's side towards the main body: it shares that wall (no eaves, windows or
    /// outside doors there).
    pub shared: Option<Dir>,
    /// The wings, in the same frame.
    pub wings: Vec<Plan>,
    pub attached: Vec<Attached>,
    /// A key for the building's own randomness (wear, characters), from its tree path.
    pub key: u64,
}

impl Plan {
    /// Whether a cell is inside the walls' outline (walls included).
    pub fn in_body(&self, x: i32, z: i32) -> bool {
        if !self.body.contains(x, z) {
            return false;
        }
        match self.shape {
            Shape::Rect => true,
            Shape::Round => {
                let (cx2, cz2) = (self.body.x0 + self.body.x1, self.body.z0 + self.body.z1);
                let r2 = self.body.w().min(self.body.d());
                let (vx, vz) = (2 * x - cx2, 2 * z - cz2);
                vx * vx + vz * vz <= r2 * r2
            }
        }
    }

    /// Whether a cell of the body is part of its outer wall.
    pub fn is_outer_wall(&self, x: i32, z: i32) -> bool {
        self.in_body(x, z)
            && Dir::ALL.iter().any(|d| {
                let (dx, dz) = d.step();
                !self.in_body(x + dx, z + dz)
            })
    }

    /// The cells in the middle of the body a spiral stair winds round (one, or two by two
    /// when the body's width is even): where a spiral's newel goes when its ring fits there.
    pub fn newel(&self) -> Rect {
        let b = self.body;
        let (cx, cz) = (b.x0 + (b.w() - 1) / 2, b.z0 + (b.d() - 1) / 2);
        Rect::new(cx, cz, b.x0 + b.w() / 2, b.z0 + b.d() / 2)
    }

    /// Whether a cell is inside the outer walls (a floor cell of some room or wall).
    pub fn is_inside(&self, x: i32, z: i32) -> bool {
        self.in_body(x, z) && !self.is_outer_wall(x, z)
    }

    /// The standing y of floor `i` (counted from the deepest cellar).
    pub fn floor_y(&self, i: usize) -> i32 {
        (i as i32 - self.cellars as i32) * self.story
    }

    /// Floors at or above the ground.
    pub fn above(&self) -> usize {
        self.floors.len().saturating_sub(self.cellars).max(1)
    }

    /// The top of the walls (the row the roof rests on, and the attic stands on).
    pub fn wall_top(&self) -> i32 {
        self.above() as i32 * self.story - 1
    }

    /// The floor plan of level `i`, where `floors.len()` is the attic.
    pub fn level(&self, i: usize) -> Option<&FloorPlan> {
        if i == self.floors.len() {
            self.attic.as_ref()
        } else {
            self.floors.get(i)
        }
    }

    /// The standing y of level `i` (the attic stands on the top plate).
    pub fn level_y(&self, i: usize) -> i32 {
        if i >= self.floors.len() {
            self.wall_top() + 1
        } else {
            self.floor_y(i)
        }
    }

    /// The roof's eaves: the body grown by the overhang (not on a wing's shared side), and a
    /// block more on each jettied side.
    pub fn eaves(&self) -> Rect {
        let ov = if self.roof.overhangs() {
            self.overhang.max(0)
        } else {
            0
        };
        let mut r = self.body.grow(ov);
        if let Some(s) = self.shared {
            r = r.grow_side(s, -ov);
        }
        for &d in self.jetty_sides() {
            r = r.grow_side(d, 1);
        }
        r
    }

    /// The first floor that oversails the walls below (a jetty), if any: it and every floor
    /// above stand a block out on [`Self::jetty_sides`].
    pub fn jetty_from(&self) -> Option<usize> {
        self.floors.iter().position(|f| !f.jetty.is_empty())
    }

    /// The sides a jetty oversails (empty: none).
    pub fn jetty_sides(&self) -> &[Dir] {
        self.jetty_from()
            .map(|j| self.floors[j].jetty.as_slice())
            .unwrap_or(&[])
    }

    /// The outline of the jettied floors: the body a block out on every jettied side.
    pub fn jettied(&self) -> Rect {
        self.jetty_sides()
            .iter()
            .fold(self.body, |r, &d| r.grow_side(d, 1))
    }

    /// Whether the ridge runs along x (gable roofs: along the longer side, or away from the
    /// main body for a wing).
    pub fn ridge_x(&self) -> bool {
        match self.shared {
            Some(Dir::East | Dir::West) => true,
            Some(_) => false,
            None => self.body.w() >= self.body.d(),
        }
    }

    /// The lowest course of the roof.
    pub fn roof_base(&self) -> i32 {
        let top = self.wall_top();
        if self.roof == RoofShape::Flat || !self.roof.overhangs() {
            top + 1
        } else {
            top + 1 - self.overhang.max(0)
        }
    }

    /// Moves everything by `(dx, dz)` (the footprint's size stays).
    pub fn shift(&mut self, dx: i32, dz: i32) {
        let c = |(x, z): (i32, i32)| (x + dx, z + dz);
        self.body = self.body.shift(dx, dz);
        let floor = |f: &mut FloorPlan| {
            for r in &mut f.rooms {
                *r = r.shift(dx, dz);
            }
            for w in &mut f.walls {
                *w = c(*w);
            }
            for d in &mut f.doors {
                d.x += dx;
                d.z += dz;
            }
        };
        self.floors.iter_mut().for_each(floor);
        if let Some(a) = &mut self.attic {
            floor(a);
        }
        for s in &mut self.stairs {
            s.approach = c(s.approach);
            s.landing = c(s.landing);
            for st in &mut s.steps {
                *st = c(*st);
            }
            for r in &mut s.rail {
                *r = c(*r);
            }
            for p in &mut s.posts {
                (p.0, p.2) = (p.0 + dx, p.2 + dz);
            }
            if let Some(n) = &mut s.newel {
                *n = n.shift(dx, dz);
            }
        }
        for w in &mut self.windows {
            w.x += dx;
            w.z += dz;
        }
        for a in &mut self.attached {
            for bx in a.boxes_mut() {
                bx.shift(dx, dz);
            }
            for mk in &mut std::rc::Rc::make_mut(&mut a.shell).marks {
                mk.origin = (mk.origin.0 + dx, mk.origin.1, mk.origin.2 + dz);
            }
        }
        for w in &mut self.wings {
            w.shift(dx, dz);
        }
    }

    /// The main body and every wing.
    pub fn bodies(&self) -> Vec<&Plan> {
        std::iter::once(self).chain(self.wings.iter()).collect()
    }
}
