//! Entity tests (docs/SCRIPT.md, "Entities", "Spawners"): small maps through the whole
//! pipeline, run in the interpreter with the world's entities: `hurt`/`death` noticed by the
//! health poll, `tick`, `spawn`, entity methods and fields, boss bars, spawners (first batch,
//! respawn, removal with their reactive `{% if %}`), `spawn_near`, drops, and who stands still.

use super::entities::{REGION_TICKS, WATCH_TICKS};
use super::sim::Sim;
use super::spawners::SPAWNER_TICKS;
use crate::check::check_str;
use crate::compile::{Compiled, compile};
use crate::syntax::diag::Severity;
use crate::world::{BlockPos, Entity};

fn build(src: &str) -> Compiled {
    let checked = check_str(src);
    assert_eq!(
        checked.errors(),
        0,
        "{}",
        checked.program.render_diagnostics()
    );
    compile(&checked, 0).unwrap_or_else(|d| {
        panic!(
            "{}",
            d.iter()
                .map(|d| d.render(&checked.program.sources))
                .collect::<String>()
        )
    })
}

/// A map `m` whose area holds `markup`, with `members`.
fn map(members: &str, markup: &str) -> String {
    format!(
        "component m() {{
    <map title=\"T\">
        <area length={{24}}>
            {markup}
        </area>
    </map>
    {members}
}}
"
    )
}

fn warnings(c: &Compiled) -> Vec<String> {
    c.diagnostics
        .iter()
        .filter(|d| d.severity == Severity::Warning)
        .map(|d| d.message.clone())
        .collect()
}

fn entities(c: &Compiled) -> Vec<&Entity> {
    c.world
        .chunks()
        .flat_map(|(_, ch)| ch.entities().iter())
        .collect()
}

fn named<'c>(c: &'c Compiled, name: &str) -> &'c Entity {
    entities(c)
        .into_iter()
        .find(|e| e.name_plain().as_deref() == Some(name))
        .unwrap_or_else(|| panic!("no entity named {name}"))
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

fn st(s: &Sim, name: &str) -> Option<i32> {
    s.score(&format!("#m.{name}"), "m.state")
}

/// The sim's entity of the element whose path ends in `/name`.
fn ent(s: &Sim, path: &str) -> usize {
    s.tagged(&format!("m.e.m.map.area.{path}"))
        .unwrap_or_else(|| panic!("no entity of {path}"))
}

#[test]
fn hurt_and_death_say_who_did_it_and_run_as_an_attacking_player() {
    use super::sim::Who;
    let c = build(&map(
        "state lost: real = 0.0;
    state hits: int = 0;
    state by_mob: int = 0;
    state unknown: int = 0;
    state burnt: int = 0;
    fn hit(z: ref Entity, by: ref Entity?, amount: real) {
        lost = amount;
        hits += 1;
        if by == none { unknown += 1; }
        player?.give(emerald);
    }
    fn died(by: ref Entity?) { if by != none { burnt += 1; } }",
        "<zombie ref=\"z\" name=\"Z\" max_health={20} on:hurt={hit} on:death={died}/>
         <wolf ref=\"w\" name=\"W\"/>",
    ));
    assert!(warnings(&c).is_empty(), "{:?}", warnings(&c));
    let mut s = loaded(&c);
    let z = ent(&s, "z");
    let w = ent(&s, "w");
    s.run_ticks(u64::from(WATCH_TICKS));
    // Hurt by the player: `player` is them (the emerald), `by` is them, `amount` the loss.
    s.attackers.insert(z, Who::Player(0));
    s.health[z] = 16.5;
    s.run_ticks(u64::from(WATCH_TICKS));
    assert_eq!(st(&s, "hits"), Some(1));
    assert_eq!(
        st(&s, "lost"),
        Some(350),
        "3.5 hearts' worth, in hundredths"
    );
    assert_eq!(st(&s, "unknown"), Some(0));
    assert_eq!(s.count(0, "minecraft:emerald"), 1);
    assert!(
        s.players[0].1.contains("m.known"),
        "the attacker gets an id"
    );
    // Hurt by a wolf: `by` is the wolf, `player` is nobody.
    s.attackers.insert(z, Who::Entity(w));
    s.health[z] = 10.0;
    s.run_ticks(u64::from(WATCH_TICKS));
    assert_eq!(st(&s, "hits"), Some(2));
    assert_eq!(s.count(0, "minecraft:emerald"), 1, "no player to give to");
    assert!(s.entities[w].0.contains("m.known"));
    assert_eq!(st(&s, "unknown"), Some(0));
    // Nobody: `by == none`.
    s.attackers.remove(&z);
    s.health[z] = 5.0;
    s.run_ticks(u64::from(WATCH_TICKS));
    assert_eq!(st(&s, "unknown"), Some(1));
    s.attackers.insert(z, Who::Entity(w));
    s.health[z] = 0.0;
    s.run_ticks(u64::from(WATCH_TICKS));
    assert_eq!(st(&s, "burnt"), Some(1), "death says who did it too");
}

#[test]
fn optional_values_skip_when_none_at_runtime() {
    use super::sim::Who;
    let c = build(&map(
        "state marked: int = 0;
    state hp: int = 0;
    state alive_hits: int = 0;
    state seen: int = 0;
    state safe: int = 0;
    fn mark(e: ref Entity?) { marked += 1; }
    fn hit(z: ref Entity, by: ref Entity?) {
        by?.effect(\"slowness\", duration: 2s);
        mark(by?);
        hp = by.health ?? -1;
        if by.alive == true { alive_hits += 1; }
        let h = by.health;
        if h != none { seen += 1; }
        if by == none { return; }
        safe += 1;
    }",
        "<zombie ref=\"z\" name=\"Z\" max_health={20} on:hurt={hit}/>
         <wolf ref=\"w\" name=\"W\" max_health={8}/>",
    ));
    assert!(warnings(&c).is_empty(), "{:?}", warnings(&c));
    let mut s = loaded(&c);
    let z = ent(&s, "z");
    let w = ent(&s, "w");
    s.run_ticks(u64::from(WATCH_TICKS));
    // Nobody attacked: every `?` skips, `??` falls back, `by.alive == true` is false.
    s.health[z] = 16.0;
    s.run_ticks(u64::from(WATCH_TICKS));
    assert_eq!(st(&s, "marked"), Some(0));
    assert_eq!(st(&s, "hp"), Some(-1));
    assert_eq!(st(&s, "alive_hits"), Some(0));
    assert_eq!(st(&s, "seen"), Some(0));
    assert_eq!(st(&s, "safe"), Some(0));
    assert!(!s.log.iter().any(|l| l.contains("slowness")), "{:?}", s.log);
    // The wolf attacked: everything runs, on the wolf.
    s.attackers.insert(z, Who::Entity(w));
    s.health[z] = 12.0;
    s.run_ticks(u64::from(WATCH_TICKS));
    assert_eq!(st(&s, "marked"), Some(1));
    assert_eq!(st(&s, "hp"), Some(8));
    assert_eq!(st(&s, "alive_hits"), Some(1));
    assert_eq!(st(&s, "seen"), Some(1));
    assert_eq!(st(&s, "safe"), Some(1));
    assert!(
        s.log
            .iter()
            .any(|l| l.starts_with("entity:") && l.contains("minecraft:slowness")),
        "{:?}",
        s.log
    );
}

#[test]
fn hurt_and_death_are_noticed_by_the_health_poll() {
    let c = build(&map(
        "state hurts: int = 0;
    state deaths: int = 0;
    state low: bool = false;
    state up: bool = false;
    fn hurt() { hurts += 1; if z.health < 10 { low = true; } }
    fn died() { deaths += 1; }
    pub fn check() { up = z.alive; }",
        "<zombie ref=\"z\" name=\"Z\" max_health={20} on:hurt={hurt} on:death={died}/>",
    ));
    assert!(warnings(&c).is_empty(), "{:?}", warnings(&c));
    let mut s = loaded(&c);
    let z = ent(&s, "z");
    // First sight: no hurt.
    s.run_ticks(u64::from(WATCH_TICKS));
    assert_eq!(st(&s, "hurts"), Some(0));
    s.call("m:m/check", None);
    assert_eq!(st(&s, "up"), Some(1));
    s.health[z] = 15.0;
    s.run_ticks(u64::from(WATCH_TICKS));
    assert_eq!(st(&s, "hurts"), Some(1));
    assert_eq!(st(&s, "low"), Some(0));
    // Healing isn't hurt; a drop below 10 is, and the handler reads the health now.
    s.health[z] = 18.0;
    s.run_ticks(u64::from(WATCH_TICKS));
    assert_eq!(st(&s, "hurts"), Some(1));
    s.health[z] = 7.5;
    s.run_ticks(u64::from(WATCH_TICKS));
    assert_eq!(st(&s, "hurts"), Some(2));
    assert_eq!(st(&s, "low"), Some(1));
    // Death: once, though the dying mob is still there for a while.
    s.health[z] = 0.0;
    s.run_ticks(u64::from(WATCH_TICKS) * 4);
    assert_eq!(st(&s, "deaths"), Some(1));
    assert_eq!(st(&s, "hurts"), Some(3));
    assert!(s.entities[z].0.contains("m.dead"));
    s.call("m:m/check", None);
    assert_eq!(st(&s, "up"), Some(0));
}

#[test]
fn a_dormant_boss_wakes_with_its_bar_and_handlers_run_as_it() {
    let c = build(&map(
        "pub concurrent fn start() { boss.wake(); boss: \"Wake.\"; boss.effect(\"speed\", level: 1, duration: 3s); }
    fn hurt() { party.near(boss, 8).effect(\"darkness\", duration: 2s); }",
        "<wither_skeleton ref=\"boss\" name=\"Boss\" max_health={50} dormant bossbar=\"red\"
             scale={1.5} knockback_resistance={0.5} effects={[effect(\"fire_resistance\", hidden: true)]}
             on:hurt={hurt}/>",
    ));
    assert!(warnings(&c).is_empty(), "{:?}", warnings(&c));
    let b = named(&c, "Boss");
    assert!(b.no_ai && b.invulnerable, "dormant: no AI, unhurt");
    assert_eq!(b.mob.max_health, Some(50.0));
    assert_eq!(b.mob.scale, Some(1.5));
    assert_eq!(b.mob.knockback_resistance, Some(0.5));
    assert_eq!(b.mob.effects.len(), 1);
    assert!(b.mob.effects[0].hidden && b.mob.effects[0].ticks.is_none());
    let mut s = loaded(&c);
    let bar = "m:m/map/area/boss";
    assert!(
        s.log
            .iter()
            .any(|l| l.contains(&format!("bossbar add {bar} \"Boss\""))),
        "{:?}",
        s.log
    );
    assert!(
        s.log
            .iter()
            .any(|l| l.ends_with(&format!("bossbar set {bar} max 5000"))),
        "{:?}",
        s.log
    );
    s.call("m:m/start", None);
    let e = ent(&s, "boss");
    assert!(s.kinds[e].1.contains("{NoAI:0b,Invulnerable:0b}"));
    assert!(
        s.log
            .iter()
            .any(|l| l.ends_with(&format!("bossbar set {bar} visible true")))
    );
    assert!(
        s.said()
            .iter()
            .any(|l| l == "entity: [Boss]: Wake." || l.ends_with("Boss: Wake.")),
        "{:?}",
        s.said()
    );
    // After the line has been read.
    s.run_ticks(40);
    assert!(
        s.log
            .iter()
            .any(|l| l.ends_with("effect give @s minecraft:speed 3 1 false")),
        "{:?}",
        s.log
    );
    s.run_ticks(u64::from(WATCH_TICKS));
    s.health[e] = 40.0;
    s.run_ticks(u64::from(WATCH_TICKS));
    assert!(
        s.log
            .iter()
            .any(|l| l.ends_with("effect give @a[distance=..8] minecraft:darkness 2 0 false")),
        "{:?}",
        s.log
    );
    // Death hides the bar.
    s.health[e] = 0.0;
    s.run_ticks(u64::from(WATCH_TICKS));
    assert!(
        s.log
            .iter()
            .any(|l| l.ends_with(&format!("bossbar set {bar} visible false")))
    );
}

#[test]
fn tick_handlers_run_every_period_as_each_entity() {
    let c = build(&map(
        "state meows: int = 0;
    fn meow() { meows += 1; sound(cat, \"entity.cat.ambient\"); }",
        "<cat ref=\"cat\" name=\"C\" sitting tick={2s} on:tick={meow}/>",
    ));
    assert!(warnings(&c).is_empty(), "{:?}", warnings(&c));
    let cat = named(&c, "C");
    assert!(
        cat.mob.sitting && !cat.no_ai,
        "sitting doesn't switch the AI off"
    );
    let mut s = loaded(&c);
    s.run_ticks(40);
    assert_eq!(st(&s, "meows"), Some(1));
    s.run_ticks(40);
    assert_eq!(st(&s, "meows"), Some(2));
    // The sound plays where the cat is now.
    assert!(
        s.log
            .iter()
            .any(|l| l.contains("playsound minecraft:entity.cat.ambient master @a ~ ~ ~")),
        "{:?}",
        s.log
    );
}

#[test]
fn spawners_fill_respawn_and_name_each_mob_in_its_handlers() {
    // Three slots: two zombies from a loop (each its own element, drawing its own name from
    // the expression's bag) and a husk.
    let c = build(&map(
        "state births: int = 0;
    state gone: int = 0;
    fn born(m: ref Entity) { births += 1; }
    fn lost(m: ref Entity) { gone += 1; particles(m, \"soul\", count: 3); }",
        "<spawner respawn={2s} leash={6}>
            {% for i in 0..2 %}
                <zombie name={\"Ann\" | \"Bo\" | \"Cy\"} max_health={10} speed={1.2}
                        on:spawn={born} on:death={lost}>
                    <drop share=\"one\" chance={0.5}><emerald/></drop>
                </zombie>
            {% endfor %}
            <husk name=\"Odd\" on:spawn={born}/>
        </spawner>",
    ));
    assert!(warnings(&c).is_empty(), "{:?}", warnings(&c));
    // Nothing is drawn for the spawner, and its mobs aren't in the initial world.
    assert!(entities(&c).iter().all(|e| e.id != "minecraft:zombie"));
    let mut s = loaded(&c);
    let tag = "m.sp.m.map.area.spawner";
    let alive = |s: &Sim| -> Vec<usize> {
        s.all_tagged(tag)
            .into_iter()
            .filter(|&m| !s.entities[m].0.contains("m.dead"))
            .collect()
    };
    let name = |s: &Sim, m: usize| -> String {
        let d = &s.kinds[m].1;
        let at = d.find("CustomName:\"").expect("named") + 12;
        d[at..].split('"').next().unwrap().to_string()
    };
    s.run_ticks(u64::from(SPAWNER_TICKS));
    let mobs = s.all_tagged(tag);
    assert_eq!(mobs.len(), 3, "one mob per slot");
    assert_eq!(st(&s, "births"), Some(3));
    let zombies: Vec<usize> = mobs
        .iter()
        .copied()
        .filter(|&m| s.kinds[m].0 == "minecraft:zombie")
        .collect();
    assert_eq!(zombies.len(), 2);
    assert_ne!(
        name(&s, zombies[0]),
        name(&s, zombies[1]),
        "each slot keeps its own compile-time pick"
    );
    for &m in &zombies {
        let data = &s.kinds[m].1;
        assert!(data.contains("DeathLootTable:\"m:no_loot\""), "{data}");
        assert!(!s.entities[m].0.contains("m.fresh"));
    }
    // Each has its own id; the speed is set as it is born.
    let ids: Vec<Option<i32>> = zombies
        .iter()
        .map(|m| s.score(&format!("entity-{m}"), "m.eid"))
        .collect();
    assert!(ids[0].is_some() && ids[0] != ids[1], "{ids:?}");
    assert!(
        s.log
            .iter()
            .any(|l| l.contains("attribute @s minecraft:movement_speed modifier add m:speed 0.2")),
        "{:?}",
        s.log
    );
    // One zombie dies: its handler runs; after `respawn` its own slot gets the same zombie
    // (its name), not another husk or the other zombie.
    let first = name(&s, zombies[0]);
    s.run_ticks(u64::from(WATCH_TICKS));
    s.health[zombies[0]] = 0.0;
    s.run_ticks(u64::from(WATCH_TICKS));
    assert_eq!(st(&s, "gone"), Some(1));
    assert!(
        s.log.iter().any(|l| l.contains("particle minecraft:soul")),
        "{:?}",
        s.log
    );
    assert!(
        s.living("minecraft:item")
            .iter()
            .any(|d| d.contains("minecraft:emerald")),
        "the drop (the sim's random value always rolls 0)"
    );
    assert_eq!(alive(&s).len(), 2, "not yet: respawn waits");
    s.run_ticks(u64::from(SPAWNER_TICKS) * 4);
    assert_eq!(st(&s, "births"), Some(4));
    let now = alive(&s);
    assert_eq!(now.len(), 3);
    let fresh = *now.iter().max().unwrap();
    assert_eq!(s.kinds[fresh].0, "minecraft:zombie");
    assert_eq!(name(&s, fresh), first);
    s.run_ticks(u64::from(SPAWNER_TICKS) * 4);
    assert_eq!(st(&s, "births"), Some(4), "full: nothing more");
}

#[test]
fn a_spawner_in_a_reactive_if_goes_with_its_case() {
    let c = build(&map(
        "state calm: bool = false;
    pub fn lift() { calm = true; }",
        "{% if !calm %}
            <spawner><husk name=\"H\"/></spawner>
        {% endif %}",
    ));
    let mut s = loaded(&c);
    let tag = "m.e.m.map.area.if.case1.spawner.husk";
    s.run_ticks(u64::from(SPAWNER_TICKS));
    assert_eq!(s.all_tagged(tag).len(), 1);
    s.call("m:m/lift", None);
    assert_eq!(s.all_tagged(tag).len(), 0, "removed with the case");
    s.run_ticks(u64::from(SPAWNER_TICKS) * 2);
    assert_eq!(s.all_tagged(tag).len(), 0, "the spawner stops");
}

/// The play-test bug: a mob whose chunk's entities aren't loaded when the case changes isn't
/// seen by the switch's `kill`, and used to outlive its spawner for good. The spawner's sweep
/// removes it once it is loaded again.
#[test]
fn a_spawners_mob_that_was_not_loaded_goes_when_it_loads() {
    let c = build(&map(
        "state calm: bool = false;
    pub fn lift() { calm = true; }",
        "{% if !calm %}
            <spawner respawn={1s} leash={6}><husk name=\"H\"/><husk name=\"H\"/></spawner>
        {% endif %}",
    ));
    let mut s = loaded(&c);
    let tag = "m.sp.m.map.area.if.case1.spawner";
    s.run_ticks(u64::from(SPAWNER_TICKS));
    let mobs = s.all_tagged(tag);
    assert_eq!(mobs.len(), 2);
    // One wandered into a chunk that isn't loaded: the game doesn't see it.
    s.entities[mobs[1]].1 = false;
    s.call("m:m/lift", None);
    assert_eq!(s.all_tagged(tag).len(), 0);
    // Its chunk loads again.
    s.entities[mobs[1]].1 = true;
    assert_eq!(s.all_tagged(tag), vec![mobs[1]]);
    s.run_ticks(u64::from(SPAWNER_TICKS) * 2);
    assert!(s.all_tagged(tag).is_empty(), "swept by the hidden spawner");
    assert!(
        s.entities[mobs[1]].0.contains("m.dead"),
        "marked dead first: removal isn't a death"
    );
    s.run_ticks(u64::from(SPAWNER_TICKS) * 4);
    assert!(s.all_tagged(tag).is_empty(), "and nothing respawns");
}

#[test]
fn spawn_near_makes_an_elements_mobs_where_an_entity_is() {
    let c = build(
        &(map(
            "state n: int = 2;
    pub fn more() { for i in 0..n { spawn_near(z, <shades/>); } }",
            "<zombie ref=\"z\" name=\"Z\" ai={false}/>",
        ) + "component shades() {
    <spawner><husk name=\"Shade\" on:spawn={hi}/></spawner>
    state seen: int = 0;
    fn hi(h: ref Entity) { seen += 1; }
}
"),
    );
    assert!(warnings(&c).is_empty(), "{:?}", warnings(&c));
    let mut s = loaded(&c);
    s.call("m:m/more", None);
    let shades = (0..s.entities.len())
        .filter(|&e| s.kinds[e].1.contains("\"Shade\""))
        .count();
    assert_eq!(shades, 2, "a runtime loop: n read at runtime");
    assert!(
        s.log.is_empty()
            || !s
                .log
                .iter()
                .any(|l| l.contains("Shade") && l.contains("tellraw")),
    );
    let seen = s.score("#m/spawn/shades.seen", "m.state");
    assert_eq!(seen, Some(2), "the spawned element's handlers run");
}

/// Mobs `spawn_near` made under a reactive `{% if %}` go when it turns false (the Foreman's and
/// the Warden's shades once the gloom lifts); those in unloaded chunks then go as they load.
#[test]
fn spawn_near_mobs_in_a_reactive_if_go_when_it_turns_false() {
    let c = build(
        &(map(
            "state dark: bool = true;
    pub fn more() { spawn_near(z, <shades dark={dark}/>); }
    pub fn dawn() { dark = false; }
    pub fn dusk() { dark = true; }",
            "<zombie ref=\"z\" name=\"Z\" ai={false}/>",
        ) + "component shades(dark: bool) {
    {% if dark %}<husk name=\"Shade\"/>{% else %}<zombie name=\"Bunny\"/>{% endif %}
}
"),
    );
    assert!(warnings(&c).is_empty(), "{:?}", warnings(&c));
    let mut s = loaded(&c);
    let alive = |s: &Sim, name: &str| {
        (0..s.entities.len())
            .filter(|&e| s.entities[e].1 && s.kinds[e].1.contains(&format!("\"{name}\"")))
            .collect::<Vec<_>>()
    };
    s.call("m:m/more", None);
    s.call("m:m/more", None);
    assert_eq!(alive(&s, "Shade").len(), 2);
    assert!(alive(&s, "Bunny").is_empty());
    // One of them stands in a chunk that isn't loaded when the gloom lifts.
    let far = alive(&s, "Shade")[1];
    s.unloaded.insert(far);
    s.call("m:m/dawn", None);
    assert_eq!(alive(&s, "Shade"), vec![far], "the loaded one goes at once");
    // Made now, a bunny; it stays while the case holds.
    s.call("m:m/more", None);
    assert_eq!(alive(&s, "Bunny").len(), 1);
    s.unloaded.remove(&far);
    s.run_ticks(u64::from(SPAWNER_TICKS) * 2);
    assert!(alive(&s, "Shade").is_empty(), "swept once its chunk loads");
    assert_eq!(alive(&s, "Bunny").len(), 1);
    s.call("m:m/dusk", None);
    assert!(alive(&s, "Bunny").is_empty(), "the other case's go too");
}

/// An element `spawn_near` makes starts with its declared state (audit #8): the initial
/// values cover the elements scripts spawn, not only the world's.
#[test]
fn a_spawned_elements_state_starts_as_declared() {
    let c = build(
        &(map(
            "pub fn more() { spawn_near(z, <shades/>); }",
            "<zombie ref=\"z\" name=\"Z\" ai={false}/>",
        ) + "component shades() {
    <group>
        {% if angry %}<husk name=\"Angry\"/>{% else %}<zombie name=\"Calm\"/>{% endif %}
        <husk name={if angry { \"Grim\" } else { \"Mild\" }}/>
        <husk name=\"Shade {hp}\"/>
    </group>
    state angry: bool = true;
    state hp: int = 3;
}
"),
    );
    assert!(warnings(&c).is_empty(), "{:?}", warnings(&c));
    let mut s = loaded(&c);
    s.call("m:m/more", None);
    let alive = |s: &Sim, name: &str| {
        (0..s.entities.len())
            .filter(|&e| s.entities[e].1 && s.kinds[e].1.contains(&format!("\"{name}\"")))
            .count()
    };
    assert_eq!(alive(&s, "Angry"), 1);
    assert_eq!(alive(&s, "Calm"), 0);
    assert_eq!(alive(&s, "Grim"), 1);
    assert_eq!(alive(&s, "Mild"), 0);
    assert_eq!(alive(&s, "Shade 3"), 1, "a whole number shown as it is");
}

#[test]
fn ai_and_invulnerable_are_only_what_is_written_and_npcs_get_a_lint() {
    let c = build(&map(
        "fn hi() { }",
        "<villager name=\"Bare\" on:talk={hi}/>
         <villager name=\"Half\" ai={false} on:talk={hi}/>
         <villager name=\"Still\" ai={false} invulnerable on:talk={hi}/>
         <villager name=\"Roams\" ai={true} invulnerable={false} on:talk={hi}/>
         <villager name=\"Free\"/>
         <cat name=\"Sits\" sitting/>",
    ));
    // A handler changes nothing (user, 2026-11-29).
    let bare = named(&c, "Bare");
    assert!(!bare.no_ai && !bare.invulnerable);
    assert!(named(&c, "Still").no_ai && named(&c, "Still").invulnerable);
    assert!(named(&c, "Half").no_ai && !named(&c, "Half").invulnerable);
    assert!(!named(&c, "Roams").no_ai && !named(&c, "Roams").invulnerable);
    assert!(!named(&c, "Free").no_ai);
    let w = warnings(&c);
    assert_eq!(
        w,
        vec![
            "`<villager>` has an `on:talk` handler but doesn't set `invulnerable` or `ai`"
                .to_string(),
            "`<villager>` has an `on:talk` handler but doesn't set `invulnerable`".to_string(),
        ],
        "only the NPCs that don't write both"
    );
    let cat = named(&c, "Sits");
    assert!(!cat.no_ai && cat.mob.sitting);
    let snbt = crate::nbt::Tag::Compound(crate::version::chunk::entity_data(cat)).to_snbt();
    assert!(snbt.contains("Sitting:1b"), "{snbt}");
}

#[test]
fn teleport_to_takes_the_click_box_along() {
    let c = build(&map(
        "fn pet() { cat.teleport_to(#home); }",
        "<cat ref=\"cat\" name=\"C\" ai={false} invulnerable on:talk={pet}/>
         <area id=\"home\" length={6}/>",
    ));
    assert!(warnings(&c).is_empty(), "{:?}", warnings(&c));
    let mut s = loaded(&c);
    let h = c
        .report
        .handlers
        .iter()
        .find(|h| h.event == "talk")
        .unwrap();
    s.call(&h.function.to_string(), Some(0));
    let tps: Vec<&String> = s.log.iter().filter(|l| l.contains(" tp ")).collect();
    assert!(
        tps.iter()
            .any(|l| l.contains("tp @e[type=minecraft:interaction,tag=m.use.")),
        "{tps:?}"
    );
    assert!(tps.iter().any(|l| l.contains("tp @s ")), "{tps:?}");
}

#[test]
fn region_events_need_a_place_and_entity_events_an_entity() {
    // The checker refuses it before (user, 2026-12-07: no silent no-ops).
    let c = crate::check::check_str(&map("fn hi() { }", "<lever on:hurt={hi}/>"));
    let shown = c.program.render_diagnostics();
    assert!(shown.contains("`<lever>` never sends `hurt`"), "{shown}");
    let _ = REGION_TICKS;
}

#[test]
fn the_lamplighter_finale_runs_from_the_lamp_room_to_the_echo() {
    let path =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("examples/lamplighter/map.rml");
    let checked = crate::check::check_path(&path);
    let c = compile(&checked, 0).unwrap_or_else(|d| panic!("{d:?}"));
    let mut s = Sim::new(&c.pack);
    for e in entities(&c) {
        let data = crate::nbt::Tag::Compound(crate::version::chunk::entity_data(e)).to_snbt();
        s.add_entity(&e.id, &e.tags, &data);
    }
    let ns = "last_lamplighter";
    s.call(&format!("{ns}:load"), None);
    let warden = "last_lamplighter/map/gulls_tooth/shore/area/sea_stack/lighthouse/tower/building/lamp_room/room/warden";
    // The bosses scale with the party: four players online when they wake.
    {
        let mut s4 = Sim::new(&c.pack);
        for e in entities(&c) {
            let data = crate::nbt::Tag::Compound(crate::version::chunk::entity_data(e)).to_snbt();
            s4.add_entity(&e.id, &e.tags, &data);
        }
        s4.call(&format!("{ns}:load"), None);
        for n in ["a", "b", "c", "d", "e"] {
            s4.join(n);
        }
        s4.call(&format!("{ns}:{warden}/wake"), None);
        let st = |s: &Sim, h: &str| s.score(h, &format!("{ns}.state"));
        assert_eq!(
            st(&s4, &format!("#{warden}.max_hp")),
            Some(330),
            "clamped to 4"
        );
        assert_eq!(st(&s4, &format!("#{warden}.shades")), Some(2));
        let wake = c
            .pack
            .functions()
            .map(|(id, _)| id.to_string())
            .find(|id| id.ends_with("/foreman/wake"))
            .expect("the foreman's wake");
        s4.call(&wake, None);
        let hp = s4
            .scores
            .iter()
            .find(|((h, _), _)| h.ends_with("/foreman.max_hp"))
            .map(|(_, v)| *v);
        assert_eq!(hp, Some(115));
        let fb = (0..s4.entities.len())
            .find(|&e| s4.kinds[e].1.contains("The Foreman"))
            .expect("the foreman");
        assert_eq!(s4.health[fb], 115.0);
    }
    let boss_tag = format!("{ns}.e.{}", format!("{warden}/boss").replace('/', "."));
    let boss = s.tagged(&boss_tag).expect("the warden is in the world");
    // Phase 3 sends it to the edge of its room: spots on the room's floor, where it stands.
    let feet = entities(&c)
        .into_iter()
        .find(|e| e.tags.contains(&boss_tag))
        .map(|e| e.pos[1])
        .unwrap();
    let spots: Vec<f64> = c
        .pack
        .functions()
        .flat_map(|(_, f)| f.lines().to_vec())
        .filter(|l| l.contains("lamp_room.room.warden.boss") && l.contains("run tp @s "))
        .map(|l| {
            let w: Vec<&str> = l.rsplit(' ').take(3).collect();
            w[1].parse::<f64>().unwrap()
        })
        .collect();
    assert!(!spots.is_empty());
    assert!(spots.iter().all(|y| *y == feet), "{spots:?} vs {feet}");
    assert!(s.kinds[boss].1.contains("NoAI:1b"), "dormant");
    // A player steps into the lamp room (the sim has every player in every box).
    s.join("alex");
    s.run_ticks(u64::from(REGION_TICKS));
    assert!(
        s.kinds[boss].1.contains("{NoAI:0b,Invulnerable:0b}"),
        "woken"
    );
    let phase = |s: &Sim| s.score(&format!("#{warden}.phase"), &format!("{ns}.state"));
    let state = |s: &Sim, n: &str| s.score(&format!("#{warden}.{n}"), &format!("{ns}.state"));
    // Alone: tuned for one player (120 health, one shade a summoning).
    assert_eq!(state(&s, "max_hp"), Some(120));
    assert_eq!(state(&s, "shades"), Some(1));
    assert_eq!(s.health[boss], 120.0);
    s.run_ticks(u64::from(WATCH_TICKS) * 2);
    s.health[boss] = 75.0;
    s.run_ticks(u64::from(WATCH_TICKS));
    assert_eq!(phase(&s), Some(2));
    s.run_ticks(200);
    s.health[boss] = 35.0;
    s.run_ticks(u64::from(WATCH_TICKS));
    assert_eq!(phase(&s), Some(3));
    // The summoning loop has brought shades by now.
    s.run_ticks(400);
    let shades = (0..s.entities.len())
        .filter(|&e| s.entities[e].1 && s.kinds[e].1.contains("Murk Shade"))
        .count();
    assert!(shades > 0, "the warden summons shades");
    // Alex lands the last blow: the echo speaks four seconds later, to them.
    s.attackers.insert(boss, super::sim::Who::Player(0));
    s.health[boss] = 0.0;
    s.run_ticks(u64::from(WATCH_TICKS) + 100);
    assert!(
        s.said()
            .iter()
            .any(|l| l.contains("You climbed all this way")),
        "{:?}",
        s.said()
    );
    // The echo's lines take a while; then Alex chooses the beacon.
    let mut answered = false;
    for _ in 0..60 {
        s.run_ticks(20);
        if s.answer(0, "Light the beacon.") {
            answered = true;
            break;
        }
    }
    assert!(answered, "the beacon option is offered: {:?}", s.said());
    s.run_ticks(20 * 15);
    let beacon = "last_lamplighter/map/gulls_tooth/shore/area/sea_stack/lighthouse/tower/building/lamp_room/room/beacon";
    assert_eq!(
        s.score(&format!("#{beacon}.burning"), &format!("{ns}.state")),
        Some(1),
        "lighthouse.light_beacon() calls the beacon's light()"
    );
    assert!(
        s.log
            .iter()
            .any(|l| l.contains("playsound minecraft:block.beacon.activate")),
        "the beacon's sound"
    );
    assert!(
        s.log
            .iter()
            .any(|l| l.contains("particle minecraft:end_rod")),
        "the beacon's particles"
    );
    // `emit ending(Ending.beacon)` reaches the map: the quest ends and the beacon titles show.
    assert!(
        s.said().iter().any(|l| l.contains("The Beacon Burns")),
        "{:?}",
        s.said()
    );
    assert!(!s.said().iter().any(|l| l.contains("The Bell Rings")));
    assert_eq!(
        s.score(
            "#last_lamplighter/map/quest.ending_chosen",
            &format!("{ns}.state")
        ),
        Some(1)
    );
}

#[test]
fn entity_probe_runs_like_the_smoke_test_expects() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/maps/entity_probe.rml");
    let checked = crate::check::check_path(&path);
    let c = compile(&checked, 0).unwrap_or_else(|d| panic!("{d:?}"));
    assert!(warnings(&c).is_empty(), "{:?}", warnings(&c));
    let mut s = Sim::new(&c.pack);
    for e in entities(&c) {
        let data = crate::nbt::Tag::Compound(crate::version::chunk::entity_data(e)).to_snbt();
        s.add_entity(&e.id, &e.tags, &data);
    }
    s.call("entity_probe:load", None);
    let st = |s: &Sim, n: &str| s.score(&format!("#entity_probe.{n}"), "entity_probe.state");
    // The server has run a while before the console's commands.
    s.run_ticks(u64::from(SPAWNER_TICKS) * 2);
    assert_eq!(st(&s, "births"), Some(2));
    let dummy = s
        .tagged("entity_probe.e.entity_probe.map.yard.dummy")
        .unwrap();
    // --use (Keeper's talk), begin, the yard's enter.
    let talk = c
        .report
        .handlers
        .iter()
        .find(|h| h.event == "talk")
        .unwrap();
    s.call(&talk.function.to_string(), None);
    s.call("entity_probe:entity_probe/begin", None);
    let shades = |s: &Sim| {
        (0..s.entities.len())
            .filter(|&e| s.entities[e].1 && s.kinds[e].1.contains("\"Shade\""))
            .count()
    };
    assert_eq!(shades(&s), 1, "spawned while dark");
    s.call("entity_probe:entity_probe/dawn", None);
    assert_eq!(shades(&s), 0, "gone at dawn");
    s.call("entity_probe:entity_probe/map/yard.enter", None);
    // damage, kill the dummy, kill the spawner's mobs.
    s.health[dummy] = 26.2;
    s.health[dummy] = 0.0;
    for m in s.all_tagged("entity_probe.sp.entity_probe.map.yard.spawner") {
        s.health[m] = 0.0;
    }
    s.run_ticks(200);
    assert_eq!(st(&s, "hellos"), Some(1));
    assert_eq!(st(&s, "entries"), Some(1));
    assert_eq!(
        s.score("#entity_probe/spawn/probe_pack.seen", "entity_probe.state"),
        Some(2)
    );
    assert_eq!(st(&s, "hurts"), Some(1));
    assert_eq!(st(&s, "low"), Some(1));
    assert_eq!(st(&s, "deaths"), Some(1));
    assert_eq!(st(&s, "by_hp"), Some(-1), "no attacker: the fallback");
    assert_eq!(st(&s, "attributed"), Some(0));
    assert_eq!(st(&s, "up"), Some(0));
    assert_eq!(st(&s, "losses"), Some(2));
    assert!(st(&s, "births").unwrap() >= 3, "respawned");
    assert!(st(&s, "purrs").unwrap() >= 1);
    assert!(
        s.living("minecraft:item")
            .iter()
            .any(|d| d.contains("probe_gem")),
        "the dummy's drop"
    );
    assert!(
        s.all_tagged("entity_probe.frame").is_empty(),
        "no frame left"
    );
}

/// Checks and compiles a one-file program that imports the standard library.
fn build_std(src: &str) -> Compiled {
    let src = format!(
        "import \"std/buildings.rml\";\nimport \"std/rooms.rml\";\nimport \"std/places.rml\";\n{src}"
    );
    let mut read = |p: &std::path::Path| {
        if p == std::path::Path::new("main.rml") {
            Ok(src.clone())
        } else {
            std::fs::read_to_string(p)
        }
    };
    let checked = crate::check::check(crate::syntax::load_with(
        std::path::Path::new("main.rml"),
        &mut read,
    ));
    assert_eq!(
        checked.errors(),
        0,
        "{}",
        checked.program.render_diagnostics()
    );
    compile(&checked, 0).unwrap_or_else(|d| {
        panic!(
            "{}",
            d.iter()
                .map(|d| d.render(&checked.program.sources))
                .collect::<String>()
        )
    })
}

/// The `tp @s x y z` positions the sim ran, in order.
fn teleports(s: &Sim) -> Vec<[f64; 3]> {
    s.log
        .iter()
        .filter(|l| l.contains(": tp @s "))
        .map(|l| {
            let w: Vec<f64> = l
                .rsplit(' ')
                .take(3)
                .map(|n| n.parse::<f64>().unwrap())
                .collect();
            [w[2], w[1], w[0]]
        })
        .collect()
}

/// Pip: a baby villager `at` a bed stands on the bed (9/16 up), not on the air above it, and
/// his click box stands with him. His data is the vanilla baby's (checked against a summoned
/// `{Age:-24000}` villager on the 26.3 server): `Age`, `AgeLocked`, nothing that changes his
/// size.
#[test]
fn a_baby_at_a_bed_stands_on_it() {
    let c = build_std(&map(
        "fn hi() { }",
        "<cottage><villager name=\"Pip\" baby ai={false} invulnerable at=\"bed\" on:talk={hi}/></cottage>",
    ));
    let pip = named(&c, "Pip");
    let feet = BlockPos::new(
        pip.pos[0].floor() as i32,
        pip.pos[1].floor() as i32,
        pip.pos[2].floor() as i32,
    );
    let bed = c.world.block_state(c.world.get_block(feet)).clone();
    assert!(bed.id().ends_with("_bed"), "feet in {:?}", bed.id());
    assert_eq!(pip.pos[1], f64::from(feet.y) + 0.5625);
    let snbt = crate::nbt::Tag::Compound(crate::version::chunk::entity_data(pip)).to_snbt();
    assert!(snbt.contains("Age:-24000"), "{snbt}");
    assert!(snbt.contains("AgeLocked:1b"), "{snbt}");
    assert!(!snbt.contains("attributes"), "nothing resizes him: {snbt}");
    let click = entities(&c)
        .into_iter()
        .find(|e| e.id == "minecraft:interaction")
        .expect("Pip's click box");
    assert_eq!(click.pos[1], pip.pos[1], "the click box stands with him");
}

/// Entities the runtime places stand on a bed, slab or carpet under them, as realize's do: one
/// a reactive `{% if %}` summons `at` a bed's mark, one teleported, one a spawner makes.
#[test]
fn runtime_placed_entities_stand_on_low_blocks() {
    let c = build_std(&map(
        "state home: bool = false;
         fn come() { home = true; cat.teleport_to(#home); }",
        "<cat ref=\"cat\" name=\"C\" ai={false} invulnerable on:talk={come}/>
         <cottage id=\"home\">{% if home %}<villager name=\"Pip\" baby ai={false} invulnerable at=\"bed\"/>{% endif %}</cottage>
         <spawner><zombie name=\"Z\"/></spawner>",
    ));
    let f = |want: &str| -> Vec<String> {
        c.pack
            .functions()
            .find(|(id, _)| id.to_string().ends_with(want))
            .map(|(_, f)| f.lines().to_vec())
            .unwrap_or_else(|| panic!("no function {want}"))
    };
    let stand = f("m:sys/stand");
    assert_eq!(
        stand
            .iter()
            .filter(|l| !l.starts_with('#'))
            .cloned()
            .collect::<Vec<_>>(),
        crate::version::commands::stand_lines()
    );
    // The reactive summon: tagged, then stood, then untagged.
    let apply = c
        .pack
        .functions()
        .find(|(id, f)| {
            id.path.ends_with(".apply") && f.lines().iter().any(|l| l.contains("\"Pip\""))
        })
        .map(|(_, f)| f.lines().to_vec())
        .expect("the switch's apply");
    let summon = apply.iter().position(|l| l.contains("\"Pip\"")).unwrap();
    assert!(apply[summon].contains("\"m.stand\""), "{}", apply[summon]);
    let run = apply
        .iter()
        .position(|l| l == "execute as @e[tag=m.stand] at @s run function m:sys/stand")
        .expect("the summoned stand");
    assert!(run > summon);
    assert_eq!(apply[run + 1], "tag @e[tag=m.stand] remove m.stand");
    // The teleport: the cat, then its click box.
    let talk = c
        .report
        .handlers
        .iter()
        .find(|h| h.event == "talk")
        .unwrap();
    let body = c
        .pack
        .functions()
        .filter(|(id, _)| id.path.starts_with("m/come") || **id == talk.function)
        .flat_map(|(_, f)| f.lines().to_vec())
        .collect::<Vec<_>>();
    let tp = body
        .iter()
        .position(|l| l.contains(" run tp @s "))
        .expect("the teleport");
    assert!(
        body[tp + 1].ends_with("at @s run function m:sys/stand"),
        "{body:?}"
    );
    // A spawner's mob, as it is born.
    let born = c
        .pack
        .functions()
        .find(|(id, _)| id.path.ends_with("/z.born") || id.path.ends_with(".born"))
        .map(|(_, f)| f.lines().to_vec())
        .expect("a born function");
    assert!(
        born.contains(&"execute at @s run function m:sys/stand".to_string()),
        "{born:?}"
    );
    // And it all runs.
    let mut s = loaded(&c);
    s.call(&talk.function.to_string(), Some(0));
    s.run_ticks(u64::from(SPAWNER_TICKS) * 2);
    assert!(
        (0..s.entities.len()).any(|e| s.entities[e].1 && s.kinds[e].1.contains("\"Pip\"")),
        "Pip came"
    );
}

/// A floor's region covers its whole story (from where it stands up to the next floor's
/// slab), though layout makes the floor only as tall as its furniture: a player on the top
/// stairs, jumping, or flying through the room is inside (the Warden's intermittent wake).
#[test]
fn a_floors_region_covers_its_full_story() {
    let c = build_std(&map(
        "fn hi() { }",
        "<building story={5}><floor id=\"low\" on:enter={hi}><room><barrel at=\"center\"/></room></floor><floor><room/></floor></building>",
    ));
    let regions = c
        .pack
        .functions()
        .find(|(id, _)| id.to_string() == "m:sys/regions")
        .map(|(_, f)| f.lines().to_vec())
        .expect("sys/regions");
    let enter = regions
        .iter()
        .find(|l| l.contains(".enter"))
        .expect("the floor's enter check");
    let arg = |k: &str| -> i32 {
        let at = enter.find(&format!("{k}=")).unwrap() + k.len() + 1;
        enter[at..]
            .split([',', ']'])
            .next()
            .unwrap()
            .parse()
            .unwrap()
    };
    let (lo, hi) = c
        .report
        .ids
        .iter()
        .find(|(i, _, _)| i == "low")
        .map(|(_, lo, hi)| (*lo, *hi))
        .unwrap();
    assert!(hi.y - lo.y + 1 < 5, "laid out shorter than the story");
    assert_eq!((arg("x"), arg("y"), arg("z")), (lo.x, lo.y, lo.z));
    assert_eq!((arg("dx"), arg("dz")), (hi.x - lo.x, hi.z - lo.z));
    assert_eq!(arg("dy"), 4, "the full story: {enter}");
    // Its top row is the next floor's slab: the region reaches the ceiling, no further.
    let top = BlockPos::new(lo.x + (hi.x - lo.x) / 2, lo.y + 4, lo.z + (hi.z - lo.z) / 2);
    let slab = c.world.block_state(c.world.get_block(top)).clone();
    assert!(!slab.is_air(), "{top} is {:?}", slab.id());
    assert!(
        c.world
            .block_state(c.world.get_block(top.offset(0, -1, 0)))
            .is_air()
    );
}

/// An outdoor element's region is the whole column over its footprint (user, 2026-11-30): a
/// player flying far above an area, or standing on a roof in it, is in it.
#[test]
fn an_outdoor_region_covers_the_whole_column() {
    let c = build(&map(
        "fn hi() { }",
        "<area id=\"yard\" length={6} on:enter={hi}><barrel/></area>",
    ));
    let regions = c
        .pack
        .functions()
        .find(|(id, _)| id.to_string() == "m:sys/regions")
        .map(|(_, f)| f.lines().to_vec())
        .expect("sys/regions");
    let enter = regions
        .iter()
        .find(|l| l.contains(".enter"))
        .expect("the yard's enter check");
    let arg = |k: &str| -> i32 {
        let at = enter
            .find(&format!(",{k}="))
            .or_else(|| enter.find(&format!("[{k}=")));
        let at = at.unwrap() + k.len() + 2;
        enter[at..]
            .split([',', ']'])
            .next()
            .unwrap()
            .parse()
            .unwrap()
    };
    let (lo, hi) = c
        .report
        .ids
        .iter()
        .find(|(i, _, _)| i == "yard")
        .map(|(_, lo, hi)| (*lo, *hi))
        .unwrap();
    assert_eq!((arg("x"), arg("z")), (lo.x, lo.z));
    assert_eq!((arg("dx"), arg("dz")), (hi.x - lo.x, hi.z - lo.z));
    // From the world's bottom to its build limit.
    let (y, dy) = (arg("y"), arg("dy"));
    assert_eq!(y, crate::version::OVERWORLD_MIN_Y);
    assert_eq!(
        y + dy + 1,
        crate::version::OVERWORLD_MIN_Y + crate::version::OVERWORLD_HEIGHT
    );
    // A player 200 blocks above the yard's ground is inside the selector's box (which spans
    // [y, y + dy + 1)).
    let above = hi.y + 200;
    assert!(above >= y && above < y + dy + 1, "{enter}");
    // The interpreter: that player enters the yard; one beside it, as high, doesn't.
    let mut s = Sim::new(&c.pack);
    let up = s.join("up");
    let beside = s.join("beside");
    let mid = |a: i32, b: i32| f64::from(a + b) / 2.0 + 0.5;
    s.positions
        .insert(up, [mid(lo.x, hi.x), f64::from(above), mid(lo.z, hi.z)]);
    s.positions.insert(
        beside,
        [f64::from(hi.x) + 3.5, f64::from(above), mid(lo.z, hi.z)],
    );
    s.call("m:load", None);
    s.run_ticks(u64::from(REGION_TICKS));
    let inside = |s: &Sim, p: usize| s.players[p].1.iter().any(|t| t.contains(".in."));
    assert!(inside(&s, up), "{:?}", s.players[up].1);
    assert!(!inside(&s, beside), "{:?}", s.players[beside].1);
}

#[test]
fn teleport_to_a_building_lands_on_a_free_floor_cell_inside_it() {
    let c = build_std(&map(
        "fn home() { cat.teleport_to(#home); }
         fn tall() { cat.teleport_to(#tall); }
         fn bed() { cat.teleport_to(#bed); }",
        "<cat ref=\"cat\" name=\"C\" ai={false} invulnerable on:talk={home} on:use={tall}/>
         <cottage id=\"home\"><villager name=\"P\" ai={false} invulnerable at=\"bed\"/></cottage>
         <building id=\"tall\"><floor><room><barrel id=\"bed\" at=\"center\"/></room></floor><floor><room/></floor></building>
         <lever on:use={bed}/>",
    ));
    let mut s = loaded(&c);
    for ev in ["talk", "use"] {
        for h in c.report.handlers.iter().filter(|h| h.event == ev) {
            s.call(&h.function.to_string(), Some(0));
        }
    }
    let tps = teleports(&s);
    assert_eq!(tps.len(), 3, "{tps:?}");
    let boxed = |id: &str| {
        c.report
            .ids
            .iter()
            .find(|(i, _, _)| i == id)
            .map(|(_, lo, hi)| (*lo, *hi))
            .unwrap()
    };
    let block = |p: BlockPos| c.world.block_state(c.world.get_block(p)).clone();
    for (i, (id, at)) in [("home", tps[0]), ("tall", tps[1]), ("tall", tps[2])]
        .into_iter()
        .enumerate()
    {
        let (lo, hi) = boxed(id);
        let b = BlockPos::new(at[0].floor() as i32, at[1] as i32, at[2].floor() as i32);
        assert!(
            (lo.x..=hi.x).contains(&b.x)
                && (lo.y..=hi.y).contains(&b.y)
                && (lo.z..=hi.z).contains(&b.z),
            "teleport {i} to {b} is outside #{id} ({lo} .. {hi})"
        );
        assert!(block(b).is_air(), "feet at {b}: {:?}", block(b).id());
        assert!(block(b.offset(0, 1, 0)).is_air(), "head at {b}");
        assert!(!block(b.offset(0, -1, 0)).is_air(), "floor under {b}");
    }
    // Sent to a prop in a room: the free cell nearest it, not the prop's own cell.
    let (prop, _) = boxed("bed");
    let p = tps[2];
    assert!(p[0].floor() as i32 != prop.x || p[2].floor() as i32 != prop.z);
    assert!(
        (p[0] - f64::from(prop.x)).abs() <= 2.0 && (p[2] - f64::from(prop.z)).abs() <= 2.0,
        "{p:?} near {prop}"
    );
}

#[test]
fn party_any_near_holding_reveals_a_shades_name() {
    let c = build(
        &(map(
            "fn reveal(shade: ref Entity) {
        if party.any(near: shade, within: 10, holding: lens) {
            shade.show_name(\"Agnes\");
        } else {
            shade.show_name(\"Shade\");
        }
    }",
            "<spawner>
            <zombie name=\"Shade\" silent tick={1s} on:tick={reveal}>
                <gray_stained_glass slot=\"head\"/>
            </zombie>
         </spawner>",
        ) + "component lens() { <amethyst_shard name=\"Lens\"/> }\n"),
    );
    assert!(warnings(&c).is_empty(), "{:?}", warnings(&c));
    let mut s = loaded(&c);
    s.run_ticks(u64::from(SPAWNER_TICKS) + 20);
    let m = s.all_tagged("m.e.m.map.area.spawner.zombie")[0];
    assert!(
        s.kinds[m].1.contains("CustomName:\"Shade\""),
        "{}",
        s.kinds[m].1
    );
    // The player (in range: the sim ignores distance) takes the lens in hand.
    s.give(0, "lens", 1);
    s.run_ticks(20);
    assert!(
        s.kinds[m].1.contains("CustomName:\"Agnes\""),
        "{}",
        s.kinds[m].1
    );
    s.inventories[0].clear();
    s.run_ticks(20);
    assert!(
        s.kinds[m].1.contains("CustomName:\"Shade\""),
        "{}",
        s.kinds[m].1
    );
}

#[test]
fn a_name_over_an_invisible_mob_is_a_warning() {
    let c = build(&map(
        "fn named(m: ref Entity) { m.show_name(\"N\"); }",
        "<spawner>
            <zombie name=\"Z\" effects={[effect(\"invisibility\", hidden: true)]} on:spawn={named}>
                <gray_stained_glass slot=\"head\"/>
            </zombie>
         </spawner>",
    ));
    assert!(
        warnings(&c)
            .iter()
            .any(|w| w.contains("invisible, so its name never shows")),
        "{:?}",
        warnings(&c)
    );
}

#[test]
fn a_pub_fn_of_a_component_with_a_placeholder_root_is_called_through_its_ref() {
    // `beacon_lamp` isn't defined: the component's kind is unknown, but its `pub fn` is known.
    let c = build(
        &(map(
            "state lit: int = 0;
    fn go() { beacon.light(); beacon.glimmer(); }",
            "<great ref=\"beacon\"/>
         <lever on:use={go}/>",
        ) + "component great() {
    <beacon_lamp size={3x3}/>
    state burning: bool = false;
    pub fn light() { burning = true; }
}
"),
    );
    // The unknown member is a warning (left out), never dropped silently.
    assert!(
        warnings(&c)
            .iter()
            .any(|w| w.contains("`beacon.glimmer` isn't supported")),
        "{:?}",
        warnings(&c)
    );
    let mut s = loaded(&c);
    let h = c.report.handlers.iter().find(|h| h.event == "use").unwrap();
    s.call(&h.function.to_string(), Some(0));
    assert_eq!(s.score("#m/map/area/beacon.burning", "m.state"), Some(1));
}

#[test]
fn set_max_health_scales_a_boss_with_the_party_size() {
    let c = build(&map(
        "state seen: int = 0;
    state near: int = 0;
    fn go() {
        seen = party.size();
        near = party.near(boss, 24).size();
        boss.set_max_health(40 + 20 * party.size());
        boss.wake();
    }",
        "<zombie ref=\"boss\" name=\"B\" max_health={40} dormant bossbar=\"red\"/>
         <lever on:use={go}/>",
    ));
    assert!(warnings(&c).is_empty(), "{:?}", warnings(&c));
    let mut s = loaded(&c);
    s.join("sam");
    s.join("kim");
    let h = c.report.handlers.iter().find(|h| h.event == "use").unwrap();
    s.call(&h.function.to_string(), Some(0));
    assert_eq!(st(&s, "seen"), Some(3));
    assert_eq!(st(&s, "near"), Some(3), "the sim puts every player near");
    let boss = ent(&s, "boss");
    assert_eq!(s.health[boss], 100.0, "healed to the new maximum");
    assert!(
        s.kinds[boss]
            .1
            .contains("attributes[{id:\"minecraft:max_health\"}].base=100;"),
        "{}",
        s.kinds[boss].1
    );
    // The attribute comes first (the game clamps `Health` to the maximum), and the bar's
    // maximum follows (hundredths).
    let f: Vec<String> = c
        .pack
        .functions()
        .flat_map(|(_, f)| f.lines().to_vec())
        .collect();
    let at = |needle: &str| f.iter().position(|l| l.contains(needle)).unwrap();
    assert!(at("store result entity @s attributes") < at("store result entity @s Health"));
    assert!(
        f.iter()
            .any(|l| l.contains("store result bossbar m:m/map/area/boss max"))
    );
    // Clamped to the attribute's range.
    assert!(
        f.iter()
            .any(|l| l.contains("matches 1025.. run scoreboard players set"))
    );
}

/// The speaker of a dialogue line may be a param of the component: the element it was given there,
/// with its name, from where it is.
#[test]
fn a_param_speaks_as_the_element_it_was_given() {
    let c = build(
        &(map(
            "",
            "<villager ref=\"ann\" name=\"Ann\" ai={false}/><pal ref=\"bo\"/>
         <bell witness={ann}/><bell witness={bo}/><bell/>",
        ) + "component pal() { <villager name=\"Bo\" ai={false}/> }
component bell(witness: ref Entity? = none) {
    <block:bell on:use={ring}/>
    concurrent fn ring() {
        if witness != none { witness: \"Who did that?\"; } else { \"Nobody\": \"...\"; }
    }
}"),
    );
    assert!(warnings(&c).is_empty(), "{:?}", warnings(&c));
    let mut s = loaded(&c);
    let h: Vec<String> = c
        .report
        .handlers
        .iter()
        .map(|h| h.function.to_string())
        .collect();
    assert_eq!(h.len(), 3);
    for f in &h {
        s.call(f, Some(0));
    }
    let said = s.said().join("\n");
    for line in ["Ann: Who did that?", "Bo: Who did that?", "Nobody: ..."] {
        assert!(said.contains(line), "{line}\n{said}");
    }
    // From where Ann is.
    assert!(
        all_functions(&c)
            .contains("execute as @e[tag=m.e.m.map.area.ann,limit=1] at @s run tellraw"),
        "{}",
        all_functions(&c)
    );
}

/// What the error about a check that ended says to write: a copy of a param naming an element is
/// the element, checked once for all the lines.
#[test]
fn a_copy_of_a_param_that_may_be_none_speaks_line_after_line() {
    let c = build(
        &(map(
            "",
            "<villager ref=\"ann\" name=\"Ann\" ai={false}/><pal ref=\"bo\"/>
         <bell witness={ann}/><bell witness={bo}/><bell/>",
        ) + "component pal() { <villager name=\"Bo\" ai={false}/> }
component bell(witness: ref Entity? = none) {
    <block:bell on:use={ring}/>
    state after: int = 0;
    exclusive fn ring() {
        let w = witness;
        if w != none {
            w: \"Who did that?\";
            w: \"Hm.\";
            w.effect(\"glowing\", duration: 1s);
            after += 1;
        }
        let x = witness;
        if x == none { return; }
        wait 1s;
        x: \"Never mind.\";
    }
}"),
    );
    assert!(warnings(&c).is_empty(), "{:?}", warnings(&c));
    let mut s = loaded(&c);
    let h: Vec<String> = c
        .report
        .handlers
        .iter()
        .map(|h| h.function.to_string())
        .collect();
    assert_eq!(h.len(), 3);
    for f in &h {
        s.call(f, Some(0));
        s.run_ticks(200);
    }
    let said = s.said().join("\n");
    for line in [
        "Ann: Who did that?",
        "Ann: Hm.",
        "Ann: Never mind.",
        "Bo: Who did that?",
        "Bo: Hm.",
        "Bo: Never mind.",
    ] {
        assert_eq!(said.matches(line).count(), 1, "{line}\n{said}");
    }
}

fn all_functions(c: &Compiled) -> String {
    c.pack
        .functions()
        .map(|(id, f)| format!("# {id}\n{}\n", f.lines().join("\n")))
        .collect()
}

/// An entity only the game knows (the attacker, one of a spawner's mobs) as the argument of
/// `look_at`, `teleport_to` and `spawn_near`: where it is now.
#[test]
fn an_entity_known_only_at_runtime_is_looked_at_gone_to_and_spawned_by() {
    let c = build(&map(
        "fn hit(z: ref Entity, by: ref Entity?) {
        if by != none {
            z.look_at(by);
            z.teleport_to(by);
            spawn_near(by, <bat name=\"Help\"/>);
        }
        guard.look_at(by?);
    }
    fn born(m: ref Entity) { guard.look_at(m); guard.teleport_to(m); }
    fn greet() { }",
        "<zombie ref=\"z\" name=\"Z\" max_health={20} on:hurt={hit}/>
         <villager ref=\"guard\" name=\"G\" ai={false} invulnerable on:talk={greet}/>
         <wolf ref=\"w\" name=\"W\"/>
         <spawner><husk on:spawn={born}/></spawner>",
    ));
    assert!(warnings(&c).is_empty(), "{:?}", warnings(&c));
    let mut s = loaded(&c);
    let (z, w) = (ent(&s, "z"), ent(&s, "w"));
    let bats = |s: &Sim| s.living("minecraft:bat").len();
    s.run_ticks(u64::from(WATCH_TICKS));
    // Hurt by nobody: nothing to turn to.
    s.health[z] = 15.0;
    s.log.clear();
    s.run_ticks(u64::from(WATCH_TICKS));
    assert_eq!(bats(&s), 0);
    assert!(!s.log.iter().any(|l| l.contains("rotate")), "{:?}", s.log);
    // By the wolf.
    s.attackers.insert(z, super::sim::Who::Entity(w));
    s.health[z] = 10.0;
    s.run_ticks(u64::from(WATCH_TICKS));
    assert_eq!(bats(&s), 1);
    let guard = ent(&s, "guard");
    for (e, line) in [
        (z, "rotate @s facing ~ ~1 ~"),
        (z, "tp @s ~ ~ ~"),
        (guard, "rotate @s facing ~ ~1 ~"),
    ] {
        let n = s.name_of(super::sim::Who::Entity(e));
        assert!(
            s.log.contains(&format!("{n}: {line}")),
            "{n}: {line}\n{:#?}",
            s.log
        );
    }
    // Turned and moved as one entity, at the place of the other.
    let all = all_functions(&c);
    assert!(
        all.contains("at @s as @e[type=minecraft:marker,tag=m.watch.m.map.area.z,limit=1] on vehicle run rotate @s facing ~ ~1 ~"),
        "{all}"
    );
    // The spawner's mob: the guard goes to it, his click box along.
    s.run_ticks(u64::from(SPAWNER_TICKS));
    let click = all
        .lines()
        .filter(|l| {
            l.contains("as @e[tag=m.e.m.map.area.spawner.husk]") && l.ends_with("run tp @s ~ ~ ~")
        })
        .count();
    assert_eq!(click, 2, "{all}");
}

/// A name riding a spawner's invisible mob (docs/SCRIPT.md, "Text displays and riders"): born
/// with it, hidden until the state shows it, and gone as soon as its mob dies, removed by the
/// mob's death handler.
#[test]
fn a_text_display_rides_its_mob_follows_the_state_and_goes_when_it_dies() {
    let c = build(
        &(map(
            "state seen: bool = false;
    fn look(shade: ref Entity) {
        seen = party.any(near: shade, within: 10, holding: lens);
    }
    fn fade(shade: ref Entity) {
        shade.remove_riders();
    }",
            "<spawner>
            <husk name=\"Shade\" silent effects={[effect(\"invisibility\", hidden: true)]}
                  tick={2t} on:tick={look} on:death={fade}>
                <text_display text=\"Agnes\" shown={seen} background={false}/>
            </husk>
         </spawner>",
        ) + "component lens() { <amethyst_shard name=\"Lens\"/> }\n"),
    );
    assert!(warnings(&c).is_empty(), "{:?}", warnings(&c));
    let mut s = loaded(&c);
    s.run_ticks(u64::from(SPAWNER_TICKS) + 4);
    let shade = s.all_tagged("m.e.m.map.area.spawner.husk")[0];
    let name = s.all_tagged("m.e.m.map.area.spawner.husk.text_display");
    assert_eq!(name.len(), 1);
    let name = name[0];
    assert_eq!(s.vehicles[name], Some(shade));
    assert!(
        s.kinds[name].1.contains("text:\"Agnes\""),
        "{}",
        s.kinds[name].1
    );
    assert!(
        s.kinds[name].1.contains("background:0"),
        "{}",
        s.kinds[name].1
    );
    assert!(
        s.kinds[name].1.ends_with("{view_range:0f}"),
        "{}",
        s.kinds[name].1
    );
    // The lens in hand: the name shows; put away, it hides again.
    s.give(0, "lens", 1);
    s.run_ticks(4);
    assert!(
        s.kinds[name].1.ends_with("{view_range:1f}"),
        "{}",
        s.kinds[name].1
    );
    s.inventories[0].clear();
    s.run_ticks(4);
    assert!(
        s.kinds[name].1.ends_with("{view_range:0f}"),
        "{}",
        s.kinds[name].1
    );
    // It dies: its handler removes its name, while it is still dying.
    s.health[shade] = 0.0;
    s.run_ticks(u64::from(WATCH_TICKS));
    assert!(s.entities[shade].1, "still dying");
    assert!(
        s.all_tagged("m.e.m.map.area.spawner.husk.text_display")
            .is_empty()
    );
}

/// Nothing removes a rider on its own (user, 2026-12-10): a mob that dies without a handler
/// saying so leaves its name standing. What the runtime removes itself (here a reactive
/// `{% if %}`'s case going) takes its riders along.
#[test]
fn a_rider_stays_when_its_mob_dies_and_goes_when_its_case_does() {
    let c = build(&map(
        "state calm: bool = false;
    pub fn lift() { calm = true; }",
        "{% if !calm %}
            <spawner respawn={1s}>
                <husk name=\"H\"><text_display text=\"Agnes\"/></husk>
                <husk name=\"H\"><text_display text=\"Hob\"/></husk>
            </spawner>
        {% endif %}",
    ));
    let mut s = loaded(&c);
    let names = |s: &Sim| s.all_tagged("m.rider").len();
    s.run_ticks(u64::from(SPAWNER_TICKS));
    let mobs = s.all_tagged("m.sp.m.map.area.if.case1.spawner");
    assert_eq!(mobs.len(), 2);
    assert_eq!(names(&s), 2);
    // One dies (and is gone 20 ticks later); its name stays where it was.
    s.health[mobs[0]] = 0.0;
    s.run_ticks(20);
    s.entities[mobs[0]].1 = false;
    s.run_ticks(u64::from(SPAWNER_TICKS) * 3);
    assert_eq!(
        names(&s),
        3,
        "the dead one's name, and the two of the living"
    );
    // The case goes: its mobs go, and their names with them; the dead one's stays.
    s.call("m:m/lift", None);
    assert!(s.all_tagged("m.sp.m.map.area.if.case1.spawner").is_empty());
    assert_eq!(names(&s), 1);
}

/// `party.near(x, r).clear_effect(id)`: the hunger a husk's blow gave goes off the players
/// near it, from its own handler (the Lamplighter's shades).
#[test]
fn clear_effect_takes_one_effect_off_the_players_near() {
    let c = build(&map(
        "fn drift(m: ref Entity) { party.near(m, 8).clear_effect(\"hunger\"); }",
        "<spawner><husk name=\"H\" tick={5t} on:tick={drift}/></spawner>",
    ));
    assert!(warnings(&c).is_empty(), "{:?}", warnings(&c));
    let all: String = c
        .pack
        .functions()
        .flat_map(|(_, f)| f.lines().to_vec())
        .collect::<Vec<_>>()
        .join("\n");
    assert!(
        all.contains("at @s run effect clear @a[distance=..8] minecraft:hunger"),
        "{all}"
    );
    let mut s = loaded(&c);
    s.run_ticks(u64::from(SPAWNER_TICKS) + 10);
    assert!(
        s.log
            .iter()
            .any(|l| l.contains("effect clear @a[distance=..8] minecraft:hunger")),
        "{:?}",
        s.log
    );
}

/// `@e` doesn't find a dying mob (health 0), as in the game (minecraft-tech.md §21), while its
/// watch marker's `on vehicle` still reaches it: its death handler plays where it fell, but a
/// function naming it through a selector finds nothing.
#[test]
fn a_dying_mob_is_not_found_by_a_selector_but_its_handler_reaches_it() {
    let c = build(&map(
        "state fell: int = 0;
    pub fn poke() { particles(still, \"flame\", count: 2); }
    fn died(m: ref Entity) {
        fell += 1;
        particles(m, \"soul\", count: 4);
    }",
        "<zombie name=\"Watched\" on:death={died}/>
         <zombie ref=\"still\" name=\"Still\"/>",
    ));
    let mut s = loaded(&c);
    let watched = s
        .tagged("m.e.m.map.area.zombie")
        .expect("the watched zombie");
    let still = s.tagged("m.e.m.map.area.still").expect("the other zombie");
    let lines = |s: &Sim, what: &str| s.log.iter().filter(|l| l.contains(what)).count();
    s.call("m:m/poke", None);
    assert_eq!(lines(&s, "particle minecraft:flame"), 1, "found alive");
    // Both die; both stay in the world for a while.
    s.health[watched] = 0.0;
    s.health[still] = 0.0;
    s.call("m:m/poke", None);
    assert_eq!(
        lines(&s, "particle minecraft:flame"),
        1,
        "a dying mob isn't found"
    );
    s.run_ticks(u64::from(WATCH_TICKS));
    assert_eq!(st(&s, "fell"), Some(1), "its death was noticed");
    assert_eq!(
        lines(&s, "particle minecraft:soul"),
        1,
        "its handler reached it: {:?}",
        s.log
    );
}

/// A name over a mob of the initial world, and a sign in the air: written into the world
/// file, the rider with its vehicle; the free one lifted to about eye height.
#[test]
fn text_displays_in_the_world_file() {
    let c = build(&map(
        "",
        "<cow name=\"Daisy\" ai={false}>
            <text_display text=\"Daisy\" billboard=\"vertical\" scale={2}/>
         </cow>
         <text_display text=\"Mind the cow\"/>",
    ));
    assert!(warnings(&c).is_empty(), "{:?}", warnings(&c));
    let cow = named(&c, "Daisy");
    assert_eq!(cow.passengers.len(), 1);
    let rider = &cow.passengers[0];
    assert_eq!(rider.id, "minecraft:text_display");
    assert!(
        rider.tags.contains(&"m.rider".to_string()),
        "{:?}",
        rider.tags
    );
    let look = rider.text.as_ref().expect("a text display");
    assert_eq!(look.billboard, "vertical");
    assert_eq!(look.scale, Some(2.0));
    let sign = entities(&c)
        .into_iter()
        .find(|e| e.id == "minecraft:text_display")
        .expect("the sign in the air");
    // 1.5 above the floor of the cell layout gave it (whole numbers: the ground is blocks).
    assert_eq!(sign.pos[1] - sign.pos[1].floor(), 0.5, "{:?}", sign.pos);
}
