//! Elements in compile-time code (docs/EXPANSION.md, "Blueprints and instances at compile
//! time"; docs/proposals/blueprints-and-refs.md).
//!
//! - **Iterating markup** (`{% for x in children %}`, `for x in children` in a function called
//!   from markup): [`Expander::elements`] decides the templating in the markup (`{% if %}`,
//!   `{% for %}`, `{% pick %}`, `{value}`) in its writer's scope, without expanding any
//!   element, and gives one blueprint per element, captured with the loop variables it saw.
//!   Draws in that templating are taken then, through the map's bags; text is skipped (an
//!   element list holds none: the checker rejects text where elements are expected).
//! - **`x is T` on a blueprint** is static: the one element the blueprint is, as written (its
//!   tag resolved to a component, a native element or a vanilla id by the checker), with no
//!   expansion and no draws. A blueprint has nothing else to read.
//! - **A build's placed children**: a running `build` reaches the instances placed in its own
//!   markup through its refs (`<group ref="items">{children}</group>`, then
//!   `for c in items.children`), each a [`Value::Element`] that `c is ref T` tests and whose
//!   `.children` go further down ([`BuildTree`]).

use std::collections::BTreeMap;
use std::rc::Rc;

use super::eval::{Cx, Piece, Thunk, Val};
use super::markup::Expander;
use super::value::{ElemView, Residual, Target, Value};
use super::{Instance, Kind, Path};
use crate::check::types::{CompId, KindId, Ty};
use crate::syntax::ast::{self, Expr, Node};
use crate::syntax::diag::Diagnostic;
use crate::syntax::source::Span;

/// The instances of a running `build`'s component (its node and everything below it), for
/// `x.children` through its refs and ids.
#[derive(Debug, Default)]
pub struct BuildTree {
    /// Each node's placed children ([`Instance::placed_children`]).
    children: BTreeMap<Path, Vec<Rc<ElemView>>>,
    /// `(owner path, ref name)` -> the element.
    refs: BTreeMap<(String, String), Rc<ElemView>>,
    /// `#id` -> the element, for ids inside the component.
    ids: BTreeMap<String, Rc<ElemView>>,
    /// Each component below it: its params, where they were written, its properties and where it
    /// was written, for its `pub let`s.
    frames: BTreeMap<Path, Placed>,
}

/// What a placed component's `pub let`s are worked out from.
#[derive(Clone, Debug)]
struct Placed {
    params: Vec<(String, Value)>,
    srcs: Vec<(String, Span)>,
    props: super::Props,
    at: Span,
}

impl BuildTree {
    pub fn of(inst: &Instance) -> BuildTree {
        let mut t = BuildTree::default();
        let nodes = inst.walk();
        // Nothing to start from: most builds.
        if !nodes.iter().any(|n| n.ref_name.is_some() || n.id.is_some()) {
            return t;
        }
        for n in nodes {
            let view = |n: &Instance| {
                Rc::new(ElemView {
                    path: n.path.clone(),
                    kind: n.kind.clone(),
                })
            };
            if let Some(r) = &n.ref_name {
                t.refs
                    .entry((n.owner.to_string(), r.clone()))
                    .or_insert_with(|| view(n));
            }
            if let Some(i) = &n.id {
                t.ids.entry(i.clone()).or_insert_with(|| view(n));
            }
            t.children
                .insert(n.path.clone(), n.placed_children().map(view).collect());
            if let Kind::Component { .. } = n.kind {
                let params = || n.attrs.iter().filter(|a| a.role == super::Role::Param);
                let written = |a: &&super::Attr| a.from == super::Provenance::Written;
                let placed = Placed {
                    params: params()
                        .map(|a| (a.name.clone(), a.value.clone()))
                        .collect(),
                    srcs: params()
                        .filter(written)
                        .filter_map(|a| Some((a.name.clone(), a.span?)))
                        .collect(),
                    props: n.props.clone(),
                    at: n.span,
                };
                t.frames.insert(n.path.clone(), placed);
            }
        }
        t
    }
}

impl<'a> Expander<'a> {
    /// The elements markup holds, one blueprint each, its templating decided now (see the
    /// module docs).
    pub(super) fn elements(&mut self, ts: &[Rc<Thunk<'a>>]) -> Vec<Rc<Thunk<'a>>> {
        let mut out = Vec::new();
        for t in ts {
            for p in &t.pieces {
                match p {
                    Piece::Elem(_) => out.push(Rc::new(Thunk {
                        pieces: vec![*p],
                        env: t.env.clone(),
                        from_slot: t.from_slot,
                    })),
                    Piece::Node(n) => self.node_elements(n, &t.env, t.from_slot, &mut out),
                }
            }
        }
        out
    }

    fn node_elements(
        &mut self,
        n: &'a Node,
        env: &super::eval::Env<'a>,
        from_slot: bool,
        out: &mut Vec<Rc<Thunk<'a>>>,
    ) {
        // Most blueprints one markup value may unfold into: past it, a warning (once) and the
        // rest left out.
        if out.len() >= crate::limits::get(crate::limits::MARKUP_ELEMENTS) {
            let msg = format!(
                "this markup unfolds into more than {} elements; the rest are left out",
                crate::limits::get(crate::limits::MARKUP_ELEMENTS)
            );
            if !self.diags.iter().any(|d| d.message == msg) {
                self.diags.push(
                    Diagnostic::warning(n.span(), msg)
                        .note(crate::limits::note(crate::limits::MARKUP_ELEMENTS)),
                );
            }
            return;
        }
        match n {
            Node::Element(e) if crate::syntax::rich::is_text_element(e) => {}
            Node::Element(_) => out.push(Rc::new(Thunk {
                pieces: vec![Piece::Node(n)],
                env: env.clone(),
                from_slot,
            })),
            Node::Text(_) => {}
            Node::Expr(x) => {
                let cx = self.cx(env);
                let v = self.eval(&cx, x);
                self.take_picks();
                if let Some(ts) = self.markup_of(&v) {
                    let els = self.elements(&ts);
                    out.extend(els);
                }
            }
            Node::For(f) => {
                let Some((items, _)) = self.loop_items(f, env) else {
                    return;
                };
                for item in items {
                    let env2 = env.with_local(&f.var.name, Val::V(item));
                    for b in &f.body {
                        self.node_elements(b, &env2, from_slot, out);
                    }
                }
            }
            Node::If(i) => {
                for (cond, body) in &i.branches {
                    let cx = self.cx(env);
                    let v = self.value(&cx, cond);
                    self.take_picks();
                    match v {
                        Value::Bool(true) => {
                            for b in body {
                                self.node_elements(b, env, from_slot, out);
                            }
                            return;
                        }
                        Value::Runtime(r) => {
                            self.diags.push(
                                Diagnostic::error(
                                    cond.span,
                                    "looping over these elements decides their `{% if %}` when the map is compiled, but this condition depends on runtime state",
                                )
                                .note(format!("it reads {}", super::markup::reads_text(&r)))
                                .note("elements under a reactive `{% if %}` can be placed (`{children}`) but not looped over"),
                            );
                            return;
                        }
                        // False, or a placeholder (neither branch is known to be meant).
                        _ => {}
                    }
                }
                for b in i.else_body.iter().flatten() {
                    self.node_elements(b, env, from_slot, out);
                }
            }
            Node::Pick(p) => {
                let weights: Vec<u32> = p.branches.iter().map(|b| b.weight).collect();
                if weights.iter().all(|w| *w == 0) {
                    return;
                }
                let chosen = self.bags.pick(p.span.file, p.id, &weights);
                for b in &p.branches[chosen].body {
                    self.node_elements(b, env, from_slot, out);
                }
            }
        }
    }

    /// `x is T` (a blueprint, tested by its tag) or `x is ref T` (an element a build reaches)
    /// when the map is compiled.
    pub(super) fn is_test(
        &mut self,
        cx: &Cx<'_, 'a>,
        e: &'a Expr,
        x: &'a Expr,
        t: &ast::Type,
    ) -> Val<'a> {
        let ty = self.ck.table(t.span.file).types.get(&t.id).cloned();
        let xv = self.eval(cx, x);
        // A value that may be either (`Item | ref Item`): an element in the world is no markup,
        // and the reverse.
        let by_ref = matches!(t.kind, ast::TypeKind::Ref(_));
        let known = match &xv {
            Val::V(Value::Element(_) | Value::Ref(_)) => Some(true),
            v if self.markup_of(v).is_some() => Some(false),
            _ => None,
        };
        if known.is_some_and(|k| k != by_ref) {
            return Val::V(Value::Bool(false));
        }
        if let Val::V(Value::Element(v)) = &xv {
            return Val::V(Value::Bool(self.kind_is(&v.kind, ty.as_ref())));
        }
        if by_ref {
            return self.not_known_element(e.span, x, &xv);
        }
        let Some(ts) = self.markup_of(&xv) else {
            return self.not_known_element(e.span, x, &xv);
        };
        match self.written_element(&ts) {
            Some(el) => Val::V(Value::Bool(self.written_is(el, ty.as_ref()))),
            None => {
                let n: usize = ts.iter().map(|t| t.pieces.len()).sum();
                let shown = self.src(x.span);
                self.diags.push(
                    Diagnostic::error(
                        x.span,
                        format!(
                            "`{shown}` holds {} here; `x is T` tests one element",
                            match n {
                                0 => "no element".to_string(),
                                1 => "markup that isn't one element as written".to_string(),
                                n => format!("{n} pieces of markup"),
                            }
                        ),
                    )
                    .note(format!("loop over them: `{{% for x in {shown} %}}`")),
                );
                Val::V(Value::Unknown(self.src(e.span).to_string()))
            }
        }
    }

    /// The one element markup is, as written: `None` unless it is exactly one element.
    pub(super) fn written_element(&self, ts: &[Rc<Thunk<'a>>]) -> Option<&'a ast::Element> {
        let mut pieces = ts.iter().flat_map(|t| t.pieces.iter());
        let one = pieces.next()?;
        if pieces.next().is_some() {
            return None;
        }
        match *one {
            Piece::Elem(e) | Piece::Node(Node::Element(e)) => Some(e),
            _ => None,
        }
    }

    /// Whether the element `el`, as written, is a `t`: its component, or its kind (or a
    /// subkind; every alternative of a group-rooted component's). A placeholder is only an
    /// `Element`.
    fn written_is(&self, el: &ast::Element, t: Option<&Ty>) -> bool {
        let env = &self.ck.env;
        let Some(info) = self.ck.table(el.name.span.file).elements.get(&el.id) else {
            return false;
        };
        let Some(t) = t else {
            return false;
        };
        if info.ty.is_lenient() {
            let comp = match info.target {
                crate::check::TagTarget::Component(c) => Some(c),
                _ => None,
            };
            return t.alternatives().iter().any(|a| match a {
                Ty::Elem(e) => match e.comp {
                    Some(c) => Some(c) == comp,
                    None => e.kind == KindId::ELEMENT,
                },
                _ => false,
            });
        }
        let written = crate::check::types::with_refs(&info.ty, false);
        let written = match written {
            Ty::Elem(mut e) => {
                e.el = None;
                Ty::Elem(e)
            }
            other => other,
        };
        env.fits(&written, &crate::check::types::with_refs(t, false))
    }

    /// `x is T` on a value that is no element known now. In a compile-time function
    /// (`call_depth > 0`) an element in the world makes the call run at runtime instead (a
    /// runtime value, silently); elsewhere it is an error.
    fn not_known_element(&mut self, span: Span, x: &'a Expr, xv: &Val<'a>) -> Val<'a> {
        let unknown = Val::V(Value::Unknown(self.src(span).to_string()));
        let v = match xv {
            Val::V(v @ (Value::Ref(_) | Value::Runtime(_))) => v,
            _ => return unknown,
        };
        if self.call_depth > 0 {
            return Val::V(Value::Runtime(Rc::new(Residual::Member(
                Box::new(v.residual()),
                "is".to_string(),
            ))));
        }
        let shown = self.src(x.span);
        self.diags.push(
            Diagnostic::error(
                span,
                format!("`x is ref T` here is decided when the map is compiled, but `{shown}` is only known at runtime"),
            )
            .note("when compiled, `x is ref T` tests an element a `build` reaches (`for c in items.children`)")
            .note("at runtime, use it in a handler, a function or a `when` value"),
        );
        unknown
    }

    /// Whether an element of `kind` is a `t` (`x is ref T`): its component, or its kind.
    fn kind_is(&self, kind: &Kind, t: Option<&Ty>) -> bool {
        let env = &self.ck.env;
        match t {
            Some(Ty::Union(ts)) => ts.iter().any(|t| self.kind_is(kind, Some(t))),
            Some(Ty::Elem(et)) => {
                if let Some(c) = et.comp {
                    return matches!(kind, Kind::Component { comp, .. } if *comp == c);
                }
                if et.kind == KindId::ELEMENT {
                    return true;
                }
                let k = match kind {
                    Kind::Component { comp, .. } => Some(env.comp(*comp).kind.clone()),
                    Kind::Vanilla { registry, .. } => {
                        Some(env.comp(env.vanilla_sig(*registry)).kind.clone())
                    }
                    Kind::Native(n) => env.native_comp(n).map(|c| env.comp(c).kind.clone()),
                    _ => None,
                };
                matches!(k, Some(k) if !k.is_lenient() && env.fits(&k, &Ty::kind(et.kind)))
            }
            _ => false,
        }
    }

    /// `x.name` in a running `build`, `name` a `let` of component `c` and `x` one it placed:
    /// its value, if it is known when the map is compiled (it follows no state).
    pub(super) fn placed_let(&mut self, x: &ElemView, c: CompId, name: &str) -> Option<Val<'a>> {
        let p = self.build_tree.as_ref()?.frames.get(&x.path)?.clone();
        let l = crate::check::let_decl(self.ck, c, name)?;
        let env = super::eval::Env::new(super::eval::Frame {
            path: x.path.clone(),
            params: p.params.into_iter().map(|(n, v)| (n, Val::V(v))).collect(),
            props: p.props.clone(),
            comp: Some(c),
            rest: Vec::new(),
            srcs: p.srcs,
            at: Some(p.at),
            ground: None,
        });
        let cx = Cx {
            env: &env,
            props: &p.props,
        };
        let v = self.eval(&cx, &l.value);
        match &v {
            // (One that can't be worked out was reported where it went wrong.)
            Val::V(Value::Runtime(_)) => None,
            _ => Some(v),
        }
    }

    /// `x.children` in a running `build`: the instances placed in `x`, which is an element of
    /// the build's component reached through a ref or an `#id` (or one of those elements'
    /// children). Elsewhere `x.children` is known only in the game.
    pub(super) fn placed_children(
        &mut self,
        cx: &Cx<'_, 'a>,
        e: &'a Expr,
        base: &'a Expr,
    ) -> Val<'a> {
        let bv = self.value(cx, base);
        let tree = self.build_tree.clone().unwrap_or_default();
        let found = match &bv {
            Value::Element(v) => Some(v.clone()),
            Value::Ref(Target::Ref { owner, name }) => {
                tree.refs.get(&(owner.clone(), name.clone())).cloned()
            }
            Value::Ref(Target::Id(i)) => tree.ids.get(i).cloned(),
            _ => None,
        };
        match found.and_then(|v| tree.children.get(&v.path)) {
            Some(kids) => Val::V(Value::List(
                kids.iter().map(|k| Value::Element(k.clone())).collect(),
            )),
            None => {
                let shown = self.src(base.span);
                self.diags.push(
                    Diagnostic::error(
                        e.span,
                        format!("a `build` reaches the elements of its own component, but `{shown}` isn't one of them"),
                    )
                    .note("put a `ref` on an element in this component's markup (`<group ref=\"items\">{children}</group>`) and loop over `items.children`"),
                );
                Val::V(Value::Unknown(self.src(e.span).to_string()))
            }
        }
    }
}
