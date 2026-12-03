//! Which instance of an item component a stack came from (docs/SCRIPT.md, "Which instance a
//! stack came from"), run in the interpreter ([`super::sim`]): instances with `state` apart,
//! equal ones without it together, and no id where nothing needs one.

use super::sim::Sim;
use crate::check::check_str;
use crate::compile::{Compiled, compile};
use crate::world::{BlockEntity, ItemStack};

/// Item components: one with state, one without, one whose item event is `static`, one
/// without an item event.
const ITEMS: &str = r#"
component lantern(n: int = 1) -> Item {
    <emerald name="Lantern" on:use={burn}/>
    pub state charge: int = 3;
    let low: bool = charge < 3;
    fn burn() { spend(); if low { dimmed += 1; } }
    fn spend() { charge -= n; }
    static state dimmed: int = 0;
}
component charm(n: int) -> Item {
    <emerald name="Charm" on:use={rub}/>
    static state total: int = 0;
    fn rub() { total += n; }
}
component badge() -> Item {
    <emerald name="Badge" on:use={tap}/>
    static state taps: int = 0;
    state unused: int = 0;
    static fn tap() { taps += 1; }
}
component coin() -> Item {
    <emerald name="Coin"/>
    pub state spent: int = 0;
    pub fn spend() { spent += 1; }
}
"#;

fn build(decls: &str, members: &str, markup: &str) -> Compiled {
    let src = format!(
        "{ITEMS}{decls}
component m() {{
    <map title=\"T\"><area length={{30}}>
        <lever on:use={{go}}/>
        {markup}
    </area></map>
    {members}
}}
"
    );
    let checked = check_str(&src);
    assert_eq!(
        checked.errors(),
        0,
        "{}",
        checked.program.render_diagnostics()
    );
    match compile(&checked, 0) {
        Ok(c) => c,
        Err(d) => panic!(
            "build failed:\n{}",
            d.iter()
                .map(|d| d.render(&checked.program.sources))
                .collect::<String>()
        ),
    }
}

/// The stacks of the map's containers, in order.
fn boxed(c: &Compiled) -> Vec<ItemStack> {
    c.world
        .chunks()
        .flat_map(|(_, ch)| ch.block_entities().values())
        .filter_map(|b| match b {
            BlockEntity::Container { items, .. } => Some(items.iter().map(|(_, s)| s.clone())),
            _ => None,
        })
        .flatten()
        .collect()
}

fn ids(c: &Compiled) -> Vec<Option<String>> {
    boxed(c).into_iter().map(|s| s.instance).collect()
}

/// The ids of the stacks the `give` commands give, in the order of the functions.
fn given(c: &Compiled) -> Vec<String> {
    c.pack
        .functions()
        .flat_map(|(_, f)| f.lines().to_vec())
        .filter(|l| l.starts_with("give "))
        .map(|l| {
            let at = l.find("inst:\"").expect("an id") + 6;
            l[at..at + 16].to_string()
        })
        .collect()
}

fn item_advancements(c: &Compiled) -> Vec<String> {
    c.pack
        .advancements()
        .map(|(id, _)| id.path.clone())
        .filter(|a| a.starts_with("item/"))
        .collect()
}

fn loaded(c: &Compiled) -> Sim {
    let mut s = Sim::new(&c.pack);
    s.join("alex");
    s.call("m:load", None);
    s
}

/// Player 0 uses a stack of `item` whose id is `id`: the one advancement matching it.
fn use_stack(c: &Compiled, s: &mut Sim, item: &str, id: &str) {
    let found: Vec<String> = c
        .pack
        .advancements()
        .filter(|(_, a)| {
            a.to_string()
                .contains(&format!("item:\\\"{item}\\\",inst:\\\"{id}\\\""))
        })
        .map(|(id, _)| id.to_string())
        .collect();
    assert_eq!(found.len(), 1, "{item} {id}: {found:?}");
    s.call(&found[0], Some(0));
}

fn lever(c: &Compiled, s: &mut Sim) {
    let h = c
        .report
        .handlers
        .iter()
        .find(|h| h.element.to_string() == "m/map/area/lever")
        .expect("the lever");
    s.call(&h.function.to_string(), Some(0));
}

#[test]
fn a_stack_uses_the_state_of_the_instance_it_came_from() {
    let c = build(
        "",
        "state seen: int = 0; fn go() { seen = #two.charge; }",
        "<chest><lantern id=\"one\"/><lantern id=\"two\" count={4}/></chest>",
    );
    let ids = ids(&c);
    assert!(ids[0].is_some() && ids[1].is_some() && ids[0] != ids[1]);
    let mut s = loaded(&c);
    use_stack(&c, &mut s, "lantern", ids[1].as_deref().unwrap());
    use_stack(&c, &mut s, "lantern", ids[1].as_deref().unwrap());
    let charge = |s: &Sim, n: &str| s.score(&format!("#m/map/area/chest/{n}.charge"), "m.state");
    assert_eq!(charge(&s, "two"), Some(1));
    assert_ne!(charge(&s, "one"), Some(2));
    assert_ne!(charge(&s, "one"), Some(1));
    lever(&c, &mut s);
    assert_eq!(s.score("#m.seen", "m.state"), Some(1));
    // The spent copy is told apart, and restored, by the same id.
    let restore: String = c
        .pack
        .functions()
        .find(|(id, _)| id.path == "sys/items/restore_player")
        .map(|(_, f)| f.lines().join("\n"))
        .unwrap();
    for id in ids.iter().flatten() {
        assert!(restore.contains(&format!("inst:\"{id}\",spent:1b")));
    }
}

#[test]
fn one_give_call_is_one_instance_however_often_it_runs() {
    let c = build(
        "component giver() { <block:lever on:use={hand}/> fn hand() { player.give(lantern); } }
         component charmer() { <block:lever on:use={hand}/> fn hand() { player.give(<charm n={1}/>); } }",
        "fn go() { player.give(lantern); player.give(lantern); }",
        "<giver/><giver/><charmer/><charmer/>",
    );
    let g = given(&c);
    // Two givers and two calls in one function: four instances. The charms have no state, so
    // the two charmers give the same item.
    assert_eq!(g.len(), 6);
    let distinct: std::collections::BTreeSet<&String> = g.iter().collect();
    assert_eq!(distinct.len(), 5, "{g:?}");
    assert_eq!(item_advancements(&c).len(), 5);
    // A call is one command with one id: running it again gives the same item.
    let mut s = loaded(&c);
    lever(&c, &mut s);
    lever(&c, &mut s);
    assert_eq!(s.count(0, "lantern"), 4);
}

#[test]
fn only_what_needs_an_id_has_one() {
    let c = build(
        "",
        "fn go() {}",
        "<chest><charm n={1}/><charm n={1}/><charm n={2}/><badge/><badge/><coin/><coin/></chest>",
    );
    let ids = ids(&c);
    // No state of its own: equal charms are one item.
    assert!(ids[0].is_some());
    assert_eq!(ids[0], ids[1]);
    assert_ne!(ids[0], ids[2]);
    // A `static` handler, and state with no item event to reach it: no tag at all.
    assert!(ids[3..].iter().all(Option::is_none), "{ids:?}");
    assert_eq!(
        item_advancements(&c),
        ["item/badge", "item/charm", "item/charm-2"]
    );
}

#[test]
fn state_of_a_component_in_the_item_s_markup_is_the_item_s_own() {
    let c = build(
        r#"
component counter() -> Lore { <lore>"Count me"</lore> state n: int = 0; pub fn add() { n += 1; } }
component beads() -> Item {
    <emerald name="Beads" on:use={tell}><counter ref="c"/></emerald>
    fn tell() { c.add(); }
}
"#,
        "fn go() {}",
        "<chest><beads/><beads/></chest>",
    );
    let ids = ids(&c);
    assert!(ids[0].is_some() && ids[0] != ids[1], "{ids:?}");
}

#[test]
fn an_item_component_that_wraps_another_is_used_as_the_outer_one() {
    let c = build(
        r#"
component gift() -> Item { <lantern/> }
component prize() -> Item {
    <charm n={5} on:use={won}/>
    static state wins: int = 0;
    fn won() { wins += 1; }
}
"#,
        "fn go() { player.give(gift); }",
        "<chest><gift/><gift/><prize/><prize/></chest>",
    );
    assert!(
        c.diagnostics.is_empty(),
        "{:?}",
        c.diagnostics.iter().map(|w| &w.message).collect::<Vec<_>>()
    );
    let stacks = boxed(&c);
    let id = |i: usize| stacks[i].instance.clone().unwrap();
    assert_ne!(id(0), id(1));
    assert_eq!(id(2), id(3));
    let mut s = loaded(&c);
    use_stack(&c, &mut s, "gift", &id(1));
    assert_eq!(
        s.score("#m/map/area/chest/gift#2/lantern.charge", "m.state"),
        Some(2)
    );
    use_stack(&c, &mut s, "gift", &given(&c)[0]);
    // Both the wrapped item's handler and the one bound where it is wrapped.
    use_stack(&c, &mut s, "prize", &id(2));
    assert_eq!(s.score("#static/charm.total", "m.state"), Some(5));
    assert_eq!(s.score("#static/prize.wins", "m.state"), Some(1));
    // The wrapped instances make no stacks of their own.
    assert_eq!(
        item_advancements(&c),
        ["item/gift", "item/gift-2", "item/gift-3", "item/prize"]
    );
}

#[test]
fn a_param_following_the_state_is_one_item_whatever_the_state() {
    // `a` and `b` start equal; the twins still follow different states. Each is one item in
    // every look of the (reactive) chest, so its detector always matches.
    let c = build(
        r#"
component twin(lit: bool) -> Item {
    <emerald name="Twin {lit}" on:use={f}/>
    static state t: int = 0;
    fn f() { if lit { t += 1; } }
}
"#,
        "state a: bool = false; state b: bool = false; fn go() { a = true; }",
        "<chest><twin lit={a}/><twin lit={b}/><twin lit={a}/></chest>",
    );
    let ids = ids(&c);
    assert_ne!(ids[0], ids[1]);
    assert_eq!(ids[0], ids[2]);
    let mut all = std::collections::BTreeSet::new();
    let text: Vec<String> = c
        .pack
        .functions()
        .flat_map(|(_, f)| f.lines().to_vec())
        .collect();
    for l in &text {
        for (i, _) in l.match_indices("inst:\"") {
            all.insert(l[i + 6..i + 22].to_string());
        }
    }
    assert_eq!(all.len(), 2, "{all:?}");
    let mut s = loaded(&c);
    lever(&c, &mut s);
    use_stack(&c, &mut s, "twin", ids[0].as_deref().unwrap());
    use_stack(&c, &mut s, "twin", ids[1].as_deref().unwrap());
    assert_eq!(s.score("#static/twin.t", "m.state"), Some(1));
}

#[test]
fn a_look_drawn_at_random_is_part_of_the_item() {
    // The spent copy is swapped for the first such instance's stack: it must look the same.
    let c = build(
        r#"
component pebble() -> Item {
    <emerald name={"Round" | "Flat" | "Long"} on:use={f}/>
    static state t: int = 0;
    fn f() { t += 1; }
}
"#,
        "fn go() {}",
        "<chest><pebble/><pebble/><pebble/><pebble/><pebble/><pebble/></chest>",
    );
    let stacks = boxed(&c);
    for a in &stacks {
        for b in &stacks {
            assert_eq!(a.name == b.name, a.instance == b.instance);
        }
    }
    let looks: std::collections::BTreeSet<_> = stacks.iter().map(|s| s.name_plain()).collect();
    assert!(looks.len() > 1 && looks.len() < stacks.len());
    assert_eq!(item_advancements(&c).len(), looks.len());
}

#[test]
fn an_item_given_by_a_given_item_is_used_too() {
    let c = build(
        r#"
component horn() -> Item {
    <stick name="Horn" on:use={toot}/>
    fn toot() { player.give(lantern); }
}
"#,
        "fn go() { player.give(horn); }",
        "",
    );
    assert_eq!(item_advancements(&c), ["item/horn", "item/lantern"]);
}

#[test]
fn a_trade_takes_any_stack_of_a_usable_item() {
    // A cost is matched exactly, so not by `custom_data`, which says which instance the
    // paid stack came from.
    let c = build(
        "component pass() -> Item { <paper name=\"Pass\" bound/> }",
        "fn go() { player.give(lantern); }",
        "<villager>
            <trade><lantern slot=\"cost\"/><coin slot=\"result\"/></trade>
            <trade><pass slot=\"cost\"/><coin slot=\"cost2\"/><bread slot=\"result\"/></trade>
        </villager>",
    );
    let offers = c
        .world
        .chunks()
        .flat_map(|(_, ch)| ch.entities().iter())
        .find(|e| !e.offers.is_empty())
        .map(|e| e.offers.clone())
        .expect("the trader");
    let cost =
        |i: &ItemStack| crate::nbt::Tag::Compound(crate::version::chunk::cost_nbt(i)).to_snbt();
    assert_eq!(
        cost(&offers[0].cost),
        r#"{id:"minecraft:emerald",count:1,components:{"minecraft:use_cooldown":{seconds:1f,cooldown_group:"rml:lantern"}}}"#
    );
    assert_eq!(
        cost(&offers[1].cost),
        r#"{id:"minecraft:paper",count:1,components:{"minecraft:custom_data":{rml:{item:"pass",bound:1b}}}}"#
    );
    assert_eq!(
        cost(offers[1].cost2.as_ref().unwrap()),
        r#"{id:"minecraft:emerald",count:1,components:{"minecraft:custom_data":{rml:{item:"coin"}}}}"#
    );
    // The cost is no stack of its own: one detector, for the given one.
    assert_eq!(item_advancements(&c), ["item/lantern"]);
}

/// An `emit` goes where the item was written, so each is an item of its own (as one with state is),
/// also when a function the handler calls emits, and for an item component wrapped in another.
#[test]
fn an_event_an_item_emits_arrives_where_that_item_was_written() {
    let c = build(
        "component horn() -> Item { <emerald name=\"Horn\" on:use={blow}/> fn blow() { call(); } fn call() { emit blown; } }
         component war_horn() -> Item { <horn/> bubble blown; }
         component post() {
             <block:barrel><horn on:blown={hear}/><war_horn on:blown={hear_war}/></block:barrel>
             pub state heard: int = 0;
             pub state war: int = 0;
             fn hear() { heard += 1; }
             fn hear_war() { war += 1; }
         }",
        "fn go() { }",
        "<post id=\"east\"/><post id=\"west\"/>",
    );
    let ids = ids(&c);
    let id = |i: usize| ids[i].clone().expect("an id");
    for i in 0..4 {
        for j in 0..i {
            assert_ne!(id(i), id(j), "{i} and {j}");
        }
    }
    let mut s = loaded(&c);
    let heard = |s: &Sim| {
        ["east.heard", "east.war", "west.heard", "west.war"]
            .map(|n| s.score(&format!("#m/map/area/{n}"), "m.state").unwrap_or(0))
    };
    // The second post's horns, which used to be the first one's.
    use_stack(&c, &mut s, "horn", &id(2));
    assert_eq!(heard(&s), [0, 0, 1, 0]);
    use_stack(&c, &mut s, "war_horn", &id(3));
    assert_eq!(heard(&s), [0, 0, 1, 1]);
    use_stack(&c, &mut s, "horn", &id(0));
    assert_eq!(heard(&s), [1, 0, 1, 1]);
}
