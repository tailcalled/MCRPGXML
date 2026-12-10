//! One dispatcher for built-in and custom events (docs/SCRIPT.md, "Events";
//! docs/proposals/one-event-dispatcher.md): built-in events reach `on` members, leave a
//! component only with `bubble`, pass the element they come from, share handlers with custom
//! events of the same name, and still run what is bound on the element.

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
    compile(&checked, 0).unwrap_or_else(|d| {
        panic!(
            "{}",
            d.iter()
                .map(|d| d.render(&checked.program.sources))
                .collect::<String>()
        )
    })
}

fn warnings(c: &Compiled) -> Vec<String> {
    c.diagnostics
        .iter()
        .filter(|d| !d.is_error())
        .map(|d| d.message.clone())
        .collect()
}

/// Where the block of the element whose path ends in `name` is.
fn at(c: &Compiled, name: &str) -> BlockPos {
    c.report
        .drawn
        .iter()
        .find(|d| d.path.to_string().ends_with(&format!("/{name}")))
        .unwrap_or_else(|| panic!("no block {name}"))
        .pos
}

/// The compiled map in the interpreter, with its blocks and entities and one player online.
fn loaded(c: &Compiled) -> Sim {
    let mut s = Sim::new(&c.pack);
    for d in &c.report.drawn {
        if d.kind == crate::realize::DrawnKind::Block {
            for y in 0..2 {
                s.add_block(&c.world, d.pos.offset(0, y, 0));
            }
        }
    }
    for (_, ch) in c.world.chunks() {
        for e in ch.entities() {
            let data = crate::nbt::Tag::Compound(crate::version::chunk::entity_data(e)).to_snbt();
            s.add_entity(&e.id, &e.tags, &data);
        }
    }
    s.join("alex");
    s.call("m:load", None);
    s
}

/// The map's state `name`.
fn st(s: &Sim, name: &str) -> Option<i32> {
    s.score(&format!("#m.{name}"), "m.state")
}

/// The state `name` of the one component instance that has it (not the map).
fn of(s: &Sim, name: &str) -> Option<i32> {
    let found: Vec<i32> = s
        .scores
        .iter()
        .filter(|((h, o), _)| {
            o == "m.state" && h.ends_with(&format!(".{name}")) && h != &format!("#m.{name}")
        })
        .map(|(_, v)| *v)
        .collect();
    assert!(found.len() <= 1, "{name}: {found:?}");
    found.first().copied()
}

const BANK: &str = "
component bank() -> Region {
    <area length={12}>
        <lever ref=\"red\"/>
        <lever ref=\"green\"/>
        <stone_button ref=\"blue\"/>
    </area>
    state last: int = 0;
    state pulls: int = 0;
    on use(x: ref Prop) {
        pulls += 1;
        if x == red { last = 1; } else if x == green { last = 2; } else if x == blue { last = 3; }
    }
}
";

#[test]
fn a_member_hears_every_lever_of_its_markup_and_is_told_which() {
    let src = format!(
        "{BANK}
component m() {{
    <map title=\"T\"><bank/></map>
}}
"
    );
    let c = build(&src);
    assert!(warnings(&c).is_empty(), "{:?}", warnings(&c));
    // One unit per lever (the element is known when compiled), each a handler of its lever.
    let uses: Vec<String> = c
        .report
        .handlers
        .iter()
        .filter(|h| h.event == "use")
        .map(|h| h.element.to_string())
        .collect();
    assert_eq!(uses.len(), 3, "{uses:?}");
    // No click box over the area (a place is clicked only where bound), nor over the levers.
    let boxes = c
        .world
        .chunks()
        .flat_map(|(_, ch)| ch.entities())
        .filter(|e| e.id.ends_with("interaction"))
        .count();
    assert_eq!(boxes, 0);
    let mut s = loaded(&c);
    assert!(s.use_block(0, at(&c, "green"), false));
    assert_eq!(of(&s, "last"), Some(2));
    assert!(s.use_block(0, at(&c, "blue"), false));
    assert_eq!(of(&s, "last"), Some(3));
    assert!(s.use_block(0, at(&c, "red"), false));
    assert_eq!(of(&s, "last"), Some(1));
    assert_eq!(of(&s, "pulls"), Some(3));
}

#[test]
fn a_built_in_event_leaves_its_component_only_with_bubble() {
    let src = |bubble: &str| {
        format!(
            "{BANK}
component vault() -> Region {{
    <area length={{14}}><bank/></area>
    {bubble}
}}
component m() {{
    <map title=\"T\"><area length={{4}}><lever ref=\"mine\"/></area><vault/></map>
    state heard: int = 0;
    on use {{ heard += 1; }}
}}
"
        )
    };
    // Without `bubble use;` the map's member hears its own lever, not the bank's (the bank's
    // own member does).
    let shut = build(&src(""));
    let mut s = loaded(&shut);
    assert!(s.use_block(0, at(&shut, "red"), false));
    assert_eq!(of(&s, "pulls"), Some(1));
    assert_eq!(st(&s, "heard"), Some(0));
    assert!(s.use_block(0, at(&shut, "mine"), false));
    assert_eq!(st(&s, "heard"), Some(1));
    // The vault's `bubble use;` alone passes nothing: the bank doesn't pass it on.
    let checked = check_str(&src("bubble use;"));
    let shown = checked.program.render_diagnostics();
    assert_eq!(checked.errors(), 1, "{shown}");
    assert!(
        shown.contains("`bubble use`: no `use` event can arrive from inside `vault`"),
        "{shown}"
    );
    // With `bubble use;` in the bank and in the vault, the bank's levers reach the map too.
    let open = build(&src("bubble use;").replace(
        "state pulls: int = 0;",
        "state pulls: int = 0;\n    bubble use;",
    ));
    let mut s = loaded(&open);
    assert!(s.use_block(0, at(&open, "red"), false));
    assert!(s.use_block(0, at(&open, "blue"), false));
    assert_eq!(of(&s, "pulls"), Some(2));
    assert_eq!(st(&s, "heard"), Some(2));
}

#[test]
fn a_component_s_root_s_event_reaches_its_member_and_the_binding_on_its_placement() {
    // `on talk` in a component rooted in a villager hears its own talk; the binding on the
    // placement runs too, without `bubble`. Bindings take a function.
    let c = build(
        "
component npc() -> Entity {
    <villager name=\"Nan\" ai={false} invulnerable/>
    state told: int = 0;
    on talk { told += 1; }
}
component m() {
    <map title=\"T\"><area length={12}><npc on:talk={greet}/></area></map>
    state greeted: int = 0;
    fn greet() { greeted += 1; }
}
",
    );
    assert!(warnings(&c).is_empty(), "{:?}", warnings(&c));
    // One click box: the villager's.
    let boxes: Vec<Vec<String>> = c
        .world
        .chunks()
        .flat_map(|(_, ch)| ch.entities())
        .filter(|e| e.id.ends_with("interaction"))
        .map(|e| e.tags.clone())
        .collect();
    assert_eq!(boxes.len(), 1, "{boxes:?}");
    let talk: Vec<&crate::script::HandlerInfo> = c
        .report
        .handlers
        .iter()
        .filter(|h| h.event == "talk")
        .collect();
    assert_eq!(talk.len(), 2, "{talk:?}");
    assert_eq!(talk[0].element, talk[1].element);
    let elem = crate::script::names::fn_path(&talk[0].element);
    let mut s = loaded(&c);
    s.call(&format!("m:{elem}.click"), Some(0));
    assert_eq!(of(&s, "told"), Some(1));
    assert_eq!(st(&s, "greeted"), Some(1));
}

#[test]
fn a_custom_event_named_like_a_built_in_reaches_the_same_handler() {
    // The map's `on use` hears the bell's own `use` and the custom `use` its placement emits.
    let c = build(
        "
component horn() -> Prop {
    <stone_button on:use={blow}/>
    fn blow() { emit use; }
}
component m() {
    <map title=\"T\"><area length={12}><bell ref=\"bell\"/><horn/></area></map>
    state heard: int = 0;
    state bells: int = 0;
    on use(x: ref Prop) {
        heard += 1;
        if x == bell { bells += 1; }
    }
}
",
    );
    let mut s = loaded(&c);
    // The bell, by hand (struck on a side it swings to).
    let bell = at(&c, "bell");
    assert!(
        s.use_block(0, bell, false) || s.use_block(0, bell, true),
        "the bell answers a hand"
    );
    assert_eq!(st(&s, "heard"), Some(1));
    assert_eq!(st(&s, "bells"), Some(1));
    // The horn's button: its own `use` (the horn's root is the button: the map hears it as
    // the horn's), then the horn's `emit use;`.
    let button = c
        .report
        .drawn
        .iter()
        .find(|d| d.path.to_string().contains("/horn"))
        .expect("the horn's button")
        .pos;
    assert!(s.use_block(0, button, false));
    assert_eq!(st(&s, "heard"), Some(3));
    assert_eq!(st(&s, "bells"), Some(1));
}

#[test]
fn bindings_on_an_element_and_around_it_still_run() {
    // A binding on the lever runs; the area's binding around it hears it too, with the lever
    // as the element (a binding makes only its own element send: the area's alone adds no box
    // over the levers).
    let c = build(
        "
component m() {
    <map title=\"T\">
        <area length={12} on:use={around}>
            <lever ref=\"a\" on:use={pull}/>
            <lever ref=\"b\"/>
        </area>
    </map>
    state pulled: int = 0;
    state heard: int = 0;
    state levers: int = 0;
    fn pull() { pulled += 1; }
    fn around(x: ref Region | ref Prop) {
        heard += 1;
        if x == a { levers += 1; }
    }
}
",
    );
    assert!(warnings(&c).is_empty(), "{:?}", warnings(&c));
    let mut s = loaded(&c);
    assert!(s.use_block(0, at(&c, "a"), false));
    assert_eq!(st(&s, "pulled"), Some(1));
    assert_eq!(st(&s, "heard"), Some(1));
    assert_eq!(st(&s, "levers"), Some(1));
    // The other lever sends nothing: nothing listens to it.
    s.use_block(0, at(&c, "b"), false);
    assert_eq!(st(&s, "heard"), Some(1));
}
