//! Late placement, the part that needs the expander (docs/EXPANSION.md, "Late placement";
//! [`crate::late`] is the phase itself).
//!
//! - **Asking** (`place(...)` in a `build`): [`Expander::place_call`] records a [`Request`]
//!   and gives a reference to the element that will be there ([`Target::Placed`]). Nothing is
//!   expanded then: the element takes its space after the ground, in [`crate::late`]. Only the
//!   templating around it is decided (a `{% pick %}` in the slot), so one request is one element.
//! - **Expanding** a request ([`Builder::expand_late`]): at its path under the placer, with
//!   the placer's properties, in the scope of whoever wrote it.
//!
//! An element written in a `build` reads the component's params and properties as they are in
//! the tree, runtime state included: `place(<lamp lit={lit}/>, ...)` places a lamp that follows
//! `lit`, though the rest of the `build` sees `lit` as the look being drawn has it
//! ([`Expander::blueprint_env`]). Its `let`s are the values they had when `place` was called.

use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;

use super::eval::{Env, Frame, Piece, Val};
use super::interp::{BOX_LIMIT, BoxPos, Builder};
use super::markup::{Expander, Siblings, nth_name};
use super::value::{Blueprint, Target, Value};
use super::{Instance, Kind, LATE_SEG, Path};
use crate::check::types::{CompId, FnRef, Ty};
use crate::syntax::ast::{Expr, ExprKind};
use crate::syntax::diag::Diagnostic;
use crate::syntax::source::Span;
use crate::world::Turn;

/// Most `place` calls one run of a `build` may make.
pub const MAX_PLACES: usize = 2_000;

/// How far round its own box a positioned build sees the ground.
pub const GROUND_MARGIN: i32 = 64;

/// What to do when a request's spot is taken (`blocked`).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Blocked {
    Drop,
    Override,
    Error,
}

/// One `place(...)` call: what it asks for, in the placer's own box.
#[derive(Clone, Debug)]
pub struct Request {
    /// One element, unexpanded.
    pub what: Blueprint,
    /// Its path segment's name, and which of that name it is in this `build`.
    name: (String, u32),
    /// Where it will be in the tree: `<placer>/late=/<name>`.
    pub path: Path,
    /// The spot, in the placer's box.
    pub at: BoxPos,
    /// Its turn relative to the placer.
    pub turn: Turn,
    pub size: Option<(i32, i32)>,
    pub blocked: Blocked,
    /// The `place` call.
    pub span: Span,
}

/// The ground as a positioned build sees it, in its own box: the level things stand at in each
/// column of its box and [`GROUND_MARGIN`] blocks round it.
#[derive(Clone, PartialEq, Debug)]
pub struct GroundCx {
    /// The box's footprint (`box.size`).
    pub size: (i32, i32),
    /// The first column, and how many there are each way.
    pub min: (i32, i32),
    pub dim: (i32, i32),
    /// Row by row (z, then x).
    pub heights: Vec<i32>,
}

impl GroundCx {
    pub fn height(&self, x: i32, z: i32) -> Option<i32> {
        let (i, j) = (x - self.min.0, z - self.min.1);
        ((0..self.dim.0).contains(&i) && (0..self.dim.1).contains(&j))
            .then(|| self.heights[(j * self.dim.0 + i) as usize])
    }
}

impl<'a> Expander<'a> {
    /// The environment an element written in a `build` keeps: the running build's frame is
    /// replaced by the component's own, with its runtime values (see the module docs).
    pub(super) fn blueprint_env(&self, env: &Env<'a>) -> Env<'a> {
        match &self.build_frames {
            Some((seen, own)) if Rc::ptr_eq(seen, &env.frame) => Env {
                frame: own.clone(),
                locals: env.locals.clone(),
            },
            _ => env.clone(),
        }
    }

    /// A value read from a local or a param: a placed element that was dropped is `none` (in
    /// a list, left out).
    pub(super) fn live(&self, v: Val<'a>) -> Val<'a> {
        if self.dropped.is_empty() {
            return v;
        }
        let gone =
            |v: &Value| matches!(v, Value::Ref(Target::Placed(p)) if self.dropped.contains(p));
        match v {
            Val::V(v) if gone(&v) => Val::V(Value::None),
            Val::V(Value::List(xs)) => {
                Val::V(Value::List(xs.into_iter().filter(|x| !gone(x)).collect()))
            }
            v => v,
        }
    }

    /// The `place(...)` call `e` is (in any parentheses), if it is one.
    pub(super) fn as_place(&self, e: &'a Expr) -> Option<&'a Expr> {
        let mut e = e;
        while let ExprKind::Paren(x) = &e.kind {
            e = x;
        }
        let ExprKind::Call(..) = &e.kind else {
            return None;
        };
        match &self.ck.table(e.span.file).calls.get(&e.id)?.target {
            FnRef::Native(f) if self.ck.env.native_fns[f.0 as usize].name == "place" => Some(e),
            _ => None,
        }
    }

    /// `place(what, at, facing, size, blocked)`, its arguments evaluated (`None`: not given).
    pub(super) fn place_call(
        &mut self,
        placer: &Path,
        e: &'a Expr,
        args: [Option<(Value, Span)>; 5],
    ) -> Option<Value> {
        let [what, at, facing, size, blocked] = args;
        let (what, what_span) = what?;
        if self.shell.is_some() {
            self.diags.push(
                Diagnostic::error(e.span, "an attachment can't `place` things yet")
                    .note("its blocks go on the building's shell while the building is laid out; write the element in the building's rooms, or place it from a component beside the building"),
            );
            return None;
        }
        let els = match self.markup_of(&Val::V(what)) {
            Some(ts) => self.elements(&ts),
            None => Vec::new(),
        };
        let [el] = els.as_slice() else {
            let shown = self.src(what_span).to_string();
            self.diags.push(
                Diagnostic::error(
                    what_span,
                    format!(
                        "`place` places one element, but `{shown}` holds {}",
                        els.len()
                    ),
                )
                .note("wrap several in a `<group>`, or call `place` for each"),
            );
            return None;
        };
        let (at, along) = self.spot(&at?)?;
        let turn = match &facing {
            None => Turn::NONE,
            Some((v, span)) => {
                let dir = v.to_text();
                match Turn::facing(&dir) {
                    Some(t) => t,
                    None => {
                        self.diags.push(
                            Diagnostic::error(
                                *span,
                                format!("`facing` is `north`, `east`, `south` or `west` in the placer's own box, not `{dir}`"),
                            )
                            .note("`north` is the placer's front: the placed element faces the same way"),
                        );
                        return None;
                    }
                }
            }
        };
        let turn = turn.then(along);
        let size = match size {
            Some((Value::Size(w, d), _)) => Some((w, d)),
            _ => None,
        };
        let blocked = match blocked {
            Some((Value::Enum { variant, .. }, _)) if variant == "override" => Blocked::Override,
            Some((Value::Enum { variant, .. }, _)) if variant == "error" => Blocked::Error,
            _ => Blocked::Drop,
        };
        if self.requests.len() >= MAX_PLACES {
            self.error(
                e.span,
                format!("one `build` placed more than {MAX_PLACES} elements"),
            );
            return None;
        }
        let name = self.segment_name(self.written_element(&els)?)?;
        let n = self.late_names.nth(&name);
        let path = placer.child(LATE_SEG).child(nth_name(&name, n));
        self.requests.push(Request {
            what: self.keep(std::slice::from_ref(el)),
            name: (name, n),
            path: path.clone(),
            at,
            turn,
            size,
            blocked,
            span: e.span,
        });
        Some(Value::Ref(Target::Placed(path.to_string())))
    }

    /// `at`: a `vec(x, y, z)` of whole blocks within the box's limits; in a road's build, one of
    /// its spots, and the way the road goes there.
    fn spot(&mut self, (v, span): &(Value, Span)) -> Option<(BoxPos, Turn)> {
        if self.roads.is_some() {
            let spot = super::roads::index(v, "Spot")
                .and_then(|i| self.road_spot(i))
                .copied();
            if spot.is_none() {
                self.diags.push(
                    Diagnostic::error(*span, "a road has no box of its own to place things in: `at` is a spot of it")
                        .note("`stretch.at(distance, side: \"left\", out: 2)` is the second column beside the paving; `roads.cells` are all of them"),
                );
            }
            return spot.map(|s| ((s.at.x, 0, s.at.z), s.turn()));
        }
        let Value::Native { args, .. } = v else {
            self.error(*span, format!("`at` is a `vec(x, y, z)`, found `{v}`"));
            return None;
        };
        let mut out = [0i32; 3];
        for (slot, name) in out.iter_mut().zip(["x", "y", "z"]) {
            let n = match args.iter().find(|(n, _)| n == name).map(|(_, v)| v) {
                Some(Value::Int(n)) => *n,
                Some(Value::Real(f)) if f.0 % 100 == 0 => f.0 / 100,
                Some(v) => {
                    self.error(
                        *span,
                        format!("`place` puts things at whole blocks, but `{name}` is {v}"),
                    );
                    return None;
                }
                None => return None,
            };
            if !(-BOX_LIMIT..=BOX_LIMIT).contains(&n) {
                self.error(
                    *span,
                    format!("{n} is too far: `place` reaches {BOX_LIMIT} blocks from the middle of the placer's box"),
                );
                return None;
            }
            *slot = n;
        }
        Some(((out[0], out[1], out[2]), Turn::NONE))
    }
}

/// Whether two kept values are certainly the same: markup compares by count only, so a value
/// holding any isn't.
fn same_value(a: &Val<'_>, b: &Val<'_>) -> bool {
    fn plain(v: &Value) -> bool {
        match v {
            Value::Markup(_) | Value::Runtime(_) => false,
            Value::List(xs) => xs.iter().all(plain),
            _ => true,
        }
    }
    matches!((a, b), (Val::V(a), Val::V(b)) if plain(a) && a == b)
}

/// What expanding a request changes besides the tree ([`Builder::save_late`]).
pub struct LateState {
    bags: super::Bags,
    count: usize,
    statics: BTreeMap<(CompId, String), super::StateInit>,
}

impl Builder<'_> {
    /// The `place` calls of the last run, in order.
    pub fn take_requests(&mut self) -> Vec<Request> {
        std::mem::take(&mut self.ex.requests)
    }

    /// Whether two requests of the same `build` (in two of its looks) certainly place the same
    /// element: written at the same place, with the same `let`s in scope. Otherwise they may
    /// still be the same once expanded.
    pub fn same_request(&self, a: &Request, b: &Request) -> bool {
        let arena = self.ex.blueprints.borrow();
        let get = |r: &Request| arena.get(r.what.id.0 as usize).map(Vec::as_slice);
        let (Some([a]), Some([b])) = (get(a), get(b)) else {
            return false;
        };
        let piece = |p: &Piece<'_>| match *p {
            Piece::Node(n) => std::ptr::from_ref(n).addr(),
            Piece::Elem(e) => std::ptr::from_ref(e).addr(),
        };
        let (la, lb) = (&a.env.locals, &b.env.locals);
        a.pieces.iter().map(piece).eq(b.pieces.iter().map(piece))
            && a.env.frame.path == b.env.frame.path
            && la.len() == lb.len()
            && la
                .iter()
                .zip(lb.iter())
                .all(|((m, x), (n, y))| m == n && same_value(x, y))
    }

    /// Expands a request where it goes in the tree: under `placer`, which is `depth` component
    /// instances deep. The element (`None` after an error that leaves none), and the errors.
    pub fn expand_late(
        &mut self,
        r: &Request,
        placer: &Instance,
        depth: usize,
    ) -> (Option<Instance>, Vec<Diagnostic>) {
        let ex = &mut self.ex;
        let before = ex.diags.len();
        let Some(ts) = ex.markup_of(&Val::V(Value::Markup(r.what))) else {
            return (None, Vec::new());
        };
        let parent = placer.path.child(LATE_SEG);
        let mut sibs = Siblings::starting(&r.name.0, r.name.1 - 1);
        let mut out = Vec::new();
        ex.depth = depth;
        ex.thunks(&ts, &parent, &placer.props, &mut sibs, &mut out);
        ex.depth = 0;
        ex.take_picks();
        debug_assert!(out.len() <= 1 && out.iter().all(|i| i.path == r.path));
        (out.pop(), ex.diags.split_off(before))
    }

    /// The element at `path` was left out: values naming it become `none`.
    pub fn drop_late(&mut self, path: &Path) {
        self.ex.dropped.insert(path.to_string());
    }

    /// The bags and the expander's counts as they are now, to expand something only to look
    /// at it ([`Builder::restore_late`]).
    pub fn save_late(&self) -> LateState {
        LateState {
            bags: self.ex.bags.clone(),
            count: self.ex.count,
            statics: self.ex.static_inits.clone(),
        }
    }

    pub fn restore_late(&mut self, s: LateState) {
        self.ex.bags = s.bags;
        self.ex.count = s.count;
        self.ex.static_inits = s.statics;
    }

    /// Errors of the expanded late element `root`: a param that needs an element given one
    /// that was left out, and the runtime values written where they can't follow the state
    /// ([`super::places`], as for the rest of the tree).
    pub fn check_late(
        &self,
        root: &Instance,
        initial: &crate::reactive::Initial,
    ) -> Vec<Diagnostic> {
        let mut out = super::places::check(self.ex.ck, root, initial);
        if self.ex.dropped.is_empty() {
            return out;
        }
        let env = &self.ex.ck.env;
        for n in root.walk() {
            let Kind::Component { comp, name, .. } = &n.kind else {
                continue;
            };
            for a in n.attrs.iter().filter(|a| a.value == Value::None) {
                let Some(p) = env.comp(*comp).param(&a.name) else {
                    continue;
                };
                if !needs_element(&p.ty) {
                    continue;
                }
                out.push(
                    Diagnostic::error(
                        a.span.unwrap_or(n.span),
                        format!(
                            "`<{name}>` needs an element for `{}`, but the one given was left out: its spot was taken",
                            a.name
                        ),
                    )
                    .note(format!(
                        "make the param optional (`{}: {}? = none`), or place the other one with `blocked: \"override\"` or `\"error\"`",
                        a.name,
                        env.show(&p.ty)
                    )),
                );
            }
        }
        out
    }
}

/// Whether a param of type `t` must be given an element in the world.
fn needs_element(t: &Ty) -> bool {
    !matches!(t, Ty::Opt(_))
        && crate::check::types::is_elements(t)
        && crate::check::types::refs_of(t) == Some(true)
}

/// The frame of a component as its tree node has it (runtime values kept), for the elements
/// its `build` writes; `seen` is the frame the build runs in.
pub(super) fn own_frame<'a>(inst: &Instance, seen: &Frame<'a>) -> Frame<'a> {
    Frame {
        path: seen.path.clone(),
        params: inst
            .attrs
            .iter()
            .filter(|a| a.role == super::Role::Param)
            .map(|a| (a.name.clone(), Val::V(a.value.clone())))
            .collect(),
        props: inst.props.clone(),
        comp: seen.comp,
        rest: Vec::new(),
        srcs: seen.srcs.clone(),
        at: seen.at,
        ground: seen.ground.clone(),
    }
}

/// The paths of the late elements that were left out ([`Expander::live`]).
pub(super) type Dropped = BTreeSet<String>;
