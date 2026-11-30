//! Players and the items they hold: the `join` event, items used by right-click, and bound
//! items (docs/SCRIPT.md, "Joining", "Using items", "Bound items"). General machinery, nothing
//! quest-specific: std/quests.rml's journal is one usable, bound item that quests give on join.
//!
//! - **`on join(first: bool)`**: as a player who joins the map, `first` on their first join
//!   (the datapack's `player/place`, which places new players) and false each time they come
//!   back (the `leave_game` statistic counts their leaves: `<ns>.left`, reset when seen).
//! - **Using an item**: an item component whose root item has an `on:use={f}` binding is
//!   instantly consumable (the version layer, `chunk::item_components`); consuming it fires a
//!   hidden `consume_item` advancement `<ns>:item/<name>` matching its identity, whose reward
//!   (as the player) revokes it, starts the handlers and schedules `<ns>:sys/items/restore`
//!   for the next tick, which swaps the spent copy `use_remainder` left in the hand for a full
//!   one. Handlers run per instance: each distinct instance (by its params) of a usable item
//!   component carries its own id in its stacks' `custom_data` (`use:"<id>"`,
//!   `crate::items::use_id`) and gets its own advancement, which runs that instance's
//!   handlers. An item whose `use` handlers are all `static` is one per type (no id).
//! - **Bound items** (`bound={true}`): they can't be dropped and are kept on death. A bound
//!   stack lying in the world is claimed for its player (`<ns>.pid` on the item entity, kept
//!   from despawning and from being picked up): a thrown one by `<ns>:sys/bound/drops` (run
//!   after an inventory change, with the poll: [`super::poll`]) for its thrower (`on origin`);
//!   a player's death (`<ns>.bound`, a `deathCount` objective, also set for a thrower) runs
//!   `<ns>:sys/bound/wait` as them each tick until their items are back: the bound items lying
//!   where they died with no thrower are claimed, and every item claimed for them is moved to
//!   them, pickable only by them, so the game puts it back into their inventory (after
//!   respawning, for a death).

use super::events::Receiver;
use super::ir::Ir;
use super::{Compiler, HandlerInfo};
use crate::datapack::{Function, ResourceId};
use crate::expand::{Instance, Kind, Path};
use crate::version::commands as cmd;

/// One usable item (see [`Compiler::usable_items`]).
struct UsableItem<'t> {
    name: String,
    use_id: Option<String>,
    inst: &'t Instance,
    root: &'t Instance,
}

/// How far from where a player died their dropped bound items are looked for (the game
/// scatters a death's drops a little).
pub const DEATH_DROP_RADIUS: u32 = 8;

impl Compiler<'_> {
    /// `on join`: every handler, on a player's first join (`first` true) and each rejoin.
    /// `poll`: the poll function, run after a join too (a party member more).
    pub fn join_event(&mut self, poll: Option<&ResourceId>) {
        let insts: Vec<Path> = self
            .tree
            .nodes
            .values()
            .filter(|n| matches!(n.kind, Kind::Component { .. }))
            .map(|n| n.path.clone())
            .collect();
        let names = self.names.clone();
        let mut handlers = Vec::new();
        // A `static on join` runs once per join for its component type, not per instance.
        let mut seen = std::collections::BTreeSet::new();
        for p in insts {
            for m in self.ons(&p, "join") {
                let key = self.canon(super::UnitKey {
                    inst: p.clone(),
                    member: m.clone(),
                    elems: Vec::new(),
                });
                if seen.insert(key) {
                    handlers.push((p.clone(), m));
                }
            }
        }
        if handlers.is_empty() && poll.is_none() {
            return;
        }
        let left = names.frame_obj("left");
        for (first, path) in [(true, "sys/join/first"), (false, "sys/join/again")] {
            let mut f = Function::new();
            f.comment(if first {
                "As a player joining the map for the first time: every `on join` (first)."
            } else {
                "As a player coming back: every `on join` (not first)."
            });
            if !first {
                f.cmd(format!("scoreboard players reset @s {left}"));
            }
            for (p, m) in &handlers {
                let r = Receiver::On {
                    inst: p.clone(),
                    member: m.clone(),
                    firing: p.clone(),
                };
                let span = self
                    .tree
                    .node(p)
                    .map(|n| n.span)
                    .unwrap_or(self.tree.root.span);
                match self.receiver_call(&r, &[Ir::bool(first)], span) {
                    Ok((key, args)) => {
                        f.comment(&format!("on join of <{p}>"));
                        self.start_unit(&names, &mut f, &key, &args, true);
                    }
                    Err(u) => self.warn(
                        u.span,
                        format!("{} isn't supported as a handler at runtime yet", u.what),
                        Some("this handler never runs in the compiled map".into()),
                    ),
                }
            }
            if let Some(poll) = poll {
                f.comment("What watches inventories: one more party member.");
                f.cmd(cmd::schedule_replace(&poll.to_string(), 1));
            }
            f.cmd(cmd::return_value(1));
            let id = names.id(path);
            self.emit_fn(id.clone(), f);
            self.top_level.push(id.clone());
            if first {
                self.place.comment("`on join` (first).");
                self.place.cmd(cmd::call(&id.to_string()));
            } else {
                self.load
                    .comment("Players coming back (`on join`): how often each has left.");
                self.load
                    .cmd(cmd::objective_add_criteria(&left, cmd::LEAVES));
                self.tick
                    .comment("`on join` for players who left and came back.");
                self.tick.cmd(format!(
                    "execute as @a[scores={{{left}=1..}}] run {}",
                    cmd::call(&id.to_string())
                ));
            }
        }
    }

    /// The usable items: every item component instance with a `use` handler on its root
    /// item, grouped by what its stacks carry (the type, and the instance's [`use_id`] when a
    /// handler runs per instance), each group with its first instance (path order) and that
    /// instance's root. Instances with the same params share a group: their stacks are the
    /// same item.
    ///
    /// [`use_id`]: crate::items::use_id
    fn usable_items(&self) -> Vec<UsableItem<'_>> {
        let mut seen = std::collections::BTreeSet::new();
        let mut out = Vec::new();
        for n in self.tree.nodes.values() {
            let Kind::Component { name, .. } = &n.kind else {
                continue;
            };
            let Some(root) = n
                .children
                .iter()
                .find(|c| c.handlers.iter().any(|h| h.event == "use"))
            else {
                continue;
            };
            if !matches!(
                &root.kind,
                Kind::Vanilla {
                    registry: crate::syntax::ast::Registry::Item,
                    ..
                }
            ) {
                continue;
            }
            let use_id =
                crate::items::uses_per_instance(n).then(|| crate::items::use_id(&self.initial, n));
            if seen.insert((name.clone(), use_id.clone())) {
                out.push(UsableItem {
                    name: name.clone(),
                    use_id,
                    inst: n,
                    root,
                });
            }
        }
        out
    }

    /// Items used by right-click: an advancement and a function per usable item (per type,
    /// or per distinct instance when a handler runs per instance), and the restore.
    pub fn item_uses(&mut self) {
        let items: Vec<(String, Option<String>, Instance, Instance)> = self
            .usable_items()
            .into_iter()
            .map(|u| (u.name, u.use_id, u.inst.clone(), u.root.clone()))
            .collect();
        if items.is_empty() {
            return;
        }
        let names = self.names.clone();
        let restore = names.id("sys/items/restore");
        let restore_one = names.id("sys/items/restore_player");
        let mut back = Function::new();
        back.comment(
            "As a player: a spent copy in a hand (a use's remainder) becomes a full item.",
        );
        // Per type, how many detectors so far: the first is `item/<name>`, then `-2`, `-3`...
        let mut per_type: std::collections::BTreeMap<String, usize> =
            std::collections::BTreeMap::new();
        for (name, use_id, inst, root) in &items {
            let k = per_type.entry(name.clone()).or_insert(0);
            *k += 1;
            let adv = names.id(&if *k == 1 {
                format!("item/{name}")
            } else {
                format!("item/{name}-{k}")
            });
            let mut f = Function::new();
            f.comment(&format!(
                "A player used <{name}> (right-click; {}); runs as that player.",
                self.loc(root.span)
            ));
            if use_id.is_some() {
                f.comment(&format!(
                    "This instance's stacks (and those of every <{name}> with the same params): <{}>.",
                    inst.path
                ));
            }
            f.cmd(cmd::advancement_revoke_self(&adv.to_string()));
            f.cmd(cmd::schedule_replace(&restore.to_string(), 1));
            for b in root.handlers.iter().filter(|h| h.event == "use") {
                let r = Receiver::Bound {
                    owner: b.owner.clone(),
                    func: b.func.clone(),
                    firing: root.path.clone(),
                    span: b.span,
                };
                match self.receiver_call(&r, &[], b.span) {
                    Ok((key, args)) => {
                        f.comment(&format!("on:use={{{}}}  ({})", b.func, self.loc(b.span)));
                        self.start_unit(&names, &mut f, &key, &args, true);
                        if let Some(u) = self.units.get(&key) {
                            self.handlers.push(HandlerInfo {
                                event: "use".into(),
                                element: root.path.clone(),
                                function: u.id.clone(),
                            });
                        }
                    }
                    Err(u) => self.warn(
                        u.span,
                        format!("{} isn't supported as a handler at runtime yet", u.what),
                        Some("this handler never runs in the compiled map".into()),
                    ),
                }
            }
            f.cmd(cmd::return_value(1));
            self.emit_fn(adv.clone(), f);
            self.top_level.push(adv.clone());
            self.advancements.insert(
                adv.clone(),
                cmd::advancement_on_consume(
                    &cmd::item_data_snbt(name, use_id.as_deref(), false),
                    &adv.to_string(),
                ),
            );
            if let Some(stack) = crate::items::stack(&self.initial, inst) {
                let full = cmd::item_argument(&stack);
                let spent = cmd::spent_predicate(name, use_id.as_deref());
                for slot in ["weapon.mainhand", "weapon.offhand"] {
                    back.cmd(cmd::when(
                        &cmd::slot_holds(slot, &spent),
                        &cmd::item_replace(cmd::SELF, slot, &full),
                    ));
                }
            }
        }
        back.cmd(cmd::return_value(1));
        self.emit_fn(restore_one.clone(), back);
        let mut f = Function::new();
        f.comment("A tick after an item was used: its spent copy becomes a full one again.");
        f.cmd(format!(
            "execute as {} run {}",
            cmd::ALL_PLAYERS,
            cmd::call(&restore_one.to_string())
        ));
        f.cmd(cmd::return_value(1));
        self.emit_fn(restore, f);
    }

    /// Whether the map has a bound item anywhere (placed, given, a reward...).
    fn any_bound(&self) -> bool {
        self.tree.nodes.values().any(|n| {
            std::iter::once(*n)
                .chain(n.script_items.iter().map(|(_, i)| i))
                .flat_map(|i| i.walk())
                .any(|i| crate::items::stack(&self.initial, i).is_some_and(|s| s.bound))
        })
    }

    /// Bound items: the claim and return functions, and the per-player wait. Returns the
    /// function that claims thrown bound items (run with the poll), if the map has any.
    pub fn bound_items(&mut self) -> Option<ResourceId> {
        if !self.any_bound() {
            return None;
        }
        let names = self.names.clone();
        let wait_obj = names.frame_obj("bound");
        let pid = names.frame_obj("pid");
        let p = names.sys("bound_pid");
        let n = names.sys("bound_n");
        let kept = names.frame_tag("kept");
        let me = names.frame_tag("bound_me");
        let pred = cmd::bound_predicate();
        let id = |s: &str| names.id(s);
        let (claim, drops, thrown, wait, back, new_pid) = (
            id("sys/bound/claim"),
            id("sys/bound/drops"),
            id("sys/bound/thrown"),
            id("sys/bound/wait"),
            id("sys/bound/back"),
            id("sys/bound/pid"),
        );
        self.load
            .comment("Bound items (docs/SCRIPT.md, \"Bound items\"): deaths, and players' ids.");
        self.load
            .cmd(cmd::objective_add_criteria(&wait_obj, cmd::DEATHS));
        self.load.cmd(cmd::objective_add(&pid));

        let mut f = Function::new();
        f.comment(
            "As a player without an id: the next one (#sys.pids counts them, as for frames).",
        );
        let pids = names.sys("pids");
        f.cmd(cmd::score_add(&pids.name, &pids.obj, 1));
        f.cmd(cmd::score_op("@s", &pid, "=", &pids.name, &pids.obj));
        f.cmd(cmd::return_value(1));
        self.emit_fn(new_pid.clone(), f);

        let mut f = Function::new();
        f.comment("As a bound item entity: kept for the player whose id is #sys.bound_pid.");
        f.cmd(cmd::score_op("@s", &pid, "=", &p.name, &p.obj));
        f.cmd(cmd::tag_add("@s", &kept));
        f.cmd(cmd::keep_item_entity_self());
        f.cmd(cmd::return_value(1));
        self.emit_fn(claim.clone(), f);

        let mut f = Function::new();
        f.comment("As a bound item a player threw away (Q): kept for them, who get it back.");
        f.comment("(A thrower who isn't online can't be found: the item waits for them.)");
        f.cmd(cmd::score_set(&p.name, &p.obj, 0));
        f.cmd(format!(
            "execute {} unless score @s {pid} matches 1.. run {}",
            cmd::ON_ORIGIN,
            cmd::call(&new_pid.to_string())
        ));
        f.cmd(format!(
            "execute {} run {}",
            cmd::ON_ORIGIN,
            cmd::score_op(&p.name, &p.obj, "=", "@s", &pid)
        ));
        f.cmd(format!(
            "execute {} run {}",
            cmd::ON_ORIGIN,
            cmd::score_set("@s", &wait_obj, 1)
        ));
        f.cmd(cmd::when(
            &cmd::matches(&p.name, &p.obj, "0"),
            &cmd::return_value(0),
        ));
        f.cmd(cmd::call(&claim.to_string()));
        f.cmd(cmd::return_value(1));
        self.emit_fn(thrown.clone(), f);

        let mut f = Function::new();
        f.comment("After an inventory change: bound items thrown away go back to their thrower.");
        f.cmd(format!(
            "execute as {} {} unless entity @s[tag={kept}] {} run {}",
            cmd::ITEM_ENTITIES,
            cmd::slot_holds(cmd::ITEM_ENTITY_SLOT, &pred),
            "if data entity @s Thrower",
            cmd::call(&thrown.to_string())
        ));
        f.cmd(cmd::return_value(1));
        self.emit_fn(drops.clone(), f);

        let mut f = Function::new();
        f.comment("As a bound item kept for a player, positioned at them: to them, theirs alone.");
        f.cmd(cmd::score_add(&n.name, &n.obj, 1));
        for l in cmd::hand_item_to(&format!("@a[tag={me},limit=1]")) {
            f.cmd(l);
        }
        f.cmd(cmd::return_value(1));
        self.emit_fn(back.clone(), f);

        let mut f = Function::new();
        f.comment(
            "As (and at) a player who died or threw a bound item away: their bound items back.",
        );
        f.cmd(format!(
            "execute unless score @s {pid} matches 1.. run {}",
            cmd::call(&new_pid.to_string())
        ));
        f.cmd(cmd::score_op(&p.name, &p.obj, "=", "@s", &pid));
        f.cmd(cmd::tag_add("@s", &me));
        f.comment(&format!(
            "Where they died: their bound items, dropped with no thrower (within {DEATH_DROP_RADIUS} blocks)."
        ));
        f.cmd(format!(
            "execute as @e[type=minecraft:item,distance=..{DEATH_DROP_RADIUS},tag=!{kept}] {} unless data entity @s Thrower run {}",
            cmd::slot_holds(cmd::ITEM_ENTITY_SLOT, &pred),
            cmd::call(&claim.to_string())
        ));
        f.comment("Every item kept for them comes to them (dead, it waits at their side).");
        f.cmd(cmd::score_set(&n.name, &n.obj, 0));
        f.cmd(format!(
            "execute as @e[type=minecraft:item,tag={kept}] if score @s {pid} = {} {} run {}",
            p.name,
            p.obj,
            cmd::call(&back.to_string())
        ));
        f.cmd(cmd::tag_remove("@s", &me));
        f.cmd(cmd::when(
            &cmd::matches(&n.name, &n.obj, "0"),
            &format!("scoreboard players reset @s {wait_obj}"),
        ));
        f.cmd(cmd::return_value(1));
        self.emit_fn(wait.clone(), f);

        self.tick.comment(
            "Bound items: players who died or threw one away get theirs back (only while any do).",
        );
        self.tick.cmd(format!(
            "execute as @a[scores={{{wait_obj}=1..}}] at @s run {}",
            cmd::call(&wait.to_string())
        ));
        Some(drops)
    }
}
