//! The build stage: runs `fn build(box)` for every component that has one (LANGUAGE.md §8,
//! "Generated props measure themselves").
//!
//! Each build runs in its own local box ((0, 0, 0) is the bottom centre), facing forward (its
//! front is the -z side; layout turns it to face the road). Layout measures the footprint
//! from the blocks placed ([`crate::expand::interp::BuildBox::bounds`]) and keeps the marks for
//! layout and script. The interpreter itself is [`crate::expand::interp`].
//!
//! **Reactive builds** (docs/LAYOUT.md, "Reactive footprints"): a build whose params or
//! properties read runtime state may build differently in another state. For every boolean
//! read (initially `true` or `false`; at most [`MAX_VARIANT_READS`] of them), the build runs
//! once per combination, and [`Builds::extent`] is the union of all their bounding boxes, so
//! layout reserves room for every variant. The box kept is the initial one; every variant's box
//! is kept too ([`Builds::variants`]), so realize can draw each and diff it against the initial
//! world (reactive blocks, docs/SCRIPT.md). Builds inside every case of a reactive `{% if %}`
//! run too, so layout can measure each case.

use std::collections::BTreeMap;

use crate::check::Checked;
use crate::expand::Bags;
use crate::expand::interp::{BoxPos, BuildBox, Builder};
use crate::expand::value::{Read, Value};
use crate::expand::{Instance, Kind, Path};
use crate::reactive::Initial;
use crate::syntax::diag::Diagnostic;

/// Boolean runtime reads per build that layout tries both ways (2^n runs).
pub const MAX_VARIANT_READS: usize = 4;

/// Every build's output, by the instance's path.
#[derive(Debug, Default)]
pub struct Builds {
    /// The initial state's box.
    pub boxes: BTreeMap<Path, BuildBox>,
    /// For reactive builds: the union of every variant's bounds (min, max), when it is larger
    /// than the initial box's.
    pub reserved: BTreeMap<Path, (BoxPos, BoxPos)>,
    /// For reactive builds: the box of every combination of their runtime true/false reads.
    pub variants: BTreeMap<Path, Variants>,
    pub diagnostics: Vec<Diagnostic>,
    /// The shuffle bags after the stage, for the builds layout runs later (attachments at a
    /// building's marks: [`attachment_builder`]).
    pub bags: Option<Bags>,
}

/// A reactive build in every state it can be in.
#[derive(Clone, Debug, PartialEq)]
pub struct Variants {
    /// The runtime true/false values it reads (sorted; at most [`MAX_VARIANT_READS`]).
    pub reads: Vec<Read>,
    /// One box per combination: bit `i` of the index is the value of `reads[i]`.
    pub boxes: Vec<BuildBox>,
    /// The combination of the initial state.
    pub initial: usize,
}

/// Runs attachments' builds during layout, against their building's shell (its marks),
/// drawing on from the build stage's bags. A `dry` run (to collect its claims before the
/// shell has windows) leaves the bags as they were.
pub fn attachment_builder<'a>(
    checked: &'a Checked,
    builds: &Builds,
    initial: &'a Initial,
) -> impl FnMut(
    &Instance,
    &std::rc::Rc<crate::expand::interp::ShellCx>,
    bool,
) -> (crate::expand::interp::BuildBox, Vec<Diagnostic>)
+ 'a {
    let bags = builds.bags.clone().unwrap_or_else(|| Bags::new(checked, 0));
    let mut builder = Builder::with_bags(checked, bags);
    move |inst, shell, dry| {
        let before = dry.then(|| builder.snapshot());
        let out = builder.run_in(inst, &|r: &Read| initial.lookup(r), Some(shell.clone()));
        if let Some(b) = before {
            builder.restore(b);
        }
        out
    }
}

impl Builds {
    pub fn errors(&self) -> usize {
        self.diagnostics.iter().filter(|d| d.is_error()).count()
    }

    /// The space a build takes in its own box (min, max, inclusive): its blocks' bounding
    /// box, grown to cover every reactive variant.
    pub fn extent(&self, path: &Path) -> Option<(BoxPos, BoxPos)> {
        self.reserved
            .get(path)
            .copied()
            .or_else(|| self.boxes.get(path)?.bounds())
    }
}

/// Runs the build of every `build` component under `root` (in every case of a reactive
/// `{% if %}`), in the initial state, and measures reactive builds in every variant.
///
/// Builds run in tree order (pre-order), drawing on from expansion's shuffle `bags`
/// ([`crate::expand::Expansion::bags`]). A reactive build's variants are measured from the
/// same draws as its initial run (the bags are restored around them), so they don't move
/// anything else's draws.
pub fn run(checked: &Checked, bags: Bags, root: &Instance, initial: &Initial) -> Builds {
    let mut builder = Builder::with_bags(checked, bags);
    let mut out = Builds::default();
    let lookup = |r: &Read| initial.lookup(r);
    let mut stack = vec![root];
    while let Some(n) = stack.pop() {
        if let Kind::Component { build: true, .. } = n.kind {
            // Only a reactive build runs again, so only it needs the bags kept.
            let before = (!bool_reads(n, initial).is_empty()).then(|| builder.snapshot());
            let (bx, diags) = builder.run(n, &lookup);
            out.diagnostics.extend(diags);
            if let Some(before) = before {
                let after = builder.snapshot();
                let (ext, variants) =
                    variant_extent(&mut builder, n, initial, &bx, &before, &mut out.diagnostics);
                builder.restore(after);
                if let Some(ext) = ext {
                    out.reserved.insert(n.path.clone(), ext);
                }
                if let Some(v) = variants {
                    out.variants.insert(n.path.clone(), v);
                }
            }
            out.boxes.insert(n.path.clone(), bx);
        }
        // Reverse, so builds run (and report) in tree order.
        stack.extend(n.children.iter().rev());
    }
    out.bags = Some(builder.snapshot());
    out
}

/// The boolean runtime reads in a build's params and properties.
fn bool_reads(inst: &Instance, initial: &Initial) -> Vec<Read> {
    let mut reads: Vec<Read> = inst
        .attrs
        .iter()
        .map(|a| &a.value)
        .chain(inst.props.values().map(|p| &p.value))
        .filter(|v| v.is_runtime())
        .flat_map(|v| v.residual().reads())
        .filter(|r| matches!(initial.lookup(r), Some(Value::Bool(_))))
        .collect();
    reads.sort();
    reads.dedup();
    reads
}

/// Runs every variant of a reactive build: the union of all bounds, if it is larger than the
/// initial box's, and every variant's box. Only the initial run reports errors (the variants
/// only measure). Each variant starts from `before`, the bags the initial run started from, so
/// it makes the same random draws (the caller restores the bags afterwards).
fn variant_extent(
    builder: &mut Builder<'_>,
    inst: &Instance,
    initial: &Initial,
    first: &BuildBox,
    before: &Bags,
    diags: &mut Vec<Diagnostic>,
) -> (Option<(BoxPos, BoxPos)>, Option<Variants>) {
    let mut reads = bool_reads(inst, initial);
    if reads.is_empty() {
        return (None, None);
    }
    if reads.len() > MAX_VARIANT_READS {
        diags.push(
            Diagnostic::warning(
                inst.span,
                format!(
                    "this build reads {} runtime true/false values; layout measures it in every combination of the first {MAX_VARIANT_READS} only",
                    reads.len()
                ),
            )
            .note("a variant larger than the ones measured may overlap its neighbours"),
        );
        reads.truncate(MAX_VARIANT_READS);
    }
    let mut ext = first.bounds();
    let mut boxes = Vec::new();
    let mut init = 0;
    for (i, r) in reads.iter().enumerate() {
        if matches!(initial.lookup(r), Some(Value::Bool(true))) {
            init |= 1 << i;
        }
    }
    for combo in 0u32..(1 << reads.len()) {
        let set = |r: &Read| {
            reads
                .iter()
                .position(|x| x == r)
                .map(|i| Value::Bool(combo & (1 << i) != 0))
                .or_else(|| initial.lookup(r))
        };
        builder.restore(before.clone());
        let (bx, _) = builder.run(inst, &set);
        ext = match (ext, bx.bounds()) {
            (Some((a0, a1)), Some((b0, b1))) => Some((
                (a0.0.min(b0.0), a0.1.min(b0.1), a0.2.min(b0.2)),
                (a1.0.max(b1.0), a1.1.max(b1.1), a1.2.max(b1.2)),
            )),
            (a, b) => a.or(b),
        };
        boxes.push(bx);
    }
    let variants = Variants {
        reads,
        boxes,
        initial: init,
    };
    (ext.filter(|e| Some(*e) != first.bounds()), Some(variants))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Checks and expands a one-file program whose map is `tiny` and runs its builds.
    pub(crate) fn builds_of(src: &str, seed: u64) -> (Builds, Instance) {
        let checked = crate::check::check_str(src);
        assert_eq!(
            checked.errors(),
            0,
            "{}",
            checked.program.render_diagnostics()
        );
        let exp = crate::expand::expand_map(&checked, seed);
        assert_eq!(exp.errors(), 0, "{:?}", exp.diagnostics);
        let root = exp.root.expect("a map");
        let initial = Initial::new(&root);
        let b = run(&checked, exp.bags, &root, &initial);
        (b, root)
    }

    fn one_box(body: &str, params: &str, seed: u64) -> (BuildBox, Vec<Diagnostic>) {
        let src = format!(
            "component thing({params}) -> Prop {{ fn build(box: Box) {{ {body} }} }}\n\
             component m() {{ <map title=\"t\"><area><thing/></area></map> }}"
        );
        let (b, _) = builds_of(&src, seed);
        let bx = b.boxes.values().next().cloned().unwrap_or_default();
        (bx, b.diagnostics)
    }

    fn blocks(bx: &BuildBox) -> Vec<(BoxPos, &str)> {
        bx.blocks
            .iter()
            .map(|(p, b)| (*p, b.block.as_str()))
            .collect()
    }

    #[test]
    fn set_loops_and_lets_place_blocks() {
        let (bx, d) = one_box(
            "let top = h + 1; for y in 0..h { box.set(0, y, 0, \"oak_log\"); } \
             box.set(0, top, 0, \"lantern\"); box.mark(\"lamp\", 0, top, 0);",
            "h: int = 2",
            0,
        );
        assert!(d.is_empty(), "{d:?}");
        assert_eq!(
            blocks(&bx),
            [
                ((0, 0, 0), "oak_log"),
                ((0, 1, 0), "oak_log"),
                ((0, 3, 0), "lantern")
            ]
        );
        assert_eq!(bx.marks.get("lamp"), Some(&(0, 3, 0)));
        assert_eq!(bx.bounds(), Some(((0, 0, 0), (0, 3, 0))));
    }

    #[test]
    fn while_assignment_if_and_clear() {
        let (bx, d) = one_box(
            "let x = -2; while x <= 2 { if x == 0 { box.set(x, 0, 0, \"stone\"); } \
             else if x > 0 { box.set(x, 1, 0, \"dirt\"); } else { box.set(x, 0, 1, \"sand\"); } \
             x += 1; } box.clear(2, 1, 0);",
            "",
            0,
        );
        assert!(d.is_empty(), "{d:?}");
        assert_eq!(
            blocks(&bx),
            [
                ((-2, 0, 1), "sand"),
                ((-1, 0, 1), "sand"),
                ((0, 0, 0), "stone"),
                ((1, 1, 0), "dirt")
            ]
        );
        assert_eq!(bx.bounds(), Some(((-2, 0, 0), (1, 1, 1))));
    }

    #[test]
    fn real_arithmetic_matches_the_evaluator() {
        // 7 / 2 floors to 3; 0.33 * 0.5 floors to 0.16, so the comparison is true.
        let (bx, d) = one_box(
            "let n = 7 / 2; if 0.33 * 0.5 == 0.16 { box.set(n, 0, 0, \"stone\"); }",
            "",
            0,
        );
        assert!(d.is_empty(), "{d:?}");
        assert_eq!(blocks(&bx), [((3, 0, 0), "stone")]);
    }

    #[test]
    fn random_draws_are_independent_and_seeded() {
        let body = "for x in 0..200 { if chance(0.3) { box.set(x, 0, 0, \"stone\"); } }";
        let (a, _) = one_box(body, "", 1);
        let (b, _) = one_box(body, "", 1);
        assert_eq!(a, b, "same seed, same box");
        // `chance` is an independent draw per iteration: about 30% hit (mean 60, sd 6.5;
        // the bounds are over 4 sd wide).
        let n = a.blocks.len();
        assert!((30..=90).contains(&n), "{n} hits of 200");
        let differs = (2..6).any(|s| one_box(body, "", s).0 != a);
        assert!(differs, "the seed changes the draws");
    }

    #[test]
    fn a_build_shares_its_bags_across_instances_and_with_expansion() {
        // `tall` is drawn in markup (the param) and `pick` in `build`: three instances, each
        // bag a round of three.
        let src = "component post(tall: int = 1~3) -> Prop { \
                   fn build(box: Box) { box.set(0, tall, 0, \"stone\" | \"dirt\" | \"sand\"); } }\n\
                   component m() { <map title=\"t\"><area><post/><post/><post/></area></map> }";
        let (b, _) = builds_of(src, 4);
        assert!(b.diagnostics.is_empty(), "{:?}", b.diagnostics);
        let mut heights = Vec::new();
        let mut kinds = Vec::new();
        for bx in b.boxes.values() {
            for ((_, y, _), blk) in &bx.blocks {
                heights.push(*y);
                kinds.push(blk.block.clone());
            }
        }
        heights.sort();
        kinds.sort();
        assert_eq!(heights, [1, 2, 3]);
        assert_eq!(kinds, ["dirt", "sand", "stone"]);
    }

    #[test]
    fn reactive_variants_replay_the_same_draws() {
        // The variant run (lit = false) must not advance the bag the next build draws from.
        let lamp = "component lamp(lit: bool = false) -> Prop { fn build(box: Box) { \
                    let h = 1~4; if lit { box.set(0, h, 0, \"lantern\"); } else { box.set(0, h, 0, \"stone\"); } } }";
        let reactive = format!(
            "{lamp}\ncomponent m() {{ <map title=\"t\"><area><lamp lit={{glow}}/><lamp/><lamp/></area></map> state glow: bool = true; }}"
        );
        let plain = format!(
            "{lamp}\ncomponent m() {{ <map title=\"t\"><area><lamp lit={{true}}/><lamp/><lamp/></area></map> state glow: bool = true; }}"
        );
        let ys = |src: &str| -> Vec<i32> {
            let (b, _) = builds_of(src, 2);
            b.boxes
                .values()
                .flat_map(|bx| bx.blocks.keys().map(|p| p.1))
                .collect()
        };
        assert_eq!(ys(&reactive), ys(&plain));
    }

    #[test]
    fn properties_and_params_are_visible() {
        let (bx, d) = one_box(
            "box.set(0, 0, 0, palette.stone); box.set(1, 0, 0, if lit { \"lantern\" } else { \"soul_lantern\" });",
            "lit: bool = true",
            0,
        );
        assert!(d.is_empty(), "{d:?}");
        assert_eq!(
            blocks(&bx),
            [((0, 0, 0), "cobblestone"), ((1, 0, 0), "lantern")]
        );
    }

    #[test]
    fn endless_while_hits_the_cap() {
        let (_, d) = one_box("let x = 0; while x < 1 { x += 0; }", "", 0);
        assert_eq!(d.len(), 1, "{d:?}");
        assert!(d[0].message.contains("ran 10000 times"), "{}", d[0].message);
    }

    #[test]
    fn coordinates_outside_the_box_are_errors() {
        let (_, d) = one_box("box.set(0, 300, 0, \"stone\");", "", 0);
        assert_eq!(d.len(), 1, "{d:?}");
        assert!(d[0].message.contains("outside the build box"));
    }

    #[test]
    fn runtime_state_uses_its_initial_value() {
        let src = "component lamp(lit: bool = false) -> Prop { fn build(box: Box) { \
                   box.set(0, 0, 0, if lit { \"lantern\" } else { \"soul_lantern\" }); } }\n\
                   component m() { <map title=\"t\"><area><lamp lit={glow}/></area></map> \
                   state glow: bool = true; }";
        let (b, _) = builds_of(src, 0);
        assert!(b.diagnostics.is_empty(), "{:?}", b.diagnostics);
        let bx = b.boxes.values().next().unwrap();
        assert_eq!(blocks(bx), [((0, 0, 0), "lantern")]);
    }
}
