//! What the late phase knows about the world so far: where each placer stands, and which room
//! is taken (by everything laid out, and by the late elements placed already).

use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;

use crate::expand::{Kind, Path};
use crate::layout::{Placed, Thing};
use crate::world::{BlockPos, Turn};

/// The cases of reactive `{% if %}`s something is in: each `{% if %}`'s path, and the path
/// segment of the case. Two things in different cases of one are never there together.
pub type Cases = Rc<Vec<(Path, String)>>;

/// Whether `a` and `b` can be there at the same time.
fn together(a: &Cases, b: &Cases) -> bool {
    !a.iter()
        .any(|(sw, k)| b.iter().any(|(sw2, k2)| sw == sw2 && k != k2))
}

/// Where a placer stands.
#[derive(Clone, Debug)]
pub struct Spot<'t> {
    /// Its node.
    pub node: Placed<'t>,
    /// Its build's blocks (a placer whose build ran before layout): their corner and turn.
    pub built: Option<(BlockPos, Turn)>,
    /// In a building: what it places stands on its floor, not on the ground.
    pub inside: bool,
    pub cases: Cases,
}

/// Room something takes.
#[derive(Clone, Debug)]
struct Taken {
    min: BlockPos,
    max: BlockPos,
    path: Path,
    cases: Cases,
    /// What may be inside it: whatever this path's element placed (a build's own box, a
    /// building's shell).
    owner: Option<Path>,
}

/// How many blocks a cell of the lookup grid spans.
const CELL: i32 = 16;

/// The index of one map (see the module docs).
#[derive(Debug, Default)]
pub struct Spots<'t> {
    pub placers: BTreeMap<Path, Spot<'t>>,
    taken: Vec<Taken>,
    grid: BTreeMap<(i32, i32), Vec<usize>>,
}

/// A node without what is below it.
fn bare<'t>(p: &Placed<'t>) -> Placed<'t> {
    Placed {
        inst: p.inst,
        path: p.path.clone(),
        thing: p.thing.clone(),
        min: p.min,
        size: p.size,
        road: Vec::new(),
        reach: Vec::new(),
        turn: p.turn,
        at_owner: None,
        children: Vec::new(),
        cases: Vec::new(),
    }
}

impl<'t> Spots<'t> {
    /// Adds a laid-out tree: what it takes, and the spots of the placers in it (`placers`).
    pub fn add(&mut self, p: &Placed<'t>, placers: &BTreeSet<Path>, inside: bool, cases: &Cases) {
        let inside = inside
            || p.children
                .iter()
                .any(|c| matches!(c.thing, Thing::Shell(_)));
        if placers.contains(&p.path) {
            let built = (p.thing == Thing::Built).then_some((p.min, p.turn));
            let s = self.placers.entry(p.path.clone()).or_insert_with(|| Spot {
                node: bare(p),
                built: None,
                inside,
                cases: cases.clone(),
            });
            s.built = s.built.or(built);
        }
        if p.thing.is_leaf() && p.size.w > 0 && p.size.d > 0 {
            let owner = match &p.thing {
                Thing::Built => Some(p.path.clone()),
                Thing::Shell(_) => Some(Path(p.path.0[..p.path.0.len() - 1].to_vec())),
                _ => None,
            };
            self.take(p.min, p.max(), p.path.clone(), owner, cases.clone());
        }
        let switch = p.inst.kind == Kind::Switch && p.path == p.inst.path;
        for c in p.children.iter().chain(p.cases.iter().flatten()) {
            if switch && let Some(k) = c.path.0.get(p.path.0.len()) {
                let mut inner = (**cases).clone();
                inner.push((p.path.clone(), k.clone()));
                self.add(c, placers, inside, &Rc::new(inner));
            } else {
                self.add(c, placers, inside, cases);
            }
        }
    }

    /// Notes room as taken.
    pub fn take(
        &mut self,
        min: BlockPos,
        max: BlockPos,
        path: Path,
        owner: Option<Path>,
        cases: Cases,
    ) {
        let i = self.taken.len();
        self.taken.push(Taken {
            min,
            max,
            path,
            cases,
            owner,
        });
        for cx in min.x.div_euclid(CELL)..=max.x.div_euclid(CELL) {
            for cz in min.z.div_euclid(CELL)..=max.z.div_euclid(CELL) {
                self.grid.entry((cx, cz)).or_default().push(i);
            }
        }
    }

    /// What is already in the room `p` would take (a late element of `placer`, which is in
    /// `cases`), if anything can be there at the same time. The builds and buildings the
    /// placer is in don't count: they are what it fills.
    pub fn blocker(&self, p: &Placed<'_>, placer: &Path, cases: &Cases) -> Option<&Path> {
        if p.thing.is_leaf()
            && p.size.w > 0
            && let Some(t) = self.blocking(p.min, p.max(), placer, cases)
        {
            return Some(t);
        }
        p.children
            .iter()
            .chain(p.cases.iter().flatten())
            .find_map(|c| self.blocker(c, placer, cases))
    }

    /// [`Spots::blocker`] for one box.
    pub fn blocking(
        &self,
        min: BlockPos,
        max: BlockPos,
        placer: &Path,
        cases: &Cases,
    ) -> Option<&Path> {
        // The first in the order things were laid out.
        let mut first: Option<usize> = None;
        for cx in min.x.div_euclid(CELL)..=max.x.div_euclid(CELL) {
            for cz in min.z.div_euclid(CELL)..=max.z.div_euclid(CELL) {
                for &i in self.grid.get(&(cx, cz)).into_iter().flatten() {
                    let t = &self.taken[i];
                    let apart = t.min.x > max.x
                        || t.max.x < min.x
                        || t.min.z > max.z
                        || t.max.z < min.z
                        || t.min.y > max.y
                        || t.max.y < min.y;
                    let own = t.owner.as_ref().is_some_and(|o| placer.0.starts_with(&o.0));
                    if !apart && !own && together(&t.cases, cases) && first.is_none_or(|f| i < f) {
                        first = Some(i);
                    }
                }
            }
        }
        first.map(|i| &self.taken[i].path)
    }
}
