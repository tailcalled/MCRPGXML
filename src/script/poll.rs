//! Watching inventories, and what an IR expression reads.
//!
//! Inventories change without an assignment the compiler could see, so a reactive `{% if %}`
//! or a `when` block whose value reads them (`party.has(x)`, `party.count(x) >= 5`) is
//! checked by `<ns>:sys/poll` after a player's inventory changes (a hidden `inventory_changed`
//! advancement) instead; a `when` check only while the leading conjuncts of its value that
//! read scores hold ([`super::when::poll_guard`]: a quest step's `active && party.has(x)`
//! costs one condition while the step isn't active).

use std::collections::BTreeSet;

use super::Compiler;
use super::ir::Ir;
use super::names::Holder;
use crate::datapack::{Function, ResourceId};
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

impl Compiler<'_> {
    /// What reads inventories, checked after a change (docs/SCRIPT.md, "Watching
    /// inventories"): `<ns>:sys/poll` runs each polled update or `when` check (under its
    /// guard), and `extra` (thrown bound items going back). A hidden `inventory_changed`
    /// advancement schedules it for the next tick as the server (`replace`: many changes in a
    /// tick run it once), so nothing runs while nobody's inventory changes. It also runs once
    /// after loading and after a player joins (`super::held`). Returns its id, if the map has
    /// anything to check.
    pub fn poll_timer(&mut self, extra: Option<&ResourceId>) -> Option<ResourceId> {
        if self.polled_switches.is_empty() && extra.is_none() {
            return None;
        }
        let names = self.names.clone();
        let id = names.id("sys/poll");
        let mut f = Function::new();
        f.comment(
            "After an inventory changed: reactive `{% if %}`s and `when` blocks reading inventories.",
        );
        for (u, guard) in &self.polled_switches {
            match guard {
                Some(g) => f.cmd(cmd::when(g, &cmd::call(&u.to_string()))),
                None => f.cmd(cmd::call(&u.to_string())),
            };
        }
        if let Some(x) = extra {
            f.cmd(cmd::call(&x.to_string()));
        }
        f.cmd(cmd::return_value(1));
        self.emit_fn(id.clone(), f);

        let adv = names.id("sys/inventory");
        let mut g = Function::new();
        g.comment("As a player whose inventory changed: check what watches inventories next tick.");
        g.cmd(cmd::advancement_revoke_self(&adv.to_string()));
        if let Some(t) = &self.bound_tag {
            g.comment("Their bound items may have gone into a container (`sys/bound/boxes`).");
            g.cmd(cmd::tag_add("@s", t));
        }
        g.cmd(cmd::schedule_replace(&id.to_string(), 1));
        g.cmd(cmd::return_value(1));
        self.emit_fn(adv.clone(), g);
        self.advancements.insert(
            adv.clone(),
            cmd::advancement_on_inventory_changed(&adv.to_string()),
        );
        self.load
            .comment("What watches inventories: checked once now, then after each change.");
        self.load.cmd(cmd::schedule_replace(&id.to_string(), 1));
        Some(id)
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
