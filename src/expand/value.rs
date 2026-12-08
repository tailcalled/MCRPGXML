//! Compile-time values, and the residual expressions left where a value depends on runtime state.
//!
//! [`Value`] is what expansion computes for attributes, params and properties. Numbers follow
//! LANGUAGE.md §3: `int` is 32-bit, `real` is two-decimal fixed point ([`Fixed`], hundredths in
//! an `i32`), and both wrap and round the way Minecraft scoreboards do, because the same
//! expressions also compile to scoreboard operations: division and the real product round
//! down (floor), `%` is a floor modulo (docs/EXPANSION.md, "Numbers"). An `int` meeting a
//! `real` is widened exactly (×100).
//!
//! A value that reads runtime state (`if cleansed { 0.0 } else { 1.0 }`) can't be computed now.
//! It becomes a [`Residual`]: the expression with everything known folded into constants, and
//! the runtime reads (state, quest flags, `party.has(...)`) left as leaves. The reactive stage
//! later evaluates it once per state value ([`Residual::eval`]).
//!
//! The operators are pure functions on values ([`binary`], [`unary`]), shared by the evaluator
//! and by [`Residual::eval`], so compile-time and reactive evaluation can't disagree.

use std::fmt;
use std::rc::Rc;

use crate::syntax::ast::{BinOp, UnOp};
use crate::version::registries::RegistryKind;

/// A `real`: hundredths, so `0.45` is `Fixed(45)`. Range about ±21 million.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub struct Fixed(pub i32);

impl Fixed {
    pub const ONE: Fixed = Fixed(100);

    pub fn from_int(n: i32) -> Fixed {
        Fixed(n.wrapping_mul(100))
    }

    /// Parses a literal as written (`"0.15"`, `"2"`, `"1.5"`); at most two decimals (the checker
    /// enforces that).
    pub fn parse(text: &str) -> Option<Fixed> {
        let (neg, digits) = match text.strip_prefix('-') {
            Some(rest) => (true, rest),
            None => (false, text),
        };
        let (whole, frac) = digits.split_once('.').unwrap_or((digits, ""));
        if frac.len() > 2 || !frac.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        let w: i64 = if whole.is_empty() {
            0
        } else {
            whole.parse().ok()?
        };
        let mut f: i64 = if frac.is_empty() {
            0
        } else {
            frac.parse().ok()?
        };
        if frac.len() == 1 {
            f *= 10;
        }
        let v = w * 100 + f;
        i32::try_from(if neg { -v } else { v }).ok().map(Fixed)
    }

    /// `sin(degrees)` (`cos` with `cos: true`), rounded to hundredths. Computed with the layout's
    /// fixed polynomial ([`crate::layout::frame::sin_cos`]), so every machine gets the same value.
    pub fn sin_cos(degrees: Fixed, cos: bool) -> Fixed {
        let (s, c) = crate::layout::frame::sin_cos(f64::from(degrees.0) / 100.0);
        let v = (if cos { c } else { s } * 100.0).round() as i32;
        Fixed(v)
    }
}

impl fmt::Display for Fixed {
    /// Always two decimals (`1.50`, `-0.05`), as runtime text would print it.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let v = i64::from(self.0);
        let sign = if v < 0 { "-" } else { "" };
        let a = v.abs();
        write!(f, "{sign}{}.{:02}", a / 100, a % 100)
    }
}

/// An element a value refers to by name (its members are runtime state).
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub enum Target {
    /// `#the_road_dark`
    Id(String),
    /// `ref="lamp"` in the markup of the component instance at `owner`.
    Ref { owner: String, name: String },
    /// The element with `ref="find"` the author wrote inside another's markup:
    /// `#biscuit.find`.
    Inner { of: Box<Target>, name: String },
    /// The element a `place(...)` gives back, by its path (docs/EXPANSION.md, "Late
    /// placement").
    Placed(String),
}

impl fmt::Display for Target {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Target::Id(i) => write!(f, "#{i}"),
            Target::Ref { name, .. } => write!(f, "{name}"),
            Target::Inner { of, name } => write!(f, "{of}.{name}"),
            Target::Placed(p) => write!(f, "{p}"),
        }
    }
}

/// A kept element value (a *blueprint*, docs/EXPANSION.md, "Element values"): how many
/// elements it holds, and a handle to its unexpanded markup and the environment of whoever
/// wrote it, in the arena of the expander that made it (kept for the whole compile,
/// [`super::Expansion::builder`]). Placing it (`{x}` in markup) expands it there.
///
/// The handle is not part of what the value *is*: it is left out of `Debug` (item ids hash
/// `{:?}`, so identical items keep stacking) and of `Display`, and two blueprints are equal
/// when they hold the same number of elements, as element values were before they were kept.
/// Code that needs the markup itself asks the expander ([`BlueprintId`]).
#[derive(Clone, Copy)]
pub struct Blueprint {
    pub n: usize,
    pub id: BlueprintId,
}

/// Where a [`Blueprint`]'s markup is in its expander's arena. Only meaningful to the expander
/// that made it: a lookup elsewhere finds nothing (or other markup), so values never cross
/// expanders (one per compile).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct BlueprintId(pub(super) u32);

impl PartialEq for Blueprint {
    fn eq(&self, other: &Blueprint) -> bool {
        self.n == other.n
    }
}

impl fmt::Debug for Blueprint {
    /// Just the count: `Markup(2)`.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.n)
    }
}

/// An element in the world that a running `build` reaches (`for c in items.children`,
/// docs/EXPANSION.md, "Blueprints and instances at compile time"): the placed instance.
/// `c is ref T` tests it and `c.children` goes further down; its state is known only in the
/// game, and its params aren't readable (an element is read through its `pub` members).
#[derive(Clone, PartialEq, Debug)]
pub struct ElemView {
    pub path: super::Path,
    pub kind: super::Kind,
}

impl ElemView {
    /// Its tag, for display: the component's name, the vanilla id, the native element's name.
    pub fn tag(&self) -> String {
        match &self.kind {
            super::Kind::Component { name, .. } => name.clone(),
            super::Kind::Native(n) | super::Kind::Placeholder(n) => n.clone(),
            super::Kind::Vanilla { id, .. } => id.clone(),
            _ => String::new(),
        }
    }
}

/// A compile-time value.
#[derive(Clone, PartialEq, Debug)]
pub enum Value {
    Int(i32),
    Real(Fixed),
    Bool(bool),
    Text(String),
    /// Styled text (a `<text>` element, or text that interpolates one): LANGUAGE.md §3.
    Rich(Vec<crate::syntax::rich::Rich>),
    /// In ticks.
    Duration(i64),
    /// `7x7`: width x depth.
    Size(i32, i32),
    /// `Ending.bell`, by name.
    Enum {
        ty: String,
        variant: String,
    },
    /// A Minecraft id as written (block states included: `lantern[hanging=true]`).
    Id {
        kind: RegistryKind,
        id: String,
    },
    /// An event name (`"lit"` where an `Event` is expected).
    Event(String),
    /// An item component used as an `ItemType` (`oswins_lantern`).
    ItemComponent(String),
    /// A vanilla item as the game makes it, without an item component's tag (`emerald.vanilla`,
    /// an `ItemType`). A bare vanilla item (`emerald`, a [`Value::Id`]) is every stack of it.
    VanillaItem(String),
    /// `style={a}` / `style={[a, b]}`, by name.
    Styles(Vec<String>),
    None,
    List(Vec<Value>),
    Range {
        lo: i32,
        hi: i32,
        inclusive: bool,
    },
    /// An element, named by `#id`, `ref` or `#id.ref`.
    Ref(Target),
    /// A value built by a compile-time constructor: `effect("speed", level: 1)`.
    Native {
        func: String,
        args: Vec<(String, Value)>,
    },
    /// Elements not expanded yet (an element value, a `children` or slot param): placed where
    /// markup writes `{name}`. Shown by count; the [`Blueprint`] keeps the markup itself.
    Markup(Blueprint),
    /// An element in the world a `build` reaches (`for c in items.children`; [`ElemView`]).
    /// Only in compile-time code: never in the instance tree.
    Element(Rc<ElemView>),
    /// Depends on runtime state: built per state value by the reactive stage.
    Runtime(Rc<Residual>),
    /// Not computable: a placeholder (not defined yet) or something expansion doesn't run
    /// (a user function). The text says what it was.
    Unknown(String),
}

impl Value {
    pub fn is_runtime(&self) -> bool {
        matches!(self, Value::Runtime(_))
    }

    /// The residual form: a runtime value's expression, or a constant.
    pub fn residual(&self) -> Residual {
        match self {
            Value::Runtime(r) => (**r).clone(),
            v => Residual::Const(v.clone()),
        }
    }

    /// `x.vanilla`: the vanilla item `x` as the game makes it, without an item component's tag;
    /// the error's message when `x` isn't a vanilla item.
    pub fn vanilla_item(&self) -> Result<Value, String> {
        match self {
            Value::Id {
                kind: RegistryKind::Item,
                id,
            } => Ok(Value::VanillaItem(id.clone())),
            Value::VanillaItem(_) => Ok(self.clone()),
            Value::ItemComponent(n) => Err(format!(
                "`{n}` is an item component, which has no `.vanilla`: `.vanilla` is a vanilla item without any item component's tag (`honey_bottle.vanilla`)"
            )),
            other => Err(format!("`{other}` is not an item, so it has no `.vanilla`")),
        }
    }

    /// The value as text when interpolated into a string (`"{n} of 4"`).
    pub fn to_text(&self) -> String {
        match self {
            Value::Text(t) => t.clone(),
            Value::Rich(r) => crate::syntax::rich::plain(r),
            Value::Enum { variant, .. } => variant.clone(),
            Value::Id { id, .. } => id.clone(),
            Value::Event(e) => e.clone(),
            Value::ItemComponent(n) => n.clone(),
            other => other.to_string(),
        }
    }
}

impl Value {
    /// Text known when compiled (plain or styled) as styled text.
    pub fn rich(&self) -> Option<Vec<crate::syntax::rich::Rich>> {
        match self {
            Value::Text(t) => Some(vec![crate::syntax::rich::Rich::Text(t.clone())]),
            Value::Rich(r) => Some(r.clone()),
            _ => None,
        }
    }
}

/// Two texts known when compiled, one after the other: plain if both are, else styled.
pub fn join_text(a: &Value, b: &Value) -> Value {
    if let (Value::Text(x), Value::Text(y)) = (a, b) {
        return Value::Text(format!("{x}{y}"));
    }
    let mut r = a.rich().unwrap_or_default();
    crate::syntax::rich::push(&mut r, b.rich().unwrap_or_default());
    Value::Rich(r)
}

/// Styled text as markup: `"[Q] "<b>"now"</b>`.
fn show_rich(r: &[crate::syntax::rich::Rich]) -> String {
    use crate::syntax::rich::{Click, Rich};
    let mut out = String::new();
    for x in r {
        match x {
            Rich::Text(t) => out.push_str(&quote(t)),
            Rich::Span(st, xs) => {
                let mut tags: Vec<(String, String)> = Vec::new();
                if let Some(c) = st.color {
                    tags.push((c.to_string(), c.to_string()));
                }
                for (on, t) in [
                    (st.bold, "b"),
                    (st.italic, "i"),
                    (st.underlined, "u"),
                    (st.strikethrough, "s"),
                ] {
                    if on {
                        tags.push((t.to_string(), t.to_string()));
                    }
                }
                if let Some(h) = &st.hover {
                    tags.push((
                        format!("hover text={{<text>{}</text>}}", show_rich(h)),
                        "hover".into(),
                    ));
                }
                if let Some(c) = &st.click {
                    let (k, v) = match c {
                        Click::Run(v) => ("run", v),
                        Click::Url(v) => ("url", v),
                        Click::Copy(v) => ("copy", v),
                        Click::Suggest(v) => ("suggest", v),
                    };
                    tags.push((format!("click {k}={}", quote(v)), "click".into()));
                }
                for (open, _) in &tags {
                    out.push_str(&format!("<{open}>"));
                }
                out.push_str(&show_rich(xs));
                for (_, close) in tags.iter().rev() {
                    out.push_str(&format!("</{close}>"));
                }
            }
        }
    }
    out
}

/// Source-like text: `"spruce_planks"`, `0.45`, `Difficulty.normal`, `30s`, `[2, 3]`.
impl fmt::Display for Value {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Value::Int(n) => write!(f, "{n}"),
            Value::Real(x) => write!(f, "{x}"),
            Value::Bool(b) => write!(f, "{b}"),
            Value::Text(t) => write!(f, "{}", quote(t)),
            Value::Rich(r) => write!(f, "<text>{}</text>", show_rich(r)),
            Value::Duration(t) => write!(f, "{}", duration_text(*t)),
            Value::Size(w, d) => write!(f, "{w}x{d}"),
            Value::Enum { ty, variant } => write!(f, "{ty}.{variant}"),
            // Printed as the source writes them: items are bare names, other ids are strings.
            Value::Id {
                kind: RegistryKind::Item,
                id,
            } => write!(f, "{id}"),
            Value::Id { id, .. } | Value::Event(id) => write!(f, "{}", quote(id)),
            Value::ItemComponent(n) => write!(f, "{n}"),
            Value::VanillaItem(id) => write!(f, "{id}.vanilla"),
            Value::Styles(s) if s.len() == 1 => write!(f, "{}", s[0]),
            Value::Styles(s) => write!(f, "[{}]", s.join(", ")),
            Value::None => write!(f, "none"),
            Value::List(xs) => {
                let v: Vec<String> = xs.iter().map(Value::to_string).collect();
                write!(f, "[{}]", v.join(", "))
            }
            Value::Range { lo, hi, inclusive } => {
                write!(f, "{lo}{}{hi}", if *inclusive { "..=" } else { ".." })
            }
            Value::Ref(t) => write!(f, "{t}"),
            Value::Native { func, args } => {
                let v: Vec<String> = args
                    .iter()
                    .enumerate()
                    .map(|(i, (n, v))| {
                        if i == 0 {
                            v.to_string()
                        } else {
                            format!("{n}: {v}")
                        }
                    })
                    .collect();
                write!(f, "{func}({})", v.join(", "))
            }
            Value::Markup(b) => {
                let n = b.n;
                write!(f, "<{n} element{}>", if n == 1 { "" } else { "s" })
            }
            Value::Element(v) => write!(f, "<{}> at {}", v.tag(), v.path),
            Value::Runtime(r) => write!(f, "{r}"),
            Value::Unknown(t) => write!(f, "{t}"),
        }
    }
}

/// A string literal as source: quotes, with `"`, `\` and `{` escaped.
pub fn quote(t: &str) -> String {
    let mut s = String::with_capacity(t.len() + 2);
    s.push('"');
    for c in t.chars() {
        match c {
            '"' | '\\' | '{' => {
                s.push('\\');
                s.push(c);
            }
            c => s.push(c),
        }
    }
    s.push('"');
    s
}

/// Ticks as a duration literal, largest units first: `30s`, `1m30s`, `2s10t`, `0t`.
pub fn duration_text(ticks: i64) -> String {
    if ticks == 0 {
        return "0t".into();
    }
    let sign = if ticks < 0 { "-" } else { "" };
    let mut t = ticks.abs();
    let mut out = String::from(sign);
    for (unit, len) in [("h", 72_000), ("m", 1_200), ("s", 20), ("t", 1)] {
        if t >= len {
            out.push_str(&format!("{}{unit}", t / len));
            t %= len;
        }
    }
    out
}

// ===================== residuals =====================

/// An expression that reads runtime state, with everything compile-time already folded.
#[derive(Clone, PartialEq, Debug)]
pub enum Residual {
    Const(Value),
    /// `state name` of the component instance at path `owner`.
    State {
        owner: String,
        name: String,
    },
    /// A runtime built-in value: `party`, `player`, `here`.
    Builtin(String),
    /// An inherited property whose value is runtime (shown by its name).
    Via {
        property: String,
        value: Box<Residual>,
    },
    /// `base.field`: a runtime field (`#lens.started`, `boss.health`).
    Member(Box<Residual>, String),
    Unary(UnOp, Box<Residual>),
    Binary(BinOp, Box<Residual>, Box<Residual>),
    If(Box<Residual>, Box<Residual>, Box<Residual>),
    /// `lo..hi` with a runtime bound (only ever an error: `{% for %}` runs at compile time).
    Range(Box<Residual>, Box<Residual>, bool),
    /// Styled text around runtime text (a style element of `<text>` holding a runtime value).
    Styled(crate::syntax::rich::Style, Box<Residual>),
    /// Text (the second) with a hover text showing runtime values (the first).
    Hovered(Box<Residual>, Box<Residual>),
    /// Text (the last) with a click action (`run`, `url`, `copy`, `suggest`) whose value reads
    /// runtime values.
    Clicked(String, Box<Residual>, Box<Residual>),
    /// A call that runs at runtime: `party.has(oswins_lantern)`, or a component's function.
    Call {
        func: String,
        recv: Option<Box<Residual>>,
        args: Vec<Residual>,
        /// A user function: the instance whose source made the call (its own function when
        /// `recv` is `None`, else the component `recv` names). `None` for a built-in.
        owner: Option<String>,
        /// The param each argument fills (by index), for a user function.
        params: Vec<usize>,
    },
}

/// One runtime thing a residual reads (what the reactive stage must watch).
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub enum Read {
    State {
        owner: String,
        name: String,
    },
    /// A field of a named element: `#the_road_dark.lantern.done`.
    Field {
        of: Target,
        field: String,
    },
    Builtin(String),
    /// A runtime call, by its text.
    Call(String),
}

impl fmt::Display for Read {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Read::State { owner, name } => write!(f, "state `{name}` of {owner}"),
            Read::Field { of, field } => write!(f, "`{of}.{field}`"),
            Read::Builtin(b) => write!(f, "`{b}`"),
            Read::Call(c) => write!(f, "`{c}`"),
        }
    }
}

impl Residual {
    /// Every runtime read, sorted, without duplicates.
    pub fn reads(&self) -> Vec<Read> {
        let mut v = Vec::new();
        self.collect_reads(&mut v);
        v.sort();
        v.dedup();
        v
    }

    fn collect_reads(&self, out: &mut Vec<Read>) {
        match self {
            Residual::Const(Value::Runtime(r)) => r.collect_reads(out),
            Residual::Const(_) => {}
            Residual::State { owner, name } => out.push(Read::State {
                owner: owner.clone(),
                name: name.clone(),
            }),
            Residual::Builtin(b) => out.push(Read::Builtin(b.clone())),
            Residual::Via { value, .. } => value.collect_reads(out),
            Residual::Member(base, field) => match &**base {
                Residual::Const(Value::Ref(t)) => out.push(Read::Field {
                    of: t.clone(),
                    field: field.clone(),
                }),
                b => b.collect_reads(out),
            },
            Residual::Unary(_, a) | Residual::Styled(_, a) => a.collect_reads(out),
            Residual::Binary(_, a, b) => {
                a.collect_reads(out);
                b.collect_reads(out);
            }
            Residual::If(c, a, b) => {
                c.collect_reads(out);
                a.collect_reads(out);
                b.collect_reads(out);
            }
            Residual::Range(a, b, _) | Residual::Hovered(a, b) | Residual::Clicked(_, a, b) => {
                a.collect_reads(out);
                b.collect_reads(out);
            }
            Residual::Call { .. } => out.push(Read::Call(self.to_string())),
        }
    }

    /// Evaluates with the runtime reads supplied by `lookup` (`None`: unknown). For the
    /// reactive stage: one call per combination of state values.
    pub fn eval(&self, lookup: &dyn Fn(&Read) -> Option<Value>) -> Option<Value> {
        match self {
            Residual::Const(Value::Runtime(r)) => r.eval(lookup),
            Residual::Const(v) => Some(v.clone()),
            Residual::State { owner, name } => lookup(&Read::State {
                owner: owner.clone(),
                name: name.clone(),
            }),
            Residual::Builtin(b) => lookup(&Read::Builtin(b.clone())),
            Residual::Via { value, .. } => value.eval(lookup),
            Residual::Member(base, field) => match &**base {
                Residual::Const(Value::Ref(t)) => lookup(&Read::Field {
                    of: t.clone(),
                    field: field.clone(),
                }),
                _ => None,
            },
            Residual::Unary(op, a) => unary(*op, &a.eval(lookup)?).ok(),
            Residual::Styled(st, a) => Some(Value::Rich(vec![crate::syntax::rich::Rich::Span(
                st.clone(),
                a.eval(lookup)?.rich()?,
            )])),
            Residual::Binary(BinOp::And, a, b) => match a.eval(lookup)? {
                Value::Bool(false) => Some(Value::Bool(false)),
                Value::Bool(true) => b.eval(lookup),
                _ => None,
            },
            Residual::Binary(BinOp::Or, a, b) => match a.eval(lookup)? {
                Value::Bool(true) => Some(Value::Bool(true)),
                Value::Bool(false) => b.eval(lookup),
                _ => None,
            },
            Residual::Binary(op, a, b) => {
                let (a, b) = (a.eval(lookup)?, b.eval(lookup)?);
                // Text with a value interpolated (`"Guard {hp}"` is text + the value): the
                // value as text.
                let is_text = |v: &Value| matches!(v, Value::Text(_) | Value::Rich(_));
                if *op == BinOp::Add && is_text(&a) != is_text(&b) {
                    let t = |v: Value| {
                        if is_text(&v) {
                            v
                        } else {
                            Value::Text(v.to_text())
                        }
                    };
                    return binary(*op, &t(a), &t(b)).ok();
                }
                let zero = matches!(b, Value::Int(0) | Value::Real(Fixed(0)));
                if matches!(op, BinOp::Div | BinOp::Rem)
                    && zero
                    && matches!(a, Value::Int(_) | Value::Real(_))
                {
                    return Some(div_by_zero_runtime(&a));
                }
                binary(*op, &a, &b).ok()
            }
            Residual::If(c, a, b) => match c.eval(lookup)? {
                Value::Bool(true) => a.eval(lookup),
                Value::Bool(false) => b.eval(lookup),
                _ => None,
            },
            Residual::Hovered(h, a) => {
                let h = h.eval(lookup)?;
                let style = crate::syntax::rich::Style {
                    hover: Some(
                        h.rich()
                            .unwrap_or_else(|| vec![crate::syntax::rich::Rich::Text(h.to_text())]),
                    ),
                    ..Default::default()
                };
                Some(Value::Rich(vec![crate::syntax::rich::Rich::Span(
                    style,
                    a.eval(lookup)?.rich()?,
                )]))
            }
            Residual::Clicked(attr, v, a) => {
                let style = crate::syntax::rich::Style {
                    click: crate::syntax::rich::Click::new(attr, v.eval(lookup)?.to_text()),
                    ..Default::default()
                };
                Some(Value::Rich(vec![crate::syntax::rich::Rich::Span(
                    style,
                    a.eval(lookup)?.rich()?,
                )]))
            }
            Residual::Range(a, b, inclusive) => match (a.eval(lookup)?, b.eval(lookup)?) {
                (Value::Int(lo), Value::Int(hi)) => Some(Value::Range {
                    lo,
                    hi,
                    inclusive: *inclusive,
                }),
                _ => None,
            },
            Residual::Call { .. } => lookup(&Read::Call(self.to_string())),
        }
    }
}

/// Source-like text: `!#the_road_dark.lantern.done`, `gloom > 0.50`.
impl fmt::Display for Residual {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Residual::Const(v) => write!(f, "{v}"),
            Residual::State { name, .. } => write!(f, "{name}"),
            Residual::Builtin(b) => write!(f, "{b}"),
            Residual::Via { property, .. } => write!(f, "{property}"),
            Residual::Member(b, m) => write!(f, "{b}.{m}"),
            Residual::Unary(UnOp::Not, a) => write!(f, "!{}", paren(a)),
            Residual::Unary(UnOp::Neg, a) => write!(f, "-{}", paren(a)),
            Residual::Binary(op, a, b) => write!(f, "{} {} {}", paren(a), op.text(), paren(b)),
            Residual::If(c, a, b) => write!(f, "if {c} {{ {a} }} else {{ {b} }}"),
            Residual::Styled(st, a) => {
                let shown = show_rich(&[crate::syntax::rich::Rich::Span(
                    st.clone(),
                    vec![crate::syntax::rich::Rich::Text("\u{1}".into())],
                )]);
                write!(
                    f,
                    "<text>{}</text>",
                    shown.replace("\"\u{1}\"", &format!("{{{a}}}"))
                )
            }
            Residual::Hovered(h, a) => {
                write!(f, "<text><hover text={{{h}}}>{{{a}}}</hover></text>")
            }
            Residual::Clicked(attr, v, a) => {
                write!(f, "<text><click {attr}={{{v}}}>{{{a}}}</click></text>")
            }
            Residual::Range(a, b, inc) => {
                write!(
                    f,
                    "{}{}{}",
                    paren(a),
                    if *inc { "..=" } else { ".." },
                    paren(b)
                )
            }
            Residual::Call {
                func, recv, args, ..
            } => {
                let name = func.rsplit('.').next().unwrap_or(func);
                let a: Vec<String> = args.iter().map(Residual::to_string).collect();
                match recv {
                    Some(r) => write!(f, "{r}.{name}({})", a.join(", ")),
                    None => write!(f, "{name}({})", a.join(", ")),
                }
            }
        }
    }
}

fn paren(r: &Residual) -> String {
    match r {
        Residual::Binary(..) | Residual::If(..) => format!("({r})"),
        r => r.to_string(),
    }
}

// ===================== operators =====================

/// Floor division, as Minecraft's scoreboard `/=` does (`Math.floorDiv`, verified against the
/// 26.3 server: docs/research/minecraft-tech.md, "Scoreboard arithmetic"). `b != 0`.
fn floor_div(a: i64, b: i64) -> i64 {
    let q = a / b;
    if a % b != 0 && ((a < 0) != (b < 0)) {
        q - 1
    } else {
        q
    }
}

/// Floor modulo, as scoreboard `%=` does (`Math.floorMod`: the result has the sign of `b`).
fn floor_mod(a: i64, b: i64) -> i64 {
    a - b * floor_div(a, b)
}

/// `real * real` exactly as the runtime computes it in 32-bit scoreboards (the contract for the
/// script compiler, docs/EXPANSION.md "Numbers"): split both operands into whole and
/// hundredths parts with floor division (`x = 100*xw + xf`, `0 <= xf < 100`), then
/// `floor(x*y/100) = x*yw + xw*yf + floor(xf*yf/100)`. Every product but `x*yw` fits in 32
/// bits, and wrapping `x*yw` wraps the result the same way, so this equals the exact product
/// floored to hundredths, wrapped to 32 bits. Only 32-bit wrapping operations are used here, as
/// a check of the contract; [`binary`] computes the same thing in 64 bits.
pub fn real_mul_32(x: i32, y: i32) -> i32 {
    let (xw, xf) = (x.div_euclid(100), x.rem_euclid(100));
    let (yw, yf) = (y.div_euclid(100), y.rem_euclid(100));
    x.wrapping_mul(yw)
        .wrapping_add(xw.wrapping_mul(yf))
        .wrapping_add(xf * yf / 100)
}

/// What a scoreboard division or modulo by zero leaves: the command fails and the score keeps
/// the left operand (verified against the 26.3 server). Compile-time evaluation reports a
/// known division by zero as an error instead; this is for values computed per runtime state.
fn div_by_zero_runtime(a: &Value) -> Value {
    a.clone()
}

/// Wraps to 32 bits, as a scoreboard does.
fn wrap(v: i64) -> i32 {
    v as i32
}

/// Both sides as reals, if both are numbers and at least one is real.
fn as_reals(a: &Value, b: &Value) -> Option<(i64, i64)> {
    match (a, b) {
        (Value::Real(x), Value::Real(y)) => Some((i64::from(x.0), i64::from(y.0))),
        (Value::Int(x), Value::Real(y)) => Some((i64::from(*x) * 100, i64::from(y.0))),
        (Value::Real(x), Value::Int(y)) => Some((i64::from(x.0), i64::from(*y) * 100)),
        _ => None,
    }
}

/// `a op b` on known values. `&&`, `||` and `~` are handled by the evaluator (they don't
/// always evaluate both sides, or draw); `&&`/`||` on two bools work here too. The error is a
/// short reason ("division by zero").
pub fn binary(op: BinOp, a: &Value, b: &Value) -> Result<Value, String> {
    use BinOp::*;
    use Value::*;
    let mismatch = || {
        Err(format!(
            "`{}` can't combine `{a}` and `{b}` at compile time",
            op.text()
        ))
    };
    match op {
        And | Or => match (a, b) {
            (Bool(x), Bool(y)) => Ok(Bool(if op == And { *x && *y } else { *x || *y })),
            _ => mismatch(),
        },
        Coalesce => Ok(if *a == None { b.clone() } else { a.clone() }),
        Eq | Ne => {
            let eq = match as_reals(a, b) {
                Some((x, y)) => x == y,
                _ => a == b,
            };
            Ok(Bool(eq == (op == Eq)))
        }
        Lt | Le | Gt | Ge => {
            let (x, y) = match (a, b) {
                (Int(x), Int(y)) => (i64::from(*x), i64::from(*y)),
                (Duration(x), Duration(y)) => (*x, *y),
                _ => match as_reals(a, b) {
                    Some(p) => p,
                    _ => return mismatch(),
                },
            };
            Ok(Bool(match op {
                Lt => x < y,
                Le => x <= y,
                Gt => x > y,
                _ => x >= y,
            }))
        }
        Add | Sub | Mul | Div | Rem => {
            if let (Int(x), Int(y)) = (a, b) {
                let (x, y) = (i64::from(*x), i64::from(*y));
                if matches!(op, Div | Rem) && y == 0 {
                    return Err("division by zero".into());
                }
                return Ok(Int(wrap(match op {
                    Add => x + y,
                    Sub => x - y,
                    Mul => x * y,
                    Div => floor_div(x, y),
                    _ => floor_mod(x, y),
                })));
            }
            if let Some((x, y)) = as_reals(a, b) {
                if op == Div && y == 0 {
                    return Err("division by zero".into());
                }
                return match op {
                    Add => Ok(Real(Fixed(wrap(x + y)))),
                    Sub => Ok(Real(Fixed(wrap(x - y)))),
                    // In 128 bits: an int widened to real times a real can exceed 64.
                    Mul => Ok(Real(Fixed(
                        (i128::from(x) * i128::from(y)).div_euclid(100) as i32
                    ))),
                    Div => Ok(Real(Fixed(wrap(floor_div(x * 100, y))))),
                    _ => mismatch(),
                };
            }
            match (op, a, b) {
                (Add, Duration(x), Duration(y)) => Ok(Duration(x + y)),
                (Sub, Duration(x), Duration(y)) => Ok(Duration(x - y)),
                (Add, Text(x), Text(y)) => Ok(Text(format!("{x}{y}"))),
                (Add, Text(_) | Rich(_), Text(_) | Rich(_)) => Ok(join_text(a, b)),
                (Mul, Int(n), Duration(d)) | (Mul, Duration(d), Int(n)) => {
                    Ok(Duration(d * i64::from(*n)))
                }
                (Mul, Real(r), Duration(d)) | (Mul, Duration(d), Real(r)) => {
                    Ok(Duration(floor_div(d * i64::from(r.0), 100)))
                }
                (Div, Duration(_), Int(0)) | (Div, Duration(_), Real(Fixed(0))) => {
                    Err("division by zero".into())
                }
                (Div, Duration(d), Int(n)) => Ok(Duration(floor_div(*d, i64::from(*n)))),
                (Div, Duration(d), Real(r)) => Ok(Duration(floor_div(d * 100, i64::from(r.0)))),
                _ => mismatch(),
            }
        }
        Random => mismatch(),
    }
}

pub fn unary(op: UnOp, a: &Value) -> Result<Value, String> {
    match (op, a) {
        (UnOp::Not, Value::Bool(b)) => Ok(Value::Bool(!b)),
        (UnOp::Neg, Value::Int(n)) => Ok(Value::Int(n.wrapping_neg())),
        (UnOp::Neg, Value::Real(x)) => Ok(Value::Real(Fixed(x.0.wrapping_neg()))),
        (UnOp::Neg, Value::Duration(t)) => Ok(Value::Duration(-t)),
        _ => Err(format!("can't apply `{}` to `{a}`", unary_text(op))),
    }
}

fn unary_text(op: UnOp) -> &'static str {
    match op {
        UnOp::Not => "!",
        UnOp::Neg => "-",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use BinOp::*;

    fn r(s: &str) -> Value {
        Value::Real(Fixed::parse(s).unwrap())
    }

    #[test]
    fn fixed_parses_and_prints_two_decimals() {
        assert_eq!(Fixed::parse("0.45"), Some(Fixed(45)));
        assert_eq!(Fixed::parse("1.5"), Some(Fixed(150)));
        assert_eq!(Fixed::parse("2"), Some(Fixed(200)));
        assert_eq!(Fixed::parse("0.001"), None);
        assert_eq!(Fixed(150).to_string(), "1.50");
        assert_eq!(Fixed(-5).to_string(), "-0.05");
    }

    #[test]
    fn int_arithmetic_floors_like_scoreboards() {
        let i = Value::Int;
        assert_eq!(binary(Div, &i(7), &i(2)), Ok(i(3)));
        assert_eq!(binary(Div, &i(-7), &i(2)), Ok(i(-4)));
        assert_eq!(binary(Rem, &i(-7), &i(3)), Ok(i(2)));
        assert_eq!(binary(Div, &i(1), &i(0)), Err("division by zero".into()));
        assert_eq!(binary(Add, &i(i32::MAX), &i(1)), Ok(i(i32::MIN)));
    }

    #[test]
    fn real_arithmetic_is_fixed_point_rounding_down() {
        // 0.3 * 0.4 = 0.12; 0.33 * 0.5 = 0.165 -> 0.16; -0.33 * 0.5 -> -0.17 (floor).
        assert_eq!(binary(Mul, &r("0.3"), &r("0.4")), Ok(r("0.12")));
        assert_eq!(binary(Mul, &r("0.33"), &r("0.5")), Ok(r("0.16")));
        assert_eq!(binary(Mul, &r("-0.33"), &r("0.5")), Ok(r("-0.17")));
        assert_eq!(binary(Div, &r("1.0"), &r("3.0")), Ok(r("0.33")));
        assert_eq!(binary(Add, &r("0.3"), &Value::Int(1)), Ok(r("1.3")));
        assert_eq!(binary(Sub, &r("1.0"), &r("0.45")), Ok(r("0.55")));
    }

    #[test]
    fn comparisons_widen_ints() {
        assert_eq!(binary(Gt, &r("1.0"), &r("0.5")), Ok(Value::Bool(true)));
        assert_eq!(binary(Eq, &Value::Int(1), &r("1.0")), Ok(Value::Bool(true)));
        assert_eq!(
            binary(Le, &Value::Int(3), &Value::Int(2)),
            Ok(Value::Bool(false))
        );
        assert!(binary(Lt, &Value::Text("a".into()), &Value::Int(1)).is_err());
    }

    #[test]
    fn durations_scale_and_print() {
        assert_eq!(
            binary(Mul, &Value::Int(3), &Value::Duration(20)),
            Ok(Value::Duration(60))
        );
        assert_eq!(
            binary(Mul, &r("1.5"), &Value::Duration(20)),
            Ok(Value::Duration(30))
        );
        assert_eq!(duration_text(600), "30s");
        assert_eq!(duration_text(1_800), "1m30s");
        assert_eq!(duration_text(50), "2s10t");
        assert_eq!(duration_text(72_000), "1h");
    }

    #[test]
    fn text_joins_verbatim() {
        assert_eq!(
            binary(Add, &Value::Text("a  ".into()), &Value::Text("b".into())),
            Ok(Value::Text("a  b".into()))
        );
        assert_eq!(quote("say \"hi\" {x}"), r#""say \"hi\" \{x}""#);
    }

    #[test]
    fn division_and_modulo_match_scoreboards_for_every_sign() {
        // Math.floorDiv / Math.floorMod, as `scoreboard players operation` uses them.
        let i = Value::Int;
        for (a, b, q, m) in [
            (7, 2, 3, 1),
            (-7, 2, -4, 1),
            (7, -2, -4, -1),
            (-7, -2, 3, -1),
            (6, -3, -2, 0),
            (-6, 3, -2, 0),
        ] {
            assert_eq!(binary(Div, &i(a), &i(b)), Ok(i(q)), "{a} / {b}");
            assert_eq!(binary(Rem, &i(a), &i(b)), Ok(i(m)), "{a} % {b}");
        }
        // Overflow wraps like the scoreboard's 32-bit ints.
        assert_eq!(binary(Div, &i(i32::MIN), &i(-1)), Ok(i(i32::MIN)));
        assert_eq!(binary(Mul, &i(65_536), &i(65_536)), Ok(i(0)));
        // Known at compile time, division by zero is an error; computed for a runtime state,
        // it does what the failed scoreboard command does: keeps the left operand.
        assert!(binary(Rem, &i(5), &i(0)).is_err());
        let r = Residual::Binary(
            Div,
            Box::new(Residual::Const(i(9))),
            Box::new(Residual::State {
                owner: "m".into(),
                name: "n".into(),
            }),
        );
        assert_eq!(r.eval(&|_| Some(i(0))), Some(i(9)));
        assert_eq!(r.eval(&|_| Some(i(-2))), Some(i(-5)));
    }

    #[test]
    fn real_product_in_32_bits_matches_the_exact_product() {
        let exact =
            |x: i32, y: i32| match binary(Mul, &Value::Real(Fixed(x)), &Value::Real(Fixed(y))) {
                Ok(Value::Real(Fixed(v))) => v,
                other => panic!("{other:?}"),
            };
        let edge = [
            0,
            1,
            -1,
            99,
            -99,
            100,
            -100,
            12_345,
            -12_345,
            46_341,
            -46_341,
            46_300,
            1_000_000,
            -7_777_777,
            i32::MAX,
            i32::MIN,
            i32::MAX - 1,
            i32::MIN + 1,
        ];
        for &x in &edge {
            for &y in &edge {
                assert_eq!(real_mul_32(x, y), exact(x, y), "{x} * {y} hundredths");
            }
        }
        // 463.00 * 463.00 overflows a naive 32-bit hundredths product; the split doesn't.
        assert_eq!(real_mul_32(46_300, 46_300), 21_436_900);
        // And a pseudo-random sweep (fixed seed, so the test is deterministic).
        let mut r = crate::rng::Rng::new(9);
        for _ in 0..20_000 {
            let x = r.below(1 << 32) as u32 as i32;
            let y = r.below(1 << 32) as u32 as i32;
            assert_eq!(real_mul_32(x, y), exact(x, y), "{x} * {y}");
        }
    }

    #[test]
    fn residual_reads_and_evaluates_per_state() {
        // gloom > 0.5, where gloom = if cleansed { 0.0 } else { 1.0 }
        let gloom = Residual::Via {
            property: "gloom".into(),
            value: Box::new(Residual::If(
                Box::new(Residual::State {
                    owner: "m/fen".into(),
                    name: "cleansed".into(),
                }),
                Box::new(Residual::Const(r("0.0"))),
                Box::new(Residual::Const(r("1.0"))),
            )),
        };
        let cond = Residual::Binary(Gt, Box::new(gloom), Box::new(Residual::Const(r("0.5"))));
        assert_eq!(cond.to_string(), "gloom > 0.50");
        assert_eq!(
            cond.reads(),
            vec![Read::State {
                owner: "m/fen".into(),
                name: "cleansed".into()
            }]
        );
        let with = |v: bool| move |_: &Read| Some(Value::Bool(v));
        assert_eq!(cond.eval(&with(true)), Some(Value::Bool(false)));
        assert_eq!(cond.eval(&with(false)), Some(Value::Bool(true)));
    }
}
