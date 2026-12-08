//! The late phase: what `build`s asked to place (`place(...)`) takes its space here, after the
//! ground and before anything is drawn (docs/LAYOUT.md, "Late placement"; the design is
//! docs/proposals/late-placement.md).
//!
//! Nothing before it sees a late element: no measurement, no layout, no terrain shape. They go
//! on the finished ground as it is.
//!
//! - **Rounds.** The placers of the tree, in tree order: a *positioned build*
//!   (`fn build(box: Box, ground: Ground)`) runs now, on its laid-out box and the real ground;
//!   then what a build asked for is placed, in the order it asked: expanded at its path under
//!   the placer (`<placer>/late=/<name>`), checked, its own builds run, measured
//!   ([`crate::layout::late`]), settled lightly ([`ground`]), and kept if the room is free
//!   ([`spots`]; `blocked` says what happens else). What was placed may place more, in the next
//!   round: at most [`crate::limits::LATE_ROUNDS`] rounds and [`crate::limits::LATE_ELEMENTS`] elements.
//! - **Roads.** Every area's road has a design (`crate::roads`, [`Instance::road`]) whose build runs
//!   here too, on the area's network, after the other placers of the first round: its blocks are kept
//!   for realize ([`Builds::roads`]), and what it places stands along the road.
//! - **The splice** ([`splice`]), once: the late elements go into the expanded and the laid-out
//!   tree, under their placers. Everything after it sees them as ordinary elements.
//!
//! Numbering stays as it was without them: their paths have a level of their own, and what
//! counts or lists elements puts the original ones first ([`Path::is_late`]).
//!
//! The tree of a map that places nothing late leaves here untouched.

mod ground;
pub mod splice;
pub mod spots;

#[cfg(test)]
mod tests;

use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;

use crate::build::{Builds, Places};
use crate::check::Checked;
use crate::expand::interp::{BOX_LIMIT, Builder, RunsIn};
use crate::expand::late::{Blocked, GROUND_MARGIN, GroundCx, Request};
use crate::expand::value::Read;
use crate::expand::{Attr, Instance, Kind, Path, Provenance, Role, Value};
use crate::layout::ground::Ground;
use crate::layout::{Layout, Placed, Size3};
use crate::reactive::Initial;
use crate::syntax::diag::Diagnostic;
use crate::world::{BlockPos, Frame, Turn};

pub use splice::Arena;
use spots::{Cases, Spot, Spots};

/// One element placed late.
#[derive(Debug)]
pub struct Elem<'x> {
    /// The instance it hangs under.
    pub placer: Path,
    pub inst: &'x Instance,
    pub placed: Placed<'x>,
}

/// What the late phase placed.
#[derive(Debug, Default)]
pub struct Late<'x> {
    /// In the order they were placed.
    pub elems: Vec<Elem<'x>>,
    /// Where the blocks of each positioned build that drew any are.
    drawn: BTreeMap<Path, (BlockPos, Size3)>,
    /// Columns positioned builds drew in.
    columns: BTreeSet<(i32, i32)>,
    /// Elements left out because their spot was taken, with why.
    pub dropped: Vec<(Path, String)>,
    /// The road designs that go into the tree though they placed nothing: they have state,
    /// handlers or the like.
    live: BTreeSet<Path>,
    /// Whether a `<spawn/>` was placed.
    has_spawn: bool,
    pub diagnostics: Vec<Diagnostic>,
}

impl Late<'_> {
    /// Whether the map is as it was.
    pub fn is_empty(&self) -> bool {
        self.elems.is_empty() && self.drawn.is_empty() && self.live.is_empty()
    }

    /// The footprints the late elements take, for the ground: nothing grows
    /// there. Every case of a reactive `{% if %}` counts.
    pub fn footprints(&self) -> Vec<crate::terrain::Columns> {
        self.elems
            .iter()
            .flat_map(|e| ground::all_nodes(&e.placed))
            .filter(|p| p.thing.is_leaf())
            .map(|p| ((p.min.x, p.min.z), (p.max().x, p.max().z)))
            .chain(self.columns.iter().map(|&c| (c, c)))
            .collect()
    }
}

/// A component instance whose build places things or runs on the ground.
#[derive(Clone)]
struct Placer<'x> {
    inst: &'x Instance,
    /// How many component instances deep it is, itself included.
    depth: usize,
    /// The height of the `<stilts>` around it.
    stilts: Option<i32>,
    /// For a road's design: the element whose road it draws.
    road_of: Option<&'x Path>,
}

/// What the phase reads.
pub struct Cx<'c, 'a> {
    pub checked: &'a Checked,
    pub ground: &'c dyn Ground,
    pub seed: u64,
}

struct Phase<'c, 'a, 'x> {
    cx: &'c Cx<'c, 'a>,
    /// Lent to layout for attachments, then put back.
    builder: Option<Builder<'a>>,
    initial: &'c mut Initial,
    builds: &'c mut Builds,
    arena: &'x Arena,
    spots: Spots<'x>,
    /// The roads each element with a road draws.
    roads: BTreeMap<Path, Rc<crate::roads::Network>>,
    /// The painted ground: a late element stays on it.
    edge: (BlockPos, BlockPos),
    out: Late<'x>,
}

/// Runs the late phase over a settled layout. `builder` (the one expander) comes back, its
/// shuffle bags drawn on. `initial` and `builds` gain what was placed.
pub fn run<'a, 'x>(
    cx: &Cx<'_, 'a>,
    builder: Builder<'a>,
    root: &'x Instance,
    initial: &mut Initial,
    builds: &mut Builds,
    layout: &Layout<'x>,
    arena: &'x Arena,
) -> (Late<'x>, Builder<'a>) {
    let mut first = Vec::new();
    placers(root, builds, 0, None, &mut first);
    road_placers(root, 0, &mut first);
    if first.is_empty() {
        return (Late::default(), builder);
    }
    let mut ph = Phase {
        cx,
        builder: Some(builder),
        initial,
        builds,
        arena,
        spots: Spots::default(),
        roads: crate::roads::networks(layout, cx.ground),
        edge: layout.ground,
        out: Late::default(),
    };
    // (A road's design isn't laid out: what it places is in the cases its area is in.)
    let paths = first
        .iter()
        .map(|p| p.road_of.unwrap_or(&p.inst.path).clone())
        .collect();
    ph.spots.add(&layout.root, &paths, false, &Cases::default());
    ph.out.live = live_roads(cx.checked, root);
    ph.rounds(first);
    if !ph.failed() {
        ph.early_reads(root);
    }
    let builder = ph.builder.take().expect("the builder is put back");
    (ph.out, builder)
}

/// The placers at and under `n`, in tree order (every case of a reactive `{% if %}` included).
fn placers<'x>(
    n: &'x Instance,
    builds: &Builds,
    depth: usize,
    stilts: Option<i32>,
    out: &mut Vec<Placer<'x>>,
) {
    let mut inner = (depth, stilts);
    match &n.kind {
        Kind::Component { positioned, .. } => {
            inner.0 += 1;
            if *positioned || builds.places.contains_key(&n.path) {
                out.push(Placer {
                    inst: n,
                    depth: inner.0,
                    stilts,
                    road_of: None,
                });
            }
        }
        // (Its height, when it isn't written: the prelude's.)
        Kind::Native(k) if k == "stilts" => {
            inner.1 = match n.attr("height").map(|a| &a.value) {
                Some(Value::Int(h)) => Some(*h),
                _ => Some(3),
            }
        }
        _ => {}
    }
    for c in &n.children {
        placers(c, builds, inner.0, inner.1, out);
    }
}

/// The road designs at and under `n` that draw something: components whose build takes the `Roads`.
fn road_placers<'x>(n: &'x Instance, depth: usize, out: &mut Vec<Placer<'x>>) {
    let component = |n: &Instance| usize::from(matches!(n.kind, Kind::Component { .. }));
    fn design<'x>(n: &'x Instance, of: &'x Path, depth: usize, out: &mut Vec<Placer<'x>>) {
        let component = matches!(n.kind, Kind::Component { .. });
        let depth = depth + usize::from(component);
        if let Kind::Component { roads: true, .. } = n.kind {
            out.push(Placer {
                inst: n,
                depth,
                stilts: None,
                road_of: Some(of),
            });
        }
        for c in &n.children {
            design(c, of, depth, out);
        }
    }
    let depth = depth + component(n);
    if let Some(r) = &n.road {
        design(r, &n.path, depth, out);
    }
    for c in &n.children {
        road_placers(c, depth, out);
    }
}

/// The road designs with anything the game runs: state, handlers, `when` blocks.
fn live_roads(ck: &Checked, root: &Instance) -> BTreeSet<Path> {
    let live = |n: &Instance| {
        let on = match n.kind {
            Kind::Component { comp, .. } => !ck.env.comp(comp).ons.is_empty(),
            _ => false,
        };
        on || !(n.states.is_empty() && n.whens.is_empty() && n.handlers.is_empty())
    };
    root.walk()
        .into_iter()
        .filter_map(|n| n.road.as_deref())
        .filter(|r| r.walk().into_iter().any(live))
        .map(|r| r.path.clone())
        .collect()
}

/// What a frame's local box of a late element takes, in words.
fn dims(w: i32, d: i32) -> String {
    format!("{w}x{d}")
}

/// Moves a placed subtree.
fn translate(p: &mut Placed<'_>, dx: i32, dy: i32, dz: i32) {
    p.min = p.min.offset(dx, dy, dz);
    for q in &mut p.road {
        *q = q.offset(dx, dy, dz);
    }
    for c in p.children.iter_mut().chain(p.cases.iter_mut().flatten()) {
        translate(c, dx, dy, dz);
    }
}

impl<'x> Phase<'_, '_, 'x> {
    fn failed(&self) -> bool {
        self.out.diagnostics.iter().any(Diagnostic::is_error)
    }

    fn rounds(&mut self, first: Vec<Placer<'x>>) {
        let mut todo = first;
        for round in 1.. {
            let mut next = Vec::new();
            for p in &todo {
                self.placer(p, &mut next);
            }
            if next.is_empty() || self.failed() {
                return;
            }
            let max_rounds = crate::limits::get(crate::limits::LATE_ROUNDS);
            if round == max_rounds {
                let p = &next[0];
                self.out.diagnostics.push(
                    Diagnostic::error(
                        p.inst.span,
                        format!(
                            "late placement doesn't end: {max_rounds} times in a row, what was placed placed something more"
                        ),
                    )
                    .note(format!("it goes on like this: {}", chain(&p.inst.path)))
                    .note("a component that places itself (or one that places it) must stop at some point: pass a count down (`place(<vine n={n - 1}/>, ...)` under `if n > 0`)"),
                );
                return;
            }
            todo = next;
        }
    }

    /// Runs a placer's positioned build, and places what its build asked for.
    fn placer(&mut self, p: &Placer<'x>, next: &mut Vec<Placer<'x>>) {
        let Kind::Component { positioned, .. } = p.inst.kind else {
            return;
        };
        if let Some(of) = p.road_of {
            self.road(p, of, next);
            return;
        }
        let spot = self.spots.placers.get(&p.inst.path).cloned();
        if positioned && contents_root(self.initial, p.inst) {
            self.out.diagnostics.push(
                Diagnostic::error(
                    p.inst.span,
                    format!(
                        "`<{}>` has no box of its own, so its `build` can't run on the ground",
                        p.inst.tag
                    ),
                )
                .note("its markup is a `<group>` that joins the layout around it; give the group a layout (`<group layout=\"scatter\">`)"),
            );
            return;
        }
        let Some(spot) = spot else {
            self.out.diagnostics.push(
                Diagnostic::error(
                    p.inst.span,
                    format!(
                        "`<{}>` isn't laid out in the world, so its `build` can't place anything",
                        p.inst.tag
                    ),
                )
                .note(format!("at {}", p.inst.path)),
            );
            return;
        };
        let frame = if positioned {
            match self.run_positioned(p, &spot) {
                Some(f) => f,
                None => return,
            }
        } else {
            let (min, turn) = spot.built.unwrap_or((spot.node.min, spot.node.turn));
            self.builds
                .frame(&p.inst.path, min, turn)
                // A build that draws nothing has one block of room.
                .unwrap_or_else(|| Frame::of_extent(min, turn, (0, 0, 0), (0, 0, 0)))
        };
        self.requests(p, &spot, &frame, next);
    }

    /// Runs the build of a road's design on the roads of `of`, and places what it asked for.
    fn road(&mut self, p: &Placer<'x>, of: &Path, next: &mut Vec<Placer<'x>>) {
        // (An error in one design is an error in every area with it.)
        if self.failed() {
            return;
        }
        // (None: nothing of it is to be seen. A side area underground has a passage, no path.)
        let Some(net) = self.roads.get(of).cloned() else {
            return;
        };
        let Some(builder) = self.builder.as_mut() else {
            return;
        };
        let site = RunsIn::Roads(net.clone());
        let job = crate::build::build_job(builder, self.cx.checked, self.initial, p.inst, &site);
        // (The same design runs for every area: an error in it is one error.)
        for d in job.diags {
            let dup = |x: &Diagnostic| x.message == d.message && x.span == d.span;
            if !self.out.diagnostics.iter().any(dup) {
                self.out.diagnostics.push(d);
            }
        }
        if let Some(v) = &job.variants
            && v.boxes.iter().any(|b| b.blocks != job.bx.blocks)
        {
            self.out.diagnostics.push(
                Diagnostic::error(
                    p.inst.span,
                    format!("the blocks `<{}>` draws follow the state, but a road is drawn once", p.inst.tag),
                )
                .note("what stands along a road can follow it (`<along every={12}><lamp lit={lit}/></along>`), or a component on the road whose `build` reads it"),
            );
        }
        if self.failed() {
            return;
        }
        let blocks = self.builds.roads.entry(of.clone()).or_default();
        let ground = self.cx.ground;
        for (&(x, y, z), b) in &job.bx.blocks {
            match crate::world::BlockState::parse(&b.block) {
                Ok(s) => {
                    // (Written out, as the terrain writes its own blocks.)
                    let lower = s.id().ends_with("_slab")
                        && !s.properties().iter().any(|(k, _)| k == "type");
                    let s = if lower { s.with("type", "bottom") } else { s };
                    // What stands in water holds it (a pile, a step up from a marsh), if it can.
                    let wet = |y: i32| ground.water_y(x, z).is_some_and(|w| y <= w);
                    let mut push = |y: i32| {
                        let s = if wet(y) && crate::version::block_states::can_hold_water(&s) {
                            s.clone().with("waterlogged", "true")
                        } else {
                            s.clone()
                        };
                        blocks.push((BlockPos::new(x, y, z), s));
                    };
                    push(y);
                    if job.bx.footings.get(&(x, z)).is_some_and(|f| f.0 == y) {
                        let bed = ground.surface_y(x, z);
                        crate::layout::ground::fill_footing(y, bed, push);
                    }
                }
                Err(e) => self.out.diagnostics.push(Diagnostic::error(b.span, e)),
            }
        }
        // Its spots are columns of the world.
        let frame = Frame::new(BlockPos::new(0, 0, 0), Turn::NONE, (1, 1));
        let Some(spot) = self.spots.placers.get(of).cloned() else {
            return;
        };
        let path = &p.inst.path;
        if let Some(v) = job.variants {
            self.builds.variants.insert(path.clone(), v);
        }
        self.builds.places.insert(path.clone(), job.places);
        self.requests(p, &spot, &frame, next);
        self.builds.variants.remove(path);
    }

    /// Places what a placer's build asked for, in its box (`frame`).
    fn requests(
        &mut self,
        p: &Placer<'x>,
        spot: &Spot<'x>,
        frame: &Frame,
        next: &mut Vec<Placer<'x>>,
    ) {
        let Some(places) = self.builds.places.remove(&p.inst.path) else {
            return;
        };
        if !self.same_in_every_look(p, &places) {
            return;
        }
        for r in &places.initial {
            let max_late = crate::limits::get(crate::limits::LATE_ELEMENTS);
            if self.out.elems.len() >= max_late {
                self.out.diagnostics.push(
                    Diagnostic::error(
                        r.span,
                        format!("builds placed more than {max_late} elements"),
                    )
                    .note(format!("the last one: {}", chain(&r.path)))
                    .note("does something placed late place more and more of itself?"),
                );
                return;
            }
            self.request(p, spot, frame, r, next);
            if self.failed() {
                return;
            }
        }
    }

    /// Runs a positioned build in its laid-out box: its blocks go into `builds`. Gives the
    /// box's frame, `None` after errors.
    fn run_positioned(&mut self, p: &Placer<'x>, spot: &Spot<'x>) -> Option<Frame> {
        let ground = self.cx.ground;
        let node = &spot.node;
        let (mx, mz) = crate::layout::middle(node);
        let y0 = if spot.inside {
            node.min.y
        } else {
            ground.stand_y(mx, mz)
        };
        let frame = crate::layout::box_frame(node, y0);
        let near = |lo: i32, n: i32| {
            let a = (lo - GROUND_MARGIN).max(-BOX_LIMIT);
            let b = (lo + n - 1 + GROUND_MARGIN).min(BOX_LIMIT);
            (a, (b - a + 1).max(0))
        };
        let (x0, w) = near(frame.lo.0, frame.w);
        let (z0, d) = near(frame.lo.2, frame.d);
        let heights = (z0..z0 + d)
            .flat_map(|z| (x0..x0 + w).map(move |x| (x, z)))
            .map(|(x, z)| {
                if spot.inside {
                    return 0;
                }
                let (wx, wz) = frame.column(x, z);
                ground.stand_y(wx, wz) - y0
            })
            .collect();
        let site = RunsIn::Ground(Rc::new(GroundCx {
            size: (frame.w, frame.d),
            min: (x0, z0),
            dim: (w, d),
            heights,
        }));
        let builder = self.builder.as_mut()?;
        let mut job =
            crate::build::build_job(builder, self.cx.checked, self.initial, p.inst, &site);
        self.out.diagnostics.append(&mut job.diags);
        // Its own box is the room layout gave it; only the height is free.
        let (hx, hz) = (frame.lo.0 + frame.w - 1, frame.lo.2 + frame.d - 1);
        let boxes = job.variants.iter().flat_map(|v| &v.boxes).chain([&job.bx]);
        let outside = boxes.flat_map(|b| &b.blocks).find(|((x, _, z), _)| {
            !(frame.lo.0..=hx).contains(x) || !(frame.lo.2..=hz).contains(z)
        });
        if let Some(((x, _, z), b)) = outside {
            self.out.diagnostics.push(
                Diagnostic::error(
                    b.span,
                    format!(
                        "column ({x}, {z}) is outside the box of `<{}>`, which is {} here (x {}..{hx}, z {}..{hz})",
                        p.inst.tag,
                        dims(frame.w, frame.d),
                        frame.lo.0,
                        frame.lo.2,
                    ),
                )
                .note("a build that runs on the ground draws only in the room layout gave it (`box.size`); what goes round it is placed: `place(<lamp/>, vec(x, 0, z))`"),
            );
        }
        if self.failed() {
            return None;
        }
        if let Some((lo, hi)) = job.reserved.or_else(|| job.bx.bounds()) {
            let (a, b) = (frame.world(lo), frame.world(hi));
            let min = BlockPos::new(a.x.min(b.x), a.y, a.z.min(b.z));
            let size = Size3 {
                w: (a.x - b.x).abs() + 1,
                h: b.y - a.y + 1,
                d: (a.z - b.z).abs() + 1,
            };
            self.out.drawn.insert(p.inst.path.clone(), (min, size));
            let boxes = job.variants.iter().flat_map(|v| &v.boxes).chain([&job.bx]);
            for (x, _, z) in boxes.flat_map(|b| b.blocks.keys()) {
                self.out.columns.insert(frame.column(*x, *z));
            }
        }
        self.builds.add(&p.inst.path, job);
        Some(frame)
    }

    /// The placement check: a reactive build runs in every look, but late elements are placed
    /// once, so every look must place the same ones (equal once expanded, where the same
    /// elements are asked for in other words). An error otherwise, naming the state.
    fn same_in_every_look(&mut self, p: &Placer<'x>, places: &Places) -> bool {
        let Some(vs) = self.builds.variants.get(&p.inst.path).cloned() else {
            return true;
        };
        let init = vs.combination(vs.initial);
        // The looks closest to the initial one first, so the error names as little as it can.
        let mut combos: Vec<(usize, usize)> = (0..places.looks.len())
            .filter(|&c| c != vs.initial)
            .map(|c| {
                let other = vs.combination(c);
                (other.iter().zip(&init).filter(|(a, b)| a != b).count(), c)
            })
            .collect();
        combos.sort_unstable();
        for (_, c) in combos {
            let look = &places.looks[c];
            let n = places.initial.len().max(look.len());
            let differs = (0..n).find(|&i| match (places.initial.get(i), look.get(i)) {
                (Some(a), Some(b)) => !self.same(p, a, b),
                _ => true,
            });
            let Some(i) = differs else {
                continue;
            };
            let changed: Vec<String> = vs
                .reads
                .iter()
                .zip(vs.combination(c).into_iter().zip(&init))
                .filter(|(_, (a, b))| a != *b)
                .map(|(r, (a, b))| format!("{r} is {a} instead of {b}"))
                .collect();
            let span = look
                .get(i)
                .or(places.initial.get(i))
                .map_or(p.inst.span, |r| r.span);
            self.out.diagnostics.push(
                Diagnostic::error(
                    span,
                    format!(
                        "this `build` places other things when {}",
                        changed.join(" and ")
                    ),
                )
                .note("things are placed once, when the map is compiled: every state must place the same ones, at the same spots")
                .note("give what is placed the state instead, and it follows it (`place(<lamp lit={lit}/>, ...)`), or place a component with the `{% if %}` in its markup"),
            );
            return false;
        }
        true
    }

    /// Whether two looks' requests place the same thing the same way.
    fn same(&mut self, p: &Placer<'x>, a: &Request, b: &Request) -> bool {
        let how = |r: &Request| (r.path.clone(), r.at, r.turn, r.size, r.blocked);
        if how(a) != how(b) {
            return false;
        }
        let Some(builder) = self.builder.as_mut() else {
            return true;
        };
        if builder.same_request(a, b) {
            return true;
        }
        let mut look = |r: &Request| {
            let before = builder.save_late();
            let (inst, _) = builder.expand_late(r, p.inst, p.depth);
            builder.restore_late(before);
            inst
        };
        match (look(a), look(b)) {
            (Some(a), Some(b)) => same_tree(&a, &b),
            (a, b) => a.is_none() && b.is_none(),
        }
    }

    /// Places one request (or not, as its `blocked` says).
    fn request(
        &mut self,
        p: &Placer<'x>,
        spot: &Spot<'x>,
        frame: &Frame,
        r: &Request,
        next: &mut Vec<Placer<'x>>,
    ) {
        let Some(builder) = self.builder.as_mut() else {
            return;
        };
        let (inst, diags) = builder.expand_late(r, p.inst, p.depth);
        self.out.diagnostics.extend(diags);
        let Some(mut inst) = inst else {
            return;
        };
        let sized = r.size.is_some_and(|s| give_size(&mut inst, s));
        let inst: &'x Instance = self.arena.push(inst);
        if let Some(d) = self.refuse(inst, r) {
            self.out.diagnostics.push(d);
            return;
        }
        self.initial.add(inst);
        let mut more = match &mut self.builder {
            Some(b) => {
                self.out
                    .diagnostics
                    .extend(b.check_late(inst, self.initial));
                crate::build::run(self.cx.checked, b, inst, self.initial)
            }
            None => return,
        };
        self.out.diagnostics.append(&mut more.diagnostics);
        if self.failed() {
            return;
        }
        // Measured like anything else, turned with its placer.
        let turn = r.turn.then(frame.turn);
        let measured = match self.builder.take() {
            Some(b) => {
                let mut attach = crate::build::attachment_builder(self.cx.checked, b, self.initial);
                let (m, diags) = crate::layout::late(
                    inst,
                    &more,
                    self.initial,
                    self.cx.seed,
                    p.stilts,
                    turn,
                    &mut attach,
                );
                self.builder = Some(attach.into_builder());
                self.out.diagnostics.extend(diags);
                m
            }
            None => None,
        };
        if self.failed() {
            return;
        }
        let Some(m) = measured else {
            self.out.diagnostics.push(
                Diagnostic::error(
                    r.span,
                    format!(
                        "`<{}>` takes no space, so there is nothing to place",
                        inst.tag
                    ),
                )
                .note("records, items and the like go in markup, where they belong"),
            );
            return;
        };
        let mut placed = m.placed;
        let (x, z) = frame.column(r.at.0, r.at.2);
        translate(&mut placed, x - m.anchor.0, 0, z - m.anchor.1);
        if r.at.1 == 0 && !spot.inside && !self.own_floor(&p.inst.path, r) {
            // (Beside a deck: at its level, on posts.)
            let net = p.road_of.and_then(|of| self.roads.get(of)).cloned();
            let up = |x: i32, z: i32| net.as_ref().and_then(|n| n.beside_deck(x, z));
            ground::settle(&mut placed, &mut more, self.cx.ground, &up);
        } else {
            let y = frame.world(r.at).y;
            translate(&mut placed, 0, y, 0);
        }
        // Its room: free, on the map, and (with a `size` it didn't take itself) big enough.
        let taken = self.taken(&placed, p, spot, frame, r, sized);
        if let Some(why) = taken {
            match r.blocked {
                Blocked::Override => {}
                Blocked::Drop => {
                    self.leave_out(inst, r, why);
                    return;
                }
                Blocked::Error => {
                    self.out.diagnostics.push(
                        Diagnostic::error(
                            r.span,
                            format!("`<{}>` doesn't fit here: {why}", inst.tag),
                        )
                        .note(format!("at {}", r.path))
                        .note("`blocked: \"drop\"` leaves out what doesn't fit, `\"override\"` places it anyway"),
                    );
                    return;
                }
            }
        }
        let buried = ground::buried_doors(&placed, self.cx.ground);
        if buried > 0 {
            self.out.diagnostics.push(
                Diagnostic::warning(
                    r.span,
                    format!(
                        "{buried} outside door(s) of `<{}>` open into the slope here",
                        inst.tag
                    ),
                )
                .note(format!("at {}", r.path))
                .note("the ground isn't dug away for a building placed by a `build`: turn it so its door looks downhill (`facing`), or write it in markup, where the ground is cut for it"),
            );
        }
        self.out.has_spawn |= inst
            .walk()
            .iter()
            .any(|n| n.kind == Kind::Native("spawn".into()));
        let from = next.len();
        placers(inst, &more, p.depth, p.stilts, next);
        let paths = next[from..].iter().map(|q| q.inst.path.clone()).collect();
        self.spots.add(&placed, &paths, spot.inside, &spot.cases);
        if let Some((w, d)) = r.size.filter(|_| !sized) {
            // The room kept round it.
            let (min, max) = room(frame, r, (w, d), &placed);
            self.spots.take(
                min,
                max,
                r.path.clone(),
                Some(r.path.clone()),
                spot.cases.clone(),
            );
        }
        self.builds.extend(more);
        self.out.elems.push(Elem {
            placer: p.inst.path.clone(),
            inst,
            placed,
        });
    }

    /// Whether the placer built the floor the request stands on: a block of its own right
    /// under the spot (not paving, which is the ground).
    fn own_floor(&self, placer: &Path, r: &Request) -> bool {
        let under = (r.at.0, r.at.1 - 1, r.at.2);
        self.builds.boxes.get(placer).is_some_and(|b| {
            !b.paves.contains(&under)
                && b.blocks
                    .get(&under)
                    .is_some_and(|b| crate::version::families::base(&b.block) != "air")
        })
    }

    /// Why the room a late element would take isn't there, if it isn't.
    fn taken(
        &self,
        placed: &Placed<'x>,
        p: &Placer<'x>,
        spot: &Spot<'x>,
        frame: &Frame,
        r: &Request,
        sized: bool,
    ) -> Option<String> {
        let (lo, hi) = self.edge;
        let (a, b) = (placed.min, placed.max());
        if a.x < lo.x || a.z < lo.z || b.x > hi.x || b.z > hi.z {
            return Some("it is beyond the edge of the land".into());
        }
        if let Some((w, d)) = r.size.filter(|_| !sized) {
            let (pw, pd) = r.turn.then(frame.turn).size(placed.size.w, placed.size.d);
            if pw > w || pd > d {
                return Some(format!(
                    "it takes {}, but `size` gives it {}",
                    dims(pw, pd),
                    dims(w, d)
                ));
            }
            let (min, max) = room(frame, r, (w, d), placed);
            if let Some(q) = self.spots.blocking(min, max, &p.inst.path, &spot.cases) {
                return Some(format!("`{q}` is in its room"));
            }
        }
        self.spots
            .blocker(placed, &p.inst.path, &spot.cases)
            .map(|q| format!("`{q}` is there"))
    }

    /// Leaves an element out: as if it had never been asked for.
    fn leave_out(&mut self, inst: &Instance, r: &Request, why: String) {
        let named = inst
            .walk()
            .into_iter()
            .find(|n| n.id.is_some() || n.kind == Kind::Native("spawn".into()));
        if let Some(n) = named {
            let what = match &n.id {
                Some(id) => format!("`#{id}`"),
                None => "the players' `<spawn/>`".to_string(),
            };
            self.out.diagnostics.push(
                Diagnostic::error(
                    r.span,
                    format!("{what} can't be left out, but its spot is taken: {why}"),
                )
                .label(n.span, "placed here")
                .note("place it where there is room, or say `blocked: \"override\"`"),
            );
            return;
        }
        self.initial.remove(inst);
        if let Some(b) = &mut self.builder {
            b.drop_late(&r.path);
        }
        self.out.dropped.push((r.path.clone(), why));
    }

    /// What can't be placed late: land and routes (the ground is done), a second element of an
    /// `#id`.
    fn refuse(&self, inst: &Instance, r: &Request) -> Option<Diagnostic> {
        for n in inst.walk() {
            let land = match &n.kind {
                Kind::Native(k) => {
                    k == "map"
                        || k == "area"
                        || k == "turn"
                        || crate::terrain::features::form(k).is_some()
                        || n.attr("layout")
                            .is_some_and(|a| a.value.to_text() == "route")
                }
                _ => false,
            };
            if land {
                return Some(
                    Diagnostic::error(
                        r.span,
                        format!("`<{}>` can't be placed by a `build`", n.tag),
                    )
                    .label(n.span, "it shapes the land or a road")
                    .note("the land and the roads are finished when a `build` places things; write it in markup"),
                );
            }
            if let Some(id) = &n.id
                && let Some(first) = self.initial.index.id(id)
            {
                return Some(
                    Diagnostic::error(r.span, format!("`#{id}` is placed twice"))
                        .label(n.span, "this element")
                        .note(format!("first at {first}, again at {}", n.path))
                        .note("`#id`s are global, so each names one element: place it once, or give the elements no id and keep what `place` gives back"),
                );
            }
        }
        // Where it stands is the call's business.
        let odd = inst
            .attrs
            .iter()
            .find(|a| a.role == Role::Placement && matches!(a.name.as_str(), "at" | "facing"));
        odd.map(|a| {
            Diagnostic::error(
                a.span.unwrap_or(inst.span),
                format!("`{}` on an element given to `place` does nothing", a.name),
            )
            .note(format!(
                "give it to the call: `place(<{}/>, at: vec(0, 0, 0), facing: \"south\")`",
                inst.tag
            ))
        })
    }

    /// Code that ran too early to see a late element: a reactive `{% if %}` reading one that
    /// was placed after it was laid out, so its first look was chosen without it. (A `build`
    /// reading one fails where it reads it: [`crate::build::build_job`].)
    fn early_reads(&mut self, root: &Instance) {
        // When each late element came: the originals first.
        let order: BTreeMap<&Path, usize> = self
            .out
            .elems
            .iter()
            .enumerate()
            .map(|(i, e)| (&e.inst.path, i + 1))
            .collect();
        let when = |p: &Path| {
            (1..=p.0.len())
                .rev()
                .find_map(|k| order.get(&Path(p.0[..k].to_vec())).copied())
                .unwrap_or(0)
        };
        let mut found = Vec::new();
        let trees = std::iter::once((0, root)).chain(
            self.out
                .elems
                .iter()
                .enumerate()
                .map(|(i, e)| (i + 1, e.inst)),
        );
        for (at, tree) in trees {
            for n in tree.walk() {
                let Kind::Case {
                    cond: Some(v @ Value::Runtime(_)),
                } = &n.kind
                else {
                    continue;
                };
                for read in v.residual().reads() {
                    let Read::Field { of, .. } = &read else {
                        continue;
                    };
                    let Some(target) = self.initial.index.target(of) else {
                        continue;
                    };
                    if when(&target) <= at {
                        continue;
                    }
                    found.push(
                        Diagnostic::error(
                            n.span,
                            format!("this `{{% if %}}` reads {read}, but `{of}` is placed by a `build`, after this was laid out"),
                        )
                        .note(format!("it is at {target}"))
                        .note("what stands here at the start is decided before anything is placed late; keep the state here and have the placed element follow it, or place this late too, after it"),
                    );
                }
            }
        }
        found.dedup_by(|a, b| a.span == b.span && a.message == b.message);
        self.out.diagnostics.extend(found);
    }
}

/// Whether two expanded elements are the same thing: the same elements with the same values,
/// wherever they were written.
fn same_tree(a: &Instance, b: &Instance) -> bool {
    let attrs = |n: &Instance| -> Vec<(String, Role, Value)> {
        n.attrs
            .iter()
            .map(|a| (a.name.clone(), a.role, a.value.clone()))
            .collect()
    };
    let handlers = |n: &Instance| -> Vec<(String, String, Path)> {
        n.handlers
            .iter()
            .map(|h| (h.event.clone(), h.func.clone(), h.owner.clone()))
            .collect()
    };
    let states = |n: &Instance| -> Vec<(String, Value)> {
        n.states
            .iter()
            .map(|s| (s.name.clone(), s.init.clone()))
            .collect()
    };
    let props = a.props.len() == b.props.len()
        && a.props
            .iter()
            .zip(b.props.iter())
            .all(|((j, x), (k, y))| j == k && x.value == y.value);
    props
        && (&a.path, &a.kind, &a.owner, &a.id, &a.slot)
            == (&b.path, &b.kind, &b.owner, &b.id, &b.slot)
        && a.whens == b.whens
        && attrs(a) == attrs(b)
        && handlers(a) == handlers(b)
        && states(a) == states(b)
        && a.children.len() == b.children.len()
        && a.children
            .iter()
            .zip(&b.children)
            .all(|(x, y)| same_tree(x, y))
        && a.script_items.len() == b.script_items.len()
        && a.script_items
            .iter()
            .zip(&b.script_items)
            .all(|((_, x), (_, y))| same_tree(x, y))
}

/// Whether a component's markup is a `contents` group, whose children join the layout around
/// it ([`crate::layout::Measurer::contents_root`]).
fn contents_root(initial: &Initial, inst: &Instance) -> bool {
    match inst.children.as_slice() {
        [root] => match &root.kind {
            Kind::Native(n) => {
                let layout = root
                    .attr("layout")
                    .map(|a| initial.value(&a.value).to_text());
                layout.unwrap_or_else(|| crate::layout::spots::default_layout(n).to_string())
                    == "contents"
            }
            _ => false,
        },
        _ => false,
    }
}

/// The room `size` keeps round a spot, as tall as what stands there.
fn room(
    frame: &Frame,
    r: &Request,
    (w, d): (i32, i32),
    placed: &Placed<'_>,
) -> (BlockPos, BlockPos) {
    let (w, d) = r.turn.size(w, d);
    let lo = (r.at.0 - w / 2, r.at.2 - d / 2);
    let a = frame.column(lo.0, lo.1);
    let b = frame.column(lo.0 + w - 1, lo.1 + d - 1);
    (
        BlockPos::new(a.0.min(b.0), placed.min.y, a.1.min(b.1)),
        BlockPos::new(a.0.max(b.0), placed.max().y, a.1.max(b.1)),
    )
}

/// Gives a `size` to what lays itself out into one: a building, or a `<group layout="room">`
/// (the element itself, or the root of the components it is). Whether it took it.
fn give_size(inst: &mut Instance, (w, d): (i32, i32)) -> bool {
    let takes = match &inst.kind {
        Kind::Native(n) => {
            n == "building"
                || n == "group"
                    && inst
                        .attr("layout")
                        .is_some_and(|a| a.value.to_text() == "room")
        }
        Kind::Component { build: false, .. } => {
            return match inst.children.as_mut_slice() {
                [root] => give_size(root, (w, d)),
                _ => false,
            };
        }
        _ => false,
    };
    if takes {
        inst.attrs.retain(|a| a.name != "size");
        inst.attrs.push(Attr {
            name: "size".into(),
            role: Role::Param,
            value: Value::Size(w, d),
            from: Provenance::Written,
            picks: Vec::new(),
            span: None,
        });
    }
    takes
}

/// Who placed whom, from a path: "`row` placed `lamp`, which placed `moth`".
fn chain(p: &Path) -> String {
    let segs: Vec<&str> = p.segments().collect();
    let name = |s: &str| s.split('#').next().unwrap_or(s).to_string();
    let mut names: Vec<String> = Vec::new();
    for (i, s) in segs.iter().enumerate() {
        if *s == crate::expand::LATE_SEG {
            if names.is_empty() && i > 0 {
                names.push(name(segs[i - 1]));
            }
            if let Some(n) = segs.get(i + 1) {
                names.push(name(n));
            }
        }
    }
    let shown: Vec<String> = names.iter().take(5).map(|n| format!("`{n}`")).collect();
    let more = if names.len() > 5 { " -> ..." } else { "" };
    format!("{}{more}", shown.join(" -> "))
}
