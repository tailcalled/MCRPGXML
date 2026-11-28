//! Item stacks from the expanded tree: what an item element (`<emerald count={3}/>`, an item
//! component like `<oswins_lantern/>`) is as a [`ItemStack`], wherever it ends up: a chest
//! (realize), an entity's hands (realize), a quest reward (`crate::script`).
//!
//! An item component's stack is its root item's, with the component's `count`, and is
//! tagged with the component's name ([`ItemStack::component`]): that tag is the item's
//! identity, which `player.has(oswins_lantern)` checks (docs/SCRIPT.md, "Items"). When an
//! item component wraps another, the outermost name wins. Vanilla items carry no tag.

use crate::expand::value::Value;
use crate::expand::{Instance, Kind};
use crate::reactive::Initial;
use crate::syntax::ast::Registry;
use crate::world::ItemStack;

/// The most of one item a stack may hold here (`count` is clamped to `1..=64`).
pub const MAX_STACK: i32 = 64;

/// The stack an item element makes in the initial world, or `None` if it isn't an item.
pub fn stack(initial: &Initial, inst: &Instance) -> Option<ItemStack> {
    let attr = |i: &Instance, n: &str| i.attr(n).map(|a| initial.value(&a.value));
    let count = |i: &Instance| match attr(i, "count") {
        Some(Value::Int(n)) => Some(n.clamp(1, MAX_STACK) as u8),
        _ => None,
    };
    match &inst.kind {
        Kind::Vanilla {
            registry: Registry::Item,
            id,
        } => {
            let mut stack = ItemStack::new(id, count(inst).unwrap_or(1));
            if let Some(Value::Text(name)) = attr(inst, "name") {
                stack = stack.named(&name);
            }
            for lore in initial.children(inst) {
                if lore.kind == Kind::Native("lore".into()) {
                    let text: Vec<String> = lore
                        .children
                        .iter()
                        .filter_map(|t| match &t.kind {
                            Kind::Text(v) => Some(initial.value(v).to_text()),
                            _ => None,
                        })
                        .collect();
                    stack = stack.with_lore(&text.join(" "));
                }
            }
            Some(stack)
        }
        Kind::Component { name, .. } => {
            let root = initial
                .children(inst)
                .into_iter()
                .find_map(|c| stack(initial, c))?;
            let mut s = root.of_component(name);
            if let Some(n) = count(inst) {
                s.count = n;
            }
            Some(s)
        }
        _ => None,
    }
}
