//! A small RML program as data: what [`super::generate`] makes, [`super::shrink`] makes smaller, and
//! [`Program::source`] writes as RML.
//!
//! A program is one component rooted in a `<record>` (it takes no space, so hundreds fit in one
//! map), perhaps with a second one inside it that has functions, states and events of its own. Its
//! state `t` is the **trace**: `mark(k)` makes it `t * 31 + k` and gives `k` back, so the order in
//! which things happen ends up in one number.

use std::fmt::Write;

/// What a value is.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub enum Base {
    Int,
    Real,
    Bool,
    Mood,
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub struct Ty {
    pub base: Base,
    pub opt: bool,
}

impl Ty {
    pub const INT: Ty = Ty::of(Base::Int);
    pub const REAL: Ty = Ty::of(Base::Real);
    pub const BOOL: Ty = Ty::of(Base::Bool);
    pub const MOOD: Ty = Ty::of(Base::Mood);

    pub const fn of(base: Base) -> Ty {
        Ty { base, opt: false }
    }

    pub fn optional(self) -> Ty {
        Ty { opt: true, ..self }
    }

    pub fn text(self) -> String {
        let b = match self.base {
            Base::Int => "int",
            Base::Real => "real",
            Base::Bool => "bool",
            Base::Mood => "Mood",
        };
        format!("{b}{}", if self.opt { "?" } else { "" })
    }

    /// The plainest value.
    pub fn zero(self) -> Expr {
        Expr::Lit(
            match self.base {
                _ if self.opt => "none",
                Base::Int => "0",
                Base::Real => "0.0",
                Base::Bool => "false",
                Base::Mood => "Mood.calm",
            }
            .into(),
            self,
        )
    }
}

/// The program's name in its chat lines, before it has one: hundreds are in one map.
const ME: char = '\u{1}';

/// The enum every program may use.
pub const MOOD: &str = "enum Mood { calm, angry, sad }\n";
pub const MOODS: [&str; 3] = ["calm", "angry", "sad"];

#[derive(Clone, PartialEq, Debug)]
pub enum Expr {
    Lit(String, Ty),
    /// A local, param or state (`c.n`: one of the inner component's).
    Name(String, Ty),
    /// `!x`, `-x`.
    Un(&'static str, Box<Expr>),
    /// `(a op b)`, and its type.
    Bin(&'static str, Box<Expr>, Box<Expr>, Ty),
    /// `(if c { a } else { b })`
    If(Box<Expr>, Box<Expr>, Box<Expr>),
    /// `a ?? b`
    Or(Box<Expr>, Box<Expr>),
    /// `(a | b | c)`
    Pick(Vec<Expr>),
    Call(Call, Ty),
}

#[derive(Clone, PartialEq, Debug)]
pub struct Call {
    /// `mark`, `c.ask`.
    pub f: String,
    /// In the order written; a name makes it a named argument.
    pub args: Vec<(Option<String>, Expr)>,
}

#[derive(Clone, PartialEq, Debug)]
pub enum Stmt {
    /// Whether the type is written.
    Let(String, Ty, bool, Expr),
    Set(String, &'static str, Expr),
    If(Vec<(Expr, Vec<Stmt>)>, Vec<Stmt>),
    /// `for i in lo..hi`
    For(String, Expr, Expr, Vec<Stmt>),
    /// `while <name> < <turns> && cond { <name> += 1; ... }`, after `let <name> = 0;`.
    While(String, i32, Expr, Vec<Stmt>),
    Return(Option<Expr>),
    Wait(u32),
    /// `wait if a { 2t } else if b { 3t } else { 4t };`
    WaitIf(Vec<(Expr, u32)>, u32),
    Until(Expr),
    Call(Call),
    Fork(Call),
    Emit(Vec<Expr>),
    Parallel(Vec<Stmt>),
    /// `party.say("...")` (or `player?.tell`), with the values it shows.
    Say(bool, Vec<Expr>),
}

/// What an `fn`, `on` or `when` is.
#[derive(Clone, PartialEq, Debug)]
pub enum Head {
    Fn {
        name: String,
        ret: Option<Ty>,
    },
    /// `on ping`
    On,
    When {
        value: Expr,
        changes: bool,
    },
}

#[derive(Clone, PartialEq, Debug)]
pub struct Code {
    pub head: Head,
    pub policy: Option<&'static str>,
    pub params: Vec<(String, Ty)>,
    pub body: Vec<Stmt>,
}

impl Code {
    pub fn name(&self) -> Option<&str> {
        match &self.head {
            Head::Fn { name, .. } => Some(name),
            _ => None,
        }
    }
}

#[derive(Clone, PartialEq, Debug, Default)]
pub struct Comp {
    pub states: Vec<(String, Ty, Expr)>,
    pub codes: Vec<Code>,
}

/// Something that happens to the program from outside.
#[derive(Clone, PartialEq, Debug)]
pub struct Run {
    /// Before this tick (0: right after the load).
    pub tick: u64,
    pub who: Option<usize>,
    pub what: Act,
}

#[derive(Clone, PartialEq, Debug)]
pub enum Act {
    Call(String),
    Leave,
    /// Picks an option of the question shown last.
    Answer(String),
}

/// How long a generated program is watched.
pub const TICKS: u64 = 40;

/// The players of every program.
pub const PLAYERS: [&str; 2] = ["alex", "bo"];

#[derive(Clone, PartialEq, Debug, Default)]
pub struct Program {
    pub main: Comp,
    /// `<inner ref="c">` in it; `ping` from there runs `on:ping={...}`, then `on ping`.
    pub inner: Option<Comp>,
    /// The function bound with `on:ping`.
    pub bound: Option<String>,
    pub runs: Vec<Run>,
    pub ticks: u64,
}

impl Expr {
    pub fn ty(&self) -> Ty {
        match self {
            Expr::Lit(_, t) | Expr::Name(_, t) | Expr::Bin(_, _, _, t) | Expr::Call(_, t) => *t,
            Expr::Un(_, x) => x.ty(),
            Expr::If(_, a, _) => a.ty(),
            Expr::Or(a, _) => Ty::of(a.ty().base),
            Expr::Pick(xs) => xs[0].ty(),
        }
    }

    pub fn text(&self) -> String {
        match self {
            Expr::Lit(s, _) | Expr::Name(s, _) => s.clone(),
            Expr::Un(op, x) => format!("{op}({})", x.text()),
            Expr::Bin(op, a, b, _) => format!("({} {op} {})", a.text(), b.text()),
            Expr::If(c, a, b) => {
                format!(
                    "(if {} {{ {} }} else {{ {} }})",
                    c.text(),
                    a.text(),
                    b.text()
                )
            }
            Expr::Or(a, b) => format!("({} ?? {})", a.text(), b.text()),
            Expr::Pick(xs) => {
                let v: Vec<String> = xs.iter().map(Expr::text).collect();
                format!("({})", v.join(" | "))
            }
            Expr::Call(c, _) => c.text(),
        }
    }

    /// Without the parentheses around the whole.
    fn bare(&self) -> String {
        let t = self.text();
        match self {
            Expr::Bin(..) | Expr::If(..) | Expr::Or(..) | Expr::Pick(_) => {
                t[1..t.len() - 1].to_string()
            }
            _ => t,
        }
    }

    /// Every part, itself first.
    pub fn walk(&self, f: &mut dyn FnMut(&Expr)) {
        f(self);
        match self {
            Expr::Lit(..) | Expr::Name(..) => {}
            Expr::Un(_, x) => x.walk(f),
            Expr::Bin(_, a, b, _) | Expr::Or(a, b) => {
                a.walk(f);
                b.walk(f);
            }
            Expr::If(c, a, b) => {
                c.walk(f);
                a.walk(f);
                b.walk(f);
            }
            Expr::Pick(xs) => xs.iter().for_each(|x| x.walk(f)),
            Expr::Call(c, _) => c.args.iter().for_each(|(_, x)| x.walk(f)),
        }
    }
}

impl Call {
    pub fn text(&self) -> String {
        let args: Vec<String> = self
            .args
            .iter()
            .map(|(n, x)| match n {
                Some(n) => format!("{n}: {}", x.bare()),
                None => x.bare(),
            })
            .collect();
        format!("{}({})", self.f, args.join(", "))
    }
}

impl Stmt {
    /// The expressions written in it (not in the statements inside it).
    pub fn exprs(&self) -> Vec<&Expr> {
        match self {
            Stmt::Let(.., e) | Stmt::Set(_, _, e) | Stmt::Until(e) | Stmt::Return(Some(e)) => {
                vec![e]
            }
            Stmt::While(_, _, e, _) => vec![e],
            Stmt::If(bs, _) => bs.iter().map(|(c, _)| c).collect(),
            Stmt::For(_, a, b, _) => vec![a, b],
            Stmt::WaitIf(bs, _) => bs.iter().map(|(c, _)| c).collect(),
            Stmt::Call(c) | Stmt::Fork(c) => c.args.iter().map(|(_, x)| x).collect(),
            Stmt::Emit(xs) | Stmt::Say(_, xs) => xs.iter().collect(),
            Stmt::Return(None) | Stmt::Wait(_) | Stmt::Parallel(_) => Vec::new(),
        }
    }

    /// The blocks in it.
    pub fn blocks(&self) -> Vec<&Vec<Stmt>> {
        match self {
            Stmt::If(bs, e) => bs.iter().map(|(_, b)| b).chain([e]).collect(),
            Stmt::For(.., b) | Stmt::While(.., b) | Stmt::Parallel(b) => vec![b],
            _ => Vec::new(),
        }
    }

    pub fn walk(&self, f: &mut dyn FnMut(&Stmt)) {
        f(self);
        for b in self.blocks() {
            b.iter().for_each(|s| s.walk(f));
        }
    }

    fn write(&self, out: &mut String, depth: usize) {
        let pad = "    ".repeat(depth);
        let block = |out: &mut String, b: &[Stmt]| {
            out.push_str("{\n");
            b.iter().for_each(|s| s.write(out, depth + 1));
            out.push_str(&pad);
            out.push('}');
        };
        out.push_str(&pad);
        let line = match self {
            Stmt::Let(n, t, true, e) => format!("let {n}: {} = {};", t.text(), e.bare()),
            Stmt::Let(n, _, false, e) => format!("let {n} = {};", e.bare()),
            Stmt::Set(n, op, e) => format!("{n} {op} {};", e.bare()),
            Stmt::Return(Some(e)) => format!("return {};", e.bare()),
            Stmt::Return(None) => "return;".into(),
            Stmt::Wait(n) => format!("wait {n}t;"),
            Stmt::WaitIf(bs, last) => {
                let mut s = String::from("wait ");
                for (c, n) in bs {
                    let _ = write!(s, "if {} {{ {n}t }} else ", c.bare());
                }
                format!("{s}{{ {last}t }};")
            }
            Stmt::Until(e) => format!("wait until {};", e.bare()),
            Stmt::Call(c) => format!("{};", c.text()),
            Stmt::Fork(c) => format!("fork {};", c.text()),
            Stmt::Emit(xs) => {
                let v: Vec<String> = xs.iter().map(Expr::bare).collect();
                format!("emit ping({});", v.join(", "))
            }
            Stmt::Say(all, xs) => {
                let v: Vec<String> = xs.iter().map(|x| format!("{{{}}}", x.bare())).collect();
                let to = if *all { "party.say" } else { "player?.tell" };
                format!("{to}(\"{ME}: {}\");", v.join(" "))
            }
            Stmt::If(bs, other) => {
                for (i, (c, b)) in bs.iter().enumerate() {
                    let _ = write!(out, "{}if {} ", if i > 0 { " else " } else { "" }, c.bare());
                    block(out, b);
                }
                if !other.is_empty() {
                    out.push_str(" else ");
                    block(out, other);
                }
                out.push('\n');
                return;
            }
            Stmt::For(v, a, b, body) => {
                let _ = write!(out, "for {v} in {}..{} ", a.text(), b.text());
                block(out, body);
                out.push('\n');
                return;
            }
            Stmt::While(v, n, c, body) => {
                let _ = write!(
                    out,
                    "let {v} = 0;\n{pad}while {v} < {n} && {} {{\n",
                    c.text()
                );
                let _ = writeln!(out, "{pad}    {v} += 1;");
                body.iter().for_each(|s| s.write(out, depth + 1));
                out.push_str(&pad);
                out.push_str("}\n");
                return;
            }
            Stmt::Parallel(b) => {
                out.push_str("parallel ");
                block(out, b);
                out.push('\n');
                return;
            }
        };
        out.push_str(&line);
        out.push('\n');
    }
}

impl Comp {
    fn write(&self, out: &mut String, name: &str, markup: &str) {
        let _ = writeln!(out, "component {name}() {{\n    {markup}");
        for (n, t, v) in &self.states {
            let _ = writeln!(out, "    pub state {n}: {} = {};", t.text(), v.bare());
        }
        for c in &self.codes {
            let policy = c.policy.map(|p| format!("{p} ")).unwrap_or_default();
            let params: Vec<String> = c
                .params
                .iter()
                .map(|(n, t)| format!("{n}: {}", t.text()))
                .collect();
            let params = params.join(", ");
            let head = match &c.head {
                Head::Fn { name, ret } => {
                    let ret = ret.map(|t| format!(" -> {}", t.text())).unwrap_or_default();
                    format!("pub {policy}fn {name}({params}){ret}")
                }
                Head::On => format!("{policy}on ping({params})"),
                Head::When { value, changes } => {
                    let ch = if *changes { " changes" } else { "" };
                    format!("{policy}when {}{ch}", value.bare())
                }
            };
            let _ = writeln!(out, "    {head} {{");
            c.body.iter().for_each(|s| s.write(out, 2));
            out.push_str("    }\n");
        }
        out.push_str("}\n");
    }
}

impl Program {
    /// Its components as RML, called `name` and (the inner one) `name_in`.
    pub fn source(&self, name: &str) -> String {
        let mut out = String::new();
        let mut markup = "<record/>".to_string();
        if let Some(c) = &self.inner {
            c.write(&mut out, &format!("{name}_in"), "<record/>");
            let on = match &self.bound {
                Some(f) => format!(" on:ping={{{f}}}"),
                None => String::new(),
            };
            markup = format!("<record><{name}_in ref=\"c\"{on}/></record>");
        }
        self.main.write(&mut out, name, &markup);
        out.replace(ME, name)
    }

    /// What happens to it, as `// run:` lines.
    pub fn script(&self) -> String {
        let mut out = String::new();
        for r in &self.runs {
            let who = r.who.map_or("server", |p| PLAYERS[p]);
            let what = match &r.what {
                Act::Call(f) => f.clone(),
                Act::Leave => "leave".into(),
                Act::Answer(a) => format!("answer {a}"),
            };
            let _ = writeln!(out, "// run: {} {who} {what}", r.tick);
        }
        let _ = writeln!(out, "// ticks: {}", self.ticks);
        out
    }

    pub fn comps(&self) -> impl Iterator<Item = &Comp> {
        self.inner.iter().chain([&self.main])
    }
}
