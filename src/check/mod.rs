//! Name resolution and type checking: the pass after parsing.
//!
//! Types drive resolution here (LANGUAGE.md §3): what `<chest/>` means depends on the slot it
//! fills, a string literal becomes an enum value or a registry id when one is expected, and
//! `on:use={f}` binds by `f`'s signature. The result ([`Checked`]) records every decision in
//! side tables keyed by `NodeId`, so expansion never re-derives any of it.
//!
//! Passes, in order (each over every file):
//! 1. [`env`]: the prelude (`prelude.rml`) and every declaration; per-file scopes (own
//!    declarations, then plain imports, then the prelude; `import ... as x` only as `x.name`).
//! 2. [`markup`] kinds: each component's kind from its root element (or `-> Kind`).
//! 3. [`markup`] resolution: every tag, by the type its slot expects; `ref`s, `#id`s, slots;
//!    then [`rest`]: where each `..rest` is spread and what it forwards.
//! 4. [`markup`] attributes and children, then [`expr`] scripts: params, state, functions,
//!    handlers, tests, styles and property defaults.
//! 5. [`events`]: handler signatures, `on`/`bubble` against what can arrive, `#id` placement
//!    (once per world; every id a world uses placed in it).
//!
//! Leniency is only for unfinished features: an unknown tag, attribute or member of the
//! built-in API that isn't a near-miss of something defined is a *placeholder*: one warning per
//! name, typed so it accepts anything. Everything else is an error, and independent errors are
//! all reported in one run. Open language questions found while writing this are in
//! `docs/CHECKER.md`.

mod block_state;
mod compile_time;
#[cfg(test)]
mod effect_tests;
mod env;
mod events;
mod expr;
pub mod fields;
mod flow;
mod markup;
pub mod not_yet;
pub mod places;
mod policy;
mod reentry;
mod rest;
mod sources;
mod suggest;
mod text;
pub mod types;
mod unread;

#[cfg(test)]
mod kind_tests;
#[cfg(test)]
mod layout_table_tests;
#[cfg(test)]
mod reentry_tests;
#[cfg(test)]
mod ref_tests;
#[cfg(test)]
mod source_tests;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod unread_tests;

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

use crate::syntax::ast::{self, NodeId, Registry};
use crate::syntax::diag::{Diagnostic, Severity};
use crate::syntax::loader::Program;
use crate::syntax::source::{FileId, Span};
use crate::version::registries::RegistryKind;

pub use compile_time::CompileTime;
pub use env::{BUILTIN_TYPE_NAMES, Env, Origin};
pub use events::{
    BROADCAST_EVENTS, BuiltinValue, ELEMENT_EVENTS, Firer, builtin_values, sends_own, sends_unbound,
};
pub use flow::exits;
pub use markup::registry_kind;
pub use sources::{
    Finding, FnReads, PURE_NOTE, REACTIVE_SOURCES_NOTE, UnseenAt, impure, unobservable,
    unobservable_read,
};
use types::*;

/// Path the prelude is listed under in diagnostics.
pub const PRELUDE_PATH: &str = "<prelude>";

/// The prelude's text.
pub const PRELUDE: &str = include_str!("prelude.rml");

/// The default of an `inherit property` the prelude declares with a plain string (`palette.wall`
/// -> `oak_planks`). Expanded elements carry every property in effect (defaults included), so
/// this is for code that works without one (a structure's default style, the terrain's area
/// blocks): the prelude stays the one place the defaults are written.
pub fn prelude_text_default(name: &str) -> Option<&'static str> {
    static DEFAULTS: std::sync::OnceLock<BTreeMap<String, String>> = std::sync::OnceLock::new();
    DEFAULTS
        .get_or_init(|| {
            let (file, _) = crate::syntax::parse_source(FileId(u32::MAX), PRELUDE);
            file.items
                .iter()
                .filter_map(|item| match item {
                    ast::Item::Property(p) => match &p.default.kind {
                        ast::ExprKind::Str(s) => Some((p.name.text(), s.as_plain()?)),
                        _ => None,
                    },
                    _ => None,
                })
                .collect()
        })
        .get(name)
        .map(String::as_str)
}

/// The checked program: the parsed files (the prelude is the last one), the declarations, and
/// per-file tables of every resolution and type.
#[derive(Debug)]
pub struct Checked {
    /// Sources, files and all diagnostics (parse and check).
    pub program: Program,
    pub prelude: FileId,
    pub env: Env,
    /// Indexed by `FileId`.
    pub tables: Vec<FileTables>,
    /// Every `#id` and the element that declares it.
    pub ids: BTreeMap<String, ElementRef>,
    /// What each user function's body does that matters to a reactive value calling it
    /// (docs/SCRIPT.md, "Reactive sources"), by (component, function name).
    pub fn_reads: BTreeMap<(CompId, String), FnReads>,
    /// The custom events each user component sends to where it is placed: its `emit`s and
    /// what it passes on with `bubble`, transitively (events have no declarations).
    pub sends: BTreeMap<CompId, Vec<String>>,
}

impl Checked {
    pub fn errors(&self) -> usize {
        self.program
            .diagnostics
            .iter()
            .filter(|d| d.is_error())
            .count()
    }

    pub fn warnings(&self) -> usize {
        self.program
            .diagnostics
            .iter()
            .filter(|d| d.severity == Severity::Warning)
            .count()
    }

    pub fn table(&self, file: FileId) -> &FileTables {
        &self.tables[file.0 as usize]
    }

    /// The item component `name` and every item component built on it (whose root element is
    /// it, or one built on it), by name: what counts as a `name` (docs/SCRIPT.md, "Items").
    pub fn item_family(&self, name: &str) -> Vec<String> {
        let mut out: Vec<String> = (0..self.env.comps.len())
            .map(|i| CompId(i as u32))
            .filter(|&c| {
                let mut at = Some(c);
                // A chain of item components is short; the cap guards a cycle.
                for _ in 0..16 {
                    match at {
                        Some(x) if self.env.comp(x).name == name => return true,
                        Some(x) => at = self.root_component(x),
                        None => return false,
                    }
                }
                false
            })
            .map(|c| self.env.comp(c).name.clone())
            .collect();
        out.sort();
        out.dedup();
        out
    }

    /// The user component that user component `c`'s root element is, if it is one.
    fn root_component(&self, c: CompId) -> Option<CompId> {
        let comp = self.env.comp(c);
        let crate::syntax::ast::Item::Component(ac) = self
            .program
            .files
            .get(comp.file.0 as usize)?
            .items
            .get(comp.item?)?
        else {
            return None;
        };
        let Some(crate::syntax::ast::Node::Element(root)) = &ac.markup else {
            return None;
        };
        match &self.table(comp.file).elements.get(&root.id)?.target {
            TagTarget::Component(r) => Some(*r),
            _ => None,
        }
    }

    /// The members of user component `c` (none for a native or vanilla component).
    pub fn members(&self, c: CompId) -> Option<&[crate::syntax::ast::Member]> {
        let comp = self.env.comp(c);
        match self
            .program
            .files
            .get(comp.file.0 as usize)?
            .items
            .get(comp.item?)?
        {
            crate::syntax::ast::Item::Component(ac) => Some(&ac.members),
            _ => None,
        }
    }

    /// The runtime reads instance `inst` (of component `c`) keeps up to date itself: those of
    /// each value watched by a (non-static) `when value changes` block of `c` that writes the
    /// build's box ([`Checked::when_writes_box`]). Its `build` may read them at their initial
    /// value (docs/SCRIPT.md, "What a build may read"). `whens`: the values expansion computed
    /// for the instance's plain `when` members, in order (`Instance::whens`).
    pub fn box_kept_reads(
        &self,
        c: CompId,
        whens: &[crate::expand::Value],
    ) -> BTreeSet<crate::expand::value::Read> {
        let mut out = BTreeSet::new();
        let Some(members) = self.members(c) else {
            return out;
        };
        let mut plain = 0;
        for (i, (w, each)) in crate::syntax::ast::whens(members).into_iter().enumerate() {
            if each.is_some() {
                continue;
            }
            let v = whens.get(plain);
            plain += 1;
            if w.changes.is_none() || w.static_kw.is_some() || !self.when_writes_box(c, i) {
                continue;
            }
            if let Some(v) = v.filter(|v| v.is_runtime()) {
                out.extend(v.residual().reads());
            }
        }
        out
    }

    /// Whether `when` block number `n` of component `c` (in member order, as `ast::whens`
    /// numbers them) writes the build's box (`box.set`, `box.fill` or `box.clear`), directly
    /// or through the functions it calls: then its `build` may read what the block watches
    /// (if it is a `when ... changes`) at its initial value (docs/SCRIPT.md, "What a build may
    /// read").
    pub fn when_writes_box(&self, c: CompId, n: usize) -> bool {
        let mut seen: BTreeSet<(CompId, Body)> = BTreeSet::new();
        let mut todo = vec![(c, Body::When(n))];
        // Every member is visited at most once: bounded by the number of members.
        while let Some(b) = todo.pop() {
            if !seen.insert(b.clone()) {
                continue;
            }
            if b.0 == c && self.tables.iter().any(|t| t.box_writes.contains(&b)) {
                return true;
            }
            for t in &self.tables {
                let first = (b.clone(), (CompId(0), Body::Fn(String::new())));
                for (from, to) in t.member_calls.range(first..) {
                    if *from != b {
                        break;
                    }
                    todo.push(to.clone());
                }
            }
        }
        false
    }
}

/// What the checker decided, for one file, keyed by the AST's `NodeId`s.
#[derive(Clone, Debug, Default)]
pub struct FileTables {
    /// The type of every checked expression.
    pub expr_types: BTreeMap<NodeId, Ty>,
    /// Every element: what its tag is and its type.
    pub elements: BTreeMap<NodeId, ElementInfo>,
    /// What each attribute sets.
    pub attrs: BTreeMap<NodeId, AttrTarget>,
    /// For each child element: the param it fills (`children`, or the one named by `slot=`).
    pub child_slots: BTreeMap<NodeId, String>,
    /// What each name, member access, `#id` or dotted path in an expression refers to. Also:
    /// a style entry's id maps to the property it sets, and a style declaration's id to the
    /// style it `extends` (both `NameRef`s, for expansion).
    pub names: BTreeMap<NodeId, NameRef>,
    /// The implicit conversions applied (string literals to enums/ids, int to real).
    pub conversions: BTreeMap<NodeId, Conversion>,
    /// Calls: the function and, for each argument in order, the index of its param.
    pub calls: BTreeMap<NodeId, CallInfo>,
    /// `on:x={f}` bindings (keyed by the attribute's id).
    pub handlers: BTreeMap<NodeId, Handler>,
    /// Resolved type annotations (`ast::Type` ids).
    pub types: BTreeMap<NodeId, Ty>,
    /// What `x is T` (by the `is` expression's id) narrows `x` to where it holds: the
    /// alternatives of `x`'s type that are `T`s, or `T` where it is the narrower.
    pub narrowed: BTreeMap<NodeId, Ty>,
    /// Member accesses and calls that may not run because something before them is none
    /// (docs/CHECKER.md, "Optional values"): a member of an `x?` (`by?.effect(...)`), a read
    /// of an optional (`by.health`), a call with an `x?` argument (`heal(by?, 4)`), and every
    /// link of a chain after one of those. The chain's outermost node gives the optional.
    pub guarded: BTreeSet<NodeId>,
    /// For each component declared in this file, the properties its source reads by name
    /// (`gloom`, `palette.wall`): in its markup, members and handlers. The id of an
    /// item's instance includes their values (docs/SCRIPT.md, "Which instance a stack came from").
    pub prop_reads: BTreeMap<CompId, BTreeSet<PropId>>,
    /// Members (of components declared in this file) that call `box.set`, `box.fill` or
    /// `box.clear` on their build's box ([`Checked::when_writes_box`]).
    pub box_writes: BTreeSet<(CompId, Body)>,
    /// Component params that speak a dialogue line (`witness: "..."`): a speaker isn't an expression,
    /// so `names` doesn't have it.
    pub speakers: BTreeSet<(CompId, String)>,
    /// Calls from a member's body (a function, a `when` block) to a component's function.
    pub member_calls: BTreeSet<((CompId, Body), (CompId, Body))>,
}

/// A member with a body, of some component: a function (by name) or a `when` block (by its
/// number among the component's `when`s, `ast::whens`).
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub enum Body {
    Fn(String),
    When(usize),
}

#[derive(Clone, PartialEq, Debug)]
pub struct ElementInfo {
    pub target: TagTarget,
    pub ty: Ty,
    /// The component or test whose markup this element is in.
    pub owner: CompId,
}

/// What a tag resolved to.
#[derive(Clone, PartialEq, Debug)]
pub enum TagTarget {
    /// A user component.
    Component(CompId),
    /// A native element (`<room>`, `<record>`...); `<group>` is transparent.
    Native(CompId),
    /// A vanilla id; `sig` is the shared signature of its registry.
    Vanilla {
        registry: Registry,
        id: String,
        sig: CompId,
    },
    /// Not defined yet: accepts anything.
    Placeholder(String),
    /// Could not be resolved (already reported).
    Error,
}

#[derive(Clone, PartialEq, Debug)]
pub enum AttrTarget {
    Param(String),
    Placement(String),
    Property(PropId),
    Ref(String),
    Id(String),
    Slot(String),
    Style,
    /// `on:event`; the bound function is in `handlers`.
    Handler(String),
    /// A param of the element the component spreads its `..rest` onto (`door` on
    /// `<workshop>`, forwarded to its `<room>`).
    Forwarded(String),
    /// An undefined property or param (warned once).
    Placeholder(String),
}

#[derive(Clone, PartialEq, Debug)]
pub enum NameRef {
    Local,
    Param(CompId, String),
    State(CompId, String),
    Ref(CompId, String),
    Fn(FnRef),
    /// An item component used as an `ItemType`.
    ItemComponent(CompId),
    /// A vanilla item used as an `ItemType` (`p.count(emerald)`).
    VanillaItem(String),
    Style(StyleId),
    Enum(EnumId),
    Variant(EnumId, usize),
    Property(PropId),
    /// A built-in value or field (`party`, `boss.health`).
    Native(String),
    Id(String),
    Alias(FileId),
    /// A `let` member of a component (`#q.running`, or `running` inside it).
    Let(CompId, String),
    /// An element with `ref="find"` that the author wrote inside the markup of the element
    /// before the dot (`#biscuit.find`): the element it names.
    Inner(ElementRef, String),
    /// A record type used as a value (`quest` in `quest.all`).
    Records(CompId),
    /// Every record of a type: `quest.all`.
    RecordsAll(CompId),
    /// A member of a placeholder.
    Placeholder,
    /// A component type named before one of its `pub static` members: `quest_journal` in
    /// `quest_journal.open()` (LANGUAGE.md §5, "Static members").
    Type(CompId),
    /// The `box` of a component's `fn build(box: Box)`, named in its runtime code (a handler
    /// calling `box.set`; docs/SCRIPT.md, "`box` at runtime").
    BuildBox(CompId),
    /// The `shell` of an attachment's `fn build(box: Box, shell: Shell)`, named in its runtime
    /// code: only to name a mark for `box.at(...)` (docs/SCRIPT.md, "`box` at runtime").
    BuildShell(CompId),
}

#[derive(Clone, PartialEq, Debug)]
pub enum Conversion {
    Enum(EnumId, usize),
    Registry(RegistryKind, String),
    Event(String),
    IntToReal,
}

#[derive(Clone, PartialEq, Debug)]
pub struct CallInfo {
    pub target: FnRef,
    /// For each argument in source order, the index of the param it fills.
    pub args: Vec<usize>,
}

#[derive(Clone, PartialEq, Debug)]
pub struct Handler {
    pub event: String,
    pub func: FnRef,
}

/// Loads nothing: checks an already-loaded program (with the road styles and the prelude added).
pub fn check(mut program: Program) -> Checked {
    let (roads, text) = crate::syntax::loader::roads();
    let id = FileId(program.sources.len() as u32);
    let (roads_ast, diags) = crate::syntax::parse_source(id, &text);
    program.sources.add(roads, text);
    program.diagnostics.extend(diags);
    program.files.push(roads_ast);
    let (prelude_ast, prelude_diags) = {
        let id = FileId(program.sources.len() as u32);
        let text = PRELUDE;
        let (ast, diags) = crate::syntax::parse_source(id, text);
        program
            .sources
            .add(PathBuf::from(PRELUDE_PATH), text.to_string());
        (ast, diags)
    };
    let prelude = prelude_ast.file;
    program.diagnostics.extend(prelude_diags);
    program.files.push(prelude_ast);

    let out = {
        let mut c = Checker::new(&program, prelude);
        c.run();
        c.finish()
    };
    program.diagnostics.extend(out.diags);
    Checked {
        program,
        prelude,
        env: out.env,
        tables: out.tables,
        ids: out.ids,
        fn_reads: out.fn_reads,
        sends: out.sends,
    }
}

/// The `let` member `name` of user component `c`.
pub fn let_decl<'a>(ck: &'a Checked, c: CompId, name: &str) -> Option<&'a ast::LetDecl> {
    let info = ck.env.comp(c);
    let Some(ast::Item::Component(comp)) = ck
        .program
        .files
        .get(info.file.0 as usize)?
        .items
        .get(info.item?)
    else {
        return None;
    };
    comp.members.iter().find_map(|m| match m {
        ast::Member::Let(l) if l.name.name == name => Some(l),
        _ => None,
    })
}

/// Loads `root` (and its imports) from disk and checks it.
pub fn check_path(root: &std::path::Path) -> Checked {
    check(crate::syntax::load(root))
}

/// Checks one in-memory file (named `main.rml`), which may import the standard library
/// (`import "std/quests.rml";`, read from disk) but nothing else. For tests and tools.
pub fn check_str(text: &str) -> Checked {
    let std_dir = crate::syntax::loader::normalize(&crate::syntax::loader::std_dir());
    let mut read = |p: &std::path::Path| {
        if p == std::path::Path::new("main.rml") {
            Ok(text.to_string())
        } else if p.starts_with(&std_dir) {
            std::fs::read_to_string(p)
        } else {
            Err(std::io::Error::new(
                std::io::ErrorKind::NotFound,
                "not found",
            ))
        }
    };
    check(crate::syntax::load_with(
        std::path::Path::new("main.rml"),
        &mut read,
    ))
}

struct Output {
    env: Env,
    tables: Vec<FileTables>,
    ids: BTreeMap<String, ElementRef>,
    diags: Vec<Diagnostic>,
    fn_reads: BTreeMap<(CompId, String), FnReads>,
    sends: BTreeMap<CompId, Vec<String>>,
}

/// One placeholder warning per name, at its first use; later uses are counted.
#[derive(Clone)]
struct Placeholder {
    index: usize,
    uses: usize,
}

/// The checker's working state. The passes live in the submodules as `impl` blocks.
#[derive(Clone)]
pub(crate) struct Checker<'a> {
    prog: &'a Program,
    prelude: FileId,
    env: Env,
    tables: Vec<FileTables>,
    diags: Vec<Diagnostic>,
    placeholders: BTreeMap<String, Placeholder>,
    /// Every `#id`: where it is declared first.
    ids: BTreeMap<String, (ElementRef, Span)>,
    /// Later declarations of an `#id` (an error unless each is in a different branch of an
    /// `{% if %}`/`{% pick %}`; checked with placements, `events.rs`).
    dup_ids: Vec<(String, ElementRef, Span)>,
    /// Checking an element value written in a `build` (what `place` is given).
    in_build: bool,
    /// Every element in markup, by reference (filled while resolving markup).
    elements: BTreeMap<ElementRef, &'a ast::Element>,
    /// `on:x={f}` bindings, checked once every `emit` is known.
    pending_handlers: Vec<events::PendingHandler>,
    /// In a loop: the names checked before it that its body assigns, with where, so they are no
    /// longer known to be present (for the errors' notes).
    lost_in_loop: BTreeMap<String, Span>,
    /// The scripts have a check on a value that others may change (`if n != none` on a component's
    /// param or state), so what ends one must be known ([`Checker::check_scripts`]).
    follows_checks: bool,
    /// What every call in the scripts is and does, from a first pass over them; `None` in that
    /// pass.
    effects: Option<std::rc::Rc<flow::Effects>>,
    /// Names whose check ended, and the side effect that ended it (for the errors' notes).
    ended: BTreeMap<String, flow::Ended>,
    /// Event-name string literals (`sim.emitted(x, "lit")`), checked once every `emit` is known.
    pending_events: Vec<(String, Span)>,
    /// A value from the state given to a param (component, param, whether it matters to the
    /// `build` or to the markup, the error): an error once the names show the component reads
    /// it there ([`Checker::check_param_reaches`]).
    pending_param_reads: Vec<(CompId, String, bool, Diagnostic)>,
    /// Where the expression `synth` checks next sits (consumed by it): for `x?`, which only
    /// goes before `.` or as a call argument, and for chains, whose outermost link is optional.
    pos_next: flow::Pos,
    /// Chain links that may not run, and whether a `?` was written (`Explicit`) or the
    /// absence comes only from reading an optional (`Implicit`, where an action is an error).
    guard_kind: BTreeMap<(FileId, NodeId), flow::Guard>,
    /// While checking markup: where the current node sits (the context each element makes
    /// for its children, with its tag; docs/SCRIPT.md, "Where reactive `{% if %}` works").
    places: Vec<(places::Ctx, String)>,
    /// While checking the cases of a reactive `{% if %}` among an entity's children: its
    /// condition and what it reads (each element in it is judged by its own sink).
    entity_if: Option<(Span, String)>,
    /// While checking an attribute or children whose text is written into the world once
    /// (an item's `name`, a `<lore>` line...): which.
    text_place: Option<(places::Sink, String)>,
    /// Values that follow the state, written directly (a reactive `{% if %}`'s condition, a
    /// re-applied attribute, a `when` value): their reads are checked once every table is
    /// filled ([`sources`]).
    reactive: Vec<(FileId, &'a ast::Expr)>,
    /// Every user function's findings ([`sources`]), once computed.
    fn_reads: BTreeMap<(CompId, String), FnReads>,
    /// [`Checked::sends`], filled by [`events`].
    sends: BTreeMap<CompId, Vec<String>>,
}

impl<'a> Checker<'a> {
    fn new(prog: &'a Program, prelude: FileId) -> Checker<'a> {
        Checker {
            prog,
            prelude,
            env: Env::default(),
            tables: (0..prog.files.len())
                .map(|_| FileTables::default())
                .collect(),
            diags: Vec::new(),
            placeholders: BTreeMap::new(),
            ids: BTreeMap::new(),
            dup_ids: Vec::new(),
            in_build: false,
            elements: BTreeMap::new(),
            pending_handlers: Vec::new(),
            lost_in_loop: BTreeMap::new(),
            follows_checks: false,
            effects: None,
            ended: BTreeMap::new(),
            pending_events: Vec::new(),
            pending_param_reads: Vec::new(),
            pos_next: flow::Pos::Plain,
            guard_kind: BTreeMap::new(),
            places: Vec::new(),
            entity_if: None,
            text_place: None,
            reactive: Vec::new(),
            fn_reads: BTreeMap::new(),
            sends: BTreeMap::new(),
        }
    }

    fn run(&mut self) {
        self.collect();
        self.compute_kinds();
        self.resolve_all_markup();
        self.resolve_rests();
        self.check_all_markup();
        self.check_scripts();
        self.check_param_reaches();
        self.check_reactive_sources();
        self.check_events();
        self.check_policies();
        self.check_placements();
        self.check_one_map();
        self.check_unread_params();
        self.finish_placeholders();
    }

    /// Checks every script. A check on a value that others may change (a component's param or
    /// state) ends at the next side effect, and whether a call has one depends on what it calls,
    /// which may be checked later. So scripts with such checks are checked twice: the first pass
    /// finds what every call is, the second starts over knowing it.
    fn check_scripts(&mut self) {
        let before = self.clone();
        self.check_all_scripts();
        if !self.follows_checks {
            return;
        }
        let effects = flow::Effects {
            fn_reads: self.compute_fn_reads(),
            tables: std::mem::take(&mut self.tables),
        };
        *self = before;
        self.effects = Some(std::rc::Rc::new(effects));
        self.check_all_scripts();
    }

    fn finish(self) -> Output {
        Output {
            env: self.env,
            tables: self.tables,
            ids: self.ids.into_iter().map(|(k, (r, _))| (k, r)).collect(),
            diags: self.diags,
            fn_reads: self.fn_reads,
            sends: self.sends,
        }
    }

    fn file(&self, id: FileId) -> &'a ast::File {
        &self.prog.files[id.0 as usize]
    }

    fn tab(&mut self, file: FileId) -> &mut FileTables {
        &mut self.tables[file.0 as usize]
    }

    fn error(&mut self, d: Diagnostic) {
        self.diags.push(d);
    }

    /// Warns once per placeholder `key` (e.g. "component `grove`"); later uses only count.
    fn placeholder(&mut self, key: String, span: Span, what: String) {
        if let Some(p) = self.placeholders.get_mut(&key) {
            p.uses += 1;
            return;
        }
        let d = Diagnostic {
            severity: Severity::Warning,
            span: Some(span),
            path: None,
            message: format!(
                "{what} is not defined yet: treated as a placeholder accepting anything"
            ),
            notes: Vec::new(),
            labels: Vec::new(),
            files: None,
        };
        self.placeholders.insert(
            key,
            Placeholder {
                index: self.diags.len(),
                uses: 1,
            },
        );
        self.diags.push(d);
    }

    fn finish_placeholders(&mut self) {
        for p in self.placeholders.values() {
            if p.uses > 1 {
                let n = p.uses - 1;
                self.diags[p.index].notes.push(format!(
                    "used {n} more time{}",
                    if n == 1 { "" } else { "s" }
                ));
            }
        }
    }
}

/// The keys of all placeholder warnings in a checked program, sorted: `component grove`,
/// `property relief`... (used by tests to pin the expected set).
pub fn placeholder_names(checked: &Checked) -> Vec<String> {
    let mut v: Vec<String> = checked
        .program
        .diagnostics
        .iter()
        .filter(|d| d.severity == Severity::Warning)
        .filter_map(|d| {
            let m = d
                .message
                .strip_suffix(" is not defined yet: treated as a placeholder accepting anything")?;
            Some(m.replace('`', ""))
        })
        .collect();
    v.sort();
    v
}
