//! Locked containers (docs/SCRIPT.md, "Locked containers"): `<chest locked>` is written with a
//! lock no item matches (realize, `version::chunk::container_lock`); `Prop.lock()` and
//! `Prop.unlock()` set and remove it at runtime, and a reactive `locked={...}` follows its state
//! (a re-apply sink, `check::places::Reapply::Lock`).
//!
//! Each container whose lock changes at runtime has a score `#<container>.lock` in
//! `<ns>.state` (1: locked) and `<container>.lock`, which writes it into the block: at once
//! when its chunk is loaded, else it waits (`#<container>.lpending`) and the reactive retry
//! (`sys/reactive/retry`, armed through `.arm`) writes it once the chunk loads. A reactive
//! `locked` has an update (`<container>.locked`) watching what it reads, which computes the
//! score and writes it; `lock()`/`unlock()` set the score and write it. Whichever ran last
//! wins.

use super::Compiler;
use super::ir::{Emitter, Num};
use super::names;
use super::reactive::{RETRY, RETRY_TICKS, retry_arm};
use super::{Unsup, timers::Job};
use crate::datapack::Function;
use crate::expand::{Kind, Path, Value};
use crate::layout::Thing;
use crate::syntax::ast::Registry;
use crate::syntax::source::Span;
use crate::version::commands as cmd;
use crate::world::BlockPos;

impl Compiler<'_> {
    /// The containers at or under `p` (in tree order): their element and block.
    pub fn containers_of(&self, p: &Path) -> Vec<(Path, BlockPos)> {
        self.tree
            .leaves
            .range(p.clone()..)
            .take_while(|(q, _)| q.0.starts_with(&p.0))
            .filter(|(_, t)| matches!(t, Thing::Block))
            .filter_map(|(q, _)| {
                let n = self.tree.node(q)?;
                let Kind::Vanilla {
                    registry: Registry::Block,
                    id,
                } = &n.kind
                else {
                    return None;
                };
                let state = crate::world::BlockState::parse(id).ok()?;
                let slots = crate::version::chunk::block_entity_slots(state.id())?;
                let at = self.tree.boxes.get(q)?.0;
                (slots > 0).then(|| (q.clone(), at))
            })
            .collect()
    }

    /// Finds containers with a reactive `locked` and watches what it reads. Runs before
    /// anything assigning is compiled.
    pub fn locks_watch(&mut self) {
        let nodes: Vec<(Path, Value, Span)> = self
            .tree
            .nodes
            .values()
            .filter_map(|n| {
                let a = n.attr("locked")?;
                matches!(a.value, Value::Runtime(_))
                    .then(|| (n.path.clone(), a.value.clone(), a.span.unwrap_or(n.span)))
            })
            .collect();
        for (p, v, span) in nodes {
            let Some((_, at)) = self.containers_of(&p).into_iter().find(|(q, _)| *q == p) else {
                continue;
            };
            let ir = match self.value_ir(&v, Num::Bool, span) {
                Ok(ir) => ir,
                Err(u) => {
                    self.unwatchable(span, &u);
                    continue;
                }
            };
            let update = self.names.id(&format!("{}.locked", names::fn_path(&p)));
            if !self.watch(&update, &[&ir], span) {
                continue;
            }
            self.lock_watch.push((p.clone(), ir));
            self.locks.insert(p, at);
        }
    }

    /// `x.lock()` / `x.unlock()`: every container at or under `p` locked or not.
    pub fn lock_cmds(&mut self, p: &Path, lock: bool, span: Span) -> Result<Vec<String>, Unsup> {
        let found = self.containers_of(p);
        if found.is_empty() {
            return Err(Unsup::new(
                span,
                "`lock()`/`unlock()` of something without a container",
            ));
        }
        let mut out = Vec::new();
        for (q, at) in found {
            let h = self.names.progress(&q, "lock");
            out.push(cmd::score_set(&h.name, &h.obj, i32::from(lock)));
            out.push(cmd::call(&self.lock_fn(&q).to_string()));
            self.locks.insert(q, at);
        }
        Ok(out)
    }

    fn lock_fn(&self, q: &Path) -> crate::datapack::ResourceId {
        self.names.id(&format!("{}.lock", names::fn_path(q)))
    }

    /// The functions writing each container's lock, the updates of reactive ones, their load
    /// lines, and their lines in the retry.
    pub fn lock_runtime(&mut self) {
        if self.locks.is_empty() {
            return;
        }
        let names = self.names.clone();
        let mut retry = Vec::new();
        for (q, at) in self.locks.clone() {
            let fp = names::fn_path(&q);
            let h = names.progress(&q, "lock");
            let pending = names.progress(&q, "lpending");
            let set = names.id(&format!("{fp}.lockset"));
            let mut g = Function::new();
            g.comment(&format!(
                "<{}> at {} {} {}: locked (no item opens it) or not, as #lock says.",
                q.0.last().map_or("", String::as_str),
                at.x,
                at.y,
                at.z
            ));
            g.cmd(cmd::when(
                &cmd::matches(&h.name, &h.obj, "1"),
                &cmd::lock_block(at),
            ));
            g.cmd(cmd::when(
                &cmd::not_matches(&h.name, &h.obj, "1"),
                &cmd::unlock_block(at),
            ));
            g.cmd(cmd::score_set(&pending.name, &pending.obj, 0));
            g.cmd(cmd::return_value(1));
            self.emit_fn(set.clone(), g);

            let mut f = Function::new();
            f.comment("Its lock, once its chunk is loaded.");
            f.cmd(format!(
                "execute {} run {}",
                cmd::if_loaded(at),
                cmd::return_run(&cmd::call(&set.to_string()))
            ));
            f.comment("Not loaded yet: try again later.");
            f.cmd(cmd::score_set(&pending.name, &pending.obj, 1));
            f.cmd(cmd::call(&retry_arm(&names).to_string()));
            f.cmd(cmd::return_value(0));
            self.emit_fn(self.lock_fn(&q), f);
            retry.push(format!(
                "execute {} run {}",
                cmd::matches(&pending.name, &pending.obj, "1"),
                cmd::call(&self.lock_fn(&q).to_string())
            ));
        }
        // Reactive `locked`: the update, and the score as the world was built.
        for (q, ir) in std::mem::take(&mut self.lock_watch) {
            let fp = names::fn_path(&q);
            let h = names.progress(&q, "lock");
            let mut f = Function::new();
            f.comment(&format!(
                "<{}>'s `locked` follows the state: whether it holds now, then the lock.",
                q.0.last().map_or("", String::as_str)
            ));
            f.cmd(cmd::score_set(&h.name, &h.obj, 0));
            match ir.as_const() {
                Some(1..) => {
                    f.cmd(cmd::score_set(&h.name, &h.obj, 1));
                }
                Some(_) => {}
                None => {
                    let mut em = Emitter::new(&names).calling(&fp, std::iter::once(&ir));
                    let c = em.cond(&mut f, &ir);
                    f.cmd(cmd::when(&c, &cmd::score_set(&h.name, &h.obj, 1)));
                }
            }
            f.cmd(cmd::return_run(&cmd::call(&self.lock_fn(&q).to_string())));
            self.emit_fn(names.id(&format!("{fp}.locked")), f);
            let initial = self
                .tree
                .node(&q)
                .and_then(|n| n.attr("locked"))
                .map(|a| self.initial.value(&a.value))
                == Some(Value::Bool(true));
            self.load
                .cmd(cmd::score_init(&h.name, &h.obj, i32::from(initial)));
        }
        match self.timer_jobs.iter_mut().find(|j| j.path == RETRY) {
            Some(j) => j.entries[0].extend(retry),
            None => self.timer_jobs.push(Job {
                path: RETRY.into(),
                period: RETRY_TICKS,
                what: super::reactive::retry_what(),
                entries: vec![retry],
                from_load: false,
            }),
        }
    }
}
