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
//! Randomness follows the same rule as markup (docs/EXPANSION.md, "Randomness"): each random
//! expression in a `build` or function body has one shuffle bag for the whole map
//! ([`super::bags`]), shared by every instance, loop iteration and call, drawn in execution
//! order. The build stage runs builds in tree order after expansion, continuing expansion's
//! bags.
//!
//! Runtime values in `build` (a param bound to state, `lit={burning}`; an inherited reactive
//! property) are evaluated through the `lookup` the caller passes: the build stage
//! ([`crate::build`]) gives true/false and enum state the value of the variant being drawn
//! and nothing else, so any other runtime value the build uses stays runtime and is an error
//! where it is used (`runtime_read_in_build`), as are `chance(...)` and `a~b` with runtime
//! arguments (docs/SCRIPT.md, "Reactive blocks", "What a build may read"). For a component
//! whose runtime code writes its box, the build stage gives every runtime value its initial
//! value instead.
//!
//! Every loop has a hard cap ([`crate::limits::LOOP`] iterations per loop,
//! [`crate::limits::STATEMENTS`] statements per run, [`crate::limits::CALL_DEPTH`] nested
//! calls, [`crate::limits::BUILD_BLOCKS`] blocks), and the box is bounded ([`BOX_LIMIT`]).

use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;

use super::bags::Bags;
use super::eval::{Cx, Env, Frame, Val};
use super::markup::Expander;
use super::value::{self, Read, Value};
use super::{Instance, Kind, PropKey, PropValue, Props, Role};
use crate::check::types::{CompId, FnRef};
use crate::check::{Checked, NameRef};
use crate::syntax::ast::{self, AssignOp, BinOp, Block, Expr, ExprKind, Item, Member, StmtKind};
use crate::syntax::diag::Diagnostic;
use crate::syntax::source::Span;
use crate::version::registries::RegistryKind;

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
    /// The text of the signs `box.sign` placed (in lines of styled text).
    pub signs: BTreeMap<BoxPos, Vec<Vec<crate::syntax::rich::Rich>>>,
    /// `box.footing`: columns filled from `(x, y, z)` down to the ground at realize, by
    /// `(x, z)`: the top y and the block.
    pub footings: BTreeMap<(i32, i32), (i32, String)>,
    /// `box.pave`: the blocks (in `blocks`, so the build's extent covers them: y -1 of the box
    /// they were paved in) that replace the ground's top block in their column at realize,
    /// wherever the ground is there (paving follows the ground instead of making a platform).
    pub paves: BTreeSet<BoxPos>,
    /// An attachment's `shell.claim`s: stretches of wall the shell keeps free of windows.
    pub claims: Vec<Claim>,
}

/// A stretch of a building's wall an attachment claims (`shell.claim`): the shell plans no
/// window there. In the building's frame.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Claim {
    /// The wall cells.
    pub cells: Vec<(i32, i32)>,
    /// The heights claimed (inclusive), from the mark's level.
    pub y0: i32,
    pub y1: i32,
}

/// One of a building's marks, as an attachment's build sees it (docs/STRUCTURES.md,
/// "Attachments"), in the building's frame.
#[derive(Clone, PartialEq, Debug)]
pub struct ShellMark {
    pub name: String,
    /// The floor it belongs to (windows, doors, floor edges): 0 the ground floor, 1 the one
    /// above, -1 a cellar.
    pub floor: Option<i32>,
    /// The cell just outside the mark, at its level: (0, 0, 0) of `box.at(mark)`.
    pub origin: BoxPos,
    /// Out of the building: `box.at(mark)` faces this way (its front, -z, points out).
    pub dir: crate::structure::Dir,
    pub cx: MarkCx,
    /// Which wall of the building it is on (`front`, `back`, `left`, `right`; `top` for the
    /// ridge, `all` for a floor's edge).
    pub side: &'static str,
    /// Along the mark (its +x), the way to the building's front: 1, -1, or 0 (a mark on the
    /// front or back wall).
    pub toward_front: i32,
}

impl ShellMark {
    /// A position of `box.at(mark)` in the building's frame.
    pub fn at(&self, (x, y, z): BoxPos) -> BoxPos {
        let (rx, rz) = self.dir.cw().step();
        let (bx, bz) = self.dir.opposite().step();
        let (ox, oy, oz) = self.origin;
        (ox + x * rx + z * bx, oy + y, oz + x * rz + z * bz)
    }

    /// The turn of blocks placed in `box.at(mark)`.
    pub fn turn(&self) -> crate::world::Turn {
        crate::world::Turn::facing(self.dir.name()).unwrap_or(crate::world::Turn::NONE)
    }

    /// Where along its wall it is (the coordinate that varies along it) and the wall's line.
    fn along(&self) -> (i32, i32) {
        let (x, _, z) = self.origin;
        if self.dir.axis() == "z" {
            (x, z)
        } else {
            (z, x)
        }
    }

    /// Whether `other` is on the same wall and level, within `within` cells along it.
    pub fn beside(&self, other: &ShellMark, within: i32) -> bool {
        let (a, line) = self.along();
        let (b, oline) = other.along();
        self.dir == other.dir
            && line == oline
            && self.origin.1 == other.origin.1
            && (a - b).abs() <= within
            && self.origin != other.origin
    }
}

/// The shell an attachment's build is run against: the marks it may ask for. Layout runs
/// each attachment twice: first before the shell has windows (to collect its claims: no
/// `window` marks yet, and nothing it places is kept), then with everything.
#[derive(Clone, PartialEq, Debug, Default)]
pub struct ShellCx {
    pub marks: Vec<ShellMark>,
    /// Seeds `shell.mark(name)`'s pick (with the attachment's path).
    pub key: u64,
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

    /// Moves everything in the box by `(dx, dz)` (a building's plan moving in its frame).
    pub fn shift(&mut self, dx: i32, dz: i32) {
        let c = |(x, y, z): BoxPos| (x + dx, y, z + dz);
        self.blocks = std::mem::take(&mut self.blocks)
            .into_iter()
            .map(|(p, b)| (c(p), b))
            .collect();
        for p in self.marks.values_mut() {
            *p = c(*p);
        }
        self.signs = std::mem::take(&mut self.signs)
            .into_iter()
            .map(|(p, s)| (c(p), s))
            .collect();
        self.footings = std::mem::take(&mut self.footings)
            .into_iter()
            .map(|((x, z), f)| ((x + dx, z + dz), f))
            .collect();
        self.paves = std::mem::take(&mut self.paves).into_iter().map(c).collect();
        for cl in &mut self.claims {
            for (x, z) in &mut cl.cells {
                (*x, *z) = (*x + dx, *z + dz);
            }
        }
    }
}

/// What a `build` runs in.
#[derive(Clone, Debug)]
pub enum RunsIn {
    /// Its own box, before anything is laid out.
    Box,
    /// An attachment: its building's shell, while the building is laid out.
    Shell(Rc<ShellCx>),
    /// A positioned build: its laid-out box, on the finished ground.
    Ground(Rc<super::late::GroundCx>),
    /// A road's build: an area's roads, on the finished ground.
    Roads(Rc<crate::roads::Network>),
}

/// Runs `build` functions. One per compilation: expansion's expander, kept, with its bags,
/// property defaults and the markup of every element value ([`super::value::Blueprint`]).
pub struct Builder<'a> {
    pub(super) ex: Expander<'a>,
}

impl std::fmt::Debug for Builder<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Builder").finish_non_exhaustive()
    }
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
    Fn,
}

/// The state of one running `build` or function call.
struct Run<'a, 'i> {
    frame: Rc<Frame<'a>>,
    props: Props,
    /// Every `let` and loop variable in scope, the innermost last: shared with the environments
    /// of the expressions evaluated (a list in one isn't copied for each).
    locals: Rc<Vec<(String, Val<'a>)>>,
    /// Where each open scope starts in `locals`.
    scopes: Vec<usize>,
    steps: usize,
    mode: Mode<'i>,
    out: BuildBox,
    /// `return x;` in a function.
    ret: Option<Value>,
    /// A function met a runtime value: the call stays runtime.
    gave_up: bool,
}

impl<'a> Run<'a, '_> {
    fn open(&mut self) {
        self.scopes.push(self.locals.len());
    }

    fn close(&mut self) {
        if let Some(n) = self.scopes.pop() {
            Rc::make_mut(&mut self.locals).truncate(n);
        }
    }

    fn define(&mut self, name: &str, v: Value) {
        Rc::make_mut(&mut self.locals).push((name.to_string(), Val::V(v)));
    }

    /// The environment of an expression here.
    fn env(&self) -> Env<'a> {
        Env {
            frame: self.frame.clone(),
            locals: self.locals.clone(),
        }
    }
}

impl<'a> Builder<'a> {
    /// A builder with full bags (tests; the build stage continues expansion's,
    /// [`super::Expansion::builder`]).
    pub fn new(checked: &'a Checked, seed: u64) -> Builder<'a> {
        Builder {
            ex: Expander::new(checked, seed),
        }
    }

    /// The expander expansion used, kept ([`super::Expansion::builder`]): builds draw on
    /// from its bags and can read the element values in the tree.
    pub(super) fn from_expander(ex: Expander<'a>) -> Builder<'a> {
        Builder { ex }
    }

    /// How many elements a kept element value's markup holds, if it is one this expander
    /// knows (tests).
    #[cfg(test)]
    pub fn kept_len(&self, v: &Value) -> Option<usize> {
        let ts = self.ex.markup_of(&Val::V(v.clone()))?;
        Some(ts.iter().map(|t| t.pieces.len()).sum())
    }

    /// The bags as they are now, for the stage after the last build (the script).
    pub fn into_bags(self) -> Bags {
        self.ex.bags
    }

    /// The bags as they are now, to run a build again from the same draws ([`Builder::restore`]).
    pub fn snapshot(&self) -> Bags {
        self.ex.bags.clone()
    }

    pub fn restore(&mut self, bags: Bags) {
        self.ex.bags = bags;
    }

    /// Starts noting the draws taken ([`Bags::record`]).
    pub fn record_draws(&mut self) {
        self.ex.bags.record();
    }

    /// The draws taken since [`Builder::record_draws`] (and stops noting).
    pub fn take_draws(&mut self) -> Vec<super::bags::Draw> {
        self.ex.bags.take_record()
    }

    /// Where a random operator is written.
    pub fn draw_span(&self, d: &super::bags::Draw) -> Option<Span> {
        self.ex.bags.span_of(d.file, d.node)
    }

    /// Runs `fn build(box)` of the component instance `inst` (a [`Kind::Component`] with
    /// `build: true`). `initial` gives the initial value of each runtime read (the reactive
    /// seam). Returns the box and the errors (with an error, the box is what was built so far).
    pub fn run(
        &mut self,
        inst: &Instance,
        initial: &dyn Fn(&Read) -> Option<Value>,
    ) -> (BuildBox, Vec<crate::syntax::diag::Diagnostic>) {
        self.run_in(inst, initial, &RunsIn::Box)
    }

    /// [`Builder::run`] against what the build runs in. An attachment runs against a
    /// building's shell: `shell.marks(...)` gives its marks, and blocks placed through
    /// `box.at(mark)` land at them (everything in the building's frame). A positioned build
    /// runs on the ground. What it asked to place is in [`Builder::take_requests`].
    pub fn run_in(
        &mut self,
        inst: &Instance,
        initial: &dyn Fn(&Read) -> Option<Value>,
        site: &RunsIn,
    ) -> (BuildBox, Vec<crate::syntax::diag::Diagnostic>) {
        let before = self.ex.diags.len();
        self.ex.requests.clear();
        self.ex.late_names = Default::default();
        let ground = match site {
            RunsIn::Box => None,
            RunsIn::Shell(s) => {
                self.ex.shell = Some(s.clone());
                None
            }
            RunsIn::Ground(g) => Some(g.clone()),
            RunsIn::Roads(r) => {
                self.ex.roads = Some(r.clone());
                None
            }
        };
        let out = self.ex.run_build(inst, initial, ground);
        self.ex.shell = None;
        self.ex.roads = None;
        let diags = self.ex.diags.split_off(before);
        (out, diags)
    }
}

/// A mark's extent (docs/STRUCTURES.md, "Attachments"): what `mark.size`, `mark.height` and
/// `mark.round` (and `box.size`... of `box.at(mark)`) read. Outside one: 1 x 1, height 4.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct MarkCx {
    /// Along the mark (a wall's length; 1 for a window or a door).
    pub w: i32,
    /// Across it (a floor edge: the building's depth).
    pub d: i32,
    /// Blocks up to the eaves above the mark.
    pub height: i32,
    /// A round building's floor edge.
    pub round: bool,
}

impl Default for MarkCx {
    fn default() -> MarkCx {
        MarkCx {
            w: 1,
            d: 1,
            height: 4,
            round: false,
        }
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

    fn run_build(
        &mut self,
        inst: &Instance,
        initial: &dyn Fn(&Read) -> Option<Value>,
        ground: Option<Rc<super::late::GroundCx>>,
    ) -> BuildBox {
        let Kind::Component { comp, .. } = &inst.kind else {
            return BuildBox::default();
        };
        let Some(f) = self.fn_decl(*comp, "build") else {
            return BuildBox::default();
        };
        let body = &f.body;
        // Params and properties with their initial values (the reactive seam). A markup param
        // stays markup: the build reaches what was placed through a ref (`items.children`).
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
            frame: Rc::new(Frame {
                path: inst.path.clone(),
                params,
                props: props.clone(),
                comp: Some(*comp),
                rest: Vec::new(),
                srcs: inst
                    .attrs
                    .iter()
                    .filter(|a| {
                        a.role == Role::Param
                            && matches!(
                                a.from,
                                super::Provenance::Written | super::Provenance::Forwarded { .. }
                            )
                    })
                    .filter_map(|a| Some((a.name.clone(), a.span?)))
                    .collect(),
                at: Some(inst.span),
                ground,
            }),
            props,
            locals: Rc::default(),
            scopes: Vec::new(),
            steps: 0,
            mode: Mode::Build { initial },
            out: BuildBox::default(),
            ret: None,
            gave_up: false,
        };
        // The build's own params: the box (its whole frame) and, for an attachment, the shell.
        for p in &f.params {
            if let ast::TypeKind::Named(n) = &p.ty.kind {
                let func = n.text();
                if ["Box", "Shell", "Ground", "Roads"].contains(&func.as_str()) {
                    let args = Vec::new();
                    run.define(&p.name.name, Value::Native { func, args });
                }
            }
        }
        let was = std::mem::replace(&mut self.in_build, true);
        let tree = self
            .build_tree
            .replace(Rc::new(super::elements::BuildTree::of(inst)));
        let own = Rc::new(super::late::own_frame(inst, &run.frame));
        let frames = self.build_frames.replace((run.frame.clone(), own));
        self.block(&mut run, body);
        self.build_frames = frames;
        self.build_tree = tree;
        self.in_build = was;
        // Stair corners and fence/pane joins the game computes on placement but not on load
        // (only for properties the build left out).
        let mut b = crate::structure::Blocks {
            map: run
                .out
                .blocks
                .iter()
                .map(|(p, bb)| (*p, bb.block.clone()))
                .collect(),
        };
        b.finish();
        for (p, block) in b.map {
            if let Some(bb) = run.out.blocks.get_mut(&p) {
                bb.block = block;
            }
        }
        run.out
    }

    // ===================== compile-time function calls =====================

    /// Whether `fn name` of component `c` can run at compile time (see the module docs).
    /// Memoised; a function on a call cycle counts as compile-time while its cycle is checked
    /// (the call depth cap stops endless recursion).
    pub(super) fn fn_is_compile_time(&mut self, c: CompId, name: &str) -> bool {
        crate::check::CompileTime {
            tables: &self.ck.tables,
            env: &self.ck.env,
            files: &self.ck.program.files,
            memo: &mut self.compile_time_fns,
        }
        .func(c, name)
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
        span: Span,
    ) -> Option<Value> {
        let f = self.fn_decl(c, name)?;
        let max_call_depth = crate::limits::get(crate::limits::CALL_DEPTH);
        if self.call_depth >= max_call_depth {
            self.diags.push(
                Diagnostic::error(
                    span,
                    format!("compile-time calls are nested more than {max_call_depth} deep here"),
                )
                .note(format!("does `{name}` call itself without end?")),
            );
            return None;
        }
        let errors = self.error_count();
        let saved_picks = std::mem::take(&mut self.picks);
        self.call_depth += 1;
        let mut run = Run {
            frame: cx.env.frame.clone(),
            props: cx.env.frame.props.clone(),
            locals: Rc::default(),
            scopes: Vec::new(),
            steps: 0,
            mode: Mode::Fn,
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
                Some(v) => run.define(&p.name.name, v),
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
        if self.error_count() > errors {
            return Some(Value::Unknown(self.src(span).to_string()));
        }
        Some(run.ret.unwrap_or(Value::None))
    }

    // ===================== statements =====================

    fn block(&mut self, run: &mut Run<'a, '_>, b: &'a Block) -> Flow {
        run.open();
        let mut flow = Flow::Next;
        for s in &b.stmts {
            run.steps += 1;
            let max_steps = crate::limits::get(crate::limits::STATEMENTS);
            if run.steps > max_steps {
                let what = match run.mode {
                    Mode::Build { .. } => "`build`",
                    Mode::Fn => "this compile-time call",
                };
                self.error(
                    s.span,
                    format!("{what} ran more than {max_steps} statements; is a loop endless?"),
                );
                flow = Flow::Abort;
                break;
            }
            flow = self.stmt(run, s);
            if !matches!(flow, Flow::Next) {
                break;
            }
        }
        run.close();
        flow
    }

    /// Evaluates `e` to a known value, or reports why it can't be known here (in a function:
    /// gives up quietly, so the call stays runtime).
    fn run_eval(&mut self, run: &mut Run<'a, '_>, e: &'a Expr) -> Option<Value> {
        if matches!(run.mode, Mode::Build { .. })
            && let Some(call) = self.as_place(e)
        {
            return self.place_stmt(run, call);
        }
        let env = run.env();
        let cx = Cx {
            env: &env,
            props: &run.props,
        };
        let errors = self.diags.len();
        let v = self.value(&cx, e);
        self.picks.clear();
        if self.diags.len() > errors {
            return None;
        }
        let v = match &run.mode {
            Mode::Build { initial } => resolve_initial(&v, *initial),
            Mode::Fn => v,
        };
        match v {
            Value::Unknown(_) | Value::Runtime(_) => {
                if matches!(run.mode, Mode::Fn) {
                    run.gave_up = true;
                    return None;
                }
                let text = self.src(e.span).to_string();
                if let Value::Runtime(r) = &v {
                    self.diags.push(runtime_read_in_build(&text, e.span, r));
                    return None;
                }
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

    /// `place(...)`: each argument evaluated like any value of the build, then the request
    /// ([`super::late`]).
    fn place_stmt(&mut self, run: &mut Run<'a, '_>, e: &'a Expr) -> Option<Value> {
        let ExprKind::Call(_, args) = &e.kind else {
            return None;
        };
        let ck = self.ck;
        let info = ck.table(e.span.file).calls.get(&e.id)?;
        let mut vals: [Option<(Value, Span)>; 5] = Default::default();
        for (a, p) in args.iter().zip(&info.args) {
            let v = self.run_eval(run, &a.value)?;
            if let Some(slot) = vals.get_mut(*p) {
                *slot = Some((v, a.value.span));
            }
        }
        let path = run.frame.path.clone();
        self.place_call(&path, e, vals)
    }

    /// Whether a guarded call statement doesn't run here (`by?.f()` with `by` none).
    fn run_absent(&mut self, run: &mut Run<'a, '_>, e: &'a Expr) -> bool {
        let env = run.env();
        let cx = Cx {
            env: &env,
            props: &run.props,
        };
        let absent = self.absent(&cx, e);
        self.picks.clear();
        absent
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
                run.define(&name.name, v);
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
            StmtKind::For {
                var, iter, body, ..
            } => {
                let v = self.run_eval(run, iter);
                // Elements: one blueprint each, their templating decided now
                // ([`super::elements`]). The elements in the world a build reaches are a list.
                let v = match v.as_ref().and_then(|v| self.markup_of(&Val::V(v.clone()))) {
                    Some(ts) => {
                        let els = self.elements(&ts);
                        Some(Value::List(
                            els.iter()
                                .map(|t| Value::Markup(self.keep(std::slice::from_ref(t))))
                                .collect(),
                        ))
                    }
                    None => v,
                };
                let items: Vec<Value> = match v {
                    Some(Value::Range { lo, hi, inclusive }) => {
                        let hi = if inclusive {
                            i64::from(hi) + 1
                        } else {
                            i64::from(hi)
                        };
                        let n = (hi - i64::from(lo)).max(0);
                        let max_loop = crate::limits::get(crate::limits::LOOP);
                        if n > max_loop as i64 {
                            self.error(
                                iter.span,
                                format!("this `for` would run {n} times; the limit is {max_loop}"),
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
                let mut flow = Flow::Next;
                for v in items {
                    run.open();
                    run.define(&var.name, v);
                    flow = self.block(run, body);
                    run.close();
                    if !matches!(flow, Flow::Next) {
                        break;
                    }
                }
                flow
            }
            StmtKind::While { cond, body } => {
                let mut flow = Flow::Next;
                let mut i = 0usize;
                loop {
                    match self.eval_bool(run, cond) {
                        Some(true) => {}
                        Some(false) => break,
                        None => {
                            flow = Flow::Abort;
                            break;
                        }
                    }
                    let max_loop = crate::limits::get(crate::limits::LOOP);
                    if i >= max_loop {
                        self.error(
                            s.span,
                            format!("this `while` ran {max_loop} times without its condition becoming false"),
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
                if matches!(run.mode, Mode::Fn) {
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
        let Some(slot) = run.locals.iter().rposition(|(n, _)| *n == id.name) else {
            return self.bad_target(run, target);
        };
        let old = self.val_to_value(&run.locals[slot].1);
        let new = match op {
            AssignOp::Set => Ok(rhs),
            AssignOp::Add => value::binary(BinOp::Add, &old, &rhs),
            AssignOp::Sub => value::binary(BinOp::Sub, &old, &rhs),
        };
        match new {
            Ok(v) => {
                Rc::make_mut(&mut run.locals)[slot].1 = Val::V(v);
                Flow::Next
            }
            Err(m) => {
                self.error(value.span, m);
                Flow::Abort
            }
        }
    }

    fn bad_target(&mut self, run: &mut Run<'a, '_>, target: &'a Expr) -> Flow {
        if matches!(run.mode, Mode::Fn) {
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

    /// How many errors (not warnings) expansion has reported so far.
    fn error_count(&self) -> usize {
        self.diags
            .iter()
            .filter(|d| d.severity == crate::syntax::diag::Severity::Error)
            .count()
    }

    /// A statement that is an expression: a `Box` call, or another call.
    fn expr_stmt(&mut self, run: &mut Run<'a, '_>, e: &'a Expr) -> Flow {
        // `x?.f()`, `f(x?)`: nothing happens when `x` is none.
        if self.run_absent(run, e) {
            return Flow::Next;
        }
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
                if matches!(run.mode, Mode::Fn) {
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
        // A library's own check: reported (once), and the code goes on.
        if func == "error" || func == "warning" {
            let env = run.env();
            let cx = Cx {
                env: &env,
                props: &run.props,
            };
            self.value(&cx, e);
            self.picks.clear();
            return Flow::Next;
        }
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
        // Which box a `Box` call places into: the build's own, or one `box.at(mark)` gave.
        let place = if func.starts_with("Box.") && matches!(run.mode, Mode::Build { .. }) {
            match self.place_of(run, callee) {
                Some(p) => p,
                None => return Flow::Abort,
            }
        } else {
            Place::Own
        };
        if matches!(place, Place::Nowhere) {
            // `box.at(none)`: a mark the building doesn't have; nothing is placed.
            return Flow::Next;
        }
        if self.roads.is_some() && func.starts_with("Box.") && !self.draws_a_road(e, &func, &place)
        {
            return Flow::Abort;
        }
        match func.as_str() {
            "Shell.claim" if matches!(run.mode, Mode::Build { .. }) => self.claim(run, e, &arg),
            "Box.set" | "Box.clear" | "Box.mark" if matches!(run.mode, Mode::Build { .. }) => {
                // Box.set(x, y, z, block); Box.clear(x, y, z); Box.mark(name, x, y, z).
                let first = usize::from(func == "Box.mark");
                let mut xyz = [0i32; 3];
                for (k, slot) in xyz.iter_mut().enumerate() {
                    let Some(a) = arg(first + k) else {
                        return Flow::Abort;
                    };
                    let Some(n) = self.box_coord(run, a) else {
                        return Flow::Abort;
                    };
                    *slot = n;
                }
                let pos = place.pos((xyz[0], xyz[1], xyz[2]));
                match func.as_str() {
                    "Box.set" => {
                        let Some(a) = arg(3) else {
                            return Flow::Abort;
                        };
                        let Some(block) = self.block_value(run, a) else {
                            return Flow::Abort;
                        };
                        let mut opt = |i: usize| -> Option<Option<String>> {
                            match arg(i) {
                                None => Some(None),
                                Some(a) => match self.run_eval(run, a)? {
                                    Value::None => Some(None),
                                    v => Some(Some(v.to_text())),
                                },
                            }
                        };
                        let Some(facing) = opt(4) else {
                            return Flow::Abort;
                        };
                        let wet = match arg(5) {
                            None => false,
                            Some(a) => match self.run_eval(run, a) {
                                Some(Value::Bool(b)) => b,
                                Some(_) => false,
                                None => return Flow::Abort,
                            },
                        };
                        let block = match shaped(&block, facing.as_deref(), None) {
                            Ok(b) if wet => place.block(waterlogged(&b)),
                            Ok(b) => place.block(b),
                            Err(m) => {
                                self.error(e.span, m);
                                return Flow::Abort;
                            }
                        };
                        let max_blocks = crate::limits::get(crate::limits::BUILD_BLOCKS);
                        if run.out.blocks.len() >= max_blocks && !run.out.blocks.contains_key(&pos)
                        {
                            self.error(
                                e.span,
                                format!("`build` placed more than {max_blocks} blocks"),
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
                        use crate::layout::spots;
                        if spots::reserved_mark_names().contains(&name.as_str()) {
                            // `at="center"` means the layout's own spot and `facing="north"`
                            // the direction, so a mark of that name could never be reached.
                            let what = if spots::is_reserved(&name) {
                                "a reserved spot name"
                            } else {
                                "a `facing` direction"
                            };
                            self.diags.push(
                                Diagnostic::error(
                                    a.span,
                                    format!("`{name}` is {what}: a mark can't use it"),
                                )
                                .note(format!(
                                    "layouts offer these spots themselves: {}; `facing` reads {} as directions; give the mark another name",
                                    spots::list(spots::reserved()),
                                    spots::list(spots::DIRECTIONS)
                                )),
                            );
                            return Flow::Abort;
                        }
                        run.out.marks.insert(name, pos);
                    }
                }
                Flow::Next
            }
            "Box.fill" | "Box.wall" | "Box.roof" | "Box.door" | "Box.window" | "Box.sign"
            | "Box.footing" | "Box.pave"
                if matches!(run.mode, Mode::Build { .. }) =>
            {
                self.box_helper(run, e, &func, &arg, &place)
            }
            _ => match self.run_eval(run, e) {
                Some(_) => Flow::Next,
                None => Flow::Abort,
            },
        }
    }

    /// A coordinate in the build box.
    fn box_coord(&mut self, run: &mut Run<'a, '_>, a: &'a Expr) -> Option<i32> {
        let n = self.eval_int(run, a, "a box coordinate")?;
        if !(-BOX_LIMIT..=BOX_LIMIT).contains(&n) {
            self.diags.push(
                Diagnostic::error(a.span, format!("box coordinate {n} is outside the build box"))
                    .note(format!("coordinates in `build` go from -{BOX_LIMIT} to {BOX_LIMIT}; (0, 0, 0) is the bottom centre of the component")),
            );
            return None;
        }
        Some(n)
    }

    /// The box a `Box` call's receiver is: the build's own (`box`), one at a shell mark
    /// (`box.at(mark)`), or nowhere (`box.at(none)`). `None`: an error was reported.
    fn place_of(&mut self, run: &mut Run<'a, '_>, callee: &'a Expr) -> Option<Place> {
        let ExprKind::Member(base, _) = &callee.kind else {
            return Some(Place::Own);
        };
        let v = self.run_eval(run, base)?;
        Some(match mark_index(&v, "Box") {
            None => Place::Own,
            Some(k) if k < 0 => Place::Nowhere,
            Some(k) if self.roads.is_some() => match self.road_spot(k) {
                Some(s) => Place::At(Box::new(s.mark())),
                None => Place::Nowhere,
            },
            Some(k) => match self.shell.as_ref().and_then(|s| s.marks.get(k as usize)) {
                Some(m) => Place::At(Box::new(m.clone())),
                None => Place::Nowhere,
            },
        })
    }

    /// `shell.claim(mark, from, to, height)`: the wall behind `mark` from `from` to `to`
    /// (along it, in `box.at(mark)`'s x) and `height` blocks up from the mark's level is kept
    /// free of windows.
    fn claim(
        &mut self,
        run: &mut Run<'a, '_>,
        e: &'a Expr,
        arg: &dyn Fn(usize) -> Option<&'a Expr>,
    ) -> Flow {
        let Some(m) = arg(0).and_then(|a| self.run_eval(run, a)) else {
            return Flow::Abort;
        };
        let mut ints = [0i32; 3];
        for (i, slot) in ints.iter_mut().enumerate() {
            *slot = match arg(i + 1) {
                Some(a) => match self.box_coord(run, a) {
                    Some(n) => n,
                    None => return Flow::Abort,
                },
                None => 99,
            };
        }
        let [from, to, height] = ints;
        let Some(mark) = mark_index(&m, "Mark").and_then(|k| {
            self.shell
                .as_ref()?
                .marks
                .get(usize::try_from(k).ok()?)
                .cloned()
        }) else {
            // Not a mark of this shell (a build run outside a building): nothing to claim.
            let _ = e;
            return Flow::Next;
        };
        let cells = (from.min(to)..=from.max(to))
            .map(|x| {
                let (cx, _, cz) = mark.at((x, 0, 1));
                (cx, cz)
            })
            .collect();
        run.out.claims.push(Claim {
            cells,
            y0: mark.origin.1,
            y1: mark.origin.1 + height.max(1) - 1,
        });
        Flow::Next
    }

    /// The building helpers: `box.fill`, `box.wall`, `box.roof`, `box.door`, `box.window`
    /// (docs/STRUCTURES.md). They read the build's palette roles and weather by its `wear`
    /// and `moss`, keyed by the instance's path and each block's position.
    fn box_helper(
        &mut self,
        run: &mut Run<'a, '_>,
        e: &'a Expr,
        func: &str,
        arg: &dyn Fn(usize) -> Option<&'a Expr>,
        place: &Place,
    ) -> Flow {
        use crate::structure::{self, Dir, brush};
        let props = run.props.clone();
        let get = |name: &str| {
            props
                .values()
                .find(|p| p.name == name)
                .map(|p| p.value.clone())
        };
        let real = |name: &str| match get(name) {
            Some(Value::Real(f)) => f64::from(f.0) / 100.0,
            Some(Value::Int(n)) => f64::from(n),
            _ => 0.0,
        };
        let style = structure::Style {
            mix: real("stone_mix").clamp(0.0, 1.0),
            ..structure::Style::from_lookup(
                |n| match get(n)? {
                    Value::Id { id, .. } | Value::Text(id) => Some(id),
                    _ => None,
                },
                real("wear"),
                real("moss"),
            )
        };
        let key = self
            .bags
            .root()
            .fork("box")
            .fork_path(run.frame.path.segments())
            .fork(&format!("{}:{}", e.span.file.0, e.span.start));
        let mut b = structure::Blocks::default();
        let mut ints = Vec::new();
        let n_ints = match func {
            "Box.fill" => 6,
            "Box.wall" => 6,
            "Box.roof" => 5,
            "Box.pave" => 2,
            _ => 3,
        };
        let first = usize::from(func == "Box.roof");
        for i in first..first + n_ints {
            match arg(i).and_then(|a| self.box_coord(run, a)) {
                Some(n) => ints.push(n),
                None => return Flow::Abort,
            }
        }
        // How many blocks the call covers, before any is made: the coordinates allow 135 million.
        // (A roof puts at most two over each column, so half a million: the check below is
        // enough.)
        let len = |a: i32, b: i32| a.abs_diff(b) as usize + 1;
        let covers = match (func, ints.as_slice()) {
            ("Box.fill", &[x0, y0, z0, x1, y1, z1]) => len(x0, x1) * len(y0, y1) * len(z0, z1),
            ("Box.wall", &[x0, z0, x1, z1, _, height]) => {
                len(x0, x1) * len(z0, z1) * len(1, height.max(1))
            }
            _ => 0,
        };
        let max_blocks = crate::limits::get(crate::limits::BUILD_BLOCKS);
        if covers > max_blocks {
            self.error(
                e.span,
                format!(
                    "`box.{}` of {covers} blocks, but a `build` places at most {max_blocks}",
                    func.trim_start_matches("Box.")
                ),
            );
            return Flow::Abort;
        }
        match func {
            "Box.fill" => {
                let Some(block) = arg(6).and_then(|a| self.block_value(run, a)) else {
                    return Flow::Abort;
                };
                brush::fill(
                    &mut b,
                    (ints[0], ints[1], ints[2]),
                    (ints[3], ints[4], ints[5]),
                    &block,
                    &style,
                    &key,
                    true,
                );
            }
            "Box.wall" => {
                let Some(block) = arg(6).and_then(|a| self.block_value(run, a)) else {
                    return Flow::Abort;
                };
                brush::wall(
                    &mut b,
                    (ints[0], ints[1]),
                    (ints[2], ints[3]),
                    ints[4],
                    ints[5],
                    &block,
                    &style,
                    &key,
                );
            }
            "Box.roof" => {
                let Some(a) = arg(0) else { return Flow::Abort };
                let shape = match self.run_eval(run, a) {
                    Some(v) => v.to_text(),
                    None => return Flow::Abort,
                };
                let Some(shape) = brush::RoofShape::parse(&shape) else {
                    self.error(a.span, format!("`{shape}` isn't a roof shape"));
                    return Flow::Abort;
                };
                brush::roof(
                    &mut b,
                    shape,
                    (ints[0], ints[1]),
                    (ints[2], ints[3]),
                    ints[4],
                    None,
                    &style,
                    &key,
                );
            }
            "Box.door" => {
                let facing = match arg(3) {
                    Some(a) => match self.run_eval(run, a) {
                        Some(v) => v.to_text(),
                        None => return Flow::Abort,
                    },
                    None => "north".into(),
                };
                let Some(d) = Dir::parse(&facing) else {
                    self.error(
                        arg(3).map_or(e.span, |a| a.span),
                        format!("a door faces `north`, `east`, `south` or `west`, not `{facing}`"),
                    );
                    return Flow::Abort;
                };
                brush::door(&mut b, (ints[0], ints[1], ints[2]), d, &style.door, "left");
            }
            "Box.sign" => {
                let rich = match arg(3).map(|a| self.run_eval(run, a)) {
                    Some(Some(v)) => v
                        .rich()
                        .unwrap_or_else(|| crate::world::things::plain_text(&v.to_text())),
                    _ => return Flow::Abort,
                };
                let text = crate::syntax::rich::plain(&rich);
                let wall = match arg(4).map(|a| self.run_eval(run, a)) {
                    Some(Some(Value::Bool(b))) => b,
                    Some(None) => return Flow::Abort,
                    _ => false,
                };
                let wood = crate::version::families::wood_of(&style.door).unwrap_or("oak");
                let p = (ints[0], ints[1], ints[2]);
                // Written facing forward: readable from the front (-z). A text longer than
                // one sign starts on wall signs above it, so it reads down to this one.
                let lines =
                    crate::syntax::rich::restyle(&structure::shell::wrap_sign(&text), &rich);
                if wall {
                    let chunks: Vec<_> = lines.chunks(structure::shell::SIGN_LINES).collect();
                    let n = chunks.len() as i32;
                    for (k, chunk) in chunks.into_iter().enumerate() {
                        let q = (p.0, p.1 + n - 1 - k as i32, p.2);
                        b.set(q, format!("{wood}_wall_sign[facing=north]"));
                        run.out.signs.insert(place.pos(q), chunk.to_vec());
                    }
                } else {
                    b.set(p, format!("{wood}_sign[rotation=8]"));
                    run.out
                        .signs
                        .insert(place.pos(p), structure::shell::sign_lines_rich(&rich));
                }
            }
            "Box.footing" => {
                let Some(block) = arg(3).and_then(|a| self.block_value(run, a)) else {
                    return Flow::Abort;
                };
                let p = (ints[0], ints[1], ints[2]);
                b.set(p, block.clone());
                let q = place.pos(p);
                run.out
                    .footings
                    .insert((q.0, q.2), (q.1, place.block(block)));
            }
            "Box.pave" => {
                let Some(block) = arg(2).and_then(|a| self.block_value(run, a)) else {
                    return Flow::Abort;
                };
                let p = (ints[0], -1, ints[1]);
                b.set(p, block);
                run.out.paves.insert(place.pos(p));
            }
            _ => {
                b.set((ints[0], ints[1], ints[2]), style.glass.clone());
            }
        }
        for (p, block) in b.map {
            let (p, block) = (place.pos(p), place.block(block));
            let max_blocks = crate::limits::get(crate::limits::BUILD_BLOCKS);
            if run.out.blocks.len() >= max_blocks && !run.out.blocks.contains_key(&p) {
                self.error(
                    e.span,
                    format!("`build` placed more than {max_blocks} blocks"),
                );
                return Flow::Abort;
            }
            run.out.blocks.insert(
                p,
                BoxBlock {
                    block,
                    span: e.span,
                },
            );
        }
        Flow::Next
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
                    "blocks are Minecraft block ids, optionally with states: \"lantern[hanging=true]\"",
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

/// `block` in another `form` of its material and turned to `facing` (`box.set`'s optional
/// arguments). A material without that form falls back to the oak one (palettes vary; the
/// build still works).
pub fn shaped(block: &str, facing: Option<&str>, form: Option<&str>) -> Result<String, String> {
    use crate::version::block_states::properties;
    use crate::version::families as fam;
    let mut out = block.to_string();
    let mut extra: Vec<(&str, &str)> = Vec::new();
    if let Some(form) = form {
        let base = fam::base(block);
        let made = match form {
            "stairs" => fam::stairs_of(base),
            "top_stairs" => {
                extra.push(("half", "top"));
                fam::stairs_of(base)
            }
            "slab" => fam::slab_of(base).or_else(|| fam::slab_like(base).map(str::to_string)),
            "top_slab" => {
                extra.push(("type", "top"));
                fam::slab_of(base).or_else(|| fam::slab_like(base).map(str::to_string))
            }
            "wall" => fam::wall_of(base),
            "log" => fam::wood_form(base, "log").map(|l| crate::structure::with_axis(&l, "y")),
            "fence" | "fence_gate" | "door" | "trapdoor" | "pressure_plate" | "button" | "sign"
            | "wall_sign" => {
                fam::wood_form(base, form).or_else(|| fam::wood_form("oak_planks", form))
            }
            other => {
                return Err(format!(
                    "`{other}` isn't a block form; use one of stairs, top_stairs, slab, top_slab, wall, log, fence, fence_gate, door, trapdoor, pressure_plate, button, sign, wall_sign"
                ));
            }
        };
        out = made
            .or_else(|| match form {
                "stairs" | "top_stairs" => Some("oak_stairs".into()),
                "slab" | "top_slab" => Some("oak_slab".into()),
                "wall" => Some("cobblestone_wall".into()),
                _ => None,
            })
            .unwrap_or_else(|| base.to_string());
    }
    if let Some(f) = facing {
        let (key, val) = match f {
            "x" | "y" | "z" => ("axis", f),
            "north" | "east" | "south" | "west" | "up" | "down" => ("facing", f),
            other => {
                return Err(format!(
                    "`facing: \"{other}\"`: a block faces `north`, `east`, `south`, `west`, `up` or `down`, or lies along `x`, `y` or `z`"
                ));
            }
        };
        extra.push((key, val));
    }
    if extra.is_empty() {
        return Ok(out);
    }
    let mut state = crate::world::BlockState::parse(&out).map_err(|e| format!("`{out}`: {e}"))?;
    let props = properties(state.id());
    for (k, v) in extra {
        let ok = props.is_some_and(|p| p.iter().any(|(n, vals)| *n == k && vals.contains(&v)));
        if !ok {
            // A palette block without that orientation (`facing: "y"` on stone): as it is.
            continue;
        }
        state = state.with(k, v);
    }
    Ok(state
        .to_string()
        .strip_prefix("minecraft:")
        .map(str::to_string)
        .unwrap_or_else(|| state.to_string()))
}

/// `block` holding water, if it can (`waterlogged=true`); else as it is.
pub fn waterlogged(block: &str) -> String {
    let Ok(state) = crate::world::BlockState::parse(block) else {
        return block.to_string();
    };
    let can = crate::version::block_states::properties(state.id())
        .is_some_and(|p| p.iter().any(|(n, _)| *n == "waterlogged"));
    if !can {
        return block.to_string();
    }
    let s = state.with("waterlogged", "true").to_string();
    s.strip_prefix("minecraft:")
        .map(str::to_string)
        .unwrap_or(s)
}

/// A value with its runtime reads replaced by their initial values (unchanged if it reads
/// something without one).
/// A `build` that reads a runtime value it can't be drawn in every state of (a `real`, an
/// `int`, a value computed from them; user, 2026-12-01: no int variants, no derived
/// conditions): an error, since its blocks would silently stay in the initial state.
///
/// Not met for a read the component keeps up to date itself (a `when <value> changes` block
/// watching it writes the box; [`crate::check::Checked::box_kept_reads`]): the build stage
/// gives the build its initial value, and the block keeps the blocks up to date
/// (docs/SCRIPT.md, "What a build may read").
fn runtime_read_in_build(text: &str, span: Span, r: &value::Residual) -> Diagnostic {
    let mut reads: Vec<String> = r.reads().iter().map(|x| x.to_string()).collect();
    reads.dedup();
    let what = if reads.is_empty() {
        String::from("runtime state")
    } else {
        reads.join(", ")
    };
    Diagnostic::error(
        span,
        format!("`build` reads `{text}`, which depends on {what} and changes at runtime"),
    )
    .note("a build is drawn in every state of the true/false and enum state it reads, but not of numbers or values computed from them")
    .note("use an enum for a few states, or keep the blocks up to date with `box.set` in a `when <value> changes` block")
}

pub fn resolve_initial(v: &Value, initial: &dyn Fn(&Read) -> Option<Value>) -> Value {
    match v {
        Value::Runtime(r) => r.eval(initial).unwrap_or_else(|| v.clone()),
        Value::List(xs) => Value::List(xs.iter().map(|x| resolve_initial(x, initial)).collect()),
        v => v.clone(),
    }
}

/// Where a `Box` call places its blocks.
pub(super) enum Place {
    /// The build's own box (for an attachment: the building's frame).
    Own,
    /// `box.at(mark)`: turned to face out of the mark, (0, 0, 0) the cell just outside it.
    At(Box<ShellMark>),
    /// `box.at(none)`: a mark the building doesn't have; nothing is placed.
    Nowhere,
}

impl Place {
    fn pos(&self, p: BoxPos) -> BoxPos {
        match self {
            Place::At(m) => m.at(p),
            _ => p,
        }
    }

    /// A block turned with the box it is placed in.
    fn block(&self, b: String) -> String {
        let Place::At(m) = self else {
            return b;
        };
        match crate::world::BlockState::parse(&b) {
            Ok(s) => {
                let s = crate::version::block_states::rotate(&s, m.turn()).to_string();
                s.strip_prefix("minecraft:")
                    .map(str::to_string)
                    .unwrap_or(s)
            }
            Err(_) => b,
        }
    }
}

/// The index a `Mark` value (`func` "Mark") or a box at a mark (`func` "Box") carries:
/// `None` for the build's own box (or another value), negative for `box.at(none)`.
pub(super) fn mark_index(v: &Value, func: &str) -> Option<i32> {
    match v {
        Value::Native { func: f, args } if f == func => args.iter().find_map(|(n, v)| match v {
            Value::Int(k) if n == "i" => Some(*k),
            _ => None,
        }),
        _ => None,
    }
}
