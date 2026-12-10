//! Locked containers (docs/SCRIPT.md, "Locked containers"): `<chest locked>` is written with a
//! lock no item matches (realize, `version::chunk::container_lock`). `locked` is a field of the
//! container, as a door's `open` is: a script reads and assigns it (`chest.locked = false;`), and
//! a reactive `locked={...}` follows its state (a re-apply sink, `check::places::Reapply::Lock`).
//!
//! Each container whose lock something reads, writes or gives a value has a score
//! `#<container>.lock` in `<ns>.state` (1: locked), set on the first load to the lock as built.
//! An assignment stores it and calls its watchers, among them `<container>.lock`, which writes it
//! into the block: at once when its chunk is loaded, else it waits (`#<container>.lpending`) and
//! the reactive retry (`sys/reactive/retry`, armed through `.arm`) writes it once the chunk
//! loads. A reactive `locked` has an update (`<container>.locked`) watching what it reads: when
//! its value changes, it assigns the score the same way. Whichever ran last wins.

use super::Compiler;
use super::Unsup;
use super::flow::Num;
use super::names::{self, Holder};
use super::retry::{self, Part};
use crate::check::fields;
use crate::datapack::{Function, ResourceId};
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

    /// The score of `field` of the element at `p`, a field of a block that scripts may assign
    /// (`crate::check::fields::is_block_field`): a container's `locked`, or a block's own state.
    /// Only the block itself has it (user, 2026-12-10): never a component, even one whose root is
    /// that block, nor an element holding one. The checker reports this where it knows the
    /// element; this catches the rest (a `ref Prop` param, `x.children`).
    pub fn block_field_score(
        &mut self,
        p: &Path,
        field: &str,
        span: Span,
    ) -> Result<Holder, Unsup> {
        let wrong = match self.tree.node(p).map(|n| &n.kind) {
            Some(Kind::Vanilla {
                registry: Registry::Block,
                ..
            }) => None,
            Some(Kind::Component { name, .. }) => Some(format!(
                "{}; {}",
                fields::through_component(name, field),
                fields::expose_note(field)
            )),
            _ => Some(format!(
                "{}; {}",
                fields::not_a_block(&format!("`.{field}` of an element that"), field),
                fields::name_the_block(field)
            )),
        };
        if let Some(msg) = wrong {
            return Err(Unsup::wrong(span, msg));
        }
        if field == "locked" {
            self.lock_score(p, span)
        } else {
            self.moving_score(p, field, span)
        }
    }

    /// The lock score of the block at `p`, if it is a container.
    fn lock_score(&mut self, p: &Path, span: Span) -> Result<Holder, Unsup> {
        match self.containers_of(p).into_iter().find(|(c, _)| c == p) {
            Some((q, at)) => Ok(self.lock_known(&q, at)),
            None => Err(Unsup::wrong(
                span,
                "`.locked` of a block that isn't a container: containers (chests, barrels, shulker boxes...) have it",
            )),
        }
    }

    /// The container at `q` as one whose lock the scripts know: its score, whose writer
    /// watches it.
    fn lock_known(&mut self, q: &Path, at: BlockPos) -> Holder {
        let h = self.names.progress(q, "lock");
        let write = self.lock_fn(q);
        let ws = self.watchers.entry(h.clone()).or_default();
        if !ws.contains(&write) {
            ws.push(write);
        }
        self.locks.insert(q.clone(), at);
        h
    }

    /// Whether the container at `q` is locked in the world as built.
    fn locked_at_start(&self, q: &Path) -> bool {
        self.tree
            .node(q)
            .and_then(|n| n.attr("locked"))
            .map(|a| self.initial.value(&a.value))
            == Some(Value::Bool(true))
    }

    /// Finds containers with a reactive `locked` and watches what it reads; their scores start
    /// as built. Runs before anything assigning is compiled.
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
            let ir = match self.value_fn(&v, Num::Bool, span) {
                Ok(ir) => ir,
                Err(u) => {
                    self.unwatchable(span, &u);
                    continue;
                }
            };
            let follow = self.follow_fn(&p);
            if !self.watch(&follow, &[&ir], span) {
                continue;
            }
            let h = self.lock_known(&p, at);
            let initial = i32::from(self.locked_at_start(&p));
            let want = self.names.progress(&p, "lock.want");
            for h in [&h, &want] {
                self.load.cmd(cmd::score_init(&h.name, &h.obj, initial));
            }
            self.lock_watch.push((p, ir));
        }
    }

    fn lock_fn(&self, q: &Path) -> ResourceId {
        self.names.id(&format!("{}.lock", names::fn_path(q)))
    }

    fn follow_fn(&self, q: &Path) -> ResourceId {
        self.names.id(&format!("{}.locked", names::fn_path(q)))
    }

    /// The functions writing each container's lock, the updates of reactive ones, their load
    /// lines, and their lines in the retry. After everything that reads or assigns is compiled.
    pub fn lock_runtime(&mut self) {
        if self.locks.is_empty() {
            return;
        }
        let names = self.names.clone();
        let follows = std::mem::take(&mut self.lock_watch);
        let mut load = Function::new();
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

            let write = self.lock_fn(&q);
            let mut f = Function::new();
            f.comment("Its lock, once its chunk is loaded.");
            retry::when_loaded(
                &mut f,
                &names,
                &[cmd::if_loaded(at)],
                &cmd::call(&set.to_string()),
                &pending,
            );
            f.cmd(cmd::return_value(0));
            self.emit_fn(write.clone(), f);
            let line = retry::retry_line(&pending, &write);
            self.add_retry_lines(Part::Lock, [line]);

            // A container only scripts read or assign: its score starts as built (one with a
            // reactive `locked` started in `locks_watch`).
            if !follows.iter().any(|(p, _)| *p == q) {
                if load.is_empty() {
                    load.comment(
                        "Locked containers: as built, on the first load only (docs/SCRIPT.md).",
                    );
                }
                let initial = i32::from(self.locked_at_start(&q));
                load.cmd(cmd::score_init(&h.name, &h.obj, initial));
            }
        }
        // Reactive `locked`: when its value changes, the score, the block and what else reads it.
        for (q, ir) in follows {
            let fp = names::fn_path(&q);
            let h = names.progress(&q, "lock");
            let want = names.progress(&q, "lock.want");
            let now = names.progress(&q, "lock.now");
            let id = self.follow_fn(&q);
            let mut f = Function::new();
            f.comment(&format!(
                "<{}>'s `locked` follows the state: if its value changed, the lock and what reads it do.",
                q.0.last().map_or("", String::as_str)
            ));
            f.cmd(cmd::score_set(&now.name, &now.obj, 0));
            match ir.konst() {
                Some(1..) => {
                    f.cmd(cmd::score_set(&now.name, &now.obj, 1));
                }
                Some(_) => {}
                None => {
                    let mut base = 0;
                    let c = self.value_cond(&fp, &mut f, &ir, &mut base);
                    f.cmd(cmd::when(&c, &cmd::score_set(&now.name, &now.obj, 1)));
                }
            }
            f.cmd(cmd::when(
                &cmd::compare(&want.name, &want.obj, "=", &now.name, &now.obj),
                &cmd::return_value(0),
            ));
            for x in [&want, &h] {
                f.cmd(cmd::score_op(&x.name, &x.obj, "=", &now.name, &now.obj));
            }
            let watchers: Vec<ResourceId> = self.watchers.get(&h).cloned().unwrap_or_default();
            Self::call_watchers(&mut f, &watchers);
            f.cmd(cmd::return_value(1));
            self.emit_fn(id, f);
        }
        self.load.extend(&load);
    }
}
