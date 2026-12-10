//! Re-applied and decided values (docs/SCRIPT.md, "Where reactive `{% if %}` works"): small
//! maps through the whole pipeline, run in the interpreter with the world's entities and
//! containers. An entity's name, data, settings and equipment (each field on its own), a
//! container's elements and a building's sign are rewritten when the state changes (and catch
//! up when their chunk loads), runtime whole numbers included; drops, pickups and spawner slots
//! are decided when they happen.

use super::entities::WATCH_TICKS;
use super::retry::RETRY_TICKS;
use super::sim::Sim;
use super::spawners::SPAWNER_TICKS;
use crate::check::check_str;
use crate::compile::{Compiled, compile};
use crate::realize::DrawnKind;
use crate::world::{BlockEntity, BlockPos, Entity};

fn build(src: &str) -> Compiled {
    let checked = check_str(src);
    assert_eq!(
        checked.errors(),
        0,
        "{}",
        checked.program.render_diagnostics()
    );
    let c = compile(&checked, 0).unwrap_or_else(|d| {
        panic!(
            "{}",
            d.iter()
                .map(|d| d.render(&checked.program.sources))
                .collect::<String>()
        )
    });
    assert!(c.diagnostics.is_empty(), "{:#?}", c.diagnostics);
    c
}

/// A map `m` whose area holds `markup`, with `state alarm: bool` and `raise`/`calm` setting
/// it, `state shown: bool` (`show`/`hide`), `state n: int = 2` (`bump` adds one) and
/// `state frozen: bool` (`freeze`).
fn map(markup: &str) -> String {
    format!(
        "component m() {{
    <map title=\"T\">
        <area length={{24}}>
            {markup}
        </area>
    </map>
    state alarm: bool = false;
    state shown: bool = false;
    state frozen: bool = false;
    state n: int = 2;
    pub fn raise() {{ alarm = true; }}
    pub fn calm() {{ alarm = false; }}
    pub fn show() {{ shown = true; }}
    pub fn hide() {{ shown = false; }}
    pub fn freeze() {{ frozen = true; }}
    pub fn bump() {{ n += 1; }}
}}
"
    )
}

fn entities(c: &Compiled) -> Vec<&Entity> {
    c.world
        .chunks()
        .flat_map(|(_, ch)| ch.entities().iter())
        .collect()
}

/// The positions of the map's containers (from the build report).
fn chests(c: &Compiled) -> Vec<BlockPos> {
    c.report
        .drawn
        .iter()
        .filter(|d| d.kind == DrawnKind::Chest)
        .map(|d| d.pos)
        .collect()
}

fn at(p: BlockPos) -> (i32, i32, i32) {
    (p.x, p.y, p.z)
}

/// The compiled map in the interpreter, with the world's entities and containers and one
/// player online.
fn loaded(c: &Compiled) -> Sim {
    let mut s = Sim::new(&c.pack);
    for e in entities(c) {
        let data = crate::nbt::Tag::Compound(crate::version::chunk::entity_data(e)).to_snbt();
        s.add_entity(&e.id, &e.tags, &data);
    }
    for p in chests(c) {
        if let Some(BlockEntity::Container { items, .. }) = c.world.get_block_entity(p) {
            let stacks: Vec<_> = items.iter().map(|(_, i)| i.clone()).collect();
            s.add_container(at(p), &stacks);
        }
    }
    s.join("alex");
    s.call("m:load", None);
    s
}

/// The sim's entity of the element whose path ends in `/name` (in the map's area).
fn ent(s: &Sim, path: &str) -> usize {
    s.tagged(&format!("m.e.m.map.area.{path}"))
        .unwrap_or_else(|| panic!("no entity of {path}"))
}

fn st(s: &Sim, holder: &str) -> Option<i32> {
    s.score(holder, "m.state")
}

/// The chunk (x, z) of a block.
fn chunk(p: BlockPos) -> (i32, i32) {
    (p.x.div_euclid(16), p.z.div_euclid(16))
}

/// Log lines containing `needle`.
fn logged(s: &Sim, needle: &str) -> usize {
    s.log.iter().filter(|l| l.contains(needle)).count()
}

/// What a container holds, as `key xcount` per slot (`key*` for a tagged stack).
fn contents(s: &Sim, p: BlockPos) -> Vec<String> {
    s.container(at(p))
        .iter()
        .map(|x| {
            format!(
                "{}{} x{}",
                x.key,
                if x.src.is_some() { "*" } else { "" },
                x.count
            )
        })
        .collect()
}

#[test]
fn an_entitys_name_data_and_equipment_follow_the_state_and_catch_up_when_loaded() {
    let c = build(&map(
        r#"<vindicator ref="g" name={if alarm { "Alert" } else { "Guard" }} ai={false}
                       invulnerable silent={alarm}>
               {% if alarm %}<iron_axe slot="mainhand"/>{% else %}<stick slot="mainhand"/>{% endif %}
           </vindicator>"#,
    ));
    // The world has the initial look.
    let w = entities(&c)
        .into_iter()
        .find(|e| e.name_plain().as_deref() == Some("Guard"))
        .expect("the guard");
    assert_eq!(w.equipment[0].0, "mainhand");
    assert_eq!(w.equipment[0].1.id, "minecraft:stick");
    let pos = BlockPos::new(w.pos[0] as i32, w.pos[1] as i32, w.pos[2] as i32);
    let mut s = loaded(&c);
    let g = ent(&s, "g");
    s.call("m:m/raise", None);
    let data = s.kinds[g].1.clone();
    assert!(data.contains("CustomName:\"Alert\""), "{data}");
    assert!(data.contains("Silent:1b"), "{data}");
    assert!(
        data.contains("item weapon.mainhand=minecraft:iron_axe 1"),
        "{data}"
    );
    assert!(data.contains("drop_chances:{mainhand:0f}"), "{data}");
    // The three read the same state: one target (named after the first field); look 0: the
    // alarm's condition holds.
    assert_eq!(st(&s, "#m/map/area/g.name.rshown"), Some(0));
    // Assigning what it already is writes nothing.
    s.call("m:m/raise", None);
    assert_eq!(s.kinds[g].1, data);
    // Its chunk isn't loaded: nothing is written, and it waits.
    s.unloaded.insert(g);
    s.unloaded_chunks.insert(chunk(pos));
    s.call("m:m/calm", None);
    assert_eq!(s.kinds[g].1, data);
    assert_eq!(st(&s, "#m/map/area/g.name.rpending"), Some(1));
    s.run_ticks(u64::from(RETRY_TICKS) + 1);
    assert_eq!(s.kinds[g].1, data, "still unloaded");
    // Loaded again: the retry writes the look the state gives now.
    s.unloaded.clear();
    s.unloaded_chunks.clear();
    s.run_ticks(u64::from(RETRY_TICKS) + 1);
    let now = &s.kinds[g].1[data.len()..];
    assert!(now.contains("CustomName:\"Guard\""), "{now}");
    assert!(now.contains("Silent:0b"), "{now}");
    assert!(
        now.contains("item weapon.mainhand=minecraft:stick 1"),
        "{now}"
    );
    assert_eq!(st(&s, "#m/map/area/g.name.rpending"), Some(0));
    assert!(s.scheduled.is_empty(), "nothing left to retry");
}

#[test]
fn a_param_that_may_be_markup_or_an_element() {
    // `Item | ref Item` (user, 2026-12-03): a function passing the item on to `give`, and a
    // component choosing by which it was given.
    let c = build(
        r#"component lamp() -> Prop { <group><bell/></group> pub state lit: bool = false; }
component row(xs: [Prop | ref Prop], one: Prop | ref Prop) {
    <group>{% for x in xs %}{% if x is Prop %}{x}{% endif %}{% endfor %}{% if one is lamp %}{one}{% endif %}</group>
    state n: int = 0;
    pub fn look() { if one is ref lamp && !one.lit { n = 5; } else { n = 6; } }
}
component m() {
    <map title="T"><area>
        <record><emerald count={2} ref="gem"/></record>
        <lamp id="a"/>
        <row xs={[<lamp/>, #a]} one={#a}/>
        <row xs={[<lamp/>, #a]} one={<lamp/>}/>
    </area></map>
    fn grant(x: Item | ref Item) { party.give(x); }
    pub fn go() { grant(gem); }
}"#,
    );
    let bells = c
        .report
        .drawn
        .iter()
        .filter(|d| d.path.to_string().ends_with("/bell"))
        .count();
    assert_eq!(
        bells, 4,
        "#a, one in each row's list, the second row's `one`"
    );
    let mut s = loaded(&c);
    s.call("m:m/map/area/row/look", None);
    s.call("m:m/map/area/row-2/look", None);
    assert_eq!(
        st(&s, "#m/map/area/row.n"),
        Some(5),
        "an element in the world"
    );
    assert_eq!(st(&s, "#m/map/area/row#2.n"), Some(6), "markup");
    s.call("m:m/go", None);
    assert_eq!(s.count(0, "minecraft:emerald"), 2);
}

/// The map's blocks, entities and datapack commands, as text (for comparing two maps; without
/// comments, which name source lines).
fn output(c: &Compiled) -> (String, Vec<(String, String)>) {
    let world = format!("{:?}", c.world.chunks().collect::<Vec<_>>());
    let pack = c
        .pack
        .functions()
        .map(|(id, f)| {
            let cmds: Vec<&str> = f
                .lines()
                .iter()
                .map(|l| l.as_ref())
                .filter(|l: &&str| !l.starts_with('#'))
                .collect();
            (id.to_string(), cmds.join("\n"))
        })
        .collect();
    (world, pack)
}

/// Both maps (an area holding each markup) are the same world and datapack.
fn same_output(attr: &str, child: &str) -> Compiled {
    let (a, b) = (build(attr), build(child));
    let (oa, ob) = (output(&a), output(&b));
    assert_eq!(oa.1, ob.1);
    assert!(oa.0 == ob.0, "the worlds differ");
    a
}

#[test]
fn equipment_as_an_attribute_is_the_slot_child() {
    // `head={<iron_helmet/>}` is `<iron_helmet slot="head"/>` (user, 2026-12-01), and a runtime
    // `if` choosing an item is an `{% if %}` around slot children.
    let c = same_output(
        &map(
            r#"<vindicator ref="g" name="G" ai={false} invulnerable head={<iron_helmet/>}
                       mainhand={if alarm {<iron_axe/>} else {if shown {<bread/>} else {<stick count={n}/>}}}
                       offhand={if alarm {<shield/>} else {none}}/>"#,
        ),
        &map(r#"<vindicator ref="g" name="G" ai={false} invulnerable>
               <iron_helmet slot="head"/>
               {% if alarm %}<iron_axe slot="mainhand"/>{% elif shown %}<bread slot="mainhand"/>{% else %}<stick slot="mainhand" count={n}/>{% endif %}
               {% if alarm %}<shield slot="offhand"/>{% endif %}
           </vindicator>"#),
    );
    let worn: Vec<String> = entities(&c)[0]
        .equipment
        .iter()
        .map(|(s, i)| format!("{s}={} x{}", i.id, i.count))
        .collect();
    assert_eq!(
        worn,
        [
            "head=minecraft:iron_helmet x1",
            "mainhand=minecraft:stick x2"
        ]
    );
    // It follows the state.
    let mut s = loaded(&c);
    let g = ent(&s, "g");
    let before = s.kinds[g].1.len();
    s.call("m:m/raise", None);
    let now = s.kinds[g].1[before..].to_string();
    assert!(
        now.contains("item weapon.mainhand=minecraft:iron_axe 1"),
        "{now}"
    );
    assert!(
        now.contains("item weapon.offhand=minecraft:shield 1"),
        "{now}"
    );
    assert!(!now.contains("iron_helmet"), "{now}");
    let before = s.kinds[g].1.len();
    s.call("m:m/show", None);
    s.call("m:m/calm", None);
    let now = &s.kinds[g].1[before..];
    assert!(
        now.contains("item weapon.mainhand=minecraft:bread 1"),
        "{now}"
    );
}

#[test]
fn equipment_passed_through_components_is_the_slot_child() {
    // Through a param (an attribute or a slot child of the use), a `..rest`, and an item
    // component: every one is the same equipment.
    let decls = "component guard(weapon: Item? = none, ..rest) { <vindicator ai={false} invulnerable mainhand={weapon} {..rest}/> }\n";
    let with = |body: &str| format!("{decls}{}", map(body));
    same_output(
        &with(
            r#"<guard weapon={if alarm {<iron_axe name="Axe"/>} else {<stick/>}} head={<iron_helmet/>}/>"#,
        ),
        &with(
            r#"<guard head={<iron_helmet/>}>{% if alarm %}<iron_axe name="Axe" slot="weapon"/>{% else %}<stick slot="weapon"/>{% endif %}</guard>"#,
        ),
    );
    // Forwarded by `..rest`: reactive too.
    let c = build(&with(
        r#"<guard offhand={if alarm {<shield/>} else {<torch/>}}/>"#,
    ));
    assert_eq!(entities(&c)[0].equipment[0].1.id, "minecraft:torch");
    let mut s = loaded(&c);
    let g = ent(&s, "guard.vindicator");
    s.call("m:m/raise", None);
    let data = &s.kinds[g].1;
    assert!(
        data.contains("item weapon.offhand=minecraft:shield 1"),
        "{data}"
    );
}

#[test]
fn an_item_component_rooted_in_a_reactive_if_is_worn_and_follows_the_state() {
    let decls = "component blade(sharp: bool) { {% if sharp %}<iron_sword/>{% else %}<stick/>{% endif %} }\n";
    let with = |body: &str| format!("{decls}{}", map(body));
    let c = same_output(
        &with(r#"<zombie ref="z" ai={false} mainhand={<blade sharp={alarm}/>}/>"#),
        &with(r#"<zombie ref="z" ai={false}><blade sharp={alarm} slot="mainhand"/></zombie>"#),
    );
    assert_eq!(entities(&c)[0].equipment[0].1.id, "minecraft:stick");
    let mut s = loaded(&c);
    let z = ent(&s, "z");
    s.call("m:m/raise", None);
    let data = &s.kinds[z].1;
    assert!(
        data.contains("item weapon.mainhand=minecraft:iron_sword"),
        "{data}"
    );
}

#[test]
fn trade_items_as_attributes_are_the_slot_children() {
    let c = same_output(
        &map(
            r#"<villager name="T" ai={false} invulnerable profession="toolsmith">
               <trade cost={<emerald count={2}/>} cost2={<stick/>} result={<bread/>}/>
           </villager>"#,
        ),
        &map(
            r#"<villager name="T" ai={false} invulnerable profession="toolsmith">
               <trade><emerald slot="cost" count={2}/><stick slot="cost2"/><bread slot="result"/></trade>
           </villager>"#,
        ),
    );
    let o = &entities(&c)[0].offers[0];
    assert_eq!((o.cost.id.as_str(), o.cost.count), ("minecraft:emerald", 2));
    assert_eq!(o.cost2.as_ref().unwrap().id, "minecraft:stick");
    assert_eq!(o.result.id, "minecraft:bread");
}

#[test]
fn markup_chosen_by_a_runtime_if_expression_is_a_reactive_if() {
    // `{if a {<x/>} else {<y/>}}` as a child: an `{% if %}` around them (it was dropped).
    same_output(
        &map("<chest>{if alarm {<item:bread/>} else {<item:apple/>}}</chest>"),
        &map("<chest>{% if alarm %}<bread/>{% else %}<apple/>{% endif %}</chest>"),
    );
}

#[test]
fn an_entity_a_reactive_if_brings_back_shows_the_current_look() {
    let c = build(&map(
        r#"{% if shown %}<villager ref="v" ai={false} invulnerable
                    name={<text>{% if alarm %}"Mira"{% else %}"Stranger"{% endif %}</text>}/>{% endif %}"#,
    ));
    let mut s = loaded(&c);
    s.call("m:m/raise", None);
    s.call("m:m/show", None);
    let v = s.tagged("m.e.m.map.area.if.case1.v").expect("summoned");
    let data = &s.kinds[v].1;
    // Summoned as the world has it, then given the look the state gives now.
    let (summoned, after) = data.split_at(data.find("CustomName:\"Mira\"").expect(data));
    assert!(summoned.contains("Stranger"), "{data}");
    assert!(after.starts_with("CustomName:\"Mira\""));
}

#[test]
fn entity_settings_follow_their_own_inputs_only() {
    let c = build(&map(
        r#"<zombie ref="b" dormant ai={!frozen} name={if alarm { "Angry" } else { "Calm" }}
                   max_health={if alarm {40} else {20}} scale={if alarm {1.5} else {1.0}}
                   speed={if alarm {1.5} else {1.0}}
                   effects={if alarm {[effect("glowing")]} else {[effect("glowing", level: 1), effect("slowness")]}}/>"#,
    )
    .replace(
        "pub fn raise()",
        "pub fn wake_b() { b.wake(); }\n    pub fn haste() { b.effect(\"speed\", level: 1); }\n    pub fn raise()",
    ));
    let mut s = loaded(&c);
    let b = ent(&s, "b");
    assert!(s.kinds[b].1.contains("NoAI:1b"), "dormant");
    // A script wakes it: AI on.
    s.call("m:m/wake_b", None);
    let woke = s.kinds[b].1.len();
    assert!(s.kinds[b].1[..].ends_with("NoAI:0b}"), "{}", s.kinds[b].1);
    // A script gives it an effect; then an unrelated state change: its name, health, scale,
    // speed and the effects that differ are written, its AI isn't (the boss stays awake), and
    // the script's effect stays.
    s.call("m:m/haste", None);
    let before = s.log.len();
    s.call("m:m/raise", None);
    let after = &s.kinds[b].1[woke..];
    assert!(after.contains("CustomName:\"Angry\""), "{after}");
    assert_eq!(s.health[b], 40.0, "full health stays full");
    assert!(!after.contains("NoAI"), "{after}");
    let log = s.log[before..].join("\n");
    assert!(
        log.contains("attribute @s minecraft:max_health base set 40"),
        "{log}"
    );
    assert!(
        log.contains("attribute @s minecraft:scale base set 1.5"),
        "{log}"
    );
    assert!(
        log.contains("attribute @s minecraft:movement_speed modifier remove m:speed"),
        "{log}"
    );
    assert!(
        log.contains(
            "attribute @s minecraft:movement_speed modifier add m:speed 0.5 add_multiplied_base"
        ),
        "{log}"
    );
    // Glowing changes level and slowness goes: each cleared on its own; speed (the script's)
    // isn't touched.
    assert!(log.contains("effect clear @s minecraft:glowing"), "{log}");
    assert!(
        log.contains("effect give @s minecraft:glowing infinite 0"),
        "{log}"
    );
    assert!(log.contains("effect clear @s minecraft:slowness"), "{log}");
    assert!(!log.contains("effect give @s minecraft:slowness"), "{log}");
    assert!(!log.contains("minecraft:speed"), "{log}");
    // Its own input flips: now the markup writes AI off (last writer wins).
    s.call("m:m/freeze", None);
    assert!(s.kinds[b].1.ends_with("NoAI:1b}"), "{}", s.kinds[b].1);
}

#[test]
fn a_reapplied_max_health_keeps_the_share_of_health_left() {
    // 4 of 8 becomes 8 of 16 (user, 2026-12-01), not healed to full; and back.
    let c = build(&map(
        r#"<zombie ref="b" ai={false} bossbar="red" max_health={if alarm {16} else {8}}/>"#,
    ));
    let mut s = loaded(&c);
    let b = ent(&s, "b");
    assert_eq!(s.health[b], 8.0);
    s.health[b] = 4.0;
    s.call("m:m/raise", None);
    assert_eq!(s.health[b], 8.0);
    assert_eq!(s.max_health.get(&b), Some(&16.0));
    // The boss bar's maximum follows (hundredths of the maximum).
    assert!(
        s.functions.values().flat_map(|f| f.iter()).any(|l| {
            l.contains(
            "store result bossbar m:m/map/area/b max run attribute @s minecraft:max_health get 100"
        )
        }),
        "no boss bar maximum"
    );
    s.health[b] = 5.0;
    s.call("m:m/calm", None);
    assert_eq!(s.health[b], 2.5);
    // A sliver of health left stays alive (at least a hundredth).
    s.call("m:m/raise", None);
    s.health[b] = 0.01;
    s.call("m:m/calm", None);
    assert_eq!(s.health[b], 0.01);
}

#[test]
fn a_spawned_dormant_mob_keeps_its_dormancy() {
    let c = build(&map(
        r#"<spawner><zombie ref="z" dormant ai={!frozen} name={if alarm { "A" } else { "B" }}/></spawner>"#,
    ));
    let mut s = loaded(&c);
    s.call("m:m/raise", None);
    s.call("m:m/freeze", None);
    s.run_ticks(u64::from(SPAWNER_TICKS) + 1);
    let z = s.living("minecraft:zombie");
    assert_eq!(z.len(), 1);
    // Made in the initial look (dormant), then its name as the state gives; not its AI.
    let after = &z[0][z[0].find("CustomName:\"A\"").expect(z[0])..];
    assert!(!after.contains("NoAI:"), "{}", z[0]);
}

#[test]
fn numbers_follow_the_state_in_names_signs_equipment_and_containers() {
    let c = build(&map(
        r#"<villager ref="v" ai={false} invulnerable name="Guard {n}">
               <iron_axe slot="mainhand" name="Axe {n}" count={n}/>
           </villager>
           <building sign="Lamps lit: {n}"><floor><room/></floor></building>
           <chest><emerald count={n} name="Gem {n * 10}"/><bread count={n + 100}/><apple/></chest>"#,
    ));
    let chest = chests(&c)[0];
    let mut s = loaded(&c);
    // The world shows the initial values; loading writes them again (the numbers are applied
    // once).
    assert_eq!(
        contents(&s, chest),
        [
            "minecraft:emerald* x2",
            "minecraft:bread* x64",
            "minecraft:apple x1"
        ]
    );
    let v = ent(&s, "v");
    assert!(s.kinds[v].1.starts_with("{Rotation"));
    assert!(s.kinds[v].1.contains("CustomName:\"Guard 2\""), "the world");
    let before = s.kinds[v].1.len();
    s.call("m:m/bump", None);
    let data = &s.kinds[v].1[before..];
    assert!(data.contains("CustomName:\"Guard 3\""), "{data}");
    assert!(data.contains("Axe 3"), "{data}");
    assert!(data.ends_with("] 3"), "the count: {data}");
    let sign = s
        .log
        .iter()
        .rfind(|l| l.contains("data merge block"))
        .unwrap();
    assert!(sign.contains("\"Lamps lit: 3\""), "{sign}");
    // The emerald's count and name in place; the bread's count kept within a stack (64); the
    // apple untouched.
    let cs = s.container(at(chest));
    assert_eq!(cs[0].count, 3);
    assert!(cs[0].data.contains("\"Gem 30\""), "{}", cs[0].data);
    assert_eq!(cs[1].count, 64);
    assert_eq!(cs[2].key, "minecraft:apple");
    // Nothing changes: nothing is written.
    let n = s.log.len();
    let d = s.kinds[v].1.len();
    s.call("m:m/raise", None);
    assert_eq!((s.log.len(), s.kinds[v].1.len()), (n, d));
}

#[test]
fn a_containers_elements_come_and_go_one_by_one() {
    let c = build(&map(
        r#"<chest>{% if alarm %}<iron_ingot count={2}/>{% else %}<bread/>{% endif %}<emerald name={if alarm { "Shiny" } else { "Dull" }}/><apple/>{% if shown %}<diamond/>{% endif %}</chest>"#,
    ));
    let chest = chests(&c)[0];
    // Only the items that come and go or change carry their source.
    let Some(BlockEntity::Container { items, .. }) = c.world.get_block_entity(chest) else {
        panic!("the chest");
    };
    let tagged: Vec<(String, bool)> = items
        .iter()
        .map(|(_, i)| (i.id.clone(), i.source.is_some()))
        .collect();
    assert_eq!(
        tagged,
        [
            ("minecraft:bread".to_string(), true),
            ("minecraft:emerald".to_string(), true),
            ("minecraft:apple".to_string(), false)
        ]
    );
    let mut s = loaded(&c);
    assert_eq!(
        logged(&s, "loot insert"),
        0,
        "the world already has the initial look"
    );
    // Raised: the bread goes, the iron goes into the first free slot, the emerald changes in
    // place, the apple stays.
    s.call("m:m/raise", None);
    assert_eq!(
        contents(&s, chest),
        [
            "minecraft:iron_ingot* x2",
            "minecraft:emerald* x1",
            "minecraft:apple x1"
        ]
    );
    assert_eq!(s.container(at(chest))[0].slot, 0, "the slot the bread left");
    assert!(s.container(at(chest))[1].data.contains("Shiny"));
    // A player takes the iron and puts dirt in; then another element appears: the iron stays
    // taken, the dirt stays.
    s.take_slot(at(chest), 0);
    s.put(at(chest), "minecraft:dirt", 5);
    s.call("m:m/show", None);
    assert_eq!(
        contents(&s, chest),
        [
            "minecraft:dirt x5",
            "minecraft:emerald* x1",
            "minecraft:apple x1",
            "minecraft:diamond* x1"
        ]
    );
    // The same element flipping back and forth: no copies pile up.
    s.call("m:m/hide", None);
    s.call("m:m/show", None);
    assert_eq!(contents(&s, chest).len(), 4);
    // Calm again while its chunk isn't loaded: written once it loads.
    s.unloaded_chunks.insert(chunk(chest));
    s.call("m:m/calm", None);
    s.run_ticks(u64::from(RETRY_TICKS) + 1);
    assert!(contents(&s, chest).iter().all(|x| !x.contains("bread")));
    s.unloaded_chunks.clear();
    s.run_ticks(u64::from(RETRY_TICKS) + 1);
    let now = contents(&s, chest);
    assert!(now.contains(&"minecraft:bread* x1".to_string()), "{now:?}");
    assert!(now.contains(&"minecraft:dirt x5".to_string()), "{now:?}");
    assert!(
        s.container(at(chest))
            .iter()
            .any(|x| x.data.contains("Dull"))
    );
    // Each tagged element's loot table is in the pack.
    assert!(
        c.pack
            .loot_tables()
            .any(|(id, _)| id.path.starts_with("sink/m/map/area/chest/"))
    );
}

/// A container in a reactive `{% if %}` that holds other things changing on their own (the
/// unit then numbers every combination, docs/SCRIPT.md "Nested") still follows the state: in
/// every combination that shows it, and again whenever a change places its blocks anew.
#[test]
fn a_container_beside_a_nested_change_follows_the_state() {
    let c = build(&format!(
        "{}component stall() {{
    <group>
        {{% if open %}}
            <chest>{{% if lit %}}<diamond/>{{% else %}}<coal/>{{% endif %}}</chest>
            {{% if lit %}}<sea_lantern/>{{% endif %}}
        {{% endif %}}
    </group>
    state open: bool = false;
    state lit: bool = false;
    pub fn flip() {{ open = !open; }}
    pub fn light() {{ lit = !lit; }}
}}
",
        map("<stall/>")
    ));
    let name = |f: &str| format!("m:m/map/area/stall/{f}");
    // What the chest should show after each step: its content's look, written by `rone` only
    // while the chest is there (the interpreter keeps the scores; `e0` is the diamond's
    // variant, `e1` the coal's).
    let shows = |s: &Sim| {
        let e = |i: usize| st(s, &format!("#m/map/area/stall/group/if/case1/chest.e{i}"));
        (e(0), e(1))
    };
    let mut s = loaded(&c);
    s.call(&name("light"), None);
    s.call(&name("flip"), None);
    assert_eq!(
        shows(&s),
        (Some(1), Some(0)),
        "opened while lit: the diamond"
    );
    s.call(&name("light"), None);
    assert_eq!(shows(&s), (Some(0), Some(1)), "put out: the coal");
    s.call(&name("light"), None);
    assert_eq!(shows(&s), (Some(1), Some(0)), "lit again: the diamond");
}

/// `locked` writes a lock no item matches; a script reads and assigns `x.locked` at runtime,
/// waiting for the chunk; a reactive `locked` follows its value when it changes (last writer wins).
#[test]
fn locked_containers_open_by_assignment_and_follow_the_state() {
    let c = build(&format!(
        "{}component holder() {{
    <group><chest ref=\"box\" locked><bread/></chest>
    <barrel ref=\"cask\" locked={{alarm2}}/>
    <chest/>
    <barrel locked={{!box.locked}}/></group>
    state alarm2: bool = true;
    pub fn open() {{ box.locked = false; }}
    pub fn shut() {{ box.locked = true; }}
    pub fn toggle() {{ box.locked = !box.locked; }}
    pub fn ease() {{ alarm2 = false; }}
    pub fn force() {{ cask.locked = true; }}
}}
",
        map("<holder/>")
    ));
    let lock_of = |p: BlockPos| match c.world.get_block_entity(p) {
        Some(BlockEntity::Container { locked, .. }) => *locked,
        _ => panic!("no container at {p}"),
    };
    let all = chests(&c);
    assert_eq!(all.len(), 4);
    let (chest, barrel, open, mirror) = (all[0], all[1], all[2], all[3]);
    // As built: the chest and the barrel (its state starts true) locked, the others not.
    assert!(lock_of(chest) && lock_of(barrel) && !lock_of(open) && !lock_of(mirror));
    let nbt = crate::nbt::Tag::Compound(
        crate::version::chunk::block_entity_nbt(
            chest,
            "minecraft:chest",
            c.world.get_block_entity(chest).unwrap(),
        )
        .unwrap(),
    )
    .to_snbt();
    assert!(
        nbt.contains(r#"lock:{predicates:{"minecraft:custom_data":"{rml_lock:1b}"}}"#),
        "{nbt}"
    );
    let mut s = loaded(&c);
    s.locked.extend([at(chest), at(barrel)]);
    s.call("m:m/map/area/holder/open", None);
    assert!(!s.locked.contains(&at(chest)), "unlocked");
    // The last barrel follows what the script assigned.
    assert!(s.locked.contains(&at(mirror)), "follows the chest");
    s.call("m:m/map/area/holder/shut", None);
    assert!(s.locked.contains(&at(chest)), "locked again");
    assert!(!s.locked.contains(&at(mirror)));
    // Read and assigned.
    s.call("m:m/map/area/holder/toggle", None);
    assert!(!s.locked.contains(&at(chest)), "toggled open");
    s.call("m:m/map/area/holder/toggle", None);
    assert!(s.locked.contains(&at(chest)), "toggled shut");
    // Not loaded: written once the chunk loads.
    s.unloaded_chunks.insert(chunk(chest));
    s.call("m:m/map/area/holder/open", None);
    assert!(s.locked.contains(&at(chest)));
    s.run_ticks(u64::from(RETRY_TICKS) + 1);
    assert!(s.locked.contains(&at(chest)));
    s.unloaded_chunks.clear();
    s.run_ticks(u64::from(RETRY_TICKS) + 1);
    assert!(!s.locked.contains(&at(chest)), "unlocked once loaded");
    // The reactive one follows its state.
    assert!(s.locked.contains(&at(barrel)));
    s.call("m:m/map/area/holder/ease", None);
    assert!(!s.locked.contains(&at(barrel)));
    // A script's assignment is the last write; the value written again unchanged doesn't undo it.
    s.call("m:m/map/area/holder/force", None);
    assert!(s.locked.contains(&at(barrel)), "forced");
    s.call("m:m/map/area/holder/ease", None);
    assert!(s.locked.contains(&at(barrel)), "the value didn't change");
}

/// `.locked` is a container's own, never that of an element holding one (user, 2026-12-08), nor
/// of a component, even one rooted in the container (user, 2026-12-10): through a `ref Prop`
/// param, where the checker can't see what it gets, the script compiler says so, as an error;
/// the container itself works.
#[test]
fn locked_through_a_param_is_only_a_containers_own() {
    let src = |given: &str| {
        format!(
            "{}component opener(box: ref Prop) -> Prop {{
    <stone_button on:use={{go}}/>
    fn go() {{ box.locked = false; }}
}}
component coffer() -> Prop {{ <chest locked/> }}
",
            map(&format!(
                "<group ref=\"held\"><chest locked/></group><chest ref=\"own\" locked/><coffer ref=\"rooted\"/>
                 <opener box={{{given}}}/>"
            ))
        )
    };
    build(&src("own"));
    for (given, want) in [
        (
            "held",
            "`.locked` of an element that isn't a block: `locked` (a field of chests, barrels, shulker boxes and other containers) is the block's own, not that of an element holding one; give the block itself a `ref` (`<chest ref=\"b\">`) and write `b.locked`",
        ),
        (
            "rooted",
            "`.locked` through component `coffer`: `locked` (a field of chests, barrels, shulker boxes and other containers) works only on the block itself",
        ),
    ] {
        let checked = check_str(&src(given));
        assert_eq!(
            checked.errors(),
            0,
            "{}",
            checked.program.render_diagnostics()
        );
        let errs = match compile(&checked, 0) {
            Ok(c) => c.diagnostics,
            Err(d) => d,
        };
        let shown: String = errs
            .iter()
            .map(|d| d.render(&checked.program.sources))
            .collect();
        assert!(
            errs.iter().any(|d| d.is_error()) && shown.contains(want),
            "{given}: {shown}"
        );
    }
}

#[test]
fn more_looks_than_the_budget_is_an_error() {
    let src = map(
        r#"<villager ai={false} invulnerable name={<text>{% if alarm %}"a"{% endif %}{% if shown %}"b"{% endif %}{% if !alarm %}"c"{% endif %}{% if !shown %}"d"{% endif %}{% if alarm && shown %}"e"{% endif %}</text>}/>"#,
    );
    let checked = check_str(&src);
    assert_eq!(checked.errors(), 0);
    let errs: Vec<String> = match compile(&checked, 0) {
        Ok(_) => panic!("the build should fail"),
        Err(d) => d.iter().map(|d| d.message.clone()).collect(),
    };
    assert!(
        errs.iter().any(|e| e
            == "`<villager>` has 32 combinations of runtime choices; at most 16 is the budget"),
        "{errs:?}"
    );
}

#[test]
fn a_buildings_sign_follows_the_state() {
    let c = build(&map(
        r#"<building sign={if alarm { "Closed" } else { "Open" }}><floor><room/></floor></building>"#,
    ));
    let mut s = loaded(&c);
    s.call("m:m/raise", None);
    let line = s.log.last().cloned().unwrap_or_default();
    assert!(line.contains("data merge block"), "{line}");
    assert!(
        line.contains("front_text:{messages:[\"Closed\",\"\",\"\",\"\"]"),
        "{line}"
    );
}

#[test]
fn an_enum_shown_in_a_name_and_a_sign_follows_the_state() {
    // One look per variant (user, 2026-12-02): the re-apply logic's own branches.
    let c = build(
        &format!(
            "enum Mood {{ calm, wary, angry }}\n{}",
            map(r#"<villager ref="v" ai={false} invulnerable name="Guard ({mood})"/>
               <building sign="Mood: {mood}"><floor><room/></floor></building>"#)
        )
        .replace(
            "pub fn raise()",
            "state mood: Mood = Mood.calm;\n    pub fn wary() { mood = Mood.wary; }\n    pub fn anger() { mood = Mood.angry; }\n    pub fn calm_mood() { mood = Mood.calm; }\n    pub fn raise()",
        ),
    );
    let e = entities(&c)
        .into_iter()
        .find(|e| e.id.ends_with("villager"))
        .expect("the guard");
    assert_eq!(e.name_plain().as_deref(), Some("Guard (calm)"));
    let mut s = loaded(&c);
    let v = ent(&s, "v");
    let sign = |s: &Sim| {
        s.log
            .iter()
            .rev()
            .find(|l| l.contains("data merge block"))
            .cloned()
            .unwrap_or_default()
    };
    s.call("m:m/wary", None);
    assert!(
        s.kinds[v].1.contains("CustomName:\"Guard (wary)\""),
        "{}",
        s.kinds[v].1
    );
    assert!(sign(&s).contains("\"Mood: wary\""), "{}", sign(&s));
    s.call("m:m/anger", None);
    let at = s.kinds[v].1.rfind("CustomName:").unwrap();
    assert!(
        s.kinds[v].1[at..].starts_with("CustomName:\"Guard (angry)\""),
        "{}",
        s.kinds[v].1
    );
    assert!(sign(&s).contains("\"Mood: angry\""), "{}", sign(&s));
    // And back to the first variant (the "none" outcome of the decision is the last).
    s.call("m:m/calm_mood", None);
    let at = s.kinds[v].1.rfind("CustomName:").unwrap();
    assert!(
        s.kinds[v].1[at..].starts_with("CustomName:\"Guard (calm)\""),
        "{}",
        s.kinds[v].1
    );
}

#[test]
fn drops_pickups_and_spawner_slots_are_decided_when_they_happen() {
    let c = build(&map(
        r#"<pillager ref="p" name="P" ai={false} on:death={died}>
               {% if alarm %}<drop share="one"><emerald/></drop>{% else %}<drop share="one"><bread/></drop>{% endif %}
           </pillager>
           <pickup>{% if alarm %}<diamond/>{% else %}<apple/>{% endif %}</pickup>
           <spawner respawn={1s}>{% if alarm %}<zombie name={if alarm { "Z!" } else { "Z" }}/>{% else %}<skeleton/>{% endif %}</spawner>"#,
    )
    .replace(
        "pub fn raise()",
        "fn died() {}\n    pub fn raise()",
    ));
    // A mob with drops has no vanilla loot, even with every `<drop>` in an `{% if %}`.
    let p = entities(&c)
        .into_iter()
        .find(|e| e.name_plain().as_deref() == Some("P"))
        .unwrap();
    assert!(p.mob.death_loot.is_some());
    let mut s = loaded(&c);
    // The spawner's one slot: a skeleton while calm.
    s.run_ticks(u64::from(SPAWNER_TICKS) + 1);
    assert_eq!(s.living("minecraft:skeleton").len(), 1);
    assert_eq!(s.living("minecraft:zombie").len(), 0);
    s.call("m:m/raise", None);
    // Killed: the slot is made again as the state is now, a zombie, written in its look.
    let sk = s.tagged("m.e.m.map.area.spawner.if.else.skeleton").unwrap();
    s.entities[sk].1 = false;
    s.run_ticks(u64::from(SPAWNER_TICKS) * 3 + 1);
    let zs = s.living("minecraft:zombie");
    assert_eq!(zs.len(), 1, "{zs:?}");
    assert!(zs[0].contains("CustomName:\"Z!\""), "{}", zs[0]);
    assert_eq!(s.living("minecraft:skeleton").len(), 0);
    // The pickup gives the look the state gives at the click.
    s.call("m:m/map/area/pickup.click", Some(0));
    assert_eq!(s.count(0, "minecraft:diamond"), 1);
    assert_eq!(s.count(0, "minecraft:apple"), 0);
    // The pillager's drop is chosen when it dies.
    let p = ent(&s, "p");
    s.run_ticks(u64::from(WATCH_TICKS));
    s.health[p] = 0.0;
    s.run_ticks(u64::from(WATCH_TICKS));
    let items = s.living("minecraft:item");
    assert_eq!(items.len(), 1, "{items:?}");
    assert!(items[0].contains("minecraft:emerald"), "{}", items[0]);
}
