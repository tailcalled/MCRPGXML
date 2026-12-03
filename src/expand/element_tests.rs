//! Elements in compile-time code (docs/EXPANSION.md, "Blueprints and instances at compile
//! time"): iterating markup as blueprints, the static `x is T`, and builds reaching the
//! elements placed in their markup through refs.

use super::tests::{attr, checked, expand, expand_errors, expand_seed, map_with, node};
use super::*;

const PARTS: &str = r#"
inherit property gloom: real = 0.0;
component a_() -> Prop { <bell/> }
component b_(n: int = 7) -> Prop { <bell lit={n > 100}/> }
"#;

/// The tags of `path`'s children, in order.
fn tags(root: &Instance, path: &str) -> Vec<String> {
    node(root, path)
        .children
        .iter()
        .map(|c| c.tag.clone())
        .collect()
}

/// `{% for x in children %}` runs once per element the children hold, their templating decided
/// in the writer's scope: `<a/>` and a loop of three `<b>`s are four blueprints, each keeping the
/// loop variable it saw, placed with `{x}`.
#[test]
fn a_for_over_children_iterates_one_blueprint_per_element() {
    let decls = format!(
        "{PARTS}component row(children: [Prop] = []) {{ <group>{{% for x in children %}}<group>{{x}}</group>{{% endfor %}}</group> }}"
    );
    let root = expand(&map_with(
        &decls,
        "<row><a_/>{% for i in 0..3 %}<b_ n={i}/>{% endfor %}</row>",
    ));
    let g = node(&root, "m/map/area/row/group");
    assert_eq!(g.children.len(), 4);
    let mut placed = Vec::new();
    for i in 0..4 {
        let w = node(&root, &format!("m/map/area/row/group/x={i}/group"));
        assert_eq!(w.children.len(), 1);
        let el = &w.children[0];
        placed.push(match el.tag.as_str() {
            "b_" => format!("b{}", attr(el, "n")),
            t => t.to_string(),
        });
    }
    assert_eq!(placed, ["a_", "b0", "b1", "b2"]);
}

/// `x is T` on a blueprint looks at its tag only: a component, a kind (subkinds and
/// components of that kind too), a vanilla element, a group-rooted component (every kind
/// it holds must be a `T`).
#[test]
fn markup_tests_what_a_blueprint_is() {
    let decls = format!(
        r#"{PARTS}
component duo() {{ <group><bell/><zombie/></group> }}
component row(children: [Prop | Entity] = []) {{
    <group>
        {{% for x in children %}}
            <group>
                {{% if x is b_ %}}<chest/>{{% elif x is Prop %}}<barrel/>{{% elif x is Entity %}}<anvil/>{{% else %}}<ladder/>{{% endif %}}
                {{x}}
            </group>
        {{% endfor %}}
    </group>
}}"#
    );
    let root = expand(&map_with(
        &decls,
        "<row><a_/><b_/><lantern/><zombie/><duo/></row>",
    ));
    let got: Vec<String> = node(&root, "m/map/area/row/group")
        .children
        .iter()
        .map(|g| g.children[0].tag.clone())
        .collect();
    assert_eq!(got, ["barrel", "chest", "barrel", "anvil", "ladder"]);
}

/// A slot's element is tested like a loop's; markup holding several elements is no one thing.
#[test]
fn is_tests_one_element() {
    let decls = format!(
        r#"{PARTS}component frame(thing: Prop) {{
    <group>{{% if thing is b_ %}}<chest/>{{% endif %}}{{thing}}</group>
}}"#
    );
    let tag = |body: &str| tags(&expand(&map_with(&decls, body)), "m/map/area/frame/group");
    assert_eq!(tag("<frame thing={<b_/>}/>"), ["chest", "b_"]);
    assert_eq!(tag("<frame><b_ slot=\"thing\"/></frame>"), ["chest", "b_"]);
    assert_eq!(tag("<frame thing={<a_/>}/>"), ["a_"]);
}

/// A `{% pick %}` among the children is drawn once when they are looped over, through the
/// map's bags: the same sources and seed give the same elements; and placing the children
/// with `{children}` draws again (a placement of its own).
#[test]
fn draws_in_looped_over_templating_are_deterministic() {
    let decls = format!(
        "{PARTS}component row(children: [Prop] = []) {{ <group>{{% for x in children %}}{{x}}{{% endfor %}}</group> }}"
    );
    let src = map_with(
        &decls,
        "<row>{% for i in 0..12 %}{% pick %}<a_/>{% or %}<b_/>{% or %}<bell/>{% endpick %}{% endfor %}</row>",
    );
    // A loop iteration is a path level, not a node: the group holds the twelve elements.
    let looped = |seed| tags(&expand_seed(&src, seed), "m/map/area/row/group");
    let a = looped(0);
    assert_eq!(a, looped(0), "same seed, same elements");
    // Three outcomes: a shuffle bag, so each comes up four times in twelve draws.
    for t in ["a_", "b_", "bell"] {
        assert_eq!(a.iter().filter(|x| *x == t).count(), 4, "{a:?}");
    }
    assert!((1..8).any(|s| looped(s) != a), "the seed changes the draws");
}

/// Testing a blueprint draws nothing: what placing it draws afterwards is the same.
#[test]
fn testing_a_blueprint_draws_nothing() {
    let testing = format!(
        "{PARTS}component row(children: [Prop] = []) {{ <group>{{% for x in children %}}{{% if x is a_ %}}<chest/>{{% endif %}}{{% endfor %}}{{children}}</group> }}"
    );
    let plain =
        format!("{PARTS}component row(children: [Prop] = []) {{ <group>{{children}}</group> }}");
    let body = "<row><b_ n={1~50}/><b_ n={1~50}/><b_ n={1~50}/></row>";
    let ns = |decls: &str| {
        let root = expand(&map_with(decls, body));
        node(&root, "m/map/area/row/group")
            .children
            .iter()
            .filter(|c| c.tag == "b_")
            .map(|c| attr(c, "n"))
            .collect::<Vec<_>>()
    };
    let tested = ns(&testing);
    assert_eq!(tested.len(), 3);
    assert_eq!(tested, ns(&plain));
}

/// An `{% if %}` reading runtime state can't be decided when the children are looped over.
#[test]
fn a_reactive_if_among_looped_over_children_is_an_error() {
    let decls = format!(
        "{PARTS}component row(children: [Prop] = []) {{ <group>{{% for x in children %}}{{x}}{{% endfor %}}</group> }}"
    );
    let errs = expand_errors(&map_with(&decls, "<row>{% if on_ %}<a_/>{% endif %}</row>"));
    assert_eq!(errs.len(), 1, "{errs:?}");
    assert!(
        errs[0].contains("this condition depends on runtime state") && errs[0].contains("on_"),
        "{}",
        errs[0]
    );
}

/// A build loops over the elements placed in its markup through a ref (`items.children`:
/// the direct children, in order), tests them with `is ref T` and goes further down.
#[test]
fn a_build_reaches_its_placed_children_through_a_ref() {
    let decls = format!(
        r#"{PARTS}
component shelf(children: [Prop] = []) -> Prop {{
    <group ref="items">{{children}}</group>
    fn build(box: Box) {{
        let i = 0;
        for c in items.children {{
            if c is ref b_ {{ box.set(i, 1, 0, "stone"); }}
            for d in c.children {{
                if d is ref Prop {{ box.set(i, 2, 0, "stone"); }}
            }}
            i += 1;
        }}
    }}
}}"#
    );
    let c = checked(&map_with(
        &decls,
        "<shelf><a_/>{% for k in 0..2 %}<b_/>{% endfor %}<lantern/></shelf>",
    ));
    let mut e = expand_map(&c, 0);
    assert!(e.diagnostics.is_empty(), "{:?}", e.diagnostics);
    let root = e.root.take().expect("a root");
    let (bx, errs) = e.builder.run(node(&root, "m/map/area/shelf"), &|_| None);
    assert!(errs.is_empty(), "{errs:?}");
    let mut keys: Vec<_> = bx.blocks.keys().copied().collect();
    keys.sort();
    // Each component's own child is its root (a bell); the lantern has none.
    assert_eq!(
        keys,
        vec![(0, 2, 0), (1, 1, 0), (1, 2, 0), (2, 1, 0), (2, 2, 0)]
    );
}

/// What a placed child's state is, is known only in the game.
#[test]
fn a_build_reading_a_child_s_state_is_an_error() {
    let decls = r#"
component lamp() -> Prop { <bell/> pub state burning: bool = false; }
component shelf(children: [Prop] = []) -> Prop {
    <group ref="items">{children}</group>
    fn build(box: Box) {
        for c in items.children {
            if c is ref lamp && c.burning { box.set(0, 0, 0, "stone"); }
        }
    }
}
"#;
    let c = checked(&map_with(decls, "<shelf><lamp/></shelf>"));
    let mut e = expand_map(&c, 0);
    let root = e.root.take().expect("a root");
    let (_, errs) = e.builder.run(node(&root, "m/map/area/shelf"), &|_| None);
    let shown: Vec<String> = errs.iter().map(|d| d.message.clone()).collect();
    assert!(
        shown
            .iter()
            .any(|m| m.contains("`c.burning` is known only in the game")),
        "{shown:?}"
    );
}

/// A function called from markup tests a blueprint when the map is compiled; one testing an
/// element in the world (`#id`) runs in the game.
#[test]
fn a_function_tests_markup_now_and_an_id_at_runtime() {
    let decls = format!(
        r#"{PARTS}component row(children: [Prop] = []) {{
    <group>
        {{% for x in children %}}{{% if is_b(x) %}}<chest/>{{% endif %}}{{% endfor %}}
        <b_ id="far"/>
        <bell lit={{placed_b(#far)}}/>
    </group>
    fn is_b(x: Prop) -> bool {{ return x is b_; }}
    fn placed_b(x: ref Prop) -> bool {{ return x is ref b_; }}
}}"#
    );
    let root = expand(&map_with(&decls, "<row><a_/><b_/></row>"));
    assert_eq!(tags(&root, "m/map/area/row/group"), ["chest", "b_", "bell"]);
    let bell = node(&root, "m/map/area/row/group/bell");
    assert!(attr(bell, "lit").is_runtime(), "{:?}", attr(bell, "lit"));
}
