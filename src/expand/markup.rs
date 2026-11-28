//! Markup expansion: elements, component instances, slots, styles, properties, templating.
//!
//! Each element is expanded in the environment of whoever wrote it (its author's params and
//! loop variables), at the position where it is *placed* (its path and the properties in
//! effect there). For an element written in a component's markup the two coincide; for
//! children passed into a component they differ: `{children}` places the author's elements
//! inside the component, so they inherit the component's properties but keep the author's
//! scope and owner (LANGUAGE.md §6, §9).
//!
//! An element's properties: the inherited ones, then each `style={...}` in order (a style's
//! `extends` base first), then the properties written on the element. Attribute expressions
//! (and style entries) read the properties *inherited into* the element, not the ones it sets.

use std::collections::BTreeMap;
use std::rc::Rc;

use super::eval::{Cx, Env, Frame, Piece, Thunk, Val};
use super::value::{Residual, Value, collapse_whitespace};
use super::{
    Attr, HandlerBinding, Instance, Kind, Path, Pick, PropKey, PropValue, Props, Provenance, Role,
    StateInit,
};
use crate::check::types::{CompId, FnRef, PropId, StyleId, Ty};
use crate::check::{AttrTarget, Checked, NameRef, TagTarget};
use crate::rng::Rng;
use crate::syntax::ast::{self, AttrValue, Item, Member, Node};
use crate::syntax::diag::Diagnostic;
use crate::syntax::source::{FileId, Span};

/// Most iterations one `{% for %}` may run.
const MAX_LOOP: usize = 10_000;
/// Most nested component instances (a guard against components placing each other).
const MAX_DEPTH: usize = 64;
/// Most nodes in one expansion.
const MAX_INSTANCES: usize = 500_000;
/// Most `extends` links followed from one style.
const MAX_EXTENDS: usize = 32;

/// Names the children of one parent: `name` for the first of a name, `name#n` after.
#[derive(Default)]
pub(super) struct Siblings(BTreeMap<String, u32>);

impl Siblings {
    fn next(&mut self, name: &str) -> String {
        let n = self.0.entry(name.to_string()).or_insert(0);
        *n += 1;
        if *n == 1 {
            name.to_string()
        } else {
            format!("{name}#{n}")
        }
    }
}

/// A param value bound at a component use.
struct Given<'a> {
    val: Val<'a>,
    from: Provenance,
    picks: Vec<Pick>,
    span: Option<Span>,
}

pub(super) struct Expander<'a> {
    pub ck: &'a Checked,
    seed: Rng,
    pub diags: Vec<Diagnostic>,
    /// Random draws of the expression being evaluated (taken by whoever records the value).
    pub picks: Vec<Pick>,
    count: usize,
    depth: usize,
    /// Every property's declared default.
    defaults: Props,
}

impl<'a> Expander<'a> {
    pub fn new(ck: &'a Checked, seed: u64) -> Expander<'a> {
        let mut ex = Expander {
            ck,
            seed: Rng::new(seed),
            diags: Vec::new(),
            picks: Vec::new(),
            count: 0,
            depth: 0,
            defaults: Rc::new(BTreeMap::new()),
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

    /// The stream for `label` at `path`.
    pub(super) fn key(&self, path: &Path, label: &str) -> Rng {
        self.seed.fork_path(path.segments()).fork(label)
    }

    fn cx<'c>(
        &self,
        env: &'c Env<'a>,
        props: &'c Props,
        path: &Path,
        label: &str,
        root: Span,
    ) -> Cx<'c, 'a> {
        Cx {
            env,
            props,
            rng: self.key(path, &format!("{label}{}", env.loop_key)),
            root: root.start,
        }
    }

    fn take_picks(&mut self) -> Vec<Pick> {
        std::mem::take(&mut self.picks)
    }

    /// An environment outside any component (style entries, property defaults, the map root).
    fn bare_env(path: Path) -> Env<'a> {
        Env::new(Frame {
            path,
            params: Vec::new(),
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
        let env = Self::bare_env(root.clone());
        for (i, d) in decls.into_iter().enumerate() {
            let name = d.name.text();
            let props: Props = Rc::new(map.clone());
            let cx = Cx {
                env: &env,
                props: &props,
                rng: self.seed.fork(&format!("property:{name}")),
                root: d.default.span.start,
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
        let map_kind = self.ck.env.kind_id("Map");
        let maps: Vec<CompId> = (0..self.ck.env.comps.len())
            .map(|i| CompId(i as u32))
            .filter(|c| {
                let comp = self.ck.env.comp(*c);
                comp.file == root_file
                    && comp.item.is_some()
                    && !self.ck.env.tests.contains(c)
                    && matches!(&comp.kind, Ty::Elem(e) if Some(e.kind) == map_kind)
            })
            .collect();
        let path = self.ck.program.sources.get(root_file).path.clone();
        match maps.as_slice() {
            [c] => {
                let comp = self.ck.env.comp(*c);
                let p = Path(vec![comp.name.clone()]);
                let env = Self::bare_env(Path::default());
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
        let env = Env::new(Frame {
            path: path.clone(),
            params: Vec::new(),
        });
        let props = self.defaults.clone();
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
            note: None,
            children,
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
            Node::Element(e) => {
                if let Some(i) = self.element(e, env, parent, props, sibs) {
                    out.push(i);
                }
            }
            Node::Text(s) => {
                let path = parent.child(sibs.next("text"));
                let cx = self.cx(env, props, &path, "text", s.span);
                let v = self.eval_str(&cx, s, ast::NodeId(u32::MAX));
                self.take_picks();
                out.push(self.leaf(path, Kind::Text(v), "text", s.span, env, props));
            }
            Node::Expr(x) => {
                let label = sibs.next("{}");
                let cx = self.cx(env, props, parent, &label, x.span);
                match self.eval(&cx, x) {
                    Val::Markup(thunks) => {
                        for t in thunks {
                            let start = out.len();
                            self.pieces(&t.pieces, &t.env, parent, props, sibs, out);
                            if t.from_slot {
                                for i in &mut out[start..] {
                                    i.slot = None;
                                }
                            }
                        }
                    }
                    Val::V(Value::Unknown(_)) => {}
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
            note: None,
            children: Vec::new(),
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
        let label = format!("for {}#{}", f.var.name, sibs.next("%for"));
        let cx = self.cx(env, props, parent, &label, f.iter.span);
        let iter = self.value(&cx, &f.iter);
        self.take_picks();
        let items: Vec<Value> = match iter {
            Value::Range { lo, hi, inclusive } => {
                let hi = if inclusive {
                    i64::from(hi) + 1
                } else {
                    i64::from(hi)
                };
                let n = (hi - i64::from(lo)).max(0) as usize;
                if n > MAX_LOOP {
                    self.error(
                        f.iter.span,
                        format!(
                            "this `{{% for %}}` would run {n} times; at most {MAX_LOOP} are allowed"
                        ),
                    );
                    return;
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
                return;
            }
            // A placeholder: nothing is known to loop over.
            _ => return,
        };
        if items.len() > MAX_LOOP {
            self.error(
                f.iter.span,
                format!(
                    "this `{{% for %}}` would run {} times; at most {MAX_LOOP} are allowed",
                    items.len()
                ),
            );
            return;
        }
        for (i, item) in items.into_iter().enumerate() {
            let env2 = env.with_local(&f.var.name, Val::V(item), i);
            for n in &f.body {
                self.node(n, &env2, parent, props, sibs, out);
            }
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
        for (bi, (cond, body)) in node.branches.iter().enumerate() {
            let cx = self.cx(env, props, parent, &format!("{seg}/{bi}"), cond.span);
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
            let mut csibs = Siblings::default();
            for n in body {
                self.node(n, env, &cpath, props, &mut csibs, &mut kids);
            }
            let mut c = self.leaf(cpath, Kind::Case { cond }, "case", node.span, env, props);
            c.children = kids;
            children.push(c);
        }
        let mut sw = self.leaf(path, Kind::Switch, "if", node.span, env, props);
        sw.children = children;
        out.push(sw);
    }

    // ===================== elements =====================

    fn element(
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
        if self.count >= MAX_INSTANCES {
            if self.count == MAX_INSTANCES {
                self.count += 1;
                self.error(
                    el.span,
                    format!("the map expands to more than {MAX_INSTANCES} elements; stopping here"),
                );
            }
            return None;
        }
        let path = parent.child(sibs.next(&name));
        let placeholder = matches!(info.target, TagTarget::Placeholder(_));

        // Attributes, evaluated with the properties inherited into this element.
        let mut attrs: Vec<Attr> = Vec::new();
        let mut given: BTreeMap<String, Given<'a>> = BTreeMap::new();
        let mut set: Vec<(PropKey, String, Value, Vec<Pick>, Span)> = Vec::new();
        let mut styles: Vec<StyleId> = Vec::new();
        let (mut ref_name, mut id, mut slot) = (None, None, None);
        let mut handlers = Vec::new();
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
                    let func = match self.ck.table(file).handlers.get(&a.id).map(|h| &h.func) {
                        Some(FnRef::User(_, n)) => n.clone(),
                        Some(FnRef::Native(f)) => self.ck.env.native_fns[f.0 as usize].name.clone(),
                        _ => self.src(a.span).to_string(),
                    };
                    handlers.push(HandlerBinding {
                        event,
                        func,
                        owner: env.frame.path.clone(),
                    });
                }
                AttrTarget::Style => {
                    let (v, _) = self.attr_val(a, env, props, &path, &aname);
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
                AttrTarget::Layout | AttrTarget::Param(_) | AttrTarget::Placement(_) => {
                    let (v, span) = self.attr_val(a, env, props, &path, &aname);
                    let picks = self.take_picks();
                    let role = match target {
                        AttrTarget::Layout => Role::Layout,
                        AttrTarget::Param(_) => Role::Param,
                        _ => Role::Placement,
                    };
                    if role == Role::Layout
                        && let Val::V(Value::Runtime(r)) = &v
                    {
                        self.runtime_error(a.span, "`layout`", r);
                        continue;
                    }
                    if role == Role::Param && matches!(info.target, TagTarget::Component(_)) {
                        given.insert(
                            aname,
                            Given {
                                val: v,
                                from: Provenance::Written,
                                picks,
                                span: Some(span),
                            },
                        );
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
                AttrTarget::Property(p) => {
                    let (v, span) = self.attr_val(a, env, props, &path, &aname);
                    let picks = self.take_picks();
                    let pname = self.ck.env.props[p.0 as usize].name.clone();
                    set.push((PropKey::Decl(p), pname, self.val_to_value(&v), picks, span));
                }
                AttrTarget::Placeholder(n) => {
                    let (v, span) = self.attr_val(a, env, props, &path, &aname);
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

        // This element's properties: inherited, then styles in order, then its own.
        let mut map: Option<BTreeMap<PropKey, PropValue>> = None;
        let mut prop_attrs: BTreeMap<String, Attr> = BTreeMap::new();
        for s in &styles {
            let entries = self.style_entries(*s, env, props, &path);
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
                for n in &el.children {
                    self.node(n, env, &path, &here, &mut csibs, &mut kids);
                }
                let mut note = None;
                if kind == Kind::Native("pick".into()) && !kids.is_empty() {
                    let n = kids.len();
                    let i = self.key(&path, "pick").below(n as u64) as usize;
                    let chosen = kids.swap_remove(i);
                    note = Some(format!("picked {} of {n}: <{}>", i + 1, chosen.tag));
                    kids = vec![chosen];
                }
                let mut inst = self.leaf(path, kind, &el.name.text(), el.name.span, env, &here);
                inst.attrs = attrs;
                inst.children = kids;
                inst.note = note;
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

    /// An attribute's value: `"text"` (adapted as the checker decided), `{expr}`, or a bare
    /// flag (`true`). Returns the value and its span.
    fn attr_val(
        &mut self,
        a: &'a ast::Attr,
        env: &Env<'a>,
        props: &Props,
        path: &Path,
        name: &str,
    ) -> (Val<'a>, Span) {
        match &a.value {
            AttrValue::Str(s) => {
                let cx = self.cx(env, props, path, &format!("@{name}"), s.span);
                (Val::V(self.eval_str(&cx, s, a.id)), s.span)
            }
            AttrValue::Expr(e) => {
                let cx = self.cx(env, props, path, &format!("@{name}"), e.span);
                (self.eval(&cx, e), e.span)
            }
            AttrValue::Flag => (Val::V(Value::Bool(true)), a.span),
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
        props: &Props,
        path: &Path,
    ) -> Vec<(PropKey, String, Value, String, Vec<Pick>, Span)> {
        // The chain, base first.
        let mut chain: Vec<StyleId> = vec![s];
        let mut cur = s;
        while chain.len() <= MAX_EXTENDS {
            let info = &self.ck.env.styles[cur.0 as usize];
            let Item::Style(decl) = &self.ck.program.files[info.file.0 as usize].items[info.item]
            else {
                break;
            };
            match self.ck.table(info.file).names.get(&decl.id) {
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
            let senv = Self::bare_env(env.frame.path.clone());
            for e in &decl.entries {
                let key_text = e.key.text();
                let key = match self.ck.table(info.file).names.get(&e.id) {
                    Some(NameRef::Property(p)) => PropKey::Decl(*p),
                    _ => PropKey::Placeholder(key_text.clone()),
                };
                let cx = self.cx(
                    &senv,
                    props,
                    path,
                    &format!("style:{sname}:{key_text}"),
                    e.value.span,
                );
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
    /// plus those set on the use); `given` the params written as attributes.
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
    ) -> Instance {
        let comp = self.ck.env.comp(c);
        let decl =
            comp.item.and_then(
                |i| match &self.ck.program.files[comp.file.0 as usize].items[i] {
                    Item::Component(x) => Some(x),
                    _ => None,
                },
            );
        let kind = Kind::Component {
            comp: c,
            name: comp.name.clone(),
            build: decl.is_some_and(|d| {
                d.members
                    .iter()
                    .any(|m| matches!(m, Member::Fn(f) if f.name.name == "build"))
            }),
        };
        let tag = comp.name.clone();
        let mut inst = self.leaf(path.clone(), kind, &tag, span, env, &props);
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
                    n => {
                        self.nested_slot_check(n, file);
                        rest.push(Piece::Node(n));
                    }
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
                    },
                );
            }
            if !rest.is_empty() && comp.param("children").is_some() {
                let text = matches!(&comp.param("children").map(|p| &p.ty), Some(Ty::Text))
                    || matches!(&comp.param("children").map(|p| &p.ty), Some(Ty::Opt(t)) if **t == Ty::Text);
                let val = if text {
                    Val::V(self.text_children(&rest, env, &props, &path))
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
                    },
                );
            }
        }

        // Params in declaration order: given, else the default (evaluated in the instance,
        // seeing earlier params and the instance's properties).
        let mut params: Vec<(String, Val<'a>)> = Vec::new();
        let mut param_attrs: Vec<Attr> = Vec::new();
        for (i, p) in comp.params.iter().enumerate() {
            let g = match given.remove(&p.name) {
                Some(g) => g,
                None => match decl.params.get(i).and_then(|d| d.default.as_ref()) {
                    Some(d) => {
                        let fenv = Env::new(Frame {
                            path: path.clone(),
                            params: params.clone(),
                        });
                        let cx =
                            self.cx(&fenv, &props, &path, &format!("param:{}", p.name), d.span);
                        let val = self.eval(&cx, d);
                        Given {
                            val,
                            from: Provenance::Default,
                            picks: self.take_picks(),
                            span: Some(d.span),
                        }
                    }
                    // Missing (the checker reported it).
                    None => Given {
                        val: Val::V(Value::Unknown("<missing>".into())),
                        from: Provenance::Written,
                        picks: Vec::new(),
                        span: None,
                    },
                },
            };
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

        let cenv = Env::new(Frame {
            path: path.clone(),
            params,
        });
        for m in &decl.members {
            if let Member::State(s) = m {
                let cx = self.cx(
                    &cenv,
                    &props,
                    &path,
                    &format!("state:{}", s.name.name),
                    s.init.span,
                );
                let init = self.value(&cx, &s.init);
                inst.states.push(StateInit {
                    name: s.name.name.clone(),
                    init,
                    picks: self.take_picks(),
                });
            }
        }
        if let Some(root) = &decl.markup {
            if self.depth >= MAX_DEPTH {
                self.diags.push(
                    Diagnostic::error(
                        span,
                        format!("components are nested more than {MAX_DEPTH} deep here"),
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

    /// `children: text`: the text and `{value}` children joined, evaluated where written.
    fn text_children(
        &mut self,
        pieces: &[Piece<'a>],
        env: &Env<'a>,
        props: &Props,
        path: &Path,
    ) -> Value {
        let mut out = String::new();
        for (i, p) in pieces.iter().enumerate() {
            let Piece::Node(n) = p else { continue };
            let cx = self.cx(env, props, path, &format!("children#{i}"), n.span());
            let v = match n {
                Node::Text(s) => self.eval_str(&cx, s, ast::NodeId(u32::MAX)),
                Node::Expr(x) => self.value(&cx, x),
                _ => continue,
            };
            self.take_picks();
            if v.is_runtime() {
                return v;
            }
            out.push_str(&v.to_text());
        }
        Value::Text(collapse_whitespace(&out))
    }

    /// `slot=` inside `{% for %}` or `{% if %}` among a component's children isn't routed to
    /// the param (only direct children are).
    fn nested_slot_check(&mut self, n: &'a Node, file: FileId) {
        let bodies: Vec<&'a [Node]> = match n {
            Node::For(f) => vec![&f.body],
            Node::If(i) => {
                let mut v: Vec<&'a [Node]> = i.branches.iter().map(|(_, b)| b.as_slice()).collect();
                if let Some(e) = &i.else_body {
                    v.push(e);
                }
                v
            }
            _ => return,
        };
        for b in bodies {
            for c in b {
                if let Node::Element(ce) = c
                    && let Some(s) = self.ck.table(file).child_slots.get(&ce.id)
                    && s != "children"
                {
                    let s = s.clone();
                    self.diags.push(
                        Diagnostic::error(ce.span, format!("`slot=\"{s}\"` inside `{{% for %}}`/`{{% if %}}` isn't passed to the component's `{s}` param"))
                            .note("put the slotted element directly between the component's tags"),
                    );
                }
                self.nested_slot_check(c, file);
            }
        }
    }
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
