//! The compile-time statement interpreter, and the `build` stage that uses it.
//!
//! `fn build(box: Box)` runs at compile time (LANGUAGE.md §10): its statements are interpreted
//! here, and its expressions go through the expansion evaluator ([`super::eval`]), so `real`
//! arithmetic, `~`, `|` and `chance` behave exactly as they do in attributes. Supported:
//! `let`, assignment (`=`, `+=`, `-=`) to `let` variables, `if`/`else if`/`else`, `for` over a
//! range or list, `while`, `return`, and the `Box` API (`set`, `clear`, `mark`). Everything
//! runtime-only (`wait`, `emit`, dialogue, calls to the component's own functions) is an error.
//!
//! Randomness is keyed like every other expression: the instance's tree path, then the label
//! `build@<offset of the expression in the fn body>`, then the enclosing loop indices
//! (`/y=3`, `/while@40=2`), then the random operator's offset inside the expression. So each
//! placed instance builds its own way, every loop iteration draws separately, and editing
//! another element never changes this one.
//!
//! Runtime values (a param bound to state, `lit={burning}`; an inherited reactive property)
//! are evaluated with their **initial** state, through the `initial` lookup the caller passes.
//! That is the seam for the reactive stage, which will run `build` once per state value.
//!
//! Every loop has a hard cap ([`MAX_LOOP`] iterations per loop, [`MAX_STEPS`] statements per
//! build), and the box is bounded ([`BOX_LIMIT`]).

use std::collections::BTreeMap;
use std::rc::Rc;

use super::eval::{Cx, Env, Frame, Val};
use super::markup::Expander;
use super::value::{self, Read, Value};
use super::{Instance, Kind, Path, PropKey, PropValue, Props, Role};
use crate::check::types::FnRef;
use crate::check::{Checked, NameRef};
use crate::syntax::ast::{self, AssignOp, BinOp, Block, Expr, ExprKind, Item, Member, StmtKind};
use crate::syntax::diag::Diagnostic;
use crate::syntax::source::Span;
use crate::version::registries::RegistryKind;

/// Most iterations of one `for` or `while` loop.
pub const MAX_LOOP: usize = 10_000;
/// Most statements one `build` may execute.
pub const MAX_STEPS: usize = 1_000_000;
/// Most blocks one box may hold.
pub const MAX_BLOCKS: usize = 200_000;
/// Box coordinates must lie within `-BOX_LIMIT..=BOX_LIMIT` on every axis.
pub const BOX_LIMIT: i32 = 256;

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
    /// An error was reported; stop this build.
    Abort,
}

/// The state of one running `build`.
struct Run<'a, 'i> {
    path: Path,
    frame: Rc<Frame<'a>>,
    props: Props,
    scopes: Vec<Vec<(String, Value)>>,
    loop_key: String,
    /// Start of the fn body: expression labels are offsets from here.
    body_start: u32,
    steps: usize,
    initial: &'i dyn Fn(&Read) -> Option<Value>,
    out: BuildBox,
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
    ) -> (BuildBox, Vec<Diagnostic>) {
        let before = self.ex.diags.len();
        let out = self.run_inner(inst, initial);
        let diags = self.ex.diags.split_off(before);
        (out, diags)
    }

    fn run_inner(&mut self, inst: &Instance, initial: &dyn Fn(&Read) -> Option<Value>) -> BuildBox {
        let Kind::Component { comp, .. } = &inst.kind else {
            return BuildBox::default();
        };
        let ck = self.ex.ck;
        let info = ck.env.comp(*comp);
        let Some(Item::Component(decl)) = info
            .item
            .and_then(|i| ck.program.files[info.file.0 as usize].items.get(i))
        else {
            return BuildBox::default();
        };
        let Some(body) = decl.members.iter().find_map(|m| match m {
            Member::Fn(f) if f.name.name == "build" => Some(&f.body),
            _ => None,
        }) else {
            return BuildBox::default();
        };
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
        let mut run = Run {
            path: inst.path.clone(),
            frame: Rc::new(Frame {
                path: inst.path.clone(),
                params,
            }),
            props: Rc::new(props),
            scopes: vec![Vec::new()],
            loop_key: String::new(),
            body_start: body.span.start,
            steps: 0,
            initial,
            out: BuildBox::default(),
        };
        self.block(&mut run, body);
        run.out
    }

    fn block(&mut self, run: &mut Run<'a, '_>, b: &'a Block) -> Flow {
        run.scopes.push(Vec::new());
        let mut flow = Flow::Next;
        for s in &b.stmts {
            run.steps += 1;
            if run.steps > MAX_STEPS {
                self.ex.error(
                    s.span,
                    format!("`build` ran more than {MAX_STEPS} statements; is a loop endless?"),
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

    /// Evaluates `e` to a known value, or reports why it can't be known here.
    fn eval(&mut self, run: &Run<'a, '_>, e: &'a Expr) -> Option<Value> {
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
        let label = format!(
            "build@{}{}",
            e.span.start.saturating_sub(run.body_start),
            run.loop_key
        );
        let cx = Cx {
            env: &env,
            props: &run.props,
            rng: self.ex.key(&run.path, &label),
            root: e.span.start,
        };
        let errors = self.ex.diags.len();
        let v = self.ex.value(&cx, e);
        self.ex.picks.clear();
        if self.ex.diags.len() > errors {
            return None;
        }
        match resolve_initial(&v, run.initial) {
            Value::Unknown(_) | Value::Runtime(_) => {
                let text = self.ex.src(e.span).to_string();
                let mut d = Diagnostic::error(
                    e.span,
                    format!("`build` can't compute `{text}` at compile time"),
                );
                d = if text.contains(".size") {
                    d.note("`box.size` is only known for components that declare `stretch`, which layout doesn't support yet")
                } else {
                    d.note("`build` runs before the game starts: it can use params, properties, `let` variables, arithmetic, `~`, `|` and `chance`, but not runtime state or the component's functions")
                };
                self.ex.diags.push(d);
                None
            }
            v => Some(v),
        }
    }

    fn eval_int(&mut self, run: &Run<'a, '_>, e: &'a Expr, what: &str) -> Option<i32> {
        match self.eval(run, e)? {
            Value::Int(n) => Some(n),
            v => {
                self.ex
                    .error(e.span, format!("{what} must be an `int`, found `{v}`"));
                None
            }
        }
    }

    fn eval_bool(&mut self, run: &Run<'a, '_>, e: &'a Expr) -> Option<bool> {
        match self.eval(run, e)? {
            Value::Bool(b) => Some(b),
            v => {
                self.ex
                    .error(e.span, format!("a condition must be a `bool`, found `{v}`"));
                None
            }
        }
    }

    fn stmt(&mut self, run: &mut Run<'a, '_>, s: &'a ast::Stmt) -> Flow {
        match &s.kind {
            StmtKind::Let { name, value, .. } => {
                let Some(v) = self.eval(run, value) else {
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
                let items: Vec<Value> = match self.eval(run, iter) {
                    Some(Value::Range { lo, hi, inclusive }) => {
                        let hi = if inclusive {
                            i64::from(hi) + 1
                        } else {
                            i64::from(hi)
                        };
                        let n = (hi - i64::from(lo)).max(0);
                        if n > MAX_LOOP as i64 {
                            self.ex.error(
                                iter.span,
                                format!("this `for` would run {n} times; the limit is {MAX_LOOP}"),
                            );
                            return Flow::Abort;
                        }
                        (i64::from(lo)..hi).map(|i| Value::Int(i as i32)).collect()
                    }
                    Some(Value::List(xs)) => xs,
                    Some(v) => {
                        self.ex.error(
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
                        self.ex.error(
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
            StmtKind::Return(_) => Flow::Return,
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
                let what = match &s.kind {
                    StmtKind::Wait(_) | StmtKind::WaitUntil(_) => "`wait`",
                    StmtKind::Fork(_) => "`fork`",
                    StmtKind::Parallel(_) => "`parallel`",
                    StmtKind::Cutscene(_) => "`cutscene`",
                    StmtKind::Emit { .. } => "`emit`",
                    StmtKind::Say { .. } => "a dialogue line",
                    _ => "`choose`",
                };
                self.ex.diags.push(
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
                self.ex.ck.table(target.span.file).names.get(&target.id),
                Some(NameRef::Local)
            );
        let ExprKind::Name(id) = &target.kind else {
            return self.bad_target(target);
        };
        if !is_local {
            return self.bad_target(target);
        }
        let Some(rhs) = self.eval(run, value) else {
            return Flow::Abort;
        };
        let Some(slot) = run
            .scopes
            .iter_mut()
            .rev()
            .flat_map(|s| s.iter_mut().rev())
            .find(|(n, _)| *n == id.name)
        else {
            return self.bad_target(target);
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
                self.ex.error(value.span, m);
                Flow::Abort
            }
        }
    }

    fn bad_target(&mut self, target: &'a Expr) -> Flow {
        let text = self.ex.src(target.span).to_string();
        self.ex.diags.push(
            Diagnostic::error(target.span, format!("`build` can't assign to `{text}`"))
                .note("only `let` variables (and loop variables) can change in `build`; state changes at runtime"),
        );
        Flow::Abort
    }

    /// A statement that is an expression: a `Box` call, or a call that would run at runtime.
    fn expr_stmt(&mut self, run: &mut Run<'a, '_>, e: &'a Expr) -> Flow {
        let ExprKind::Call(_, args) = &e.kind else {
            return match self.eval(run, e) {
                Some(_) => Flow::Next,
                None => Flow::Abort,
            };
        };
        let ck = self.ex.ck;
        let info = ck.table(e.span.file).calls.get(&e.id).cloned();
        let func = match info.as_ref().map(|i| &i.target) {
            Some(FnRef::Native(f)) => ck.env.native_fns[f.0 as usize].name.clone(),
            Some(FnRef::User(_, n)) => {
                self.ex.diags.push(
                    Diagnostic::error(e.span, format!("`build` can't call `{n}` yet")).note(
                        "functions run at runtime; only the `box` API runs in `build` for now",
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
            "Box.set" | "Box.clear" | "Box.mark" => {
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
                        self.ex.diags.push(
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
                            self.ex.error(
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
                        let name = match self.eval(run, a) {
                            Some(v) => v.to_text(),
                            None => return Flow::Abort,
                        };
                        run.out.marks.insert(name, pos);
                    }
                }
                Flow::Next
            }
            _ => match self.eval(run, e) {
                Some(_) => Flow::Next,
                None => Flow::Abort,
            },
        }
    }

    /// A block argument: an id (`palette.stone`, `"lantern"`), checked against the registry.
    fn block_value(&mut self, run: &Run<'a, '_>, e: &'a Expr) -> Option<String> {
        let text = match self.eval(run, e)? {
            Value::Id {
                kind: RegistryKind::Block,
                id,
            }
            | Value::Text(id) => id,
            v => {
                self.ex
                    .error(e.span, format!("`box.set` needs a block, found `{v}`"));
                return None;
            }
        };
        let base = RegistryKind::Block.base_id(&text).to_string();
        if !RegistryKind::Block.contains(&base) {
            self.ex.diags.push(
                Diagnostic::error(e.span, format!("`{text}` is not a Minecraft block")).note(
                    "blocks are 26.3 block ids, optionally with states: \"lantern[hanging=true]\"",
                ),
            );
            return None;
        }
        if let Err(m) = crate::world::BlockState::parse(&text) {
            self.ex.error(e.span, m);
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
