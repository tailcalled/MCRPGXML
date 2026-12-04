//! Reactive entities, trades, `give` and the `share="one"` rule, run in the test
//! interpreter ([`super::sim`]).

use super::entities::REGION_TICKS;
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
            if e.tags
                .iter()
                .any(|t| t.contains(".case.") || t.contains(".swap."))
            {
                s.add_entity(&e.id, &e.tags, &e.name_plain().unwrap_or_default());
            }
        }
    }
    s.join("alex");
    s.call(&format!("{}:load", c.report.namespace), None);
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

const PIP: &str = "import \"std/quests.rml\";
component m() {
    <map title=\"T\">
        <quest id=\"q\" title=\"Q\"><step ref=\"a\">\"A.\"</step></quest>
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
    // No click box: the lever is pulled itself, and the cat isn't there yet.
    assert_eq!(
        world
            .iter()
            .filter(|(id, _)| id == "minecraft:interaction")
            .count(),
        0
    );
    let mut s = loaded(&c);
    assert_eq!(named(&s, "minecraft:wolf", "Rex"), 1);
    assert_eq!(named(&s, "minecraft:cat", "Kit"), 0);
    use_lever(&c, &mut s);
    assert_eq!(named(&s, "minecraft:cat", "Kit"), 1);
    assert_eq!(named(&s, "minecraft:wolf", "Rex"), 0);
    // The cat's click box came with it (the lever has none).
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

const COBWEB: &str = "component m() {
    <map title=\"T\">
        <area length={20}>
            <lever on:use={go}/>
            {% if lit %}<cobweb/>{% endif %}
        </area>
    </map>
    state lit: bool = false;
    fn go() { lit = !lit; }
}
";

/// The `place template` commands the sim ran (template ids), and clears the log.
fn placed(s: &mut Sim) -> Vec<String> {
    let out = s
        .log
        .iter()
        .filter_map(|l| l.split_once("place template ").map(|(_, r)| r))
        .map(|r| r.split(' ').next().unwrap_or("").to_string())
        .collect();
    s.log.clear();
    out
}

/// The template ids of variant `v` of the swap at `path`.
fn templates_of(c: &Compiled, path_end: &str, v: usize) -> Vec<String> {
    let names = super::names::Names::new(&c.report.namespace);
    let s = c
        .swaps
        .iter()
        .find(|s| s.path.to_string().ends_with(path_end))
        .unwrap_or_else(|| panic!("no swap at {path_end}"));
    s.pieces()
        .iter()
        .map(|p| super::reactive::template_id(&names, s, s.result_of[v], p).to_string())
        .collect()
}

#[test]
fn blocks_in_a_reactive_if_swap_when_the_state_changes() {
    let c = build(COBWEB);
    assert!(warnings(&c).is_empty(), "{:?}", warnings(&c));
    // One block, one chunk: two templates (with and without the cobweb).
    assert_eq!(c.swaps.len(), 1);
    let sw = &c.swaps[0];
    assert_eq!(
        (sw.variants, sw.initial, sw.result_of.clone()),
        (2, 1, vec![0, 1])
    );
    assert_eq!(sw.positions.len(), 1);
    assert_eq!(sw.results[0][0].state.id(), "minecraft:cobweb");
    assert_eq!(sw.results[1][0].state.id(), "minecraft:air");
    assert_eq!(c.pack.structures().count(), 2);
    // The initial world has no cobweb, and a marker in its chunk.
    assert_ne!(
        c.world.block_state(c.world.get_block(sw.positions[0])).id(),
        "minecraft:cobweb"
    );
    let mut s = loaded(&c);
    assert!(placed(&mut s).is_empty(), "nothing changes on load");
    use_lever(&c, &mut s);
    assert_eq!(placed(&mut s), templates_of(&c, "/if", 0));
    assert_eq!(s.score("#m/map/area/if.bpending", "m.state"), Some(0));
    // Back again; and a state change that keeps the case places nothing.
    use_lever(&c, &mut s);
    assert_eq!(placed(&mut s), templates_of(&c, "/if", 1));
    s.call("m:m/map/area/if.update", None);
    assert!(placed(&mut s).is_empty());
}

const MOOD_LAMP: &str = "enum Mood { calm, grim, wild }
component lamp(mood: Mood = Mood.calm) -> Prop {
    fn build(box: Box) {
        box.set(0, 0, 0, if mood == Mood.calm { \"stone\" } else if mood == Mood.grim { \"basalt\" } else { \"magma_block\" });
    }
}
component m() {
    <map title=\"T\">
        <area length={20}>
            <lever on:use={go}/>
            <lamp mood={feel}/>
        </area>
    </map>
    state feel: Mood = Mood.grim;
    fn go() {
        if feel == Mood.calm { feel = Mood.grim; } else if feel == Mood.grim { feel = Mood.wild; } else { feel = Mood.calm; }
    }
}
";

#[test]
fn a_build_reading_an_enum_swaps_through_every_value() {
    let c = build(MOOD_LAMP);
    assert!(warnings(&c).is_empty(), "{:?}", warnings(&c));
    assert_eq!(c.swaps.len(), 1);
    let sw = &c.swaps[0];
    // One variant per value of `Mood`, in declaration order; grim initially.
    assert_eq!((sw.variants, sw.initial), (3, 1));
    let mut s = loaded(&c);
    assert!(placed(&mut s).is_empty(), "nothing changes on load");
    use_lever(&c, &mut s); // wild
    assert_eq!(placed(&mut s), templates_of(&c, "/lamp", 2));
    use_lever(&c, &mut s); // calm
    assert_eq!(placed(&mut s), templates_of(&c, "/lamp", 0));
    use_lever(&c, &mut s); // grim again
    assert_eq!(placed(&mut s), templates_of(&c, "/lamp", 1));
}

#[test]
fn a_chunk_that_isnt_loaded_changes_when_it_loads() {
    let c = build(COBWEB);
    // Loaded without the marker: its chunk isn't loaded.
    let mut s = Sim::new(&c.pack);
    s.join("alex");
    s.call("m:load", None);
    use_lever(&c, &mut s);
    assert!(placed(&mut s).is_empty());
    assert_eq!(s.score("#m/map/area/if.bpending", "m.state"), Some(1));
    s.run_ticks(45);
    assert!(placed(&mut s).is_empty(), "still not loaded");
    // The chunk loads: the next retry places its template, once.
    for (_, ch) in c.world.chunks() {
        for e in ch.entities() {
            if e.tags.iter().any(|t| t.contains(".swap.")) {
                s.add_entity(&e.id, &e.tags, "");
            }
        }
    }
    s.run_ticks(25);
    assert_eq!(placed(&mut s), templates_of(&c, "/if", 0));
    assert_eq!(s.score("#m/map/area/if.bpending", "m.state"), Some(0));
    s.run_ticks(45);
    assert!(placed(&mut s).is_empty(), "no retries once applied");
}

/// Every block (and block entity) where two worlds differ.
fn world_diff(a: &crate::world::World, b: &crate::world::World) -> Vec<String> {
    use std::collections::BTreeSet;
    let mut chunks: BTreeSet<(i32, i32, usize)> = BTreeSet::new();
    for w in [a, b] {
        for (cp, ch) in w.chunks() {
            for (si, sec) in ch.sections().iter().enumerate() {
                if sec.is_some() {
                    chunks.insert((cp.x, cp.z, si));
                }
            }
        }
    }
    let mut out = Vec::new();
    for (cx, cz, si) in chunks {
        let y0 = a.min_y() + 16 * si as i32;
        for y in y0..y0 + 16 {
            for z in cz * 16..cz * 16 + 16 {
                for x in cx * 16..cx * 16 + 16 {
                    let p = crate::world::BlockPos::new(x, y, z);
                    let (sa, sb) = (a.block_state(a.get_block(p)), b.block_state(b.get_block(p)));
                    if sa != sb || a.get_block_entity(p) != b.get_block_entity(p) {
                        out.push(format!("{p}: {sa} vs {sb}"));
                    }
                }
            }
        }
    }
    out
}

#[test]
fn placing_a_variants_templates_gives_that_variants_world() {
    // The tiny map with the lamp unlit (the gloomy garden has its cobweb) and lit: applying
    // the lit variant's cells to the unlit world gives the lit world, block for block.
    let tiny = std::fs::read_to_string(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("examples/tiny/map.rml"),
    )
    .unwrap();
    let flat = |src: &str| {
        let checked = check_str(src);
        assert_eq!(checked.errors(), 0);
        crate::compile::compile_flat(&checked, 3).unwrap_or_else(|_| panic!("build failed"))
    };
    let unlit = flat(&tiny);
    let lit_src = tiny.replace(
        "state lamp_lit: bool = false;",
        "state lamp_lit: bool = true;",
    );
    assert_ne!(lit_src, tiny);
    let lit = flat(&lit_src);
    assert_eq!(unlit.swaps.len(), 2, "the cobweb and the lamp");
    let mut world = unlit.world.clone();
    for s in &unlit.swaps {
        let target = lit
            .swaps
            .iter()
            .find(|t| t.path == s.path)
            .expect("the same unit")
            .initial;
        assert_ne!(target, s.initial);
        let r = s.result_of[target];
        for (i, p) in s.positions.iter().enumerate() {
            let c = &s.results[r][i];
            let id = world.block(&c.state);
            world.set_block(*p, id).unwrap();
            if let Some(be) = &c.entity {
                world.set_block_entity(*p, be.clone()).unwrap();
            }
        }
    }
    let d = world_diff(&world, &lit.world);
    assert!(
        d.is_empty(),
        "{} differences: {:?}",
        d.len(),
        &d[..d.len().min(10)]
    );
    // And the swaps of either world are each other's reverse.
    assert!(!world_diff(&unlit.world, &lit.world).is_empty());
}

#[test]
fn every_case_is_placed_where_layout_reserved_room() {
    let c = build(PIP);
    let checked = check_str(PIP);
    let mut exp = crate::expand::expand_map(&checked, 0);
    let root = exp.root.unwrap();
    let initial = crate::reactive::Initial::new(&root);
    let builds = crate::build::run(&checked, &mut exp.builder, &root, &initial);
    let ground = crate::layout::ground::FlatGround;
    let layout = crate::layout::layout(&root, &builds, &initial, &ground, 0).unwrap();
    let sw = crate::switches::Switches::new(&layout, &builds, &initial);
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
        "{buy:{id:\"minecraft:honey_bottle\",count:3,components:{\"minecraft:custom_data\":{rml:{item:\"oil\"}}}},buyB:{id:\"minecraft:emerald\",count:1},sell:{id:\"minecraft:honey_bottle\",count:1,components:{\"minecraft:item_name\":\"Oil\",\"minecraft:custom_data\":{rml:{item:\"oil\"}}}}",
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
        "give @s[type=minecraft:player] minecraft:emerald[minecraft:item_name=\"Gem 1\",minecraft:lore=[\"Shiny.\"],minecraft:custom_data={rml:{item:\"gem\"}}] 1",
        "give @a minecraft:emerald 3",
        // Three of a stack of two.
        "give @s[type=minecraft:player] minecraft:emerald[minecraft:item_name=\"Gem 2\",minecraft:lore=[\"Shiny.\"],minecraft:custom_data={rml:{item:\"gem\"}}] 6",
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
            "`<emerald>`'s `name` can't change once its stack is made; this value depends on runtime state: state `k` of m"
        )),
        "{errs:#?}"
    );
}

/// Revision 3 of the quests proposal dropped the `share="one"` lint: with nobody completing the
/// quest (a step watching inventories, checked by the timer), the reward goes to one random
/// party member.
#[test]
fn share_one_with_nobody_completing_goes_to_a_random_player() {
    let c = build(&format!(
        "import \"std/quests.rml\";
component m() {{
    <map title=\"T\">
        <quest id=\"q\" title=\"Q\" active>
            <step ref=\"a\" done={{party.count(gem) >= 2}}>\"Find two gems.\"</step>
            <reward share=\"one\"><gem/></reward>
        </quest>
        <area length={{20}}><lever on:use={{go}}/></area>
    </map>
    fn go() {{ }}
}}
{GEM}"
    ));
    assert!(warnings(&c).is_empty(), "{:?}", warnings(&c));
    let mut s = Sim::new(&c.pack);
    s.join("alex");
    s.join("sam");
    s.call("m:load", None);
    s.give(1, "gem", 2);
    s.run_ticks(20);
    // The timer completed it, as the server: one gem more, to one player (the interpreter's
    // `@r` is the first online), none to the other.
    assert_eq!((s.count(0, "gem"), s.count(1, "gem")), (1, 2));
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
            if e.tags
                .iter()
                .any(|t| t.contains(".case.") || t.contains(".swap."))
            {
                s.add_entity(&e.id, &e.tags, &e.name_plain().unwrap_or_default());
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
    // The glowstone comes and goes with the fox (three toggles: placed, removed, placed).
    let glow = templates_of(&c, "/area/if#2", 0);
    assert_eq!(glow.len(), 1);
    let places: Vec<&String> = s
        .log
        .iter()
        .filter(|l| l.contains("place template") && !l.contains("probe_chimney"))
        .collect();
    assert_eq!(places.len(), 3, "{places:?}");
    assert!(places[2].contains(&glow[0]), "{places:?}");
    let swap = |end: &str| {
        c.report
            .swaps
            .iter()
            .find(|w| w.path.ends_with(end))
            .unwrap_or_else(|| panic!("no swap {end}"))
    };
    let probe = swap("/area/if#2").probe.as_ref().unwrap();
    assert_eq!(probe.1[0], "minecraft:glowstone");
    // The chimney (a building's reactive attachment, a unit of its own): its campfire lit
    // after three toggles (the smoke test's `{swap:probe_chimney:1}`), and its `when lit
    // changes` block's gold over it, written through its ridge mark.
    let lit = templates_of(&c, "/probe_chimney", 1);
    let chimney: Vec<&String> = s
        .log
        .iter()
        .filter(|l| l.contains("place template") && l.contains("probe_chimney"))
        .collect();
    assert_eq!(chimney.len(), 3, "{chimney:?}");
    assert!(chimney[2].contains(&lit[0]), "{chimney:?}");
    let (fire, looks) = swap("/probe_chimney").probe.clone().unwrap();
    assert!(
        looks[0].contains("campfire") && looks[0].contains("lit=false"),
        "{looks:?}"
    );
    assert!(looks[1].contains("lit=true"), "{looks:?}");
    let gold = fire.offset(0, 1, 0);
    assert_eq!(
        s.blocks.get(&(gold.x, gold.y, gold.z)).map(String::as_str),
        Some("minecraft:gold_block")
    );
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
        .find(|e| e.name_plain().as_deref() == Some("Trader"))
        .expect("the trader");
    assert!(
        v.tags
            .contains(&"reactive_probe.use.reactive_probe.map.area.villager".to_string())
    );
    let nbt = crate::nbt::Tag::Compound(crate::version::chunk::entity_nbt(v)).to_snbt();
    assert!(nbt.contains("profession:\"minecraft:toolsmith\""), "{nbt}");

    // The gate its handler opens with `box.set` (the smoke test's `{pos:probe_gate}`): both
    // posts, where the world has them, become air.
    let (_, lo, hi) = c
        .report
        .ids
        .iter()
        .find(|(id, _, _)| id == "probe_gate")
        .expect("the gate");
    let posts = [*lo, lo.offset(0, 1, 0)];
    assert_eq!(*hi, posts[1]);
    for p in posts {
        let b = c.world.block_state(c.world.get_block(p)).to_string();
        assert!(b.starts_with("minecraft:oak_fence"), "{p:?}: {b}");
    }
    s.call("reactive_probe:reactive_probe/open_gate", None);
    for p in posts {
        assert_eq!(
            s.blocks.get(&(p.x, p.y, p.z)).map(String::as_str),
            Some("minecraft:air"),
            "{p:?}"
        );
    }

    // The column its `when height changes` keeps as tall as `toggles + 1` (the smoke test's
    // `positioned {pos:probe_column}`): drawn one block tall, three toggles later four.
    let (_, lo, _) = c
        .report
        .ids
        .iter()
        .find(|(id, _, _)| id == "probe_column")
        .expect("the column");
    let block = |p: crate::world::BlockPos| c.world.block_state(c.world.get_block(p)).to_string();
    assert_eq!(block(*lo), "minecraft:gold_block");
    assert_ne!(block(lo.offset(0, 1, 0)), "minecraft:gold_block");
    for y in 1..4 {
        let p = lo.offset(0, y, 0);
        assert_eq!(
            s.blocks.get(&(p.x, p.y, p.z)).map(String::as_str),
            Some("minecraft:gold_block"),
            "{y}"
        );
    }
    let top = lo.offset(0, 4, 0);
    assert_eq!(s.blocks.get(&(top.x, top.y, top.z)), None);

    // Re-applied and decided values (the second area): `raise`, then the dropper dies.
    for e in c.world.chunks().flat_map(|(_, ch)| ch.entities().iter()) {
        if e.tags.iter().any(|t| t.contains(".area-2.")) {
            let data = crate::nbt::Tag::Compound(crate::version::chunk::entity_data(e)).to_snbt();
            s.add_entity(&e.id, &e.tags, &data);
        }
    }
    s.call("reactive_probe:reactive_probe/rouse", None);
    let sleeper = s
        .tagged("reactive_probe.e.reactive_probe.map.area-2.sleeper")
        .unwrap();
    let woke = s.kinds[sleeper].1.len();
    // A quarter of its health left (as the smoke test sets it): still a quarter after.
    s.health[sleeper] = 5.0;
    s.call("reactive_probe:reactive_probe/raise", None);
    // The sleeper: health, size and glowing follow the alarm; its AI (woken) and the
    // script's speed effect stay.
    let after = s.kinds[sleeper].1[woke..].to_string();
    assert_eq!(s.health[sleeper], 10.0, "5 of 20 becomes 10 of 40");
    assert!(!after.contains("NoAI"), "{after}");
    assert!(
        s.log
            .iter()
            .any(|l| l.contains("effect give @s minecraft:glowing"))
    );
    assert!(
        !s.log
            .iter()
            .any(|l| l.contains("effect clear @s minecraft:speed"))
    );
    // Its helmet (written as an attribute) and its blade (an item component rooted in an
    // `{% if %}`) follow the alarm too.
    assert!(
        after.contains("item armor.head=minecraft:iron_helmet 1"),
        "{after}"
    );
    assert!(
        after.contains("item weapon.mainhand=minecraft:iron_sword"),
        "{after}"
    );
    // Numbers: the tally's name and the sign.
    let tally = s
        .tagged("reactive_probe.e.reactive_probe.map.area-2.villager-2")
        .unwrap();
    assert!(s.kinds[tally].1.contains("CustomName:\"Tally 7\""));
    // An enum shown in a name: the look of its variant now.
    let mood = s
        .tagged("reactive_probe.e.reactive_probe.map.area-2.villager-3")
        .unwrap();
    assert!(s.kinds[mood].1.contains("CustomName:\"Mood: angry\""));
    assert!(
        s.log
            .iter()
            .any(|l| l.contains("data merge block") && l.contains("\"Closed 7\"")),
        "the sign"
    );
    let guard = s
        .tagged("reactive_probe.e.reactive_probe.map.area-2.vindicator")
        .unwrap();
    let g = &s.kinds[guard].1;
    assert!(g.contains("CustomName:\"Alert Guard\""), "{g}");
    assert!(
        g.contains("item weapon.mainhand=minecraft:iron_axe 1"),
        "{g}"
    );
    let mira = s
        .tagged("reactive_probe.e.reactive_probe.map.area-2.villager")
        .unwrap();
    assert!(s.kinds[mira].1.contains("CustomName:\"Mira\""));
    // The chest's iron goes in (its bread, not in the sim's model of it, is taken out).
    assert!(
        s.containers
            .values()
            .flatten()
            .any(|x| x.key == "minecraft:iron_ingot" && x.count == 2 && x.src.is_some()),
        "the chest: {:?}",
        s.containers
    );
    let dropper = s
        .tagged("reactive_probe.e.reactive_probe.map.area-2.pillager")
        .unwrap();
    s.run_ticks(5);
    s.health[dropper] = 0.0;
    s.run_ticks(5);
    assert_eq!(
        s.score("#reactive_probe.drops", "reactive_probe.state"),
        Some(1)
    );
    let items = s.living("minecraft:item");
    assert!(
        items.iter().any(|i| i.contains("minecraft:emerald")),
        "{items:?}"
    );

    // Reactive sources (the yard): nobody is in it, the toggles made `lamps()` 3, `luck`
    // raises the level to 1 (every chicken), and the target's death swaps its glowstone
    // for a sheep and runs the `when`.
    for e in c.world.chunks().flat_map(|(_, ch)| ch.entities().iter()) {
        if e.tags.iter().any(|t| t.contains(".yard."))
            && !e.tags.iter().any(|t| t.contains(".case."))
        {
            let data = crate::nbt::Tag::Compound(crate::version::chunk::entity_data(e)).to_snbt();
            s.add_entity(&e.id, &e.tags, &data);
        }
    }
    assert_eq!(named(&s, "minecraft:rabbit", "Lonely"), 1);
    assert_eq!(named(&s, "minecraft:goat", "Lamp Goat"), 1);
    assert_eq!(s.living("minecraft:chicken").len(), 0);
    s.call("reactive_probe:reactive_probe/luck", None);
    assert_eq!(s.living("minecraft:chicken").len(), 6);
    let target = s
        .tagged("reactive_probe.e.reactive_probe.map.yard.target")
        .unwrap();
    s.run_ticks(5);
    assert_eq!(named(&s, "minecraft:sheep", "Mourner"), 0);
    s.health[target] = 0.0;
    s.run_ticks(5);
    assert_eq!(named(&s, "minecraft:sheep", "Mourner"), 1);
    assert_eq!(
        s.score("#reactive_probe/map/yard/if.blocks", "reactive_probe.state"),
        Some(1)
    );
    assert_eq!(
        s.score("#reactive_probe.mourned", "reactive_probe.state"),
        Some(1)
    );
    // The yard's nested `{% if alarm %}...{% if lit %}`: while the alarm was off the lamp's
    // toggles changed its variant but not its look (three places only, above). Raised with
    // the lamp lit: variant 0 (both cases), look 0, both blocks.
    let nested = c
        .swaps
        .iter()
        .find(|w| w.path.to_string().ends_with("yard/if#4"))
        .expect("the nested unit");
    assert_eq!((nested.variants, nested.results.len()), (4, 3));
    assert_eq!(nested.result_of[0], 0);
    assert_eq!(
        s.score(
            "#reactive_probe/map/yard/if#4.blocks",
            "reactive_probe.state"
        ),
        Some(0)
    );
    assert_eq!(
        s.score("#reactive_probe/map/yard/if#4.look", "reactive_probe.state"),
        Some(0)
    );
    let raised: Vec<&String> = s
        .log
        .iter()
        .filter(|l| l.contains("place template"))
        .collect();
    let want = templates_of(&c, "/yard/if#4", 0);
    assert!(raised.iter().any(|l| l.contains(&want[0])), "{raised:?}");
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
        .find(|e| e.name_plain().as_deref() == Some("Bram"))
        .expect("Bram");
    // The sword and the shield.
    assert_eq!(bram.offers.len(), 2);
    // Food for the road: the Last Wick's keeper sells it (bread and fish).
    let nell = c
        .world
        .chunks()
        .flat_map(|(_, ch)| ch.entities().iter())
        .find(|e| e.name_plain().as_deref() == Some("Nell"))
        .expect("Nell");
    assert_eq!(nell.offers.len(), 2);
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

#[test]
fn lamplighter_shrines_gloom_hall_and_beacon_swap_their_blocks() {
    let path =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("examples/lamplighter/map.rml");
    let checked = crate::check::check_path(&path);
    let c = compile(&checked, 0).unwrap_or_else(|d| panic!("{d:?}"));
    let swap = |end: &str| {
        c.swaps
            .iter()
            .find(|s| s.path.to_string().ends_with(end))
            .unwrap_or_else(|| panic!("no swap at {end}"))
    };
    let looks = |end: &str| -> Vec<String> {
        swap(end)
            .results
            .iter()
            .map(|r| r[0].state.id().to_string())
            .collect()
    };
    // Every wayshrine's lamp: a soul lantern until lit.
    for shrine in [
        "village_square/group/wayshrine/plaza/group/lamp",
        "mirefen/marsh/area/fen_shrine/plaza/group/lamp",
        "underdelve/area/delve_shrine/plaza/group/lamp",
    ] {
        let l = looks(shrine);
        assert_eq!(l[0], "minecraft:soul_lantern", "{shrine}");
        assert_ne!(l[1], "minecraft:soul_lantern", "{shrine}");
        // Its four braziers: cold campfires until lit, then signal fires.
        let plaza = shrine.trim_end_matches("lamp");
        for i in 0..4 {
            let b = swap(&format!("{plaza}i={i}/brazier"));
            let fire = |r: usize| b.results[r][0].state.properties().to_vec();
            let has = |r: usize, k: &str, v: &str| fire(r).iter().any(|(a, b)| a == k && b == v);
            assert!(
                has(0, "lit", "false") && has(0, "signal_fire", "false"),
                "{plaza} {i}"
            );
            assert!(
                has(1, "lit", "true") && has(1, "signal_fire", "true"),
                "{plaza} {i}"
            );
        }
    }
    // The beacon's fire, and the hall's water and its grate going.
    assert_eq!(swap("beacon/beacon_lamp").positions.len(), 2);
    let hall = swap("great_hall/group/hall_floor");
    assert_eq!(hall.results.len(), 2);
    let water = |s: &crate::world::BlockState| s.id() == "minecraft:water";
    assert!(hall.results[0].iter().any(|c| water(&c.state)));
    // Drained: the water and the grate gone, the steps dry.
    assert!(
        hall.results[1]
            .iter()
            .all(|c| c.state.is_air() || c.state.id().ends_with("_stairs"))
    );
    // The flooded hall's water is still water: every water block has water or a solid block
    // on its four sides and below (docs/research/minecraft-tech.md §11).
    let w = &c.world;
    for (i, p) in hall.positions.iter().enumerate() {
        if !water(&hall.results[0][i].state) {
            continue;
        }
        for (dx, dy, dz) in [(1, 0, 0), (-1, 0, 0), (0, 0, 1), (0, 0, -1), (0, -1, 0)] {
            let q = p.offset(dx, dy, dz);
            assert!(
                !w.block_state(w.get_block(q)).is_air(),
                "water at {p} spills into {q}"
            );
        }
    }
    // The steps down into the basin are under water while it is flooded (waterlogged) and dry
    // once drained (play-test of v4: dry stairs in the water).
    let wet_top = hall
        .positions
        .iter()
        .enumerate()
        .filter(|(i, _)| water(&hall.results[0][*i].state))
        .map(|(_, p)| p.y)
        .max()
        .unwrap();
    let logged = |s: &crate::world::BlockState| {
        s.properties()
            .iter()
            .any(|(k, v)| k == "waterlogged" && v == "true")
    };
    let mut steps = 0;
    for (i, p) in hall.positions.iter().enumerate() {
        let (flooded, drained) = (&hall.results[0][i].state, &hall.results[1][i].state);
        if flooded.id().ends_with("_stairs") {
            steps += 1;
            assert_eq!(logged(flooded), p.y <= wet_top, "the flooded step at {p}");
            assert!(
                !logged(drained),
                "the drained step at {p} still holds water"
            );
        }
    }
    assert!(steps >= 6, "the steps change with the water ({steps})");
    // Drained, the cistern is walkable: along the road through the hall, down the steps,
    // across the basin's floor and up the other side, never more than a block at a step.
    let mut drained = c.world.clone();
    for (i, p) in hall.positions.iter().enumerate() {
        let id = drained.block(&hall.results[1][i].state);
        drained.set_block(*p, id).unwrap();
    }
    let wet: Vec<_> = hall
        .positions
        .iter()
        .enumerate()
        .filter(|(i, _)| water(&hall.results[0][*i].state))
        .map(|(_, p)| *p)
        .collect();
    let (x0, x1) = (
        wet.iter().map(|p| p.x).min().unwrap(),
        wet.iter().map(|p| p.x).max().unwrap(),
    );
    let (z0, z1) = (
        wet.iter().map(|p| p.z).min().unwrap(),
        wet.iter().map(|p| p.z).max().unwrap(),
    );
    let (y0, y1) = (
        wet.iter().map(|p| p.y).min().unwrap(),
        wet.iter().map(|p| p.y).max().unwrap(),
    );
    let solid = |p: crate::world::BlockPos| {
        crate::terrain::walk::solid(drained.block_state(drained.get_block(p)).id())
    };
    let z = (z0 + z1) / 2;
    let stand = |x: i32| -> i32 {
        (y0 - 2..=y1 + 3)
            .rev()
            .find(|&y| solid(crate::world::BlockPos::new(x, y - 1, z)))
            .expect("a floor")
    };
    let mut prev = stand(x0 - 3);
    let top = prev;
    let mut lowest = prev;
    for x in x0 - 2..=x1 + 3 {
        let f = stand(x);
        assert!(
            (f - prev).abs() <= 1,
            "drained, the way across steps {} at x {x}",
            f - prev
        );
        lowest = lowest.min(f);
        prev = f;
    }
    assert!(lowest < top - 2, "the way across goes down into the basin");
    assert_eq!(prev, top, "and up to the far doorway");
    // The Mirefen's tangles (cobwebs and dead bushes) flower when the gloom lifts.
    let tangles: Vec<_> = c
        .swaps
        .iter()
        .filter(|s| s.path.to_string().ends_with("/murk_tangle"))
        .collect();
    assert!(tangles.len() >= 4);
    for t in &tangles {
        assert!(
            t.results[0]
                .iter()
                .all(|c| matches!(c.state.id(), "minecraft:cobweb" | "minecraft:dead_bush"))
        );
    }

    // Lighting the Mirefen's shrine from the console: its lamp, then (after its `lit` lifts
    // the gloom) every tangle; the village's lamp stays as it is.
    let mut s = loaded(&c);
    s.log.clear();
    s.call(
        "last_lamplighter:last_lamplighter/map/mirefen/marsh/area/fen_shrine/kindle",
        None,
    );
    s.run_ticks(40);
    let done = placed(&mut s);
    let names = super::names::Names::new("last_lamplighter");
    let changed_to = |sw: &crate::swaps::Swap| -> Vec<String> {
        let v = (0..sw.variants)
            .find(|&v| sw.result_of[v] != sw.result_of[sw.initial])
            .expect("a variant that looks different");
        sw.pieces()
            .iter()
            .map(|p| super::reactive::template_id(&names, sw, sw.result_of[v], p).to_string())
            .collect()
    };
    let lamp = changed_to(swap("mirefen/marsh/area/fen_shrine/plaza/group/lamp"));
    assert!(lamp.iter().all(|i| done.contains(i)), "{done:?}");
    for t in &tangles {
        for id in changed_to(t) {
            assert!(done.contains(&id), "{} not placed: {done:?}", t.path);
        }
    }
    assert!(
        !done.iter().any(|i| i.contains("village_square")),
        "{done:?}"
    );
}

/// What the block commands the sim ran (`place template ... strict` and `setblock ... strict`,
/// in order) do to `world`, modelled on the 26.3 jar (docs/research/minecraft-tech.md §24): a
/// template sets exactly its listed blocks, read from the datapack's template NBT, and its
/// waterlogging fills a waterloggable block placed dry where a water source stood just
/// before, or (after every block is set) beside a source above or on its four sides that the
/// template didn't place [JAR `StructureTemplate.placeInWorld`]; `setblock ... strict` sets the
/// state exactly. Block updates and fluid ticks don't happen (`strict`).
fn run_block_commands(world: &mut crate::world::World, c: &Compiled, log: &[String]) {
    use crate::nbt::Tag;
    use crate::version::block_states::{can_hold_water, holds_water};
    use crate::version::structure::WATER_FROM;
    use crate::world::{BlockPos, BlockState};
    let templates: std::collections::BTreeMap<String, &crate::nbt::Compound> = c
        .pack
        .structures()
        .map(|(id, t)| (id.to_string(), t))
        .collect();
    let int3 = |t: &Tag| -> [i32; 3] {
        let Tag::List(v) = t else {
            panic!("not a list: {t:?}")
        };
        let n: Vec<i32> = v
            .iter()
            .map(|x| match x {
                Tag::Int(i) => *i,
                _ => panic!("not an int"),
            })
            .collect();
        [n[0], n[1], n[2]]
    };
    let state_of = |t: &Tag| -> BlockState {
        let Tag::Compound(p) = t else { panic!() };
        let Some(Tag::String(id)) = p.get("id") else {
            panic!("palette entry without id")
        };
        let mut s = BlockState::new(id);
        if let Some(Tag::Compound(props)) = p.get("properties") {
            for (k, v) in props.iter() {
                let Tag::String(v) = v else { panic!() };
                s = s.with(k, v);
            }
        }
        s
    };
    let set = |w: &mut crate::world::World, p: BlockPos, s: &BlockState| {
        let id = w.block(s);
        w.set_block(p, id).unwrap();
    };
    let at = |w: &crate::world::World, p: BlockPos| w.block_state(w.get_block(p)).clone();
    for line in log {
        if let Some((_, rest)) = line.split_once("place template ") {
            let parts: Vec<&str> = rest.split(' ').collect();
            let t = templates[parts[0]];
            let n = |i: usize| parts[i].parse::<i32>().unwrap();
            let origin = BlockPos::new(n(1), n(2), n(3));
            let Some(Tag::List(palette)) = t.get("palette") else {
                panic!()
            };
            let palette: Vec<BlockState> = palette.iter().map(state_of).collect();
            let Some(Tag::List(blocks)) = t.get("blocks") else {
                panic!()
            };
            let (mut dry, mut sources) = (Vec::new(), Vec::new());
            for b in blocks {
                let Tag::Compound(b) = b else { panic!() };
                let d = int3(b.get("pos").unwrap());
                let Some(Tag::Int(i)) = b.get("state") else {
                    panic!()
                };
                let p = origin.offset(d[0], d[1], d[2]);
                let water_before = holds_water(&at(world, p));
                let s = &palette[*i as usize];
                set(world, p, s);
                if holds_water(s) {
                    sources.push(p);
                } else if can_hold_water(s) {
                    if water_before {
                        set(world, p, &s.clone().with("waterlogged", "true"));
                    } else {
                        dry.push(p);
                    }
                }
            }
            for p in dry {
                let beside = WATER_FROM.iter().any(|d| {
                    let q = p.offset(d[0], d[1], d[2]);
                    holds_water(&at(world, q)) && !sources.contains(&q)
                });
                if beside {
                    let s = at(world, p).with("waterlogged", "true");
                    set(world, p, &s);
                }
            }
        } else if let Some((_, rest)) = line.split_once("setblock ") {
            let parts: Vec<&str> = rest.splitn(4, ' ').collect();
            let n = |i: usize| parts[i].parse::<i32>().unwrap();
            let state = parts[3]
                .strip_suffix(" strict")
                .expect("setblock ... strict");
            set(
                world,
                BlockPos::new(n(0), n(1), n(2)),
                &BlockState::parse(state).unwrap(),
            );
        }
    }
}

#[test]
fn draining_the_great_hall_leaves_its_steps_dry_in_the_game() {
    // Play-test: drained, the cistern's steps stayed waterlogged (the template's waterlogging
    // refilled them from the water they held), and their water flooded the hall again.
    let path =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("examples/lamplighter/map.rml");
    let checked = crate::check::check_path(&path);
    let c = compile(&checked, 0).unwrap_or_else(|d| panic!("{d:?}"));
    let hall = c
        .swaps
        .iter()
        .find(|s| s.path.to_string().ends_with("great_hall/group/hall_floor"))
        .expect("the hall's swap");
    let full = crate::version::block_states::full;
    let mut s = loaded(&c);
    s.log.clear();
    for _ in 0..3 {
        s.call(
            "last_lamplighter:last_lamplighter/map/underdelve/on.turned",
            None,
        );
    }
    s.run_ticks(80); // (the hall shakes for 3 s first)
    let log = std::mem::take(&mut s.log);
    assert!(
        log.iter().any(|l| l.contains("place template")),
        "the hall drains: {log:?}"
    );
    let drained = hall.result_of[(0..hall.variants)
        .find(|&v| hall.result_of[v] != hall.result_of[hall.initial])
        .unwrap()];
    let mut world = c.world.clone();
    run_block_commands(&mut world, &c, &log);
    let mut wrong = Vec::new();
    for (i, p) in hall.positions.iter().enumerate() {
        let got = full(world.block_state(world.get_block(*p)));
        let want = full(&hall.results[drained][i].state);
        if got != want {
            wrong.push(format!("{p}: {got} (want {want})"));
        }
    }
    assert!(
        wrong.is_empty(),
        "{} block(s) not as drawn after the drain: {:?}",
        wrong.len(),
        &wrong[..wrong.len().min(5)]
    );
    // Flooded again (as if the state went back): the flooded look, steps waterlogged.
    let names = super::names::Names::new("last_lamplighter");
    let want = names.progress(&hall.path, "want");
    s.set(&want.name, &want.obj, hall.initial as i32);
    s.call(
        &names
            .id(&format!("{}.place", super::names::fn_path(&hall.path)))
            .to_string(),
        None,
    );
    let log = std::mem::take(&mut s.log);
    run_block_commands(&mut world, &c, &log);
    let flooded = hall.result_of[hall.initial];
    for (i, p) in hall.positions.iter().enumerate() {
        let got = full(world.block_state(world.get_block(*p)));
        assert_eq!(
            got,
            full(&hall.results[flooded][i].state),
            "flooded again, at {p}"
        );
    }
}

/// An outer `{% if a %}` holding blocks, an inner `{% if b %}` with blocks of its own, and a
/// build reading `c` inside it (docs/SCRIPT.md, "Reactive blocks", "Nested").
fn nested_src(a: bool, b: bool, c: bool) -> String {
    format!(
        "component post(lit: bool = false) -> Prop {{
    fn build(box: Box) {{ box.set(0, 0, 0, if lit {{ \"lantern\" }} else {{ \"soul_lantern\" }}); }}
}}
component m() {{
    <map title=\"T\">
        <area length={{20}}>
            <lever on:use={{go}}/>
            {{% if a %}}<glowstone/>{{% if b %}}<cobweb/>{{% endif %}}<post lit={{c}}/>{{% endif %}}
        </area>
    </map>
    state a: bool = {a};
    state b: bool = {b};
    state c: bool = {c};
    fn go() {{ a = !a; }}
    pub fn flip_b() {{ b = !b; }}
    pub fn flip_c() {{ c = !c; }}
}}
"
    )
}

#[test]
fn nested_ifs_and_builds_in_an_if_change_on_their_own() {
    let c = build(&nested_src(true, false, false));
    // No "change only with the outermost" warning any more.
    assert!(warnings(&c).is_empty(), "{:?}", warnings(&c));
    // One unit: the outer switch, in 2 (its case, none) x 2 (the inner's) x 2 (the build's)
    // variants.
    assert_eq!(c.swaps.len(), 1);
    let sw = &c.swaps[0];
    assert_eq!(sw.variants, 8);
    // Initial: a (case 0), b false (the inner's "none", 1), c false (0): 0 + 2*1 + 4*0.
    assert_eq!(sw.initial, 2);
    let mut s = loaded(&c);
    assert!(placed(&mut s).is_empty(), "nothing changes on load");
    assert_eq!(s.score("#m/map/area/if.blocks", "m.state"), Some(2));
    // The inner switch alone: the outer unit shows b's cobweb.
    s.call("m:m/flip_b", None);
    assert_eq!(placed(&mut s), templates_of(&c, "/area/if", 0));
    // The build alone: its lit look.
    s.call("m:m/flip_c", None);
    assert_eq!(s.score("#m/map/area/if.blocks", "m.state"), Some(4));
    assert_eq!(placed(&mut s), templates_of(&c, "/area/if", 4));
    // The outer case off: everything goes, whatever the inner values.
    use_lever(&c, &mut s);
    assert_eq!(s.score("#m/map/area/if.blocks", "m.state"), Some(5));
    assert_eq!(placed(&mut s), templates_of(&c, "/area/if", 5));
}

#[test]
fn each_combination_of_nested_ifs_and_builds_gives_that_states_world() {
    // From the world built with everything false, placing the variant another initial state
    // starts in gives that state's world, block for block.
    let flat = |src: &str| {
        let checked = check_str(src);
        assert_eq!(checked.errors(), 0);
        crate::compile::compile_flat(&checked, 3).unwrap_or_else(|_| panic!("build failed"))
    };
    let base = flat(&nested_src(false, false, false));
    assert_eq!(base.swaps.len(), 1);
    let s = &base.swaps[0];
    for (a, b, cc) in [
        (true, false, false),
        (true, true, false),
        (true, false, true),
        (true, true, true),
        (false, true, true),
    ] {
        let other = flat(&nested_src(a, b, cc));
        let target = other.swaps[0].initial;
        let mut world = base.world.clone();
        let r = s.result_of[target];
        for (i, p) in s.positions.iter().enumerate() {
            let cell = &s.results[r][i];
            let id = world.block(&cell.state);
            world.set_block(*p, id).unwrap();
        }
        let d = world_diff(&world, &other.world);
        assert!(
            d.is_empty(),
            "{a} {b} {cc}: {} differences: {:?}",
            d.len(),
            &d[..d.len().min(10)]
        );
    }
}

#[test]
fn a_unit_past_the_variant_cap_keeps_what_fits_and_warns() {
    // Two builds of three reads each in one `{% if %}`: 2 x 8 x 8 = 128 variants, over the
    // cap (64): the second build changes only with the `{% if %}` (a warning).
    let c = build(
        "component post(x: bool = false, y: bool = false, z: bool = false) -> Prop {
    fn build(box: Box) {
        box.set(0, 0, 0, if x { \"lantern\" } else { \"soul_lantern\" });
        box.set(0, 1, 0, if y { \"glowstone\" } else { \"stone\" });
        box.set(0, 2, 0, if z { \"glass\" } else { \"dirt\" });
    }
}
component m() {
    <map title=\"T\">
        <area length={20}>
            <lever on:use={go}/>
            {% if a %}<post x={p} y={q} z={r}/><post x={q} y={r} z={p}/>{% endif %}
        </area>
    </map>
    state a: bool = true;
    state p: bool = false;
    state q: bool = false;
    state r: bool = false;
    fn go() { a = !a; }
}
",
    );
    assert_eq!(c.swaps[0].variants, 16);
    let w = warnings(&c);
    assert!(
        w.iter()
            .any(|m| m.starts_with("too many combinations: a build")),
        "{w:?}"
    );
}

/// A building with a reactive attachment (`<lamp_hook lit={burning}/>`), alone or inside a
/// reactive `{% if %}` (then a dimension of its unit); `{other}` adds a second one.
fn hook_map(burning: bool, wrap: bool, other: &str) -> String {
    let building = format!(
        "<building><lamp_hook lit={{burning}}/>{other}<floor><room door=\"street\"/></floor><roof/></building>"
    );
    let body = if wrap {
        format!("{{% if open %}}{building}{{% endif %}}")
    } else {
        building
    };
    format!(
        "component lamp_hook(lit: bool = false) -> Prop {{
    fn build(box: Box, shell: Shell) {{
        let b = box.at(shell.mark(\"door\"));
        b.set(2, 0, 0, \"oak_fence\"); b.set(2, 1, 0, \"oak_fence\");
        if lit {{ b.set(2, 2, 0, \"lantern\"); b.set(3, 1, 0, \"oak_fence\"); }}
        else {{ b.set(2, 2, 0, \"cobweb\"); }}
    }}
}}
component rail(lit: bool = false) -> Prop {{
    fn build(box: Box, shell: Shell) {{
        let b = box.at(shell.mark(\"door\"));
        b.set(4, 1, 0, \"oak_fence\");
        if lit {{ b.set(4, 2, 0, \"torch\"); }}
    }}
}}
component m() {{
    <map title=\"M\"><area><lever on:use={{flip}}/>{body}</area></map>
    state burning: bool = {burning};
    state open: bool = true;
    fn flip() {{ burning = !burning; }}
}}
"
    )
}

/// Applies `from`'s swaps to its world, each showing the variant `to` starts in.
fn apply_swaps(from: &Compiled, to: &Compiled) -> crate::world::World {
    let mut world = from.world.clone();
    for s in &from.swaps {
        let target = to
            .swaps
            .iter()
            .find(|t| t.path == s.path)
            .expect("the same unit")
            .initial;
        let r = s.result_of[target];
        for (i, p) in s.positions.iter().enumerate() {
            let c = &s.results[r][i];
            let id = world.block(&c.state);
            world.set_block(*p, id).unwrap();
            if let Some(be) = &c.entity {
                world.set_block_entity(*p, be.clone()).unwrap();
            }
        }
    }
    world
}

fn flat(src: &str) -> Compiled {
    let checked = check_str(src);
    assert_eq!(
        checked.errors(),
        0,
        "{}",
        checked.program.render_diagnostics()
    );
    crate::compile::compile_flat(&checked, 3).unwrap_or_else(|d| {
        panic!(
            "build failed: {}",
            d.iter()
                .map(|d| d.render(&checked.program.sources))
                .collect::<String>()
        )
    })
}

/// A reactive attachment is a unit of its own, keyed by its path: its swap changes only its
/// cells and the joins that depend on it (the fence beside its new one), and applying the lit
/// look's templates to the unlit world gives the lit world block for block.
#[test]
fn a_reactive_attachment_swaps_its_own_look() {
    let unlit = flat(&hook_map(false, false, ""));
    let lit = flat(&hook_map(true, false, ""));
    assert_eq!(unlit.swaps.len(), 1, "one unit: the hook");
    let s = &unlit.swaps[0];
    assert!(s.path.to_string().ends_with("/lamp_hook"), "{}", s.path);
    assert_eq!(s.variants, 2);
    // The top (cobweb or lantern), the new fence and the join it makes with the old one.
    assert_eq!(s.positions.len(), 3, "{:?}", s.positions);
    let d = world_diff(&apply_swaps(&unlit, &lit), &lit.world);
    assert!(
        d.is_empty(),
        "{} differences: {:?}",
        d.len(),
        &d[..d.len().min(10)]
    );
    // And back.
    let d = world_diff(&apply_swaps(&lit, &unlit), &unlit.world);
    assert!(
        d.is_empty(),
        "{} differences: {:?}",
        d.len(),
        &d[..d.len().min(10)]
    );
}

/// The flip runs the hook's update (it watches `burning` like a reactive build): its lit
/// look's templates are placed, then the unlit look's again.
#[test]
fn flipping_the_state_places_the_attachments_templates() {
    let c = flat(&hook_map(false, false, ""));
    let mut s = Sim::new(&c.pack);
    s.join("alex");
    for (_, ch) in c.world.chunks() {
        for e in ch.entities() {
            if e.tags.iter().any(|t| t.contains(".swap.")) {
                s.add_entity(&e.id, &e.tags, "");
            }
        }
    }
    s.call("m:load", None);
    placed(&mut s);
    s.call("m:m/flip", None);
    s.run_ticks(2);
    assert_eq!(placed(&mut s), templates_of(&c, "/lamp_hook", 1));
    s.call("m:m/flip", None);
    s.run_ticks(2);
    assert_eq!(placed(&mut s), templates_of(&c, "/lamp_hook", 0));
}

/// Inside a reactive `{% if %}`, a reactive attachment is a dimension of the switch's unit
/// (hidden cases too, `Dim::Build`): the combined templates give the lit world.
#[test]
fn a_reactive_attachment_in_a_switch_is_a_dimension_of_its_unit() {
    let unlit = flat(&hook_map(false, true, ""));
    let lit = flat(&hook_map(true, true, ""));
    assert_eq!(unlit.swaps.len(), 1, "one unit: the switch");
    assert_eq!(unlit.swaps[0].variants, 4, "two cases x two looks");
    let d = world_diff(&apply_swaps(&unlit, &lit), &lit.world);
    assert!(
        d.is_empty(),
        "{} differences: {:?}",
        d.len(),
        &d[..d.len().min(10)]
    );
}

/// Two reactive attachments whose blocks touch are two units, and no cell is in both: the
/// first keeps the join between them (a known limitation, docs/STRUCTURES.md).
#[test]
fn touching_reactive_attachments_never_share_a_cell() {
    let c = flat(&hook_map(false, false, "<rail lit={burning}/>"));
    assert_eq!(c.swaps.len(), 2, "two units");
    let (a, b) = (&c.swaps[0], &c.swaps[1]);
    assert!(
        a.positions.iter().all(|p| !b.positions.contains(p)),
        "{:?} and {:?}",
        a.positions,
        b.positions
    );
    assert!(!a.positions.is_empty() && !b.positions.is_empty());
}

/// Two places that take turns at one spot (the second has a cow), one that is only room inside
/// the second, in an `{% if %}` of its own. Handlers count who is where.
const DOCK: &str = "enum Port { haven, mist, sea }
component m() {
    <map title=\"T\">
        <area length={30}>
            <lever on:use={sail}/>
            <lever on:use={flip}/>
            <lever on:use={look}/>
            {% if port == Port.haven %}
                <group layout=\"overlay\" ref=\"haven\" id=\"haven\" on:enter={haven_in} on:leave={haven_out}><barrel/><barrel/><barrel/></group>
            {% elif port == Port.mist %}
                <group layout=\"overlay\" ref=\"mist\" id=\"mist\" on:enter={mist_in} on:leave={mist_out}>
                    <cow ai={false}/>
                    <stone/>
                    {% if open %}<group layout=\"overlay\" on:enter={cell_in} on:leave={cell_out}><stone/></group>{% endif %}
                </group>
            {% endif %}
        </area>
    </map>
    state port: Port = Port.haven;
    state open: bool = false;
    state haven_n: int = 0;
    state mist_n: int = 0;
    state cell_n: int = 0;
    state left: int = 0;
    state there: int = 0;
    fn haven_in() { haven_n += 1; }
    fn haven_out() { haven_n -= 1; left += 1; }
    fn mist_in() { mist_n += 1; }
    fn mist_out() { mist_n -= 1; left += 1; }
    fn cell_in() { cell_n += 1; }
    fn cell_out() { cell_n -= 1; }
    fn sail() { port = if port == Port.haven { Port.mist } else if port == Port.mist { Port.sea } else { Port.haven }; }
    fn flip() { open = !open; }
    fn look() { there = party.inside(haven).size() * 10 + party.inside(mist).size(); }
}
";

#[test]
fn a_hidden_place_has_nobody_in_it() {
    let c = build(DOCK);
    let mut s = loaded(&c);
    let st = |s: &Sim, n: &str| s.score(&format!("#m.{n}"), "m.state").unwrap_or(0);
    let lever: Vec<String> = c
        .report
        .handlers
        .iter()
        .filter(|h| h.event == "use")
        .map(|h| h.function.to_string())
        .collect();
    let [sail, flip, look] = [&lever[0], &lever[1], &lever[2]];
    // The player stands where all three places are: in the smallest (its box in the region
    // poll; the report has no place for what doesn't show at first).
    let enter = all_lines(&c)
        .into_iter()
        .find(|l| l.ends_with("/group.enter"))
        .expect("the inner place's check");
    let at = ["@a[x=", ",y=", ",z="].map(|k| {
        let v = enter.split(k).nth(1).unwrap().split(',').next().unwrap();
        v.parse::<f64>().unwrap() + 0.5
    });
    s.positions.insert(0, at);
    let here = |s: &Sim| ["haven_n", "mist_n", "cell_n", "left"].map(|n| st(s, n));
    s.run_ticks(u64::from(REGION_TICKS));
    assert_eq!(here(&s), [1, 0, 0, 0], "only the one that shows");
    s.call(look, Some(0));
    assert_eq!(st(&s, "there"), 10);
    // The other case: they leave the first and enter the second, which came around them.
    s.call(sail, Some(0));
    s.run_ticks(u64::from(REGION_TICKS));
    assert_eq!(here(&s), [0, 1, 0, 1]);
    s.call(look, Some(0));
    assert_eq!(st(&s, "there"), 1);
    // The case inside it, with only blocks.
    s.call(flip, Some(0));
    s.run_ticks(u64::from(REGION_TICKS));
    assert_eq!(here(&s), [0, 1, 1, 1]);
    // No case shows: nobody is anywhere, though the inner one's condition holds.
    s.call(sail, Some(0));
    s.run_ticks(u64::from(REGION_TICKS));
    assert_eq!(here(&s), [0, 0, 0, 2]);
    assert!(
        !s.players[0].1.iter().any(|t| t.contains(".in.")),
        "{:?}",
        s.players[0].1
    );
    // Back to the first.
    s.call(sail, Some(0));
    s.run_ticks(u64::from(REGION_TICKS));
    assert_eq!(here(&s), [1, 0, 0, 2]);
    // A place with entities that can't come yet (their chunk isn't loaded) isn't there yet.
    let chunk = [at[0], at[2]].map(|v| (v as i32).div_euclid(16));
    for d in [-1, 0, 1] {
        for e in [-1, 0, 1] {
            s.unloaded_chunks.insert((chunk[0] + d, chunk[1] + e));
        }
    }
    s.call(sail, Some(0));
    s.run_ticks(u64::from(REGION_TICKS) * 2);
    assert_eq!(
        here(&s),
        [1, 0, 0, 2],
        "still the case whose entities are there"
    );
    s.unloaded_chunks.clear();
    s.run_ticks(u64::from(super::retry::RETRY_TICKS + REGION_TICKS));
    assert_eq!(here(&s), [0, 1, 1, 3]);
}

/// A player's room (docs/SCRIPT.md, "Room ids") and an `{% if %}` with nothing in it but a place.
#[test]
fn a_hidden_room_is_nobodys_room() {
    let c = build(
        "component m() {
    <map title=\"T\">
        <area length={30}>
            <lever on:use={flip}/>
            {% if open %}
                <building id=\"hut\"><floor><room ref=\"hall\" id=\"hall\"><lever on:use={ask}/></room></floor></building>
            {% endif %}
        </area>
    </map>
    state open: bool = true;
    state indoors: int = 0;
    fn flip() { open = !open; }
    fn ask() { if player.room == hall { indoors += 1; } else { indoors -= 10; } }
}
",
    );
    let mut s = loaded(&c);
    let ask = "m:m/ask";
    let flip = "m:m/flip";
    let (_, lo, hi) = c.report.ids.iter().find(|(i, _, _)| i == "hall").unwrap();
    s.positions.insert(
        0,
        [
            f64::from(lo.x + hi.x) / 2.0 + 0.5,
            f64::from(lo.y),
            f64::from(lo.z + hi.z) / 2.0 + 0.5,
        ],
    );
    s.run_ticks(u64::from(REGION_TICKS));
    s.call(ask, Some(0));
    assert_eq!(s.score("#m.indoors", "m.state"), Some(1));
    s.call(flip, Some(0));
    s.run_ticks(u64::from(REGION_TICKS));
    assert_eq!(s.score("alex", "m.room"), None);
    s.call(ask, Some(0));
    assert_eq!(s.score("#m.indoors", "m.state"), Some(-9));
}

/// A boss bar goes with the boss its `{% if %}` takes away.
#[test]
fn a_hidden_boss_has_no_bar() {
    let c = build(
        "component m() {
    <map title=\"T\">
        <area length={30}>
            <lever on:use={flip}/>
            {% if awake %}<zombie name=\"Boss\" bossbar=\"red\"/>{% endif %}
        </area>
    </map>
    state awake: bool = true;
    fn flip() { awake = !awake; }
}
",
    );
    let apply = all_lines(&c);
    assert!(
        apply
            .iter()
            .any(|l| l.starts_with("bossbar set ") && l.ends_with("/zombie players")),
        "{apply:#?}"
    );
}
