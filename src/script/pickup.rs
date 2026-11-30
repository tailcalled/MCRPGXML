//! Pickups: an item lying in the world that a player takes (`<pickup><glowcap/></pickup>`).
//!
//! Realize draws a pickup as an `item_display` showing its item on the ground
//! (`realize::make_entity`); this module puts a click box over it, as for `use` handlers
//! ([`super::events`]). Right-clicking it runs `<pickup>.click` as the player: once only
//! (`#<pickup>.taken` in `<ns>.state`), it removes the display and the box (both carry the
//! click tag), gives its items by the pickup's `share` (`"each"`, the default: every online
//! player gets a copy; `"one"`: the player who picked it up), tells the player on the action bar, and
//! fires the `pickup` event: `on:pickup` bindings on the pickup and the elements around it in
//! its component's markup, that component's `on pickup` members, and on outward with `bubble
//! pickup;`, like an `emit` (LANGUAGE.md §9). `use` handlers bound to the pickup run too.
//!
//! Why a click and not a dropped item entity: picking up a dropped item is the game's own
//! code, which fires nothing a datapack can hook per item and gives the stack to one player,
//! so `share` and the event couldn't work; it can also be knocked about, burnt or despawn.
//! A display with a click box stays where layout put it.

use super::events::Receiver;
use super::names;
use super::{Compiler, HandlerInfo, Interaction};
use crate::datapack::Function;
use crate::expand::value::Value;
use crate::expand::{Instance, Kind};
use crate::version::commands::{self as cmd, TextPart, TitleKind};
use crate::world::Hitbox;

/// The size of a pickup's click box: about an item's, centred on its block.
const PICKUP_BOX: Hitbox = Hitbox {
    width: 0.8,
    height: 0.8,
};

/// Whether `n` is a `<pickup>`.
pub fn is_pickup(n: &Instance) -> bool {
    n.kind == Kind::Native("pickup".into())
}

impl<'a> Compiler<'a> {
    /// For an entity a reactive `{% if %}` summons: ` unless score #<p>.taken ... matches 1`
    /// when `p` is a pickup (one taken stays gone), else nothing.
    pub(super) fn not_taken(&self, p: &crate::expand::Path) -> String {
        match self.tree.node(p) {
            Some(n) if is_pickup(n) => {
                let h = self.names.progress(p, "taken");
                format!(" {}", cmd::not_matches(&h.name, &h.obj, "1"))
            }
            _ => String::new(),
        }
    }

    /// Every pickup's click box, advancement and click function.
    pub fn pickups(&mut self) {
        let nodes: Vec<&'a Instance> = self
            .tree
            .nodes
            .values()
            .copied()
            .filter(|n| is_pickup(n))
            .collect();
        for n in nodes {
            self.pickup(n);
        }
    }

    fn pickup(&mut self, n: &'a Instance) {
        let Some((min, _)) = self.tree.own_box(&n.path) else {
            return;
        };
        let within = self.switches.within(&n.path);
        let live = within.iter().all(|&(s, _)| self.switch_live(s));
        let initial = self.switches.shown_initially(&n.path);
        if !initial && !live {
            self.warn(
                n.span,
                "this `<pickup>` can never be picked up: it is in a reactive `{% if %}` that doesn't change at runtime yet".into(),
                None,
            );
            return;
        }
        let names = self.names.clone();
        let elem = names::fn_path(&n.path);
        let tag = names.click_tag(&elem);
        let click = names.id(&format!("{elem}.click"));
        let adv = names.id(&elem);
        let taken = names.progress(&n.path, "taken");
        // Its items are decided at the click: the look the state gives then.
        let looks = self
            .pickup_looks(n)
            .unwrap_or_else(super::sinks::Looks::one);

        let mut f = Function::new();
        f.comment(&format!(
            "A player picked up <pickup> ({}); runs as that player.",
            self.loc(n.span)
        ));
        f.cmd(cmd::advancement_revoke_self(&adv.to_string()));
        f.cmd(cmd::when(
            &cmd::matches(&taken.name, &taken.obj, "1"),
            &cmd::return_value(0),
        ));
        f.cmd(cmd::score_set(&taken.name, &taken.obj, 1));
        f.comment("The item display and the click box go.");
        f.cmd(format!("kill @e[tag={tag}]"));
        let one = matches!(
            n.attr("share").map(|a| &a.value),
            Some(Value::Enum { variant, .. }) if variant == "one"
        );
        let at = names.progress(&n.path, "plook");
        if looks.varies() {
            f.comment("Which items: decided now.");
            self.emit_look(&mut f, &looks, &at);
        }
        for look in 0..looks.count {
            let init = self.initial_of(&looks, look);
            let items = crate::realize::pickup_items(&init, n);
            // One look: here; several: each in a function of its own, run for its look.
            let mut g = Function::new();
            let mut shown = Vec::new();
            for (item, stack) in &items {
                g.comment(&format!(
                    "{} x {} ({})",
                    stack.count,
                    item.tag,
                    if one {
                        "share=\"one\""
                    } else {
                        "share=\"each\""
                    }
                ));
                self.give_shared(&mut g, stack, u32::from(stack.count), one);
                shown.push(match stack.name_plain() {
                    Some(name) => name,
                    None => item.tag.replace('_', " "),
                });
            }
            if !shown.is_empty() {
                g.cmd(cmd::title(
                    cmd::SELF_PLAYER,
                    TitleKind::Actionbar,
                    &cmd::text_component(&[
                        TextPart::colored("Picked up: ", "gray"),
                        TextPart::plain(&shown.join(", ")),
                    ]),
                ));
            }
            if !looks.varies() {
                f.extend(&g);
                continue;
            }
            let id = names.id(&format!("{elem}.items{look}"));
            g.cmd(cmd::return_value(1));
            self.emit_fn(id.clone(), g);
            f.cmd(cmd::when(
                &cmd::matches(&at.name, &at.obj, &look.to_string()),
                &cmd::call(&id.to_string()),
            ));
        }
        // `use` handlers bound to the pickup, then the `pickup` event.
        let mut receivers: Vec<Receiver> = n
            .handlers
            .iter()
            .filter(|b| b.event == "use")
            .map(|b| Receiver::Bound {
                owner: b.owner.clone(),
                func: b.func.clone(),
                firing: n.path.clone(),
                span: b.span,
            })
            .collect();
        receivers.extend(self.receivers(&n.path, "pickup"));
        for r in &receivers {
            match self.receiver_call(r, &[], n.span) {
                Ok((key, args)) => {
                    if let Some(u) = self.units.get(&key) {
                        f.comment(&format!("handler: {}", u.what));
                    }
                    self.start_unit(&names, &mut f, &key, &args, true);
                    if let Some(u) = self.units.get(&key) {
                        self.handlers.push(HandlerInfo {
                            event: "pickup".into(),
                            element: n.path.clone(),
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
        self.emit_fn(click.clone(), f);
        self.top_level.push(click.clone());
        self.advancements
            .insert(adv, cmd::advancement_on_interact(&tag, &click.to_string()));
        // The display carries the click tag too, so taking the pickup removes both.
        self.entity_tags
            .entry(n.path.clone())
            .or_default()
            .push(tag.clone());
        self.self_clicks.insert(n.path.clone(), tag.clone());
        let i = Interaction {
            path: n.path.clone(),
            tag,
            pos: [
                f64::from(min.x) + 0.5,
                f64::from(min.y),
                f64::from(min.z) + 0.5,
            ],
            hitbox: PICKUP_BOX,
            tags: if live {
                self.switch_tags(&within)
            } else {
                Vec::new()
            },
            initial,
        };
        if live && !within.is_empty() {
            self.reactive_clicks.push((within, i.clone()));
        }
        self.interactions.push(i);
    }
}
