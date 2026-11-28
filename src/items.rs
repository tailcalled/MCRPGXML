//! Item stacks from the expanded tree: what an item element (`<emerald count={3}/>`, an item
//! component like `<oswins_lantern/>`) is as a [`ItemStack`], wherever it ends up: a chest
//! (realize), an entity's hands (realize), a quest reward or a pickup (`crate::script`).
//!
//! An item component's stack is its root item's, with the component's `count`, and is
//! tagged with the component's name ([`ItemStack::component`]): that tag is the item's
//! identity, which `player.has(oswins_lantern)` checks (docs/SCRIPT.md, "Items"). When an
//! item component wraps another, the outermost name wins. Vanilla items carry no tag.
//!
//! **An item keeps its base item's behaviour** (a custom sword cuts, custom food is eaten)
//! unless it switches it off: `consumable={false}` (can't be eaten or drunk: "Lamp Oil" on a
//! honey bottle), `equippable={false}` (can't be worn). The version layer removes the base's
//! components for it ([`ItemStack::no_consume`], [`ItemStack::no_equip`]).
//!
//! Other attributes: `name`, `<lore>` lines, `rarity`, `glint`, `stack` (the most that stack
//! together), and for a written book `title`, `author` and its `<page>`s (a long page is split
//! into several at word boundaries, so its text fits).

use crate::expand::value::Value;
use crate::expand::{Instance, Kind};
use crate::reactive::Initial;
use crate::syntax::ast::Registry;
use crate::world::{Book, ItemStack};

/// The most of one item a stack may hold here (`count` is clamped to `1..=64`).
pub const MAX_STACK: i32 = 64;

/// The most characters a book page holds before it is split: a page shows 14 lines of about
/// 19 characters, and wrapping at words wastes some.
pub const PAGE_CHARS: usize = 200;

/// The stack an item element makes in the initial world, or `None` if it isn't an item.
pub fn stack(initial: &Initial, inst: &Instance) -> Option<ItemStack> {
    let attr = |i: &Instance, n: &str| i.attr(n).map(|a| initial.value(&a.value));
    let count = |i: &Instance| match attr(i, "count") {
        Some(Value::Int(n)) => Some(n.clamp(1, MAX_STACK) as u8),
        _ => None,
    };
    let text = |i: &Instance| -> String {
        i.children
            .iter()
            .filter_map(|t| match &t.kind {
                Kind::Text(v) => Some(initial.value(v).to_text()),
                _ => None,
            })
            .collect::<Vec<_>>()
            .join("")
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
            if let Some(Value::Enum { variant, .. }) = attr(inst, "rarity")
                && variant != "common"
            {
                stack.rarity = Some(variant);
            }
            stack.glint = matches!(attr(inst, "glint"), Some(Value::Bool(true)));
            if let Some(Value::Int(n)) = attr(inst, "stack") {
                stack.max_stack = Some(n.clamp(1, 99) as u8);
            }
            stack.no_consume = matches!(attr(inst, "consumable"), Some(Value::Bool(false)));
            stack.no_equip = matches!(attr(inst, "equippable"), Some(Value::Bool(false)));
            let mut pages = Vec::new();
            for c in initial.children(inst) {
                if c.kind == Kind::Native("lore".into()) {
                    let lines: Vec<String> = c
                        .children
                        .iter()
                        .filter_map(|t| match &t.kind {
                            Kind::Text(v) => Some(initial.value(v).to_text()),
                            _ => None,
                        })
                        .collect();
                    stack = stack.with_lore(&lines.join(" "));
                } else if c.kind == Kind::Native("page".into()) {
                    pages.extend(split_page(&text(c), PAGE_CHARS));
                }
            }
            if stack.id == "minecraft:written_book" {
                let title = match attr(inst, "title") {
                    Some(Value::Text(t)) => t,
                    _ => stack.custom_name.clone().unwrap_or_default(),
                };
                let author = match attr(inst, "author") {
                    Some(Value::Text(t)) => t,
                    _ => String::new(),
                };
                stack.book = Some(Book {
                    title,
                    author,
                    pages,
                });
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

/// Splits a page's text into pages of at most `max` characters, at spaces (a word longer
/// than a page is cut). Empty text is one empty page.
pub fn split_page(text: &str, max: usize) -> Vec<String> {
    let mut pages = Vec::new();
    let mut cur = String::new();
    for word in text.split(' ').filter(|w| !w.is_empty()) {
        let mut word = word.to_string();
        loop {
            let need = if cur.is_empty() { 0 } else { 1 } + word.chars().count();
            if cur.chars().count() + need <= max {
                if !cur.is_empty() {
                    cur.push(' ');
                }
                cur.push_str(&word);
                break;
            }
            if !cur.is_empty() {
                pages.push(std::mem::take(&mut cur));
                continue;
            }
            // A word longer than a page.
            let head: String = word.chars().take(max).collect();
            word = word.chars().skip(max).collect();
            pages.push(head);
            if word.is_empty() {
                break;
            }
        }
    }
    if !cur.is_empty() || pages.is_empty() {
        pages.push(cur);
    }
    pages
}

#[cfg(test)]
mod tests {
    use super::split_page;

    #[test]
    fn long_pages_split_at_words() {
        assert_eq!(split_page("", 10), vec![String::new()]);
        assert_eq!(split_page("one two", 10), vec!["one two"]);
        assert_eq!(
            split_page("one two three four", 9),
            vec!["one two", "three", "four"]
        );
        assert_eq!(split_page("abcdefghij k", 4), vec!["abcd", "efgh", "ij k"]);
        // Runs of spaces collapse.
        assert_eq!(split_page("a  b", 10), vec!["a b"]);
    }
}
