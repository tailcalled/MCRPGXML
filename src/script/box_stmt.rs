//! `box.set`, `box.fill` and `box.clear` in runtime code (docs/SCRIPT.md, "`box` at
//! runtime"): the call site. The queue that makes the writes is [`super::super::boxes`].

use super::ir::Opnd;
use super::*;
use crate::expand::interp::{BOX_LIMIT, ShellMark, shaped, waterlogged};
use crate::syntax::ast::BinOp;
use crate::syntax::source::Span;
use crate::world::Frame;

/// Why a block, a `facing` or `waterlogged` must be known when the map is compiled.
const KNOWN_BLOCK: &str = "the block is written into the command when the map is compiled; choose between blocks with `if`: `if open { box.set(x, 0, 0, \"air\"); } else { box.set(x, 0, 0, \"oak_fence\"); }` (coordinates may be computed at runtime)";

impl<'a> Gen<'_, 'a> {
    /// `box.<method>(...)` in a handler or function of a build component: a write through its
    /// frame. Errors are reported here (and `Ok` returned); `Err` is a call this doesn't
    /// handle (a box that isn't the component's own).
    pub(super) fn box_call(
        &mut self,
        name: &str,
        args: &[Option<&'a Expr>],
        call: &'a Expr,
        f: &mut Function,
    ) -> Result<(), Unsup> {
        let span = call.span;
        let arg = |i: usize| args.get(i).copied().flatten();
        let base = match &call.kind {
            ExprKind::Call(c, _) => match &c.kind {
                ExprKind::Member(b, _) => Some(&**b),
                _ => None,
            },
            _ => None,
        };
        let is = |e: &Expr, want: fn(&NameRef) -> bool| {
            self.c
                .ck
                .table(self.decl.file)
                .names
                .get(&e.id)
                .is_some_and(want)
        };
        let own_box = |e: &Expr| is(e, |n| matches!(n, NameRef::BuildBox(_)));
        // The build's own box, or `box.at(mark)` (an attachment's box at one of its marks).
        let at = match base {
            Some(b) if own_box(b) => None,
            Some(Expr {
                kind: ExprKind::Call(c, at_args),
                ..
            }) if matches!(&c.kind, ExprKind::Member(b, m) if m.name == "at" && own_box(b)) => {
                Some(at_args.first().map(|a| &a.value))
            }
            _ => {
                return Err(Unsup::new(
                    span,
                    format!("`{name}` on a box passed at runtime"),
                ));
            }
        };
        let method = name.trim_start_matches("Box.");
        if !matches!(method, "set" | "fill" | "clear") {
            self.c.diags.push(
                Diagnostic::error(
                    span,
                    format!("`box.{method}` runs only in `build`, when the map is compiled"),
                )
                .note("at runtime a handler changes the build's blocks with `box.set`, `box.fill` and `box.clear`"),
            );
            return Ok(());
        }
        let Some(frame) = self.c.tree.frames.get(&self.key.inst).copied() else {
            self.c.diags.push(
                Diagnostic::error(
                    span,
                    format!(
                        "`box.{method}` at runtime writes where the build stands, and `{}` wasn't placed as a build",
                        self.key.inst
                    ),
                )
                .note("a build writes at runtime where layout placed it: a prop, or an attachment of a building"),
            );
            return Ok(());
        };
        // `box.at(mark)`: through the mark, then the building's frame.
        let mark = match at {
            None => None,
            Some(e) => match self.runtime_mark(e, span)? {
                Some(Some(m)) => Some(m),
                // `box.at(none)`, or a mark the building doesn't have: nothing is written.
                Some(None) => return Ok(()),
                None => return Ok(()),
            },
        };
        let n = if method == "fill" { 6 } else { 3 };
        let mut local = Vec::new();
        for i in 0..n {
            let Some(e) = arg(i) else {
                return Err(Unsup::new(
                    span,
                    format!("`box.{method}` without its coordinates"),
                ));
            };
            let ir = self.c.num(&lx!(self), e)?;
            if ir.num() != Num::Int {
                return Err(Unsup::new(e.span, "a box coordinate that isn't an `int`"));
            }
            if let Some(v) = ir.as_const()
                && !(-BOX_LIMIT..=BOX_LIMIT).contains(&v)
            {
                self.c.diags.push(
                    Diagnostic::error(e.span, format!("box coordinate {v} is outside the build box"))
                        .note(format!("box coordinates go from -{BOX_LIMIT} to {BOX_LIMIT}; (0, 0, 0) is the bottom centre of the component")),
                );
                return Ok(());
            }
            local.push(ir);
        }
        let block = match method {
            "clear" => "minecraft:air".to_string(),
            "fill" => match self.box_block(arg(6), None, None, (frame, mark.as_ref()), span)? {
                Some(b) => b,
                None => return Ok(()),
            },
            _ => match self.box_block(arg(3), arg(4), arg(5), (frame, mark.as_ref()), span)? {
                Some(b) => b,
                None => return Ok(()),
            },
        };
        if method == "fill" {
            let known: Option<Vec<i32>> = local.iter().map(Ir::as_const).collect();
            if let Some(c) = known {
                let len = |a: i32, b: i32| i64::from((a - b).abs()) + 1;
                let vol = len(c[0], c[3]) * len(c[1], c[4]) * len(c[2], c[5]);
                if vol > cmd::FILL_LIMIT {
                    self.c.diags.push(
                        Diagnostic::error(span, format!("`box.fill` of {vol} blocks at runtime"))
                            .note(format!("the game fills at most {} blocks with one command; split it into smaller boxes", cmd::FILL_LIMIT)),
                    );
                    return Ok(());
                }
            }
        }
        // Local to world, through the mark (if any) and the frame (a turn and a shift).
        let a = match &mark {
            None => frame.affine(),
            Some(m) => {
                let w = |p| frame.world(m.at(p));
                let (o, ex, ez) = (w((0, 0, 0)), w((1, 0, 0)), w((0, 0, 1)));
                crate::world::frame::Affine {
                    k: [o.x, o.y, o.z],
                    ax: ex.x - o.x,
                    bx: ez.x - o.x,
                    az: ex.z - o.z,
                    bz: ez.z - o.z,
                }
            }
        };
        let lin = |k: i32, terms: [(i32, &Ir); 2]| -> Result<Ir, Unsup> {
            let mut out = Ir::Const(k, Num::Int);
            for (c, v) in terms {
                if c != 0 {
                    let op = if c > 0 { BinOp::Add } else { BinOp::Sub };
                    out = ir::binary(op, out, v.clone()).map_err(|m| Unsup::new(span, m))?;
                }
            }
            Ok(out)
        };
        let mut world = Vec::new();
        for p in local.chunks(3) {
            let (x, y, z) = (&p[0], &p[1], &p[2]);
            world.push(lin(a.k[0], [(a.ax, x), (a.bx, z)])?);
            world.push(lin(a.k[1], [(1, y), (0, y)])?);
            world.push(lin(a.k[2], [(a.az, x), (a.bz, z)])?);
        }
        let keys = ["x", "y", "z", "x2", "y2", "z2"];
        let st = self.c.box_storage();
        let drain = self.c.box_drain().to_string();
        let has_call = world.iter().any(Ir::has_call);
        let mut known = Vec::new();
        let mut stores = Vec::new();
        {
            let mut em = self.emitter(has_call);
            for (k, ir) in keys.iter().zip(&world) {
                match em.eval(f, ir) {
                    Opnd::Const(v) => known.push(format!("{k}:{v}")),
                    Opnd::Score(h) => stores.push(cmd::store_in_storage(
                        &st,
                        &format!("w.{k}"),
                        &cmd::score_get(&h.name, &h.obj),
                    )),
                }
            }
        }
        known.push(format!("b:{}", crate::version::json_string(&block)));
        let compound = format!("{{{}}}", known.join(","));
        if stores.is_empty() {
            f.cmd(cmd::storage_append(&st, "q", &compound));
        } else {
            f.cmd(cmd::storage_set(&st, "w", &compound));
            for s in stores {
                f.cmd(s);
            }
            f.cmd(cmd::storage_append_from(&st, "q", "w"));
        }
        f.cmd(cmd::call(&drain));
        self.c.box_used = true;
        Ok(())
    }

    /// The block a runtime `box.set`/`box.fill` writes, with its `facing` and `waterlogged`,
    /// turned with the build: known when the map is compiled. `None`: an error was reported.
    fn box_block(
        &mut self,
        block: Option<&'a Expr>,
        facing: Option<&'a Expr>,
        wet: Option<&'a Expr>,
        (frame, mark): (Frame, Option<&ShellMark>),
        span: Span,
    ) -> Result<Option<String>, Unsup> {
        let Some(be) = block else {
            return Err(Unsup::new(span, "a box write without its block"));
        };
        let Some(id) = self.known_text(be)? else {
            self.c.diags.push(
                Diagnostic::error(
                    be.span,
                    "the block `box` writes at runtime must be known when the map is compiled",
                )
                .note(KNOWN_BLOCK),
            );
            return Ok(None);
        };
        let facing = match facing {
            None => None,
            Some(e) => match self.known_text(e)? {
                Some(t) => Some(t),
                None if matches!(self.c.lower(&lx!(self), e)?, RVal::Const(Value::None)) => None,
                None => {
                    self.c.diags.push(
                        Diagnostic::error(
                            e.span,
                            "`facing` must be known when the map is compiled",
                        )
                        .note(KNOWN_BLOCK),
                    );
                    return Ok(None);
                }
            },
        };
        let wet = match wet {
            None => false,
            Some(e) => match self.c.num(&lx!(self), e)?.as_const() {
                Some(v) => v != 0,
                None => {
                    self.c.diags.push(
                        Diagnostic::error(
                            e.span,
                            "`waterlogged` must be known when the map is compiled",
                        )
                        .note(KNOWN_BLOCK),
                    );
                    return Ok(None);
                }
            },
        };
        let shaped = match shaped(&id, facing.as_deref(), None) {
            Ok(b) if wet => waterlogged(&b),
            Ok(b) => b,
            Err(m) => {
                self.c.diags.push(Diagnostic::error(be.span, m));
                return Ok(None);
            }
        };
        match crate::world::BlockState::parse(&shaped) {
            Ok(s) => {
                let rotate = crate::version::block_states::rotate;
                let s = match mark {
                    Some(m) => rotate(&s, m.turn()),
                    None => s,
                };
                Ok(Some(rotate(&s, frame.turn).to_string()))
            }
            Err(m) => {
                self.c.diags.push(Diagnostic::error(be.span, m));
                Ok(None)
            }
        }
    }

    /// The mark of `box.at(e)` in an attachment's runtime code: `e` must name it when the map
    /// is compiled, `shell.mark(<known name>)` (picked as the build picked it: seeded by the
    /// building and the attachment's path) or `none`. `Some(None)`: no mark (nothing is
    /// written); `None`: an error was reported.
    fn runtime_mark(
        &mut self,
        e: Option<&'a Expr>,
        span: Span,
    ) -> Result<Option<Option<ShellMark>>, Unsup> {
        let Some(e) = e else {
            return Err(Unsup::new(span, "`box.at` without its mark"));
        };
        if matches!(e.kind, ExprKind::None) {
            return Ok(Some(None));
        }
        let names = &self.c.ck.table(self.decl.file).names;
        let named = match &e.kind {
            ExprKind::Call(c, args) => match &c.kind {
                ExprKind::Member(s, m)
                    if m.name == "mark"
                        && matches!(names.get(&s.id), Some(NameRef::BuildShell(_))) =>
                {
                    args.first().map(|a| &a.value)
                }
                _ => None,
            },
            _ => None,
        };
        let name = match named {
            Some(n) => self.known_text(n)?,
            None => None,
        };
        let Some(name) = name else {
            self.c.diags.push(
                Diagnostic::error(
                    e.span,
                    "at runtime, `box.at` takes `shell.mark(name)` with a name known when the map is compiled",
                )
                .note("the writes go into commands when the map is compiled, so their mark must be known then: write `box.at(shell.mark(\"door\")).set(...)`"),
            );
            return Ok(None);
        };
        let inst = self.key.inst.clone();
        let Some(shell) = self.c.tree.attach_shells.get(&inst).cloned() else {
            self.c.diags.push(
                Diagnostic::error(
                    e.span,
                    format!("`box.at` at runtime needs a building's attachment, and `{inst}` isn't one"),
                )
                .note("only an attachment (a build that takes the shell) placed in a building has marks"),
            );
            return Ok(None);
        };
        let found: Vec<usize> = (0..shell.marks.len())
            .filter(|&k| shell.marks[k].name == name)
            .collect();
        if found.is_empty() {
            return Ok(Some(None));
        }
        // As `shell.mark(name)` picked in the build (`expand::eval`, "Shell.mark").
        let mut r = crate::rng::Rng::new(shell.key)
            .fork_path(inst.segments())
            .fork(&name);
        let k = found[r.below(found.len() as u64) as usize];
        Ok(Some(Some(shell.marks[k].clone())))
    }

    /// Text known when the map is compiled (a block id, a direction), or `None` (also for
    /// what can't be lowered at all: it can't be known either).
    fn known_text(&mut self, e: &'a Expr) -> Result<Option<String>, Unsup> {
        let Ok(v) = self.c.lower(&lx!(self), e) else {
            return Ok(None);
        };
        Ok(match v {
            RVal::Const(Value::Id { id, .. }) => Some(id),
            RVal::Const(Value::Text(t)) => Some(t),
            RVal::Text(pieces) => pieces
                .iter()
                .map(|p| match p {
                    Piece::Lit(t) => Some(t.as_str()),
                    _ => None,
                })
                .collect::<Option<Vec<_>>>()
                .map(|v| v.concat()),
            _ => None,
        })
    }
}
