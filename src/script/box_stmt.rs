//! `box.set`, `box.fill` and `box.clear` in runtime code (docs/SCRIPT.md, "`box` at
//! runtime"): the call site. The queue that makes the writes is [`super::super::boxes`].

use super::ir::Opnd;
use super::*;
use crate::build::BuildFrame;
use crate::expand::interp::{BOX_LIMIT, shaped, waterlogged};
use crate::syntax::ast::BinOp;
use crate::syntax::source::Span;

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
        let own = base.is_some_and(|b| {
            matches!(
                self.c.ck.table(self.decl.file).names.get(&b.id),
                Some(NameRef::BuildBox(_))
            )
        });
        if !own {
            return Err(Unsup::new(
                span,
                format!("`{name}` on a box passed at runtime"),
            ));
        }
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
                .note("an attachment's box (placed at a building's mark) can't be written at runtime yet"),
            );
            return Ok(());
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
            "fill" => match self.box_block(arg(6), None, None, frame, span)? {
                Some(b) => b,
                None => return Ok(()),
            },
            _ => match self.box_block(arg(3), arg(4), arg(5), frame, span)? {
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
        // Local to world, through the frame (a turn and a shift).
        let a = frame.affine();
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
        frame: BuildFrame,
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
            Ok(s) => Ok(Some(
                crate::version::block_states::rotate(&s, frame.turn).to_string(),
            )),
            Err(m) => {
                self.c.diags.push(Diagnostic::error(be.span, m));
                Ok(None)
            }
        }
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
