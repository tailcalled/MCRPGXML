//! Expressions, with the compile-time evaluator's operators ([`value::binary`],
//! [`value::unary`]): left to right, and only the side that is needed of `&&`, `||`, `??`, `if`.

use super::{Halt, Machine, Rolls, What};
use crate::check::types::FnRef;
use crate::check::{Conversion, NameRef};
use crate::expand::Path;
use crate::expand::value::{self, Fixed, Residual, Target, Value};
use crate::syntax::ast::{self, BinOp, Expr, ExprKind, StrPart};

/// Where an expression is evaluated: the component instance, and the call it is in (its locals
/// and player; none for a `when` value or a default).
pub(super) struct Cx {
    pub inst: Path,
    pub call: Option<u32>,
}

/// A player as a value.
fn player_value(p: usize) -> Value {
    Value::Native {
        func: "player".into(),
        args: vec![("number".into(), Value::Int(p as i32))],
    }
}

fn player_of(v: &Value) -> Option<usize> {
    match v {
        Value::Native { func, args } if func == "player" => match args.first()?.1 {
            Value::Int(p) => Some(p as usize),
            _ => None,
        },
        _ => None,
    }
}

impl<'a> Machine<'a> {
    pub(super) fn eval(&mut self, cx: &Cx, e: &'a Expr) -> Result<Value, Halt> {
        let ck = self.ck;
        if let (ExprKind::Str(_), Some(Conversion::Enum(en, i))) =
            (&e.kind, ck.table(e.span.file).conversions.get(&e.id))
        {
            return Ok(self.variant(*en, *i));
        }
        let v = self.plain(cx, e)?;
        Ok(match (ck.table(e.span.file).conversions.get(&e.id), v) {
            (Some(Conversion::IntToReal), Value::Int(n)) => Value::Real(Fixed::from_int(n)),
            // A `bool?` read as a condition: none is false.
            (Some(Conversion::AbsentFalse), Value::None) => Value::Bool(false),
            (_, v) => v,
        })
    }

    fn variant(&self, en: crate::check::types::EnumId, i: usize) -> Value {
        let e = &self.ck.env.enums[en.0 as usize];
        Value::Enum {
            ty: e.name.clone(),
            variant: e.variants[i].clone(),
        }
    }

    fn plain(&mut self, cx: &Cx, e: &'a Expr) -> Result<Value, Halt> {
        Ok(match &e.kind {
            ExprKind::Int(n) => Value::Int(*n as i32),
            ExprKind::Real(r) => match Fixed::parse(r) {
                Some(x) => Value::Real(x),
                None => return self.unsupported(e.span, "this number"),
            },
            ExprKind::Duration(d) => Value::Duration(d.ticks),
            ExprKind::Bool(b) => Value::Bool(*b),
            ExprKind::None => Value::None,
            ExprKind::Str(s) => {
                let mut out = String::new();
                for p in &s.parts {
                    match p {
                        StrPart::Lit(t, _) => out.push_str(t),
                        StrPart::Expr(x) => out.push_str(&self.eval(cx, x)?.to_text()),
                    }
                }
                Value::Text(out)
            }
            ExprKind::Name(_) | ExprKind::Id(_) => self.name(cx, e)?,
            ExprKind::Member(base, _) => self.member(cx, e, base)?,
            ExprKind::Paren(x) | ExprKind::Opt(x) => self.eval(cx, x)?,
            ExprKind::List(xs) => {
                let mut out = Vec::new();
                for x in xs {
                    out.push(self.eval(cx, x)?);
                }
                Value::List(out)
            }
            ExprKind::Range { lo, hi, inclusive } => {
                match (self.eval(cx, lo)?, self.eval(cx, hi)?) {
                    (Value::Int(lo), Value::Int(hi)) => Value::Range {
                        lo,
                        hi,
                        inclusive: *inclusive,
                    },
                    _ => return self.unsupported(e.span, "this range"),
                }
            }
            ExprKind::Unary(op, x) => {
                let v = self.eval(cx, x)?;
                value::unary(*op, &v).map_err(|m| Halt::Unsupported(e.span, m))?
            }
            ExprKind::If(c, a, b) => {
                if self.eval(cx, c)? == Value::Bool(true) {
                    self.eval(cx, a)?
                } else {
                    self.eval(cx, b)?
                }
            }
            ExprKind::Binary(BinOp::And, a, b) => match self.eval(cx, a)? {
                Value::Bool(true) => self.eval(cx, b)?,
                _ => Value::Bool(false),
            },
            ExprKind::Binary(BinOp::Or, a, b) => match self.eval(cx, a)? {
                Value::Bool(true) => Value::Bool(true),
                _ => self.eval(cx, b)?,
            },
            ExprKind::Binary(BinOp::Coalesce, a, b) => match self.eval(cx, a)? {
                Value::None => self.eval(cx, b)?,
                v => v,
            },
            ExprKind::Binary(BinOp::Random, a, b) => {
                let (a, b) = (self.eval(cx, a)?, self.eval(cx, b)?);
                let (a, b) = match (a, b) {
                    (Value::Int(x), b @ Value::Real(_)) => (Value::Real(Fixed::from_int(x)), b),
                    (a @ Value::Real(_), Value::Int(x)) => (a, Value::Real(Fixed::from_int(x))),
                    p => p,
                };
                if self.rolls == Rolls::Low { a } else { b }
            }
            ExprKind::Binary(op, a, b) => {
                let (a, b) = (self.eval(cx, a)?, self.eval(cx, b)?);
                self.operator(*op, &a, &b)
                    .map_err(|m| Halt::Unsupported(e.span, m))?
            }
            ExprKind::Choice(xs) => {
                let x = match self.rolls {
                    Rolls::Low => xs.first(),
                    Rolls::High => xs.last(),
                };
                match x {
                    Some(x) => self.eval(cx, x)?,
                    None => Value::None,
                }
            }
            ExprKind::Call(callee, args) => self.call_value(cx, e, callee, args)?,
            ExprKind::Is(..) | ExprKind::Size(..) | ExprKind::Element(_) | ExprKind::Error => {
                return self.unsupported(e.span, "this expression");
            }
        })
    }

    /// `a op b` in the running game: dividing by zero leaves the left operand.
    pub(super) fn operator(&self, op: BinOp, a: &Value, b: &Value) -> Result<Value, String> {
        let zero = matches!(b, Value::Int(0) | Value::Real(Fixed(0)));
        if zero && matches!(op, BinOp::Div | BinOp::Rem) {
            return Ok(match (a, b) {
                (Value::Int(x), Value::Real(_)) => Value::Real(Fixed::from_int(*x)),
                _ => a.clone(),
            });
        }
        value::binary(op, a, b)
    }

    fn name(&mut self, cx: &Cx, e: &'a Expr) -> Result<Value, Halt> {
        let ck = self.ck;
        let name = match &e.kind {
            ExprKind::Name(n) => &n.name,
            ExprKind::Id(i) => return Ok(Value::Ref(Target::Id(i.name.clone()))),
            _ => return self.unsupported(e.span, "this name"),
        };
        Ok(match ck.table(e.span.file).names.get(&e.id) {
            Some(NameRef::Local) => {
                let call = cx.call.and_then(|c| self.calls.get(&c));
                let found = call.and_then(|c| c.locals.iter().rev().find(|(n, _)| n == name));
                match found {
                    Some((_, v)) => v.clone(),
                    None => return self.unsupported(e.span, "this name"),
                }
            }
            Some(NameRef::Param(_, p)) => {
                let n = self.nodes.get(&cx.inst);
                match n.and_then(|n| n.attr(p)).map(|a| a.value.clone()) {
                    Some(Value::Runtime(r)) => self.residual(&r, e)?,
                    Some(v) => v,
                    None => return self.unsupported(e.span, "this param"),
                }
            }
            Some(NameRef::State(_, s)) => self.read_state(&cx.inst, s, e)?,
            Some(NameRef::Ref(_, r)) => Value::Ref(Target::Ref {
                owner: cx.inst.to_string(),
                name: r.clone(),
            }),
            Some(NameRef::Let(c, n)) => match crate::check::let_decl(ck, *c, n) {
                Some(l) => {
                    let cx = Cx {
                        inst: cx.inst.clone(),
                        call: None,
                    };
                    self.eval(&cx, &l.value)?
                }
                None => return self.unsupported(e.span, "this name"),
            },
            Some(NameRef::Native(n)) if n == "player" => {
                match cx.call.and_then(|c| self.player(c)) {
                    Some(p) => player_value(p),
                    None => Value::None,
                }
            }
            Some(NameRef::Native(n)) if n == "party" => Value::Native {
                func: "party".into(),
                args: Vec::new(),
            },
            _ => return self.unsupported(e.span, "this name"),
        })
    }

    /// A value that follows the state (a param's), now.
    fn residual(&self, r: &Residual, e: &'a Expr) -> Result<Value, Halt> {
        match r.eval(&|r| self.known(r)) {
            Some(v) => Ok(v),
            None => self.unsupported(e.span, "what this param follows"),
        }
    }

    fn read_state(&self, inst: &Path, name: &str, e: &'a Expr) -> Result<Value, Halt> {
        match self.states.get(&(inst.clone(), name.to_string())) {
            Some(v) => Ok(v.clone()),
            None => self.unsupported(e.span, "this state"),
        }
    }

    /// The component instance or element a value names.
    pub(super) fn element(&self, v: &Value) -> Option<Path> {
        match v {
            Value::Ref(t) => self.index.target(t),
            _ => None,
        }
    }

    fn member(&mut self, cx: &Cx, e: &'a Expr, base: &'a Expr) -> Result<Value, Halt> {
        let ck = self.ck;
        match ck.table(e.span.file).names.get(&e.id) {
            Some(NameRef::Variant(en, i)) => Ok(self.variant(*en, *i)),
            Some(NameRef::State(_, s)) => {
                let v = self.eval(cx, base)?;
                if v == Value::None {
                    return Ok(v);
                }
                match self.element(&v) {
                    Some(p) => self.read_state(&p, s, e),
                    None => self.unsupported(e.span, "a state of this"),
                }
            }
            Some(NameRef::Let(c, n)) => {
                let v = self.eval(cx, base)?;
                match (self.element(&v), crate::check::let_decl(ck, *c, n)) {
                    (Some(inst), Some(l)) => self.eval(&Cx { inst, call: None }, &l.value),
                    _ => self.unsupported(e.span, "this member"),
                }
            }
            _ => self.unsupported(e.span, "this member"),
        }
    }

    // --- calls --------------------------------------------------------------------------------

    fn call_value(
        &mut self,
        cx: &Cx,
        e: &'a Expr,
        callee: &'a Expr,
        args: &'a [ast::Arg],
    ) -> Result<Value, Halt> {
        let ck = self.ck;
        let Some(info) = ck.table(e.span.file).calls.get(&e.id) else {
            return self.unsupported(e.span, "this call");
        };
        match &info.target {
            FnRef::User(c, n) => {
                if self.can_wait(*c, &super::Body::Fn(n.clone())) {
                    return self.unsupported(e.span, "the result of a function that waits");
                }
                let Some(start) = self.user_call(cx, e, callee, args)? else {
                    return Ok(Value::None);
                };
                let v = self.start(start)?;
                self.after_call(cx)?;
                Ok(v.unwrap_or(Value::None))
            }
            FnRef::Native(id) => {
                let name = &ck.env.native_fns[id.0 as usize].name;
                self.native(cx, e, name, callee, args)
            }
            FnRef::Unknown => self.unsupported(e.span, "this call"),
        }
    }

    /// A built-in. What only acts on the world is written down; what reads it is unsupported.
    fn native(
        &mut self,
        cx: &Cx,
        e: &'a Expr,
        name: &str,
        callee: &'a Expr,
        args: &'a [ast::Arg],
    ) -> Result<Value, Halt> {
        let on = match &callee.kind {
            ExprKind::Member(base, _) => Some(self.eval(cx, base)?),
            _ => None,
        };
        if on == Some(Value::None) {
            return Ok(Value::None);
        }
        let mut vals = Vec::new();
        for a in args {
            let v = self.eval(cx, &a.value)?;
            if v == Value::None && matches!(a.value.kind, ExprKind::Opt(_)) {
                return Ok(v);
            }
            vals.push(v);
        }
        let text = |i: usize| vals.get(i).map(Value::to_text).unwrap_or_default();
        match name {
            "Party.say" => self.chat_all(&text(0)),
            "Player.tell" => {
                if let Some(p) = on.as_ref().and_then(player_of) {
                    self.chat_to(p, &text(0));
                }
            }
            "Party.size" => {
                let n = self.players.iter().filter(|p| p.online).count();
                return Ok(Value::Int(n as i32));
            }
            "chance" => {
                let p = match vals.first() {
                    Some(Value::Real(p)) => p.0,
                    Some(Value::Int(p)) => p.saturating_mul(100),
                    _ => return self.unsupported(e.span, "this chance"),
                };
                return Ok(Value::Bool(match self.rolls {
                    Rolls::Low => p > 0,
                    Rolls::High => p >= 100,
                }));
            }
            _ => {
                let returns = ck_returns(self, e);
                if returns {
                    return self.unsupported(e.span, "a built-in that reads the world");
                }
                let on = on.map(|v| format!("{v}.")).unwrap_or_default();
                let short = name.rsplit('.').next().unwrap_or(name);
                let args: Vec<String> = vals.iter().map(Value::to_string).collect();
                self.event(What::World(format!("{on}{short}({})", args.join(", "))));
            }
        }
        Ok(Value::None)
    }
}

/// Whether the call `e` gives a value.
fn ck_returns(m: &Machine<'_>, e: &Expr) -> bool {
    let ty = m.ck.table(e.span.file).expr_types.get(&e.id);
    !matches!(ty, None | Some(crate::check::types::Ty::Unit))
}
