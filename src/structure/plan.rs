//! A building's plan: everything layout decided about it (`layout::building`), in its own
//! frame (written facing forward: the front, with the entrance, is the -z side), and nothing
//! about blocks. [`super::shell`] draws it.
//!
//! Vertical frame: y 0 is the ground floor's **stand level** (where people's feet are); the
//! ground floor's slab is y -1. Floor `i` stands at `i * story`, its slab at `i * story - 1`.

use super::Dir;
use super::brush::RoofShape;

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
    /// Always on posts (wet or steep ground).
    Stilts,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum StairKind {
    /// Stairs along the walls of a room, turning at its corners (a spiral in a round tower).
    Flight,
    /// A ladder against a wall.
    Ladder,
}

/// The way up from floor `from` to the one above.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Stair {
    pub from: usize,
    pub kind: StairKind,
    /// The cell you step on it from (floor `from`).
    pub approach: (i32, i32),
    /// The steps, one block up each (a flight: `story` of them; a ladder: its one cell).
    pub steps: Vec<(i32, i32)>,
    /// The cell you step off onto (floor `from + 1`).
    pub landing: (i32, i32),
    /// A ladder's wall side (it hangs on the wall that way).
    pub wall: Dir,
}

impl Stair {
    /// The cells of the floor above that are open (the hole the flight comes up through).
    pub fn holes(&self) -> Vec<(i32, i32)> {
        match self.kind {
            StairKind::Ladder => self.steps.clone(),
            StairKind::Flight => self.steps[..self.steps.len().saturating_sub(1)].to_vec(),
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
    /// A balcony ring outside the walls, with a rail.
    pub gallery: bool,
}

/// The building's plan.
#[derive(Clone, PartialEq, Debug)]
pub struct Plan {
    /// The whole footprint (the body, its eaves and the front steps), `w` x `d`.
    pub size: (i32, i32),
    /// The walls' outer rectangle (for a round tower, the circle's bounding square).
    pub body: Rect,
    pub shape: Shape,
    /// Floor-to-floor height: the slab plus `story - 1` blocks of room.
    pub story: i32,
    pub floors: Vec<FloorPlan>,
    pub stairs: Vec<Stair>,
    pub roof: RoofShape,
    pub overhang: i32,
    pub foundation: Foundation,
    /// Extra height above the ground (stilt huts).
    pub lift: i32,
    pub chimney: bool,
    /// A lean-to shed against this side wall (east or west).
    pub lean_to: Option<Dir>,
    pub sign: Option<String>,
    /// A key for the building's own randomness (windows, wear), from its tree path.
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

    /// Whether a cell is inside the outer walls (a floor cell of some room or wall).
    pub fn is_inside(&self, x: i32, z: i32) -> bool {
        self.in_body(x, z) && !self.is_outer_wall(x, z)
    }

    /// The standing y of floor `i`.
    pub fn floor_y(&self, i: usize) -> i32 {
        i as i32 * self.story
    }

    /// The top of the walls (the row the roof rests on).
    pub fn wall_top(&self) -> i32 {
        self.floors.len().max(1) as i32 * self.story - 1
    }
}
