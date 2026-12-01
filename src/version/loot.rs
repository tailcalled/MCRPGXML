//! Loot tables (`data/<ns>/loot_table/<path>.json`): one stack each, which `loot insert` puts
//! into a reactive container when the element it comes from appears (docs/SCRIPT.md,
//! "Containers").
//!
//! A table is `{"pools":[{"rolls":1,"entries":[{"type":"minecraft:item","name":<id>,
//! "modifier":[{"type":"minecraft:set_count",...},{"type":"minecraft:set_components",...}]}]}]}`
//! [JAR: 26.3's own tables, e.g. `loot_table/equipment/trial_chamber.json`; an entry's item
//! functions are its `modifier` list, each named by `type` (the older `functions`/`function`
//! keys are ignored without an error: SERVER, the stack came out plain); `set_count`'s `count`
//! a number (a constant); `set_components`' `components` a `DataComponentPatch`, `!` removing
//! one]. The
//! components are the stack's NBT components ([`super::chunk::item_components`]) written as
//! JSON; `custom_data` goes as its SNBT string (the codec takes either, and the string keeps
//! the tag types, `1b` stays a byte) [JAR `CustomData.CODEC`].

use crate::nbt::{Compound, Tag};
use crate::world::ItemStack;

/// The loot table giving exactly `item`.
pub fn single_item_table(item: &ItemStack) -> String {
    let components = json_compound(&super::chunk::item_components(item));
    let mut functions = vec![format!(
        "{{\"type\":\"minecraft:set_count\",\"count\":{}}}",
        item.count.max(1)
    )];
    if components != "{}" {
        functions.push(format!(
            "{{\"type\":\"minecraft:set_components\",\"components\":{components}}}"
        ));
    }
    format!(
        "{{\"pools\":[{{\"rolls\":1,\"entries\":[{{\"type\":\"minecraft:item\",\"name\":{},\"modifier\":[{}]}}]}}]}}\n",
        super::json_string(&item.id),
        functions.join(",")
    )
}

fn json_compound(c: &Compound) -> String {
    let parts: Vec<String> = c
        .iter()
        .map(|(k, v)| {
            let v = if k == "minecraft:custom_data" {
                super::json_string(&v.to_snbt())
            } else {
                json(v)
            };
            format!("{}:{v}", super::json_string(k))
        })
        .collect();
    format!("{{{}}}", parts.join(","))
}

/// An NBT value as JSON (numbers as numbers: a byte flag reads as a `bool` too [JAR DFU
/// `JsonOps.getBooleanValue`]).
fn json(t: &Tag) -> String {
    let list = |xs: Vec<String>| format!("[{}]", xs.join(","));
    match t {
        Tag::Byte(v) => v.to_string(),
        Tag::Short(v) => v.to_string(),
        Tag::Int(v) => v.to_string(),
        Tag::Long(v) => v.to_string(),
        Tag::Float(v) => float(f64::from(*v)),
        Tag::Double(v) => float(*v),
        Tag::String(s) => super::json_string(s),
        Tag::ByteArray(xs) => list(xs.iter().map(i8::to_string).collect()),
        Tag::IntArray(xs) => list(xs.iter().map(i32::to_string).collect()),
        Tag::LongArray(xs) => list(xs.iter().map(i64::to_string).collect()),
        Tag::List(xs) => list(xs.iter().map(json).collect()),
        Tag::Compound(c) => json_compound(c),
    }
}

fn float(v: f64) -> String {
    if v.is_finite() {
        let s = format!("{v}");
        if s.contains('.') || s.contains('e') {
            s
        } else {
            format!("{s}.0")
        }
    } else {
        "0.0".into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tagged_stack_is_one_entry_with_its_components() {
        let mut gem = ItemStack::new("emerald", 2)
            .named("Gem")
            .of_component("gem");
        gem.source = Some("m/map/chest/if/case1/gem".into());
        gem.glint = true;
        assert_eq!(
            single_item_table(&gem),
            "{\"pools\":[{\"rolls\":1,\"entries\":[{\"type\":\"minecraft:item\",\"name\":\"minecraft:emerald\",\"modifier\":[{\"type\":\"minecraft:set_count\",\"count\":2},{\"type\":\"minecraft:set_components\",\"components\":{\"minecraft:item_name\":\"Gem\",\"minecraft:custom_data\":\"{rml:{item:\\\"gem\\\",src:\\\"m/map/chest/if/case1/gem\\\"}}\",\"minecraft:enchantment_glint_override\":1}}]}]}]}\n"
        );
        assert_eq!(
            single_item_table(&ItemStack::new("bread", 1)),
            "{\"pools\":[{\"rolls\":1,\"entries\":[{\"type\":\"minecraft:item\",\"name\":\"minecraft:bread\",\"modifier\":[{\"type\":\"minecraft:set_count\",\"count\":1}]}]}]}\n"
        );
    }
}
