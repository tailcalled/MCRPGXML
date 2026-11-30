//! Re-applied and decided values (docs/SCRIPT.md, "Where reactive `{% if %}` works"): small
//! maps through the whole pipeline, run in the interpreter with the world's entities. An
//! entity's name, data and equipment, a container's contents and a building's sign are
//! rewritten when the state changes (and catch up when their chunk loads); drops, pickups and
//! spawner slots are decided when they happen.

use super::entities::WATCH_TICKS;
use super::reactive::RETRY_TICKS;
use super::sim::Sim;
use super::spawners::SPAWNER_TICKS;
use crate::check::check_str;
use crate::compile::{Compiled, compile};
use crate::realize::DrawnKind;
use crate::world::{BlockPos, Entity};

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
/// it.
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
    pub fn raise() {{ alarm = true; }}
    pub fn calm() {{ alarm = false; }}
    pub fn show() {{ shown = true; }}
    pub fn hide() {{ shown = false; }}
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

/// The compiled map in the interpreter, with the world's entities and one player online.
fn loaded(c: &Compiled) -> Sim {
    let mut s = Sim::new(&c.pack);
    for e in entities(c) {
        let data = crate::nbt::Tag::Compound(crate::version::chunk::entity_data(e)).to_snbt();
        s.add_entity(&e.id, &e.tags, &data);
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

#[test]
fn an_entitys_name_data_and_equipment_follow_the_state_and_catch_up_when_loaded() {
    let c = build(&map(
        r#"<vindicator ref="g" name={if alarm { "Alert" } else { "Guard" }} ai={false}
                       invulnerable silent={alarm}>
               <group slot="mainhand">{% if alarm %}<iron_axe/>{% else %}<stick/>{% endif %}</group>
           </vindicator>"#,
    ));
    // The world has the initial look.
    let w = entities(&c)
        .into_iter()
        .find(|e| e.name_plain().as_deref() == Some("Guard"))
        .expect("the guard");
    assert_eq!(w.equipment[0].0, "mainhand");
    assert_eq!(w.equipment[0].1.id, "minecraft:stick");
    let at = BlockPos::new(w.pos[0] as i32, w.pos[1] as i32, w.pos[2] as i32);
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
    // Assigning what it already is writes nothing.
    s.call("m:m/raise", None);
    assert_eq!(s.kinds[g].1, data);
    // Its chunk isn't loaded: nothing is written, and it waits.
    s.unloaded.insert(g);
    s.unloaded_chunks.insert(chunk(at));
    s.call("m:m/calm", None);
    assert_eq!(s.kinds[g].1, data);
    assert_eq!(st(&s, "#m/map/area/g.rpending"), Some(1));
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
    assert_eq!(st(&s, "#m/map/area/g.rpending"), Some(0));
    assert!(s.scheduled.is_empty(), "nothing left to retry");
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
fn a_containers_contents_follow_the_state_and_catch_up_when_loaded() {
    let c = build(&map(
        r#"<chest>{% if alarm %}<iron_ingot count={2}/>{% else %}<bread/>{% endif %}<emerald name={if alarm { "Shiny" } else { "Dull" }}/></chest>"#,
    ));
    let chest = c
        .report
        .drawn
        .iter()
        .find(|d| d.kind == DrawnKind::Chest)
        .expect("the chest")
        .pos;
    let mut s = loaded(&c);
    let set = format!(
        "data modify block {} {} {} Items set value",
        chest.x, chest.y, chest.z
    );
    assert_eq!(
        logged(&s, &set),
        0,
        "the world already has the initial look"
    );
    s.call("m:m/raise", None);
    let line = s.log.last().cloned().unwrap_or_default();
    assert!(line.contains(&set), "{line}");
    assert!(line.contains("minecraft:iron_ingot\",count:2"), "{line}");
    assert!(line.contains("Shiny"), "{line}");
    s.call("m:m/raise", None);
    assert_eq!(
        logged(&s, &set),
        1,
        "unchanged: the contents aren't put back"
    );
    s.unloaded_chunks.insert(chunk(chest));
    s.call("m:m/calm", None);
    assert_eq!(logged(&s, &set), 1);
    s.run_ticks(u64::from(RETRY_TICKS) + 1);
    assert_eq!(logged(&s, &set), 1);
    s.unloaded_chunks.clear();
    s.run_ticks(u64::from(RETRY_TICKS) + 1);
    assert_eq!(logged(&s, &set), 2);
    let line = s.log.iter().rfind(|l| l.contains(&set)).unwrap();
    assert!(line.contains("minecraft:bread"), "{line}");
    assert!(line.contains("Dull"), "{line}");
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
