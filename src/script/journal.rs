//! The quest journal (docs/SCRIPT.md, "Quests"): an item every player carries that shows
//! them the quest log (`<ns>:quests/show`, the same as `/trigger quests`) when they
//! right-click it. Emitted only for maps with quests.
//!
//! - **The item** (spelled in the version layer, `commands::journal_item`): a book with an
//!   instant `consumable`, so a right-click consumes it at once; that fires the hidden
//!   `consume_item` advancement `<ns>:quests/journal`, whose reward (`quests/journal/used`,
//!   as the player) revokes it and shows the log. `use_remainder` leaves a *spent* copy in the
//!   hand, which can't be used; the tick function swaps it back for a full journal
//!   (`quests/journal/restore`) on the next tick. A `use_cooldown` of a second keeps a held
//!   right-click from flooding chat. No registry content: everything is item components.
//! - **Keeping one** (`quests/journal/keep`, every [`KEEP_TICKS`] ticks, and when a player is
//!   first placed): dropped journals vanish (`kill`), and each player who carries none gets
//!   one, in the last hotbar slot if it is free (else wherever `give` puts it). That covers
//!   the first join, a death (the dropped copy vanishes; the new one arrives after respawn),
//!   a drop, and a journal left in a chest. A player with more than one keeps one.

use super::Compiler;
use crate::datapack::{Function, ResourceId};
use crate::version::commands as cmd;

/// How often players' journals are checked, in ticks.
pub const KEEP_TICKS: u32 = 20;

impl Compiler<'_> {
    /// The journal's functions and advancement; `show` is the quest log for one player.
    pub(super) fn journal(&mut self, show: &ResourceId) {
        let names = self.names.clone();
        let item = cmd::journal_item(&names.id("quest_journal").to_string());
        let any = cmd::journal_predicate(false);
        let spent = cmd::journal_predicate(true);
        let adv = names.id("quests/journal");
        let used = names.id("quests/journal/used");
        let restore = names.id("quests/journal/restore");
        let keep = names.id("quests/journal/keep");
        let check = names.id("quests/journal/check");

        // Using it.
        self.advancements.insert(
            adv.clone(),
            cmd::advancement_on_consume(&cmd::journal_data_snbt(), &used.to_string()),
        );
        let mut f = Function::new();
        f.comment("As a player who right-clicked their quest journal: their quests in chat.");
        f.cmd(cmd::advancement_revoke_self(&adv.to_string()));
        f.cmd(cmd::call(&show.to_string()));
        f.cmd(cmd::return_value(1));
        self.emit_fn(used, f);

        // The spent copy back.
        self.tick
            .comment("The quest journal: a used one (spent, in a hand) becomes a full one again.");
        self.tick.cmd(format!(
            "execute as {} {} run {}",
            cmd::ALL_PLAYERS,
            cmd::slot_holds("weapon.*", &spent),
            cmd::call(&restore.to_string())
        ));
        let mut f = Function::new();
        f.comment("As a player holding a spent quest journal: a full one in its place.");
        for slot in ["weapon.mainhand", "weapon.offhand"] {
            f.cmd(cmd::when(
                &cmd::slot_holds(slot, &spent),
                &cmd::item_replace(cmd::SELF, slot, &item),
            ));
        }
        f.cmd(cmd::return_value(1));
        self.emit_fn(restore, f);

        // Keeping one.
        let n = names.sys("journals");
        let mut f = Function::new();
        f.comment("As a player: exactly one quest journal (docs/SCRIPT.md, \"Quests\").");
        f.comment("A spent copy outside the hands (moved before the swap) is replaced too.");
        f.cmd(cmd::clear_items(cmd::SELF, &spent, 64));
        f.cmd(cmd::store_result(
            &n.name,
            &n.obj,
            &cmd::count_items(cmd::SELF, &any),
        ));
        f.cmd(cmd::when(
            &cmd::matches(&n.name, &n.obj, "1"),
            &cmd::return_value(1),
        ));
        f.comment("More than one: keep one (a fresh one).");
        f.cmd(cmd::when(
            &cmd::matches(&n.name, &n.obj, "2.."),
            &cmd::clear_items(cmd::SELF, &any, 64),
        ));
        f.cmd(cmd::when(
            &cmd::slot_empty(cmd::JOURNAL_SLOT),
            &cmd::return_run(&cmd::item_replace(cmd::SELF, cmd::JOURNAL_SLOT, &item)),
        ));
        f.cmd(cmd::give_argument(cmd::SELF, &item, 1));
        f.cmd(cmd::return_value(1));
        self.emit_fn(check.clone(), f);

        let mut f = Function::new();
        f.comment(&format!(
            "Every {KEEP_TICKS} ticks: dropped quest journals vanish; every player has one."
        ));
        f.cmd(format!(
            "execute as {} {} run {}",
            cmd::ITEM_ENTITIES,
            cmd::slot_holds(cmd::ITEM_ENTITY_SLOT, &any),
            cmd::kill_self()
        ));
        f.cmd(format!(
            "execute as {} run {}",
            cmd::ALL_PLAYERS,
            cmd::call(&check.to_string())
        ));
        f.cmd(cmd::schedule_replace(&keep.to_string(), KEEP_TICKS));
        f.cmd(cmd::return_value(1));
        self.emit_fn(keep.clone(), f);
        self.load
            .comment("The quest journal: every player keeps one (checked once a second).");
        self.load
            .cmd(cmd::schedule_replace(&keep.to_string(), KEEP_TICKS));
        self.place.comment("Their quest journal.");
        self.place.cmd(cmd::call(&check.to_string()));
    }
}
