//! Blocks with a state of their own (docs/SCRIPT.md, "Blocks with a state of their own"): a lever's
//! `on`, a door's, trapdoor's or gate's `open` (the table: [`crate::version::moving`]).
//!
//! The state is a score like a component's, `#<block>.on` in `<ns>.state`, so everything that follows
//! state follows it. It is told by whatever changes it:
//! - **a player's hand**: the click on the real block fires an advancement naming its place
//!   ([`cmd::advancement_on_block_use`]), whose `<block>.click` reads the block (`.hand`) before it
//!   starts the handlers. Nothing is polled;
//! - **a script** (`valve.on = false;`): an assignment, which sets the score and calls what watches
//!   it. The block's writer, `<block>.<field>.write`, is one of those;
//! - **the markup** (`<iron_trapdoor open={opened}/>`): `<block>.<field>.follow` watches what the value
//!   reads and assigns the score when the value changes. Last writer wins, as everywhere.
//!
//! `.write` sets the block at once where its chunk is loaded, else the retry does
//! ([`super::retry`]). A block in a reactive `{% if %}` is written only while its case shows; when
//! the case comes back its template draws the block as built, and the switch runs `.write` again
//! ([`Compiler::moving_resets`]). Which states to set is known once realize drew the block, so the
//! last step (`.set`) is written after it ([`set_functions`], as for doorways).
//!
//! Only blocks something reads, writes or gives a value get any of this. Every block that
//! answers a hand and has an `on:use` gets its click this way, with or without a state.

use std::collections::BTreeMap;

use super::ir::{Emitter, Ir, Num};
use super::names::{self, Holder, Names};
use super::retry::{self, Part};
use super::{Compiler, Unsup};
use crate::datapack::{Function, ResourceId};
use crate::expand::{Kind, Path, Value};
use crate::layout::Size3;
use crate::syntax::ast::Registry;
use crate::syntax::source::Span;
use crate::version::commands as cmd;
use crate::version::moving::{self, Moving};
use crate::world::{BlockPos, BlockState};

/// One block whose state the scripts know.
#[derive(Clone, Debug)]
pub struct MovingBlock {
    pub path: Path,
    pub state: Moving,
    /// Its vanilla id, and its (lowest) block.
    pub id: String,
    pub at: BlockPos,
    /// The score: 1 while the state holds.
    pub score: Holder,
    /// The load function sets it already ([`Compiler::moving_states`]).
    pub early: bool,
    /// `.set`: the block as the score says (after realize, [`set_functions`]).
    pub set: ResourceId,
}

/// The click on a block that answers a hand: what its function does after reading the block.
pub struct HandClick {
    pub path: Path,
    /// The block (a component's element may be nothing but one).
    pub block: Path,
    pub body: Function,
}

impl<'a> Compiler<'a> {
    /// The vanilla blocks at or under `p`, with their ids (the cases of `{% if %}`s included).
    fn blocks_at(&self, p: &Path) -> Vec<(Path, String)> {
        self.tree
            .nodes
            .range(p.clone()..)
            .take_while(|(q, _)| q.0.starts_with(&p.0))
            .filter_map(|(q, n)| match &n.kind {
                Kind::Vanilla {
                    registry: Registry::Block,
                    id,
                } => Some((q.clone(), id.clone())),
                _ => None,
            })
            .collect()
    }

    /// The block that answers a hand which the element at `p` is, or is nothing but (a component
    /// around one).
    pub fn hand_block(&self, p: &Path) -> Option<Path> {
        let found = self.blocks_at(p);
        let [(q, id)] = found.as_slice() else {
            return None;
        };
        (moving::answers_a_hand(id) && self.tree.own_box(p) == self.tree.own_box(q))
            .then(|| q.clone())
    }

    /// The score of `field` of the element at `p`: its block's, or that of the only block in it
    /// that has one.
    pub fn moving_score(&mut self, p: &Path, field: &str, span: Span) -> Result<Holder, Unsup> {
        let found: Vec<Path> = self
            .blocks_at(p)
            .into_iter()
            .filter(|(_, id)| moving::moving(id).is_some_and(|m| m.field == field))
            .map(|(q, _)| q)
            .collect();
        match found.as_slice() {
            [q] => self.moving_block(q).map(|m| m.score).ok_or_else(|| {
                Unsup::new(span, format!("`.{field}` of a block that isn't placed"))
            }),
            [] => Err(Unsup::new(
                span,
                format!("`.{field}` of something without it"),
            )),
            _ => Err(Unsup::new(
                span,
                format!(
                    "`.{field}` of something with {} blocks that have it",
                    found.len()
                ),
            )),
        }
    }

    /// The block at `q` as one the scripts know (registered the first time).
    fn moving_block(&mut self, q: &Path) -> Option<MovingBlock> {
        if let Some(m) = self.moving.get(q) {
            return Some(m.clone());
        }
        let Kind::Vanilla { id, .. } = &self.tree.node(q)?.kind else {
            return None;
        };
        let state = moving::moving(id)?;
        let at = self.tree.own_box(q)?.0;
        let m = MovingBlock {
            path: q.clone(),
            state,
            id: id.clone(),
            at,
            score: self.names.progress(q, state.field),
            early: false,
            set: self.moving_fn(q, state, "set"),
        };
        // The block is one of what follows its state.
        let write = self.moving_fn(q, state, "write");
        self.watchers
            .entry(m.score.clone())
            .or_default()
            .insert(write);
        self.moving.insert(q.clone(), m.clone());
        Some(m)
    }

    fn moving_fn(&self, q: &Path, m: Moving, what: &str) -> ResourceId {
        self.names
            .id(&format!("{}.{}.{what}", names::fn_path(q), m.field))
    }

    /// Finds the blocks whose state is given a value that follows the state, and those that come
    /// and go (what a player did to one is remembered). Before anything assigning is compiled.
    pub fn moving_watch(&mut self) {
        let all: Vec<(Path, Moving)> = self
            .tree
            .nodes
            .values()
            .filter_map(|n| match &n.kind {
                Kind::Vanilla {
                    registry: Registry::Block,
                    id,
                } => Some((n.path.clone(), moving::moving(id)?)),
                _ => None,
            })
            .collect();
        for (q, m) in all {
            let value = self.tree.node(&q).and_then(|n| {
                let a = n.attr(m.field)?;
                matches!(a.value, Value::Runtime(_))
                    .then(|| (a.value.clone(), a.span.unwrap_or(n.span)))
            });
            if let Some((v, span)) = value {
                let ir = match self.value_ir(&v, Num::Bool, span) {
                    Ok(ir) => ir,
                    Err(u) => {
                        self.unwatchable(span, &u);
                        continue;
                    }
                };
                let follow = self.moving_fn(&q, m, "follow");
                if self.watch(&follow, &[&ir], span) && self.moving_block(&q).is_some() {
                    self.moving_values.insert(q, ir);
                }
            } else if m.by_hand
                && self
                    .switches
                    .within(&q)
                    .first()
                    .is_some_and(|&(s, _)| self.switches.has_blocks(s))
            {
                self.moving_block(&q);
            }
        }
    }

    /// The states as the world is built, on the first load: those something follows, before it is
    /// first computed. (One only scripts read is known later: [`Self::moving_runtime`].)
    pub fn moving_states(&mut self) {
        let mut load = Function::new();
        for m in self.moving.clone().into_values() {
            self.moving_init(&m, &mut load);
        }
        for m in self.moving.values_mut() {
            m.early = true;
        }
        self.load.extend(&load);
    }

    fn moving_init(&self, m: &MovingBlock, load: &mut Function) {
        if load.is_empty() {
            load.comment("Blocks with a state of their own: as built, on the first load only (docs/SCRIPT.md).");
        }
        let initial = i32::from(self.moving_start(m));
        load.cmd(cmd::score_init(&m.score.name, &m.score.obj, initial));
    }

    /// Whether the state holds in the initial world.
    fn moving_start(&self, m: &MovingBlock) -> bool {
        self.tree
            .node(&m.path)
            .and_then(|n| n.attr(m.state.field))
            .map(|a| self.initial.value(&a.value))
            == Some(Value::Bool(true))
    }

    /// What outer switch `s` runs after placing a case: the blocks in it as their states say.
    pub fn moving_resets(&self, s: usize) -> Vec<String> {
        self.moving
            .values()
            .filter(|m| {
                self.switches
                    .within(&m.path)
                    .first()
                    .is_some_and(|&(o, _)| o == s)
            })
            .map(|m| cmd::call(&self.moving_fn(&m.path, m.state, "write").to_string()))
            .collect()
    }

    /// The click function and advancement of every block that answers a hand: those with
    /// handlers, and those whose state is known.
    fn hand_clicks(&mut self) {
        let mut clicks = std::mem::take(&mut self.hand_clicks);
        for m in self.moving.values().filter(|m| m.state.by_hand) {
            if !clicks.iter().any(|c| c.block == m.path) {
                clicks.push(HandClick {
                    path: m.path.clone(),
                    block: m.path.clone(),
                    body: Function::new(),
                });
            }
        }
        for c in clicks {
            let Some((at, size)) = self.tree.own_box(&c.block) else {
                continue;
            };
            let Some(Kind::Vanilla { id, .. }) = self.tree.node(&c.block).map(|n| n.kind.clone())
            else {
                continue;
            };
            let elem = names::fn_path(&c.path);
            let click = self.names.id(&format!("{elem}.click"));
            let adv = self.names.id(&elem);
            let (tag, loc) = self
                .tree
                .node(&c.path)
                .map_or((String::new(), String::new()), |n| {
                    (n.tag.clone(), self.loc(n.span))
                });
            let mut f = Function::new();
            f.comment(&format!(
                "A player used <{tag}> ({loc}), which showed its own reaction; runs as that player."
            ));
            f.cmd(cmd::advancement_revoke_self(&adv.to_string()));
            // Two cases may have the same block in the same place.
            for hidden in self.hidden(&c.block) {
                f.cmd(cmd::when(&hidden, &cmd::return_value(0)));
            }
            if let Some(m) = self.moving.get(&c.block).filter(|m| m.state.by_hand) {
                f.cmd(cmd::call(
                    &self.moving_fn(&m.path, m.state, "hand").to_string(),
                ));
            }
            f.extend(&c.body);
            f.cmd(cmd::return_value(1));
            self.emit_fn(click.clone(), f);
            if !self.top_level.contains(&click) {
                self.top_level.push(click.clone());
            }
            self.advancements.insert(
                adv,
                cmd::advancement_on_block_use(at, size_of(size), &id, &click.to_string()),
            );
        }
    }

    /// For each reactive `{% if %}` around `p`, the `execute` condition that it shows another case.
    fn hidden(&self, p: &Path) -> Vec<String> {
        self.shown_cases(p)
            .into_iter()
            .flatten()
            .map(|(h, k)| cmd::not_matches(&h.name, &h.obj, &k.to_string()))
            .collect()
    }

    /// Every function of the blocks known, their load lines and their lines in the retry. After
    /// everything that reads or assigns is compiled.
    pub fn moving_runtime(&mut self) {
        self.hand_clicks();
        let names = self.names.clone();
        let mut load = Function::new();
        for m in self.moving.clone().into_values() {
            let (q, s) = (&m.path, &m.score);
            let what = format!(
                "<{}>'s `{}`",
                q.0.last().map_or("", String::as_str),
                m.state.field
            );
            let write = self.moving_fn(q, m.state, "write");
            let pending = names.progress(q, &format!("{}.pending", m.state.field));

            // write
            let mut f = Function::new();
            f.comment(&format!(
                "{what}: the block at {} {} {} as the score says, once its chunk is loaded.",
                m.at.x, m.at.y, m.at.z
            ));
            for hidden in self.hidden(q) {
                f.comment("Another case shows: written when this one does.");
                f.cmd(cmd::when(
                    &hidden,
                    &cmd::return_run(&cmd::score_set(&pending.name, &pending.obj, 0)),
                ));
            }
            retry::when_loaded(
                &mut f,
                &names,
                &[cmd::if_loaded(m.at)],
                &cmd::call(&m.set.to_string()),
                &pending,
            );
            f.cmd(cmd::return_value(0));
            self.emit_fn(write.clone(), f);
            self.add_retry_lines(Part::Lock, [retry::retry_line(&pending, &write)]);

            let others: Vec<ResourceId> = self
                .watchers
                .get(s)
                .into_iter()
                .flatten()
                .filter(|w| **w != write)
                .cloned()
                .collect();

            // hand
            let now = names.progress(q, &format!("{}.now", m.state.field));
            if m.state.by_hand {
                let mut f = Function::new();
                f.comment(&format!(
                    "{what} after a player used it: as the block is now, then what follows it."
                ));
                f.cmd(cmd::score_set(&now.name, &now.obj, 0));
                let on = BlockState::new(&m.id).with(m.state.property, "true");
                f.cmd(cmd::when(
                    &cmd::if_block(m.at, &on),
                    &cmd::score_set(&now.name, &now.obj, 1),
                ));
                f.cmd(cmd::when(
                    &cmd::compare(&s.name, &s.obj, "=", &now.name, &now.obj),
                    &cmd::return_value(0),
                ));
                f.cmd(cmd::score_op(&s.name, &s.obj, "=", &now.name, &now.obj));
                Self::call_watchers(&mut f, &others);
                f.cmd(cmd::return_value(1));
                self.emit_fn(self.moving_fn(q, m.state, "hand"), f);
            }

            // follow
            if !m.early {
                self.moving_init(&m, &mut load);
            }
            if let Some(ir) = self.moving_values.get(q).cloned() {
                let initial = self.moving_start(&m);
                let want = names.progress(q, &format!("{}.want", m.state.field));
                let id = self.moving_fn(q, m.state, "follow");
                let mut f = Function::new();
                f.comment(&format!(
                    "{what} follows the state: if its value changed, the block and what follows it do."
                ));
                f.cmd(cmd::score_set(&now.name, &now.obj, 0));
                let mut em = Emitter::new(&names).calling(&id.path, [&ir]);
                let c = em.cond(&mut f, &ir);
                f.cmd(cmd::when(&c, &cmd::score_set(&now.name, &now.obj, 1)));
                f.cmd(cmd::when(
                    &cmd::compare(&want.name, &want.obj, "=", &now.name, &now.obj),
                    &cmd::return_value(0),
                ));
                for h in [&want, s] {
                    f.cmd(cmd::score_op(&h.name, &h.obj, "=", &now.name, &now.obj));
                }
                f.cmd(cmd::call(&write.to_string()));
                Self::call_watchers(&mut f, &others);
                f.cmd(cmd::return_value(1));
                self.emit_fn(id.clone(), f);
                load.cmd(cmd::score_init(&want.name, &want.obj, i32::from(initial)));
                load.cmd(cmd::call(&id.to_string()));
            }
        }
        self.load.extend(&load);
    }

    /// `x.on` as a value.
    pub fn moving_ir(&mut self, p: &Path, field: &str, span: Span) -> Result<Ir, Unsup> {
        Ok(Ir::Score(self.moving_score(p, field, span)?, Num::Bool))
    }
}

fn size_of(s: Size3) -> [i32; 3] {
    [s.w, s.h, s.d]
}

/// After realize: each known block's `.set`, from the block realize drew (`drawn`, by path).
pub fn set_functions(
    names: &Names,
    moving: &[MovingBlock],
    drawn: &BTreeMap<Path, BlockState>,
) -> Vec<(ResourceId, Function)> {
    let mut out = Vec::new();
    for m in moving {
        let pending = names.progress(&m.path, &format!("{}.pending", m.state.field));
        let mut f = Function::new();
        f.comment(&format!(
            "The `{}` at {} {} {}: its state as #{}.{} says.",
            m.id, m.at.x, m.at.y, m.at.z, m.path, m.state.field
        ));
        f.cmd(cmd::score_set(&pending.name, &pending.obj, 0));
        for (value, cond) in [
            ("true", cmd::matches(&m.score.name, &m.score.obj, "1")),
            ("false", cmd::not_matches(&m.score.name, &m.score.obj, "1")),
        ] {
            let Some(built) = drawn.get(&m.path) else {
                continue;
            };
            let want = built.clone().with(m.state.property, value);
            // A hand may have turned it round: it keeps the way it faces.
            if m.state.turns {
                let (way, back) = moving::turned_round(&want);
                f.cmd(format!(
                    "execute {cond} {} run {}",
                    cmd::if_block(m.at, &BlockState::new(&m.id).with("facing", way)),
                    cmd::return_run(&cmd::setblock_strict(m.at, &back))
                ));
            }
            // Both halves of a door, without updates, so neither breaks the other.
            for (i, part) in moving::parts(&want).iter().enumerate() {
                f.cmd(cmd::when(
                    &cond,
                    &cmd::setblock_strict(m.at.offset(0, i as i32, 0), part),
                ));
            }
        }
        f.cmd(cmd::return_value(1));
        out.push((m.set.clone(), f));
    }
    out
}
