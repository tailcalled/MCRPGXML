//! Re-applied and decided values at runtime (docs/SCRIPT.md, "Where reactive `{% if %}`
//! works": "Re-applied values at runtime", "Decided at runtime"; the sinks themselves are in
//! `crate::check::places`).
//!
//! A place written into the world that follows the state chooses between *looks*: each
//! combination of the outcomes of its decisions (reactive `{% if %}`s, `if` choices, runtime
//! `bool`s; [`crate::reactive::Decisions`]). Every look is computed at compile time with the
//! same code as the initial world (`realize::make_entity`, `items::stack`, the sign's lines),
//! the choices taken as given ([`crate::reactive::Initial::forced`]); at runtime the look the
//! state gives is computed from the decisions' conditions ([`Compiler::emit_look`]). A runtime
//! whole number shown as it is (`name="Guard {hp}"`) is a macro argument in every look
//! (`$(n0)`): its value is copied into storage and the writing function is a macro function.
//!
//! **Re-applied targets** keep `#<key>.rwant` and `#<key>.rshown` (and `#<key>.rn<k>`,
//! `#<key>.rs<k>` for the numbers they show). `<key>.rupdate` is a watcher of every score the
//! decisions and numbers read (called by assignments, or after inventory changes): it computes
//! the look and numbers and, when anything differs from what was applied, runs `<key>.rapply`,
//! which writes every loaded target; unless every anchor chunk of the target is loaded it marks
//! the target pending and `sys/reactive/retry` runs `rapply` again every second until they
//! are, so a target in an unloaded chunk catches up as soon as it loads. Nothing runs per tick.
//!
//! - **Entities**: each field (its name, each data key, each setting, each equipment slot) is
//!   re-applied on its own, so a field is written only when its own inputs change (a script's
//!   `wake()` holds until the markup's `ai` condition flips; last writer wins). Fields with the
//!   same inputs share one target (`<path>.<first field>`).
//! - **Containers**: element by element ([`container_plan`]): an item element that comes and
//!   goes, or whose values change, is a small state machine; its stacks carry a source tag.
//! - **Signs**: the whole text.
//!
//! **Decided values** (a drop, a pickup's items, a spawner's slot) compute the look where they
//! happen (the death, the click, the spawn) and run that look's commands.

use std::collections::BTreeMap;

use super::Compiler;
use super::flow::Num;
use super::flow::value::ValFn;
use super::names::{self, Holder};
use crate::datapack::{Function, ResourceId};
use crate::expand::{Instance, Kind, Path, Role, Value};
use crate::reactive::{Decisions, Initial, MAX_COMBOS};
use crate::syntax::ast::Registry;
use crate::syntax::rich::Rich;
use crate::syntax::source::Span;
use crate::version::chunk::ReapplyKeys;
use crate::version::commands as cmd;
use crate::world::{BlockPos, Entity, ItemStack};

/// The decisions of one place, lowered: every look's number, each decision's conditions and
/// each number shown as IR.
#[derive(Clone, Debug)]
pub struct Looks {
    pub decisions: Decisions,
    /// Per decision, its conditions in order.
    pub conds: Vec<Vec<ValFn>>,
    /// How many looks.
    pub count: usize,
    /// The look of the initial world.
    pub initial: usize,
    /// The runtime numbers shown (macro argument `n<k>`).
    pub numbers: Vec<ValFn>,
}

impl Looks {
    /// The only look of a place that decides nothing.
    pub fn one() -> Looks {
        Looks {
            decisions: Decisions::default(),
            conds: Vec::new(),
            count: 1,
            initial: 0,
            numbers: Vec::new(),
        }
    }

    /// Whether it has more than one look.
    pub fn varies(&self) -> bool {
        self.count > 1
    }
}

/// What a re-applied target is.
#[derive(Clone, Debug)]
enum Written {
    /// Fields of an entity element with the same inputs: the commands of each look (as the
    /// entity).
    Entity { cmds: Vec<Vec<String>> },
    /// A container at a position, element by element.
    Container(BlockPos, ContainerPlan),
    /// A building's sign: its lines in each look (the position comes after realize).
    Sign(Vec<Vec<Vec<Rich>>>),
}

/// One re-applied target.
#[derive(Clone, Debug)]
pub struct Target {
    path: Path,
    /// After the path in its names: `""`, or `"<field>."` for an entity's fields.
    pre: String,
    span: Span,
    looks: Looks,
    kind: Written,
    /// Chunks the target is in: it is pending until all are loaded.
    anchors: Vec<BlockPos>,
    /// The reactive `{% if %}`s around it (a block target is written only while the outermost
    /// shows its case).
    within: Vec<(usize, usize)>,
    /// The numbers that are item counts (also passed clamped, as `c<k>`).
    counts: Vec<usize>,
}

/// One target of an entity element, for the calls made from elsewhere ([`Compiler::reapply_self`],
/// `wake()`, the speed setup).
#[derive(Clone, Debug)]
pub struct EntityGroup {
    /// The fields it writes.
    pub fields: Vec<String>,
    /// The command running its writer as the entity (`@s`).
    pub run: String,
    /// The look of the initial world, and the score holding the one applied.
    pub initial: usize,
    pub shown: Holder,
    /// It shows numbers (always written).
    pub numbers: bool,
    pub generation: Holder,
    pub look_obj: String,
}

/// A sign that follows the state, for after realize ([`sign_functions`]).
#[derive(Clone, Debug)]
pub struct SignSink {
    pub path: Path,
    /// Its lines in each look (numbers as macro arguments).
    pub lines: Vec<Vec<Vec<Rich>>>,
    /// The `execute` condition its writes run under (the reactive `{% if %}` around its
    /// building shows its case), or empty.
    pub guard: String,
    /// Commands copying its numbers into storage, and the storage path its writer takes them
    /// from (none without numbers).
    pub store: Vec<String>,
    pub args: Option<(String, String)>,
}

fn is_entity(n: &Instance) -> bool {
    matches!(
        n.kind,
        Kind::Vanilla {
            registry: Registry::Entity,
            ..
        }
    )
}

fn is_item(n: &Instance) -> bool {
    matches!(
        n.kind,
        Kind::Vanilla {
            registry: Registry::Item,
            ..
        }
    )
}

/// An item's own params (not a component's: those flow into its markup).
fn item_param(n: &Instance, name: &str) -> bool {
    is_item(n) && n.attr(name).is_some_and(|a| a.role == Role::Param)
}

/// What an entity's drops depend on: everything but its equipment and trades.
fn drop_part(c: &Instance) -> bool {
    c.slot.is_none() && !matches!(&c.kind, Kind::Native(k) if k == "trade")
}

/// The entities a spawner makes in one look, in order (not looking inside entities).
fn slot_entities<'i>(init: &Initial, n: &'i Instance, out: &mut Vec<&'i Instance>) {
    for c in init.children(n) {
        if is_entity(c) {
            out.push(c);
        } else {
            slot_entities(init, c, out);
        }
    }
}

/// Which number `v` shows (`count={n}`), if it is one.
fn number_index(d: &Decisions, v: &Value) -> Option<usize> {
    fn bare(r: crate::expand::value::Residual) -> crate::expand::value::Residual {
        match r {
            crate::expand::value::Residual::Const(Value::Runtime(x)) => bare((*x).clone()),
            r => r,
        }
    }
    if !v.is_runtime() {
        return None;
    }
    let r = bare(v.residual());
    d.numbers.iter().position(|n| bare(n.residual()) == r)
}

/// The number item element `c`'s `count` shows, if any.
fn count_number(d: &Decisions, c: &Instance) -> Option<usize> {
    c.attr("count").and_then(|a| number_index(d, &a.value))
}

// ===================== containers =====================

/// How a reactive container changes, element by element (docs/SCRIPT.md, "Containers").
#[derive(Clone, Debug)]
pub struct ContainerPlan {
    pub decisions: Decisions,
    /// The elements whose presence or values change (the others are left alone).
    pub elems: Vec<SourceElem>,
}

/// An item element of a reactive container that comes and goes or changes.
#[derive(Clone, Debug)]
pub struct SourceElem {
    pub path: Path,
    /// The tag its stacks carry (`source`).
    pub src: String,
    /// Its distinct stacks (numbers as macro arguments; a count shown as a number is 1).
    pub variants: Vec<ItemStack>,
    /// In each look: 0 absent, `v` showing `variants[v - 1]`.
    pub looks: Vec<usize>,
    /// The number its `count` shows.
    pub count: Option<usize>,
    /// Its components show numbers (written with a macro whenever it is applied).
    pub numbers: bool,
}

/// The source tag of an item element of a reactive container.
pub fn source_of(p: &Path) -> String {
    names::fn_path(p)
}

/// How container `n` follows the state, if it does: every element (in the order first seen)
/// whose presence differs between looks or whose stack changes. `None` for a container whose
/// contents never change, or one the runtime can't follow (an error or warning elsewhere).
pub fn container_plan(init: &Initial, n: &Instance) -> Option<ContainerPlan> {
    let mut d = Decisions::default();
    d.collect(n, init, &|_| true, &item_param).ok()?;
    if d.is_empty() || d.combos() > MAX_COMBOS {
        return None;
    }
    let looks = d.combos();
    let mut order: Vec<Path> = Vec::new();
    let mut per: BTreeMap<Path, (Vec<Option<ItemStack>>, Option<usize>)> = BTreeMap::new();
    for k in 0..looks {
        let fi = init.forced(&d, k);
        for c in fi.children(n) {
            let Some(mut s) = crate::items::stack(&fi, c) else {
                continue;
            };
            s.source = Some(source_of(&c.path));
            let e = per.entry(c.path.clone()).or_insert_with(|| {
                order.push(c.path.clone());
                (vec![None; looks], count_number(&d, c))
            });
            e.0[k] = Some(s);
        }
    }
    let mut elems = Vec::new();
    for p in order {
        let (stacks, count) = per.remove(&p).unwrap_or_default();
        let numbers = stacks
            .iter()
            .flatten()
            .any(|s| cmd::uses_macro(&format!("{s:?}")));
        let same = stacks.iter().all(|s| *s == stacks[0]);
        if same && !numbers && count.is_none() {
            continue;
        }
        let mut variants: Vec<ItemStack> = Vec::new();
        let looks = stacks
            .into_iter()
            .map(|s| match s {
                None => 0,
                Some(s) => match variants.iter().position(|v| *v == s) {
                    Some(i) => i + 1,
                    None => {
                        variants.push(s);
                        variants.len()
                    }
                },
            })
            .collect();
        elems.push(SourceElem {
            src: source_of(&p),
            path: p,
            variants,
            looks,
            count,
            numbers,
        });
    }
    (!elems.is_empty()).then_some(ContainerPlan {
        decisions: d,
        elems,
    })
}

// ===================== entities =====================

/// The decisions of equipment slot `s` of entity `n`: the reactive `{% if %}`s among its
/// children holding an element for that slot, and the values of those elements' items.
fn slot_decisions(n: &Instance, s: &str, init: &Initial) -> Option<Decisions> {
    fn holds(n: &Instance, s: &str) -> bool {
        n.children.iter().any(|c| match &c.kind {
            Kind::Switch | Kind::Case { .. } => holds(c, s),
            _ => c.slot.as_deref() == Some(s),
        })
    }
    fn walk(cs: &[Instance], s: &str, init: &Initial, d: &mut Decisions) -> Option<()> {
        for c in cs {
            if c.kind == Kind::Switch {
                if holds(c, s) {
                    d.switch(c);
                    for case in &c.children {
                        walk(&case.children, s, init, d)?;
                    }
                }
            } else if c.slot.as_deref() == Some(s) {
                d.collect(c, init, &|_| true, &item_param).ok()?;
            }
        }
        Some(())
    }
    let mut d = Decisions::default();
    walk(&n.children, s, init, &mut d)?;
    Some(d)
}

/// The element filling equipment slot `s` of `n` in the world `init` gives (the item, or the
/// first item in a `<group slot>`).
fn slot_item<'i>(init: &Initial, n: &'i Instance, s: &str) -> Option<&'i Instance> {
    fn first<'i>(init: &Initial, c: &'i Instance) -> Option<&'i Instance> {
        if c.kind == Kind::Native("group".into()) {
            return init.children(c).into_iter().find_map(|g| first(init, g));
        }
        crate::items::stack(init, c).map(|_| c)
    }
    init.children(n)
        .into_iter()
        .filter(|c| c.slot.as_deref() == Some(s))
        .find_map(|c| first(init, c))
}

impl<'a> Compiler<'a> {
    /// Lowers the decisions `d` of a place (`what`, for messages): `None` (with an error) when
    /// the runtime can't compute them, a single look when there are none.
    pub(super) fn looks(&mut self, d: Decisions, span: Span, what: &str) -> Option<Looks> {
        if d.is_empty() {
            return Some(Looks::one());
        }
        let count = d.combos();
        if count > MAX_COMBOS {
            self.diags
                .push(crate::check::places::too_many(what, span, count));
            return None;
        }
        let mut conds = Vec::new();
        let unwatched = |c: &mut Compiler<'a>, u: super::Unsup| c.unwatchable(span, &u);
        for dec in &d.list {
            let mut cs = Vec::new();
            for c in &dec.conds {
                match self.value_fn(c, Num::Bool, span) {
                    Ok(ir) => cs.push(ir),
                    Err(u) => {
                        unwatched(self, u);
                        return None;
                    }
                }
            }
            conds.push(cs);
        }
        let mut numbers = Vec::new();
        for n in &d.numbers {
            match self.value_fn(n, Num::Int, span) {
                Ok(ir) => numbers.push(ir),
                Err(u) => {
                    unwatched(self, u);
                    return None;
                }
            }
        }
        let initial = d.initial(self.initial);
        Some(Looks {
            decisions: d,
            conds,
            count,
            initial,
            numbers,
        })
    }

    /// Commands computing the look the state gives now into `into`.
    pub(super) fn emit_look(&mut self, f: &mut Function, looks: &Looks, into: &Holder) {
        f.cmd(cmd::score_set(&into.name, &into.obj, 0));
        let host = into.name.trim_start_matches('#').to_string();
        let mut base = 0;
        let radices = looks.decisions.radices();
        for (i, (conds, radix)) in looks.conds.iter().zip(radices).enumerate() {
            let d = self.names.sys(&format!("look{i}"));
            f.cmd(cmd::score_set(&d.name, &d.obj, conds.len() as i32));
            for (k, c) in conds.iter().enumerate().rev() {
                let set = cmd::score_set(&d.name, &d.obj, k as i32);
                match c.konst() {
                    Some(1..) => {
                        f.cmd(set);
                    }
                    Some(_) => {}
                    None => {
                        let cond = self.value_cond(&host, f, c, &mut base);
                        f.cmd(cmd::when(&cond, &set));
                    }
                }
            }
            for k in 1..=conds.len() {
                f.cmd(cmd::when(
                    &cmd::matches(&d.name, &d.obj, &k.to_string()),
                    &cmd::score_add(&into.name, &into.obj, (k * radix) as i32),
                ));
            }
        }
    }

    /// The initial state with the choices of look `look` taken as given (and the numbers as
    /// their macro arguments).
    fn look_initial(&self, looks: &Looks, look: usize) -> Initial {
        if looks.decisions.is_empty() {
            self.initial.clone()
        } else {
            self.initial.forced(&looks.decisions, look)
        }
    }

    // --- names --------------------------------------------------------------------------------

    fn t_hold(&self, t: &Target, what: &str) -> Holder {
        self.names.progress(&t.path, &format!("{}{what}", t.pre))
    }

    fn t_fn(&self, t: &Target, what: &str) -> ResourceId {
        self.names
            .id(&format!("{}.{}{what}", names::fn_path(&t.path), t.pre))
    }

    /// Where a target's numbers wait for its macro functions: storage `<ns>:sinks`, at
    /// `"<key>"`.
    fn t_args(&self, t: &Target) -> Option<(String, String)> {
        if t.looks.numbers.is_empty() {
            return None;
        }
        let key = format!("{}.{}", names::fn_path(&t.path), t.pre);
        let key = key.trim_end_matches('.');
        Some((
            self.names.id("sinks").to_string(),
            crate::version::json_string(key),
        ))
    }

    /// The command calling a target's function `what`, with its numbers when it has some.
    fn t_call(&self, t: &Target, what: &str) -> String {
        let f = self.t_fn(t, what).to_string();
        match self.t_args(t) {
            Some((st, path)) => cmd::call_with_storage(&f, &st, &path),
            None => cmd::call(&f),
        }
    }

    /// The clamped count number `k` of a target (its value within a stack's range).
    fn t_count(&self, t: &Target, k: usize) -> Holder {
        self.t_hold(t, &format!("rc{k}"))
    }

    // --- finding the targets (before anything that assigns is compiled) ---------------------

    /// Finds every re-applied target (entities, containers, signs) whose value follows the
    /// state and registers its update as a watcher of what it reads.
    pub fn sinks_watch(&mut self) {
        let nodes: Vec<&'a Instance> = self.tree.nodes.values().copied().collect();
        for n in nodes {
            match &n.kind {
                Kind::Vanilla {
                    registry: Registry::Entity,
                    ..
                } => self.entity_targets(n),
                Kind::Vanilla {
                    registry: Registry::Block,
                    id,
                } if crate::world::BlockState::parse(id).is_ok_and(|s| {
                    crate::version::chunk::block_entity_slots(s.id()).is_some_and(|n| n > 0)
                }) =>
                {
                    self.container_target(n)
                }
                Kind::Native(k) if k == "building" => self.sign_target(n),
                _ => {}
            }
        }
        for i in 0..self.sink_targets.len() {
            let t = self.sink_targets[i].clone();
            let update = self.t_fn(&t, "rupdate");
            let reads: Vec<ValFn> = t
                .looks
                .conds
                .iter()
                .flatten()
                .chain(&t.looks.numbers)
                .cloned()
                .collect();
            let reads: Vec<&ValFn> = reads.iter().collect();
            self.watch(&update, &reads, t.span);
            if !t.anchors.is_empty() || matches!(t.kind, Written::Sign(_)) {
                let pending = self.t_hold(&t, "rpending");
                let apply = self.t_fn(&t, "rapply");
                let line = super::retry::retry_line(&pending, &apply);
                self.add_retry_lines(super::retry::Part::Sink, [line]);
            }
        }
    }

    /// The targets of an entity element: its re-applied fields, grouped by what they read.
    fn entity_targets(&mut self, n: &'a Instance) {
        // Each field and its decisions.
        let mut fields: Vec<(String, Decisions)> = Vec::new();
        // The re-applied fields the field table declares, in its order (docs/SCRIPT.md, "Fields").
        for f in crate::check::fields::reapplied(crate::check::fields::Owner::Entity) {
            let d = match f.write {
                crate::check::fields::Write::Slot(_) => slot_decisions(n, f.name, self.initial),
                _ => n
                    .attr(f.name)
                    .filter(|a| a.role == Role::Param)
                    .and_then(|a| {
                        let mut d = Decisions::default();
                        d.value(&a.value, self.initial).is_ok().then_some(d)
                    }),
            };
            if let Some(d) = d
                && !d.is_empty()
            {
                fields.push((f.name.to_string(), d));
            }
        }
        // Fields with the same inputs, together (in field order).
        let mut groups: Vec<(Vec<String>, Decisions)> = Vec::new();
        for (f, d) in fields {
            match groups.iter_mut().find(|(_, g)| *g == d) {
                Some((fs, _)) => fs.push(f),
                None => groups.push((vec![f], d)),
            }
        }
        // Where its entities are: its own cell, or its spawner's (none for one a script
        // spawns: those are written only where loaded).
        // A rider is where its vehicle is.
        let mount = self.mount_of(&n.path);
        let anchor = if self.is_template(&mount) {
            self.tree
                .parent_where(&mount, |m| m.kind == Kind::Native("spawner".into()))
                .and_then(|sp| self.tree.own_box(&sp))
                .map(|(min, _)| min)
        } else {
            self.tree.own_box(&mount).map(|(min, _)| min)
        };
        let within = self.switches.within(&n.path);
        for (fs, d) in groups {
            let what = format!("`<{}>`", n.tag);
            let Some(looks) = self.looks(d, n.span, &what) else {
                continue;
            };
            // Each look: the entity as it shows it, and its state.
            let mut ents: Vec<(Entity, Initial)> = Vec::new();
            for look in 0..looks.count {
                let init = self.look_initial(&looks, look);
                let mut diags = Vec::new();
                if let Some(e) = crate::realize::make_entity(
                    &init,
                    n,
                    BlockPos::new(0, 0, 0),
                    crate::world::Turn::NONE,
                    0,
                    &self.names.ns,
                    &mut diags,
                ) {
                    ents.push((e, init));
                }
            }
            if ents.len() != looks.count {
                continue;
            }
            let mut per_field: Vec<(String, Vec<Vec<String>>)> = Vec::new();
            let mut counts = Vec::new();
            for f in &fs {
                // Effects: only those whose settings differ between looks are touched (the
                // rest, and effects scripts gave, stay).
                let mut ids: Vec<String> = Vec::new();
                if f == "effects" {
                    for (e, _) in &ents {
                        for fx in &e.mob.effects {
                            if !ids.contains(&fx.id) {
                                ids.push(fx.id.clone());
                            }
                        }
                    }
                    ids.retain(|id| {
                        let of = |e: &Entity| e.mob.effects.iter().find(|x| x.id == *id).cloned();
                        ents.iter().any(|(e, _)| of(e) != of(&ents[0].0))
                    });
                }
                let mut lines = Vec::new();
                for (e, init) in &ents {
                    let count = slot_item(init, n, f)
                        .and_then(|c| count_number(&looks.decisions, c))
                        .inspect(|k| {
                            if !counts.contains(k) {
                                counts.push(*k);
                            }
                        });
                    lines.push(self.field_commands(f, e, init, n, count, &ids));
                }
                let differs = lines.iter().any(|l| *l != lines[0]);
                let macros = lines.iter().flatten().any(|l| cmd::uses_macro(l));
                if differs || macros {
                    per_field.push((f.clone(), lines));
                }
            }
            if per_field.is_empty() {
                continue;
            }
            let cmds: Vec<Vec<String>> = (0..looks.count)
                .map(|k| {
                    per_field
                        .iter()
                        .flat_map(|(_, l)| l[k].iter().cloned())
                        .collect()
                })
                .collect();
            let kept: Vec<String> = per_field.iter().map(|(f, _)| f.clone()).collect();
            let t = Target {
                path: n.path.clone(),
                pre: format!("{}.", kept[0]),
                span: n.span,
                looks,
                kind: Written::Entity { cmds },
                anchors: anchor.into_iter().collect(),
                within: within.clone(),
                counts,
            };
            let group = EntityGroup {
                fields: kept,
                run: self.t_call(&t, "rone"),
                initial: t.looks.initial,
                shown: self.t_hold(&t, "rshown"),
                numbers: !t.looks.numbers.is_empty(),
                generation: self.t_hold(&t, "rgen"),
                look_obj: self
                    .names
                    .frame_obj(&format!("look.{}", t.pre.trim_end_matches('.'))),
            };
            self.reapplied
                .entry(n.path.clone())
                .or_default()
                .push(group);
            self.sink_targets.push(t);
        }
    }

    /// The commands writing field `f` of entity element `n` as look `e` shows it (`init`: that
    /// look's state); `count`: the number its equipment item's count shows; `effects`: the
    /// effects that differ between looks (each cleared, then given if this look has it).
    fn field_commands(
        &self,
        f: &str,
        e: &Entity,
        init: &Initial,
        n: &Instance,
        count: Option<usize>,
        effects: &[String],
    ) -> Vec<String> {
        let attr = |a: &str| n.attr(a).map(|x| init.value(&x.value));
        let real = |v: Option<Value>| match v {
            Some(Value::Real(x)) => Some(x.0),
            Some(Value::Int(i)) => Some(i.saturating_mul(100)),
            _ => None,
        };
        let mut out = Vec::new();
        let mut merge = |c: crate::nbt::Compound| out.push(cmd::merge_self(c));
        match f {
            // A text display's own fields (and its size: a transformation, not an attribute).
            "text" | "billboard" | "background" | "see_through" | "shown" | "scale"
                if e.text.is_some() =>
            {
                if let Some(t) = &e.text {
                    merge(crate::version::chunk::text_display_data(t, &[f]));
                }
            }
            // Only a text display has them (the checker says so).
            "text" | "billboard" | "background" | "see_through" | "shown" => {}
            "name" => match &e.custom_name {
                Some(name) => merge(crate::version::chunk::name_data(name)),
                None => out.push(cmd::remove_name_self()),
            },
            "silent" | "sitting" | "baby" | "variant" => {
                let keys = ReapplyKeys {
                    silent: f == "silent",
                    sitting: f == "sitting",
                    baby: f == "baby",
                    variant: f == "variant",
                };
                let d = crate::version::chunk::reapply_data(e, keys);
                if !d.is_empty() {
                    merge(d);
                }
            }
            "ai" => merge(
                crate::nbt::Compound::new()
                    .with("NoAI", matches!(attr("ai"), Some(Value::Bool(false)))),
            ),
            "invulnerable" => merge(crate::nbt::Compound::new().with(
                "Invulnerable",
                matches!(attr("invulnerable"), Some(Value::Bool(true))),
            )),
            // The maximum changes, the share of health left stays (user, 2026-12-01).
            "max_health" => {
                let set = match e.mob.max_health {
                    Some(h) => cmd::attribute_base_set_self(cmd::MAX_HEALTH, f64::from(h)),
                    None => cmd::attribute_base_reset_self(cmd::MAX_HEALTH),
                };
                let t = ["mh_hp", "mh_was", "mh_now", "mh_left"].map(|x| self.names.sys(x));
                let bar = self.ents.bossbars.get(&n.path).map(|(id, _)| id.as_str());
                out.extend(cmd::max_health_keeping_share(
                    &set,
                    &t[0].obj,
                    [&t[0].name, &t[1].name, &t[2].name, &t[3].name],
                    bar,
                ));
            }
            "scale" => out.push(match e.mob.scale {
                Some(s) => cmd::attribute_base_set_self(cmd::SCALE, s),
                None => cmd::attribute_base_reset_self(cmd::SCALE),
            }),
            "knockback_resistance" => out.push(match e.mob.knockback_resistance {
                Some(k) => cmd::attribute_base_set_self(cmd::KNOCKBACK_RESISTANCE, k),
                None => cmd::attribute_base_reset_self(cmd::KNOCKBACK_RESISTANCE),
            }),
            "speed" => {
                let id = self.names.id("speed").to_string();
                out.push(cmd::speed_remove_self(&id));
                if let Some(x) = real(attr("speed"))
                    && x != 100
                {
                    out.push(cmd::speed_self(&id, x));
                }
            }
            "effects" => {
                for id in effects {
                    out.push(cmd::effect_clear_self(id));
                    if let Some(fx) = e.mob.effects.iter().find(|x| x.id == *id) {
                        out.push(cmd::effect_give(
                            "@s",
                            &fx.id,
                            fx.ticks.map(i64::from),
                            fx.amplifier,
                            fx.hidden,
                        ));
                    }
                }
            }
            slot => {
                let item = e.equipment.iter().find(|(k, _)| k == slot).map(|(_, i)| i);
                if e.mob_like() {
                    merge(crate::version::chunk::no_drop_chances(&[slot]));
                }
                let c = match (item, count) {
                    (Some(_), Some(k)) => cmd::macro_arg(&format!("c{k}")),
                    (Some(i), None) => i.count.to_string(),
                    (None, _) => "1".into(),
                };
                out.push(cmd::replace_equipment_self_count(slot, item, &c));
            }
        }
        out
    }

    fn container_target(&mut self, n: &'a Instance) {
        let Some(plan) = container_plan(self.initial, n) else {
            return;
        };
        let Some((min, _)) = self.tree.own_box(&n.path) else {
            return;
        };
        let what = format!("`<{}>`", n.tag);
        let Some(looks) = self.looks(plan.decisions.clone(), n.span, &what) else {
            return;
        };
        let mut counts: Vec<usize> = plan.elems.iter().filter_map(|e| e.count).collect();
        counts.sort_unstable();
        counts.dedup();
        for e in &plan.elems {
            for (v, s) in e.variants.iter().enumerate() {
                let id = self.loot_id(&e.path, v + 1);
                self.loot_tables
                    .insert(id, crate::version::loot::single_item_table(s));
            }
        }
        self.sink_targets.push(Target {
            path: n.path.clone(),
            pre: String::new(),
            span: n.span,
            looks,
            kind: Written::Container(min, plan),
            anchors: vec![min],
            within: self.switches.within(&n.path),
            counts,
        });
    }

    /// The loot table giving variant `v` of a container's element `p`.
    fn loot_id(&self, p: &Path, v: usize) -> ResourceId {
        self.names.id(&format!("sink/{}/{v}", names::fn_path(p)))
    }

    fn sign_target(&mut self, n: &'a Instance) {
        let Some(a) = n.attr("sign") else {
            return;
        };
        if !a.value.is_runtime() {
            return;
        }
        let mut d = Decisions::default();
        if d.value(&a.value, self.initial).is_err() || d.is_empty() {
            return;
        }
        let span = a.span.unwrap_or(n.span);
        let Some(looks) = self.looks(d, span, "a building's `sign`") else {
            return;
        };
        let lines: Vec<Vec<Vec<Rich>>> = (0..looks.count)
            .map(|look| {
                let init = self.look_initial(&looks, look);
                let v = init.value(&a.value);
                let text = v.rich().unwrap_or_else(|| vec![Rich::Text(v.to_text())]);
                crate::structure::shell::sign_lines_rich(&text)
            })
            .collect();
        self.sink_targets.push(Target {
            path: n.path.clone(),
            pre: String::new(),
            span,
            looks,
            kind: Written::Sign(lines),
            anchors: Vec::new(),
            within: self.switches.within(&n.path),
            counts: Vec::new(),
        });
    }

    // --- the functions -----------------------------------------------------------------------

    /// Every target's update and apply functions and load lines; blocks in a reactive `{% if %}`
    /// are written again when its case comes back ([`Compiler::sink_block_resets`]).
    pub fn sinks(&mut self) {
        if self.sink_targets.is_empty() {
            return;
        }
        let names = self.names.clone();
        let mut load = Function::new();
        load.comment("Values re-applied when the state they read changes (docs/SCRIPT.md, \"Re-applied values at runtime\"): the look shown (set on first load only), then any change.");
        let mut objs: Vec<String> = Vec::new();
        for g in self.reapplied.values().flatten() {
            if !objs.contains(&g.look_obj) {
                objs.push(g.look_obj.clone());
            }
        }
        for o in objs {
            load.cmd(cmd::objective_add(&o));
        }
        for t in self.sink_targets.clone() {
            let want = self.t_hold(&t, "rwant");
            let shown = self.t_hold(&t, "rshown");
            let pending = self.t_hold(&t, "rpending");
            let generation = self.t_hold(&t, "rgen");
            let apply = self.t_fn(&t, "rapply");
            let loc = self.loc(t.span);
            let entity = matches!(t.kind, Written::Entity { .. });

            // The update: the look and numbers the state gives; applied when they changed.
            let mut f = Function::new();
            f.comment(&format!(
                "Re-applied ({loc}): the look the state gives; written when it changes."
            ));
            self.emit_look(&mut f, &t.looks, &want);
            let host = format!("{}.n", want.name.trim_start_matches('#'));
            let mut base = 0;
            let mut same = vec![cmd::compare(
                &want.name,
                &want.obj,
                "=",
                &shown.name,
                &shown.obj,
            )];
            for (k, ir) in t.looks.numbers.iter().enumerate() {
                let (n, s) = (
                    self.t_hold(&t, &format!("rn{k}")),
                    self.t_hold(&t, &format!("rs{k}")),
                );
                self.value_store(&host, &mut f, ir, &n, &mut base);
                same.push(cmd::compare(&n.name, &n.obj, "=", &s.name, &s.obj));
            }
            f.cmd(cmd::when(&same.join(" "), &cmd::return_value(1)));
            f.cmd(cmd::score_op(
                &shown.name,
                &shown.obj,
                "=",
                &want.name,
                &want.obj,
            ));
            for k in 0..t.looks.numbers.len() {
                let (n, s) = (
                    self.t_hold(&t, &format!("rn{k}")),
                    self.t_hold(&t, &format!("rs{k}")),
                );
                f.cmd(cmd::score_op(&s.name, &s.obj, "=", &n.name, &n.obj));
            }
            if entity {
                f.cmd(cmd::score_add(&generation.name, &generation.obj, 1));
            }
            f.cmd(cmd::return_run(&cmd::call(&apply.to_string())));
            self.emit_fn(self.t_fn(&t, "rupdate"), f);

            // What the apply functions copy into storage first: the numbers shown.
            let store = self.store_numbers(&t);

            let loaded: Vec<String> = t.anchors.iter().map(|a| cmd::if_loaded(*a)).collect();
            match &t.kind {
                Written::Entity { cmds, .. } => {
                    let look = names.frame_obj(&format!("look.{}", t.pre.trim_end_matches('.')));
                    let mut f = Function::new();
                    f.comment(&format!(
                        "Re-applied ({loc}): every loaded <{}> shows its {} as the state gives.",
                        t.path.0.last().map_or("", String::as_str),
                        t.pre.trim_end_matches('.')
                    ));
                    for l in &store {
                        f.cmd(l.clone());
                    }
                    f.cmd(format!(
                        "execute as @e[tag={}] unless score @s {look} = {} {} run {}",
                        names::entity_tag(&names.ns, &t.path),
                        generation.name,
                        generation.obj,
                        self.t_call(&t, "rone")
                    ));
                    if !loaded.is_empty() {
                        super::retry::when_loaded(
                            &mut f,
                            &names,
                            &loaded,
                            &cmd::score_set(&pending.name, &pending.obj, 0),
                            &pending,
                        );
                        f.cmd(cmd::return_value(0));
                    } else {
                        f.cmd(cmd::return_value(1));
                    }
                    self.emit_fn(apply, f);

                    let mut f = Function::new();
                    f.comment(&format!(
                        "As an entity of <{}> ({loc}): the look in #rshown.",
                        t.path.0.last().map_or("", String::as_str)
                    ));
                    for (k, lines) in cmds.iter().enumerate() {
                        let is_k = cmd::matches(&shown.name, &shown.obj, &k.to_string());
                        for l in lines {
                            let line = if t.looks.varies() {
                                cmd::when(&is_k, l)
                            } else {
                                l.clone()
                            };
                            f.cmd(cmd::macro_line(&line));
                        }
                    }
                    f.cmd(cmd::score_op(
                        "@s",
                        &look,
                        "=",
                        &generation.name,
                        &generation.obj,
                    ));
                    f.cmd(cmd::return_value(1));
                    self.emit_fn(self.t_fn(&t, "rone"), f);
                }
                Written::Container(at, plan) => {
                    let mut f = Function::new();
                    f.comment(&format!(
                        "Re-applied ({loc}): the container's elements as the state gives, once its chunk is loaded."
                    ));
                    for l in &store {
                        f.cmd(l.clone());
                    }
                    super::retry::when_loaded(
                        &mut f,
                        &names,
                        &loaded,
                        &cmd::call(&self.t_fn(&t, "rone").to_string()),
                        &pending,
                    );
                    f.cmd(cmd::return_value(0));
                    self.emit_fn(apply, f);
                    self.container_functions(&t, *at, plan);
                }
                Written::Sign(lines) => {
                    // Written after realize, which knows where the sign went; until then (and
                    // for a building without a drawn sign) nothing.
                    let mut f = Function::new();
                    f.comment("Re-applied sign: where it went is known after realize.");
                    f.cmd(cmd::score_set(&pending.name, &pending.obj, 0));
                    f.cmd(cmd::return_value(1));
                    self.emit_fn(apply, f);
                    let guard = self.block_guard(&t.within);
                    self.signs.push(SignSink {
                        path: t.path.clone(),
                        lines: lines.clone(),
                        guard,
                        store,
                        args: self.t_args(&t),
                    });
                }
            }
            load.cmd(cmd::score_init(
                &shown.name,
                &shown.obj,
                t.looks.initial as i32,
            ));
            if let Written::Container(_, plan) = &t.kind {
                for (i, e) in plan.elems.iter().enumerate() {
                    let h = self.t_hold(&t, &format!("e{i}"));
                    load.cmd(cmd::score_init(
                        &h.name,
                        &h.obj,
                        e.looks[t.looks.initial] as i32,
                    ));
                }
            }
            load.cmd(cmd::call(&self.t_fn(&t, "rupdate").to_string()));
        }
        self.load.extend(&load);
    }

    /// Commands copying target `t`'s numbers (as applied) into its storage, counts kept
    /// within a stack's range (and noted in `#<key>.rc<k>`).
    fn store_numbers(&self, t: &Target) -> Vec<String> {
        let Some((st, path)) = self.t_args(t) else {
            return Vec::new();
        };
        let mut out = Vec::new();
        for k in 0..t.looks.numbers.len() {
            let s = self.t_hold(t, &format!("rs{k}"));
            out.push(cmd::store_in_storage(
                &st,
                &format!("{path}.{}", crate::reactive::number_arg(k)),
                &cmd::score_get(&s.name, &s.obj),
            ));
            if t.counts.contains(&k) {
                let c = self.t_count(t, k);
                let lim = self.names.sys("count_limit");
                let (lo, hi) = cmd::STACK_COUNT_RANGE;
                out.push(cmd::score_op(&c.name, &c.obj, "=", &s.name, &s.obj));
                out.push(cmd::score_set(&lim.name, &lim.obj, lo));
                out.push(cmd::score_op(&c.name, &c.obj, ">", &lim.name, &lim.obj));
                out.push(cmd::score_set(&lim.name, &lim.obj, hi));
                out.push(cmd::score_op(&c.name, &c.obj, "<", &lim.name, &lim.obj));
                out.push(cmd::store_in_storage(
                    &st,
                    &format!("{path}.c{k}"),
                    &cmd::score_get(&c.name, &c.obj),
                ));
            }
        }
        out
    }

    /// A container's `rone` (each element whose look changed goes to its new one) and each
    /// element's function `<path>.e<i>` (as the server; `#sys.ev` is the variant wanted).
    fn container_functions(&mut self, t: &Target, at: BlockPos, plan: &ContainerPlan) {
        let shown = self.t_hold(t, "rshown");
        let pending = self.t_hold(t, "rpending");
        let ev = self.names.sys("ev");
        let mut f = Function::new();
        f.comment(&format!(
            "The elements of the container at {} {} {} that follow the state: each goes to the look in #rshown (docs/SCRIPT.md, \"Containers\").",
            at.x, at.y, at.z
        ));
        f.cmd(cmd::score_set(&pending.name, &pending.obj, 0));
        if let Some((b, k)) = self.block_guard_score(&t.within) {
            f.comment(
                "Its blocks aren't shown: nothing to write (they come back in the initial look).",
            );
            f.cmd(cmd::when(
                &cmd::not_matches(&b.name, &b.obj, &k.to_string()),
                &cmd::return_value(1),
            ));
        }
        // First what each element should show, and the stacks of those now gone taken out,
        // so the slots they free are used by those that appear.
        f.comment("What each element shows now (0: none); gone ones taken out first (what a player took or moved stays where it is).");
        for (i, e) in plan.elems.iter().enumerate() {
            let have = self.t_hold(t, &format!("e{i}"));
            let want = self.t_hold(t, &format!("w{i}"));
            f.cmd(cmd::score_set(&want.name, &want.obj, 0));
            for (k, v) in e.looks.iter().enumerate() {
                if *v > 0 {
                    f.cmd(cmd::when(
                        &cmd::matches(&shown.name, &shown.obj, &k.to_string()),
                        &cmd::score_set(&want.name, &want.obj, *v as i32),
                    ));
                }
            }
            if e.looks.contains(&0) {
                let gone = format!(
                    "{} {}",
                    cmd::matches(&have.name, &have.obj, "1.."),
                    cmd::matches(&want.name, &want.obj, "0")
                );
                f.cmd(cmd::when(&gone, &cmd::remove_source_items(at, &e.src)));
                f.cmd(cmd::when(
                    &cmd::matches(&want.name, &want.obj, "0"),
                    &cmd::score_set(&have.name, &have.obj, 0),
                ));
            }
        }
        f.comment("Then each one that appeared or changed.");
        for (i, e) in plan.elems.iter().enumerate() {
            let have = self.t_hold(t, &format!("e{i}"));
            let want = self.t_hold(t, &format!("w{i}"));
            f.cmd(cmd::score_op(&ev.name, &ev.obj, "=", &want.name, &want.obj));
            // With the numbers only when it writes some (a macro function).
            let call = if e.numbers {
                self.t_call(t, &format!("e{i}"))
            } else {
                cmd::call(&self.t_fn(t, &format!("e{i}")).to_string())
            };
            if e.numbers || e.count.is_some() {
                f.cmd(call);
            } else {
                f.cmd(cmd::when(
                    &cmd::not_compare(&have.name, &have.obj, "=", &ev.name, &ev.obj),
                    &call,
                ));
            }

            let mut g = Function::new();
            g.comment(&format!(
                "<{}> in the container at {} {} {}: from the variant in #e{i} (0: none) to the one in #sys.ev.",
                e.path, at.x, at.y, at.z
            ));
            let was = |r: &str| cmd::matches(&have.name, &have.obj, r);
            let now = |r: &str| cmd::matches(&ev.name, &ev.obj, r);
            g.comment("Appeared: put into the first free slots (what doesn't fit isn't put in).");
            for v in 1..=e.variants.len() {
                g.cmd(cmd::when(
                    &format!("{} {}", was("0"), now(&v.to_string())),
                    &cmd::loot_insert(at, &self.loot_id(&e.path, v).to_string()),
                ));
            }
            let counts_differ = e.variants.iter().any(|s| s.count != e.variants[0].count);
            if e.numbers {
                g.comment("Its values, numbers included, on its stacks in place.");
                for (v, s) in e.variants.iter().enumerate() {
                    g.cmd(cmd::macro_line(&cmd::when(
                        &now(&(v + 1).to_string()),
                        &cmd::set_source_components(at, &e.src, s),
                    )));
                }
            } else if e.variants.len() > 1 {
                g.comment("Changed: its values on its stacks in place.");
                for (v, s) in e.variants.iter().enumerate() {
                    let vv = (v + 1).to_string();
                    let cond = format!(
                        "{} unless score {} {} matches {vv} {}",
                        was("1.."),
                        have.name,
                        have.obj,
                        now(&vv)
                    );
                    g.cmd(cmd::when(&cond, &cmd::set_source_components(at, &e.src, s)));
                    if counts_differ && e.count.is_none() {
                        g.cmd(cmd::when(
                            &cond,
                            &cmd::set_source_count(at, &e.src, s.count),
                        ));
                    }
                }
            }
            if let Some(k) = e.count {
                let c = self.t_count(t, k);
                g.cmd(format!(
                    "execute {} {} run {}",
                    now("1.."),
                    cmd::store_source_count(at, &e.src),
                    cmd::score_get(&c.name, &c.obj)
                ));
            }
            g.cmd(cmd::score_op(&have.name, &have.obj, "=", &ev.name, &ev.obj));
            g.cmd(cmd::return_value(1));
            self.emit_fn(self.t_fn(t, &format!("e{i}")), g);
        }
        f.cmd(cmd::return_value(1));
        self.emit_fn(self.t_fn(t, "rone"), f);
    }

    /// The score and case under which a block target is written: the outermost reactive
    /// `{% if %}` around it shows its case (its blocks are there).
    fn block_guard_score(&self, within: &[(usize, usize)]) -> Option<(Holder, usize)> {
        match within.first() {
            Some(&(s, k)) if self.switches.has_blocks(s) => Some((self.case_score(s), k)),
            _ => None,
        }
    }

    /// The score of the case of switch `s` whose blocks show. `#blocks` itself, unless other
    /// things in the switch change on their own: it then numbers every combination
    /// (docs/SCRIPT.md, "Nested"), and the switch's own case is its `#want`.
    pub(super) fn case_score(&self, s: usize) -> Holder {
        let what = if self.switches.dims.contains_key(&s) {
            "want"
        } else {
            "blocks"
        };
        self.names.progress(&self.switches.list[s].inst.path, what)
    }

    /// [`Compiler::block_guard_score`] as `execute` conditions (ending in a space), or empty.
    fn block_guard(&self, within: &[(usize, usize)]) -> String {
        match self.block_guard_score(within) {
            Some((b, k)) => format!("{} ", cmd::matches(&b.name, &b.obj, &k.to_string())),
            None => String::new(),
        }
    }

    /// What switch `s`'s blocks function runs after placing a case: the block targets in that
    /// case show the initial look again (the case's blocks were drawn so, numbers with their
    /// initial values), then the look the state gives.
    pub(super) fn sink_block_resets(&self, s: usize) -> Vec<String> {
        let mut out = Vec::new();
        for t in &self.sink_targets {
            if matches!(t.kind, Written::Entity { .. }) {
                continue;
            }
            let Some(&(outer, k)) = t.within.first() else {
                continue;
            };
            if outer != s {
                continue;
            }
            let b = self.case_score(s);
            let shown = self.t_hold(t, "rshown");
            let is_k = cmd::matches(&b.name, &b.obj, &k.to_string());
            out.push(cmd::when(
                &is_k,
                &cmd::score_set(&shown.name, &shown.obj, t.looks.initial as i32),
            ));
            for k2 in 0..t.looks.numbers.len() {
                let h = self.t_hold(t, &format!("rs{k2}"));
                out.push(cmd::when(&is_k, &cmd::score_reset(&h.name, &h.obj)));
            }
            if let Written::Container(_, plan) = &t.kind {
                for (i, e) in plan.elems.iter().enumerate() {
                    let h = self.t_hold(t, &format!("e{i}"));
                    out.push(cmd::when(
                        &is_k,
                        &cmd::score_set(&h.name, &h.obj, e.looks[t.looks.initial] as i32),
                    ));
                }
            }
            out.push(cmd::when(
                &is_k,
                &cmd::call(&self.t_fn(t, "rupdate").to_string()),
            ));
        }
        out.extend(self.moving_resets(s));
        out
    }

    /// The command writing an element's re-applied values on its entity made just now (as
    /// it: `@s`), if it has any: each field whose look isn't the initial one (or that shows
    /// numbers). A `dormant` mob keeps its own `ai` and `invulnerable` until `wake()`.
    pub(super) fn reapply_self(&mut self, p: &Path) -> Option<String> {
        let groups = self.reapplied.get(p)?.clone();
        let dormant = self
            .tree
            .node(p)
            .and_then(|n| n.attr("dormant"))
            .is_some_and(|a| matches!(self.initial.value(&a.value), Value::Bool(true)));
        let id = self.names.id(&format!("{}.rall", names::fn_path(p)));
        if !self.out.contains_key(&id) {
            let mut f = Function::new();
            f.comment(&format!(
                "<{p}>, as one of its entities made just now: its re-applied values as the state gives."
            ));
            for g in &groups {
                if dormant && g.fields.iter().any(|x| x == "ai" || x == "invulnerable") {
                    continue;
                }
                if g.numbers {
                    f.cmd(g.run.clone());
                } else {
                    f.cmd(cmd::when(
                        &cmd::not_matches(&g.shown.name, &g.shown.obj, &g.initial.to_string()),
                        &g.run,
                    ));
                }
            }
            f.cmd(cmd::return_value(1));
            self.emit_fn(id.clone(), f);
        }
        Some(cmd::call(&id.to_string()))
    }

    /// The commands writing the re-applied values of the riders of entity element `p` on
    /// those riding the entity made just now (as it: `@s`), in the look the state gives.
    pub(super) fn reapply_riders(&self, p: &Path) -> Vec<String> {
        let mut out = Vec::new();
        for r in self.riders_of(p) {
            let Some(groups) = self.reapplied.get(&r) else {
                continue;
            };
            // `on passengers` once per level between them.
            let mut hops = String::new();
            let mut at = r.clone();
            while let Some(v) = self.vehicle_of(&at) {
                hops.push_str("on passengers ");
                if v == *p {
                    break;
                }
                at = v;
            }
            for g in groups {
                out.push(format!(
                    "execute {hops}if entity @s[tag={}] run {}",
                    names::entity_tag(&self.names.ns, &r),
                    g.run
                ));
            }
        }
        out
    }

    /// The commands re-applying every loaded entity of element `p` that doesn't show what
    /// its fields want (after a reactive `{% if %}` summoned them).
    pub(super) fn reapply_all(&self, p: &Path) -> Vec<String> {
        let Some(groups) = self.reapplied.get(p) else {
            return Vec::new();
        };
        groups
            .iter()
            .map(|g| {
                format!(
                    "execute as @e[tag={}] unless score @s {} = {} {} run {}",
                    names::entity_tag(&self.names.ns, p),
                    g.look_obj,
                    g.generation.name,
                    g.generation.obj,
                    g.run
                )
            })
            .collect()
    }

    /// The commands writing field `field` of element `p`'s entity as the state gives (as it),
    /// when that field is re-applied: its group's writer.
    pub(super) fn reapply_field(&self, p: &Path, field: &str) -> Option<String> {
        self.reapplied
            .get(p)?
            .iter()
            .find(|g| g.fields.iter().any(|f| f == field))
            .map(|g| g.run.clone())
    }

    // --- decided at runtime ------------------------------------------------------------------

    /// The looks of what an entity drops (its `<drop>`s and the reactive `{% if %}`s around
    /// and in them): one per combination.
    pub(super) fn drop_looks(&mut self, n: &Instance) -> Option<Looks> {
        let mut d = Decisions::default();
        d.collect(n, self.initial, &drop_part, &item_param).ok()?;
        if !d.numbers.is_empty() {
            // An error already (a drop chooses; it shows no runtime number).
            return None;
        }
        self.looks(d, n.span, &format!("the drops of `<{}>`", n.tag))
    }

    /// The looks of a pickup's items.
    pub(super) fn pickup_looks(&mut self, n: &Instance) -> Option<Looks> {
        let mut d = Decisions::default();
        d.collect(n, self.initial, &|_| true, &item_param).ok()?;
        if !d.numbers.is_empty() {
            return None;
        }
        self.looks(d, n.span, "a `<pickup>`'s items")
    }

    /// A spawner's slots: per slot, the entity it makes in each look (none where that look has
    /// fewer), with the looks.
    pub(super) fn spawner_slots(
        &mut self,
        n: &'a Instance,
    ) -> Option<(Looks, Vec<Vec<Option<&'a Instance>>>)> {
        let mut d = Decisions::default();
        d.collect(n, self.initial, &|c| !is_entity(c), &|_, _| false)
            .ok()?;
        let looks = self.looks(d, n.span, "a `<spawner>`'s slots")?;
        let per_look: Vec<Vec<&'a Instance>> = (0..looks.count)
            .map(|look| {
                let init = self.look_initial(&looks, look);
                let mut out = Vec::new();
                slot_entities(&init, n, &mut out);
                out
            })
            .collect();
        let slots = per_look.iter().map(Vec::len).max().unwrap_or(0);
        let table = (0..slots)
            .map(|j| per_look.iter().map(|l| l.get(j).copied()).collect())
            .collect();
        Some((looks, table))
    }

    /// `initial` with the choices of look `look` taken as given (for decided values).
    pub(super) fn initial_of(&self, looks: &Looks, look: usize) -> Initial {
        self.look_initial(looks, look)
    }
}

/// After realize: each re-applied sign's `rapply` (once its chunk is loaded) and `rone`
/// (writing the look in `#rshown`), where realize drew it. A building without a drawn sign
/// keeps the stand-in (nothing).
pub fn sign_functions(
    names: &names::Names,
    signs: &[SignSink],
    at: &BTreeMap<Path, BlockPos>,
) -> Vec<(crate::datapack::ResourceId, Function)> {
    let mut out = Vec::new();
    for s in signs {
        let Some(&pos) = at.get(&s.path) else {
            continue;
        };
        let tp = names::fn_path(&s.path);
        let shown = names.progress(&s.path, "rshown");
        let pending = names.progress(&s.path, "rpending");
        let one = names.id(&format!("{tp}.rone"));
        let call = match &s.args {
            Some((st, path)) => cmd::call_with_storage(&one.to_string(), st, path),
            None => cmd::call(&one.to_string()),
        };
        let mut f = Function::new();
        f.comment("Re-applied sign: the look in #rshown, once its chunk is loaded.");
        for l in &s.store {
            f.cmd(l.clone());
        }
        super::retry::when_loaded(&mut f, names, &[cmd::if_loaded(pos)], &call, &pending);
        f.cmd(cmd::return_value(0));
        out.push((names.id(&format!("{tp}.rapply")), f));

        let mut f = Function::new();
        f.comment(&format!(
            "The sign at {} {} {} in the look in #rshown.",
            pos.x, pos.y, pos.z
        ));
        f.cmd(cmd::score_set(&pending.name, &pending.obj, 0));
        for (k, lines) in s.lines.iter().enumerate() {
            let cond = format!(
                "{}{}",
                s.guard,
                cmd::matches(&shown.name, &shown.obj, &k.to_string())
            );
            f.cmd(cmd::macro_line(&cmd::when(
                &cond,
                &cmd::set_sign(pos, lines),
            )));
        }
        f.cmd(cmd::return_value(1));
        out.push((one, f));
    }
    out
}
