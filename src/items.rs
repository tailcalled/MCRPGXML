//! Item stacks from the expanded tree: what an item element (`<emerald count={3}/>`, an item
//! component like `<oswins_lantern/>`) is as a [`ItemStack`], wherever it ends up: a chest
//! (realize), an entity's hands (realize), a script's `give` or a pickup (`crate::script`).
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
use crate::syntax::rich::{self, Rich, Style};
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
    // An element's text children, styled or not (a runtime value shows as its source).
    let text = |i: &Instance| -> Vec<Rich> {
        let mut out = Vec::new();
        for t in &i.children {
            if let Kind::Text(v) = &t.kind {
                let v = initial.value(v);
                rich::push(
                    &mut out,
                    v.rich().unwrap_or_else(|| vec![Rich::Text(v.to_text())]),
                );
            }
        }
        out
    };
    match &inst.kind {
        Kind::Vanilla {
            registry: Registry::Item,
            id,
        } => {
            let mut stack = ItemStack::new(id, count(inst).unwrap_or(1));
            if let Some(name) = attr(inst, "name").and_then(|v| v.rich()) {
                stack = stack.named_rich(name);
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
            stack.bound = matches!(attr(inst, "bound"), Some(Value::Bool(true)));
            // A `use` handler on an item component's root (docs/SCRIPT.md, "Using items");
            // only an item component has the identity its use is recognised by.
            stack.usable = inst.handlers.iter().any(|h| h.event == "use");
            let mut pages = Vec::new();
            for c in initial.children(inst) {
                if c.kind == Kind::Native("lore".into()) {
                    stack = stack.with_lore_rich(text(c));
                } else if c.kind == Kind::Native("page".into()) {
                    pages.extend(split_rich(&text(c), PAGE_CHARS));
                }
            }
            if stack.id == "minecraft:written_book" {
                // A book's title and author are plain strings in the game.
                let title = match attr(inst, "title") {
                    Some(v @ (Value::Text(_) | Value::Rich(_))) => v.to_text(),
                    _ => stack.name_plain().unwrap_or_default(),
                };
                let author = match attr(inst, "author") {
                    Some(v @ (Value::Text(_) | Value::Rich(_))) => v.to_text(),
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
            s.usable = s.usable || is_usable(inst);
            // Its use runs this instance's handler: its stacks say which instance (one id per
            // distinct set of params; docs/SCRIPT.md, "Using items").
            if s.use_id.is_none() && uses_per_instance(inst) {
                s.use_id = Some(use_id(initial, inst));
            }
            if let Some(n) = count(inst) {
                s.count = n;
            }
            Some(s)
        }
        _ => None,
    }
}

/// Whether an item component instance has a `use` handler on its root item.
pub fn is_usable(inst: &Instance) -> bool {
    inst.children
        .iter()
        .any(|c| c.handlers.iter().any(|h| h.event == "use"))
}

/// Whether a use of an item component instance runs a handler of that instance (one that
/// isn't `static`), so its stacks must say which instance they are.
pub fn uses_per_instance(inst: &Instance) -> bool {
    inst.children
        .iter()
        .any(|c| c.handlers.iter().any(|h| h.event == "use" && !h.is_static))
}

/// The id of a usable item component instance in its stacks' `custom_data`: its params and
/// the inherited properties its component reads, as the initial world has them (not
/// `count`), hashed, so instances that agree on all of them share one id (and one detector)
/// and stack together. 16 hex digits.
pub fn use_id(initial: &Initial, inst: &Instance) -> String {
    let mut key = String::new();
    for a in &inst.attrs {
        if a.role == crate::expand::Role::Param && a.name != "count" {
            key.push_str(&format!("{}={:?};", a.name, initial.value(&a.value)));
        }
    }
    for (name, v) in &inst.read_props {
        key.push_str(&format!("prop {name}={:?};", initial.value(v)));
    }
    format!("{:016x}", crate::rng::Rng::new(0).fork(&key).key())
}

/// Splits a page's (styled) text into pages of at most `max` characters, at spaces. Plain
/// text goes through [`split_page`]; styled text that fits stays as it is, and longer styled
/// text is split word by word, each word keeping its style.
pub fn split_rich(text: &[Rich], max: usize) -> Vec<Vec<Rich>> {
    let plain = rich::plain(text);
    let styled = text.iter().any(|r| matches!(r, Rich::Span(..)));
    if !styled {
        return split_page(&plain, max)
            .into_iter()
            .map(|p| vec![Rich::Text(p)])
            .collect();
    }
    if plain.chars().count() <= max {
        return vec![text.to_vec()];
    }
    let words: Vec<(String, Style)> = rich::runs(text, &Style::default())
        .into_iter()
        .flat_map(|(t, st)| {
            t.split(' ')
                .filter(|w| !w.is_empty())
                .map(|w| (w.to_string(), st.clone()))
                .collect::<Vec<_>>()
        })
        .collect();
    let mut pages: Vec<Vec<Rich>> = Vec::new();
    let mut cur: Vec<Rich> = Vec::new();
    let mut len = 0;
    for (w, st) in words {
        let n = w.chars().count();
        if len > 0 && len + 1 + n > max {
            pages.push(std::mem::take(&mut cur));
            len = 0;
        }
        let piece = if len > 0 { format!(" {w}") } else { w };
        len += piece.chars().count();
        let r = if st == Style::default() {
            Rich::Text(piece)
        } else {
            Rich::Span(st, vec![Rich::Text(piece)])
        };
        rich::push(&mut cur, [r]);
    }
    if !cur.is_empty() || pages.is_empty() {
        pages.push(cur);
    }
    pages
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

    #[test]
    fn styled_pages_split_at_words_keeping_their_style() {
        use crate::syntax::rich::{Rich, Style};
        let gold = Style::of_tag("gold");
        let r = vec![
            Rich::Text("one ".into()),
            Rich::Span(gold.clone(), vec![Rich::Text("two three".into())]),
        ];
        assert_eq!(super::split_rich(&r, 20), vec![r.clone()]);
        assert_eq!(
            super::split_rich(&r, 7),
            vec![
                vec![
                    Rich::Text("one".into()),
                    Rich::Span(gold.clone(), vec![Rich::Text(" two".into())])
                ],
                vec![Rich::Span(gold, vec![Rich::Text("three".into())])],
            ]
        );
    }
}
