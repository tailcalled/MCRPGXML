//! Kinds with a parent (`native kind Area: Region;`), landforms as regions, `<group>` as the
//! union of its children, and `x is T` / `join` over them (docs/CHECKER.md, "Kinds").

use super::check_str;
use super::env::collect_kinds;
use super::places::Is;
use super::types::{CompId, ElemTy, KindId, Ty};
use super::{Checked, Origin};
use crate::syntax::diag::Severity;
use crate::syntax::source::FileId;

fn errors(c: &Checked) -> Vec<String> {
    c.program
        .diagnostics
        .iter()
        .filter(|d| d.is_error())
        .map(|d| d.render(&c.program.sources))
        .collect()
}

fn warnings(c: &Checked) -> Vec<String> {
    c.program
        .diagnostics
        .iter()
        .filter(|d| d.severity == Severity::Warning)
        .map(|d| d.render(&c.program.sources))
        .collect()
}

fn no_errors(src: &str) -> Checked {
    let c = check_str(src);
    let e = errors(&c);
    assert!(e.is_empty(), "unexpected errors:\n{}", e.join("\n"));
    c
}

/// Exactly one error, containing every needle.
fn one_error(src: &str, needles: &[&str]) -> String {
    let c = check_str(src);
    let e = errors(&c);
    assert_eq!(e.len(), 1, "expected one error, got:\n{}", e.join("\n"));
    for n in needles {
        assert!(e[0].contains(n), "missing `{n}` in:\n{}", e[0]);
    }
    e[0].clone()
}

/// The user component `name`'s kind, as the language writes it.
fn kind_of(c: &Checked, name: &str) -> String {
    let comp = c
        .env
        .comps
        .iter()
        .find(|x| x.origin == Origin::User && x.name == name)
        .unwrap_or_else(|| panic!("no component `{name}`"));
    c.env.show(&comp.kind)
}

// ===================== kind declarations =====================

fn kinds(src: &str) -> (Vec<String>, super::types::KindTree, Vec<String>) {
    let (file, diags) = crate::syntax::parse_source(FileId(0), src);
    assert!(diags.is_empty(), "{diags:?}");
    let (names, tree, diags) = collect_kinds(&file);
    (names, tree, diags.into_iter().map(|d| d.message).collect())
}

#[test]
fn a_kind_names_one_earlier_parent() {
    let (names, tree, errs) = kinds(
        "native kind Element; native kind Region; native kind Area: Region; native kind Cave: Area;",
    );
    assert!(errs.is_empty(), "{errs:?}");
    assert_eq!(names, ["Element", "Region", "Area", "Cave"]);
    assert_eq!(tree.parent(KindId(2)), Some(KindId(1)));
    assert_eq!(tree.chain(KindId(3)), [KindId(3), KindId(2), KindId(1)]);
    assert!(tree.is_sub(KindId(3), KindId(1)));
    assert!(!tree.is_sub(KindId(1), KindId(2)));
}

#[test]
fn a_kind_s_parent_must_be_known_and_declared_before_it() {
    let (_, tree, errs) = kinds("native kind Area: Region; native kind Region;");
    assert_eq!(errs, ["parent kind `Region` is declared after `Area`"]);
    assert_eq!(tree.parent(KindId(1)), None, "left without a parent");
    let (_, _, errs) = kinds("native kind Region; native kind Area: Regoin;");
    assert_eq!(errs, ["unknown parent kind `Regoin`"]);
    // A cycle needs a parent declared later, or itself.
    let (_, _, errs) = kinds("native kind Area: Area;");
    assert_eq!(errs, ["kind `Area` can't be its own parent"]);
    let (_, _, errs) = kinds("native kind A: B; native kind B: A;");
    assert_eq!(errs, ["parent kind `B` is declared after `A`"]);
    let (_, _, errs) = kinds("native kind Region; native kind Region;");
    assert_eq!(errs, ["kind `Region` is declared twice"]);
}

#[test]
fn the_prelude_puts_areas_and_landforms_under_region() {
    let c = no_errors("");
    let env = &c.env;
    let id = |n: &str| env.kind_id(n).unwrap();
    assert_eq!(env.kind_tree.parent(id("Area")), Some(id("Region")));
    assert_eq!(env.kind_tree.parent(id("Landform")), Some(id("Region")));
    assert_eq!(env.kind_tree.parent(id("Prop")), None);
    assert!(env.kind_id("Site").is_none(), "Site is gone");
    assert_eq!(
        env.show_kind_family(id("Region")),
        "`Region` (`Area`, `Landform`)"
    );
    assert!(env.is_kind(&Ty::kind(id("Landform")), "Region"));
    assert!(!env.is_kind(&Ty::kind(id("Region")), "Area"));
    assert!(
        !env.is_kind(&Ty::Unknown, "Region"),
        "a placeholder is no kind"
    );
    // Members: an area's lookup walks up to `Region`, then `Element`.
    assert_eq!(
        env.receivers(&Ty::kind(id("Area"))),
        ["Area", "Region", "Element"]
    );
    let either = Ty::Union(vec![Ty::kind(id("Area")), Ty::kind(id("Landform"))]);
    assert_eq!(env.receivers(&either), ["Region", "Element"]);
}

/// The prelude is the one list of landforms (the natives of kind `Landform`); the terrain
/// engine's table maps each to its shape.
#[test]
fn the_terrain_engine_knows_every_landform_and_nothing_else() {
    let c = no_errors("");
    let mut prelude: Vec<&str> = c
        .env
        .comps
        .iter()
        .filter(|x| x.origin == Origin::Native && c.env.is_kind(&x.kind, "Landform"))
        .map(|x| x.name.as_str())
        .collect();
    prelude.sort_unstable();
    let mut terrain: Vec<&str> = crate::terrain::features::NATIVES
        .iter()
        .map(|(n, _)| *n)
        .collect();
    terrain.sort_unstable();
    assert_eq!(prelude, terrain);
}

// ===================== landforms are regions =====================

#[test]
fn landforms_go_where_regions_do() {
    // In the map and in areas, around an area or holding a building's worth of things.
    no_errors(
        r#"component m() {
    <map title="m">
        <hill><area/></hill>
        <area><marsh/><lake><barrel/></lake></area>
        <shore><area><sea_stack/></area></shore>
    </map>
}"#,
    );
    // Not in a room: a hill is no prop, whatever it holds.
    one_error(
        r#"component r() { <room><hill><barrel/></hill></room> }"#,
        &[
            "`<hill>` (Landform) can't go here: expected `Prop | Entity`",
            "allowed here: elements of kind `Prop`, `Entity`",
        ],
    );
}

#[test]
fn a_landform_rooted_component_is_a_landform() {
    let src = r#"
component isle(children: [Prop | Entity] = []) { <hill rise={2}>{children}</hill> }
component m() { <map title="m"><isle/><area><isle><barrel/></isle></area></map> }
"#;
    let c = no_errors(src);
    assert_eq!(kind_of(&c, "isle"), "Landform");
    one_error(
        &format!("{src}\ncomponent r() {{ <room><isle/></room> }}"),
        &["`<isle>` (Landform (<isle>)) can't go here: expected `Prop | Entity`"],
    );
}

#[test]
fn a_kind_may_declare_an_ancestor() {
    let c = no_errors(
        r#"component isle() -> Region { <hill/> }
component m() { <map title="m"><isle/></map> }"#,
    );
    assert_eq!(kind_of(&c, "isle"), "Region");
    // A landform isn't an area.
    one_error(
        r#"component isle() -> Area { <hill/> }"#,
        &["`<hill>` (Landform) can't go here: expected `Area`"],
    );
}

#[test]
fn a_slot_of_a_parent_kind_lists_its_subkinds() {
    one_error(
        r#"component m() { <map title="m"><barrel/></map> }"#,
        &["allowed here: elements of kind `Region` (`Area`, `Landform`), `Turn`"],
    );
}

// ===================== <group> is the union of its children =====================

const SQUARE: &str = r#"
component square(children: [Prop | Entity] = []) { <group layout="room">{children}</group> }
"#;

#[test]
fn a_group_rooted_component_is_what_its_group_holds() {
    let c = no_errors(&format!(
        "{SQUARE}component m() {{ <map title=\"m\"><area><square><barrel/></square></area></map> }}"
    ));
    assert_eq!(kind_of(&c, "square"), "Prop | Entity");
    // So it no longer fits anywhere: not straight in the map.
    one_error(
        &format!("{SQUARE}component m() {{ <map title=\"m\"><square/></map> }}"),
        &["`<square>` ((Prop | Entity) (<square>)) can't go here: expected `Region | Turn`"],
    );
    // Through `if`, `for` and nested groups, with elements and element values.
    let c = no_errors(
        r#"component mixed(n: int = 1) {
    <group>
        {% if n > 0 %}<barrel/>{% else %}<group><zombie/></group>{% endif %}
        {% for i in 0..n %}<area/>{% endfor %}
    </group>
}
component m() { <map title="m"><area><mixed/></area></map> }"#,
    );
    assert_eq!(kind_of(&c, "mixed"), "Prop | Entity | Area");
}

#[test]
fn a_group_s_children_are_still_checked_one_by_one() {
    one_error(
        r#"component r() { <room><group><barrel/><area/></group></room> }"#,
        &["`<area>` (Area) can't go here: expected `Prop | Entity`"],
    );
}

#[test]
fn records_fit_anywhere_alternative_by_alternative() {
    // A group of a prop and a record goes where a prop does.
    no_errors(
        r#"component tagged() { <group><barrel/><record/></group> }
component m() { <map title="m"><area><tagged/></area></map> }"#,
    );
    // But its other alternatives must still fit.
    one_error(
        r#"component odd() { <group><area/><record/></group> }
component r() { <room><odd/></room> }"#,
        &["can't go here: expected `Prop | Entity`"],
    );
}

#[test]
fn an_empty_group_holds_nothing_and_fits_anywhere() {
    let c = no_errors(
        r#"component blank() { <group/> }
component m() { <map title="m"><blank/><area><blank/></area></map> }
component r() { <room><blank/></room> }"#,
    );
    assert_eq!(kind_of(&c, "blank"), "nothing (an empty group)");
}

#[test]
fn a_group_rooted_component_keeps_its_pub_fns() {
    // `Prop | Entity`, one component's element: its `pub fn`s are found.
    no_errors(
        r#"component yard(children: [Prop | Entity] = []) { <group>{children}</group> pub fn sweep() { } }
component m() {
    <map title="m"><area><yard id="y"><barrel/></yard><block:lever on:use={go}/></area></map>
    fn go() { #y.sweep(); }
}"#,
    );
    one_error(
        r#"component yard(children: [Prop] = []) { <group>{children}</group> pub fn sweep() { } }
component m() {
    <map title="m"><area><yard id="y"/><block:lever on:use={go}/></area></map>
    fn go() { #y.shake(); }
}"#,
        &["`ref Prop (<yard>)` has no member `shake`", "`sweep`"],
    );
}

// ===================== `is` and `join` =====================

const BEACONS: &str = r#"
component beacon() -> Prop { fn build(box: Box) { } pub fn light() { } }
"#;

#[test]
fn is_tests_either_way_and_warns_when_always_true() {
    // Narrowing: a region may be an area.
    no_errors(
        "component z() -> Prop { fn build(box: Box) { } fn f(r: ref Region) { if r is ref Area { } } }",
    );
    // Widening: a beacon is always a `Prop`; valid, with a warning.
    let c = no_errors(&format!(
        "{BEACONS}component m() {{ <map title=\"m\"><area><beacon id=\"a\"/><block:lever on:use={{go}}/></area></map>\n    fn go() {{ if #a is ref Prop {{ }} }}\n}}"
    ));
    let w = warnings(&c);
    assert!(
        w.iter().any(|w| w.contains("so it is always a `ref Prop`")),
        "{w:?}"
    );
    // Disjoint: still an error.
    one_error(
        "component z() -> Prop { fn build(box: Box) { } fn f(r: ref Region) { if r is ref Prop { } } }",
        &["`r` is a `ref Region`, so it is never a `ref Prop`"],
    );
}

#[test]
fn is_keeps_the_narrower_type() {
    // `x` stays an `Entity` (with its members) after an always-true test against `Element`.
    let c = no_errors(
        "component z() -> Prop { fn build(box: Box) { } fn f(x: ref Entity) { if x is ref Element { x.swing(); } } }",
    );
    assert!(warnings(&c).iter().any(|w| w.contains("always")));
    // And becomes the narrower one the other way round.
    no_errors(
        "component z() -> Prop { fn build(box: Box) { } fn f(x: ref Element) { if x is ref Entity { x.swing(); } } }",
    );
}

#[test]
fn join_keeps_one_component_and_unions_kinds() {
    // Two beacons: still beacons, with their `pub fn`s.
    no_errors(&format!(
        "{BEACONS}component m() {{
    <map title=\"m\"><area><beacon id=\"a\"/><beacon id=\"b\"/><zombie id=\"z\"/><block:lever on:use={{go}}/></area></map>
    state left: bool = false;
    fn go() {{ let x = if left {{ #a }} else {{ #b }}; x.light(); pick(if left {{ #a }} else {{ #z }}); }}
    fn pick(t: ref Prop | ref Entity) {{ }}
}}"
    ));
}

// ===================== built-in events and places =====================

#[test]
fn a_built_in_event_handler_s_element_fits_what_fires_it() {
    let src = |param: &str| {
        format!(
            "component m() {{\n    <map title=\"m\"><area><pickup><bread/></pickup></area></map>\n    on pickup({param}) {{ }}\n}}"
        )
    };
    no_errors(&src("p: ref Prop"));
    no_errors(&src("p: ref Element"));
    no_errors(&src(""));
    one_error(
        &src("z: ref Entity"),
        &[
            "`on pickup` doesn't take these params",
            "the element that fired it (here a `ref Prop`)",
        ],
    );
    one_error(&src("p: Prop"), &["declare `p: ref Prop`"]);
}

#[test]
fn a_member_hears_the_built_in_events_of_its_markup() {
    // One dispatcher (docs/proposals/one-event-dispatcher.md): a member hears the elements of
    // its markup; `bubble` passes their events on.
    no_errors(
        "component m() {\n    <map title=\"m\"><area><zombie on:talk={f}/></area></map>\n    fn f() { }\n    on talk { }\n}",
    );
    no_errors(
        "component m() {\n    <map title=\"m\"><area><lever/></area></map>\n    on use(l: ref Prop) { }\n}",
    );
    no_errors(
        "component bank() -> Region {\n    <area><lever/></area>\n    bubble use;\n}\ncomponent m() {\n    <map title=\"m\"><bank/></map>\n    on use(l: ref Region) { }\n}",
    );
    // The element param fits every element the event can come from.
    one_error(
        "component m() {\n    <map title=\"m\"><area><lever/><zombie/></area></map>\n    on use(l: ref Prop) { }\n}",
        &[
            "`on use` doesn't take these params",
            "the element that fired it (here a `ref Prop | ref Entity`)",
        ],
    );
    // A right-click on a place counts only where bound there: nothing here sends `use`.
    one_error(
        "component m() {\n    <map title=\"m\"><area><area/></area></map>\n    on use { }\n}",
        &[
            "no `use` event can arrive at the markup of `m`",
            "nothing in its markup sends `use`",
        ],
    );
    no_errors(
        "component m() {\n    <map title=\"m\"><area on:use={f}><area/></area></map>\n    fn f() { }\n    on use(a: ref Region) { }\n}",
    );
    // Without `bubble use;` a placed component's insides don't reach the member: its root
    // (here an area, a place) does only as itself.
    one_error(
        "component bank() -> Region {\n    <area><lever/></area>\n}\ncomponent m() {\n    <map title=\"m\"><bank/></map>\n    on use { }\n}",
        &["no `use` event can arrive at the markup of `m`"],
    );
    // A component rooted in a villager: its own member hears the villager's talk.
    no_errors(
        "component npc() -> Entity {\n    <villager ai={false} invulnerable/>\n    on talk(v: ref Entity) { }\n}\ncomponent m() {\n    <map title=\"m\"><area><npc/></area></map>\n}",
    );
    one_error(
        "component m() {\n    <map title=\"m\"><area><lever/></area></map>\n    on hurt { }\n}",
        &[
            "no `hurt` event can arrive at the markup of `m`",
            "events of entities",
        ],
    );
    one_error(
        "component m() {\n    <map title=\"m\"><area><area/></area></map>\n    bubble use;\n}",
        &["`bubble use`: no `use` event can arrive from inside `m`"],
    );
}

#[test]
fn a_custom_event_may_have_a_built_in_name_and_handlers_fit_both() {
    // A component that sends `talk` itself (`emit talk;`) reaches the member like any custom
    // event, as does the villager's own `talk`.
    let src = |params: &str, emit: &str| {
        format!(
            "component inner() -> Prop {{\n    <lever on:use={{go}}/>\n    fn go() {{ emit talk{emit}; }}\n}}\ncomponent m() {{\n    <map title=\"m\"><area><inner/><villager ai={{false}} invulnerable/></area></map>\n    on talk{params} {{ }}\n}}"
        )
    };
    no_errors(&src("", ""));
    no_errors(&src("(x: ref Prop | ref Entity)", ""));
    no_errors(&src("(x: ref Prop | ref Entity)", "(3)"));
    // The villager's `talk` sends no value.
    one_error(
        &src("(x: ref Prop | ref Entity, n: int)", "(3)"),
        &["`on talk` doesn't take these params"],
    );
}

#[test]
fn a_built_in_event_is_bound_only_where_the_element_sends_it() {
    // User, 2026-12-07: `on:pickup` on a zombie is an error.
    one_error(
        "component m() {\n    <map title=\"m\"><area><zombie on:pickup={f}/></area></map>\n    fn f() { }\n}",
        &[
            "`<zombie>` never sends `pickup`",
            "events it sends: `talk`, `use`, `spawn`, `hurt`, `death`, `tick`",
            "`pickup` comes from a `<pickup>`",
        ],
    );
    one_error(
        "component m() {\n    <map title=\"m\"><area><lever on:hurt={f}/></area></map>\n    fn f() { }\n}",
        &["`<lever>` never sends `hurt`", "events of entities"],
    );
    one_error(
        "component m() {\n    <map title=\"m\"><area><lever on:start={f}/></area></map>\n    fn f() { }\n}",
        &["`<lever>` never sends `start`", "`on start` member"],
    );
    no_errors(
        "component m() {\n    <map title=\"m\"><area on:enter={f}><lever on:use={f}/><zombie on:death={f}/></area></map>\n    fn f() { }\n}",
    );
}

#[test]
fn a_component_counts_as_an_item_or_entity_by_its_kind() {
    let c = no_errors("");
    let env = &c.env;
    let k = |n: &str| Ty::kind(env.kind_id(n).unwrap());
    assert_eq!(Is::component(env, &k("Item")), Is::Item);
    assert_eq!(Is::component(env, &k("Entity")), Is::Entity);
    // A group-rooted component of items only is an item component.
    let items = Ty::Union(vec![
        Ty::Elem(ElemTy {
            kind: env.kind_id("Item").unwrap(),
            comp: Some(CompId(0)),
            el: None,
            is_ref: false,
        }),
        k("Item"),
    ]);
    assert_eq!(Is::component(env, &items), Is::Item);
    assert_eq!(
        Is::component(env, &Ty::Union(vec![k("Item"), k("Prop")])),
        Is::Other
    );
    assert_eq!(Is::component(env, &Ty::Unknown), Is::Other);
}
