//! The build stage: runs `fn build(box)` for every component that has one (LANGUAGE.md §8,
//! "Generated props measure themselves").
//!
//! Each build runs in its own local box ((0, 0, 0) is the bottom centre), facing forward (its
//! front is the -z side; layout turns it to face the road). Layout measures the footprint
//! from the blocks placed ([`crate::expand::interp::BuildBox::bounds`]) and keeps the marks for
//! layout and script. The interpreter itself is [`crate::expand::interp`].
//!
//! **Reactive builds** (docs/LAYOUT.md, "Reactive footprints"; docs/SCRIPT.md, "Reactive
//! blocks"): a build whose params or properties read runtime state may build differently in
//! another state. What a build may read at runtime (user, 2026-12-01):
//!
//! - **true/false and enum state** (read directly: `lit={burning}`, `lit={a && !b}`,
//!   `look={mood}`, `dark={mood == Mood.grim}`): the build runs once per combination of their
//!   values (at most [`MAX_BUILD_VARIANTS`] combinations), and [`Builds::extent`] is the union
//!   of all their bounding boxes, so layout reserves room for every variant. The box kept is
//!   the initial one; every variant's box is kept too ([`Builds::variants`]), so realize can
//!   draw each and diff it against the initial world.
//! - **anything else** (an `int` or `real` state, a value computed from one, even a true/false
//!   one like `lit={level > 0.5}`) is an error where the build uses it
//!   ([`crate::expand::interp`]): its blocks would stay in the initial state. No int variants
//!   and no derived conditions (recursion and state make them unsound). Except a read the
//!   component keeps up to date itself: one watched by a `when <value> changes` block that
//!   writes its box (`box.set`..., directly or through functions; docs/SCRIPT.md, "`box` at
//!   runtime"). The build reads it at its initial value, and the block keeps the blocks up to
//!   date.
//! - `chance(...)` and `a~b` with a runtime argument are errors in a build.
//!
//! **The draw check.** Every variant starts from the bags the initial run started from, so a
//! random operator gives the same values in every look as long as each operator takes the same
//! draws, in the same order, in every look. A reactive build that draws differently in some
//! variant (a `chance` under `if lit`, a `chance(p)` whose `p` is 0 or 1 in one look and
//! draws in another, a range whose bounds follow the state) would change blocks that don't
//! depend on the state; that is an error at the first diverging operator.
//!
//! Builds inside every case of a reactive `{% if %}` run too, so layout can measure each case.

use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;

use crate::check::Checked;
use crate::expand::Bags;
use crate::expand::bags::{Draw, DrawFrom};
use crate::expand::interp::{BoxPos, BuildBox, Builder, Claim, RunsIn, ShellCx};
use crate::expand::late::Request;
use crate::expand::value::{Read, Value};
use crate::expand::{Instance, Kind, Path};
use crate::reactive::Initial;
use crate::syntax::diag::Diagnostic;
use crate::world::{BlockPos, BlockState, Frame, Turn};

/// The most variants (combinations of the runtime true/false and enum values it reads) one
/// build is drawn in: 4 true/false reads, or an enum of up to 16 values.
pub const MAX_BUILD_VARIANTS: usize = 16;

/// Every build's output, by the instance's path.
#[derive(Debug, Default)]
pub struct Builds {
    /// The initial state's box.
    pub boxes: BTreeMap<Path, BuildBox>,
    /// For reactive builds: the union of every variant's bounds (min, max), when it is larger
    /// than the initial box's.
    pub reserved: BTreeMap<Path, (BoxPos, BoxPos)>,
    /// For reactive builds: the box of every combination of their runtime true/false and
    /// enum reads.
    pub variants: BTreeMap<Path, Variants>,
    /// What each build asked to place (`place(...)`), for the late phase ([`crate::late`]).
    pub places: BTreeMap<Path, Places>,
    /// What the late phase put under late elements so they don't hang over a slope or the
    /// water, by the element's path: world columns filled from the ground up to a block.
    pub supports: BTreeMap<Path, Vec<Support>>,
    /// The blocks each area's roads are drawn with (the late phase ran its road's build), by the
    /// path of the element whose road it is, in the order they are set.
    pub roads: BTreeMap<Path, Vec<(BlockPos, BlockState)>>,
    pub diagnostics: Vec<Diagnostic>,
}

/// The `place` calls of one build.
#[derive(Clone, Debug, Default)]
pub struct Places {
    /// In the initial state, in order.
    pub initial: Vec<Request>,
    /// For a reactive build: in each of its looks ([`Variants`], by combination).
    pub looks: Vec<Vec<Request>>,
}

/// One column under a late element, filled from `bottom` (just above the ground) to just below `top` with `block`
/// (as it stands in the world).
#[derive(Clone, PartialEq, Debug)]
pub struct Support {
    pub bottom: i32,
    pub top: BlockPos,
    pub block: BlockState,
}

/// A reactive build in every state it can be in.
#[derive(Clone, Debug, PartialEq)]
pub struct Variants {
    /// The runtime true/false and enum values it reads (sorted).
    pub reads: Vec<Read>,
    /// The values each read takes, by digit: `[false, true]` for a true/false read, an enum's
    /// variants in declaration order.
    pub values: Vec<Vec<Value>>,
    /// One box per combination, numbered in mixed radix: read 0 is the lowest digit (the
    /// index of its value in `values[0]`), each next read's digit is worth the product of the
    /// sizes before it. With only true/false reads, bit `i` is the value of `reads[i]`.
    pub boxes: Vec<BuildBox>,
    /// The combination of the initial state.
    pub initial: usize,
}

impl Variants {
    /// The weight of read `i`'s digit.
    pub fn weight(&self, i: usize) -> usize {
        self.values[..i].iter().map(Vec::len).product()
    }

    /// The value of each read in combination `combo`.
    pub fn combination(&self, combo: usize) -> Vec<&Value> {
        self.values
            .iter()
            .enumerate()
            .map(|(i, vs)| &vs[(combo / self.weight(i)) % vs.len()])
            .collect()
    }
}

/// The initial value of a runtime read a build can be drawn in every state of: true/false and
/// enum state. Anything else stays runtime, which `build` reports where it is used.
fn variant_value(initial: &Initial, r: &Read) -> Option<Value> {
    match initial.lookup(r)? {
        v @ (Value::Bool(_) | Value::Enum { .. }) => Some(v),
        _ => None,
    }
}

/// What a build reads for a runtime value outside its variants: nothing (an error where it
/// is used), or, for a read the component keeps up to date itself (`kept`: a `when <value>
/// changes` block watching it writes the box, [`Checked::box_kept_reads`]), the value's
/// initial one: the build draws the initial look and the block does the rest (docs/SCRIPT.md,
/// "What a build may read").
fn read_value(initial: &Initial, r: &Read, kept: &BTreeSet<Read>) -> Option<Value> {
    if kept.contains(r) {
        initial.lookup(r)
    } else {
        variant_value(initial, r)
    }
}

/// Runs attachments' builds during layout, against their building's shell (its marks),
/// with the builder the build stage used ([`run`]), drawing on from its bags
/// ([`AttachmentBuilder`]; [`AttachmentBuilder::into_builder`] hands it on to the script).
pub fn attachment_builder<'a, 'i>(
    checked: &'a Checked,
    builder: Builder<'a>,
    initial: &'i Initial,
) -> AttachmentBuilder<'a, 'i> {
    AttachmentBuilder {
        builder,
        checked,
        initial,
        variants: BTreeMap::new(),
    }
}

/// Layout's builder of attachments ([`crate::layout::AttachBuild`]): each runs as a
/// [`build_job`] against its building's shell. A `dry` run (to collect its claims before the
/// shell has windows) leaves the bags as they were; layout puts them back (and forgets the
/// variants) when it throws a building's attempt away.
pub struct AttachmentBuilder<'a, 'i> {
    builder: Builder<'a>,
    checked: &'a Checked,
    initial: &'i Initial,
    /// Every reactive attachment's variants (of its kept run), by its path.
    variants: BTreeMap<Path, Variants>,
}

impl<'a> AttachmentBuilder<'a, '_> {
    /// The builder, after layout: its bags go on to the script.
    pub fn into_builder(self) -> Builder<'a> {
        self.builder
    }

    /// Every reactive attachment's variants (of its kept run), by the attachment's path.
    pub fn variants(&self) -> &BTreeMap<Path, Variants> {
        &self.variants
    }
}

/// What [`crate::layout::AttachBuild::save`] keeps: the bags, and the variants found so far.
#[derive(Clone, Debug)]
pub struct AttachState {
    bags: Bags,
    variants: BTreeMap<Path, Variants>,
}

impl crate::layout::AttachBuild for AttachmentBuilder<'_, '_> {
    fn run(&mut self, inst: &Instance, shell: &Rc<ShellCx>, dry: bool) -> BuildJob {
        let before = dry.then(|| self.builder.snapshot());
        let job = build_job(
            &mut self.builder,
            self.checked,
            self.initial,
            inst,
            &RunsIn::Shell(shell.clone()),
        );
        match before {
            Some(b) => self.builder.restore(b),
            None => {
                if let Some(v) = &job.variants {
                    self.variants.insert(inst.path.clone(), v.clone());
                }
            }
        }
        job
    }

    fn save(&self) -> AttachState {
        AttachState {
            bags: self.builder.snapshot(),
            variants: self.variants.clone(),
        }
    }

    fn restore(&mut self, s: AttachState) {
        self.builder.restore(s.bags);
        self.variants = s.variants;
    }
}

impl Builds {
    /// Keeps a build's output, under its instance's path.
    pub fn add(&mut self, path: &Path, job: BuildJob) {
        self.diagnostics.extend(job.diags);
        if let Some(ext) = job.reserved {
            self.reserved.insert(path.clone(), ext);
        }
        if let Some(variants) = job.variants {
            self.variants.insert(path.clone(), variants);
        }
        if !job.places.initial.is_empty() || job.places.looks.iter().any(|l| !l.is_empty()) {
            self.places.insert(path.clone(), job.places);
        }
        self.boxes.insert(path.clone(), job.bx);
    }

    /// Adds everything in `more` (the builds of a late element).
    pub fn extend(&mut self, more: Builds) {
        self.boxes.extend(more.boxes);
        self.reserved.extend(more.reserved);
        self.variants.extend(more.variants);
        self.places.extend(more.places);
        self.supports.extend(more.supports);
        self.roads.extend(more.roads);
        self.diagnostics.extend(more.diagnostics);
    }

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

    /// Where the build at `path` stands in the world, as layout placed it (`min`, `turn`):
    /// how its local box maps to world blocks, for realize and for `box.set` at runtime. Its
    /// footprint is the reserved extent (every reactive variant's bounds), so the mapping is
    /// the same in every variant (docs/SCRIPT.md, "`box` at runtime").
    pub fn frame(&self, path: &Path, min: BlockPos, turn: Turn) -> Option<Frame> {
        let (lo, hi) = self.extent(path)?;
        Some(Frame::of_extent(min, turn, lo, hi))
    }
}

/// Runs the build of every `build` component under `root` (in every case of a reactive
/// `{% if %}`), in the initial state, and measures reactive builds in every variant.
/// Attachments are left to layout, which runs them against their building's shell
/// ([`attachment_builder`]).
///
/// Builds run in tree order (pre-order) with expansion's kept expander, `builder`
/// ([`crate::expand::Expansion::builder`]), drawing on from its shuffle bags. A reactive build's variants are measured from the
/// same draws as its initial run (the bags are restored around them), so they don't move
/// anything else's draws.
pub fn run(
    checked: &Checked,
    builder: &mut Builder<'_>,
    root: &Instance,
    initial: &Initial,
) -> Builds {
    let mut out = Builds::default();
    let mut stack = vec![root];
    while let Some(n) = stack.pop() {
        if let Kind::Component {
            build: true,
            attachment: false,
            ..
        } = n.kind
        {
            let job = build_job(builder, checked, initial, n, &RunsIn::Box);
            out.add(&n.path, job);
        }
        // Reverse, so builds run (and report) in tree order.
        stack.extend(n.children.iter().rev());
    }
    out
}

/// One build's output ([`build_job`]).
#[derive(Debug, Default)]
pub struct BuildJob {
    /// The initial state's box (without its claims: [`BuildJob::claims`]).
    pub bx: BuildBox,
    /// For a reactive build: its box in every combination of its runtime true/false and enum
    /// reads.
    pub variants: Option<Variants>,
    /// For a reactive build: the union of every variant's bounds, when it is larger than the
    /// initial box's.
    pub reserved: Option<(BoxPos, BoxPos)>,
    /// An attachment's claims on its building's walls (`shell.claim`), the same in every look.
    pub claims: Vec<Claim>,
    /// What it asked to place.
    pub places: Places,
    pub diags: Vec<Diagnostic>,
}

/// Runs one build, for the build stage ([`run`], `shell` `None`) and for layout's attachments
/// (against their building's `shell`, [`attachment_builder`]): in the initial state, reading
/// the runtime values the component keeps up to date itself at their initial value
/// ([`read_value`]); then, for a reactive build, in every variant, with the draw check
/// ([`run_variants`]). Only a reactive build changes the bags other than by its initial run's
/// draws (it puts them back after its variants).
///
/// An attachment's claims must be the same in every variant (an error otherwise: the shell
/// plans its windows once); its variants become its looks (`plan::Attached::looks`).
pub fn build_job(
    builder: &mut Builder<'_>,
    checked: &Checked,
    initial: &Initial,
    inst: &Instance,
    site: &RunsIn,
) -> BuildJob {
    let kept = match inst.kind {
        Kind::Component { comp, .. } => checked.box_kept_reads(comp, &inst.whens),
        _ => BTreeSet::new(),
    };
    // Reads of elements that aren't in the map (yet): a late one has no state before it is
    // placed.
    let missing = std::cell::RefCell::new(BTreeSet::new());
    let lookup = |r: &Read| {
        if let Read::Field { of, .. } = r
            && initial.index.target(of).is_none()
        {
            missing.borrow_mut().insert((r.to_string(), of.to_string()));
        }
        read_value(initial, r, &kept)
    };
    let reads = variant_reads(checked, inst, initial);
    // Only a reactive build runs again, so only it needs the bags kept and its draws noted.
    let before = (!reads.is_empty()).then(|| builder.snapshot());
    if before.is_some() {
        builder.record_draws();
    }
    let (mut bx, mut diags) = builder.run_in(inst, &lookup, site);
    for (read, of) in missing.into_inner() {
        for d in diags
            .iter_mut()
            .filter(|d| d.is_error() && d.message.contains(&read))
        {
            d.notes.push(format!(
                "`{of}` isn't in the map when this build runs: what a `build` places (`place`) comes later, on the finished ground; read it in runtime code (a handler, a `when` block)"
            ));
        }
    }
    let first_errors = diags.iter().any(Diagnostic::is_error);
    let mut job = BuildJob::default();
    job.places.initial = builder.take_requests();
    if let Some(before) = before {
        let drawn = builder.take_draws();
        let after = builder.snapshot();
        let (ext, variants, looks) = run_variants(
            builder,
            checked,
            initial,
            inst,
            reads,
            &kept,
            &bx,
            (&before, &drawn),
            !first_errors,
            site,
            &mut diags,
        );
        builder.restore(after);
        if matches!(site, RunsIn::Shell(_)) && variants.boxes.iter().any(|v| v.claims != bx.claims)
        {
            diags.push(
                Diagnostic::error(
                    inst.span,
                    format!(
                        "`<{}>` claims different stretches of wall in different states (`shell.claim`)",
                        inst.tag
                    ),
                )
                .note("the shell plans its windows once, so an attachment's claims must be the same in every state: claim before anything that depends on the state"),
            );
        }
        job.reserved = ext;
        job.variants = Some(variants);
        job.places.looks = looks;
    }
    job.claims = std::mem::take(&mut bx.claims);
    job.bx = bx;
    job.diags = diags;
    job
}

/// The runtime true/false and enum reads in a build's params and properties, with the values
/// each takes (sorted by read).
fn variant_reads(checked: &Checked, inst: &Instance, initial: &Initial) -> Vec<(Read, Vec<Value>)> {
    let mut reads: Vec<Read> = inst
        .attrs
        .iter()
        .map(|a| &a.value)
        .chain(inst.props.values().map(|p| &p.value))
        .filter(|v| v.is_runtime())
        .flat_map(|v| v.residual().reads())
        .collect();
    reads.sort();
    reads.dedup();
    reads
        .into_iter()
        .filter_map(|r| {
            let values = match variant_value(initial, &r)? {
                Value::Bool(_) => vec![Value::Bool(false), Value::Bool(true)],
                Value::Enum { ty, .. } => {
                    let en = checked.env.enums.iter().find(|e| e.name == ty)?;
                    en.variants
                        .iter()
                        .map(|v| Value::Enum {
                            ty: ty.clone(),
                            variant: v.clone(),
                        })
                        .collect()
                }
                _ => return None,
            };
            Some((r, values))
        })
        .collect()
}

/// Runs every variant of a reactive build: the union of all bounds, if it is larger than the
/// initial box's, and every variant's box. Each variant starts from `before`, the bags the
/// initial run started from, so it makes the same random draws (the caller restores the bags
/// afterwards). Errors a variant meets that the initial run didn't (a runtime number used only
/// in another state) are reported once (`diags` holds the initial run's); then, when
/// `check_draws`, the draws of every variant
/// are compared with the initial run's (`drawn`): see the module docs, "The draw check".
#[allow(clippy::too_many_arguments)]
fn run_variants(
    builder: &mut Builder<'_>,
    checked: &Checked,
    initial: &Initial,
    inst: &Instance,
    mut reads: Vec<(Read, Vec<Value>)>,
    box_kept: &BTreeSet<Read>,
    first: &BuildBox,
    (before, drawn): (&Bags, &[Draw]),
    check_draws: bool,
    site: &RunsIn,
    diags: &mut Vec<Diagnostic>,
) -> (Option<(BoxPos, BoxPos)>, Variants, Vec<Vec<Request>>) {
    // Take reads in order while the combinations fit; the rest keep their initial value.
    let mut size = 1;
    let mut kept = 0;
    for (_, vs) in &reads {
        if size * vs.len() > MAX_BUILD_VARIANTS {
            break;
        }
        size *= vs.len();
        kept += 1;
    }
    if kept < reads.len() {
        let names: Vec<String> = reads[kept..].iter().map(|(r, _)| r.to_string()).collect();
        diags.push(
            Diagnostic::warning(
                inst.span,
                format!(
                    "this build reads too many runtime states to be drawn in every combination (at most {MAX_BUILD_VARIANTS}); {} keep their initial value",
                    names.join(", ")
                ),
            )
            .note("a variant larger than the ones measured may overlap its neighbours"),
        );
        reads.truncate(kept);
    }
    let (reads, values): (Vec<Read>, Vec<Vec<Value>>) = reads.into_iter().unzip();
    let mut variants = Variants {
        reads,
        values,
        boxes: Vec::new(),
        initial: 0,
    };
    for (i, (r, vs)) in variants.reads.iter().zip(&variants.values).enumerate() {
        let v = variant_value(initial, r);
        let k = vs.iter().position(|x| Some(x) == v.as_ref()).unwrap_or(0);
        variants.initial += k * variants.weight(i);
    }
    let mut ext = first.bounds();
    let mut errors: Vec<Diagnostic> = Vec::new();
    let mut diverged = !check_draws;
    let mut looks = Vec::new();
    for combo in 0..size {
        let vals = variants.combination(combo);
        let set = |r: &Read| {
            variants
                .reads
                .iter()
                .position(|x| x == r)
                .map(|i| vals[i].clone())
                .or_else(|| read_value(initial, r, box_kept))
        };
        builder.restore(before.clone());
        builder.record_draws();
        let (bx, ds) = builder.run_in(inst, &set, site);
        let mine = builder.take_draws();
        looks.push(builder.take_requests());
        for d in ds.into_iter().filter(Diagnostic::is_error) {
            let seen = diags
                .iter()
                .chain(&errors)
                .any(|x| x.span == d.span && x.message == d.message);
            if !seen {
                errors.push(d);
            }
        }
        if !diverged
            && combo != variants.initial
            && let Some(d) = draw_divergence(builder, checked, &variants, combo, drawn, &mine)
        {
            errors.push(d);
            diverged = true;
        }
        ext = match (ext, bx.bounds()) {
            (Some((a0, a1)), Some((b0, b1))) => Some((
                (a0.0.min(b0.0), a0.1.min(b0.1), a0.2.min(b0.2)),
                (a1.0.max(b1.0), a1.1.max(b1.1), a1.2.max(b1.2)),
            )),
            (a, b) => a.or(b),
        };
        variants.boxes.push(bx);
    }
    diags.extend(errors);
    (ext.filter(|e| Some(*e) != first.bounds()), variants, looks)
}
/// The draw check (module docs): the first random operator that draws differently in
/// combination `combo` (`mine`) than in the initial run (`initial`), as an error there.
///
/// Each operator's draws are compared on their own (its count, and for each draw whether it is
/// independent or from which bag): an operator's values depend only on its own draws, so
/// operators drawing in another order between them is fine. Of the operators that differ, the
/// one whose first differing draw comes earliest (in the initial run, else in the variant) is
/// reported.
fn draw_divergence(
    builder: &Builder<'_>,
    checked: &Checked,
    variants: &Variants,
    combo: usize,
    initial: &[Draw],
    mine: &[Draw],
) -> Option<Diagnostic> {
    type Site = (crate::syntax::source::FileId, crate::syntax::ast::NodeId);
    let by_site = |log: &[Draw]| {
        let mut m: BTreeMap<Site, Vec<(usize, DrawFrom)>> = BTreeMap::new();
        for (i, d) in log.iter().enumerate() {
            m.entry((d.file, d.node)).or_default().push((i, d.from));
        }
        m
    };
    let (a, b) = (by_site(initial), by_site(mine));
    let mut first: Option<(usize, usize, Site)> = None;
    for site in a.keys().chain(b.keys()) {
        let empty = Vec::new();
        let (xs, ys) = (a.get(site).unwrap_or(&empty), b.get(site).unwrap_or(&empty));
        let Some(k) =
            (0..xs.len().max(ys.len())).find(|&k| xs.get(k).map(|x| x.1) != ys.get(k).map(|y| y.1))
        else {
            continue;
        };
        // Order: where it diverges in the initial run, else (an extra draw) in the variant.
        let at = match (xs.get(k), ys.get(k)) {
            (Some(x), _) => (0, x.0),
            (None, Some(y)) => (1, y.0),
            (None, None) => continue,
        };
        if first.is_none_or(|(o, p, _)| (at.0, at.1) < (o, p)) {
            first = Some((at.0, at.1, *site));
        }
    }
    let (_, _, site) = first?;
    let draw = Draw {
        file: site.0,
        node: site.1,
        from: DrawFrom::Independent,
    };
    let span = builder.draw_span(&draw)?;
    let text = checked
        .program
        .sources
        .get(span.file)
        .text
        .get(span.start as usize..span.end as usize)
        .unwrap_or("")
        .to_string();
    let count = |m: &BTreeMap<Site, Vec<(usize, DrawFrom)>>| m.get(&site).map_or(0, Vec::len);
    let times = |n: usize| {
        if n == 1 {
            "1 time".to_string()
        } else {
            format!("{n} times")
        }
    };
    let state: Vec<String> = variants
        .reads
        .iter()
        .zip(variants.combination(combo))
        .map(|(r, v)| format!("{r} = {v}"))
        .collect();
    let (n0, n1) = (count(&a), count(&b));
    let how = if n0 == n1 {
        format!(
            "it draws {} in both, but from a different bag (its bounds change with the state)",
            times(n0)
        )
    } else {
        format!("it draws {} initially, {} there", times(n0), times(n1))
    };
    Some(
        Diagnostic::error(
            span,
            format!(
                "draws differ between looks of this reactive build: `{text}` draws differently with {} than in the initial state; move the reactive part into a handler",
                state.join(", ")
            ),
        )
        .note(how)
        .note("a reactive build must make the same random draws (the same calls, in the same order) in every state, so that the blocks that don't depend on the state stay where they are when it changes")
        .note("draw before or outside the state-dependent part (e.g. `let roll = chance(0.5);` then `if lit && roll`), keep `chance(p)` away from 0 and 1 where `p` follows the state, or update the blocks with `box.set` from a handler"),
    )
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
        let mut exp = crate::expand::expand_map(&checked, seed);
        assert_eq!(exp.errors(), 0, "{:?}", exp.diagnostics);
        let root = exp.root.expect("a map");
        let initial = Initial::new(&root);
        let b = run(&checked, &mut exp.builder, &root, &initial);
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
    fn log_of_and_leaves_of_give_a_woods_blocks() {
        let src = "component t() -> Prop { fn build(box: Box) { \
                   box.set(0, 0, 0, log_of(Wood.crimson)); \
                   box.set(0, 1, 0, leaves_of(Wood.pale_oak)); } }\n\
                   component m() { <map title=\"t\"><area><t/></area></map> }";
        let (b, _) = builds_of(src, 0);
        assert!(b.diagnostics.is_empty(), "{:?}", b.diagnostics);
        let bx = b.boxes.values().next().unwrap();
        assert_eq!(
            blocks(bx),
            [
                ((0, 0, 0), "crimson_stem"),
                ((0, 1, 0), "pale_oak_leaves[persistent=true]")
            ]
        );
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

/// What a build may read at runtime, and the draw check (module docs; user, 2026-12-01).
#[cfg(test)]
mod reactive_read_tests {
    use super::*;

    fn map(comp: &str, use_: &str, state: &str) -> String {
        format!("{comp}\ncomponent m() {{ <map title=\"t\"><area>{use_}</area></map> {state} }}")
    }

    fn errors(b: &Builds) -> Vec<&Diagnostic> {
        b.diagnostics.iter().filter(|d| d.is_error()).collect()
    }

    /// The builds of `src`, also where the checker already found a number from the state
    /// passed straight to a build's param (user, 2026-12-07): the build stage still judges
    /// what the checker can't see (through properties, or several components), and these tests
    /// are about it.
    fn run_builds(src: &str, seed: u64) -> Builds {
        let checked = crate::check::check_str(src);
        for d in checked.program.diagnostics.iter().filter(|d| d.is_error()) {
            assert!(d.message.contains("`build` reads"), "{d:?}");
        }
        let mut exp = crate::expand::expand_map(&checked, seed);
        assert_eq!(exp.errors(), 0, "{:?}", exp.diagnostics);
        let root = exp.root.expect("a map");
        let initial = Initial::new(&root);
        run(&checked, &mut exp.builder, &root, &initial)
    }

    #[test]
    fn a_runtime_real_in_a_build_is_an_error() {
        // Audit case A: was frozen at its initial value, with no variants and no error.
        let b = run_builds(
            &map(
                "component lamp(level: real = 0.0) -> Prop { fn build(box: Box) { \
                 if level > 0.5 { box.set(0, 0, 0, \"lantern\"); } } }",
                "<lamp level={glow}/>",
                "state glow: real = 1.0;",
            ),
            0,
        );
        let e = errors(&b);
        assert_eq!(e.len(), 1, "{:?}", b.diagnostics);
        assert!(
            e[0].message.contains("`build` reads `level > 0.5`"),
            "{}",
            e[0].message
        );
        assert!(e[0].message.contains("state `glow`"), "{}", e[0].message);
        assert!(
            e[0].notes.iter().any(|n| n.contains(
                "use an enum for a few states, or keep the blocks up to date with `box.set` in a `when <value> changes` block"
            )),
            "{:?}",
            e[0]
        );
        assert!(b.variants.is_empty());
    }

    #[test]
    fn a_bool_computed_from_a_real_is_an_error() {
        // Audit case B: no derived conditions.
        let b = run_builds(
            &map(
                "component lamp(lit: bool = false) -> Prop { fn build(box: Box) { \
                 if lit { box.set(0, 0, 0, \"lantern\"); } } }",
                "<lamp lit={glow > 0.5}/>",
                "state glow: real = 1.0;",
            ),
            0,
        );
        let e = errors(&b);
        assert_eq!(e.len(), 1, "{:?}", b.diagnostics);
        assert!(
            e[0].message.contains("`build` reads `lit`"),
            "{}",
            e[0].message
        );
    }

    #[test]
    fn a_runtime_int_used_only_in_another_state_is_an_error() {
        // The initial run never reads `n`; the variant with `lit` true does.
        let b = run_builds(
            &map(
                "component lamp(lit: bool = false, n: int = 0) -> Prop { fn build(box: Box) { \
                 if lit { box.set(0, n, 0, \"lantern\"); } } }",
                "<lamp lit={burning} n={count}/>",
                "state burning: bool = false; state count: int = 2;",
            ),
            0,
        );
        let e = errors(&b);
        assert_eq!(e.len(), 1, "{:?}", b.diagnostics);
        assert!(
            e[0].message.contains("`build` reads `n`"),
            "{}",
            e[0].message
        );
    }

    #[test]
    fn an_unused_runtime_number_is_fine() {
        let b = run_builds(
            &map(
                "component lamp(lit: bool = false, n: int = 0) -> Prop { fn build(box: Box) { \
                 if lit { box.set(0, 0, 0, \"lantern\"); } } }",
                "<lamp lit={burning} n={count}/>",
                "state burning: bool = false; state count: int = 2;",
            ),
            0,
        );
        assert!(b.diagnostics.is_empty(), "{:?}", b.diagnostics);
        assert_eq!(b.variants.values().next().map(|v| v.boxes.len()), Some(2));
    }

    #[test]
    fn chance_and_ranges_with_runtime_arguments_are_errors_in_a_build() {
        let b = run_builds(
            &map(
                "component lamp(level: real = 0.0) -> Prop { fn build(box: Box) { \
                 if chance(level) { box.set(0, 0, 0, \"lantern\"); } } }\n\
                 component post(h: int = 1) -> Prop { fn build(box: Box) { \
                 box.set(1, 1~h, 0, \"stone\"); } }",
                "<lamp level={glow}/><post h={tall}/>",
                "state glow: real = 0.5; state tall: int = 4;",
            ),
            0,
        );
        let e: Vec<&str> = errors(&b).iter().map(|d| d.message.as_str()).collect();
        assert_eq!(e.len(), 2, "{:?}", b.diagnostics);
        assert!(
            e[0].contains("`chance(level)` in a `build` depends on state `glow`"),
            "{}",
            e[0]
        );
        assert!(
            e[1].contains("`1~h` in a `build` depends on state `tall`"),
            "{}",
            e[1]
        );
    }

    #[test]
    fn a_chance_at_zero_or_one_in_one_look_fails_the_draw_check() {
        // Audit case C: `chance(1.0)` takes no draw, so with `lit` every later iteration's
        // draw moved by one (blocks that don't depend on `lit` changed with it).
        let b = run_builds(
            &map(
                "component lamp(lit: bool = false) -> Prop { fn build(box: Box) { \
                 for i in 0..40 { let p = if lit && i == 0 { 1.0 } else { 0.5 }; \
                 if chance(p) { box.set(i, 0, 0, \"stone\"); } } } }",
                "<lamp lit={glow}/>",
                "state glow: bool = false;",
            ),
            0,
        );
        let e = errors(&b);
        assert_eq!(e.len(), 1, "{:?}", b.diagnostics);
        let m = &e[0].message;
        assert!(m.starts_with("draws differ between looks"), "{m}");
        assert!(m.contains("`chance(p)`"), "{m}");
        assert!(m.contains("move the reactive part into a handler"), "{m}");
        assert!(
            e[0].notes[0].contains("40 times initially, 39 times there"),
            "{:?}",
            e[0].notes
        );
    }

    #[test]
    fn a_chance_only_in_one_look_fails_the_draw_check() {
        // `if lit { chance } ; chance`: the first `chance` draws only with `lit`.
        let b = run_builds(
            &map(
                "component lamp(lit: bool = false) -> Prop { fn build(box: Box) { \
                 if lit { if chance(0.5) { box.set(0, 1, 0, \"stone\"); } } \
                 for i in 0..10 { if chance(0.4) { box.set(i, 0, 0, \"stone\"); } } } }",
                "<lamp lit={glow}/>",
                "state glow: bool = false;",
            ),
            0,
        );
        let e = errors(&b);
        assert_eq!(e.len(), 1, "{:?}", b.diagnostics);
        assert!(
            e[0].message.starts_with("draws differ between looks"),
            "{}",
            e[0].message
        );
        // The first `chance`, not the loop's.
        assert!(e[0].message.contains("`chance(0.5)`"), "{}", e[0].message);
        assert!(
            e[0].notes[0].contains("0 times initially, 1 time there"),
            "{:?}",
            e[0].notes
        );
    }

    #[test]
    fn a_range_whose_bounds_follow_the_state_fails_the_draw_check() {
        let b = run_builds(
            &map(
                "component lamp(lit: bool = false) -> Prop { fn build(box: Box) { \
                 let top = if lit { 9 } else { 6 }; box.set(0, 1~top, 0, \"stone\"); } }",
                "<lamp lit={glow}/>",
                "state glow: bool = false;",
            ),
            0,
        );
        let e = errors(&b);
        assert_eq!(e.len(), 1, "{:?}", b.diagnostics);
        assert!(
            e[0].notes[0].contains("from a different bag"),
            "{:?}",
            e[0].notes
        );
    }

    #[test]
    fn randomness_independent_of_the_state_keeps_working_with_the_same_draws() {
        // Draws first, then the state picks the block: every look has the same stones.
        let lamp = "component lamp(lit: bool = false) -> Prop { fn build(box: Box) { \
                    for i in 0..30 { let roll = chance(0.5); let h = 1~5; \
                    if roll { box.set(i, h, 0, if lit { \"glowstone\" } else { \"stone\" }); } } } }";
        let reactive = run_builds(
            &map(lamp, "<lamp lit={glow}/>", "state glow: bool = false;"),
            3,
        );
        assert!(
            reactive.diagnostics.is_empty(),
            "{:?}",
            reactive.diagnostics
        );
        let v = reactive.variants.values().next().expect("variants");
        let cells = |bx: &BuildBox| bx.blocks.keys().copied().collect::<Vec<_>>();
        assert_eq!(cells(&v.boxes[0]), cells(&v.boxes[1]));
        assert!(!v.boxes[1].blocks.is_empty());
        assert!(v.boxes[1].blocks.values().all(|b| b.block == "glowstone"));
        // The same draws as a plain (not reactive) build of each look.
        for (k, lit) in [(0, "false"), (1, "true")] {
            let plain = run_builds(&map(lamp, &format!("<lamp lit={{{lit}}}/>"), ""), 3);
            let bx = plain.boxes.values().next().unwrap();
            assert_eq!(bx, &v.boxes[k], "lit = {lit}");
        }
    }

    #[test]
    fn an_enum_read_makes_one_variant_per_value() {
        let src = "enum Mood { calm, grim, wild }\n".to_string()
            + &map(
                "component lamp(mood: Mood = Mood.calm, lit: bool = false) -> Prop { fn build(box: Box) { \
                 box.set(0, 0, 0, if mood == Mood.calm { \"stone\" } else if mood == Mood.grim { \"basalt\" } else { \"magma_block\" }); \
                 if lit { box.set(0, 1, 0, \"lantern\"); } } }",
                "<lamp mood={feel} lit={burning}/>",
                "state feel: Mood = Mood.grim; state burning: bool = true;",
            );
        let b = run_builds(&src, 0);
        assert!(b.diagnostics.is_empty(), "{:?}", b.diagnostics);
        let v = b.variants.values().next().expect("variants");
        assert_eq!(v.values.iter().map(Vec::len).collect::<Vec<_>>(), [2, 3]);
        assert_eq!(v.boxes.len(), 6);
        // Reads are sorted: `burning` is read 0 (true = 1), `feel` read 1, worth 2 (grim = 1).
        assert_eq!(v.initial, 1 + 2);
        let ground = |k: usize| v.boxes[k].blocks[&(0, 0, 0)].block.clone();
        assert_eq!(
            [ground(0), ground(2), ground(4), ground(5)],
            ["stone", "basalt", "magma_block", "magma_block"]
        );
        assert!(!v.boxes[2].blocks.contains_key(&(0, 1, 0)));
        assert!(v.boxes[3].blocks.contains_key(&(0, 1, 0)));
    }
}
