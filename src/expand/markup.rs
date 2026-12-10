//! Markup expansion: elements, component instances, slots, styles, properties, templating.
//!
//! Each element is expanded in the environment of whoever wrote it (its author's params, loop
//! variables and properties), at the position where it is *placed* (its path, and the
//! properties flowing into it). For an element written in a component's markup the two
//! coincide; for children passed into a component they differ: `{children}` places the
//! author's elements inside the component, so they inherit the component's properties but keep
//! the author's scope and owner (LANGUAGE.md §6, §9).
//!
//! An element's properties (what flows down to its children): the inherited ones, then each
//! `style={...}` in order (a style's `extends` base first), then the properties written on the
//! element. What an *expression* reads is different: inside a component's markup, a property
//! name means the component's own value where it was placed (lexical per component, like
//! params), so neither inner elements nor their styles change it (docs/EXPANSION.md, Q1).
//!
//! Paths: an element's segment is its `id` or `ref` if it has one, else its name (`name#n` for
//! the n-th sibling of that name). Each `{% for %}` iteration is a level of its own (`i=3`),
//! and so is a `{% pick %}` (`pick`); neither leaves a node in the tree.

use std::collections::BTreeMap;
use std::rc::Rc;

use super::bags::Bags;
use super::eval::{Cx, Env, Forwarded, Frame, Piece, Thunk, Val};
use super::value::{Residual, Value};
use super::{
    Attr, HandlerBinding, Instance, Kind, Path, Pick, PropKey, PropValue, Props, Provenance, Role,
    StateInit,
};
use crate::check::types::{CompId, FnRef, PropId, StyleId, Ty};
use crate::check::{AttrTarget, Checked, NameRef, TagTarget};
use crate::syntax::ast::{self, AttrValue, Item, Member, Node};
use crate::syntax::diag::Diagnostic;
use crate::syntax::source::{FileId, Span};

/// Names the children of one parent: `name` for the first of a name, `name#n` after.
#[derive(Default)]
pub(super) struct Siblings(BTreeMap<String, u32>);

/// The segment of the `n`-th sibling called `name`: `name`, then `name#2`, ...
pub(super) fn nth_name(name: &str, n: u32) -> String {
    match n {
        1 => name.to_string(),
        n => format!("{name}#{n}"),
    }
}

impl Siblings {
    /// As after `n` siblings called `name`.
    pub(super) fn starting(name: &str, n: u32) -> Siblings {
        Siblings(BTreeMap::from([(name.to_string(), n)]))
    }

    /// The segment for the next sibling called `name`: `name`, then `name#2`, ...
    fn next(&mut self, name: &str) -> String {
        nth_name(name, self.nth(name))
    }

    /// Counts one more sibling called `name`; returns how many there are now.
    pub(super) fn nth(&mut self, name: &str) -> u32 {
        let n = self.0.entry(name.to_string()).or_insert(0);
        *n += 1;
        *n
    }
}

/// A param value bound at a component use.
struct Given<'a> {
    val: Val<'a>,
    from: Provenance,
    picks: Vec<Pick>,
    span: Option<Span>,
    /// Where the user wrote it (see [`Frame::srcs`]), when known.
    src: Option<Span>,
}

/// An element-typed param of a native or vanilla element given as an attribute, placed as that
/// slot's child (see [`Expander::slot_attr`]).
struct SlotAttr<'a> {
    slot: String,
    val: Val<'a>,
    span: Span,
    /// Where the value came from, in words, when it wasn't simply written here: the random
    /// alternatives picked, the use that forwarded it.
    note: Option<String>,
}

pub(super) struct Expander<'a> {
    pub ck: &'a Checked,
    /// The map's shuffle bags (every random draw goes through them).
    pub(super) bags: Bags,
    pub diags: Vec<Diagnostic>,
    /// Random draws of the expression being evaluated (taken by whoever records the value).
    pub picks: Vec<Pick>,
    pub(super) count: usize,
    pub(super) depth: usize,
    /// Every property's declared default.
    defaults: Props,
    /// Whether each user function can run at compile time (memo for `interp`).
    pub(super) compile_time_fns: BTreeMap<(CompId, String), bool>,
    /// Nested compile-time function calls (guard).
    pub(super) call_depth: usize,
    /// The building shell an attachment's build is run against (`shell.marks(...)`, `box.at`;
    /// docs/STRUCTURES.md, "Attachments"); `None` in other builds.
    pub(super) shell: Option<std::rc::Rc<super::interp::ShellCx>>,
    /// The roads a road's build draws ([`super::roads`]); `None` in other builds.
    pub(super) roads: Option<Rc<crate::roads::Network>>,
    /// Whether a `build` is running: `chance(...)` and `a~b` with a runtime argument are
    /// errors there (a build's blocks are drawn when the map is compiled).
    pub(super) in_build: bool,
    /// The initial values of `static state`, computed at the type's first instance and
    /// shared by every instance (LANGUAGE.md §5, "Static members").
    pub(super) static_inits: BTreeMap<(CompId, String), StateInit>,
    /// The markup of every kept element value ([`super::value::Blueprint`]), by its id. Kept
    /// as long as the expander (the whole compile), so element values survive in plain
    /// [`Value`]s: properties, attributes, build locals, lists, function results.
    pub(super) blueprints: std::cell::RefCell<Vec<Vec<Rc<Thunk<'a>>>>>,
    /// The instances a running `build` can reach through its refs (`items.children`;
    /// [`super::elements`]): `None` outside a build.
    pub(super) build_tree: Option<Rc<super::elements::BuildTree>>,
    /// While a `build` runs: its frame as the build sees it (runtime values as the look has
    /// them), and as its tree node has it, for the elements it writes ([`super::late`]).
    pub(super) build_frames: Option<(Rc<Frame<'a>>, Rc<Frame<'a>>)>,
    /// The `place` calls of the running `build`, and their names so far.
    pub(super) requests: Vec<super::late::Request>,
    pub(super) late_names: Siblings,
    /// The late elements that were left out (their spot was taken).
    pub(super) dropped: super::late::Dropped,
}

impl<'a> Expander<'a> {
    /// An expander with full bags. One per compile: the build stage, attachments and the
    /// script continue with it ([`super::Expansion::builder`]).
    pub fn new(ck: &'a Checked, seed: u64) -> Expander<'a> {
        let mut ex = Expander {
            ck,
            bags: Bags::new(ck, seed),
            diags: Vec::new(),
            picks: Vec::new(),
            count: 0,
            depth: 0,
            defaults: Rc::new(BTreeMap::new()),
            compile_time_fns: BTreeMap::new(),
            call_depth: 0,
            shell: None,
            roads: None,
            in_build: false,
            static_inits: BTreeMap::new(),
            blueprints: Default::default(),
            build_tree: None,
            build_frames: None,
            requests: Vec::new(),
            late_names: Siblings::default(),
            dropped: Default::default(),
        };
        ex.defaults = ex.property_defaults();
        ex
    }

    pub(super) fn src(&self, span: Span) -> &'a str {
        let text = &self.ck.program.sources.get(span.file).text;
        text.get(span.start as usize..span.end as usize)
            .unwrap_or("")
    }

    pub(super) fn error(&mut self, span: Span, msg: impl Into<String>) {
        self.diags.push(Diagnostic::error(span, msg));
    }

    /// The context of one expression written in `env`'s markup: property names read the
    /// enclosing component instance's properties (`env.frame.props`).
    pub(super) fn cx<'c>(&self, env: &'c Env<'a>) -> Cx<'c, 'a> {
        Cx {
            env,
            props: &env.frame.props,
        }
    }

    pub(super) fn take_picks(&mut self) -> Vec<Pick> {
        std::mem::take(&mut self.picks)
    }

    /// An environment outside any component (style entries, property defaults, the map root),
    /// reading `props`.
    fn bare_env(path: Path, props: Props) -> Env<'a> {
        Env::new(Frame {
            path,
            params: Vec::new(),
            props,
            comp: None,
            rest: Vec::new(),
            srcs: Vec::new(),
            at: None,
            ground: None,
        })
    }

    // ===================== roots =====================

    /// Every declared property's default, in `PropId` order (the order the checker collected
    /// them: files in order, items in order).
    fn property_defaults(&mut self) -> Props {
        let mut map: BTreeMap<PropKey, PropValue> = BTreeMap::new();
        let mut decls: Vec<&'a ast::PropertyDecl> = Vec::new();
        for f in &self.ck.program.files {
            for item in &f.items {
                if let Item::Property(p) = item {
                    decls.push(p);
                }
            }
        }
        let root = Path::default();
        let env = Self::bare_env(root.clone(), Rc::new(BTreeMap::new()));
        for (i, d) in decls.into_iter().enumerate() {
            let name = d.name.text();
            let props: Props = Rc::new(map.clone());
            let cx = Cx {
                env: &env,
                props: &props,
            };
            let value = self.value(&cx, &d.default);
            let picks = self.take_picks();
            map.insert(
                PropKey::Decl(PropId(i as u32)),
                PropValue {
                    name,
                    value,
                    set_at: None,
                    how: Provenance::PropertyDefault,
                    picks,
                },
            );
        }
        Rc::new(map)
    }

    pub fn map_root(&mut self) -> Option<Instance> {
        let root_file = FileId(0);
        let maps: Vec<CompId> = (0..self.ck.env.comps.len())
            .map(|i| CompId(i as u32))
            .filter(|c| {
                let comp = self.ck.env.comp(*c);
                comp.file == root_file
                    && comp.item.is_some()
                    && !self.ck.env.tests.contains(c)
                    && self.ck.env.is_kind(&comp.kind, "Map")
            })
            .collect();
        let path = self.ck.program.sources.get(root_file).path.clone();
        match maps.as_slice() {
            [c] => {
                let comp = self.ck.env.comp(*c);
                let p = Path(vec![comp.name.clone()]);
                let env = Self::bare_env(Path::default(), self.defaults.clone());
                let props = self.defaults.clone();
                Some(self.component(
                    *c,
                    None,
                    comp.span,
                    &env,
                    p,
                    props,
                    BTreeMap::new(),
                    Vec::new(),
                    Vec::new(),
                ))
            }
            [] => {
                self.diags.push(
                    Diagnostic::file_error(path, "no map component in this file")
                        .note("the root file declares the map: a component whose outermost element is `<map>`"),
                );
                None
            }
            many => {
                let names: Vec<String> = many
                    .iter()
                    .map(|c| format!("`{}`", self.ck.env.comp(*c).name))
                    .collect();
                self.diags.push(
                    Diagnostic::file_error(
                        path,
                        format!("more than one map component: {}", names.join(", ")),
                    )
                    .note("a map has exactly one root; make the others areas"),
                );
                None
            }
        }
    }

    pub fn test_root(&mut self, name: &str) -> Option<Instance> {
        let t = self
            .ck
            .env
            .tests
            .iter()
            .copied()
            .find(|t| self.ck.env.comp(*t).name == name)?;
        let comp = self.ck.env.comp(t);
        let Item::Test(decl) = &self.ck.program.files[comp.file.0 as usize].items[comp.item?]
        else {
            return None;
        };
        let path = Path(vec!["test".into()]);
        let props = self.defaults.clone();
        let env = Self::bare_env(path.clone(), props.clone());
        let mut children = Vec::new();
        if let Some(m) = &decl.markup {
            self.node(
                m,
                &env,
                &path,
                &props,
                &mut Siblings::default(),
                &mut children,
            );
        }
        Some(Instance {
            path: path.clone(),
            kind: Kind::Test(name.to_string()),
            tag: "test".into(),
            span: decl.name.span,
            owner: path,
            ref_name: None,
            id: None,
            slot: None,
            attrs: Vec::new(),
            props,
            handlers: Vec::new(),
            states: Vec::new(),
            whens: Vec::new(),
            note: None,
            children,
            road: None,
            script_items: Vec::new(),
            read_props: Vec::new(),
            emits: false,
            ons: Vec::new(),
            bubbles: Vec::new(),
        })
    }

    // ===================== markup nodes =====================

    /// Expands markup pieces into `out`, as children of `parent`.
    #[allow(clippy::too_many_arguments)]
    fn pieces(
        &mut self,
        pieces: &[Piece<'a>],
        env: &Env<'a>,
        parent: &Path,
        props: &Props,
        sibs: &mut Siblings,
        out: &mut Vec<Instance>,
    ) {
        for p in pieces {
            match p {
                Piece::Node(n) => self.node(n, env, parent, props, sibs, out),
                Piece::Elem(e) => {
                    if let Some(i) = self.element(e, env, parent, props, sibs) {
                        out.push(i);
                    }
                }
            }
        }
    }

    fn node(
        &mut self,
        node: &'a Node,
        env: &Env<'a>,
        parent: &Path,
        props: &Props,
        sibs: &mut Siblings,
        out: &mut Vec<Instance>,
    ) {
        match node {
            // Styled text: a text node, like a quoted string.
            Node::Element(e) if crate::syntax::rich::is_text_element(e) => {
                let path = parent.child(sibs.next("text"));
                let cx = self.cx(env);
                let v = self.eval_text(&cx, &e.children);
                self.take_picks();
                out.push(self.leaf(path, Kind::Text(v), "text", e.span, env, props));
            }
            Node::Element(e) => {
                if let Some(i) = self.element(e, env, parent, props, sibs) {
                    out.push(i);
                }
            }
            Node::Text(s) => {
                let path = parent.child(sibs.next("text"));
                let cx = self.cx(env);
                let v = self.eval_str(&cx, s, ast::NodeId(u32::MAX));
                self.take_picks();
                out.push(self.leaf(path, Kind::Text(v), "text", s.span, env, props));
            }
            Node::Expr(x) => {
                let cx = self.cx(env);
                let v = self.eval(&cx, x);
                // A kept element value (a property holding one, a function's result) is placed
                // like an element written here: expanded at this site, with the properties here.
                let v = match self.markup_of(&v) {
                    Some(ts) => Val::Markup(ts),
                    None => v,
                };
                match v {
                    Val::Markup(thunks) => self.thunks(&thunks, parent, props, sibs, out),
                    Val::V(Value::Unknown(_)) => {}
                    // `{if lit {<a/>} else {<b/>}}`: a reactive `{% if %}` around the elements.
                    Val::V(Value::Runtime(r)) if chooses_markup(&r) => {
                        self.markup_choice(&r, x.span, env, parent, props, sibs, out)
                    }
                    // An empty list (a `children: [Prop] = []` default) places nothing.
                    Val::V(Value::List(xs)) if xs.is_empty() => {}
                    Val::V(v) => {
                        let path = parent.child(sibs.next("text"));
                        out.push(self.leaf(path, Kind::Text(v), "text", x.span, env, props));
                    }
                    Val::Styles(_) => self.error(
                        x.span,
                        "a style can't be placed as a child; apply it with `style={...}`",
                    ),
                }
                self.take_picks();
            }
            Node::For(f) => self.for_node(f, env, parent, props, sibs, out),
            Node::If(i) => self.if_node(i, env, parent, props, sibs, out),
            Node::Pick(p) => self.pick_node(p, env, parent, props, sibs, out),
        }
    }

    /// Places markup (`{children}`: the elements of a markup param, an element value).
    pub(super) fn thunks(
        &mut self,
        thunks: &[Rc<Thunk<'a>>],
        parent: &Path,
        props: &Props,
        sibs: &mut Siblings,
        out: &mut Vec<Instance>,
    ) {
        for t in thunks {
            let start = out.len();
            self.pieces(&t.pieces, &t.env, parent, props, sibs, out);
            if t.from_slot {
                for i in &mut out[start..] {
                    set_slot(i, None);
                }
            }
        }
    }

    /// Places a choice between elements made by runtime conditions (`if lit {<a/>} else
    /// {<b/>}`; see [`chooses_markup`]): what an `{% if %}` with the same conditions and
    /// elements gives ([`Self::if_node`]).
    #[allow(clippy::too_many_arguments)]
    fn markup_choice(
        &mut self,
        r: &Residual,
        span: Span,
        env: &Env<'a>,
        parent: &Path,
        props: &Props,
        sibs: &mut Siblings,
        out: &mut Vec<Instance>,
    ) {
        let mut cases: Vec<(Option<Value>, &Residual)> = Vec::new();
        let mut last = bare(r);
        while let Residual::If(c, a, b) = last {
            cases.push((Some(Value::Runtime(Rc::new((**c).clone()))), a));
            last = bare(b);
        }
        if cases.is_empty() {
            if let Residual::Const(v) = last
                && let Some(ts) = self.markup_of(&Val::V(v.clone()))
            {
                self.thunks(&ts, parent, props, sibs, out);
            }
            return;
        }
        // `none` as the last alternative: no `{% else %}`.
        if !matches!(last, Residual::Const(Value::None | Value::Unknown(_))) {
            cases.push((None, last));
        }
        let path = parent.child(sibs.next("if"));
        let sw = self.switch(path, cases, span, env, props, |ex, a, path, sibs, kids| {
            ex.markup_choice(a, span, env, path, props, sibs, kids)
        });
        out.push(sw);
    }

    /// A reactive [`Kind::Switch`] at `path`: one [`Kind::Case`] per case (`None`: the
    /// `else`), its content placed by `place`.
    fn switch<T>(
        &mut self,
        path: Path,
        cases: Vec<(Option<Value>, T)>,
        span: Span,
        env: &Env<'a>,
        props: &Props,
        mut place: impl FnMut(&mut Self, T, &Path, &mut Siblings, &mut Vec<Instance>),
    ) -> Instance {
        let mut children = Vec::new();
        let mut n_cond = 0;
        for (cond, body) in cases {
            let seg = match &cond {
                Some(_) => {
                    n_cond += 1;
                    format!("case{n_cond}")
                }
                None => "else".to_string(),
            };
            let cpath = path.child(seg);
            let mut kids = Vec::new();
            place(self, body, &cpath, &mut Siblings::default(), &mut kids);
            let mut c = self.leaf(cpath, Kind::Case { cond }, "case", span, env, props);
            c.children = kids;
            children.push(c);
        }
        let mut sw = self.leaf(path, Kind::Switch, "if", span, env, props);
        sw.children = children;
        sw
    }

    /// Whether param `name` of a native or vanilla element holds an element (an entity's
    /// `head`, a trade's `cost`), so an attribute and a `slot=` child give it alike.
    fn is_slot_param(&self, target: &TagTarget, name: &str) -> bool {
        match target {
            TagTarget::Native(c) | TagTarget::Vanilla { sig: c, .. } => {
                self.ck.env.comp(*c).holds_element(name)
            }
            _ => false,
        }
    }

    /// Places `head={<iron_helmet/>}` as the child `<iron_helmet slot="head"/>` (user,
    /// 2026-12-01: syntax sugar for each other), and a runtime `if` between elements as an
    /// `{% if %}` around slot children. `none` places nothing.
    #[allow(clippy::too_many_arguments)]
    fn slot_attr(
        &mut self,
        a: SlotAttr<'a>,
        tag: &str,
        env: &Env<'a>,
        parent: &Path,
        props: &Props,
        sibs: &mut Siblings,
        out: &mut Vec<Instance>,
    ) {
        let start = out.len();
        let slot = &a.slot;
        if let Some(ts) = self.markup_of(&a.val) {
            self.thunks(&ts, parent, props, sibs, out);
        } else if let Val::V(Value::Runtime(r)) = &a.val {
            if chooses_markup(r) {
                self.markup_choice(r, a.span, env, parent, props, sibs, out);
            } else {
                self.diags.push(
                    Diagnostic::error(
                        a.span,
                        format!("`<{tag}>`'s `{slot}` can follow runtime state only by choosing between elements known when the map is compiled; this value is computed at runtime"),
                    )
                    .note(format!("it reads {}", reads_text(r)))
                    .note(format!("choose with `if` in the markup: `{slot}={{if lit {{<torch/>}} else {{<stick/>}}}}`, or an `{{% if %}}` around `slot=\"{slot}\"` children")),
                );
            }
        }
        for i in &mut out[start..] {
            set_slot(i, Some(slot));
            if let Some(n) = &a.note {
                i.note = Some(match i.note.take() {
                    Some(old) => format!("{n}; {old}"),
                    None => n.clone(),
                });
            }
        }
    }

    fn leaf(
        &mut self,
        path: Path,
        kind: Kind,
        tag: &str,
        span: Span,
        env: &Env<'a>,
        props: &Props,
    ) -> Instance {
        self.count += 1;
        Instance {
            path,
            kind,
            tag: tag.to_string(),
            span,
            owner: env.frame.path.clone(),
            ref_name: None,
            id: None,
            slot: None,
            attrs: Vec::new(),
            props: props.clone(),
            handlers: Vec::new(),
            states: Vec::new(),
            whens: Vec::new(),
            note: None,
            children: Vec::new(),
            road: None,
            script_items: Vec::new(),
            read_props: Vec::new(),
            emits: false,
            ons: Vec::new(),
            bubbles: Vec::new(),
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn for_node(
        &mut self,
        f: &'a ast::ForNode,
        env: &Env<'a>,
        parent: &Path,
        props: &Props,
        sibs: &mut Siblings,
        out: &mut Vec<Instance>,
    ) {
        let Some((items, is_range)) = self.loop_items(f, env) else {
            return;
        };
        // Each iteration is a path level of its own (`i=3`; `i#2=3` for the second loop over
        // `i` among the same siblings), so adding iterations or siblings after the loop never
        // renames what an iteration holds.
        let var = &f.var.name;
        let seg = match sibs.nth(&format!("%for {var}")) {
            1 => var.to_string(),
            k => format!("{var}#{k}"),
        };
        for (i, item) in items.into_iter().enumerate() {
            // A range loop names the iteration by its value (`i=2` in `2..=floors`), a list
            // loop by its index.
            let key = match (&item, is_range) {
                (Value::Int(n), true) => n.to_string(),
                _ => i.to_string(),
            };
            let ipath = parent.child(format!("{seg}={key}"));
            let env2 = env.with_local(var, Val::V(item));
            let mut isibs = Siblings::default();
            for n in &f.body {
                self.node(n, &env2, &ipath, props, &mut isibs, out);
            }
        }
    }

    /// What a `{% for %}` runs over, and whether it is a range: the values of a range or a
    /// list, or one blueprint per element of markup (`{% for x in children %}`; the templating
    /// in it decided now, [`Expander::elements`]). `None` after an error, or for a placeholder.
    pub(super) fn loop_items(
        &mut self,
        f: &'a ast::ForNode,
        env: &Env<'a>,
    ) -> Option<(Vec<Value>, bool)> {
        let cx = self.cx(env);
        let v = self.eval(&cx, &f.iter);
        self.take_picks();
        if let Some(ts) = self.markup_of(&v) {
            let els = self.elements(&ts);
            let items = els
                .iter()
                .map(|t| Value::Markup(self.keep(std::slice::from_ref(t))));
            return Some((items.collect(), false));
        }
        let iter = self.val_to_value(&v);
        let is_range = matches!(iter, Value::Range { .. });
        let items: Vec<Value> = match iter {
            Value::Range { lo, hi, inclusive } => {
                let hi = if inclusive {
                    i64::from(hi) + 1
                } else {
                    i64::from(hi)
                };
                let n = (hi - i64::from(lo)).max(0) as usize;
                let max_loop = crate::limits::get(crate::limits::LOOP);
                if n > max_loop {
                    self.error(
                        f.iter.span,
                        format!(
                            "this `{{% for %}}` would run {n} times; at most {max_loop} are allowed"
                        ),
                    );
                    return None;
                }
                (0..n).map(|i| Value::Int(lo + i as i32)).collect()
            }
            Value::List(xs) => xs,
            Value::Runtime(r) => {
                self.diags.push(
                    Diagnostic::error(f.iter.span, "`{% for %}` runs at compile time, but this range depends on runtime state")
                        .note(format!("it reads {}", reads_text(&r)))
                        .note("make the count a param or a random range (`0..3~5`); to show or hide content at runtime, use `{% if %}`"),
                );
                return None;
            }
            // A placeholder: nothing is known to loop over.
            _ => return None,
        };
        let max_loop = crate::limits::get(crate::limits::LOOP);
        if items.len() > max_loop {
            self.error(
                f.iter.span,
                format!(
                    "this `{{% for %}}` would run {} times; at most {max_loop} are allowed",
                    items.len()
                ),
            );
            return None;
        }
        Some((items, is_range))
    }

    /// `{% pick %}`: one branch, chosen by weight, keyed by the pick's path. The pick is a path
    /// level (`pick`) but no node: the chosen branch's nodes go to the parent, each with a note
    /// saying where it was picked.
    #[allow(clippy::too_many_arguments)]
    fn pick_node(
        &mut self,
        p: &'a ast::PickNode,
        env: &Env<'a>,
        parent: &Path,
        props: &Props,
        sibs: &mut Siblings,
        out: &mut Vec<Instance>,
    ) {
        let ppath = parent.child(sibs.next("pick"));
        let total: u64 = p.branches.iter().map(|b| u64::from(b.weight)).sum();
        if total == 0 {
            return;
        }
        let weights: Vec<u32> = p.branches.iter().map(|b| b.weight).collect();
        let chosen = self.bags.pick(p.span.file, p.id, &weights);
        let start = out.len();
        let mut psibs = Siblings::default();
        for n in &p.branches[chosen].body {
            self.node(n, env, &ppath, props, &mut psibs, out);
        }
        let weights = if p.branches.iter().all(|b| b.weight == 1) {
            String::new()
        } else {
            format!(", weight {} of {total}", p.branches[chosen].weight)
        };
        let note = format!(
            "from `{{% pick %}}` at {}: branch {} of {}{weights}",
            super::explain::location(&self.ck.program.sources, p.span),
            chosen + 1,
            p.branches.len()
        );
        for inst in &mut out[start..] {
            inst.note = Some(match inst.note.take() {
                Some(old) => format!("{note}; {old}"),
                None => note.clone(),
            });
        }
    }

    /// `{% if %}`: compile-time conditions pick a branch; from the first runtime condition on,
    /// the remaining branches become one reactive [`Kind::Switch`].
    #[allow(clippy::too_many_arguments)]
    fn if_node(
        &mut self,
        node: &'a ast::IfNode,
        env: &Env<'a>,
        parent: &Path,
        props: &Props,
        sibs: &mut Siblings,
        out: &mut Vec<Instance>,
    ) {
        let seg = sibs.next("if");
        let mut cases: Vec<(Option<Value>, &'a [Node])> = Vec::new();
        let mut decided: Option<&'a [Node]> = None;
        for (cond, body) in &node.branches {
            let cx = self.cx(env);
            let v = self.value(&cx, cond);
            self.take_picks();
            match v {
                Value::Bool(true) => {
                    decided = Some(body);
                    break;
                }
                Value::Bool(false) => {}
                v @ Value::Runtime(_) => cases.push((Some(v), body)),
                // Unknown (a placeholder): neither branch is known to be meant.
                _ => {}
            }
        }
        let fallback: Option<&'a [Node]> = match decided {
            Some(b) => Some(b),
            None => node.else_body.as_deref(),
        };
        if cases.is_empty() {
            if let Some(body) = fallback {
                for n in body {
                    self.node(n, env, parent, props, sibs, out);
                }
            }
            return;
        }
        if let Some(body) = fallback {
            cases.push((None, body));
        }
        let path = parent.child(seg);
        let sw = self.switch(
            path,
            cases,
            node.span,
            env,
            props,
            |ex, body, path, sibs, kids| {
                for n in body {
                    ex.node(n, env, path, props, sibs, kids);
                }
            },
        );
        out.push(sw);
    }

    // ===================== elements =====================

    pub(super) fn element(
        &mut self,
        el: &'a ast::Element,
        env: &Env<'a>,
        parent: &Path,
        props: &Props,
        sibs: &mut Siblings,
    ) -> Option<Instance> {
        let file = el.span.file;
        let info = self.ck.table(file).elements.get(&el.id)?.clone();
        let name = match &info.target {
            TagTarget::Component(c) | TagTarget::Native(c) => self.ck.env.comp(*c).name.clone(),
            TagTarget::Vanilla { id, .. } => id.clone(),
            TagTarget::Placeholder(n) => n.clone(),
            TagTarget::Error => return None,
        };
        let max_instances = crate::limits::get(crate::limits::INSTANCES);
        if self.count >= max_instances {
            if self.count == max_instances {
                self.count += 1;
                self.error(
                    el.span,
                    format!("the map expands to more than {max_instances} elements; stopping here"),
                );
            }
            return None;
        }
        let path = parent.child(sibs.next(&self.segment_name(el)?));
        let placeholder = matches!(info.target, TagTarget::Placeholder(_));

        // Attributes, evaluated in the author's environment (its component's properties).
        let mut attrs: Vec<Attr> = Vec::new();
        let mut given: BTreeMap<String, Given<'a>> = BTreeMap::new();
        let mut set: Vec<(PropKey, String, Value, Vec<Pick>, Span)> = Vec::new();
        let mut styles: Vec<StyleId> = Vec::new();
        let (mut ref_name, mut id, mut slot) = (None, None, None);
        let mut handlers = Vec::new();
        // Attributes for the `..rest` of the component this element is a use of.
        let mut fwd: Vec<Forwarded<'a>> = Vec::new();
        // Attributes filling an element-typed param of a native element: slot children.
        let mut slotted: Vec<SlotAttr<'a>> = Vec::new();
        for a in &el.attrs {
            let Some(target) = self.ck.table(file).attrs.get(&a.id).cloned() else {
                continue;
            };
            let aname = a.name.text();
            match target {
                AttrTarget::Ref(r) => ref_name = Some(r),
                AttrTarget::Id(i) => id = Some(i),
                AttrTarget::Slot(s) => slot = Some(s),
                AttrTarget::Handler(event) => {
                    let target = self.ck.table(file).handlers.get(&a.id).map(|h| &h.func);
                    let func = match target {
                        Some(FnRef::User(_, n)) => n.clone(),
                        Some(FnRef::Native(f)) => self.ck.env.native_fns[f.0 as usize].name.clone(),
                        _ => self.src(a.span).to_string(),
                    };
                    let is_static = match target {
                        Some(FnRef::User(c, n)) => {
                            self.ck.env.comp(*c).fns.get(n).is_some_and(|f| f.is_static)
                        }
                        _ => false,
                    };
                    handlers.push(HandlerBinding {
                        event,
                        func,
                        is_static,
                        owner: env.frame.path.clone(),
                        span: a.span,
                    });
                }
                AttrTarget::Style => {
                    let (v, _) = self.attr_val(a, env);
                    match v {
                        Val::Styles(s) => {
                            styles.extend(s.iter().copied());
                            attrs.push(Attr {
                                name: aname,
                                role: Role::Style,
                                value: self.val_to_value(&Val::Styles(s)),
                                from: Provenance::Written,
                                picks: self.take_picks(),
                                span: Some(a.span),
                            });
                        }
                        Val::V(Value::Runtime(r)) => {
                            self.take_picks();
                            self.runtime_error(a.span, "`style`", &r);
                        }
                        _ => {
                            self.take_picks();
                        }
                    }
                }
                AttrTarget::Param(_) | AttrTarget::Placement(_) => {
                    let (v, span) = self.attr_val(a, env);
                    let picks = self.take_picks();
                    let role = match target {
                        AttrTarget::Param(_) => Role::Param,
                        _ => Role::Placement,
                    };
                    if role == Role::Param && matches!(info.target, TagTarget::Component(_)) {
                        let src = self.user_src(a, env).or(Some(span));
                        given.insert(
                            aname,
                            Given {
                                val: v,
                                from: Provenance::Written,
                                picks,
                                span: Some(span),
                                src,
                            },
                        );
                    } else if role == Role::Param && self.is_slot_param(&info.target, &aname) {
                        slotted.push(SlotAttr {
                            slot: aname,
                            val: v,
                            span,
                            note: picks_note(&picks),
                        });
                    } else {
                        attrs.push(Attr {
                            name: aname,
                            role,
                            value: self.val_to_value(&v),
                            from: Provenance::Written,
                            picks,
                            span: Some(span),
                        });
                    }
                }
                AttrTarget::Forwarded(_) => {
                    let (val, span) = self.attr_val(a, env);
                    let picks = self.take_picks();
                    fwd.push(Forwarded {
                        name: aname,
                        val,
                        from: Provenance::Forwarded {
                            from: name.clone(),
                            at: super::explain::location(&self.ck.program.sources, a.span),
                        },
                        picks,
                        span,
                    });
                }
                AttrTarget::Property(p) => {
                    let (v, span) = self.attr_val(a, env);
                    let picks = self.take_picks();
                    let pname = self.ck.env.props[p.0 as usize].name.clone();
                    set.push((PropKey::Decl(p), pname, self.val_to_value(&v), picks, span));
                }
                AttrTarget::Placeholder(n) => {
                    let (v, span) = self.attr_val(a, env);
                    let picks = self.take_picks();
                    let value = self.val_to_value(&v);
                    if placeholder {
                        attrs.push(Attr {
                            name: n,
                            role: Role::Placeholder,
                            value,
                            from: Provenance::Written,
                            picks,
                            span: Some(span),
                        });
                    } else {
                        // An undefined property on a known element: inherited by name.
                        set.push((PropKey::Placeholder(n.clone()), n, value, picks, span));
                    }
                }
            }
        }

        // `{..rest}`: what the enclosing component's use forwarded is set here, as params
        // (or, for a component with a `..rest` of its own, forwarded on).
        if !el.spreads.is_empty() {
            for f in env.frame.rest.iter().cloned() {
                match &info.target {
                    TagTarget::Component(d) => {
                        let dc = self.ck.env.comp(*d);
                        if dc.param(&f.name).is_some() || dc.rest.is_none() {
                            given.insert(
                                f.name,
                                Given {
                                    val: f.val,
                                    from: f.from,
                                    picks: f.picks,
                                    span: Some(f.span),
                                    src: Some(f.span),
                                },
                            );
                        } else {
                            fwd.push(f);
                        }
                    }
                    target if self.is_slot_param(target, &f.name) => {
                        let notes: Vec<String> = match &f.from {
                            Provenance::Forwarded { from, at } => {
                                vec![format!("forwarded from <{from}> at {at}")]
                            }
                            _ => Vec::new(),
                        };
                        let notes: Vec<String> =
                            notes.into_iter().chain(picks_note(&f.picks)).collect();
                        slotted.push(SlotAttr {
                            slot: f.name,
                            val: f.val,
                            span: f.span,
                            note: (!notes.is_empty()).then(|| notes.join("; ")),
                        });
                    }
                    target => {
                        let role = match target {
                            TagTarget::Placeholder(_) => Role::Placeholder,
                            _ => Role::Param,
                        };
                        attrs.push(Attr {
                            name: f.name,
                            role,
                            value: self.val_to_value(&f.val),
                            from: f.from,
                            picks: f.picks,
                            span: Some(f.span),
                        });
                    }
                }
            }
        }

        // This element's properties: inherited, then styles in order, then its own.
        let mut map: Option<BTreeMap<PropKey, PropValue>> = None;
        let mut prop_attrs: BTreeMap<String, Attr> = BTreeMap::new();
        for s in &styles {
            let entries = self.style_entries(*s, env);
            let style = self.ck.env.styles[s.0 as usize].name.clone();
            for (key, pname, value, declared_in, picks, span) in entries {
                let how = Provenance::Style {
                    style: style.clone(),
                    declared_in,
                };
                prop_attrs.insert(
                    pname.clone(),
                    Attr {
                        name: pname.clone(),
                        role: prop_role(&key),
                        value: value.clone(),
                        from: how.clone(),
                        picks: picks.clone(),
                        span: Some(span),
                    },
                );
                map.get_or_insert_with(|| (**props).clone()).insert(
                    key,
                    PropValue {
                        name: pname,
                        value,
                        set_at: Some(path.clone()),
                        how,
                        picks,
                    },
                );
            }
        }
        for (key, pname, value, picks, span) in set {
            prop_attrs.insert(
                pname.clone(),
                Attr {
                    name: pname.clone(),
                    role: prop_role(&key),
                    value: value.clone(),
                    from: Provenance::Written,
                    picks: picks.clone(),
                    span: Some(span),
                },
            );
            map.get_or_insert_with(|| (**props).clone()).insert(
                key,
                PropValue {
                    name: pname,
                    value,
                    set_at: Some(path.clone()),
                    how: Provenance::Written,
                    picks,
                },
            );
        }
        let here: Props = match map {
            Some(m) => Rc::new(m),
            None => props.clone(),
        };

        let mut inst = match &info.target {
            TagTarget::Component(c) => self.component(
                *c,
                Some(el),
                el.name.span,
                env,
                path,
                here.clone(),
                given,
                attrs,
                fwd,
            ),
            _ => {
                let kind = match &info.target {
                    TagTarget::Native(_) => Kind::Native(name.clone()),
                    TagTarget::Vanilla { registry, id, .. } => Kind::Vanilla {
                        registry: *registry,
                        id: id.clone(),
                    },
                    _ => Kind::Placeholder(name.clone()),
                };
                let mut kids = Vec::new();
                let mut csibs = Siblings::default();
                let tag = el.name.text();
                for a in slotted {
                    self.slot_attr(a, &tag, env, &path, &here, &mut csibs, &mut kids);
                }
                for n in &el.children {
                    self.node(n, env, &path, &here, &mut csibs, &mut kids);
                }
                join_text(&mut kids);
                let mut inst = self.leaf(path, kind, &el.name.text(), el.name.span, env, &here);
                inst.attrs = attrs;
                inst.children = kids;
                if super::roads::has_road(&inst) {
                    inst.road = self.road_of(&inst.path, &here, el.name.span);
                }
                inst
            }
        };
        inst.attrs.extend(prop_attrs.into_values());
        inst.tag = el.name.text();
        inst.owner = env.frame.path.clone();
        inst.ref_name = ref_name;
        inst.id = id;
        inst.slot = slot;
        inst.handlers = handlers;
        Some(inst)
    }

    /// An element's path segment: its `id` or `ref` if it has one (stable when siblings
    /// move), else its name. They share one counter, so two siblings never get one path.
    pub(super) fn segment_name(&self, el: &ast::Element) -> Option<String> {
        let tab = self.ck.table(el.span.file);
        let named = |id: bool| {
            el.attrs.iter().find_map(|a| match tab.attrs.get(&a.id) {
                Some(AttrTarget::Id(i)) if id => Some(i.clone()),
                Some(AttrTarget::Ref(r)) if !id => Some(r.clone()),
                _ => None,
            })
        };
        named(true)
            .or_else(|| named(false))
            .or_else(|| match &tab.elements.get(&el.id)?.target {
                TagTarget::Component(c) | TagTarget::Native(c) => {
                    Some(self.ck.env.comp(*c).name.clone())
                }
                TagTarget::Vanilla { id, .. } => Some(id.clone()),
                TagTarget::Placeholder(n) => Some(n.clone()),
                TagTarget::Error => None,
            })
    }

    /// An attribute's value: `"text"` (adapted as the checker decided), `{expr}`, or a bare
    /// flag (`true`). Returns the value and its span.
    fn attr_val(&mut self, a: &'a ast::Attr, env: &Env<'a>) -> (Val<'a>, Span) {
        match &a.value {
            AttrValue::Str(s) => {
                let cx = self.cx(env);
                (Val::V(self.eval_str(&cx, s, a.id)), s.span)
            }
            AttrValue::Expr(e) => {
                let cx = self.cx(env);
                (self.eval(&cx, e), e.span)
            }
            AttrValue::Flag => (Val::V(Value::Bool(true)), a.span),
        }
    }

    /// Where the user wrote an attribute's value, when it only passes on a param of the
    /// component writing it (`<record title={title}>`): that param's source (see
    /// [`Frame::srcs`]).
    fn user_src(&self, a: &'a ast::Attr, env: &Env<'a>) -> Option<Span> {
        let AttrValue::Expr(e) = &a.value else {
            return None;
        };
        let mut e = e;
        while let ast::ExprKind::Paren(x) = &e.kind {
            e = x;
        }
        match self.ck.table(e.span.file).names.get(&e.id) {
            Some(NameRef::Param(_, n)) if matches!(e.kind, ast::ExprKind::Name(_)) => {
                env.frame.srcs.iter().find(|(p, _)| p == n).map(|(_, s)| *s)
            }
            _ => None,
        }
    }

    fn runtime_error(&mut self, span: Span, what: &str, r: &Residual) {
        self.diags.push(
            Diagnostic::error(
                span,
                format!("{what} is fixed at compile time, but this value depends on runtime state"),
            )
            .note(format!("it reads {}", reads_text(r)))
            .note("only attributes, properties and `{% if %}` can be reactive"),
        );
    }

    /// The entries a style sets, its `extends` chain first (later entries win when applied
    /// in order). Each: key, property name, value, the style declaring it, picks, span.
    #[allow(clippy::type_complexity)]
    fn style_entries(
        &mut self,
        s: StyleId,
        env: &Env<'a>,
    ) -> Vec<(PropKey, String, Value, String, Vec<Pick>, Span)> {
        // The chain, base first.
        let mut chain: Vec<StyleId> = vec![s];
        let mut cur = s;
        let max_extends = crate::limits::get(crate::limits::EXTENDS);
        loop {
            let info = &self.ck.env.styles[cur.0 as usize];
            let Item::Style(decl) = &self.ck.program.files[info.file.0 as usize].items[info.item]
            else {
                break;
            };
            match self.ck.table(info.file).names.get(&decl.id) {
                Some(NameRef::Style(b)) if !chain.contains(b) && chain.len() > max_extends => {
                    // Past the limit: a warning (once per style) and the rest left out.
                    let info = &self.ck.env.styles[s.0 as usize];
                    let msg = format!(
                        "style `{}` extends more than {max_extends} styles in a row; the rest are left out",
                        info.name
                    );
                    if !self.diags.iter().any(|d| d.message == msg) {
                        let span = info.span;
                        self.diags.push(
                            Diagnostic::warning(span, msg)
                                .note(crate::limits::note(crate::limits::EXTENDS)),
                        );
                    }
                    break;
                }
                Some(NameRef::Style(b)) if !chain.contains(b) => {
                    chain.push(*b);
                    cur = *b;
                }
                _ => break,
            }
        }
        chain.reverse();
        let mut out = Vec::new();
        for st in chain {
            let info = &self.ck.env.styles[st.0 as usize];
            let sname = info.name.clone();
            let Item::Style(decl) = &self.ck.program.files[info.file.0 as usize].items[info.item]
            else {
                continue;
            };
            // A style entry reads the properties of the component whose markup applies it.
            let senv = Self::bare_env(env.frame.path.clone(), env.frame.props.clone());
            for e in &decl.entries {
                let key_text = e.key.text();
                let key = match self.ck.table(info.file).names.get(&e.id) {
                    Some(NameRef::Property(p)) => PropKey::Decl(*p),
                    _ => PropKey::Placeholder(key_text.clone()),
                };
                let cx = self.cx(&senv);
                let v = self.value(&cx, &e.value);
                let picks = self.take_picks();
                out.push((key, key_text, v, sname.clone(), picks, e.value.span));
            }
        }
        out
    }

    // ===================== component instances =====================

    /// Instantiates component `c` at `path`. `el` is the use (`None` for the map root);
    /// `env` is its author's environment; `props` the properties at the instance (inherited
    /// plus those set on the use); `given` the params written as attributes; `rest` the
    /// attributes its `..rest` forwards.
    #[allow(clippy::too_many_arguments)]
    fn component(
        &mut self,
        c: CompId,
        el: Option<&'a ast::Element>,
        span: Span,
        env: &Env<'a>,
        path: Path,
        props: Props,
        mut given: BTreeMap<String, Given<'a>>,
        mut attrs: Vec<Attr>,
        rest: Vec<Forwarded<'a>>,
    ) -> Instance {
        let comp = self.ck.env.comp(c);
        let decl =
            comp.item.and_then(
                |i| match &self.ck.program.files[comp.file.0 as usize].items[i] {
                    Item::Component(x) => Some(x),
                    _ => None,
                },
            );
        let build_fn = decl.and_then(|d| {
            d.members.iter().find_map(|m| match m {
                Member::Fn(f) if f.name.name == "build" => Some(f),
                _ => None,
            })
        });
        let takes = |t: &str| {
            build_fn.is_some_and(|f| {
                f.params
                    .iter()
                    .any(|p| matches!(&p.ty.kind, ast::TypeKind::Named(n) if n.text() == t))
            })
        };
        let kind = Kind::Component {
            comp: c,
            name: comp.name.clone(),
            build: build_fn.is_some() && !takes("Ground") && !takes("Roads"),
            // `fn build(box: Box, shell: Shell)`: an attachment of a building's shell.
            attachment: takes("Shell"),
            // `fn build(box: Box, ground: Ground)`: run on the finished ground (`crate::late`).
            positioned: takes("Ground"),
            // `fn build(box: Box, roads: Roads)`: draws an area's roads (`crate::roads`).
            roads: takes("Roads"),
        };
        let tag = comp.name.clone();
        let mut inst = self.leaf(path.clone(), kind, &tag, span, env, &props);
        if let Some(reads) = self.ck.table(comp.file).prop_reads.get(&c) {
            inst.read_props = reads
                .iter()
                .filter_map(|p| inst.props.get(&PropKey::Decl(*p)))
                .map(|v| (v.name.clone(), v.value.clone()))
                .collect();
        }
        inst.emits = !comp.emits.is_empty();
        inst.ons = comp
            .ons
            .iter()
            .map(|o| (o.event.clone(), o.is_static))
            .collect();
        inst.bubbles = comp.bubbles.iter().map(|(b, _)| b.clone()).collect();
        let Some(decl) = decl else {
            return inst;
        };

        // Slot children go to their params; the rest are `children`.
        if let Some(el) = el {
            let file = el.span.file;
            let mut slots: BTreeMap<String, Vec<Piece<'a>>> = BTreeMap::new();
            let mut rest: Vec<Piece<'a>> = Vec::new();
            for n in &el.children {
                match n {
                    Node::Element(ce) => match self.ck.table(file).child_slots.get(&ce.id) {
                        Some(s) if s != "children" => {
                            slots.entry(s.clone()).or_default().push(Piece::Elem(ce))
                        }
                        _ => rest.push(Piece::Node(n)),
                    },
                    // An `{% if %}` or `{% pick %}` holding only elements for one slot (the
                    // checker allows at most one per branch) is that param's value.
                    n => match self.template_slot(file, n) {
                        Some(s) => slots.entry(s).or_default().push(Piece::Node(n)),
                        None => rest.push(Piece::Node(n)),
                    },
                }
            }
            for (name, pieces) in slots {
                given.insert(
                    name,
                    Given {
                        val: Val::Markup(vec![Rc::new(Thunk {
                            pieces,
                            env: env.clone(),
                            from_slot: true,
                        })]),
                        from: Provenance::Slot,
                        picks: Vec::new(),
                        span: None,
                        src: None,
                    },
                );
            }
            if !rest.is_empty() && comp.param("children").is_some() {
                let text = matches!(&comp.param("children").map(|p| &p.ty), Some(Ty::Text))
                    || matches!(&comp.param("children").map(|p| &p.ty), Some(Ty::Opt(t)) if **t == Ty::Text);
                let val = if text {
                    Val::V(self.text_children(&rest, env))
                } else {
                    Val::Markup(vec![Rc::new(Thunk {
                        pieces: rest,
                        env: env.clone(),
                        from_slot: false,
                    })])
                };
                given.insert(
                    "children".into(),
                    Given {
                        val,
                        from: Provenance::Children,
                        picks: Vec::new(),
                        span: None,
                        src: None,
                    },
                );
            }
        }

        // Params in declaration order: given, else the default (evaluated in the instance,
        // seeing earlier params and the instance's properties).
        let mut params: Vec<(String, Val<'a>)> = Vec::new();
        let mut srcs: Vec<(String, Span)> = Vec::new();
        let mut param_attrs: Vec<Attr> = Vec::new();
        for (i, p) in comp.params.iter().enumerate() {
            let g = match given.remove(&p.name) {
                Some(g) => g,
                None => match decl.params.get(i).and_then(|d| d.default.as_ref()) {
                    Some(d) => {
                        let fenv = Env::new(Frame {
                            path: path.clone(),
                            params: params.clone(),
                            props: props.clone(),
                            comp: Some(c),
                            rest: Vec::new(),
                            srcs: srcs.clone(),
                            at: Some(span),
                            ground: None,
                        });
                        let cx = self.cx(&fenv);
                        let val = self.eval(&cx, d);
                        Given {
                            val,
                            from: Provenance::Default,
                            picks: self.take_picks(),
                            span: Some(d.span),
                            src: None,
                        }
                    }
                    // Missing (the checker reported it).
                    None => Given {
                        val: Val::V(Value::Unknown("<missing>".into())),
                        from: Provenance::Written,
                        picks: Vec::new(),
                        span: None,
                        src: None,
                    },
                },
            };
            if let Some(s) = g.src {
                srcs.push((p.name.clone(), s));
            }
            let show = !(p.name == "children" && g.from == Provenance::Default);
            if show {
                param_attrs.push(Attr {
                    name: p.name.clone(),
                    role: Role::Param,
                    value: self.val_to_value(&g.val),
                    from: g.from,
                    picks: g.picks,
                    span: g.span,
                });
            }
            params.push((p.name.clone(), g.val));
        }
        // Given but not declared: `count` on an item component.
        for (name, g) in given {
            param_attrs.push(Attr {
                name: name.clone(),
                role: Role::Param,
                value: self.val_to_value(&g.val),
                from: g.from,
                picks: g.picks,
                span: g.span,
            });
            params.push((name, g.val));
        }
        param_attrs.append(&mut attrs);
        inst.attrs = param_attrs;

        // The instance's scope: its params, and its properties as they are where it was
        // placed (what property names in its markup and state initialisers read).
        let cenv = Env::new(Frame {
            path: path.clone(),
            params,
            props: props.clone(),
            comp: Some(c),
            rest,
            srcs,
            at: Some(span),
            ground: None,
        });
        for m in &decl.members {
            if let Member::State(s) = m {
                let key = (c, s.name.name.clone());
                if s.static_kw.is_some()
                    && let Some(init) = self.static_inits.get(&key)
                {
                    inst.states.push(init.clone());
                    continue;
                }
                let cx = self.cx(&cenv);
                let init = self.value(&cx, &s.init);
                let init = StateInit {
                    name: s.name.name.clone(),
                    init,
                    picks: self.take_picks(),
                    static_at: s.static_kw.map(|_| super::static_path(self.ck, c)),
                };
                if init.static_at.is_some() {
                    self.static_inits.insert(key, init.clone());
                }
                inst.states.push(init);
            }
        }
        for m in &decl.members {
            if let Member::When(w) = m {
                let cx = self.cx(&cenv);
                let v = self.value(&cx, &w.cond);
                self.take_picks();
                inst.whens.push(v);
            }
        }
        self.script_items(decl, &cenv, &path, &props, &mut inst);
        if let Some(root) = &decl.markup {
            let max_depth = crate::limits::get(crate::limits::NESTING);
            if self.depth >= max_depth {
                self.diags.push(
                    Diagnostic::error(
                        span,
                        format!("components are nested more than {max_depth} deep here"),
                    )
                    .note("do two components place each other?"),
                );
                return inst;
            }
            self.depth += 1;
            let mut kids = Vec::new();
            self.node(
                root,
                &cenv,
                &path,
                &props,
                &mut Siblings::default(),
                &mut kids,
            );
            self.depth -= 1;
            inst.children = kids;
        }
        inst
    }

    /// The items the instance's functions give (`give(<x/>)`, `give(x)` with an item
    /// component), expanded in the instance's scope (its params and properties) under
    /// `<instance>/give`. A param of the item reading runtime state stays a residual (the
    /// script compiler rejects it).
    /// The one slot a template block among a component use's children fills, when every
    /// element it can yield has that `slot=` and it yields nothing else (docs/CHECKER.md,
    /// "Content model").
    fn template_slot(&self, file: crate::syntax::source::FileId, n: &'a Node) -> Option<String> {
        fn walk(
            ex: &Expander<'_>,
            file: crate::syntax::source::FileId,
            n: &Node,
            out: &mut Option<String>,
        ) -> bool {
            let bodies: Vec<&[Node]> = match n {
                Node::Element(ce) => {
                    return match ex.ck.table(file).child_slots.get(&ce.id) {
                        Some(s) if s != "children" && out.as_ref().is_none_or(|o| o == s) => {
                            *out = Some(s.clone());
                            true
                        }
                        _ => false,
                    };
                }
                Node::If(i) => i
                    .branches
                    .iter()
                    .map(|(_, b)| b.as_slice())
                    .chain(i.else_body.as_deref())
                    .collect(),
                Node::Pick(p) => p.branches.iter().map(|b| b.body.as_slice()).collect(),
                _ => return false,
            };
            bodies
                .iter()
                .all(|b| b.iter().all(|c| walk(ex, file, c, out)))
        }
        if !matches!(n, Node::If(_) | Node::Pick(_)) {
            return None;
        }
        let mut out = None;
        if walk(self, file, n, &mut out) {
            out
        } else {
            None
        }
    }

    fn script_items(
        &mut self,
        decl: &'a ast::Component,
        env: &Env<'a>,
        path: &Path,
        props: &Props,
        inst: &mut Instance,
    ) {
        // `give(x)` items under `<instance>/give`, `spawn_near(at, <x/>)` elements under
        // `<instance>/spawn` (the script compiler spawns their entities).
        for (parent, which) in [
            ("give", give_arg as fn(&str) -> Option<usize>),
            ("spawn", spawn_arg),
        ] {
            let mut found: Vec<(&'a ast::Expr, ast::NodeId)> = Vec::new();
            for m in &decl.members {
                let bodies: Vec<&'a ast::Block> = match m {
                    Member::Fn(f) if f.name.name != "build" => vec![&f.body],
                    Member::On(o) => vec![&o.body],
                    Member::When(w) => vec![&w.body],
                    Member::For(fw) => fw.whens.iter().map(|w| &w.body).collect(),
                    _ => continue,
                };
                for body in bodies {
                    give_args(self.ck, &body.stmts, which, &mut found);
                }
            }
            self.script_elements(found, env, &path.child(parent), props, inst);
        }
    }

    /// Expands the elements (or item components) a script names, for [`Self::script_items`].
    fn script_elements(
        &mut self,
        found: Vec<(&'a ast::Expr, ast::NodeId)>,
        env: &Env<'a>,
        parent: &Path,
        props: &Props,
        inst: &mut Instance,
    ) {
        let parent = parent.clone();
        let mut sibs = Siblings::default();
        for (arg, id) in found {
            let item = match &arg.kind {
                ast::ExprKind::Element(el) => self.element(el, env, &parent, props, &mut sibs),
                ast::ExprKind::Name(_) => match self.ck.table(arg.span.file).names.get(&arg.id) {
                    Some(NameRef::ItemComponent(c)) => {
                        let name = self.ck.env.comp(*c).name.clone();
                        let p = parent.child(sibs.next(&name));
                        Some(self.component(
                            *c,
                            None,
                            arg.span,
                            env,
                            p,
                            props.clone(),
                            BTreeMap::new(),
                            Vec::new(),
                            Vec::new(),
                        ))
                    }
                    _ => None,
                },
                _ => None,
            };
            self.take_picks();
            if let Some(i) = item {
                inst.script_items.push((id, i));
            }
        }
    }

    /// `children: text`: the text and `{value}` children joined, evaluated where written.
    fn text_children(&mut self, pieces: &[Piece<'a>], env: &Env<'a>) -> Value {
        let mut out = Value::Text(String::new());
        for p in pieces {
            let Piece::Node(n) = p else { continue };
            let cx = self.cx(env);
            let v = match n {
                Node::Text(s) => self.eval_str(&cx, s, ast::NodeId(u32::MAX)),
                Node::Expr(x) => self.value(&cx, x),
                Node::Element(e) if crate::syntax::rich::is_text_element(e) => {
                    self.eval_text(&cx, &e.children)
                }
                _ => continue,
            };
            self.take_picks();
            if v.is_runtime() {
                return v;
            }
            out = crate::expand::value::join_text(&out, &printed(v));
        }
        out
    }
}

/// Adjacent text children become one text node, joined with nothing in between (strings are
/// verbatim, so long text is written as adjacent strings). A runtime part makes the joined
/// text runtime. The joined node keeps the first one's path and span.
/// The argument of a built-in `name` that is an item to give (`Party.give`/`Player.give`: the
/// first).
fn give_arg(name: &str) -> Option<usize> {
    matches!(name, "Party.give" | "Player.give").then_some(0)
}

/// The argument of a built-in `name` that is an element to spawn (`spawn_near`: the second).
fn spawn_arg(name: &str) -> Option<usize> {
    (name == "spawn_near").then_some(1)
}

/// The arguments of the built-in calls `which` picks (by name: the argument's position) in
/// `stmts` (any depth), with their node ids.
fn give_args<'a>(
    ck: &Checked,
    stmts: &'a [ast::Stmt],
    which: fn(&str) -> Option<usize>,
    out: &mut Vec<(&'a ast::Expr, ast::NodeId)>,
) {
    use ast::{ExprKind, StmtKind};
    fn expr<'a>(
        ck: &Checked,
        e: &'a ast::Expr,
        which: fn(&str) -> Option<usize>,
        out: &mut Vec<(&'a ast::Expr, ast::NodeId)>,
    ) {
        let mut sub: Vec<&'a ast::Expr> = Vec::new();
        match &e.kind {
            ExprKind::Call(callee, args) => {
                let at = match ck.table(e.span.file).calls.get(&e.id).map(|c| &c.target) {
                    Some(FnRef::Native(f)) => which(&ck.env.native_fns[f.0 as usize].name),
                    _ => None,
                };
                if let Some(a) = at.and_then(|i| args.get(i)) {
                    out.push((&a.value, a.value.id));
                }
                sub.push(callee);
                sub.extend(args.iter().map(|a| &a.value));
            }
            ExprKind::Paren(x)
            | ExprKind::Opt(x)
            | ExprKind::Unary(_, x)
            | ExprKind::Member(x, _) => sub.push(x),
            ExprKind::Binary(_, a, b) => sub.extend([&**a, &**b]),
            ExprKind::If(c, a, b) => sub.extend([&**c, &**a, &**b]),
            _ => {}
        }
        for x in sub {
            expr(ck, x, which, out);
        }
    }
    for s in stmts {
        match &s.kind {
            StmtKind::Let { value: e, .. }
            | StmtKind::Assign { value: e, .. }
            | StmtKind::Return(Some(e))
            | StmtKind::Wait(e)
            | StmtKind::WaitUntil(e)
            | StmtKind::Fork(e)
            | StmtKind::Expr(e) => expr(ck, e, which, out),
            StmtKind::If {
                branches,
                else_body,
            } => {
                for (c, b) in branches {
                    expr(ck, c, which, out);
                    give_args(ck, &b.stmts, which, out);
                }
                if let Some(b) = else_body {
                    give_args(ck, &b.stmts, which, out);
                }
            }
            StmtKind::For { iter, body, .. } => {
                expr(ck, iter, which, out);
                give_args(ck, &body.stmts, which, out);
            }
            StmtKind::While { cond, body } => {
                expr(ck, cond, which, out);
                give_args(ck, &body.stmts, which, out);
            }
            StmtKind::Parallel(b) | StmtKind::Cutscene(b) => give_args(ck, &b.stmts, which, out),
            StmtKind::Choose(opts) => {
                for o in opts {
                    give_args(ck, &o.body.stmts, which, out);
                }
            }
            _ => {}
        }
    }
}

/// `r` without the wrappers that don't change the value: a property it came through, a kept
/// runtime value.
fn bare(r: &Residual) -> &Residual {
    match r {
        Residual::Via { value, .. } => bare(value),
        Residual::Const(Value::Runtime(r)) => bare(r),
        r => r,
    }
}

/// Whether a runtime value is a choice between elements known now (`if lit {<a/>} else
/// {<b/>}`): every alternative is an element or `none`, and at least one is an element.
fn chooses_markup(r: &Residual) -> bool {
    fn is_markup(v: &Value) -> bool {
        match v {
            Value::Markup(_) => true,
            Value::List(xs) => !xs.is_empty() && xs.iter().all(is_markup),
            _ => false,
        }
    }
    fn known(r: &Residual, some: &mut bool) -> bool {
        match bare(r) {
            Residual::If(_, a, b) => known(a, some) && known(b, some),
            Residual::Const(v) => {
                let markup = is_markup(v);
                *some |= markup;
                markup || matches!(v, Value::None | Value::Unknown(_))
            }
            _ => false,
        }
    }
    let mut some = false;
    known(r, &mut some) && some
}

/// Sets the slot of a placed element, or of the elements in each case of a reactive
/// `{% if %}`.
fn set_slot(i: &mut Instance, slot: Option<&str>) {
    if matches!(i.kind, Kind::Switch | Kind::Case { .. }) {
        for c in &mut i.children {
            set_slot(c, slot);
        }
    } else {
        i.slot = slot.map(str::to_string);
    }
}

/// The random expressions an element was picked by, in words.
fn picks_note(picks: &[Pick]) -> Option<String> {
    let v: Vec<String> = picks
        .iter()
        .map(|p| format!("picked from `{}`", p.expr))
        .collect();
    (!v.is_empty()).then(|| v.join(", "))
}

/// A value as text (styled text stays styled).
fn printed(v: Value) -> Value {
    match v {
        Value::Text(_) | Value::Rich(_) => v,
        v => Value::Text(v.to_text()),
    }
}

fn join_text(kids: &mut Vec<Instance>) {
    let mut out: Vec<Instance> = Vec::with_capacity(kids.len());
    for k in kids.drain(..) {
        if let (Some(prev), Kind::Text(b)) = (out.last_mut(), &k.kind)
            && let Kind::Text(a) = &prev.kind
        {
            let joined = match (a, b) {
                (Value::Text(_) | Value::Rich(_), Value::Text(_) | Value::Rich(_)) => {
                    crate::expand::value::join_text(a, b)
                }
                (a, b) => Value::Runtime(Rc::new(Residual::Binary(
                    ast::BinOp::Add,
                    Box::new(a.residual()),
                    Box::new(b.residual()),
                ))),
            };
            prev.kind = Kind::Text(joined);
            continue;
        }
        out.push(k);
    }
    *kids = out;
}

fn prop_role(k: &PropKey) -> Role {
    match k {
        PropKey::Decl(_) => Role::Property,
        PropKey::Placeholder(_) => Role::Placeholder,
    }
}

/// "state `cleansed` of a/b, `#lens.started`".
pub(super) fn reads_text(r: &Residual) -> String {
    let v: Vec<String> = r.reads().iter().map(|x| x.to_string()).collect();
    if v.is_empty() {
        "runtime values".into()
    } else {
        v.join(", ")
    }
}
