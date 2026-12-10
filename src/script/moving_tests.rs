//! Blocks with a state of their own ([`super::moving`]): small maps in the interpreter, where a
//! player uses the real block ([`Sim::use_block`]).

use super::retry::RETRY_TICKS;
use super::sim::Sim;
use crate::check::check_str;
use crate::compile::{Compiled, compile};
use crate::world::BlockPos;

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
    let warnings: Vec<&String> = c
        .diagnostics
        .iter()
        .filter(|d| !d.is_error())
        .map(|d| &d.message)
        .collect();
    assert!(warnings.is_empty(), "{warnings:#?}");
    c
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

/// Every block drawn for an element, by the end of its path.
fn at(c: &Compiled, name: &str) -> BlockPos {
    c.report
        .drawn
        .iter()
        .find(|d| d.path.to_string().ends_with(&format!("/{name}")))
        .unwrap_or_else(|| panic!("no block {name}"))
        .pos
}

/// The compiled map in the interpreter, with the blocks of its block elements.
fn loaded(c: &Compiled) -> Sim {
    let mut s = Sim::new(&c.pack);
    for d in &c.report.drawn {
        if d.kind == crate::realize::DrawnKind::Block {
            for y in 0..2 {
                s.add_block(&c.world, d.pos.offset(0, y, 0));
            }
        }
    }
    s.join("alex");
    s.call("m:load", None);
    s
}

fn st(s: &Sim, name: &str) -> Option<i32> {
    s.score(&format!("#m.{name}"), "m.state")
}

fn block(s: &Sim, at: BlockPos) -> String {
    s.blocks[&(at.x, at.y, at.z)].clone()
}

fn is(s: &Sim, at: BlockPos, what: &str) -> bool {
    block(s, at).contains(what)
}

#[test]
fn a_lever_flips_by_hand_and_everything_reading_it_follows() {
    let c = build(&map(
        "state seen: int = 0;
    state changed: int = 0;
    state rises: int = 0;
    fn pull() { if valve.powered { seen += 1; } else { seen += 10; } }
    when valve.powered { rises += 1; }
    when valve.powered changes { changed += 1; }
    fn tame() { valve.powered = false; }",
        "<lever ref=\"valve\" on:use={pull}/>
         {% if valve.powered %}<cat name=\"On\" ai={false}/>{% else %}<wolf name=\"Off\" ai={false}/>{% endif %}",
    ));
    // No box over the lever: the click is on the block.
    let boxes = c
        .world
        .chunks()
        .flat_map(|(_, ch)| ch.entities())
        .filter(|e| e.id.ends_with("interaction"))
        .count();
    assert_eq!(boxes, 0);
    let valve = at(&c, "valve");
    let mut s = loaded(&c);
    assert!(is(&s, valve, "face=floor") && is(&s, valve, "powered=false"));
    let shown = |s: &Sim| s.score("#m/map/area/if.want", "m.state");
    let off = shown(&s);
    assert!(s.use_block(0, valve, false));
    s.run_ticks(2);
    // The handler saw the lever as the player left it.
    assert_eq!(st(&s, "seen"), Some(1));
    assert!(is(&s, valve, "powered=true"));
    assert_eq!((st(&s, "rises"), st(&s, "changed")), (Some(1), Some(1)));
    assert_ne!(shown(&s), off);
    // A script sets it back: the block flips, and what follows it too.
    s.call("m:m/tame", None);
    assert!(is(&s, valve, "powered=false") && is(&s, valve, "face=floor"));
    assert_eq!(st(&s, "changed"), Some(2));
    assert_eq!(shown(&s), off);
    s.use_block(0, valve, false);
    s.use_block(0, valve, false);
    assert_eq!(st(&s, "seen"), Some(12));
    assert_eq!((st(&s, "rises"), st(&s, "changed")), (Some(2), Some(4)));
}

#[test]
fn a_lever_may_start_on() {
    let c = build(&map(
        "state n: int = 0;
    fn look() { if valve.powered { n = 1; } else { n = 2; } }",
        "<lever ref=\"valve\" powered/>
         {% if valve.powered %}<cat name=\"On\" ai={false}/>{% endif %}",
    ));
    assert!(
        c.world
            .chunks()
            .flat_map(|(_, ch)| ch.entities())
            .any(|e| e.name_plain().as_deref() == Some("On")),
        "the initial world shows the case"
    );
    let mut s = loaded(&c);
    assert!(is(&s, at(&c, "valve"), "powered=true"));
    s.call("m:m/look", None);
    assert_eq!(st(&s, "n"), Some(1));
    // Nothing handles its use, but it is read: a player's flip is known.
    s.use_block(0, at(&c, "valve"), false);
    s.call("m:m/look", None);
    assert_eq!(st(&s, "n"), Some(2));
}

#[test]
fn an_iron_trapdoor_follows_a_value_and_still_takes_clicks() {
    let c = build(&map(
        "state opened: bool = false;
    state n: int = 0;
    state tries: int = 0;
    fn key() { tries += 1; opened = true; }
    fn shut() { opened = false; }
    when hatch.open { n += 1; }",
        "<iron_trapdoor ref=\"hatch\" open={opened} on:use={key}/>",
    ));
    let hatch = at(&c, "hatch");
    let mut s = loaded(&c);
    // No hand opens iron: a click box, as on any other block.
    assert!(!s.use_block(0, hatch, false));
    s.call("m:m/map/area/hatch.click", Some(0));
    assert_eq!(st(&s, "tries"), Some(1));
    assert!(is(&s, hatch, "open=true"), "{}", block(&s, hatch));
    assert_eq!(st(&s, "n"), Some(1));
    s.call("m:m/shut", None);
    assert!(is(&s, hatch, "open=false"));
}

#[test]
fn a_door_is_two_blocks_and_a_gate_keeps_the_way_a_player_opened_it() {
    let c = build(&map(
        "state shut_in: bool = false;
    fn close() { door.open = false; gate.open = false; }
    fn swing() { gate.open = true; }",
        "<oak_door ref=\"door\" open/><spruce_fence_gate ref=\"gate\"/>",
    ));
    let (door, gate) = (at(&c, "door"), at(&c, "gate"));
    let upper = door.offset(0, 1, 0);
    let mut s = loaded(&c);
    assert!(is(&s, door, "half=lower") && is(&s, door, "open=true"));
    assert!(is(&s, upper, "half=upper") && is(&s, upper, "open=true"));
    let facing = |s: &Sim| {
        let b = block(s, gate);
        ["north", "south", "east", "west"]
            .into_iter()
            .find(|f| b.contains(&format!("facing={f}")))
    };
    let built = facing(&s);
    s.use_block(0, gate, true);
    assert!(is(&s, gate, "open=true"));
    let turned = facing(&s);
    assert_ne!(turned, built);
    s.call("m:m/close", None);
    for p in [door, upper] {
        assert!(is(&s, p, "open=false"), "{}", block(&s, p));
    }
    assert!(is(&s, gate, "open=false"));
    assert_eq!(facing(&s), turned);
    s.call("m:m/swing", None);
    assert!(is(&s, gate, "open=true"));
    assert_eq!(facing(&s), turned);
}

#[test]
fn a_block_in_a_chunk_that_isnt_loaded_changes_when_it_loads() {
    let c = build(&map(
        "fn shut() { hatch.open = false; }
    state n: int = 0;
    when !hatch.open { n += 1; }",
        "<oak_trapdoor ref=\"hatch\" open/>",
    ));
    let hatch = at(&c, "hatch");
    let mut s = loaded(&c);
    let chunk = (hatch.x.div_euclid(16), hatch.z.div_euclid(16));
    s.unloaded_chunks.insert(chunk);
    s.call("m:m/shut", None);
    // The state is what the script said at once, the block once it can be.
    assert_eq!(st(&s, "n"), Some(1));
    s.run_ticks(u64::from(RETRY_TICKS) * 2);
    assert!(is(&s, hatch, "open=true"));
    s.unloaded_chunks.clear();
    s.run_ticks(u64::from(RETRY_TICKS) + 1);
    assert!(is(&s, hatch, "open=false"));
}

#[test]
fn a_lever_in_a_case_is_there_with_it_and_comes_back_as_it_was() {
    let c = build(&map(
        "state wet: bool = false;
    state pulls: int = 0;
    state other: int = 0;
    fn pull() { pulls += 1; }
    fn poke() { other += 1; }
    fn flood() { wet = !wet; }",
        "{% if wet %}<lever ref=\"low\" on:use={poke}/>{% else %}<lever ref=\"high\" on:use={pull}/>{% endif %}",
    ));
    let high = at(&c, "high");
    let mut s = loaded(&c);
    s.use_block(0, high, false);
    assert_eq!((st(&s, "pulls"), st(&s, "other")), (Some(1), Some(0)));
    assert!(is(&s, high, "powered=true"));
    s.call("m:m/flood", None);
    // The other case's lever stands in the same place. (The template isn't modelled: its lever.)
    let key = (high.x, high.y, high.z);
    s.blocks
        .insert(key, "minecraft:lever[face=floor,powered=false]".into());
    s.use_block(0, high, false);
    assert_eq!((st(&s, "pulls"), st(&s, "other")), (Some(1), Some(1)));
    s.use_block(0, high, false);
    s.blocks
        .insert(key, "minecraft:lever[face=floor,powered=false]".into());
    s.call("m:m/flood", None);
    assert!(is(&s, high, "powered=true"), "as the player left it");
}

/// A block's fields (`powered`, `open`, `locked`) are the block's own (user, 2026-12-10): on the
/// block itself they work; through a component they are an error, even when the component's root
/// is that block, and the error shows how to expose one.
#[test]
fn block_fields_only_on_the_block_itself() {
    let comps = "component knob() -> Prop { <lever/> }
component hatch() -> Prop { <oak_trapdoor/> }
component coffer() -> Prop { <chest/> }";
    for (field, block, comp, want, note) in [
        (
            "powered",
            "lever",
            "knob",
            "`.powered` through component `knob`: `powered` (a field of a lever) works only on the block itself, not through a component, even one whose root is that block",
            "to expose it, give the component a state the block follows: `component handle(powered: bool) { <lever powered={is_powered}/> pub state is_powered: bool = powered; }`, and read `x.is_powered`; or give the `<lever>` itself a `ref`",
        ),
        (
            "open",
            "oak_trapdoor",
            "hatch",
            "`.open` through component `hatch`: `open` (a field of doors, trapdoors and fence gates) works only on the block itself",
            "`component gate(open: bool) { <oak_door open={is_open}/> pub state is_open: bool = open; }`",
        ),
        (
            "locked",
            "chest",
            "coffer",
            "`.locked` through component `coffer`: `locked` (a field of chests, barrels, shulker boxes and other containers) works only on the block itself",
            "`component coffer(locked: bool) { <chest locked={is_locked}/> pub state is_locked: bool = locked; }`",
        ),
    ] {
        let members = format!(
            "state n: int = 0; when x.{field} {{ n = 1; }} fn f() {{ x.{field} = false; }}"
        );
        // The block itself: read and assigned.
        let own = check_str(&(map(&members, &format!("<{block} ref=\"x\"/>")) + comps));
        assert_eq!(own.errors(), 0, "{}", own.program.render_diagnostics());
        // Through a component rooted in it: read and assigned, an error each.
        let through = check_str(&(map(&members, &format!("<{comp} ref=\"x\"/>")) + comps));
        let shown = through.program.render_diagnostics();
        assert_eq!(through.errors(), 2, "{shown}");
        assert!(shown.contains(want) && shown.contains(note), "{shown}");
    }
}

/// A component that is a lever: its click, and its state exposed the way a component exposes a
/// block's field, with a state of its own the lever follows.
#[test]
fn a_component_that_is_a_lever_exposes_its_state_with_its_own() {
    let c = build(
        &(map(
            "state n: int = 0;
    state heard: int = 0;
    fn used() { heard += 1; }
    when wheel.is_on { n += 1; }
    fn back() { wheel.set(false); }",
            "<wheel ref=\"wheel\" on:use={used}/>
             <wheel ref=\"spare\" lit={true}/>{% if spare.is_on %}<cat name=\"On\" ai={false}/>{% endif %}",
        ) + "component wheel(lit: bool = false, ..rest) -> Prop {
    <lever ref=\"handle\" powered={is_on} {..rest} on:use={turn}/>
    pub state is_on: bool = lit;
    state turns: int = 0;
    fn turn() { turns += 1; is_on = handle.powered; }
    pub fn set(v: bool) { is_on = v; }
}"),
    );
    assert!(
        c.world
            .chunks()
            .flat_map(|(_, ch)| ch.entities())
            .any(|e| e.name_plain().as_deref() == Some("On")),
        "the initial world shows the case"
    );
    let lever = at(&c, "wheel/handle");
    let spare = at(&c, "spare/handle");
    let mut s = loaded(&c);
    assert!(is(&s, spare, "powered=true") && is(&s, lever, "powered=false"));
    s.use_block(0, lever, false);
    assert_eq!((st(&s, "n"), st(&s, "heard")), (Some(1), Some(1)));
    assert_eq!(
        s.score("#m/map/area/wheel.turns", "m.state"),
        Some(1),
        "the component's own handler too"
    );
    assert_eq!(s.score("#m/map/area/wheel.is_on", "m.state"), Some(1));
    s.call("m:m/back", None);
    assert!(is(&s, lever, "powered=false"));
}

#[test]
fn the_last_one_to_change_it_wins() {
    let c = build(&map(
        "state a: bool = false;
    state b: bool = false;
    fn flip_a() { a = !a; }
    fn flip_b() { b = !b; }",
        "<oak_trapdoor ref=\"hatch\" open={a || b}/>",
    ));
    let hatch = at(&c, "hatch");
    let mut s = loaded(&c);
    s.call("m:m/flip_a", None);
    assert!(is(&s, hatch, "open=true"));
    s.use_block(0, hatch, false);
    assert!(is(&s, hatch, "open=false"));
    // Something it reads changed, but not the value: the player's change stands.
    s.call("m:m/flip_b", None);
    assert!(is(&s, hatch, "open=false"));
    s.call("m:m/flip_b", None);
    s.call("m:m/flip_a", None);
    s.call("m:m/flip_a", None);
    assert!(is(&s, hatch, "open=true"));
}

#[test]
fn blocks_may_follow_blocks() {
    let c = build(&map(
        "",
        "<lever ref=\"valve\" powered/>
         <iron_trapdoor ref=\"hatch\" open={valve.powered}/>
         <iron_door ref=\"door\" open={!hatch.open}/>
         <oak_trapdoor ref=\"left\" open={right.open}/><oak_trapdoor ref=\"right\" open={left.open}/>",
    ));
    let [valve, hatch, door, left, right] =
        ["valve", "hatch", "door", "left", "right"].map(|n| at(&c, n));
    let mut s = loaded(&c);
    // As built: what follows something starts as it does.
    assert!(is(&s, hatch, "open=true") && is(&s, door, "open=false"));
    s.use_block(0, valve, false);
    assert!(is(&s, hatch, "open=false") && is(&s, door, "open=true"));
    // Two that follow each other: either way round, and no further.
    for (a, b) in [(left, right), (right, left)] {
        let open = is(&s, a, "open=true");
        s.use_block(0, a, false);
        assert_eq!(is(&s, a, "open=true"), !open);
        assert_eq!(is(&s, b, "open=true"), !open);
    }
}

#[test]
fn bells_and_buttons_are_used_themselves() {
    let c = build(&map(
        "state n: int = 0;
    fn ring() { n += 1; }",
        "<bell ref=\"bell\" on:use={ring}/><stone_button ref=\"button\" on:use={ring}/>",
    ));
    let mut s = loaded(&c);
    for b in ["bell", "button"] {
        assert!(s.use_block(0, at(&c, b), false));
    }
    assert_eq!(st(&s, "n"), Some(2));
}

#[test]
fn a_block_without_the_state_says_who_has_it() {
    for (markup, members, want) in [
        (
            "<chest open/>",
            "",
            "`<chest>` has no `open`: doors, trapdoors and fence gates have it",
        ),
        ("<lever open/>", "", "did you mean `powered`?"),
        ("<stone_button powered/>", "", "goes back by itself"),
        (
            "<chest ref=\"x\"/>",
            "fn f() { x.powered = true; }",
            "`<chest>` has no `powered`",
        ),
        (
            "<knob ref=\"x\"/>",
            "state n: int = 0; when x.open { n = 1; }",
            "`.open` through component `knob`",
        ),
        (
            "<lever ref=\"x\"/>",
            "fn f() { x.powered = 3; }",
            "expected `bool`",
        ),
        // A lock: containers have one.
        (
            "<lever locked/>",
            "",
            "`<lever>` has no `locked`: containers (chests, barrels, shulker boxes...) have it",
        ),
        (
            "<knob ref=\"x\"/>",
            "fn f() { x.locked = false; }",
            "`.locked` through component `knob`",
        ),
        (
            "<chest ref=\"x\"/>",
            "fn f() { x.locked = 1; }",
            "expected `bool`",
        ),
        // Only a container's own: not an element holding one, even exactly one (user, 2026-12-08).
        (
            "<group ref=\"x\"><chest/></group>",
            "fn f() { x.locked = false; }",
            "`<group>` isn't a block: `locked` (a field of chests, barrels, shulker boxes and other containers) is the block's own",
        ),
        (
            "<vault ref=\"x\"/>",
            "state n: int = 0; when x.locked { n = 1; }",
            "`.locked` through component `vault`",
        ),
    ] {
        let c = check_str(
            &(map(members, markup)
                + "component knob() -> Prop { <lever/> }
component vault() -> Prop { <group><chest/></group> }"),
        );
        let shown = c.program.render_diagnostics();
        assert!(c.errors() == 1 && shown.contains(want), "{want}:\n{shown}");
    }
}

#[test]
fn a_function_that_changes_a_block_isnt_pure() {
    let c = check_str(&map(
        "state n: int = 0;
    fn odd() -> bool { x.powered = true; return true; }
    when odd() { n = 1; }",
        "<lever ref=\"x\"/>",
    ));
    let shown = c.program.render_diagnostics();
    assert!(
        shown.contains("isn't pure: it changes a block: `x.powered = true;`"),
        "{shown}"
    );
}
