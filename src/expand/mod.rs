//! Component expansion: the checked program, plus a seed, becomes an instance tree.
//!
//! Starting from the map component (or a test's world markup), every component use is
//! instantiated: params are bound from attributes, slot children and defaults; `children` and
//! slot params are placed where the component writes `{children}` / `{name}`. `{% for %}`,
//! compile-time `{% if %}` and `{% pick %}` are expanded; inherited properties flow down the
//! *placed* tree (dynamic scope through components), while property names in expressions read
//! the enclosing component's own values (lexical); `style={...}` bundles apply where they are
//! written. What's left is a tree of native elements, vanilla ids, placeholder components (not
//! defined yet; their children are expanded in place) and component instance nodes (kept, so
//! `rmlc explain` can show params, and so build-only components keep a node for the `build`
//! stage).
//!
//! Every value records where it came from ([`Provenance`]) and every random draw that made it
//! ([`Pick`]). Values reading runtime state are kept as residual expressions
//! ([`value::Residual`]); an `{% if %}` reading runtime state becomes a [`Kind::Switch`] node
//! with every branch expanded, for the reactive stage to build per state value.
//!
//! Randomness: shuffle bags ([`bags`]). Each random expression (its place in the source) has
//! one bag for the whole map, drawn in traversal order; the build stage continues the same
//! bags, with the same expander ([`Expansion::builder`]). See docs/EXPANSION.md, "Randomness".
//!
//! [`interp`] is the compile-time statement interpreter built on the same evaluator; the build
//! stage (`crate::build`) uses it to run `fn build(box)`. Not here: layout and runtime
//! scripts. Design notes and open questions: `docs/EXPANSION.md`, `docs/LAYOUT.md`.

pub mod bags;
mod elements;
mod eval;
pub mod explain;
pub mod interp;
pub mod late;
mod markup;
mod places;
#[cfg(test)]
pub(crate) mod reads;
mod roads;
pub mod value;

#[cfg(test)]
mod tests;

#[cfg(test)]
mod element_tests;

use std::collections::BTreeMap;
use std::fmt;
use std::rc::Rc;

use crate::check::Checked;
use crate::check::types::{CompId, PropId};
use crate::syntax::ast::Registry;
use crate::syntax::diag::Diagnostic;
use crate::syntax::source::Span;

pub use bags::Bags;
pub use value::Value;

/// A node's position in the placed tree, printed with `/`: one segment per level, the element's
/// `id` or `ref` if it has one, else its name (`name#n` for the n-th sibling with that
/// segment), plus `i=3` levels for `{% for %}` iterations and `pick` for a `{% pick %}`.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Debug, Default)]
pub struct Path(pub Vec<String>);

impl Path {
    pub fn child(&self, seg: impl Into<String>) -> Path {
        let mut v = self.0.clone();
        v.push(seg.into());
        Path(v)
    }

    pub fn segments(&self) -> impl Iterator<Item = &str> {
        self.0.iter().map(String::as_str)
    }
}

/// The path level between a placer and what it placed late: `<placer>/late=/lamp`. Like the
/// levels of a `{% for %}`, it is no node; the `=` without an index keeps it apart from every
/// name and every loop level, in paths and in generated function names (`late-`).
pub const LATE_SEG: &str = "late=";

/// The path level above a road's design: `<area>/road=/simple_road` ([`Instance::road`]).
pub const ROAD_SEG: &str = "road=";

impl Path {
    /// Whether the element here was placed late (or is inside one that was).
    pub fn is_late(&self) -> bool {
        self.0.iter().any(|s| s == LATE_SEG)
    }

    /// Whether the element here is a road's design, or in one.
    pub fn is_road_design(&self) -> bool {
        self.0.iter().any(|s| s == ROAD_SEG)
    }
}

impl fmt::Display for Path {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0.join("/"))
    }
}

/// What a node is.
#[derive(Clone, PartialEq, Debug)]
pub enum Kind {
    /// A user component instance; its expansion is its child. `build`: the component has a
    /// `fn build(box)`, which the build stage runs (it has no markup child then).
    Component {
        comp: CompId,
        name: String,
        build: bool,
        /// Its build takes a `shell: Shell`: an attachment, run by layout against the shell
        /// of the building it is in (docs/STRUCTURES.md, "Attachments").
        attachment: bool,
        /// Its build takes the `ground: Ground`: a positioned build, run by the late phase on
        /// the finished ground (`crate::late`). `build` is false: until then it is laid out as
        /// if it had none.
        positioned: bool,
        /// Its build takes the `roads: Roads`: it draws an area's roads on the finished ground
        /// (`crate::roads`, run by the late phase). `build` is false.
        roads: bool,
    },
    /// A native element (`map`, `area`, `room`, `group`, `record`...).
    Native(String),
    /// A vanilla block, item or entity.
    Vanilla { registry: Registry, id: String },
    /// A component nobody has defined yet: attributes kept as written, children expanded
    /// in place.
    Placeholder(String),
    /// Quoted text (a text child, or a text param placed with `{children}`). May be runtime.
    Text(Value),
    /// A reactive `{% if %}`: the children are [`Kind::Case`]s, one per branch.
    Switch,
    /// One branch of a switch: its condition (runtime, or `None` for `else`), its subtree as
    /// children.
    Case { cond: Option<Value> },
    /// The root of a test world.
    Test(String),
}

/// Where a value came from (for `rmlc explain`).
#[derive(Clone, PartialEq, Debug)]
pub enum Provenance {
    /// An attribute written on this element.
    Written,
    /// A child element with `slot="..."`.
    Slot,
    /// The children written between the tags.
    Children,
    /// The param's default in the component's signature.
    Default,
    /// Set by `style={...}` on this element. `declared_in` is the style whose entry it is
    /// (differs from `style` when it comes through `extends`).
    Style { style: String, declared_in: String },
    /// The property's declared default (nothing set it).
    PropertyDefault,
    /// Set on an ancestor (at `from`), as `how` says.
    Inherited { from: Path, how: Box<Provenance> },
    /// Written on a use of component `from` (at `at`, `file:line`) and forwarded by its
    /// `..rest` to this element. Through a chain of rests, the use where it was written.
    Forwarded { from: String, at: String },
}

/// One random draw made while computing a value: the expression and what it gave.
#[derive(Clone, PartialEq, Debug)]
pub struct Pick {
    pub expr: String,
    pub result: String,
}

/// What an attribute is to its element.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Role {
    Param,
    Placement,
    Property,
    Style,
    /// Undefined (a placeholder property, or an attribute of a placeholder component).
    Placeholder,
}

#[derive(Clone, PartialEq, Debug)]
pub struct Attr {
    pub name: String,
    pub role: Role,
    pub value: Value,
    pub from: Provenance,
    pub picks: Vec<Pick>,
    /// The source of the value (attribute, default or style entry), if there is one.
    pub span: Option<Span>,
}

/// Identifies a property: a declared one, or an undefined one by name.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub enum PropKey {
    Decl(PropId),
    Placeholder(String),
}

/// A property's value at some node, and where it was set.
#[derive(Clone, PartialEq, Debug)]
pub struct PropValue {
    pub name: String,
    pub value: Value,
    /// The node that set it (`None`: the declared default).
    pub set_at: Option<Path>,
    /// How it was set there (`Written`, `Style`, or `PropertyDefault`).
    pub how: Provenance,
    pub picks: Vec<Pick>,
}

impl PropValue {
    /// Its provenance as seen from the node at `here`.
    pub fn provenance_at(&self, here: &Path) -> Provenance {
        match &self.set_at {
            None => Provenance::PropertyDefault,
            Some(p) if p == here => self.how.clone(),
            Some(p) => Provenance::Inherited {
                from: p.clone(),
                how: Box::new(self.how.clone()),
            },
        }
    }
}

/// The properties in effect at a node (inherited plus set there), shared between nodes.
pub type Props = Rc<BTreeMap<PropKey, PropValue>>;

/// `on:event={f}`: `f` is a function of the component instance at `owner`.
#[derive(Clone, PartialEq, Debug)]
pub struct HandlerBinding {
    pub event: String,
    pub func: String,
    pub owner: Path,
    /// The function is `static` (of the component type, LANGUAGE.md §5).
    pub is_static: bool,
    /// The `on:event={f}` attribute.
    pub span: Span,
}

/// A component instance's `state` and its initial value.
#[derive(Clone, PartialEq, Debug)]
pub struct StateInit {
    pub name: String,
    pub init: Value,
    pub picks: Vec<Pick>,
    /// `static state`: one copy per map, held at this path ([`static_path`]); every instance
    /// carries the same initial value.
    pub static_at: Option<Path>,
}

/// Where a component type's `static` members live (LANGUAGE.md §5, "Static members"):
/// `static/<component>` (`static/<component>#2` for a second component of that name in
/// another file). `static` is a keyword, so no map is named that and no instance path can
/// start with it.
pub fn static_path(ck: &Checked, c: CompId) -> Path {
    let name = &ck.env.comp(c).name;
    let before = ck.env.comps[..c.0 as usize]
        .iter()
        .filter(|x| x.name == *name && x.origin == crate::check::Origin::User)
        .count();
    let seg = if before == 0 {
        name.clone()
    } else {
        format!("{name}#{}", before + 1)
    };
    Path(vec!["static".into(), seg])
}

/// One node of the expanded tree.
#[derive(Clone, PartialEq, Debug)]
pub struct Instance {
    pub path: Path,
    pub kind: Kind,
    /// The tag as written (`lamp.wayshrine`, `item:lantern`), for display.
    pub tag: String,
    /// The element (or text, or `{% if %}`) in the source.
    pub span: Span,
    /// The component instance (or map/test root) whose markup wrote this node: its `ref`s
    /// and handlers belong there, and its events bubble through there.
    pub owner: Path,
    pub ref_name: Option<String>,
    pub id: Option<String>,
    /// The param of the parent this child fills (`slot="head"`), for native and vanilla
    /// parents. Children of components are placed by the component instead.
    pub slot: Option<String>,
    /// Params (in declaration order), placements, layout, style and the properties set here.
    pub attrs: Vec<Attr>,
    /// Every property in effect here (including inherited ones and declared defaults).
    pub props: Props,
    pub handlers: Vec<HandlerBinding>,
    pub states: Vec<StateInit>,
    /// Each `when` block's value, in member order, evaluated per instance like a reactive
    /// attribute (usually a residual reading state).
    pub whens: Vec<Value>,
    /// What expansion did here, in words (e.g. that a `{% pick %}` chose this node's branch).
    pub note: Option<String>,
    pub children: Vec<Instance>,
    /// For an element with a road of its own: its road's design, the inherited `road` expanded
    /// here ([`ROAD_SEG`]). Not one of the `children`: layout and the terrain read its
    /// `<road_bed>`, and the late phase runs its build and puts it among the children if it
    /// holds anything the game needs.
    pub road: Option<Box<Instance>>,
    /// Items this component instance's scripts give (`player.give(<journal_page n={3}/>)`,
    /// `party.give(lamp_oil)` for an item component), built at compile time in the instance's
    /// scope: the node id of the call's item argument, and the item. Not part of the world
    /// (layout and realize never see them); `crate::script` makes the stacks. Elements a
    /// script spawns (`spawn_near(boss, <murk_shade count={2}/>)`) are here too, under
    /// `<instance>/spawn`: their entities are made at runtime.
    pub script_items: Vec<(crate::syntax::ast::NodeId, Instance)>,
    /// For a component instance: the properties its component's source reads by name, with
    /// their values here (by property name, in declaration order). The id of an
    /// item's instance includes them (docs/SCRIPT.md, "Which instance a stack came from").
    pub read_props: Vec<(String, Value)>,
    /// For a component instance: its source has an `emit`, so where it was placed matters (the id
    /// of an item's instance says it).
    pub emits: bool,
    /// For a component instance: the events of its component's `on` members, each with whether
    /// it is `static`, in member order.
    pub ons: Vec<(String, bool)>,
    /// For a component instance: the events its component passes on with `bubble`.
    pub bubbles: Vec<String>,
}

impl Instance {
    pub fn attr(&self, name: &str) -> Option<&Attr> {
        #[cfg(test)]
        reads::record(&self.kind, name);
        self.attrs.iter().find(|a| a.name == name)
    }

    /// The param of `parent` this child fills (`slot="head"`), for native and vanilla
    /// parents (counted as a read of that param of `parent` in the param audit).
    pub fn slot_in(&self, parent: &Instance) -> Option<&str> {
        #[cfg(test)]
        if let Some(s) = &self.slot {
            reads::record(&parent.kind, s);
        }
        #[cfg(not(test))]
        let _ = parent;
        self.slot.as_deref()
    }

    /// A property in effect here, by name (`gloom`, `palette.wall`).
    pub fn prop(&self, name: &str) -> Option<&PropValue> {
        self.props.values().find(|p| p.name == name)
    }

    /// Whether it has a road of its own: in [`Instance::road`], or among its children if the late phase
    /// moved it there.
    pub fn has_road(&self) -> bool {
        let design = |c: &Instance| {
            c.path.0.len() > self.path.0.len()
                && c.path.0.starts_with(&self.path.0)
                && c.path.0[self.path.0.len()] == ROAD_SEG
        };
        self.road.is_some() || self.children.iter().any(design)
    }

    /// This node and everything below it, depth first.
    pub fn walk(&self) -> Vec<&Instance> {
        let mut out = vec![self];
        for c in &self.children {
            out.extend(c.walk());
        }
        out
    }

    /// The elements placed in this one, in order (`x.children`, plain tree navigation):
    /// its direct children, without text and what sits under a reactive `{% if %}`.
    pub fn placed_children(&self) -> impl Iterator<Item = &Instance> {
        self.children
            .iter()
            .filter(|c| !matches!(c.kind, Kind::Text(_) | Kind::Switch | Kind::Case { .. }))
    }

    /// The node at `path` below (or at) this one.
    pub fn find(&self, path: &Path) -> Option<&Instance> {
        if &self.path == path {
            return Some(self);
        }
        if !path.0.starts_with(&self.path.0) {
            return None;
        }
        let road = self.road.as_deref();
        self.children.iter().chain(road).find_map(|c| c.find(path))
    }
}

/// The result of expansion.
#[derive(Debug)]
pub struct Expansion<'a> {
    pub root: Option<Instance>,
    /// Expansion errors (a `{% for %}` over runtime state, division by zero, caps...).
    pub diagnostics: Vec<Diagnostic>,
    /// Placeholder components left unexpanded, by name, with every path they occur at.
    pub placeholders: BTreeMap<String, Vec<Path>>,
    /// The expander, kept for the rest of the compile: it holds the markup of every element
    /// value in the tree ([`value::Blueprint`]), the shuffle bags, the `static state` inits
    /// and the node cap. Builds, then attachments, then the script continue with it, so a
    /// random expression keeps one bag across every stage (docs/EXPANSION.md, "Randomness").
    pub builder: interp::Builder<'a>,
    /// The initial state of the tree (and of the elements its scripts give or spawn), built
    /// once here: the sink check, the build, layout and script stages all read this one.
    pub initial: crate::reactive::Initial,
}

impl<'a> Expansion<'a> {
    pub fn errors(&self) -> usize {
        self.diagnostics.iter().filter(|d| d.is_error()).count()
    }

    fn finish(root: Option<Instance>, mut ex: markup::Expander<'a>) -> Expansion<'a> {
        let mut diagnostics = std::mem::take(&mut ex.diags);
        let initial = root
            .as_ref()
            .map(crate::reactive::Initial::new)
            .unwrap_or_default();
        if let Some(r) = &root {
            diagnostics.extend(places::check(ex.ck, r, &initial));
            for road in r.walk().iter().filter_map(|n| n.road.as_deref()) {
                for d in places::check(ex.ck, road, &initial) {
                    if !diagnostics
                        .iter()
                        .any(|x| x.message == d.message && x.span == d.span)
                    {
                        diagnostics.push(d);
                    }
                }
            }
        }
        let mut placeholders: BTreeMap<String, Vec<Path>> = BTreeMap::new();
        if let Some(r) = &root {
            for n in r.walk() {
                if let Kind::Placeholder(name) = &n.kind {
                    placeholders
                        .entry(name.clone())
                        .or_default()
                        .push(n.path.clone());
                }
            }
        }
        Expansion {
            root,
            diagnostics,
            placeholders,
            builder: interp::Builder::from_expander(ex),
            initial,
        }
    }
}

/// Expands the map: the one component in the root file whose kind is `Map`. Assumes the
/// program checked without errors (elements the checker rejected are skipped).
pub fn expand_map(checked: &Checked, seed: u64) -> Expansion<'_> {
    let mut ex = markup::Expander::new(checked, seed);
    let root = ex.map_root();
    Expansion::finish(root, ex)
}

/// Expands the world markup of the test named `name` (in any loaded file).
pub fn expand_test<'a>(checked: &'a Checked, name: &str, seed: u64) -> Expansion<'a> {
    let mut ex = markup::Expander::new(checked, seed);
    let root = ex.test_root(name);
    Expansion::finish(root, ex)
}
