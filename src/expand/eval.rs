//! The compile-time expression evaluator: arithmetic, comparisons, logic, `if`, string
//! interpolation, lists, element values, names (locals, params, state, refs, `#id`s,
//! properties, enum variants), member access, calls, and the seeded random operators.
//!
//! It never re-derives what the checker decided: names, calls and conversions come from the
//! checker's tables. Runtime reads (state, quest flags, `party.has(...)`, a component's
//! function) make the result a [`Value::Runtime`] residual instead of a value; everything known
//! around them is still folded.
//!
//! Randomness: every random operator draws from its own shuffle bag, one per expression for
//! the whole map ([`super::bags`]), in evaluation order.

use std::rc::Rc;

use super::markup::Expander;
use super::value::{self, Fixed, Residual, Target, Value, join_text};
use super::{Path, Pick, PropKey, Props, Provenance};
use crate::check::types::{CompId, FnRef, StyleId};
use crate::check::{Conversion, NameRef};
use crate::syntax::ast::{self, BinOp, Element, Expr, ExprKind, Node, StrLit, StrPart};
use crate::syntax::diag::Diagnostic;
use crate::syntax::source::Span;

/// A component instance's script scope: its params (bound), path (whose state it reads), and
/// its properties as they are where it was placed. Property names in the component's markup
/// read these (lexical per component): inner elements and their styles don't change them.
pub(super) struct Frame<'a> {
    pub path: Path,
    pub params: Vec<(String, Val<'a>)>,
    pub props: Props,
    /// The component (`None` for a test world or a style/property default): its own functions
    /// can run at compile time when they are pure.
    pub comp: Option<CompId>,
    /// The attributes the component's use forwarded through `..rest`, for the element that
    /// spreads them (`{..rest}`).
    pub rest: Vec<Forwarded<'a>>,
    /// Where the user wrote each param's value (through params passed on by name: a
    /// library component's `<record title={title}>` leads back to the use that wrote
    /// `title`). `error(..., at: x)` reports there.
    pub srcs: Vec<(String, Span)>,
    /// Where this instance was written (its use; a param without a source reports here).
    pub at: Option<Span>,
    /// The ground a positioned build runs on (`ground.height`, `box.size`).
    pub ground: Option<Rc<super::late::GroundCx>>,
}

impl Frame<'_> {
    /// Where the user wrote param `name`'s value, else where the instance was written.
    pub fn src(&self, name: &str) -> Option<Span> {
        self.srcs
            .iter()
            .find(|(n, _)| n == name)
            .map(|(_, s)| *s)
            .or(self.at)
    }
}

/// One attribute forwarded through `..rest`: evaluated where it was written (the use), and
/// set on the element that spreads it.
#[derive(Clone)]
pub(super) struct Forwarded<'a> {
    pub name: String,
    pub val: Val<'a>,
    /// `Provenance::Forwarded`, naming the use it was written on.
    pub from: Provenance,
    pub picks: Vec<Pick>,
    pub span: Span,
}

/// Where an expression is evaluated: the enclosing component instance and the `{% for %}`
/// variables in scope.
#[derive(Clone)]
pub(super) struct Env<'a> {
    pub frame: Rc<Frame<'a>>,
    pub locals: Rc<Vec<(String, Val<'a>)>>,
}

impl<'a> Env<'a> {
    pub fn new(frame: Frame<'a>) -> Env<'a> {
        Env {
            frame: Rc::new(frame),
            locals: Rc::new(Vec::new()),
        }
    }

    /// With one more `{% for %}` variable.
    pub fn with_local(&self, name: &str, v: Val<'a>) -> Env<'a> {
        let mut locals = (*self.locals).clone();
        locals.push((name.to_string(), v));
        Env {
            frame: self.frame.clone(),
            locals: Rc::new(locals),
        }
    }

    fn local(&self, name: &str) -> Option<&Val<'a>> {
        self.locals
            .iter()
            .rev()
            .find(|(n, _)| n == name)
            .map(|(_, v)| v)
    }

    fn param(&self, name: &str) -> Option<&Val<'a>> {
        self.frame
            .params
            .iter()
            .find(|(n, _)| n == name)
            .map(|(_, v)| v)
    }
}

/// Markup not expanded yet (a component's `children` or slot param, an element value), with
/// the environment of whoever wrote it: slotted children belong to their author.
pub(super) struct Thunk<'a> {
    pub pieces: Vec<Piece<'a>>,
    pub env: Env<'a>,
    /// Elements passed with `slot="x"`: once placed, `slot` no longer names a param of the
    /// new parent, so the placed instances drop it.
    pub from_slot: bool,
}

#[derive(Clone, Copy)]
pub(super) enum Piece<'a> {
    Node(&'a Node),
    Elem(&'a Element),
}

/// A value during expansion. Markup and styles are only ever *placed* or *applied*; the
/// instance tree records them as plain [`Value`]s.
#[derive(Clone)]
pub(super) enum Val<'a> {
    V(Value),
    Markup(Vec<Rc<Thunk<'a>>>),
    Styles(Vec<StyleId>),
}

/// The evaluation context of one root expression.
pub(super) struct Cx<'c, 'a> {
    pub env: &'c Env<'a>,
    /// The properties property names read: the enclosing component instance's (where it was
    /// placed), or a build's with runtime values resolved.
    pub props: &'c Props,
}

impl<'a> Expander<'a> {
    pub(super) fn val_to_value(&self, v: &Val<'a>) -> Value {
        match v {
            Val::V(v) => v.clone(),
            Val::Markup(ts) => Value::Markup(self.keep(ts)),
            Val::Styles(s) => Value::Styles(
                s.iter()
                    .map(|s| self.ck.env.styles[s.0 as usize].name.clone())
                    .collect(),
            ),
        }
    }

    /// Keeps markup in the arena, for a [`Value`] to carry (docs/EXPANSION.md, "Element
    /// values").
    pub(super) fn keep(&self, ts: &[Rc<Thunk<'a>>]) -> value::Blueprint {
        let mut arena = self.blueprints.borrow_mut();
        let id = value::BlueprintId(arena.len() as u32);
        arena.push(ts.to_vec());
        value::Blueprint {
            n: ts.iter().map(|t| t.pieces.len()).sum(),
            id,
        }
    }

    /// The markup a value holds, if it is markup: an element value during expansion, a kept
    /// one ([`Value::Markup`], from a property, a build's local, a function's result), or a
    /// list of kept ones (in order).
    pub(super) fn markup_of(&self, v: &Val<'a>) -> Option<Vec<Rc<Thunk<'a>>>> {
        match v {
            Val::Markup(ts) => Some(ts.clone()),
            Val::V(v) => self.kept_markup(v),
            Val::Styles(_) => None,
        }
    }

    fn kept_markup(&self, v: &Value) -> Option<Vec<Rc<Thunk<'a>>>> {
        match v {
            Value::Markup(b) => self.blueprints.borrow().get(b.id.0 as usize).cloned(),
            Value::List(xs) if !xs.is_empty() => {
                let mut ts = Vec::new();
                for x in xs {
                    ts.extend(self.kept_markup(x)?);
                }
                Some(ts)
            }
            _ => None,
        }
    }

    /// Evaluates `e` to a plain value (markup kept as a blueprint, styles by name).
    pub(super) fn value(&mut self, cx: &Cx<'_, 'a>, e: &'a Expr) -> Value {
        let v = self.eval(cx, e);
        self.val_to_value(&v)
    }

    pub(super) fn eval(&mut self, cx: &Cx<'_, 'a>, e: &'a Expr) -> Val<'a> {
        let v = self.eval_inner(cx, e);
        match (self.ck.table(e.span.file).conversions.get(&e.id), v) {
            (Some(Conversion::IntToReal), Val::V(Value::Int(n))) => {
                Val::V(Value::Real(Fixed::from_int(n)))
            }
            (_, v) => v,
        }
    }

    /// Whether a guarded member access or call (docs/CHECKER.md, "Optional values") doesn't
    /// run because something in its chain is none: the receiver of `.` (an `x?`, a guarded
    /// link, or an optional read), or an `x?` argument. The parts tested are evaluated again
    /// when the chain runs; they are names or reads in practice.
    pub(super) fn absent(&mut self, cx: &Cx<'_, 'a>, e: &'a Expr) -> bool {
        let guarded = |s: &Self, x: &Expr| s.ck.table(x.span.file).guarded.contains(&x.id);
        if !guarded(self, e) {
            return false;
        }
        match &e.kind {
            ExprKind::Member(base, _) => self.value(cx, base) == Value::None,
            ExprKind::Call(callee, args) => {
                if let ExprKind::Member(base, _) = &callee.kind
                    && guarded(self, callee)
                    && self.value(cx, base) == Value::None
                {
                    return true;
                }
                args.iter().any(|a| match &a.value.kind {
                    ExprKind::Opt(x) => self.value(cx, x) == Value::None,
                    _ => false,
                })
            }
            _ => false,
        }
    }

    fn unknown(&self, span: Span) -> Val<'a> {
        Val::V(Value::Unknown(self.src(span).to_string()))
    }

    fn pick(&mut self, span: Span, result: &Value) {
        self.picks.push(Pick {
            expr: self.src(span).to_string(),
            result: result.to_string(),
        });
    }

    fn eval_inner(&mut self, cx: &Cx<'_, 'a>, e: &'a Expr) -> Val<'a> {
        match &e.kind {
            ExprKind::Int(n) => Val::V(Value::Int(*n as i32)),
            ExprKind::Real(r) => match Fixed::parse(r) {
                Some(x) => Val::V(Value::Real(x)),
                None => self.unknown(e.span),
            },
            ExprKind::Duration(d) => Val::V(Value::Duration(d.ticks)),
            ExprKind::Size(w, d) => Val::V(Value::Size(*w as i32, *d as i32)),
            ExprKind::Str(s) => Val::V(self.eval_str(cx, s, e.id)),
            ExprKind::Bool(b) => Val::V(Value::Bool(*b)),
            ExprKind::None => Val::V(Value::None),
            ExprKind::Name(_) => self.name(cx, e),
            ExprKind::Id(i) => Val::V(Value::Ref(Target::Id(i.name.clone()))),
            // What an element is: an element value or a child a build iterates, now
            // ([`super::elements`]); at runtime the script compiler decides it for the
            // elements it unrolls loops over (docs/SCRIPT.md, "Records at runtime").
            ExprKind::Is(x, t) => self.is_test(cx, e, x, t),
            ExprKind::List(xs) => {
                let vals: Vec<Val<'a>> = xs.iter().map(|x| self.eval(cx, x)).collect();
                // Elements, written here or kept (a property, a build's local): one list of
                // markup, in order.
                if !vals.is_empty() {
                    let ts: Option<Vec<Vec<Rc<Thunk<'a>>>>> =
                        vals.iter().map(|v| self.markup_of(v)).collect();
                    if let Some(ts) = ts {
                        return Val::Markup(ts.into_iter().flatten().collect());
                    }
                }
                if !vals.is_empty() && vals.iter().all(|v| matches!(v, Val::Styles(_))) {
                    let mut ss = Vec::new();
                    for v in vals {
                        if let Val::Styles(s) = v {
                            ss.extend(s);
                        }
                    }
                    return Val::Styles(ss);
                }
                Val::V(Value::List(
                    vals.iter().map(|v| self.val_to_value(v)).collect(),
                ))
            }
            ExprKind::Paren(x) => self.eval(cx, x),
            // Its own presence is tested by the chain or call it is in (`absent`).
            ExprKind::Opt(x) => self.eval(cx, x),
            ExprKind::Member(..) | ExprKind::Call(..) if self.absent(cx, e) => Val::V(Value::None),
            ExprKind::Member(base, m) => self.member(cx, e, base, m),
            ExprKind::Call(callee, args) => self.call(cx, e, callee, args),
            ExprKind::If(c, a, b) => match self.value(cx, c) {
                Value::Bool(true) => self.eval(cx, a),
                Value::Bool(false) => self.eval(cx, b),
                Value::Runtime(r) => {
                    let (a, b) = (self.value(cx, a), self.value(cx, b));
                    runtime(Residual::If(
                        Box::new((*r).clone()),
                        Box::new(a.residual()),
                        Box::new(b.residual()),
                    ))
                }
                _ => self.unknown(e.span),
            },
            ExprKind::Element(el) if crate::syntax::rich::is_text_element(el) => {
                Val::V(self.eval_text(cx, &el.children))
            }
            ExprKind::Element(el) => Val::Markup(vec![Rc::new(Thunk {
                pieces: vec![Piece::Elem(el)],
                env: self.blueprint_env(cx.env),
                from_slot: false,
            })]),
            ExprKind::Range { lo, hi, inclusive } => {
                match (self.value(cx, lo), self.value(cx, hi)) {
                    (Value::Int(lo), Value::Int(hi)) => Val::V(Value::Range {
                        lo,
                        hi,
                        inclusive: *inclusive,
                    }),
                    (a, b) if a.is_runtime() || b.is_runtime() => runtime(Residual::Range(
                        Box::new(a.residual()),
                        Box::new(b.residual()),
                        *inclusive,
                    )),
                    _ => self.unknown(e.span),
                }
            }
            ExprKind::Unary(op, x) => match self.value(cx, x) {
                Value::Runtime(r) => runtime(Residual::Unary(*op, Box::new((*r).clone()))),
                Value::Unknown(_) => self.unknown(e.span),
                v => match value::unary(*op, &v) {
                    Ok(v) => Val::V(v),
                    Err(m) => {
                        self.error(e.span, m);
                        self.unknown(e.span)
                    }
                },
            },
            ExprKind::Binary(BinOp::Random, a, b) => self.random(cx, e, a, b),
            // The fallback is only evaluated (and drawn) when it is needed.
            ExprKind::Binary(BinOp::Coalesce, a, b) => match self.value(cx, a) {
                Value::None => self.eval(cx, b),
                Value::Runtime(r) => {
                    let vb = self.value(cx, b);
                    runtime(Residual::Binary(
                        BinOp::Coalesce,
                        Box::new((*r).clone()),
                        Box::new(vb.residual()),
                    ))
                }
                v => Val::V(v),
            },
            ExprKind::Binary(op @ (BinOp::And | BinOp::Or), a, b) => {
                let decides = Value::Bool(*op == BinOp::Or);
                let va = self.value(cx, a);
                if va == decides {
                    return Val::V(va);
                }
                if va == Value::Bool(*op != BinOp::Or) {
                    return self.eval(cx, b);
                }
                let vb = self.value(cx, b);
                match (&va, &vb) {
                    (Value::Runtime(_), Value::Bool(_)) if vb == decides => Val::V(vb),
                    (Value::Runtime(_), Value::Bool(_)) => Val::V(va),
                    (Value::Runtime(_), _) | (_, Value::Runtime(_)) => runtime(Residual::Binary(
                        *op,
                        Box::new(va.residual()),
                        Box::new(vb.residual()),
                    )),
                    _ => self.unknown(e.span),
                }
            }
            ExprKind::Binary(op, a, b) => {
                let (va, vb) = (self.value(cx, a), self.value(cx, b));
                match (&va, &vb) {
                    (Value::Unknown(_), _) | (_, Value::Unknown(_)) => self.unknown(e.span),
                    (Value::Runtime(_), _) | (_, Value::Runtime(_)) => runtime(Residual::Binary(
                        *op,
                        Box::new(va.residual()),
                        Box::new(vb.residual()),
                    )),
                    _ => match value::binary(*op, &va, &vb) {
                        Ok(v) => Val::V(v),
                        Err(m) => {
                            self.error(e.span, format!("{m} in `{}`", self.src(e.span)));
                            self.unknown(e.span)
                        }
                    },
                }
            }
            ExprKind::Choice(xs) => {
                let i = self.bags.choice(e.span.file, e.id, xs.len());
                let v = self.eval(cx, &xs[i]);
                let shown = self.val_to_value(&v);
                self.pick(e.span, &shown);
                v
            }
            ExprKind::Error => self.unknown(e.span),
        }
    }

    /// `a~b`: a uniform value in the inclusive range (ints, reals in 0.01 steps, durations
    /// in ticks).
    fn random(&mut self, cx: &Cx<'_, 'a>, e: &'a Expr, a: &'a Expr, b: &'a Expr) -> Val<'a> {
        let (va, vb) = (self.value(cx, a), self.value(cx, b));
        let bounds = match (&va, &vb) {
            (Value::Int(x), Value::Int(y)) => Some((i64::from(*x), i64::from(*y), 0)),
            (Value::Duration(x), Value::Duration(y)) => Some((*x, *y, 1)),
            (Value::Real(x), Value::Real(y)) => Some((i64::from(x.0), i64::from(y.0), 2)),
            (Value::Int(x), Value::Real(y)) => Some((i64::from(*x) * 100, i64::from(y.0), 2)),
            (Value::Real(x), Value::Int(y)) => Some((i64::from(x.0), i64::from(*y) * 100, 2)),
            _ => None,
        };
        let Some((mut lo, mut hi, unit)) = bounds else {
            if va.is_runtime() || vb.is_runtime() {
                if self.in_build {
                    return self.runtime_random_in_build(e, &[&va, &vb]);
                }
                return self.runtime_range(e, va, vb);
            }
            return self.unknown(e.span);
        };
        if lo > hi {
            self.error(
                e.span,
                format!(
                    "the range `{}` is empty: {va} is above {vb}",
                    self.src(e.span)
                ),
            );
            std::mem::swap(&mut lo, &mut hi);
        }
        let n = self.bags.range(e.span.file, e.id, lo, hi, unit == 2);
        let v = match unit {
            0 => Value::Int(n as i32),
            1 => Value::Duration(n),
            _ => Value::Real(Fixed(n as i32)),
        };
        self.pick(e.span, &v);
        Val::V(v)
    }

    /// `chance(...)` or `a~b` with an argument read at runtime, inside a `build`: an error
    /// (user, 2026-12-01). A build's blocks are drawn when the map is compiled, so a draw
    /// compared at runtime has nowhere to go; the blocks can't follow it.
    fn runtime_random_in_build(&mut self, e: &'a Expr, args: &[&Value]) -> Val<'a> {
        let reads: Vec<String> = args
            .iter()
            .filter(|v| v.is_runtime())
            .flat_map(|v| v.residual().reads())
            .map(|r| r.to_string())
            .collect();
        let what = if reads.is_empty() {
            String::from("runtime state")
        } else {
            reads.join(", ")
        };
        self.diags.push(
            Diagnostic::error(
                e.span,
                format!(
                    "`{}` in a `build` depends on {what}, which changes at runtime",
                    self.src(e.span)
                ),
            )
            .note("a build's random draws are made when the map is compiled; `chance(...)` and `a~b` in a `build` need arguments known then (params, properties, `let`s, true/false state)")
            .note("use an enum for a few states, or keep the blocks up to date with `box.set` in a `when <value> changes` block"),
        );
        Val::V(Value::Unknown(String::new()))
    }

    /// `a~b` with a bound read at runtime: the draw is made now (`u` in `0..1`, once for this
    /// element, in hundredths) and the runtime computes `a + u*(b-a)`: an `int` range takes
    /// `a + (b-a+1)*u/100` (each value about equally often), a `real` one `a + (b-a)*u`. The
    /// value moves with its bounds, monotonely, and never flickers (docs/SCRIPT.md, "Reactive
    /// sources"). Other kinds (durations) stay a runtime draw the runtime can't make.
    fn runtime_range(&mut self, e: &'a Expr, va: Value, vb: Value) -> Val<'a> {
        let ty = self.ck.table(e.span.file).expr_types.get(&e.id).cloned();
        let (a, b) = (va.residual(), vb.residual());
        let bin = |op, x: Residual, y: Residual| Residual::Binary(op, Box::new(x), Box::new(y));
        let span = || bin(BinOp::Sub, b.clone(), a.clone());
        match ty {
            Some(crate::check::types::Ty::Int) => {
                let u = self.bags.unit(e.span.file, e.id);
                let width = bin(BinOp::Add, span(), Residual::Const(Value::Int(1)));
                let off = bin(
                    BinOp::Div,
                    bin(BinOp::Mul, width, Residual::Const(Value::Int(u))),
                    Residual::Const(Value::Int(100)),
                );
                runtime(bin(BinOp::Add, a.clone(), off))
            }
            Some(crate::check::types::Ty::Real) => {
                let u = self.bags.unit(e.span.file, e.id);
                let off = bin(BinOp::Mul, span(), Residual::Const(Value::Real(Fixed(u))));
                runtime(bin(BinOp::Add, a.clone(), off))
            }
            _ => runtime(bin(BinOp::Random, a, b)),
        }
    }

    /// A string literal: an enum value, a registry id or an event name where the checker
    /// adapted it (`key` is the node the conversion is recorded under), else text.
    pub(super) fn eval_str(&mut self, cx: &Cx<'_, 'a>, s: &'a StrLit, key: ast::NodeId) -> Value {
        match self.ck.table(s.span.file).conversions.get(&key) {
            Some(Conversion::Enum(en, i)) => {
                let info = &self.ck.env.enums[en.0 as usize];
                return Value::Enum {
                    ty: info.name.clone(),
                    variant: info.variants[*i].clone(),
                };
            }
            Some(Conversion::Registry(kind, _)) => {
                return Value::Id {
                    kind: *kind,
                    id: s.as_plain().unwrap_or_default(),
                };
            }
            Some(Conversion::Event(ev)) => return Value::Event(ev.clone()),
            _ => {}
        }
        // Text so far; styled once a styled value is interpolated (it keeps its style).
        let mut known = Value::Text(String::new());
        let mut parts: Vec<Residual> = Vec::new();
        let empty = || Value::Text(String::new());
        for p in &s.parts {
            match p {
                // Verbatim: a string is exactly what is between its quotes.
                StrPart::Lit(t, _) => known = join_text(&known, &Value::Text(t.clone())),
                StrPart::Expr(x) => match self.value(cx, x) {
                    Value::Runtime(r) => {
                        parts.push(Residual::Const(std::mem::replace(&mut known, empty())));
                        parts.push((*r).clone());
                    }
                    v @ Value::Rich(_) => known = join_text(&known, &v),
                    v => known = join_text(&known, &Value::Text(v.to_text())),
                },
            }
        }
        if parts.is_empty() {
            return known;
        }
        parts.push(Residual::Const(known));
        Value::Runtime(Rc::new(joined_text(parts)))
    }

    /// The content of a `<text>` element (or of a style element in it): styled text, or a
    /// runtime value when it shows runtime state.
    pub(super) fn eval_text(&mut self, cx: &Cx<'_, 'a>, nodes: &'a [ast::Node]) -> Value {
        use crate::syntax::rich::{self, Click, Rich, Style};
        let mut parts: Vec<Value> = Vec::new();
        for n in nodes {
            let v = match n {
                ast::Node::Text(s) => self.eval_str(cx, s, ast::NodeId(u32::MAX)),
                ast::Node::Expr(x) => match self.value(cx, x) {
                    v @ (Value::Runtime(_) | Value::Text(_) | Value::Rich(_)) => v,
                    v => Value::Text(v.to_text()),
                },
                ast::Node::Element(c) if rich::is_text_element(c) => {
                    self.eval_text(cx, &c.children)
                }
                ast::Node::Element(c) => {
                    let tag = c.name.text();
                    let mut st = Style::of_tag(&tag);
                    // A hover text or click value reading runtime state.
                    let mut live: Option<(String, Residual)> = None;
                    for a in &c.attrs {
                        let v = match &a.value {
                            ast::AttrValue::Str(s) => self.eval_str(cx, s, a.id),
                            ast::AttrValue::Expr(e) => self.value(cx, e),
                            ast::AttrValue::Flag => continue,
                        };
                        if let Value::Runtime(r) = &v {
                            live = Some((a.name.text(), (**r).clone()));
                        } else if tag == "hover" {
                            st.hover =
                                Some(v.rich().unwrap_or_else(|| vec![Rich::Text(v.to_text())]));
                        } else {
                            st.click = Click::new(&a.name.text(), v.to_text());
                        }
                    }
                    let body = self.eval_text(cx, &c.children);
                    match (live, body) {
                        (None, Value::Runtime(r)) => {
                            Value::Runtime(Rc::new(Residual::Styled(st, Box::new((*r).clone()))))
                        }
                        (None, v) => {
                            Value::Rich(vec![Rich::Span(st, v.rich().unwrap_or_default())])
                        }
                        (Some((attr, r)), body) => {
                            let body = Box::new(body.residual());
                            let inner = if tag == "hover" {
                                Residual::Hovered(Box::new(r), body)
                            } else {
                                Residual::Clicked(attr, Box::new(r), body)
                            };
                            Value::Runtime(Rc::new(Residual::Styled(st, Box::new(inner))))
                        }
                    }
                }
                ast::Node::If(i) => self.text_if(cx, i, 0),
                ast::Node::For(f) => {
                    let iter = self.value(cx, &f.iter);
                    self.take_picks();
                    let items: Vec<Value> = match iter {
                        Value::Range { lo, hi, inclusive } => {
                            let hi = if inclusive { hi } else { hi - 1 };
                            (lo..=hi).map(Value::Int).collect()
                        }
                        Value::List(xs) => xs,
                        Value::Runtime(r) => {
                            self.diags.push(
                                crate::syntax::diag::Diagnostic::error(f.iter.span, "`{% for %}` runs when the map is compiled, but this depends on runtime state")
                                    .note(format!("it reads {}", super::markup::reads_text(&r)))
                                    .note("make the count a param; to show a runtime value, write `{value}`"),
                            );
                            continue;
                        }
                        _ => continue,
                    };
                    let max_loop = crate::limits::get(crate::limits::LOOP);
                    if items.len() > max_loop {
                        self.error(
                            f.iter.span,
                            format!(
                                "this `{{% for %}}` would run {} times; at most {} are allowed",
                                items.len(),
                                max_loop
                            ),
                        );
                        continue;
                    }
                    let mut out = Value::Rich(Vec::new());
                    for item in items {
                        let env2 = cx.env.with_local(&f.var.name, Val::V(item));
                        let cx2 = Cx {
                            env: &env2,
                            props: cx.props,
                        };
                        let v = self.eval_text(&cx2, &f.body);
                        out = then_text(out, v);
                    }
                    out
                }
                ast::Node::Pick(p) => {
                    let weights: Vec<u32> = p.branches.iter().map(|b| b.weight).collect();
                    if weights.iter().all(|w| *w == 0) {
                        continue;
                    }
                    let chosen = self.bags.pick(p.span.file, p.id, &weights);
                    self.eval_text(cx, &p.branches[chosen].body)
                }
            };
            parts.push(v);
        }
        if parts.iter().any(Value::is_runtime) {
            let parts = parts.into_iter().map(|p| p.residual()).collect();
            return Value::Runtime(Rc::new(joined_text(parts)));
        }
        let mut out: Vec<Rich> = Vec::new();
        for p in parts {
            rich::push(&mut out, p.rich().unwrap_or_default());
        }
        Value::Rich(out)
    }

    /// `{% if %}` inside `<text>`, from branch `from` on: a condition known when compiled
    /// takes its branch; one reading runtime state makes the text runtime (either side).
    fn text_if(&mut self, cx: &Cx<'_, 'a>, i: &'a ast::IfNode, from: usize) -> Value {
        let Some((cond, body)) = i.branches.get(from) else {
            return match &i.else_body {
                Some(b) => self.eval_text(cx, b),
                None => Value::Rich(Vec::new()),
            };
        };
        let c = self.value(cx, cond);
        self.take_picks();
        match c {
            Value::Bool(true) => self.eval_text(cx, body),
            Value::Bool(false) => self.text_if(cx, i, from + 1),
            Value::Runtime(r) => {
                let then = self.eval_text(cx, body).residual();
                let other = self.text_if(cx, i, from + 1).residual();
                Value::Runtime(Rc::new(Residual::If(
                    Box::new((*r).clone()),
                    Box::new(then),
                    Box::new(other),
                )))
            }
            // Unknown (a placeholder): neither branch is known to be meant.
            _ => Value::Rich(Vec::new()),
        }
    }

    /// A property's value in `cx`; a runtime one is shown by its name.
    fn property(&self, cx: &Cx<'_, 'a>, key: PropKey, span: Span) -> Val<'a> {
        match cx.props.get(&key) {
            Some(p) => match &p.value {
                Value::Runtime(r) => runtime(Residual::Via {
                    property: p.name.clone(),
                    value: Box::new((**r).clone()),
                }),
                v => Val::V(v.clone()),
            },
            None => self.unknown(span),
        }
    }

    fn name(&mut self, cx: &Cx<'_, 'a>, e: &'a Expr) -> Val<'a> {
        let ExprKind::Name(id) = &e.kind else {
            return self.unknown(e.span);
        };
        let Some(r) = self.ck.table(e.span.file).names.get(&e.id) else {
            return self.unknown(e.span);
        };
        let owner = || cx.env.frame.path.to_string();
        match r {
            NameRef::Local => cx
                .env
                .local(&id.name)
                .cloned()
                .map(|v| self.live(v))
                .unwrap_or_else(|| self.unknown(e.span)),
            NameRef::Param(_, n) => cx
                .env
                .param(n)
                .cloned()
                .map(|v| self.live(v))
                .unwrap_or_else(|| self.unknown(e.span)),
            // A `let` member: its value, computed here.
            NameRef::Let(c, n) => match crate::check::let_decl(self.ck, *c, n) {
                Some(l) => {
                    let v = self.value(cx, &l.value);
                    Val::V(v)
                }
                None => self.unknown(e.span),
            },
            // A `static state` lives with the component type, not the instance.
            NameRef::State(c, n) => runtime(Residual::State {
                owner: if self
                    .ck
                    .env
                    .comp(*c)
                    .states
                    .get(n)
                    .is_some_and(|s| s.is_static)
                {
                    super::static_path(self.ck, *c).to_string()
                } else {
                    owner()
                },
                name: n.clone(),
            }),
            NameRef::Ref(_, n) => Val::V(Value::Ref(Target::Ref {
                owner: owner(),
                name: n.clone(),
            })),
            NameRef::ItemComponent(c) => {
                Val::V(Value::ItemComponent(self.ck.env.comp(*c).name.clone()))
            }
            // A bare vanilla item where an item type is expected (`p.count(emerald)`).
            NameRef::VanillaItem(item) => Val::V(Value::Id {
                kind: crate::version::registries::RegistryKind::Item,
                id: item.clone(),
            }),
            NameRef::Style(s) => Val::Styles(vec![*s]),
            NameRef::Variant(en, i) => Val::V(self.variant(*en, *i)),
            NameRef::Property(p) => self.property(cx, PropKey::Decl(*p), e.span),
            NameRef::Native(n) => runtime(Residual::Builtin(n.clone())),
            NameRef::Id(n) => Val::V(Value::Ref(Target::Id(n.clone()))),
            NameRef::Fn(_)
            | NameRef::Enum(_)
            | NameRef::Alias(_)
            | NameRef::Inner(..)
            | NameRef::Records(_)
            | NameRef::RecordsAll(_)
            | NameRef::Type(_)
            | NameRef::BuildBox(_)
            | NameRef::BuildShell(_)
            | NameRef::Placeholder => self.unknown(e.span),
        }
    }

    fn variant(&self, en: crate::check::types::EnumId, i: usize) -> Value {
        let info = &self.ck.env.enums[en.0 as usize];
        Value::Enum {
            ty: info.name.clone(),
            variant: info.variants.get(i).cloned().unwrap_or_default(),
        }
    }

    fn member(&mut self, cx: &Cx<'_, 'a>, e: &'a Expr, base: &'a Expr, m: &ast::Ident) -> Val<'a> {
        let r = self.ck.table(e.span.file).names.get(&e.id).cloned();
        match r {
            Some(NameRef::Property(p)) => self.property(cx, PropKey::Decl(p), e.span),
            Some(NameRef::Variant(en, i)) => Val::V(self.variant(en, i)),
            Some(NameRef::Style(s)) => Val::Styles(vec![s]),
            Some(NameRef::ItemComponent(c)) => {
                Val::V(Value::ItemComponent(self.ck.env.comp(c).name.clone()))
            }
            // A vanilla item without an item component's tag (`honey_bottle.vanilla`).
            Some(NameRef::Native(n)) if n == "ItemType.vanilla" => {
                match self.value(cx, base).vanilla_item() {
                    Ok(v) => Val::V(v),
                    Err(m) => {
                        self.diags
                            .push(crate::syntax::diag::Diagnostic::error(e.span, m));
                        self.unknown(e.span)
                    }
                }
            }
            // Every record of a type is known once the whole map is expanded: at runtime.
            Some(NameRef::RecordsAll(c)) => {
                let name = self.ck.env.comp(c).name.clone();
                self.diags.push(
                    crate::syntax::diag::Diagnostic::error(
                        e.span,
                        format!("`{name}.all` is only known at runtime"),
                    )
                    .note("it lists the records of the whole map, which is still being expanded here; use it in a handler or function (`for r in {name}.all { ... }`)"),
                );
                self.unknown(e.span)
            }
            // A build's own placed children (`for c in items.children`).
            Some(NameRef::Native(n)) if n == "Element.children" && self.in_build => {
                self.placed_children(cx, e, base)
            }
            Some(NameRef::Inner(_, name)) => match self.value(cx, base) {
                Value::Ref(t) => Val::V(Value::Ref(Target::Inner {
                    of: Box::new(t),
                    name,
                })),
                _ => self.unknown(e.span),
            },
            Some(NameRef::Native(n))
                if self.roads.is_some()
                    && ["Roads.", "Stretch.", "Spot."]
                        .iter()
                        .any(|t| n.starts_with(t)) =>
            {
                let of = self.value(cx, base);
                match self.road_member(&n, &of) {
                    Some(v) => Val::V(v),
                    None => self.unknown(e.span),
                }
            }
            // The build's mark (an attachment's): `box.size`, `box.height`, `box.round`.
            // A shell's mark (an attachment's), or a box at one: `mark.size`, `box.height`...
            Some(NameRef::Native(n)) if n.starts_with("Box.") || n.starts_with("Mark.") => {
                let base_v = self.value(cx, base);
                let k = super::interp::mark_index(
                    &base_v,
                    if n.starts_with("Box.") { "Box" } else { "Mark" },
                );
                let mark = k
                    .and_then(|k| usize::try_from(k).ok())
                    .and_then(|k| self.shell.as_ref()?.marks.get(k).cloned());
                if n == "Box.size"
                    && k.is_none()
                    && let Some(g) = &cx.env.frame.ground
                {
                    return Val::V(Value::Size(g.size.0, g.size.1));
                }
                let cx_ = mark.as_ref().map(|m| m.cx).unwrap_or_default();
                match n.split_once('.').map_or("", |(_, f)| f) {
                    "size" => Val::V(Value::Size(cx_.w, cx_.d)),
                    "height" => Val::V(Value::Int(cx_.height)),
                    "round" => Val::V(Value::Bool(cx_.round)),
                    "floor" => Val::V(Value::Int(mark.as_ref().and_then(|m| m.floor).unwrap_or(0))),
                    "side" => Val::V(Value::Text(
                        mark.as_ref().map_or("front", |m| m.side).to_string(),
                    )),
                    "toward_front" => {
                        Val::V(Value::Int(mark.as_ref().map_or(0, |m| m.toward_front)))
                    }
                    _ => self.unknown(e.span),
                }
            }
            // A `pub static` member through the type name (`note.count`, `note.twice`).
            Some(NameRef::State(c, n))
                if matches!(
                    self.ck.table(base.span.file).names.get(&base.id),
                    Some(NameRef::Type(_))
                ) =>
            {
                runtime(Residual::State {
                    owner: super::static_path(self.ck, c).to_string(),
                    name: n,
                })
            }
            Some(NameRef::Let(c, n))
                if matches!(
                    self.ck.table(base.span.file).names.get(&base.id),
                    Some(NameRef::Type(_))
                ) =>
            {
                match crate::check::let_decl(self.ck, c, &n) {
                    Some(l) => {
                        let v = self.value(cx, &l.value);
                        Val::V(v)
                    }
                    None => self.unknown(e.span),
                }
            }
            // Runtime fields: `#lens.started`, `boss.health`; public state and `let`s of
            // another component; tests reading inner state.
            Some(
                r @ (NameRef::Native(_) | NameRef::State(..) | NameRef::Let(..) | NameRef::Ref(..)),
            ) => {
                let of = self.value(cx, base);
                // What a build's own placed element says of itself, known now.
                if let (Value::Element(v), NameRef::Let(c, name)) = (&of, &r)
                    && let Some(v) = self.placed_let(v, *c, name)
                {
                    return v;
                }
                match of {
                    // `size.w`, `size.d`: a Size's width and depth.
                    Value::Size(w, d) if m.name == "w" || m.name == "d" => {
                        Val::V(Value::Int(if m.name == "w" { w } else { d }))
                    }
                    v @ (Value::Ref(_) | Value::Runtime(_)) => {
                        runtime(Residual::Member(Box::new(v.residual()), m.name.clone()))
                    }
                    // An element a build reaches: its state and `let`s are known only in
                    // the game.
                    Value::Element(_) => {
                        let shown = self.src(e.span);
                        self.diags.push(
                            crate::syntax::diag::Diagnostic::error(
                                e.span,
                                format!("`{shown}` is known only in the game, but this code runs when the map is compiled"),
                            )
                            .note("when compiled, a `build` can test the elements it reaches (`c is ref T`), go down to their `children`, and read their `pub let`s that are the same all through the game")
                            .note("read their state, and what follows it, in runtime code (a handler, a `when` block)"),
                        );
                        self.unknown(e.span)
                    }
                    _ => self.unknown(e.span),
                }
            }
            _ => self.unknown(e.span),
        }
    }

    fn call(
        &mut self,
        cx: &Cx<'_, 'a>,
        e: &'a Expr,
        callee: &'a Expr,
        args: &'a [ast::Arg],
    ) -> Val<'a> {
        let Some(info) = self.ck.table(e.span.file).calls.get(&e.id).cloned() else {
            return self.unknown(e.span);
        };
        let recv = match &callee.kind {
            ExprKind::Member(base, _) => Some(base),
            _ => None,
        };
        let (func, param_names) = match &info.target {
            FnRef::Native(f) => {
                let nf = &self.ck.env.native_fns[f.0 as usize];
                let names: Vec<String> = nf.sig.params.iter().map(|p| p.name.clone()).collect();
                (nf.name.clone(), names)
            }
            FnRef::User(c, n) => {
                let names = self
                    .ck
                    .env
                    .comp(*c)
                    .fns
                    .get(n)
                    .map(|f| f.sig.params.iter().map(|p| p.name.clone()).collect())
                    .unwrap_or_default();
                (n.clone(), names)
            }
            FnRef::Unknown => return self.unknown(e.span),
        };
        // Arguments in source order, with the param each fills.
        let mut vals: Vec<(String, Value)> = Vec::new();
        for (i, a) in args.iter().enumerate() {
            let name = info
                .args
                .get(i)
                .and_then(|p| param_names.get(*p))
                .cloned()
                .unwrap_or_default();
            vals.push((name, self.value(cx, &a.value)));
        }
        let is_native = matches!(info.target, FnRef::Native(_));
        if is_native && recv.is_none() {
            match func.as_str() {
                // `error(msg, at: x)`, `warning(...)`: a library's own compile-time check,
                // reported where the user wrote `x`.
                "error" | "warning" => {
                    let at = args.iter().enumerate().find_map(|(i, a)| {
                        let p = info.args.get(i).and_then(|p| param_names.get(*p))?;
                        (p == "at").then_some(&a.value)
                    });
                    self.report(cx, e, func == "error", at, &vals);
                    return Val::V(Value::Unknown(String::new()));
                }
                // `chance(p)`: an independent seeded draw at compile time, /random at runtime.
                "chance" => {
                    let p = match vals.first().map(|(_, v)| v) {
                        Some(Value::Real(p)) => Some(p.0),
                        Some(Value::Int(n)) => Some(n.saturating_mul(100)),
                        _ => None,
                    };
                    if let Some(p) = p {
                        let v = Value::Bool(self.bags.chance(e.span.file, e.id, p));
                        self.pick(e.span, &v);
                        return Val::V(v);
                    }
                    // A probability read at runtime (`chance(level)`): the draw is made now,
                    // once for this element (`u` in hundredths, from the same stream a known
                    // `p` would use), and the runtime compares (`p > u`): it doesn't flicker,
                    // and as `p` rises the same elements come and stay (docs/SCRIPT.md,
                    // "Reactive sources").
                    if let Some((_, pv @ Value::Runtime(_))) = vals.first() {
                        if self.in_build {
                            return self.runtime_random_in_build(e, &[pv]);
                        }
                        let u = self.bags.unit(e.span.file, e.id);
                        return runtime(Residual::Binary(
                            BinOp::Gt,
                            Box::new(pv.residual()),
                            Box::new(Residual::Const(Value::Real(Fixed(u)))),
                        ));
                    }
                }
                // Block forms: `stairs(palette.roof)`, `slab(palette.floor, top: true)`,
                // `wall_of(palette.stone)`: another block of the same material.
                "stairs" | "slab" | "wall_of" => {
                    let block = match vals.first().map(|(_, v)| v) {
                        Some(Value::Id { id, .. } | Value::Text(id)) => Some(id.clone()),
                        _ => None,
                    };
                    let top = vals
                        .iter()
                        .any(|(n, v)| n == "top" && matches!(v, Value::Bool(true)));
                    if let Some(block) = block {
                        let form = match (func.as_str(), top) {
                            ("stairs", false) => "stairs",
                            ("stairs", true) => "top_stairs",
                            ("slab", false) => "slab",
                            ("slab", true) => "top_slab",
                            _ => "wall",
                        };
                        match super::interp::shaped(&block, None, Some(form)) {
                            Ok(id) => {
                                return Val::V(Value::Id {
                                    kind: crate::version::registries::RegistryKind::Block,
                                    id,
                                });
                            }
                            Err(m) => {
                                self.diags
                                    .push(crate::syntax::diag::Diagnostic::error(e.span, m));
                                return self.unknown(e.span);
                            }
                        }
                    }
                }
                // `log_of(Wood.birch)`, `leaves_of(Wood.birch)`: a wood's trunk and leaves.
                "log_of" | "leaves_of" => {
                    if let Some(Value::Enum { variant, .. }) = vals.first().map(|(_, v)| v) {
                        let fam = crate::version::families::wood_forms(variant);
                        return Val::V(Value::Id {
                            kind: crate::version::registries::RegistryKind::Block,
                            id: if func == "log_of" {
                                fam.log
                            } else {
                                fam.leaves
                            },
                        });
                    }
                }
                // `dyed("red_bed", Color.blue)`: the block in another dye colour.
                "dyed" => {
                    if let (
                        Some(Value::Id { id, .. } | Value::Text(id)),
                        Some(Value::Enum { variant, .. }),
                    ) = (vals.first().map(|(_, v)| v), vals.get(1).map(|(_, v)| v))
                    {
                        let id = crate::version::families::dyed(id, variant);
                        return Val::V(Value::Id {
                            kind: crate::version::registries::RegistryKind::Block,
                            id,
                        });
                    }
                }
                // `sin(degrees)`, `cos(degrees)` (docs/LANGUAGE.md, "Built-ins").
                "sin" | "cos" => {
                    let d = match vals.first().map(|(_, v)| v) {
                        Some(Value::Real(d)) => Some(*d),
                        Some(Value::Int(n)) => Some(Fixed::from_int(*n)),
                        _ => None,
                    };
                    if let Some(d) = d {
                        return Val::V(Value::Real(Fixed::sin_cos(d, func == "cos")));
                    }
                }
                // Only as a statement of its own, or the value of a `let` or an assignment
                // ([`super::interp`]).
                "place" => {
                    self.diags.push(
                        Diagnostic::error(e.span, "`place(...)` stands on its own").note(
                            "write `place(...);`, or `let lamp = place(...);` and use `lamp`",
                        ),
                    );
                    return self.unknown(e.span);
                }
                // Compile-time constructors: the value is the call itself.
                "effect" | "vec" if vals.iter().all(|(_, v)| !v.is_runtime()) => {
                    let mut ordered = vals.clone();
                    ordered.sort_by_key(|(n, _)| {
                        param_names
                            .iter()
                            .position(|p| p == n)
                            .unwrap_or(usize::MAX)
                    });
                    return Val::V(Value::Native {
                        func,
                        args: ordered,
                    });
                }
                _ => {}
            }
        }
        let recv_val = recv.map(|b| self.value(cx, b));
        if func == "List.len" {
            match &recv_val {
                Some(Value::List(xs)) => return Val::V(Value::Int(xs.len() as i32)),
                Some(Value::Markup(b)) => return Val::V(Value::Int(b.n as i32)),
                _ => {}
            }
        }
        if matches!(recv_val, Some(Value::Unknown(_))) {
            return self.unknown(e.span);
        }
        if self.roads.is_some()
            && let Some(v) = self.road_call(&func, recv_val.as_ref(), &vals)
        {
            return Val::V(v);
        }
        if let Some(v) = self.shell_call(cx, e.span, &func, recv_val.as_ref(), &vals) {
            return Val::V(v);
        }
        // The component's own function, run at compile time when it can be (no state, no
        // runtime-only features, known arguments: docs/EXPANSION.md, Q7).
        if let FnRef::User(c, n) = &info.target
            && recv.is_none()
            && cx.env.frame.comp == Some(*c)
            && vals
                .iter()
                .all(|(_, v)| !v.is_runtime() && !matches!(v, Value::Unknown(_)))
            && self.fn_is_compile_time(*c, n)
            && let Some(v) = self.run_fn(cx, *c, n, &vals, e.span)
        {
            return Val::V(v);
        }
        // Everything else runs at runtime: reading inventories, quests, a component's script.
        let owner = matches!(info.target, FnRef::User(..)).then(|| cx.env.frame.path.to_string());
        runtime(Residual::Call {
            func,
            recv: recv_val.map(|v| Box::new(v.residual())),
            args: vals.into_iter().map(|(_, v)| v.residual()).collect(),
            owner,
            params: info.args.clone(),
        })
    }

    /// An attachment asking its building's shell (docs/STRUCTURES.md, "Attachments"):
    /// `shell.marks(name)`, `shell.mark(name)`, `box.at(mark)`, `mark.beside(name)`. A mark
    /// is a `Native` value carrying its index in the shell's marks. Outside an attachment
    /// the shell has no marks.
    fn shell_call(
        &mut self,
        cx: &Cx<'_, 'a>,
        span: Span,
        func: &str,
        recv: Option<&Value>,
        vals: &[(String, Value)],
    ) -> Option<Value> {
        let mark = |k: usize| Value::Native {
            func: "Mark".into(),
            args: vec![("i".into(), Value::Int(k as i32))],
        };
        let arg = |name: &str| vals.iter().find(|(n, _)| n == name).map(|(_, v)| v);
        let marks: Vec<super::interp::ShellMark> = self
            .shell
            .as_ref()
            .map(|s| s.marks.clone())
            .unwrap_or_default();
        match func {
            // The level things stand at in a column of a positioned build's box.
            "Ground.height" => {
                let n = |name: &str| match arg(name) {
                    Some(Value::Int(n)) => Some(*n),
                    _ => None,
                };
                let (x, z) = (n("x")?, n("z")?);
                match cx.env.frame.ground.as_ref()?.height(x, z) {
                    Some(h) => Some(Value::Int(h)),
                    None => {
                        self.error(
                            span,
                            format!(
                                "column ({x}, {z}) is too far off: a build sees the ground in its own box and {} blocks round it",
                                super::late::GROUND_MARGIN
                            ),
                        );
                        Some(Value::Unknown(String::new()))
                    }
                }
            }
            "Shell.marks" | "Shell.mark" => {
                let name = arg("name")?.to_text();
                let found: Vec<usize> = (0..marks.len())
                    .filter(|&k| marks[k].name == name)
                    .collect();
                if func == "Shell.marks" {
                    return Some(Value::List(found.into_iter().map(mark).collect()));
                }
                if found.is_empty() {
                    return Some(Value::None);
                }
                // One of them, seeded by the shell and the attachment's path.
                let key = self.shell.as_ref().map_or(0, |s| s.key);
                let mut r = crate::rng::Rng::new(key)
                    .fork_path(cx.env.frame.path.segments())
                    .fork(&name);
                Some(mark(found[r.below(found.len() as u64) as usize]))
            }
            "Box.at" => {
                let k = match arg("mark")? {
                    Value::None => -1,
                    v => super::interp::mark_index(v, "Mark")?,
                };
                Some(Value::Native {
                    func: "Box".into(),
                    args: vec![("i".into(), Value::Int(k))],
                })
            }
            "Mark.beside" => {
                let k = usize::try_from(super::interp::mark_index(recv?, "Mark")?).ok()?;
                let me = marks.get(k)?;
                let name = arg("name")?.to_text();
                let within = match arg("within") {
                    Some(Value::Int(n)) => *n,
                    _ => 1,
                };
                Some(Value::Bool(
                    marks.iter().any(|o| o.name == name && me.beside(o, within)),
                ))
            }
            _ => None,
        }
    }
}

impl<'a> Expander<'a> {
    /// Where the user wrote the value `e` stands for: a param's source (through params
    /// passed on by name), else the use of the component whose code this is.
    fn user_span(&self, cx: &Cx<'_, 'a>, e: &'a Expr) -> Option<Span> {
        let mut e = e;
        while let ExprKind::Paren(x) = &e.kind {
            e = x;
        }
        match (&e.kind, self.ck.table(e.span.file).names.get(&e.id)) {
            (ExprKind::Name(_), Some(NameRef::Param(_, n))) => cx.env.frame.src(n),
            _ => cx.env.frame.at,
        }
    }

    /// `error(message, at: x, notes: [...])` / `warning(...)` (docs/EXPANSION.md, "Errors
    /// from library code"): a diagnostic where the user wrote `x` (else the use of the
    /// component calling it), with the notes and a last one naming the check. Reported
    /// once per place and message (a template expanded twice reports once).
    fn report(
        &mut self,
        cx: &Cx<'_, 'a>,
        e: &'a Expr,
        error: bool,
        at: Option<&'a Expr>,
        vals: &[(String, Value)],
    ) {
        use crate::syntax::diag::Diagnostic;
        let what = if error { "error" } else { "warning" };
        let get = |n: &str| vals.iter().find(|(p, _)| p == n).map(|(_, v)| v);
        let message = match get("message") {
            Some(Value::Text(t)) => t.clone(),
            _ => {
                self.diags.push(
                    Diagnostic::error(
                        e.span,
                        format!("`{what}(...)` needs a message known at compile time"),
                    )
                    .note(
                        "it runs while the map is compiled, so its text can't read runtime state",
                    ),
                );
                return;
            }
        };
        let span = at
            .and_then(|x| self.user_span(cx, x))
            .or(cx.env.frame.at)
            .unwrap_or(e.span);
        let mut d = if error {
            Diagnostic::error(span, message)
        } else {
            Diagnostic::warning(span, message)
        };
        if let Some(Value::List(notes)) = get("notes") {
            for n in notes {
                d = d.note(n.to_text());
            }
        }
        if span != e.span {
            let by = cx
                .env
                .frame
                .comp
                .map(|c| format!("`{}`", self.ck.env.comp(c).name))
                .unwrap_or_else(|| "a check".into());
            d = d.note(format!(
                "reported by {by} ({})",
                super::explain::location(&self.ck.program.sources, e.span)
            ));
        }
        let dup = self
            .diags
            .iter()
            .any(|x| x.severity == d.severity && x.message == d.message && x.span == d.span);
        if !dup {
            self.diags.push(d);
        }
    }
}

fn runtime<'a>(r: Residual) -> Val<'a> {
    Val::V(Value::Runtime(Rc::new(r)))
}

/// The parts of a text as one value, joined with `+`. A part alone stays what it is (a number:
/// `"{n}"`); before others, the first is a text, if only an empty one, or two numbers would be
/// added up (`"{n}{n}"`).
fn joined_text(parts: Vec<Residual>) -> Residual {
    let empty = || Residual::Const(Value::Text(String::new()));
    let mut parts: Vec<Residual> = parts.into_iter().filter(|p| *p != empty()).collect();
    fn is_text(p: &Residual) -> bool {
        match p {
            Residual::Const(Value::Text(_) | Value::Rich(_))
            | Residual::Styled(..)
            | Residual::Hovered(..) => true,
            Residual::Binary(BinOp::Add, a, _) => is_text(a),
            _ => false,
        }
    }
    if parts.len() > 1 && !is_text(&parts[0]) {
        parts.insert(0, empty());
    }
    parts
        .into_iter()
        .reduce(|a, b| Residual::Binary(BinOp::Add, Box::new(a), Box::new(b)))
        .unwrap_or_else(empty)
}

/// Two pieces of text one after the other (styled, or runtime when either is).
fn then_text(a: Value, b: Value) -> Value {
    if a.is_runtime() || b.is_runtime() {
        return Value::Runtime(Rc::new(joined_text(vec![a.residual(), b.residual()])));
    }
    let mut out = a.rich().unwrap_or_default();
    crate::syntax::rich::push(&mut out, b.rich().unwrap_or_default());
    Value::Rich(out)
}
