//! Compile-time reads of elements (docs/EXPANSION.md, "Compile-time reads of elements").
//!
//! - **Iterating markup** (`{% for x in children %}`, `for x in children` in a function):
//!   [`Expander::elements`] decides the templating in the markup (`{% if %}`, `{% for %}`,
//!   `{% pick %}`, `{value}`) in its writer's scope, without expanding any element, and gives
//!   one blueprint per element, captured with the loop variables it saw. Draws in that
//!   templating are taken then, through the map's bags; text is skipped (an element list
//!   holds none: the checker rejects text where elements are expected).
//! - **Reading one element** (`x.tag`, `x.param`, `x is T`): an [`ElemView`]. For a child a
//!   `build` iterates it is the placed instance (`crate::expand::interp`); for a blueprint, its
//!   *prototype*: the element expanded shallowly (its attributes, a component's params with
//!   defaults, nothing below it) against a snapshot of the bags that is restored afterwards,
//!   so reading draws nothing. A random param shows the draw placing it now would make; the
//!   copy placed later draws again (each placed copy keeps its own draws). Defaults that read
//!   properties see the reading component's properties (as if placed directly in it).

use std::rc::Rc;

use super::eval::{Cx, Piece, Thunk, Val};
use super::markup::{Expander, Siblings};
use super::value::{ElemView, Residual, Value};
use super::{Kind, Path, Role};
use crate::check::types::{KindId, Ty};
use crate::syntax::ast::{self, Expr, Node};
use crate::syntax::diag::Diagnostic;
use crate::syntax::source::Span;

/// Most blueprints one markup value may unfold into.
const MAX_ELEMENTS: usize = 100_000;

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
        if out.len() >= MAX_ELEMENTS {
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

    /// The one element a value is, for reading it: a child a build iterates, or a blueprint's
    /// prototype (see the module docs). `Ok(None)`: not an element known now (a runtime
    /// element, a placeholder). `Err`: reported (markup holding no element or several).
    fn view_of(
        &mut self,
        cx: &Cx<'_, 'a>,
        v: &Val<'a>,
        x: &'a Expr,
        m: &str,
    ) -> Result<Option<Rc<ElemView>>, ()> {
        if let Val::V(Value::Element(e)) = v {
            return Ok(Some(e.clone()));
        }
        let b = match v {
            Val::V(Value::Markup(b)) => *b,
            _ => match self.markup_of(v) {
                Some(ts) => self.keep(&ts),
                None => return Ok(None),
            },
        };
        if let Some(p) = self.protos.get(&b.id.0) {
            return Ok(Some(p.clone()));
        }
        let Some(ts) = self.markup_of(&Val::V(Value::Markup(b))) else {
            return Ok(None);
        };
        // Nothing reading the prototype leaves a trace: draws, picks, errors, the node count.
        let bags = self.bags.clone();
        let picks = self.take_picks();
        let diags = self.diags.len();
        let count = self.count;
        let shallow = std::mem::replace(&mut self.shallow, true);
        let els = self.elements(&ts);
        let inst = match els.as_slice() {
            [t] => match t.pieces.first().copied() {
                Some(Piece::Elem(e) | Piece::Node(Node::Element(e))) => self.element(
                    e,
                    &t.env,
                    &Path(vec!["proto".into()]),
                    cx.props,
                    &mut Siblings::default(),
                ),
                _ => None,
            },
            _ => None,
        };
        self.shallow = shallow;
        self.count = count;
        self.diags.truncate(diags);
        self.picks = picks;
        self.bags = bags;
        let Some(inst) = inst else {
            let n = els.len();
            let shown = self.src(x.span);
            let what = if m == "is" {
                "`x is T`".to_string()
            } else {
                format!("`.{m}`")
            };
            self.diags.push(
                Diagnostic::error(
                    x.span,
                    format!(
                        "`{shown}` holds {} here; {what} reads one element",
                        match n {
                            0 => "no element".to_string(),
                            1 => "an element it can't read".to_string(),
                            n => format!("{n} elements"),
                        }
                    ),
                )
                .note(format!("loop over them: `{{% for x in {shown} %}}`")),
            );
            return Err(());
        };
        let view = Rc::new(ElemView {
            path: inst.path.clone(),
            kind: inst.kind.clone(),
            params: inst
                .attrs
                .iter()
                .filter(|a| a.role == Role::Param)
                .map(|a| (a.name.clone(), a.value.clone()))
                .collect(),
        });
        self.protos.insert(b.id.0, view.clone());
        Ok(Some(view))
    }

    /// `x.param` (`name`) or `x.tag` (`None`) when the map is compiled.
    pub(super) fn elem_read(
        &mut self,
        cx: &Cx<'_, 'a>,
        e: &'a Expr,
        base: &'a Expr,
        param: Option<(crate::check::types::CompId, &str)>,
    ) -> Val<'a> {
        let m = match param {
            Some((_, n)) => n,
            None => "tag",
        };
        let bv = self.eval(cx, base);
        let view = match self.view_of(cx, &bv, base, m) {
            Ok(Some(v)) => v,
            Err(()) => return Val::V(Value::Unknown(self.src(e.span).to_string())),
            Ok(None) => return self.not_known_element(e.span, base, &bv, m),
        };
        let v = match param {
            None => Value::Text(view.tag()),
            Some((c, n)) => match view.param(n) {
                Some(v) => v.clone(),
                // `children` left at its default isn't listed on a placed instance.
                None => match self.ck.env.comp(c).param(n).map(|p| &p.ty) {
                    Some(Ty::List(_)) => Value::List(Vec::new()),
                    _ => Value::Unknown(self.src(e.span).to_string()),
                },
            },
        };
        if self.in_build && v.is_runtime() {
            let shown = self.src(e.span);
            self.diags.push(
                Diagnostic::error(e.span, format!("`{shown}` depends on runtime state, which a `build` can't follow for another element"))
                    .note("a build is drawn when the map is compiled, in each state of its own params and properties only")
                    .note("read it at runtime (a handler, a `when` block) and change the blocks with `box.set`"),
            );
            return Val::V(Value::Unknown(shown.to_string()));
        }
        Val::V(v)
    }

    /// `x is T` when the map is compiled: for an element value or a child a build iterates.
    pub(super) fn is_test(
        &mut self,
        cx: &Cx<'_, 'a>,
        e: &'a Expr,
        x: &'a Expr,
        t: &ast::Type,
    ) -> Val<'a> {
        let xv = self.eval(cx, x);
        match self.view_of(cx, &xv, x, "is") {
            Ok(Some(v)) => {
                let ty = self.ck.table(t.span.file).types.get(&t.id).cloned();
                Val::V(Value::Bool(self.kind_is(&v.kind, ty.as_ref())))
            }
            Err(()) => Val::V(Value::Unknown(self.src(e.span).to_string())),
            Ok(None) => self.not_known_element(e.span, x, &xv, "is"),
        }
    }

    /// `x.m` (`m` "is": `x is T`) on a value that is no element known now. In a compile-time
    /// function (`call_depth > 0`) a runtime element makes the call run at runtime instead
    /// (a runtime value, silently); elsewhere it is an error.
    fn not_known_element(&mut self, span: Span, x: &'a Expr, xv: &Val<'a>, m: &str) -> Val<'a> {
        let unknown = Val::V(Value::Unknown(self.src(span).to_string()));
        let v = match xv {
            Val::V(v @ (Value::Ref(_) | Value::Runtime(_))) => v,
            _ => return unknown,
        };
        if self.call_depth > 0 {
            return Val::V(Value::Runtime(Rc::new(Residual::Member(
                Box::new(v.residual()),
                m.to_string(),
            ))));
        }
        let what = if m == "is" {
            "`x is T`".to_string()
        } else {
            format!("`.{m}`")
        };
        let shown = self.src(x.span);
        self.diags.push(
            Diagnostic::error(
                span,
                format!("{what} is decided when the map is compiled, but `{shown}` is only known at runtime"),
            )
            .note("when compiled it reads an element value (`{% for x in children %}`) or a child a `build` loops over (`for c in children`)")
            .note("at runtime, use it in a handler, a function or a `when` value"),
        );
        unknown
    }

    /// Whether an element of `kind` is a `t` (`x is T`): its component, or its kind.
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
                matches!(k, Some(Ty::Elem(k)) if k.kind == et.kind)
            }
            _ => false,
        }
    }
}
