//! The compile-time statement interpreter: `fn build(box)`, and pure user functions called
//! from markup.
//!
//! `fn build(box: Box)` runs at compile time (LANGUAGE.md §10): its statements are interpreted
//! here, and its expressions go through the expansion evaluator ([`super::eval`]), so `real`
//! arithmetic, `~`, `|` and `chance` behave exactly as they do in attributes. Supported:
//! `let`, assignment (`=`, `+=`, `-=`) to `let` variables, `if`/`else if`/`else`, `for` over a
//! range or list, `while`, `return`, calls to the component's own compile-time functions, and
//! the `Box` API (`set`, `clear`, `mark`). Everything runtime-only (`wait`, `emit`, dialogue,
//! state) is an error.
//!
//! **User functions in markup** (docs/EXPANSION.md, Q7): `lit={is_lit(3)}` runs the
//! component's own `fn is_lit` here when the function can run at compile time: it (and every
//! function it calls) reads and writes no state, uses no runtime built-ins (`party`, `player`,
//! `here`...) or runtime-only statements, calls no native function other than `chance`,
//! `effect` and `List.len`, makes no element values, and takes no `Box`. Its arguments must be
//! known too. Otherwise the call stays a runtime residual, as before. A compile-time call that
//! meets a runtime value anyway (a reactive property, a param bound to state) also falls back
//! to runtime, silently.
//!
//! Randomness is keyed like every other expression: the instance's tree path, then the label
//! `build@<offset of the expression in the fn body>`, then the enclosing loop indices
//! (`/y=3`, `/while@40=2`), then the random operator's offset inside the expression. So each
//! placed instance builds its own way, every loop iteration draws separately, and editing
//! another element never changes this one. A compile-time function call draws from its call
//! site's stream, forked by `call@<offset>` and then the same `fn@<offset>` labels.
//!
//! Runtime values in `build` (a param bound to state, `lit={burning}`; an inherited reactive
//! property) are evaluated with their **initial** state, through the `initial` lookup the
//! caller passes. That is the seam for the reactive stage, which will run `build` once per
//! state value.
//!
//! Every loop has a hard cap ([`MAX_LOOP`] iterations per loop, [`MAX_STEPS`] statements per
//! run, [`MAX_CALL_DEPTH`] nested calls), and the box is bounded ([`BOX_LIMIT`]).

use std::collections::BTreeMap;
use std::rc::Rc;

use super::eval::{Cx, Env, Frame, Val};
use super::markup::Expander;
use super::value::{self, Read, Value};
use super::{Instance, Kind, Path, PropKey, PropValue, Props, Role};
use crate::check::types::{CompId, FnRef};
use crate::check::{Checked, NameRef};
use crate::rng::Rng;
use crate::syntax::ast::{
    self, AssignOp, BinOp, Block, Expr, ExprKind, Item, Member, StmtKind, StrPart,
};
use crate::syntax::diag::Diagnostic;
use crate::syntax::source::Span;
use crate::version::registries::RegistryKind;

/// Most iterations of one `for` or `while` loop.
pub const MAX_LOOP: usize = 10_000;
/// Most statements one `build` (or one compile-time function call) may execute.
pub const MAX_STEPS: usize = 1_000_000;
/// Most nested compile-time function calls.
pub const MAX_CALL_DEPTH: usize = 32;
/// Most blocks one box may hold.
pub const MAX_BLOCKS: usize = 200_000;
/// Box coordinates must lie within `-BOX_LIMIT..=BOX_LIMIT` on every axis.
pub const BOX_LIMIT: i32 = 256;

/// The native functions a compile-time function may call (the evaluator computes them).
const COMPILE_TIME_NATIVES: [&str; 3] = ["chance", "effect", "List.len"];

/// A local box position: `(x, y, z)`, `(0, 0, 0)` is the bottom centre.
pub type BoxPos = (i32, i32, i32);

/// One block a `build` placed.
#[derive(Clone, PartialEq, Debug)]
pub struct BoxBlock {
    /// The block as written, with any state: `lantern[hanging=true]`.
    pub block: String,
    /// The `box.set` call that placed it.
    pub span: Span,
}

/// What one `build` produced: blocks and named marks, in its own coordinates.
#[derive(Clone, PartialEq, Debug, Default)]
pub struct BuildBox {
    pub blocks: BTreeMap<BoxPos, BoxBlock>,
    pub marks: BTreeMap<String, BoxPos>,
}

impl BuildBox {
    /// The bounding box of the placed blocks (`min`, `max`, both inclusive), if there are any.
    pub fn bounds(&self) -> Option<(BoxPos, BoxPos)> {
        let mut it = self.blocks.keys();
        let first = *it.next()?;
        Some(it.fold((first, first), |(lo, hi), &(x, y, z)| {
            (
                (lo.0.min(x), lo.1.min(y), lo.2.min(z)),
                (hi.0.max(x), hi.1.max(y), hi.2.max(z)),
            )
        }))
    }
}

/// Runs `build` functions. One per compilation: it holds the evaluator (and its property
/// defaults), so many builds share the setup.
pub struct Builder<'a> {
    ex: Expander<'a>,
}

/// How a statement list ended.
enum Flow {
    Next,
    Return,
    /// An error was reported (or, in a function, a runtime value was met); stop.
    Abort,
}

/// What the run is: a `build` (runtime reads resolved to their initial values, results go to
/// a box) or a compile-time function call (a runtime value means "run it at runtime instead").
enum Mode<'i> {
    Build {
        initial: &'i dyn Fn(&Read) -> Option<Value>,
    },
    Fn {
        rng: Rng,
    },
}

/// The state of one running `build` or function call.
struct Run<'a, 'i> {
    path: Path,
    frame: Rc<Frame<'a>>,
    props: Props,
    scopes: Vec<Vec<(String, Value)>>,
    loop_key: String,
    /// Start of the fn body: expression labels are offsets from here.
    body_start: u32,
    steps: usize,
    mode: Mode<'i>,
    out: BuildBox,
    /// `return x;` in a function.
    ret: Option<Value>,
    /// A function met a runtime value: the call stays runtime.
    gave_up: bool,
}

impl<'a> Builder<'a> {
    pub fn new(checked: &'a Checked, seed: u64) -> Builder<'a> {
        Builder {
            ex: Expander::new(checked, seed),
        }
    }

    /// Runs `fn build(box)` of the component instance `inst` (a [`Kind::Component`] with
    /// `build: true`). `initial` gives the initial value of each runtime read (the reactive
    /// seam). Returns the box and the errors (with an error, the box is what was built so far).
    pub fn run(
        &mut self,
        inst: &Instance,
        initial: &dyn Fn(&Read) -> Option<Value>,
    ) -> (BuildBox, Vec<crate::syntax::diag::Diagnostic>) {
        let before = self.ex.diags.len();
        let out = self.ex.run_build(inst, initial);
        let diags = self.ex.diags.split_off(before);
        (out, diags)
    }
}

impl<'a> Expander<'a> {
    fn fn_decl(&self, c: CompId, name: &str) -> Option<&'a ast::FnDecl> {
        let ck = self.ck;
        let info = ck.env.comp(c);
        let Some(Item::Component(decl)) = info
            .item
            .and_then(|i| ck.program.files[info.file.0 as usize].items.get(i))
        else {
            return None;
        };
        decl.members.iter().find_map(|m| match m {
            Member::Fn(f) if f.name.name == name => Some(f),
            _ => None,
        })
    }

    fn run_build(&mut self, inst: &Instance, initial: &dyn Fn(&Read) -> Option<Value>) -> BuildBox {
        let Kind::Component { comp, .. } = &inst.kind else {
            return BuildBox::default();
        };
        let Some(f) = self.fn_decl(*comp, "build") else {
            return BuildBox::default();
        };
        let body = &f.body;
        // Params and properties with their initial values (the reactive seam).
        let params: Vec<(String, Val<'a>)> = inst
            .attrs
            .iter()
            .filter(|a| a.role == Role::Param)
            .map(|a| (a.name.clone(), Val::V(resolve_initial(&a.value, initial))))
            .collect();
        let props: BTreeMap<PropKey, PropValue> = inst
            .props
            .iter()
            .map(|(k, p)| {
                let mut p = p.clone();
                p.value = resolve_initial(&p.value, initial);
                (k.clone(), p)
            })
            .collect();
        let props: Props = Rc::new(props);
        let mut run = Run {
            path: inst.path.clone(),
            frame: Rc::new(Frame {
                path: inst.path.clone(),
                params,
                props: props.clone(),
                comp: Some(*comp),
                rest: Vec::new(),
            }),
            props,
            scopes: vec![Vec::new()],
            loop_key: String::new(),
            body_start: body.span.start,
            steps: 0,
            mode: Mode::Build { initial },
            out: BuildBox::default(),
            ret: None,
            gave_up: false,
        };
        self.block(&mut run, body);
        run.out
    }

    // ===================== compile-time function calls =====================

    /// Whether `fn name` of component `c` can run at compile time (see the module docs).
    /// Memoised; a function on a call cycle counts as compile-time while its cycle is checked
    /// (the call depth cap stops endless recursion).
    pub(super) fn fn_is_compile_time(&mut self, c: CompId, name: &str) -> bool {
        let key = (c, name.to_string());
        if let Some(v) = self.compile_time_fns.get(&key) {
            return *v;
        }
        self.compile_time_fns.insert(key.clone(), true);
        let ok = match self.fn_decl(c, name) {
            Some(f) => {
                let takes_box = self.ck.env.comp(c).fns.get(name).is_some_and(|u| {
                    u.sig
                        .params
                        .iter()
                        .any(|p| self.ck.env.show(&p.ty) == "Box")
                });
                !takes_box
                    && f.params
                        .iter()
                        .all(|p| p.default.as_ref().is_none_or(|d| self.pure_expr(d)))
                    && self.pure_block(&f.body)
            }
            None => false,
        };
        self.compile_time_fns.insert(key, ok);
        ok
    }

    fn pure_block(&mut self, b: &'a Block) -> bool {
        b.stmts.iter().all(|s| self.pure_stmt(s))
    }

    fn pure_stmt(&mut self, s: &'a ast::Stmt) -> bool {
        match &s.kind {
            StmtKind::Let { value, .. } => self.pure_expr(value),
            StmtKind::Assign { target, value, .. } => {
                matches!(
                    self.ck.table(target.span.file).names.get(&target.id),
                    Some(NameRef::Local)
                ) && self.pure_expr(value)
            }
            StmtKind::If {
                branches,
                else_body,
            } => {
                branches
                    .iter()
                    .all(|(c, b)| self.pure_expr(c) && self.pure_block(b))
                    && else_body.as_ref().is_none_or(|b| self.pure_block(b))
            }
            StmtKind::For { iter, body, .. } => self.pure_expr(iter) && self.pure_block(body),
            StmtKind::While { cond, body } => self.pure_expr(cond) && self.pure_block(body),
            StmtKind::Return(e) => e.as_ref().is_none_or(|e| self.pure_expr(e)),
            StmtKind::Expr(e) => self.pure_expr(e),
            _ => false,
        }
    }

    fn pure_expr(&mut self, e: &'a Expr) -> bool {
        let names = &self.ck.table(e.span.file).names;
        match &e.kind {
            ExprKind::Int(_)
            | ExprKind::Real(_)
            | ExprKind::Duration(_)
            | ExprKind::Size(..)
            | ExprKind::Bool(_)
            | ExprKind::None
            | ExprKind::Id(_) => true,
            ExprKind::Str(s) => s.parts.iter().all(|p| match p {
                StrPart::Expr(x) => self.pure_expr(x),
                _ => true,
            }),
            ExprKind::Name(_) => !matches!(
                names.get(&e.id),
                Some(NameRef::State(..) | NameRef::Native(_) | NameRef::Placeholder)
            ),
            ExprKind::Member(base, _) => {
                !matches!(
                    names.get(&e.id),
                    Some(NameRef::State(..) | NameRef::Native(_) | NameRef::Ref(..))
                ) && self.pure_expr(base)
            }
            ExprKind::List(xs) | ExprKind::Choice(xs) => xs.iter().all(|x| self.pure_expr(x)),
            ExprKind::Paren(x) | ExprKind::Unary(_, x) => self.pure_expr(x),
            ExprKind::Binary(_, a, b) | ExprKind::Range { lo: a, hi: b, .. } => {
                self.pure_expr(a) && self.pure_expr(b)
            }
            ExprKind::If(c, a, b) => self.pure_expr(c) && self.pure_expr(a) && self.pure_expr(b),
            ExprKind::Call(callee, args) => {
                if !args.iter().all(|a| self.pure_expr(&a.value)) {
                    return false;
                }
                if let ExprKind::Member(base, _) = &callee.kind
                    && !self.pure_expr(base)
                {
                    return false;
                }
                match self
                    .ck
                    .table(e.span.file)
                    .calls
                    .get(&e.id)
                    .map(|i| i.target.clone())
                {
                    Some(FnRef::Native(f)) => {
                        let name = &self.ck.env.native_fns[f.0 as usize].name;
                        COMPILE_TIME_NATIVES.contains(&name.as_str())
                    }
                    Some(FnRef::User(c, n)) => {
                        matches!(callee.kind, ExprKind::Name(_)) && self.fn_is_compile_time(c, &n)
                    }
                    _ => false,
                }
            }
            ExprKind::Element(_) | ExprKind::Error => false,
        }
    }

    /// Runs `fn name` of component `c` at compile time, in the caller's component instance
    /// (`cx.env.frame`), with the arguments (named by param). `None`: it met a runtime value,
    /// or failed (the error is reported); the caller keeps the call as runtime.
    pub(super) fn run_fn(
        &mut self,
        cx: &Cx<'_, 'a>,
        c: CompId,
        name: &str,
        args: &[(String, Value)],
        rng: Rng,
        span: Span,
    ) -> Option<Value> {
        let f = self.fn_decl(c, name)?;
        if self.call_depth >= MAX_CALL_DEPTH {
            self.diags.push(
                Diagnostic::error(
                    span,
                    format!("compile-time calls are nested more than {MAX_CALL_DEPTH} deep here"),
                )
                .note(format!("does `{name}` call itself without end?")),
            );
            return None;
        }
        let errors = self.diags.len();
        let saved_picks = std::mem::take(&mut self.picks);
        self.call_depth += 1;
        let mut run = Run {
            path: cx.env.frame.path.clone(),
            frame: cx.env.frame.clone(),
            props: cx.env.frame.props.clone(),
            scopes: vec![Vec::new()],
            loop_key: String::new(),
            body_start: f.body.span.start,
            steps: 0,
            mode: Mode::Fn { rng },
            out: BuildBox::default(),
            ret: None,
            gave_up: false,
        };
        // Params in order: the argument, else the default (seeing earlier params).
        let mut ok = true;
        for p in &f.params {
            let v = match args.iter().find(|(n, _)| *n == p.name.name) {
                Some((_, v)) => Some(v.clone()),
                None => match &p.default {
                    Some(d) => self.run_eval(&mut run, d),
                    None => None,
                },
            };
            match v {
                Some(v) => run.scopes[0].push((p.name.name.clone(), v)),
                None => {
                    ok = false;
                    break;
                }
            }
        }
        if ok {
            self.block(&mut run, &f.body);
        }
        self.call_depth -= 1;
        self.picks = saved_picks;
        if run.gave_up || !ok {
            return None;
        }
        if self.diags.len() > errors {
            return Some(Value::Unknown(self.src(span).to_string()));
        }
        Some(run.ret.unwrap_or(Value::None))
    }

    // ===================== statements =====================

    fn block(&mut self, run: &mut Run<'a, '_>, b: &'a Block) -> Flow {
        run.scopes.push(Vec::new());
        let mut flow = Flow::Next;
        for s in &b.stmts {
            run.steps += 1;
            if run.steps > MAX_STEPS {
                let what = match run.mode {
                    Mode::Build { .. } => "`build`",
                    Mode::Fn { .. } => "this compile-time call",
                };
                self.error(
                    s.span,
                    format!("{what} ran more than {MAX_STEPS} statements; is a loop endless?"),
                );
                flow = Flow::Abort;
                break;
            }
            flow = self.stmt(run, s);
            if !matches!(flow, Flow::Next) {
                break;
            }
        }
        run.scopes.pop();
        flow
    }

    /// Evaluates `e` to a known value, or reports why it can't be known here (in a function:
    /// gives up quietly, so the call stays runtime).
    fn run_eval(&mut self, run: &mut Run<'a, '_>, e: &'a Expr) -> Option<Value> {
        let locals: Vec<(String, Val<'a>)> = run
            .scopes
            .iter()
            .flatten()
            .map(|(n, v)| (n.clone(), Val::V(v.clone())))
            .collect();
        let env = Env {
            frame: run.frame.clone(),
            locals: Rc::new(locals),
            loop_key: run.loop_key.clone(),
        };
        let off = e.span.start.saturating_sub(run.body_start);
        let rng = match &run.mode {
            Mode::Build { .. } => self.key(&run.path, &format!("build@{off}{}", run.loop_key)),
            Mode::Fn { rng } => rng.fork(&format!("fn@{off}{}", run.loop_key)),
        };
        let cx = Cx {
            env: &env,
            props: &run.props,
            rng,
            root: e.span.start,
        };
        let errors = self.diags.len();
        let v = self.value(&cx, e);
        self.picks.clear();
        if self.diags.len() > errors {
            return None;
        }
        let v = match &run.mode {
            Mode::Build { initial } => resolve_initial(&v, *initial),
            Mode::Fn { .. } => v,
        };
        match v {
            Value::Unknown(_) | Value::Runtime(_) => {
                if matches!(run.mode, Mode::Fn { .. }) {
                    run.gave_up = true;
                    return None;
                }
                let text = self.src(e.span).to_string();
                let mut d = Diagnostic::error(
                    e.span,
                    format!("`build` can't compute `{text}` at compile time"),
                );
                d = if text.contains(".size") {
                    d.note("`box.size` is only known for components that declare `stretch`, which layout doesn't support yet")
                } else {
                    d.note("`build` runs before the game starts: it can use params, properties, `let` variables, arithmetic, `~`, `|`, `chance` and the component's functions that use no state, but not runtime state")
                };
                self.diags.push(d);
                None
            }
            v => Some(v),
        }
    }

    fn eval_int(&mut self, run: &mut Run<'a, '_>, e: &'a Expr, what: &str) -> Option<i32> {
        match self.run_eval(run, e)? {
            Value::Int(n) => Some(n),
            v => {
                self.error(e.span, format!("{what} must be an `int`, found `{v}`"));
                None
            }
        }
    }

    fn eval_bool(&mut self, run: &mut Run<'a, '_>, e: &'a Expr) -> Option<bool> {
        match self.run_eval(run, e)? {
            Value::Bool(b) => Some(b),
            v => {
                self.error(e.span, format!("a condition must be a `bool`, found `{v}`"));
                None
            }
        }
    }

    fn stmt(&mut self, run: &mut Run<'a, '_>, s: &'a ast::Stmt) -> Flow {
        match &s.kind {
            StmtKind::Let { name, value, .. } => {
                let Some(v) = self.run_eval(run, value) else {
                    return Flow::Abort;
                };
                if let Some(scope) = run.scopes.last_mut() {
                    scope.push((name.name.clone(), v));
                }
                Flow::Next
            }
            StmtKind::Assign { target, op, value } => self.assign(run, target, *op, value),
            StmtKind::If {
                branches,
                else_body,
            } => {
                for (c, b) in branches {
                    match self.eval_bool(run, c) {
                        Some(true) => return self.block(run, b),
                        Some(false) => {}
                        None => return Flow::Abort,
                    }
                }
                match else_body {
                    Some(b) => self.block(run, b),
                    None => Flow::Next,
                }
            }
            StmtKind::For { var, iter, body } => {
                let items: Vec<Value> = match self.run_eval(run, iter) {
                    Some(Value::Range { lo, hi, inclusive }) => {
                        let hi = if inclusive {
                            i64::from(hi) + 1
                        } else {
                            i64::from(hi)
                        };
                        let n = (hi - i64::from(lo)).max(0);
                        if n > MAX_LOOP as i64 {
                            self.error(
                                iter.span,
                                format!("this `for` would run {n} times; the limit is {MAX_LOOP}"),
                            );
                            return Flow::Abort;
                        }
                        (i64::from(lo)..hi).map(|i| Value::Int(i as i32)).collect()
                    }
                    Some(Value::List(xs)) => xs,
                    Some(v) => {
                        self.error(
                            iter.span,
                            format!("`for` needs a range or a list, found `{v}`"),
                        );
                        return Flow::Abort;
                    }
                    None => return Flow::Abort,
                };
                let saved = run.loop_key.clone();
                let mut flow = Flow::Next;
                for (i, v) in items.into_iter().enumerate() {
                    run.loop_key = format!("{saved}/{}={i}", var.name);
                    run.scopes.push(vec![(var.name.clone(), v)]);
                    flow = self.block(run, body);
                    run.scopes.pop();
                    if !matches!(flow, Flow::Next) {
                        break;
                    }
                }
                run.loop_key = saved;
                flow
            }
            StmtKind::While { cond, body } => {
                let saved = run.loop_key.clone();
                let off = s.span.start.saturating_sub(run.body_start);
                let mut flow = Flow::Next;
                let mut i = 0usize;
                loop {
                    run.loop_key = format!("{saved}/while@{off}={i}");
                    match self.eval_bool(run, cond) {
                        Some(true) => {}
                        Some(false) => break,
                        None => {
                            flow = Flow::Abort;
                            break;
                        }
                    }
                    if i >= MAX_LOOP {
                        self.error(
                            s.span,
                            format!("this `while` ran {MAX_LOOP} times without its condition becoming false"),
                        );
                        flow = Flow::Abort;
                        break;
                    }
                    flow = self.block(run, body);
                    if !matches!(flow, Flow::Next) {
                        break;
                    }
                    i += 1;
                }
                run.loop_key = saved;
                flow
            }
            StmtKind::Return(e) => {
                if let Some(e) = e {
                    let Some(v) = self.run_eval(run, e) else {
                        return Flow::Abort;
                    };
                    run.ret = Some(v);
                }
                Flow::Return
            }
            StmtKind::Expr(e) => self.expr_stmt(run, e),
            StmtKind::Error => Flow::Abort,
            StmtKind::Wait(_)
            | StmtKind::WaitUntil(_)
            | StmtKind::Fork(_)
            | StmtKind::Parallel(_)
            | StmtKind::Cutscene(_)
            | StmtKind::Emit { .. }
            | StmtKind::Say { .. }
            | StmtKind::Choose(_) => {
                if matches!(run.mode, Mode::Fn { .. }) {
                    // Not reached: such functions aren't run at compile time.
                    run.gave_up = true;
                    return Flow::Abort;
                }
                let what = match &s.kind {
                    StmtKind::Wait(_) | StmtKind::WaitUntil(_) => "`wait`",
                    StmtKind::Fork(_) => "`fork`",
                    StmtKind::Parallel(_) => "`parallel`",
                    StmtKind::Cutscene(_) => "`cutscene`",
                    StmtKind::Emit { .. } => "`emit`",
                    StmtKind::Say { .. } => "a dialogue line",
                    _ => "`choose`",
                };
                self.diags.push(
                    Diagnostic::error(s.span, format!("{what} can't be used in `build`"))
                        .note("`build` runs at compile time, before anyone plays; runtime behaviour goes in handlers"),
                );
                Flow::Abort
            }
        }
    }

    fn assign(
        &mut self,
        run: &mut Run<'a, '_>,
        target: &'a Expr,
        op: AssignOp,
        value: &'a Expr,
    ) -> Flow {
        let is_local = matches!(&target.kind, ExprKind::Name(_))
            && matches!(
                self.ck.table(target.span.file).names.get(&target.id),
                Some(NameRef::Local)
            );
        let ExprKind::Name(id) = &target.kind else {
            return self.bad_target(run, target);
        };
        if !is_local {
            return self.bad_target(run, target);
        }
        let Some(rhs) = self.run_eval(run, value) else {
            return Flow::Abort;
        };
        let Some(slot) = run
            .scopes
            .iter_mut()
            .rev()
            .flat_map(|s| s.iter_mut().rev())
            .find(|(n, _)| *n == id.name)
        else {
            return self.bad_target(run, target);
        };
        let new = match op {
            AssignOp::Set => Ok(rhs),
            AssignOp::Add => value::binary(BinOp::Add, &slot.1, &rhs),
            AssignOp::Sub => value::binary(BinOp::Sub, &slot.1, &rhs),
        };
        match new {
            Ok(v) => {
                slot.1 = v;
                Flow::Next
            }
            Err(m) => {
                self.error(value.span, m);
                Flow::Abort
            }
        }
    }

    fn bad_target(&mut self, run: &mut Run<'a, '_>, target: &'a Expr) -> Flow {
        if matches!(run.mode, Mode::Fn { .. }) {
            run.gave_up = true;
            return Flow::Abort;
        }
        let text = self.src(target.span).to_string();
        self.diags.push(
            Diagnostic::error(target.span, format!("`build` can't assign to `{text}`"))
                .note("only `let` variables (and loop variables) can change in `build`; state changes at runtime"),
        );
        Flow::Abort
    }

    /// A statement that is an expression: a `Box` call, or another call.
    fn expr_stmt(&mut self, run: &mut Run<'a, '_>, e: &'a Expr) -> Flow {
        let ExprKind::Call(callee, args) = &e.kind else {
            return match self.run_eval(run, e) {
                Some(_) => Flow::Next,
                None => Flow::Abort,
            };
        };
        let ck = self.ck;
        let info = ck.table(e.span.file).calls.get(&e.id).cloned();
        let func = match info.as_ref().map(|i| &i.target) {
            Some(FnRef::Native(f)) => ck.env.native_fns[f.0 as usize].name.clone(),
            Some(FnRef::User(c, n)) => {
                let own = matches!(callee.kind, ExprKind::Name(_));
                if own && self.fn_is_compile_time(*c, n) {
                    // Called for its effect: there is none at compile time but its errors.
                    return match self.run_eval(run, e) {
                        Some(_) => Flow::Next,
                        None => Flow::Abort,
                    };
                }
                if matches!(run.mode, Mode::Fn { .. }) {
                    run.gave_up = true;
                    return Flow::Abort;
                }
                self.diags.push(
                    Diagnostic::error(e.span, format!("`build` can't call `{n}`")).note(
                        "only the component's own functions that use no state, no runtime built-ins and no `box` run at compile time; the `box` API is used in `build` itself",
                    ),
                );
                return Flow::Abort;
            }
            _ => return Flow::Abort,
        };
        // Arguments by param index (named arguments may come in any order).
        let mut by_param: BTreeMap<usize, &'a Expr> = BTreeMap::new();
        if let Some(info) = &info {
            for (i, a) in args.iter().enumerate() {
                if let Some(p) = info.args.get(i) {
                    by_param.insert(*p, &a.value);
                }
            }
        }
        let arg = |i: usize| by_param.get(&i).copied();
        match func.as_str() {
            "Box.set" | "Box.clear" | "Box.mark" if matches!(run.mode, Mode::Build { .. }) => {
                // Box.set(x, y, z, block); Box.clear(x, y, z); Box.mark(name, x, y, z).
                let first = usize::from(func == "Box.mark");
                let mut xyz = [0i32; 3];
                for (k, slot) in xyz.iter_mut().enumerate() {
                    let Some(a) = arg(first + k) else {
                        return Flow::Abort;
                    };
                    let Some(n) = self.eval_int(run, a, "a box coordinate") else {
                        return Flow::Abort;
                    };
                    if !(-BOX_LIMIT..=BOX_LIMIT).contains(&n) {
                        self.diags.push(
                            Diagnostic::error(
                                a.span,
                                format!("box coordinate {n} is outside the build box"),
                            )
                            .note(format!("coordinates in `build` go from -{BOX_LIMIT} to {BOX_LIMIT}; (0, 0, 0) is the bottom centre of the component")),
                        );
                        return Flow::Abort;
                    }
                    *slot = n;
                }
                let pos = (xyz[0], xyz[1], xyz[2]);
                match func.as_str() {
                    "Box.set" => {
                        let Some(a) = arg(3) else {
                            return Flow::Abort;
                        };
                        let Some(block) = self.block_value(run, a) else {
                            return Flow::Abort;
                        };
                        if run.out.blocks.len() >= MAX_BLOCKS && !run.out.blocks.contains_key(&pos)
                        {
                            self.error(
                                e.span,
                                format!("`build` placed more than {MAX_BLOCKS} blocks"),
                            );
                            return Flow::Abort;
                        }
                        run.out.blocks.insert(
                            pos,
                            BoxBlock {
                                block,
                                span: e.span,
                            },
                        );
                    }
                    "Box.clear" => {
                        run.out.blocks.remove(&pos);
                    }
                    _ => {
                        let Some(a) = arg(0) else {
                            return Flow::Abort;
                        };
                        let name = match self.run_eval(run, a) {
                            Some(v) => v.to_text(),
                            None => return Flow::Abort,
                        };
                        if crate::layout::spots::is_reserved(&name) {
                            // `at="center"` means the layout's own spot, so a mark of that
                            // name could never be reached.
                            self.diags.push(
                                Diagnostic::error(
                                    a.span,
                                    format!("`{name}` is a reserved spot name: a mark can't use it"),
                                )
                                .note(format!(
                                    "layouts offer these spots themselves: {}; give the mark another name",
                                    crate::layout::spots::list(crate::layout::spots::reserved())
                                )),
                            );
                            return Flow::Abort;
                        }
                        run.out.marks.insert(name, pos);
                    }
                }
                Flow::Next
            }
            _ => match self.run_eval(run, e) {
                Some(_) => Flow::Next,
                None => Flow::Abort,
            },
        }
    }

    /// A block argument: an id (`palette.stone`, `"lantern"`), checked against the registry.
    fn block_value(&mut self, run: &mut Run<'a, '_>, e: &'a Expr) -> Option<String> {
        let text = match self.run_eval(run, e)? {
            Value::Id {
                kind: RegistryKind::Block,
                id,
            }
            | Value::Text(id) => id,
            v => {
                self.error(e.span, format!("`box.set` needs a block, found `{v}`"));
                return None;
            }
        };
        let base = RegistryKind::Block.base_id(&text).to_string();
        if !RegistryKind::Block.contains(&base) {
            self.diags.push(
                Diagnostic::error(e.span, format!("`{text}` is not a Minecraft block")).note(
                    "blocks are 26.3 block ids, optionally with states: \"lantern[hanging=true]\"",
                ),
            );
            return None;
        }
        if let Err(m) = crate::world::BlockState::parse(&text) {
            self.error(e.span, m);
            return None;
        }
        Some(text)
    }
}

/// A value with its runtime reads replaced by their initial values (unchanged if it reads
/// something without one).
pub fn resolve_initial(v: &Value, initial: &dyn Fn(&Read) -> Option<Value>) -> Value {
    match v {
        Value::Runtime(r) => r.eval(initial).unwrap_or_else(|| v.clone()),
        Value::List(xs) => Value::List(xs.iter().map(|x| resolve_initial(x, initial)).collect()),
        v => v.clone(),
    }
}
