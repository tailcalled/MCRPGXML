//! The poll timer, and what an IR expression reads.
//!
//! Inventories change without an assignment the compiler could see, so a reactive `{% if %}`
//! or a `when` block whose value reads them (`party.has(x)`, `party.count(x) >= 5`) is
//! checked by `<ns>:quests.poll` every [`POLL_TICKS`] ticks instead; a `when` check only
//! while the leading conjuncts of its value that read scores hold ([`super::when::poll_guard`]:
//! a quest step's `active && party.has(x)` costs one condition while the step isn't
//! active). The name is the quest system's (std/quests.rml, whose steps are the usual
//! reason a map has one), kept so per-tick costs stay comparable.

use std::collections::BTreeSet;

use super::Compiler;
use super::ir::Ir;
use super::names::Holder;
use crate::datapack::Function;
use crate::version::commands as cmd;

/// The score holders an expression reads.
pub(super) fn reads(ir: &Ir, out: &mut BTreeSet<Holder>) {
    match ir {
        Ir::Score(h, _) => {
            out.insert(h.clone());
        }
        Ir::Const(..) | Ir::Random(..) => {}
        Ir::Widen(a) | Ir::Neg(a) | Ir::Not(a) | Ir::Chance(a) => reads(a, out),
        Ir::Arith(_, a, b, _) | Ir::Cmp(_, a, b) | Ir::And(a, b) | Ir::Or(a, b) => {
            reads(a, out);
            reads(b, out);
        }
        Ir::If(c, a, b, _) => {
            reads(c, out);
            reads(a, out);
            reads(b, out);
        }
        Ir::Call(c, _) => {
            for (_, a) in &c.args {
                reads(a, out);
            }
        }
        Ir::Inv(_) => {}
    }
}

/// Whether an expression reads inventories (which no assignment announces, so what reads
/// them is polled).
pub(super) fn reads_items(ir: &Ir) -> bool {
    match ir {
        Ir::Inv(_) => true,
        Ir::Const(..) | Ir::Score(..) | Ir::Random(..) => false,
        Ir::Widen(a) | Ir::Neg(a) | Ir::Not(a) | Ir::Chance(a) => reads_items(a),
        Ir::Arith(_, a, b, _) | Ir::Cmp(_, a, b) | Ir::And(a, b) | Ir::Or(a, b) => {
            reads_items(a) || reads_items(b)
        }
        Ir::If(c, a, b, _) => reads_items(c) || reads_items(a) || reads_items(b),
        Ir::Call(c, _) => c.args.iter().any(|(_, a)| reads_items(a)),
    }
}

/// How often what reads inventories is checked, in ticks.
pub const POLL_TICKS: u32 = 20;

impl Compiler<'_> {
    /// The timer: every [`POLL_TICKS`] ticks, each polled update or `when` check (under its
    /// guard). Started on load (`replace`, so a `/reload` doesn't start a second timer).
    pub fn poll_timer(&mut self) {
        if self.polled_switches.is_empty() {
            return;
        }
        let id = self.names.id("quests.poll");
        let mut f = Function::new();
        f.comment(&format!(
            "Reactive `{{% if %}}`s and `when` blocks reading inventories: checked every {POLL_TICKS} ticks."
        ));
        for (u, guard) in &self.polled_switches {
            match guard {
                Some(g) => f.cmd(cmd::when(g, &cmd::call(&u.to_string()))),
                None => f.cmd(cmd::call(&u.to_string())),
            };
        }
        f.cmd(cmd::schedule_replace(&id.to_string(), POLL_TICKS));
        f.cmd(cmd::return_value(1));
        self.load
            .comment("Start the timer for what watches inventories.");
        self.load
            .cmd(cmd::schedule_replace(&id.to_string(), POLL_TICKS));
        self.emit_fn(id, f);
    }

    /// Gives `count` of `stack`: to every online player, or with `one` to the player running
    /// this (one random player when it runs as the server).
    pub fn give_shared(
        &self,
        f: &mut Function,
        stack: &crate::world::ItemStack,
        count: u32,
        one: bool,
    ) {
        if one {
            let is_player = format!("if entity {}", cmd::SELF_PLAYER);
            let no_player = format!("unless entity {}", cmd::SELF_PLAYER);
            f.cmd(cmd::when(&is_player, &cmd::give(cmd::SELF, stack, count)));
            f.cmd(cmd::when(
                &no_player,
                &cmd::give(cmd::RANDOM_PLAYER, stack, count),
            ));
        } else {
            f.cmd(cmd::give(cmd::ALL_PLAYERS, stack, count));
        }
    }
}
