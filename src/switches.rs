//! Reactive `{% if %}`s at runtime: which entities each case holds, and where.
//!
//! Expansion keeps an `{% if %}` whose condition reads runtime state as a `Switch` with every
//! case; layout reserves room for its largest case and places the initial one
//! (docs/LAYOUT.md, "Reactive footprints"). This module places *every* case in that room
//! ([`crate::layout::switch_cases`]) and lists the entities in them, so the runtime
//! (`crate::script`, "Reactive entities" in docs/SCRIPT.md) can summon a case's entities when
//! it turns on and remove them when it turns off. Entities of the initial case are drawn by
//! realize as before, carrying the same tags.
//!
//! Switches nest: an entity exists while every switch around it shows the case it is in
//! ([`CaseEntity::within`]). A `<spawner>` in a case runs only while its case shows, and its
//! mobs carry the switch's tag, so they go with it ([`Switches::spawners`]).
//!
//! **Reactive blocks** (docs/SCRIPT.md, "Reactive blocks"): an outermost switch with blocks in
//! a case ([`Switches::blocks`]) and a reactive build outside every switch
//! ([`Switches::builds`]) are the units whose blocks change at runtime; realize draws each of
//! their variants and diffs them against the initial world ([`crate::swaps`]). Switches inside
//! an outer one with blocks under them, and reactive builds inside it, are its
//! **dimensions** ([`Switches::dims`]): the outer unit is drawn in every combination (its case,
//! then each dimension's value, a mixed-radix number), up to [`crate::limits::UNIT_VARIANTS`]; past the cap,
//! the dimensions that don't fit change only with the outer switch (a warning).
//!
//! Pure: the order is the tree's, positions come from the layout.

use std::collections::{BTreeMap, BTreeSet};

use crate::build::Builds;
use crate::expand::{Instance, Kind, Path};
use crate::layout::{Layout, Placed, Size3, Thing};
use crate::reactive::Initial;
use crate::syntax::diag::Diagnostic;
use crate::world::{BlockPos, Turn};

/// One reactive `{% if %}` that holds something spatial.
#[derive(Debug)]
pub struct Switch<'t> {
    /// The `Switch` node.
    pub inst: &'t Instance,
    /// Its `Case` nodes, in order (the first whose condition holds is shown; an `else` has
    /// none).
    pub cases: Vec<&'t Instance>,
    /// The case shown in the initial world, if any.
    pub initial: Option<usize>,
    /// The switches around it, outermost first: (switch index, case index).
    pub within: Vec<(usize, usize)>,
    /// One position per chunk its entities stand in (any case, nested switches included):
    /// the runtime changes them only while all are loaded.
    pub anchors: Vec<BlockPos>,
    /// Every case's children, placed in the switch's room (the initial case where the layout
    /// put it): what realize draws for each case.
    pub placed: Vec<Vec<Placed<'t>>>,
}

/// A build that reads runtime true/false values (`lamp_column lit={burning}`), outside every
/// reactive `{% if %}`: its blocks change when they do.
#[derive(Debug)]
pub struct ReactiveBuild<'t> {
    pub inst: &'t Instance,
    pub path: Path,
    /// What it reads, and its initial variant ([`crate::build::Variants`]).
    pub reads: Vec<crate::expand::value::Read>,
    /// The values each read takes ([`crate::build::Variants::values`]).
    pub values: Vec<Vec<crate::expand::value::Value>>,
    pub initial: usize,
}

impl ReactiveBuild<'_> {
    /// How many variants it has.
    pub fn size(&self) -> usize {
        self.values.iter().map(Vec::len).product()
    }
}

/// One more way an outermost switch's blocks vary besides its own case: a switch inside it
/// with blocks under it, or a reactive build inside it.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub enum Dim {
    /// Switch index: its case (the number of cases for "none").
    Switch(usize),
    /// Index into [`Switches::nested_builds`]: its variant.
    Build(usize),
}

/// A reactive build inside a reactive `{% if %}`.
#[derive(Debug)]
pub struct NestedBuild<'t> {
    pub build: ReactiveBuild<'t>,
    /// The outermost switch, whose unit draws it.
    pub outer: usize,
}

/// An entity in a case of a switch.
#[derive(Clone, Debug)]
pub struct CaseEntity<'t> {
    pub inst: &'t Instance,
    pub min: BlockPos,
    pub size: Size3,
    pub turn: Turn,
    /// The switches it is in, outermost first: (switch index, case index). It exists while
    /// each of them shows that case.
    pub within: Vec<(usize, usize)>,
    /// Whether the initial world has it (every switch around it shows its case initially).
    pub initial: bool,
}

/// Every reactive `{% if %}` of a laid-out map, with its entities.
#[derive(Debug, Default)]
pub struct Switches<'t> {
    pub list: Vec<Switch<'t>>,
    /// Every entity in a case of a switch, in tree order (by path).
    pub entities: BTreeMap<Path, CaseEntity<'t>>,
    /// Where every node in a case was placed (min corner, size): the initial case's as in the
    /// layout, the others' where they will appear.
    pub boxes: BTreeMap<Path, (BlockPos, Size3)>,
    /// Every `<spawner>` in a case, with the switches it is in (outermost first): it runs only
    /// while each shows its case, and its mobs go when one stops.
    pub spawners: BTreeMap<Path, (BlockPos, Vec<(usize, usize)>)>,
    /// Outermost switches with blocks in a case (their blocks change at runtime).
    pub blocks: BTreeSet<usize>,
    /// Reactive builds outside every switch, in tree order.
    pub builds: Vec<ReactiveBuild<'t>>,
    /// Reactive builds inside a switch with blocks, in tree order.
    pub nested_builds: Vec<NestedBuild<'t>>,
    /// Per outermost switch with blocks: the other ways its blocks vary, in tree order
    /// (docs/SCRIPT.md, "Reactive blocks", "Nested"). Its unit's variant is the mixed-radix
    /// number of its own case (the lowest digit) and each dimension's value.
    pub dims: BTreeMap<usize, Vec<Dim>>,
    pub diagnostics: Vec<Diagnostic>,
}

impl<'t> Switches<'t> {
    /// Finds every switch in `layout` and places each of its cases (as the layout measured
    /// and settled them).
    pub fn new(layout: &Layout<'t>, builds: &Builds, initial: &Initial) -> Switches<'t> {
        let mut s = Switches::default();
        let mut cx = Cx {
            builds,
            initial,
            nested: BTreeSet::new(),
            nested_builds: BTreeMap::new(),
            dims: BTreeMap::new(),
        };
        s.visit(&mut cx, &layout.root, &[], true);
        // The dimensions of each outer unit, as many as fit the variant cap; the rest are
        // warned below as before.
        // The most variants one block unit is drawn in (the product of its dimensions' sizes):
        // a unit with more keeps only the dimensions that fit, in tree order; the others change
        // with the outermost switch only (a warning).
        let max_unit_variants = crate::limits::get(crate::limits::UNIT_VARIANTS);
        let wanted = std::mem::take(&mut cx.dims);
        for (outer, ds) in wanted {
            let mut n = s.list[outer].cases.len() + 1;
            let mut kept = Vec::new();
            for d in ds {
                let r = s.radix(d);
                if n * r <= max_unit_variants {
                    n *= r;
                    kept.push(d);
                } else {
                    match d {
                        Dim::Switch(j) => {
                            cx.nested.insert(j);
                        }
                        Dim::Build(b) => {
                            let inst = s.nested_builds[b].build.inst;
                            cx.nested_builds
                                .entry((inst.span.file.0, inst.span.start))
                                .or_insert(inst.span);
                        }
                    }
                }
            }
            if !kept.is_empty() {
                s.dims.insert(outer, kept);
            }
        }
        // Once per `{% if %}` (or build) in the source (a component placed ten times warns once).
        let mut warned = BTreeSet::new();
        for i in cx.nested {
            let sw = s.list[i].inst;
            if !warned.insert((sw.span.file.0, sw.span.start)) {
                continue;
            }
            s.diagnostics.push(
                Diagnostic::warning(
                    sw.span,
                    format!("too many combinations: blocks in this reactive `{{% if %}}` inside another one don't change on their own (an outer unit is drawn in at most {max_unit_variants} variants)"),
                )
                .note("they change with the outermost reactive `{% if %}` only, showing the look the initial state gives them; entities in it still come and go")
                .note(crate::limits::note(crate::limits::UNIT_VARIANTS)),
            );
        }
        for span in cx.nested_builds.into_values() {
            s.diagnostics.push(
                Diagnostic::warning(
                    span,
                    format!("too many combinations: a build that reads runtime state inside a reactive `{{% if %}}` doesn't change on its own (an outer unit is drawn in at most {max_unit_variants} variants)"),
                )
                .note("it changes with the `{% if %}` around it only, built as the initial state has it")
                .note(crate::limits::note(crate::limits::UNIT_VARIANTS)),
            );
        }
        s.anchor();
        s
    }

    /// Whether switch `i` has blocks that change at runtime.
    pub fn has_blocks(&self, i: usize) -> bool {
        self.blocks.contains(&i)
    }

    /// How many values a dimension takes.
    pub fn radix(&self, d: Dim) -> usize {
        match d {
            Dim::Switch(j) => self.list[j].cases.len() + 1,
            Dim::Build(b) => self.nested_builds[b].build.size(),
        }
    }

    /// A dimension's value in the initial state.
    pub fn dim_initial(&self, d: Dim) -> usize {
        match d {
            Dim::Switch(j) => {
                let sw = &self.list[j];
                sw.initial.unwrap_or(sw.cases.len())
            }
            Dim::Build(b) => self.nested_builds[b].build.initial,
        }
    }

    /// The outer switch whose unit has `d` as a dimension.
    pub fn outer_of(&self, d: Dim) -> Option<usize> {
        self.dims
            .iter()
            .find(|(_, ds)| ds.contains(&d))
            .map(|(&o, _)| o)
    }

    /// Outer switch `i`'s unit: how many variants, the weight of each dimension (its own case
    /// has weight 1), and the initial variant.
    pub fn unit_shape(&self, i: usize) -> (usize, Vec<(Dim, usize)>, usize) {
        let sw = &self.list[i];
        let mut n = sw.cases.len() + 1;
        let mut init = sw.initial.unwrap_or(sw.cases.len());
        let mut weights = Vec::new();
        for &d in self.dims.get(&i).map(Vec::as_slice).unwrap_or(&[]) {
            weights.push((d, n));
            init += n * self.dim_initial(d);
            n *= self.radix(d);
        }
        (n, weights, init)
    }

    /// The switches the node at `path` is in, outermost first (none for most nodes).
    pub fn within(&self, path: &Path) -> Vec<(usize, usize)> {
        let mut out = Vec::new();
        for (i, sw) in self.list.iter().enumerate() {
            for (k, case) in sw.cases.iter().enumerate() {
                if path.0.starts_with(&case.path.0) {
                    out.push((i, k));
                }
            }
        }
        out
    }

    /// Whether the node at `path` is in the initial world (every switch around it shows its
    /// case initially).
    pub fn shown_initially(&self, path: &Path) -> bool {
        self.within(path)
            .iter()
            .all(|&(i, k)| self.list[i].initial == Some(k))
    }

    fn visit(&mut self, cx: &mut Cx<'_>, p: &Placed<'t>, within: &[(usize, usize)], init: bool) {
        if !within.is_empty() {
            self.boxes.entry(p.path.clone()).or_insert((p.min, p.size));
        }
        if p.inst.kind == Kind::Switch && p.path == p.inst.path {
            let idx = self.list.len();
            let shown = cx.initial.case(p.inst);
            let cases: Vec<&'t Instance> = p.inst.children.iter().collect();
            let initial = shown.and_then(|c| cases.iter().position(|x| std::ptr::eq(*x, c)));
            self.list.push(Switch {
                inst: p.inst,
                cases,
                initial,
                within: within.to_vec(),
                anchors: Vec::new(),
                placed: Vec::new(),
            });
            let mut placed = Vec::new();
            for (k, (_, kids)) in crate::layout::switch_cases(p, cx.initial)
                .into_iter()
                .enumerate()
            {
                let mut w = within.to_vec();
                w.push((idx, k));
                for kid in &kids {
                    self.visit(cx, kid, &w, init && initial == Some(k));
                }
                placed.push(kids);
            }
            self.list[idx].placed = placed;
            return;
        }
        if p.thing == Thing::Built
            && let Some(v) = cx.builds.variants.get(&p.path)
        {
            self.reactive_build(cx, p.inst, &p.path, v, within);
        }
        // A building's reactive attachments: each is a unit of its own, keyed by its path
        // (realize draws its looks with the shell; docs/STRUCTURES.md, "Attachments").
        if let Thing::Shell(plan) = &p.thing {
            for a in plan.bodies().into_iter().flat_map(|b| &b.attached) {
                if let (Some(v), Some(inst)) = (&a.looks, find(p.inst, &a.path)) {
                    self.reactive_build(cx, inst, &a.path, v, within);
                }
            }
        }
        if !within.is_empty() && p.inst.kind == Kind::Native("spawner".into()) {
            self.spawners
                .insert(p.path.clone(), (p.min, within.to_vec()));
        }
        if !within.is_empty() {
            match p.thing {
                Thing::Entity => {
                    self.entities.insert(
                        p.path.clone(),
                        CaseEntity {
                            inst: p.inst,
                            min: p.min,
                            size: p.size,
                            turn: p.turn,
                            within: within.to_vec(),
                            initial: init,
                        },
                    );
                }
                // Building shells and village paving are blocks too (structures v1).
                Thing::Block
                | Thing::Built
                | Thing::Marker { .. }
                | Thing::Reserved { .. }
                | Thing::Shell(_)
                | Thing::Paving(_) => {
                    // The outermost switch's unit changes them, in every combination of the
                    // switches between it and them.
                    self.blocks.insert(within[0].0);
                    if within.len() > 1 {
                        let ds = cx.dims.entry(within[0].0).or_default();
                        for &(j, _) in &within[1..] {
                            if !ds.contains(&Dim::Switch(j)) {
                                ds.push(Dim::Switch(j));
                            }
                        }
                    }
                }
                Thing::Container | Thing::Area | Thing::Zone => {}
            }
        }
        for c in &p.children {
            self.visit(cx, c, within, init);
        }
    }

    /// A reactive build (or a building's reactive attachment) at `path`: a unit of its own
    /// outside every switch, else a dimension of the outermost switch's unit.
    fn reactive_build(
        &mut self,
        cx: &mut Cx<'_>,
        inst: &'t Instance,
        path: &Path,
        v: &crate::build::Variants,
        within: &[(usize, usize)],
    ) {
        let build = ReactiveBuild {
            inst,
            path: path.clone(),
            reads: v.reads.clone(),
            values: v.values.clone(),
            initial: v.initial,
        };
        if within.is_empty() {
            self.builds.push(build);
        } else {
            // Drawn by the outermost switch's unit, in every combination.
            let outer = within[0].0;
            let b = self.nested_builds.len();
            self.nested_builds.push(NestedBuild { build, outer });
            let ds = cx.dims.entry(outer).or_default();
            for &(j, _) in &within[1..] {
                if !ds.contains(&Dim::Switch(j)) {
                    ds.push(Dim::Switch(j));
                }
            }
            ds.push(Dim::Build(b));
        }
    }

    /// Each switch's anchors: one block per chunk among its entities' positions.
    fn anchor(&mut self) {
        for (i, sw) in self.list.iter_mut().enumerate() {
            let mut chunks: BTreeMap<(i32, i32), BlockPos> = BTreeMap::new();
            let spots = self
                .entities
                .values()
                .map(|e| (e.min, &e.within))
                .chain(self.spawners.values().map(|(min, w)| (*min, w)));
            for (min, within) in spots {
                if within.iter().any(|&(s, _)| s == i) {
                    chunks
                        .entry((min.x.div_euclid(16), min.z.div_euclid(16)))
                        .or_insert(min);
                }
            }
            sw.anchors = chunks.into_values().collect();
        }
    }
}

struct Cx<'c> {
    builds: &'c Builds,
    initial: &'c Initial,
    /// Switches inside another with blocks in a case (index of the innermost).
    nested: BTreeSet<usize>,
    /// Reactive builds inside a switch, once per source position.
    nested_builds: BTreeMap<(u32, u32), crate::syntax::source::Span>,
    /// The dimensions each outer switch's blocks want, before the cap.
    dims: BTreeMap<usize, Vec<Dim>>,
}

/// The instance at `path` in the subtree of `n` (an attachment inside its building).
fn find<'t>(n: &'t Instance, path: &Path) -> Option<&'t Instance> {
    if n.path == *path {
        return Some(n);
    }
    n.children
        .iter()
        .filter(|c| path.0.starts_with(&c.path.0))
        .find_map(|c| find(c, path))
}
