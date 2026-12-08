//! The seam for the reactive stage (LANGUAGE.md §9), which isn't built yet.
//!
//! Expansion keeps every value that reads runtime state as a residual, and every `{% if %}`
//! with a runtime condition as a `Switch` with all its branches. The reactive stage will build
//! the world once per combination of the state those read and diff the variants. Until then,
//! the build, layout and realize stages see **one** variant: the initial state, which this
//! module supplies.
//!
//! - [`Initial::lookup`] gives the initial value of one runtime read: a component's `state`
//!   (its initial value, per instance), read inside it or from outside as a `pub state`
//!   (`#biscuit.started`, `#q.two.completed`); a field of a native element (an entity's
//!   `alive` and `health`, who is inside a place) starts as the field table says
//!   (`crate::check::fields`, [`Start`]). Everything else (`party.has(...)`, a `let` member)
//!   has no initial value; a condition reading it counts as false.
//! - [`Initial::children`] is an instance's children as the initial world has them: a
//!   `Switch` is replaced by the children of the case that holds initially.
//!
//! The reactive stage replaces `Initial` with one lookup per state combination; nothing else
//! in the later stages should need to change.

use std::collections::BTreeMap;

use std::rc::Rc;

use crate::check::fields::{FIELDS, Observe, Owner, Start};
use crate::expand::value::{Read, Residual, Target, Value};
use crate::expand::{Instance, Kind, Path};

/// The kind of native element `n` is, for the field table: a vanilla entity or block, a
/// `<building>`.
fn owner_of(n: &Instance) -> Option<Owner> {
    match &n.kind {
        Kind::Vanilla { registry, .. } => match registry {
            crate::syntax::ast::Registry::Entity => Some(Owner::Entity),
            crate::syntax::ast::Registry::Block => Some(Owner::Block),
            crate::syntax::ast::Registry::Item => None,
        },
        Kind::Native(k) if k == "building" => Some(Owner::Building),
        _ => None,
    }
}

/// The elements values and scripts name: `#id`s and `ref`s, over the expanded tree and the
/// elements its scripts give or spawn ([`Instance::script_items`], under `<instance>/give` and
/// `<instance>/spawn`). One index for the whole compiler: [`Initial`] resolves state reads
/// with it, and `crate::script::tree::Tree` resolves names in scripts.
#[derive(Clone, Debug, Default)]
pub struct Index {
    /// `#id` -> the first element with it (the world's before the scripts').
    ids: BTreeMap<String, Path>,
    /// `(owner instance, ref name)` -> the nodes with that ref, in tree order (one, unless
    /// inside a reactive `{% if %}` with the same ref in several branches).
    refs: BTreeMap<(Path, String), Vec<Path>>,
    /// Each node's owner (the instance whose markup wrote it).
    owners: BTreeMap<Path, Path>,
}

impl Index {
    /// The nodes of `root` in the order they are indexed: the tree (depth first), then the
    /// elements its nodes' scripts give or spawn (each depth first, in the order of the nodes
    /// they belong to), then theirs, and so on.
    pub fn nodes(root: &Instance) -> Vec<&Instance> {
        let mut out = root.walk();
        // (A road's design isn't among the children of what has the road.)
        let roads: Vec<&Instance> = out.iter().filter_map(|n| n.road.as_deref()).collect();
        for r in roads {
            out.extend(r.walk());
        }
        let mut next = 0;
        while next < out.len() {
            let end = out.len();
            let items: Vec<&Instance> = out[next..end]
                .iter()
                .flat_map(|n| n.script_items.iter().map(|(_, i)| i))
                .collect();
            for i in items {
                out.extend(i.walk());
            }
            next = end;
        }
        out
    }

    /// Adds `n` unless a node with its path is there; whether it was added.
    fn add(&mut self, n: &Instance) -> bool {
        if self.owners.contains_key(&n.path) {
            return false;
        }
        if let Some(id) = &n.id {
            self.ids.entry(id.clone()).or_insert(n.path.clone());
        }
        if let Some(r) = &n.ref_name {
            self.refs
                .entry((n.owner.clone(), r.clone()))
                .or_default()
                .push(n.path.clone());
        }
        self.owners.insert(n.path.clone(), n.owner.clone());
        true
    }

    /// Takes `n` out again ([`Initial::remove`]).
    fn remove(&mut self, n: &Instance) {
        self.owners.remove(&n.path);
        if let Some(id) = &n.id
            && self.ids.get(id) == Some(&n.path)
        {
            self.ids.remove(id);
        }
        if let Some(r) = &n.ref_name
            && let Some(ps) = self.refs.get_mut(&(n.owner.clone(), r.clone()))
        {
            ps.retain(|p| *p != n.path);
        }
    }

    /// The element with `#id`.
    pub fn id(&self, id: &str) -> Option<Path> {
        self.ids.get(id).cloned()
    }

    /// The node a value names (`#id`, a `ref`, `#id.ref`).
    pub fn target(&self, t: &Target) -> Option<Path> {
        match t {
            Target::Id(id) => self.id(id),
            Target::Ref { owner, name } => {
                let owner = Path(owner.split('/').map(String::from).collect());
                self.ref_node(&owner, name)
            }
            Target::Inner { of, name } => {
                let of = self.target(of)?;
                self.inner(&of, self.owners.get(&of)?, name)
            }
            Target::Placed(p) => {
                let p = Path(p.split('/').map(String::from).collect());
                self.owners.contains_key(&p).then_some(p)
            }
        }
    }

    /// The `ref` `name` written in the markup of the instance at `owner`.
    pub fn ref_node(&self, owner: &Path, name: &str) -> Option<Path> {
        self.refs
            .get(&(owner.clone(), name.to_string()))?
            .first()
            .cloned()
    }

    /// The element with `ref="name"` that `owner` (the author of `of`) wrote inside `of`'s
    /// markup (`#biscuit.find`): below `of`.
    pub fn inner(&self, of: &Path, owner: &Path, name: &str) -> Option<Path> {
        self.refs
            .get(&(owner.clone(), name.to_string()))?
            .iter()
            .find(|p| p.0.starts_with(&of.0) && p.0.len() > of.0.len())
            .cloned()
    }
}

/// The initial state of a whole expanded tree, the elements its scripts give or spawn
/// included. Built once per compile (by expansion, [`crate::expand::Expansion::initial`]).
#[derive(Clone, Debug, Default)]
pub struct Initial {
    /// `(owner path, state name)` -> initial value.
    states: BTreeMap<(String, String), Value>,
    /// The elements values name.
    pub index: Index,
    /// The elements with fields of their own (docs/SCRIPT.md, "Fields"): what each is, and the
    /// constant values written for its readable fields that start as written (an entity's
    /// `health`, from its `max_health`); a block's `powered` or `open` also when it follows a value.
    fielded: BTreeMap<Path, Owner>,
    written: BTreeMap<(Path, &'static str), Value>,
    /// Values taken as given (one combination of [`Decisions`]): a runtime value or `{% if %}`
    /// condition equal to one of these is that `bool`, whatever the state says; a runtime
    /// number shown is its macro placeholder ([`Decisions::numbers`]).
    forced: Vec<(Residual, Value)>,
    /// Each enum type's variants, in order (set by the compiler, [`Initial::set_enums`]): an
    /// enum shown in a re-applied value has one look per variant. Empty, an enum shown
    /// counts as decided (the sink check passes it; nothing is re-applied).
    enums: BTreeMap<String, Vec<String>>,
}

/// How many blocks' states may follow one another in a value's initial reading.
const MAX_READS: usize = 16;

impl Initial {
    /// The variants of each enum type (`(name, variants)`), for enums shown in re-applied
    /// values ([`Decisions::value`]).
    pub fn set_enums<'e>(&mut self, enums: impl IntoIterator<Item = (&'e str, &'e [String])>) {
        self.enums = enums
            .into_iter()
            .map(|(n, v)| (n.to_string(), v.to_vec()))
            .collect();
    }

    pub fn new(root: &Instance) -> Initial {
        let mut init = Initial::default();
        init.add(root);
        init
    }

    /// Adds a late element: what it, and what its scripts give or spawn, start as
    /// (`crate::late`).
    pub fn add(&mut self, root: &Instance) {
        for n in Index::nodes(root) {
            if !self.index.add(n) {
                continue;
            }
            for s in &n.states {
                self.states
                    .insert((n.path.to_string(), s.name.clone()), s.init.clone());
            }
            if let Some(owner) = owner_of(n) {
                self.fielded.insert(n.path.clone(), owner);
                for f in FIELDS.iter().filter(|f| f.owner == owner) {
                    let attr = match f.start {
                        Start::Written => f.name,
                        Start::Attr(a) => a,
                        _ => continue,
                    };
                    if f.observe != Observe::Unreadable
                        && let Some(a) = n.attrs.iter().find(|a| a.name == attr)
                        && (!a.value.is_runtime()
                            || f.native.is_some_and(crate::check::fields::is_block_field))
                    {
                        self.written
                            .insert((n.path.clone(), f.name), a.value.clone());
                    }
                }
            }
        }
    }

    /// Takes a late element out again (it was left out).
    pub fn remove(&mut self, root: &Instance) {
        for n in Index::nodes(root) {
            self.index.remove(n);
            for s in &n.states {
                self.states.remove(&(n.path.to_string(), s.name.clone()));
            }
            self.fielded.remove(&n.path);
            for f in FIELDS {
                self.written.remove(&(n.path.clone(), f.name));
            }
        }
    }

    /// The initial value of one runtime read, if it has one.
    pub fn lookup(&self, r: &Read) -> Option<Value> {
        self.lookup_in(r, MAX_READS)
    }

    /// [`Self::lookup`], following at most `depth` blocks whose state follows another's
    /// (`<iron_trapdoor open={valve.powered}/>`; two may follow each other).
    fn lookup_in(&self, r: &Read, depth: usize) -> Option<Value> {
        match r {
            Read::State { owner, name } => {
                let v = self.states.get(&(owner.clone(), name.clone()))?;
                // A state initialised from other state: one level of indirection is enough
                // for the examples; deeper chains stay unknown.
                match v {
                    Value::Runtime(res) => res.eval(&|r2| match r2 {
                        Read::State { owner, name } => self
                            .states
                            .get(&(owner.clone(), name.clone()))
                            .filter(|v| !v.is_runtime())
                            .cloned(),
                        _ => None,
                    }),
                    v => Some(v.clone()),
                }
            }
            // Another component's `pub state` (`#biscuit.started`): its initial value.
            Read::Field { of, field } => {
                let field_name = field.as_str();
                let mut p = self.index.target(of)?;
                // A component that is one block has the block's state (`wheel.open`), unless it has
                // a state of that name.
                if crate::check::fields::is_block_field(&format!("Prop.{field_name}"))
                    && !self.states.contains_key(&(p.to_string(), field.clone()))
                {
                    let mut blocks = self
                        .fielded
                        .range(p.clone()..)
                        .take_while(|(q, _)| q.0.starts_with(&p.0))
                        .filter(|(_, o)| **o == Owner::Block);
                    if let (Some((q, _)), None) = (blocks.next(), blocks.next()) {
                        p = q.clone();
                    }
                }
                // A field of a native element: what the field table says it starts as (an
                // entity is alive, with the health it is written with).
                if let Some(owner) = self.fielded.get(&p) {
                    let f = crate::check::fields::field(*owner, field_name);
                    // A block's state not written is false; one that follows a value starts as it.
                    if f.and_then(|f| f.native)
                        .is_some_and(crate::check::fields::is_block_field)
                    {
                        return match self.written.get(&(p, field_name)) {
                            None => Some(Value::Bool(false)),
                            Some(Value::Runtime(res)) if depth > 0 => {
                                res.eval(&|r| self.lookup_in(r, depth - 1))
                            }
                            // Blocks that follow each other start shut.
                            Some(Value::Runtime(_)) => Some(Value::Bool(false)),
                            Some(v) => Some(v.clone()),
                        };
                    }
                    return match f.map(|f| f.start) {
                        Some(Start::Written | Start::Attr(_)) => {
                            self.written.get(&(p, field_name)).cloned()
                        }
                        Some(Start::Bool(b)) => Some(Value::Bool(b)),
                        Some(Start::Int(i)) => Some(Value::Int(i)),
                        Some(Start::Unknown) | None => None,
                    };
                }
                self.lookup(&Read::State {
                    owner: p.to_string(),
                    name: field.clone(),
                })
            }
            // Who is inside a place when the world starts (`party.inside(x).size()`): the field
            // table's start (nobody).
            Read::Call(c) if c.starts_with("party.inside(") && c.ends_with(").size()") => {
                match crate::check::fields::field(Owner::Place, "inside").map(|f| f.start) {
                    Some(Start::Int(i)) => Some(Value::Int(i)),
                    _ => None,
                }
            }
            Read::Builtin(_) | Read::Call(_) => None,
        }
    }

    /// A value with its runtime reads replaced by their initial values (unchanged when it
    /// reads something without one).
    pub fn value(&self, v: &Value) -> Value {
        let forced;
        let v = match v {
            Value::Runtime(r) if !self.forced.is_empty() => {
                forced = force(r, &self.forced);
                &forced
            }
            v => v,
        };
        crate::expand::interp::resolve_initial(v, &|r| self.lookup(r))
    }

    /// This initial state with the conditions of combination `combo` of `decisions` taken as
    /// given: what a value or `{% if %}` shows in that combination.
    pub fn forced(&self, decisions: &Decisions, combo: usize) -> Initial {
        let mut init = self.clone();
        init.forced = decisions.forced(combo);
        init
    }

    /// Whether a condition holds initially (unknown counts as false).
    pub fn holds(&self, cond: &Value) -> bool {
        matches!(self.value(cond), Value::Bool(true))
    }

    /// The children of `inst` in the initial world: each `Switch` becomes the children of its
    /// first case that holds (or nothing), recursively, so callers never see a `Switch`.
    pub fn children<'t>(&self, inst: &'t Instance) -> Vec<&'t Instance> {
        let mut out = Vec::new();
        for c in &inst.children {
            self.push_child(c, &mut out);
        }
        out
    }

    /// The case of a `Switch` that holds initially: the first whose condition holds, or the
    /// `else` (none when no case holds and there is no `else`).
    pub fn case<'t>(&self, switch: &'t Instance) -> Option<&'t Instance> {
        switch.children.iter().find(|case| match &case.kind {
            Kind::Case { cond: None } => true,
            Kind::Case { cond: Some(v) } => self.holds(v),
            _ => false,
        })
    }

    fn push_child<'t>(&self, c: &'t Instance, out: &mut Vec<&'t Instance>) {
        if c.kind != Kind::Switch {
            out.push(c);
            return;
        }
        if let Some(case) = self.case(c) {
            for g in &case.children {
                self.push_child(g, out);
            }
        }
    }
}

/// `r` with every sub-expression equal to a forced value replaced by it.
fn force(r: &Residual, forced: &[(Residual, Value)]) -> Value {
    fn go(r: &Residual, forced: &[(Residual, Value)]) -> Residual {
        if let Some((_, v)) = forced.iter().find(|(c, _)| c == r) {
            return Residual::Const(v.clone());
        }
        let bx = |x: &Residual| Box::new(go(x, forced));
        match r {
            Residual::Const(Value::Runtime(x)) => match force(x, forced) {
                Value::Runtime(y) => (*y).clone(),
                v => Residual::Const(v),
            },
            Residual::Const(_) | Residual::State { .. } | Residual::Builtin(_) => r.clone(),
            Residual::Via { property, value } => Residual::Via {
                property: property.clone(),
                value: bx(value),
            },
            Residual::Member(a, f) => Residual::Member(bx(a), f.clone()),
            Residual::Unary(op, a) => Residual::Unary(*op, bx(a)),
            Residual::Binary(op, a, b) => Residual::Binary(*op, bx(a), bx(b)),
            Residual::If(c, a, b) => Residual::If(bx(c), bx(a), bx(b)),
            Residual::Range(a, b, i) => Residual::Range(bx(a), bx(b), *i),
            Residual::Styled(st, a) => Residual::Styled(st.clone(), bx(a)),
            Residual::Hovered(a, b) => Residual::Hovered(bx(a), bx(b)),
            Residual::Clicked(k, a, b) => Residual::Clicked(k.clone(), bx(a), bx(b)),
            Residual::Call {
                func,
                recv,
                args,
                owner,
                params,
            } => Residual::Call {
                func: func.clone(),
                recv: recv.as_ref().map(|x| bx(x)),
                args: args.iter().map(|x| go(x, forced)).collect(),
                owner: owner.clone(),
                params: params.clone(),
            },
        }
    }
    match go(r, forced) {
        Residual::Const(v) => v,
        out => Value::Runtime(Rc::new(out)),
    }
}

// ===================== decisions =====================

/// Whether `r` is a `bool` by its form (a comparison, `&&`, `||`, `!`), whatever its reads'
/// initial values.
fn is_condition(r: &Residual) -> bool {
    use crate::syntax::ast::{BinOp, UnOp};
    match r {
        Residual::Const(Value::Runtime(x)) => is_condition(x),
        Residual::Via { value, .. } => is_condition(value),
        Residual::Unary(UnOp::Not, _) => true,
        Residual::Binary(op, ..) => matches!(
            op,
            BinOp::Eq
                | BinOp::Ne
                | BinOp::Lt
                | BinOp::Le
                | BinOp::Gt
                | BinOp::Ge
                | BinOp::And
                | BinOp::Or
        ),
        _ => false,
    }
}

/// One choice a value written into the world makes at runtime (docs/SCRIPT.md, "Where
/// reactive `{% if %}` works"): a reactive `{% if %}` (the first of its conditions that holds;
/// the last outcome is "none"), or one runtime `bool` (an `if` choice in a text, a `bool`
/// attribute), or an enum shown as it is (one outcome per variant). Outcome `k < conds.len()`
/// means `conds[k]` holds and none before it does.
#[derive(Clone, PartialEq, Debug)]
pub struct Decision {
    /// The conditions in order (runtime `bool` values).
    pub conds: Vec<Value>,
    /// An enum value shown as it is (`name="Guard ({mood})"`; user, 2026-12-02): the read,
    /// and what it is in each outcome: `conds[k]` is `read == variants[k]`, and the last
    /// outcome (none holds) is the last variant.
    pub shown: Option<(Residual, Vec<Value>)>,
}

impl Decision {
    /// A choice between runtime conditions.
    pub fn of(conds: Vec<Value>) -> Decision {
        Decision { conds, shown: None }
    }

    /// An enum value `read` shown as it is, of the type with `variants`: one outcome per
    /// variant, through the re-apply logic's own conditions (`read == T.v`), apart from
    /// build looks and switches.
    fn enum_shown(read: &Residual, ty: &str, variants: &[String]) -> Decision {
        let vals: Vec<Value> = variants
            .iter()
            .map(|v| Value::Enum {
                ty: ty.to_string(),
                variant: v.clone(),
            })
            .collect();
        let conds = vals[..vals.len() - 1]
            .iter()
            .map(|v| {
                Value::Runtime(Rc::new(Residual::Binary(
                    crate::syntax::ast::BinOp::Eq,
                    Box::new(read.clone()),
                    Box::new(Residual::Const(v.clone())),
                )))
            })
            .collect();
        Decision {
            conds,
            shown: Some((read.clone(), vals)),
        }
    }

    /// How many outcomes it has: one per condition, and "none".
    pub fn outcomes(&self) -> usize {
        self.conds.len() + 1
    }
}

/// The decisions of one place written at runtime (an entity's re-applied data, a container's
/// contents, a drop...): every combination of their outcomes is one look, numbered in mixed
/// radix (the first decision varies fastest).
#[derive(Clone, PartialEq, Debug, Default)]
pub struct Decisions {
    pub list: Vec<Decision>,
    /// Runtime whole numbers shown as they are (`name="Guard {hp}"`, `count={n}`): in every
    /// look, number `k` is the macro placeholder [`number_arg`]`(k)`, which the runtime fills
    /// in (docs/SCRIPT.md, "Numbers in re-applied values"). Not a choice: they don't make looks.
    pub numbers: Vec<Value>,
}

/// The macro argument runtime number `k` of a place is passed as.
pub fn number_arg(k: usize) -> String {
    format!("n{k}")
}

/// Why a value can't be split into decisions and numbers: it shows a runtime value that is
/// neither a choice between values known when compiled nor a whole number (a real, a word
/// read from state); the read.
#[derive(Clone, PartialEq, Debug)]
pub struct NotDecided(pub Read);

/// Most combinations (looks) one place may have.
pub const MAX_COMBOS: usize = 16;

impl Decisions {
    /// How many looks: the product of the outcomes.
    pub fn combos(&self) -> usize {
        self.list
            .iter()
            .fold(1usize, |n, d| n.saturating_mul(d.outcomes()))
    }

    /// Whether it decides nothing and shows no runtime number.
    pub fn is_empty(&self) -> bool {
        self.list.is_empty() && self.numbers.is_empty()
    }

    /// Adds a runtime number shown unless an equal one is there.
    fn push_number(&mut self, v: Value) {
        if !self.numbers.contains(&v) {
            self.numbers.push(v);
        }
    }

    /// Which number `v` is, if it is one.
    pub fn number_of(&self, v: &Value) -> Option<usize> {
        self.numbers.iter().position(|n| n == v)
    }

    /// Adds a decision unless an equal one is there.
    fn push(&mut self, d: Decision) {
        if !d.conds.is_empty() && !self.list.iter().any(|x| x.conds == d.conds) {
            self.list.push(d);
        }
    }

    /// The outcome of each decision in combination `combo`.
    pub fn outcomes_of(&self, mut combo: usize) -> Vec<usize> {
        self.list
            .iter()
            .map(|d| {
                let k = combo % d.outcomes();
                combo /= d.outcomes();
                k
            })
            .collect()
    }

    /// What each decision's outcome adds to the combination number (its radix).
    pub fn radices(&self) -> Vec<usize> {
        let mut r = 1;
        self.list
            .iter()
            .map(|d| {
                let here = r;
                r *= d.outcomes();
                here
            })
            .collect()
    }

    /// The conditions taken as given in combination `combo`, and the numbers as their
    /// placeholders.
    fn forced(&self, combo: usize) -> Vec<(Residual, Value)> {
        let mut out: Vec<(Residual, Value)> = Vec::new();
        for (d, k) in self.list.iter().zip(self.outcomes_of(combo)) {
            for (j, c) in d.conds.iter().enumerate().take(k + 1) {
                let r = c.residual();
                if !out.iter().any(|(x, _)| *x == r) {
                    out.push((r, Value::Bool(j == k)));
                }
            }
            if let Some((read, vals)) = &d.shown
                && !out.iter().any(|(x, _)| x == read)
            {
                out.push((read.clone(), vals[k].clone()));
            }
        }
        for (k, n) in self.numbers.iter().enumerate() {
            let r = n.residual();
            if !out.iter().any(|(x, _)| *x == r) {
                out.push((
                    r,
                    Value::Text(crate::version::commands::macro_arg(&number_arg(k))),
                ));
            }
        }
        out
    }

    /// The combination the initial state shows.
    pub fn initial(&self, init: &Initial) -> usize {
        self.list
            .iter()
            .zip(self.radices())
            .map(|(d, radix)| {
                let k = d
                    .conds
                    .iter()
                    .position(|c| init.holds(c))
                    .unwrap_or(d.conds.len());
                k * radix
            })
            .sum()
    }

    /// A reactive `{% if %}` (a `Switch` node): one decision over its cases' conditions.
    pub fn switch(&mut self, sw: &Instance) {
        let mut conds = Vec::new();
        for case in &sw.children {
            match &case.kind {
                Kind::Case { cond: Some(v) } => conds.push(v.clone()),
                // `else`: the "none" outcome.
                _ => break,
            }
        }
        self.push(Decision::of(conds));
    }

    /// A runtime value written into the world: itself, when it is a `bool` (initially), else
    /// each `if` choice in it, and each whole number it shows ([`Decisions::numbers`]). Any
    /// other runtime read left outside every choice (a real, a word) can't be decided.
    pub fn value(&mut self, v: &Value, init: &Initial) -> Result<(), NotDecided> {
        let Value::Runtime(r) = v else {
            return Ok(());
        };
        if is_condition(r) || matches!(init.value(v), Value::Bool(_)) {
            self.push(Decision::of(vec![v.clone()]));
            return Ok(());
        }
        self.choices(r, init)
    }

    /// The `if` choices in `r` (outermost first) and the numbers it shows; any other read
    /// outside them is [`NotDecided`].
    fn choices(&mut self, r: &Residual, init: &Initial) -> Result<(), NotDecided> {
        match r {
            Residual::If(c, a, b) => {
                self.push(Decision::of(vec![Value::Runtime(Rc::new((**c).clone()))]));
                self.choices(a, init)?;
                self.choices(b, init)
            }
            Residual::Const(Value::Runtime(x)) => self.choices(x, init),
            Residual::Const(_) => Ok(()),
            Residual::Via { value, .. } => self.choices(value, init),
            Residual::Styled(_, a) => self.choices(a, init),
            _ if r.reads().is_empty() => Ok(()),
            _ => {
                // A whole number (its initial value says so: state has one), or a `bool`
                // shown in text: shown as it is, or chosen.
                let v = Value::Runtime(Rc::new(r.clone()));
                match init.value(&v) {
                    Value::Int(_) => {
                        self.push_number(v);
                        return Ok(());
                    }
                    Value::Bool(_) => {
                        self.push(Decision::of(vec![v]));
                        return Ok(());
                    }
                    // An enum shown as it is: one outcome per variant (with no variants
                    // known, as in the sink check, it is decided all the same).
                    Value::Enum { ty, .. } => {
                        if let Some(vars) = init.enums.get(&ty).filter(|v| !v.is_empty()) {
                            self.push(Decision::enum_shown(r, &ty, vars));
                        }
                        return Ok(());
                    }
                    _ => {}
                }
                match r {
                    Residual::Binary(_, a, b)
                    | Residual::Hovered(a, b)
                    | Residual::Clicked(_, a, b) => {
                        self.choices(a, init)?;
                        self.choices(b, init)
                    }
                    _ => match r.reads().into_iter().next() {
                        Some(read) => Err(NotDecided(read)),
                        None => Ok(()),
                    },
                }
            }
        }
    }

    /// Every decision in `n`'s subtree: switches among the children, and the runtime values
    /// of the attributes `attr` accepts (and text children), going into the children `enter`
    /// accepts. Stops at the first value that can't be decided (with where it is).
    pub fn collect(
        &mut self,
        n: &Instance,
        init: &Initial,
        enter: &dyn Fn(&Instance) -> bool,
        attr: &dyn Fn(&Instance, &str) -> bool,
    ) -> Result<(), (NotDecided, crate::syntax::source::Span)> {
        for a in &n.attrs {
            if a.value.is_runtime() && attr(n, &a.name) {
                self.value(&a.value, init)
                    .map_err(|e| (e, a.span.unwrap_or(n.span)))?;
            }
        }
        if let Kind::Text(v) = &n.kind {
            self.value(v, init).map_err(|e| (e, n.span))?;
        }
        for c in &n.children {
            if c.kind == Kind::Switch {
                self.switch(c);
                for case in &c.children {
                    self.collect(case, init, enter, attr)?;
                }
            } else if enter(c) {
                self.collect(c, init, enter, attr)?;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::expand::value::Residual;
    use std::rc::Rc;

    #[test]
    fn state_reads_use_the_initial_value() {
        let mut init = Initial::default();
        init.states
            .insert(("m".into(), "lit".into()), Value::Bool(false));
        let read = Read::State {
            owner: "m".into(),
            name: "lit".into(),
        };
        assert_eq!(init.lookup(&read), Some(Value::Bool(false)));
        let not_lit = Value::Runtime(Rc::new(Residual::Unary(
            crate::syntax::ast::UnOp::Not,
            Box::new(Residual::State {
                owner: "m".into(),
                name: "lit".into(),
            }),
        )));
        assert!(init.holds(&not_lit));
        // Unknown reads count as false.
        let unknown = Value::Runtime(Rc::new(Residual::Builtin("party".into())));
        assert!(!init.holds(&unknown));
    }

    #[test]
    fn public_state_read_from_outside_starts_as_its_initial_value() {
        let mut init = Initial::default();
        init.states
            .insert(("m/q".into(), "started".into()), Value::Bool(true));
        init.index
            .ids
            .insert("q".into(), Path(vec!["m".into(), "q".into()]));
        let f = |field: &str| Read::Field {
            of: Target::Id("q".into()),
            field: field.into(),
        };
        assert_eq!(init.lookup(&f("started")), Some(Value::Bool(true)));
        assert_eq!(init.lookup(&f("health")), None);
    }

    #[test]
    fn an_enum_shown_has_one_look_per_variant() {
        let mut init = Initial::default();
        let mood = |v: &str| Value::Enum {
            ty: "Mood".into(),
            variant: v.into(),
        };
        init.states
            .insert(("m".into(), "mood".into()), mood("wary"));
        // `"Mood: {mood}"`.
        let shown = Value::Runtime(Rc::new(Residual::Binary(
            crate::syntax::ast::BinOp::Add,
            Box::new(Residual::Const(Value::Text("Mood: ".into()))),
            Box::new(Residual::State {
                owner: "m".into(),
                name: "mood".into(),
            }),
        )));
        // Without the variants (the sink check in expansion): decided, no looks.
        let mut d = Decisions::default();
        assert_eq!(d.value(&shown, &init), Ok(()));
        assert_eq!(d.combos(), 1);
        let vars: Vec<String> = ["calm", "wary", "angry"].map(String::from).to_vec();
        init.set_enums([("Mood", vars.as_slice())]);
        let mut d = Decisions::default();
        assert_eq!(d.value(&shown, &init), Ok(()));
        assert_eq!(d.combos(), 3);
        assert_eq!(d.list[0].conds.len(), 2);
        // Each look shows its variant (the last outcome, none holding, is the last variant),
        // and the initial look is the state's.
        let looks: Vec<Value> = (0..3).map(|k| init.forced(&d, k).value(&shown)).collect();
        assert_eq!(
            looks,
            ["Mood: calm", "Mood: wary", "Mood: angry"].map(|t| Value::Text(t.into()))
        );
        assert_eq!(d.initial(&init), 1);
    }
}
