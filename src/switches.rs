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
//! mobs carry the switch's tag, so they go with it ([`Switches::spawners`]). Blocks in reactive cases don't change yet (that needs
//! structure-template diffs): they keep their initial look, with a warning per switch.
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
#[derive(Clone, Debug)]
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
    pub diagnostics: Vec<Diagnostic>,
}

impl<'t> Switches<'t> {
    /// Finds every switch in `layout` and places each of its cases. `seed` is the layout's.
    pub fn new(layout: &Layout<'t>, builds: &Builds, initial: &Initial, seed: u64) -> Switches<'t> {
        let mut s = Switches::default();
        let mut cx = Cx {
            builds,
            initial,
            seed,
            blocks: BTreeSet::new(),
        };
        s.visit(&mut cx, &layout.root, &[], true);
        // Once per `{% if %}` in the source (a component placed ten times warns once).
        let mut warned = BTreeSet::new();
        for i in cx.blocks {
            let sw = s.list[i].inst;
            if !warned.insert((sw.span.file.0, sw.span.start)) {
                continue;
            }
            s.diagnostics.push(
                Diagnostic::warning(
                    sw.span,
                    "not yet: blocks in a reactive `{% if %}` keep their initial look",
                )
                .note("entities in it appear and disappear as the state changes; blocks don't change at runtime yet (they will through structure-template diffs)"),
            );
        }
        s.anchor();
        s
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
            });
            for (k, (_, kids)) in crate::layout::switch_cases(p, cx.builds, cx.initial, cx.seed)
                .into_iter()
                .enumerate()
            {
                let mut w = within.to_vec();
                w.push((idx, k));
                for kid in &kids {
                    self.visit(cx, kid, &w, init && initial == Some(k));
                }
            }
            return;
        }
        if !within.is_empty() && p.inst.kind == Kind::Native("spawner".into()) {
            self.spawners
                .insert(p.path.clone(), (p.min, within.to_vec()));
        }
        if let Some(&(outer, _)) = within.last() {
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
                    cx.blocks.insert(outer);
                }
                Thing::Container | Thing::Area | Thing::Zone => {}
            }
        }
        for c in &p.children {
            self.visit(cx, c, within, init);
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
    seed: u64,
    /// Switches with blocks in a case (index of the innermost).
    blocks: BTreeSet<usize>,
}
