//! Reactive entities, trades, `give` and the `share="one"` rule, run in the test
//! interpreter ([`super::sim`]).

use super::sim::Sim;
use crate::check::check_str;
use crate::compile::{Compiled, compile};
use crate::syntax::diag::Severity;

fn build(src: &str) -> Compiled {
    let checked = check_str(src);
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

/// The messages of a build that must fail.
fn build_errors(src: &str) -> Vec<String> {
    let checked = check_str(src);
    assert_eq!(
        checked.errors(),
        0,
        "{}",
        checked.program.render_diagnostics()
    );
    match compile(&checked, 0) {
        Ok(_) => panic!("the build should fail"),
        Err(d) => d
            .iter()
            .filter(|d| d.is_error())
            .map(|d| d.render(&checked.program.sources))
            .collect(),
    }
}

fn warnings(c: &Compiled) -> Vec<String> {
    c.diagnostics
        .iter()
        .filter(|d| d.severity == Severity::Warning)
        .map(|d| d.message.clone())
        .collect()
}

/// The compiled map loaded in the interpreter with one player online, and the world's
/// entities that reactive `{% if %}`s change (they carry a `.case.` tag) in it.
fn loaded(c: &Compiled) -> Sim {
    let mut s = Sim::new(&c.pack);
    for (_, ch) in c.world.chunks() {
        for e in ch.entities() {
            if e.tags.iter().any(|t| t.contains(".case.")) {
                s.add_entity(&e.id, &e.tags, e.custom_name.as_deref().unwrap_or(""));
            }
        }
    }
    s.join("alex");
    s.call("m:load", None);
    s
}

/// Runs the lever's handler as the player.
fn use_lever(c: &Compiled, s: &mut Sim) {
    let h = c
        .report
        .handlers
        .iter()
        .find(|h| h.event == "use")
        .expect("a use handler");
    s.call(&h.function.to_string(), Some(0));
}

fn named(s: &Sim, ty: &str, name: &str) -> usize {
    s.living(ty)
        .iter()
        .filter(|d| d.contains(&format!("\"{name}\"")) || **d == name)
        .count()
}

fn all_lines(c: &Compiled) -> Vec<String> {
    c.pack
        .functions()
        .flat_map(|(_, f)| f.lines().to_vec())
        .collect()
}

const PIP: &str = "component m() {
    <map title=\"T\">
        <quest id=\"q\" title=\"Q\"><step key=\"a\">\"A.\"</step></quest>
        <area length={20}>
            <lever on:use={go}/>
            {% if #q.started %}
            <cat name=\"Kit\" ai={false} invulnerable on:talk={pet}/>
            {% else %}
            <wolf name=\"Rex\"/>
            {% endif %}
        </area>
    </map>
    state petted: int = 0;
    fn go() { #q.start(); }
    fn pet() { petted += 1; }
}
";

#[test]
fn starting_a_quest_brings_the_entities_of_the_case_it_turns_on() {
    let c = build(PIP);
    assert!(warnings(&c).is_empty(), "{:?}", warnings(&c));
    // The initial world has the wolf (tagged with its switch), not the cat or its click box.
    let world: Vec<(String, Vec<String>)> = c
        .world
        .chunks()
        .flat_map(|(_, ch)| ch.entities().iter())
        .map(|e| (e.id.clone(), e.tags.clone()))
        .collect();
    assert!(
        world
            .iter()
            .any(|(id, t)| id == "minecraft:wolf" && t.iter().any(|t| t.starts_with("m.case."))),
        "{world:?}"
    );
    assert!(!world.iter().any(|(id, _)| id == "minecraft:cat"));
    // Only the lever's click box.
    assert_eq!(
        world
            .iter()
            .filter(|(id, _)| id == "minecraft:interaction")
            .count(),
        1
    );
    let mut s = loaded(&c);
    assert_eq!(named(&s, "minecraft:wolf", "Rex"), 1);
    assert_eq!(named(&s, "minecraft:cat", "Kit"), 0);
    use_lever(&c, &mut s);
    assert_eq!(named(&s, "minecraft:cat", "Kit"), 1);
    assert_eq!(named(&s, "minecraft:wolf", "Rex"), 0);
    // The cat's click box came with it (the lever's isn't in the interpreter).
    assert_eq!(s.living("minecraft:interaction").len(), 1);
    // Starting again changes nothing (no second cat).
    use_lever(&c, &mut s);
    assert_eq!(named(&s, "minecraft:cat", "Kit"), 1);
    // The cat is clickable: its click function runs `pet`.
    let click = c
        .report
        .handlers
        .iter()
        .find(|h| h.event == "talk")
        .expect("the cat's talk handler");
    s.call(&click.function.to_string(), Some(0));
    assert_eq!(s.score("#m.petted", "m.state"), Some(1));
    // Reloading keeps the case (and summons nothing twice).
    s.call("m:load", None);
    assert_eq!(named(&s, "minecraft:cat", "Kit"), 1);
}

#[test]
fn state_toggles_entities_back_and_forth() {
    let c = build(
        "component m() {
    <map title=\"T\">
        <area length={20}>
            <lever on:use={go}/>
            {% if lit %}<cat name=\"Kit\"/>{% endif %}
        </area>
    </map>
    state lit: bool = false;
    fn go() { lit = !lit; }
}
",
    );
    let mut s = loaded(&c);
    assert_eq!(named(&s, "minecraft:cat", "Kit"), 0);
    for round in 0..3 {
        use_lever(&c, &mut s);
        assert_eq!(named(&s, "minecraft:cat", "Kit"), 1, "round {round}");
        use_lever(&c, &mut s);
        assert_eq!(named(&s, "minecraft:cat", "Kit"), 0, "round {round}");
    }
    // Every update is guarded by the chunk being loaded.
    let lines = all_lines(&c);
    assert!(
        lines.iter().any(
            |l| l.starts_with("execute in minecraft:overworld if loaded ")
                && l.ends_with("/if.apply")
        ),
        "{lines:#?}"
    );
}

#[test]
fn nested_switches_need_both_cases() {
    let c = build(
        "component m() {
    <map title=\"T\">
        <area length={20}>
            <lever on:use={go}/>
            <lever on:use={flip}/>
            {% if a %}
                <wolf name=\"Outer\"/>
                {% if b %}<cat name=\"Inner\"/>{% endif %}
            {% endif %}
        </area>
    </map>
    state a: bool = false;
    state b: bool = false;
    fn go() { a = !a; }
    fn flip() { b = !b; }
}
",
    );
    let go = c.report.handlers[0].function.to_string();
    let flip = c.report.handlers[1].function.to_string();
    let mut s = loaded(&c);
    s.call(&flip, Some(0)); // b, but not a: nothing yet
    assert_eq!(named(&s, "minecraft:cat", "Inner"), 0);
    s.call(&go, Some(0)); // a and b
    assert_eq!(named(&s, "minecraft:wolf", "Outer"), 1);
    assert_eq!(named(&s, "minecraft:cat", "Inner"), 1);
    s.call(&flip, Some(0)); // a, not b
    assert_eq!(named(&s, "minecraft:cat", "Inner"), 0);
    assert_eq!(named(&s, "minecraft:wolf", "Outer"), 1);
    s.call(&flip, Some(0)); // a and b again
    s.call(&go, Some(0)); // b only: the outer case takes the inner cat away too
    assert_eq!(named(&s, "minecraft:wolf", "Outer"), 0);
    assert_eq!(named(&s, "minecraft:cat", "Inner"), 0);
}

#[test]
fn blocks_in_a_reactive_if_warn_that_they_keep_their_look() {
    let c = build(
        "component m() {
    <map title=\"T\">
        <area length={20}>
            <lever on:use={go}/>
            {% if lit %}<cobweb/>{% endif %}
        </area>
    </map>
    state lit: bool = false;
    fn go() { lit = true; }
}
",
    );
    let w = warnings(&c);
    assert!(
        w.iter()
            .any(|m| m == "not yet: blocks in a reactive `{% if %}` keep their initial look"),
        "{w:?}"
    );
    // Nothing changes at runtime, and nothing breaks.
    let mut s = loaded(&c);
    use_lever(&c, &mut s);
    assert_eq!(s.score("#m.lit", "m.state"), Some(1));
}

#[test]
fn every_case_is_placed_where_layout_reserved_room() {
    let c = build(PIP);
    let checked = check_str(PIP);
    let exp = crate::expand::expand_map(&checked, 0);
    let root = exp.root.unwrap();
    let initial = crate::reactive::Initial::new(&root);
    let builds = crate::build::run(&checked, exp.bags, &root, &initial);
    let ground = crate::layout::ground::FlatGround;
    let layout = crate::layout::layout(&root, &builds, &initial, &ground, 0).unwrap();
    let sw = crate::switches::Switches::new(&layout, &builds, &initial, 0);
    assert_eq!(sw.list.len(), 1);
    // The initial case (the wolf) where the layout put it.
    let wolf = layout
        .leaves()
        .into_iter()
        .find(|p| p.path.to_string().ends_with("/wolf"))
        .expect("the wolf");
    let e = &sw.entities[&wolf.path];
    assert!(e.initial);
    assert_eq!((e.min, e.turn), (wolf.min, wolf.turn));
    // The other case's cat in the same reserved room.
    let (cat_path, cat) = sw
        .entities
        .iter()
        .find(|(p, _)| p.to_string().ends_with("/cat"))
        .expect("the cat");
    assert!(!cat.initial);
    let room = layout.root.find(&sw.list[0].inst.path).expect("the switch");
    assert!(room.contains_xz(cat.min.x, cat.min.z), "{cat_path}");
    assert_eq!(cat.min.y, wolf.min.y);
    let _ = c;
}

#[test]
fn a_trading_villager_has_offers_and_no_click_box() {
    let c = build(
        "component oil() { <honey_bottle name=\"Oil\"/> }
component m() {
    <map title=\"T\">
        <area length={20}>
            <villager name=\"Bram\" profession=\"weaponsmith\" ai={false} invulnerable on:talk={hi}>
                <trade><emerald count={2} slot=\"cost\"/><iron_sword slot=\"result\"/></trade>
                <trade><oil count={3} slot=\"cost\"/><emerald slot=\"cost2\"/><oil slot=\"result\"/></trade>
            </villager>
        </area>
    </map>
    state said: int = 0;
    fn hi() { said += 1; }
}
",
    );
    assert!(warnings(&c).is_empty(), "{:?}", warnings(&c));
    assert!(c.report.interactions.is_empty(), "no box over a trader");
    let v = c
        .world
        .chunks()
        .flat_map(|(_, ch)| ch.entities().iter())
        .find(|e| e.id == "minecraft:villager")
        .expect("Bram");
    // Clicked directly: the advancement's tag is on the villager.
    let tag = &v.tags[v.tags.len() - 1];
    assert!(tag.starts_with("m.use."), "{:?}", v.tags);
    assert_eq!(v.offers.len(), 2);
    let nbt = crate::nbt::Tag::Compound(crate::version::chunk::entity_nbt(v)).to_snbt();
    for want in [
        "Offers:{Recipes:[{buy:{id:\"minecraft:emerald\",count:2},sell:{id:\"minecraft:iron_sword\",count:1},uses:0,maxUses:2147483647,rewardExp:0b,xp:0,priceMultiplier:0f,specialPrice:0,demand:0}",
        // An item component costs its identity only; it is sold with its name.
        "{buy:{id:\"minecraft:honey_bottle\",count:3,components:{\"minecraft:custom_data\":{rml:{item:\"oil\"}}}},buyB:{id:\"minecraft:emerald\",count:1},sell:{id:\"minecraft:honey_bottle\",count:1,components:{\"minecraft:custom_name\":\"Oil\",\"minecraft:custom_data\":{rml:{item:\"oil\"}}}}",
        "VillagerData:{type:\"minecraft:plains\",profession:\"minecraft:weaponsmith\",level:1}",
        "Xp:1",
    ] {
        assert!(nbt.contains(want), "{want}\nin {nbt}");
    }
    // The click still runs the handler.
    let mut s = Sim::new(&c.pack);
    s.join("alex");
    s.call("m:load", None);
    s.call(&c.report.handlers[0].function.to_string(), Some(0));
    assert_eq!(s.score("#m.said", "m.state"), Some(1));
}

#[test]
fn an_unknown_profession_warns_and_has_none() {
    let c = build(
        "component m() {
    <map title=\"T\">
        <area length={20}>
            <villager profession=\"wizard\" ai={false}>
                <trade><emerald slot=\"cost\"/><bread slot=\"result\"/></trade>
            </villager>
        </area>
    </map>
}
",
    );
    let w = warnings(&c);
    assert!(
        w.iter()
            .any(|m| m == "`wizard` isn't a villager profession; this villager has none"),
        "{w:?}"
    );
}

const GEM: &str =
    "component gem(n: int = 1) { <emerald name=\"Gem {n}\"><lore>\"Shiny.\"</lore></emerald> }\n";

#[test]
fn give_takes_an_item_type_or_an_element_built_at_compile_time() {
    let c = build(&format!(
        "component m() {{
    <map title=\"T\">
        <area length={{20}}><lever on:use={{go}}/></area>
    </map>
    fn go() {{
        player.give(gem);
        party.give(emerald, 3);
        player.give(<gem n={{2}} count={{2}}/>, 3);
    }}
}}
{GEM}"
    ));
    assert!(warnings(&c).is_empty(), "{:?}", warnings(&c));
    let lines = all_lines(&c);
    for want in [
        "give @s[type=minecraft:player] minecraft:emerald[minecraft:custom_name=\"Gem 1\",minecraft:lore=[\"Shiny.\"],minecraft:custom_data={rml:{item:\"gem\"}}] 1",
        "give @a minecraft:emerald 3",
        // Three of a stack of two.
        "give @s[type=minecraft:player] minecraft:emerald[minecraft:custom_name=\"Gem 2\",minecraft:lore=[\"Shiny.\"],minecraft:custom_data={rml:{item:\"gem\"}}] 6",
    ] {
        assert!(lines.iter().any(|l| l == want), "{want}\n{lines:#?}");
    }
    let mut s = Sim::new(&c.pack);
    s.join("alex");
    s.join("sam");
    s.call("m:load", None);
    s.call(&c.report.handlers[0].function.to_string(), Some(0));
    assert_eq!(s.count(0, "gem"), 7);
    assert_eq!(s.count(1, "gem"), 0);
    assert_eq!(
        (
            s.count(0, "minecraft:emerald"),
            s.count(1, "minecraft:emerald")
        ),
        (3, 3)
    );
}

#[test]
fn give_rejects_an_element_with_params_known_only_at_runtime() {
    let errs = build_errors(&format!(
        "component m() {{
    <map title=\"T\">
        <area length={{20}}><lever on:use={{go}}/></area>
    </map>
    state k: int = 2;
    fn go() {{
        player.give(<gem n={{k}}/>);
    }}
}}
{GEM}"
    ));
    assert!(
        errs.iter().any(|e| e.contains(
            "an item given by a script is built at compile time, but its `n` depends on runtime state"
        )),
        "{errs:#?}"
    );
}

#[test]
fn share_one_on_a_quest_that_completes_by_itself_is_an_error() {
    let errs = build_errors(&format!(
        "component m() {{
    <map title=\"T\">
        <quest id=\"q\" title=\"Q\" active>
            <step key=\"a\" done={{party.count(gem) >= 2}}>\"Find two gems.\"</step>
            <reward><gem share=\"one\"/></reward>
        </quest>
        <area length={{20}}/>
    </map>
}}
{GEM}"
    ));
    assert_eq!(errs.len(), 1, "{errs:#?}");
    let e = &errs[0];
    assert!(
        e.contains("`share=\"one\"` needs a player who completed the quest, but this quest can complete by itself"),
        "{e}"
    );
    assert!(e.contains("share=\"each\""), "{e}");
    assert!(
        e.contains("<gem share=\"one\"/>"),
        "points at the reward: {e}"
    );
}

#[test]
fn has_and_take_reject_an_item_element() {
    let checked = check_str(&format!(
        "component m() {{
    <map title=\"T\"><area length={{20}}><lever on:use={{go}}/></area></map>
    fn go() {{
        if player.take(<gem n={{2}}/>) {{ }}
    }}
}}
{GEM}"
    ));
    let out = checked.program.render_diagnostics();
    assert_eq!(checked.errors(), 1, "{out}");
    assert!(
        out.contains("items are matched by identity, so `has`, `count`, `holds` and `take` take an item type: its bare name (`gem`)"),
        "{out}"
    );
}

/// `tests/maps/reactive_probe.rml` with the steps the smoke test runs (docs/SCRIPT.md,
/// "Testing"): `begin`, `toggle` three times, `gifts`.
#[test]
fn reactive_probe_runs_like_the_smoke_test_expects() {
    let path =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/maps/reactive_probe.rml");
    let checked = crate::check::check_path(&path);
    let c = compile(&checked, 42).unwrap_or_else(|d| panic!("{d:?}"));
    assert!(c.diagnostics.is_empty(), "{:?}", c.diagnostics);
    let mut s = Sim::new(&c.pack);
    for (_, ch) in c.world.chunks() {
        for e in ch.entities() {
            if e.tags.iter().any(|t| t.contains(".case.")) {
                s.add_entity(&e.id, &e.tags, e.custom_name.as_deref().unwrap_or(""));
            }
        }
    }
    // As on the server's console: nobody online.
    s.call("reactive_probe:load", None);
    s.call("reactive_probe:reactive_probe/begin", None);
    for _ in 0..3 {
        s.call("reactive_probe:reactive_probe/toggle", None);
    }
    s.call("reactive_probe:reactive_probe/gifts", None);
    assert_eq!(named(&s, "minecraft:cat", "Probe Cat"), 1);
    assert_eq!(named(&s, "minecraft:wolf", "Probe Wolf"), 0);
    assert_eq!(named(&s, "minecraft:fox", "Probe Fox"), 1);
    let boxes = s.living("minecraft:interaction");
    assert_eq!(boxes.len(), 1, "the cat's click box");
    assert!(boxes[0].contains("reactive_probe.case.reactive_probe.map.area.if\""));
    assert_eq!(
        s.score("#reactive_probe/map/area/if.shown", "reactive_probe.state"),
        Some(0)
    );
    assert_eq!(
        s.score("#reactive_probe.gave", "reactive_probe.state"),
        Some(1)
    );
    // The trader the smoke test reads the offers of.
    let v = c
        .world
        .chunks()
        .flat_map(|(_, ch)| ch.entities().iter())
        .find(|e| e.custom_name.as_deref() == Some("Trader"))
        .expect("the trader");
    assert!(
        v.tags
            .contains(&"reactive_probe.use.reactive_probe.map.area.villager".to_string())
    );
    let nbt = crate::nbt::Tag::Compound(crate::version::chunk::entity_nbt(v)).to_snbt();
    assert!(nbt.contains("profession:\"minecraft:toolsmith\""), "{nbt}");
}

#[test]
fn lamplighter_biscuit_appears_once_pip_asks() {
    let path =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("examples/lamplighter/map.rml");
    let checked = crate::check::check_path(&path);
    let c = compile(&checked, 0).unwrap_or_else(|d| panic!("{d:?}"));
    let mut s = Sim::new(&c.pack);
    s.join("alex");
    s.call("last_lamplighter:load", None);
    let cats = |s: &Sim| named(s, "minecraft:cat", "Biscuit");
    assert_eq!(cats(&s), 0, "no cat before Pip asks");
    let pip = c
        .report
        .handlers
        .iter()
        .find(|h| h.element.to_string().ends_with("/pip/pip"))
        .expect("Pip's talk");
    s.call(&pip.function.to_string(), Some(0));
    // Pip's two lines take a few seconds; then the quest starts and the cat appears.
    for _ in 0..600 {
        if cats(&s) > 0 {
            break;
        }
        s.run_ticks(1);
    }
    assert_eq!(cats(&s), 1);
    // Found, Biscuit bolts home: onto a free floor cell inside Pip's house (play-test: he sat
    // on the road outside Emberwick).
    let found = c
        .report
        .handlers
        .iter()
        .find(|h| h.element.to_string().ends_with("/lost_cat/if/case1/cat") && h.event == "talk")
        .expect("the cat's talk");
    s.call(&found.function.to_string(), Some(0));
    s.run_ticks(40);
    let to: Vec<f64> = s
        .log
        .iter()
        .rev()
        .find(|l| l.contains(": tp @s "))
        .expect("the cat teleports")
        .rsplit(' ')
        .take(3)
        .map(|n| n.parse().unwrap())
        .collect();
    let at = crate::world::BlockPos::new(to[2].floor() as i32, to[1] as i32, to[0].floor() as i32);
    let (_, lo, hi) = c
        .report
        .ids
        .iter()
        .find(|(id, _, _)| id == "pips_house")
        .expect("Pip's house");
    assert!(
        (lo.x..=hi.x).contains(&at.x)
            && (lo.y..=hi.y).contains(&at.y)
            && (lo.z..=hi.z).contains(&at.z),
        "{at} is not inside Pip's house ({lo} .. {hi})"
    );
    let block = |p: crate::world::BlockPos| c.world.block_state(c.world.get_block(p)).clone();
    assert!(
        block(at).is_air() && block(at.offset(0, 1, 0)).is_air(),
        "{at} is free"
    );
    assert!(!block(at.offset(0, -1, 0)).is_air(), "{at} has a floor");
    // Bram trades (no click box over him) and still talks.
    let bram = c
        .world
        .chunks()
        .flat_map(|(_, ch)| ch.entities().iter())
        .find(|e| e.custom_name.as_deref() == Some("Bram"))
        .expect("Bram");
    assert_eq!(bram.offers.len(), 4);
    // Food for the road: Bram and the tavern's cook sell it.
    let nell = c
        .world
        .chunks()
        .flat_map(|(_, ch)| ch.entities().iter())
        .find(|e| e.custom_name.as_deref() == Some("Nell"))
        .expect("Nell");
    assert_eq!(nell.offers.len(), 3);
    assert!(
        c.report
            .handlers
            .iter()
            .any(|h| h.element.to_string().ends_with("/bram/bram")),
        "Bram's talk handler"
    );
    assert!(
        !c.report
            .interactions
            .iter()
            .any(|(p, _, _)| p.ends_with("/bram/bram")),
        "no click box over a trader"
    );
}
