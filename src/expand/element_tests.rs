//! Compile-time reads of elements (docs/EXPANSION.md, "Compile-time reads of elements"):
//! iterating markup as blueprints, reading a blueprint's tag and params, `x is T`, and builds
//! reading the child instances their markup placed.

use super::tests::{attr, checked, expand, expand_errors, expand_seed, map_with, node};
use super::value::Value;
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

/// `x.tag`, `x.n` (as written, or the default) and `x is b_` in markup, on each blueprint.
#[test]
fn markup_reads_a_blueprint_s_tag_params_and_type() {
    let decls = format!(
        r#"{PARTS}component row(children: [Prop] = []) {{
    <group>
        {{% for x in children %}}
            {{% if x is b_ && x.n > 0 %}}<group gloom={{x.n}}>{{x}}</group>{{% endif %}}
            {{% if x.tag == "a_" %}}<chest/>{{% endif %}}
        {{% endfor %}}
    </group>
}}"#
    );
    let root = expand(&map_with(
        &decls,
        "<row><a_/><b_ n={0}/><b_ n={2}/><b_/></row>",
    ));
    let gloom: Vec<Value> = node(&root, "m/map/area/row/group")
        .children
        .iter()
        .filter(|c| c.tag == "group")
        .map(|c| attr(c, "gloom"))
        .collect();
    assert_eq!(
        gloom,
        [
            Value::Real(value::Fixed(200)),
            Value::Real(value::Fixed(700))
        ],
        "n = 2 as written, and 7, the default; n = 0 is left out"
    );
    assert_eq!(
        tags(&root, "m/map/area/row/group"),
        ["chest", "group", "group"]
    );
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

/// Reading a blueprint draws nothing: a random param read in a loop doesn't change what
/// placing the element draws afterwards.
#[test]
fn reading_a_blueprint_draws_nothing() {
    let reading = format!(
        "{PARTS}component row(children: [Prop] = []) {{ <group>{{% for x in children %}}{{% if x.n > 1000 %}}<chest/>{{% endif %}}{{% endfor %}}{{children}}</group> }}"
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
    let read = ns(&reading);
    assert_eq!(read.len(), 3);
    assert_eq!(read, ns(&plain));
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

/// A build loops over the child instances its markup placed (`{children}`), reading their
/// params and testing their type; a record's param holding an element is the element's
/// handle, whose tag the build reads.
#[test]
fn a_build_reads_its_placed_children_and_a_record_s_element() {
    let decls = format!(
        r#"{PARTS}
component holder(thing: Prop) {{ <record/> }}
component shelf(children: [Prop | Record] = []) -> Prop {{
    <group>{{children}}</group>
    fn build(box: Box) {{
        let i = 0;
        for c in children {{
            if c is b_ {{ box.set(i, c.n, 0, "stone"); }}
            if c is holder && c.thing.tag == "lantern" {{ box.set(i, 0, 1, "lantern"); }}
            i += 1;
        }}
    }}
}}"#
    );
    let c = checked(&map_with(
        &decls,
        "<shelf><a_/><b_ n={3}/><holder thing={<lantern/>}/><b_/></shelf>",
    ));
    let mut e = expand_map(&c, 0);
    assert!(e.diagnostics.is_empty(), "{:?}", e.diagnostics);
    let root = e.root.take().expect("a root");
    let shelf = node(&root, "m/map/area/shelf");
    let held = node(&root, "m/map/area/shelf/group/holder");
    assert!(
        matches!(attr(held, "thing"), Value::Markup(b) if b.n == 1),
        "the record keeps the element's handle"
    );
    let (bx, errs) = e.builder.run(shelf, &|_| None);
    assert!(errs.is_empty(), "{errs:?}");
    let mut keys: Vec<_> = bx.blocks.keys().copied().collect();
    keys.sort();
    assert_eq!(keys, vec![(1, 3, 0), (2, 0, 1), (3, 7, 0)]);
}

/// A build-only component's children are never placed: its build loops over their
/// blueprints, reading each one's params as written or defaulted.
#[test]
fn a_build_loops_over_unplaced_children_as_blueprints() {
    let decls = format!(
        r#"{PARTS}
component pile(children: [Prop] = []) -> Prop {{
    fn build(box: Box) {{
        let i = 0;
        for c in children {{
            if c is b_ {{ box.set(i, c.n, 0, "stone"); }}
            i += 1;
        }}
    }}
}}"#
    );
    let c = checked(&map_with(
        &decls,
        "<pile><b_ n={2}/>{% for k in 0..2 %}<a_/><b_ n={k + 4}/>{% endfor %}<b_/></pile>",
    ));
    let mut e = expand_map(&c, 0);
    let root = e.root.take().expect("a root");
    let (bx, errs) = e.builder.run(node(&root, "m/map/area/pile"), &|_| None);
    assert!(errs.is_empty(), "{errs:?}");
    let mut keys: Vec<_> = bx.blocks.keys().copied().collect();
    keys.sort();
    assert_eq!(keys, vec![(0, 2, 0), (2, 4, 0), (4, 5, 0), (5, 7, 0)]);
}

/// A build can't follow another element's runtime values: a child's param bound to state is
/// an error where the build reads it, as is a child's state.
#[test]
fn a_build_reading_a_child_s_runtime_value_is_an_error() {
    let decls = r#"
component lamp(lit: bool = false) -> Prop { <bell/> pub state burning: bool = false; }
component shelf(children: [Prop] = []) -> Prop {
    <group>{children}</group>
    fn build(box: Box) {
        for c in children {
            if c is lamp && c.lit { box.set(0, 0, 0, "stone"); }
        }
    }
}
component shelf2(children: [Prop] = []) -> Prop {
    <group>{children}</group>
    fn build(box: Box) {
        for c in children {
            if c is lamp && c.burning { box.set(0, 0, 0, "stone"); }
        }
    }
}
"#;
    let c = checked(&map_with(
        decls,
        "<shelf><lamp lit={on_}/></shelf><shelf2><lamp/></shelf2>",
    ));
    let mut e = expand_map(&c, 0);
    let root = e.root.take().expect("a root");
    let (_, errs) = e.builder.run(node(&root, "m/map/area/shelf"), &|_| None);
    let shown: Vec<String> = errs.iter().map(|d| d.message.clone()).collect();
    assert_eq!(shown.len(), 1, "{shown:?}");
    assert!(
        shown[0].contains("`c.lit` depends on runtime state"),
        "{shown:?}"
    );
    let (_, errs) = e.builder.run(node(&root, "m/map/area/shelf2"), &|_| None);
    let shown: Vec<String> = errs.iter().map(|d| d.message.clone()).collect();
    assert!(
        shown
            .iter()
            .any(|m| m.contains("`c.burning` is known only in the game")),
        "{shown:?}"
    );
}

/// A compile-time function testing `x is T` runs when the map is compiled for a blueprint,
/// and falls back to runtime, silently, for an element known only in the game (`#id`).
#[test]
fn a_function_testing_is_runs_now_for_a_blueprint_and_at_runtime_for_an_id() {
    let decls = format!(
        r#"{PARTS}component row(children: [Prop] = []) {{
    <group>
        {{% for x in children %}}{{% if is_b(x) %}}<chest/>{{% endif %}}{{% endfor %}}
        <b_ id="far"/>
        <bell lit={{is_b(#far)}}/>
    </group>
    fn is_b(x: Prop) -> bool {{ return x is b_; }}
}}"#
    );
    let root = expand(&map_with(&decls, "<row><a_/><b_/></row>"));
    assert_eq!(tags(&root, "m/map/area/row/group"), ["chest", "b_", "bell"]);
    let bell = node(&root, "m/map/area/row/group/bell");
    assert!(attr(bell, "lit").is_runtime(), "{:?}", attr(bell, "lit"));
}
